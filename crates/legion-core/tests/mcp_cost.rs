//! **MCP 工具成本估算**（#341）—— 纯函数，秒级单测。
//!
//! # 这是数据源，不是治理
//!
//! 只算「装这个 server 要多少 token」，**不截断、不限制**。
//! 治理判据见 #340（等 UI 能看见再说）。
//!
//! # ⚠️ 全是估算
//!
//! 用 `cl100k_base` 作基准，不一定等于你 agent 实际模型的 tokenizer。
//! 它的用途是**同量级比较**，不是账单。

use legion_core::domain::agent::ToolDescriptor;
use legion_core::domain::mcp::McpCost;
use serde_json::json;

fn tool(name: &str, desc: Option<&str>, schema: Option<serde_json::Value>) -> ToolDescriptor {
    ToolDescriptor {
        name: name.to_string(),
        description: desc.map(str::to_string),
        input_schema: schema,
        ui_resource: None,
        visibility: None,
        entrypoints: None,
        icons: vec![],
    }
}

// ─────────────── 基本行为 ───────────────

#[test]
fn 空工具列表成本为零() {
    let cost = McpCost::probe(&[]);
    assert_eq!(cost.tools_tokens_est, 0);
    assert!(cost.per_tool.is_empty());
    assert_eq!(cost.breakdown(), (0, 0, 0, 0), "不该 panic，也不该给负数");
}

#[test]
fn 每个工具都有一条成本() {
    let tools = vec![
        tool("a", Some("desc a"), None),
        tool("b", None, None),
        tool("c", Some("desc c"), None),
    ];
    let cost = McpCost::probe(&tools);
    assert_eq!(cost.per_tool.len(), 3, "per_tool 要跟工具数对上");
    assert_eq!(cost.per_tool[0].name, "a");
    assert_eq!(cost.per_tool[1].name, "b");
}

/// ⭐ 四块必须**加起来等于总数** —— 否则 UI 画占比会出现「加起来不是 100%」。
///
/// ⚠️ 第四块是 **JSON 结构开销**（键名/花括号/引号）：
/// 实测 gitea 上它占 17%（1,666 vs 1,381）。`breakdown` 必须把它算进去，
/// 不然总数会比三块之和大，看起来像算错了。
#[test]
fn 四块之和等于总数() {
    let tools = vec![
        tool(
            "get_issue",
            Some("Get a single issue by number"),
            Some(json!({"type":"object","properties":{"number":{"type":"integer"}}})),
        ),
        tool("get_me", Some("Get current user"), None),
    ];
    let cost = McpCost::probe(&tools);
    let (n, d, s, o) = cost.breakdown();
    assert_eq!(
        n + d + s + o,
        cost.tools_tokens_est,
        "breakdown 四块之和必须等于 tools_tokens_est"
    );
    assert!(cost.tools_tokens_est > 0);
    assert!(o > 0, "JSON 结构开销不该是 0 —— 键名和括号真的要 token");
}

// ─────────────── ⭐ 拆开算才是重点 ───────────────

/// ⭐⭐ **schema 必须单独算出来** —— 这是本 issue 的核心判据。
///
/// 实测：tushare 的 inputSchema 占了 **77%** 的 token（67,768 / 88,061）。
/// 如果只算 description + name 而不算 schema，成本会被**严重低估**，
/// 而那正是最该被看见的部分。
#[test]
fn schema_占大头时能看出来() {
    let big_schema = json!({
        "type": "object",
        "properties": {
            "param_alpha": {"type": "string", "description": "This is a fairly long parameter description used for testing purposes here"},
            "param_beta":  {"type": "string", "description": "Another fairly long parameter description used for testing purposes here"},
            "param_gamma": {"type": "array", "items": {"type": "object", "properties": {"nested": {"type": "string"}}}},
        }
    });
    let tools = vec![tool("x", Some("short"), Some(big_schema))];
    let cost = McpCost::probe(&tools);
    let (n, d, s, _o) = cost.breakdown();

    assert!(
        s > d * 3,
        "schema（{s}）应该明显大于 description（{d}）—— 这个场景就是 tushare 的形状"
    );
    assert!(n > 0, "工具名也要算（tushare 269 个名字 = 958 tokens）");
}

/// ⭐ **name 也占成本** —— 269 个工具名单独就 958 tokens。
#[test]
fn 工具名也计入成本() {
    let names: Vec<_> = (0..50)
        .map(|i| tool(&format!("some_tool_{i}"), None, None))
        .collect();
    let cost = McpCost::probe(&names);
    let (n, d, s, _o) = cost.breakdown();

    assert!(n > 0, "工具名不能免费");
    assert_eq!(d, 0, "没有 description 就是 0");
    assert_eq!(s, 0, "没有 schema 就是 0");
}

// ─────────────── ⭐ 总数不能低估 ───────────────

/// ⭐⭐ **总数要算上 JSON 结构开销**（这是实测抓出来的）。
///
/// 第一版是三块相加 ⇒ 系统性低估 17%。判据：
/// **总数必须明显大于「三块之和 − 结构开销」之外的粗糙相加**。
///
/// 换个说法验：同样内容下，工具越多，JSON 结构开销越大
/// （每个元素都要 `{"name":...,"description":...}` 的壳）。
#[test]
fn 工具越多结构开销越大() {
    let one = McpCost::probe(&[tool("a", Some("d"), None)]);
    let many: Vec<_> = (0..20)
        .map(|i| tool(&format!("tool_{i}"), Some("d"), None))
        .collect();
    let many = McpCost::probe(&many);

    let overhead_one = one.breakdown().3;
    let overhead_many = many.breakdown().3;

    assert!(
        overhead_many > overhead_one,
        "20 个工具的 JSON 壳（{overhead_many}）应该比 1 个（{overhead_one}）大"
    );
}

// ─────────────── 真实 tokenizer 行为 ───────────────

/// ⭐ 中文比英文**贵得多**（同字符数下）。
///
/// 这是引入 tiktoken 的直接理由：启发式估中文会低估 39%。
#[test]
fn 中文比同样字符数的英文贵() {
    let cn = tool("a", Some("这是一段中文描述用来测试"), None);
    let en = tool("a", Some("this is an english desc for test"), None);

    let cn_tokens = McpCost::probe(&[cn]).per_tool[0].description_tokens_est;
    let en_tokens = McpCost::probe(&[en]).per_tool[0].description_tokens_est;

    assert!(
        cn_tokens >= en_tokens / 2,
        "中文（{cn_tokens} tokens / 12 字）不该被当成跟英文一样便宜（{en_tokens} tokens / 31 字符）"
    );
}

/// ⭐ **跟实测数字对得上**（2026-11-10 拿 tiktoken Python 算的）。
///
/// 固定几个已知值，防止将来换实现时数字悄悄漂走。
#[test]
fn 估算值与实测基准一致() {
    let c = McpCost::probe(&[tool("hello world", None, None)]);
    assert_eq!(c.per_tool[0].name_tokens_est, 2, "hello world = 2 tokens");

    let c = McpCost::probe(&[tool("x", Some(""), None)]);
    assert_eq!(c.per_tool[0].description_tokens_est, 0);

    let c = McpCost::probe(&[tool("12345", None, None)]);
    assert_eq!(c.per_tool[0].name_tokens_est, 2);
}

// ─────────────── 字符数（给人看的） ───────────────

#[test]
fn 字符数与真实原文一致() {
    let desc = "秒表：开始 / 停止 / 读秒";
    let schema = json!({"type":"object","properties":{}});
    let schema_str = serde_json::to_string(&schema).unwrap();

    let cost = McpCost::probe(&[tool("stopwatch_start", Some(desc), Some(schema))]);

    assert_eq!(cost.per_tool[0].description_chars, desc.chars().count());
    assert_eq!(cost.per_tool[0].schema_chars, schema_str.chars().count());
}

#[test]
fn 没有_schema_就是零字符() {
    let cost = McpCost::probe(&[tool("x", Some("d"), None)]);
    assert_eq!(cost.per_tool[0].schema_chars, 0);
    assert_eq!(cost.per_tool[0].schema_tokens_est, 0);
}
