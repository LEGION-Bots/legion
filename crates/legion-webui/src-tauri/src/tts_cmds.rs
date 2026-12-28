//! ⭐ 文字转语音的 IPC 转发（issue #1509）—— 聊天消息块朗读。
//!
//! ## 壳该做的四件事（跟 `asr_cmds.rs` 同一个分工）
//!
//! 1. **花钱之前先挡**：空文本 / 超长（`billing_chars > TTS_MAX_BILLING_CHARS`）不发请求
//!    （超长那条 tool 自己也会挡，这里只是少一次往返；判据仍在 tool 里）。
//! 2. **缓存**：同一段文本 + 同一音色 ⇒ 同一个文件，**第二次不花钱**（煊 2026-12-14 定：
//!    「缓存。帮用户省钱。但是不要缓存了就不管，屎越拉越来越多占用用户空间」）。
//!    ⇒ 缓存目录**有上限**（条数 + 字节），超了按最久未用淘汰（见 `prune_cache`）。
//! 3. **调一次 tool**（`legion_ides::tts_tool::synthesize_text`）—— 能力是 agent 也在用的
//!    同一份；本文件不重新实现 TTS。
//! 4. **每次调用 new 一个 MediaRuntime** —— 跟 agent 那条路一样（单轮计数 2026-12-28
//!    已按煊拍板取消，runtime 只剩身份 + 数据根；保持「每次调用一份」的形状）。
//!
//! ## 音色（`voice_id`）怎么来
//!
//! profile 的 `voice` 字段（#1510）只存「男 / 女」，**映射成 dgc 的 voice_id 是消费层的活**
//! （`legion-core::domain::AgentProfile.voice` 的注释就是这么写的）。
//! 消费层就在这：`voice_id_for` 读 profile → `Female ⇒ stella` / `Male ⇒ tide`；
//! **缺格（没设过）⇒ stella**（对齐 dgc 不传 voice_id 时的默认），不回填成 `Female`。
//!
//! ## 缓存房间
//!
//! ```text
//! <data_root>/tts-cache/<sha256(voice_id \n text)>.wav
//! ```
//!
//! - 键里带 `voice_id`：同一段话换音色要重新合成（钱是按音色花的）。
//! - `data_root` = `Roots::detect().data()`（`~/.legion`）—— 跟其他用户资产同一棵树。
//! - 命中就 `set_modified(now)`（LRU）；淘汰按 mtime 从旧到新删。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use legion_core::domain::Voice;
use legion_core::{FsProfileStore, ProfileStore, Roots};
use legion_ides::dgc_account::DgcAccount;
use legion_ides::media_common::MediaRuntime;
use legion_ides::tts_tool::synthesize_text;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// 缓存子目录名（在 data_root 下）
const CACHE_DIR: &str = "tts-cache";
/// 缓存最多留几个文件（超了淘汰最久未用的）
const CACHE_MAX_FILES: usize = 50;
/// 缓存最多占多少字节（超了淘汰最久未用的）
const CACHE_MAX_BYTES: u64 = 100 * 1024 * 1024;

/// dgc TTS 不传 `voice_id` 时的默认音色（= `Female`）
const DEFAULT_VOICE_ID: &str = "stella";

#[derive(Debug, Serialize, PartialEq)]
pub struct SpeakResult {
    /// 落盘的 wav **绝对路径** —— 前端 `assetUrl()` 后丢进 `Audio`
    pub path: String,
    /// `true` = 命中缓存，**这一次没有打 dgc**（没花钱）
    pub cached: bool,
}

/// 缓存键：`sha256(voice_id + "\n" + text)` 的十六进制。
///
/// ⚠️ 不包含 `filter_markdown` / `format` —— 这条路**只走一种**组合
/// （散文 + wav，filter_markdown=false），不需要为不存在的维度分桶。
pub fn cache_key(text: &str, voice_id: &str) -> String {
    let mut h = Sha256::new();
    h.update(voice_id.as_bytes());
    h.update(b"\n");
    h.update(text.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 把 tool 的 JSON 信封翻成落盘路径或错误串。
///
/// - 失败信封有 `error` / `message` ⇒ `Err(message（hint）)`；
/// - 成功信封 ⇒ `saved.file`（拿不到就是契约漂了，按错误报，不猜）。
fn parse_tool_reply(reply: &str) -> Result<String, String> {
    let v: Value =
        serde_json::from_str(reply).map_err(|e| format!("TTS 返回不是合法 JSON：{e}"))?;
    if let Some(msg) = v.get("error").and_then(Value::as_str) {
        let hint = v.get("hint").and_then(Value::as_str).unwrap_or("");
        let message = v.get("message").and_then(Value::as_str).unwrap_or(msg);
        return Err(if hint.is_empty() {
            message.to_string()
        } else {
            format!("{message}（{hint}）")
        });
    }
    let file = v
        .pointer("/saved/file")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if file.is_empty() {
        return Err("TTS 返回里没有 saved.file（契约漂了）".into());
    }
    Ok(file.to_string())
}

/// LRU 的「用过」：把 mtime 刷成现在。
///
/// ⚠️ 不刷的话淘汰就是 FIFO（按生成时间），一条常听的老消息会被新消息挤掉。
fn touch(path: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// 淘汰缓存：按 mtime 从旧到新删，直到**条数**和**字节**都在上限内。
///
/// 返回删了几个（测试要断言它真的动手了）。
fn prune_cache(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        files.push((
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            meta.len(),
            path,
        ));
    }
    files.sort_by_key(|(t, _, _)| *t); // 最旧在前

    let mut count = files.len();
    let mut total: u64 = files.iter().map(|(_, n, _)| *n).sum();
    let mut removed = 0;
    for (_, len, path) in files {
        if count <= CACHE_MAX_FILES && total <= CACHE_MAX_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            count -= 1;
            total = total.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

/// 核心逻辑（可注入 account —— 供单测用 fake transport，不花钱）。
async fn speak_with_account(
    text: &str,
    voice_id: &str,
    data_root: &Path,
    account: DgcAccount,
) -> Result<SpeakResult, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("要朗读的文本是空的".into());
    }

    let cache_dir = data_root.join(CACHE_DIR);
    let cached = cache_dir.join(format!("{}.wav", cache_key(text, voice_id)));
    if cached.is_file() {
        // LRU：「用过」＝ mtime 刷到现在（淘汰时它就能多活一会儿）
        touch(&cached);
        return Ok(SpeakResult {
            path: cached.display().to_string(),
            cached: true,
        });
    }

    // 数据根用**持久的 data_root**（不是 tempdir）：tool 会把音频写进 `tts/<ts>-<n>/`，
    // 下面再把它挪进缓存目录。
    let runtime = Arc::new(MediaRuntime::new(data_root, None));
    let reply = synthesize_text(runtime, Arc::new(account), text, Some(voice_id))
        .await
        .map_err(|e| format!("文字转语音调用失败：{e}"))?;
    let produced = PathBuf::from(parse_tool_reply(&reply)?);

    std::fs::create_dir_all(&cache_dir).map_err(|e| format!("建缓存目录失败：{e}"))?;
    std::fs::rename(&produced, &cached)
        .map_err(|e| format!("音频拿到了（{}），但挪进缓存失败：{e}", produced.display()))?;
    // 挪走之后 tool 建的那个 `tts/<ts>-<n>/` 目录就空了 —— 顺手收掉（收不掉不算失败）
    if let Some(parent) = produced.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    prune_cache(&cache_dir);

    Ok(SpeakResult {
        path: cached.display().to_string(),
        cached: false,
    })
}

/// profile 的 `voice`（男 / 女）→ dgc 的 `voice_id`。
///
/// `None`（没设过）⇒ `stella` —— 对齐 dgc 不传 voice_id 时的默认。
/// ⚠️ 不回填成 `Female` 再映射：那会把「没配」写成「配了女声」（同 `AgentProfile.voice` 的判据）。
fn map_voice(voice: Option<Voice>) -> &'static str {
    match voice {
        Some(Voice::Male) => "tide",
        _ => DEFAULT_VOICE_ID,
    }
}

/// 读 profile → `voice_id`。读不到（没这个 agent / 读盘失败）⇒ 默认女声（不因为读盘挂了就不念）。
fn voice_id_for(roots: &Roots, agent_id: Option<&str>) -> String {
    voice_id_for_profiles(&roots.profiles(), agent_id)
}

/// `voice_id_for` 的用户目录版（单测注入临时 profiles 根用）
fn voice_id_for_profiles(profiles_root: &Path, agent_id: Option<&str>) -> String {
    let Some(id) = agent_id else {
        return DEFAULT_VOICE_ID.to_string();
    };
    let store = FsProfileStore::new(profiles_root);
    match store.get(id) {
        Ok(Some(p)) => map_voice(p.voice).to_string(),
        _ => DEFAULT_VOICE_ID.to_string(),
    }
}

/// Tauri command：聊天消息块朗读（`ChatView` 在「done 的那一刻」调）。
///
/// 错误语义：Tauri 把 `Err(String)` 转成 Promise reject —— 前端只弹「朗读失败」，
/// 原始串进 console（煊 2026-12-14：不要拿 dgc 的异常原文糊用户脸上）。
#[tauri::command]
pub async fn speak_text(text: String, agent_id: Option<String>) -> Result<SpeakResult, String> {
    let roots = Roots::detect();
    let voice_id = voice_id_for(&roots, agent_id.as_deref());
    let account =
        DgcAccount::from_env().map_err(|e| format!("拿不到 dgc 账户（是不是没登录？）：{e}"))?;
    speak_with_account(&text, &voice_id, roots.data(), account).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_ides::dgc_account::{
        DgcAccount, DgcRequest, DgcResponse, DgcResult, DgcTransport, SESSION_FILE,
    };
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 最小 fake transport（同 `asr_cmds.rs` 的写法 —— 不借 legion-ides 的 testkit）
    struct Fake {
        wav: Vec<u8>,
        status: u16,
        biz_calls: AtomicUsize,
        last_body: std::sync::Mutex<Option<String>>,
    }
    impl DgcTransport for Fake {
        fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse> {
            if req.path.ends_with("/v1/auth/refresh") {
                return Ok(DgcResponse {
                    status: 200,
                    body: json!({
                        "access_token":"a1","refresh_token":"r1",
                        "token_type":"Bearer","expires_in":7200
                    })
                    .to_string(),
                    ..Default::default()
                });
            }
            self.biz_calls.fetch_add(1, Ordering::SeqCst);
            if let Some(b) = req.body.as_deref() {
                *self.last_body.lock().unwrap() = Some(b.to_string());
            }
            if self.status == 200 {
                Ok(DgcResponse {
                    status: 200,
                    body_bytes: Some(self.wav.clone()),
                    headers: vec![
                        ("content-type".into(), "audio/wav".into()),
                        ("x-dgc-credits".into(), "3".into()),
                    ],
                    ..Default::default()
                })
            } else {
                Ok(DgcResponse {
                    status: self.status,
                    body: json!({"detail": "积分不足"}).to_string(),
                    ..Default::default()
                })
            }
        }
    }

    /// 构造一个带合法 44 字节头的**假 WAV**（不用真音频：tool 只把它落盘）
    fn fake_wav(secs: f32) -> Vec<u8> {
        let sr: u32 = 24000;
        let data_len = ((sr as f32) * 2.0 * secs) as u32;
        let mut wav = vec![0u8; 44 + data_len as usize];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[4..8].copy_from_slice(&(36 + data_len).to_le_bytes());
        wav[8..12].copy_from_slice(b"WAVE");
        wav[12..16].copy_from_slice(b"fmt ");
        wav[16..20].copy_from_slice(&16u32.to_le_bytes());
        wav[20..22].copy_from_slice(&1u16.to_le_bytes());
        wav[22..24].copy_from_slice(&1u16.to_le_bytes());
        wav[24..28].copy_from_slice(&sr.to_le_bytes());
        wav[28..32].copy_from_slice(&(sr * 2).to_le_bytes());
        wav[32..34].copy_from_slice(&2u16.to_le_bytes());
        wav[34..36].copy_from_slice(&16u16.to_le_bytes());
        wav[36..40].copy_from_slice(b"data");
        wav[40..44].copy_from_slice(&data_len.to_le_bytes());
        wav
    }

    fn fake_account(wav: Vec<u8>, status: u16) -> (DgcAccount, Arc<Fake>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join(SESSION_FILE);
        std::fs::write(
            &session,
            "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
        )
        .unwrap();
        let fake = Arc::new(Fake {
            wav,
            status,
            biz_calls: AtomicUsize::new(0),
            last_body: std::sync::Mutex::new(None),
        });
        let account = DgcAccount::with_transport(
            "http://dgc.test",
            fake.clone() as Arc<dyn DgcTransport>,
            &session,
        );
        (account, fake, dir)
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("建测试 runtime")
            .block_on(f)
    }

    #[test]
    fn cache_key_同文本同音色同键_换一样就换键() {
        let a = cache_key("你好", "stella");
        assert_eq!(a, cache_key("你好", "stella"));
        assert_ne!(a, cache_key("你好", "tide"), "换音色必须重新合成");
        assert_ne!(a, cache_key("你好！", "stella"));
        assert_eq!(a.len(), 64, "sha256 的 hex");
    }

    #[test]
    fn map_voice_缺格回落女声_不回填成_female() {
        assert_eq!(map_voice(None), "stella");
        assert_eq!(map_voice(Some(Voice::Female)), "stella");
        assert_eq!(map_voice(Some(Voice::Male)), "tide");
    }

    #[test]
    fn voice_id_读真_profile_男声给tide_缺格给女声() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        std::fs::create_dir_all(root.join("ada")).unwrap();
        std::fs::write(
            root.join("ada").join("legion.toml"),
            "nickname = \"Ada\"\nvoice = \"male\"\n",
        )
        .unwrap();
        assert_eq!(
            voice_id_for_profiles(root, Some("ada")),
            "tide",
            "男声 ⇒ tide"
        );

        std::fs::create_dir_all(root.join("bob")).unwrap();
        std::fs::write(root.join("bob").join("legion.toml"), "nickname = \"Bob\"\n").unwrap();
        assert_eq!(
            voice_id_for_profiles(root, Some("bob")),
            "stella",
            "缺格（没设过）⇒ 回落女声"
        );

        assert_eq!(
            voice_id_for_profiles(root, Some("nobody")),
            "stella",
            "没这个 agent ⇒ 女声（不报错、不静音）"
        );
        assert_eq!(voice_id_for_profiles(root, None), "stella");
    }

    #[test]
    fn prune_cache_按条数淘汰最旧的() {
        let dir = tempfile::tempdir().unwrap();
        // 造 CACHE_MAX_FILES + 2 个文件，mtime 递增（靠 set_modified）
        let base = SystemTime::now() - std::time::Duration::from_secs(10_000);
        for i in 0..(CACHE_MAX_FILES + 2) {
            let p = dir.path().join(format!("f{i:03}.wav"));
            std::fs::write(&p, vec![0u8; 16]).unwrap();
            let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
            f.set_modified(base + std::time::Duration::from_secs(i as u64))
                .unwrap();
        }
        let removed = prune_cache(dir.path());
        assert_eq!(removed, 2, "超了 2 个 ⇒ 删最旧的 2 个");
        assert!(!dir.path().join("f000.wav").exists(), "最旧的该被删");
        assert!(!dir.path().join("f001.wav").exists());
        assert!(dir.path().join("f002.wav").exists(), "新的留着");
        assert!(dir
            .path()
            .join(format!("f{:03}.wav", CACHE_MAX_FILES + 1))
            .exists());
    }

    #[test]
    fn prune_cache_不超上限一个不动() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.wav"), vec![0u8; 8]).unwrap();
        assert_eq!(prune_cache(dir.path()), 0);
        assert!(dir.path().join("a.wav").exists());
    }

    #[test]
    fn parse_tool_reply_成功取saved_file() {
        let reply = json!({"saved":{"file":"C:/x/speech.wav","bytes":10}}).to_string();
        assert_eq!(parse_tool_reply(&reply).unwrap(), "C:/x/speech.wav");
    }

    #[test]
    fn parse_tool_reply_失败信封转message() {
        let reply =
            json!({"error":"insufficient_balance","message":"积分不足","hint":"充值"}).to_string();
        let e = parse_tool_reply(&reply).unwrap_err();
        assert!(e.contains("积分不足"));
        assert!(e.contains("充值"));
    }

    #[test]
    fn parse_tool_reply_缺saved_file报错_不猜() {
        assert!(parse_tool_reply(&json!({"voice_id":"stella"}).to_string()).is_err());
    }

    /// ★ 整条 Rust 链：fake transport → tool.call → 落盘 → 挪进缓存 → 第二次**命中缓存不打 dgc**
    #[test]
    fn speak_with_account_第一次合成_第二次命中缓存不花钱() {
        let wav = fake_wav(0.5);
        let (account, fake, _acct_dir) = fake_account(wav.clone(), 200);
        let data_root = tempfile::tempdir().unwrap();

        let first = block_on(speak_with_account(
            "你好世界",
            "stella",
            data_root.path(),
            account,
        ))
        .expect("第一次应成功");
        assert!(!first.cached, "第一次是合成，不是缓存");
        assert!(first.path.ends_with(".wav"));
        assert_eq!(
            std::fs::read(&first.path).unwrap(),
            wav,
            "落盘的就是回包字节"
        );
        assert_eq!(fake.biz_calls.load(Ordering::SeqCst), 1, "应真发一次 TTS");

        // 请求体：filter_markdown=false（文本已剥过）+ voice_id
        let body: Value =
            serde_json::from_str(fake.last_body.lock().unwrap().as_deref().unwrap()).unwrap();
        assert_eq!(body["voice_id"], "stella");
        assert_eq!(body["filter_markdown"], false);
        assert_eq!(body["format"], "wav");

        // tool 的 artifact 目录挪空后应被收走（不在缓存外留一份）
        let leftovers: Vec<_> = std::fs::read_dir(data_root.path().join("tts"))
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "不该在 tts/ 留空目录：{leftovers:?}");

        // 第二次：同一段文本 ⇒ 命中缓存，不打 dgc
        let (account2, fake2, _d2) = fake_account(fake_wav(0.5), 200);
        let second = block_on(speak_with_account(
            "你好世界",
            "stella",
            data_root.path(),
            account2,
        ))
        .expect("第二次应成功");
        assert!(second.cached, "第二次该命中缓存");
        assert_eq!(second.path, first.path, "同一个缓存文件");
        assert_eq!(
            fake2.biz_calls.load(Ordering::SeqCst),
            0,
            "缓存命中不许再花钱"
        );

        // 换音色 ⇒ 不命中（要重新合成）
        let (account3, fake3, _d3) = fake_account(fake_wav(0.5), 200);
        let third = block_on(speak_with_account(
            "你好世界",
            "tide",
            data_root.path(),
            account3,
        ))
        .expect("换音色应成功");
        assert!(!third.cached);
        assert_ne!(third.path, first.path);
        assert_eq!(fake3.biz_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn speak_with_account_空文本不发请求() {
        let (account, fake, _d) = fake_account(fake_wav(0.1), 200);
        let data_root = tempfile::tempdir().unwrap();
        let err = block_on(speak_with_account(
            "   ",
            "stella",
            data_root.path(),
            account,
        ))
        .unwrap_err();
        assert!(err.contains("空"), "{err}");
        assert_eq!(fake.biz_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn speak_with_account_失败信封报错_不落缓存() {
        let (account, _fake, _d) = fake_account(vec![], 402);
        let data_root = tempfile::tempdir().unwrap();
        let err = block_on(speak_with_account(
            "你好",
            "stella",
            data_root.path(),
            account,
        ))
        .unwrap_err();
        assert!(err.contains("积分不足"), "{err}");
        // 没成功就没缓存文件 —— 下次还得再试，不能把错误当成功缓存下来
        let cache = data_root.path().join(CACHE_DIR);
        let n = std::fs::read_dir(&cache).map(|rd| rd.count()).unwrap_or(0);
        assert_eq!(n, 0, "失败不能留下缓存文件");
    }
}
