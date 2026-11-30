<script lang="ts" module>
  /**
   * 附件卡的**唯一渲染实现**（#558 / #680）—— 输入框和气泡共用。
   *
   * ## 为什么是 Svelte 组件而不是继续手搓 DOM
   *
   * 2026-11-15 煊的判据：shadcn **有** `attachment`，我们却在手搓。
   * `AGENTS.md` 那条「⛔ 不手搓控件 —— 先查 shadcn 有没有现成的」直接命中。
   *
   * ## ⚠️ 但它跟别的 shadcn 组件不一样：会被 **mount 进 `{@html}` 子树**
   *
   * 气泡那边是 `{@html}` 渲染的 markdown，占位符要换成卡片 —— 只能 `mount()`。
   * 而 `{@html}` 每次更新会**整棵替换 innerHTML**，Svelte 不知道这件事。
   *
   * ⇒ 泄漏是**实测确认过的**，不是推测：
   *   20 帧后 57 个实例存活、DOM 里只有 3 个（每帧线性涨 3）。
   *   修法见 `attachment-card.ts` 的 `attachmentCard()` —— 谁不在树上就卸谁，
   *   实测把序列锁死在 `3,3,3,…`。
   *
   * ## 视觉契约（外部靠这些找到卡片，改名要同步改调用方）
   *
   * | 属性 | 谁用 |
   * |---|---|
   * | `data-attachment-card` | `attachCardClick` 的事件委托 / `attachCardPreview` |
   * | `data-href` | `attachCardClick` —— **裸路径**，不是 `asset://` |
   * | `data-preview-src` | `attachCardPreview` —— 只有图片卡有 |
   */
  import type { Component } from "svelte";
  import FileCode from "@lucide/svelte/icons/file-code";
  import FileText from "@lucide/svelte/icons/file-text";
  import FileArchive from "@lucide/svelte/icons/file-archive";
  import FileImage from "@lucide/svelte/icons/file-image";
  import FileIcon from "@lucide/svelte/icons/file";
  import TableIcon from "@lucide/svelte/icons/table";

  /**
   * 扩展名 → lucide 图标。
   *
   * ⚠️ **不是配色表**（配色仍在 `attachment-meta.ts` 的 `EXT_COLOR`）——
   * 图标回答「这是什么形状的东西」，颜色回答「这是什么类型的文件」，
   * 两条信息分开承载。#680 之前只有颜色 + 文字角标，两个都挤在 40px 里。
   */
  const ICON_BY_EXT: Record<string, Component> = {
    // 文档
    pdf: FileText,
    doc: FileText,
    docx: FileText,
    md: FileText,
    txt: FileText,
    rtf: FileText,
    // 表格
    xls: TableIcon,
    xlsx: TableIcon,
    csv: TableIcon,
    // 代码 / 结构化
    ts: FileCode,
    tsx: FileCode,
    js: FileCode,
    jsx: FileCode,
    mjs: FileCode,
    json: FileCode,
    html: FileCode,
    css: FileCode,
    py: FileCode,
    rs: FileCode,
    toml: FileCode,
    yaml: FileCode,
    yml: FileCode,
    sh: FileCode,
    // 压缩包
    zip: FileArchive,
    rar: FileArchive,
    "7z": FileArchive,
    gz: FileArchive,
    tar: FileArchive,
    // 图片（缩略图失败时才走到这里）
    png: FileImage,
    jpg: FileImage,
    jpeg: FileImage,
    gif: FileImage,
    webp: FileImage,
    svg: FileImage,
    bmp: FileImage,
    avif: FileImage,
    ico: FileImage,
  };

  /** 图标查不到时的兜底 —— 图纸类（dxf/dwg）也走这里 */
  const ICON_FALLBACK = FileIcon;
</script>

<script lang="ts">
  import * as Attachment from "$lib/components/ui/attachment/index.js";
  import * as ContextMenu from "$lib/components/ui/context-menu/index.js";
  import { assetUrl } from "$lib/ipc";
  import { EXT_COLOR, baseName, cardExtOf, isImagePath } from "$lib/editor/attachment-meta";
  import type { AttachmentMenu } from "$lib/editor/attachment";
  import { copyText } from "$lib/ui/clipboard";
  import { t } from "$lib/i18n/index.svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import FolderOpen from "@lucide/svelte/icons/folder-open";
  import Copy from "@lucide/svelte/icons/copy";
  import CopyX from "@lucide/svelte/icons/copy-x";
  import Check from "@lucide/svelte/icons/check";

  let {
    /** 显示名（空则退回文件名） */
    name = "",
    /** 文件的**裸路径**（`docs/a.pdf`）—— ⚠️ 不是 `asset://` 全 URL */
    href = "",
    /** 人类可读的大小（`2.4 MB`）；空串则不显示 */
    size = "",
    /** shadcn 的尺寸档（默认 default） */
    attachmentSize = "default",
    /** 竖排（媒体在上、文字在下） */
    orientation = "horizontal",
    /**
     * 能不能点（#680）。
     *
     * ⚠️ **默认 false，且必须由调用方显式打开** —— 别默认 true：
     *
     * | 场景 | 谁挂的点击 | 该不该有 pointer |
     * |---|---|---|
     * | 气泡（`MarkdownBody`） | `attachCardClick` → `openWithDefault` | ✅ true |
     * | 输入框（ProseMirror NodeView） | **没有任何点击处理** | ❌ false |
     *
     * 输入框里加了 Trigger 就是「看起来能点、点了没反应」——
     * 比现在（看不出能点）更糟：那是不报错的谎言。
     */
    interactive = false,
    /**
     * 副标题里那行**路径**（#1285）。空串 = 老行为（只显示类型）。
     *
     * ⚠️ 跟 `size` 同一个位置、同一个理由（挤在名字下面一行）——
     * 区别只是气泡里的文件卡没尺寸可显示，而有**位置**要交代。
     */
    caption = "",
    /** 右键菜单；不传 = 不挂（输入框 / 只读文档面）*/ 
    menu = undefined,
  }: {
    name?: string;
    href?: string;
    size?: string;
    attachmentSize?: "default" | "sm" | "xs";
    orientation?: "horizontal" | "vertical";
    interactive?: boolean;
    caption?: string;
    menu?: AttachmentMenu;
  } = $props();

  const ext = $derived(cardExtOf(name, href));
  const color = $derived(EXT_COLOR[ext] ?? "#8b8b90");
  const isImage = $derived(isImagePath(href || name));
  const label = $derived(name || baseName(href) || "—");

  /**
   * 40px 方块里放什么图标。
   *
   * ⚠️ 取的是 `cardExtOf(name, href)` —— **显示名没扩展名就退回路径的**。
   * （用户重命名过 / 技能卡的 name 是技能名，两者都没扩展名。）
   * 历史：这里原来写的是 `extOf(name || href)`，跟注释描述的回落**相反** ——
   * 有 name 就永远不看 href，于是技能卡退化成通用图标、`MD` 徽章也被静默清空。
   */
  const Icon = $derived(ICON_BY_EXT[ext] ?? ICON_FALLBACK);

  /**
   * 副标题：`PDF · 2.4 MB`（#680）。
   *
   * ⚠️ 类型必须进文案 —— 原来类型信息藏在 40px 的彩色实底里，
   * 换成灰底图标后，**不写进文案这条信息就没了**。
   */
  const meta = $derived(
    [ext ? ext.toUpperCase() : "", caption || size].filter(Boolean).join(" · "),
  );

  /**
   * 「复制路径」的反馈态（#1285）。
   *
   * ⚠️ **必须能表达失败**（`copyText` 三层兜底后仍可能 `ok: false`：
   * 用户拒了权限）。一律打勾就是「按钮说复制好了、剪贴板是空的」——
   * 比没这个功能更伤。判据同 `code-copy.ts`。
   *
   * ⚠️ 菜单一选就关了，所以反馈留在**卡片自己的动作按钮**上（1.4s 后复原），
   * 不装在菜单项上——那个节点此刻已经不在了。
   */
  let copyState = $state<"copied" | "failed" | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  /** 菜单：复制路径（纯前端，不走 IPC） */
  async function copyPath(): Promise<void> {
    const r = await copyText(href);
    copyState = r.ok ? "copied" : "failed";
    if (copyTimer !== undefined) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copyState = null;
      copyTimer = undefined;
    }, 1400);
  }

  /** 卡片右上角动作按钮的图标：复制反馈优先于「打开」*/ 
  const ActionIcon = $derived(
    copyState === "copied" ? Check : copyState === "failed" ? CopyX : ExternalLink,
  );

  /**
   * 缩略图加载失败 ⇒ 退化成图标。
   *
   * ⚠️ **不能留破图**（`img-fallback.ts` 的 P7 判据）：
   * 破图在深色底上是一个刺眼的白框，比没有缩略图难看得多。
   */
  let thumbFailed = $state(false);

  /**
   * ⚠️ 图片 src **必须过 `assetUrl()`**。
   *
   * 裸路径直接塞给 `<img>` 时，webview 会当 **http 相对路径**去请求
   * ⇒ 403 permission denied（2026-11-10 真机踩过，症状极有欺骗性：
   * 气泡能显示、输入框不行 —— 因为两条路的 base URL 不同）。
   */
  const thumbSrc = $derived(href ? assetUrl(href) : "");

  /** 要不要走缩略图（是图片且没加载失败） */
  const showThumb = $derived(isImage && !thumbFailed);
</script>

<!--
  ⚠️ 三个 data 属性挂在外层（不是内部某个 div）——
     事件委托 `target.closest("[data-attachment-card]")` 才能命中整张卡。
-->
{#snippet card()}
<div
  data-attachment-card=""
  data-href={href}
  data-preview-src={showThumb ? thumbSrc : undefined}
  data-interactive={interactive ? "" : undefined}
  data-copy-state={copyState ?? undefined}
  title={href}
  class="att-card"
>
  <Attachment.Root
    state={thumbFailed ? "error" : "done"}
    {orientation}
    size={attachmentSize}
    class="max-w-full"
  >
    {#if interactive}
      <!--
        ⭐ 可点性由 **Trigger 一个元素**提供（#680）—— 这是 shadcn 的设计：

        · `absolute inset-0 z-10` 铺满整卡 ⇒ 命中区域是整张卡，不是一个图标
        · 真 `<button>` ⇒ 键盘 Tab 能到、Enter/Space 触发、读屏器认得

        ## ⚠️ 但官方**没写** cursor:pointer —— 必须自己补

        Tailwind v4 的 preflight **移除了** `button { cursor: pointer }`
        （v4 改成 `cursor: default`，官方 changelog 明说）。shadcn 的
        `Attachment.Trigger` 只给了 `absolute inset-0 z-10 outline-none`，
        所以照抄过来**鼠标移上去仍然是个箭头** —— 这正是用户报的那个现象。

        同理 `hover:bg-muted/50` 那条在 Root 上（`has-[>a,>button]:hover:`），
        有了 Trigger 才会匹配上。

        ## ⚠️ 不要在这里写 onClick

        点击由 `attachCardClick` 在**外层容器**上做事件委托（`data-attachment-card`）。
        这里再写一个 onClick = 一次点击打开两次。
      -->
      <Attachment.Trigger
        class="cursor-pointer"
        aria-label={`${t().editor.openFile} ${label}`}
      />
    {/if}

    <Attachment.Media variant={showThumb ? "image" : "icon"}>
      {#if showThumb}
        <!-- alt="" —— 名字已经在 Title 里，读屏器不用念两遍 -->
        <img
          src={thumbSrc}
          alt=""
          loading="lazy"
          onerror={() => (thumbFailed = true)}
        />
      {:else}
        <!--
          灰底 + 图标，图标按文件类型染色（#680 的 B 方案）。

          ⚠️ 底色**不再**是 `EXT_COLOR` 实底 —— 那是 #590 的做法：
          四张卡并排时四块高饱和色块，视觉重量压过文字，看着像标签不像卡片。
          颜色挪到图标上：信息还在（一眼可辨类型），面积从 1600px² 降到几十像素的描边。
        -->
        <span class="file-icon" style:color={color}>
          <Icon />
        </span>
      {/if}
    </Attachment.Media>

    <!--
      ⚠️⚠️ `whitespace-normal` 不能删（#705，2026-11-19 真机）。

      ## 它防的是什么

      `<Attachment.Content>` 是 **`display: block`**，而模板里
      Title 和 Description 之间**天然有一个空白文本节点**（Svelte 模板换行的产物）。

      在普通 `white-space: normal` 下，这个空白被折叠 ⇒ 无害。

      **但输入框里不是 normal。** ProseMirror 给编辑器设了
      `white-space: break-spaces`（让连续空格/换行在编辑时可见），
      它**继承**进卡片内部 ⇒ 那个空白变成一个**真实占位的一行**。

      ## 后果（实测数字）

      | | 气泡 | 输入框（修复前） |
      |---|---|---|
      | content 高 | 35.5 | **53** |
      | 多出来的 | — | **17.5 = 一行 line-height** |
      | 视觉 | 标题+类型紧挨着 | **标题贴顶、类型贴底** |

      本地两个实验都能把高度拉回 35.5：
      · 删掉那个空白文本节点 ⇒ 35.5
      · `white-space: normal` ⇒ 35.5

      ⇒ 这里用 CSS 兜底（而不是只删模板空格）：**将来任何人在 Content 里
      加带空白的子元素都会复发**，而一条 `whitespace-normal` 把整块区域的
      white-space 语义拉回正常。

      ⚠️ 气泡那边本来就是这个值，加了无副作用（实测 58px 不变）。
    -->
    <Attachment.Content class="whitespace-normal">
      <Attachment.Title>{label}</Attachment.Title>
      {#if meta}
        <Attachment.Description>{meta}</Attachment.Description>
      {/if}
    </Attachment.Content>

    {#if interactive}
      <!--
        ⭐ 右侧「打开」按钮（#680）。

        ## 它不是新功能 —— 是可发现性

        点整卡**早就能打开**（`attachCardClick`），但没有任何线索。
        这个按钮做的动作跟点整卡**完全一样**（同一个委托），
        目的只是让「这可以点」这件事**看得见**。

        ## ⚠️ 不要给它写 onClick

        按钮 click 会冒泡到 `data-attachment-card` → `attachCardClick` → 打开。
        自己再调一次 = 打开两个窗口。

        ## ⚠️ z-20 是 shadcn 排好的

        Trigger 是 z-10 铺满整卡，Actions 是 z-20 —— 按钮不会被 Trigger 吃掉。
      -->
      <Attachment.Actions>
        <Attachment.Action
          aria-label={copyState === "copied"
            ? t().fileCard.copied
            : copyState === "failed"
              ? t().fileCard.copyFailed
              : `${t().editor.openFile} ${label}`}
          title={copyState === "copied"
            ? t().fileCard.copied
            : copyState === "failed"
              ? t().fileCard.copyFailed
              : t().editor.openFile}
        >
          <ActionIcon />
        </Attachment.Action>
      </Attachment.Actions>
    {/if}
  </Attachment.Root>
</div>
{/snippet}

<!--
  ⭐ 右键菜单（#1285）—— 挂的是 shadcn 的 `context-menu`（底层 bits-ui）。

  ## 为什么套在组件内部，而不是在 `attachCardClick` 里再挂一个委托

  卡片本来就是 **Svelte 组件**（`mount()` 进来的）。它的右键菜单是个有状态的
  浮层（定位、键盘导航、Esc、焦点归还），手接只会接出一个半成品。

  ## ⚠️ `class="contents"` 不是样式，是**布局约束**

  `ContextMenu.Trigger` 渲染的是一个真 `<div>`。不抹平它，卡片就多一层
  **块级**外壳 ⇒ 一张卡占一整行（跟 `AttachmentCard` 头部「inline-flex 三行
  是布局契约」那条相互印证）。`display: contents` 让这层不生成盒子，
  `contextmenu` 仍然从卡内冒泡到它（命中测试算在子元素的盒子上）。

  ⚠️ 菜单定位用的是**指针坐标**（bits-ui 的 virtualEl），不靠这层盒子的 rect，
  所以 `contents` 不会把菜单定到 (0,0)。

  ## ⚠️ 不传 `menu` 就不渲染菜单

  输入框（卡片是**编辑对象**）、文档阅读面（无 ipc）用的是同一个组件 ——
  那里出现「在文件夹中显示」就是“看着能点、点了没反应”。
-->
{#if menu}
  <ContextMenu.Root>
    <ContextMenu.Trigger class="contents">
      {@render card()}
    </ContextMenu.Trigger>
    <ContextMenu.Content class="min-w-44">
      <ContextMenu.Group>
        <ContextMenu.Item onSelect={() => menu?.onOpen(href)}>
          <ExternalLink />
          {t().fileCard.openWithDefault}
        </ContextMenu.Item>
        <ContextMenu.Item onSelect={() => menu?.onReveal(href)}>
          <FolderOpen />
          {t().fileCard.revealInFolder}
        </ContextMenu.Item>
        <ContextMenu.Item onSelect={() => void copyPath()}>
          <Copy />
          {t().fileCard.copyPath}
        </ContextMenu.Item>
      </ContextMenu.Group>
    </ContextMenu.Content>
  </ContextMenu.Root>
{:else}
  {@render card()}
{/if}

<style>
  /**
   * 外层壳 —— ⚠️ **这三行不是样式，是布局契约**。
   *
   * shadcn 的 `Attachment.Root` 是 `w-fit`（贴合内容），但它自己是个**块级** div。
   * 卡片出现在 markdown 流里（一段文字中间），必须是**行内**的、且不能撑爆容器。
   *
   * | 声明 | 不管会怎样 |
   * |---|---|
   * | `inline-flex` | 块级 ⇒ 一张卡占一整行，四张卡堆成四行（实测过）|
   * | `max-width: 250px` | 长文件名的卡片会撑得比气泡还宽 |
   * | `vertical-align: middle` | 行内元素默认按基线对齐，卡片会比旁边文字高一截 |
   *
   * （这三个值是从旧的 `.lg-att` 搬过来的 —— 不是新拍的，是已经调好的手感。）
   */
  .att-card {
    display: inline-flex;
    align-items: center;
    max-width: 250px;
    vertical-align: middle;
    /* 行内卡片之间留一点气（旧 `.lg-att` 的 `margin: 0 2px`）*/
    margin: 0 var(--sp-1);
  }

  /**
   * 40px 方块里的图标。
   *
   * ⚠️ 只负责尺寸和居中的**兜底** —— 颜色走内联 `style:color`（来自 `EXT_COLOR`），
   * 因为那是**数据不是样式**：主题切了文件类型色不该跟着切。
   *
   * 尺寸让 shadcn 的 `[&_svg:not([class*='size-'])]:size-4` 管（16px），
   * 这里不写死 —— 否则 `size="xs"` 档（28px 方块）里的图标会顶满。
   */
  .file-icon {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
  }

  /* 图片铺满 Media 的方框（shadcn 的 `[&_img]:aspect-square` 已经管了比例） */
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
