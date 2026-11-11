<script lang="ts">
  /**
   * ⭐ PromptInput —— App2 的输入框（精简版，用 shadcn `InputGroup`）
   *
   * ## 跟原版 `MarkdownInput.svelte`（1656 行）的关系
   *
   * **这不是它的移植，是重写。** 原版那 1656 行里有一大半是编辑器功能：
   *
   * | 原版有 | 这里有 | 理由 |
   * |---|---|---|
   * | 附件（拖拽 / 粘贴 / 选择） | ❌ | 独立功能，先看布局 |
   * | @提及（agent / 文件补全） | ❌ | 同上 |
   * | Markdown 语法高亮 | ❌ | 同上 |
   * | 快捷键（回车发送四档） | ✅ 简化版 | 只做「回车发送 / Shift+回车换行」 |
   * | 自适应高度 | ✅ | textarea 自动长高，封顶 200px |
   * | 发送 / 停止按钮 | ✅ | 流式时变成「停止」 |
   * | 432 行 scoped CSS | **0 行** | 全靠 Tailwind + `InputGroup` |
   *
   * ## ⚠️ 为什么先做精简版
   *
   * 一上来对齐 1656 行，容易卡在「附件怎么搬」这种细节上，
   * 而真正要先确认的是**布局和视觉**：输入框多大、按钮在哪、跟消息区的关系。
   *
   * ⇒ 精简版跑通、形状点头之后，再逐项把功能补回去。
   */
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { ArrowUp, Square } from "@lucide/svelte";
  import { t } from "$lib/i18n/index.svelte";

  let {
    onSend,
    onStop,
    streaming = false,
    disabled = false,
    placeholder,
  }: {
    /** 发送 —— 拿到的是**原始文本**（trim 由调用方做，组件不改内容） */
    onSend: (text: string) => void;
    onStop: () => void;
    /** 正在流式 —— 发送按钮变成停止按钮 */
    streaming?: boolean;
    disabled?: boolean;
    placeholder?: string;
  } = $props();

  let text = $state("");
  let el = $state<HTMLTextAreaElement | null>(null);

  const canSend = $derived(text.trim().length > 0 && !streaming && !disabled);

  /**
   * 自适应高度 —— 最小 1 行，最大 200px（约 8 行），超过就滚动。
   *
   * ⚠️ 必须先归零再量 `scrollHeight`：不归零的话设过一次高之后
   *    scrollHeight 只会变大不会变小（textarea 内容变短时高度卡住）。
   */
  function autosize() {
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 200)}px`;
  }

  function submit() {
    if (!canSend) return;
    onSend(text);
    text = "";
    // 清空后要重新量，否则停在旧高度
    queueMicrotask(autosize);
  }

  function onKeydown(e: KeyboardEvent) {
    // ⚠️ 正在输入法组字时不能拦 —— 否则中文打字时回车选词会把消息发出去
    if (e.isComposing) return;
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  }
</script>

<div class="px-4 pb-4">
  <InputGroup.Root class="bg-card rounded-xl shadow-sm">
    <InputGroup.Textarea
      bind:ref={el}
      bind:value={text}
      {placeholder}
      rows={1}
      class="max-h-[200px] min-h-[52px] resize-none"
      oninput={autosize}
      {onkeydown}
      disabled={disabled}
    />

    <InputGroup.Addon align="inline-end">
      {#if streaming}
        <Button size="icon-sm" variant="secondary" onclick={onStop} aria-label={t().chat.stop}>
          <Square class="size-3.5" fill="currentColor" />
        </Button>
      {:else}
        <Button size="icon-sm" onclick={submit} disabled={!canSend} aria-label={t().chat.send}>
          <ArrowUp class="size-4" />
        </Button>
      {/if}
    </InputGroup.Addon>
  </InputGroup.Root>
</div>
