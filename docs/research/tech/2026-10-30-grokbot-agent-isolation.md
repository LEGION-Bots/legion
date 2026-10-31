# Grok Bot：多 agent 之间怎么隔离（MCP / 记忆 / 计算）

**日期**：2026-10-30
**性质**：**外部调研** —— 只记录「Grok Bot 实际怎么做的」，**不含我们的建议**。
**出处**：一手官方文档，`docs.x.ai`（页面 `Last updated: October 28, 2026`）

> ⚠️ **这条调研是为了回答一个问题**：legion 的 MCP 实例该不该 per-agent 独立？
> 当时的猜测是「Grok Bot 好像每个 agent 独立实例」。**调研把这猜测推翻了。**

---

## 一、一句话结论

**隔离是 per-USER，不是 per-BOT。**
同一个账号下的所有 Bot **共享**一台云电脑：文件、浏览器会话、登录凭据，
以及 **MCP server 和 App 连接**。

---

## 二、原文（一手，`computer-and-apps`）

### 2.1 MCP / App 是账号级共享

> A Bot can also add an MCP server that isn't in the catalog, by URL or by a command
> that runs on its computer; **a server started by a command is available to your
> other Bots too.**

> **Apps are account-wide.** A connected app is available to every Bot you run.

### 2.2 整台电脑也是共享的

> Every Bot on your account uses the same computer:
>
> - Browser cookies and signed-in sessions are shared
> - Files are visible to every Bot
> - Command-line credentials are shared
> - One Bot can continue from work another Bot saved
>
> The computer is assigned to your user account, **not an individual Bot**.
> Do not place a credential or file on it if another Bot on your account should
> not be able to use it.
>
> Each Bot gets its own screen on the shared computer. Several Bots can therefore
> use browser and desktop tools in parallel, although one Bot can run only one
> computer-use task on its screen at a time.
> **The screens are separate work surfaces, not separate security boundaries.**
>
> Between users, isolation is strict: each user's computer is dedicated and
> hardware-isolated.

### 2.3 记忆是 per-Bot（这块是分开的）

`overview` 页 FAQ：

> **What does a Bot remember?**
> Stable preferences, role context, and summaries of prior work.
> **Conversations and learned context stay separate per Bot**, except for a few
> facts about you, such as your name and time zone, that all your Bots share.

---

## 三、它自己把「不是安全边界」写成了纪律

`approvals-security-and-privacy` 页，`/understand-the-shared-computer-boundary` 一节：

> All of your Bots share one cloud computer assigned to your user account.
> Files, browser sessions, and command line credentials on that computer are
> available across your Bot roster.
>
> - **Do not use separate Bots as a security boundary.**
> - Sign out of a service when it should no longer be available.
> - Remove sensitive temporary files after the work is complete.
> - Delete a connector or revoke its authorization in the source service when
>   access is no longer needed.

⚠️ **注意后三条**：登出、清临时文件、撤销 connector 授权 ——
**清理责任被推给用户**，因为架构上做不到 per-Bot 撤销。

同页还有：

> **Sharing a Bot is not a security boundary.** A public share link lets others
> copy the Bot's configuration. It does not share your computer or logins.
> Still, do not put secrets, customer data, or internal URLs in a Bot you share.

---

## 四、分层表（全部来自原文）

| 层 | 怎么做 | 依据 |
|---|---|---|
| 计算（VM / 文件 / 浏览器 / 登录） | **账号级共享** | `computer-and-apps` §One computer |
| **MCP server / App 连接** | **账号级共享** | 同上，原文明说 |
| 屏幕（screen） | **每 Bot 一块**，但「不是安全边界」 | 同上 |
| 记忆 / 对话 | **per-Bot 分开**（除少数「关于你」的事实） | `overview` FAQ |
| OAuth token | 存在 Cursor 的 connector 后端，**Bot 拿不到** | `computer-and-apps` |
| 用户之间 | **严格隔离**（专用、硬件隔离） | `computer-and-apps` |
| Bot 之间 | **不是安全边界** | `approvals-security-and-privacy` |
| 共享出去的 Bot | **不是安全边界** | 同上 |

**注**：还有文档提到「插件和 skills 是账号级共享」「description 是唯一 per-Bot 的配置」，
但这两条我**只在二手文章里看到，没在一手页核实**（一手页只找到 §2.1 那两句 MCP/App 的）。

---

## 五、它为什么这么设计

**为了 handoff（交接）**：Bot A 干活留下的文件和登录，Bot B 直接接上，不用重新配置。
这是产品的核心卖点（"You are not the router between tools"）。

⇒ 这是**明示的取舍**，不是疏忽。

---

## 六、它自己的最小权限建议（跟“实例隔离”无关）

`approvals-security-and-privacy` §Use a least-privilege setup：

> - Connect only the tools a workflow needs.
> - Use scoped service accounts where the source system supports them.
> - Start with read-only tasks and draft outputs.
> - Keep sending, publishing, purchasing, deletion, and production changes behind
>   approval.
> - Review installed connectors and active routines regularly.
> - Pause a routine when its source system or expected workflow changes.
> - Preserve source links and an action log for important decisions.

⇒ **权限靠授权 + 审批，不靠实例隔离**（跟它 §三「不要拿 Bot 当安全边界」一致）。

---

## 七、⚠️ 没查到的

| 问题 | 状态 |
|---|---|
| 「插件/skills 账号级共享」的一手原文 | ❌ 只有二手 |
| 「description 是唯一 per-Bot 配置」的一手原文 | ❌ 只有二手 |
| screen 是不是独立浏览器会话（即状态是否也隔了一层） | ❌ 文档只说「独立工作表面」 |
| 同一个 MCP server 被两个 Bot 同时调时，**server 侧状态**是否共享 | ❌ **文档没提** |
| 一个 Bot 能不能「只看到某些 app」（per-Bot 可见性） | ❌ 文档只说账号级共享 |

最后一条特别值得注意：**grok bot 没有「哪个 bot 能用哪个 app」这一层**。

（对比：**AgentsRoom** 这个第三方产品做了三层 MCP 配置继承
—— Settings / project / agent，按名合并、最窄的赢，agent 级可用
`{"disabled": true}` 单独关掉继承来的 server。
⚠️ 这是**配置/可见性**层，不是实例层。来源：`agentsroom.dev/docs/mcp-servers.md`）

---

## 八、另一个产品的对照（供参考，非一手）

**AgentsRoom**（第三方桌面产品，包装多家 CLI）：

> Three levels declare servers, with the same logic as environment variables:
> merged by name, the narrowest level wins.
> Settings (every agent of every CLI, every project), project (every agent of that
> repository) and agent (that agent alone).
>
> An agent's editor lists what it inherits from the two wider levels and lets you
> switch a server off just for it.

⇒ 它做的是**配置继承**，不是实例隔离。共用 `mcpServers` JSON 那套惯例。

⚠️ 这条来自第三方文档，**未交叉核实**。
