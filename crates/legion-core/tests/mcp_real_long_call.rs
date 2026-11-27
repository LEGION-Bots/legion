//! **真机判据（默认不跑）**：一次**真实的**长工具调用，预算必须盖得住它。
//!
//! # 这条测什么
//!
//! 「`HTTP_TIMEOUT_GLOBAL` / `STDIO_CALL_TIMEOUT` 该定多少」这个问题的判据只有一个：
//! **真实最长的那些任务要多久**。写死一个数、再写一条断言它 `>= 那个数` 是循环论证；
//! 而用一个假 server 睡 N 秒，睡多久是我自己挑的，也不是实测。
//!
//! 所以这条走真链路：`npx -y mcp-deepseek-search` 的 `deepseek_ocr`，
//! 拿一份**真的**大文档（200 页密集标注装配图，见下「怎么造输入」），
//! 用**生产预算**（[`STDIO_CALL_TIMEOUT`]，不是测试用的 800ms）跑一次。
//!
//! # 怎么跑
//!
//! ```text
//! OCR_PDF=/tmp/dense200.pdf OCR_PAGES=200 \
//!   DEEPSEEK_API_KEY=$(cat ~/.legion/profiles/t1/secrets/deepseek) \
//!   cargo test -p legion-core --test mcp_real_long_call -- --ignored --nocapture
//! ```
//!
//! # 为什么 `#[ignore]`
//!
//! 要外网、**花真 API 钱**，而且输入得自己准备（几十 MB 的文件不进仓库）。
//! 放进默认 `cargo test` 里，CI 会天天为一条「数值够不够大」的判据付钱，
//! 最后一定被谁 `--skip` 掉 —— 那等于没有。2026-11-27 那次实测一次 46.5s
//! （160 页密集标注图，41 MB），准备输入比跑它还久。
//!
//! # 怎么造输入（别把它当成真工程图）
//!
//! 输入是**合成**的：200 页、每页一张 200dpi 的图（无文字层，逼真 OCR），
//! 每页 8 个零件轮廓 + 10 条标注 + 18 行明细栏 + 技术要求小字。
//! 真实的用户文档不能进仓库也不能贴进 issue，所以用合成件；它的作用只是
//! 「提供一个**实测**的、比 120s 更长的真任务」，不是「工程图长什么样」的证据。
//!
//! 生成脚本与参数在跑这份判据的那条 issue 里（#832）。
//!
//! # 2026-11-27 真跑的结果（#832 的结论就建立在这张表上）
//!
//! | 输入 | 大小 | purpose | 路径 | 结果 |
//! |---|---|---|---|---|
//! | 200 页扫件 | 42.3 MB | text_recognition | 经 magpie | **50.005s ❌ 被 magpie 掐断** |
//! | 同上 | 42.3 MB | text_recognition | 直连 | 35.9s ✅ |
//! | 200 页密集标注图 | 33.3 MB | rich_layout_recognition | 直连 | 38.5s ✅ |
//! | 160 页密集标注图 | 41.0 MB | rich_layout_recognition | 直连 | 46.5s ✅ |
//! | 600 页文字版 PDF | 7.1 MB | text_recognition | 直连 | 44.2s ✅ |
//! | 200 页密集标注图 | 65.1 MB | — | 直连 | 22.9s ❌ `413 Request Entity Too Large` |
//!
//! ⇒ 两条结论：**图片型 PDF 的时长被上传体积卡住**（≈1 MB/s，网关只收 ~50 MB ⇒
//! 一次最多一分钟）；**页数型 PDF 也快**（600 页 44s）。所以在**真实可构造**的输入里，
//! 生产预算（120s）不是先到的墙 —— 先到的是 magpie 的 50s 和网关的 413。
//!
//! 这也是为什么 `HTTP_TIMEOUT_GLOBAL` **没有**改成 300s：改了也不会有人走到那儿。
//! 这条判据留着是为了**下次能被重新回答**（谁觉得不够，就拿一份更长的文件来量）。

use legion_core::mcp::transport::{StdioTransport, STDIO_CALL_TIMEOUT};
use legion_core::mcp::Transport;
use serde_json::json;
use std::time::{Duration, Instant};

/// 默认 `rich_layout_recognition`：逐页版面识别，比 `text_recognition` 重得多，
/// 也最接近真实的长活儿（扫描件/密集标注）。
const DEFAULT_PURPOSE: &str = "rich_layout_recognition";

#[test]
#[ignore = "真机/真网络/真钱：要外网 + 真 API + 自备几十 MB 的输入；手跑命令见本文件头"]
fn 长_ocr_调用要在生产预算内跑完_而且整份都识别了() {
    let pdf = std::env::var("OCR_PDF").expect(
        "必须给 OCR_PDF=<绝对路径> —— 这条判据要一份**真的**长文档，\
         不许拿 1 页小文件糊弄（那样量出来的是握手时间）",
    );
    let pages: u32 = std::env::var("OCR_PAGES")
        .expect("必须给 OCR_PAGES=<页数>")
        .parse()
        .expect("OCR_PAGES 要是整数");
    let purpose = std::env::var("OCR_PURPOSE").unwrap_or_else(|_| DEFAULT_PURPOSE.to_string());
    let key = std::env::var("DEEPSEEK_API_KEY")
        .expect("必须给 DEEPSEEK_API_KEY（用 $(cat …) 取，别写进命令行历史）");

    // ⭐ 预算取**生产值** —— 这条判据问的就是「生产预算够不够」。
    let budget = STDIO_CALL_TIMEOUT;
    println!("生产预算 = {budget:?}");

    let args = ["-y".to_string(), "mcp-deepseek-search".to_string()];
    let env = [("DEEPSEEK_API_KEY".to_string(), key)];
    let mut t = StdioTransport::spawn("npx", &args, &env)
        .unwrap_or_else(|e| panic!("npx 起不来（网络/npm 的问题，不是判据红）：{e}"));

    t.request(
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "legion-long-call", "version": "0"},
        }),
    )
    .expect("握手失败（不是判据红：先确认 key/网络）");
    t.notify("notifications/initialized", serde_json::Value::Null)
        .expect("notifications/initialized 失败");

    let started = Instant::now();
    let res = t.request(
        2,
        "tools/call",
        json!({
            "name": "deepseek_ocr",
            "arguments": {"file_path": pdf, "purpose": purpose},
        }),
    );
    let elapsed = started.elapsed();

    let res = res.unwrap_or_else(|e| {
        panic!(
            "🐛 这次真调用在预算 {budget:?} 之内没跑完（已等 {elapsed:?}）——\n\
             {e}\n\n\
             判据：预算是「一次工具调用的上限」，它必须比**真实最长**的任务大。\n\
             实测这类任务要多久见 HTTP_TIMEOUT_GLOBAL 的文档注释；改小它之前先重新量一次。"
        )
    });

    assert!(
        elapsed < budget,
        "调用成功了但耗时 {elapsed:?} 不小于预算 {budget:?}（不该发生，记账用）"
    );

    // ⭐ 不只是「没报错」—— 要确认**整份**都被识别了。
    //    一个「读了两页就返回」的实现照样不超时，那正是「看着像绿」。
    //
    // ⚠️ `Transport::request` 返回的是**整个 JSON-RPC 信封**（不是 result 那层），
    //    所以要从 `result` 往下走。2026-11-27 第一次跑就踩了这条：
    //    调用本身 38s 成功、200 页全识别，测试却在 `res["content"]` 上 panic ——
    //    **「红」长在解析上，不在判据上**，那种红必须修掉再谈判据。
    let result = res
        .get("result")
        .unwrap_or_else(|| panic!("返回里没有 result：{:.400}", res.to_string()));
    assert!(
        result["isError"].as_bool() != Some(true),
        "工具自己报错了（这是**业务/接口**错，不是判据红）：{}",
        result["content"][0]["text"].as_str().unwrap_or("<no text>")
    );
    let text = result["content"][0]["text"].as_str().unwrap_or_else(|| {
        panic!(
            "返回里没有 result.content[0].text：{:.400}",
            res.to_string()
        )
    });
    let parsed: serde_json::Value = serde_json::from_str(text)
        .unwrap_or_else(|e| panic!("返回的 text 不是 JSON（{e}）：{text:.300}"));
    let got = parsed["page_count"]
        .as_u64()
        .unwrap_or_else(|| panic!("返回里没有 page_count：{text:.300}"));
    assert_eq!(
        got as u32, pages,
        "🐛 只识别了 {got} / {pages} 页 —— 这份判据要的是整份跑完"
    );

    println!("✅ {pages} 页，{purpose}，用时 {elapsed:?}，生产预算 {budget:?}");
    // ⚠️ 时间的**下限**不是判据（不该在这条 green 里断言「必须 > 120s」）：
    //    真任务变快是好事。这条守的是「预算盖得住真实最长」，
    //    而它红的样子就长在 fail message 里 —— 预算太小时上面那个 panic。
    let _ = Duration::from_secs(0);
}
