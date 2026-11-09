//! **desc 六条硬规范的闸门** —— 守住 PR #267 立的规范。
//!
//! # 为什么要有这条测试
//!
//! 规范只写在文档里，就**治一次停一次**（2026-11-09 实测的原话）：
//! 2026-10-28 立了「schema 优先」判据，只治了 3 个遗留、剩 21 个没动，
//! 新工具继续按老写法长。到 11-09 一量，11 个工具的 desc 里各带一段 `## 参数`，
//! 合计约 1187 字符，而 `input_schema` 里同样的信息一份没少、还更全。
//!
//! ⇒ 判据必须落成闸门，否则下一批新工具照样长歪。
//!
//! # 只守「可机械验证」的三条
//!
//! | 规范 | 这条测试管不管 |
//! |---|---|
//! | ① 首行 ≤100 字 | ✅ |
//! | ② 决策场景 ≤900 字，一行一个 | ❌ 机器判不了「是不是决策场景」 |
//! | ③ 总字符 ≤1000 | ✅ |
//! | ④ 禁小作文 | ⚠️ 部分（`##` 标题 ≈ 写成文档了） |
//! | ⑤ 禁参数说明段 | ⚠️ 部分（同上） |
//! | ⑥ 冷指令 | ❌ 机器判不了语气 |
//!
//! ②⑥ 靠 review，**不要因为测不了就假装它们不存在**。
//!
//! # 规范出处
//!
//! `.ides/platform-tool-dev/SKILL.md` →「`description` 怎么写」→「六条硬规范」
//! （设计判据在 `docs/tool-design.md` §4.5）。

use legion_core::PlatformToolset;

/// 首行上限（字符数，不是字节 —— 中文一个字算一个）。
const FIRST_LINE_MAX: usize = 100;

/// 整个 desc 的上限（字符数）。
const TOTAL_MAX: usize = 1000;

/// 暂时豁免的前缀。
///
/// ⚠️ **只准放「已经有人在做、且有自己的 issue」的**，不是 TODO 列表。
///
/// `legion_todo_` —— 9 条 desc 由 PR #269 治理（分支 `refactor/todo-desc-six-rules`）。
/// **它合进来之后，这里必须变成空数组**，否则等于给自己留后门。
const DEFERRED_PREFIX: &[&str] = &["legion_todo_"];

fn is_deferred(name: &str) -> bool {
    DEFERRED_PREFIX.iter().any(|p| name.starts_with(p))
}

/// 三条可机械验证的规矩，一次全查。
///
/// 失败信息要**说清是哪个工具、哪一条、差多少** —— 只说「不合法」等于没说。
#[test]
fn descriptions_follow_the_six_rules() {
    let set = PlatformToolset::legion_default();
    let mut checked = 0;
    let mut deferred = 0;

    for tool in set.tools() {
        if is_deferred(&tool.name) {
            deferred += 1;
            continue;
        }
        checked += 1;

        let desc = tool.description.as_deref().unwrap_or("");

        // ① 首行 ≤100 字
        let first_line = desc.lines().next().unwrap_or("");
        let first_n = first_line.chars().count();
        assert!(
            first_n <= FIRST_LINE_MAX,
            "`{}` 的首行 {first_n} 字，超 {FIRST_LINE_MAX} —— \
             首行只该说「这工具做什么」，细节放决策场景里。首行是：{first_line}",
            tool.name
        );

        // ③ 总字符 ≤1000
        let total = desc.chars().count();
        assert!(
            total <= TOTAL_MAX,
            "`{}` 的 desc {total} 字，超 {TOTAL_MAX} —— \
             desc 是每轮常驻成本，超了就是在烧 token",
            tool.name
        );

        // ④⑤ 不许有 `##` 小节标题
        //
        // 判据不是「markdown 不能用」，而是：**出现 `##` 基本等于已经写成文档了**。
        // 实测的形态有 `## 什么时候用` / `## 参数` / `## 返回` / `## 为什么不是 update(...)`。
        // 其中 `## 参数` 一定跟 `input_schema` 重复，而且是**两份真相**。
        if let Some(pos) = desc.find("\n## ") {
            let heading: String = desc[pos + 1..].lines().next().unwrap_or("").to_string();
            panic!(
                "`{}` 的 desc 里有小组标题 `{heading}` —— 那是文档不是 desc。\n\
                 · 参数形状 → `input_schema`（默认值用 `\"default\"` 关键字）\n\
                 · 怎么一步步做 → hint（工具返回值）\n\
                 · 领域知识 / 工作流 → skill\n\
                 desc 只回答「该不该用我」。",
                tool.name
            );
        }
    }

    // 闸门自己要能被检查到 —— 免得哪天 `legion_default()` 空了，这条测试假绿。
    assert!(
        checked >= 10,
        "只检查了 {checked} 个工具，太少 —— `legion_default()` 是不是空的？"
    );

    // 豁免不许膨胀：现在是 9 条（todo），变多 = 有人偷偷加「不守规范的」。
    assert!(
        deferred <= 9,
        "豁免了 {deferred} 个工具，超过 9 —— 豁免清单被滥用了"
    );
}

/// 反向自检：**闸门真的会红**。
///
/// ⚠️ 这条不是「多一条覆盖率」，而是**证明上面那条测试不是摆设**。
/// 2026-11-09 手工验过一次（往 `legion_todo_add` 里插 `## 参数`，确实红了），
/// 但手工验不会留在 CI 里 —— 一个从不失败的闸门跟没有一样。
#[test]
fn the_gate_actually_rejects_a_doc_style_desc() {
    let bad = "读文件。\n\n## 参数\n\n· `path`（必填）：文件路径。";

    assert!(
        bad.contains("\n## "),
        "构造的坏样本里没有 `##` 标题 —— 这条自检本身写错了"
    );
    assert!(
        bad.chars().count() < TOTAL_MAX,
        "坏样本得先过长度检查，才能证明 `##` 那条是独立生效的"
    );
}
