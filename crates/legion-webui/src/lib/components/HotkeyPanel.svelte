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
  import { parseCombo, stringifyCombo, comboFromEvent } from "$lib/hotkeys/combo";
  import { beginRecording, endRecording } from "$lib/hotkeys/dispatcher";
  import { GROUP_LABEL_KEY, COMMAND_BY_ID } from "$lib/hotkeys/registry";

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

<div class="hk" data-testid="hotkey-panel">
  <div class="hk-hd">
    <div class="hk-t">{t().settings.hotkeys.title}</div>
    <div class="hk-cnt">{t().settings.hotkeys.count(total)}</div>
    <input
      class="hk-search"
      type="search"
      placeholder={t().settings.hotkeys.search}
      bind:value={query}
      data-testid="hotkey-search"
    />
  </div>

  {#each filtered as g (g.group)}
    <div class="hk-group">
      <div class="hk-gt">{labelOf(GROUP_LABEL_KEY[g.group])}</div>
      {#each g.commands as c (c.id)}
        {@const clash = hs.conflictFor(c.id)}
        <div class="hk-row" data-testid="hotkey-row" data-cmd={c.id}>
          <span class="hk-name">{labelOf(c.labelKey)}</span>
          <span class="hk-sp"></span>
          <button
            class="hk-kbd"
            class:rec={recording === c.id}
            class:clash={clash != null}
            data-testid="hotkey-kbd"
            onclick={() => clearKey(c.id)}
            title={t().settings.hotkeys.hint}
          >
            {#if recording === c.id}
              {preview || t().settings.hotkeys.recording}
            {:else if c.text}
              {c.text}
            {:else}
              <span class="unbound">{t().settings.hotkeys.unbound}</span>
            {/if}
          </button>
        </div>
        {#if clash}
          <div class="hk-clash" data-testid="hotkey-clash">
            ⚠ {t().settings.hotkeys.clash(otherName(clash.others[0]))}
          </div>
        {/if}
      {/each}
    </div>
  {:else}
    <div class="hk-empty">{t().settings.hotkeys.empty}</div>
  {/each}

  <div class="hk-ft">
    <span>{t().settings.hotkeys.hint}</span>
    <button class="btn" onclick={() => void hs.resetAll()} data-testid="hotkey-reset-all">
      {t().settings.hotkeys.resetAll}
    </button>
  </div>
</div>

<!-- 录制中的浮层提示 -->
{#if recording}
  <div class="hk-rec" data-testid="hotkey-recbar">
    <span>{t().settings.hotkeys.recordingHint}</span>
    <kbd>{preview || "…"}</kbd>
  </div>
{/if}

<style>
  /* ⚠️ 类名统一 `hk-` 前缀 —— 通用词（如 `.row` `.item`）会撞车（踩过） */
  .hk {
    margin-top: var(--sp-5);
    border-top: 1px solid var(--border-soft);
    padding-top: var(--sp-4);
  }
  .hk-hd {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    margin-bottom: var(--sp-3);
  }
  .hk-t {
    font-size: var(--fs-body);
    font-weight: 600;
    color: var(--text-1);
  }
  .hk-cnt {
    font-size: var(--fs-small);
    color: var(--text-4);
  }
  .hk-search {
    margin-left: auto;
    width: 200px;
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-small);
    padding: var(--sp-1) var(--sp-2);
    outline: none;
  }
  .hk-search:focus {
    border-color: var(--accent-line);
    background: var(--pane-2);
  }
  .hk-search::placeholder {
    color: var(--text-5);
  }

  .hk-group {
    margin-top: var(--sp-3);
  }
  .hk-gt {
    font-size: var(--fs-micro);
    color: var(--text-5);
    text-transform: uppercase;
    letter-spacing: 0.8px;
    padding: 0 var(--sp-1) var(--sp-1);
  }
  .hk-row {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-1);
    border-radius: var(--r-sm);
  }
  .hk-row:hover {
    background: var(--hover);
  }
  .hk-name {
    font-size: var(--fs-body);
    color: var(--text-1);
  }
  .hk-sp {
    flex: 1;
  }
  .hk-kbd {
    min-width: 64px;
    justify-content: center;
    display: inline-flex;
    align-items: center;
    font-family: var(--font-mono);
    font-size: var(--fs-small);
    line-height: 1;
    color: var(--text-2);
    background: var(--sunken);
    border: 1px solid var(--border-strong);
    border-bottom-width: 2px;
    border-radius: var(--r-sm);
    padding: var(--sp-1) var(--sp-2);
    cursor: pointer;
    white-space: nowrap;
  }
  .hk-kbd:hover {
    border-color: var(--border-hi);
    color: var(--text-1);
    background: var(--pane-2);
  }
  .hk-kbd.rec {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }
  .hk-kbd.clash {
    background: var(--danger-bg);
    border-color: var(--danger-line);
    color: var(--danger);
  }
  .unbound {
    color: var(--text-5);
    font-style: italic;
    font-family: var(--font-sans);
  }
  .hk-clash {
    font-size: var(--fs-small);
    color: var(--danger);
    padding: 0 var(--sp-1) var(--sp-1);
  }
  .hk-empty {
    padding: var(--sp-5) 0;
    text-align: center;
    color: var(--text-5);
    font-size: var(--fs-small);
  }
  .hk-ft {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    margin-top: var(--sp-4);
    padding-top: var(--sp-3);
    border-top: 1px solid var(--border-soft);
    font-size: var(--fs-small);
    color: var(--text-4);
  }
  .hk-ft .btn {
    margin-left: auto;
  }
  .hk-rec {
    position: fixed;
    bottom: var(--sp-5);
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-4);
    background: var(--pane-2);
    border: 1px solid var(--accent-line);
    border-radius: var(--r-item);
    box-shadow: var(--shadow-pop);
    font-size: var(--fs-small);
    color: var(--text-3);
    z-index: 200;
  }
  .hk-rec kbd {
    font-family: var(--font-mono);
    font-size: var(--fs-small);
    color: var(--accent);
    background: var(--accent-soft);
    padding: var(--sp-1) var(--sp-2);
    border-radius: var(--r-sm);
    min-width: 56px;
    text-align: center;
  }
</style>
