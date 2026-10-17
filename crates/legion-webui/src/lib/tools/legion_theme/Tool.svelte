<script lang="ts">
  /**
   * `legion_theme` 的 Tool 组件。
   *
   * ## 形状（煊的设计）
   *
   * 一个 tool 一个文件，内部用 `<ToolCard>` 的槽：
   * - `setting` —— 这个工具的**配置控件**（主题切三态，那是"配置"）
   * - `debugPanel` —— 这个工具的**调试操作**（模拟 agent 调用）
   *
   * ⚠️ **这里不判断 dev/prod** —— `ToolCard` 负责。
   *    所以你在这个文件里写 debugPanel 时，不用担心它会不会漏进生产包。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES, type ThemeMode } from "$lib/theme/mode";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import ToolCard from "../ToolCard.svelte";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();

  const theme = getThemeStore();

  /** agent 模拟调用的回话（纯视图状态） */
  let said = $state("");

  const MODE_NAME: Record<ThemeMode, () => string> = {
    auto: () => t().settings.themeAuto,
    light: () => t().settings.themeLight,
    dark: () => t().settings.themeDark,
  };

  /**
   * ⭐ **这个工具的配置控件** —— 三态切换。
   *
   * 人点这里 = 改 `legion_theme` 的当前值；
   * agent 调 `legion_theme({mode})` = 改同一个值。
   * 两个入口，一个实现（`theme.set`）。
   */
  function setMode(m: ThemeMode) {
    theme.set(m);
  }

  /** 模拟 agent 调 `legion_theme()` —— 轮着切下一个模式 */
  function simulate() {
    const next = THEME_MODES[(THEME_MODES.indexOf(theme.mode) + 1) % THEME_MODES.length];
    theme.set(next);
    said = t().settings.agentSaid(MODE_NAME[next]());
  }
</script>

<ToolCard {tool} {onDone}>
  {#snippet setting()}
    <div class="th-modes">
      {#each THEME_MODES as m (m)}
        <button
          class="th-mode"
          class:on={theme.mode === m}
          onclick={() => setMode(m)}
        >{MODE_NAME[m]()}</button>
      {/each}
    </div>
  {/snippet}

  {#snippet debugPanel()}
    <button class="th-btn" data-testid="simulate-agent" onclick={simulate}>
      ▶ {t().settings.tryTool}
    </button>
    <span class="th-hint">{said || t().settings.twoDoors}</span>
  {/snippet}
</ToolCard>

<style>
  .th-modes {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-sm);
    background: var(--sunken);
    border: 1px solid var(--border);
  }
  .th-mode {
    padding: 3px 11px;
    border: 0;
    border-radius: calc(var(--r-sm) - 2px);
    background: transparent;
    color: var(--text-3);
    font-size: var(--fs-meta);
    font-family: inherit;
    cursor: pointer;
  }
  .th-mode.on {
    background: var(--pane);
    color: var(--text-1);
    box-shadow: var(--shadow-seg);
  }
  .th-btn {
    padding: 5px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-size: var(--fs-meta);
    cursor: pointer;
    font-family: inherit;
  }
  .th-btn:hover {
    background: var(--hover);
  }
  .th-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
