//! 在**真实文件**上验证 `edit`：只改指定的那一段，其余字节一个都不动。
//!
//! 为什么要这个：单元测试都是自造夹具，真实文件才有长行、多行折叠、中文、
//! CRLF、BOM 这些东西。判据（t1 的验收表 H-5）：**未编辑行的字节必须完全一致**。
//!
//! 用法：
//! ```text
//! cargo run -q -p legion-ides --example edit_probe -- <真实文件> "<old>" "<new>"
//! ```
//!
//! 它会把真实文件拷到临时目录再动手 —— **不会改你的工作区**。

use ides_core::tool::Tool;
use legion_ides::fs_tools::{EditTool, FsScope};
use std::path::Path;

/// 用「另一条独立路径」算出期望结果：按原字节切一刀，中间塞 new。
/// 跟被测实现的 `splice` 是两套代码 —— 这才叫交叉校验。
fn expected_bytes(orig: &[u8], old: &str, new: &str) -> Option<Vec<u8>> {
    let s = std::str::from_utf8(orig).ok()?;
    let idx = s.find(old)?;
    let mut out = Vec::new();
    out.extend_from_slice(&orig[..idx]);
    out.extend_from_slice(new.as_bytes());
    out.extend_from_slice(&orig[idx + old.len()..]);
    Some(out)
}

fn to_crlf(bytes: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(bytes);
    s.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes()
}

async fn run_case(label: &str, orig: Vec<u8>, old: &str, new: &str) {
    let dir = tempfile::tempdir().expect("临时目录");
    let name = "target.txt";
    let p = dir.path().join(name);
    std::fs::write(&p, &orig).expect("写夹具");

    let out = EditTool::new(FsScope::new(dir.path()))
        .call(
            &serde_json::json!({
                "path": name,
                "edits": [{ "old": old, "new": new }]
            })
            .to_string(),
        )
        .await
        .expect("call 不该 Err");
    let v: serde_json::Value = serde_json::from_str(&out).expect("返回应是 JSON");

    let got = std::fs::read(&p).expect("读回");

    println!("──── {label} ────");
    println!("  原文件 {} 字节 / 改后 {} 字节", orig.len(), got.len());
    println!("  status.applied = {}", v["status"]["applied"]);

    // ⭐ 锚点在**这个文件里按字节找不到**（典型：CRLF 文件里 agent 用 \n 写跨行锚点）。
    //    这是错误路径，正好验「提示够不够 agent 直接改对」。
    let Some(want) = expected_bytes(&orig, old, new) else {
        println!("  锚点按字节找不到 ⇒ 这是 no_match 场景");
        println!("  error = {}", v["error"]);
        if let Some(c) = v["closest"].as_object() {
            println!("  closest.line = {}", c["line"]);
            println!("  closest.text = {:?}", c["text"]);
            if let Some(n) = c["note"].as_str() {
                println!("  ⭐ note = {n}");
            }
        }
        println!(
            "  ✅ 文件未被修改：{}",
            if got == orig {
                "是"
            } else {
                "❌ 否（这是 bug）"
            }
        );
        println!();
        return;
    };

    if got == want {
        println!("  ✅ 字节级一致：只有 old 那一段变了，其余原样保留");
    } else {
        println!("  ❌ 字节不一致！");
        // 找出第一处不同的位置，比"整体不等"有用得多
        let pos = got
            .iter()
            .zip(want.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(got.len().min(want.len()));
        println!("     首个差异在字节 {pos}：");
        println!(
            "       实测 …{:?}",
            &got[pos.saturating_sub(8)..(pos + 16).min(got.len())]
        );
        println!(
            "       期望 …{:?}",
            &want[pos.saturating_sub(8)..(pos + 16).min(want.len())]
        );
    }

    // CRLF 专项：原文件是 CRLF 时，改完必须还是 CRLF
    if orig.windows(2).any(|w| w == b"\r\n") {
        let cr = got.iter().filter(|b| **b == b'\r').count();
        let want_cr = to_crlf(&want).iter().filter(|b| **b == b'\r').count();
        println!("  CRLF 检查：实测 \\r 数量 {cr}，期望 {want_cr}",);
        if cr == want_cr {
            println!("  ✅ 行尾没被吃掉");
        } else {
            println!("  ❌ 行尾数量对不上");
        }
    }

    if let Some(d) = v["diff"].as_str() {
        println!("  diff 首行：{}", d.lines().next().unwrap_or("(空)"));
    }
    println!();
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (path, old, new) = match (args.get(1), args.get(2), args.get(3)) {
        (Some(p), Some(o), Some(n)) => (p.clone(), o.clone(), n.clone()),
        _ => {
            eprintln!("用法：edit_probe <真实文件> \"<old>\" \"<new>\"");
            std::process::exit(2);
        }
    };

    let real = std::fs::read(Path::new(&path)).expect("读真实文件");
    println!("真实文件：{path}（{} 字节）\n", real.len());

    run_case("LF 真实文件", real.clone(), &old, &new).await;
    run_case("同一文件转成 CRLF", to_crlf(&real), &old, &new).await;
}
