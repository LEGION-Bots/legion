//! ⭐ **hub 缓存**（`~/.legion/mcp/hub-cache/<source-id>.json`）—— issue #355 / P2。
//!
//! # 缓存放什么、不存什么
//!
//! | | |
//! |---|---|
//! | ✅ 存 | 归一化之后的 `HubEntry[]`（公开元信息：名字 / 描述 / 装法 / env 的**名字**） |
//! | ❌ 不存 | 凭据（`${secret:}` 的真值、token、header 值） |
//!
//! ⚠️ 后者不是"注意别写"，而是**上游就不给**：`HubEntry` 里的 `EnvSpec`
//! 只有 `name` / `description` / `required` / `secret`（布尔），**没有值字段**。
//! 缓存原样存它 ⇒ 结构上装不下凭据。
//!
//! # ⚠️ 文件不存在 ⇒ `Ok(None)`，不是空数组
//!
//! 空数组是**一条事实**：「我拉过了，这个源现在什么都没有」。
//! `None` 是另一条：「我没拉过」。
//!
//! 两者混成 `Ok(vec![])` 的后果很具体：界面会显示「这个源里 0 个可装的」，
//! 而真相是「你还没拉过」—— 用户以为是源坏了，去删源。
//! 这跟 `secrets` 的 `NotFound` / `Empty` 分开、`preferences` 的
//! 「没配过 / 配成空的」分开，是同一条判据：
//! **「不知道」和「知道是空的」必须能区分。**
//!
//! # ⚠️ 一个源一个文件
//!
//! 判据：**一个源挂了不该让另一个源的缓存失效**。见 [`crate::paths::Roots::hub_cache`]。
//!
//! # ⚠️ 缓存是「可重建的」，不是真值
//!
//! Hub 的数据**永远不能直接喂给 agent**（`lib/mcp/hub/types.ts` 的三层真值）。
//! 缓存只是「上次看到的」，可能过期 —— 所以 [`HubCache::fetched_at`] 是必填的，
//! 界面要能说清「这是什么时候的」。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 一个源的缓存。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCache {
    /// 归一化后的 `HubEntry[]`，**原样存**。
    ///
    /// ⚠️ 用 `serde_json::Value` 而不是定义一份 Rust 的 `HubEntry`：
    /// 归一化逻辑**只有一处**（前端 `lib/mcp/hub/normalize.ts`，带 45 条测试）。
    /// 在 Rust 再定义一份 = 两份形状定义，必然漂移
    /// （Rust 那份先落后，然后界面按前端那份画、缓存按 Rust 那份存 ⇒ 对不上）。
    ///
    /// 判据：**缓存的职责是"把字节存住"，不是"理解它的形状"。**
    pub entries: Vec<serde_json::Value>,
    /// 这份缓存是什么时候拉的（unix 秒）。
    ///
    /// ⚠️ 必填，不是 `Option` —— 一份说不出时间的缓存等于不可信：
    /// 界面没法告诉用户「这是昨天 18:20 的，不是最新的」。
    pub fetched_at: i64,
}

impl HubCache {
    /// 新建（顺手把「什么时候」记上）。
    pub fn new(entries: Vec<serde_json::Value>, fetched_at: i64) -> Self {
        Self {
            entries,
            fetched_at,
        }
    }

    /// 条目数（界面上的「12 个」）。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 空的 —— ⚠️ 注意这跟「没有缓存」是**两件事**。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 现在的 unix 秒。
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 校验源 id —— 它会变成文件名（路径穿越防线）。
///
/// ⚠️ 复用 `mcp::loader::validate_id`：跟 `registries.rs` 的 id 同一套规则
/// （本来就该一样 —— 缓存文件名的就是那个 id）。
fn validate_source_id(source_id: &str) -> Result<(), String> {
    crate::mcp::loader::validate_id(source_id).map_err(|e| format!("源 id 不合法：{e}"))
}

/// 一个源一个文件：`<dir>/<source_id>.json`。
pub fn cache_path(dir: &Path, source_id: &str) -> Result<PathBuf, String> {
    validate_source_id(source_id)?;
    Ok(dir.join(format!("{source_id}.json")))
}

/// 读一个源的缓存。
///
/// # 返回
///
/// - `Ok(None)` —— 文件不存在 / 空文件 ⇒ **没拉过**（不是"拉到空的"）。
/// - `Ok(Some(c))` —— 读到了；`c.entries` 可能是空数组（拉到了，但源里没东西）。
/// - `Err(e)` —— 真出错（权限 / JSON 坏了）。
///
/// ⚠️ **坏 JSON 不静默降级成 `None`**：那会把「缓存坏了」说成「你没拉过」，
/// 于是界面安静地重新拉一遍 —— 而真正的磁盘问题（写坏了 / 被别的程序改了）
/// 就此没人知道。跟 `prefs::load_json` 同一个决定权归属。
pub fn read_cache(dir: &Path, source_id: &str) -> Result<Option<HubCache>, String> {
    let p = cache_path(dir, source_id)?;
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读缓存 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let cache: HubCache = serde_json::from_str(&text)
        .map_err(|e| format!("缓存 {} 不是合法 JSON：{e}", p.display()))?;
    Ok(Some(cache))
}

/// 写一个源的缓存（**原子写**）。
///
/// ⚠️ 原子写的理由同 `prefs::save_json`：拉到一半被杀 ⇒ 截断的 JSON
/// ⇒ 下次启动读它报错，而且**用户看到的是"缓存坏了"而不是"上次没拉完"**。
pub fn write_cache(dir: &Path, source_id: &str, cache: &HubCache) -> Result<PathBuf, String> {
    let p = cache_path(dir, source_id)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("建目录 {} 失败：{e}", dir.display()))?;

    let text = serde_json::to_string_pretty(cache).map_err(|e| format!("序列化失败：{e}"))?;

    let tmp = {
        let mut s = p.clone().into_os_string();
        s.push(".tmp");
        PathBuf::from(s)
    };
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("替换 {} 失败：{e}", p.display())
    })?;
    Ok(p)
}

/// 删一个源的缓存（源被删掉时顺手清，别留孤儿文件）。
///
/// ⚠️ 文件不存在**不算失败**（结果一样：没有它）。
pub fn remove_cache(dir: &Path, source_id: &str) -> Result<(), String> {
    let p = cache_path(dir, source_id)?;
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删缓存 {} 失败：{e}", p.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(tag: &str) -> tempfile::TempDir {
        tempfile::TempDir::with_prefix(format!("legion-hubcache-{tag}-")).expect("建测试目录")
    }

    fn sample() -> HubCache {
        HubCache::new(
            vec![
                json!({
                    "name": "ai.2kw/mcp-server",
                    "version": "1.0.0",
                    "install": { "kind": "package", "registryType": "npm", "identifier": "@2kw/mcp" },
                    "env": [{ "name": "API_KEY", "required": true, "secret": true, "kind": "env" }],
                    "source": "official",
                }),
                json!({ "name": "x/y", "env": [], "source": "official" }),
            ],
            1_700_000_000,
        )
    }

    #[test]
    fn 没有缓存时返回_none_而不是空列表() {
        let d = tmp("missing");
        assert_eq!(read_cache(d.path(), "official"), Ok(None));
    }

    #[test]
    fn 空文件当成没拉过() {
        let d = tmp("empty");
        write_cache(d.path(), "official", &sample()).unwrap();
        std::fs::write(cache_path(d.path(), "official").unwrap(), "").unwrap();
        assert_eq!(read_cache(d.path(), "official"), Ok(None));
    }

    #[test]
    fn 拉到了但是空的_跟没拉过不是一回事() {
        let d = tmp("empty-entries");
        let empty = HubCache::new(vec![], 1_700_000_001);
        write_cache(d.path(), "corp", &empty).unwrap();
        let got = read_cache(d.path(), "corp").unwrap();
        assert_eq!(
            got,
            Some(empty),
            "空数组必须读回 Some —— 它表示『拉过了，源里没东西』"
        );
        assert!(got.unwrap().entries.is_empty());
    }

    #[test]
    fn 往返_原样保留条目内容() {
        let d = tmp("roundtrip");
        let c = sample();
        write_cache(d.path(), "official", &c).unwrap();
        let back = read_cache(d.path(), "official").unwrap().unwrap();
        assert_eq!(back, c);
        assert_eq!(back.len(), 2);
        assert_eq!(back.fetched_at, 1_700_000_000);
    }

    #[test]
    fn 一个源一个文件_互不覆盖() {
        let d = tmp("per-source");
        let a = HubCache::new(vec![json!({"name": "a"})], 1);
        let b = HubCache::new(vec![json!({"name": "b"})], 2);
        write_cache(d.path(), "official", &a).unwrap();
        write_cache(d.path(), "corp", &b).unwrap();
        assert_eq!(read_cache(d.path(), "official").unwrap(), Some(a));
        assert_eq!(read_cache(d.path(), "corp").unwrap(), Some(b));
    }

    #[test]
    fn 坏_json_如实报错_不静默当成没拉过() {
        let d = tmp("bad");
        std::fs::create_dir_all(d.path()).unwrap();
        std::fs::write(cache_path(d.path(), "official").unwrap(), "{ not json").unwrap();
        let e = read_cache(d.path(), "official").unwrap_err();
        assert!(e.contains("不是合法 JSON"), "实际：{e}");
    }

    #[test]
    fn 路径穿越的源_id_读写都拦() {
        let d = tmp("traversal");
        let evil = "../profiles/adai/memory";
        assert!(cache_path(d.path(), evil).unwrap_err().contains("不合法"));
        assert!(read_cache(d.path(), evil).is_err());
        assert!(write_cache(d.path(), evil, &sample()).is_err());
        assert!(remove_cache(d.path(), evil).is_err());
    }

    #[test]
    fn 删缓存_不存在也算成功() {
        let d = tmp("remove");
        assert_eq!(remove_cache(d.path(), "nope"), Ok(()));
    }

    #[test]
    fn 原子写不留_tmp_残骸() {
        let d = tmp("atomic");
        write_cache(d.path(), "official", &sample()).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "留了 tmp：{leftovers:?}");
    }

    #[test]
    fn 缓存文件里绝不出现凭据字段名() {
        // ⚠️ 这条守的是「将来有人往 HubEntry 里加了值字段」那一刻。
        //    现在结构上就装不下（EnvSpec 只有 name/description/required/secret），
        //    但那是**前端类型的约束**；Rust 这边收的是 `serde_json::Value`，
        //    什么都塞得进来 ⇒ 用这条测试盯着"塞进来的东西里没有真值"。
        let d = tmp("no-secrets");
        write_cache(d.path(), "official", &sample()).unwrap();
        let raw = std::fs::read_to_string(cache_path(d.path(), "official").unwrap()).unwrap();
        for forbidden in ["\"token\"", "\"value\"", "\"apiKey\"", "\"password\""] {
            assert!(
                !raw.to_lowercase().contains(&forbidden.to_lowercase()),
                "缓存里出现了 {forbidden}：\n{raw}"
            );
        }
    }
}
