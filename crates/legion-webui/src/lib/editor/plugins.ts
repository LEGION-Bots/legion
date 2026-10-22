/**
 * MarkdownInput 用到的 ProseMirror 插件集。
 *
 * 三个插件，各管一件事：
 *   1. `makePlaceholder`  —— 空文档时显示占位文字（**响应式**：切语言会跟着变）
 *   2. `makeSmartPaste`   —— 粘贴「单条路径文本」时自动变卡片
 *   3. `makeEnterBehavior`—— Enter / Shift+Enter / Cmd+Enter 的语义分档
 *
 * ⚠️ 三个都在**创建链**里 `.use()`，不能事后 `editor.use()` —— 见 makeEnterBehavior 的注释（P5）。
 */

import { $prose } from "@milkdown/kit/utils";
import { Plugin, PluginKey } from "@milkdown/kit/prose/state";
import { Decoration, DecorationSet } from "@milkdown/kit/prose/view";
import { baseName, isImagePath } from "./attachment";
import { createBrokenChip } from "$lib/markdown/img-fallback";

/** Enter 的语义（三档，对应三个输入框） */
export type SubmitMode = "send" | "newline" | "cmd-enter";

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
 */
export function asFilePath(text: string): string | null {
  const t = (text ?? "").trim();
  if (!t || t.length > 1024 || /\n/.test(t)) return null;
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
};

/**
 * 智能粘贴：剪贴板里是「一条文件路径」时，按扩展名分派成图片或文件卡片。
 *
 * ⚠️ 真文件（Finder 里复制文件）拿不到完整路径 —— 浏览器只给 `File` 对象。
 * 那条路要走 Tauri 的剪贴板命令（见 ides 的 `read_clipboard_files`），**这里拦下来不处理**，
 * 避免落成一堆垃圾文本。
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

            // 有真文件对象 ⇒ 交给 Tauri 那层（它才拿得到路径）
            if ((dt.files?.length ?? 0) > 0) return true;

            const path = asFilePath(dt.getData("text/plain"));
            if (!path) return false;

            const name = baseName(path) || path;
            if (isImagePath(path)) sink.insertImage({ src: path, alt: name });
            else sink.insertAttachment({ name, href: path });
            return true;
          },
        },
      })
  );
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
  mode: SubmitMode,
  onEscape?: () => void
) {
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

            if (e.key !== "Enter") return false;

            /**
             * ⚠️ 中文输入法选字时按回车**不能发送**。
             *
             * macOS WKWebView 有已知 bug（WebKit #165004）：`compositionend`
             * 在 Enter keydown **之前**触发 ⇒ `e.isComposing` 已是 false，单看它会漏。
             * 所以照 ides 的做法上**双保险**：手动 composing 标志 + `keyCode === 229`。
             *
             * （`keyCode` 虽已废弃，但 IME 触发的 keydown 恒为 229（VK_PROCESS），
             *   物理键永远不产生这个值 —— 是跨平台可靠信号。）
             */
            if (e.isComposing || e.keyCode === 229) return false;

            const fire = () => {
              const md = getMd().trim();
              if (md) onSubmit(md);
            };

            if (mode === "send") {
              if (e.shiftKey) return false; // Shift+Enter 换行
              e.preventDefault();
              fire();
              return true;
            }

            if (mode === "cmd-enter") {
              if (!(e.metaKey || e.ctrlKey)) return false; // 裸 Enter 换行
              e.preventDefault();
              fire();
              return true;
            }

            return false; // "newline"：什么都不拦
          },
        },
      })
  );
}
