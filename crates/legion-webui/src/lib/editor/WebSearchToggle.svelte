<script lang="ts">
  /**
   * ⭐ **联网搜索开关**（#855）—— 输入框左下角那个胶囊按钮。
   *
   * ## 为什么在输入框里，而不是设置页
   *
   * 这是**用户每一次都要做的决定**（「这条消息要不要联网查」），
   * 不是一次性配置。藏在设置里的代价，dsh 那次已经付过了：
   * 没有明显的控制面 ⇒ agent 自己扇出搜索把额度跑爆 ⇒ 用户骂惨。
   *
   * 形状：一个圆形图标按钮，跟左边的附件按钮同尺寸 —— 这一排是同类控件
   * （「这条消息怎么发出去」），尺寸统一比各自标新立异更重要。
   *
   * ⚠️ **不带文字，只有地球图标**（煊：文字不需要了，tooltip 就够）。
   * 代价说清：开着是实心主色、关着是描边 —— 状态靠**填充**认，不靠字。
   * 所以 `title` 和 `aria-label` 是这个名字的唯一出处，两处都不能省。
   *
   * ## ⚠️ 它**不**保证「关了就一定不花钱」
   *
   * 这只管 `legion-websearch`。机器上如果还挂着别家搜索 MCP
   * （`volcengine-search` 之类），agent 换那个照样花 —— 只是花用户自己的第三方 key。
   * 所以按钮的 `title` 只说自己这一件事，别写成「不花钱」的承诺。
   *
   * ## ⚠️ 生效在**下一个 turn**
   *
   * 前端写的是 `preferences.json`；Rust 在 `Stage::TurnStart` 才读它对齐工具表。
   * ⇒ 点了开关、发出去的那条消息，那一轮就带上（感知上是实时的）；
   * 而正在跑的这一轮不受影响（它的 `tools` 早发出去了）。
   */
  import { Globe } from "@lucide/svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { getWebSearchStore } from "./websearch.svelte";

  let {
    /**
     * **看着哪个 agent 的开关** —— 这个开关是 per-agent 的（一个 agent 一格）。
     *
     * `null` = 还没有 agent ⇒ 按钮禁用、显示为关。
     */
    agentId = null,
    /** 没有 agent 时禁用（跟附件按钮同一个门） */
    disabled = false,
  }: { agentId?: string | null; disabled?: boolean } = $props();

  const store = getWebSearchStore();
  const on = $derived(store.value);

  /**
   * ⚠️ **切 agent 必须重读** —— 否则会把上一个 agent 的开关状态显示给这个 agent。
   *
   * 「显示错的开关」比「显示关」糟得多：用户以为开着，发消息，那一轮却没有
   * 联网工具；或者以为关着，就没去关 —— 而它其实开着，agent 一搜就花钱。
   *
   * 这里用 `$effect` 而不是 `$derived`：`load` 是有副作用（读盘 + 改状态）的异步动作。
   */
  $effect(() => {
    void store.load(agentId);
  });
</script>

<!--
  ⚠️ `variant` 的两档是**状态的可视化**，不是口味：
     开 = 实心主色（一眼看到「我现在会花钱」），关 = 描边（安静地待着）。

  ⚠️ **去掉文字后，状态只剩「填充 vs 描边」这一条线索** —— 以前还有字在。
     所以 `variant` 必须显式翻，不能两档都落到 outline。

  `size="icon-sm"`（32px 正圆）+ `rounded-full`，跟附件按钮**同尺寸同形状**。
     原来靠「胶囊 vs 圆」区分两类控件，去掉文字后那个区分没有了 ——
     现在靠图标区分（+ 是加东西，地球是改行为），以及开着的实心色。
-->
<InputGroup.Button
  variant={on ? "default" : "outline"}
  size="icon-sm"
  class="rounded-full"
  aria-pressed={on}
  aria-label={on ? t().editor.webSearchOn : t().editor.webSearch}
  title={on ? t().editor.webSearchOnHint : t().editor.webSearchOffHint}
  disabled={disabled || !agentId}
  onclick={() => store.toggle()}
>
  <Globe />
</InputGroup.Button>
