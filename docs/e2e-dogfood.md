# Tauri E2E / Dogfood —— 让 agent 自己验慢通道

> **结论先行**：Windows 上让 agent 自动化验 Tauri 应用，**不需要** `tauri-driver` / `msedgedriver` / WebdriverIO。
> 给窗口加一行 `additionalBrowserArgs` 开 CDP 端口，用**已有的 CDP 工具**就能
> 操作真窗口 + 调真 IPC。
>
> 2026-10-18 实测通过（§6 有原始输出）。
>
> ⚠️ **平台边界：这套只在 Windows 成立**。macOS（WKWebView）上同一份配置**被静默忽略**
> —— 字段合法、被接受、不报错，就是不开端口（2026-10-18 本机实测，见 **§4.5**）。
> **macOS 的慢通道仍然是人肉验收。**

---

## 1. 为什么需要这个

legion 立项的两大理由之一是**可测试性**：UI 层能自动化验证，而不是只能人眼看。

但 `AGENTS.md` 原先挂着一条实测事实：

> **agent 在 Tauri 窗口里点击不可靠** —— 合成点击有时能进、有时进不去。
> **交互验收仍以快通道（CDP）为准**（慢通道只用来看"有没有到界面/有没有报错"）

⇒ 测试分层里 **L3（真 IPC 集成）一直是人肉**，这是唯一的洞：

| 层 | 验什么 | 走哪条 | 状态 |
|---|---|---|---|
| L1 逻辑 | 纯函数 / store | vitest | ✅ 有 |
| L1 样式 | 不许硬编码色值 | `npm run check:tokens` | ✅ 有 |
| L1 文案 | 不许硬编码中文 | `npm run check:i18n` | ✅ 有 |
| L2 组件 + mock | 渲染 + 交互 | 快通道（CDP） | ✅ 有 |
| **L3 真 IPC** | **真后端、真数据** | **慢通道** | ⭐ **本文补的就是这格** |
| 打包 | 发布验证 | 发版时 | — |

**本文档描述的方案，把 L3 从「只能人肉」变成「agent 能自动跑」。**

---

## 2. 官方三条路，以及在 Windows 上的实际情况

Tauri 官方文档（`tauri.app/develop/tests/webdriver/`）给了三条路：

| 路径 | 需要什么 | 能干什么 | Windows 可用？ |
|---|---|---|---|
| **browser mode** | 只要 Chrome + Vite，**不要 binary/driver/plugin** | 纯 Chrome 跑前端，拦截 `invoke()` 可 mock、可断言参数 | ✅ 但**不测真 binary** |
| **embedded provider** | `tauri-plugin-wdio` + `tauri-plugin-wdio-webdriver`（两个 Rust plugin） | 跑真 binary，`browser.tauri.execute()` 调真 IPC | ⚠️ **依赖同一条断链**（见 §3） |
| **official provider** | `tauri-driver` + `msedgedriver.exe` + 真 binary | 同上 | ❌ **实测不通**（见 §3） |
| CrabNebula | 付费 API key | 跨平台含 macOS | 💰 要钱 |

**⚠️ browser mode 对 legion 几乎没有增量**：快通道（`npm run dev` + CDP）已经能做同样的事，
它只是换了个 runner（wdio 替掉 CDP）。**真正缺的是真 binary + 真 IPC，那是 L3。**

---

## 3. 为什么 wdio/tauri-driver 在 Windows 上是死路（源码级证据）

2026-10-18 实测：`tauri-driver` + `msedgedriver` + `@wdio/tauri-service` 全套装好后跑起来，
**挂起 60 秒后报**：

```
session not created: DevToolsActivePort file doesn't exist
```

链路本身是通的（`tauri-driver:4444` → `msedgedriver:4445` → `legion-webui`，
两侧 ESTABLISHED 都在），但 **WebView2 不开调试端口**。

### 断链的完整因果（每一环都有源码坐标）

```
① wdio → tauri-driver(2.1.0)
   crates/tauri-driver-2.1.0/src/webdriver.rs:50-51
   cmd.env("TAURI_AUTOMATION", "true");        // 注释写着 "1.x"
   cmd.env("TAURI_WEBVIEW_AUTOMATION", "true");

② Tauri(2.12.3) 确实读这个变量
   tauri-runtime-wry-2.12.1/src/lib.rs:4713
   let automation_enabled = std::env::var("TAURI_WEBVIEW_AUTOMATION").as_deref() == Ok("true");

③ 但它调的是 wry 的 set_allows_automation()

④ ⚠️ wry-0.57.0 里，Windows 上是【空实现】
   wry-0.57.0/src/web_context.rs:110
   #[cfg(not(gtk))]
   impl WebContextImpl {
     fn set_allows_automation(&mut self, _flag: bool) {}   // ← 什么都不做
   }

⑤ ⇒ Windows 上 automation 完全没生效 ⇒ WebView2 不开 remote debugging

⑥ ⇒ msedgedriver 等不到 DevToolsActivePort 文件 ⇒ session not created
```

**这是 Tauri/wry 在 Windows 上的实现缺口，不是配置错误。**
（Linux/GTK 有实现，所以官方示例在 Linux 能跑通，Windows 不能。）

### 顺带发现的上游 bug

`@wdio/tauri-service@1.5.0` 用正则 `/MSEdgeDriver ([\d.]+)/` 解析
`msedgedriver --version` 的输出，但实际输出是：

```
Microsoft Edge WebDriver 155.0.4283.60 (fb649136...)
                      ↑ 没有 "MSEdgeDriver" 字样
```

⇒ **永远解析不出** ⇒ 报 `Driver: unknown`。
即使手动装好匹配版本它也不认。
**绕过**：`edgeDriverVersion: '155.0.4283.60'` 强制指定，跳过探测。

### 两条手工排查也绕不过

| 尝试 | 结果 |
|---|---|
| `legion-webui.exe --remote-debugging-port=9222` | ❌ 端口不开（arg 被 app 忽略） |
| `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` | ❌ 无效 |

**为什么环境变量无效**：wry 用 `options.set_additional_browser_arguments()`
**覆盖**了环境变量（`wry-0.57.0/src/webview2/mod.rs:300-333`）。

---

## 4. ✅ 正确做法：直接开 CDP 端口

### 4.1 原理

Tauri 2.12.3 **有** `additionalBrowserArgs` 配置项（`tauri-utils/src/config.rs:2133`
的 `additional_browser_args`），它会被传给 wry 的 `with_additional_browser_args()`。
默认没人设置，所以 wry 用自带默认值（不含调试端口）；**设了就能开**。

### 4.2 配置（不污染 release）

⚠️ **不要写进主配置 `tauri.conf.json`** —— 那样 release 版也会开 9222。

正确做法：**环境变量** `LEGION_WEBVIEW_ARGS`。

```bash
LEGION_WEBVIEW_ARGS=--remote-debugging-port=9222
```

`main.rs` 的 `debug_webview_args()` 读它，在 `build_main_window` 里交给
`WebviewWindowBuilder::additional_browser_args`。

设了之后启动日志会打一行，**命中可观测**：

```
[legion] 🧪 webview 启动参数（来自 LEGION_WEBVIEW_ARGS）：--remote-debugging-port=9222 --disable-features=…
```

#### ⚠️ 它会自动补 `--disable-features`（不是可有可无）

 wry 默认传 `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`，
**而一旦你用了 `additional_browser_args`，这个默认值就没了**（tauri 文档原话）。

legion 的 PDF 预览走**自己的 pdfjs**（`public/pdfjs/`），所以「msPdfOOUI 被关掉」
是要**保持**的状态。漏了它不会报错 —— 症状是「PDF 预览行为变了」，
跟「加了个调试参数」在因果上隔了十万八千里。

⇒ 所以 `compose_browser_args()` 会把默认三项补回去（你自己写了 `--disable-features` 时则原样尊重）。
单测里有一条主断言专门钉这个。

#### ⚠️⚠️ 为什么不再用 `tauri.e2e.conf.json`（2026-11-21 更正）

本节原先写的是「单独一份 e2e 配置，构建时用 `--config` 覆盖」，配了
`src-tauri/tauri.e2e.conf.json`。**那个做法从 2026-10-31 起就是废的。**

窗口从 `tauri.conf.json` 挪到了代码（`main.rs` 的 `build_main_window`，
因为要挂 `on_navigation`，而 config 声明的窗口挂不上那个 hook）。
所以 conf 里再声明一个 `windows[0]` 会跟代码建的那个撞：

```
Failed to setup app: error encountered during setup hook: a webview with label `main` already exists
```

`tauri.e2e.conf.json` 已删掉 —— 留着就是一个「照做必崩」的陷阱。

**教训：`--config` 能覆盖的值，只有「代码不覆盖的那些」。**
一份看起像配置的东西，如果目标值已经在代码里被写死，它就是一张过期的说明书。

### 4.3 运行

**两条路，选一条：**

#### A. build 模式（慢通道正路，推荐）

```bash
# ⚠️ 必须用 tauri build，不能用 cargo build
#    cargo build 产出的 binary 会去连 devUrl，不嵌前端 ⇒ 白屏
npx tauri build --debug --no-bundle

# 运行（路径看 CARGO_TARGET_DIR；legion 上 2026-11-20 起是 G:\rust-target）
LEGION_WEBVIEW_ARGS=--remote-debugging-port=9222 /g/rust-target/debug/legion-webui.exe
```

build 模式下前端嵌在 binary 里，加载 `http://tauri.localhost`（白名单直接放行），
**不依赖 vite、不占 1420**。验 IPC / 验后端链路走这条。

#### B. dev 模式（前改动能热更新，但**换不了端口**）

```bash
LEGION_WEBVIEW_ARGS=--remote-debugging-port=9222 npx tauri dev --features byok
```

⚠️ **`navigates_within_legion` 的白名单硬编码 1420**（`main.rs`）。
所以：

- 1420 空着 ⇒ 能直接用
- 1420 被别的 worktree 占着 ⇒ **dev 模式走不通**（不是配置问题，是硬编码判据）

换 `devUrl` 到别的端口会得到：

```
[legion] 拦下导航：http://localhost:1525/
```

窗口白屏。

⚠️ 而且端口不能随手取 1421：**1421–1520 是 Windows 保留段**
（`netsh int ipv4 show excludedportrange protocol=tcp`），绑上去会 `EACCES`：

```
Error: listen EACCES: permission denied ::1:1421
```

⇒ **要让 dev 模式也能换端口，得改白名单判据（另开一个 PR）。本文件先把这个边界写清楚。**

### 4.4 验证

```bash
# 端口
netstat -ano | grep :9222
# → TCP 127.0.0.1:9222 LISTENING

# CDP 探活
curl -s http://127.0.0.1:9222/json/version
# → {"Browser": "Edg/155.0.4283.60", "Protocol-Version": "1.3", ...}
```

之后就可以用**任何 CDP 客户端**操作，包括 agent 自己的 `browser` 工具
（`cdpPort: 9222`）。

### 4.5 ⚠️ 平台边界：这套**只在 Windows 成立**（2026-10-18 macOS 实测）

> **结论：macOS 上这个配置是被静默忽略的**（字段合法、被接受、不报错，就是不开端口）。

**源码依据**（本地 cargo registry 实查）：

```
tauri-runtime-wry-2.12.1/src/lib.rs:4982    ← 整块包在 #[cfg(windows)] 里
    if let Some(additional_browser_args) = webview_attributes.additional_browser_args {
        webview_builder = webview_builder.with_additional_browser_args(...);

wry-0.57.0/src/lib.rs:1781
    #[cfg(windows)]
    pub trait WebViewBuilderExtWindows { ... }   ← macOS 上这个 trait 不存在

tauri-utils-2.10.1/src/config.rs:2124
    /// Defines additional browser arguments on Windows.
```

**macOS 实测（阳性/阴性对照都做了，排除假阴性）**：

| 检查项 | 结果 |
|---|---|
| 配置有没有真的编进二进制 | ✅ `strings target/debug/legion-webui \| grep -c "remote-debugging-port=9222"` → `1` |
| 应用起来了没有 | ✅ 进程在、`osascript` 读到窗口标题 `legion`、`local_server` 在 `127.0.0.1:63668` 监听 |
| 9222 通不通 | ❌ `curl 127.0.0.1:9222/json/version` → 连接被拒绝（exit 7） |

⇒ 三个前提都成立、端口就是不开 = **配置被平台静默丢弃**，不是"配置没生效"那种假阴性。

**为什么 macOS 原理上也不行**：WKWebView 用的是 WebKit 的 inspector 协议，
不是 Chromium 的 CDP —— 没有 `/json/version` 那一套。wry 在 macOS 只暴露
`open_devtools()`（内部 `_inspector`），也就是**Safari 的 Web Inspector**，靠人点。

**对 legion 的含义**：**macOS 的慢通道（L3）仍然是人肉验收**。别再在 Mac 上试这条路 ——
源码已经钉死，省下那 1~2 分钟的构建。

---

## 4.6 基线事实（2026-10-13 实测，不用再怀疑）

跑慢通道之前先知道这五件事**已经是通的**，别重复验证：

| 事实 | 怎么算验过 |
|---|---|
| 前端构建可用 | `npm run build` 通过 |
| Rust workspace 通过 | `cargo build --workspace` 通过 |
| 窗口能起 | `npm run tauri dev` 弹出真窗口，不白屏 |
| 真 IPC 通 | 窗口里 `invoke('greet',{name:'e2e'})` → 「来自 Rust：你好，e2e！」 |
| 快通道能跑 | `npm run dev` 起来后 `__IPC_MODE__="mock"` |

⚠️ **这五条只是基线，不证明你要验的那件事** —— 换到 Windows 上的 CDP 自动化见 §4.4，macOS 的死路见 §4.5。

---

## 5. 能力边界（诚实清单）

### ✅ 能做（实测过）

| 能力 | 做法 |
|---|---|
| 启动真 binary | 直接跑 exe / 由脚本拉起 |
| 读 DOM、断言渲染 | `document.title` / 元素存在性 / 文本内容 |
| **真实点击 / 输入** | CDP `Input.dispatchMouseEvent`（浏览器层面真实输入，比 JS `.click()` 可靠） |
| **调真 IPC** | `window.__TAURI_INTERNALS__.invoke(cmd, args)` —— ⚠️ **命令名和参数名都要自己转 snake_case**，Tauri 不转（见 §5.5） |
| 读前端 console | CDP `Log` 域 / `Runtime.consoleAPICalled` |
| 读网络请求 | CDP `Network` 域 |
| 截图 | `Page.captureScreenshot` |

### ❌ 不能做

| 不能 | 原因 | 替代 |
|---|---|---|
| 抓 Rust 侧 `println!` / `tracing` | CDP 只看得到前端 | **日志服务**（待做，见 §7） |
| mock IPC | 但我们要的本来就是真 IPC | 不是损失 |
| 原生托盘 / 原生菜单 / 文件对话框 | 在 OS 层，不在 webview 里 | **只能人肉** |
| 多实例并发（当前配置） | 端口写死 9222 | 参数化端口 |
| CI（纯 headless） | 需要真实桌面会话 | Windows runner 一般有 |

**一句话判据**：**CDP 给的是「前端视角」；OS 层的东西它看不到。**

### 5.5 ⚠️ 调 IPC 之前：三层名字，Tauri 一层都不转

> 出处：`053cb27`（2026-10-18 慢通道实测，煊踩出来的）。

| 层 | 前端习惯写 | Rust 要求 | 谁负责转 | 漏了会怎样 |
|---|---|---|---|---|
| 命令名 | `listTodoItems` | `list_todo_items` | `naming.ts` 的 `toSnake` | 命令不存在 |
| **参数名** | `{ listId, includeDone }` | `{ listId, includeDone }` | ⚠️ **没人转 —— Tauri 自己认 camelCase** | 参数被当成没传；`Option` 参数会**静默变 None + 返回 ok** |
| **DTO 字段** | `item.listId` | `listId` | Rust 侧 `#[serde(rename_all = "camelCase")]` | 前端读到 `undefined`，**界面一片空白**（不报错，最难查） |

#### ⚠️⚠️ 参数名那一行 2026-10-19 推翻了（`c84575b`）

上面那句「`toSnakeArgs`（只转顶层）」**是错的**，而且错了很久。

事实：`#[tauri::command]` 生成的 wrapper **带 `rename_all = "camelCase"`** ——
Rust `fn foo(group_id: ...)`，前端传 `{ groupId }` 才对。我们再手动转成 `group_id`，反而让它找不到。

**`toSnakeArgs` 已删**（删它就是最有力的保证：谁再 import 它，TS 编译期就报错）。

#### 为什么这个错藏了将近一年

项目里**几乎所有**参数都是**单词**（`id` / `name` / `view` / `query` / `input`），
单词的 camelCase 和 snake_case 长得一模一样 ⇒ **转不转都对**。

直到 `moveTodoList(id, groupId)` 出现 —— 第一个真正的双词参数。

#### 为什么它错得毫无声息（最坑）

Rust 侧是 `group_id: Option<String>`。Tauri 找不到 key ⇒ 当没传 ⇒ `None`。
而 `None` 在我们的语义里**是合法的**（「移到未分组」）：
**不报错、返回 `ok: true`、写进去的结果是错的。**

实测（用户拖到组里）：

```
commit moveList {listId, groupId: "t18dfd..."}   ← 前端传了
moveList returned {ok: true}                    ← 后端说成功
```

数据库里却是 `group_id = NULL`，而 `sort_order` 被改成乱序。

⇒ 判据：**`Option` 参数的「缺失」和「显式 None」必须能区分。** 分不开时，
要么参数改非 Option（缺失就报错），要么保证参数名绝对传对。

#### 那「只转顶层不递归」还要不要管

不要了 —— 压根不转，就没有递归问题。
但底层判据还成立：**翻译发生在边界**。现在边界只剩命令名一层。

⛔ **快通道永远发现不了这一层**：mock 是手写的 JS 对象，天然 camelCase，天然「对」。
能钉住它的只有**契约测试**：Rust 侧验序列化形状，前端侧验**参数名与 Rust 签名一致**
（`command-args.test.ts` 干的就是这个）。

---

## 6. 实测记录（2026-10-18 00:31）

> ⚠️ 这节是**当时的原始输出**，保留不改。那时 `CARGO_TARGET_DIR=F:\rust-target`；
> 2026-11-20 起改为 `G:\rust-target`（跟 CI 的 F 盘分开，一块物理盘一个职责，见 #740）。
> **照着下面的路径去 f 盘找文件会找不到。**
>
> ⚠️⚠️ **而且下面那条 `--config src-tauri/tauri.e2e.conf.json` 已经不能照抄了** ——
> 那个文件 2026-11-21 已删（理由见 §4.2）。正确命令看 **§4.3**。

构建：

```
npx tauri build --debug --no-bundle --config src-tauri/tauri.e2e.conf.json
→ Finished dev profile in 39.23s
→ Built application at: F:\rust-target\debug\legion-webui.exe
```

CDP 探活：

```
TCP 127.0.0.1:9222 LISTENING (PID 25928)
{"Browser": "Edg/155.0.4283.60", "Protocol-Version": "1.3"}
```

DOM 读取：

```json
{"title": "legion", "appChildren": 1, "bodyLen": 364, "hasTauri": "object"}
```

**真 IPC 调用**：

```js
window.__TAURI_INTERNALS__.invoke('greet', { name: 'e2e' })
// → "来自 Rust：你好，e2e！legion 骨架已就绪。"
```

✅ **agent 在真窗口里调通真 Rust 命令。**

> ⚠️ **但这个样本的证明力有限，别照抄结论**：`greet` 是**单字命令**，`name` 是**单字参数**
> —— 一枪正好从「Tauri 不转命令名」和「Tauri 不转参数名」两个坑**中间穿过去了**。
> 所以它只能证明**链路是通的**，不能证明**命名契约是平的**。
>
> 命名那层是 `053cb27`（2026-10-18 晚）才炸出来的，见 **§5.5**。
>
> **教训：`n=1` 的「实测通过」只能声明「存在一条通路」，不能外推成「这条路没有坑」。**
> 写结论时要么说明样本形状，要么把结论收窄到样本本身。

---

## 7. 未完成

| 项 | 状态 |
|---|---|
| **Rust 侧日志** | ❌ legion 现在完全没有日志（`grep tracing\|log:: crates/` 为空）。CDP 看不到 Rust 侧，这是最大盲区 |
| 前端日志封装 | ❌ 无 |
| E2E script 化（把 §4.3/4.4 固化成一条命令） | ❌ 待做 |
| 端口参数化（支持多实例） | ❌ 待做 |
| 回归测试接入（L3 自动化） | ❌ 待做 |

日志设计的方向（避开 ides 踩过的三个坑）：

```
{data_root}/logs/legion.jsonl     ← JSON Lines，agent 能 grep 能解析
{"ts":"...","src":"rust|webui","level":"info","msg":"...","fields":{...}}

避开：① Release 写死 Level::ERROR  ② non_blocking 缓冲强杀即丢  ③ 前后端两份日志对不上
```

---

## 8. ⚠️ 环境前提：Defender 误报

legion 的 exe 在 Windows 上会被 Defender 的**行为检测**判为窃密木马：

```
Name:     Behavior:Win32/LummaStealer.CER!MTB
ID:       2147935475
Type:     behavior:_process
Action:   remediation applied（TerminateProcess）
```

**症状**：进程**瞬间消失**（不是崩溃）—— 无 WER 报告、无 dump、无日志。

**已配的三层防护**（2026-10-18）：

```powershell
Add-MpPreference -ExclusionPath "C:\path\to\data_root"
Add-MpPreference -ExclusionProcess "ides.exe"
Add-MpPreference -ThreatIDDefaultAction_Ids 2147935475 -ThreatIDDefaultAction_Actions 3
```

| 层 | 对 CER 行为判定有效？ |
|---|---|
| `ExclusionPath` | ❌ 无效（排除不覆盖云端行为判定） |
| `ExclusionProcess` | ❌ 无效 |
| **`ThreatIDDefaultAction`** | ✅ **这层才管用**（Action=3 即 Allow） |

⚠️ **脆弱点**：Allow 绑的是 **ThreatID 数字**，签名更新换 ID 就失效，要重加。

**为什么会被误判**：legion 依赖的 `browser-locations-core` 会扫浏览器安装路径、
读用户数据目录 —— 这正是 LummaStealer 的核心行为特征。**不是投毒，是行为撞车。**
（同症状早在 #962 / 8-29 的 `DefenseEvasion.A!ml` 出现过。）

---

## 9. 参考

- Tauri 官方 WebDriver 文档：`tauri.app/develop/tests/webdriver/`
- wry `additional_browser_args` 默认值：`wry-0.57.0/src/webview2/mod.rs:300`
- Tauri config 字段：`tauri-utils-2.x/src/config.rs:2133`
- 相关 issue：日志服务（见仓库 issue）
