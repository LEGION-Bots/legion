# browser-use 第三阶段规格草案：从「能看」到「能操作」（draft → 待阿呆评审）

- 状态：**草稿 v0.5 / 仍未授权动骨架**。煊 12-11 已拍阶段顺序、视口口径、**A2 落点**；阿呆 review 327 已出并逐条落实；A2 地基（两条连接并存）已亲验。
- 日期：2026-12-11
- 撰写：yan　待评审：@adai（阿呆）　拍板：煊
- 上游依据：OpenMausBot 源码读码、legion 主仓读码、computer-use 读码、**CDP 尺寸亲验（2026-12-11 上午，无头 + 有头两层）**、`docs/research/tech/2026-12-09-browser-cast-phase2-spec.md`、PR #1436 review 322
- 基线：origin/main `ebef297b`（本地 main 落后 4 个提交，本 spec 从 origin/main 起分支）

> [!NOTE]
> 强度三档：**亲验**（本轮真跑 / 真读码）、**口径**（煊或阿呆已拍）、**推断**（未验，别当结论）。
> 本文只写「能看」之后要做的事。已通部分（Phase2 投屏）不复述，见上一份 spec。

---

## 0. 一句话与边界

在右栏 browser app 上，把投屏从**只读画面**推进到**可导航、可点击、可输入**，并让画面按要求填满右栏。**不做**控制权接管、仲裁、会话状态机。

### 0.1 明确不做（煊 2026-12-11 拍板，本文最重要的边界）

不做 OMB 那套：控制门 BrowserRuntime（take/drain/gate）、人机状态机（首次按下 take / idle handback / held / stale）、输入确认回执 + uncertain + dialog 检测 + restart、双 viewer 仲裁、「Bot 在控制 / 你在控制」提示。

**理由（场景本质，不是阶段妥协）**：agent 不是一直在用浏览器，用完 / 开发完就停；用户操作是低频、错峰（agent 已停才点）；browser app 本质是「agent 展示开发中网页的窗口」，允许用户操作是顺带能力，不存在「抢同一个实例」的并发冲突。OMB 那套是为 bot 持续跑、人随时插入而设计的，在 legion 是过度设计。

> 保留一条通用纪律（不是 OMB 语义）：底层 CDP 调用失败要**报错 / 记日志**，不静默吞。

### 0.2 不动的东西

- 浏览器引擎不换：地基锁死在现有 `CastSession` + `legion_browser_ex`，不引入 agent-browser（煊 12-11 拍板）。
- 三条硬语义不变（煊 12-08）：投屏 app 只是呈现口、不拥有实例；关 app 不关 agent 浏览器、切聊天不破坏宿主会话；实例与 profile per-agent。
- devtool 不进窗口，交「外部浏览器打开」（煊 12-09 定）。

> [!IMPORTANT]
> **第四条硬语义（阿呆 review 327 要求写进地基，不只当背景）：错峰假设。**
> 整套「不做仲裁」建立在「**用户操作时 agent 已停**」上。但 `setWindowBounds` 改的是 agent 那个实例的真窗口，输入回传也往**同一实例**注入。若错峰破了（agent 正按坐标操作、用户同时拖窗口 / 点击），两边会互相踩，且**没有任何机制会拦住**。
> 当前判断：这个风险不靠机制解决，靠场景保证（agent 用完就停、用户低频错峰）——这正是 §0.1 砍 OMB 仲裁的前提。一旦将来需要「agent 跑着、人也同时操作」，本规格整套失效，必须重新引入仲裁，不得在现有地基上打补丁。

---

## 1. 用户操作的三个真实场景

输入通道为这三件事服务，不是为「抢浏览器」服务：

1. **agent 用完 / 开发完** —— 页面留在窗口里，用户看结果、点一点。
2. **扫码登录 / 登录受阻** —— agent 停下等，用户操作一下。
3. **dogfood** —— 用户直接在窗口里滚动、拖拽、点击，测试 agent 做的页面，**省掉外部打开浏览器**这一步。低频，但正是这一步让窗口值得可交互。

---

## 2. 视口地基：窗口跟随右栏（亲验）

### 2.1 问题

现状：帧比例由浏览器真实视口定，右栏容器比例随窗口/布局变，`CastApp.svelte` 用 `object-fit: contain` → 比例不一致就留深色边。`cast_tool.rs:24` 的 `PANEL = Size::new(1000, 700)` 是写死常量，**没有任何 Tauri command 把真实面板宽报给后端**（前端 `ResizeObserver` 只在 `DockPane.svelte:171` 等处各自量各自的，不上报）。

computer-use 侧 `window_for_panel` 只是 launch-time 的一次性 aim（`cast.rs:200-206` 纯算术 → `launch.rs:453` 拼 `--window-size`），全仓无 `Browser.setWindowBounds`，所以 attach-time 接手时用不上——浏览器早被 agent 开好了。

### 2.2 亲验结果（2026-12-11，Chrome 158.0.8127.108）

`Browser.getWindowForTarget` 取 windowId → `Browser.setWindowBounds` 改窗口 → 同时 `Page.startScreencast` 读每帧 `metadata` 核对帧尺寸。

| 请求窗口 | 无头 viewport = 帧 | 有头 viewport = 帧 |
|---|---|---|
| 起始 | 759×483 | 586×507 |
| 900×700 | **878×602** | **886×607** |
| 640×480 | **618×382** | **626×387** |
| 300×300 | 夹到 512×202 | 夹到 501×207 |

三条硬结论：

1. **`setWindowBounds` 无头 / 有头都生效，投屏帧严格跟随窗口。** 不需要 `Emulation.setDeviceMetricsOverride`，页面按真实宽度重排 —— 与阿呆 #1436「不开 emulation 凑尺寸」的口径**不冲突**。
2. **窗口 ≠ 视口，偏移随有头 / 无头变**：无头 22×98（正好等于 `cast::BROWSER_CHROME` 常量），有头实测 15×94.67（高有小数）。**该常量只对无头成立**，必须启动 / 改尺寸后量一次 `innerWidth/innerHeight` 校正，不能硬编。
3. **最小宽度硬夹**：无头视口窄不过 512、有头窄不过 501，窗口再小设不进去。

### 2.3 口径（煊 12-11 拍板）：保底宽 + 缩小

- 面板宽 ≥ 最小宽：窗口跟面板走，帧 1:1 贴合，无黑边、无缩放。
- 面板宽 < 最小宽：窗口宽保底在最小宽，**整体等比缩小**显示，保住桌面布局（视口宽仍在桌面断点之上），接受字变小。
- 右栏最小宽度目前偏小，煊后续与阿呆调大；本规格只负责兜底不坏。

### 2.4 实现公式（调和一个「铺满」和一个「保底」）

> [!IMPORTANT]
> **v0.4 修正（阿呆 review 327 打穿，已重算验证）**：v0.3 的公式是错的，本节已重写。
> 旧公式 `h = panelH·(w/panelW)` 让**窗口**比例贴面板，但帧 = 窗口 − 固定 chrome，**固定像素减量不是等比例缩放**，「窗口比例 == 面板比例」推不出「帧比例 == 面板比例」。
> 用 v0.3 自己的亲验数据反例：面板 900×700、有头 cW/cH = 15/94.67 ⇒ 旧公式给窗口 900×700 ⇒ 帧 885×605.33（比例 1.4620）vs 面板 1.2857 ⇒ `contain` 后上下各留 **42.21 px 黑边**——正好是它声称要消灭的东西。

目标不是「窗口比例 == 面板比例」，而是**「视口比例 == 面板比例」**（因为帧 = 视口）。反解视口，再补 chrome：

```
k_low  = max(1, MIN_W / panelW)                          // 视口相对面板的缩放系数；k ≥ 1 才保底
k_high = min((screenH − cH) / panelH, (screenW − cW) / panelW)   // 窗口必须落进屏幕
视口 = (panelW · k, panelH · k)   // 比例恒等于面板比例 ⇒ contain 严格铺满，无黑边
w  = panelW · k + cW              // 窗口 = 视口 + 实测 chrome
h  = panelH · k + cH
```

`cW`/`cH` 是**实测** chrome 偏移（§2.2：无头 22×98、有头 15×94.67），**不是**硬编 `BROWSER_CHROME`。

验算（有头，cW=15, cH=94.67）：

| 面板 | k | 窗口 | 视口 = 帧 | 帧比例 | 面板比例 |
|---|---|---|---|---|---|
| 900×700 | 1.000 | 915×794.67 | 900×700 | 1.2857 | 1.2857 ✔ |
| 1200×800 | 1.000 | 1215×894.67 | 1200×800 | 1.5000 | 1.5000 ✔ |
| 500×400 | 1.002 | 516×495.47 | 501×400.8 | 1.2500 | 1.2500 ✔ |
| 200×800 | 2.505 | 516×2098.7 | 501×2004 | 0.2500 | 0.2500 ✔（**超屏**，见 §2.5） |

**v0.3 的两个错层（一并修正）**：
1. `MIN_W` 在 §2.2 是**视口宽**下限（无头 512 / 有头 501），v0.3 却拿它夹**窗口宽** `w`。现在夹的是视口宽 `panelW·k`。
2. v0.3 只算了窗口、没算 chrome 那层，与它自己在 §2.2 第 2 条「必须量 innerWidth 校正」自相矛盾。新公式把 chrome 显式放进去。

窗口比例恒等于面板比例 ⇒ 前端 `object-fit: contain` 自然严格铺满，不需换 `cover`、不需前端分支。

> [!IMPORTANT]
> **v0.6 修正（E 阶段实测打出来的，2026-12-11，有头 2560×1440 @1.5 / avail 1392）**：只有下限 `k ≥ 1` 不够 —— **窗口超屏会被窗口管理器夹，夹完比例就坏**。
> 实测：设 `516×2099`（面板 200×800 那条）⇒ 实际 **516×1464**、视口 **502×1369** ⇒ 比例 **0.3667** vs 面板 **0.25** ⇒ 黑边回来。
> 所以 `k` 必须有**上界**。三种分支（已落进 `plan_fit`，有单测）：
>
> | 情况 | k | 判据 | 结果 |
> |---|---|---|---|
> | `k_low ≤ k_high` | `k_low` | 面板在屏幕装得下 | 1:1 或保底放大，比例严格相等 |
> | `k_low > k_high` 且 `k_high ≥ 1` | `k_low` | **保底宽优先** | 判 `ScreenClamped`，窗口会被夹、留黑边（煊已接受） |
> | `k_low > k_high` 且 `k_high < 1` | `k_high` | 面板本身比屏幕还大 | 缩到屏幕内（k<1），比例仍严格相等 |
>
> 无解线：面板宽高比窄于 `MIN_W / (screenH − cH)`（本机 512/1298 ≈ **0.394**）时前两条冲突。现网面板 577×922 = 0.626 > 0.394 ⇒ 有解。

### 2.5 未验风险（必须进 E 阶段判据，测过才算结论）

- ~~**窄而高的面板会让窗口高超出屏幕**~~ → **已实测（2026-12-11，有头 2560×1440 @1.5，avail 1392）**：设 `516×2099` ⇒ 实际 **516×1464**、视口 **502×1369**、比例 **0.3667** vs 面板 **0.25** ⇒ **夹了，比例坏了，黑边回来**。且设回 `599×1020` 能恢复（不是不可逆）。⇒ 结论：k 必须加上界，见 §2.4 v0.6。
- 高频 `setWindowBounds`（用户拖动 resize）的节流行为没测。
- 有头下改窗口会不会抢用户窗口焦点、与 `--window-position` 的关系没测。
- `devicePixelRatio ≠ 1` 的显示器上窗口像素 vs CSS 像素关系没测（本机 DPR = 1）——**C 阶段坐标命中会因此假绿**，见 §2.7 C。
- ~~两条 CDP 连接并存没测~~ → **已亲验通过，见 §2.8**。

### 2.6 代价（阿呆 review 327 已签字）

`Browser.setWindowBounds` 是**给投屏加了一条改浏览器的权力**，越过了「投屏只读 attach」的原始边界。它不碰 DOM、不碰 emulation，但确实是新权力。煊 12-11 已认可（要铺满就得有这条）。

**阿呆 review 327 已签字：与 #1436 不冲突。** 他的原话：「我反对的是 `Emulation.setDeviceMetricsOverride`：它造假视口……改了 agent 摸到的 DOM……`Browser.setWindowBounds` 改的是真窗口、页面按真实宽度重排，agent 和用户看的仍是同一个真实页面——不造假，不冲突。反过来说：正因不开 emulation，要让帧贴合右栏就只剩改真窗口这一条路，**setWindowBounds 是遵守口径的唯一手段，不是绕过**。」

### 2.7 施工接缝 A / B / C（阿呆 review 327 提出，本轮已查证并选定落点）

#### A. `setWindowBounds` 落在哪个 crate——现成东西没有可调用入口

**已查证（本轮亲验读码）**：

| 查项 | 结果 |
|---|---|
| legion 全仓 `Browser.setWindowBounds` / `getWindowForTarget` | **0 命中** |
| computer-use pin `8103886f` 内同项 | **0 命中**，只有 `Browser.close`（`supervise.rs:695`） |
| legion-ides 怎么拿到的投屏 | `cast_tool.rs:19` 直接 `use computer_use::browser::cast::{CastSession, ...}`；`cast_start` 调 `CastSession::start(&opts, None, config)` |
| `CastSession` 公开 API | 只有 `start` / `css` / `next` / `close`——**不暴露底层 `Browser`/`Page`** |
| `CastSession` 内部持有 | `slot: Arc<FrameSlot>` + `stop` + `css` + `handle`；CDP 连接活在 `run_session` 那个线程里，**外面拿不到** |
| 底层库 | `chromiumoxide` 0.9.1（computer-use 的 `cdp` feature） |

⚠️ 这坐实了阿呆那句「亲验的尺子 ≠ 编译的尺子」：§2.2 的实测是我直接对 Chrome 发裸 CDP（node + websocket），与 legion 编进去的代码无任何关系。现有地基上**没有任何可调用入口**能把 `setWindowBounds` 发出去。

**两条路（E 阶段开工前必须先定，否则 §2.6 的「知情」停在纸面）**：

| | 做法 | 代价 |
|---|---|---|
| **A1 跨仓加入口** | 给 computer-use 的 `CastSession` 加命令通道（往 `run_session` 那个线程发 `setWindowBounds` / `Input.dispatch*`） | 跨仓改 + bump pin；动的是共用仓 |
| **A2 ides 自开控制面** | legion-ides 自己开**第二条** CDP 连接（直连 `http://127.0.0.1:{port}`），控制类命令全走它 | 不碰 computer-use；多一条连接（**未验**，见 §2.5） |

**我倾向 A2**。理由：控制面与数据面天然分离（阿呆 B-1 的直接解）；不动共用仓与 pin；关 viewer 时一条连接一关到底（B-2 的直接解）；且坐标映射的纯算术已经现成可复用（下条）。

> [!IMPORTANT]
> **煊 2026-12-11 已拍 A2**（ides 自开控制面）。它所依赖的「两条 CDP 连接并存」已实测验证，见 §2.8。

**顺带一个好消息**：坐标映射**不用自己造**——computer-use 已有现成实现：
`Placement` / `placement()` / `letterbox()` / **`client_to_page()`** / **`page_to_client()`**（`cast.rs:217–320`），以及 `Frame::placement_in(panel)`（`cast.rs:375`）。C 阶段直接复用这几条纯函数，只补 DPR 那一层。

#### B. 输入回传的 CDP 连接与退场（viewer ↔ session 1:1 的新断点）

选 A2 后，两条连接的分工与寿命必须写死：

1. **帧泵**：仍走 `CastSession`（它自己的线程 + websocket），只读 screencast 帧，不接收任何控制命令。
2. **控制面**：legion-ides 自持的第二条 websocket，承载 `setWindowBounds` 与全部 `Input.dispatch*`。一次 `cast_start` 建一条，与 viewer 同寿。
3. **退场判据（比帧泄漏更危险的那条）**：`cast_close` 必须**同时**断掉控制面连接，否则 viewer 关了还能往 agent 浏览器注入点击/按键。F 阶收口把「输入通道随 viewer 关而注销」列进判据，且判据要能变红（关掉注销那步、再发一次输入，必须失败）。
4. 不静默：控制面断掉后的任何输入 command 一律回错误，**不返回成功**。

#### C. 坐标映射的 DPR 层（已并入 C 阶判据）

img 上显示的是 **JPEG 像素**（帧尺寸），`Input.dispatchMouseEvent` 吃的是 **CSS 像素**（视口尺寸）。中间隔着 **缩放比 × devicePixelRatio**。本机 DPR=1 会让它退化成 1:1 假绿 → 已写进 §5 C 判据第 5 条：**要么 DPR≠1 实测通过，要么在交付说明里明写「仅支持 DPR=1」**，不冒充通用。

### 2.8 两条 CDP 连接并存——**已亲验通过**（2026-12-11，无头 Chrome 158）

A2 的全部地基就是这一条：帧泵一条连接、控制面另一条，同时活着。上一版我只能写「未验」，本轮实测了。

**做法**：起一个独立无头 Chrome（独立 profile + 独立端口），同时建两条 websocket——

| | 连接 | 干啥 |
|---|---|---|
| A | 页面级 `page.webSocketDebuggerUrl` | `Page.startScreencast` + `screencastFrameAck`（模拟 CastSession） |
| B | 浏览器级 `/json/version` 的 `webSocketDebuggerUrl` | `Target.attachToTarget(flatten)` → `Browser.setWindowBounds` + `Input.dispatch*` |

**结果**：

| 判据 | 实测 | 结论 |
|---|---|---|
| A 帧泵独立工作 | 页面持续重绘时 600ms 收 **59 帧** | ✅ |
| B 控制命令有回执 | `setWindowBounds` / `Input.dispatch*` 全 `error=null` | ✅ |
| **输入不堵帧泵** | 30 个输入爆发期间，A 仍收 **17 帧** | ✅ 真并行 |
| **输入延迟** | 30 次：min **2ms** / p50 **6ms** / max **18ms**（帧泵满负荷推流下） | ✅ |
| 输入真进页面 | 页面 listener 计数 `mm=30 / md=3 / click=12`，坐标精确到 `(300,200)` | ✅ |
| 坐标是否 1:1 | 发 `x=300,y=200` → 页面收到 `clientX=300, clientY=200` | ✅ 无 letterbox 时确实退化为 1:1 |
| B 改窗口 → A 帧跟着变 | 900×700 → 帧 **878×602**；1000×760 → 帧 **978×662** | ✅ 见下 |
| B 关闭后 A 还活 | `A responsive after B closed = yes` | ✅ |
| A 关闭后 B 还活 | `B alive after A closed = yes` | ✅ 两条寿命独立 |

**顺带第三次独立确认了 chrome 偏移不变**：900−878=**22**、700−602=**98**；1000−978=**22**、760−662=**98**。无头偏移 22×98 三次实测一致，`BROWSER_CHROME` 常量对无头成立（有头仍是 15×94.67，必须实测）。

> [!WARNING]
> **踩到的坑（实现时别重复）**：`Target.attachToTarget` 开了 `flatten: true` 之后，**`sessionId` 必须放消息顶层，不能放 `params` 里**。放错了报的不是「sessionId 位置不对」，而是：
> ```
> {"code":-32601,"message":"'Input.dispatchMouseEvent' wasn't found"}
> ```
> 看着像「Input domain 不存在」，实际是路由不到——差点误判成「CDP 不支持合成输入」。这类报错必须在实现里带原话抛出去，不能包成一句「输入失败」。

**本轮未验（仍为局限）**：只测了无头；有头下两条连接并存未测（有头多一层窗口管理，风险不高但不等于验过）；DPR≠1 未测；高频 resize 未测。

### 2.9 E 阶段实现时打出来的另外两条实测（2026-12-11）

| 坑 | 实测现象 | 后果 / 修法 |
|---|---|---|
| **无头 Chrome 的 `screen.availWidth/Height` 是虚拟 800×600** | 无头下页面自报 avail 800×600，真屏是 2560×1392 | 用它算 `k_high` 会把所有面板都判成超屏 ⇒ **屏幕尺寸不能从页面读**，必须由前端（webview 的真 `window.screen`）传进来 |
| **`chromiumoxide` 的 `Browser::pages()` 在新连接上返回空** | fit 直接报「没有页面」，而同刻另一条通道能读到 758×482 | 照 computer-use `resolve_page`：`fetch_targets` 过滤 `type=page` → 重试 `get_page`（5s）→ 等 `mainframe()` |

顺带确认：**有头 chrome 偏移 15×94**（窗口 600×1020 → 视口 585×926，DPR 1.5 下窗口单位仍是 CSS px/DIP），无头 **22×98** —— 两者都只能实测，常量只对无头成立。


---

## 3. 从 OMB 学什么、不学什么

| OMB 有的 | 我们 | 理由 |
|---|---|---|
| 输入注入（坐标点击 / 右键 / 键盘 → CDP Input） | ✅ 学 | 让用户像普通浏览器一样操作窗口，真需求 |
| 页面尺寸跟随 / 坐标映射 | ✅ 学 | 点击要准确命中，是输入的地基 |
| 控制门 BrowserRuntime（take/drain/gate） | ❌ 不学 | 无并发冲突，错峰 |
| 人机状态机（take / handback / held / stale） | ❌ 不学 | 同上 |
| 输入确认回执 + uncertain + dialog + restart | ❌ 不学 | 用户手动点、自己看页面反应 |
| 双 viewer 仲裁 / 「谁在控制」提示 | ❌ 不学 | 没有「抢」这个动作 |

---

## 4. legion 现状对位

| 能力 | 现状 | 缺口 |
|---|---|---|
| 读通道（CDP screencast → MJPEG → img） | ✅ Phase2 亲验，有头 / 无头 | 无 |
| agent 侧输入（`legion_browser_ex` click/type） | ✅ 真 isTrusted，走 ref/selector | 仅 ref/selector，无坐标点击 |
| 改浏览器窗口尺寸 | ❌ 全仓无 `Browser.setWindowBounds` | 新增；2.2 已实证可行 |
| 面板宽度 → 后端 | ❌ 无上报通道；`cast_tool.rs:24` 写死 1000×700 | 新增一条尺寸回报通道 |
| 控制通道（前进 / 后退 / 刷新 / 地址栏 / 外部打开） | ❌ | 全新，中等活 |
| 用户侧输入回传（简化版） | ❌ | 全新，但已大幅简化 |
| 坐标映射（呈现尺寸 ↔ page CSS） | ✅ **现成可复用**：`Placement` / `letterbox` / `client_to_page` / `page_to_client`（computer-use `cast.rs:217–320`） | 只补 DPR 那一层 |
| 会话绑定（per-agent 复用、切 agent 不破坏） | ✅ Phase2 硬语义 | 保留，回归验证 |

**诚实差异**：OMB 的输入确认靠 agent-browser daemon 的 relay 同步等回执。我们不等回执——用户点击成败由页面反应体现，系统只在底层调用真失败时报错。这是刻意选择，不是遗漏。

---

## 5. 阶段计划（煊 12-11 已认顺序）

> 每阶段：**先造会红的判据 → 实现 → 临时关掉看判据真红 → 恢复**。

### A. 规格钉死（本文即产出，不动码）
- 钉三个口径：坐标映射（page CSS ↔ 右栏呈现尺寸 ↔ device px）、控制通道命令集、视口口径（§2）。
- **成本**：0.5 人日。

### B. 控制通道（导航类，最轻）
- **目标**：右栏 toolbar 的 goBack / goForward / reload / navigate / openExternal 打通。
- **落点**：Tauri command → legion-ides → CDP Page domain。薄壳，只传命令不传帧。
- **判据**：真浏览器上点导航，URL 与页面真变化；断连时命令明确报错，不静默成功。
- **成本**：1–2 人日。

### E. 视口地基 + 坐标映射（C 的前置）

> [!NOTE]
> **✅ 已实现（PR #1462，2026-12-11）**。落点：`legion-ides/src/cast_viewport.rs`
> （`plan_fit` 纯函数 + `fit_window` CDP）、壳 command `cast_fit(agent, panelW, panelH,
> screenW, screenH)`、前端 `CastApp` 的 ResizeObserver + 300ms debounce。
> **真机验过**（无头）：fit 前 758×482（1.5726）→ fit 后 **577×922**（0.6258，严格等于面板）；
> 两条通道读数一致；窄面板 512×410 保底宽；浏览器死了报真 CDP 错误；
> **破坏验证**：注释掉 `setWindowBounds` 后两条主判据变红。
> **没验**：有头下的自动化用例（只跑了手动探针）、高频 resize（现按「停手 300ms 后对齐」做，
> **不做跟手**，拖动中会短暂错位）、端到端（要在真壳里拖右栏）。
- **前置（先于一切）**：定 §2.7 A 落点（A1 跨仓 / A2 自开控制面）——没入口，下面全是纸面。
- **首件事实测**：窄高面板超屏（§2.5 第一条）。新公式下窗口高 516×2098.7 那类，窗口管理器夹不夹、夹完帧是什么比例——**测完才写结论**。
- **目标一**：面板尺寸 → 后端 → §2.4 公式（已修为视口比例目标）→ `setWindowBounds`；帧比例锁定等于面板比例。
- **目标二**：校正窗口 / 视口偏移（§2.2 第 2 条，量一次 `innerWidth`，不硬编 `BROWSER_CHROME`）。
- **落点**：前端 `ResizeObserver`（dock 侧，节流）→ Tauri command → legion-ides → CDP `Browser.setWindowBounds`。帧字节不参与。
- **判据**：
  - 拖右栏宽高，帧跟着变；停止拖动后帧比例 === 面板比例。
  - 面板拖到最小宽以下：窗口停在最小宽，画面整体缩小仍铺满（不出现黑边）。
  - 有头 + 无头两层都测。
  - §2.5 四条边界至少把「窄高面板」测掉并写结果。
  - 临时把 `setWindowBounds` 那步关掉，判据必须变红（否则假绿）。
- **成本**：1.5–2.5 人日。

### C. 输入回传（简化版）
- **目标**：窗口上的鼠标（左 / 右 / 中、move / down / up、滚轮）与键盘 → 坐标映射 → CDP `Input.dispatchMouseEvent` / `dispatchKeyEvent` / `insertText`。**无仲裁、无 takeover、无确认状态机**。
- **落点**：img 事件 → Tauri command → legion-ides → computer-use / CDP Input。独立控制面，不复用 MJPEG 帧通道。
- **判据**：(1) 真点按钮，`isTrusted=true`、页面状态变；(2) 右键菜单 / 滚轮 / 键盘真生效；(3) 面板被拖窄（有缩放）后坐标仍命中正确元素；(4) 底层 CDP 调用失败时报错而非静默；(5) **DPR ≠ 1 实测**——本机 DPR=1 会把缩放×DPR 退化成 1:1 假绿（阿呆 C 条）；做不到就在交付说明里明写「仅支持 DPR=1」。
- **依赖**：E。**成本**：2–3 人日。

### F. 会话绑定 + 定位收口
- **目标**：复用已有 per-agent 会话语义做回归；明确 browser app 定位（开发中网页的展示窗口 + 用户可操作），不做「控制状态」提示。
- **附带**：agent 创建 / 复用浏览器实例时自动打开右栏 browser app 并投屏（煊 12-09 第 3 条诉求，尚未接）。
- **判据**：切聊天 / 切 agent 后 profile 不变、登录态在；窗口呈现与 agent 看到的一致。**输入通道随 viewer 关而注销**（§2.7 B-3）：`cast_close` 后再发一次输入 command，必须报错——关掉「注销」那步看它变绿，则假绿。
- **成本**：0.5–1 人日。

**合计粗估**：约 **6.5–10 人日**（不含 A 之外的重做成本）。

---

## 6. 判据总则

- **真机才算**：坐标点击、右键 / 键盘、导航、缩放命中、窗口跟随，都要真浏览器跑；离线单测只证明结构。
- **会红才验**：关键判据临时关掉实现看它真红；关不掉 red 的判据是同义反复。
- **不静默失败**：底层调用失败报错 / 记日志。
- **本机绿 ≠ 打包绿**：过完同口径闸门 + 打包真机。
- **控制面 / 数据面分离**：帧字节不进 IPC；输入命令也不进帧通道。
- **未验项不许升格为结论**：§2.5 列的边界风险，测过才能写进验收。

---

## 7. 口径状态

### 已定（煊 2026-12-11 拍板）
1. **不引入 agent-browser**，按简化版走；地基锁死在 `CastSession` + `legion_browser_ex`。
2. **不做控制权接管 / 仲裁 / 会话状态机**（§0.1）。
3. **视口：保底宽 + 缩小**（§2.3），窗口跟随右栏。
4. **阶段顺序** B → E → C → F。
5. **§2.7 A 落点 = A2**（legion-ides 自开第二条 CDP 控制面）。不再跨仓改 computer-use、不 bump pin。其所依赖的「两条连接并存」已亲验通过（§2.8）。

### 阿呆 review 327 已完结（不需再追）
- **§2.6 setWindowBounds 与 #1436 不冲突**（原待评 #5）——已签字，且明确“它是遵守口径的唯一手段，不是绕过”。
- **§2.4 公式**（原待评 #7）——他打穿了，**我对**（重算确认 42.21px 黑边），已修为以视口比例为目标，见 §2.4。
- **错峰假设**——已升为第四条硬语义，写进 §0.2，不再只当背景。
- **A / B / C 三条接缝**——已查证并写进 §2.7。

### 当前唯一待拍（只剩授权）
6. **授权范围**：是否授权按 B → E → C → F 动 crate / 开实现分支（归煊拍）。阿呆明确：改公式、动 crate、开实现分支他不代。

> [!NOTE]
> 本轮（v0.4 → v0.5）改了这份 md + 跑了一次探针（已删，实例已清）。未动 crate、未改任何代码、未动 main。PR #1455 仍只含这一份文件。
