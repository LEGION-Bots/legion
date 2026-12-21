//! **固定前缀预算实测** —— #718 的三个「没做的事」。
//!
//! ```bash
//! cargo run -q -p legion-ides --example prompt_prefix_budget -- <gitea.toml 路径>
//! ```
//!
//! ## 它补的是什么
//!
//! #718 里 ade 量到了内置工具 10,027 / guidance 969，但留了三处空白：
//!
//! | 空白 | 为什么重要 | 这里怎么补 |
//! |---|---|---|
//! | MCP attach 后真实 token（≈7,900 是**线性推算**） | 它是「动态那一半」，一次 attach 可能 +8k | 走**真 loader + 真 McpClient** 连真 server，`tools/list` 拿真清单再量 |
//! | identity + whereabouts 没量 | 固定前缀的另外两项 | 调生产同一个 `system_prompt_for`，按节切出来量 |
//! | 54 vs 15 的来源 | 差 3.6 倍 ≈ 5,700 token，说不清就没法做预算 | 量「全量 54」和「只读子集」各多少 —— 口径混淆会直接给出两个数 |
//!
//! ## ⚠️ 用的是**生产的尺子和生产的装配**
//!
//! | 段 | 调的谁 |
//! |---|---|
//! | 内置工具 | `legion_toolset(ToolDeps::new(full_scope))` —— 跟 `list_toolset.rs` 同一个装配入口 |
//! | token | `McpCost::probe` —— MCP 那边在用的同一把尺子（真 `cl100k_base`） |
//! | system prompt | `legion_ides::system_prompt_for` |
//! | MCP server | `loader::load_one` + `transport::from_config` + `McpClient::connect` |
//!
//! 复刻「我以为装了什么」和量「真装了什么」是两件事 —— 这条走真路径。
//!
//! ## ⚠️ 为什么要 `stack_size(256MB)`
//!
//! debug build 下 tiktoken 的 BPE 构造 + serde_json 递归会**爆栈**
//! （#718 里 ade 踩过，如实记在这）。所以整个 main 跑在一个大栈线程里。

use std::path::Path;
use std::sync::Arc;

use legion_core::domain::agent::ToolDescriptor;
use legion_core::mcp::{loader, transport};
use legion_core::{McpClient, McpCost};
use legion_ides::memory_view::LegionMemoryView;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};

fn main() {
    // ⚠️ 大栈线程：见文件头
    let h = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(run)
        .expect("起线程");
    h.join().expect("probe 线程 panic");
}

fn run() {
    let cfg_path = std::env::args()
        .nth(1)
        .expect("用法：prompt_prefix_budget <gitea.toml>");

    println!("═══ ① 内置工具（复现 10,027）═══");
    let builtin = measure_builtin();

    println!("\n═══ ② system prompt 分段（identity / whereabouts / guidance）═══");
    let prompt_tokens = measure_system_prompt();

    println!("\n═══ ③ MCP server 真实工具成本 ═══");
    measure_mcp(Path::new(&cfg_path), builtin, prompt_tokens);
}

/// 跟 `list_toolset.rs` 同源的「满配」scope。
///
/// ⚠️ 必须满配：`legion_mcp` 和记忆三件套是条件性工具，`bare` scope 下根本不装。
fn full_scope(home: &Path) -> LegionScope {
    use std::sync::Mutex;
    LegionScope::bare(home).with_agent("__probe__").with_mcp(
        Arc::new(Mutex::new(legion_ides::mcp_registry::McpRegistry::new())),
        Arc::new(Mutex::new(legion_core::McpManager::new())),
        home.join("mcp"),
    )
}

fn probe_memory() -> LegionMemoryView {
    let store: Arc<dyn ides_core::gnm::Store> = Arc::new(ides_core::gnm::InMemoryStore::new());
    LegionMemoryView::new(store)
}

fn measure_builtin() -> usize {
    let home = std::env::temp_dir().join(format!(
        "legion-prefix-budget-builtin-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&home).expect("建临时家");
    let set = legion_toolset(ToolDeps::new(full_scope(&home)).with_memory(probe_memory()));

    // `ToolSpec.parameters` 是 JSON 字符串 —— 反序列化回 `input_schema`，
    // 这样 `McpCost::probe` 拿到的是**真的会进 context 的形状**。
    let descs: Vec<ToolDescriptor> = set
        .specs()
        .into_iter()
        .map(|s| ToolDescriptor {
            name: s.name,
            description: Some(s.description),
            input_schema: serde_json::from_str(&s.parameters).ok(),
            ui_resource: None,
            icons: vec![],
            visibility: None,
            entrypoints: None,
        })
        .collect();

    let cost = McpCost::probe(&descs);
    let (name, desc, schema, overhead) = cost.breakdown();
    println!("工具 {} 条", descs.len());
    println!("  合计        {}", cost.tools_tokens_est);
    println!("  description {}", desc);
    println!("  schema      {}", schema);
    println!("  name        {}", name);
    println!("  JSON 结构   {}", overhead);

    let mut rows: Vec<_> = cost
        .per_tool
        .iter()
        .map(|t| {
            (
                t.name.clone(),
                t.description_tokens_est,
                t.schema_tokens_est,
                t.description_tokens_est + t.schema_tokens_est + t.name_tokens_est,
            )
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.3));
    println!("\n  最贵的 6 条：");
    for (n, d, s, tot) in rows.iter().take(6) {
        println!(
            "    {:<20} desc {:>4}  schema {:>4}  合计 {:>5}",
            n, d, s, tot
        );
    }

    cost.tools_tokens_est
}

fn measure_system_prompt() -> usize {
    let home = std::env::temp_dir().join(format!(
        "legion-prefix-budget-sysprompt-{}",
        std::process::id()
    ));
    let spec = legion_core::AgentSpec::new(
        legion_core::domain::agent::AgentIdentity {
            id: "probe".into(),
            home: home.clone(),
            workspace: home.clone(),
        },
        home.join("config.toml"),
        Vec::new(),
        Vec::new(),
        None,
    );
    let prompt = legion_ides::system_prompt_for(&spec);

    println!("整份 system prompt：{} 字符", prompt.chars().count());
    println!("  ≈ {} token（cl100k 口径，按段累加）", tokens(&prompt));

    // 按 `\n## ` 切节 —— guidance 的五节都在这个形状下，identity / whereabouts 也是
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut cur_title = String::from("(开头)");
    let mut cur = String::new();
    for line in prompt.lines() {
        if let Some(t) = line.strip_prefix("## ") {
            parts.push((cur_title.clone(), std::mem::take(&mut cur)));
            cur_title = t.trim().to_string();
            cur.push_str(line);
            cur.push('\n');
        } else {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    parts.push((cur_title, cur));

    let mut total = 0usize;
    for (title, body) in &parts {
        let n = tokens(body);
        // 只打大块，省得刷屏
        if n >= 20 {
            total += n;
            println!("  {:<40} {:>6}", short(title), n);
        }
    }
    println!(
        "  ---- 上面各节合计 {}（⚠️ 每节单独量都带一份 JSON 包装开销，不是可加真值）",
        total
    );

    /*
     * ⭐ 整块量 —— 上面按节切开的数字**不能相加**：
     * `tokens()` 每次走 `McpCost::probe`，而 probe 会把内容包成
     * `[{"name":"x","description":…}]` ⇒ 每调一次多 ~10 token。
     * 7 节就差 ~70。要报给人看的数，得按**真实边界整块量**一次。
     */
    let head = prompt.split("\n## 你在哪").next().unwrap_or("");
    let where_ab = prompt
        .split("\n## 你在哪")
        .nth(1)
        .and_then(|rest| rest.split("\n## 关于工具调用").next())
        .map(|s| format!("## 你在哪{s}"))
        .unwrap_or_default();
    let guide = prompt
        .split("\n## 关于工具调用")
        .nth(1)
        .map(|s| format!("## 关于工具调用{s}"))
        .unwrap_or_default();

    println!("\n  整块量（真实边界，可相加）：");
    println!("    identity 开头      {:>5}", tokens(head));
    println!("    whereabouts 在哪    {:>5}", tokens(&where_ab));
    println!("    guidance 五节      {:>5}", tokens(&guide));
    println!(
        "    ——三块相加        {:>5}（整份单量 {}）",
        tokens(head) + tokens(&where_ab) + tokens(&guide),
        tokens(&prompt)
    );

    // ⭐ 返回值用**整份单量**，不是三块相加 —— 后者每块都带一份 JSON 包装开销
    tokens(&prompt)
}

fn measure_mcp(cfg_path: &Path, builtin: usize, prompt_tokens: usize) {
    let (cfg, warnings) = match loader::load_one(cfg_path) {
        Ok(v) => v,
        Err(e) => {
            println!("读配置失败：{e}");
            return;
        }
    };
    for w in warnings {
        println!("  ⚠️ {w}");
    }
    println!(
        "server = {} / agent 域过滤 include={:?} exclude={:?}",
        cfg.name, cfg.tools_filter.include, cfg.tools_filter.exclude
    );

    let tr = match transport::from_config(&cfg.transport) {
        Ok(t) => t,
        Err(e) => {
            println!("建传输失败：{e}");
            return;
        }
    };
    let mut client = McpClient::new(tr);
    if let Err(e) = client.connect() {
        println!("connect 失败：{e}");
        return;
    }
    let tools = match client.list_tools() {
        Ok(t) => t,
        Err(e) => {
            println!("tools/list 失败：{e}");
            return;
        }
    };

    println!("server 自报 {} 条工具", tools.len());

    // ① agent 域过滤之后（这次 config 没写 include/exclude ⇒ 全量）
    let visible: Vec<ToolDescriptor> = tools
        .iter()
        .filter(|t| cfg.tools_filter.allows(&t.name) && t.is_agent_visible())
        .cloned()
        .collect();
    let cost = McpCost::probe(&visible);
    let (n, d, s, o) = cost.breakdown();
    println!(
        "\n  过滤后 {} 条 ⇒ 合计 {} token（desc {} / schema {} / name {} / 结构 {}）",
        visible.len(),
        cost.tools_tokens_est,
        d,
        s,
        n,
        o
    );

    // ② 如果只挂「只读子集」—— 也就是 #718 里那 15 条的形状
    //    （判据：名字里不含 create_/delete_/update_/write 这类动作后缀）
    let read_only: Vec<ToolDescriptor> = visible
        .iter()
        .filter(|t| {
            let n = &t.name;
            !(n.starts_with("create_")
                || n.starts_with("delete_")
                || n.starts_with("update_")
                || n.ends_with("_write")
                || n == "fork_repo")
        })
        .cloned()
        .collect();
    let ro = McpCost::probe(&read_only);
    println!(
        "  只读子集 {} 条 ⇒ 合计 {} token",
        read_only.len(),
        ro.tools_tokens_est
    );

    // ③ 12k 那条闸门线（#718 的选项 D）—— 全量挂上会不会撞。
    //    ⚠️ 不把这些数字写进代码（两个事实源必然漂）。
    let total = builtin + prompt_tokens + cost.tools_tokens_est;
    println!(
        "\n  固定前缀合计：内置 {} + system prompt {} + 这个 server {} = {}",
        builtin, prompt_tokens, cost.tools_tokens_est, total
    );
    println!("  （#718 提的闸门线是 12,000）");

    drop(client);
}

fn tokens(s: &str) -> usize {
    // 用生产同一把尺子：借一个只有 description 的 descriptor 走 McpCost::probe
    // ⚠️ 不自己调 tiktoken —— 两把尺子会让两个数不可比（#718 的判据）
    McpCost::probe(&[ToolDescriptor {
        name: "x".into(),
        description: Some(s.to_string()),
        input_schema: None,
        ui_resource: None,
        icons: vec![],
        visibility: None,
        entrypoints: None,
    }])
    .tools_tokens_est
}

fn short(t: &str) -> String {
    let t = t.replace('\n', " ");
    if t.chars().count() > 38 {
        t.chars().take(38).collect::<String>() + "…"
    } else {
        t
    }
}
