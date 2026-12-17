/**
 * MarkdownInput 用到的 ProseMirror 插件集。
 *
 * 四个插件，各管一件事：
 *   1. `makePlaceholder`  —— 空文档时显示占位文字（**响应式**：切语言会跟着变）
 *   2. `makeSmartPaste`   —— 粘贴「单条路径文本」时自动变卡片
 *   3. `makeEnterBehavior`—— Enter / Shift+Enter / Cmd+Enter 的语义分档
 *   4. `makeTriggerPalette` —— `/` `>` 补全面板的**文档侧**（#4 阶段 3）
 *
 * ⚠️ 四个都必须在**创建链**里 `.use()`，不能事后 `editor.use()` —— 见 makeEnterBehavior 的注释（P5）。
 */

import { $prose } from "@milkdown/kit/utils";
import { Plugin, PluginKey } from "@milkdown/kit/prose/state";
import type { EditorState } from "@milkdown/kit/prose/state";
import type { EditorView } from "@milkdown/kit/prose/view";
import { Decoration, DecorationSet } from "@milkdown/kit/prose/view";
import { ipc } from "$lib/ipc";
import { baseName, isImagePath } from "./attachment";
import { createBrokenChip } from "$lib/markdown/img-fallback";
import { decideEnter, type SubmitMode } from "./enter";
import { resolveTrigger, tokenKey, type PaletteState } from "$lib/palette/trigger";
import type { PaletteMode } from "$lib/palette/types";


/**
 * 失效图片的渲染。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么不能直接给 `<img>` 加样式（2026-10-22 实测）
 * ══════════════════════════════════════════════════════════════
 * `<img>` 是**替换元素**：加载失败时**浏览器自己画**「破图图标 + alt」，
 * 我们的 CSS 盖不掉它；`img::after { content: "×" }` **根本不渲染**。
 * 第一版就这么干，结果浏览器破图图标跟我的虚线框**叠在一起**，比不处理还难看。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么用 Decoration 而不是 `img.replaceWith(...)`
 * ══════════════════════════════════════════════════════════════
 * ProseMirror 用 MutationObserver 盯着自己的 DOM —— 发现 DOM 跟文档状态不一致
 * 就会把 DOM **恢复回去**，我们插的占位会被冲掉。
 * ⇒ 必须走 PM 自己的机制，让**它**来渲染。
 *
 * 两层 decoration：
 *  · **node decoration** ⇒ 给 image 节点加 class，CSS 里 `display:none` 藏掉它
 *  · **widget decoration** ⇒ 在图片**前面**插一个占位元素（跟文件卡片同一套视觉）
 *
 * @param brokenSrcs 已确认加载失败的 src 集合（组件持有）
 * @param getHint    失效文案（**函数** —— 切语言后要读最新值）
 */
export function makeBrokenImage(
  brokenSrcs: Set<string>,
  getText: () => { label: string; title: string }
) {
  return $prose(
    () =>
      new Plugin({
        key: new PluginKey("lg-broken-image"),
        props: {
          decorations(state) {
            if (brokenSrcs.size === 0) return null;
            const decos: Decoration[] = [];
            state.doc.descendants((node, pos) => {
              if (node.type.name !== "image") return;
              const src = node.attrs.src as string;
              if (!brokenSrcs.has(src)) return;
              decos.push(Decoration.node(pos, pos + node.nodeSize, { class: "lg-img-broken" }));
              decos.push(
                Decoration.widget(
                  pos,
                  () => {
                    const { label, title } = getText();
                    return createBrokenChip(src, label, title);
                  },
                  { side: -1, ignoreSelection: true }
                )
              );
            });
            return decos.length ? DecorationSet.create(state.doc, decos) : null;
          },
        },
      })
  );
}

/**
 * 空文档占位文字。
 *
 * ⚠️ 用 getter 而不是传值：Milkdown 的插件在创建时就定死，
 * 但 `placeholder` 会随语言切换变 —— 每次算 decoration 时读一次才跟得上。
 */
export function makePlaceholder(getText: () => string) {
  return $prose(
    () =>
      new Plugin({
        key: new PluginKey("lg-placeholder"),
        props: {
          decorations(state) {
            const text = getText();
            if (!text) return null;
            const { doc } = state;
            // 只有「一个空 paragraph」才显示
            if (doc.childCount !== 1) return null;
            const first = doc.firstChild;
            if (!first || first.type.name !== "paragraph" || first.content.size > 0) return null;
            return DecorationSet.create(doc, [
              Decoration.node(0, first.nodeSize, { "data-placeholder": text }),
            ]);
          },
        },
      })
  );
}

/**
 * 判断一段文本是不是「一个文件路径」—— 只有这种才自动变卡片。
 *
 * 严格一点：单行、不太长、以路径前缀开头。
 * ⚠️ 别放宽成「含斜杠就算」—— `这是/一个/普通/文本` 不该被吞成卡片（实测过）。
 *
 * ⭐ **先剥一层配对包裹的引号**（2026-11-10）。
 *
 * 为什么需要：很多地方把路径打出来是**带引号的** ——
 *  · shell 输出：`'/Users/x/a.png'`（路径带空格时 shell 自己也这么打）
 *  · 各种 dialog / 脚本 / 聊天软件
 *  · macOS 在 Finder 里「拷贝为路径名」偶尔也带
 * 剥引号之前，首字符是 `'` ⇒ 直接判负 ⇒ **用户看着是路径也没变成卡片**。
 *
 * ⚠️ 只剥**配对**的（`'x'` / `"x"` / `` `x` ``），不剥半个 ——
 *    `'/Users/x` 这种残缺引号剥了反而丢掉「引号不配对」这个信号。
 * ⚠️ 剥完**重新判空**：`''` 剥完是空串，不能当路径。
 */
export function asFilePath(text: string): string | null {
  let t = (text ?? "").trim();
  if (!t || t.length > 1024 || /\n/.test(t)) return null;

  // 剥一层配对包裹的引号（单引 / 双引 / 反引）
  const quoted = /^(['"`])([\s\S]*)\1$/.exec(t);
  if (quoted) {
    t = quoted[2].trim();
    if (!t) return null;
  }

  const looksLikePath =
    t.startsWith("/") || // macOS / Linux 绝对路径
    t.startsWith("~/") || // home
    t.startsWith("file://") || // file URL
    /^[A-Za-z]:[\\/]/.test(t); // Windows 盘符
  if (!looksLikePath) return null;
  return t.replace(/^file:\/\//, "");
}

/** 粘贴路径时要插入什么 —— 由组件层提供（它持有 editor 实例） */
export type PasteSink = {
  insertImage: (opts: { src: string; alt?: string }) => void;
  insertAttachment: (opts: { name: string; href: string; size?: string }) => void;
  /**
   * 插入纯文本（光标处）。
   *
   * ⚠️ 只有**已接管粘贴**但剪贴板里既无文件也无图时才会用到它。
   * 那时浏览器默认粘贴已经被 `preventDefault` 掉了 ⇒ 不自己插就会**静默丢内容**。
   */
  insertText: (text: string) => void;
};

/**
 * 一条路径 → 插成卡片（唯一分流点）。
 * 图片走 image 节点（缩略图），其余走 attachment 节点（文件卡）。
 */
function insertPathAsCard(sink: PasteSink, path: string) {
  const name = baseName(path) || path;
  if (isImagePath(path)) sink.insertImage({ src: path, alt: name });
  else sink.insertAttachment({ name, href: path });
}

/**
 * 剪贴板里有没有「**二进制东西**」（真文件 / 图片）的迹象。
 *
 * `dt.files` 是最硬的信号；types 里出现 `image/*` / `Files` /
 * `public.file-url` 也算 —— 不同 WebView 给的形状不一样，三种都认。
 */
function looksLikeBinary(dt: DataTransfer): boolean {
  if ((dt.files?.length ?? 0) > 0) return true;
  const types = Array.from(dt.types ?? []);
  return types.some(
    (t) => t.startsWith("image/") || t === "Files" || t === "public.file-url"
  );
}

/**
 * 剪贴板是不是 **VS Code 复制的代码**（带 `vscode-editor-data`）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么必须自己拦（#1598：dgc 上那条 uncaught `MilkdownError`）
 * ══════════════════════════════════════════════════════════════
 * Milkdown 的 clipboard 插件（`@milkdown/plugin-clipboard`）看到这个类型就走
 * VS Code 专支：`getNodeFromSchema("code_block", schema)` 建一个 code_block。
 * 而本输入框的 `cardOnlySchema`（「md 语法一概不转」）里**没有 code_block**
 * ⇒ 那一下直接抛 `MilkdownError: Cannot get node: code_block from schema.`
 *
 * ⇒ 必须在 `makeSmartPaste` 里**先把它接住**（它 `.use()` 在 clipboard 之前，
 *   第一个 `handlePaste` 返回 true 的赢），按字面量文本插进去 ——
 *   跟「md 语法一概不转」同一条判据。
 *
 * 只认「这个类型在不在」不 `JSON.parse`：解析坏数据本身也会炸（clipboard 插件里
 * 就是裸 `JSON.parse`），而我们反正都当文本。
 */
export function isVscodeCodeClipboard(dt: Pick<DataTransfer, "getData">): boolean {
  return (dt.getData("vscode-editor-data") ?? "").length > 0;
}

/**
 * ⭐ **智能粘贴：剪贴板 → 附件卡片。三级分流（文件 → 图片 → 文本）。**
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么三级都要走 Rust（前端拿不到）
 * ══════════════════════════════════════════════════════════════
 * | 用户干了什么 | webview 能给什么 | 缺什么 |
 * |---|---|---|
 * | Finder 复制文件 | 最多一个 `File` | **绝对路径**（安全模型刻意隐掉）|
 * | 截屏 / 复制图像 | 像素（可能连 File 都不给） | **路径——磁盘上根本没这个文件** |
 * | 复制一段文本 | 文本 | WKWebView 上 `readText()` 会被拒 |
 *
 * ⇒ 三条全部走 Rust 读原生 pasteboard（`clipboard_cmds.rs`）。
 *   同一套路在 hermes-rs-ides 跑通过（那边 #1086 / #1086b / #1032）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 「接管还是放行」是本函最需要小心的地方
 * ══════════════════════════════════════════════════════════════
 * `handlePaste` 返回 true = **浏览器默认插入被去掉**。所以接管的范围
 * 必须刚好包住「我确实能处理」的那一部分，否则用户粘一段话就不见了。
 *
 * 判据（就下面这行）：
 * ```
 * 有普通文本、且没有二进制/路径迹象  ⇒ 放行（让浏览器自己插）
 * 其余全部接管
 * ```
 * 为什么「连没文本也接管」：**截屏时剪贴板里可能既没 files 也没 types**，
 * 而它恰恰是需要走 Rust 的那种。宁可接管后发现真没东西（什么也不插，无害），
 * 也不要放行——放行会让浏览器往 markdown 里插一个 blob:/base64 的 `<img>`，
 * 那会**直接污染存盘内容**。
 *
 * ⚠️ 例外（#1598）：剪贴板带 `vscode-editor-data` ⇒ **不放行**（见上面的
 *   `isVscodeCodeClipboard`）——放行会落到 Milkdown clipboard 插件的 code_block
 *   分支，而 schema 里没那个节点 ⇒ 抛错。
 */
export function makeSmartPaste(sink: PasteSink) {
  return $prose(
    () =>
      new Plugin({
        key: new PluginKey("lg-smart-paste"),
        props: {
          handlePaste(_view, event) {
            const dt = event.clipboardData;
            if (!dt) return false;

            const text = dt.getData("text/plain") ?? "";
            const path = asFilePath(text);
            const binary = looksLikeBinary(dt);
            const hasText = text.trim().length > 0;
            // VS Code 复制的代码（#1598）—— 放行就会被 clipboard 插件的 code_block 分支炸掉
            const vscodeCode = isVscodeCodeClipboard(dt);

            // 唯一放行口：**真的是一段普通文本**（不像路径、也没有二进制、也不是 VS Code 的代码）
            if (!binary && !path && hasText && !vscodeCode) return false;

            void pasteIntoPlace(sink, path, text, vscodeCode);
            return true;
          },
        },
      })
  );
}

/**
 * 接管后的实际分流。**异步**（要跨 IPC 问 Rust）。
 *
 * 顺序是有意的：
 * 1. **文本就是路径** —— 最便宜的判断，且用户意图最明确（不用跑三步 IPC）
 * 2. **VS Code 复制的代码** —— 剪贴板自带 text/plain，直接按字面量插；**不能**落到
 *    Milkdown clipboard 插件的 code_block 分支（schema 里没那个节点，#1598）
 * 3. **文件** —— Finder 复制；多文件逐个插，顺序按 pasteboard 的
 * 4. **图片** —— 截屏 / 右键复制图像；Rust 侧已落盘成临时 .png
 * 5. **文本兑底** —— 前四级都空（比如剪贴板只有 HTML）
 */
async function pasteIntoPlace(
  sink: PasteSink,
  pathFromText: string | null,
  rawText: string,
  vscodeCode = false
) {
  // ① 粘的就是一条路径（可能带引号）⇒ 直接变卡片
  if (pathFromText) {
    insertPathAsCard(sink, pathFromText);
    return;
  }

  // ② VS Code 复制的代码 ⇒ 按字面量文本插（换行由 insertText 变 hardbreak，#1598）
  if (vscodeCode) {
    sink.insertText(rawText);
    return;
  }

  // ② 剪贴板里的**文件**（Finder 复制）—— 空数组 = 「没文件」，不是错
  const files = await ipc
    .call("readClipboardFiles", {})
    .catch(() => [] as string[]);
  if (files.length > 0) {
    for (const p of files) insertPathAsCard(sink, p);
    return;
  }

  // ③ 剪贴板里的**图片**（截屏 / 右键「复制图像」）
  const imgPath = await ipc
    .call("readClipboardImage", {})
    .catch(() => "");
  if (imgPath) {
    insertPathAsCard(sink, imgPath);
    return;
  }

  // ④ 兑底：纯文本。走到这里说明粘贴已经被接管了，不插就是静默丢。
  const txt = await ipc.call("readClipboardText", {}).catch(() => "");
  const finalText = txt || rawText;
  if (finalText) sink.insertText(finalText);
}

/**
 * Enter 行为。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 坑 P5（实测两层，都踩过）：**必须在创建链里注册 `handleKeyDown`**
 * ══════════════════════════════════════════════════════════════
 * ① 用 `view.dom.addEventListener("keydown")` 拦不住 ——
 *    ProseMirror 自己的 handler 也挂在**同一个 dom** 上、且**先注册**，
 *    后加的 listener 跑在它之后，那时 `preventDefault()` 已经晚了（新段落已插进去）。
 * ② 用 `editor.use()` 在 **create 之后**补注册 —— 实测能拦住 Enter
 *    （md 没新增段落），但**回调没跑**（发送次数 0）。
 *
 * ⇒ 正解：在 `.use()` 创建链里注册。工厂在 `.use()` 时执行，
 *    `handleKeyDown` 运行时才调 ⇒ 闭包里引用 editor 是安全的。
 *
 * @param getMd   取当前 markdown（提交时读一次，**不做双向绑定**）
 * @param onSubmit 提交回调
 * @param mode    语义档位
 */
export function makeEnterBehavior(
  getMd: () => string,
  onSubmit: (md: string) => void,
  /**
   * ⚠️ **传 getter，不传值** —— 档位是用户在设置里随时能改的。
   *
   * 踩过（2026-11-09 实测）：这里原来收 `mode: SubmitMode`（值），
   * Plugin 在 `$prose()` 创建那一刻就把值**烤死**进闭包。
   * 用户在设置里改成 `double-enter` 后 store 变了，
   * 但插件还是按挂载时的 `send` 跑 ⇒ **按一次回车就发出去**。
   *
   * 单测测不出来（`decideEnter` 是纯函数，喂什么 mode 就是什么行为），
   * 只有真的在界面上改一次设置再按键才会露。
   *
   * ⇒ 收 getter，每次 keydown 读最新值。
   */
  getMode: () => SubmitMode,
  onEscape?: () => void
) {
  /**
   * 上一次「可能是双击第一下」的 Enter 时刻。
   *
   * ⚠️ 住在 `makeEnterBehavior` 的函数作用域里（不是模块级）——
   *    每个输入框实例各一份，互不串味。
   *    （模块级会让两个输入框共享计时：在 A 框按一下、切到 B 框再按一下，
   *      B 框会以为这是双击 —— 实打实的 bug。）
   */
  let lastEnterAt = 0;

  return $prose(
    () =>
      new Plugin({
        key: new PluginKey("lg-enter"),
        props: {
          handleKeyDown(_view, e) {
            /**
             * `Esc` 的语义**三处不同**，所以只做「有回调就调」：
             * - todo 新建：清空草稿 + 失焦（回调里做）
             * - 笔记抽屉：**什么都不做，让事件冒泡**给抽屉去关（不传回调）
             * - 聊天：没有局部语义（不传回调）
             *
             * ⚠️ 一律 `return false`（不拦）—— 拦截会掐断冒泡，抽屉就关不掉了。
             */
            if (e.key === "Escape") {
              onEscape?.();
              return false;
            }

            /**
             * ⚠️ 判定逻辑**不在这里** —— 住 `./enter.ts` 的 `decideEnter`。
             *
             * 理由是之前踩过的形状：rich（这里）和 plain（`MarkdownInput.svelte` 的
             * `onPlainKeydown`）**各写了一份** Enter 语义，靠注释「必须保持一致」约束。
             * 加第四档时必然只改一处 ⇒ 两个内核手感不同，而且很难发现
             * （两个输入框平时不会同时出现在眼前）。
             *
             * ⇒ 一份判据，两处执行。这里只负责**副作用**：
             *    submit ⇒ preventDefault + 发送
             *    newline ⇒ 不拦（让 ProseMirror 插换行）
             *    ignore ⇒ 不拦（不是 Enter / IME 选字 / Esc 已单独处理）
             */
            const result = decideEnter(e, {
              mode: getMode(),
              lastEnterAt,
              now: Date.now(),
              singleLine: false, // rich 侧永远是块级编辑器，没有单行形态
              hasContent: getMd().trim().length > 0,
            });
            lastEnterAt = result.nextLastEnterAt;

            if (result.decision !== "submit") return false;

            e.preventDefault();
            const md = getMd().trim();
            if (md) onSubmit(md);
            return true;
          },
        },
      })
  );
}

/* ══════════════════════════════════════════════════════════════
   `/` `>` 补全面板的文档侧（#4 阶段 3）
   ══════════════════════════════════════════════════════════════ */

/**
 * 光标前、**同一段落内**的文本。不在文本块里返回 `null`。
 *
 * ⚠️ 叶子节点（附件卡）用 `\ufffc` 占位 —— 它**不是空白**，所以
 * `[卡]ver` 里的 `ver` 前面不是词首 ⇒ 不会误触发。
 * 用 `""` 当 leafText 的话卡片会被抹掉，`/[卡]ver` 就退化成 `/ver` 而误触发。
 */
export function textBeforeCaret(state: EditorState): string | null {
	const sel = state.selection;
	if (!sel.empty) return null;
	const $pos = sel.$from;
	// 只认文本块（paragraph）。光标选中整块 / 在全选状态时不判。
	if (!$pos.parent.isTextblock) return null;
	return $pos.parent.textBetween(0, $pos.parentOffset, undefined, "\ufffc");
}

/** 面板状态 + 要在文档里删掉的那一段（`[from, to)`）。 */
export type TriggerSnapshot = {
	palette: PaletteState;
	span: { from: number; to: number } | null;
};

/**
 * 从编辑状态推导面板该不该开。**纯读，不改文档。**
 *
 * @param dismissed 上一次 Esc 记下的 token（`null` = 无抑制）
 * @returns `nextDismissed` 是下一轮该存的值 —— 由调用方保存，本函数不持有状态。
 */
export function snapshotTrigger(
	state: EditorState,
	dismissed: string | null
): TriggerSnapshot & { nextDismissed: string | null } {
	const before = textBeforeCaret(state);
	if (before === null) {
		return { palette: { open: false }, span: null, nextDismissed: null };
	}

	const r = resolveTrigger(before, dismissed);
	if (!r.state.open) {
		return { palette: r.state, span: null, nextDismissed: r.dismissed };
	}

	// ⚠️ `from` 用 `$pos.start() + start`（块内起点 + 段内偏移），不是
	//    `$pos.from - before.length + start` —— 后者在有叶子节点时也对，
	//    但 `textBetween` 已经把叶子换成 1 个字符，长度对不上，会偏。
	const base = state.selection.$from.start();
	return {
		palette: r.state,
		span: { from: base + r.state.start, to: state.selection.from },
		nextDismissed: r.dismissed,
	};
}

/**
 * `/` `>` 补全面板的 ProseMirror 插件。
 *
 * ## ⚠️ 它只做三件事，一样都不多做
 *
 * | 做什么 | 为什么在这儿 |
 * |---|---|
 * | `view.update` 里重算状态 → 回调宿主 | 只有 PM 知道文档/选区变了；宿主自己监听 keydown 会漏粘贴、撤消、鼠标点 |
 * | 面板开着时 **Esc** 关掉并记下抑制键 | 抑制键得住在插件作用域（每个输入框一份），而且 Esc 必须在 `makeEnterBehavior` **之前**被吃掉，否则会冒泡关掉抽屉 |
 * | 面板开着时把其它键转给宿主 | 宿主决定吃不吃（它才知道有几条候选） |
 *
 * ## ⚠️ 必须在**创建链**里 `.use()`
 *
 * 同 `makeEnterBehavior` 的坑 P5：事后 `editor.use()` 能拦住键但回调不跑。
 *
 * ## ⚠️ 为什么「开关」不是插件自己的布尔量
 *
 * 它是**从文本推导**的（见 `palette/trigger.ts` 的头注释）——
 * 插件只缓存**最近一次推导结果**用于键盘分流，不持有独占状态。
 */
export function makeTriggerPalette(opts: {
	/** 状态变了（含 Esc 关闭 / 打字 / 光标移动） */
	onState: (snap: TriggerSnapshot) => void;
	/** 面板开着时把键交给宿主。返回 `true` = 已消费（插件负责 preventDefault） */
	onKey: (key: string) => boolean;
	/**
	 * 这个模式要不要接（缺省 `["skill"]`）。
	 *
	 * ⚠️ **阶段 3 只接了 `/`**。`>` 的命令表是阶段 4 的 —— 现在就接的话
	 * 用户打 `>cd` 会弹出一个「没有匹配的命令」的空面板，比没反应更让人迷惑。
	 */
	enabledModes?: PaletteMode[];
	/** 输入框被禁用时不接（`:disabled` 时用户不该还能开面板） */
	isEnabled?: () => boolean;
}) {
	/** 上一次 Esc 记下的 token。**每个输入框实例一份**（工厂作用域） */
	let dismissed: string | null = null;
	/** 最近一次推导结果 —— 键盘分流要知道面板开没开 */
	let last: TriggerSnapshot = { palette: { open: false }, span: null };

	const modes = opts.enabledModes ?? ["skill"];
	const accepts = (snap: TriggerSnapshot) =>
		snap.palette.open && modes.includes(snap.palette.mode) && (opts.isEnabled?.() ?? true);

	return $prose(
		() =>
			new Plugin({
				key: new PluginKey("lg-trigger-palette"),
				props: {
					handleKeyDown(_view, e) {
						/*
						 * ⚠️ **输入法组字期间一个键都不碰。**
						 *
						 * 组字时按回车是「选字」，不是「选中候选」。不判的话
						 * 中文用户打 /pdf 再按回车选「报」字，面板会先抢走回车。
						 * `keyCode === 229` 是老 WebKit 的「组字中」，两个都判。
						 */
						if (e.isComposing || e.keyCode === 229) return false;

						if (!last.palette.open) return false;

						/*
						 * Esc 由这里吃掉（不交给宿主）：
						 * · 面板开着时，抽屉**不该**关 —— 用户想关的是面板
						 * · 抑制键必须记在插件作用域里
						 * 面板关着时这里直接 `return false`，Esc 照旧冒泡（原行为）。
						 */
						if (e.key === "Escape") {
							dismissed = tokenKey(last.palette.mode, last.palette.start);
							last = { palette: { open: false }, span: null };
							opts.onState(last);
							return true;
						}

						return opts.onKey(e.key);
					},
				},
				view: () => ({
					update(view: EditorView, prev: EditorState) {
						// 文档和选区都没动 ⇒ 面板不可能变（省一次字符串拼接）
						if (view.state.doc.eq(prev.doc) && view.state.selection.eq(prev.selection)) {
							return;
						}
						const snap = snapshotTrigger(view.state, dismissed);
						dismissed = snap.nextDismissed;
						last = accepts(snap) ? snap : { palette: { open: false }, span: null };
						opts.onState(last);
					},
					destroy() {},
				}),
			})
	);
}
