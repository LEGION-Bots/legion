//! `legion_vision` 的**执行体** —— 给 agent 一双眼睛（issue #194）。
//!
//! # 它做什么
//!
//! 读本地图片 → 缩放成 `data:` URL → **回流**进模型视野。
//!
//! # ⚠️ 它**不做什么**（这是本文件最重要的部分）
//!
//! ## ① 不「描述图片」
//!
//! 老做法是「调一个视觉模型把图变成文字，再把文字给主模型」。那是**二次转述**，
//! 信息必然损失 —— 而且白白多花一次钱。
//!
//! 现在是**亲看**：图原样回流进主模型上下文，它自己看。
//!
//! ## ② 不做「模型能力检查」（煊 2026-11-05 拍板）
//!
//! > 发过去等于你自己看 —— 看不看得见，你自己知道。
//!
//! 我原来想探测（发一张测试图问颜色，答对 = 支持）。但那个方案有个致命缺陷：
//!
//! **探测成功 ≠ 这次能看见。** 网络抖动 / 图太大被拒 / 模型临时降级 ——
//! 探测一个都测不出来。它给的是**会过期的保证**。
//!
//! ⇒ 改成在 [`Reflow::text`] 里写一句「看不到就说」，零成本、位置正确。
//!
//! ## ③ 不把 base64 塞进 `call` 的返回
//!
//! `call` 的返回会变成 **tool result 消息**，进 messages、进 raw 表。
//! 一张 512 PNG 的 base64 几十 KB —— 塞进去就是每轮都重发一遍。
//!
//! ⇒ `call` 只返回**元信息**（尺寸、是否缩放），图走 `reflow` 那条独立通道。

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use ides_core::tool::{Reflow, Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::vision::{clamp_max_side, encode_image, EncodedImage};

use crate::tools::platform_spec;

/// 「把一张本地图读成 data URL」这个动作 —— 默认是 [`encode_image`]。
///
/// # ⚠️ 为什么留一个注入点
///
/// `encode_image` 会真的读文件、解码、缩放。端到端测试里如果要验「reflow 到底
/// 送出去什么」，用真文件就得在磁盘上造图；注入之后可以精确控制送出的内容，
/// **而参数解析 / reflow 拼装 / 错误传播全都还是真的**。
type Encoder = Arc<dyn Fn(&Path, u32) -> Result<EncodedImage, String> + Send + Sync>;

/// `legion_vision` 的执行体。
pub struct LegionVisionTool {
    encoder: Encoder,
}

impl LegionVisionTool {
    /// 生产用：调真的 [`encode_image`]。
    pub fn new() -> Self {
        Self {
            encoder: Arc::new(|path, max_side| {
                encode_image(path, max_side).map_err(|e| e.to_string())
            }),
        }
    }

    /// 测试用：注入假的编码器（不碰磁盘）。
    #[cfg(test)]
    fn with_encoder(f: Encoder) -> Self {
        Self { encoder: f }
    }
}

impl Default for LegionVisionTool {
    fn default() -> Self {
        Self::new()
    }
}

/// 解析出来的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
struct VisionArgs {
    paths: Vec<String>,
    prompt: Option<String>,
    max_side: Option<u32>,
}

/// 解析参数。**缺 path 是使用错误，不是系统错误** —— 返回人话让 agent 自己修。
fn parse_args(arguments: &str) -> Result<VisionArgs, String> {
    let v: Value = serde_json::from_str(arguments)
        .map_err(|e| format!("参数不是合法 JSON：{e}（收到的原文：{arguments}）"))?;

    let paths: Vec<String> = match v.get("image_path") {
        // 也收单数字符串 —— 模型有时会传 `"image_path": "a.png"` 而不是数组。
        // ⚠️ 宽进严出：**吃进来能兼容，但语义只认一种**（多图数组）。
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("image_path 里有非字符串元素：{x}"))
            })
            .collect::<Result<_, _>>()?,
        Some(other) => return Err(format!("image_path 必须是字符串数组，收到的是：{other}")),
        None => return Err("缺 image_path（本地图片绝对路径，一张或多张）".to_string()),
    };

    if paths.is_empty() {
        return Err("image_path 是空的 —— 至少给一张图".to_string());
    }

    let prompt = v
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::to_string)
        // 空串等于没传 —— 别让它变成「跟图一起发一句空话」。
        .filter(|s| !s.trim().is_empty());

    let max_side = v.get("max_side").and_then(Value::as_u64).map(|n| n as u32);

    Ok(VisionArgs {
        paths,
        prompt,
        max_side,
    })
}

/// 失败信封 —— 跟别的平台工具同一个形状（`error` / `message` / `hint` / `changed`）。
fn err_envelope(code: &str, message: impl Into<String>, hint: impl Into<String>) -> String {
    json!({
        "error": code,
        "message": message.into(),
        "hint": hint.into(),
        "changed": [],
    })
    .to_string()
}

#[async_trait]
impl Tool for LegionVisionTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_vision")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = match parse_args(arguments) {
            Ok(a) => a,
            Err(msg) => {
                return Ok(err_envelope(
                    "bad_arguments",
                    msg,
                    "例如 {\"image_path\":[\"/tmp/a.png\"],\"prompt\":\"这图里有什么\"}",
                ))
            }
        };

        let max_side = clamp_max_side(args.max_side);

        // ⭐ 这里**要把每张图都编码一遍**，但**不是**为了拿 data URL
        //    （那个由 reflow 再算），而是为了：
        //    ① 在 call 阶段就把「文件不存在 / 格式不支持 / 太大」这些错报出去
        //       —— 报在这儿，agent 能当场改；报在 reflow 里，它就再也看不到了。
        //    ② 拿到真实尺寸，写进返回文本（agent 据此判断要不要调大 max_side）。
        //
        // ⚠️ 代价是编码两次（call 一次、reflow 一次）。取舍理由：
        //    512 缩放是毫秒级，而**无状态**换来的是「不会因为缓存 bug 产生
        //    诡异行为」。真慢到有感知再优化，别提前造缓存。
        let mut summaries = Vec::with_capacity(args.paths.len());
        for p in &args.paths {
            match (self.encoder)(Path::new(p), max_side) {
                Ok(img) => summaries.push(format!("{p} — {}", img.summary())),
                Err(msg) => {
                    return Ok(err_envelope(
                        "image_unreadable",
                        format!("读不了这张图：{msg}"),
                        "确认路径存在、且格式是 PNG/JPEG/GIF/WebP 之一。",
                    ))
                }
            }
        }

        Ok(json!({
            "ok": true,
            "images": summaries,
            "max_side": max_side,
            "note": "图片已送到你的视野 —— 下一轮消息里你会直接看到它（不是文字描述）。",
            "changed": [],
        })
        .to_string())
    }

    /// ⭐ **亲看回流**：把图塞回模型的眼睛。
    ///
    /// 这就是整个工具的实质 —— [`call`] 只是校验，真正「让 agent 看见」在这里。
    async fn reflow(&self, arguments: &str, _output: &str) -> Option<Reflow> {
        let args = parse_args(arguments).ok()?;
        let max_side = clamp_max_side(args.max_side);

        let mut images = Vec::with_capacity(args.paths.len());
        for p in &args.paths {
            match (self.encoder)(Path::new(p), max_side) {
                Ok(img) => images.push(img.data_url),
                Err(e) => {
                    // ⚠️ 单张失败不阻断其余的（多图对比时，缺一张还有信息量）。
                    //    但**不能静默** —— 记一条日志，而且 call 那边已经逐张校验过，
                    //    所以走到这里基本只有「call 之后文件被删了」这一种可能。
                    tracing::warn!(
                        target: "legion::vision",
                        path = %p,
                        error = %e,
                        "vision 回流时读图失败（call 阶段是好的，文件中途没了？）"
                    );
                }
            }
        }

        if images.is_empty() {
            return None;
        }

        // ⭐⭐ 那句话写在这儿 —— 位置就在图的**正前方**。
        //
        // `Message::user_with_images` 先 push `Part::Text` 再 push `Part::Image`，
        // 所以模型看到的顺序是：这段说明 → 图片。
        //
        // 为什么不是「工具层检查模型能力」：见本文件开头的 ②。简单说 ——
        // 探测给的是会过期的保证，而这句话是零成本的、每次都在的。
        let prompt = args
            .prompt
            .unwrap_or_else(|| "描述这张图的内容。".to_string());

        let text = if images.len() > 1 {
            format!(
                "{prompt}\n\n（这是 {} 张图，可以互相对比。\
                 如果你看不到它们，直接说明你的主模型不支持图像理解，不要猜内容。）",
                images.len()
            )
        } else {
            format!(
                "{prompt}\n\n（这是用户给你的图片。\
                 如果你看不到它，直接说明你的主模型不支持图像理解，不要猜内容。）"
            )
        };

        Some(Reflow { text, images })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::vision::ImageFormat;

    fn fake_image(w: u32, h: u32) -> EncodedImage {
        EncodedImage {
            data_url: format!("data:image/png;base64,FAKE{w}x{h}"),
            orig_width: w,
            orig_height: h,
            width: w,
            height: h,
            format: ImageFormat::Png,
            encoded_chars: 16,
        }
    }

    /// 造一个「不管传什么都返回同一张假图」的工具。
    fn tool_returning(img: EncodedImage) -> LegionVisionTool {
        LegionVisionTool::with_encoder(Arc::new(move |_p, _m| Ok(img.clone())))
    }

    fn tool_failing(msg: &'static str) -> LegionVisionTool {
        LegionVisionTool::with_encoder(Arc::new(move |_p, _m| Err(msg.to_string())))
    }

    // ---------- 参数解析 ----------

    #[test]
    fn parses_multi_image_array() {
        let a = parse_args(r#"{"image_path":["/a.png","/b.png"]}"#).unwrap();
        assert_eq!(a.paths, vec!["/a.png", "/b.png"]);
        assert_eq!(a.prompt, None);
        assert_eq!(a.max_side, None);
    }

    /// 模型有时传单数字符串而不是数组 —— **吃进来能兼容**。
    #[test]
    fn accepts_single_string_as_one_image() {
        let a = parse_args(r#"{"image_path":"/a.png"}"#).unwrap();
        assert_eq!(a.paths, vec!["/a.png"]);
    }

    #[test]
    fn rejects_empty_array() {
        let e = parse_args(r#"{"image_path":[]}"#).unwrap_err();
        assert!(e.contains("空"), "{e}");
    }

    #[test]
    fn rejects_missing_path() {
        let e = parse_args(r#"{"prompt":"看这个"}"#).unwrap_err();
        assert!(e.contains("缺 image_path"), "{e}");
    }

    #[test]
    fn rejects_non_string_elements() {
        let e = parse_args(r#"{"image_path":[123]}"#).unwrap_err();
        assert!(e.contains("非字符串"), "{e}");
    }

    /// 空白 prompt 等于没传 —— 不能让模型收到一句空话。
    #[test]
    fn whitespace_prompt_becomes_none() {
        let a = parse_args(r#"{"image_path":["/a.png"],"prompt":"   "}"#).unwrap();
        assert_eq!(a.prompt, None);
    }

    // ---------- call ----------

    #[tokio::test]
    async fn call_reports_dimensions_not_base64() {
        let t = tool_returning(fake_image(512, 384));
        let out = t.call(r#"{"image_path":["/a.png"]}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();

        assert_eq!(v["ok"], true);
        assert!(
            v["images"][0].as_str().unwrap().contains("512×384"),
            "要报告尺寸：{out}"
        );
        // ⭐ 核心：base64 **不能**出现在 tool result 里（那会进 messages 和 raw）
        assert!(
            !out.contains("base64,"),
            "data URL 泄漏进了 tool result —— 每轮都会重发一遍：{out}"
        );
    }

    #[tokio::test]
    async fn call_reports_read_failure_as_envelope() {
        let t = tool_failing("图片不存在或不是文件：/nope.png");
        let out = t.call(r#"{"image_path":["/nope.png"]}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();

        assert_eq!(v["error"], "image_unreadable");
        assert!(
            v["message"].as_str().unwrap().contains("/nope.png"),
            "要带路径：{out}"
        );
        assert!(
            v["hint"].as_str().unwrap().contains("PNG"),
            "要告诉怎么修：{out}"
        );
    }

    #[tokio::test]
    async fn call_reports_bad_arguments_as_envelope() {
        let t = tool_returning(fake_image(1, 1));
        let out = t.call("not json at all").await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"], "bad_arguments");
    }

    /// call 阶段就把错报出去 —— 否则 agent 永远看不到（reflow 的返回没人读）。
    #[tokio::test]
    async fn call_fails_before_reflow_if_any_image_is_bad() {
        let t = tool_failing("不支持的图片格式 BMP");
        let out = t.call(r#"{"image_path":["/x.bmp"]}"#).await.unwrap();
        assert!(out.contains("BMP"), "格式错误必须在 call 阶段报出来：{out}");
    }

    // ---------- reflow ----------

    #[tokio::test]
    async fn reflow_returns_data_urls() {
        let t = tool_returning(fake_image(100, 100));
        let r = t
            .reflow(r#"{"image_path":["/a.png"]}"#, "ignored")
            .await
            .expect("应该回流");

        assert_eq!(r.images.len(), 1);
        assert!(r.images[0].starts_with("data:image/png;base64,"));
    }

    /// ⭐ 多图：一次回流多张（对比场景）。
    #[tokio::test]
    async fn reflow_carries_multiple_images() {
        let t = tool_returning(fake_image(64, 64));
        let r = t
            .reflow(r#"{"image_path":["/a.png","/b.png","/c.png"]}"#, "")
            .await
            .expect("应该回流");

        assert_eq!(r.images.len(), 3, "三张图都要回流");
    }

    /// ⭐⭐ **「看不到就说」那句话必须在** —— 这是能力的唯一保险。
    #[tokio::test]
    async fn reflow_text_tells_model_to_say_when_it_cannot_see() {
        let t = tool_returning(fake_image(10, 10));

        let one = t.reflow(r#"{"image_path":["/a.png"]}"#, "").await.unwrap();
        assert!(
            one.text.contains("看不到"),
            "单图必须带「看不到就说」：{}",
            one.text
        );

        let many = t
            .reflow(r#"{"image_path":["/a.png","/b.png"]}"#, "")
            .await
            .unwrap();
        assert!(many.text.contains("看不到"), "多图也要带：{}", many.text);
        assert!(many.text.contains("2 张"), "多图要说清张数：{}", many.text);
    }

    #[tokio::test]
    async fn reflow_uses_custom_prompt() {
        let t = tool_returning(fake_image(10, 10));
        let r = t
            .reflow(
                r#"{"image_path":["/a.png"],"prompt":"这张图里有几个按钮？"}"#,
                "",
            )
            .await
            .unwrap();
        assert!(r.text.starts_with("这张图里有几个按钮？"), "{}", r.text);
    }

    /// 全部失败 ⇒ `None`（没有图就没有回流，别插一条只有文字的空消息）。
    #[tokio::test]
    async fn reflow_returns_none_when_all_images_fail() {
        let t = tool_failing("boom");
        assert!(t.reflow(r#"{"image_path":["/a.png"]}"#, "").await.is_none());
    }

    #[tokio::test]
    async fn reflow_returns_none_on_bad_arguments() {
        let t = tool_returning(fake_image(1, 1));
        assert!(t.reflow("garbage", "").await.is_none());
    }

    /// 任何 `max_side` 都不会让 reflow 崩 —— 护栏在 core 那边。
    #[tokio::test]
    async fn reflow_survives_extreme_max_side() {
        let t = tool_returning(fake_image(10, 10));
        for ms in ["0", "1", "999999"] {
            let args = format!(r#"{{"image_path":["/a.png"],"max_side":{ms}}}"#);
            assert!(t.reflow(&args, "").await.is_some(), "max_side={ms} 崩了");
        }
    }
}
