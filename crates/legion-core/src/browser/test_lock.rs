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
//! ```text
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

/// 锁占用的**候选端口段**（#697 / #1016）。
///
/// ⚠️ 全部选在 `PORT_RANGE_START..PORT_RANGE_END`（`9333..9433`）**之外** ——
/// 否则它会成为产品/测试端口分配的一个「永远被占用」的坑。
///
/// 为什么不写死一个端口（2026-12-23，Windows runner 实测）：
/// Windows 上 WSL / Hyper-V 每次开机都会重抽动态保留区间
/// （`netsh interface ipv4 show excludedportrange protocol=tcp`）。
/// 那次 `9432..9531` 把 9434 划走，`bind` 报 `WSAEACCES (os error 10013)`；
/// 写死别的端口，下次开机也可能再中。⇒ 按**固定顺序**扫这一段，第一个能
/// bind 的当锁；所有进程扫同一个序列，拿到的就是同一把锁
/// （`AddrInUse` 一律停住等，不许跳下一个候选）。
///
/// 应急：`LEGION_BROWSER_TEST_LOCK_PORT` 指定单个端口（优先于这段序列）。
const LOCK_PORT_CANDIDATE_START: u16 = 9434;
const LOCK_PORT_CANDIDATE_END: u16 = 12034;
const LOCK_PORT_ENV: &str = "LEGION_BROWSER_TEST_LOCK_PORT";

/// 默认最多等多久。真机上 `browser_tool` 一个 binary 就要 40~80 秒，
/// 留足余量：等不到说明**有另一个进程真的卡住了**，那时该报错而不是无限等。
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);

/// 持锁期间活着就有效；`Drop` 关掉监听器 ⇒ 端口释放 ⇒ 下一个进程能拿到。
///
/// 不需要 `Drop` 实现：`TcpListener` 自己的 `Drop` 就会关掉它。
#[derive(Debug)]
pub struct BrowserTestLock {
    listener: TcpListener,
}

impl BrowserTestLock {
    /// 这把锁实际占住的端口。
    ///
    /// ⭐ 存在的理由：`acquire_at(0, ..)` 让**系统**挑端口时，调用方只有拿回这个值
    /// 才知道该验哪个端口（负向测试靠它，见 `tests::拿着锁的时候别人拿不到`）。
    #[doc(hidden)]
    pub fn port(&self) -> u16 {
        self.listener
            .local_addr()
            .expect("刚 bind 成功过的监听器拿不到 local_addr")
            .port()
    }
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
    BrowserTestLock { listener }
}

/// 读 `LEGION_BROWSER_TEST_LOCK_PORT` → 候选列表。
///
/// 没设 ⇒ `LOCK_PORT_CANDIDATE_START..=LOCK_PORT_CANDIDATE_END`（按序）；
/// 设了 ⇒ 只有它一个，**坏值直接 panic**（静默忽略会把应急端口变成空话）。
fn lock_port_candidates() -> Vec<u16> {
    match std::env::var(LOCK_PORT_ENV) {
        Ok(raw) => {
            let port = parse_explicit_lock_port(&raw)
                .unwrap_or_else(|msg| panic!("环境变量 {LOCK_PORT_ENV}={raw:?} 不可用：{msg}"));
            vec![port]
        }
        Err(std::env::VarError::NotPresent) => {
            (LOCK_PORT_CANDIDATE_START..=LOCK_PORT_CANDIDATE_END).collect()
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            panic!("环境变量 {LOCK_PORT_ENV} 不是合法的 Unicode 文本")
        }
    }
}

/// 解析显式指定的锁端口（1..=65535）。
fn parse_explicit_lock_port(raw: &str) -> Result<u16, String> {
    let trimmed = raw.trim();
    let port: u16 = trimmed
        .parse()
        .map_err(|_| format!("要 1..=65535 的数字，拿到 {raw:?}"))?;
    if port == 0 {
        return Err("0 不是指定端口（等于让系统挑，锁就不共享了）；要 1..=65535".into());
    }
    Ok(port)
}

/// 这个 bind 错误是不是「端口被别人占着」（= 可能是在等锁）。
///
/// ⚠️ 只有 `AddrInUse` 才该排队等；`PermissionDenied`（Windows 上是
/// `WSAEACCES 10013`，端口落进系统 / WSL 保留区间）等多久都不会好。
fn is_lock_contention(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::AddrInUse
}

/// 同 [`acquire_blocking`]，但可以指定等多久。
///
/// 先按候选顺序找第一个**本机绑得上**的端口（见 [`LOCK_PORT_CANDIDATE_START`]）。
/// 碰到 `AddrInUse` 就**停在这个端口上等**（不许跳下一个：跳了就是两个进程
/// 各占一个端口，互斥静默失效）；只有端口本机不可用（`PermissionDenied` 等）
/// 才试下一个候选。候选全不可用 ⇒ 立刻 panic，不白等满 timeout。
pub fn acquire_with_timeout(timeout: Duration) -> BrowserTestLock {
    let deadline = Instant::now() + timeout;
    let candidates = lock_port_candidates();
    let mut last_unavailable: Option<(u16, std::io::Error)> = None;
    for &port in &candidates {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => return BrowserTestLock { listener },
            Err(e) if is_lock_contention(&e) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                return acquire_at(port, remaining);
            }
            Err(e) => last_unavailable = Some((port, e)),
        }
    }
    let (last_port, last_err) = last_unavailable.expect("候选端口列表不可能为空");
    let span = if candidates.len() == 1 {
        format!("{}", candidates[0])
    } else {
        format!(
            "{}..={}，共 {} 个",
            candidates[0],
            candidates[candidates.len() - 1],
            candidates.len()
        )
    };
    let hint = if std::env::var_os(LOCK_PORT_ENV).is_some() {
        format!("{LOCK_PORT_ENV} 已指定了不可用的端口；换一个本机可用的端口后再跑。")
    } else {
        format!("绕：设环境变量 {LOCK_PORT_ENV}=<一个本机可用的端口> 后再跑。")
    };
    panic!(
        "找不到可用的浏览器测试跨进程锁端口（候选 {span}，全部 bind 失败）。\n\
         这不是「另一个测试进程还占着锁」—— 是这些端口在本机全都不可用\n\
         （被系统保留区间排除 / 权限拒绝）。\n\
         最后一个候选 {last_port} 的 bind 错误：{last_err}\n\
         Windows 查：netsh interface ipv4 show excludedportrange protocol=tcp\n\
         {hint}"
    );
}

/// 同 [`acquire_with_timeout`]，但可以**指定端口**。
///
/// # 为什么要有这个参数（#937 / #866）
///
/// 负向测试（「拿着的时候别人拿不到」）原来硬把锁端口写成常量，于是它
/// 必须去抢**全机器共用**的那个端口。结果是两件事同时会把它弄红：
///
/// | 情况 | 旧结果 | 为什么错 |
/// |---|---|---|
/// | 另一个进程**合法持有**锁端口（浏览器测试要 40~80s） | 红（等 5s 超时） | 锁工作正常却报错（#937）|
/// | 刚 `drop` 后有个等待者每 200ms 重试 | 红（端口被抢走） | 释放正确却报错（#866）|
///
/// ⇒ **两个相反的原因给出同一个信号**。把端口变成参数后，负向测试可以传 `0`
/// 让**系统原子地**挑一个空闲端口：没人会来抢，也没有 TOCTOU 窗口。
///
/// ⚠ `0` = 让系统挑端口，不是“端口 0”。这是 `TcpListener::bind` 自己的语义。
///
/// ⚠️ 只有 `AddrInUse` 才排队等；其它 bind 错误（如 Windows 保留区间的
/// `PermissionDenied` 10013）**立刻 panic** —— 等多久都不会好，也不该把锅
/// 甩给「另一个测试进程」。
pub fn acquire_at(port: u16, timeout: Duration) -> BrowserTestLock {
    let deadline = Instant::now() + timeout;
    let mut announced = false;
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => return BrowserTestLock { listener },
            Err(e) if is_lock_contention(&e) => {
                if Instant::now() >= deadline {
                    panic!(
                        "等不到浏览器测试的跨进程锁（端口 {port}，等了 {timeout:?}）。\n\
                         这说明**另一个测试进程**还占着它 —— 要么它卡住了，\n\
                         要么有个非测试进程碰巧占了 {port}。\n\
                         上一次 bind 的错误：{e}"
                    );
                }
                if !announced {
                    eprintln!(
                        "[browser-test-lock] 另一个进程正在跑浏览器测试，排队等锁（端口 {port}，最多 {timeout:?}）"
                    );
                    announced = true;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => panic!(
                "bind 127.0.0.1:{port} 失败：{e}\n\
                 这不是「另一个测试进程还占着锁」—— 是这个端口在本机不可用\n\
                 （被系统保留区间排除 / 权限拒绝 / 其它）。\n\
                 Windows 查：netsh interface ipv4 show excludedportrange protocol=tcp\n\
                 绕：设环境变量 {LOCK_PORT_ENV} 指定一个本机可用的端口。"
            ),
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
    ///
    /// # ⚠️ 为什么用 `acquire_at(0, ..)` 而不是 `acquire_with_timeout`（#937 / #866）
    ///
    /// 旧版在这条测试里硬邦邦地等着全机器共用的锁端口（当时是 9434）——
    /// 浏览器测试会合法地持有它 **40~80 秒**。于是：
    ///
    /// | 情况 | 旧结果 | 这一版 |
    /// |---|---|---|
    /// | 别人合法持锁中 | ❌ 红（等 5s 超时，#937）| ✅ 不碰固定锁端口，绿 |
    /// | 刚 drop 后等待者抢走端口 | ❌ 红（#866）| ✅ 随机端口没人抢，绿 |
    ///
    /// `0` ⇒ 系统在**同一次 bind 里**原子地挑一个空闲端口：没有 TOCTOU 窗口，
    /// 也不会和任何进程撞。判据一字未改 —— 仍然验「持有期间别人拿不到」。
    ///
    /// # ⚠️ 上面第三行是**假的**（2026-11-25 被 CI 打脸，`#866` 的第三次复发）
    ///
    /// 「随机端口没人抢」这句话只对了一半：`0` 让系统从**临时端口段**
    /// （Linux 32768–60999）里挑一个，而同一套测试里的其它 1044 个测试
    /// 正在并发跑，**任何 outbound 连接都会从这个段里拿端口**。
    ///
    /// 真实事故（run 7825）：
    ///
    /// ```
    /// panicked at test_lock.rs:202: 锁放掉之后端口 34001 应该能被重新绑上
    /// ```
    ///
    /// `34001` 就在临时端口段里。drop 到 rebind 之间被别的测试的 outbound
    /// 连接抢走 ⇒ 这条断言红。**窗口从「TOCTOU bind」变成了「drop 后重绑」**，
    /// 事情的形状没变。
    ///
    /// 修法：不再用裸 `bind` 验「能不能再拿到」，改用 `acquire_at(port, 5s)`
    /// —— 它本来就有重试循环。真正要验的命题是「**能再拿到**」（否则跑完
    /// 一轮就再也跑不了），不是「在微秒内立刻能拿到」。生产用的锁端口来自
    /// 固定候选序列（`9434..=12034`）、不在临时端口段，根本不会被抢。
    #[test]
    fn 拿着锁的时候别人拿不到() {
        // 0 = 让系统挑一个确定空闲的端口（不是“端口 0”）
        let first = acquire_at(0, Duration::from_secs(5));
        let port = first.port();
        assert_ne!(port, 0, "系统挑出来的端口不可能是 0");

        // 第二个也必须用**同一个端口**才叫互斥 —— 直接 bind 一次模拟「另一个进程」
        let second = TcpListener::bind(("127.0.0.1", port));
        assert!(
            second.is_err(),
            "锁被持有时端口 {port} 还能被绑上 ⇒ 这把锁是假的，\
             两个进程会同时跑浏览器测试（#697 原样复发）"
        );

        drop(first);

        // 放掉之后必须能再拿到，否则「跑完一轮就再也跑不了」。
        //
        // ⚠️ 用 acquire_at（带重试）而不是裸 bind：这个端口是从临时端口段挑的，
        //    drop 之后可能被并发测试的 outbound 连接瞬抢（run 7825 实测）。
        let third = acquire_at(port, Duration::from_secs(5));
        assert_eq!(third.port(), port, "重拿到的不是同一个端口 ⇒ 锁没真放掉");
    }

    /// 端口被**短暂占着**时，`acquire_at` 会排队等到它放出来 —— 而不是立刻失败。
    ///
    /// 这是上面那条测试能稳定的**原因**：它重拿端口靠的就是这个重试循环。
    /// 如果哪天有人把 `acquire_at` 改成「bind 一次失败就 panic」，这条立刻红。
    ///
    /// ⚠️ 不拿固定锁端口做实验（那会把 #937 引回来）。这里自己先 bind 一个
    /// 临时端口得到的真实端口号，用 channel 递出来 —— 不靠猜、不靠碰运气。
    #[test]
    fn 端口被短暂占着时会排队等到放出来() {
        use std::sync::mpsc;

        let (tx, rx) = mpsc::channel::<u16>();
        let holder = std::thread::spawn(move || {
            let l = TcpListener::bind(("127.0.0.1", 0)).expect("挑一个空闲端口");
            let p = l.local_addr().expect("读本地地址").port();
            tx.send(p).expect("递出端口号");
            std::thread::sleep(Duration::from_millis(600));
            drop(l);
        });

        let port = rx.recv().expect("拿到被占住的端口");
        let t0 = Instant::now();
        let lock = acquire_at(port, Duration::from_secs(5));
        let waited = t0.elapsed();

        assert_eq!(lock.port(), port, "等到的不是被占住的那个端口");
        assert!(
            waited >= Duration::from_millis(400),
            "只等了 {waited:?} 就拿到 {port} —— 第一次 bind 应该失败（它还被人占着），\
             说明这条实验根本没造成「被别人占着」的状态，测了等于没测"
        );

        drop(lock);
        holder.join().expect("占端口的线程应该正常结束");
    }

    /// `port()` 读的是 `local_addr()`，不是把入参原样返回。
    ///
    /// 如果哪天有人把它改成 `self.requested_port`，传 `0` 进去就会得到 `0`
    /// —— 这条立刻红。
    #[test]
    fn 拿到的锁报的是它真占住的端口() {
        let lock = acquire_at(0, Duration::from_secs(5));
        let port = lock.port();
        assert_ne!(
            port, 0,
            "port() 把入参 0 原样返回了 —— 它该读 listener 的 local_addr"
        );
    }

    /// 锁只占**一个**端口，不是把整段都抓了。
    ///
    /// ⚠️ 这条盖的是「报的端口 = 真占的端口」这一层。上面的
    /// `second.is_err()` 能红得**不够**：它验的是「某个端口绑不上」，
    /// 如果 `port()` 撒谎（报 A 占 B），它也可能因巧合变绿（造红时实测到过：
    /// 相邻测试占住了 A 那个端口，于是“错误地绿”）。这条从两个方向对账。
    #[test]
    fn 锁只占它自己那一个端口() {
        let lock = acquire_at(0, Duration::from_secs(5));
        let held = lock.port();

        // ① 自己那个端口确实绑不上
        assert!(
            TcpListener::bind(("127.0.0.1", held)).is_err(),
            "锁说自己占着 {held}，但那个端口还能被绑上"
        );

        // ② 别的端口必须能绑上（锁没把一整段都抓了）
        let other = TcpListener::bind(("127.0.0.1", 0)).expect("换个端口该能绑上");
        let other_port = other.local_addr().expect("local_addr").port();
        assert_ne!(other_port, held, "系统给了两个一样的端口？");
        drop(other);
    }

    /// 锁端口候选段既不能碰产品端口段，也不能落进系统临时端口段。
    ///
    /// ⚠️ 这个不变量原本**只活在注释里**（「选在 `PORT_RANGE_START..PORT_RANGE_END`
    /// 之外 —— 否则它会成为产品/测试端口分配的一个「永远被占用」的坑」）。
    /// 注释拦不住任何人把起始端口改成 9400；现在它是一条闸门。
    /// 2026-12-23 起候选不是一个常量而是一段（`9434..=12034`，躲 Windows
    /// WSL/Hyper-V 开机重抽的保留区间）—— 闸门断的是整段，不是单个点。
    ///
    /// ⚠️ **纯算术、零 IO**：不 bind 任何端口，所以永远不会因「有人占着」而假红。
    #[test]
    fn 锁端口候选段不在产品端口段也不在临时端口段里() {
        use super::super::launch::{PORT_RANGE_END, PORT_RANGE_START};
        // 这些本来全是编译期常量，clippy 要求放进 const 块。
        // 改错常量时 cargo test / clippy 直接编译不过（比跑出红更早），
        // 负向对照：把 START 改成 9400 ⇒ 这个 const 断言编译失败。
        const {
            assert!(
                LOCK_PORT_CANDIDATE_START <= LOCK_PORT_CANDIDATE_END,
                "锁端口候选段是空的：起始 > 上界"
            );
        }
        const {
            assert!(
                PORT_RANGE_START < PORT_RANGE_END && LOCK_PORT_CANDIDATE_START > PORT_RANGE_END,
                "锁端口候选段压进了产品端口段 PORT_RANGE_START..PORT_RANGE_END —— 锁会永久占住产品要用的端口"
            );
        }
        // 最小的一档系统临时端口段是 Linux 的 32768 起（macOS / Windows 都是 49152 起）。
        // 候选上界必须低于它，否则 #866 的「临时端口被 outbound 连接抢走」会原样复发。
        const {
            assert!(
                LOCK_PORT_CANDIDATE_END < 32768,
                "锁端口候选段上界落进系统临时端口段（最低 32768 起）—— 会被并发测试的 outbound 连接抢走（#866）"
            );
        }
    }

    /// 只有 `AddrInUse` 才算「别人持锁、要排队等」。
    ///
    /// 2026-12-23 Windows runner 实测：9434 落在 WSL/Hyper-V 的动态保留区间里，
    /// bind 报 `WSAEACCES (os error 10013)` → `PermissionDenied`。旧代码对它
    /// 也走 200ms 重试循环，白等满 600s 再把锅甩给「另一个测试进程」。
    #[test]
    fn 只有_addr_in_use_才算别人持锁() {
        use std::io::{Error, ErrorKind};
        assert!(is_lock_contention(&Error::from(ErrorKind::AddrInUse)));
        assert!(
            !is_lock_contention(&Error::from(ErrorKind::PermissionDenied)),
            "PermissionDenied（Windows 10013）是端口被保留区间排除，永远不会等到放出来 —— \
             必须立刻报错，不能排队"
        );
        assert!(!is_lock_contention(&Error::from(
            ErrorKind::AddrNotAvailable
        )));
    }

    /// 显式端口环境变量只认 1..=65535；坏值直接报错，不静默忽略。
    #[test]
    fn 显式端口环境变量只认_1_到_65535() {
        assert_eq!(parse_explicit_lock_port("11000").unwrap(), 11000);
        assert_eq!(parse_explicit_lock_port(" 11000 ").unwrap(), 11000);
        assert!(
            parse_explicit_lock_port("0").is_err(),
            "0 会让系统挑端口，锁就不共享了"
        );
        assert!(parse_explicit_lock_port("65536").is_err());
        assert!(parse_explicit_lock_port("abc").is_err());
    }
}
