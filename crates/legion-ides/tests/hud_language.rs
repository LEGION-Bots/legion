//! **感知块里的语言偏好** —— 端到端接线验收（issue #859）。
//!
//! # 这批测试守什么
//!
//! `LanguageSensor` / `resolve_language` 的行为在 `legion-core::sensing` 的单测里验
//! （纯函数 + 假 source，快）。这里验的是**另一件容易漏的事**：
//!
//! > **`SensingTarget` 带了 `preferences_root` ⇒ 那一行真的进 prompt 了吗？**
//!
//! ⚠️ 坑⑦（`with_mount_source` 漏调）的同款：sensor 写好了、单测全绿，但装配时
//! 没人往传感器列表里塞它 ⇒ agent 永远不知道自己该说什么语言，**而且不报错**。
//!
//! # ⚠️ 这批测试**不依赖跑测机的语言**
//!
//! 显式设置（`{"language":"zh"}`）那条天然不依赖 —— 用户的选择盖过系统值。
//! 「跟随系统」那条改成断言 **`system` 不许原样透传**，而不是断言某个具体语言：
//! 断言 `== "zh"` 的话，CI 上的 `en-US` 机器会红，而本地 zh-CN 全绿 ——
//! 那正是前端 `i18n` 踩过的那条（模块 import 期读宿主语言，CI 8 条红）。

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

/// 造一个临时 data 根，铺一份 `preferences.json`。
///
/// 返回 `TempDir` —— **必须持有到断言结束**，否则目录提前被删。
fn prefs_dir(json: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("造临时目录");
    std::fs::write(d.path().join("preferences.json"), json).expect("写 preferences.json");
    d
}

/// 造一个 agent，跑完 TurnStart 的 hook，返回**渲染后的完整对话文本**。
///
/// ⚠️ 用 `for_request()` 而不是 `system_prompt()` —— 感知块走 `push_tail`，
/// 盯 `system_prompt()` 会漏掉整条 tail（`hud_mcp.rs` 里有同一条理由）。
async fn prompt_with_prefs(preferences_root: Option<std::path::PathBuf>) -> String {
    let memory = open_memory_in_ram(fake_llm());
    let assembled = agent_for_test(
        fake_llm(),
        "BASE",
        memory,
        common::temp_home("legion-hud-language-"),
    )
    .sensing(SensingTarget {
        agent_id: "t1".to_string(),
        active_agent: Arc::new(MemoryActiveAgent::new()),
        todo_source: None,
        board_source: None,
        // #155：这些测试不测在场感知 ⇒ 内存实现（默认 Unknown，不注入）
        user_presence: Arc::new(MemoryUserPresence::new()),
        mcp_inventory: None,
        agent_roster: None,
        agent_activity: None,
        agent_memory: None,
        skill_shelf: None,
        preferences_root,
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

/// ⭐ 端到端：显式设置的语言真的进 prompt，且**裁成基语言**。
#[tokio::test]
async fn language_line_reaches_the_prompt() {
    // 存的是完整标签（`preferences` 那边刻意保真），感知要的是基语言。
    let d = prefs_dir(r#"{"language":"zh-Hans-CN"}"#);
    let p = prompt_with_prefs(Some(d.path().to_path_buf())).await;

    assert!(
        p.contains("language_fallback: zh"),
        "语言没进 prompt —— 装配线断了（`with_preferences_root` 漏调？）\n实际：\n{p}"
    );
    // ⚠️ 完整标签漏进来等于「感知吐的是配置值的镜像」—— 它不是。
    assert!(
        !p.contains("zh-Hans-CN"),
        "完整标签透传了，没裁基语言\n实际：\n{p}"
    );
}

/// ⭐⭐ 「跟随系统」端到端：`system` **一个字都不许进 prompt**。
///
/// 判据：模型读到 `language_fallback: system` 会把它当成一个真实语言，不会报错。
///
/// ⚠️ 断言的是「不是 system」+「像语言」，**不是**「等于 zh」——
/// 后者会让这条测试的成败取决于跑测机的 `LANG`。
#[tokio::test]
async fn follow_system_never_leaks_the_literal_system() {
    let d = prefs_dir(r#"{"language":"system"}"#);
    let p = prompt_with_prefs(Some(d.path().to_path_buf())).await;

    assert!(
        !p.contains("language_fallback: system"),
        "`system` 原样透传了 —— 解析那一步没做\n实际：\n{p}"
    );

    // 这一行**在不在**取决于本机 `sys_locale` 有没有值得报的值（`LANG=C` 的
    // 容器里它应该干脆不出现）。在的话必须是 2~3 位小写字母。
    if let Some(rest) = p.split("language_fallback: ").nth(1) {
        let value: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
        assert!(
            (2..=3).contains(&value.len()) && value.chars().all(|c| c.is_ascii_lowercase()),
            "出现了不像语言的基语言值：{value:?}\n实际：\n{p}"
        );
    }
}

/// ⭐ 顺序：`language_fallback` 必须排在 `skills（` **之前**（prompt cache）。
///
/// ## ⚠️ 这条测的是「装配出来的顺序」，不是 `with_language` 本身
///
/// `with_language` 的单测给的是假 sensor；这里走 `install_sensing` ——
/// 如果哪天有人在装配里把语言挪到 skills 后面，这条会红。
#[tokio::test]
async fn language_sits_before_skills_in_the_prompt() {
    // 同时给语言和 skills，才比得出来先后。
    let lang = prefs_dir(r#"{"language":"zh"}"#);
    let skills = tempfile::tempdir().expect("造临时 skills 目录");
    let book = skills.path().join("alpha");
    std::fs::create_dir_all(&book).expect("建 skill 目录");
    std::fs::write(
        book.join("SKILL.md"),
        "---\nname: alpha\ndescription: 第一本\n---\n\n正文\n",
    )
    .expect("写 SKILL.md");

    let memory = open_memory_in_ram(fake_llm());
    let assembled = agent_for_test(
        fake_llm(),
        "BASE",
        memory,
        common::temp_home("legion-hud-language-order-"),
    )
    .sensing(SensingTarget {
        agent_id: "t1".to_string(),
        active_agent: Arc::new(MemoryActiveAgent::new()),
        todo_source: None,
        board_source: None,
        // #155：这些测试不测在场感知 ⇒ 内存实现（默认 Unknown，不注入）
        user_presence: Arc::new(MemoryUserPresence::new()),
        mcp_inventory: None,
        agent_roster: None,
        agent_activity: None,
        agent_memory: None,
        skill_shelf: Some(SkillShelf::new(skills.path().to_path_buf())),
        preferences_root: Some(lang.path().to_path_buf()),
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

    // ⚠️ 先确认 skills 段**确实在**，否则下面的位置比较没有意义。
    assert!(
        p.contains("skills（"),
        "前置条件不成立：`skills（` 没出现，这条顺序测试没有意义。\n实际：\n{p}"
    );

    let lang_pos = p.find("language_fallback: ").expect("语言段在");
    let skills_pos = p.find("skills（").expect("skills 段在");
    assert!(
        lang_pos < skills_pos,
        "language 必须排在 skills 之前（改设置才变 < 装一本才变）\n实际：\n{p}"
    );
}
