<script lang="ts">
  /**
   * ⭐ 键位面板 —— Settings →「快捷键」页的**下半部分**。
   *
   * ⚠️ **不碰上半部分**：阿呆 PR #305 已经做了「回车发送方式」四档（`submitMode`），
   * 那部分是他的，这里只管「命令键位」。
   *
   * 判据：两块东西**语义不同** ——
   * - 回车发送方式 = **输入框行为偏好**（不是键位映射，不该进 hotkey 表）
   * - 本节 = 真正的**可配键位**
   */
  import { onDestroy } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { getHotkeyStore } from "$lib/hotkeys/index.svelte";
  // ⚠️ 2026-11-12：去掉了 `parseCombo` / `stringifyCombo` —— 它们原来就是**死 import**
  //    （只在 import 那行出现过一次，全文件没用）。不是这次改坏的。
  import { comboFromEvent } from "$lib/hotkeys/combo";
  import { beginRecording, endRecording } from "$lib/hotkeys/dispatcher";
  import { GROUP_LABEL_KEY, COMMAND_BY_ID } from "$lib/hotkeys/registry";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";

  const hs = getHotkeyStore();

  let query = $state("");
  /** 正在录制的命令 id（null = 没在录） */
  let recording = $state<string | null>(null);
  /** 录制的实时预览（只按了修饰键时显示） */
  let preview = $state("");

  /** 按搜索词过滤后的分组 */
  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return hs
      .groups()
      .map((g) => ({
        ...g,
        commands: g.commands.filter((c) => {
          if (!q) return true;
          // 中英文都要能搜（labelKey 是结构化的，不能搜；搜译文）
          const label = labelOf(c.labelKey).toLowerCase();
          return label.includes(q) || c.text.toLowerCase().includes(q);
        }),
      }))
      .filter((g) => g.commands.length > 0);
  });

  const total = $derived(filtered.reduce((n, g) => n + g.commands.length, 0));

  /** 把 `settings.hotkeys.cmd.chatAbort` 翻成当前语言的文案 */
  function labelOf(key: string): string {
    // key 形如 `settings.hotkeys.cmd.x` / `settings.hotkeys.group.x`
    const parts = key.split(".");
    // ⚠️ 不用通用路径求值（会丢类型安全）；这里只认我们自己造的两段
    const s = t().settings as unknown as Record<string, unknown>;
    const hk = s.hotkeys as Record<string, unknown> | undefined;
    if (!hk) return key;
    const leaf = parts[parts.length - 1];
    const bucket = hk[parts[parts.length - 2]] as Record<string, string> | undefined;
    return bucket?.[leaf] ?? leaf;
  }

  /** 冲突提示里显示的「另一个命令」的名字 */
  function otherName(id: string): string {
    const def = COMMAND_BY_ID.get(id);
    return def ? labelOf(def.labelKey) : id;
  }

  function startRecord(id: string) {
    if (recording) stopRecord();
    recording = id;
    preview = "";
    beginRecording();
  }

  function stopRecord() {
    if (!recording) return;
    recording = null;
    preview = "";
    endRecording();
  }

  /**
   * 录制时的按键处理。
   *
   * ⚠️ 用 `window` 捕获（**capture = true**）—— 否则输入框里的按键
   * 会被组件自己吃掉，录不到。全局派发器已经被 `beginRecording` 暂停，
   * 所以这里捕获是安全的。
   */
  function onKeyDown(e: KeyboardEvent) {
    if (!recording) return;

    // Esc 取消（不改变绑定）
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      stopRecord();
      return;
    }

    e.preventDefault();
    e.stopPropagation();

    const combo = comboFromEvent(
      { key: e.key, metaKey: e.metaKey, ctrlKey: e.ctrlKey, altKey: e.altKey, shiftKey: e.shiftKey },
      hs.platform,
    );

    // 只按了修饰键 ⇒ 显示预览，等主键
    if (!combo) {
      preview = [e.metaKey && "⌘", e.ctrlKey && "⌃", e.altKey && "⌥", e.shiftKey && "⇧"]
        .filter(Boolean)
        .join("");
      return;
    }

    const id = recording;
    stopRecord();
    // ⚠️ 不 await —— 但错误要处理（`invalid` 时什么都不做，用户看到键位没变）
    void hs.setKey(id, combo);
  }

  /** 点键位：没在录 ⇒ 开始录；已在录同一个 ⇒ 取消 */
  function clearKey(id: string) {
    if (recording === id) {
      stopRecord();
      return;
    }
    startRecord(id);
  }

  /*
   * ⚠️ 组件卸载时必须收尾 —— 否则 `recordingDepth` 停在 1，
   *    全局派发器永久不工作（整个应用的快捷键全废，而且很难查）。
   */
  onDestroy(() => {
    if (recording) stopRecord();
  });
</script>

<!--
  ⚠️ 用 capture 阶段听：输入框里的按键会被组件自己吃掉，冒泡到不了这里。
  全局派发器已经被 `beginRecording` 暂停，所以捕获是安全的。

  ⚠️ **一个组件只能有一个 `<svelte:window>`** —— 所以 `onbeforeunload`
  也挂在这一个上（unload 时同样要收尾，否则 recordingDepth 停住）。
-->
<svelte:window
  onkeydowncapture={onKeyDown}
  onbeforeunload={() => { if (recording) endRecording(); }}
/>

<!--
  ⚠️ **本组件不带外框**（2026-11-12 重做）—— 它输出纯内容，
     由 `ShortcutSection` 的 `<Card>` 包住。
     判据：布局归 section，功能归组件。

  ⚠️ `<svelte:window>` 和录制浮层留在组件里 —— 它们是**行为**，不是布局。
-->
<div class="flex flex-col gap-4" data-testid="hotkey-panel">
  <!-- 标题行：命令键位 + 数量 + 搜索 -->
  <div class="flex items-center gap-3">
    <span class="text-sm">{t().settings.hotkeys.title}</span>
    <span class="text-muted-foreground text-xs">{t().settings.hotkeys.count(total)}</span>
    <Input
      type="search"
      placeholder={t().settings.hotkeys.search}
      bind:value={query}
      class="ml-auto h-8 w-56"
      data-testid="hotkey-search"
    />
  </div>

  <!-- 分组列表 -->
  <div class="flex flex-col gap-3">
    {#each filtered as g (g.group)}
      <div class="flex flex-col gap-0.5">
        <div class="text-muted-foreground px-2 py-1 text-xs font-medium">
          {labelOf(GROUP_LABEL_KEY[g.group])}
        </div>
        {#each g.commands as c (c.id)}
          {@const clash = hs.conflictFor(c.id)}
          <div
            class="hover:bg-muted/60 flex items-center gap-3 rounded-lg px-2 py-1.5 transition-colors"
            data-testid="hotkey-row"
            data-cmd={c.id}
          >
            <span class="min-w-0 flex-1 truncate text-sm">{labelOf(c.labelKey)}</span>

            <!--
              键位胶囊 —— 三种状态用 Button 的三个现成 variant，不手写颜色：
                · 正常   ⇒ outline
                · 录制中 ⇒ default（醒目，用户要知道「现在在听你按键」）
                · 冲突   ⇒ destructive（软红）

              ⚠️ `font-mono` 保留 —— 「键帽」必须是等宽字体，不然 ⌘ 和字母
                 宽度不一致，一组键位看着会歪。
              ⚠️ `min-w-16`：让「未绑定」和「⌘.」两种宽度不一的胶囊右边缘对齐。
            -->
            <Button
              variant={clash != null ? "destructive" : recording === c.id ? "default" : "outline"}
              size="xs"
              class="min-w-16 shrink-0 font-mono"
              onclick={() => clearKey(c.id)}
              title={t().settings.hotkeys.hint}
              data-testid="hotkey-kbd"
            >
              {#if recording === c.id}
                {preview || t().settings.hotkeys.recording}
              {:else if c.text}
                {c.text}
              {:else}
                <span class="text-muted-foreground font-sans">{t().settings.hotkeys.unbound}</span>
              {/if}
            </Button>
          </div>

          {#if clash}
            <div class="text-destructive px-2 text-xs" data-testid="hotkey-clash">
              ⚠ {t().settings.hotkeys.clash(otherName(clash.others[0]))}
            </div>
          {/if}
        {/each}
      </div>
    {:else}
      <div class="text-muted-foreground py-8 text-center text-sm">
        {t().settings.hotkeys.empty}
      </div>
    {/each}
  </div>

  <!-- 底部：提示 + 恢复默认 -->
  <div class="flex items-center justify-between gap-3 border-t pt-3">
    <span class="text-muted-foreground text-xs">{t().settings.hotkeys.hint}</span>
    <Button variant="outline" size="sm" onclick={() => void hs.resetAll()} data-testid="hotkey-reset-all">
      {t().settings.hotkeys.resetAll}
    </Button>
  </div>
</div>

<!-- 录制中的浮层提示 -->
{#if recording}
  <div
    class="bg-foreground text-background fixed bottom-4 left-1/2 z-50 flex -translate-x-1/2 items-center gap-2 rounded-lg px-3 py-1.5 text-xs shadow-lg"
    data-testid="hotkey-recbar"
  >
    <span>{t().settings.hotkeys.recordingHint}</span>
    <kbd class="bg-background/20 rounded px-1.5 py-0.5 font-mono">{preview || "…"}</kbd>
  </div>
{/if}
