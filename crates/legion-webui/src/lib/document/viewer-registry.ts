/**
 * ⭐ **前端那张表：`viewer id → 组件`**（#918 第 2 步）。
 *
 * ## 为什么要有两张表
 *
 * | | Rust `document/viewers.rs` | 本文件 |
 * |---|---|---|
 * | 知道什么 | 后缀 → viewer id | viewer id → Svelte 组件 |
 * | 不知道什么 | Svelte 组件名 | 后缀映射 |
 *
 * 两张表**只通过 `ViewerId` 这个字符串对接**。这么切是因为：判据必须在
 * Rust 侧（agent 直接调 `show_in()` 不经过前端，判据放前端那条路就是断的），
 * 而组件只能在前端。合在一起要么 Rust 认识 Svelte，要么前端认识后缀 —— 两头都脏。
 *
 * ## 「加一个格式」要改几处
 *
 * - 已有 viewer 多认一个后缀：**只改 Rust 的 `TABLE` 一行**，这里不动。
 * - 全新 viewer：Rust 加变体（编译器逼你改 `as_str` / `ALL`）+ 这里加一项。
 *   **少改这里的代价是可见的**：`viewerFor()` 返回 `null` ⇒ 走兜底文案，
 *   不是白屏。而且 `viewer-registry.test.ts` 会红。
 *
 * ## ⚠️ 这里**没有**「优先级」和「动态加载」
 *
 * QuickLook 有多候选、有插件优先级，是因为它有第三方插件生态。
 * 我们没有（也不想有 —— 动态加载是纯攻击面）。一个 id 只该有一个答案。
 */
import type { Component } from "svelte";
import type { ViewerId } from "$lib/ipc/contract";
import { documentStore } from "$lib/document/store.svelte";
import DocViewer from "$lib/components/DocViewer.svelte";
import MarkdownView from "$lib/components/MarkdownView.svelte";

export type ViewerEntry = {
  /**
   * 渲染它的组件。
   *
   * ⚠️ 泛型写 `any` 不写 `never`：`DocViewer` 零 props、`MarkdownView` 要
   * `source`，两者塞进同一张表就只能是 `any`。**props 的约束不在类型上，
   * 在 `props()` 那个函数里**（每档自己说清怎么取）。
   */
  component: Component<any, any, any>;
  /**
   * 组件要的 props —— **懒取**：调用时才读 store。
   *
   * 每个 viewer 要的数据不一样（`MarkdownView` 要 `source`，`DocViewer`
   * 自己从 store 读），所以不搞「统一 props」这种假一致 ——
   * 每档自己说清它是怎么取的。
   *
   * @param docked **在右栏里渲染**（`true`）还是**整页独占**（`false`）。
   *   同一个组件两种宿主：`DocViewer` 在右栏里必须是普通块级元素，
   *   在外部窗口里是全屏覆盖层。不给它这一格，它就只能猜 ——
   *   猜错的表现是「右栏里那份 PDF 盖住了整个应用」。
   */
  props: (docked: boolean) => Record<string, unknown>;
  /**
   * 数据到位了没。`false` ⇒ 这一档先显示「加载中…」，**不渲染组件**。
   *
   * 为什么要它：`DocViewer` 在 `bytes === null` 时会画一个空画布，
   * 用户看到的是白屏而不是「在加载」。`ready` 把「还没到」和「到了但很空白」
   * 分开 —— 前者是 loading，后者才是真空白。
   */
  ready: () => boolean;
};

/**
 * 已经接上的档。
 *
 * ⚠️ **没接的档不在这里，在 [`PENDING_VIEWERS`]** —— 两处都不许漏（测试钉着）。
 * 不写 `Record<ViewerId, ...>` 是故意的：写全了就得给没接的档硬凑一个组件，
 * 那是假实现；而 `Partial` + `PENDING` 是「明确的未完成」。
 */
export const VIEWERS: Partial<Record<ViewerId, ViewerEntry>> = {
  pdf: {
    component: DocViewer,
    props: (docked) => ({ variant: docked ? "docked" : "overlay" }),
    ready: () => documentStore.visible,
  },
  markdown: {
    component: MarkdownView,
    // markdown 两种宿主长得一样（都是流式文本），不吃 `docked`
    props: () => ({ source: documentStore.markdown ?? "" }),
    ready: () => documentStore.markdown !== null,
  },
};

/**
 * 这轮**还没接**的档，每一项都得说清为什么（否则删掉这行也没人知道缘由）。
 *
 * ⚠️ 往这里加一项 = 「明确地不做」，不是「忘了」。删掉一项 = 得先在 `VIEWERS` 里接上。
 */
export const PENDING_VIEWERS: readonly ViewerId[] = [
  /** 右栏 `DocApp` 的沙箱 iframe —— 今天 html 走右栏，**不经外部 viewer 窗口** */
  "sandboxedHtml",
  /** #914：右栏接 `<img>` */
  "image",
  /** #914：右栏接 `<pre>` */
  "plainText",
  /** #914：白页「这个格式看不了」+ 外部打开按钮 */
  "unsupported",
];

/**
 * 这份文档交给谁渲染。`null` = 这张表里还没有这一档。
 *
 * ⚠️ `null` **不代表「这份文件看不了」** —— 它代表「我们还没给它接组件」。
 * 两件事在用户眼里可能一样（都是没内容），但对开发者是两件事：
 * 前者该补代码，后者该显示「看不了」。
 */
export function viewerFor(id: ViewerId): ViewerEntry | null {
  return VIEWERS[id] ?? null;
}
