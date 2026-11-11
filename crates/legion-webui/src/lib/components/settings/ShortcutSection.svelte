<script lang="ts">
  /**
   * 设置 · 快捷键 —— 从 `SettingsPanel.svelte` 抽出来的（2026-11-11，#386）。
   *
   * 两块语义不同：
   *   ① 回车发送方式四选一（输入框行为偏好）
   *   ② 命令键位（真的可配，`HotkeyPanel`）
   *
   * ⚠️ `HotkeyPanel` 还是老组件（有自己的 scoped CSS），这批没动它。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getSubmitModeStore } from "$lib/editor/submit-mode.svelte";
  import { SUBMIT_MODE_ORDER, type SubmitMode } from "$lib/editor/enter";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import HotkeyPanel from "$lib/components/HotkeyPanel.svelte";

  const submitMode = getSubmitModeStore();

  /**
   * 卡片上那个键位符号 —— 为什么用符号不用 A/B/C/D：
   * 这一栏是**键位设置**，用户扫一眼就该知道「这档要按什么」。
   *
   * ⚠️ `↵` vs `⏎`：前者表示「回车动作」（发送/双击），后者表示「回车换行」,
   *    让「只换行」那档一眼可辨。
   */
  function submitKey(m: SubmitMode): string {
    return m === "send" ? "↵"
      : m === "cmd-enter" ? "⌘↵"
      : m === "double-enter" ? "↵↵"
      : "⏎";
  }

  function submitLabel(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? s0.submitModeSend
      : m === "cmd-enter" ? s0.submitModeCmdEnter
      : m === "double-enter" ? s0.submitModeDoubleEnter
      : s0.submitModeNewline;
  }

  function submitHintText(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? s0.submitModeSendHint
      : m === "cmd-enter" ? s0.submitModeCmdEnterHint
      : m === "double-enter" ? s0.submitModeDoubleEnterHint
      : s0.submitModeNewlineHint;
  }
</script>

<section class="flex flex-col gap-6">
  <header class="flex flex-col gap-1">
    <h2 class="text-base font-semibold">{t().settings.navShortcut}</h2>
    <p class="text-muted-foreground text-sm">{t().settings.shortcutSub}</p>
  </header>

  <div class="flex flex-col gap-3" data-testid="submit-mode-row">
    <div class="flex flex-col gap-0.5">
      <span class="text-sm">{t().settings.submitMode}</span>
      <span class="text-muted-foreground text-xs">{t().settings.submitModeHint}</span>
    </div>

    <!-- 没有 on/off 开关，跟上面那四张卡的规则一样：不是可选关闭的，永远有一档选中 -->
    <div class="grid grid-cols-4 gap-2">
      {#each SUBMIT_MODE_ORDER as m (m)}
        <button
          type="button"
          data-submit-mode={m}
          onclick={() => submitMode.set(m)}
          class="flex flex-col gap-2 rounded-lg border p-3 text-left transition-colors
                 {submitMode.value === m
            ? 'border-primary bg-card'
            : 'bg-muted/40 hover:border-border border-transparent'}"
        >
          <div class="flex items-center gap-1.5">
            <b class="text-xs font-semibold">{submitKey(m)}</b>
            <span class="text-muted-foreground truncate text-xs">{submitLabel(m)}</span>
          </div>
          <div class="text-foreground/80 text-xs">{submitHintText(m)}</div>
        </button>
      {/each}
    </div>
  </div>

  <Separator />

  <!-- ⭐ 命令键位（#304 基建）—— 在「回车发送方式」**下面**，两块语义不同：
       上面是输入框行为偏好，这里是真正可配的键位。

       ⚠️ `HotkeyPanel` 是独立组件，**这批没动它**（还有自己的 scoped CSS）。
          #386 的下一步：它内部也要换成 shadcn。 -->
  <HotkeyPanel />
</section>
