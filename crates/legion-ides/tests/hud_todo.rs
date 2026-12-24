//! `hud_todo.rs` —— 钉住 **TodoSensor 真被装配进 prompt**（2026-12-06）。
//!
//! core 的单测验分桶纯函数（快）。这里验**另一件容易漏的事**：
//! > `SensingTarget` 带了 `todo_source` ⇒ 那条 `todo:` 真的进 prompt 了吗？
//!
//! ⚠️ 坑⑦（`with_mount_source` 漏调）同款：sensor 写好了、单测全绿，但装配
//! 时没人塞进传感器列表 ⇒ agent 永远不知道自己有什么活，**而且不报错**。
//! 这条接线测试就是把「能力完整、入口缺失、CI 抓不到」挡在门外。

use std::sync::Arc;

use ides_core::hook::Stage;
use ides_core::{FakeLlm, TurnCtx};
use legion_core::domain::todo::TodoStatus;
use legion_core::sensing::{MemoryActiveAgent, MemoryUserPresence, TodoBrief, TodoSource};
use legion_ides::assembly::SensingTarget;
use legion_ides::open_memory_in_ram;

mod common;
use common::{agent_for_test, temp_home};

fn fake_llm() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![]))
}

struct FakeTodo(Vec<TodoBrief>);
impl TodoSource for FakeTodo {
    fn related(&self, _agent_id: &str) -> Vec<TodoBrief> {
        self.0.clone()
    }
    fn name(&self) -> &str {
        "fake-todo"
    }
}

/// 造 agent、跑 TurnStart、返回渲染后的对话文本。
async fn prompt_with(source: Option<Arc<dyn TodoSource>>) -> String {
    let assembled = agent_for_test(
        fake_llm(),
        "BASE",
        open_memory_in_ram(fake_llm()),
        temp_home("legion-hud-todo-"),
    )
    .sensing(SensingTarget {
        agent_id: "t1".to_string(),
        active_agent: Arc::new(MemoryActiveAgent::new()),
        todo_source: source,
        board_source: None,
        user_presence: Arc::new(MemoryUserPresence::new()),
        mcp_inventory: None,
        agent_roster: None,
        agent_activity: None,
        agent_memory: None,
        skill_shelf: None,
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

/// 端到端：带 source 时，我的活 + 我建的活 + 纪律文字都进 prompt。
#[tokio::test]
async fn todo_block_reaches_the_prompt() {
    let src = Arc::new(FakeTodo(vec![
        TodoBrief {
            id: "t_fix_login".into(),
            content: "修登录白屏".into(),
            status: TodoStatus::Doing,
            assignee: Some("agent:t1".into()),
            created_by: "user".into(),
        },
        TodoBrief {
            id: "t_note".into(),
            content: "随手记的一句".into(),
            status: TodoStatus::Pending,
            assignee: None,
            created_by: "agent:t1".into(),
        },
    ])) as Arc<dyn TodoSource>;

    let prompt = prompt_with(Some(src)).await;
    assert!(prompt.contains("todo:"), "todo 段进了 prompt");
    assert!(prompt.contains("[在做] 修登录白屏"), "我头上的活进 prompt");
    assert!(
        prompt.contains("未结 1 条（派出去 0 / 便条 1）"),
        "我建的活进 prompt"
    );
    // #1531：我建的未结条目逐条列出来，带状态 + 派给谁 / 便条
    assert!(
        prompt.contains("- [待接单] 随手记的一句"),
        "我建的未结条目逐条列进 prompt"
    );
    assert!(prompt.contains("→ 便条(无人认领)"), "便条标出无人认领");
    assert!(
        prompt.contains("开始处理改 doing，做完改 done"),
        "流程纪律进 prompt"
    );
}

/// 没装 source：不 panic、不注入 todo 段（测试路径的常态）。
#[tokio::test]
async fn no_source_means_no_todo_block() {
    let prompt = prompt_with(None).await;
    assert!(!prompt.contains("todo:"), "没 source 不该有 todo 段");
}
