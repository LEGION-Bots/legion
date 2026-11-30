/**
 * 禁掉 WebView2 的原生右键菜单（issue #1297）。
 *
 * # 为什么要禁
 *
 * Tauri 在 Windows 上用 WebView2 渲染页面，右键会弹出 Edge 那套菜单
 * （返回 / 刷新 / 另存为 / 更多工具…）。它和 legion 自己的界面打架：
 * 附件卡有 shadcn 的 `ContextMenu`（#1285），待办列表有自己的右键菜单。
 *
 * # ⚠️ 为什么这次不走 `tauri-plugin-prevent-default`
 *
 * **同一个需求做过一次**：#753 / PR #764（2026-08-20，老仓库 hermes-rs-ides），
 * 当时走的是插件 `PlatformOptions::default_context_menus(false)`，
 * 理由写得对：「WebView2 层面直接关，不依赖页面 JS 加载时机」。
 *
 * 但当时的取舍前提是：
 *
 * > 关的是整个右键菜单，**当前 webui 无自有右键菜单**所以直接关最省事；
 * > 以后要自定义右键菜单需自行实现。
 *
 * ⭐ 两个前提现在都变了，所以这是**有意的方案回退**，不是忘了 #753：
 *
 * 1. **现在有自有右键菜单了**（#1285 附件卡、TodoPanel）—— 全关会把它们一起打死
 * 2. **要求输入框放行** —— `AreDefaultContextMenusEnabled` 是**开 / 关两态，
 *    没有粒度**，做不到「输入框保留原生粘贴菜单」
 *
 * # 代价（照实说）
 *
 * 页面 JS 还没跑起来的那一瞬间（启动首帧）右键，仍然会弹原生菜单。
 * 插件方案没有这个缝。真机上这一瞬几乎碰不到，但它是真实存在的差。
 *
 * # 判据（怎么知道它真的生效了）
 *
 * 不要看「没弹出来」—— 要看「拦之前弹、拦之后不弹、解除后又能弹」。
 * 实测脚本用的判据是「归该进程树的可见 `Chrome_WidgetWin_1` 窗口数」：
 *
 * | 步骤 | popup |
 * |---|---|
 * | 清场基线 | 0 |
 * | 右键，未拦 | 1 |
 * | 右键，拦住 | 0 |
 * | 解除拦截再右键 | 1 |
 *
 * ⚠️ **不能**用窗口类 `#32768` 当判据 —— 那是老式 Win32 菜单的类名，
 * WebView2 的菜单是 Chromium 自己画的 `Chrome_WidgetWin_1` popup，
 * 用 `#32768` 数永远是 0，会得出「根本没有原生菜单」的反向结论。
 */

/**
 * 放行的元素 —— 这些地方用户要的是**原生「粘贴 / 全选 / 拼写检查」**，
 * 禁掉是净损失，不是优化。
 *
 * - `input` / `textarea`：普通输入框、搜索框
 * - `[contenteditable]:not([contenteditable='false'])`：Milkdown / ProseMirror
 *   编辑区（聊天输入框、笔记）。⚠️ 显式排除 `contenteditable="false"` ——
 *   它是合法的「在可编辑区里挖一块不可编辑」，`[contenteditable]` 属性选择器
 *   会连它一起命中。
 */
export const NATIVE_MENU_ALLOWED_SELECTOR =
  "input, textarea, [contenteditable]:not([contenteditable='false'])";

/**
 * 这次右键该不该让原生菜单出来？
 *
 * 判据落在**祖先链**上，不是只看 `e.target`：
 * 用户在编辑区里右键多半点中的是某个 `<span>`，而 `contenteditable` 挂在
 * 上层容器（`.ProseMirror`）上。
 *
 * ⚠️ 用 `composedPath()` 而不是 `closest()`：`closest()` **不穿 shadow root**，
 * 一旦将来某个输入类控件套在 shadow DOM 里（富文本 / 第三方播放器），
 * `closest()` 会在 shadow 边界停下、放行规则静默失效。`composedPath()` 会
 * 一直给到 host 以上的祖先。
 *
 * ⚠️ 只对**自己**做 `matches()`，不再套 `closest()` —— path 本身就是祖先链，
 * 再 closest 一遍是对同一个事实查两次。
 */
export function shouldAllowNativeContextMenu(e: MouseEvent | Event): boolean {
  const ev = e as MouseEvent;
  const path =
    typeof ev.composedPath === "function" ? ev.composedPath() : [];
  const nodes: EventTarget[] =
    path.length > 0 ? path : ev.target ? [ev.target] : [];

  for (const node of nodes) {
    if (node instanceof Element && node.matches(NATIVE_MENU_ALLOWED_SELECTOR)) {
      return true;
    }
  }
  return false;
}

/**
 * 把策略挂到 `window` 上。**冒泡阶段**（不加 `capture`）。
 *
 * # ⚠️ 为什么必须是最晚的那个（我第一版写反了）
 *
 * 页面上已有两个自定义右键菜单，都要求在原生菜单被拦的同时**照常打开**：
 *
 * | 位置 | 实现 |
 * |---|---|
 * | `AttachmentCard.svelte` | shadcn `ContextMenu`（bits-ui 2.x） |
 * | `TodoPanel.svelte` | 手写浮层 |
 *
 * 关键事实（**读 bits-ui 源码坐实的，不是猜的**）：
 * `node_modules/bits-ui/dist/bits/menu/menu.svelte.js` 的
 * `ContextMenuTriggerState.oncontextmenu` 第一行：
 *
 * ```js
 * oncontextmenu(e) {
 *     if (e.defaultPrevented || this.opts.disabled.current) return;
 * ```
 *
 * ⇒ 我要是用 **capture** 阶段先 `preventDefault()`，bits-ui 看到
 * `defaultPrevented === true` 就直接 return —— **附件卡的右键菜单整个死掉**。
 * 这跟「拦住原生菜单」是两件事，很容易以为「反正 preventDefault 不阻止传播」就完了。
 *
 * ⭐ 所以监听器要挂**最晚**的位置：`window` 的冒泡阶段。
 *
 * | 谁 | 何时跑 | 结果 |
 * |---|---|---|
 * | 输入框（放行） | — | 直接 return，原生菜单出来 |
 * | bits-ui trigger | 先（冒泡路径更深） | `defaultPrevented` 还是 false ⇒ 菜单正常开 |
 * | `TodoPanel` 的 handler | 先 | 同上 |
 * | **本监听器** | **最后** | `preventDefault()` ⇒ 原生菜单不出来 |
 *
 * 事件默认动作（弹出原生菜单）是在**传播全部结束之后**才执行，所以晚拦一样有效。
 *
 * @returns 卸载函数。
 *
 * ⚠️ **刻意不做模块级单例**：`main.ts` 的 `bootstrap()` 一次启动只跑一次，
 * 而 `main.ts` 没有 `import.meta.hot.accept` —— HMR 更新它走整页 reload，
 * 不会重复执行。真做成单例反而要引入一个模块级可变状态（"装没装"），
 * 那个状态本身就是可被持反的第二个事实源。要重复调用就自己留着返回值先拆。
 */
export function installContextMenuPolicy(win: Window = window): () => void {
  const handler = (e: MouseEvent): void => {
    if (shouldAllowNativeContextMenu(e)) return;
    e.preventDefault();
  };

  // ⚠️ 第三个参数**保持 false**（默认，冒泡阶段）—— 改 true 会打死 bits-ui 的菜单，
  //    理由见上方注释。
  win.addEventListener("contextmenu", handler);
  return () => win.removeEventListener("contextmenu", handler);
}
