//! **传呼中心**（邮局）—— 只做三件事：**寻址 → 落信 → 投递**。
//!
//! ## 它不是什么
//!
//! | 常见误解 | 实际 |
//! |---|---|
//! | 消息总线 / 事件总线 | ❌ 是**邮局**：有收件人、有信封、有投递状态 |
//! | 历史数据源 | ❌ 是**管道**：历史留在源头（邮件服务器 / Gitea issue） |
//! | todo 的一部分 | ❌ todo 在**外面**，它只是调 `send_msg` 的一个调用方 |
//!
//! ## 分层
//!
//! ```text
//! adapter（可卸载的消耗品）  →  邮局（本体，进程级一份）  →  泵（投递到 agent）
//!   微信 / 邮件 / Gitea（`legion.local` 自身**不需要** adapter —— 进程内投递就是调 `post()`）
//! ```
//!
//! **adapter 是消息源，不是本体。** 它只负责把外部世界的东西翻译成信封；
//! 换掉一个 adapter 不该动到邮局一行代码。
//!
//! ## 为什么不零依赖
//!
//! 设计里一度写「`legion-mail` 不依赖 `legion-core`」。核完代码之后这条不成立：
//!
//! | 需要什么 | 在哪 | 不依赖的代价 |
//! |---|---|---|
//! | `_schema` 记账表 | `legion-core::db::migrations` | 抄第二份 ⇒ 两份必然漂 |
//! | 测试底座 `Db::open_in_memory()` | `legion-core::db` | 自己写一套建库逻辑 |
//!
//! **「独立可测」的判据本来是 `cargo test -p legion-mail` 能不能单跑，
//! 不是零依赖。** 依赖 `legion-core` 之后这条仍然成立 ——
//! 它本身不依赖 tauri（AGENTS.md 铁律），建库一行：
//!
//! ```text
//! let db = Db::open_in_memory().unwrap();
//! legion_mail::schema::migrate(&db).unwrap();
//! ```
//!
//! ## 切片进度
//!
//! | 切片 | 内容 | 状态 |
//! |---|---|---|
//! | 0-1 | crate 骨架 + `MODULE`/`MIGRATIONS`/`migrate` | ✅ |
//! | 0-2 | 地址解析（纯函数，零 IO） | ✅ |
//! | 0-3 | 出站白名单 + channel 注册表 | ✅ |
//! | 0-4a | 落信：thread + message + 收件人 + 附件（一个事务） | ✅ |
//! | 0-4b | 收件人可见性重算 + `inbox` / `pending` 读取面 | ✅ |
//! | 0-5a | 投递：`pack` / `mark_delivered` / `mark_failed`（泵只碰这一层） | ✅ |
//! | 0-5b | 工具面 `send_msg` / `inbox`（住在 `legion-ides/src/mail_tool.rs`） | ✅ |
//! | 1 | **泵**：`pump::Pump`（纯逻辑 + `Deliverer` trait，`FakeDeliverer` 可测） | ✅ |
//! | 1b | 接线：`legion-ides` 实现 `Deliverer`、起循环、壳里启动 | ✅ |
//! | 1c | ~~投递网关：`disposition`（`reply`/`ack`/`over`/`out`）+ 关串~~ —— **已删**（#1032） | ⛔ |
//! | 1d | 发信人的声明：`expects_reply`（必填）+ `inbox` 用同一个键原样转述 | ✅ |
//! | 2-0 | **adapter 契约**：`MailAdapter` 三面 / `FakeAdapter` / `poll_into` + 16 条 conformance（#1059） | ✅ |
//!
//! ⚠️ **`0-5b` 原本写的是「`legion-local` adapter + 工具面」，那个 adapter 不存在**
//! （2026-11-25 判断）：进程内投递 = 调 `post()` 写表，没有网络、没有凭据、
//! 没有游标 —— 没有需要 adapter 封装的边界。`Channel::LEGION` 内置就够。
//! 真需要 adapter 实体的是期 2/3 的 gitea / imap。
//!
//! ⚠️ **`1c` 已作废**（2026-12-03、#1032）：当年的 `disposition` 实测被写过 83 次、
//! **0 次起过作用** —— 关串之后再有人插话的串，真库里是 0 条。于是枚举、入参、
//! 三个列（`mail_message.disposition` / `mail_thread.state` / `closed_at`）整个删了。
//! 防回声现在只有 hop 硬门 + `expects_reply` 两条，见下面「只有一个控制点」。
//!
//! ## 2-0：契约先落成 trait，MCP / 内置都只是派生
//!
//! 2026-11-27 加的 [`adapter`] 模块：**一个抽象 + N 个派生**。
//!
//! ```text
//! trait MailAdapter { channel / status / poll / send }
//!       ├─ FakeAdapter     ← 第一个实现，契约的载体（造得出三种失败态）
//!       ├─ McpAdapter      ← 派生：同一个 trait 转成 MCP tool call（未开工）
//!       └─ NativeAdapter   ← 派生：直接写进 Rust（未开工）
//! ```
//!
//! 两条地基：**游标归邮局**（`mail_adapter_state`，v5）—— poll 只读不写，
//! `post()` 成功之后才推游标，中途崩了靠 `(channel, external_id)` 幂等去重；
//! **poll 失败必须 `Err`** —— 把「adapter 坏了」静默成「今天没人找我」是最贵的失败。
//!
//! ## 只有一个控制点：`expects_reply`
//!
//! 2026-12-03（#1032）之前有两个：`disposition`（给邮局看，会改投递）和
//! `expects_reply`（给收件人看，不改投递）。两个字段回答同一件事时，人就会
//! 拿一个值去答两个问题 —— 删掉的是那个**实测没有作用**的。
//!
//! 现在防回声是两条，各自只管一件事：
//!
//! | | 谁在管 | 管什么 |
//! |---|---|---|
//! | **hop 硬门** | 邮局（`post.rs::HOP_MAX`） | 物理上不许无限来回 —— 撞上限就拒发 |
//! | **`expects_reply`** | 发信人声明 → 收件人读到 | 语义上谁欠谁一封 —— **不改投递**（信照投、人照叫） |
//!
//! `expects_reply` 缺省是「不欠回」：库里是 `0`，**API 层必填**（没有缺省值可以偷懒）。
//!

pub mod adapter;
pub mod address;
pub mod deliver;
pub mod id;
pub mod outbound;
pub mod outbound_attachments;
pub mod post;
pub mod pump;
pub mod read;
pub mod render;
pub mod retention;
pub mod schema;
pub mod trust;

pub use adapter::{
    chief_inbox_owner, fake_address, poll_into, AdapterError, AdapterStatus, AttachmentBytes,
    Cursor, CursorState, FakeAdapter, InboundAttachment, InboundItem, MailAdapter, Need,
    OutboundAttachment, OutboundItem, PollBatch, PollError, PollReport, RouteError, SendReceipt,
};
pub use address::{Address, AddressError, Channel, Scope};
pub use deliver::{
    mark_delivered, mark_delivered_at, mark_failed, mark_failed_at, pack, DeliverError,
    DeliveryPack, RetryPolicy, DEFAULT_PACK_LIMIT, MAX_PACK_LIMIT,
};
pub use id::{new_id, now};
pub use outbound::{ChannelRegistry, LocalRoster, OutboundError, OutboundPolicy, PolicyError};
pub use post::{
    post, AttachStorage, BodyStorage, Direction, NewAttachment, NewMessage, NewRecipient,
    PostError, PostOrigin, PostOutcome, Role, HOP_MAX, REJECT_HOP_EXCEEDED,
};
pub use pump::{Delivered, Deliverer, Failed, Pump, PumpConfig, TickReport, TICK_SECS};
pub use read::{
    inbox, inbox_message, pending, pending_at, read_message, rejected, rejected_count, undelivered,
    InboxQuery, Mine, PendingItem, ReadError, RejectedRow, UndeliveredKind, UndeliveredRow,
    VisibleAttachment, VisibleMessage, DEFAULT_INBOX_LIMIT, MAX_INBOX_LIMIT,
};
pub use retention::{BurnReport, RetentionConfig, Sweeper};
pub use trust::{forget, remember, resolve, resolve_checked, FromTrust, TrustError, CONTACT_TABLE};
