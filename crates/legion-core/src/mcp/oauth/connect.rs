//! **把 `begin` / `complete` 装成一台能被界面轮询的状态机**（#1058 阶段 3a-1）。
//!
//! # 为什么需要它（`begin` / `complete` 明明已经有了）
//!
//! [`super::flow`] 那两半是**无状态函数**：调用方得自己拿着 `PendingAuth` 等 5 分钟。
//! 可等这 5 分钟的人在**界面**上，而界面拿不住一个 Rust 对象 ⇒
//! 必须有东西替它拿着，并按 id 回答「现在到哪了」。
//!
//! ```text
//! 点「连接」 ─▶ ① 发现 → ② bind → ③ 注册 → ④ 拼 URL   ⇒ Starting → Pending{auth_url}
//!                    ↓ 界面把 auth_url 交给**系统浏览器**（用户自己的登录态）
//!                    ↓ 这 5 分钟里界面一直在轮询 status()
//! 浏览器跳回调 ─▶ ⑤ 换 token → ⑥ 落盘                  ⇒ 盘上有记录 ⇒ Connected
//! ```
//!
//! # 四条判据（都长在这台机器的形状上，不是文案上）
//!
//! 1. **盘是唯一真相**：「已连接」不存内存标记，每次都读 [`super::store`]。
//!    存副本的话两个来源迟早不一致，而界面信哪个都会错一次。
//! 2. **文件读不出来 ≠ 没登录**（`Failed{Store}`，不是 `Idle`）。理由同
//!    [`super::session::OAuthSession::load`]：退化成「没登录」会让用户白跑一趟
//!    重新授权，而真相（文件截断 / 权限不对）一次都没被说出来。
//! 3. **发起是幂等的**：`Pending` 期间再点一次，返回**同一个 `auth_url`**，
//!    不重新注册、不占第二个端口。连点两下是必然事件，不是边角。
//! 4. **换代**：每次 `begin` 领一个新代号（`gen`），后台线程只在代号没变时才能
//!    写状态。否则一条卡了很久的旧线程会把新一次授权的结果盖掉。
//!
//! # ⚠️ 它**不弹浏览器**，也**不碰 MCP 管理器**
//!
//! 这里只产出 `auth_url`。打开浏览器是界面那条命令（`open_with_default`）——
//! 「用谁的登录态」只能由人决定，agent 代理不了（见 [`super`] 顶部）。
//! 授权成功后要重连哪个 server，走 [`AuthCoordinator::with_notify`] 装的回调，
//! 不在这里写死（机制在 core，策略在边界）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::domain::scope::Scope;
use crate::paths::Roots;

use super::audit::{self, Audit};
use super::error::OAuthError;
use super::flow::{begin as begin_flow, CALLBACK_TIMEOUT};
use super::http::OauthHttp;
use super::loopback::CancelSignal;
use super::revoke::{self, Revocation};
use super::store;

/// 「取消」的结果 —— **三分**，不是布。
///
/// | | 含义 | 界面 |
/// |---|---|---|
/// | `Cancelled` | 真停了一条在飞的 | 回到「要登录」 |
/// | `NotInFlight` | 没有在飞的（已连接 / 早就失败了） | 什么也不用说 |
/// | `Internal` | 我们自己的状态坏了 | 该报 |
///
/// ⚠️ 把 `Internal` 并进 `NotInFlight` 的话，一个真实的 bug 会安静地
/// 表现成「本来就没有在跑的」—— 而用户看到的是「我点了取消，它没反应」。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CancelOutcome {
    Cancelled,
    NotInFlight,
    Internal { detail: String },
}

/// 一次「断开」的完整交代。
///
/// ⚠️ 光一个 `bool removed` 不够：删掉本地票**不等于**撤销了授权（见 [`super::revoke`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DisconnectOutcome {
    /// 本地那张票真删了（`false` = 本来就没有，**幂等，不是错误**）。
    pub removed: bool,
    /// 对方那边撤掉了没有。
    pub revocation: Revocation,
}

/// 一条授权断在**哪一步**。
///
/// ## 为什么必须分类，不能只给一句话
///
/// 同一句「授权没成功」背后是五种完全不同的下一步：
///
/// | 阶段 | 典型成因 | 下一步 |
/// |---|---|---|
/// | [`Stage::Discovery`] | PRM / AS 元数据拿不到、不认 S256 | 查对方文档，别急着重登 |
/// | [`Stage::Bind`] | 本机端口绑不上 | 重试一次，还不行查本机网络栈 |
/// | [`Stage::Waiting`] | 用户关了标签页 / 点了不同意 | **再点一次**（不怪他） |
/// | [`Stage::Exchange`] | code 过期、`invalid_grant` | 重新授权 |
/// | [`Stage::Store`] | 文件写不进 / 读不出来 | 查磁盘和权限 |
///
/// 压成一个字符串，界面就只能说「失败了」—— 等于把五种情况指向同一个错方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Discovery,
    Bind,
    Waiting,
    Exchange,
    Store,
    /// 我们自己的状态坏了（锁被毒化）—— 不是对方的问题，也不该让用户重试。
    Internal,
}

impl OAuthError {
    /// 这个错误断在哪一步 —— **全仓唯一判据**，别在别处按文案匹配。
    pub fn stage(&self) -> Stage {
        match self {
            Self::Network { .. }
            | Self::Timeout { .. }
            | Self::Http { .. }
            | Self::BadDocument { .. }
            | Self::NoRegistration { .. }
            | Self::UnsupportedPkce { .. }
            | Self::DisallowedUrl { .. } => Stage::Discovery,
            Self::LoopbackBind { .. } => Stage::Bind,
            // ⚠️ 这三个都是**人**那边没走完：一个没点，一个点了不同意，一个主动叫停。
            //    都不是对方的故障，也都值得再点一次。
            Self::CallbackTimeout { .. } | Self::Denied { .. } | Self::Cancelled => Stage::Waiting,
            Self::TokenRejected { .. } => Stage::Exchange,
            Self::TokenStore { .. } => Stage::Store,
        }
    }
}

/// 界面要画出来的那个状态。
///
/// ⚠️ **五支，不是四支。** UI 上 `Starting` 和 `Pending` 都显示成「授权中」，
/// 但后端必须分得开：前者还没算出地址（正在跑发现链），后者已经有地址
/// 可以给用户「在浏览器里继续」（同一个 state、同一个端口，还能用）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AuthState {
    /// 内存里没有在飞的授权，盘上也没有记录。
    ///
    /// ⚠️ 这不等于「它不需要登录」—— 那只回答「现在没人授权过」。
    /// 「要不要登录」是探一次才知道的事实（401 + 挑战头），
    /// 见 [`crate::mcp::install::CapabilityOutcome`]。
    Idle,
    /// 正在跑发现链。**还没有地址可给**。
    Starting,
    /// 已经在等用户在浏览器里点。
    Pending {
        #[serde(rename = "authUrl")]
        auth_url: String,
        /// 还剩多少秒。⚠️ **读的时候现算** —— 存死的数字界面不刷新就冻住，
        /// 那是「看起来在动其实冻住」的假象（同 `inFlight.oldestMs` 的纪律）。
        #[serde(rename = "expiresInSecs")]
        expires_in_secs: u64,
    },
    /// 盘上有 token。
    Connected {
        /// 绝对时刻（unix 秒）。`None` = 对方没给 `expires_in`，
        /// **不代表不会过期**。
        #[serde(rename = "expiresAt")]
        expires_at: Option<i64>,
    },
    /// 上一次断在哪一步 + 一句人话。
    Failed {
        stage: Stage,
        message: String,
        /// 「再点一次有没有意义」—— 由阶段决定，不由文案决定。
        retryable: bool,
    },
}

/// 「再点一次『连接』有没有意义」—— **全仓唯一判据**。
///
/// 三个出口（`from_error` / 内存里的槽 / 过期的槽）都只能问这一个函数：
/// 各写一份的话，同一个 `stage` 在界面上会一会儿说能重试一会儿说不能。
///
/// | 阶段 | 再点一次 | 为什么 |
/// |---|---|---|
/// | `Discovery` | ❌ | 对方的文档不对 / 不认 S256 —— 再点一百次也一样 |
/// | `Internal` | ❌ | 我们自己的状态坏了，重试只会把同样的坏状态再走一遍 |
/// | `Bind` | ✅ | 端口被占是本机偶发 |
/// | `Waiting` | ✅ | 人没点完 |
/// | `Exchange` | ✅ | 重来会拿到**新 code**（`invalid_grant` 的那把已经废了）|
/// | `Store` | ✅ | 重来会覆盖那个坏文件 |
fn retryable(stage: Stage) -> bool {
    !matches!(stage, Stage::Discovery | Stage::Internal)
}

impl AuthState {
    fn from_error(e: &OAuthError) -> Self {
        let stage = e.stage();
        Self::Failed {
            stage,
            message: e.summary(),
            retryable: retryable(stage),
        }
    }

    fn poisoned() -> Self {
        Self::Failed {
            stage: Stage::Internal,
            message: "授权状态表被毒化了（上一个线程在持锁时崩了）".to_string(),
            retryable: false,
        }
    }
}

/// 内存里的那份「正在发生什么」。
///
/// ⚠️ 这里**刻意没有 `Connected`** —— 落盘记录是唯一真相（判据 1）。
#[derive(Debug, Clone)]
enum Slot {
    /// 已发起，还在发现链上（网络慢时能挂十几秒）。
    Starting {
        gen: u64,
        since: Instant,
        /// 用户可能在这十几秒里就改主意了 —— 也得能停。
        cancel: CancelSignal,
    },
    /// 地址算出来了，等用户点。
    Pending {
        gen: u64,
        auth_url: String,
        deadline: Instant,
        /// ⚠️ 状态表**必须**拿一份：用户点「取消」时按下去，
        /// 等回调的那条线程才会从 `wait` 里立刻退出来。
        cancel: CancelSignal,
    },
    Failed {
        gen: u64,
        stage: Stage,
        message: String,
    },
}

impl Slot {
    fn gen(&self) -> u64 {
        match self {
            Self::Starting { gen, .. } | Self::Pending { gen, .. } | Self::Failed { gen, .. } => {
                *gen
            }
        }
    }
}

/// 状态表判「等用户超时」之后，**那条线程再多等一会儿**。
///
/// ## 为什么两个时限不相等
///
/// 相等的话「过期的槽」和「线程自己超时」永远同时发生，于是**看门狗那条分支
/// 实际上从不生效** —— 一个从不生效的分支等于没有，而它恰恰是「线程死了」时
/// 唯一的兜底。
///
/// 差一个宽限还有第二个好处：用户在第 301 秒点了同意，回调仍然会被收下并
/// 落盘（`succeeded` 只看代号），不会因为「差 1 秒」白跑一趟。
const CALLBACK_GRACE: Duration = Duration::from_secs(15);

/// 一条授权最多「准备」多久。
///
/// ⚠️ 这个看门狗不是给慢网络用的（发现链每一步自己都有超时），
/// 是给「后台线程死了 / 卡在不返回的系统调用里」用的 —— 没有它，
/// `Starting` 会永远挂着，用户看到的是「授权中」永不结束。
const STARTING_TIMEOUT: Duration = Duration::from_secs(120);

/// 状态变了要告诉边界一声的回调 —— **只传 server id**，不传状态本身。
///
/// # ⚠️ 为什么只传 id、不传状态
///
/// 边界收到通知后要做的是「重连那个 server」和「刷新界面」，两件事都要
/// **自己再查一次**权威状态（`status()` 读盘）。把状态塞进回调参数等于给
/// 真相开第二个出口 —— 而两个出口早晚会不一致（#1219 那单就是这么来的）。
///
/// # ⚠️ 它只在两处被调：授权成功（落盘之后）、断开（删盘之后）
///
/// 不是「状态一变就叫」—— `Starting` / `Pending` / `Failed` 是界面自己轮询
/// 出来的，叫它会变成刷屏式的重连。
pub type NotifyHook = Arc<dyn Fn(&str) + Send + Sync>;

/// 状态表的内部实现 —— 用 `Arc` 共享，好让后台线程也持有它。
struct Inner {
    slots: Mutex<HashMap<String, Slot>>,
    /// 代号发号器（判据 4）。
    seq: AtomicU64,
    /// 等用户点完的上限。生产用 [`CALLBACK_TIMEOUT`]，测试传小的。
    callback_timeout: Duration,
    /// 「正在准备」最多挂多久（看门狗）。生产用 [`STARTING_TIMEOUT`]，测试传小的。
    starting_timeout: Duration,
    /// 状态表判死后，线程再多等多久。生产用 [`CALLBACK_GRACE`]，
    /// 测试要**亲眼看见**「旧线程超时之后想写状态」这段，就把宽限设成 0。
    callback_grace: Duration,
    /// 授权成功 / 断开之后要通知的那个边界动作。
    ///
    /// ⚠️ 参数只能是 **server id**：边界那边自己会去问状态，
    /// 我们别把「连上了吗」当成事实传出去。
    notify: Option<NotifyHook>,
}

impl Inner {
    /// 现在到哪了。先看在飞的，没有再读盘。
    fn status(&self, roots: &Roots, scope: &Scope, server_id: &str) -> AuthState {
        let Ok(mut slots) = self.slots.lock() else {
            return AuthState::poisoned();
        };
        if let Some(slot) = slots.get(server_id).cloned() {
            if let Some(state) = self.expire(&mut slots, server_id, &slot) {
                return state;
            }
            return match slot {
                Slot::Starting { .. } => AuthState::Starting,
                Slot::Pending {
                    auth_url, deadline, ..
                } => AuthState::Pending {
                    auth_url,
                    expires_in_secs: deadline.saturating_duration_since(Instant::now()).as_secs(),
                },
                Slot::Failed { stage, message, .. } => AuthState::Failed {
                    stage,
                    message,
                    retryable: retryable(stage),
                },
            };
        }
        drop(slots);
        on_disk(roots, scope, server_id)
    }

    /// 过期的就地判死（返回它该报的那个状态）。
    ///
    /// ⚠️ **就地改**而不是只返回一个「假装过期」的值：不改的话 `begin`
    /// 会看到一个永远不过期的 `Starting`，于是「重试」永远被幂等挡回去。
    fn expire(
        &self,
        slots: &mut HashMap<String, Slot>,
        server_id: &str,
        slot: &Slot,
    ) -> Option<AuthState> {
        let now = Instant::now();
        let (stage, message) = match slot {
            Slot::Starting { since, .. } if now.duration_since(*since) > self.starting_timeout => (
                Stage::Internal,
                "准备了太久还没拿到授权地址，后台那条线程可能已经死了".to_string(),
            ),
            Slot::Pending { deadline, .. } if now >= *deadline => (
                Stage::Waiting,
                format!(
                    "等你确认等了 {} 秒还没回调 —— 浏览器那页可能被关掉了",
                    self.callback_timeout.as_secs()
                ),
            ),
            _ => return None,
        };
        slots.insert(
            server_id.to_string(),
            Slot::Failed {
                gen: slot.gen(),
                stage,
                message: message.clone(),
            },
        );
        Some(AuthState::Failed {
            stage,
            message,
            retryable: retryable(stage),
        })
    }

    /// 这个 id 现在算不算「在飞」（判据 3 的判定），顺便把过期的清掉。
    fn alive(&self, slots: &mut HashMap<String, Slot>, server_id: &str) -> Option<AuthState> {
        let slot = slots.get(server_id)?.clone();
        if self.expire(slots, server_id, &slot).is_some() {
            return None; // 过期 ⇒ 当作不在飞，允许重新发起
        }
        Some(match slot {
            Slot::Starting { .. } => AuthState::Starting,
            Slot::Pending {
                auth_url, deadline, ..
            } => AuthState::Pending {
                auth_url,
                expires_in_secs: deadline.saturating_duration_since(Instant::now()).as_secs(),
            },
            Slot::Failed { .. } => return None,
        })
    }

    /// 换成 `Pending`；**代号不对就返回 `false`**（判据 4）。
    ///
    /// `cancel` 是后台那条线程交出来的同一个信号 —— 存进槽里，用户点「取消」
    /// 时才能按下去（状态表自己造一个新的就按不到那条线程了）。
    fn mark_pending(
        &self,
        server_id: &str,
        gen: u64,
        auth_url: String,
        cancel: CancelSignal,
    ) -> bool {
        let Ok(mut slots) = self.slots.lock() else {
            return false;
        };
        match slots.get(server_id) {
            Some(slot) if slot.gen() == gen => {
                slots.insert(
                    server_id.to_string(),
                    Slot::Pending {
                        gen,
                        auth_url,
                        deadline: Instant::now() + self.callback_timeout,
                        cancel,
                    },
                );
                true
            }
            // 被换代了 / 被 disconnect 抹掉了 ⇒ 这条线程的结果作废。
            _ => false,
        }
    }

    /// 成功：把内存那份抹掉（盘上已经有记录了 ⇒ 状态自然变成 `Connected`），
    /// 再通知边界去重连。
    fn succeeded(&self, server_id: &str, gen: u64) {
        if let Ok(mut slots) = self.slots.lock() {
            match slots.get(server_id) {
                Some(slot) if slot.gen() == gen => {
                    slots.remove(server_id);
                }
                _ => return,
            }
        } else {
            return;
        }
        self.fire(server_id);
    }

    fn fail(&self, server_id: &str, gen: u64, e: &OAuthError) {
        // ⚠️ 这里**不需要**为「取消」开特例。
        //
        // 看起来应该挡一下（否则用户主动停一把，界面上多一条 Failed），
        // 但实际上取消走的两条路（`cancel` / `disconnect`）**都先把槽删了**，
        // 于是下面那个 `slots.get` 直接返回 `None`，什么也写不进去。
        //
        // 我最初写了个 `if matches!(e, Cancelled) { return }`，然后发现
        // 把它删掉之后所有判据都还是绿的 —— 那就是一条**永远不会执行**的分支。
        // 没有判据能守的防御，等于一段没人验证的代码。
        let Ok(mut slots) = self.slots.lock() else {
            return;
        };
        match slots.get(server_id) {
            Some(slot) if slot.gen() == gen => {
                slots.insert(
                    server_id.to_string(),
                    Slot::Failed {
                        gen,
                        stage: e.stage(),
                        message: e.summary(),
                    },
                );
            }
            _ => {}
        }
    }

    /// ⚠️ 一定要在**锁外**调（回调查状态会再取锁 ⇒ 自锁死）。
    fn fire(&self, server_id: &str) {
        if let Some(f) = &self.notify {
            f(server_id);
        }
    }
}

/// 盘上那份记录说了什么（判据 1 / 2）。
fn on_disk(roots: &Roots, scope: &Scope, server_id: &str) -> AuthState {
    let dir = store::dir_for(roots, scope);
    match store::load(&dir, server_id) {
        Ok(Some(rec)) => AuthState::Connected {
            expires_at: rec.tokens.expires_at,
        },
        Ok(None) => AuthState::Idle,
        // ⚠️ 读不出来**不是** `Idle`（判据 2）。
        Err(e) => AuthState::from_error(&e),
    }
}

/// 一台**按 server id** 记住「授权走到哪了」的机器。
///
/// ⚠️ 全进程只该有一个（放在 tauri 的 state 里）。每次新建一个的话，
/// 判据 3（连点两下不重复注册）不成立。
///
/// `Clone` 只是克隆一个 `Arc` —— 所有克隆看到的是同一张表。
#[derive(Clone)]
pub struct AuthCoordinator {
    inner: Arc<Inner>,
}

impl Default for AuthCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthCoordinator {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                slots: Mutex::new(HashMap::new()),
                seq: AtomicU64::new(1),
                callback_timeout: CALLBACK_TIMEOUT,
                starting_timeout: STARTING_TIMEOUT,
                callback_grace: CALLBACK_GRACE,
                notify: None,
            }),
        }
    }

    /// 测试用：把「等用户」的上限缩短到能在一个用例里跑完。
    ///
    /// ⚠️ 只缩短**等回调**那一段（人那侧），不碰发现链自己的超时。
    pub fn with_callback_timeout(mut self, d: Duration) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("刚 new 出来的 coordinator 不该被共享")
            .callback_timeout = d;
        self
    }

    /// 测试用：把「正在准备」的看门狗缩到能在一个用例里跑完。
    pub fn with_starting_timeout(mut self, d: Duration) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("刚 new 出来的 coordinator 不该被共享")
            .starting_timeout = d;
        self
    }

    /// 测试用：把「判死之后还多等多久」设成 0，好在一个用例里
    /// 亲眼看见旧线程超时之后**试图**写状态那一下。
    pub fn with_callback_grace(mut self, d: Duration) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("刚 new 出来的 coordinator 不该被共享")
            .callback_grace = d;
        self
    }

    /// 装上「状态变了要告诉边界」的那个回调（授权成功 / 断开各一次）。
    pub fn with_notify(mut self, f: NotifyHook) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("刚 new 出来的 coordinator 不该被共享")
            .notify = Some(f);
        self
    }

    /// **现在到哪了** —— 界面轮询的就是这条。
    pub fn status(&self, roots: &Roots, scope: &Scope, server_id: &str) -> AuthState {
        self.inner.status(roots, scope, server_id)
    }

    /// **发起一次授权** —— 立刻返回，不等用户。
    ///
    /// ## 幂等（判据 3）
    ///
    /// 已经在 `Starting` / `Pending` 就返回现在这个状态，**不重新发起**。
    /// 重新发起会再绑一个端口、再注册一个 client，而**旧的那个还活着**
    /// （两条线程都在等回调，用户那次回调只会打中其中一条）。
    ///
    /// ## `prm_url` 是**数据**
    ///
    /// 它来自 `401` 的 `WWW-Authenticate: … resource_metadata="…"`，是对方说的。
    /// ⚠️ 别在这里拿 `mcp.url` 或 origin 去拼 —— 那是猜（同
    /// [`super::flow::begin`] 删掉 `resource` 参数的理由）。
    pub fn begin(&self, roots: &Roots, scope: &Scope, server_id: &str, prm_url: &str) -> AuthState {
        let inner = Arc::clone(&self.inner);

        // ── ① 幂等判定 + 占位：**同一把锁里做完**，否则两次连点会各起一条线程
        let (gen, cancel) = {
            let Ok(mut slots) = inner.slots.lock() else {
                return AuthState::poisoned();
            };
            if let Some(state) = inner.alive(&mut slots, server_id) {
                return state;
            }
            let gen = inner.seq.fetch_add(1, Ordering::SeqCst);
            // ⚠️ 信号在**占位时**就建好：用户可以在发现链还没跑完时就点取消，
            //    那条线程拿着同一个信号，一进 `wait` 就立刻看到它。
            let cancel = CancelSignal::new();
            slots.insert(
                server_id.to_string(),
                Slot::Starting {
                    gen,
                    since: Instant::now(),
                    cancel: cancel.clone(),
                },
            );
            (gen, cancel)
        };

        // ── ② 后台跑（发现链是网络活，不能堵着 IPC 线程）
        std::thread::spawn({
            let id = server_id.to_string();
            let prm = prm_url.to_string();
            let roots = roots.clone();
            let scope = scope.clone();
            move || run(inner, roots, scope, id, prm, gen, cancel)
        });

        AuthState::Starting
    }

    /// **取消**一条在飞的授权 —— 用户点了「取消」。
    ///
    /// # 它真的做了两件事
    ///
    /// 1. 把槽删掉（界面马上回到「要登录」）；
    /// 2. **按下去那个信号** —— 后台那条线程从 `LoopbackListener::wait` 里立刻退出来，
    ///    端口跟着 `Drop` 释放。
    ///
    /// ⚠️ 只做 ① 的后果：界面写着「已取消」，而端口还占着、线程还活着、最多再等 5 分钟。
    /// 那就是「界面说的和实际干的两件事」。
    pub fn cancel(&self, server_id: &str) -> CancelOutcome {
        let Ok(mut slots) = self.inner.slots.lock() else {
            return CancelOutcome::Internal {
                detail: "授权状态表被毒化了（上一个线程在持锁时崩了）".to_string(),
            };
        };
        match slots.remove(server_id) {
            Some(Slot::Pending { cancel, .. }) | Some(Slot::Starting { cancel, .. }) => {
                cancel.cancel();
                CancelOutcome::Cancelled
            }
            // 已失败 / 压根没有 —— 没有在飞的东西可停（**幂等，不是错误**）。
            _ => CancelOutcome::NotInFlight,
        }
    }

    /// **断开** —— 删掉落盘记录、抹掉内存里那份、并**尽力撤销**对方的授权。
    ///
    /// # 三个动作，顺序不能反
    ///
    /// ```text
    /// ① 读票（撤销要用它的 token）
    /// ② 删本地 + 停掉在飞的 + 通知边界   ← 断开是用户的意图，不等网络
    /// ③ 尽力撤销（失败只影响报告，不影响「已断开」这个事实）
    /// ```
    ///
    /// ⚠️ 反过来的问题：网络一慢，用户点了「断开」界面却一直停在「已连接」。
    ///
    /// ⚠️ 删文件**不会**让已经连上的那条连接失效（它内存里还握着 token）；
    /// 所以这里必须 `notify` 一次，让边界把连接重建 —— 否则界面上写着
    /// 「未连接」，实际那条连接还能用，下次刷新又是一头雾水。
    pub fn disconnect(
        &self,
        roots: &Roots,
        scope: &Scope,
        server_id: &str,
    ) -> Result<DisconnectOutcome, OAuthError> {
        let dir = store::dir_for(roots, scope);

        // ① 先读票 —— 撤销要用它的 token。
        //
        // ⚠️ 读不出来 **不能** 就断不掉了：文件坏了正是最该断开的时候。
        //    所以这里的错误不往外抛，而是换成一句如实的「没法撤销」。
        let (rec, notes) = match store::load(&dir, server_id) {
            Ok(r) => (r, None),
            Err(e) => (None, Some(format!("落盘记录读不出来（{e}）"))),
        };

        // ② 删本地 + 停掉在飞的 + 通知边界
        //
        // ⚠️ 这里失败**也要落审计**（#1237 ①）：断开本身就失败了，是最该能查的一种。
        //    但它**不是**「撤销没发出去」—— 压根还没走到那一步，所以用 `NotAttempted`。
        let removed = match store::clear(&dir, server_id) {
            Ok(r) => r,
            Err(e) => {
                audit::emit(&Audit::Disconnected {
                    server: server_id.to_string(),
                    // 票读到了就带上它 —— 「哪个 client 的票删不掉」是个具体得多的问题。
                    client: audit::mark_client(rec.as_ref().map(|r| r.client_id.as_str())),
                    removed: false,
                    revocation: Revocation::NotAttempted {
                        detail: format!("删本地票就失败了，还没到撤销那步：{e}"),
                    },
                });
                return Err(e);
            }
        };
        if let Ok(mut slots) = self.inner.slots.lock() {
            // 顺便把一条在飞的也停掉 —— 否则「断开」之后那条线程还在等回调，
            // 而它等到了会把票又写回去（用户刚说不要）。
            if let Some(Slot::Pending { cancel, .. }) | Some(Slot::Starting { cancel, .. }) =
                slots.remove(server_id)
            {
                cancel.cancel();
            }
        }
        self.inner.fire(server_id);

        // ③ 尽力撤销
        //
        // ⚠️ 先把 client 指纹和**脱敏用的票原文**算出来 —— 下面那个 `match`
        //    会把 `rec` move 走，之后就拿不到了。
        let client_mark = audit::mark_client(rec.as_ref().map(|r| r.client_id.as_str()));
        let (secret_at, secret_rt) = match rec.as_ref() {
            Some(r) => (
                r.tokens.access_token.clone(),
                r.tokens.refresh_token.clone().unwrap_or_default(),
            ),
            None => (String::new(), String::new()),
        };
        let revocation = match (notes, rec) {
            // 票没读到：删是删了，但不知道里面写了什么，也就没法去撤。
            (Some(note), _) => Revocation::NotAttempted {
                detail: format!("{note}；本地票已删掉，但没法帮你撤销——去对方那边手动删掉这个应用"),
            },
            (None, None) => Revocation::NotAttempted {
                detail: "本来就没有票（幂等）".to_string(),
            },
            (None, Some(rec)) => match rec.revocation_endpoint {
                None => Revocation::NotAttempted {
                    detail:
                        "这张票里没有撤销端点（旧版记的，或对方没提供）——去对方那边手动删掉应用"
                            .to_string(),
                },
                Some(endpoint) => {
                    let (token, hint) = revoke::pick_token(
                        &rec.tokens.access_token,
                        rec.tokens.refresh_token.as_deref(),
                    );
                    revoke::revoke(&OauthHttp::new(), &endpoint, &rec.client_id, token, hint)
                }
            },
        };

        // ⭐ 审计（#1237 ①）：断开这条路原来**一行都不写**，事后只能问用户
        //    「界面写的是哪句」。这一条要能回答三个问题：本地删了没、对方撤了没、
        //    用的是哪个 client（复用路径出问题时能看出来）。
        //
        // ⚠️ `revocation` 里的 `detail` 是**撤销端点回的自由文本**（截 200 字符）。
        //    对方照样可能把 `token` 回显在里面 ⇒ 落日志的那一份必须先脱敏。
        //    而**返回给用户**那份要原文（那是可行动信息）—— 两个出口、两种要求。
        let secrets: [&str; 2] = [secret_at.as_str(), secret_rt.as_str()];
        audit::emit(&Audit::Disconnected {
            server: server_id.to_string(),
            client: client_mark,
            removed,
            revocation: audit::redact_revocation(revocation.clone(), &secrets),
        });

        Ok(DisconnectOutcome {
            removed,
            revocation,
        })
    }
}

/// 后台那条线程：发起 → 等回调 → 换 token → 落盘。
fn run(
    inner: Arc<Inner>,
    roots: Roots,
    scope: Scope,
    id: String,
    prm: String,
    gen: u64,
    cancel: CancelSignal,
) {
    let pending = match begin_flow(&roots, &scope, &id, &prm, cancel) {
        Ok(p) => p,
        Err(e) => {
            inner.fail(&id, gen, &e);
            return;
        }
    };

    // ⚠️ 先登记地址，再进 `complete` —— 界面必须能在**用户点头之前**拿到
    //    那个 URL（这正是「两段式」的全部意义）。
    //
    //    顺便把线程自己手里的取消信号交出去：状态表拿着它，用户点「取消」
    //    时才能把下面那句 `complete` 从阻塞里叫醒。
    if !inner.mark_pending(
        &id,
        gen,
        pending.auth_url().to_string(),
        pending.cancel_signal(),
    ) {
        // 被换代了 / 被 disconnect 抹掉了 / 被 cancel 了。丢掉 `pending`
        // （Drop 会关端口），别再等回调 —— 否则就有一条线程白占端口和 5 分钟。
        return;
    }

    // ⚠️ 比状态表那个上限多等 `callback_grace` —— 见 [`CALLBACK_GRACE`] 的说明。
    match pending.complete(inner.callback_timeout + inner.callback_grace) {
        Ok(_rec) => inner.succeeded(&id, gen),
        // ⚠️ 取消单独写一支，不是为了「改行为」（走 `fail` 也一样，槽已经没了），
        //    而是为了让人一眼看出「用户主动停掉」在这里是条正常路。
        Err(OAuthError::Cancelled) => {}
        Err(e) => inner.fail(&id, gen, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner() -> Inner {
        Inner {
            slots: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(1),
            callback_timeout: Duration::from_secs(300),
            starting_timeout: Duration::from_secs(120),
            callback_grace: Duration::from_secs(15),
            notify: None,
        }
    }

    fn pending_url(slot: &Slot) -> Option<&str> {
        match slot {
            Slot::Pending { auth_url, .. } => Some(auth_url),
            _ => None,
        }
    }

    /// **代号守卫（判据 4）**：旧线程算完发现链时，如果这个 id 已经换代了，
    /// 它**不许**把地址写进状态表。
    ///
    /// ## 为什么这条必须单独钉
    ///
    /// 端到端很难造出这个时序：`begin` 是幂等的，所以在飞的授权期间根本
    /// 不会出现新代号；只有「看门狗判死 → 用户重点一次」才换代，而那时候
    /// 旧线程通常还卡在发现链的 10 秒超时里 —— 一个端到端用例要等十几秒，
    /// 而且靠时序撞。这里直接调那两个私有方法，快且确定。
    #[test]
    fn 换代之后旧线程不许写地址() {
        let me = inner();
        // 旧线程：gen 1，正在准备
        me.slots.lock().unwrap().insert(
            "srv".into(),
            Slot::Starting {
                gen: 1,
                since: Instant::now(),
                cancel: CancelSignal::new(),
            },
        );
        // 用户重点一次 ⇒ 换代成 2
        me.slots.lock().unwrap().insert(
            "srv".into(),
            Slot::Starting {
                gen: 2,
                since: Instant::now(),
                cancel: CancelSignal::new(),
            },
        );

        assert!(
            !me.mark_pending("srv", 1, "http://old".into(), CancelSignal::new()),
            "gen 1 的线程不许写进 gen 2 的槽"
        );
        let slots = me.slots.lock().unwrap();
        assert!(
            pending_url(&slots["srv"]).is_none(),
            "状态表不该被旧线程改成 Pending，实际 {:?}",
            slots["srv"]
        );
    }

    /// **代号守卫（失败那一半）**：旧线程的失败**不许**盖掉新一代的地址。
    ///
    /// 这条比上一条更要紧：用户已经拿到新地址、正在浏览器里点，旧线程
    /// 一句「超时」会把界面从「等你点」翻成「失败了」。
    #[test]
    fn 换代之后旧线程的失败不许盖掉新地址() {
        let me = inner();
        me.slots.lock().unwrap().insert(
            "srv".into(),
            Slot::Starting {
                gen: 2,
                since: Instant::now(),
                cancel: CancelSignal::new(),
            },
        );
        assert!(me.mark_pending("srv", 2, "http://new".into(), CancelSignal::new()));

        me.fail("srv", 1, &OAuthError::CallbackTimeout { waited_secs: 1 });

        let slots = me.slots.lock().unwrap();
        assert_eq!(
            pending_url(&slots["srv"]),
            Some("http://new"),
            "旧代的失败把新地址盖掉了，实际 {:?}",
            slots["srv"]
        );
    }

    /// **代号守卫（成功那一半）**：旧线程的成功不许把新一代的槽清掉。
    ///
    /// ⚠️ 这条不写的话，「`succeeded` 不判代号」这个错法只在
    /// 「旧的成功来得比新的晚」这个罕见时序下才露头 —— 而它一露头就是
    /// 「界面莫名其妙变回未连接」。
    #[test]
    fn 换代之后旧线程的成功不许清掉新槽() {
        let me = inner();
        me.slots.lock().unwrap().insert(
            "srv".into(),
            Slot::Starting {
                gen: 2,
                since: Instant::now(),
                cancel: CancelSignal::new(),
            },
        );
        assert!(me.mark_pending("srv", 2, "http://new".into(), CancelSignal::new()));

        me.succeeded("srv", 1);

        let slots = me.slots.lock().unwrap();
        assert!(
            slots.contains_key("srv"),
            "旧代成功把新一代的槽清掉了（界面会变回「未连接」）"
        );
    }
}
