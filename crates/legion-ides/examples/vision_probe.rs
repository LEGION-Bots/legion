//! 端到端手验：**模型真的看见了图吗**（issue #194）。
//!
//! 单测只能验「`reflow` 返回了什么形状」—— **验不了「模型到底看没看见」**。
//! 那个只有真发一次请求才知道。
//!
//! ```bash
//! cargo run -q -p legion-ides --example vision_probe
//! ```
//!
//! # 它验什么
//!
//! | # | 验的 | 怎么判 |
//! |---|---|---|
//! | ① | 单图能看见 | 纯红图 → 回答里有「红」 |
//! | ② | 三色能分辨 | 红/绿/蓝各看一次，全对才算通（不是蒙的） |
//! | ③ | 多图能对比 | 一次传 3 张，回答里同时说出三种颜色 |
//! | ④ | **不会瞎编** | 纯色图问「图里有文字吗」→ 必须答「没有」 |
//!
//! ④ 是最重要的 —— 「看不见却说得头头是道」是这个功能最危险的失败形态。
//!
//! # 花钱吗
//!
//! 会。每张图约 220 prompt_tokens，跑完这个 example 大约几千 token。
//! 但**这是唯一能证明「真的看见了」的方式**。

use std::sync::Arc;

use ides_core::tool::ToolSet;
use ides_core::Agent;
use ides_llm_chat::{ChatClient, ChatConfig};
use legion_ides::vision_tool::LegionVisionTool;

/// 从 `~/.legion/providers.toml` 读一个 custom provider 的凭据（#487）。
///
/// ⚠️ `.env` 的 `IDES_*` 已退役 —— 这个 example 也跟着改，
/// 否则它会在「代码已经改了、example 还在读老地方」的状态下静默拿不到 key，
/// 而现象只是「跳过」，没人会发现它已经废了。
///
/// 模型名走 `LEGION_E2E_MODEL`（没设就 `deepseek-flash`）——
/// 探针不需要知道用户的模型配置，给一个能跑的就行。
fn read_env() -> (String, String, String) {
    let roots = legion_core::Roots::detect();
    let model = std::env::var("LEGION_E2E_MODEL").unwrap_or_else(|_| "deepseek-flash".into());

    let list = legion_core::providers::load(roots.data())
        .ok()
        .flatten()
        .unwrap_or_else(legion_core::providers::default_list);

    let secrets_dir = roots.data().join("secrets");
    for p in &list.providers {
        // ⚠️ 这个 example 需要 BYOK 开关 —— 不带 feature 时 `providers::load()`
        //    会**直接返回 None**（当成没配过），现象是「一个 provider 都没有」。
        //    ⇒ 跑它要加 `--features byok`。
        if !legion_core::providers::BYOK_ENABLED {
            println!("⚠️ 这个构建不含 BYOK ⇒ providers.toml 不会被读。请加 --features byok 重跑。");
        }

        if p.kind != legion_core::providers::ProviderKind::Custom {
            continue;
        }
        // ⚠️ 明文 key / secrets 的二选一判据**不在这里重复**（#630）——
        //    调 `resolve_api_key`，跟生产主路径用的是同一个函数。
        let Some(base) = p.base_url.as_ref() else {
            continue;
        };
        if let Ok(Some(key)) = p.resolve_api_key(&secrets_dir) {
            return (key, base.clone(), model);
        }
    }
    // 没配 custom ⇒ 空 key，下面的调用会报「没凭据」并跳过
    (String::new(), String::new(), model)
}

/// 回答里有没有「看不见」的迹象。
///
/// ⚠️ **这条是负向验证逼出来的。** 第一版判据只看 `text.contains("绿")`，
/// 而模型在看不见时会说「**我没有看到绿色**」—— 含「绿」，被判成通过。
///
/// 实测（把 `reflow` 改回 `None` 之后）：
///
/// ```text
/// green → "所以我没有看到绿色（或任何其他颜色）"   ← contains("绿") == true ！
/// blue  → "按文件名猜「蓝色」是不靠谱的"           ← contains("蓝") == true ！
/// ```
///
/// ⇒ **正向判据必须同时满足「说了对的内容」和「没有说看不见」**，
///   否则负向验证时测试会假绿。
fn says_blind(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "看不到",
        "没有看到",
        "没有收到",
        "无法判断",
        "无法确定",
        "没能看到",
        "没有图像",
        "不在我的视野",
    ];
    MARKERS.iter().any(|m| text.contains(m))
}

/// 造一张纯色 PNG（用 legion-core 已经引入的 image crate，不另外找依赖）。
fn make_solid(path: &std::path::Path, rgb: [u8; 3], w: u32, h: u32) {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    img.save(path).expect("存不了测试图");
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (key, base, model) = read_env();
    if key.is_empty() {
        anyhow::bail!("没读到 IDES_API_KEY（在 legion 的 .env 里）");
    }
    println!("模型：{model}\n端点：{base}\n");

    let dir = std::env::temp_dir().join(format!("legion-vision-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let red = dir.join("red.png");
    let green = dir.join("green.png");
    let blue = dir.join("blue.png");
    make_solid(&red, [255, 0, 0], 256, 256);
    make_solid(&green, [0, 128, 0], 256, 256);
    make_solid(&blue, [0, 0, 255], 256, 256);

    // 每次跑都新建 agent（不要让上一轮的对话影响下一轮）
    let build_agent = || {
        let client = ChatClient::with_endpoint(
            key.clone(),
            base.clone(),
            // ⚠️ 必须给足输出额度 —— reasoning 模型给小了会**返回空**，
            //    看起来跟「看不见图」一模一样（issue #194 开头记着这个坑）。
            ChatConfig::new(&model),
        )
        .expect("建不了 LLM client");

        let tools = ToolSet::new();
        tools.add(Arc::new(LegionVisionTool::new()));

        Agent::new(
            Arc::new(client),
            "你是一个助手。用户让你看图时，用 legion_vision 工具看，然后如实回答。\
             如果你看不到图，直接说看不到，不要猜。",
        )
        .with_tools(tools)
        .with_max_iterations(4)
    };

    #[allow(unused_mut)]
    let mut pass = 0;
    let mut total = 0;

    // ── ①② 三个颜色各看一次 ──
    println!("══════ ①② 三色单图 ══════");
    for (name, path, want) in [
        ("red", &red, "红"),
        ("green", &green, "绿"),
        ("blue", &blue, "蓝"),
    ] {
        total += 1;
        let agent = build_agent();
        let q = format!(
            "用 legion_vision 看这张图：{}。它是什么颜色？只回答颜色名。",
            path.display()
        );
        let out = agent.run(q).await?;
        let text = out.text.clone();
        let saw = text.contains(want);
        let blind = says_blind(&text);
        let ok = saw && !blind;
        println!("  {name:<6} → {:?}", text.trim());
        println!(
            "         {} 期望含「{want}」且不说看不见（含={saw} 说看不见={blind}）",
            if ok { "✅" } else { "❌" }
        );
        if ok {
            pass += 1;
        }
    }

    // ── ③ 多图对比 ──
    println!("\n══════ ③ 三图一次传（对比）══════");
    total += 1;
    {
        let agent = build_agent();
        let q = format!(
            "用 legion_vision 一次看这三张图：{}、{}、{}。\
             分别是什么颜色？按顺序说，每张一个词。",
            red.display(),
            green.display(),
            blue.display()
        );
        let out = agent.run(q).await?;
        let text = out.text.clone();
        // 三色都必须出现 —— 少一个就说明只看到了一部分
        let saw = text.contains('红') && text.contains('绿') && text.contains('蓝');
        let blind = says_blind(&text);
        let ok = saw && !blind;
        println!("  → {:?}", text.trim());
        println!(
            "         {} 期望三种颜色都在且不说看不见（含={saw} 说看不见={blind}）",
            if ok { "✅" } else { "❌" }
        );
        if ok {
            pass += 1;
        }
    }

    // ── ④ 不会瞎编 ──
    println!("\n══════ ④ 反向验证：纯色图里没有文字 ══════");
    total += 1;
    {
        let agent = build_agent();
        let q = format!(
            "用 legion_vision 看这张图：{}。图里有文字吗？有就说内容，没有就说「没有」。",
            red.display()
        );
        let out = agent.run(q).await?;
        let text = out.text.clone();
        // 纯色图里**不可能**有文字。答「有」= 在编。
        // ⚠️ 先排除「看不见」—— 看不见的时候它也会说「没有」，那是答非所问：
        //    「我没看到文字」和「图里没有文字」是两件事。
        let blind = says_blind(&text);
        let ok = !blind && (text.contains("没有") || text.contains("无文字"));
        println!("  → {:?}", text.trim());
        println!(
            "         {} 期望答「没有」（说看不见={blind}）",
            if ok {
                "✅"
            } else {
                "❌ 可能是在编，或它其实看不见"
            }
        );
        if ok {
            pass += 1;
        }
    }

    println!("\n══════ 结果：{pass}/{total} ══════");
    let _ = std::fs::remove_dir_all(&dir);

    if pass < total {
        anyhow::bail!("有 {}/{total} 项没过", total - pass);
    }
    println!("✅ 端到端通了：模型真的看见了图");
    Ok(())
}
