# #1229 MCP 邮件通道 —— 契约规范

> 一份 **MCP server 侧**的规范。满足它的 server + 装进 MCP 面板 = legion 的一条投递通道。
> legion 侧只实现一次 [`McpAdapter`](../../crates/legion-mail/src/adapter/mcp.rs)；之后接一个通道 = 写一个 Python 包。

基准 `09328dbd`（main），分支 `feat/1229-mcp-adapter`，worktree `legion-wt-1229-mcp-adapter`。

## 一条通道长什么样

同一个 MCP server 上**四个固定名字**的工具（不带 server 前缀，名字就是契约）：

| 工具 | 入参 | 返回 |
|---|---|---|
| `mail_status` | `{}` | `{"ready": bool, "channel": str, "detail": str, "need": str?, "domains": [str]?}` |
| `mail_identity` | `{}` | `{"identity": str?}` |
| `mail_poll` | `{"cursor": str}` | `{"items": [InboundItem], "next_cursor": str}` |
| `mail_send` | `SendArgs` | `{"external_id": str, "sent_at": str}` |

**工具名之后不认别的名字**：装配层扫 `tools/list`，三个名字 `mail_status` / `mail_poll` / `mail_send` 齐了才算通道（`mail_identity` 可缺 ⇒ 不声明身份，见「identity」）。

### 返回怎么装

MCP `tools/call` 的结果原样是 `{"content": [...], "isError": bool}`。

- **成功**：`isError` 缺省 / `false`，`content[0]` 是 `{"type": "text", "text": "<一段 JSON>"}` —— **那个 JSON 就是上表的「返回」**。只认 `content[0]`（不拼多块 text）。
- **失败**：`isError: true`，`content[0].text` 是一段 JSON：

```json
{"kind": "not_ready", "need": "login", "detail": "等你在 @BotFather 那边确认"}
{"kind": "retryable", "detail": "上游 5xx"}
{"kind": "fatal", "detail": "对方把我拉黑了"}
```

`kind ∈ {not_ready, retryable, fatal}`；`need ∈ {login, reauth, config}`（仅 `not_ready` 用，缺省 `reauth`）。

⚠️ **`isError: true` 而 text 不是这段 JSON / 没有 `kind`** ⇒ 当成 `fatal`（业务错，不重试）。**不是** `retryable`：
重投一封不知道有没有发出去的信 = 重复副作用。

### `mail_status`

| 字段 | 必填 | 说明 |
|---|---|---|
| `ready` | ✅ bool | 「此刻能不能收 / 发」 |
| `channel` | ✅ str | 通道名，`^[a-z][a-z0-9_]{1,30}$`；保留名 `legion` / `email` / `weixin` 禁用 |
| `detail` | ✅ str | 给人看的一句话。就绪时也写（「已连上 @my_bot」）；空串算不合规 |
| `need` | 仅 `ready=false` | 卡在哪一步：`login` / `reauth` / `config` |
| `domains` | 可选 | 额外的出站域名（见「域名」） |

⚠️ **`channel` 是 server 的属性，不是某个安装的属性** —— 不从 MCP server id 派生（`xiaoyue.telegram` 是安装级，通道名是进程级：游标表按 `channel` 分行）。
两个 server 自称同一个 `channel` ⇒ 装配时拒（不静默覆盖）。

⚠️ **`ready=false` 时 `mail_poll` / `mail_send` 必须返回 `not_ready` 的 `isError`** —— 不许回空 `items`、不许假成功。
「adapter 坏了」和「今天没人找我」在库里一旦同形，后面所有排查都从这里开始歪。

### `mail_identity`

`{"identity": "bot12345"}` —— 上游账号的稳定标识（换 token / 重绑会变的那个值）。
`null` / 缺 = **不声明身份**（邮局不比、不清游标）。

⚠️ 必须**从当前凭据现算**，不能是配置里写死的常量 —— 写死的值在换账号后不会变，票门就形同虚设。

### `mail_poll`

入参 `{"cursor": "<上次的 next_cursor；第一次是空串>"}`。

返回 `{"items": [...], "next_cursor": "..."}`。

**`InboundItem` —— 一封信，`mail_send` 那条边用的同一套词：**

```json
{
  "external_id": "上游稳定 id（幂等靠它）",
  "from": "12345@telegram.local",
  "from_name": null,
  "subject": "",
  "text": "……",
  "timestamp": "2026-12-22T04:00:00Z",
  "reply_to": null,
  "attachments": [],
  "raw": null
}
```

| 字段 | 必填 | 说明 |
|---|---|---|
| `external_id` | ✅ 非空 | 同一条消息重投时**不变**（上游只给「本批序号」不算） |
| `from` | ✅ | **合法 `Address`**（`<上游 id>@<channel>.local`）。`@legion.local` **禁止**（邮局会整批拒，见下） |
| `from_name` | nullable | 对方**自称**的名字，只给人看，不判身份 |
| `subject` | ✅ str | 没有这个概念就 `""` |
| `text` | ✅ str | 正文 |
| `timestamp` | ✅ str | 上游时间（RFC3339），没人用来排序，只做诊断 |
| `reply_to` | nullable | 上游「在回哪一条」的原串 |
| `attachments` | ✅ 数组 | **必须出现**（可以 `[]`）。缺字段 = 不是合法 Item，**adapter 报错**（不静默当没附件） |
| `raw` | nullable | adapter 私货 → 原样落 `mail_message.headers` |

**附件**（`InboundAttachment`）：

```json
{"external_ref": "file_id 之类",
 "bytes": {"kind": "base64", "data": "aGVsbG8="},
 "filename": "a.txt", "mime": "text/plain", "transcript": null}
```

- `bytes.kind = "base64"` ⇒ 字节已换出来（**poll 那一刻**换；上游引用会过期）。
- `bytes.kind = "unavailable"` ⇒ `{"kind": "unavailable", "reason": str, "upstream": {k: v, …}}` —— 「引用了但没拿到」。
- 三个 string 字段可缺省（→ `None`）；`bytes` **必填**（两者之一）。
- **上限**：单条 item 的附件总字节 ≤ 4 MiB（base64 后）；超了 ⇒ 该附件走 `unavailable`（reason 写清），不许整批失败、不许静默丢。

**`next_cursor`**：字符串，可以空（第一次没有数据时回 `""`）。
⚠️ **它是「这一批末尾」的位置，不是「上游最新」** —— 截断时两者不同。

### `mail_send`

入参：

```json
{"message_id": "m_xxx", "to": "12345@telegram.local", "subject": "",
 "text": "……", "reply_to_ext": null,
 "attachments": [{"name": "a.txt", "path": "C:/…/blob.txt"}]}
```

- `message_id` 必填（**legion 侧的幂等键**，重投时不变）
- `to` 必填（合法 `Address`，channel 必须是本 server 的 `channel`）
- `subject` / `text` / `attachments` 必填（`attachments` 可以 `[]`）；`reply_to_ext` nullable
- 附件：`path`（本机绝对路径，server 自己读）+ `name`（显示名）

返回 `{"external_id": str, "sent_at": str}` —— `external_id` 非空（发出去要能对账）。

## 四条义务（不满足 ⇒ 不是一条合法通道）

1. **`mail_send` 按 `message_id` 幂等** —— 同一个 `message_id` 重投不发第二次，回**同一个** `external_id` / `sent_at`。
2. **未就绪要报错** —— `ready == false` 时 `mail_poll` / `mail_send` 都回 `{"kind":"not_ready",…}` 的 `isError`，不许空 `items` / 假成功。
3. **`external_id` 非空** —— 入站每条、出站回执。
4. **`next_cursor` 只在 legion 落库成功之后才算数** —— server 在 `mail_poll` 返回那一刻不能把游标当已提交：中途崩了 legion 会拿旧 `cursor` 重拉，server 要能重给同一批（幂等靠 `external_id`）。

## 域名与出站闸

- 入站地址：`<上游 id>@<channel>.local`（`Channel::Local(channel)`）。
- 出站：`<channel>.local` 由装配层在 **入站 + 出站两条循环真的起来之后**登记进 `DOMAIN_ROUTES`
  （`register_domain_route("<channel>.local", "<channel>")`）；卸下 / 停用 ⇒ `unregister_domain_route`。
  没登记 ⇒ 闸 2 见 `None` ⇒ `ChannelNotInstalled`。
  - ⚠️ **不是「`mail_status.ready` 之后」**（2026-12-22 改）：未就绪（没填 token / 等授权）是**正常的、
    会过去的**状态 —— 出站循环遇到 `NotReady` 会**把信 held 住**（不记失败），就绪了照发；
    而按 ready 闸登记的话，后来就绪了**没有任何东西再把它登记上**。
    跟 weixin 那条同一条口径：路由登记答的是「**有人投**」（adapter 在跑），不是「此刻能发」。
- `mail_status.domains` 给了的话逐个登记（上游要用真域名时用）—— ⚠️ **规范里有、v1 装配层没实现**
  （只登 `<channel>.local` 一条）。

## 装配层（legion 侧，2026-12-22）

不新增任何对外 API。「显式装配」= Tauri 壳里一段 `sync_mcp_mail_channels`（幂等 reconcile），
跟着 weixin 的 `start_weixin_loops` 同一个形状。

**候选判据**（`crates/legion-webui/src-tauri/src/mcp_mail_channels.rs`，纯函数，能测）：

1. `enabled`（人关了的不管）
2. 起来了吗（`status == Ready`；没起来 ⇒ 工具面不存在 ⇒ 跳过，等下一次同步）
3. 工具面有 `mail_status` + `mail_poll` + `mail_send`（`mail_identity` 可缺）
4. **私人装**（`owner: Some(agent)`）—— 公共装（shared）⇒ **拒并报出来**（没有「装它的那个 agent」）

**装配**：`McpAdapter::probe`（`mail_status`）→ `channel` 名 → 撞名两个都拒（`pick_unique_claims`）→
起 ingress + outbound → `register_domain_route("<channel>.local", channel)`。

**收件人 = 装它的那个 agent**（`<owner>@legion.local`，每轮现查 roster —— 同 weixin「没 fallback」）。
排他锁：`profiles/<owner>/mcp-mail-<channel>.lock`。

**触发点**（两个）：

- legion 启动：`spawn_start_all` 跑完（MCP server 是后台线程异步起的 ⇒ `AgentService::new` 那一刻还没 Ready）
- MCP 清单变了：`change_events::mcp_changed`（装 / 卸 / 开关 / 认证 四条路都过它）

**多通道出站**：出站循环按 `channel_of_address(addr)` 筛「归我的地址」——跟出站闸 2 同一个判据。
不过滤的话两条循环（weixin + 一条 MCP 通道）会把同一封信各发一遍。

## 凭据不进契约

`mail_*` 四个工具**不带任何凭据参数**。server 怎么拿 token 是 MCP 配置的事：env / header 的 `${secret:名字}` 或 OAuth session —— 用户在 MCP 面板装的时候自己填。

## 时延约束

- **`mail_poll` 不许长轮询阻塞**：`tools/call` 单次上限 120s，而 ingress 线程只有一条 —— 卡住就整条通道停摆。
  队里没新消息就**立刻**回 `{"items": [], "next_cursor": 原样}`。
- 推送型通道（长连接）由 **server 进程自己**开线程收、自己落盘队列；`mail_poll` 只是从队里拉。
  ⇒ server 不能是随 legion 一起退的 stdio 临时子进程（要么 HTTP 常驻，要么 stdio + 自己落盘）。

## `McpAdapter` 的错误映射（legion 侧）

| MCP 侧 | `AdapterError` |
|---|---|
| `isError` + `kind=not_ready` | `NotReady { need }` |
| `isError` + `kind=retryable` | `Retryable` |
| `isError` + `kind=fatal` / 认不出来 | `Fatal` |
| `McpError::Timeout` / `Transport` / `Handshake` / `Spawn` / `Protocol` | `Retryable`（措辞里带原文） |
| `McpError::NeedsAuth` | `NotReady { need: Reauth }` |
| `McpError::NoSuchServer` | `Fatal` |

`status()` 翻译 `mail_status`：`ready=true` ⇒ `AdapterStatus::ready(detail)`；`ready=false` ⇒
`blocked(need, detail)`；调不通 ⇒ `blocked(Config, "MCP 调用失败：…")`（去 MCP 面板看那个 server）。

## 判据

- adopter 侧：`crates/legion-mail/tests/adapter_conformance.rs` 的 **c01–c12** 对 `McpAdapter` 全绿（同一个 rig，见 `tests/conformance/`）。
- 负向：假 server 不满足义务 1 / 2 / 3 / 4 时，对应条目红在断言上。
- `channel` 名字校验：`Telegram` / `1abc` / `legion` / `email` / `weixin` ⇒ 拒；`telegram` ⇒ 收。
