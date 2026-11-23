//! **闸 2 的下游判据** —— 历史回放里的工具名必须合法，而库里的 raw 一个字不能改。
//!
//! # 这条为什么在 legion 侧，而不是只靠上游的测试
//!
//! 上游 `ides-core` 自己有 `recent_turns_sanitizes_illegal_tool_name`
//! （`gnm_memory.rs` 的 mod tests）。它证明的是「那个函数干了这件事」。
//!
//! 它**证明不了**我们要的两件：
//!
//! | # | 它证明不了什么 | 谁证明 |
//! |---|---|---|
//! | ① | legion 钉的**那个 rev** 里这个行为真的在（bump 有没有生效） | 本文件 |
//! | ② | 从 legion 出发、用**公开面**能不能走到那条路 | 本文件 |
//!
//! ② 不是多余的：#88 那个洞正是「方法公开、参数类型不公开」——
//! `Store::append_raw(&self, messages: &[RawMessage])` 是 pub 的，
//! 但 `RawMessage` 没从 `pub mod gnm` 导出 ⇒ 下游**连类型名都写不出来**。
//! 上游测试永远发现不了这件事，因为它在 crate 内部，`use` 什么都行。
//!
//! ⇒ 所以这个文件的形状是刻意的：**整条链路只用 `ides_core` 的公开面**。
//!    它一旦编不过，就说明「公开面又漏了一个」—— 那本身就是红，
//!    而且是**编译期**就红，比运行时断言更早。
//!
//! # 判据三条
//!
//! | # | 断言 | 防什么 |
//! |---|---|---|
//! | ① | 回放出来的 `name` 合法，且**等于**预期转码结果 | 闸 2 没生效 ⇒ 模型照抄旧名 |
//! | ② | `recent_raw()` 读回来，raw 里**还是原值**（带点） | 有人把「出口转码」做成「改数据」 |
//! | ③ | 合法名经过同一条路**不被改动** | sanitize 过度（把好的也洗坏） |
//!
//! ## ② 为什么不是多余
//!
//! 如果哪天有人图省事，在 `append_raw` 或 `from_raw_message` 里**原地改写** raw，
//! ① 照样绿 —— 而历史被伪造了。
//!
//! 2026-11-23 定的口径是「**raw 里的事实是历史，不伪造、不洗、不迁**，
//! 只在出口处转码」。② 就是这句话的机器版本。
//!
//! ## ③ 为什么不是多余
//!
//! 只测 ① 的话，「把所有名字都洗成同一个值」也能过。
//! ① 里那条 `== 预期值` 挡住了一半，③ 从**另一条输入**（本来就合法的名字）
//! 再验一遍「不该动的没动」。
//!
//! # 夹具的坑（我自己踩过）
//!
//! 非法名**必须**落在**最后一个** `append_raw` 里。
//! `recent_turns()` 只有最近一个 turn 的工具组完整保留（#75），更早的整组剔除
//! ⇒ 夹具放错位置，测的就是**空集**，而「空集里所有名字都合法」永远绿 ——
//! 那是假绿，而且是这个项目已经踩过的同一类坑。
//!
//! ⇒ 所以下面有一条 `latest_turn_tool_calls_are_actually_replayed`：
//!   它不验业务，只验「**这条夹具真的把东西喂到了断言面前**」。

use std::sync::Arc;

use ides_core::gnm::{InMemoryStore, RawMessage, RawToolCall, Store};
use ides_core::{FakeLlm, GnmMemory, Memory};
use legion_ides::ChatAdapter;

/// 带点：私有 MCP 的 `server_id` 是 `format!("{agent}.{base}")` 拼出来的
/// ⇒ `mcp_luigi.weixin__channel_emit` 这种形状是**必然**生的，不是谁配错了。
///
/// 这里用 `mail` 而不是 `weixin`，因为 luigi 那份真库里
/// 2026-11-23 上午留下的正是 `mcp_luigi.mail__send`（他给煊发邮件那次）。
const ILLEGAL_NAME: &str = "mcp_luigi.mail__send";
/// 同一个名字过一遍判据后的样子（`.` → `_`）。
const EXPECTED_LEGAL: &str = "mcp_luigi_mail__send";

/// 空剧本：这批测试一个 token 都不该向 LLM 要。
fn fake_llm() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![]))
}

/// 造一个「最近一个 turn 里 assistant 调了个非法工具名」的库。
///
/// ⭐ 返回 `Arc<dyn Store>` 而不是具体的 `InMemoryStore`：
///     因为下面有一条判据要「**同一个库**先过回放、再读原材料」。
///     换成具体类型会被 `mem()` 移走，那就只能再造一个，
///     于是断言测的是「一个没人碰过的库没变」—— 等于什么都没测。
fn store_with_illegal_tool_call_in_latest_turn() -> Arc<dyn Store> {
    let store = InMemoryStore::new();

    // turn 1：干净的 turn。它存在是为了让「更早的 turn 被剔除」这件事
    //         真的发生（否则测不出 #75 有没有连最近这个一起剔）。
    store
        .append_raw(&[
            RawMessage {
                role: "user".into(),
                content: "你好".into(),
                ..Default::default()
            },
            RawMessage {
                role: "assistant".into(),
                content: "你好，有什么可以帮你的？".into(),
                ..Default::default()
            },
        ])
        .expect("写 turn 1 失败");

    // turn 2（= 最近的，会被完整保留）：assistant 发起工具调用，名字带点。
    store
        .append_raw(&[
            RawMessage {
                role: "user".into(),
                content: "把那个文件发我邮箱".into(),
                ..Default::default()
            },
            RawMessage {
                role: "assistant".into(),
                content: String::new(), // 纯工具调用轮，正文是空的
                tool_calls: Some(vec![RawToolCall {
                    id: "call_1".into(),
                    name: ILLEGAL_NAME.into(),
                    arguments: r#"{"path":"a.txt"}"#.into(),
                }]),
                ..Default::default()
            },
            RawMessage {
                role: "tool".into(),
                content: "已发送".into(),
                ..Default::default()
            },
        ])
        .expect("写 turn 2 失败");

    Arc::new(store)
}

/// 把 store 装成 `GnmMemory` —— **和 `open_memory_in_ram_full` 同一套装配**
/// （同一个构造器、同一个 chat 适配器），唯一区别是这里**留着 store 句柄**。
///
/// ⚠️ 留句柄不是为了绕开生产路径，是因为这条判据要往 raw 里**塞脏数据** ——
///    生产环境永远不会做的事。装配步骤本身没有第二套。
fn mem(store: Arc<dyn Store>) -> GnmMemory {
    GnmMemory::with_entity_personas(store, Arc::new(ChatAdapter(fake_llm())))
}

/// **夹具自检** —— 最近那个 turn 的工具调用真的到了回放里。
///
/// 这条不验业务。它守的是「别的断言不是在对空集说话」。
#[tokio::test]
async fn latest_turn_tool_calls_are_actually_replayed() {
    let turns = mem(store_with_illegal_tool_call_in_latest_turn())
        .recent_turns()
        .await
        .expect("读 raw 失败");

    let with_calls: Vec<_> = turns.iter().filter(|m| !m.tool_calls.is_empty()).collect();

    assert_eq!(
        with_calls.len(),
        1,
        "回放里带 tool_calls 的消息应当**恰好一条**（最近那个 turn），实际 {} 条。\
         夹具退化 → 下面几条判据会变成「对空集说不合格」，那是假绿。\
         回放内容: {:#?}",
        with_calls.len(),
        turns
    );
    assert_eq!(
        with_calls[0].tool_calls.len(),
        1,
        "最近那个 turn 里应该只有一个工具调用"
    );
}

/// **判据 ①** —— 回放出来的工具名合法，且等于预期转码结果。
///
/// # 破坏验证
///
/// 把 `gnm_memory.rs::from_raw_message` 里的
/// `sanitize_tool_name(&c.name)` 改回 `c.name.clone()` ⇒ 本条红。
#[tokio::test]
async fn replayed_tool_name_is_legal() {
    let turns = mem(store_with_illegal_tool_call_in_latest_turn())
        .recent_turns()
        .await
        .expect("读 raw 失败");

    let names: Vec<&str> = turns
        .iter()
        .flat_map(|m| m.tool_calls.iter())
        .map(|c| c.name.as_str())
        .collect();

    assert!(
        !names.is_empty(),
        "回放里一个工具调用都没有 —— 先看 `latest_turn_tool_calls_are_actually_replayed`"
    );

    for name in &names {
        assert!(
            ides_core::is_valid_tool_name(name),
            "回放出来的工具名 `{name}` 不匹配 ^[a-zA-Z0-9_-]+$ \
             ⇒ 模型看到「上一轮我自己这么调还成功了」就会**照抄** \
             ⇒ ToolSet 里没有这个名字 ⇒ 只收到一句裸的「未知工具」⇒ 放弃这一轮。\
             （2026-11-23 实测：裸报错时模型不重试，直接收工。）"
        );
    }

    assert_eq!(
        names,
        vec![EXPECTED_LEGAL],
        "转码结果不对。要的是 `.` → `_`（`mcp_luigi.mail__send` → `mcp_luigi_mail__send`），\
         不是被洗成空串或别的什么 —— 洗成空串也「合法」，但它指向一个不存在的工具，\
         跟不转码一个下场。"
    );
}

/// **判据 ②** —— 库里的 raw **一个字没改**。
///
/// 转码只活在「回放」这个出口上；`recent_raw()` 读到的原材料必须还是历史原样。
#[tokio::test]
async fn raw_keeps_the_original_illegal_name() {
    // ⭐ **同一个** store：先让它真的过一遍回放，再读原材料。
    //    用两个不同的库会让这条退化成「没人碰过它，所以它没变」。
    let store = store_with_illegal_tool_call_in_latest_turn();

    let _ = mem(store.clone())
        .recent_turns()
        .await
        .expect("读 raw 失败");

    let raws = store.recent_raw(20).expect("读 recent_raw 失败");
    let raw_names: Vec<String> = raws
        .iter()
        .flat_map(|t| t.messages.iter())
        .flat_map(|m| m.tool_calls.as_deref().unwrap_or(&[]))
        .map(|c| c.name.clone())
        .collect();

    assert!(
        raw_names.iter().any(|n| n == ILLEGAL_NAME),
        "raw 里应当**保留**原名 `{ILLEGAL_NAME}`（历史是事实，不伪造）。\
         实际读到: {raw_names:?}"
    );
    assert!(
        !raw_names.iter().any(|n| n == EXPECTED_LEGAL),
        "raw 里出现了转码后的名字 `{EXPECTED_LEGAL}` ⇒ \
         有人在**写库**或**读原材料**那一层改数据了。\
         口径是「出口转码」：raw 里的事实不改，只改发给 provider 的那份。\
         实际读到: {raw_names:?}"
    );
}

/// **判据 ③** —— 本来就合法的名字，经过同一条路**不被改动**。
#[tokio::test]
async fn legal_name_survives_the_replay_unchanged() {
    let store = InMemoryStore::new();
    store
        .append_raw(&[RawMessage {
            role: "assistant".into(),
            content: String::new(),
            tool_calls: Some(vec![RawToolCall {
                id: "call_1".into(),
                name: EXPECTED_LEGAL.into(), // 本来就合法
                arguments: "{}".into(),
            }]),
            ..Default::default()
        }])
        .expect("写 raw 失败");

    let turns = mem(Arc::new(store) as Arc<dyn Store>)
        .recent_turns()
        .await
        .expect("读 raw 失败");
    let names: Vec<&str> = turns
        .iter()
        .flat_map(|m| m.tool_calls.iter())
        .map(|c| c.name.as_str())
        .collect();

    assert_eq!(
        names,
        vec![EXPECTED_LEGAL],
        "合法名不该被动过 —— 这说明 sanitize 过度（把好的也洗坏了），\
         而过度清洗会让**正常工具**也调不到。"
    );
}
