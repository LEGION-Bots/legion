//! 探针：找出**确定会让 WebP lossless 比 PNG 大**的构造。
//!
//! 为什么需要：`shrink_parts` 里有一条「转完变大就原样留着」的判据，
//! 写测试时必须拿一个**真正会变大**的输入去喂它。
//! 如果测试里写 `if st.images_skipped_bigger == 1 { ... }`，那这条测试
//! 改不改代码都是绿的 —— 零分辨力。
//!
//! 用法：cargo run --release --example webp_probe -- --find-grow

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn enc_png(img: &DynamicImage) -> Vec<u8> {
    let mut b = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut b), ImageFormat::Png)
        .unwrap();
    b
}

fn enc_webp(img: &DynamicImage) -> Vec<u8> {
    let mut b = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut b), ImageFormat::WebP)
        .unwrap();
    b
}

fn mk<F: FnMut(u32, u32) -> Rgba<u8>>(w: u32, h: u32, mut f: F) -> DynamicImage {
    let mut img = RgbaImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = f(x, y);
    }
    DynamicImage::ImageRgba8(img)
}

fn main() {
    let mut rng: u64 = 0x2545F491_4F6CDD1D;
    let next = || {
        // xorshift64*
        rng ^= rng >> 12;
        rng ^= rng << 25;
        rng ^= rng >> 27;
        rng.wrapping_mul(0x2545F491_4F6CDD1D)
    };

    println!("{:<28} {:>10} {:>10} {:>8}", "构造", "PNG", "WebP", "比值");
    println!("{}", "-".repeat(60));

    let cases: Vec<(&str, DynamicImage)> = vec![
        ("1x1 纯黑", mk(1, 1, |_, _| Rgba([0, 0, 0, 255]))),
        ("2x2 纯黑", mk(2, 2, |_, _| Rgba([0, 0, 0, 255]))),
        ("8x8 纯黑", mk(8, 8, |_, _| Rgba([0, 0, 0, 255]))),
        ("16x16 纯黑", mk(16, 16, |_, _| Rgba([0, 0, 0, 255]))),
        (
            "8x8 棋盘",
            mk(8, 8, |x, y| {
                if (x + y) % 2 == 0 {
                    Rgba([0, 0, 0, 255])
                } else {
                    Rgba([255, 255, 255, 255])
                }
            }),
        ),
        (
            "16x16 棋盘",
            mk(16, 16, |x, y| {
                if (x + y) % 2 == 0 {
                    Rgba([0, 0, 0, 255])
                } else {
                    Rgba([255, 255, 255, 255])
                }
            }),
        ),
        (
            "32x32 棋盘",
            mk(32, 32, |x, y| {
                if (x + y) % 2 == 0 {
                    Rgba([0, 0, 0, 255])
                } else {
                    Rgba([255, 255, 255, 255])
                }
            }),
        ),
    ];

    let mut found: Vec<(String, usize, usize)> = Vec::new();

    for (name, img) in &cases {
        let p = enc_png(img);
        let w = enc_webp(img);
        println!(
            "{:<28} {:>10} {:>10} {:>8.3}",
            name,
            p.len(),
            w.len(),
            w.len() as f64 / p.len() as f64
        );
        if w.len() >= p.len() {
            found.push((name.to_string(), p.len(), w.len()));
        }
    }

    // 随机噪声：deflate 压不动，WebP 的预测器同样压不动
    for side in [8u32, 16, 32, 64] {
        let mut seed = 12345u64;
        let mut s = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let img = mk(side, side, |_, _| {
            let v = s();
            Rgba([v as u8, (v >> 8) as u8, (v >> 16) as u8, 255])
        });
        let p = enc_png(&img);
        let w = enc_webp(&img);
        let name = format!("{side}x{side} 随机噪声");
        println!(
            "{:<28} {:>10} {:>10} {:>8.3}",
            name,
            p.len(),
            w.len(),
            w.len() as f64 / p.len() as f64
        );
        if w.len() >= p.len() {
            found.push((name, p.len(), w.len()));
        }
    }

    // ── 灰度 / RGB 单通道：PNG 能 1 byte/像素，WebP lossless 至少 RGB ──
    for side in [32u32, 64, 128] {
        let mut seed = 999u64;
        let mut s = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut luma = image::GrayImage::new(side, side);
        for p in luma.pixels_mut() {
            *p = image::Luma([s() as u8]);
        }
        let img = DynamicImage::ImageLuma8(luma);
        let p = enc_png(&img);
        let w = enc_webp(&img);
        let name = format!("{side}x{side} 灰度噪声");
        println!(
            "{:<28} {:>10} {:>10} {:>8.3}",
            name,
            p.len(),
            w.len(),
            w.len() as f64 / p.len() as f64
        );
        if w.len() >= p.len() {
            found.push((name, p.len(), w.len()));
        }
    }

    for side in [32u32, 64] {
        let mut seed = 777u64;
        let mut s = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut rgb = image::RgbImage::new(side, side);
        for p in rgb.pixels_mut() {
            let v = s();
            *p = image::Rgb([v as u8, (v >> 8) as u8, (v >> 16) as u8]);
        }
        let img = DynamicImage::ImageRgb8(rgb);
        let p = enc_png(&img);
        let w = enc_webp(&img);
        let name = format!("{side}x{side} RGB噪声");
        println!(
            "{:<28} {:>10} {:>10} {:>8.3}",
            name,
            p.len(),
            w.len(),
            w.len() as f64 / p.len() as f64
        );
        if w.len() >= p.len() {
            found.push((name, p.len(), w.len()));
        }
    }
    let _ = next;

    println!("\n===== 确定会变大的构造 =====");
    if found.is_empty() {
        println!("一个都没有 —— 这条判据没法用「自然变大」来测，得改测法");
    } else {
        for (n, p, w) in &found {
            println!("{n}: PNG {p} → WebP {w}  ({:.3}x)", *w as f64 / *p as f64);
        }
    }
}
