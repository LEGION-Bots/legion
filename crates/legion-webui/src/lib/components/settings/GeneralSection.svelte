<script lang="ts">
  /**
   * 设置 · 通用（#155）—— 第一项是**在场感知阈值**。
   *
   * ## ⚠️ 这一节是什么、不是什么
   *
   * | 是 | 不是 |
   * |---|---|
   * | 「没有更好归属 **且** 影响全局」 | 「不好分类的都塞这」 |
   *
   * 它天生是垃圾桶倾向的分类法 —— 半年后没人敢删里面的东西。
   * **往里加东西之前先问：有没有更该去的地方？** 没有再加。
   *
   * ## ⭐ 为什么这里必须有一条「自检行」
   *
   * 在场感知的 UI 是「**沉默即正常**」：在场时 badge 不显示、菜单没勾。
   * 那意味着**它坏了你也看不出来**（badge 永远不亮 = 跟「你一直在」长得一样）。
   *
   * ⇒ 这一行是唯一能看出「它还活着」的地方：
   * 当前状态 + 最后操作多久前 + 阈值多少。成本几乎为零。
   *
   * ## ⚠️ 阈值为什么是离散档位而不是滑块
   *
   * 见 `$lib/presence/format.ts` 的 `THRESHOLD_PRESETS`：
   * 精度无意义、档位自带合法性、能一眼看出可选范围。
   * ⚠️ 而且第一档 **10 秒**是**验收必需** —— 否则要等 10 分钟才看得到「离开」。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { getUserPresenceStore } from "$lib/presence/user-presence.svelte";
  import { formatDuration, THRESHOLD_PRESETS, thresholdIndex } from "$lib/presence/format";

  const presence = getUserPresenceStore();

  /** 把 `{ value, unit }` 变成当前语言的说法。 */
  function durationText(secs: number): string {
    const { value, unit } = formatDuration(secs);
    const s0 = t().settings;
    if (unit === "m") {
      return s0.presenceIdleMinutes.replace("{n}", String(value));
    }
    // ⚠️ 秒有两种说法：档位用简称（`10 秒`），自检行用「X 前」的短单位。
    //    这里给档位用 —— 自检行走 `presenceDetailIdle`。
    return s0.presenceIdleSecondsOnly.replace("{n}", String(value));
  }

  /** 当前状态名（「在场 / 离开 / 还不知道」）。 */
  function stateText(): string {
    const s0 = t().settings;
    const p = presence.view.presence;
    if (p === "present") return s0.presenceStatePresent;
    if (p === "away") return s0.presenceStateAway;
    return s0.presenceStateUnknown;
  }

  /** 自检行的后半截 —— 「凭什么」。 */
  function detailText(): string {
    const s0 = t().settings;
    const v = presence.view;
    if (v.presence === "unknown") return s0.presenceDetailNoSignal;
    if (v.manual) return s0.presenceDetailManual;
    if (v.idleSecs === null) return s0.presenceDetailNoSignal;
    return s0.presenceDetailIdle.replace("{n}", durationText(v.idleSecs));
  }

  /** 自检行完整文案。 */
  function selfCheckText(): string {
    const s0 = t().settings;
    return s0.presenceSelfCheck
      .replace("{state}", stateText())
      .replace("{detail}", detailText());
  }

  /** 改阈值 —— 返回值是**钳制后**的真值，直接用它回写显示。 */
  async function pick(secs: number): Promise<void> {
    await presence.setThreshold(secs);
  }
</script>

<section class="flex flex-col gap-5" data-testid="general-section">
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="presence-threshold-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.presenceSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.presenceSectionHint}</span>
      </div>

      <div class="flex flex-col gap-2">
        <span class="text-muted-foreground text-xs">{t().settings.presenceIdleLabel}</span>
        <!--
          ⚠️ `spacing={2}` 必须传 —— 同 `ShortcutSection` 那条：默认 0 会走连体分段样式。
          ⚠️ `grid-cols-3`（两行三列）而不是六列：六列每格宽度不够放「30 分钟」，
             中文会被截断。
        -->
        <ToggleGroup.Root
          type="single"
          value={THRESHOLD_PRESETS[thresholdIndex(presence.view.thresholdSecs)] !== undefined
            ? String(presence.view.thresholdSecs)
            : ""}
          onValueChange={(v) => v && void pick(Number(v))}
          spacing={2}
          class="grid w-full grid-cols-3 gap-2.5 rounded-none"
          data-testid="presence-threshold-cards"
        >
          {#each THRESHOLD_PRESETS as secs (secs)}
            <ToggleGroup.Item
              value={String(secs)}
              data-threshold-secs={secs}
              class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
            >
              <span class="text-[12px] font-medium whitespace-normal">{durationText(secs)}</span>
            </ToggleGroup.Item>
          {/each}
        </ToggleGroup.Root>
      </div>

      <!--
        ⭐ 自检行 —— 「沉默即正常」的 UI 唯一能看出它在工作的地方。

        ⚠️ 它读的是**同一份** `presence.view`（跟 badge 同一个 store 单例），
           所以这里显示什么、agent 那边收到什么，是同一件事的两种呈现。
      -->
      <div
        class="text-muted-foreground border-t pt-3 text-[11.5px] leading-snug"
        data-testid="presence-self-check"
      >
        {selfCheckText()}
      </div>
    </Card.Content>
  </Card.Root>
</section>
