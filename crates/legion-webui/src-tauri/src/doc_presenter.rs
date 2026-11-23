//! `legion_show` 的**界面那一半** —— 让用户真的在右栏里看见那份文档。
//!
//! # 为什么需要这个文件
//!
//! `legion_show({path: "报告.html"})` 以前会开一个**外部浏览器窗口**，
//! 用户被踢出 legion（看不到聊天、引不了句）。2026-11-23 改成 HTML 走右栏的文档 app。
//!
//! 但 `legion-core` 那条路（`ShowMode::Embedded`）**不开任何窗口** ——
//! 它只把结果说清。真正「让用户看见」必须由**壳**做（它手上有 `AppHandle`），
//! 而 core 跟壳之间唯一的桥就是 [`legion_core::document::DocPresenter`]。
//!
//! # ⚠️ 为什么要懒绑定 AppHandle
//!
//! `AgentService` 在 `tauri::Builder::build()` **之前**就构造好了（那时还没有
//! `AppHandle`），而 `create` 装工具集要的就是这个 presenter。两个事实撞在一起：
//!
//! | 事实 | 后果 |
//! |---|---|
//! | presenter 必须在 `AgentService::new` 时就存在 | 那时拿不到 `AppHandle` |
//! | 第一个 agent 是 `agent_prewarm` 命令建的（窗口起来之后） | `AppHandle` 那时一定有了 |
//!
//! ⇒ 用一个 [`OnceLock`] 在 `setup` 里填一次。**时序是结构性的**：
//! `setup` 一定早于前端发任何 IPC（窗口还没起来，没人能发命令）。
//!
//! ⚠️ 万一真没填上（有人把 create 提前了），`present` 会**如实返回错误**，
//! 工具会把这句话原样交给 agent —— **不会静默成功**。这是本文件唯一要守住的性质。
//!
//! # ⚠️ 为什么是一个独立事件名，而不是塞进 `agent:stream`
//!
//! `agent:stream` 的语义是「这个 agent 在聊天里跑了什么」：前端**必须先开着那个
//! agent 的聊天页**才收得到（`chatStore.route` 里 `if (!byAgent[owner]) return;`）。
//! 而「打开右栏看这份文档」是**动作指令**，跟聊天开没开无关 ——
//! 塞进那条流里会让「用户没切到那个 agent 时，展示静默丢掉」。

use std::sync::OnceLock;

use legion_core::document::DocPresenter;
use tauri::{AppHandle, Emitter};

/// 前端监听的事件名（`contract.ts` 的 `"doc:show"` 必须跟这个一致）。
pub const EVT_DOC_SHOW: &str = "doc:show";

/// 事件负载 —— 字段名就是前端 `DocShowEvent` 的形状。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocShowPayload {
    /// 谁展的（界面据此决定要不要动**当前会话**的右栏）。
    pub agent_id: String,
    /// 要看的文件（绝对路径）。
    pub path: String,
}

/// 壳的实现：把「展示一份文档」变成一条 `doc:show` 事件。
#[derive(Default)]
pub struct TauriDocPresenter {
    /// `setup` 时填一次。见文件头「为什么要懒绑定」。
    app: OnceLock<AppHandle>,
}

impl TauriDocPresenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 填上窗口句柄。**幂等**（重复调用保留第一次的值，不 panic）——
    /// 这跟 `OnceLock::set` 的语义一致，而「第二次填」不该让 app 起不来。
    pub fn attach(&self, app: AppHandle) {
        if self.app.set(app).is_err() {
            // ⚠️ 不 panic：重复填是无害的（同一个 app）。但要留痕，
            //    因为「有人填了两次」说明时序和文档写的不一样。
            eprintln!("[doc] 展示口的窗口句柄被填了第二次（忽略后一次）");
        }
    }
}

impl DocPresenter for TauriDocPresenter {
    fn present(&self, agent_id: &str, path: &str) -> Result<(), String> {
        let Some(app) = self.app.get() else {
            // ⚠️ 这条错误会原样进 agent 的工具返回 —— 所以要说人话，
            //    并且**不能说「已打开」**。
            return Err("legion 的窗口还没起来，没法打开右栏".to_string());
        };
        app.emit(
            EVT_DOC_SHOW,
            DocShowPayload {
                agent_id: agent_id.to_string(),
                path: path.to_string(),
            },
        )
        .map_err(|e| format!("把「打开文档」发给界面失败：{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ **没填句柄时必须报错，不能假装成功。**
    ///
    /// 这条守的是整个文件的判据：用户什么都没看见时，agent 要知道。
    #[test]
    fn without_app_handle_it_fails_loudly() {
        let p = TauriDocPresenter::new();
        let err = p
            .present("t1", "/tmp/x.html")
            .expect_err("没有窗口句柄时不该返回 Ok");
        assert!(err.contains("还没起来"), "要说清原因：{err}");
        assert!(!err.contains("已打开"), "不能说自己打开了：{err}");
    }

    /// 事件名和负载键名是**跨语言的契约** —— 前端 `contract.ts` 按字面读，
    /// 拼错了 Rr 编译没问题、跑起来静默收不到。
    #[test]
    fn payload_keys_are_camel_case() {
        let json = serde_json::to_value(DocShowPayload {
            agent_id: "t1".into(),
            path: "/tmp/x.html".into(),
        })
        .unwrap();
        assert_eq!(json["agentId"], "t1");
        assert_eq!(json["path"], "/tmp/x.html");
    }

    #[test]
    fn event_name_is_stable() {
        assert_eq!(EVT_DOC_SHOW, "doc:show");
    }
}
