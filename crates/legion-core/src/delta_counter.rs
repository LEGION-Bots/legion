//! 增量段数计数器 —— 回答「这一轮到底流了几段」。
//!
//! # 它是干什么的
//!
//! 判断「**真流式** vs **憋到最后一次性吐**」需要一个数：
//! 一轮里 `Delta` 事件到达了几次。段数远大于 1 ⇒ 是真流式；
//! 段数 == 1 ⇒ 说明增量被合并了（桥接层把流攒完了）。
//!
//! # ⚠️ 为什么它是一个独立结构，而不是住在壳里的一个 `AtomicUsize`
//!
//! 原来这段逻辑住在 `legion-webui/src-tauri/src/agent_cmds.rs` 的 `TauriSink` 里：
//!
//! ```rust,ignore
//! let n = self.delta_count.load(Relaxed);
//! eprintln!("… 共 {n} 段增量");
//! self.delta_count.store(0, Relaxed);   // ← 读完清零
//! ```
//!
//! **两条语义，零条断言**：
//!
//! | 语义 | 怎么坏 | 有人会发现吗 |
//! |---|---|---|
//! | `n` = 本轮实际段数 | `load` 写早/写晚，差 1 | ❌ 没有 |
//! | 读完之后**清零** | 删掉 `store(0)` ⇒ 下轮累加 | ❌ 没有 |
//!
//! 删掉 `store(0)` **编译一切正常**，症状是「第二轮 6 段、第三轮 9 段」——
//! 看起来像「增量越来越多」，实际是没清零。**这比不打印更坏，因为它看起来像正常数据。**
//!
//! 而且它住在壳里 ⇒ **想测它得先起一个 Tauri runtime** ⇒ 事实上永远不会被测。
//!
//! ⇒ 抽到 core：**纯逻辑、零依赖、`cargo test -p legion-core` 直接验**。
//!    壳只负责「拿数 + 打日志」，一个业务判断都不留（AGENTS.md §3「壳归壳」）。
//!
//! # ⚠️ 已知缺口：「唯一证据」这四个字
//!
//! 原来那行注释写着「这是『真流式 vs 憋到最后』的**唯一证据**」——
//! **「唯一」本身就是设计缺陷的自白**：这个事实只存在于一个 `eprintln` 里，
//! 没有任何机器可验证的东西守着它。
//!
//! 本文件解决了「段数算得对不对」，但**没解决**「段数分散在 turn 期间 vs
//! 全在 `Done` 前一刻到达」—— 后者才是「真流式」的严格判据，
//! 需要记录增量的相对时刻，成本更高，留待 `ides-core#10` 测大结果时一起做。
//!
//! ⇒ **现在能断言的**：一轮流了几段、下一轮有没有从 0 起算。
//! **现在还不能断言的**：这些段的时间分布。

use std::sync::atomic::{AtomicUsize, Ordering};

/// 一轮内的增量段数。
///
/// 用法固定为两步：**流的时候 [`Self::bump`]，收尾时 [`Self::take`]**。
#[derive(Debug, Default)]
pub struct DeltaCounter {
    n: AtomicUsize,
}

impl DeltaCounter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 收到一段增量。
    pub fn bump(&self) {
        self.n.fetch_add(1, Ordering::Relaxed);
    }

    /// **读走段数并清零** —— 原子操作，不会出现「读到旧值」或「漏清」。
    ///
    /// ⚠️ 用 `swap(0)` 而不是 `load()` + `store(0)`：
    /// 后者中间有个窗口，两个线程同时收尾会**都读到同一个数**，
    /// 然后都清零 ⇒ 其中一轮的数字丢失。
    ///
    /// ⚠️ 也别写成 `load()` 就完事 —— 那样第二轮会从上一轮的数字继续累加，
    /// 症状是「段数一轮比一轮多」，看起来像增量在变多。
    pub fn take(&self) -> usize {
        self.n.swap(0, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 空的时候是零() {
        let c = DeltaCounter::new();
        assert_eq!(c.take(), 0);
    }

    #[test]
    fn 数出本轮实际段数() {
        let c = DeltaCounter::new();
        for _ in 0..3 {
            c.bump();
        }
        assert_eq!(c.take(), 3, "3 段增量就该报 3");
    }

    /// ⭐⭐ **这条是要害。**
    ///
    /// 没清零的症状是「第二轮 6 段、第三轮 9 段」——
    /// **看起来像增量越来越多，实际是没清零**。这比不打印更坏，
    /// 因为它是一条看起来正常的假数据。
    #[test]
    fn 第二轮从零起算不累加() {
        let c = DeltaCounter::new();
        for _ in 0..3 {
            c.bump();
        }
        assert_eq!(c.take(), 3);

        // 第二轮：只流了 2 段
        for _ in 0..2 {
            c.bump();
        }
        assert_eq!(
            c.take(),
            2,
            "⚠️ 第二轮报了 5 说明 take 没清零 —— 累加了上一轮的数字"
        );
    }

    #[test]
    fn 连续多轮各自独立() {
        let c = DeltaCounter::new();
        let expect = [4usize, 1, 0, 7];
        for want in expect {
            for _ in 0..want {
                c.bump();
            }
            assert_eq!(c.take(), want);
        }
    }
}
