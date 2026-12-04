//! **账户域** —— 用户的账号信息（余额 / 用量 / 设备）。
//!
//! ## ⭐ 为什么它属于**平台**而不是某个 agent
//!
//! 账户是**用户**的，全体 agent 共用同一个账号 ⇒ **不跨房间**
//! （AGENTS.md D8 准入线）⇒ 够格进平台工具集，而不需要授权表盯着。
//!
//! ## ⚠️ 数据源现状（2026-11-16 更新）
//!
//! 之前这里写的是「还没有真数据源」。现在有了 —— 但它是**注入的**：
//!
//! ```text
//! legion-ides 的 DgcAccount  ──impl──>  AccountSource（本文件）──> current()
//!                                                              ├─> IPC  get_account
//!                                                              └─> tool legion_account
//! ```
//!
//! ⚠️ **trait 定义在这里（core），实现放在 ides** —— 依赖方向决定的：
//! `legion-ides → legion-core`，反过来就废了。（跟 `CredentialSource` 同一个形状。）
//!
//! ⚠️ **没装数据源时仍然是「未登录」** —— 那是诚实答案，不是占位。
//! 测试 / 纯 core 场景本来就不该联网。
//!
//! ## ⚠️ **不许用 0 冒充「不知道」**
//!
//! | 情况 | `balance` |
//! |---|---|
//! | 未登录 | `None`（界面显示「—」） |
//! | 已登录但没拿到数据 | `None` |
//! | 真的一分没有 | `Some(0)` |
//!
//! 三者必须能分开 —— 混成一个 0，用户会以为「我的额度被清零了」。
//!
//! ## 三态是**推出来的**，不是存的
//!
//! 前端 `lib/account/model.ts` 的 `quotaLevel()` 是同一套判据；
//! 这里给 [`QuotaLevel`] 只为了让 agent tool 返回时有个词可说。
//! ⚠️ **阈值只在一处定义**（前端那个 0.9）—— 这里不重复一份。

use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// 账户信息（跨 IPC 的形状）。
///
/// ⚠️ 字段全 `Option`：**未知就是未知**，不要用默认值冒充事实。
///
/// # ⚠️⚠️ 为什么必须有 `rename_all = "camelCase"`（#656）
///
/// ## 契约在前端，以它为准
///
/// `crates/legion-webui/src/lib/account/model.ts` 声明的是：
///
/// ```ts
/// export type AccountInfo = {
///   signedIn: boolean;
///   usedToday: number | null;
///   monthlyQuota: number | null;
///   ...
/// };
/// ```
///
/// 而 IPC 适配器**只转命令名，不转返回值字段**：
///
/// ```ts
/// // ipc/naming.ts —— 注释明写「现在只保留 toSnake（命令名要转）」
/// // ipc/tauri-adapter.ts:49
/// invoke(toSnake(cmd), args)      // ← 返回值原样给前端
/// ```
///
/// ⇒ 没有这行 `rename_all` 的话，Rust 的 `signed_in` 落到前端就是
/// `signed_in`，而 TS 读的是 `signedIn` ⇒ **读出 `undefined`**。
///
/// ## 为什么这种错特别难发现
///
/// | 症状 | 看起来像 |
/// |---|---|
/// | 字段是 `undefined` | 「后端没返回这个字段」 |
/// | 界面上显示空白 | 「功能还没做」 |
///
/// **不报错，不崩，就是悄悄错。** 而且 TS 拦不住 —— 两边各自都"对"，
/// 只有真的序列化一次才能发现对不上（所以下面有 `过桥字段是_camelCase` 测试）。
///
/// ## 哪些字段当时"看起来正常"
///
/// `name` / `email` / `provider` / `balance` 是**单字**，snake 与 camel 同形，
/// 所以恰好能读到 —— 这正是 bug 能活这么久的原因：余额一直显示对，
/// 于是没人怀疑字段名有问题，只当"后端没那些数据"。
///
/// ## 先例（历史：这个问题提过两次才算数）
///
/// `src-tauri/src/auth_cmds.rs:540` 的 `AuthState` **早就是** camelCase，
/// 旁边还立了测试 `auth_state_字段名是_camel_case_风格`（:1220）。
/// 它当时的注释里写着「跟 `AccountInfo` 的 snake_case **不同**」——
/// 说明这事儿一直有人知道，只是没人负责（那是 core，不在写 auth 的人的盘子里）。
///
/// ⚠️ **那句话现在已改掉**（本 PR 同一个 followup 里）。如果你在别处还看到
/// 「`AccountInfo` 是 snake_case」这种说法，那是**过时资料**，别照着它推理。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    /// 登录状态 —— 唯一能区分三态的根本事实
    pub signed_in: bool,
    /// 显示名（未登录 = None）
    pub name: Option<String>,
    /// 邮箱（⚠️ **界面显示用；agent tool 不给**）
    pub email: Option<String>,
    /// 登录方式（"GitHub" / "邮箱" …）
    pub provider: Option<String>,
    /// 积分余额
    pub balance: Option<i64>,
    /// 今日已用积分
    pub used_today: Option<i64>,
    /// 本月已用积分
    pub used_this_month: Option<i64>,
    /// 本月额度上限（None = 无限 / 未知）
    pub monthly_quota: Option<i64>,
    /// 已登录设备数
    pub device_count: Option<i64>,
}

impl AccountInfo {
    /// 未登录 —— 没装数据源、或数据源说「没有 session」时的答案。
    pub fn signed_out() -> Self {
        Self {
            signed_in: false,
            name: None,
            email: None,
            provider: None,
            balance: None,
            used_today: None,
            used_this_month: None,
            monthly_quota: None,
            device_count: None,
        }
    }
}

/// 三态的**词**（给 tool 返回用）。
///
/// ⚠️ 判定逻辑在前端（`quotaLevel`），这里只有标签 ——
/// 阈值不许在两个地方各写一份。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuotaLevel {
    /// 未登录 / 数据没接上
    Unknown,
    Ok,
    Low,
    Out,
}

// ═══════════════════════ LLM 401 归因 ═══════════════════════

/// ⭐ **一次 LLM 调用返回 401 的真正原因**（#621）。
///
/// # 为什么这个类型在 core
///
/// 它跨 IPC 边界（壳要把它转给前端），而**跨边界的东西形状该由 core 定** ——
/// 跟 [`AccountInfo`] 同一个理由。具体「怎么查出来」在 ides 的 `DgcAccount`。
///
/// # 为什么必须区分这四态
///
/// New API 对「**额度耗尽**」和「**key 失效**」返回**完全相同**的 401：
///
/// ```json
/// {"error":{"code":"","message":"Invalid token","type":"new_api_error"}}
/// ```
///
/// ⚠️⚠️ 所以**绝不能**「见 401 就重新申请 key」—— dgc 设计上 **key 永不更换**
/// （充值只改令牌额度，不换 key），重取还是同一把，还是 401 ⇒ **死循环**。
///
/// | 变体 | 用户该做什么 | 能自动重试吗 |
/// |---|---|---|
/// | [`Self::QuotaExhausted`] | 去充值 | ❌ 重试多少次都还是 401 |
/// | [`Self::MirrorLagging`] | 等几秒（刚充值） | ✅ 可以 |
/// | [`Self::KeyInvalid`] | 重新登录 | ❌ |
/// | [`Self::Unknown`] | 看具体消息 | ❓ 取决于原因 |
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LlmAuthIssue {
    /// 余额不足 —— **不要重取 key**（重取还是同一把，还是 401）。
    QuotaExhausted { balance: i64 },
    /// 镜像滞后：账户已充值，但 New API 那边的额度还没同步 —— 等几秒重试。
    MirrorLagging { remain_quota: i64 },
    /// key 真有问题（被撤销 / 额度正常却仍 401）—— 这才考虑重新登录。
    KeyInvalid,
    /// 诊断不出来（网络、服务端故障、尚未申请令牌）—— 别硬给结论。
    ///
    /// ⚠️ 这个分支的存在本身就是判据：**诊断失败时不要假装诊断成功**。
    Unknown { why: String },
}

impl LlmAuthIssue {
    /// 给用户看的一句话（**说清「该做什么」，不只说「哪里错了」**）。
    pub fn advice(&self) -> &'static str {
        match self {
            Self::QuotaExhausted { .. } => "积分不足，请充值后再试（重新登录解决不了这个问题）",
            Self::MirrorLagging { .. } => "充值尚未同步到网关，请等几秒后重试",
            Self::KeyInvalid => "LLM 令牌无效，请重新登录",
            Self::Unknown { .. } => "无法判断原因，请查看日志中的详细信息",
        }
    }
}

impl std::fmt::Display for LlmAuthIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::QuotaExhausted { balance } => {
                write!(f, "账户额度不足（余额 {balance}），请充值后再试")
            }
            Self::MirrorLagging { remain_quota } => write!(
                f,
                "充值尚未同步到 LLM 网关（remain_quota={remain_quota}），请稍后重试"
            ),
            Self::KeyInvalid => write!(f, "LLM 令牌无效，请重新登录"),
            Self::Unknown { why } => write!(f, "无法判断 LLM 401 的原因：{why}"),
        }
    }
}

// ═══════════════════════ 充值支付 ═══════════════════════
//
// 契约：digitego-cloud `docs/contracts.md §2.4`。三个端点：
//
//     GET  /v1/payment/plans            免鉴权，档位列表
//     POST /v1/payment/orders           JWT，下单 → pay_url
//     GET  /v1/payment/orders/{no}      JWT，查单（轮询判结果）
//
// ⚠️ **这里只定义形状，不含任何 HTTP**。谁发请求在 ides 的 `DgcAccount`。
// 跟 [`LlmAuthIssue`] 同一个理由：跨 IPC 边界的东西，形状该由 core 定。

/// 一个积分档位（`GET /v1/payment/plans` 的一项）。
///
/// ⚠️ **`amount_yuan` / `unit_price_yuan` 是服务端给的展示串，直接显示**。
/// 客户端**不自己算钱** —— 契约 §三③。哪怕「¥100 除以 1000 = ¥0.1」看起来
/// 毫无歧义，也不算：算钱的地方只要有两处，早晚会漂。
///
/// ⚠️⚠️ **名字里的 `yuan` 不是币种声明**（2026-12-04，#1365）。
/// dgc 按请求 IP 下发本区域档位：国内 IP 拿到 `¥5`，海外 IP 拿到 `$5`，
/// 而字段名没变（dgc 的纪律是「只加不改」）。所以：
/// **别按名字假设币种，也别拿它做算术** —— 两个理由各自都够。
///
/// 服务端还会回一个 `currency`（`"CNY"` / `"USD"`，dgc `AREA_CURRENCY` 就这两个值），
/// **本结构故意不建模**：现在没有任何一处要按币种分支，加一个没人读的字段
/// 等于多一份事实源。真要分支时再加 `Option<String>`。
///
/// ⚠️ 但**别把它当「通道」的代理**（ten 2026-12-04 核过 `PlanOut`）：档位响应里
/// 根本没有 `gateway` 字段（它只在 `OrderOut` 上），只有 `intl → paddle` 是固定表，
/// `cn` 走的是**配置**（`payment_gateway`，dev=fake / 生产=alipay）。
/// ⇒ 「选了档就能写出通道名」是配置现状，不是契约 —— 把它写进文案，
/// 改配置那天文案就撒谎，而且**不会有测试红**。按钮因此只说中性话（`payAction`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
// ⚠️ **必须显式 camelCase**：IPC 回来的字段是 serde 原样，前端契约用 camelCase。
//    不写的话 `amount_yuan` 到前端就是 `amount_yuan`，而 TS 类型写的是
//    `amountYuan` —— 字段静默变 `undefined`，界面上显示空白而不是报错。
//    （同族问题见 `AccountInfo`：它没写 rename_all，前端却在用 `signedIn`。）
#[serde(rename_all = "camelCase")]
pub struct PaymentPlan {
    /// 档位标识（下单时原样回传，`POST /orders {"plan_code": ...}`）。
    pub code: String,
    /// 展示名，如「标准包」。
    pub name: String,
    /// 积分数量。
    pub credits: i64,
    /// 售价（**分**）。整数，服务端用整数运算，我们只透传。
    pub amount_cents: i64,
    /// 售价展示串，如 `¥100` / `$5`（**直接显示，别重算**；名字里的 `yuan` 不作数）。
    pub amount_yuan: String,
    /// 每积分单价展示串，如 `¥0.10` / `$0.10`（**直接显示，别重算**）。
    pub unit_price_yuan: String,
}

/// 订单状态。
///
/// # ⚠️ 为什么「未知」必须是一个显式变体，而不是 `_ => Pending`
///
/// 契约目前只有 `<pending|paid|expired|refunded>` 四个值，但**服务端会加**。
/// 如果这里写 `_ => Pending`，服务端某天加一个 `held`：
///
/// ```text
/// 用户付了钱 → 服务端 status=held → 客户端算成 pending
///            → 界面一直「等待支付确认」转圈
///            → 轮询到 expires_at 超时 → 显示「订单已过期，没有扣钱」
///            → 用户以为钱丢了，去重复付款
/// ```
///
/// 这是**静默故障**：不当场炸，而是悄悄错。（同 Gitea `cancelled` 那次：
/// 「没有一条说不通过」被读成「全部通过」。）
///
/// ⇒ 白名单匹配 + [`Self::Unknown`] 兜底，且**把原始串带出来**给用户看。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrderStatus {
    /// 已下单未付款（正常中间态，要轮询）。
    Pending,
    /// **已付款且已入账** —— 唯一可信的成功判据。
    ///
    /// ⚠️ 只来自 `GET /orders/{no}`。「浏览器回跳」「用户点了我付完了」
    /// 「收到 notify」都不算 —— 契约铁律②。
    Paid,
    /// 超时未付款，已关闭（**没扣钱**，可以重新下单）。
    Expired,
    /// 已退款（钱已退回原渠道）。
    Refunded,
    /// 服务端给了一个我们还认不出的状态。
    ///
    /// ⚠️ `raw` 必须原样带到界面 —— 报障时「服务端到底返回了什么」
    /// 是唯一能查下去的线索，藏起来就没人知道了。
    Unknown {
        /// 服务端返回的原始 `status` 字符串。
        raw: String,
    },
}

impl OrderStatus {
    /// 服务端原始串 → 状态。**白名单匹配，认不出的走 `Unknown`。**
    ///
    /// 这个函数是「不许写 `_ => Pending`」这条判据的唯一落点 ——
    /// 匹配都收在这里，调用方没有机会自己再写一遍 `_`。
    pub fn parse(raw: &str) -> Self {
        match raw {
            "pending" => Self::Pending,
            "paid" => Self::Paid,
            "expired" => Self::Expired,
            "refunded" => Self::Refunded,
            other => Self::Unknown {
                raw: other.to_string(),
            },
        }
    }

    /// 轮询该停了吗（这个状态之后不会再被我们认出来）。
    ///
    /// | 状态 | 停 | 为什么 |
    /// |---|---|---|
    /// | `Pending` | ❌ 继续轮 | 唯一的中间态 |
    /// | `Paid` / `Expired` / `Refunded` | ✅ 停 | 明确的终态 |
    /// | `Unknown` | ✅ 停 | 见下 |
    ///
    /// ⚠️ **`Unknown` 也停轮询**，理由分两层：
    ///
    /// 1. 它可能是终态（服务端加了个 `failed`），一直转圈会让用户以为
    ///    还在处理中 —— 那是最坏的假象。
    /// 2. 界面**不是无路可走**：显示原始串 + 一个「再查一次」按钮
    ///    （设计稿 ⑦ 那屏）。停轮询 ≠ 放弃，是把控制权交还用户。
    ///
    /// 反过来说：如果让 `Unknown` 继续轮询，就得给轮询加「次数上限」这种
    /// 额外机制，而且用户看到的是**没有尽头且没有解释**的转圈。停掉更好。
    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Pending)
    }
}

/// 一张充值订单。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
// ⚠️ 同 `PaymentPlan`：显式 camelCase，别指望适配器转（它只转命令名）。
#[serde(rename_all = "camelCase")]
pub struct PaymentOrder {
    /// 订单号（查单 / 报障都用它）。
    pub order_no: String,
    /// 状态（见 [`OrderStatus`]）。
    pub status: OrderStatus,
    /// 本单积分数量。
    pub credits: i64,
    /// 金额（分）。
    pub amount_cents: i64,
    /// 金额展示串（**直接显示**）。
    pub amount_yuan: String,
    /// 收银页地址 —— **只在「下单」的返回里有**，查单时为 `None`。
    ///
    /// ⭐ 用系统默认浏览器打开它（契约铁律①：支付宝收银台要输支付密码，
    /// 内嵌 webview 既不可接受也会被风控拒）。
    pub pay_url: Option<String>,
    /// 过期时间（ISO 8601 原样透传，前端自己算倒计时）。
    ///
    /// ⚠️ 用它算轮询上限，**不要用固定 5 分钟** —— 订单实际 30 分钟才过期，
    /// 5 分钟就停等于「明明还能付，界面先放弃」。
    pub expires_at: Option<String>,
    /// 付款时间（未付为 `None`）。
    pub paid_at: Option<String>,
    /// 支付平台流水号（已付才有）。
    pub trade_no: Option<String>,
}

/// 充值相关的失败。
///
/// # ⚠️ 为什么支付**要** `Result`，而 [`AccountSource::fetch`] 不要
///
/// `fetch` 不返回 `Result` 的理由是「界面没有地方放那个错误」—— 余额卡片
/// 上只有一行数字，塞一个 `error: Option<String>` 进去会让所有消费方都
/// 得处理它，而它几乎永远是 `None`。
///
/// **支付不一样：购买 dialog 有地方放错误**（设计稿里就画了内联错误条），
/// 而且必须放 —— 花真钱的界面上报错，用户第一反应是「是不是已经扣了」，
/// 不说清楚他会去查账单甚至找客服。所以这里必须能把失败原因带出来。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaymentError {
    /// 当前数据源不支持充值（`FakeAccount`、测试桩 —— 它们没有云端账户）。
    ///
    /// ⚠️ 这是「**这个能力在这里不存在**」，不是「充值失败了」。
    /// 分开是为了让界面能说「当前环境不支持充值」，而不是骗用户「充值失败，请重试」。
    Unsupported,
    /// 未登录（没有 session）—— 充值必须先登录。
    NotLoggedIn,
    /// 网络层失败（连不上 / 超时）—— **可重试**。
    Net {
        /// 底层原因（给日志，也给「详情」折叠区）。
        why: String,
    },
    /// 服务端明确拒绝（4xx/5xx）。
    ///
    /// ⚠️ `status` 保留原始状态码，因为**上层靠它判能不能重试**：
    /// 5xx 可以等一下再来，4xx（尤其 400 参数错）重试多少次都一样。
    Rejected {
        /// HTTP 状态码。
        status: u16,
        /// 服务端原话（**透传，别改写成概括** —— 改写过一次真因就被吞了）。
        message: String,
    },
    /// 响应不是预期形状（多半是接口变了，或者打到了别的服务）。
    BadResponse {
        /// 具体哪里不对。
        why: String,
    },
}

impl PaymentError {
    /// 用户该做什么（**说清动作，不只说「失败了」**）。
    pub fn advice(&self) -> &'static str {
        match self {
            Self::Unsupported => "当前环境不支持充值",
            Self::NotLoggedIn => "请先登录再充值",
            Self::Net { .. } => "网络不通，请稍后重试（钱没有被扣）",
            Self::Rejected { status, .. } if *status >= 500 => {
                "服务器暂时不可用，请稍后重试（钱没有被扣）"
            }
            Self::Rejected { .. } => "请求被拒绝，请稍后重试（钱没有被扣）",
            Self::BadResponse { .. } => "服务端返回了无法识别的响应，请稍后重试",
        }
    }
}

impl std::fmt::Display for PaymentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(f, "当前数据源不支持充值"),
            Self::NotLoggedIn => write!(f, "未登录"),
            Self::Net { why } => write!(f, "网络失败：{why}"),
            Self::Rejected { status, message } => {
                write!(f, "服务端返回 {status}：{message}")
            }
            Self::BadResponse { why } => write!(f, "响应形状不对：{why}"),
        }
    }
}

impl std::error::Error for PaymentError {}

// ═══════════════════════ 数据源 ═══════════════════════

/// **账户信息从哪来** —— 契约层。
///
/// # ⚠️ 为什么是 `fetch()` 而不是 `balance()`
///
/// 因为「账户信息」是一整份快照（登录态 + 余额 + 将来可能的用量），
/// 不是一个数字。拆成多个方法会让调用方去拼 —— 而拼出来的东西
/// 可能在两次调用之间不一致（比如刚登录完读余额读到的还是旧的）。
///
/// # ⚠️ 它**可能发网络请求**
///
/// 实现方要清楚：这是阻塞的。调用方（IPC / agent tool）已经接受了这个代价
/// —— 见 [`current`] 里的缓存说明。
///
/// # ⚠️ 实现方**必须**遵守的两条
///
/// 1. **拿不到就说 `None`，不要给 0**（`AccountInfo::signed_out()` 的字段全 None 就是这个意思）
/// 2. **不要 panic** —— 网络失败、session 文件坏了都要变成一份「不知道」的快照
pub trait AccountSource: Send + Sync {
    /// 读一次账户快照。
    ///
    /// ⚠️ **不返回 `Result`**：调用方拿到的一定是一份「能显示的东西」。
    /// 出错的细节（为什么没余额）由实现方自己打日志 ——
    /// 因为**界面没有地方放那个错误**，而塞进 `AccountInfo` 会让形状变复杂
    /// （多一个 `error: Option<String>` 字段，所有消费方都要处理它）。
    fn fetch(&self) -> AccountInfo;

    /// ⭐ **一次 LLM 调用返回 401 了，到底为什么**（#621）。
    ///
    /// # 为什么是**默认实现**而不是必需方法
    ///
    /// `FakeAccount`（dev 读 `.env`）、测试桩、将来的其他数据源**都没有
    /// 「云端 401」这个概念** —— 强迫它们实现一个只会 `None` 的方法，
    /// 等于把没意义的东西塞进每个实现里。默认 `None` 就是「我不知道」，
    /// 而 `None` 在调用方那里有明确处理（不显示诊断）。
    ///
    /// # ⚠️ 它**会发两个网络请求**，别在热路径上随手调
    ///
    /// 顺序是 `GET /v1/billing/balance` → 条件性 `GET /v1/llm/status`。
    /// 只在**真的收到 401 之后**调 —— 不是每次 `fetch()` 都调
    /// （见 ides 侧 `diagnose_llm_auth_401` 里那段「不能自动调用」的说明）。
    ///
    /// # 实现方要遵守
    ///
    /// 判断不出来就 `Some(LlmAuthIssue::Unknown { why })` 并写清为什么 ——
    /// **不要为了「给个结论」而瞎猜**。瞎猜的结论会把用户引去错误方向，
    /// 比「不知道」糟糕得多。
    fn diagnose_llm_auth(&self) -> Option<LlmAuthIssue> {
        None
    }

    // ── 充值支付（#655）─────────────────────────────────────
    //
    // ⚠️ **三个方法都是默认实现，且默认返回 `Unsupported` 而不是空值。**
    //
    // 为什么不是 `Option<Vec<PaymentPlan>>` 返回 `None`：
    // `None` 的意思是「没有档位」，界面会显示「暂无可用档位」——
    // 那是**骗人**。真相是「这个数据源没有充值能力」（FakeAccount 在 dev
    // 读 .env，根本没有云端账户）。让用户看到「暂无档位」然后疑惑地反复刷新，
    // 比直接说「当前环境不支持充值」糟糕得多。
    //
    // ⇒ 错误类型里有独立的 `Unsupported` 变体，就是为了把这两件事分开。

    /// 读档位列表（`GET /v1/payment/plans`，**免鉴权**）。
    ///
    /// ⚠️ 它会发一次网络请求。**别在 `onMount` 里无条件调** ——
    /// 用户不点「购买积分」就不该打这个请求。
    fn payment_plans(&self) -> Result<Vec<PaymentPlan>, PaymentError> {
        Err(PaymentError::Unsupported)
    }

    /// 下单（`POST /v1/payment/orders`）—— **只有 `plan_code`，没有金额**。
    ///
    /// 返回的 [`PaymentOrder::pay_url`] 是收银页地址，调用方要用
    /// **系统默认浏览器**打开它。
    fn create_payment_order(&self, _plan_code: &str) -> Result<PaymentOrder, PaymentError> {
        Err(PaymentError::Unsupported)
    }

    /// 查单（`GET /v1/payment/orders/{no}`）—— **轮询这个判断结果**。
    ///
    /// ⭐ 实现方**必须**在拿到 `Paid` 时作废余额缓存
    /// （[`invalidate_cache`]）。理由：这是全系统**唯一确知
    /// 「账本刚变了」的时刻**。把这件事放在「查单」里是语义正确的；
    /// 放到前端就会变成一条「记得调一下」的纪律，忘一次就是
    /// 「付了钱余额没变」。
    fn payment_order(&self, _order_no: &str) -> Result<PaymentOrder, PaymentError> {
        Err(PaymentError::Unsupported)
    }
}

static SOURCE: OnceLock<RwLock<Option<Arc<dyn AccountSource>>>> = OnceLock::new();

fn source_slot() -> &'static RwLock<Option<Arc<dyn AccountSource>>> {
    SOURCE.get_or_init(|| RwLock::new(None))
}

/// ⭐ **装上一个数据源**（壳里启动时调一次）。
///
/// # ⚠️ 重复装会覆盖 —— 这是**故意**的
///
/// 「重新登录了 / 换了账号」时壳里会再装一次（带上新的 session 路径）。
/// 如果只允许装一次，那条路就走不通了。
///
/// ⚠️ 覆盖之后要 [`invalidate_cache`]，否则会显示上一个账号的余额。
/// 这个函数**自己会做**（见下）—— 不让调用方记得。
pub fn install_source(src: Arc<dyn AccountSource>) {
    if let Ok(mut w) = source_slot().write() {
        *w = Some(src);
    }
    // ⚠️ 换数据源 ⇒ 缓存必须作废。让这个函数负责，比让每个调用方记得强。
    invalidate_cache();
}

/// 摘掉数据源（测试用；也用于「用户登出后不该再去问」）。
pub fn clear_source() {
    if let Ok(mut w) = source_slot().write() {
        *w = None;
    }
    invalidate_cache();
}

// ═══════════════════════ 缓存 ═══════════════════════

/// 缓存多久。
///
/// # ⚠️ 为什么要缓存（这不只是性能）
///
/// `current()` 有两个调用方，频率都不低：
///
/// | 调用方 | 什么时候 |
/// |---|---|
/// | IPC `get_account` | 前端 `accountStore.load()`，进设置页 / 切回主界面都会调 |
/// | tool `legion_account` | agent 每次想问余额都会调 |
///
/// 每次 `fetch()` 都是**一次真 HTTP**（还要先刷 access_token）。
/// 不缓存的话：用户反复点设置页 = 反复打 dgc 的 `billing/balance`。
///
/// # ⚠️ 15 秒的依据
///
/// 余额不是股票行情 —— 用户看到「12,480」和 15 秒前的「12,480」没有区别。
/// 但**必须够短**：充值完回来要能看见数字变了。
///
/// ⚠️ 别为了「更实时」把它设成 0：那等于没缓存，而上游是**我们自己的服务**，
/// 没必要为一个界面刷新打它一次。
const CACHE_TTL: Duration = Duration::from_secs(15);

struct Cached {
    at: Instant,
    info: AccountInfo,
}

static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();

fn cache_slot() -> &'static Mutex<Option<Cached>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

/// ⭐ **让缓存作废**（登录 / 登出 / 充值完都该调）。
///
/// ⚠️ 不调的话，用户充值完回来会看见**旧余额**，然后以为「充值没到账」。
/// 那是最容易引发客诉的一种「假数据」—— 数字是真的，只是旧的。
pub fn invalidate_cache() {
    if let Ok(mut g) = cache_slot().lock() {
        *g = None;
    }
}

/// ⭐ **读账户信息** —— 界面和 `legion_account` 工具**共用这一个入口**。
///
/// 判据（AGENTS.md §4.1）：**两个入口（人点界面 / agent 调 tool）必须走同一个函数。**
/// ⇒ 缓存也只有一份，不会出现「界面上是 12,480、agent 说是 12,400」。
///
/// # 返回值保证
///
/// | 情况 | 返回 |
/// |---|---|
/// | 没装数据源 | `signed_out()`（诚实：不知道 = 未登录） |
/// | 装了，但用户没 session | 实现方返回 `signed_out()` |
/// | 装了且已登录 | 真数据；拿不到的字段是 `None` |
///
/// ⚠️ **永不 panic**：数据源实现里 panic 会在这里被接住（见下）。
pub fn current() -> AccountInfo {
    // ── ① 缓存命中 ──
    if let Ok(g) = cache_slot().lock() {
        if let Some(c) = g.as_ref() {
            if c.at.elapsed() < CACHE_TTL {
                return c.info.clone();
            }
        }
    }

    // ── ② 没装数据源 ⇒ 未登录（不是错误）──
    let Some(src) = source_slot()
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(Arc::clone))
    else {
        return AccountInfo::signed_out();
    };

    // ── ③ 真去读 ──
    //
    // ⚠️ **接住 panic**：数据源是外部实现（ides 那边的网络代码），
    //    它 panic 不该让「看一眼余额」把整个 IPC 线程带崩。
    //    `AssertUnwindSafe` 在这里是安全的：我们**不跨 panic 边界复用任何状态** ——
    //    `src` 读完就丢，缓存下面是重新写一份。
    let info = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| src.fetch()))
        .unwrap_or_else(|_| {
            eprintln!("[account] ⚠️ 数据源 fetch() panic 了 —— 本次返回「未登录」");
            AccountInfo::signed_out()
        });

    // ── ④ 写缓存 ──
    //
    // ⚠️ **未登录的结果也缓存**：不然「没登录」这个状态会让每次界面刷新
    //    都去问一次数据源（虽然它内部不会发请求，但白跑一趟）。
    if let Ok(mut g) = cache_slot().lock() {
        *g = Some(Cached {
            at: Instant::now(),
            info: info.clone(),
        });
    }

    info
}

/// ⭐ **诊断一次 LLM 401**（#621）—— 只看数据源，**不缓存**。
///
/// # 为什么不缓存（跟 [`current`] 正相反）
///
/// 这个函数的**唯一调用时机是「刚刚出错了」**。用户点了「诊断」或者
/// 一次调用刚失败 —— 那时他要的就是**此刻**的答案。
/// 缓存一个 15 秒前的「余额不足」毫无意义，反而会让他以为充值没生效。
///
/// # 返回 `None` 的三种情况
///
/// | 情况 | 返回 |
/// |---|---|
/// | 没装数据源 | `None` |
/// | 数据源不实现诊断（`FakeAccount` / 测试桩）| `None` |
/// | 数据源判断不出来 | `Some(Unknown { why })` ← **不是 None** |
///
/// ⚠️ 最后一行是判据：**「不知道该怪谁」和「没有这回事」不是一件事**。
/// 前者要告诉用户「我没诊断出来」（`Unknown`），后者才是不显示诊断。
pub fn diagnose_llm_auth() -> Option<LlmAuthIssue> {
    let src = source_slot()
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(Arc::clone))?;

    // ⚠️ 跟 `current()` 一样接住 panic —— 诊断是网络代码，不该把 IPC 线程带崩。
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| src.diagnose_llm_auth()))
        .unwrap_or_else(|_| {
            eprintln!("[account] ⚠️ 数据源 diagnose_llm_auth() panic 了");
            Some(LlmAuthIssue::Unknown {
                why: "诊断时数据源崩溃（内部错误），请查看日志".into(),
            })
        })
}

// ═══════════════════════ 充值 · 全局入口 ═══════════════════════
//
// 壳（IPC）只该看见这三个函数，不该自己拿 `Arc<dyn AccountSource>` ——
// 那会让「取数据源 + 接 panic」这两件事在每个调用点各写一遍。
//
// ⚠️ 三个都**不走缓存**：档位会改价、订单状态每次都要新的。
// 唯一有缓存的是余额（见 [`current`]），而它在拿到 `Paid` 时被作废。

/// 没装数据源时的统一说法。
///
/// ⚠️ 这里刻意**不用 `Unsupported`**。「没装数据源」是壳的启动顺序问题
/// （还没登录 / 初始化没跑完），不是「这个数据源没有充值能力」。
/// 混成一个变体，用户会看到「当前环境不支持充值」——然后以为 legion 不能充值。
fn no_source_err() -> PaymentError {
    PaymentError::Net {
        why: "数据源尚未就绪（还没登录或初始化未完成）".into(),
    }
}

/// 档位列表（`GET /v1/payment/plans`）。
pub fn payment_plans() -> Result<Vec<PaymentPlan>, PaymentError> {
    let src = source_slot()
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(Arc::clone))
        .ok_or_else(no_source_err)?;

    // ⚠️ 接住 panic：这是网络代码，不该把 IPC 线程带崩。
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| src.payment_plans())).unwrap_or_else(
        |_| {
            eprintln!("[account] ⚠️ 数据源 payment_plans() panic 了");
            Err(PaymentError::BadResponse {
                why: "读档位时数据源崩溃（内部错误），请查看日志".into(),
            })
        },
    )
}

/// 下单（`POST /v1/payment/orders`）。
pub fn create_payment_order(plan_code: &str) -> Result<PaymentOrder, PaymentError> {
    let src = source_slot()
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(Arc::clone))
        .ok_or_else(no_source_err)?;

    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        src.create_payment_order(plan_code)
    }))
    .unwrap_or_else(|_| {
        eprintln!("[account] ⚠️ 数据源 create_payment_order() panic 了");
        Err(PaymentError::BadResponse {
            why: "下单时数据源崩溃（内部错误），请查看日志".into(),
        })
    })
}

/// 查单（`GET /v1/payment/orders/{no}`）。
///
/// ⭐ 拿到 `Paid` 时**实现方负责作废余额缓存** —— 见 trait 里的说明。
pub fn payment_order(order_no: &str) -> Result<PaymentOrder, PaymentError> {
    let src = source_slot()
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(Arc::clone))
        .ok_or_else(no_source_err)?;

    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| src.payment_order(order_no)))
        .unwrap_or_else(|_| {
            eprintln!("[account] ⚠️ 数据源 payment_order() panic 了");
            Err(PaymentError::BadResponse {
                why: "查单时数据源崩溃（内部错误），请查看日志".into(),
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ 这些测试**共享全局状态**（`SOURCE` / `CACHE` 都是 static）⇒
    ///    必须串行跑，否则互相污染。用一把锁把它们排起来。
    ///
    /// （不用 `serial_test` crate：为几条测试引一个依赖不值。）
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        // ⚠️ `poisoned` 也要拿到锁 —— 一条测试挂了不该让其余全部没法跑。
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 一个记账用的假数据源。
    struct FakeSource {
        calls: Mutex<usize>,
        info: AccountInfo,
    }

    impl FakeSource {
        fn new(info: AccountInfo) -> Arc<Self> {
            Arc::new(Self {
                calls: Mutex::new(0),
                info,
            })
        }
        fn calls(&self) -> usize {
            *self.calls.lock().unwrap()
        }
    }

    impl AccountSource for FakeSource {
        fn fetch(&self) -> AccountInfo {
            *self.calls.lock().unwrap() += 1;
            self.info.clone()
        }
    }

    fn signed_in_info(balance: i64) -> AccountInfo {
        AccountInfo {
            signed_in: true,
            name: Some("煊".into()),
            balance: Some(balance),
            ..AccountInfo::signed_out()
        }
    }

    #[test]
    fn 没装数据源就是未登录() {
        let _g = lock();
        clear_source();
        let a = current();
        assert!(!a.signed_in);
        assert!(a.balance.is_none(), "未登录不能有个余额数字");
    }

    #[test]
    fn 装了数据源就返回它的值() {
        let _g = lock();
        clear_source();
        install_source(FakeSource::new(signed_in_info(12480)));
        let a = current();
        assert!(a.signed_in);
        assert_eq!(a.balance, Some(12480));
        clear_source();
    }

    #[test]
    fn 缓存命中时不会重复问数据源() {
        let _g = lock();
        clear_source();
        let src = FakeSource::new(signed_in_info(100));
        install_source(Arc::clone(&src) as Arc<dyn AccountSource>);

        current();
        current();
        current();

        assert_eq!(
            src.calls(),
            1,
            "⚠️ 15 秒内只该问一次 —— 否则界面刷新会打爆上游"
        );
        clear_source();
    }

    #[test]
    fn 缓存作废后会重新读() {
        let _g = lock();
        clear_source();
        let src = FakeSource::new(signed_in_info(100));
        install_source(Arc::clone(&src) as Arc<dyn AccountSource>);

        current();
        assert_eq!(src.calls(), 1);

        invalidate_cache();
        current();
        assert_eq!(src.calls(), 2, "作废之后必须重新读");
        clear_source();
    }

    #[test]
    fn 换数据源会自动作废缓存() {
        // ⚠️ 这条防的是「换了账号还显示上一个账号的余额」。
        let _g = lock();
        clear_source();
        install_source(FakeSource::new(signed_in_info(111)));
        assert_eq!(current().balance, Some(111));

        // 直接装新的，**不手动** invalidate
        install_source(FakeSource::new(signed_in_info(222)));
        assert_eq!(
            current().balance,
            Some(222),
            "⚠️ install_source 必须自己作废缓存，不能指望调用方记得"
        );
        clear_source();
    }

    #[test]
    fn 数据源_panic_不会带崩调用方() {
        struct Panicky;
        impl AccountSource for Panicky {
            fn fetch(&self) -> AccountInfo {
                panic!("故意炸的");
            }
        }
        let _g = lock();
        clear_source();
        install_source(Arc::new(Panicky));

        // 不该 panic 到这里
        let a = current();
        assert!(!a.signed_in, "炸了就退化成「未登录」，不是崩掉");
        clear_source();
    }

    #[test]
    fn signed_out_has_no_fake_numbers() {
        let a = AccountInfo::signed_out();
        assert!(!a.signed_in);
        assert!(a.name.is_none());
        assert!(a.balance.is_none(), "未登录不能有个余额数字");
        assert!(a.used_this_month.is_none());
        assert!(a.monthly_quota.is_none());
    }

    /// 序列化再反序列化要能还原 —— **字段名不是这条测试的判据**（见下一条）。
    #[test]
    fn info_roundtrips_through_json() {
        let mut a = AccountInfo::signed_out();
        // 填满所有字段：全 None 的往返太弱，漏掉一半字段的改名错误也照样过
        a.name = Some("煊".into());
        a.email = Some("me@example.com".into());
        a.provider = Some("邮箱".into());
        a.balance = Some(12_480);
        a.used_today = Some(1_240);
        a.used_this_month = Some(3_000);
        a.monthly_quota = Some(5_000);
        a.device_count = Some(3);

        let j = serde_json::to_string(&a).unwrap();
        let back: AccountInfo = serde_json::from_str(&j).unwrap();
        assert_eq!(a, back, "序列化往返必须无损：{j}");
    }

    /// ⭐⭐ **过桥字段必须是 camelCase**（#656）—— 这是跨语言漂移的结构性防线。
    ///
    /// ## 为什么这条测试必须存在（不是覆盖率凑数）
    ///
    /// **TypeScript 的穷尽检查拦不住这种事。** 两边各自都"对"：
    /// Rust 定义 `signed_in` 合法，TS 声明 `signedIn` 也合法，
    /// 两个编译器都不报错 —— 只有真的序列化一次，才能发现它们对不上。
    ///
    /// 而对不上的表现是**静默**的：
    ///
    /// ```text
    /// 前端读 info.signedIn  →  undefined   （不报错，不崩）
    /// 界面显示              →  空白        （看起来像「功能没做」）
    /// ```
    ///
    /// ## 这条测试盯的集合，是不是「要断言的集合」
    ///
    /// 我把**全部 9 个字段**都列出来逐个断言，而不是抽查两个。
    /// 理由：只验 `signedIn` 的话，将来有人新增一个 `pub foo_bar: ...`
    /// 忘了它也会 camelCase —— 那条新字段照样静默 undefined。
    /// ⇒ 断言集合 == 结构体全部字段的集合。
    ///
    /// 同时断言 **`snake_case` 一个都不许出现**。只验 camelCase 在不在，
    /// 漏得掉「两个键都有」那种（虽然 serde 不会，但判据要保守）。
    #[test]
    fn 过桥字段是_camel() {
        let mut a = AccountInfo::signed_out();
        a.name = Some("x".into());
        a.email = Some("x".into());
        a.provider = Some("x".into());
        a.balance = Some(1);
        a.used_today = Some(1);
        a.used_this_month = Some(1);
        a.monthly_quota = Some(1);
        a.device_count = Some(1);

        let j = serde_json::to_string(&a).unwrap();

        // ① 9 个字段全必须在
        let must_have = [
            "signedIn",
            "name",
            "email",
            "provider",
            "balance",
            "usedToday",
            "usedThisMonth",
            "monthlyQuota",
            "deviceCount",
        ];
        for k in must_have {
            assert!(
                j.contains(&format!("\"{k}\"")),
                "⚠️ 过桥缺 `{k}` —— 前端读到的是 undefined（TS 编译期发现不了）：{j}"
            );
        }

        // ② snake_case 一个都不许有
        let must_not = [
            "signed_in",
            "used_today",
            "used_this_month",
            "monthly_quota",
            "device_count",
        ];
        for k in must_not {
            assert!(
                !j.contains(&format!("\"{k}\"")),
                "⚠️ 出现 snake_case `{k}` —— 说明 rename_all 掉了：{j}"
            );
        }

        // ③ 字段总数对得上（防「多了一个键」这种悄悄漂移）
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(
            v.as_object().unwrap().len(),
            9,
            "⚠️ 字段数和结构体对不上（有人加了字段没同步这里？）：{j}"
        );
    }

    /// 反向验证：**反序列化也认 camelCase**（前端/测试往回传时用得着）。
    ///
    /// ⚠️ 光有 `Serialize` 的 rename_all 不够 —— `serde` 的 `rename_all`
    /// 同时作用于两端，所以这里确认一遍，免得将来有人拆开写。
    #[test]
    fn 反序列化也认_camel() {
        let j = r#"{"signedIn":true,"name":"煊","email":null,"provider":null,
                    "balance":12480,"usedToday":1240,"usedThisMonth":3000,
                    "monthlyQuota":5000,"deviceCount":3}"#;
        let a: AccountInfo = serde_json::from_str(j).unwrap();
        assert!(
            a.signed_in,
            "⚠️ signedIn 没被认出来 —— 反序列化还停留在 snake_case"
        );
        assert_eq!(a.balance, Some(12_480));
        assert_eq!(a.used_today, Some(1_240));
        assert_eq!(a.monthly_quota, Some(5_000));
        assert_eq!(a.device_count, Some(3));
    }

    // ═══════════ 订单状态（#655）═══════════

    #[test]
    fn 契约里的四个状态都能认() {
        assert_eq!(OrderStatus::parse("pending"), OrderStatus::Pending);
        assert_eq!(OrderStatus::parse("paid"), OrderStatus::Paid);
        assert_eq!(OrderStatus::parse("expired"), OrderStatus::Expired);
        assert_eq!(OrderStatus::parse("refunded"), OrderStatus::Refunded);
    }

    /// ⭐ 这条是本族最重要的判据：**认不出的状态不许冒充 pending**。
    ///
    /// 如果写成 `_ => Pending`，服务端加一个 `held` 就会让界面永远「等待支付」，
    /// 用户付了钱看着转圈到过期。这是静默故障，比当场报错毒得多。
    #[test]
    fn 认不出的状态必须走_unknown_且带回原始串() {
        assert_eq!(
            OrderStatus::parse("held"),
            OrderStatus::Unknown { raw: "held".into() },
            "⚠️ 未知状态绝不能兜底成 pending"
        );
        // 空串、大小写不符、带空格 —— 都算认不出
        for weird in ["", "PAID", " paid", "failed", "processing"] {
            assert!(
                matches!(OrderStatus::parse(weird), OrderStatus::Unknown { .. }),
                "⚠️ {weird:?} 不该被认成已知状态"
            );
        }
    }

    /// `Unknown` 必须带出**原封不动**的原始串（报障时这是唯一线索）。
    #[test]
    fn unknown_原样保留服务端说的字符串() {
        match OrderStatus::parse("HELD_BY_RISK") {
            OrderStatus::Unknown { raw } => assert_eq!(raw, "HELD_BY_RISK"),
            other => panic!("⚠️ 应该是 Unknown，实际是 {other:?}"),
        }
    }

    /// 只有 `Pending` 要继续轮询；其余（**包括 Unknown**）都停。
    #[test]
    fn 轮询只在_pending_时继续() {
        assert!(!OrderStatus::Pending.is_terminal(), "pending 要继续轮询");
        assert!(OrderStatus::Paid.is_terminal());
        assert!(OrderStatus::Expired.is_terminal());
        assert!(OrderStatus::Refunded.is_terminal());
        assert!(
            OrderStatus::Unknown { raw: "held".into() }.is_terminal(),
            "⚠️ 未知状态也要停轮询 —— 无限转圈是最坏的假象"
        );
    }

    #[test]
    fn 状态序列化带_kind_标签() {
        let j = serde_json::to_string(&OrderStatus::Paid).unwrap();
        assert!(j.contains("\"kind\":\"paid\""), "实际: {j}");

        let j = serde_json::to_string(&OrderStatus::Unknown { raw: "x".into() }).unwrap();
        assert!(j.contains("\"kind\":\"unknown\""), "实际: {j}");
        assert!(j.contains("\"raw\":\"x\""), "⚠️ 原始串必须过桥: {j}");

        let back: OrderStatus = serde_json::from_str(&j).unwrap();
        assert_eq!(back, OrderStatus::Unknown { raw: "x".into() });
    }

    /// ⭐⭐ **过桥字段必须是 camelCase** —— 这是跨语言漂移的结构性防线。
    ///
    /// ## 为什么这条测试必须存在
    ///
    /// 适配器（`ipc/naming.ts`）**只转命令名，不转返回值的字段名**。
    /// 所以 Rust 的 `amount_yuan` 到前端就是 `amount_yuan`，
    /// 而 TS 契约写的是 `amountYuan` ⇒ 字段读出来是 `undefined`。
    ///
    /// 这种错的形状是**界面显示空白**，不是报错 —— 最难发现那种。
    ///
    /// ```text
    /// 服务端说 ¥100 → 前端 amountYuan === undefined → 显示 "¥undefined" 或空
    /// ```
    ///
    /// ⇒ 用测试钉住 JSON 里真的出现 `amountYuan`。改字段名不写 rename_all
    ///   就会红，红在改的人眼前。
    #[test]
    fn 支付字段过桥是_camel() {
        let plan = PaymentPlan {
            code: "standard".into(),
            name: "标准包".into(),
            credits: 1000,
            amount_cents: 10_000,
            amount_yuan: "¥100".into(),
            unit_price_yuan: "¥0.10".into(),
        };
        let j = serde_json::to_string(&plan).unwrap();
        for camel in ["amountCents", "amountYuan", "unitPriceYuan"] {
            assert!(
                j.contains(camel),
                "⚠️ 过桥缺 `{camel}`（snake_case 会静默变 undefined）：{j}"
            );
        }
        assert!(
            !j.contains("amount_yuan"),
            "⚠️ 出现 snake_case 说明 rename_all 掉了：{j}"
        );

        let order = PaymentOrder {
            order_no: "PO1".into(),
            status: OrderStatus::Paid,
            credits: 1000,
            amount_cents: 10_000,
            amount_yuan: "¥100".into(),
            pay_url: Some("http://x/pay".into()),
            expires_at: None,
            paid_at: None,
            trade_no: None,
        };
        let j = serde_json::to_string(&order).unwrap();
        for camel in ["orderNo", "payUrl", "expiresAt", "paidAt", "tradeNo"] {
            assert!(j.contains(camel), "⚠️ 过桥缺 `{camel}`：{j}");
        }

        // 反序列化也要能往返（前端传回来的形状一样）
        let back: PaymentOrder = serde_json::from_str(&j).unwrap();
        assert_eq!(back, order);
    }

    // ═══════════ 支付错误（#655）═══════════

    /// ⚠️ 「不支持充值」和「充值失败」必须是两件事。
    #[test]
    fn 不支持与失败是不同变体() {
        let unsupported = PaymentError::Unsupported;
        let net = PaymentError::Net {
            why: "连不上".into(),
        };
        assert_ne!(unsupported, net);
        assert_eq!(unsupported.advice(), "当前环境不支持充值");
        // 花钱的界面报错必须说「钱没被扣」，否则用户会去查账单
        assert!(
            net.advice().contains("钱没有被扣"),
            "实际: {}",
            net.advice()
        );
    }

    /// 5xx 与 4xx 的 advice 要分开 —— 上层靠状态码判能不能重试。
    #[test]
    fn 拒绝状态码区分可否重试() {
        let server = PaymentError::Rejected {
            status: 503,
            message: "维护中".into(),
        };
        let client = PaymentError::Rejected {
            status: 400,
            message: "档位不存在".into(),
        };
        assert!(server.advice().contains("稍后重试"), "5xx 可重试");
        assert_ne!(server.advice(), client.advice(), "5xx 和 4xx 该说不同的话");
        // 但两种都必须说「钱没有被扣」
        assert!(server.advice().contains("钱没有被扣"));
        assert!(client.advice().contains("钱没有被扣"));
    }

    #[test]
    fn 服务端原话不许被改写() {
        let e = PaymentError::Rejected {
            status: 400,
            message: "plan_code standard 不存在".into(),
        };
        // Display 要带出原话 —— 改写成概括就等于把真因吞掉（#640 的教训）
        assert!(format!("{e}").contains("plan_code standard 不存在"));
    }

    // ═══════════ 默认实现（#655）═══════════

    /// ⚠️ 没实现充值的数据源必须回 `Unsupported`，**不是空列表**。
    ///
    /// 空列表会让界面显示「暂无可用档位」—— 骗人。
    #[test]
    fn 未实现的数据源回_unsupported_不是空列表() {
        struct Bare;
        impl AccountSource for Bare {
            fn fetch(&self) -> AccountInfo {
                AccountInfo::signed_out()
            }
        }
        let b = Bare;
        assert_eq!(b.payment_plans(), Err(PaymentError::Unsupported));
        assert_eq!(
            b.create_payment_order("standard"),
            Err(PaymentError::Unsupported)
        );
        assert_eq!(b.payment_order("PO1"), Err(PaymentError::Unsupported));
    }

    /// 没装数据源 ≠ 不支持充值。
    #[test]
    fn 没装数据源的说法与_unsupported_不同() {
        let _g = lock();
        clear_source();

        let e = payment_plans().expect_err("没数据源必须报错");
        assert_ne!(
            e,
            PaymentError::Unsupported,
            "⚠️ 「还没初始化」不能报成「环境不支持充值」—— 用户会以为 legion 不能充值"
        );
        assert!(format!("{e}").contains("尚未就绪"), "实际: {e}");
    }

    /// 数据源 panic 也不能带崩 IPC 线程。
    #[test]
    fn 支付入口接住_panic() {
        struct Panicky;
        impl AccountSource for Panicky {
            fn fetch(&self) -> AccountInfo {
                AccountInfo::signed_out()
            }
            fn payment_plans(&self) -> Result<Vec<PaymentPlan>, PaymentError> {
                panic!("故意炸的");
            }
        }
        let _g = lock();
        clear_source();
        install_source(Arc::new(Panicky));

        let e = payment_plans().expect_err("炸了也要变成 Err");
        assert!(format!("{e}").contains("崩溃"), "实际: {e}");
        clear_source();
    }
}
