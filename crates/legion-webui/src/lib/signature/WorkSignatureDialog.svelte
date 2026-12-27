<script lang="ts">
  /**
   * ⭐ **工作签名** 弹窗（2026-12-26，煊：「点击后打开这个 dialog，用户选一个」）。
   *
   * 照企业微信「工作签名」那个弹窗做的：
   *
   * ```text
   *  工作签名                                   ✕
   *  ┌───────────────────────────────────┐
   *  │ 💊 生病难受中                    ✕ │  ← 选中的那条（点 ✕ 清掉）
   *  └───────────────────────────────────┘
   *   空签名                                    ← 默认项（固定第一行，不在备选里）
   *   👨‍💻 疯狂打码中
   *   🗓 会议轰炸中
   *   📊 掉入PPT中
   *   💊 生病难受中
   *   🌴 休假充电中
   *   ✈️ 出差奔波中                          [编辑备选]
   *                                       [确定]
   * ```
   *
   * ## 交互
   *
   * - 点一条 ⇒ 选中（`draft`），上面那一行跟着换
   * - 「空签名」（默认项，固定第一行）⇒ `draft = ""`：没签名时它就是选中的那条，也用来清签名
   *   ⚠️ 它不在 `list` 里 —— 不落盘、不可删、不占 16 条名额
   * - 上面那行的 ✕ ⇒ **清掉签名**（`draft = ""`）
   * - 「编辑备选」⇒ 进入编辑态：每条右边出一个删除按钮，下面多一行「写一条自己的签名… + 添加」
   * - 「确定」⇒ 一次性提交（`setWorkSignature` + 需要时 `setWorkSignaturePresets`）并关掉
   *
   * ## ⚠️ 关掉 = 丢弃草稿（不提交）
   *
   * 跟 `AvatarPickerDialog` 同一个语义：**点确定才写**。
   * 两个写入口（签名 / 备选列表）各归各的入口，**不拼整份 `Preferences`**。
   *
   * ## ⚠️ 失败**不关**（同 `AvatarPickerDialog` #771）
   *
   * 写失败必须留在 dialog 里说出来 —— 关掉等于告诉用户「存好了」。
   */
  import { untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { cn } from "$lib/utils.js";
  import { Check, CircleSlash, Pencil, Plus, X } from "@lucide/svelte";
  import {
    addPresetToList,
    emojiForSignature,
    getWorkSignatureStore,
    MAX_SIGNATURE_CHARS,
    MAX_SIGNATURE_PRESETS,
  } from "./work-signature.svelte";

  let { open = $bindable(false) }: { open?: boolean } = $props();

  const signature = getWorkSignatureStore();

  /** 弹窗里正在选的那条（`""` = 没选 / 要清掉）。 */
  let draft = $state("");
  /** 弹窗里正在编辑的备选列表（草稿）。 */
  let list = $state<string[]>([]);
  /** 是否在编辑备选列表。 */
  let editing = $state(false);
  /** 「加一条」那条输入框。 */
  let adding = $state("");
  let saving = $state(false);
  let saveError = $state<string | null>(null);

  /**
   * 每次**打开**时从 store 重新铺草稿（关着的时候 store 变不该改草稿）。
   * ⚠️ 用 untrack 读 store —— 不然保存后 store 一变，effect 会把草稿又重置一次。
   */
  let wasOpen = false;
  $effect(() => {
    const o = open;
    if (o && !wasOpen) {
      untrack(() => {
        draft = signature.value;
        list = [...signature.presets];
        editing = false;
        adding = "";
        saveError = null;
      });
    }
    wasOpen = o;
  });

  /** 有没有改动（没改动 ⇒ 「确定」置灰）。 */
  const dirty = $derived(
    draft !== signature.value ||
      list.length !== signature.presets.length ||
      list.some((v, i) => v !== signature.presets[i]),
  );

  const listFull = $derived(list.length >= MAX_SIGNATURE_PRESETS);

  function pick(text: string) {
    draft = text;
  }

  function addPreset() {
    const next = addPresetToList(list, adding);
    if (next !== list) list = next;
    adding = "";
  }

  function removePreset(text: string) {
    list = list.filter((v) => v !== text);
  }

  async function save() {
    saving = true;
    saveError = null;
    try {
      if (draft !== signature.value) {
        await signature.setSignature(draft);
      }
      const sameList =
        list.length === signature.presets.length &&
        list.every((v, i) => v === signature.presets[i]);
      if (!sameList) {
        await signature.setPresets(list);
      }
      open = false;
    } catch (e) {
      // ⚠️ 失败**不关** —— 关掉等于告诉用户「存好了」
      saveError = e instanceof Error ? e.message : String(e);
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="sm:max-w-md" data-testid="work-signature-dialog">
    <Dialog.Header>
      <Dialog.Title>{t().settings.signatureDialogTitle}</Dialog.Title>
      <Dialog.Description>{t().settings.signatureDialogHint}</Dialog.Description>
    </Dialog.Header>

    <!-- 当前选中的那条（清掉 ⇒ 空，就不显示） -->
    {#if draft}
      <div
        class="bg-muted flex items-center gap-2 rounded-lg px-3 py-2"
        data-testid="signature-current"
      >
        <span class="text-base leading-none">{emojiForSignature(draft)}</span>
        <span class="flex-1 truncate text-sm">{draft}</span>
        <Button
          variant="ghost"
          size="icon-sm"
          onclick={() => (draft = "")}
          aria-label={t().settings.signatureClear}
          title={t().settings.signatureClear}
          data-testid="signature-clear"
        >
          <X />
        </Button>
      </div>
    {/if}

    <!-- 备选列表 -->
    <div class="-m-1 flex max-h-72 flex-col gap-1 overflow-y-auto p-1">
      <!-- ⭐ 空签名（默认项，固定第一行，不落盘、不可删）—— 点它 = 清签名 -->
      <Button
        variant="ghost"
        class={cn(
          "justify-start gap-2 font-normal",
          draft === "" ? "bg-accent text-accent-foreground" : "",
        )}
        data-testid="signature-option-none"
        aria-pressed={draft === ""}
        onclick={() => pick("")}
      >
        <CircleSlash class="size-4 shrink-0" />
        <span class="text-sm">{t().settings.signatureOptionNone}</span>
        {#if draft === ""}
          <Check class="ms-auto size-4" />
        {/if}
      </Button>
      {#if list.length === 0}
        <p class="text-muted-foreground py-4 text-center text-xs" data-testid="signature-empty">
          {t().settings.signatureEmptyList}
        </p>
      {/if}
      {#each list as item, i (item)}
        <div class="flex items-center gap-1">
          <Button
            variant="ghost"
            class={cn(
              "flex-1 justify-start gap-2 font-normal",
              draft === item ? "bg-accent text-accent-foreground" : "",
            )}
            data-testid="signature-option-{i}"
            aria-pressed={draft === item}
            onclick={() => pick(item)}
          >
            <span class="text-base leading-none">{emojiForSignature(item)}</span>
            <span class="truncate text-sm">{item}</span>
            {#if draft === item}
              <Check class="ms-auto size-4" />
            {/if}
          </Button>
          {#if editing}
            <Button
              variant="ghost"
              size="icon-sm"
              onclick={() => removePreset(item)}
              aria-label={t().settings.signatureRemove}
              title={t().settings.signatureRemove}
              data-testid="signature-remove-{i}"
            >
              <X />
            </Button>
          {/if}
        </div>
      {/each}
    </div>

    <!-- 加一条（只在编辑态） -->
    {#if editing}
      <div class="flex items-center gap-2">
        <Input
          bind:value={adding}
          maxlength={MAX_SIGNATURE_CHARS}
          placeholder={t().settings.signatureAddPlaceholder}
          data-testid="signature-add-input"
          onkeydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              addPreset();
            }
          }}
        />
        <Button
          variant="outline"
          onclick={addPreset}
          disabled={!adding.trim() || listFull}
          data-testid="signature-add"
        >
          <Plus />{t().settings.signatureAdd}
        </Button>
      </div>
    {/if}

    <Dialog.Footer class="sm:justify-between">
      <Button
        variant="ghost"
        size="sm"
        onclick={() => (editing = !editing)}
        data-testid="signature-edit-toggle"
      >
        <Pencil />
        {editing ? t().settings.signatureDoneEdit : t().settings.signatureEditList}
      </Button>
      <div class="flex items-center gap-3">
        {#if saveError}
          <p class="text-destructive text-[11.5px]" data-testid="signature-save-error">
            {t().settings.signatureSaveFailed(saveError)}
          </p>
        {/if}
        <Button onclick={() => void save()} disabled={!dirty || saving} data-testid="signature-confirm">
          {t().settings.signatureConfirm}
        </Button>
      </div>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
