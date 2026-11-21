<script lang="ts">
  /**
   * **标准 Tag Input** —— Enter / 逗号加，Backspace 删最后一个，点 × 删，粘贴拆分。
   *
   * ## 为什么抽成组件（issue #772）
   *
   * 这套逻辑原来**内联在新建表单里**（`PartnersSection.svelte` 一千行那个文件）。
   * 详情区的「评价」要能编辑 ⇒ 两处得用同一套 ⇒ 抽出来。
   *
   * ⚠️ **抄一遍不抽，两处行为迟早漂** —— 「同一控件两份实现」是本仓踩过的老坑。
   *    所以新建表单和详情区**共用这一个组件**，验收第 4 条就是「两处行为完全一致」。
   *
   * ## 判据（UI Anatomy `#tag-input`）
   *
   * · Enter / 分隔符加
   * · **Backspace 在空输入时删最后一个** —— 官方点名的「最常被忽略」那条，
   *   也是键盘用户**唯一**的删除路径
   * · 点 × 删
   *
   * ⚠️ **没有「+」按钮** —— 那不是标准，是想出来的。
   * ⚠️ 提示**不常驻**：正常时一个字都不显示。
   * ⚠️ **不预截断**（2026-10-25 煊：「哪有输完帮用户截断的」）——
   *    打第 6 个字就该看到那个字，同时提示变红，让他自己删。
   *    偷偷吞掉输入 = 用户以为打进去了、实际没有（最糟的一种）。
   *
   * ## ⚠️ 样式：为什么外框是「自己拼」而不是用 `InputGroup`
   *
   * 这个框里既有 chips 又有输入框，`InputGroup` 的 `h-8` 会把它压死。
   * 而且 `<Input>` 在这里是 chips 容器里的**一行文字入口**（跟着 chips 流），
   * 不是独立表单控件 —— 它自带的 `border` / `rounded` / `focus-visible:ring` 全要压掉。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { X } from "@lucide/svelte";

  let {
    tags = $bindable<string[]>([]),
    /** 可见的块标题（`null` = 外部已经有标题了，不画） */
    label = null,
    /** 是否画那句说明（详情区不画 —— 那里空间紧） */
    showDesc = true,
    /** testid 前缀：表单用 `""`（保持历史 testid），详情区用 `"detail-"` */
    idPrefix = "",
    /** 无障碍名 —— 没有可见 label 时（详情区）必须给 */
    ariaLabel = "",
  }: {
    tags?: string[];
    label?: string | null;
    showDesc?: boolean;
    idPrefix?: string;
    ariaLabel?: string;
  } = $props();

  /* ══════════ 上限（按码点算，不是 UTF-16 码元）══════════ */

  /** 单个标签的字数上限 */
  const TAG_ONE_MAX = 5;
  /** 标签个数上限 */
  const TAG_MAX = 5;

  let draft = $state("");
  let hintText = $state("");
  let hintIsErr = $state(false);

  const draftLen = $derived([...draft].length);
  const draftTooLong = $derived(draftLen > TAG_ONE_MAX);
  const full = $derived(tags.length >= TAG_MAX);

  /**
   * 刷提示。
   *
   * ⚠️ 顺序有讲究：**超长的优先级高于「满了」** —— 用户正在打第 6 个字时，
   *    该先告诉他「这个字多了」，而不是「已经 5 个了」。
   */
  function refreshHint() {
    if (draftTooLong) {
      hintIsErr = true;
      hintText = t().settings.tagTooLong(draftLen - TAG_ONE_MAX);
    } else if (full) {
      hintIsErr = false;
      hintText = t().settings.tagFull(TAG_MAX);
    } else {
      hintIsErr = false;
      hintText = ""; // 空 ⇒ 不渲染
    }
  }

  /** 把输入框里的文字加为标签。返回是否真的加了。 */
  function commit(): boolean {
    const v = draft.trim();
    if (!v) return false;

    // 超长 / 到上限 ⇒ 不加，提示已经有了
    if ([...v].length > TAG_ONE_MAX || tags.length >= TAG_MAX) {
      refreshHint();
      return false;
    }
    // 重复 ⇒ **说出来**，不静默吞
    if (tags.includes(v)) {
      hintIsErr = true;
      hintText = t().settings.tagDuplicate(v);
      return false;
    }
    tags = [...tags, v];
    draft = "";
    refreshHint();
    return true;
  }

  function removeAt(i: number) {
    tags = tags.filter((_, k) => k !== i);
    refreshHint();
  }

  function onkeydown(e: KeyboardEvent) {
    // ⭐ Enter 加标签。⚠️ 中文输入法组词中的 Enter 不算（isComposing）
    if (e.key === "Enter" && !e.isComposing) {
      e.preventDefault();
      commit();
      return;
    }
    // ⭐ **Backspace 在空输入时删最后一个**
    if (e.key === "Backspace" && draft === "" && tags.length > 0) {
      e.preventDefault();
      tags = tags.slice(0, -1);
      refreshHint();
    }
  }

  /** 打字打到分隔符 ⇒ 把前面那段直接变标签 */
  function oninput() {
    const m = draft.match(/[,，;；]/);
    if (m && m.index !== undefined) {
      draft = draft.slice(0, m.index);
      commit();
      return;
    }
    refreshHint();
  }

  /** 粘贴按逗号/分号/换行拆分（用户粘 "a, b, c" 期望三个标签） */
  function onpaste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData("text") ?? "";
    if (!/[,，;；\n]/.test(text)) return;

    e.preventDefault();
    const parts = text
      .split(/[,，;；\n]+/)
      .map((x) => x.trim())
      .filter(Boolean);

    let added = 0;
    let skipped = 0;
    const next = [...tags];
    for (const part of parts) {
      if (next.length >= TAG_MAX || [...part].length > TAG_ONE_MAX || next.includes(part)) {
        skipped++;
        continue;
      }
      next.push(part);
      added++;
    }
    tags = next;
    draft = "";
    refreshHint();
    // ⚠️ 跳过的部分要**说出来**，不能静默吞
    if (skipped) {
      hintIsErr = true;
      hintText = t().settings.tagPasteReport(added, skipped);
    }
  }
</script>

<div class="flex flex-col gap-1.5">
  {#if label}
    <span class="text-[12.5px] font-medium">{label}</span>
  {/if}
  {#if showDesc}
    <p class="text-muted-foreground -mt-0.5 text-[11.5px]">{t().settings.customDesc}</p>
  {/if}

  <!--
    ⚠️ 自己拼外框而不是用 InputGroup：这个框里既有 chips 又有输入框，
       InputGroup 的 h-8 会把它压死（换组件最容易丢的三样之一）。
  -->
  <div
    class="border-input focus-within:border-ring focus-within:ring-ring/50 flex min-h-8 flex-wrap items-center gap-1 rounded-lg border bg-transparent px-2 py-1.5 transition-colors focus-within:ring-3 {draftTooLong
      ? 'border-destructive'
      : ''}"
    data-testid="{idPrefix}chips"
  >
    {#each tags as tag, i (tag + i)}
      <Badge variant="secondary" class="gap-0 pr-0.5">
        {tag}
        <!--
          ⚠️ 用 `Button` 但把尺寸压到 3.5（14px）—— `icon-xs` 是 24px，
             会把 20px 高的 Badge 撑开。所有基类尺寸都要显式覆盖。
        -->
        <Button
          variant="ghost"
          size="icon-xs"
          class="text-muted-foreground hover:text-foreground size-3.5 min-w-0 rounded-sm p-0 hover:bg-transparent"
          data-testid="{idPrefix}tag-rm-{i}"
          aria-label={t().settings.tagRemove(tag)}
          title={t().settings.tagRemove(tag)}
          onclick={() => removeAt(i)}
        >
          <X class="size-3" />
        </Button>
      </Badge>
    {/each}
    <!--
      ⚠️ 用 `Input` 但把它的「独立控件」那套全压掉：`h-8` / `border` /
         `rounded-lg` / `px-2.5` / `focus-visible:ring` 一个不留。
         它在这里是 chips 容器里的**一行文字入口**（跟着 chips 流），
         不是表单控件 —— 保留任何一项都会把 chips 框撑变形。
         （裸 `<input>` 同样会被 check:tokens 拦，不是只有 `<button>`。）
    -->
    <Input
      class="placeholder:text-muted-foreground h-6 min-w-20 flex-1 rounded-none border-0 bg-transparent px-0 py-0 focus-visible:ring-0 md:text-sm"
      data-testid="{idPrefix}in-tag"
      bind:value={draft}
      oninput={oninput}
      onkeydown={onkeydown}
      onpaste={onpaste}
      placeholder={full ? t().settings.tagFull(TAG_MAX) : t().settings.customPlaceholder}
      disabled={full}
      aria-label={ariaLabel || label || t().settings.customSection}
      autocomplete="off"
    />
  </div>
  <!-- ⚠️ 提示不常驻：正常时一个字都不显示 -->
  {#if hintText}
    <p
      class="text-[11.5px] {hintIsErr ? 'text-destructive' : 'text-muted-foreground'}"
      data-testid="{idPrefix}tag-hint"
    >
      {hintText}
    </p>
  {/if}
</div>
