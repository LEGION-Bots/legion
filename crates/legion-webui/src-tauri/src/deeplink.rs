//! `legion://` 深链 —— 系统 URL protocol 注册 + 把 URL 交给前端（2026-12-22）。
//!
//! ## 链路
//!
//! ```text
//! 浏览器 / 文档里点 legion://mcp/install?...
//!   ├─ legion 没开着 ⇒ Windows/Linux 起一个新进程，URL 是唯一 argv
//!   │      ⇒ 插件 setup 里 handle_cli_arguments 认出来 → get_current() 拿得到
//!   └─ legion 开着   ⇒ 新进程被 single-instance 拦下；它的 argv 先转给 deep-link 插件
//!          （`tauri-plugin-single-instance` 的 `deep-link` feature）
//!          ⇒ 第一个实例的 `deep-link://new-url` → 我们的 on_open_url 回调
//!   两条路都进 [DeepLinkQueue] → emit `deeplink:changed` → 前端 `deep_link_take` 取走
//! ```
//!
//! ## 为什么要队列（不能只 emit）
//!
//! - **冷启动**：URL 是启动参数，插件在 setup 阶段就把事件 emit 了 —— 那时 webview 里
//!   还没有 JS，事件必丢。
//! - **热路径**：`emit` 与前端 `listen` 之间也有空窗。
//! - 入队 + 前端 `listen` 之后 `deep_link_take` 一次取空（drain-once）：**不丢也不重**。
//!
//! ## 这里不解析 URL
//!
//! 只把**原始字符串**交出去。哪个 host/path 认识、要不要开对话框，
//! 是前端 `src/lib/deeplink/parse.ts` 的事（有单测，且**只预填对话框、不自动安装**）。
//!
//! ## 注册判据在 [should_register] —— 不是每次启动都写注册表

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, Runtime};

/// 前端监听的事件名 —— 契约在 `contract.ts` 的 `Events["deeplink:changed"]`，两边各写一次。
pub(crate) const CHANGED_EVENT: &str = "deeplink:changed";

/// 验证用逃生舱：设了就把 `legion://` 注册到**这个**可执行文件（哪怕 debug / 隔离实例）。
/// 只在 dev / 真机验链接点击时用，别在用户机器上留。
pub(crate) const FORCE_REGISTER_ENV: &str = "LEGION_DEEP_LINK_REGISTER";

/// 等前端来取走的深链队列（drain-once）。
#[derive(Default)]
pub struct DeepLinkQueue(Mutex<Vec<String>>);

impl DeepLinkQueue {
    fn push<I: IntoIterator<Item = String>>(&self, urls: I) {
        // 锁中毒也要能用：这只是一条字符串队列，没有「半写」的中间态。
        let mut q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        q.extend(urls);
    }

    fn take(&self) -> Vec<String> {
        let mut q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *q)
    }
}

/// 这个进程要不要把 `legion://` 注册到自己身上。
///
/// | 场景 | 注册？ | 为什么 |
/// |---|---|---|
/// | release 正常实例 | ✅ | 用户装的那个；每次启动对齐一次 exe 路径（升级 / 挪位置后自己修好） |
/// | debug 构建（dev） | ❌ | dev 一跑就把用户的 `legion://` 指向 `target/debug/legion.exe`；已安装的 release 要等下次启动才抢回去 |
/// | 隔离验证实例 | ❌ | 设了 `WEBVIEW2_USER_DATA_FOLDER` 的测试副本，不该改写用户机器的协议归属（同 `single_instance` 的逃生舱） |
///
/// 显式设 [FORCE_REGISTER_ENV] 时覆盖上面两条（dev 里要真机验一次链接点击）。
pub(crate) const fn should_register(is_debug: bool, is_isolated: bool) -> bool {
    !is_debug && !is_isolated
}

fn is_isolated_instance() -> bool {
    std::env::var_os(crate::single_instance::WEBVIEW2_DATA_DIR_ENV).is_some()
}

/// 在 `.setup()` 里调一次（主窗口建好之后即可）。
///
/// ⚠️ 依赖 Tauri 的初始化顺序：`initialize_plugins` 在 app 的 `setup` **之前**跑
/// （tauri `Builder::build` 末尾 → 然后才 `setup(app)`），所以这里 `get_current()`
/// 已经能看到插件从 argv 认出来的那条 URL。
pub(crate) fn setup<R: Runtime>(app: &AppHandle<R>) {
    use tauri_plugin_deep_link::DeepLinkExt;

    let dl = app.deep_link();

    // ① 冷启动：这个进程就是被一条 `legion://` 拉起来的
    match dl.get_current() {
        Ok(Some(urls)) => {
            enqueue_and_notify(app, urls.into_iter().map(|u| u.to_string()).collect());
        }
        Ok(None) => {}
        Err(e) => eprintln!("[deeplink] 读冷启动 URL 失败：{e}"),
    }

    // ② 热路径：运行中又来一条（single-instance 的 deep-link feature 转过来的）
    let handle = app.clone();
    dl.on_open_url(move |event| {
        let urls: Vec<String> = event.urls().into_iter().map(|u| u.to_string()).collect();
        enqueue_and_notify(&handle, urls);
    });

    // ③ 注册系统协议。macOS 没有运行时注册（插件返回 UnsupportedPlatform）——
    //    那边走 Info.plist 的 CFBundleURLTypes。
    #[cfg(any(windows, target_os = "linux"))]
    {
        let forced = std::env::var_os(FORCE_REGISTER_ENV).is_some();
        if forced || should_register(cfg!(debug_assertions), is_isolated_instance()) {
            match dl.register_all() {
                Ok(()) => {
                    // 回读一格：register_all 在「plugins.deep-link 没配」时是**静默 Ok** 的
                    // （config 为 None 直接 return Ok）⇒ 不回读就分不清「注册了」和「没配」。
                    if !matches!(dl.is_registered("legion"), Ok(true)) {
                        eprintln!(
                            "[deeplink] 调了 register_all 但回读不是本可执行文件 —— \
                             检查 tauri.conf.json 的 plugins.deep-link.desktop.schemes"
                        );
                    }
                }
                Err(e) => eprintln!("[deeplink] 注册 legion:// 失败：{e}"),
            }
        }
    }
}

fn enqueue_and_notify<R: Runtime>(app: &AppHandle<R>, urls: Vec<String>) {
    if urls.is_empty() {
        return;
    }
    app.state::<DeepLinkQueue>().push(urls);
    // 事件只是「有东西了，来取」的信号 —— 载荷不带 URL（队列才是唯一事实源）
    if let Err(e) = app.emit(CHANGED_EVENT, ()) {
        eprintln!("[deeplink] 通知前端失败：{e}");
    }
}

/// 前端 `listen` 之后调一次：把攒着的深链 URL 取空。
///
/// 返回**原始 URL 字符串**，解析与路由在前端（`src/lib/deeplink/parse.ts`）。
#[tauri::command]
pub fn deep_link_take(queue: tauri::State<'_, DeepLinkQueue>) -> Vec<String> {
    queue.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_正常实例注册协议() {
        assert!(should_register(false, false));
    }

    #[test]
    fn debug_构建不注册协议() {
        assert!(!should_register(true, false));
    }

    #[test]
    fn 隔离验证实例不注册协议() {
        assert!(!should_register(false, true));
    }

    /// 反向对照：两条判据各自都要有区分力 —— 防止有人把函数改成恒 true / 恒 false
    /// 还让上面三条一起绿。
    #[test]
    fn 两条判据各自有区分力() {
        assert_ne!(should_register(false, false), should_register(true, false));
        assert_ne!(should_register(false, false), should_register(false, true));
    }

    /// drain-once：取一次就空，不会把同一条 URL 重复喂给前端。
    #[test]
    fn 队列取一次就空() {
        let q = DeepLinkQueue::default();
        q.push(["legion://a".to_string(), "legion://b".to_string()]);
        assert_eq!(
            q.take(),
            vec!["legion://a".to_string(), "legion://b".to_string()]
        );
        assert!(q.take().is_empty());
    }
}
