// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * 闹钟面板的**结构性判据**（咬源码，不咬渲染）。
 *
 * 为什么这些事必须写下来：它们全是「坏了不报错、只是看着别扭」那一类，
 * 而这仓库没有 jsdom，`scrollWidth` / `getBoundingClientRect` 在单测里根本不存在
 * （#1326 的教训）。能在 node 里咬住的，就先用源码级判据咬住；
 * 咬不住的（真的量像素）留给快通道 CDP，并在 PR 里单列。
 */

const HERE = fileURLToPath(new URL(".", import.meta.url));

/** 剥掉注释再断言 —— 否则我自己写在注释里的「不要用 86400」会把判据喂饱 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/(^|[^:])\/\/[^\n]*/g, "$1");
}

function src(name: string): string {
  return stripComments(readFileSync(HERE + name, "utf8"));
}

describe("日期表头 ↔ 格子：宽度必须同源", () => {
  it("两边都按 `--col-w` 定宽，并且都 border-box（差 1px 就错位）", () => {
    for (const f of ["SchedulePanel.svelte", "schedule-cell.svelte"]) {
      const s = src(f);
      expect(s, `${f} 少了 flex: 0 0 var(--col-w)`).toContain("flex: 0 0 var(--col-w)");
      expect(s, `${f} 少了 box-sizing: border-box`).toContain("box-sizing: border-box");
    }
  });

  it("几何变量在面板里定义一处（格子只引用，不自己定 40px）", () => {
    expect(src("SchedulePanel.svelte")).toContain("--col-w: 40px");
    expect(src("schedule-cell.svelte")).not.toContain("--col-w:");
  });
});

describe("横向滚动：`overflow: auto` 不许是死代码", () => {
  it("滚动容器 + `width: max-content` 两件套都在", () => {
    const s = src("SchedulePanel.svelte");
    // 只有 overflow:auto 没有 max-content ⇒ 内容 shrink-to-fit，scrollWidth === clientWidth，
    // 永远滚不动（#1326 的原样复现）
    expect(s).toContain("overflow: auto");
    expect(s).toContain("width: max-content");
  });
});

describe("「现在」那条红线", () => {
  it("位置 = 名字列宽 + 第几格 × 列宽（两个变量，不是写死的像素）", () => {
    expect(src("SchedulePanel.svelte")).toContain(
      "left: calc(var(--name-w) + var(--now-pos) * var(--col-w))",
    );
  });
});

describe("横向：31 个格子必须排成一行，不是一条竖井", () => {
  /** 取出某个选择器的规则体（去掉注释后的源码） */
  function ruleBody(file: string, selector: string): string {
    const s = src(file);
    // 只认「.days {」这种规则头，避开 `.days-wrap` 之类
    // `m` 必开：`^` 要能匹配「每行开头」，否则不在首行的规则（如 `.cell {`）永远抽不到，
    // `body` 会是空串 —— 断言依然红，但红的是判据自己，白浪费一轮。
    const re = new RegExp(`(^|[},])\\s*${selector.replace(/\./g, "\\.")}\\s*\\{`, "m");
    const m = re.exec(s);
    if (!m) return "";
    const start = m.index + m[0].length;
    const end = s.indexOf("}", start);
    return s.slice(start, end);
  }

  it("`ScheduleRow` 的 `.days` 是 flex —— 否则 31 个块级格子会竖着摞", () => {
    // 2026-12-08 首版就漏了这条：`.cell` 的宽度算式全对，但 `.days` 不是 flex，
    // 31 个格子一个占一行 ⇒ 行高 1178px，所有点挤在同一列。
    // 界面**不报错**，只是整个网格塌了 —— 所以光咬宽度算式不够。
    const body = ruleBody("ScheduleRow.svelte", ".days");
    expect(body, "ScheduleRow.svelte 没有 `.days` 规则").not.toBe("");
    expect(body, "`.days` 必须是 display: flex（横排容器）").toMatch(/display:\s*flex/);
    // 给 flex:1 也不行：`.sheet` 是 max-content，flex item 会塌成 0
    expect(body, "`.days` 别用 flex:1（在 max-content 父级下会塌成 0）").not.toMatch(
      /flex:\s*1e?\b|flex:\s*1\s*;/,
    );
  });

  it("`.cell` 是被 flex 排的 item（flex-basis 有值，不是靠 block 流）", () => {
    const body = ruleBody("schedule-cell.svelte", ".cell");
    expect(body, "`.cell` 必须 flex: 0 0 var(--col-w) —— 宽度就是列宽本身").toMatch(
      /flex:\s*0\s+0\s+var\(--col-w\)/,
    );
  });
});

describe("组件传参：不准用简写", () => {
  it("`<ScheduleCell day={day}>` 不能写成 `<ScheduleCell day>`", () => {
    // 2026-12-08 首版就是简写：Svelte 5 静默传了空对象，`day.startAt` 变 undefined，
    // 于是 `timeFraction` 分母 NaN → 命中「坏数据摊格顶」的兜底 → 全行点贴格顶。
    // 不报错、不警告、单测全绿（单测直接调纯函数，根本不过模板）。
    // ⚠️ 这条判据咬的是「模板里的写法」，因为这是唯一能复现它的入口。
    const s = src("ScheduleRow.svelte");
    // ⚠️ 用 `\s+` 容忍换行：多行写 prop 时 `<ScheduleCell\n  day={day}` 合法，
    //    而写成 `toContain("<ScheduleCell day={day}")` 会把换行当成错（判据自己红过一次）。
    expect(s, "ScheduleCell 必须显式传 day={day}").toMatch(/<ScheduleCell\s+day=\{day\}/);
    // `day` 后面直接跟另一个标识符 = 简写（排除 `day={...}` 本身）
    expect(s, "出现了 ScheduleCell 的 day 简写").not.toMatch(/<ScheduleCell\s+day\s+[a-zA-Z]/);
  });

});

describe("组件：格子的次数必须来自 `counts`，且「没响」要看 `fired`", () => {
  it("`schedule-cell.svelte` 用 `day.counts[alarmId]` 判形状与角标", () => {
    // 这是纯函数判据的**入口**：函数写对了但组件里拿 `points.length` 当真次数，
    // 被截的格子照样会被画成一个看着精确、实际偏少的刻度条。
    const s = src("schedule-cell.svelte");
    expect(s, "次数必须来自 day.counts[alarmId]").toMatch(/day\.counts\[alarmId\]/);
    expect(s, "形状必须走 cellShapeOf(points, count)").toMatch(
      /cellShapeOf\(\s*points\s*,\s*count\s*\)/,
    );
    // 角标不许再手算点数：`dense(points.length)` 会在截断格上写错数字
    expect(s, "角标必须是 dense(count)").not.toMatch(/dense\(\s*points\.length/);
  });

  it("`schedule-cell.svelte` 的「没响」判据是 `isMissed`，不是自己拿时间比", () => {
    // ⚠️ 这条最容易回退：直接写 `!p.fired` 会把**所有未来**的点标成「错过」
    const s = src("schedule-cell.svelte");
    // ⚠️ 必须**两处都咬**（dot 和 tick）。只咬「至少有一处」的话，
    //    改掉其中一处照样绿 —— 2026-12-08 负向注入就是这么漏过去的。
    const n = (s.match(/isMissed\(\s*points\[[^\]]+\]\s*,\s*nowSecs\s*\)/g) ?? []).length;
    expect(n, `isMissed 应该正好 2 处（撒点 / 刻度），实测 ${n}`).toBe(2);
    // 不许在模板里直接读 `fired`：`!fired` 会把**所有未来**的点标成「错过」
    expect(s, "模板里不许直接读 fired").not.toMatch(/\{[^}]*(?<!isMissed\([^}]*)fired[^}]*\}/);
    expect(s, "不许自己拿 at 和 now 比").not.toMatch(/\.at\s*[<>]=?\s*nowSecs/);
  });
});

describe("⚠️ 前端不许自己算日期边界", () => {
  it("四个前端文件里没有 86400 —— 一天的秒数只有后端（和夹具）能碰", () => {
    for (const f of [
      "SchedulePanel.svelte",
      "ScheduleRow.svelte",
      "schedule-cell.svelte",
      "layout.ts",
    ]) {
      expect(src(f), `${f} 里出现了 86400：是不是在拿「一天 = 86400 秒」算边界？`).not.toContain(
        "86400",
      );
    }
  });
});
