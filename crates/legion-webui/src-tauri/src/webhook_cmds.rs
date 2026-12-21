//! 壳那一半：**webhook 接收端点**（#1534）的 IPC + 启动 / 停止。
//!
//! 业务在 `legion_core::webhook`（配置 / 解析 / 过滤 / listener）和
//! `legion_ides::webhook_inbox`（落成传呼）。这里只做三件事：
//!
//! | 事 | 在哪 |
//! |---|---|
//! | 启动时按配置起 listener | [`init`]（`setup` 里叫一次） |
//! | 前端读状态 | [`webhook_status`] |
//! | 前端存配置 / 轮换 token | [`webhook_save`] / [`webhook_rotate_token`] |
//!
//! ## ⚠️ 配置存盘（`~/.legion/webhook.json`）先于「起 listener」
//!
//! 存盘成功 ⇒ 配置**生效**；listener 绑不上（端口被占 / 这张网卡现在没有
//! 这个 IP）是**另一件事** —— 它落在 `status.lastError` 里给用户看，
//! **不回滚配置**（用户可能只是网卡还没连上，等连上就好了）。
//!
//! 反过来：存盘失败（校验不过）⇒ 什么都不动 —— 不留一半。
//!
//! ## ⚠️ token 在 `webhook_save` 里也是「原样存」
//!
//! 前端把整份 `WebhookConfig` 传回来（含 token）—— 前端已经拿着它了（状态里有）。
//! 轮换走单独一条命令，不在前端自己造 token（**生成必须只有一处**）。

use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::State;

use legion_core::webhook::config::{self, WebhookConfig};
use legion_core::webhook::server::WebhookServer;

use crate::TodoDb;

/// 进程内一份 —— 配置 + 跑着的 listener。
///
/// ⚠️ `Mutex` 里存的是「盘上那份配置 + 它对应的 listener」：
/// 任何一个改配置的动作都走 [`apply`]，**先停旧的再起新的**（端口只有一个）。
pub struct WebhookState {
    inner: Mutex<Inner>,
}

struct Inner {
    cfg: WebhookConfig,
    server: Option<WebhookServer>,
    last_error: Option<String>,
}

impl Default for WebhookState {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                cfg: WebhookConfig::default(),
                server: None,
                last_error: None,
            }),
        }
    }
}

/// 给前端的读数。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookStatus {
    pub enabled: bool,
    pub bind: String,
    pub port: u16,
    pub token: String,
    pub muted: Vec<String>,
    /// listener 现在在不在跑
    pub running: bool,
    /// 实际监听地址（`running=false` ⇒ `null`）
    pub address: Option<String>,
    /// 给 Gitea 填的「目标 URL」（`running=false` ⇒ `null`）
    pub url: Option<String>,
    /// 上一次 apply 没起来的原因（**不吞**）
    pub last_error: Option<String>,
    /// 现在只绑 loopback（= 只有本机能调）—— 界面据此给一句提醒
    pub loopback_only: bool,
    /// 静音名单里写错、没生效的那几格
    pub unparsed_muted: Vec<String>,
}

fn data_root() -> std::path::PathBuf {
    legion_core::paths::Roots::detect().data().to_path_buf()
}

fn status_of(inner: &Inner) -> WebhookStatus {
    let cfg = &inner.cfg;
    let addr = inner.server.as_ref().map(|s| s.addr().to_string());
    let url = addr
        .as_ref()
        .map(|a| format!("http://{a}{}", legion_core::webhook::PATH));
    WebhookStatus {
        enabled: cfg.enabled,
        bind: cfg.bind.clone(),
        port: cfg.port,
        token: cfg.token.clone(),
        muted: cfg.muted.clone(),
        running: inner.server.is_some(),
        address: addr,
        url,
        last_error: inner.last_error.clone(),
        loopback_only: cfg.is_loopback_bind(),
        unparsed_muted: cfg.unparsed_muted(),
    }
}

/// 启动时调一次（`setup` 里，**在 `TodoDb` 和 `AppHandle` 都就位之后**）。
///
/// - 读配置（没有就造一份带 token 的并落盘）
/// - `enabled` 才起 listener；绑不上 ⇒ 记 `last_error`（**不 panic**）
pub fn init(db: Arc<legion_core::db::Db>, state: &WebhookState) {
    let root = data_root();
    let cfg = match config::load_or_init(&root) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[webhook] 读 {root:?}/webhook.json 失败：{e}（这次不起 listener）");
            state
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_error = Some(e);
            return;
        }
    };
    apply(&db, state, cfg);
}

/// 把一份配置**生效**：停旧 listener → 起新 listener（`enabled` 时）。
///
/// ⚠️ 调用方要在**锁外**拿到 `db`（`Arc` clone 很便宜）。
fn apply(db: &Arc<legion_core::db::Db>, state: &WebhookState, cfg: WebhookConfig) {
    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    // 先停旧的 —— 同一个端口要重绑，必须等它真退（`stop` 是消费 self + join）
    if let Some(old) = inner.server.take() {
        old.stop();
    }
    inner.cfg = cfg.clone();
    inner.last_error = None;

    if !cfg.enabled {
        return;
    }
    if let Err(e) = cfg.validate() {
        eprintln!("[webhook] 配置不合法，没起 listener：{e}");
        inner.last_error = Some(e);
        return;
    }
    let deliver = legion_ides::webhook_inbox::deliverer(Arc::clone(db));
    match WebhookServer::start(&cfg, deliver) {
        Ok(srv) => {
            eprintln!(
                "[webhook] 在听 http://{}{} （bind {}）",
                srv.addr(),
                legion_core::webhook::PATH,
                if cfg.is_loopback_bind() {
                    "仅本机"
                } else {
                    "局域网"
                }
            );
            inner.server = Some(srv);
        }
        Err(e) => {
            let msg = format!("{e}（地址 {}:{}）", cfg.bind, cfg.port);
            eprintln!("[webhook] ⚠️ listener 起不来：{msg}");
            inner.last_error = Some(msg);
        }
    }
}

/// 读状态。
#[tauri::command]
pub fn webhook_status(state: State<'_, WebhookState>) -> WebhookStatus {
    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    status_of(&inner)
}

/// 存配置并生效。
///
/// 校验不过 ⇒ `Err`（**一个字都不写**）。
/// 存盘成功但 listener 起不来 ⇒ `Ok(status)` 且 `status.lastError` 有原因。
#[tauri::command]
pub fn webhook_save(
    db: State<'_, TodoDb>,
    state: State<'_, WebhookState>,
    config: WebhookConfig,
) -> Result<WebhookStatus, String> {
    let arc = db.arc()?;
    config.validate()?;
    config::save(&data_root(), &config)?;
    apply(&arc, &state, config);
    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    Ok(status_of(&inner))
}

/// 轮换 token（生成只有这一处 —— 前端不自己造）。
///
/// ⚠️ 轮换后 **listener 必须重启**：token 是启动时拍下来的（`Ctx.token`）。
#[tauri::command]
pub fn webhook_rotate_token(
    db: State<'_, TodoDb>,
    state: State<'_, WebhookState>,
) -> Result<WebhookStatus, String> {
    let arc = db.arc()?;
    let mut cfg = {
        let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.cfg.clone()
    };
    cfg.token = config::new_token();
    config::save(&data_root(), &cfg)?;
    apply(&arc, &state, cfg);
    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    Ok(status_of(&inner))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Arc<legion_core::db::Db> {
        let db = legion_core::db::Db::open_in_memory().unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn free_port() -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    }

    fn cfg_on(port: u16) -> WebhookConfig {
        WebhookConfig {
            enabled: true,
            bind: "127.0.0.1".into(),
            port,
            token: "0".repeat(32),
            muted: vec![],
        }
    }

    /// `apply(enabled)` ⇒ listener 真的起来了，`status` 里 `running/url` 对得上。
    #[test]
    fn apply_starts_the_listener_and_reports_the_url() {
        let db = db();
        let st = WebhookState::default();
        let port = free_port();
        apply(&db, &st, cfg_on(port));
        let inner = st.inner.lock().unwrap();
        let s = status_of(&inner);
        assert!(s.running, "该在听：{:?}", s.last_error);
        assert_eq!(
            s.address.as_deref(),
            Some(format!("127.0.0.1:{port}").as_str())
        );
        assert_eq!(
            s.url.as_deref(),
            Some(format!("http://127.0.0.1:{port}/api/webhook").as_str())
        );
        assert!(s.loopback_only);
        assert!(s.last_error.is_none());
        // 收尾：停掉（免得占端口）
        drop(inner);
        apply(
            &db,
            &st,
            WebhookConfig {
                enabled: false,
                ..cfg_on(port)
            },
        );
        assert!(!status_of(&st.inner.lock().unwrap()).running);
    }

    /// `enabled=false` ⇒ 停掉，`url` 回到 `null`。
    #[test]
    fn disabling_stops_the_listener() {
        let db = db();
        let st = WebhookState::default();
        let port = free_port();
        apply(&db, &st, cfg_on(port));
        assert!(status_of(&st.inner.lock().unwrap()).running);
        apply(
            &db,
            &st,
            WebhookConfig {
                enabled: false,
                ..cfg_on(port)
            },
        );
        let s = status_of(&st.inner.lock().unwrap());
        assert!(!s.running);
        assert!(s.url.is_none());
        assert!(s.address.is_none());
    }

    /// 绑不上 / 配置不合法 ⇒ **不 running + lastError 有话说**（不是静默）。
    #[test]
    fn bad_bind_sets_last_error_instead_of_pretending() {
        let db = db();
        let st = WebhookState::default();
        apply(
            &db,
            &st,
            WebhookConfig {
                bind: "0.0.0.0".into(),
                ..cfg_on(free_port())
            },
        );
        let s = status_of(&st.inner.lock().unwrap());
        assert!(!s.running, "0.0.0.0 不许起");
        assert!(s.last_error.is_some(), "得把原因说出来");
    }
}
