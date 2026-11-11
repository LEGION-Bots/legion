/**
 * 输入框「有焦点、没光标」的判据 —— 纯函数，不碰 DOM，好单测。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件为什么存在
 * ══════════════════════════════════════════════════════════════
 *
 * 2026-11-11 真机报障：切 agent 之后在输入框打字，打一两个字就「没了」，
 * 而且**输入框有焦点样式、但光标不见了**。
 *
 * 探针日志（`~/.legion/logs/`，用户 `alex → t1 → t2` 复现）抓到的形状：
 *
 * ```text
 * t=16138  switch to=t2            ← 切 agent（此刻焦点在 body，用户点的是侧栏）
 * t=16139  setMarkdown BEFORE  active=BODY     ← ⚠️ 在「无焦点」状态下整篇替换文档
 * t=17297  keydown e  valueLen=1   selIn=P     ← 第一个字进去了
 * t=17416  keydown w  valueLen=1   selIn=none  ← ❌ 有焦点样式，光标没了
 * t=17502  keydown e  valueLen=1   selIn=none  ← ❌
 *    ……连续 12 次按键，一个 input 事件都没有（字全被吞）
 * t=21598  COMPOSITION-START → input valueLen=2 ← ✅ 重新起一次 composition 才恢复
 * ```
 *
 * 判据：**`document.activeElement` 是编辑器**（所以 `:focus` 样式亮着），
 * 但 **`window.getSelection()` 的锚点不在编辑器里**（所以光标画不出来）。
 * WebKit 在这个状态下把字符输入全丢掉 —— 因为它找不到插入点。
 *
 * ## 为什么会进这个状态
 *
 * `setMarkdown` 走 `editor.action(replaceAll(md))` 整篇替换文档。
 * 视图**没有 DOM 焦点**时，ProseMirror 不会（也没法）把新选区同步到 DOM，
 * 旧选区指向的文本节点已经随文档一起被销毁 ⇒ 选区悬空、没人重建。
 * 之后用户再点回来，元素拿到焦点，但**已经 active 的元素再 `.focus()` 是 no-op**
 * （不会重新派发 `focus` 事件 ⇒ PM 的 `selectionToDOM` 也不会跑）——
 * 这就是「怎么点都回不来、要重新触发一次 composition 才好」的原因。
 *
 * ## 为什么判据要单独抽出来
 *
 * 它有三个输入（有没有焦点 / 选区在不在编辑器里 / 有没有选区），
 * 而 DOM 那三个值在组件里是现读现用的命令式代码 —— 混在 `$effect` 里测不到。
 * 判据本身是纯逻辑，抽出来就能完整覆盖。
 * （同 `lib/chat/drafts.ts` 的 `switchDraft`：一段逻辑只能在真机上点着看，就该挪出来。）
 */

/** 判断「要不要修光标」需要的三个事实 —— 由调用方从 DOM 读好传进来。 */
export type CaretFacts = {
  /**
   * 编辑器元素现在是否持有 DOM 焦点。
   *
   * ⚠️ 这是 `document.activeElement === view.dom`，**不是** PM 内部的 `view.hasFocus()`
   * —— 后者在部分浏览器/时序下会先于 DOM 变成 `true`，用它判会漏。
   */
  editorHasFocus: boolean;
  /** `window.getSelection()` 有没有选区（`anchorNode != null`） */
  hasSelection: boolean;
  /**
   * 选区锚点是否落在编辑器内部。
   *
   * ⚠️ 只有「有焦点」时才需要看它 —— 没焦点时选区留在别的元素里是**正常**的，
   * 用户点到哪儿选区就在哪儿，不该去抢。
   */
  caretInEditor: boolean;
};

/**
 * 要不要重建光标？
 *
 * 判据只有一条：**有焦点，但光标画不出来** ⇒ 修。
 *
 * | editorHasFocus | caretInEditor | 结果 | 为什么 |
 * |---|---|---|---|
 * | false | 任意 | 不修 | 没焦点时不该抢用户的选区 |
 * | true | true | 不修 | 一切正常，别动（动了反而会把光标从中间踢到末尾） |
 * | true | false | **修** | 就是那个病：有焦点样式、没光标、按键全吞 |
 */
export function needsCaretRepair(f: CaretFacts): boolean {
  if (!f.editorHasFocus) return false;
  if (!f.hasSelection) return true;
  return !f.caretInEditor;
}
