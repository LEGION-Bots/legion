//! **起 `local_server` + LLM router（+ 后台拉价表）** —— 入口共用的那一份（#1738）。
//!
//! 从壳 `main.rs` 的 `setup` 块搬来（原来是一整段内联代码）：
//!
//! ```text
//! resolve_provider_sources → 默认 provider id → LlmUpstream::pending + sync_providers
//!   → local_server::init(ServerOptions { assets, llm }) → usage_ledger::spawn_price_refresh
//! ```
//!
//! # ⚠️ 它**不**装路由表、也不拉模型清单
//!
//! | 事 | 归谁 | 为什么 |
//! |---|---|---|
//! | 路由表（`legion.toml` 的 `model` → 表） | [`legion_core::local_server::model_routes::reload_from_profiles`] | 壳是「先迁移（`migrate_missing_models`）→ 再装表」，两步分开给 |
//! | 模型清单的后台刷新 | 壳（`model_catalog::fetch_and_store`） | 拉完要 `emit` 给前端 |
//!
//! ⚠️ **漏了装路由表**：逻辑名查不到 ⇒ 请求直接回 `LogicNameNotConfigured`。
//!
//! # 返回值
//!
//! 装配时解析到的 provider 凭据（[`ProviderSource`]）—— 壳拿它去后台拉模型清单，
//! 免得再解析一遍（同一时刻的「dgc 登录了没」只有一个答案）。

use std::path::Path;
use std::sync::Arc;

use legion_core::local_server::{AssetSource, ServerOptions};
use legion_core::model_catalog::ProviderSource;

/// 起 `local_server` + 把 router 接上；成功返回装配时用的 provider 凭据。
///
/// `assets` 由调用方定：壳是「dev 探测 vite 可达 → Vite；否则 `Embedded(asset_resolver)`」，
/// 那是 tauri 的概念，本函数不认识。
pub fn start_llm_router(
    data_root: &Path,
    assets: AssetSource,
) -> Result<Vec<ProviderSource>, String> {
    // ⭐⭐ **provider → 已解析的凭据**（#487）。
    //
    // ⚠️ 只解析**一次**：`llm_upstream` 装配要它、返回值（模型清单拉取）也要它。
    //    写两遍的后果是两处各判一次「dgc 登录了没」——
    //    而登录态是**会变的**，两次判断之间可能不同 ⇒ 上游用一组、清单用另一组。
    let sources = crate::boot::resolve_provider_sources(data_root);

    // ⭐ **默认 provider 的 id —— 即使一条凭据都没有也要知道**（#622）
    //
    // 它只有一个用途：`RouteTable.default_provider`（逻辑名查不到时落到哪）。
    // **没凭据也仍然是个确定的名字** —— providers.toml 里第一条的 id 是配置，
    // 不是运行时状态。
    //
    // ⚠️ 别用 `sources.first()` —— 那是「**有凭据的**第一条」，
    //    没登录时它是空的，而我们正要处理那种情况。
    let default_provider_id = {
        let pl = legion_core::providers::load(data_root)
            .ok()
            .flatten()
            .unwrap_or_else(legion_core::providers::default_list);
        pl.providers
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| {
                legion_core::local_server::llm_router::DEFAULT_PROVIDER_ID.to_string()
            })
    };

    // ⭐⭐⭐ **无条件建，能填什么填什么**（#622，2026-11-17）
    //
    // ## 以前是什么样（「倒反天罡」）
    //
    // ```ignore
    // match sources.split_first() {
    //     None => None,                    // ← 一条凭据都没有 ⇒ **没有 router**
    //     Some(def) => Some(LlmUpstream::new(..)),
    // }
    // ```
    //
    // 首次安装的用户**启动那一刻必然没登录** ⇒ `sources` 空（dgc 那条
    // 拿不到凭据）⇒ `llm = None`。而 `local_server::init` 是**幂等**的
    // （起了就不再起）⇒ **登录之后永远填不进来**。
    //
    // 实测（#622 日志）：
    //
    // ```text
    // [models] 拉到了默认模型 "deepseek-flash"，但没起 router ⇒ 不填
    // ```
    //
    // ## 现在
    //
    // 启动建一个**空表的** `LlmUpstream`（`is_configured()` = false，
    // `/v1/*` 回 503 并说清缺什么 —— 那是「还没就绪」该有的样子），
    // **登录成功后 `sync_llm_providers()` 把凭据填进去**。
    //
    // ⚠️ custom provider（用户自己配的 key）**不需要登录**，所以启动时
    //    就该能用 ⇒ 正确形状不是「只在登录后建」，而是**两个时机都做**。
    //
    // ⚠️ 路由表里没有「默认模型」这个概念（#648）—— 用哪个模型只看 `legion.toml`
    //    （经 `load_from_profiles` 进表）；查不到就报错，不静默兜底。
    let token = legion_core::local_server::auth::new_token();
    // dev 才打 token（方便 curl 验）；release 不打 —— 那是长期凭据，
    // 日志文件在 `~/.legion/logs/`，没必要让它在盘上多躺一份。
    if cfg!(debug_assertions) {
        eprintln!("[llm-router] curl 用的 token: {token}");
    }

    // ⚠️ 第一个参数是 **provider_id**，必须是配置里第一条的 id ——
    //    固定用 DEFAULT_PROVIDER_ID 的话，用户配了 `provider = "magpie"`
    //    会查不到上游 ⇒ 502（回归测试抓过这个）。
    let up =
        legion_core::local_server::llm_router::LlmUpstream::pending(default_provider_id, token);

    let n = up.sync_providers(&sources);
    if n == 0 {
        // ⚠️ **不静默降级成「不校验」** —— 那等于开一个无鉴权代理。
        //    宁可整条 `/v1/*` 503，而且日志里说清楚缺什么。
        eprintln!(
            "[llm-router] ⚠️ 还没有可用的 provider ⇒ /v1/* 会回 503。\n\
             [llm-router]    要么登录 dgc（登录后会自动填），要么配 {}",
            legion_core::providers::path(data_root).display()
        );
    } else if cfg!(debug_assertions) {
        for s in &sources {
            eprintln!("[llm-router] provider {} → {}", s.id, s.base_url);
        }
    }

    legion_core::local_server::init(ServerOptions {
        assets,
        llm: Some(Arc::new(up)),
    })
    .map_err(|e| e.to_string())?;

    // ⭐ 后台拉一次价表（用了算 ≈USD）—— 不挡启动，不挡请求。
    //    缓存新鲜时 `cost::resolve` 直接返缓存，不碰网络。
    legion_core::local_server::usage_ledger::spawn_price_refresh();

    if let Some(srv) = legion_core::local_server::global() {
        eprintln!("[server] http://127.0.0.1:{} （viewer 用）", srv.port);
    }

    Ok(sources)
}
