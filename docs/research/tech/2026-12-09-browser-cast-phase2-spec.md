# Phase2 规格草案：右栏 browser-cast app + 投屏（draft，待评审）

- 状态：**草稿 / 未授权动手** —— 本文只写规格，不动骨架；真要改代码另点头。
- 日期：2026-12-09
- 撰写：yan　评审：@adai（阿呆）　拍板：煊
- 上游依据：issue #238（正文 + 4 条评论）、computer-use #6、`docs/research/tech/2026-12-08-browser-module-retire.md` §6
- 基线：origin/main `dacab8a6`；computer-use `8103886f`（含 CastSession 与 eval 修复）

> [!NOTE]
> 这份是**规格草案**，给阿呆评审。阿呆在 #238 的 12-08 回复已钉了四条技术口径，本文全部接住、不重开战线；标「开放」的点才需要评审拍。强度分三档：**亲验**（本轮真跑/真读码）、**口径**（阿呆或煊已拍）、**推断**（未验，别当结论）。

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

**一条实测偏差（亲验，影响预期）**：三帧都报 `layout override did not take effect; page 758x482 css (asked 1280)`。`DESKTOP_WIDTH=1280` 在 attach 场景没生效，映射从**实际 css** 推。上游测试把这条标为 correct-but-not-ideal（不算失败）——**投屏画质预期按实际 css，别按 1280 算**。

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

阿呆 #238 12-08 回复四条：

1. **不加第四种 kind**：走 `{kind:"app", appId:"browser-cast"}`。归属（holder/session）是活对象，不进 tab 数据；放独立 runtime store 按 `(会话, appId)` 取值，agentId 在 store 的键里，不在 app 定义也不在 tab。`TabTarget` 联合、`appIdOfTarget`/`canBecomeDoc` 的 switch **不动**（app kind 天然覆盖新 appId）。升级口子：真出现「开两路投屏来回切、第二路顶掉第一路」再像 doc 一样加 kind，现在不预判。
2. **第一档 MJPEG 固定尺寸 + CSS 缩放**：CastSession 已吐 JPEG、ack 在 Rust 闭环，前端只要一个 URL。「按画布自动改 capture 尺寸」是体验优化，不是「能看」的前提。⚠️ MJPEG 无反向通道，P2 输入回传另走一条路，别复用帧通道。
3. **生命周期 viewer↔session 1:1**：开 viewer 才 start、关 viewer 即 close，不做多 viewer 共享（CastSession 本就单 viewer 一条）。MCP server（平台长生命周期）≠ CastSession（viewer 私有按需会话），不混。⚠️ **关 CastSession 不动浏览器 profile**（登录态资产 #223）。
4. **分工**：煊定 dock 数据模型 / `lib/**` 渲染 / Rust IPC / CastSession 一整套归 yan；阿呆只钉口径。

alex 11-20 三条增量（cdp.rs 无事件概念要加订阅 / ack 两套语义 / MJPEG vs WS 取舍）的前提是「legion-core 自写 screencast」。现改用 CastSession（自带事件循环 + ack），前提作废——阿呆已判整套作废，不逐条对账。**结论：第一档 MJPEG 够用。**

---

## 3. 目标形态（规格）

### 3.1 数据形状

- `BuiltinApp` 联合加一个成员 `"browser-cast"`（`model.ts:146`）。
- `DockResident.svelte` builtin 分支内加一支：`app.mount.app === "browser-cast"` → `<CastApp agent={...} />`。**不动外层 kind 分支**。
- `fixtures.ts` 加一条目录项：`{id:"browser-cast", mount:{kind:"builtin", app:"browser-cast"}, ...}`。
- 新 runtime store（参照 `runtimes.svelte.ts`）：按 `(sessionId, appId)` 键存 `{ castUrl, status, sessionRef }`。**agentId 从当前会话推导，不写进 app 定义、不写进 tab**。

### 3.2 帧从哪来、怎么到屏幕（端到端）

```
agent 浏览器实例（per-agent profile, CDP）
   └─ CastSession::start(options, target, for_panel(固定尺寸))   [computer-use, 已 ready]
        └─ next() 吐 CastEvent::Frame{ jpeg bytes, css }        [Rust 侧 ack 闭环]
             └─ 新 Rust command（壳注册）—— 把帧喂给一个本地 MJPEG 端点
                  └─ local_server 加一个 GET 端点：multipart/x-mixed-replace 吐 JPEG
                       └─ <img src=<endpoint>?token=...&agent=...> 在 CastApp 里显示
```

**为什么走 local_server**（推断，评审可推翻）：它已有单例 `global()/url_for()`、绑 127.0.0.1、token/Host/Origin/Referrer 四层防线（skill §2.4），MJPEG 不需要 WS upgrade（tiny_http 无 upgrade 也够用）。投屏帧端点复用这套，不另起 listener。

### 3.3 生命周期（对齐硬语义）

| 事件 | 行为 |
|---|---|
| 打开 browser-cast tab | 按当前 agent 推 `cast_start`（若该 agent 浏览器在跑且有页面）；拿到 MJPEG URL 喂给 `<img>` |
| 关闭 tab | `cast_close` 只停 CastSession，**不动浏览器实例/profile** |
| 切聊天/切 agent | 宿主浏览器会话不动；旧 viewer 的 session 按其 tab 生命周期收，新 viewer 按新 agent 另起 |
| agent 浏览器没开 / 没页面 | app 显示空态「agent 还没打开浏览器」，**不阻塞 agent 干活**（#238 §③「不想看也没关系」） |

### 3.4 明确不做（第一档）

- 输入回传（点/打字）与控制权仲裁（#238 §待确认③ 是安全设计，人可能在输密码）——另走一条路，不复用帧通道。
- 多 viewer 共享一个 CastSession、多 tab management、「按画布自动改 capture 尺寸」。
- `legion_browser` 老地基的任何改动（Phase1 已冻结）。

---

## 4. 接缝与开放问题（请阿呆评审）

> [!IMPORTANT]
> 以下 4 条是本轮读码暴露的**真接缝**，不是风格选择。每条给了我的倾向，请评审拍或纠正。

**① Rust command 放哪个 crate？（开放）**
壳 `crate legion-webui` 只依赖 `legion-core` + `legion-ides`，**不直接依赖 computer-use**；computer-use 只在 legion-ides（`Cargo.toml:29`）。CastSession 在 `computer_use::browser::cast`（已 `pub mod`）。两条路：
- 甲：在 legion-ides 加 cast command（那里已有 computer-use 依赖），壳只注册转发。
- 乙：给壳直接加 computer-use path 依赖，command 住壳里。
- **我倾向甲**——保持壳薄、computer-use 依赖面不扩散；但 MJPEG 端点在 legion-core，跨 crate 取帧字节要设计一下传递形状（即：command 是否该直接返回 URL、让 core 侧起流，而非把字节穿过 IPC）。

**② 帧端点与 token（开放）**
`local_server` 非 static 端点都要 `?token=`（router.rs L126）。MJPEG 的 `<img src>` 带 token 即可，但**长连接的 token 校验只在建连时**——token 是 per-launch 不轮换（skill §2.5），可接受。是否给投屏单独一个更短 TTL 的 token？我倾向**复用现成 per-launch token**，不为此新增机制（极简）。

**③ session 怎么 attach 到 agent 的浏览器（开放，推断）**
CastSession::start 要 `BrowserOptions.debug_url`。per-agent profile 的端口在 `~/.legion/browser/<agent>/cdp-port`（Phase1 §5b 已解决读法：`lease::read_port_file(profile)`，带指纹防串号）。CastApp 按当前 agent 推 profile → 读 port → 构造 debug_url。**待验**：agent 浏览器未必是 ComputerUse 启动的（可能是老工具/外部），debug_url 拿不到时的空态与降级。

**④ 固定尺寸取值（开放）**
`ScreencastConfig::for_panel(Size::new(1000,700))`（#238 阿呆引用的那套）vs 右栏实际宽度。第一档固定、CSS 缩放，取哪个值只影响清晰度不影响语义。我倾向先照 1000×700，真机看效果再调。

---

## 5. 验收判据（施工时补红样本，本阶段不写）

第一档「能看」的最小判据（施工阶段落，此处只列口径）：

- [ ] 真起 agent 浏览器 → 开 browser-cast tab → `<img>` 收到连续帧（≥2 帧、JPEG、画面在动），不是一帧后静默。
- [ ] 关 tab 后 agent 浏览器还在（`status.open` 仍 true）、profile 没被删（登录态资产在）。
- [ ] 切聊天/切 agent 不破坏宿主浏览器会话。
- [ ] agent 没开浏览器时 app 显示空态，agent 工具照常可用。
- [ ] 负向：别的内建 app（doc-viewer）不受影响；`BuiltinApp` switch 穷举补齐。
- [ ] 前端四闸（typecheck/test/check:tokens/check:i18n）+ Rust fmt/clippy/test 全绿。

判据要**先造会红的样本**再实现，别写同义反复（verify-discipline）。

---

## 6. 强度标注与边界

- **亲验**：§1.1 三条 live 测试真跑（含 758x482 偏差）、§1.2 四处读码、§4 接缝的 crate 依赖/pub mod/端点现状。
- **口径**：§2 全部来自 #238 阿呆/煊，未重开。
- **推断**：§3.2 走 local_server、§3.3 生命周期映射、§4③ attach 路径、§4④ 尺寸——均**未真机验**，评审可推翻。
- **未做**：spec 之外的骨架一行未动；无 PR 合入、无打包；CastSession 与右栏的端到端联调尚未发生。

## 7. 评审后动作

阿呆评审口径 → 定稿移出 draft → 煊授权后按 §3 施工（从 CastSession 往下接，一档一验）。若 §4 有推翻，先改本文再动骨架。
