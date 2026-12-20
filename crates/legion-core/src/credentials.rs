//! **凭据从哪来** —— 平台域的能力，用 trait 表达，不碰具体实现。
//!
//! # 为什么单独一层
//!
//! 同一个问题「`api_key` / `base_url` 从哪拿」，不同处的答案完全不同：
//!
//! | 场景 | 从哪来 | 谁实现 |
//! |---|---|---|
//! | 登录了 dgc | 云服务登录下发（new-api **临时** sk） | `DgcAccount`（`legion-ides`） |
//! | 自己的网关（BYOK） | `~/.legion/providers.toml` + `secrets/<名字>` | `ProvidersCredentials`（`legion-ides`） |
//! | 测试 | 假的 | `NeverUsedCredentials` / 各测试自己造 |
//!
//! ⇒ **组装方只认 trait，不认来源。** 换来源不动装配逻辑。
//!
//! ## ⚠️ `.env` 已退役（2026-11-16，#487）
//!
//! 原来这张表的第一行是「本地开发 → `.env` → `FakeAccount`」。
//! `IDES_API_KEY` / `IDES_BASE_URL` / `IDES_MODEL` **三个全部退役** ——
//! 只有一组凭据、一个全局模型，撑不起多 provider。
//!
//! 现在 `.env` 只剩 **dev 专用**的环境变量（`DGC_BASE_URL` 之类），
//! 而且由 `main.rs` 在 `#[cfg(dev)]` 下加载 —— **跟凭据无关**，
//! 更不该藏在一个叫 account 的类型构造里（那是原来的毛病：副作用藏在构造里）。
//!
//! # ⚠️ 两条硬约束（都来自 tckm.ten 的机制说明）
//!
//! 1. **不落盘** —— key 是登录态下发的**临时** sk，进程关掉就失效。
//!    ⇒ 只有内存持有，**任何磁盘文件里都不该出现**（包括 `config.toml`、profile 目录）。
//! 2. **不缓存跨进程** —— 下次起来重新登录、重新取。
//!
//! 为什么这两条要紧：`config.toml` 在 **agent 的房间**里（agent 能读自己的 profile）。
//! 凭据是**物业**的东西（平台的），agent 结构上不该碰到。
//!
//! # ⭐ 一个附带的好处：测试不用真 key
//!
//! host 只认 `Arc<dyn CredentialSource>` ⇒ 测试塞个假的就能验完整装配链，
//! 不联网、不花钱、不需要环境变量。
//! （判据：**能靠替身验的，别押在外部服务上**。）

use std::fmt;
use std::sync::Arc;

/// 一次请求要用的凭据。
///
/// ⚠️ 刻意**不含 `model`** —— 模型是 agent 级的选择（profile / 前端持久化），
/// 凭据是**平台级**的（登录态给的）。两者生命周期和归属都不同，混在一起会分叉。
#[derive(Clone, PartialEq, Eq)]
pub struct LlmCredentials {
    /// 上游网关的令牌。
    ///
    /// ⚠️ 生产环境里这是 **new-api 发的临时 sk**，不是上游供应商的真 key ——
    /// 它带额度上限和模型限制，泄露损失可控、可吊销。
    pub api_key: String,
    /// 网关地址（生产由云服务下发，不是用户填的）。
    pub base_url: String,
}

/// ⚠️ **手写 `Debug` 遮蔽 key** —— 防止「日志里打出凭据」这类事故。
///
/// 这是**结构性防护**：只要用 `{:?}`，密钥永远显示成 `sk-…abcd`。
/// 靠「记得别打日志」是拦不住的（迟早有人打）。
impl fmt::Debug for LlmCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmCredentials")
            .field("api_key", &mask(&self.api_key))
            .field("base_url", &self.base_url)
            .finish()
    }
}

/// 只露尾巴 `sk-…abcd`，中间全遮。
///
/// ⚠️ 别「只露前 8 位」—— 有些 key 前缀是固定的（如 `sk-proj-`），
/// 露前缀等于没遮。**露尾巴**才能让人认出是哪个 key，又不泄露内容。
///
/// ⚠️⚠️ **全仓只有这一份遮蔽判据**。
/// 用它的地方：
///
/// | 谁 | 持有什么 |
/// |---|---|
/// | [`LlmCredentials`] | 登录态给的网关令牌 |
/// | [`crate::local_server::llm_router::ProviderTarget`] | 上游真 key |
/// | [`crate::providers::ProviderEntry`] | **配置文件里的明文 key**（#630） |
/// | [`crate::model_catalog::ProviderSource`] | 解析好、准备拉清单的 key |
/// | `legion-webui::providers_cmds::ProviderDraft` | 设置页里正在编辑的 key（#614） |
///
/// 以前这里和 `llm_router::mask_key` 各写了一份（逻辑相同、短 key 的星号数不同），
/// 加 #630 时就该变成第三份了 —— 那种时候要停手，先把判据合到一处。
/// 「遮蔽」是个安全属性：**两份实现里一旦有一份写漏，漏的就是真 key**。
///
/// ⚠️ 为什么是 `pub` 而不只是 `pub(crate)`（2026-11-20 / #614）：
///    设置页那条 IPC（`src-tauri` 是**另一个 crate**）里也有一个会进 `{:?}` 的
///    结构拿着明文 key。不让它用这一份，它就只能自己写第二份 —— 而那正是
///    上面那句话要防的事。
pub fn mask(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

/// 取凭据时出的错。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    /// 没登录（生产）/ 没配 `.env`（开发）。
    NotAvailable(String),
    /// 取凭据的过程本身失败（网络、云服务返回错误）。
    Failed(String),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAvailable(why) => write!(f, "拿不到凭据：{why}"),
            Self::Failed(why) => write!(f, "取凭据失败：{why}"),
        }
    }
}

impl std::error::Error for CredentialError {}

/// **凭据从哪来** —— 组装方只问这一句，不关心谁回答。
///
/// ⚠️ 每次 `create` 都会问一次（**不缓存**）——
/// 因为生产环境的 key 是登录态下发的临时令牌，缓存就等于用过期凭据。
/// 「每次问一次」的开销是内存读，可以忽略。
pub trait CredentialSource: Send + Sync {
    fn llm_credentials(&self) -> Result<LlmCredentials, CredentialError>;
}

/// **现取的 Bearer 凭据** —— MCP HTTP transport 用它给每个请求注入自定义鉴权头
///（dgc 自营 MCP 走 `X-DGC-Credential`，#1657）。
///
/// # ⚠️ 为什么返回 `Result<Option<String>, CredentialError>` 而不是 `Option<String>`
///
/// `Option` 只有两态，会把「没登录」和「刷新挂了」压成同一个 `None`（#1657 ①）：
/// 调用方拿到 `None` 没法区分「该请用户重新登录」和「网络抽风、等下再试」，
/// 而这两件事的下一步动作相反。三态分开：
///
/// | 返回 | 语义 | transport 该怎么办 |
/// |---|---|---|
/// | `Ok(Some(token))` | 拿到票 | 注入这个头，正常发请求 |
/// | `Ok(None)` | 这次主动不注入（源存在但选择匿名） | **不**吞掉配置里手写的同名头 |
/// | `Err(e)` | 取票失败（没登录 / 刷新挂 / 网络） | **发请求之前就失败**，绝不退化成匿名请求 |
///
/// ⚠️ `Err` 必须在**发请求前**拦下：退化成「不带头」会变成匿名请求 ⇒ 服务端 401，
/// 而用户一头雾水（他明明登录了）。这也是 `DgcAccount` 那套现成映射的语义。
///
/// 跟 [`CredentialSource`] 一样是 `Send + Sync`：transport 是 `Box<dyn Transport>`，
/// 请求在 ureq 的工作线程里现读，句柄要能跨线程共享。
pub trait BearerSource: Send + Sync {
    fn bearer(&self) -> Result<Option<String>, CredentialError>;
}

// ─────────────────────────────────────────────────────────────
// 全局 BearerSource 槽（#1657 ④）—— 照抄 domain/account.rs 的三件套
// ─────────────────────────────────────────────────────────────
//
// 为什么是全局槽而不是给 transport 一条条传句柄：`from_server_config` 在生产
// 只有 `manager.rs::connect_one_with_budget` 一处调用，`install` 装完就握手的
// `connect_one` 最后也汇合到它。槽一读，两条路都覆盖，不用改 4 层函数签名。

static BEARER_SOURCE: std::sync::OnceLock<std::sync::RwLock<Option<Arc<dyn BearerSource>>>> =
    std::sync::OnceLock::new();

fn source_slot() -> &'static std::sync::RwLock<Option<Arc<dyn BearerSource>>> {
    BEARER_SOURCE.get_or_init(|| std::sync::RwLock::new(None))
}

/// ⭐ **装上 BearerSource**（壳里启动时调一次，login 换账号后再调一次覆盖）。
///
/// ⚠️ 装谁都行 —— transport 侧**只在 server 带 `dgc_credential` 标记时**才读槽
/// （见 `from_server_config`），所以第三方 http MCP 不会因此把凭据发出去。
pub fn install_bearer_source(src: Arc<dyn BearerSource>) {
    if let Ok(mut w) = source_slot().write() {
        *w = Some(src);
    }
}

/// 摘掉源（测试用；也用于「用户登出后不该再拿票」）。
pub fn clear_bearer_source() {
    if let Ok(mut w) = source_slot().write() {
        *w = None;
    }
}

/// 当前装着的源。`None` = 没装（dgc server 遇到这个要走 Err，不匿名发）。
pub fn current_bearer_source() -> Option<Arc<dyn BearerSource>> {
    source_slot().read().ok()?.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_reveals_the_key() {
        let c = LlmCredentials {
            api_key: "sk-1234567890abcdefghij".into(),
            base_url: "https://api.example.com".into(),
        };
        let shown = format!("{c:?}");

        assert!(
            !shown.contains("1234567890"),
            "Debug 输出泄露了 key 正文：{shown}"
        );
        // 尾巴 4 位 = "ghij"（`sk-1234567890abcdefghij` 的最后 4 个字符）
        assert!(shown.contains("ghij"), "应当露出尾巴便于辨认：{shown}");
    }

    #[test]
    fn short_secrets_are_fully_masked() {
        let c = LlmCredentials {
            api_key: "abc".into(),
            base_url: "u".into(),
        };
        assert!(
            !format!("{c:?}").contains("abc"),
            "短 key 应当整个遮掉（露头露尾就没剩什么了）"
        );
    }
}
