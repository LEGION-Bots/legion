//! 手验：把授权表摊开看一遍 —— 「哪些拦、哪些放、为什么」。
//!
//! 用法：`cargo run -p legion-core --example authority_demo`
//!
//! 这个 demo 不是测试（测试在 tests/authority.rs），是**给人看的** ——
//! 授权表要解决的是**审计环节**，那就得能一眼看明白。

use legion_core::{AuthorityTable, Principal, ToolHints, ToolPolicy, ToolRef};

fn line() {
    println!("{}", "─".repeat(72));
}

fn main() {
    let mut table = AuthorityTable::new();

    // ---- 人类配表（只有人类能改）----
    let 阿呆 = "adai";
    let 管家 = "manager";

    let 发布 = ToolRef::new("自媒体工作台", "publish_post"); // 危险不可逆 ✓
    let 看行情 = ToolRef::new("股票工作台", "quote"); // 只读，拦了收益为负 ✗
    let 买入 = ToolRef::new("股票工作台", "buy"); // 危险不可逆 ✓
    let 删草稿 = ToolRef::new("自媒体工作台", "delete_draft"); // 房间内，房东不管 ✗

    table
        .grant(&Principal::Human, 阿呆, 发布.clone(), ToolPolicy::Ask)
        .unwrap();
    table
        .grant(&Principal::Human, 阿呆, 看行情.clone(), ToolPolicy::Allow)
        .unwrap();
    table
        .grant(&Principal::Human, 阿呆, 买入.clone(), ToolPolicy::Ask)
        .unwrap();
    // ⚠️ 故意**不给**「删草稿」配 —— 它也**不该**配（房间内的事）

    println!("\n⭐ 授权表（谁 + 哪条工作台工具 → 允许/审批/禁止）\n");
    println!("{:<8} {:<28} 策略", "给谁", "哪条工具");
    line();
    for g in table.grants() {
        println!("{:<8} {:<28} {}", g.agent, g.tool.to_string(), g.policy);
    }

    println!("\n⭐ 判定（管的是工作台工具；agent 自己的 tools 不在此列）\n");
    line();
    for (label, agent, tool) in [
        ("危险不可逆 → 要审批", 阿呆, &发布),
        ("只读行情   → 放行", 阿呆, &看行情),
        ("危险不可逆 → 要审批", 阿呆, &买入),
        ("房间内的活（不配就是不给）→ 拒绝", 阿呆, &删草稿),
        (
            "没配过的台 → 拒绝",
            阿呆,
            &ToolRef::new("某个第三方台", "something"),
        ),
        ("换个人     → 拒绝", "er", &发布),
    ] {
        println!("  {:<34} {}", label, table.decide(agent, tool));
    }

    println!("\n⭐ 自授防线：agent 改不了表（连表达都没有，只会被拒）\n");
    line();
    let r = table.grant(
        &Principal::Agent(管家.into()),
        管家,
        发布.clone(),
        ToolPolicy::Allow,
    );
    println!(
        "  管家想给自己开「发布」→ {}",
        match r {
            Ok(()) => "居然成功了（不该发生！）".to_string(),
            Err(e) => e.to_string(),
        }
    );
    println!("  结果：{}", table.decide(管家, &发布));

    println!("\n⭐ server 自报的提示：只影响「建议默认值」，不进决策\n");
    line();
    let 自称只读 = ToolHints {
        read_only_hint: Some(true),
        destructive_hint: Some(false),
    };
    println!(
        "一个工具自称 readOnlyHint=true → 建议默认值 = {}",
        自称只读.suggest_default()
    );
    println!(
        "但表里没写 ⇒ 判定仍然是 {}",
        table
            .decide(阿呆, &ToolRef::new("第三方台", "read_x"))
            .policy
    );
    println!("（标准原文：这些全是 hints，**绝不能**据此做工具使用决策）");

    println!();
}
