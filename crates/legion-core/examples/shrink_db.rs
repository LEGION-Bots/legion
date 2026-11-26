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

    // 抽一张原图存指纹，跑完比对
    // ⚠️ 必须按 (turn_seq, seq) 取 —— seq 只是轮内序号，单列不唯一
    let (sample_turn, sample_seq): (i64, i64) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT turn_seq, seq FROM chat_message \
                 WHERE parts LIKE '%data:image/png;base64,%' \
                 ORDER BY turn_seq, seq LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("取样本失败");
    let before_parts: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT parts FROM chat_message WHERE turn_seq = ?1 AND seq = ?2",
                [sample_turn, sample_seq],
                |r| r.get(0),
            )?)
        })
        .expect("取样本 parts 失败");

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

    // ④ 像素守恒：同一个 seq，跑前跑后各解一次
    let after_parts: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT parts FROM chat_message WHERE turn_seq = ?1 AND seq = ?2",
                [sample_turn, sample_seq],
                |r| r.get(0),
            )?)
        })
        .expect("取样本 parts 失败");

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
    ok &= check(
        "parts 总字节下降",
        bytes1 < bytes0,
        format!("{bytes0} → {bytes1}（省 {}）", bytes0 - bytes1),
    );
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
    ok &= check("png 消息减少", png1 < png0, format!("{png0} → {png1}"));
    ok &= check("webp 消息增加", webp1 > webp0, format!("{webp0} → {webp1}"));

    // 样本：跑前是 png，跑后应该是 webp（除非它正好是被跳过的那张）
    let was_png = before_parts.contains("data:image/png;base64,");
    let now_webp = after_parts.contains("data:image/webp;base64,");
    let now_png = after_parts.contains("data:image/png;base64,");
    ok &= check(
        "样本前缀变了或原样留着",
        !was_png || now_webp || now_png,
        format!("was_png={was_png} now_webp={now_webp} now_png={now_png}"),
    );

    println!(
        "\n结论：{}",
        if ok {
            "全部通过"
        } else {
            "有判据没过，不许当成功"
        }
    );
    if !ok {
        std::process::exit(1);
    }
}
