/**
 * ⭐ **头像状态机 —— 纯函数层**（2026-11-21，open-bot-avatar 0.3.0）。
 *
 * ## 为什么要单独一层（不是为了好看）
 *
 * 「这个 agent 此刻在干什么」原本根本不存在 —— 我们只有一个布尔
 * `streaming`，然后猜：`true` ⇒ 三点，`false` ⇒ 待命。
 *
 * 0.3.0 的库有六个 state 了，判据也就从「一个布尔」变成
 * 「一轮输出走到哪了」。这层逻辑要是混进 `$effect` 里，
 * 就只能靠开浏览器点出来验证；抠成纯函数就能一条条断言。
 *
 * ⇒ **本文件零 Svelte、零计时器、零 DOM**。它只回答「一轮在干什么」，
 *    「演多久」（done 4 秒 / blocked 6 秒）是组件的事。
 *
 * ## 判据的输入是现成的，不用新订阅
 *
 * 这个库最省事的一点：`AssistantTurn.iters[].parts[]` **每个 part 自带 status**：
 *
 * | part | status | 含义 |
 * |---|---|---|
 * | `TextPart` | `streaming` / `done` | 正在吐字 / 这段说完了 |
 * | `ThinkingPart` | `streaming` / `done` | 正在推理 / 推理完了 |
 * | `ToolPart` | `running` / `done` / `error` | 工具正在跑 / 跑完 / 挂了 |
 *
 * ⇒ 工具的「进行中」是**现成的事实**，不需要从 `toolCall` 事件去攒。
 *   （煊 2026-11-21：「我们只需要订阅 thinking 事件和 toolcall 事件」——
 *     更准确地说：**一个事件都不用新订**，全在已有状态里。）
 *
 * ## ⚠️ 唯一的要求是「拿到 turn 本身」
 *
 * 调用方原来只传布尔（`chat.hasLiveStream(id)`），布尔回答不了
 * 「是在想还是在跑工具」。所以 `LiveAgentAvatar` 改成收 **turn**。
 */

import type { AssistantTurn } from "$lib/chat/reducer";
import type {
  LiveProcess,
  ProcessKind,
  ProcessStatus,
  WatchdogRow,
} from "$lib/processes/model";

/**
 * 六个状态 —— 跟 `open-bot-avatar` 的 `AvatarState` **一一对应**。
 *
 * ⚠️ 故意自己声明一份而不是直接 import 库的类型：
 * 这是**产品语义**（哪个位置用哪个、什么时候降级），换渲染库不该动这里。
 */
export type AgentPhase = "idle" | "thinking" | "working" | "waiting" | "blocked" | "done";

/**
 * ⭐ **还在进行中的三种** —— 只由「一轮输出的当前状态」决定。
 *
 * 不在其中的四个，各有各的理由（**都不是轮次状态**）：
 *
 * | | 由什么决定 |
 * |---|---|
 * | `waiting` | **位置**（没被选中）—— 见 `withPosition` |
 * | `done` | **边沿 + 4 秒计时**（刚跑完）—— 见 `endedWith` |
 * | `blocked` | **边沿 + 6 秒计时**（刚失败）—— 见 `endedWith` |
 *
 * ## ⚠️ 为什么 `done` / `blocked` **绝对不能**从 `turn.status` 直接推
 *
 * 失败的 turn 会**永远留在 `messages` 里**。如果 `status === "error"`
 * 就返回 `blocked`，那么打开一个「最后一轮失败过」的会话，
 * 那个 agent 会**几十年后还在闪感叹号**。
 *
 * ⇒ 「结束了」是个**事件**（发生一次，演几秒），不是持续状态。
 *   纯函数只能说「结束了、怎么结束的」，什么时候停是组件的事。
 */
export type LivePhase = "idle" | "thinking" | "working";

/**
 * 哪几个档算「忙」—— ⭐ **唯一一处定义**。
 *
 * `isBusy` / `isRingBusy` / `live-agents` 那条兜底全调它。
 * 别在各处写 `phase === "thinking" || phase === "working"`：
 * 将来加档位（比如 #1109 之后可能出现的 `waiting`）时，抄开的那几份必漏一处，
 * 而漏掉的表现是「多了一个档，环却不转」—— 不报错。
 */
export function isBusyPhase(phase: LivePhase | null | undefined): boolean {
  return phase === "thinking" || phase === "working";
}

/**
 * 这一轮**此刻**在干什么（还在进行中的话）。
 *
 * ## 判定顺序（顺序本身是判据，别调换）
 *
 * ```
 * 1. 没有 turn / 不 streaming → idle   ← 结束了的走 endedWith
 * 2. 有工具在跑               → working  ← 最硬的「在干活」信号
 * 3. 尾巴是 thinking          → thinking
 * 4. 尾巴是 text+streaming    → working
 * 5. 其它（等下一次迭代）       → thinking
 * ```
 *
 * ## 为什么工具优先于尾巴
 *
 * 工具的 `running` 是**跨 part 的**：一个 iter 里可能 `text(done) → tool(running)`，
 * 尾巴是 tool，好办；但也可能 `tool(running) → thinking(streaming)`（边等边想），
 * 这时尾巴是 thinking，可它实实在在在跑工具。⇒ 先扫一遍有没有 running。
 *
 * ## ⚠️ `ToolPart.status === "error"` **不算 blocked**
 *
 * 煊 2026-11-21 拍板。理由：agent 通常会**重试** —— 一轮里工具失败三次
 * 就是闪三次感叹号。工具失败是「它自己的事」，结尾的 `turn.status === "error"`
 * 才是「这一轮失败了」。
 */
export function livePhaseOf(turn: AssistantTurn | null | undefined): LivePhase {
  if (!turn) return "idle";
  // ⚠️ done / error 都返回 idle —— 它们「结束了」，见 LivePhase 的注释
  if (turn.status !== "streaming") return "idle";

  const last = turn.iters[turn.iters.length - 1];

  // 刚开始：`IterStart` 到了但一个字都没吐（也可能 iter 还没起）
  if (!last || last.parts.length === 0) return "thinking";

  // 工具在跑 —— 跨 part 判定，见上面那段注释
  if (last.parts.some((p) => p.kind === "tool" && p.status === "running")) return "working";

  const tail = last.parts[last.parts.length - 1];

  if (tail.kind === "thinking") return "thinking";
  if (tail.kind === "text") return tail.status === "streaming" ? "working" : "thinking";

  // 尾巴是已经跑完的工具 ⇒ 在等模型说下一句
  return "thinking";
}

/**
 * ⭐ **这个 agent 现在是不是在干活** —— 侧栏头像那道环要不要转，就看它。
 *
 * 就是 `livePhaseOf(turn) !== "idle"` 一行。单独给个名字，是因为
 * 「忙不忙」和「在干什么」是两个问题，而**它们会被混**：
 *
 * | | |
 * |---|---|
 * | **谁在用** | `App.svelte` 里那个转的弧（`agent-ring-busy`） |
 * | **为什么不直接用 `livePhaseOf`** | 调用方只需要布尔。留一个返回三个值的函数在那里，下一个人就会开始 `=== "thinking" \|\| === "working"` —— 将来 `livePhaseOf` 加一个新状态时，那串条件就成了漏改现场 |
 * | **为什么不用 `LiveAgentAvatar` 里的 phase** | 那里被 `forSidebar` **降级**过（`thinking` → `working`）。那是「32px 下画得出来」的妥协，跟「忙不忙」无关 |
 *
 * ## ⚠️ `done` / `blocked` 不算忙
 *
 * 它们是一轮跑完后**演**几秒的事件（见 `LiveAgentAvatar` 的边沿检测），
 * 不是「在干活」。环要是在庆祝/报警时还在转，就是在说「它还在跑」—— 那是假话。
 *
 * 这也是为什么**不用 `turn.status` 判**：失败的 turn 会永远留在 messages 里，
 * 那样打开一个「上次失败过」的会话，环会几十年后还在转。
 */
export function isBusy(turn: AssistantTurn | null | undefined): boolean {
  return livePhaseOf(turn) !== "idle";
}

/**
 * ⭐ **这一轮结没结束、怎么结束的** —— `null` = 还在跑（或压根没有 turn）。
 *
 * 跟 `livePhaseOf` 是一对：那个回答「在干什么」，这个回答「完了没有、成没成」。
 *
 * 拆成两个函数而不是一个返回对象，是因为**它们的消费时机不同**：
 * 组件每帧读 `livePhaseOf`，但只在 `null` 的那一**刻**才关心 `endedWith`
 * （边沿检测）。混在一起会让「读状态」和「触发事件」纠缠。
 *
 * ## ⚠️ 为什么不看 `lastFinish` / `endReason`
 *
 * 那些是「怎么停的」（被截断 / 跑满迭代），跟「成没成」是**两个维度**
 * （见 `AssistantTurn.lastFinish` 的长注释）。
 * 头像只需要回答「这一轮顺利吗」，`status` 就够 —— 不要在这里把两件事搅在一起。
 */
export function endedWith(turn: AssistantTurn | null | undefined): "ok" | "failed" | null {
  if (!turn) return null;
  if (turn.status === "streaming") return null;
  return turn.status === "error" ? "failed" : "ok";
}

/**
 * ⭐ **位置层**：没被选中 + 闲着 ⇒ `waiting`。
 *
 * ## 语义（煊 2026-11-21 原话）
 *
 * > idle = 用户选中聊天；waiting = 用户没选中但是空闲没活干的状态
 *
 * 「waiting」不是「在等什么」，是「在旁边等着被叫」。
 *
 * ## 为什么只在 `idle` 上生效
 *
 * 干活 / 出错 / 庆祝都跟「你有没有看着它」无关 ——
 * 没选中的那个 agent 照样在跑，它就该显示在跑。
 *
 * ## ⚠️ 这跟 `AgentAvatar.canFollow` 是**同构的**
 *
 * 那里也是三层：`位置层 && 用户偏好 && 状态是 idle`。
 * 「谁在看」和「它怎么样」是两个正交的轴，两处都这样分，不是巧合。
 *
 * ## 实测（32px，2026-11-21）
 *
 * `idle` 是**竖**圆角矩形眼、`waiting` 是**横**短横线眼 ——
 * 差异在**方向**不在尺寸，所以缩到 32px 也分得开（尺寸差异会被抗锯齿糊掉）。
 * `still` 冻结模式下同样成立（`eyes.slit` 是静态姿态，不是动画帧），
 * 历史消息的头像不会退化回 `idle`。
 *
 * 副产品：`waiting` 眼球面积小，整排会暗一点 ⇒ 被选中的那个 `idle`
 * 反而更突出 —— 免费多了一个选中态指示。
 */
export function withPosition(base: AgentPhase, isCurrent: boolean): AgentPhase {
  if (base !== "idle") return base;
  return isCurrent ? "idle" : "waiting";
}

/**
 * ⭐ **侧栏降级：`thinking` → `working`**。
 *
 * ## 为什么（2026-11-21 实测）
 *
 * 0.3.0 的 `thinking` 会**把身体缩到 0**（`effects.ts` 的 `bodyScale`），
 * 只留一组符号。32px 圆里就是**空的一片**。
 *
 * 侧栏是**认人的地方**，不是看状态的地方：一排 8 个头像里有一个变空白，
 * 第一反应是「没加载出来」，不是「它在思考」。
 *
 * 而 `working` 有丝带转圈 + 气泡还在 —— 同样表达「在忙」，人还认得出来是谁。
 *
 * ## 用在哪儿
 *
 * · **侧栏** → 走这个
 * · **聊天消息旁 / 有名字的地方** → 不降级，`thinking` 是真信号
 *
 * ⚠️ 降级的代价是诚实的损失：侧栏分不出「在想」和「在跑工具」。
 * 这是自己选的 —— 认得出人比分辨状态重要。
 */
export function forSidebar(phase: AgentPhase): AgentPhase {
  return phase === "thinking" ? "working" : phase;
}

// ──────────────────────────────────────────────────────────────
// ⭐ 第二路输入：后台任务（issue #972）
// ──────────────────────────────────────────────────────────────

/**
 * ⭐ **哪几类后台任务算「还在干活」**。
 *
 * ## 为什么不看时间、不看输出
 *
 * 判据只有一句：**它现在还在跑吗**。「跑了多久」「多久没输出」都是别的
 * 问题（见 `processes/model.ts` 里那些软观测的注释）—— 拿它们算忙，
 * 就是在用「看着可疑」冒充「真的在干」。
 *
 * ## ⚠️ `cron` / `watchdog` 不算 —— 常驻 ≠ 此刻在干
 *
 * 装了定时任务的 agent，它那个环会**永远在转**。那不是「它忙着」，
 * 那是「它有个闹钟」。这跟 `livePhaseOf` 里「`done` / `blocked` 不能由
 * `turn.status` 直推，否则几十年后还在闪」是**同一类假话**：
 * 拿一个恒为真的量去驱动一个「此刻」的指示器。
 *
 * 这两个 kind 今天在 Rust 侧还**没有 spawn 点**（`processes/types.rs` 写着
 * 「规划中」），所以这条判据现在验不出差别 —— 但它不能等 cron 落地了再想：
 * 落地那天才改，就是「装了定时任务的人环永远转」。
 */
export const BACKGROUND_KINDS: readonly ProcessKind[] = ["bash", "subagent"];

/**
 * 进程状态是不是**已经结束了**（不可能再干活）。
 *
 * ⚠️ 后端 `list_live` 已经滤过一遍（`registry.rs` 的 `!is_terminal()`）。
 * 前端**再判一次**不是不信任它，是为了让判据自带区分力：
 * 一条只靠「上游会滤」才成立的断言，在单测里根本没法做负向注入
 * —— 你没法构造「上游不滤」的那一半。
 *
 * 两边同源：`ProcessStatus` 五个值里 `starting` / `running` 是活着的。
 */
function isTerminalStatus(status: ProcessStatus): boolean {
  return status.state !== "starting" && status.state !== "running";
}

/**
 * ⭐ **这个 agent 还有没有后台任务在跑** —— 侧栏那道环的**第二路输入**。
 *
 * ## 它回答的问题
 *
 * 「一轮聊完了，但 `background: true` 起的那个 bash 还活着」—— 这种时候
 * agent **还在干活**，可 `isBusy(turn)` 已经是 `false` 了。界面说它闲了，
 * 是在说假话。
 *
 * ## ⚠️ 为什么带 `agentId` 而不是只判「有没有活任务」
 *
 * 侧栏是**一排**头像。全量拉回来的行里混着所有 agent 的任务，
 * 判错一个字段就是「别人在跑，我也跟着转」—— 那是把别人的活算在自己头上。
 *
 * ## ⚠️ 为什么 `rows` 允许 `null` / `undefined`
 *
 * 「还没拉到」（首帧、IPC 刚失败过）和「拉到了是空的」是**两件事**：
 * 前者是「不知道」，后者是「确定没有」。两者都返回 `false`（环不转）——
 * 因为「不知道」时转起来就是在编；**但这不等于两者相等**，所以入参
 * 保留 `null` 的语义、不用空数组冒充未知。
 */
export function hasLiveBackground(
  rows: readonly LiveProcess[] | null | undefined,
  agentId: string,
): boolean {
  if (!rows || rows.length === 0) return false;
  return rows.some(
    (p) =>
      p.row.agent === agentId &&
      !isTerminalStatus(p.row.status) &&
      BACKGROUND_KINDS.includes(p.row.kind),
  );
}

/**
 * ⭐ **这个 agent 还有没有活跃的 watchdog 监听**（侧栏环的第四路输入）。
 *
 * ## ⚠️ 这跟 `BACKGROUND_KINDS` 排除的 `watchdog` 不是一回事
 *
 * `hasLiveBackground` 里排除的那种 `watchdog` 是 `ProcessKind`（进程表里的
 * **常驻进程类型**，规划中、永远在跑）—— 拿恒真量点「此刻」的灯是假话。
 *
 * 这里的是 `watchdog_start` 起的**条件监听**：活在独立 registry、不在进程表，
 * **达成 / 超时 / 失败即自动清**。它有明确的活跃期，是「此刻」量，不是常驻量。
 * 用户拍板「跟后台进程同一个灯」——活跃期间环该转，跟 bash / subagent 同理。
 *
 * ## 为什么前端不判状态
 *
 * `WatchdogRow` 没有 status 字段：**后端 `list()` 只返回活跃项**（registry 自动清），
 * 拉到的每一行都「还活着」。前端只按 `agent` 过滤归属（业务判断在 core 填好），
 * 不猜状态、不看时长。
 */
export function hasActiveWatchdog(
  rows: readonly WatchdogRow[] | null | undefined,
  agentId: string,
): boolean {
  if (!rows || rows.length === 0) return false;
  return rows.some((w) => w.agent === agentId);
}

/**
 * ⭐⭐ **侧栏那道环转不转** —— 四路输入的**或**。
 *
 * ```
 * isBusy(turn)                       ← 一轮还在跑（老判据）
 *        ∨
 * hasLiveBackground(rows, agentId)   ← 后台任务还活着（#972）
 *        ∨
 * isBusyPhase(livePhase)             ← 没打开过的会话也在跑（#1109）
 *        ∨
 * hasActiveWatchdog(watchdogs, id)   ← 活跃的 watchdog 监听（本 issue）
 *        =
 * 环转不转
 * ```
 *
 * ## ⚠️⚠️ 为什么它**必须**跟 `isBusy` 分成两个名字
 *
 * `LiveAgentAvatar` 的 `done` / `blocked` 靠**边沿**触发（`prevBusy && !busy`）。
 * 如果把那个边沿也改成读这个「或」，那么「一轮跑完、后台还在跑」时
 * 它会**恒为 `true`** ⇒ `done` 那 4 秒**永远不会演**，用户失去「这一轮完了」
 * 这个唯一的即时反馈。
 *
 * ⇒ 分工：
 *
 * | 函数 | 驱动什么 | 谁能读 |
 * |---|---|---|
 * | `isBusy(turn)` | `done` / `blocked` 的**边沿** | 只该由 `LiveAgentAvatar` 的内部边沿用 |
 * | `isRingBusy(...)` | 那道**转不转的环** | 侧栏（`App.svelte`） |
 *
 * 这跟 `phase.ts` 现有的分层（状态层 / 位置层 `withPosition`）是同一套做法：
 * **一个维度一个函数**，不合并成「一个更大的忙」。
 *
 * ## 庆祝那 4 秒里环转不转
 *
 * 转 —— 如果后台任务还活着。两件事不冲突：表情在庆祝「这轮完了」，
 * 环在陈述「我手上还有活」。**都是真的**，所以都显示。
 */
export function isRingBusy(
  turn: AssistantTurn | null | undefined,
  rows: readonly LiveProcess[] | null | undefined,
  agentId: string,
  /**
   * 本路的档位（`$lib/avatar/live-agents`，issue #1109）。
   *
   * ⚠️ **为什么它是「或」而不是「没条目才用它」**：
   * 用户点开会话那一刻 `chatStore` 才建条目，而正在跑的那一轮**还没落库**
   * ⇒ 条件切换必然在那一下闪一下停。或没有这条缝（详见 `live-agents.ts` 文件头）。
   *
   * 省略 / `undefined` ⇒ 行为与 #972 时**逐字一致**（老调用点不受影响）。
   */
  livePhase?: LivePhase | null,
  /**
   * 第四路：活跃的 watchdog 监听（全量拉回、带 agent 归属）。
   *
   * 省略 / `undefined` ⇒ 返回与旧版逐字一致（老调用点、回归测试不受影响）。
   */
  watchdogs?: readonly WatchdogRow[] | null,
): boolean {
  return (
    isBusy(turn) ||
    hasLiveBackground(rows, agentId) ||
    isBusyPhase(livePhase) ||
    hasActiveWatchdog(watchdogs, agentId)
  );
}
