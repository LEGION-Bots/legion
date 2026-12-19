# 内置 MCP App —— 怎么设计

> ⚠️⚠️ **已过期勿作依据（2026-12-19）** —— 煊拍板：**「内置 MCP App」设计废弃**。
> MCP App **一定**是外部装进来的 MCP server（`ui://` 资源）；内建能力（`doc-viewer` / `browser-cast`）
> 直接做成平台 app（Svelte 组件），不绕 MCP App。本文提到的 `legion-core/src/builtin/`、
> `McpTransport::InProcess`、秒表样本均已从代码里删除。保留只为回溯当时的想法 —— **别照它开发**。
>
> 当前阶段的调研与计划见 issue #1617。

> **这份文档管什么**：内置工作台（MCP App）**实现层**的判据 —— 什么算对、哪里会翻车。
>
> **不管什么**：为什么选 MCP Apps 标准 → [`design.md`](./design.md) D11；
> 域归属（会话域 vs 平台域）→ D8 / D12；tool 的命名描述规范 → [`tool-design.md`](./tool-design.md)。
>
> **状态**：2026-10-30 端到端打通（t1 真调 + 界面真双向同步），**验证分支 `exp/mcp-app-workbench`**。
> ⚠️ 本文所有「实测」都标了日期和验法，没标的都是**推断**。

---

## 0. 一句话

**内置 = 传输不同，其余全同。**

一个内置 MCP App 和一个第三方 MCP server，对 `McpManager`、对 agent、对 View **没有任何区别** ——
只有「连接是谁建的」这一件事不同：外部是 spawn 一个子进程 / 连一个远程，内置是**查表查出一个线程**。

判据：**如果哪天需要为「内置」写第二条 `call_tool` / `mount` 路径，说明设计错了。**
（那会变成同一件事两份实现，必然漂移。）

---

## 1. 为什么要内置（而不是直接接第三方）

**可控变量。** 内置炸了，问题一定是 legion 侧；第三方炸的时候才需要分清是谁的锅。

顺序不能反：**先内置跑通机制，再接第三方验边界。**

秒表就是那个「最小但够全」的样本（见 §4）——不是功能，是**试验台**。

---

## 2. ⚠️ 传输层：一条形状约束，不是坑

`Transport::request` 是**同步阻塞 + `&mut self`**：

```rust
fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value, McpError>;
```

⇒ **server 必须跑在另一个线程。**

不这么做的后果不是「慢」，是**死锁**：client 发完就在原地等响应，而响应得由同一根线程上的
server 产生 ⇒ 自己等自己。

两条 `mpsc` channel（client→server / server→client）就够，零外部依赖、零进程、起线程 85µs。

### 2.1 ⚠️ 必须按 id 挑响应，不能「收到啥就是啥」

`Transport` 的注释明确写了「不能读一行就当响应」——因为 server 会**主动推**通知
（`notifications/tools/list_changed` 之类）。

偷懒的后果**不会报错**：一条通知会把后续所有响应错位一格，上层拿到一个没有 `result` 的对象，
报出来的错是「响应里没有 result」，完全指不到真因。

```rust
// 客户端侧：跳过非本 id 的消息，但**记下来**（要能断言"确实跳过了"）
if v.get("id").and_then(Value::as_i64) == Some(id) { return Ok(v); }
self.skipped.lock().unwrap().push(method);
```

**负向验证方式**：让 server **在 `tools/list` 响应之前**真推一条通知，断言 `skipped` 非空。

> ⚠️ 这条我自己踩过：第一版写了负向验证，但 server 压根没推过，`skipped` 恒为 0，
> 断言「通过」其实啥也没验。**不可能失败的断言 = 没有断言。**

---

## 3. 三条链路（缺一条都算没通）

```
① agent 调工具（无人值守）
   agent → WorkbenchTool::call → McpManager::call_tool → Transport → server

② 用户点界面（人在操作）
   View 按钮 → AppBridge.callServerTool → postMessage → Host 的 oncalltool
             → IPC → Rust(McpManager) → server → 结果回 View

③ 双向同步（agent 动了，界面得知道）
   server 状态变 → AgentEvent::ToolResult → IPC 流 → 前端
                → updateByTool(工具名) → bridge.sendToolResult → View.ontoolresult
```

### 3.1 ⭐⭐ ③ 最容易漏，而且漏了不报错

**agent 调工具走的是 Rust 直连，完全不经过前端 Host。**

```text
挂载时喂数据（前端主动）：  host.ts feedTool() → bridge.sendToolResult() → View ✓
agent 调工具（Rust 直连）： agent → WorkbenchTool → McpManager  ← 前端毫不知情
```

用户看到的症状：**「t1 说它启动了秒表，界面还停在 00.00」**。

接法不用新造机制：agent 每次调完工具都发 `AgentEvent::ToolResult`，前端 `ipc.listen("agent:stream")`
本来就在收（只是之前只喂给聊天 reducer）。

### 3.2 更新 vs 重新加载 —— 判据怎么设计

「整块重挂」能跑通且**对 View 零要求**，但整条链重建（iframe + 握手），观感是闪一下。

「增量推送」平滑且**保留 View 本地状态**，但要求 View 实现 `ontoolresult`。

| | reload | update |
|---|---|---|
| iframe | 重建 | 不动 |
| MCP 连接 | 重连 | 复用 |
| 握手 | 重来 | 不重来 |
| View 本地状态 | 丢 | **保留** |
| 对 View 的要求 | 无 | **必须实现 `ontoolresult`** |

⚠️ **判据别用「按钮文字变没变」** —— 那个真值存在 **server** 里，reload 后重新拉一次照样对，
两种做法**看起来一模一样**。

要用「两种做法结果不同」的量：

| | reload | update |
|---|---|---|
| View 实例 id（每次加载新生成） | **新** | 同 |
| 收到数据次数（实例内累加） | 重置为 1 | **累加** |

判据设计的第一问：**「如果换成另一种做法，这个量会不会一样？」会 = 换一个。**

---

## 4. 一个内置 MCP App 该有哪些东西（秒表样本）

「最小但够全」——一个 server 覆盖 MCP App 的全部机制：

| 机制 | 秒表里怎么体现 | 注意 |
|---|---|---|
| **资源型工具** | `stopwatch()` 读 / `stopwatch({action})` 写 | 空参 = 读（见 `tool-design.md` §3） |
| **带 UI 的资源** | `ui://stopwatch/app.html` | tool 的 `_meta.ui.resourceUri` 指向它 |
| **app-only 工具** | `stopwatch_lap`（`visibility: ["app"]`） | ⚠️ **目前会漏给 agent**，见 §6 |
| **toggle 状态** | 一个按钮显示「开始/暂停」，按 server 的 `running` 决定 | **不许本地先变再同步** |
| **权威状态在 server** | View 只负责显示；数字用 rAF 推进 + 每次收到 `elapsedMs` 校准 | 见 §4.1 |

### 4.1 ⭐ 显示可以是近似的，状态必须是 server 的

光靠调 server 刷新会一卡一卡（每次往返）。所以：

- **本地 `requestAnimationFrame`** 每帧推进数字 → 流畅
- **server 返回的 `elapsedMs` 是权威值** → 每次收到就校准 → 正确

toggle 同理：按钮文字跟着 **server 的 `running`**，不是跟着本地点了什么。
**本地先变再同步**的做法一旦 server 拒绝，界面就骗人了。

---

## 5. 今天踩的四个坑（都不是「代码写错了」）

### 5.1 ⭐⭐⭐ 注释里的前提是错的 → 报错把人带偏两层

```
host.ts 注释：「vite dev 监听 [::1]:1420」
实测：node 只监听 127.0.0.1:1420

http://localhost:1420/sandbox.html  → 200
http://127.0.0.1:1420/sandbox.html  → 200   ← 能用，但代码没用它
http://[::1]:1420/sandbox.html      → 000   ← 代码用的这个
```

报错现象在**协议层**（「沙箱容器 5s 内没有报 ready」），真因在**下面两层**——
那个 URL 根本打不开。**沙箱 iframe 从源头就没加载。**

> **可执行判据**：报错说「A 超时 / A 没就绪」→
> **先证明 A 的入口是通的**（`curl` / `lsof` / 直接打开），再谈 A 内部的逻辑。
> 入口不通的表现和内部故障长得一模一样。

⚠️ 更狠：那句注释是**我自己上一轮写下的**「已知事实」。**写进注释的结论也会错**，
而且因为它"有出处"，比不写更难怀疑。

### 5.2 ⭐⭐ 配置差一点 ≠ 少个功能，可能整条流程卡死

秒表 HTML 第一版**没接 AppBridge**，我以为只是「按钮不能点」。实际：

```ts
await bridge.sendSandboxResourceReady({ html })
await initialized   // ← View 不接 AppBridge 就永远不发 ui/notifications/initialized
```

⇒ **挂载停在第 ④ 步，第 ⑤ 步（喂数据）永不执行。**

正常握手的 **4 条消息，缺一不可**：

```text
ui/notifications/sandbox-proxy-ready   ← 沙箱外层就绪
ui/initialize                          ← View 发起握手
ui/notifications/initialized           ← ★ 卡的就是这条
ui/notifications/size-changed          ← 尺寸协商
```

**验证手法**：在 `window` 上挂消息探针，把 `postMessage` 流逐条录下来 ——
有 1 条 vs 有 4 条，一眼分清「没起来」和「起来了但没握上手」。

### 5.3 ⭐⭐⭐ 「发出去了」≠「收到了」—— 日志绿了不等于链路通了

`host.ts` 一路打印 `✓ 已推送 tool-result`，据此以为通了。
实际 View 的 `ontoolresult` **从来没被调用过**：

```ts
// mock 返回字符串
callMcpTool: async ({ tool }) => `【MOCK】${tool} 的结果`
// host 直接当 params 发出去 ⇒ View 侧 schema 校验不过 ⇒ 静默丢弃
```

⚠️ **真环境是对的**（Rust 返回 `serde_json::Value`），只有 mock 错
⇒ **快通道给了假绿灯**。

> **可执行判据**：**在 View 里放一个「收到 N 次」的计数器**，只有它动才算真收到。
> 发送侧的日志只能证明「我调了 API」，不能证明「对面处理了」。

### 5.4 ⭐ 时序竞态：`registerDemoServers` 必须在 `prewarm` 之前

`AgentSpec.workbenches` 是**建 agent 那一刻**装配的，而 `create` **幂等**。

顺序错了就是**永久错**：agent 先在 `prewarm` 里建好，工作台 server 后起来
⇒ 这个 agent 的 toolset 里永远没有工作台工具，**而且不报错**（它只是"没有那些工具"）。

⚠️ 原来 `prewarm` 是 `void tick().then(...)` **不 await** 的 ⇒ 两者赛跑。
**时序竞态的症状是「有时行有时不行」，最难查的一类。**

---

## 6. 已知缺口（**故意留着**，不是忘了）

| 缺口 | 现状 | 正解 |
|---|---|---|
| `visibility: ["app"]` | **全仓零实现** ⇒ `stopwatch_lap` 会漏给 agent | `oncalltool` 前按 visibility 过滤 |
| 侧栏候选 | 手写 fixture（`fixtures.ts`） | 从 `host.ts` 已有的 `uiTools` 推导（机制已备好，只差接到 store） |
| **热拔插** | 启动时一次性全挂；所有 Ready 的 server 挂给**所有** agent | `HashMap<agentId, HashSet<serverId>>` + mount/unmount 事件 |
| `onopenlink` | **零过滤**（View 传什么 URL 就 `window.open` 什么） | 白名单 |
| 兜底路径 | 只走 update，View 没实现 `ontoolresult` 就不动 | 检测未实现则退回 reload |

---

## 7. 什么算对（验收清单）

改动内置 MCP App 或链路时，**这五条都要过**：

- [ ] `cargo test -p legion-ides --test workbench_tool` —— **真调**（不是只看工具名在不在）
- [ ] agent 侧：t1 的工具列表里有那个工具，**调完状态真变**（不是只有"调用成功"）
- [ ] 界面侧：点开能渲染，按钮点了 **server 真的收到**（不是只动本地显示）
- [ ] **双向**：agent 调完 → 界面跟着变（`update`：实例 id 不变、次数 +1）
- [ ] 负向：调**别的**工具，这个工作台**不动**

前端闸门另算：`npm run typecheck` · `npx svelte-check` · `npm test` · `check:tokens` · `check:i18n`。

---

## 8. 文件地图

> ⚠️ **先看这一条**：带 🔬 的文件**只在预研分支 `exp/mcp-app-workbench` 上，`main` 上没有**。
> 本文档记录的是**预研验证过的事实**，不是「main 上已有的实现」。
> 正式做时**参照它重写，不复制**（判据见 [`#147`](http://tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion/issues/147)）——
> 预研代码的价值在结论，不在代码；搬一半进 main 会让两边开始漂移。

| 文件 | 干什么 | 在 main？ |
|---|---|---|
| 🔬 `crates/legion-core/src/mcp/inprocess.rs` | 进程内 Transport（两条 mpsc + server 线程 + 按 id 挑响应） | ❌ 预研分支 |
| 🔬 `crates/legion-core/src/builtin/` | 内置 server 注册表（`transport_for` / `NAMES`）+ 秒表 | ❌ 预研分支 |
| `crates/legion-core/src/domain/mcp.rs` | `McpTransport::InProcess { builtin }`（⚠️ `#[serde(rename="inprocess")]`） | ✅ |
| 🔬 `crates/legion-ides/src/workbench_tool.rs` | MCP 工具 → ides `Tool`（持 `Arc<Mutex<McpManager>>`，`spawn_blocking` 挪出 tokio worker） | ❌ 预研分支 |
| `crates/legion-ides/src/tools.rs` | `legion_toolset_with(scope, workbench_tools)` | ✅ |
| `crates/legion-webui/src/lib/workbench/host.ts` | 挂载链路 + `feedTool` + `sandboxProxyUrl` | ✅ |
| `crates/legion-webui/src/lib/workbench/runtimes.svelte.ts` | `startMount` / `reload` / `updateByTool` | ✅ |
| `crates/legion-webui/src/lib/workbench/demo-servers.ts` | 内置 server 注册（注册完**立刻 start**） | ✅ |
| 🔬 `crates/legion-core/examples/mcp_inprocess_probe.rs` | B 方案可行性验证（McpClient 一行没改就跑通） | ❌ 预研分支 |

> 🔬 那四个 = **#147 里「实验代码不进 main」的那批**。它们现在是**参考手册**，不是合并候选。

---

## 8.5 ⭐ 操作归属：`by` 与操作日志（**方向已定，未实现**）

> 外部调研（规范怎么说、`#738` 提了啥、社区有没有人讨论）→
> [`research/tech/2026-10-30-mcp-app-attribution.md`](./research/tech/2026-10-30-mcp-app-attribution.md)
> **本节只写我们的判断。**

### 8.5.1 `by` 是什么：一句能立刻纠偏的话

**不是历史，是「最后谁弄脏了」。**

类比：你在 worktree 里写代码，有人冷不丁进来改了几笔，你接着改时发现对不上 ——
于是当侦探查半天「谁动的」。

agent 的默认假设是「我上次看之后世界没变」。一旦被人动过，它建立在旧前提上的推断全错，
**而且它根本不知道要怀疑**。所以 `by` 的价值不是「记录变更」，是**给出怀疑的理由**。

### 8.5.2 谁来判断：**View 自己**（不是宿主，不是协议层）

我一度以为要在宿主层给 `_meta` 打标（照 `#738` 的形状）。**那个判断找错了地方。**

宿主看到的只是工具调用；而**一次用户操作在应用内部可能触发多次变更**，
其中有的压根不走工具调用（定时器、动画回调、内部状态机）⇒ 宿主打的 `by` 是**猜的**。

**View 同时是两条路的参与者**，它就在现场：

```js
let lastBy = "初始化";

// 用户点按钮
btn.onclick = async () => {
  lastBy = "用户";                          // ← 只有 View 知道
  const r = await app.callServerTool({...});
  calibrate(r);
};

// agent 调完，Host 推结果过来
app.ontoolresult = (r) => {
  lastBy = "agent";                         // ← 只有 View 知道
  calibrate(r);
};

// 上报时带上
await app.updateModelContext({ content: [...], /* by: lastBy */ });
```

**连续操作互相覆盖 —— 这正是「最后谁弄脏了」的语义，不是 bug。**

### 8.5.3 取值只有两个

**要么 `用户`，要么 `agent`。没有第三个。**

（`初始化` 是首次上报的占位，第一次上报没有「谁改的」可言。）

不要 `system` / `timer` / `unknown` 这类 —— 那些是**变更来源**，不是**操作者**；
混进来 agent 反而要分更多情况，信息价值反而降。

### 8.5.4 ⚠️ 为什么不走协议层 `_meta` provenance

`#738` 的 `initiator` 回答的是**「这次 `tools/call` 从哪个入口来」**，
不是「这次**状态变更**由谁引起」。两件事。

而且用例外的 `_meta` 键在生态里被认定为**不可互操作**（`#738` 原文），
自创一个将来接别的 host 会失效。

⇒ **`by` 由 View 自报，不走协议层。** 这是应用侧能力，不是宿主能力。

### 8.5.5 ⚠️ 诚实边界：自报无法验证

`by` 是 View 自己说的，宿主验不了。

- **内置工作台**是我们自己写的 ⇒ 没问题
- **第三方 app** ⇒ 它可能报错或撒谎。那时才需要信任策略（未设计）

但不需要复杂模型：**只有两个值，语义是「谁最后动的」，不是权限判断。**

### 8.5.6 ⚠️ 别单独占一行

`by` 每轮都可能变。单独一行 → 那行每次都不同 → 破坏前缀稳定性。

**并进变化行**：

```
变化: 状态: 已停止 → 正在运行（用户）
```

### 8.5.7 操作日志：两条路，能力边界不同

| | ① app 自己提供 event-log tool | ② legion host 记协议事件，开给 agent 查 |
|---|---|---|
| 记得到 | **业务事件**（"拖了滑块到 50%"） | **协议事件**（`tools/call` / `ui/message` / `update-model-context`） |
| 应用配合 | 每个 app 实现一遍 | **零配合** |
| schema | 一家一套 | **统一** |
| 看不见 | — | **应用内部不走工具调用的变更**（rAF 计时就是） |

**先做 ②**：零配合能先跑起来，统一 schema 让 agent 学一次就会查所有工作台。

**落文件不落库**：append-only、每日清、直接 `tail`/`grep`。日抛型数据不值得进 DB。

⚠️ **前置缺口**：宿主现在只有 `workbenchId`（`wb-stopwatch`），那是**逻辑 id**。
开两个秒表 tab 就是同一个 `workbenchId` 的两个实例。
要让 agent 查「那个实例」，**宿主得给每个挂载的 View 分配唯一 instance id**
（判据面板里那个 `xxxxx` 是 View 自己生成的，宿主不知道）。

⚠️ **两条路不冲突**：② 记协议层，① 补业务层。哪个应用需要更细语义，再让它自己提供 tool。

### 8.5.8 将来：工作台可 clone？

现在的工作台是 **legion 持有一个实例，所有 agent 热拔插共用**。

将来可能做成 **可 clone** —— clone 后每个是独立实例（不同 instance id）。
**能不能做到未验、未设计。** 先记着，别当已定方案。

---

## 9. ⚠️ 未验证 / 待定（**别当定论**）

- **多 agent 同时开同一个工作台**：秒表状态是「一个进程一份」。
  真要支持「两个 agent 各看各的秒表」，得在 `Arc<Mutex<Stopwatch>>` 外面按 agent 分桶。**未做、未验。**
- **View 尺寸协商**：`size-changed` 收到了，但界面**没用它**（固定 619×761 是宿主的）。
- ~~**`ui/message` 进对话**：View 能发，宿主处理了没有**未验**。~~
  ✅ **2026-10-30 验通**：View 发 → `postMessage` → Host `onmessage` → `workbench/say`
  → `chat.send` → 聊天区出现**用户气泡**（标「我」）。链路完整。
- ~~**`ui/update-model-context`**：完全没碰。~~
  ✅ **2026-10-30 接通并验过**：View 报 → 存进 Rust 快照表 → `TurnStart` hook 渲染进
  system prompt。慢通道 **t1 真读到了**（答得出秒表状态 + 时效）。
  覆盖 / 清理两条语义在快通道验过。**设计判据见 §8.5。**
- **生产（tauri）下的第二源**：`sandboxProxyUrl` 只在 dev 返回非 null，
  生产返回 `null`（调用方降级）。**降级后是什么行为，未验。**
