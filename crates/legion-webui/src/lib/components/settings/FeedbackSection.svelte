<script lang="ts">
  /**
   * 设置 · 反馈（#1234 / #1557）
   *
   * ## 做什么
   *
   * 一个表单 → `submitFeedback` → `POST /api/v0/feedback`。
   *
   * | 字段 | 规则（#1557 §3） |
   * |---|---|
   * | 类型（`category`） | 可选：问题 / 建议 / 其它（煊 2026-12-15：带选择） |
   * | 内容（`message`） | ⚠️ 必填，1~2000 字 |
   * | 联系方式（`contact`） | 可选 ≤200 字 —— **不预填**（煊 2026-12-15：有人手机验证码登录，没有邮箱） |
   *
   * ⚠️ **不做上传图片**：`/api/v0/feedback` 只收 JSON、`feedbacks` 表没有附件列
   * （ten 在 #1557 里说的，煊已拍）。让人选了图才发现发不出去，比不做更糟。
   *
   * ## 成功 / 失败必须明说（硬要求）
   *
   * 「提交失败静默」= 用户以为提了，我们没收到 —— 比不做更糟。
   * 所以每个 `SubmitFeedbackResult` 分支都有**一句人话 toast**：
   *
   * | 结果 | 说什么 |
   * |---|---|
   * | `sent` | 已提交，谢谢你的反馈 |
   * | `queued`（断网/5xx） | 已保存在本机，稍后自动重试 |
   * | `queued`（429） | 提交有点频繁，稍后自动重试 |
   * | `queued`（401） | 反馈通道配置有问题，已保存在本机 |
   * | `invalid` | 写点内容 / 太长 / 没通过校验 |
   *
   * ⚠️ 成功清空表单；**失败不清空**（用户的字还在，不用重写）。
   */
  import { toast } from "svelte-sonner";
  import { t } from "$lib/i18n/index.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Field, FieldDescription, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import {
    CONTACT_MAX,
    FEEDBACK_CATEGORIES,
    MESSAGE_MAX,
    type FeedbackCategory,
  } from "$lib/feedback/payload";
  import { submitFeedback } from "$lib/feedback/submit";

  let message = $state("");
  let contact = $state("");
  /** 空串 = 没选（可选字段；没选就不进 body） */
  let category = $state<FeedbackCategory | "">("");
  let busy = $state(false);

  function categoryLabel(c: FeedbackCategory): string {
    const s = t().settings;
    if (c === "bug") return s.feedbackCatBug;
    if (c === "idea") return s.feedbackCatIdea;
    return s.feedbackCatOther;
  }

  async function submit(): Promise<void> {
    if (busy) return;
    busy = true;
    const s = t().settings;
    try {
      const r = await submitFeedback({
        message,
        category: category === "" ? null : category,
        contact,
      });

      if (r.kind === "sent") {
        toast.success(s.feedbackSent);
        message = "";
        contact = "";
        category = "";
        return;
      }

      if (r.kind === "queued") {
        if (r.why === "auth") toast.error(s.feedbackAuthFailed);
        else if (r.why === "rate-limited") toast.error(s.feedbackRateLimited);
        else toast.info(s.feedbackQueued);
        // ⚠️ 不清空表单：字已经留在本地队列里了，但用户可能想改改再发一遍
        return;
      }

      // invalid
      if (r.why === "empty") toast.error(s.feedbackEmpty);
      else if (r.why === "too-long") toast.error(s.feedbackTooLong(MESSAGE_MAX));
      else if (r.why === "contact-too-long") toast.error(s.feedbackContactTooLong(CONTACT_MAX));
      else toast.error(s.feedbackRejected);
    } finally {
      busy = false;
    }
  }
</script>

<div class="flex flex-col gap-4">
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="feedback-section">
      <div class="flex flex-col gap-0.5">
        <span class="text-sm">{t().settings.navFeedback}</span>
        <span class="text-muted-foreground text-xs">{t().settings.feedbackSub}</span>
      </div>

      <FieldGroup class="gap-4">
        <Field>
          <FieldLabel>{t().settings.feedbackCategoryLabel}</FieldLabel>
          <!--
            ⚠️ 用 ToggleGroup 而不是下拉：三选一，全部摊开比展开一个下拉更快。
            样式抄设置里「在场感知档位」那套（`GeneralSection.svelte`）。
          -->
          <ToggleGroup.Root
            type="single"
            value={category}
            onValueChange={(v) => (category = (v as FeedbackCategory) ?? "")}
            spacing={2}
            class="grid w-full grid-cols-3 gap-2.5 rounded-none"
            data-testid="feedback-category"
          >
            {#each FEEDBACK_CATEGORIES as c (c)}
              <ToggleGroup.Item
                value={c}
                data-feedback-category={c}
                class="h-auto w-full items-center justify-center rounded-[10px] bg-muted p-2.5 transition-shadow hover:shadow-sm data-[state=on]:ring-2 data-[state=on]:ring-ring"
              >
                <span class="text-[12px] font-medium whitespace-normal">{categoryLabel(c)}</span>
              </ToggleGroup.Item>
            {/each}
          </ToggleGroup.Root>
        </Field>

        <Field>
          <FieldLabel for="fb-message">{t().settings.feedbackMessageLabel}</FieldLabel>
          <Textarea
            id="fb-message"
            bind:value={message}
            rows={6}
            maxlength={MESSAGE_MAX}
            data-testid="feedback-message"
          />
          <FieldDescription>{t().settings.feedbackMessageHint(MESSAGE_MAX)}</FieldDescription>
        </Field>

        <Field>
          <FieldLabel for="fb-contact">{t().settings.feedbackContactLabel}</FieldLabel>
          <Input
            id="fb-contact"
            bind:value={contact}
            maxlength={CONTACT_MAX}
            autocomplete="off"
            placeholder={t().settings.feedbackContactPlaceholder}
            data-testid="feedback-contact"
          />
          <FieldDescription>{t().settings.feedbackContactHint}</FieldDescription>
        </Field>
      </FieldGroup>

      <div class="flex justify-end">
        <Button onclick={() => void submit()} disabled={busy} data-testid="feedback-submit">
          {busy ? t().settings.feedbackSubmitting : t().settings.feedbackSubmit}
        </Button>
      </div>
    </Card.Content>
  </Card.Root>
</div>
