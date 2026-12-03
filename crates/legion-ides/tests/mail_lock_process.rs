//! 排他锁的**真·跨进程**判据（#1231）。
//!
//! ## 为什么不放在 `src/mail_lock.rs` 的单测里
//!
//! 单测里 `ExclusiveLock::acquire` 两次拿到的是同一个进程的第二个句柄 ——
//! 那验的是「同进程内两个句柄互斥」（库/内核的语义），**不是**单子要的那件事：
//!
//! > 起第二个实例 ⇒ 第一份继续跑，第二份**拒绝启动入站循环并说出来**（带 pid）
//!
//! 「第二个实例」是**另一个进程**。同进程能测出来的东西，跨进程不一定成立
//! （反过来也一样），所以这里真起一个子进程。
//!
//! ## 子进程怎么起
//!
//! 用 `std::env::current_exe()` —— 就是测试二进制自己，靠 `--exact` 只跑下面
//! 那个 `#[ignore]` 的用例。这样不需要额外的 helper crate / `assert_cmd`。
//!
//! ⚠️ 子进程**必须自己声明「我拿到了」**，父进程读到那个声明才允许往下判。
//! 这条是 2026-11-30 探针 v1 栽的地方：v1 直接报「子进程持锁时我还能开 ⇒
//! 排他失效」，真相是**子进程压根没持上锁**（命令行是拼字符串传的，它没跑到
//! 持锁那一行）。**探针要先证明它会失败，才配报成功。**
//!
//! ## ⚠️ 声明走**文件**，不走 stdout
//!
//! 第一版让子进程 `println!("HELD <pid>")`，父进程 `read_line` 等它 —— **实测挂了**：
//! libtest 会先往 stdout 写 `test child_holds_the_lock ... `（**不带换行**），
//! 子进程那句话紧接在同一行后面：
//!
//! ```text
//! test child_holds_the_lock ... HELD 49144
//! ```
//!
//! 于是 `line.starts_with("HELD ")` 永远为假。**stdout 是 libtest 的地盘，
//! 前缀随时会变** —— 拿它当跨进程信号通道等于把判据建在别人的格式上。
//!
//! ⇒ 改成：子进程拿到锁后写一个 ready 文件（`<lock>.held`），父进程轮询它。
//! stdout 只用来在超时时打印现场（诊断），不参与判定。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use legion_ides::mail_lock::ExclusiveLock;

/// 本文件里所有**碰 flock** 的用例共用一把进程内闸门（#1322）。
///
/// ## 为什么必须串行
///
/// 同二进制的用例默认**并发**跑。`second_process_…` 会 `Command::spawn` 一个子进程，
/// 而 fork 会把整个 fd 表复制给子进程 —— 包括**同一时刻另一个线程手里那把 flock 的 fd**。
///
/// flock 挂在 *open file description* 上：`same_process_…` 里 `drop(first)` 只关了自己那份
/// 副本，子进程 exec 之前那份还在 ⇒ 锁没放掉 ⇒ 下一行 `acquire` 撞见「还有人持锁」。
/// 红的时候报的 pid 常常是**自己**（锁文件内容没变过），看起来像「排他失灵」，其实是假红。
///
/// ⇒ 让「有 drop/acquire 竞争窗口的用例」和「会 fork 的用例」**不同时在场**，窗口就不存在。
///   这不是让它慢，是让它**可判定**：并发下这一格压根测不出东西。
///
/// ## 为什么不是 `serial_test`
///
/// #1322 正文倾向那个 crate。这里没跟，三个理由：
/// 1. 需求只有「本文件三条用例别同时跑」，`std` 够用，**依赖少一条是一条**；
/// 2. 它能把这件事实**写在用例旁边** —— 跨文件生效反而容易让人以为「加了注解就安全了」；
/// 3. 将来真有别的文件起子进程 + 用 flock，那该抽成共享夹具，不是再加一层属性。
///
/// ⚠️ 取 gates 时**吞掉中毒**：某条用例 panic 之后，别让后续用例红在 `PoisonError` 上。
///    那会把真因（第一条为什么 panic）藏成一句「有人的锁中毒了」，是新的假红。
static FLOCK_GATE: Mutex<()> = Mutex::new(());

/// 闸门里现在有几个人。正常恒 1；>1 = 闸门没挡住。
static IN_GATE: AtomicUsize = AtomicUsize::new(0);

/// 闸门的句柄。**必须绑到一个有名字的变量上**（`let _gate = …`），
/// 否则 `let _ = …` 会当场 drop，闸门等于没加。
struct GateGuard {
    /// 它存在的意义就是**被持有**，不是被读 —— 下划线前缀告诉校验器这一点。
    _guard: MutexGuard<'static, ()>,
}

impl Drop for GateGuard {
    fn drop(&mut self) {
        IN_GATE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// ⭐ 这行 `assert_eq!` 是本修法**自己的判据**。
///
/// 没有它，「改成串行」和「压根没改」在本机（Windows 造不出那个 fork 窗口）
/// 长得一模一样 —— 两边的绿都没有信息量。
///
/// 它测的不是平台行为，是**闸门真在挡人**这个事实：并发度一旦 >1，
/// 说明要么某条用例漏了闸门，要么 `let _gate` 被写成 `let _ =`（立即 drop），
/// 而那正是 #1322 那个假红的现场。
fn flock_gate() -> GateGuard {
    let g = FLOCK_GATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = IN_GATE.fetch_add(1, Ordering::SeqCst) + 1;
    assert_eq!(
        now, 1,
        "两条用例同时在 flock 段里（并发度 {now}）—— 闸门没挡住。\
         这就是 #1322 假红的产生条件：一条在 drop/acquire 之间，另一条 fork 了。"
    );
    GateGuard { _guard: g }
}

/// 子进程用来报「我持有锁了」的旁路文件（理由见模块头）。
fn ready_path(lock: &Path) -> PathBuf {
    let mut s = lock.as_os_str().to_os_string();
    s.push(".held");
    PathBuf::from(s)
}

fn probe(tag: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix(&format!("legion-mail-lock-{tag}-"))
        .tempdir()
        .expect("建临时目录失败 —— 探针坏了");
    let path = dir.path().join("ilink.lock");
    (dir, path)
}

/// 子进程角色：拿到锁，写 ready 文件，然后睡着等被砍。
///
/// `#[ignore]` 让它不参与正常跑；父用例用 `--ignored --exact` 单独点它。
#[test]
#[ignore = "只作为子进程被 mail_lock_process 里的用例启动，不单独跑"]
fn child_holds_the_lock() {
    let path = std::env::var("LEGION_LOCK_PROBE")
        .expect("这个用例只该被子进程启动，必须带 LEGION_LOCK_PROBE");
    let lock_path = PathBuf::from(&path);
    let _lock = ExclusiveLock::acquire(&lock_path)
        .unwrap_or_else(|e| panic!("子进程自己都没拿到锁，父测试没有意义：{e}"));

    // ⚠️ 先写文件再 flush —— 父进程只认这个文件。内容里带上 pid，
    //    这样「子进程真持锁」和「子进程报的 pid」两个事实一起到。
    std::fs::write(ready_path(&lock_path), format!("{}", std::process::id()))
        .expect("写 ready 文件失败 —— 探针坏了");

    // 等父进程来杀。被杀时进程直接消失，锁随句柄一起没 —— 这正是在验的东西。
    std::thread::sleep(Duration::from_secs(120));
}

/// 判据 1 + 3（合一）：第二个进程被拒**且带 pid**；把持锁进程砍掉后能立刻接管。
///
/// 两条合在一个用例里是因为它们共享同一个「子进程还活着」的现场 ——
/// 拆成两个用例会需要起两次子进程，而第二次起的那份和第一次的断言没有关系。
#[test]
fn second_process_is_refused_with_pid_then_takes_over_after_kill() {
    // 我是 fork 源：跑我的时候不许有人在「drop 与 acquire 之间」。
    let _gate = flock_gate();
    let (_dir, path) = probe("xproc");

    // ── 0. 基线：没人持锁时我拿得到 ─────────────────────────────────
    // 没有这一条，下面的「被拒」也可能是路径坏了 / 权限不对，而两者长得一样。
    {
        let baseline = ExclusiveLock::acquire(&path).expect("基线：空路径应当拿得到锁");
        drop(baseline);
    }

    // ── 1. 起真·子进程持锁 ─────────────────────────────────────────
    let exe = std::env::current_exe().expect("拿不到自己的路径");
    let mut child = Command::new(exe)
        .args([
            "--exact",
            "child_holds_the_lock",
            "--ignored",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env("LEGION_LOCK_PROBE", &path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("起不了子进程");

    // 等它自己声明「持锁了」（最多 30 秒）。超时就是探针坏了，不是「排他成立」。
    let ready = ready_path(&path);
    let ready_pid = wait_for_ready(&ready, &mut child, Duration::from_secs(30));
    let child_pid: u32 = ready_pid
        .parse()
        .unwrap_or_else(|_| panic!("ready 文件里不是 pid：{ready_pid:?}"));
    assert_eq!(child_pid, child.id(), "子进程报的 pid 跟进程表里的不是一个");

    // ── 2. 持锁期间，本进程必须被拒 ────────────────────────────────
    let held = match ExclusiveLock::acquire(&path) {
        Ok(_) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("子进程持锁时本进程也拿到了 ⇒ 排他没生效，两个实例会一起 poll");
        }
        Err(h) => h,
    };
    assert_eq!(
        held.pid,
        Some(child_pid),
        "拒是拒了，但没说清是谁占着 —— 判据 1 要的是「带 pid 说出来」"
    );
    // 那句话是给人看的，所以顺手验一下它真的带着 pid（不是只有字段里有）。
    assert!(
        held.to_string().contains(&format!("pid={child_pid}")),
        "错误文案里没带 pid，用户看到只会是「微信没起」：{held}"
    );

    // ── 3. 砍掉持锁进程（≈ kill -9）⇒ 立刻能接管 ────────────────────
    child.kill().expect("杀不掉子进程");
    let _ = child.wait();

    // ⚠️ 这里**不 sleep**。要验的正是「进程一死锁就没」，等一下再试就把
    //    「陈旧残留」这个失效模式盖掉了 —— 而 #1231 正文担心的正是它。
    match ExclusiveLock::acquire(&path) {
        Ok(taken) => drop(taken),
        Err(e) => panic!("持锁进程已经被砍了却还拿不到 ⇒ 有残锁，需要接管逻辑：{e}"),
    }

    let _ = std::fs::remove_file(&ready);
}

/// 判据 1 的同一进程版：两个句柄互斥 —— 但**第二个也说得清是谁**。
///
/// 为什么单测里还要再来一条：跨进程用例起子进程慢（测试二进制要重新初始化），
/// 而 CI 上它是最容易被拖慢的一条。这条几毫秒，能把「pid 写进文件了没有」
/// 这个纯逻辑钉在快速路径上。
#[test]
fn same_process_second_handle_is_refused_and_names_the_holder() {
    // 我是那个有「drop 与 acquire 之间」窗口的：跑我的时候不许有人 fork。
    let _gate = flock_gate();
    let (_dir, path) = probe("self");
    let first = ExclusiveLock::acquire(&path).expect("第一把应拿到");

    let held = match ExclusiveLock::acquire(&path) {
        Ok(_) => panic!("同一进程内第二个句柄也拿到了 ⇒ 排他没生效"),
        Err(h) => h,
    };
    assert_eq!(
        held.pid,
        Some(std::process::id()),
        "自己占着的锁，pid 应当就是自己"
    );

    drop(first);

    // 放掉之后立刻能接 —— 不删文件也应该能接上（文件留着无害，见模块头）。
    assert!(
        std::path::Path::new(&path).exists(),
        "锁文件不该被删（删了会有「A 持锁 → B 试失败 → C 建新文件」的竞态）"
    );
    let third = ExclusiveLock::acquire(&path).expect("前一个放了之后必须能接上");
    drop(third);
}

/// 目录不存在时也要能拿锁（profile 目录可能是新的 / 被用户删过）。
#[test]
fn acquires_even_when_the_parent_directory_is_missing() {
    // 同一个锁原语，同一个闸门 —— 这条没有 drop/acquire 窗口，但它 fork 不了也不该被 fork 打断。
    let _gate = flock_gate();
    // ⚠️ 不能直接拿一个不存在的固定路径 —— `%TEMP%` 里同名的东西可能是上一轮剩下的，
    //    于是 `assert!(!dir.exists())` 会随机红。先用 TempDir 占一个唯一的外层目录，
    //    再在它下面要一个**没建过**的子目录。
    let base = tempfile::Builder::new()
        .prefix("legion-lock-mkdir-")
        .tempdir()
        .expect("建临时外层目录失败 —— 探针坏了");
    let dir = base.path().join("not-yet");
    assert!(!dir.exists(), "这个子目录本该还不存在");
    let path = dir.join("ilink.lock");

    let lock = ExclusiveLock::acquire(&path).expect("父目录不存在时也该能建出来");
    assert!(path.exists(), "锁文件没建出来");
    drop(lock);
}

/// 闸门**自己**的判据：有人持着时，第二个必须进不来。
///
/// 这是本修法唯一一条**不靠时序巧合**的判据。
/// 上面那个 `IN_GATE == 1` 断言要「两条用例恰好同时到达」才触发，
/// 而 0.04s 跑完的三条用例撞上的概率太低 —— 那种断言红了能说明问题，绿了不说明任何事。
///
/// 这条相反：主动造「一持一等」的现场，等够 50ms 再看第二个能不能进。
/// 闸门一旦失效（比如有人把 `flock_gate` 改成直接返回），它**稳定**红。
///
/// ⚠️ 失败路径先 `drop(holder)` 再断言：否则第二个线程永远堵在锁上，
///    `join` 把整个测试挂死 —— 那是比红更难查的现场。
#[test]
fn gate_actually_blocks_the_second_holder() {
    let holder = flock_gate();

    let got_in = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = std::sync::Arc::clone(&got_in);
    let waiter = std::thread::spawn(move || {
        let _g = flock_gate();
        // 能执行到这里 ⇒ 闸门没拦住
        seen.store(1, Ordering::SeqCst);
    });

    std::thread::sleep(Duration::from_millis(50));
    let leaked = got_in.load(Ordering::SeqCst);

    drop(holder);
    waiter.join().expect("等闸门的线程炸了");

    assert_eq!(
        leaked, 0,
        "有人持着闸门，第二个却进了 ⇒ 这个闸门什么也没挡。\
         本文件三条 flock 用例的串行化全靠它，它失效等于 #1322 没修。"
    );
}

/// 等 ready 文件出现并读出它。
///
/// ⚠️ 子进程**早退**要和「等超时」分开报 —— 两者都是「没等到」，
/// 但前者意味着子进程自己炸了（所以要把它的输出贴出来），后者意味着它挂住了。
/// 合成一句话会把真因藏掉。
fn wait_for_ready(ready: &Path, child: &mut std::process::Child, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(s) = std::fs::read_to_string(ready) {
            let s = s.trim().to_string();
            if !s.is_empty() {
                return s;
            }
            // 文件建了但内容还没落 —— 再等一拍（写不是原子的）。
        }
        if let Ok(Some(status)) = child.try_wait() {
            // ⚠️ stderr 也要收：子进程 panic 的正文在那儿，吞掉就等于把真因藏了
            let mut out = String::new();
            if let Some(mut so) = child.stdout.take() {
                let _ = so.read_to_string(&mut out);
            }
            if let Some(mut se) = child.stderr.take() {
                let _ = se.read_to_string(&mut out);
            }
            panic!(
                "子进程没说自己拿到锁就退出了（{status}）—— 探针坏了，这一轮不作数。\n\
                 它的输出：\n{out}"
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("等 30 秒没等到 ready 文件 —— 探针坏了，这一轮不作数");
}
