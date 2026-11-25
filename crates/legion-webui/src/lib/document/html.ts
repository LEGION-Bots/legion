/**
 * HTML 预览的**选区桥** —— 纯函数，判据全住这里。
 *
 * ## 为什么需要一座桥（一句话）
 *
 * 报告要跑在 `<iframe sandbox="allow-scripts">` 里（**不给**
 * `allow-same-origin`）：那是这个 webview 里唯一没法被报告脚本碰到 legion
 * 自己的 DOM 的配置。代价是父窗口**读不到** iframe 里的 `getSelection()`
 * —— 跨源了。所以只能让 iframe 里的人**主动告诉**父窗口「我选了这段」。
 *
 * ```mermaid
 * sequenceDiagram
 *   participant U as 用户
 *   participant I as iframe（报告）
 *   participant P as 父窗口（DocApp）
 *   U->>I: 拖选一段
 *   I->>I: getSelection()（桥脚本）
 *   I->>P: postMessage({__legion: marker, text, rect})
 *   P->>P: parseBridgeMessage() → 通过 ⇒ 弹「引用 / 复制」
 * ```
 *
 * ## ⚠️ 桥是**注入**的，不是让报告自己写
 *
 * 报告是 agent 生成的 HTML，不该知道 legion 的协议。父窗口读进来、
 * 把一小段脚本塞进 `</body>` 前面，再当 `srcdoc` 给 iframe。
 *
 * ## ⚠️⚠️ 报告里的恶意脚本**能**伪造这条消息
 *
 * 它和桥在同一个文档里，`postMessage` 谁都能调。后果只到「弹一个引用按钮，
 * 引用的是一段编出来的文字」—— 点「引用」仍然是**用户**的动作，
 * 不会自动发出去、不会执行任何东西。⇒ 够用，别为它加签名 / 握手。
 * 判据：**这么做能造成什么坏事？** 答不上来就别造机制。
 *
 * ## ⚠️ 已知代价（没解决，写在这儿免得下次重新发现）
 *
 * `srcdoc` 的 base URL 是**父窗口的**，所以报告里 `src="图.png"` 这种
 * **相对路径会 404**（2026-11-23）。agent 生成的报告基本都是单文件内联样式，
 * 暂时不影响；真需要时再按「文件所在目录」注入 `<base>` 或改写资源路径。
 */

/** 桥消息的识别符（父窗口据此区分「报告自己发的消息」和「选区桥」）。 */
export const BRIDGE_MARKER = "legion-doc-selection";

/** 选区在 **iframe 视口内**的矩形（左上原点，CSS px）。 */
export type SelectionRect = { left: number; top: number; width: number; height: number };

/** 桥报上来的一条选区。 */
export type BridgeSelection = { text: string; rect: SelectionRect | null };

/**
 * 桥脚本本体（字符串，注入到报告 HTML 里）。
 *
 * ⚠️ 它是被 `String.raw` 包着的：脚本里有 `\n` / `\s` 这类反斜杠，
 * 普通模板串会把它们吃掉一层。
 *
 * ⚠️ 这里的 `</script>` 写在 .ts 的字符串里是安全的 —— 只有**内联进 HTML
 * 的 `<script>` 标签**里出现才会上演「提前闭合」。别为它改成破碎拼接，
 * 那样只是把一个不存在的问题换成一个真实的可读性问题。
 */
const BRIDGE_SCRIPT = String.raw`<script>
(function () {
  var MARK = "${BRIDGE_MARKER}";
  var last = "";
  function send() {
    var sel = document.getSelection ? document.getSelection() : null;
    var text = sel ? String(sel.toString()) : "";
    if (text === last) return;
    last = text;
    var rect = null;
    try {
      if (text && sel && sel.rangeCount > 0) {
        var r = sel.getRangeAt(0).getBoundingClientRect();
        rect = { left: r.left, top: r.top, width: r.width, height: r.height };
      }
    } catch (e) { rect = null; }
    /* targetOrigin 只能是 * —— 父窗口与这里不同源（sandbox 没给 allow-same-origin） */
    parent.postMessage({ __legion: MARK, text: text, rect: rect }, "*");
  }
  document.addEventListener("mouseup", send, true);
  document.addEventListener("keyup", send, true);
  document.addEventListener("selectionchange", send, true);
})();
</script>`;

/**
 * 把桥脚本塞进报告 HTML。
 *
 * 插在**最后一个** `</body>` 前面（`toLowerCase` 找，正文里出现大写 `</BODY>`
 * 也算）；没有 body 就追加到末尾。
 *
 * ⚠️ **幂等**：已经注入过就原样返回。理由很实在 —— 用户可能「刷新」同一次预览，
 * 或者我们把同一份 HTML 调两遍；第二次再塞一段就会有两个监听器，一次选中
 * 发两条消息（表现为工具栏闪一下又跳回来）。
 */
export function injectSelectionBridge(html: string): string {
  if (html.includes(BRIDGE_MARKER)) return html;

  const at = html.toLowerCase().lastIndexOf("</body>");
  if (at === -1) return html + BRIDGE_SCRIPT;
  return html.slice(0, at) + BRIDGE_SCRIPT + html.slice(at);
}

/**
 * 父窗口收到 `message` 事件后，把 `event.data` 归成一条选区（不该管的返回 `null`）。
 *
 * ## ⚠️ `text === ""` 是一个**真实的状态**，不是失败
 *
 * 它表示「用户把选区取消了」（点了一下空白 / 按 Esc）。父窗口收到它必须
 * **收起工具栏** —— 不然刚才那段选区早就没了，按钮还挂在那儿，点了引用一段
 * 空气。（2026-11-23 设计时差点漏掉：桥每次 selectionchange 都发，
 * 如果空白一律当「不是我们的消息」，工具栏就永远收不起来。）
 *
 * ⇒ 判据分层：
 *
 * | 关 | 谁管 |
 * |---|---|
 * | 是不是**我们的**消息 | 这里（`__legion` 标记） |
 * | 空白要不要收工具栏 | **调用方**（它知道 UI 怎么画） |
 *
 * ⚠️ 还有一关在调用方：`event.source === frame.contentWindow`。本函数拿不到
 * 事件对象，硬塞参数进来只会让它变成「半个判据」。
 */
export function parseBridgeMessage(data: unknown): BridgeSelection | null {
  if (typeof data !== "object" || data === null) return null;
  const d = data as Record<string, unknown>;
  if (d.__legion !== BRIDGE_MARKER) return null;
  if (typeof d.text !== "string") return null;
  const blank = d.text.trim() === "";
  return { text: blank ? "" : d.text, rect: blank ? null : asRect(d.rect) };
}

/** `rect` 只收「四个数都是有限数」的形状，别的一律 `null`（浮层退到默认位置）。 */
function asRect(v: unknown): SelectionRect | null {
  if (typeof v !== "object" || v === null) return null;
  const r = v as Record<string, unknown>;
  const nums = [r.left, r.top, r.width, r.height];
  if (!nums.every((n) => typeof n === "number" && Number.isFinite(n))) return null;
  return {
    left: r.left as number,
    top: r.top as number,
    width: r.width as number,
    height: r.height as number,
  };
}

/**
 * 给 `<iframe sandbox>` 的那串权限。
 *
 * ## 为什么是这两个、不是 `allow-same-origin`
 *
 * | 权限 | 要它干什么 |
 * |---|---|
 * | `allow-scripts` | 报告的交互图 / 折叠面板要跑 JS；桥脚本自己也要跑 |
 * | `allow-forms` | 个别报告带表单（只读预览，提交也出不去） |
 *
 * ⚠️ **`allow-same-origin` 绝对不能加**：跟 `allow-scripts` 一起给，
 * iframe 就拿到了父窗口的源 ⇒ 报告里的脚本能直接读 legion 的 DOM、
 * localStorage（里面有人家的偏好，还有 token 的缓存）。那就等于没隔离。
 * 这是 sandbox 规范里写明的组合，不是我们的洁癖。
 */
export const DOC_IFRAME_SANDBOX = "allow-scripts allow-forms";

/** 划词工具栏的估算半宽（CSS px）—— 只用来把浮层夹在可视区内，不参与布局。 */
export const SEL_BAR_HALF = 64;

/** 划词工具栏的落点（相对 iframe 那一层的容器，左上原点）。 */
export type ToolbarPos = { x: number; y: number; below: boolean };

/**
 * 选区矩形 ⇒ 工具栏落点（纯函数）。
 *
 * 三个判断，都在这儿（组件只负责把结果塞进 style）：
 *
 * 1. **横向夹住**：`x` 是工具栏的**水平中心**（`SelectionToolbar` 用
 *    `translate(-50%, …)`），所以它必须留在 `[半宽, 容器宽 - 半宽]` 里，
 *    否则窄右栏里按钮会被裁掉一半。
 * 2. **纵向翻转**：选区上方的空间不够（< 44 ≈ 工具栏高 + 间距 + 余量）就翻到
 *    选区下方 —— 选中报告第一行时尤其常见。
 * 3. **量不到就放顶部**：`rect === null`（桥没给几何 / 形状不对）⇒ 贴在容器
 *    顶部居中、朝下展开。**不猜**一个假坐标。
 *
 * ⚠️ 容器宽未知（`stageW <= 0`，首帧）时不做横向夹 —— 用 0 去夹会把 `x`
 *    夹成负数，工具栏闪到左边界外面。
 */
export function toolbarAt(rect: SelectionRect | null, stageW: number): ToolbarPos {
  if (!rect) {
    return { x: stageW > 0 ? Math.round(stageW / 2) : 0, y: 8, below: true };
  }
  const center = rect.left + rect.width / 2;
  const x =
    stageW > 0
      ? Math.min(Math.max(center, SEL_BAR_HALF), Math.max(SEL_BAR_HALF, stageW - SEL_BAR_HALF))
      : center;
  const below = rect.top < 44;
  const y = below ? rect.top + rect.height : rect.top;
  return { x: Math.round(x), y: Math.round(y), below };
}

/*
 * ⚠️ **这里曾经有 `isHtmlPath()`**（「这个路径能不能用 HTML 预览」）——
 * 2026-11-25（#918 第 3 步）删掉了。
 *
 * 它是**前端第二份后缀判据**：Rust 的 `viewers::TABLE` 才是唯一真相源，
 * 前端再算一遍意味着「加一个格式要改两处，忘一处就是静默错」——
 * 那正是 #918 要治的病。收掉之后生产代码**零调用者**（只剩它自己那 8 条测试
 * 在给它绿勾），于是连同测试一起删（`viewer-registry.test.ts` 里有一条
 * 「DocApp 不许自己判后缀」的接线断言接着守这件事）。
 *
 * 判据在哪里：`document/viewers.rs` → `ipc` 的 `docInfo.kind` → 前端 `VIEWERS` 表。
 */
