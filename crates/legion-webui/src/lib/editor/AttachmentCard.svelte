<script lang="ts" module>
  /**
   * 附件卡的**唯一渲染实现**（#558）—— 输入框和气泡共用。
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
</script>

<script lang="ts">
  import * as Attachment from "$lib/components/ui/attachment/index.js";
  import { assetUrl } from "$lib/ipc";
  import { EXT_COLOR, baseName, extOf, isImagePath } from "$lib/editor/attachment-meta";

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
  }: {
    name?: string;
    href?: string;
    size?: string;
    attachmentSize?: "default" | "sm" | "xs";
    orientation?: "horizontal" | "vertical";
  } = $props();

  const ext = $derived(extOf(name || href));
  const color = $derived(EXT_COLOR[ext] ?? "#8b8b90");
  const isImage = $derived(isImagePath(href || name));
  const label = $derived(name || baseName(href) || "—");

  /**
   * 缩略图加载失败 ⇒ 退化成文字角标。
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
<div
  data-attachment-card=""
  data-href={href}
  data-preview-src={showThumb ? thumbSrc : undefined}
  title={href}
  class="att-card"
>
  <Attachment.Root
    state={thumbFailed ? "error" : "done"}
    size={attachmentSize}
    {orientation}
    class="max-w-full"
  >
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
        <!-- 格式角标：文字，不是图标 —— 它承载的是「这是什么类型的文件」这条信息，
             换成通用文件图标就把这条信息丢了 -->
        <span class="ext-badge" style:background={color}>
          {(ext.slice(0, 4) || "FILE").toUpperCase()}
        </span>
      {/if}
    </Attachment.Media>

    <Attachment.Content>
      <Attachment.Title>{label}</Attachment.Title>
      {#if size}
        <Attachment.Description>{size}</Attachment.Description>
      {/if}
    </Attachment.Content>
  </Attachment.Root>
</div>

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
   * 格式角标（`PDF` / `PNG` / …）。
   *
   * ⚠️ 这里**必须写死 px/flex**，不能用 shadcn 的图标尺寸规则 ——
   * 那个靠 `svg` 选择器算尺寸，而这里是**文字**。
   */
  .ext-badge {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    font-size: 9px;
    font-weight: 600;
    letter-spacing: 0.02em;
    /* 彩色实底上的文字 —— 走 `--on-solid`（两套主题下都是白字）*/
    color: var(--on-solid);
    /*
     * 没它的话，白字压在灰角标（`#8b8b90`）上对比度只有 2.6:1，读不动。
     *
     * 角标底色来自 `EXT_COLOR`（文件类型色）—— **数据不是样式**，主题切了
     * 它不该跟着切。既然底色不跟主题走，它上面的投影也不该跟主题走
     * （浅色主题下用浅投影 = 等于没有）。
     */
    /* token-exempt: 彩色实底上的投影，跟主题无关（理由见上）*/
    text-shadow: 0 1px 1px rgb(0 0 0 / 0.35);
  }

  /* 图片铺满 Media 的方框（shadcn 的 `[&_img]:aspect-square` 已经管了比例） */
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
