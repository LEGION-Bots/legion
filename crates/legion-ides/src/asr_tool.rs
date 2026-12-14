//! **`legion-asr` 的执行体**（issue #1490）—— dgc 托管的语音转文字。
//!
//! # 这个文件里最要紧的三件事
//!
//! | 事 | 为什么 |
//! |---|---|
//! | **发请求之前**就把不合法的音频挡住 | 挡错了只花用户一句话；不挡就是一次 400 往返（**不花钱，但白等**）+ 一次“我要不要重试”的犹豫 |
//! | 超时 **150 秒**（不是默认 15） | 见 `media_common::ASR_TIMEOUT` 的推导：客户端先放弃 ⇒ 重试落进新幂等桶 ⇒ **扣两遍** |
//! | `text` 为空按**错误**报 | dgc 的契约里空转写一律 502；真收到 200+空串是契约漂了，不能翻成“用户没说话” |
//!
//! # ⚠️ `duration_ms` 是**服务端算的**，不是我们的
//!
//! 它由 dgc 从音频头算出、是计费依据。legion 这边也解了自己的 WAV 头
//! （`media_common::parse_wav`），但**只用于本地预检**，不参与计费、
//! 也不拿去纠正服务端的数。两边差得多说明文件本身可疑 —— 那种情况
//! 该由服务端拒绝，不该由客户端“帮它算对”。

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::domain::asr_tools::MAX_CALLS_PER_TURN;

use crate::dgc_account::{DgcAccount, DgcError};
use crate::media_common::{self as mc, Attempt, Endpoint, MediaKind, MediaRuntime, PrecheckError};
use crate::tools::platform_spec;
use crate::websearch_tool::{err_envelope, AccountSource};

/// 错误提示里要用的那几个数字（见 `media_common::explain`）。
const EP: Endpoint = Endpoint {
    label: "语音转文字",
    timeout_secs: 150,
    per_minute: 30,
};

pub struct LegionAsrTool {
    runtime: Arc<MediaRuntime>,
    account: AccountSource,
}

impl LegionAsrTool {
    pub fn new(runtime: Arc<MediaRuntime>) -> Self {
        Self {
            runtime,
            account: AccountSource::FromEnv,
        }
    }

    pub fn with_account(runtime: Arc<MediaRuntime>, account: Arc<DgcAccount>) -> Self {
        Self {
            runtime,
            account: AccountSource::Fixed(account),
        }
    }

    pub fn runtime(&self) -> &Arc<MediaRuntime> {
        &self.runtime
    }
}

/// 解析并**预检**过的参数（字节已经读进内存了 —— 8 MiB 上限就是为它定的）。
struct AsrArgs {
    path: PathBuf,
    filename: String,
    bytes: Vec<u8>,
    /// 本地解出来的时长（只有 WAV 有；Ogg 解不出，交服务端）。
    secs: Option<f64>,
}

fn parse_args(arguments: &str) -> Result<AsrArgs, PrecheckError> {
    let raw = if arguments.trim().is_empty() {
        String::new()
    } else {
        let v: Value = serde_json::from_str(arguments).map_err(|e| PrecheckError {
            code: "bad_arguments",
            message: format!("参数不是合法 JSON：{e}（收到：{arguments}）"),
            hint: "例如 {\"path\":\"C:/Users/me/rec.wav\"}".to_string(),
        })?;
        v.get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PrecheckError {
                code: "bad_arguments",
                message: "缺 `path`（本地音频的绝对路径）".to_string(),
                hint: "例如 {\"path\":\"C:/Users/me/rec.wav\"}".to_string(),
            })?
            .to_string()
    };

    let (path, bytes) = mc::precheck_file(&raw, mc::ASR_MAX_BYTES, "音频")?;
    precheck_audio(path, bytes)
}

/// 认音频**格式**，顺手算时长 —— 全在本地、发请求之前。
///
/// # ⚠️ 为什么连格式也要本地认
///
/// dgc 只收「16 位 PCM WAV / Ogg Opus」。最常见的那种错不是“用户给了别的东西”，
/// 是 **TTS 的 `format=pcm` 产物**（无头裸 PCM，看着像 `.pcm` 或被人改名成 `.wav`）。
/// 这个错服务端会 400，但 400 的措辞是「音频格式不对」——
/// agent 看不懂它到底什么意思，容易换个说法重试。
/// 本地认出「没有 RIFF/OggS 头」就能一句话说清：“这是裸 PCM，要 TTS 时选 wav”。
fn precheck_audio(path: PathBuf, bytes: Vec<u8>) -> Result<AsrArgs, PrecheckError> {
    let Some(ext) = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
    else {
        return Err(PrecheckError {
            code: "unknown_format",
            message: format!("{} 没有扩展名，认不出音频格式", path.display()),
            hint: "支持 `.wav`（16 位 PCM）/ `.ogg` / `.opus`。改对扩展名再来".to_string(),
        });
    };

    let filename = format!("audio.{}", if ext == "oga" { "ogg" } else { ext.as_str() });

    let wav = mc::parse_wav(&bytes);
    let is_ogg = bytes.starts_with(b"OggS");

    let secs = match (&wav, is_ogg, ext.as_str()) {
        (Some(info), _, _) => {
            // RIIF/RIFX 之外就别冒充 wav 了
            if info.secs > mc::ASR_MAX_SECS {
                return Err(PrecheckError {
                    code: "too_long",
                    message: format!(
                        "音频 {:.1} 秒，超过上限 {:.0} 秒（按文件头算的）",
                        info.secs,
                        mc::ASR_MAX_SECS
                    ),
                    hint: "切成几段分别转，或者自己先压一下。这一步在发请求前拦住了，**没有花钱**"
                        .to_string(),
                });
            }
            Some(info.secs)
        }
        (None, true, _) => None, // Ogg：本地不解 granule，交服务端
        (None, false, "wav") => {
            return Err(PrecheckError {
                code: "not_wav",
                message: format!(
                    "{} 名字是 .wav，但里面没有 RIFF 头（前 4 字节是 {:?}）",
                    path.display(),
                    String::from_utf8_lossy(&bytes[..bytes.len().min(4)])
                ),
                hint: "这多半是 TTS 的 `format=pcm` 产物（无头裸 PCM）。转文字要用 TTS 合成时选 `format=wav`，或者自己封一个 WAV 头再传"
                    .to_string(),
            });
        }
        (None, false, _) => {
            return Err(PrecheckError {
                code: "unsupported_format",
                message: format!(
                    "{} 既不是 WAV（无 RIFF 头）也不是 Ogg（无 OggS 头）",
                    path.display()
                ),
                hint: "dgc 只收 16 位 PCM WAV / Ogg Opus。mp3 / m4a / flac 都不行 —— 先转格式"
                    .to_string(),
            });
        }
    };

    // 16 位深度的判据只对 WAV 有效；Ogg Opus 天生不是 PCM，不查
    if let Some(info) = wav {
        if info.bits != 16 {
            return Err(PrecheckError {
                code: "unsupported_depth",
                message: format!("WAV 是 {} 位，只收 16 位 PCM", info.bits),
                hint: "转成 16 位 PCM 再传（24/32 位会被服务端 400）".to_string(),
            });
        }
    }

    Ok(AsrArgs {
        path,
        filename,
        bytes,
        secs,
    })
}

/// 发一次（带 401 重试一次）。
fn asr_once(api: &DgcAccount, args: &AsrArgs) -> Attempt {
    let resp = mc::call_with_auth_retry(api, |api| post_asr(api, args));
    match resp {
        Ok(r) => mc::json_attempt(r),
        Err(e) => Attempt::Failed(e),
    }
}

fn post_asr(api: &DgcAccount, args: &AsrArgs) -> Result<crate::dgc_account::DgcResponse, DgcError> {
    let (body, ct) = mc::multipart(&[mc::Part {
        name: "file",
        filename: Some(&args.filename),
        // ⚠️ 这个 `Content-Type` 是服务端选解码器的依据，写错就是 400
        content_type: Some(if args.filename.ends_with(".wav") {
            "audio/wav"
        } else {
            "audio/ogg"
        }),
        body: &args.bytes,
    }]);
    api.post_multipart_with_timeout(mc::ASR_PATH, body, ct, mc::ASR_TIMEOUT)
}

/// 成功响应 → 回给 agent 的信封。
///
/// ⚠️ 三个入参而不是 `&AsrArgs`：`spawn_blocking` 把 `args` move 走了，
/// 而这里要用的只有「路径显示串 + 本地时长」两个值。把它们**先取出来**
/// 比「把整个 args 拿来又用不上字节」干净（字节可能是 8 MiB）。
fn render_ok(v: &Value, path_display: &str, local_secs: Option<f64>) -> String {
    let text = v.get("text").and_then(Value::as_str).unwrap_or("");
    json!({
        "path": path_display,
        "text": text,
        "duration_ms": v.get("duration_ms").cloned().unwrap_or(Value::Null),
        "provider": v.get("provider").cloned().unwrap_or(Value::Null),
        "degraded": v.get("degraded").cloned().unwrap_or(Value::Bool(false)),
        // 本地算的（只有 WAV 有）—— 跟服务端的 `duration_ms` 是两个来源，
        // 差得多说明文件头可疑；用它比一比是**诊断**，不是拿来改账
        "local_duration_secs": local_secs
            .map(|s| json!((s * 10.0).round() / 10.0))
            .unwrap_or(Value::Null),
        // ⭐ 硬要求：每次成功都要说清花了多少（复用同一个渲染函数）
        "billing": crate::websearch_tool::billing_line(v),
    })
    .to_string()
}

#[async_trait]
impl Tool for LegionAsrTool {
    fn spec(&self) -> ToolSpec {
        // ⚠️ 声明只有一份（在 `legion_core`）—— 这里读，不抄
        platform_spec(legion_core::domain::asr_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        // ── ① 参数 + 本地预检（**在花任何钱之前**）──
        let args = match parse_args(arguments) {
            Ok(a) => a,
            Err(e) => return Ok(err_envelope(e.code, e.message, e.hint)),
        };

        // ── ② 单轮上限（唯一绕不过的一层，同样在发请求之前）──
        if let Some(used) = self.runtime.take_call(MediaKind::Asr) {
            return Ok(json!({
                "error": "round_limit",
                "message": format!(
                    "本轮已达 {MAX_CALLS_PER_TURN} 次语音转文字上限（已发出去 {used} 次），这一次**没有**发请求，不花钱",
                ),
                "hint": "先把手头这几段转完、读完结果，下一轮再转；别拿同一段循环试",
                "changed": [],
            })
            .to_string());
        }

        // ── ③ 账户（生产每次现造，见 `AccountSource` 的注释）──
        let api = match self.account.resolve() {
            Ok(a) => a,
            Err(e) => {
                return Ok(err_envelope(
                    "no_base_url",
                    e.to_string(),
                    format!(
                        "设 {} 环境变量，或换一个装了地址的构建",
                        crate::dgc_account::BASE_URL_ENV
                    ),
                ))
            }
        };

        // ⚠️ `UreqTransport` 是**阻塞**的 ⇒ 必须 spawn_blocking。
        //    本端点一次可以跑两分钟，占住执行器线程等于让别的 agent 停摆。
        //
        // ⚠️ `args` 会被 move 进闭包 ⇒ 渲染要用的两个值**先取出来**。
        let path_display = args.path.display().to_string();
        let local_secs = args.secs;
        let attempt = tokio::task::spawn_blocking(move || asr_once(&api, &args))
            .await
            .map_err(|e| anyhow::anyhow!("语音转文字任务 panic：{e}"))?;

        match attempt {
            Attempt::Ok(v) => {
                // ⚠️ 契约：空转写一律 502。真收到 200 + 空串 = 契约漂了。
                //    翻成「成功但没说话」会让 agent 回一句「你说的话我没听到」——
                //    而真实原因（录音链路坏了）永远不会被说出来。
                let text = v.get("text").and_then(Value::as_str).unwrap_or("");
                if text.trim().is_empty() {
                    return Ok(err_envelope(
                        "empty_transcript",
                        "dgc 返回成功，但识别文本是空的",
                        "dgc 的契约里空转写一律报 502 —— 这条是契约漂了。**别当成「没人说话」**；把这次记下来报给维护者",
                    ));
                }
                Ok(render_ok(&v, &path_display, local_secs))
            }
            Attempt::Failed(e) => {
                let (code, message, hint) = mc::explain(&e, &EP);
                Ok(err_envelope(code, message, hint))
            }
        }
    }
}

/// 从壳里直接转写一个本地音频文件（issue #1490 B 阶段，输入框语音输入）。
///
/// ⚠️ 这是给**非 agent 场景**（webui 用户直接触发）用的薄包装：
///    复用同一个 `LegionAsrTool::call`（同一份预检 / 账户 / 请求 / 信封），
///    只是跳过 agent 回合那一层。壳里没有 `ides-core` 依赖，所以由这里代调，
///    **不要让壳自己 impl Tool / import ides_core**（ rev 必须完全对齐，否则
///    cargo 拉两份类型对不上 —— 见 legion-ides/Cargo.toml 的警告）。
///
/// 返回的是 tool 的原始 JSON 信封（成功含 `text`，失败含 `error`），
/// 由调用方解析 —— 判据只在一处（tool 的 call），这里不重复。
///
/// ⚠️ 调用方应每次传**新的 runtime**（per-runtime 单轮计数没有「回合」来重置）。
pub async fn transcribe_file(
    runtime: Arc<MediaRuntime>,
    account: Arc<DgcAccount>,
    path: &std::path::Path,
) -> Result<String> {
    let tool = LegionAsrTool::with_account(runtime, account);
    let args = json!({ "path": path.to_string_lossy() }).to_string();
    tool.call(&args).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_common::testkit as tk;
    use legion_core::domain::asr_tools::MAX_CALLS_PER_TURN as ASR_MAX;

    /// ⚠️ 碰 `REFRESH_GATE`（进程级 token 缓存）的测试第一行都要拿这把锁 ——
    /// 转调 crate 级那把（**别在本模块再造一把**，各自持锁等于没锁）。
    fn gate() -> std::sync::MutexGuard<'static, ()> {
        crate::dgc_account::test_serial::lock()
    }

    /// 同步外壳（锁不跨 await 持有，clippy 的 `await_holding_lock` 会红）。
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("建测试 runtime")
            .block_on(fut)
    }

    fn ok_body(text: &str, ms: u64) -> String {
        json!({
            "text": text,
            "duration_ms": ms,
            "provider": "deepseek",
            "degraded": false,
            "billing": { "credits": 1, "balance": 41, "free": false, "reason": "" }
        })
        .to_string()
    }

    async fn call(f: &tk::Fixture, path: &std::path::Path) -> Value {
        let tool =
            LegionAsrTool::with_account(f.runtime.clone(), std::sync::Arc::clone(&f.account));
        let args = json!({ "path": path.display().to_string() }).to_string();
        serde_json::from_str(&tool.call(&args).await.unwrap()).unwrap()
    }

    #[test]
    fn 成功_真发_multipart_且带回文本和计费() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![tk::Resp::json(200, ok_body("你好世界", 3920))]);
            let wav = tk::wav(4.0);
            let p = tk::write(f.dir.path(), "rec.wav", &wav);

            let out = call(&f, &p).await;
            assert_eq!(out["text"], "你好世界");
            assert!(out["billing"].as_str().unwrap().contains("本次消耗 1 积分"));

            // ── 发出去的请求形状（这才是 multipart 那一半的真判据）──
            let reqs = f.fake.biz();
            assert_eq!(reqs.len(), 1, "应该只打一次 ASR");
            let r = &reqs[0];
            assert!(r.path.ends_with("/v1/asr/transcribe"), "{}", r.path);
            let ct = r
                .content_type
                .as_deref()
                .expect("multipart 必须带 Content-Type");
            assert!(ct.starts_with("multipart/form-data; boundary="), "{ct}");
            assert!(r.body.is_none(), "multipart 不该走文本体");
            let body = r.body_bytes.as_ref().expect("multipart 要走二进制体");
            let text = String::from_utf8_lossy(body);
            assert!(text.contains("name=\"file\""), "缺 file 字段");
            assert!(text.contains("filename=\"upload.wav\""), "文件名没带上");
            assert_eq!(
                r.timeout,
                Some(mc::ASR_TIMEOUT),
                "超时必须是 150 秒，不是默认 15"
            );
        });
    }

    #[test]
    fn 空文本按契约漂了报错_不当成没说话() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![tk::Resp::json(200, ok_body("", 100))]);
            let p = tk::write(f.dir.path(), "rec.wav", &tk::wav(1.0));
            let out = call(&f, &p).await;
            assert_eq!(out["error"], "empty_transcript", "{out}");
        });
    }

    #[test]
    fn 裸_pcm_本地就挡住_不发请求() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]); // 一发响应都不给：真发了就会 panic
                                         // TTS 的 format=pcm 产物：无头裸流，改名成 .wav
            let p = tk::write(f.dir.path(), "raw.wav", &vec![0u8; 48000]);

            let out = call(&f, &p).await;
            assert_eq!(out["error"], "not_wav", "{out}");
            assert!(out["hint"].as_str().unwrap().contains("format=wav"));
            assert!(f.fake.biz().is_empty(), "本地挡住了就不该发请求");
        });
    }

    #[test]
    fn 超时长在本地挡住() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            let p = tk::write(f.dir.path(), "long.wav", &tk::wav(130.0));
            let out = call(&f, &p).await;
            assert_eq!(out["error"], "too_long", "{out}");
            assert!(f.fake.biz().is_empty(), "本地挡住了就不该发请求");
        });
    }

    #[test]
    fn 坏_token_重试一次后报未授权_不_panic() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![
                tk::Resp::json(401, json!({"detail": "token 过期"}).to_string()),
                tk::Resp::json(401, json!({"detail": "token 还是不行"}).to_string()),
            ]);
            let p = tk::write(f.dir.path(), "rec.wav", &tk::wav(1.0));
            let out = call(&f, &p).await;
            assert_eq!(out["error"], "unauthorized", "{out}");
            // ⚠️ 只重试一次：两次就够，第三次是「无限重试」那个病
            assert_eq!(f.fake.biz().len(), 2, "401 只该重试一次");
        });
    }

    #[test]
    fn 撞单轮上限_不发请求() {
        let _g = gate();
        block_on(async {
            let script = (0..ASR_MAX)
                .map(|_| tk::Resp::json(200, ok_body("嗯", 1000)))
                .collect();
            let f = tk::fixture(script);
            let p = tk::write(f.dir.path(), "rec.wav", &tk::wav(1.0));

            for _ in 0..ASR_MAX {
                let out = call(&f, &p).await;
                assert!(out["text"].is_string(), "前 {ASR_MAX} 次该成功：{out}");
            }
            let out = call(&f, &p).await;
            assert_eq!(out["error"], "round_limit", "{out}");
            assert!(out["message"].as_str().unwrap().contains("没有"));
            assert_eq!(f.fake.biz().len(), ASR_MAX, "超限那一次不该发请求");
        });
    }
}
