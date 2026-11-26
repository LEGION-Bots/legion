//! 探针：在**库的快照副本**上跑一次真实的 `shrink_images`，量真实效果。
//!
//! ⚠️ 这是探针，不是产品代码。
//! ⚠️ **只能对着副本跑**，不要对着活库跑 —— 这个 example 会真写库。
//!
//! 判据（不看文件大小：UPDATE 之后页面进 freelist，文件不会自己变小）：
//!   1. parts 总字节必须下降
//!   2. 图片总数必须守恒（转换不是删除）
//!   3. 第二遍必须 0 改动（幂等）
//!   4. 抽几张解码，像素必须跟原图一致（无损）
//!
//! 用法：cargo run --release --example shrink_db -- <副本.db 路径> [--expect-off]
//!
//! ⚠️ `--expect-off` 是**独立期望**，不能省。
//!    没有它这个探针就没有分辨力：开关坏掉（恒为开）时，
//!    设了 `LEGION_IMAGE_WEBP=0` 也照样走转换分支、照样全 PASS ——
//!    **测不出来的东西等于没测**。带上它之后：
//!    `--expect-off` + 真转换了 ⇒ FAIL + 退出码 1。

use legion_core::chat_log;
use legion_core::db::Db;

/// 从 parts JSON 里按出现顺序抽出所有 data URL。
///
/// ⚠️ 不能只 `.contains("data:image/webp")` —— 一条消息里可能有**多张**图，
/// 那样比的是“存在性”，不是“这一张还是那一张”。
fn image_urls(parts: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = parts;
    while let Some(i) = rest.find("data:image/") {
        let s = &rest[i..];
        let end = s.find('"').unwrap_or(s.len());
        out.push(s[..end].to_string());
        rest = &s[end..];
    }
    out
}

/// 解成 (宽, 高, RGBA)。**解不开返回 None** ——
/// 探针必须能区分「解不开」和「像素相同」，否则坏数据会伪装成无损。
fn decode_rgba(url: &str) -> Option<(u32, u32, Vec<u8>)> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let i = url.find(";base64,")?;
    let raw = STANDARD.decode(&url[i + ";base64,".len()..]).ok()?;
    let img = image::load_from_memory(&raw).ok()?;
    let rgba = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.as_raw().clone()))
}

fn stat(db: &Db) -> (i64, i64, i64, i64) {
    // (消息行数, parts 总字节, png 图数, webp 图数)
    db.with(|c| {
        let rows: i64 = c.query_row(
            "SELECT COUNT(*) FROM chat_message WHERE parts LIKE '%\"image\"%'",
            [],
            |r| r.get(0),
        )?;
        let bytes: i64 = c.query_row(
            "SELECT COALESCE(SUM(LENGTH(CAST(parts AS BLOB))), 0) FROM chat_message",
            [],
            |r| r.get(0),
        )?;
        let png: i64 = c.query_row(
            "SELECT COUNT(*) FROM chat_message WHERE parts LIKE '%data:image/png;base64,%'",
            [],
            |r| r.get(0),
        )?;
        let webp: i64 = c.query_row(
            "SELECT COUNT(*) FROM chat_message WHERE parts LIKE '%data:image/webp;base64,%'",
            [],
            |r| r.get(0),
        )?;
        Ok((rows, bytes, png, webp))
    })
    .expect("查统计失败")
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("用法: shrink_db <副本.db> [--expect-off]");
    // 期望开关是关的 —— 由**调用方**声明，不由被测函数自己判断（否则就是自己给自己打分）
    let expect_off = std::env::args().any(|a| a == "--expect-off");
    let p = std::path::Path::new(&path);
    if !p.exists() {
        panic!("{path} 不存在");
    }

    let db = Db::open(p).expect("打开库失败");

    let (rows0, bytes0, png0, webp0) = stat(&db);
    println!("===== 跑前 =====");
    println!("  带图消息 {rows0} 条   parts 总字节 {bytes0}");
    println!("  png 消息 {png0} 条   webp 消息 {webp0} 条");
    if rows0 == 0 {
        panic!("一张图都没有 —— 探针可能坏了，拒绝下结论");
    }
    if png0 == 0 {
        panic!("没有 png 可转 —— 探针可能坏了");
    }

    // 抽样：跑前存下 8 条的 (turn_seq, seq, parts)，跑完逐条**真解码**比对像素。
    //
    // ⚠️ 必须按 (turn_seq, seq) 取 —— seq 只是轮内序号，单列不唯一
    // ⚠️ 2026-11-26 修正：原来只抽 1 条、且**从头到尾没解码**，
    //    末了拿 `!was_png || now_webp || now_png`（恒真）当“像素守恒”报 PASS。
    //    那不是自证无损，那条判据红不了。现在改成真解码逐字节比。
    let samples: Vec<(i64, i64, String)> = db
        .with(|c| {
            let mut st = c.prepare(
                "SELECT turn_seq, seq, parts FROM chat_message \
                 WHERE parts LIKE '%data:image/png;base64,%' \
                 ORDER BY turn_seq, seq LIMIT 8",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .expect("取样本失败");
    if samples.is_empty() {
        // 探针自检：一条样本都抽不到，“像素守恒”就是空转。
        println!("  [FAIL] 库里一条 png 都抽不到 —— 探针什么都没测到");
        println!("  结论：判据不过，不许当成功");
        std::process::exit(1);
    }
    println!(
        "\n抽样 {} 条（跑前存原图，跑后真解码比对像素）",
        samples.len()
    );

    // ⚠️ 走**真实启动路径** `shrink_images_on_startup`（含 LEGION_IMAGE_WEBP 开关），
    //    不直接调 `shrink_images` —— 否则验的不是产品实际跑的那条路。
    let enabled = std::env::var(chat_log::IMAGE_WEBP_ENV)
        .map(|v| format!("{v:?}"))
        .unwrap_or_else(|_| "（未设）".into());
    println!("\n{} = {enabled}", chat_log::IMAGE_WEBP_ENV);

    let t0 = std::time::Instant::now();
    let started = chat_log::shrink_images_on_startup(&db).expect("压缩失败");
    let elapsed = t0.elapsed();
    // ⭐⭐ 两向对账。期望由**调用方**声明，不由被测函数自己判断。
    //
    // 只查「关掉时没动」不够：开关坏掉（恒为开）时它也「动了」，
    // 而那时的输出跟正常转换**一模一样** ⇒ 零分辨力。
    // 反之，没声明 expect-off 却拿到 None，也不能静静返回 0 ——
    // 那也是「探针什么都没测到」。
    match (&started, expect_off) {
        (None, true) => {
            // 这是期待的那一支：声明了关，也真关了。只差「一个字节没动」的实证。
            let (_, bytes1, png1, webp1) = stat(&db);
            println!("\n===== 开关关闭（返回 None）=====");
            println!("  png 消息 {png1} 条   webp 消息 {webp1} 条   parts 总字节 {bytes1}");
            let untouched = png1 == png0 && webp1 == webp0 && bytes1 == bytes0;
            println!(
                "  [{}] 关闭时一个字节都不该动：{bytes0} → {bytes1}，png {png0}→{png1}，webp {webp0}→{webp1}",
                if untouched { "PASS" } else { "FAIL" }
            );
            if !untouched {
                std::process::exit(1);
            }
            return;
        }
        (None, false) => {
            println!(
                "\n  [FAIL] 没声明 --expect-off，压缩却被关掉了 —— 开关/环境不对，探针什么都没测到"
            );
            println!("  结论：判据不过，不许当成功");
            std::process::exit(1);
        }
        (Some(st), true) => {
            println!(
                "\n  [FAIL] 声明了 --expect-off，但压缩**真的跑了**（转 {} 张）—— 开关没关住",
                st.images_converted
            );
            println!("  结论：判据不过，不许当成功");
            std::process::exit(1);
        }
        (Some(_), false) => {}
    }
    let st = started.unwrap();

    let (rows1, bytes1, png1, webp1) = stat(&db);
    println!("\n===== 第一遍 ===== shot {:.2} 秒", elapsed.as_secs_f64());
    println!(
        "  改 {} 条 / 转 {} 张 / 跳过 {} 张（变大）/ 失败 {} 张",
        st.messages_touched, st.images_converted, st.images_skipped_bigger, st.images_failed
    );
    println!(
        "  base64 {} → {}（省 {}，{:.1}%）",
        st.bytes_before,
        st.bytes_after,
        st.saved(),
        if st.bytes_before == 0 {
            0.0
        } else {
            st.saved() as f64 / st.bytes_before as f64 * 100.0
        }
    );
    println!("\n===== 跑后 =====");
    println!("  带图消息 {rows1} 条   parts 总字节 {bytes1}");
    println!("  png 消息 {png1} 条   webp 消息 {webp1} 条");

    // ② 幂等
    let st2 = chat_log::shrink_images_on_startup(&db)
        .expect("第二遍失败")
        .expect("开关不该在两次之间变");
    let (rows2, bytes2, _png2, _webp2) = stat(&db);
    println!("\n===== 第二遍（幂等）=====");
    println!(
        "  改 {} 条 / 转 {} 张 / 跳过 {} / 失败 {}",
        st2.messages_touched, st2.images_converted, st2.images_skipped_bigger, st2.images_failed
    );

    // ④ 像素守恒：跑前跑后逐条**真解码**，逐字节比 RGBA。
    let mut cmp_total = 0usize;
    let mut cmp_same = 0usize;
    let mut cmp_fail: Vec<String> = Vec::new();
    for (t, s, before_parts) in &samples {
        let after_parts: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT parts FROM chat_message WHERE turn_seq = ?1 AND seq = ?2",
                    [t, s],
                    |r| r.get(0),
                )?)
            })
            .expect("取样本 parts 失败");

        let before_urls = image_urls(before_parts);
        let after_urls = image_urls(&after_parts);
        if before_urls.len() != after_urls.len() {
            cmp_fail.push(format!(
                "({t},{s}) 图片张数 {} → {}（有图被弄丢了）",
                before_urls.len(),
                after_urls.len()
            ));
            continue;
        }
        for (k, (bu, au)) in before_urls.iter().zip(after_urls.iter()).enumerate() {
            cmp_total += 1;
            match (decode_rgba(bu), decode_rgba(au)) {
                (Some((w0, h0, p0)), Some((w1, h1, p1))) => {
                    if w0 == w1 && h0 == h1 && p0 == p1 {
                        cmp_same += 1;
                    } else {
                        cmp_fail.push(format!(
                            "({t},{s}) 第 {k} 张像素变了（{w0}x{h0} → {w1}x{h1}）"
                        ));
                    }
                }
                _ => cmp_fail.push(format!("({t},{s}) 第 {k} 张解不开")),
            }
        }
    }

    println!("\n===== 判据 =====");
    let mut ok = true;

    let check = |name: &str, cond: bool, detail: String| {
        println!(
            "  [{}] {name}：{detail}",
            if cond { "PASS" } else { "FAIL" }
        );
        cond
    };

    ok &= check(
        "行数守恒",
        rows0 == rows1 && rows1 == rows2,
        format!("{rows0} → {rows1} → {rows2}"),
    );
    // ⚠️ 下面几条是**增量判据**：只在「这次真转了东西」时适用。
    //
    // 适用条件取自**运行事实** `images_converted`（这次转了几张），
    // 不取“库里还有没有 png”——后者永远是 2（那两张转完变大的永远留着），
    // 恒为真 ⇒ 在已经转过的库上恒报 FAIL，**假红跟真红分不开就是零分辨力**。
    //
    // 也不能取 bytes/png/webp 的变化作条件 —— 那是要判定的结论，拿它当条件就是循环论证。
    let converted_something = st.images_converted > 0;
    let mut skipped: usize = 0;

    // 这条恒适用：不管转没转，一个字节都不许变大。
    ok &= check(
        "parts 总字节不许变大",
        bytes1 <= bytes0,
        format!("{bytes0} → {bytes1}"),
    );

    if converted_something {
        ok &= check(
            "parts 总字节下降",
            bytes1 < bytes0,
            format!("{bytes0} → {bytes1}（省 {}）", bytes0 - bytes1),
        );
    } else {
        skipped += 1;
        println!(
            "  [SKIP] parts 总字节下降：这次一张都没转（converted=0），增量判据不适用（取上面那条「不许变大」）"
        );
    }
    // ⚠️ 判据不能用 `is_empty()` —— 那 2 张「转完变大」的图永远是 png，
    //    每次都会重新判一遍并补一笔 skipped_bigger（正常现象，不是改动）。
    ok &= check(
        "第二遍零改动",
        st2.messages_touched == 0 && st2.images_converted == 0,
        format!(
            "touched={} converted={} skipped_bigger={}（skipped 是常态，不算改动）",
            st2.messages_touched, st2.images_converted, st2.images_skipped_bigger
        ),
    );
    ok &= check(
        "第二遍字节不变",
        bytes2 == bytes1,
        format!("{bytes1} → {bytes2}"),
    );
    if converted_something {
        ok &= check("png 消息减少", png1 < png0, format!("{png0} → {png1}"));
        ok &= check("webp 消息增加", webp1 > webp0, format!("{webp0} → {webp1}"));
    } else {
        skipped += 2;
        println!(
            "  [SKIP] png 减少 / webp 增加：converted=0 时的正常状态（png {png0}→{png1}，webp {webp0}→{webp1}）"
        );
    }

    ok &= check(
        "抽样像素守恒（真解码）",
        cmp_fail.is_empty() && cmp_total > 0 && cmp_same == cmp_total,
        format!(
            "{cmp_same}/{cmp_total} 张逐字节相同，不符 {}",
            cmp_fail.len()
        ),
    );
    for f in &cmp_fail {
        println!("     ✗ {f}");
    }

    if skipped > 0 {
        println!(
            "\n⚠️ {skipped} 条增量判据**不适用**（这份副本已经转过）—— 本次只验了幂等与像素守恒。"
        );
        println!("   要验增量请用还没转换过的副本。这不是失败，也不能当「全部验过」。");
    }

    println!(
        "\n结论：{}",
        if !ok {
            "有判据没过，不许当成功"
        } else if skipped > 0 {
            "通过的范围内全部通过（有判据不适用，见上）"
        } else {
            "全部通过"
        }
    );
    if !ok {
        std::process::exit(1);
    }
}
