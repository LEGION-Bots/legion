//! ⭐ 语音转文字的 IPC 转发（issue #1490 B 阶段）—— 输入框长按录音 → dgc ASR。
//!
//! ## 铁律回顾（AGENTS.md §3）
//!
//! > `src-tauri/` 只放窗口 + IPC 转发，业务逻辑不进壳。
//!
//! 这里**不重新实现 ASR**：识别能力是 `legion-ides::asr_tool::LegionAsrTool`
//! （agent 也在用的同一份）。本文件只做四件壳该做的事：
//!
//! 1. 把前端传来的 base64 解成 WAV 字节，先挡掉非法输入（**花钱之前**）；
//! 2. 临时落盘（TempDir，RAII，函数退出自动删，含错误路径）；
//! 3. 调一次 tool，把它的 JSON 信封翻成前端能用的 `{text}` 或 `Err(String)`；
//! 4. 每次调用 new 一个 MediaRuntime —— 跟 agent 那条路一样（单轮计数 2026-12-28
//!    已按煊拍板取消，runtime 只剩身份 + 数据根；保持「每次调用一份」的形状）。

use std::sync::Arc;

use base64::Engine as _;
use legion_ides::asr_tool::transcribe_file;
use legion_ides::dgc_account::DgcAccount;
use legion_ides::media_common::{MediaRuntime, ASR_MAX_BYTES};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize)]
pub struct TranscribeResult {
    pub text: String,
}

/// 解码 + 预检 WAV。纯函数，可单测。
///
/// 判据对齐前端 `wav-encoder.ts` 与后端 `media_common::parse_wav`：
/// 至少 44 字节、RIFF/WAVE 头、≤8 MiB。挡错只花一次客户端校验；不挡就是
/// 一次 400 往返 + 一次「要不要重试」的犹豫（同 asr_tool 的 `precheck` 纪律）。
fn decode_wav_arg(wav_base64: &str) -> Result<Vec<u8>, String> {
    if wav_base64.is_empty() {
        return Err("wavBase64 是空的（前端没采到音频？）".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(wav_base64)
        .map_err(|e| format!("wavBase64 不是合法 base64：{e}"))?;
    if bytes.len() > ASR_MAX_BYTES as usize {
        return Err(format!(
            "录音 {} 字节，超过上限 {} 字节（{:.1} MiB）",
            bytes.len(),
            ASR_MAX_BYTES,
            ASR_MAX_BYTES as f64 / 1024.0 / 1024.0
        ));
    }
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("不是合法 WAV（缺 44 字节 RIFF/WAVE 头）".into());
    }
    Ok(bytes)
}

/// 把 tool 返回的 JSON 信封翻成 `{text}` 或错误串。
///
/// - 成功信封有非空的 `text` ⇒ Ok；
/// - 空 text 按错误处理（dgc 契约空转写一律 502，空串=契约漂了，不翻成「没说话」）；
/// - 失败信封有 `error`/`message` ⇒ Err(message)，让前端显示，而不是静默回填。
fn parse_tool_reply(reply: &str) -> Result<String, String> {
    let v: Value =
        serde_json::from_str(reply).map_err(|e| format!("ASR 返回不是合法 JSON：{e}"))?;
    if let Some(msg) = v.get("error").and_then(Value::as_str) {
        let hint = v.get("hint").and_then(Value::as_str).unwrap_or("");
        let message = v.get("message").and_then(Value::as_str).unwrap_or(msg);
        return Err(if hint.is_empty() {
            message.to_string()
        } else {
            format!("{message}（{hint}）")
        });
    }
    let text = v.get("text").and_then(Value::as_str).unwrap_or("");
    if text.trim().is_empty() {
        return Err("识别结果为空（dgc 契约里空转写是异常，不是「没说话」）".into());
    }
    Ok(text.to_string())
}

/// 核心逻辑（可注入 account，供单测用 fake，不花钱）。
async fn transcribe_with_account(
    wav_base64: &str,
    account: DgcAccount,
) -> Result<TranscribeResult, String> {
    let bytes = decode_wav_arg(wav_base64)?;

    // TempDir RAII：离开作用域自动删（含 Err 分支），绝不残留用户录音文件。
    // tempfile::Builder 自己生成唯一名，并发调用不会撞。
    let dir = tempfile::Builder::new()
        .prefix(&format!("legion-asr-{}-", std::process::id()))
        .tempdir()
        .map_err(|e| format!("建临时目录失败：{e}"))?;
    let wav_path = dir.path().join("rec.wav");
    std::fs::write(&wav_path, &bytes).map_err(|e| format!("写临时 WAV 失败：{e}"))?;

    // 一次性 runtime：per-runtime 计数每次归零（webui 没有 agent 回合来重置）。
    // 识别走 legion-ides 的包装（同一份 tool call + 信封判据，壳里不 import ides-core）。
    let runtime = Arc::new(MediaRuntime::new(dir.path(), None));
    let reply = transcribe_file(runtime, Arc::new(account), &wav_path)
        .await
        .map_err(|e| format!("语音识别调用失败：{e}"))?;
    let text = parse_tool_reply(&reply)?;
    Ok(TranscribeResult { text })
}

/// Tauri command：前端长按录音松开后调这条。
///
/// 错误语义：Tauri 把 `Err(String)` 转成 Promise reject，前端 `finishVoice`
/// 的 catch 分支接住并显示，不回填（见 PromptInput.svelte）。
#[tauri::command]
pub async fn transcribe_audio(wav_base64: String) -> Result<TranscribeResult, String> {
    // 现造 account（跟 setup 里 install_source 那份同源：都从 env 的 session 读）。
    // ⚠️ 没登录时 from_env 可能失败 → 明确报错，不静默。
    let account =
        DgcAccount::from_env().map_err(|e| format!("拿不到 dgc 账户（是不是没登录？）：{e}"))?;
    transcribe_with_account(&wav_base64, account).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_ides::dgc_account::{
        DgcAccount, DgcRequest, DgcResponse, DgcResult, DgcTransport, SESSION_FILE,
    };
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 最小 fake transport —— 不借 legion-ides 的 `#[cfg(test)] testkit`（跨 crate 拿不到）。
    struct Fake {
        resp_body: String,
        status: u16,
        biz_calls: AtomicUsize,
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
            Ok(DgcResponse {
                status: self.status,
                body: self.resp_body.clone(),
                headers: vec![("content-type".into(), "application/json".into())],
                ..Default::default()
            })
        }
    }

    fn fake_account(resp_body: String, status: u16) -> (DgcAccount, Arc<Fake>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join(SESSION_FILE);
        std::fs::write(
            &session,
            "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
        )
        .unwrap();
        let fake = Arc::new(Fake {
            resp_body,
            status,
            biz_calls: AtomicUsize::new(0),
        });
        let account = DgcAccount::with_transport(
            "http://dgc.test",
            fake.clone() as Arc<dyn DgcTransport>,
            &session,
        );
        (account, fake, dir)
    }

    fn legal_wav_b64() -> String {
        // 标准 44 字节 WAV（跟前端 wav-encoder.ts / parse_wav 完全对齐）：
        // RIFF(0) / size(4) / WAVE(8) / fmt (12) / fmtSize(16) / audioFmt(20)
        // / channels(22) / rate(24) / byteRate(28) / blockAlign(32) / bits(34)
        // / data(36) / dataSize(40) / PCM(44..)
        let data_len = 48000u32; // 1 秒 24kHz × 2 字节
        let mut wav = vec![0u8; 44 + data_len as usize];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[4..8].copy_from_slice(&(36 + data_len).to_le_bytes());
        wav[8..12].copy_from_slice(b"WAVE");
        wav[12..16].copy_from_slice(b"fmt ");
        wav[16..20].copy_from_slice(&16u32.to_le_bytes()); // fmt chunk size
        wav[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
        wav[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
        wav[24..28].copy_from_slice(&24000u32.to_le_bytes());
        wav[28..32].copy_from_slice(&48000u32.to_le_bytes()); // byteRate
        wav[32..34].copy_from_slice(&2u16.to_le_bytes()); // blockAlign
        wav[34..36].copy_from_slice(&16u16.to_le_bytes()); // bits
        wav[36..40].copy_from_slice(b"data");
        wav[40..44].copy_from_slice(&data_len.to_le_bytes());
        base64::engine::general_purpose::STANDARD.encode(&wav)
    }

    /// ★ 整条 Rust 链真跑通（不花钱）：fake transport 注入 → tool.call →
    ///    信封解析 → 拿到 text。证明 "webui 能直接调 ASR 能力" 不是推断。
    ///    （快通道 CDP 验前端链，这一条验 Rust 链，两半合起来才是端到端。）
    #[test]
    fn transcribe_with_account_真调tool拿回文本() {
        let (account, fake, _dir) = fake_account(
            json!({"text":"你好世界","duration_ms":1000}).to_string(),
            200,
        );
        let out =
            tauri::async_runtime::block_on(transcribe_with_account(&legal_wav_b64(), account))
                .expect("fake 成功响应应拿到文本");
        assert_eq!(out.text, "你好世界");
        assert_eq!(fake.biz_calls.load(Ordering::SeqCst), 1, "应真发一次 ASR");
    }

    /// 失败信封不回填：fake 返回 error ⇒ Err，前端据此显示错误、保留原输入。
    #[test]
    fn transcribe_with_account_错误信封不回填() {
        let (account, _fake, _dir) = fake_account(
            json!({"error":"upstream","message":"上游挂了","hint":"稍后重试"}).to_string(),
            502,
        );
        let err =
            tauri::async_runtime::block_on(transcribe_with_account(&legal_wav_b64(), account))
                .unwrap_err();
        assert!(err.contains("上游挂了"), "{err}");
    }

    #[test]
    fn decode_wav_arg_挡掉非法输入() {
        assert!(decode_wav_arg("").is_err());
        assert!(decode_wav_arg("!!!not base64!!!").is_err());
        // 合法 base64 但不是 WAV
        let no_wav = base64::engine::general_purpose::STANDARD.encode(b"hello");
        assert!(decode_wav_arg(&no_wav).unwrap_err().contains("WAV"));
    }

    #[test]
    fn decode_wav_arg_接受合法44字节头() {
        let mut wav = vec![0u8; 44];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        let b64 = base64::engine::general_purpose::STANDARD.encode(&wav);
        let out = decode_wav_arg(&b64).expect("合法 WAV 应通过");
        assert_eq!(out.len(), 44);
    }

    #[test]
    fn parse_tool_reply_成功取text() {
        let reply = json!({"path":"C:/x/rec.wav","text":"你好世界","duration_ms":1200}).to_string();
        assert_eq!(parse_tool_reply(&reply).unwrap(), "你好世界");
    }

    #[test]
    fn parse_tool_reply_空text按错误() {
        let reply = json!({"text":"  "}).to_string();
        assert!(parse_tool_reply(&reply).is_err());
    }

    #[test]
    fn parse_tool_reply_失败信封转message() {
        let reply = json!({"error":"network","message":"网络不通","hint":"检查网络"}).to_string();
        let e = parse_tool_reply(&reply).unwrap_err();
        assert!(e.contains("网络不通"));
        assert!(e.contains("检查网络"));
    }
}
