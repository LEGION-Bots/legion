//! 真实验证：在一份**真实扫描件 PDF**（61 页 / 28MB）上读写标注。
//!
//! 用法：
//! ```bash
//! cargo run -p legion-core --example doc_annotations -- <pdf> [write]
//! ```
//!
//! ⚠️ 这个 example 存在的理由：单元测试用的是自己造的最小 PDF，
//! **真实文件里有一堆我们没预料到的东西**（电子印章 / 加密 / 奇怪的字体 / 增量更新）。
//! 「测试过了」不等于「真实文件上没坏」—— 必须真跑一遍。

use legion_core::document::{self, NewHighlight};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("用法: doc_annotations <pdf> [write]");
    let mode = args.get(2).map(|s| s.as_str()).unwrap_or("read");

    let info = document::annotations::info(path).expect("读 info 失败");
    println!("文件: {}", info.name);
    println!(
        "页数: {} · 大小: {:.1} MB",
        info.pages,
        info.size as f64 / 1048576.0
    );

    let heights = document::annotations::page_heights(path).expect("读页高失败");
    println!("页高: {:?} …", heights.iter().take(3).collect::<Vec<_>>());

    if mode == "write" {
        let hl = NewHighlight {
            page: 1,
            rects: vec![[80.0, 80.0, 320.0, 100.0]],
            text: "legion 写入的测试标注：这一段的文字由 agent 存入，不用 OCR".into(),
            author: "legion:agent".into(),
        };
        println!("\n写入一条高亮到第 1 页 …");
        let after = document::annotations::add_highlight(path, &hl).expect("写入失败");
        println!("写入后标注数: {}", after.len());
        let newest = after.iter().max_by(|a, b| {
            a.page.cmp(&b.page).then(
                a.bbox()[1]
                    .partial_cmp(&b.bbox()[1])
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        if let Some(a) = newest {
            println!("最后一页的一条: p{} {:?}", a.page, a.kind);
            println!("  rects={:?}", a.rects);
            println!("  content={:?}", a.content);
            println!("  author={:?}", a.author);
        }
    }

    let anns = document::annotations::read(path).expect("读标注失败");
    println!("\n=== 全部标注 {} 条 ===", anns.len());
    for a in &anns {
        let b = a.bbox();
        println!(
            "p{:<3} {:?}{} bbox=[{:.0},{:.0},{:.0},{:.0}] 矩形={} 笔画={} {}{}",
            a.page,
            a.kind,
            if a.author.is_empty() { " " } else { "*" },
            b[0],
            b[1],
            b[2],
            b[3],
            a.rects.len(),
            a.strokes.iter().map(|s| s.len()).sum::<usize>(),
            if a.content.is_empty() {
                String::new()
            } else {
                format!("content={:?}", truncate(&a.content, 40))
            },
            if a.author.is_empty() {
                String::new()
            } else {
                format!(" author={}", a.author)
            }
        );
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{t}…")
    }
}
