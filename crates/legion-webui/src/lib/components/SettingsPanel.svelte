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

        <main class="main" data-testid="settings-main">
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

          <div class="main-scroll">
          {#if activeSection === "partners"}
          <PartnersSection {wb} />
          {:else if activeSection === "account"}
          <h2>{t().account.title}</h2>
          <p class="sub">{t().account.subtitle}</p>

          {#if account.error}
            <!-- ⚠️ 读失败要**如实说**，不能假装未登录（那是编造） -->
            <div class="row"><div class="lab"><div class="t">{t().account.loadFailed(account.error)}</div></div></div>
          {:else if !acct.signedIn}
            <!-- ① 未登录：引导登录，其余灰掉（可先本地使用） -->
            <div class="gate" data-testid="acct-gate">
              <div class="g-ic">?</div>
              <h3>{t().account.gateTitle}</h3>
              <p>{t().account.gateBody}</p>
              <div class="acts">
                <button class="btn pri">{t().account.signInOrRegister}</button>
                <button class="btn">{t().account.useLocally}</button>
              </div>
              <div class="gate-note">{t().account.gateNote}</div>
            </div>

            <div class="dim">
              <div class="grp-title">{t().account.groupDevices}</div>
              <div class="row">
                <div class="lab"><div class="t">—</div><div class="d">{t().account.signedInPlaceholder}</div></div>
              </div>
              <div class="grp-title">{t().account.groupSecurity}</div>
              <div class="row">
                <div class="lab"><div class="t">{t().account.password} / {t().account.twoFactor}</div><div class="d">{t().account.signedInPlaceholder}</div></div>
              </div>
            </div>
          {:else}
            <!-- ② 已登录（正常 / 告急共用一套；差别只在额度块的色和那条警示） -->
            <div class="id-block">
              <div class="big-av">{(acct.name ?? "?").slice(0, 1)}</div>
              <div class="who">
                <div class="n">{acct.name ?? t().account.signedOut}</div>
                <div class="m">
                  {#if acct.email}<span>{acct.email}</span>{/if}
                  {#if acct.provider}<span class="pill ok">{acct.provider}</span>{/if}
                </div>
              </div>
              <button class="btn danger">{t().account.signOut}</button>
            </div>

            <div class="grp-title">{t().account.groupQuota}</div>
            <div class="row">
              <div class="lab">
                <div class="t">
                  {t().account.creditsBalance}
                  <b class:accent={level === "low" || level === "out"}>
                    {formatCredits(acct.balance, t().account.noData)}
                  </b>
                </div>
                {#if ratio !== null}
                  <div class="quota">
                    <div class="bar"><i class:warn={level === "low" || level === "out"} style="width:{ratio * 100}%"></i></div>
                    <div class="lb">
                      <span>{t().account.monthProgress(formatCredits(acct.usedThisMonth, t().account.noData), formatCredits(acct.monthlyQuota, t().account.noData))}</span>
                      <span>{t().account.resetMonthly} · <a class="lnk">{t().account.details}</a></span>
                    </div>
                  </div>
                {/if}
              </div>
              <button class="btn" class:pri={level === "low" || level === "out"}>{t().account.recharge}</button>
            </div>

            {#if level === "low" || level === "out"}
              <div class="alert">
                <span class="ic">▲</span>
                <span class="sp">
                  {#if level === "out"}{t().account.outHint}{:else}{t().account.alertLow}{/if}
                </span>
                <button class="btn sm">{t().account.gotIt}</button>
              </div>
            {/if}

            <div class="grp-title">{t().account.groupDevices}</div>
            <div class="row">
              <div class="lab">
                <div class="t">{t().account.thisDevice}</div>
                {#if acct.deviceCount !== null && acct.deviceCount > 1}
                  <div class="d">{t().account.otherDevices(acct.deviceCount - 1)}</div>
                {/if}
              </div>
              <button class="btn sm">{t().account.manage}</button>
            </div>

            <div class="grp-title">{t().account.groupSecurity}</div>
            <div class="row">
              <div class="lab">
                <div class="t">{t().account.password}</div>
                <div class="d">{t().account.signedInPlaceholder}</div>
              </div>
              <button class="btn sm">{t().account.change}</button>
            </div>
            <div class="row">
              <div class="lab"><div class="t">{t().account.twoFactor}</div><div class="d">{t().account.twoFactorHint}</div></div>
              <div class="sw"><i></i></div>
            </div>

            <div class="grp-title">{t().account.groupData}</div>
            <div class="row">
              <div class="lab"><div class="t">{t().account.exportData}</div><div class="d">{t().account.exportDataHint}</div></div>
              <button class="btn sm">{t().account.exportAction}</button>
            </div>
            <div class="danger-line">
              {t().account.deleteAccount}<a class="lnk danger">{t().account.deleteContinue}</a>
            </div>
          {/if}

          {:else if activeSection === "appearance"}
          <h2>{t().settings.navAppearance}</h2>
          <p class="sub">{t().settings.appearanceSub}</p>

          <div class="row">
            <div class="lab">
              <div class="t">{t().settings.themeMode}</div>
              <div class="d">{t().settings.themeAutoHint}</div>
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


          <!-- ======================================================
               ⭐ 正文出现动画（issue 265）

               **卡片本身就是预览** —— 悬停/点击时卡片里那行示例文字播一次动画。
               没有单独预览框、没有播放按钮（煊 2026-11-09：不要占太多空间，简约点）。
               ====================================================== -->
          <div class="row col" data-testid="enter-anim-row">
            <div class="lab" style="margin-bottom:var(--sp-3)">
              <div class="t">{t().settings.enterAnim}</div>
              <div class="d">{t().settings.enterAnimHint}</div>
            </div>

            <!--
              ⚠️ **没有「启用」开关**（2026-11-09 煊拍）：
              「这个效果不是可以关闭的，而是默认就得选一个的。」

              这一刀同时消掉了「关掉 vs 选中」那整类冲突 ——
              原先 off 和"选了哪个"共用一个存储键，关掉就把选择覆盖了。
              现在只有"选哪个"一个维度。
            -->
            <div class="cards4">
              {#each ENTER_ANIMATION_META as m (m.id)}
                <button
                  type="button"
                  class="card4"
                  class:on={enterAnim.value === m.id}
                  data-enter={m.id}
                  onclick={() => enterAnim.set(m.id)}
                  onmouseenter={() => replayEnter(m.id)}
                >
                  <div class="hd"><b>{m.letter}</b><span>{enterLabel(m.id)}</span></div>
                  <div class="demo"><p class={enterSampleClass(m.id)}>{t().settings.enterAnimSample}</p></div>
                </button>
              {/each}
            </div>
          </div>

          {:else if activeSection === "shortcut"}
          <h2>{t().settings.navShortcut}</h2>
          <p class="sub">{t().settings.shortcutSub}</p>

          <div class="row col" data-testid="submit-mode-row">
            <div class="lab" style="margin-bottom:var(--sp-3)">
              <div class="t">{t().settings.submitMode}</div>
              <div class="d">{t().settings.submitModeHint}</div>
            </div>

            <!--
             No on/off switch, same rule as the enter-animation cards:
             it is not optional, one mode is always selected.
            -->
            <div class="cards4">
              {#each SUBMIT_MODE_ORDER as m (m)}
                <button
                  type="button"
                  class="card4"
                  class:on={submitMode.value === m}
                  data-submit-mode={m}
                  onclick={() => submitMode.set(m)}
                >
                  <div class="hd"><b>{submitKey(m)}</b><span>{submitLabel(m)}</span></div>
                  <div class="demo"><p>{submitHintText(m)}</p></div>
                </button>
              {/each}
            </div>
          </div>

          <!-- ⭐ 命令键位（#304 基建）—— 在「回车发送方式」**下面**，两块语义不同：
               上面是输入框行为偏好，这里是真正可配的键位。 -->
          <HotkeyPanel />

          {:else}
          <!-- ════════ 平台工具 ════════ -->
          <h2>{t().settings.navTools}</h2>
          <p class="sub">{t().settings.toolsSub}</p>

          <!-- ⭐ 平台工具清单：**从平台读**（不是前端写死的） -->
          {#each platformTools as tool (tool.name)}
            <!-- ⭐ 一张 tool 卡 —— **这里不认识任何 tool 的名字**。
                 查注册表：有专属组件用它，没有就走 GenericTool。
                 dev 调试区由 `ToolCard` 内部决定（`{#if DEV_MODE}` 只写在那里）。
                 ⇒ 加平台工具 = 加一条 core +（可选）登记一行 registry，这里一行不动。 -->
            {@const Entry = toolComponentFor(tool.name) ?? GenericTool}
            <Entry {tool} onDone={onClose} />
          {/each}
          {/if}

          </div>
        </main>
    </Sidebar.Provider>
  </Dialog.Content>
</Dialog.Root>


<style>
  /* ⚠️ 类名统一 `st-` 前缀：这个文件的样式跟全局 CSS 同处一个命名空间，
     前缀是防撞（v7 设计稿踩过 `.row` 撞 v6 的坑）。 */

  .sp {
    flex: 1;
  }

  .ic {
    width: 15px;
    text-align: center;
  }


  /**
   * 内容区外壳 —— **只管布局，不管间距**（2026-11-11 改）。
   *
   * 原来这里是 `padding: 26px 30px 30px; overflow: auto`（自己兼滚动）。
   * 加了面包屑 header 之后不够了：header 要被滚走、内容要自己滚。
   *
   * ⇒ 拆成两层：`.main` 负责 flex column，`.main-scroll` 负责内边距 + 滚动。
   *    （这也是 shadcn 官方 settings-dialog 的结构：`header` + `overflow-y-auto` 内容区）
   */
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .main-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 22px 30px 30px;
  }

  .main h2 {
    margin: 0 0 4px;
    font-size: var(--fs-body);
    font-weight: var(--fw-medium);
    color: var(--text-1);
  }

  .sub {
    margin: 0 0 22px;
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 20px;
    padding: 14px 0;
  }

  .lab {
    flex: 1;
    min-width: 0;
  }

  .lab .t {
    font-size: var(--fs-body);
    color: var(--text-1);
  }

  .lab .d {
    margin-top: 3px;
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .seg {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
  }

  .seg button {
    padding: 5px 15px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-name);
    cursor: pointer;
    transition: background 0.12s, color 0.12s;
  }

  .seg button:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .seg button.on {
    background: var(--pane-2);
    color: var(--text-1);
    font-weight: var(--fw-medium);
  }







  /* ══════════════════════════════════════════════════════════
     ⭐ 正文出现动画的四个卡片（issue 265）

     判据：**卡片本身就是预览** —— 不额外占地方（煊 2026-11-09）。
     所以示例文字高度钉死，动画不会把卡片撑开。
     ══════════════════════════════════════════════════════════ */
  .row.col {
    display: block;
    padding-top: var(--sp-4);
  }



  .cards4 {
    display: grid;
    /* ⚠️ minmax(0, 1fr) —— 不用 1fr：内容宽度会把列撑破（四张不等宽） */
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: var(--sp-2);
  }


  .card4 {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--sunken);
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    overflow: hidden;
    transition:
      border-color 0.12s,
      background-color 0.12s;
  }

  .card4:hover {
    border-color: var(--border-hi);
    background: var(--pane-2);
  }

  .card4.on {
    border-color: var(--accent);
    background: var(--pane-2);
    /* 用内阴影画第二道边 —— 比 outline 少一层盒模型影响 */
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .card4 .hd {
    display: flex;
    align-items: baseline;
    gap: var(--sp-1);
    font-size: var(--fs-meta);
    color: var(--text-4);
    min-width: 0;
  }

  .card4 .hd b {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    font-weight: var(--fw-strong);
    color: var(--text-2);
    flex: 0 0 auto;
  }

  .card4.on .hd b {
    color: var(--accent);
  }

  .card4 .hd span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /*
   * 示例文字 —— **高度钉死**。
   *
   * 不钉的话：B 的 translateY / C 的 scale 会在动画期间改变
   * 这段文字的**视觉高度**，四张卡片高度互相顶，整排跳动。
   * 用 em（跟着字号走）+ 两行截断，是最省的固定法。
   */
  .card4 .demo {
    height: 2.9em;
    overflow: hidden;
  }

  .card4 .demo p {
    margin: 0;
    font-size: var(--fs-meta);
    line-height: 1.45;
    color: var(--text-2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .tcard {
    margin-top: 18px;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--sunken-2);
  }

  .tc-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 9px;
    margin-bottom: 9px;
  }

  .badge {
    padding: 2px 7px;
    border: 1px solid var(--accent-line);
    border-radius: 5px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: var(--fs-meta);
  }

  .tc-head code {
    color: var(--text-1);
    font-family: var(--font-mono);
    font-size: var(--fs-body);
  }

  .who {
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  /**
   * 工具说明 —— 文字**来自平台**（`ToolDescriptor.description`）。
   * 现在用普通排版（不是等宽）：说明是自然语言，不是签名。
   * ⚠️ 将来 `ToolDescriptor` 加了参数 schema，这个块换成渲染签名（那时才用等宽）。
   */
  .tc-body {
    padding: 10px 12px;
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    background: var(--sunken);
    color: var(--text-2);
    font-size: var(--fs-meta);
    line-height: var(--lh-loose);
  }

  .tc-foot {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 11px;
  }

  .btn {
    padding: 5px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    background: var(--pane-2);
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .btn:hover {
    background: var(--hover);
  }

  .hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ── ⭐ dev 调试区（工具卡内部，只在 dev 构建里存在）──
   *
   * 视觉上跟"设置"部分拉开：虚线框 + 灰底 + 一个 dev 角标。
   * 目的：让人一眼看出"这块不是设置，是调试"。
   */
  .st-dbg {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: 12px;
    padding: 10px 12px;
    border: 1px dashed var(--border);
    border-radius: var(--r-sm);
    background: var(--sunken);
  }
  .st-dbg-tag {
    font-size: 10px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-4);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 1px 5px;
  }
  .st-dbg-input {
    flex: 1;
    min-width: 220px;
    padding: 5px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: var(--fs-meta);
  }
  .st-dbg-input::placeholder {
    color: var(--text-4);
  }
  .st-dbg-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .said {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    /* 现在它挂在工具卡**外面**（可能有多张卡）⇒ 跟上面拉开点 */
    margin-top: 14px;
    padding: 9px 12px;
    border: 1px solid var(--accent-line);
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    color: var(--text-2);
    font-size: var(--fs-name);
  }

  .said .av {
    display: flex;
    flex: 0 0 20px;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: var(--accent);
    color: var(--pane);
    font-size: var(--fs-meta);
    font-weight: var(--fw-medium);
  }

  /* ════════════ ⭐ 账户节（2026-10-18） ════════════ */

  .grp-title {
    margin: 22px 0 2px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
    font-size: var(--fs-meta);
    letter-spacing: 0.05em;
    color: var(--text-4);
  }

  /* 身份块 */
  .id-block {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 14px 16px;
    border-radius: var(--r-pane);
    border: 1px solid var(--border);
    background: var(--sunken);
  }

  .big-av {
    width: 44px;
    height: 44px;
    flex: 0 0 44px;
    border-radius: var(--r-item);
    display: grid;
    place-items: center;
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .id-block .who {
    flex: 1;
    min-width: 0;
  }

  .id-block .n {
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .id-block .m {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 3px;
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .pill {
    padding: 1px 7px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border);
    background: var(--pane-2);
    color: var(--text-3);
    font-size: var(--fs-label);
  }

  .pill.ok {
    border-color: var(--ok-line);
    background: var(--ok-bg);
    color: var(--ok);
  }

  /* 按钮 */
  .btn {
    padding: 6px 13px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-2);
    font-family: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .btn:hover {
    border-color: var(--border-hi);
    color: var(--text-1);
  }

  .btn.pri {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--pane);
    font-weight: var(--fw-medium);
  }

  .btn.danger {
    border-color: var(--danger-line);
    background: transparent;
    color: var(--danger);
  }

  .btn.sm {
    padding: 4px 10px;
    font-size: var(--fs-meta);
  }

  /* 额度条 */
  .quota {
    margin-top: 8px;
  }

  .quota .bar {
    height: 5px;
    border-radius: var(--r-sm);
    background: var(--sunken-2);
    overflow: hidden;
  }

  .quota .bar i {
    display: block;
    height: 100%;
    border-radius: var(--r-sm);
    background: var(--accent);
  }

  .quota .bar i.warn {
    background: var(--danger);
  }

  .quota .lb {
    display: flex;
    justify-content: space-between;
    margin-top: 5px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .lab .t b.accent {
    color: var(--accent);
    font-weight: var(--fw-strong);
  }

  /* 告急条 */
  .alert {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
    padding: 10px 13px;
    border-radius: var(--r-sm);
    border: 1px solid var(--accent-line);
    background: var(--accent-soft);
    font-size: var(--fs-meta);
    color: var(--text-1);
  }

  .alert .ic {
    color: var(--accent);
  }

  .alert .sp {
    flex: 1;
  }

  /* 未登录引导 */
  .gate {
    padding: 30px 20px 24px;
    text-align: center;
  }

  .gate .g-ic {
    width: 50px;
    height: 50px;
    margin: 0 auto 14px;
    border-radius: var(--r-pane);
    display: grid;
    place-items: center;
    font-size: var(--fs-title);
    border: 1px dashed var(--border-hi);
    background: var(--sunken);
    color: var(--text-4);
  }

  .gate h3 {
    margin-bottom: 6px;
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .gate p {
    max-width: 420px;
    margin: 0 auto 18px;
    font-size: var(--fs-meta);
    line-height: 1.7;
    color: var(--text-3);
  }

  .gate .acts {
    display: flex;
    justify-content: center;
    gap: 10px;
  }

  .gate-note {
    margin-top: 16px;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .dim {
    opacity: 0.46;
  }

  /* 链接 / 危险行 */
  .lnk {
    color: var(--accent);
    cursor: pointer;
    text-decoration: none;
    border-bottom: 1px dashed var(--accent-line);
  }

  .lnk.danger {
    color: var(--danger);
    border-bottom-color: var(--danger-line);
  }

  .danger-line {
    margin-top: 4px;
    padding-top: 9px;
    border-top: 1px solid var(--border-soft);
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* 开关 */

</style>
