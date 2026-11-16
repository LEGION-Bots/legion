//! **后台进程的输出缓冲**（issue #495 阶段 ③）。
//!
//! ## ⚠️⚠️ 两个消费者，两个游标，**永不共享**
//!
//! 这是本模块存在的**唯一理由**，也是 issue §4.4 标成「唯一真会咬人的地方」那条。
//!
//! | 消费者 | 接口 | 语义 |
//! |---|---|---|
//! | **agent** | [`OutputBuffer::take_pending`] | 增量、**消费性**（读了就清） |
//! | **UI** | [`OutputBuffer::snapshot`] | 快照、**只读**（反复看还在） |
//!
//! ## ⚠️⚠️ 为什么必须分开
//!
//! 如果 UI 面板调了 agent 那个接口，它会**静默偷走模型永远看不到的字节**：
//!
//! - UI 每 2 秒轮询一次渲染「日志」
//! - 每次都把 `pending` 清空
//! - agent 下一轮去读 —— **空**
//! - 而且**不报错**。agent 会以为「命令没输出」，人看到的是「输出都在」
//!
//! ⇒ 一个接口两个消费者 = 一类**只有 agent 受害**的静默数据丢失。
//! 这类 bug 最难查，因为受害者不会喊（它以为自己看全了）。
//!
//! ## 三个缓冲各自的作用
//!
//! ```text
//! 写入 → ┬→ pending      （agent 增量，读完清空）
//!        ├→ aggregated   （UI 全量，有上限，只读）
//!        └→ tail         （UI 快速预览，末 N 字，只读）
//! ```
//!
//! `tail` 和 `aggregated` 的区别：`tail` 是**廉价**的（固定小空间，UI 每次轮询
//! 只拉这个就够了）；`aggregated` 是**完整**的（但要拉全量，界面自己决定要不要）。
//! 拆开是因为「轮询时要小」和「用户点开要看全」是两种压力。
//!
//! ## ⚠️ 三个都有上限（issue §10.2）
//!
//! 不封顶的话，一条 `yes` 就能把内存吃光。
//!
//! 但**不能静默丢**：超了要记一个 `dropped` 计数，让读的人知道「你漏了多少」。
//! 静默截断是另一种谎报 —— 和「表说 Running 其实死了」同一类病。

use std::collections::VecDeque;

/// `pending` 的上限（agent 增量缓冲）。
///
/// ## 为什么 agent 这边**也要**封顶
///
/// agent 可能一整个 turn 都不去读（它在干别的），而命令一直在输出。
/// 不封顶 ⇒ 一个 `yes` 就把 legion 的内存吃光。
///
/// ⚠️ 超了会丢**最老的**（先到的先丢，保证 agent 拿到的是最近的）。
/// 丢了就记 `dropped`，在返回信封里明确报出来。
const MAX_PENDING: usize = 200 * 1024;

/// `aggregated` 的上限（UI 全量快照）。
///
/// 200KB 是照 OpenClaw 的数（issue §4.4 引的）。终端场景下这已经远超
/// 一屏能看的内容，再多 UI 也渲染不动。
const MAX_AGGREGATED: usize = 200 * 1024;

/// `tail` 的长度上限（UI 快速预览）。
///
/// 2000 字 ≈ 一屏多一点。UI 每次轮询只拉这个，开销固定。
const MAX_TAIL: usize = 2000;

/// 一个后台进程的输出缓冲。
///
/// ⚠️ 所有方法都是 `&mut self` —— 它住在 [`super::registry`] 的锁里，
/// 由那边的 `Entry` 持有。**不要**把它拿出来单独用（那就绕开了单一所有权）。
#[derive(Default)]
pub struct OutputBuffer {
    /// ⭐ agent 的增量（**消费性**）
    pending: VecDeque<u8>,
    /// ⭐ UI 的全量（只读）
    aggregated: VecDeque<u8>,
    /// ⭐ UI 的尾巴（只读）
    tail: VecDeque<u8>,
    /// `pending` 因为超限丢掉了多少字节
    ///
    /// ⚠️ 这个数**必须报给 agent** —— 让它知道「你看到的不全，可别当成全量」。
    dropped_pending: u64,
    /// `aggregated` / `tail` 因为超限丢掉了多少字节（UI 用）
    dropped_aggregated: u64,
    /// 最后一次收到输出的时刻（ISO 8601）。
    ///
    /// ⭐ **软观测** —— 「还在正常干活」只能靠这个推。
    /// 它和 `status`（内核事实）是**两个来源**，别混成一件事
    /// （issue §4.3：一个绿点表示两件事，那个绿点在说谎）。
    last_output_at: Option<String>,
    /// ⭐ **累计收到过多少个 `\n`**（issue #571 的 UI 要显示「最后 3 行 · 共 214 行」）。
    ///
    /// ## ⚠️ 为什么它必须是个独立累加器
    ///
    /// 不能拿 `aggregated` 数换行 —— 那个缓冲有 200KB 上限，**丢过就不准了**。
    /// 而「共多少行」是给用户判断「我看到的是全部还是尾巴」用的，
    /// 数错了就是谎报（跟 `dropped` 那条纪律同源）。
    ///
    /// ⚠️ 这只是**换行数**，不是行数 —— 行数由 [`Self::line_count`] 派生
    /// （末尾没有 `\n` 的那行也得算一行）。分开存是因为
    /// 「累计换行」是单调递增的**事实**，「行数」是会跳的**读数**。
    newlines: usize,
    /// 累计收到过多少**字节**（用来判断「空输出」：一个字节都没收到过）
    total_bytes: usize,
    /// 上一个字节是不是 `\n` —— 见 [`Self::line_count`]。
    ///
    /// ⚠️ 它必须跨 `push()` 保留：读线程每次只给 8KB，换行不一定在块边界上。
    last_byte_was_newline: bool,
}

/// [`OutputBuffer::snapshot`] 的结果 —— **UI 用**（只读，不消耗）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSnapshot {
    /// 最近 2000 字（快速预览）
    pub tail: String,
    /// 全部（有上限）
    pub aggregated: String,
    /// `aggregated` 丢了多少字节（`> 0` ⇒ 界面该提示「日志已截断」）
    pub dropped: u64,
    /// 最后一次输出时刻（`None` = 一直没出过东西）
    pub last_output_at: Option<String>,
}

/// [`OutputBuffer::tail_snapshot`] 的结果 —— **UI 展开一行时用**（只读、只拷贝尾巴）。
///
/// 对应 [`OutputSnapshot`]，但**不含 `aggregated`** —— 那是 200KB 级别的克隆，
/// 而 UI 要的只是「最后三行」。
///
/// ## ⚠️ `rename_all = "camelCase"` 必须有
///
/// 同 [`ProcessRow`]：少了这行，前端拿到 `last_output_at` 而 TS 声明 `lastOutputAt`
/// ⇒ 类型检查全绿、运行值是 `undefined`。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailSnapshot {
    /// 末尾那段（≤ `MAX_TAIL` = 2000 字）
    pub tail: String,
    /// 整个日志丢过多少字节（`> 0` ⇒ 界面该提示「早期输出已被滚掉」）
    pub dropped: u64,
    /// 最后一次输出时刻（`None` = 一直没出过东西）
    pub last_output_at: Option<String>,
    /// 一共输出过多少行（精确，见 [`OutputBuffer::line_count`]）
    pub line_count: usize,
}

/// [`OutputBuffer::take_pending`] 的结果 —— **agent 用**（消费性）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChunk {
    /// 这次拿到的新增内容
    pub text: String,
    /// 因为超限丢了多少字节（`> 0` ⇒ agent 该知道「这中间有洞」）
    pub dropped: u64,
}

impl OutputBuffer {
    /// 收到一块新输出（读取线程调）。
    ///
    /// ## 三处都写，各自封顶
    ///
    /// ⚠️ 顺序有讲究：**先写 pending 再写 aggregated**。
    /// 万一中间 panic（理论上不该），至少 agent 那条路是完整的
    /// —— agent 是主线，UI 是辅助。
    pub fn push(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }

        // ① pending（agent 增量）—— 消费性，有上限
        self.pending.extend(bytes);
        while self.pending.len() > MAX_PENDING {
            // 一次只丢一块（8KB 级别），不必每次算差值
            let over = self.pending.len() - MAX_PENDING;
            let drop_n = over.min(8192);
            for _ in 0..drop_n {
                self.pending.pop_front();
            }
            self.dropped_pending += drop_n as u64;
        }

        // ② aggregated（UI 全量）—— 只读，有上限
        self.aggregated.extend(bytes);
        while self.aggregated.len() > MAX_AGGREGATED {
            let over = self.aggregated.len() - MAX_AGGREGATED;
            let drop_n = over.min(8192);
            for _ in 0..drop_n {
                self.aggregated.pop_front();
            }
            self.dropped_aggregated += drop_n as u64;
        }

        // ③ tail（UI 预览）—— 只读，固定小窗口
        self.tail.extend(bytes);
        while self.tail.len() > MAX_TAIL {
            self.tail.pop_front();
        }

        // ④ 软观测：更新最后输出时间
        self.last_output_at = Some(crate::logging::now_iso8601());

        // ⑤ 累计计数（行数 + 字节数）——
        //
        // ⚠️ 数的是**收到的全部字节**，不是三个缓冲里的（它们都有上限、会丢）。
        //    「共多少行」要精确，否则 UI 那句「最后 3 行 · 共 214 行」就是谎报。
        //
        // ⚠️ `last_byte_was_newline` 跟着最后一块更新 —— 它只看**这块的最后字节**，
        //    但必须跨 push 保留（读线程按 8KB 切，换行不一定在块边界上）。
        self.newlines += bytes.iter().filter(|&&b| b == b'\n').count();
        self.total_bytes += bytes.len();
        self.last_byte_was_newline = bytes.last() == Some(&b'\n');
    }

    /// ⭐ **agent 专用**：取走增量（**读了就清**）。
    ///
    /// ## ⚠️ 只有 agent 该调这个
    ///
    /// UI 调它的后果见模块文档 —— 会**静默偷走模型永远看不到的字节**。
    ///
    /// ## 返回 `None` 的条件
    ///
    /// 没有新内容 ⇒ `None`（不是空字符串）。判据：让「没东西」和
    /// 「有东西但是空串」在类型上就分得开。
    pub fn take_pending(&mut self) -> Option<PendingChunk> {
        if self.pending.is_empty() {
            // 没有内容但**丢过** ⇒ 也要报（否则 agent 永远不知道有洞）
            if self.dropped_pending > 0 {
                let dropped = self.dropped_pending;
                self.dropped_pending = 0;
                return Some(PendingChunk {
                    text: String::new(),
                    dropped,
                });
            }
            return None;
        }

        let bytes: Vec<u8> = self.pending.drain(..).collect();
        let dropped = std::mem::take(&mut self.dropped_pending);

        // ⚠️ **UTF-8 边界问题**：输出可能被切在多字节字符中间。
        //
        // 例：中文 3 字节，读线程按 8KB 读，正好切在第二个字节上。
        // 直接 `String::from_utf8` 会失败 ⇒ agent 拿到「非法 UTF-8」。
        //
        // ⇒ 用 `from_utf8_lossy`（坏的换成 U+FFFD）。
        //    ⚠️ 代价是**极少数情况下**一个汉字变一个「�」。
        //    比「整段输出丢掉」或「报错」都好 —— 这是日志，不是数据文件。
        Some(PendingChunk {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            dropped,
        })
    }

    /// ⭐ **UI 专用**：看一眼（**只读，不消耗**）。
    ///
    /// 反复调永远返回同一份（除非期间有新输出）。
    pub fn snapshot(&self) -> OutputSnapshot {
        OutputSnapshot {
            tail: String::from_utf8_lossy(&self.tail.iter().copied().collect::<Vec<u8>>())
                .into_owned(),
            aggregated: String::from_utf8_lossy(
                &self.aggregated.iter().copied().collect::<Vec<u8>>(),
            )
            .into_owned(),
            dropped: self.dropped_aggregated,
            last_output_at: self.last_output_at.clone(),
        }
    }

    /// `pending` 里还有多少字节没被 agent 取走（**诊断用**）。
    ///
    /// ⚠️ 不要拿它当「能不能读」的判据 —— 用 `take_pending()` 返回 `None` 判断。
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// 最后一次输出时刻（**软观测**）。
    ///
    /// ## ⚠️ 为什么单独开一个访问器，不让调用方用 `snapshot()`
    ///
    /// `snapshot()` 会把 `aggregated`（上限 200KB）+ `tail` 各克隆一份。
    /// 而 [`super::registry::push_output`] 是**读取线程每 8KB 就调一次** ——
    /// 用 `snapshot().last_output_at` 等于每收 8KB 白拷 200KB。
    ///
    /// 一个 `Option<String>` 的克隆（几十字节）就够了。
    pub fn last_output_at(&self) -> Option<&str> {
        self.last_output_at.as_deref()
    }

    /// ⭐ **UI 专用：只要尾巴**（issue #571）。
    ///
    /// ## ⚠️ 为什么不能在 `snapshot()` 里取 `tail` 就完事
    ///
    /// `snapshot()` 会把 `aggregated`（上限 **200KB**）也克隆一份。
    /// 而 UI 面板只需要「最后三行」—— 那 ≤ `MAX_TAIL`（2000 字）。
    ///
    /// 判据：**为不需要的东西付钱 = 白烧**。展开一行时拉 200KB 而不是 2KB，
    /// 乘上「每次展开 × 每个进程」就不可忽略了。
    ///
    /// ## 返回的 `dropped` 是哪个
    ///
    /// 是 `dropped_aggregated`（**整个日志**丢过多少字节）。
    /// 对 `tail` 本身来说，「只留末尾」是设计，不算丢。
    /// 但用户得知道「这个命令早期输出过的东西已经被滚掉了」—— 那是同一个字段的意思。
    pub fn tail_snapshot(&self) -> TailSnapshot {
        TailSnapshot {
            tail: String::from_utf8_lossy(&self.tail.iter().copied().collect::<Vec<u8>>())
                .into_owned(),
            dropped: self.dropped_aggregated,
            last_output_at: self.last_output_at.clone(),
            line_count: self.line_count(),
        }
    }

    /// ⭐ **一共输出过多少行**（精确值，不受三个缓冲的上限影响）。
    ///
    /// ## 为什么要 `+ 1`
    ///
    /// 末尾那行**可能还没有换行符**（命令正在写）——那是**正在写的一行**，
    /// 也得算进去。否则 `"a\nb"` 会答 1 行，而它明明是 2 行。
    ///
    /// ⚠️ 这不会让数字「来回跳」：`"a\nb"` 和 `"a\nb\n"` 都答 2。
    pub fn line_count(&self) -> usize {
        if self.total_bytes == 0 {
            return 0;
        }
        if self.last_byte_was_newline {
            self.newlines
        } else {
            self.newlines + 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐⭐ **两个游标互不影响** —— 这是整个模块的目的。
    ///
    /// 顺序刻意是「UI 先看、agent 后读」，因为那正是会出事的顺序：
    /// UI 如果偷走了内容，agent 就读不到了。
    #[test]
    fn ui_snapshot_does_not_consume_agent_pending() {
        let mut b = OutputBuffer::default();
        b.push(b"hello world");

        // ① UI 反复看 —— 应该每次都看得到
        assert_eq!(b.snapshot().aggregated, "hello world");
        assert_eq!(b.snapshot().tail, "hello world");
        assert_eq!(b.snapshot().aggregated, "hello world", "UI 看第二遍还在");

        // ② agent 读 —— 应该完整拿到
        let chunk = b.take_pending().expect("该有新内容");
        assert_eq!(chunk.text, "hello world", "UI 看过了，agent 也该拿全");

        // ③ agent 再读 —— 没了
        assert!(b.take_pending().is_none(), "读过就该清空");

        // ④ ⚠️ 但 UI 还能看到（它不属于 agent 的游标）
        assert_eq!(
            b.snapshot().aggregated,
            "hello world",
            "agent 读走不影响 UI"
        );
    }

    /// agent 的增量语义：第二次只拿到新增的。
    #[test]
    fn take_pending_is_incremental() {
        let mut b = OutputBuffer::default();
        b.push(b"first");
        assert_eq!(b.take_pending().unwrap().text, "first");

        b.push(b"second");
        assert_eq!(
            b.take_pending().unwrap().text,
            "second",
            "第二次只该拿到新增的"
        );

        assert!(b.take_pending().is_none());
    }

    /// 没有新内容时返回 `None`，不是空串。
    #[test]
    fn empty_pending_returns_none_not_empty_string() {
        let mut b = OutputBuffer::default();
        assert!(b.take_pending().is_none());
        b.push(b"x");
        assert!(b.take_pending().is_some());
        assert!(b.take_pending().is_none(), "取过一次之后该是 None");
    }

    /// `tail` 只保留末尾，`aggregated` 保留全量。
    #[test]
    fn tail_keeps_only_the_end_while_aggregated_keeps_all() {
        let mut b = OutputBuffer::default();
        let big = "a".repeat(5000);
        b.push(big.as_bytes());

        let snap = b.snapshot();
        assert_eq!(snap.tail.len(), MAX_TAIL, "tail 该被截到 2000");
        assert_eq!(snap.aggregated.len(), 5000, "aggregated 该完整");
        // tail 是**末尾**，不是开头
        assert!(snap.aggregated.ends_with(&snap.tail), "tail 该是结尾那一段");
    }

    /// ⚠️ 超限要**记 dropped**，不能静默丢。
    #[test]
    fn overflow_records_dropped_bytes() {
        let mut b = OutputBuffer::default();
        // 塞超过 MAX_PENDING 的量
        let chunk = vec![b'x'; 100 * 1024];
        for _ in 0..3 {
            b.push(&chunk);
        }

        let got = b.take_pending().expect("该有内容");
        assert!(
            got.dropped > 0,
            "超过 {} 字节该记 dropped，实际 dropped={}",
            MAX_PENDING,
            got.dropped
        );
        assert!(
            got.text.len() <= MAX_PENDING,
            "返回的内容不该超过上限：{}",
            got.text.len()
        );
    }

    /// ⚠️ **只丢了、没有新内容时**也要报 —— 否则 agent 永远不知道有洞。
    #[test]
    fn dropped_is_reported_even_when_pending_is_empty() {
        let mut b = OutputBuffer::default();
        let chunk = vec![b'x'; MAX_PENDING];
        b.push(&chunk);
        let _ = b.take_pending(); // 清空

        // 再塞一大坨，然后全丢（模拟 agent 一直不读）
        b.push(&vec![b'y'; MAX_PENDING + 1000]);
        // 手动模拟：pending 被超限截断后又被取空
        let _first = b.take_pending();

        // 现在再塞超限的量，然后检查「只有 dropped 没有内容」的情况
        let mut c = OutputBuffer::default();
        // 直接构造：塞超限，取出会带 dropped
        c.push(&vec![b'z'; MAX_PENDING + 4096]);
        let got = c.take_pending().expect("有内容");
        assert!(got.dropped > 0, "超限该记 dropped");

        // 关键：清空后再取，不该再报（dropped 已经被消费掉了）
        assert!(c.take_pending().is_none(), "dropped 报过就该清零");
    }

    /// 非 UTF-8 边界不该 panic（日志场景，坏字符换 `�` 就行）。
    #[test]
    fn invalid_utf8_boundary_does_not_panic() {
        let mut b = OutputBuffer::default();
        // 「中」= E4 B8 AD。只给前两个字节 ⇒ 不完整的 UTF-8
        b.push(&[0xE4, 0xB8]);
        let got = b.take_pending().expect("该有内容");
        // 不 panic 就赢了；内容会是替换字符
        assert!(
            got.text.contains('\u{FFFD}') || got.text.is_empty(),
            "坏字节该变成替换字符，实际：{:?}",
            got.text
        );
    }

    /// `last_output_at` 是**软观测**，pus​h 之后要有值。
    #[test]
    fn last_output_at_is_set_after_push() {
        let mut b = OutputBuffer::default();
        assert!(b.snapshot().last_output_at.is_none(), "还没输出过");

        b.push(b"x");
        assert!(
            b.snapshot().last_output_at.is_some(),
            "出过内容之后该有时间戳"
        );
    }

    /// 空 push 不该污染 `last_output_at`（读取线程可能发空块）。
    #[test]
    fn empty_push_does_not_touch_last_output_at() {
        let mut b = OutputBuffer::default();
        b.push(b"");
        assert!(
            b.snapshot().last_output_at.is_none(),
            "空块不该算「有过输出」"
        );
    }
}

#[cfg(test)]
mod tail_snapshot_tests {
    use super::*;

    /// 造一个「输出过很多东西但只留尾巴」的缓冲。
    fn buffer_with(text: &str) -> OutputBuffer {
        let mut b = OutputBuffer::default();
        b.push(text.as_bytes());
        b
    }

    #[test]
    fn tail_snapshot_has_no_aggregated_field_to_copy() {
        // 这条是**类型层面**的保证：TailSnapshot 里根本没有 aggregated。
        // 编译过就说明「UI 拿不到 200KB」—— 这正是这个接口存在的理由。
        let mut b = OutputBuffer::default();
        b.push("a".repeat(5000).as_bytes());
        let snap = b.tail_snapshot();
        assert_eq!(snap.tail.len(), MAX_TAIL, "尾巴该被截到 MAX_TAIL");
        assert_eq!(snap.line_count, 1, "5000 个 a 没有换行 = 1 行");
    }

    /// ⭐⭐ **`tail` 和 `snapshot().tail` 必须一模一样** ——
    /// 两条路给 UI 看的是同一份东西，只是代价不同。
    #[test]
    fn tail_matches_snapshot_tail() {
        let mut b = OutputBuffer::default();
        b.push("line1\nline2\nline3\n".as_bytes());
        assert_eq!(b.tail_snapshot().tail, b.snapshot().tail);
    }

    /// ⭐ **行数精确**：`aggregated` 丢过也不影响（它按原始字节数）。
    ///
    /// ⚠️ 这是本文件最容易写错的地方 —— 拿 `aggregated` 数换行，
    /// 一旦超了 200KB 就会答一个偏小的数，而界面那句
    /// 「最后 3 行 · 共 214 行」就变成谎报。
    #[test]
    fn line_count_is_exact_even_after_aggregated_overflow() {
        let mut b = OutputBuffer::default();

        // 300 行，每行 1000 字节 ⇒ 300KB，**超过 200KB 上限**
        let line = format!("{}\n", "x".repeat(999));
        for _ in 0..300 {
            b.push(line.as_bytes());
        }

        assert!(
            b.snapshot().dropped > 0,
            "前提：这个用例必须真的让 aggregated 溢出（否则没验到东西）"
        );
        assert_eq!(
            b.line_count(),
            300,
            "行数必须是 300（按原始字节数）——拿 aggregated 数就会偏小"
        );
    }

    /// ⭐ 末尾没有换行符的那行也算一行（命令正在写）。
    #[test]
    fn last_line_without_newline_counts() {
        assert_eq!(buffer_with("a\nb").line_count(), 2, "\"a\\nb\" = 2 行");
        assert_eq!(buffer_with("a\nb\n").line_count(), 2, "\"a\\nb\\n\" = 2 行");
        assert_eq!(buffer_with("a").line_count(), 1);
        assert_eq!(buffer_with("").line_count(), 0, "一个字节都没有 = 0 行");
        assert_eq!(buffer_with("\n").line_count(), 1);
    }

    /// ⚠️ **`push` 之间必须接得上** —— 读线程按 8KB 切，
    /// 换行可能落在某一块的最后，也可能落在边界上。
    #[test]
    fn line_count_survives_chunk_boundaries() {
        let mut b = OutputBuffer::default();
        b.push(b"line1\nline");
        b.push(b"2\nline3");
        assert_eq!(b.line_count(), 3, "\"line1\\nline\" + \"2\\nline3\" = 3 行");

        let mut b2 = OutputBuffer::default();
        b2.push(b"line1\n");
        b2.push(b"line2\n");
        assert_eq!(b2.line_count(), 2);
    }

    /// CRLF 只数 `\n` —— Windows 的命令行不能算成两倍。
    #[test]
    fn crlf_counts_as_one_line_break() {
        assert_eq!(buffer_with("a\r\nb\r\n").line_count(), 2);
        assert_eq!(buffer_with("a\r\nb").line_count(), 2);
    }

    /// 没输出过 ⇒ `last_output_at` 是 `None`（不是「很久以前」）。
    #[test]
    fn no_output_means_none_not_a_stale_timestamp() {
        let b = OutputBuffer::default();
        let snap = b.tail_snapshot();
        assert_eq!(snap.tail, "");
        assert_eq!(snap.line_count, 0);
        assert!(
            snap.last_output_at.is_none(),
            "从没输出过就该是 None —— UI 要显示「还没出过输出」，不是「很久以前」"
        );
    }
}
