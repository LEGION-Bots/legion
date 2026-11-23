<!--
  ⭐ 聊天区的 empty 引导页（煊 2026-11-23）

  > 无 agent 的时候 聊天区不用显示输入框 应该改用一个 empty 引导页
  > 比如一个「新建你第一个伙伴」按钮 让用户点击直接打开伙伴 settings

  ## 这个组件只负责「画」，不判真假

  该显示哪一档由 `$lib/chat/no-agent-guide.ts` 的 `guideVariant()` 决定，
  真值表在它的测试里穷举。这一层拿到的就是最终结果，不再读 store。

  ## ⚠️ 四种处境不是一句话

  | variant | 说什么 | 有按钮吗 |
  |---|---|---|
  | `loading` | 「正在扫 profiles…」 | 不 |
  | `error` | 把失败原因**原样念出来** | 不 |
  | `pick` | 「未选择伙伴」（有，但没选中） | 不 |
  | `create` | 引导 + **「新建你第一个伙伴」** | 是 |

  前两档是「不知道」，第三档是「确定是空的」——
  把它们压成同一句「未选择伙伴」，用户会一直等一个不会出现的东西。

  ## ⚠️ 这里**不能有输入框**

  这是本组件存在的**主要理由**：没有可聊的人时，输入框长得能点、
  点了什么都不发生（#886 那个 P0 的症状）。现在这一档整块不出现，
  用户看到的是「下一步该干什么」，不是「一个用不了的框」。

  源码闸门 `no-agent-guide.test.ts` 会扫这个文件，出现
  `<MarkdownInput` / `<textarea` / `InputGroup` 就红。

  ## ⚠️ 按钮落在**唯一的那一处创建入口**

  `onCreate` 由 `App.svelte` 传进来，里面就是侧栏 `＋` 用的同一个
  `openPartnerSettings()`（`openSettings("partners")`）。
  这条也由闸门守着 —— 别在这里自己 `bus.emit` 一个「新建」，
  那会造成第二个创建入口。
-->
<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Plus, Sparkles, Loader2, AlertCircle } from "@lucide/svelte";
  import type { GuideVariant } from "$lib/chat/no-agent-guide";

  interface Props {
    /** 哪一档 —— 由 `guideVariant()` 算好传进来 */
    variant: GuideVariant;
    /** `error` 档要念的原因（其它档忽略） */
    errorText?: string;
    /** 点「新建你第一个伙伴」—— 由 App 接到 `openPartnerSettings()` */
    onCreate: () => void;
  }

  let { variant, errorText = "", onCreate }: Props = $props();
</script>

<div
  class="flex h-full flex-col items-center justify-center px-6 text-center"
  data-testid="no-agent-guide"
  data-variant={variant}
>
  {#if variant === "loading"}
    <!--
      ⚠️ 扫的过程中**别说「没有」** —— 那是「还不知道」。
      跟侧栏那个「正在扫 profiles…」是同一句话（`partners.loading`），
      同一个事实不该有两种说法。
    -->
    <div class="text-muted-foreground flex items-center gap-2 text-sm">
      <Loader2 class="size-4 animate-spin" />
      {t().partners.loading}
    </div>
  {:else if variant === "error"}
    <div class="text-destructive flex max-w-md flex-col items-center gap-2">
      <AlertCircle class="size-5" />
      <p class="text-sm font-medium">{t().partners.loadFailed}</p>
      <!-- 原因原样输出：这是给人排查用的，不是给人猜的 -->
      <p class="text-muted-foreground text-xs break-all">{errorText}</p>
    </div>
  {:else if variant === "pick"}
    <!-- 有伙伴、只是没选中 —— 这一档不给按钮（右侧栏就在旁边） -->
    <p class="text-muted-foreground text-sm">{t().chat.noSelection}</p>
  {:else}
    <!--
      ⭐ `create` —— 全新安装真正会看到的那一屏。

      视觉跟 shadcn 的 empty 一档：一个弱化圆底图标 + 标题 + 一句解释 + 一个主按钮。
      图标走 lucide（`Sparkles`），不手写 svg —— check:icons 那条纪律。
    -->
    <div class="bg-muted text-muted-foreground mb-4 flex size-14 items-center justify-center rounded-full">
      <Sparkles class="size-6" />
    </div>
    <h2 class="text-foreground text-base font-medium">{t().partners.empty}</h2>
    <p class="text-muted-foreground mt-1 max-w-xs text-sm">{t().chat.noAgentHint}</p>
    <Button class="mt-5" onclick={onCreate} data-testid="guide-create">
      <Plus class="size-4" />
      {t().chat.noAgentCta}
    </Button>
  {/if}
</div>
