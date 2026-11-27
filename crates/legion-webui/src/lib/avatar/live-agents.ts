/**
 * ⭐ **侧栏头像的第三条输入：不靠 chatStore 也知道谁在跑**（issue #1109）。
 *
 * ## 这个文件为什么存在
 *
 * 侧栏那道环（`isRingBusy`）的数据源一直是 `chatStore.lastAssistant(agentId)`，
 * 而 `chatStore` 的 `byAgent` 只在**用户点开会话**时才建条目 ——
 *
 * ```ts
 * // chat/chatStore.svelte.ts:305
 * if (!byAgent[owner]) return;   // 从没打开过这个 agent ⇒ 不缓存
 * ```
 *
 * ⇒ **没打开过的会话，它的事件全被丢掉，包括 `turnStart`。**
 * 传呼中心是第一条「用户没打开也会跑」的路径（后端 `prewarmAll` 早就把
 * 所有 agent 的 runtime 建好了），所以今天才暴露：**最该看见「它在干活」的
 * 无人值守长 turn，恰恰是最看不见的那个。**
 *
 * ## 只读事件类型，一个字节的正文都不进
 *
 * 这份状态存在的唯一目的是「环转不转」。正文/思维链文本对它是噪音，
 * 存下来就是一颗内存 + 隐私的定时炸弹 ——
 * `route()` 里那条早退的价值正是「不攒别人的聊天记录」，我们**不能绕回去**。
 *
 * ⇒ `LIVE_STATE_FIELDS` 只有三项：`phase` / `turnId` / `at`。有测试钉住。
 *
 * ## ⚠️ 为什么不复用 chatStore 那个 store，也不删那条早退
 *
 * | 做法 | 为什么不行 |
 * |---|---|
 * | 删掉 `:305` 的早退，让 `byAgent` 全收 | 所有 agent 的**完整聊天记录**进内存；`reducer` 的 `turnStart` 是无条件 push，会给没打开过的 agent 造出一条没正文的 turn，用户之后点开时跟 `load()` 的「保留内存」语义打架。看着像一行修好，其实最贵 |
 * | 给 `chatStore` 加一个「有没有条目」的读法 | 能不做就不做 —— 那份文件是别人（t2）的地盘，而且本单不需要它（见下） |
 *
 * ## ⚠️ 合并方式是**或**，不是「没条目才用我」
 *
 * issue 里写的合并是「在 chatStore 有条目 ⇒ 用老路；没有 ⇒ 用本路」。
 * 实现上改成**或**（`isRingBusy` 的第 4 个入参），两个理由：
 *
 * 1. **不留接缝。** 用户点开会话那一刻 `byAgent` 才有条目，而**正在跑的那一轮
 *    还没落库**（落盘在一轮结束后才完整）⇒ 切换瞬间老路给 `null`、
 *    环会闪一下停。条件切换必然有这条缝，或没有。
 * 2. **不需要问「有没有条目」。** 或的语义是「任何一路说忙就是忙」，
 *    不必读 `byAgent` 的内部状态 ⇒ 那份文件一行不用改。
 *
 * 代价是「两路可能不同步」。用 `reconcile()` 兜：只对本路认为**忙**的 agent
 * 每 5 秒问一次后端真值（`agentIsBusy`，本地同步查询），后端说不忙就清掉。
 * ⇒ 环最多多转 5 秒，不会永久卡住。
 *
 * ## 降级（明确不做的）
 *
 * `LiveAgentAvatar` 六态表情依赖 `iters[].parts[].status` 的完整结构，
 * 那只存在于 chatStore 的 turn 里。**本路只到「环转 + thinking/working 档位」**，
 * 没打开过的会话不演表情 —— 那是另一单的量。
 */

import type { AgentStreamEvent } from "$lib/ipc/contract";
// ⚠️ 单向依赖：`phase.ts` 是档位这个概念的老家（`livePhaseOf` 就在那儿），
//    这边不另定义一份 —— 两份同名同形的类型迟早漂。
import { isBusyPhase, type LivePhase } from "./phase";

/**
 * 本路为每个 agent 记的全部内容 —— **只有这三项**。
 *
 * ⚠️ 加字段前先读文件头「只读事件类型」。`text` / `args` / `detail` 这类
 * 一个都不许进来（有测试断言字段集）。
 */
export type LiveAgentState = {
  /** 档位 */
  phase: LivePhase;
  /** 本路认为**正在跑**的那一轮；`null` = 没有 */
  turnId: string | null;
  /** 最后一次状态变化（`performance.now()` 基准，只用于调试/对账） */
  at: number;
};

/** 字段清单（测试拿它断言「没有正文字段」） */
export const LIVE_STATE_FIELDS = ["phase", "turnId", "at"] as const;

/** 初值：没有事件 = 闲着 */
export const IDLE_STATE: LiveAgentState = { phase: "idle", turnId: null, at: 0 };

/**
 * 事件类型 → 档位。`null` = 这条事件**不影响**忙闲。
 *
 * | 事件 | 档位 | 为什么 |
 * |---|---|---|
 * | `turnStart` | `thinking` | 一轮开始了，还没吐东西 |
 * | `delta` / `thinkingDelta` / `toolCall` | `working` | 在出声 / 在跑工具 |
 * | `done` / `error` | `idle` | 一轮结束（失败也是结束） |
 * | `iterStart` / `iterDone` / `toolResult` | 不动 | 迭代边界跟「忙不忙」无关，多算一次只会多一帧重渲染 |
 *
 * ⚠️ `toolResult` **故意不动**：它跟 `toolCall` 成对，而 `toolCall` 已经置成
 * `working` 了。让它动只会让「一次工具调用」产生两次状态写入。
 */
export const LIVE_PHASE_OF_EVENT: Record<AgentStreamEvent["type"], LivePhase | null> = {
  // 一轮开始 —— 上游 `TurnStart`
  turnStart: "thinking",
  // 开始吐东西（正文 / 思维链）
  delta: "working",
  thinkingDelta: "working",
  // 开始跑工具
  toolCall: "working",
  // 一轮结束 —— 成功 / 失败都算结束
  done: "idle",
  error: "idle",
  // 下面这些**不改变忙闲**（见上表）
  iterStart: null,
  iterDone: null,
  toolResult: null,
};

/**
 * 纯 reducer：旧状态 + 一条事件 → 新状态。**`null` = 这条事件不改变状态**
 * （调用方据此跳过写入，省一帧重渲染）。
 *
 * ## ⚠️ 为什么必须拿 `turnId` 配对
 *
 * 事件是异步的，同一个 agent 可能有两种交错：
 *
 * 1. **新的 `delta` 在 `done` 之后到达**（缓冲/抖动）⇒ 若不配对，环会在
 *    一轮结束后又亮起来，永远是「刚跑完还转着」。
 * 2. 上一轮的迟到事件混进新一轮 ⇒ 档位被错的轮次改写。
 *
 * 规则（**`turnId` 是"最近一轮"，`phase` 说它还在不在跑** —— 这条很关键）：
 *
 * | 事件 | 条件 | 结果 |
 * |---|---|---|
 * | `turnStart` | 已经在跟踪同一轮且不闲 | 不写（免得 `working` 被降回 `thinking`） |
 * | `turnStart` | 其余 | 采纳，`thinking` |
 * | `done` / `error` | `turnId` **不符** | 不写（别的轮次的尾巴） |
 * | `done` / `error` | 相符且本来闲 | 不写 |
 * | `done` / `error` | 相符且在跑 | `idle`，**`turnId` 留着**（当"墓碑"） |
 * | delta 类 | `turnId` 相符 + 已 `working` | 不写（delta 一秒几十条，省渲染） |
 * | delta 类 | `turnId` 相符 + 已 `idle` | 不写 ⚠️ **这一轮已经结束了，迟到的尾巴不许复活环** |
 * | delta 类 | `turnId` 不符 + 本路**闲** | 采纳（订阅晚了一步 / 丢了 `turnStart`） |
 * | delta 类 | `turnId` 不符 + 本路**忙** | 不写（正在跑的那一轮优先，不被陈旧事件劫持） |
 *
 * 为什么 `done` 之后要留 `turnId`：`turnId: null` 时「迟到 delta」和
 * "我们错过 turnStart 的新一轮"长得一模一样。留墓碑就分得开了 ——
 * 前者 `turnId` 相符（闲，丢），后者不符（采纳）。
 */
export function reduceLive(
  prev: LiveAgentState,
  e: AgentStreamEvent,
  now: number,
): LiveAgentState | null {
  const phase = LIVE_PHASE_OF_EVENT[e.type];
  if (phase === null) return null;

  const eventTurn = "turnId" in e ? e.turnId : null;

  // ── 新一轮开始：优先级最高 ──
  if (e.type === "turnStart") {
    // 已经在跟踪这一轮（thinking 或 working）⇒ 不写。
    // ⚠️ 尤其是 `working` 时：降回 `thinking` 是**倒退**（先 delta 后 turnStart 的乱序）
    if (prev.turnId === eventTurn && prev.phase !== "idle") return null;
    return { phase: "thinking", turnId: eventTurn, at: now };
  }

  // ── 一轮结束：只认我们跟踪的那一轮 ──
  if (e.type === "done" || e.type === "error") {
    if (prev.turnId !== eventTurn) return null; // 别的轮次
    if (prev.phase === "idle") return null; // 本来就闲，不写
    return { phase: "idle", turnId: eventTurn, at: now }; // ⚠️ turnId 留着（墓碑）
  }

  // ── delta / thinkingDelta / toolCall ──
  if (prev.turnId === eventTurn) {
    if (prev.phase === "working") return null; // 已经记过
    if (prev.phase === "idle") return null; // ⚠️ 这一轮已结束，迟到的尾巴不许复活
    return { phase: "working", turnId: eventTurn, at: now };
  }
  // `turnId` 不符：本路忙 ⇒ 不被陈旧事件劫持；本路闲 ⇒ 收养（我们错过了 turnStart）
  if (prev.phase !== "idle") return null;
  return { phase: "working", turnId: eventTurn, at: now };
}

/** 本路认为这个 agent 忙不忙（`idle` / 没有记录 ⇒ 不忙） */
export function isLiveBusy(state: LiveAgentState | null | undefined): boolean {
  return isBusyPhase(state?.phase);
}

/**
 * 对账要不要清掉它。
 *
 * 单独抽出来是因为这是**唯一一处「后端说不忙 ⇒ 我们认错」**的判断，
 * 而它有个坑：对账请求是异步的，回来时可能已经起了**新的一轮**。
 * ⇒ 必须比 `turnId`：只清「还是我们当时看的那一轮」。
 *
 * @param asked  发起对账时本路记的状态
 * @param current 回来时本路记的状态（可能已经变了）
 * @param backendBusy 后端 `agentIsBusy` 的真值
 */
export function shouldClearOnReconcile(
  asked: LiveAgentState,
  current: LiveAgentState | undefined,
  backendBusy: boolean,
): boolean {
  if (backendBusy) return false; // 后端说忙 ⇒ 我们是对的
  if (!current) return false; // 条目没了，没什么可清
  if (current.turnId !== asked.turnId) return false; // 期间换了轮次 ⇒ 这次答案不适用
  return isLiveBusy(current);
}
