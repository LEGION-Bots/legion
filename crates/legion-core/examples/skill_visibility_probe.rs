//! 探针：**把 `docs/skill-spec.md` §8 那 13 种写法逐个跑一遍，只打印事实。**
//!
//! ```bash
//! cargo run -q -p legion-core --example skill_visibility_probe
//! ```
//!
//! ⚠️ **Windows 控制台先 `chcp 65001`**，不然中文列名会被代码页切得七零八落
//! （只是显示问题，不影响输出内容；但看不懂「列出来了 / 没列」就白跑了）。
//!
//! ## 这个 example 是干什么用的 —— 以及它**不是**什么
//!
//! 它是给**独立复跑的人**用的（#975 / #979）。
//!
//! 背景：§8 那张契约表是 ade 写的，`sensing.rs` 里那段实现是 ade 写的，
//! 补闸门的那几条测试还是 ade 写的 —— 三样在一双手上，自己验不算数。
//!
//! 所以这个 example **故意不做任何判定**：
//!
//!   - 不打印「期望应该是什么」
//!   - 不打印「一致 / 不一致」
//!   - 不 exit 非零
//!
//! 它只回答一个问题：**按现在这份代码跑，哪个样本看得见、哪个看不见。**
//!
//! 「这个结果对不对」由你拿 `docs/skill-spec.md` §8 那张表自己逐行对。
//! 如果你先看了测试再跑它，那就不是独立复跑了 —— 所以：
//!
//! > **别看 `crates/legion-core/src/sensing.rs` 里 `mod tests` 的那几条，
//! > 只看 spec §8 那张表。**
//!
//! ## 走的是真链路
//!
//! `tempfile 建目录` → `FsSkillSource` → `SkillSensor` → `Sensor::read()`
//!
//! 跟生产里感知块拿数据是同一条路（不是直接调 `hidden` 那个内部判断），
//! 因为「函数返回 true」和「这本 skill 没被列出来」中间还隔着渲染。
use legion_core::sensing::{FsSkillSource, Sensor, SkillSensor};
use std::path::Path;

/// 一个样本：行号 + 人话说明 + frontmatter 里多出来那几行。
///
/// `row` 是 spec §8 表格里的行序（1 起），方便你对着表找。
/// 说明里**不写**「应该可见 / 应该隐藏」—— 那是你要自己判断的部分。
struct Sample {
    row: u32,
    slug: &'static str,
    note: &'static str,
    extra: &'static str,
}

/// 13 个样本，按 spec §8 的表格顺序。
///
/// ⚠️ 抽样原则：**每种写法一个样本**，变体（大小写、引号）各自单列 ——
/// 它们走的是同一个表达式，但「同一个表达式」这个判断本身也该被验证。
const SAMPLES: &[Sample] = &[
    // ── user-invocable 这一族 ──
    Sample {
        row: 1,
        slug: "row01-false",
        note: "user-invocable: false",
        extra: "user-invocable: false\n",
    },
    Sample {
        row: 2,
        slug: "row02-False",
        note: "user-invocable: False（首字母大写）",
        extra: "user-invocable: False\n",
    },
    Sample {
        row: 3,
        slug: "row03-FALSE",
        note: "user-invocable: FALSE（全大写）",
        extra: "user-invocable: FALSE\n",
    },
    Sample {
        row: 4,
        slug: "row04-quoted",
        note: "user-invocable: \"false\"（带双引号）",
        extra: "user-invocable: \"false\"\n",
    },
    Sample {
        row: 5,
        slug: "row05-no",
        note: "user-invocable: no",
        extra: "user-invocable: no\n",
    },
    Sample {
        row: 6,
        slug: "row06-zero",
        note: "user-invocable: 0",
        extra: "user-invocable: 0\n",
    },
    Sample {
        row: 7,
        slug: "row07-off",
        note: "user-invocable: off",
        extra: "user-invocable: off\n",
    },
    Sample {
        row: 8,
        slug: "row08-true",
        note: "user-invocable: true",
        extra: "user-invocable: true\n",
    },
    Sample {
        row: 9,
        slug: "row09-undeclared",
        note: "什么都不写",
        extra: "",
    },
    // ── metadata.internal 这一族 ──
    Sample {
        row: 10,
        slug: "row10-block",
        note: "metadata: 换行 + 缩进的 internal: true（块内）",
        extra: "metadata:\n  internal: true\n",
    },
    Sample {
        row: 11,
        slug: "row11-flow",
        note: "metadata: {internal: true}（流式）",
        extra: "metadata: {internal: true}\n",
    },
    Sample {
        row: 12,
        slug: "row12-dotted",
        note: "metadata.internal: true（点号扁平）",
        extra: "metadata.internal: true\n",
    },
    Sample {
        row: 13,
        slug: "row13-toplevel",
        note: "internal: true（放顶层，没有 metadata 父键）",
        extra: "internal: true\n",
    },
];

fn skill_md(s: &Sample) -> String {
    // 形状跟真 SKILL.md 一致：frontmatter 三明治 + 一段正文。
    // 正文故意写点字，用来确认「正文不进感知块」跟可见性无关。
    format!(
        "---\nname: {}\ndescription: 探针样本第 {} 行\n{}---\n\n正文：这个位置不该影响可见性。\n",
        s.slug, s.row, s.extra
    )
}

fn main() {
    let dir = std::env::temp_dir().join(format!("legion-visibility-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建临时目录失败");

    // 铺样本。**一个样本一个目录** —— 免得一处的 frontmatter 语法错误
    // 把别的样本一起带下去（那样看到的是「全没了」，看不出是哪行的问题）。
    for s in SAMPLES {
        let p = dir.join(s.slug);
        std::fs::create_dir_all(&p).expect("建样本目录失败");
        std::fs::write(p.join("SKILL.md"), skill_md(s)).expect("写 SKILL.md 失败");
    }

    println!("═══════════════════════════════════════════════════════════════════");
    println!(" SKILL.md 可见性探针 —— 原始事实，不含判断");
    println!("═══════════════════════════════════════════════════════════════════");
    println!(" 样本根: {}", dir.display());
    println!(" 样本数: {}", SAMPLES.len());
    println!();

    let body = read_perception(&dir);

    // ── 逐行打印事实 ──
    //
    // 只印「列出来了 / 没列出来」。「列出来了」= 它出现在感知块里。
    println!("  spec §8 行 | 样本                        | 感知块里");
    println!(" ----------|-----------------------------|--------");
    let mut listed_count = 0;
    for s in SAMPLES {
        let listed = listed_in(&body, s.slug);
        if listed {
            listed_count += 1;
        }
        println!(
            "  {:>9} | {:<27} | {}",
            s.row,
            s.slug,
            if listed {
                "列出来了（看得见）"
            } else {
                "没列（藏了）"
            }
        );
        println!("            |   └ {}", s.note);
    }

    println!();
    println!(" 汇总：{} / {} 列出来了", listed_count, SAMPLES.len());
    println!();

    // ── 原始块，让人能自己看渲染形状 ──
    println!("────────────────────── 感知块原文 ──────────────────────");
    println!("{body}");
    println!("───────────────────────────────────────────────────────");
    println!();

    // ── 下一步：交给不看测试的人 ──
    println!("接下来请你做这件事（代码已经跑完，剩下的判断不属于本程序）：");
    println!();
    println!("  1. 打开 docs/skill-spec.md，找到 §8「frontmatter 的两个可见性开关」；");
    println!("  2. 拿上面那张表逐行对：spec 说「隐藏」的，上面是不是「没列」？");
    println!("     spec 说「不隐藏」的，上面是不是「列出来了」？");
    println!("  3. ⚠️ 别看 crates/legion-core/src/sensing.rs 里 mod tests 的这几条：");
    println!("     user_invocable_accepts_only_literal_false");
    println!("     metadata_flow_style_is_not_recognized");
    println!("     metadata_dotted_key_is_not_recognized");
    println!("     先看它们就不是独立复跑了。");
    println!();
    println!("  对不上 → **先改 spec，不要改测试来迁就实现。**");
    println!();

    let _ = std::fs::remove_dir_all(&dir);
}

/// 走生产同一条路拿感知块正文。
///
/// `Sensor::read()` 返回 `Vec<(key, body)>`（`pub type Reading = (String, String)`）——
/// 一本 skill 都没有时返回空 vec，不是 `None`。
fn read_perception(root: &Path) -> String {
    let sensor = SkillSensor::new(
        std::sync::Arc::new(FsSkillSource::new(root)),
        "（探针临时根）",
    );
    let readings = sensor.read();
    if readings.is_empty() {
        return "（⚠️ 感知块是空的 —— 一本都没读到）".to_string();
    }
    readings
        .iter()
        .map(|(key, body)| format!("{key}：\n{body}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 这个名字有没有被列进感知块 —— 按行首 `- <名字> ` 精确匹配。
///
/// ⚠️ 不用 `contains`：`row05-no` 是 `row06-zero` / `row07-off` 的子串邻居，
/// 子串匹配会让几个样本互相冒充。
fn listed_in(body: &str, name: &str) -> bool {
    let needle = format!("- {name} ");
    body.lines().any(|l| l.trim_start().starts_with(&needle))
}
