<script lang="ts">
  /**
   * `legion_theme` 的 **dev 调试区**。
   *
   * 表达的是**语义**：agent 调的 `legion_theme(mode)` 和人点三态按钮，
   * 是**同一个实现**（`theme.set`）。
   *
   * ⚠️ 现在直接调 store，是因为 agent→tool 的执行通路还没接
   * （`legion-ides` 适配器不存在）。等接上，换成「agent → 平台 → 前端生效」，
   * **动作本身不变** —— 所以这个调试区将来仍然有用。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES } from "$lib/theme/mode";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import DbgRow from "../DbgRow.svelte";

  let { tool }: { tool: ToolDescriptor; onDone: () => void } = $props();

  const theme = getThemeStore();

  /** agent 模拟调用的回话（纯视图状态） */
  let said = $state("");

  const MODE_NAME: Record<string, string> = {
    auto: "auto",
    light: "light",
    dark: "dark",
  };

  function simulate() {
    const next = THEME_MODES[(THEME_MODES.indexOf(theme.mode) + 1) % THEME_MODES.length];
    theme.set(next);
    said = t().settings.agentSaid(MODE_NAME[next] ?? next);
  }
</script>

<DbgRow>
  <button class="st-dbg-btn" data-testid="simulate-agent" onclick={simulate} title={tool.name}>
    ▶ {t().settings.tryTool}
  </button>
  <span class="st-dbg-hint">{said || t().settings.twoDoors}</span>
</DbgRow>

<style>
  .st-dbg-btn {
    padding: 5px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-size: var(--fs-meta);
    cursor: pointer;
    font-family: inherit;
  }
  .st-dbg-btn:hover {
    background: var(--hover);
  }
  .st-dbg-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
