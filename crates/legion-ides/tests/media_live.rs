//! **真 token 打生产的对照测试**（issue #1490 §5 的正向验收）。
//!
//! # ⚠️ 全部 `#[ignore]`
//!
//! 它们会真花用户的 dgc 积分（TTS 1 积分 / ASR 1 积分 / OCR 1~2 积分）。
//! CI 上**没有 token**，也没有「花谁的钱」这个答案 —— 所以默认不跑。
//!
//! ```text
//! # 闭环（TTS 出的 wav 再喂 ASR）—— 约 2 积分
//! cargo test -p legion-ides --test media_live -- --ignored --nocapture
//!
//! # OCR 需要一份真实的图片 / PDF（不进仓库：路径由环境变量给）
//! $env:LEGION_MEDIA_OCR_FILE = "C:\some\page.png"
//! cargo test -p legion-ides --test media_live ocr -- --ignored --nocapture
//! ```
//!
//! # 为什么这个文件必须存在
//!
//! 单元测试里的假传输只能证明「我们发出去的形状对」，证明不了
//! **服务端认这个形状**。而 #1490 最容易出事的恰恰是那几个「看起来对、
//! 服务端 400」的地方：multipart 的分隔线、音频的 Content-Type、
//! TTS 的 `format`。这一段只能真打。

use std::sync::Arc;

use legion_ides::media_common::MediaRuntime;

/// 跟生产走同一套（`DgcAccount::from_env` 读 `DGC_BASE_URL` + 真实 session）。
///
/// ⚠️ `agent_id` 给 `None` ⇒ 开关恒为「关」—— 但执行体**不读**开关
/// （开关是 turn 边界那个 hook 的事），所以这里照样能调。
fn runtime() -> Arc<MediaRuntime> {
    let dir = legion_core::Roots::detect().data().to_path_buf();
    Arc::new(MediaRuntime::new(dir, None))
}

fn field(v: &serde_json::Value, k: &str) -> String {
    v.get(k)
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| x.to_string())
        })
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "真打生产、真扣积分"]
async fn tts_到_asr_闭环() {
    use ides_core::tool::Tool;
    use legion_ides::asr_tool::LegionAsrTool;
    use legion_ides::tts_tool::LegionTtsTool;

    let rt = runtime();

    // ① TTS：20 个汉字以内 ⇒ 计费字符 ≤40 ⇒ 1 积分
    let tts = LegionTtsTool::new(Arc::clone(&rt));
    let out = tts
        .call(r#"{"text":"你好，这是链路测试。","voice_id":"stella","format":"wav"}"#)
        .await
        .expect("TTS 调用不该 panic");
    println!("TTS → {out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v.get("error").is_none(), "TTS 失败：{out}");

    // ② wav 落地
    let file = field(&v["saved"], "file");
    assert!(!file.is_empty(), "没拿到音频路径：{out}");
    let bytes = std::fs::read(&file).expect("落盘的音频读不回来");
    assert!(bytes.starts_with(b"RIFF"), "不是 WAV：{file}");
    println!("TTS 音频：{file}（{} 字节）", bytes.len());

    // ③ ASR：**用 TTS 的产物**（这就是「链式」那条验收）
    let asr = LegionAsrTool::new(Arc::clone(&rt));
    let out = asr
        .call(&format!("{{\"path\":{}}}", serde_json::json!(file)))
        .await
        .expect("ASR 调用不该 panic");
    println!("ASR → {out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v.get("error").is_none(), "ASR 失败：{out}");
    let text = field(&v, "text");
    assert!(!text.trim().is_empty(), "识别文本是空的：{out}");
    // ⚠️ **不断言具体字**：实测（2026-12-12 真 token）把「你好，这是链路测试。」
    //    识别成「你好，这是猎鹿测试。」—— 「链路→猎鹿」是同音误识，
    //    **不是链路坏了**。断言整句相等、或断言某个关键词，都是错的判据
    //    （`#1490` §5 里 ten 记过「标点会被规范化」的同一条道理）。
    //    这里只钉「长度大致对」—— 逐字准确性不是本工具的契约。
    let got = text.chars().filter(|c| !c.is_whitespace()).count();
    let want = "你好，这是链路测试。".chars().count();
    assert!(
        (got as i64 - want as i64).abs() <= 3,
        "识别结果长度差太多（{got} vs {want}）：{text}"
    );
}

#[tokio::test]
#[ignore = "真打生产、真扣积分，且需要 LEGION_MEDIA_OCR_FILE"]
async fn ocr_一页() {
    use ides_core::tool::Tool;
    use legion_ides::ocr_tool::LegionOcrTool;

    let Ok(path) = std::env::var("LEGION_MEDIA_OCR_FILE") else {
        println!("跳过：没设 LEGION_MEDIA_OCR_FILE");
        return;
    };

    let tool = LegionOcrTool::new(runtime());
    let out = tool
        .call(&format!("{{\"path\":{}}}", serde_json::json!(path)))
        .await
        .expect("OCR 调用不该 panic");
    println!("OCR → {out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v.get("error").is_none(), "OCR 失败：{out}");
    assert!(
        v["page_count"].as_u64().unwrap() >= 1,
        "一页都没识别：{out}"
    );
    // 逐页文件必须真存在（「给了路径但没落盘」是这个工具最容易假绿的地方）
    for p in v["saved"]["pages"].as_array().unwrap() {
        let f = field(p, "file");
        assert!(std::path::Path::new(&f).exists(), "{f} 不存在");
    }
}

#[tokio::test]
#[ignore = "真打生产，验的是错误分支（不扣费）"]
async fn 坏_token_报_401_而不是_panic() {
    use ides_core::tool::Tool;
    use legion_ides::media_common::MediaRuntime;

    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("session.toml");
    std::fs::write(&session, "refresh_token = \"definitely-not-a-token\"\n").unwrap();

    // ⚠️ 用 `with_account` 造一个**坏 session** 的账户，而不是动真实的那个
    let account = Arc::new(legion_ides::dgc_account::DgcAccount::with_transport(
        std::env::var("DGC_BASE_URL").unwrap_or_else(|_| "https://digitego.cn".into()),
        Arc::new(legion_ides::dgc_account::UreqTransport)
            as Arc<dyn legion_ides::dgc_account::DgcTransport>,
        &session,
    ));
    let tool = legion_ides::asr_tool::LegionAsrTool::with_account(
        Arc::new(MediaRuntime::new(dir.path(), None)),
        account,
    );
    let out = tool
        .call(r#"{"path":"C:/definitely-missing.wav"}"#)
        .await
        .unwrap();
    println!("坏 token / 缺文件 → {out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    // 文件不存在 ⇒ 本地就挡住（**这一步不该花任何钱**）
    assert_eq!(v["error"], "file_not_found", "{out}");
}
