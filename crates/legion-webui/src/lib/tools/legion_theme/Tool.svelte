<script lang="ts">
  /**
   * `legion_theme` 的 Tool 组件。
   *
   * ## 形状（煊的设计）
   *
   * 一个 tool 一个文件，内部用 `<ToolCard>` 的槽。
   *
   * ## ⚠️ 2026-11-12：`setting` 槽删了
   *
   * 原来这里有个「自动 / 浅色 / 深色」的三态切换，挂在 `setting` 槽上。
   * 它确实是一份**真配置**，但现在有**两个问题**：
   *
   * 1. **重复**：设置 →「外观」页已经有三张主题预览卡（`AppearanceSection`），
   *    那张卡里**就是那个主题的缩略**，比三个文字按钮清楚得多。
   *    两个入口改同一个值（`theme.set`）虽然实现一致，但**呈现**是两份 ——
   *    用户会问「这两个是同一个东西吗」。
   * 2. **位置错**：这一页的判据是「平台给了 agent 什么能力」。
   *    主题能力在这里只需**被看见**，改它去外观页。
   *
   * ⇒ 只保留 `debugPanel`（模拟 agent 调用）—— 那是调试，属于这里。
   *
   * ⚠️ **这里不判断 dev/prod** —— `ToolCard` 负责。
   *    所以你在这个文件里写 debugPanel 时，不用担心它会不会漏进生产包。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES, type ThemeMode } from "$lib/theme/mode";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import ToolCard from "../ToolCard.svelte";
  import { Button } from "$lib/components/ui/button/index.js";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();

  const theme = getThemeStore();

  /** agent 模拟调用的回话（纯视图状态） */
  let said = $state("");

  const MODE_NAME: Record<ThemeMode, () => string> = {
    auto: () => t().settings.themeAuto,
    light: () => t().settings.themeLight,
    dark: () => t().settings.themeDark,
  };

  /** 模拟 agent 调 `legion_theme()` —— 轮着切下一个模式 */
  function simulate() {
    const next = THEME_MODES[(THEME_MODES.indexOf(theme.mode) + 1) % THEME_MODES.length];
    theme.set(next);
    said = t().settings.agentSaid(MODE_NAME[next]());
  }
</script>

<ToolCard {tool} {onDone}>
  {#snippet debugPanel()}
    <Button size="xs" variant="outline" data-testid="simulate-agent" onclick={simulate}>
      ▶ {t().settings.tryTool}
    </Button>
    <span class="text-muted-foreground text-xs">{said || t().settings.twoDoors}</span>
  {/snippet}
</ToolCard>
