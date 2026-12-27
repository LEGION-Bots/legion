/**
 * ⭐ **TodoPanel shadcn 化的接线闸门** —— 换了皮，不许把行为/几何一起换丢。
 *
 * # 这个病是什么
 *
 * 2026-12-06（#1382）把 `TodoPanel.svelte` 从 1593 行手搓 CSS 换成 shadcn 组件。
 * 这类重构最危险的失败不是「编译不过」（那会当场红），而是**静默丢东西**：
 *
 * | 静默丢掉的 | 肉眼能不能看出来 |
 * |---|---|
 * | `toggleDone` / `toggleStar` 的调用点 | 按钮还在、点了没反应 |
 * | 四态圆圈的 `done/doing/cancelled` 分支 | 三种状态长得一样 |
 * | 星标的 `right-[19px]` 几何 | 「好像没对齐」，看不出差在哪 |
 * | 按钮的 `text-left` | 整棵树“居中”了（preflight 缺失的 UA 默认值） |
 * | 组行的 `aria-expanded:bg-transparent` | 展开的分组莫名多一层灰底 |
 *
 * 前两条当场就能看出来；后三条是**我自己在这次迁移里真踩到的**（后两条是截图才发现的），
 * 所以更要锁住 —— 踩过一次不代表下次不踩。
 *
 * # 为什么扫源码而不是渲染
 *
 * 同 `delete-wire.test.ts` / `me-label.test.ts`：全仓 0 个 `.svelte.test.ts`、
 * 没有 testing-library，真验「观感对不对」只能真机截图（PR 里另附）。
 * 这一层只保证**接线和几何不会被谁顺手删掉**。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 me-label.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * 剔注释。
 *
 * ⚠️ 必须剔：这个文件里的注释**大量复述**被删掉的类名和 reason
 * （「原来 `.row-star` 已删」「`text-left` 不能省」……）。
 * 不剔的话判据会被「说明文字」自己喂饱 —— 删掉真代码、只留注释，测试照样绿。
 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

/**
 * 切一个 `const xxx = ...;` 常量定义（源码文本）。
 *
 * ⚠️ **必须支持「拼接的多行字符串」**（`"a" +\n "b"`）：第一版写的是
 * `"[^"]*";`（单行），我把常量改成两行拼接后判据直接 0 命中 ⇒ 假红。
 * 判据自己也会随代码形状失效，所以这里只认「从 `const X =` 到第一个 `;`」。
 */
const grab = (name: string) =>
  src.match(new RegExp(`const ${name} =[\\s\\S]*?;`))?.[0] ?? "";

const PANEL = "TodoPanel.svelte";
const src = stripComments(read(PANEL));

/**
 * ⭐ 2026-12-06（煊定的统一）：**看板卡片只是个容器，里面跟列表行同一份**。
 * 行内容只留一处源码（`{#snippet todoRowBody}`），两个容器各 `{@render}` 一次。
 * ⚠️ 这几把切刀是为此准备：断言不再去 `Card.Root` 里找内容（那里只有 render），
 *    否则内容一搬家就整片假红 —— 而那时很容易顺手把断言删掉（那才是真丢东西）。
 */
const snippetBody = () =>
  src.match(/\{#snippet todoRowBody\(item: TodoItem\)\}[\s\S]*?\{\/snippet\}/)?.[0] ?? "";
const cardBlock = () => src.match(/<Card\.Root[\s\S]*?<\/Card\.Root>/)?.[0] ?? "";
const renders = () => (src.match(/\{@render todoRowBody\(item\)\}/g) ?? []).length;

describe("接线不许丢（store 方法必须还有调用点）", () => {
  it("圆圈点击 → markDone（done 时**不放行**）", () => {
    expect(src, "四态圆圈的点击必须调 todoStore.markDone —— 删了就变成「点不动」")
      .toMatch(/todoStore\.markDone\(item\)/);

    // ⚠️ **done 是终态**（煊 2026-12-07 派单：「已完成不允许通过 ui 修改状态，
    //    用户可能会误触左边的圆圈改成了 pending」）。
    //    原来这里调的是 `toggleDone`：一颗裸的双向开关，done 点一下立刻变 pending，
    //    而 completedAt / approvedAt 都还在 —— 一次误触就把做好了的东西扔回待办。
    // ⚠️ 守门必须在**调用之前**：放后面等于没守（render 一遍都把状态改了）。
    // ⚠️ 2026-12-27（#1793 nested-interactive）：整行可点改成盖满行的 Button 之后，done 时点圈
    //    不再靠冒泡「落到行上」—— 圆圈自己把这一下变成「打开详情」（openItem）然后 return。
    //    判据跟着行为走：guard 的语义是「done 进不到 markDone」，不是那一行字面。
    const guard = src.search(
      /if \(item\.status === "done"\) \{\s*todoStore\.openItem\(item\);\s*return;\s*\}/,
    );
    const call = src.indexOf("todoStore.markDone(item)");
    expect(
      guard,
      '找不到 `if (item.status === "done") { todoStore.openItem(item); return; }` —— done 的圆圈必须锁死且仍能打开详情',
    ).toBeGreaterThan(-1);
    expect(call, "找不到 markDone 调用").toBeGreaterThan(-1);
    expect(guard, "守门必须在调用之前 —— 放后面等于没守").toBeLessThan(call);
  });

  it("store.markDone 自己也守一道（组件那层只是提示，绕得过去）", () => {
    // 两层守门的理由：`disabled` / 组件里的 return 都能被键盘或新的调用点绕过，
    // 而 store 是**唯一必过的门**。
    const store = stripComments(read("store.svelte.ts"));
    expect(store, "store 里必须有 markDone 且自己守 done").toMatch(
      /async function markDone\(item: TodoItem\) \{\s*if \(item\.status === "done"\) return;/,
    );
    expect(
      store,
      "不许回到双向 toggle（`item.status === \"done\" ? \"pending\" : ...`）—— 那就是这个病",
    ).not.toMatch(/item\.status === "done" \? "pending"/);
  });

  it("星标点击 → toggleStar（一份按钮，两个容器都渲染）", () => {
    // ⚠️ 两个视图**共用一份行内容**（`todoRowBody` snippet）之后，toggleStar
    //    在源码里只剩 1 处 —— 这不是丢了一个入口：入口数量由 `{@render}` 决定。
    const hits = src.match(/todoStore\.toggleStar\(item\)/g) ?? [];
    expect(hits.length, "星标按钮只有一份（在 snippet 里）").toBe(1);
    expect(renders(), "两个容器各渲染一次（少一处 = 某个视图没有星标）").toBe(2);
  });

  it("左树选中 → select；视图切换 → setViewMode", () => {
    expect(src).toMatch(/todoStore\.select\(/);
    expect(src).toMatch(/todoStore\.setViewMode\(/);
  });

  it("点整行 → openItem（列表行 + 看板卡片）", () => {
    const hits = src.match(/todoStore\.openItem\(item\)/g) ?? [];
    expect(hits.length, "两个视图都要能打开详情").toBeGreaterThanOrEqual(2);
  });
});

describe("四态圆圈还在（shadcn 没有对应组件，手搓保留）", () => {
  it("三种状态分支都还在模板里", () => {
    for (const s of ["done", "doing", "cancelled"]) {
      expect(src, `圆圈缺了 ${s} 分支 —— 三种状态会长得一模一样`).toContain(
        `item.status === "${s}"`,
      );
    }
  });

  it("doing 的缺口弧 + 慢转 keyframes 没被删", () => {
    // ⚠️ keyframes 没法用 utility 表达 ⇒ 必须留一小段 scoped CSS。
    //    弧的**静态差异**（缺口 + 琥珀）才是主信号，旋转只负责“它还活着”。
    expect(src).toMatch(/@keyframes\s+ck-spin/);
    expect(src).toMatch(/prefers-reduced-motion/);
  });
});

describe("几何坑（迁移时真踩到的，锁住）", () => {
  it("星标必须绝对定位，且 right-[19px] / top-[10px] / size-[22px] 三件套都在", () => {
    // ⚠️ 19px 的来历：★ 字形右边缘要落在距行右 24px 那条线上（= 日期右边缘）。
    //    改成 flex 兄弟 ⇒ .rx 永远短 33px ⇒ 日期“浮着没对齐”（实测差 44px）。
    expect(src).toMatch(/absolute/);
    expect(src).toMatch(/right-\[19px\]/);
    expect(src).toMatch(/top-\[10px\]/);
    expect(src).toMatch(/size-\[22px\]/);
  });

  it("左树条目必须有 text-left（不引 preflight ⇒ button 的 UA text-align:center 会露出来）", () => {
    // ⚠️ 2026-12-06 实测：不加这条，`.nm{flex:1}` 把文字撑到中间，整棵树看着都“居中”了。
    expect(src, "navItem 常量里必须含 text-left").toMatch(/const navItem = "[^"]*text-left/);
  });

  it("组行必须抵消 ghost variant 的 aria-expanded:bg-muted", () => {
    // ⚠️ 2026-12-06 实测：展开的分组行被涂上 bg-muted（oklch(0.97 0 0)），
    //    而原设计里展开**没有背景**。这条只在截图里能看出来，闸门看不见。
    expect(src).toMatch(/aria-expanded:bg-transparent/);
  });

  it("行要带 group/row —— 星标的 hover 显隐靠它", () => {
    expect(src, "星标默认 opacity-0，靠 group-hover/row:opacity-100 显出来").toMatch(
      /group-hover\/row:opacity-100/,
    );
    expect(src).toMatch(/group\/row/);
  });
});

describe("「点外面收起新建框」的判定目标还在", () => {
  it("+ 按钮带 data-create-toggle，closest() 认它", () => {
    // ⭐ 这条是迁移里最容易静默坏的一处：
    //    + 从 `<button class="tsec-add">` 换成 shadcn `Button` 后，
    //    `closest(".tsec-add")` 永远返回 null ⇒ mousedown 先把输入框收掉、
    //    click 再把它打开 —— 表现是「按 + 关不掉」，点了像没反应。
    expect(src).toMatch(/data-create-toggle/);
    expect(src).toMatch(/closest\("\.tnew-in, \[data-create-toggle\]"\)/);
  });
});

// ════════════════════════════════════════════════════════════════
// 第二阶段（2026-12-06）：看板卡片 / 空错态 / 右键菜单
// ════════════════════════════════════════════════════════════════

describe("右键菜单换成 shadcn ContextMenu", () => {
  it("三处入口（组行 / 组内列表 / 未分组列表）各自挂一个 Root", () => {
    const roots = src.match(/<ContextMenu\.Root>/g) ?? [];
    expect(roots.length, "组行 + 组内列表 + 未分组列表 = 3 处").toBeGreaterThanOrEqual(3);
  });

  it("Trigger 必须带 class=\"contents\"", () => {
    // ⚠️ 不带它，Trigger 会渲染成一个**块级 div**：树行本来是 nav 的 flex 项，
    //    中间多一层 div ⇒ 行宽/间距全变（左树看着“散开”了）。
    //    `display:contents` 让这层壳不产生盒子 —— AttachmentCard 用的也是这招。
    const hits = src.match(/<ContextMenu\.Trigger class="contents">/g) ?? [];
    expect(hits.length, "三个 Trigger 都要带 contents").toBeGreaterThanOrEqual(3);
  });

  it("菜单项拿的是**这一行**的 id，不是全局 ctxMenu", () => {
    // ⚠️ 原来菜单读的是全局 `ctxMenu` state：删对象的 id 来自「最后一次右键点在哪」。
    //    每行自己挂 Root 之后，「点完菜单、选中项又变了 ⇒ 删错对象」在结构上不可能。
    //
    // ⚠️ 判据必须**按处数**锁：列表行有两处（组内的 + 未分组的）。
    //    只锁「出现过」的话，把其中一处改成空串/别的 id 照样绿 —— 自己就踩过这个坑。
    const count = (re: RegExp) => (src.match(re) ?? []).length;
    expect(count(/ctxDelete\("list", l\.id\)/g), "两处列表行都要传 l.id").toBe(2);
    expect(count(/ctxRename\("list", l\.id, l\.name\)/g), "两处列表行都要传 l.id/l.name").toBe(2);
    expect(count(/ctxMoveOut\(l\.id\)/g), "两处列表行都要能移出分组").toBe(2);
    expect(src).toMatch(/ctxDelete\("group", entry\.group\.id\)/);
    expect(src).toMatch(/ctxRename\("group", entry\.group\.id, entry\.group\.name\)/);
  });

  it("手搓浮层不许回来（坐标 state / backdrop / 无层 CSS）", () => {
    expect(src).not.toMatch(/openCtxMenu/);
    expect(src).not.toMatch(/ctxMenu\s*=/);
    expect(src, "`.ctx-menu` 的 position:fixed 会和组件的浮层机制打架").not.toMatch(/\.ctx-menu/);
    expect(src).not.toMatch(/\.ctx-item/);
  });
});

describe("看板卡片换成 shadcn Card", () => {
  it("Card.Root 用上了", () => {
    expect(src).toMatch(/<Card\.Root/);
    expect(src).toMatch(/size="sm"/);
  });

  it("手搓 `.card` / `.ct2` / `.cm` 的 CSS 必须一条不剩", () => {
    // ⚠️ 无层 CSS 永远赢 `@layer utilities` ⇒ 留着旧规则，新写的 utility 静默失效。
    expect(src).not.toMatch(/^\s*\.card \{/m);
    expect(src).not.toMatch(/^\s*\.card\./m);
    expect(src).not.toMatch(/^\s*\.ct2 \{/m);
    expect(src).not.toMatch(/^\s*\.cm \{/m);
    expect(src).not.toMatch(/^\s*\.col-empty \{/m);
  });

  it("#1793 nested-interactive：看板卡片不再挂 role=button/tabindex（改一颗盖满卡的 Button 开详情）", () => {
    const cardBlock = src.match(/<Card\.Root[\s\S]*?<\/Card\.Root>/)?.[0] ?? "";
    expect(cardBlock, "Card.Root 段得先能切出来（切不到后面全是假绿）").not.toBe("");

    // ⚠️ Card 里有 .ck / 星标两颗真 button —— 外层再挂 role=button + tabindex 就是 nested-interactive。
    expect(cardBlock).not.toMatch(/role="button"/);
    expect(cardBlock).not.toMatch(/tabindex=/);
    expect(cardBlock).not.toMatch(/onkeydown/);

    // 整卡可点 = 一颗盖满卡的 ghost Button（真 <button>，Enter/Space 原生就有）
    expect(cardBlock).toMatch(
      /<Button\s+variant="ghost"\s+class="pointer-events-auto absolute inset-0[^"]*"[^>]*data-testid="todo-card-open"/,
    );
    expect(cardBlock).toMatch(/todoStore\.openItem\(item\)/);
    // ring-inset：Card 是 overflow-hidden —— 环画在外侧会被裁掉
    expect(cardBlock).toMatch(/ring-inset/);
  });
});

describe("空态 / 错误态：三处空态共用一个壳", () => {
  it("emptyBox 是唯一的空态壳（废纸篓 + 主内容区）", () => {
    // ⚠️ 共用是为了**形状一致**：空有好几种原因，但不该长得像好几种坏法。
    expect(src).toMatch(/const emptyBox =/);
    const uses = src.match(/class=\{emptyBox\}/g) ?? [];
    expect(uses.length, "至少两处（废纸篓空 + 列表/智能视图空）").toBeGreaterThanOrEqual(2);
  });

  it("三种空（全局没待办 / 列表空 / 智能视图没命中）的分支还在", () => {
    expect(src).toMatch(/todo\.emptyList/);
    expect(src).toMatch(/todo\.emptySmart/);
    expect(src).toMatch(/todo\.empty\.title/);
  });

  it("错误态用仓里既有的 destructive 那套（不是自造一个红盒子）", () => {
    // 同 UpdateDialog / RemoveDialog / InstallDialog：border-destructive/40 + bg-destructive/5
    expect(src).toMatch(/border-destructive\/40/);
    expect(src).toMatch(/bg-destructive\/5/);
    expect(src).toMatch(/todoStore\.refresh\(\)/);
  });

  it("`.empty` / `.err` / `.loading` 的旧 CSS 不许留", () => {
    expect(src).not.toMatch(/^\s*\.empty \{/m);
    expect(src).not.toMatch(/^\s*\.empty h3/m);
    expect(src).not.toMatch(/^\s*\.err \{/m);
    expect(src).not.toMatch(/^\s*\.loading \{/m);
  });
});

/**
 * ⭐ 第二阶段的**产品规则**：done 的「淡」和「划线」是两件事。
 *
 * 煊 2026-12-06 拍板：**审批通过才划线**（没通过的 done 不划）。
 * 这条规则最容易被「顺手简化」回 status === "done" ? "line-through"，
 * 而简化之后界面**看着还挺正常** —— 这就是它必须进闸门的原因。
 */
describe("done 的审批语义：通过才划线，未通过挂「待审批」", () => {
  it("列表行：划线只挂在 .rt.done.approved 上，`.rt.done` 自己不许带", () => {
    // ⚠️ 只看样式段，且按块切 —— 别用全文件 not.toMatch(/line-through/)：
    //    `.rt.cancelled` 本来就该划线（“不用做了”），全文件判会把它误伤。
    const css = src.slice(src.lastIndexOf("<style"));
    const doneBlock = css.match(/\.rt\.done \{([^}]*)\}/)?.[1] ?? "";
    expect(doneBlock, "`.rt.done { ... }` 这一块得先能切出来（切不到后面全是假绿）").not.toBe("");
    expect(doneBlock, "done 的淡色还在").toMatch(/color:/);
    expect(doneBlock, "`.rt.done` 不许自带划线 —— 那是「审批通过」的信号").not.toMatch(
      /line-through|text-decoration/,
    );

    const approvedBlock = css.match(/\.rt\.done\.approved \{([^}]*)\}/)?.[1] ?? "";
    expect(approvedBlock, "通过之后必须有划线").toMatch(/line-through/);

    // cancelled 仍然划线（它不是“做到了”，是“不用做了”）
    const cancelledBlock = css.match(/\.rt\.cancelled \{([^}]*)\}/)?.[1] ?? "";
    expect(cancelledBlock, "cancelled 的划线别被顺手删了").toMatch(/line-through/);
  });

  it("列表行：approved 这个 class 由 isApproved(item) 驱动（不是自己写 approvedAt）", () => {
    expect(src).toMatch(/class:approved=\{isApproved\(item\)\}/);
    // ⚠️ 判据只留一个入口：源码里不许出现「自己拼 approvedAt !== null」这种第二套判据
    expect(src).not.toMatch(/approvedAt\s*[!=]==?\s*null/);
  });

  it("看板卡片：划线也由 isApproved 决定（跟列表行同一处源码）", () => {
    // ⚠️ 内容共用之后这个问题的形状变了：
    //    只查 Card.Root 段会假红（那里只有 `{@render}`）；
    //    只查全文件会假绿（列表行那份在，卡片却可能没渲染它）。两个一起才算数。
    const body = snippetBody();
    expect(body, "snippet 切不出来 ⇒ 后面的断言全是假绿").not.toBe("");
    expect(body).toMatch(/class:approved=\{isApproved\(item\)\}/);
    expect(
      body,
      "`status === done 就直接 line-through` 的老写法回来 = 待审批的条目也被划掉了",
    ).not.toMatch(/item\.status === "done"\s*\?\s*"text-muted-foreground line-through"/);
    expect(cardBlock(), "看板容器里必须渲染共用内容").toMatch(/\{@render todoRowBody\(item\)\}/);
  });

  it("「待审批」徽标：条件与样式只有一份，两个容器都渲染", () => {
    expect(src, "pendingChip 常量得在").toMatch(/const pendingChip =/);
    const uses = src.match(/class=\{pendingChip\}/g) ?? [];
    // ⚠️ 2 → 1：从「两处各写一份」变成「一份共用」—— 这正是这次统一的成果。
    expect(uses.length, "徽标只有一处（snippet 内）").toBe(1);
    expect(renders(), "两个容器各渲染一次").toBe(2);
    // 出现条件必须是 isPendingApproval（不是 status === done —— 那会把已通过的也标上）
    const gates = src.match(/isPendingApproval\(item\)/g) ?? [];
    // ⚠️ 2 → 1（2026-12-06 煊拍板 chip 挪到标题后面）：chip 已经不是元信息行的内容了，
    //    元信息行的渲染条件里也就不该再有它 —— 留着会让「只有待审批、其余元信息全空」
    //    的条目渲染出一条空行（margin-top 5px 的空白）。
    // ⚠️ 这不是放水：同时新增了下面那条「chip 在标题行里」的判据来锁新形状。
    expect(gates.length, "只剩 chip 自己的渲染条件一处").toBe(1);
    expect(src).toMatch(/todo\.badge\.pendingReview/);
  });

  it("「待审批」chip 跟在**标题后面**，不在元信息行右端（煊 2026-12-06 拍板）", () => {
    // 病史：chip 原来住在 `.meta-tail`（元信息行最右），跟截止日期抢同一块地方 ——
    //      日期一变长（`今天` / `3 天后` / `2026-12-31`）两样东西就在右端互相挤，窄列更明显。
    //      煊的原话：「放到右下角以后会跟截止日期的时间撞车」。
    const body = snippetBody();
    expect(body, "切不出 todoRowBody（后面全是假绿）").not.toBe("");

    const iLine = body.indexOf('class="rt-line"');
    const iChip = body.indexOf("class={pendingChip}");
    const iRm = body.indexOf('class="rm"');
    expect(iLine, "标题行 `.rt-line` 得在").toBeGreaterThan(-1);
    expect(iChip, "`pendingChip` 得在").toBeGreaterThan(-1);
    expect(iRm, "元信息行 `.rm` 得在").toBeGreaterThan(-1);
    expect(iLine < iChip, "chip 必须在标题行里（不是元信息行）").toBe(true);
    expect(iChip < iRm, "chip 必须在元信息行**之前**（DOM 顺序 = 视觉顺序）").toBe(true);

    // ⚠️ chip 不许进 `.rt` —— `.rt.done.approved` 的 `line-through` 会把它划掉，
    //    而 chip 恰恰在说「还没审批」，被划掉就自相矛盾。
    //    判法：chip 之前最近的那个 `</div>`，必须正好就是标题块的闭合标签。
    const rtClose = body.indexOf("</div>", body.indexOf("{item.content}"));
    expect(rtClose, "标题块的闭合标签得切得出来").toBeGreaterThan(-1);
    const closeBeforeChip = body.lastIndexOf("</div>", iChip);
    expect(closeBeforeChip, "chip 前面找不到闭合标签（它被塞进标题元素里了？）").toBeGreaterThan(-1);
    expect(closeBeforeChip, "chip 被包进 `.rt` 了 —— 会被划线穿过").toBe(rtClose);

    // 反向：`.meta-tail` 里只剩日期，不许再有 chip
    const metaTail = body.match(/<div class="meta-tail">[\s\S]*?<\/div>/)?.[0] ?? "";
    expect(metaTail, "切不出 meta-tail").not.toBe("");
    expect(metaTail, "chip 不许回到元信息行右端（会跟日期撞车）").not.toContain("pendingChip");

    // CSS 那一侧：星标让位的 30px 得跟着 chip 上来的这一层。
    const css = src.slice(src.lastIndexOf("<style"));
    const lineBlock = css.match(/\.rt-line \{([^}]*)\}/)?.[1] ?? "";
    expect(lineBlock, "切不出 `.rt-line` 规则（后面是假绿）").not.toBe("");
    expect(lineBlock, "标题行的星标让位（30px）得在这一层").toMatch(/padding-right:\s*30px/);
    expect(lineBlock, "chip 也在这行里，得让开星标").toMatch(/display:\s*flex/);

    const rtBlock = css.match(/\n  \.rt \{([^}]*)\}/)?.[1] ?? "";
    expect(rtBlock, "切不出 `.rt` 规则").not.toBe("");
    expect(rtBlock, "`.rt` 自己不许再留 padding-right —— chip 会跑到星标底下").not.toMatch(
      /padding-right/,
    );
    expect(rtBlock, "标题要能收缩（否则长标题把 chip 挤出容器）").toMatch(/min-width:\s*0/);
    expect(rtBlock, "标题不许 flex:1 —— 那会把 chip 推回行最右").not.toMatch(/flex:\s*1;/);

    expect(css, "划线不许挂到 `.rt-line` 上（那会划到 chip）").not.toMatch(
      /\.rt-line[^{]*\{[^}]*line-through/,
    );
  });

  it("style 段花括号平衡、`.rt-line` 写在顶层（CSS Nesting 会把它静默变成后代选择器）", () => {
    // 2026-12-06 真踩（疼了）：插入 `.rt-line` 规则时，旧 `.rt {` 的**空壳留在了它前面** ⇒
    //   CSS Nesting 把 `.rt-line` 解析成 `.rt .rt-line`，而 `.rt-line` 是 `.rt` 的**父**元素
    //   ⇒ 选择器永远匹配不到 ⇒ `display:flex` **静默失效** ⇒ chip 掉到标题下一行。
    //   ⚠️ 编译器不报错：嵌套语法本身合法。只有“量 computedStyle”或“看截图”能发现。
    //   ⇒ 这两条是那个病的最小捕手（一个抄花括号，一个看嵌套深度）。
    const css = src.slice(src.lastIndexOf("<style"));
    const opens = (css.match(/\{/g) ?? []).length;
    const closes = (css.match(/\}/g) ?? []).length;
    expect(opens, "style 段花括号不平衡 —— 多出来的那条规则会被 Nesting 吞掉").toBe(closes);

    const i = css.indexOf(".rt-line {");
    expect(i, "切不出 `.rt-line` 规则").toBeGreaterThan(-1);
    const before = css.slice(0, i);
    expect(
      (before.match(/\{/g) ?? []).length,
      "`.rt-line` 被写进别的规则里了（Nesting ⇒ 后代选择器 ⇒ 样式静默失效）",
    ).toBe((before.match(/\}/g) ?? []).length);
  });

  it("「待审批」两处（面板 / 抽屉）用同一套颜色 token —— 不许各自漂", () => {
    // ⚠️ 这条锁的是**产品口径**，2026-12-06 煊拍板：待审批 = warning 琥珀、已通过 = 绿、
    //    两处都实线。之前面板是灰虚线、抽屉是绿实线 —— 同一个 i18n key 两副长相。
    //    锁「两边 token 集合相同」而不是锁字面 class：谁改了一边没改另一边就红。
    const pick = (body: string) => (body.match(/--[\w-]+/g) ?? []).sort().join(",");
    const panelTokens = pick(grab("pendingChip"));
    expect(panelTokens, "面板 pendingChip 没引到任何 token（grab 失效？）").not.toBe("");

    const drawerSrc = stripComments(read("TodoDrawer.svelte"));
    const drawerBody = drawerSrc.match(/const reviewPendingChip =[\s\S]*?;/)?.[0] ?? "";
    expect(drawerBody, "抽屉那边的 reviewPendingChip 常量找不到").not.toBe("");

    expect(
      pick(drawerBody),
      "面板与抽屉的「待审批」必须引用**同一组** token —— 不一致就说明只改了一边" +
        "（待审批=warning 琥珀，是煊 2026-12-06 定的）",
    ).toBe(panelTokens);

    // 语义另一半：待审批**必须是 warning 琥珀**，不许回绿——
    // 「绿 badge 让人觉得不用注意」，而待审批恰恰是要人去点通过/打回的。
    expect(panelTokens, "待审批应引用 warning 那套（--brand-*）").toContain("--brand-line");
    expect(panelTokens).toContain("--brand-soft");
    expect(panelTokens, "待审批不许用绿（--ok-*）—— 绿=已通过").not.toContain("--ok");

    // 且必须是实线：`border-dashed` 是旧口径（虚线 = 未定），煊改成实线 + 颜色区分。
    expect(grab("pendingChip"), "待审批用实线（虚线口径已推翻）").not.toContain("dashed");
  });

  it("文案在 zh / en 两边都有（i18n 闸门之外的第二道确认）", () => {
    const zh = read("../i18n/messages/zh.ts");
    const en = read("../i18n/messages/en.ts");
    expect(zh).toMatch(/pendingReview:/);
    expect(en).toMatch(/pendingReview:/);
  });

  it("卡片专用的 `.cm-lead` 已消失（渐隐那套现在只有 `.meta-lead` 一份）", () => {
    // ⚠️ 内容统一之后，卡片不再有自己的溢出容器 —— 留着 .cm-lead 就是第二套布局。
    expect(src, "`.cm-lead` 还在 = 又长出第二种元信息布局").not.toMatch(/cm-lead/);
    const css = src.slice(src.lastIndexOf("<style"));
    const metaLead = css.match(/\.meta-lead \{([^}]*)\}/)?.[1] ?? "";
    expect(metaLead, "`.meta-lead` 得先能切出来（切不到后面是假绿）").not.toBe("");
    expect(metaLead, "min-width:0 是 mask 生效的前提").toMatch(/min-width:\s*0/);
    expect(metaLead, "得有 mask-image 渐隐（硬切会吃掉半个标签）").toMatch(/mask-image/);
  });
});

/**
 * ⭐ 矮/窄视口才暴露的两条几何（2026-12-06 第二阶段真踩到）：
 * 大窗口截图一切正常，792×516 才看见卡片被压扁、日期被压成竖排。
 * ⚠️ 这两条是**源码锁**（class 还在不在），不是「真压扁了没有」的观测 ——
 *    真的观测是那次 DOM 测量（card.clientHeight 38 / scrollHeight 91），PR 里另附。
 */
describe("卡片在矮/窄视口下的几何保护", () => {

  it("卡片带 shrink-0（否则列装不下时被压扁，而不是让列滚动）", () => {
    // ⚠️ 必须只切 **Card.Root 的开标签** —— 第一版写成 cardBlock().toMatch(/shrink-0/)，
    //    结果被卡片里**星标按钮**的 `shrink-0` 喂饱了：把 Card.Root 上的删掉，测试照样绿。
    //    （负向注入当场抓到，正是它存在的意义：判据被别处喂饱 = 假绿。）
    const openTag = cardBlock().match(/<Card\.Root[\s\S]*?>/)?.[0] ?? "";
    expect(openTag, "Card.Root 开标签得切出来").not.toBe("");
    const cls = openTag.match(/class="([^"]*)"/)?.[1] ?? "";
    expect(cls, "Card.Root 的 class 里要有 shrink-0").toMatch(/\bshrink-0\b/);
  });

  it("日期不会被压成竖排：靠共用的 `.meta-tail`（flex:0 0 auto）", () => {
    // ⚠️ 这条原来是「卡片日期带 shrink-0/whitespace-nowrap」—— 那是**第二套**保护，
    //    因为卡片当时有自己的一份元信息行（`.cm`）。内容统一之后那张皮没了：
    //    日期只活在 `.meta-tail` 里，保护也只剩这一份 ⇒ 更不容易漂。
    //    实测过坏法：卡片窄到 190px 时「2 天后」被压成竖排四行。
    const body = snippetBody();
    expect(body, "snippet 切不出来 ⇒ 下面全是假绿").not.toBe("");
    expect(body, "日期必须挂在共用的 .meta-tail 里").toMatch(/class="meta-tail"/);
    const css = src.slice(src.lastIndexOf("<style"));
    const tail = css.match(/\.meta-tail \{([^}]*)\}/)?.[1] ?? "";
    expect(tail, "`.meta-tail` 得先能切出来").not.toBe("");
    expect(tail, "日期默认 flex-shrink:1 ⇒ 列一窄就被压成竖排").toMatch(/flex:\s*0 0 auto/);
    expect(tail, "数字等宽才好扫").toMatch(/tabular-nums/);
  });
});

/**
 * ⭐ 「条目上要显示什么标记」（煊 2026-12-06 第二阶段的原话）。
 *
 * 笔记条数不是点缀：`todo_note` 是详情抽屉的主体，但列表/看板上
 * 「有 3 条笔记」和「一条没跟进」长得完全一样 —— 属于**信息缺失**。
 */
describe("笔记条数徽标（列表行 + 看板卡片）", () => {
  it("noteChip 是唯一一条常量，只写一份", () => {
    expect(src).toMatch(/const noteChip =/);
    const uses = src.match(/class=\{noteChip\}/g) ?? [];
    expect(uses.length, "内容只有一份（snippet 内）").toBe(1);
    expect(renders(), "两个容器各渲染一次").toBe(2);
  });

  it("只在有笔记时才出现（0 条不占位）", () => {
    const gates = src.match(/item\.notes\.length > 0/g) ?? [];
    // 一处渲染条件 + 一处元信息行显示条件（后者见下一条）
    expect(gates.length, "恰好 2 处：渲染条件 + 元信息行条件").toBe(2);
  });

  it("列表行的元信息行显示条件里带上 notes（否则只有笔记的条目整行元信息都不渲染）", () => {
    // ⚠️ 这条是**真踩过的风险**：元信息行挂在 `{#if author || assignee || tags || due}` 上，
    //    新加的笔记数不在条件里 ⇒ 那条只有笔记的待办，笔记数**永远看不见**。
    //    （纯「加了个 span」的改动最容易漏这一处，而漏了之后测试和界面都看不出。）
    // ⚠️ 锚点必须够长：第一版写成 `\{#if marks\(item\)\.author...`，命中的是**看板卡片**
    //    里那个单条件 `{#if marks(item).author !== null}`，于是这条永远红、且红在下游。
    //    加上 `|| marks(item).assignee` 才唯一指向列表行的长条件。
    const metaRow =
      src.match(/\{#if marks\(item\)\.author !== null \|\| marks\(item\)\.assignee[\s\S]{0,300}?\}/)?.[0] ??
      "";
    expect(metaRow, "元信息行的 if 条件得切出来（切不到说明形状变了）").not.toBe("");
    expect(metaRow).toMatch(/item\.notes\.length > 0/);
  });

  it("读屏/悬停拿得到完整语义（图标本身 aria-hidden）", () => {
    // ⚠️ {0,600} 不能压太小：真实跨度约 380（第一版写 320 ⇒ 0 命中假红）。
    const chips = src.match(/class=\{noteChip\}[\s\S]{0,600}?<\/span>/g) ?? [];
    expect(chips.length, "唯一那处 noteChip 得能切出来").toBe(1);
    for (const chip of chips) {
      expect(chip).toMatch(/aria-label=\{t\(\)\.todo\.badge\.noteCount/);
      expect(chip).toMatch(/title=\{t\(\)\.todo\.badge\.noteCount/);
      // 图标是装饰，读屏不该念出 SVG 的路径名
      expect(chip).toMatch(/aria-hidden="true"/);
    }
  });

  it("文案 zh / en 双边都有 noteCount", () => {
    expect(read("../i18n/messages/zh.ts")).toMatch(/noteCount:/);
    expect(read("../i18n/messages/en.ts")).toMatch(/noteCount:/);
  });
});

/**
 * ⭐ 标签徽标：`.tag`（19 行 scoped）→ shadcn `Badge` + `tagChip`（2026-12-06，#1382）。
 *
 * 这一格有四个尺寸约束，每一个都是**功能性**的（不是口味），掉一个就有具体坏法：
 *
 * | 掉哪个 | 坏成什么样 |
 * |---|---|
 * | `h-4` | `Badge` 默认 `h-5`(20px) 把 32px 的元信息行顶高 |
 * | `text-[length:--fs-label]` | 默认 12px，跟旁边的 10px `.mk` 混排 |
 * | `max-w-[190px]` | 单个超长标签吃掉整行元信息 |
 * | `text-ellipsis` | 超 190px 硬切而不是省略号 |
 *
 * ⚠️ 这些约束原本靠无层 scoped CSS。换成 utility 之后规则**不再自证存在**，
 *    所以要拿源码断语言钉一遍 —— 否则下次谁“清理一下多余的 class”就静默丢了。
 */
describe("标签徽标（.tag → shadcn Badge）", () => {
  it("旧的 scoped `.tag` 规则不许留（无层 CSS 会压住 utility，静默失效）", () => {
    expect(
      src,
      "`.tag {` 回到 scoped 里 = 这次的 utility 全部静默不生效（不报错、不警告）",
    ).not.toMatch(/^\s*\.tag\s*\{/m);
  });

  it("标签只写一份（snippet 内），两个容器都渲染它", () => {
    expect(src).toMatch(/const tagChip =/);
    const uses = src.match(/class=\{tagChip\}/g) ?? [];
    // ⚠️ 2 → 1 是**结构变化**（两个视图共用一份行内容），不是断言放水。
    //    真正的"两处都挂"由下面的 renders()=2 保证。
    expect(uses.length, "内容只有一份（snippet 内）").toBe(1);
    expect(renders(), "两个容器各渲染一次").toBe(2);
    expect(src, "手搓的 `<span class=\"tag\">` 不许回来").not.toMatch(/class="tag"/);
    // ⚠️ 形状判据：标签必须**有底色块**（“标签有底色块、标记是纯文字，靠形状区分”）。
    const badges = src.match(/<Badge variant="secondary" class=\{tagChip\}>/g) ?? [];
    expect(badges.length, '标签必须带 variant="secondary"（有底色块，跟纯文字 .mk 区分）').toBe(1);
  });

  it("tagChip 锁住这四处尺寸（每处掉都有具体坏法）", () => {
    const chip = grab("tagChip");
    expect(chip, "切不出 tagChip 说明形状变了（切不到就别信别的子断言）").not.toBe("");
    const required: Array<[string, string]> = [
      ["h-4", "不压 Badge 默认的 h-5(20px) 就把 32px 的元信息行顶高"],
      [
        "text-[length:var(--fs-label)]",
        "Badge 默认 text-xs(12px)，会跟旁边 10px 的 .mk 混排",
      ],
      ["max-w-[190px]", "单个超长标签会吃掉整行元信息"],
      ["text-ellipsis", "超 190px 要出省略号，不是硬切（Badge 不自带这个）"],
      [
        "text-[color:var(--text-3)]",
        "用 secondary 默认色的话暗色下标签比标题还亮（对比度 18.18 vs 15.26）",
      ],
      ["bg-[var(--sunken)]", "底色要收 legion token，不然暗色是 oklch(0.269)"],
    ];
    for (const [cls, why] of required) {
      expect(chip.includes(cls), `tagChip 少了 \`${cls}\`：${why}`).toBe(true);
    }
  });

  it("不把 Badge base 已有的类再拄一遍（那会让判据去锁冗余）", () => {
    // ⚠️ 这条防的是我自己的一个反射：看到样式就先把所有属性写满。
    //    写 `shrink-0` / `overflow-hidden` 在 Badge 上是**冗余**——
    //    删了渲染不变，却会让“有没有写”成为假判据。
    const chip = grab("tagChip");
    for (const redundant of ["shrink-0", "overflow-hidden", "whitespace-nowrap"]) {
      expect(chip.includes(redundant), `Badge base 已有 \`${redundant}\`，不用重写`).toBe(
        false,
      );
    }
  });
});

/**
 * ⭐ 改名输入框 / 标题编辑输入框：手捧 `<input>` + scoped CSS → shadcn `Input`（#1382）。
 *
 * ## 为什么这两处最危险
 *
 * 它们不只是"换个长相"——它们带着**两个用真实鼠标才暴露过的交互 bug 的修法**：
 * ① 连开三枪的聚焦（`focusOnMount`）：双击进改名，只打 rAF + 0ms 时**聚焦失败**；
 * ② `padding` + 负 `margin`：让编辑态文字跟静态标题**逐像素重合**，切换时不跳。
 *
 * 换组件最容易丢的就是这种"没有视觉证据的修法"。所以每一条都锁住。
 */
describe("改名 / 标题输入框 → shadcn Input", () => {
  it("旧的 scoped `.rename-input` / `.title-input` 不许留", () => {
    expect(src).not.toMatch(/^\s*\.rename-input\s*\{/m);
    expect(src).not.toMatch(/^\s*\.title-input\s*\{/m);
  });

  it("四处都用 `Input`（不再手捧裸 <input>），且都带 type=text", () => {
    expect(src, "裸 <input> 不许回来（check:tokens 的裸元素闸门也会拦）").not.toMatch(
      /<input\s*\n?\s*class=\{(renameInput|titleInput)\}/,
    );
    const renameUses = src.match(/class=\{renameInput\}/g) ?? [];
    expect(renameUses.length, "左树三处改名（分组 / 组内列表 / 未分组列表）").toBe(3);
    expect(src.match(/class=\{titleInput\}/g) ?? [], "内容区标题一处").toHaveLength(1);
  });

  it("四处都保留聚焦行为 —— 用 {@attach}（`use:` 在组件上编译不过）", () => {
    // ⚠️ 这不是风格问题：Svelte 5 对组件上的 `use:` 直接报
    //    "This type of directive is not valid on components"（我实测过）。
    //    改回 `use:focusOnMount` 的话，编译期就红 —— 但**编译期红不代表
    //    下一个人不会把它删掉改成 bind:this + 只 focus 一次**（那样双击进来的
    //    聚焦会重新坏掉，而且只有在真实鼠标下才看得见）。
    expect(src).toMatch(/const focusAttach = \(shouldFocus: boolean\) =>/);
    const attaches = src.match(/\{@attach focusAttach\(/g) ?? [];
    expect(attaches.length, "三处树内 + 一处标题").toBe(4);
    // 三枪逻辑一个字都不许少
    expect(src).toMatch(/requestAnimationFrame\(grab\)/);
    expect(src).toMatch(/setTimeout\(grab, 0\)/);
    expect(src).toMatch(/setTimeout\(grab, 40\)/);
  });

  it("改名框钉住 18px 高（改名时整棵树不抖）", () => {
    const chip = src.match(/const renameInput =[\s\S]*?;/)?.[0] ?? "";
    expect(chip, "切不出 renameInput 说明形状变了").not.toBe("");
    expect(chip).toMatch(/h-\[18px\]/);
  });

  it("两个输入框在暗色下都要盖掉 Input 的 `dark:bg-input/30`", () => {
    // ⚠️ 实测踩到：`Input` base 带 `dark:bg-input/30`，暗色下**压过** `bg-transparent`
    //    ⇒ 改名框底色变成 oklab(1 0 0 / 0.045)（半透明白），而原设计是**完全透明**。
    //    不量 computedStyle 根本看不出来（暗色面板上一点点白很不起眼）。
    for (const name of ["renameInput", "titleInput"]) {
      const chip = grab(name);
      expect(chip, `${name} 切不出来`).not.toBe("");
      expect(chip, `${name} 少了暗色背景覆盖（会被 dark:bg-input/30 吃掉）`).toMatch(
        /dark:bg-(transparent|\[var\(--sunken\)\])/,
      );
    }
  });

  it("`leading-[18px]` 必须写在 `text-[length:...]` 之后（否则被 cn() 吃掉）", () => {
    // ⚠️⚠️ 这是 tailwind-merge 的真坑（2026-12-06 实测）：
    //    `cn()` 里跑 twMerge，它把 `text-[length:var(...)]` 归到「字号（可含行高）」那组，
    //    ⇒ 写在前面的 `leading-[18px]` 会被**静默丢弃**（不在 DOM classList 里，
    //    computedStyle.lineHeight 变回 `normal`）。不报错、不警告、闸门全绿。
    const chip = src.match(/const renameInput =[\s\S]*?;/)?.[0] ?? "";
    const lh = chip.indexOf("leading-[18px]");
    const fs = chip.indexOf("text-[length:var(--fs-name)]");
    expect(lh, "renameInput 里没有 leading-[18px]").toBeGreaterThan(-1);
    expect(fs).toBeGreaterThan(-1);
    expect(lh, "leading 必须排在 text-[length:] 之后，否则被 cn() 吃掉").toBeGreaterThan(fs);
  });

  it("标题编辑态：文字位置跟静态标题重合（实测 dLeft=0 / dTop=0）", () => {
    // ⚠️ 这条背后有一次真测：静态标题是**带 `px-1.5 py-0.5` 的 Button**，
    //    所以旧配方 `-mx-1.5 -my-0.5` 会**过度补偿**（实测文字左挂 6px、上挂 3px）。
    //    扫 margin 得：水平 `0` → 文字 left 正对；垂直 `1px` → 文字 top 正对。
    //    ⇒ 现在是「不加水平 margin + `mt-px`」。
    const chip = src.match(/const titleInput =[\s\S]*?;/)?.[0] ?? "";
    expect(chip, "切不出 titleInput").not.toBe("");
    expect(chip, "负水平 margin 会重新造成 6px 跳动").not.toMatch(/-mx-1\.5/);
    expect(chip, "负垂直 margin 会重新造成 3px 跳动").not.toMatch(/-my-0\.5/);
    expect(chip).toMatch(/\bmt-px\b/);
  });
});

/**
 * ⭐⭐ **Tailwind 的 `text-[var(...)]` 是歧义写法** —— 2026-12-06 真踩到（#1382）。
 *
 * `text-*` 同时是「字号」和「文字颜色」两个工具类的前缀，`var(...)` 不携带类型，
 * 引擎只能猜。猜错的后果是**静默**的：不报错、不告警、`check:tailwind-classes`
 * 也照样绿（它查类名存不存在，查不出“存在但没生效”），最终表现是
 * 「这行字看着比旁边大一号」—— 人会去怀疑设计，不会去怀疑 utility。
 *
 * 我写了三处 `text-[var(--fs-label)]`（意图 10px），实测全是 **12px**。
 * ⇒ 判据必须禁掉这种写法本身，而不是只锁某几行的值。
 */
describe("字号变量必须带类型前缀（text-[length:...]）", () => {
  it("源码里不许出现 `text-[var(...)]` 这种歧义写法", () => {
    const offenders = src.match(/text-\[var\([^\]]*\)\]/g) ?? [];
    for (const o of offenders) {
      expect(o, "`text-[var(...)]` 会被引擎猜成颜色，字号静默不生效").toBe("");
    }
  });

  it("用变量的字号都写成 text-[length:var(...)]", () => {
    const lengths = src.match(/text-\[length:var\(--fs-[a-z]+\)\]/g) ?? [];
    expect(lengths.length, "pendingChip + noteChip + 看板元信息行，至少 3 处").toBeGreaterThanOrEqual(3);
  });
});

/**
 * ⭐ **窄内容区只看列表**（煊 2026-12-06 拍板）。
 *
 * 看板三列在窄容器里本来就不成立（卡片被压扁 / 文字被裁 / 日期竖排，
 * 三条都是这一单真踩到的）。与其修三种挤压现形，不如小窗口干脆不给看板。
 */
describe("窄内容区降级：不给看板，且不动用户的选择", () => {
  it("showBoard 是唯一的看板判据（渲染分支 / board-mode 都走它）", () => {
    expect(src).toMatch(/const showBoard = \$derived\(/);
    // ⚠️ 这两处**必须**用 showBoard。写回 `todoStore.viewMode === "board"` 意味着
    //    窄窗口下渲染列表、却还挂着 board-mode（overflow:hidden）⇒ 列表滚不动。
    expect(src).toMatch(/\{:else if showBoard\}/);
    expect(src).toMatch(/class:board-mode=\{showBoard/);
    // 反向：不许再有裸的 viewMode === "board" 当渲染/样式条件。
    // ⚠️ 必须**先剔掉 showBoard 自己的定义行** —— 第一版没剔，于是把唯一合法的那处
    //    判红了（判据把它的目标本身当成了违规），红在下游、看着像代码错。
    const withoutDef = src.replace(/const showBoard = \$derived\([^;]*\);/, "");
    expect(
      withoutDef,
      "`todoStore.viewMode === \"board\"` 又出现了 —— 该走 showBoard",
    ).not.toMatch(/todoStore\.viewMode === "board"/);
  });

  it("内容区实测宽度驱动窄判定（bind:clientWidth，不是瞎猜窗口宽）", () => {
    expect(src).toMatch(/bind:clientWidth=\{bodyW\}/);
    expect(src).toMatch(/const narrow = \$derived\(bodyW > 0 && bodyW < BOARD_MIN_CONTENT_W\)/);
  });

  it("降级只降显示 —— 窄的时候绝不去改 todoStore.viewMode", () => {
    // ⚠️ 这条是**产品的核心承诺**：缩窄看到列表、拉宽回到看板，选择不吃掉。
    //    如果哪天有人写成「narrow 时 setViewMode("list")」，这条会红。
    const lines = src.split("\n");
    const bad = lines.filter(
      (l) => /setViewMode/.test(l) && /narrow|bodyW|showBoard/.test(l),
    );
    expect(bad, `窄判定里不许调 setViewMode：${bad.join(" / ")}`).toHaveLength(0);
    // setViewMode 只应该出现在用户的 onValueChange 里（一次）
    const calls = src.match(/todoStore\.setViewMode\(/g) ?? [];
    expect(calls.length, "只该有一处（点切换按钮）").toBe(1);
  });

  it("窄的时候连视图切换按钮一起收起（不留下「按钮在、但不生效」）", () => {
    const head = src.match(/<div class="chead">[\s\S]*?\{#if !narrow\}[\s\S]*?<ToggleGroup\.Root/)?.[0] ?? "";
    expect(head, "ToggleGroup 得被 `{#if !narrow}` 包着").not.toBe("");
  });
});



/**
 * ⭐⭐ 2026-12-06（煊定的统一）：**看板卡片只是个容器，里面跟列表行同一份**。
 *
 * 原来两处 markup 各写各的，一天之内漂了三次：
 * ① 日期在卡片里被压成竖排（列表行有 flex:0 0 auto，卡片没有）
 * ② 笔记条数只有列表行渲染（卡片的元信息行挂在另一个条件上）
 * ③ done 划线在卡片里是另一套 class 表达式
 * ⇒ 抽成 `{#snippet todoRowBody}`：同一份内容只留一个入口，容器各自保留。
 */
describe("看板卡片 = 容器，内容与列表行同一份", () => {
  it("行内容只有一处源码（snippet 恰好一个、圆圈 markup 恰好一处）", () => {
    const snippets = src.match(/\{#snippet todoRowBody\(item: TodoItem\)\}/g) ?? [];
    expect(snippets.length, "只许一个 snippet（两个就又是两份）").toBe(1);
    expect(src.match(/class="ck"/g) ?? [], "四态圆圈只许出现一次").toHaveLength(1);
    expect(src.match(/class="rx"/g) ?? [], "行内容主体只许出现一次").toHaveLength(1);
  });

  it("两个容器各渲染一次：列表行（.row）+ 看板卡片（Card.Root 里的 .row）", () => {
    expect(renders(), "两处 render").toBe(2);
    // 卡片容器：Card.Root 里包一层 .row，容器本身仍是那张"纸"
    const card = cardBlock();
    expect(card, "Card.Root 段得能切出来").not.toBe("");
    expect(card).toMatch(/class="row group\/row"/);
    expect(card, "Card 自己的 padding 要让给 .row（否则两种形态行内边距不一致）").toMatch(
      /class="[^"]*\bp-0\b[^"]*"/,
    );
    expect(card, "卡片必须保留 shrink-0（列装不下时要滚动，不是被压扁）").toMatch(/shrink-0/);
    expect(card, "p-0 之后圆角裁切全靠 Card 的 overflow-hidden").toMatch(/overflow-hidden/);
  });
});
/**
 * ⭐ 星标净空（2026-12-06 煊拍板）：标题 / 日期在右边要给星标让位。
 *
 * # 为什么这条是「算出来的」而不是「锁 30px」
 *
 * 这条几何原来是 12px，换的是一个对齐：「文字右边缘 = 日期右边缘 = ★ 墨迹右边缘」共线。
 * 但看板卡片进窄列（~190px）后长标题直接钻到星星底下 —— 那个共线只在宽窗口成立。
 * 煊拍板：**让位，不对齐**。
 *
 * ⚠️ 数字是推出来的，不是拍的：
 *     文字右边缘（距行右）= 行 padding + `.rt-line` padding
 *     ★ 按钮盒左边缘（距行右）= 行边框 + right + size
 *   两者相等 ⇒ `.rt-line` padding = 1 + 19 + 22 − 12 = **30**
 * ⚠️ 2026-12-06：「待审批」chip 挪到标题后面，让位的 30px 也跟着从 `.rt`
 *    搬到了 `.rt-line`（chip 也在那一行里，也得让开星标）—— 判据读的位置跟着搬。
 * 谁把星标改成 `size-[24px]` 或 `right-[15px]`，这里必须红 —— 否则净空悄悄变负，
 * 界面上只表现为「有的标题又被星星压了一点」，看不出是几何变了。
 */
describe("星标净空：标题/日期给星标让位（30 是算出来的，不是拍的）", () => {
  const css = () => src.slice(src.lastIndexOf("<style"));
  // ⚠️ 选择器里的 `.` 必须转义再拼进正则 —— 原来写的是 `\\${sel}`，
  //    只能用 `.rt` 这种“一个点 + 字母”的选择器；一改 `.rt-line` 就成了 `\..rt-line`（切不到 ⇒ 假红）。
  const block = (sel: string) =>
    css().match(new RegExp(`${sel.replace(/\./g, "\\.")} \\{([^}]*)\\}`))?.[1] ?? "";
  const num = (s: string, re: RegExp) => Number(s.match(re)?.[1] ?? NaN);

  it("切刀先能切出来（切不到后面全是假绿）", () => {
    expect(block(".rt-line"), "`.rt-line { }` 切不出来").not.toBe("");
    expect(block(".rt"), "`.rt { }` 切不出来").not.toBe("");
    expect(block(".rm"), "`.rm { }` 切不出来").not.toBe("");
    expect(block(".row"), "`.row { }` 切不出来").not.toBe("");
  });

  it(".rt-line 与 .rm 的 padding-right 必须同值（历史上差过 24px）", () => {
    const rt = num(block(".rt-line"), /padding-right:\s*(\d+)px/);
    const rm = num(block(".rm"), /padding-right:\s*(\d+)px/);
    expect(Number.isNaN(rt), "`.rt-line` 得是 px 字面量（写成 var() 这条判据就失明）").toBe(false);
    expect(Number.isNaN(rm), "`.rm` 得是 px 字面量").toBe(false);
    expect(rm, "日期和标题必须落在同一条竖线上").toBe(rt);
  });

  it("净空 ≥ 0：文字右边缘不许越过星标按钮的左边缘", () => {
    const rt = num(block(".rt-line"), /padding-right:\s*(\d+)px/);
    const rowPad = num(block(".row"), /padding:\s*\d+px\s+(\d+)px/);
    const rowBorder = num(block(".row"), /border:\s*(\d+)px\s+solid/);
    // ⚠️ 星标几何在 markup 的 class 串里，不在这段 CSS 里 —— 两个来源都得量
    const starRight = num(src, /right-\[(\d+)px\][^"]*size-\[/);
    const starSize = num(src, /size-\[(\d+)px\][^"]*p-0/);
    expect(
      [rowPad, rowBorder, starRight, starSize].some(Number.isNaN),
      "四个输入都得量到：行 padding / 行 border / ★ right / ★ size",
    ).toBe(false);

    const textEdge = rowPad + rt;
    const starLeft = rowBorder + starRight + starSize;
    expect(
      textEdge,
      `文字右边缘在距行右 ${textEdge}px，星标按钮盒左边缘在 ${starLeft}px：` +
        `文字会伸到星星下面 ${textEdge - starLeft}px`,
    ).toBeGreaterThanOrEqual(starLeft);
  });
});

describe("分组区标题 + 新建组按钮常显（煊 2026-12-07 派单）", () => {
  /**
   * 从 groups-scroll 切到 ungrouped-zone 之前（stripComments 已剔注释）。
   * ⚠️ 结束锚点用 `class="ungrouped-zone"` 而不是 `<div ...`，
   *    因为那个 div 的属性是折行的。
   */
  const groupsZone = () =>
    src.match(/<div class="groups-scroll">[\s\S]*?(?=class="ungrouped-zone")/)?.[0] ?? "";

  it("空库也能建第一个组：分组区不再被 tree.groups.length 守卫包住", () => {
    const zone = groupsZone();
    expect(zone, "切不到 groups-scroll 区（锚点变了？）").not.toBe("");
    expect(zone, "«分组» 标题必须常显在区里").toMatch(/t\(\)\.todo\.sections\.groups/);
    expect(zone, "「新建组」按钮必须常显在区里").toMatch(/toggleCreate\("group"\)/);
    expect(
      zone,
      "tree.groups.length 守卫必须删掉 —— 空库时它把标题+按钮一起藏了，永远建不出第一个组（冷启动死锁）",
    ).not.toMatch(/tree\.groups\.length/);
  });

  it("组列表还在，且空态不写提示字（煊：那行灰字让强迫症难受）", () => {
    const zone = groupsZone();
    expect(zone, "组列表 #each 不能丢").toMatch(/\{#each tree\.groups as entry/);
    // 空态就是「啥都不渲染」—— 不许写死任何占位文案
    expect(zone, "不许写空态占位文案").not.toMatch(/空着|等第一个|还没有分组|暂无分组/);
  });
});

/**
 * #1793 nested-interactive（2026-12-27）—— axe 实测：列表 9 行 + 看板 12 张卡全是
 * `role="button"` 的 div 里套着 `.ck` / 星标两颗真 button。
 *
 * 改法照 #1803（BoardTodoPane / BoardPanel 的先例）：外层不再挂 role=button + tabindex，
 * 整行/整卡可点改成**一颗盖满行的 ghost Button**；`.row:hover` 仍靠后代 hover 生效。
 * ⚠️ 锁四件：外层不许再出现 role="button"；两颗 overlay 必须在；`.row` pointer-events:none、
 *    `.ck` / 星标 pointer-events:auto；焦点环不再画在 `.row` 自己身上。
 */
describe("#1793 nested-interactive：整行可点 = 盖满行的 Button（不再 role=button 套 button）", () => {
  it('TodoPanel 里一处 `role="button"` 都不剩（列表行 + 看板卡片都不再是假按钮）', () => {
    expect(src).not.toMatch(/role="button"/);
  });

  it("两个容器各有一颗盖满的 ghost Button（列表行 + 看板卡片）", () => {
    expect(src).toContain('data-testid="todo-row-open"');
    expect(src).toContain('data-testid="todo-card-open"');
    // ⚠️ `pointer-events-auto` 不能省：`.row` 是 pointer-events:none（pointer-events 是继承属性）——
    //    漏了它 overlay 也变成 none，真鼠标点上去 elementFromPoint 落到 .row，整行点不动（实测过）。
    const opens = src.match(/class="pointer-events-auto absolute inset-0 h-auto w-auto[^"]*"/g) ?? [];
    expect(opens.length, "两颗 overlay Button（列表行 + 看板卡片）").toBe(2);
    expect(opens.every((c) => c.includes("ring-inset"))).toBe(true);
  });

  it("`.row` 让出指针事件、`.ck` / 星标各自 auto 收回", () => {
    const row = src.match(/\.row \{[\s\S]*?\}/)?.[0] ?? "";
    expect(row, "切不出 .row 规则").not.toBe("");
    expect(row, ".row 不再吃指针事件（点击要落到 overlay Button 上）").toMatch(
      /pointer-events:\s*none/,
    );
    const ck = src.match(/\.ck \{[\s\S]*?\}/)?.[0] ?? "";
    expect(ck).toMatch(/pointer-events:\s*auto/);
    expect(src, "星标 Button 要 pointer-events-auto").toMatch(/pointer-events-auto absolute top-\[10px\]/);
  });

  it("焦点环改由 Button 自己画（`.row:focus-visible` 的 outline 那条已删）", () => {
    expect(src).not.toMatch(/\.row:focus-visible/);
  });
});
