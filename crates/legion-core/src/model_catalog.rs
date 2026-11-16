//! ⭐⭐ **模型候选清单**（#487）—— 从各 provider 用**标准 OpenAI `/models`** 拉回来合并。
//!
//! # 只用标准 OpenAI 字段（煊 2026-11-16 拍板）
//!
//! > 「所有的模型列表都用标准的 openai api 的 `/models` 拉就行了。」
//!
//! ```json
//! { "object": "list",
//!   "data": [ { "id": "deepseek-flash", "object": "model",
//!               "created": 0, "owned_by": "workbuddy" } ] }
//! ```
//!
//! ⚠️ **不依赖任何厂商扩展字段**。本机 magpie 会额外回 `context_length` /
//! `reasoning_levels` / `modalities` 这些 —— 但别的网关（OpenAI 官方、自建）
//! 根本没有。依赖它们就＝**绑死在某个网关上**，而 legion 要连的是所有网关。
//!
//! ⇒ 扩展字段一个都不读。要展示 token 数、能力这些，将来是另一件事。
//!
//! # ⚠️⚠️ 唯一标识是 `(provider_id, model_id)`
//!
//! 不同 provider **必然重名** —— `gpt-4o`、`deepseek-flash` 谁都有。
//! 只用 `model_id` 的话，用户切了 provider，另一个 provider 的同名模型会静默生效：
//! 花钱的账户变了、能力可能完全不同、**界面上看不出来**。
//!
//! 这跟 `ModelPreset::provider_id` 是同一条判据。
//!
//! # ⚠️ 缓存：过期不删，只标 stale
//!
//! | | 行为 |
//! |---|---|
//! | 新鲜（< [`TTL_SECS`]） | 直接用 |
//! | 过期 | **仍然返回**，但 `is_fresh()` 是 `false`（调用方决定要不要刷新） |
//! | 没有缓存 | `None` ⇒ 调用方必须知道「我不知道有哪些模型」 |
//!
//! ## 为什么过期不删
//!
//! 煊的场景：「外出想本地 test」。**离线时缓存是唯一的数据来源** ——
//! 过期就删等于「没网 = 什么模型都选不了」。
//!
//! 而模型列表变化**很慢**（一个 provider 几周才加一个模型），
//! 拿一天前的清单比「什么都没有」好得多。
//!
//! ⚠️ 但**必须标出来**：不然「服务端下架了，客户端还在用」会变成
//! 「用户选了一个不存在的模型，报一个看不懂的 404」。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 缓存多久算「新鲜」。24 小时。
///
/// ⚠️ 这个数字的依据：模型列表变化很慢（不是实时数据），
/// 而拉一遍要打 N 个网络请求。一天一次是「够新且不烦人」的平衡。
pub const TTL_SECS: u64 = 24 * 60 * 60;

const FILE_NAME: &str = "models-cache.json";

/// 一条候选模型。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelEntry {
    /// 哪个 provider 的（**唯一标识的另一半**，见模块注释）。
    pub provider_id: String,
    /// `/models` 返回的 `id`。
    ///
    /// ⚠️ **用它，不是 `display_name`** —— 拿显示名当 model 参数会 400
    /// （`model_routes.rs` 里那条实测：`deepseek-v4.1-flash` 400）。
    pub model_id: String,
    /// 显示名。**只有 provider 真给了才有** —— 标准 OpenAI 没有这个字段，
    /// 那时界面显示 `model_id` 就行。
    ///
    /// ⚠️ 不要编一个（比如把 `deepseek-flash` 变成 "Deepseek Flash"）——
    /// 界面上的名字该跟 API 里的 id 对得上，否则用户搜不到。
    pub display_name: Option<String>,
}

impl ModelEntry {
    /// 界面 / 日志里用的名字。
    pub fn label(&self) -> &str {
        self.display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.model_id)
    }

    /// `provider/model` —— **日志里**用它，因为单看 model_id 分不清是谁的。
    pub fn qualifier(&self) -> String {
        format!("{}/{}", self.provider_id, self.model_id)
    }
}

/// 一份缓存下来的候选清单。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelCatalog {
    /// 拉回来的全部模型（**顺序 = provider 的顺序 + 各自 `/models` 的顺序**）。
    ///
    /// ⚠️ 不要在这里去重（跨 provider 重名是**合法**的），
    /// 也不要在 core 里排序 —— 排序是展示层的事（按 provider 分组、按名字排）。
    pub models: Vec<ModelEntry>,
    /// 上次拉取成功的时刻（epoch 秒）。
    ///
    /// ⚠️ `None` = **从没成功拉过**（不是「很久以前」）。
    /// 界面该区分这两种：「还没拉过」和「拉到过但旧了」。
    pub fetched_at: Option<u64>,
}

impl ModelCatalog {
    /// 新鲜吗（`fetched_at` 在 TTL 内）。
    pub fn is_fresh(&self, now: u64) -> bool {
        match self.fetched_at {
            Some(t) => now.saturating_sub(t) < TTL_SECS,
            None => false,
        }
    }

    /// 按 provider 分组（展示层用）。
    ///
    /// ⚠️ 用 `BTreeMap` 而不是 `HashMap`：**输出顺序必须稳定**，
    /// 否则界面上每刷新一次下拉框里的分组就换位置。
    pub fn by_provider(&self) -> BTreeMap<&str, Vec<&ModelEntry>> {
        let mut out: BTreeMap<&str, Vec<&ModelEntry>> = BTreeMap::new();
        for m in &self.models {
            out.entry(m.provider_id.as_str()).or_default().push(m);
        }
        out
    }

    /// 按 `(provider_id, model_id)` 找一条。**两个都要** —— 只按 model 找会撞名。
    pub fn find(&self, provider_id: &str, model_id: &str) -> Option<&ModelEntry> {
        self.models
            .iter()
            .find(|m| m.provider_id == provider_id && m.model_id == model_id)
    }

    /// 某 provider 下的模型数（日志用）。
    pub fn count_for(&self, provider_id: &str) -> usize {
        self.models
            .iter()
            .filter(|m| m.provider_id == provider_id)
            .count()
    }
}

/// 现在（epoch 秒）。
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ── 缓存读写 ─────────────────────────────────────────────────────────

pub fn path(data_root: &Path) -> PathBuf {
    data_root.join(FILE_NAME)
}

/// 读缓存。
///
/// - `Ok(None)` —— 没有缓存文件（从没拉过）
/// - `Err(e)` —— 文件坏了 / 读不了
///
/// ⚠️ **坏缓存不该让启动失败** —— 调用方拿到 `Err` 应当当成「没有」，
/// 然后去拉一次。缓存是**加速器**，不是事实源。
pub fn load_cache(data_root: &Path) -> Result<Option<ModelCatalog>, String> {
    let p = path(data_root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let cat: ModelCatalog =
        serde_json::from_str(&text).map_err(|e| format!("{} 不是合法 JSON：{e}", p.display()))?;
    Ok(Some(cat))
}

/// 写缓存（**原子写**）。
pub fn save_cache(data_root: &Path, cat: &ModelCatalog) -> Result<(), String> {
    let p = path(data_root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建 {} 失败：{e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(cat).map_err(|e| format!("序列化失败：{e}"))?;

    // 原子写：`.tmp` → rename。写到一半被杀 ⇒ 下次读到半截 JSON ⇒
    // 整个清单丢（同 registries.rs / providers.rs 的判据）。
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 {} 失败：{e}", p.display()))?;
    Ok(())
}

// ── 拉取 ─────────────────────────────────────────────────────────────

/// 从一个 provider 拉 `/models`。
///
/// # ⚠️ 按标准 OpenAI 解析
///
/// 只认 `data[].id`（+ 可选的 `display_name`，非标但常见）。
/// **别的一律不读** —— 见模块注释。
///
/// # 参数
///
/// - `base_url` —— **不带 `/v1`**（`llm_router` 那边同一条约定）。这里自己补 `/v1/models`。
pub fn fetch_from(
    provider_id: &str,
    base_url: &str,
    api_key: &str,
    timeout: std::time::Duration,
) -> Result<Vec<ModelEntry>, String> {
    // ⚠️ 削尾部 `/v1` 和斜杠 —— 用户/配置里两种写法都有。
    //    不削的话会拼出 `/v1/v1/models`（那个 404 而报错看不出是路径问题）。
    let root = strip_v1(base_url);
    if root.trim().is_empty() {
        return Err(format!("provider {provider_id:?} 没有 base_url"));
    }
    let url = format!("{root}/v1/models");

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into();

    let mut req = agent.get(&url).header("Accept", "application/json");
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", &format!("Bearer {api_key}"));
    }

    let mut res = req.call().map_err(|e| match e {
        // ⚠️ 把状态码**原样带出来** —— 「404 = 这个网关没有 /v1/models」
        //    和「401 = key 不对」是完全不同的修法，糊成一句话用户没法查。
        ureq::Error::StatusCode(code) => format!("provider {provider_id:?} 的 {url} 回了 {code}"),
        other => format!("provider {provider_id:?} 的 {url} 请求失败：{other}"),
    })?;

    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读 {url} 的响应失败：{e}"))?;

    parse_models(provider_id, &body)
}

/// 解析标准 OpenAI `/models` 响应。
///
/// ⚠️ 抽成独立函数是为了**能单测**（不用起服务器）。
pub fn parse_models(provider_id: &str, body: &str) -> Result<Vec<ModelEntry>, String> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("provider {provider_id:?} 的响应不是 JSON：{e}"))?;

    let data = v.get("data").and_then(|d| d.as_array()).ok_or_else(|| {
        format!(
            "provider {provider_id:?} 的响应里没有 `data` 数组 —— \
                 这不是标准 OpenAI `/models` 格式"
        )
    })?;

    let mut out = Vec::with_capacity(data.len());
    for m in data {
        // ⚠️ `id` 是**唯一的必需字段**。没有它的条目直接跳过 ——
        //    宁可少一个模型，也不要一条「点下去会 400」的空 id。
        let Some(id) = m.get("id").and_then(|x| x.as_str()) else {
            continue;
        };
        if id.trim().is_empty() {
            continue;
        }

        out.push(ModelEntry {
            provider_id: provider_id.to_string(),
            model_id: id.to_string(),
            // ⚠️ `display_name` 是**非标**字段（OpenAI 官方没有）。
            //    有就用，没有就 None —— 界面退化成显示 id。
            display_name: m
                .get("display_name")
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        });
    }

    if out.is_empty() && !data.is_empty() {
        // ⚠️ 有 `data` 但一条都没解析出来 ⇒ 格式不对（比如 `id` 在别的键上）。
        //    这种情况**必须吭声**，否则现象是「这个 provider 一个模型都没有」。
        return Err(format!(
            "provider {provider_id:?} 回了 {} 条，但**没有一条有 `id`** —— \
             格式跟标准 OpenAI `/models` 不一致",
            data.len()
        ));
    }

    Ok(out)
}

/// 削掉尾部 `/v1`（可能多个斜杠 / 大写），跟 `llm_router` 里那条同一个规则。
fn strip_v1(raw: &str) -> String {
    let mut base = raw.trim().trim_end_matches('/').to_string();
    loop {
        let trimmed = base
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            .trim_end_matches("/V1")
            .to_string();
        if trimmed == base {
            break;
        }
        base = trimmed;
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析标准_openai_格式() {
        let body = r#"{
          "object": "list",
          "data": [
            {"id": "gpt-4o", "object": "model", "created": 1, "owned_by": "openai"},
            {"id": "gpt-4o-mini", "object": "model", "created": 2, "owned_by": "openai"}
          ]
        }"#;
        let ms = parse_models("openai", body).unwrap();
        assert_eq!(ms.len(), 2);
        assert_eq!(ms[0].model_id, "gpt-4o");
        assert_eq!(ms[0].provider_id, "openai");
        // 标准格式没有 display_name ⇒ 界面退化成显示 id
        assert_eq!(ms[0].display_name, None);
        assert_eq!(ms[0].label(), "gpt-4o");
    }

    #[test]
    fn 带扩展字段也照样解析_但不读它们() {
        // ⚠️ 本机 magpie 就是这样：标准字段 + 一堆厂商扩展。
        //    判据是「有扩展不炸，但不依赖」—— 换个没有扩展的网关也得能解析。
        let body = r#"{"data":[
          {"id":"deepseek-flash","context_length":1048576,
           "reasoning_levels":["low","high"],"magpie_label":"x",
           "display_name":"DeepSeek-V4.1-Flash"}
        ]}"#;
        let ms = parse_models("magpie", body).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "deepseek-flash");
        // 扩展字段被忽略；只有 display_name 被用上（界面名字更好看）
        assert_eq!(ms[0].display_name.as_deref(), Some("DeepSeek-V4.1-Flash"));
        assert_eq!(ms[0].label(), "DeepSeek-V4.1-Flash");
    }

    #[test]
    fn 没有_id_的条目跳过_不是塞个空的() {
        // ⚠️ 一条「点下去会 400」的空 id 比少一个模型危险得多。
        let body = r#"{"data":[
          {"object":"model"},
          {"id":""},
          {"id":"good-one"}
        ]}"#;
        let ms = parse_models("p", body).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "good-one");
    }

    #[test]
    fn 有_data_但一条都解析不出来_要报错而不是给空列表() {
        // 现象是「这个 provider 一个模型都没有」—— 必须吭声。
        let body = r#"{"data":[{"name":"gpt-4o"},{"name":"x"}]}"#;
        let err = parse_models("p", body).unwrap_err();
        assert!(err.contains("没有一条有 `id`"), "实际：{err}");
    }

    #[test]
    fn 不是_openai_格式要报错() {
        let err = parse_models("p", r#"{"models":["a","b"]}"#).unwrap_err();
        assert!(err.contains("没有 `data` 数组"), "实际：{err}");
        // 而「data 是空数组」是**合法的**（那个 provider 真的一个模型都没有）
        assert_eq!(parse_models("p", r#"{"data":[]}"#).unwrap().len(), 0);
    }

    #[test]
    fn 两个_provider_重名时能区分() {
        // ⚠️⚠️ 这条是整个模块的核心判据。
        let cat = ModelCatalog {
            models: vec![
                ModelEntry {
                    provider_id: "a".into(),
                    model_id: "gpt-4o".into(),
                    display_name: None,
                },
                ModelEntry {
                    provider_id: "b".into(),
                    model_id: "gpt-4o".into(),
                    display_name: None,
                },
            ],
            fetched_at: None,
        };

        // 只按 model_id 找会撞，所以 `find` 要两个参数
        assert_eq!(cat.find("a", "gpt-4o").unwrap().provider_id, "a");
        assert_eq!(cat.find("b", "gpt-4o").unwrap().provider_id, "b");
        assert_eq!(cat.find("c", "gpt-4o"), None);

        // 日志里靠 qualifier 分开
        assert_eq!(cat.models[0].qualifier(), "a/gpt-4o");
    }

    #[test]
    fn 分组顺序稳定_不随刷新跳() {
        let mut cat = ModelCatalog::default();
        for (p, m) in [("zeta", "z1"), ("alpha", "a1"), ("zeta", "z2")] {
            cat.models.push(ModelEntry {
                provider_id: p.into(),
                model_id: m.into(),
                display_name: None,
            });
        }
        let g = cat.by_provider();
        let keys: Vec<&str> = g.keys().copied().collect();
        // BTreeMap ⇒ 字典序，稳定
        assert_eq!(keys, vec!["alpha", "zeta"]);
        assert_eq!(g["zeta"].len(), 2);
    }

    #[test]
    fn 缓存_过期不删只标_stale() {
        // ⚠️ 离线时缓存是唯一数据源 —— 过期就删等于「没网 = 什么都不能选」。
        let cat = ModelCatalog {
            models: vec![ModelEntry {
                provider_id: "p".into(),
                model_id: "m".into(),
                display_name: None,
            }],
            fetched_at: Some(1000),
        };
        assert!(cat.is_fresh(1000 + 60)); // 一分钟前
        assert!(cat.is_fresh(1000 + TTL_SECS - 1)); // 差一秒到期
        assert!(!cat.is_fresh(1000 + TTL_SECS)); // 到期
        assert!(!cat.is_fresh(1000 + TTL_SECS * 30)); // 一个月前
                                                      // 但**数据还在**
        assert_eq!(cat.models.len(), 1);
    }

    #[test]
    fn 从没拉过_和_拉过但旧了_要分得开() {
        let never = ModelCatalog::default();
        assert_eq!(never.fetched_at, None);
        assert!(!never.is_fresh(now_secs()));

        let old = ModelCatalog {
            fetched_at: Some(1000),
            ..Default::default()
        };
        assert!(!old.is_fresh(now_secs()));
        // ⚠️ 两者都「不新鲜」，但 `fetched_at` 一个是 None 一个是 Some ——
        //    界面该显示「还没拉过」vs「上次是 X 时候」。
        assert_ne!(never.fetched_at, old.fetched_at);
    }

    #[test]
    fn 缓存读写_一字不差() {
        let d = tempfile::tempdir().unwrap();
        let cat = ModelCatalog {
            models: vec![
                ModelEntry {
                    provider_id: "a".into(),
                    model_id: "m1".into(),
                    display_name: Some("M One".into()),
                },
                ModelEntry {
                    provider_id: "b".into(),
                    model_id: "m2".into(),
                    display_name: None,
                },
            ],
            fetched_at: Some(12345),
        };
        save_cache(d.path(), &cat).unwrap();
        assert_eq!(load_cache(d.path()).unwrap().unwrap(), cat);
    }

    #[test]
    fn 没有缓存文件时是_none_不是空清单() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load_cache(d.path()).unwrap(), None);
    }

    #[test]
    fn 坏缓存返回_err_而不是让启动失败() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(path(d.path()), "{ 这不是 json").unwrap();
        assert!(load_cache(d.path()).is_err());
        // ⚠️ 调用方该把 Err 当成「没有」，去拉一次 —— 缓存是加速器不是事实源。
    }

    #[test]
    fn 原子写不留临时文件() {
        let d = tempfile::tempdir().unwrap();
        save_cache(d.path(), &ModelCatalog::default()).unwrap();
        let names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!names.iter().any(|n| n.contains("tmp")), "残留：{names:?}");
    }

    #[test]
    fn 削_v1_两种写法都对() {
        assert_eq!(strip_v1("http://x:1/v1"), "http://x:1");
        assert_eq!(strip_v1("http://x:1/v1/"), "http://x:1");
        assert_eq!(strip_v1("http://x:1"), "http://x:1");
        assert_eq!(strip_v1("http://x:1/V1"), "http://x:1");
        // 中间的不动（否则把路径名削了）
        assert_eq!(strip_v1("http://x:1/v1/proxy"), "http://x:1/v1/proxy");
    }
}

#[cfg(test)]
mod fetch_tests {
    //! ⭐ **`fetch_from` 真的能打通吗** —— 上面那些只验纯函数解析。
    //!
    //! 这里起一个真的 HTTP 服务器，验三件纯函数验不到的事：
    //! ① URL 拼对（`/v1/v1/models` 会 404，而报错看不出是路径问题）
    //! ② `Authorization` 头真的发出去了
    //! ③ 状态码被原样带出来（401 和 404 的修法完全不同）

    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct Seen {
        request_line: String,
        headers: String,
    }

    /// 起一个只回一次响应的假服务器，返回 (端口, 收到的东西)。
    fn fake_models_server(
        status: &'static str,
        body: &'static str,
    ) -> (u16, Arc<Mutex<Vec<Seen>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);

        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut lines = text.lines();
                let request_line = lines.next().unwrap_or("").to_string();
                let headers: String = lines
                    .take_while(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                seen2.lock().unwrap().push(Seen {
                    request_line,
                    headers,
                });

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        (port, seen)
    }

    #[test]
    fn url_拼对_而且带上了_bearer() {
        let (port, seen) = fake_models_server(
            "200 OK",
            r#"{"object":"list","data":[{"id":"m1","object":"model"}]}"#,
        );

        // ⚠️ 故意带 `/v1` —— 模拟用户/配置里常见的写法
        let ms = fetch_from(
            "p",
            &format!("http://127.0.0.1:{port}/v1"),
            "sk-test",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");

        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "m1");

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        // ⭐ 只有一个 /v1
        assert_eq!(
            seen[0].request_line, "GET /v1/models HTTP/1.1",
            "路径不对（多 /v1 或少 /v1 都会 404）"
        );
        // ⭐ key 真的发出去了
        assert!(
            seen[0]
                .headers
                .to_ascii_lowercase()
                .contains("authorization: bearer sk-test"),
            "没带 Authorization：\n{}",
            seen[0].headers
        );
    }

    #[test]
    fn 不带_v1_的_base_url_也能拼对() {
        let (port, seen) = fake_models_server("200 OK", r#"{"object":"list","data":[]}"#);
        fetch_from(
            "p",
            &format!("http://127.0.0.1:{port}"),
            "",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");
        assert_eq!(
            seen.lock().unwrap()[0].request_line,
            "GET /v1/models HTTP/1.1"
        );
    }

    #[test]
    fn 状态码_401_和_404_要能分开_不然没法查() {
        // ⚠️ 这两种的修法完全不同：401 = key 不对，404 = 这个网关没有 /v1/models。
        //    糊成一句话用户只能瞎试。
        let (p401, _) = fake_models_server("401 Unauthorized", "{}");
        let e = fetch_from(
            "p",
            &format!("http://127.0.0.1:{p401}"),
            "bad",
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(e.contains("401"), "要带状态码：{e}");

        let (p404, _) = fake_models_server("404 Not Found", "{}");
        let e = fetch_from(
            "p",
            &format!("http://127.0.0.1:{p404}"),
            "k",
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(e.contains("404"), "要带状态码：{e}");
    }

    #[test]
    fn 没配_base_url_时明确报错() {
        let e = fetch_from("p", "", "k", std::time::Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("没有 base_url"), "实际：{e}");
    }
}

// ── 合并多个 provider ────────────────────────────────────────────────

/// 一个可拉取的 provider（**凭据已经解析好**）。
///
/// ⚠️ 为什么这里不直接接 `providers::ProviderEntry`：
/// 那个的 key 是个**引用**（`api_key_secret`），解析要碰 `secrets/` 和 dgc 登录态。
/// 把解析塞进来会让这个模块知道两件它不该知道的事。
///
/// ⇒ 调用方负责「provider → 凭据」，这里只负责「拉 + 合并」。
#[derive(Debug, Clone)]
pub struct ProviderSource {
    pub id: String,
    pub base_url: String,
    pub api_key: String,
}

/// 拉取结果 —— **部分失败不算整体失败**。
#[derive(Debug, Default)]
pub struct FetchOutcome {
    pub models: Vec<ModelEntry>,
    /// `(provider_id, 为什么失败)`。
    ///
    /// ⚠️ **必须返回给调用方**，不能只打日志：
    /// 「五个 provider 里有一个挂了」和「全都挂了」是完全不同的状态，
    /// 而界面上它们看起来都像「模型列表少了一些」。
    pub failures: Vec<(String, String)>,
}

impl FetchOutcome {
    /// 全挂了吗（一条都没拉到且至少试过一个）。
    pub fn all_failed(&self) -> bool {
        self.models.is_empty() && !self.failures.is_empty()
    }
}

/// 从多个 provider 各拉一次并合并。
///
/// # ⚠️ 顺序：`sources` 的顺序 = 输出顺序
///
/// 不排序、不去重。跨 provider **重名是合法的**（见模块注释），
/// 排序是展示层的事。
///
/// # ⚠️ 部分失败：记录，不中断
///
/// 一个网关挂了不该让「有网的那些」也用不了 —— 那正是多 provider 的意义。
/// 但失败**必须能上报**（见 [`FetchOutcome::failures`]）。
pub fn fetch_all(sources: &[ProviderSource], timeout: std::time::Duration) -> FetchOutcome {
    let mut out = FetchOutcome::default();
    for s in sources {
        match fetch_from(&s.id, &s.base_url, &s.api_key, timeout) {
            Ok(mut ms) => out.models.append(&mut ms),
            Err(e) => out.failures.push((s.id.clone(), e)),
        }
    }
    out
}

#[cfg(test)]
mod merge_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// 起一个只回一次响应的假服务器。
    fn serve(status: &'static str, body: &'static str) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        port
    }

    #[test]
    fn 两个_provider_都成功_合并成一份清单() {
        let a = serve("200 OK", r#"{"data":[{"id":"a1"},{"id":"a2"}]}"#);
        let b = serve("200 OK", r#"{"data":[{"id":"b1"}]}"#);

        let out = fetch_all(
            &[
                ProviderSource {
                    id: "alpha".into(),
                    base_url: format!("http://127.0.0.1:{a}"),
                    api_key: "k1".into(),
                },
                ProviderSource {
                    id: "beta".into(),
                    base_url: format!("http://127.0.0.1:{b}"),
                    api_key: "k2".into(),
                },
            ],
            std::time::Duration::from_secs(5),
        );

        assert!(out.failures.is_empty(), "不该有失败：{:?}", out.failures);
        assert_eq!(out.models.len(), 3);
        // ⚠️ 顺序 = sources 的顺序（alpha 的两条在前）
        assert_eq!(out.models[0].provider_id, "alpha");
        assert_eq!(out.models[1].provider_id, "alpha");
        assert_eq!(out.models[2].provider_id, "beta");
    }

    #[test]
    fn 一个挂了_另一个照常_而且失败被记下来() {
        // ⚠️⚠️ 这条是多 provider 的核心价值：一个网关挂了不该带着全挂。
        //
        // ⚠️⚠️ **`dead` 必须排在 `alive` 前面。**
        //
        //    第一版写反了（活的在前），于是「挂了就 return」那种破坏**测不出来** ——
        //    因为中断发生时，活的那个结果已经在 `out.models` 里了。
        //    这是**假验证**：测试绿了，但它守的那件事根本没被验到。
        //
        //    ⇒ 顺序是这条测试的一部分，不是随便排的。
        let ok = serve("200 OK", r#"{"data":[{"id":"good"}]}"#);

        let out = fetch_all(
            &[
                ProviderSource {
                    id: "dead".into(),
                    // 没人听的端口
                    base_url: "http://127.0.0.1:1".into(),
                    api_key: "k".into(),
                },
                ProviderSource {
                    id: "alive".into(),
                    base_url: format!("http://127.0.0.1:{ok}"),
                    api_key: "k".into(),
                },
            ],
            std::time::Duration::from_secs(3),
        );

        assert_eq!(
            out.models.len(),
            1,
            "活着那个的模型必须还在（前面那个挂了不该中断）"
        );
        assert_eq!(out.models[0].model_id, "good");
        // ⚠️ 失败必须能上报 —— 不然「五个里挂了一个」和「全都好好的但模型少」
        //    在界面上长得一样。
        assert_eq!(out.failures.len(), 1);
        assert_eq!(out.failures[0].0, "dead");
        assert!(!out.all_failed());
    }

    #[test]
    fn 全挂时_all_failed_为真() {
        let out = fetch_all(
            &[ProviderSource {
                id: "dead".into(),
                base_url: "http://127.0.0.1:1".into(),
                api_key: "k".into(),
            }],
            std::time::Duration::from_secs(3),
        );
        assert!(out.models.is_empty());
        assert!(out.all_failed());
    }

    #[test]
    fn 一个_provider_都没有时_不是_all_failed() {
        // ⚠️ 「一个都没配」和「配了但全挂」不一样 —— 前者没试过，后者试过失败了。
        let out = fetch_all(&[], std::time::Duration::from_secs(1));
        assert!(out.models.is_empty());
        assert!(!out.all_failed(), "没试过不该叫 all_failed");
    }

    #[test]
    fn 重名模型两个都留着_靠_provider_区分() {
        // ⚠️ 跨 provider 重名是**合法**的，合并时**不能**去重。
        let a = serve("200 OK", r#"{"data":[{"id":"gpt-4o"}]}"#);
        let b = serve("200 OK", r#"{"data":[{"id":"gpt-4o"}]}"#);
        let out = fetch_all(
            &[
                ProviderSource {
                    id: "a".into(),
                    base_url: format!("http://127.0.0.1:{a}"),
                    api_key: String::new(),
                },
                ProviderSource {
                    id: "b".into(),
                    base_url: format!("http://127.0.0.1:{b}"),
                    api_key: String::new(),
                },
            ],
            std::time::Duration::from_secs(5),
        );
        assert_eq!(out.models.len(), 2, "重名的两条都要留着");
        let labels: Vec<String> = out.models.iter().map(|m| m.qualifier()).collect();
        assert_eq!(labels, vec!["a/gpt-4o", "b/gpt-4o"]);
    }
}
