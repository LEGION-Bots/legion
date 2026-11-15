<script lang="ts">
  /**
   * ⭐ **所有 agent 名字的唯一出口**（issue #443，煊 2026-11-13 定）
   *
   * > 等级的话我认为应该要有个 agent-name 组件来统一处理所有 agent 名字出现的地方。
   * > `[nickname|id] [lv10]`
   * > 所有需要显示 agent 名字的地方直接用这个组件，将来可以改一个组件全部都变。
   *
   * ## 它取代了什么
   *
   * 原来 4 处各写各的 `{a.name}` / `{@const name = a.nickname || a.id}`：
   *
   * | 位置 | 文件 |
   * |---|---|
   * | 侧栏伙伴项 | `App.svelte` |
   * | 聊天标题栏 | `ChatPane.svelte` |
   * | 设置 → 伙伴列表 | `PartnersSection.svelte` |
   * | 设置 → 伙伴详情 | `PartnersSection.svelte` |
   *
   * ⇒ 现在改一次全变。**加新地方显示名字时也用它**，别直接写 `{a.nickname}`。
   *
   * ## ⚠️ `growth === undefined/null` 和「条数是 0」是两件事
   *
   * - `undefined` / `null` = **不知道**（agent 还没 create，或者数记忆失败了）
   *   ⇒ **只显示名字，不显示 Lv** —— 编一个 Lv.0 等于告诉用户「它一条记忆都没有」，
   *      而那可能是假的（老 agent 读挂了）
   * - 拿到 `GrowthInfo` 且 `level === 0` = **确实是 0 条左右**（刚出生的 agent）
   *   ⇒ 显示 `Lv.0`，这是诚实的
   *
   * ## ⚠️ 它**不再自己算等级**（#528）
   *
   * 以前这里 `import { levelFromCount } from "$lib/agent/level"` 自己算。
   * 现在曲线只住在 Rust（`legion_core::domain::level`），后端要往感知里
   * 注入「你自己几级」，两边各算一遍迟早漂。
   * ⇒ 这里只**显示** `growth.level`，不计算。
   *
   * ## ⚠️ 不加 tooltip 解释「Lv 是什么」
   *
   * 现在这几处本来就有自己的 tooltip（侧栏那项是「名字: 咕哝」），
   * 再叠一层会互相盖掉。等真有人问「Lv 是什么」再加。
   */
  import type { GrowthInfo } from "$lib/ipc/contract";

  let {
    /** 显示名（**调用方算好** `nickname || id` 再传 —— 这里不替它猜） */
    name,
    /** 成长状态。`undefined` / `null` = 不知道 ⇒ 不显示等级 */
    growth,
    /** 只显示名字、不显示等级（编辑态 / 头像旁那种窄位置用） */
    hideLevel = false,
    class: className = "",
  }: {
    name: string;
    growth?: GrowthInfo | null;
    hideLevel?: boolean;
    class?: string;
  } = $props();

  /** 不知道 ⇒ 不显示。**不能**回落到 0（见上方注释）。 */
  const showLevel = $derived(!hideLevel && !!growth);
</script>

<span class="inline-flex min-w-0 items-baseline gap-1.5 {className}">
  <span class="truncate">{name}</span>
  {#if showLevel && growth}
    <!--
      ⚠️ `shrink-0` + 等宽数字（`tabular-nums`）：
         等级变化时「Lv.3 → Lv.10」不能让名字那一侧跟着抖一下，
         数字宽度不同会让旁边的文字整体位移。
      ⚠️ `text-muted-foreground text-xs`：等级是**元信息**，不该跟名字抢注意力。
         名字是主角，等级是括号里的备注 —— 跟 `[nickname|id] [lv10]` 那个顺序一致。
    -->
    <span
      class="text-muted-foreground shrink-0 text-xs tabular-nums"
      data-testid="agent-level"
      data-level={growth.level}>Lv.{growth.level}</span
    >
  {/if}
</span>
