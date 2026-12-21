---
name: mcp-app-workbench
description: **用户要创建「工作台」时看这本 —— 工作台 = 用 MCP App 来做**（一个 MCP server + 一个能在右栏直接打开、能和 agent 协同的 HTML 界面）。从零做出一个能在 legion 里被点开的 MCP App：官方 ext-apps 文档路径 · tool + resource + View 三件套 · 用户能直接打开（空参数入口 / entrypoints / 空态和错误页）· 和 agent 的双向协同（agent 调工具 → 界面更新；界面往模型报上下文；工具调用按 visibility）· 装进 legion 并真点验收。**触发：用户说要做/新建/改一个「工作台」、给 MCP server 配界面、写 MCP App 时 load。**
version: 0.2
---

# MCP App 工作台

用户说「做一个 XX 的工作台 / 给我个 XX 的界面」= 让你**做一个 MCP App**：一个 MCP server（tool）+ 一份 `ui://` HTML 资源（View）。legion 把 View 渲染在右栏，用户从「启动台」能点开它。

> 动手前先决定用哪套工具：建议直接照官方 agent skills 做（§1 最后一栏）。本文是骨架 + 必做清单 + 验收；细节以官方文档为准。

## 1. 官方文档（github.com/modelcontextprotocol/ext-apps）

| 看什么 | 路径（相对仓库根） |
|---|---|
| 规范（**最新 draft**，含 `entrypoints` 等新字段） | `specification/draft/apps.mdx` |
| 规范（版本化 2026-01-26） | `specification/2026-01-26/apps.mdx` |
| 手把手教程 / 概念 / 模式 | `docs/quickstart.md` · `docs/overview.md` · `docs/patterns.md` |
| CSP、授权、测试 | `docs/csp-cors.md` · `docs/authorization.md` · `docs/testing-mcp-apps.md` |
| 官方 agent skills（建新 / 给已有 server 加界面 / 从 OpenAI App 迁 / 从 web app 转） | `plugins/mcp-apps/skills/`：`create-mcp-app` · `add-app-to-server` · `migrate-oai-app` · `convert-web-app`（索引 `docs/agent-skills.md`） |
| 可跑示例 server | `examples/*-server/`（system-monitor、cohort-heatmap、map、pdf、budget-allocator…） |
| SDK | npm `@modelcontextprotocol/ext-apps`（View 侧 `App`）· `@modelcontextprotocol/ext-apps/server`（`registerAppTool` / `registerAppResource` / `RESOURCE_MIME_TYPE`） |

## 2. 三件套（缺一不可）

1. **tool**（入口工具）：agent 调它，它在 `_meta.ui.resourceUri` 里指向 UI 资源；
2. **resource**：`ui://<你的app>/mcp-app.html`，`mimeType: "text/html;profile=mcp-app"`（= 常量 `RESOURCE_MIME_TYPE`），内容是 HTML；
3. **View**：那份 HTML 里的脚本，用 SDK 的 `App` 连宿主。

```ts
// server.ts
const resourceUri = "ui://my-workbench/mcp-app.html";

registerAppTool(server, "get-my-data", {
  title: "Get My Data",
  description: "一句话说清这个工作台看什么。",
  inputSchema: z.object({}),                    // 见 §3：必须接受空参数 {}
  annotations: { readOnlyHint: true },
  _meta: { ui: { resourceUri, entrypoints: [{ type: "global" }] } },
}, async () => {
  const data = await loadData();                // 不许改东西；直接返回能画的内容
  return { content: [{ type: "text", text: JSON.stringify(data) }], structuredContent: data };
});

registerAppResource(server, resourceUri, resourceUri, {
  mimeType: RESOURCE_MIME_TYPE,
  // 需要外网/额外能力时在这里声明，见 §6
  // _meta: { ui: { csp: { connectDomains: ["https://api.example.com"] }, permissions: { clipboardWrite: true }, prefersBorder: true } }
}, async () => ({
  contents: [{ uri: resourceUri, mimeType: RESOURCE_MIME_TYPE, text: await readHtml() }],
}));
```

```ts
// View 脚本（打进那份 HTML）
import { App } from "@modelcontextprotocol/ext-apps";
const app = new App({ name: "My Workbench", version: "1.0.0" });

// ⚠️ 必须在 app.connect() 之前注册 —— 宿主发的通知不缓存，晚注册会丢
app.ontoolresult = (result) => render(result.structuredContent ?? result);
app.onhostcontextchanged = (ctx) => renderContext(ctx);
app.ontoolinput = (p) => showPending(p.arguments);

app.connect();                                   // View 发起 ui/initialize
```

要点：

- **`_meta.ui.resourceUri` 是唯一能指认入口的东西**，别用 tool 名猜。
- 返回里放 `structuredContent`（View 直接拿对象）；`content` 里放同一份可读文本 / JSON 也行。
- server 的 `initialize` **不用**声明 `extensions["io.modelcontextprotocol/ui"]`（legion 会声明自己的）——很多真 server 都没声明，照样被识别。
- `structuredContent` 与 `content` 内容要一致（同一份 JSON 最省事）。

## 3. 必须做到：用户能直接打开

用户从启动台点开一张卡片，**不等 agent 先调**。规则很直白：

| 你的入口工具 `inputSchema` | 点开时发生什么 |
|---|---|
| 允许 `{}`（无 `required`）+ `{}` 能返回一条能画的结果 | ✅ 宿主用 `{}` 调一次，把结果推给 View，直接出来 |
| 有必填参数（`required` 非空） | 宿主**不调**，画空态（「还没有内容」+「帮帮我」按钮） |
| 允许 `{}` 但 `{}` 回了 `isError` | 画错误页（原文上屏 +「帮帮我」按钮） |

所以：

1. 入口工具写成 `z.object({})`（没有任何参数），或全部字段 `.optional()` / `.default()` —— zod 转 JSON Schema 后它们不会进 `required`。
2. **`{}` 必须返回一条能画的结果**，不是 `isError`。反例：一条「画 issue 图表」的工具 `required` 是空的，但调 `{}` 时回 `isError: "Either issueId or issueUrl must be provided"` ⇒ 点开就是错误页。
3. `{}` 该返回什么？**默认视图**：最近的数据、空的表格、等你下一步的界面。**打开时不许有副作用**（别创建、别扣费、别改状态）——设 `annotations: { readOnlyHint: true }`。
4. 按 draft 规范声明 `_meta.ui.entrypoints: [{ type: "global" }]`（从应用列表打开）或 `[{ type: "thread" }]`（在对话里打开）。规范要求入口工具：**MUST 接受 `{}`**、成功时**必须返回能渲染的结果**、**SHOULD NOT 改东西**。（在 legion 里：**声明了才会出现在启动台**；没声明的话，agent 调这个工具时右栏照旧会打开它的 View，但启动台没有可直接点开的卡片。）
5. View 收到 `tool-result` 就画，不要自己再调一次入口工具去补数据（会变成两次调用）。

**不能直接打开时**：空态 / 错误页上 legion 宿主自带「帮帮我」按钮。用户点了，宿主会发一条消息给当前会话的 agent（带上 MCP server id、工具名、必填参数清单、出错原文），agent 自己去 attach / 调 —— 你不需要写任何东西，把 `description` 和 `inputSchema` 写清楚就行（agent 靠它们补参数）。

## 4. 人际协同（要求，不是可选）

工作台不是一张死图，要和 agent 双向来回。要覆盖三件事：

### 4.1 agent 调入口工具 → 界面更新

- agent 在对话里调入口工具 ⇒ 右栏自动打开 / 聚焦这个工作台，并把这次的 `tool-input` 与 `tool-result` 推给 View。
- View 侧：`connect()` 前注册 `ontoolinput` / `ontoolresult` / `onhostcontextchanged`；**每次收到新的 `tool-result` 都要重画 / 换状态**——同一个 View 会被反复喂新结果，别只认第一次。
- 之后 agent 再调一次 ⇒ 同一个 View 收到新结果刷新。所以「用户点了界面上的筛选」之类状态，最好设计成 agent 调工具时带参数进来。
- 可以先调一次工具让界面出数据（这一步无需用户做什么）。

### 4.2 界面 → 模型：`ui/update-model-context`

- SDK：`app.updateModelContext({ content: [{ type: "text", text: "用户在图表上框选了 12-01~12-07" }], structuredContent?: {...} })`
- 语义：告诉模型「我现在显示什么 / 用户做了什么」，**覆盖式**（只保留最后一条），用于**未来轮次**，不触发立刻回答（要立刻说一句用 `ui/message`）。
- **先查宿主声明**：`app.getHostCapabilities()?.updateModelContext` 为真才发；没声明就别依赖。legion 0.9.0 起六种 modality 全声明（`text` / `structuredContent` / `image` / `audio` / `resource` / `resourceLink`）。
- `image` / `audio` 块（`{ type, data: <base64>, mimeType }`）：legion **落盘、快照里只写文字路径**（`![工作台图片](/abs/path)` / `工作台音频：/abs/path`）—— agent 想看自己调 `legion_vision`、想听自己 `legion-asr`，不把 base64 灌进 prompt。别指望「模型立刻看见图 / 听见声音」。
- `resource`（带 text 的写文本、带 blob 的落盘写路径、只有 uri 的写 uri）与 `resource_link`（写 uri + name）同理，都是文字。
- 读不出内容的上报（没 text、也没可识别的块）**不会覆盖**旧快照。
- 用它把用户在界面上的动作报给 agent，下一个用户消息到来时 agent 能读懂上下文。

### 4.3 `ui/message` 别乱用

- SDK：`app.sendMessage({ role: "user", content: [...] })`——请宿主把一句「用户说的话」放进对话。
- **别拿它替用户发指令**：界面是外部内容，不能伪造用户轮次。legion 里这条路是通的（#1640）：消息会进对话（和用户手打的 user 消息同一个落点）。
- 想让 agent 干活：让用户自己在对话里说，或走宿主「帮帮我」（§3）；界面上的按钮→动作，走 `callServerTool`（§4.4）。

### 4.4 界面自己调工具：`callServerTool`

- `const r = await app.callServerTool({ name: "poll-system-stats", arguments: {} })`
- 只能调 `visibility` 允许 App 调的工具：没声明 / `["app"]` / `["model","app"]` 可以；`["model"]` 或 `[]` 会被宿主拒（回 error，不调 server）。
- 轮询、刷新、点了按钮按需取数 ⇒ 把这些工具声明成 `_meta.ui.visibility: ["app"]`（只给界面用，agent 看不到）。
- 宿主不持 MCP client，不要自己直连 server；一律走 `callServerTool`。

### 4.5 宿主给你的上下文（`hostContext`）

- `theme` / `platform` / `displayMode`（**只有 `fullscreen`**，别为 inline / pip 做布局；`ui/request-display-mode` 一律回 `fullscreen`）
- `containerDimensions`：量到就是固定 `{width,height}`（右栏尺寸），量不到是 `{maxHeight: 6000}`；View 发 `size-changed` 只被记录、不会改 iframe 大小（容器归宿主控）。
- `styles.variables`：宿主的色板变量；用它们配色，别写死亮色主题（默认深色）。
- `toolInfo`：入口工具的定义（含 `inputSchema`）。
- 宿主在握手完成后会隔一小段重发 `host-context-changed`（多次），所以 `connect()` 前注册好 `onhostcontextchanged` 就能收到最初那份。
- `ui/open-link`：只放 **https** 链接；`http:` / `javascript:` / `file:` 会被拒并回 `{isError:true}`。

## 5. 最小可用的一个页面长什么样

```html
<!doctype html>
<html lang="zh">
<head><meta charset="utf-8"><title>My Workbench</title></head>
<body>
  <div id="main">加载中…</div>
  <button id="refresh">刷新</button>
  <script type="module">
    import { App } from "@modelcontextprotocol/ext-apps";
    const app = new App({ name: "My Workbench", version: "1.0.0" });
    const main = document.getElementById("main");
    app.ontoolresult = (r) => {
      const d = r.structuredContent ?? {};
      main.textContent = JSON.stringify(d);     // 你的渲染
    };
    document.getElementById("refresh").onclick = async () => {
      const r = await app.callServerTool({ name: "get-my-data", arguments: {} });
      app.ontoolresult?.(r);
    };
    app.connect();
  </script>
</body>
</html>
```

打成一个自包含单文件（vite + `vite-plugin-singlefile`，或手工内联）——最省事，不需要声明 CSP。（官方 quickstart 的 `vite.config.ts` 就是这个做法。）

## 6. 资源上的声明（按需才写）

- **单文件自包含 ⇒ 什么都不用声明**。要加载外部脚本、图片、字体、`fetch` 外网、嵌 iframe，就必须在 resource 的 `contents[0]._meta.ui.csp` 里声明，否则默认一律拒（`'none'`）：
  `{ "ui": { "csp": { "connectDomains": ["https://api.example.com"], "resourceDomains": ["https://cdn.example.com"], "frameDomains": [], "baseUriDomains": [] } } }`（`connectDomains` = fetch/XHR/WebSocket；`resourceDomains` = 脚本/图片/样式/字体）
- `permissions`：要剪贴板等写权限就声明（如 `{ "clipboardWrite": true }`）；**不许假设一定给了**，用特性检测兜底。
- `prefersBorder`：写 `true` 才画那圈 1px 边框；不写没有。
- 沙箱：View 跑在隔离 iframe（不透明源）里——**碰不到宿主 DOM / storage**；`localStorage` 别当持久存储（重开可能没有）；`ui/set-view-state`、`sampling`、`ui/download-file` legion 都没支持，别依赖。

## 7. 装进 legion、给用户真点验收

1. **装**：用 `legion_mcp` 工具 `action=install`（stdio：`command` + `args` + `env`；http：`url` + `headers`；`shared: true` 装公共 / 默认只装给自己），再 `action=attach` 给自己，工具才进你的工具表。
2. 装完**要让用户刷新一下页面**：启动台（右栏的目录）只在页面启动 / 打开 MCP 面板时拉一次，新装完不刷新看不到新卡片。
3. 启动台的卡片：名字来自 server 名（一个 server 只有一条带 UI 的 tool）或 `server · tool`；副行是入口工具 `description` 首行；徽标是首字。
4. **逐条真点**（别只看单测通过）：
   - [ ] 从启动台**直接点开卡片**：无对话也能出来（这就是 §3 的「直接打开」）。
   - [ ] 对话里让用户/自己调一次入口工具：右栏自动打开并显示结果；再调一次 ⇒ 界面刷新。
   - [ ] 界面上的按钮调 `callServerTool`：数据回来了、界面变了。
   - [ ] `required` 非空 / 回 isError 的情况：看到空态或错误页 + 「帮帮我」按钮；点它 ⇒ 对话出现用户消息 ⇒ agent 调工具 ⇒ 右栏变正常。
   - [ ] `getHostCapabilities()` 里没有的能力（`sampling`、`viewState`）不要依赖；有的：`updateModelContext`（六种 modality）、`logging`、`message`（**只 text 块**，其余 modality 没声明）。
   - [ ] 打包版（Tauri 真机）上再点一次——dev 与真机的沙箱不一样。

## 8. 坑表（真踩过的）

| 症状 | 原因 | 怎么办 |
|---|---|---|
| 点开是「没能打开」错误页 | `{}` 调入口工具回 `isError` | 让 `{}` 返回一个默认视图（不是错）；有必填就承认它是「没种子 + 空态」 |
| 点开是「还没有内容」空态 | `inputSchema.required` 非空 ⇒ 宿主没调 | 全 optional / default，或改成无参只读查询 |
| 界面里的 `callServerTool` 报错 | 该工具 `visibility` 是 `["model"]` 或 `[]` | 给界面用的工具标 `visibility: ["app"]`；或去掉声明 |
| `ontoolresult` 没被叫 | 注册晚于 `connect()`（事件不缓存） | 在 `connect()` 前注册 |
| `fetch` 外网被拒 | 没声明 `_meta.ui.csp` | 在 resource `_meta.ui.csp` 写 `connectDomains` / `resourceDomains`，或单文件内联 |
| 装完启动台没卡片 | 目录没刷新 / server 没 ready / 工具没有 `_meta.ui.resourceUri` / 没声明 `_meta.ui.entrypoints` | 刷新页面；查 `tools/list` 原文里那条工具的 `uiResource` 是不是 `ui://…`、`entrypoints` 是不是有 `{type:"global"}` 或 `{type:"thread"}`（没声明 entrypoints 的 tool UI 只在 agent 调它时开 View，不进启动台） |
| 想让「用户点一下 → agent 干活」 | 用 `ui/message` 发对话 | 用户自己说 / 宿主「帮帮我」；界面内动作走 `callServerTool` |
| 错误页里 `**Input Error**` 星号原样 | 宿主按纯文本显示原文，不美化、不吞细节 | 不是 bug |
| 界面用的 `size-changed` 没效果 | 宿主不按 View 报的尺寸改 iframe | 用 `containerDimensions` 自适应布局 |
