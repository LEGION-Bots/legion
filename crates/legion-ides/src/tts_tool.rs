//! **`legion-tts` 的执行体**（issue #1490）—— dgc 托管的文本转语音。
//!
//! # 这个文件里最要紧的四件事
//!
//! | 事 | 为什么 |
//! |---|---|
//! | 成功响应是**二进制**，不是 JSON | 音频 base64 进 JSON 膨胀 33%，所以 dgc 直接回 wav |
//! | 计费在**响应头**，不在正文 | `X-Dgc-Credits` / `-Balance` / `-Free` / `-Reason`；`Reason` 是 percent-encoded |
//! | 音频**落盘**，返回里给路径 | 一次合成几十 MB，塞进上下文等于花两次钱（积分 + token） |
//! | 超时 **150 秒** | 见 `media_common::TTS_TIMEOUT`：客户端先放弃 ⇒ 重试落进新幂等桶 ⇒ 扣两遍 |
//!
//! # ⚠️ 为什么错误分支反而走 JSON
//!
//! 只有 **2xx** 的回包是音频。4xx/5xx 是普通的错误信封（`{"detail": "..."}`）——
//! 所以「成功 = 二进制 / 失败 = JSON」这个分叉**由状态码决定**，不能靠
//! 「Content-Type 是不是 audio」猜（网关错误页可能不带我们的头）。
//! `DgcResponse::bytes()` 两边都能用，判别只做一次。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use crate::dgc_account::{DgcAccount, DgcError};
use crate::media_common::{self as mc, Endpoint, MediaKind, MediaRuntime, PrecheckError};
use crate::tools::platform_spec;
use crate::websearch_tool::{err_envelope, AccountSource};

const EP: Endpoint = Endpoint {
    label: "文字转语音",
    timeout_secs: 150,
    per_minute: 30,
};

const DEFAULT_VOICE: &str = "stella";
const VOICES: [&str; 2] = ["stella", "tide"];

pub struct LegionTtsTool {
    runtime: Arc<MediaRuntime>,
    account: AccountSource,
}

impl LegionTtsTool {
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

struct TtsArgs {
    text: String,
    voice_id: String,
    format: String,
    filter_markdown: bool,
    /// 本地算的计费字符数（只用于预检和回显，**不参与计费** —— 账在 dgc 侧算）。
    billing_chars: usize,
}

fn parse_args(arguments: &str) -> Result<TtsArgs, PrecheckError> {
    let v: Value = if arguments.trim().is_empty() {
        return Err(PrecheckError {
            code: "bad_arguments",
            message: "缺 `text`（要朗读的文本）".to_string(),
            hint: "例如 {\"text\":\"今天下午三点开会\"}".to_string(),
        });
    } else {
        serde_json::from_str(arguments).map_err(|e| PrecheckError {
            code: "bad_arguments",
            message: format!("参数不是合法 JSON：{e}（收到：{arguments}）"),
            hint: "例如 {\"text\":\"今天下午三点开会\"}".to_string(),
        })?
    };

    let text = v
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PrecheckError {
            code: "bad_arguments",
            message: "`text` 是空的（或者只含空白）".to_string(),
            hint: "给一段真文本。⚠️ 空文本服务端也会 400，这里先在本地挡住".to_string(),
        })?
        .to_string();

    // ⚠️ 本地先算一遍计费字符：超 10000 的请求服务端必然 400，
    //    而用户等一次往返才发现「太长」没有意义。
    //    我们的数偏大只会误拒（用户看得到原因），偏小只是让服务端回 400。
    let billing_chars = mc::billing_chars(&text);
    if billing_chars > mc::TTS_MAX_BILLING_CHARS {
        return Err(PrecheckError {
            code: "too_long",
            message: format!(
                "文本 {billing_chars} 计费字符，超过上限 {}（汉字算 2、其它算 1）",
                mc::TTS_MAX_BILLING_CHARS
            ),
            hint: "拆成几段分别合成，或者先摘出一段要听的。这一步在发请求前拦住了，**没有花钱**"
                .to_string(),
        });
    }

    let voice_id = match v.get("voice_id").and_then(Value::as_str) {
        None | Some("") => DEFAULT_VOICE.to_string(),
        Some(id) if VOICES.contains(&id) => id.to_string(),
        Some(other) => {
            return Err(PrecheckError {
                code: "bad_arguments",
                message: format!("`voice_id` 只能是 stella / tide，收到 `{other}`"),
                hint: "stella = 女声，tide = 男声".to_string(),
            })
        }
    };

    // ⚠️ 默认 `wav` 不是偏好，是**失败成本**：选 pcm 之后想再喂 ASR 会吃 400，
    //    而那个错因（「音频格式不对」）看不出是「我选错了 format」。
    let format = match v.get("format").and_then(Value::as_str) {
        None | Some("") => "wav".to_string(),
        Some(f) if f == "wav" || f == "pcm" => f.to_string(),
        Some(other) => {
            return Err(PrecheckError {
                code: "bad_arguments",
                message: format!("`format` 只能是 wav / pcm，收到 `{other}`"),
                hint: "要能再喂 legion-asr 就选 wav；pcm 是无头裸流（24kHz 16bit mono）"
                    .to_string(),
            })
        }
    };

    let filter_markdown = match v.get("filter_markdown") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            return Err(PrecheckError {
                code: "bad_arguments",
                message: format!("`filter_markdown` 必须是布尔值，收到 {other}"),
                hint: "不传 = true（剥掉 ** / # / 表格竖线，否则会把符号念出来）".to_string(),
            })
        }
    };

    Ok(TtsArgs {
        text,
        voice_id,
        format,
        filter_markdown,
        billing_chars,
    })
}

/// 合成结果：要么拿到音频字节，要么是一个可解释的失败。
enum TtsOutcome {
    Audio {
        bytes: Vec<u8>,
        /// 计费行（**从响应头拼的**，不是 JSON）。
        billing: String,
    },
    Failed(DgcError),
}

fn tts_once(api: &DgcAccount, args: &TtsArgs) -> TtsOutcome {
    let resp = match mc::call_with_auth_retry(api, |api| post_tts(api, args)) {
        Ok(r) => r,
        Err(e) => return TtsOutcome::Failed(e),
    };

    if !resp.is_success() {
        // 失败分支是**普通 JSON 错误信封**（见文件头）
        return TtsOutcome::Failed(DgcError::Status {
            code: resp.status,
            body: mc::detail_or_body(&resp.body),
        });
    }

    let bytes = resp.bytes().to_vec();
    if bytes.is_empty() {
        return TtsOutcome::Failed(DgcError::BadResponse(
            "dgc 返回 200，但响应体是空的（没有音频）".to_string(),
        ));
    }
    // ⚠️ 计费必须在**还能读头**的时候拼好 —— 走到落盘那一步就只剩字节了。
    TtsOutcome::Audio {
        bytes,
        billing: mc::billing_line_from_headers(&resp),
    }
}

fn post_tts(api: &DgcAccount, args: &TtsArgs) -> Result<crate::dgc_account::DgcResponse, DgcError> {
    // ⚠️ 用 `post_json_with_timeout` 而不是 `post_json`：后者 15 秒，
    //    而本端点上游要 120 秒 —— 用错那个**必然超时**，然后重试、扣两遍。
    api.post_json_with_timeout(
        mc::TTS_PATH,
        json!({
            "text": args.text,
            "voice_id": args.voice_id,
            "format": args.format,
            "filter_markdown": args.filter_markdown,
        }),
        mc::TTS_TIMEOUT,
    )
}

#[async_trait]
impl Tool for LegionTtsTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(legion_core::domain::tts_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = match parse_args(arguments) {
            Ok(a) => a,
            Err(e) => return Ok(err_envelope(e.code, e.message, e.hint)),
        };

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

        let data_root = self.runtime.data_root().to_path_buf();
        let (text, voice_id, format, filter_markdown, billing_chars) = (
            args.text.clone(),
            args.voice_id.clone(),
            args.format.clone(),
            args.filter_markdown,
            args.billing_chars,
        );

        // 请求 + 落盘都在阻塞线程里：一次合成可能 120 秒，写几十 MB 同样不该占执行器
        let out = tokio::task::spawn_blocking(move || {
            let args_for_block = TtsArgs {
                text,
                voice_id,
                format,
                filter_markdown,
                billing_chars,
            };
            match tts_once(&api, &args_for_block) {
                TtsOutcome::Audio { bytes, billing } => {
                    let dir = mc::new_artifact_dir(&data_root, MediaKind::Tts);
                    let name = format!("speech.{}", args_for_block.format);
                    match mc::write_artifact(&dir, &name, &bytes) {
                        Ok(path) => {
                            // 只有 wav 能本地算时长；pcm 无头，算不了（不猜）
                            let secs = if args_for_block.format == "wav" {
                                mc::parse_wav(&bytes).map(|i| i.secs)
                            } else {
                                None
                            };
                            json!({
                                "voice_id": args_for_block.voice_id,
                                "format": args_for_block.format,
                                "billing_chars": args_for_block.billing_chars,
                                "saved": {
                                    "file": path.display().to_string(),
                                    "bytes": bytes.len(),
                                },
                                "duration_secs": secs.map(|s| json!((s * 10.0).round() / 10.0)),
                                "billing": billing,
                                // ⚠️ 这句是**给 agent 的行动指引**，不是装饰：
                                //    不写的话下一步常被喂 ASR，然后吃 400
                                "note": "音频在这里，别把内容读进上下文。要转文字就直接拿这个路径喂 legion-asr",
                            })
                            .to_string()
                        }
                        Err(e) => err_envelope(
                            "save_failed",
                            format!("音频拿到了，但没落地：{e}"),
                            "检查 ~/.legion 的磁盘空间 / 权限。⚠️ **这次已经计费了** —— 别以为失败就没花钱",
                        ),
                    }
                }
                TtsOutcome::Failed(e) => {
                    let (code, message, hint) = mc::explain(&e, &EP);
                    err_envelope(code, message, hint)
                }
            }
        })
        .await
        .map_err(|e| anyhow::anyhow!("文字转语音任务 panic：{e}"))?;

        Ok(out)
    }
}

/// 从壳里直接合成一段文本（issue #1509，聊天消息块朗读）。
///
/// ⚠️ 跟 `asr_tool::transcribe_file` 同一个判据：这是给**非 agent 场景**
///    （webui 用户直接触发）用的薄包装：复用同一个 `LegionTtsTool::call`
///    （同一份预检 / 账户 / 请求 / 信封），只是跳过 agent 回合那一层。
///    壳里没有 `ides-core` 依赖，所以由这里代调，**不要让壳自己 impl Tool**。
///
/// 返回的是 tool 的原始 JSON 信封（成功含 `saved.file`，失败含 `error`），
/// 由调用方解析 —— 判据只在一处（tool 的 call），这里不重复。
///
/// ⚠️ 调用方应每次传**新的 runtime**（它剩下的只有身份 + 数据根；单轮计数
///    2026-12-28 已按煊拍板随上限一起删了）。
///
/// `filter_markdown: false` —— 传进来的 text 已经是抽取器剥过记号的纯文本
/// （`tts-text.ts`）；再让 dgc 剥一遍会把正文里的 `*` / `#` 这类字符也吃掉。
pub async fn synthesize_text(
    runtime: Arc<MediaRuntime>,
    account: Arc<DgcAccount>,
    text: &str,
    voice_id: Option<&str>,
) -> Result<String> {
    let tool = LegionTtsTool::with_account(runtime, account);
    let mut args = json!({ "text": text, "filter_markdown": false });
    if let Some(v) = voice_id {
        args["voice_id"] = json!(v);
    }
    tool.call(&args.to_string()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_common::testkit as tk;

    fn gate() -> std::sync::MutexGuard<'static, ()> {
        crate::dgc_account::test_serial::lock()
    }

    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("建测试 runtime")
            .block_on(fut)
    }

    async fn call(f: &tk::Fixture, args: &serde_json::Value) -> Value {
        let tool =
            LegionTtsTool::with_account(f.runtime.clone(), std::sync::Arc::clone(&f.account));
        serde_json::from_str(&tool.call(&args.to_string()).await.unwrap()).unwrap()
    }

    #[test]
    fn 音频落盘_计费从响应头来_时长本地算() {
        let _g = gate();
        block_on(async {
            let wav = tk::wav(1.0);
            let f = tk::fixture(vec![tk::Resp::binary(200, wav.clone(), "audio/wav")
                .header("X-Dgc-Credits", "3")
                .header("X-Dgc-Balance", "40")
                .header("X-Dgc-Free", "0")]);

            let out = call(&f, &serde_json::json!({ "text": "你好" })).await;

            // ① 落盘的是**真字节**（不是「有文件」就算过）
            let file = std::path::PathBuf::from(out["saved"]["file"].as_str().expect("没给路径"));
            assert!(file.exists(), "{} 没落地", file.display());
            assert_eq!(std::fs::read(&file).unwrap(), wav, "落盘的字节跟回包不一致");
            assert_eq!(out["saved"]["bytes"], wav.len());

            // ② 计费走响应头（这是全项目唯一一条）
            let billing = out["billing"].as_str().unwrap();
            assert!(billing.contains("本次消耗 3 积分"), "{billing}");
            assert!(billing.contains("余额 40"), "{billing}");

            // ③ 时长：wav 能本地算出来（1 秒）
            assert_eq!(out["duration_secs"], 1.0, "{out}");

            // ④ 请求形状：默认 voice/format/filter + 150 秒超时
            let reqs = f.fake.biz();
            assert_eq!(reqs.len(), 1);
            let body: Value =
                serde_json::from_str(reqs[0].body.as_ref().expect("JSON 体")).unwrap();
            assert_eq!(body["voice_id"], "stella", "默认女声");
            assert_eq!(body["format"], "wav", "默认 wav（pcm 喂不了 ASR）");
            assert_eq!(body["filter_markdown"], true);
            assert_eq!(reqs[0].timeout, Some(mc::TTS_TIMEOUT));
        });
    }

    #[test]
    fn pcm_不猜时长_文件后缀按请求的_format() {
        let _g = gate();
        block_on(async {
            // 乐观地给一段**恰好是合法 UTF-8** 的「音频」（全 0）——
            // 这条同时钉住「不能靠 UTF-8 判二进制」：判据是 Content-Type
            let f = tk::fixture(vec![tk::Resp::binary(
                200,
                vec![0u8; 4800],
                "application/octet-stream",
            )
            .header("X-Dgc-Credits", "1")]);
            let out = call(&f, &serde_json::json!({ "text": "嗨", "format": "pcm" })).await;
            assert_eq!(out["format"], "pcm");
            assert_eq!(
                out["duration_secs"],
                Value::Null,
                "无头 PCM 算不出时长，不该编一个"
            );
            let file = out["saved"]["file"].as_str().unwrap();
            assert!(file.ends_with(".pcm"), "{file}");
            assert_eq!(std::fs::read(file).unwrap().len(), 4800);
        });
    }

    #[test]
    fn 积分不足_错误信封可读() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![tk::Resp::json(
                402,
                serde_json::json!({"detail": "积分不足"}).to_string(),
            )]);
            let out = call(&f, &serde_json::json!({ "text": "你好" })).await;
            assert_eq!(out["error"], "insufficient_balance", "{out}");
            assert!(out["message"].as_str().unwrap().contains("积分不足"));
        });
    }

    #[test]
    fn 空文本本地挡住_不发请求() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            let out = call(&f, &serde_json::json!({ "text": "   " })).await;
            assert_eq!(out["error"], "bad_arguments", "{out}");
            assert!(f.fake.biz().is_empty());
        });
    }

    #[test]
    fn 超计费字符本地挡住() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            // 汉字算 2 ⇒ 5001 个汉字 = 10002 计费字符，刚过 10000
            let text = "汉".repeat(5001);
            let out = call(&f, &serde_json::json!({ "text": text })).await;
            assert_eq!(out["error"], "too_long", "{out}");
            assert!(f.fake.biz().is_empty(), "本地挡住了就不该发请求");
        });
    }

    #[test]
    fn 非法_format_本地挡住() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            let out = call(&f, &serde_json::json!({ "text": "嗨", "format": "mp3" })).await;
            assert_eq!(out["error"], "bad_arguments", "{out}");
            assert!(f.fake.biz().is_empty());
        });
    }

    /// ⭐ 2026-12-28 煊拍板取消单轮次数上限 —— 这条是**正向**断言：连合 12 次全都放行。
    ///
    /// 任何人再塞一个 ≤12 的单轮闸，这条立刻红。
    #[test]
    fn 没有单轮上限_连合_12_次都放行() {
        let _g = gate();
        block_on(async {
            let wav = tk::wav(1.0);
            let f = tk::fixture(
                (0..12)
                    .map(|_| tk::Resp::binary(200, wav.clone(), "audio/wav"))
                    .collect(),
            );
            let args = serde_json::json!({ "text": "你好" });

            for i in 0..12 {
                let out = call(&f, &args).await;
                assert!(
                    out["error"].is_null(),
                    "第 {} 次该成功（没有单轮上限）：{out}",
                    i + 1
                );
                assert!(
                    out["saved"]["file"].is_string(),
                    "第 {} 次该给出落盘路径：{out}",
                    i + 1
                );
            }
            assert_eq!(f.fake.biz().len(), 12, "12 次都该真发出去 —— 没有单轮闸");
        });
    }
}
