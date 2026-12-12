//! **后台任务结束通知的投递口**（issue #495 阶段 ④）。
//!
//! ## 它解决什么
//!
//! 阶段 ②③ 之后，agent 能让命令后台跑、也能增量读输出 —— 但**它不知道什么时候跑完**。
//! 后台任务的全部价值就是「你去干别的，完事我叫你」，没有通知这半句就是空的。
//!
//! 更难的是：**turn 已经结束了**。进程的生命周期长过发起它的那一轮，
//! 所以通知不能挂在 turn 的返回值上 —— 必须**从外面插一条消息回去**。
//!
//! ## 为什么是「投递口 + 轮询线程」，而不是「每个进程一个 wait 线程」
//!
//! 因为 [`super::registry`] 的硬约束是**单一所有权**：`wait` / `try_wait`
//! 只能经由表里的 `Entry.child`。每个进程起一个线程去 `wait`，就得把 `Child`
//! 的所有权分出去 —— 那是拆掉护栏，不是加功能。
//!
//! 所以线程**只调对账**（`try_wait` 仍在表内），发现谁的终态是这一轮新变的，
//! 就投一条。一个线程管所有进程，跟进程数无关。
//!
//! ## ⚠️ 为什么是「轮询」而不是「事件」
//!
//! 平台没有「子进程退出」的跨平台事件（unix 要 `SIGCHLD` + 自管道，
//! Windows 没有对应物）。轮询 1 秒的代价可以忽略 —— 这是个**人手感知的量级**，
//! 不是性能敏感路径。
//!
//! ## ⚠️⚠️ 通知必须在**锁外**发
//!
//! 实现方（[`crate::ports::ProcessNotifier`]）会回调 `host.submit()`，
//! 而 host 里可能再拿别的锁。持着进程表的锁去调外部代码是死锁的标准配方
//! —— 跟 `host::submit` 那条「锁内只查表 + clone Arc，早点放锁」同一个纪律。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ports::ProcessNotifier;

use super::registry::{Finished, Stalled};
/// 轮询间隔。
///
/// 1 秒是**人感知的量级**：agent 不会因为晚 0.8 秒知道而做错事，
/// 而 100ms 级别的轮询会让空转成本白白乘十。
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

/// 全局唯一的投递口。
///
/// ⚠️ `None` = 没人接（测试 / 探针 / 壳还没装）—— 这时**静默不发**，
/// 不是错误。表照常工作，只是没人被通知。
static NOTIFIER: Mutex<Option<Arc<dyn ProcessNotifier>>> = Mutex::new(None);

/// 轮询线程起没起 —— 防重复起。
static SWEEPER_STARTED: AtomicBool = AtomicBool::new(false);

/// ⭐ **装上投递口**（壳在 host 建好之后调**一次**）。
///
/// ## 为什么装着它就顺带起线程
///
/// 因为「谁先谁后」这件事不该由调用方记得：
/// - 先起进程、后装 notifier ⇒ 那段时间里结束的进程没人通知
/// - 先装 notifier、后起进程 ⇒ 一切正常
///
/// 把起线程绑在 `set_notifier` 上，就只剩**一种**合法顺序：**先装，再用**。
/// 而壳的启动流程天然是「先装配好再开张」，不会违反它。
///
/// ## ⚠️ 重复调用是安全的
///
/// 后一次的覆盖前一次（热重载 / 测试建多个 host）。线程只起一次。
pub fn set_notifier(notifier: Arc<dyn ProcessNotifier>) {
    install(notifier);
    ensure_sweeper();
}

/// 测试用：**只装、不起线程**。
///
/// ⚠️ 为什么需要它：用例要确定性地调 [`tick`] 验接线。真线程每 1 秒自己抢一次，
/// 会把「刚结束的」先扫走 ⇒ 用例的 `tick` 拿到空 ⇒ **flaky**。
#[cfg(test)]
pub(crate) fn set_notifier_no_thread(notifier: Arc<dyn ProcessNotifier>) {
    install(notifier);
}

fn install(notifier: Arc<dyn ProcessNotifier>) {
    let mut slot = NOTIFIER.lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(notifier);
}

/// ⭐ **取出当前投递口**（issue #221 watchdog 用）。
///
/// 照 [`fire`] 的纪律：**clone 出 Arc 就放锁**，绝不在持锁时调用它。
/// watchdog 的 start 要在轮询线程里发通知，而后台线程持不了 `Arc<dyn AgentHost>`
/// （`submit` 不是 object-safe）——这个 getter 是它拿 notifier 的唯一路。
///
/// `None`（测试 / 探针 / 壳还没装）时返回 `None`，调用方用 Noop 顶上：
/// watchdog 照常起、只是没人被通知，跟 `fire`「没人接就静默」同口径。
pub fn notifier() -> Option<Arc<dyn ProcessNotifier>> {
    NOTIFIER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// ⭐ **轮询线程的一拍** —— 扫一遍 + 投递。
///
/// ## 拍里做两件事（issue #692 加了第二件）
///
/// ```text
/// ① sweep_finished → fire          ← 任务结束了
/// ② sweep_stalled  → fire_stalled   ← 任务还没结束，但跑太久了
/// ```
///
/// ## ⚠️ 为什么两件在同一拍（而不是各起一个线程）
///
/// 两件事的**触发条件完全不同**（一个看 `try_wait` 的返回，一个看 `Instant` 的差值），
/// 但它们共享**同一个对象池**（进程表）和**同一个人手感知量级**（1 秒）。
/// 各起一个线程 = 两条 1 秒循环去抢同一把锁，不仅白花，还让「表是什么时候被对账的」
/// 变成两个时间点。
///
/// ## ⚠️ 顺序不能反
///
/// `sweep_finished` 先跑：它负责 `try_wait` 对账，把状态从 `Running` 推到终态。
/// 反过来的话，一个「刚好在这一秒里结束、且早就超了阈值」的任务会在
/// `sweep_stalled` 里被当成「还在跑」而多发一条「还在跑」——
/// 而那时它已经结束了（假消息）。
///
/// ⚠️ `sweep_stalled` 自己也会判 `is_terminal`（不依赖调用顺序的正确性），
/// 但顺序对了能少一次白跑。
///
/// ## ⚠️ 为什么抽出来（而不是写在 `loop` 里）
///
/// `loop { sleep; sweep; fire }` 里**真正会写错的只有「sweep 之后忘了 fire」**
/// 这一件事，而它一旦漏了：生产里通知**永远发不出去**，但谁都看不出来
/// （表照常工作，agent 只是永远不知道任务跑完了）。
///
/// 抽出来之后，用例能确定性地调这一拍 —— 那半根接线就是被测的了。
/// 剩下的 `sleep` 循环没什么可错的，靠端到端实跑验。
pub(crate) fn tick() {
    // ⚠️ 两行分开写：`sweep_*` 自己拿放锁，`fire*` 在锁外 ——
    //    让「锁的边界」在代码里看得见
    let finished = super::registry::sweep_finished();
    let stalled = super::registry::sweep_stalled();
    fire(finished);
    fire_stalled(stalled);
}

/// 卸掉投递口（测试用：一个用例装完得能清干净，不然污染下一个）。
#[cfg(test)]
pub(crate) fn clear_notifier() {
    let mut slot = NOTIFIER.lock().unwrap_or_else(|e| e.into_inner());
    *slot = None;
}

/// ⭐ **投递**（锁外调用，见模块文档）。
///
/// ## ⚠️ 先 clone 出 `Arc` 再放锁
///
/// 实现方的 `finished()` 可能耗时（要投进 agent 的队列），
/// 持着 `NOTIFIER` 的锁去调它，就等于把「装 notifier」也堵住。
pub(crate) fn fire(finished: Vec<Finished>) {
    if finished.is_empty() {
        return;
    }
    let notifier = NOTIFIER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(notifier) = notifier else {
        return; // 没人接 —— 静默，不是错误
    };
    for f in finished {
        notifier.finished(&f.row.agent, f.notice());
    }
}

/// ⭐ **投递「跑太久」告警**（issue #692，锁外调用）。
///
/// ## ⚠️ 和 [`fire`] 一样：先 clone 出 `Arc` 再放锁
///
/// 实现方的 `stalled()` 也会回调 host，持着 `NOTIFIER` 的锁去调它
/// 等于把「装 notifier」也堵住。
///
/// ## ⚠️ oneshot 的去重**不在这里**
///
/// 去重在 [`super::registry::sweep_stalled`] 里——它在**同一个锁内**
/// 把 `stall_notified` 置位。放这儿做的话需要第二个「已发过」集合，
/// 那就是两份状态了。
pub(crate) fn fire_stalled(stalled: Vec<Stalled>) {
    if stalled.is_empty() {
        return;
    }
    let notifier = NOTIFIER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(notifier) = notifier else {
        return; // 没人接 —— 静默，不是错误
    };
    for s in stalled {
        notifier.stalled(&s.row.agent, s.notice());
    }
}

/// 起轮询线程（只起一次）。
fn ensure_sweeper() {
    if SWEEPER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("legion-proc-notify".to_string())
        .spawn(sweeper_loop);

    if let Err(e) = spawned {
        // ⚠️ 起不来不是致命错：表照常工作，只是没人被通知。
        //    但**必须重置标志**，否则以后再也不试（那才是真的静默残废）。
        eprintln!("⚠️ 后台任务通知线程起不来：{e}（任务仍可查，但不会主动通知）");
        SWEEPER_STARTED.store(false, Ordering::SeqCst);
    }
}

/// ⚠️ 连续 panic 时，日志的节流窗口（每这么多拍才再喊一句）。
///
/// 一拍 panic 一条日志的话，一个确定性 bug 会以每秒 1 条把日志刷到 50MB 上限，
/// 把**出事前后的有用上下文冲掉** —— 那比不记还差。
const PANIC_LOG_EVERY: u64 = 60;

/// ⭐ **轮询线程的线程体**：一拍一拍地推进，**任何一拍炸了都不许把线程带走**。
///
/// ## 为什么必须包 `catch_unwind`（issue #1268）
///
/// #1245 把 `panic` 从 `abort` 改成 `unwind` 之后，这条线程**第一次**可能「起来了又死」：
/// 改之前线程里一 panic 整个进程就 abort，根本走不到「线程死了、进程还活着」这个状态。
///
/// 而它真会发生：`tick()` 里 `fire()` 会调 [`ProcessNotifier::finished`] 的实现方
/// （宿主回调 `host.submit()`）—— **第三方代码在后台线程上跑，panic 是它的正常失败模式**。
///
/// 后果是这一整套最难发现的那种：线程死、进程活、`SWEEPER_STARTED` 仍是 `true`
/// ⇒ `ensure_sweeper()` 再也不会重起 —— 之后**所有**后台任务的完成通知永久不发，
/// 界面上一点痕迹都没有。
///
/// ## ✅ 保证什么
///
/// 线程**不倒**：这一拍炸了，下一秒照常推进，后续通知照常投递。
///
/// ## ❌ 不保证什么（写清，免得被当成全称保证）
///
/// - **正在投递的那一条会丢**。`sweep_finished()` 已经把它推成终态并标记「已报过」
///   （幂等，见 [`super::registry::sweep_finished`]），panic 之后不会再报它。
///   接住的只是「线程不死」，不是「事务」——这里没有事务可回滚。
/// - **不重置 `SWEEPER_STARTED`**：线程根本不需要重起，重置反而会让下一次
///   `set_notifier()` 再多起一条线程，两条抢同一张表。
/// - **不静音 panic hook**：每一拍真 panic 的 stderr 那行还是会出现（`set_hook` 是
///   全局副作用，会影响宿主自己的崩溃记录，不能在这里动）。日志这一面另外节流。
///
/// ## ⚠️ 依赖 `panic = "unwind"`
///
/// `panic = "abort"` 时本函数是**死代码**（进程当场死，轮不到接）。那条决策
/// 是 #1245 定的，并且有闸门守着（`crates/panic-profile-probe`）。
fn sweeper_loop() {
    let mut consecutive_panics: u64 = 0;

    loop {
        std::thread::sleep(SWEEP_INTERVAL);

        match std::panic::catch_unwind(tick) {
            Ok(()) => {
                if consecutive_panics > 0 {
                    tracing::warn!(
                        target: "legion::processes.notify",
                        consecutive_panics,
                        "后台任务通知线程已恢复：连续 {} 拍 panic 之后又正常推进了（\
                         期间结束的任务，通知可能漏了，但线程一直活着）",
                        consecutive_panics
                    );
                    consecutive_panics = 0;
                }
            }
            Err(payload) => {
                consecutive_panics += 1;

                // ⚠️ 节流：第 1 次必喊，之后每 PANIC_LOG_EVERY 拍一次并在计数里
                //    写明「已经连挂了多久」—— 不是只看第一条就以为是一次性的。
                if consecutive_panics == 1 || consecutive_panics % PANIC_LOG_EVERY == 0 {
                    tracing::warn!(
                        target: "legion::processes.notify",
                        consecutive = consecutive_panics,
                        panic = %panic_message(payload.as_ref()),
                        "后台任务通知线程里一拍 panic 了，**已接住、线程继续跑**：\
                         这一拍正在投递的通知会丢（该任务状态已是终态，不会重报），\
                         但下一拍起照常。连续第 {} 拍。",
                        consecutive_panics
                    );
                }
            }
        }
    }
}

/// 从 `catch_unwind` 的 payload 里取一句人话。
///
/// ## ⚠️ 参数必须是 `&(dyn Any + Send)`，调用点写 `payload.as_ref()`
///
/// 写成 `&payload`（`payload: Box<dyn Any + Send>`）会得到**错的具体类型**：
/// `&Box<dyn Any + Send>` 能 unsize 成 `&dyn Any`，而那个 `dyn Any` 的
/// 具体类型是 **`Box<dyn Any + Send>` 自己**，不是它装的 `&str` / `String`
/// ⇒ 两个 downcast 都失败，**永远是「读不出来」**，不报错。
///
/// 实测（`rustc 1.99.0 --edition 2021`，三种 panic 形状全部读不出）：
///
/// ```text
/// panic!("字面量")          => 读不出来
/// panic!("格式化 {}", 42)   => 读不出来
/// panic!("{s}")（String）    => 读不出来
/// ```
///
/// 改了 `as_ref()` 之后三种都读得出。这也是为什么回归用例断言了
/// `panic` 字段**真的含那段话** —— 只断言「有这条 warn」会放过它。
///
/// ⚠️ 拿不到时**不能返回空串** —— 「panic=」后面什么都没有，读日志的人会以为
/// 是日志模块自己坏了。宁可写一句明确的「读不出来」。
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "（panic 信息不是字符串，读不出来）".to_string()
    }
}
