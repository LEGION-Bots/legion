<script lang="ts">
  /**
   * ⭐ **Markdown 内容渲染（唯一出口）** —— 聊天气泡 / 笔记 / 将来任何「显示一段 md」的地方。
   *
   * ══════════════════════════════════════════════════════════════
   * 为什么要有这个组件（2026-10-22 煊指出）
   * ══════════════════════════════════════════════════════════════
   * 笔记原来用 `MarkdownView.svelte`（**文档查看器**）渲染，然后在 TodoDrawer 里
   * 写了一整套 `.note-item .nb :global(.md h1/h2/p/...)` 去把它压回便条尺度。
   *
   * 结果：同一个 md，两处长得不一样，而且笔记那侧**没有**聊天气泡刚做的那些增强：
   *   · 图片失效 ⇒ 浏览器破图图标（不是我们的失效占位）
   *   · 附件 ⇒ 破图，不是卡片
   *   · 点击打开 / 悬停预览 ⇒ 没有
   *
   * ⇒ 把「渲染 md 并增强」收成一处。**判据：同一个东西在两处就该长一个样。**
   *
   * 跟 `MarkdownView` 的分工（别混）：
   * | | 用谁 | 为什么 |
   * |---|---|---|
   * | 文档阅读（`legion_show` 的 md） | `MarkdownView` | 文档尺度（820px / 40px padding / 大标题） |
   * | 气泡 / 笔记（嵌在界面里的内容） | **本组件** | 内容尺度（紧凑、跟随容器） |
   *
   * ══════════════════════════════════════════════════════════════
   * 内置的三件事（调用方不用管）
   * ══════════════════════════════════════════════════════════════
   * 1. **渲染 + 安全**：走 `renderBubbleMarkdown`（丢原始 HTML token + 协议白名单）
   *    ⚠️ 别在这里绕过它直接 `marked.parse` —— 内容可能来自 agent（不可信输入）
   * 2. **DOM 增强**：附件占位换卡片 / 图片失效换占位 / 点卡片打开 / 悬停预览
   * 3. **流式频度**：⚠️ **本组件从来不降级成纯文本** ——
 *    `streaming` 这个 prop 只影响一件事：代码高亮（`withHighlight: !streaming`）。
 *    正文**照样**走 `renderBubbleMarkdown` + `{@html}` 全量重建。
 *
 *    ⇒ 流式期间的**频率**不由本组件控，由上游 `chatStore` 的合帧控
 *    （`FLUSH_MIN_INTERVAL_MS` / `MAX_PENDING`，见 `chat/chatStore.svelte.ts`）。
 *    改这里加节流是没用的：`$derived` 是同步求值，写个 rAF 只会得
 *    「每次求值都排一帧」= 帧数不减，只把工作挪进帧里。
 *
 *    ⚠️ 这里曾写着「流式时走纯文本，绕开 `{@html}` 的 DOM 重建，实测快 32 倍」。
 *    **那是 #134（2026-10-29）之前的事，早删了** —— 谁信了这句，就会以为
 *    「流式性能已经处理过了」，然后去错地方找问题（2026-11-22 就有人找了半天）。
   *
   * 样式在 `$lib/markdown/bubble.css`（`.md-body` 前缀）—— 一处定义、处处可用。
   */
  import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";
  import {
    attachImageFallback,
    attachFileCards,
  disposeFileCards,
    attachCardClick,
  } from "$lib/markdown/img-fallback";
  import { attachCardPreview } from "$lib/markdown/card-preview";
  import { attachCodeCopy } from "$lib/markdown/code-copy";
  import { attachPathCards } from "$lib/markdown/path-cards";
  import { attachLinkClick, attachAskChoice } from "$lib/markdown/link-click";  import { attachMermaidFigures } from "$lib/markdown/mermaid-figure";
  import { attachVideoEmbeds } from "$lib/markdown/video-embed";
  import { attachVideoFiles } from "$lib/markdown/video-file";
  import { mermaidFigureLabels } from "$lib/markdown/figure-labels";
  import { openImageLightbox } from "$lib/ui/lightbox";
  import { getFigurePrefs } from "$lib/appearance/figure-prefs.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import "$lib/markdown/bubble.css";

  let {
    source,
    /**
     * 正在流式生成（内容每帧都在变）。
     *
     * ⭐ 这时**不渲染 markdown**，走纯文本 —— 实测依据：
     * | 操作 ×60 帧 | 耗时 |
     * |---|---|
     * | `{@html}` 全量替换（1638 字符 DOM） | 12.9 ms |
     * | `textContent` 全量 | 0.4 ms |
     * 主因不是 `marked.parse`（0.32ms/帧），是**DOM 子树销毁重建**。
     */
    streaming = false,
    /**
     * 附件卡片可交互（点击打开 / 悬停预览）。
     *
     * ⚠️ **输入框里必须是 false** —— 那里的卡片是**编辑对象**，
     * 点了要选中/移动光标，不能打开文件。本组件只给「已保存的内容」用，
     * 所以默认 true；但保留这个开关以备将来。
     */
    interactive = true,
    /** 额外的 class（调用方加自己的间距/字号调整） */
    class: klass = "",
    /**
     * 流式时的尾随内容（聊天气泡用它挂那个闪烁的光标）。
     * 不传就什么都不加（笔记等处不需要光标）。
     */
    tail,
    /**
     * ⭐ `[选项](legion://ask)` 被点击（#157）。
     *
     * 参数是**选项文案本身** —— 调方自己去构造用户消息。
     *
     * ⚠️ 不传 = 选项按钮**不可点**（但文字仍然完整显示）。
     * 跟 `interactive` 同一个思路：能力由调用方决定，不替它做主。
     * 笔记（TodoDrawer）之类就不该能发消息。
     */
    onAskChoice,
  }: {
    source: string;
    streaming?: boolean;
    interactive?: boolean;
    class?: string;
    tail?: import("svelte").Snippet;
    onAskChoice?: (text: string) => void;
  } = $props();

  /**
   * ⚠️ 原来这里有一个 `streamText`（纯文本 + 手工处理 `\` 硬换行）。
   *
   * 2026-10-29（issue #134）删掉了 —— 流式现在也走 md 渲染，
   * **硬换行由 marked 自己处理**（`\` + 换行 → `<br>`），比手工替换更正确。
   *
   * 判据：**同一件事只有一个实现**。留着它 = 两条路径迟早漂移。
   */

  const figurePrefs = getFigurePrefs();

  /**
   * lightbox 的文案 —— **每次都重新读**（同 `attachImageFallback` 收到的
   * `getText` 那条判据）。传死值的话，切语言后已挂的闭包里还是旧语言。
   */
  function lightboxLabels() {
    const m = t();
    return {
      close: m.lightbox.close,
      zoomHint: m.lightbox.zoomHint,
      actions: {
        openFile: m.lightbox.openFile,
        revealInFolder: m.lightbox.revealInFolder,
        saveAs: m.lightbox.saveAs,
      },
    };
  }

  /**
   * ⭐ 打开失败必须让用户看见（点了没反应会被当成「卡了」）。
   *
   * 一条实现、两个入口：点卡片（`attachCardClick`）和右键菜单（#1285）。
   * 各写一遍必然漂移（一边改了文案另一边没改）。
   */
  async function openFile(path: string): Promise<void> {
    try {
      await ipc.call("openWithDefault", { path });
    } catch (e) {
      console.error("[openWithDefault]", e);
      alert(`${t().editor.openFailed}\n\n${path}`);
    }
  }

  /**
   * ⭐ 「在文件夹中显示」（#1285）。
   *
   * ⚠️ 不是「打开所在的文件夹」—— `revealInFolder` 会在 Finder / Explorer 里
   * **选中这个文件**。路径不存在时 Rust 侧会报错，这里必须弹出来：
   * 静默失败会被当成「点了没反应」。
   */
  async function revealInFolder(path: string): Promise<void> {
    try {
      await ipc.call("revealInFolder", { path });
    } catch (e) {
      console.error("[revealInFolder]", e);
      alert(`${t().lightbox.actionFailed}\n\n${path}`);
    }
  }

  /**
   * 渲染结果。
   *
   * ⚠️ 判据放进 `$derived`（而不是渲染时才 `{#if}`）——
   * `$derived` 是**惰性**的：流式期间求值为 `""`，`renderBubbleMarkdown`
   * **根本不会被调用** ⇒ 连 marked 那 0.3ms 也省掉。
   */
  const bodyHtml = $derived(
    !source ? "" : renderBubbleMarkdown(source, { withHighlight: !streaming }),
  );

  /**
   * Svelte action：DOM 挂载后的增强。
   *
   * 用 action 而不是 `$effect` + `bind:this`：这段要跟着**元素生命周期**走
   * （流式→定稿时元素会重建），action 的 destroy 天然对齐。
   */
  function enhance(node: HTMLElement, _html: string) {
    /**
     * ⚠️ 监听**只挂一次**（这次 action 的生命周期内）。
     * 不要在 `update` 里重新调 —— 每次调用都创建**新闭包**，函数引用不同
     * ⇒ 浏览器**不去重** ⇒ 监听越积越多（每更新一次多一个）。
     */
    const imgFallback = attachImageFallback(node, () => ({
      label: t().editor.imgBroken,
      title: t().editor.imgFailed,
    }));

    // 交互增强（点卡片打开 / 悬停预览）—— 只有 interactive 才挂
    const cardClick = interactive
      ? attachCardClick(node, openFile)
      : { dispose: () => {} };

    const cardPreview = interactive ? attachCardPreview(node) : { dispose: () => {} };

    /**
     * ⭐ 文件卡右键菜单（#1285）—— 两个 IPC 动作。
     *
     * ⚠️ 只在 `interactive` 时给：笔记（TodoDrawer）里卡片是只读内容，
     * “在文件夹中显示”在那里也是能用的，但同一个开关管两件事更简单 ——
     * 而它跟「点卡片能打开」面向的是同一类场景（用户发出的/收到的交付物）。
     */
    const cardMenu = interactive
      ? { onOpen: openFile, onReveal: revealInFolder }
      : undefined;

    /**
     * ⭐ `[](/abs/path)` ⇒ 卡片（#1285）。
     *
     * 只在 `interactive` 时挂：它要 **IPC**（`pathsExist`）。文档阅读面
     * （`MarkdownView`）没有 ipc，那里不接这个 —— 它那边的卡片也不可点。
     */
    const pathCards = interactive
      ? attachPathCards(node, {
          exists: (paths) => ipc.call("pathsExist", { paths }),
          menu: cardMenu,
          interactive,
        })
      : { dispose: () => {}, sweep: () => {} };

  /**
   * ⭐ 代码块右上角的复制按钮（2026-11-30）。
   *
   * **不受 `interactive` 控制** —— 同 mermaid / video 那条判据：
   * `interactive` 的语义是「附件卡片能不能点开文件」。笔记里（TodoDrawer）
   * 看到代码块同样该能复制。
   *
   * ⚠️ 文案走 `() => …`（每次读最新的），不在 enhance 时快照 ——
   *    切语言后，已挂的闭包不会把旧语言吃掉（同 `lightboxLabels()`）。
   */
  const codeCopy = attachCodeCopy(node, () => ({
    copy: t().chat.copy,
    copied: t().chat.copied,
    copyFailed: t().chat.copyFailed,
  }));

    /**
     * ⭐ 选项点击（#157）。
     *
     * ⚠️ **不受 `interactive` 控制** —— 那个布尔的语义是「附件卡片能不能点开文件」，
     * 跟选项没关系。而这里真正的门是「调用方有没有传 `onAskChoice`」：
     *
     * | 调用方 | 传不传 | 效果 |
     * |---|---|---|
     * | 聊天气泡 | 传 (发消息) | 能点 |
     * | 笔记（TodoDrawer） | 不传 | 按钮在，但点了没反应 |
     *
     * 不传的时候**不挂监听器**（而不是挂了再判空）—— 少一层分支，也少一个
     * “以为不会响其实响了”的可能。
     *
     * ⚠️ 用当前值快照 `onAskChoice` 是故意的：回调本身是稳定的
     * （ChatMessage 里那个是 props 函数），快照不会漏掉后续更新。
     */
    const askChoice = onAskChoice
      ? attachAskChoice(node, onAskChoice)
      : { dispose: () => {} };

    /**
     * ⭐ 图解（```` ```mermaid ```` 围栏）。
     *
     * **不受 `interactive` 控制** —— `interactive` 的语义是「附件卡片能不能点开文件」，
     * 跟图卡片没关系。笔记里（TodoDrawer）也该能看图。
     *
     * ⚠️ 模式在**挂载时**读一次：`opts.mode` 只决定**初始**展开状态，
     *    之后用户单条展开/收起是那条消息自己的事，不回写偏好。
     *    改偏好后重新渲染走的是整条消息重建，自然拿到新值。
     */
    const figures = attachMermaidFigures(node, {
      mode: figurePrefs.value.figureMode,
      /**
       * 文案装配抽到 `$lib/markdown/figure-labels` 了（2026-11-23）——
       * 文档阅读器用的是**同一份**。
       */
      labels: mermaidFigureLabels(),
    });

    /**
     * ⭐ 视频站 ⇒ 点开才加载的播放器（#719）。
     *
     * ⚠️ **不受 `interactive` 控制** —— 同 mermaid 那条判据：`interactive` 的语义是
     * 「附件卡片能不能点开文件」，跟视频能不能播不是一回事。笔记里也该能播。
     *
     * ⚠️ 文案走 `() => …`（每次读最新的），不在 enhance 时快照 ——
     * 切语言后旧快照会留在已挂的闭包里（同 `lightboxLabels()` 那条）。
     */
    const videos = attachVideoEmbeds(node, () => ({
      play: t().video.play,
      openOriginal: t().video.openOriginal,
    }));

    /**
     * ⭐ 视频 / 音频**文件**（本地 mp4 / mp3 / 网络直链）⇒ 同一个卡片、
     * 但播的是原生 `<video>` / `<audio>`（#962 视频，#1495 音频）。
     *
     * ⚠️ 和 `videos` 是**两条并行的一支**，不是一个函数的两个参数：
     * 占位标记不同（`data-video-file` / `data-video-embed`）、点击处理不同
     * （建 `<video>` / 建 `<iframe>`），混在一起只能靠分支区分。
     * 它们共用的是 **CSS 骨架**（同一套 `.lg-video-*`），不是实现。
     *
     * ⚠️ `local` / `remote` 是 **Record<MediaKind, string>**，不是字符串 ——
     * 一张 `.mp3` 的卡上写「本地视频」是撒谎（#1495）。
     * `play` / `openFile` / `failed` 三句音视频一模一样，直接复用 `video.*`。
     */
    const videoFiles = attachVideoFiles(node, () => ({
      play: t().video.play,
      openFile: t().video.openFile,
      local: { video: t().video.local, audio: t().audio.local },
      remote: { video: t().video.remote, audio: t().audio.remote },
      failed: t().video.failed,
    }));

    /**
     * ⭐ 点普通链接 ⇒ 系统 open（2026-10-31 加）。
     *
     * 之前前端**没有任何 `<a>` 点击拦截器** ⇒ 点一下就在主 webview 里真导航，
     * 聊天界面直接被顶掉；相对路径导航到 `http://localhost:5173/...` 拿 404，
     * 界面同样没了。现在所有链接统一走系统 open（跟附件卡片同一条路）。
     *
     * ⚠️ 失败时必须让用户看见，而且**相对路径要额外解释** ——
     *    Rust 侧只会说「文件不存在」，但真实原因是路径按 legion 进程的 cwd
     *    解析了（不是按 agent 的家目录）。不解释的话，人/agent 会去找一个
     *    其实存在的文件，白查半天。
     */
    const linkClick = interactive
      ? attachLinkClick(
          node,
          async (link) => {
            try {
              await ipc.call("openWithDefault", { path: link.target });
            } catch (e) {
              console.error("[openWithDefault]", link.kind, link.target, e);
              const hint = link.kind === "relative" ? `\n\n${t().editor.linkRelative}` : "";
              alert(`${t().editor.openFailed}\n\n${link.target}${hint}`);
            }
          },
          /**
   * ⭐ 图片：**原地放大**（不再是「交给系统看图软件」）。
   *
   * ⚠️ 文案走 `lightboxLabels()`（每次读最新的），不在 enhance 时快照 ——
   * 切语言后旧快照会留在已挂的闭包里，直到整条消息重建。
   */
          (img) => {
            openImageLightbox({
              src: img.src,
              localPath: img.localPath,
              alt: img.alt,
              labels: lightboxLabels(),
              onOpenFile: async (path) => {
                try {
                  await ipc.call("openWithDefault", { path });
                } catch (e) {
                  console.error("[openWithDefault]", path, e);
                  alert(`${t().editor.openFailed}\n\n${path}`);
                }
              },
              onRevealInFolder: async (path) => {
                try {
                  await ipc.call("revealInFolder", { path });
                } catch (e) {
                  console.error("[revealInFolder]", path, e);
                  alert(`${t().lightbox.actionFailed}\n\n${path}`);
                }
              },
              onSaveAs: async (path, fileName) => {
                try {
                  await ipc.call("saveFileAs", { src: path, fileName });
                } catch (e) {
                  console.error("[saveFileAs]", path, e);
                  alert(`${t().lightbox.actionFailed}\n\n${fileName}`);
                }
              },
            });
          },
        )
      : { dispose: () => {} };

    const run = () => {
      // 顺序：先换卡片，再扫图片失效（卡片里没有 img，互不干扰）
      /**
       * `interactive` 决定卡片要不要渲染 `Attachment.Trigger`（#680）。
       *
       * ⚠️ 这里传的是**同一个** `interactive` —— "能不能点" 和 "挂了没挂点击处理"
       * 必须是同一个布尔值，否则就是「看着能点但点不动」。
       *
       * 已知边界：`interactive` 在生命周期内**变了不会重建已 mount 的卡片**
       * （`attachFileCards` 只认 `[data-file-card]` 占位，换过的就没了）。
       * 实用上它是个常量（气泡总是 true，输入框总是 false）—— 将来要真支持
       * 动态切，得在那里加重建逻辑，不能只改这行。
       */
      attachFileCards(node, interactive, cardMenu);
      imgFallback.sweep();
      /**
       * 复制按钮只管**补文案**（节点是渲染期生成的）——
       * 但必须每帧扫：`{@html}` 更新会把已设好的 `title` / `aria-label` 一起冲掉。
       */
      codeCopy.sweep();
      /**
       * 图解最后扫 —— 它会把 `[data-mermaid]` 占位换成卡片。
       * ⚠️ **每一步都是幂等的**：找到才处理，找不到就什么也不做
       * （`{@html}` 更新会把已经换好的卡片一起冲掉，所以必须重扫）。
       */
      figures.sweep();
      /**
       * 视频卡最后扫 —— 它把 `[data-video-embed]` 占位换成卡片。
       * 同样幂等（同 figures）：`{@html}` 更新会把换好的卡片一起冲掉，必须重扫。
       */
      videos.sweep();
      /**
       * 视频文件卡最后扫 —— 同幂等同理由。
       *
       * ⚠️ 跟 `videos.sweep()` 谁先谁后**不影响结果**：两者认的占位标记不同
       * （`data-video-file` / `data-video-embed`），换出来的卡片也不依赖对方。
       */
      videoFiles.sweep();
      /**
       * ⭐ 本地文件链接 ⇒ 卡片（#1285）**最后扫**。
       *
       * 必须最后：它把 `<a>` 换成卡片，而前面几个 sweep 认的是各自的占位（不是
       * `<a>`）—— 先跑也不会错，但让视频/图先认领完自己的子树更省事
       * （`SKIP_SELECTOR` 里已经排了它们的子树，两道保险）。
       *
       * 幂等：已处理的锚点带 `data-path-card`，下一帧直接跳过。
       * 异步：存在性要靠 IPC，查完才换（所以 `sweep` 不返回计数）。
       */
      pathCards.sweep();
    };
    run();

    /**
     * ⚠️ **必须实现 update**。
     *
     * `{@html}` 更新时 Svelte 换掉 innerHTML 但**复用同一个元素**，
     * 而 action 的 `update` **只在参数变化时**才调。
     * 不实现的话，新渲染出的 `[data-file-card]` 占位永远换不成卡片
     * （现象：「有的消息有卡片、后来更新过的没有」，极难查）。
     */
    return {
      update: run,
      destroy: () => {
        imgFallback.dispose();
        /**
         * ⚠️ #558：附件卡是 `mount()` 出来的，**必须有人收尾**。
         *
         * `attachFileCards` 自己能清「被 `{@html}` 冲掉」的（按 root.contains 判）；
         * 但整个消息离开时 root 自己也走了 ⇒ 剩下那些就没人管了。
         * 不调这个就是纯泄漏（实测每帧 3 个）。
         */
        disposeFileCards(node);
        cardClick.dispose();
        cardPreview.dispose();
        linkClick.dispose();
        askChoice.dispose();
        codeCopy.dispose();
        figures.dispose();
        videos.dispose();
        videoFiles.dispose();
        pathCards.dispose();
      },
    };
  }
</script>

<!--
  ⭐ **流式和定稿走同一条路**（2026-10-29 改，issue #134）

  # 为什么不再分两个分支

  原来流式走**纯文本**（`textContent` 更新，绕开 `{@html}`），代价是用户看到
  `**粗体**`、```` ```rust ```` 这些**源码**，然后 done 那一刻整段突然变形
  —— 视觉上「闪一下 / 跳一下」。

  现在流式也渲染 md，只把 **hljs 关掉**（`withHighlight: !streaming`）。
  实测单条流式渲染的成本：2 个代码块 0.32ms、超长消息（60 代码块）5.26ms，
  一帧预算 16.7ms ⇒ 够。

  # 为什么只用 `.md-body`（丢掉 `.md-stream` 的 pre-wrap）

  marked 的输出里段落间带 `\n`，容器再 `pre-wrap` 会把它当换行
  ⇒ **段落间隙翻倍**（实测踩过）。所以渲染路径必须是 `normal`。

  ⚠️ `{@html}` 的内容必须经 `renderBubbleMarkdown`（见脚本头部说明）。

  ⚠️ `tail`（流式光标）留在同一个容器里 —— 它要跟在正文末尾。
-->
<div class="md-body {klass}" use:enhance={bodyHtml}>{@html bodyHtml}{#if streaming && tail}{@render tail()}{/if}</div>

<style>
</style>
