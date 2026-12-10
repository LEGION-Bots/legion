/**
 * 新建闹钟 UI 接线判据 —— 三处改动的回归守卫。
 *
 * ## 为什么是源码文本断言
 *
 * 跟 wire.test.ts / actions.test.ts 一样：这里没有组件渲染基建（svelte/server 的
 * render 做不出「点了 + 后端有没有被调」），而这里要钉的恰恰是**接线**——
 * 入口搬没搬、dialog 接没接 store、死文案清没清。纯函数测不到模板。
 *
 * ⚠️ 边界：这是**回归守卫**，不是「交互已验证」。真交互要在快通道真鼠标点。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const panel = () => readFileSync(new URL("./SchedulePanel.svelte", import.meta.url), "utf8");
const dialog = () => readFileSync(new URL("./NewAlarmDialog.svelte", import.meta.url), "utf8");
const zh = () => readFileSync(new URL("../i18n/messages/zh.ts", import.meta.url), "utf8");
const en = () => readFileSync(new URL("../i18n/messages/en.ts", import.meta.url), "utf8");

/** 去注释，免得注释里提到某个词就把判据骗过去（本仓真发生过）。 */
function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

describe("新建入口：从右上角搬到每个组头行尾", () => {
  it("⚠️ 右上角 disabled 新建按钮 + 死文案 newAlarmNotWired 都清掉了", () => {
    const p = stripComments(panel());
    expect(p).not.toContain("newAlarmNotWired");
    expect(p).not.toMatch(/size="sm"\s+disabled/);
    expect(zh()).not.toContain("newAlarmNotWired");
    expect(en()).not.toContain("newAlarmNotWired");
  });

  it("⭐ 组头行尾有 + 按钮（shadcn Button 基元），点击带 g.agentId 打开 dialog", () => {
    const p = stripComments(panel());
    expect(p).toContain('class="gadd"');
    expect(p).toMatch(/onclick=\{\(\) => openNewFor\(g\.agentId\)\}/);
    // + 在折叠 Button 之后（行尾），不是塞在 Button 里面；中间可夹条数 badge
    expect(p).toMatch(/<\/Button>\s*<span class="gcount">[\s\S]*?<\/span>\s*<Button[\s\S]*?class="gadd"/);
    // ⚠️ 必须是基元，不许退回裸 <button>（裸元素闸门 CI 上 GATES_BLOCKING=1 会红，
    //    本地没设该变量会假绿，2026-12-10 快通道修闸门时踩过）。
    expect(p, "组头行尾的 + 用了裸 <button>，应用 shadcn Button 基元").not.toMatch(
      /<button[\s\S]*?class="gadd"/
    );
    // :global 命中传给子组件的 class（Svelte 不给子组件根加作用域 hash）
    expect(p).toMatch(/:global\(\.gadd\.gadd\)/);
  });

  it("点 + 记录泳道、dialog 收到 agentId，关闭清掉", () => {
    const p = stripComments(panel());
    expect(p).toMatch(/let newFor = \$state<string \| null>\(null\)/);
    expect(p).toMatch(/function openNewFor\(agentId: string\): void \{\s*newFor = agentId;/);
    expect(p).toMatch(/<NewAlarmDialog[\s\S]*?agentId=\{newFor\}/);
    expect(p).toMatch(/onClose=\{closeNew\}/);
  });
});

describe("空分组：union 全量 roster", () => {
  it("面板用 groupsWithEmpty（不是只从有闹钟的建组）", () => {
    const p = stripComments(panel());
    expect(p).toContain("groupsWithEmpty(visibleAlarms, rosterIds)");
    expect(p).toMatch(/agentNames\.allIds\(\)/);
  });
});

describe("dialog 表单：接线 + shadcn 结构 + 时间控件", () => {
  const d = () => stripComments(dialog());

  it("⭐ 提交走 store.create(draftToPayload(...))——写口接上了", () => {
    expect(d()).toMatch(/scheduleStore\.create\(draftToPayload\(draft/);
  });

  it("表单用 Field.FieldGroup；dialog 有 Title/Description", () => {
    expect(d()).toContain("<Field.FieldGroup");
    expect(d()).toContain("<Dialog.Title");
    expect(d()).toContain("<Dialog.Description");
  });

  it("trigger 四种用 ToggleGroup；星期多选有 Checkbox；enabled 有 Switch", () => {
    expect(d()).toContain("<ToggleGroup.Root");
    expect(d()).toContain("<Checkbox");
    expect(d()).toContain("<Switch");
  });

  it("⭐ trigger ToggleGroup 有外壳 + 每项三件套（否则选中态看不出是分段控件）", () => {
    const s = d();
    // 外壳：跟面板顶部三档一致，没有它整组是裸字漂着（2026-12-10 快通道截图抓到）
    expect(s, "Root 缺 bg-muted 外壳").toMatch(
      /<ToggleGroup\.Root[\s\S]*?class="[^"]*bg-muted[^"]*"/
    );
    const items = s.match(/<ToggleGroup\.Item[\s\S]*?>{f\.kind/g) ?? [];
    expect(items.length, "四种 trigger 都该是 ToggleGroup.Item").toBe(4);
    for (const cls of ["data-[state=on]:bg-background", "data-[state=on]:text-foreground", "data-[state=on]:shadow-xs"]) {
      const hits = (s.match(new RegExp(cls.replace(/[\[\]]/g, "\\$&"), "g")) ?? []).length;
      expect(hits, `选中态 ${cls} 该在 4 个 Item 上各出现一次`).toBeGreaterThanOrEqual(4);
    }
  });

  it("⭐ 活性窗口用 RangeCalendar；once/daily 的 Time 用 Input type=time", () => {
    expect(d()).toContain("<RangeCalendar");
    const timeInputs = d().match(/type="time"/g) ?? [];
    expect(timeInputs.length, "once/daily/weekly/every-anchor 都该有 time 输入").toBeGreaterThanOrEqual(4);
  });

  it("once 的日期用 single Calendar（date picker），不是裸 datetime-local", () => {
    expect(d()).toContain('type="single"');
    expect(d()).not.toContain('type="datetime-local"');
  });

  it("⭐ 星期多选 FieldSet 带 border-0（否则浏览器 UA 给 fieldset 画 U 形 2px groove 边框）", () => {
    // stripComments 已去掉注释，这里钉的是真代码（2026-12-10 快通道截图抓到 U 形框）
    expect(d(), "Field.FieldSet 缺 border-0").toMatch(
      /<Field\.FieldSet[^>]*class="[^"]*border-0[^"]*"/
    );
  });
});

describe("组头：条数 Badge + 名字省略号 + + 不被长昵称顶走（煊 12-10 真机报）", () => {
  it("⭐ 条数用 shadcn Badge 包纯数字，不是裸 span.cnt", () => {
    const p = stripComments(panel());
    expect(p, "条数该是 <Badge variant=\"outline\">{g.alarms.length}</Badge>（纯数字、不带量词、outline 描边款避免跟组头灰带撞色）").toMatch(
      /<Badge variant="outline">\{g\.alarms\.length\}<\/Badge>/
    );
    expect(p, "别退回裸 span.cnt（真机看到的是灰字）").not.toContain('class="cnt"');
  });

  it("⭐ 条数不带量词：zh/en 里不许有 groupCount（徒增 i18n 压力，煊 12-10 拍）", () => {
    expect(stripComments(zh()), "zh 里不该有 groupCount").not.toContain("groupCount");
    expect(stripComments(en()), "en 里不该有 groupCount").not.toContain("groupCount");
    expect(stripComments(panel()), "模板不该再调 groupCount").not.toContain("groupCount");
  });

  it("⭐ 条数徽标靠右、跟 + 挨一起（煊 12-10 真机报）：gcount 包 badge，margin-left:auto 推到右缘，+ 紧跟其后", () => {
    const p = stripComments(panel());
    // badge 被 gcount 包住，且 gcount 在 gname-btn 外、+ 之前
    expect(p).toMatch(/<span class="gcount">\s*<Badge variant="outline">\{g\.alarms\.length\}<\/Badge>\s*<\/span>/);
    // margin-left:auto 从 + 转移到 gcount，把 [条数][+] 整组推右
    const gc = p.match(/\.gcount\s*\{([^}]*)\}/);
    expect(gc, "找不到 .gcount 规则").not.toBeNull();
    expect(gc![1], "gcount 该有 margin-left:auto 把徽标推到右缘").toMatch(/margin-left:\s*auto/);
    expect(gc![1], "gcount 该 shrink-0，数字位数不推挤").toMatch(/flex:\s*0 0 auto/);
    // + 不再自己 margin-left:auto（否则会把 badge 和 + 拆开）
    const ga = p.match(/\.gname :global\(\.gadd\.gadd\)\s*\{([^}]*)\}/);
    expect(ga, "找不到 gadd 规则").not.toBeNull();
    expect(ga![1], "+ 不该再单独 margin-left:auto").not.toMatch(/margin-left:\s*auto/);
  });

  it("名字列收窄到 ≤ 160px，给轨道让位", () => {
    const p = stripComments(panel());
    const m = p.match(/--name-w:\s*(\d+)px/);
    expect(m, "找不到 --name-w").not.toBeNull();
    expect(Number(m![1]), "name 列该收窄到 ≤160px").toBeLessThanOrEqual(160);
  });

  it("⭐ gid 有 ellipsis 三件套，长昵称截 … 不撑破布局", () => {
    const p = stripComments(panel());
    const gid = p.match(/\.gid\s*\{([^}]*)\}/);
    expect(gid, "找不到 .gid 规则").not.toBeNull();
    expect(gid![1]).toMatch(/min-width:\s*0/);
    expect(gid![1]).toMatch(/overflow:\s*hidden/);
    expect(gid![1]).toMatch(/text-overflow:\s*ellipsis/);
  });

  it("⭐ 组名 Button 传 gname-btn + :global 双类 flex:1，让 + 稳定贴行尾", () => {
    const p = stripComments(panel());
    expect(p).toContain('class="gname-btn gap-1 text-foreground"');
    expect(p, "组件 class 必须 :global 命中，否则 scoped 不生效").toMatch(
      /\.gname :global\(\.gname-btn\.gname-btn\)/
    );
    const rule = p.match(/\.gname :global\(\.gname-btn\.gname-btn\)\s*\{([^}]*)\}/);
    expect(rule, "找不到 gname-btn 规则").not.toBeNull();
    expect(rule![1]).toMatch(/flex:\s*1 1 auto/);
    expect(rule![1]).toMatch(/min-width:\s*0/);
  });
});
