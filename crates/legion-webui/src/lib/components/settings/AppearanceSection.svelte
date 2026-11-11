<script lang="ts">
  /**
   * 设置 · 外观 —— 从 `SettingsPanel.svelte` 抽出来的（2026-11-11，#386）。
   *
   * 主题三态 + 正文出现动画四选一。两个都是**必选**，没有开关（煊 2026-11-09 拍）。
   *
   * ⚠️ 动画 class（`enter-fade` 等）住在 `src/lib/markdown/bubble.css`，
   *    不在组件里 —— 所以这里可以零 scoped CSS 而动效照跑。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES, type ThemeMode } from "$lib/theme/mode";
  import { enterAnimationClass, ENTER_ANIMATION_META, type EnterAnimation } from "$lib/appearance/enter";
  import { getEnterAnimationStore } from "$lib/appearance/enter.svelte";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";

  const theme = getThemeStore();
  const enterAnim = getEnterAnimationStore();

  /** 三态的人类可读名 */
  function modeName(m: ThemeMode): string {
    return m === "auto" ? t().settings.themeAuto : m === "light" ? t().settings.themeLight : t().settings.themeDark;
  }

  /** 动画方案的副标题（A/B/C/D）。字母是稳定标识，副标题只描述观感。 */
  function enterLabel(id: EnterAnimation): string {
    const s0 = t().settings;
    return id === "a" ? s0.enterAnimA
      : id === "b" ? s0.enterAnimB
      : id === "c" ? s0.enterAnimC
      : s0.enterAnimD;
  }

  /** 示例文字的 class —— 和真实正文用同一套 CSS（`bubble.css` 里 `.md-body.enter-*`） */
  function enterSampleClass(id: EnterAnimation): string {
    return enterAnimationClass(id).join(" ");
  }

  /**
   * 重播一次动画（悬停 / 点击时）。
   *
   * ⚠️ CSS 动画**不会自己重播** —— 同一个 class 已在元素上时再加是 no-op。
   *    必须 remove → 强制 reflow → add。那个 `void el.offsetWidth` 是**故意的**：
   *    读一次布局属性会强制同步 reflow，浏览器才认得「这是一次新的动画」。
   *    删了它连点同一个卡片就不动了。
   */
  function replayEnter(id: EnterAnimation): void {
    const el = document.querySelector(`[data-testid="enter-anim-row"] [data-enter="${id}"] [data-enter-sample]`);
    if (!(el instanceof HTMLElement)) return;
    const cls = enterAnimationClass(id);
    el.classList.remove(...cls);
    void el.offsetWidth;
    el.classList.add(...cls);
  }
</script>

<section class="flex flex-col gap-6">
  <header class="flex flex-col gap-1">
    <h2 class="text-base font-semibold">{t().settings.navAppearance}</h2>
    <p class="text-muted-foreground text-sm">{t().settings.appearanceSub}</p>
  </header>

  <div class="flex items-center justify-between gap-6">
    <div class="flex min-w-0 flex-col gap-0.5">
      <span class="text-sm">{t().settings.themeMode}</span>
      <span class="text-muted-foreground text-xs">{t().settings.themeAutoHint}</span>
    </div>
    <ToggleGroup.Root
      type="single"
      value={theme.mode}
      onValueChange={(v) => v && theme.set(v as ThemeMode)}
      variant="outline"
      size="sm"
      data-testid="theme-seg"
    >
      {#each THEME_MODES as m (m)}
        <ToggleGroup.Item value={m} data-mode={m}>{modeName(m)}</ToggleGroup.Item>
      {/each}
    </ToggleGroup.Root>
  </div>

  <Separator />

  <!--
    ⭐ 正文出现动画（issue 265）

    **卡片本身就是预览** —— 悬停/点击时卡片里那行示例文字播一次动画。
    没有单独预览框、没有播放按钮（煊 2026-11-09：不要占太多空间，简约点）。

    ⚠️ **没有「启用」开关**（煊同日拍）：这个效果不是可以关闭的，
       而是默认就得选一个的。这一刀消掉了「关掉 vs 选中」那整类冲突。

    ⚠️ 动画 class（`enter-fade` 等）来自 `src/lib/markdown/bubble.css`，
       **不在这里的 scoped CSS 里** —— 所以这个文件可以删光样式，
       动效照样工作。
  -->
  <div class="flex flex-col gap-3" data-testid="enter-anim-row">
    <div class="flex flex-col gap-0.5">
      <span class="text-sm">{t().settings.enterAnim}</span>
      <span class="text-muted-foreground text-xs">{t().settings.enterAnimHint}</span>
    </div>

    <div class="grid grid-cols-4 gap-2">
      {#each ENTER_ANIMATION_META as m (m.id)}
        <button
          type="button"
          data-enter={m.id}
          onclick={() => enterAnim.set(m.id)}
          onmouseenter={() => replayEnter(m.id)}
          class="flex flex-col gap-2 rounded-lg border p-3 text-left transition-colors
                 {enterAnim.value === m.id
            ? 'border-primary bg-card'
            : 'bg-muted/40 hover:border-border border-transparent'}"
        >
          <div class="flex items-center gap-1.5">
            <b class="text-xs font-semibold">{m.letter}</b>
            <span class="text-muted-foreground truncate text-xs">{enterLabel(m.id)}</span>
          </div>
          <div class="text-foreground/80 overflow-hidden text-xs">
            <p data-enter-sample class={enterSampleClass(m.id)}>{t().settings.enterAnimSample}</p>
          </div>
        </button>
      {/each}
    </div>
  </div>
</section>
