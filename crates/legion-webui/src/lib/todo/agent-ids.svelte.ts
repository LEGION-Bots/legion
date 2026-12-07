/**
 * 「能派给谁」的候选人 —— **抽屉的归属下拉**和**列表右键菜单的「派给 ▸」共用这一份**。
 *
 * ## 为什么抽出来（煊 2026-12-07 派单：右键菜单加 assign）
 *
 * 抽之前那段 `$effect` 只活在 `TodoDrawer.svelte` 里。右键菜单要是照着抄一遍，
 * 两边就会各有一个 `realAgentIds`、各自 `load()` 一次 —— 平时看起来一样，
 * 但**哪天一边改了口径（比如开始过滤掉已停用的 agent），另一边不会报错**，
 * 用户只会看到「抽屉里选得到小肆、右键里没有」。
 *
 * 判据：**同一逻辑只留一个入口。** 这个文件就是那个入口。
 *
 * ## 数据来源
 *
 * `managers.agents.list()` 是**真源**（#354 起）—— 能从**从没在 todo 里出现过**
 * 的 agent 里选。`items` 只是历史兜底，那部分在 `assigneeCandidates()` 里，
 * 不在本文件（本文件只负责「有哪些真实 agent」）。
 *
 * ⚠️ 装的是 **agent id**，不是显示名。混进显示名会让同一个 agent 出现两条
 * （`@adai` 和 `@阿呆`）—— 实测踩过，见 `assigneeCandidates` 的注释。
 */

import { getManagers } from "$lib/managers/managers.svelte";

let ids = $state<string[]>([]);
let failed = $state(false);
/** ⚠️ 只在**成功**之后置位：失败要允许下一次重试（列表可能是晚一步才就绪的）。 */
let loaded = false;
/** 正在拉的时候别重复发 —— 两个视图同时挂载会各触发一次 `$effect`。 */
let inflight: Promise<void> | null = null;

async function fetchOnce(): Promise<void> {
  if (loaded) return;
  if (inflight) return inflight;

  inflight = (async () => {
    try {
      const rows = await getManagers().agents.list();
      ids = rows.map((r) => r.instance.id);
      failed = false;
      loaded = true;
    } catch (e) {
      // ⚠️ 拉不到就退回老行为（`assigneeCandidates` 仍会从 items 里兜历史数据），
      //    不炸掉界面；但 `failed` 要**显式暴露出去** ——
      //    静默半成功比明确失败贵（#1366 的教训：用户分不清「真没别人」和「没加载出来」）。
      failed = true;
      console.error("[todo] 拉 agent 列表失败，归属候选退回历史推导", e);
    } finally {
      inflight = null;
    }
  })();

  return inflight;
}

/**
 * 模块级单例 —— 两个视图共享同一份候选。
 *
 * ⚠️ `load()` 是幂等的（成功之后直接返回）。组件在 `$effect` 里无条件调它即可，
 *    不用自己判断「拉过没有」。
 */
export const agentIds = {
  get ids(): string[] {
    return ids;
  },
  /** 拉取失败过 —— 界面要把这件事说出来，不能悄悄少一半候选。 */
  get failed(): boolean {
    return failed;
  },
  load: fetchOnce,
};

/**
 * 测试用：把模块级状态复位。
 *
 * ⚠️ 只有测试会调 —— 生产代码**没有**「清空候选人」这种需求，
 *    加它是为了让单测之间不互相污染（模块级 `$state` 会跨用例存活）。
 */
export function __resetAgentIdsForTest(): void {
  ids = [];
  failed = false;
  loaded = false;
  inflight = null;
}
