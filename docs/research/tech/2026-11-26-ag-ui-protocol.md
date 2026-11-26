# AG-UI（Agent User Interaction Protocol）：外部调研 + 与 ides-core 事件流的逐条对照

> **采集**：2026-11-26 · 采集人：alex
> **一句话结论**：
>
> AG-UI 是「agent 运行时 ↔ 前端」的**跨进程**事件协议。官方事件参考当前列 **31 种正式事件**（另 1 draft、5 已弃用）。
> 它的生命周期骨架 —— run 起止 / step 起止 / 工具调用 / 增量 / 结束原因 —— **和 `ides-core::AgentEvent` 是同构的**，两边各自独立长成一样，说明这是这类系统的自然形状，不是谁抄谁。
>
> 它比我们多出的三块（**快照-增量状态同步**、**interrupt/resume**、**子 agent 归属**）**全部服务于同一个前提：「前端随时可能从零接入、可能断线重连」**。legion 是同进程 IPC、历史走查库不复放事件，这三块在我们这里没有对应需求。
>
> ⚠️ 但同一份对照顺手照出我们一个洞：**正文增量没进任何快照，而 `Done` 里那份全文被适配器有意丢掉了**（`host.rs:421`）。跑到一半刷新，那段正文不在库里。见 §六。

---

## 出处

| 项 | 值 | 采集方式 |
|---|---|---|
| 仓库 | `ag-ui-protocol/ag-ui`，**MIT**，TypeScript | GitHub API `/repos` |
| 规模 | **21,792 star / 2,189 fork**（会变，此为数日） | 同上 |
| 时间 | 创建 2025-05-07，最后 push **2026-11-26T01:43Z** | 同上 |
| 最新 release | `release/2026-11-21`（2026-11-21） | GitHub API `/releases/latest` |
| 事件定义 | <https://docs.ag-ui.com/concepts/events>（本次抓全文 28,963 字符） | `legion_fetch` |
| 我方对照物 | `ides-core` rev `d2cc445`（Cargo.lock 锁定值）· `crates/legion-ides/src/host.rs` · `contracts/agent-event-wire.json` | 本仓 |

**出身**：CopilotKit 与 LangChain、CrewAI 联合发起。同门的开源客户端是 `CopilotKit/OpenBot`。

> ⚠️ 官方**架构页**写着「任意 16 种标准事件」，与事件参考页（31 种）不符 —— 文档内部已漂移。**查 AG-UI 不要看架构页那几句概述。**（此条为本次之前的采集，本次未复采架构页。）

---

## 一、它是什么

一句话：**它规定「串事件」的形状，不规定管道。** 传输可走 SSE / 二进制 HTTP / WebSocket / webhook；它只定义事件类型、字段、以及「谁该在什么时候发什么」。

它解决的是**跨边界**问题：agent 跑在 A 厂商的服务器上，前端是 B 的网页。「串」需要一份公开契约，双方各自实现、允许版本协商、允许断线重连。

它和另两条协议不是一个层：

```mermaid
flowchart TB
  U["用户的界面<br/>网页 / 终端 / Slack"] <-->|"AG-UI<br/>事件流"| A["Agent 运行时"]
  A <-->|"MCP<br/>工具 / 数据"| T["工具"]
  A <-->|"A2A<br/>另一个 Agent"| B["另一个 Agent"]
```

三层里，**legion 的传呼中心对应的是 A2A（agent ↔ agent），不是 AG-UI。**

---

## 二、事件清单（31 正式 + 1 draft + 5 已弃用 = 37 个名字）

| 分类 | 事件 | 备注 |
|---|---|---|
| **Lifecycle**（5） | `RunStarted` `RunFinished` `RunError` `StepStarted` `StepFinished` | ⭐ `RunStarted` 与 `RunFinished`/`RunError` 二选一，**必发**，构成 run 的边界；step 可选、可多对 |
| **Text Message**（4） | `TextMessageStart` `TextMessageContent` `TextMessageEnd` `TextMessageChunk` | `…Chunk` 是便捷事件，客户端展开成三元组 |
| **Tool Call**（5） | `ToolCallStart` `ToolCallArgs` `ToolCallEnd` `ToolCallResult` `ToolCallChunk` | ⭐ **参数是流式片段**（`delta`），结果是整块 |
| **State**（3） | `StateSnapshot` `StateDelta` `MessagesSnapshot` | ⭐ delta 是 **JSON Patch（RFC 6902）** |
| **Activity**（2） | `ActivitySnapshot` `ActivityDelta` | 结构化「进行中活动」（如 `PLAN` / `SEARCH`），与消息**共用 id 空间**，且**不回传给 agent** |
| **Special**（2） | `Raw` `Custom` | 外部事件透传 / 应用自定义扩展 |
| **Reasoning**（7） | `ReasoningStart` `ReasoningMessageStart` `…Content` `…End` `…Chunk` `ReasoningEnd` `ReasoningEncryptedValue` | 最后一个用于**加密 CoT 跨轮携带**（`store:false` / 零留存场景） |
| **Subagent**（3） | `SubagentStarted` `SubagentFinished` `SubagentError` | 归属靠其他事件上可选的 `subagentRunId` |
| *Draft*（1） | `MetaEvent` | 侧带注释（`thumbs_up` / `tag`），独立于 run |
| *已弃用*（5） | `THINKING_START` `THINKING_END` `THINKING_TEXT_MESSAGE_{START,CONTENT,END}` | 全部被 `REASONING_*` 取代 |

**所有事件共有的底座**：`type` · `timestamp?` · `rawEvent?` · `metadata?`。
其中 `metadata` 是**开放键值**，规定「逐键合并、last write wins」——这就是「token 用量 / finish reason 挂在最后一条事件上」的机制。

---

## 三、逐条对照：AG-UI ↔ ides-core

| ides-core `AgentEvent` | AG-UI 对应 | 差在哪 |
|---|---|---|
| `TurnStart { turn_id, input_count }` | `RunStarted { threadId, runId, parentRunId?, input? }` | 我们有**数量**没内容；它有 `input` 全文（可省略已在历史里的）。它多 `parentRunId`（分支/时间旅行） |
| `IterStart { turn_id, iter }` | `StepStarted { stepName }` | 语义相当；我们用**自增整数**，它用**字符串名**（"某个 node/func 的名字"） |
| `IterDone { …, has_message, reason, usage }` | `StepFinished { stepName }` | 我们带 usage；它把这类杂项塞进 `metadata` |
| `ToolStart { iter, call_id, name, args }` | `ToolCallStart` → `ToolCallArgs`×N → `ToolCallEnd` | ⭐ **它是流式参数片段，我们是整块**。我们多一个 `iter` |
| `ToolComplete { …, result, ok, elapsed_ms, detail }` | `ToolCallResult { messageId, toolCallId, content }` | 我们多 `ok` / `elapsed_ms` / `detail` |
| `Done { turn_id, text, iterations, reason, abort_reason, last_finish }` | `RunFinished { outcome? , result? }` | ⭐ 我们的 `reason` + `abort_reason` **两层**更细（区分「谁停的」）；它的 `outcome` 有 `interrupt` 这一态 |
| `Error { turn_id, message }` | `RunError { message, code? }` | 它有 `code` |
| `UserInput { iter, texts }` | —— | **我们独有**（支持迭代边界插嘴） |
| `RequestFitted { …, original_tokens, fitted_tokens, dropped, dropped_tail, context_window }` | —— | **我们独有**（裁上下文时告知） |
| —（正文增量走 `DeltaSink`） | `TextMessageStart` → `…Content`×N → `…End` | ⭐ **它有 start/end 包裹，我们只有裸 delta** |
| —（思维链增量走 `DeltaSink`） | `ReasoningMessageStart` → `…Content`×N → `…End` | 同上；它另有一条 `ReasoningEncryptedValue` 携带加密 CoT |
| —— | `StateSnapshot` `StateDelta` `MessagesSnapshot` | **我们完全没有**（成因见 §四.2） |
| —— | `SubagentStarted` / `Finished` / `Error` + `subagentRunId` | **我们完全没有**：legion 没有 subagent 这一层，t1~t3 是平级独立个体 |
| —— | `ActivitySnapshot` / `ActivityDelta` | 我们没有对应物（我们的「进行中」靠 iter + 工具卡片的瞬时状态，不是可同步的实体） |
| —— | `Raw` / `Custom` / `MetaEvent` | 我们有 `contracts/` 但那不是运行时扩展通道 |

**一句话**：**骨架 8 条对上 6 条**，我们多 2 条（插嘴、裁剪告知），少 4 类（状态同步、子 agent、activity、reasoning 包裹）。

---

## 四、三处结构性差异 —— 不是「缺」，是前提不同

### 4.1 它是协议，我们是内部类型

| | AG-UI | legion |
|---|---|---|
| 边界 | 跨进程、跨厂商 | **同一个 Tauri 进程内** |
| 链路 | HTTP/SSE/WS | `ides-core → Emitter → TauriSink → app.emit("agent:stream") → chatStore.route()` |
| 对齐手段 | 版本协商 + 生成 SDK（TS/Python/.NET） | **编译期的 Rust 枚举** + 一份 `contracts/agent-event-wire.json` 钉住跨语言形状 |
| 错误在什么时候出现 | 运行时（解析到不认识的事件） | **编译时**（少一个 match 臂就红） |

⇒ 协议要解决的是「**彼此不认识的双方**怎么对齐」。我们两边都编译在同一个二进制里，要的是**编译期能红**，不是运行时能协商。**采用一个协议不会让我们更安全，只会让「少一个臂」从编译错误变成运行时静默。**

### 4.2 状态同步整层我们没有 —— 因为我们的快照是「查库」，不是「事件」

AG-UI 规定快照 + JSON Patch 增量，前提是：**前端随时可能从零接入，或断线后需要对上**。所以它必须能「用一条 `MessagesSnapshot` 重建整屏」。

legion 的选择相反：**历史不进事件流，走查库。**
`chatStore.svelte.ts:173` 的注释写得很清楚 —— 历史走 `history.ts` 的组装（`list_turns`），**不经过事件 store**。

⇒ 我们不需要 `StateSnapshot`，因为我们的「快照」是 `SELECT`。这不是缺一块，是选了另一条路。

⚠️ **代价在 §六.1。**

### 4.3 我们是「终止 + 中途插嘴」，它是「暂停 + 恢复」

| | AG-UI | legion / ides-core |
|---|---|---|
| 停下等人 | `RunFinished { outcome: { type: "interrupt", interrupts: [...] } }` → 客户端用 `resume` 数组续跑 | **没有** |
| 强行中止 | ——（协议层没定义） | `TurnEndReason::Aborted` + `AbortReason`（**谁**停的：用户 / 判失控 / 判打转） |
| 人在中途说话 | 新开一个 run + `resume` | `UserInput { iter, texts }` —— **同一个 turn 里并入**，前端靠它把输入放到时间线正确位置 |

⇒ 它把「人等机器」和「机器等人」建模成**两个 run**；我们把「人插话」建模成**同一个 turn 里的一个并入点**。两种都自洽，选择取决于产品：legion 的 turn 允许你边跑边插话，不需要停-续。

⚠️ **但这条在 legion 里目前只走了一半** —— 见 §六.2。

---

## 五、我们比它更严的两处（有代码依据）

1. **归属不许猜。** AG-UI 靠事件上可选的 `subagentRunId` 标识来源，缺省归父 agent。我们这边 `with_owner()` 给每条事件补 `agentId`，前端 `route()` 的注释写着「**缺 `agentId` 就丢弃，绝不猜它是当前 agent**」。ides-core 的立场更硬：`event.rs` 文件头明说「**不提供 `agent_id` 是有意的** —— core 不知道宿主怎么命名 agent…… core 的责任是说清这个洞在哪，而不是替它填一个猜的名字」。
   `TurnStart` 的 `turn_id` 也是同一判断：**实例内自增、跨 agent 会重复**，所以 legion 拼成 `{agent}#{run}#{turn}`（`chat_log_hook.rs:236` 有为什么必须带 `run_id` 的完整说明：不带就会和上次运行撞主键，`append_turn` 的幂等逻辑把新一轮当「存过了」**静默丢弃**）。

2. **跨语言形状钉在一个文件上。** `contracts/agent-event-wire.json` 是唯一事实源，Rust 侧 `agent_event_contract.rs` 逐字段比对、TS 侧 `agent-event-wire.test.ts` 比对联合类型。起因是真踩过：Rust `rename_all=camelCase` 出 `toolCall`，前端契约写 `tool_call`，**两边各自自洽、各自测试全绿，但对不上**——因为当时一个工具都没接，那两条事件从不发，一直没暴露。
   ⇒ 判据：**跨语言的形状，「两边各自自洽」≠「两边对得上」。** AG-UI 用「生成 SDK」解决这件事，我们用「一个 JSON + 两个测试」解决。

3. **我们容忍乱序的地方比它窄，但更明确。** AG-UI 说「实现应对乱序投递有韧性」。我们相反：**只有 `delta` / `thinkingDelta` 允许延迟一帧合批**，判据写在 `chatStore.svelte.ts:214`——不是看名字，是看「这两个分支只往末尾拼字符串，晚一帧结果逐字节相同」；其余分支都会新建 turn / 改 status，**顺序错就是内容错**。窄，但边界是论证过的。

---

## 六、这份对照顺手照出我们的两个洞

两条都不是 AG-UI 让我们变强，而是**用它的形状当镜子，发现我们有半扇门**。

### 6.1 ⚠️ 正文全文在 `Done` 那一刻被丢掉，而落库只在 `TurnEnd`

三个事实拼起来：

| # | 事实 | 位置 |
|---|---|---|
| 1 | ides-core 明确规定「内容增量**不走**事件流，走 `DeltaSink` —— 那是通知不是事实」 | `ides-core/src/event.rs` 文件头 |
| 2 | legion 恰好把增量映射成 `LegionEvent::Delta`，**发在同一条 `agent:stream` 上** | `legion-ides/src/host.rs` |
| 3 | `E::Done { text, .. }` 里的全文**有意不转发**：「它已经逐字经 `Delta` 流过了。再发一遍全文 = 前端渲染两遍」 | **`host.rs:421`** |
| 4 | 落库是 `Stage::TurnEnd` 一次性 `append_turn` | `chat_log_hook.rs:167` |

⇒ **一轮跑到一半时前端刷新**：那段正文只在内存里、库里还没写、`Done` 还没到（连那份全文也还没发）。重开界面走 `history.ts` 查库 ⇒ 前半天看不见；而进程还在跑，后半截 `Delta` 会继续流进一个新界面。

**这是代码链推断，未真机实测。** 但它有个很便宜的性质：**全文本来就在手上**，只是第 3 条那句「不转发」的假设（「增量一定都到了」）在刷新场景下不成立。

AG-UI 那种设计的价值在这里第一次具体起来：`MessagesSnapshot` 存在的理由就是「连上来的那一刻，把已经发生的事给我一份」。我们不需要整个快照机制，只需要**让「已经发生的那部分」在任何时刻可取得**——查库或随事件带，二选一。

### 6.2 ⚠️ `UserInput` 在 legion 侧是一根空臂

`host.rs:409`：`E::UserInput { .. } => {}`

ides-core 专门为「迭代边界插嘴」设计的事件，文件头拿了整整一段示例说明它为什么必须有（「没有它，前端只能编」），**legion 一个字节都没转发**。

⚠️ **未核实**：这一臂为空是「有意丢掉、前端另有通道知道插话」，还是**漏映射**。查了 `host.rs` 全文和 `contracts/agent-event-wire.json`（9 个 type 里没有 userInput），没找到说明。按我们自己的判据——**「字段有了、没有消费点」= 半扇门**——这至少在形式上符合那个形状，但结论要有人认领才能定。

顺带：`E::RequestFitted`（`host.rs:331`）也是只打日志、不转发。那条的注释写明了理由（「裁剪是正常行为不是异常，弹『我丢了 N 条』用户会以为是 bug」），**不是漏，是有意的**，且留了「第二档要不要升级成用户可见，等煊定」。

---

## 未核实 / 存疑

- **§6.1 是代码链推断，未跑真机。** 验法：起一轮长回答，中途关窗重开，看库里 `chat_turn` 有没有那半截。
- **§6.2 的 `UserInput` 空臂**：是有意还是漏映射，没找到说明。
- **Rust SDK 生态的数字**（crates.io 下载量三位数）来自本文件之前一轮的采集，**本次未复采**，不写进正文结论。
- AG-UI 的 **`Activity`** 与 **`MetaEvent`（draft）** 只读了事件参考页，没读它们各自的概念页，字段语义可能还有细节。
- **传输层的具体实现**（SSE 断线重连、`compactEvents()` 的规范化规则）本次没看。

---

## 采集命令（可复跑）

```bash
curl -s https://api.github.com/repos/ag-ui-protocol/ag-ui \
  | python3 -c "import json,sys;d=json.load(sys.stdin);print(d['stargazers_count'],d['forks_count'],d['license']['spdx_id'],d['pushed_at'])"
curl -s https://api.github.com/repos/ag-ui-protocol/ag-ui/releases/latest \
  | python3 -c "import json,sys;d=json.load(sys.stdin);print(d['tag_name'],d['published_at'])"
# 事件定义（正文抽出，约 29k 字符）：抓 https://docs.ag-ui.com/concepts/events
```
