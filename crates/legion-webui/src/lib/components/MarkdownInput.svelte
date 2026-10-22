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
  import { onMount, untrack } from "svelte";
  import { Editor, rootCtx, defaultValueCtx, editorViewCtx } from "@milkdown/kit/core";
  import { commonmark } from "@milkdown/kit/preset/commonmark";
  import { listener, listenerCtx } from "@milkdown/kit/plugin/listener";
  import { history } from "@milkdown/kit/plugin/history";
  import { clipboard } from "@milkdown/kit/plugin/clipboard";
  import { cursor } from "@milkdown/kit/plugin/cursor";
  import { trailing } from "@milkdown/kit/plugin/trailing";
  import { getMarkdown, replaceAll } from "@milkdown/kit/utils";
  import {
    attachmentSchema,
    attachmentView,
    remarkAttachment,
    baseName,
    isImagePath,
  } from "$lib/editor/attachment";
  import {
    makePlaceholder,
    makeSmartPaste,
    makeEnterBehavior,
    type SubmitMode,
  } from "$lib/editor/plugins";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";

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
    /** 在光标处插一张图片。⚠️ `plain` 模式下 no-op。 */
    insertImage: (opts: { src: string; alt?: string }) => void;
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
    disabled = false,
    initialValue = "",
    onsubmit,
    onchange,
    onapi,
    /**
     * 按 `Esc` 时做什么。**不传 = 什么都不做，事件照常冒泡**
     * （笔记抽屉正是靠冒泡去关自己，见 plugins.ts 的注释）。
     */
    onescape,
    /** 自定义工具栏（不传 = 默认「＋ + 提交」；`plain` 模式自动隐藏「＋」） */
    toolbar,
  }: {
    placeholder: string;
    mode?: Mode;
    variant?: Variant;
    layout?: Layout;
    submitMode?: SubmitMode;
    singleLine?: boolean;
    disabled?: boolean;
    initialValue?: string;
    onsubmit: (md: string) => void;
    onchange?: (md: string) => void;
    onapi?: (api: MarkdownInputApi) => void;
    onescape?: () => void;
    toolbar?: import("svelte").Snippet<[{ submit: () => void; pickFiles: () => void; hasContent: boolean }]>;
  } = $props();

  const isRich = $derived(mode === "rich");
  /** plain 模式下**「＋」压根不渲染** —— 结构上做不到，比"渲染了但禁用"可靠 */
  const canAttach = $derived(isRich);

  /** 有没有内容 —— 驱动提交按钮的 disabled 态（两个内核共用） */
  let hasContent = $state(false);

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

  /**
   * plain 的键盘语义 —— 跟 rich 侧 `makeEnterBehavior` **保持一致**。
   * （两套内核，一套语义；判据：用户不该因为输入框换了个内核就换手感。）
   */
  function onPlainKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      onescape?.();
      return; // ⚠️ 不拦 —— 让事件冒泡（抽屉靠它关自己）
    }
    if (e.key !== "Enter") return;

    // ⚠️ 中文输入法选字回车不能提交（跟 rich 侧同一条：keyCode 229 双保险）
    if (e.isComposing || e.keyCode === 229) return;

    if (submitMode === "send") {
      // 单行模式：Shift+Enter 也没有换行可插，一律提交
      if (e.shiftKey && !singleLine) return; // 多行 plain：Shift+Enter 换行
      e.preventDefault();
      submit();
      return;
    }

    if (submitMode === "cmd-enter") {
      if (!(e.metaKey || e.ctrlKey)) return; // 裸 Enter 换行
      e.preventDefault();
      submit();
    }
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

  /** 把 ProseMirror 的选区换成插入节点 */
  function withView(fn: (view: import("@milkdown/kit/prose/view").EditorView) => void) {
    editor?.action((ctx) => fn(ctx.get(editorViewCtx)));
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

    pickAndInsert: async () => {
      if (!isRich) return;
      // ⚠️ 走 ipc 而不是 `<input type="file">`：浏览器只给 File 对象、**不给完整路径**。
      //    我们的设计是「插进去的就是那个真实文件的路径」，没路径这事就成立不了。
      const paths = await ipc.call("pickFiles", { multiple: true });
      for (const p of paths) {
        if (isImagePath(p)) api.insertImage({ src: p, alt: baseName(p) });
        else api.insertAttachment({ name: baseName(p), href: p });
      }
    },
  };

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
  function onImgError(e: Event) {
    const el = e.target as HTMLElement | null;
    if (!el || el.tagName !== "IMG") return;
    const img = el as HTMLImageElement;
    if (img.dataset.lgFailed === "1") return; // 防重复处理
    img.dataset.lgFailed = "1";
    img.classList.add("lg-img-failed");
    img.removeAttribute("src"); // 别继续显示破图图标
    img.setAttribute("alt", "");
    // ⚠️ 这是**用户看得见**的文案（hover 提示）⇒ 必须走 t()
    img.setAttribute("title", t().editor.imgFailed);
  }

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
        .use(commonmark)
        // ⚠️ remarkAttachment 必须在 attachmentSchema 之前 —— 它负责把 AST 里的
        //    非图片 image 改写成 attachment（见 attachment.ts 的 P1 注释）
        .use(remarkAttachment)
        .use(attachmentSchema)
        .use(attachmentView)
        .use(makePlaceholder(() => latest.onPlaceholder()))
        .use(
          makeSmartPaste({
            insertImage: (o) => api.insertImage(o),
            insertAttachment: (o) => api.insertAttachment(o),
          })
        )
        // ⚠️ Enter 必须在**创建链**里注册（P5：事后 editor.use() 能拦住键但回调不跑）
        .use(
          makeEnterBehavior(
            () => api.getMarkdown(),
            (md) => latest.onSubmit(md),
            submitMode,
            () => latest.onEscape?.()
          )
        )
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
    })();

    return () => {
      destroyed = true;
      el.removeEventListener("error", onImgError, true);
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
  data-testid="markdown-input"
>
  {#if isRich}
    <div class="lg-md-content" bind:this={mountEl}></div>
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

  <div class="lg-md-tools">
    {#if toolbar}
      {@render toolbar({ submit, pickFiles: () => void api.pickAndInsert(), hasContent })}
    {:else}
      {#if canAttach}
        <button
          class="lg-round"
          type="button"
          aria-label={t().editor.attach}
          title={t().editor.attach}
          {disabled}
          onclick={() => void api.pickAndInsert()}
        >
          ＋
        </button>
      {/if}
      <span class="lg-sp"></span>
      <button
        class="lg-round lg-send"
        type="button"
        aria-label={t().editor.submit}
        title={t().editor.submit}
        disabled={disabled || !hasContent}
        onclick={submit}
      >
        ↑
      </button>
    {/if}
  </div>
</div>

<style>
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

  .lg-sp {
    flex: 1;
  }

  /* 圆形按钮 —— 照项目现有 `.round` 的长相（同一个 app 不该有两套） */
  .lg-round {
    width: var(--sz-round);
    height: var(--sz-round);
    flex: 0 0 auto;
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-3);
    font-size: var(--fs-body);
    line-height: 1;
    display: grid;
    place-items: center;
    cursor: pointer;
    transition:
      background 0.13s,
      color 0.13s,
      border-color 0.13s;
  }

  .lg-round:hover:not(:disabled) {
    background: var(--hover);
    color: var(--text-1);
  }

  .lg-send {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  .lg-send:hover:not(:disabled) {
    background: var(--accent-hi);
  }

  /**
   * 空闲态（没内容）。
   *
   * ⚠️ **不能太淡** —— 这个按钮的**主要作用是提示「这里能输入、按 Enter 就行」**
   * （煊 2026-10-18 要的，原写在 `TodoPanel.svelte`）。
   * 实测 `opacity: .4` 在深色面板上几乎看不见 ⇒ 提示失效。取 .55：
   * 明显比有内容时暗，但轮廓清楚可见。`cursor: default` 表示"现在点了没用"。
   */
  .lg-round:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .lg-md[data-disabled="true"] .lg-md-content {
    opacity: 0.55;
  }

  /* ═══════════════════════════════════════════════════════════
     ⚠️ 以下是 Milkdown / NodeView 生成的 DOM —— **不是 Svelte 编译的**，
        所以必须 :global() 才管得到。
     ═══════════════════════════════════════════════════════════ */
  .lg-md :global(.ProseMirror) {
    outline: none;
    line-height: 1.84;
    word-break: break-word;
    font-size: var(--fs-body);
    color: var(--text-1);
    height: 100%;
  }

  .lg-md :global(.ProseMirror p) {
    margin: 0;
  }

  .lg-md :global(.ProseMirror p + p) {
    margin-top: 4px;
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
  .lg-md :global(.ProseMirror img) {
    max-width: 100%;
    height: 58px;
    vertical-align: middle;
    border-radius: 5px;
    object-fit: cover;
  }

  /**
   * ⭐ 图片加载失败后的样子 —— **显式失效**，不是破图。
   *
   * 断链是设计要的（引用不复制，copy 会制造静默失效），
   * 但「断」必须**看得见**且**含义明确** —— 用户要能一眼分清
   * 「没加载完」「路径坏了」和「本来就没图」。
   *
   * ⚠️ 坑（2026-10-22 实测）：**`<img>` 是替换元素，`::after` 不渲染**。
   *    第一版写 `::after { content: "×" }` 完全没效果（截图里是个空虚线框）。
   *    ⇒ 改用 **linear-gradient 画两条对角线**（纯 CSS，且全走 token，
   *      不放 data-URI —— 那里面塞色值会被 `check:tokens` 抓）。
   */
  .lg-md :global(.ProseMirror img.lg-img-failed) {
    width: 58px;
    height: 58px;
    object-fit: none;
    border: 1px dashed var(--border-strong);
    border-radius: 5px;
    background:
      linear-gradient(
        45deg,
        transparent 46%,
        var(--border-strong) 46%,
        var(--border-strong) 54%,
        transparent 54%
      ),
      linear-gradient(
        -45deg,
        transparent 46%,
        var(--border-strong) 46%,
        var(--border-strong) 54%,
        transparent 54%
      ),
      var(--sunken);
  }

  /* 选中态（atom 被选中时 ProseMirror 加这个类） */
  .lg-md :global(.ProseMirror-selectednode) {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-radius: 5px;
  }

  /* ═══════════════════════════════════════════════════════════
     文件卡片（NodeView，由 attachment.ts 生成）
     ═══════════════════════════════════════════════════════════ */
  .lg-md :global(.lg-att) {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 3px 9px 3px 3px;
    margin: 0 2px;
    max-width: 250px;
    background: var(--sunken);
    border: 1px solid var(--border-soft);
    border-radius: 7px;
    vertical-align: middle;
    user-select: none;
    cursor: default;
  }

  .lg-md :global(.lg-att-ico) {
    width: 26px;
    height: 32px;
    flex: 0 0 auto;
    border-radius: 4px;
    display: grid;
    place-items: center;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: calc(var(--fs-base) - 4.5px);
    font-weight: var(--fw-strong);
    line-height: 1;
    color: var(--on-accent);
    letter-spacing: 0.02em;
  }

  .lg-md :global(.lg-att-meta) {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .lg-md :global(.lg-att-name) {
    font-size: var(--fs-title);
    color: var(--text-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .lg-md :global(.lg-att-size) {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: var(--fs-meta);
    line-height: 1;
    color: var(--text-4);
  }
</style>
