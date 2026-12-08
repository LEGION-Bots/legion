# browser use 换地基：新增 ex tool，渐进切换（不剥老代码）

- 日期：2026-12-08
- 阶段：Phase 1（Phase 2 右栏 browser app + 投屏，本文不涉及）
- 决策人：煊
- 执行：yan（全权）

## 0. 一句话

新增一个 `legion_browser_ex` tool（computer-use 地基），老 `legion_browser` / 老 browser 模块 / 老测试**全部不动**；真机验证新 tool 稳定后，**改 `tools.rs:412` 一行**把注册从老的换成新的，老代码原地冻结、不删不剥。

## 1. 为什么走这条（vs 原地爆破替换）

煊 2026-12-08 提出此路。对比我先前那版「整模块退役 + 删老测试 + 砍 show_external + 改生命周期」的爆破方案：

| 维度 | 爆破方案（已收回） | 增量 ex tool（本方案） |
|---|---|---|
| 老能力风险 | 原地开刀，新地基有问题则 browser use 当场坏 | 老 tool 一直注册着，阵痛期用户零影响 |
| 回退 | git revert 一整坨删除 + 生命周期改动 | `tools.rs:412` 一行换回 |
| 删东西 | 删模块 + 删 6+ 老测试 + 砍 show_external | **一样都不删** |
| 真机试验 | 只能切到新地基后全量验，没有对照 | 新老并存，可 A/B，我自己 dogfood 新的 |
| 两套地基 | 强行走一套，过渡期爆炸半径大 | 接受并存，但**老的那套冻结**（不改即无维护负担） |

结论：新路把「换地基」从一次高风险手术，变成**一次纯新增 + 一行开关**。符合「不一口吃成胖子」和「接受真机阵痛」——阵痛被隔离在新 tool 里。

## 2. 切换机制（读码亲验）

- `crates/legion-ides/src/tools.rs:412`：`set.add(Arc::new(LegionBrowserTool::new(...)))` —— browser tool 唯一的注册点。
- `set.add` 是**同名静默替换**（`tools.rs:505` / `:659` 注释明写）。⇒ 新老用同一个名字时，注册哪一行就生效哪一个；用不同名字时，两行并存、agent 看到两个工具。
- 名字唯一事实源：`legion-core/src/domain/browser_tools.rs:23 pub const NAME = "legion_browser"`；执行体 `spec()` 走 `platform_spec(NAME)`（`browser_tool.rs:161`）。
- 生命周期回收（`reclaim_all` / `quit_guard`）和 `show_external` 链继续依赖老 browser 模块 ⇒ **老模块必须留着**，否则它们编译不过。这与「不剥」一致：老模块永久冻结，不是「以后再删」。

## 3. 唯一要定的点：新 tool 用什么名字

两个选项，成本差在 agent 侧：

| 方案 | 做法 | 好处 | 代价 |
|---|---|---|---|
| **甲·新名 `legion_browser_ex`（我倾向）** | 新执行体用新 NAME + 新声明，`tools.rs` 两行并存 | 我自己能真机 dogfood 新的（注册了才会被 agent 调）；「稳定后摘老 tool」才成立（摘了老的新仍注册）；阵痛期可 A/B | agent 短期看到两个职责重叠的 browser 工具，描述里要标清新老 |
| **乙·复用同名 `legion_browser`** | 新执行体 spec 复用 NAME，`tools.rs:412` 换那一行 | agent 全程零感知（名字/schema 不变，记忆里的引用不用改） | 新 tool 开发期不注册 ⇒ 只能靠集成测试验，**没法真机 dogfood**——与「几天真机测试才稳定」冲突 |

判据：煊说「新 tool 稳定后 deprecated 老 tool（不注册给 agent）」——「摘老的」隐含新的**先注册着**，否则摘完 agent 没 browser 可用。⇒ 指向甲。
**定案（12-08）：用新名 `legion_browser_ex`**——煊提出此名，且只有新名才能真机 dogfood（§5 Step2 的载体）；复用同名虽让 agent 无感，但开发期不注册就没法做「几天真机阵痛验证」。两个 tool 短期并存，描述里标清新老。

## 4. 新 tool 要实现的判据（从老代码带走，rewriting-mature-systems）

老代码这么写都有理由，逐条核 computer-use 是否已覆盖，缺的补上：

| # | 判据 | 来源 |
|---|---|---|
| 1 | profile 构造时绑死 | `Tool::call()` 拿不到 turn 上下文（#222/#223） |
| 2 | 先关后开破单例锁 | 持久 profile 同时只能一实例（browser_tool.rs:270） |
| 3 | 默认无头 | 别每次弹窗挡用户 |
| 4 | 登录态落 data 不落 cache | cache 可删，清一次全没 |
| 5 | 端口文件带指纹防串号 | 老实例残留端口不能误认 |
| 6 | Drop 里 `catch_unwind` | Drop panic 会 abort |
| 7 | 真实点击 `isTrusted` | CDP Input，不是 JS 合成事件 |
| 8 | JS 异常查 `exceptionDetails` | 否则静默假绿 |
| 9 | CDP 就绪真判据（title / DocumentMark） | 不是「端口通了」就算好 |
| 10 | 只挑 Chromium 系 | Firefox/Safari 不走 CDP |
| 11 | 独立 `--user-data-dir` | 默认 profile 被占时端口被忽略 |
| 12 | spawn 后必须 `wait` | 防僵尸（不是清理），生命周期不跟 legion 对齐 |

## 5. 施工顺序

> [!TIP] deprecated 驱动渐进打扫（煊 12-08 补）
> 老 tool / browser 调用从一开始就标 `#[deprecated]`，不改行为。
> 编译 / `cargo test` 的 warning 会持续列出「谁还在用老地基」——这是一张**会自动更新**的调用地图：新增调用立刻报，warning 数只减不增，打扫进度可量化。比一次性 grep 可靠，且能治「双胞胎漂移」。
> ⚠️ 落点（推断，施工验）：Rust 的 `deprecated` lint 对**同 crate 内**使用默认不报、跨 crate 才报。⇒ 标注打在 `legion-core::browser` 的 pub 函数边界 + `LegionBrowserTool` 上（legion-ides 跨 crate 调用会报）；legion-core 内部调用另配 `deny(deprecated)` 或靠测试清查。

```
Step 0  接线 + 新 tool 骨架
        legion 加 computer-use path 依赖（独立仓 + path，不塞 member，按 #3）。
        新建 browser_tool_ex.rs + 新 NAME 声明 + tools.rs 注册（走 §3 定的名字策略）。
        spike 证明：spawn_blocking 能 dispatch 一条 browser 命令；能 attach 到 per-agent profile。
        ⚠️ 判据要红：真发一条命令看回不回，不是「能编译」就算通。

Step 1  实现新 tool 契约
        action 集尽量沿用老的（open/snapshot/eval/click/type/screenshot/status/close），
        内部映射到 computer-use 的 dispatch/actions/snapshot/supervise/lease。
        逐条过 §4 的 12 条判据。老 tool / 老模块 / 老测试一行不动。

Step 2  新老并存 + 描述标清
        两个 tool 同时在册；新 tool 描述标「新地基/实验」，老的标「稳定」。
        我自己 dogfood 新的（真机用 legion_browser_ex 干活）。

Step 3  真机阵痛期
        几天真机验证：登录态保持 / 同 URL 导航 / 真点击 / 截图 / 关开会话 / 切换聊天不破坏。
        这是预期内的不稳定期，不追求一次完美。

Step 4  切换闸门
        稳定后：tools.rs 摘掉老 tool 的 set.add（一行）。
        老 browser 模块 + 老 browser_tool + 老测试原地冻结，不删不剥——
        残留调用面由上面那条 deprecated warning 持续盯着，慢慢打扫。
        ⚠️ 切换要有判据证明「注册的是新 tool」（启动日志 / toolset 断言），
           因为 set.add 同名静默替换不会报错。
```

## 5b. Step 0 实测进度（2026-12-08 亲验）

- ✅ **接线成立**：`legion-ides/Cargo.toml` 加 `computer-use = { path = "../../../legion-computer-use", features = ["cdp"] }`。`cargo check -p legion-ides` exit 0、零 warning，依赖图里 `computer-use v0.4.0` 正常编入，两边 tokio / chromiumoxide 版本不打架。
- ⚠️ **`cdp` feature 必开**：不开时 `browser::run` / `launch` 是 `unsupported` 空壳——编译能过、跑起来永远报「requires the cdp feature」。这是静默假绿，已在 Cargo.toml 注释钉死。
- ✅ **API 签名读实**：`browser::run(BrowserCommand, &BrowserOptions) -> Result<Value, ComputerError>`（同步）；`launch::launch(LaunchRequest) -> Result<Value>`；`Roots::browser_profile(agent)` = `~/.legion/browser/<agent>`，`browser_root()` = `~/.legion/browser/`，正是 computer-use `profiles_root` 注释指定给 legion 的路径。

> [!NOTE] per-agent attach 隐患 —— **Step1 已解（2026-12-08 读码亲验），不改上游**
> computer-use 的 `cdp::pick_websocket_url`（cdp.rs:177）解析顺序：`debug_url` → app pid argv → **newest managed session record**（`list_records().next_back()` + `pid_alive`），**不按 `options.session` 匹配**。多 agent 若都不传 `debug_url` 会 attach 到「最后启动那个」——串台。
> **解法（选「传显式 debug_url」，不动上游）**：命中的是第一优先级 `debug_url`，所以每个 agent 从**自己的** profile（`~/.legion/browser/<agent>/cdp-port`）调 pub 的 `lease::read_port_file(profile)` 读带指纹的端口，构造 `http://127.0.0.1:<port>` 填进 `BrowserOptions.debug_url`，`pick_websocket_url` 第一步即命中，根本走不到 newest-session 那条歧义路。`launch()` 返回里已有 `cdp_url` / `profile`，`open` 时记入工具实例即可。
> - 这既是判据 #5（端口文件带指纹防串号）的现成实现，也符合「跨屋寻址不合并」：legion 持有自己的 per-agent profile，computer-use 只认调用方传进来的 endpoint。
> - 为什么不动 `pick_websocket_url`：① 那条路是给单 agent CLI 兜底的，行为对 CLI 正确；② 改它要跨仓 + 另开 issue，而解法在本地工具层就够；③ portfile 带指纹，`read_port_file` 已 pub——上游早把口子留好了（lease.rs 注释明写「legion passes `~/.legion/browser`」）。
> - ✅ **Step2 已验**（2026-12-08）：`browser_ex_smoke.rs` A/B 双 profile 各自 launch、各填各 debug_url、两浏览器同时活着，A 读 NOT_CLICKED 而非 B 的 AGENT_B_PAGE；`pick_websocket_url` 每条命令重新解析、不看顺序，顺序 await 不影响串台判据。单 agent spike 不触发这条，smoke 的双实例覆盖了。

## 6. Phase 2 接口（现在不动，只约束新 tool 的设计）

投屏 app 要 attach 到 agent 的浏览器实例。切换后 attach 的是新 tool 开的实例 ⇒ 新 tool 的**实例发现方式（portfile / cdp_port / profile 路径）必须与老地基兼容**，否则 Phase 2 attach 找错对象。新 tool 设计时保证这一条，Phase 2 才接得住。

## 7. 强度标注

- ✅ 读码亲验：§2 切换机制（注册口、`set.add` 静默替换语义、名字事实源）、老判据清单（§4，来自今天实读 browser_tool.rs）。命名定案 `legion_browser_ex`（煊 12-08 原话）。
- ✅ 亲验（12-08 Step0）：computer-use 作 path 依赖能编（§5b）、cdp feature 必须开、API 签名、`pick_websocket_url` 不按 session 匹配的隐患。
- ✅ **Step1 亲验**（2026-12-08）：8 个 action 映射全部真机 smoke 过（`browser_ex_smoke.rs`），编译/单测/coverage 全绿；真红当场修一处（profile+owner 并存被 resolve_profile 拒）。
- ✅ **Step2 亲验**（2026-12-08）：登录态持久化判据（`browser_ex_persist.rs`）先红后绿——挖出 computer-use `stop()` 强杀不 flush leveldb 的真缺陷，修复见 computer-use `9f3b376`，全量 609 passed 回归。
- ⚠️ 推断（未亲验）：§5 Step3 的真机阵痛期（登录态保持/关开会话/切换聊天不破坏）需真 agent 会话，新 tool 未进 build 94c7572，载体待定。
- ✅ **Step0 spike 真机通过**（`examples/browser_ex_spike.rs`，12-08 亲验）：launch 起真 Chromium（port 4972）→ spawn_blocking 里 `browser::run(Tabs)` 拿到真实 target 列表（含导航的 data: 页）→ quit 按真实 session 名 `killed:true / profile_removed:true`。终态 `chrome=0`、`profile_left=False`。
  - 首轮 `cargo run` 因首次 codegen 超 180s 超时（非逻辑卡死），拆成后台 build+run 解决。
  - 两处静默失败被当场抓出并修：① `quit` 按 owner 传参 → `killed:false` 却整体 ok（session 是时间戳 `browser-<ts>`，不是 owner）；② `let _ = remove_dir_all` 吞掉句柄占用错误 → profile 残留。都改成显式 assert，判据会红。
  - **未做**：没验证多 agent 并发 launch 的串台（§5b WARNING，Step1 处理），没跨率台（只在 Windows）。

## 8. 收回记录

本文件取代同日早些时候的「整模块退役」方案（那份把删模块/删测试/砍 show_external 列为必做）。方向由煊 2026-12-08 调整为增量 ex tool + 一行切换；新路风险更低、可回退、不删代码，故收回旧版。
