/**
 * ⭐ **DocApp 现在该画哪一屏** —— 右栏文档 app 的状态机（纯函数，2026-12-29）。
 *
 * ## 为什么抽出来
 *
 * 这些判据原来是一串写在模板里的 `{#if}`（`error` / `!loadedPath` / `!kind` /
 * 画哪一个）。`DocApp` 的状态几乎全在 `$effect` 里推出来，而 `$effect` **不在 SSR 里跑**
 * ⇒ vitest 渲染 `DocApp` 永远只看到空态，其余六档一档也咬不到。
 *
 * 抽成纯函数之后，状态表能被真断言（`doc-app-phase.test.ts`）：
 * 什么情形是加载、什么情形是错误页、什么情形算「卡住了」。组件那边只做
 * `phase === "…"` 的分派（判据只有这一份，不另抄一套）。
 *
 * ## 顺序是有意的
 *
 * 1. `error` 最高：已经报错了就别再去猜「算不算加载中」。
 * 2. `empty`：`null` 的 doc = 空态 tab（没选文件）—— 它跟「在加载」是两件事。
 * 3. `loading`：`!kind`（还在问 `docInfo`）/ `busy`（还在读文件）/
 *    `!hasViewerComp`（组件 chunk 还在按需 import，#1451）。
 * 4. `drift`：`kind` 有了但表里没有这一档 —— 契约漂了，是**我们的** bug，
 *    不是用户能修的，所以不归错误页（不画「重试」）。
 * 5. `viewer`：组件在、数据也到位（`ready()` 真）—— 交给 viewer 渲染。
 * 6. `nodata`：组件在、`busy` 已假、`ready()` 还是假 ⇒ 卡住了（比如别处
 *    `documentStore.close()` 过）—— 走错误页 + 「重试」。**不是** loading：
 *    以前它跟 loading 共用「读取中…」，就永远停在「读取中…」。
 */
export type DocAppPhase =
  /** 打不开：全屏错误页（`ResidentState phase="error"`） */
  | "error"
  /** 还没选文件：空态（搜索 + 最近打开） */
  | "empty"
  /** 问 `docInfo` / 读文件 / 组件 chunk 还在下：全屏 loading 页 */
  | "loading"
  /** 表里没有这一档（契约漂了）—— 一句实话的告示牌 */
  | "drift"
  /** 数据到位：交给 viewer 渲染 */
  | "viewer"
  /** 组件在、`busy` 假、`ready()` 还是假 —— 错误页 + 重试 */
  | "nodata";

export function docAppPhase(s: {
  /** 打不开（带着「哪一份 + 原话」） */
  hasError: boolean;
  /** 这一格有文件（`null` = 空态 tab） */
  loadedPath: string | null;
  /** `docInfo` 回来的那一档（`null` = 还没问到） */
  kind: string | null;
  /** `viewerFor(kind)` 查到了没有 */
  hasEntry: boolean;
  /** 这一档的 `ready()` —— 数据到位了没 */
  viewerReady: boolean;
  /** 按需加载的组件到了没（`ViewerComp`） */
  hasViewerComp: boolean;
  /** `load()` 在飞（问 `docInfo` + 读文件那一段） */
  busy: boolean;
}): DocAppPhase {
  if (s.hasError) return "error";
  if (!s.loadedPath) return "empty";
  if (!s.kind) return "loading";
  if (!s.hasEntry) return "drift";
  if (s.hasViewerComp && s.viewerReady) return "viewer";
  if (s.busy || !s.hasViewerComp) return "loading";
  return "nodata";
}
