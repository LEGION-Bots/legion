//! 凭据源（[`CredentialSource`]）—— 喂给 [`crate::IdesAgentHost::new`] 的那一个。
//!
//! 从壳里搬来（#1738）：原来住在 `crates/legion-webui/src-tauri/src/agent_cmds.rs`，
//! 是两个 `#[cfg(dev)]` / `#[cfg(not(dev))]` 的同名私有函数。
//!
//! # ⚠️ 为什么现在合成一个函数、`dev` 由调用方传
//!
//! `cfg(dev)` 是 **tauri-build** 的编译期开关 —— 只有 `src-tauri` 有它
//! （`tauri-build/src/lib.rs:714` 的 `cfg_alias("dev", is_dev())`，读 tauri crate 传出的
//! `DEP_TAURI_DEV`）。本 crate 没有这个 cfg；将来的 CLI 也没有「tauri dev」这回事。
//! ⇒ 判定留给入口：壳传 `cfg!(dev)`，CLI 自己决定传什么。
//!
//! ## ⚠️ 为什么判据是 `dev` 而不是 `debug_assertions`
//!
//! 2026-11-06 实测：`tauri build --debug` 打出来的包 `dev=false` 但
//! `debug_assertions=true`。用 `debug_assertions` 会把「给用户调试的 debug 包」
//! 误判成开发态 ⇒ 去读一个在用户机器上不存在的源码路径。
//!
//! ## 历史：以前为什么必须是两个同名函数（#486）
//!
//! | 写法 | release 二进制里 `FakeAccount` | 能不能绕过 |
//! |---|---|---|
//! | `if cfg!(dev) { .. } else { .. }` | **还在**（两个分支都编译） | ✅ 能 |
//! | `#[cfg(dev)]` / `#[cfg(not(dev))]` 两份 | **不存在**（整块没参与编译） | ❌ 不能 |
//!
//! 判据：**`cfg!(..)` 是运行期取一个布尔值，`#[cfg(..)]` 是编译期删代码。**
//!
//! ⚠️ 2026-11-16 之后 `FakeAccount` 整个类型已经删了（它既是 `.env` 读取又是凭据源，
//! 两件事都搬走了）—— dev 那条只剩 `DgcAccount` / `ProvidersCredentials`，
//! **两条在 release 里本来就都合法存在**（`resolve_provider_sources` 照读
//! `providers.toml` 的 custom）。所以不再需要「编译期删掉一条」那个手段；
//! #486 的判据本身没动：**release 产物里搜不到 `IDES_API_KEY`**。

use std::path::PathBuf;
use std::sync::Arc;

use legion_core::credentials::CredentialSource;

/// **凭据源** —— `dev` 由入口传（见模块文档）。
///
/// | `dev` | 走哪条 |
/// |---|---|
/// | `true`（`tauri dev` / `tauri build --debug`） | 配了 `DGC_BASE_URL` → 真账户；否则 `providers.toml` 的 custom |
/// | `false`（release） | **只有** `DgcAccount` 一条（没登录也构造成功，见下） |
pub fn credential_source(
    data_root: PathBuf,
    dev: bool,
) -> Result<Arc<dyn CredentialSource>, String> {
    if dev {
        dev_source(data_root)
    } else {
        release_source(data_root)
    }
}

/// **dev**：两条路 —— 配了 `DGC_BASE_URL` 就走真账户（能测登录），
/// 否则从 `providers.toml` 读 custom provider 的凭据。
///
/// # ⭐ 两条路（issue #580）
///
/// | `DGC_BASE_URL` | 装配成什么 | 干什么用 |
/// |---|---|---|
/// | 有 | `DgcAccount` | **dev 联调**：发码 / 登录真打到 dev server |
/// | 没有 / 空串 | `ProvidersCredentials` | **本地模式**：读 `providers.toml`，没 dev server 时的唯一活路 |
///
/// 「没有 dev server 也得能跑」是煊 2026-11-14 定的（#486 §三）⇒
/// `DGC_BASE_URL` 是**可选开关**，不是必需配置，**缺了不许报错**。
///
/// # ⚠️⚠️ 这个函数**不碰 `.env`**（煊 2026-11-16 拍板）
///
/// `.env` → 进程环境是壳的 `main.rs` 在 `#[cfg(dev)]` 下调的（`dotenvy` 一次）。
/// `DgcAccount::from_env()` 只读 `std::env::var`，**它自己不碰 `.env`**。
///
/// | 事 | 归谁 |
/// |---|---|
/// | 加载 `.env`（dev 便利，如 `DGC_BASE_URL`） | **`main.rs`**，`#[cfg(dev)]` 门控 |
/// | 凭据从哪来 | `providers.toml`（本函数） |
///
/// `IDES_API_KEY` / `IDES_BASE_URL` / `IDES_MODEL` **全部退役** ——
/// 它们只有「一组」凭据 + 一个全局模型，撑不起多 provider（#487 的起因）。
fn dev_source(data_root: PathBuf) -> Result<Arc<dyn CredentialSource>, String> {
    // ① 配了 `DGC_BASE_URL` ⇒ 接真账户，dev 也能测登录。
    //
    // ⚠️ 这一条**先判**：它优先于 providers.toml 里的 custom。
    //    理由：dev 想测登录链路时，用的必须是 dgc 的凭据，
    //    不然「登录成功了但请求发去了 magpie」这种组合根本验不了。
    if let Some(base) = dev_dgc_base_url() {
        eprintln!("[legion] 🔗 dev 连账户服务：{base}");
        let dgc = crate::dgc_account::DgcAccount::from_env().map_err(|e| {
            format!("dev 里 DGC_BASE_URL 已配（{base}），但构造 DgcAccount 失败：{e}")
        })?;
        // ⚠️ **这里不判 `is_signed_in()`** —— 那是 release 的判据（#486）。
        //    dev 第一次测登录时**必然**没登录，提前拦就永远走不到登录页。
        return Ok(Arc::new(dgc));
    }

    // ② 没配 ⇒ 从 providers.toml 读 custom provider 的凭据。
    let prov = crate::ProvidersCredentials::new(&data_root);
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
fn dev_dgc_base_url() -> Option<String> {
    std::env::var(crate::dgc_account::BASE_URL_ENV)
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
/// **但放错了位置**：这个函数在 `AgentService::new` 里被调，而那是**进程启动那一刻**——
/// 窗口都还没出来。首次安装的用户此刻必然没登录 ⇒ 构造失败 ⇒
/// `main.rs` 把结果钉成 `AgentState::Broken("未登录")`（`.manage()` 是个**不可变值**）
/// ⇒ 用户登录成功后，**没有任何代码去重建它**
/// ⇒ 整条 agent 链全挂，直到重启应用。
///
/// 这就是 #609 的根因。而且它**只在打包版**现形 ——
/// `tauri dev` / `build --debug` 走上面 `dev_source` 那条，压根不判登录。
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
fn release_source(data_root: PathBuf) -> Result<Arc<dyn CredentialSource>, String> {
    use crate::dgc_account::DgcAccount;

    let _ = data_root;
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
