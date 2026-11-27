<script lang="ts">
  /**
   * ⭐ **纯文本** —— `plainText` 档的 viewer（#918 第 3 步，右栏接 `<pre>`）。
   *
   * ## ⚠️ 为什么要截断（而且必须说出来）
   *
   * `<pre>{text}</pre>` 是把整份文本变成**一个**文本节点。10 MB 的日志
   * 塞进去，浏览器排版就会卡住 —— 用户看到的是「右栏卡死」，不是「文件太大」。
   *
   * 所以超过阈值只渲染前面一段，**并且明确告诉用户截了**。
   * 静默截断比卡死更糟：用户会以为文件就这么多。
   *
   * ⚠️ 阈值是**字符数**不是字节数：决定排版代价的是节点里的字符量。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { clampText, TEXT_RENDER_LIMIT } from "$lib/document/text-view";

  let { text }: { text: string } = $props();

  // 判据在纯函数里（`document/text-view.ts`）：阈值 / 边界 / 截断与否都能单测，
  // 组件这边只负责画。⚠️ 别把 `slice` 搬回来 —— 那等于把判据又埋进模板。
  const view = $derived(clampText(text));
</script>

<div class="wrap">
  {#if view.truncated}
    <p class="warn" data-testid="plain-text-truncated">
      {t().viewer.textTruncated(text.length, TEXT_RENDER_LIMIT)}
    </p>
  {/if}
  <pre data-testid="plain-text-view">{view.shown}</pre>
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
  }

  .wrap pre {
    /* ⚠️ 纸外不留 margin（2026-11-27）：纸到栏边的距离只有一处来源 ——
       `DocApp.svelte` 的 `.stage[data-paper]` padding。原来这里是
       `margin: var(--sp-4) 0`，只往上下加 ⇒ 上下比左右粗。具体理由见
       `MarkdownView.svelte` 的 `.md` 那段注释（两档同一个问题）。 */
    margin: 0;
    /* ⚠️ 不能写 `flex: 1`：那就拉成整栏高，纸的上边缘和下边缘都看不见了 */
    width: 100%;
    /* 纸宽跟 md 对齐：两档都是「一页文本」，都不设固定版心、都跟容器走。
       ⚠️ 横向边距不在这里写 —— 唯一一处是 `DocApp.svelte` 的 `.stage[data-paper]`
       padding（#1023 同日：固定版心 640 改成固定外边距）。 */
    padding: var(--sp-5);
    /* ⭐ 纸面：跟 md 的 `.md` 同一对声明（`app.css` 里 `--doc-sheet` 上方写了分工） */
    background: var(--doc-sheet);
    box-shadow: 0 4px 18px var(--doc-shadow);
    /* token-exempt: 文本文件的行宽由内容决定，别让 flex 把它压成一列 */
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    line-height: 1.5;
    color: var(--text-1);
    /* ⚠️ `pre` 默认 `white-space: pre` 不换行 ⇒ 一行长日志会把容器撑出横向滚动条，
       而这里要的是「能看到整段」。`pre-wrap` 保留空白与换行，同时允许折行。 */
    white-space: pre-wrap;
    word-break: break-word;
  }

  .warn {
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    font-size: var(--fs-meta);
    color: var(--info);
    border-bottom: 1px solid var(--border-soft);
  }
</style>
