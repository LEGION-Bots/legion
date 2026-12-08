/**
 * **agent id → 显示名** —— 闹钟模块用的那一份。
 *
 * ## 为什么有这个文件（2026-12-08，阿平定）
 *
 * 分组表头原来显示 `t1` / `t2`（**agent id**），而左栏同一批 agent 叫「阿呆」——
 * 同一个东西两个名字。上一版我为了过 `check:i18n` 退成了 id：
 * **id 至少是真的，写死昵称才是假的**。但显示 id 只是诚实的将就，不是答案。
 *
 * ## 为什么不给 `ScheduleBoard` 加字段（他给的三条，我核过）
 *
 * 1. **显示名不是闹钟的事实。** `ScheduleBoard` 回答「哪些闹钟、什么时候响」。
 *    塞 `agents: {id,name}[]` 进去 = 让闹钟模块替 workbench 回答「有哪些 agent」，
 *    那正是 #354 收回去的权力（`managers.svelte.ts`：**不要在这里再发一次
 *    `listAgents`** —— 会立刻长回两个事实源）。
 * 2. **昵称是可改的，board 是快照。** 改完昵称得重新拉 board 才更新，而 board
 *    会跟着 `lastFiredKey` 一起变，刷新时机不受控 ⇒ 多一条「改昵称要通知面板」的链。
 * 3. **已经有走到头的口子**，见下。
 *
 * ## 数据来源：`managers.agents.list()`，`instance.name` 已经是 `nickname || id`
 *
 * 不是我猜的，是 Rust 侧算好的 —— `crates/legion-core/src/fs_profile_store.rs:344`：
 *
 * ```rust
 * name: nickname.clone().unwrap_or_else(|| name.to_string()),
 * ```
 *
 * 而 `managers.svelte.ts` 的 `instances()` 是 `wb.profiles` 的**透传**
 * （`toAgent` 里 `name: profile.name`，不编不改）。
 *
 * ⇒ 这里一行 `?? id` 就够，什么都不用补。
 *
 * ## ⚠️ 不复用 `todo/agent-ids.svelte.ts`（他明确提醒，我也认）
 *
 * 那份装的是 **agent id**，注释写着「混进显示名会让同一个 agent 出现两条
 * （`@adai` 和 `@阿呆`）」—— 因为**选完的值要回填进 `assignee`**。
 * 那条判据是给下拉候选用的，**不是「显示层不许有名字」**。
 * ⇒ 两件事，两份状态，各一份入口。别为了「少写一个文件」去改那份。
 *
 * ## 「agent 已被删」这个状态是**免费**的
 *
 * roster 里没有它 ⇒ `find` 不到 ⇒ 回落 `id`。这正好是对的，而且真会发生：
 * 闹钟的 `agentId` 指向一个已经删掉的 agent（调度器那边到点了会被拦下并留痕，
 * 不会静默丢）。所以「显示 id + 闹钟还在」不是 bug，是事实。
 *
 * ## 空泳道不画（他顺带定的）
 *
 * board 是按 `group_by(agent_id)` 出来的 ⇒ 没有闹钟的 agent 不出现。
 * **保持这样**，别为了「看到所有 agent」去 join roster。
 * 判据：「这个 agent 有 0 个闹钟」用户不在乎 —— 它只在「我想给阿证建一个」时
 * 有用，而那正是「+」按钮里选 agent 的场景，那个下拉才是 roster 全集。
 */

import { getManagers } from "$lib/managers/managers.svelte";

let names = $state<Record<string, string>>({});
let failed = $state(false);
/** ⚠️ 只在**成功**之后置位：失败要允许下一次重试（列表可能是晚一步才就绪的）。 */
let loaded = false;
/** 正在拉的时候别重复发 —— 多个面板同时挂载会各触发一次 `$effect`。 */
let inflight: Promise<void> | null = null;

async function fetchOnce(): Promise<void> {
  if (loaded) return;
  if (inflight) return inflight;

  inflight = (async () => {
    try {
      const rows = await getManagers().agents.list();
      // `instance.name` = `nickname || id`（Rust 算好，这里只搬）
      names = Object.fromEntries(rows.map((r) => [r.instance.id, r.instance.name]));
      failed = false;
      loaded = true;
    } catch (e) {
      // ⚠️ 拉不到**不炸界面**：`agentNameOf` 会回落 id（跟「agent 已删」同一个出口）。
      //    但 `failed` 要**显式暴露** —— 静默半成功比明确失败贵
      //    （#1366 的教训：用户分不清「真没名字」和「没加载出来」）。
      failed = true;
      console.error("[schedule] 拉 agent 名字失败，分组表头退回显示 id", e);
    } finally {
      inflight = null;
    }
  })();

  return inflight;
}

/**
 * id → 显示名。**找不到就返回 id 本身**（不返回空串、不返回「未知」）。
 *
 * ⚠️ 回落成 `id` 而不是 `""`：`id` 是真实数据，空串会让分组表头显示「 5 个」。
 */
export function agentNameOf(id: string): string {
  return names[id] ?? id;
}

/**
 * 模块级单例 —— `load()` 幂等（成功之后直接返回）。
 * 组件在 `$effect` 里无条件调它即可，不用自己判断「拉过没有」。
 */
export const agentNames = {
  /** 拉取失败过 —— 界面要把这件事说出来，不能悄悄退化成 id 而不吭声。 */
  get failed(): boolean {
    return failed;
  },
  nameOf: agentNameOf,
  load: fetchOnce,
};

/** 测试用：把模块级状态复位（模块级 `$state` 会跨用例存活）。 */
export function __resetAgentNamesForTest(): void {
  names = {};
  failed = false;
  loaded = false;
  inflight = null;
}
