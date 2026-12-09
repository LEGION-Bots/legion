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
 *
 * ## 2026-12-09 迁移：纵向格 → 横向甘特
 *
 * 煊的原话：「时间线应该是左到右，不应该垂直。垂直跟那条红线游标从认知上就对不上。」
 *
 * 所以这一版把「一天一格、格内按时刻**纵向**摆点」整个换成了**一套坐标系**：
 * 一切位置都是 `(t - 窗口起点) / 窗口时长`。
 *
 * 跟着变的判据（旧的全作废，不是删了逃红）：
 *
 * | 旧模型咬的 | 新模型咬的 |
 * |---|---|
 * | `--col-w: 40px` 固定列宽 | `--day-min: 64px` + `flex-basis: days × day-min` |
 * | `left: calc(var(--name-w) + var(--now-pos) * var(--col-w))` | `left: {nowPct}%` |
 * | `schedule-cell.svelte` 里的 dot / tick | `ScheduleTrack.svelte` 里的 `.pt` |
 * | — | **hover 提示**（2026-12-09 新增，见最后一组） |
 *
 * ⚠️ 旧组件 `ScheduleRow.svelte` / `schedule-cell.svelte` 已不再被面板渲染，
 *    它们自己的判据随组件一起作废（文件还在盘上，等收尾一起删）。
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

/** 取出某个选择器的规则体（去注释后的源码）。抽不到 ⇒ 空串（断言会红，且红得诚实） */
function ruleBody(file: string, selector: string): string {
  const s = src(file);
  const re = new RegExp(`(^|[},])\\s*${selector.replace(/\./g, "\\.")}\\s*\\{`, "m");
  const m = re.exec(s);
  if (!m) return "";
  const start = m.index + m[0].length;
  const end = s.indexOf("}", start);
  return s.slice(start, end);
}

describe("铺满 / 滚动：一条规则管三档", () => {
  it("表头和每行的轨道用**同一个** flex-basis 表达式", () => {
    // 两边只要有一边算得不一样，点就和表头的日期对不上 —— 而看起来完全正常。
    const expr = "flex: 1 0 calc(var(--days) * var(--day-min))";
    for (const f of ["SchedulePanel.svelte", "ScheduleTrack.svelte"]) {
      expect(src(f), `${f} 少了 \`${expr}\`（铺满/滚动的唯一开关）`).toContain(expr);
    }
  });

  it("`--day-min` 只在面板里定义一次，轨道只引用", () => {
    // 轨道自己定一个 64px ⇒ 改一处就错位。跟 `--name-w` / `--row-h` 同一条道理。
    expect(src("SchedulePanel.svelte"), "面板里没有 --day-min 的定义").toContain("--day-min: 64px");
    expect(
      src("ScheduleTrack.svelte"),
      "ScheduleTrack.svelte 自己定义了 --day-min —— 该只引用面板给的变量",
    ).not.toContain("--day-min:");
  });

  it("轨道是 `overflow: hidden` —— 端点被裁一半是标准行为，不是凭空多一条滚动条", () => {
    // 绝对定位的点 `translate(-50%)` 会溢出半个身位；不夹住的话今日视图的
    // scrollWidth 会比 clientWidth 大，凭空出现横向滚动条（实测过：14px）。
    const body = ruleBody("ScheduleTrack.svelte", ".track");
    expect(body, "ScheduleTrack.svelte 里找不到 `.track` 规则").not.toBe("");
    expect(body, "`.track` 必须 overflow: hidden").toMatch(/overflow:\s*hidden/);
  });
});

describe("位置一律是百分比 —— 一套坐标系", () => {
  it("点用 `pct(...)%` 定位，不是像素", () => {
    // 不钉死引号闭合：点后面现在还拼了 shapeStyle(kind) 内联尺寸，
    // 守的是「left 用百分比」这件事本身。
    expect(src("ScheduleTrack.svelte"), "点没有按窗口百分比定位").toMatch(
      /left: \{pct\(p\.at\)\}%/,
    );
  });

  it("红线用百分比，不是「名字列宽 + 格数 × 列宽」", () => {
    const s = src("SchedulePanel.svelte");
    expect(s, "红线没按窗口百分比定位").toContain('style="left: {nowPct}%"');
    // 旧模型那两个变量不许回来：回来了说明有人在混两套坐标
    expect(s, "面板里又出现了 --col-w（旧纵向模型的列宽）").not.toContain("--col-w");
    expect(s, "面板里又出现了 --now-pos（旧模型的格序号坐标）").not.toContain("--now-pos");
  });

  it("⭐ 每一行都渲染网格层 —— 否则天分隔线/今天淡底/红线只在表头有", () => {
    // 2026-12-09 第一版实测 `document.querySelectorAll('.row .grid')` = **0**：
    // 行里根本没有网格层，用户看一个点「在不在红线右边」时线只存在表头那一条。
    expect(src("ScheduleTrack.svelte"), "行里没有 <TimeGrid> —— 线只在表头存在").toContain(
      "<TimeGrid",
    );
  });
});

describe("hover 提示（2026-12-09 新增）", () => {
  it("每个点带 `data-tip`，文案由 `pointTip` 算", () => {
    expect(src("ScheduleTrack.svelte"), "点没挂 data-tip —— hover 不会显示时刻").toContain(
      "data-tip={pointTip(p)}",
    );
  });

  it("不许退回原生 `title` —— 会和浮层叠成两个提示", () => {
    const s = src("ScheduleTrack.svelte");
    expect(s, "点还在用原生 title 显示时刻").not.toContain("title={pointTip");
    expect(s, "点还在用原生 title（旧函数名）").not.toContain("title={tip(");
  });

  it("文案里必须带**时刻**（月-日 + 时:分），不是只有状态", () => {
    // 煊要的就是「hover 显示触发的时间点」。只给状态标签等于没做。
    const s = src("ScheduleTrack.svelte");
    const fn = s.slice(s.indexOf("function pointTip"), s.indexOf("function denseTip"));
    expect(fn, "找不到 pointTip").not.toBe("");
    expect(fn, "pointTip 里没有 clock(...) —— 拿不到时:分").toMatch(/s\.clock\(/);
    expect(fn, "pointTip 里没有 dateShort(...) —— 拿不到月-日").toMatch(/s\.dateShort\(/);
  });

  it("是**事件委托**：一个监听器管所有点（不是每点一个 Tooltip 组件）", () => {
    const s = src("ScheduleTrack.svelte");
    expect(s, "没有 closest('[data-tip]') —— 委托没接上").toContain('closest<HTMLElement>("[data-tip]")');
    expect(s, "轨道上没挂 pointerover").toContain("onpointerover={onOver}");
    expect(s, "轨道上没挂 pointerleave（移出去不会收起）").toContain("onpointerleave={onLeave}");
  });

  it("浮层是 `position: fixed` —— absolute 会被 `.track` 的 overflow 裁掉", () => {
    const body = ruleBody("HoverTip.svelte", ".tip");
    expect(body, "HoverTip.svelte 里找不到 `.tip` 规则").not.toBe("");
    expect(body, "浮层必须 position: fixed（轨道是 overflow: hidden）").toMatch(
      /position:\s*fixed/,
    );
    expect(body, "浮层必须 pointer-events: none（否则鼠标一贴上去提示就闪）").toMatch(
      /pointer-events:\s*none/,
    );
  });
});

describe("⚠️ 前端不许自己算日期边界", () => {
  it("这四个文件里没有拿 86400 做**加减**", () => {
    // `span > 86400` 这种**阈值比较**是允许的（选刻度步长）；
    // 但不许 `+ 86400` / `- 86400` —— 那是拿「一天 = 86400 秒」算边界，
    // 跨夏令时那天会歪一小时，而界面上看起来完全正常。
    for (const f of [
      "SchedulePanel.svelte",
      "ScheduleTrack.svelte",
      "TimeGrid.svelte",
      "layout.ts",
    ]) {
      const s = src(f);
      const bad = s.match(/[+\-]\s*86400|86400\s*[+\-]/g) ?? [];
      expect(bad, `${f} 里拿 86400 做了加减：${bad.join(", ")}`).toHaveLength(0);
    }
  });
});
