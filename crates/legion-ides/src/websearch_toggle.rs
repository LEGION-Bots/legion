//! **turn 边界按联网开关对齐 `legion-websearch`** —— issue #855 的开关落地。
//!
//! # 它干什么
//!
//! ```text
//! Stage::TurnStart
//!   ① 本轮计数清零（执行体的「5 次/轮」闸）
//!   ② 读 ~/.legion/preferences.json 的 webSearch
//!   ③ 工具在表里 == 开关开？ 是 → 什么都不做
//!                            否 → add / remove 一次
//! ```
//!
//! # ⚠️ 为什么是 turn 边界，不是「前端一点就改」
//!
//! `tools` 数组在 hashed request prefix 的**最前面**：改它 ⇒
//! tools + system + 全部历史全价重算。所以工具集的变更**只能发生在 turn 之间**
//! （Anthropic 的 `tool_addition` / `tool_removal` 也是这个语义）。
//!
//! 而 `Tool::call` 拿不到 turn 上下文、`submit` 只是往队列投一条输入（agent 忙时
//! 消息还在排队）—— 只有 `Stage::TurnStart` 同时满足「位置精确」和「能改表」。
//!
//! 完整的推导在 [`crate::workbench_refresh`] 的文件头（那套机制的第一个消费者）。
//!
//! # ⚠️ 为什么「状态没变 ⇒ 一个 add / remove 都不调」
//!
//! `ToolSet` 内部是 `HashMap`，`specs()` 按 `.values()` 迭代 ⇒ **顺序由 hash 决定**。
//! 实测（12 个工具，集合一字不变，只做 5 轮「全删 + 全装」）：顺序变了 5 轮
//! ⇒ 每轮都在废 prompt cache，用户感觉是「变慢了」，看不出根因。
//!
//! ⇛ 判据同 `workbench_refresh`：**一字不差就一个字节都不动。**
//!
//! # ⚠️ 开关是 **per-agent** 的（= per-conversation，理由见下）
//!
//! ## 「per-agent 就是 per-conversation」—— 这条核过
//!
//! 我一开始以为「会话」这个维度在 webui 的 `chat_turn` 表里、core 拿不到，
//! 所以只能做全局开关。**结论错了**（cet 2026-11-22 指出，我逐条核过）：
//!
//! | 我的假设 | 实际 | 证据 |
//! |---|---|---|
//! | `chat_turn` 有会话标识 | **没有** | 列是 `seq / id / agent_id / started_at / elapsed_ms / end_reason / error` |
//! | 会话概念在 core 之外 | 索引就是按 agent 分 | `idx_chat_turn_agent_seq ON chat_turn(agent_id, seq DESC)`，注释「某个 agent 的历史」 |
//! | — | webui 里根本没有这个维度 | 全仓搜 `conversation`：2 处 i18n 文案，不是类型不是表 |
//!
//! ⇒ **一个 agent 就是一条对话流**，会话标识**就是** `agent_id`。
//!
//! ## 为什么这比「全局一个 bool」重要
//!
//! 全局 bool 的实际后果（不是理论问题）：**A 打开开关，B 的 schema 也跟着变**
//! —— 两个 agent 同时在跑时会互相改对方的工具集。分桶之后 A 只改 A 的。
//!
//! ## 身份在哪绑、值在哪读（两件事，别混）
//!
//! | 什么 | 什么时候定 | 为什么 |
//! |---|---|---|
//! | **绑哪个 agent**（本 hook 的 `agent_id`） | **构造时**，永不变 | `Hook::apply` 拿不到身份（`TurnCtx` 只有 `turn_id`） |
//! | **开关的值** | **每次 `TurnStart` 现读** | 用户可能刚点了 toggle |
//!
//! ⚠️ 这两条看着矛盾（「构造时绑身份」vs「开关必须调用时读」），其实说的是
//! 两个不同的东西 —— 混起来就会得出「只能全局」那个错结论。
//!
//! # ⚠️ 失败策略：读不到开关就当【关】
//!
//! 关着的代价是「这次搜不了」；开着的代价是「可能花了用户的钱」。前者可逆。

use std::sync::Arc;

use async_trait::async_trait;
use ides_core::hook::{Hook, Stage};
use ides_core::tool::ToolSet;

use legion_core::domain::websearch_tools::NAME;

use crate::websearch_tool::{LegionWebSearchTool, WebSearchRuntime};

/// 一次对齐动了什么（诊断 / 测试用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToggleReport {
    /// 这一轮开关是开还是关。
    pub enabled: bool,
    /// 这一轮真把工具装进去了。
    pub added: bool,
    /// 这一轮真把工具摘掉了。
    pub removed: bool,
}

impl ToggleReport {
    /// 有没有动工具表。
    pub fn changed(&self) -> bool {
        self.added || self.removed
    }
}

pub struct WebSearchToggleHook {
    /// **这个 hook 服务哪个 agent** —— 两用：
    ///
    /// | 用途 | 说明 |
    /// |---|---|
    /// | 查开关 | 去 `preferences.json` 的 `webSearch` 里查**自己那一格** |
    /// | 日志 | 打印「哪个 agent 的那一轮对齐了工具集」 |
    ///
    /// ⚠️ 它与 `runtime.agent_id()` 是**同一个值**（装配处保证），
    /// 这里留一份是为了打印日志不必向下钻两层。
    agent_id: String,
    /// 跟 agent 内部用的是**同一张表**（`ToolSet` clone 共享）。
    toolset: ToolSet,
    /// 跟执行体共享的跨轮状态。
    runtime: Arc<WebSearchRuntime>,
}

impl WebSearchToggleHook {
    pub fn new(
        agent_id: impl Into<String>,
        toolset: ToolSet,
        runtime: Arc<WebSearchRuntime>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            toolset,
            runtime,
        }
    }

    /// 按开关把工具表对齐一次。**幂等**：状态已经对就什么都不做。
    pub fn sync(&self) -> ToggleReport {
        let enabled = self.runtime.enabled();
        let present = self.toolset.specs().iter().any(|s| s.name == NAME);

        let mut report = ToggleReport {
            enabled,
            ..Default::default()
        };

        match (enabled, present) {
            // 开关开、工具在 —— 什么都不做（**这是最常见的一支**，也是本文件存在的意义）
            (true, true) | (false, false) => {}
            (true, false) => {
                // ⚠️ 每次现造一个执行体：它只持 `Arc<runtime>` + 一个构造策略，很便宜。
                //    存一份实例再 add 反而要求 hook 持有它，而 `Tool` 上没有「还给我」的接口。
                self.toolset
                    .add(Arc::new(LegionWebSearchTool::new(Arc::clone(
                        &self.runtime,
                    ))));
                report.added = true;
            }
            (false, true) => {
                self.toolset.remove(NAME);
                report.removed = true;
            }
        }

        report
    }
    /// 一轮开始时该做的两件事（**`apply` 的全部内容**）。
    ///
    /// ⚠️ 抽出来是为了能测：`Hook::apply` 要 `&mut TurnCtx`，而造一个真的
    /// `TurnCtx` 得把整个 ides-core 的 turn 上下文搬来 —— 那是测「hook 装没装上」，
    /// 不是测「开关对齐对不对」。这两件事本来就该分开验。
    pub fn on_turn_start(&self) -> ToggleReport {
        // ① 计数清零**先做**：哪怕下面 add/remove 出问题，本轮也该从 0 开始数
        self.runtime.begin_turn();
        self.sync()
    }
}

#[async_trait]
impl Hook for WebSearchToggleHook {
    fn name(&self) -> &str {
        // ⚠️ 别跟 `workbench-refresh` / `sensing` 撞 —— `Hooks::add` 返回被顶掉的旧
        //    hook（`None` 才是成功），撞名会静默丢功能。装配处已经 panic 兜底。
        "websearch-toggle"
    }

    fn stage(&self) -> Stage {
        Stage::TurnStart
    }

    async fn apply(&self, _ctx: &mut ides_core::ctx::TurnCtx) -> anyhow::Result<()> {
        let report = self.on_turn_start();
        if report.changed() {
            // ⚠️ 不静默：用户开了开关却搜不了 / 关了开关却还能搜，
            //    日志里得能看出「是哪一轮对齐的」
            tracing::info!(
                target: "legion::websearch",
                agent = %self.agent_id,
                enabled = report.enabled,
                added = report.added,
                removed = report.removed,
                "联网开关在 turn 边界改变了工具集"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::preferences::Preferences;

    /// 给 **t2** 设置开关（本文件所有测试的 hook 都绑在 "t2" 上）。
    ///
    /// ⚠️ `None` = **连这个字段都没有**（老用户的文件），不是「false」。
    fn set_flag(root: &std::path::Path, on: Option<bool>) {
        let prefs = Preferences {
            web_search: on.map(|v| {
                let mut m = std::collections::BTreeMap::new();
                m.insert("t2".to_string(), v);
                m
            }),
            ..Default::default()
        };
        legion_core::preferences::save(root, &prefs).unwrap();
    }

    fn names(set: &ToolSet) -> Vec<String> {
        set.specs().into_iter().map(|s| s.name).collect()
    }

    fn has(set: &ToolSet, name: &str) -> bool {
        names(set).iter().any(|n| n == name)
    }

    /// 造一个「开关关着」的环境：toolset 里**没有** websearch（装配时的正常状态）。
    fn empty_set() -> (ToolSet, Arc<WebSearchRuntime>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let rt = Arc::new(WebSearchRuntime::new(dir.path(), Some("t2".into())));
        (ToolSet::new(), rt, dir)
    }

    #[test]
    fn 开关关_工具本来就不在_什么都不做() {
        let (set, rt, _dir) = empty_set();
        let hook = WebSearchToggleHook::new("t2", set.clone(), rt);
        let r = hook.sync();
        assert!(!r.enabled);
        assert!(!r.changed(), "状态已经对，就不该动表（废缓存）");
        assert!(!has(&set, NAME));
    }

    #[test]
    fn 开关开_工具不在_装上() {
        let (set, rt, dir) = empty_set();
        set_flag(dir.path(), Some(true));
        let hook = WebSearchToggleHook::new("t2", set.clone(), rt);
        let r = hook.sync();
        assert!(r.enabled && r.added && !r.removed);
        assert!(has(&set, NAME), "开了开关就该有执行体");
    }

    #[test]
    fn 开关关_工具在_摘掉() {
        let (set, rt, _dir) = empty_set();
        // 先手动装一个（模拟「装配时装上了、但用户没开开关」）
        set.add(Arc::new(LegionWebSearchTool::new(Arc::clone(&rt))));
        assert!(has(&set, NAME));

        let hook = WebSearchToggleHook::new("t2", set.clone(), rt);
        let r = hook.sync();
        assert!(!r.enabled && r.removed && !r.added);
        assert!(!has(&set, NAME), "关了开关就该真的从表里消失");
    }

    #[test]
    fn 开关开_工具在_一个字节都不动() {
        let (set, rt, dir) = empty_set();
        set_flag(dir.path(), Some(true));
        set.add(Arc::new(LegionWebSearchTool::new(Arc::clone(&rt))));

        let before = names(&set);
        let hook = WebSearchToggleHook::new("t2", set.clone(), rt);
        let r = hook.sync();
        assert!(!r.changed());
        assert_eq!(names(&set), before, "顺序也必须一字不差");
    }

    #[test]
    fn 反复对齐不会越装越多() {
        let (set, rt, dir) = empty_set();
        set_flag(dir.path(), Some(true));
        let hook = WebSearchToggleHook::new("t2", set.clone(), rt);
        for _ in 0..5 {
            hook.sync();
        }
        let count = names(&set).iter().filter(|n| n.as_str() == NAME).count();
        assert_eq!(count, 1, "幂等：装过就不再装");
    }

    #[test]
    fn 开关翻转能来回切() {
        let (set, rt, dir) = empty_set();
        let hook = WebSearchToggleHook::new("t2", set.clone(), Arc::clone(&rt));

        set_flag(dir.path(), Some(true));
        hook.sync();
        assert!(has(&set, NAME));

        set_flag(dir.path(), Some(false));
        hook.sync();
        assert!(
            !has(&set, NAME),
            "关掉必须是**从 schema 消失**，不是「在但拒绝」"
        );

        set_flag(dir.path(), Some(true));
        hook.sync();
        assert!(has(&set, NAME));
    }

    #[test]
    fn 没配过这个键_按关处理() {
        let (set, rt, dir) = empty_set();
        // 文件里有别的偏好，但没有 webSearch
        let prefs = Preferences {
            submit_mode: Some("send".into()),
            ..Default::default()
        };
        legion_core::preferences::save(dir.path(), &prefs).unwrap();

        let hook = WebSearchToggleHook::new("t2", set.clone(), rt);
        assert!(!hook.sync().enabled);
    }

    #[test]
    fn turn_start_会清零本轮计数() {
        let (set, rt, dir) = empty_set();
        set_flag(dir.path(), Some(true));
        let hook = WebSearchToggleHook::new("t2", set.clone(), Arc::clone(&rt));

        // 假装上一轮已经用满了
        for _ in 0..MAX_CALLS_PER_TURN {
            rt.take_call();
        }
        assert!(rt.take_call().is_some(), "前提：已经撞上限");

        hook.on_turn_start();

        assert!(
            rt.take_call().is_none(),
            "turn 开始必须把计数清零，否则第二轮一次都搜不了"
        );
    }

    use legion_core::domain::websearch_tools::MAX_CALLS_PER_TURN;
}
