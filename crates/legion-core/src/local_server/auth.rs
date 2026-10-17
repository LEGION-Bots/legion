//! 认证：token / Origin 校验。
//!
//! ## 威胁模型（想清楚再写，否则会做成"看起来安全"的东西）
//!
//! | 谁 | 能做什么 | 防得住吗 |
//! |---|---|---|
//! | **浏览器里的任意网页** | 盲扫 `127.0.0.1:PORT` | ✅ **token 防的就是它** |
//! | 本机其他进程 | 读二进制、读文件 | ❌ 它已经在你机器上了，不用绕 server |
//! | 局域网机器 | — | ✅ 绑 127.0.0.1 就挡了 |
//!
//! ⚠️ **别把 token 当"强安全"**：它是「挡住顺手扫端口」的门槛，
//! 不是密码学边界。真正的边界是「谁能读到这个 URL」。
//!
//! ## 为什么用 per-launch 随机而不是编译期常量
//!
//! 对上面那类攻击者，两者**等效**（它读不到二进制）。
//! 选随机的理由是**零配置 + 可轮换**，**不是"更安全"**：
//!
//! | | 编译期常量 | per-launch |
//! |---|---|---|
//! | 写代码 | 一个比较 | 一个比较 |
//! | 生成 | CI secret + `.env` | `rand` 一行 |
//! | 本地没配 | **常量空 = 没 token** | 自动有 |
//! | 泄露后 | 永远轮换不了 | 下次启动就变 |

/// 生成一次性 token（16 个 hex 字符 = 64 bit）。
///
/// ⚠️ **例外**：dev 构建下允许用 `LEGION_DEV_TOKEN` 固定住，
/// 方便 `curl` 调试。生产构建里这个分支被 `debug_assertions` 编译掉。
pub fn new_token() -> String {
    if cfg!(debug_assertions) {
        if let Ok(t) = std::env::var("LEGION_DEV_TOKEN") {
            if !t.is_empty() {
                return t;
            }
        }
    }
    format!("{:016x}", rand::random::<u64>())
}

/// 请求带来的 token 对不对。
pub fn token_ok(expected: &str, got: Option<&str>) -> bool {
    // ⚠️ 用常数时间比较没必要（这里的攻击者拿不到时序信号去猜 64 bit），
    //    但**长度先比**能挡掉空串/None 这类低级错误。
    match got {
        Some(g) => !g.is_empty() && g == expected,
        None => false,
    }
}

/// Host 头校验 —— 挡 **DNS rebinding**。
///
/// 攻击方式：恶意域名解析到 127.0.0.1，浏览器就会把请求发到我们的 server
/// （同源策略看的是"域名一致"，攻击者能让域名指向本地）。
/// 但 Host 头会带着**攻击者的域名** ⇒ 只认 `127.0.0.1` / `localhost` 就挡住了。
pub fn host_ok(host: Option<&str>, port: u16) -> bool {
    let Some(h) = host else {
        // HTTP/1.1 必须有 Host；缺了说明是畸形请求
        return false;
    };
    // 去掉端口部分再比
    let name = h.rsplit_once(':').map(|(n, _)| n).unwrap_or(h);
    let port_ok = h.ends_with(&format!(":{port}")) || !h.contains(':');

    port_ok
        && matches!(
            name.to_ascii_lowercase().as_str(),
            "127.0.0.1" | "localhost" | "[::1]"
        )
}

/// Origin 校验 —— 挡「别的网页跨源调我们的 API」。
///
/// `allowed` 是白名单（dev 时是 vite 的地址；prod 时同源 ⇒ 传空表）。
///
/// ⚠️ **没有 Origin 头是正常的**（同源 GET、curl、地址栏直接输入都不带）——
/// 那种情况放行，让 token 去做主判断。
pub fn origin_ok(origin: Option<&str>, allowed: &[String]) -> bool {
    match origin {
        None => true, // 同源/非浏览器请求
        Some(o) => allowed.iter().any(|a| a == o),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_must_match_exactly() {
        assert!(token_ok("abc123", Some("abc123")));
        assert!(!token_ok("abc123", Some("abc124")));
        assert!(!token_ok("abc123", Some("")));
        assert!(!token_ok("abc123", None));
        // 前缀不算
        assert!(!token_ok("abc123", Some("abc")));
    }

    #[test]
    fn host_allows_only_loopback() {
        assert!(host_ok(Some("127.0.0.1:8080"), 8080));
        assert!(host_ok(Some("localhost:8080"), 8080));
        assert!(host_ok(Some("127.0.0.1"), 8080));
        // ⚠️ 这条是 DNS rebinding 的防线
        assert!(!host_ok(Some("evil.example.com:8080"), 8080));
        assert!(!host_ok(Some("evil.example.com"), 8080));
        // 端口对不上也不行
        assert!(!host_ok(Some("127.0.0.1:9999"), 8080));
        // 缺 Host = 畸形请求
        assert!(!host_ok(None, 8080));
    }

    #[test]
    fn origin_none_is_allowed_same_origin_requests() {
        // curl / 地址栏 / 同源 GET 都不带 Origin
        assert!(origin_ok(None, &[]));
    }

    #[test]
    fn origin_must_be_in_whitelist() {
        let allowed = vec!["http://localhost:1420".to_string()];
        assert!(origin_ok(Some("http://localhost:1420"), &allowed));
        assert!(!origin_ok(Some("http://evil.com"), &allowed));
        // 白名单空 ⇒ 任何带 Origin 的都拒（prod 同源场景）
        assert!(!origin_ok(Some("http://localhost:1420"), &[]));
    }
}
