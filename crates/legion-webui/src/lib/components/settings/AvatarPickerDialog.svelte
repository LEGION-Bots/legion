<script lang="ts">
  /**
   * ⭐ **换头像的 dialog**（2026-11-12，煊：「点击头像 Avatar 弹出一个 dialog
   * 里面列出来选择 替换刷新 就可以了」）。
   *
   * ## 刻意做得很小
   *
   * ```
   * 点头像 → 弹出来 → 选一个 → 保存 → 关掉
   * ```
   *
   * 没有「自定义路径」输入框、没有实时预览大图、没有撤销 ——
   * 那些都是「等真的不够用再加」。**22 个形状 × 6 个颜色 = 132 个组合**。
   *
   * ⚠️ **只有 settings/伙伴 的详情区头像会打开它**。
   *    侧栏、聊天头、消息里的头像**不响应点击** ——
   *    那些地方点一下应该是「切到那个 agent」或者「什么都不做」，
   *    不是弹设置框。
   *
   * ## ⚠️ 为什么形状和颜色是**分开选**
   *
   * 合在一起列（22×6=132 个格子）会变成一堵墙；分开是两次小选择，
   * 而且用户通常「先挑形状，再调颜色」。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { AVATAR_PRESETS, AVATAR_COLORS, type AvatarPreset } from "$lib/appearance/avatar-presets";
  import type { AvatarSpec } from "$lib/ipc/contract";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { cn } from "$lib/utils.js";

  let {
    /** 当前头像（`undefined` = 还没设过） */
    current,
    /** agent 的首字母（没设头像时的兜底，也是 dialog 里的预览兜底） */
    fallback,
    open = $bindable(false),
    /** 选好并确认 ⇒ 带着新 spec 回调 */
    onSave,
  }: {
    current?: AvatarSpec | null;
    fallback: string;
    open?: boolean;
    onSave: (spec: AvatarSpec) => void | Promise<void>;
  } = $props();

  /**
   * 候选：当前选中的形状 + 颜色。
   *
   * ⚠️ 打开 dialog 时**从 current 初始化**，不是每次都重置成第一个 ——
   *    否则「我只想换个颜色」的人得重新挑一遍形状。
   */
  let pickedPreset = $state<AvatarPreset>(AVATAR_PRESETS[0]);
  let pickedColor = $state<string>(AVATAR_COLORS[0]);

  // 每次打开时同步一次（`open` 变化 → 从 current 恢复）
  $effect(() => {
    if (!open) return;
    const c = current;
    if (c) {
      const found = AVATAR_PRESETS.find((p) => p.id === c.id);
      // ⚠️ 找不到（比如是用户从官网 Import 的自定义形状）⇒ 保留第一个，
      //    但不假装它就是当前那个 —— 预览走下面那个「当前」分支。
      if (found) pickedPreset = found;
      pickedColor = c.color ?? AVATAR_COLORS[0];
    } else {
      pickedPreset = AVATAR_PRESETS[0];
      pickedColor = AVATAR_COLORS[0];
    }
  });

  /** 预览用的 spec —— 就是「将要保存的那个」 */
  const previewSpec = $derived<AvatarSpec>({
    id: pickedPreset.id,
    path: pickedPreset.path,
    eyes: pickedPreset.eyes,
    color: pickedColor,
  });

  let saving = $state(false);
  /**
   * 存失败的原因（`null` = 没失败）。
   *
   * ⚠️ 为什么需要有这个（issue #771）：`onSave` 是父组件给的，它能 throw
   *   （比如 `updateAgentAvatar` 报错）。以前这里没有任何 catch ——
   *   抛出后 `open = false` 根本跑不到，但异常会变成 unhandled rejection，
   *   用户在界面上**什么也看不到**，以为存好了。
   *   ⇒ 失败必须留在 dialog 里说出来，而且**不关**。
   */
  let saveError = $state<string | null>(null);

  async function save() {
    saving = true;
    saveError = null;
    try {
      await onSave(previewSpec);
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
  <Dialog.Content class="sm:max-w-lg" data-testid="avatar-picker">
    <Dialog.Header>
      <Dialog.Title>{t().settings.avatarPickTitle}</Dialog.Title>
      <Dialog.Description>{t().settings.avatarPickHint}</Dialog.Description>
    </Dialog.Header>

    <!-- ⭐ 预览：左边大图 + 右边「当前长什么样」的说明 -->
    <div class="flex items-center gap-4 py-2">
      <div class="bg-muted/40 flex size-20 shrink-0 items-center justify-center rounded-xl">
        <AgentAvatar avatar={previewSpec} {fallback} size={64} />
      </div>
      <div class="flex min-w-0 flex-col gap-0.5">
        <span class="text-sm font-medium">{t().settings.avatarPreviewLabel}</span>
        <span class="text-muted-foreground text-xs">{t().settings.avatarPreviewHint}</span>
      </div>
    </div>

    <!-- 形状 -->
    <div class="flex flex-col gap-2">
      <span class="text-sm">{t().settings.avatarShape}</span>
      <!--
        ⚠️ **8 列，不是 7**（2026-11-12 晚补齐到 22 个形状后调的）。

        22 个的排布：

        ```
        7 列 → 7 + 7 + 7 + 1   ← 最后一行孤零零一个，很难看
        8 列 → 8 + 8 + 6       ← 最均匀
        6 列 → 6 + 6 + 6 + 4
        ```

        宽度够：dialog `sm:max-w-lg`(512) 减 padding 后可用 ~464px，
        8 列每格 ~51px，装 32px 头像 + `p-1.5` 绰绰有余。
      -->
      <div class="grid grid-cols-8 gap-2">
        {#each AVATAR_PRESETS as p (p.id)}
          <!--
            ⚠️ 用 `Button` 基元而不是裸 `<button>` —— `check:tokens` 会拦裸元素
               （这条闸门上一节刚清到全绿，别再破）。
          -->
          <Button
            variant="ghost"
            class={cn(
              "bg-muted flex aspect-square h-auto w-full items-center justify-center rounded-lg p-1.5 transition-shadow",
              "hover:shadow-sm",
              pickedPreset.id === p.id ? "ring-2 ring-ring" : "",
            )}
            data-testid="avatar-shape-{p.id}"
            aria-pressed={pickedPreset.id === p.id}
            aria-label={p.id}
            onclick={() => (pickedPreset = p)}
          >
            <AgentAvatar
              avatar={{ id: p.id, path: p.path, eyes: p.eyes, color: pickedColor }}
              {fallback}
              size={32}
            />
          </Button>
        {/each}
      </div>
    </div>

    <!-- 颜色 -->
    <div class="flex flex-col gap-2">
      <span class="text-sm">{t().settings.avatarColor}</span>
      <div class="flex flex-wrap gap-2">
        {#each AVATAR_COLORS as c (c)}
          <Button
            variant="ghost"
            class={cn(
              "size-8 rounded-full p-0 transition-shadow hover:shadow-sm",
              pickedColor === c ? "ring-2 ring-ring ring-offset-2 ring-offset-background" : "",
            )}
            style="background: {c}"
            data-testid="avatar-color-{c.replace('#', '')}"
            aria-pressed={pickedColor === c}
            aria-label={c}
            onclick={() => (pickedColor = c)}
          ></Button>
        {/each}
      </div>
    </div>

    <Dialog.Footer>
      {#if saveError}
        <p class="text-destructive mr-auto text-[11.5px]" data-testid="avatar-save-error">
          {t().settings.avatarSaveFailed(saveError)}
        </p>
      {/if}
      <Button variant="outline" onclick={() => (open = false)} disabled={saving}>
        {t().settings.cancel}
      </Button>
      <Button onclick={() => void save()} disabled={saving} data-testid="avatar-save">
        {t().settings.save}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
