---
name: browser-and-doc-viewer
description: **legion 的浏览器能力 + 文档展示（viewer）完整开发指引**（2026-10-18 沉淀，全链路已人肉验过）。含：browser 模块怎么设计的（定位交给 browser-locations-core / `--app` / 独立 profile / 等 CDP）· local_server 是**平台能力**（安全四层 + token 取舍）· ⭐ **一份 viewer UI 两种宿主**（内置 IPC / 外部 HTTP）· PDF 为什么必须我们自己渲染（标注落盘）· **Edge 不渲染 markdown**（实测）· dev/prod 两条路（vite HMR / AssetResolver）· 8 个真踩过的坑。**触发场景：要动 browser 模块 / 改 legion_show / 加外部 viewer 能力 / 起本地 HTTP 服务 / 处理 PDF 或 markdown 渲染 / 遇到「白屏」「CDP 连不上」「打开的不是我的页面」时 load。**
---

# 浏览器能力 + 文档展示（viewer）开发指引

> **这是完整手册。** 里面每个「⚠️ 实测」都是真跑过的，不是推断。
> 设计理由（为什么这么选）→ `docs/arch/v4-viewer-http.html` · `docs/design.md` D15

---

## 0. 先看全景：这块一共三样东西

```text
legion-core/src/browser/         ← ① 通用能力：定位浏览器 / 开窗口 / 等 CDP
legion-core/src/local_server/    ← ② 平台能力：本地 HTTP 服务（给外部窗口供页面 + API）
legion-core/src/document/        ← ③ 文档语义：show() 决定谁来渲染 + 开副本 + 标注
        ↓ 前端
lib/ipc/http-adapter.ts          ← 契约的第三种实现（外部 viewer 用 fetch）
src/ViewerApp.svelte             ← 外部 viewer 的入口（只有文档，没有侧栏聊天）
```

**判据 —— 一件新东西该放哪：**

| 问自己 | 放哪 |
|---|---|
| 只是"把某个浏览器打开"？ | `browser/` |
| 需要**对外提供 HTTP 端点**？ | `local_server/`（⚠️ 不是 browser 的延伸） |
| 决定"这份文件怎么展示"？ | `document/`（⚠️ 不能在前端判断，见 §4.1） |

---

## 1. `browser/` —— 通用能力，至少三类场景要用

| 场景 | 用什么 |
|---|---|
| 把 HTML 报告展示给用户（无地址栏的干净窗口） | `--app` |
| 让 agent 驱动一个真浏览器（点/读/截图） | CDP |
| 打开 PDF / md 让我们自己的 viewer 渲染 | `--app` + 本地 URL |

⇒ 每个 tool 各写一遍 = 浏览器发现逻辑要维护 N 份，**而且每家都会漏一样东西**。

### 1.1 API 长什么样

```rust
browser::locate()                      // 找系统 Chromium（Edge 优先）
browser::locate_with(&["Chrome"])      // 自定义优先级
browser::open(OpenOptions::app(path).window_size(1100, 950))   // 打开
browser::to_file_url(target)           // 本地路径 → file://（纯函数）
opened.cdp_port                        // 已确认就绪
opened.page()                          // 主页面（过滤扩展 background_page）
opened.close()                         // 关掉（kill → wait → 删临时 profile）
```

### 1.2 ⚠️ 两个必须踩对的坑（都是「不报错、只是连不上」）

**① 必须给独立 `--user-data-dir`**

用户默认 profile 被自己的浏览器占用时，Chrome/Edge **会忽略** `--remote-debugging-port`
（新进程直接并入已有实例）⇒ 端口永远不通。用临时目录既解决，又保证不碰用户配置。

**② CDP 端口通了 ≠ 页面加载完**

实测：`/json/list` 里 url 先出现，title 晚几十~几百毫秒。
只等 url 会拿到"页面在但没标题"的状态 ⇒ 有 `wait_page_ready`（等 title，超时不算失败）。

### 1.3 ⚠️ 浏览器发现不要自己写

交给 `browser-locations-core`（环境变量 → well-known 安装路径 → PATH，多平台）。

**只挑 Chromium 系** —— Firefox / Safari 不走 CDP，给了路径也连不上（有测试守着）。

### 1.4 生命周期：**不跟 legion 对齐**（2026-10-17 煊定）

> 「浏览器进程没必要纠结跟 legion 生命周期对齐。**让用户自己关吧。**
>  僵尸了就不帮用户管了，他自己会关。」

| 情况 | 谁负责 |
|---|---|
| 用户还开着窗口 | 他自己关 |
| 进程死了变残留 | 他自己关 / 系统回收 |

⚠️ **但 spawn 之后必须 `wait`**（在 `registry::terminate` 里）——
那是**不产生**僵尸，不是"产生后清理"。成本一次系统调用，不该省。

⚠️ **别在父侧堆补丁**（试过，撤了）：
清理打不过 SIGKILL / 崩溃 / 断电，而且 `ctrlc` **默认只处理 SIGINT、不处理 SIGTERM**
（这就是 `kill -TERM` 测不出清理的根因）。试过"启动时扫临时目录清残留"——
结论是复杂度换不来收益，也撤了。

---

## 2. `local_server/` —— 平台能力（不是 browser 的延伸）

### 2.1 为什么需要

Tauri 打包后**不是** web server（`frontendDist` 嵌进二进制，走自定义协议）。
`file://` 有三个死穴（都实测过）：

| 问题 | 后果 |
|---|---|
| 构建产物用绝对路径 `/assets/…` | `file://` 下解析成文件系统根 ⇒ 404 |
| `file://` 的 origin 是 `null` | ES module / fetch 被拦 |
| 无法区分"哪一次打开" | 没法做 token |

### 2.2 判据：**同一个能力被两处需要 ⇒ 它是平台能力**

① viewer（当前）② **内置 MCP app 自己的 server/端口**（将来）

而内置 MCP app 用"我们自己的 server"比"打包独立 binary 侧载"多一道**反剽窃保险**：
代码在我们的二进制里，不是个能被人拷走的文件。

### 2.3 只有 4 个端点（刻意小）

| 路径 | 干什么 |
|---|---|
| `GET /doc?file=…` | viewer 页面 |
| `GET /api/docMeta?file=…` | 文件信息（`kind` 决定用哪个渲染器） |
| `GET /api/docBytes?file=…` | 文件字节 |
| `GET /api/annotations` / `POST /api/highlight` | PDF 标注 |

⚠️ **没有通用文件服务** —— `docBytes` 只读"被 show 的那个文件"，
不是"任意路径都能读"（否则 server 就成了文件系统的洞）。

### 2.4 安全四层（缺一层就漏）

```
① 绑 127.0.0.1          ← 挡局域网（不是"绑 0.0.0.0 再靠 token"）
② token                 ← 挡浏览器里的恶意网页盲扫端口
③ Host / Origin 校验     ← 挡 DNS rebinding（域名解析到 127.0.0.1）
④ Referrer-Policy: no-referrer  ← 挡 token 经 Referer 漏给第三方
```

**威胁模型（想清楚再写，否则会做成"看起来安全"的东西）：**

| 谁 | 能做什么 | 防得住吗 |
|---|---|---|
| 浏览器里的任意网页 | 盲扫 `127.0.0.1:PORT` | ✅ **token 防的就是它** |
| 本机其他进程 | 读二进制、读文件 | ❌ 它已经在机器上了，不用绕 server |
| 局域网机器 | — | ✅ 绑 127.0.0.1 就挡了 |

⚠️ **别把 token 当"强安全"**：它是挡住顺手扫端口的门槛，不是密码学边界。

### 2.5 token 为什么选 per-launch（**不是为了更安全**）

对目标攻击者（浏览器盲扫）**编译期常量和随机值等效**（都读不到二进制）。
选随机的理由是**零配置 + 可轮换**：

| | 编译期常量 | per-launch |
|---|---|---|
| 生成 | CI secret + `.env` | `rand` 一行 |
| 本地没配 | **常量空 = 没 token** | 自动有 |
| 泄露后 | 永远轮换不了 | 下次启动就变 |

⚠️ **前提**：若将来**开源 / 二进制可被随意下载**，常量就等于公开 ⇒ 必须换 per-launch。

### 2.6 dev / prod 两条路（`AssetSource`）

```rust
AssetSource::Vite { origin }     // dev：页面在 1420，我们只供 API（白嫖 HMR）
AssetSource::Embedded(getter)    // prod：读内嵌资源
```

⚠️ `getter` 是**闭包**不是 trait：**core 不许依赖 tauri**（铁律）。
宿主把 `app.asset_resolver().get()` 包成 `|路径| -> Option<(字节, MIME)>` 传进来
（`AssetResolver` 在 prod 读的是**嵌在可执行文件里**的 frontendDist 资源）。

**单例**：`init()` / `global()` / `url_for()` —— 每次 `legion_show` 都要 URL，
不能每次起 server（端口泄漏、线程堆积）。

---

## 3. viewer —— ⭐ **一份 UI，两种宿主**

### 3.1 分工（2026-10-18 煊定，已人肉验收）

| 类型 | 谁渲染 | 打开什么 |
|---|---|---|
| `.pdf` | **我们的 viewer**（pdf.js + 标注） | `http://127.0.0.1:P/doc?file=…&token=…` |
| `.md` | **我们的 viewer**（`marked`） | 同上 |
| `.html` / 其他 | **浏览器自己** | `file:///…` |
| 源码 / 配置（54 后缀，`.rs` `.ts` `.json`…） | 右栏 `CodeView.svelte`（行号 + hljs 着色，**不折行**） | 不进外部窗口 |

⭐ **代码视图（2026-11-28，#1166）**：只读**单份文件**。
「浏览一个仓库」是**定案不做**（= 自己造 IDE），跨文件差异将来走 show diff。
语言注册表 / 别名 / 高亮的**唯一一份**在 `webui/src/lib/code/hljs.ts`（md 代码块也用它），
换行 / 行数闸 / 是否着色的判据在 `webui/src/lib/code/code-view.ts`（纯函数，有单测）。
hljs 配色的第三个宿主是 `.code-view`（`bubble.css` 的 `:is(...)` 里）。

⚠️ **viewer 只活在外部窗口里**（2026-10-18 定）：`App.svelte` 里**不再挂** `<DocViewer />`，
入口只有 `main.ts` 分流出去的 `ViewerApp.svelte`。理由：文档不该占着 legion 的窗口，
看文档和用 legion 要能并排。`DocViewer.svelte` 组件本身留着（`ViewerApp` 用它）。

⚠️ 由此带来一条**必须做**的配套：文档域的反馈（"已在 Edge 里打开"/"保存失败"）
原先住在 viewer 顶部栏 —— viewer 一移走就没人显示了。现在由 `App.svelte` 的
`$effect` 订阅 `documentStore.status` → toast。**不接这一步 = 点「打开文档」毫无反应**。

### 3.2 ⚠️ PDF 为什么必须我们自己渲染

**标注**。实测：Edge 自带的 PDF 阅读器里画的标注**不自动保存**
（原文件 md5 不变，只在内存里）⇒ 交给 Edge 就等于放弃标注。

### 3.3 ⚠️ 实测：**Edge 不渲染 markdown**

```
edge --app file:///x.md   →  显示原始源码（# 标题、**粗体** 原样躺在等宽字体里）
```

浏览器只认它内置支持的类型，Markdown 不在其中。⇒ md 必须我们渲染。

### 3.4 适配层：契约不变，只换传输

```ts
export const ipc = isTauri
  ? createTauriAdapter()          // Tauri 窗口：invoke
  : isExternalViewer
    ? createHttpAdapter()         // 外部 viewer：fetch（URL 带 token 就是它）
    : createMockAdapter();        // npm run dev：假数据
```

`contract.ts` 是单一事实源 ⇒ 组件一行不用改。

⚠️ `http-adapter` **只实现文档展示需要的 4 条命令**，其余**明确抛错** ——
不假装成功（静默失败比报错难查得多）。

### 3.5 入口分流：在 `main.ts` 分，不在 `App.svelte` 里 `{#if}`

| URL | 挂哪个 |
|---|---|
| `/doc?file=…&token=…` | `ViewerApp`（**只有文档**） |
| 其他 | `App`（侧栏 + 聊天 + 工作台） |

⚠️ 在 `App` 里判断的话，那堆 store / `wireEvents` / `registerDemoServers`
会照跑一遍 —— 外部 viewer 里全是无用的初始化和副作用。

### 3.6 ⭐ 一个结构性保证：**副本在服务端开**

`serve_view` 里对 PDF **先开副本再给前端**。

理由：前端要是能选"读原件还是副本"，就一定有人（或被改的代码）去写原件。
放在服务端 ⇒ **viewer 拿到的路径永远是副本，原件结构上不可能被改**。

### 3.7 ⭐ 一条选区 = **一条**标注（多矩形，不是多条）

| | 语义 |
|---|---|
| 用户的**一次**标记动作 | **一条** `/Highlight` |
| 跨行选区 | 这一条标注挂 **N 组 `QuadPoints`**（每行一组） |
| `DocAnnotation` | `rects: [[x0,y0,x1,y1], …]`（**没有** `rect` 外接框字段） |

- **画图必须逐个 `rects` 画** —— 画外接框会把行间空隙一起涂上（视觉上像框住一片空白）
- 外接框要的话从 `rects` 推：Rust `bbox_of()` / TS `bboxOf()`（**能推导的别存**）
- 写入侧 `add_one_highlight(doc, pid, &rects, …)` 一次调用写一条；
  以前是「每个矩形写一条独立标注」⇒ 列表里出现 N 条一模一样的条目（**错的**）
- 读侧**优先 `QuadPoints`**、没有才退回 `Rect`；解析时**不依赖点的顺序**
  （取 min/max。有些生成器写顺时针，按"第 1 个点是上左"硬解会翻车）
- 列表 key 用 `DocAnnotation.id`（PDF 对象号 `"26-0"`）—— 用 `rect+content` 拼会在
  "同位置同内容"时撞 key

---

## 4. 十个真踩过的坑（出问题先查这里）

| 现象 | 根因 | 怎么修 |
|---|---|---|
| **PDF 白屏**（有页码、canvas 尺寸正常） | pdf.js 6 要求传 `canvas`，传 `canvasContext` 会**静默**渲染空白 | `page.render({ canvas, viewport })` |
| 中文 PDF 白屏（图形画得出、字画不出） | 缺 `cMapUrl` ⇒ 字体加载失败 | `getDocument({ cMapUrl, cMapPacked, standardFontDataUrl })` + `scripts/sync-pdfjs-assets.mjs` 同步资源 |
| WKWebView 里白屏，Chromium 正常 | pdf.js 用了 `Map.getOrInsertComputed`（ES2025），JavaScriptCore 没有 | 用 `pdfjs-dist/legacy/build/` |
| 取文字报 `undefined is not a function` | WKWebView 缺 `ReadableStream[Symbol.asyncIterator]` | `crates/legion-webui/src/lib/polyfills.ts` 自己补 |
| **标题是 B、内容是 A** | `info` 先变、`bytes` 后到 ⇒ effect 用旧字节建页面，之后不再重建 | 设 `info` **之前**先 `bytes = null` |
| **CDP 端口不通** | 没给独立 `--user-data-dir`（默认 profile 被占时端口被忽略） | 一律用临时 profile |
| **打开的不是我的页面** | 项目根有 `view.html`（MCP 试验台），vite 把 `/view` 解析到它 | 路由改成 **`/doc`** |
| **外部 viewer 卡在"加载中"** | 跳板页重定向时丢了 `api` 参数 ⇒ fetch 打到 vite 上 | URL 里带上 `api=http://127.0.0.1:<port>` |
| **「标记这段」报 `Failed to fetch`，但读标注一路正常** | `POST + application/json` 是**非简单请求**，浏览器先发 `OPTIONS` 预检；router 从没答过 ⇒ **真 POST 根本没发出去**（看起来像断网） | 加 `reply_preflight`（204 + Allow-Methods/Headers + `Vary: Origin`），复用同一份 origin 白名单 |
| **prod 里加标注一直 403（dev 不复现）** | Origin 白名单只放了 vite 的 origin；浏览器规定**非 GET/HEAD 即使同源也带 `Origin`** | 白名单先放 `http://127.0.0.1:{port}` / `http://localhost:{port}`，dev 再 push vite origin |
| **跨行选区在侧栏出现 N 条一模一样的条目** | 以前「每个矩形写一条独立 `/Highlight`」 | 一次选区 = 一条标注挂 N 组 QuadPoints（见 §3.7） |

### 4.1 一条纪律：**分流决策必须在 core**

❌ 曾经：前端先问 `showMode` 再分流。
后果：**agent 调 tool 那条路是断的**（agent 不经过前端，直接调 `document::show`，
拿 HTML 去解析 PDF 会报错）。

✅ 现在：`document::show()` 是唯一入口，自己决策；前端只按 `mode` 呈现。

**判据：两个入口（人点界面 / agent 调 tool）必须走同一个函数。**

---

## 5. 交付前的四验

```bash
# ① L1 四闸
cd crates/legion-webui
npm run typecheck && npm test && npx svelte-check
npm run check:tokens && npm run check:i18n

# Rust
cd ../.. && cargo test -p legion-core && cargo clippy -p legion-core --all-targets
```

⚠️ **CORS / 预检这类问题只有"真发 HTTP"才测得出**（纯函数测不到浏览器的规矩）。
`crates/legion-core/tests/local_server.rs` 真起 server 真发请求 —— 改 `router.rs` 必须跑它，
而且**改完要做反向验证**：把改动 stash 掉再跑，确认针对该 bug 的用例真的会挂
（不挂 = 测试是同义反复）。

```bash
# ② 手验工具（真数据上跑）
cargo run -q -p legion-core --example browser -- /tmp/report.html app
cargo run -q -p legion-core --example local_server -- /tmp/a.md --hold --vite
# 后者会打印带 token 的 URL；用浏览器打开看渲染
```

```bash
# ③ 生产构建（cmaps 必须进 dist）
cd crates/legion-webui && npm run build
ls dist/pdfjs/cmaps/ | wc -l      # 应该是 168
```

```bash
# ④ 慢通道（agent 验不了，必须人肉）
cd crates/legion-webui && npm run tauri dev
# 验：PDF 中文正常 / md 渲染 / html 弹无边框 Edge / 关 legion 后窗口留着
```

---

## 6. 检查表（复制到 todo）

```
□ 归属判断：这件事该进 browser / local_server / document？
□ 分流决策在 core（不是前端）
□ 人和 agent 走同一个入口函数
□ 新端点：Host 校验 + token + Origin + Referrer-Policy 都过一遍
□ 没有"通用文件服务"（只读被 show 的那个文件）
□ 裸 Clippy：0 warning
□ 四闸：typecheck / test / check:tokens / check:i18n / svelte-check
□ 手验：example 在真数据上跑过（含中文文件名/路径带空格）
□ ⭐ 慢通道人肉验（快通道发现不了 WKWebView 的缺失 API）
```

---

## NOTE

- **2026-10-18（第二轮）**：**「读通了不等于写通了」**。标注的读一路正常、写报
  `Failed to fetch` —— 因为 GET 是简单请求、`POST+JSON` 要预检。**一条通道通 ≠ 另一条通**，
  同一个端点的 GET 和 POST 也得分开验。
- **2026-10-18（第二轮）**：**移走一个组件，要顺带检查"它原来承担的信息出口"**。
  viewer 移出主界面后，"已在 Edge 里打开"没人显示了 ⇒ 按钮看起来坏了。
  组件走了，**它的职责要么跟着走、要么抬上去**。
- **2026-10-18（第二轮）**：**语义错会伪装成 UI 小毛病**。「跨行选区列表出现两条一样」
  看着像渲染问题，根因是写入侧「一个矩形一条标注」——**模型错了，界面只是照实显示**。
  判据：一个用户动作 ⇒ 一个实体。
- **2026-10-18**：本 skill 从今晚这一整段（`dd2e61e` → `7f466cd`）沉淀。
  教训排序：**「实测推翻了假设」出现了三次**（Edge 不渲染 md / `/view` 被占 /
  `ctrlc` 不管 SIGTERM）⇒ 别靠推断写设计，先跑一遍。
- **2026-10-18**：**快通道（Chromium）永远发现不了 WKWebView 缺的 API**。
  白屏类 bug 只有慢通道能暴露；而且前端异常**不进 `tauri dev` 的 stdout**
  ⇒ 临时把错误显示在界面上，靠截图读（这招救过一次）。
- **2026-10-18**：**像素断言必须截图复核**。我只采样左上 200×200 就说"没画出来"，
  实际是采样区域恰好没文字 —— 误判。
- **2026-10-18**：**慢通道验证必须干净重启**。HMR 后状态残留会骗人
  （看到的是上一份文档，以为新代码生效了）。
- **2026-10-18**：`let _ = ctrlc::set_handler()` 静默吞错 —— 我反对静默失败，自己却犯了。
  **关键路径的 `let _ =` 要问一句：失败了会怎样？**
