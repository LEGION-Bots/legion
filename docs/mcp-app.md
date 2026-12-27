# MCP App（右栏工作台）—— 现在的样子

> **管什么**：legion 当 **MCP Apps Host** 的实现口径 —— 一条外部 MCP server 的 `ui://` 资源，
> 怎么被发现、怎么被打开、握什么手、宿主替它拦什么。
>
> **不管什么**：为什么用 MCP Apps 标准 → [`design.md`](./design.md) D11；三条通道的语义 → D12 §6；
> 工具命名 / 描述规范 → [`tool-design.md`](./tool-design.md)。
>
> **状态**：2026-12-19（0.9.0）代码全部落在 `main`。所有「实测」都标了日期和验法；
> 没标的都是读代码 / 单测 / 读 bundle 得出。
>
> ⚠️ **旧版本文档（「内置 MCP App」设计 + 内置秒表）已废弃** —— 见 §10。

---

## 0. 一句话

**MCP App = 外部装进来的 MCP server 的 `ui://` 资源。legion 当 Host，把它渲染在右栏（dock 面）。**

**没有「内置 MCP App」**：内建能力（交付 / 浏览器）是**平台 app**（`mount.kind === "builtin"`）——
legion 自己画的 Svelte 组件，不绕 MCP、不握手、不按会话隔离。

---

## 1. 谁是谁

```
View（App 的 HTML，跑在 sandbox iframe 里）
   ↕  MCP Apps 协议（JSON-RPC over postMessage）      createBridge（AppBridge）· host.ts
Host（legion 前端：workbench/host.ts + runtimes.svelte.ts）
   ↕  MCP（JSON-RPC）—— IPC → Rust `McpManager`（前端**不持** MCP client）
MCP server（外部：stdio / http）
```

- 前端用 `new AppBridge(null, …)` ⇒ `oncalltool` 等 handler **必须自己设**
  （不设，View 一调就报 `No oncalltool handler set`）。
- `host.ts` 只放**原语**（纯函数 / 纯类，不依赖 Svelte，可直接单测）；
  生命周期（什么时候连、什么时候拆）在 `runtimes.svelte.ts`。

---

## 2. 一条 server 怎么变成一条 App（发现）

唯一入口：`catalog.ts` 的 `catalogOf(builtins, servers)`（**app 定义**，全量）。
`store.workbenches` / `view` / `candidates` / `syncMCP` 全读它算出来的那一份，别在别处再拼。

⭐ **启动台入口是另一份**：`launcherCatalogOf(builtins, servers)`（`store.launcherApps`）=
内建 app + **声明了 `_meta.ui.entrypoints`**（宿主认识的 `global` / `thread`）的 MCP App。
右栏启动台只列这一份（#1681）。

⚠️ 两份分开是**视觉层过滤**：没声明 `entrypoints` 的 UI 工具（例如 debug-server 的
`debug-tool`）仍在 app 定义里 —— agent 调它时右栏照旧挂 View，tab 照旧能挂 iframe，
只是人不能从启动台直接点开（同一个道理：内建「文档」的文件 viewer 也不占入口）。

| 判据 | 为什么 |
|---|---|
| `configPresent === true` | 盘上真有配置文件（界面只看这类）|
| `status === "ready"` | 没 ready ⇒ 没跑过 `tools/list` ⇒ 无从发现 |
| `tools[].uiResource` 以 `ui://` 开头 | `_meta.ui.resourceUri` 是**唯一**能指认入口的东西（不凭工具名猜）|
| 一个 server 有**多条** UI 工具 | 每条一条 App；id = `mcp:<serverId>:<tool>`（**不是 URL**，只做 tab / 目录键）|
| （仅启动台）`tools[].entrypoints` 含 `global` / `thread` | 规范 §Entrypoints：没声明入口的工具宿主 MUST NOT 当入口打开；不认识的 type MUST ignore |

启动台卡片上的字（全部来自真数据）：

| 字段 | 来源 |
|---|---|
| 名字 | 一个 server 只有一条 UI 工具 ⇒ **server 名**；多条 ⇒ `server · tool`（否则 tab 上分不清）|
| 副行 `desc` | 入口工具自己报的 `description` **首行**（空 / 全空白 ⇒ 退回 `src`）|
| `src` | `serverId · 工具名`（技术标识，悬停 tooltip）|
| 图标 | `tools[].icons` → `serverInfo.icons`（握手）→ toml `icon`（安装时从 registry 写入）→ 都没有才退首字徽标（`badge`）|
| 徽标 | 名字首字（按 code point），**只在没有图标时**画 |

**图标不编**：规范允许 server 声明 `icons`（`serverInfo` / `tools[]` / `resources[]` 三处）。
Rust 侧解析后走 `Icon::parse` / `Icon::parse_src` 安全闸（只放 `https:` / `data:image/`、拒带凭证），
`McpServerView.icons` 把 server 级图标（握手优先，空则用 toml `icon` 兜底）透传给前端；
`catalog.ts` 再按 `safeIconSrc` 筛一次，渲染成 `<img referrerpolicy="no-referrer">`。
安装时 registry 条目的 `icon` 经 `InstallRequest.icon` 写进 toml 顶层 `icon = "…"` ——
跨版本契约：旧版 legion 的 `TomlConfig` 是 `deny_unknown_fields`，读到 `icon` 会整份加载失败，
所以 `to_toml` 带 `# 需要 legion ≥ 1.2.0` 注释，发版顺序由 release owner 排。
真 Excalidraw 三处都没填（也没有官方 registry 条目）⇒ 显示首字 `E`。

⚠️ 目录只收 `ready` 的 server ⇒ 没起来 / 重启中就不在目录里（**没有上次能力缓存**）。

---

## 3. 打开一条 App

### 3.1 三条路（判据 = `feedPlan(hasSeed, required)`，只有这一份）

| 情况 | 走哪条 | 做什么 |
|---|---|---|
| 有种子（对话里真调过这个入口工具）| `seed` | `pushToolCall`：推 `tool-input` + `tool-result`（那次调用的真 args / result），**不调 server** |
| 没种子 + 入口工具要必填参数 | `empty` | **宿主画空态**。不拿 `{}` 去撞 server（只会换回 `-32602`）|
| 没种子 + `required` 为空 | `feed` | `feedTool`：`sendToolInput({})` 再 `callMcpTool`；`isError` 当错误上屏 |

**种子从哪来**：`workbench/wire.ts` 订 `agent:stream` —— `toolCall` 记 args → `toolResult` 配对
→ `mcpAppOfTool` 把 `mcp_<server>__<tool>` 对回目录（清洗后 / 未清洗两种名字都认）
→ `seedOfCall` 解成 `{args, result}` → **当前会话 + ok** ⇒ 先 `setSeed` 再 `openOrFocusApp`。
（顺序不能反：`openApp` 会触发 `sync()`，得让它一进场就能取到种子。）

**状态机**（`SessionStatus`）：

```text
idle → connecting → ready     数据已推给 App —— 界面归 App，宿主状态页退役
                  → empty     宿主画的空态；等 setSeed 来了就变 ready
                  → error     message 是原话（连不上 / isError / 握手超时）
```

三种没东西可看的时刻（loading / empty / error）是**全屏**的宿主状态页
（`ResidentState.svelte`，盖在 `.rs-view` 上，不挤走 iframe）—— 不是角落里一行小字。

**这一步的已知边界**：

- 只认**当前会话**的调用。别的会话（后台被唤醒的 agent）调了 ⇒ `ignored-other-agent`，
  不动右栏、**不排队、不存种子**。
- 没有「从历史里手动重开一份」。
- 种子按 `(agentId, workbenchId)` 存；已挂载的实例 `setSeed` 当场推，没挂的等 `sync()` 进场取。

### 3.2 多 agent：各一份

- 前端实例按 `(agentId, workbenchId)` 分桶（`live` / `seeds` 的 key 都是 `agentId:workbenchId`
  ⇒ 各一个 iframe、各一份种子）。
- 画板 / 资源实例由 **server 自己按 id 管**：Excalidraw `create_view` 回 `structuredContent.checkpointId`，
  `save_checkpoint` / `read_checkpoint` 都带 id。
- **2026-12-19 真机（煊）**：hemo / rush 各调 `create_view`，画板互相独立、没有串（G9 结案，不动代码）。

### 3.3 握手（Host ↔ View）

缺一不可的几条：

```text
ui/notifications/sandbox-proxy-ready    ← 沙箱容器就绪（不经 bridge，直接 postMessage）
ui/initialize                           ← View 发起
ui/notifications/initialized            ← View 握手完成（attachView 等它，超时 10s）
ui/notifications/size-changed           ← View 报内容尺寸
```

`initialize` 的 capabilities（G4，2026-12-19）：

```json
"extensions": { "io.modelcontextprotocol/ui": { "mimeTypes": ["text/html;profile=mcp-app"] } }
```

常量 `UI_EXTENSION_ID` / `UI_RESOURCE_MIME`（`crates/legion-core/src/mcp/client.rs`）；
单测读**发出去的 params 原文**，不读常量自证。

`hostContext` 里有什么：

| 字段 | 值 |
|---|---|
| `toolInfo` | 入口工具定义 `{ tool: { name, description?, inputSchema } }`；`inputSchema` 归一成 `type: "object"`（不合格 App 端解析直接挂）；`id` **不给**（前端拿不到真的）|
| `theme` / `platform` | `"dark"` / `"desktop"` |
| `displayMode` / `availableDisplayModes` | dock 面：`fullscreen` / `["fullscreen"]`（`DISPLAY_OF` 是唯一事实源）|
| `containerDimensions` | 量到 ⇒ 固定 `{width, height}`；量不到 ⇒ 兜底 `{maxHeight: 6000}`（**绝不报 0×0**）|
| `styles.variables` | 从 `app.css` 读的色板（跨源 iframe 够不到宿主 `:root`，只能推）|

**`initialized` 之后定时重发 `host-context-changed`**（`RESEND_DELAYS_MS = [150, 500, 1500]`，带 displayMode + toolInfo）。
为什么：规范里**没有**「App 的 handler 已注册」这个信号。真 Excalidraw 的 `ontoolinput` /
`onhostcontextchanged` 是在 `connect()` resolve **之后**才注册的，而 SDK 把这类事件列为
`ONE_SHOT_EVENTS`（**不缓存**）⇒ initialized 当场那条直接丢。
⚠️ 这三个时间点是**经验值**，没在真机量过。

**显示模式**（G5）：`HostSurface = "dock"`，dock = `fullscreen`；**不声明 pip**；
View 请求 inline / pip 也回 `fullscreen`（规范允许「实际生效的模式」与请求不同）。
将来要 inline，在 `DISPLAY_OF` 加一行 `chat → inline` 即可，契约不动。

**尺寸协商**（G10）：

- 右栏尺寸变了 ⇒ `watchContainerSize`（ResizeObserver）→ `sendHostContextChange({containerDimensions})`。
  用**局部通知**而不是 `setHostContext` —— 后者会把 SDK 内部 `_hostContext` 整份替换（其余字段被冲掉）。
- View 报的 `size-changed` 收下记进 `SessionState.contentSize`，**不按它改 iframe**：
  dock 面报的是固定尺寸（宿主控），按 View 报的改，Excalidraw 会把右栏拉来拉去。
- `prefersBorder`：只有 `=== true` 才画那圈 1px 边框（省略 = 宿主自己定 = **不画**）；
  `DockResident` 加 `rs-frame-bordered`。

### 3.4 宿主接下的请求 / 通道

| 通道 | 落点（`createBridge`） | 做什么 / 不接会怎样 |
|---|---|---|
| `ui/message` | `bridge.onmessage` | host 发出 `message` 事件（`role` / `text`）→ `workbench/say` → 进对话（#1640）。`hostCapabilities.message` **只声明 `{ text: {} }`**：`textOf` 只取 text 块，别声明没消费的 modality（#1677）|
| `ui/update-model-context` | `bridge.onupdatemodelcontext` | `contextTextOf` 拼快照文本：六种 modality 全声明（text / structuredContent / image / audio / resource / resourceLink）。二进制一律**落盘写文字路径**（`![工作台图片](/abs/path)`、`工作台音频：/abs/path`、`工作台资源 <uri>：…`、`工作台资源链接：<uri>（name）`），`text` 原样、`structuredContent` → JSON；读不出内容**不覆盖**旧快照。→ `workbench/context` → `setWorkbenchContext` → 后端 per-agent 快照 → 下一轮 `<perception>`（#1668） |
| `tools/call` | `bridge.oncalltool` | 先 `appCallable(visibility)` 拒 ⇒ 抛错回 View（JSON-RPC error），**不调** server；过了才 `ipc.call("callMcpTool")`，结果原样回 |
| `ui/open-link` | `bridge.onopenlink` | `openLinkDecision`：**只放 https**、拒 userinfo、拒非法 URL；拒时回 `{isError:true}`，**不** `window.open` |
| `ui/request-display-mode` | `bridge.onrequestdisplaymode` | 一律回 `{mode: "fullscreen"}`（「面」说了算）|
| `notifications/message`（`app.sendLog`）| `bridge.onloggingmessage` | `hostCapabilities.logging: {}` 已声明（#1677）。拆开 `level` / `logger` / `data` **两个落点**：面板（`emit log`）+ 宿主日志（`$lib/logger` → `logWrite` → `~/.legion/logs` 的 jsonl；release 下 LogWriter 只落 Warn 及以下，所以 View 的 warning/error 落盘、info 只在 dev 落盘）。硬上限：单条 data 序列化后 500 字符（超出截断并注明原长）；每 10s 最多 20 条，超出的只计数、下个窗口开头补一条「丢弃 N 条」。**不进对话、不进模型上下文** |
| `ui/notifications/size-changed` | `bridge.addEventListener("sizechange")` | 记 `contentSize`（只供调试看）|

> ✅ **2026-12-20 已修**：`#1640`（前半截，把 `setHostEventHandler` 接回 `wireEvents`）+ `#1668`（后半截，快照进下一轮 prompt）+ `#1668` 后续（六种 modality 全收、二进制落盘写路径）。
> 下面是当时（2026-12-19）查出的断点，留着记账 —— 别再拿它当现状：
>
> 原本 `App.svelte` 里 `getWorkbenchRuntimes().setHostEventHandler(...)` 把 `HostEvent` 转成
> `bus.emit("workbench/say" | "workbench/context")`（`lib/events/wire.ts` 里两个 listener 都还在）。
> **2026-11-11 App2 转正（`2288c0ad`）删原版 `App.svelte` 时这一句没搬过来** ——
> `setHostEventHandler` 当时全仓无调用者，`onHostEvent` 默认是 `() => {}`。

**`visibility`**（规范 apps.mdx §Visibility）—— 判据只有「含不含 `"app"`」/「含不含 `"model"`」：

| `visibility` | App 可调？（`appCallable`）| agent 可见？（`is_agent_visible`）|
|---|---|---|
| 没声明 | 可以 | 可见（默认 `["model","app"]`）|
| `["app"]` | 可以 | **不可见** |
| `["model","app"]` | 可以 | 可见 |
| `["model"]` | **拒** | 可见 |
| `[]` | **拒** | **放行** |

⚠️ 两边对 `[]` **故意不同**：agent 侧放行（「静默少给一个工具」查不出原因）；
App 侧拒绝（拒绝会当场报错、看得见；App 是不可信的那一方，宁严勿松）。

⚠️ `visibility` 是 `connectServer` 时的快照 —— server 中途改了不会即时反映。
⚠️ 它**不是权限系统**：管「谁看得见、谁调得到」，不管「有没有权」。

---

## 4. 沙箱与安全边界（G7 / G8）

- 标准要求 Host 与 sandbox **不同源**。
- **dev（http / https）**：拿**另一个回环别名**当沙箱源 —— `localhost ↔ 127.0.0.1`（同服务、不同 origin）。
  `sandboxProxyUrl` 只认 http(s)；`loopbackAlias` 只认这两个 hostname、**绝不返回 IPv6 字面量**
  （vite 只监听 IPv4；这条有单测钉着）。
- **生产（`tauri://localhost`）**：没有第二个源 ⇒ 降级 —— iframe `sandbox` 用
  `FALLBACK_IFRAME_SANDBOX = "allow-scripts allow-forms"`，**故意不带 `allow-same-origin`**
  ⇒ `srcdoc` 文档是**不透明源**，碰不到宿主 DOM / cookie / localStorage。
  同 `DOC_IFRAME_SANDBOX`（HTML 报告）一条隔离手法。
  ⚠️ 别加回 `allow-same-origin`：srcdoc 会继承宿主源 ⇒ 等于同源。
- **CSP**：`resources/read` 的 `contents[0]._meta.ui.csp` 一路传到 `attachView` → `withCspMeta`
  把 `<meta http-equiv="Content-Security-Policy">` **紧跟 doctype 放在文档最前面**
  （不靠 `<head>` 正则找位置；按 HTML 解析规则，开头的 meta 会进 head）。
  没声明的域名走 `'none'`（不是「不限」）；域名条目里带 `;` `'` `"` 空白的**整条丢掉**。
- **permissions**：`_meta.ui.permissions` 的布尔形态 → 规范的 `{ clipboardWrite: {} }` 对象形状
  （`toSpecPermissions`）→ iframe `allow` 属性。

| 威胁 | 谁挡 |
|---|---|
| App 碰宿主 DOM / 存储 | 不透明源（生产）/ 另一回环源（dev）|
| App 自己连没声明的外网 | CSP `<meta>` |
| App 调只给 agent 的工具 | `appCallable` |
| App 把浏览器引到危险 URL | `openLinkDecision` |

⚠️ CSP 是 `<meta>` 不是 HTTP 头（`sandbox.html` 是静态资源，发不了 per-App 头）——
它挡的是「App 自己连没声明的域名」；隔离是上一条不透明源的事。
**没做**：权限弹窗 / consent 关卡（`ui/message` 本来要靠它当「天然的 consent」，现在这条路也不通，见 §3.4）。

---

## 5. 真机验过什么 / 没验什么

**2026-12-19 真机（煊，新包）**：hemo / rush 各调 Excalidraw `create_view` ⇒
右栏出画布，两个画板互相独立、没有串（G9 结案）。

**没逐项在真机点过的**（只有单测 + 前端闸门 + 读 bundle）：

- 宿主状态页：loading / empty / error 上屏
- 握手后的定时重发
- `prefersBorder` 的 1px 边框外观
- 带扩展声明的握手（G4）—— 读 bundle 确认 Excalidraw 不读该声明
- 生产改不透明源后 Excalidraw 照常渲染（读 bundle：esm.sh 模块加载、`localStorage` 都有 try/catch）
- 固定 `{width, height}` 的实际渲染
- 「拒 `javascript:` 链接 / 拒 app-only 工具」的实点（快通道单测验过）

---

## 6. 验收清单（改这条链路时过一遍）

- `npm run typecheck`（`tsc --noEmit` + `svelte-check`）· `npm test` · 8 项 `check:*`（tokens / gates / icons / i18n / hljs / tailwind-classes / scroll-fade / tailwind-colors）
- `cargo test -p legion-core -p legion-ides` · `cargo fmt --all -- --check` · `cargo clippy … -D warnings`
- 要钉住的判据（都已落在单测里）：
  - `initialize` 发出去的 params 原文带 `extensions["io.modelcontextprotocol/ui"].mimeTypes`
  - `openLinkDecision`：https ✓；`javascript:` / `data:` / `file:` / `tauri:` / `http:` / userinfo / 非法 URL ✗
  - `appCallable`：`undefined` / `["app"]` / `["model","app"]` ✓；`["model"]` / `[]` ✗
  - `containerDimensionsOf`：量到 ⇒ 固定；量不到 ⇒ `{maxHeight: 6000}`；绝不 0×0
  - `feedPlan` 三条路
  - `toolInfoOf`：`inputSchema` 归一成 `type: "object"`
  - `withCspMeta`：紧跟 doctype；没有 doctype 放最前
  - `sandboxProxyUrl`：只认 http(s)、算不出 IPv6 地址

---

## 7. 文件地图

| 文件 | 干什么 |
|---|---|
| `crates/legion-core/src/mcp/client.rs` | MCP client；`initialize` 声明 MCP Apps 扩展（`UI_EXTENSION_ID` / `UI_RESOURCE_MIME`）|
| `crates/legion-core/src/domain/agent.rs` | `ToolDescriptor.visibility` + `is_agent_visible`（agent 侧过滤）；`ToolDescriptor.entrypoints`（过线的入口声明）|
| `crates/legion-webui/src/lib/workbench/catalog.ts` | 目录唯一入口 `catalogOf`（app 定义，全量）/ `launcherCatalogOf`（启动台入口，只算 entrypoints）|
| `crates/legion-webui/src/lib/workbench/host.ts` | 宿主原语：`createBridge` / `attachView` / `openLinkDecision` / `appCallable` / `containerDimensionsOf` / `wantFrameBorder` / `watchContainerSize` / `resendLater` / `sandboxProxyUrl` / `feedTool` / `pushToolCall` |
| `crates/legion-webui/src/lib/workbench/csp.ts` | `_meta.ui.csp` → `<meta>`；`permissions` → 对象形状 |
| `crates/legion-webui/src/lib/workbench/app-seed.ts` | `mcpAppOfTool` / `seedOfCall` / `sanitizeToolName` |
| `crates/legion-webui/src/lib/workbench/wire.ts` | `agent:stream` → 种子 → 打开 App |
| `crates/legion-webui/src/lib/workbench/runtimes.svelte.ts` | 运行态 `SessionStatus`；按 `(agentId, workbenchId)` 分桶 |
| `crates/legion-webui/src/lib/components/dock/DockResident.svelte` | 挂 iframe / 分派 builtin vs mcp / 边框 |
| `crates/legion-webui/src/lib/components/dock/ResidentState.svelte` | 宿主状态页 loading / empty / error |
| `crates/legion-webui/public/sandbox.html` | 沙箱容器（双层 iframe）|
| `crates/legion-webui/src/lib/workbench/fixtures.ts` | 内建**平台 app**（交付 / 浏览器）—— 不是 MCP App |

---

## 8. 已知边界 / 没做

- **inline / pip**：经煊拍板推迟（dock 只有 fullscreen）。
- **种子只认当前会话**：别的会话的调用 `ignored-other-agent`；没有待看队列；没有「从历史手动重开」。
- **`ui/message` / `ui/update-model-context` 的宿主事件没有订阅者** —— 已修（#1640 / #1668，2026-12-20）。
- **图标**：已接线（tool → server → toml `icon` → 首字降级）；真机视觉需人工确认。
- 目录只收 `ready` 的 server（无能力缓存）。
- `visibility` 是连接时的快照。
- 换主题动态推 `hostContext.styles` 没做（建 bridge 时读一次）。
- consent 关卡没做。
- **`by`（谁最后弄脏了）/ 操作日志**的旧设计（旧版 §8.5）没实现，且是给内置工作台写的 ——
  随 §10 作废；真要重开另开设计。

---

## 9. 落地记录（2026-12-19）

| 事 | 落点 |
|---|---|
| 清理「内置 MCP App」概念（内置 stopwatch + `InProcess` 承载）| #1621 |
| 目录接真发现 + `_meta.ui.csp` / permissions | #1622 |
| `dock = fullscreen` + 用对话里那次 `create_view` 带真 elements 打开 | #1623 |
| 宿主状态页（loading / 空态）+ isError 上屏 + 握手后定时重发 | #1628 |
| `hostContext.toolInfo` | #1631 |
| #146 两缺口（open-link 只放 https / tools/call 按 visibility 拒）+ G8 生产沙箱不透明源 | #1633 |
| G4 握手声明 MCP Apps 扩展 + G10 尺寸协商 | #1635 |
| 启动台副行用入口工具真 `description` + 首字徽标占 40px 槽位 | #1637 |

---

## 10. 已废弃：旧文档「内置 MCP App」的设计

2026-12-19 煊拍板：**「内置 MCP App」设计废弃**。
MCP App **一定**是外部装进来的 MCP server（`ui://` 资源）；
内建能力（`doc-viewer` / `browser-cast`）直接做成平台 app（Svelte 组件），不绕 MCP App。

旧文档提到的 `legion-core/src/builtin/`、`McpTransport::InProcess`、**内置秒表样本**——
均已从代码里删除（`inprocess.rs` 只剩 test double；`loader.rs` 钉着「旧的 `transport = "inprocess"`
配置必须报错」）。**别照旧文档开发**；回溯看 `git log -- docs/mcp-app.md`。

---

## 11. 还站得住的几条坑

- **发出去了 ≠ 收到了**：发送侧日志只证明「我调了 API」。`ONE_SHOT_EVENTS` 不缓存 ⇒
  得定时重发；判据放「收到 N 次」的计数器。
- **「以前验通过」不等于现在通**：`ui/message` 那条在 2026-10-30 验过，但 App2 转正换了壳、
  接线没搬 ⇒ 现在是断的（§3.4）。换壳 / 换宿主时，**验过的清单要整份回核**。
- **注释里的前提也会错**：`localhost ↔ [::1]` 那版把「入口不通」报成了「沙箱容器没报 ready」。
  报错说「A 超时」⇒ 先证明 A 的入口是通的。
- **空画布不等于空态**：App 在 elements 为空时未必挂画布 —— 宿主要自己画（`ResidentState`）。
- **`setHostContext` 会整份替换** ⇒ 局部更新走 `sendHostContextChange`。
- **规矩钉在测试里，不靠注释**：`loopbackAlias` 不返回 IPv6、`visibility` 两侧对 `[]` 的取舍，
  都由单测守着。
- **判据第一问**：换成另一种做法，这个量会不会一样？会 ⇒ 换一个。
