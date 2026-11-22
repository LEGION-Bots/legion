<script lang="ts">
  /**
   * 设置 · 外观 —— **2026-11-12 重做（#410 第 2 节）**。
   *
   * ## 只做形态，不加新设置项（煊 2026-11-12 拍）
   *
   * > 「a 就这两项。。以后还会加的。 到时候就丰富了」
   *
   * ⇒ 现在只有主题模式 + 正文出现动画两块。**刻意没有加**字号 / 界面密度 /
   *   气泡圆角那些 —— 那是产品决定，等煊想清楚了往里加。
   *   骨架（Card + 20px 节奏）容得下新项，加了不用重排。
   *
   * ## 改了什么
   *
   * | | 改前 | 改后 |
   * |---|---|---|
   * | 主题模式 | 一行文字 + 右侧分段按钮 | **三张卡，每张自己是那个主题的缩略** |
   * | 正文出现动画 | 四张裸 `<button>` 卡片 | 同样四张，但改用 `ToggleGroup.Item` 承载 |
   *
   * ⚠️ 动画那块**形态没变** —— 煊 2026-11-09 定的「卡片即预览」本来就对
   *    （卡片里那行示例文字自己播动画，悬停/点击再播一次）。
   *    这次换 `ToggleGroup.Item` 是为了**清掉裸 `<button>` 的债**
   *    （`check:tokens` 一直在报那两个），顺带拿到方向键切换的键盘支持。
   *
   * ## 两个都是必选，没有「关闭」（煊 2026-11-09）
   *
   * 主题三态必选其一；动画四选一必选其一。界面上不出现任何开关 ——
   * 这一刀消掉了「关掉 vs 选中」那整类冲突。
   */
  import {
    getLocaleChoice,
    getSystemResolved,
    LOCALES,
    LOCALE_SYSTEM,
    type LocaleChoice,
    t,
  } from "$lib/i18n/index.svelte";
  import { getLocalePrefs } from "$lib/i18n/locale-prefs.svelte";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES, type ThemeMode } from "$lib/theme/mode";
  import { enterAnimationClass, ENTER_ANIMATION_META, type EnterAnimation } from "$lib/appearance/enter";
  import { getEnterAnimationStore } from "$lib/appearance/enter.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import { getAvatarPrefs, type AvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";
  import { getFigurePrefs, type FigureMode } from "$lib/appearance/figure-prefs.svelte";

  const theme = getThemeStore();
  const enterAnim = getEnterAnimationStore();
  /** ⭐ 头像 / 水印的五个开关（煊 2026-11-12：「让用户自己决定吧」） */
  const avatarPrefs = getAvatarPrefs();
  const figurePrefs = getFigurePrefs();

  /**
   * 图解展示的两档（顺序就是界面上的顺序）。
   * ⚠️ 默认第一位是 `expanded` —— 图不多时不该让用户多点一下。
   */
  const FIGURE_MODES: FigureMode[] = ["expanded", "collapsed"];

  /* ══════════ ⭐ 语言（#859） ══════════ */

  const localePrefs = getLocalePrefs();

  /** 三态：跟随系统 + 每种支持的语言。顺序就是界面上的顺序。 */
  const LOCALE_CHOICES: LocaleChoice[] = [LOCALE_SYSTEM, ...LOCALES];

  /**
   * 语言名 —— ⚠️ **不翻译**（两份文案表里故意同值）。
   * 中文用户找 English、英文用户找 中文，都得能找到。
   */
  function localeLabel(c: LocaleChoice): string {
    if (c === LOCALE_SYSTEM) return t().settings.languageSystem;
    return c === "zh" ? t().settings.languageZh : t().settings.languageEn;
  }

  /**
   * 每一项的第二行。
   *
   * ⚠️⚠️ 「跟随系统」要显示**解析结果**（当前：中文），不是系统标签 ——
   *    系统是 `fr` 的用户选了跟随、界面成中文，不显示结果他看不出为什么。
   *
   * ⚠️⚠️ **必须用 `getSystemResolved()`，不是 `getLocale()`** —— 这是真机上
   *    抓到的 bug：那一行问的是「**假如我选跟随系统**，会变成什么」，
   *    跟用户现在选了什么无关。用 `getLocale()`（当前生效）在选中项恰好是
   *    `system` 时两个值重合、看着是对的；一旦用户显式选了 English，
   *    「Follow system」那行就写成 `Now: English`（错，系统其实是中文）。
   */
  function localeSub(c: LocaleChoice): string {
    const s0 = t().settings;
    if (c === LOCALE_SYSTEM) return s0.languageSystemCurrent(localeLabel(getSystemResolved()));
    return c === "zh" ? s0.languageZhSub : s0.languageEnSub;
  }

  /**
   * ⭐ 主题缩略图的**两套**配色 —— 因为缩略图要在当前主题下预览另一个主题。
   *
   * ## 为什么不能直接 `var(--background)`
   *
   * ### 直接原因：`light-dark()` 在**声明它的元素**上求值
   *
   * 那些 token 声明在 `:root`（`src/tailwind.css`），继承下来的是**已经按当前
   * 主题算好的那个值** —— 在子元素上强制 `color-scheme` 改不了它。
   *
   * ✅ 实测（2026-11-12 快通道）：
   *     继承 :root 变量 + 强制 color-scheme:light ⇒ 仍是 `oklch(0.145 0 0)` ❌
   *     在自己身上声明 `light-dark(...)` + 强制 light ⇒ `oklch(1 0 0)` ✅
   *
   * ### 更深一层：明明设计稿里那个写法能跑
   *
   * ⚠️ 这是本次最值得记的一条。`docs/design/feature/settings/v2-*.html`
   * 是独立单文件，它的主题机制是**纯 `light-dark()`**（JS 只改根元素的
   * `color-scheme`）—— 在那里强制子元素的 `color-scheme` **是生效的**
   * （实测：force-light 得到 `oklch(1 0 0)`）。
   *
   * 但落地到 legion 就不行了。因为 `tailwind.css` 除了 `:root` 那套
   * `light-dark()`，**还有一层按主题重声明**：
   *
   *     :root[data-theme="dark"] { --background: oklch(0.145 0 0); ... }
   *     :root[data-theme="light"] { --background: oklch(1 0 0); ... }
   *
   * 也就是说深色时 `--background` 被**重声明成固定值**，`light-dark()` 已经不在了
   * ⇒ 子元素再怎么强制 `color-scheme` 都没用。
   *
   * ⭐ 判据：**“同一段 CSS 在两个环境里行为不同”时，先去看两边的变量定义层**，
   *    不要去怀疑浏览器。
   *
   * ## 为什么没去改 tailwind.css 拆成两层
   *
   * 拆成 `--bg-light` / `--bg-dark` 再由 `--background: light-dark(...)` 组合，
   * 确实能保住「单一事实源」。但那份文件是 **shadcn 标准值的单一事实源** ——
   * 多一层间接会让将来同步官方 theming 值时对不上。为一个缩略图不值得动它。
   * 而且那层 `[data-theme]` 重声明是 **legion 自己的主题机制**
   * （`initTheme()` 写一个属性同时驱动 shadcn 和 app.css 两套），动它风险更大。
   *
   * ## ⚠️ 所以这里是**抄的** —— 要维护
   *
   * 下面每个值都逐字抄自 `src/tailwind.css` 的 `:root`（每对 `light-dark()` 的两侧），
   * 注释里标了它对应哪个 token。**改那边时这里要一起改**：
   *
   *     grep -rn "PREVIEW_THEME" crates/legion-webui/src
   *
   * 判据：这是示意图，不是真 UI。它只需要正确表达「白底」和「黑底」，
   *      不需要逐像素跟踪主题；但主题值真变了它就该跟着变，所以要可 grep。
   */
  const PREVIEW_THEME = {
    light: {
      bg: "oklch(1 0 0)", //          --background      浅
      sidebar: "oklch(0.985 0 0)", // --sidebar         浅
      fg: "oklch(0.145 0 0)", //      --foreground      浅
      muted: "oklch(0.556 0 0)", //   --muted-foreground 浅
      border: "oklch(0.922 0 0)", //  --border          浅
      /** 缩略图外圈 —— 比 --border 深，否则白底缩略图放在浅灰卡底上看不出边界 */
      edge: "oklch(0.145 0 0 / 14%)",
    },
    dark: {
      bg: "oklch(0.145 0 0)", //      --background      深
      sidebar: "oklch(0.205 0 0)", // --sidebar         深
      fg: "oklch(0.985 0 0)", //      --foreground      深
      muted: "oklch(0.708 0 0)", //   --muted-foreground 深
      border: "oklch(1 0 0 / 10%)", // --border         深
      edge: "oklch(1 0 0 / 18%)",
    },
  } as const;

  /** 三态的人类可读名 */
  function modeName(m: ThemeMode): string {
    return m === "auto" ? t().settings.themeAuto : m === "light" ? t().settings.themeLight : t().settings.themeDark;
  }

  /** 卡片第二行 —— 比名字多一句「它到底什么意思」 */
  function modeSub(m: ThemeMode): string {
    return m === "auto" ? t().settings.themeAutoSub : m === "light" ? t().settings.themeLightSub : t().settings.themeDarkSub;
  }

  /** 动画方案的副标题（A/B/C/D）。字母是稳定标识，副标题只描述观感。 */
  function enterLabel(id: EnterAnimation): string {
    const s0 = t().settings;
    return id === "a" ? s0.enterAnimA
      : id === "b" ? s0.enterAnimB
      : id === "c" ? s0.enterAnimC
      : s0.enterAnimD;
  }

  /** 示例文字的 class —— 和真实正文用同一套 CSS（`bubble.css` 里 `.demo .enter-*`） */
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

<!--
  ⭐ 缩略图本体 —— 一个迷你界面：左侧栏 + 主区的几条「假文字」。

  它只是色块，不是真组件：要的是「一眼看出这是浅还是深」，
  放真组件进来反而会引入一堆无关的样式依赖。

  ⚠️ 用内联 style 而不是 Tailwind 类，因为这些颜色是**两套固定值**
     （见 PREVIEW_THEME 的说明），不走当前主题的 token。
-->
{#snippet miniThumb(scheme: "light" | "dark")}
  {@const p = PREVIEW_THEME[scheme]}
  <div
    class="flex h-full w-full overflow-hidden rounded-lg"
    style="background: {p.bg};"
  >
    <!-- 侧栏：三条"导航项" -->
    <div class="flex w-[22%] shrink-0 flex-col gap-[3px] px-1 py-1.5" style="background: {p.sidebar}">
      <div class="h-[3px] w-[80%] rounded-[2px]" style="background: {p.muted}; opacity: 0.5;"></div>
      <div class="h-[3px] w-[90%] rounded-[2px]" style="background: {p.muted}; opacity: 0.5;"></div>
      <div class="h-[3px] w-[70%] rounded-[2px]" style="background: {p.muted}; opacity: 0.5;"></div>
    </div>
    <!-- 主区：一行"标题" + 两行"正文" -->
    <div class="flex min-w-0 flex-1 flex-col gap-1 px-1.5 py-1.5">
      <div class="h-[4px] w-[55%] rounded-[2px]" style="background: {p.fg}; opacity: 0.75;"></div>
      <div class="h-[3px] w-[85%] rounded-[2px]" style="background: {p.muted}; opacity: 0.5;"></div>
      <div class="h-[3px] w-[70%] rounded-[2px]" style="background: {p.muted}; opacity: 0.5;"></div>
    </div>
  </div>
{/snippet}

<!--
  ⚠️ 页面节奏沿用 v1 账户页：每块内容包在 Card 里，卡片之间 gap-5（20px）。
-->
<section class="flex flex-col gap-5" data-testid="appearance-section">
  <!--
    ══════════ ⭐ 语言（#859） ══════════

    为什么放第一张：它决定**这张卡自己的文案**用哪种语言。

    ⚠️⚠️ 三态一项不能少 ——「跟随系统」必须是一个**能选中的选项**。
       用「都没选」表达它的代价：用户选了中文之后再也回不到跟随系统
       （没有任何值能表示那个意图）。

    ⚠️「跟随系统」那项显示**解析结果**（当前：中文）。不显示的话，
       系统是 fr 的用户选了跟随、界面成中文，看不出为什么。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="locale-prefs-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.languageSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.languageSectionHint}</span>
      </div>

      <ToggleGroup.Root
        type="single"
        value={getLocaleChoice()}
        onValueChange={(v) => v && localePrefs.set(v as LocaleChoice)}
        spacing={2}
        class="grid w-full grid-cols-3 gap-3 rounded-none"
        data-testid="locale-choices"
      >
        {#each LOCALE_CHOICES as c (c)}
          <ToggleGroup.Item
            value={c}
            data-locale={c}
            class="h-auto w-full flex-col items-start gap-0.5 rounded-[10px] bg-muted p-2.5 text-left transition-shadow hover:shadow-sm data-[state=on]:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <span class="text-[13px] font-medium">{localeLabel(c)}</span>
            <span class="text-muted-foreground text-[11.5px]">{localeSub(c)}</span>
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>
    </Card.Content>
  </Card.Root>
  <!--
    ⭐ **一行开关**（两处复用：头像那张卡、水印那张卡）

    ⚠️ snippet 必须定义在**用它之前**（Svelte 5 的作用域是词法的）——
       我第一版把它写在第一张 Card.Content 里面，第二张卡就够不着，
       typecheck 报 "Cannot find name 'prefRow'"。
  -->
  {#snippet prefRow(key: keyof AvatarPrefs, label: string, hint: string)}
    <div class="flex items-start justify-between gap-4 py-1">
      <div class="flex min-w-0 flex-col gap-0.5">
        <label class="text-[13.5px]" for="pref-{key}">{label}</label>
        <span class="text-muted-foreground text-xs">{hint}</span>
      </div>
      <Switch
        id="pref-{key}"
        checked={avatarPrefs.value[key]}
        onCheckedChange={(v: boolean) => avatarPrefs.set(key, v)}
        data-testid="pref-{key}"
      />
    </div>
  {/snippet}

  <!-- ① 主题模式：三张卡，每张自己是那个主题的缩略 -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.themeMode}</span>
        <span class="text-muted-foreground text-xs">{t().settings.themeAutoHint}</span>
      </div>

      <!--
        ⚠️ `spacing={2}` 是必须的 —— ToggleGroup 默认 `spacing=0`，
           会走「连体分段」那套 class（`rounded-none` + `border-l-0`），
           卡片就被切成一片一片的了。非 0 值让每一项自己独立成块。
      -->
      <ToggleGroup.Root
        type="single"
        value={theme.mode}
        onValueChange={(v) => v && theme.set(v as ThemeMode)}
        spacing={2}
        class="grid w-full grid-cols-3 gap-3 rounded-none"
        data-testid="theme-cards"
      >
        {#each THEME_MODES as m (m)}
          <ToggleGroup.Item
            value={m}
            data-mode={m}
            class="h-auto w-full flex-col items-stretch gap-2.5 rounded-[10px] bg-muted p-2.5 text-left transition-shadow hover:shadow-sm data-[state=on]:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            {#if m === "auto"}
              <!--
                自动 = 左右分半：左浅右深 ⇒ 一眼看出「跟着系统走」。
                两个半块各自渲染自己的配色，所以不依赖当前主题。
              -->
              <div class="grid h-[76px] grid-cols-2 gap-px overflow-hidden rounded-lg">
                {#each ["light", "dark"] as const as scheme (scheme)}
                  {@render miniThumb(scheme)}
                {/each}
              </div>
            {:else}
              <div class="h-[76px]">
                {@render miniThumb(m)}
              </div>
            {/if}

            <div class="flex flex-col gap-0.5">
              <span class="text-[13px] font-medium">{modeName(m)}</span>
              <span class="text-muted-foreground text-[11.5px]">{modeSub(m)}</span>
            </div>
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>
    </Card.Content>
  </Card.Root>

  <!-- ② 正文出现动画：卡片即预览（形态沿用，换成 ToggleGroup 承载） -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="enter-anim-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.enterAnim}</span>
        <span class="text-muted-foreground text-xs">{t().settings.enterAnimHint}</span>
      </div>

      <!--
        ⭐ **卡片本身就是预览**（煊 2026-11-09 拍）——
           卡片里那行示例文字自己播这个动画，悬停/点击再播一次。
           没有独立预览框、没有播放按钮。

        ⚠️ **没有「启用」开关** —— 这个效果不是可以关闭的，是默认就得选一个。
           这一刀消掉了「关掉 vs 选中」那整类冲突。

        ⚠️ 动画 class 来自 `src/lib/markdown/bubble.css` 的 `.demo .enter-*`，
           **不在这个文件的 scoped CSS 里** —— 所以本文件零 scoped CSS，
           动效照样工作。
      -->
      <ToggleGroup.Root
        type="single"
        value={enterAnim.value}
        onValueChange={(v) => v && enterAnim.set(v as EnterAnimation)}
        spacing={2}
        class="grid w-full grid-cols-4 gap-2.5 rounded-none"
        data-testid="enter-anim-cards"
      >
        {#each ENTER_ANIMATION_META as m (m.id)}
          <ToggleGroup.Item
            value={m.id}
            data-enter={m.id}
            onmouseenter={() => replayEnter(m.id)}
            class="demo h-auto w-full flex-col items-stretch gap-2 rounded-[10px] bg-muted p-3 text-left transition-shadow hover:shadow-sm data-[state=on]:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <div class="flex items-center gap-1.5">
              <b class="text-[11px] font-semibold tracking-wide">{m.letter}</b>
              <span class="text-muted-foreground truncate text-[11.5px]">{enterLabel(m.id)}</span>
            </div>
            <!--
              ⚠️ 三个坑都在这一行，别随手改：

              ① `whitespace-normal` 必须加 —— ToggleGroup.Item 的基类
                 （toggleVariants）带 `whitespace-nowrap`，会**继承给子元素**。
                 不覆盖的话文字不换行，直接横向蹿出卡片（实测过）。
              ② 高度用 `min-h` 不写死 —— 四张卡高度由 grid 的 items-stretch
                 拉齐（默认就是）。写死 `h-[34px] overflow-hidden` 配
                 leading-relaxed（18.7px 行高）只放得下 1.8 行，字被切一半。
              ③ `leading-snug` 而不是 `leading-relaxed` —— 小卡里塞两行，紧凑点合适。
            -->
            <p
              data-enter-sample
              class="text-foreground/80 min-h-[34px] text-[11.5px] leading-snug whitespace-normal {enterSampleClass(
                m.id
              )}"
            >
              {t().settings.enterAnimSample}
            </p>
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>
    </Card.Content>
  </Card.Root>

  <!--
    ══════════ ⭐ 头像（2026-11-12，煊定） ══════════

    > 1. 头像 —— 动画 开关 / 实现跟随鼠标 开关

    ⚠️ 这两个是**全局**的（侧栏 / 聊天头 / 消息都受影响）。
       水印有自己的一套，见下面那张卡。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-3" data-testid="avatar-prefs-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.avatarSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.avatarSectionHint}</span>
      </div>

      {@render prefRow("avatarAnim", t().settings.avatarAnim, t().settings.avatarAnimHint)}
      {@render prefRow("avatarFollow", t().settings.avatarFollow, t().settings.avatarFollowHint)}
    </Card.Content>
  </Card.Root>

  <!--
    ══════════ ⭐ 聊天头像水印（2026-11-12，煊定） ══════════

    > 2. 聊天头像水印 —— 聊天头像水印背景 开关 / 聊天头像水印动画 开关 /
    >    跟随鼠标视线 开关

    ⚠️ 「跟随」默认**关**，而且文案里要**说出代价**（面积大会抢注意力）——
       用户有权知道自己在开什么。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-3" data-testid="watermark-prefs-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.watermarkSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.watermarkSectionHint}</span>
      </div>

      {@render prefRow("watermarkOn", t().settings.watermarkOn, t().settings.watermarkOnHint)}

      <!--
        ⚠️ 水印关掉之后，下面两个开关**没有意义** —— 置灰而不是隐藏。
           隐藏会让面板「跳」一下（用户看到条目消失，以为点错了）；
           置灰还顺带告诉他「这俩是属于上面那个的」。
      -->
      <div class={avatarPrefs.value.watermarkOn ? "" : "pointer-events-none opacity-45"}>
        {@render prefRow(
          "watermarkAnim",
          t().settings.watermarkAnim,
          t().settings.watermarkAnimHint
        )}
        {@render prefRow(
          "watermarkFollow",
          t().settings.watermarkFollow,
          t().settings.watermarkFollowHint
        )}
      </div>
    </Card.Content>
  </Card.Root>

  <!--
    ══════════ ⭐ 图解展示模式（2026-11-14，煊定） ══════════

    > 我们可以留个开关，给 2 个模式在外观里选择切换
    > 1. 模式1 300px 尽可能展示
    > 2. 模式2 collapse 模式 收起，点击展开
    > 默认展开模式，只有用户觉得碍事他自己去选 collapse

    ⚠️ 这两个**只决定初始状态**。用户点开某一张折叠的图不会倒改这个设置 ——
      否则他点开一张，后面所有图全变展开了，而自己没改过任何东西。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-3" data-testid="figure-prefs-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.figureSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.figureSectionHint}</span>
      </div>

      <ToggleGroup.Root
        type="single"
        value={figurePrefs.value.figureMode}
        onValueChange={(v) => v && figurePrefs.set(v as FigureMode)}
        spacing={2}
        class="grid w-full grid-cols-2 gap-3 rounded-none"
        data-testid="figure-modes"
      >
        {#each FIGURE_MODES as m (m)}
          <ToggleGroup.Item
            value={m}
            data-mode={m}
            class="h-auto w-full flex-col items-stretch gap-2 rounded-[10px] bg-muted p-2.5 text-left transition-shadow hover:shadow-sm data-[state=on]:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <!-- 卡片缩略：直接画出两种形态的差别，不靠文字解释 -->
            <div class="flex h-[52px] items-center justify-center overflow-hidden rounded-md bg-background">
              {#if m === "expanded"}
                <div class="flex w-full flex-col gap-1 px-2">
                  <div class="h-1.5 w-2/3 rounded-full bg-muted-foreground/40"></div>
                  <div class="h-6 rounded-sm bg-brand-soft ring-1 ring-brand-line"></div>
                </div>
              {:else}
                <div class="flex w-full flex-col gap-1 px-2">
                  <div class="h-1.5 w-2/3 rounded-full bg-muted-foreground/40"></div>
                  <div class="h-1.5 w-1/2 rounded-full bg-muted-foreground/25"></div>
                </div>
              {/if}
            </div>

            <div class="flex flex-col gap-0.5">
              <span class="text-[13px] font-medium">
                {m === "expanded"
                  ? t().settings.figureModeExpanded
                  : t().settings.figureModeCollapsed}
              </span>
              <span class="text-muted-foreground text-[11.5px]">
                {m === "expanded"
                  ? t().settings.figureModeExpandedHint
                  : t().settings.figureModeCollapsedHint}
              </span>
            </div>
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>
    </Card.Content>
  </Card.Root>
</section>
