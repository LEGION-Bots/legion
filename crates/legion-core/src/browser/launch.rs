//! 浏览器能力的**实现层**：定位 / 启动 / CDP 探测。
//!
//! 调用方请用 `super::locate()` / `super::open()` —— 这个文件是细节。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use browser_locations_core::{locate_any_stable, Browser};

use super::{BrowserError, BrowserResult, BrowserSpec, CdpTarget, OpenOptions, OpenedBrowser};

/// CDP 就绪的默认超时（秒）。
///
/// 实测参考：冷启动 Edge 约 1~3s；给 15s 是留足余量（用户机器可能很慢）。
const CDP_TIMEOUT_SECS: u64 = 15;

/// 端口扫描范围起点（ides 用的同一个区间，避开常见端口）。
///
/// ⚠️ `pub(super)`：`test_lock` 要用它验「锁端口不在这个段里」——
/// 那个不变量原本只活在 `test_lock` 的注释里，注释拦不住人改常量。
/// 改成从这里引用，才能保证**只有一个来源**（而不是两边各写一份 9333/9433）。
pub(super) const PORT_RANGE_START: u16 = 9333;
pub(super) const PORT_RANGE_END: u16 = 9433;

// ─────────────────────── 定位 ───────────────────────

/// 名字 → `browser_locations_core::Browser`。
///
/// ⚠️ 只列 **Chromium 系**。Firefox / Safari 不支持 CDP，给它们开了也连不上。
fn browser_kind(name: &str) -> Option<Browser> {
    Some(match name {
        "Edge" => Browser::Edge,
        "Chrome" => Browser::Chrome,
        "Chromium" => Browser::Chromium,
        "Brave" => Browser::Brave,
        "Opera" => Browser::Opera,
        "Vivaldi" => Browser::Vivaldi,
        _ => return None,
    })
}

pub(super) fn locate_with(preferences: &[&str]) -> BrowserResult<BrowserSpec> {
    let mut tried: Vec<&str> = Vec::new();
    for name in preferences {
        let Some(kind) = browser_kind(name) else {
            continue; // 不认识的跳过（不报错：可能上层传了个未来的名字）
        };
        tried.push(name);
        if let Ok(loc) = locate_any_stable(kind) {
            return Ok(BrowserSpec {
                name: (*name).to_string(),
                path: loc.path,
            });
        }
    }

    Err(BrowserError::NotFound(format!(
        "系统里没找到可用的 Chromium 系浏览器（已尝试：{}）。\n\
         需要装一个才能开浏览器窗口 —— Edge / Chrome / Chromium 任一即可。\n\
         ⚠️ Firefox 和 Safari 不行（它们不走 CDP）。",
        tried.join(" / ")
    )))
}

// ─────────────────────── 命令行参数（纯函数，可测）───────────────────────

/// 拼出启动浏览器的完整命令行参数（**不含可执行文件路径**）。
///
/// ## ⚠️ 为什么单独抽出来
///
/// 参数拼在 `open()` 里的话，“headless 真的发出去了吗”**测不了** ——
/// 只能真起一个浏览器再 `ps` 看一眼，那是慢通道。抽成纯函数后，
/// 单测能直接断言参数表，而且**变异验证**很容易做。
///
/// ## ⭐⭐ 一行判据：**headless 排斥 `--app=`**
///
/// `--app=` 说的是「开一个无地址栏的**窗口**」—— 它预设了有窗口。
/// headless 下没有窗口，两个一起给没有意义（实测有风险起不来）。
///
/// ⚠️ 所以这里是 `if / else if`，**不是两个独立 `if`** ——
/// 后者会让 `headless + app_mode` 两个参数同时发出去。
pub(super) fn build_args(opts: &OpenOptions, url: &str, port: u16, profile: &Path) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();

    // ── ① 窗口形态：headless > app > 普通──
    if opts.headless {
        args.push("--headless=new".to_string());
        args.push(url.to_string());
    } else if opts.app_mode {
        // --app：无地址栏 / 无标签栏 / 无工具栏的「应用窗口」
        args.push(format!("--app={url}"));
    } else {
        args.push(url.to_string());
    }

    // ── ② 固定参数 ──
    args.push(format!("--remote-debugging-port={port}"));
    args.push(format!("--user-data-dir={}", profile.display()));
    args.push("--no-first-run".to_string());
    args.push("--no-default-browser-check".to_string());
    args.push("--disable-sync".to_string());
    args.push("--disable-features=Translate,msEdgeIdentity,msImplicitSignin".to_string());

    // ── ③ 窗口尺寸（只在有窗口时才有意义）──
    if let Some((w, h)) = opts.window {
        args.push(format!("--window-size={w},{h}"));
    }

    args
}

// ─────────────────────── 子进程 stderr（#385）───────────────────────

/// 我们 spawn 的浏览器进程的 stderr 尾巴 ———— 只留最后 [`STDERR_TAIL_BYTES`] 字节。
///
/// ## 为什么必须有它（2026-11-11，#385）
///
/// 这里原来是 `Stdio::null()`，注释写着「浏览器的输出对我们没用」。
/// 那句话**只在不失败的时候成立**。
///
/// 2026-11-11 上午 t2 的 `open` 连续两次失败、各等满 15 秒，报
/// 「CDP 端口没就绪（浏览器可能没起来）」。拿同一个 profile 手动跑一次，
/// Edge 用两行话把真原因写清楚了：
///
/// ```text
/// Failed to create ~/.legion/browser/t2/SingletonLock: File exists (17)
/// Failed to create a ProcessSingleton for your profile directory.
///   ... Aborting now to avoid profile corruption.
/// ```
///
/// **全部证据就在这里，被我们一个字节不留地扔掉了。**
///
/// ## 为什么必须是后台线程（不能「读完再 spawn」）
///
/// 管道有限（Linux/macOS 上 64 KiB）。浏览器跑起来后 stderr 可能超过它，
/// 没人读就会把子进程**堵死**。所以从 spawn 那一刻就得有人潺潺地抽。
/// 抽的人只留最后几 KB（我们只需要 abort 那两行，不需要一整页 GPU 日志）。
pub(super) struct StderrTail {
    buf: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// 留多少字节。
///
/// 取 4 KiB：Edge 的 abort 原文两行 ≈ 400 字节，留 10 倍余量给
/// 多层错误链（比如先报一次 sandbox 再报锁），又不至于把一页 GPU 日志塞进工具错误。
const STDERR_TAIL_BYTES: usize = 4096;

impl StderrTail {
    /// 接住子进程的 stderr，后台线程开始抽。
    pub(super) fn capture(stderr: Option<std::process::ChildStderr>) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        let buf: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let finished = Arc::new(AtomicBool::new(false));

        // `None` = 子进程没给 stderr（理论上不会，只有我们没设 piped 时）
        let Some(mut pipe) = stderr else {
            finished.store(true, Ordering::SeqCst);
            return Self { buf, finished };
        };

        let (b, f) = (Arc::clone(&buf), Arc::clone(&finished));
        std::thread::spawn(move || {
            use std::io::Read;
            let mut chunk = [0u8; 1024];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break, // EOF = 进程退了（或关了 stderr）
                    Ok(n) => {
                        // 锁中毒 = 别处 panic 了。诊断信息不值得再 panic 一次（
                        // 在 unwind 里二次 panic 会 abort 整个进程），直接放弃。
                        if let Ok(mut g) = b.lock() {
                            g.extend_from_slice(&chunk[..n]);
                            let len = g.len();
                            if len > STDERR_TAIL_BYTES {
                                g.drain(..len - STDERR_TAIL_BYTES);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            f.store(true, Ordering::SeqCst);
        });

        Self { buf, finished }
    }

    /// 等抽线程收尾（最多 `max`）。
    ///
    /// ⚠️ **不是必须的**：等不到也能把当前已有的拿出来。只是进程刚退那一下，
    /// 最后一段可能还在管道里 —— 等几百毫秒能让诊断更完整。
    pub(super) fn finish_within(&self, max: Duration) {
        use std::sync::atomic::Ordering;
        let deadline = Instant::now() + max;
        while !self.finished.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// 现在手上有的内容（去掉首尾空白）。
    pub(super) fn text(&self) -> String {
        let Some(g) = self.buf.lock().ok() else {
            return String::new();
        };
        String::from_utf8_lossy(&g).trim().to_string()
    }
}

// ─────────────────────── 持久 profile 的单例锁（#385）───────────────────────

/// 读 `profile/SingletonLock`，返回**占着它的活进程**的 pid。
///
/// ## 为什么能这么便宜地知道
///
/// Chromium 的单例锁在 POSIX 上是个**符号链接**，链接名直接写着持有者：
///
/// ```text
/// ~/.legion/browser/t2/SingletonLock -> MacBook-Pro.local-95710
///                                       └─ hostname ──┘  └─ pid ─┘
/// ```
///
/// 所以不用猜、不用扫进程表 —— pid 是白送的。
///
/// ## ⚠️ 为什么还要再确认一次「那个进程真的是浏览器」
///
/// 锁文件会**陈旧**：持锁进程崩了、机器重启了，链接还在。而 pid 会被系统复用 ——
/// 一个陈旧锁加上一个恰好拿到同号的新进程，就会变成**假警报**。
/// 所以必须验证那个 pid 的命令行里真有这个 `--user-data-dir`。
#[cfg(unix)]
pub(super) fn profile_lock_holder(profile: &Path) -> Option<u32> {
    let target = std::fs::read_link(profile.join("SingletonLock")).ok()?;
    let name = target.file_name()?.to_string_lossy().into_owned();
    let pid: u32 = name.rsplit('-').next()?.parse().ok()?;
    process_uses_profile(pid, profile).then_some(pid)
}

/// Windows：Chromium 的单例机制是命名 mutex，不是可读的文件锁 —— 这里拿不到。
/// （Windows 上这种情形仍会被 `LaunchDied` 接住，只是少一句「是谁占着」。）
#[cfg(not(unix))]
pub(super) fn profile_lock_holder(_profile: &Path) -> Option<u32> {
    None
}

/// `pid` 还活着、且它的命令行里带着 `--user-data-dir=<profile>`？
#[cfg(unix)]
pub(super) fn process_uses_profile(pid: u32, profile: &Path) -> bool {
    let Some(cmdline) = process_cmdline(pid) else {
        return false;
    };
    cmdline.contains(&format!("--user-data-dir={}", profile.display()))
}

/// `pid` 的命令行（argv 用空格拼起来）。取不到 ⇒ `None`。
///
/// ## 两套实现，不是冗余
///
/// | 平台 | 怎么取 | 为什么 |
/// |---|---|---|
/// | Linux | 直接读 `/proc/{pid}/cmdline` | 内核给的就是**原始 argv**（NUL 分隔），不经任何格式化，也不依赖 procps 的旗标解析 |
/// | macOS / BSD | `ps -o command= -ww` | 没有 `/proc`，只能问 `ps` |
///
/// ⚠️ 先试 `/proc` 再退 `ps`，而不是用 `#[cfg]` 二选一：
/// `/proc` 存在与否是**运行时**事实（某些 Linux 容器、某些 BSD 有 procfs 挂载），
/// 用 cfg 只会在「不该配的地方」白掉。多一行 `if` 换掉一类环境差异，值。
///
/// ⚠️ Linux 上 `/proc/{pid}/cmdline` **读得到但内容为空** = 僵尸进程（argv 已被清）。
/// 不能把它当「命令行是空的、所以不匹配」—— 那就是「僵尸也算活着」，语义上反了。
#[cfg(unix)]
fn process_cmdline(pid: u32) -> Option<String> {
    if let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) {
        if raw.is_empty() {
            return None; // 僵尸 / 已退出
        }
        let joined = String::from_utf8_lossy(&raw).replace('\0', " ");
        return Some(joined.trim_end().to_string());
    }

    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command=", "-ww"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None; // 进程不存在
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

// ─────────────────────── 启动 ───────────────────────

pub(super) fn open(browser: &BrowserSpec, opts: OpenOptions) -> BrowserResult<OpenedBrowser> {
    let url = to_file_url(&opts.target, opts.base_dir.as_deref());

    // ⚠️ 本地路径要先确认存在 —— 否则浏览器会开一个「文件不存在」的空白页，
    //    看起来像「打开了但没内容」，比直接报错难查得多。
    //
    // ⚠️ 必须走 `file_url_to_path` 而不是自己剥前缀：`file:///C:/x` 的第三根斜杠
    //    属于 path 的根位置，只剥 `file://` 会留下 `/C:/x`，Windows 上恒判不存在（#273）。
    if let Some(p) = file_url_to_path(&url) {
        if !Path::new(p).exists() {
            return Err(BrowserError::BadTarget(format!("要打开的文件不存在：{p}")));
        }
    }

    // ⭐ 租约必须**活到函数结束**，所以先在外层声明、在 `None` 分支里初始化。
    //
    // ⚠️ 不能写成 `None => find_free_port()?.port()` —— 那样租约在这条语句结束
    //    就 drop 了，端口提前放回去，TOCTOU 的窗口又回来了（等于没修）。
    //
    // `opts.cdp_port` 是调用方**显式指定**的 ⇒ 不走分配、不占租约（那是它的责任）。
    let _port_lease: Option<PortLease>;
    let port = match opts.cdp_port {
        Some(p) => {
            _port_lease = None;
            p
        }
        None => {
            _port_lease = Some(find_free_port()?);
            _port_lease.as_ref().expect("刚赋的值").port()
        }
    };

    // ⚠️ 独立 profile 是**必需的**（不是洁癖）：
    //    用户默认 profile 已被占用时，Chrome/Edge 会忽略 --remote-debugging-port，
    //    新进程直接并入已有实例 ⇒ 端口永远不通。
    let (profile, temp_profile) = match &opts.profile {
        Some(p) => {
            std::fs::create_dir_all(p)
                .map_err(|e| BrowserError::Launch(format!("建 profile 目录失败：{e}")))?;
            (p.clone(), false)
        }
        None => {
            let dir = tempfile::Builder::new()
                .prefix("legion-browser-")
                .tempdir()
                .map_err(|e| BrowserError::Launch(format!("创建临时 profile 失败：{e}")))?
                .keep();
            (dir, true)
        }
    };

    let mut cmd = Command::new(&browser.path);
    for a in build_args(&opts, &url, port, &profile) {
        cmd.arg(a);
    }

    let mut reclaimed: Option<u32> = None;

    // ⭐⭐ **开之前先看门锁着没有**（2026-11-11，#385）
    //
    // 不查的话：spawn → 撞锁 → Edge 毫秒级 abort → 我们不知情 → 轮询一个
    // 没人监听的端口 → **傻等满 15 秒** → 报一个「CDP 端口未就绪」的**假原因**。
    //
    // 而这个事实**白写在文件系统上**：`profile/SingletonLock` 是个符号链接，
    // 链接名里直接就是 `{hostname}-{pid}`。读一下就能从「15 秒后猜错」
    // 变成「立刻说清是谁占着、怎么解」。
    //
    // ⚠️ 只对**持久 profile** 有意义 —— 临时目录每次都是新的，不可能被占。
    if !temp_profile {
        if let Some(pid) = profile_lock_holder(&profile) {
            // ⭐⭐ **是孤儿就自己收拾，不把球踢回给 agent**（2026-11-12 煊拍板）
            //
            // > 「总不能每次都要撞南墙、agent 自己 kill。」
            //
            // 判据在 [`super::reclaim::is_orphan`]（PPID==1 + 命令行里真有这个 profile，
            // 三条都成立）。**不是孤儿的一律不碰** —— 那可能正是用户 / 另一个 legion
            // 实例正在用的浏览器。
            if super::reclaim::is_orphan(pid, &profile) {
                let target = [super::reclaim::Orphan {
                    pid,
                    profile: profile.clone(),
                }];
                let killed = super::reclaim::reclaim(&target);
                if killed.is_empty() {
                    // 回收失败（杀不掉）⇒ 跟以前一样报锁，但说清楚已经试过了
                    return Err(BrowserError::ProfileLocked {
                        profile: profile.display().to_string(),
                        pid,
                    });
                }
                eprintln!(
                    "[browser] 回收了孤儿浏览器 pid {pid}（PPID=1，{}），profile 现在是干净的",
                    profile.display()
                );
                reclaimed = Some(pid);
            } else {
                // 不是孤儿 ⇒ 别人（或当前的自己）正在用，绝不碰
                return Err(BrowserError::ProfileLocked {
                    profile: profile.display().to_string(),
                    pid,
                });
            }
        }
    }

    // stdin/stdout 不要。
    //
    // ⭐ **stderr 必须留着**（#385）—— 这里原来是 `Stdio::null()`，注释写
    //    「浏览器的输出对我们没用」。那句话**只在不失败的时候成立**：
    //    Edge 把自己 abort 的原因（profile 锁、缺库、沙箱拒绝…）**就写在 stderr 上**。
    //    2026-11-11 那次，那两行是唯一的证据，被我们一个字节不留地扔了。
    //
    //    ⚠️ 必须有人**持续**读（见 [`StderrTail`] 的注释）：管道只有 64 KiB，
    //    没人抽就会把子进程堵死。
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    // ⭐⭐ **整树回收的前提**（2026-11-08，#70）。
    //
    // unix：`process_group(0)` 让浏览器成为**新进程组**的组长。
    //   ⚠️ **这一行是 `ProcessGroup::from_child_id` 的安全前提**：
    //   不设的话 pgid 会等于 legion 自己的组 ⇒ 回收时 `kill(-pgid)`
    //   会把 legion 一起杀掉。**别删**。
    crate::spawn::configure_process_group(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| BrowserError::Launch(format!("{}: {e}", browser.path.display())))?;

    // ⭐ 紧贴 spawn 接住 stderr —— 从这一刻起它就在被抽，不会把子进程堵死
    let stderr_tail = StderrTail::capture(child.stderr.take());

    // ⭐ 紧贴 spawn 建护栏（Windows 上这是唯一能建出 Job 的位置）
    let group = crate::spawn::ProcessGroup::attach(&child);
    let pid = child.id();

    // ⭐ 立刻登记（所有权移进 registry —— 只有那里能 wait，避免 double-wait / 僵尸）。
    //    stderr 尾巴也一并交进去：后面查「它为什么死了」要读。
    super::registry::register(
        child,
        group,
        port,
        profile.clone(),
        temp_profile,
        stderr_tail,
    );

    // ⭐⭐ 等 CDP，**但绝不忽略子进程的生死**（#385）
    match wait_cdp_ready(port, CDP_TIMEOUT_SECS) {
        CdpWait::Ready => {}
        CdpWait::Died { status, stderr } => {
            // 进程已经退了。**这才是真原因**，而且我们现在有它自己的话。
            return Err(BrowserError::LaunchDied {
                pid,
                status,
                stderr,
            });
        }
        CdpWait::Timeout => {
            return Err(BrowserError::CdpTimeout {
                port,
                seconds: CDP_TIMEOUT_SECS,
            });
        }
    }

    // CDP 端口通了 ≠ 页面加载完了 —— 再等真正的 page 出现（最多 8s，超时不算失败）
    let _ = wait_page_ready(port, 8);

    /*
     * ⭐ **取实例指纹 + 落盘**（issue #420）
     *
     * 指纸来自 `/json/version` 的 `webSocketDebuggerUrl` 尾段 ——
     * 一个每个浏览器实例唯一的 UUID。取不到就是 `None`（**不编一个**）。
     *
     * ⚠️ 这两步都不算失败：浏览器已经好了，拿不到指纹只是少一道校验，
     *    不能把一个成功的 `open` 变成失败。
     */
    let browser_id = get_json(port, "/json/version", 3)
        .ok()
        .and_then(|body| super::portfile::browser_id_from_version_json(&body));
    if let Some(id) = &browser_id {
        super::portfile::write_port_file(&profile, port, id, temp_profile);
    } else {
        eprintln!(
            "[browser] ⚠️ 拿不到 CDP 实例指纹（端口 {port}）—— 端口文件不写，\
             脚本只能自己从 status 拿端口并自行确认对面是谁"
        );
    }

    Ok(OpenedBrowser {
        browser: browser.clone(),
        cdp_port: port,
        profile,
        temp_profile,
        pid,
        url,
        reclaimed_orphan: reclaimed,
        browser_id,
    })
}

// ─────────────────────── CDP（HTTP 部分）───────────────────────

fn agent(secs: u64) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .build();
    config.into()
}

fn get_json(port: u16, path: &str, secs: u64) -> BrowserResult<String> {
    let url = format!("http://127.0.0.1:{port}{path}");
    agent(secs)
        .get(&url)
        .call()
        .map_err(|e| BrowserError::Cdp(format!("{url}：{e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| BrowserError::Cdp(format!("{url} 读响应：{e}")))
}

/// 等 CDP 的 HTTP 端点就绪（轮询 `/json/version`）。
///
/// ## ⭐ 为什么不返回 `bool`（#385）
///
/// 原来返回 `false` 就是「没等到」。但那把**两件完全不同的事**揉成了一个信号：
///
/// | 真实情况 | 该怎么办 |
/// |---|---|
/// | 浏览器还在跑，就是慢 / CDP 卡了 | 可以再等会儿，或提超时 |
/// | 浏览器**早就退出了** | 再等一刻都是浪费，而且等来的错误消息是假的 |
///
/// 2026-11-11 t2 撞的是后者：Edge 毫秒级 abort，我们傻等了 **15 秒**，
/// 报了一句「CDP 端口没就绪」—— 把人送上去查端口。
///
/// ⇒ 每轮「端口还不通」之后，**先问一句子进程还活着吗**。
#[derive(Debug)]
pub(super) enum CdpWait {
    /// 端口通了
    Ready,
    /// 子进程已经退出（带退出状态 + 它自己的 stderr）
    Died { status: String, stderr: String },
    /// 进程一直活着，但端口到超时都没通
    Timeout,
}

pub(super) fn wait_cdp_ready(port: u16, timeout_secs: u64) -> CdpWait {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if get_json(port, "/json/version", 2).is_ok() {
            // ⭐⭐ **端口通了 ≠ 那是我起的浏览器**（#697）
            //
            // 端口分配是「bind 试一下 → 立刻释放 → 返回端口号」，探测和真正占用之间
            // 有一个**几秒**的空档；而 `PORT_RESERVED` 只在**本进程**内有效
            // ⇒ 跨进程并发时多个进程会拿到同一个端口（实测 4 进程并发 4/4 撞）。
            //
            // 抢输的那个：浏览器进程因端口被占**立刻退出**，但端口上
            // **别人的浏览器**照样响应 `/json/version` ⇒ 这里会一路 `Ready`。
            // 结果是 `open()` 返回一个「成功」的句柄，而它描述的是别人的浏览器：
            // 之后 `close()` 按端口关，关掉的是**别人的**窗口，而调用方以为关的是自己的。
            //
            // ⇒ 报 Ready 之前先问一句「我自己那个子进程还活着吗」。
            //    正常路径 `try_wait()` 返回 `None`，零误伤；抢输时立刻暴露成 `Died`。
            if let Some((status, stderr)) = super::registry::take_exited(port) {
                return CdpWait::Died { status, stderr };
            }
            return CdpWait::Ready;
        }
        // ⭐ 端口不通 ⇒ **先看进程是否已经死了**。
        //
        // 顺序很重要：先试 CDP（正常启动时一次命中），
        // 不通才问进程（失败路径上 ≈ 300ms 就能确认，而不是 15 秒）。
        if let Some((status, stderr)) = super::registry::take_exited(port) {
            return CdpWait::Died { status, stderr };
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    CdpWait::Timeout
}

/// 等**真正的页面**出现（刚 launch 时 `/json/list` 里只有扩展的 background_page）。
///
/// 实测（2026-10-17）：拉起来立刻查 `/json/list`，page target 的 `title` 是**空的**
/// —— 页面还在加载。所以要等一下，否则调用方拿到的是"有个页面但没标题"。
pub(super) fn wait_page_ready(port: u16, timeout_secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if let Ok(ts) = list_targets(port) {
            // 优先等「有 url **且**有 title」的 page —— title 是页面**真的解析完**的信号。
            //
            // ⚠️ 实测：url 先出现，title 晚几十~几百毫秒才有。
            //    只等 url 会拿到"页面在但没标题"的状态，调用方会以为页面是空的。
            //    但要有个兜底：有些页面（比如纯 canvas）title 可能一直空 ⇒ 超时不算失败。
            if ts
                .iter()
                .any(|t| t.kind == "page" && !t.url.is_empty() && !t.title.is_empty())
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// 列出这个浏览器里的页面（`/json/list`）。
pub fn list_targets(port: u16) -> BrowserResult<Vec<CdpTarget>> {
    let body = get_json(port, "/json/list", 3)?;
    let raw: Vec<serde_json::Value> = serde_json::from_str(&body)
        .map_err(|e| BrowserError::Cdp(format!("/json/list 不是合法 JSON：{e}")))?;

    Ok(raw
        .into_iter()
        .map(|v| CdpTarget {
            id: s(&v, "id"),
            kind: s(&v, "type"),
            title: s(&v, "title"),
            url: s(&v, "url"),
            web_socket_debugger_url: s(&v, "webSocketDebuggerUrl"),
        })
        .collect())
}

fn s(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

/// 关掉所有页面（`/json/close/{id}`，HTTP 版，不需要 WebSocket）。
///
/// ⚠️ **只关 `page` 类型的** —— 关 `service_worker` 之类会把浏览器的内部状态搞乱。
/// 返回 `true` = 至少关掉了一个。
pub(super) fn close_all_targets(port: u16) -> bool {
    let Ok(targets) = list_targets(port) else {
        return false;
    };
    let mut closed = false;
    for t in targets.iter().filter(|t| t.kind == "page") {
        let url = format!("http://127.0.0.1:{port}/json/close/{}", t.id);
        if agent(3).get(&url).call().is_ok() {
            closed = true;
        }
    }
    closed
}

// ─────────────────────── 工具 ───────────────────────

/// 进程内「已经分配出去、但真实子进程还没占住」的端口。
///
/// ⭐ **它防的是一个 TOCTOU**（#460）：
///
/// ```text
/// T1: bind(9333) 成功 → 释放监听器 → 返回 9333
///                                    ↑ 这里开始建 profile / spawn / 等浏览器启动
/// T2:                          bind(9333) 成功（因为 T1 已经释放了）→ 也返回 9333
/// ```
///
/// 两条测试拿到同一个 port ⇒ `registry::take_exited(port)` 按 port 查会拿到
/// **别人的**子进程 ⇒ `try_wait` 返回 `None` ⇒ 继续傻等 ⇒ 偶发变慢（5.7s 而不是 0.3s）。
///
/// ⚠️ 只在本进程内有效：`legion-core` 的 lib 测试和 `tests/cdp.rs` 是**不同进程**，
/// 各自一份表。跨进程的端口复用是另一个问题（`portfile.rs` / #420 用指纹解决）。
static PORT_RESERVED: std::sync::Mutex<Option<std::collections::HashSet<u16>>> =
    std::sync::Mutex::new(None);

/// ⭐ **一个端口租约** —— 拿到它期间，本进程不会把同一个端口再发出去。
///
/// ## 为什么是租约（RAII）而不是「用完记得释放」
///
/// `open()` 有**多条提前返回路径**（坏目标 / 建 profile 失败 / spawn 失败 /
/// 等 CDP 超时 / 各种 `?`）。任何一条漏掉释放，那个端口就被永久占掉 ⇒
/// 跑几十次之后「端口全被占用」。这是纪律挡不住的，只有 `Drop` 挡得住。
///
/// ## 什么时候释放才对
///
/// `Drop` 时把自己从 [`PORT_RESERVED`] 摘掉。此时真实状态已经确定：
///
/// | `open` 结果 | 端口实况 | 摘掉之后 |
/// |---|---|---|
/// | 成功 | 浏览器正占着 | 下次 `bind` 会失败 ⇒ 不会重复分配 ✅ |
/// | 失败 | 空着 | 下次可以复用 ✅ |
///
/// ⇒ 两种情况都对，所以「作用域结束就释放」是安全且充分的。
pub(crate) struct PortLease(u16);

impl PortLease {
    /// 端口号。
    pub(crate) fn port(&self) -> u16 {
        self.0
    }
}

impl Drop for PortLease {
    fn drop(&mut self) {
        // ⚠️ **锁中毒也要清** —— 原来这里写的是 `if let Ok(mut g) = ...lock()`。
        //
        // 后果是：只要有一次「持着锁的时候 panic」，锁就中毒，之后**所有**
        // `PortLease` 的 Drop 都静默不清理 ⇒ 端口一个个泄漏到满。
        //
        // 而同一个文件的 `reserved()` / `find_free_port()` 都用的是
        // `unwrap_or_else(PoisonError::into_inner)` —— 照常读写。
        // ⇒ 读写能走、**只有清理走不了**，这是最坏的一种不对称：
        //    泄漏无声，而且越漏越多。
        //
        // 判据：`PortLease` 存在的理由就是「纪律挡不住，只有 Drop 挡得住」
        //      —— 那 Drop 自己不能留一个静默旁路。
        let mut g = PORT_RESERVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(set) = g.as_mut() {
            set.remove(&self.0);
        }
    }
}

/// 找空闲端口（从 9333 起扫），**并在返回前把它标记为已分配**。
///
/// ⚠️ 返回的是 [`PortLease`] 不是 `u16` —— 租约活着期间这个端口不会被发第二次。
/// 调用方**必须让它活到子进程真正占住端口**（`open()` 里就是整个函数体）。
fn find_free_port() -> BrowserResult<PortLease> {
    // 整个「找 + 标记」在同一把锁里完成，否则两个线程还是可能都看到「没被标记」。
    let mut guard = PORT_RESERVED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let set = guard.get_or_insert_with(std::collections::HashSet::new);

    for port in PORT_RANGE_START..PORT_RANGE_END {
        if set.contains(&port) {
            // 已发出去、子进程还没起来 ⇒ 跳过。**这就是 TOCTOU 的那一刀。**
            continue;
        }
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            set.insert(port);
            return Ok(PortLease(port));
        }
    }
    Err(BrowserError::Launch(format!(
        "{PORT_RANGE_START}~{PORT_RANGE_END} 端口全被占用"
    )))
}

/// 目标 → `file://` URL。
///
/// | 输入 | 结果 |
/// |---|---|
/// | 带 scheme（`https://` / `about:blank` / `data:...`）| **原样返回**，不当路径 |
/// | 本地**绝对**路径 | 转 `file://`（Windows 反斜杠转正斜杠）|
/// | 本地**相对**路径 | `base` 下拼成绝对路径，再转 `file://` |
///
/// # `base` 是谁（#846）
///
/// 以前这里硬用 `std::env::current_dir()` —— **进程 cwd**，对 `legion.exe`
/// 来说就是它被启动的那个目录（实测：打包产物目录，不是 exe 所在目录）。
/// 于是同一个相对路径在两个入口指向不同地方：
///
/// | 入口 | 基准 |
/// |---|---|
/// | `read` / `write` / `bash` | **agent 的家**（`workspace/<id>`）|
/// | `browser` 打开本地文件 | 进程 cwd ← 旧行为 |
///
/// agent 写 `scratch/a.html`（相对自己的家），再用 browser 打开 `scratch/a.html`，
/// 会去 exe 所在的地方找 ⇒ 找不到，或（更糟）打开一个同名的别的东西。
///
/// ⇒ `base` 由调用方给（`OpenOptions::base_dir`），`None` 保持旧行为（cwd）。
/// **不用全局状态、不用线程局部** —— 纯参数，可单测。
pub(super) fn to_file_url(target: &str, base: Option<&Path>) -> String {
    if has_url_scheme(target) {
        return target.to_string();
    }
    let p = Path::new(target);
    let abs: PathBuf = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("/"))
            .join(p)
    };
    let s = abs.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// `target` 自带 scheme 吗？自带 ⇒ 它是 URL，不该被当本地路径拼。
///
/// # 为什么不能只列三个前缀（#846 实测发现的那条）
///
/// 旧代码只认 `http://` / `https://` / `file://`。于是：
///
/// ```text
/// legion_browser open about:blank
/// → 要打开的文件不存在：G:/rust-target/legion/release/bundle/msi/about:blank
/// ```
///
/// `about:blank` 被当成相对路径拼到了 cwd 上。报错信息看起来像「文件没找到」，
/// 实际是「它根本不是一个文件」—— 这正是最容易把人带偏的那种错。
///
/// # 判据
///
/// RFC 3986 的 scheme 形态：`ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )` 后跟 `:`。
/// 这里**不要求** `//`（authority 是可选的）—— `about:` / `data:` / `mailto:`
/// 都没有 `//` 却都是真 scheme。
///
/// # ⚠️ 一个刻意保留的边界：Windows 盘符不是 scheme
///
/// `C:\Users\me` 的 "scheme" 长得像单字母 scheme。所以 **单字母 + `:` 一律当盘符**，
/// 不当作 scheme —— 与 Windows 自己的语义一致（`C:` 前缀就是盘符）。
///
/// ⇒ 代价：真有一个「单字母 scheme」的浏览器目标时，它会被当路径。
/// 现实里不存在这种 scheme（`a:` / `x:` 都不在浏览器认识的那几十个里），
/// 而 `C:foo` 这种驱动器相对路径反而是真实存在的形态。取舍站得住。
fn has_url_scheme(target: &str) -> bool {
    let bytes = target.as_bytes();
    let Some(colon) = target.find(':') else {
        return false;
    };
    // 单字母 + `:` ⇒ 盘符（`C:\x` / `C:/x` / `C:` / `C:foo`）
    if colon == 1 && bytes[0].is_ascii_alphabetic() {
        return false;
    }
    let scheme = &target[..colon];
    !scheme.is_empty()
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'-' || c == b'.')
}

/// `file://` URL → 本地路径（`to_file_url` 的逆运算，纯函数，可单测）。
///
/// 非 `file://` 开头 ⇒ 返回 `None`（调用方据此跳过「文件存在吗」这道检查）。
///
/// # 那第三根斜杠属于谁（#273）
///
/// `file:///C:/Users/x` 的三根斜杠是两回事：
///
/// | 部分 | 属于谁 |
/// |---|---|
/// | 前两根 `//` | **scheme 分隔符**（`scheme://authority`）|
/// | 第三根 `/` | **path 的根位置**（authority 为空 ⇒ path 以 `/` 开头）|
///
/// ⇒ `trim_start_matches("file://")` 只吃前两根，第三根就落到盘符前面变成 `/C:/x`。
/// 而 `Path::new("/C:/x").exists()` 在 Windows 上**恒为 false** ⇒ 恒报「文件不存在」。
///
/// ⚠️ 用 `strip_prefix` 而不是 `trim_start_matches`：后者**会重复剥**，
/// `file://file://x` 会被剥两次变成 `x`。URL 里 `file://` 只该出现一次。
///
/// ⚠️ 已知未覆盖：`file://server/share`（带 authority 的 UNC 形态）。
/// 这里会把 `server/share` 当相对路径返回 —— 与本次修复前的行为一致，未扩大范围。
pub(super) fn file_url_to_path(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("file://")?;

    // Windows 盘符形态：`/C:/x` ⇒ `C:/x`
    // 判据：前导 `/` + 单字母 + `:`。macOS/Linux 的 `/Users/x` 不满足 ⇒ 原样保留前导斜杠。
    if let Some(tail) = rest.strip_prefix('/') {
        let b = tail.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return Some(tail);
        }
    }

    Some(rest)
}

#[cfg(test)]
mod tests {
    use super::build_args;
    // ⚠️ 这两个只有 **unix-only 测试**用（那些测试都用 `#!/bin/sh` 假脚本）。
    //    门控跟着调用点走 —— 否则 Windows 上 `cargo clippy -D warnings` 报
    //    `unused imports`，而 CI 只跑 Linux 永远看不见（issue #282 记的第 N 个实例）。
    //
    // ⚠️ **`OpenOptions` 不在里面**：它有跨平台的使用点（`build_args` 那组测试），
    //    一起门控会 `cannot find type OpenOptions` —— 实测踩过（2026-11-14）。
    use crate::browser::OpenOptions;
    #[cfg(unix)]
    use crate::browser::{BrowserError, BrowserSpec};
    use std::path::Path;
    // `Duration` 是**跨平台**的（#460 的并发端口测试要用它 sleep）。
    use std::time::Duration;
    #[cfg(unix)]
    use std::time::Instant;

    fn profile() -> &'static Path {
        Path::new("/tmp/legion-test-profile")
    }

    // ═══════════════════════════════════════════════════════════════
    // #385：启动失败必须说真原因（2026-11-11）
    // ═══════════════════════════════════════════════════════════════

    /// 测试用临时目录。⚠️ **只在 unix 上编** —— 见下面 `fake_browser` 的说明。
    #[cfg(unix)]
    fn tempdir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("legion-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("建临时目录");
        d
    }

    // ═══════════════════════════════════════════════════════════════
    // #460：端口分配的 TOCTOU（2026-11-14）
    // ═══════════════════════════════════════════════════════════════

    /// 🔴 **并发要端口会拿到同一个** ⇒ 这是 #460 那个 flaky 的根因。
    ///
    /// ## 机理（比 issue 里写的「抢 9333」更具体）
    ///
    /// `find_free_port` 原来是：
    ///
    /// ```rust,ignore
    /// if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
    ///     return Ok(port);        // ← 临时值在这里 drop，监听器立刻没了
    /// }
    /// ```
    ///
    /// ⇒ 从「bind 成功」到「子进程真的 bind 上」之间有**几十毫秒空窗**
    /// （要建 profile 目录、拼 args、spawn、浏览器启动）。
    /// 另一个线程在这段时间里 bind 同一个端口，**照样成功**。
    ///
    /// ## 为什么用 `Barrier` 而不是直接起 8 个线程
    ///
    /// 这是**竞态**，不是确定性 bug：线程起得有先后，窗口就错开了。
    /// `Barrier` 把它们卡在同一条起跑线上，窗口重合度最大。
    ///
    /// ## 为什么要 `sleep(30ms)` 再还端口
    ///
    /// 真实场景里，「拿到端口」到「浏览器真的 bind 上」之间要建 profile、拼 args、
    /// spawn、等启动 —— **几十毫秒**。这段窗口正是 TOCTOU 的发生地。
    /// 不在这里 sleep，测试就只测了「连续两次调用」而不是「并发持有期间」，
    /// 修没修都是绿的（假绿）。
    ///
    /// ⚠️ 租约在**线程结束**时 drop（`lease` 是局部变量），所以它在 sleep 期间
    /// 一直有效 —— 这正是要验的行为。
    #[test]
    fn find_free_port_并发调用会拿到同一个端口() {
        use std::sync::{Arc, Barrier};

        const N: usize = 8;
        // 多来几轮：单轮的窗口重合是概率事件
        const ROUNDS: usize = 5;

        for round in 0..ROUNDS {
            let barrier = Arc::new(Barrier::new(N));
            let handles: Vec<_> = (0..N)
                .map(|_| {
                    let b = Arc::clone(&barrier);
                    std::thread::spawn(move || {
                        b.wait(); // 同时起跑，把空窗撑到最大重合
                        let lease = super::find_free_port().expect("要一个端口");
                        let port = lease.port();
                        // 模拟「拿到端口 → 浏览器真正 bind」的窗口
                        std::thread::sleep(Duration::from_millis(30));
                        // lease 在这里 drop（真实场景里是 open() 结束）
                        port
                    })
                })
                .collect();

            let mut ports: Vec<u16> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            let total = ports.len();
            ports.sort_unstable();
            ports.dedup();

            assert_eq!(
                ports.len(),
                total,
                "第 {round} 轮：**拿到重复端口** {ports:?} ⇒ `find_free_port` 有 TOCTOU \
                 （bind 成功后立刻 drop，「返回」到「真正 bind」之间别的线程能抢到同一个）。\n\
                 这正是 #460 里 `启动即退出_立刻报错` 偶发变慢的根因：\
                 两条测试拿到同一个 port ⇒ `take_exited(port)` 按 port 查会拿到**别人的**子进程。"
            );
        }
    }

    /// `PORT_RESERVED` 里有没有这个端口（锁中毒也读得出来）。
    fn reserved(port: u16) -> bool {
        let g = super::PORT_RESERVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.as_ref().is_some_and(|s| s.contains(&port))
    }

    /// ⭐ 租约 drop ⇒ 端口**从池里摘掉**（否则跑几十次就「端口全被占用」）。
    ///
    /// ## ⚠️ 为什么用「池外的探针端口」，而不是 `find_free_port()` 拿一个
    ///
    /// 前两版都是拿**真实**端口再检查，**两版都 flaky**，机理不同：
    ///
    /// | 版本 | 写法 | 为何红 |
    /// |---|---|---|
    /// | v1 | `assert_eq!(find_free_port()?.port(), p1)` | 并发时别人先一步拿走 ⇒ 在测「别人别抢先」 |
    /// | v2 | `assert!(!reserved(p1))` | 同样会被抢 —— **「状态断言」不等于「不受并发影响」** |
    ///
    /// v2 的注释当时写的是「状态不受并发时序影响，行为会」—— **这句是错的**。
    /// `PORT_RESERVED` 是**进程级共享**的：同一进程里
    /// [`find_free_port_并发调用会拿到同一个端口`] 还开着 8 个线程在抢，
    /// 它们每轮拿→sleep 30ms→还，恰好落在本测试的窗口里。
    ///
    /// 实测（临时探针，2026-11-14，观察 500 次）：
    ///
    /// | 「drop 之后仍在池里」 | 占比 |
    /// |---|---|
    /// | **118 次** | **23.6%** |
    ///
    /// 而**代码是对的** —— 那 118 次全是别的线程在我 drop 之后又把它租走了。
    /// 这就是 `cargo test --workspace` 上 `租约_drop_之后端口从池里摘掉`
    /// 反复红的原因。
    ///
    /// ⇒ 判据：**要验的是「Drop 会不会摘掉自己那一个」，不是「这个端口此刻
    ///    有没有被别人租走」。** 后者是共享状态的瞬时快照，本来就不该拿来做
    ///    确定性断言。
    ///
    /// 所以这里用一个 **range 外**的端口：`find_free_port` 只扫
    /// `PORT_RANGE_START..PORT_RANGE_END`，**永远不会发出它** ⇒ 全程没并发者。
    ///
    /// ⚠️ 仍然走**真的 `Drop` impl**（不是手动 `set.remove`）—— 那才是被测对象。
    ///    写成「拿锁 → remove → 观察」的话，有人把 `Drop` 删了这条照样绿。
    #[test]
    fn 租约_drop_之后端口从池里摘掉() {
        // 池只按「在不在里面」看：不 bind、不连通 ⇒ 这个端口不需要真实可用。
        const PROBE: u16 = super::PORT_RANGE_END + 1000;

        // ① 造现场：假装它已经被发出去（`PortLease` 活着）
        {
            let mut g = super::PORT_RESERVED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.get_or_insert_with(std::collections::HashSet::new)
                .insert(PROBE);
        }
        assert!(reserved(PROBE), "准备阶段：端口应当在池里");

        // ② 走真的 Drop
        drop(super::PortLease(PROBE));

        assert!(
            !reserved(PROBE),
            "租约 drop 之后端口 {PROBE} 还在池里 —— 跑几十次就『端口全被占用』"
        );
    }

    // ══════════════════════════════════════════════════════════════
    // #697：端口通了 ≠ 那是我起的浏览器（2026-11-20）
    // ══════════════════════════════════════════════════════════════

    /// 造一个「立刻退出」的子进程（两平台都行，不依赖 unix 假脚本）。
    fn spawn_quick_exit() -> std::process::Child {
        #[cfg(windows)]
        let mut c = {
            let mut c = std::process::Command::new("cmd");
            c.args(["/c", "exit", "3"]);
            c
        };
        #[cfg(unix)]
        let mut c = {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", "exit 3"]);
            c
        };
        c.stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn 快速退出进程")
    }

    /// 🔴 **端口上有浏览器响应，但那不是我起的那个** ⇒ 必须报 `Died`。
    ///
    /// ## 这条守的是 #697 的真事故
    ///
    /// `find_free_port` 是「bind 试一下 → 立刻释放 → 返回端口号」，探测和真正占用
    /// 之间有几秒空档；`PORT_RESERVED` 只在**本进程**内有效 ⇒ 跨进程并发时多个
    /// 进程会拿到同一个端口（实测 4 进程并发，**4/4 全撞**）。
    ///
    /// 抢输的那个浏览器进程因端口被占**立刻退出**，但端口上**别人的浏览器**
    /// 照样响应 `/json/version` ⇒ 原来只看「端口通不通」就会报 `Ready` ⇒
    /// `open()` 返回一个「成功」的句柄，描述的却是别人的浏览器；
    /// 之后 `close()` 按端口关，关掉的是**别人的**窗口。
    ///
    /// ## 判据
    ///
    /// 端口能响应（假 CDP 在 listen）+ 我登记的那个子进程已经退出 ⇒ `Died`。
    ///
    /// ⚠️ 端口用 `:0` 让系统给，避开 `PORT_RANGE_START..END` ——
    /// 那一段有并发测试在抢（同 `租约_drop_之后端口从池里摘掉` 的教训）。
    ///
    /// ## ⚠️ 端口避开 ≠ 不碰共享状态：**必须拿 `TEST_SERIAL`**
    ///
    /// 2026-11-21 血案的根因不是端口，是 `registry::register()` 第一句就调
    /// `reap_locked()` —— 它扫的是**全表**，把所有「已退出」的条目静默删掉，
    /// 跟 port 无关。于是本条和「等自己子进程死讯」的用例会**互相偷死讯**：
    /// 条目被 reap 掉 ⇒ `take_exited(port)` 返回 `None` ⇒ `wait_cdp_ready`
    /// 把 `None` 一律当「还活着」⇒ 15 秒后报错。谁先 `register` 谁赢。
    ///
    /// | 方向 | 症状 | 实测（Linux / WSL） |
    /// |---|---|---|
    /// | 偷走别人的 | `子进程没说任何话时` 等满 15s，报「浏览器进程还活着」 | 3/6 红 |
    /// | 被人偷走 | **本条**报 `Ready`，而它登记的进程早就死透了 | 6/6 红（并发 `reap_cleans`）|
    ///
    /// 受害窗口不是毫秒级：等死讯的那条会把「已死」条目挂满 `CDP_TIMEOUT_SECS`
    /// （15 秒）等人来问，所以撞面很大 —— 全量 `--test-threads=24` 下 3/3 轮都红。
    /// 加了本锁之后 3/3 轮 0 红（同一台机器、同一批用例）。
    #[test]
    fn 端口通了但我那个子进程已退出_必须报死而不是就绪() {
        // ⚠️ 跟本模块所有「会 register / open」的用例共用这把锁（#385、#697）。
        //    不拿 ⇒ 上面那段「互相偷死讯」当场复发。
        let _g = crate::browser::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        // ① 要一个系统分配的空闲端口（避开被并发测试抢的 9333~9433）
        //
        // ⚠️ **listener 从头一直握着**，不许「bind 拿端口 → drop → 再 bind 同端口」——
        //    那是 TOCTOU：窗口里同进程并发的 `bind(":0")` 会把端口拿走 ⇒ 下面
        //    「假 CDP 绑端口」偶发 `AddrInUse`（CI 实测 2026-12-19，PR #1618）。
        let listener = TcpListener::bind("127.0.0.1:0").expect("要一个空闲端口");
        let port = listener.local_addr().expect("读本地地址").port();

        // ② 造一个**已经退出**的子进程，登记到这个端口名下
        let mut child = spawn_quick_exit();
        let stderr_tail = super::StderrTail::capture(child.stderr.take());
        let group = crate::spawn::ProcessGroup::attach(&child);
        let _ = child.wait(); // 现在就死透 —— `take_exited` 靠 `try_wait` 看到它
        crate::browser::registry::register(
            child,
            group,
            port,
            std::env::temp_dir().join(format!("legion-697-fake-profile-{}", std::process::id())),
            true,
            stderr_tail,
        );

        // ③ 同一个端口上起一个假 CDP —— 扮「别人的浏览器」（listener 是 ① 那个，没松过手）
        listener.set_nonblocking(true).expect("设非阻塞");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_in_server = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !stop_in_server.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        let mut buf = [0u8; 1024];
                        let _ = s.read(&mut buf);
                        let body =
                            r#"{"webSocketDebuggerUrl":"ws://127.0.0.1/devtools/browser/别人的"}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = s.write_all(resp.as_bytes());
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });

        // ④ 被测行为
        let got = super::wait_cdp_ready(port, 3);

        stop.store(true, Ordering::Relaxed);
        let _ = server.join();

        assert!(
            matches!(got, super::CdpWait::Died { .. }),
            "端口 {port} 上有人响应，但**我登记的进程已经退出** ⇒ 那是别人的浏览器。\n\
             这里必须报 `Died`（抢端口输了），不能报 `Ready`：\n\
             报 Ready 会让 `open()` 返回一个指向别人浏览器的句柄，\n\
             随后 `close()` 按端口关，关掉的是**别人的**窗口。\n\
             实际拿到：{got:?}"
        );
    }

    /// 造一个「假浏览器」：行为由脚本决定（真 spawn，不是 mock）。
    ///
    /// ⚠️ **只在 unix 上编** —— 它写的是 `#!/bin/sh` 脚本。
    ///
    /// ## 这**不是**「门控掉 ⇒ 没人站岗」，两件事要分清
    ///
    /// | | 是什么 | 该不该门控 |
    /// |---|---|---|
    /// | **helper**（本函数 / `tempdir`） | 造夹具的工具，只对 unix 脚本有意义 | ✅ 门控 = **让门控跟调用点一致** |
    /// | **测试本身**（那 11 条 `#[cfg(unix)]`） | 真的回归判据 | ❌ 门控掉就变盲区 |
    ///
    /// 这里做的是前者：所有调用点已经全是 unix-only，helper 不门控只会让
    /// Windows 上 `clippy -D warnings` 报 `never used`（而 CI 只跑 Linux，看不见）。
    ///
    /// ⚠️ 后者（那 11 条测试在 Windows 上不跑）仍然是**真缺口**，要补就得为
    /// Windows 写 `.bat` 版假浏览器 —— 那是另一笔工作，别混在这个清理里。
    #[cfg(unix)]
    fn fake_browser(script: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let base = tempdir("fake-browser");
        let path = base.join("fake-browser.sh");
        std::fs::write(&path, script).expect("写假浏览器脚本");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("chmod +x 假浏览器");
        }
        (path, base)
    }

    /// ⭐⭐ **启动即退出必须立刻报，不能等满 CDP 超时**（#385）
    ///
    /// ## 这条挡的是什么
    ///
    /// 2026-11-11 t2 的 `open` 失败两次，**各 15.1 秒** —— 那个 15 就是
    /// `CDP_TIMEOUT_SECS`。真实情况是子进程毫秒级 abort，我们**不知道**，
    /// 于是轮询一个没人监听的端口直到超时。
    ///
    /// ## 判据不只是「错了」，而是「**多快**错」
    ///
    /// 把 `wait_cdp_ready` 里那句 `take_exited` 删掉，这条会从「1 秒内」
    /// 变成「15 秒后」—— 所以必须断言**耗时**，否则测试绿着而 bug 还在。
    #[test]
    #[cfg(unix)]
    fn 启动即退出_立刻报错_不等满_cdp_超时() {
        // ⚠️ `open()` 会往**进程内全局登记表**里写 —— 必须跟别的用例串行，
        //    否则会互相 `close_by_port` / 互相污染（#385 加用例时当场撞到）。
        let _g = crate::browser::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let (script, base) = fake_browser(
            "#!/bin/sh\n\
             echo 'FakeEdge: Failed to create SingletonLock: File exists (17)' >&2\n\
             echo 'FakeEdge: Aborting now to avoid profile corruption.' >&2\n\
             exit 7\n",
        );
        let spec = BrowserSpec {
            name: "Fake".into(),
            path: script,
        };

        let t0 = Instant::now();
        let err = super::open(&spec, OpenOptions::headless_url("http://127.0.0.1:1/"))
            .expect_err("假浏览器立刻退出，open 必须失败");
        let elapsed = t0.elapsed();

        match &err {
            BrowserError::LaunchDied {
                pid,
                status,
                stderr,
            } => {
                assert!(*pid > 0, "pid 应该是真的：{pid}");
                assert!(
                    status.contains("exit code 7"),
                    "要带上退出码，实际：{status}"
                );
                // ⭐ 它自己说的话 —— 修复前这段被 Stdio::null 扔掉了
                assert!(
                    stderr.contains("SingletonLock"),
                    "子进程的 stderr 没被保留，抓到的是：{stderr:?}"
                );
                assert!(
                    stderr.contains("Aborting now"),
                    "stderr 尾巴不完整（可能只留了开头）：{stderr:?}"
                );
            }
            other => panic!(
                "必须是 LaunchDied（进程已死是已知事实），实际是 {other:?}\nDisplay：{other}"
            ),
        }

        // ⭐⭐ 这条是「15.1 秒」那个 bug 的直接判据
        assert!(
            elapsed < Duration::from_secs(5),
            "等了 {elapsed:?} —— 说明还在傻等 CDP 超时（修复前 15s，应该 < 5s）"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    /// 子进程什么都不说的话，错误消息要**明说「它什么都没说」**。
    ///
    /// 为什么值得单独一条：诊断工具在「没有证据」时默默留空，会让人以为是
    /// 「我们没去抓」而不是「它本来就没说」。这两种情况排查方向完全不同。
    #[test]
    #[cfg(unix)]
    fn 子进程没说任何话时_错误消息要明确说出来() {
        // ⚠️ `open()` 会往**进程内全局登记表**里写 —— 必须跟别的用例串行，
        //    否则会互相 `close_by_port` / 互相污染（#385 加用例时当场撞到）。
        let _g = crate::browser::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let (script, base) = fake_browser("#!/bin/sh\nexit 1\n");
        let spec = BrowserSpec {
            name: "Fake".into(),
            path: script,
        };
        let err = super::open(&spec, OpenOptions::headless_url("http://127.0.0.1:1/"))
            .expect_err("立刻退出必须失败");
        let msg = err.to_string();
        assert!(
            msg.contains("没有在 stderr 上留下任何东西"),
            "该明说它什么都没说，实际：{msg}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// ⭐ 陈旧锁不能算「被占」（#385）
    ///
    /// 锁会残留：持锁进程崩了、机器重启了，链接还在；而 pid 会被系统复用。
    /// 不验证「那个 pid 真是浏览器」的话，就会变成**假警报** ——
    /// 明明可以开浏览器，却告诉用户「被 pid N 占着」。
    #[test]
    #[cfg(unix)]
    fn 陈旧锁_指向已消失的进程_不算被占() {
        let dir = tempdir("stale-lock");
        std::os::unix::fs::symlink("some-host-999999999", dir.join("SingletonLock"))
            .expect("造锁文件");
        assert_eq!(
            super::profile_lock_holder(&dir),
            None,
            "999999999 不存在，不该报被占（否则就是假警报）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ⭐ 锁指向一个**活着的、但跟这个 profile 无关**的进程 ⇒ 不算被占。
    ///
    /// 这条专门挡 PID 复用：光看「pid 还活着」是不够的。
    #[test]
    #[cfg(unix)]
    fn 锁指向活着的无关进程_不算被占() {
        let dir = tempdir("unrelated-lock");
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        std::os::unix::fs::symlink(format!("some-host-{pid}"), dir.join("SingletonLock"))
            .expect("造锁文件");

        let got = super::profile_lock_holder(&dir);
        let _ = child.kill();
        let _ = child.wait();

        assert_eq!(
            got, None,
            "pid {pid} 活着但命令行里没这个 --user-data-dir ⇒ 不该报被占"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 起一个「占着这个 profile 的假浏览器」：argv 里带着 `--user-data-dir=<profile>`。
    ///
    /// ## ⚠️⚠️ 为什么不能用 `sh -c 'exec -a ...'`（2026-11-11，PR #388 CI 在 Linux 上红）
    ///
    /// `exec -a` 是 **bash 扩展**。macOS 的 `/bin/sh` 认，**Linux 的 `/bin/sh`（dash）不认** ——
    /// 夹具进程当场退出，于是：
    ///
    /// | 用例 | 本机（macOS） | CI（Linux） |
    /// |---|---|---|
    /// | `锁指向活着的浏览器_报出它的_pid` | ✅ | ❌ 拿到 `None` |
    /// | `持久_profile_被占_开之前就报错_不_spawn` | ✅ | ❌ 拿到 `LaunchDied`（预检查没看到占锁进程） |
    ///
    /// 两条在 CI 上的症状不一样，根因却是同一个 —— **夹具没起来**。
    /// 这正是 #279 记过的「本机绿、CI 红」那一类。
    ///
    /// ## 现在的写法：只用 POSIX，且**不产生子进程**
    ///
    /// `sh -c 'read x' NAME ARG...` —— `NAME` 变 `$0`，其余是位置参数，
    /// 于是 argv 是 `sh -c read x fake-browser --user-data-dir=<profile>`，
    /// 而 shell 自己**阻塞在读 stdin 上**等。
    ///
    /// ✔️ 比 `sleep` 好的两个地方：
    /// - **没有子进程** ⇒ `kill` 之后不会留一个孤儿 `sleep 30` 在 CI 机器上
    /// - 不依赖 `sleep` 这个外部命令在哪
    ///
    /// ⚠️ **stdin 必须是 `piped()`**：继承（默认）的话 CI 上 stdin 常常是
    /// `/dev/null`，`read` 立刻 EOF、shell 当场退出（实测）。而且那个 pipe 的写端
    /// 存在 `Child.stdin` 里 —— **不要 `take()` 它**，一 take 就关掉写端、同样退出。
    #[cfg(unix)]
    fn spawn_profile_holder(profile: &Path) -> std::process::Child {
        let child = std::process::Command::new("sh")
            .args(["-c", "read x", "fake-browser"])
            .arg(format!("--user-data-dir={}", profile.display()))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn 假浏览器");
        // ⚠️ 等「真的 exec 成 fake-browser」，**不等固定 300ms**（issue #411）
        wait_until_exec(child.id(), "fake-browser");
        child
    }

    /// 夹具自己的「exec 完了吗」探针 —— **故意不复用 `process_cmdline`**。
    ///
    /// 测试的尺子不该跟被测的东西共用：一旦共用，`process_cmdline` 坏了就会
    /// 伪装成「夹具没起来」，而「夹具没起来」又会伪装成「被测代码错了」。
    #[cfg(unix)]
    fn fixture_argv(pid: u32) -> Option<String> {
        if let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) {
            return Some(String::from_utf8_lossy(&raw).replace('\0', " "));
        }
        let out = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command=", "-ww"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).to_string())
    }

    /// 等夹具真的 `exec` 成 `marker`（最多 5 秒）。
    ///
    /// ## ⚠️ 为什么不能 `sleep(300ms)` 然后祈祷（issue #411）
    ///
    /// fork 之后、exec 之前，`/proc/{pid}/cmdline` 显示的还是**父进程**的命令行
    /// —— exec 才会换掉地址空间。这段窗口本机通常远小于 1ms，但在 Linux 容器里
    /// 跑 `cargo test`（几十个测试并行抢 CPU）时能超过 300ms，于是
    /// `process_uses_profile` 扫不到 `--user-data-dir`，测试拿到 `None`。
    ///
    /// | 环境 | 结果 |
    /// |---|---|
    /// | 本地 macOS 空载（3/3） | ✅ 每次 300ms 都够 |
    /// | CI run 4633 / 4645（容器 + 并发） | ❌ `left: None, right: Some(1819)` |
    ///
    /// ⇒ **等条件成立，不等固定时长**。本机零成本（第一次轮询就命中），
    /// 容器里多等几毫秒，结果确定。
    #[cfg(unix)]
    fn wait_until_exec(pid: u32, marker: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            last = fixture_argv(pid);
            if last.as_deref().is_some_and(|a| a.contains(marker)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "假浏览器（pid {pid}）5 秒内没 exec 成 `{marker}` —— 夹具没就绪，这条测试验不了东西。\n\
             最后一次看到的命令行：{last:?}\n\
             ⚠️ 两种可能都要查：① 夹具起不来；② 连命令行都取不到（/proc 和 ps 都失败）。\n\
             别把它当成「被测代码错了」—— 那是另一回事。"
        );
    }

    /// ⭐ 锁指向一个活着的、真用这个 profile 的进程 ⇒ 把它的 pid 报出来。
    ///
    /// 这就是「再也不用等 15 秒猜」的那一步：pid 白写在锁文件里。
    #[test]
    #[cfg(unix)]
    fn 锁指向活着的浏览器_报出它的_pid() {
        let dir = tempdir("live-lock");
        let mut child = spawn_profile_holder(&dir);
        let want = child.id();
        std::os::unix::fs::symlink(format!("some-host-{want}"), dir.join("SingletonLock"))
            .expect("造锁文件");

        let got = super::profile_lock_holder(&dir);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            got,
            Some(want),
            "应该认出 pid {want}（它的命令行里带着 --user-data-dir）"
        );
    }

    /// ⭐⭐ **持久 profile 被占时，开之前就要报**（#385）
    ///
    /// 这是整条链上最值钱的一条：它把「等 15 秒然后报个假原因」直接变成
    /// 「不 spawn、零等待、说清是谁占着」。
    ///
    /// ## 判据为什么要求「不 spawn」
    ///
    /// 假浏览器脚本是 `exit 0` —— 如果真的漏过了预检查、走到 spawn，
    /// 错的会是 `LaunchDied`（进程秒退），而不是 `ProfileLocked`。
    /// 两个错误分得很开，所以只要错误类型对，就能证明**那一刻根本没 spawn**。
    #[test]
    #[cfg(unix)]
    fn 持久_profile_被占_开之前就报错_不_spawn() {
        // ⚠️ 这条也会走到 `register` 以外的地方，但为了不跟别家抢全局表，还是串行
        let _g = crate::browser::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let (script, base) = fake_browser("#!/bin/sh\nexit 0\n");
        let profile = tempdir("locked-profile");

        // 造一个「活着的、正用着这个 profile 的浏览器」
        let mut holder = spawn_profile_holder(&profile);
        let holder_pid = holder.id();
        std::os::unix::fs::symlink(
            format!("some-host-{holder_pid}"),
            profile.join("SingletonLock"),
        )
        .expect("造锁文件");

        let spec = BrowserSpec {
            name: "Fake".into(),
            path: script,
        };
        let mut opts = OpenOptions::headless_url("http://127.0.0.1:1/");
        opts.profile = Some(profile.clone());

        let t0 = Instant::now();
        let err = super::open(&spec, opts).expect_err("profile 被占必须失败");
        let elapsed = t0.elapsed();

        let _ = holder.kill();
        let _ = holder.wait();
        let _ = std::fs::remove_dir_all(&profile);
        let _ = std::fs::remove_dir_all(&base);

        match &err {
            BrowserError::ProfileLocked { profile: p, pid } => {
                assert_eq!(*pid, holder_pid, "要报出真正占着锁的 pid");
                assert!(
                    p.contains(&format!("legion-locked-profile-{}", std::process::id())),
                    "要报出是哪个 profile，实际：{p}"
                );
            }
            other => panic!(
                "必须是 ProfileLocked（预检查在 spawn 之前），实际是 {other:?}\nDisplay：{other}"
            ),
        }

        // 预检查是纯文件读 + 一次 ps ⇒ 应该是**毫秒级**，连 CDP 都不碰
        assert!(
            elapsed < Duration::from_secs(2),
            "等了 {elapsed:?} —— 预检查应该是毫秒级，这个耗时意味着它去 spawn 了"
        );
    }

    /// 同样的条件下，**临时 profile 不受影响** —— 临时目录每次都是新的，不可能被占。
    ///
    /// 这条挡「把预检查加到了不该加的地方」：真那么改的话，
    /// guest 模式（不传 profile）会开始误报。
    #[test]
    #[cfg(unix)]
    fn 临时_profile_不做占用检查() {
        let _g = crate::browser::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (script, base) = fake_browser("#!/bin/sh\nexit 3\n");
        let spec = BrowserSpec {
            name: "Fake".into(),
            path: script,
        };
        let err = super::open(&spec, OpenOptions::headless_url("http://127.0.0.1:1/"))
            .expect_err("立刻退出必须失败");
        let _ = std::fs::remove_dir_all(&base);
        assert!(
            !matches!(err, BrowserError::ProfileLocked { .. }),
            "临时 profile 不该报 ProfileLocked，实际：{err}"
        );
    }

    /// ⭐⭐ **默认无头** —— 这条是 2026-11-10 改动的主判据。
    ///
    /// 煊：「咱的 browser use 可不可以用 headless 启动……别每次挡着我。」
    #[test]
    fn headless_url_带_headless_new_且不带_app() {
        let args = build_args(
            &OpenOptions::headless_url("https://example.com"),
            "https://example.com",
            9333,
            profile(),
        );
        assert!(
            args.iter().any(|a| a == "--headless=new"),
            "必须带 --headless=new，实际：{args:?}"
        );
        assert!(
            !args.iter().any(|a| a.starts_with("--app=")),
            "headless 下**不能**带 --app=（它预设了有窗口），实际：{args:?}"
        );
    }

    /// ⚠️⚠️ **`headless` 和 `app_mode` 同时为 true 时，也必须只发一个。**
    ///
    /// 这条挡的是 `if/if` 写成两个独立分支 —— 那样两个参数都会发出去。
    /// 判据：headless 优先（因为它描述的是「有没有窗口」，更本质）。
    #[test]
    fn headless_优先于_app_不会两个都发() {
        let mut opts = OpenOptions::headless_url("https://example.com");
        opts.app_mode = true; // 故意造出矛盾组合

        let args = build_args(&opts, "https://example.com", 9333, profile());
        assert!(args.iter().any(|a| a == "--headless=new"), "{args:?}");
        assert!(
            !args.iter().any(|a| a.starts_with("--app=")),
            "矛盾组合下仍只能有一个窗口形态，实际：{args:?}"
        );
    }

    /// ⚠️ **反向**：`legion_show` 那条路必须保持有窗口。
    ///
    /// `OpenOptions::app()` 是「给人看产物」的老语义 —— 它一旦变成 headless，
    /// 用户点开报告会**什么都看不到**（而工具还返回 success）。
    #[test]
    fn app_模式仍然有窗口() {
        let opts = OpenOptions::app("/tmp/a.html");
        let args = build_args(&opts, "file:///tmp/a.html", 9333, profile());

        assert!(
            args.iter().any(|a| a.starts_with("--app=")),
            "app 模式必须有 --app=，实际：{args:?}"
        );
        assert!(
            !args.iter().any(|a| a == "--headless=new"),
            "app 模式不能变成无头 —— 那是给人看的，实际：{args:?}"
        );
    }

    /// 普通 URL（老语义）：无 --app、无 --headless。
    #[test]
    fn 普通_url_既不是_headless_也不是_app() {
        let args = build_args(
            &OpenOptions::url("https://example.com"),
            "https://example.com",
            9333,
            profile(),
        );
        assert!(!args.iter().any(|a| a == "--headless=new"), "{args:?}");
        assert!(!args.iter().any(|a| a.starts_with("--app=")), "{args:?}");
        assert_eq!(args[0], "https://example.com", "URL 是第一个参数");
    }

    /// CDP 和 profile 是**所有模式**都必须有的 —— 没有它们连不上 / 撞单例锁。
    #[test]
    fn 三种模式都带_cdp_和_profile() {
        for (label, opts) in [
            ("headless", OpenOptions::headless_url("https://a.b")),
            ("app", OpenOptions::app("/tmp/a.html")),
            ("url", OpenOptions::url("https://a.b")),
        ] {
            let args = build_args(&opts, "https://a.b", 9399, profile());
            assert!(
                args.iter().any(|a| a == "--remote-debugging-port=9399"),
                "{label} 缺 CDP 端口：{args:?}"
            );
            assert!(
                args.iter()
                    .any(|a| a == "--user-data-dir=/tmp/legion-test-profile"),
                "{label} 缺 user-data-dir（会撞单例锁）：{args:?}"
            );
        }
    }

    /// 窗口尺寸只在**有窗口**时才有意义。
    #[test]
    fn window_size_跟着_opts_走() {
        let opts = OpenOptions::app("/tmp/a.html").window_size(1100, 950);
        let args = build_args(&opts, "file:///tmp/a.html", 9333, profile());
        assert!(
            args.iter().any(|a| a == "--window-size=1100,950"),
            "{args:?}"
        );

        let no_size = build_args(
            &OpenOptions::headless_url("https://a.b"),
            "https://a.b",
            9333,
            profile(),
        );
        assert!(
            !no_size.iter().any(|a| a.starts_with("--window-size=")),
            "没要求尺寸就不该塞：{no_size:?}"
        );
    }
}
