//! ⭐ **MCP hub 产品页 iframe 预览的「动态临时放行」**（2026-12-12）。
//!
//! ## 它解决什么
//!
//! 主窗口的 `on_navigation`（见 `main.rs`）对**所有 frame** 的导航做白名单
//! 判断，第三方 homeUrl 不在内链白名单里 ⇒ 返回 false ⇒ wry 把它转成
//! `WKNavigationActionPolicy::Cancel` ⇒ iframe 白板。这跟 markdown 链接、HTML
//! 报告共用同一道门，mcp hub 预览被连坐。
//!
//! ## 手法（跟 11-26 放行 `about:srcdoc` 同一类）
//!
//! 不写死 URL 到白名单（homeUrl 是无穷多的站点相关 URL，写不死），而是运行时
//! 由前端在挂 iframe **之前**经 IPC 注册进来，离开时注销。守卫命中这个集合就
//! 放行，其余外链照旧拦 —— 安全网不动。
//!
//! ## ⚠️ 三条纪律
//!
//! 1. **先验后挂**：必须前端 `await` 注册完成再渲染 iframe，否则 iframe 一挂
//!    `src` 就发起导航，守卫还没收到注册 ⇒ 竞态白板。
//! 2. **按 origin 匹配**：iframe 页面内的同源导航 / 资源要在同一放行域内，只放
//!    一个精确 URL 会让页面跳一下就白。origin 维度且**临时**（组件卸载即移除）。
//! 3. **只放 http(s)**：`about:` / `data:` / `file:` 的 origin 是 opaque，不放行 ——
//!    它们意味着「离开 legion」，跟原有守卫口径一致（`about:srcdoc` 那条单独走）。

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use tauri::Url;

/// 进程内临时放行的 origin 集合。
///
/// `#[derive(Clone)]` 只 clone `Arc` —— 守卫闭包和 IPC 命令拿到的是**同一个**
/// 集合，这一点是这套方案的命门（两个实例 = 注册了守卫看不见 = 白板）。
#[derive(Clone, Default)]
pub struct PreviewNavAllowlist(Arc<Mutex<HashSet<String>>>);

impl PreviewNavAllowlist {
    /// 这个 URL 的 origin 是否被临时放行。锁被 poison 时按「不放行」处理（安全侧）。
    pub fn allows(&self, url: &Url) -> bool {
        let Some(key) = origin_key(url) else {
            return false;
        };
        self.0.lock().map(|s| s.contains(&key)).unwrap_or(false)
    }

    /// 注册一个 URL 的 origin。只认 http(s)，其它返回 Err（让前端知道没生效）。
    fn add(&self, raw: &str) -> bool {
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        let Some(key) = origin_key(&url) else {
            return false;
        };
        self.0.lock().map(|mut s| s.insert(key)).unwrap_or(false)
    }

    /// 注销。跟 `add` 对称：同一个 URL 规范化出同一个 origin key。
    fn remove(&self, raw: &str) {
        if let (Ok(url), Ok(mut set)) = (Url::parse(raw), self.0.lock()) {
            if let Some(key) = origin_key(&url) {
                set.remove(&key);
            }
        }
    }

    /// 仅供单测：当前放行数量。
    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.lock().map(|s| s.len()).unwrap_or(0)
    }
}

/// URL → origin 字符串。`https://a.com/x` 与 `https://a.com/y` 得到同一个 key。
///
/// 只认 http(s)：其它 scheme 的 origin 是 opaque（`null`），放进集合会误放行。
fn origin_key(url: &Url) -> Option<String> {
    match url.scheme() {
        "https" | "http" => Some(url.origin().ascii_serialization()),
        _ => None,
    }
}

/// 命令层入口只认 https —— 跟前端 `normalize.ts` 的 https 判定对齐。
/// 抽成纯函数是为了能单测：判据要能被单独验收，不靠「反正只有前端调」。
fn is_https_url(raw: &str) -> bool {
    raw.starts_with("https://")
}

/// 前端挂 iframe 前调用：临时放行这个 homeUrl 的 origin。
///
/// 只接受 https —— 命令层是入口，判据拦在这里，跟前端 normalize 对齐；
/// 其它 scheme 明确报错，不静默吞掉（静默 = 前端以为放行成功了，挂上
/// iframe 还是白板，这正是头号敌人）。
#[tauri::command]
pub fn allow_preview_nav(
    state: tauri::State<'_, PreviewNavAllowlist>,
    url: String,
) -> Result<(), String> {
    if is_https_url(&url) {
        state.add(&url);
        Ok(())
    } else {
        Err(format!("预览导航放行只接受 https URL：{url}"))
    }
}

/// 离开产品页 / 换 server 时调用：移除这个 homeUrl 的 origin 放行。
#[tauri::command]
pub fn unallow_preview_nav(state: tauri::State<'_, PreviewNavAllowlist>, url: String) {
    state.remove(&url);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).expect("测试 URL 必须合法")
    }

    #[test]
    fn registered_origin_is_allowed() {
        let list = PreviewNavAllowlist::default();
        assert!(list.add("https://context7.com"));
        assert!(list.allows(&u("https://context7.com/")));
        assert!(list.allows(&u("https://context7.com/docs/llms")));
    }

    #[test]
    fn unregistered_origin_is_not_allowed() {
        let list = PreviewNavAllowlist::default();
        assert!(!list.allows(&u("https://context7.com/")));
        assert!(!list.allows(&u("https://github.com/")));
    }

    #[test]
    fn removing_origin_revokes_allowance() {
        let list = PreviewNavAllowlist::default();
        list.add("https://context7.com");
        assert!(list.allows(&u("https://context7.com/")));
        list.remove("https://context7.com/other-path"); // 同 origin，规范化后同 key
        assert!(!list.allows(&u("https://context7.com/")));
        assert_eq!(list.len(), 0);
    }

    #[test]
    fn different_origins_are_isolated() {
        let list = PreviewNavAllowlist::default();
        list.add("https://a.example.com");
        assert!(list.allows(&u("https://a.example.com/")));
        assert!(!list.allows(&u("https://b.example.com/")));
        assert!(!list.allows(&u("http://a.example.com/"))); // scheme 不同 = 不同 origin
    }

    #[test]
    fn opaque_schemes_never_allowed() {
        let list = PreviewNavAllowlist::default();
        // 直接塞原始串也不该生效（add 里 origin_key 返回 None）
        assert!(!list.add("about:srcdoc"));
        assert!(!list.add("data:text/html,x"));
        assert!(!list.allows(&u("about:srcdoc")));
    }

    #[test]
    fn clones_share_the_same_set() {
        // 守卫闭包和命令各拿一个 clone —— 必须是同一份，否则注册守卫看不见
        let a = PreviewNavAllowlist::default();
        let b = a.clone();
        a.add("https://shared.example.com");
        assert!(b.allows(&u("https://shared.example.com/")));
    }

    #[test]
    fn command_entry_accepts_https_only() {
        // 命令层是入口，判据拦在这里，跟前端 normalize 对齐 —— 曾多认的
        // http:// 是比前端宽一格的静默放宽，这里钉死。
        assert!(is_https_url("https://context7.com/docs"));
        assert!(!is_https_url("http://context7.com/docs"));
        assert!(!is_https_url("about:srcdoc"));
        assert!(!is_https_url("file:///etc/passwd"));
    }
}
