//! **平台模型清单的刷新**（#612）。
//!
//! 一件事：拿用户 JWT → `GET {DGC_BASE_URL}/v1/llm/available-models` → 交出去。
//!
//! ## ⚠️⚠️ 为什么它必须是「能再刷一次」的
//!
//! 默认模型的真实来源要**登录 + 网络**，而进程启动那一刻两者都可能没就绪：
//!
//! | 场景 | 启动那一刻 | 结果 |
//! |---|---|---|
//! | 首次安装 | 没登录 | 拉不到 |
//! | 断网 | 有登录态但连不上 | 拉不到 |
//! | 正常已登录 + 通网 | 都能拿到 | 拉到了 |
//!
//! 如果把「拉到没拉到」在启动时定死（以前那种 `const DEFAULT_MODEL = "deepseek-flash"`），
//! 前两种用户就**永远**是错的 —— 那就是 #609 的形状：启动时判死、之后永不重建。
//!
//! ⇒ 这个模块是**幂等**的，登录成功后 `auth_cmds` 会再调一次。
//!
//! ## ⚠️ 为什么 `Ok(None)` 不是错误
//!
//! 没登录是**合法状态**（dev、刚装好）。它跟「登录了但 dgc 挂了」必须分开：
//!
//! - `Ok(None)` —— 没登录，不发请求，静默
//! - `Err(e)` —— 登录了但拉失败，**要吭声**（日志 + 界面上说清楚）

use std::path::Path;

use legion_core::model_catalog::AvailableModels;

/// 拉超时。跟 `model_catalog::fetch_from` 那边的量级一致。
///
/// ⚠️ 别给太大：这是在**后台线程**里跑的，大了只是让线程多活一会儿；
/// 但也不能太小，dgc dev server 在 WSL 里、还要过一层端口转发，500ms 不够。
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// 拉一次商品清单。
///
/// # 返回
///
/// | 结果 | 含义 | 调用方该做什么 |
/// |---|---|---|
/// | `Ok(Some(a))` | 拉到了 | 用 `a.default_model()` 填路由表 |
/// | `Ok(None)` | **没登录** | 静默 —— 这是合法状态，不是错误 |
/// | `Err(e)` | 登录了但拉失败 | 打日志，说清原因 |
pub fn fetch(data_root: &Path) -> Result<Option<AvailableModels>, String> {
    use legion_ides::dgc_account::DgcAccount;

    // ⚠️ `from_env()` 失败 = 这个包压根没配 DGC_BASE_URL（构建配置缺失）。
    //    那不是「用户该修」的事，但也不该让启动挂掉 —— 当成「拉不到」报出来。
    //
    // ⚠️ 注意这跟「没登录」是**两件不同的事**，返回也不同：
    //
    // | 情况 | 返回 | 为什么 |
    // |---|---|---|
    // | 没有 DGC_BASE_URL | `Err` | 包打错了，是**我们的问题** |
    // | 有 base_url 但没登录 | `Ok(None)` | 合法状态，静默 |
    //
    // 把它俩糊在一起会让首次安装的用户在日志里看到一堆失败。
    let dgc = DgcAccount::from_env().map_err(|e| format!("构造 DgcAccount 失败：{e}"))?;
    fetch_with(&dgc, data_root)
}

/// 跟 [`fetch`] 一样，但**账户由调用方给**。
///
/// ## ⚠️ 为什么要拆出这一层
///
/// 原来只有一个 `fetch()`，测试里直接调它 —— 那就**绑死在测试机的环境上**了：
///
/// | 这台机器 | `from_env()` | 结果 |
/// |---|---|---|
/// | 配了 `DGC_BASE_URL`、没登录 | Ok | `Ok(None)` ⇒ 断言通过 |
/// | **没配**（CI、干净的开发机） | Err | `Err(...)` ⇒ **断言红** |
///
/// 我第一版就是这么写的，CI 立刻挂了 —— 典型的「拿我这边的现状当系统的实际」。
///
/// ⇒ 拆出这一层，测试用 `DgcAccount::with_transport()` 造一个受控账户，
/// 跟环境彻底解耦。
pub fn fetch_with(
    dgc: &legion_ides::dgc_account::DgcAccount,
    _data_root: &Path,
) -> Result<Option<AvailableModels>, String> {
    // ⚠️ **没登录就静默返回 None**，不发请求。
    //    发的话会是一个注定失败的请求，而日志里那条失败会让
    //    「没登录」和「服务挂了」看起来一样。
    if !dgc.is_signed_in() {
        return Ok(None);
    }

    // JWT：`access_token()` 每次现刷（见它的注释 —— 轮换后的 refresh 会写回）。
    let jwt = dgc
        .access_token()
        .map_err(|e| format!("拿 access_token 失败：{e}"))?;

    let avail = legion_core::model_catalog::fetch_available(dgc.base_url(), &jwt, TIMEOUT)?;
    Ok(Some(avail))
}

/// 拉一次，**并把默认模型填进路由表**。
///
/// 这是给两个调用点用的同一个入口（启动、登录后）——
/// 两处各写一遍会导致「启动时填一半、登录后填另一半」。
///
/// ## ⚠️ 调用时机
///
/// 必须在 `local_server::init` **之后**（它填的是 server 里的路由表）。
/// 没起 server（viewer / 测试）⇒ `global()` 是 `None` ⇒ 跳过填，
/// 那只意味着「平台默认模型」这个概念不适用，不是错。
pub fn refresh(data_root: &Path) -> Result<Option<AvailableModels>, String> {
    let got = fetch(data_root)?;

    let Some(avail) = got.as_ref() else {
        // 没登录 —— 静默。这是合法状态（dev / 刚装好）。
        return Ok(None);
    };

    // ── 填默认模型 ──
    if let Some(def) = avail.default_model() {
        let filled = legion_core::local_server::global()
            .map(|srv| srv.set_default_model(def))
            .unwrap_or(false);
        if filled {
            eprintln!(
                "[models] ⭐ 平台默认模型 = {def:?}（来自 dgc available-models，{} 个在售）",
                avail.models.len()
            );
        } else {
            // 没起 router —— 不是错，说一句就行。
            eprintln!("[models] 拉到了默认模型 {def:?}，但没起 router ⇒ 不填（viewer / 测试）");
        }
    } else if !avail.empty && !avail.models.is_empty() {
        // ⚠️ 契约被违反（#612 保证「永不为空（除非 empty）」）。
        //
        // **不能自己挑一个** —— 那就又变回「我们替用户决定用哪个模型」了，
        // 只是把写死的位置从源码挪到了运行时。吭声，让人去修服务端。
        eprintln!(
            "[models] ⚠️⚠️ available-models 给了 {} 个模型，但**没有 `default_model`** —— \
             契约不匹配（#612 说除非 empty 否则永不为空）。\n\
             [models]    不会自己挑一个，默认模型保持「未知」。",
            avail.models.len()
        );
    } else if avail.empty {
        // 这是正常状态（还没配货），不是故障 —— 别用 ⚠️ 吓人。
        eprintln!("[models] dgc 说一个在售模型都没有（empty: true）—— 还没配货，不是故障");
    }

    Ok(got)
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_ides::dgc_account::DgcAccount;
    use std::sync::Arc;

    /// 一个**保证不存在**的 session 路径。
    ///
    /// ⚠️ 不引 `tempfile` —— 这个 crate 没有 dev-dependencies，
    /// 为一条测试拉一个包不划算。目录不存在 ⇒ `load_session()` 必失败
    /// ⇒ `is_signed_in()` = false，这就够了。
    fn 不存在的_session() -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("legion-model-refresh-test-{}", std::process::id()))
            .join("session.toml")
    }

    /// 造一个**没登录**的账户（session 文件不存在）。
    ///
    /// ⚠️ 用 `with_transport` 而不是 `from_env()` —— 后者绑死环境变量，
    /// 在没配 `DGC_BASE_URL` 的机器（CI 就是）上直接 Err。
    /// 我第一版就踩了这个，CI 红给我看。
    fn 未登录的账户() -> DgcAccount {
        struct NeverUsed;
        impl legion_ides::dgc_account::DgcTransport for NeverUsed {
            fn call(
                &self,
                _req: legion_ides::dgc_account::DgcRequest,
            ) -> Result<legion_ides::dgc_account::DgcResponse, legion_ides::dgc_account::DgcError>
            {
                // ⚠️ 走到这里说明**发了请求** —— 那正是这条测试要防的
                panic!("未登录时不该发任何网络请求");
            }
        }
        DgcAccount::with_transport(
            "http://dgc.invalid",
            Arc::new(NeverUsed) as Arc<dyn legion_ides::dgc_account::DgcTransport>,
            不存在的_session(),
        )
    }

    /// ⭐ **没登录 = 合法状态**（`Ok(None)`），不是错误，也**不发请求**。
    ///
    /// 判据两半，缺一不可：
    /// - 返回 `Ok(None)` 而不是 `Err` ⇒ 首次安装的用户日志里不会一堆失败
    /// - **真的没发请求**（上面的 transport 会 panic）⇒ 不做注定失败的尝试
    #[test]
    fn 没登录时返回_none_并且不发请求() {
        let acc = 未登录的账户();
        assert!(!acc.is_signed_in(), "前提：构造出来就是未登录");

        let r = fetch_with(&acc, &std::env::temp_dir());
        assert!(
            matches!(r, Ok(None)),
            "没登录必须是 Ok(None)（合法状态），实际：{r:?}"
        );
    }

    /// ⚠️ **没配 base_url 是另一件事**，必须报错（那是包打错了）。
    ///
    /// 这条不能跟上面糊在一起：糊了的话，包打错了的现象会是「静默没模型」，
    /// 而没人会想到去查构建配置。
    #[test]
    fn 没配_base_url_时报错_不静默() {
        // 这个测试**故意**依赖 `from_env()`：它验的就是 from_env 失败时的行为。
        // ⚠️ 只在没配 DGC_BASE_URL 的环境里有效 —— 配了的话跳过（前提不成立）。
        if std::env::var("DGC_BASE_URL")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
        {
            return;
        }
        let r = fetch(&std::env::temp_dir());
        assert!(
            r.is_err(),
            "没有 DGC_BASE_URL 必须报错（这是构建配置缺失），实际：{r:?}"
        );
        assert!(
            r.unwrap_err().contains("DGC_BASE_URL"),
            "报错要说清缺的是什么"
        );
    }
}
