//! 探针：用**产品将要用的同一个 image crate 路径**量 WebP lossless 的真实压缩率。
//!
//! ⚠️ 这是探针，不是产品代码。跑完删除。
//!
//! 为什么不能拿 PIL 的数字：`image` 0.25 用的是 `image-webp` 的纯 Rust lossless 编码器，
//! 跟 libwebp（PIL 底层）是**两个不同实现**，压缩率和耗时都可能不同。
//! 实验对象必须与被验对象严格对应。
//!
//! 自证：
//!   1. 样本数 < 400 直接 panic（探针看不见东西时不许打印「省了 0」）
//!   2. 每张解码后校验 PNG magic
//!   3. **lossless 的定义要验**：编码后解回来，像素必须逐字节相同。不同就不是 lossless。
//!
//! 用法：cargo run --release --example webp_probe -- <db 路径>

use std::time::Instant;

fn main() {
    let db_path = std::env::args().nth(1).expect("用法: webp_probe <db 路径>");

    let conn = rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .expect("打开库失败");

    let mut stmt = conn
        .prepare(
            "SELECT seq, parts FROM chat_message \
             WHERE role='user' AND parts LIKE '%\"image\"%' ORDER BY seq",
        )
        .expect("prepare 失败");

    let rows: Vec<(i64, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query 失败")
        .filter_map(|x| x.ok())
        .collect();

    println!("消息行 = {}", rows.len());

    // 从 parts JSON 里抠 data URL。parts 是 [{"type":"image","url":"data:image/png;base64,..."}]
    const MARK: &str = "\"url\":\"data:image/png;base64,";
    let mut samples: Vec<(i64, Vec<u8>)> = Vec::new();
    let mut skipped_other_mime = 0usize;
    for (seq, parts) in &rows {
        let Some(parts) = parts else { continue };
        let mut rest = parts.as_str();
        while let Some(p) = rest.find(MARK) {
            let start = p + MARK.len();
            rest = &rest[start..];
            let end = match rest.find('"') {
                Some(e) => e,
                None => break,
            };
            let b64 = &rest[..end];
            // 已经是 webp 的样本会被下面的 LIKE 过滤掉一部分，这里再兜一层
            if let Ok(raw) = base64_decode(b64) {
                samples.push((*seq, raw));
            }
            rest = &rest[end..];
        }
        // 统计非 png 的图片（如果将来有 jpeg，得单独处理）
        if parts.contains("data:image/") && !parts.contains("data:image/png") {
            skipped_other_mime += 1;
        }
    }

    println!(
        "抓到 PNG 图片 = {}   跳过非 png 消息 = {}",
        samples.len(),
        skipped_other_mime
    );
    if samples.len() < 400 {
        panic!(
            "只抓到 {} 张（<400）—— 探针可能坏了，拒绝下结论",
            samples.len()
        );
    }

    let t0 = Instant::now();
    let mut tot_png: u64 = 0;
    let mut tot_webp: u64 = 0;
    let mut fail_decode = 0usize;
    let mut fail_encode = 0usize;
    let mut bad_magic = 0usize;
    let mut bigger = 0usize;
    let mut pixel_mismatch = 0usize;
    let mut pixel_checked = 0usize;
    let mut worst_ratio = (1.0f64, 0i64); // (webp/png, seq)
    let mut encode_time = std::time::Duration::ZERO;

    for (seq, raw) in &samples {
        if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
            bad_magic += 1;
            continue;
        }
        tot_png += raw.len() as u64;

        let img = match image::load_from_memory_with_format(raw, image::ImageFormat::Png) {
            Ok(i) => i,
            Err(_) => {
                fail_decode += 1;
                continue;
            }
        };

        let et = Instant::now();
        let mut buf: Vec<u8> = Vec::new();
        let ok = img
            .write_to(
                &mut std::io::Cursor::new(&mut buf),
                image::ImageFormat::WebP,
            )
            .is_ok();
        encode_time += et.elapsed();
        if !ok || buf.is_empty() {
            fail_encode += 1;
            continue;
        }

        tot_webp += buf.len() as u64;
        if buf.len() > raw.len() {
            bigger += 1;
        }
        let ratio = buf.len() as f64 / raw.len() as f64;
        if ratio > worst_ratio.0 {
            worst_ratio = (ratio, *seq);
        }

        // lossless 的定义：解回来像素必须完全一样
        if let Ok(back) = image::load_from_memory_with_format(&buf, image::ImageFormat::WebP) {
            pixel_checked += 1;
            if back.to_rgba8().as_raw() != img.to_rgba8().as_raw() {
                pixel_mismatch += 1;
            }
        } else {
            pixel_mismatch += 1; // 解不回来也算失败
        }
    }

    let elapsed = t0.elapsed();
    let mib = |n: u64| n as f64 / 1048576.0;
    let saved = tot_png - tot_webp;
    let pct = saved as f64 / tot_png as f64 * 100.0;

    println!("\n===== image crate WebP lossless 实测 =====");
    println!(
        "样本 {} 张   总耗时 {:.1} 秒",
        samples.len(),
        elapsed.as_secs_f64()
    );
    println!("原 PNG        {:>10.2} MiB", mib(tot_png));
    println!("WebP lossless {:>10.2} MiB", mib(tot_webp));
    println!("省            {:>10.2} MiB  ({:.1}%)", mib(saved), pct);
    println!(
        "\n只算编码耗时 {:.1} 秒（每张 {:.0} ms）",
        encode_time.as_secs_f64(),
        encode_time.as_secs_f64() * 1000.0 / samples.len() as f64
    );
    println!("失败 decode={} encode={}", fail_decode, fail_encode);
    println!("PNG magic 不符 = {}", bad_magic);
    println!("转完反而变大 = {} 张", bigger);
    println!(
        "最差一张 seq={} 比率 {:.3}（>1 说明反而变大）",
        worst_ratio.1, worst_ratio.0
    );

    println!(
        "\n【lossless 自证】校验 {} 张，像素不同 = {}",
        pixel_checked, pixel_mismatch
    );
    if pixel_mismatch > 0 {
        panic!(
            "lossless 声称无损但 {} 张像素不同 —— 判据不成立",
            pixel_mismatch
        );
    }
    if fail_decode > 0 || fail_encode > 0 || bad_magic > 0 {
        panic!("有失败样本，上面的比率不可信");
    }
    println!("\n结论成立：无损，省 {:.1}%", pct);
}

fn base64_decode(s: &str) -> Result<Vec<u8>, ()> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.decode(s).map_err(|_| ())
}
