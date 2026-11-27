//! **死因可见** —— 子进程死了，报出来的文案要能说清「怎么死的」。
//!
//! # 这一单从哪来
//!
//! 2026-11-26 的 attach 失败证据链（`attach失败_证据链_20261126.md`）实测：
//! 用户侧日志里**没有子进程 stderr 的任何一个字节**，而 legion 报的是一句
//!
//! ```text
//! 握手失败：server 关掉了 stdout（进程退了？）
//! ```
//!
//! 那句问号从来没被回答过 —— 代码既没取退出码，也没读过 stderr。
//! 实测它能盖住**四种完全不同的病**（`uvx` 找不到包 / 下载失败 / 进程自己崩 /
//! 依赖冲突），四种都报同一句，误诊率 100%，每次都得人肉重做对照实验。
//!
//! # 这一组测什么
//!
//! | 用例 | 夹具姿势 | 要看到什么 |
//! |---|---|---|
//! | `起不来_文案里要有退出码和_stderr_原因` | `boot_fail`（exit 3） | 含 `退出码 3` + stderr 那两行 |
//! | `握手后死_文案里要有退出码` | `die_after_handshake`（exit 2） | 含 `退出码 2` |
//! | `活着但关了_stdout_不能说进程退了` | `close_stdout`（不退） | 含「还在」、**不含**退出码 |
//! | `stderr_只留末尾_不无限长` | `die_after_noise`（exit 4，7KB） | 含 `-END`、不含 `-BEGIN` |
//! | `先关_stdout_后打日志_也不能丢` | `close_stdout_then_log`（关 stdout 120ms 后才说原因） | 含那句原因 |
//! | `往_stderr_灌巨量数据不能把握手堵死` | `chatty`（512KB） | 握手照常成功 |
//!
//! ## 最后一条是**护栏**，不是本单的判据
//!
//! `chatty` 在改动前后**都**应该绿。它守的是「把 stderr 从 `inherit` 改成
//! `piped` 时忘了起读线程」这个错法 —— 那样管道写满（64KB）之后子进程阻塞，
//! 一个本来能握手的 server 变成永远握不上手。**改得比原来的 bug 更糟。**
//!
//! 它绿不代表本单修好了；它红说明本单修坏了。
//!
//! ## 为什么需要「先关 stdout 后打日志」这条
//!
//! 第 3 条（活着但关了 stdout）里，夹具是**先**打日志**再**关 stdout，所以
//! 父进程去取尾巴时字节通常已经在管道里 —— 那条测不出「取早了」。
//!
//! 我试过用加压撞这个竞态：32 路忙循环、满载 91% user，**旧实现 20/20 全绿**
//! —— 撞不出来。**撞不出来的东西不能算验过**，所以换成把顺序**摆成确定的**：
//! 关 stdout 那一刻 stderr 里一个字节都没有（事实，不是运气），
//! 于是「拿到一次空尾巴就收工」的实现必然读到空。
//!
//! 它锁的是 `eof_error` 里「等进程被回收、用同一份预算」那一段：
//! 把那段去掉，这条**必红**（满载 20/20 红，空载也红）。
//!
//! ## 为什么第 3 条要用**反向**断言
//!
//! 「进程还在但关了 stdout」和「进程死了」的下一步动作完全不同（查 server 的
//! bug vs 查 argv / 依赖）。只断言前半句（「还在」）不够 —— 一个把两种信息都
//! 印上去的实现也能过。所以要断言它**没有**说退出码。

use legion_core::domain::mcp::McpError;
use legion_core::mcp::transport::StdioTransport;
use legion_core::mcp::Transport;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

fn fixture() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/dying_mcp_server.py")
        .to_string_lossy()
        .to_string()
}

/// 起一个指定死法的 server。
///
/// `mark` 是**本次**的唯一串 —— 断言它出现在文案里，才能确认读到的是这个进程
/// 的 stderr，不是别的测试、别的进程留下的。
fn spawn(mode: &str, mark: &str) -> StdioTransport {
    spawn_with_budget(mode, mark, None)
}

/// 同上，但可以**换掉一次往返的预算**（`None` = 生产值）。
///
/// 只有第 ⑤ 条用得上：它要能区分「读线程把 512KB 读走了」和
/// 「读线程在但没读」—— 后者会让子进程在管道满时阻塞，而那时只有
/// 一个**比生产小得多的预算**才能快速把这个区别逼出来。
fn spawn_with_budget(mode: &str, mark: &str, budget: Option<Duration>) -> StdioTransport {
    let args = [fixture()];
    let env = [
        ("LEGION_FIXTURE_DEATH".to_string(), mode.to_string()),
        ("LEGION_FIXTURE_DEATH_MARK".to_string(), mark.to_string()),
    ];
    let r = match budget {
        None => StdioTransport::spawn("python3", &args, &env),
        Some(d) => StdioTransport::spawn_with_timeout("python3", &args, &env, d),
    };
    r.unwrap_or_else(|e| panic!("夹具本身没起来（{mode}）：{e}"))
}

fn initialize(t: &mut StdioTransport) -> Result<serde_json::Value, McpError> {
    t.request(
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "legion-test", "version": "0"},
        }),
    )
}

// ═══════════════════════════════════════════════════════════
// ① 起不来：原因要跟着退出码一起上来
// ═══════════════════════════════════════════════════════════

#[test]
fn 起不来_文案里要有退出码和_stderr_原因() {
    let mark = "T1-boot-fail-mark";
    let mut t = spawn("boot_fail", mark);

    let err = initialize(&mut t).expect_err("进程 exit(3) 了，initialize 不该成功");
    let s = err.to_string();

    assert!(
        matches!(err, McpError::Handshake(_)),
        "起不来应当落 Handshake（进程没回包就走了），实际：{err:?}"
    );
    assert!(
        s.contains("退出码 3"),
        "文案里没有退出码 —— 等于告诉人「进程退了，退成什么样不知道」。\n实际文案：{s}"
    );
    assert!(
        s.contains(mark),
        "文案里没有这次子进程的 stderr（标记 `{mark}`）—— 死因还是查不到。\n实际文案：{s}"
    );
}

// ═══════════════════════════════════════════════════════════
// ② 握手完就死：下一次调用吃到 EOF，也要带退出码
// ═══════════════════════════════════════════════════════════

#[test]
fn 握手后死_文案里要有退出码() {
    let mark = "T2-die-after-handshake-mark";
    let mut t = spawn("die_after_handshake", mark);

    initialize(&mut t).expect("握手本身应当成功（夹具回完包才退）");

    // 夹具在**收到下一条请求之后**才退 ⇒ 这里「写」一定成功、死在「读」上。
    let err = t
        .request(2, "tools/list", json!({}))
        .expect_err("进程已经 exit(2) 了，这次调用不该成功");
    let s = err.to_string();

    assert!(
        s.contains("退出码 2"),
        "调用中途死掉的文案里没有退出码。\n实际文案：{s}"
    );
    assert!(
        s.contains(mark),
        "调用中途死掉的文案里没有 stderr 尾部（标记 `{mark}`）。\n实际文案：{s}"
    );
}

// ═══════════════════════════════════════════════════════════
// ③ 活着但关了 stdout —— **不是**「进程退了」
// ═══════════════════════════════════════════════════════════

#[test]
fn 活着但关了_stdout_不能说进程退了() {
    let mark = "T3-close-stdout-mark";
    let mut t = spawn("close_stdout", mark);

    let err = initialize(&mut t).expect_err("stdout 关了，读不到回包");
    let s = err.to_string();

    assert!(
        s.contains("还在") || s.contains("没退出"),
        "进程**还活着**（只是关了 stdout），文案必须说清这一点。\n实际文案：{s}"
    );
    assert!(
        !s.contains("退出码"),
        "进程没退出，文案里却出现了退出码 —— 两件事被混成一件了。\n实际文案：{s}"
    );
    assert!(
        s.contains(mark),
        "文案里没有 stderr 尾部（标记 `{mark}`）—— 它关 stdout 前明明打了日志。\n实际文案：{s}"
    );
}

#[test]
fn 先关_stdout_后打日志_也不能丢() {
    let mark = "T3b-late-log-mark";
    let mut t = spawn("close_stdout_then_log", mark);

    let err = initialize(&mut t).expect_err("stdout 关了，读不到回包");
    let s = err.to_string();

    assert!(
        s.contains(mark),
        "进程关了 stdout 之后才说的那句原因丢了 —— 报错说「stderr 没有输出」，\n\
         可它明明说了。父进程不该「拿到一次空尾巴就收工」，要等读到字节这个事件。\n\
         实际文案：{s}"
    );
    assert!(
        s.contains("还在") || s.contains("没退出"),
        "它没退（还在睡），文案别把它说成退了。\n实际文案：{s}"
    );
}

// ═══════════════════════════════════════════════════════════
// ④ stderr 只留末尾，别把整段历史都塞进错误里
// ═══════════════════════════════════════════════════════════

#[test]
fn stderr_只留末尾_不无限长() {
    let mark = "T4-noise-mark";
    let mut t = spawn("die_after_noise", mark);

    let err = initialize(&mut t).expect_err("进程 exit(4) 了");
    let s = err.to_string();

    assert!(s.contains("退出码 4"), "文案里没有退出码。\n实际文案：{s}");
    // ⭐ 两个断言缺一不可：只看「末尾在」分不清「环形缓冲生效」和「全存了」。
    assert!(
        s.contains(&format!("{mark}-END")),
        "stderr 的**最后一行**丢了（标记 `{mark}-END`）—— 那正是最有用的那条。\n实际文案：{s}"
    );
    assert!(
        !s.contains(&format!("{mark}-BEGIN")),
        "stderr 的**第一行**还在 —— 缓冲没有上限，一次失败会往错误/日志里灌进整段历史。\n实际文案：{s}"
    );
    assert!(
        s.len() < 6000,
        "错误文案 {} 字节 —— 尾部预算没有生效（夹具一共吐了 7KB）。",
        s.len()
    );
}

// ═══════════════════════════════════════════════════════════
// ⑤ 护栏（改动前后都该绿）：收 stderr 不能把子进程堵死
// ═══════════════════════════════════════════════════════════

/// 第 ⑤ 条那一次往返的预算。
///
/// ## ⚠️ 这个数**不提供分辨力** —— 它只需要「健康机器上跑得完」
///
/// 这条测试要分的是「drain 线程起了没读 / 根本没起」。那不是「慢」，是「**永远**」：
/// 没有 drain 的实现下，子进程写满 64KB 管道就永久阻塞，`hang` 到天荒地老
/// ⇒ **2s 还是 10s，结案一样**（红）。所以预算是「够长」，不是「够准」，
/// 把它调紧**买不到任何分辨力，只买到 flake**。
///
/// ## 2s 曾经买到的那次红（2026-11-27，windows CI）
///
/// `main` 的 `b1bf683`，run 8878 job 15823：
///
/// ```text
/// thread '往_stderr_灌巨量数据不能把握手堵死' panicked at mcp_death_cause.rs:249:
/// 512KB stderr 之后握手失败了 …: Timeout { detail: "stdio server 在 2s 内没有回应" }
/// test result: FAILED. 5 passed; 1 failed; finished in 2.08s
/// ```
///
/// 同一批代码在 8861 / 8866 / 8870 上这条是绿的；那 3 分钟里 runner 上还压着
/// 另一个 `cargo test`（#1122，重叠 6 分半）。而**同一份日志里
/// `[dying] T5-chatty-mark 灌完了 512KB` 出现了** ⇒ 子进程没被堵住，
/// 是「python 冷启动 + 512KB + import」那一串在满载机器上超过了 2s。
///
/// ⇒ 10s：把「机器忙」这一档整个挪出射程（实测健康时这条 0.2s 量级，
/// 见 `spawn_with_budget` 的注释），同时变异验证最多多等 8 秒 —— 值得。
///
/// ⚠️ 顺带说清它**测不到**什么：10s 内回了包，不等于 drain 线程「读得及时」，
///    只等于「没把它堵死」。要判「有没有人读」，看超时文案里的
///    「stderr 已收 N 字节」（`timeout_scene`）—— **`0` 字节**才是「一个字节都没读走」。
///
///    （第一版写的是「卡在 ≈64KB 才是堵住」，**错的**：那个字段只在 drain 读走之后
///    才涨，drain 不读就恒 `0`；64KB 是管道容量，两回事。变异体实测打印的就是
///    `stderr 已收 0 字节`。）
///
/// ⚠️ 变异体那次跑了 **60.01s**，别据此推「这条测试很慢」（正常 0.07s）：
///    60s = 变异的假 drain 线程里那句 `sleep(60)`，`Drop` 里 `stderr_thread.join()`
///    要等它 —— 10.004s 是超时，剩下 ~50s 是等那句 sleep。真实现下 drain 读到
///    EOF 就退，join 立刻返回。
const 灌水预算: Duration = Duration::from_secs(10);

#[test]
fn 往_stderr_灌巨量数据不能把握手堵死() {
    // 预算为什么是 10s（不是 2s，也不是生产的 120s）：见 [`灌水预算`]。
    let mut t = spawn_with_budget("chatty", "T5-chatty-mark", Some(灌水预算));

    let resp = initialize(&mut t)
        .expect("512KB stderr 之后握手失败了 —— stderr 管道把子进程堵住了（读线程没起？）");

    assert!(
        resp["result"]["protocolVersion"].is_string(),
        "握手回包形状不对：{resp}"
    );
}
