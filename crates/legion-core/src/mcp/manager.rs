//! **MCP manager** —— 启动器 + 注册表（2026-10-16 煊定的形状）。
//!
//! ## 它干什么（三件，不多不少）
//!
//! > 「MCP manager 其实就是一个**启动器**，它启动 MCP server 进子进程，
//! >  然后 **hold 住那个进程**……它唯一干的事情就是**知道有哪些 MCP server 进程
//! >  和它们的连接配置，然后注册给 agent**。」
//!
//! | # | 干什么 | 在哪 |
//! |---|---|---|
//! | ① | **启动** server 进子进程 | [`McpManager::start`] |
//! | ② | **hold 住**（进程 + 连接活着） | [`Running`] 持有 `McpClient`（其 `Drop` 收进程） |
//! | ③ | **注册给 agent** | [`McpManager::mount`] → `WorkbenchMount` → `AgentSpec.workbenches` |
//!
//! ⚠️ **它不是**「Rust 里写个 server 类、内存里跑」—— 协议是跟**真进程**说的。
//!
//! ## ⭐ 它跟平台工具集的关系：**两列，一个汇合点**
//!
//! ```text
//! McpManager.mount(id) ──▶ WorkbenchMount ─┐
//!                                           ├─▶ AgentSpec
//! PlatformToolset.tools() ──▶ ToolDescriptor ┘   （两列并列）
//! ```
//!
//! ⚠️ 这图**必须标 `text`** —— 不标的话 Rust 会当 doctest 编译它（踩过）。
//!
//! ⇒ **来源不同**（第三方 vs 平台自己），**在 agent 眼里形状一样**（都是工具）。
//! 别合并成一列 —— **来源是信息**（授权表只管工作台那一列，D14）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::client::McpClient;
use super::transport::STDIO_CALL_TIMEOUT;
use crate::domain::agent::WorkbenchMount;
use crate::domain::mcp::{
    AuthChallenge, McpError, McpServerConfig, McpServerStatus, ServerCapability, UiResource,
};

/// 注册表里的一个条目 —— **配置 + 状态 + （起了的话）连接**。
struct Entry {
    config: McpServerConfig,
    status: McpServerStatus,
    /// 起着才有 —— **它就是"hold 住那个进程"本身**（`McpClient` → `Transport` → `Child`）。
    ///
    /// # ⚠️ 为什么是 `Arc<Mutex<McpClient>>` 而不是裸 `McpClient`（#812，2026-11-22）
    ///
    /// 裸的只能通过 `&mut McpManager` 拿 ⇒ **调用方必须握着整把 manager 锁**，
    /// 而 `tools/call` 是一次真网络/真管道往返（HTTP 与 stdio 都是最长
    /// `HTTP_TIMEOUT_GLOBAL` / 120s，`STDIO_CALL_TIMEOUT` 直接取同一个值，见 #857）。
    /// 于是一个 server 不吭声 ⇒ **全平台**的 MCP 操作全排在这一把锁后面。
    ///
    /// 换成 per-server 的 `Arc<Mutex<…>>` 之后，`tools/call` 期间只锁**这一个 server**，
    /// 别的 server 的调用、`list`、HUD 态势都照常跑（见 [`ServerHandle`]）。
    ///
    /// ⚠️ 代价（如实记）：`shutdown` 不再能只靠 `Drop ⇒ 收进程` ——
    /// Arc 还被某个正在跑的调用持有时，进程要等那个调用结束才收。
    /// 所以 [`McpManager::shutdown`] 里显式杀进程组，见那里的注释。
    client: Option<Arc<Mutex<McpClient>>>,
    /// 这个 server 的进程组 —— **只为「不拿 `client` 锁也能收进程」存在**。
    ///
    /// 原来是靠 `shutdown` 里 `entry.client = None` 的 Drop 收的（一条规则，好）。
    /// 现在 `client` 是 `Arc`：还有调用在用时，Drop 要等到最后一个持有者放手 ——
    /// 而「用户点了停 / 用户把它删了」不该等一次长达 120s 的调用
    /// （HTTP 与 stdio 同值，见 #857）。
    ///
    /// `ProcessGroup` 本身是 `Clone` + `kill()` 幂等（多个 clone 杀的是同一个）
    /// 所以这里存一份、`shutdown` 里直接 `kill()`，**不需要去锁 `client`**。
    group: Option<crate::spawn::ProcessGroup>,
    /// ⭐ **现在有几个调用压在这个 server 上**（#858）—— 见 [`InFlightLog`]。
    ///
    /// ⚠️ 它**不在** `status` 里，也**不该**在：一个慢调用不是「失败」。
    /// 把「慢」标成 `Failed` 是用**假状态换掉静默**，比现状更糟
    /// （实测：同一个 OCR 调用一次 50s 报错、复测 7.8s 成功）。
    in_flight: Arc<Mutex<InFlightLog>>,
    /// ⭐ **连续几次调用以超时收场**（#960）—— 见 [`TimeoutLog`]。
    ///
    /// ⚠️ 跟 `in_flight` 一样**不在** `status` 里：超时说明「这次没等到」，
    /// 不说明「它坏了」。把超时标成 `Failed` 会让一个正在干活（只是慢）的 server
    /// 看起来死了，下一步就会有人去重启它 —— 而重启有状态的 server = 清库。
    timeouts: Arc<Mutex<TimeoutLog>>,
}

/// 一个 server 上「有几个调用压着、最老那个多久了」—— **看得到的执行中状态**。
///
/// # 为什么需要它（#858）
///
/// `tools/call` 最长 120s（`STDIO_CALL_TIMEOUT`，见 #857）。但这个上限**不杀进程**
/// ⇒ 一个僵死的 server 会每次调用都耗满 120s、连着耗下去。卡住之后现状是：
///
/// | 出口 | 显示 | 依据 |
/// |---|---|---|
/// | `list` | 照常 2ms 返回 | 只读 `Entry.status`，不碰 `client` |
/// | `status` | 照常 `Ready` | 调用不改变状态（对的，慢 ≠ 坏）|
/// | `tools` | 照常有数 | 同上 |
///
/// ⇒ agent 只看到「调不动」，人只看到界面一片绿。**降级 ≠ 修好。**
///
/// ⚠️ 所以这里报的是**事实**（几个、多久），不是判断（卡没卡）。
/// 阈值会腐烂，事实不会；判断留给读的人（agent 拿 `oldest_ms` 自己看）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InFlight {
    /// 压在这个连接上的往返数 —— **正在跑的 + 排队等连接锁的**。
    ///
    /// ⚠️ 排队那些也算：`client` 是 `Mutex`，一个卡住的调用会让后面的全排着。
    /// 只报「正在跑的那个」会把「5 个调用堆住了」显示成「1 个」。
    pub calls: usize,
    /// 最老那个从**发起到现在**多久。
    ///
    /// ⚠️ 是**读的时候现算**的（`Instant::now() - started`），不是写的时候记下来的 ——
    /// 记死了就永远停在第一次的值上，那个数字不再涨，等于没报。
    pub oldest: Duration,
}

/// 「在飞」登记簿 —— 进一次调用登记，`Drop` 时注销。
///
/// # ⚠️ 为什么用 token 而不是计数器
///
/// 计数器 +1/-1 在 panic 时会**少减一次**，于是那个 server 永远显示「1 个调用在飞」
/// —— 一个**永不清除的假状态**，比不报更糟（人会去找一个已经不存在的卡住）。
///
/// token + `HashMap` 的写法让「谁是那个还没注销的」在数据上可查，
/// 注销走 `Drop` ⇒ **panic 展开也会执行**。
#[derive(Default)]
struct InFlightLog {
    next: AtomicU64,
    live: HashMap<u64, Instant>,
}

impl InFlightLog {
    /// 登记一次调用，返回的 guard **Drop 时自动注销**。
    fn enter(this: &Arc<Mutex<InFlightLog>>) -> InFlightGuard {
        let token = {
            let mut log = this.lock().unwrap_or_else(|e| e.into_inner());
            let token = log.next.fetch_add(1, Ordering::Relaxed);
            log.live.insert(token, Instant::now());
            token
        };
        InFlightGuard {
            log: Arc::clone(this),
            token,
        }
    }

    fn snapshot(&self) -> Option<InFlight> {
        let now = Instant::now();
        // ⚠️ `saturating_duration_since`：`Instant` 单调，正常不会倒流，
        //    但真倒流时**不能 panic** —— 观测手段不该把被观测的东西弄崩。
        let oldest = self
            .live
            .values()
            .map(|t| now.saturating_duration_since(*t))
            .max()?;
        Some(InFlight {
            calls: self.live.len(),
            oldest,
        })
    }
}

/// 「在飞」登记令牌 —— **`Drop` 时注销**（含 panic 展开）。
///
/// ⚠️ 不要把它写成 `let _ = ...`：那样会**立刻 drop**，登记当场失效。
/// 要绑名（`_ticket` 也行），让它活到调用结束。
struct InFlightGuard {
    log: Arc<Mutex<InFlightLog>>,
    token: u64,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        // ⚠️ 锁中毒也要注销（`into_inner`）—— 别人 panic 过，
        //    不该让**这一条**永远留在「在飞」里。
        let mut log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        log.live.remove(&self.token);
    }
}

/// 一个 server 上「**连续几次调用都以超时收场**、最近一次是什么时候」（#960）。
///
/// # 为什么是「连续」而不是「累计」
///
/// 累计会把一个偶发慢的 server（比如每次都赶上一批大文件）永久标成可疑，
/// 而且**永远降不下来**。连续 = 只要有一次调用**有结果**（成功，或非超时的错），
/// 计数就归零 —— 那正是「它还活着并且在干活」的证据。
///
/// ⚠️ 但「连续超时 N 次」**不等于**它僵死了：一个真跑 180s 的 OCR 工具
/// （#832）也会连续超时。所以这里只报事实，**不设「N 次判死」的阈值** ——
/// 阈值会腐烂，而「该不该重启」得看着实际业务判断（重启有状态 server = 清库）。
pub struct TimeoutStreak {
    /// 连续多少次调用以超时收场（≥ 1）。
    pub count: u32,
    /// 最近一次超时距现在多久。
    ///
    /// ⚠️ 跟 `InFlight::oldest` 一样是**读的时候现算**的 —— 记死了就永远停在
    /// 第一次的值上，那个数字不再涨，等于没报。
    pub since_last: Duration,
}

impl std::fmt::Debug for TimeoutStreak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimeoutStreak")
            .field("count", &self.count)
            .field("since_last", &self.since_last)
            .finish()
    }
}

impl PartialEq for TimeoutStreak {
    fn eq(&self, other: &Self) -> bool {
        self.count == other.count
    }
}
impl Eq for TimeoutStreak {}

/// 「连续超时」计数器 —— 每次 `tools/call` 结束记一次结果。
///
/// ⚠️ 跟 `InFlightLog` 是**两条独立的轴**：那个是「正在飞」，这个是「已经掉下来了
/// 几次」。两者也都不在 `status` 里 —— 跑着的 server 超时（慢）不是 `Failed`（坏）。
#[derive(Default)]
struct TimeoutLog {
    streak: u32,
    last: Option<Instant>,
}

impl TimeoutLog {
    /// 记一次调用的**结果**（加锁入口 —— 跟 `InFlightLog::enter` 同形）。
    ///
    /// | 结果 | 对计数的影响 |
    /// |---|---|
    /// | 超时（`McpError::Timeout`）| +1，记下时刻 |
    /// | 成功 | 归零 |
    /// | 非超时的错（协议错 / 进程退了…）| 归零 |
    ///
    /// ⚠️ 非超时的错也归零：「连续**超时**」应该逐字成立。一个已经变成
    ///    `Handshake`（进程退了）的 server 走的是收尸/重启那条路
    ///    （`decide_after_failure`）；把它也算进来会让这个数字同时说两件事。
    ///
    /// ⚠️ 锁中毒用 `into_inner` 拿回来继续记 —— 观测手段不该把被观测的东西弄崩。
    ///
    /// # 为什么返回 `u32`（#1005）
    ///
    /// 记完之后的连续次数，就是「这次超时是第几次」—— 超时那一刻，全世界只有
    /// 这一层知道它。返回值让调用方能把那个数字写进**用户/agent 读到的那句错误**里；
    /// 返回 `()` 的话它只活在一个私有 struct 里，错误消息就只能干吼一句「超时了」。
    ///
    /// `0` = 这次不是超时（计数已归零）。
    fn record(this: &Arc<Mutex<TimeoutLog>>, outcome: &Result<Value, McpError>) -> u32 {
        let mut log = this.lock().unwrap_or_else(|e| e.into_inner());
        match outcome {
            Err(e) if e.is_timeout() => {
                log.streak = log.streak.saturating_add(1);
                log.last = Some(Instant::now());
                log.streak
            }
            _ => {
                log.streak = 0;
                log.last = None;
                0
            }
        }
    }

    /// `None` = 没有连续超时（0 次）。
    fn snapshot(&self) -> Option<TimeoutStreak> {
        if self.streak == 0 {
            return None;
        }
        // 有 streak 时 `last` 一定被写过；真没有也不猜，报 0。
        let since_last = self
            .last
            .map(|t| Instant::now().saturating_duration_since(t))
            .unwrap_or_default();
        Some(TimeoutStreak {
            count: self.streak,
            since_last,
        })
    }
}

/// ⭐ **MCP manager** —— 平台侧的"启动器 + 注册表"。
///
/// ⚠️ 用 `&mut self`（不是内部可变 + `Sync`）—— 骨架期**不加并发假设**。
/// 将来要并发（多个 agent 同时调工具）再谈锁，那时是加实现，不是改契约。
#[derive(Default)]
pub struct McpManager {
    servers: HashMap<String, Entry>,
}

impl McpManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// **登记**一个 server 的配置（不启动）。
    ///
    /// 判据：**配置与启动分开** —— "有哪些 server"是人的事（写配置），
    /// "起没起"是运行时的事。合成一步的话，改配置会意外重启进程。
    ///
    /// ⚠️ **重名报错**（不静默覆盖 —— D14 的防呆）。
    pub fn register(&mut self, config: McpServerConfig) -> Result<(), McpError> {
        if self.servers.contains_key(&config.id) {
            return Err(McpError::Protocol(format!("server id 重了：{}", config.id)));
        }
        self.servers.insert(
            config.id.clone(),
            Entry {
                config,
                status: McpServerStatus::Stopped,
                client: None,
                group: None,
                // ⚠️ 每个 server 一份：**不共用**才不会把 A 的调用算到 B 头上
                in_flight: Arc::new(Mutex::new(InFlightLog::default())),
                timeouts: Arc::new(Mutex::new(TimeoutLog::default())),
            },
        );
        Ok(())
    }

    /// ① **启动** —— spawn（stdio）/ 建通道（http），然后握手拉能力面。
    ///
    /// 成功后状态变 [`McpServerStatus::Ready`]（带着工具 + 资源）。
    /// 失败**不 panic** —— 状态变 `Failed`（因为"这个 server 起不来"是**正常情况**，
    /// 一个坏的 server 不该让整个平台起不来）。
    pub fn start(&mut self, id: &str) -> Result<(), McpError> {
        // ⭐⭐ **已经是 Ready 就直接返回，绝不重建**（2026-11-02 修）
        //
        // ## 这个 bug 长什么样（实测）
        //
        // 秒表是有状态的 server（一个进程内 `HashMap<watch_id, Stopwatch>`）。
        // 每次切 agent，工作台会重新挂载 → `connectServer()` → `startMcpServer`
        // ⇒ 没这行的话，**每次切 agent 都造一个全新的空 server**：
        //
        // ```text
        // t1 开表      → 实例 A   ← 表在这儿
        // 切到 t2      → 实例 B   ← A 变孤儿（进程里还活着，manager 不再持有）
        // 切回 t1      → 实例 C
        // t1: "我的表没了"        ← C 里当然没有 A 的表
        // ```
        //
        // 表现为「表自己消失」，而且**不报错** —— 最难查的一类。
        //
        // ## 语义判据
        //
        // **`start` 是「确保它起来」，不是「重建」。** 两个动作不该共用一个函数：
        //
        // | 意图 | 语义 |
        // |---|---|
        // | 我想用它 | `start` —— 起来了就别动（幂等）|
        // | 它坏了 / 配置改了 | `restart` —— 显式重建（**还没实现，别混进来**）|
        //
        // ⚠️ **对有状态的 server，这条不是优化，是正确性** ——
        // 不幂等就意味着「任何重新挂载都等于清库」。
        //
        // ⚠️ `Failed` 状态**不**短路（要允许重试）；只有 `Ready` 才幂等。
        //
        // ① 幂等短路 + **取一份配置**（借用在这一层结束）
        let cfg = {
            let entry = self
                .servers
                .get(id)
                .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
            if matches!(entry.status, McpServerStatus::Ready(_)) {
                return Ok(());
            }
            entry.config.clone()
        };

        // ② 连接（`connect_one` **不碰 manager**，最长卡 CONNECT_TIMEOUT_SECS）
        let connected = connect_one(&cfg);

        // ③ 收编
        self.adopt(id, connected)
    }

    /// ⚠️ **只给测试用**：跟 [`Self::start`] 一样，但把 stdio 的一次调用预算
    /// 换成 `budget`（生产路径恒为 [`STDIO_CALL_TIMEOUT`] = 120s）。
    ///
    /// 存在的理由：「连续 3 次调用都以超时收场」用真预算验，一条测试得跑 6 分钟，
    /// 而且 CI 上还得赌机器不抖 —— 那种测试不会有人跑，等于没有。
    ///
    /// # ⚠️⚠️ 这个 budget **也是握手（`initialize`）的读预算**
    ///
    /// 它一路传到 transport 的 `call_timeout`，而握手本身就是一次
    /// `request("initialize")` ⇒ **budget 比子进程冷启动还短时，「起 server」这一步
    /// 会报超时**，症状跟「server 不吭声」一模一样（同一个 `McpError::Timeout`）。
    ///
    /// 2026-11-27 实测（windows CI 真红，`65 passed; 2 failed`）：四处调用点传
    /// `400ms`，两个 `cargo test` job 在同一台 runner 重叠跑时 python 冷启动超过 400ms
    /// ⇒ panic 在 `.expect("探针起不来 / 握手超时")` 上，而**不是**在 `hang` 那条调用上。
    ///
    /// ⇒ **别传毫秒级**。要短就短到「够冷启动」，用秒级（现有用例统一 2500ms）。
    /// 这是一处真实的两职合一：账面上的「调用预算」实际还管握手；要拆成两个参数，
    /// 得让 `connect` 走一份独立的读预算（`Transport` 目前只有一个 `call_timeout`）。
    #[doc(hidden)]
    pub fn start_with_call_budget(&mut self, id: &str, budget: Duration) -> Result<(), McpError> {
        // 幂等短路跟 `start` 完全一样（Ready 就不重建 —— 有状态 server 重建 = 清库）
        let cfg = {
            let entry = self
                .servers
                .get(id)
                .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
            if matches!(entry.status, McpServerStatus::Ready(_)) {
                return Ok(());
            }
            entry.config.clone()
        };
        let connected = connect_one_with_budget(&cfg, budget);
        self.adopt(id, connected)
    }

    /// ⭐ **把「已经拿到的连接结果」收编进注册表**（issue #464）。
    ///
    /// # 为什么把 `start` 拆成「连接」和「收编」两步
    ///
    /// `start(&mut self)` 要 `&mut self` ⇒ **调用方一定握着锁**。
    /// 而连接是最慢的一步（spawn + 握手，实测上限 30 秒）。
    /// 把两步缩在一个方法里 = 「握锁 30 秒」—— 期间**所有**读 manager
    /// 的操作（`list` / HUD 态势 / 别的 agent 的 attach）全排在这把锁后面。
    ///
    /// ⇒ 正确形态是 [`start_all`] 那个三段式：
    ///
    /// ```text
    /// ① 短锁：register / 取配置
    /// ② 锁外：connect_one        ← 慢的那一步在这里
    /// ③ 短锁：adopt              ← 极短
    /// ```
    ///
    /// ⚠️ `start()` 保留不动（它是「确保起来」的便捷形态，内部也走 adopt），
    ///    但**任何可能卡 30 秒的调用点（如 install）都该自己拆成三步**。
    ///
    /// # 找不到这个 id 怎么办
    /// 返回 `NoSuchServer` —— 锁外连接期间它可能被 `unregister` 掉了
    /// （比如用户同时点了 remove）。编个成功或静默忽略都不行：那会让调用方
    /// 以为「装好了」，而注册表里根本没有它。
    pub fn adopt(
        &mut self,
        id: &str,
        connected: Result<(McpClient, ServerCapability), McpError>,
    ) -> Result<(), McpError> {
        let entry = self
            .servers
            .get_mut(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
        match connected {
            Ok((client, cap)) => {
                // ⚠️ 先取 `group` 再包 `Arc` —— 包进去之后拿 `&client` 就得先锁了
                entry.group = client.group();
                entry.status = McpServerStatus::Ready(cap);
                entry.client = Some(Arc::new(Mutex::new(client)));
                // ⭐ **新连接 = 新开始**：把「连续超时」归零（#1005）。
                //
                // 不清的话，`restart` 之后 agent 去看 `list` 会读到「连续 5 次超时」——
                // 那是**上一个**进程的事，它已经不在了。agent 刚做完自救却得到
                // 一句「还是 5 次」，会以为重启没用（而它其实成功了）。
                //
                // ⚠️ 只在 `Ok` 这条清：`Err` 那条（没起来）**保留**计数是对的 ——
                //    那说明问题还在，把证据抹掉才是错的。
                *entry.timeouts.lock().unwrap_or_else(|e| e.into_inner()) = TimeoutLog::default();
                Ok(())
            }
            Err(e) => {
                entry.group = None;
                // ⚠️ **先抽 `auth` 再 move `e`** —— `e.to_string()` 会借它。
                //
                // ⭐ 这一行就是 #1058 那个洞的补丁：只写 `why` 的话，
                //    Sentry 那类「`initialize` 就回 401」的 server 会永远停在
                //    一句人话里，界面上的「连接」按钮结构上不可能出现。
                entry.status = McpServerStatus::Failed {
                    why: e.to_string(),
                    auth: AuthChallenge::from_error(&e),
                };
                Err(e)
            }
        }
    }

    /// 列出注册表（id + 配置 + 状态）—— 管理界面 / agent 都用它。
    pub fn list(&self) -> Vec<(&str, &McpServerConfig, &McpServerStatus)> {
        let mut v: Vec<_> = self
            .servers
            .values()
            .map(|e| (e.config.id.as_str(), &e.config, &e.status))
            .collect();
        v.sort_by_key(|(id, _, _)| *id); // 稳定顺序（免得 UI 每帧跳）
        v
    }

    pub fn status(&self, id: &str) -> Option<&McpServerStatus> {
        self.servers.get(id).map(|e| &e.status)
    }

    /// ⭐ **这个 server 现在有几个调用压着、最老那个多久了**（#858）。
    ///
    /// | 返回 | 含义 |
    /// |---|---|
    /// | `Some(f)` | 有 `f.calls` 个，最老那个已经 `f.oldest` |
    /// | `None` | **两种成因**：没有调用在飞 / **压根没有这个 id** |
    ///
    /// ⚠️ 这两个 `None` 长得一样，**别用它判断「这个 server 在不在」**
    ///    （要问存在性用 [`Self::config_of`] / [`Self::status`]）。
    ///    这里能容忍这个合并是因为**唯一的调用方**是 `list` —— 它遍历的
    ///    本来就是注册表里已有的条目，问不到「不存在」那一支。
    ///    换调用方之前先想清楚：`None` 到底意味着哪一种。
    ///
    /// ⚠️ 跟 `status()` 是**两条独立的轴**，别合并：
    ///
    /// | 轴 | 回答 | 什么时候变 |
    /// |---|---|---|
    /// | `status` | 「它连得上吗」 | 起 / 挂 |
    /// | `in_flight` | 「此刻有没有东西压着它」 | **每次调用**（进出各一次）|
    ///
    /// 一个 `Ready` 的 server 完全可以有调用在飞 —— 那是正常。它卡住时
    /// `status` **照样** `Ready`，**这正是当初看不出问题的原因**。
    pub fn in_flight_of(&self, id: &str) -> Option<InFlight> {
        self.servers.get(id).and_then(|e| {
            e.in_flight
                .lock()
                .unwrap_or_else(|x| x.into_inner())
                .snapshot()
        })
    }

    /// ⭐ **这个 server 连续几次调用都以超时收场、最近一次多久之前**（#960）。
    ///
    /// | 返回 | 含义 |
    /// |---|---|
    /// | `Some(t)` | 连续 `t.count` 次超时，最近一次在 `t.since_last` 之前 |
    /// | `None` | **两种成因**：没有连续超时（最近一次调用有结果）/ **压根没这个 id** |
    ///
    /// ⚠️ 跟 `in_flight_of` 同一个坑：两个 `None` 长得一样，**别拿它判存在性**。
    ///    现在唯一的调用方是 `list`，它遍历的本来就是注册表里已有的条目。
    ///
    /// ⚠️ 跟 `status` 是独立的轴：一个 `Ready` 的 server 可以连续超时（它在干活，
    ///    只是每次都没在预算内回包）。把它折进 `status` 就是用假状态换静默。
    pub fn timeouts_of(&self, id: &str) -> Option<TimeoutStreak> {
        self.servers.get(id).and_then(|e| {
            e.timeouts
                .lock()
                .unwrap_or_else(|x| x.into_inner())
                .snapshot()
        })
    }

    /// 这个 server 在配置里**启用了吗**（`None` = 压根没注册）。
    ///
    /// ⚠️ `attach` 必须查它 —— 否则 agent 一 attach，`start` 就把一个
    /// **人明确关掉的** server 拉起来了 ⇒ enable/disable 形同虚设。
    pub fn is_enabled(&self, id: &str) -> Option<bool> {
        self.servers.get(id).map(|e| e.config.enabled)
    }

    /// 拿一份配置的副本（不在注册表里 ⇒ `None`）。
    ///
    /// ⚠️ 存在的意义：**锁外连接**要先把配置拷出来（`connect_one(&cfg)`）。
    /// 短锁里把值拷走，锁外慢慢连 —— 这是 `start_all` / `install` 那个三段式的前提。
    pub fn config_of(&self, id: &str) -> Option<&McpServerConfig> {
        self.servers.get(id).map(|e| &e.config)
    }

    /// ⭐ **这个 server 是谁的**。
    ///
    /// 返回值：
    ///
    /// | 返回 | 含义 |
    /// |---|---|
    /// | `None` | **压根没注册**这个 id |
    /// | `Some(None)` | 注册了，而且是**公共**（客厅） |
    /// | `Some(Some("t1"))` | 是 t1 的私人 server |
    ///
    /// ## ⚠️ 为什么要单独一个方法，而不是让调用方自己 `list()` 里找
    ///
    /// `attach` 的校验必须在**拿 manager 锁的那一刻**做，而且要在
    /// `start()` **之前** —— 否则会先起一个进程再报错，留下一个白起的子进程
    /// （`start` 是有副作用的）。单独一个方法就能嵌在那个锁作用域里，
    /// 既不用绑一个 `Vec`，也不会跟 `list()` 的排序走。
    ///
    /// ## 跟 `is_enabled` 是**同一个形状**的两条轴
    ///
    /// | 方法 | 轴 | 返回 |
    /// |---|---|---|
    /// | `is_enabled` | 进程层（人的开关） | `Some(false)` = 人关掉了 |
    /// | `owner_of` | 归属层（谁装的） | `Some(None)` = 公共；`Some(Some(x))` = x 的 |
    ///
    /// ⚠️ **两层 `Option` 不是写错了**，它们回答不同的问题：
    /// - 外层：**有没有这个 server**（否则拿不到配置，不能说「你是对的主人」）
    /// - 内层：**它是不是公共的**
    ///
    /// 把它们压成一层（比如「没有 owner 就返回自己的名字」）就把「不存在」
    /// 和「公共」混了 —— 而这两个的处理方式完全相反（前者报错，后者放行）。
    pub fn owner_of(&self, id: &str) -> Option<Option<&str>> {
        self.servers.get(id).map(|e| e.config.owner.as_deref())
    }

    /// 拿一个**就绪** server 的能力面（没就绪 ⇒ `None`）。
    pub fn capability(&self, id: &str) -> Option<&ServerCapability> {
        match self.status(id)? {
            McpServerStatus::Ready(c) => Some(c),
            _ => None,
        }
    }

    /// ② **hold 住**/查进程信息（stdio 时是 pid；http 时是描述）。
    pub fn describe(&self, id: &str) -> Option<String> {
        self.servers.get(id).map(|e| match &e.client {
            // ⚠️ `try_lock` 而不是 `lock` —— 它可能正被一次调用占着（最长 120s，HTTP/stdio 同值），
            //    而 `describe` 是 `list`/HUD 那条路上的**读**，不该被一个卡住的调用拖住。
            Some(c) => match c.try_lock() {
                Ok(c) => c.describe(),
                Err(_) => "(调用中)".to_string(),
            },
            None => "(未启动)".to_string(),
        })
    }

    /// ③ **注册给 agent** —— 把一个就绪 server 转成 [`WorkbenchMount`]。
    ///
    /// ⭐ 这就是 v3 图里那条线：**MCP manager 的产出 → `AgentSpec.workbenches`**。
    /// 没就绪时**报错而不是给空** —— 空的话 agent 会"以为这个工作台没有工具"。
    pub fn mount(&self, id: &str) -> Result<WorkbenchMount, McpError> {
        let e = self
            .servers
            .get(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
        match &e.status {
            McpServerStatus::Ready(cap) => {
                // ⭐ **平台域过滤在这里做**（#314 批 4）
                //
                // ## 为什么卡在 mount 而不是更上层
                //
                // `mount` 是「这个 server 能提供什么」的**唯一出口** ——
                // 卡在这儿，上层（agent 域 include、HUD、list）**结构上**就拿不到
                // 被排除的工具。放上层做的话，任何一条新路径漏了过滤就是个洞。
                //
                // ⚠️ 这是**硬边界**：agent 的 attach include 是在这个结果之上再筛，
                //    拿不回被排除的（交集判据）。
                let kept: Vec<_> = cap
                    .tools
                    .iter()
                    .filter(|t| e.config.tools_filter.allows(&t.name))
                    .cloned()
                    .collect();
                Ok(WorkbenchMount {
                    id: e.config.id.clone(),
                    name: e.config.name.clone(),
                    tools: kept,
                })
            }
            // ⚠️ **别把「要登录」说成「握手失败」**——这是同一个真相的第二个出口。
            //
            // mount 是 agent 挂工作台那条路。它以前不管 `why` 里装的是什么，
            // 一律 `Handshake(why)`；`NeedsAuth` 也走这里，于是 agent 拿到的
            // 是一句「握手失败：<401 那段人话>」—— 类型又丢一次。
            //
            // ⇒ `auth` 在就复现原类型（agent 能 `matches!` 而不是读字符串）。
            McpServerStatus::Failed { why, auth } => Err(match auth {
                Some(c) => McpError::NeedsAuth {
                    resource_metadata: c.resource_metadata.clone(),
                    detail: why.clone(),
                },
                None => McpError::Handshake(why.clone()),
            }),
            McpServerStatus::Stopped => Err(McpError::Handshake(format!(
                "server {id} 还没启动 —— 先 start 再 mount"
            ))),
        }
    }

    /// 调某个 server 的一个工具（**原样**返回 `CallToolResult`，见 `McpClient::call_tool`）。
    ///
    /// # ⭐ 保活（#314 批 2）
    ///
    /// **调用时发现 server 已经死了 ⇒ 重启一次，然后把这次调用再来一遍。**
    ///
    /// ## 三条边界（不定就返工）
    ///
    /// | # | 边界 | 为什么 |
    /// |---|---|---|
    /// | 1 | **只重启一次**，不循环 | 「重启都救不活 = 它真有问题」，再试只是烧时间 |
    /// | 2 | **工具自己返回的业务错，绝不重试** | 否则会**重复副作用**（删两次、发两条）|
    /// | 3 | **判据是「进程死了」，不是「报错了」** | 见下 |
    ///
    /// ## 为什么判据用「进程还活着吗」而不是「错误类型」
    ///
    /// 因为错误类型**分不出这件事** —— `Handshake` 在握手阶段是「连不上」，
    /// 在调用中途是「进程退了」，同一个变体两个意思。与其去猜错误该归哪类，
    /// 不如直接问进程。`Protocol` 不用问也安全：server 既然回了话，它必然活着。
    ///
    /// ⚠️ **判据放在方法里面，不是让调用方记得调用某个 `call_tool_keepalive`**。
    /// 那样等于「把必然变成需要别人记得」—— 迟早有人调错那个不带保活的。
    pub fn call_tool(&mut self, id: &str, tool: &str, args: Value) -> Result<Value, McpError> {
        // ① 先照常调一次（happy path 不为保活付任何代价）
        let first = self.try_call(id, tool, args.clone());
        // ② 失败之后怎么处置 —— **规则在 `decide_after_failure` 里，只有一份**。
        //    这条路径的区别只是：调用方**已经独占 manager**（测试 / 探针），
        //    所以不需要短锁。
        let rescue = || -> Result<Option<Value>, McpError> {
            if self.is_alive(id) {
                return Ok(None); // 进程还活着 ⇒ 真错误，不重启
            }
            self.restart_dead(id)?;
            Ok(Some(self.try_call(id, tool, args)?))
        };
        decide_after_failure(first, rescue)
    }

    /// ⭐ 拿一个 server 的**调用句柄**（短：只 clone 一个 `Arc`，不碰网络）。
    ///
    /// # 为什么要这个
    ///
    /// 以前只能走 `&mut self` ⇒ 调用方必须握着**整把** manager 锁，
    /// 而 `tools/call` 是一次真往返（最多 120s，HTTP/stdio 同值，见 #857）。一个 server 不吭声，
    /// 整个平台的 MCP 操作就全排在那把锁后面（#812）。
    ///
    /// 句柄把「拿连接」和「用连接」拆开：拿的时候短锁，用的时候只锁这一个 server。
    pub fn handle(&self, id: &str) -> Result<ServerHandle, McpError> {
        let e = self
            .servers
            .get(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
        let client = e
            .client
            .as_ref()
            .ok_or_else(|| McpError::NoSuchServer(format!("{id}（没启动，或启动失败）")))?;
        Ok(ServerHandle {
            id: id.to_string(),
            client: Arc::clone(client),
            in_flight: Arc::clone(&e.in_flight),
            timeouts: Arc::clone(&e.timeouts),
        })
    }

    /// 调一次，不做任何保活处理（[`Self::call_tool`] 的内部件）。
    fn try_call(&mut self, id: &str, tool: &str, args: Value) -> Result<Value, McpError> {
        self.handle(id)?.call_tool(tool, args)
    }

    /// 这个 server 的进程还活着吗。
    ///
    /// ⚠️ 「没起过 / 起不来」一律返回 **`true`** —— 那种情况下**不该重启**：
    /// 它压根没 Ready 过，重启是 `attach` 那条路径的事（那边有兜底），
    /// 而且每次调用都重启一次 = 每个坏 server 都在被反复拉起。
    fn is_alive(&self, id: &str) -> bool {
        match self.servers.get(id).and_then(|e| e.client.as_ref()) {
            // ⚠️ 锁中毒用 `into_inner` 拿回来继续问 —— 别的调用 panic 了，
            //    这个 server 到底是死是活，只有问过才知道，不该连坐。
            Some(c) => c.lock().unwrap_or_else(|e| e.into_inner()).is_alive(),
            None => true,
        }
    }

    /// 收尸 + 重新拉起（**只走一次**，失败就把状态落成 `Failed`）。
    ///
    /// ## 为什么必须先 `shutdown`
    ///
    /// `start()` 对 `Ready` **有幂等短路**（「已经在跑就不重建」——那是正确性，
    /// 有状态的 server 重建等于清库）。可进程刚死的时候状态**还写着 `Ready`**，
    /// 直接 `start()` 会立刻返回 `Ok` 而什么都不做 —— 假成功。
    ///
    /// ⇒ 先收尸（丢掉 client、状态回 `Stopped`），`start()` 才会真去连。
    fn restart_dead(&mut self, id: &str) -> Result<(), McpError> {
        // ⚠️ shutdown 失败不该挡住重启（它只是收尸，收不干净也照样要重连）
        let _ = self.shutdown(id);
        self.start(id)
    }

    /// ⭐ 读出某个 server 提供的**一份 UI 资源** —— "host 要交给 iframe 的那份 HTML"。
    ///
    /// （D11 责任②的落点；清单在 [`Self::capability`] 的 `resources` 里。）
    pub fn read_ui(&mut self, id: &str, uri: &str) -> Result<UiResource, McpError> {
        // ⚠️ 它也是一次**真往返**（最长 120s）—— 跟 `call_tool` 同一个道理，
        //    不能拿着整把 manager 锁去做。
        self.handle(id)?.read_ui(uri)
    }

    /// 停一个 server（收进程 / 断连接），状态回 `Stopped`。
    ///
    /// ⚠️ 配置**留着** —— 停不是删（下次还能 start）。
    pub fn shutdown(&mut self, id: &str) -> Result<(), McpError> {
        let entry = self
            .servers
            .get_mut(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
        // ⚠️ 顺序：先把 `group` 摘出来 —— 它是「不锁 `client` 也能收进程」的那份
        let group = entry.group.take();
        let client = entry.client.take();
        entry.status = McpServerStatus::Stopped;
        if let Some(g) = group {
            // ⭐ **显式收**：`client` 现在是 `Arc`，还可能被某个正在跑的调用持有 ——
            //    光靠下面那行 `drop` 要等到最后一个持有者放手（最长 120s）。
            //    「用户点了停」不该等一次卡住的调用。`kill()` 幂等，多次杀无害。
            g.kill();
        }
        drop(client); // 独占时这一下就收了（跟以前一样）
        Ok(())
    }

    /// ⭐⭐ **打开 / 关掉一个 server**（#473 / S2，2026-11-14）—— **人的开关**。
    ///
    /// ## 它做什么、不做什么
    ///
    /// | 做 | 不做 |
    /// |---|---|
    /// | 改内存里的 `config.enabled` | ❌ **不写盘** —— 那是调用方的事（core 不认识 Roots 之外的东西没关系，但它不知道该写到哪个文件的那套规则在 `loader::write_config_atomic`）|
    /// | 关掉时**停进程**（`shutdown`）| ❌ **不 unregister** —— 配置还在，重启后 load 回来还要看得见它「被关着」|
    ///
    /// ## ⚠️ 为什么 shutdown 不 unregister
    ///
    /// `unregister` 是 **remove** 用的（那时候配置文件也删了）。
    /// disable 是**软删除**：等价 uninstall，但**不删配置**。
    ///
    /// ```text
    /// disable 之后重启：
    ///   load_all 读到 enabled = false
    ///   ⇒ 不拉起进程
    ///   ⇒ 但**仍然注册**（界面上看得见：「已停用」）
    /// ```
    ///
    /// 如果这里 unregister，重启后它还在（load 会重新注册），
    /// 但**代码读起来会以为 disable = 删掉**，下一个人就会把配置文件也删了。
    ///
    /// ## 返回
    ///
    /// 改完的配置（调用方要拿它去落盘）。id 不存在时报「没这个 server」。
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<McpServerConfig, McpError> {
        let entry = self
            .servers
            .get_mut(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?;
        entry.config.enabled = enabled;
        let cfg = entry.config.clone();
        if !enabled {
            // 关掉 ⇒ 进程不该继续烧内存。
            //
            // ⚠️ 已经有 `shutdown` 就别自己动 `entry.client` —— 那里写着
            //    「Drop ⇒ 收进程」是**一条规则**，抄第二份迟早两边不一致。
            self.shutdown(id)?;
        }
        Ok(cfg)
    }

    /// ⭐ 把一条 Entry **从注册表里摘掉**（issue #175 的 P1）。
    ///
    /// ## ⚠️⚠️ 跟 [`Self::shutdown`] 是**两件事**，别混
    ///
    /// | | 做什么 | 之后 `list()` |
    /// |---|---|---|
    /// | `shutdown` | 停进程，**Entry 留着** | 还在（状态 stopped） |
    /// | `unregister` | **忘掉它**，Entry 删掉 | 没了 |
    ///
    /// 打比方：`shutdown` 是「关灯」，`unregister` 是「把房间从登记册上划掉」。
    ///
    /// ## 🐛 为什么必须补这个（2026-11-03 t1 实测的 bug）
    ///
    /// 之前只有 `shutdown`，没有 `unregister` ⇒ **卸载之后 Entry 永远留着**：
    ///
    /// ```text
    /// install --volcengine-search--> connected          ✅
    /// remove  --volcengine-search--> 进程停了、文件删了   ✅
    /// list ------------------------> 它还在！(stopped)   ❌
    /// install --volcengine-search--> ❌ "server id 重了"  ← 再也装不回去
    /// ```
    ///
    /// ⇒ 同一个 id 永远重名，**只能重启 legion 才能恢复**。
    ///
    /// ## 返回什么
    ///
    /// 被摘掉的那条 `config`（`Option`）—— 调用方可以据此报告
    /// 「确实摘掉了一条」，而不是猜。`None` = 本来就没有。
    ///
    /// ⚠️ **不自动 `shutdown`**：先停后摘是调用方的顺序责任
    /// （跟 `remove` 的「顺序不能反」同一条）。这里只做「忘掉」。
    pub fn unregister(&mut self, id: &str) -> Option<McpServerConfig> {
        self.servers.remove(id).map(|e| e.config)
    }
}

// ============ 锁外调用（#812，2026-11-22）============

/// 一个 server 的**调用句柄** —— 「拿连接」和「用连接」分开的那一半。
///
/// # 它解决什么
///
/// 原来 `tools/call` 只能走 `McpManager::call_tool(&mut self)` ⇒ 调用方
/// **必须握着整把 manager 锁**。而它是一次真往返（stdio 读写 / http 请求：
/// 两者最长都是 `HTTP_TIMEOUT_GLOBAL` / 120s，`STDIO_CALL_TIMEOUT` 同值 —— 见 #857）。
/// 一个 server 不吭声 ⇒ 全平台的 MCP 操作
/// 〔`list`、HUD 态势、别的 agent 调别的 server〕全排在这把锁后面。
///
/// 现在：`Arc<Mutex<McpManager>>` 短锁取一个 `ServerHandle`，锁放掉，
/// 再去锁**这一个 server**。别的 server 用的是别的 `Mutex` ⇒ 互不排队。
///
/// # 锁中毒为什么直接报错（不像 `is_alive` 那样 `into_inner`）
///
/// 这里的锁包着**协议流**。持锁期间 panic 意味着可能只读了半截响应 ——
/// 在这种流上接着发下一个请求，接到的可能是上一个的尾巴。
/// 不猜，如实报。
pub struct ServerHandle {
    id: String,
    client: Arc<Mutex<McpClient>>,
    /// 跟 `Entry` **共用同一个**登记簿 —— 句柄活着的这段时间也要能登记（#858）。
    in_flight: Arc<Mutex<InFlightLog>>,
    /// 跟 `Entry` **共用同一个**超时计数（#960）。
    ///
    /// ⚠️ 必须共用：生产路径拿句柄调工具时不经过 `McpManager::call_tool`，
    /// 两份分开计的话，agent 看 `legion_mcp list` 永远是 0。
    timeouts: Arc<Mutex<TimeoutLog>>,
}

impl ServerHandle {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// 调一个工具（**只锁这一个 server**）。
    pub fn call_tool(&self, tool: &str, args: Value) -> Result<Value, McpError> {
        // ⭐ **进门就登记，出门自动注销**（#858）。
        //
        // ⚠️ 位置**必须在 `client.lock()` 之前**：卡住的时候，排在这个调用后面的
        //    那些也压在这个 server 上 —— 只记「正在跑的那个」会把
        //    「5 个调用堆住了」显示成「1 个」。
        //
        // ⚠️ 要绑名（`_ticket`）。写成 `let _ = ...` 会**立刻 drop**，登记当场失效。
        let _ticket = InFlightLog::enter(&self.in_flight);
        // ⭐ 这次往返的结果记进「连续超时」（#960）。
        //
        // ⚠️ 记在**这个出口**，而不是 `McpManager::call_tool`：生产路径是
        //    `handle().call_tool()`，压根不经过 manager 那个方法。
        //    两处各记一份 = 两个出口，迟早有一边漂了。
        //
        // ⚠️ 只看 `tools/call`：`read_ui` 是读一份资源，不是「用这个 server 干活」
        //    的信号，混进来会让「连续超时」同时说两件事。
        let r = (|| {
            let mut c = self.client.lock().map_err(|_| {
                McpError::Protocol(format!(
                    "{} 的连接锁中毒（之前有次调用 panic 了）—— 不敢在可能半截的协议流上接着发",
                    self.id
                ))
            })?;
            c.call_tool(tool, args)
        })();
        // ⭐ 记进「连续超时」，并把次数**写回错误**（#960 记录 / #1005 上报）。
        //
        // ⚠️ 就在这一个出口补：`McpManager::call_tool` 也是走这里
        //    （它内部 `self.handle(id)?.call_tool(..)`），所以两条调用路径（独占
        //    manager / 短锁的 `call_tool_shared`）共用同一份计数，不会一边漂。
        //
        // ⚠️ 只改 `Timeout` 这一个变体：业务错（`Protocol`）失败时那个数字会归零，
        //    但把它说成「连续超时」是错误引导 —— 重启解决不了业务错。
        let streak = TimeoutLog::record(&self.timeouts, &r);
        match r {
            Err(McpError::Timeout { detail, .. }) if streak > 0 => Err(McpError::Timeout {
                detail,
                streak: Some(streak),
            }),
            other => other,
        }
    }

    /// 读一份 UI 资源（同样是一次真往返）。
    pub fn read_ui(&self, uri: &str) -> Result<UiResource, McpError> {
        // 同一个锁、同样会卡 —— 所以也要看到（#858）
        let _ticket = InFlightLog::enter(&self.in_flight);
        let mut c = self.client.lock().map_err(|_| {
            McpError::Protocol(format!(
                "{} 的连接锁中毒（之前有次调用 panic 了）—— 不敢在可能半截的协议流上接着发",
                self.id
            ))
        })?;
        c.read_resource(uri)
    }
}

/// ⭐ 调用失败之后的处置 —— **规则只有这一份**。
///
/// | 情况 | 处置 |
/// |---|---|
/// | 成功 | 原样返回 |
/// | `Protocol` 错（server 回了业务错）| **绝不重试**（否则重复副作用：删两次、发两条）|
/// | 进程还活着 | 如实上报，不重启 |
/// | 进程真的没了 | 救一次 + **重试一次**（不循环）|
///
/// ⚠️ 为什么判据是「进程还活着吗」而不是错误类型：错误类型分不出这件事 ——
/// `Handshake` 在握手阶段是「连不上」、在调用中途是「进程退了」，一个字两个意思。
///
/// ⚠️ `rescue` 是 **`FnOnce`**，不是 `FnMut` —— 「**至多救一次**」这条边界
/// 由类型顶住，不靠「记得别写循环」。
///
/// ⚠️ `rescue` 返回 `Ok(None)` = 「进程还活着，别重启」；
/// `Ok(Some(v))` = 「重启过，这是重试的结果」。两条调用路径（独占 manager /
/// 短锁）**只差在 `rescue` 里怎么拿锁**，判据不抄第二份。
fn decide_after_failure(
    first: Result<Value, McpError>,
    rescue: impl FnOnce() -> Result<Option<Value>, McpError>,
) -> Result<Value, McpError> {
    match first {
        Ok(v) => Ok(v),
        Err(e) if matches!(e, McpError::Protocol(_)) => Err(e),
        Err(e) => rescue()?.ok_or(e),
    }
}

/// 拿 manager 锁 —— 拿不到（中毒）就说清，不静默。
fn lock_manager(
    shared: &Arc<Mutex<McpManager>>,
) -> Result<std::sync::MutexGuard<'_, McpManager>, McpError> {
    shared.lock().map_err(|e| {
        McpError::Protocol(format!("MCP manager 锁中毒（之前有人持锁 panic 了）：{e}"))
    })
}

/// ⭐⭐ **生产代码调工具的唯一入口** —— 调一次，**锁只在短活上持有**。
///
/// 锁的归属（每一段都可数）：
///
/// | 段 | 持 manager 锁？ | 多快 |
/// |---|---|---|
/// | ① 拿句柄 | ✅ | clone 一个 `Arc` |
/// | ② 真调用 | ❌ | 最长 120s、HTTP/stdio 同值（不排别人）|
/// | ③ 问进程活不活 | ✅ | 一次 `try_wait` 级的检查 |
/// | ④ 收尸 + 取配置 | ✅ | 丢 client + `kill()` |
/// | ⑤ 重连（只在真死时）| ❌ | 最长 `CONNECT_TIMEOUT_SECS`（30s）|
/// | ⑥ 收编 / 拿新句柄 / 重试 | 短 + 锁外 | 同上 |
///
/// ⇒ 一个 server 不吭声时，别人调**别的** server、`list`、HUD 态势**都不排队**。
pub fn call_tool_shared(
    shared: &Arc<Mutex<McpManager>>,
    id: &str,
    tool: &str,
    args: Value,
) -> Result<Value, McpError> {
    // ① 短锁：只为拿句柄（clone 一个 Arc），立刻放
    let handle = lock_manager(shared)?.handle(id)?;

    // ② 锁外：真调用
    let first = handle.call_tool(tool, args.clone());
    // ⚠️ 先放手：下面要重启的话得 `shutdown`，这份 Arc 还在的话
    //    老进程要等到函数结束才被收（= 老新两个进程同时在跑）
    drop(handle);

    // ③ 失败之后怎么处置 —— 规则在 `decide_after_failure`（一份）
    let rescue = || -> Result<Option<Value>, McpError> {
        let alive = lock_manager(shared)?.is_alive(id);
        if alive {
            return Ok(None); // 进程还活着 ⇒ 真错误，如实上报
        }
        restart_dead_shared(shared, id)?;
        let h = lock_manager(shared)?.handle(id)?;
        Ok(Some(h.call_tool(tool, args)?))
    };
    decide_after_failure(first, rescue)
}

/// 装 UI 资源（一次真往返）—— 同样是「短锁拿句柄 → 锁外读」。
pub fn read_ui_shared(
    shared: &Arc<Mutex<McpManager>>,
    id: &str,
    uri: &str,
) -> Result<UiResource, McpError> {
    let handle = lock_manager(shared)?.handle(id)?;
    handle.read_ui(uri)
}

/// 确保一个 server 起来（幂等）—— **握手在锁外**。
///
/// ⚠️ 存在的理由跟 [`connect_one`] 一样：`McpManager::start(&mut self)`
/// 要求调用方握着锁，而 spawn + 握手最慢 30 秒。界面上的「启动」按钮
/// 走的就是这条路，它没理由把全平台搭进去。
pub fn start_one_shared(shared: &Arc<Mutex<McpManager>>, id: &str) -> Result<(), McpError> {
    let cfg = {
        let m = lock_manager(shared)?;
        // ⚠️ 幂等短路要跟 `McpManager::start` 一致：**只有 Ready 不重建**
        //    （有状态 server 重建 = 清库）。`Failed` 允许重试。
        if matches!(m.status(id), Some(McpServerStatus::Ready(_))) {
            return Ok(());
        }
        m.config_of(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?
            .clone()
    }; // ← 锁放掉

    // 锁外：spawn + 握手
    let connected = connect_one(&cfg);

    // 短锁：收编
    lock_manager(shared)?.adopt(id, connected)
}

/// 收尸 + 重连 —— **锁外的同一个三段式**（`start_all` / `install` 用的那个）。
///
/// # ⭐ 为什么现在是 `pub`（#1005 方案 B）
///
/// `legion_mcp action=restart` 要重启一个**僵死**的 server（进程活着、stdin 收得下、
/// 就是不应答）。它必须走这里，不能走 `McpManager::restart_dead`：那个要 `&mut self`
/// ⇒ 调用方握着整把 manager 锁 ⇒ 又是「握锁 30 秒」，而这次触发它的正是
/// 「有个 server 已经不吭声了」—— 最不该把平台搭进去的时刻。
///
/// ⚠️ 跟 [`start_one_shared`] 的分工：那个**幂等**（`Ready` 就短路，不重建），
/// 这个**总是重连**（收尸 + 重连）。restart 要的是后者 —— 一个还写着 `Ready`
/// 但已经僵死的 server，幂等短路会让它「重启成功」却什么都没做。
///
/// ⚠️ 用它的人**必须**自己确认不持锁（同 [`connect_one`] 的调用纪律）。
pub fn restart_dead_shared(shared: &Arc<Mutex<McpManager>>, id: &str) -> Result<(), McpError> {
    let cfg = {
        let mut m = lock_manager(shared)?;
        // ⚠️ 收尸失败不该挡住重连（只是收尸，收不干净也照样要重连）
        let _ = m.shutdown(id);
        m.config_of(id)
            .ok_or_else(|| McpError::NoSuchServer(id.to_string()))?
            .clone()
    };
    let connected = connect_one(&cfg); // ← 锁外
    lock_manager(shared)?.adopt(id, connected)
}

// ============ 启动即拉起（#314 批 1）============

/// 连一个 server（**不碰 manager**）—— 从配置到「客户端 + 能力面」。
///
/// ⚠️ 单独抽出来是为了**并发**：这一步慢（spawn + 握手，`uvx` 冷启动好几秒），
/// 而它**不需要 `&mut McpManager`** —— 不握着锁就能并行跑完再统一收编。
///
/// # ⭐ 为什么现在是 `pub`（issue #464）
///
/// 原来它是私有 —— 只有本文件的 `McpManager::start` 和 `start_all` 能用。
/// 但 `start(&mut self)` 要 `&mut self` ⇒ **调用方必然握着锁** ⇒
/// 谁调 `start` 谁就在「握锁 30 秒」（握手超时上限）。
///
/// legion-ides 的 `install` 正是这么调的（`mgr.start(&id)`），
/// 症状：装一个卡住的 server ⇒ 整个 MCP 子系统排队 30 秒。
///
/// ⇒ 公开出来，让调用方能做「短锁 → **锁外在这里连** → 短锁 adopt」。
///
/// ⚠️ 用它的人**必须**自己确认不持锁 —— 这是调用纪律，不是类型保证。
///    判据：调用点上看不到 `.lock()`。
pub fn connect_one(config: &McpServerConfig) -> Result<(McpClient, ServerCapability), McpError> {
    connect_one_with_budget(config, STDIO_CALL_TIMEOUT)
}

/// 同 [`connect_one`]，但换掉 **stdio 的一次调用预算**（只给测试用，见
/// [`McpManager::start_with_call_budget`]）。
///
/// ⚠️ 这个预算**同时是握手（`initialize`）的读预算** —— 握手走的是同一个 transport 的
///    `request()`，读的是同一个 `call_timeout`。所以它必须盖得住子进程冷启动；
///    毫秒级的值会把「启动慢」报成「server 不吭声」（2026-11-27 CI 实测）。
pub fn connect_one_with_budget(
    config: &McpServerConfig,
    stdio_call_timeout: Duration,
) -> Result<(McpClient, ServerCapability), McpError> {
    // ⭐ #1058 阶段 2：这一个函数里拿到的是**整个 server 配置**（有 `id` / `owner`），
    //    所以 OAuth 会话能在这里挂上 —— 不必改任何调用方的签名。
    let transport = super::transport::from_server_config(config, stdio_call_timeout)?;
    let mut client = McpClient::new(transport);

    // ⭐⭐ **握手超时**（2026-11-13 实测撞的，见 [`CONNECT_TIMEOUT_SECS`]）
    //
    // ⚠️⚠️ **光设超时不够 —— 必须能杀掉卡住的进程**
    //
    // `connect()` 阻塞在 `read_line` 上。超时只是让**发起方**早点放弃，
    // 那个线程还在 `read_line` 里 ⇒ `start_all` 的 `thread::scope`
    // 照样 join 不完 ⇒ 整批 server 拿不到 `Ready`（症状：全都是 `tools: 0`）。
    //
    // ⇒ 超时后**杀进程**，阻塞的读拿到 EOF，线程才真退出。
    //
    // ⚠️ 这里要的是 **group（整棵树）**，不是 pid（只有直接子进程）。
    //    `ProcessGroup` 是 `Clone` 的，所以 `client` move 进闭包之后
    //    外面这份仍然指向同一个 job / 同一个 pgid（issue #479）。
    let group = client.group();
    // ⚠️ `client` 要 move 进闭包（它得在后台线程里用），所以
    //    成功时把**它自己**也一起送回来 —— 不能留在外面再借用一次。
    wait_with_timeout(group, CONNECT_TIMEOUT_SECS, move || {
        let cap = client.connect()?;
        Ok((client, cap))
    })
}

/// 握手最多等多久。
///
/// ## 为什么需要（2026-11-13 17:03 实测）
///
/// 一个**永不回应握手**的 server（实测：`/bin/sh -c "sleep 600"`）
/// 会让 `start_all` 卡到那个进程自己退出为止 —— 实测**整整 600 秒**。
///
/// 而 `start_all` 用 `std::thread::scope` 并发连：
///
/// ```text
/// ① 挑出要起的       ← 快
/// ② 并发连（scope）  ← 一个卡住 = 全部卡住
/// ③ 收编写回 Ready   ← 永远等不到
/// ```
///
/// ⇒ **一个坏 server 拖垮整批**，症状是**所有** server 都 `tools: 0`，
/// 看起来像「全都坏了」，实际只有一个。
///
/// ## 为什么是 30 秒
///
/// 正常 server 冷启动（`uvx` / `npx` 拉包）实测几秒；
/// 30 秒够慢机器起来，又不会让人等太久。**宁可报「超时」也不能卡死整批。**
const CONNECT_TIMEOUT_SECS: u64 = 30;

/// 跑一个可能卡住的闭包，超时则**杀掉子进程**并报错。
///
/// # ⚠️ 这里的核心难点：怎么真的中止一个阻塞的 `read_line`
///
/// Rust 标准库没有「可取消的阻塞读」。所以做法是：
///
/// ```text
/// 后台线程跑 connect()  ──┐
/// 主线程等结果，超时：    │
///   ① kill 子进程        │  ⇒ 管道写端关闭
///   ② 后台线程的 read_line 返回 EOF（或 Err）⇒ 线程自己退出
///   ③ 主线程放弃等待，返回超时错误
/// ```
///
/// ⚠️ **拿不到进程组就没有真超时**。HTTP 没有子进程
/// （它有自己的请求超时），`group()` 返回 `None`，
/// 这时只能「放弃等待但线程可能还活着」—— 但那条通道本来就不会卡死。
///
/// ## 为什么参数是 `ProcessGroup` 而不是 pid（issue #479）
///
/// 早先这里是 `pid: Option<u32>` + 一个本地手写的 `kill_process_group(pid)`。
/// 那个函数 **Windows 分支是空的** ⇒ 超时后进程原地留着，而调用方以为处理完了。
///
/// 病根不是「Windows 忘了实现」，是**同一件事写了两份**：
/// `StdioTransport` 的 `Drop` 早在 #200 就改成走 [`crate::spawn::ProcessGroup`]
/// （unix = 进程组、Windows = Job Object + `KILL_ON_JOB_CLOSE`），
/// 而超时这条路还停在 pid 上 —— 改一份漏一份，必然漂。
///
/// ⇒ 现在两边共用同一个 [`crate::spawn::ProcessGroup`]，
/// **Windows 上不需要 `taskkill`，也不需要新增任何平台分支**。
fn wait_with_timeout<T, F>(
    group: Option<crate::spawn::ProcessGroup>,
    secs: u64,
    f: F,
) -> Result<T, McpError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, McpError> + Send + 'static,
{
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });

    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(r) => r,
        Err(_) => {
            // ⭐ 先杀进程 —— 否则那个线程会永远卡在 read_line 里
            //
            // `is_supported()` = 「这个 group 真有护栏吗」（attach 成没成）。
            // ⚠️ 不能用 `is_some()` 判断：Windows 上 `ProcessGroup::from_child_id`
            //    会返回一个**没有 job 的** group（`is_supported() == false`）——
            //    那时杀不掉，错报「终止了它的进程」就是在骗人。
            let killed = match &group {
                Some(g) if g.is_supported() => {
                    g.kill();
                    true
                }
                _ => false,
            };
            Err(McpError::Protocol(format!(
                "握手超时（{secs} 秒没回应）—— \
                 已{}。\n\
                 常见原因：这个 server 不是 MCP server（比如 `sleep 600` 这种 \
                 能起来但不会说话的进程），或者它启动后立刻卡住了。\n\
                 ⚠️ 不设超时的话，它会把**所有** server 的启动一起拖住。",
                if killed {
                    "终止了它的进程"
                } else if group.is_some() {
                    "放弃等待（这个通道的进程组没有护栏，杀不掉）"
                } else {
                    "放弃等待（这个通道没有子进程可杀）"
                }
            )))
        }
    }
}

/// 一次批量启动的账（调用方据此打日志 / 报错）。
#[derive(Debug, Default)]
pub struct StartReport {
    /// 真的起来了的
    pub started: Vec<String>,
    /// 本来就在跑、没动它的（`start` 幂等 —— 有状态的 server 不能被重建）
    pub already: Vec<String>,
    /// 按配置跳过的（`enabled = false`）
    pub disabled: Vec<String>,
    /// 起不来的：id → 原因
    pub failed: Vec<(String, String)>,
}

impl StartReport {
    /// 起失败了吗（**不等于**启动流程失败 —— 一个坏的 server 不该拖垮平台）
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }
}

/// ⭐ **启动所有启用的 server**（legion 起来时调一次，#314 批 1）。
///
/// ## 为什么是自由函数、接 `Arc<Mutex<..>>` 而不是 `&mut self`
///
/// 慢的动作（spawn + 握手）**必须在锁外面做**。捏着锁跑完整个启动的话：
///
/// ```text
/// 前端启动 → invoke("listMcpServers") → 等锁 → 等所有 server 起来（可能十几秒）
/// ```
///
/// ⇒ 界面白屏，而且看起来像「卡死」。所以分三段：
///
/// | 段 | 持锁？ | 干什么 |
/// |---|---|---|
/// | ① 挑选 | ✅ 极短 | 捞出「启用且没起」的配置 |
/// | ② 并发连 | ❌ **不持锁** | 每个一个线程，各自 spawn + 握手 |
/// | ③ 收编 | ✅ 极短 | 把连上的塞进注册表 |
///
/// ## 三条约束（#314 §11.5）
///
/// 1. **并发**，不串行 —— 串行起 N 个就是 N 倍等待
/// 2. **起不来不阻塞别人** —— 一个坏 server 落 `failed`，其余照常起
/// 3. **如实记账** —— `failed` 里带原因，**不许报成「不存在」**
pub fn start_all(shared: &Arc<Mutex<McpManager>>) -> StartReport {
    let mut report = StartReport::default();

    // ① 挑：启用 + 还没起（幂等：Ready 的不重连 —— 有状态 server 重建 = 清库）
    let mut todo: Vec<McpServerConfig> = Vec::new();
    match shared.lock() {
        Ok(mgr) => {
            // ⚠️ 直接吃 `list()` 给的三元组 —— 别在里面再 `mgr.servers[id]`
            //    （`list()` 已经借着 mgr 了，再索引一次是双重借用，编译不过）
            for (id, cfg, st) in mgr.list() {
                if !cfg.enabled {
                    report.disabled.push(id.to_string());
                } else if matches!(st, McpServerStatus::Ready(_)) {
                    report.already.push(id.to_string());
                } else {
                    todo.push(cfg.clone());
                }
            }
        }
        // ⚠️ 锁中毒不是「没法启动」—— 是「有人 panic 过」。如实报，别静默当成功。
        Err(_) => {
            report
                .failed
                .push(("<manager>".to_string(), "MCP manager 锁中毒".to_string()));
            return report;
        }
    }

    if todo.is_empty() {
        return report;
    }

    // ② 并发连（**锁已经放掉了**）
    let mut connected: Vec<(String, McpClient, ServerCapability)> = Vec::new();
    let mut failed: Vec<(String, McpError)> = Vec::new();
    let mut panicked: Vec<String> = Vec::new();
    std::thread::scope(|scope| {
        let handles: Vec<_> = todo
            .iter()
            .map(|cfg| scope.spawn(move || (cfg.id.clone(), connect_one(cfg))))
            .collect();
        for h in handles {
            match h.join() {
                Ok((id, Ok((client, cap)))) => connected.push((id, client, cap)),
                // ⚠️ **保住类型**，不要在这里 `to_string()` —— 见下面 ③ 收编
                Ok((id, Err(e))) => failed.push((id, e)),
                // 线程 panic 了 —— 别把 panic 吞成「没起来」，要说清是崩了
                Err(_) => panicked.push("连接线程 panic".to_string()),
            }
        }
    });

    // ③ 收编
    match shared.lock() {
        Ok(mut mgr) => {
            for (id, client, cap) in connected {
                // ⚠️ 走 `adopt`，**别在这里再写一遍「塞 client + 置 Ready」** ——
                //    以前是两份（这里和 `adopt`），改一份漏一份。
                if mgr.adopt(&id, Ok((client, cap))).is_ok() {
                    report.started.push(id);
                }
            }

            /*
             * ⭐⭐ **失败也要走 `adopt`** —— 2026-11-29 真机撞的第五章出口
             *
             * ## 以前这里是什么样
             *
             * ```rust
             * Ok((id, Err(e))) => failed.push((id, e.to_string())),  // 只剩一句话
             * ...
             * report.failed.extend(failed);                          // 只进报告
             * ```
             *
             * 后果很具体：**启动时**没起来的 server，注册表里状态还是**初始的
             * `Stopped`**，`why` 一个字都没有。而 `Stopped` 的投影是
             * `capability: None` ⇒ 界面不亮「要登录」、不出「连接」按钮、
             * `legion_mcp list` 说 `error: null` —— 看起来像“什么都没发生”。
             *
             * ## 为什么上一单没修到
             *
             * 上一单把 `adopt` 的 `Err` 分支补成了保留类型，判据打在
             * `install` → `adopt` 那条路上。但 **启动探测根本不走 `adopt`** ——
             * `install` 会，重启 app 后不会。两条路，以前只修了一条。
             *
             * ⇒ 真机上（Sentry）: install 时看得到「要登录」，
             *    重启后就什么都没有 —— 用户以为“它修好了”或者“它坏了”，
             *    两种都错。
             */
            for (id, e) in failed {
                let why = e.to_string();
                // 收编失败（比如配置在这期间被删了）不影响报告 —— 报告照记
                let _ = mgr.adopt(&id, Err(e));
                report.failed.push((id, why));
            }
        }
        Err(_) => {
            report
                .failed
                .push(("<manager>".to_string(), "MCP manager 锁中毒".to_string()));
        }
    }
    for p in panicked {
        report.failed.push(("<unknown>".to_string(), p));
    }
    report
}

/// ⭐ **在后台线程里跑 [`start_all`]**（legion 启动时**不该等 MCP**）。
///
/// ## 为什么要单开线程
///
/// `uvx` 类的 server 冷启动好几秒。同步跑 ⇒ **窗口要等它**才显示，
/// 用户看到的是「点了图标没反应」。而窗口先出来、server 在后台陆续就绪，
/// 体验差的是「工具晚几秒可用」，不是「整个 app 起不来」。
///
/// ⚠️ **线程由 core 开，不由壳开** —— `src-tauri` 只放窗口 + IPC 转发，
/// 这条在 AGENTS.md §1.2 铁律 2。
///
/// 返回 `JoinHandle` 让调用方能选：要么不管（`let _ =`，正常启动路径），
/// 要么在测试 / 探针里 join 拿账。
pub fn spawn_start_all(
    shared: Arc<Mutex<McpManager>>,
) -> std::io::Result<std::thread::JoinHandle<StartReport>> {
    std::thread::Builder::new()
        .name("mcp-start-all".to_string())
        .spawn(move || {
            let report = start_all(&shared);
            log_report(&report);
            report
        })
}

/// 把一次启动的账**打成人能看的日志**。
///
/// 判据（AGENTS.md §2.6）：**用户报「某个 MCP 没了」时，这几行能帮我定位吗？**
/// —— 能：谁起了、谁按配置跳过、谁挂了以及为什么。
fn log_report(r: &StartReport) {
    if r.already.is_empty() && r.started.is_empty() && r.disabled.is_empty() && r.failed.is_empty()
    {
        return;
    }
    eprintln!(
        "[legion] MCP 启动：{} 个已在跑，{} 个拉起，{} 个按配置停用",
        r.already.len(),
        r.started.len(),
        r.disabled.len()
    );
    if !r.disabled.is_empty() {
        eprintln!(
            "[legion] MCP 停用（enabled = false）：{}",
            r.disabled.join(", ")
        );
    }
    // ⚠️ 失败**逐条**带原因 —— 「failed」三个字不算日志
    for (id, why) in &r.failed {
        eprintln!("[legion] MCP 起不来 {id}：{why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::mcp::McpTransport;

    // ── ⭐⭐ 「在飞」登记（#858）──
    //
    // 这条链要证明的是「卡住能被看见」。它有个天然陷阱：**假状态**——
    // 一个永不清除的标记，比不报更糟（人会去找一个已经不存在的卡住）。

    /// 进程内假 server（`inprocess` 模块的 test double）：`tools/call` 磨 `delay`。
    ///
    /// ⚠️ 用进程内 test double 而不是 python 子进程：这里验的是**登记语义**，
    /// 不是传输 —— 真进程那条链在 `legion-ides` 的端到端测试里。
    fn 慢_server(delay: Duration) -> (McpClient, ServerCapability) {
        use crate::mcp::inprocess::InProcessTransport;
        let handler: crate::mcp::inprocess::Handler = Arc::new(move |method, _p| match method {
            "initialize" => Ok(serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "slow", "version": "0" }
            })),
            "tools/list" => Ok(serde_json::json!({ "tools": [{
                "name": "slow",
                "description": "磨一会儿",
                "inputSchema": { "type": "object" }
            }]})),
            "tools/call" => {
                std::thread::sleep(delay);
                Ok(serde_json::json!({ "content": [{ "type": "text", "text": "ok" }] }))
            }
            other => Err(format!("没实现：{other}")),
        });
        let mut client = McpClient::new(Box::new(InProcessTransport::spawn(handler)));
        let cap = client.connect().expect("握手该成功");
        (client, cap)
    }

    fn 慢_cfg(id: &str) -> McpServerConfig {
        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            // ⚠️ 配置里的 transport 只是让 `register` 有东西可记 ——
            //    连接是测试自己塞进去的（`adopt`），所以这里写什么都不影响行为
            transport: McpTransport::Stdio {
                command: "__unused__".to_string(),
                args: vec![],
                env: vec![],
            },
        }
    }

    /// 一个 manager，里面有一个**真连上**的慢 server。
    fn 有慢_server的_manager(delay: Duration) -> Arc<Mutex<McpManager>> {
        let mut m = McpManager::new();
        m.register(慢_cfg("slow")).unwrap();
        m.adopt("slow", Ok(慢_server(delay))).unwrap();
        Arc::new(Mutex::new(m))
    }

    /// ⭐⭐ **`initialize` 就 401：「要登录」必须留在注册表里**（2026-11-29 真机撞的）
    ///
    /// # 这条守的是哪个现场
    ///
    /// Sentry 的 401 落在 `initialize`，不是 `tools/list` —— 它永远到不了
    /// `Ready(cap)`，走的是 `adopt` 的 `Err` 分支。而那一步以前写的是：
    ///
    /// ```ignore
    /// entry.status = McpServerStatus::Failed { why: e.to_string() };  // 类型丢了
    /// ```
    ///
    /// 后果链（真机上逐条发生过）：
    ///
    /// ```text
    /// capability = null  ⇒  list 说「不知道」
    ///                    ⇒  界面 canConnect() == false  ⇒  不画「连接」按钮
    ///                    ⇒  begin 的 login_entry_of() == None  ⇒  点了也报错
    /// ```
    ///
    /// ⇒ 判据打在 `auth_challenge()` 上，**不是**打在 `why` 的文案上。
    #[test]
    fn 握手就_401_要登录_注册表里必须留着挑战() {
        let mut m = McpManager::new();
        m.register(慢_cfg("sentry")).unwrap();
        let entry = "https://mcp.sentry.dev/.well-known/oauth-protected-resource/mcp";
        let err = McpError::NeedsAuth {
            resource_metadata: entry.to_string(),
            detail: "HTTP 401：这个 server 需要登录才能用".to_string(),
        };
        assert!(m.adopt("sentry", Err(err)).is_err(), "要登录就是没上去");

        let st = m.status("sentry").expect("注册表里该有它");
        let c = st
            .auth_challenge()
            .expect("Failed 必须带着挑战 —— 类型一丢，界面就没有「连接」按钮");
        assert_eq!(
            c.resource_metadata, entry,
            "入口必须是挑战头里的原值，**不许**拿 mcp.url / origin 拼"
        );
        // ⚠️ 人话也得还在 —— 两层信息不是二选一
        match st {
            McpServerStatus::Failed { why, .. } => {
                assert!(why.contains("需要登录"), "人话也要留着：{why}")
            }
            other => panic!("该是 Failed，实际：{other:?}"),
        }
    }

    /// ⭐⭐ **启动探测（`start_all`）也要收编失败** —— 2026-11-29 真机的第五个出口
    ///
    /// # 为什么单独一条
    ///
    /// 上面那条打的是 `adopt`。而 `start_all` 以前**根本不调 `adopt`**：
    /// 失败只进 `report.failed`，注册表停在初始的 `Stopped`。
    ///
    /// 两个投影后果（都在真机上撞到了）：
    /// • `legion_mcp list` ⇒ `capability: null`、`error: null`
    /// • 界面 ⇒ 不亮「要登录」、不出「连接」按钮
    ///
    /// ⇒ 用户重启 app 后看到的是「什么都没发生」，而它明明 401 了。
    #[test]
    fn start_all_遇到要登录_注册表里也要留着挑战() {
        let entry = "https://mcp.sentry.dev/.well-known/oauth-protected-resource/mcp";
        // ⚠️ 别改回「read 一次」（#1242）：夹具现在读满请求再回。
        //    这条测试自身没字节判据（请求 ~100 B，一个 TCP 段就装完）——
        //    修真的好坏的判据在 `test_support.rs` 的 `分段请求_旧实现必红`。
        let challenge = format!("Bearer resource_metadata=\"{entry}\"");
        let addr = crate::test_support::spawn_http(
            "401 Unauthorized",
            &[
                ("Content-Type", "application/json"),
                ("WWW-Authenticate", challenge.as_str()),
            ],
            r#"{"error":"unauthorized"}"#,
        )
        .base;

        let shared = Arc::new(Mutex::new(McpManager::new()));
        {
            let mut m = shared.lock().unwrap();
            let mut cfg = 慢_cfg("startall401");
            cfg.transport = McpTransport::Http {
                url: format!("{addr}/mcp"),
                headers: vec![],
            };
            m.register(cfg).unwrap();
        }

        let report = start_all(&shared);
        assert!(
            report.failed.iter().any(|(id, _)| id == "startall401"),
            "报告里得有它：{report:?}"
        );

        let m = shared.lock().unwrap();
        let st = m.status("startall401").expect("注册表里该有它");
        let c = st
            .auth_challenge()
            .expect("start_all 走完以后状态还是 Stopped ⇒ 这就是那个洞：界面永远不出「连接」按钮");
        assert_eq!(c.resource_metadata, entry, "入口必须是挑战头里的原值");
    }

    /// 负控：**不是**登录问题的失败，不许长出挑战。
    ///
    /// 没有这条的话，「auth 永远是 Some」这种写错法也能让正控变红 —— 而
    /// 那种错在界面上的后果是：每个起不来的 server 都长出一个「连接」按钮，
    /// 点了之后会在发现链里死得更难看。
    #[test]
    fn 不是登录问题的失败_不许带挑战() {
        let mut m = McpManager::new();
        m.register(慢_cfg("broken")).unwrap();
        let err = McpError::Handshake("协议不对".to_string());
        assert!(m.adopt("broken", Err(err)).is_err());

        let st = m.status("broken").unwrap();
        assert!(
            st.auth_challenge().is_none(),
            "非登录失败不许有挑战 —— 否则界面会长出一个点了会死的按钮：{st:?}"
        );
    }

    /// 进一次、出一次 —— 数字要对得上
    #[test]
    fn 在飞登记_进出成对() {
        let log = Arc::new(Mutex::new(InFlightLog::default()));

        let a = InFlightLog::enter(&log);
        assert_eq!(log.lock().unwrap().snapshot().unwrap().calls, 1);

        // 第二个晚 30ms 进 —— 「最老那个」必须是 a，不是 b
        std::thread::sleep(Duration::from_millis(30));
        let b = InFlightLog::enter(&log);
        let s = log.lock().unwrap().snapshot().unwrap();
        assert_eq!(s.calls, 2, "两个都在飞");
        assert!(
            s.oldest >= Duration::from_millis(25),
            "「最老那个」要报最久的，实际 {:?}",
            s.oldest
        );

        drop(a);
        assert_eq!(log.lock().unwrap().snapshot().unwrap().calls, 1);
        drop(b);
        assert!(
            log.lock().unwrap().snapshot().is_none(),
            "都走了还报「在飞」= 假状态"
        );
    }

    /// ⭐⭐ **panic 也要注销** —— 这条守的是「假状态」。
    ///
    /// 用计数器 +1/-1 的写法在这里会漏减一次，于是那个 server **永远**显示
    /// 「1 个调用在飞」。人会去找一个早就不存在的卡住，而真正的卡住混在里面。
    #[test]
    fn 在飞登记_panic_也会注销() {
        let log = Arc::new(Mutex::new(InFlightLog::default()));

        let l = Arc::clone(&log);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _ticket = InFlightLog::enter(&l);
            panic!("故意炸（模拟被观测的那次调用 panic 了）");
        }));
        assert!(r.is_err(), "这条测试得真的 panic 才有意义");

        assert!(
            log.lock().unwrap().snapshot().is_none(),
            "🐛 panic 之后没注销 —— 这个 server 会永远显示「1 个在飞」"
        );
    }

    /// ⭐ **排队等连接锁的也要算进去** —— 只报「正在跑的那个」会把
    /// 「5 个调用堆住了」显示成「1 个」。
    #[test]
    fn 在飞登记_排队等锁的也算() {
        let shared = 有慢_server的_manager(Duration::from_millis(400));

        let h1 = Arc::new(shared.lock().unwrap().handle("slow").unwrap());
        let h2 = Arc::new(shared.lock().unwrap().handle("slow").unwrap());

        // 第一个：真占住连接锁
        let a = std::thread::spawn(move || h1.call_tool("slow", serde_json::json!({})));
        let deadline = Instant::now() + Duration::from_secs(2);
        while shared.lock().unwrap().in_flight_of("slow").is_none() {
            assert!(Instant::now() < deadline, "第一个调用没能进到在飞状态");
            std::thread::sleep(Duration::from_millis(5));
        }

        // 第二个：同一时刻它只能**排队等锁**，但它也压在这个 server 上
        let b = std::thread::spawn(move || h2.call_tool("slow", serde_json::json!({})));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let n = shared.lock().unwrap().in_flight_of("slow").map(|f| f.calls);
            if n == Some(2) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "🐛 排队那个没被算进去（现在 {:?}）—— 只看到 1 个，看不出「堆住了」",
                n
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
        assert!(
            shared.lock().unwrap().in_flight_of("slow").is_none(),
            "都跑完了还挂着"
        );
    }

    /// ⚠️ 查不到这个 server ⇒ `None`，**不能**跟「没有调用在飞」混成一个值
    ///
    /// 两者都会让上层拿到 `None`，所以这里守的是「不 panic、不编造」——
    /// 真正区分「有这个 server 但没有在飞」的是 `list()` 里有没有它那条。
    #[test]
    fn 在飞登记_不存在的_server_是_none() {
        let m = McpManager::new();
        assert!(m.in_flight_of("压根没有").is_none());
    }

    // ── ⭐ 连续超时（#960）──
    //
    // 纯逻辑先在这一层验完（快、不用起进程）；「真 server 卡住 → list 里能看见」
    // 那一段在 `legion-ides/tests/mcp_manager_tool.rs` 里。

    fn 超时() -> Result<Value, McpError> {
        Err(McpError::Timeout {
            detail: "等太久了".into(),
            // 纯逻辑层直接造的样本 —— 模拟「传输层刚造出来的那份」，还没有计数
            streak: None,
        })
    }
    fn 成功() -> Result<Value, McpError> {
        Ok(serde_json::json!({ "ok": true }))
    }
    fn 别的错() -> Result<Value, McpError> {
        Err(McpError::Protocol("server 回了业务错".into()))
    }

    /// 一次都没超时 ⇒ `None`（不是 `Some(count=0)`）——「没有」和「零次」别分两个值。
    #[test]
    fn 连续超时_没超过时就是_none() {
        let log = Arc::new(Mutex::new(TimeoutLog::default()));
        assert!(log.lock().unwrap().snapshot().is_none(), "默认就是没有");
        TimeoutLog::record(&log, &成功());
        assert!(
            log.lock().unwrap().snapshot().is_none(),
            "成功不该被记成超时"
        );
    }

    /// ⭐ 命门：连超三次 = 3，中间成功一次就回 `None`。
    #[test]
    fn 连续超时_连超三次是三次_中间成功就归零() {
        let log = Arc::new(Mutex::new(TimeoutLog::default()));
        for i in 1..=3 {
            TimeoutLog::record(&log, &超时());
            assert_eq!(
                log.lock().unwrap().snapshot().unwrap().count,
                i,
                "第 {i} 次超时之后计数该是 {i}"
            );
        }
        TimeoutLog::record(&log, &成功());
        assert!(
            log.lock().unwrap().snapshot().is_none(),
            "🐛 成功之后计数没归零 —— 这个数字会只升不降，等于永久指控一个已经好了的 server"
        );
        // 归零之后再来一次，要从 1 数起（不是 4）
        TimeoutLog::record(&log, &超时());
        assert_eq!(log.lock().unwrap().snapshot().unwrap().count, 1);
    }

    /// 「连续**超时**」得逐字成立：别的错（业务错 / 进程退了）打断连续性。
    #[test]
    fn 连续超时_非超时的错也归零() {
        let log = Arc::new(Mutex::new(TimeoutLog::default()));
        TimeoutLog::record(&log, &超时());
        TimeoutLog::record(&log, &超时());
        assert_eq!(log.lock().unwrap().snapshot().unwrap().count, 2);
        TimeoutLog::record(&log, &别的错());
        assert!(
            log.lock().unwrap().snapshot().is_none(),
            "🐛 非超时的错被算进「连续超时」了 —— 这个数会同时说两件事"
        );
    }

    /// ⭐ `since_last` 必须是**读的时候现算**的（跟 `InFlight::oldest` 同一个坑）。
    #[test]
    fn 连续超时_多久之前是读的时候现算的() {
        let log = Arc::new(Mutex::new(TimeoutLog::default()));
        TimeoutLog::record(&log, &超时());
        let 第一次 = log.lock().unwrap().snapshot().unwrap().since_last;
        std::thread::sleep(Duration::from_millis(30));
        let 第二次 = log.lock().unwrap().snapshot().unwrap().since_last;
        assert!(
            第二次 >= 第一次 + Duration::from_millis(25),
            "🐛 隔了 30ms 再读，since_last 只从 {第一次:?} 变成 {第二次:?} —— \
             它被记死在超时那一刻了，这个数永远不会告诉人「已经多久没答上话了」"
        );
    }

    /// ⚠️ 查不到这个 server ⇒ `None`（跟 `in_flight_of` 同一个坑，不 panic、不编造）。
    #[test]
    fn 连续超时_不存在的_server_是_none() {
        let m = McpManager::new();
        assert!(m.timeouts_of("压根没有").is_none());
    }

    /// ⭐ `record` 必须把「记完之后的连续次数」**交回给调用方**（#1005）。
    ///
    /// 为什么返回值要紧：超时那一刻，全世界只有这一层知道「这是第几次」，
    /// 而它要写进 agent 读到的那句错误里。返回 `()` 的话，那个数字只活在一个
    /// 私有 struct 里，消息只能干吼一句「超时了」（= #1005 修之前的样子）。
    #[test]
    fn 连续超时_记录时把次数交回来() {
        let log = Arc::new(Mutex::new(TimeoutLog::default()));
        assert_eq!(TimeoutLog::record(&log, &超时()), 1, "第一次超时该报 1");
        assert_eq!(TimeoutLog::record(&log, &超时()), 2);
        assert_eq!(TimeoutLog::record(&log, &超时()), 3);
        // 成功之后归零 —— 返回值必须跟着归零（不是接着报 4）
        assert_eq!(TimeoutLog::record(&log, &成功()), 0, "成功之后要从头数");
        assert_eq!(TimeoutLog::record(&log, &超时()), 1);
        // 别的错同样打断连续性
        assert_eq!(TimeoutLog::record(&log, &别的错()), 0, "非超时的错也归零");
    }

    // ── ⭐⭐ 握手超时（2026-11-13 17:03 实测撞的）──
    //
    // 现场：一个 `/bin/sh -c "sleep 600"` 的 server，
    // `start_all` 卡了**整整 600 秒**，期间**所有** server 都报 `tools: 0`。
    //
    // 判据不是「超时了没有」，而是「**卡住的那个线程真的退出了没有**」——
    // 只返回错误不杀进程，`thread::scope` 照样 join 不完，等于没修。

    /// 造一个「能起来但永远不回应 MCP 握手」的 server。
    ///
    /// ⚠️ `marker` 是**每条测试独有的标记**，用来精确认出「我起的那个进程」——
    /// 不能靠 `sleep 60` 这种通用命令名，因为 `cargo test` 并行跑时
    /// 别的测试也会起同名进程（⇒ 假红）。
    ///
    /// ## 跨平台（issue #479）
    ///
    /// 两个平台都要一个「起来了、但永远不说话」的进程：
    ///
    /// | 平台 | 命令 | 为什么行 |
    /// |---|---|---|
    /// | unix | `sh -c "sleep 60"` | `sleep` 不读 stdin，也不往 stdout 写 |
    /// | windows | `cmd /C "ping -n 60 127.0.0.1 > NUL"` | 同上 |
    ///
    /// ⚠️ Windows 上**必须带 `> NUL`**：不带的话 `ping` 的输出会灌进 stdout，
    /// `read_line` 虽然会跳过非 JSON 行（见 `transport::skips_noise_lines`），
    /// 但那测的就不是「不说话」而是「说废话」—— 前提漂了，结论就不可信。
    fn stalling_cfg(id: &str, marker: &str) -> McpServerConfig {
        #[cfg(unix)]
        let transport = McpTransport::Stdio {
            command: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), format!("sleep 60 # {marker}")],
            env: vec![],
        };
        #[cfg(windows)]
        let transport = McpTransport::Stdio {
            command: "cmd.exe".to_string(),
            args: vec![
                "/C".to_string(),
                format!("ping -n 60 127.0.0.1 > NUL & rem {marker}"),
            ],
            env: vec![],
        };

        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport,
        }
    }

    /// ⭐⭐ **卡住时必须超时；而且必须真把进程杀掉**（不是「让它自己退」）。
    ///
    /// # 拆成两半来验，因为合在一起验不明白
    ///
    /// | 验什么 | 怎么验 |
    /// |---|---|
    /// | ① 超时生效 | `connect_one` 用在超时上限内返回 `Err` |
    /// | ② **真的杀掉** | 起一个\*\*忽略 SIGPIPE 的\*\*进程，超时后它还活着 ⟺ 没杀 |
    ///
    /// ## 🐛 这条断言改过三次，前两次都是假的（2026-11-13）
    ///
    /// | 版本 | 怎么写的 | 为什么假 |
    /// |---|---|---|
    /// | ① | 数全机器 `sleep 60` | `cargo test` 并行 ⇒ 别人的进程算我头上 ⇒ **假红** |
    /// | ② | 数带唯一 marker 的 `sleep` | 超时后 `client` 被 drop、管道关闭 ⇒ `sleep` 收 SIGPIPE **自己退了** ⇒ **假绿**（杀不杀都同一个结果） |
    /// | ③ | 现在这个：`trap '' PIPE` 的进程 | 只有 `SIGKILL` 能让它走 ⇒ 杀没杀**分得开** |
    ///
    /// ⇒ 判据：**同一条断言的红和绿都要验过**，否则不知道它在测什么。
    // ⚠️ **这个门控已经拆掉了**（issue #479 修完）。
    //
    //    它原本是 PR #478 加的，注释写着「红的原因是功能真的缺，不用跳过断言
    //    粉饰」—— 那个判断是对的。现在功能补上了（超时收进程改走
    //    `ProcessGroup`，Windows = Job Object），所以它**该在 Windows 上也跑**。
    //
    //    ⇒ 判据：门控在「缺功能」时是对的，在「功能补上之后」就是假绿。
    //      拆门控这一步本身就是验收动作，不是顺手清理。
    #[test]
    fn 握手卡住要超时并杀掉进程() {
        // ① 超时生效：走 connect_one 的完整路径
        let cfg = stalling_cfg("stall-probe", "e2e");
        let t0 = std::time::Instant::now();
        let r = connect_one(&cfg);
        let took = t0.elapsed();

        assert!(r.is_err(), "永不回应握手的 server 必须报错，实际却连上了");
        assert!(
            took < std::time::Duration::from_secs(CONNECT_TIMEOUT_SECS + 10),
            "超时没生效：等了 {took:?}（上限应接近 {CONNECT_TIMEOUT_SECS}s）"
        );

        // ② **真的杀掉**：探针「管道关了也不退」，所以杀没杀**分得开**。
        //
        //    ⇒ 超时后它还活着 = 没杀 = 线程会一直卡在 read_line（真 bug）。
        // ⚠️ 用 guard 持有，**不是裸 Child** —— 见下面 `KillOnDrop` 的说明。
        let mut probe = KillOnDrop::new(spawn_stuck_probe());
        let pid = probe.child().id();

        // ⭐ 紧贴 spawn attach 进程组 —— Windows 上这是**唯一**能建出 Job 的时机
        //    （std 不给 CREATE_SUSPENDED，见 `ProcessGroup::attach` 的注释）。
        let group = crate::spawn::ProcessGroup::attach(probe.child());
        assert!(
            group.is_supported(),
            "探针没能挂上进程组护栏（unix=pgid / windows=job）\
             ⇒ 这条测试验不到「杀掉」这件事，别当成通过"
        );

        // 🔴⚠️ **这一行是这条测试成立的前提，删掉它测试就变成假绿**
        //
        // ## 为什么必须多留一份
        //
        // `ProcessGroup` 没有 `Drop` impl，但 Windows 那侧的 `Job` 在
        // **最后一个 `Arc` 释放**时会 `CloseHandle` ⇒ 按 `KILL_ON_JOB_CLOSE`
        // **兜底把整棵树带走**。
        //
        // ⇒ 如果测试只持有一份、把它 move 进 `wait_with_timeout`，函数返回时
        //    这份被 drop ⇒ job 关 ⇒ 进程照样死。
        //    于是「`kill()` 到底有没有被调用」**验不出来** ——
        //    实测过：把 `g.kill()` 注释掉，不加这一行，测试**依然绿**（假绿）。
        //
        // ## 生产路径就是这样
        //
        // `StdioTransport` 自己也持有同一份 group（`Arc` 共享），而它在
        // **后台线程**的闭包里——所以主线程超时返回、把自己的那份 drop 掉时，
        // job **不会**关。⇒ 生产上只能靠 `kill()` 收进程，兜底不了。
        // 这里用 `keep_alive` 重现那个状态，让测试与生产**同构**。
        let keep_alive = group.clone();
        assert!(
            keep_alive.is_supported(),
            "clone 之后护栏丢了 —— `ProcessGroup::clone` 应当共享同一个 job"
        );

        // 等它真跑起来
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(
            probe
                .child_mut()
                .try_wait()
                .expect("try_wait 失败")
                .is_none(),
            "探针没起来，这条测试没意义"
        );

        // 超时 1 秒，然后看它死没死
        //
        // ⚠️ 后台线程只睡 3 秒（不是 60）—— 这条测试**不能挂住**：
        //    变异验证时「没杀掉」要表现为**快速失败**，不是 hang。
        //    （第一次写 60 秒时，变异跑成了挂 300 秒，看不出结论是红还是卡住）
        let r = wait_with_timeout(Some(group), 1, || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            Ok::<(), McpError>(())
        });
        assert!(r.is_err(), "必须超时返回错误");

        // ⭐ 轮询等它真死 —— **不用固定 sleep**
        //
        // ## 为什么这里换成 `try_wait()`，而不是原来的 `sh -c "ps | grep"`
        //
        // `try_wait()` 是**标准库的跨平台**接口：活着 → `None`，退了 → `Some(status)`。
        // 原来那套 `ps -o stat=` 只有 unix 有，Windows 上得另写一份
        // powershell `Get-CimInstance` —— **两份实现又是漂的来源**，
        // 而「同一件事写两份、改一份漏一份」正是 #479 的成因。
        //
        // ⚠️ 负向验证时（把 `kill()` 改回空实现）这里要**快速失败**：
        //    探针自己得跑 60 秒才退，所以最多等 5 秒就必须断言红。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut dead = false;
        while std::time::Instant::now() < deadline {
            if probe
                .child_mut()
                .try_wait()
                .expect("try_wait 失败")
                .is_some()
            {
                dead = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        // ⚠️ 这里**故意不清理**：清理交给 `KillOnDrop`。
        //    早先是在 assert 之后写 `let _ = child.kill(); let _ = child.wait();`，
        //    结果**断言一失败这两行就不可达** ⇒ 探针变孤儿、无限跑下去。
        //    实测（2026-11-14 负向验证）：留下一个 `sh -c while :;` 常驻进程，
        //    还把 cargo test 的 stdout 管道撑住不关，整个命令挂住 162 秒。
        //    ——「修僵尸 bug 的测试自己造僵尸」，这个形状必须用 RAII 断掉。
        assert!(
            dead,
            "超时后探针 pid {pid} 还活着 —— **没杀掉**，卡住的线程永远不会退出\
             （`start_all` 用 thread::scope ⇒ 整批 server 都会 tools: 0）"
        );
    }

    /// 探针的 **panic-safe 清理**：`Drop` 里 kill + wait。
    ///
    /// ## 为什么不能裸写 `child.kill()` 在测试末尾（实测踩过）
    ///
    /// 这条测试最重要的一次运行是**它失败的那次**（负向验证）。而失败 = `assert!` panic
    /// ⇒ panic 之后的清理代码**一行都不会执行** ⇒ 探针（它是 `while :;` 无限循环）
    /// 变成孤儿常驻，还握着 stdout 管道 ⇒ 调用方（`cargo test | tail`）挂住不返回。
    ///
    /// ⇒ 判据：**清理要跟着作用域走，不跟着控制流走。**
    ///
    /// ⚠️ 另外 `wait()` 也在 Drop 里做 —— 不 wait 会留僵尸进程，
    /// clippy 的 `zombie_processes` 同样会拦。
    struct KillOnDrop(Option<std::process::Child>);

    impl KillOnDrop {
        fn new(child: std::process::Child) -> Self {
            Self(Some(child))
        }
        fn child(&self) -> &std::process::Child {
            self.0.as_ref().expect("guard 已释放")
        }
        fn child_mut(&mut self) -> &mut std::process::Child {
            self.0.as_mut().expect("guard 已释放")
        }
    }

    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    /// 起一个「跑着、但不会自己退」的探针进程。
    ///
    /// ## 为什么探针要「不退」（这条测试的关键，别改回去）
    ///
    /// 只验超时的话，普通 `sleep 60` 在管道关闭时收 `SIGPIPE` **自己就退了** ——
    /// 杀掉和没杀掉**结果一样**，那是假绿。
    ///
    /// ⇒ 探针必须对「管道关闭」免疫，只对真正的 kill 有反应：
    ///
    /// | 平台 | 怎么做到 |
    /// |---|---|
    /// | unix | `trap '' PIPE HUP` ⇒ 只有 `SIGKILL` 能带走 |
    /// | windows | 进程压根不读 stdin（`ping`）+ 输出去 `NUL` ⇒ 关管道不影响它 |
    #[cfg(unix)]
    fn spawn_stuck_probe() -> std::process::Child {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("/bin/sh");
        // 忽略 PIPE / HUP，只对 SIGKILL 有反应。
        //
        // ⚠️ **循环要有上限（实测踩过）**：原来写 `while :;` 是无限循环，
        //    测试一旦失败（清理不可达）它就**永远活着**。
        //    120 秒是「足够跑完这条测试、又不至于真变成常驻」的兜底 ——
        //    它**不是**主清理手段（那是 `KillOnDrop`），是最后一道保险。
        cmd.arg("-c")
            .arg("trap '' PIPE HUP; i=0; while [ $i -lt 120 ]; do sleep 1; i=$((i+1)); done")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // ⭐⭐⭐ **这一行是必须的，漏了这条测试在 unix 上必红**（CI 抓过一次）
        //
        // `ProcessGroup::attach` 在 unix 上就是 `from_child_id(child.id())`
        // ⇒ 它**假定**这个子进程已经是新组的组长。不设 `process_group(0)` 的话，
        // 探针继承的是 **cargo test 自己那个组**，于是：
        //
        //   pgid = Some(探针pid)，但 `kill(-探针pid)` 打的是一个**不存在的组**
        //   ⇒ ESRCH ⇒ 杀不掉 ⇒ 「超时后还活着」
        //
        // ⚠️ 而且 `is_supported()` 在这里**救不了你** —— unix 上它只看
        //    `pgid.is_some()`，永远是 true。所以「护栏看着在、其实打不中」。
        //
        // ⇒ 走 `configure_process_group`（**生产同一份实现**，不自己写
        //    `process_group(0)`）：规则只留一处，两平台各自的行为由它兜。
        crate::spawn::configure_process_group(&mut cmd);
        cmd.spawn().expect("起不了探针进程")
    }

    /// 见上面 unix 版本的说明。
    #[cfg(windows)]
    fn spawn_stuck_probe() -> std::process::Child {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("cmd.exe");
        // `ping -n 60` ≈ 60 秒；`> NUL` 把输出丢掉，免得灌满 stdout 管道。
        cmd.args(["/C", "ping -n 60 127.0.0.1 > NUL"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // Windows 上它是 **no-op**（没有进程组概念，"整棵树"靠 Job Object，
        // 由 `ProcessGroup::attach` 建）。调用它是为了两个平台**同构** ——
        // 「这里漏了」这件事不该只在一个平台上看得出来。
        crate::spawn::configure_process_group(&mut cmd);
        cmd.spawn().expect("起不了探针进程")
    }

    /// ⭐⭐ **慢连接期间，manager 的锁必须可用**（issue #464 的回归测试）
    ///
    /// # 这条测什么
    ///
    /// 测的是**锁的范围**，不是 connect_one 本身（那个有上一条测）。
    ///
    /// 用「一个线程在慢操作、另一个线程要锁」这个形态，直接量**等锁多久**。
    ///
    /// # ⚠️ 为什么用「模拟慢操作」而不是真的连一个 sleep 60
    ///
    /// 真连要走完整 `CONNECT_TIMEOUT_SECS`（30 秒）—— 一条测试跑 30 秒，
    /// 进不了常规 CI。而这里要验的性质跟「慢多久」无关：
    /// **只要锁在慢的那段时间里没被持有**，30 秒和 500 毫秒是一回事。
    ///
    /// # 改回旧写法会怎样（先红后绿）
    ///
    /// 旧写法是 `let mut mgr = lock()?; mgr.start(&id)`。
    /// 把它换回来，下面主线程那次 `lock()` 会**一直等到连接结束**
    /// ⇒ `wait` 会 ≥ 慢操作的时长 ⇒ 断言红。
    /// （实测：把这一段改成 `mgr.start()` 后，这条测试等待 ≈ 500ms 直接失败。）
    #[test]
    fn 慢连接期间锁没被持住() {
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        // 慢操作的时长。够长到「如果持锁就一定能测出来」，又短到测试不难受。
        const SLOW: Duration = Duration::from_millis(500);

        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let id = "stall-lock-probe";
        mgr.lock().unwrap().register(cfg(id)).unwrap();

        // 后台线程：模拟 install 的「锁外连接 → 短锁收编」
        let bg = Arc::clone(&mgr);
        let worker = std::thread::spawn(move || {
            // ⚠️ 这一段等价于 `connect_one(&cfg)`：慢，且**不碰锁**。
            std::thread::sleep(SLOW);
            let connected: Result<(McpClient, ServerCapability), McpError> =
                Err(McpError::Protocol("模拟握手超时".into()));
            // ③ 短锁收编
            bg.lock().unwrap().adopt(id, connected)
        });

        // 让后台线程真的进入慢操作
        std::thread::sleep(Duration::from_millis(100));

        // ⭐ 主线程：在这期间读 manager —— 必须**几乎立刻**拿到锁
        let t0 = Instant::now();
        let listed = mgr.lock().unwrap().list().len();
        let wait = t0.elapsed();

        assert_eq!(listed, 1, "注册表里应该有那一个（短锁阶段注册的）");
        assert!(
            wait < SLOW / 5,
            "拿锁等了 {wait:?} —— 慢操作期间锁被持住了（旧写法 `mgr.start()` 就是这个症状）。\
             应该 < {:?}",
            SLOW / 5
        );

        // 收编结果：模拟的超时必须落成 Failed，不能静默成功
        let r = worker.join().expect("后台线程不该 panic");
        assert!(r.is_err(), "握手失败必须报错");
        assert!(
            matches!(
                mgr.lock().unwrap().status(id),
                Some(McpServerStatus::Failed { .. })
            ),
            "失败必须记成 Failed（HUD 靠它显示），实际：{:?}",
            mgr.lock().unwrap().status(id)
        );
    }

    fn cfg(id: &str) -> McpServerConfig {
        // 命令故意用一个**不存在的程序** —— 这些测只碰"注册表"逻辑，
        // 不 spawn 任何东西（真进程验证走 examples/）。
        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: id.into(),
            name: id.to_uppercase(),
            transport: McpTransport::Stdio {
                command: "__legion_test_no_such_binary__".into(),
                args: vec![],
                env: vec![],
            },
        }
    }

    /// 能真起来的测试夹具 server（python3 + `tests/fixtures/probe_mcp_server.py`）。
    ///
    /// ⚠️ 内置 MCP App 设计已废弃（2026-12-19）—— 测试里要「真能起来的 server」
    /// 就用真 stdio 子进程，不再有进程内内置 server。
    fn probe_fixture(id: &str, name: &str) -> McpServerConfig {
        let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/probe_mcp_server.py");
        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: id.to_string(),
            name: name.to_string(),
            transport: McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                env: vec![],
            },
        }
    }

    /// ⭐ **端到端：`start()` 之后 capability 里真的有成本**（#341）。
    ///
    /// 前面的 `mcp_cost.rs` 测的是纯函数（随便造 `ToolDescriptor`）。
    /// 这条测的是**接线**：`connect()` 有没有真的把 `probe()` 的结果放进 capability。
    ///
    /// ⚠️ 接线断了不会报错 —— 只会 `cost.tools_tokens_est == 0`，
    /// 而 0 和「这个 server 真的不要钱」在 UI 上**长得一模一样**。
    #[test]
    fn start_之后有成本数据() {
        let mut m = McpManager::new();
        m.register(probe_fixture("sw", "sw")).unwrap();
        m.start("sw").unwrap();

        let cap = match m.list().into_iter().next().unwrap().2 {
            McpServerStatus::Ready(cap) => cap,
            other => panic!("应该 Ready，实际：{other:?}"),
        };

        assert!(!cap.tools.is_empty(), "夹具 server 有工具");
        assert!(
            cap.cost.tools_tokens_est > 0,
            "start() 之后成本必须算出来，否则 UI 上「0」会被当成「免费」"
        );
        assert_eq!(
            cap.cost.per_tool.len(),
            cap.tools.len(),
            "per_tool 条数必须跟工具数对上"
        );
        // 四块加起来等于总数（不然 UI 的占比会不对）
        let (n, d, s, o) = cap.cost.breakdown();
        assert_eq!(n + d + s + o, cap.cost.tools_tokens_est);
        // 夹具的工具带中文 description ⇒ description 那块不该是 0
        assert!(d > 0, "夹具的工具都有中文说明，不该算成 0");
    }

    #[test]
    fn register_then_list_is_sorted_and_stopped() {
        let mut m = McpManager::new();
        m.register(cfg("zeta")).unwrap();
        m.register(cfg("alpha")).unwrap();
        let all = m.list();
        // 排序稳定（UI 不跳）
        assert_eq!(all[0].0, "alpha");
        assert_eq!(all[1].0, "zeta");
        assert_eq!(*all[0].2, McpServerStatus::Stopped);
    }

    /// ⚠️ 重名**必须报错**，不能静默覆盖 —— 覆盖会悄悄把别人的配置弄丢。
    #[test]
    fn duplicate_id_is_rejected() {
        let mut m = McpManager::new();
        m.register(cfg("dup")).unwrap();
        assert!(m.register(cfg("dup")).is_err());
        assert_eq!(m.list().len(), 1);
    }

    /// ⭐ **起不来的 server 不该 panic，也不该让别的 server 受影响** ——
    /// 它是"正常情况"（配置写错了而已）。状态落到 `Failed` 供界面显示。
    #[test]
    fn failed_start_records_status_not_panic() {
        let mut m = McpManager::new();
        m.register(cfg("broken")).unwrap();
        let e = m.start("broken").unwrap_err();
        assert!(matches!(e, McpError::Spawn(_)), "应是 Spawn 错，得到 {e:?}");
        assert!(matches!(
            m.status("broken"),
            Some(McpServerStatus::Failed { .. })
        ));
    }

    /// ⭐⭐ **平台域过滤真的生效**（#314 批 4）。
    ///
    /// ## 为什么用「数数量」而不是「检查某个名字不在」
    ///
    /// 第一版我写的是「`*_delete` 不许出现」—— **那条是恒真的**
    /// （夹具 server 本来就没有 delete 工具），删掉过滤逻辑照样绿。
    /// 这就是「断言引用被测常量」那类假测试。
    ///
    /// ⇒ 改成用**已知的 4 个工具**做数量断言：过滤前后条数必须真的变。
    #[test]
    fn mount_会按平台域过滤掉工具() {
        use crate::domain::mcp::ToolFilter;
        // 夹具的 4 个工具：probe_start / probe_read / probe_stop / probe_list
        for (filter, expect) in [
            // 空规则 = 全量
            (ToolFilter::default(), 4),
            // exclude 掉一半
            (
                ToolFilter {
                    include: vec![],
                    exclude: vec!["probe_st*".to_string()],
                },
                2,
            ),
            // include 只留一个
            (
                ToolFilter {
                    include: vec!["probe_start".to_string()],
                    exclude: vec![],
                },
                1,
            ),
            // 全排掉
            (
                ToolFilter {
                    include: vec![],
                    exclude: vec!["probe_*".to_string()],
                },
                0,
            ),
        ] {
            let mut m = McpManager::new();
            let mut c = probe_fixture("x", "x");
            c.tools_filter = filter.clone();
            m.register(c).unwrap();
            m.start("x").unwrap();

            let got = m.mount("x").unwrap().tools.len();
            assert_eq!(
                got, expect,
                "过滤没生效：filter={filter:?} 期望 {expect} 个工具，实际 {got} 个"
            );
        }
    }

    #[test]
    fn mount_before_start_is_error() {
        let mut m = McpManager::new();
        m.register(cfg("x")).unwrap();
        assert!(m.mount("x").is_err());
    }

    /// 没有的 id ⇒ `NoSuchServer`（不是 panic，也不是空）。
    #[test]
    fn unknown_id_is_no_such_server() {
        let mut m = McpManager::new();
        assert!(matches!(m.start("nope"), Err(McpError::NoSuchServer(_))));
        assert!(matches!(m.mount("nope"), Err(McpError::NoSuchServer(_))));
        assert!(matches!(
            m.call_tool("nope", "t", Value::Null),
            Err(McpError::NoSuchServer(_))
        ));
        assert!(m.status("nope").is_none());
    }

    /// 停掉之后配置还在（能再 start），状态回 Stopped。
    #[test]
    fn shutdown_keeps_config() {
        let mut m = McpManager::new();
        m.register(cfg("s")).unwrap();
        let _ = m.start("s"); // 会失败，无所谓
        m.shutdown("s").unwrap();
        assert_eq!(m.status("s"), Some(&McpServerStatus::Stopped));
        assert_eq!(m.list().len(), 1, "配置不该被停掉带走");
    }
}

/// **`set_enabled` —— 人的开关**（#473 / S2）。
///
/// 用测试夹具 server（真 stdio python 子进程）当被测对象。
#[cfg(test)]
mod set_enabled_tests {
    use super::*;
    use crate::domain::mcp::McpTransport;

    fn mgr_with_sw() -> McpManager {
        let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/probe_mcp_server.py");
        let mut m = McpManager::new();
        m.register(McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "sw".to_string(),
            name: "探针".to_string(),
            transport: McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                env: vec![],
            },
        })
        .unwrap();
        m
    }

    /// ⭐ **关掉 ⇒ enabled 变 false 且进程停了。**
    #[test]
    fn 关掉之后进程停了() {
        let mut m = mgr_with_sw();
        m.start("sw").unwrap();
        assert!(matches!(m.status("sw"), Some(McpServerStatus::Ready(_))));

        let cfg = m.set_enabled("sw", false).unwrap();

        assert!(!cfg.enabled, "返回的配置该是关着的");
        assert_eq!(m.is_enabled("sw"), Some(false), "内存里也要是关的");
        assert!(
            matches!(m.status("sw"), Some(McpServerStatus::Stopped)),
            "关掉必须停进程（否则白烧内存）：{:?}",
            m.status("sw")
        );
    }

    /// ⭐⭐ **关掉之后 Entry 还在** —— 不能 unregister。
    ///
    /// 判据：disable 是**软删除**（等价 uninstall，但不删配置）。
    /// 卸载了的话，重启后 load 回来会重新出现 —— 那代码读起来就像
    /// 「disable = 删掉」，下一个人会顺手把配置文件也删了。
    #[test]
    fn 关掉之后条目还在列表里() {
        let mut m = mgr_with_sw();
        m.start("sw").unwrap();
        m.set_enabled("sw", false).unwrap();

        let ids: Vec<&str> = m.list().iter().map(|(id, _, _)| *id).collect();
        assert_eq!(ids, vec!["sw"], "disable 不该把它从注册表摘掉");
    }

    /// **打开 ⇒ enabled 变 true**。进程要不要顺带起，由调用方决定（不是这里）。
    #[test]
    fn 打开只改标志不自动起进程() {
        let mut m = mgr_with_sw();
        m.set_enabled("sw", false).unwrap();
        let cfg = m.set_enabled("sw", true).unwrap();

        assert!(cfg.enabled);
        assert_eq!(m.is_enabled("sw"), Some(true));
        // ⚠️ 这条钉的是**职责边界**：管理器的 set_enabled 只管标志。
        //    「打开时顺带起进程」是**编排层**的事（它才知道要不要容错、
        //    失败要不要算 enable 失败）。
        assert!(
            matches!(m.status("sw"), Some(McpServerStatus::Stopped)),
            "set_enabled(true) 不该自己 start"
        );
    }

    /// 不存在的 id ⇒ 明确报错，不是静默成功。
    #[test]
    fn 不存在的_id_报错() {
        let mut m = mgr_with_sw();
        let err = m.set_enabled("nope", false).unwrap_err();
        // 要能认出是「没这个 server」，而不是别的错
        assert!(
            matches!(err, McpError::NoSuchServer(_)),
            "该报 NoSuchServer，实际：{err:?}"
        );
    }

    /// ⭐ 关两次 / 开两次都不炸（幂等）—— 界面上快速点两下很正常。
    #[test]
    fn 重复开关不炸() {
        let mut m = mgr_with_sw();
        m.start("sw").unwrap();
        m.set_enabled("sw", false).unwrap();
        m.set_enabled("sw", false).unwrap();
        m.set_enabled("sw", true).unwrap();
        m.set_enabled("sw", true).unwrap();
        assert_eq!(m.is_enabled("sw"), Some(true));
    }
}
