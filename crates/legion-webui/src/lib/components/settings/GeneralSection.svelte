<script lang="ts">
  /**
   * 设置 · 通用（#155）—— 第一张卡是**开机自启动**（#1719），它下面是**在场感知阈值**。
   *
   * ⚠️ 「第一张」是煊 2026-12-21 定的：开机自启动「是很常见的设置」，排最顶上。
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
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { getUserPresenceStore } from "$lib/presence/user-presence.svelte";
  import {
    formatDuration,
    MAIL_ATTACH_KEEP_DAYS_PRESETS,
    mailKeepDaysFromValue,
    mailKeepDaysValue,
    MCP_ATTACH_TTL_PRESETS,
    mcpTtlFromValue,
    mcpTtlValue,
    THRESHOLD_PRESETS,
    thresholdIndex,
  } from "$lib/presence/format";
  import {
    DEFAULT_DESKTOP_ACTIVITY_TTL,
    DESKTOP_ACTIVITY_TTL_OPTIONS,
  } from "$lib/desktop-activity/activity";

  const presence = getUserPresenceStore();

  /**
   * MCP attach 的 TTL（秒；`null` = 永久，就是默认）—— #1135。
   *
   * ⚠️ 真值在 `preferences.json`（落盘名 `mcpAttachTtlSecs`），而且**消费侧
   * 每 turn 现读盘**。这个变量只是界面显示用的副本 —— 写入一律走
   * `setMcpAttachTtlSecs` 那条 IPC（一个规则一个出口），不许自己拼
   * `writePreferences` 整份写回。
   */
  let attachTtl = $state<number | null>(null);

  /**
   * 消息附件缓存超时清理（天；`null` = 没设过 ⇒ 缺省 30 天）—— #1678 C2。
   *
   * ⚠️ 真值在 `preferences.json`（落盘名 `mailAttachKeepDays`），消费侧是
   * **传呼泵**在 sweep 节流点现读 ⇒ 改完**最多一小时**生效，不是立刻。
   * 写入一律走 `setMailAttachKeepDays` 那条 IPC（一个规则一个出口）。
   */
  let mailKeepDays = $state<number | null>(null);

  /**
   * 写入失败的原因（null = 没事）—— 李维斯 25922 nit 3。
   *
   * ⚠️ 后端的「读不出来 ⇒ 拒绝写入」是**故意**的（宁可不改，也不拿默认值盖掉其它设置）。
   * 不接住的话：用户点了档位、什么都不变、一个字也没有，看着像没点中。
   */
  let mailKeepErr = $state<string | null>(null);

  /**
   * 电脑操控活跃检测的阈值（秒）—— #1688。
   *
   * ⚠️ 真值在 `preferences.json`（落盘名 `desktopActivityTtlSecs`）；消费侧是
   * Rust 内存里那份（`set_desktop_activity_ttl_secs` 写完盘顺手写内存）⇒ 改完**当次生效**。
   */
  let desktopTtl = $state<number>(DEFAULT_DESKTOP_ACTIVITY_TTL);

  /**
   * agent turn 结束系统通知开关（2026-12-21）—— 全局一份。
   *
   * ⚠️ 真值在 `preferences.json`（落盘名 `notifyOnDone`）；默认开（缺键 = 开）。
   * 消费侧是 Rust 的 `TauriSink` 每 turn 现读盘 ⇒ 改完下一个 turn 生效。
   * 写入一律走 `setNotifyOnDone` 那条 IPC（一个规则一个出口）。
   */
  let notifyOnDone = $state(true);

  /**
   * 开机自启动开关（#1719）—— **真值在系统**（不是 `preferences.json`）。
   *
   * · Windows：`HKCU\…\Run` 的 `legion` 值 + 任务管理器的启用标记；macOS LaunchAgent；
   *   Linux XDG autostart。
   * · 进设置页现读 `autostartStatus`（Rust 那边是 `is_enabled()`）⇒ 在任务管理器里
   *   手动禁掉后回来显示「关」，不靠任何本地副本。默认关（系统里本来没条目）。
   * · 写入只走 `setAutostart`（一个规则一个出口）；回写的是**系统读回来**的实际值。
   */
  let autostart = $state(false);
  /** 写系统自启失败的原因（null = 没事）。dev 构建点开关会落到这里。 */
  let autostartErr = $state<string | null>(null);

  onMount(() => {
    void (async () => {
      // 读不到就用默认（永久）—— 跟 Rust 侧「读不出来按永久处理」同一条判据
      const prefs = await ipc.call("readPreferences", {}).catch(() => null);
      attachTtl = prefs?.mcpAttachTtlSecs ?? null;
      mailKeepDays = prefs?.mailAttachKeepDays ?? null;
      desktopTtl = prefs?.desktopActivityTtlSecs ?? DEFAULT_DESKTOP_ACTIVITY_TTL;
      // 通知开关：缺键 = 默认开（跟 Rust notify_enabled 同一口径）
      notifyOnDone = prefs?.notifyOnDone ?? true;
      // 开机自启动：读系统实际状态（不是 preferences）；读不到就当关
      autostart = await ipc.call("autostartStatus", {}).catch(() => false);
    })();
  });

  /** 改 TTL —— 返回值是**落盘后的实际值**，直接用它回写显示。 */
  async function pickTtl(secs: number | null): Promise<void> {
    attachTtl = await ipc.call("setMcpAttachTtlSecs", { secs });
  }

  /** 改附件保留天数 —— 返回值同样是**落盘后的实际值**。 */
  async function pickMailKeepDays(days: number | null): Promise<void> {
    mailKeepErr = null;
    try {
      mailKeepDays = await ipc.call("setMailAttachKeepDays", { days });
    } catch (e) {
      mailKeepErr = e instanceof Error ? e.message : String(e);
    }
  }

  /** 改阈值 —— 返回值是**落盘后的实际值**，直接用它回写显示。 */
  async function pickDesktopTtl(secs: number): Promise<void> {
    desktopTtl = await ipc.call("setDesktopActivityTtlSecs", { secs });
  }

  /** 改通知开关 —— 返回值是**落盘后的实际值**；null 不会发生（我们只传 true/false）。 */
  async function pickNotifyOnDone(enabled: boolean): Promise<void> {
    const actual = await ipc.call("setNotifyOnDone", { enabled });
    notifyOnDone = actual ?? true;
  }

  /** 改开机自启动 —— 返回值是**系统读回来的实际值**；失败（写不进 / dev 构建）把原因显示出来。 */
  async function pickAutostart(enabled: boolean): Promise<void> {
    autostartErr = null;
    try {
      autostart = await ipc.call("setAutostart", { enabled });
    } catch (e) {
      autostartErr = e instanceof Error ? e.message : String(e);
    }
  }

  /** 附件档位文案：`0` 走「永不清理」，其余是「N 天」。 */
  function mailKeepText(days: number): string {
    if (days === 0) return t().settings.mailKeepNever;
    return t().settings.mailKeepDays.replace("{n}", String(days));
  }

  /** 档位文案：`null` 走「永久」，其余复用在场感知那套 `formatDuration`。 */
  function ttlText(secs: number | null): string {
    if (secs === null) return t().settings.mcpTtlForever;
    return durationText(secs);
  }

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
  <!--
    ⭐ 开机自启动（#1719）—— 通用页**最顶上第一张卡**（煊 2026-12-21：「这是很常见的设置」）。

    ⚠️ 开关回显读的是**系统实际状态**（`autostartStatus` → `is_enabled()`），不是 preferences。
    ⚠️ 默认关：用户点了「开」才往系统里写自启项。
    ⚠️ 自启拉起来时**正常弹主窗**（不做静默进托盘 ⇒ 没有 argv 解析、没有 --autostart）。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="launch-at-login-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.autostartSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.autostartHint}</span>
      </div>

      <div class="flex flex-col gap-2">
        <span class="text-muted-foreground text-xs">{t().settings.autostartLabel}</span>
        <ToggleGroup.Root
          type="single"
          value={autostart ? "on" : "off"}
          onValueChange={(v) => v && void pickAutostart(v === "on")}
          spacing={2}
          class="grid w-full grid-cols-2 gap-2.5 rounded-none"
          data-testid="launch-at-login-cards"
        >
          <ToggleGroup.Item
            value="on"
            class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <span class="text-[12px] font-medium whitespace-normal">{t().settings.autostartOn}</span>
          </ToggleGroup.Item>
          <ToggleGroup.Item
            value="off"
            class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <span class="text-[12px] font-medium whitespace-normal">{t().settings.autostartOff}</span>
          </ToggleGroup.Item>
        </ToggleGroup.Root>
        <span class="text-muted-foreground text-[11.5px] leading-snug">
          {t().settings.autostartDetail}
        </span>
        {#if autostartErr}
          <span
            class="text-destructive text-[11.5px] leading-snug"
            data-testid="launch-at-login-err">{t().settings.autostartSaveFailed(autostartErr)}</span
          >
        {/if}
      </div>
    </Card.Content>
  </Card.Root>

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

  <!--
    ⭐ MCP 工具挂载（#1135）—— attach 的 TTL。

    ⚠️ 默认是「永久」（第一档），这是 owner 2026-11-27 定的：
        TTL 存在的理由是「占着 context」，而默认不该替用户收回能力。
    ⚠️ 1 分钟那一档是**验收必需**（同在场阈值第一档 10 秒的判据）。
    ⚠️ 抄的是上面在场阈值那套离散档位 —— 理由见 `format.ts` 的
        `MCP_ATTACH_TTL_PRESETS` 注释，别改成滑块。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="mcp-ttl-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.mcpTtlSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.mcpTtlSectionHint}</span>
      </div>

      <div class="flex flex-col gap-2">
        <span class="text-muted-foreground text-xs">{t().settings.mcpTtlLabel}</span>
        <ToggleGroup.Root
          type="single"
          value={mcpTtlValue(attachTtl)}
          onValueChange={(v) => v && void pickTtl(mcpTtlFromValue(v))}
          spacing={2}
          class="grid w-full grid-cols-3 gap-2.5 rounded-none"
          data-testid="mcp-ttl-cards"
        >
          {#each MCP_ATTACH_TTL_PRESETS as secs (mcpTtlValue(secs))}
            <ToggleGroup.Item
              value={mcpTtlValue(secs)}
              data-ttl-secs={secs === null ? "forever" : secs}
              class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
            >
              <span class="text-[12px] font-medium whitespace-normal">{ttlText(secs)}</span>
            </ToggleGroup.Item>
          {/each}
        </ToggleGroup.Root>
        {#if attachTtl === null}
          <span class="text-muted-foreground text-[11.5px] leading-snug">
            {t().settings.mcpTtlHintForever}
          </span>
        {/if}
      </div>
    </Card.Content>
  </Card.Root>

  <!--
    ⭐ 消息附件缓存超时清理（#1678 C2）—— 盘上 blob（收到的图片 / 文件）留多少天。

    ⚠️ 默认 30 天（跟 Rust 的 MAIL_ATTACH_KEEP_DAYS 同数）；「永不清理」= 0，
       不是一个值两个意思（缺键 / null 是 30 天）。
    ⚠️ 改完最多一小时生效（泵在 sweep 节流点现读）—— 文案别承诺「立刻」。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="mail-keep-days-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.mailKeepSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.mailKeepSectionHint}</span>
      </div>

      <div class="flex flex-col gap-2">
        <span class="text-muted-foreground text-xs">{t().settings.mailKeepLabel}</span>
        <ToggleGroup.Root
          type="single"
          value={mailKeepDaysValue(mailKeepDays)}
          onValueChange={(v) => v && void pickMailKeepDays(mailKeepDaysFromValue(v))}
          spacing={2}
          class="grid w-full grid-cols-4 gap-2.5 rounded-none"
          data-testid="mail-keep-days-cards"
        >
          {#each MAIL_ATTACH_KEEP_DAYS_PRESETS as days (days)}
            <ToggleGroup.Item
              value={mailKeepDaysValue(days)}
              data-keep-days={days === 0 ? "never" : days}
              class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
            >
              <span class="text-[12px] font-medium whitespace-normal">{mailKeepText(days)}</span>
            </ToggleGroup.Item>
          {/each}
        </ToggleGroup.Root>
        <span class="text-muted-foreground text-[11.5px] leading-snug">
          {mailKeepDays === 0
            ? t().settings.mailKeepHintNever
            : t().settings.mailKeepHintDefault}
        </span>
        {#if mailKeepErr}
          <span
            class="text-destructive text-[11.5px] leading-snug"
            data-testid="mail-keep-days-err">{t().settings.mailKeepSaveFailed(mailKeepErr)}</span
          >
        {/if}
      </div>
    </Card.Content>
  </Card.Root>

  <!--
    ⭐ 电脑操控活跃检测（#1688）—— 顶部那条指示条多久没动静就收起。

    ⚠️ 五档离散（跟 Rust 的 `TTL_OPTIONS` 一致：5/10/20/30/60）。
    ⚠️ 改完**当次生效**（这一个入口写盘 + 写内存）—— 跟上面两条不一样，不承诺「稍后」。
    ⚠️ 5 秒那一档是验收必需（同在场阈值第一档 10 秒的判据）。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="desktop-activity-ttl-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().desktopActivity.settingsSection}</span>
        <span class="text-muted-foreground text-xs">{t().desktopActivity.settingsSectionHint}</span>
      </div>

      <div class="flex flex-col gap-2">
        <span class="text-muted-foreground text-xs">{t().desktopActivity.settingsLabel}</span>
        <ToggleGroup.Root
          type="single"
          value={String(desktopTtl)}
          onValueChange={(v) => v && void pickDesktopTtl(Number(v))}
          spacing={2}
          class="grid w-full grid-cols-5 gap-2.5 rounded-none"
          data-testid="desktop-activity-ttl-cards"
        >
          {#each DESKTOP_ACTIVITY_TTL_OPTIONS as secs (secs)}
            <ToggleGroup.Item
              value={String(secs)}
              data-ttl-secs={secs}
              class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
            >
              <span class="text-[12px] font-medium whitespace-normal">
                {t().desktopActivity.seconds.replace("{n}", String(secs))}
              </span>
            </ToggleGroup.Item>
          {/each}
        </ToggleGroup.Root>
        <span class="text-muted-foreground text-[11.5px] leading-snug">
          {t().desktopActivity.settingsHint}
        </span>
      </div>
    </Card.Content>
  </Card.Root>

  <!-- ⭐ agent turn 结束系统通知开关（2026-12-21）—— 失焦时弹系统通知；声音归 Windows 系统 -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="notify-on-done-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.notifyOnDoneSection}</span>
        <span class="text-muted-foreground text-xs">{t().settings.notifyOnDoneHint}</span>
      </div>

      <div class="flex flex-col gap-2">
        <span class="text-muted-foreground text-xs">{t().settings.notifyOnDoneLabel}</span>
        <ToggleGroup.Root
          type="single"
          value={notifyOnDone ? "on" : "off"}
          onValueChange={(v) => v && void pickNotifyOnDone(v === "on")}
          spacing={2}
          class="grid w-full grid-cols-2 gap-2.5 rounded-none"
          data-testid="notify-on-done-cards"
        >
          <ToggleGroup.Item
            value="on"
            class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <span class="text-[12px] font-medium whitespace-normal">{t().settings.notifyOnDoneOn}</span>
          </ToggleGroup.Item>
          <ToggleGroup.Item
            value="off"
            class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <span class="text-[12px] font-medium whitespace-normal">{t().settings.notifyOnDoneOff}</span>
          </ToggleGroup.Item>
        </ToggleGroup.Root>
        <span class="text-muted-foreground text-[11.5px] leading-snug">
          {t().settings.notifyOnDoneDetail}
        </span>
      </div>
    </Card.Content>
  </Card.Root>
</section>
