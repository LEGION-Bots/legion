//! **数据变更通知** —— 谁改了哪个域的数据，告诉前端一声。
//!
//! ## ⭐ 为什么需要这个（2026-10-21 煊）
//!
//! > 「有副作用的 action 应该会触发 todo 业务层发出消息，供表现层订阅刷新自己。」
//!
//! 数据住在 Rust（SQLite），界面在前端进程。**改了数据不会自动同步** ——
//! agent 通过 tool 加了一条待办，用户正开着 todo 面板 ⇒ **他看不见**。
//!
//! 「agent 说它加了、用户却看不到」**比没做还糟**。
//!
//! ## 为什么必须跨进程，不能只用前端事件总线
//!
//! | | `legion_theme`（已删） | `todo` |
//! |---|---|---|
//! | 数据住哪 | **前端**（DOM / localStorage） | **Rust**（SQLite） |
//! | 改的人 | 前端 | 执行体在 Rust |
//! | 能走 `lib/events/bus.ts` 吗 | ✅ | ❌ **够不着** |
//!
//! ⇒ 前端总线解决不了这件事，必须走 Tauri 的 emit。
//!
//! ## 为什么在壳里 emit（而不是业务层）
//!
//! 铁律：`legion-core` **不碰 tauri**（判据：`cargo test -p legion-core` 能单跑）。
//! 而 `AppHandle` 是 tauri 的类型 ⇒ **业务层结构上拿不到**，也不该拿。
//!
//! ⇒ 分工：**业务层改数据、返回「变了什么」**；**壳负责把这个事实翻译成事件**。
//! 这是格式转换，不是业务判断 —— 符合「壳只转发」。
//!
//! ⚠️ 将来的执行体（`legion-ides`）改完数据也调这里 —— **同一套机制，不另开一条路**。
//!
//! ## 为什么"全量刷新"而不是"增量更新"
//!
//! 事件只带「哪个域变了」，不带「变了哪一条」。
//!
//! 判据（煊 2026-10-21）：**「数据量很小，直接刷新问题不大」**。
//!
//! 反过来（事件带 `itemId` + 前端局部更新）要求前端维护一份增量逻辑，
//! **那份逻辑一旦跟真实数据漂移，就是「界面显示的和库里不一样」—— 最难查的一类 bug**。
//!
//! ⇒ 先简单，真慢了再说。

use serde::Serialize;

/// 事件名（前端 `contract.ts` 的 `Events` 里必须有一条同名的）。
///
/// ⚠️ **一条通用事件，不是每个域一条**
/// （`todo:changed` / `mail:changed` / …）。
///
/// 理由：payload 里已经带了 `domain`，而**加一个新的平台模块不该改事件契约** ——
/// 前端照旧收到，按 `domain` 分发到各自的 store 就行。
pub const EVENT_DOMAIN_CHANGED: &str = "domain:changed";

/// 谁改的。
///
/// ⚠️ 前端**现在**不靠它做判断（一律刷新），但它是**给将来留的事实**：
/// 比如「agent 改的时候要不要提示一句」，或者排查「这条改动是谁干的」。
///
/// ## ⭐ 三个变体现在**都有自己的构造点**（2026-12-03）
///
/// 一一对应，不是巧合 —— 三个入口就是三种「谁改的」：
///
/// | 变体 | 构造点 | 为什么是这个值 |
/// |---|---|---|
/// | `User` | `todo_cmds.rs::notify_after` | 调用方是 Tauri command（webview），**只有人能发** |
/// | `Agent` | 🔴 `todo_notifier.rs`（2026-12-03 阶段三之后补） | agent 走 tool 执行体，**前端只能靠这条** |
/// | `System` | #890：后台线程重拉 `models-cache.json` | 改动发生时前端**并不知道**（后台线程 + 看网络） |
///
/// ⚠️ `Agent` 这个变体曾经**挂了将近两个月没有构造点**，上面原本写着「接口先定死，
/// 实现等执行体」。等到 9 条 todo 工具真接上了，事件却**没跟着接** ——
/// 结果是「agent 说它加了一条，用户开着面板看不见」。
/// ⇒ 教训：**「先把接口留着」得有个到期日**。留着的变体如果没人记录它欠什么，
/// 就会一直在那里、看起来像已实现。
///
/// 所以下面那句 `allow(dead_code)` 也一并去掉了 —— 三个变体全都有构造点，
/// 将来谁把它弄回「无构造点」，编译器会喊。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangedBy {
    /// 人在界面上点的（前端自己也知道，会自己刷；这里是给日志/排查用）
    User,
    /// agent 通过 tool 改的 ⇒ ⭐ **前端必须靠这条事件才知道**
    Agent,
    /// 平台自己改的（迁移、清理等）
    System,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainChanged {
    /// 哪个域：`"todo"` / `"chat"` / 将来的 `"mail"` …
    pub domain: &'static str,
    pub by: ChangedBy,
    /// ⭐ **哪个 agent 的那份变了**（2026-12-04）—— 只有 `chat` 带。
    ///
    /// ## 为什么必须有
    ///
    /// `chat` 的刷新动作是「重读当前会话」。没有归属就分不出
    /// 「你在看的这个跑完了一轮」和「别的 agent 跑完了」——
    /// 后者会白白把你看的那份重置（丢掉你「加载更老」拉进来的历史）。
    ///
    /// ## ⚠️ 为什么是 `Option` 且 `skip_serializing_if`
    ///
    /// `todo` / `models` 是**全局**的，没有归属 —— 给它们编一个 agent 就是编事实。
    /// 不带这个键，前端那边 `e.agent` 就是 `undefined`（契约里的 `agent?: string`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// 发一条「这个域变了」。
///
/// ## ⚠️ fire-and-forget
///
/// **不返回 Result、不 panic**。理由：通知失败**不该让业务失败** ——
/// 数据已经写进库了，界面没刷是次要问题，报错反而让调用方不知道
/// "到底成没成"。跟日志那条纪律同源（`logging.rs`：日志失败不能让业务失败）。
///
/// ⚠️ 但**也别吞得无声无息**：失败时打一条 warn（有日志可查）。
pub fn emit_domain_changed(app: &tauri::AppHandle, domain: &'static str, by: ChangedBy) {
    use tauri::Emitter;

    let payload = DomainChanged {
        domain,
        by,
        // 这条通用入口不带归属 —— 要带的（`chat`）走专用入口，见下面
        agent: None,
    };
    if let Err(e) = app.emit(EVENT_DOMAIN_CHANGED, &payload) {
        // ⚠️ 只打日志，不上抛 —— 见上
        eprintln!("[change-events] emit 失败（{domain}）：{e}");
    }
}

/// `todo` 域的便捷入口。
pub fn todo_changed(app: &tauri::AppHandle, by: ChangedBy) {
    emit_domain_changed(app, "todo", by);
}

/// ⭐ `chat` 域的入口 —— **一轮真的落库了**（2026-12-04）。
///
/// ## ⚠️ 它跟 `emit_domain_changed` 的差别只有一样：带 `agent`
///
/// 不是「记不住参数所以单开一个」，而是**语义不同**：
/// `emit_domain_changed` 描述的是「某个域的数据变了」（全局）；
/// 这一条描述的是「**某个伙伴的**聊天记录多了一轮」（带归属）。
/// 把 `agent` 塞进那个通用签名，就得给每个调用点填一个 `None`。
///
/// ## 什么时候调
///
/// `legion_ides::chat_log_hook::ChatLogHook` 在 `append_turn` **成功之后**
/// 通过 [`crate::chat_notifier::TauriChatNotifier`] 叫一声。
///
/// ⚠️ 落库失败**不调** —— 说了「存好了」而库里没有，
/// 前端重读一次还是空的（那一次刷新就成了假动作）。
pub fn chat_turn_saved(app: &tauri::AppHandle, agent: &str) {
    use tauri::Emitter;

    let payload = DomainChanged {
        domain: "chat",
        // 落库发生在 TurnEnd hook 里 —— 不是人在界面点出来的
        by: ChangedBy::Agent,
        agent: Some(agent.to_string()),
    };
    if let Err(e) = app.emit(EVENT_DOMAIN_CHANGED, &payload) {
        // 同 `emit_domain_changed`：只打日志，不上抛
        eprintln!("[change-events] emit 失败（chat/{agent}）：{e}");
    }
}
