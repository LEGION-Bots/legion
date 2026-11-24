//! **我们 spawn 的后台进程的登记表**（内存，唯一真相）。
//!
//! ## 为什么需要它
//!
//! 和 [`crate::browser::registry`] 是**同一类问题**（我们拉起的独立进程，
//! 不是我们自己的线程）。不登记就会出三个问题：
//!
//! | 问题 | 现象 |
//! |---|---|
//! | **不 `wait`** | 进程退出后变**僵尸**（`<defunct>`），直到 legion 自己退出 |
//! | **退出时不清理** | legion 关了，后台命令还在跑 ⇒ 用户机器上堆**孤儿进程** |
//! | 进程自己死了 | 我们不知道 ⇒ 表里永远是 `Running`（**说谎的表**） |
//!
//! ## 设计：`Child` 的所有权住在这里（单一所有权）
//!
//! [`ProcessRow`] 只是个**快照**，真正的 `Child` + `ProcessGroup` 在表里。
//! 这样：
//!
//! - 只有一个地方能 `wait`（避免 double-wait）
//! - `stop()` 按 id 找到它、kill 整组、`wait`、移除
//! - 进程内状态 ⇒ 符合 AGENTS.md「读平台状态的一方必须在进程内」
//!
//! ## 三层回收（照搬 [`crate::browser::registry`] 的形状）
//!
//! | 层 | 挂在哪 | 堵什么 |
//! |---|---|---|
//! | **对账** | 每次 `list()` / `get()`（[`reconcile`]） | 进程自己死了我们不知道 |
//! | **退出时** | [`close_all`]（宿主 quit 流程里调一次） | Cmd+Q / SIGTERM / SIGINT |
//! | **兜底** | `ProcessGroup` 的 `KILL_ON_JOB_CLOSE`（Windows） | legion 崩了 / 被 `kill -9` |
//!
//! ⚠️ 第三层**不用我们写代码** —— `ProcessGroup::attach` 时已经挂上了。
//! 这也是 #479 修的那件事，前置已解除。
//!
//! ## ⚠️ 壳里不许写清理逻辑
//!
//! 壳只准调 [`close_all`]（壳归壳）。
//!
//! ## 消费者
//!
//! `bash` 的后台模式（`legion-ides` 的 `BashTool::spawn_background`，
//! issue #495 阶段 ②）。
//!
//! ⚠️ 阶段 ① 里这里挂过一行 `#![allow(dead_code)]`（那时没有消费者），
//! **阶段 ② 已经删掉了** —— 现在 `register` / `list` / `get` / `count` /
//! `stop` / `close_all` 都有真实调用点。留着 `allow` 会让「死的代码」
//! 再也长不出警告。

use std::process::Child;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::spawn::ProcessGroup;

use super::types::{ProcessId, ProcessKind, ProcessRow, ProcessStatus};

/// 表里真正存的东西 —— **`Child` 和 `ProcessGroup` 只住在这里**。
struct Entry {
    /// 快照（给外面看的那部分）
    row: ProcessRow,
    /// ⭐ **单一所有权**：`wait` / `try_wait` 只能经由这里
    child: Option<Child>,
    /// ⭐ **整树回收护栏**
    ///
    /// 和 `browser/registry.rs:56` 同一个理由：legion 自己崩溃/被杀时
    /// `stop()` 根本不会跑，整棵树会留在用户机器上。挂上 `ProcessGroup`
    /// 之后（Windows = Job + `KILL_ON_JOB_CLOSE`），我们的句柄随进程消失
    /// ⇒ 内核替我们收尸。
    ///
    /// ⚠️ 它**不替代** [`stop`]：正常停止仍走「kill 组 → wait」，
    /// 护栏是**兜底**，不是主路径。
    group: ProcessGroup,
    /// ⭐ **输出缓冲**（issue #495 阶段 ③）。
    ///
    /// ## 为什么它住在这里而不是在读取线程里
    ///
    /// 读取线程只负责「从管道搬到内存」；**内存归表所有**。
    /// 这样：读取线程死了 / 进程退了，**已经读到的内容还在**，
    /// agent 仍然能取到（晚一步也有总比丢了强）。
    output: super::output::OutputBuffer,
    /// 还有几个排空线程没读完（stdout / stderr 各一个）。
    ///
    /// ## ⚠️ 为什么必须有这个（真 bug，不是保险）
    ///
    /// **进程退出 ≠ 输出读完了。** 时序是这样的：
    ///
    /// ```text
    /// ① 进程退出          → reconcile 把 status 改成 Exited
    /// ② 排空线程读到 EOF  → 才把最后一块 push 进 output
    /// ```
    ///
    /// ①② 之间有个窗口。在这个窗口里 agent 看到的是
    /// 「status=exited 且 pending=null」⇒ 它会以为**读完了**，
    /// 但最后那一块输出还在管道里没搬过来 ⇒ **丢了**。
    ///
    /// 实测撞到过（全量并行测试时 flaky 一次，单跑绿）。
    ///
    /// ⇒ 用这个计数告诉 agent「输出还在路上」，让它知道该再等一步。
    pending_drains: usize,
    /// ⭐ **什么时候起的（单调时钟）** —— 算耗时用（阶段 ④）。
    ///
    /// ## ⚠️ 为什么存 `Instant` 而不是靠 `row.started_at` 算
    ///
    /// `started_at` 是 RFC3339 **字符串**（给人和 UI 看的）。拿它算差值要
    /// 解析时间 + 处理时区 + 处理墙上时钟被 NTP 调回去的情况 ——
    /// 而耗时这个数**根本不需要跟日历对齐**，只需要一个单调计时。
    ///
    /// ⚠️ 这也避开了一个真错：墙上时钟可被调（对时 / 用户改时区），
    /// 用它会算出**负数耗时**。`Instant` 不受影响。
    started: std::time::Instant,
    /// ⭐ **跑太久要不要叫你、超过多久叫**（issue #692）。
    ///
    /// `None` = 别管我（dev server 这类本来就该常驻的）。
    ///
    /// ## ⚠️ 为什么它不进行（`ProcessRow`）
    ///
    /// 跟 `started` / `pending_drains` 同一个理由：行是**快照**，给 agent
    /// 和 UI 看的；而「订阅了多久要叫」是**内部簿记**，UI 不该看见它，
    /// 也没有任何一个消费者需要它。
    ///
    /// ## ⚠️ 为什么默认是 `None` 而不是 600
    ///
    /// 表是**中性**的：它不认识「600 秒」这个数，那是 `bash` 工具层的默认值。
    /// 把默认值写进表 ⇒ 「谁有权决定提醒阈值」变成两个地方各知道一次，
    /// 而 `watchdog` / `cron` 起来时想要的默认值多半不是 600。
    notify_after: Option<std::time::Duration>,
    /// ⭐ **已经叫过一次了**（issue #692 的 oneshot）。
    ///
    /// ## ⚠️ 为什么必须有这个 bool（而不是靠「扫到的间隔」）
    ///
    /// sweeper 每 1 秒一拍。没有这个标记，一个跑了 10 分钟的任务
    /// 会在之后**每一秒**都命中阈值 ⇒ 一秒一条消息，agent 直接被轰死。
    ///
    /// 这也是 #495 §十 遗留 4 那条「唤醒预算」的答案：**oneshot 天然满足**
    /// —— 一个任务一辈子只叫一次，不可能「被叫醒 → 起新任务 → 再被叫醒」自激。
    stall_notified: bool,
}

fn table() -> &'static Mutex<Vec<Entry>> {
    static T: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(Vec::new()))
}

fn id_counter() -> &'static AtomicU64 {
    static C: AtomicU64 = AtomicU64::new(1);
    &C
}

/// 拿锁（中毒了就恢复 —— 见下）。
///
/// ## ⚠️ 为什么不用 `.expect("表锁中毒")`
///
/// 和 `browser/registry.rs` 的做法有出入，这里**故意不同**：
///
/// 浏览器的表里只有 `Child` + 路径；这张表里的 `ProcessRow` 会被
/// `serde_json::to_string` 序列化给前端（阶段 ③/④ 的 UI 要用）。
/// 一个 panic 发生在**持锁期间**（比如序列化炸了）⇒ 锁中毒 ⇒ 之后
/// 所有 `list()` 全 panic ⇒ UI 永久读不到进程表，**而进程还在跑**。
///
/// ⇒ 宁可**带着可能不一致的一行**继续（进程表本来就是缓存，`reconcile`
/// 会把死亡的对上账），也不要让整个模块永久不可用。
fn lock() -> MutexGuard<'static, Vec<Entry>> {
    table().lock().unwrap_or_else(|poisoned| {
        // 出声：中毒说明有 bug，但不该连锁到「UI 再也读不到」
        eprintln!(
            "⚠️ processes 表锁曾中毒 —— 已恢复（内部状态可能有一行不一致，reconcile 会修正）"
        );
        poisoned.into_inner()
    })
}

/// 登记一条后台任务时要一起交给表的**展示信息**。
///
/// ## 为什么打成一个结构体，而不是继续摊参数
///
/// `agent` / `command` / `cwd` 原来都是 `impl Into<String>` —— **传反了编译器
/// 一声不响**，只会静默把归属和命令对调（跟 `chat_log.rs` 里那句
/// 「传反了编译不报错、数据静默写错行」是同一种形状）。
///
/// 加上 `title` 之后 `register()` 就是 8 个参数，clippy 的 `too_many_arguments`
/// 直接红 —— 而它在这里是**说对了**：这五个字段本来就是一组（「这一行是什么」），
/// 打包之后每个字段有名字，传不反。
pub struct ProcessMeta {
    /// 归属：哪个 agent 起的（UI 上「这个 agent 跑了几个任务」靠它）
    pub agent: String,
    /// 哪一类（bash / watchdog / cron / subagent）
    pub kind: ProcessKind,
    /// **完整**命令行 —— 截断由 `register` 自己算 `name`
    pub command: String,
    /// 起在哪个目录
    pub cwd: String,
    /// **人话名** —— agent 自己填的（issue #883），`None` = 没填。
    ///
    /// ⚠️ 它的消费者**只有人**（后台任务面板里那行就是它）。
    /// 跟 `name`（命令摘要）不能互相顶替。
    pub title: Option<String>,
}

/// 登记一个刚 spawn 的进程。
///
/// ## 参数
///
/// - `child` / `group`：spawn 的产物（**所有权交给表**）
/// - `meta`：展示用的五个字段（归属 / 类型 / 命令 / 目录 / 人话名）
///   —— 打包传的理由见 [`ProcessMeta`] 的注释（防传反）
/// - `notify_after`：**跑多久没结束要叫 agent 一声**（issue #692）
///   - `Some(d)` = 超过 `d` 叫一次（oneshot）
///   - `None` = 别管我（dev server 这类本来就该常驻的）
///
///   ⚠️ **默认值不在这里** —— 表是**中性**的，它不知道「600 秒」这个数。
///   那是 `bash` 工具层的决定（而且 `watchdog` / `cron` 想要的默认值多半不是 600）。
///
/// ## 返回
///
/// 新行的**快照** —— 调用方拿 `snapshot.id` 就够（阶段 ② 的 bash 把它
/// 立刻返回给 agent）。
///
/// ## ⚠️ 这里会把 `name` 从 `command` 里算出来
///
/// 规则：**取首行 + 截到一个合理长度**。理由 —— UI 一行放不下 `npm run dev
/// -- --watch --verbose ...` 这种；而 `command` 字段留着完整的（kill 确认框
/// 要重述它，截断了就不可信）。
pub fn register(
    child: Child,
    group: ProcessGroup,
    meta: ProcessMeta,
    notify_after: Option<std::time::Duration>,
) -> ProcessRow {
    let command = meta.command;
    let pid = child.id();

    let row = ProcessRow {
        id: ProcessId::new(id_counter().fetch_add(1, Ordering::Relaxed)),
        agent: meta.agent,
        kind: meta.kind,
        name: short_name(&command),
        title: short_title(meta.title),
        command,
        cwd: meta.cwd,
        pid: Some(pid),
        started_at: now_iso(),
        ended_at: None,
        status: ProcessStatus::Starting,
        last_output_at: None,
    };

    let mut t = lock();
    // ⭐ 顺手对账 + 清理：避免长期运行时表里堆一堆早就死掉的行
    //
    // ⚠️ 对账会产出「刚结束的」—— 那些要通知。但通知**必须在锁外**发
    //    （实现方会回调 host，持锁调外部代码是死锁配方）。
    let just_finished = reconcile_locked(&mut t);
    reap_locked(&mut t);
    t.push(Entry {
        row: row.clone(),
        child: Some(child),
        group,
        output: Default::default(),
        // ⚠️ 默认 0 = 「没有排空线程」（比如调用方不接管道）。
        //    接管道的调用方要显式调 `expect_drains()` 报上来。
        pending_drains: 0,
        started: std::time::Instant::now(),
        notify_after,
        stall_notified: false,
    });
    drop(t); // ⚠️ 投递前必须放锁
    super::notify::fire(just_finished);
    row
}

/// 把命令压成一行短名（UI 用）。
///
/// ## 规则（故意保守）
///
/// 1. 取**第一行** —— 多行命令（heredoc / `&&` 串）首行通常就是「它在干嘛」
/// 2. 去首尾空白
/// 3. 超过 60 个**字符**截断 + `…`
///
/// ⚠️ 按 `chars()` 不按 `bytes()` —— 按字节切会切碎 UTF-8，中文命令直接乱码。
fn short_name(command: &str) -> String {
    const MAX_CHARS: usize = 60;

    let first = command.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        return "（空命令）".to_string();
    }

    let mut out: String = first.chars().take(MAX_CHARS).collect();
    if first.chars().count() > MAX_CHARS {
        out.push('…');
    }
    out
}

/// 把 agent 填的人话名压成一行（`None` = 没填）。
///
/// ## 规则跟 [`short_name`] 同源，但**空值返回 `None`**
///
/// 取首行 / 去空白 / 超 60 个**字符**截断 + `…`。跟 `short_name` 一样按
/// `chars()` 不按 `bytes()` —— 按字节切会切碎 UTF-8。
///
/// ⚠️ 差异就在空值：`short_name` 对空命令返回「（空命令）」这个**给 UI 看的占位**，
/// 而 `title` 的 `None` 本身就是要传达的信息（「agent 没说明」），不能被占位串吞掉。
/// 填了空白等价于没填 —— 那是同一件事，没必要在表里留个空串让人误以为有值。
fn short_title(title: Option<String>) -> Option<String> {
    const MAX_CHARS: usize = 60;

    let raw = title?;
    let first = raw.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        return None;
    }

    let mut out: String = first.chars().take(MAX_CHARS).collect();
    if first.chars().count() > MAX_CHARS {
        out.push('…');
    }
    Some(out)
}

/// ⭐ **读取线程调**：往某个进程的输出缓冲里塞一块。
///
/// ## 谁调它
///
/// `legion-ides` 里 `spawn_background` 起的**排空线程**
/// （`std::thread` + 阻塞 `read`）。它一直读管道直到 EOF，每读到一块就调这里。
///
/// ## ⚠️ 为什么这个必须在 core（同步），而不是在读取线程里自己存
///
/// 见 [`super::output`] 模块文档：`pending` / `aggregated` **两个游标都在这里**，
/// 分开存就没法保证「UI 看了不影响 agent」。
///
/// ## 返回值
///
/// `false` = 这个 id 不在表里（已经 `stop` 或者被 `reap` 掉了）。
/// 调用方（读取线程）看到 `false` 就该退出 —— 进程已经没人要了，
/// 继续读只会白烧 CPU。
pub fn push_output(id: &ProcessId, bytes: &[u8]) -> bool {
    let mut t = lock();
    match t.iter_mut().find(|e| &e.row.id == id) {
        Some(e) => {
            e.output.push(bytes);
            // ⭐ 软观测同步到行上 —— UI 直接读 `ProcessRow.last_output_at`
            //    就能画「还在动吗」，不用再拉一次输出。
            //
            // ⚠️ 用 `last_output_at()` 不用 `snapshot()`：后者会克隆 200KB，
            //    而这个函数是读取线程每 8KB 调一次的热路径。
            e.row.last_output_at = e.output.last_output_at().map(|s| s.to_string());
            true
        }
        None => false,
    }
}

/// 登记「这个进程有几个排空线程」—— **接了管道的调用方必须调**。
///
/// ## 参数
///
/// `n`：打算起几个（stdout / stderr 各一个 ⇒ 通常 2）
///
/// ## ⚠️ 为什么调用方要主动报，而不是表自己数
///
/// 表看不见调用方的线程 —— 它不知道你接了一个管道还是两个，
/// 也不知道你打算什么时候起线程。硬猜（比如固定当 2）会在
/// 「只接 stdout」的场景下**永远等不到 drained**。
///
/// ## ⚠️ 和 `mark_drain_finished` 的配对
///
/// 每个线程**结束时必须**调一次 [`mark_drain_finished`]，
/// 否则 `pending_drains` 永远减不到 0 ⇒ agent 永远以为「输出还没完」。
pub fn expect_drains(id: &ProcessId, n: usize) {
    let mut t = lock();
    if let Some(e) = t.iter_mut().find(|e| &e.row.id == id) {
        e.pending_drains = n;
    }
}

/// 一个排空线程读完了（EOF / 管道坏了 / 进程被 stop 了）。
///
/// ⚠️ 每个 `expect_drains` 报的线程**都要调一次**（成功退出、出错退出都算）。
pub fn mark_drain_finished(id: &ProcessId) {
    let mut t = lock();
    if let Some(e) = t.iter_mut().find(|e| &e.row.id == id) {
        e.pending_drains = e.pending_drains.saturating_sub(1);
    }
}

/// ⭐ **agent 专用**：取走增量（**读了就清**）。
///
/// ## ⚠️⚠️ 只有 agent 的 `process_output` 该调这个
///
/// UI 调它会**静默偷走模型永远看不到的字节**，而且不报错。
/// 详细理由见 [`super::output`] 模块文档。
///
/// ## 返回
///
/// - `None` = 这个 id 不存在
/// - `Some(None)` = 存在但**没有新内容**（agent 上次已经读干净了）
/// - `Some(Some(chunk))` = 有增量
///
/// ⚠️ 为什么是双层 `Option` 而不是把「不存在」和「没新内容」揉成一个 `None`：
/// agent 要能区分「我读完了」和「这个 id 是错的」—— 前者该等，后者该报错。
pub fn take_output(id: &ProcessId) -> Option<TakenOutput> {
    let (out, just_finished) = {
        let mut t = lock();
        // ⚠️ 先对账：进程可能刚退出，让 status 跟上（agent 要同时知道「跑完了」）
        let finished = reconcile_locked(&mut t);
        let out = t.iter_mut().find(|e| &e.row.id == id).map(|e| {
            let chunk = e.output.take_pending();
            // ⚠️⚠️ **对账之后**才判终态 —— 这一步必须在同一把锁里做（#635）：
            //    调用方那侧如果先 `get()` 再 `take_output()`，两次之间进程可能退出，
            //    于是「outputComplete=true + status=running」这种自相矛盾的信封
            //    会被造出来。两个字段**必须同源**。
            let terminal = e.row.status.is_terminal();
            TakenOutput {
                chunk,
                output_complete: terminal && e.pending_drains == 0,
                row: e.row.clone(),
            }
        });
        (out, finished)
    };
    super::notify::fire(just_finished); // ⚠️ 锁外
    out
}

/// [`take_output`] 的返回。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenOutput {
    /// 这次拿到的新增（`None` = 没有新内容）
    pub chunk: Option<super::output::PendingChunk>,
    /// 输出是否**已经全部搬完** —— 判据是「**进程已终态 且 排空都结束了**」。
    ///
    /// ## ⚠️ 它和 `status` 是两个独立的维度
    ///
    /// | status | output_complete | 意味着 |
    /// |---|---|---|
    /// | Running | false | 还在跑，输出还会有 —— **该等** |
    /// | Exited | false | 退了，但最后一块还在路上 —— **该等一下再来** |
    /// | Exited | true | 真的完了 —— **可以收工** |
    ///
    /// ## ⚠️⚠️ 以前它只看 `pending_drains == 0`，那是错的（#635）
    ///
    /// `pending_drains` 的**初始值是 0**，只有接管管道的人调
    /// [`expect_drains`] 才会设成 N。所以在「进程起来了但还没挂上排空线程」
    /// 那个窗口里，`pending_drains == 0` 成立 —— **但输出一个字都还没搬**。
    ///
    /// ⇒ `pending_drains == 0` 有两种含义：「排完了」和「**还没开始排**」，
    ///   以前把这两种混成了一种。现在加上 `is_terminal()` 这个前置条件，
    ///   上表那三行才真的成立（而那张表本来就是文档里的**正确**判据 ——
    ///   是实现没跟上它）。
    pub output_complete: bool,
    /// ⭐ **对账后的行快照** —— 跟 `output_complete` **同一次锁、同一个时刻**。
    ///
    /// # ⚠️ 为什么它必须在这里（#635）
    ///
    /// 以前调用方（`process_tools::process_output`）是这么写的：
    ///
    /// ```ignore
    /// let row = processes::get(&id)?;        // ← 快照 ①
    /// let taken = processes::take_output(&id)?;  // ← 快照 ②（中间 reconcile 过一次）
    /// // 信封里 status 来自 ①、outputComplete 来自 ②
    /// ```
    ///
    /// 两次快照之间进程可能退出 ⇒ 造出 `outputComplete: true` + `status: running`
    /// 这种**自相矛盾的返回值**。Windows 上「管道读完 → 进程 reap」的窗口更宽，
    /// 所以那条测试在 Windows 上大约一半概率红。
    ///
    /// ⇒ 让所有会进信封的字段都来自同一个快照。**结构上不可能不一致**，
    ///   不靠调用方「记得别用旧的那个」。
    pub row: ProcessRow,
}

/// ⭐ **UI 专用**：看一眼输出（**只读，不消耗**）。
///
/// 反复调永远返回同一份（除非期间有新输出）。
///
/// ## ⚠️ 它和 [`take_output`] 不是同一件事
///
/// 这个不推进 agent 的游标。UI 面板**必须**用这个。
pub fn snapshot_output(id: &ProcessId) -> Option<super::output::OutputSnapshot> {
    let (snap, just_finished) = {
        let mut t = lock();
        let finished = reconcile_locked(&mut t);
        let snap = t
            .iter()
            .find(|e| &e.row.id == id)
            .map(|e| e.output.snapshot());
        (snap, finished)
    };
    super::notify::fire(just_finished); // ⚠️ 锁外
    snap
}

/// 当前时刻（ISO 8601 / UTC / 毫秒）。
///
/// ## ⚠️ 复用 `logging::now_iso8601()`，不引 `chrono`
///
/// 仓库里已经有这个轮子，而且它是 **UTC**：
/// 「存储统一 UTC，显示时才转本地」—— 混着存会在跨时区/夏令时炸。
///
/// 同一份代码里 `chat_tool_call.started_at` 用的也是它 ⇒ 进程表和审计表
/// **时间格式一致**，界面上并排看不会一个带 Z 一个不带。
fn now_iso() -> String {
    crate::logging::now_iso8601()
}

/// **对账** —— 把已经自己退出的进程状态更新掉。
///
/// ## 为什么必须有（不是可选优化）
///
/// 进程自己跑完了，我们**不会收到任何回调** —— 除非有人去 `try_wait`。
/// 不对账的话，表里那条永远是 `Running` ⇒ **表在说谎**，而且：
///
/// - UI 会一直显示「还在跑」
/// - 计数永远是错的
/// - `list()` 越积越多
///
/// ## 谁调它
///
/// [`list`] / [`get`] / [`register`] 内部都会调一次 —— 也就是**任何读表
/// 动作都会先对账**。判据：**读的人不该看到过一个时的表。**
///
/// ⚠️ 这里只**更新状态**，不删行 —— 删行是 [`reap_locked`] 的事。
/// 分开的理由：刚结束的进程，agent 可能还想看一眼「它到底怎么结束的」。
/// ⭐ **一个后台任务刚刚结束**（阶段 ④ 的通知载体）。
///
/// ## 为什么不是直接用 [`ProcessRow`]
///
/// 因为通知要带**耗时**，而耗时不在行里 —— 行只有 `started_at` / `ended_at`
/// 两个 RFC3339 字符串（那是给人看的）。耗时靠 [`Entry::started`] 这个
/// 单调时钟算，只有表自己知道。
///
/// ⚠️ **为什么不把耗时塞进 `ProcessRow`**：行是「快照」语义，`get()` / `list()`
/// 返回的也是它。而「耗时」只在「它结束的那一刻」有意义 —— 一个还在跑的
/// 行返回一个不断变大的耗时，会让同一行两次读到的内容不一样（并且没法缓存）。
pub struct Finished {
    /// 结束时的行快照
    pub row: ProcessRow,
    /// 从起到结束多少秒（向上取整不算了 —— 秒级就够，agent 不差这一秒）
    pub elapsed_secs: u64,
}

impl Finished {
    fn new(row: &ProcessRow, started: std::time::Instant) -> Self {
        Self {
            row: row.clone(),
            elapsed_secs: started.elapsed().as_secs(),
        }
    }

    /// 转成投递口要的形状。
    ///
    /// ⚠️ **`kind` 在这里从行里带过去**，不让调用方再传一遍 ——
    /// 两个地方各知道一次「这是什么类型的任务」，迟早传错一个。
    pub fn notice(&self) -> crate::ports::ProcessNotice {
        crate::ports::ProcessNotice {
            id: self.row.id.as_str().to_string(),
            name: self.row.name.clone(),
            kind: self.row.kind,
            status: self.row.status.clone(),
            elapsed_secs: self.elapsed_secs,
        }
    }
}

/// ⭐ **一个还在跑、但跑太久的行**（issue #692）。
///
/// ## ⚠️ 为什么它是新类型，不塞进 `Finished` / `ProcessNotice`
///
/// `ProcessNotice` 里的 `status: ProcessStatus` 语义是「**它结束了没有**」。
/// 一条「还在跑」的通知塞进去，`status` 只能填 `Running` ——
/// 而 `ProcessNotifier::finished()` 这个名字也在说谎。
///
/// ⇒ 「结束了」和「还没结束但该叫一声」是**两件事**，类型上就分开。
/// 否则下一个读代码的人会以为 `stalled` 也算一个终态。
pub struct Stalled {
    /// 现在的行快照（`status` 是 `Running` —— 它就是靠这个才能算「还没结束」）
    pub row: ProcessRow,
    /// 已经跑了多少秒
    pub elapsed_secs: u64,
    /// agent 当初给的阀值（秒）—— 文案要说「超过了你给的 30 分钟」
    pub notify_after_secs: u64,
}

impl Stalled {
    fn new(
        row: &ProcessRow,
        started: std::time::Instant,
        notify_after: std::time::Duration,
    ) -> Self {
        Self {
            row: row.clone(),
            elapsed_secs: started.elapsed().as_secs(),
            notify_after_secs: notify_after.as_secs(),
        }
    }

    /// 转成投递口要的形状。
    pub fn notice(&self) -> crate::ports::ProcessStall {
        crate::ports::ProcessStall {
            id: self.row.id.as_str().to_string(),
            name: self.row.name.clone(),
            kind: self.row.kind,
            elapsed_secs: self.elapsed_secs,
            notify_after_secs: self.notify_after_secs,
            last_output_at: self.row.last_output_at.clone(),
        }
    }
}

/// ⭐ **扫一遍，返回这一轮刚结束的**（阶段 ④ 的轮询线程用）。
///
/// ## ⚠️ 为什么这个函数存在（而不是让线程自己调 `list()`）
///
/// `list()` 会触发 `reap_locked`（按上限清终态行），那是**对的**；
/// 但它要返回整张表的拷贝，而线程只关心「刚结束的那几个」。这一点差别
/// 让「扫一遍的成本」从 O(全表) 降到 O(全表)（对账仍要算全表）——
/// 真正的收益是**语义**：线程拿到的就是它该发的，不用再筛。
///
/// ## ⚠️ 幂等
///
/// 同一行**只会被返回一次** —— 因为下一轮它已经是终态了，
/// `reconcile_locked` 的 `is_terminal` 会直接 `continue`。
/// ⇒ 不需要额外的「已通知过」集合（那会变成第二份状态）。
pub fn sweep_finished() -> Vec<Finished> {
    let mut t = lock();
    let finished = reconcile_locked(&mut t);
    reap_locked(&mut t);
    finished
}

/// ⭐ **扫一遍，返回这一轮刚「跑太久」的**（issue #692 的 oneshot）。
///
/// ## 判据
///
/// ```text
/// 还活着（!is_terminal） && 订阅了阈值 && 超过阀值 && 还没叫过
/// ```
///
/// 命中就**当场把 `stall_notified` 置 true** —— 这是 oneshot 的全部实现。
/// sweeper 每 1 秒一拍，不置这个标记的话一个跑了 10 分钟的任务
/// 会在之后**每一秒**都命中 ⇒ 一秒一条消息。
///
/// ## ⚠️ 为什么不先 `reconcile`
///
/// `sweep_finished` 已经把全表对过账了（`notify::tick` 里先调它），
/// 这里看到的 `status` 已经是新的。再对一次账等于白花一倍
/// `try_wait` 系统调用的钱，而且会让两个函数对「谁负责对账」变成两份说法。
///
/// ⚠️ 但**不假设调用方一定先调了 `sweep_finished`** —— 这里自己判 `is_terminal`，
/// 已经结束的行不会因为顺序错了而被当成「还在跑」。
///
/// ## ⚠️ 一个需要知道的取舍：标记在锁内，投递在锁外
///
/// `stall_notified` 在**拿到锁的这一刻**就置位了，而真正投递（`fire_stalled`）
/// 在锁外。两者的窗口里如果投递失败（`NOTIFIER` 是 `None`），
/// 这一条告警就**丢了** —— 而且不会重发（标记已经是 true）。
///
/// ⇒ 反过来的方案（先投递再标记）需要一把锁跳两次，中间那一秒里
/// 下一拍会**再命中一次** ⇒ 变成两条。两害相权：
///
/// - 选现在这个：最坏是「没人接的时候丢一条」
/// - 选另一个：最坏是「重复发」⇒ **oneshot 就破了**，而那是这个特性的根本前提
///
/// 生产里 `set_notifier` 在宿主启动时就装好了（且**先装再起 sweeper**，
/// 见 [`super::notify::set_notifier`]），所以这个窗口只存在于探针 / 测试。
/// 丢了也只是一个探针少看一条 —— 而重复发会把 agent 轰死。
pub fn sweep_stalled() -> Vec<Stalled> {
    let mut t = lock();
    let now = std::time::Instant::now();

    let mut stalled = Vec::new();
    for e in t.iter_mut() {
        // 已经结束的永不报 —— 结束有 `finished` 那条路，别抢它的活
        if e.row.status.is_terminal() {
            continue;
        }
        // ⭐ oneshot：叫过就不再叫
        if e.stall_notified {
            continue;
        }
        let Some(threshold) = e.notify_after else {
            continue; // 订阅了「别管我」
        };

        // ⚠️ 用 `started`（单调时钟）算，不用 `started_at` 字符串 ——
        //    墙上时钟被 NTP 调回去会算出负数（`Entry::started` 的注释里写了）
        if now.saturating_duration_since(e.started) < threshold {
            continue;
        }

        // ⭐ 当场标记 —— 在**同一个锁内**，不会跟下一秒的拍竞争
        e.stall_notified = true;
        stalled.push(Stalled::new(&e.row, e.started, threshold));
    }
    stalled
}

fn reconcile_locked(t: &mut [Entry]) -> Vec<Finished> {
    let mut just_finished = Vec::new();
    for e in t.iter_mut() {
        // 已经结束的不用再问内核
        if e.row.status.is_terminal() {
            continue;
        }
        let Some(child) = e.child.as_mut() else {
            continue;
        };

        match child.try_wait() {
            // 还活着
            Ok(None) => {
                e.row.status = ProcessStatus::Running;
            }
            // 自己退了
            Ok(Some(status)) => {
                e.row.status = ProcessStatus::Exited {
                    code: status.code(),
                };
                e.row.ended_at = Some(now_iso());
                // ⚠️ `try_wait` 已经把它回收了 —— child 留着也无害，
                //    但置空能防止将来误调 `wait`（那是 double-wait panic）
                e.child = None;
                just_finished.push(Finished::new(&e.row, e.started));
            }
            // `try_wait` 自己失败（极少见：句柄被关了 / 权限）
            Err(err) => {
                e.row.status = ProcessStatus::Failed {
                    reason: format!("查不到进程状态：{err}"),
                };
                e.row.ended_at = Some(now_iso());
                e.child = None;
                just_finished.push(Finished::new(&e.row, e.started));
            }
        }
    }
    just_finished
}

/// 已结束的行最多保留几条。
///
/// ## 为什么**要保留**（不是结束就删）
///
/// 「它到底怎么结束的」是 agent 和人都想看的信息 —— 结束即删的话，
/// 命令刚跑完 100ms，agent 再去 `get()` 就查无此进程。
///
/// ## 为什么**要有上限**
///
/// 一个长期运行的 legion 会起成千上万个后台命令。不封顶 ⇒ 表无限涨。
///
/// ## 这个数怎么来的
///
/// 100 条 ≈ 一屏能翻完的量，也远小于内存压力（一行几百字节）。
/// 阶段 ③ 接上输出缓冲之后要重新看这个数 —— 那时每条行还挂着输出内存。
const MAX_FINISHED: usize = 100;

/// 表太大时清掉**最老的已结束行**（防止无限增长）。
///
/// ## 判据
///
/// - **活着的永远不清** —— 那是用户/agent 正在用的东西
/// - 只清 `terminal`（已结束）的，且只清到 `MAX_FINISHED` 为止
/// - 从**最老的**开始清（表按登记顺序 push，前面就是老的）
///
/// ⚠️ 阶段 ③（`process_output`）要把「结束但输出还没被读走」的行**排除在外**
/// —— 那才是「一结束就删」真正会丢数据的地方。现在还没有输出通道，所以
/// 只要行还在表里，`stop`/`get` 都能拿到它的状态。
fn reap_locked(t: &mut Vec<Entry>) {
    let finished = t.iter().filter(|e| e.row.status.is_terminal()).count();
    if finished <= MAX_FINISHED {
        return;
    }
    let mut to_drop = finished - MAX_FINISHED;
    t.retain(|e| {
        if to_drop > 0 && e.row.status.is_terminal() {
            to_drop -= 1;
            false
        } else {
            true
        }
    });
}

/// 列出**所有**后台进程的快照（读之前先对账）。
///
/// ## ⚠️ 它给谁用
///
/// - UI：渲染「这个 agent 跑了几个后台任务」
/// - 编排层：诊断
///
/// ⚠️ **不给 agent 的 `process_list` 直接转发** —— agent 看到的应该**只有
/// 自己起的**（`agent` 过滤），否则 t2 能看到 t1 在跑什么。
/// 那一步在**工具层**做（`ProcessListTool`，在 `legion-ides` 的
/// `process_tools.rs`），这里保持中性（这里不认识「谁在问」）。
pub fn list() -> Vec<ProcessRow> {
    let (rows, just_finished) = {
        let mut t = lock();
        let finished = reconcile_locked(&mut t);
        reap_locked(&mut t);
        (
            t.iter().map(|e| e.row.clone()).collect::<Vec<_>>(),
            finished,
        )
    };
    super::notify::fire(just_finished); // ⚠️ 锁外
    rows
}

/// ⭐ **还活着的后台任务 + 它已经跑了多久**（issue #571 的 UI 面板用）。
///
/// ## 为什么它不是 `ProcessRow` 的一个字段
///
/// [`Finished`] 的文档里已经把理由写死了：行是**快照**语义（`get()` / `list()`
/// 返回的也是它），而耗时是**派生值** —— 一个还在跑的行每次都返回不一样的
/// 耗时，同一行两次读到的内容就不一样了，也没法缓存。
///
/// ⇒ 包一层，让「哪部分是事实、哪部分是算出来的」在类型上就分开。
/// 判据：**加字段 = 改契约；加包装 = 加一个新契约，旧的照旧。**
///
/// ## ⚠️ 耗时用 `Entry::started`（单调时钟），**不是** `started_at` 字符串
///
/// `started_at` 是 RFC3339（给人看的）。拿它减当前时间要解析 + 处理时区 +
/// 处理墙上时钟被 NTP 调回去的情况 —— 那时会算出**负数耗时**。
/// `Instant` 不受影响（`Entry::started` 的注释里记着这条）。
///
/// ## ⚠️ `rename_all = "camelCase"` 必须有
///
/// 同 [`ProcessRow`]：「前端契约是 camelCase，Rust 字段是 snake_case」——
/// 少了这行前端拿到的是 `elapsed_secs` 而 TS 声明 `elapsedSecs` ⇒
/// **类型检查全绿、运行值是 `undefined`**。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveProcess {
    /// 行快照（跟 `list()` 给的是同一个东西）
    pub row: ProcessRow,
    /// 从起到现在多少秒（`Instant` 算，秒级就够）
    pub elapsed_secs: u64,
}

/// 列出**还活着**的后台任务（`Starting` / `Running`），按发起先后。
///
/// ## 为什么「只给活的」是一种 API 而不是调用方自己筛
///
/// 已结束的行还会在表里待一会儿（`reap_locked` 按 `MAX_FINISHED` 上限清），
/// 而 UI 拿到一行 `Exited` 却画在「正在跑」的列表里，就是**在说谎**。
/// 让这个函数只返回活的，「哪些该显示」就不必在三个地方各写一次。
///
/// ⚠️ 想要「结束的」用 [`list`]（工具侧还要靠它答「我刚起的那个怎么样了」）。
///
/// ## `agent` 是**过滤参数**，不是身份
///
/// `None` = 全部。这是给 UI 用的（一屏只看当前 agent 的任务），**不改变**
/// [`list`] 那条纪律 —— 那里保持中性，因为「谁在问」由工具层决定。
/// 这里显式传参，所以 core 仍然不认识「谁在问」。
///
/// ## 顺序
///
/// 就是表里的顺序 = **注册顺序**（`id` 自增）。UI 每秒轮询时顺序稳定 ⇒
/// 行不会跳来跳去。⚠️ 别在这里排序（`started_at` 是字符串，排序语义会飘）。
pub fn list_live(agent: Option<&str>) -> Vec<LiveProcess> {
    let (rows, just_finished) = {
        let mut t = lock();
        let finished = reconcile_locked(&mut t);
        reap_locked(&mut t);
        let rows = t
            .iter()
            .filter(|e| !e.row.status.is_terminal())
            .filter(|e| agent.is_none_or(|a| e.row.agent == a))
            .map(|e| LiveProcess {
                row: e.row.clone(),
                elapsed_secs: e.started.elapsed().as_secs(),
            })
            .collect::<Vec<_>>();
        (rows, finished)
    };
    super::notify::fire(just_finished); // ⚠️ 锁外
    rows
}

/// ⭐ **UI 只看尾巴**（issue #571）—— 只要最后一段输出 + 行数。
///
/// ## 和 [`snapshot_output`] 的区别
///
/// | | `snapshot_output` | `tail` |
/// |---|---|---|
/// | 拷贝量 | `aggregated`（**200KB**）+ `tail` | 只 `tail`（≤ 2000 字） |
/// | 用途 | 要看完整日志 | 面板里对一行「展开看一下」 |
///
/// ⚠️ 展开一行时调它，**不要调 `snapshot_output`** —— 后者会把 200KB
/// 一起克隆，乘上「每次展开 × 每个进程」就不是小数了。
///
/// ## `None` = 没这个 id
///
/// ⚠️ 已结束的进程**也能取到**（行还在表里，直到被 reap）——
/// 「已结束就不给看输出」是 UI 的选择（它不显示结束的），
/// 不是这里的选择。工具侧还要靠它取最后那段。
pub fn tail(id: &ProcessId) -> Option<super::output::TailSnapshot> {
    let (snap, just_finished) = {
        let mut t = lock();
        let finished = reconcile_locked(&mut t);
        let snap = t
            .iter()
            .find(|e| &e.row.id == id)
            .map(|e| e.output.tail_snapshot());
        (snap, finished)
    };
    super::notify::fire(just_finished); // ⚠️ 锁外
    snap
}

/// 按 id 拿一行快照。
pub fn get(id: &ProcessId) -> Option<ProcessRow> {
    let (row, just_finished) = {
        let mut t = lock();
        let finished = reconcile_locked(&mut t);
        reap_locked(&mut t);
        (
            t.iter().find(|e| &e.row.id == id).map(|e| e.row.clone()),
            finished,
        )
    };
    super::notify::fire(just_finished); // ⚠️ 锁外
    row
}

/// 现在活着几个（`Starting` / `Running`）。
///
/// ⚠️ 这个数是**表的一个查询结果**，不是独立维护的计数器 ——
/// 独立计数器会和表漂（忘了减就是永久偏高）。
pub fn count() -> usize {
    list().iter().filter(|r| !r.status.is_terminal()).count()
}

/// **主动停掉**一个后台进程（kill 整棵树 + wait）。
///
/// ## 返回
///
/// - `Some(行)`：停掉了（行的 status 已经是 `Killed`）
/// - `None`：这个 id 不存在（已经清掉了 / 从来没登记过）
///
/// ## ⚠️ 杀的是**整棵树**，不是直接子进程
///
/// `ProcessGroup::kill` 在 unix 上是 `killpg(-pid)`、Windows 上是
/// Job Object 的 `KILL_ON_JOB_CLOSE`。只杀直接子进程的话，
/// `sh -c 'sleep 300 &'` 里的 `sleep` 会变成孤儿继续跑。
///
/// 这正是 `fs_tools.rs` 里那段长注释记的账（`kill_on_drop` 只杀掉 `sh`，
/// `sleep` 留下来）。
///
/// ## ⚠️ 必须 `wait`，否则变僵尸
pub fn stop(id: &ProcessId) -> Option<ProcessRow> {
    let mut t = lock();

    let idx = t.iter().position(|e| &e.row.id == id)?;

    // ① 先杀（此刻 child 还活着，护栏有效）
    //
    // ⚠️ 用 `kill_tree_or_child` 而不是裸 `group.kill()`（#874）：
    //    后者在没有护栏时是**纯 no-op**，于是这里会「等 3 秒 → 放弃
    //    → 标 Killed → child=None」—— 连壳都没杀，UI 却说已停止，
    //    而且句柄丢掉之后**再也碰不到那个进程**（reap_locked 只要终态行）。
    let whole_tree = {
        // 拆开借：`group` 要 `&`、`child` 要 `&mut`，同一个 `t[idx]` 的两个字段
        let Entry { group, child, .. } = &mut t[idx];
        match child.as_mut() {
            Some(c) => group.kill_tree_or_child(c),
            None => {
                // 没有 child 句柄（早先被 `take` 过）：只能靠护栏本身。
                // 没护栏时这里确实是「杀不掉」—— 下面那条日志会说。
                let ok = group.is_supported();
                group.kill();
                ok
            }
        }
    };
    if !whole_tree {
        eprintln!(
            "⚠️ processes::stop —— {} 没有整树回收护栏（Job/pgid 没挂上），\
             只杀了直接子进程；它派生的孙进程可能还活着（#874）",
            id
        );
    }

    // ② 再 wait 回收 —— 给一个上限，别无限等
    //
    // ⚠️ 只等 3 秒：SIGKILL 生效是毫秒级的。等太久说明有别的问题
    //    （比如 kill 根本没生效），而这里卡住会拖死整个调用。
    if let Some(child) = t[idx].child.as_mut() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        eprintln!(
                            "⚠️ processes::stop —— {} 杀了 3 秒还没退，放弃等待（进程可能还在）",
                            id
                        );
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
    }

    // ③ 更新状态
    //
    // ⚠️ 已经结束了的**不改写成 `Killed`** —— 它怎么结束的是**事实**。
    //    agent 停一个早就退出的任务，该看到「它当时是 Exited(code 1)」，
    //    而不是被我们这次 kill 篡改成「你杀的」。篡改审计信息不该顺手做。
    if !t[idx].row.status.is_terminal() {
        t[idx].row.status = ProcessStatus::Killed;
        t[idx].row.ended_at = Some(now_iso());
    }
    t[idx].child = None;

    let finished = Finished::new(&t[idx].row, t[idx].started);
    let row = t[idx].row.clone();

    // ⚠️ **不从表里删**（阶段 ④ 改的；之前是 `t.remove(idx)`）
    //
    // 停掉之后 agent 往往还想读最后那段输出：「我停了它，但它到底报错了吗？」
    // 删掉 = 输出缓冲跟着一起走，而且**不报错** —— 又一个静默丢数据。
    //
    // 表有 `MAX_FINISHED` 上限（`reap_locked`），终态行会自己清掉，
    // 而且这跟「进程自己退出」那条路的处理**终于一致了**（那条一直是保留的）。
    drop(t); // ⚠️ 投递前放锁
    super::notify::fire(vec![finished]);
    Some(row)
}

/// **退出时全停** —— 宿主在 quit 流程里调**一次**。
///
/// ## 返回
///
/// 停掉了几个。
///
/// ## ⚠️ 重复调用安全
///
/// 表空了就是 0。宿主可能在 Cmd+Q / SIGTERM / panic hook 里各调一次。
///
/// ## ⚠️ 这里**不能**只 `drop` child
///
/// 那样内核里的进程还活着（只是我们不要句柄了）⇒ 就是孤儿。
/// 必须显式 kill 整组。
pub fn close_all() -> usize {
    let drained: Vec<Entry> = {
        let mut t = lock();
        std::mem::take(&mut *t)
    };

    let n = drained.len();
    let mut no_guard = 0usize;
    for mut e in drained {
        // ⚠️ 同 `stop()`：裸 `group.kill()` 在无护栏时是 no-op（#874）。
        //    退出流程里没人能看到返回值，所以这里**汇总**成一条日志。
        let whole_tree = {
            let Entry { group, child, .. } = &mut e;
            match child.as_mut() {
                Some(c) => group.kill_tree_or_child(c),
                None => {
                    let ok = group.is_supported();
                    group.kill();
                    ok
                }
            }
        };
        if !whole_tree {
            no_guard += 1;
        }
        // ⚠️ 给一点时间让 SIGKILL 生效并回收
        //
        // 这里**不用** `stop()` 那套 3 秒轮询：退出流程里宁可快，
        // 而且 `ProcessGroup`（Windows Job）已经保证内核会替我们收尸。
        // unix 上没 wait 可能留僵尸 —— 但进程马上就退了，僵尸跟着消失。
        if let Some(child) = e.child.as_mut() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Err(_) => break,
                }
            }
        }
    }
    if no_guard > 0 {
        eprintln!(
            "⚠️ processes::close_all —— {}/{} 个后台任务没有整树回收护栏，\
             只杀了直接子进程（#874）",
            no_guard, n
        );
    }
    n
}

/// 测试用：清空表（**只在测试里用** —— 生产没有「忘掉所有进程」这个语义）。
#[cfg(test)]
pub(crate) fn reset_for_test() {
    let mut t = lock();
    t.clear();
}

#[cfg(test)]
mod short_name_tests {
    use super::short_name;

    #[test]
    fn takes_first_line_and_trims() {
        assert_eq!(short_name("npm run dev\n--watch"), "npm run dev");
        assert_eq!(short_name("  git status  "), "git status");
    }

    #[test]
    fn empty_command_gets_a_placeholder() {
        assert_eq!(short_name(""), "（空命令）");
        assert_eq!(short_name("   "), "（空命令）");
        assert_eq!(short_name("\n\n"), "（空命令）");
    }

    #[test]
    fn truncates_long_input_with_ellipsis() {
        let long = "a".repeat(100);
        let got = short_name(&long);
        // 60 个 a + 一个省略号
        assert_eq!(got.chars().count(), 61);
        assert!(got.ends_with('…'));
    }

    /// ⚠️ 按**字符**截断，不是按字节 —— 否则中文命令会被切成乱码。
    #[test]
    fn truncates_by_chars_not_bytes() {
        let long = "中".repeat(100); // 每个字 3 字节 = 300 字节
        let got = short_name(&long);
        assert_eq!(got.chars().count(), 61, "应该是 60 个字 + 省略号");
        assert!(got.ends_with('…'));
        // 没切碎：全是合法 UTF-8 的「中」
        assert!(got.trim_end_matches('…').chars().all(|c| c == '中'));
    }

    /// 刚好 60 个字符不加省略号（边界）。
    #[test]
    fn exactly_max_chars_has_no_ellipsis() {
        let exactly = "a".repeat(60);
        assert!(!short_name(&exactly).ends_with('…'));
    }
}

#[cfg(test)]
mod short_title_tests {
    use super::short_title;

    /// 没填 ⇒ `None`，**不是空串**。
    ///
    /// ⚠️ 这条是给 UI 兜底的：前端判的是 `title === null` 才说「未说明用途」。
    /// 要是这里把空白收敛成 `Some("")`，界面就会显示一个空标题 —— 比不显示更糟。
    #[test]
    fn absent_or_blank_becomes_none() {
        assert_eq!(short_title(None), None);
        assert_eq!(short_title(Some(String::new())), None);
        assert_eq!(short_title(Some("  \t\n ".to_string())), None);
    }

    /// 一句话人话原样留下；多行只取首行（跟 `name` 同一条纪律）。
    #[test]
    fn keeps_first_line() {
        assert_eq!(
            short_title(Some("等 cicd 结果".to_string())).as_deref(),
            Some("等 cicd 结果")
        );
        assert_eq!(
            short_title(Some("等 CI\n第二行不该被看到".to_string())).as_deref(),
            Some("等 CI")
        );
    }

    /// ⚠️ 按**字符**截断（中文一个字算一个），否则会切出乱码。
    #[test]
    fn truncates_by_chars_not_bytes() {
        let got = short_title(Some("中".repeat(100))).expect("有值");
        assert_eq!(got.chars().count(), 61, "应该是 60 个字 + 省略号");
        assert!(got.ends_with('…'));
        assert!(got.trim_end_matches('…').chars().all(|c| c == '中'));
    }

    /// 刚好 60 个字符不加省略号（边界，跟 `short_name` 一致）。
    #[test]
    fn exactly_max_chars_has_no_ellipsis() {
        let got = short_title(Some("a".repeat(60))).expect("有值");
        assert_eq!(got.chars().count(), 60);
        assert!(!got.ends_with('…'));
    }
}
