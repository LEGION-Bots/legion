<script lang="ts">
  /**
   * 设置 · 开源许可（#1587）
   *
   * 内容 = 随安装包分发的 `licenses/THIRD-PARTY-NOTICES.md`
   * （真相源在仓内 `docs/licenses/THIRD-PARTY-NOTICES.md`，#1586，cargo-about 生成）。
   * 用 `MarkdownBody` 渲染 —— 跟 `AboutSection` 同一条路：**纯展示**，内容不在这里。
   *
   * ## ⭐ 只渲染**截取**的一段，剩下的走「查看更多」（煊 2026-12-16 拍）
   *
   * 这份 md **1 MB / 22,598 行**。整份丢给 `MarkdownBody` 实测要 ~260 ms 首帧、
   * 9,232 个 DOM 节点 —— 太大。
   * ⇒ 这里只渲染 `excerptMarkdown(text, EXCERPT_MAX)` 截出来的开头几节
   * （真文件下 = 标题 + 一句引言 + 版本行 + Rust crates 分布表，480 字符 / 24 行，
   * 见 `$lib/licenses/excerpt`；2026-12-16 砍掉「口径」那一节后从 1,793 字 / 39 行降下来的），
   * 截断时卡片底部给一段「前 N 行 / 全文 M 行」+「查看更多」按钮：
   * 拿 Rust 给的**真实路径**调 `openWithDefault`（系统默认程序打开整份文件）。
   *
   * ## 只在这一节被打开时才读（不在首屏）
   *
   * `SettingsPanel` 用 `{#if}` 切 section ⇒ 本组件只在点开「开源许可」时挂载，
   * `onMount` 才发 `readThirdPartyNotices`。
   *
   * ## 三态：正在读 / 读到了 / 读不到
   *
   * ⚠️ 读不到**必须**说出来（合规相关的一页，不能静默空白）：
   * Rust 的 `Err` 文案里列了找过的路径，原样显示 + 一个「重试」。
   * 读到空串也当读不到 —— 空白页和失败长得一样。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { excerptMarkdown } from "$lib/licenses/excerpt";

  /** 截取预算（字符）。真文件在 6,000 内放得下的最后一条标题边界 = `### Apache License 2.0` 前。 */
  const EXCERPT_MAX = 6000;

  let doc = $state<{ path: string; text: string } | null>(null);
  let error = $state<string | null>(null);
  let loading = $state(true);

  const excerpt = $derived(doc ? excerptMarkdown(doc.text, EXCERPT_MAX) : null);

  async function load(): Promise<void> {
    loading = true;
    error = null;
    try {
      const d = await ipc.call("readThirdPartyNotices", {});
      if (d.text.trim() === "") {
        doc = null;
        error = t().settings.licensesFailedTitle;
      } else {
        doc = d;
      }
    } catch (e) {
      // ⚠️ Tauri 的 `Err(String)` reject 出来的是一个**字符串**（不是 Error）
      doc = null;
      error = String(e);
    } finally {
      loading = false;
    }
  }

  /** 「查看更多」—— 用系统默认程序打开整份清单文件（路径是 Rust 给的真实路径）。 */
  async function openFull(): Promise<void> {
    if (!doc) return;
    try {
      await ipc.call("openWithDefault", { path: doc.path });
    } catch (e) {
      console.error("[openWithDefault] licenses", doc.path, e);
      alert(`${t().editor.openFailed}\n\n${doc.path}`);
    }
  }

  onMount(() => {
    void load();
  });
</script>

<div class="flex flex-col gap-4" data-testid="licenses-section">
  {#if loading}
    <p class="text-sm text-muted-foreground" data-testid="licenses-loading">
      {t().settings.licensesLoading}
    </p>
  {:else if error !== null}
    <Card.Root data-testid="licenses-error">
      <Card.Content class="flex flex-col items-start gap-3 pt-5 text-sm">
        <p class="font-medium text-foreground">{t().settings.licensesFailedTitle}</p>
        <p class="text-muted-foreground">{t().settings.licensesFailedHint}</p>
        <p
          class="w-full rounded-md bg-muted px-3 py-2 text-xs break-all text-muted-foreground"
          data-testid="licenses-error-detail"
        >
          {error}
        </p>
        <Button variant="outline" size="sm" onclick={() => void load()} data-testid="licenses-retry">
          {t().settings.licensesRetry}
        </Button>
      </Card.Content>
    </Card.Root>
  {:else if excerpt}
    <Card.Root data-testid="licenses-card">
      <Card.Content class="pt-5 text-sm">
        <MarkdownBody class="licenses-body" source={excerpt.text} />
      </Card.Content>
      {#if excerpt.truncated}
        <Card.Footer
          class="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4 text-xs text-muted-foreground"
        >
          <p data-testid="licenses-excerpt-note">
            {t().settings.licensesExcerpt(excerpt.shownLines, excerpt.totalLines)}
          </p>
          <Button
            variant="outline"
            size="sm"
            onclick={() => void openFull()}
            data-testid="licenses-open-full"
          >
            {t().settings.licensesMore}
          </Button>
        </Card.Footer>
      {/if}
    </Card.Root>
  {/if}
</div>
