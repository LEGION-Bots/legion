<script lang="ts">
  /**
   * 设置面板 —— **平台界面**（不是工作台；判据：能不能按会话路由）。
   *
   * ## 形态：覆盖层（v7 定稿，煊拍）
   *
   * 不占主区域 —— 主区域切走会让用户"不知道跑哪去了"；
   * 覆盖层盖在上面、关掉还在原处。Esc / 点遮罩 / 点 ✕ 都能关。
   *
   * ## 第一版范围（`docs/design/main/v7-settings-panel.html` 已定稿）
   *
   * - 只有「外观」这一栏有内容：**主题模式三态**（自动 / 浅色 / 深色）
   * - 左侧其余分类**只是样子**（灰的），真做哪个后续排期定
   * - ⚠️ **授权**那一栏先不做（煊：D14 授权表复杂，先把 settings panel 搭好）
   *
   * ## 本组件是**纯渲染**（AGENTS.md §2.3）
   *
   * 主题状态在 `$lib/theme/theme.svelte`（薄 store）+ `mode.ts`（纯函数，有单测）。
   * 这里只读 store、只渲染。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { enterAnimationClass, ENTER_ANIMATION_META, type EnterAnimation } from "$lib/appearance/enter";
  import { getEnterAnimationStore } from "$lib/appearance/enter.svelte";
  import { getSubmitModeStore } from "$lib/editor/submit-mode.svelte";
  import HotkeyPanel from "./HotkeyPanel.svelte";
  import { SUBMIT_MODE_ORDER, type SubmitMode } from "$lib/editor/enter";
  import { THEME_MODES, type ThemeMode } from "$lib/theme/mode";
  import GenericTool from "$lib/tools/GenericTool.svelte";
  // ⭐ shadcn 组件（2026-11-11，设置面板换过来）
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Sidebar from "$lib/components/ui/sidebar/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import * as Breadcrumb from "$lib/components/ui/breadcrumb/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Progress } from "$lib/components/ui/progress/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import {
    User as IconAccount,
    Users as IconPartners,
    Palette as IconAppearance,
    Keyboard as IconShortcut,
    Wrench as IconTools,
    X as IconClose,
  } from "@lucide/svelte";
  import { toolComponentFor } from "$lib/tools/registry";
  import { formatCredits, quotaLevel, quotaRatio } from "$lib/account/model";
  import { getAccountStore } from "$lib/account/store.svelte";
  import PartnersSection from "$lib/components/settings/PartnersSection.svelte";

  /**
   * 设置里有哪几节（**类型即清单** —— 加一节 TS 会强制 `$effect` 那处认它）。
   *
   * ⚠️ 顺序不在这里定：nav 的顺序看模板（账户组在最上，煊 10-18 拍）。
   */
  type SettingsSection = "account" | "partners" | "appearance" | "shortcut" | "tools";

  /**
   * ⭐ 导航清单（2026-11-11 换 shadcn 时重建）
   *
   * ## 为什么去掉了 4 项
   *
   * 原来多了一个「通用 / 模型 / 授权 / 关于 legion」，全部标着 `soon` + `disabled`。
   * 煊 2026-11-11 拍：**「禁用是多余的 —— 功能还没预留，当时 agent 多此一举加禁用样式。」**
   *
   * 实测也对：`SettingsSection` 类型只有五个值，那四项**根本不在类型里**，
   * 纯属装饰。列出来反而像一份「待办清单」而不是导航。
   *
   * ⇒ 只列真有的。将来做了功能，再往 `SettingsSection` 里加值 + 这里加一项。
   *
   * ## 分组标题走 i18n
   *
   * `label` 是 key，模板里过 `t()` —— 不是写死中文。
   */
  const NAV_GROUPS: {
    id: string;
    label: () => string;
    items: { id: SettingsSection; label: () => string; icon: typeof IconAccount }[];
  }[] = [
    {
      id: "account",
      label: () => t().settings.groupAccount,
      items: [
        { id: "account", label: () => t().settings.navAccount, icon: IconAccount },
        { id: "partners", label: () => t().settings.navPartners, icon: IconPartners },
      ],
    },
    {
      id: "interface",
      label: () => t().settings.groupInterface,
      items: [
        { id: "appearance", label: () => t().settings.navAppearance, icon: IconAppearance },
        { id: "shortcut", label: () => t().settings.navShortcut, icon: IconShortcut },
      ],
    },
    {
      id: "platform",
      label: () => t().settings.groupPlatform,
      items: [{ id: "tools", label: () => t().settings.navTools, icon: IconTools }],
    },
  ];

  /**
   * `section`：**从外部指定打开时落在哪一节**（2026-10-18 加）。
   *
   * 为什么需要：侧栏那个账户条目点进来要**直接落到 account**；
   * 而点「设置」按钮进来该落在**外观**（大多数时候开设置是想改界面）。
   * 一个组件两种入口落点 ⇒ 必须能从外部指定，否则永远是"点账户、显示外观"。
   */
  let {
    open,
    onClose,
    section,
    wb,
  }: {
    open: boolean;
    onClose: () => void;
    section?: SettingsSection;
    /**
     * 工作台 store —— ⭐ 「伙伴」那一节要它，因为**列表的唯一事实源在 store 里**。
     *
     * ⚠️ 不要为了省事让 `PartnersSection` 自己再发一次 `listAgents`：
     * 那样创建完只刷新它自己，**左栏还是旧的**（2026-10-25 实测）。
     */
    wb: ReturnType<typeof import("$lib/workbench/store.svelte").createWorkbenchStore>;
  } = $props();

  const theme = getThemeStore();
  const enterAnim = getEnterAnimationStore();
  const submitMode = getSubmitModeStore();
  const account = getAccountStore();

  /** 账户视图（只读 store + 纯函数，判定只走 `account/model.ts`） */
  const acct = $derived(account.info);
  const level = $derived(quotaLevel(acct));
  const ratio = $derived(quotaRatio(acct));

  /**
   * ⭐ **平台工具集** —— 从平台读，**不是前端写死的**（2026-10-16，provider 第一跳）。
   *
   * 判据：**工具的定义权在平台**（`legion-core` 的 `PlatformToolset`），
   * 前端只是**消费者** ⇒ 加一条平台工具，这个界面**一行不用改**就多出一张卡。
   *
   * ⚠️ 快通道里由 mock 返回（`mock-adapter.ts` 的 `MOCK_PLATFORM_TOOLS`，
   *    必须跟 `PlatformToolset::legion_default()` 保持一致）。
   */
  let platformTools = $state<ToolDescriptor[]>([]);

  onMount(async () => {
    try {
      const r = await ipc.call("listPlatformTools", {});
      platformTools = r.tools;
    } catch {
      // 拿不到就当没有 —— 设置界面不该因为一条 IPC 失败而整页崩
      platformTools = [];
    }
  });

  /**
   * 现在是哪一栏（纯视图状态）。
   *
   * ⚠️ 只有两栏有内容：外观 / 平台工具。其余仍是"样子"（灰的）。
   *
   * ⭐ **2026-10-17 煊定：这一栏专放「平台工具的设置」，不放日常操作。**
   * 操作入口（打开文档等）在 **dev 调试界面**；生产模式下调试界面整个不渲染。
   * 判据：**设置 ≠ 操作** —— 设置是"这个工具怎么配"，
   * 操作是"我现在要用它做件事"，两者的入口不该挤在一起。
   */
  let activeSection = $state<SettingsSection>("appearance");

  /**
   * 当前节的显示名 —— 给面包屑用。
   *
   * ⚠️ 从 `NAV_GROUPS` 里查，不另写一份映射：两份清单必然漂移
   *    （加了节忘了改这里 ⇒ 面包屑显示上一节的标题）。
   */
  function currentSectionLabel(): string {
    for (const g of NAV_GROUPS) {
      const hit = g.items.find((i) => i.id === activeSection);
      if (hit) return hit.label();
    }
    return "";
  }

  /**
   * ⭐ 外部指定落点 —— **只认 prop，不在面板里另存一份 "希望打开的节"**。
   *
   * `section` 一变就跟着跳（点侧栏账户条目 ⇒ 面板已经开着也照样跳过去）。
   * 没传 = 不限（面板自己停在当前节，或默认外观）。
   */
  $effect(() => {
    if (section) activeSection = section;
  });

  /** Esc 关闭（纯视图行为 —— 什么时候关是界面的事，不是领域的事） */
  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && open) onClose();
  }

  /** 模式下的人类可读名（三态按钮 / agent 回话都要用） */
  function modeName(m: ThemeMode): string {
    return m === "auto" ? t().settings.themeAuto : m === "light" ? t().settings.themeLight : t().settings.themeDark;
  }

  /** 动画方案的副标题（A/B/C/D）。用字母做稳定标识，副标题只描述观感。 */
  function enterLabel(id: EnterAnimation): string {
    const s0 = t().settings;
    return id === "a" ? s0.enterAnimA
      : id === "b" ? s0.enterAnimB
      : id === "c" ? s0.enterAnimC
      : s0.enterAnimD;
  }

  /**
   * 卡片里那行示例文字的 class —— **卡片本身就是预览**（issue 265）。
   *
   * 和真实正文用的是**同一套 CSS**（`.md-body.enter-*` 那几条，
   * 在 `lib/markdown/bubble.css`）⇒ 卡片里看到的和聊天区里看到的是同一个动画。
   *
   * ⚠️ 不能复用 `.md-body` 那条规则：卡片里没有 markdown，只有一行纯文本。
   *    所以这里返回 `enter-<id>`，CSS 里同时给 `.md-body.enter-x` 和
   *    `.demo .enter-x` 配了规则（见 bubble.css 的 `#enter-anim-preview` 段）。
   */
  function enterSampleClass(id: EnterAnimation): string {
    return enterAnimationClass(id).join(" ");
  }

  /* ══════════════════════════════════════════════════════════
     ⭐ 回车发送四档（issue 298）

     ⚠️ 四档的**名字和顺序都来自 `lib/editor/enter.ts`**
     （`SUBMIT_MODE_ORDER` + 那四个 i18n key），这里只做"哪一档用哪个字"。
     加一档时改 `enter.ts` + i18n，这个组件**一行都不用动**（除了可能需要新符号）。
     ══════════════════════════════════════════════════════════ */

  /**
   * 卡片上那个键位符号。
   *
   * 为什么用符号不用 A/B/C/D：这一栏是**键位设置**，
   * 用户扫一眼就该知道"这档要按什么"。字母只是序号，符号才是答案。
   *
   * ⚠️ `↵` vs `⏎` 的区分：前者表示"回车动作"（发送/双击），
   *    后者表示"回车换行"——让"只换行"那档一眼可辨。
   */
  function submitKey(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? "↵"
      : m === "cmd-enter" ? "⌘↵"
      : m === "double-enter" ? "↵↵"
      : "⏎";
  }

  /** 档位名（进卡片标题位） */
  function submitLabel(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? s0.submitModeSend
      : m === "cmd-enter" ? s0.submitModeCmdEnter
      : m === "double-enter" ? s0.submitModeDoubleEnter
      : s0.submitModeNewline;
  }

  /** 档位说明（进卡片正文位，两行内） */
  function submitHintText(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? s0.submitModeSendHint
      : m === "cmd-enter" ? s0.submitModeCmdEnterHint
      : m === "double-enter" ? s0.submitModeDoubleEnterHint
      : s0.submitModeNewlineHint;
  }

  /**
   * 重播一次动画（悬停 / 点击时）。
   *
   * ⚠️ CSS 动画**不会自己重播** —— 同一个 class 已经在元素上时再加是 no-op。
   *    必须 remove → 强制 reflow → add。
   *    那个 `void el.offsetWidth` 是**故意的**：读一次布局属性会强制同步 reflow，
   *    浏览器才认得"这是一次新的动画"。删了它连点同一个卡片就不动了。
   */
  function replayEnter(id: EnterAnimation): void {
    const el = document.querySelector(
      `[data-testid="enter-anim-row"] [data-enter="${id}"] .demo p`,
    );
    if (!(el instanceof HTMLElement)) return;
    const cls = enterAnimationClass(id);
    el.classList.remove(...cls);
    void el.offsetWidth;
    el.classList.add(...cls);
  }

</script>

<svelte:window onkeydown={onKey} />

<Dialog.Root open={open} onOpenChange={(v) => {
  if (!v) onClose();
}}>
  <Dialog.Content
    class="gap-0 overflow-hidden p-0 sm:max-w-[1120px] md:h-[720px] md:max-h-[720px]"
    trapFocus={false}
    showCloseButton={false}
    data-testid="settings-sheet"
  >
    <!--
      a11y：bits-ui 的 Dialog 要求有 Title/Description，否则屏幕阅读器读出来是匿名对话框。
      视觉上隐藏（`sr-only`）—— 标题已经画在左栏顶部了，不需要再来一遍。
    -->
    <Dialog.Title class="sr-only">{t().settings.title}</Dialog.Title>
    <Dialog.Description class="sr-only">{t().settings.title}</Dialog.Description>

    <Sidebar.Provider class="h-full min-h-0">
      <!--
        ⚠️ `collapsible="none"` —— 设置面板的左栏**不该折叠成图标栏**。
        它不是主界面的侧栏，没有「腾出空间」的需求；折叠反而是负担
        （用户得先展开才能看到分类名）。
      -->
      <Sidebar.Root collapsible="none" class="border-r">
        <Sidebar.Header>
          <div class="flex items-center justify-between gap-2 px-2 py-1">
            <span class="text-sm font-medium">{t().settings.title}</span>
            <Button
              variant="ghost"
              size="icon-sm"
              data-testid="settings-close"
              onclick={onClose}
              aria-label={t().settings.close}
            >
              <IconClose />
            </Button>
          </div>
        </Sidebar.Header>

        <Sidebar.Content>
          {#each NAV_GROUPS as group (group.id)}
            <Sidebar.Group>
              <Sidebar.GroupLabel>{group.label()}</Sidebar.GroupLabel>
              <Sidebar.GroupContent>
                <Sidebar.Menu>
                  {#each group.items as item (item.id)}
                    <Sidebar.MenuItem>
                      <Sidebar.MenuButton
                        isActive={activeSection === item.id}
                        onclick={() => (activeSection = item.id)}
                        tooltipContent={item.label()}
                        data-testid="nav-{item.id}"
                      >
                        <item.icon />
                        <span>{item.label()}</span>
                      </Sidebar.MenuButton>
                    </Sidebar.MenuItem>
                  {/each}
                </Sidebar.Menu>
              </Sidebar.GroupContent>
            </Sidebar.Group>
          {/each}
        </Sidebar.Content>
      </Sidebar.Root>

        <main class="flex min-w-0 flex-1 flex-col overflow-hidden" data-testid="settings-main">
          <!--
            ⭐ 面包屑 header（2026-11-11，对齐 shadcn 的 settings-dialog）

            官方 demo 的右侧顶部是一条 `h-16` 的 header，放 `Settings > 当前节`。
            我们没有它的时候，内容直接从 h2 开始 —— 视觉上「贴顶」，跟官方的
            呼吸感差一大截。这是对比截图里最明显的一处。

            ⚠️ 面包屑只是**位置指示**，不是导航（设置面板只有一层），
               所以第一段 "Settings" 没有链接（`aria-current` 之外不带 href）。
          -->
          <header class="flex h-14 shrink-0 items-center border-b px-6">
            <Breadcrumb.Root>
              <Breadcrumb.List>
                <Breadcrumb.Item>
                  <Breadcrumb.Page class="text-muted-foreground font-normal">
                    {t().settings.title}
                  </Breadcrumb.Page>
                </Breadcrumb.Item>
                <Breadcrumb.Separator />
                <Breadcrumb.Item>
                  <Breadcrumb.Page>{currentSectionLabel()}</Breadcrumb.Page>
                </Breadcrumb.Item>
              </Breadcrumb.List>
            </Breadcrumb.Root>
          </header>

          <div class="min-h-0 flex-1 overflow-y-auto p-6">
          {#if activeSection === "partners"}
          <PartnersSection {wb} />
          {:else if activeSection === "account"}
          <!--
            ⭐ 2026-11-11 重写：**零 scoped CSS**，全部 shadcn + Tailwind（#386）

            原来的 `.row` / `.lab` / `.btn` / `.grp-title` / `.id-block` / `.quota`
            全部换成 shadcn 组件 + 语义类。判据：这些类在暗色下用的是**老 token**
            （`--sunken` / `--pane` / `--text-*`），跟 shadcn 的 oklch 体系是两种黑，
            挨在一起一眼就看出不是一家人。

            ⚠️ 布局仍用 Tailwind 工具类（`flex` / `gap-*` / `text-sm`）——
               「不用老 CSS」不等于「不写样式」，而是**样式只从语义 token 来**。
          -->
          <section class="flex flex-col gap-6">
            <header class="flex flex-col gap-1">
              <h2 class="text-base font-semibold">{t().account.title}</h2>
              <p class="text-muted-foreground text-sm">{t().account.subtitle}</p>
            </header>

            {#if account.error}
              <!-- ⚠️ 读失败要**如实说**，不能假装未登录（那是编造） -->
              <p class="text-destructive text-sm">{t().account.loadFailed(account.error)}</p>
            {:else if !acct.signedIn}
              <!-- ① 未登录：引导登录，其余灰掉（可先本地使用） -->
              <div
                class="bg-muted/40 flex flex-col items-center gap-3 rounded-xl px-6 py-10 text-center"
                data-testid="acct-gate"
              >
                <div class="bg-background flex size-12 items-center justify-center rounded-xl border text-lg">
                  ?
                </div>
                <h3 class="text-sm font-medium">{t().account.gateTitle}</h3>
                <p class="text-muted-foreground max-w-sm text-xs leading-relaxed">
                  {t().account.gateBody}
                </p>
                <div class="mt-1 flex gap-2">
                  <Button size="sm">{t().account.signInOrRegister}</Button>
                  <Button size="sm" variant="outline">{t().account.useLocally}</Button>
                </div>
                <p class="text-muted-foreground text-xs">{t().account.gateNote}</p>
              </div>

              <div class="flex flex-col gap-6 opacity-45">
                <div class="flex flex-col gap-2">
                  <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupDevices}</h3>
                  <div class="flex items-center justify-between gap-4">
                    <div class="flex flex-col gap-0.5">
                      <span class="text-sm">—</span>
                      <span class="text-muted-foreground text-xs">{t().account.signedInPlaceholder}</span>
                    </div>
                  </div>
                </div>
                <div class="flex flex-col gap-2">
                  <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupSecurity}</h3>
                  <div class="flex items-center justify-between gap-4">
                    <div class="flex flex-col gap-0.5">
                      <span class="text-sm">{t().account.password} / {t().account.twoFactor}</span>
                      <span class="text-muted-foreground text-xs">{t().account.signedInPlaceholder}</span>
                    </div>
                  </div>
                </div>
              </div>
            {:else}
              <!-- ② 已登录 -->
              <div class="bg-muted/40 flex items-center gap-3 rounded-xl p-3">
                <Avatar.Root class="size-10 rounded-lg">
                  <Avatar.Fallback class="rounded-lg text-sm">
                    {(acct.name ?? "?").slice(0, 1)}
                  </Avatar.Fallback>
                </Avatar.Root>
                <div class="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span class="truncate text-sm font-medium">{acct.name ?? t().account.signedOut}</span>
                  <div class="text-muted-foreground flex items-center gap-2 text-xs">
                    {#if acct.email}<span class="truncate">{acct.email}</span>{/if}
                    {#if acct.provider}
                      <Badge variant="secondary" class="text-[10px]">{acct.provider}</Badge>
                    {/if}
                  </div>
                </div>
                <Button size="sm" variant="outline" class="text-destructive">
                  {t().account.signOut}
                </Button>
              </div>

              <!-- 额度 -->
              <div class="flex flex-col gap-2">
                <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupQuota}</h3>
                <div class="flex items-start justify-between gap-4">
                  <div class="flex min-w-0 flex-1 flex-col gap-2">
                    <span class="text-sm">
                      {t().account.creditsBalance}
                      <b class={level === "low" || level === "out" ? "text-destructive" : ""}>
                        {formatCredits(acct.balance, t().account.noData)}
                      </b>
                    </span>
                    {#if ratio !== null}
                      <Progress
                        value={ratio * 100}
                        class={level === "low" || level === "out" ? "[&_[data-slot=progress-indicator]]:bg-destructive" : ""}
                      />
                      <div class="text-muted-foreground flex items-center justify-between text-xs">
                        <span>
                          {t().account.monthProgress(
                            formatCredits(acct.usedThisMonth, t().account.noData),
                            formatCredits(acct.monthlyQuota, t().account.noData)
                          )}
                        </span>
                        <span>{t().account.resetMonthly} · <a class="underline">{t().account.details}</a></span>
                      </div>
                    {/if}
                  </div>
                  <Button size="sm">{t().account.recharge}</Button>
                </div>
              </div>

              {#if level === "low" || level === "out"}
                <div
                  class="border-destructive/40 bg-destructive/10 flex items-center gap-2 rounded-lg border px-3 py-2"
                >
                  <span class="text-destructive text-xs">▲</span>
                  <span class="flex-1 text-xs">
                    {#if level === "out"}{t().account.outHint}{:else}{t().account.alertLow}{/if}
                  </span>
                  <Button size="xs" variant="outline">{t().account.gotIt}</Button>
                </div>
              {/if}

              <Separator />

              <!-- 设备 -->
              <div class="flex flex-col gap-3">
                <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupDevices}</h3>
                <div class="flex items-center justify-between gap-4">
                  <div class="flex flex-col gap-0.5">
                    <span class="text-sm">{t().account.thisDevice}</span>
                    {#if acct.deviceCount !== null && acct.deviceCount > 1}
                      <span class="text-muted-foreground text-xs">
                        {t().account.otherDevices(acct.deviceCount - 1)}
                      </span>
                    {/if}
                  </div>
                  <Button size="sm" variant="outline">{t().account.manage}</Button>
                </div>
              </div>

              <Separator />

              <!-- 安全 -->
              <div class="flex flex-col gap-3">
                <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupSecurity}</h3>
                <div class="flex items-center justify-between gap-4">
                  <div class="flex flex-col gap-0.5">
                    <span class="text-sm">{t().account.password}</span>
                    <span class="text-muted-foreground text-xs">{t().account.signedInPlaceholder}</span>
                  </div>
                  <Button size="sm" variant="outline">{t().account.change}</Button>
                </div>
                <div class="flex items-center justify-between gap-4">
                  <div class="flex flex-col gap-0.5">
                    <span class="text-sm">{t().account.twoFactor}</span>
                    <span class="text-muted-foreground text-xs">{t().account.twoFactorHint}</span>
                  </div>
                  <Switch />
                </div>
              </div>

              <Separator />

              <!-- 数据 -->
              <div class="flex flex-col gap-3">
                <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupData}</h3>
                <div class="flex items-center justify-between gap-4">
                  <div class="flex flex-col gap-0.5">
                    <span class="text-sm">{t().account.exportData}</span>
                    <span class="text-muted-foreground text-xs">{t().account.exportDataHint}</span>
                  </div>
                  <Button size="sm" variant="outline">{t().account.exportAction}</Button>
                </div>
                <p class="text-muted-foreground text-xs">
                  {t().account.deleteAccount}<a class="text-destructive underline">{t().account.deleteContinue}</a>
                </p>
              </div>
            {/if}
          </section>
          {:else if activeSection === "appearance"}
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
                      <p class={enterSampleClass(m.id)}>{t().settings.enterAnimSample}</p>
                    </div>
                  </button>
                {/each}
              </div>
            </div>
          </section>
          {:else if activeSection === "shortcut"}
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
          {:else}
          <section class="flex flex-col gap-6">
            <header class="flex flex-col gap-1">
              <h2 class="text-base font-semibold">{t().settings.navTools}</h2>
              <p class="text-muted-foreground text-sm">{t().settings.toolsSub}</p>
            </header>

            <!-- ⭐ 平台工具清单：**从平台读**（不是前端写死的） -->
            {#each platformTools as tool (tool.name)}
              <!-- ⭐ 一张 tool 卡 —— **这里不认识任何 tool 的名字**。
                   查注册表：有专属组件用它，没有就走 GenericTool。
                   dev 调试区由 `ToolCard` 内部决定（`{#if DEV_MODE}` 只写在那里）。
                   ⇒ 加平台工具 = 加一条 core +（可选）登记一行 registry，这里一行不动。

                   ⚠️ `Entry` 组件**还是老的**（`GenericTool` / 各 tools/*.svelte 有自己的
                      scoped CSS 和老 token）。#386 下一步：它们内部也换成 shadcn。 -->
              {@const Entry = toolComponentFor(tool.name) ?? GenericTool}
              <Entry {tool} onDone={onClose} />
            {/each}
          </section>
          {/if}

          </div>
        </main>
    </Sidebar.Provider>
  </Dialog.Content>
</Dialog.Root>



