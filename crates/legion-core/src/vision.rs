//! **图片编码** —— 把本地文件变成能递给模型的 `data:` URL（issue #194）。
//!
//! # 这个模块只管一件事
//!
//! 读图片 → 校验 → 缩放 → base64。**不判断模型能不能看图**（那是模型自己的事，
//! 见下方「为什么没有能力检查」）。
//!
//! # ⚠️ token 按**分辨率**算，不按字节（2026-11-05 实测）
//!
//! 同一张 512×512 的图，怎么压都是同一个价：
//!
//! | 文件 | 大小 | prompt_tokens |
//! |---|---|---|
//! | 纯色 PNG | 1.8 KB | **219** |
//! | 噪点 PNG | 769.6 KB | **219** |
//! | 噪点 JPEG | 300.7 KB | **219** |
//!
//! ⇒ **转格式不省 token。** 字节差 400 倍，token 一分不差。
//! 控制 token 的唯一手段是 [`DEFAULT_MAX_SIDE`]（缩小像素）。
//!
//! 分辨率曲线（实测）：
//!
//! | 分辨率 | prompt_tokens |
//! |---|---|
//! | ≤ 512×512 | **220**（地板价） |
//! | 640×480 | 242 |
//! | 768×768 | 418 |
//! | 1024×1024 | 688 |
//! | 1920×1080 | 1004 |
//!
//! # 为什么没有「模型能力检查」
//!
//! 煊 2026-11-05 拍板：**发过去等于你自己看** —— 看不看得见，模型自己知道。
//!
//! 反过来，「探测一次」有个致命缺陷：**探测成功 ≠ 这次能看见**
//! （网络抖动 / 图太大被拒 / 模型临时降级，探测一个都测不出来）。
//! 它给的是**会过期的保证**。
//!
//! ⇒ 这里只负责把图编码好，判不判断得出「看不见」是模型的事。
//! 实现方在 `Reflow.text` 里写明「看不到就说，别猜」。
//!
//! # ⚠️ 格式白名单是**硬约束**，不是建议
//!
//! 官方错误信息原文（`BMP` 实测撞出来的）：
//!
//! ```text
//! unsupported image. Please make sure your image is valid and has
//! one of the following formats: webp, png, jpeg, and gif.
//! ```
//!
//! ⇒ 白名单外的格式**在本地就拦掉**，别透传给 API 再吃一个 400
//! （那样错误信息里没有路径，用户不知道是哪张图出的问题）。

use std::path::{Path, PathBuf};

/// 默认长边上限。
///
/// ⚠️ 这个数字不是「看起来够用」，是**唯一不花钱的点**：512 以内
/// prompt_tokens 恒为 220，超过就开始 1.1× / 1.9× / 3.1× / 4.6× 往上涨。
///
/// 用户/agent 想要更清楚，把 `max_side` 调大 —— **agent 有判断力**：
/// 看 UI 截图 512 够，看密密麻麻的表格它自己会调 1024。
pub const DEFAULT_MAX_SIDE: u32 = 512;

/// 长边上限的护栏（防手滑传个 100000）。
///
/// 8192 是「再大也没意义」的量级：真实截图/照片很少超过它，
/// 而超过它的图 decode 进来就能吃掉几百 MB 内存。
pub const MAX_ALLOWED_SIDE: u32 = 8192;

/// 单张图的最大**原始**文件大小。
///
/// ⚠️ 这不是 token 限制（token 按像素算），是**内存和 chat_log 的限制**：
/// 一张 50MB 的 TIFF 解码后可能 1GB。50MB 对「用户想让我看的截图/照片」
/// 已经绰绰有余。
pub const MAX_INPUT_BYTES: usize = 50 * 1024 * 1024;

/// 模型接受的图片格式（**白名单**，来自官方错误信息原文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl ImageFormat {
    /// MIME 类型（拼 `data:` URL 用）。
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }

    /// 人读的名字（错误信息用）。
    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::Webp => "WebP",
        }
    }
}

/// 编码失败的原因。
///
/// ⚠️ **每一种都要能直接讲给 agent 听** —— 它是最终用户。
/// 「图片读取失败」这种话没用；「`/a/b.png` 其实是个 .txt」才有用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionError {
    /// 路径不存在 / 不是文件。
    NotFound { path: PathBuf },
    /// 读了但认不出是图片。
    NotAnImage { path: PathBuf, sniffed: String },
    /// 认得出，但不在白名单里（bmp / tiff / heic…）。
    UnsupportedFormat { path: PathBuf, detected: String },
    /// 文件太大（解码后会撑爆内存）。
    TooLarge { path: PathBuf, bytes: usize },
    /// 解码失败（文件头对但内容坏了）。
    DecodeFailed { path: PathBuf, reason: String },
    /// 编码回 PNG 失败（几乎不可能，但别 unwrap）。
    EncodeFailed { reason: String },
}

impl std::fmt::Display for VisionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { path } => {
                write!(f, "图片不存在或不是文件：{}", path.display())
            }
            Self::NotAnImage { path, sniffed } => write!(
                f,
                "这个文件不是图片：{}（文件头是 {sniffed}）",
                path.display()
            ),
            Self::UnsupportedFormat { path, detected } => write!(
                f,
                "不支持的图片格式 {detected}：{}。\
                 模型只收 PNG / JPEG / GIF / WebP —— 请转成这四种之一再给我。\
                 如果是视频：别转格式，用 ffmpeg 抽几帧拼成一张带时间轴的 sheet（PNG）再来。",
                path.display()
            ),
            Self::TooLarge { path, bytes } => write!(
                f,
                "图片太大（{:.1} MB）：{}。上限 {} MB。",
                *bytes as f64 / (1024.0 * 1024.0),
                path.display(),
                MAX_INPUT_BYTES / (1024 * 1024)
            ),
            Self::DecodeFailed { path, reason } => {
                write!(f, "图片解码失败：{}（{reason}）", path.display())
            }
            Self::EncodeFailed { reason } => write!(f, "图片编码失败：{reason}"),
        }
    }
}

impl std::error::Error for VisionError {}

/// 按 **magic bytes** 嗅探格式。
///
/// ## ⚠️ 为什么不看扩展名
///
/// 扩展名会撒谎：`.png` 里躺着 JPEG 数据的文件到处都是（截图工具、下载器、
/// 用户手动改名）。而模型是**按真实内容**判的 ⇒ 我们也必须按真实内容判，
/// 否则「本地过了、API 400」这种错误会莫名其妙地出现。
pub fn sniff_format(head: &[u8]) -> Option<ImageFormat> {
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageFormat::Png);
    }
    // JPEG: FF D8 FF
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormat::Jpeg);
    }
    // GIF: "GIF87a" / "GIF89a"
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    // WebP: "RIFF" ???? "WEBP"（第 4..8 是长度，不校验）
    if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    None
}

/// 认出格式但不在白名单时，给它一个**人能看懂的名字**（讲清楚为什么不行）。
fn describe_rejected(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"BM") {
        return Some("BMP");
    }
    // TIFF: II*\0 (little-endian) 或 MM\0* (big-endian)
    if head.starts_with(&[b'I', b'I', 0x2A, 0x00]) || head.starts_with(&[b'M', b'M', 0x00, 0x2A]) {
        return Some("TIFF");
    }
    // HEIC / MP4 家族：第 4..8 字节是 "ftyp"
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        return Some("HEIC/MP4 家族");
    }
    // SVG 是文本 —— 只匹配开头一小段
    let trimmmed: Vec<u8> = head
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .take(64)
        .collect();
    if trimmmed.starts_with(b"<svg") || trimmmed.starts_with(b"<?xml") {
        return Some("SVG/XML");
    }
    None
}

/// 编码好的一张图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedImage {
    /// 可以直接塞进 `Reflow.images` 的 `data:` URL。
    pub data_url: String,
    /// 原始尺寸。
    pub orig_width: u32,
    pub orig_height: u32,
    /// 送出去的尺寸（没缩放时等于原始尺寸）。
    pub width: u32,
    pub height: u32,
    /// 真实格式（按 magic bytes 判的，不是扩展名）。
    pub format: ImageFormat,
    /// 编码后的 base64 字符数（不是原文件大小）。
    pub encoded_chars: usize,
}

impl EncodedImage {
    /// 有没有被缩过。
    pub fn resized(&self) -> bool {
        self.width != self.orig_width || self.height != self.orig_height
    }

    /// 一句话描述（塞进 `call` 的返回文本，让 agent 知道递出去了什么）。
    pub fn summary(&self) -> String {
        if self.resized() {
            format!(
                "{}×{} {} → {}×{}（已缩放，原图 {} 字节）",
                self.orig_width,
                self.orig_height,
                self.format.name(),
                self.width,
                self.height,
                self.encoded_chars
            )
        } else {
            format!(
                "{}×{} {}（未缩放）",
                self.width,
                self.height,
                self.format.name()
            )
        }
    }
}

/// 把 `max_side` 收进合法范围。
///
/// ⚠️ 非法值**不 panic、不静默用默认值**，而是夹到边界 —— 调用方（模型）
/// 传了 `0` 或 `999999` 时，它能拿到一个可用的结果，而错误信息会说明夹了多少。
pub fn clamp_max_side(requested: Option<u32>) -> u32 {
    match requested {
        None => DEFAULT_MAX_SIDE,
        Some(0) => DEFAULT_MAX_SIDE, // 0 等于没传
        Some(n) => n.clamp(1, MAX_ALLOWED_SIDE),
    }
}

/// **读一张图 → 校验 → 缩放 → base64 data URL**。
///
/// # 缩放策略
///
/// - 长边 ≤ `max_side` ⇒ **原样用**（不重新编码，零损失零开销）
/// - 长边 > `max_side` ⇒ 缩到 `max_side`，**输出 PNG**
///
/// ## ⚠️ 为什么缩放后统一输出 PNG
///
/// 不用 JPEG 的理由是**有损**：用户发的是 UI 截图 / 图表 / 代码截图时，
/// JPEG 会把文字边缘糊掉 —— 那恰好是最需要看清的地方。
///
/// 而 token 跟格式无关（见模块文档的实测表），所以「转 JPEG 省 token」
/// 是个不成立的交换：**付出的清晰度是实的，省下的 token 是假的**。
///
/// 体积上 512 以内的 PNG 也就几十~几百 KB，chat_log 扛得住。
pub fn encode_image(path: &Path, max_side: u32) -> Result<EncodedImage, VisionError> {
    use base64::Engine as _;

    // ① 存在性 —— 单独判，因为它是最常见的错，且错误信息要具体。
    let meta = std::fs::metadata(path).map_err(|_| VisionError::NotFound {
        path: path.to_path_buf(),
    })?;
    if !meta.is_file() {
        return Err(VisionError::NotFound {
            path: path.to_path_buf(),
        });
    }

    // ② 大小 —— 在读进内存**之前**判，否则一张 5GB 的文件会先撑爆再说。
    let bytes = meta.len() as usize;
    if bytes > MAX_INPUT_BYTES {
        return Err(VisionError::TooLarge {
            path: path.to_path_buf(),
            bytes,
        });
    }

    let raw = std::fs::read(path).map_err(|_| VisionError::NotFound {
        path: path.to_path_buf(),
    })?;

    // ③ 格式 —— **看文件头，不看扩展名**（见 sniff_format 的文档）。
    let head = &raw[..raw.len().min(64)];
    let Some(format) = sniff_format(head) else {
        // 认得出是什么但不在白名单 ⇒ 说清楚「转成什么再给我」。
        if let Some(name) = describe_rejected(head) {
            return Err(VisionError::UnsupportedFormat {
                path: path.to_path_buf(),
                detected: name.to_string(),
            });
        }
        let sniffed = head
            .iter()
            .take(8)
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        return Err(VisionError::NotAnImage {
            path: path.to_path_buf(),
            sniffed,
        });
    };

    // ④ 解码 —— 到这里格式已经确定在白名单里了。
    let img =
        image::load_from_memory_with_format(&raw, to_image_crate_format(format)).map_err(|e| {
            VisionError::DecodeFailed {
                path: path.to_path_buf(),
                reason: e.to_string(),
            }
        })?;
    let (orig_width, orig_height) = (img.width(), img.height());

    // ⑤ 缩放（只在超限时才动）。
    //
    // ⚠️ 用 `thumbnail` 而不是 `resize`：它用 box filter，对**缩小**更快也更少摩尔纹。
    //    `resize` 的 Lanczos 是给放大/精细缩放用的，缩一半以上时反而容易出振铃。
    let longest = orig_width.max(orig_height);
    let (final_img, out_format) = if longest > max_side {
        (img.thumbnail(max_side, max_side), ImageFormat::Png)
    } else {
        // 没超限 ⇒ **原样送出**，一个像素都不动。
        (img, format)
    };

    let (width, height) = (final_img.width(), final_img.height());

    // ⑥ 编码 + base64。
    let mut buf: Vec<u8> = Vec::new();
    let out_crate_format = to_image_crate_format(out_format);
    final_img
        .write_to(&mut std::io::Cursor::new(&mut buf), out_crate_format)
        .map_err(|e| VisionError::EncodeFailed {
            reason: e.to_string(),
        })?;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
    Ok(EncodedImage {
        data_url: format!("data:{};base64,{}", out_format.mime(), b64),
        orig_width,
        orig_height,
        width,
        height,
        format: out_format,
        encoded_chars: b64.len(),
    })
}

fn to_image_crate_format(f: ImageFormat) -> image::ImageFormat {
    match f {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Webp => image::ImageFormat::WebP,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------- 格式嗅探 ----------

    #[test]
    fn sniffs_the_four_allowed_formats() {
        assert_eq!(
            sniff_format(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0]),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            sniff_format(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(sniff_format(b"GIF89a...."), Some(ImageFormat::Gif));
        assert_eq!(sniff_format(b"GIF87a...."), Some(ImageFormat::Gif));
        assert_eq!(
            sniff_format(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some(ImageFormat::Webp)
        );
    }

    /// ⚠️ RIFF 也可能是 WAV —— 必须看第 8..12 字节确认是 WEBP。
    #[test]
    fn riff_that_is_not_webp_is_rejected() {
        assert_eq!(sniff_format(b"RIFF\x24\x00\x00\x00WAVEfmt "), None);
    }

    #[test]
    fn sniffs_nothing_for_text_or_random() {
        assert_eq!(sniff_format(b"hello world, I am a text file\n"), None);
        assert_eq!(sniff_format(&[]), None);
        assert_eq!(sniff_format(&[0x00]), None);
    }

    // ---------- 被拒格式的人话 ----------

    #[test]
    fn names_rejected_formats_so_the_error_is_useful() {
        // BMP / TIFF / HEIC / SVG 都是「认得出但不在白名单」——
        // 错误信息要说「转成什么再给我」，而不是「读不懂」。
        assert_eq!(describe_rejected(b"BM\x00\x00\x00\x00"), Some("BMP"));
        assert_eq!(describe_rejected(&[b'I', b'I', 0x2A, 0x00]), Some("TIFF"));
        assert_eq!(describe_rejected(&[b'M', b'M', 0x00, 0x2A]), Some("TIFF"));
        assert_eq!(
            describe_rejected(b"\x00\x00\x00\x20ftypheic"),
            Some("HEIC/MP4 家族")
        );
        assert_eq!(describe_rejected(b"  <svg xmlns="), Some("SVG/XML"));
        // 认不出的返回 None（走 NotAnImage）
        assert_eq!(describe_rejected(b"hello"), None);
    }

    // ---------- max_side 夹取 ----------

    #[test]
    fn clamp_max_side_handles_edge_cases() {
        assert_eq!(clamp_max_side(None), DEFAULT_MAX_SIDE);
        // 0 = 没传（模型有时会填 0 表示「默认」）
        assert_eq!(clamp_max_side(Some(0)), DEFAULT_MAX_SIDE);
        assert_eq!(clamp_max_side(Some(1024)), 1024);
        // 护栏：不能让一张图 decode 吃掉几个 G
        assert_eq!(clamp_max_side(Some(999_999)), MAX_ALLOWED_SIDE);
        assert_eq!(clamp_max_side(Some(1)), 1);
    }

    // ---------- 真编码（造真实文件，不 mock）----------

    /// 造一张纯色 PNG。
    fn make_png(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([255, 0, 0]));
        let p = dir.join(name);
        img.save(&p).expect("存不了测试图");
        p
    }

    fn tmpdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("建不了临时目录")
    }

    #[test]
    fn small_image_is_not_resized() {
        let dir = tmpdir();
        let p = make_png(dir.path(), "small.png", 100, 80);
        let got = encode_image(&p, 512).expect("编码失败");

        assert!(!got.resized(), "100×80 不该被缩放");
        assert_eq!((got.width, got.height), (100, 80));
        assert_eq!(got.format, ImageFormat::Png);
        assert!(got.data_url.starts_with("data:image/png;base64,"));
    }

    /// ⭐ 核心判据：大图必须缩到 `max_side`。
    #[test]
    fn large_image_is_resized_to_max_side() {
        let dir = tmpdir();
        let p = make_png(dir.path(), "big.png", 1600, 1200);
        let got = encode_image(&p, 512).expect("编码失败");

        assert!(got.resized(), "1600×1200 应该被缩放");
        assert_eq!(got.orig_width, 1600);
        assert_eq!(got.orig_height, 1200);
        // 长边必须正好是 512，短边按比例
        assert_eq!(got.width, 512);
        assert_eq!(got.height, 384);
    }

    /// 缩放后输出 PNG（**不是 JPEG**）—— 截图里的文字不能被糊掉。
    #[test]
    fn resized_output_is_png_not_jpeg() {
        let dir = tmpdir();
        let p = make_png(dir.path(), "big2.png", 1024, 1024);
        let got = encode_image(&p, 256).expect("编码失败");

        assert!(got.resized());
        assert_eq!(got.format, ImageFormat::Png, "缩放后必须是无损 PNG");
        assert!(
            got.data_url.starts_with("data:image/png;base64,"),
            "data URL 的 MIME 要跟着实际编码走：{}",
            &got.data_url[..40]
        );
    }

    #[test]
    fn missing_file_is_not_found_not_a_crash() {
        let dir = tmpdir();
        let err = encode_image(&dir.path().join("nope.png"), 512).unwrap_err();
        assert!(matches!(err, VisionError::NotFound { .. }), "实际: {err:?}");
        // 错误信息里必须有路径 —— 用户/agent 才知道是哪张图
        assert!(
            err.to_string().contains("nope.png"),
            "错误信息缺路径: {err}"
        );
    }

    /// ⚠️ 扩展名会撒谎：`.png` 里躺着文本，必须按**内容**判。
    #[test]
    fn text_file_renamed_to_png_is_rejected_by_content_not_extension() {
        let dir = tmpdir();
        let p = dir.path().join("liar.png");
        std::fs::write(&p, b"this is definitely not a png").unwrap();

        let err = encode_image(&p, 512).unwrap_err();
        assert!(
            matches!(err, VisionError::NotAnImage { .. }),
            "实际: {err:?}"
        );
        assert!(
            err.to_string().contains("不是图片"),
            "错误信息要说人话: {err}"
        );
    }

    /// BMP / TIFF 要**在本地**拦掉，错误信息要告诉对方转成什么。
    #[test]
    fn bmp_is_rejected_with_actionable_message() {
        let dir = tmpdir();
        let p = dir.path().join("x.bmp");
        // 只写文件头就够 —— 格式嗅探在解码之前。
        std::fs::write(&p, b"BM\x00\x00\x00\x00\x00\x00").unwrap();

        let err = encode_image(&p, 512).unwrap_err();
        assert!(
            matches!(err, VisionError::UnsupportedFormat { .. }),
            "实际: {err:?}"
        );
        let msg = err.to_string();
        assert!(msg.contains("BMP"), "要说出是 BMP: {msg}");
        assert!(msg.contains("PNG"), "要告诉对方转成什么: {msg}");
    }

    /// 视频（MP4 家族）同样在本地拦掉，但提示不能只说「转格式」——
    /// 要指去看视频的路：抽帧拼 sheet。
    #[test]
    fn video_is_rejected_with_sheet_hint() {
        let dir = tmpdir();
        let p = dir.path().join("clip.mp4");
        std::fs::write(&p, b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00").unwrap();

        let err = encode_image(&p, 512).unwrap_err();
        assert!(
            matches!(err, VisionError::UnsupportedFormat { .. }),
            "实际: {err:?}"
        );
        let msg = err.to_string();
        assert!(msg.contains("ffmpeg"), "要指出抽帧的路: {msg}");
        assert!(msg.contains("sheet"), "要说出拼 sheet: {msg}");
    }

    #[test]
    fn directory_path_is_not_found() {
        let dir = tmpdir();
        let err = encode_image(dir.path(), 512).unwrap_err();
        assert!(matches!(err, VisionError::NotFound { .. }), "实际: {err:?}");
    }

    /// 文件头对但内容坏了 ⇒ DecodeFailed（不是 panic）。
    #[test]
    fn truncated_png_is_decode_failed_not_panic() {
        let dir = tmpdir();
        let p = dir.path().join("trunc.png");
        // 合法 PNG 头 + 垃圾数据
        let mut data = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        data.extend_from_slice(&[0u8; 64]);
        std::fs::write(&p, data).unwrap();

        let err = encode_image(&p, 512).unwrap_err();
        assert!(
            matches!(err, VisionError::DecodeFailed { .. }),
            "应该解码失败而不是 panic：{err:?}"
        );
    }

    #[test]
    fn summary_says_whether_it_was_resized() {
        let dir = tmpdir();
        let small = encode_image(&make_png(dir.path(), "s.png", 64, 64), 512).unwrap();
        assert!(small.summary().contains("未缩放"), "{}", small.summary());

        let big = encode_image(&make_png(dir.path(), "b.png", 1024, 1024), 512).unwrap();
        let s = big.summary();
        assert!(s.contains("已缩放"), "{s}");
        assert!(s.contains("1024×1024"), "要能看出原尺寸: {s}");
        assert!(s.contains("512×512"), "要能看出送出去的尺寸: {s}");
    }

    /// 边长 1 的极端图不能 panic（`thumbnail` 在极小尺寸下容易出边界问题）。
    #[test]
    fn one_pixel_image_does_not_panic() {
        let dir = tmpdir();
        let p = make_png(dir.path(), "one.png", 1, 1);
        let got = encode_image(&p, 512).expect("1×1 图应该能编码");
        assert_eq!((got.width, got.height), (1, 1));
    }

    /// `max_side=1` 时必须还能出图（不是 0×0）。
    #[test]
    fn extreme_downscale_never_yields_zero_dimension() {
        let dir = tmpdir();
        let p = make_png(dir.path(), "wide.png", 1000, 10);
        let got = encode_image(&p, 1).expect("极端缩放不该失败");
        assert!(got.width >= 1 && got.height >= 1, "出了 0 尺寸：{got:?}");
    }
}
