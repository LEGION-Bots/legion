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
