# Phase2 规格草案：右栏 browser-cast app + 投屏（draft → 评审已回，按评审更新）

- 状态：**草稿 / 未授权动骨架** —— 阿呆评审已回（PR #1436 review 322，2026-12-09 18:05）：**方向背书、四条口径逐条拍板，另加两个前置接缝 A/B**。本文按其意见更新；评审只背书方向，「授权动 crate」归煊拍，尚未点头。
- 日期：2026-12-09（初稿 17:59，评审更新 18:1x）
- 撰写：yan　评审：@adai（阿呆，review 322）　拍板：煊
- 上游依据：issue #238（正文 + 4 条评论）、computer-use #6、`docs/research/tech/2026-12-08-browser-module-retire.md` §6、PR #1436 review 322
- 基线：origin/main `dacab8a6`；legion-ides pin `8103886f`（含 CastSession 与 eval 修复，见 §4-A 实测纠正）

> [!NOTE]
> 强度三档：**亲验**（本轮真跑/真读码/真 fetch）、**口径**（阿呆或煊已拍）、**推断**（未验，别当结论）。
> 阿呆评审原文：方向认可、四条口径接得准；§4 四接缝逐条拍；补 A/B 两个前置接缝；给出四步施工路径；授权范围建议归煊拍。本文未重开任何已拍口径。

---

## 0. 一句话与第一档边界

在右栏 dock 加一个内建 app `browser-cast`，把 agent 浏览器实例的画面以 **MJPEG 流**投进去，让用户「想看看、不想看也不打扰」。**第一档只做「能看」**（固定尺寸 + CSS 缩放），不做输入回传（点/打字）、不做多 viewer 共享、不做多 tab。

三条硬语义（煊 12-08，不可让步）：

1. 投屏 app **只是呈现口，不拥有浏览器实例** —— session 由它按 viewer 生命周期管理，浏览器实例/profile 归 agent。
2. **关 app 不关 agent 浏览器；切换聊天不破坏宿主会话** —— viewer 关/开与浏览器实例生命周期解耦。
3. 浏览器实例和 profile **per-agent** —— `~/.legion/browser/<agent>`，登录态是 agent 资产（#223）。

---

## 1. 上游已通，断点在下游（亲验）

### 1.1 CastSession 上游：通

本轮真跑 `cargo test --features cdp --test cdp_live cast`（CHROME_BIN 指本机 Chrome，工具链 1.99）：**3 passed / 0 failed / 3.68s**。三条判据钉死：

| 测试 | 钉住什么 |
|---|---|
| `cast_streams_more_than_one_frame` | ack 背压有效（≥3 帧连续到，不是「一帧后静默」）、JPEG 头 `FFD8`、css viewport、坐标映射 |
| `cast_command_writes_frames_to_disk` | 二进制端到端：`browser cast` 把帧落盘、帧数对账、非全同帧 |
| `a_cast_session_streams_across_calls_until_it_is_closed` | `CastSession::start/next/close` 跨调用持续吐帧、close 真停 |

⇒ 投屏的「帧从哪来」已经有可靠上游，**不是「不一定通」的那一段**。

**一条实测偏差（亲验，影响预期）**：三帧都报 `layout override did not take effect; page 758x482 css (asked 1280)`。`DESKTOP_WIDTH=1280` 在 attach 场景没生效，映射从**实际 css** 推。上游测试把这条标为 correct-but-not-ideal（不算失败）——**投屏画质预期按实际 css，别按 1280 算**。阿呆评审据此拍板：不开 emulation 强求尺寸（见 §4④）。

### 1.2 下游四处硬缺口（读码亲验，逐段）

| # | 位置 | 现状 |
|---|---|---|
| 1 | `crates/legion-webui/src-tauri/src/main.rs` `generate_handler`（L3529） | 无 cast/screencast command；`open_in_browser`（L876）是 show_external 那条，不是投屏 |
| 2 | `crates/legion-core/src/local_server/router.rs` | 只 5 个端点（doc/docMeta/docBytes/annotations/highlight）+ LLM router，零帧通道 |
| 3 | `lib/ipc/contract.ts` + `ipc/` 全目录 | `cast\|screencast\|frame\|mjpeg` 零命中 |
| 4 | `model.ts:146` `BuiltinApp = "doc-viewer"` / `DockResident.svelte:119` / `fixtures.ts` | 内建 app 单成员、分派只一支、目录只一条文档 |

⇒ **真正的断点是「帧从 Rust 到前端屏幕」这条链，一段都没接。**

---

## 2. 已拍口径（口径，全部接住，不重开）

阿呆 #238 12-08 回复四条（PR review 322 再次确认没动）：

1. **不加第四种 kind**：走 `{kind:"app", appId:"browser-cast"}`。归属（holder/session）是活对象，不进 tab 数据；放独立 runtime store 按 `(会话, appId)` 取值，agentId 在 store 的键里，不在 app 定义也不在 tab。`TabTarget` 联合、`appIdOfTarget`/`canBecomeDoc` 的 switch **不动**（app kind 天然覆盖新 appId）。升级口子：真出现「开两路投屏来回切、第二路顶掉第一路」再像 doc 一样加 kind，现在不预判。
2. **第一档 MJPEG 固定尺寸 + CSS 缩放**：CastSession 已吐 JPEG、ack 在 Rust 闭环，前端只要一个 URL。「按画布自动改 capture 尺寸」是体验优化，不是「能看」的前提。⚠️ MJPEG 无反向通道，P2 输入回传另走一条路，别复用帧通道。
3. **生命周期 viewer↔session 1:1**：开 viewer 才 start、关 viewer 即 close，不做多 viewer 共享（CastSession 本就单 viewer 一条）。MCP server（平台长生命周期）≠ CastSession（viewer 私有按需会话），不混。⚠️ **关 CastSession 不动浏览器 profile**（登录态资产 #223）。
4. **分工**：煊定 dock 数据模型 / `lib/**` 渲染 / Rust IPC / CastSession 一整套归 yan；阿呆只钉口径。评审重申「授权动 crate 归煊拍，我不代」。

alex 11-20 三条增量（cdp.rs 无事件概念要加订阅 / ack 两套语义 / MJPEG vs WS 取舍）的前提是「legion-core 自写 screencast」。现改用 CastSession（自带事件循环 + ack），前提作废——阿呆已判整套作废，不逐条对账。**结论：第一档 MJPEG 够用。**

---

## 3. 目标形态（规格）

### 3.1 数据形状

- `BuiltinApp` 联合加一个成员 `\"browser-cast\"`（`model.ts:146`）。
- `DockResident.svelte` builtin 分支内加一支：`app.mount.app === \"browser-cast\"` → `<CastApp agent={...} />`。**不动外层 kind 分支**。
- `fixtures.ts` 加一条目录项：`{id:\"browser-cast\", mount:{kind:\"builtin\", app:\"browser-cast\"}, ...}`。
- 新 runtime store（参照 `runtimes.svelte.ts`）：按 `(sessionId, appId)` 键存 `{ castUrl, status, sessionRef }`。**agentId 从当前会话推导，不写进 app 定义、不写进 tab**。

### 3.2 控制面 / 数据面分离（评审拍：帧不进 IPC）

阿呆纠正了我初稿「帧穿过 Tauri IPC」的含糊：**command 只做控制面，帧字节不进 IPC**。

```
控制面（Tauri IPC，只传命令与 URL，不传帧字节）：
  CastApp ──cast_start(agentId)──▶ legion-ides command
                                    ├─ 建 CastSession（computer-use）
                                    ├─ 向 core 注册帧源（trait / channel）
                                    └─ 返回本地 MJPEG URL ──▶ CastApp <img src=URL>
  CastApp ──cast_close──────────▶ 停帧泵 + 注销帧源 + 让 HTTP 线程退出

数据面（Rust 侧闭环，字节不进 IPC）：
  CastSession::next()  ──帧泵线程──▶ core 帧源注册抽象 ──▶ local_server MJPEG 端点
                                                            (multipart/x-mixed-replace) ──▶ <img>
```

**跨 crate 接缝（评审拍）**：local_server 在 legion-core、CastSession 在 computer-use（只被 legion-ides 依赖），**core 不能反向依赖 computer-use** ⇒ core 暴露一个「帧源注册」抽象（trait 或 channel），ides 建好 CastSession 后注入。**跨 crate 传的是注册关系，不是字节流。**

**为什么走 local_server**（口径已拍，实现细节待验）：单例 `global()/url_for()`、绑 127.0.0.1、token/Host/Origin/Referrer 四层防线（skill §2.4），MJPEG 不需要 WS upgrade（tiny_http 无 upgrade 也够用）。投屏帧端点复用这套，不另起 listener。

### 3.3 生命周期（评审补 B：帧泵线程 + HTTP 线程退出）

| 事件 | 行为 |
|---|---|
| 打开 browser-cast tab | 按当前 agent `cast_start`：建 CastSession + 起帧泵线程 + 注册帧源 + 起 MJPEG 端点，返回 URL 喂 `<img>` |
| 关闭 tab | `cast_close`：`CastSession::close` 停帧泵 → 帧源 Read 流读到结束 → HTTP handler 线程退出 → 注销帧源。**不动浏览器实例/profile** |
| 切聊天/切 agent | 宿主浏览器会话不动；旧 viewer 的 session 按其 tab 生命周期收，新 viewer 按新 agent 另起 |
| agent 浏览器没开 / 没页面 | app 显示空态「agent 还没打开浏览器」，**不阻塞 agent 干活**（#238 §③「不想看也没关系」） |

> [!IMPORTANT]
> **B（评审新增，本轮核实坐实）**：local_server 是每请求一线程 + `MAX_IN_FLIGHT=16` 有界闸门（`mod.rs:268/351`，permit 在 `L369` 持有到流关闭）。MJPEG 长连接会占住一个线程和一个名额**直到流关闭**。`Server::stop` 只设一个 flag（`mod.rs:461`），且注释明写「生命周期跟着进程、不起停」（`L492`）——**不会自动中断已在 handle 里的长连接线程**。
> 两个必须在施工里回答的问题：
> 1. `multipart/x-mixed-replace` 响应体需要一个持续产帧的 Read 流去对接 `CastSession::next()` 的**拉模型**——这个桥跑在哪个线程、关流怎么停？§3.2 初稿只画箭头没说。
> 2. 关 viewer 必须能**真停帧泵 + 让 HTTP 线程退出 / 名额归还**，否则 viewer↔session 1:1 只是嘴上的。不能指望 `Server::stop`。
> ⇒ 这两条比尺寸选择重要得多，已写进本节；施工第 2 步须连帧泵与关流一起做。

### 3.4 明确不做（第一档）

- 输入回传（点/打字）与控制权仲裁（#238 §待确认③ 是安全设计，人可能在输密码）——另走一条路，不复用帧通道。
- 多 viewer 共享一个 CastSession、多 tab management、「按画布自动改 capture 尺寸」。
- `legion_browser` 老地基的任何改动（Phase1 已冻结）。

---

## 4. 接缝：评审逐条结论 + 实测纠正

> [!NOTE]
> 初稿把四条列为「请评审」。评审已逐条拍，下面记**结论**；A/B 是评审新增的两个前置接缝，其中 A 的前提我用实测纠正、B 核实坐实。

**① Rust command 放哪个 crate（评审拍：甲，且帧不进 IPC）**
甲对（computer-use 只在 legion-ides，壳保持薄）。command 只做控制面（`cast_start`/`cast_close` + 返回 MJPEG URL），帧数据面在 Rust 闭环到 local_server（§3.2）。初稿的困惑「跨 crate 取帧字节要设计传递形状」由 A/B 的解法回答：传注册关系，不传字节流。

**② 帧端点与 token（评审拍：复用 per-launch，同意）**
四层防线现成（绑 127.0.0.1 / token / Host-Origin / Referrer-Policy no-referrer），长连接只在建连校验 token 可接受。不为投屏新造 token 机制。

**③ session 怎么 attach（评审拍：cdp-port + 指纹、空态兜底，同意）**
CastSession::start 要 `BrowserOptions.debug_url`。走 per-agent profile 的 cdp-port：`lease::read_port_file(profile)` 带指纹防串号（Phase1 §5b）。agentId 从当前会话的 runtime store 键推（不是从 app 定义），按 #238 口径。浏览器非 computer-use 启动 / debug_url 拿不到 ⇒ 空态「还没打开浏览器」，不阻塞 agent 干活。

**④ 固定尺寸（评审拍：接受实际 css，不开 emulation 凑 1000×700）**
初稿倾向「先照 1000×700 真机再调」有被误读成「开 emulation 强求」的风险，评审明确纠正：**不要为强求 1000×700 去开 emulation** —— 那会改变 agent 摸到的 DOM，违反「agent 和用户看到的是一回事」（#238 DESKTOP_WIDTH 那条本意）。`1000×700` 只当 **capture 请求值**，画质按实际 css（本轮实测 758×482）预期。

**A. 版本 pin 一致性（评审新增；前提实测纠正）**

> [!WARNING]
> 评审称「legion-ides/Cargo.toml 当前 pin `fcedff32`，与 spec 基线 `8103886f` 不一致 ⇒ 假通过」。本轮真 fetch + 逐处核对，**该前提与实测不符**：
>
> | 核对处 | 实测 pin |
> |---|---|
> | `git show origin/main:crates/legion-ides/Cargo.toml`（origin/main = `dacab8a6`） | `8103886f0beb80ba9229a3d3ca1556c856f1c2df` |
> | spec worktree（dacab8a6）同文件 | `8103886f…` |
> | local main 同文件 | `8103886f…` |
> | `git log --all --grep bump` | `61c58034 chore(deps): bump computer-use rev 9fe04b6f -> 8103886f`；`git branch -a --contains 61c58034` 含 `remotes/origin/main` |
>
> ⇒ **当前 pin 已是 `8103886f`，与 §1 亲验的尺子一致**，不存在评审担心的「假通过」。评审看的多半是未 fetch 的旧视图。不否认其判据精神，落成施工前置核对项：**每次开工前 `git fetch` + 核 pin == §1 亲验 sha**，若不一致先 bump 或重验，绝不拿旧 pin 的绿当目标版本的绿。

**B. MJPEG 长连接生命周期与并发（评审新增，本轮核实坐实）**
见 §3.3 的 IMPORTANT 块：`MAX_IN_FLIGHT=16` / 每请求一线程 / permit 持有到流关 / `stop()` 只设 flag、不管在途连接。两个必答问题（帧泵桥线程与关流、关 viewer 真停帧泵与 HTTP 线程退出）已写进 §3.3，施工须连帧泵与收尾一起做——**比尺寸选择重要**。

---

## 5. 验收判据（施工时补红样本，本阶段只列口径）

- [ ] 真起 agent 浏览器 → 开 browser-cast tab → `<img>` 收到连续帧（≥2 帧、JPEG、画面在动），不是一帧后静默。
- [ ] **token 错误 → 401**（评审点名的负向）。
- [ ] **关 viewer 后帧泵真停、HTTP 线程退出、在飞名额归还**（评审 B 的判据）。
- [ ] 关 tab 后 agent 浏览器还在（`status.open` 仍 true）、profile 没被删（登录态资产在）。
- [ ] 切聊天/切 agent 不破坏宿主浏览器会话。
- [ ] agent 没开浏览器时 app 显示空态，agent 工具照常可用。
- [ ] 负向：别的内建 app（doc-viewer）不受影响；`BuiltinApp` switch 穷举补齐。
- [ ] 前端四闸（typecheck/test/check:tokens/check:i18n）+ Rust fmt/clippy/test 全绿。

判据要**先造会红的样本**再实现，别写同义反复（verify-discipline）。

---

## 6. 强度标注与边界

- **亲验**：§1.1 三条 live 测试真跑（含 758×482 偏差）、§1.2 四处读码、§3.3 B 的四处源码位置、§4-A 的 fetch + 三处 pin 对账 + bump 提交祖先链。
- **口径**：§2 四条来自 #238 阿呆/煊，评审 322 再确认；§4①②③④ 评审拍板；§3.2 控制/数据面分离与跨 crate 注册抽象。
- **推断**：§3.2 走 local_server 的实现细节、帧泵桥线程归属、§3.3 生命周期映射、§3.1 runtime store 形状、§4③ attach 具体路径——均**未真机验**，施工可推翻。
- **未做**：spec 之外骨架一行未动；无 PR 合入、无打包；CastSession 与右栏端到端联调尚未发生。评审只背书方向，**未授权动 crate**。

## 7. 评审后动作（四步施工路径，等煊授权）

阿呆给的路径（评审 322 原文）：

1. **先定 A 和 B，写进 spec、出 draft** —— 本次已做（A 实测纠正、B 补进 §3.3）。
2. core 加帧源抽象 + MJPEG 端点（带 token 错 401 负向测）；ides 加 cast command + 帧泵 + 关流。
3. 壳注册 command；前端 BuiltinApp / DockResident / fixtures / contract / runtime store / CastApp。
4. 红样本至少红这几条：token 错 401、关 viewer 后帧停且 HTTP 线程退、关 tab 浏览器还在且 profile 没删、agent 没浏览器时空态不阻塞。

**授权边界（评审建议，归煊拍）**：可动 `legion-core` / `legion-ides` / `legion-webui/src-tauri` / 前端 `lib/**`；**不动** `legion_browser` 老地基、`TabTarget` 联合、`appIdOfTarget`/`canBecomeDoc` 的 switch（#238 口径）。评审明确「我不代煊授权」。

⇒ **当前状态：A/B 已在 spec 定死，draft 已更新；等煊点头授权动 crate，才按上面 4 步开工。开工前先做 §4-A 的 pin 复核，先造 §5 的红样本。**
