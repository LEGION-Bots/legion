/**
 * legion 内部色板 → MCP Apps 标准变量（`McpUiStyleVariableKey`）
 *
 * ## 这层是干什么的
 *
 *     app.css（内部 token，表达「我们的设计事实」）
 *        ↓  本表：只写「标准名 ← 内部名」的对应关系，不复制任何色值
 *     标准 76 格（对外契约，第三方工作台只认这个）
 *
 * 工作台跑在**跨源 iframe** 里（D11 拿隔离换来的前提）⇒ 它的 JS 够不到宿主
 * DOM ⇒ **读不到** `:root` 的 CSS 变量。所以方向只能是**宿主注入**，不是
 * View 自取。标准给了现成通道：`hostContext.styles.variables`。
 *
 * ## ⭐ 为什么内部名和外部名不合并（判据）
 *
 * **统一命名不会消灭映射，只会让它隐身。**
 *
 * 基数不匹配是结构性的 —— 我们 6 层背景 ↔ 标准 10 个角色格子，无论如何都要
 * 决定「哪个对哪个」。这个决定**存在**，它就叫映射；藏进同名里只会让人**以为
 * 它是自动的**（改了一个内部 token，以为对面跟着变，其实没变）。
 *
 * 所以让它显式、可测、改错当场发现 —— 跟 `crates/legion-ides` 适配器同形状：
 * **只翻译，不决策**。这里每个条目都是一次看得见的决定，没有一行是「顺便」。
 *
 * ## ⭐ 值从哪来：**运行时读 DOM，不在这里写死**
 *
 * 表里只写「名字对应关系」，值在运行时用 `getComputedStyle` 读 ⇒
 * `app.css` 将来改成 `light-dark(浅色, 深色)`（C 阶段做浅色主题）后，
 * **本表零改动自动生效**（切主题只改 `color-scheme`，不用重推值）。
 *
 * 这不是洁癖：一旦在这里写死色值，就多了一个分岔源 —— 改 app.css 忘了改这里，
 * 工作台的色和界面就悄悄不一致了。
 *
 * ## 缺格策略：**宁可缺，不要错**
 *
 * 标准允许传子集（原文：*Hosts can provide any subset of standardized
 * variables*），缺的 View 会用**它自己的 fallback**（标准明确设计的正常路径）。
 * 标准也提醒 *unexpected clashes may occur* —— 但那是「View 用了没给的那个
 * 变量」时才发生。
 *
 * 反过来，**硬凑一个语义错误的值（如拿 accent 冒充 info）是更严重的错** ——
 * 它假装是对的，没人会发现。所以：**语义真实就给，语义不存在就不给**。
 * 下面每组末尾都显式列出「没给哪些、为什么」——**是显式的缺，不是隐式的漏**。
 */

import type {
  McpUiStyleVariableKey,
  McpUiStyles,
} from "@modelcontextprotocol/ext-apps/app-bridge";

/** 一个「读 CSS 变量」的能力（抽出来是为了可单测，不必真 DOM） */
export type ReadVar = (name: string) => string;

// ────────────────────────────────────────────────────────────────
// ① 颜色：标准 key ← 内部 token
// ────────────────────────────────────────────────────────────────

/**
 * ⚠️ 只写**语义能对上**的。对不上的宁可不给（见文件头「缺格策略」）。
 *
 * 【背景】我们 6 层 → 标准 10 格，只填 3 个：
 *   给了 primary/secondary/tertiary + ghost
 *   没给 inverse（我们没有「反色块」概念）、
 *        info/danger/success/warning/disabled（状态**底色**还没有 token ——
 *        app.css 只有状态**前景色**；B 阶段归并色板时补，届时回这里加一行）
 *
 * 【文字】我们 4 档灰 + 2 语义 → 填 6 个：
 *   --text-4（最弱/占位）对到 ghost 而不是 disabled —— 因为它的用途是
 *   「若有若无」，不是「禁用」（我们没有明确的禁用态色）
 *   没给 inverse/info/warning/disabled
 *
 * 【描边】我们 3 档 → 填 3 个：
 *   标准只有主/次/三，我们按**语义**（不是强度）对：
 *   primary=默认描边、secondary=更明显、tertiary=更微弱
 *   没给 inverse/ghost（我们没有「透明描边」用法）+ 状态色描边
 *
 * 【ring】**整类不给** —— 它是「焦点环」，我们 app.css 里没有这个 token
 *   （组件的 focus 样式各写各的，B 阶段归并时再看要不要立一个）
 */
const COLOR_FROM_TOKEN = {
  // 背景
  "--color-background-primary": "--app-bg",
  "--color-background-secondary": "--pane",
  "--color-background-tertiary": "--pane-2",
  // 文字
  "--color-text-primary": "--text-1",
  "--color-text-secondary": "--text-2",
  "--color-text-tertiary": "--text-3",
  "--color-text-ghost": "--text-4",
  "--color-text-danger": "--danger",
  "--color-text-success": "--ok",
  // 描边
  "--color-border-primary": "--border",
  "--color-border-secondary": "--border-strong",
  "--color-border-tertiary": "--border-soft",
} as const satisfies Partial<Record<McpUiStyleVariableKey, string>>;

/**
 * ② 字面量：**语义恒定、不随主题变**的那几个。
 *
 * 这些不是「设计色值」，是 CSS 惯用常量 —— 不存在「另一种写法」，
 * 所以放字面量不算分岔源（对比：色值放这里就是分岔源）。
 */
const FROM_LITERAL = {
  /** 幽灵背景 = 透明（标准的语义就是这个） */
  "--color-background-ghost": "transparent",
  /** 全圆 = 9999px（CSS 惯用实现，非设计决策） */
  "--border-radius-full": "9999px",
} as const satisfies Partial<Record<McpUiStyleVariableKey, string>>;

// ────────────────────────────────────────────────────────────────
// ③ 圆角：标准 6 格（xs/sm/md/lg/xl/full）← 我们有 5 档
// ────────────────────────────────────────────────────────────────

/**
 * 按**尺寸递进**对。
 *
 * 没给 xs —— 我们最小的圆角是 8px（`--r-sm`），标准 xs 通常 2~4px，我们没有这一档。
 * 没给 `--r-bubble` —— 它是「消息气泡」**专用**的，不属于通用尺寸体系
 *   （碰巧跟 `--r-pane` 同为 12px；B 阶段归并时会合流，届时这条自然消失）。
 */
const RADIUS_FROM_TOKEN = {
  "--border-radius-sm": "--r-sm", // 8px
  "--border-radius-md": "--r-item", // 10px
  "--border-radius-lg": "--r-pane", // 12px
  "--border-radius-xl": "--r-win", // 14px
} as const satisfies Partial<Record<McpUiStyleVariableKey, string>>;

// ────────────────────────────────────────────────────────────────
// ④ 整类不给的（显式记录，不是忘了）
// ────────────────────────────────────────────────────────────────

/**
 * - **字号 / 行高**：我们的字号体系是 5 档**紧凑**档（9/11/12.5/12.5/13px，
 *   见 app.css 尺寸块），标准要 **4 档 text + 7 档 heading**。形状不匹配，
 *   硬映射会失真 —— 留给 B/C 阶段「色板规范化」时跟尺寸一起统一想。
 * - **字重（--font-weight-*）**：我们没有这个 token（组件里直接写 500/600）。
 * - **阴影（--shadow-*）**：app.css 没有阴影 token（组件里硬编码了 shadow，
 *   B 阶段归并色值时一并立）。
 * - **--border-width-regular**：事实是遍地 1px，但没有 token。
 *   「值只从 app.css 来」是这里的纪律 ⇒ 先不给，等它成为 token。
 *
 * 判据统一是那条：**语义真实就给，语义不存在就不给** —— 缺了 View 自己
 * fallback（标准设计的正常路径），硬凑才是污染。
 */

// ────────────────────────────────────────────────────────────────
// 组装
// ────────────────────────────────────────────────────────────────

/**
 * 纯逻辑：给定「读变量」的能力，组装标准变量表。**可单测**（不必真 DOM）。
 *
 * @param read      读一个 CSS 自定义属性的计算值（读不到返回空串）
 * @param fontSans  宿主的无衬线字体栈（来自 `:root` 的 computed font-family）
 */
export function buildHostStyles(read: ReadVar, fontSans?: string): McpUiStyles {
  const out: Partial<Record<McpUiStyleVariableKey, string>> = {};

  const put = (key: McpUiStyleVariableKey, value: string) => {
    // 读不到就不放 —— 缺格靠 View 的 fallback，别塞空串（空串会让
    // `setProperty(key, "")` 把 View 自己的默认值**清掉**，比不给更糟）
    if (value) out[key] = value;
  };

  for (const [ext, token] of Object.entries(COLOR_FROM_TOKEN)) {
    put(ext as McpUiStyleVariableKey, read(token));
  }
  for (const [ext, token] of Object.entries(RADIUS_FROM_TOKEN)) {
    put(ext as McpUiStyleVariableKey, read(token));
  }
  for (const [ext, value] of Object.entries(FROM_LITERAL)) {
    put(ext as McpUiStyleVariableKey, value);
  }
  put("--font-sans", fontSans ?? "");

  // 标准类型是 Record<76 个 key, string|undefined>（都必填），
  // 我们只填了有语义的那些 —— undefined 的 key 在 JSON 里会被丢掉，
  // 正是「不给」的语义。这里的 cast 是类型形状 vs 运行时形状的差价。
  return out as McpUiStyles;
}

/** 浏览器实现：从某个元素（默认 `:root`）读计算样式 */
export function readHostStyles(
  root: Element = document.documentElement,
): McpUiStyles {
  const cs = getComputedStyle(root);
  const read: ReadVar = (name) => cs.getPropertyValue(name).trim();
  return buildHostStyles(read, cs.fontFamily.trim());
}
