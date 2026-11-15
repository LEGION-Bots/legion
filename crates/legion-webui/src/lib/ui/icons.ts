/**
 * 浮层按钮的图标 —— **形状数据从 lucide 抄过来**（ISC），只给**命令式 DOM** 用。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么不直接 import `@lucide/svelte`（2026-11-15）
 * ══════════════════════════════════════════════════════════════
 *
 * lightbox 是**命令式构造**的（`document.createElement`）—— 它是从
 * `{@html}` 渲染出来的内容里"点出来"的，那一刻 Svelte 已经不认识那棵树了。
 * 要在这种地方塞 Svelte 组件，得把整条增强链改成声明式，那是另一个量级的重构。
 *
 * ⚠️ `@lucide/svelte/dist/icons/x.js` 只是 `export { default } from "./x.svelte"`
 * —— **拿不到形状数据**。能拿到的是 `.svelte` 里 module 块导出的 `__iconData`，
 * 但那是 Svelte 模块，普通 `.ts` 里 import 不了。
 *
 * ⇒ 按 `check-icons.mjs` 的第 ② 条判据办：**"lucide 里没有的（或拿不到的）
 * 就把 SVG 放进 icons.ts，组件里 import 那个常量"** —— 本文就是那个 `icons.ts`。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么是 innerHTML 拼接而不是 createElementNS
 * ══════════════════════════════════════════════════════════════
 *
 * 跟 `lib/todo/icons.ts` 同一个先例：这些是**静态受信常量**（不是用户输入）。
 * 逐字复制 lucide 的 `d` 数据，好处是将来对 diff 能看出"跟上游一致"。
 *
 * ⛔ **绝不能**拿这个模式渲染任何外部 / 用户提供的内容 —— 那是 XSS。
 *    （lightbox 显示的是图片和按钮标签，标签走 i18n，不经过这里）
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 版本口径
 * ══════════════════════════════════════════════════════════════
 *
 * 抄的是 **@lucide/svelte 1.72.0** 的数据。升级 lucide 后这些**不会自动跟着变**
 * —— 这是抄数据的固有代价，认了。判据：这里只放"命令式 DOM 要用"的那几个，
 * 不是把整个图标库搬进来。
 */

/**
 * `<svg>` 的外壳属性。
 *
 * `stroke-width="2"` 用 lucide 的默认值（不是 1.8）—— 这几个按钮是**工具栏级**的，
 * 细了在深色底上看不清。跟 `lib/todo/icons.ts` 的 1.8 不同是**有意**的：
 * 那边是左树的行内小图标，这边是浮层上的操作按钮，两种用途。
 */
const SVG_ATTRS =
  'viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" ' +
  'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"';

/** 关闭（lucide `x`） */
export const ICON_CLOSE = `<svg ${SVG_ATTRS}><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>`;

/**
 * 打开文件（lucide `external-link`）
 *
 * ⚠️ 不用 `file`：那个长得像"这是个文件"，而按钮的意思是**"交给别的程序打开"**。
 * 箭头出框才说得出"离开这里"。
 */
export const ICON_OPEN_FILE = `<svg ${SVG_ATTRS}><path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/></svg>`;

/** 打开所在目录（lucide `folder-open`） */
export const ICON_REVEAL = `<svg ${SVG_ATTRS}><path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/></svg>`;

/** 下载 / 另存为（lucide `download`） */
export const ICON_DOWNLOAD = `<svg ${SVG_ATTRS}><path d="M12 15V3"/><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/></svg>`;
