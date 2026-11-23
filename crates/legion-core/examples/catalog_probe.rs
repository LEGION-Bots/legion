//! 探针：**端到端跑一遍「providers.toml → 拉 /models → 合并 → 写缓存」**（#487）。
//!
//! ```bash
//! LEGION_HOME=/tmp/legion-cat-test cargo run -q -p legion-core --example catalog_probe
//! ```
//!
//! ⚠️ 跑第二遍时它应当从缓存直接给出清单（不打网络）。
fn main() {
    let roots = legion_core::Roots::detect();
    let data = roots.data().to_path_buf();
    println!("data 根 = {}", data.display());

    // ① 读 providers.toml
    let list = legion_core::providers::load(&data)
        .ok()
        .flatten()
        .unwrap_or_else(legion_core::providers::default_list);
    println!(
        "providers.toml: {:?}",
        list.providers.iter().map(|p| &p.id).collect::<Vec<_>>()
    );

    // ② 解析凭据
    let secrets = data.join("secrets");
    let mut sources = Vec::new();
    for p in &list.providers {
        // ⚠️ 这个 example 需要 BYOK 开关 —— 不带 feature 时 `providers::load()`
        //    会**直接返回 None**（当成没配过），现象是「一个 provider 都没有」。
        //    ⇒ 跑它要加 `--features byok`。
        if !legion_core::providers::BYOK_ENABLED {
            println!("⚠️ 这个构建不含 BYOK ⇒ providers.toml 不会被读。请加 --features byok 重跑。");
        }

        if p.kind != legion_core::providers::ProviderKind::Custom {
            continue;
        }
        // ⚠️ 明文 key / secrets 的二选一判据**不在这里重复**（#630）——
        //    调 `resolve_api_key`，跟生产主路径用的是同一个函数。
        let Some(b) = p.base_url.clone() else {
            continue;
        };
        match p.resolve_api_key(&secrets) {
            Ok(Some(k)) => sources.push(legion_core::model_catalog::ProviderSource {
                id: p.id.clone(),
                base_url: b,
                api_key: k,
                manual_models: p.models.clone().unwrap_or_default(),
            }),
            Ok(None) => {}
            Err(e) => println!("  ⚠️ {} 的 key 读不出来：{e}", p.id),
        }
    }
    println!(
        "可拉取的 provider: {:?}",
        sources.iter().map(|s| &s.id).collect::<Vec<_>>()
    );

    // ③ 先看缓存
    match legion_core::model_catalog::load_cache(&data) {
        Ok(Some(c)) => println!(
            "缓存: {} 条，新鲜={}，fetched_at={:?}",
            c.models.len(),
            c.is_fresh(legion_core::model_catalog::now_secs()),
            c.fetched_at
        ),
        Ok(None) => println!("缓存: 没有"),
        Err(e) => println!("缓存: 坏了（{e}）"),
    }

    // ④ 拉 + 合并
    let t = std::time::Instant::now();
    let out = legion_core::model_catalog::fetch_all(&sources, std::time::Duration::from_secs(20));
    for (id, e) in &out.failures {
        println!("  ❌ {id}: {e}");
    }
    println!("拉到 {} 条（耗时 {:?}）", out.models.len(), t.elapsed());
    let cat = legion_core::model_catalog::ModelCatalog {
        models: out.models,
        fetched_at: Some(legion_core::model_catalog::now_secs()),
    };

    // ⑤ 分组
    for (pid, ms) in cat.by_provider() {
        println!("  {pid}: {} 条", ms.len());
    }

    // ⑥ 写缓存
    match legion_core::model_catalog::save_cache(&data, &cat) {
        Ok(()) => println!(
            "缓存已写 → {}",
            legion_core::model_catalog::path(&data).display()
        ),
        Err(e) => println!("⚠️ 缓存写失败：{e}"),
    }

    // ⑦ 重名检查（真数据里有没有跨 provider 重名）
    let mut seen: std::collections::HashMap<&str, Vec<&str>> = Default::default();
    for m in &cat.models {
        seen.entry(m.model_id.as_str())
            .or_default()
            .push(m.provider_id.as_str());
    }
    let dups: Vec<_> = seen.iter().filter(|(_, v)| v.len() > 1).collect();
    println!("跨 provider 重名的模型: {} 个", dups.len());
    for (id, ps) in dups.iter().take(3) {
        println!("  {id} ← {ps:?}");
    }
}
