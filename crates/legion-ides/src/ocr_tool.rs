//! **`legion-ocr` 的执行体**（issue #1490）—— dgc 托管的图片 / PDF 文字识别。
//!
//! # 这个文件里最要紧的三件事
//!
//! | 事 | 为什么 |
//! |---|---|
//! | 结果**逐页落盘**，返回里给路径 + 每页开头 | 一页可能几千字，几十页就上百 KB；塞进上下文等于「花一次钱再烧一大截 token」 |
//! | `pages` 是**上游原样透传** | 别假设每页只有 `text`：可能带 `ref` / `box` 版面标记。原文整份存 `raw.json` 才无损 |
//! | 超时 **240 秒** | 上游 200 秒；客户端先放弃 ⇒ 重试落进新幂等桶 ⇒ 扣两遍（见 `media_common` 的推导） |
//!
//! # ⚠️ `page_count == 0` 不是错误
//!
//! 那是「服务端跑完了、但这张图里没认出文字」（空白页 / 纯图形）。
//! 把它写成 `error` 会让 agent 去重试 —— 而重试既不改变结果、又可能再扣一次钱
//! （同 `datapro_tool::render_ok` 里 `count == 0` 的判据）。
//!
//! # ⚠️ 别整份贴进回复
//!
//! 识别文本里可能含身份证号 / 手机号 / 银行卡号。返回信封里**已经给了每页文件路径**，
//! 并明确写了「别整份贴」—— 这是数据合规那条（#14）落在工具层的唯一抓手。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use crate::dgc_account::{DgcAccount, DgcError};
use crate::media_common::{self as mc, Attempt, Endpoint, MediaKind, MediaRuntime, PrecheckError};
use crate::tools::platform_spec;
use crate::websearch_tool::{err_envelope, AccountSource};

const EP: Endpoint = Endpoint {
    label: "文字识别",
    timeout_secs: 240,
    per_minute: 20,
};

const DEFAULT_PURPOSE: &str = "text_recognition";
const PURPOSES: [&str; 2] = ["text_recognition", "rich_layout_recognition"];

/// 返回里最多列几页（其余只给个数）。
///
/// ⚠️ 20 不是随便定的：每页头 60 字 + 路径 ≈ 150 字符 ⇒ 20 页约 3 KB，
/// 够 agent 判断「我要 grep 哪一页」，又不至于把上下文吃掉。
const MAX_PAGES_IN_ENVELOPE: usize = 20;
/// 每页在信封里露多少个字。
const HEAD_CHARS: usize = 60;

pub struct LegionOcrTool {
    runtime: Arc<MediaRuntime>,
    account: AccountSource,
}

impl LegionOcrTool {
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

struct OcrArgs {
    path: std::path::PathBuf,
    filename: String,
    content_type: &'static str,
    purpose: String,
    bytes: Vec<u8>,
}

fn parse_args(arguments: &str) -> Result<OcrArgs, PrecheckError> {
    let v: Value = if arguments.trim().is_empty() {
        return Err(PrecheckError {
            code: "bad_arguments",
            message: "缺 `path`（本地图片 / PDF 的绝对路径）".to_string(),
            hint: "例如 {\"path\":\"C:/Users/me/合同.pdf\"}".to_string(),
        });
    } else {
        serde_json::from_str(arguments).map_err(|e| PrecheckError {
            code: "bad_arguments",
            message: format!("参数不是合法 JSON：{e}（收到：{arguments}）"),
            hint: "例如 {\"path\":\"C:/Users/me/合同.pdf\"}".to_string(),
        })?
    };

    let raw = v
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PrecheckError {
            code: "bad_arguments",
            message: "缺 `path`（本地图片 / PDF 的绝对路径）".to_string(),
            hint: "例如 {\"path\":\"C:/Users/me/合同.pdf\"}".to_string(),
        })?
        .to_string();

    let purpose =
        match v.get("purpose").and_then(Value::as_str) {
            None | Some("") => DEFAULT_PURPOSE.to_string(),
            Some(p) if PURPOSES.contains(&p) => p.to_string(),
            Some(other) => return Err(PrecheckError {
                code: "bad_arguments",
                message: format!(
                    "`purpose` 只能是 text_recognition / rich_layout_recognition，收到 `{other}`"
                ),
                hint: "只要文字就用默认值；要表格/分栏结构才选 rich_layout_recognition（更贵更慢）"
                    .to_string(),
            }),
        };

    let (path, bytes) = mc::precheck_file(&raw, mc::OCR_MAX_BYTES, "文件")?;
    let (filename, content_type) = sniff_image(&path, &bytes)?;

    Ok(OcrArgs {
        path,
        filename,
        content_type,
        purpose,
        bytes,
    })
}

/// 认文件类型（按**内容**，不只看扩展名）。
///
/// # ⚠️ 为什么要看 magic 而不是扩展名
///
/// 「用户把 png 存成了 .pdf」这种事很常见，而服务端只会回一句
/// 「文件不合法」。本地认出真实类型有两个好处：① 上传时带上对的
/// `Content-Type`（服务端可能据此选解码器）；② 认不出时能一句话说清
/// 「这既不是 PDF 也不是我能认的图片」。
fn sniff_image(
    path: &std::path::Path,
    bytes: &[u8],
) -> Result<(String, &'static str), PrecheckError> {
    let kind = if bytes.starts_with(b"%PDF") {
        Some("pdf")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("tiff")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    };

    match kind {
        Some(k) => Ok((format!("upload.{k}"), content_type_for(k))),
        None => Err(PrecheckError {
            code: "unsupported_format",
            message: format!(
                "{} 既不是 PDF 也不是能认的图片（前 4 字节是 {:?}）",
                path.display(),
                String::from_utf8_lossy(&bytes[..bytes.len().min(4)])
            ),
            hint: "支持 PDF / PNG / JPEG / GIF / BMP / TIFF / WebP。别的格式先转换一下".to_string(),
        }),
    }
}

fn content_type_for(kind: &str) -> &'static str {
    match kind {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tiff" => "image/tiff",
        _ => "image/webp",
    }
}

fn ocr_once(api: &DgcAccount, args: &OcrArgs) -> Attempt {
    let resp = mc::call_with_auth_retry(api, |api| post_ocr(api, args));
    match resp {
        Ok(r) => mc::json_attempt(r),
        Err(e) => Attempt::Failed(e),
    }
}

fn post_ocr(api: &DgcAccount, args: &OcrArgs) -> Result<crate::dgc_account::DgcResponse, DgcError> {
    let (body, ct) = mc::multipart(&[
        mc::Part {
            name: "file",
            filename: Some(&args.filename),
            content_type: Some(args.content_type),
            body: &args.bytes,
        },
        // ⚠️ `purpose` 是**文本字段**（没有文件名、没有 Content-Type）——
        //    给它带上 filename 会让某些实现把它当文件读。
        mc::Part {
            name: "purpose",
            filename: None,
            content_type: None,
            body: args.purpose.as_bytes(),
        },
    ]);
    api.post_multipart_with_timeout(mc::OCR_PATH, body, ct, mc::OCR_TIMEOUT)
}

/// 一页的纯文本（`pages[i].text` 拿不到就给整页的 JSON）。
///
/// ⚠️ 兜底给 JSON 而不是空串：契约说 `pages` 原样透传，某些
/// `rich_layout_recognition` 的页可能没有 `text`。给整页 JSON 至少不丢信息。
fn page_text(page: &Value) -> String {
    match page.get("text").and_then(Value::as_str) {
        Some(t) => t.to_string(),
        None => page.to_string(),
    }
}

/// 成功响应 → 落盘 + 回给 agent 的信封。
fn render_ok(v: &Value, args: &OcrArgs, data_root: &std::path::Path) -> String {
    let pages: Vec<Value> = v
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let page_count = v
        .get("page_count")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(pages.len());

    let billing = crate::websearch_tool::billing_line(v);

    let dir = mc::new_artifact_dir(data_root, MediaKind::Ocr);
    // raw.json 先落：它是**无损原文**（`pages` 里可能有我们没抽的字段）
    let raw = mc::write_artifact(&dir, "raw.json", v.to_string().as_bytes());

    let mut files: Vec<Value> = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let text = page_text(page);
        let name = format!("page-{i:03}.txt");
        let saved = mc::write_artifact(&dir, &name, text.as_bytes());
        let mut item = json!({
            "index": page.get("index").and_then(Value::as_u64).unwrap_or(i as u64),
            "chars": text.chars().count(),
            "finish_reason": page.get("finish_reason").cloned().unwrap_or(Value::Null),
        });
        match &saved {
            Ok(p) => {
                item["file"] = json!(p.display().to_string());
                if files.len() < MAX_PAGES_IN_ENVELOPE {
                    item["head"] = json!(mc::trim(&text, HEAD_CHARS));
                }
            }
            Err(e) => {
                // 写不进去也要让它看得见：数据还在 `raw.json`（如果那个也没写成就更要说）
                item["file"] = Value::Null;
                item["save_error"] = json!(e);
            }
        }
        files.push(item);
    }

    let mut env = json!({
        "path": args.path.display().to_string(),
        "page_count": page_count,
        "purpose": v.get("purpose").and_then(Value::as_str).unwrap_or(&args.purpose),
        "provider": v.get("provider").cloned().unwrap_or(Value::Null),
        "degraded": v.get("degraded").cloned().unwrap_or(Value::Bool(false)),
        "billing": billing,
        "saved": {
            "dir": dir.display().to_string(),
            "raw": raw.as_ref().map(|p| p.display().to_string()).ok(),
            "pages": files,
        },
        "note": "逐页文本在 `pages[].file`。⚠️ 别整份贴进回复（可能含身份证号 / 手机号）——按需要 grep 其中几页",
    });

    // 页太多时信封只列前 20 页（每页都列会把上下文吃掉，而 agent 要的是「去哪读」）
    if page_count > MAX_PAGES_IN_ENVELOPE {
        env["saved"]["pages_truncated"] = json!(format!(
            "只列了前 {MAX_PAGES_IN_ENVELOPE} 页，其余见 saved.dir"
        ));
    }
    if page_count == 0 {
        // 不是错误（见文件头）：明确说「这份里没文字」，否则 agent 会重试
        env["note"] = json!(
            "这份文件没识别出文字（空白页 / 纯图形）。**不是失败** —— 重试不会有不同结果，且可能再扣一次"
        );
    }
    if raw.is_err() {
        env["saved"]["raw"] = Value::Null;
        env["save_error"] =
            json!("原文没能落盘（磁盘 / 权限）—— 下面是内存里的结果，重跑才能再拿到原文");
    }

    env.to_string()
}

#[async_trait]
impl Tool for LegionOcrTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(legion_core::domain::ocr_tools::NAME)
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

        // 请求 + 落盘（几十页文本）都在阻塞线程里
        let out = tokio::task::spawn_blocking(move || match ocr_once(&api, &args) {
            Attempt::Ok(v) => render_ok(&v, &args, &data_root),
            Attempt::Failed(e) => {
                let (code, message, hint) = mc::explain(&e, &EP);
                err_envelope(code, message, hint)
            }
        })
        .await
        .map_err(|e| anyhow::anyhow!("文字识别任务 panic：{e}"))?;

        Ok(out)
    }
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
            LegionOcrTool::with_account(f.runtime.clone(), std::sync::Arc::clone(&f.account));
        serde_json::from_str(&tool.call(&args.to_string()).await.unwrap()).unwrap()
    }

    fn pdf_bytes() -> Vec<u8> {
        // 只要头对就够 —— 本工具的判据是 magic，不是真解 PDF
        b"%PDF-1.4\nfake\n".to_vec()
    }

    fn two_pages() -> String {
        serde_json::json!({
            "page_count": 2,
            "pages": [
                { "index": 0, "text": "第一页：甲方名称", "finish_reason": "stop" },
                { "index": 1, "text": "第二页：金额 100 元", "finish_reason": "stop" }
            ],
            "purpose": "text_recognition",
            "provider": "deepseek",
            "degraded": false,
            "billing": { "credits": 1, "balance": 40, "free": false, "reason": "" }
        })
        .to_string()
    }

    #[test]
    fn 逐页落盘_原文整份也落盘_且带计费() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![tk::Resp::json(200, two_pages())]);
            let p = tk::write(f.dir.path(), "doc.pdf", &pdf_bytes());

            let out = call(&f, &serde_json::json!({ "path": p.display().to_string() })).await;
            assert_eq!(out["page_count"], 2, "{out}");

            // ① 每页一个文件，内容与回包一致
            let pages = out["saved"]["pages"].as_array().expect("没给 pages");
            assert_eq!(pages.len(), 2);
            let f0 = std::path::PathBuf::from(pages[0]["file"].as_str().unwrap());
            assert_eq!(std::fs::read_to_string(&f0).unwrap(), "第一页：甲方名称");
            assert!(pages[0]["head"].as_str().unwrap().contains("第一页"));

            // ② 原文整份（无损，含我们没抽的字段）
            let raw = std::path::PathBuf::from(out["saved"]["raw"].as_str().unwrap());
            let raw_v: Value =
                serde_json::from_str(&std::fs::read_to_string(&raw).unwrap()).unwrap();
            assert_eq!(raw_v["page_count"], 2);

            // ③ 计费与「别整份贴」那句都在
            assert!(out["billing"].as_str().unwrap().contains("本次消耗 1 积分"));
            assert!(out["note"].as_str().unwrap().contains("别整份贴"));

            // ④ 请求形状：file + purpose 两个字段，purpose 是纯文本字段
            let reqs = f.fake.biz();
            assert_eq!(reqs.len(), 1);
            assert!(reqs[0].path.ends_with("/v1/ocr/recognize"));
            let body = String::from_utf8_lossy(reqs[0].body_bytes.as_ref().unwrap()).to_string();
            assert!(body.contains("name=\"file\""), "缺 file 字段");
            assert!(
                body.contains("Content-Type: application/pdf"),
                "文件类型没带上"
            );
            assert!(body.contains("name=\"purpose\""), "缺 purpose 字段");
            assert!(body.contains("text_recognition"));
            assert_eq!(reqs[0].timeout, Some(mc::OCR_TIMEOUT), "OCR 要 240 秒");
        });
    }

    #[test]
    fn 零页不是错误_并且说明重试没用() {
        let _g = gate();
        block_on(async {
            let body = serde_json::json!({
                "page_count": 0,
                "pages": [],
                "purpose": "text_recognition",
                "billing": { "credits": 0, "balance": 40, "free": true, "reason": "假成功不扣费" }
            })
            .to_string();
            let f = tk::fixture(vec![tk::Resp::json(200, body)]);
            let p = tk::write(f.dir.path(), "blank.png", b"\x89PNG\r\n\x1a\n....");
            let out = call(&f, &serde_json::json!({ "path": p.display().to_string() })).await;

            assert!(out.get("error").is_none(), "零页不该当错误：{out}");
            assert_eq!(out["page_count"], 0);
            assert!(out["note"].as_str().unwrap().contains("不是失败"), "{out}");
        });
    }

    #[test]
    fn 不是_pdf_也不是图片_本地挡住() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            let p = tk::write(f.dir.path(), "note.txt", "hello, 这不是图片".as_bytes());
            let out = call(&f, &serde_json::json!({ "path": p.display().to_string() })).await;
            assert_eq!(out["error"], "unsupported_format", "{out}");
            assert!(f.fake.biz().is_empty(), "本地挡住了就不该发请求");
        });
    }

    #[test]
    fn 超一百兆在本地挡住() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            // 不真写 100 MiB：用 sparse 文件（写长度靠 set_len）
            let p = f.dir.path().join("huge.pdf");
            let file = std::fs::File::create(&p).unwrap();
            file.set_len(mc::OCR_MAX_BYTES + 1).unwrap();
            drop(file);

            let out = call(&f, &serde_json::json!({ "path": p.display().to_string() })).await;
            assert_eq!(out["error"], "too_large", "{out}");
            assert!(f.fake.biz().is_empty());
        });
    }

    #[test]
    fn 非法_purpose_本地挡住() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture(vec![]);
            let p = tk::write(f.dir.path(), "a.pdf", &pdf_bytes());
            let out = call(
                &f,
                &serde_json::json!({ "path": p.display().to_string(), "purpose": "translate" }),
            )
            .await;
            assert_eq!(out["error"], "bad_arguments", "{out}");
            assert!(f.fake.biz().is_empty());
        });
    }

    /// ⭐ 2026-12-28 煊拍板取消单轮次数上限 —— 这条是**正向**断言：连识 12 次全都放行。
    ///
    /// 任何人再塞一个 ≤12 的单轮闸，这条立刻红。
    #[test]
    fn 没有单轮上限_连识_12_次都放行() {
        let _g = gate();
        block_on(async {
            let f = tk::fixture((0..12).map(|_| tk::Resp::json(200, two_pages())).collect());
            let p = tk::write(f.dir.path(), "doc.pdf", &pdf_bytes());
            let args = serde_json::json!({ "path": p.display().to_string() });

            for i in 0..12 {
                let out = call(&f, &args).await;
                assert!(
                    out["error"].is_null(),
                    "第 {} 次该成功（没有单轮上限）：{out}",
                    i + 1
                );
                assert_eq!(out["page_count"], 2, "第 {} 次该拿到页数：{out}", i + 1);
            }
            assert_eq!(f.fake.biz().len(), 12, "12 次都该真发出去 —— 没有单轮闸");
        });
    }
}
