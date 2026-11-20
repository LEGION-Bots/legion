//! **跨进程**的浏览器测试互斥（#697）。
//!
//! ⚠️ 只给测试用：生产代码不该调它。`#[doc(hidden)]` + 名字带 `test` 是刻意的。
//!
//! # 为什么需要它
//!
//! `cargo test --workspace` 会**并行起多个 test binary**，而浏览器相关的互斥
//! 全部是**进程内**的：
//!
//! | 机制 | 在哪 | 跨进程有效吗 |
//! |---|---|---|
//! | `browser_lock()`（`tokio::Mutex`） | `legion-ides/tests/browser_tool.rs` | ❌ 每个 binary 一份 |
//! | `PORT_RESERVED` | `launch.rs` | ❌ 每个 binary 一份 |
//!
//! ⇒ 两个 binary 会**同时**去抢 `9333..9433`。
//!
//! ## 实测（2026-11-20，`browser_tool` ∥ `cdp` 并发 3 轮）
//!
//! | 轮 | `browser_tool` | `cdp` |
//! |---|---|---|
//! | 1 | **22 过 / 1 红** `click_on_link_changes_url` | 3 过 |
//! | 2 | **22 过 / 1 红**（同一条，同一条错误） | 3 过 |
//! | 3 | 23 过 | 3 过 |
//!
//! 红的那条报的是一字不差的 `eval 失败：没有打开的浏览器，先 open` ——
//! 跟 #696 那次全量跑红**完全同型**。
//!
//! 另有一组直接测端口分配的探针（4 个进程并发跑 `open`）：
//! **4/4 全部拿到同一个端口**，而且全部报「成功」—— 因为
//! [`super::launch::wait_cdp_ready`] 原来只看「端口通不通」，不看
//! 「那是不是我起的那个浏览器」（已修，见那里的注释）。
//!
//! # 为什么用「占一个 TCP 端口」当锁
//!
//! | 做法 | 崩溃残留 | 新依赖 |
//! |---|---|---|
//! | lockfile + `create_new` | ❌ 得自己判持锁进程存活 | 无 |
//! | OS 文件锁（`flock` / `LockFileEx`） | ✅ | `fs2` / `libc` |
//! | **占一个 TCP 端口** | ✅ **内核在进程退出时释放** | **无** |
//!
//! 选最后一个：跨平台、零依赖、`kill -9` / 崩溃 / 断电都不会留锁。
//!
//! ⚠️ **不设 `SO_REUSEADDR`** —— `std::net::TcpListener::bind` 默认不设
//! （Unix 也不设），所以第二个 `bind` 会真的失败。要是哪天有人给它加了
//! `SO_REUSEPORT`，这把锁就**静默失效**了：两个进程都拿到「锁」，
//! 测试又开始互相踩，而且不会有任何报错。
//!
//! # 用法
//!
//! ```rust,ignore
//! // 同步测试
//! let _lock = legion_core::browser::test_lock::acquire_blocking();
//!
//! // tokio 测试（阻塞等锁不能占着 runtime 线程）
//! let _lock = tokio::task::spawn_blocking(legion_core::browser::test_lock::acquire_blocking)
//!     .await
//!     .expect("锁线程挂了");
//! ```

use std::net::TcpListener;
use std::time::{Duration, Instant};

/// 锁占用的端口。
///
/// ⚠️ 选在 `PORT_RANGE_START..PORT_RANGE_END`（`9333..9433`）**之外** ——
/// 否则它会成为产品/测试端口分配的一个「永远被占用」的坑。
const LOCK_PORT: u16 = 9434;

/// 默认最多等多久。真机上 `browser_tool` 一个 binary 就要 40~80 秒，
/// 留足余量：等不到说明**有另一个进程真的卡住了**，那时该报错而不是无限等。
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);

/// 持锁期间活着就有效；`Drop` 关掉监听器 ⇒ 端口释放 ⇒ 下一个进程能拿到。
///
/// 不需要 `Drop` 实现：`TcpListener` 自己的 `Drop` 就会关掉它。
#[derive(Debug)]
pub struct BrowserTestLock {
    _listener: TcpListener,
}

/// 拿跨进程锁（**阻塞**，最多 [`DEFAULT_TIMEOUT`]）。
///
/// 拿不到会 **panic** —— 不清不楚地跳过比红更糟：
/// 「两个进程同时跑浏览器测试」本身就是 #697 要消灭的场景。
pub fn acquire_blocking() -> BrowserTestLock {
    acquire_with_timeout(DEFAULT_TIMEOUT)
}

/// 占**一个随机端口**——拿到的锁永远不会和别人冲突。
///
/// ⚠️ **只为负向验证存在**：验证「跨进程锁真的在起作用」时，需要把锁
/// 换成「名义上还在、实际上不互斥」的东西，看测试是不是真的变红 / 变快。
/// 生产/普通测试都该用 [`acquire_blocking`]。
#[doc(hidden)]
pub fn acquire_uncontended() -> BrowserTestLock {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("拿一个随机端口当占位锁");
    BrowserTestLock {
        _listener: listener,
    }
}

/// 同 [`acquire_blocking`]，但可以指定等多久。
pub fn acquire_with_timeout(timeout: Duration) -> BrowserTestLock {
    let deadline = Instant::now() + timeout;
    let mut announced = false;
    loop {
        match TcpListener::bind(("127.0.0.1", LOCK_PORT)) {
            Ok(listener) => {
                return BrowserTestLock {
                    _listener: listener,
                }
            }
            Err(e) => {
                if Instant::now() >= deadline {
                    panic!(
                        "等不到浏览器测试的跨进程锁（端口 {LOCK_PORT}，等了 {timeout:?}）。\n\
                         这说明**另一个测试进程**还占着它 —— 要么它卡住了，\n\
                         要么有个非测试进程碰巧占了 {LOCK_PORT}。\n\
                         上一次 bind 的错误：{e}"
                    );
                }
                if !announced {
                    eprintln!(
                        "[browser-test-lock] 另一个进程正在跑浏览器测试，排队等锁（端口 {LOCK_PORT}，最多 {timeout:?}）"
                    );
                    announced = true;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 🔴 **两个持有者不能同时成立** —— 这是这把锁唯一的职责。
    ///
    /// 不测「第一次能拿到」（那个必然成立，没有信息量），
    /// 测的是「拿着的时候别人拿不到」。
    #[test]
    fn 拿着锁的时候别人拿不到() {
        let first = acquire_with_timeout(Duration::from_secs(5));

        // 第二个也必须用**同一个端口**才叫互斥 —— 直接 bind 一次模拟「另一个进程」
        let second = TcpListener::bind(("127.0.0.1", LOCK_PORT));
        assert!(
            second.is_err(),
            "锁被持有时端口 {LOCK_PORT} 还能被绑上 ⇒ 这把锁是假的，\
             两个进程会同时跑浏览器测试（#697 原样复发）"
        );

        drop(first);

        // 放掉之后必须能再拿到，否则「跑完一轮就再也跑不了」
        let third = TcpListener::bind(("127.0.0.1", LOCK_PORT));
        assert!(third.is_ok(), "锁放掉之后端口 {LOCK_PORT} 应该能被重新绑上");
    }
}
