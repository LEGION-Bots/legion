//! legion ⇄ ides-core 适配器。
//!
//! # 这一层只做翻译，不做决策
//!
//! 判据（AGENTS.md §3「壳归壳」）：这里每一行都应该是
//! **格式转换 / 生命周期管理**。一旦出现业务 `if`，就越线了。
//! 每个 `if` 都要问一句：「这是格式问题，还是业务问题？」
//!
//! # 依赖方向（不能反）
//!
//! ```text
//! legion-core  ←  legion-ides  →  ides-core
//! （我们的 trait）   （只有这里同时认识两边）
//! ```
//!
//! ⚠️ **不让 `ides-core` 实现我们的 trait** —— 那会反过来依赖 legion-core。
//! 我们写代理包住它：`impl AgentHost`，内部持有 `ides_core::Agent`。
//!
//! # 契约由本 crate 的集成测试钉住
//!
//! 详见 `tests/`（探针从 `/tmp/legion-multiagent-probe` 搬来，2026-10-24）。

pub mod account;
pub mod account_tool;
pub mod agent_tool;
// ⭐ 云账户（issue #472）：生产环境的 CredentialSource。
// ⚠️ 跟 `account::FakeAccount` 是一对 —— 开发读 .env，生产走登录。
pub mod assembly;
pub mod audit_tool;
/// ⭐ **入口共用的「开机装配」**（#1738）—— 桌面壳与将来的 CLI 共用这一份：
/// 凭据源 · profile→AgentSpec · 开库+迁移 · provider 凭据 · 起 local_server+LLM router。
/// ⚠️ 以前这些是 `src-tauri` 里的私有 fn；搬来是为了另一个入口不用照抄（抄漏 = 静默不生效）。
/// ⭐ **部门白板的出站通知**（#1748 / P2）—— 工具与 P3 command 共用这一份。
pub mod board_notify;
/// ⭐ **部门白板四工具**（#1748 / P2）—— `legion_board_*` 的执行体。
pub mod board_tool;
pub mod boot;
pub mod browser_session;
pub mod browser_tool;
pub mod browser_tool_ex;
/// Phase3 · 右栏 toolbar 的导航控制面（壳 command 调，不是 agent tool）。
pub mod cast_control;
/// Phase3 · C 阶段：投屏输入回传（点/滚/打字 → 真实 CDP Input 事件）。
pub mod cast_input;
/// Phase2 · 右栏投屏执行体（壳 command 调，不是 agent tool）。
pub mod cast_tool;
/// Phase3 · E 视口地基：面板尺寸 → 浏览器窗口尺寸（壳 command 调，不是 agent tool）。
pub mod cast_viewport;
pub mod chat_adapter;
pub mod chat_log_hook;
pub mod datapro_tool;
pub mod desktop_tool;
pub mod dgc_account;
pub mod fetch_tool;
pub mod fs_tools;
pub mod host;
/// ⭐ **MCP 注册表** —— 「这个 agent 当前拥有哪些 MCP server」。
///
/// ⚠️ **注册 ≠ 生效**：注册只记一笔（内存态），真正 `toolset.add()` 发生在
/// **turn 开始**（`WorkbenchRefreshHook`）。两者的分界就是 prompt cache 的命脉。
pub mod mcp_registry;

/// **MCP 清单源** —— 把注册表 + 启动器接到 HUD 上（issue #173）。
///
/// ⚠️ 为什么不并进 `mcp_registry`：那个只回答「谁拥有什么」，
/// 这个回答「**拥有 + 现在什么状态**」，需要 `McpManager`（在 core）。
/// 两件事分开放，读的人不用猜。
pub mod mcp_inventory;

/// ⭐ **ASR / TTS / OCR 的执行体与地基**（issue #1490）。
///
/// `media_common` 装三个共用的那一层（multipart / 响应头计费 / 超时 / 落盘 / 错误映射），
/// 三个 `*_tool` 各自只写「本端点的参数与渲染」。
/// 判据：共用层里任何一份复制成三份都会漂，而漂了不报错（用户只会看到“本次消耗未知”）。
pub mod asr_tool;
pub mod capability_sync;
/// ⭐ `legion_chat_dump` —— 把一天的聊天记录落成文件、只回路径（issue #755）。
///
/// ⚠️ 不是检索工具：分词 / 日期 query / 分页 / 按工具筛这些**都不做** ——
/// `grep` 本来就有，而且不丢信息。
pub mod chat_dump_tool;
/// ⭐ 入站循环 —— 把外部通道上的信拉进邮局（`poll_into` 的唯一生产调用点）。
/// 只认 `MailAdapter` 契约，不认识微信 —— 所以不把 `wechat-ilink` 拖进这个 crate。
pub mod mail_ingress;
/// ⭐ 进程级排他锁 —— 保证一个 token 只有一个轮询者（#1231）。
///
/// 单独一个模块而不是塞进 `mail_ingress`：将来 `mail_outbound` 如果需要
/// 「一个账号只有一个发信循环」，用的是同一把刀，不用抄一份实现。
pub mod mail_lock;
/// ⭐ 出站循环 —— 把库里「要发到外部世界」的信交给 adapter（`MailAdapter::send`
/// 的唯一生产调用点）。
///
/// 跟 `mail_ingress` 是一对：一个收、一个发。都不认识微信。
pub mod mail_outbound;
/// ⭐ 传呼泵的**驱动** —— 循环 + 地址→agent 映射。
/// 策略（该叫谁 / 打包 / 退避 / 冷却）全在 `legion-mail`，这里只接真实宿主。
pub mod mail_pump;
pub mod mail_tool;
/// **`legion_mcp` 的执行体** —— agent 自己装 / 卸 / 挂 / 摘 MCP（issue #175）。
///
/// ⚠️ 声明在 `legion_core::domain::mcp_tools`（唯一事实源），这里只实现，
/// 用 `platform_spec()` 读声明 —— **绝不抄第二份**。
pub mod mcp_manager_tool;
pub mod media_common;
pub mod memory_tools;
pub mod memory_view;
pub mod ocr_tool;
pub mod process_tools;
pub mod schedule_runner;
pub mod schedule_tool;
pub mod scope;
pub mod sensing_hook;
/// 感知数据源适配器（#354）：把 `ProfileStore` / host 忙闲接到 `sensing` 的 trait 上。
pub mod sensing_sources;
pub mod show_tool;
/// ⭐ **Todo 工具的执行体**（2026-12-03 开个头：只接 `delete` 一条）。
///
/// ## 为什么先接这一条
///
/// 它是软闸（`may_delete`）唯一可验证的入口 —— 不接，「agent 只能删自己建的」
/// 就是一句没人调、没人守的话。其余 8 条在 `toolset_coverage.rs` 里
/// 仍是**明账豁免**（`DEFERRED_COUNT`），到第三阶段整体接。
pub mod todo_notify;
pub mod todo_tool;
pub mod tool_audit;
pub mod tools;
/// **上游类型 → legion 类型**的纯翻译（一个转换多处用，抄两份必漂移）。
pub mod translate;
pub mod tts_tool;
pub mod turn_origin;
/// LLM 调用的缓存命中观测 —— **release 里也在，但默认不落盘**。
///
/// ⚠️ **release 里也编进去**（不再用 `#[cfg(debug_assertions)]`）。
///
/// 一开始我做成编译期删代码，结果踩到了**判据挑错方向**：
/// 要量效果的人跑的就是 release 包，而 release 里连模块都没有 ⇒
/// 这把尺子只能在自己机器的 `cargo test` 里用，量不到真问题。
///
/// 判据原话是「**凭空刷用户的硬盘**」——那是个音量问题，不是存在问题。
/// 正确解法是跟全栈**同一套机制**：`tracing::info!` + `LogLevel` 过滤。
/// release 默认 `Warn`（`LogLevel::default_for_build`）⇒ **info 自动被挡住，不落盘**；
/// 要量的时候 `LEGION_LOG=info` 启动即可，不新造开关。
///
/// ⇒ 保证从「编译期不存在」换成「运行期级别挡住」，
///   守这条保证的测试是 `tests/usage_trace_e2e.rs::info_is_silent_at_release_default_level`。
pub mod usage_trace;
/// ⭐ **用户本人的回信**（2026-12-26）——「你的消息」详情弹窗底部那个回复框的后端。
///
/// 以保留地址 `user@legion.local` 的名义回给原信 `from`；`in_reply_to` 挂原信 id。
pub mod user_mail;
/// ⭐ `legion_vision` —— 让 agent 自己看图（issue #194，亲看回流）。
pub mod vision_tool;
pub mod watchdog_probe;
pub mod watchdog_tool;
/// ⭐ **webhook → 传呼的落信那一步**（#1534）—— `Inbound` → `legion_mail::post::post`。
pub mod webhook_inbox;
pub mod websearch_tool;
pub mod workbench_refresh;
pub mod workbench_tool;

pub use account::ProvidersCredentials;
pub use assembly::{
    assemble_agent, assemble_agent_with_refresh, assemble_streaming,
    assemble_streaming_with_refresh, memory_db_path, open_memory, open_memory_in_ram,
    spawn_runtime, AssembleOpts, Assembled, ChatLogTarget, LlmRole, PaidCapabilitySpec,
    RefreshSpec,
};
pub use chat_adapter::ChatAdapter;
pub use host::{system_prompt_for, system_prompt_for_test, IdesAgentHost};
pub use tools::{legion_toolset, ToolDeps};
