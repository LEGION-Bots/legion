<script lang="ts">
  /**
   * ⭐ 通用输入框 —— 聊天 / todo 新建 / 笔记三处共用这一个组件。
   *
   * ══════════════════════════════════════════════════════════════
   * 两个内核，按需切换（**不是**一个内核做能力阉割）
   * ══════════════════════════════════════════════════════════════
   * | mode | 内核 | 用在哪 |
   * |---|---|---|
   * | `plain` | `<input>` / `<textarea>` | todo 新建（title，不能沾 md） |
   * | `rich`  | Milkdown（ProseMirror + remark） | 聊天（要贴文件）/ 笔记（要全功能） |
   *
   * ⭐ **为什么纯文本不用 Milkdown**（判据，别倒过来做）：
   * 「不渲染 inline / 只认纯文本 / 粘贴不转卡片 / 富文本只取纯文本」
   * 这四条 `<textarea>` **天生全部满足** —— 它压根不懂 markdown。
   * 用 Milkdown 反而要**手动关掉** image schema、mark、remark 改写、paste 规则，
   * 每禁一处都可能漏一处，框架一升级还可能再冒出来。
   *
   * 还有一条更硬的理由：**Milkdown 在 WKWebView 上的 IME 本来就要特殊处理**
   * （WebKit #165004，`compositionend` 早于 Enter keydown）。
   * 而纯文本模式恰恰是 IME 最不能出错的地方 —— 中文标题打错一个字就很显眼。
   * ⇒ 纯文本走 `textarea` 是**零成本零风险**；走 Milkdown 是负收益。
   *
   * ⚠️ **两套内核 ≠ 两套实现**：外壳（工具栏 / 高度档 / placeholder / 按钮灰亮）
   * 与对外 API 全部共用，只有**编辑内核**分派。从外面看就是一个组件、两个形态。
   *
   * ══════════════════════════════════════════════════════════════
   * ⭐ 核心判据：**md 是数据，卡片是渲染**
   * ══════════════════════════════════════════════════════════════
   * rich 模式下框里看到的是卡片，`onsubmit` 拿到的是一段**纯 markdown**：
   *   `嘿嘿![合页总图.pdf](/Users/x/Desktop/合页总图.pdf)内联`
   * ⇒ 存储层 / IPC 契约 / db schema **一个字都不用改**，
   *   下游（`onSend` / note body）收到的还是 string。
   *
   * 对 agent 的收益：附件不需要专门 API，**读那个路径就行** ——
   * 跟它读代码、读文档是同一个动作。
   *
   * ══════════════════════════════════════════════════════════════
   * 三处配置（差异只有这几个 prop）
   * ══════════════════════════════════════════════════════════════
   * | 位置 | mode | variant | layout | submitMode | singleLine |
   * |---|---|---|---|---|---|
   * | 聊天 | `rich` | `chat` | `stack` | `send` | — |
   * | todo 新建 | `plain` | `todo` | `inline` | `send` | ✅ |
   * | 笔记 | `rich` | `note` | `inline` | `cmd-enter` | — |
   *
   * ══════════════════════════════════════════════════════════════
   * ⚠️ 它不是受控组件
   * ══════════════════════════════════════════════════════════════
   * rich 模式下文档状态在 ProseMirror 手里，**不在 Svelte 的 `$state` 里**。
   * 所以不要 `bind:value` —— 提交时用 `onsubmit(md)` 读一次。
   * 这不是缺陷：**md 字符串仍是唯一真相**，编辑器只是它的渲染器
   * （正合「状态不能只活在组件里」）。
   *
   * 设计稿：`docs/design/feature/rich-editor/v1-inline-attachment-input.html`
   */
  import { onMount, onDestroy, untrack } from "svelte";
  import { Editor, rootCtx, defaultValueCtx, editorViewCtx } from "@milkdown/kit/core";
  // ⚠️ **不用 `commonmark` 现成那份** —— 见 `cardOnlySchema` 的说明。
  import {
    docSchema,
    paragraphAttr,
    paragraphSchema,
    textSchema,
    hardbreakAttr,
    hardbreakSchema,
    // ⚠️ 光有 schema 不够 —— **Shift+Enter 的键位绑定要单独装**，见下面 use 链
    insertHardbreakCommand,
    hardbreakKeymap,
    imageAttr,
    imageSchema,
    /**
     * ⭐ 链接 mark（2026-11-15, issue #557）。
     *
     * ## 不加会怎样（实测报的 bug）
     *
     * 从网页上复制一个带标题的链接粘进来，**URL 直接消失**，只剩标题文字。
     *
     * 根因链：
     * 1. `asFilePath` 只认路径前缀 ⇒ URL 判 null
     * 2. 所以走 `plugins.ts` 的放行口 ⇒ 交给浏览器默认粘贴
     * 3. milkdown 的 clipboard 插件看到剪贴板里有 `text/html`，
     *    就 `DOMParser.parseSlice(dom)` —— **不经 remark**
     * 4. 而 schema 里没有 link mark ⇒ `<a href>` 被丢弃，**只留子文本**
     *
     * ⇒ URL 在粘贴那一刻就没了，发出去的消息里根本没有链接。
     *
     * ## 为什么不能靠 remark 那一侧
     *
     * 剪贴板**只有** text/plain 时（比如地址栏复制 URL），走的是 markdown parser，
     * 那条路能保住 URL。但只要剪贴板带 html（网页上复制的一定带），就走 DOMParser。
     * 所以「有时候没事」不是随机 —— 是复制方式的差别。
     *
     * ## 它自带的东西（不用我们写解析代码）
     *
     * · `parseDOM: [{ tag: "a[href]" }]` —— 粘来的 `<a>` 自动认
     * · `parseMarkdown` / `toMarkdown` —— 存盘时写成 `[文字](url)`
     * · `sanitizeLinkHref` —— 只放行 http/https/mailto/tel/ftp，
     *   `javascript:` 这类直接被靖空（跟 `render-bubble.ts` 的协议过滤同一条判据）
     *
     * ⚠️ **只装 mark，不装 `inputRules` / `markInputRules`** —— 后者会做
     * 「打 `[]()` 实时变链接」这种自动转换，那正是本文件要避免的。
     * 这跟 `hardbreak` 那个坑是同一个道理：preset 里 schema 和规则是**分开的**，
     * 我们只挑 schema。
     */
    linkAttr,
    linkSchema,
  } from "@milkdown/kit/preset/commonmark";
  // md 语法一概不转：在 remark 层把非卡片结构拍平成字面量文本
  import { remarkPlainTextOnly } from "$lib/editor/plain-text-only";
  import { listener, listenerCtx } from "@milkdown/kit/plugin/listener";
  import { history } from "@milkdown/kit/plugin/history";
  import { clipboard } from "@milkdown/kit/plugin/clipboard";
  import { cursor } from "@milkdown/kit/plugin/cursor";
  import { trailing } from "@milkdown/kit/plugin/trailing";
  // ⚠️ 不 import `$prose` / `$view` 等 `$` 开头的名字 —— Svelte 保留 `$` 前缀会直接报错。
  //    用它们的插件工厂一律住在 `lib/editor/*.ts` 里。
  import { getMarkdown, replaceAll } from "@milkdown/kit/utils";
  import { TextSelection } from "@milkdown/kit/prose/state";
  import { Fragment, Slice, type Node as ProseNode } from "@milkdown/kit/prose/model";
  import { splitBlock } from "@milkdown/kit/prose/commands";
  import { needsCaretRepair, shouldClearSelection } from "$lib/editor/selection";
  import {
    attachmentSchema,
    attachmentView,
    imageView,
    remarkAttachment,
    baseName,
    isImagePath,
  } from "$lib/editor/attachment";
  import {
    makePlaceholder,
    makeSmartPaste,
    makeEnterBehavior,
    makeBrokenImage,
    makeTriggerPalette,
    type TriggerSnapshot,
  } from "$lib/editor/plugins";
  /** Enter 的判据跟 rich 侧**共用这一份**（见 `enter.ts` 的模块注释） */
  import { decideEnter, type SubmitMode } from "$lib/editor/enter";
  import TriggerPalette from "$lib/components/palette/TriggerPalette.svelte";
  import { createSkillLoader } from "$lib/palette/loader";
import { getPinnedSkills } from "$lib/palette/pinned-skills.svelte";
  import type { PaletteEntry } from "$lib/palette/types";
  import { t } from "$lib/i18n/index.svelte";
  /*
   * ⭐ 默认工具栏的两颗按钮 = shadcn `InputGroup.Button`（2026-12-06 煊指出
   * 「抽屉里的输入框的发送按钮不是 shadcn 样式」）。
   *
   * ## 它们原来是什么
   *
   * 手捣的 `<button class="lg-round lg-send">`，里面直接写字符 `＋` / `↑`。
   * 实测差异（深色主题，煊看出来的）：
   *
   * |            | 手捣（抽屉）                            | shadcn（聊天）       |
   * |------------|--------------------------------------|---------------------|
   * | 尺寸        | 26×26                                | 32×32               |
   * | 发送底色    | 琥珀 **14% 透明** + opacity .55 ⇒ 实际 ~8% | 琥珀**实心**    |
   * | 发送字色    | 琥珀（跟底色同色）                      | 深色（在琥珀上有对比） |
   * | 附件底色    | 近黑 rgb(16,16,21) + 10% 白边           | 4.5% 白 + 15% 白边  |
   * | 图标        | 字符 `＋` / `↑`                         | lucide svg          |
   *
   * ⇒ 深底上那颗发送钮几乎是隐的，而聊天里是同色实心。同一套输入框，两种按钮。
   *
   * ## 为什么改**这里**而不是给三个宿主各写一份 toolbar snippet
   *
   * 聊天那个 snippet 有自己的东西（CapabilityChip / ModelPicker），不能共用。
   * 而默认工具栏只有两份（待办新建 / 笔记抽屉）—— 写两份 snippet 就是「两处各写一份」，
   * 迟早漂回两副长相（本仓已经吃过：日期竖排、笔记条数、done 划线）。
   * 改这份默认实现，两个待办位置同时跟上。
   *
   * ## 尺寸选 `icon-xs`（24px）而不是聊天的 `icon-sm`（32px）
   *
   * 内联布局（待办新建）的壳内高只有 26px（44 − 2×8 − 2×1），
   * 32px 的钮会溢出壳。24px 也跟原来那颗 26px 的尺寸几乎一致。
   * 形状、变体、颜色跟聊天完全相同 —— 差别只在尺寸档。
   */
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import Plus from "@lucide/svelte/icons/plus";
  import ArrowUp from "@lucide/svelte/icons/arrow-up";
  import { ipc } from "$lib/ipc";
  import { getHotkeyStore } from "$lib/hotkeys/index.svelte";
  import { parseCombo, matchesCombo } from "$lib/hotkeys/combo";
  import { VoiceHoldMachine, HOLD_MS } from "$lib/voice/voice-hold";
  import { isImeComposing } from "$lib/ime";
  import { createRecorder } from "$lib/voice/recorder";
  import { encodeWav, bytesToBase64, WAV_SAMPLE_RATE } from "$lib/voice/wav-encoder";
  import { toast } from "svelte-sonner";
  import Mic from "@lucide/svelte/icons/mic";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  // 失效占位（`.lg-broken`）的样式在这里 —— 跟气泡共用一套视觉
  import "$lib/markdown/bubble.css";

  /**
   * ⭐ **只留卡片的 schema**（2026-11-04 煊拍板）。
   *
   * ══════════════════════════════════════════════════════════════
   * 输入框用富文本，**只为一件事**：文件/图片链接显示成卡片
   * ══════════════════════════════════════════════════════════════
   * 煊的原话：
   *   「md 的支持，我体验了下感到非常难受 —— 转换后格式变了反而更影响我编辑。」
   *   「有样式反而不舒服。workbuddy 等带卡片但不带样式，用着反而舒服。」
   *
   * ⇒ **md 语法一概不转，只有卡片转。** 跟 workbuddy 保持一致。
   * 半转比全不转更糟：先给承诺（`# ` 真变大了），再逐条失信（`- ` 没圆点）。
   *
   * ══════════════════════════════════════════════════════════════
   * 保留什么
   * ══════════════════════════════════════════════════════════════
   * 这几样是「编辑器的骨架」和「卡片」，**不是 md 语法**：
   * - `doc` / `paragraph` / `text` / `hardbreak` —— 段落、文字、换行（没这些没法编辑）
   * - `image`  —— 图片缩略图（贴 png 走这条）
   * - `attachment` —— 文件卡片本体（在下面单独 use）
   *
   * ══════════════════════════════════════════════════════════════
   * ⚠️ 光删 schema 会**丢内容**，必须配 `remarkPlainTextOnly`
   * ══════════════════════════════════════════════════════════════
   * mdast 会照常解析出 heading/list，schema 里没有 ⇒ 整段消失。
   * 所以 parse 之后先把这些结构**拍平成字面量文本**（用 position
   * 从原始 markdown 精确切片，`# 标题` 就还原成 `# 标题`），再进 schema。
   * 责任在 `$lib/editor/plain-text-only.ts`。
   *
   * ══════════════════════════════════════════════════════════════
   * 为什么不用 `commonmark` 现成那份
   * ══════════════════════════════════════════════════════════════
   * 它是 `[schema, inputRules, markInputRules, commands, keymap, plugins].flat()`：
   * - `inputRules` / `markInputRules` = 打字时实时改结构（`# ` 变标题的元凶）
   * - 其余各段都绑着完整 schema 的节点，压缩 schema 后留着只会引入
   *   对不存在节点的引用（`syncHeadingId` / `syncListOrder` 之类）。
   * ⇒ **一个都不装，只装自己需要的最小集。**
   */
  const cardOnlySchema = [
    docSchema,
    paragraphAttr,
    paragraphSchema,
    textSchema,
    hardbreakAttr,
    hardbreakSchema,
    imageAttr,
    imageSchema,
    /**
     * ⭐ 链接 mark —— 为什么它算「卡片」而不是「md 语法」
     *
     * 本文件的总原则是「md 语法一概不转」（见 `plain-text-only.ts`），
     * 判据是「会不会让用户看到『这不是我打的字符』」。
     *
     * 链接**不适用这条判据**：
     * · 用户手打的 `[文字](url)` 仍然是字面量（remark 那条路拍平）
     * · 而**粘贴进来的链接是别人给的结构** —— 它本来就是链接，
     *   不是「用户打的字符」。不保留它就是**丢信息**（实测：URL 直接消失）
     *
     * ⇒ 判据补一句：**自己打的字要原样，别人给的结构要留住。**
     */
    linkAttr,
    linkSchema,
  ].flat();

  /**
   * 编辑内核。
   *
   * ⚠️ **默认 `plain`** —— 能力要显式开启。
   * 2026-10-22 的现场：todo 新建框误开成富文本，`![合页总图.pdf](/Users/x/...)`
   * 这种 md 原文直接进了 title 字段，把标题搞乱了。
   * **能贴附件是「能力」，默认必须安全。**
   */
  export type Mode = "plain" | "rich";
  /** 尺寸档 —— 决定 min/max-height 与字号细节 */
  export type Variant = "chat" | "todo" | "note";
  /** 布局 —— stack: 内容在上工具栏在下；inline: 内容在左按钮在右 */
  export type Layout = "stack" | "inline";
  /** 焦点环画在哪一层 —— 见下面 `focusRing` 那段注释 */
  export type FocusRing = "self" | "host";

  /** 暴露给父组件的命令式接口 */
  export type MarkdownInputApi = {
    /** 当前内容（plain = 原文；rich = markdown） */
    getMarkdown: () => string;
    /** 清空 */
    clear: () => void;
    /** 覆盖内容 */
    setMarkdown: (md: string) => void;
    focus: () => void;
    /**
     * 在光标处插一个文件卡片。
     * ⚠️ `plain` 模式下是 **no-op** —— 纯文本装不下卡片（那是 md 语法）。
     */
    insertAttachment: (opts: { name: string; href: string; size?: string }) => void;
    /**
     * 当前技能清单（= `listSkills` 的最新一次结果）。
     *
     * ## 为何要在这里暴露，而不是让调用方自己调 `listSkills`
     *
     * 技能清单的**持有者**是本组件（`skillEntries`）—— 它负责
     * 「面板打开时重拉」（那个 bug 的修复就在下面 `refreshSkills` 的注释里）。
     * 输入框上方那条快捷入口需要的正是“名字 → path”这张表。
     *
     * 如果 `ChatPane` 自己再拉一份：
     * · 往 skills 目录里放一本新的 ⇒ 面板里有了，**chip 那边还以为不存**
     * · 删一本 ⇒ chip 显示一个其实已经不存在的入口
     * ⇒ 两个消费者，各存各的陈旧状态。**一份数据两个事实源**的典型写法。
     *
     * ⚠️ 这是个 getter（不返回拷贝）—— 它只用于展示与查 path，
     * 调用方**不要**改这个数组。
     */
    getSkillEntries: () => PaletteEntry[];
    /** 在光标处插一张图片。⚠️ `plain` 模式下 no-op。 */
    insertImage: (opts: { src: string; alt?: string }) => void;
    /**
     * 在光标处插一段**纯文本**（两个内核都支持）。
     *
     * ⚠️ 存在的理由很具体：智能粘贴**接管**了 paste 事件（`preventDefault` 已发生），
     * 但剪贴板里既没文件也没图 —— 那时不自己插就是**静默丢内容**。
     * 见 `plugins.ts` 的 `pasteIntoPlace` 第四级。
     */
    insertText: (text: string) => void;
    /**
     * 在光标处**另起一个空段落**，光标落到新段落里。
     *
     * ⚠️ 为什么要单独一个方法，而不是让调用方自己 `insertText("\n\n")`：
     * 实测（2026-11-20，真 MarkdownInput 探针）文本节点里的**连续换行**会被
     * 序列化成 HTML 实体：
     *
     * ```text
     * insertText("> a") → insertText("\n\n") → insertText("评语")
     * getMarkdown() === "\\> a&#xA;&#xA;评语\n"   ← 评语那行前面全是实体，agent 看不懂
     * ```
     *
     * 而真段落节点序列化是干净的 `\n\n`。⇒ **段落是结构，不是字符**，
     * 别用换行字符去伪装它（跟 `> ` 那个转义坑同源：看不见的变换最难查）。
     */
    insertParagraph: () => void;
    /** 弹文件选择框并插入。⚠️ `plain` 模式下 no-op。 */
    pickAndInsert: () => Promise<void>;
  };

  let {
    placeholder,
    mode = "plain",
    variant = "chat",
    layout = "stack",
    submitMode = "send",
    /**
     * 严格单行（仅 `plain` 有效）。
     *
     * 用在 todo 新建的 title 上：**title 换行没意义**（列表里只显示一行）。
     * 实现用 `<input>` —— 它天生不接受换行、粘贴多行自动折叠，
     * 是浏览器自带的语义，不用自己造。
     */
    singleLine = false,
    /**
     * 能不能拖拽调高度。
     *
     * ⚠️ **默认 false** —— 单行的 title（todo 新建）拖高了也只显示一行，
     * 给个手柄反而是误导。只在**多行**输入框上开（聊天 / 笔记）。
     *
     * 上限 = 最近 `[data-resize-host]` 祖先高度的 **1/3**
     * （剩下 2/3 留给内容区，这是「输入框不该吃掉半屏」的判据）。
     */
    resizable = false,
    disabled = false,
    initialValue = "",
    onsubmit,
    onchange,
    onapi,
    /**
     * ⭐ **本组件即将销毁时，把最后一帧内容递出来**（issue #809）。
     *
     * ## 为什么需要这个口子
     *
     * 父组件想在「自己快要被销毁」时存草稿，看起来调 `api.getMarkdown()` 就行。
     * 实测（2026-11-22，Svelte 5）**不行**：销毁顺序是「**子先父后**」——
     *
     * ```text
     * [PROBE809] MarkdownInput cleanup; md= "probe-order-809\n"   ← 子先，内容还在
     * [PROBE809] ChatPane   cleanup; api= ""                      ← 父后，已经没了
     * ```
     *
     * 那时本组件的 cleanup 已经把 `editor` 置空，`api.getMarkdown()` 只能返回 `""`
     * ——而且**不报错**，父组件会以为「本来就没草稿」。这是典型静默失效。
     *
     * ⇒ 唯一确定的时机是**自己这一帧还活着的时候**。本组件只负责「把最后一帧
     *   递出去」，不关心拿来干什么（存草稿 / 日志 / 什么都不做）。
     *
     * ⚠️ 调用点在 cleanup 里，**必须在 `editor?.destroy()` 之前** —— 那条顺序
     *   就是这个口子存在的全部意义。
     */
    onlastcontent,
    /**
     * 按 `Esc` 时做什么。**不传 = 什么都不做，事件照常冒泡**
     * （笔记抽屉正是靠冒泡去关自己，见 plugins.ts 的注释）。
     */
    onescape,
    /** 自定义工具栏（不传 = 默认「＋ + 提交」；`plain` 模式自动隐藏「＋」） */
    toolbar,
    /**
     * 工具栏窄面板兜底：**允许换行**（默认 false，保持聊天等档位原样）。
     *
     * 用在 todo 审批栏：详情面板窄到内容区 < 按钮组固有宽度时，
     * `nowrap` + 按钮 `min-width:auto` 会让最后一个按钮溢出、被面板
     * `overflow:hidden` 裁掉半个（实测「打回」只剩箭头 + 「打」）。
     * 开这个口子让按钮整组退到下一行，而不是被吃掉。
     */
    toolbarWrap = false,
    /**
     * 接不接受「从 Finder 拖文件进来」。
     *
     * ⚠️ **默认 `false`** —— 拖拽事件是**窗口级**的（Tauri 的 webview 事件，
     * 不是元素级），页面上一堆输入框会**同时**收到。所以必须：
     *   · 显式开（不靠默认值把每个输入框都变成拖放目标）
     *   · 靠**落点坐标**判断这一下到底归谁（见 `insideDropZone()`）
     * 判据：只在「这块区域真的是附件输入区」的地方开（聊天输入框）。
     */
    acceptDrop = false,
    /**
     * 焦点环画在哪一层。
     *
     * · `"self"`（默认）—— 画在 `.lg-md` 这一层。适用于**本组件自己就是最外层可见边界**的档位：
     *   待办新建（`.compose` 只有一条 `border-top`）、笔记抽屉（只有 `.d-foot` 的 `border-top`）。
     * · `"host"` —— 本组件**不画**，交给宿主画在宿主的壳上。适用于**宿主在外面又套了一个
     *   圆角框**的档位（聊天：`InputGroup.Root` 那层 14px 圆角 + `px-3 py-2`）。
     *
     * ## 为什么必须是显式开关，不能自动判
     * CSS 选不了祖先 —— `.lg-md` 不知道自己外面有没有壳、壳的圆角多大。
     * 而 `.lg-md` **没有边框、没有背景**（见 `.lg-md` 那条），它只是内层布局容器：
     * 环画在它身上，外面再有一个圆角框，就是「框里套框」——
     * 实测聊天那档环 452×78 @8px、壳 478×96 @14px，横向内缩 13px、纵向 9px，
     * 四角半径还对不上（2026-11-28 煊：「输入框 focus 有个不匹配大小的 outline」）。
     *
     * 判据：**环必须跟用户看见的那条框同一条边。** 谁是可见边界，谁画环。
     */
    focusRing = "self",
    /**
     * 语音输入开关（issue #1490）。
     *
     * ⚠️ **默认 false**，只有聊天输入框开 —— 理由跟 `acceptDrop` 同源：
     * 本组件是聊天 / 待办 / 笔记**三处共用**的，而「长按空格说话」只对聊天有意义。
     * 待办标题（`singleLine`）长按空格录一段话进去是灾难，不是功能。
     * ⇒ 显式开，不靠默认值把每个输入框都变成录音入口。
     */
    voiceInput = false,
  }: {
    placeholder: string;
    mode?: Mode;
    variant?: Variant;
    layout?: Layout;
    submitMode?: SubmitMode;
    singleLine?: boolean;
    resizable?: boolean;
    disabled?: boolean;
    initialValue?: string;
    onsubmit: (md: string) => void;
    onchange?: (md: string) => void;
    onapi?: (api: MarkdownInputApi) => void;
    onlastcontent?: (md: string) => void;
    onescape?: () => void;
    toolbar?: import("svelte").Snippet<[{ submit: () => void; pickFiles: () => void; hasContent: boolean }]>;
    toolbarWrap?: boolean;
    acceptDrop?: boolean;
    focusRing?: FocusRing;
    voiceInput?: boolean;
  } = $props();

  const isRich = $derived(mode === "rich");
  /** plain 模式下**「＋」压根不渲染** —— 结构上做不到，比"渲染了但禁用"可靠 */
  const canAttach = $derived(isRich);

  /** 有没有内容 —— 驱动提交按钮的 disabled 态（两个内核共用） */
  let hasContent = $state(false);

  /* ══════════════════════════════════════════════════════════
     拖拽调高度
     ══════════════════════════════════════════════════════════
     ## 两态设计（关键）
     · **auto**（`manualHeight === null`）：跟内容长，受 CSS min/max 约束
       —— 这是**原有行为，完全不变**
     · **manual**（拖过之后）：高度固定，内容超出就滚动

     判据：不能因为加了「能调高度」就把「跟着内容长」搞坏 ——
     后者才是默认该有的样子（大多数人不调，内容长到一定程度自己撑开）。

     ## 为什么 max 要用 JS 算
     `.composer` 的高度**由内容决定**（`flex: 0 0 auto`），
     CSS 百分比 `max-height: 33%` 会形成「父高取决于子、子高取决于父」的循环 ⇒ 无效。
     ⇒ 必须量真实像素：找最近的 `[data-resize-host]`（聊天面板 / 抽屉面板），
       取它 `clientHeight / 3`。用 ResizeObserver 跟住它（窗口一缩，上限跟着变）。
     ══════════════════════════════════════════════════════════ */

  /** 手动高度（px）；`null` = auto 态 */
  let manualHeight = $state<number | null>(null);
  /** 上限（= 容器高 / 3）；容器找不到时退回视口 */
  let maxDragHeight = $state(260);
  /** 正在拖 */
  let dragging = $state(false);
  /** 内容容器（拖拽要改它的高度） */
  let contentEl = $state<HTMLElement>();
  /**
   * 组件根元素 —— 用来往上找 `[data-resize-host]` / `[data-resize-edge]`。
   * ⚠️ 用根元素而不是内容元素：plain 内核没有 `mountEl`，根元素**两个内核都有**。
   */
  let rootEl = $state<HTMLElement>();

  /* ══════════════════════════════════════════════════════════
     从 Finder 拖文件进来 → 变卡片
     ══════════════════════════════════════════════════════════
     ## 为什么用窗口级事件，而不是 HTML5 的 drop

     `dragDropEnabled` 默认 `true` ⇒ Tauri（wry）在**窗口层**把拖拽整个接管了，
     HTML5 的 `dragover` / `drop` **压根不会派发到页面**。

     ⚠️ 跟 `TodoPanel.svelte` 里那条「WKWebView 不派发 `drop`」**不是一回事**：
     那条说的是**窗口内自己发起的** HTML5 拖拽（列表项拖进组），确实不通，
     所以那边手写了 Mouse Events。**外部文件拖进来**走的是 NSDraggingDestination，
     有事件、而且 `paths` 是**完整绝对路径**（前端拿不到的东西）。

     ## 为什么要判落点

     事件是**窗口级**的 —— 拖到窗口任何角落，页面上**每个** MarkdownInput
     都会收到。不判断的话拖一次会被所有输入框**各插一遍**卡片。
     ⇒ 拿 `position`（**物理像素**，要除 `devicePixelRatio`）跟自己的 rect 比。

     ## 用 `rootEl` 而不是 `contentEl`

     用户心理上拖向的是「输入框」这个整体（包括工具栏），不只文字区。
     ════════════════════════════════════════════════ */
  /** 有文件正悬在本输入框上方（画高亮用） */
  let dropActive = $state(false);

  onMount(() => {
    if (!acceptDrop || !isRich) return;

    /**
     * 落点在本输入框内吗？
     *
     * ⚠️⚠️ **坐标系有两套，不能无脑除 dpr**（2026-11-10 真机实测）
     *
     * Tauri 的类型叫 `PhysicalPosition`，但 macOS 上 wry 传的是
     * `NSPoint`（`drag_info.draggingLocation()`）—— 那是 **Cocoa 的逻辑点**。
     * 而 DOM 的 `getBoundingClientRect()` 返回的也是 CSS 像素。
     * **两者单位相同** ⇒ 再除 dpr 就错了一半。
     *
     * 真机诊断输出（dpr=2，输入框 rect=[295,742,1004,942]）：
     * ```
     * pos=(536,875) ⇒ 原值 (536,875)   → 在框内 ✅
     *               ⇒ 除 dpr (268,437.5) → 在框外 ❌（掉到左边图标栏）
     * ```
     * 那就是“拖进去毫无反应”的真因 —— 事件明明来了，只是被判成“不在框内”。
     *
     * ⚠️ 那为什么还留着除 dpr 那一路：Windows / Linux 上可能是真物理像素
     * （本轮只在 macOS 验过）。两种都试，任一中就算命中。
     * 代价：只有当“两种坐标恰好一个在框内、一个在框外”时才会误判 ——
     * 那需要输入框正好卡在页面中线附近，而且只影响“多插一张或少插一张”。
     */
    const insideDropZone = (pos?: { x: number; y: number }) => {
      if (!pos || !rootEl) return false;
      const dpr = window.devicePixelRatio || 1;
      const r = rootEl.getBoundingClientRect();
      const inRect = (x: number, y: number) =>
        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
      // 原值优先（macOS 实测命中这侧），再试除 dpr
      return inRect(pos.x, pos.y) || inRect(pos.x / dpr, pos.y / dpr);
    };

    /**
     * 订阅失败时降级成空句柄，**不诈尸**。
     * （外部浏览器 viewer / 快通道没有这些事件，`listen` 可能 reject。）
     */
    const listenSafe = (evt: Parameters<typeof ipc.listen>[0], fn: (p: never) => void) =>
      ipc.listen(evt, fn as never).catch(() => () => {});

    const unsubs: (() => void)[] = [];
    let disposed = false;

    void (async () => {
      const subs = await Promise.all([
        listenSafe("tauri://drag-enter", (p: { paths?: string[]; position?: { x: number; y: number } }) => {
          if (insideDropZone(p?.position)) dropActive = true;
        }),
        // `over` 只有 position（没有 paths）—— 用来跟手修正高亮
        listenSafe("tauri://drag-over", (p: { position?: { x: number; y: number } }) => {
          dropActive = insideDropZone(p?.position);
        }),
        listenSafe("tauri://drag-leave", () => {
          dropActive = false;
        }),
        listenSafe(
          "tauri://drag-drop",
          (p: { paths?: string[]; position?: { x: number; y: number } }) => {
            const inside = insideDropZone(p?.position);
            dropActive = false;
            if (!inside) return;
            // 分流跟粘贴**共用**同一份（`insertPathAsCard` 是唯一的「路径 → 卡片」点）
            for (const path of p?.paths ?? []) {
              if (isImagePath(path)) api.insertImage({ src: path, alt: baseName(path) });
              else api.insertAttachment({ name: baseName(path), href: path });
            }
          }
        ),
      ]);
      // 订阅期间组件已卸载 ⇒ 立刻退订（不能留给已死的组件）
      if (disposed) subs.forEach((u) => u());
      else unsubs.push(...subs);
    })();

    return () => {
      disposed = true;
      for (const u of unsubs) u();
    };
  });

  /**
   * 手柄的**嵌法**：
   *  · `"edge"`   —— 父容器标了 `[data-resize-edge]`（有定位基准）⇒ 手柄**绝对定位贴到
   *                  它的上边缘**，跟那条 border 合为一条线
   *  · `"inline"` —— 没标注（兜底）⇒ 手柄在输入框内部，独立一条
   *
   * ⭐ 为什么要有 edge 模式（2026-10-22 煊指出）：
   * 第一版手柄放在输入框内部，而 `.composer` 自己有一条 `border-top` ——
   * 视觉上变成**上下两条平行的线**：用户会认为上面那条细的才是抓手，
   * 我那条像是"突然多出来的一个独立把"。
   * 判据：**一个边界只该有一个视觉表现。**
   */
  let dock = $state<"edge" | "inline">("inline");

  /** auto 态的最小高度（拖拽的下限） */
  const MIN_DRAG_HEIGHT = 40;
  /** 上限比例 —— 输入框最多占容器 1/3，剩下 2/3 留给内容 */
  const MAX_RATIO = 1 / 3;

  /**
   * 量「父容器」的高度并算出上限。
   * 找不到 `[data-resize-host]` 就退回视口高度 —— 有兜底，不会算不出上限。
   */
  function measureMax() {
    const host = rootEl?.closest<HTMLElement>("[data-resize-host]");
    const h = host?.clientHeight || window.innerHeight;
    maxDragHeight = Math.max(MIN_DRAG_HEIGHT, Math.round(h * MAX_RATIO));
  }

  onMount(() => {
    if (!resizable) return;
    // 父容器有没有给我一个"边界"可以贴 —— 有就贴上去（跟它的 border 合成一条线）
    dock = rootEl?.closest("[data-resize-edge]") ? "edge" : "inline";
    measureMax();

    // 容器尺寸变化（窗口缩放 / 侧栏收起）⇒ 上限跟着变，超了要夹回来
    const host = rootEl?.closest<HTMLElement>("[data-resize-host]");
    if (!host || typeof ResizeObserver === "undefined") return;

    const ro = new ResizeObserver(() => {
      measureMax();
      if (manualHeight !== null && manualHeight > maxDragHeight) {
        manualHeight = maxDragHeight;
      }
    });
    ro.observe(host);
    return () => ro.disconnect();
  });

  /** 拖拽开始（手柄上按下） */
  function onHandleDown(e: PointerEvent) {
    if (!resizable) return;
    const el = contentEl;
    if (!el) return;
    e.preventDefault(); // 别让浏览器把它当文本选择

    const startY = e.clientY;
    const startH = el.getBoundingClientRect().height;
    const pointerId = e.pointerId;
    dragging = true;

    // 拖的时候禁掉全局选中 —— 否则会顺手选中一片消息文字
    document.body.style.userSelect = "none";
    document.body.style.cursor = "ns-resize";

    const onMove = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return; // 多指针（触屏）只跟按下的那一根
      // 往上拖 = 变高
      const next = startH - (ev.clientY - startY);
      manualHeight = Math.round(Math.min(maxDragHeight, Math.max(MIN_DRAG_HEIGHT, next)));
    };

    const onUp = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      dragging = false;
      document.body.style.userSelect = "";
      document.body.style.cursor = "";
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };

    /**
     * ⚠️ 监听挂 **window**，不挂在手柄上（2026-10-22 实测踩到）。
     *
     * 一开始用 `setPointerCapture` + 监听挂手柄，理由是「拖出元素范围也能跟手」。
     * 但 `setPointerCapture` **会抛 `NotFoundError`**（没有活跃指针时），
     * 而异常直接打断了函数剩下的部分 ⇒ `dragging` 没置位、监听一个都没绑上
     * ⇒ **整个拖拽完全失效，而且不报错**（只是"拖不动"）。
     *
     * ⇒ 挂 window 才是本质需求（拖到哪都要跟手），pointer capture 只是它的
     *    一种实现手段，而且不可靠。挂 window 后不依赖任何捕获，行为一样稳。
     */
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  /** 双击手柄 ⇒ 回到 auto 态（跟内容长） */
  function resetHeight() {
    manualHeight = null;
  }

  /** 键盘可达：上下键也能调（无障碍；也方便精确微调） */
  function onHandleKey(e: KeyboardEvent) {
    if (!resizable) return;
    const step = e.shiftKey ? 32 : 8;
    const cur = manualHeight ?? contentEl?.getBoundingClientRect().height ?? MIN_DRAG_HEIGHT;
    if (e.key === "ArrowUp") {
      e.preventDefault();
      manualHeight = Math.round(Math.min(maxDragHeight, cur + step));
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      manualHeight = Math.round(Math.max(MIN_DRAG_HEIGHT, cur - step));
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      resetHeight();
    }
  }

  /* ══════════════════════════════════════════════════════════
     plain 内核：原生 input / textarea
     ══════════════════════════════════════════════════════════ */
  /**
   * ⚠️ `untrack` 是**故意的**：`initialValue` 只在**创建时读一次**。
   *
   * 之后的内容归用户输入（`plainValue` 自己就是真相）。
   * 如果跟着 props 变，用户正在打字时父组件一刷新就把字冲了。
   *
   * 「关掉再打开同一条草稿还在」不靠这个 —— 靠父组件在**重建时**传入
   * （见 `TodoDrawer.svelte` 的 `noteDraft`：`{#if item}` 里的组件会被销毁重建，
   *   重建时 `initialValue` 才有新值）。
   */
  let plainValue = $state(untrack(() => initialValue));
  let plainEl = $state<HTMLInputElement | HTMLTextAreaElement | undefined>();

  function onPlainInput() {
    hasContent = plainValue.trim().length > 0;
    onchange?.(plainValue);
  }

  /**
   * 单行模式下粘贴多行文本 ⇒ **换行折叠成空格**。
   *
   * 为什么是折叠而不是截断/拒绝：
   * 用户粘一段多行文本进 title，最合理的结果是「变成一行」（信息不丢）；
   * 截断会丢内容，拒绝会让人莫名其妙。
   *
   * ⚠️ 不完全依赖浏览器默认行为 —— `<input>` 粘贴多行时
   * 各浏览器处理不一致（有的拼成一行、有的丢换行、有的保留空白）。
   * 手动处理才确定。
   */
  function onPlainPaste(e: ClipboardEvent) {
    if (!singleLine) return;
    const text = e.clipboardData?.getData("text/plain") ?? "";
    if (!/[\r\n]/.test(text)) return; // 没有换行 ⇒ 走默认粘贴
    e.preventDefault();
    const collapsed = text.replace(/\s*\r?\n\s*/g, " ").trim();

    const el = plainEl;
    if (!el) return;
    const start = el.selectionStart ?? plainValue.length;
    const end = el.selectionEnd ?? plainValue.length;
    plainValue = plainValue.slice(0, start) + collapsed + plainValue.slice(end);
    // 光标落到插入内容之后
    queueMicrotask(() => {
      const caret = start + collapsed.length;
      el.setSelectionRange(caret, caret);
    });
    onPlainInput();
  }

  /** 上一次「可能是双击第一下」的 Enter 时刻 —— 跟 rich 侧同构，各实例各一份 */
  let plainLastEnterAt = 0;

  /**
   * plain 的键盘语义。
   *
   * ⚠️ 判定逻辑**不在这里** —— 跟 rich 侧共用 `./enter.ts` 的 `decideEnter`。
   *
   * 之前是两处各写一份、靠注释「必须保持一致」约束 —— 那是**同一份判据两个事实源**，
   * 加档位时必然只改一处。现在一份判据，两处只负责副作用。
   */
  function onPlainKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      onescape?.();
      return; // ⚠️ 不拦 —— 让事件冒泡（抽屉靠它关自己）
    }

    const result = decideEnter(e, {
      mode: submitMode,
      lastEnterAt: plainLastEnterAt,
      now: Date.now(),
      singleLine,
      // ⚠️ 用 plainValue 而不是 hasContent：keydown 这一刻 plainValue 一定是最新的
      hasContent: plainValue.trim().length > 0,
    });
    plainLastEnterAt = result.nextLastEnterAt;

    if (result.decision !== "submit") return;

    e.preventDefault();
    submit();
  }

  /* ══════════════════════════════════════════════════════════
     rich 内核：Milkdown
     ══════════════════════════════════════════════════════════ */
  /** ⚠️ `$state` 是必须的 —— `bind:this` 绑到普通变量会拿到 `undefined` 且不触发更新 */
  let mountEl = $state<HTMLDivElement>();
  let editor: Editor | null = null;

  /**
   * ⚠️ 最新值的引用箱。
   *
   * 为什么需要：Milkdown 插件在 ProseMirror 的事件循环里跑，
   * 那是**组件响应式作用域之外**。闭包里直接读 `onsubmit` / `placeholder`
   * 会永远读到创建那一刻的值。
   * ⇒ 用这个箱子存最新引用，插件每次调用时读箱子。
   */
  const latest = {
    onSubmit: (md: string) => {},
    onPlaceholder: () => "",
    onEscape: undefined as (() => void) | undefined,
    disabled: false,
  };

  $effect(() => {
    latest.onSubmit = onsubmit;
  });
  $effect(() => {
    latest.onPlaceholder = () => placeholder;
  });
  $effect(() => {
    latest.onEscape = onescape;
  });

  /* ══════════════════════════════════════════════════════════
     `/` `>` 补全面板（#4 阶段 3）

     ⚠️ 面板的**开关**不存这儿 —— 它是从文档推导的（`palette/trigger.ts`）。
     这里只存两样：插件回调送来的快照、和懒加载的技能清单。
     ══════════════════════════════════════════════════════════ */
  /** 面板只接 chat 形态 —— todo / note 那几处不需要 `/`（也不该弹） */
  const paletteOn = $derived(isRich && variant === "chat");

  let paletteSnap = $state<TriggerSnapshot>({ palette: { open: false }, span: null });

  /**
   * 面板组件实例 —— 只借它的 `handleKey`。
   *
   * ⚠️ **候选数（`itemCount`）在组件内部**（过滤 + 兜底之后），宿主算的是另一个数。
   * 两边一漂就是「回车选了空气」。
   */
  let paletteComp = $state<{ handleKey: (key: string) => boolean } | null>(null);

  /**
   * 技能清单。
   *
   * ## ⚠️ **每次打开面板都重新拉**（2026-11-23，煊报的 bug）
   *
   * 之前是「整个进程只拉一次」（`skillsLoaded`）。后果：往 skills 目录里放了新 skill
   * **必须重启应用**才看得见 —— 而感知块那边**下一轮就看见了**。
   *
   * 那个 bug 的形状是最坏的一种：agent 知道有这本、用户在面板里搜不到，
   * 只会以为「我没装」。而 Rust 侧 `FsSkillSource` 的注释里早就写着
   * 「不缓存 —— 缓存会让『新装的 skill』静默不出现」，前端这层等于把它挖回来了。
   *
   * 拉取/作废/失败保留的语义全在 `$lib/palette/loader`（那里能单测，这里不能）。
   *
   * ## ⚠️ 只在**打开的那一下**拉，不在面板开着时换
   *
   * 面板开着时替换 entries ⇒ 过滤结果重排 ⇒ 用户正打算回车，选中的变成另一本。
   * 判据同 `sort_skills`：**顺序不能抖**。
   */
  let skillEntries = $state<PaletteEntry[]>([]);

  const skillLoader = createSkillLoader(() => ipc.call("listSkills", {}));
  /**
   * 技能快捷入口（2026-11-30）—— 单例，跟 `App.svelte` / `SkillPinBar` 同一份。
   * ⚠️ 不要在组件里 `createPinnedSkillsStore()` 新建一个：
   *    那样 Tab 钉住的改动不会传到输入框上方那条（两份 state，各自不互动）。
   */
  const pinnedSkills = getPinnedSkills();

  /** 重拉。作废/失败时**不动** `skillEntries`（loader 会告诉我们有没有被采纳）。 */
  async function refreshSkills() {
    if (await skillLoader.reload()) skillEntries = skillLoader.entries;
  }

  /*
   * ⭐ **挂载时先拉一次**。
   *
   * 不预拉的后果：第一次按 `/` 时 `skillEntries` 还是空 ── `TriggerPalette`
   * 看到 `ranked.length === 0` 就去渲染**两条兜底**（「帮我找 技能」），
   * 几毫秒后才被真清单顶掉。那个闪烁比「慢一下才有内容」难看得多。
   *
   * 失败无所谓：用户按 `/` 时会重试（失败不清空、不标记）。
   */
  onMount(() => {
    void refreshSkills();
  });

  /**
   * 给模板用的收窄视图（`$state` proxy 上直接窄化属性 TS 不认）。
   *
   * 2026-12-12：`@` 触发整条链路已删，`PaletteMode` 只剩 `"skill" | "command"`，
   * 原先为排掉 `"file"` 做的源头收窄也就不需要了 —— `paletteView` 直接反映
   * `paletteSnap`。别把 `"file"` 加回来。
   */
  const paletteView = $derived(
    paletteSnap.palette.open
      ? {
          open: true as const,
          mode: paletteSnap.palette.mode,
          query: paletteSnap.palette.query,
        }
      : { open: false as const, mode: "skill" as const, query: "" }
  );
  /**
   * 选中一条。
   *
   * ⚠️ **先删触发符那一段，再插。** 顺序反过来的话 `from/to` 已经随插入漂了。
   * 两行不是一次 transaction —— 但都在同一个同步块里跑，用户看不到中间态。
   */
  function onPalettePick(entry: PaletteEntry) {
    const snap = paletteSnap;
    if (!snap.palette.open || !snap.span) return;
    const { from, to } = snap.span;

    withView((view) => {
      view.dispatch(view.state.tr.delete(from, to));
    });

    if (entry.kind === "skill") {
      /*
       * ⚠️ `name` 传**技能名**，不是 `baseName(path)`。
       *
       * 43 本的 `SKILL.md` 文件名全一样，传 baseName 的话面板里插三本、
       * 三张卡全显示「SKILL.md」。
       */
      api.insertAttachment({ name: entry.name, href: entry.path });
    } else if (entry.kind === "template") {
      api.insertText(entry.insert);
    }
    // `command` 是阶段 4 的事 —— 那时这里要「执行」而不是「插入」

    paletteSnap = { palette: { open: false }, span: null };
  }

  /**
   * `Tab` 钉住（2026-11-30）。
   *
   * ## 为何钉住**不删触发符、不关面板**
   *
   * `pick`（Enter）是「选了它、用它」—— 所以要删 `/xxx`、关面板。
   * `pin` 是「把地址存起来，以后常用」—— 用户可能连着钉几本，
   * 而且当前这条他大概还想继续插。
   *
   * ⇒ 输入框里的 `/xxx` **原样留着**，面板也不关。用户想插就按 Enter。
   *
   * ⚠️ 已钉过的再按 Tab = **取消钉住**（2026-12-03 煊要的）。
   * 走 `toggle` 而不是 `add`：同一个键来回切，跟 chip 上的 ✕ 落到同一个动作
   * （`store.remove`）—— 两处共用一份状态，不会各说各话。
   * 面板里那条的钉子图标跟着消失，用户当场看得见。
   */
  function onPalettePin(entry: PaletteEntry) {
    // TriggerPalette 已经挡住了非 skill，这里第二道 —— 免得将来有人绕过组件直接调
    if (entry.kind !== "skill") return;
    pinnedSkills.toggle(entry.name);
  }

  /**
   * 行尾两个图标按钮（2026-12-12）—— 用 opener 打开技能文件 / 在文件夹中定位。
   *
   * ⚠️ 跟 MarkdownBody 的 openFile / revealInFolder 同一条纪律：
   * **失败必须让用户看见**。Rust 侧对「路径不存在」会明确报错，
   * 这里吞掉的话用户看到的是「点了没反应」—— 这类 bug 最难查。
   *
   * ⚠️ 不关面板、不删触发符：这跟 pin 一样是「顺手做的事」，
   * 用户可能还想接着插这张技能卡（打开看看再决定）。
   */
  async function ipcWithNotice(
    cmd: "openWithDefault" | "revealInFolder",
    path: string,
    failMsg: string
  ): Promise<void> {
    try {
      await ipc.call(cmd, { path });
    } catch (e) {
      console.error(`[${cmd}]`, e);
      alert(`${failMsg}\n\n${path}`);
    }
  }

  function onPaletteOpenFile(entry: PaletteEntry) {
    if (entry.kind !== "skill") return;
    void ipcWithNotice("openWithDefault", entry.path, t().editor.openFailed);
  }

  function onPaletteOpenFolder(entry: PaletteEntry) {
    if (entry.kind !== "skill") return;
    void ipcWithNotice("revealInFolder", entry.path, t().lightbox.actionFailed);
  }

  /** 把 ProseMirror 的选区换成插入节点 */
  function withView(fn: (view: import("@milkdown/kit/prose/view").EditorView) => void) {
    editor?.action((ctx) => fn(ctx.get(editorViewCtx)));
  }

  /*
   * ⭐⭐ **光标修复器** —— 治「有焦点样式、没光标、按键全吞」（2026-11-11 真机）。
   *
   * ## 病是什么
   *
   * `document.activeElement` 就是编辑器（`:focus` 样式亮着），但
   * `window.getSelection()` 的锚点不在编辑器里（光标画不出来）。
   * WebKit 在这个状态下把字符输入全丢掉 —— 找不到插入点。
   *
   * ## 为什么会进去（真机日志实测的链）
   *
   * ```text
   * 用户点侧栏 → 输入框 focusout、焦点掉到 body
   * 切 agent   → setMarkdown(replaceAll(md)) 在「无焦点」状态下整篇换掉文档
   *            → PM 不同步 DOM 选区；旧选区指向的文本节点已销毁 ⇒ 悬空
   * 用户点回来 → 元素拿到焦点，但**已经 active 的元素再 .focus() 是 no-op**
   *            → 不派发 focus 事件 ⇒ PM 的 selectionToDOM 也不跑 ⇒ 一直是「没光标」
   * ```
   *
   * ⚠️ **关键：光 `.focus()` 救不回来** —— 实测（快通道）把选区踢出编辑器后
   * 再调 `ce.focus()`，`anchorInEditor` 仍是 `false`（元素已经 active，调用是 no-op）。
   * ⇒ 必须**显式 dispatch 一个新的 selection**，让 PM 把 state 和 DOM 重新对齐。
   *
   * ## 调用时机（两处，缺一不可）
   *
   * 1. `setMarkdown()` 之后 —— 替换是这个状态的**制造者**，改完立刻处理
   * 2. 编辑器的 `focusin` —— 万一别处（搜索、点击）又制造了一次，那里兜住
   *
   * 判据在 `$lib/editor/selection.ts`（纯函数、单测覆盖）：
   * - `needsCaretRepair` —— 有焦点但光标画不出来
   * - `shouldClearSelection` —— 没焦点却还赖着选区
   */
  function repairCaretIfLost(why: string): void {
    if (!isRich) return;
    editor?.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      const dom = view.dom as HTMLElement;
      const sel = window.getSelection();
      const facts = {
        editorHasFocus: document.activeElement === dom,
        hasSelection: !!sel?.anchorNode,
        caretInEditor: !!(sel?.anchorNode && dom.contains(sel.anchorNode)),
      };

      /*
       * ⭐⭐ **分支一：没焦点，但选区还赖在编辑器里** ⇒ 清掉。
       *
       * 这是用户 2026-11-11 补报的现象：「光标焦点的情况下切 agent，
       * 输入框失焦了，但光标还在」。
       *
       * 根因：`replaceAll` 会重设 DOM 选区，把 range 塞回编辑器里，
       * **即使这个元素根本没有焦点**。结果 `:focus` 样式没了（看起来失焦），
       * 但 `window.getSelection()` 的 range 还在里面（光标画着）。
       *
       * 判据：「没焦点却占着选区」是**表里不一** —— 清掉。
       * 用户点回来时 `focusin` 会把光标重建出来（分支二），不丢。
       */
      if (shouldClearSelection(facts)) {
        sel?.removeAllRanges();
        return;
      }

      /* ⭐ **分支二：有焦点，但光标画不出来** ⇒ 重建选区 */
      if (!needsCaretRepair(facts)) return;
      const { state } = view;
      /*
       * 落到**文档末尾**而不是「记住原来位置」：这个修复只在
       * 「选区已经悬空」时跑，原来的位置本身就没意义了。
       * @see TextSelection.atEnd
       */
      view.dispatch(state.tr.setSelection(TextSelection.atEnd(state.doc)));
      /*
       * ⚠️ dispatch 之后还要再 `focus()` 一次 —— 这次不是 no-op：
       *    dispatch 会重建 DOM 节点，焦点可能在重建中掉了。
       */
      view.focus();
    });
  }

  /* ══════════════════════════════════════════════════════════
     统一 API（两个内核同一形状）
     ══════════════════════════════════════════════════════════ */
  const api: MarkdownInputApi = {
    getMarkdown: () => (isRich ? (editor ? editor.action(getMarkdown()) : "") : plainValue),

    clear: () => {
      if (isRich) {
        if (!editor) return;
        editor.action(replaceAll(""));
        setTimeout(() => withView((v) => v.focus()), 0);
      } else {
        plainValue = "";
        hasContent = false;
        onchange?.("");
        plainEl?.focus();
      }
    },

    setMarkdown: (md: string) => {
      if (isRich) {
        editor?.action(replaceAll(md));
        /*
         * ⭐ **替换完立刻修一次光标**。
         *
         * 整篇替换是「有焦点没光标」的**制造者**：视图没焦点时 PM 不同步
         * DOM 选区，而旧选区指向的文本节点已经随文档一起销毁。
         * ⇒ 不在这里修，就要等用户点回来也没用（那时候 `.focus()` 已是 no-op）。
         */
        repairCaretIfLost("setMarkdown");
      } else {
        plainValue = md;
        hasContent = md.trim().length > 0;
        onchange?.(md);
      }
    },

    focus: () => {
      if (isRich) withView((v) => v.focus());
      else plainEl?.focus();
    },

    /** 技能清单的只读出口 —— 见类型定义里那段为什么不让调用方自己拉 */
    getSkillEntries: () => skillEntries,

    // ⚠️ 下面三个在 plain 模式下是 no-op —— 纯文本装不下卡片。
    //    正常流程走不到（「＋」压根不渲染），这里只是不让它静默出错。
    insertAttachment: ({ name, href, size = "" }) => {
      if (!isRich || !editor) return;
      editor.action((ctx) => {
        const node = attachmentSchema.type(ctx).create({ name, href, size });
        const view = ctx.get(editorViewCtx);
        view.dispatch(view.state.tr.replaceSelectionWith(node).scrollIntoView());
        view.focus();
      });
    },

    insertImage: ({ src, alt = "" }) => {
      if (!isRich) return;
      withView((view) => {
        const node = view.state.schema.nodes.image.create({ src, alt, title: "" });
        view.dispatch(view.state.tr.replaceSelectionWith(node).scrollIntoView());
        view.focus();
      });
    },

    insertText: (text) => {
      if (!text) return;
      if (isRich) {
        withView((view) => {
          /*
           * ⚠️ **含换行的文本不能直接 `tr.insertText`**（#1598 顺手修）。
           *
           * ProseMirror 允许 text 节点里带 `\n`，编辑框里（white-space: pre-wrap）
           * 也看得见；但序列化成 md 是**软换行** ⇒ 气泡渲染时被吃掉
           * （render-bubble.ts 那张表：`你好` + 单换行 → 换行没了）。
           * 换行要活下来就得是 hardbreak 节点（md 里是 `\` + 换行）——
           * 跟 plain-text-only.ts 的 `literalToInline` 同一套拆法。
           */
          if (/[\r\n]/.test(text)) {
            const { schema } = view.state;
            const lines = text.replace(/\r\n?/g, "\n").split("\n");
            const nodes: ProseNode[] = [];
            lines.forEach((line, i) => {
              if (i > 0) nodes.push(schema.nodes.hardbreak.create());
              if (line) nodes.push(schema.text(line));
            });
            // 0,0 = inline 切片（不拆包）；replaceSelection 落在选区处（有选区则替换）
            view.dispatch(
              view.state.tr
                .replaceSelection(new Slice(Fragment.fromArray(nodes), 0, 0))
                .scrollIntoView()
            );
          } else {
            // `tr.insertText` 默认就落在选区处（有选区则替换），正是要的语义。
            view.dispatch(view.state.tr.insertText(text).scrollIntoView());
          }
          view.focus();
        });
        return;
      }
      // plain：同 `onPlainPaste` 的光标逻辑（插在选区处，光标落末尾）。
      const el = plainEl;
      if (!el) return;
      const start = el.selectionStart ?? plainValue.length;
      const end = el.selectionEnd ?? plainValue.length;
      plainValue = plainValue.slice(0, start) + text + plainValue.slice(end);
      const caret = start + text.length;
      queueMicrotask(() => {
        el.focus();
        el.setSelectionRange(caret, caret);
      });
      onPlainInput();
    },

    insertParagraph: () => {
      if (isRich) {
        withView((view) => {
          /*
           * `splitBlock`：把光标所在块从光标处**分裂成两块**。
           * 光标在段落末尾（引用刚插完就是这个位置）⇒ 得到「原段落 + 一个空段落」
           * 并把光标移过去 —— 正是「用户接着写评语」要的位置。
           *
           * ⚠️ 返回值 false = 没法分裂（比如在 image 节点里）。
           *    那时什么也不做 —— 比随便找个位置插段落安全，
           *    用户会发现光标没跳，再点一下就明白。
           */
          splitBlock(view.state, view.dispatch);
          view.focus();
        });
        return;
      }
      // plain：两个换行就是空行（`<textarea>` / `<input>` 的语义天然如此）
      api.insertText("\n\n");
    },

    pickAndInsert: async () => {
      if (!isRich) return;
      // ⚠️ 走 ipc 而不是 `<input type="file">`：浏览器只给 File 对象、**不给完整路径**。
      //    我们的设计是「插进去的就是那个真实文件的路径」，没路径这事就成立不了。
      let paths: string[] = [];
      try {
        paths = await ipc.call("pickFiles", { multiple: true });
      } catch {
        /*
         * ⚠️ IPC 炸了也必须把焦点还回来（跟 `pickFileForAt` 对齐）。
         * 不接的话这里是**未捕获的 rejection** —— 对话框已经关了、焦点留在按钮上，
         * 用户看到的只有「我点了、什么都没发生」。
         */
        withView((view) => view.focus());
        return;
      }
      for (const p of paths) {
        if (isImagePath(p)) api.insertImage({ src: p, alt: baseName(p) });
        else api.insertAttachment({ name: baseName(p), href: p });
      }
      /*
       * ⭐ 取消（空数组）时上面循环一次都不跑 ⇒ **没有任何一处会调焦点**，
       * 而浏览器点 `<button>` 时焦点已经跑到按钮上了（2026-11-25 实测：
       * 取消后 `activeElement` 就是 `button[aria-label="添加文件"]`）。
       *
       * 选中文件时这条是**冗余的**（`insertAttachment` / `insertImage` 内部各自
       * 调了 `view.focus()`），但取消那条路不是 —— 两条都得通，所以统一在这里收。
       */
      withView((view) => view.focus());
    },
  };

  /* ══════════════════════════════════════════════════════════
     语音输入（issue #1490）
     ══════════════════════════════════════════════════════════

  ⭐ **为什么做在这一层**：本组件就是聊天输入框的真身（`ChatPane` 渲染它，
  `App.svelte` 渲染 `ChatPane`）。issue #1490 的 A/B 两阶段把逻辑做在了
  `components/app2/PromptInput.svelte` —— 而 app2 整目录零 import、从未上线，
  表现是「长按空格没任何反应，改键也没用」。代码在、界面里没有。

  ## ⚠️ 为什么手势监听在 `.lg-md` 的**捕获阶段**

  rich 内核的 keydown 发生在 ProseMirror 的 contenteditable 里，不是本组件
  的模板节点上。捕获阶段从外到内，`.lg-md` 先于 contenteditable 拿到事件 ⇒
  能在 ProseMirror 动手之前 preventDefault。

  ⚠️ **必须在第一次 keydown 就拦**：等长按到点再拦已经晚了 —— 空格早就
  进了文档（多出一个空格，而用户什么都没说）。所以：按下先 `preventDefault`，
  短按松手时再用 `api.insertText(" ")` 把那个空格补回去。

  ⚠️ 判据仍全部在 `$lib/voice/voice-hold.ts`（纯状态机，有单测）：本组件
  只负责「执行 action」——拦事件 / 补空格 / 开麦 / 回填。
  */
  const VOICE_CMD = "input.voiceInput";
  const hotkeys = getHotkeyStore();
  const voiceMachine = new VoiceHoldMachine();
  const voiceRec = createRecorder();

  /** 录音态：蒙版显示、外圈随音量起伏 */
  let voiceRecording = $state(false);
  /** 平滑后的音量 0..1，驱动外圈 scale / opacity */
  let voiceLevel = $state(0);
  /** 松开后正在送 ASR（蒙版维持，核心换成转圈） */
  let voiceTranscribing = $state(false);

  /**
   * 长按计时器 —— 到 HOLD_MS 只发**一次** tick。
   *
   * ⚠️ 不用「每帧轮询状态机」：那样一个输入框就多一条永不停止的定时器，
   * 而长按与否只在按下后的那一个时间点上决定。
   */
  let holdTimer: ReturnType<typeof setTimeout> | null = null;

  /**
   * 这次手势按下的**主键**（`KeyboardEvent.code`）—— **只认它的 keyup 收尾**。
   *
   * ⚠️ 为什么必须记（2026-12-14 真机验收暴露）：`keyup` 原来不校验是哪个键，
   *    理由是「组合键松手顺序不保证」。代价是「按住说话」期间敲任何别的键、
   *    一松手就把录音收尾了（`x` 的 keyup 被当成空格松手 ⇒ 提前停麦，还回填个空）。
   *    记到 code 级别就两头都对了：松修饰键不算松手，松主键才算。
   */
  let voiceMainKey: string | null = null;

  function clearHoldTimer() {
    if (holdTimer !== null) {
      clearTimeout(holdTimer);
      holdTimer = null;
    }
  }

  /** 这次 keydown 是否命中当前绑定的语音键（平台中立匹配，复用 combo.ts） */
  function voiceKeyMatches(e: KeyboardEvent): boolean {
    const combo = parseCombo(hotkeys.bindings[VOICE_CMD]);
    if (!combo) return false; // 未绑定 ⇒ 功能静默关闭，不是 bug
    return matchesCombo(e, combo, hotkeys.platform);
  }

  function beginVoice() {
    voiceTranscribing = false;
    voiceRecording = true;
    voiceLevel = 0;
    void voiceRec.start((v) => (voiceLevel = v));
  }

  /**
   * 识别收尾：PCM → WAV → base64 → IPC → **插入**回填（光标处，保留已有内容）。
   *
   * ⚠️ 失败一律**不回填**（保留用户原输入）—— 静默回填假文本比不识别更坏。
   * ⚠️ 120s 在前端先挡一道，别让后端白收一次再拒（那是真花钱）。
   */
  async function finishVoice(pcm: Float32Array) {
    const secs = pcm.length / WAV_SAMPLE_RATE;
    if (secs > 120) {
      toast.error(t().chat.voiceErrorTooLong);
      return;
    }
    voiceTranscribing = true;
    try {
      const wav = encodeWav(pcm, WAV_SAMPLE_RATE);
      const res = (await ipc.call("transcribeAudio", {
        wavBase64: bytesToBase64(wav),
      })) as { text?: string; error?: string };
      if (res && typeof res.text === "string" && res.text.trim()) {
        // 插入在说话前的光标处（手势期间空格被吞，光标没动）——跟「引用」同一条路。
        // 用 insertText 不用 setMarkdown：后者 replaceAll 整篇覆盖，会把用户已经
        // 写好的内容冲掉（煊 2026-12-14 反馈）。有选区则替换、无选区则插入。
        api.insertText(res.text);
      } else {
        // ⚠️ 用户面只说一句「语音识别失败」—— dgc 的错误串里带原始 body 和
        //    给 agent 看的 hint（「别连续重试」之类），不是给用户看的。
        //    原始串进 console（installLogger 会落盘），排查去日志里看。
        console.error("[voice] 识别返回空/失败", res);
        toast.error(t().chat.voiceErrorGeneric);
      }
    } catch (err) {
      // IPC reject（没登录 / 网络等）—— 同上，用户面一句人话，原始串进日志
      console.error("[voice] 识别调用失败", err);
      toast.error(t().chat.voiceErrorGeneric);
    } finally {
      voiceTranscribing = false;
      api.focus();
    }
  }

  /** 停麦并（可选）送识别。`fill=false` = 失焦/取消，只停麦不填字 */
  function endVoice(fill: boolean) {
    clearHoldTimer();
    voiceMainKey = null;
    const pcm = voiceRec.stop();
    voiceRecording = false;
    voiceLevel = 0;
    if (!fill) return;
    if (pcm.length === 0) return; // 没授权 / 太短：不识别，保留原输入
    void finishVoice(pcm);
  }

  /** 失焦 / 卸载：无条件收尾，绝不把麦克风挂在后台 */
  function cancelVoice() {
    clearHoldTimer();
    voiceMainKey = null;
    const a = voiceMachine.handle({ type: "cancel" });
    if (a.type === "tap-space") api.insertText(" ");
    else if (a.type === "record-stop") endVoice(a.fill);
  }

  function onVoiceKeyDown(e: KeyboardEvent) {
    if (!voiceInput) return;

    /*
     * ⭐ 手势进行中（pending / recording）：**吞掉所有按键**，一个字符都不许上屏。
     *
     * 为什么必须单独一段（真机 bug，煊哥 2026-12-14 反馈「按住空格还能再输空格」）：
     *   OS 按住不放会自动重复派发 keydown（约 500ms 后每 30ms 一次，`e.repeat=true`）。
     *   状态机对它们返回 `none`（不重置计时，这是对的），但**「不接管」不等于「该放过去」**——
     *   放过去的结果就是「按住说话」的整段时间里，空格一个个打进文档。
     *   更一般地：识别结果反正要整段覆盖，中途敲进去的字符全是噪音。
     *
     * ⚠️ **不能用 `blur()` 收掉焦点来实现「取消输入」**：焦点一离开 `.lg-md`，
     *    `onVoiceFocusOut` 会判成「用户走了」直接 `cancelVoice()` 停麦；而且松手那记
     *    `keyup` 会派发到别的元素上，手势永远收不了尾（麦克风常开）。
     *    ⇒ 正解是「**留着焦点、吞掉输入**」。
     *
     * ⚠️ 组字中放行：那是输入法自己的领地，抢它会打出半个拼音。
     */
    if (voiceMachine.state !== "idle" && !isImeComposing(e)) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }

    const a = voiceMachine.handle({
      type: "keydown",
      at: performance.now(),
      matches: voiceKeyMatches(e),
      repeat: e.repeat,
      isComposing: e.isComposing,
      keyCode: e.keyCode,
      key: e.key,
    });
    if (a.type !== "prevent") return; // 非语音键 / 组字中 / idle 时的重复 ⇒ 完全不接管
    e.preventDefault();
    e.stopPropagation();
    voiceMainKey = e.code;
    clearHoldTimer();
    holdTimer = setTimeout(() => {
      holdTimer = null;
      const tick = voiceMachine.handle({ type: "tick", at: performance.now() });
      if (tick.type === "record-start") beginVoice();
    }, HOLD_MS);
  }

  function onVoiceKeyUp(e: KeyboardEvent) {
    if (!voiceInput) return;
    /*
     * ⚠️ 只认「按住那个键」的 keyup 收尾（`voiceMainKey`）。
     *
     * 之前这里一个都不校验，注释理由是「组合键松手顺序不保证」—— 先松 Mod 的话
     * 主键 keyup 就匹配不上。但完全不校验会付两个代价：
     *   ① 按住说话期间敲别的键，一松手就把录音提前收尾了；
     *   ② 修饰键先松也照样收尾（其实不是用户想停）。
     * 记到 `code` 级别就两头都稳：松 Ctrl 不算松手，松 K 才算。
     * 状态机自己仍会忽略 idle 时的 keyup。
     */
    if (voiceMachine.state !== "idle" && voiceMainKey !== null && e.code !== voiceMainKey) return;
    const a = voiceMachine.handle({ type: "keyup", at: performance.now() });
    if (a.type === "none") return;
    e.preventDefault();
    if (a.type === "tap-space") {
      clearHoldTimer();
      api.insertText(" ");
      return;
    }
    if (a.type === "record-stop") endVoice(a.fill);
  }

  /** 焦点真正离开本组件才收尾；在组件内部移动（点工具栏按钮）不算 */
  function onVoiceFocusOut(e: FocusEvent) {
    if (!voiceInput) return;
    const next = e.relatedTarget as Node | null;
    if (next && rootEl?.contains(next)) return;
    cancelVoice();
  }

  /*
   * 执行体注册 —— wiring 门禁（`wiring.test.ts` 静态扫 + `verifyHotkeyWiring`
   * 运行时问 `hasHandler`）要求：带 defaultCombo 的命令必须有 registerHandler。
   *
   * ⚠️ 这个 handler **不是**长按手势的触发路径（全局派发器对 hold 命令直接跳过，
   *    键面事件归本组件的捕获监听）。它的语义是「命令面板/外部入口触发语音」：
   *    把焦点给输入框，用户接着长按即可。
   */
  $effect(() => {
    if (!voiceInput) return;
    const unwire = hotkeys.registerHandler(VOICE_CMD, () => api.focus());
    return () => unwire();
  });

  onDestroy(() => {
    clearHoldTimer();
    voiceRec.stop(); // 组件销毁时绝不漏一个开着的麦克风
  });

  function submit() {
    const v = api.getMarkdown().trim();
    if (v) onsubmit(v);
  }

  /**
   * ⭐ 图片加载失败 ⇒ **显式失效**（清掉 src，退化成占位），不留浏览器默认的破图。
   *
   * 为什么必须有这条：
   * 附件是**引用**而不是副本（不落盘、不复制），所以**文件被删/移走/换机器就会断** ——
   * 这是设计要的（copy 制造的是静默失效：副本还在，agent 拿着旧副本当根据还以为有据）。
   * 但「断」必须**看得见**：破图 + alt 文字既难看又含义模糊
   * （用户分不清「没加载完」「路径坏了」还是「本来就没图」）。
   *
   * ⚠️ `error` 事件**不冒泡** ⇒ 必须用捕获阶段监听。
   */
  /**
   * 记录「哪些图片加载失败了」（按 src 认）。
   *
   * ⚠️ **不能直接 `img.replaceWith(...)`**（2026-10-22 想清楚才动的手）：
   * ProseMirror 用 MutationObserver 盯着自己的 DOM，发现 DOM 跟文档状态不一致
   * 就会把 DOM 恢复回去 ⇒ 我们的占位**会被冲掉**。
   *
   * ⇒ 正解是**走 ProseMirror 自己的机制**：记下失败的 src，
   *   用 **Decoration** 让 PM 自己渲染「隐藏 img + 显示占位」（见 makeBrokenImage）。
   */
  const brokenSrcs = new Set<string>();

  function onImgError(e: Event) {
    const el = e.target as HTMLElement | null;
    if (!el || el.tagName !== "IMG") return;
    const img = el as HTMLImageElement;
    /**
     * ⚠️ **优先读 `data-raw-src`**（2026-11-10）：
     *
     * 图片节点现在走 `imageView`，它的 `src` 是**显示值**（`asset://localhost/...`），
     * 而 `makeBrokenImage` 比的是 `node.attrs.src`（**裸路径**）。
     * 两边不对齐的话 → 图真的失效时占位**永远不会出现**（静默失灵）。
     *
     * 退化链：非 NodeView 的 img（比如气泡里）没有 data-raw-src，走 src 就行。
     */
    const src =
      img.getAttribute("data-raw-src") || img.getAttribute("src") || img.getAttribute("alt") || "";
    if (!src || brokenSrcs.has(src)) return;
    brokenSrcs.add(src);
    // 触发一次重算 decorations（内容没变，只是让 PM 重画）
    withView((v) => v.dispatch(v.state.tr));
  }

  /* 失效图片的渲染插件在 `$lib/editor/plugins.ts` 的 `makeBrokenImage` ——
     ⚠️ 不能在这个文件里建：Svelte 禁止 import `$` 开头的名字（`$prose`），
        所以凡是用 `$prose` / `$view` 的插件工厂都得住在普通 .ts 里。 */

  /* ══════════════════════════════════════════════════════════
     生命周期：只有 rich 内核需要建编辑器
     ══════════════════════════════════════════════════════════ */
  onMount(() => {
    // 初始内容（plain 侧已在 init 时赋值）
    hasContent = initialValue.trim().length > 0;

    if (!isRich) {
      onapi?.(api);
      return;
    }

    // bind:this 在 onMount 时必定已赋值；这个判断只是给 TS 消歧义
    const el = mountEl;
    if (!el) return;

    let destroyed = false;
    el.addEventListener("error", onImgError, true);

    /*
     * ⭐ **focusin 守卫** —— 治「有焦点样式、没光标」的第二道网。
     *
     * `setMarkdown` 里已经修了一次，但那个状态可以被别处制造
     * （编辑器重建、程序化换内容、浏览器的焦点恢复……）。
     * 这里守的是**用户真正点进输入框那一刻**：等他拿到焦点之后，
     * 如果选区还是悬空的，就就地修。
     *
     * ⚠️ 为什么用 `queueMicrotask` 而不是直接调：
     *    `focusin` 派发时 PM 自己的 focus handler 可能还没跑完（它在同一个事件上
     *    挂了自己的监听）。等一个微任务，让渡给 PM 先处理 —— 它自己修好了就不动。
     *
     * ⚠️ 为什么不会死循环：`repairCaretIfLost` 修完就不满足判据了
     *    （重建后选区就在编辑器里），而且 `focus()` 不重复派发 `focusin`。
     */
    const onFocusIn = () => {
      queueMicrotask(() => {
        if (!destroyed) repairCaretIfLost("focusin");
      });
    };
    el.addEventListener("focusin", onFocusIn);

    /*
     * ⭐⭐ **blur 守卫** —— 治「点任何按钮后，输入框失焦了但光标还赖着」（#396）。
     *
     * ## 为什么必须单独挂一个 `blur`
     *
     * `repairCaretIfLost` 原来只在两处跑：`setMarkdown` 后、编辑器 `focusin`。
     * 而**点按钮**这两个都不触发 ⇒ 修复器完全不跑，选区就赖在那儿。
     *
     * 实测（快通道，Chromium）——点「更多」/「[|] 收起工作台」之后：
     *
     * ```text
     * active=BUTTON.menu-item   ':focus'=false   selType=Caret   anchorInEditor=true
     *                                            ↑ 焦点走了，光标还在
     * ```
     *
     * ⚠️ 危害不是「不好看」——实测在「焦点在按钮」时按一个 `X`：
     *
     * ```text
     * before: md="再来一次"    active=BUTTON.ch-btn
     * after:  md="再来一次X"   active=DIV.ProseMirror   ← 字漏进去了，焦点还被拉回
     * ```
     *
     * ## ⚠️ 为什么不能靠 `dispatch(tr.setSelection(...))`
     *
     * ProseMirror 的 `selectionToDOM()` 开头会判断 `editorOwnsSelection()`，
     * **无焦点时直接中止**（见 prosemirror#1249）。⇒ 想清选区只能**直接动 DOM**：
     * `window.getSelection().removeAllRanges()`
     *
     * ## `blur` vs `focusout`
     *
     * 用 `blur`：PM 自己的 `handlers.blur` 也挂在这个事件上（官方 commit 39a7617
     * 里它会在改 class 前后 stop/start domObserver）。两者互不干扰 ——
     * 我们只读 `document.activeElement` 和 `getSelection()`，不改 PM 状态。
     *
     * ⚠️ 事件顺序：`mousedown` → `blur`（焦点走）→ `mouseup` → `click`。
     *    所以在 blur 里清，清发生得比按钮的 click 早 —— 正好。
     */
    const onBlur = () => {
      /*
       * ⚠️ **不在这里调 `repairCaretIfLost`** —— 它内部要 `editor?.action(...)`，
       *   而 blur 那一刻 editor 可能还没建好（初次挂载）或正在销毁。
       *   直接读 DOM 就好，不需要 PM 上下文。
       */
      const sel = window.getSelection();
      if (!sel?.anchorNode) return;
      if (!el.contains(sel.anchorNode)) return;
      sel.removeAllRanges();
    };
    el.addEventListener("blur", onBlur, true);

    void (async () => {
      const created = await Editor.make()
        .config((ctx) => {
          ctx.set(rootCtx, el);
          ctx.set(defaultValueCtx, initialValue);
          ctx.get(listenerCtx).markdownUpdated((_, md) => {
            hasContent = md.trim().length > 0;
            onchange?.(md);
          });
        })
        .use(cardOnlySchema)
        // ⚠️ remarkPlainTextOnly 必须在 remarkAttachment **之前** ——
        //    先拍平 md 语法，再让 attachment 认领图片语法。
        //    反过来的话，拍平会把已经改成 attachment 的节点也当普通节点处理掉。
        .use(remarkPlainTextOnly)
        // ⚠️ remarkAttachment 必须在 attachmentSchema 之前 —— 它负责把 AST 里的
        //    非图片 image 改写成 attachment（见 attachment.ts 的 P1 注释）
        .use(remarkAttachment)
        .use(attachmentSchema)
        .use(attachmentView)
        // ⚠️ 图片节点必须走自己的 NodeView（2026-11-10 真机踩到）：
        //    内置 image 节点的 toDOM 直接吐 `<img src="裸路径">` ⇒
        //    webview 当 http 相对路径去请求 ⇒ vite 403（项目外文件）⇒ 图不显示。
        //    气泡那边早就过 assetUrl 了，所以“气泡能看、输入框不能看”。
        .use(imageView)
        .use(makePlaceholder(() => latest.onPlaceholder()))
        // 图片失效占位（Decoration，DOM 归 PM 管，不会被 MutationObserver 冲掉）
        .use(
          makeBrokenImage(brokenSrcs, () => ({
            label: t().editor.imgBroken,
            title: t().editor.imgFailed,
          }))
        )
        .use(
          makeSmartPaste({
            insertImage: (o) => api.insertImage(o),
            insertAttachment: (o) => api.insertAttachment(o),
            // 第四级兑底：粘贴已被接管但剪贴板里只剩纯文本
            insertText: (t) => api.insertText(t),
          })
        )
        /*
         * ⚠️⚠️ **补全面板必须在 `makeEnterBehavior` 之前 use**。
         *
         * Milkdown 的 `handleKeyDown` 按 use 顺序跑，**第一个返回 true 的赢**。
         * 面板开着时回车该是「选中候选」，不是「发送消息」——
         * 反过来（Enter 先跑）的话，用户按回车会把 `/pdf` 当消息发出去，
         * 而面板还开着。
         *
         * Esc 同理：面板开着时归面板，面板关着时照旧冒泡给抽屉。
         */
        .use(
          makeTriggerPalette({
            onState: (snap) => {
              if (!paletteOn) return;
              const wasOpen = paletteSnap.palette.open;
              paletteSnap = snap;

              /*
               * ⭐ **只在「关 → 开」的边沿重拉技能清单。**
               *
               * 为什么不写在 `$effect` 里：`paletteSnap` 每敲一个字就被
               * **整体替换**一次（上面这个回调），effect 会跟着每键跑一次 ——
               * 那就是「打一个字一次 IPC」。这里拿的是 open 的**边沿**，
               * 打字期间 `wasOpen === true`，不会进来。
               */
              if (wasOpen || !snap.palette.open) return;

              void refreshSkills();
            },
            onKey: (key) => {
              if (!paletteOn) return false;
              return paletteComp?.handleKey(key) ?? false;
            },
            /*
             * 只接 `/`：`>` 的命令表是阶段 4（现在就接会让用户打 `>cd` 弹空面板）。
             */
            enabledModes: ["skill"],
            isEnabled: () => !disabled,
          })
        )
        // ⚠️ Enter 必须在**创建链**里注册（P5：事后 editor.use() 能拦住键但回调不跑）
        .use(
          makeEnterBehavior(
            () => api.getMarkdown(),
            (md) => latest.onSubmit(md),
            // ⚠️ 传 getter 不传值 —— 用户随时能在设置里改档位
            //    （传值会让 Plugin 烤死挂载那一刻的档位，实测踩过）
            () => submitMode,
            () => latest.onEscape?.()
          )
        )
        /**
         * ⭐⭐ **Shift+Enter 换行**（2026-11-05 实测修）
         *
         * ## 病：Shift+Enter 完全没反应
         *
         * 实测（CDP 真键盘事件）：
         *
         * ```text
         * 打完「第一行」   <p>第一行</p>
         * Shift+Enter     <p>第一行</p>   ← DOM 一点没变，brCount 0
         * 接着打「第二行」 <p>第一行第二行</p>  ← 直接接上，没换行
         * ```
         *
         * ## 根因：schema 装了，**键位没装**
         *
         * 本文件为了「md 语法一概不转」，只从 commonmark preset 挑了
         * schema 那几个 `$node`（见 `cardOnlySchema` 的注释：**一个都不装，
         * 只装自己需要的最小集**）。
         *
         * 但 `hardbreak` 有**两半**：
         * - `hardbreakSchema` —— 节点类型（我们装了 ✅）
         * - `hardbreakKeymap` —— **Shift-Enter → 插一个 hardbreak**（我们漏了 ❌）
         *
         * 而 `makeEnterBehavior` 里那句 `if (e.shiftKey) return false; // Shift+Enter 换行`
         * 是个**放行**：它假设「后面有人接」。没人接 ⇒ 事件石沉大海。
         *
         * ⚠️ 别指望 `baseKeymap`：`prosemirror-commands` 的 baseKeymap 里
         * **只有 `Shift-Backspace`，没有 `Shift-Enter`**（已 grep 确认）。
         * Milkdown core 默认装的那个 keymap 也只是 baseKeymap + 覆盖 Backspace。
         * ⇒ 这条键位**只能来自 commonmark preset**，必须显式 use。
         *
         * ⚠️ `insertHardbreakCommand` 必须在 `hardbreakKeymap` **之前** ——
         * 前者把命令注册进 `commandsCtx`，后者才 `commands.call(...)` 得到它。
         *
         * （`commands` / `commandsCtx` 是 Milkdown core 的 internalPlugins，默认就有，
         *   不需要额外 use。）
         */
        .use(insertHardbreakCommand)
        .use(hardbreakKeymap)
        .use(history)
        .use(clipboard)
        .use(cursor)
        .use(trailing)
        .use(listener)
        .create();

      if (destroyed) {
        void created.destroy();
        return;
      }
      editor = created;
      onapi?.(api);
      // ⚠️ **仅 DEV**：把 api 挂到 window，供 CDP 做端到端验证（round-trip 检查）。
      //    生产构建里 `import.meta.env.DEV` 是常量 false，这段会被摇掉。
      if (import.meta.env.DEV && variant === "chat") {
        (window as unknown as Record<string, unknown>).__MD_API__ = api;
      }
    })();

    return () => {
      destroyed = true;
      /*
       * ⚠️ **这一行必须留在 `editor?.destroy()` 之前**（issue #809）。
       *
       * 父组件那时已经来不及了（子先父后），唯一能拿到内容的时刻就是这里。
       * 把它挤到 destroy 后面 ⇒ `api.getMarkdown()` 返 `""` ⇒ 全程不报错，
       * 只是草稿又默默地丢 —— 跟修之前一模一样，只是多了个口子。
       */
      onlastcontent?.(api.getMarkdown());
      el.removeEventListener("error", onImgError, true);
      el.removeEventListener("focusin", onFocusIn);
      el.removeEventListener("blur", onBlur, true);
      void editor?.destroy();
      editor = null;
    };
  });

  /** `disabled` 要真的锁住编辑 —— rich 侧改 view 的 editable；plain 侧走原生属性 */
  $effect(() => {
    latest.disabled = disabled;
    if (!isRich || !editor) return;
    const d = disabled;
    withView((v) => v.setProps({ editable: () => !d }));
  });
</script>

<!--
  ⚠️ 用 `<div>` 而不是 `<form>`：Enter 的语义由本组件决定，
     塞进 form 会多出一层浏览器默认提交行为。
-->
<div
  class="lg-md"
  data-mode={mode}
  data-variant={variant}
  data-layout={layout}
  data-disabled={disabled}
  data-resizable={resizable}
  data-manual={manualHeight !== null}
  data-dock={dock}
  data-drop-active={dropActive}
  data-focus-ring={focusRing}
  bind:this={rootEl}
  data-testid="markdown-input"
  /*
   * 语音手势（issue #1490）—— **捕获阶段**。
   * rich 内核的 keydown 发生在 ProseMirror 的 contenteditable 里，
   * 捕获阶段由外到内，这里先于 contenteditable 拿到事件，才能拦住空格的默认上屏。
   */
  onkeydowncapture={onVoiceKeyDown}
  onkeyupcapture={onVoiceKeyUp}
  onfocusout={onVoiceFocusOut}
>
  {#if resizable}
    <!--
      ⭐ 拖拽手柄 —— 放在**上边缘**（往上拖 = 变高，符合直觉：输入框在底部）。
      ⚠️ 不用 CSS `resize: vertical`：那是 `<textarea>` 专属，Milkdown 的
         contenteditable 不支持；而且右下角那个三角样式不可控。
      双击 / Enter / 空格 ⇒ 回到 auto（跟内容长）。
    -->
    <!--
      ⚠️ `svelte-ignore` 的理由：Svelte 的 a11y 检查把 `<div role="separator">`
      当成**静态分隔线**，据此禁止 tabindex / 事件监听。
      但我们要的正是 ARIA 里的 **window splitter**（可聚焦、可用方向键调整的
      分隔条）—— 规范允许 `separator` 带 tabindex + aria-valuenow，
      而且这是它**唯一**的键盘可达方式（没有别的可聚焦点）。
      ⇒ 抑制这两条检查，不是无视无障碍，恰恰是为了无障碍。
    -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="lg-md-handle"
      class:dragging
      role="separator"
      aria-orientation="horizontal"
      aria-label={t().editor.resize}
      aria-valuemin={MIN_DRAG_HEIGHT}
      aria-valuemax={maxDragHeight}
      aria-valuenow={manualHeight ?? undefined}
      tabindex="0"
      title={t().editor.resizeHint}
      onpointerdown={onHandleDown}
      ondblclick={resetHeight}
      onkeydown={onHandleKey}
    ></div>
  {/if}

  {#if isRich}
    <div
      class="lg-md-content"
      bind:this={mountEl}
      bind:this={contentEl}
      style:height={manualHeight !== null ? `${manualHeight}px` : null}
    ></div>
  {:else if singleLine}
    <!--
      ⚠️ 单行用 `<input>` 而不是 `<textarea>`：
      它天生不接受换行、不显示滚动条 —— 是浏览器自带的语义，不用自己造。
    -->
    <input
      class="lg-plain lg-md-content"
      bind:this={plainEl}
      bind:value={plainValue}
      oninput={onPlainInput}
      onkeydown={onPlainKeydown}
      onpaste={onPlainPaste}
      {placeholder}
      {disabled}
      aria-label={placeholder}
    />
  {:else}
    <textarea
      class="lg-plain lg-md-content"
      bind:this={plainEl}
      bind:this={contentEl}
      style:height={manualHeight !== null ? `${manualHeight}px` : null}
      bind:value={plainValue}
      oninput={onPlainInput}
      onkeydown={onPlainKeydown}
      onpaste={onPlainPaste}
      {placeholder}
      {disabled}
      aria-label={placeholder}
      rows="1"
    ></textarea>
  {/if}

  <div class="lg-md-tools" class:wrap-tools={toolbarWrap}>
    {#if toolbar}
      {@render toolbar({ submit, pickFiles: () => void api.pickAndInsert(), hasContent })}
    {:else}
      {#if canAttach}
        <InputGroup.Button
          variant="outline"
          size="icon-xs"
          class="rounded-full"
          aria-label={t().editor.attach}
          title={t().editor.attach}
          {disabled}
          onclick={() => void api.pickAndInsert()}
        >
          <Plus />
        </InputGroup.Button>
      {/if}
      <span class="lg-sp"></span>
      <!--
        ⚠️ **必须 `variant="default"`**（实心主色）—— shadcn 的默认变体是 `ghost`
            （透明底），暗色下几乎看不见（聊天那边 #619 踩过，注释里写着）。
      -->
      <InputGroup.Button
        variant="default"
        size="icon-xs"
        class="rounded-full"
        aria-label={t().editor.submit}
        title={t().editor.submit}
        disabled={disabled || !hasContent}
        onclick={submit}
      >
        <ArrowUp />
      </InputGroup.Button>
    {/if}
  </div>

  <!--
    语音录音蒙版（issue #1490）—— 只盖**输入框本体**，零文字，
    居中一个麦克风 + 随真麦克风 RMS 起伏的外圈（定稿）。
    识别中维持蒙版、核心换成转圈（定稿的零文字约束不变）。

    ⚠️ 蒙版不占焦点、不接事件：它期间用户还在长按那个键，
       焦点必须留在编辑器里，否则 voice 手势的 keyup 收不到。
  -->
  {#if voiceInput && (voiceRecording || voiceTranscribing)}
    <div class="lg-md-voice-veil" aria-hidden="true" data-testid="voice-recording-veil">
      <div class="lg-voice-orb">
        <span
          class="lg-voice-ring"
          style:transform={`scale(${(1 + (voiceTranscribing ? 0 : voiceLevel) * 0.55).toFixed(3)})`}
          style:opacity={(voiceTranscribing ? 0.7 : 0.35 + voiceLevel * 0.6).toFixed(3)}
        ></span>
        <span class="lg-voice-core">
          <!--
            ⚠️ 图标包一层 span 再给尺寸：直接 `<Mic class="..." />` 时，
            Svelte 的 scoped CSS 分析看不到组件内部那个 svg，会报
            `Unused CSS selector`（不影响运行，但那是真警告，不该留着）。
          -->
          <span class="lg-voice-glyph" class:spinning={voiceTranscribing}>
            {#if voiceTranscribing}
              <LoaderCircle />
            {:else}
              <Mic />
            {/if}
          </span>
        </span>
      </div>
    </div>
  {/if}

  <!--
    `/` 补全面板（#4 阶段 3）。

    ⚠️ 它在 `.lg-md` **内部**，因为浮层要贴着输入框上沿（`.lg-md` 是 relative）。
    ⚠️ 面板**不监听键盘** —— 键走插件 → 本组件 → 组件的 `handleKey`（见 TriggerPalette 头注释）。
  -->
  {#if paletteOn}
    <TriggerPalette
      bind:this={paletteComp}
      open={paletteView.open}
      mode={paletteView.mode}
      query={paletteView.query}
      entries={skillEntries}
      onpick={onPalettePick}
      onpin={onPalettePin}
      isPinned={(e) => e.kind === "skill" && pinnedSkills.isPinned(e.name)}
      onopenfile={onPaletteOpenFile}
      onopenfolder={onPaletteOpenFolder}
    />
  {/if}
</div>

<style>
  /* ══════════════════════════════════════════════════════════
     语音输入（issue #1490）
     ══════════════════════════════════════════════════════════

  判据（跟设计稿定稿一致）：**零提示文字** —— 用户已经按下去了，
  再教他一遍是噪声。一个麦克风 + 随真音量起伏的外圈就够。

  ⚠️ `pointer-events: none`：蒙版是**画**，不是**按钮**。它期间用户仍在长按
     那个键，焦点和事件都不能被它抢走。
  */
  .lg-md-voice-veil {
    position: absolute;
    inset: 0;
    z-index: 4;
    display: grid;
    place-items: center;
    border-radius: var(--r-item);
    background: color-mix(in srgb, var(--pane-2) 72%, transparent);
    backdrop-filter: blur(2px);
    pointer-events: none;
  }

  /* 外圈 + 核心同格叠放（都居中，尺寸各自决定） */
  .lg-voice-orb {
    position: relative;
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
  }

  .lg-voice-ring {
    position: absolute;
    inset: 0;
    border-radius: 999px;
    border: 2px solid var(--primary);
    will-change: transform, opacity;
  }

  .lg-voice-core {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 999px;
    background: var(--primary);
    color: var(--primary-foreground);
  }

  .lg-voice-glyph {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
  }

  /* 图标本体是子组件的 svg，scoped 选不到，必须 :global（跟本文件 `.ProseMirror` 那几条同源） */
  .lg-voice-glyph :global(svg) {
    width: 100%;
    height: 100%;
  }

  /* 转圈动画只给识别中那个图标 —— 外圈的 scale 走 inline style，两者互不抢属性 */
  .lg-voice-glyph.spinning {
    animation: lg-voice-rotate 0.9s linear infinite;
  }

  @keyframes lg-voice-rotate {
    to {
      transform: rotate(360deg);
    }
  }

  /* ═══════════════════════════════════════════════════════════
     外壳骨架：内容区 + 工具栏
     高度一律用 min-height，**不用固定 height** ——
     附件是内容的一部分，内容变了高度就该跟着变。
     （实测踩过：todo 框锁死 38px 时塞进 40px 的卡片会被裁掉，
       scrollH 64 > clientH 38。见设计稿 §4。）
     ═══════════════════════════════════════════════════════════ */
  /* ⚠️ `width: 100%` —— 让它在任何容器里都撑满（父容器管 padding，组件管内容） */
  .lg-md {
    display: flex;
    width: 100%;
    min-width: 0;
    min-height: 0;
    /*
     * ⚠️ 补全面板（`TriggerPalette`）是 `absolute`，贴的是**本容器**的上沿。
     * 不给 relative 的话它会一路找到视口 —— 表现是浮层出现在屏幕中间。
     */
    position: relative;
  }


  /*
   * 文件正悬在本输入框上方 —— 用**轮廓**而不是改 border：
   * outline 不占布局（不会把内容挤一下造成抖动），而且可以跟已有 border 叠。
   * ⚠️ 叠一圈内阴影（inset）把“整个框”包住，比只描上边清楚。
   */
  .lg-md[data-drop-active="true"] {
    outline: 2px dashed var(--brand-line);
    outline-offset: -2px;
    background: var(--brand-soft);
    border-radius: 6px;
    box-shadow: inset 0 0 0 2px var(--brand-soft);
  }

  /*
   * ⭐ 键盘焦点环（#1160 B2）—— 输入区里两个可编辑元素（`.lg-plain` / `.lg-md :global(.ProseMirror)`）
   *    都是 `outline: none`（见下面两处注释），环**统一画在整个输入区这一层**。
   *
   * ## 画在哪一层：`focusRing` prop（2026-11-28 修）
   * 环**只有一处定义**是好的（三处共用），但「这一层」不总等于「用户看见的那条框」——
   * `.lg-md` 自己没有边框、没有背景，它只是内层布局容器：
   *   · 待办新建 / 笔记抽屉 —— `.lg-md` 就是可见边界（外面只有一条 `border-top`）⇒ `self`（默认）
   *   · 聊天 —— 宿主的 `InputGroup.Root` 又套了一层圆角框（14px 圆角 + `px-3 py-2` 内边距）
   *     ⇒ 环必须画在**那一层**（`focusRing="host"`，规则在 ChatPane），否则就是
   *     「框里套框」：实测环 452×78 @8px 缩在壳 478×96 @14px 里，横内缩 13px、纵 9px，
   *     四角半径还对不上（煊 2026-11-28：「输入框 focus 有个不匹配大小的 outline」）。
   *
   * ⇒ 判据：**环必须跟用户看见的那条框同一条边。谁是可见边界，谁画环。**
   *   为什么只能显式选、不能自动判：CSS 选不了祖先（见 `focusRing` prop 那段）。
   *
   * ## 为什么是 `:has(.lg-md-content:focus-within)` 而不是 `:focus-within`
   * 输入区里除了编辑区，还有一排工具栏按钮和一个拖拽手柄（模板末尾那个
   * `.lg-md-handle` 的 `<div>`）。
   * `:focus-within` 会让**它们**被聚焦时也点亮整圈环 —— 2026-11-28 实测：
   * 焦点落到附件按钮时 `.lg-md` 也是 `2px solid var(--primary)`，而那个按钮
   * 自带一圈 shadcn 的灰色 `ring` ⇒ 同一时刻两圈不同颜色的环。
   * 环要表达的是「你现在在哪儿打字」，所以只认编辑区（`.lg-md-content` —— plain 档
   * 它自己就是 `<input>`，rich 档它是包着 `.ProseMirror` 的那个 div）。
   * 拖拽手柄有自己的指示线（`.lg-md-handle::before` 那几条规则，不止一条）。
   *
   * ⚠️ **怎么写 `:has()` 的参数才不会被 Svelte 悄悄改掉** —— 两个**不同**的机制，
   *   别混成一句（两者都让源码看着正常、行为不对）：
   *
   *   **A · 整支被剪掉（产物里直接消失）** —— Svelte 5.57.2 的 `css-prune.js` 里那句原话
   *   "we're treating `.x:has(.y)` as `.x .y`"：每一支都被当**后代选择器**，从宿主元素
   *   沿**模板静态树**往下走，走不通就整支剪。静态树里走不通的三种长相：
   *     · 锚点在模板里**没有静态后代** —— rich 档 `.lg-md-content` 是空 div
   *       （模板里那个 `<div class="lg-md-content" bind:this={mountEl}>`，
   *       ProseMirror 由 Milkdown 运行时注入）⇒ `.lg-md-content :focus`、
   *       `.lg-md-content > div:focus` 都被剪；
   *     · 锚点**要求自己是自己的后代** —— `.lg-md :focus` 要求 `.lg-md` 底下还有
   *       一个 `.lg-md` ⇒ 必剪。**这条跟 `:global()` 无关**，我一开始归因错了；
   *     · `>` 要求的是**静态子元素**，不是「文件里出现过这个标签」——
   *       `.lg-md-content > input:focus` 被剪，因为单行档那个 `<input>` 自己带
   *       `.lg-md-content`，是**兄弟**不是子元素。
   *   **B · 保留但主体被粘 `:where(.s-xxx)`** —— 纯伪类不剪（裸 `:focus` →
   *   `:where(.s-xxx):focus`）。⚠️ 粘完的射程不是「变窄」，是**换了对象**：
   *   它匹配**本组件里任何带 scope 类的可聚焦元素**，不再指向「编辑区」。
   *   产物级核对（Svelte 5.57.2，编译真实组件，剥注释后看规则）：`.lg-md-handle`
   *   的 class 是 `lg-md-handle` 拼上本组件的 scope 哈希（形如 `svelte-xxxxxxx`），
   *   且带 `tabindex="0"`（不写具体哈希：改一行 CSS 它就变，与行号同类的漂移源）；默认工具栏那两个
   *   `<button class="lg-round">` 也带 scope 类（且没有任何调用点传 `toolbar`
   *   snippet ⇒ 所有实例都走这个默认分支）⇒ 写 `:has(…, :focus)` 就变成
   *   「聚焦手柄 / 点发送 ⇒ 整个输入区亮环」，正是本 PR 要避开的那一圈。
   *   至于「中不了 `.ProseMirror`」（运行时注入、没有 scope 类）—— 那是次要的：
   *   **主要问题是误亮，不是不亮**。
   *
   *   ⇒ **可执行的三条**：
   *     1. 每一支都要有**模板里真实存在的锚点**；末端可以落在 `:global()` 上
   *        （`css-prune.js` 里「碰到 `:global` 之后算潜在匹配」那段）——
   *        `.lg-md-content :global(.ProseMirror):focus` **编译、运行都成立**；
   *     2. 别把带 scope 的元素写成**第一跳**（`.lg-md :focus`、`.lg-md[x] :focus`）；
   *     3. 主体别是裸 compound（`:focus`）：要么带模板类（`:focus-within` /
   *        `.lg-md-tools button`），要么带 `:global()`。裸 `:focus` **不剪**，
   *        但粘出来的 `:where(.s-x):focus` 会误亮 —— 理由见上面 B。
   *
   *   ⚠️ **判据：这条 CSS 生效了没，要看编译产物，不是看源码**（Svelte 5.57.2 实测，
   *   编译真实组件、产物**先剥注释**再数分支 —— 不剥会匹配到源码注释里的同名串）。
   *   单选择器就没这些问题，而 `:has(.lg-md-content:focus-within)` 一支同时覆盖两个档位。
   *
   * ## 为什么用 `:focus` 而不是 `:focus-visible`
   * 按钮的「只在键盘聚焦时亮」是对的（鼠标点按钮不该亮）；但**文本输入 / 可编辑区不一样** ——
   * 鼠标点进去也得知道「我现在在哪儿打字」，而那恰好是浏览器默认 outline 唯一还在起作用的地方，
   * 现在被 `outline: none` 收掉了 ⇒ 环要补回来。
   *
   * ## ⚠️ 三个坑
   * · `data-drop-active` 时**不覆盖**那圈虚线 —— 拖文件进来是另一个状态，优先级更高。
   * · `outline-offset` 取**负值**：正 offset 的环画在盒子外面，会被祖先的 `overflow` 裁掉
   *   （#604 / #605 / #806 三次都是这个形状：#1160 §四 的原话是「offset 越大裁剪面越大」）。
   * · 颜色 / 宽度跟全项目其他焦点环一致（2px `--primary`，见 `TodoPanel` 的 `.row:focus-visible`）。
   */
  .lg-md[data-focus-ring="self"]:has(.lg-md-content:focus-within):not([data-drop-active="true"]) {
    outline: 2px solid var(--primary);
    outline-offset: -2px;
    border-radius: var(--r-sm);
  }

  .lg-md[data-layout="stack"] {
    flex-direction: column;
  }

  .lg-md[data-layout="inline"] {
    flex-direction: row;
    align-items: flex-end;
    gap: 10px;
  }

  .lg-md-content {
    min-width: 0;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain; /* 滚到底不带动外层 */
  }

  /* ═══════════════════════════════════════════════════════════
     ⭐⭐ 让 ProseMirror **撑满** content（issue 197，2026-11-05）

     ## 病是什么

     输入区看着有 40px 高，但**只有中间 24px 能点进去** —— 点下面那 16px
     焦点落到 `<body>`，毫无反应。实测整个 composer 95px 高，能聚焦的只占 25%。

     ## 根因：Milkdown 插了一层包裹 div，把 `height: 100%` 的链断了

     ```text
     .lg-md-content   h=40   ← min-height: calc(var(--h-composer) - 48px)
       .milkdown      h=24   ← ⚠️ Milkdown 自己插的，height:auto = 内容高
         .ProseMirror h=24   ← 我们的 height:100% 是相对 .milkdown ⇒ 也是 24
     ```

     ## ⚠️ 为什么必须整条链走 flex

     只加 `.milkdown { height: 100% }` **实测无效** —— 规则明明应用了，
     computed 还是 23.9px（百分比在 flex item 链上不通）。
     三层缺一层都不行，别「简化」回去。

     ## ⚠️ 为什么用 `:has()`

     `.lg-md-content` 也用于 **plain 模式**（textarea）。给容器加 flex 会改变
     textarea 的高度行为，而 plain 天生撑满、本来就没这个毛病
     ⇒ 只对**里面真有 `.milkdown`** 的 rich 模式生效。

     判据同本文件的拖拽手柄那条：**能点多大范围，就该有多大范围显形**
     —— 这里是反过来，视觉给了 40px 的框，只有 24px 能用。
     ═══════════════════════════════════════════════════════════ */
  .lg-md-content:has(> :global(.milkdown)) {
    display: flex;
    flex-direction: column;
  }

  .lg-md :global(.milkdown) {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    min-height: 0;
  }

  /* ═══════════════════════════════════════════════════════════
     ⭐ 拖拽手柄（照 VS Code 面板分隔条 sash 的做法）
     ───────────────────────────────────────────────────────────
     ## 第一版为什么别扭（2026-10-22 改）
     实际可拖区域是**整条 772px**，但只画了中间 **40px** 的短线 ⇒
     **视觉暗示了错误的行为范围**：用户以为只有中间那点能拖。
     行为对、暗示错，用起来就一直别扭。

     ## 改法：让视觉范围 = 行为范围
     · 默认**完全不可见**（常驻横线让紧凑的输入区更挤）
     · **hover 时整条高亮**（一条横跨的细线）—— 一眼看出"这整条都能拖"
     · **拖拽中**换成 accent 色（明确的"正在生效"反馈）

     判据：**能拖多大范围，就让多大范围显形。** 暗示和行为不一致比不好看更糟。
     ═══════════════════════════════════════════════════════════ */
  .lg-md-handle {
    position: relative;
    flex: 0 0 8px; /* 8px 比 6px 更好点中（VS Code 的 sash 约 4–6px，但那是鼠标精确定位场景） */
    height: 8px;
    margin: 0 0 2px;
    cursor: ns-resize;
    touch-action: none; /* 触屏拖拽不触发滚动 */
  }

  /**
   * ⭐ **edge 模式**（父容器有 `[data-resize-edge]` 且有定位基准）：
   *
   * 手柄**绝对定位贴到父容器的上边缘**，不再在输入框内部占一行 ——
   * 这样视觉上只有**一条线**（父容器原本的 border），不会出现"两条平行的把手"。
   *
   * 位置算法：父容器 `top: 0` 就是它 border-top 的位置；
   * 手柄高 8px、`top: -4px` ⇒ 手柄的**垂直中心**正好压在 border 上。
   */
  .lg-md[data-dock="edge"] .lg-md-handle {
    position: absolute;
    left: 0;
    right: 0;
    top: -4px;
    height: 8px;
    margin: 0;
    z-index: 2; /* 压在 border 之上，hover 时才能盖住它 */
  }

  /* edge 模式：非 hover **完全不画线** —— 父容器那条 border 就是唯一的那条线 */
  .lg-md[data-dock="edge"] .lg-md-handle::before {
    top: 3px;
    height: 2px;
    opacity: 0;
  }

  .lg-md[data-dock="edge"] .lg-md-handle:hover::before,
  .lg-md[data-dock="edge"] .lg-md-handle:focus-visible::before {
    opacity: 1;
    height: 3px;
    top: 2.5px;
  }

  .lg-md[data-dock="edge"] .lg-md-handle.dragging::before {
    opacity: 1;
    background: var(--primary);
    height: 3px;
    top: 2.5px;
  }

  /* 整条横线 —— 宽度跟着手柄本身，不再固定 40px */
  .lg-md-handle::before {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    top: 3px;
    height: 2px;
    border-radius: 1px;
    background: var(--border-strong);
    opacity: 0;
    transition:
      opacity 0.12s ease,
      background 0.12s ease;
  }

  .lg-md-handle:hover::before,
  .lg-md-handle:focus-visible::before {
    opacity: 0.85;
  }

  /* 拖拽中：整条变 accent，明确"正在生效" */
  .lg-md-handle.dragging::before {
    opacity: 1;
    background: var(--primary);
    height: 3px;
    top: 2.5px;
  }

  .lg-md-handle:focus-visible {
    outline: none; /* 用上面那条线表达焦点就够了，别再多一个框 */
  }

  .lg-md[data-layout="stack"] .lg-md-content {
    flex: 1 1 auto;
  }

  .lg-md[data-layout="inline"] .lg-md-content {
    flex: 1 1 auto;
    max-height: 120px;
  }

  /* 尺寸档 —— 只改高度，别的一概不动 */
  .lg-md[data-variant="chat"] .lg-md-content {
    min-height: calc(var(--h-composer) - 48px);
    max-height: 260px;
  }

  .lg-md[data-variant="todo"] .lg-md-content {
    min-height: 1.84em; /* 空态单行感 —— 是观感，不是固定高度 */
    max-height: 120px;
  }

  .lg-md[data-variant="note"] .lg-md-content {
    min-height: 3.6em;
    max-height: 420px;
  }

  /**
   * ⭐ **manual 态**（用户拖过高度）：高度由用户说了算。
   *
   * ⚠️ **这段必须放在所有 variant 规则之后**（2026-10-22 踩到）。
   * `.lg-md[data-manual] .lg-md-content` 和 `.lg-md[data-variant] .lg-md-content`
   * **优先级完全相同**（都是 2 类 + 1 属性）⇒ **后定义的赢**。
   * 一开始写在前面，结果 variant 的 `max-height: 260px` 把它盖掉：
   * 拖到 280 只渲染出 260，而且**不报错、看着像"拖不过去"**。
   *
   * 判据：**auto 态一个像素都不动**（那是原有行为，也是默认该有的样子）。
   * 只在拖过之后覆盖 —— 加功能不该把原来的行为搞坏。
   */
  .lg-md[data-manual="true"] .lg-md-content {
    min-height: 0;
    max-height: none;
    /* ⚠️ `flex-grow` 也要收掉：不然设了 height 它还会继续长满剩余空间，
       用户拖到哪儿就是哪儿 —— 这是拖拽的意义。 */
    flex: 0 0 auto;
  }

  /* ═══════════════════════════════════════════════════════════
     plain 内核（原生 input / textarea）
     ═══════════════════════════════════════════════════════════ */
  .lg-plain {
    width: 100%;
    border: 0;
    padding: 0;
    background: transparent;
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-body);
    line-height: 1.84;
    /* 环见下面那条 `.lg-md:has(.lg-md-content:focus-within)` —— 这里补 `outline: none`
       收掉的浏览器默认环（#1160 B2）。⚠️ 别写成 `.lg-md:focus-within`：那是更宽的形式，
       工具栏按钮聚焦时也会亮，本组件特意避开。 */
    outline: none;
    resize: none;
  }

  .lg-plain::placeholder {
    color: var(--text-5);
  }

  /* 单行：不吃高度限制，就一行 */
  .lg-md[data-variant="todo"] input.lg-plain {
    min-height: 1.84em;
    max-height: 1.84em;
  }

  /* ═══════════════════════════════════════════════════════════
     工具栏
     ═══════════════════════════════════════════════════════════ */
  .lg-md-tools {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
  }

  .lg-md[data-layout="stack"] .lg-md-tools {
    margin-top: 6px;
  }

  /* 窄面板兜底：审批按钮组放不下时**附件按钮先退到上一行**，审批组守住右缘，
     别被 overflow 裁掉半个「打回」（实测面板内容区 < 204px 时会裁）。

     ⚠️ 为什么是 justify-content:flex-end + 首子元素 margin-right:auto，
     而不是 spacer 或审批组 ml-auto：那两种 auto 间距会先吃光剩余空间，
     flex-wrap 永远差一点不触发，极窄时审批组右缘会溢出容器 19px。
     清掉一切 auto 间距后，只有附件按钮带 margin-right:auto 推开，
     它作为独立的 button 会先换行，审批组（一个 div 单元）保持完整。

     只在本组件显式开启时生效（todo 审批栏），聊天等档位保持原样。 */
  .lg-md-tools.wrap-tools {
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  /* ⚠️ 不能用 `:first-child`：Svelte 会给它加 :where(.s-xxx) 作用域，
     而附件按钮是 shadcn InputGroup.Button（scope hash 不同），命中不了。
     用 :global 直接选中宿主传进来的 `.review-attach`。 */
  .lg-md-tools.wrap-tools > :global(.review-attach) {
    margin-right: auto;
  }

  .lg-sp {
    flex: 1;
  }

  /* ⚠️ `.lg-round` / `.lg-send` 已删（2026-12-06）：默认工具栏换成 shadcn
     `InputGroup.Button`，那两套手捣样式成了死代码。
     旧值留在 git 历史里（git log -S lg-round）。 */

  .lg-md[data-disabled="true"] .lg-md-content {
    opacity: 0.55;
  }

  /* ═══════════════════════════════════════════════════════════
     ⚠️ 以下是 Milkdown / NodeView 生成的 DOM —— **不是 Svelte 编译的**，
        所以必须 :global() 才管得到。
     ═══════════════════════════════════════════════════════════ */
  .lg-md :global(.ProseMirror) {
    /* 环见上面那条 `.lg-md:has(.lg-md-content:focus-within)` —— 同上，这条收掉的是
       浏览器给 contenteditable 的默认环。rich 档 `.lg-md-content` 就是包着 ProseMirror 的
       那个 div，所以环落在它这一层。 */
    outline: none;
    line-height: 1.84;
    word-break: break-word;
    /* ⭐ 这三条来自 prosemirror-view 的官方 style/prosemirror.css（issue 二〇六）。
       ⚠️ 不直接 import 那份 CSS 的原因：它还带 `.ProseMirror-selectednode`
          的 outline 和 `li.ProseMirror-selectednode:after` 的 border，
          **都是写死的十六进制色值** ⇒ 违反「颜色走 token」铁律（check:tokens 会红）。
       这里只抄**布局必需**的三条；颜色类规则下面用 var(--token) 自己写。 */
    white-space: pre-wrap;
    white-space: break-spaces;
    font-variant-ligatures: none;
    font-size: var(--fs-body);
    color: var(--text-1);
    /* ⚠️ 不能用 `height: 100%` —— 父级是 Milkdown 插的 `.milkdown`（auto），
       百分比在那儿断链。整条链走 flex，见上面 `.lg-md-content:has()` 那段。 */
    flex: 1 1 auto;
    min-height: 0;
    height: auto;
  }

  .lg-md :global(.ProseMirror p) {
    margin: 0;
  }

  .lg-md :global(.ProseMirror p + p) {
    margin-top: 4px;
  }

  /**
   * ⭐ 链接（issue #557）—— **必须和正文区分开**。
   *
   * 不加样式的话，粘进来的链接在输入框里跟普通文字长得一模一样。
   * 用户看不出“这是个链接”，就会以为 URL 还在里面（或者反过来以为没粘上）。
   *
   * ⚠️ 只给**颜色 + 下划线**，不给 `pointer-events` / `cursor`：
   * 输入框里点链接应当是**定位光标**（编辑行为），不是跳转。
   * 跟附件卡同一个判据 —— 输入框里的东西是**编辑对象**，
   * “打开”是气泡那边的语义（`attachLinkClick`）。
   *
   * ⚠️ 用 `--primary` 跟气泡侧（`bubble.css` 的 `.md-body a`）保持一致 ——
   * 同一份内容在输入框和气泡里应该长得一样。
   */
  .lg-md :global(.ProseMirror a) {
    color: var(--primary);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  /* placeholder：空文档时显示（实现在 plugins.ts 的 makePlaceholder） */
  .lg-md :global(.ProseMirror p.is-empty)::before,
  .lg-md :global(.ProseMirror p[data-placeholder])::before {
    content: attr(data-placeholder);
    color: var(--text-5);
    float: left;
    height: 0;
    pointer-events: none;
  }

  /* 图片：真 inline，贴着文字走 */
  /* ⚠️ 必须排除 ProseMirror 自己的占位图（见下面 separator 那条）——
     否则 `height: 58px` 会把它也撑到 58px，一个两行的段落变成 81.9px。
     2026-11-09 实测（issue 299）。 */
  .lg-md :global(.ProseMirror img:not(.ProseMirror-separator)) {
    max-width: 100%;
    height: 58px;
    vertical-align: middle;
    border-radius: 5px;
    object-fit: cover;
  }

  /**
   * ⚠️ **ProseMirror 自动插入的零宽占位图**（`alt=""`、无 `src`）。
   *
   * 它的作用只有一个：让「视觉空行」（`hardbreak` / 段尾空行 / 空段落）
   * **有高度、光标能落进去**。本身不该有任何视觉。
   *
   * ⭐ 为什么要显式复位：上面那条 `.ProseMirror img { height: 58px }`
   * （本意是附件缩略图）会**无差别命中它** ⇒ separator 被撑到 58px
   * ⇒ 一个两行的段落变成 81.9px（58 + 23.9）。**2026-11-09 实测。**
   *
   * 判据：**宽泛选择器 + 框架内部的工具元素 = 必然踩雷。**
   * 所以上面加了 `:not()` 从源头排除，这里再加一道复位当保险 ——
   * 将来谁再写一条 `img` 规则，也不会把空行撑高。
   *
   * 官方 `prosemirror-view/src/style/prosemirror.css` 有前三条，我们照抄；
   * 后几条是项目自己加 `height` 带来的，必须一起复位。
   */
  .lg-md :global(.ProseMirror img.ProseMirror-separator) {
    display: inline !important;
    border: none !important;
    margin: 0 !important;
    height: auto !important;
    width: 0 !important;
    border-radius: 0 !important;
    object-fit: fill !important;
    vertical-align: baseline !important;
  }

  /**
   * ⭐ 失效图片：**藏掉 img，让占位元素顶上**（`makeBrokenImage` 挂的两层
   * decoration 的后半段 —— 占位元素本身的样子在 `markdown/bubble.css` 的 `.lg-broken`）。
   *
   * ⚠️ 为什么必须藏：`<img>` 是**替换元素**，加载失败时浏览器自己画
   * 「破图图标 + alt」，我们的 CSS 盖不掉、`::after` 也不渲染。
   * 第一版试图在 img 上画 ×，结果跟浏览器破图图标叠在一起，比不处理还难看。
   */
  .lg-md :global(.ProseMirror img.lg-img-broken) {
    display: none;
  }

  /* 选中态（atom 被选中时 ProseMirror 加这个类） */
  .lg-md :global(.ProseMirror-selectednode) {
    outline: 2px solid var(--primary);
    outline-offset: 1px;
    border-radius: 5px;
  }

  /* 文件卡片的样式在 `$lib/markdown/bubble.css` 的 `.lg-att` ——
     气泡和输入框共用同一个工厂（`createAttachmentCard`）+ 同一份样式，不会漂移。 */
</style>
