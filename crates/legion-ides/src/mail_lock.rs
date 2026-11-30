//! 一个 token 只能有一个轮询者 —— **进程级排他锁**（#1231）。
//!
//! ## 为什么需要这把锁
//!
//! 「一进程一 adapter」只约束**进程内**。两个 legion 进程（用户双开 / dev 与
//! 打包版并存）各自扫到同一个 token ⇒ 两个 poll 循环争 `mail_adapter_state`
//! 那一行游标。后果是同形的那一族：**同一批信被推两次，中间那批永久丢，
//! 而两条线各自的日志都是绿的。**
//!
//! ## 为什么是「句柄型」锁，不是「owner 列 + 心跳」
//!
//! #1231 正文把两条路摆成二选一，并给文件锁写了一条代价：
//!
//! > 进程被 kill -9 会留残锁，要能被下一个实例接管
//!
//! **那条代价只对「锁文件里写 pid」那种自搓实现成立。** 内核持有的 OS 级
//! 排他锁在进程死亡时由操作系统释放 —— 压根不存在残锁，于是「过期判定」
//! 这个**新的判据面**不用存在。
//!
//! 2026-11-30 实测（Windows，`.NET FileShare` 走的同一套内核语义）：
//!
//! | # | 做什么 | 结果 |
//! |---|---|---|
//! | 0 | 无人持锁时打开 | 拿得到（基线，证明探针有资格往下判） |
//! | 1 | 子进程独立持锁并**自己声明 HELD** | 它说 `HELD pid=…` |
//! | 2 | 持锁期间第二个进程想拿 | 被拒：`being used by another process` |
//! | 3 | `Stop-Process -Force`（≈ kill -9）后立刻再拿 | **立刻拿到，没有残锁**；空文件也能锁 |
//!
//! ⚠️ 第 1 步是探针 v1 栽的地方：v1 直接报「子进程持锁时我还能开 ⇒ 排他失效」，
//! 真相是**子进程压根没持上锁**（命令行是拼字符串传的）。v2 让持锁方写一个
//! ready 文件自报 `HELD` / `FAILED`，父进程读到 `HELD` 才允许判。
//! **探针要先证明它会失败，才配报成功。**
//!
//! ## 为什么「锁」和「带 pid 说出来」不打架
//!
//! #1231 判据第 1 条要的是「拒绝启动**并说出来（带 pid）**」。这跟
//! `share_mode(0)` / `FileShare.None` 会打架 —— 那样第二个实例**连打开都做不到**，
//! 读不到文件里的 pid，只能报「有人占着」。
//!
//! 退一档就够了（同一轮实测）：
//!
//! | 角色 | 打开方式 | 结果 |
//! |---|---|---|
//! | 持锁方 | `Write` + 只允许别人 `Read` | 写入 `pid=…` |
//! | 探路方 | `Read` + 共享读写 | 读到 `pid=…` ⇒ 能说清是谁占着 |
//! | 第二个持锁方 | `Write` + 只允许别人 `Read` | **被拒** ⇒ 排他仍在 |
//!
//! ⇒ **独占的那个维度是「写权限」，不是「打开」。** 所以：
//!
//! - 锁本体 = 一个持写句柄的文件（内核持有，进程死即放）
//! - pid = 写在文件**内容**里，**只作诊断，不参与判定** —— 它陈旧了也无害，
//!   因为「能不能拿到锁」完全不看它
//!
//! 这一点顺带解释了两条路的贵贱：`owner 列 + 心跳` 把「谁持有」和「证明还活着」
//! 压进同一个字段，就必须有过期判定；句柄型锁把这两件事分开了 ——
//! 持有由内核证明，pid 只用来告诉人。
//!
//! ## 不删锁文件
//!
//! `Drop` 只关句柄，**不删文件**。删了会有竞态：A 持锁 → B 试失败 → B 顺手删掉
//! → C 建了个新文件并拿到锁 ⇒ 两个持有者。一个 0 字节（或一行陈旧 pid）的
//! 空文件留着无害，而「能不能拿到锁」跟它的存在与否完全无关。

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// 锁文件的文件名（放在 token 归属的那个 profile 目录下）。
///
/// 常量放这里而不是让调用点手写字符串：将来「锁按 profile 分」这件事如果
/// 变成「按 `<channel>/<account>` 分」，改一行；手写的那些地方会静默地
/// 各自打开不同的文件，而它们**看起来都在上锁**。
pub const LOCK_FILE_NAME: &str = "ilink.lock";

/// 拿到了排他锁。**活多久锁多久** —— `Drop` 时关句柄，内核随即释放。
///
/// ⚠️ 不要把它 clone 出去。它代表「我是唯一的轮询者」，克隆等于凭空造出
/// 第二个持有者（而内核并不知道）。
pub struct ExclusiveLock {
    /// 只为了 `Drop` 时按路径记日志。锁本身由 `handle` 持有。
    path: PathBuf,
    /// 持写句柄。**丢掉它 = 丢锁**，所以字段不允许 `pub`。
    ///
    /// ⚠️ 它从不被「读」—— 它的全部价值在 `Drop`（关句柄 = 内核放锁）。
    /// 写 `#[allow(dead_code)]` 而不是改名成 `_handle`：下划线开头会让人
    /// 以为它是可以好心删掉的 unused 占位，而删掉它就是**静默地把锁去掉了**
    /// （编译照过，测试照绿，两个实例又能一起 poll）。
    #[allow(dead_code)]
    handle: File,
}

/// 锁被别人拿着 —— 带出「是谁」（能读出来的时候）。
#[derive(Debug, Clone)]
pub struct LockHeld {
    pub path: PathBuf,
    /// 占着那把锁的进程 id。`None` = 文件读不出可解析的 pid
    /// （旧版本写的 / 内容被截断 / 读权限也没拿到）。
    ///
    /// ⚠️ 这个值**陈旧过也不影响判定** —— 它只用来告诉人「去关哪个进程」。
    /// 判断「有没有人在跑」的唯一依据是 `acquire` 成不成，不是这个数。
    pub pid: Option<u32>,
}

impl std::fmt::Display for LockHeld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.pid {
            Some(pid) => write!(
                f,
                "另一个 legion 进程（pid={pid}）正在用这份 iLink token 收信 —— \
                 锁文件 {}。同一个 token 只能有一个轮询者，否则同一批信会被推两次、\
                 中间那批永久丢。把那个进程关掉再启动这一份。",
                self.path.display()
            ),
            None => write!(
                f,
                "另一个 legion 进程正在用这份 iLink token 收信（锁文件 {} 被占着，\
                 但里面没读到可用的 pid）。把另一份 legion 关掉再启动这一份。",
                self.path.display()
            ),
        }
    }
}

impl std::error::Error for LockHeld {}

impl ExclusiveLock {
    /// 试拿排他锁。**非阻塞**：拿不到立刻返回 [`LockHeld`]，不排队。
    ///
    /// ⚠️ 阻塞式等待在这里是错的：入站循环起不来时用户该看到「谁占着、怎么解」，
    /// 而不是一个卡住 30 秒没反应的启动过程。
    pub fn acquire(path: &Path) -> Result<Self, LockHeld> {
        if let Some(dir) = path.parent() {
            // 目录不存在 ⇒ 建。建不出来就走下面的「打不开」，不在这里编一个原因。
            let _ = std::fs::create_dir_all(dir);
        }

        match open_exclusive(path) {
            Ok(mut handle) => {
                // 拿到之后写 pid —— **只作诊断**。写失败不影响锁的有效性，
                // 所以这里不把它当错误往上抛（抛了会让人以为锁没拿到）。
                let _ = write_pid(&mut handle);
                Ok(Self {
                    path: path.to_path_buf(),
                    handle,
                })
            }
            Err(_) => {
                // 打不开的原因可能是「别人占着」，也可能是「路径坏 / 没权限」。
                // 两者都按 LockHeld 报，但只有前一种读得到 pid —— 后一种的
                // `pid: None` 会让人看出「这不是有人占着」。
                Err(LockHeld {
                    path: path.to_path_buf(),
                    pid: read_pid(path),
                })
            }
        }
    }

    /// 锁文件路径（日志 / 错误信息用）。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ExclusiveLock {
    fn drop(&mut self) {
        // 句柄随 `self` 一起关，内核在那时释放锁。**不删文件**（理由见模块头）。
        // 这里只留一行日志：「入站停了」和「入站停了但锁没放」在日志里不能长一样。
        tracing::debug!(path = %self.path.display(), "排他锁随句柄关闭释放");
    }
}

fn write_pid(handle: &mut File) -> std::io::Result<()> {
    let line = format!("pid={}\n", std::process::id());
    // 陈旧的 pid 必须被覆盖而不是追加 —— 否则文件会越写越长，
    // 而读的人（`read_pid`）只认第一行，读到的还是上一个进程。
    handle.set_len(0)?;
    handle.seek(SeekFrom::Start(0))?;
    handle.write_all(line.as_bytes())?;
    handle.flush()?;
    Ok(())
}

fn read_pid(path: &Path) -> Option<u32> {
    // ⚠️ 这里要能在「别人持着写句柄」的同时打开 —— 所以声明共享读写，
    //    只请求读访问。实测（见模块头那张表）：这样读得到，而再要写就被拒。
    let mut buf = String::new();
    let mut f = open_for_peek(path).ok()?;
    f.read_to_string(&mut buf).ok()?;
    buf.lines()
        .find_map(|l| l.trim().strip_prefix("pid="))
        .and_then(|n| n.trim().parse::<u32>().ok())
}

// ─────────────────────── 平台实现 ───────────────────────

/// 打开一个**持写独占、允许别人读**的句柄。
///
/// 这就是锁本体：拿到它 = 拿到锁，关掉它 = 放锁。
#[cfg(windows)]
fn open_exclusive(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    /// `FILE_SHARE_READ` —— std 没给这个常量（`OpenOptionsExt` 只收裸 u32）。
    const FILE_SHARE_READ: u32 = 0x0000_0001;

    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(unix)]
fn open_exclusive(path: &Path) -> std::io::Result<File> {
    use std::os::unix::io::AsRawFd;

    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    // SAFETY: `f` 活着时 fd 有效；`flock` 只读这一个 fd 和常量 flag。
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Ok(f)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// 「只看一眼是谁占着」—— 不拿锁，只读内容。
#[cfg(windows)]
fn open_for_peek(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;

    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)
}

#[cfg(unix)]
fn open_for_peek(path: &Path) -> std::io::Result<File> {
    // `flock` 是 advisory：别人持着不影响我们 open/read。
    OpenOptions::new().read(true).open(path)
}
