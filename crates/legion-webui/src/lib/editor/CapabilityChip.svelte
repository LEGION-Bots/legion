<script lang="ts">
  /**
   * ⭐ **一个付费能力的开关胶囊**（#867）—— 输入框左下角那一排里的一颗。
   *
   * ══════════════════════════════════════════════════════════════
   * 它管的是「这一条消息怎么发出去」
   * ══════════════════════════════════════════════════════════════
   *
   * 跟附件按钮同一类（`ChatPane` 那一排的语义注释定死了这件事）；
   * 右边的模型 / 强度 / 发送是「谁来答、什么时候发」，不同一类。
   *
   * ## 为什么是「成本控件」而不是「功能菜单」
   *
   * 元宝那一排是**能力市场**（技能 / 录音笔 / 生图 / PPT / 更多▾），
   * 它解决的是「功能太多塞不下」。我们的问题**相反**：只有 2 个付费能力，
   * 装的是**闸门**，不是菜单。
   *
   * ⇒ **不做折叠、不做「更多▾」、不做能力搜索。**
   * 2 颗并排待着就是最好的形态。第三个再说 —— 那时才知道共性是什么。
   *
   * ## 形状：图标 + tooltip，不带文字
   *
   * 沿用 #855 定的形态：**只有图标**（煊 2026-11-22：「文字不需要了，tooltip 就够」）。
   * 代价说清：**状态只剩「填充 vs 描边」这一条线索**，所以
   * `variant` 必须显式翻，`title` / `aria-label` 是名字的唯一出处，两处都不能省。
   *
   * ⚠️ #867 正文 §4.1 写的是「图标 + 短文字」（照元宝）。**这与 #855 已拍的不带文字冲突** ——
   * 本条按现状（不带文字）实现，因为它是既成事实且是煊明确说过的；
   * 「要不要加文字」列进待拍，改起来只是这个模板加一个 `<span>`。
   *
   * ## ⚠️ 它**不**保证「关了就一定不花钱」
   *
   * 这只管自己那个 `legion-*` 工具。机器上如果还挂着别家同类 MCP
   * （`volcengine-search` / `volcengine-datapro` 之类），agent 换那个照样花 ——
   * 只是花用户自己的第三方 key。所以 `title` 只说自己这一件事。
   *
   * ## ⚠️ 生效在**下一个 turn**
   *
   * 前端写的是 `preferences.json`；Rust 在 `Stage::TurnStart` 才读它对齐工具表
   * （`capability_sync.rs`）。⇒ 点了开关、发出去的那条消息，那一轮就带上；
   * 而正在跑的这一轮不受影响（它的 `tools` 早发出去了）。
   */
  import { Globe, Search } from "@lucide/svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { getAgentFlagStore, type CapabilityPrefKey } from "./agent-flag.svelte";

  let {
    /**
     * 管哪个能力 —— 决定图标、文案、读 `preferences.json` 的哪个键。
     *
     * ⚠️ 加第三个能力要改的地方**只有这里和 i18n**（见 [`texts`] 的 switch，
     * TS 的穷尽性检查会提醒你）。别去复制这个文件。
     */
    capability,
    /**
     * **看着哪个 agent 的开关** —— 这个开关是 per-agent 的（一个 agent 一格）。
     *
     * `null` = 还没有 agent ⇒ 按钮禁用、显示为关。
     */
    agentId = null,
    /** 没有 agent 时禁用（跟附件按钮同一个门） */
    disabled = false,
  }: {
    capability: CapabilityPrefKey;
    agentId?: string | null;
    disabled?: boolean;
  } = $props();

  const store = getAgentFlagStore(capability);
  const on = $derived(store.value);

  /**
   * 能力 → 图标 / 四段文案。
   *
   * ⚠️ 用 `switch` 而不是 `t().editor[capability + "Hint"]` 那种拼字符串：
   * 拼出来的键名 TS 看不见 —— 漏一段文案表现为 `undefined` 上屏，
   * 而不是编译错误。这里少一段就是类型错。
   */
  function texts(cap: CapabilityPrefKey) {
    const e = t().editor;
    switch (cap) {
      case "webSearch":
        return {
          name: e.webSearch,
          nameOn: e.webSearchOn,
          hintOn: e.webSearchOnHint,
          hintOff: e.webSearchOffHint,
        };
      case "dataPro":
        return {
          name: e.dataPro,
          nameOn: e.dataProOn,
          hintOn: e.dataProOnHint,
          hintOff: e.dataProOffHint,
        };
    }
  }
  const tx = $derived(texts(capability));

  /**
   * ⚠️ **切 agent 必须重读** —— 否则会把上一个 agent 的开关状态显示给这个 agent。
   *
   * 「显示错的开关」比「显示关」糟得多：用户以为开着，发消息，那一轮却没有
   * 那个工具；或者以为关着，就没去关 —— 而它其实开着，agent 一调就花钱。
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

  ⚠️ **去掉文字后，状态只剩「填充 vs 描边」这一条线索** ——
     所以 `variant` 必须显式翻，不能两档都落到 outline。

  `size="icon-sm"`（28px 正圆）+ `rounded-full`，跟附件按钮**同尺寸同形状**。
     靠图标区分（+ 是加东西，地球 / 放大镜是改行为），以及开着的实心色。
-->
<InputGroup.Button
  variant={on ? "default" : "outline"}
  size="icon-sm"
  class="rounded-full"
  aria-pressed={on}
  aria-label={on ? tx.nameOn : tx.name}
  title={on ? tx.hintOn : tx.hintOff}
  disabled={disabled || !agentId}
  onclick={() => store.toggle()}
  data-capability={capability}
>
  {#if capability === "webSearch"}
    <Globe />
  {:else}
    <!--
      纯放大镜（煊 2026-11-23 拍的：不要带文件的那个 `FileSearch`）。

      两个付费 chip 靠图标分开：地球 = 「网上找」，放大镜 = 「查档案」。
      备选过的另外两个（`FileSearch` = 放大镜+一张纸、`Telescope` = 望远镜）都被否了，
      要的就是最朴素那个放大镜。
    -->
    <Search />
  {/if}
</InputGroup.Button>
