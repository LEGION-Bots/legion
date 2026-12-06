/**
 * 列表视图「分组折叠」—— 结构判据（读源码，不渲染）。
 *
 * 为什么读源码而不是渲染：这几条锁的都是**结构关系**
 * （计数在折叠外面、条目在折叠里面、组头是 Button 不是 div），
 * 渲染测试只能验"某次运行的结果"，改坏了另一次运行也能碰巧对。
 *
 * ⚠️ 每条只用**精确**断言（`toContain` / 「位置前后」），
 * 不用 `count >= N` 那种宽跨度 —— 上一轮就是因为跨度比被测对象宽而假绿过。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 delete-wire.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const panelSrc = readFileSync(new URL("./TodoPanel.svelte", import.meta.url), "utf8");
const storeSrc = readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

/**
 * 剥注释 —— **不剥就会自己给自己造假绿 / 假红**。
 *
 * ⚠️ 这条是实测踩出来的：第一版判据直接 `indexOf("{#if !collapsed}")`，
 * 结果命中的是**我自己刚写的注释**（「⚠️ 计数在 `{#if !collapsed}` 外面」），
 * 位置比真代码还靠前 10 行 —— 于是「计数在折叠外面」假红。
 * 同一个形状在 `delete-wire.test.ts` 里早写过一次（它的原话：
 * 「注释里写着 deleteItem 说明为什么必须接线，不剥会自己给自己造绿」）。
 *
 * ⭐ 三种注释形态都要剥（比 `delete-wire` / `me-label` 那两份多一条
 * `{/* … *\/}` —— Svelte 的模板注释，它俩漏了；两份定义实测不同源）。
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
 * 列表视图那一段源码。
 *
 * ⚠️ 切片自己也要被验：锚点找不到时 `indexOf` 返回 -1，
 * `slice(-1, …)` 会切出一个非空但无关的串 —— **空结果静默成功**那一族。
 */
function listViewBlock(): string {
  const start = panelSrc.indexOf("{@const g = groupForListView(todoStore.items)}");
  // ⚠️ 结束锚点必须**唯一**："底部常驻输入框" 这个串在文件里有 3 处
  //    （注释 × 2 + CSS 段标题），用 indexOf 会切到第一处 = 起点之前。
  const end = panelSrc.indexOf('<div class="compose">');
  if (start < 0) throw new Error("切片锚点丢了：groupForListView 那段被改名了？");
  if (end <= start) throw new Error(`切片锚点丢了：结束锚点位置 ${end} 不在起点 ${start} 之后`);
  const block = panelSrc.slice(start, end);
  if (block.length < 500) throw new Error(`切出来的列表视图块只有 ${block.length} 字节，短得不像话`);
  return block;
}

const rawView = listViewBlock();
const view = stripComments(rawView);

describe("判据自己：剥注释这步必须真的有效", () => {
  /**
   * ⚠️ 两条分开验，别写成「原串恰好 N 处 / 剥完恰好 M 处」。
   *
   * 第一版就是这么写的（`rawView` 里恰好 2 处 ⇒ 剥完 1 处），
   * 结果我在注释里多提了一句 `{#if !collapsed}` 就假红（注入 14 实测）——
   * **它把「注释里写了什么」也锁死了**，那是文案不是形状。
   */
  it("stripComments 剥掉三种注释形态（HTML / Svelte / JS-CSS）", () => {
    //          HTML 注释↓   Svelte 注释↓  CSS 注释↓ 行注释↓
    const input = 'A<!-- h -->B{/* s */}C/* c */D// line\nE';
    expect(stripComments(input)).toBe('ABCD\nE');
  });

  /**
   * ⭐ 只看**剥完**的结果：真代码里就一个 `{#if !collapsed}`（包住 `{#each grp.items}`）。
   *
   * 若注释没被剥掉，而注释里恰好也写了这串 ⇒ 这里会变 2 处 ⇒ 红。
   * 所以这一条同时证明了：「注释真的剥了」，且「真代码只有一处」。
   */
  it("剥完只剩真代码那一处 `{#if !collapsed}`", () => {
    expect(view.match(/\{#if !collapsed\}/g)?.length).toBe(1);
  });
});

describe("分组头：可点、可读、是组件不是裸元素", () => {
  it("组头用的是 shadcn Button（裸 <div class=\"grp-h\"> / <button> 都算退步）", () => {
    expect(view).toContain("<Button");
    expect(view).not.toMatch(/<button[\s>]/);
  });

  /**
   * ⚠️ `grp-h` 这个类名必须在 class 里出现 —— 它是 scoped 视觉的**唯一挂载点**
   * （字号 / 字距 / 下边距 / 灰色 / hover 底色 / 圆角 / 过渡全挂在它身上）。
   *
   * 这条是实测踩出来的：第一版模板把类名漏了（只传了 `groupHead` 常量），
   * 折叠好用、`aria-expanded` 也对，但组头变成了 Button 默认长相。
   *
   * ⚠️ **不锁「静态还是动态」那一步**：加了 `:global(.grp-h)` 之后两者都能工作，
   *    锁「必须静态」就是在锁实现细节（已经有一条锁 `:global` 的判据了）。
   *    只锁「能露出来的形状」：class 里有没有这个类。
   */
  it("组头的 class 里挂着 grp-h（scoped 视觉的挂载点）", () => {
    expect(view).toMatch(/class=(\"grp-h\b|\{cn\(\s*\"grp-h\")/);
  });

  it("组头带 aria-expanded，且值是读折叠状态（不是写死 true）", () => {
    expect(view).toMatch(/aria-expanded=\{!collapsed\}/);
  });

  it("点组头调 toggleGroupCollapsed", () => {
    expect(view).toMatch(/onclick=\{\(\)\s*=>\s*todoStore\.toggleGroupCollapsed\(/);
  });

  /**
   * ⚠️ `ghost` variant 自带 `aria-expanded:bg-muted` —— 展开的组会被偷偷涂一层灰底。
   * 树的分组行踩过这个坑（2026-12-06 实测），当时就是靠这行类抵消的。
   */
  it("组头抵消 ghost 的 aria-expanded:bg-muted", () => {
    expect(view).toContain("aria-expanded:bg-transparent");
  });

  it("箭头是 lucide ChevronRight，展开时转 90°", () => {
    expect(view).toMatch(/<ChevronRight/);
    expect(view).toMatch(/!collapsed\s*&&\s*"rotate-90"/);
  });
});

describe("折叠只藏条目，不藏信息", () => {
  it("条目渲染被 `{#if !collapsed}` 包住", () => {
    const ifAt = view.indexOf("{#if !collapsed}");
    const eachAt = view.indexOf("{#each grp.items");
    expect(ifAt, "没找到 `{#if !collapsed}` —— 折叠没接上条目").toBeGreaterThan(-1);
    expect(eachAt, "没找到 `{#each grp.items` —— 条目渲染被改名了").toBeGreaterThan(ifAt);
    // 中间不许先闭合 —— 否则 each 其实在 if 外面，「收起」什么都没藏
    expect(view.slice(ifAt, eachAt)).not.toContain("{/if}");
  });

  /**
   * ⭐ 计数必须留在折叠**外面**：收起后「已取消 10」还在，
   * 用户知道里面有多少条 —— 信息不丢，只是合上了。
   */
  it("计数在 `{#if !collapsed}` 外面（收起后仍显示条数）", () => {
    const ifAt = view.indexOf("{#if !collapsed}");
    const countAt = view.indexOf("{grp.items.length}");
    expect(countAt).toBeGreaterThan(-1);
    expect(countAt, "计数跑到折叠里面了：收起后连「有多少条」都看不见").toBeLessThan(ifAt);
  });

  it("组头本身不在折叠里（收起后仍能看见组名和计数）", () => {
    const ifAt = view.indexOf("{#if !collapsed}");
    const headAt = view.indexOf("groupHeadings[grp.key");
    expect(headAt).toBeGreaterThan(-1);
    expect(headAt).toBeLessThan(ifAt);
  });
});

describe("分组顺序只有一份", () => {
  /**
   * 原来模板里手写了一遍 `[{ key: "doing" }, …]`；折叠状态也要按同一顺序，
   * 于是必须从 `collapsed.ts` 的 `LIST_GROUP_ORDER` 取 —— 不许两份。
   */
  it("模板用 LIST_GROUP_ORDER，不再手写四组数组", () => {
    expect(view).toContain("LIST_GROUP_ORDER");
    expect(view).not.toMatch(/\{ key: "doing", items: g\.doing \}/);
  });
});

describe("分组头的样式必须能真的生效", () => {
  const panelCode = stripComments(panelSrc);

  /**
   * ⭐⭐ 这条是本单最贵的一条。
   *
   * `grp-h` 是**传给 `Button` 组件**的 class，Svelte 编译器在模板里看不到
   * 它最终落在哪个元素上 ⇒ 不加 scoped hash ⇒ 整段规则静默失效
   * （还会报 `Unused CSS selector`，但那不在任何闸门的必红项里）。
   *
   * 实测：加上类名后页面看着就是 Button 默认长相（字号 14px、字距 normal、
   * 内边距 0 10px、display inline-flex），而**编译、typecheck、其它判据全绿**。
   * 仓库里 `HubView.svelte` 的 `.add-btn` 已经踩过同一个坑（#790）。
   */
  it("`.grp-h` 的规则包在 `:global()` 里（否则不给 Button 渲染的元素挂 hash）", () => {
    expect(panelCode).toMatch(/^\s*\.grp :global\(\.grp-h\)/m);
  });

  it("没有裸 `.grp-h` 规则（裸写法就是那条静默失效）", () => {
    expect(panelCode).not.toMatch(/^\s*\.grp-h\s*[,{]/m);
  });

  /**
   * ⚠️ `ghost` variant 自带 `aria-expanded:bg-muted` —— 展开的组会被涂一层灰底。
   * hover 那条由 scoped 规则管，不 hover 时靠这行类抵消。
   */
  it("hover 底色不在模板里写成 utility（否则会跟 aria-expanded 的底色打架）", () => {
    expect(panelCode).toMatch(/\.grp :global\(\.grp-h:hover\)/);
  });
});

describe("持久化接线（store 这一层）", () => {
  /**
   * ⚠️ 按**函数体**切片，不按整个文件匹配。
   *
   * 第一版写的是全文件正则 `/try\s*\{[\s\S]{0,200}?localStorage[…]catch/`，
   * 实测注入抓出来的：store 里本来就有 **4 处** `try {`（原有 2 + 新增 2），
   * 把新增那处的 try/catch 删掉，另一处照样匹配 ⇒ **红 0 条**。
   * 跨度比被测对象宽，就是这个下场。
   */
  function fnBody(name: string): string {
    const at = storeSrc.indexOf(`function ${name}(`);
    if (at < 0) throw new Error(`函数 ${name} 不见了（改名了？）`);
    const end = storeSrc.indexOf("\n  }", at);
    if (end < 0) throw new Error(`找不到 ${name} 的闭合花括号`);
    const body = storeSrc.slice(at, end + 4);
    if (body.length < 60) throw new Error(`${name} 的切片只有 ${body.length} 字节，短得不像话`);
    return body;
  }

  it("初始值走 parseCollapsed（不允许直接写死默认数组）", () => {
    expect(storeSrc).toMatch(/\$state<TodoStatus\[\]>\(parseCollapsed\(/);
  });

  it("切换后写回存储（键来自 collapsed.ts）", () => {
    expect(storeSrc).toContain("COLLAPSED_STORAGE_KEY");
    expect(fnBody("toggleGroupCollapsed")).toMatch(/serializeCollapsed\(/);
    expect(fnBody("toggleGroupCollapsed")).toMatch(/setItem\(/);
  });

  /**
   * ⚠️ localStorage 在隐私模式 / 无存储环境会抛 —— 存储写失败不该让折叠跟着挂。
   * **读取处和写入处各包一层**，两处都要验（只验一处就是上面那个「跨度太宽」）。
   */
  it("读取处包了 try/catch（getItem 抛了也不挂）", () => {
    const body = fnBody("readCollapsedRaw");
    const t = body.indexOf("try {");
    const g = body.indexOf("localStorage");
    const c = body.indexOf("catch");
    expect(t, "readCollapsedRaw 里没有 try {}").toBeGreaterThan(-1);
    expect(g, "readCollapsedRaw 里没有 localStorage").toBeGreaterThan(-1);
    expect(c, "readCollapsedRaw 里没有 catch {}").toBeGreaterThan(-1);
    // 顺序必须是 try → localStorage → catch，否则 catch 没管住这一句
    expect(t).toBeLessThan(g);
    expect(g).toBeLessThan(c);
  });

  it("写入处包了 try/catch（setItem 抛了也不挂）", () => {
    const body = fnBody("toggleGroupCollapsed");
    const t = body.indexOf("try {");
    const s = body.indexOf("setItem(");
    const c = body.indexOf("catch");
    expect(t, "toggleGroupCollapsed 里没有 try {}").toBeGreaterThan(-1);
    expect(s, "toggleGroupCollapsed 里没有 setItem").toBeGreaterThan(-1);
    expect(c, "toggleGroupCollapsed 里没有 catch {}").toBeGreaterThan(-1);
    expect(t).toBeLessThan(s);
    expect(s).toBeLessThan(c);
  });
});
