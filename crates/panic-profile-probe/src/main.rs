//! 闸门：#1245 —— **`[profile.release]` 必须是 `panic = "unwind"`**。
//!
//! # 它守的是什么
//!
//! legion 有 6 处生产代码包着 `std::panic::catch_unwind`（`domain::account`
//! 5 处、`legion-ides/src/browser_tool.rs` 的 `Drop` 1 处），注释里写着
//! 「接住 panic —— 数据源是外部实现，它 panic 不该把整个 IPC 线程带崩」。
//!
//! `panic = "abort"` 下**那些守护一行都跑不到**：panic 直接 abort 进程，
//! `catch_unwind` 退化成 `assert!(true)`。外部 SDK 在网络层 panic 一次，
//! 用户看到的是 legion 整个消失。
//!
//! # 为什么不能「grep Cargo.toml 有没有 abort」
//!
//! 那验的是**声明**，不是**行为**：
//! - 改配置的人和被改的文件可以不是同一个（`.cargo/config.toml`、
//!   环境变量 `RUSTFLAGS`、下游覆盖；这里 `[patch.crates-io]` 那条浮动依赖
//!   就说明这个仓库的构建是会被外部影响的）。
//! - `grep` 在注释里也能匹配到（`Cargo.toml` 里现在就有 `abort` 这三个字，
//!   在解释为什么**不用**它）。
//!
//! ⇒ 这里用 `cfg!(panic = "unwind")`（编译期的事实）**和**真的 panic 一次
//! 再看进程活不活（运行时的事实）。两条都必须过。
//!
//! # 怎么跑
//!
//! ```text
//! cargo run --release -p panic-profile-probe
//! ```
//!
//! - `panic = "unwind"` ⇒ 打印 `PROBE_PASS`、退出码 **0**
//! - `panic = "abort"`  ⇒ **编不过**（下面的 `compile_error!`）
//!
//! # ⚠️ 它验不到什么（别把绿当全绿）
//!
//! 它验的是「**profile 让 `catch_unwind` 生效**」这条机制，不是那 6 处真实
//! 调用点。没包 `catch_unwind` 的路径（`legion-mail/src/render.rs` 的
//! `render_pack`，经 `mark_then_deliver` 跑在 `legion-core` 的
//! `legion-proc-notify` 轮询线程上）改了 profile **不再 abort 整个进程**，
//! 而是那条线程静默死掉（实测 exit=0）—— 那是另一种失败形态，
//! 不归这个探针管：那条靠的是编译期穷尽。

// ── 判据 ①：编译期。abort 下直接编不过，比运行起来再 abort 更早、更直接。──
#[cfg(panic = "abort")]
compile_error!(
    "[profile.release] 是 panic = \"abort\" —— domain::account 的 5 处和 \
     browser_tool.rs 的 catch_unwind 全是死代码，外部 SDK panic 会让 legion \
     整个进程消失。见 #1245（Cargo.toml 里写着为什么必须是 unwind）。"
);

use std::panic::{catch_unwind, AssertUnwindSafe};

/// 模拟「外部实现」：真实代码里是 ides 那边的网络层。
///
/// 这里的 panic 是**故意的** —— 探针要的就是一次真的崩溃。
#[inline(never)]
fn external_sdk_call() {
    panic!("probe: 模拟外部 SDK 在网络层 panic（#1245 闸门，这是预期行为）");
}

/// 模拟 `domain::account::current()` 的守护层：`catch_unwind` 包一次调用。
///
/// 返回 `true` = 被接住并降级了（期望）；`false` = 调用正常返回了（探针自己错了）。
#[inline(never)]
fn guarded_command() -> bool {
    catch_unwind(AssertUnwindSafe(external_sdk_call)).is_err()
}

/// 模拟 WebKit 注册给 ObjC 的那个回调。
///
/// ⚠️ `extern "C"` 不是装饰：真实的 IPC 路径就是从这里进来的
/// （`wry` 的 `attach_ipc_handler` 把 Rust 回调交给 WebKit，栈上那一帧是
/// ObjC）。`catch_unwind` 要**在这道边界内侧**接住 panic —— 一旦让 panic
/// 穿过 `extern "C"`，Rust 会用 `non-unwinding panic` 把它变回 abort。
#[inline(never)]
extern "C" fn ipc_callback() -> u8 {
    if guarded_command() {
        1 // 接住了，降级返回
    } else {
        0 // 不该走到这儿
    }
}

fn main() {
    // ── 判据 ②：运行时。编译期过了，还要证明机制真的生效。──
    //
    // 默认 panic hook 会往 stderr 打一段「thread panicked at ...」——
    // 那是**预期噪音**，不是失败。不静音它：万一哪天 panic 真的跑飞了，
    // 这段输出就是唯一的现场。
    let f: extern "C" fn() -> u8 = ipc_callback;
    let rc = f();

    println!("PROBE_CFG_UNWIND={}", cfg!(panic = "unwind"));

    if rc != 1 {
        eprintln!(
            "PROBE_FAIL: catch_unwind 没接住 panic（rc={rc}）—— \
             profile 声称 unwind，但行为不是。见 #1245。"
        );
        std::process::exit(1);
    }

    // 走到这里说明：panic 发生了、在 extern "C" 边界内侧被接住、
    // 回调正常返回、进程还活着。
    println!("PROBE_PASS: panic 被 catch_unwind 接住，进程存活（#1245）");
}
