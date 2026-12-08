---
name: mcp-app-dev
description: **给 legion 加一个内置 MCP App（工作台）的完整开发指引**（2026-10-30 端到端打通后沉淀，t1 真调 + 界面真双向同步已人肉验过）。含：内置 = 传输不同其余全同的判据 · 从零加一个内置 server 的 7 步 · 三条链路（agent 调 / 用户点 / 双向同步）的接法 · ⚠️ 一条形状约束（同步阻塞 ⇒ server 必须独立线程）· **八个真踩过的坑**（注释里的 URL 前提是错的 / HTML 不接 AppBridge 会卡死挂载 / mock 返回字符串给假绿灯 / 时序竞态 / 字节数标签写错 / `mcp.tool` 必须是读操作 / **`Option` 型 builder 漏调 = 静默失效** / **否定断言在空数据时假绿**）· 更新 vs 重新加载怎么验 · 已知缺口。**触发场景：要加/改内置工作台、要接 MCP App 的 UI、agent 调了工具但界面不动、工作台卡在「沙箱 5s 没报 ready」、或要决定「内置 vs 第三方 server」时 load。**
---

# 内置 MCP App 开发指引

> **判据与设计理由**（什么算对、为什么这么设计）→ [`docs/mcp-app.md`](../../docs/mcp-app.md)
> **本文只管**：怎么动手、命令、检查表、失败形态。**不复制理由。**

> ⚠️⚠️ **代码在哪（2026-11-29 复核；旧的 10-31 那条「只在 exp 分支」是错的，已改）**：
> 这些**都在 `main` 上、被 git 跟踪**：`crates/legion-core/src/builtin/`（`mod.rs` / `stopwatch.rs` /
> `stopwatch_app.html`）、`crates/legion-core/src/mcp/inprocess.rs`、`crates/legion-core/tests/stopwatch_e2e.rs`、
> `crates/legion-ides/src/workbench_tool.rs`、前端 `crates/legion-webui/src/lib/workbench/host.ts`。
>
> ⚠️ **别去看 `exp/mcp-app-workbench`——它是更旧的预研版**：`git diff --stat main exp/mcp-app-workbench`
> 在这几条路径上 exp 反而少 1669 行，连 `stopwatch_app.html` 都没有。只有
> `crates/legion-core/examples/mcp_inprocess_probe.rs` 还留在那条分支上。
>
> ⚠️ **缺的不是代码，是接线**：`209b587`「拆掉 stopwatch / demo 的注册接线」之后，
> 线上没有任何内置 server 被注册（`builtin/mod.rs` 那句「stopwatch 只活在测试里」是真的；
> `main.rs` 里两处 `InProcess` 全在 `#[cfg(test)]`）。协议、传输、宿主通道、6 条端到端用例都在。
> **拆的是接线不是构想；没定的是形态**（无配置内部直连？还是另有载体？）。
>
> ⇒ **重做时第一件事是重接那根线，不是重新研究协议**（协议/通道已于 2026-11-29 逐环复核）。
> ⇒ **正式做的时候参照重写，不要复制**（判据：[`#147`](http://tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion/issues/147)）。
> 预研代码的价值**在结论不在代码** —— 搬一半进 main 会让两边开始漂移，
> 而且会让你不自觉地继承它的形状（比如秒表的零参数全局状态，**那正是 #147 判定的反例**）。

---

## 0. 先回答一个问题：这是「内置」还是「第三方」？

| | 内置 | 第三方 |
|---|---|---|
| 传输 | 进程内 mpsc（`kind: "inprocess"`） | stdio / http |
| 谁建连接 | 查表（`builtin::transport_for`） | spawn 子进程 / 连远程 |
| 依赖 | **零**（不起进程、不连网） | 要 npx / 网络 |
| 用在哪 | **验机制**（可控变量） | 接真实能力 |

**顺序不能反**：先内置跑通机制，再接第三方验边界。内置炸了问题一定在 legion 侧。

⚠️ 两者的差别**只有传输**。如果发现需要为「内置」写第二条 `call_tool` / `mount` 路径 —— 说明设计错了。

---

## 1. 从零加一个内置 MCP App（7 步）

### ① core：写 server 本体

`crates/legion-core/src/builtin/<name>.rs`

```rust
fn handle(method: &str, params: &Value, state: &Arc<Mutex<State>>) -> Result<Value, String> {
    match method {
        "initialize"    => /* protocolVersion + capabilities + serverInfo */,
        "tools/list"    => /* 工具清单，带 UI 的加 _meta.ui.resourceUri */,
        "resources/list"=> /* ui:// 资源清单 */,
        "resources/read"=> /* 返回界面 HTML */,
        "tools/call"    => /* 具体实现 */,
        other => Err(format!("没实现这个方法：{other}")),
    }
}

pub fn transport() -> InProcessTransport {
    let state = Arc::new(Mutex::new(State::default()));
    let handler: Handler = Arc::new(move |m, p| handle(m, p, &state));
    InProcessTransport::spawn(handler)
}
```

⚠️ **server 不做 `visibility` 过滤** —— 那是 Host 的责任。server 只管**声明**（`tools/list` 里带标记）。

### ② core：登记名字

`crates/legion-core/src/builtin/mod.rs`

```rust
pub fn transport_for(builtin: &str) -> Option<Box<dyn Transport>> {
    match builtin {
        "<name>" => Some(Box::new(<name>::transport())),
        _ => None,   // ⚠️ 返回 None =「不认识这个名字」，不要静默给个空的
    }
}
pub const NAMES: &[&str] = &[/* ... */];
```

### ③ core：确认 `McpTransport::InProcess` 有对应变体

`crates/legion-core/src/domain/mcp.rs` —— 第一次加时已经建好了。
⚠️ 它带 `#[serde(rename = "inprocess")]`（`rename_all = "camelCase"` 会拼成 `inProcess`，
而前端契约是整词小写）。有测试钉住，别删。

### ④ 前端：注册 + **注册完立刻 start**

`crates/legion-webui/src/lib/workbench/demo-servers.ts`

```ts
{ id: "<name>", name: "…", transport: { kind: "inprocess", builtin: "<name>" } }
```

然后在这个文件的 `registerDemoServers()` 末尾：

```ts
for (const cfg of DEMO_SERVERS) {
  if (cfg.transport.kind !== "inprocess") continue;   // 外部 server 不这么干
  if (known.get(cfg.id) === "ready") continue;
  await ipc.call("startMcpServer", { id: cfg.id });
}
```

**为什么必须抢着起**：`AgentSpec.workbenches` 是建 agent 那一刻装配的，而 `create` 幂等。
agent 先建好 ⇒ toolset 里永远没有工作台工具，**且不报错**。

### ⑤ 前端：侧栏候选（当前是 fixture，见已知缺口）

`crates/legion-webui/src/lib/workbench/fixtures.ts`

```ts
{
  id: "wb-<name>", name: "…", badge: "字",
  mcp: { serverId: "<name>", tool: "<工具名>" },  // ⚠️ 两处必须逐字一致
}
```

同时改：`lib/shell/nav.ts` 的 `WB_ICON`、`lib/ipc/mock-adapter.ts` 的 `MOCK_UI_TOOL`。

### ⑥ 写界面（`APP_HTML`）—— ⚠️ 必须接 AppBridge

```html
<script type="module">
  const { App } = await import(
    "https://esm.sh/@modelcontextprotocol/ext-apps@<ver>/app-with-deps"  // 自包含，不用解析依赖树
  );
  const app = new App({ name: "…", version: "0.1.0" });

  app.ontoolresult = (r) => { /* 用 r.structuredContent 校准界面 */ };

  await app.connect();   // 不传 transport ⇒ 默认走 window.parent
</script>
```

**不接的后果不是「按钮不能点」，是整个挂载卡死。** 见 §3 坑②。

### ⑦ 验：见 §4 检查表

---

## 2. 三条链路（缺一条都算没通）

```
① agent 调：agent → WorkbenchTool::call → McpManager::call_tool → Transport → server
② 用户点：View → AppBridge.callServerTool → Host oncalltool → IPC → Rust → server
③ 双向：  server 变 → AgentEvent::ToolResult → agent:stream → updateByTool → View.ontoolresult
```

### ③ 的接法（最容易漏）

`crates/legion-webui/src/App.svelte`：

```ts
unwireAgentTools = await ipc.listen("agent:stream", (e) => {
  if (e.type !== "toolResult") return;
  if (!e.ok) return;                    // 失败不改服务端状态，推了白推
  void getWorkbenchRuntimes().updateByTool(e.name).then(n => {
    if (n > 0) console.debug(`[legion] ${e.name} 调完了，更新了 ${n} 个工作台`);
  });
});
```

⚠️ **单独存 `unwireAgentTools` 来退订** —— `chat.disconnect()` 退的是它自己那条监听，
跟这条是两个独立的 `listen`。

⚠️ **`updateTool` 要求 View 实现 `ontoolresult`**。没实现的 View 推了也不动，
那种情况要退回 `reloadByTool`（重建 iframe，无要求但有闪烁）。

---

## 3. 真踩过的坑（八条，都付过代价）

### ① ⭐⭐⭐ 注释里的 URL 前提可能是错的

报错说「沙箱容器 5s 内没有报 ready」，看着像协议问题。实际：

```bash
lsof -nP -iTCP:1420 -sTCP:LISTEN     # → TCP 127.0.0.1:1420（只有 IPv4）
curl -sS -o /dev/null -w "%{http_code}" http://[::1]:1420/sandbox.html   # → 000
```

⇒ **先证明入口是通的，再谈内部逻辑。** 入口不通和内部故障长得一模一样。
（修复：`sandboxProxyUrl` 用 `127.0.0.1` 而不是 `[::1]`；两者同服务不同 origin，仍是 loopback。）

⚠️⚠️ **2026-11-02 补充，这条的教训比坑本身重要**：

这个坑**本 skill 早就记了**（连 `lsof` + `curl` 命令都写了），
但 **`main` 上的代码一直没修**（`ec26855` 写的就是 `[::1]`）——
写这份 skill 的人是在预研分支上验的，结论记进了文档，**修复没回主干**。

⇒ 结果：2026-11-02 做秒表时**又踩了一次**，报错一模一样。

**判据：结论进了文档 ≠ 防线进了代码。**
所以现在修的时候顺手做了两件事：

1. 抽了个纯函数 `loopbackAlias(hostname)`（`workbench/host.ts`）
2. 加了 `host.test.ts`，其中一条断言是 **「绝不返回 IPv6 字面量」**

负向验证过：把实现改回 `[::1]`，那条测试立刻红，报错消息精确到
`loopbackAlias("localhost") 返回了 [::1] —— IPv6 在 vite dev 下连不上`。

> **能靠测试守住的，不靠注释提醒。** 注释没人读；测试会红。

### ② ⭐⭐ HTML 不接 AppBridge ⇒ 挂载卡在 `await initialized`

正常握手 **4 条消息，缺一不可**：

```text
ui/notifications/sandbox-proxy-ready
ui/initialize
ui/notifications/initialized       ← 卡的就是这条
ui/notifications/size-changed
```

**验法**：挂 window 消息探针，把 `postMessage` 逐条录下来。

```js
window.__MSGS__ = [];
window.addEventListener('message', e => {
  window.__MSGS__.push({ from: e.origin, method: e.data?.method ?? '(其它)' });
});
```

有 1 条 vs 有 4 条，一眼分清「没起来」和「起来了没握上手」。

⚠️⚠️ **2026-11-02 补充：`await initialized` 原本没有超时 ⇒ 会「无声挂起」**

`host.ts` 里原来是裸 `await initialized`，而那个 Promise **永远不会 reject**。
握手没完成时表现为：

```text
④ 把 xxx 字节 HTML 交给沙箱（它写进内层 iframe）…
（然后就没有了 —— 没有下一步，也没有错误）
```

⚠️ **「卡住且不报错」比「报错」糟糕得多** —— 用户完全不知道该查什么。

实测撞到的场景：**mock 页不接 AppBridge**（纯静态说明页）⇒
`initialized` 永远不来 ⇒ 界面就那样挂着。

**已修**：`initialized` 加了 10s 超时，超时消息直接列出那 4 条握手消息 +
探针代码，把「查什么」写在错误里。

> 顺带记一条：**mock 的 View 也必须接 AppBridge**。
> 否则快通道不是「验不了界面」，而是**整个挂载挂住**。
> 现在 `MOCK_STOPWATCH_HTML` 是接了 AppBridge 的 ——
> 这样快通道能验完整握手 + 双向同步，只是「渲染」是说明页。

### ③ ⭐⭐⭐ 日志说「已推送」≠ View 收到了

`bridge.sendToolResult(result)` 里如果 `result` **形状不对**（比如是个字符串），
View 侧 schema 校验不过 ⇒ **静默丢弃**，宿主日志照样绿。

**判据：在 View 里放一个「收到 N 次」的计数器，只有它动才算真收到。**

⚠️ 高发位置：`mock-adapter.ts` 的 `callMcpTool` 必须返回真的 `CallToolResult`：

```ts
return {
  content: [{ type: "text", text: "…" }],
  structuredContent: { … },
};
```

### ④ ⭐ 时序竞态：注册必须在 `prewarm` 之前

`App.svelte` 的初始化顺序：

```text
① registerDemoServers()  ← 必须在前（含内置 server 的 start）
② agentPrewarm           ← 建 agent（装 workbenches 的时机）
③ chat.connect
```

⚠️ `prewarm` 是 `void tick().then(...)` **不 await** —— 顺序错了就是赛跑。
症状：**有时行有时不行**，最难查的一类。

⚠️ **2026-11-02 实测确认这个顺序在 `main` 上是错的**：
`agentPrewarm` 在 350 行发起、`registerDemoServers` 在 378 行 ⇒ **先建 agent 后注册 server**
⇒ `workbenches` 装配时是空的 ⇒ 工具进不了 toolset，**且没有任何报错**。

已挪到 `setAgent` 之后、`prewarm` 之前（两个约束的交集：既要让 agentId 先就绪，
又要赶在 prewarm 前把 server 备好）。

### ⑤ ⭐ 日志里的「字节数」别用 `.length`

```ts
log(`   ✓ ${html.length} 字节`);        // ❌ 这是 UTF-16 码元数
log(`   ✓ ${byteLength(html)} 字节`);   // ✅ new TextEncoder().encode(s).length
```

实测：`stopwatch_app.html` 文件 **10987 字节**，但 `html.length === 9228`
（464 个中文 + 一堆符号，每个多占 2 字节）。

⚠️ 当时日志写「9228 **字节**」⇒ 我去查「文件是不是被截断了」，**白查一轮**。

> **判据：数字是真的、但标签解释错了，比数字错更难查。**
> 要么算对，要么把标签写对。

### ⑥ ⭐⭐ `fixtures.ts` 的 `mcp.tool` 必须是**读**操作

**这个 `tool` 不是「随便挑一个」** —— 它是**挂载工作台时自动调一次**
用来给 View 喂初始数据的那个工具（`runtimes.svelte.ts` 的 `feedTool`）。

我给秒表填的是 `stopwatch_start`，心想「反正它返回一个表，界面就有数据了」。

⇒ 结果：**每挂载一次就凭空多一个秒表**。

```text
打开工作台      → +1 个表
切到别的 agent  → +1 个表     （每个 agent 各 mount 一次）
切回来          → +1 个表
```

用户看到的是「我什么都没点，怎么越来越多表」。

**判据：挂载 = 打开看一眼，它不该产生副作用。**
⇒ 这里必须是幂等的**读**操作（`list` / `read` / `get` / `status`）。

⚠️ 这个约束**没法从类型上表达**（它就是个字符串），所以用测试守住：
`fixtures.test.ts` 里有一条「每个 `mcp.tool` 都不是写操作」+ 负向验证
（`looksLikeWrite` 检测器本身也被测，防「检测器永远为真」的假绿灯）。

### ⑦ ⭐⭐⭐ `Option` 型 builder 漏调 = 静默失效（`with_mount_source`）

**症状**：热拔插链路「全绿」—— 单元测试 6 条过、clippy 干净、编译通过，
慢通道实测却是：**打开秒表工作台，t1 说看不到任何工具。**

**根因**：`McpManagerHost` 构造处调了 `.with_workbench_caller(...)`，
**没调 `.with_mount_source(...)`**（全仓 `grep with_mount_source` **零调用**）。

```text
mount_source: None  ⇒  refresh_spec: None  ⇒  TurnStart hook 从没装上
                    ⇒  agent 的 schema 永远是空的，且不报错
```

**判据一：生产环境必须装上的东西，不要做成 `Option` 型 builder 的可选调用。**
漏了编译器不管你，运行时也不吭声 —— 这是最难查的一类。

**判据二：非要做成 builder，就在用到它的地方加运行时检查，错误消息里直接写修法。**

```rust
let Some(source) = &self.mount_source else {
    return Err(format!(
        "没装 mount_source：工作台能开，但 agent 拿不到工具。\
         修法：构造 host 时调 `.with_mount_source(...)`"
    ));
};
```

⚠️ 错误消息里**必须出现字段名**（`mount_source`）—— 不然照着报错也修不了。
测试就断言这个字串。

**判据三：配负向验证。** 把检查拿掉，那条测试必须红。

```rust
#[test] fn 没装_mount_source_时_attach_必须报错() { /* 断言 Err + 消息含 mount_source */ }
#[test] fn 装了_mount_source_之后_attach_正常() { /* 断言 Ok */ }
```

⚠️⚠️ **为什么之前 6 条测试全绿也没抓到**：那 6 条是**直接构造 hook** 测的
（测的是零件），**绕过了 host 装配**（测不到接线）。
⇒ **零件绿 ≠ 装配通。** 慢通道一句话就能定位，因为那里跑的是真装配。

### ⑧ ⭐⭐ 否定断言在「什么都没有」时**假绿**（`!contains` 的陷阱）

**症状**：写完接线测试，负向验证一跑 —— 装配线拿掉，有几条**照样是绿的**。

**根因**：那几条是**否定断言**：

```rust
assert!(!sp.contains("t2-only-server"), "不许泄漏");
```

装配线一断 ⇒ HUD 里压根没有 `mcp:` 行 ⇒ `t2-only-server` **自然不出现**
⇒ 断言成立 ⇒ **绿**。但它什么也没证明。

**判据：否定断言（`!contains` / `is_empty` / `assert_ne`）必须配一条「肯定前提」。**

```rust
// ① 前提：该出现的必须先出现（这一步在装配断开时红）
assert!(sp.contains("t1-own-server"), "前提没成立，后面的断言证明不了任何事");
// ② 结论：不该出现的不许出现
assert!(!sp.contains("t2-only-server"), "跨 agent 泄漏");
```

**⚠️ 怎么发现这一类**：**负向验证必须真跑**，而且要**逐条看哪些红了**。
「整体 FAILED」不够 —— 要看**具体哪几条红、哪几条还绿着**。
2026-11-03 实测：4 条里只红了 2 条，绿的 2 条里就有这条假绿的。

⚠️ **为什么容易漏**：绿的那些看起来「符合预期」（确实没泄漏啊）——
但**没有验证力的绿 = 没写这条测试**。

---

## 4. 交付前检查表

### 后端

```bash
cargo test -p legion-ides --test workbench_tool    # 必须 4 passed，且主验收是**真调**
cargo run -p legion-core --example mcp_inprocess_probe   # 传输层前提
```

⚠️ 「工具在列表里」不算数 —— 要**真 call 一次**并断言状态真变（`toolset_coverage.rs` 守的那个病）。

⚠️⚠️ **装配检查（零件绿 ≠ 装配通，§3 坑⑦）**：

```bash
grep -rn "with_mount_source\|with_workbench_caller" crates/   # 生产构造点都调了吗
cargo test -p legion-ides --test host                        # 含「没装 mount_source 必须报错」
```

**判据**：builder 上的每个 `Option` 型依赖，生产路径都要有调用点。
`grep` 到只有定义、没有调用 = 静默失效，测试一条都不会红。

### 前端

```bash
cd crates/legion-webui
npm run typecheck && npx svelte-check --threshold error
npm test
npm run check:tokens
npm run check:i18n      # ⚠️ i18n-exempt 只能写在**上一行或上两行**，多行注释会被切断
```

### 人肉（慢通道）

- [ ] agent 的工具列表里有这个工具，**调完状态真变**
- [ ] 点开能渲染，按钮点了 **server 真的收到**（不是只动本地显示）
- [ ] **双向**：agent 调完 → 界面跟着变
- [ ] 负向：调**别的**工具，这个工作台**不动**

---

## 5. 更新 vs 重新加载：怎么验

**别用「按钮文字变没变」当判据** —— 那个真值在 server 里，reload 后重新拉一次照样对，
两种做法看起来一模一样。

用这两个量（在 View 里加面板显示）：

```js
const IID = Math.random().toString(36).slice(2, 7);   // 每次加载新生成
let rxCount = 0;                                       // 实例内累加
app.ontoolresult = (r) => { rxCount++; /* 更新面板 */ };
```

| | reload | update |
|---|---|---|
| 实例 id | **新** | 同 |
| 收到次数 | 重置为 1 | **累加** |

判据设计第一问：**「换成另一种做法，这个量会不会一样？」会 = 换一个。**

---

## 6. 已知缺口（别当已实现）

| 缺口 | 现状 |
|---|---|
| `visibility: ["app"]` | **全仓零实现** ⇒ app-only 工具会漏给 agent |
| 侧栏候选 | 手写 fixture，没接 `host.ts` 已备好的 `uiTools` |
| 热拔插 | 启动一次性全挂；所有 Ready 挂给所有 agent |
| `onopenlink` | 零过滤 |
| View 尺寸协商 | `size-changed` 收到了但界面没用它 |
| 多 agent 各看各的 | 秒表状态一个进程一份，**未按 agent 分桶** |

---

## 7. 失败形态对照

| 症状 | 先查 |
|---|---|
| 「沙箱容器 5s 内没有报 ready」 | `lsof` + `curl` 那个 URL（§3 坑①） |
| 卡在「④ 把 HTML 交给沙箱」不动 | View 接没接 AppBridge（§3 坑②） |
| 日志「已推送 tool-result」但界面没变 | View 有没有 `ontoolresult`；`callMcpTool` 返回形状（§3 坑③） |
| agent 工具列表里没有工作台工具 | 终端有没有 `[legion] 装上工作台工具 n=N`；没有 = 没 mount 到；有但没工具 = 没进 toolset |
| 「✓ View 握手完成」打印两遍 | `dispose` 有没有调 `AppBridge.close()` |
| 刷新后 View 本地状态丢了 | 走到了 `reloadByTool` 而不是 `updateByTool` |
| `kind=inprocess` 注册报错 | `#[serde(rename="inprocess")]` 还在不在 |
| **切 agent 之后「我的东西不见了」** | `connectServer` 有没有在调 `startMcpServer`（§7.1）|
| **tab 打开了，agent 仍说看不见工具** | ⭐ `grep -rn with_mount_source crates/` —— **零调用点 = hook 从没装上**（§3 坑⑦）|

### 7.1 ⭐⭐ 「切 agent 之后有状态 server 的数据没了」

**症状**：t1 开了个表 → 切到 t2 → 切回 t1 → t1 说「我的表不见了」。
**而且不报错** —— 后续调用只会得到「没有这个 id」。

**根因**：把「打开一个 tab」当成了「启动 server」。

```text
打开工作台 tab → connectServer() → startMcpServer → 新的 transport = 空的 State
```

（`start()` 原实现无条件重建；`transport_for()` 每次新建一份 `State`。）

⇒ **每次切 agent 都造一个全新的空 server**，旧的那个还在进程里活着但没人持有它。

**判据：mount 只是热拔插 toolset，不碰 server 生命周期。**（2026-11-02 煊定）

| 是谁的事 | 归谁 |
|---|---|
| server 实例起来 / 停掉 / 重建 | **平台域** —— `McpManager` |
| 把某个 server 的 toolset 挂到某个 agent | 装配（`AgentSpec.workbenches`）|
| 打开一个工作台 tab、读它的界面 | **视图** —— `connectServer`，**只读** |

⚠️ **「打开 tab」是用户看一眼，凭什么叫它启动进程 / 重置状态？**

⚠️ **推论：关掉 tab 也**不该**停 server。**

> 「不会停是正常的。因为 MCP server 自己进程内状态自己管理。
>  工作台只是个前端呈现，不管生命周期。」—— 煊 2026-11-02

⇒ 「关 tab 不停 server」是**正确行为**，不是待办。
（我一开始把它写成遗留问题，被当场纠正。）

| 层 | 管什么 | 不管什么 |
|---|---|---|
| **MCP server** | 自己的进程内状态 | 谁在看 |
| **平台**（`McpManager`）| 实例起来 / 停掉 / 重建 | 里面存了什么 |
| **工作台**（视图）| 呈现 + 交互 | **生命周期，一点都不碰** |

**两道防线都要有**（缺一个都会复发）：

| 防线 | 位置 | 守什么 |
|---|---|---|
| 语义：`start` 幂等 | `McpManager::start` | 已 Ready 直接返回，不重建 |
| **结构：`connectServer` 只读** | `workbench/host.ts` | 用 `listMcpServers` 查状态，**不调 start** |

⚠️ **光有第一道不够**：那是症状层，将来任何新调用方都会重蹈覆辙。
**结构上不让它有这个机会**才对。

⚠️ `Failed` 状态**不**短路（要允许重试）；只有 `Ready` 才幂等。

### 7.2 ⭐⭐⭐ MCP toolset 什么时候刷新：**turn 边界**，不是实时

> 「每次 turn 开始的时候搜集注册的 mcp 的 tools 覆盖到 agentruntime.toolset 是最合适的。
>  注册≠已经 toolset.add 进去了。只是说明这个 agent 当前拥有这些 mcp，
>  turn 启动的时候才加 toolset。」—— 煊 2026-11-02

**核心概念分离：**

| 概念 | 含义 | 存在哪 |
|---|---|---|
| **注册** | 这个 agent **拥有**这些 server | `McpRegistry`（内存态） |
| **生效** | toolset 里**真的能调** | `ToolSet`，**只在 TurnStart 变** |

#### 为什么不能实时（三个硬理由）

**① `submit` ≠ turn 开始**
`AgentHost::submit` 只是往队列投一条 Input 立刻返回。agent 正忙时消息**只是排队**
⇒ 在 submit 里改 toolset = 改在**当前 turn 中间**。

**② 改 `tools` 会废掉整个 prompt cache**
`tools` 数组在 hashed request prefix 的**最前面**。改它——哪怕只增删一个工具——
prefix 字节就变了，**cache 全废**（tools + system + 全部历史，按全价重算）。

> Anthropic 的 `tool_addition` / `tool_removal` 也因此定在 **turn 之间**。

**③ turn 内 `specs()` 每个 iter 重读**
`run_loop → loop { run_iteration → ask_llm → self.tools.specs() }`
⇒ turn 中间改表，**下一个 iter 就变**，而 LLM 上下文里还带着旧 schema 的 tool_calls。

（`exec_tools` 拿到已移除的工具会报「未知工具」而不 panic，所以不崩 ——
 但没人想要那个中间态。）

#### 实现：`Stage::TurnStart` hook

```rust
pub enum Stage {
    TurnStart,      // ⭐ 一轮开头一次 —— 在第一次请求 LLM 之前
    PerIteration,
    TurnEnd,
}
```

`begin_turn()` 里跑 `hooks.at(Stage::TurnStart, &mut ctx)`
⇒ **位置精确**。而 `Hook::apply(&self, ...)` 是 `&self`
⇒ hook 实例可以持有 `ToolSet` 的 clone 在 turn 开始时改它。

⚠️ **不需要改上游** —— `ToolSet` 是 `Clone` 的（内部 `Arc<RwLock<..>>`，
clone 共享同一张表）。之前我们**造完直接送进去、没留引用**，所以改不了。
现在 `Assembled { toolset }` 把它带出来了。

#### ⚠️ 怎么把 MCP 工具从扁平表里挑出来

`ToolSet` 是一张扁平表，平台工具和 MCP 工具混在一起。清理时靠**前缀**：

```
mcp_<server>__<tool>     ← 例如 mcp_stopwatch__start
```

为什么不用「记录上次装了哪些名字」：**那多一份要对齐的状态**
（记录 vs 表里实际有什么，一旦不同步就是「清了不该清的 / 没清干净」）。
前缀是**从名字本身推出来的**，不存在第二份真相。

⚠️ 为什么不照搬 ides 的 `mcp_<server>_<tool>`（单下划线）：
我们的平台工具叫 `legion_audit_detail`，单下划线分不清哪段是 server。
⇒ 取并集：**`mcp_` 前缀（一眼认出）+ `__` 分隔（能切开归属）**。

#### ⭐ 三类 MCP 一视同仁

| 类型 | 怎么注册 |
|---|---|
| **内置 MCP App**（秒表） | 打开工作台 tab |
| **第三方 MCP App** | 打开工作台 tab |
| **侧载 MCP**（无 UI） | 将来由 MCP hub / agent 配置（#133）|

**挂载环节完全不区分** —— 都是「查注册表 → `mount(id)` → 装工具」。
「是不是工作台」只是**一个标记**，不影响挂载。

> 「如果我们的设计无法涵盖 mcp、mcp app（builtin）、mcp app（3party），
>  那我们的设计就有点问题了。」—— 煊 2026-11-02

#### ⚠️ 删掉的那个病根

`ready_mounts()` 原来把**所有 Ready 的 server 挂给所有 agent**：

```rust
// ❌ 已删除
let ready = mcp.list().filter(|s| s.is_ready());
ready.iter().filter_map(|id| mcp.mount(id).ok()).collect()
```

症状：**没打开秒表工作台，t1 也能看见秒表工具。**
⇒ 现在 `workbenches` 一律传空，真正的工具从 `McpRegistry` 在 turn 开始时装。
