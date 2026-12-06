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

describe("接线不许丢（store 方法必须还有调用点）", () => {
  it("圆圈点击 → toggleDone", () => {
    expect(src, "四态圆圈的点击必须调 todoStore.toggleDone —— 删了就变成「点不动」")
      .toMatch(/todoStore\.toggleDone\(item\)/);
  });

  it("星标点击 → toggleStar（列表行和看板卡片两个入口）", () => {
    const hits = src.match(/todoStore\.toggleStar\(item\)/g) ?? [];
    expect(hits.length, "星标入口至少要有两个（列表行 + 看板卡片）").toBeGreaterThanOrEqual(2);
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

  it("卡片仍可点开详情（role/tabindex/键盘三件套没丢）", () => {
    // ⚠️ 判据必须**限域**在 Card.Root 这一段里。
    //    `tabindex="0"` 在**原生** div 上完全合法（左树那个 .row 就是这样的，Svelte 也推荐），
    //    我第一版写成全文件 not.toMatch(/tabindex="0"/)，于是把第 1499 行那个合法原生 div 判红了
    //    —— 判据自己跑出一片红，比不写判据更浪费人。限域之后只针对组件 props 这一层。
    const cardBlock = src.match(/<Card\.Root[\s\S]*?<\/Card\.Root>/)?.[0] ?? "";
    expect(cardBlock, "Card.Root 段得先能切出来（切不到后面全是假绿）").not.toBe("");

    expect(cardBlock).toMatch(/role="button"/);
    // ⚠️ 必须是**表达式** `tabindex={0}`，不是字符串 `tabindex="0"`。
    //    Card.Root 的 props 继承自 `HTMLAttributes<HTMLDivElement>`，类型是 number；
    //    传字符串 svelte-check 当场红（Type 'string' is not assignable to type 'number'）。
    //    2026-12-06 真踩到：跑完一轮闸门只有 typecheck 红，其余 9 道全绿。
    expect(cardBlock).toMatch(/tabindex=\{0\}/);
    expect(cardBlock, "Card.Root 上的 tabindex 不能写成字符串（props 要 number）").not.toMatch(
      /tabindex="0"/,
    );
    // 键盘可达：role=button 的 div 要能 Enter/Space 打开
    expect(cardBlock).toMatch(/onkeydown/);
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

  it("看板卡片：划线也由 isApproved 决定，老写法（status done 就划）不许回来", () => {
    const cardBlock = src.match(/<Card\.Root[\s\S]*?<\/Card\.Root>/)?.[0] ?? "";
    expect(cardBlock).not.toBe("");
    expect(cardBlock).toMatch(/isApproved\(item\)/);
    expect(
      cardBlock,
      "`status === done 就直接 line-through` 的老写法回来 = 待审批的条目也被划掉了",
    ).not.toMatch(/item\.status === "done"\s*\?\s*"text-muted-foreground line-through"/);
  });

  it("「待审批」徽标：两处都挂，且共用同一条 class（不许各写一份）", () => {
    expect(src, "pendingChip 常量得在").toMatch(/const pendingChip =/);
    const uses = src.match(/class=\{pendingChip\}/g) ?? [];
    expect(uses.length, "列表行 + 看板卡片各一处，共 2 处").toBe(2);
    // 徽标的出现条件必须是 isPendingApproval（不是 status === done —— 那会把已通过的也标上）
    const gates = src.match(/isPendingApproval\(item\)/g) ?? [];
    expect(gates.length, "至少两处条件 + 一个 import 用法").toBeGreaterThanOrEqual(2);
    expect(src).toMatch(/todo\.badge\.pendingReview/);
  });

  it("文案在 zh / en 两边都有（i18n 闸门之外的第二道确认）", () => {
    const zh = read("../i18n/messages/zh.ts");
    const en = read("../i18n/messages/en.ts");
    expect(zh).toMatch(/pendingReview:/);
    expect(en).toMatch(/pendingReview:/);
  });

  it("卡片元信息溢出改成渐隐（硬切会吃掉半个标签、看不出还有内容）", () => {
    const css = src.slice(src.lastIndexOf("<style"));
    const cmLead = css.match(/\.cm-lead \{([^}]*)\}/)?.[1] ?? "";
    expect(cmLead).not.toBe("");
    expect(cmLead, "min-width:0 是 mask 生效的前提").toMatch(/min-width:\s*0/);
    expect(cmLead, "得有 mask-image 渐隐").toMatch(/mask-image/);
  });
});

/**
 * ⭐ 矮/窄视口才暴露的两条几何（2026-12-06 第二阶段真踩到）：
 * 大窗口截图一切正常，792×516 才看见卡片被压扁、日期被压成竖排。
 * ⚠️ 这两条是**源码锁**（class 还在不在），不是「真压扁了没有」的观测 ——
 *    真的观测是那次 DOM 测量（card.clientHeight 38 / scrollHeight 91），PR 里另附。
 */
describe("卡片在矮/窄视口下的几何保护", () => {
  const cardBlock = () => src.match(/<Card\.Root[\s\S]*?<\/Card\.Root>/)?.[0] ?? "";

  it("卡片带 shrink-0（否则列装不下时被压扁，而不是让列滚动）", () => {
    // ⚠️ 必须只切 **Card.Root 的开标签** —— 第一版写成 cardBlock().toMatch(/shrink-0/)，
    //    结果被卡片里**星标按钮**的 `shrink-0` 喂饱了：把 Card.Root 上的删掉，测试照样绿。
    //    （负向注入当场抓到，正是它存在的意义：判据被别处喂饱 = 假绿。）
    const openTag = cardBlock().match(/<Card\.Root[\s\S]*?>/)?.[0] ?? "";
    expect(openTag, "Card.Root 开标签得切出来").not.toBe("");
    const cls = openTag.match(/class="([^"]*)"/)?.[1] ?? "";
    expect(cls, "Card.Root 的 class 里要有 shrink-0").toMatch(/\bshrink-0\b/);
  });

  it("卡片上的日期带 shrink-0 + whitespace-nowrap（否则被压成竖排）", () => {
    const blk = cardBlock();
    const dueSpan = blk.match(/class="([^"]*tabular-nums[^"]*)"/)?.[1] ?? "";
    expect(dueSpan, "日期那一行得能找到（找不到说明结构变了，别让这条假绿）").not.toBe("");
    expect(dueSpan).toMatch(/shrink-0/);
    expect(dueSpan).toMatch(/whitespace-nowrap/);
  });
});

/**
 * ⭐ 「条目上要显示什么标记」（煊 2026-12-06 第二阶段的原话）。
 *
 * 笔记条数不是点缀：`todo_note` 是详情抽屉的主体，但列表/看板上
 * 「有 3 条笔记」和「一条没跟进」长得完全一样 —— 属于**信息缺失**。
 */
describe("笔记条数徽标（列表行 + 看板卡片）", () => {
  it("noteChip 是唯一一条常量，两处都用它", () => {
    expect(src).toMatch(/const noteChip =/);
    const uses = src.match(/class=\{noteChip\}/g) ?? [];
    expect(uses.length, "列表行 + 看板卡片各一处，共 2 处").toBe(2);
  });

  it("只在有笔记时才出现（0 条不占位）", () => {
    const gates = src.match(/item\.notes\.length > 0/g) ?? [];
    // 两处渲染条件 + 一处元信息行显示条件（见下一条）
    expect(gates.length, "至少 3 处：两个渲染条件 + 元信息行条件").toBeGreaterThanOrEqual(3);
    // ⚠️ 反向：不许出现「无条件渲染 noteChip」（即 class={noteChip} 前面没 if 包着）
    //    这个反向很难用正则精确表达，所以改用下一条「元信息行条件」兜底。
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
    // ⚠️ {0,320} 太短了（真跨度约 380）—— 第一版因此 0 命中而红。
    //    判据里的数字必须按真实跨度给足余量，但**不能给到跨进下一个块**（那会假绿）。
    const chips = src.match(/class=\{noteChip\}[\s\S]{0,600}?<\/span>/g) ?? [];
    expect(chips.length, "两处 noteChip 得能切出来").toBe(2);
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

  it("两处都用同一个 tagChip 常量，且都走 Badge（不再手搓 span）", () => {
    expect(src).toMatch(/const tagChip =/);
    const uses = src.match(/class=\{tagChip\}/g) ?? [];
    expect(uses.length, "列表行 + 看板卡片各一处，共 2 处").toBe(2);
    expect(src, "手搓的 `<span class=\"tag\">` 不许回来").not.toMatch(/class="tag"/);
    // ⚠️ 形状判据：标签必须**有底色块**（③ “标签有底色块、标记是纯文字，靠形状区分”）。
    //    换成 ghost / link variant 就没底色，标签跟 `.mk` 分不出来。
    const badges = src.match(/<Badge variant="secondary" class=\{tagChip\}>/g) ?? [];
    expect(badges.length, '两处都得带 variant="secondary"').toBe(2);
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
