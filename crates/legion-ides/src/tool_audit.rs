//! **ToolAuditSink** —— 把工具调用流水实时写进库（审计用）。
//!
//! ## 为什么是 sink 装饰器，不是 TurnEnd hook
//!
//! `TurnCtx` **没有任何工具执行信息**（只有 `turn_id / query / system /
//! messages / end_reason`）。`ok` 和 `elapsed_ms` **只存在于事件流里**。
//!
//! ⇒ 审计的正确数据源是**事件流**，不是 TurnEnd 快照。
//!
//! | 数据源 | 有 `name`/`args` | 有 `ok`/耗时 | 轮次崩了还在吗 |
//! |---|---|---|---|
//! | `TurnCtx.own_messages()` | ✅ | ❌ | ❌ 整轮丢 |
//! | **事件流（这里）** | ✅ | ✅ | ✅ **实时写的** |
//!
//! ## ⚠️ 为什么 `ToolStart` 就写一行，不等 `ToolComplete`
//!
//! 只等结果的话，**崩掉/被强杀的那次调用永远没有记录** ——
//! 而那恰恰是审计最想看的：「它挂之前干了什么」。
//!
//! 代价：成功的调用写两次（INSERT + UPDATE）。判据：
//! **宁可多写一次，不可漏掉崩的那次。**
//!
//! ## ⚠️ 同步直写，不走 channel
//!
//! `EventSink::emit` 是**同步签名**（没有 async）。两个选择：
//!
//! | | 同步直写 | channel + 后台线程 |
//! |---|---|---|
//! | 延迟 | 占住事件循环几十微秒 | 不占 |
//! | **强杀时** | ✅ **已落盘** | ❌ **缓冲里的丢光** |
//!
//! 审计日志的价值就在「出事之后还能查」，所以选同步直写。
//! 跟 `legion-core::logging` 同一个判据：**宁可慢一点，不能丢。**
//!
//! ## ⚠️ 失败不能让这一轮崩
//!
//! 写审计失败（库坏了/磁盘满）只记 `tracing::error!`，
//! 然后**照常把事件转给下游** —— 用户的对话不该因为审计写不进去而中断。
//!
//! 但也**不能静默**：日志必须留痕，否则「审计表是空的」会被当成「没调工具」。

use std::sync::Arc;

use ides_core::event::{AgentEvent as E, EventSink};
use legion_core::chat_log;
use legion_core::db::Db;
use legion_core::domain::chat::ToolCallRecord;

pub struct ToolAuditSink {
    /// 下游（原来的 sink）—— 装饰器必须**原样转发**，不能吞事件。
    inner: Arc<dyn EventSink>,
    db: Arc<Db>,
    agent_id: String,
    /// 本次运行的标识 —— 必须和 `ChatLogHook` **同一个**
    /// （否则 `chat_tool_call.turn_id` 关联不上 `chat_turn.id`）
    run_id: String,
}

impl ToolAuditSink {
    pub fn new(
        inner: Arc<dyn EventSink>,
        db: Arc<Db>,
        agent_id: impl Into<String>,
        run_id: impl Into<String>,
    ) -> Self {
        Self {
            inner,
            db,
            agent_id: agent_id.into(),
            run_id: run_id.into(),
        }
    }

    /// `{agent_id}#{turn_id}` —— 跟 `chat_turn.id` / 前端 `turnId` 同一个拼法。
    ///
    /// ⚠️ 三处必须一致（`host.rs::turn_key` / 这里 / `chat_log_hook`）。
    /// 不一致的话审计记录和聊天记录就对不上号了。
    fn turn_key(&self, turn_id: u64) -> String {
        // ⚠️ **必须和 `ChatLogHook` 拼法完全一致**（含 run_id）——
        // 否则审计记录的 `turn_id` 关联不上 `chat_turn.id`。
        format!("{}#{}#{}", self.agent_id, self.run_id, turn_id)
    }

    /// 写审计。失败只记日志 —— **绝不影响事件转发**。
    fn record(&self, event: &E) {
        match event {
            E::ToolStart {
                turn_id,
                iter,
                call_id,
                name,
                args,
            } => {
                let rec = ToolCallRecord {
                    agent_id: self.agent_id.clone(),
                    turn_id: self.turn_key(*turn_id),
                    call_id: call_id.clone(),
                    iter: *iter as u32,
                    name: name.clone(),
                    // ⭐ 原文照存，不解析、不截断（解析是不可逆的加工）
                    arguments: args.clone(),
                    ok: None, // 还没结果 ⇒ NULL（不是 false）
                    elapsed_ms: None,
                    detail: None,
                    result_size: None,
                    // ⚠️ 事件**没有**时间戳，这是 sink 补记的。
                    //    sink 是唯一知道「现在」的地方 ⇒ 不算第二份事实源。
                    started_at: legion_core::logging::now_iso8601(),
                };
                if let Err(e) = chat_log::record_tool_start(&self.db, &rec) {
                    tracing::error!(
                        target: "legion::tool_audit",
                        "工具审计写不进去（start {} {}）：{e} —— 这条调用**没有记录**",
                        rec.turn_id, rec.call_id
                    );
                }
            }

            E::ToolComplete {
                turn_id,
                call_id,
                ok,
                elapsed_ms,
                detail,
                result,
                ..
            } => {
                // ⚠️ 只存**大小**，不存全文：全文已经在 `chat_message` 里了
                //    （模型要看的），这里只给审计扫一眼「结果多大」。
                let result_size = result.len() as i64;

                let turn_key = self.turn_key(*turn_id);
                match chat_log::record_tool_complete(
                    &self.db,
                    &chat_log::ToolCallOutcome {
                        agent_id: &self.agent_id,
                        turn_id: &turn_key,
                        call_id,
                        ok: *ok,
                        elapsed_ms: *elapsed_ms as i64,
                        detail,
                        result_size,
                    },
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        // ⚠️ 有结果但没对应的 start ⇒ start 那次写失败了。
                        //    不能静默：这说明还有一条调用在库里是**缺的**。
                        tracing::warn!(
                            target: "legion::tool_audit",
                            "工具审计收到结果但没有对应的 start（{} {}）—— \
                             start 那次写入可能失败了",
                            self.turn_key(*turn_id), call_id
                        );
                    }
                    Err(e) => {
                        tracing::error!(
                            target: "legion::tool_audit",
                            "工具审计更新失败（complete {} {}）：{e}",
                            self.turn_key(*turn_id), call_id
                        );
                    }
                }
            }

            _ => {}
        }
    }
}

impl EventSink for ToolAuditSink {
    fn emit(&self, event: E) {
        // ⭐ **先写审计，再转发**。
        //
        // 顺序有讲究：如果写审计 panic 了（不该发生，但万一），
        // 至少事件还没转发出去 —— 那种情况下「界面卡住」比
        // 「界面正常但审计缺了一条」更容易被发现。
        //
        // ⚠️ 但 `record` 内部已经把所有错误吞成日志了，不会 panic。
        self.record(&event);

        // 原样转发 —— 装饰器不能改变下游看到的任何东西
        self.inner.emit(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::chat::ToolCallQuery;
    use std::sync::Mutex;

    /// 收集所有转发过来的事件 —— 用来验证「装饰器没吞事件」。
    struct Spy(Mutex<Vec<String>>);

    impl EventSink for Spy {
        fn emit(&self, event: E) {
            self.0
                .lock()
                .unwrap()
                .push(format!("{event:?}").chars().take(20).collect());
        }
    }

    fn fresh() -> Arc<Db> {
        let db = Arc::new(Db::open_in_memory().unwrap());
        chat_log::migrate(&db).unwrap();
        db
    }

    fn tool_start(turn_id: u64, call_id: &str, name: &str, args: &str) -> E {
        E::ToolStart {
            turn_id,
            iter: 1,
            call_id: call_id.into(),
            name: name.into(),
            args: args.into(),
        }
    }

    fn tool_complete(turn_id: u64, call_id: &str, ok: bool, elapsed: u64, result: &str) -> E {
        E::ToolComplete {
            turn_id,
            iter: 1,
            call_id: call_id.into(),
            name: "read".into(),
            result: result.into(),
            ok,
            elapsed_ms: elapsed,
            detail: if ok { String::new() } else { "boom".into() },
        }
    }

    /// ⭐ 装饰器必须**原样转发**所有事件（不能吞）。
    #[test]
    fn forwards_every_event_downstream() {
        let db = fresh();
        let spy = Arc::new(Spy(Mutex::new(vec![])));
        let sink = ToolAuditSink::new(spy.clone(), db, "t1", "run1");

        sink.emit(tool_start(1, "c1", "read", "{}"));
        sink.emit(tool_complete(1, "c1", true, 5, "ok"));

        assert_eq!(spy.0.lock().unwrap().len(), 2, "两条都要转发");
    }

    /// ⭐⭐ 端到端：ToolStart → ToolComplete，库里一条记录、字段对。
    #[test]
    fn records_start_then_complete() {
        let db = fresh();
        let spy = Arc::new(Spy(Mutex::new(vec![])));
        let sink = ToolAuditSink::new(spy, db.clone(), "t1", "run1");

        sink.emit(tool_start(7, "c1", "read", r#"{"path":"a.rs"}"#));

        // start 之后：已有记录，ok = None
        let after_start = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
        assert_eq!(after_start.items.len(), 1);
        assert_eq!(after_start.items[0].ok, None, "还没结果 ⇒ NULL");
        assert_eq!(
            after_start.items[0].turn_id, "t1#run1#7",
            "turn_key 拼法要跟 chat_log_hook 一致（含 run_id）"
        );
        // ⚠️ 全文要**走详情**去取（列表只给 args_preview，见 docs/tool-design.md §9.5）
        let full = chat_log::get_tool_call(&db, "t1", after_start.items[0].seq)
            .unwrap()
            .expect("这一行该在");
        assert_eq!(full.arguments, r#"{"path":"a.rs"}"#);

        sink.emit(tool_complete(7, "c1", true, 42, "文件内容"));

        let after_done = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
        assert_eq!(
            after_done.items.len(),
            1,
            "还是同一行（UPDATE 不是 INSERT）"
        );
        assert_eq!(after_done.items[0].ok, Some(true));
        assert_eq!(after_done.items[0].elapsed_ms, Some(42));
        // `文件内容` 是 4 个汉字 = 12 字节
        assert_eq!(after_done.items[0].result_size, Some(12));
    }

    /// ⚠️ 只发 ToolComplete（没 start）⇒ 留下 warn，但**不新增行**、不 panic。
    #[test]
    fn complete_without_start_does_not_create_a_row() {
        let db = fresh();
        let spy = Arc::new(Spy(Mutex::new(vec![])));
        let sink = ToolAuditSink::new(spy, db.clone(), "t1", "run1");

        sink.emit(tool_complete(1, "ghost", true, 1, "x"));

        assert_eq!(
            chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default())
                .unwrap()
                .items
                .len(),
            0,
            "没有 start 就不该凭空造一行（arguments 也不知道）"
        );
    }

    /// ⚠️⚠️ 库坏了也不能 panic、也不能挡住事件转发。
    #[test]
    fn broken_db_does_not_block_forwarding() {
        // 没跑 migrate ⇒ 表不存在 ⇒ 写库必失败
        let db = Arc::new(Db::open_in_memory().unwrap());
        let spy = Arc::new(Spy(Mutex::new(vec![])));
        let sink = ToolAuditSink::new(spy.clone(), db, "t1", "run1");

        sink.emit(tool_start(1, "c1", "read", "{}"));

        assert_eq!(
            spy.0.lock().unwrap().len(),
            1,
            "审计写失败也必须把事件转下去 —— 用户的对话不该因此中断"
        );
    }

    /// 多轮多调用：call_id 相同但 turn 不同 ⇒ 两条（主键是三元组）。
    #[test]
    fn same_call_id_in_different_turns_are_two_rows() {
        let db = fresh();
        let spy = Arc::new(Spy(Mutex::new(vec![])));
        let sink = ToolAuditSink::new(spy, db.clone(), "t1", "run1");

        sink.emit(tool_start(1, "c1", "read", "{}"));
        sink.emit(tool_start(2, "c1", "read", "{}"));

        let got = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
        assert_eq!(got.items.len(), 2);
    }
}
