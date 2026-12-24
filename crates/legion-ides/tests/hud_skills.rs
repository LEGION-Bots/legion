//! **感知块里的 skills 清单** —— 端到端接线验收（issue #765）。
//!
//! # 这批测试守什么
//!
//! `SkillSensor` / `FsSkillSource` 自己的行为在 `legion-core::sensing` 的单测里验
//! （临时目录 + 假 source，快）。这里验的是**另一件容易漏的事**：
//!
//! > **`SensingTarget` 带了 `skills_root` ⇒ 那一段真的进 prompt 了吗？**
//!
//! ⚠️ 这正是坑⑦（`with_mount_source` 漏调）的同款：sensor 写好了、单测全绿，
//! 但装配时没人往传感器列表里塞它 ⇒ agent 永远不知道自己有工具书，
//! **而且不报错**（HUD 看起来跟「真的一本没装」一模一样）。
//!
//! 判据（坑⑦ 的原话）：**零件绿 ≠ 装配通。**
//!
//! # 为什么还必须验顺序
//!
//! skills 排在 mcp **之前**是 prompt cache 的要求（装 skill 是天级，mcp 开 tab 就变）。
//! 那条在 `SensingHook` 的单测里钉过一次，但那是拿 `fixed()` 假 sensor 钉的 ——
//! 这里用的是**真 sensor + 真路径**，走的是 `install_sensing` 那条装配线。

use std::sync::Arc;

use ides_core::hook::Stage;
use ides_core::{FakeLlm, TurnCtx};
use legion_core::sensing::{MemoryActiveAgent, MemoryUserPresence};
mod common;

use common::agent_for_test;
use legion_core::skill_shelf::SkillShelf;
use legion_ides::assembly::SensingTarget;
use legion_ides::open_memory_in_ram;

fn fake_llm() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![]))
}

/// 造一个临时 skills 根，铺几本 `SKILL.md`。
///
/// 返回 `TempDir` —— **必须持有到断言结束**，否则目录提前被删。
fn skills_dir(specs: &[(&str, &str)]) -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("造临时目录");
    for (name, desc) in specs {
        let dir = d.path().join(name);
        std::fs::create_dir_all(&dir).expect("建 skill 目录");
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {desc}\n---\n\n正文\n"),
        )
        .expect("写 SKILL.md");
    }
    d
}

/// 造一个 agent，跑完 TurnStart 的 hook，返回**渲染后的完整对话文本**。
///
/// ⚠️ 用 `for_request()` 而不是 `system_prompt()` —— 理由见 `hud_mcp.rs` 里同名函数：
/// 感知块走 `push_tail`，盯 `system_prompt()` 会漏掉整条 tail。
async fn prompt_with_skills(skills_root: Option<std::path::PathBuf>) -> String {
    prompt_with_shelf(skills_root.map(SkillShelf::new)).await
}

/// 同上，但传的是整个**架子**（#4 生态根 / 随包内置根都从这里进）。
///
/// ⚠️ 参数从「两个根」改成一个架子：`SensingTarget` 自己也只剩一个
/// `skill_shelf` 字段了 —— 拼接发生在 `legion_core::skill_shelf`，不在这里。
async fn prompt_with_shelf(skill_shelf: Option<SkillShelf>) -> String {
    let memory = open_memory_in_ram(fake_llm());
    let assembled = agent_for_test(
        fake_llm(),
        "BASE",
        memory,
        common::temp_home("legion-hud-skills-ws-"),
    )
    .sensing(SensingTarget {
        agent_id: "t1".to_string(),
        active_agent: Arc::new(MemoryActiveAgent::new()),
        todo_source: None,
        board_source: None,
        // #155：这些测试不测在场感知 ⇒ 内存实现（默认 Unknown，不注入）
        user_presence: Arc::new(MemoryUserPresence::new()),
        // 这个测试不测 MCP ⇒ 留空
        mcp_inventory: None,
        agent_roster: None,
        agent_activity: None,
        agent_memory: None,
        skill_shelf,
        // #859：这个测试不测语言 ⇒ 留空（`install_sensing` 会 warn，不影响断言）
        preferences_root: None,
        workbench_context: None,
    })
    .build();

    let mut ctx = TurnCtx::new(1, "q", "BASE");
    assembled
        .agent
        .hooks()
        .at(Stage::TurnStart, &mut ctx)
        .await
        .expect("TurnStart hook 不该失败");
    ctx.for_request()
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// ⭐⭐ **主验收**：给了 `skills_root` ⇒ 清单真的进 prompt。
#[tokio::test]
async fn skills_reach_the_prompt() {
    let d = skills_dir(&[
        ("verify-discipline", "怎么确保你以为的绿是真绿"),
        ("gitea-pr-loop", "从 issue 到合并的完整交付闭环"),
    ]);

    let p = prompt_with_skills(Some(d.path().to_path_buf())).await;

    assert!(
        p.contains("skills（2 本"),
        "skills 清单没进 prompt —— 装配线断了（`with_skills_root` 漏调？）。\n实际：\n{p}"
    );
    assert!(
        p.contains("- verify-discipline — 怎么确保你以为的绿是真绿"),
        "第一本的「名字 — 首句」没出现。\n实际：\n{p}"
    );
    assert!(
        p.contains("- gitea-pr-loop — 从 issue 到合并的完整交付闭环"),
        "第二本没出现。\n实际：\n{p}"
    );
    // 根路径必须给 —— 不给的话 agent 知道名字也不知道去哪 read
    assert!(
        p.contains(&d.path().display().to_string()),
        "清单里没给根路径，agent 拼不出 SKILL.md 的位置。\n实际：\n{p}"
    );
}

/// ⚠️ **负向**：`skills_root = None` ⇒ 没有 skills 段（也不许崩）。
///
/// 这条同时证明上一条**不是恒真** —— 如果 sensor 无条件产出，这里也会出现。
#[tokio::test]
async fn no_skills_root_means_no_skills_section() {
    let p = prompt_with_skills(None).await;

    assert!(
        !p.contains("skills（"),
        "没传 skills_root 却出现了清单 —— 那是凭空编的。\n实际：\n{p}"
    );
    // 但不能整体崩：基础感知行（版本 / 平台 / 时间）还在
    assert!(
        p.contains("legion:"),
        "感知块整个没了 —— 这不是「没有 skills」，是 hook 挂了。\n实际：\n{p}"
    );
}

/// ⭐ **顺序**：skills 必须排在 `mcp manager:` **之前**（prompt cache）。
///
/// ## ⚠️ 这条测的是「装配出来的顺序」，不是 `with_skills` 本身
///
/// `with_skills` 的单测给的是假 sensor；这里走 `install_sensing` ——
/// 如果哪天有人在装配里把 skills 挪到 mcp 后面，这条会红。
#[tokio::test]
async fn skills_sit_before_mcp_in_the_prompt() {
    // 同时给 skills 和 mcp，才比得出来先后
    let d = skills_dir(&[("alpha", "第一本")]);
    let memory = open_memory_in_ram(fake_llm());
    let assembled = agent_for_test(
        fake_llm(),
        "BASE",
        memory,
        common::temp_home("legion-hud-skills-order-"),
    )
    .sensing(SensingTarget {
        agent_id: "t1".to_string(),
        active_agent: Arc::new(MemoryActiveAgent::new()),
        todo_source: None,
        board_source: None,
        // #155：这些测试不测在场感知 ⇒ 内存实现（默认 Unknown，不注入）
        user_presence: Arc::new(MemoryUserPresence::new()),
        mcp_inventory: Some(Arc::new(OneServerInventory)),
        agent_roster: None,
        agent_activity: None,
        agent_memory: None,
        skill_shelf: Some(SkillShelf::new(d.path().to_path_buf())),
        // #859：这个测试不测语言 ⇒ 留空
        preferences_root: None,
        workbench_context: None,
    })
    .build();

    let mut ctx = TurnCtx::new(1, "q", "BASE");
    assembled
        .agent
        .hooks()
        .at(Stage::TurnStart, &mut ctx)
        .await
        .expect("TurnStart hook 不该失败");
    let p = ctx
        .for_request()
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    // ⚠️ 空的 MCP 清单不渲染（`McpSensor` 的常态分支）⇒ 这条比不出来。
    //    所以先确认 mcp 段**确实在**，否则下面的位置比较就是恒等式。
    assert!(
        p.contains("mcp manager:"),
        "前置条件不成立：`mcp manager:` 没出现，这条顺序测试没有意义。\n实际：\n{p}"
    );

    let skills_pos = p.find("skills（").expect("skills 段在");
    let mcp_pos = p.find("mcp manager:").expect("mcp 段在");
    assert!(
        skills_pos < mcp_pos,
        "skills 必须排在 mcp 之前（装 skill 是天级、mcp 开 tab 就变）\n实际：\n{p}"
    );
}

/// ⭐⭐ **生态架装配验收**（#4）—— 两个根 ⇒ prompt 里两段，各带自己的根。
///
/// ## ⚠️ 这条守的是「接线断了不报错」
///
/// `SensingTarget.skill_shelf` 漏传的表现是 **少一段 prompt** ——
/// HUD 里跟「那台机器真的一本生态 skill 都没装」**完全一样**。
/// 也就是坑⑦ 的老形状：零件绿 ≠ 装配通。
#[tokio::test]
async fn agents_shelf_reaches_the_prompt_as_its_own_section() {
    let main = skills_dir(&[("legion-one", "主根的")]);
    let eco = skills_dir(&[("animate", "生态的")]);

    let p = prompt_with_shelf(Some(
        SkillShelf::new(main.path().to_path_buf()).with_ecosystem(eco.path().to_path_buf()),
    ))
    .await;

    assert!(p.contains("skills（1 本"), "主根那一段没了。\n实际：\n{p}");
    assert!(
        p.contains(&main.path().display().to_string()),
        "主根路径没了。\n实际：\n{p}"
    );
    assert!(
        p.contains("skills ecosystem（1 本"),
        "生态架那段没进 prompt —— `with_agents_skills_root` 漏调？\n实际：\n{p}"
    );
    assert!(
        p.contains(&eco.path().display().to_string()),
        "生态架的根没写进去 —— agent 拿着 animate 也不知道去哪 read。\n实际：\n{p}"
    );
    assert!(
        p.contains("- animate — 生态的"),
        "生态架里的那本没列出来。\n实际：\n{p}"
    );
}

/// ⭐⭐ **内置根**（随安装包附赠）—— 它跟生态根是**两个槽**，各出自己那一段。
///
/// ## ⚠️ 这条守的是「内置那一批静默不出现」
///
/// 内置根只由壳能算（`resource_dir()/skills`），所以壳里漏装
/// `with_builtin` 时，agent 那边看到的就是「没有说明书」—— 跟「这一版真的
/// 没附书」长得一模一样，不报错。
///
/// ⚠️ 同时守一件事：内置根和生态根**不合并成一段**。合并了的话 agent 会
/// 跑到 `~/.agents/skills` 去找一本只在 resource 里的书，而那本书
/// 安装完才不会变。
#[tokio::test]
async fn builtin_shelf_reaches_the_prompt_as_its_own_section() {
    let main = skills_dir(&[("legion-one", "主根的")]);
    let builtin = skills_dir(&[("how-to-use-legion", "内置的")]);

    let p = prompt_with_shelf(Some(
        SkillShelf::new(main.path().to_path_buf()).with_builtin(builtin.path().to_path_buf()),
    ))
    .await;

    assert!(
        p.contains("skills builtin（1 本"),
        "内置根那段没进 prompt —— `SkillShelf::with_builtin` 或\
         `SkillRoot::builtin` 的标签错了？\n实际：\n{p}"
    );
    assert!(
        p.contains(&builtin.path().display().to_string()),
        "内置根的路径没写进去。\n实际：\n{p}"
    );
    assert!(
        p.contains("- how-to-use-legion — 内置的"),
        "内置那本没列出来。\n实际：\n{p}"
    );
    // ⚠️ 不能跟主根混成一段（那会让 agent 去错目录找）。
    assert!(
        p.contains("skills（1 本") && p.contains("skills builtin（1 本"),
        "主根和内置必须各占一段。\n实际：\n{p}"
    );
}

/// 一个「有 server」的假清单 —— 空的不会渲染，顺序就比不出来了。
struct OneServerInventory;

impl legion_core::sensing::McpInventorySource for OneServerInventory {
    fn inventory(&self, _agent_id: &str) -> Vec<legion_core::sensing::McpEntry> {
        vec![legion_core::sensing::McpEntry {
            id: "placeholder".to_string(),
            state: legion_core::sensing::McpState::Ready { tools: 1 },
            attached: 1,
            owner: None,
            description: None,
            title: None,
            tools: vec![],
        }]
    }
}
