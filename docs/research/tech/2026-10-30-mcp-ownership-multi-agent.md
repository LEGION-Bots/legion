# 多 agent 平台：MCP 归属怎么定（Grok / Claude Platform / Claude Code / LocalAI）

**日期**：2026-10-30
**性质**：**外部调研** —— 只记录「别人实际怎么做的」，**不含我们的决定**。
**起因**：#147「实例问题」——legion 的 MCP 该不该 per-agent 独立？

> ⚠️ 这份不是「谁对谁错」，是**四种不同的取舍**。
> 每个都能说出理由，理由都在产品目标里。

---

## 一、核心对照（先看这张）

| 产品 | 部署形态 | 计算/文件 | **MCP 归属** | 状态 |
|---|---|---|---|---|
| **Grok Bot** | 云端多 bot | 账号级**共享** | **账号级共享** | 为 handoff |
| **Claude Platform**（Managed Agents） | 云端多 agent | **共享 sandbox** | **agent-scoped，不共享** | 为隔离/最小权限 |
| **Claude Code**（本地 CLI） | 本地 CLI + subagent | 共享工作目录（可选 worktree） | **默认继承父会话；inline 定义的可专属** | 两种都支持 |
| **LocalAI** | 本地服务 | 共享 | **agent-scoped 或 model-scoped** | 配置层可选 |

### ⭐ 最重要的一条

**Grok Bot 和 Claude Platform 都是「云上多 agent + 共享计算」，但 MCP 归属完全相反。**

| | Grok Bot | Claude Platform |
|---|---|---|
| 计算 | 共享 | 共享 |
| **MCP** | **共享** | **不共享** |

⇒ **「MCP 归属」是独立的产品决策，不由部署形态决定。**
这一条推翻了「因为是云 / 因为是本地，所以 MCP 该这样」这类推理。

---

## 二、Claude Platform（一手）

`platform.claude.com/docs/en/managed-agents/multiagent-orchestration`

### 2.1 执行模型

> All agents **share the same sandbox, filesystem, and vault credentials**, but each
> agent runs in its own session thread, a context-isolated event stream with its own
> conversation history.

### 2.2 配置模型（关键）

> Each agent uses its own configuration: model, system prompt, tools, **MCP servers**, and skills.
> Session-level agent configuration overrides are the exception; they apply to the
> coordinator and its `self` copies.
> **Tools, MCP servers, and context are not shared.**

### 2.3 MCP 那一节

> **MCP servers are agent-scoped** (each agent definition declares its own servers and
> tools), while **vault credentials are session-scoped** (`vault_ids` passed at session
> creation apply to every thread).
>
> Two implications for your integration:
> - To authenticate MCP servers, include a vault credential for **every MCP server used
>   across all agents**.
> - **To limit an agent's access, declare only the servers it needs in its agent definition.**

⚠️ 注意最后一句：**它把「MCP 声明」当成访问控制手段（least privilege）**，不是连接管理手段。

### 2.4 一个具体例子（原文）

```python
research_agent = client.beta.agents.create(
    name="researcher",
    model="claude-haiku-4-5",
    mcp_servers=[{"type": "url", "name": "github", "url": "https://api.githubcopilot.com/mcp/"}],
    tools=[{"type": "mcp_toolset", "mcp_server_name": "github"}],
)
coordinator = client.beta.agents.create(
    name="coordinator",
    model="claude-opus-4-8",
    tools=[{"type": "agent_toolset_20260401"}],
    multiagent={"type": "coordinator", "agents": [{"type": "agent", "id": research_agent.id}]},
)
```

> In this example, **only the researcher declares the GitHub MCP server, so the
> coordinator does not have access.** The session's `vault_ids` supply the GitHub
> credential to the researcher's thread.

⇒ **凭证共享、工具不共享**。这是它刻意的分层。

---

## 三、Claude Code（一手）

`docs.claude.com/en/docs/claude-code/sub-agents`

### 3.1 默认继承（共享）

> Subagents **inherit** the built-in tools and MCP tools available in the main
> conversation, narrowed by two filters…

⇒ 默认情况下 subagent **共用**主会话的 MCP 连接。

### 3.2 可以给 subagent 专属 server（关键设计）

`mcpServers` frontmatter 字段：

> Use the `mcpServers` field to give a subagent access to MCP servers that aren't
> available in the main conversation. **Inline servers defined here are connected when
> the subagent starts** … and **disconnected when it finishes**.
> **String references share the parent session's connection.**

⭐⭐ **这是最精确的一条**：它把「要不要独立」变成了**声明形式的问题**：

| 写法 | 连接归属 | 生命周期 |
|---|---|---|
| **inline 定义**（自己写的完整 config） | **subagent 专属** | 随 subagent 生灭 |
| **string 引用**（`"slack"`，指向已配置的） | **共享父会话** | 跟父会话 |

⇒ **不是「共享 or 不共享」二选一，而是「这个连接是不是你专属的」。**

### 3.3 还能按 server 粒度控制工具可见性

> | Goal | Field | Example |
> | Give the subagent every tool from one server | `tools` | `mcp__github__*` |
> | Withhold one server's tools | `disallowedTools` | `mcp__github` |
> | Withhold every MCP tool | `disallowedTools` | `mcp__*` |

⚠️ 注意：这是**工具可见性**，跟「连接归属」是两件事（跟 MCP App 的
`visibility` 也是不同层——那个是 server 侧声明，这个是宿主侧配置）。

---

## 四、Grok Bot（一手，摘要）

详见 `2026-10-30-grokbot-agent-isolation.md`。要点：

> a server started by a command **is available to your other Bots too**
> **Apps are account-wide.**

**共享计算 + 共享 MCP**，为 handoff。xAI 自己写「**Do not use separate Bots as a
security boundary**」。

对比 Claude Platform：**同样共享计算，但 MCP 不共享**，因为它把「MCP 声明」当访问控制。

---

## 五、LocalAI（第三方，配置层对照）

`localai.io/features/mcp`

> The `mcp:` block above attaches MCP servers to a **model**: every request that uses
> that model config can reach those tools. LocalAI's agents can also attach MCP servers
> to a **single agent**, independent of the model it runs on.
>
> Use model-scoped MCP when the tools belong to the model itself and every caller of
> that model should get them. Use **agent-scoped MCP when only one agent should have a
> given tool**, or when different agents sharing the same model need different tools.

⇒ 它做的是**配置继承层**（model 级 / agent 级），不是实例层。
跟 AgentsRoom 的三层继承（Settings / project / agent）是同一类做法。

⚠️ 但 LocalAI 那条还顺带记了一个跟 MCP App 有关的说法：
「app-only 工具（`_meta.ui.visibility: "app-only"`）对 LLM 隐藏，只给 app iframe 调」
——**注意它写的是 `"app-only"` 而不是规范的 `["app"]`**，可能是它自己的简化或笔误。
**不要照着它写**。

---

## 六、四家的取舍摆在一起

| 它想解决什么 | 选了什么 |
|---|---|
| **交接**（A 干完 B 接上） | Grok Bot：全都共享 |
| **最小权限**（agent 只能碰自己该碰的） | Claude Platform：MCP agent-scoped |
| **灵活**（按需给 subagent 加专属能力） | Claude Code：inline = 专属 / 引用 = 共享 |
| **配置复用**（同一个 server 多处用） | LocalAI / AgentsRoom：配置继承 |

⚠️ **「隔离」在这四家里没有一个是靠「实例」实现的**：
Grok 靠权限+纪律、Claude Platform 靠声明、Claude Code 靠声明形式、LocalAI 靠配置。

---

## 七、⚠️ 没查到的 / 要标清的

| 问题 | 状态 |
|---|---|
| Claude Platform 的 MCP server **进程**是每 agent 一个还是共享进程？ | ❌ 文档只说「声明不共享」，**没说进程模型** |
| 「声明不共享」是否等于「连接不共享」？ | ⚠️ **这是我的推断**，文档没直说 |
| Grok Bot 同一 server 被两个 bot 同时调时，server 侧状态是否共享 | ❌ 文档没提 |
| Claude Code 的 inline server 在同一 subagent 多次 spawn 间是否复用 | ❌ 文档只说「start 时连、finish 时断」 |
| Claude Agent SDK 的 subagents 页 | ❌ 抓取被前端资源污染，**没读到正文** |

---

## 八、对 legion 的直接含义（⚠️ 分析，未实测）

### 8.1 别人的模型为什么不需要问这个问题

```
CLI 进程模型（Claude Code / Codex / 各种壳平台）
  agent = OS 进程
  MCP = 每个进程自己起子进程
  ⇒ 状态隔离是 OS 送的，免费
  ⇒ 「实例问题」在架构上不存在
```

```
legion（进程内多实例）
  agent = 进程内对象
  MCP = 一个 manager，共享
  ⇒ 状态隔离默认关着，要主动造
```

**判据**：`Arc<Mutex<State>>` 在进程模型里天然每进程一份；
在进程内多实例里，同一个 `Arc` 会同时被 N 个 agent 拿到。
**共享是默认，隔离要花钱。**

### 8.2 但这不意味着「应该改成进程模型」

Grok 和 Claude Platform 都是云上多 agent、共享计算，**MCP 归属却相反**。
⇒ **部署形态和 MCP 归属是正交的两件事。**

进程模型能「免费送隔离」，但 legion 的价值不在隔离便宜，在别处（D8/D10/D11）。
**换架构的代价远大于自己造隔离。**

### 8.3 真正要回答的问题（不是「共享 or 独立」）

Claude Code 那条给了更好的问法：

> **这个连接是不是「这个 agent 专属的」？**

拆成三个可以分别回答的问题：

| # | 问题 | 选项 |
|---|---|---|
| 1 | **连接**（socket/进程）共享吗？ | 共享 / 每 agent 一个 |
| 2 | **状态**（内存里的计时/列表）按谁分？ | 全局 / 每 agent / 每挂载 |
| 3 | **工具可见性**按谁分？ | 全部 / 每 agent 声明 |
| 4 | **凭证**共享吗？ | 共享 / 每 agent |

⚠️ 这四个**可以不同答案**——Claude Platform 就是「凭证共享、工具不共享」。

### 8.4 一个可复用的判据

> **如果两个 agent 会因此「知道对方在干什么」，那就该分开。**

例：秒表计时属于这一类（它泄漏了另一个 agent 的作业节奏）。
而「装了哪些 MCP server」不一定（那是配置，属于平台）。
