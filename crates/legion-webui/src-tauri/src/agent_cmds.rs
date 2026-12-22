//! agent 命令 —— **壳里最薄的一层**：只做转发，不做决策。
//!
//! # 判据（AGENTS.md §3「壳归壳」）
//!
//! 这里的每一行都该是「格式转换 / 生命周期管理」。
//! **一旦出现业务 `if`，就越线了** —— 每个 `if` 问一句
//! 「这是格式问题，还是业务问题？」
//!
//! 本文件实际只有三件事：
//!
//! | 做什么 | 是不是翻译 |
//! |---|---|
//! | `TauriSink`：把 `AgentEvent` 转成 `app.emit("agent:stream")` | ✅ 纯格式 |
//! | `agent_submit_message`：参数原样递给 `AgentHost::submit` | ✅ 纯转发 |
//! | `agent_is_busy`：读 `AgentHost::is_busy` | ✅ 纯转发 |
//!
//! ⚠️ **没有任何「什么时候 create」「要不要重试」的判断** ——
//! 那些属于 `legion-core`（编排）或 `legion-ides`（适配），不在这。
//!
//! # ⚠️ 为什么这里不需要 `spawn_blocking` / channel
//!
//! 2026-10-24 之前需要，因为那时 `AgentHost::run` 是**同步阻塞**的。
//! 现在 `submit` **立刻返回**，事件从 `Arc<dyn AgentEventSink>` 自己流出来
//! ⇒ **壳里零线程、零阻塞**。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use legion_core::domain::agent::{AgentEvent, AgentSpec, HostError};
use legion_core::domain::input::Input;
use legion_core::{
    AgentEventSink, AgentHost, FsProfileStore, OrgStore, PlatformToolset, ProfileStore,
};
use legion_ides::IdesAgentHost;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

// ============ ⭐ 凭据源装配：dev / release 的差别**只在这一处** ============
//
// ## ⚠️⚠️ 为什么是两个同名函数，而不是一个 `if`（issue #486 的整个重点）
//
// | 写法 | release 二进制里 `FakeAccount` | 能不能绕过 |
// |---|---|---|
// | `if cfg!(dev) { .. } else { .. }` | **还在**（两个分支都编译） | ✅ 能 |
// | `#[cfg(dev)]` / `#[cfg(not(dev))]` 两份 | **不存在**（整块没参与编译） | ❌ 不能 |
//
// 判据：**`cfg!(..)` 是运行期取一个布尔值，`#[cfg(..)]` 是编译期删代码。**
// 要「那个能力在产物里不存在」，只能用后者。
//
// ## ⚠️ 为什么判据是 `dev` 而不是 `debug_assertions`
//
// 2026-11-06 实测：`tauri build --debug` 打出来的包 `dev=false` 但
// `debug_assertions=true`。用 `debug_assertions` 会把「给用户调试的 debug 包」
// 误判成开发态 ⇒ 去读一个在用户机器上不存在的源码路径。
//
// `cfg(dev)` 由 `tauri-build` 设（`tauri-build/src/lib.rs:714` 的
// `cfg_alias("dev", is_dev())`，底层读 tauri crate 传出的 `DEP_TAURI_DEV`），
// 它才真正区分「tauri dev / tauri build --debug / tauri build」。
//
// （tauri 自己在 `tauri/src/lib.rs:360` 也用了 `#[cfg(dev)]` —— 属性位置可用，
//   不是只能用在 `cfg!()` 宏里。）

/// **dev**：两条路 —— `.env` 里有 `DGC_BASE_URL` 就走真账户，没有才是本地模式。
///
/// ⚠️ 这个函数**只在 dev 编译**。release 产物里搜不到它，也就搜不到 `dotenvy`。
///
/// # ⭐ 两条路（issue #580）
///
/// | `.env` 里 | 装配成什么 | 干什么用 |
/// |---|---|---|
/// | 有 `DGC_BASE_URL` | `DgcAccount` | **dev 联调**：发码 / 登录真打到 dev server |
/// | 没有 / 空串 | `FakeAccount` | **本地模式**：读 `IDES_*`，没 dev server 时的唯一活路 |
///
/// 「没有 dev server 也得能跑」是煊 2026-11-14 定的（#486 §三）⇒
/// `DGC_BASE_URL` 是**可选开关**，不是必需配置，**缺了不许报错**。
///
/// ## ⚠️ 顺序不能反：`.env` 不会自己进进程环境
///
/// `DgcAccount::from_env()` 只读 `std::env::var`，**它自己不碰 `.env`**。
/// `.env` → 进程环境的唯一通道是 `FakeAccount::from_file()` 里的
/// `dotenvy::from_path`（`LOAD_ONCE` 保证只跑一次）。
///
/// 实测（2026-11-16）：`.env` 里写了 `DGC_BASE_URL`、不设环境变量，直接跑
/// `cargo run -p legion-ides --example dgc_probe -- whoami` ⇒ 报「没配 DGC_BASE_URL」。
/// 所以下面**必须先构造本地那份**（触发 dotenvy），再去判。
/// **dev**：两条路 —— 配了 `DGC_BASE_URL` 就走真账户（能测登录），
/// 否则从 `providers.toml` 读 custom provider 的凭据。
///
/// # ⚠️⚠️ 这个函数**不再碰 `.env`**（煊 2026-11-16 拍板）
///
/// 以前它调 `FakeAccount::from_file()` —— 那一步**顺带把 `.env` 注进进程环境**。
/// 副作用藏在类型构造里，而且「读哪个文件」被一个叫 account 的类型决定了。
///
/// 现在：
///
/// | 事 | 归谁 |
/// |---|---|
/// | 加载 `.env`（dev 便利，如 `DGC_BASE_URL`） | **`main.rs`**，`#[cfg(dev)]` 门控 |
/// | 凭据从哪来 | `providers.toml`（本函数） |
///
/// `IDES_API_KEY` / `IDES_BASE_URL` / `IDES_MODEL` **全部退役** ——
/// 它们只有「一组」凭据 + 一个全局模型，撑不起多 provider（#487 的起因）。
#[cfg(dev)]
fn build_credential_source(
    data_root: std::path::PathBuf,
) -> Result<Arc<dyn legion_core::CredentialSource>, String> {
    // ① 配了 `DGC_BASE_URL` ⇒ 接真账户，dev 也能测登录。
    //
    // ⚠️ 这一条**先判**：它优先于 providers.toml 里的 custom。
    //    理由：dev 想测登录链路时，用的必须是 dgc 的凭据，
    //    不然「登录成功了但请求发去了 magpie」这种组合根本验不了。
    if let Some(base) = dev_dgc_base_url() {
        eprintln!("[legion] 🔗 dev 连账户服务：{base}");
        let dgc = legion_ides::dgc_account::DgcAccount::from_env().map_err(|e| {
            format!("dev 里 DGC_BASE_URL 已配（{base}），但构造 DgcAccount 失败：{e}")
        })?;
        // ⚠️ **这里不判 `is_signed_in()`** —— 那是 release 的判据（#486）。
        //    dev 第一次测登录时**必然**没登录，提前拦就永远走不到登录页。
        return Ok(Arc::new(dgc));
    }

    // ② 没配 ⇒ 从 providers.toml 读 custom provider 的凭据。
    let prov = legion_ides::ProvidersCredentials::new(&data_root);
    let path = data_root.join("providers.toml");
    if !path.exists() {
        // ⚠️ **一定要吭声**，不能静默：没 providers.toml ⇒ 没 custom provider
        //   ⇒ agent 能建但一发消息就报错，而用户看到的只是「点了没反应」。
        eprintln!(
            "[legion] ⚠️ 没找到 {} —— agent 能建起来，但一发消息会报「没有可用的 provider」。\n\
             [legion]    要用自己的网关：cp 仓库根的 providers.toml.example 到那个位置再改，\n\
             [legion]    或者先登录 dgc（登录后走云端，不需要这个文件）。",
            path.display()
        );
    }
    Ok(Arc::new(prov))
}

/// dev 里配的账户服务地址 —— **空串 / 纯空白算没配**。
///
/// `.env` 里写 `DGC_BASE_URL=`（复制模板忘了填）是常见事故；当成「配了一个空地址」
/// 的话，ureq 会报一个跟真实原因完全无关的错。判据与 `dgc_account::resolve_base_url`
/// 里的 `normalize_base_url` 同源（**别在这儿另写一套**）。
#[cfg(dev)]
fn dev_dgc_base_url() -> Option<String> {
    std::env::var(legion_ides::dgc_account::BASE_URL_ENV)
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
}

/// **release**：只有 dgc 一条路。
///
/// ## ⚠️⚠️ 这里**不再**判 `is_signed_in()`（#609）
///
/// 原来这一段是：
///
/// ```text
/// if !dgc.is_signed_in() { return Err("未登录") }   ← 已删除
/// ```
///
/// 意图是对的（「不登录不能用」要是一条能说清的错误，不是「点了没反应」），
/// **但放错了位置**：
///
/// 这个函数在 `AgentService::new` 里被调，而那是**进程启动那一刻**——
/// 窗口都还没出来。首次安装的用户此刻必然没登录 ⇒ 构造失败 ⇒
/// `main.rs` 把结果钉成 `AgentState::Broken("未登录")`（`.manage()` 是个**不可变值**）
/// ⇒ 用户登录成功后，**没有任何代码去重建它**
/// ⇒ 整条 agent 链全挂，直到重启应用。
///
/// 这就是 #609 的根因。而且它**只在打包版**现形 ——
/// `tauri dev` / `build --debug` 走上面 `#[cfg(dev)]` 那条，压根不判登录。
///
/// ## 修法：把「未登录不能用」从**手段**换回**结果**
///
/// | | 旧（错） | 新 |
/// |---|---|---|
/// | 何时判定 | 构造期（进程启动） | 真正要凭据那一刻（`llm_credentials()`）|
/// | 没登录的后果 | 整个服务 `Broken`，永不恢复 | 这一次调用返错，登录后**下一次就通了** |
/// | 登录之后 | 要重启 | 不用重启 |
///
/// 成立的地基（核过，不是推测）：
///
/// - `DgcAccount::from_env()` 只读 `DGC_BASE_URL`，**不看登录态** ⇒ 没登录也能构造
/// - `load_session()`（`dgc_account.rs:768`）**每次现读文件、不缓存**
///   ⇒ 登录写下的 `session.toml` 下一次调用就能读到，不用重建服务
/// - `access_token()`（`:566`）每次现刷，也没有跨调用缓存
///
/// ⚠️ **#486 的保证一点没动**：它要禁的是「release 里存在 `FakeAccount`
/// 这条路拿凭据」，那条结构上仍然不存在（这段代码里没有任何 `.env` 分支）。
/// 被去掉的只是「构造期必须失败」这个**手段**，
/// 而「未登录不能用」这个**结果**由 `llm_credentials()` 继续保证。
#[cfg(not(dev))]
fn build_credential_source(
    _data_root: std::path::PathBuf,
) -> Result<Arc<dyn legion_core::CredentialSource>, String> {
    use legion_ides::dgc_account::DgcAccount;

    let dgc = DgcAccount::from_env().map_err(|e| {
        // ⚠️ 走到这里有两种可能，错误文案要能区分（用户分不清就是我们的错）：
        //
        // | 可能 | 该谁修 |
        // |---|---|
        // | **构建配置缺失**（打 release 包时没注 `DGC_BASE_URL`） | 我们（CI / 打包脚本） |
        // | **用户环境异常**（路径权限导致读不到） | 用户（但极少见） |
        //
        // 实际几乎总是前者：`DgcAccount::from_env()` 现在会**先**看运行期 env，
        // 没才落到 `option_env!` 焊进二进制的那个值。两个都没有 ⇒ 包本身就打错了。
        //
        // ⇒ 文案必须说「这是构建配置缺失，不是你的操作问题」，否则用户会去
        //    重装、重启、查网络 —— 而真正的修法在打包机上。
        format!(
            "legion 未配置 DGC 服务地址（{e}）。\n\
             这是**构建配置缺失**，不是你的操作问题：\n\
             release 包必须在构建时注入 DGC_BASE_URL（见 dgc_account::resolve_base_url）。"
        )
    })?;

    // ⚠️⚠️ **没登录也构造成功**（#609）。
    //
    // 这是有意为之，不是漏判：判定推到 `llm_credentials()` 那一刻，
    // 这样首次安装的用户「启动 → 登录 → 马上就能用」，不用重启。
    // 理由和地基见上面函数文档。
    //
    //  ⚠️ 日志里要说一声 —— 不然「没登录但服务是 Ready」看着像忘了检查。
    if !dgc.is_signed_in() {
        eprintln!(
            "[legion] agent 服务已就绪，但还没登录 DGC ⇒ 发消息时会报「未登录」。\n\
             [legion]    登录后会自动生效，不用重启。"
        );
    }

    Ok(Arc::new(dgc))
}

/// IPC 事件名 —— **必须跟前端 `contract.ts` 里的字符串一致**。
///
/// ⚠️ 两个地方各写一份是没办法（Rust 和 TS 不共享常量），
/// 但**改了这里必须改那里**。前端那份在 `lib/ipc/contract.ts` 的
/// `EVENT_AGENT_STREAM` 附近，有同样的注释互相指路。
const EVT_AGENT_STREAM: &str = "agent:stream";

/// 把 legion 事件转成 Tauri IPC 事件。
///
/// # 为什么它这么短
///
/// 因为 `AgentEvent` 已经用 `#[serde(tag = "type", rename_all = "camelCase")]`
/// 跟前端的 `AgentStreamEvent` 对齐了 ⇒ **这里不需要任何字段映射**。
///
/// ⚠️ 如果将来发现这里开始出现 `match` + 手工拼 JSON，说明契约层没对齐好，
/// 该回去改 `AgentEvent` 的 serde 注解，而不是在这里补。
struct TauriSink {
    app: AppHandle,
    /// ⭐⭐ **这个出口属于哪个 agent**（2026-11-04 加，issue #156）。
    ///
    /// ## 为什么必须由出口自己记着
    ///
    /// 事件是**汇聚**出来的：所有 agent 都从同一个 Tauri 事件名 `agent:stream`
    /// 冒出来。**汇聚点不补归属，下游就只能猜** —— 而猜错的表现是
    /// 「用户在看 t2，t1 的 `turnStart` 却 append 进了 t2 的消息列表」。
    ///
    /// ## 为什么加在这里，而不是 `AgentEvent`（core 领域事件）
    ///
    /// 判据：**归属是「这条事件从谁的出口出来的」，不是「事件内容」**。
    /// 这个 sink 是**每个 agent 一个实例**（`ensure_created` 里建的）
    /// ⇒ 它自己就知道自己是谁。core 那边一行都不用改。
    /// （同「日志行不用每行写 pid，logger 知道」。）
    agent_id: String,
    /// 这一轮收到几段增量。
    ///
    /// ⚠️ **为什么要数它**：`done` 到达时能回答一个只有日志才能回答的问题 ——
    /// **「字是真的一个字一个字冒的，还是憋到最后一次给完？」**
    ///
    /// 1 段 = 桥接把流式合并了（体验全废，但功能测试会全绿）
    /// 多段 = 真流式
    ///
    /// ⚠️ **计数逻辑本身住在 `legion_core::DeltaCounter`**（2026-10-26 抽出去的）。
    ///    原因：它原来就住在这儿，而 **`src-tauri` 没有测试目录** ⇒
    ///    「读完之后清零」这条语义零断言守着 —— 删掉 `store(0)` 编译一切正常，
    ///    症状是「第二轮 6 段、第三轮 9 段」，**看起来像数据，实际是没清零**。
    ///    ⇒ 壳里只留「拿数 + 打日志」，业务判断一个不留（AGENTS.md §3「壳归壳」）。
    delta_count: legion_core::delta_counter::DeltaCounter,
    /// 这一轮收到几段**思维链**增量。
    ///
    /// ⚠️ **2026-10-26 补：为什么必须单独数它**
    ///
    /// 原来 `ThinkingDelta` 走 `_ => {}`（只转发、不打日志）。
    /// 结果：用户问「agent 有没有思维链，你看看日志」——**从日志上分不出来**：
    ///
    /// | 可能 | 日志长什么样 |
    /// |---|---|
    /// | 模型压根没吐 reasoning | 和不数它时**完全一样** |
    /// | 吐了但事件没转发 | 和不数它时**完全一样** |
    ///
    /// ⇒ **一个「分不出来」的日志比没有日志更坏**：它让人以为查过了。
    ///
    /// 实测（2026-10-26，直接调 DeepSeek 流式接口，各 3 次）：
    ///
    /// | 模型 | reasoning 字符 | 工具调用 |
    /// |---|---|---|
    /// | `deepseek-chat` | **0 / 0 / 0** | ✅ |
    /// | `deepseek-reasoner` | 36 / **0** / 44（不稳） | ✅ |
    /// | `deepseek-v4-pro` | 90 / 23 / 126 | ✅ |
    ///
    /// ⇒ 当年 `.env` 里那句 `IDES_MODEL=deepseek-chat` 就是「看不到思维链」的
    ///   **根因**（不是 UI，不是链路）。
    ///
    /// ⚠️ 2026-11-16 起 `IDES_MODEL` 已退役（#487）—— 模型由 agent 的
    /// `legion.toml`（`model` + `provider`）决定。**这条教训仍然成立**：
    /// 换模型先看它会不会 reasoning。
    reasoning_count: legion_core::delta_counter::DeltaCounter,
    /// 本轮的回复正文缓冲（**只累积 `Delta { text }`，不累积思维链**）。
    ///
    /// 每 agent 一个 sink ⇒ 不串台；`TurnStart` 清空、`Done` take 走，读完即清。
    /// 通知 body 取它的前 [`crate::notification_cmds::BODY_MAX_CHARS`] 字符。
    reply_text: Mutex<String>,
}

impl TauriSink {
    /// 把一条诊断信息写进**日志文件**（`~/.legion/logs/*.jsonl`）。
    ///
    /// # ⚠️ 为什么 `eprintln!` 不够 —— 打包版的 stderr 是 `/dev/null`
    ///
    /// 实测（2026-11-13）：打包版 legion 进程的 `stdout` / `stderr`
    /// 都指向 `/dev/null`。⇒ **只 eprintln 等于什么都没说。**
    ///
    /// # ⚠️⚠️ 为什么 `Error` 事件必须落盘（#640）
    ///
    /// 以前不需要：界面上直接显示 `detail` 原文，就算有交代。
    /// 现在 release 构建要把它换成兜底文案（“发生未知错误…”）——
    /// **那一改就会把用户机器上唯一的副本干掉**。
    ///
    /// 顺序反过来（先砍界面再接日志）= 自断排查链：
    /// 用户报“报错了”，日志里 `grep` 命中 0 次，只能靠“它没出现”反推。
    ///
    /// # ⚠️ 拿不到句柄就静默跳过
    ///
    /// 用 `try_state` 而不是 `state`：**记日志失败不该让发事件崩**。
    /// 现在 `TauriSink` 只在真实 app 里建，但将来单测要能构造它。
    fn log_to_file(&self, level: legion_core::logging::LogLevel, msg: &str) {
        let Some(log) = self.app.try_state::<crate::logging_bridge::AppLog>() else {
            return;
        };
        let Some(session) = self.app.try_state::<crate::logging_bridge::SessionId>() else {
            return;
        };
        crate::logging_bridge::write_log(&log.0, &session.0, level, msg);
    }
}

impl AgentEventSink for TauriSink {
    fn emit(&self, event: AgentEvent) {
        // ⚠️ 只打「第一类事件」的摘要，不打正文（正文已经在前端渲染了，
        //    日志里再来一份既浪费又泄隐私）。这里要能回答的是：
        //    **「事件到底有没有从 runtime 流出来」**
        // ⭐ 是否刚收到 Done —— 通知在这一轮 emit 之后发，避免 borrow 冲突。
        //    （match 用的是 &event，Done 里要读 self.app 发通知，分开做。）
        let mut just_done = false;
        // Done 分支 take 出来的正文，match 之后喂给通知（避开 `&event` 的 borrow）。
        let mut done_reply = String::new();
        match &event {
            AgentEvent::TurnStart { turn_id } => {
                // 新一轮开始：清空上一轮正文，避免没走到 Done 的轮残留串进本轮。
                self.reply_text
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                eprintln!("[agent] → turnStart（{turn_id}）")
            }
            AgentEvent::IterStart { turn_id, iter } => {
                // ⭐ iter 层是 2026-10-26 才接的。打出来才能回答
                //    「一轮里到底跑了几次迭代」—— 那是时间线竖线/圆点的数据来源。
                eprintln!("[agent] → iterStart（{turn_id} iter={iter}）")
            }
            AgentEvent::Done { turn_id, .. } => {
                just_done = true;
                // take 走本轮正文（读完即清，不给下一轮留残留）。
                done_reply =
                    std::mem::take(&mut *self.reply_text.lock().unwrap_or_else(|e| e.into_inner()));
                // ⭐ 增量段数 —— 「真流式 vs 憋到最后」的**现有**证据。
                //
                // ⚠️ 「现有」不是「唯一」：严格判据是「增量分散在 turn 期间
                //    而不是 Done 前一刻全到」，那需要记录相对时刻，
                //    留待 `ides-core#10` 一起做（见 `DeltaCounter` 的文件头）。
                // ⭐ 正文 / 思维链分开报 —— 合起来一个数就答不了
                //    「模型到底有没有思考」（见 `reasoning_count` 的注释）。
                let n = self.delta_count.take();
                let r = self.reasoning_count.take();
                eprintln!(
                    "[agent] → done（{turn_id}，共 {} 段增量：正文 {n} / 思维链 {r}）",
                    n + r
                );
            }
            AgentEvent::Delta { text, .. } => {
                self.delta_count.bump();
                // 累积正文给通知用；通知侧只取前 100 字符，这里留够即可，不无限增长。
                let mut buf = self.reply_text.lock().unwrap_or_else(|e| e.into_inner());
                if buf.chars().count() < crate::notification_cmds::BODY_MAX_CHARS + 20 {
                    buf.push_str(text);
                }
            }
            AgentEvent::ThinkingDelta { .. } => {
                // 只计数，不逐条打日志（每段一行会淹掉真信息），
                // 汇总在 `Done` 里报。
                self.reasoning_count.bump();
            }
            AgentEvent::Error { turn_id, detail } => {
                // ⚠️⚠️ 这一行是 release 构建里**错误原文的唯一落点**（#640）：
                //     界面那边会把 `detail` 换成兜底文案，而 `eprintln!`
                //     在打包版到不了任何地方（stderr = /dev/null）。
                //     两个通道**必须都给**，少一个就是丢证据。
                let msg = format!("[agent] → error（{turn_id}）：{detail}");
                eprintln!("{msg}");
                self.log_to_file(legion_core::logging::LogLevel::Error, &msg);
            }
            // ⚠️ 用 `_ =>` 是**有意**的：这里只是日志摘要，不是契约。
            //    契约由 `legion-core/tests/agent_event_contract.rs` 守，
            //    新变体不进日志不会导致错，只少一条可观测性。
            _ => {}
        }
        // ⚠️ 发不出去只记日志，**不 panic** —— 壳不该因为前端关了而崩。
        if let Err(e) = self
            .app
            .emit(EVT_AGENT_STREAM, &with_owner(&event, &self.agent_id))
        {
            eprintln!("[legion] agent 事件发不出去（前端可能已关）：{e}");
        }
        // ⭐ agent turn 结束系统通知（2026-12-21）：窗口失焦时弹，自带开关。
        //    放在 emit 之后、纯副作用；失败在 notification_cmds 内部静默降级。
        if just_done {
            crate::notification_cmds::notify_done(&self.app, &self.agent_id, &done_reply);
        }
    }
}

/// 给事件补上**归属**（`agentId`），其余字段一个不动。
///
/// ## 为什么是「序列化成 Value 再插一个键」，不是包一层
///
/// 包一层（`{agentId, event:{...}}`）会让前端**每个** `e.type` / `e.turnId`
/// 都要改成 `e.event.xxx` —— 契约形状整体位移，收益为零。
/// 插键则是**纯增量**：老字段一个不改，多一个 `agentId`。
///
/// ## 为什么这不算「壳里写业务」
///
/// 它是**纯格式转换**（同 `TauriSink` 的定位）：输入 `(事件, 归属)`，
/// 输出 IPC 载荷。没有任何 `if 什么情况该怎么办`。
///
/// ⚠️ 抽成独立函数是为了**能单测** —— `src-tauri` 原来没有测试目录，
/// 「序列化形状」这类断言只能靠人肉跑真机（`DeltaCounter` 就是因此被
/// 抽去 `legion-core` 的）。这个函数不依赖 `AppHandle`，可以直接断言。
fn with_owner(event: &AgentEvent, agent_id: &str) -> serde_json::Value {
    let mut v = serde_json::to_value(event).unwrap_or_else(|e| {
        // ⚠️ 到不了（`AgentEvent` 全是字符串 / 整数 / bool，没有 map 键或 NaN）。
        //    真到了也不能吞：宁可让前端拿到缺归属的事件（它会丢弃 + 报错），
        //    也别静默发一个「看起来正常」的空对象。
        eprintln!("[legion] agent 事件序列化失败（不该发生）：{e}");
        serde_json::Value::Null
    });
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "agentId".to_string(),
            serde_json::Value::String(agent_id.to_string()),
        );
    }
    v
}

/// 壳持有的 agent 服务 —— **一个 `IdesAgentHost` + 一张「已 create 过」的表**。
///
/// # ⚠️ 为什么需要这张表
///
/// `AgentHost::create` **不幂等**：同一个 agent 建两次会撞 `memory.redb` 的文件锁
/// （实测报 `Database already open. Cannot acquire lock.`）。
///
/// ⚠️ 但这不是「业务逻辑」—— 它是**生命周期管理**，判据里明确允许的那一类。
/// （区别：「建过就别再建」是生命周期；「这个用户该不该用这个模型」才是业务。）
/// 投递前按需预热的钩子类型：给一个 agent id，幂等地保证它的 host 已建好。
///
/// 放在 legion-ides 的 `HostDeliverer::with_ensurer` 上；真实现由壳注入（它够得到
/// `spec_for` / `ensure_created` / `AppHandle`）。
type DeliveryEnsurer = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

pub struct AgentService {
    host: Arc<IdesAgentHost>,
    /// ⭐ **文档展示口**（2026-11-23）—— 留一份是为了让 `setup` 能给它填窗口句柄。
    ///
    /// ## ⚠️ 为什么住在这里，而不是单独 `.manage()` 一个
    ///
    /// `tauri_state_types.rs` 那条结构性防线按**类型名**校验 managed state，
    /// 而 `Arc<T>` 在它眼里只读到 `Arc`（`type_after` 遇到 `<` 就停）。
    /// 要么把 `"Arc"` 加进白名单（那等于这条防线以后再也拦不住任何 `Arc<..>`），
    /// 要么**不给它新开一个 State** —— 后者对一个纯转手的东西是正确选择。
    doc_presenter: Arc<crate::doc_presenter::TauriDocPresenter>,
    /// ⭐ **todo 改完通知界面**（2026-12-03 阶段三）。
    ///
    /// 住在这里而不是单独 `.manage()`：同 `doc_presenter` 的理由
    /// （`tauri_state_types.rs` 那条防线按类型名校验，`Arc<T>` 在它眼里只剩 `Arc`）。
    todo_notifier: Arc<crate::todo_notifier::TauriTodoNotifier>,
    /// ⭐ **闹钟改完通知界面**（2026-12-08）。同 `todo_notifier` 的理由。
    schedule_notifier: Arc<crate::schedule_notifier::TauriScheduleNotifier>,
    /// ⭐ **装/卸 MCP server 后通知界面刷启动台**（#1691）。同 `todo_notifier` 的理由。
    mcp_notifier: Arc<crate::mcp_notifier::TauriMcpNotifier>,
    /// ⭐ **agent 开浏览器后让界面亮出投屏**（A 方案）。同 `todo_notifier` 的理由。
    browser_notifier: Arc<crate::browser_notifier::TauriBrowserNotifier>,
    /// ⭐ **agent 管理**（2026-12-07）—— 留一份是为了 `setup` 里补 `AppHandle`
    /// （`attach_agent_admin`）。`None` = 这个环境没开这个能力。
    ///
    /// ⚠️ 存**具体类型**而不是 `Arc<dyn AgentAdmin>`：补句柄要调 `attach_app`，
    /// 那是 `TauriAgentAdmin` 自己的方法，dyn 面里没有。
    agent_admin: Option<Arc<crate::agent_admin::TauriAgentAdmin>>,
    /// 已经 `create` 过的 agent id。
    ///
    /// ⚠️ 用 `Mutex` 而不是 `RwLock`：这里的操作是「查一下、没有就建」，
    /// 本来就是串行的（建两次会炸），`RwLock` 反而要处理「升级锁」。
    created: Mutex<HashMap<String, ()>>,
    /// ⭐ **传呼泵的把手**（#817 期 1）。
    ///
    /// 存它**不是**为了「随时能停」，是为了**不被 drop**（见 `new` 里那段
    /// 「为什么必须存起来」）。
    ///
    /// ⚠️ 不新开一个 `State`：`tauri_state_types.rs` 那条结构性防线按类型名
    /// 校验 managed state，而 `Arc<T>` 在它眼里只读到 `Arc` —— 加一个
    /// `Arc<PumpHandle>` 就得往白名单里塞 `Arc`，那等于以后拦不住任何 `Arc<..>`。
    mail_pump: Mutex<Option<legion_ides::mail_pump::PumpHandle>>,
    /// ⭐ **投递前按需预热的钩子槽**（方案 B：总管建人但前端没预热时仍能收传呼）。
    ///
    /// 泵在 `new()` 里起，那时还没有 `AppHandle`、也拿不到 `Arc<Self>`
    /// （service 要等 `new()` 返回才 Arc::new）。所以 deliverer 里的 ensurer
    /// 从这个槽里读真钩子，`setup` 拿到 `Arc<Self>` + `AppHandle` 后填进去
    /// （见 `attach_delivery_ensurer`）。槽空 = 还没填（启动极早期，泵还没投递）
    /// ⇒ 投递报「尚未就绪」，走正常退避，不会静默当成已预热。
    delivery_ensurer: Arc<OnceLock<DeliveryEnsurer>>,
    /// ⭐ **闹钟调度器的把手**（2026-12-08）。
    ///
    /// 跟 `mail_pump` 同一条账：存它**不是为了「随时能停」，是为了不被 drop**
    /// （`RunnerHandle` 的 `Drop` 只立旗子 —— 丢返回值 = 下一拍自己退，
    /// 而表面上一切正常：工具都在、库里有闹钟、**就是永远不响**）。
    ///
    /// ⚠️ 它跟泵**不同命**：泵停了是「信不再被叫醒」（信还在，能恢复）；
    /// 调度器停了是「那个时间点直接过去」（不补偿 ⇒ 永不补回来）。
    schedule_runner: Mutex<Option<legion_ides::schedule_runner::RunnerHandle>>,
    /// ⭐ **微信入站循环的把手**（#1195）。
    ///
    /// 跟 `mail_pump` 同一条账：存它**不是为了「随时能停」，是为了不被 drop**
    /// （`IngressHandle` 的 `Drop` 只立旗子，丢返回值 = 下一轮自己退，而表面
    /// 一切正常）。
    ///
    /// 两个把手**不同命**：泵停了 = 信不再被叫醒（可恢复）；入站停了 = 外部来信
    /// 再也不会进库（丢了就是丢了）—— 所以两个都得存。
    mail_ingress: Mutex<HashMap<String, legion_ides::mail_ingress::IngressHandle>>,
    /// ⭐ **出站循环的把手**（#1206 的第一步）。
    ///
    /// 存的理由跟上面两个一样：`OutboundHandle` 的 `Drop` 只立旗子，
    /// 丢掉返回值 = 线程下一轮醒来就退，而表面上「通道在、信在等、就是没人发」。
    ///
    /// ⚠️ 它跟入站**共用一份 adapter 状态**（`WeixinAdapter::share_state`），
    /// 不共用的话出站看不见入站攒的 `context_token`（回复裸发），
    /// 幂等记录也各一份（重投会真发第二遍）。
    mail_outbound: Mutex<HashMap<String, legion_ides::mail_outbound::OutboundHandle>>,
    /// ⭐⭐ **邮局循环的库句柄**（2026-11-29「绑定后不用重启」；#1229 起多条通道共用）。
    ///
    /// ## 为什么它必须住在 `self` 里
    ///
    /// 装配这些循环要一个库句柄，而原来那份 `ingress_db` 在 `new` 里被
    /// move 掉了。要想**重新**装配一次（`reload_weixin_loops` / MCP 通道的
    /// `sync_mcp_mail_channels`），就得留一份。
    ///
    /// ⚠️ 克隆 `Arc` 不等于「第二个库」—— 底下还是同一个 `Db`。
    ///    真·第二个库会撞 `Database already open. Cannot acquire lock.`
    ///    （`new` 头部那段注释说的就是这个）。
    mail_db: Option<Arc<legion_core::db::Db>>,
    /// 切换绑定的门闩 —— 同一时刻只允许一次 reload。
    ///
    /// ## ⚠️ 为什么非有不可
    ///
    /// reload = 「停两个循环 → join → 重新装配」。没有门闩时两次并发：
    ///
    /// ```text
    /// A: 停 → join 中 ……
    /// B: take 到 None（A 已经拿走了）→ 起了一套新的
    /// A: join 完 → 又起一套            ⇒ 两套循环、两个 adapter、一个游标
    /// ```
    ///
    /// 两套循环同时 poll 同一个游标 = **游标被推两次，中间那批信永久丢失**，
    /// 而日志里两条线各自都是绿的。
    ///
    /// 用 `try_lock` 而不是 `lock`：拿不到就直接告诉调用方「正在切换」，
    /// 让它排队重试 —— 阻塞在这里会让 UI 卡几十秒（`join` 要等一轮长轮询）。
    weixin_reload: Mutex<()>,
    /// ⭐⭐ **MCP 通道的装配账**（#1229）—— channel 名 → 装出它的那个 MCP server id。
    ///
    /// 存下来的理由：收摊时要分得清「这条通道是不是 MCP 装配出来的」—— weixin 那条
    /// 不归这里管（`mail_ingress` 那个 map 里两条通道长得一样）。
    mcp_mail_channels: Mutex<HashMap<String, String>>,
    /// ⭐ **同一个 `McpManager`**（#1229）—— 装配 MCP 通道要 `list()` + probe。
    ///
    /// ⚠️ 必须是 `new()` 传进来的那一个（`Arc::clone`）—— 新造一个就是两批连接、
    ///    两种状态（`AgentService::new` 的文档就写着这条）。
    mcp: Arc<std::sync::Mutex<legion_core::McpManager>>,
}

impl AgentService {
    /// ⭐ **MCP 注册表句柄**（#473 / S2）—— 界面的 enable/disable 要连带 detach 用。
    ///
    /// ## 为什么要暴露它
    ///
    /// `disable` 必须**连带把 agent 手里的 attach 摘掉**，否则：
    ///
    /// ```text
    /// 人关掉了 server
    ///   → 进程停了
    ///   → 但 agent 的 schema 里还有那几个工具（注册表里挂着一条指向死 server 的记录）
    ///   → agent 调它 → 报错
    /// ```
    ///
    /// 那是**假可用** —— 比「不可用」危险：agent 会以为能用，试了才发现不行。
    ///
    /// ⚠️ 返回的是**同一个 Arc**（`Arc::clone`），不是新造的 ——
    /// 造第二个注册表 = 两份状态，界面关了 agent 那边还挂着。
    pub fn mcp_registry(&self) -> Arc<Mutex<legion_ides::mcp_registry::McpRegistry>> {
        self.host.mcp_registry()
    }

    /// # 参数
    ///
    /// `chat_log_db`：聊天记录落盘用哪个库。
    ///
    /// - `Some(db)` ⇒ 每个 agent 建的时候装上落盘 hook（**生产路径**）
    /// - `None` ⇒ 不落盘。**只在两种情况下传 None**：
    ///   库起不来（那 todo 也已经坏了），或者壳里的测试。
    ///
    /// ⚠️ 传 `None` 的后果是**静默丢历史** —— 所以调用方要清楚自己在做什么。
    /// ## ⚠️ `mcp` 是**同一个 Arc**，不是新造的
    ///
    /// 工作台工具的执行通道（[`crate::TauriWorkbenchCaller`]）包的是它。
    /// 如果这里新造一个 `McpManager`，就会出现「命令能列出 server、
    /// agent 调工具却报 NoSuchServer」—— 两个 manager，两批连接。
    /// ## ⚠️ `mcp_dir` 也必须传（issue #175）
    ///
    /// `legion_mcp` 的 `install` / `remove` 要读写 `~/.legion/mcp/*.toml`。
    /// 传进来的必须是**同一个**目录（`roots.mcp()`）—— 自己 `Roots::detect()`
    /// 再算一次也行，但那样「路径只有一个来源」就破了。
    // ⚠️ 参数已经 11 个（clippy 阈值 7）—— **收成结构体是正解**，
    //    但那是一条**独立的**重构（只在 `main.rs` 一处调用，改动全在这两个文件）。
    //    本 PR 是「加 `action=auth`」，按仓库纪律（「结构重构别混进功能 PR」）
    //    不在这里顺手改；新加的参数跟前面几个是同一类东西（装配材料）。
    //    ⚠️ 待办：下次真要动这块，先把这堆参数收成结构体。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chat_log_db: Option<Arc<legion_core::db::Db>>,
        mcp: Arc<std::sync::Mutex<legion_core::McpManager>>,
        mcp_dir: std::path::PathBuf,
        data_root: std::path::PathBuf,
        // ⭐ **界面那边的文档展示口**（2026-11-23）—— `legion_show` 的 HTML 那条路。
        //
        // ⚠️ 由 `main.rs` 造、`setup` 里填窗口句柄（见 `doc_presenter` 的文件头：
        //    为什么是懒绑定）。这里只是**转手给 host**。
        docs: Arc<crate::doc_presenter::TauriDocPresenter>,
        // ⭐ **todo 改完通知界面**（2026-12-03 阶段三）—— 9 条写工具靠它让面板自己刷。
        //
        // ⚠️ 跟 `docs` **完全同构**：由 `main.rs` 造、`setup` 里填窗口句柄、
        //    这里只是转手给 host。漏传的症状是「agent 说它加了一条，
        //    用户开着待办面板就是看不见」——而工具不报错、库也真写进去了。
        todo_notifier: Arc<crate::todo_notifier::TauriTodoNotifier>,
        // ⭐ **闹钟通知口**（2026-12-08）—— 跟 `todo_notifier` **完全同构**。
        //    ⚠️ 漏传的症状：agent 建了一个闹钟，用户开着面板就是看不见 ——
        //    而工具不报错、库也真写进去了。
        schedule_notifier: Arc<crate::schedule_notifier::TauriScheduleNotifier>,
        // ⭐ **MCP 清单通知口**（#1691）—— 跟 `todo_notifier` 完全同构。
        //    漏传的症状：agent 装完 MCP，用户开着的右栏启动台不出现新入口。
        mcp_notifier: Arc<crate::mcp_notifier::TauriMcpNotifier>,
        // ⭐ **浏览器开屏通知口**（A 方案）—— 跟 `todo_notifier` 完全同构。
        browser_notifier: Arc<crate::browser_notifier::TauriBrowserNotifier>,
        // ⭐⭐ **skill 架子**（2026-11-26 重构）—— 三个根（主根/内置/生态）的
        // **唯一真相源**，由 `main.rs` 构造一次。
        //
        // ⚠️ 为什么不在这里算：内置根在 `resource_dir()` 里，而那是
        //    tauri 的概念（`legion-core` 不许 import tauri）；而生态根虽然
        //    core 能算（`agents_skills_root`），但一旦在这里算就又变成
        //    「两个地方各拼一次」。壳里构造一次，这里和 `/` 面板都用它。
        skill_shelf: legion_core::skill_shelf::SkillShelf,
        // ⭐ **agent 管理**（2026-12-07）—— 建 / 改 / 移除伙伴的工具侧出口。
        //
        // ⚠️ 跟 `docs` / `todo_notifier` **同构**：由 `main.rs` 造（那时还拿不到
        //    `AppHandle`，所以句柄是 `OnceLock`、`setup` 里补）、这里只是**转手给 host**。
        // ⚠️ 传 `None` ⇒ 所有 agent 的工具面里都**没有** `legion_agent_*` 四条。
        agent_admin: Option<Arc<crate::agent_admin::TauriAgentAdmin>>,
        // ⭐⭐ **MCP OAuth 发起口**（#1615）—— `legion_mcp action=auth` 要的那两样：
        //    进程里**唯一那个** `AuthCoordinator`（跟壳里 `mcp_begin_auth` / `PlatformState.auth` 同一份）
        //    + 用系统默认浏览器打开授权地址。
        //    ⚠️ 漏传 ⇒ `action=auth` 如实回「这个环境不支持 auth」（不静默成功）。
        mcp_auth: Arc<legion_ides::mcp_manager_tool::McpAuthDeps>,
    ) -> Result<Self, String> {
        // ⭐ 凭据源由 [`build_credential_source`] 按**编译期**决定 —— 看那个函数的文档。
        //
        // ⚠️ 2026-11-16 之后这个名字更彻底地消失了：`FakeAccount` 整个类型
        //    已经不存在（它原来既读 `.env` 又当凭据源，两件事都搬走了）。
        //
        //    #486 的审计判据因此变成更直接的一条：
        //    **release 产物里搜不到 `"IDES_API_KEY"` 这个字符串**
        //    （以前是「搜不到 `FakeAccount`」，那是个中间人的名字；
        //      现在直接查那个环境变量本身，不再依赖谁实现它）。
        //
        // ## ⭐ 传进来的是 **data 根**，不是 `.env` 路径
        //
        // 凭据来自 `<data>/providers.toml`（+ `secrets/` 下的真值）。
        // `.env` 的加载归 `main.rs`，跟这里无关。
        // ⚠️ `data_root` 紧接着就被 move 进 `build_credential_source` 了 ——
        //    skills 根必须在它之前算好。
        //
        // ⭐ skill 根（以及内置/生态根）**不在这里算** —— 见参数 `skill_shelf` 的注释。
        //    以前这里调 `skills_root_in(&data_root)`，靠注释提醒「另一个消费者在
        //    `skill_cmds` 里也得改」—— 加第三个根时发现那是四处拼接，
        //    现在是 `legion_core::skill_shelf` 一处。
        // ⭐ **语言偏好**（#859）—— 要的也是 data 根（`preferences.json` 就在那一层）。
        //
        // ⚠️ 必须在 `build_credential_source(data_root)` **之前**拿走 ——
        //    那一行是 move，之后 `data_root` 就没了（同上面 skills 根那条注释）。
        //    走 `clone()` 而不是另一个 `*_in`：**根的布局还是只认 `paths.rs`**，
        //    这里只是「同一个根、第二个用途」。
        let preferences_root = data_root.clone();
        // ⭐ **用户在场阈值**（#155）—— 在 `preferences_root` 被 move 进
        //    `with_preferences_root` 之前先读出来。
        //
        // ⚠️ 读失败 / 没这个键 ⇒ `None` ⇒ 用 `DEFAULT_IDLE_THRESHOLD_SECS`（600）。
        //    三种情况（文件不存在 / 老版本没这键 / JSON 坏了）后果一样：
        //    用默认值 —— 这不是错误，是「用户没改过」。
        //
        // ⚠️ 不在每个 sensor 读的时候现读文件：那是一次磁盘 IO，
        //    sensor 契约写着「不许阻塞太久」。
        let idle_threshold_secs = legion_core::preferences::load(&preferences_root)
            .ok()
            .flatten()
            .and_then(|p| p.user_idle_threshold_secs);
        let account = build_credential_source(data_root)?;

        // ⚠️ caller 要**造一份、用两处**（执行通道 + 挂载源），所以先绑出来。
        //    直接 `Arc::new(...)` 内联会让 `mcp` 被 move 走、第二处拿不到。
        let caller: Arc<dyn legion_core::WorkbenchCaller> = Arc::new(crate::TauriWorkbenchCaller {
            mcp: Arc::clone(&mcp),
        });

        // ⚠️ 先造出来再挂 source —— 因为 `ManagerMountSource` 需要
        //    **注册表句柄**（TTL 续期要用，见 #314 批 3），而注册表住在 host 里面。
        //    链式一行写不出来（造完才有 host）。
        let host = IdesAgentHost::new(account).map_err(|e| format!("agent 适配器起不来：{e}"))?;
        let mcp_registry = host.mcp_registry();

        let host = host
            // ⭐ 工作台工具的执行通道（2026-11-02）
            //
            // ⚠️ 必须在 `create` 之前装 —— 工具集是建 agent 那一刻装好的，
            //    晚装不会追溯已有 agent。
            .with_workbench_caller(Arc::clone(&caller))
            // ⭐ **MCP 工具从哪来**（2026-11-02，turn 边界热拔插）
            //
            // ⚠️⚠️ **漏掉这一行 = hook 根本装不上**，整个热拔插静默失效：
            //    `mount_source = None` ⇒ `refresh_spec = None` ⇒ 不装 hook
            //    ⇒ 注册表记了也没人用 ⇒ 「打开了工作台，agent 还是看不见工具」。
            //
            //    我第一版就漏了这行，慢通道实测才发现（t1 说 schema 里没有
            //    stopwatch）。**接线断了不会报错，只会静默不生效** ——
            //    这条和 docs 里「假的绿灯比红灯危险」是同一类。
            //
            // ⚠️ `registry` 也要传（#314 批 3）：不传 ⇒ 工具被调了也不续期
            //    ⇒ attach 会在 2 小时后**无缘无故**消失，而 agent 明明一直在用。
            .with_mount_source(Arc::new(
                legion_ides::workbench_refresh::ManagerMountSource {
                    manager: Arc::clone(&mcp),
                    caller: Arc::clone(&caller),
                    registry: Arc::clone(&mcp_registry),
                },
            ))
            // ⭐ **HUD 的 MCP 清单**（issue #173）
            //
            // ⚠️ 传的是**同一个** `mcp`（跟上面 `ManagerMountSource` 里那份同源）——
            //    一个是执行通道、一个是只读查询，两个口子各拿各的。
            //
            // ⚠️ 漏掉这一行 ⇒ agent 的 HUD 里永远没有 `mcp:` 行，
            //    它不知道自己挂了哪些 MCP，也不报错（坑⑦ 同一类）。
            //    `install_sensing` 会 warn，但那条 warn 在日志里很容易被淹。
            // ⚠️ manager 和 dir **一起传**（缺一个 = agent 装不了 MCP，且不报错）
            .with_mcp(Arc::clone(&mcp), mcp_dir)
            // ⭐⭐ **`legion_mcp action=auth`**（#1615）—— 跟 `with_mcp` 同一处接线：
            //    进程里那唯一一个 `AuthCoordinator` + 壳的 opener。
            //    ⚠️ 漏掉这一行 ⇒ `action=auth` 如实回「这个环境不支持 auth」（不静默成功）。
            .with_mcp_auth(Arc::clone(&mcp_auth))
            // ⭐⭐ **同事名册**（#354）—— 「有哪些 agent」。
            //
            // ⚠️ 漏掉这一行 ⇒ agent 的 HUD 里永远没有 `agents:` 行，
            //    它不知道自己有几个同事（多 agent 场景下这是真的功能缺失）。
            //    **不报错，静默不生效** —— 跟上面 with_mcp 那一行同一类坑。
            //
            // ⚠️ 每次 `list()` 现扫磁盘，不缓存 —— 理由见
            //    `FsAgentRoster` 的注释（便宜的事实就现查，别引入会漏的缓存）。
            .with_agent_roster({
                let profiles_root = legion_core::default_profiles_root();
                // org.toml 住在 `~/.legion/` 下（profiles 的**上一层**）——
                // 因为它是「楼」层面的东西，不是某个房间的（#360）。
                let org_path = legion_core::default_org_toml_path();
                Arc::new(legion_ides::sensing_sources::FsAgentRoster::new(
                    move || FsProfileStore::new(profiles_root.clone()).list(),
                    move || legion_core::fs_org_store::FsOrgStore::new(org_path.clone()).read(),
                )) as Arc<dyn legion_core::sensing::AgentRoster>
            })
            // ⭐⭐ **skills 清单**（#765）—— 「装了哪些工具书」。
            //
            // ⚠️ 漏掉这一行 ⇒ 感知块里没有 `skills（43 本…）` 那段，
            //    agent 不知道有工具书可读，也不会去 `read`。**不报错**。
            //    （`install_sensing` 会 warn，但那条 warn 在日志里很容易被淹。）
            .with_skill_shelf(skill_shelf.clone())
            // ⭐ **语言偏好**（#859）—— 告诉 agent「用户的界面语言」。
            //
            // ⚠️ 漏掉这一行 ⇒ 感知块里没有 `language_fallback` 行，
            //    agent 不知道用户说什么语言（可能对着一屏幕中文回英文）。**不报错**。
            //    （`install_sensing` 会 warn，但那条 warn 在日志里很容易被淹。）
            .with_preferences_root(preferences_root)
            // ⭐ **文档展示口**（2026-11-23）—— HTML 报告 → 右栏的文档 app。
            //
            // ⚠️ 漏掉这一行 ⇒ `legion_show({path:"x.html"})` 只会返回一句
            //    「这个环境没有界面」，用户那边**什么都没看见**。
            //    工具不会撒谎（它如实说了），但功能是断的 —— 跟 `with_mcp` 同一类坑。
            // ⚠️ 这里转成 trait object 交给 host；`docs` 本身留一份在 Service 上
            //    （`setup` 要拿它填窗口句柄）。
            .with_document_presenter(
                Arc::clone(&docs) as Arc<dyn legion_core::document::DocPresenter>
            )
            // ⭐ **todo 改完通知界面**（2026-12-03 阶段三）。
            //
            // ⚠️ 漏掉这一行 ⇒ 9 条写工具**全部正常工作、一条事件不发**：
            //    agent 觉得成了、库也真写了，而用户开着面板看到的是旧数据，
            //    而且面板不会自己刷（只在 `onMount` 里刷一次）。
            .with_todo_notifier(
                Arc::clone(&todo_notifier) as Arc<dyn legion_ides::todo_tool::TodoNotifier>
            )
            // ⭐ 闹钟那四条写工具（2026-12-08）—— 同一句、同一个缺口。
            //
            // ⚠️ 漏掉这一行 ⇒ `legion_schedule_create/update/delete` 全部正常工作、
            //    一条事件不发：agent 觉得成了、库也真写了，而用户开着闹钟面板看到的是旧数据，
            //    而且面板不会自己刷（只在 `onMount` 里刷一次）。
            .with_schedule_notify(Arc::clone(&schedule_notifier)
                as Arc<dyn legion_ides::schedule_tool::ScheduleNotifier>)
            // ⭐ MCP 装/卸后通知界面刷启动台（#1691）—— 同一句、同一个缺口。
            //
            // ⚠️ 漏掉这一行 ⇒ `legion_mcp install/remove` 照旧成功、配置照旧落盘，
            //    只是用户开着的右栏启动台不出现新入口。
            .with_mcp_notifier(Arc::clone(&mcp_notifier)
                as Arc<dyn legion_ides::mcp_manager_tool::McpChangedNotifier>)
            // ⭐ agent 开浏览器后让界面亮出投屏口（A 方案）。
            //    漏掉这一行 ⇒ 浏览器照开、agent 照旧成功，只是右栏不亮 —— 用户看不到它。
            .with_browser_notifier(Arc::clone(&browser_notifier)
                as Arc<dyn legion_ides::browser_tool_ex::BrowserOpenNotifier>);

        // ⭐⭐ **生态架**（#4）`~/.agents/skills` —— **不在这里拼**。
        //
        // 它已经在 `skill_shelf` 里了（`SkillShelf::from_home` 会去问
        // `agents_skills_root()`，取不到家目录就不加那个槽）。
        // 以前这一整段 match 自己和上面那行 `with_skills_root` 组成了一个
        // 「两个根」的形状，而 `/` 面板另有一份；加内置根时发现是四处。
        // ⭐ 同一个 Db 实例（不是新开连接）—— 见 `main.rs` 的 `TodoDb::arc()`。
        //
        // ⚠️ 先留一份 `Arc`：下面那个 `match` 会把 `chat_log_db` move 走，
        //    而传呼泵要的是**同一个库**（信就存在这里）。
        let mail_db = chat_log_db.clone();
        // ⚠️ 入站要**另一个**句柄：下面 `match mail_db` 会把上面那个 move 给泵。
        let ingress_db = mail_db.clone();
        // ⚠️ 再来一个：`ingress_db` 紧接着会被 move 进 `start_weixin_loops`，
        //    而「绑定后不用重启」要能**再装配一次** —— 那份得留在 `self` 里。
        let loops_db = ingress_db.clone();
        let host = match chat_log_db {
            Some(db) => host.with_chat_log(db),
            None => {
                // ⚠️ 不静默：库起不来时用户会看到「历史一直空的」，
                //    这里留一条证据，排查时能对上。
                eprintln!("[legion] 聊天记录不会落盘（持久化层不可用）");
                host
            }
        };
        // ⭐ **agent 管理**（2026-12-07）—— 工具侧的创建 / 修改 / 移除。
        //
        // ⚠️ 必须在 `create` 之前装：工具集是建 agent 那一刻装配的。
        //    「谁能管伙伴」= 这里给不给 —— 结构上够不到，不是执行体里判。
        let host = match agent_admin.as_ref() {
            Some(admin) => host.with_agent_admin(admin.clone()),
            None => host,
        };
        // ⭐ 把启动时读到的阈值灌进内存（#155）—— 在 `Arc::new` 之前，
        //    因为 `set_user_idle_threshold` 要 `&self`（Arc 之后也能调，
        //    但这里改了之后没有别的读者，早调少一次疑问）。
        if let Some(secs) = idle_threshold_secs {
            host.set_user_idle_threshold(secs);
        }
        let host = Arc::new(host);

        // ⭐ **后台任务结束的投递口**（issue #495 阶段 ④）
        //
        // ## ⚠️ 为什么在这里装
        //
        // 因为这里是**唯一**造 host 的地方，而投递口要的正是 host 里那份
        // `Arc<Mutex<HashMap<..>>>`。早装拿不到 host，晚装则晚于第一批 agent。
        //
        // ## ⚠️ 为什么装完就不用再管
        //
        // `set_notifier` 顺带起轮询线程（见 `processes::notify` 的模块文档）——
        // **先装、后用** 是它唯一要求的顺序，而装配完再开张天然满足。
        //
        // ⚠️ 建多个 host 时后一个会覆盖前一个的投递口。当前只造一个
        //    （AppState 起一次），真要支持多 host 得改成按 host 分发。
        legion_core::processes::set_notifier(host.process_notifier());

        // ⭐ **传呼泵**（#817 期 1）—— 壳只调这一行
        //
        // 循环、策略、退避、冷却全在 `legion_ides::mail_pump`；这里只负责
        // 「造好 host 之后起一次」和「退出前 stop」。
        //
        // ## ⚠️ 为什么必须**存起来**
        //
        // `PumpHandle` 的 `Drop` 只立旗子不 join —— 所以
        // `start_mail_pump(..);` 这样丢掉返回值就等于**泵在 100 ms 内自己退**，
        // 而表面上一切正常：工具在、信在排队、就是没人来叫。
        // 存进 `self` 就没人能把它 drop 掉。
        //
        // ## ⚠️ 没有库时**不起泵，并且说出来**
        //
        // 信存在库里。库起不来时 `send_msg` 本身就调不通（表都没有），
        // 所以「不起泵」不是降级，是本来就无意义 —— 但也不能静默：
        // 将来有人从日志里找「为什么没人被叫醒」，应当能对上这一行。
        // ⭐ **闹钟调度器**（2026-12-08）—— 壳只调这一行
        //
        // 循环、区间截断（不补偿）、去重、组信全在
        // `legion_ides::schedule_runner`；这里只负责「起一次」和「退出前 stop」。
        //
        // ⚠️ 用**独立**的库句柄：下面 `match mail_db` 会把那个 `Arc` move 给泵。
        let schedule_runner = match mail_db.clone() {
            Some(db) => Some(legion_ides::schedule_runner::start_schedule_runner(db)),
            None => {
                // 闹钟存在库里。库起不来时 `legion_schedule_*` 本身就调不通，
                // 所以「不起」不是降级，是本来就无意义 —— 但留一条痕。
                eprintln!("[legion] 闹钟调度器没起（没有持久化库，闹钟无处可存）");
                None
            }
        };

        // ⭐ **投递前按需预热的钩子槽**（方案 B）。
        //
        // 泵在这里起，但还没有 AppHandle、也拿不到 Arc<Self> —— 真钩子要等 setup
        // 才能造（见 `attach_delivery_ensurer`）。所以 deliverer 拿到的闭包从这个槽
        // 延迟读真钩子；槽空只有一种可能：setup 还没跑完，此时泵真收到信也该
        // 退避等下一次，而不是静默当成预热好了。
        let delivery_ensurer: Arc<OnceLock<DeliveryEnsurer>> = Arc::new(OnceLock::new());
        let slot_for_deliverer = Arc::clone(&delivery_ensurer);
        let from_slot: DeliveryEnsurer = Arc::new(move |id: &str| {
            let real = slot_for_deliverer
                .get()
                .ok_or_else(|| format!("投递前预热钩子尚未就绪（setup 未完成），agent={id}"))?;
            real(id)
        });

        let mail_pump = match mail_db {
            // ⚠️ 第三参是 host 的偏好根（不是 `None`）：传 `None` 的话
            //    用户改了「消息附件缓存超时清理」永远不生效，而**所有测试照样绿**
            //    （测试路径本来就不现读）。判据 10 的源码针钉的就是这一行。
            Some(db) => Some(legion_ides::mail_pump::start_mail_pump(
                db,
                host.mail_deliverer().with_ensurer(from_slot),
                host.preferences_root().cloned(),
            )),
            None => {
                eprintln!("[legion] 传呼泵没起（没有持久化库，信无处可存）");
                None
            }
        };

        // ⭐⭐ **微信 iLink 入站**（#1195）—— `poll_into` 的**第一个生产调用点**
        //
        // ## 在这之前是什么样子
        //
        // 邮局有入海口（`poll_into`）、有冒名闸门、有翻译层，全都有测试 ——
        // 而 `git grep poll_into crates/legion-mail/src/` 在生产代码里只找到它
        // 自己的定义。⇒「微信上来一封信」这件事在真环境里一次都没发生过。
        //
        // ## 为什么是**另一个线程**
        //
        // `poll()` 一轮阻塞到长轮询返回（iLink 实测 18.2 秒，SDK 内层超时
        // 45 秒）。并进泵的 2 秒节拍 = 每一轮投递被卡 18 秒。
        // 两个循环、两条线程、两个节拍 —— 判据写在 `mail_ingress` 模块头。
        //
        // ⚠️ 必须用**另一个**库句柄：上面那个 `match mail_db` 已经把 `Arc`
        //    move 给泵了。传错库不报错，只会每 19 秒安静地拉到 0 条
        //    （信落到泵看不见的那一边）。
        // ⚠️ 按 channel 分行（#1229）：一条通道一个入站/出站把手。
        //    以前是 `Option<...>` 单槽 —— weixin 一个人就占满了；加第二条通道（MCP 通道）
        //    时必须按名字分开，否则后来的人会把前一个静默顶掉（丢掉返回值 = 线程自己退）。
        let mut mail_ingress: HashMap<String, legion_ides::mail_ingress::IngressHandle> =
            HashMap::new();
        let mut mail_outbound: HashMap<String, legion_ides::mail_outbound::OutboundHandle> =
            HashMap::new();
        match ingress_db {
            // ⚠️ `Ok(None)` 是「没有任何伙伴登录过微信」—— **正常状态**，不是错误。
            //    和 `Err` 分开是本单的关键：不分开的话，用户点「断开」之后那次
            //    热重载会报一个臭长的假错误（"还没有任何伙伴登录过微信"）。
            Some(db) => match start_weixin_loops(db) {
                Ok(Some((_owner, i, o))) => {
                    mail_ingress.insert(i.channel().to_string(), i);
                    mail_outbound.insert(o.channel().to_string(), o);
                }
                Ok(None) => {}
                Err(why) => eprintln!("[legion] 微信没起：{why}"),
            },
            None => {
                eprintln!("[legion] 微信入站没起（没有持久化库，信无处可存）");
            }
        }

        Ok(Self {
            host,
            doc_presenter: docs,
            todo_notifier,
            schedule_notifier,
            mcp_notifier,
            browser_notifier,
            agent_admin,
            created: Mutex::new(HashMap::new()),
            mail_pump: Mutex::new(mail_pump),
            delivery_ensurer,
            schedule_runner: Mutex::new(schedule_runner),
            mail_ingress: Mutex::new(mail_ingress),
            mail_outbound: Mutex::new(mail_outbound),
            mail_db: loops_db,
            weixin_reload: Mutex::new(()),
            mcp_mail_channels: Mutex::new(HashMap::new()),
            mcp,
        })
    }

    /// 停传呼泵（应用退出时调）。
    ///
    /// ⚠️ 不用 `Drop` 承担：`Drop` 里 join 会让「谁关了泵」变成隐式语义
    /// （库内部 drop 一个临时值 = 泵悄悄停了，没人知道）——
    /// 跟 `legion_mail::pump` 里那条纪律一致。
    ///
    /// 幂等：停两次不 panic；泵没起（没有库）时调也无害。
    pub fn stop_mail_pump(&self) {
        let taken = {
            let mut guard = self.mail_pump.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(mut handle) = taken {
            handle.stop();
            // ⚠️ 这里**不打印** —— 壳里没接 `tracing` 宏（`logging_bridge`
            //    只往外转 legion-core 的桥），而「泵停了」是正常退出路径，
            //    不是异常证据。真要排「为什么没人被叫醒」，`stop_mail_pump`
            //    是唯一调用点，看调用点就能对上。
        }
    }

    /// 停闹钟调度器（应用退出时调）。
    ///
    /// ## ⚠️ 为什么它比停泵**更早**
    ///
    /// 调度器是**新信的来源**（到点落一封 [闹钟] 信），泵只是投递那封。
    /// 跟「先关水龙头再放水」同一条：泵停了、调度器还在拍，
    /// 下一拍落的信就永远没人投 —— 攒在库里，下次启动时已是过期点。
    ///
    /// ## ⚠️ 它跟泵**不同命**（说清代价）
    ///
    /// | 停了谁 | 后果 | 可恢复吗 |
    /// |---|---|---|
    /// | 泵 | 信不再被叫醒（信还在库里） | ✅ 下次启动接着投 |
    /// | 调度器 | **那个时间点直接过去** | ❌ 不补偿 ⇒ 永不补回来 |
    ///
    /// ⇒ 正常退出时这一下是**应该的**（legion 都没了，还能叫醒谁），
    /// 但要排「为什么那次闹钟没响」时，先看退出时间对不对得上。
    ///
    /// 幂等：停两次不 panic；没起（没有库）时调也无害。
    pub fn stop_schedule_runner(&self) {
        let taken = {
            let mut guard = self
                .schedule_runner
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(mut handle) = taken {
            handle.stop();
        }
    }

    /// 停微信入站循环（应用退出时调）。
    ///
    /// ## ⚠️ 为什么在 `drain` **之前**停，而且比停泵更早
    ///
    /// 入站是**新风信的唯一来源**。不停就 drain 的话：drain 看到「没人忙」
    /// 放行 → 入站这一轮正好落下一封 → 泵把它投出去 → `exit(0)` 砍断那一轮。
    /// 跟停泵是同一条「先关水龙头再放水」的理由。
    ///
    /// 两个都要停，而且入站先停（它是上游：泵只能投已经有信）。
    ///
    /// ## ⚠️ 它**不会等**那一轮长轮询跑完
    ///
    /// `IngressHandle::stop()` 只立旗子（理由：`poll()` 可能卡 45 秒，
    /// 关闭应用不能等那么久），所以最坏情况下线程还活一个 `poll()` 周期——
    /// 它**不会再拉新的一轮**，进程退出时被 OS 收走。
    /// 这跟 `stop_mail_pump` 不同（那个 join 一下也就是 100 ms 量级）。
    ///
    /// 幂等：停两次不 panic；没起也无害。
    pub fn stop_mail_ingress(&self) {
        let taken: Vec<_> = {
            let mut guard = self.mail_ingress.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain().map(|(_, h)| h).collect()
        };
        for mut handle in taken {
            handle.stop();
        }
    }

    /// 停微信**出站**循环（应用退出时调）。
    ///
    /// ## 为什么它排在入站之后、泵之前
    ///
    /// ```text
    /// 入站（上游：新信从这来）  → 出站（把手里的发出去）  → 泵（投给 agent）
    /// ```
    ///
    /// 先停入站：不再有新信进来。
    /// 再停出站：它手上那一封跑完就退，**不会**因为进程被砍而发一半。
    /// 最后停泵：agent 那边的投递收尾。
    ///
    /// ## ⚠️ 它也不会等
    ///
    /// 跟入站同一条账：`stop()` 只立旗子。最坏情况是线程正在一次
    /// `send_message` 的网络往返里，进程退出时被 OS 收走 ——
    /// 而那封信会停在 `queued`，下次启动照常发（账没记上就不会丢）。
    ///
    /// 幂等：停两次不 panic；没起也无害。
    pub fn stop_mail_outbound(&self) {
        let taken: Vec<_> = {
            let mut guard = self.mail_outbound.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain().map(|(_, h)| h).collect()
        };
        for mut handle in taken {
            handle.stop();
        }
    }

    /// ⭐⭐ **换绑之后热生效**（2026-11-29）—— 把旧循环停干净，再装配一套新的。
    ///
    /// 返回「现在绑给谁、在跑」：
    ///
    /// | 返回 | 含义 |
    /// |---|---|
    /// | `Ok(Some(owner))` | 循环已重新起来，来信投给 `owner` |
    /// | `Ok(None)` | 一个也没绑 —— 循环已停，这是正常状态（用户点了「断开」）|
    /// | `Err(why)` | 真弄不成（多个 token / 读不了 / adapter 建不起来）|
    ///
    /// # ⚠️⚠️ 地基：**先 `join` 再起，不能只 `stop`**
    ///
    /// `IngressHandle::stop()` 只立旗子（它里面可能还卡着一轮 18–45 秒的长轮询）。
    /// 「stop 完立刻 start」看着快，实际是：
    ///
    /// ```text
    /// 旧线程：……还在 poll（拿旧 token）
    /// 新线程：已经开始 poll（拿新 token）
    ///        ⇒ 两个 adapter 抢同一个游标；推两次 —— 中间那批信永久丢
    /// ```
    ///
    /// 而丢消息这件事**不会有任何报错**：两条线各自都是绿的。
    /// 所以我们宁愿多等一轮（就是join 的钱），换「起之前旧的一定死透了」。
    ///
    /// # ⚠️ 这是**阻塞**的，最长一个 `poll()` 周期（实测 18 秒，内层超时 45 秒）
    ///
    /// **不要在 IPC 命令里直接调**（那会把 tokio worker 摁住）。
    /// 所有生产调用点都是「后台线程 + 完成后 emit 事件」。
    ///
    /// # ⚠️ 不摘域名路由登记（**只限切换期间**）
    ///
    /// 切换期间 `register_domain_route("im.wechat", "weixin")` **留着**。
    /// 理由是它是「这个域名归 weixin 通道」的身份声明，不是「此刻有人能投」的
    /// 在线状态。摘掉的话，切换那几十秒里 `send_msg` 会直接报「通道没装」——
    /// 而信其实只是没来得及发。留着的话，信落 `queued`，新循环起来自己发。
    ///
    /// ## ⚠️⚠️ 但**最终没人起**时必须摘（2026-11-29 自查补）
    ///
    /// 「切换期间留着」和「切换完了没人投还留着」是两件事，后果差很远：
    ///
    /// ```text
    /// 留着但没人投：
    ///   send_msg → 闸放行 → 落库 queued → 永远没人发
    ///   （日志一个字都没有 —— 就是 `outbound.rs` 自己属的那一格 #1206）
    ///
    /// 摘掉：
    ///   send_msg → 「通道 "weixin" 没装」—— 立刻就看得见
    /// ```
    ///
    /// 所以下面 `Ok(None)`（一个也没绑）和 `Err`（弄不成）两条路都要
    /// `unregister_domain_route`。分界线是**「本进程里到底有没有一个 adapter
    /// 在投这个域名」** —— 没有就得 fail-closed。
    pub fn reload_weixin_loops(&self) -> Result<Option<String>, String> {
        // ① 门闩：同时只允许一次。拿不到就说清楚，不阻塞。
        let _gate = self
            .weixin_reload
            .try_lock()
            .map_err(|_| "微信正在切换绑定，稍等一下再试".to_string())?;

        let Some(db) = self.mail_db.clone() else {
            return Err("没有持久化库，微信循环起不来".to_string());
        };

        // ② 先**全部立旗子**，再**逐个 join**。
        //
        // 顺序有讲究：先 stop 两个（两个线程都能尽快看到旗子），
        // 再 join。反过来的话，等入站 join 完才去叫出站，白等一轮。
        //
        // ⚠️ 锁只在 take 那一瞬持有 —— join 可能几十秒，持锁会把
        //    退出路径的 `stop_mail_ingress` 一起卡住。
        let (mut ingress, mut outbound) = {
            let i = self
                .mail_ingress
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(legion_mail::Channel::WEIXIN);
            let o = self
                .mail_outbound
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(legion_mail::Channel::WEIXIN);
            (i, o)
        };
        if let Some(h) = ingress.as_mut() {
            h.stop();
        }
        if let Some(h) = outbound.as_mut() {
            h.stop();
        }
        if let Some(mut h) = ingress {
            h.join();
        }
        if let Some(mut h) = outbound {
            h.join();
        }

        // ③ 重新装配。现读盘、现建 adapter —— 拿到的就是刚写下去的那把 token。
        //
        // ⚠️ `?` 出去时两个把手已经是 `None` 了，这是对的：失败就该没循环在跑，
        //    而不是把旧的那个偷偷放回去（旧的那把 token 已经被顶掉了）。
        //
        // ⚠️ 但**失败必须连路由登记一起摘** —— 否则就是「闸放行、信落库、
        //    永远没人发」。见上面那段文档的对照表。
        let started = match start_weixin_loops(db) {
            Ok(v) => v,
            Err(why) => {
                settle_weixin_route(false);
                return Err(why);
            }
        };
        match started {
            Some((owner, i, o)) => {
                self.mail_ingress
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(i.channel().to_string(), i);
                self.mail_outbound
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(o.channel().to_string(), o);
                Ok(Some(owner))
            }
            None => {
                // 「一个也没绑」—— 正常，但**确实没人投这个域名了**。
                settle_weixin_route(false);
                Ok(None)
            }
        }
    }

    /// ⭐⭐ **MCP 通道的装配 / 收摊**（#1229）—— 幂等 reconcile。
    ///
    /// ## 什么时候调
    ///
    /// - legion 启动：MCP `start_all` 跑完之后（server 是**后台线程**异步起的，
    ///   `AgentService::new` 那一刻它们大概率还没 Ready）
    /// - MCP 清单变了：装 / 卸 / 开关 / 认证 —— 都经过 `change_events::mcp_changed`
    ///
    /// ## ⚠️ 调用方必须已经在**后台线程**里
    ///
    /// probe 是一次 `mail_status` 的同步调用（`call_tool_shared`，最长 120 秒），
    /// 压在 IPC 线程上 = 卡界面。两个调用点都是 `spawn_blocking`。
    ///
    /// ## 它干什么
    ///
    /// ```text
    /// McpManager::list() → judge_servers（纯函数：哪个不像通道 / 公共装 ⇒ 拒）
    ///   候选 → McpAdapter::probe（mail_status）→ channel 名
    ///   撞名 → pick_unique_claims（撞的两个都拒）
    ///   没撞 → 起 ingress + outbound 两条循环 → register_domain_route("<channel>.local")
    /// 上一轮装过、这一轮不在名单里（卸了 / 停了 / 改名）→ stop + 摘域名路由
    /// ```
    pub fn sync_mcp_mail_channels(&self) {
        use crate::mcp_mail_channels::{
            judge_servers, pick_unique_claims, Claim, ServerFacts, Verdict,
        };
        use legion_core::domain::mcp::McpServerStatus;
        use legion_mail::adapter::{McpAdapter, SharedMcpToolbox};

        let Some(db) = self.mail_db.clone() else {
            eprintln!("[legion] MCP 通道装配跳过：没有持久化库，信无处可存");
            return;
        };

        // ① 事实表（短锁：只 list，不调任何工具）
        let facts: Vec<ServerFacts> = {
            let mgr = self.mcp.lock().unwrap_or_else(|e| e.into_inner());
            mgr.list()
                .into_iter()
                .map(|(id, cfg, st)| ServerFacts {
                    id: id.to_string(),
                    owner: cfg.owner.clone(),
                    enabled: cfg.enabled,
                    tools: match st {
                        McpServerStatus::Ready(cap) => {
                            Some(cap.tools.iter().map(|t| t.name.clone()).collect())
                        }
                        _ => None,
                    },
                })
                .collect()
        };

        // ② 判 → probe。⚠️ probe 在**锁外**（最长 120 秒 —— 持锁会把整个 MCP 面板堵住）
        let mut claims: Vec<Claim> = Vec::new();
        let mut probed: HashMap<String, McpAdapter<SharedMcpToolbox>> = HashMap::new();
        for v in judge_servers(&facts) {
            match v {
                Verdict::Skip => {}
                Verdict::Reject { server_id, why } => {
                    eprintln!("[legion] MCP 通道不装（{server_id}）：{why}");
                }
                Verdict::Try { server_id, owner } => {
                    let toolbox = SharedMcpToolbox {
                        manager: Arc::clone(&self.mcp),
                        server_id: server_id.clone(),
                    };
                    match McpAdapter::probe(toolbox) {
                        Ok(adapter) => {
                            claims.push(Claim {
                                server_id: server_id.clone(),
                                owner,
                                channel: adapter.channel_name().to_string(),
                            });
                            probed.insert(server_id, adapter);
                        }
                        Err(e) => eprintln!("[legion] MCP 通道 probe 没过（{server_id}）：{e}"),
                    }
                }
            }
        }

        // ③ 撞名：两个都拒
        let (ok, rejected) = pick_unique_claims(claims);
        for (sid, why) in rejected {
            eprintln!("[legion] MCP 通道不装（{sid}）：{why}");
        }

        // ④ 收摊：上一轮装过、这一轮不在名单里的（卸了 / 停了 / 撞名被拒）
        let wanted: Vec<&str> = ok.iter().map(|c| c.channel.as_str()).collect();
        let stale: Vec<(String, String)> = {
            let mut guard = self
                .mcp_mail_channels
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let stale: Vec<(String, String)> = guard
                .iter()
                .filter(|(ch, _)| !wanted.contains(&ch.as_str()))
                .map(|(ch, sid)| (ch.clone(), sid.clone()))
                .collect();
            for (ch, _) in &stale {
                guard.remove(ch);
            }
            stale
        };
        for (channel, server_id) in stale {
            self.teardown_mcp_channel(&channel, &server_id);
        }

        // ⑤ 装配新的（已经装着的跳过 —— 幂等）
        for claim in ok {
            if self
                .mcp_mail_channels
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&claim.channel)
            {
                continue;
            }
            // 撞上一条**已经活着的通道**（名字撞了不许静默顶掉）
            if self
                .mail_ingress
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&claim.channel)
            {
                eprintln!(
                    "[legion] MCP 通道 {:?} 撞上一条已经在跑的通道 —— 不装（{}）",
                    claim.channel, claim.server_id
                );
                continue;
            }
            let Some(adapter) = probed.remove(&claim.server_id) else {
                continue;
            };
            match start_mcp_channel_loops(Arc::clone(&db), &claim.owner, adapter) {
                Ok((i, o)) => {
                    let ch = i.channel().to_string();
                    self.mail_ingress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(ch.clone(), i);
                    self.mail_outbound
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(ch.clone(), o);
                    self.mcp_mail_channels
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(ch, claim.server_id);
                }
                Err(why) => eprintln!(
                    "[legion] MCP 通道 {:?} 没起来（{}）：{why}",
                    claim.channel, claim.server_id
                ),
            }
        }
    }

    /// 摘掉一条 MCP 通道（server 卸了 / 停了 / 改名 / 撞名）。
    ///
    /// ⚠️ 只 `stop` 不 `join`：`IngressHandle::stop` 只立旗子（线程可能还卡在
    ///    一轮 `mail_poll` 里，最长 120 秒）—— join 会把这次 reconcile 卡死。
    ///
    /// ⚠️ 必须连 `unregister_domain_route` 一起摘：留着就是「闸放行、信落库、
    ///    永远没人发」（`settle_weixin_route` 的文档讲的就是这一格）。
    fn teardown_mcp_channel(&self, channel: &str, server_id: &str) {
        if let Some(mut h) = self
            .mail_ingress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(channel)
        {
            h.stop();
        }
        if let Some(mut h) = self
            .mail_outbound
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(channel)
        {
            h.stop();
        }
        legion_mail::outbound::unregister_domain_route(&format!("{channel}.local"));
        eprintln!("[legion] MCP 通道已卸：{channel}（来自 {server_id}）");
    }

    /// ⭐ 把「用户在看谁」转给 host（issue #145 §9.2）。
    ///
    /// # ⚠️ 为什么这个状态**不**跟着 `created` 一起管
    ///
    /// 「用户在看谁」跟「某个 agent 建没建」**正交**：
    ///
    /// | 场景 | 该发生什么 |
    /// |---|---|
    /// | 用户切到一个还没预创建的 agent | 状态**照写**（预创建是性能优化，不是前置条件） |
    /// | agent 还没创建时用户切走 | 也不该丢 —— 后来创建时 `create` 读到的是最新的 |
    ///
    /// ⇒ 直接写 host，**不等 create**。写早了不会被丢，写晚了才是 bug。
    pub fn set_active_agent(&self, agent_id: Option<String>) {
        self.host.set_active_agent(agent_id);
    }

    /// ⭐ #1668：工作台上下文快照写入（只转发，判断在 host / core）。
    /// ⚠️ 不等 create —— App 可能在 agent 预创建前就上报，写早了不丢。
    pub fn set_workbench_context(&self, agent_id: String, text: String, seq: u64) {
        self.host.set_workbench_context(&agent_id, &text, seq);
    }

    // ─────────── 用户在场（issue #155）───────────
    //
    // ⚠️ 全部只转发。理由同 `set_active_agent`：判断在 core。
    // ⚠️ 跟 `set_active_agent` 一样**不等 create** —— 用户还没进任何会话时
    //    也可能离开（刚开 app 就去接电话了），那也要能记下来。

    pub fn report_user_activity(&self) {
        self.host.report_user_activity();
    }

    pub fn set_user_visible(&self, visible: Option<bool>) {
        self.host.set_user_visible(visible);
    }

    pub fn set_user_manual_away(&self, away: bool) {
        self.host.set_user_manual_away(away);
    }

    pub fn set_user_idle_threshold(&self, secs: u64) {
        self.host.set_user_idle_threshold(secs);
    }

    pub fn user_idle_threshold_secs(&self) -> u64 {
        self.host.user_idle_threshold_secs()
    }

    pub fn user_presence_snapshot(&self) -> legion_core::sensing::PresenceSnapshot {
        self.host.user_presence_snapshot()
    }

    /// ⭐ 每个 agent 攒了多少条记忆（issue #443）—— **只转发，不判断**。
    ///
    /// 数数走的是 host 里已经持有的那个查询面（`LegionMemoryView::rem_count()`），
    /// 不是另开一条去开 `memory.redb` 的路 —— 那会撞文件锁。详见 `agent_growth`。
    pub fn memory_counts(&self) -> Vec<(String, Option<usize>)> {
        self.host.memory_counts()
    }

    /// 确保这个 agent 已经建好（**幂等**：建过就跳过）。
    ///
    /// # ⚠️ 为什么 create 要带 sink
    ///
    /// 2026-10-24 改的：事件出口在 `create` 时装一次（跟 agent 同生命周期）。
    /// 好处是**不会串台** —— 上一轮还没收完、下一轮就来了，事件也不会混。
    pub fn ensure_created(&self, spec: &AgentSpec, app: &AppHandle) -> Result<(), String> {
        let mut created = self.created.lock().unwrap_or_else(|e| e.into_inner());
        if created.contains_key(spec.id()) {
            return Ok(());
        }
        let sink: Arc<dyn AgentEventSink> = Arc::new(TauriSink {
            app: app.clone(),
            // ⭐ 归属在这里定下（一个 agent 一个 sink ⇒ 出口自己知道自己是谁）
            agent_id: spec.id().to_string(),
            delta_count: legion_core::delta_counter::DeltaCounter::new(),
            reasoning_count: legion_core::delta_counter::DeltaCounter::new(),
            reply_text: Mutex::new(String::new()),
        });
        // ⭐ 先确保**家**存在 —— read/write/bash 的 cwd 就是它，不存在会报 no_cwd。
        //    幂等；只建家不建本体（本体由 profile store 负责）。
        legion_core::paths::Roots::detect()
            .ensure_agent_workspace(spec.id())
            .map_err(|e| format!("建家目录失败（agent_id={}）：{e}", spec.id()))?;
        eprintln!("[agent] create 开始（agent_id={}）", spec.id());
        self.host.create(spec, sink).map_err(|e: HostError| {
            // ⚠️ 失败必须留痕：create 会开 redb 文件锁、起后台循环，失败原因很值钱
            eprintln!("[agent] create 失败（agent_id={}）：{e}", spec.id());
            e.to_string()
        })?;
        created.insert(spec.id().to_string(), ());
        eprintln!("[agent] create 完成（agent_id={}）", spec.id());
        Ok(())
    }

    /// 投一条输入（**立刻返回**）。
    ///
    /// ⭐ `input: Input` 而不是 `message: &str`（#292 / #276）——
    /// 「谁说的」是契约的一部分：点「继续」发出的消息是**人点的但没打这个字**，
    /// 它必须能表达成 `System`（⇒ 上游 `Origin::Injected` ⇒ 前端不画用户气泡）。
    pub fn submit(&self, handle: &str, input: impl Into<Input>) -> Result<(), String> {
        let input = input.into();
        // ⚠️ 只打长度和来源，**不打正文** —— 用户消息是隐私，日志不该带（§5.5）。
        //    来源要留：出事时要能分清「用户说的」还是「界面插的」。
        eprintln!(
            "[agent] submit（agent_id={handle}, {} 字, origin={}）",
            input.text().chars().count(),
            if input.is_user() { "user" } else { "system" }
        );
        self.host
            .submit(&handle.to_string(), input)
            .map_err(|e: HostError| {
                eprintln!("[agent] submit 失败（agent_id={handle}）：{e}");
                e.to_string()
            })
    }

    pub fn is_busy(&self, handle: &str) -> bool {
        self.host.is_busy(&handle.to_string())
    }

    pub fn abort(&self, handle: &str) -> Result<(), String> {
        // ⚠️ 打这行是**判据级**的：用户按 STOP 之后，日志里必须有一行证据
        //    说「请求确实到了内核」。否则将来出现「按了没反应」时，
        //    分不出是「前端没发」「IPC 断了」还是「内核没理」——
        //    跟 `ThinkingDelta` 不进日志是同一类坑（看不见 ≠ 没发生）。
        eprintln!("[agent] abort（agent_id={handle}）");
        self.host.abort(&handle.to_string()).map_err(|e| {
            eprintln!("[agent] abort 失败（agent_id={handle}）：{e}");
            e.to_string()
        })
    }

    /// ⭐ **卸载一个 agent 的运行态**（#1523）—— 移除到废纸篓的前置步骤。
    ///
    /// 调 `IdesAgentHost::destroy`：停后台循环、放掉 `memory.redb` 文件锁、
    /// 从 host 表里摘掉它。返回即资源已释放，调用方随后可以安全 rename profile 目录。
    /// 幂等（没预热过也 Ok）—— 由 `agent_admin::delete_profile` 在 rename 前调。
    pub fn destroy_agent(&self, id: &str) -> Result<(), String> {
        // ⚠️ 同时也从 `created` 表摘掉：否则重建同名 agent 时 `ensure_created`
        //    会以为它还在、跳过 create ⇒ 新实例起不来（生命周期表必须跟 host 表同步）。
        self.host
            .destroy(&id.to_string())
            .map_err(|e| e.to_string())?;
        self.created
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        Ok(())
    }

    /// ⭐ **把「移除前卸载」钩子装进 `agent_admin`**（#1523）—— `setup` 里调。
    ///
    /// 用 `Weak` 捕获自己：钩子是进程级 `OnceLock`，持 `Arc` 会让 `AgentService`
    /// 永远不被回收（虽然它本来就是进程级，但不必制造这个环）。upgrade 失败
    /// 只在关停途中发生 —— 那时也该走了，报错即可。
    pub fn attach_agent_unloader(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        crate::agent_admin::attach_agent_unloader(Arc::new(move |id| {
            let svc = weak
                .upgrade()
                .ok_or_else(|| "agent 服务已在关停，无法卸载".to_string())?;
            svc.destroy_agent(id)
        }));
    }

    /// ⭐ **给文档展示口填窗口句柄**（2026-11-23）—— 由 `main.rs` 的 `setup` 调。
    ///
    /// ## ⚠️ 为什么不在 `new()` 里做
    ///
    /// `AgentService::new` 跑在 `tauri::Builder::build()` **之前**，那时还没有
    /// `AppHandle`。而第一个 agent 是命令 `agent_prewarm` 建的（窗口起来之后）
    /// ⇒ `setup` 是**结构性**的那一格，不是「碰巧够早」。
    ///
    /// 幂等（重复填只留第一次），见 [`crate::doc_presenter::TauriDocPresenter::attach`]。
    pub fn attach_doc_presenter(&self, app: tauri::AppHandle) {
        self.doc_presenter.attach(app);
    }

    /// ⭐ **把窗口句柄交给 todo 通知口**（2026-12-03 阶段三）。
    ///
    /// 时序、幂等、为什么不在 `new()` 里做 —— 跟 [`Self::attach_doc_presenter`]
    /// **一模一样**（同一个 `setup` 里连着两行）。
    pub fn attach_todo_notifier(&self, app: tauri::AppHandle) {
        self.todo_notifier.attach(app);
    }

    /// ⭐ **给闹钟通知口补 `AppHandle`**（2026-12-08）。
    ///
    /// 跟 `attach_todo_notifier` **同一个时序**：`AgentService::new` 跑在
    /// `tauri::Builder::build()` 之前，那时还没有 `AppHandle` ⇒ 起窗口后补一次。
    /// 没补上的后果：agent 改了闹钟，界面不刷新，而工具不报错。
    pub fn attach_schedule_notifier(&self, app: tauri::AppHandle) {
        self.schedule_notifier.attach(app);
    }

    /// ⭐ **给 MCP 清单通知口补 `AppHandle`**（#1691）。
    ///
    /// 跟 `attach_todo_notifier` **同一个时序**：`AgentService::new` 跑在
    /// `tauri::Builder::build()` 之前，那时还没有 `AppHandle` ⇒ 起窗口后补一次。
    /// 没补上的后果：agent 装完 MCP，启动台不刷新，而工具不报错。
    pub fn attach_mcp_notifier(&self, app: tauri::AppHandle) {
        self.mcp_notifier.attach(app);
    }

    /// ⭐ **给浏览器开屏通知口补 `AppHandle`**（A 方案）。
    ///
    /// 跟 `attach_todo_notifier` **同一个时序**：`AgentService::new` 跑在
    /// `tauri::Builder::build()` 之前，那时还没有 `AppHandle` ⇒ 起窗口后补一次。
    /// 没补上的后果：agent 开了浏览器，右栏不亮投屏，而工具不报错。
    pub fn attach_browser_notifier(&self, app: tauri::AppHandle) {
        self.browser_notifier.attach(app);
    }

    /// ⭐ **给 agent 管理补 `AppHandle`**（2026-12-07）。
    ///
    /// 跟 `attach_doc_presenter` / `attach_todo_notifier` **同一个时序**：
    /// `AgentService::new` 跑在 `tauri::Builder::build()` 之前，那时还没有
    /// `AppHandle` ⇒ 这里补一次。没补上的后果是「agent 建了新伙伴，
    /// 界面不刷新」—— 工具不报错，所以别忘了这一行。
    pub fn attach_agent_admin(&self, app: tauri::AppHandle) {
        if let Some(admin) = &self.agent_admin {
            admin.attach_app(app);
        }
    }

    /// ⭐ **填上投递前按需预热的真钩子**（方案 B，setup 阶段调）。
    ///
    /// 泵的 deliverer 在 `new()` 里就装了「从 `delivery_ensurer` 槽读钩子」的闭包，
    /// 但真钩子要等到这里有 `Arc<Self>` + `AppHandle` 才造得出（`ensure_created`
    /// 要 `&self` 和 app）。这一步没做 ⇒ 投递时槽空、报「尚未就绪」退避，
    /// 修复静默失效 —— 所以 setup 里那一行不能漏。
    ///
    /// 真钩子的幂等由 `ensure_created` 的 `created` map 保证：前端已预热过就
    /// 直接返回，不会重复 `host.create` 撞 redb 锁。
    pub fn attach_delivery_ensurer(self: &Arc<Self>, app: tauri::AppHandle) {
        let svc = Arc::clone(self);
        let real: DeliveryEnsurer = Arc::new(move |id: &str| {
            let spec = spec_for(id, Vec::new())?;
            svc.ensure_created(&spec, &app)
        });
        // 槽只填一次；重复 attach（真机重启 / 测试二次装配）忽略第二次。
        let _ = self.delivery_ensurer.set(real);
    }

    /// 当前**正在跑**的 agent。
    ///
    /// 用途只有一个：**退出前收尾**（见 `quit_guard::drain_running`）——
    /// 退出时要知道该对谁喊停，否则只能干等着进程被杀、这一轮记忆丢掉。
    ///
    /// ## 为什么以 `created` 为枚举源
    ///
    /// `created` 是「这个进程建过哪些 agent」的唯一事实源（`ensure_created` 写的）。
    /// 不在里面 ⇒ 内核里压根没有这个 runtime ⇒ 不可能在跑。
    ///
    /// ⚠️ **只返回在跑的**，不是全部 —— 叫停一个闲着的 agent 是无意义的动作，
    ///    而且 `abort()` 对没有 runtime 的 handle 会报错（见它自己的注释：
    ///    「查询可以兜底，动作不能假装」）。这里先滤一遍，把那个错误提前消掉。
    pub fn busy_agents(&self) -> Vec<String> {
        let ids: Vec<String> = {
            let guard = self.created.lock().unwrap_or_else(|e| e.into_inner());
            guard.keys().cloned().collect()
        };
        /*
         * ⚠️ **查 `is_busy` 必须在锁外** —— 它要拿 host 的锁，
         *    持着 `created` 的锁去拿另一把锁，是死锁的标准配方。
         */
        ids.into_iter().filter(|id| self.is_busy(id)).collect()
    }
}

/// agent 服务的**就绪状态** —— 跟 `TodoDb::Ready / Broken` 同一个形状。
///
/// ⚠️ **不兜底**：起不来就是起不来，命令如实报错。
/// 造一个「假服务」会让前端「已投递」成功、实际啥也没发生 ——
/// 「好看的假数据比空界面危险」是同一条纪律。
///
/// ## ⚠️⚠️ `Broken` 里**不该再有「未登录」**（#609）
///
/// 这个值由 `.manage()` 固定，**终身不变** —— 没有任何代码会重建它。
/// 所以任何「可能是暂时的」原因都**不能**写成 `Broken`，否则它就是永久的：
///
/// | 原因 | 能自愈吗 | 该不该 `Broken` |
/// |---|---|---|
/// | 没登录 | ✅ 用户一登录就好 | ❌ **不该**（曾经就是它，就是 #609）|
/// | 没 `DGC_BASE_URL` | ❌ 包打错了，只能重装 | ✅ 该 |
/// | 适配器起不来 | ❌ 代码/环境坏了 | ✅ 该 |
///
/// 判据：**「能不能不重启就恢复」** —— 能，就不是 `Broken`，
/// 而应该让它真的跑起来、到用的时候再报错（见 `build_credential_source` 文档）。
pub enum AgentState {
    Ready(Arc<AgentService>),
    Broken(String),
}

impl AgentState {
    /// 取出服务，没起好就把它**当时为什么没起来**原样报出去。
    ///
    /// ⚠️ `pub` 是给 `quit_guard` 用的（它要跨模块做退出前收尾）——
    ///    否则退出时就只能干等着被杀，正在跑的那一轮记忆直接丢。
    pub fn get(&self) -> Result<&Arc<AgentService>, String> {
        match self {
            Self::Ready(s) => Ok(s),
            Self::Broken(e) => Err(format!("agent 服务没起来：{e}")),
        }
    }
}

// ============ IPC 形状（跟前端 contract.ts 对齐）============

#[derive(Serialize)]
pub struct SubmitResult {
    /// 是否已投递。
    ///
    /// ⚠️ **不返回 `messageId`** —— 它是 runtime 内部的东西（`turn_id` 派生），
    /// 只有 runtime 决定「什么时候真的跑」之后才知道。
    /// 前端拿 `agent:stream` 的第一条 `start` 事件里的 `messageId` 就行。
    pub accepted: bool,
}

#[derive(Serialize)]
pub struct BusyResult {
    pub busy: bool,
}

// ============ 聊天记录（IPC 形状）============
//
// ⚠️ 这一层是**纯翻译**：`legion_core::domain::chat` → 前端契约。
//    - 域类型加 `#[serde(rename_all = "camelCase")]` 是**污染**
//      （域不该为某个下游的命名习惯负责）
//    - 所以壳里定义 DTO + `From`，这跟 `BusyResult` 一个性质，不算业务逻辑
//
// ⚠️ 为什么**不**在壳里组装成前端的 `ChatMessage`（user + assistant(iters)）：
//    那个组装要懂「第 N 条 assistant = iter N」「工具结果按 call_id 配对」
//    —— 那是**渲染语义**，属于前端。壳只把事实原样递出去。

/// 一轮对话（IPC 形状）—— 对应前端的 `StoredTurn`。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnDto {
    pub id: String,
    pub agent_id: String,
    pub started_at: String,
    /// `None` = 没测到（不是 0）
    //
    // ⚠️ `skip_serializing_if` **必须有**：Rust 的 `None` 默认序列化成 `null`，
    //    而前端契约用 `undefined` 表示「没测到」（`elapsedMs?: number`）。
    //    `null !== undefined` 在 JS 里为 true ⇒ 前端会当成「有值 0」去渲染成 `0ms`。
    //    加了它之后 `None` ⇒ **字段不存在** ⇒ 前端 `undefined`，语义才对得上。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<i64>,
    /// `None` = 正常结束（同样不能变成 `null`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<String>,
    /// 最后一次模型回复怎么停的（`length` / `content_filter`）。
    ///
    /// ⚠️ 跟 `end_reason` **是两列**，能同时有值 —— 见 `ReplyFinish`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_finish: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// ⭐ 本轮 token 用量 + 估算费用（#1593）—— turn 级，跟 `elapsedMs` 同层。
    ///
    /// ⚠️ `None` = 没采到（老数据 / 那一轮没走 router）⇒ 不画，不编 0。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<legion_core::local_server::usage_ledger::TurnUsage>,
    pub cursor: i64,
    pub messages: Vec<StoredMessageDto>,
}

/** 一条消息（IPC 形状）—— 对应前端的 `StoredMessage`。 */
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessageDto {
    /// `"user"` / `"assistant"` / `"tool"` / `"system"`
    pub role: String,
    /// ⭐ **谁说的** —— `"user"` / `"injected"`。
    ///
    /// # 为什么这个字段不能漏（2026-11-05 真机踩到）
    ///
    /// 这里原来**没有这个字段**，于是：
    ///
    /// ```text
    /// 数据库 origin='injected'   ✅
    ///   ↓ chat_log.rs 读回来      ✅
    /// ChatMessage.origin=Injected ✅
    ///   ↓ 这个 DTO             ❌ **丢了**
    /// 前端拿到 origin=undefined
    ///   ↓ history.ts: if (m.origin === "injected") break;
    ///     undefined !== "injected" ⇒ **不跳过** ⇒ 渲染成用户气泡
    /// ```
    ///
    /// 用户看到的是一个自己**从没打过**的蓝色气泡（内容是 vision 工具的
    /// `Reflow.text`：「这三张图分别是什么颜色？……看不懂就说」）。
    ///
    /// ### ⚠️ 讽刺的是「上游明明有测试」
    ///
    /// `legion-ides/src/chat_log_hook.rs` 里有一条
    /// `translate_carries_origin_both_ways`，注释写着「漏搬 origin 就等于没修 #18」。
    /// 它确实钉住了 —— 但钉的是 **core → ChatMessage** 那一层。
    /// **壳里这个 DTO 又丢了一次**，而那一层没有测试。
    ///
    /// ⇒ 判据：**每过一次层间边界都要问「这个字段带过去了吗」**，
    ///    不能因为上一层有测试就假设整条链路都通。
    ///
    /// # `None` = 不知道（老数据）
    ///
    /// v4 之前落库的消息没存过 origin。**不要编一个默认值当成事实** ——
    /// 前端拿到 `undefined` 时会走它的兵底（见 `history.ts`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    pub content: String,
    /// 多模态真身；空 = 纯文本
    pub parts: Vec<legion_core::domain::chat::ChatPart>,
    /// 思维链。`None` = 这轮没思考
    //
    // ⚠️ 同上：`null` 会被前端当成「有思维链」（`!== undefined` 为真），
    //    然后渲染出一个内容为 null 的 thinking 块。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    pub tool_calls: Vec<ToolCallDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallDto {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// 分页列表用的一轮摘要（IPC 形状）—— 对应前端的 `TurnBrief`。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnBriefDto {
    pub id: String,
    pub cursor: i64,
    pub agent_id: String,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<String>,
    /// 最后一次模型回复怎么停的（见 `ReplyFinish`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_finish: Option<String>,
    /// 用户问题**全文**（不截断 —— 截多少字是渲染层的事，见 `ChatTurnBrief`）
    pub first_user: String,
    /// agent 这一轮的**结论段**（最后一条 assistant 消息的最后一个非空段）。
    ///
    /// `None` = 这轮没有 assistant 消息（中断了 / 还在跑）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_reply: Option<String>,
    pub message_count: usize,
}

impl From<legion_core::domain::chat::ChatTurn> for TurnDto {
    fn from(t: legion_core::domain::chat::ChatTurn) -> Self {
        Self {
            id: t.id,
            agent_id: t.agent_id,
            started_at: t.started_at,
            elapsed_ms: t.elapsed_ms,
            end_reason: t.end_reason.map(|e| e.as_str().to_string()),
            last_finish: t.last_finish.map(|f| f.as_str().to_string()),
            error: t.error,
            usage: t.usage,
            // ⚠️⚠️ **这里不能写死 0**（2026-11-08 真 bug）
            //
            // 原来的注释是「详情读回来时没有游标概念，填 0 表示不适用」——
            // 但 `TurnDto` **既给列表用、又给详情用**：
            // `agent_get_recent_turns` 返回的就是这个类型，而列表要靠 `cursor` 翻页。
            //
            // 写死 0 的后果链：
            //   前端 `oldestCursor = turns[last].cursor = 0`
            //   ⇒ 加载更老时 `beforeSeq=0`
            //   ⇒ 后端 `WHERE seq < 0` **恒空**
            //   ⇒ 前端判定「到头了」，把 `hasOlder` 设成 false（且再也回不来）
            //   ⇒ **滚到顶永远不加载**。
            //
            // ⇒ 填真 seq（`ChatTurn.seq`）；`None` 只在刚写入那条路上出现，
            //    而那条路不参与翻页。
            cursor: t.seq.unwrap_or(0),
            messages: t.messages.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<legion_core::domain::chat::ChatMessage> for StoredMessageDto {
    fn from(m: legion_core::domain::chat::ChatMessage) -> Self {
        Self {
            role: m.role.as_str().to_string(),
            // ⭐ **必须搬** —— 漏了它前端就把注入消息当用户气泡（见字段文档）。
            //
            // ⚠️ 存的是 `"user"` / `"injected"`，跟前端 `StoredOrigin` 字面量对上。
            //    之前 `ChatOrigin` 自己没实现 `as_str`，这里手写 match ——
            //    比 `format!("{:?}", ..).to_lowercase()` 好：后者靠 Debug 实现，
            //    哪天有人给枚举加个 `#[derive]` 改名字就静默变了。
            origin: m.origin.map(|o| {
                match o {
                    legion_core::domain::chat::ChatOrigin::User => "user",
                    legion_core::domain::chat::ChatOrigin::Injected => "injected",
                }
                .to_string()
            }),
            content: m.content,
            parts: m.parts,
            reasoning: m.reasoning,
            tool_calls: m
                .tool_calls
                .into_iter()
                .map(|c| ToolCallDto {
                    id: c.id,
                    name: c.name,
                    arguments: c.arguments,
                })
                .collect(),
            tool_call_id: m.tool_call_id,
        }
    }
}

impl From<legion_core::domain::chat::ChatTurnBrief> for TurnBriefDto {
    fn from(b: legion_core::domain::chat::ChatTurnBrief) -> Self {
        Self {
            id: b.id,
            cursor: b.cursor,
            agent_id: b.agent_id,
            started_at: b.started_at,
            elapsed_ms: b.elapsed_ms,
            end_reason: b.end_reason.map(|e| e.as_str().to_string()),
            last_finish: b.last_finish.map(|f| f.as_str().to_string()),
            first_user: b.first_user,
            last_reply: b.last_reply,
            message_count: b.message_count,
        }
    }
}

// ============ 命令 ============

/// ⭐ **预创建 agent**（启动时调，2026-10-29 煊定）。
///
/// # 为什么要有这个命令（issue #131）
///
/// `create` 里唯一的重活是 `open_memory`。实测（真机、dev）：
///
/// | agent | 记忆库 | 开记忆耗时 |
/// |---|---|---|
/// | alex | 41 KB | 284ms |
/// | t1 | 708 KB | 345ms |
/// | t2 | 52 KB | 320ms |
/// | t3 | 48 KB | 345ms |
///
/// **数据量差 200 倍，耗时几乎一样** —— 单独 bench 一个**全新空库**：
/// 首开 **177ms**、再开 45ms、空库 maintain 212ms。
/// ⇒ 这 130-350ms 是 **redb 的冷启动地板价**，跟数据量无关，**优化不了**。
///
/// ⚠️ **问题不在它慢，在它慢在哪儿**：
/// 上游 `ides-gnm` 的 `open()` 文档写「几十毫秒，**启动时**完全无感」——
/// 它假设 open 发生在进程启动。但 legion 是「**用到才建** agent」，
/// 于是这 300ms+ 被推到了**用户点发送那一刻**，落在最不该阻塞的位置
/// （同一份代码里 `main.rs:36` 自己写着「阻塞操作要 spawn_blocking，否则会卡住 IPC」）。
///
/// ⇒ 实测症状：**启动后第一句话，enter 了要等 1 秒才发出去。**
///
/// ⇒ 解法：启动时预创建，把它挪到后台。
///
/// # 顺带解决「记忆库不压缩会一直膨胀」
///
/// `open()` 内部包含 `maintain_disk`（purge + compact）。
/// ⇒ **预创建 = 每次启动自动压缩一次**，不用额外加定时任务。
/// ⚠️ 不预创建的话，长期不打开的 agent 记忆库**永远不压缩**，会一直长。
///
/// t1 实测：表观 21.13MB / 实占 1.63MB（**稀疏文件**）→ compact 后 0.69MB（不再稀疏）。
/// 注意 `open` 的成本跟着**逻辑长度**走，不是跟实占走 —— 所以压缩对它有效。
///
/// # 幂等 & 不挡路
///
/// - `ensure_created` 本身幂等（日志里能看到重复调用只要 600-800µs）
/// - 用户手速极快、预创建还没轮到时，`agent_submit_message` 里还有一次
///   `ensure_created`，走现状路径，不会出错（只是回到「点发送要等」的旧行为）
/// - 必须 `spawn_blocking`：这 300ms 是**同步阻塞**的，跑在 IPC 线程上就是原地卡界面
#[tauri::command]
pub async fn agent_prewarm(
    app: AppHandle,
    state: tauri::State<'_, AgentState>,
    // ⭐ 工作台得从 MCP manager 收集（2026-11-02 接线）
    platform: tauri::State<'_, crate::PlatformState>,
    agent_id: String,
) -> Result<(), String> {
    let _ = platform; // ⚠️ 不再从这里收集工作台了（见下）
    let svc = state.get()?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // ⚠️⚠️ **这里不再「把所有 Ready 的 server 挂给这个 agent」**（2026-11-02）
        //
        // 原来调 `ready_mounts(&m)` —— 它把**所有** Ready 的 server 全挂上，
        // 跟「打开 tab 才注册」完全无关。实测症状：
        // **没打开秒表工作台，t1 也能看见秒表工具。**
        //
        // ⇒ 现在 `workbenches` 一律传空。真正的工具从
        //   `McpRegistry`（按 agent 记「拥有哪些 server」）在 **turn 开始时**装。
        //
        // 见 `legion-ides/src/mcp_registry.rs` 与 `workbench_refresh.rs`。
        let spec = spec_for(&agent_id, Vec::new())?;
        svc.ensure_created(&spec, &app)?;
        // ⚠️ 这条日志要留：它是「预创建到底成了没」的唯一证据。
        //    判据 §5.5 —— 用户报「第一句还是卡」时，有它才能分清
        //    「预创建没跑」还是「预创建跑了但别的地方慢」。
        eprintln!("[legion] 预创建完成（{agent_id}）");
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("预创建任务异常退出：{e}"))?
}

/// ⭐ **每个 agent 的成长状态**（issue #443 开、#528 改形状）—— 「等级 / 经验条」的数据源。
///
/// # 返回形状：`{ id, growth: GrowthInfo | null }[]`
///
/// `growth: null` = **不知道**（那个 agent 还没 create，或者数失败）。
/// ⚠️ **不要把 `null` 当成 0 显示成 Lv.0** —— 「还没记忆」和「读不出来」是两件事。
/// 前端应当：`null` ⇒ **只显示名字，不显示等级**。
///
/// # ⚠️⚠️ 为什么是「一个 Option 包整组」而不是两个并列
///
/// 曾经想过的形状：
///
/// ```text
/// { id, count: Option<usize>, level: Option<LevelInfo> }   // ❌
/// ```
///
/// 它允许「count 有、level 没有」这种**不可能的状态** —— 那两条信息是同一次
/// 读数算出来的，分开就可能被组装成互相矛盾的组合。
/// ⇒ 「不知道」是一个**整体状态**，所以只包一层。
///
/// # ⚠️ 为什么曲线搬到了 core（#528）
///
/// 以前这里只回 `count`，前端自己用 `level.ts` 算 Lv。而后端要往
/// 感知里注入「你自己几级」时，说不了 TS —— 于是同一件事要算两遍，
/// 迟早漂移（「名字后面 Lv.3、详情页 Lv.4」）。
/// ⇒ 曲线现在住 `legion_core::domain::level`（唯一真源），
///   前端**不再自己算**，直接吃这里给的 [`GrowthInfo`]。
///
/// # ⚠️ 为什么不能另开一条「去数一下」的实现
///
/// `memory.redb` 有文件锁，agent 活着时已经被持有 ——
/// 从外面再 `open` 一次就是 `Database already open. Cannot acquire lock.`。
/// ⇒ 必须走 host 里已经持有的那个查询面
/// （`memory_counts()` → `LegionMemoryView::rem_count()`，
///  跟 `memory_status` 工具用的是同一个方法）。
///
/// # 只有本进程 create 过的 agent 才有数
///
/// 所以前端要在 **`agentPrewarm` 之后** 再调这个 —— 否则还没开场的就是空。
#[tauri::command]
pub fn agent_growth(state: tauri::State<'_, AgentState>) -> Result<Vec<AgentGrowth>, String> {
    let svc = state.get()?;
    Ok(svc
        .memory_counts()
        .into_iter()
        .map(|(id, count)| AgentGrowth {
            id,
            // ⚠️ `None`（不知道）**原样透传**，不能 map 成 0
            growth: count.map(legion_core::domain::level::growth_from_count),
        })
        .collect())
}

/// `agent_growth` 的一条："这个 agent 的成长状态"。
#[derive(serde::Serialize)]
pub struct AgentGrowth {
    pub id: String,
    /// `None` = 不知道（没 create / 读失败）。**不是 0**。
    ///
    /// ⚠️ `GrowthInfo` 自己的字段也加了 `rename_all = "camelCase"` ——
    ///    `rename_all` **不会**往嵌套结构体里传播，不写就是 `current_floor`
    ///    这种 snake_case 字段跑到前端去（静默得到 `undefined`）。
    pub growth: Option<legion_core::domain::level::GrowthInfo>,
}

/// 发一条用户消息 —— **立刻返回**，不等 agent 跑完。
///
/// 回复经 `agent:stream` 事件流回来（`start` → 若干 `delta`/`toolCall`/… → `done`）。
///
/// # ⚠️ 前端要自己在发消息那一刻生成气泡
///
/// 因为 `submit` 只是「投进队列」，runtime 什么时候真的开始跑 turn 是它的事
/// （它有 500ms 土狼时间合并连续输入）。**用户不该看到「按了没反应」** ——
/// 气泡在点击那一刻就出现（状态「发送中」），收到第一条 `start` 才转「生成中」。
#[tauri::command]
pub fn agent_submit_message(
    app: AppHandle,
    state: tauri::State<'_, AgentState>,
    // ⭐ 工作台得从 MCP manager 收集（2026-11-02 接线）
    platform: tauri::State<'_, crate::PlatformState>,
    agent_id: String,
    text: String,
    // ⭐ **这条消息是谁说的**（#292 / #276，2026-11-10 煊点头）
    //
    // 缺省 = `user`（用户打字发送），**向后兼容**：不传就是老行为。
    // 传 `system` = 界面替人插的（「继续」按钮走上游 `Input::System`
    // ⇒ `Origin::Injected` ⇒ **不会在聊天记录里长出一条用户没打过的用户气泡**）。
    //
    // ⚠️ 只有这两档 —— 跟上游 `ides_core::nc::Input` 保持一致。
    //    加第三档等于在 legion 引入一个上游表达不了的东西，适配层会变成「猜着翻译」。
    origin: Option<String>,
) -> Result<SubmitResult, String> {
    let svc = state.get()?;

    // ① 确保这个 agent 建好了（幂等）
    //
    // ⚠️ **不再「所有 Ready 全挂」**（2026-11-02）—— 见 `agent_prewarm` 里的说明。
    //    `workbenches` 一律传空，真正的工具从 `McpRegistry` 在 turn 开始时装。
    let _ = platform;
    let spec = spec_for(&agent_id, Vec::new())?;
    svc.ensure_created(&spec, &app)?;

    // ② 翻译 origin → Input（**唯一的翻译点**；别在别处再写一遍这个 match）
    //
    // ⚠️ 未知值一律当 `user`，不是静默当成 system ——
    //    把来历不明的东西标成「系统注入」会掩盖前端的 bug；
    //    当成用户说的至少还能在聊天记录里看见它。
    let input = match origin.as_deref() {
        Some("system") => Input::system(text),
        _ => Input::user(text),
    };

    // ③ 投递，立刻返回
    svc.submit(&agent_id, input)?;
    Ok(SubmitResult { accepted: true })
}

/// 这个 agent 现在有没有 turn 在跑。
///
/// ⚠️ 读的是**内核真实状态**（`AgentRuntime::is_busy`），不是前端自己拼的。
/// 上游明确说过：「不要靠事件维护 —— 万一 `Done` 没发出去，
/// 靠事件重建的状态会永久失真」。
#[tauri::command]
pub fn agent_is_busy(
    state: tauri::State<'_, AgentState>,
    agent_id: String,
) -> Result<BusyResult, String> {
    let svc = state.get()?;
    Ok(BusyResult {
        busy: svc.is_busy(&agent_id),
    })
}

/// 用户按 STOP —— 请求打断当前这一轮。
///
/// # ⚠️ 返回 `Ok` 不代表「已经停了」
///
/// 它只表示「请求送到了内核」。内核在**下一个检查点**才发现，
/// 然后收尾并 emit `done`（`end_reason = "aborted"`）。
///
/// ⇒ **前端必须等 `done` 事件**才把「生成中」转成终态。
/// 别在这个命令返回后就自己置状态 —— 那期间还可能有增量涌出来，
/// 会跟真实状态打架。判据：**状态由事件驱动，不由命令的返回驱动。**
///
/// # 当前没有 turn 在跑也算成功
///
/// 「按了 STOP 但正好已经跑完了」是正常竞态，不是错误。
#[tauri::command]
pub fn agent_abort(state: tauri::State<'_, AgentState>, agent_id: String) -> Result<(), String> {
    let svc = state.get()?;
    svc.abort(&agent_id)
}

/// 某个 agent 的聊天记录（**最近 `limit` 轮，新的在前**）。
///
/// 2026-10-27 起是**真读**了（之前返回空数组，因为历史存储还没做）。
///
/// # 返回的是**事实**，不是渲染形状
///
/// 每条 turn 带扁平的 `messages`（user / assistant / tool 序列）。
/// 「第 N 条 assistant = iter N」「工具结果按 callId 配对」这类**渲染语义**
/// 归前端 —— 壳不该知道时间线怎么画。
///
/// # 翻页
///
/// 传 `beforeSeq` = 上一页最后一条的 `cursor`。不传 = 第一页。
///
/// # 筛选（2026-10-28 加）
///
/// | 参数 | 含义 |
/// |---|---|
/// | `q` | 关键字，**子串**匹配这一轮里任意一条消息的内容（不是语义搜索） |
/// | `from` / `to` | 时间范围（**闭区间**），ISO 8601 |
///
/// ⚠️ 三者都可以不传 = 原来的行为（最近 50 轮）。
///
/// # 库坏了怎么办
///
/// 返回 `Err`，**不返回空数组**：空数组的语义是「这个 agent 确实没有历史」，
/// 而库坏了是「读不到」—— 两件事混起来，用户会以为自己的对话丢了。
#[tauri::command]
pub fn agent_get_messages(
    db: tauri::State<'_, crate::TodoDb>,
    agent_id: String,
    before_seq: Option<i64>,
    limit: Option<usize>,
    q: Option<String>,
    from: Option<String>,
    to: Option<String>,
) -> Result<Vec<TurnBriefDto>, String> {
    let db = db.arc()?;
    let query = legion_core::domain::chat::TurnQuery {
        // 空串当没给（前端的搜索框清空后是 `""`，不是 `null`）
        q: q.filter(|s| !s.trim().is_empty()),
        from: from.filter(|s| !s.trim().is_empty()),
        to: to.filter(|s| !s.trim().is_empty()),
        limit,
        cursor: before_seq,
    };
    let briefs = legion_core::chat_log::list_turns(&db, &agent_id, &query)
        .map_err(|e| format!("读聊天记录失败：{e}"))?;

    // 列表只给摘要；正文要 `agent_get_turn` 一轮一轮取。
    //
    // ⚠️ 为什么不一次把正文全返回：一个 agent 攒到几百轮之后，
    //    一次 IPC 传几 MB JSON 会让首屏卡住。50 轮摘要 ≈ 几 KB。
    Ok(briefs.into_iter().map(Into::into).collect())
}

/// 某个月里**哪些天有聊天记录** —— 给日期选择器把「没消息的日子」置灰。
///
/// 返回 `["2026-10-27", "2026-10-28"]`（升序）。
///
/// # ⚠️ 为什么需要它
///
/// 「没记录的日子置灰」听着简单，但前端**得先知道哪些天有记录** ——
/// 否则只能画一个全可点的日历，用户点了发现是空的，会以为坏了。
///
/// # ⚠️ 时区（`tzOffsetMinutes` 必须传）
///
/// `started_at` 存的是 UTC，但用户看的是**本地日期**。
/// 前端算：`-new Date().getTimezoneOffset()`（东八区 = 480）。
///
/// ⚠️ **不传会用 0（= UTC）**，不会报错，只会让日历上「有记录的那天」错一格 ——
/// 这是不报错的数据错，比崩溃难查。
#[tauri::command]
pub fn agent_get_active_days(
    db: tauri::State<'_, crate::TodoDb>,
    agent_id: String,
    year: i32,
    month: u32,
    tz_offset_minutes: i32,
) -> Result<Vec<String>, String> {
    let db = db.arc()?;
    legion_core::chat_log::days_with_turns(&db, &agent_id, year, month, tz_offset_minutes)
        .map_err(|e| format!("读活跃日期失败：{e}"))
}

/// 读**一轮**的完整内容（含全部消息）。
///
/// 前端在列表页点开某一轮时调。
///
/// # `agentId` 为什么也要传
///
/// 防越权：`turn_id` 是 `{agent_id}#{n}` 形式，理论上能拼。显式传 agentId
/// 并校验前缀，避免「A 的界面读到了 B 的对话」这种错误在这里悄悄发生。
#[tauri::command]
pub fn agent_get_turn(
    db: tauri::State<'_, crate::TodoDb>,
    agent_id: String,
    turn_id: String,
) -> Result<Option<TurnDto>, String> {
    let db = db.arc()?;
    let expected_prefix = format!("{agent_id}#");
    if !turn_id.starts_with(&expected_prefix) {
        return Err(format!(
            "turn_id {turn_id:?} 不属于 agent {agent_id:?}（前缀应为 {expected_prefix:?}）"
        ));
    }
    let turn = legion_core::chat_log::get_turn(&db, &turn_id)
        .map_err(|e| format!("读聊天记录失败：{e}"))?;
    Ok(turn.map(Into::into))
}

/// 一次带回最近 N 轮的**完整正文** —— 首屏用。
///
/// # ⚠️ 这条命令存在的原因：把 N+1 压成 1 次
///
/// 原来的首屏路径：
///
/// ```text
/// agentGetMessages(agentId)                → 最近 50 轮**摘要**   （1 次）
/// Promise.all(50 × agentGetTurn)           → 逐轮拉**正文**     （50 次）
/// ```
///
/// ⇒ 一次一问在 50 轮时能忍，但**它是 N+1**（200 轮就是 201 次）。
/// 虚拟列表还要往前加载，轮数只会更多。
///
/// # 体积（真库实测 2026-10-28）
///
/// | 指标 | 值 |
/// |---|---|
/// | 15 轮（含 reasoning + tool_calls + JSON 开销）| **302 KB** |
/// | 单轮最大 | **49.7 KB**（工具输出大）|
/// | 平均 | ≈ 20 KB/轮 |
///
/// ⇒ 默认 `limit = 30` ≈ **600 KB**，本机 IPC 一次性传**可以接受**（不是网络）。
/// ⚠️ **别开太大** —— 500 轮 ≈ 10 MB，首屏会卡。
/// 上限 200（`TURNS_MAX_PAGE_SIZE`），超了会被 clamp。
///
/// # 返回顺序
///
/// ⚠️ `seq` **倒序（新的在前）** —— 跟 `agentGetMessages` 一致。
/// 「老的在上」是前端渲染的事。
#[tauri::command]
pub fn agent_get_recent_turns(
    db: tauri::State<'_, crate::TodoDb>,
    agent_id: String,
    limit: Option<usize>,
    before_seq: Option<i64>,
    q: Option<String>,
    from: Option<String>,
    to: Option<String>,
) -> Result<Vec<TurnDto>, String> {
    let db = db.arc()?;
    let query = legion_core::domain::chat::TurnQuery {
        // 空串当没给（前端清空搜索框后是 `""`，不是 `null`）
        q: q.filter(|s| !s.trim().is_empty()),
        from: from.filter(|s| !s.trim().is_empty()),
        to: to.filter(|s| !s.trim().is_empty()),
        limit: Some(limit.unwrap_or(30)),
        cursor: before_seq,
    };
    let turns = legion_core::chat_log::list_turns_full(&db, &agent_id, &query)
        .map_err(|e| format!("读聊天记录失败：{e}"))?;

    // ⚠️ 越权检查：库里按 `agent_id` 过滤了，但再核一遍返回的
    //    —— 这是「别让一个 bug 变成数据泄露」的廉价保险。
    let expected = format!("{agent_id}#");
    if let Some(bad) = turns.iter().find(|t| !t.id.starts_with(&expected)) {
        return Err(format!("数据异常：{} 不属于 agent {agent_id}", bad.id));
    }

    Ok(turns.into_iter().map(Into::into).collect())
}

/// 某个 agent 一共多少轮（给「共 N 条」用）。
#[tauri::command]
pub fn agent_count_turns(
    db: tauri::State<'_, crate::TodoDb>,
    agent_id: String,
) -> Result<usize, String> {
    let db = db.arc()?;
    legion_core::chat_log::count_turns(&db, &agent_id).map_err(|e| format!("数聊天记录失败：{e}"))
}

/// ⭐ **打开工作台时调** —— 把这个 MCP server **注册**给这个 agent。
///
/// # ⚠️ 注册 ≠ 生效
///
/// 这个命令**不装工具**，只记一笔「这个 agent 拥有这个 server」。
/// 真正 `toolset.add()` 发生在**下一个 turn 开始**（`WorkbenchRefreshHook`）。
///
/// ## 为什么不实时
///
/// ① `tools` 数组在 hashed request prefix 最前面 ⇒ turn 中间改它，**整个 prompt cache 全废**
/// ② turn 内 `specs()` 每个 iter 重读 ⇒ 实时改会让同一轮里前后两 iter 看到不同工具集
///
/// ⇒ **turn 边界对齐，一个 turn 内工具集完全稳定。**（Anthropic 也是这么定的。）
#[tauri::command]
pub fn attach_workbench(
    state: tauri::State<'_, AgentState>,
    agent_id: String,
    server_id: String,
) -> Result<(), String> {
    // ⚠️ 把 host 的 Err 原样抛给前端 —— 前端会 console.error。
    //    「注册失败」必须能看见，否则就是「界面开了、工具没装上」的假绿灯。
    state.get()?.host.attach_workbench(&agent_id, &server_id)
}

/// ⭐ **关掉工作台时调** —— 注销。
///
/// 返回「本来有没有」——
/// ⚠️ 前端靠它区分「真关掉了」和「本来就没开」。不返回的话，
/// 关一个没开的 tab 也显示成功，出问题查不出来。
#[tauri::command]
pub fn detach_workbench(
    state: tauri::State<'_, AgentState>,
    agent_id: String,
    server_id: String,
) -> Result<bool, String> {
    Ok(state.get()?.host.detach_workbench(&agent_id, &server_id))
}

/// 这个 agent 现在注册了哪些 MCP server（诊断用）。
#[tauri::command]
pub fn registered_servers(
    state: tauri::State<'_, AgentState>,
    agent_id: String,
) -> Result<Vec<String>, String> {
    Ok(state.get()?.host.registered_servers(&agent_id))
}

// ============ 装配细节 ============

/// 从 agent id 拼出 `AgentSpec`。
///
/// ⚠️ **这是路径解析** —— AGENTS.md 说「壳里禁止路径解析」。
/// 但这里只是把已有的注册表读出来（`legion-core` 的 `paths` 模块定义的布局），
/// **不自己拼字符串**。真要较真，这个函数该搬去 `legion-core`；
/// 现在它只有 3 行、且没有分支，先留在这儿，等有第二处需要时再搬。
fn spec_for(
    agent_id: &str,
    workbenches: Vec<legion_core::domain::agent::WorkbenchMount>,
) -> Result<AgentSpec, String> {
    spec_for_in(&legion_core::paths::Roots::detect(), agent_id, workbenches)
}

/// [`spec_for`] 的实现 —— **根目录是参数，不是环境**。
///
/// ## ⚠️ 为什么必须拆开
///
/// `Roots::detect()` 读 `HOME`，而 `set_var` 在多线程测试里不安全
/// （`paths.rs:608` 的注释就是为这件事写的）。不拆的话，这个函数
/// **没法被任何判据覆盖** —— 而 2026-11-26 断掉的那一环恰好就在它里面
/// （profile 的三个 git 字段只搬了一个）。
///
/// 拆开之后判据能拿 `Roots::new(data, output)` 造一棵临时树，**走完
/// 整个 `spec_for_in`**：建 spec → 读 profile → 装字段。所以「装字段那行
/// 被删掉」会当场红，而不是像只测搬运函数那样绕过去（那次变异 5 全绿，
/// 漏掉的正是原 bug 本身）。
fn spec_for_in(
    roots: &legion_core::paths::Roots,
    agent_id: &str,
    workbenches: Vec<legion_core::domain::agent::WorkbenchMount>,
) -> Result<AgentSpec, String> {
    // ⚠️ `profile()` = **本体**（gnm 记忆 / 配置），不是 cwd。
    //    cwd 是 `workspace()` —— 所有工具的默认目标，命门不能摆那儿（v5 三层模型）。
    let home = roots.profile(agent_id);
    if !home.exists() {
        return Err(format!("没有这个 agent：{agent_id}（{home:?} 不存在）"));
    }
    // ⭐ **读它的个性底色 + 评价标签** —— 这是 system prompt 里「你 <tags>」的来源。
    //
    // ⚠️ 读失败不当错误（老 profile 可能没有 legion.toml / 文件坏了）：
    //    拿不到 ⇒ `None` ⇒ prompt 里**不提个性这一段**，绝不编默认值。
    // ⚠️ 只读一次列表（个性）。两次读会多一遍磁盘扫描，而且两次之间
    //    profile 可能被改 —— 那就拿到一半新一半旧的 spec。
    let profile = FsProfileStore::new(roots.profiles())
        .list()
        .ok()
        .and_then(|all| all.into_iter().find(|p| p.id == agent_id));
    let personality = profile.as_ref().and_then(|p| p.personality.clone());
    // ⭐⭐ **三个 git 身份字段**（`legion.toml` 的 `git_email` /
    //    `git_username` / `git_remote_base`）**统一交给
    //    [`with_profile_git_identity`]**，不在这里各自读一遍。
    //
    // 判据跟 `personality` 同源、同一条：拿不到就是 `None`，**不编默认值**。
    //
    // ⚠️ 三者**都推不出来**：`pax` ↔ 凭据记录名 `tckm.paxc` ↔ 邮箱
    //    `tckm_paxc@…` 之间没有规则；`git_remote_base` 还必须写
    //    `insteadOf` 改写**之后**的地址（写域名不生效、也不报错）。
    //
    // ⚠️ 为什么抽成一个函数：这条链断过一次（2026-11-26 实测）。当时只接了
    //    `git_email`，另外两个既没读也没装，而**下游整条管道都通着**
    //    （`AgentSpec` → `AssembleOpts` → `LegionScope` → `BashTool` →
    //    `GIT_CONFIG_*`）⇒ 用户在 `legion.toml` 里配了也一律 `None` ⇒
    //    bash 一条凭据配置都不注 ⇒ 静默继续借共享凭据库里别人的身份，
    //    同时每条 git 远程命令还顶着「你没配」的警告。
    //    ⇒ 抽出来的那个函数**能被测试直接喂 profile**，断链会当场红。
    // ⚠️ **这里刻意不把 `model` 递给 `AgentSpec`**（#641 删掉的）。
    //
    // 那个字段曾经存在，注释写「模型（逻辑名）」——但它装的是 profile 里的
    // **真模型名**（`auto/deepseek-flash`），而 `route_name()` 拿它当逻辑名查表，
    // 于是配了 model 的 agent 三样配置全失效。
    //
    // 现在真模型名的路只有一条：`legion.toml` → `load_from_profiles` → `RouteTable`，
    // router 每请求现查（#548 第 2 步），逻辑名恒等于 agent id。

    let config = home.join("config.toml");
    let spec = AgentSpec::new(
        legion_core::domain::AgentIdentity {
            id: agent_id.to_string(),
            home,
            // ⭐ 家 = 工具干活的地方（跟本体分开）
            workspace: roots.workspace(agent_id),
        },
        config,
        // ⭐ 2026-11-02 接线：以前这里是硬编码 `Vec::new()` ——
        //    `McpManager::mount()` 的产出**从来没到过 agent**。
        //    现在由调用方从 manager 收集（见 `ready_mounts`）。
        workbenches,
        PlatformToolset::legion_default().tools().to_vec(),
        personality,
    );
    // ⚠️ 走 builder 而不是第六个参数：**大多数测试/探针不需要邮箱**，
    //    加成必填参数会逼所有调用点写一下（那些地方只能瞎填）。
    //
    // ⭐ 三个 git 身份字段一次装齐（#848）—— 混在这里而不是各写一个 `match`，
    //    是为了让「profile 里有哪些、spec 里就装哪些」在**同一个地方**可读；
    //    分成三处 match 就是三个漏一个的机会。
    Ok(with_profile_git_identity(spec, profile.as_ref()))
}

/// 把 profile 里的三个 git 身份字段装到 spec 上（`None` 就跳过，**不编默认值**）。
///
/// ## 为什么要单独成函数
///
/// 这条链断过一次（2026-11-26）：`git_email` 接了，`git_username` /
/// `git_remote_base` 没接，而 `#1039` 的 PR 正文写着「两个新字段跟 `git_email`
/// 同族，住 `AgentSpec` / `AgentProfile`」——**字段确实在，但没人搬**。
/// 下游全通、上游不通，表现是「配了跟没配一样」。
///
/// 拆出来是为了**能被测试直接喂 profile**：`spec_for` 自己去 `Roots::detect()`
/// 扫真磁盘，测试没法在不起别名、不写进程环境的前提下覆盖它（#1015 / #1038
/// 的纪律）。而这个函数只做搬运，正是断链发生的那一步。
fn with_profile_git_identity(
    mut spec: AgentSpec,
    profile: Option<&legion_core::domain::AgentProfile>,
) -> AgentSpec {
    let Some(p) = profile else {
        return spec;
    };
    if let Some(e) = p.git_email.clone() {
        spec = spec.with_git_email(e);
    }
    if let Some(u) = p.git_username.clone() {
        spec = spec.with_git_username(u);
    }
    if let Some(b) = p.git_remote_base.clone() {
        spec = spec.with_git_remote_base(b);
    }
    spec
}

/// ⭐ **告诉平台：用户现在在看哪个 agent**（issue #145 §9.2）。
///
/// # 谁调它
///
/// 前端 `selectAgent(id)` —— 用户点左栏切会话时。
///
/// # ⚠️ 为什么这条命令是「写状态」而不是「查状态」
///
/// 「用户注意力在哪」是**平台级唯一事实**，权威必须在 Rust。
/// 前端只是**显示**层 —— 它知道用户点了谁，但只有平台能把这个事实
/// 分发给**所有** agent（t2 要能知道「用户正在跟 t1 聊」，这它自己算不出来）。
///
/// # ⚠️ 这是「壳归壳」允许的那一行
///
/// 只转发，不判断：不校验 id 是否合法、不决定「算不算切换」。
/// 判断全在 `legion-ides` 的 `set_active_agent` 和 sensor 里。
///
/// # ⚠️ `agent_id = None` 表示「不知道了」
///
/// 不是「用户不在」。两者后果相反 —— 见 `MemoryActiveAgent::set` 的注释。
#[tauri::command]
pub fn set_active_agent(
    state: tauri::State<'_, AgentState>,
    agent_id: Option<String>,
) -> Result<(), String> {
    let svc = state.get()?;
    svc.set_active_agent(agent_id);
    Ok(())
}

/// ⭐ #1668：工作台 `ui/update-model-context` 的快照写入（覆盖、不进对话）。
///
/// 只转发，不判断 —— 语义在 core 的 `MemoryWorkbenchContext::set`（seq 单调）。
/// 参数名照前端 contract：`agentId` ↔ Rust `agent_id`（Tauri 自动 camelCase 映射，
/// ⚠️ 别手动把 agent_id 转回去传 —— 那是 #platform-module-dev 记过的静默 None 坑）。
#[tauri::command]
pub fn set_workbench_context(
    state: tauri::State<'_, AgentState>,
    agent_id: String,
    text: String,
    seq: u64,
) -> Result<(), String> {
    let svc = state.get()?;
    svc.set_workbench_context(agent_id, text, seq);
    Ok(())
}

// ─────────────────── 用户在场（issue #155）───────────────────
//
// ⚠️ 跟 `set_active_agent` 同一条纪律：**只转发，不判断**。
//    判断（多少算久、手动压不压推断）全在 `legion_core::sensing`。

/// 前端报「用户刚有真实交互」。
///
/// # ⚠️ 前端必须节流
///
/// `mousemove` 那种事件一秒能来几百个 —— 不节流会把 IPC 打爆。
/// 节流逻辑在 `user-presence.svelte.ts`（**最多 5 秒一次**），不在这一层：
/// 壳不做业务判断，这是那条纪律的延伸。
///
/// # ⚠️ 参数名叫 `at` 还是不要参数
///
/// 不要参数 —— 时间戳在 Rust 侧取（`Instant::now()`）。
/// 让前端传时间会把两侧的时钟混在一起算，而且前端传错了没法察觉。
#[tauri::command]
pub fn report_user_activity(state: tauri::State<'_, AgentState>) -> Result<(), String> {
    let svc = state.get()?;
    svc.report_user_activity();
    Ok(())
}

/// 前端报窗口可见性变化。
///
/// `visible` 三态：`true` / `false` / 不传（= 又不知道了）。
#[tauri::command]
pub fn set_user_visible(
    state: tauri::State<'_, AgentState>,
    visible: Option<bool>,
) -> Result<(), String> {
    let svc = state.get()?;
    svc.set_user_visible(visible);
    Ok(())
}

/// 左下角菜单：用户手动选「离开 / 在场」。
#[tauri::command]
pub fn set_user_manual_away(state: tauri::State<'_, AgentState>, away: bool) -> Result<(), String> {
    let svc = state.get()?;
    svc.set_user_manual_away(away);
    Ok(())
}

/// 设置页：改「多久没交互算离开」（秒）。
///
/// # ⭐ 一个入口做两件事（写盘 + 写内存）
///
/// | 写哪儿 | 为什么 |
/// |---|---|
/// | 内存（`MemoryUserPresence`） | 感知要**立刻**用新值 |
/// | `preferences.json` | 重启后还在 |
///
/// ⚠️ **不能让前端调两次**（`write_preferences` + 这个）：
/// 两次之间有个窗口，一侧成了另一侧没成 ⇒ 界面显示 A、感知用 B。
/// 一个入口 = 不可能漂。
///
/// ⚠️ 返回值是**钳制后**的实际值 —— 前端拿它回写显示，
/// 免得用户拖到 3 秒、界面显示 3 秒而感知按 10 秒算。
#[tauri::command]
pub fn set_user_idle_threshold(
    state: tauri::State<'_, AgentState>,
    secs: u64,
) -> Result<u64, String> {
    let svc = state.get()?;
    svc.set_user_idle_threshold(secs);
    let actual = svc.user_idle_threshold_secs();

    // 落盘失败不影响本次生效（同 `write_preferences` 的判据）——
    // 只在控制台留一行，并照常返回实际值。
    let mut prefs = legion_core::preferences::load(&pref_data_root())
        .ok()
        .flatten()
        .unwrap_or_default();
    prefs.user_idle_threshold_secs = Some(actual);
    if let Err(e) = legion_core::preferences::save(&pref_data_root(), &prefs) {
        eprintln!("[legion] 在场阈值保存失败（本次生效，重启后会丢）：{e}");
    }

    Ok(actual)
}

/// 读回在场状态 —— **badge 和设置页自检行的唯一数据源**。
///
/// # ⚠️ 为什么前端不自己算
///
/// 前端有「最后交互时间」，看起来能自己算出 badge。**不许**：
/// 那样就有两份判据（Rust 一份喂 agent、前端一份画界面），
/// 迟早漂成「badge 说在场、agent 以为你走了」。
/// ⇒ 唯一的计算点在 Rust，前端只渲染。
#[tauri::command]
pub fn user_presence_state(state: tauri::State<'_, AgentState>) -> Result<PresenceView, String> {
    let svc = state.get()?;
    let snap = svc.user_presence_snapshot();
    Ok(PresenceView {
        presence: match snap.presence {
            legion_core::sensing::UserPresence::Present => "present",
            legion_core::sensing::UserPresence::Away => "away",
            legion_core::sensing::UserPresence::Unknown => "unknown",
        }
        .to_string(),
        manual: snap.manual,
        idle_secs: snap.since.map(|d| d.as_secs()),
        threshold_secs: svc.user_idle_threshold_secs(),
    })
}

/// `user_presence_state` 的返回形状。
///
/// ## ⚠️⚠️ `rename_all = "camelCase"` 是**契约**，不是风格（2026-11-26 真机翻车）
///
/// 少了这一行，JSON 出来是 `idle_secs` / `threshold_secs`，而契约
/// （`contract.ts` 的 `userPresenceState.result`）和前端读的是
/// `idleSecs` / `thresholdSecs` ⇒ **两个字段永远是 `undefined`**。
///
/// 后果（都不是报错，是静默错）：
/// - `thresholdSecs` 是 `undefined` ⇒ `thresholdIndex(undefined) = -1`
///   ⇒ 设置页六颗档位**一个都不选中** ⇒ 用户以为「没持久化」
/// - `idleSecs` 是 `undefined` ⇒ `formatDuration(undefined)` 返回 `NaN`
///   ⇒ 自检行显示「最后操作 **NaN** 分钟前」
///
/// ## 为什么所有测试全绿
///
/// **mock adapter 是手写的，它按契约吐 camelCase** ⇒ 快通道（vitest +
/// Chromium）两边互相印证，一路绿灯；真 Rust 的 serde 从来没被比过。
/// 这正是 `command-args.test.ts` 文件头写的「mock 只能对齐契约，看不到 Rust 签名」。
///
/// 同型前科：`#659`（`AccountInfo` 5 个字段静默 undefined）、
/// `#774`（providers DTO 少一行，设置页填了却说没填）。
///
/// ⇒ 除了这一行本身，还配了两道闸门：
/// 1. 本文件的 `presence_view_serializes_to_camel_case`（钉字面量）
/// 2. `src/lib/ipc/ipc-result-shape.test.ts`（扫所有 IPC 返回类型，
///    缺 `rename_all` 直接红）—— 挡下一处，不只是这一处
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceView {
    /// `"present"` / `"away"` / `"unknown"` —— 用字符串而不是数字：
    /// 数字枚举在前后端之间改一次顺序就全错，字符串改不动。
    pub presence: String,
    /// 是手动设的，还是推断出来的（agent 的感知里也用这个区分可信度）。
    pub manual: bool,
    /// 推断出来的空转秒数；手动离开时是 `null`。
    pub idle_secs: Option<u64>,
    /// 当前阈值（设置页自检行显示）。
    pub threshold_secs: u64,
}

/// 数据根 —— 同 `pref_cmds::data_root`。
fn pref_data_root() -> std::path::PathBuf {
    legion_core::paths::Roots::detect().data().to_path_buf()
}

// ─────────────────────── 微信 iLink 入站装配 ───────────────────────

/// 把「哪个伙伴的微信」→ `WeixinAdapter` → **入站 + 出站两条循环** 串起来。
///
/// # 它只做四件事，而且每件失败都说人话
///
/// ```text
/// ① 找主人     扫 profiles/*/secrets/ilink_bot_token，必须**恰好一个**
/// ② 造 adapter  WeixinConfig（base_url 用默认值）+ WeixinAdapter::new
/// ③ 收件人      = token 的持有者（**不 fallback 到总管**，见下面那段）
/// ④ 起两个循环  share_state() 造第二个门，下面同一份 health/sent/context
/// ```
///
/// # 返回值：`Ok(Some)` / `Ok(None)` / `Err` 三态（2026-11-29 改）
///
/// | | 含义 |
/// |---|---|
/// | `Ok(Some(..))` | 两个循环起来了 |
/// | `Ok(None)` | **一个也没绑 —— 正常状态**，调用方安静接受 |
/// | `Err(why)` | 真弄不成（多个 token / 读不了 / adapter 建不起来）|
///
/// ⚠️ 「一个也没绑」**绝不能报成 `Err`**：用户点「断开」之后热重载会走到
///    这里，报成错误的话界面会弹一条看着像出事的红条。分界线是
///    **「这是不是需要人处理的事」** —— 「没人绑」不需要。
///
/// （以前是 `Option`：两种结局描不成三件事，而 `AgentService::new`
///   当年只需要「起 / 不起」，错误文本走 `eprintln!` 就够。热重载把这个
///   假设推翻了 —— 现在有调用方能把原因交给用户。）
///
/// # ⚠️ 为什么找主人是**扫文件**而不是 `secrets::resolve`
///
/// `resolve` 会**兜底到公共层**（`~/.legion/secrets/`）。一旦那份 token
/// 存在，每个 agent 都会“持有”它 —— 「一个微信只能绑一个伙伴」当场失效，
/// 而且失效得很安静：11 个房间都能读到同一把钥匙，谁都以为自己是主人。
///
/// 所以这里只看**它自己房间里那份文件**。「账号归谁」这个问题的答案就是
/// 「文件在谁的房间里」—— 等 token 搬到 host 级那天，这个函数的扫法要换，
/// 而换的时候只有这一处。
///
/// # ⚠️ 多个 token ⇒ 不起，不选一个
///
/// 静默选第一个 = 后半辈子没人发现自己抢了别人的号。报错里列出名字，
/// 让用户自己决定删哪个。
/// 「扫到的 token 名单」→ 「该怎么办」—— 纯函数，为了能测。
///
/// 抽出来的理由就是本单引入的三态语义：零个 / 一个 / 多个 三条分支的真机
/// 入口（`start_weixin_loops`）要读真实 `profiles` 目录、要连网，测不了。
/// 而判断本身不需要那些 —— 把它留在那里，等于本单最关键的那个分叉没判据。
fn pick_owner(
    holders: Vec<(String, String, PathBuf)>,
) -> Result<Option<(String, String, PathBuf)>, String> {
    match holders.len() {
        0 => Ok(None),
        1 => Ok(holders.into_iter().next()),
        n => {
            let names: Vec<&str> = holders.iter().map(|(id, ..)| id.as_str()).collect();
            Err(format!(
                "{n} 个伙伴都有 iLink token：{} —— 一个微信只能绑一个伙伴，删掉多出来的那些",
                names.join("、")
            ))
        }
    }
}

/// 「本进程里还有没有 adapter 在投 `im.wechat`」→「路由登记该留着还是摘掉」。
///
/// 抽出来的理由跟 [`pick_owner`] 是同一个：判据要能测。
///
/// # 判据是「有没有人在投」，不是「这个域名归谁」
///
/// 登记表读成「`im.wechat` 是 weixin 通道的」，那没人投时也该留着；读成
/// 「**此刻有一条路能把它发出去**」，那没人投就必须摘。要命的是这两种读法
/// 在「有 adapter」时表现完全一样，只在没人投时分岔：
///
/// ```text
/// 留着但没人投：
///   send_msg → 两道闸放行 → 落库 queued → 永远没人发（日志一个字都没有）
/// 摘掉：
///   send_msg → 「通道 "weixin" 没装」—— 立刻就看得见
/// ```
///
/// ⇒ fail-closed。让人当场看见报错，好过让人以为发出去了。
///
/// ⚠️ **只在「切换结束」时调**，不要在切换中途调 —— 切换那几十秒里信落
/// `queued` 等新循环起来发，是正常路径，不是「没人投」。
fn settle_weixin_route(listening: bool) {
    if !listening {
        legion_mail::outbound::unregister_domain_route(legion_mail_weixin::UPSTREAM_DOMAIN);
    }
}

/// 起一条 **MCP 通道**的两条循环（入站 + 出站），返回把手。
///
/// 跟 [`start_weixin_loops`] 同一个形状。差别：
///
/// - adapter 是外面 probe 好的（`McpAdapter`，channel 名就在里面）
/// - 收件人 = **装它的那个 agent**（`owner_id`）—— 跟 weixin「一个号只投给主人、
///   没有 fallback」同一个形状：每轮现查 roster，人被删了就报错，不流到别处。
/// - 排他锁按 `profiles/<owner>/mcp-mail-<channel>.lock` 分 —— 同一个 channel 名
///   在进程里只许一条通道（两个 legion 进程扫同一份 MCP 配置时会撞上，#1231 同一本账）
fn start_mcp_channel_loops(
    db: Arc<legion_core::db::Db>,
    owner_id: &str,
    adapter: legion_mail::adapter::McpAdapter<legion_mail::adapter::SharedMcpToolbox>,
) -> Result<
    (
        legion_ides::mail_ingress::IngressHandle,
        legion_ides::mail_outbound::OutboundHandle,
    ),
    String,
> {
    use legion_core::ProfileStore as _;

    let channel = adapter.channel_name().to_string();
    let profiles_root = legion_core::default_profiles_root();

    // ① 收件人 = 装它的那个 agent（每轮现算 —— 同 weixin）
    let roster_root = profiles_root.clone();
    let owner_for_loop = owner_id.to_string();
    let owner: legion_ides::mail_ingress::OwnerSource = Arc::new(move || {
        let roster = FsProfileStore::new(roster_root.clone())
            .list()
            .map_err(|e| format!("列不出 profile：{e}"))?;
        if !roster.iter().any(|p| p.id == owner_for_loop) {
            return Err(format!(
                "MCP 通道绑在 `{owner_for_loop}` 上，但这个伙伴已经不在楼里了 —— \
                 这封来信没有收件人"
            ));
        }
        legion_mail::Address::parse(&format!(
            "{owner_for_loop}@{}",
            legion_mail::Channel::LEGION_DOMAIN
        ))
        .map_err(|e| format!("主人 id `{owner_for_loop}` 拼不成地址：{e}"))
    });

    // ② 排他锁（#1231）：一个 channel 只许一个轮询者。
    //    放在 owner 的 profile 目录里 —— 同一份 MCP 配置无论从哪条路径启动（dev / 打包版）
    //    算出来的路径是同一个。
    let owner_home = FsProfileStore::new(profiles_root.clone())
        .list()
        .map_err(|e| format!("列不出 profile：{e}"))?
        .into_iter()
        .find(|p| p.id == owner_id)
        .map(|p| p.home)
        .ok_or_else(|| format!("找不到 `{owner_id}` 的 profile 目录（锁没处放）"))?;
    let lock_path = owner_home.join(format!("mcp-mail-{channel}.lock"));

    // ③ 两个循环。`McpAdapter` 没有共享状态（没内存幂等表 / 没 context_token），
    //    出站那份 `fork()` 只是 clone 一份 toolbox。
    let outbound_adapter = adapter.fork();
    let ingress = legion_ides::mail_ingress::start(
        Arc::clone(&db),
        Box::new(adapter),
        owner,
        legion_ides::mail_ingress::IngressConfig::default(),
        lock_path,
    )
    .map_err(|held| held.to_string())?;
    let outbound = legion_ides::mail_outbound::start(
        db,
        Box::new(outbound_adapter),
        legion_ides::mail_outbound::OutboundConfig::default(),
    );

    // ④ 「这个域名归我投」—— **两条循环真的起来之后**才登记（同 weixin `:2844`）。
    //    登记早了就是「闸放行、信落库、永远没人发」。
    legion_mail::outbound::register_domain_route(&format!("{channel}.local"), &channel);

    eprintln!("[legion] MCP 通道已起：{channel}（来信投给 {owner_id}）");
    Ok((ingress, outbound))
}

fn start_weixin_loops(
    db: Arc<legion_core::db::Db>,
) -> Result<
    Option<(
        String,
        legion_ides::mail_ingress::IngressHandle,
        legion_ides::mail_outbound::OutboundHandle,
    )>,
    String,
> {
    use legion_core::ProfileStore as _;

    let profiles_root = legion_core::default_profiles_root();
    let profiles = FsProfileStore::new(profiles_root.clone())
        .list()
        .map_err(|e| format!("列不出 profile：{e}"))?;

    // ① 找主人。空文件 = 没登录（而不是“登录了但 token 是空的”）。
    let mut holders: Vec<(String, String, PathBuf)> = Vec::new();
    for p in &profiles {
        let path = p.home.join(legion_mail_weixin::TOKEN_FILE_NAME);
        match std::fs::read_to_string(&path) {
            Ok(raw) => {
                let token = raw.trim();
                if !token.is_empty() {
                    holders.push((p.id.clone(), token.to_string(), p.home.clone()));
                }
            }
            // 「没这个文件」= 这个伙伴没登录微信 —— 正常，不是错误
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                // ⚠️ 读不了 ≠ 没登录。静默跳过的话，一个权限问题会变成
                //    「微信入站没起来但没人知道为什么」。
                return Err(format!("读 {} 失败：{e}", path.display()));
            }
        }
    }

    let Some((owner_id, token, owner_home)) = pick_owner(holders)? else {
        return Ok(None);
    };

    // ①′ 接入点。`config.rs` 自己写着「登录时返回的 `baseurl` 可能不是这个」——
    //     那是适配层的默认值，真值只有登录响应知道。登录（扫码）还没实现，所以现在
    //     没人写这个文件；但消费侧得先接上，否则扫码接好那天还得再改一次装配层。
    //
    //     三种结局分开处理（`parse_base_url` 的文档里那张表）：没有文件 → 默认值，
    //     这是绝大多数情况，不许说话；写坏了 → **用默认值，但要说出来**。
    let base_url_path = owner_home.join(legion_mail_weixin::BASE_URL_FILE_NAME);
    let mut cfg = legion_mail_weixin::WeixinConfig::new(token);
    match std::fs::read_to_string(&base_url_path) {
        Ok(raw) => match legion_mail_weixin::parse_base_url(&raw) {
            Ok(Some(url)) => {
                eprintln!(
                    "[legion] 微信接入点用 {} 里的 {}（不是默认的 {}）",
                    base_url_path.display(),
                    url,
                    legion_mail_weixin::DEFAULT_BASE_URL
                );
                cfg = cfg.with_base_url(url);
            }
            Ok(None) => {}
            Err(why) => eprintln!(
                "[legion] 微信接入点文件不合法，退回默认值 {}（{}：{why}）",
                legion_mail_weixin::DEFAULT_BASE_URL,
                base_url_path.display()
            ),
        },
        // 没这个文件 = 用默认值。这不是错误，绝大多数伙伴都没这文件。
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // 读不了 ≠ 没有。跟 token 那边同一个口径：静默跳过会把权限问题
        // 变成「连着别的地方但没人知道」。
        Err(e) => eprintln!(
            "[legion] 微信接入点文件读不了，退回默认值 {}（{}：{e}）",
            legion_mail_weixin::DEFAULT_BASE_URL,
            base_url_path.display()
        ),
    }

    // ② 造 adapter。`WeixinAdapter::new` 会连网（建自己的 runtime）。
    let adapter = match legion_mail_weixin::WeixinAdapter::new(cfg) {
        Ok(a) => a,
        Err(e) => return Err(format!("造 adapter 失败：{e}")),
    };

    // ③ 收件人 = **token 的持有者**（iLink 是 per-agent 的，煊爷 2026-11-29 拍）。
    //
    // ## 为什么不是「总管」
    //
    // 上游只认最后一次绑定的 token。legion 管不了上游只认哪个，所以唯一自洽的
    // 判据是：**adapter 用哪份 token，就投给哪个人**。换成总管就是把
    // 「号的主人」和「收件人」掰成两件事 —— 而日志里两个名字各说各的，谁也不报错。
    //
    // ## 为什么没有 fallback
    //
    // 那个伙伴被删了 ⇒ 真收不到，不转给总管。用户的账号不应该在她不知情时
    // 流到别人那里 —— 「没人收」是可见的，「别人默默收了」是不可见的。
    //
    // ## 为什么每轮重算
    //
    // 不重算的话，「人在运行中被删」会持续到重启：每轮拉到一批、落库、然后
    // 投给一个不存在的地址 —— 而日志全绿。地址本身必须现拼（重启不了）。
    let roster_root = profiles_root.clone();
    let owner_for_loop = owner_id.clone();
    let owner: legion_ides::mail_ingress::OwnerSource = Arc::new(move || {
        let roster = FsProfileStore::new(roster_root.clone())
            .list()
            .map_err(|e| format!("列不出 profile：{e}"))?;
        if !roster.iter().any(|p| p.id == owner_for_loop) {
            return Err(format!(
                "微信绑在 `{owner_for_loop}` 上，但这个伙伴已经不在楼里了 —— \
                 这封来信没有收件人（把 iLink token 交给别的伙伴后重启）"
            ));
        }
        legion_mail::Address::parse(&format!(
            "{owner_for_loop}@{}",
            legion_mail::Channel::LEGION_DOMAIN
        ))
        .map_err(|e| format!("主人 id `{owner_for_loop}` 拼不成地址：{e}"))
    });

    // ④ 两个循环、一份状态。
    //
    // `share_state()` 造的是**第二个门**，不是第二个 adapter ——
    // 入站持一个、出站持一个，底下是同一份 `health` / `sent` / `context`。
    // 入站的长轮询（18.2s）因此不会把出站锁住。
    let outbound_adapter = adapter.share_state();

    // ④′ 一个 token 只能有一个轮询者（#1231）。
    //
    // ## 为什么锁在 **profile 目录**里，不是全局一把
    //
    // 锁跟着 **token 的归属** 走。两个不同 agent 各绑各的微信，本来就该
    // 各跑一个轮询者 —— 全局一把会把这个合法情形一起挡住。
    // 同一份 token 无论从哪条路径启动（dev / 打包版 / 用户双开）算出来的
    // `owner_home` 是同一个，所以它们真会撞上。
    //
    // ## 为什么拿不到锁是一句话就能看懂的错误
    //
    // 判据 #1231 第 1 条：拒绝启动**并说出来（带 pid）**。这里把
    // [`legion_ides::mail_lock::LockHeld`] 原样变成 `Err(String)` —— 上面两个
    // 调用点都会把这句话原封不动地落到界面上/日志里（`reload_weixin_loops`
    // 甚至把它 `return Err` 给前端），所以用户看到的是「pid=1234 占着」
    // 而不是「微信没起」。
    let lock_path = owner_home.join(legion_ides::mail_lock::LOCK_FILE_NAME);
    let ingress = legion_ides::mail_ingress::start(
        Arc::clone(&db),
        Box::new(adapter),
        owner,
        legion_ides::mail_ingress::IngressConfig::default(),
        lock_path,
    )
    .map_err(|held| held.to_string())?;
    let outbound = legion_ides::mail_outbound::start(
        db,
        Box::new(outbound_adapter),
        legion_ides::mail_outbound::OutboundConfig::default(),
    );

    // ⑤ 「这个域名归我投」—— 登记到出站白名单的运行时路由。
    //
    // ## 为什么非得登记
    //
    // 上游给的地址是 `o9cq…@im.wechat`，后缀不是 `.local` ⇒ `Address::parse`
    // 把它归成 `Scope::Public` + `Channel::Email`。而 `send_msg` 的两道闸都按
    // `channel()` 判 ⇒ 回信一封都发不出去（2026-11-29 探针实测：
    // 「通道 "weixin" 没装（已装：legion）」）。
    //
    // 判据：**哪条路能投只有 adapter 自己知道**。所以由它起来之后登记，
    // 不是配置里手写一行 `install` —— 手写会有「登记了但没人投」的状态：
    // 闸放行、信落库、然后永远躺在 `queued`，日志里一个字都没有（#1206）。
    //
    // ⚠️ 位置就在两个循环真的起来之后：这两个 `start` 不 panic 才算它活。
    legion_mail::outbound::register_domain_route(
        legion_mail_weixin::UPSTREAM_DOMAIN,
        legion_mail::Channel::WEIXIN,
    );

    eprintln!(
        "[legion] 微信已起（账号：{owner_id} 的 token；来信投给 {owner_id}，回信由出站循环发给对方）"
    );
    Ok(Some((owner_id, ingress, outbound)))
}

/// 微信循环装配的**三态语义**（2026-11-29 · 热重载引入）。
///
/// ## 这三条测的是**那条分界线**，不是「函数能不能跑」
///
/// ```text
/// 零个  → Ok(None)  「没人绑」，不需要人管
/// 一个  → Ok(Some)  正常
/// 多个  → Err       坏了，要人删
/// ```
///
/// ⚠️ 把「零个」测成 `Err` 是本单最容易犯的错 —— 症状：用户点「断开」之后
/// 界面弹一条红条，写着「还没有任何伙伴登录过微信」。看着像出事，
/// 其实他刚刚做的就是那件事。
#[cfg(test)]
mod weixin_owner_tests {
    use super::*;

    /// 登记表是**进程级全局状态**，所以这一条必须在一次运行里把两个方向都跑完
    /// —— 拆成两条并行测试会互相踩（一条摘掉时另一条正好在断言它还在）。
    #[test]
    fn the_route_survives_only_while_someone_listens() {
        let d = legion_mail_weixin::UPSTREAM_DOMAIN;
        legion_mail::outbound::register_domain_route(d, legion_mail::Channel::WEIXIN);

        // ① 有 adapter 在投 ⇒ 留着（摘了就是假故障：发得出去的信会报「通道没装」）。
        settle_weixin_route(true);
        assert_eq!(
            legion_mail::outbound::channel_for_domain(d),
            Some(legion_mail::Channel::WEIXIN.to_string()),
            "有 adapter 在投时摘掉登记 ⇒ send_msg 报「通道没装」，是假故障"
        );

        // ② 没人投 ⇒ 必须摘。
        settle_weixin_route(false);
        assert_eq!(
            legion_mail::outbound::channel_for_domain(d),
            None,
            "没人投却还登记着 ⇒ 闸放行、信落 queued、永远不发，日志一个字都没有"
        );
    }

    fn holder(id: &str) -> (String, String, PathBuf) {
        (
            id.to_string(),
            format!("token-of-{id}"),
            PathBuf::from(format!("C:/profiles/{id}")),
        )
    }

    #[test]
    fn nobody_bound_is_ok_none_not_an_error() {
        match pick_owner(vec![]) {
            Ok(None) => {}
            Ok(Some((who, ..))) => panic!("空名单不该挑出人，却挑出了 {who}"),
            Err(why) => panic!("「没人绑」是正常状态，不该报错：{why}"),
        }
    }

    #[test]
    fn exactly_one_is_ok_some_and_carries_its_home() {
        let got = pick_owner(vec![holder("leevirs")]).expect("一个 token 不该报错");
        let (who, token, home) = got.expect("一个 token 应该挑出人来");
        assert_eq!(who, "leevirs");
        assert_eq!(token, "token-of-leevirs");
        // home 必须跟着走 —— 装配时要它那里的 `secrets/ilink_base_url`
        assert_eq!(home, PathBuf::from("C:/profiles/leevirs"));
    }

    #[test]
    fn two_is_an_error_that_names_both() {
        let err = pick_owner(vec![holder("xiaoyue"), holder("leevirs")])
            .expect_err("多个 token 必须报错，不能静默选一个");
        assert!(err.contains("xiaoyue"), "报错要点名，实际：{err}");
        assert!(err.contains("leevirs"), "报错要点名，实际：{err}");
        assert!(err.contains("2 个"), "报错要说几个，实际：{err}");
    }
}

#[cfg(test)]
mod serialize_tests {
    use super::*;

    // ============ ⭐ 在场感知 IPC 返回形状（#155，2026-11-26 真机翻车）============

    /// `PresenceView` 必须以 **camelCase** 落成 JSON。
    ///
    /// ## 这条测的是什么
    ///
    /// 不是「能不能序列化」（那个永远能），是**键名字面量**。
    /// 2026-11-26 真机：漏了 `rename_all = "camelCase"` ⇒ JSON 是
    /// `idle_secs` / `threshold_secs`，前端读 `idleSecs` / `thresholdSecs`
    /// ⇒ 两个字段全是 `undefined` ⇒ 设置页六档一个不选中 + 自检行显示
    /// 「最后操作 NaN 分钟前」。
    ///
    /// ## 为什么写全字面量而不是循环检查
    ///
    /// 断言要能**读出事故**：`assert_eq!(v, json!({...}))` 红了以后，
    /// 报错里直接能看到「期望 `idleSecs`，实际 `idle_secs`」。
    /// 用 `assert!(v.get("idleSecs").is_some())` 只能告诉你「少了」。
    ///
    /// ⚠️ 负向验证过：删掉 `#[serde(rename_all = "camelCase")]` 这行，这条红。
    #[test]
    fn presence_view_serializes_to_camel_case() {
        let v = serde_json::to_value(PresenceView {
            presence: "away".into(),
            manual: false,
            idle_secs: Some(47),
            threshold_secs: 600,
        })
        .expect("PresenceView 应能序列化");

        assert_eq!(
            v,
            serde_json::json!({
                "presence": "away",
                "manual": false,
                // ⚠️ 下面两个键就是事故现场 —— 少 `rename_all` 时会变
                //    `idle_secs` / `threshold_secs`，而前端读的是这两个。
                "idleSecs": 47,
                "thresholdSecs": 600,
            })
        );
    }

    /// `idleSecs` 为 `None` 时必须是 **`null`**，不能整个键消失。
    ///
    /// ⚠️ 前端判据是 `v.idleSecs === null`（严格等于），用来区分
    /// 「手动离开 ⇒ 没有空转概念」和「有值」。字段若被 serde 省掉，
    /// 前端拿到的是 `undefined` ⇒ `undefined === null` 为假 ⇒ 会走到
    /// `formatDuration(undefined)` ⇒ `NaN`。
    /// 也就是 `skip_serializing_if` 一旦加到 `idle_secs` 上，就会重新造出
    /// 一模一样的「NaN 分钟前」。
    #[test]
    fn presence_view_keeps_null_idle_secs() {
        let v = serde_json::to_value(PresenceView {
            presence: "away".into(),
            manual: true,
            idle_secs: None,
            threshold_secs: 600,
        })
        .expect("PresenceView 应能序列化");

        assert_eq!(v["idleSecs"], serde_json::Value::Null);
        assert!(
            v.as_object().unwrap().contains_key("idleSecs"),
            "`idleSecs` 键不能消失 —— 前端用 `=== null` 区分手动离开"
        );
    }

    // ============ ⭐ 归属（issue #156）============

    /// `with_owner` 必须**只加一个键**，其余字段一个不动。
    ///
    /// ⚠️ 负向验证过：把 `obj.insert("agentId", ...)` 那两行删掉，这条会红
    /// （`v["agentId"]` 变 `Null`）。这正是 #156 的病 ——
    /// 事件没有归属，前端只能猜，猜错就是串台。
    #[test]
    fn with_owner_adds_agent_id_and_keeps_every_other_field() {
        let e = AgentEvent::Delta {
            turn_id: "t1#7".into(),
            iter: 2,
            text: "你好".into(),
        };
        let v = with_owner(&e, "t1");

        assert_eq!(v["agentId"], serde_json::json!("t1"));
        // 老字段一个都不能少（前端 `applyEvent` 全靠它们）
        assert_eq!(v["type"], serde_json::json!("delta"));
        assert_eq!(v["turnId"], serde_json::json!("t1#7"));
        assert_eq!(v["iter"], serde_json::json!(2));
        assert_eq!(v["text"], serde_json::json!("你好"));
    }

    /// 每个变体都要带上归属 —— 不只是 `delta`。
    ///
    /// ⚠️ 为什么这条不能省：`turnStart` 是**唯一会无条件 append 一条消息**的分支
    /// （`reducer.ts`）。它要是漏了 `agentId`，串台就从它发生。
    #[test]
    fn with_owner_covers_turn_start_too() {
        let e = AgentEvent::TurnStart {
            turn_id: "t2#3".into(),
        };
        let v = with_owner(&e, "t2");
        assert_eq!(v["agentId"], serde_json::json!("t2"));
        assert_eq!(v["type"], serde_json::json!("turnStart"));
        assert_eq!(v["turnId"], serde_json::json!("t2#3"));
    }

    /// 归属**不改变** `turnId` —— 两个字段各说各的。
    ///
    /// `turnId` 本来就带 agent 前缀（`{agent}#{turn}`），但那是**字符串格式**，
    /// 靠解析它取身份等于把隐含约定当契约。`agentId` 是显式的那个。
    #[test]
    fn with_owner_does_not_rewrite_turn_id() {
        let e = AgentEvent::Done {
            turn_id: "adai#1".into(),
            elapsed_ms: None,
            last_finish: None,
            usage: None,
        };
        let v = with_owner(&e, "adai");
        assert_eq!(v["turnId"], serde_json::json!("adai#1"));
        assert_eq!(v["agentId"], serde_json::json!("adai"));
    }

    /// ⚠️⚠️ **`None` 必须序列化成一整个缺失的字段，不是 `null`。**
    ///
    /// 前端契约用 `undefined` 表示「没测到」（`elapsedMs?: number`），
    /// 而 JS 里 `null !== undefined` 是 **true** ——
    /// 所以 `null` 会被前端当成「有值」，渲染出 `0ms` 或空思维链。
    ///
    /// 这条测试守的是 serde 的 `skip_serializing_if`：
    /// 谁把它删了（看着像无用的注解），这里会红。
    #[test]
    fn none_becomes_missing_field_not_null() {
        let dto = StoredMessageDto {
            role: "user".into(),
            origin: None,
            content: "hi".into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: None,
        };
        let json = serde_json::to_string(&dto).unwrap();

        assert!(
            !json.contains("null"),
            "不该出现 null：前端会把它当成「有值」。实际：{json}"
        );
        assert!(
            !json.contains("reasoning"),
            "None 的字段应当整个消失。实际：{json}"
        );
        assert!(json.contains("\"content\":\"hi\""));
    }

    /// `Some` 正常输出（别为了去 null 把有值的也丢了）。
    #[test]
    fn some_is_serialized_normally() {
        let dto = StoredMessageDto {
            role: "assistant".into(),
            origin: Some("injected".into()),
            content: "".into(),
            parts: vec![],
            reasoning: Some("想一下".into()),
            tool_calls: vec![],
            tool_call_id: Some("c1".into()),
        };
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"reasoning\":\"想一下\""));
        assert!(json.contains("\"toolCallId\":\"c1\""));
    }

    /// turn 的 elapsedMs 同理 —— 这就是「耗时小戳消失」那条链的一环。
    #[test]
    fn turn_elapsed_none_is_absent() {
        let dto = TurnBriefDto {
            id: "t1#1".into(),
            cursor: 1,
            agent_id: "t1".into(),
            started_at: "2026-10-27T12:00:00Z".into(),
            last_finish: None,
            elapsed_ms: None,
            end_reason: None,
            first_user: "q".into(),
            last_reply: None,
            message_count: 2,
        };
        let json = serde_json::to_string(&dto).unwrap();
        assert!(!json.contains("elapsedMs"), "没测到就不该出现这个字段");
        assert!(!json.contains("endReason"));
        assert!(!json.contains("null"));
    }

    /// 有耗时时正常输出。
    #[test]
    fn turn_elapsed_some_is_present() {
        let dto = TurnBriefDto {
            id: "t1#1".into(),
            cursor: 1,
            agent_id: "t1".into(),
            started_at: "2026-10-27T12:00:00Z".into(),
            last_finish: None,
            elapsed_ms: Some(1234),
            end_reason: Some("aborted".into()),
            first_user: "q".into(),
            last_reply: None,
            message_count: 2,
        };
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"elapsedMs\":1234"));
        assert!(json.contains("\"endReason\":\"aborted\""));
    }

    /// ⚠️ `TurnDto`（**一轮详情**）也必须有同样的语义。
    ///
    /// 第一次写这组测试时**漏了它** ⇒ 去掉 `skip_serializing_if` 测试照样绿。
    /// 那是假闸门：详情页读到 `elapsedMs: null` 一样会渲染成 `0ms`。
    /// 判据：**每个 Option 字段的 DTO 都要有一条**，不能只测「代表性」的那个。
    #[test]
    fn turn_dto_none_is_absent() {
        let dto = TurnDto {
            id: "t1#1".into(),
            agent_id: "t1".into(),
            started_at: "2026-10-27T12:00:00Z".into(),
            last_finish: None,
            elapsed_ms: None,
            end_reason: None,
            error: None,
            usage: None,
            cursor: 0,
            messages: vec![],
        };
        let json = serde_json::to_string(&dto).unwrap();
        assert!(!json.contains("elapsedMs"), "实际：{json}");
        assert!(!json.contains("endReason"), "实际：{json}");
        assert!(!json.contains("error"), "实际：{json}");
        assert!(
            !json.contains("null"),
            "任何 null 都会被前端当成有值：{json}"
        );
    }

    #[test]
    fn turn_dto_some_is_present() {
        let dto = TurnDto {
            id: "t1#1".into(),
            agent_id: "t1".into(),
            started_at: "2026-10-27T12:00:00Z".into(),
            last_finish: None,
            elapsed_ms: Some(4200),
            end_reason: Some("failed".into()),
            error: Some("炸了".into()),
            usage: None,
            cursor: 0,
            messages: vec![],
        };
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"elapsedMs\":4200"));
        assert!(json.contains("\"endReason\":\"failed\""));
        assert!(json.contains("\"error\":\"炸了\""));
    }
}

#[cfg(test)]
mod origin_dto_tests {
    use super::*;
    use legion_core::domain::chat::{ChatMessage, ChatOrigin, ChatRole};

    fn msg(origin: Option<ChatOrigin>) -> ChatMessage {
        ChatMessage {
            role: ChatRole::User,
            origin,
            content: "这三张图分别是什么颜色？".into(),
            parts: Vec::new(),
            reasoning: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    /// ⭐⭐ **核心判据：`origin` 必须活着穿过壳层这一关。**
    ///
    /// 2026-11-05 真机踩到：这个 DTO 原来**没有 `origin` 字段**，于是链路变成
    ///
    /// ```text
    /// 库里 origin='injected' ✅ → ChatMessage.origin=Injected ✅
    ///   → 这个 DTO ❌ 丢了 → 前端拿到 undefined
    ///   → history.ts 里 `undefined !== "injected"` ⇒ 不跳过 ⇒ 渲染成用户气泡
    /// ```
    ///
    /// 用户看到一个自己从没打过的蓝色气泡（vision 工具的 `Reflow.text`）。
    ///
    /// ⚠️ 这个 bug 之所以能藏住：`legion-ides/src/chat_log_hook.rs` 有一条
    /// `translate_carries_origin_both_ways` 测过 origin —— 但它测的是
    /// **core → ChatMessage** 那一层。**壳里这个 DTO 又丢了一次，而那层没测试。**
    ///
    /// 弄坏它：把 `origin: m.origin.map(...)` 删掉 ⇒ 这条红。
    #[test]
    fn origin_survives_the_shell_dto() {
        let injected = StoredMessageDto::from(msg(Some(ChatOrigin::Injected)));
        assert_eq!(
            injected.origin.as_deref(),
            Some("injected"),
            "注入消息的 origin 必须在壳层活着 —— 丢了前端就把它画成用户气泡"
        );

        let user = StoredMessageDto::from(msg(Some(ChatOrigin::User)));
        assert_eq!(user.origin.as_deref(), Some("user"));
    }

    /// 字面量必须跟前端 `StoredOrigin`（`"user" | "injected"`）逐字对上。
    ///
    /// ⚠️ 别用 `format!("{:?}").to_lowercase()` —— 那靠 Debug 实现，
    /// 哪天有人改枚举名就静默变了，而且测试也一起静默通过。
    #[test]
    fn origin_literals_match_the_frontend_contract() {
        let json =
            serde_json::to_value(StoredMessageDto::from(msg(Some(ChatOrigin::Injected)))).unwrap();
        assert_eq!(
            json["origin"], "injected",
            "JSON 里必须是字符串 \"injected\"，跟前端 StoredOrigin 对上"
        );
    }

    /// 老数据（v4 之前没存过 origin）⇒ **字段不存在**，不是 `null`。
    ///
    /// ⚠️ 前端契约写的是 `origin?: StoredOrigin` —— `undefined` 表示「不知道」。
    /// 给 `null` 的话 `origin === "injected"` 仍然是 false（行为碰巧一样），
    /// 但 `"origin" in m` 会是 true ⇒ 前端没法区分「不知道」和「明确是 null」。
    /// **不要给不知道的事实编一个默认值。**
    #[test]
    fn unknown_origin_is_absent_not_null() {
        let json = serde_json::to_value(StoredMessageDto::from(msg(None))).unwrap();
        assert!(
            json.get("origin").is_none(),
            "老数据不该有 origin 键（要 undefined 不要 null）：{json}"
        );
    }
}

// ══════════════════════════════════════════════════════════════
//  profile → AgentSpec 的 git 身份搬运（#848 / #1078，2026-11-26 断链）
// ══════════════════════════════════════════════════════════════

#[cfg(test)]
mod git_identity_wiring_tests {
    use super::*;
    use legion_core::paths::Roots;

    /// 造一棵**临时**的 legion 树，返回 (roots, 清理句柄)。
    ///
    /// ⚠️ 全程**不写进程环境**（#1015 / #1038 的纪律）：`Roots::new(data, output)`
    /// 是纯函数，不读 `HOME`。这是 `spec_for` 能被判据覆盖的前提。
    fn temp_tree(tag: &str) -> (Roots, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "legion-git-wiring-{}-{}-{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let roots = Roots::new(base.join("data"), base.join("out"));
        (roots, base)
    }

    /// 在临时树里造一个带 `legion.toml` 的 agent。
    fn write_profile(roots: &Roots, id: &str, toml: &str) {
        let home = roots.profile(id);
        std::fs::create_dir_all(&home).expect("建 profile 目录");
        std::fs::write(home.join("legion.toml"), toml).expect("写 legion.toml");
    }

    /// ⭐⭐ 走完 `spec_for_in` 全程：`legion.toml` 的三个 git 字段都要到 spec 上。
    ///
    /// ## 这条守的是哪件事
    ///
    /// **不是**搬运函数写得对不对（那个有自己的一条），是 **`spec_for` 有没有调它**。
    /// 2026-11-26 的断链现场就是这个：`git_email` 接了，`git_username` /
    /// `git_remote_base` 既没读也没装，而下游（`AssembleOpts` → `LegionScope` →
    /// `BashTool` → `GIT_CONFIG_*`）每一个环节都通着 —— 用户在 `legion.toml`
    /// 里配了也一律 `None`，bash 一条凭据配置都不注，静默继续借共享凭据库里
    /// 别人的身份，同时每条 git 远程命令还顶着「你没配」的警告。
    ///
    /// ⚠️ 第一版判据直接调搬运函数、绕开了 `spec_for_in`，于是「把调用删掉」
    /// 这个变异**全绿** —— 漏掉的正是原 bug 本身。所以这里必须从 `spec_for_in`
    /// 进，宁可多建一棵临时树。
    #[test]
    fn spec_for_wires_all_three_git_fields() {
        let (roots, base) = temp_tree("full");
        write_profile(
            &roots,
            "t1",
            "git_email = \"t1@legion.local\"\n\
             git_username = \"t1\"\n\
             git_remote_base = \"http://gitea.example:3000\"\n",
        );

        let s = spec_for_in(&roots, "t1", Vec::new()).expect("该能造出 spec");
        assert_eq!(s.git_email(), Some("t1@legion.local"));
        assert_eq!(
            s.git_username(),
            Some("t1"),
            "git_username 没从 profile 走到 spec —— bash 里永远注不出凭据，配置等于白写"
        );
        assert_eq!(
            s.git_remote_base(),
            Some("http://gitea.example:3000"),
            "git_remote_base 没走到 spec —— 拼不出 credential.<host>.username 段名"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⚠️ 反向控制：`legion.toml` 里一个都没写 ⇒ spec 上一个都不许有。
    ///
    /// 判据必须能分清「没搬」和「搬了个默认值」—— 编一个「看起来对」的用户名
    /// 正是 #848 的病根：它会静默命中凭据库里别人的那条记录。
    #[test]
    fn spec_for_invents_nothing_when_profile_is_silent() {
        let (roots, base) = temp_tree("empty");
        write_profile(&roots, "t1", "model = \"auto/deepseek-flash\"\n");

        let s = spec_for_in(&roots, "t1", Vec::new()).expect("该能造出 spec");
        assert_eq!(s.git_email(), None);
        assert_eq!(s.git_username(), None, "编了默认用户名 = 静默借人凭据");
        assert_eq!(s.git_remote_base(), None, "编了默认 host 段 = 静默借人凭据");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 只配了一半 ⇒ 原样装上去，**不替它补齐另一半**。
    ///
    /// 「配不齐就一条都不注」是 `git_identity_env` 的判断；这里要是先补齐，
    /// 下游那条「不配齐就不碰」就永远走不到 —— 而且补出来的 host 段会把
    /// 别的站点的凭据一起改掉（#1039 实测踩过）。
    #[test]
    fn spec_for_does_not_complete_a_half_configured_pair() {
        let (roots, base) = temp_tree("half");
        write_profile(&roots, "t1", "git_username = \"t1\"\n");

        let s = spec_for_in(&roots, "t1", Vec::new()).expect("该能造出 spec");
        assert_eq!(s.git_username(), Some("t1"));
        assert_eq!(
            s.git_remote_base(),
            None,
            "不许替用户编一个 host 段 —— 编出来的会静默改掉别的站点的凭据"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 搬运函数本身的三条边界（它是判据的**辅助**，不是替代）。
    ///
    /// ⚠️ 这三条**守不住 `spec_for` 断链**（直接调函数，绕开调用点）——
    /// 上面第一条才守得住。留着是因为它能分清是「哪一半」错的：
    /// 搬运错了 vs 根本没调用。两条都红 = 搬运错；只有上面红 = 没调用。
    #[test]
    fn helper_skips_none_and_never_invents() {
        let spec = AgentSpec::new(
            legion_core::domain::AgentIdentity {
                id: "t1".into(),
                home: std::path::PathBuf::from("/nonexistent/profiles/t1"),
                workspace: std::path::PathBuf::from("/nonexistent/workspace/t1"),
            },
            std::path::PathBuf::from("/nonexistent/profiles/t1/config.toml"),
            Vec::new(),
            Vec::new(),
            None,
        );
        let plain = with_profile_git_identity(spec, None);
        assert_eq!(plain.git_username(), None);
        assert_eq!(plain.git_remote_base(), None);
        assert_eq!(plain.git_email(), None);
    }
}

/// #1678 C2 判据 10：生产路径**真的把偏好根传给了传呼泵**。
///
/// 没有它：壳传 `None` ⇒ 泵永远用 cfg 里那份 30 天 ⇒ 用户改档位永远不生效，
/// 而所有测试照样全绿（测试路径本来就不现读偏好）。
///
/// ⚠️ 针放在这个文件自己的 `#[cfg(test)]` 里（`include_str!("agent_cmds.rs")` 自读）——
/// 全仓 8 个 `include_str!` 都是本 crate 内；从别的 crate 写 `../../legion-webui/…`
/// 能编，但这边目录一动就编译错。
/// ⚠️ 针是**拼出来的**：`include_str!` 连本测试的源码一起读 ⇒ 写成一个字面量会自己命中自己。
/// ⚠️ 针只写子串、**不带 `host.`**：那行加第三参之后必折成竖排（参数总宽 > `fn_call_width`）。
/// 断言文案里也不许把这串原样写出来。
#[cfg(test)]
mod mail_pump_prefs_root_tests {
    #[test]
    fn shell_passes_the_preferences_root_to_the_mail_pump() {
        const SRC: &str = include_str!("agent_cmds.rs");
        let needle = ["preferences_root()", ".", "cloned()"].concat();
        assert!(
            SRC.contains(&needle),
            "壳没把偏好根交给传呼泵 —— 用户改了「消息附件缓存超时清理」会在真机上永不生效"
        );
    }
}
