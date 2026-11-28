<script lang="ts">
  /**
   * ⭐ **代码视图** —— `code` 档的 viewer（2026-11-28，右栏文档 app 的第六个住户）。
   *
   * ## 它是什么（以及刻意不是什么）
   *
   * 「把一份源码文件看清楚」：行号、语法着色、不折行（横滚）。
   *
   * | 有 | 没有（**定案不做**） |
   * |---|---|
   * | 行号槽（横向滚动时钉住） | 目录树 / 打开别的文件 |
   * | 语法着色（跟 md 代码块**同一套**配色） | 跳转定义 / 搜索 / 折叠 |
   * | 长行横滚，不折行 | 编辑（这是只读视图） |
   * | 大了说清楚（截断 / 不着色） | 自己造一个 IDE |
   *
   * 用户 2026-11-28 原话：**「浏览一个仓库很麻烦的，等于自己开发一个 ide 编辑器了。
   * 真要做到这个份上我们也是通过支持 show diff 方式展示 diff，而不是展示整个仓库。」**
   * ⇒ 「浏览仓库」不是缺口，是**定案不做**。要看跨文件差异就 show 一份 `.diff`
   *   （这个组件已经认 `.diff` / `.patch`，走 diff 着色）。
   *
   * ## 两个判据都不在这里
   *
   * | 判据 | 在哪 | 为什么 |
   * |---|---|---|
   * | 是不是代码 | Rust `document/viewers.rs` 的 `TABLE` | agent 调 `show` 不经过前端 |
   * | 切多少行 / 要不要着色 | `$lib/code/code-view.ts`（纯函数，有单测） | 阈值和边界该能被单测 |
   *
   * 这里只负责画：把切好的文本交给 hljs，再摆成「行号 + 代码」两列。
   *
   * ## ⚠️ 行号槽怎么跟代码对齐
   *
   * 两列都是 `<pre>`，**字号 / 行高 / 上下 padding 必须完全一致** —— 差 1px 就是
   * 整体错行。真实对齐没有别的办法：代码这边不折行（`white-space: pre`），
   * 所以「源码一行 = 屏幕上的一行」，行号按同样的行高排就一一对上。
   *
   * `position: sticky; left: 0`：横向滚到右边时行号还钉在左边（否则滚一下就没了）。
   * 底色必须**不透明** —— 透明的行号槽会让代码从它底下穿过去。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { highlightToHtml, languageOfPath } from "$lib/code/hljs";
  import { CODE_LINE_LIMIT, sliceLines, shouldHighlight } from "$lib/code/code-view";
  import "$lib/markdown/bubble.css";

  /**
   * ⚠️ `text` 由注册表那档的 `load` 读好传进来（这档不自己读文件）。
   * `path` 用来算语言 —— 只读它的后缀，不读内容。
   */
  let { text, path }: { text: string; path: string } = $props();

  const slice = $derived(sliceLines(text));
  const lang = $derived(languageOfPath(path));
  /** `null` = 走降级：**内容照常显示，只是没有颜色** */
  const highlighted = $derived(
    shouldHighlight(slice.shown) ? highlightToHtml(slice.shown, lang) : null,
  );
  /** 行号槽 —— 行数由切片给，不在这里重新数一遍（数法要跟切片一致） */
  const numbers = $derived(
    Array.from({ length: slice.shownLines }, (_, i) => i + 1).join("\n"),
  );
  /** 太大了所以没着色（跟「这个语言我们不认识」是两件事，说法不同） */
  const tooLarge = $derived(!shouldHighlight(slice.shown));
</script>

<div class="wrap code-view" data-testid="code-view" data-lang={lang || "unknown"}>
  {#if slice.truncated}
    <p class="warn" data-testid="code-truncated">
      {t().viewer.codeTruncated(slice.totalLines, CODE_LINE_LIMIT)}
    </p>
  {/if}
  {#if highlighted === null && slice.shown.trim() !== ""}
    <p class="warn" data-testid="code-not-highlighted">
      {tooLarge ? t().viewer.codeTooLargeToHighlight : t().viewer.codeNoHighlighter}
    </p>
  {/if}

  <div class="scroll">
    <div class="grid">
      <!-- 行号是给眼睛定位用的，读屏读它纯属噪音 -->
      <pre class="gutter" aria-hidden="true">{numbers}</pre>
      <!--
        ⚠️ 有高亮时走 `{@html}`（hljs 的产出自带转义），没有时走 `{slice.shown}`
        （Svelte 自动转义）—— 两条路都**不丢内容**，只是颜色有无。
      -->
      <pre class="code"><code class="hljs">{#if highlighted !== null}{@html highlighted}{:else}{slice.shown}{/if}</code></pre>
    </div>
  </div>
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .warn {
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    font-size: var(--fs-meta);
    color: var(--info);
    border-bottom: 1px solid var(--border-soft);
  }

  /*
   * 滚动容器。纸面 / 阴影跟 `PlainTextView` 同一对声明 —— 这两档都是「一页文本」，
   * 纸到栏边的距离仍然只由 `DocApp.svelte` 的 `.stage[data-paper]` padding 提供。
   */
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    background: var(--doc-sheet);
    box-shadow: 0 4px 18px var(--doc-shadow);
  }

  /* 两列：行号 / 代码。`min-width: max-content` ⇒ 长行把整块撑宽（横向滚），
     而不是把代码压成一列。 */
  .grid {
    display: flex;
    align-items: flex-start;
    min-width: max-content;
  }

  .gutter,
  .code {
    /* ⚠️ 这两组值必须**完全一样**（字号 / 行高 / 上下 padding）—— 差一点就整体错行 */
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    line-height: var(--lh-tight);
    margin: 0;
    /* ⚠️ 不能折行：折了之后「源码一行」变成「屏幕几行」，行号就全错位 */
    white-space: pre;
  }

  .gutter {
    /* 横向滚到右边时钉住（否则滚一下就看不见行号了） */
    position: sticky;
    left: 0;
    padding: var(--sp-5) var(--sp-3) var(--sp-5) var(--sp-4);
    text-align: right;
    color: var(--text-4);
    /* ⚠️ 必须不透明 —— 透明的话代码会从行号底下穿过去 */
    background: var(--doc-sheet);
    border-right: 1px solid var(--border-soft);
    /* 行号不该能被选中/复制进剪贴板（复制代码时混进数字最难查） */
    user-select: none;
  }

  .code {
    padding: var(--sp-5) var(--sp-4);
    color: var(--text-1);
    /* tab 按 4 格显示；浏览器默认 8 格，会显得像「乱缩进」 */
    tab-size: 4;
  }
</style>
