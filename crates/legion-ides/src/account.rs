//! **凭据的两个来源** —— 开发读 `.env`，生产走云服务登录。
//!
//! # 为什么这样切
//!
//! 同一句「拿 `api_key` / `base_url`」，两个阶段答案完全不同：
//!
//! | | 来源 | 类型 | 谁构造 |
//! |---|---|---|---|
//! | 开发 / 测试 | `.env` 文件 | [`FakeAccount`] | 开发者 / 测试代码 |
//! | 生产 | 云服务登录下发 | `DgcAccount`（待接） | 平台登录态 |
//!
//! ⇒ 组装方（`IdesAgentHost`）只认 `Arc<dyn CredentialSource>`，**不知道来源**。
//!
//! # ⭐ 「生产禁用 dotenv」靠结构，不靠判断
//!
//! 常见写法是 `if cfg!(debug_assertions) { dotenv().ok(); }` —— 这是**判断式禁用**：
//! 一旦有人在 release 路径漏判一次，`.env` 就被加载了。
//!
//! 这里的做法：**`FakeAccount` 是本 crate 唯一 import `dotenvy` 的类型**。
//! 生产环境里根本不会构造 `FakeAccount` ⇒ 那段代码**不可能被执行**。
//! 想审计「生产会不会读 .env」，只要看有没有人 `FakeAccount::new()` 就够了。
//!
//! # ⚠️ 一个实测过的路径坑
//!
//! `dotenvy::dotenv()` 从 **cwd** 向上找 `.env`。而实测：
//!
//! | 跑法 | cwd | `.env` 在哪 |
//! |---|---|---|
//! | `cargo test -p legion-ides` | `crates/legion-ides` | **上两级**（workspace 根） |
//! | `npm run tauri dev` | `crates/legion-webui/src-tauri` | **上三级** |
//! | 打包后 | app 所在目录 | 不该有（生产不读） |
//!
//! ⇒ 靠「向上找」是**碰运气**：取决于从哪个目录启动。
//!    所以这里默认从 **`CARGO_MANIFEST_DIR` 往上找到 workspace 根**（编译期固定），
//!    也允许显式指定路径。
//!
//! ## ⭐ 打包版不走这里（issue #30，2026-11-14）
//!
//! 上面那张表里「打包后」那一行写着「不该有（生产不读）」—— 但**实际不是**：
//! 壳里曾经直接 `FakeAccount::new()`，它的 `CARGO_MANIFEST_DIR` 是**构建机的
//! 绝对路径**，装到别人机器上压根不存在。能 work 靠的是「打包机 == 开发机」。
//!
//! ⇒ 现在壳调 [`FakeAccount::from_file`]，路径由
//! `legion_core::paths::Roots::credentials_env(cfg!(dev))` 算：
//!
//! | 构建 | 路径 |
//! |---|---|
//! | dev | 仓库根 `.env`（还是 `CARGO_MANIFEST_DIR` —— dev 本来就意味着源码在本机） |
//! | 打包版 | `~/.legion/.env`（跟着 `LEGION_HOME` 走） |
//!
//! ⚠️ 所以 [`FakeAccount::new`] 现在**只剩 `cargo test` 在用** —— 那里没有壳，
//! 只能自己往上找。别把它当生产路径。

use std::path::{Path, PathBuf};
use std::sync::Once;

use legion_core::credentials::{CredentialError, CredentialSource, LlmCredentials};

/// 从 `.env` 读凭据 —— **开发 / 测试专用**。
///
/// ⚠️ **生产环境绝不该构造它**（见模块注释「靠结构不靠判断」）。
///
/// # 为什么用 `Once`
///
/// `dotenvy` 是往**进程环境**里注入变量（`std::env::set_var`），
/// 重复 load 没有意义，而且从 Rust 2024 起 `set_var` 在多线程下不安全。
/// ⇒ 进程内只加载一次，之后直接读环境。
pub struct FakeAccount {
    /// 已经加载过 `.env` 了（`Once` 保证只做一次）。
    loaded: bool,
}

/// 全局只加载一次 —— 多线程测试并发调 `FakeAccount::new()` 时不会重复 `set_var`。
///
/// ⚠️ 为什么必须**一次**：`dotenvy` 是往进程环境里 `set_var`，
/// 而 `set_var` 在多线程下不安全（Rust 2024 已经把它标成 unsafe）。
/// 测试是并发跑的 ⇒ 不能每个 `FakeAccount` 都 load 一遍。
static LOAD_ONCE: Once = Once::new();

impl FakeAccount {
    /// 从默认位置加载：**从 `CARGO_MANIFEST_DIR` 往上找 workspace 根**。
    ///
    /// ⚠️ 用 `CARGO_MANIFEST_DIR`（编译期固定的 crate 目录）而不是 cwd ——
    /// `cwd` 随启动方式变（见模块注释的实测表），靠它等于靠运气。
    ///
    /// ## ⚠️ **只给 `cargo test` 用**（issue #30）
    ///
    /// 壳（`src-tauri`）不用这个 —— 它走 [`Self::from_file`]，路径由
    /// `Roots::credentials_env(cfg!(dev))` 算。因为 `CARGO_MANIFEST_DIR` 是
    /// **构建机的绝对路径**，打包版拿它找 `.env` 是找不到的。
    ///
    /// 测试里没这个问题：测试本来就在构建机上跑。
    pub fn new() -> Self {
        Self::from_search_roots()
    }

    /// 从**指定的** `.env` 读（测试用）。
    ///
    /// ⚠️ 找不到就返回 `NotAvailable`，**不 panic** ——
    /// 调用方要能区分「没配」和「配错了」。没配 key 是正常的开发状态。
    pub fn from_file(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        LOAD_ONCE.call_once(|| {
            // 显式路径：找不到就静默失败，由下面的 `llm_credentials()` 报错。
            let _ = dotenvy::from_path(path);
        });
        Self { loaded: true }
    }

    fn from_search_roots() -> Self {
        LOAD_ONCE.call_once(|| {
            // 从 crate 目录向上，最多找 4 层（crates/x → crates → workspace 根）。
            // ⚠️ `dotenvy::dotenv()` 默认只从 cwd 找 —— 在 `cargo test` 里 cwd 是
            //    crate 根，`.env` 在 workspace 根，**它自己找不到**（实测过）。
            let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            for _ in 0..4 {
                let candidate = dir.join(".env");
                if candidate.exists() {
                    let _ = dotenvy::from_path(&candidate);
                    return;
                }
                if !dir.pop() {
                    break;
                }
            }
            // 没找到：不报错。cargo test 时大量测试根本不碰 LLM，
            // 为了一个 .env 让它们全失败是不合理的。
        });
        Self { loaded: true }
    }

    /// 读一个环境变量，空串当没配（`.env` 里写 `X=` 是常见笔误）。
    fn var(key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.trim().is_empty())
    }
}

impl Default for FakeAccount {
    fn default() -> Self {
        Self::new()
    }
}

/// **一个永远报错的凭据来源** —— 只用在「给了自定义 LLM 工厂」的场景。
///
/// # 为什么需要它
///
/// 测试用 `with_llm_factory(|spec, role| ...)` 时，工厂自己造 client，
/// **根本不需要凭据**。但 `IdesAgentHost` 结构体里必须有那个字段。
///
/// ⇒ 塞一个「一碰就报错」的进去。
///
/// ⚠️ 这不是多此一举：如果将来谁把代码改成「工厂里忘了造 client、走去用真凭据」，
/// 会**立刻**看到「测试不该要凭据」这个明确错误 ——
/// 而不是静默地读了一个真的 `.env`、然后对外发了真请求。
/// （**静默降级比报错危险**。）
pub struct NeverUsedCredentials;

impl CredentialSource for NeverUsedCredentials {
    fn llm_credentials(&self) -> Result<LlmCredentials, CredentialError> {
        Err(CredentialError::NotAvailable(
            "这个 host 是测试用的（给了自定义 LLM 工厂），不该向凭据来源要东西。\
             如果你看到这条，说明有代码路径绕过了工厂去走真凭据。"
                .into(),
        ))
    }
}

impl CredentialSource for FakeAccount {
    fn llm_credentials(&self) -> Result<LlmCredentials, CredentialError> {
        debug_assert!(self.loaded, "FakeAccount 必须经 new()/from_file() 构造");

        let api_key = Self::var("IDES_API_KEY").ok_or_else(|| {
            CredentialError::NotAvailable(
                "没配 IDES_API_KEY。开发环境请 cp .env.example .env 后填值".into(),
            )
        })?;

        // ⚠️ base_url 空串是**危险的**：reqwest 会把它当成相对路径，报一个
        //    完全看不懂的错。这里拦一道，把原因说清。
        let base_url = Self::var("IDES_BASE_URL").ok_or_else(|| {
            CredentialError::NotAvailable(
                "没配 IDES_BASE_URL（应为网关地址，如 https://api.deepseek.com）".into(),
            )
        })?;

        Ok(LlmCredentials { api_key, base_url })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_key_reports_not_available_not_panic() {
        // 用一个不存在的 .env，且确保环境里没有 key
        let a = FakeAccount::from_file("/nonexistent/path/.env");
        // ⚠️ 这个测试只在当前进程没有 IDES_API_KEY 时成立 ——
        //    有的话（比如跑真 LLM 测试时）跳过，别让它假失败。
        if std::env::var("IDES_API_KEY").is_ok() {
            eprintln!("⏭  跳过：当前进程已有 IDES_API_KEY，验不了「没配」这条");
            return;
        }
        match a.llm_credentials() {
            Err(CredentialError::NotAvailable(msg)) => {
                assert!(msg.contains("IDES_API_KEY"), "错误信息该指明缺哪个：{msg}");
            }
            other => panic!("应当是 NotAvailable，实际: {other:?}"),
        }
    }
}
