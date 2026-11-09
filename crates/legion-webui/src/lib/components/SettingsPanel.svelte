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

{#if open}
  <!-- 点遮罩关闭（点面板内部不关 —— 所以判断 target 是不是遮罩本身） -->
  <div class="ov" data-testid="settings-overlay" onclick={(e) => e.target === e.currentTarget && onClose()} role="presentation">
    <div class="sheet" role="dialog" aria-label={t().settings.title} aria-modal="true">
      <div class="sh-head">
        <span class="sh-title">{t().settings.title}</span>
        <span class="sp"></span>
        <button class="x" data-testid="settings-close" title={t().settings.close} onclick={onClose}>✕</button>
      </div>

      <div class="sh-body">
        <!-- 左：分类（只有「外观」有内容，其余是样子） -->
        <nav class="snav">
          <!-- ⭐ 账户组放最上（2026-10-18 煊拍：通用做法 —— 先是我，然后才是界面偏好） -->
          <div class="grp">{t().settings.groupAccount}</div>
          <button
            class="item"
            class:on={activeSection === "account"}
            data-testid="nav-account"
            onclick={() => (activeSection = "account")}
          ><span class="ic">●</span>{t().settings.navAccount}</button>
          <button
            class="item"
            class:on={activeSection === "partners"}
            data-testid="nav-partners"
            onclick={() => (activeSection = "partners")}
          ><span class="ic">◎</span>{t().settings.navPartners}</button>

          <div class="grp">{t().settings.groupInterface}</div>
          <button
            class="item"
            class:on={activeSection === "appearance"}
            onclick={() => (activeSection = "appearance")}
          ><span class="ic">◐</span>{t().settings.navAppearance}</button>
          <button
            class="item"
            class:on={activeSection === "shortcut"}
            data-testid="nav-shortcut"
            onclick={() => (activeSection = "shortcut")}
          ><span class="ic">⌨</span>{t().settings.navShortcut}</button>

          <div class="grp">{t().settings.groupPlatform}</div>
          <!-- ⭐ 平台工具（2026-10-17）：能看清单 + 能执行 -->
          <button
            class="item"
            class:on={activeSection === "tools"}
            data-testid="nav-tools"
            onclick={() => (activeSection = "tools")}
          ><span class="ic">◇</span>{t().settings.navTools}</button>
          <button class="item soon" disabled><span class="ic">⚙</span>{t().settings.navGeneral}<span class="tag">{t().settings.soon}</span></button>
          <button class="item soon" disabled><span class="ic">◈</span>{t().settings.navModel}<span class="tag">{t().settings.soon}</span></button>
          <!-- ⚠️ 授权先不做（煊：D14 授权表复杂，先搭好 panel 的样） -->
          <button class="item soon" disabled><span class="ic">⛨</span>{t().settings.navAuth}<span class="tag">{t().settings.soon}</span></button>

          <div class="grp">{t().settings.groupAbout}</div>
          <button class="item soon" disabled><span class="ic">ⓘ</span>{t().settings.navAbout}<span class="tag">{t().settings.soon}</span></button>
        </nav>

        <!-- 右：内容 -->
        <div class="main">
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
            <div class="seg" data-testid="theme-seg">
              {#each THEME_MODES as m (m)}
                <button
                  class:on={theme.mode === m}
                  data-mode={m}
                  onclick={() => theme.set(m)}
                >{modeName(m)}</button>
              {/each}
            </div>
          </div>

          <!-- 效果预览：让「主题」这个设置可见（不是抽象名字） -->
          <div class="prev">
            <span class="pv-lab">{t().settings.preview}</span>
            <div class="sw">
              <i style="background:var(--app-bg)"></i>
              <i style="background:var(--pane)"></i>
              <i style="background:var(--accent)"></i>
              <i style="background:var(--text-1)"></i>
            </div>
            <span class="pv-txt">{t().settings.previewText} <small>· {t().settings.previewSecondary}</small></span>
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
      </div>
    </div>
  </div>
{/if}

<style>
  /* ⚠️ 类名统一 `st-` 前缀：这个文件的样式跟全局 CSS 同处一个命名空间，
     前缀是防撞（v7 设计稿踩过 `.row` 撞 v6 的坑）。 */

  .ov {
    position: absolute;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: center;
    justify-content: center;
    /* ⭐ 用项目的遮罩 token（`--scrim`，浅/深各一档）——
       我原来凭手感配了 0.42，而项目**早就有**这个语义的 token。
       （同 AGENTS.md §2.4：散值要归到 token，不是新写一个） */
    background: var(--scrim);
    -webkit-backdrop-filter: blur(4px);
    backdrop-filter: blur(4px);
    animation: st-fade 0.18s ease-out;
  }

  @keyframes st-fade {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  .sheet {
    width: 1120px;
    height: 720px;
    /* ⭐ 面板尺寸 1120×720 —— **不按内容自动大小**（煊：留白就留白，以后会丰满） */
    max-width: calc(100% - 72px);
    max-height: calc(100% - 72px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--pane);
    border-radius: var(--r-pane);
    box-shadow:
      var(--shadow-pop),
      0 0 0 1px var(--border-strong);
    animation: st-rise 0.2s cubic-bezier(0.2, 0.8, 0.3, 1);
  }

  @keyframes st-rise {
    from {
      transform: translateY(8px) scale(0.99);
      opacity: 0.6;
    }
    to {
      transform: none;
      opacity: 1;
    }
  }

  .sh-head {
    flex: 0 0 50px;
    height: 50px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 14px 0 18px;
    border-bottom: 1px solid var(--border);
  }

  .sh-title {
    font-size: var(--fs-name);
    font-weight: var(--fw-medium);
    color: var(--text-1);
  }

  .sp {
    flex: 1;
  }

  .x {
    width: 26px;
    height: 26px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--text-3);
    font-size: var(--fs-meta);
    line-height: 1;
    cursor: pointer;
  }

  .x:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .sh-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .snav {
    flex: 0 0 196px;
    width: 196px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 12px 10px;
    border-right: 1px solid var(--border);
    overflow: auto;
  }

  .grp {
    padding: 9px 8px 6px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .item {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-body);
    text-align: left;
    cursor: pointer;
  }

  .item:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .item.on {
    background: var(--accent-soft);
    color: var(--accent-text);
    font-weight: var(--fw-medium);
  }

  .item.soon,
  .item.soon:hover {
    background: transparent;
    color: var(--text-5);
    cursor: default;
  }

  .ic {
    width: 15px;
    text-align: center;
  }

  .tag {
    margin-left: auto;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .main {
    flex: 1;
    min-width: 0;
    padding: 26px 30px 30px;
    overflow: auto;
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

  .prev {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 12px;
    padding: 11px 14px;
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    background: var(--sunken);
  }

  .pv-lab {
    flex: 0 0 auto;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .sw {
    display: flex;
    gap: 6px;
  }

  .sw i {
    display: block;
    width: 26px;
    height: 26px;
    border-radius: 6px;
    /* ⚠️ 用 `--border-strong` 而不是 `--border` —— 前两格（app-bg / pane）
       在浅色下本来就接近白，淡边框下**看不出边界**（实测发现的）。 */
    box-shadow: 0 0 0 1px var(--border-strong);
  }

  .pv-txt {
    margin-left: auto;
    font-size: var(--fs-name);
    color: var(--text-1);
  }

  .pv-txt small {
    color: var(--text-3);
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
  .sw {
    position: relative;
    width: 34px;
    height: 19px;
    flex: 0 0 34px;
    border-radius: var(--r-sm);
    background: var(--border-strong);
  }

  .sw i {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 15px;
    height: 15px;
    border-radius: var(--r-sm);
    background: var(--pane-2);
  }
</style>
