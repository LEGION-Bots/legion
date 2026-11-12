<script lang="ts">
  /**
   * 设置 · 快捷键 —— **2026-11-12 重做（#410 第 3 节）**。
   *
   * ## 两块，语义不同（这个区分不能丢）
   *
   * | 块 | 是什么 | 归谁 |
   * |---|---|---|
   * | 回车发送方式 | **输入框行为偏好** —— 不是键位映射 | 本节 |
   * | 命令键位 | **真正可配的键位表** | `HotkeyPanel` |
   *
   * 判据：回车发送方式**不该进 hotkey 表** —— 它没有「换成别的键」这回事，
   * 只有「回车到底干什么」这一个维度。混进键位表会让「冲突检测」失去意义。
   *
   * ## 这一版改了什么
   *
   * | | 改前 | 改后 |
   * |---|---|---|
   * | 页头 | 自带「快捷键 / 键盘怎么用」大标题 | **删掉** —— 面包屑已经显示了，重复 |
   * | 回车发送方式 | 四张裸 `<button>` 卡 | `ToggleGroup.Item` 承载 |
   * | 命令键位 | `HotkeyPanel` 自带 158 行 scoped CSS + 31 种老 token | 全换 shadcn + Tailwind |
   *
   * ⚠️ **`HotkeyPanel` 的逻辑一行没动** —— 搜索过滤 / 分组 / 录制状态机 /
   *    冲突检测 / 卸载收尾全部原样。只换模板和样式。
   *
   * ## 布局纪律（跟账户、外观两节一致）
   *
   * 每块内容包在 `Card` 里，卡片之间 `gap-5`（20px），
   * 卡片内边距 `--card-spacing`（20px）。**没有页头大标题**。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getSubmitModeStore } from "$lib/editor/submit-mode.svelte";
  import { SUBMIT_MODE_ORDER, type SubmitMode } from "$lib/editor/enter";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import HotkeyPanel from "$lib/components/HotkeyPanel.svelte";

  const submitMode = getSubmitModeStore();

  /**
   * 卡片上那个键位符号 —— 为什么用符号不用 A/B/C/D：
   * 这一栏是**键位设置**，用户扫一眼就该知道「这档要按什么」。
   *
   * ⚠️ `↵` vs `⏎`：前者表示「回车动作」（发送/双击），后者表示「回车换行」,
   *    让「只换行」那档一眼可辨。
   */
  function submitKey(m: SubmitMode): string {
    return m === "send" ? "↵"
      : m === "cmd-enter" ? "⌘↵"
      : m === "double-enter" ? "↵↵"
      : "⏎";
  }

  function submitLabel(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? s0.submitModeSend
      : m === "cmd-enter" ? s0.submitModeCmdEnter
      : m === "double-enter" ? s0.submitModeDoubleEnter
      : s0.submitModeNewline;
  }

  function submitHintText(m: SubmitMode): string {
    const s0 = t().settings;
    return m === "send" ? s0.submitModeSendHint
      : m === "cmd-enter" ? s0.submitModeCmdEnterHint
      : m === "double-enter" ? s0.submitModeDoubleEnterHint
      : s0.submitModeNewlineHint;
  }
</script>

<section class="flex flex-col gap-5" data-testid="shortcut-section">
  <!-- ① 回车发送方式：四选一，必选（没有「关闭」） -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="submit-mode-row">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.submitMode}</span>
        <span class="text-muted-foreground text-xs">{t().settings.submitModeHint}</span>
      </div>

      <!--
        ⚠️ `spacing={2}` 必须传 —— 默认 `spacing=0` 会走 ToggleGroup 的
           「连体分段」那套 class（`rounded-none` + `border-l-0`），
           四张卡会被切成一片一片的。

        ⚠️ 卡片样式跟外观页的动画卡**刻意保持一致**（无描边、bg-muted、
           选中加 ring）—— 同一个设置面板里两种卡片形态会显得很随意。
      -->
      <ToggleGroup.Root
        type="single"
        value={submitMode.value}
        onValueChange={(v) => v && submitMode.set(v as SubmitMode)}
        spacing={2}
        class="grid w-full grid-cols-4 gap-2.5 rounded-none"
        data-testid="submit-mode-cards"
      >
        {#each SUBMIT_MODE_ORDER as m (m)}
          <ToggleGroup.Item
            value={m}
            data-submit-mode={m}
            class="h-auto w-full flex-col items-stretch gap-2 rounded-[10px] bg-muted p-3 text-left transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
          >
            <div class="flex items-center gap-1.5">
              <b class="font-mono text-xs font-semibold">{submitKey(m)}</b>
              <span class="text-muted-foreground truncate text-[11.5px]">{submitLabel(m)}</span>
            </div>
            <!--
              ⚠️ `whitespace-normal` 必须加 —— ToggleGroup.Item 的基类
                 （toggleVariants）带 `whitespace-nowrap`，**会继承给子元素**。
                 不覆盖的话这行说明不换行，直接横向蹿出卡片。
            -->
            <div class="text-foreground/80 text-[11.5px] leading-snug whitespace-normal">
              {submitHintText(m)}
            </div>
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>
    </Card.Content>
  </Card.Root>

  <!--
    ② 命令键位

    ⚠️ `HotkeyPanel` 自己**不带外框**了 —— 它输出纯内容，由这里的 Card 包住。
       这样「布局归 section、功能归组件」，两边的职责不混。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4">
      <HotkeyPanel />
    </Card.Content>
  </Card.Root>
</section>
