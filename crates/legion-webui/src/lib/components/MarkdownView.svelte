<script lang="ts">
  /**
   * ⭐ **Markdown 渲染**（`legion_show` 的 md 那一支）。
   *
   * ## 为什么需要我们自己渲染（2026-10-18 实测）
   *
   * `edge --app file:///x.md` ⇒ **Edge 显示原始 markdown 源码**
   * （`# 标题`、`**粗体**` 原样躺在等宽字体里）。
   * 浏览器只认它内置支持的类型，Markdown 不在其中。
   *
   * ## ⚠️ 安全
   *
   * `marked` **不做 sanitize** —— 它会原样输出 HTML。
   * 这里**不引 DOMPurify**，理由：
   * · 渲染的是**用户自己指定的本地文件**（不是外来内容）
   * · 而且 viewer 运行在**我们自己的 server** 上（token 保护），不是公共页面
   * ⇒ 攻击面是"用户自己写了个恶意 md 然后打开它"，没有意义。
   *
   * ⚠️ 但**如果将来渲染网络来源的 markdown，必须先 sanitize**（这条要记住）。
   */
  import { marked } from "marked";

  let { source }: { source: string } = $props();

  // marked 的 parse 在 v12+ 是同步的（返回 string）；兜底处理 Promise 形态
  const html = $derived(
    (() => {
      const out = marked.parse(source, { async: false });
      return typeof out === "string" ? out : "";
    })(),
  );
</script>

<!-- ⚠️ {@html}：内容来自用户自己的文件，见上方「安全」说明 -->
<article class="md">{@html html}</article>

<style>
  /* 前缀 md- 避免撞车；颜色走 token */
  .md {
    max-width: 820px;
    margin: 0 auto;
    padding: 40px 32px 120px;
    color: var(--text-primary);
    font-size: 15px;
    line-height: 1.78;
    word-wrap: break-word;
  }

  .md :global(h1) {
    font-size: 26px;
    font-weight: 650;
    margin: 32px 0 16px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--border-subtle);
  }
  .md :global(h2) {
    font-size: 21px;
    font-weight: 620;
    margin: 28px 0 12px;
  }
  .md :global(h3) {
    font-size: 17px;
    font-weight: 600;
    margin: 22px 0 10px;
  }
  .md :global(h1:first-child),
  .md :global(h2:first-child) {
    margin-top: 0;
  }

  .md :global(p) {
    margin: 0 0 14px;
  }
  .md :global(ul),
  .md :global(ol) {
    margin: 0 0 14px;
    padding-left: 26px;
  }
  .md :global(li) {
    margin: 4px 0;
  }

  .md :global(code) {
    font-family: ui-monospace, Menlo, monospace;
    font-size: 13px;
    background: var(--surface-sunken);
    padding: 2px 5px;
    border-radius: 4px;
  }
  .md :global(pre) {
    background: var(--surface-sunken);
    border: 1px solid var(--border-subtle);
    border-radius: 8px;
    padding: 14px 16px;
    overflow-x: auto;
    margin: 0 0 16px;
  }
  .md :global(pre code) {
    background: none;
    padding: 0;
    font-size: 12.5px;
    line-height: 1.6;
  }

  .md :global(blockquote) {
    margin: 0 0 14px;
    padding: 2px 0 2px 16px;
    border-left: 3px solid var(--border-strong);
    color: var(--text-secondary);
  }

  .md :global(table) {
    border-collapse: collapse;
    margin: 0 0 16px;
    font-size: 13.5px;
  }
  .md :global(th),
  .md :global(td) {
    border: 1px solid var(--border-subtle);
    padding: 7px 12px;
    text-align: left;
  }
  .md :global(th) {
    background: var(--surface-sunken);
    font-weight: 600;
  }

  .md :global(img) {
    max-width: 100%;
    border-radius: 6px;
  }

  .md :global(a) {
    color: var(--accent);
    text-decoration: none;
  }
  .md :global(a:hover) {
    text-decoration: underline;
  }

  .md :global(hr) {
    border: none;
    border-top: 1px solid var(--border-subtle);
    margin: 28px 0;
  }
</style>
