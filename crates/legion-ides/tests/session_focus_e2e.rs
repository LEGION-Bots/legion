//! `set_active_agent` 的**端到端**契约（issue #145 §9.2）。
//!
//! # 这条守什么
//!
//! 前端的 `activeAgent.test.ts` 只验**前半截**（点了左栏 → 确实调了
//! `setActiveAgent(正确 id)`）。
//!
//! ⭐ 这里验**后半截的前半段**：**host 真的把它存下来了**。
//!
//! ```text
//! 前端 invoke ──→ 壳命令 ──→ host.set_active_agent ──→ 状态源
//!                                    ⭐ 这一层
//! ```
//!
//! ⚠️ **还是差最后一截**：「sensor 读到 → 进了 system prompt」。
//! 那一段由 `sensing_e2e.rs` 用真 agent 验（它检查模型收到的 prompt）。
//!
//! 判据：**每层验每层，别拿"上一层的日志绿了"当"整条链路通了"的证据。**

use std::sync::Arc;

use legion_core::sensing::{
    ActiveAgentSource, HostnameSensor, MemoryActiveAgent, PlatformSensor, Sensor,
    SessionFocusSensor, TimeSensor,
};
use legion_ides::sensing_hook::SensingHook;

/// ⭐ 写进去能读出来。
#[test]
fn host_stores_active_agent() {
    // ⚠️ 这里不建真 host（要配 LLM 凭据），只验状态源本身的行为 ——
    //    而 host 的 `set_active_agent` 就是**一行转发**，逻辑全在状态源里。
    let src = MemoryActiveAgent::new();

    assert_eq!(src.active_agent_id(), None, "初始必须是「不知道」");

    src.set(Some("t1"));
    assert_eq!(src.active_agent_id().as_deref(), Some("t1"));

    src.set(Some("t2"));
    assert_eq!(src.active_agent_id().as_deref(), Some("t2"), "切走要更新");

    src.set(None::<String>);
    assert_eq!(src.active_agent_id(), None, "清空 = 又不知道了");
}

/// ⭐⭐ **两个 agent 共享同一份状态源**，各自算出不同的焦点。
///
/// 这就是整个功能的核心理由：t2 必须能知道「用户正在跟 t1 聊」，
/// 而这件事它自己算不出来 —— 必须由平台把同一个事实喂给两边。
#[test]
fn two_agents_see_the_same_truth_differently() {
    let src = Arc::new(MemoryActiveAgent::new());
    let t1 = SessionFocusSensor::new("t1", src.clone());
    let t2 = SessionFocusSensor::new("t2", src.clone());

    use legion_core::sensing::SessionFocus;

    // 用户在看 t1
    src.set(Some("t1"));
    assert_eq!(t1.focus(), SessionFocus::Mine, "t1 应该知道用户就在这儿");
    assert_eq!(
        t2.focus(),
        SessionFocus::Elsewhere,
        "t2 应该知道用户不在这儿"
    );

    // 用户切到 t2
    src.set(Some("t2"));
    assert_eq!(t1.focus(), SessionFocus::Elsewhere);
    assert_eq!(t2.focus(), SessionFocus::Mine, "切过去之后关系必须翻转");

    // ⚠️ 而且 t2 在 Elsewhere 时**真的有产出**（不是"知道了但不说"）
    let out = t2.read();
    assert!(out.is_empty(), "Mine 不产出");

    src.set(Some("t1"));
    let out = t2.read();
    assert_eq!(out.len(), 1, "Elsewhere 必须产出内容");
    assert!(out[0].1.contains("not watching"));
}

/// ⭐⭐ **`Elsewhere` 只能给动作，不能给「平台结构」**（issue #248）。
///
/// # 守的是什么
///
/// 2026-11-08 真机反馈：t1 总觉得「自己会消失」，每次干完活都要写交接卡。
///
/// 根源之一是这句话原来长这样：
///
/// ```text
/// user is in another agent's session (not this one) — they are NOT watching …
/// ```
///
/// 它告诉了 agent 三件**它不需要知道**的事：
/// 「有 session 这个东西」「有别的 agent」「用户在房间之间移动」。
/// agent 拿这个去建模自己的处境，于是自然追问：**那 session 结束时我还在不在？**
///
/// ⭐ 判据：**agent 需要的是「我该做什么」，不是「为什么是这个状态」。**
/// 用户去吃饭 / 看邮件 / 跟别的 agent 聊 —— 动作完全一样：别提问、干完发通知。
///
/// ⚠️ 这条是 2026-10-31「不说是谁」的自然延伸：既然「别的 agent 是谁」不说，
/// 「有别的会话」也不该说 —— 同一类东西（跨房间语义）。
#[test]
fn elsewhere_text_exposes_no_platform_structure() {
    let src = Arc::new(MemoryActiveAgent::new());
    let t2 = SessionFocusSensor::new("t2", src.clone());
    src.set(Some("t1"));

    let text = &t2.read()[0].1;

    // ⭐ 负向：不许出现「别的 agent / 会话」这类平台结构词
    for banned in [
        "another agent",
        "session",
        "another conversation",
        "elsewhere",
        "other agent",
    ] {
        assert!(
            !text.to_lowercase().contains(banned),
            "Elsewhere 的文案泄露了平台结构（出现 {:?}），会诱发 agent 的存在焦虑。\n\
             原文：{text}",
            banned
        );
    }

    // ⭐ 正向：动作必须留着（否则 agent 不知道该干嘛）
    assert!(text.contains("don't ask"), "必须明确说「别提问」：{text}");
    assert!(
        text.contains("notification"),
        "必须给替代动作（干完发通知），不能只给状态：{text}"
    );
}

/// ⚠️⚠️ **「不知道」不能被当成「在别人那」**（这是最危险的一种错）。
///
/// 前端还没上报过（刚启动 / 上报失败）时是 `Unknown`。
/// 若被当成 `Elsewhere`，**正在跟用户聊天的 agent 会不说话** ——
/// 用户看到的是「我发消息它不回」，而日志里一片正常。
#[test]
fn unknown_must_not_becomes_elsewhere() {
    let src = Arc::new(MemoryActiveAgent::new());
    let t1 = SessionFocusSensor::new("t1", src.clone());

    use legion_core::sensing::SessionFocus;
    assert_eq!(
        t1.focus(),
        SessionFocus::Unknown,
        "没上报过 = 不知道，不是「不在」"
    );

    // 而且不产出内容 —— 拿不准的时候不替 agent 判断，让它按默认行事
    assert!(
        t1.read().is_empty(),
        "Unknown 不该注入任何东西（否则等于替它做了判断）"
    );
}

/// 端到端：**agent 收到的对话内容会随焦点变化**。
///
/// ⚠️ 2026-11-19（ides-core#63 / legion#691）：感知块从 system 搬进了 **tail**，
/// 所以看 `system_prompt()` 会**整个看不到它**（session_focus 就在感知块里）。
/// 判据改成看 `for_request()` 渲染出的完整对话。
#[tokio::test]
async fn prompt_changes_with_focus() {
    use ides_core::ctx::TurnCtx;
    use ides_core::Hook;

    // ⭐ 取渲染后的完整对话（system + tail），不是 `system_prompt()`
    fn rendered(ctx: &TurnCtx) -> String {
        ctx.for_request()
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    let src = Arc::new(MemoryActiveAgent::new());
    let sensors: Vec<Arc<dyn Sensor>> = vec![
        Arc::new(PlatformSensor),
        Arc::new(HostnameSensor),
        Arc::new(TimeSensor),
        Arc::new(SessionFocusSensor::new("t1", src.clone())),
    ];
    let hook = SensingHook::new(sensors);

    // ① 用户在看 t1 ⇒ 没有 session_focus 段
    src.set(Some("t1"));
    let mut ctx = TurnCtx::new(1, "q", "BASE");
    hook.apply(&mut ctx).await.unwrap();
    let mine = rendered(&ctx);
    assert!(
        !mine.contains("session_focus"),
        "用户就在这个会话时不该多嘴：\n{mine}"
    );

    // ② 用户切到 t2 ⇒ 出现 session_focus 段，且内容是"别问我"
    src.set(Some("t2"));
    let mut ctx = TurnCtx::new(2, "q", "BASE");
    hook.apply(&mut ctx).await.unwrap();
    let elsewhere = rendered(&ctx);
    assert!(
        elsewhere.contains("session_focus"),
        "用户切走之后必须告诉它：\n{elsewhere}"
    );
    assert!(elsewhere.contains("not watching"));
    assert!(
        elsewhere.contains("notification"),
        "要给替代动作（干完发通知），不能只给个状态：\n{elsewhere}"
    );
    // ⚠️ 进了真 prompt 之后也**不许**出现平台结构词（issue #248）
    assert!(
        !elsewhere.contains("another agent"),
        "prompt 里泄露了「别的 agent」：\n{elsewhere}"
    );

    // ③ 两份 prompt 确实不一样（不是碰巧都带/都不带）
    assert_ne!(mine, elsewhere);
}
