# MCP Apps：操作归属（谁改的）—— 上游讨论现状

**查证日期**：2026-10-30
**起因**：内置工作台做双向同步时，agent 无法判断「这次状态变更是用户操作还是自己调用的」。
t1 实测后提需求：想要 `by`（谁改的）。

> ⚠️ **本文只记录外部世界说了什么。** 当时的我们的判断在旧版 `docs/mcp-app.md` §8.5 —— 那条随「内置 MCP App」方案作废了（2026-12-19），别照它做。

**查证方式**：clone `modelcontextprotocol/ext-apps` 逐条读规范；GitHub issue 用 API + 直接抓页面交叉核对。

---

## 一句话结论

**规范本身把 User 和 Agent 合并成一个 actor（故意的）；有人提了正式提案 `#738` 补「调用来源」，但仍 **open**；而「把操作日志喂给 agent」这件事，两个仓库里零讨论。**

---

## 1. 规范：主动把 User 和 Agent 合并成同一个 actor

`specification/2026-01-26/apps.mdx` 的交互序列图：

```mermaid
sequenceDiagram
    actor U as User / Agent
    U ->> UI: interaction (e.g., click)
```

**这是设计选择，不是疏忽。** 协议层面「谁点了这个按钮」不被区分 ——
反正对 UI 来说都是「被交互了一下」。

另一条相关但不够的表述（`specification/draft/apps.mdx:2488`）：

> Clear attribution showing **which app instance** is calling a tool

—— 它解决的是「哪个 app 实例」，不是「人或 agent」。

## 2. `#738` Standardize provenance for app-initiated server tool calls（**open**）

`https://github.com/modelcontextprotocol/ext-apps/issues/738`，2026-08-04 提出，**状态 open**，1 条评论。

### 2.1 它要解决的问题（原文）

> For a server tool whose `_meta.ui.visibility` includes both `"model"` and `"app"`,
> the server can receive `tools/call` requests initiated by **the agent** or by **the App**
> (e.g., a user clicking a control inside the App's UI).
>
> Both paths collapse to the same server request: `Agent -> Host -> Server` /
> `App -> Host -> Server`.
>
> **The server cannot tell whether the Host emitted this request because the agent
> selected the tool or because a user clicked a control in the embedded App.**

### 2.2 它逐个否定了现有机制（原文）

| 机制 | 为什么不够 |
|---|---|
| `_meta.ui.visibility` | 它管的是**能不能被调**，不标识**谁调** |
| `clientInfo` | 标识 Host 本身，不区分 agent 还是 app |
| `appInfo` | 只在 initialize 边界内，不传播到每次 `tools/call` |
| 自定义 `_meta` 键 | **不可互操作，可能被网关丢弃** |

### 2.3 它提的形状

```json
{ "_meta": { "io.modelcontextprotocol/ui": { "initiator": "app" } } }
```

规则（原文）：

- Host **MUST** add or overwrite this value when it proxies a tool call originating from an App
- Host **MUST NOT** set `initiator: "app"` for agent-originated calls
- **Absence = unknown**（不是隐含 `"model"`）
- View **不该自己声明**

### 2.4 ⚠️ 它明确划了边界（原文）

> **not as an authentication or authorization primitive**

—— 只是出处信号，用途是观测 / 调试 / 限流。

## 3. `#61` Context update mechanism —— `ui/update-model-context` 的设计源头

### 3.1 「快照 vs 日志」这条轴，上游讨论过

提案人 idosal 自己提出的问题（原文）：

> **appending every UI-driven update into the model's context can pollute the context**
> （例：邮件草稿，我们只关心"当前草稿"，不是"每一次击键的日志"）

两个方案：

| | 覆盖式快照 | 追加日志 |
|---|---|---|
| 模型拿 | 最新状态 | 全部历史 |
| 应用要 | 自己维护历史 | 不用维护 |
| 风险 | — | **污染上下文** |

### 3.2 MVP 决定：只做覆盖，**历史/日志明确推迟**

> for the MVP, we propose clarifying that `ui/update-model-context` will **overwrite**
> the previous state. In the future, following community feedback and requirements,
> we can extend it to enable **maintaining history** and other enhancements.

（决定日期：2025-12-18）

### 3.3 一条把语义切干净的建议（unity, 2026-01-07）

用 CQRS / Event Sourcing 的术语区分：

> An **`event`** carries a state mutation, and merely broadcasts the fact that it happened
> （**and can optionally contain a copy of the full state, and/or a diff object,
> a list of `from` / `to` values**）
> whereas a **`command`** asks the recipient to perform something.
>
> Here, `update-model-context` would be a **command** … whereas `notifications/message`
> is more of an **event**.

⇒ **社区想到过 `diff object` / `from`·`to` 值**，但没进 MVP。

## 4. 规范里另一条相关通道：`notifications/message` 是「日志」，但不进模型

规范对它 RS 定位是 **`Record log for debugging/telemetry`** ——
给开发者看的，**不作为模型上下文**。

⇒ 想用它给 agent 提供操作日志**不成立**（至少不是规范给的用法）。

## 5. ⭐ 生态空白：没人讨论「让 agent 知道哪些是用户操作」

两个仓库（`ext-apps`、`modelcontextprotocol`）的精确搜索：

| 查询 | 命中 |
|---|---|
| `"user modified"` | **0** |
| `"who changed"` / `"who did"` | **0** |
| `"aware of" changes agent` | **0** |
| `"user edit"` / `"user edited"` | **0** |
| `"was a user"` / `"user or agent"` | 2（`#511` elicitation、`#738` provenance） |
| `"triggered by"` | 0 |

**只有 `#738` 沾题**，而它停在「调用来源」，没往「状态变更归属」走。

可能的解释（**推断，未核实**）：多数 MCP App 是「用户只看」或「agent 主导」，
双向同时在线且需要细粒度归属的场景少；而 `update-model-context` 的 MVP 只做覆盖，
历史被推后了。

---

## 6. 对我们有用的三条事实

1. **用例外的 `_meta` 键在生态里被认定为「不可互操作」**（`#738` 原文）⇒ 自创键将来接别的 host 会失效。
2. **`#738` 的 `initiator` 只回答「这次调用从哪个入口来」**，不回答「这次状态变更由谁引起」。
3. **规范没给「操作日志」任何位置** —— `notifications/message` 是调试日志（不进模型），
   `update-model-context` 是覆盖式快照（MVP 不含历史）。

---

## 附：原文出处

| 内容 | 位置 |
|---|---|
| `actor U as User / Agent` | `specification/2026-01-26/apps.mdx`（交互序列图） |
| `which app instance is calling a tool` | `specification/draft/apps.mdx:2488` |
| `notifications/message` = Record log for debugging/telemetry | `specification/2026-01-26/apps.mdx` |
| `#738` 全文 | https://github.com/modelcontextprotocol/ext-apps/issues/738 |
| `#61` 全文（含 MVP 决定与 unity 评论） | https://github.com/modelcontextprotocol/ext-apps/issues/61 |
