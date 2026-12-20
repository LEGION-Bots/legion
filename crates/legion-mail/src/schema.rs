//! **邮局的表结构** —— 四张表，SQL 只有这一处。
//!
//! ## 为什么是四张，不是一张
//!
//! 判据：**一个收件人一个状态、一个附件一个状态**。
//!
//! | 表 | 一行是什么 | 为什么必须单独一张 |
//! |---|---|---|
//! | `mail_thread` | 一个**串**（一件事） | 同一件事来的信要能连起来看；thread 是「这件事到哪一步了」的载体 |
//! | `mail_message` | 一封**信**（一份正文） | 正文只有一份，不该随收件人数复制 |
//! | `mail_recipient` | 一个**人收到这封信的这件事** | A 读了 B 没读必须分开记；`bcc` 只能挂在这里（挂字段就当场穿帮） |
//! | `mail_attachment` | 一个**附件** | 存储三态（ref/blob/inline）逐附件独立，信级存不下 |
//!
//! ## ⚠️ 没有 `todo_item` 字段、没有 `todo_id` 外键
//!
//! todo 在邮局**外面**。它只是调 `send_msg` 的一个调用方 ——
//! 方向是 **todo 依赖邮局**，不是两者耦合。
//! 邮局不认识 todo，邮局的表里也不该出现 todo 的任何一列。
//!
//! ## 三条写法纪律（跟 `legion-core::todo` 同一套）
//!
//! 1. **时间统一存 UTC 的 RFC3339**（`...Z`）—— 存储统一，显示时才转本地
//! 2. **状态存字符串不存数字** —— 库里直接能看懂，加一态不用重新编号
//! 3. **地址存规范化后的串**（`Address::key()`），不存原文

use legion_core::db::{Db, DbError};

/// 模块名 —— 也是 `_schema` 记账表的键
pub const MODULE: &str = "mail";

/// schema 版本。⚠️ **加迁移就必须改这里**，它跟 [`MIGRATIONS`] 的最后一项是同一个数。
pub const SCHEMA_VERSION: i64 = 13;

/// v1：四张表 + 索引。
///
/// ## 外键策略
///
/// | 关系 | 策略 | 为什么 |
/// |---|---|---|
/// | `message.thread_id → thread.id` | `ON DELETE CASCADE` | 删串就是删这一整件事，信没有独立存在的意义 |
/// | `recipient.message_id → message.id` | `ON DELETE CASCADE` | 信没了，收件记录自然没 |
/// | `attachment.message_id → message.id` | `ON DELETE CASCADE` | 同上 |
///
/// ⚠️ 跟 todo 那边「用户数据不该被级联删」**不矛盾**：那里的 `SET NULL` 保的是
/// 「用户的条目」，这里的 `CASCADE` 删的是「一条消息的派生物」——
/// 派生物脱离主体没有意义（一个没有信的收件记录投给谁？）。
const V1: &str = "
-- ═══════════════════════ 串：一件事 ═══════════════════════
CREATE TABLE IF NOT EXISTS mail_thread (
    id           TEXT PRIMARY KEY,
    channel      TEXT NOT NULL,
    subject_norm TEXT NOT NULL DEFAULT '',  -- ⚠️ **只给展示/搜索用，不参与归串**（见 `post` 模块文档）
    external_key TEXT,                 -- 'gitea:issue:817' / 'imap:<msgid>'
    created_at   TEXT NOT NULL,
    last_at      TEXT NOT NULL,
    msg_count    INTEGER NOT NULL DEFAULT 0
);
-- ⚠️ 半唯一：只有带 external_key 的才参与去重（内部消息没有外部键）
CREATE UNIQUE INDEX IF NOT EXISTS ux_mail_thread_key
    ON mail_thread(channel, external_key) WHERE external_key IS NOT NULL;

-- ═══════════════════════ 信：一份正文 ═══════════════════════
CREATE TABLE IF NOT EXISTS mail_message (
    id           TEXT PRIMARY KEY,     -- 由 `id::new_id` 生成（前缀 m_）；⚠️ **不靠它排序**，排序看 created_at
    thread_id    TEXT NOT NULL REFERENCES mail_thread(id) ON DELETE CASCADE,
    channel      TEXT NOT NULL,
    external_id  TEXT,                 -- adapter 侧稳定 id，幂等靠它
    from_addr    TEXT NOT NULL,
    from_name    TEXT,
    reply_to     TEXT,
    subject      TEXT NOT NULL DEFAULT '',
    body_text    TEXT,
    body_html    TEXT,
    -- ⭐ 正文三态：源头有没有一个比我们活得久的箱子
    body_ref     TEXT,                 -- 指针：imap:<uid> / gitea:<url> / weixin:<msg_id>
    body_storage TEXT NOT NULL DEFAULT 'ref'
                 CHECK (body_storage IN ('inline','ref','gone')),
    -- ⭐ 出入站不对称：出站我们自己就是源头 ⇒ 一律 inline 永久留
    direction    TEXT NOT NULL DEFAULT 'in' CHECK (direction IN ('in','out')),
    in_reply_to  TEXT,
    refs         TEXT NOT NULL DEFAULT '[]',   -- JSON 数组
    headers      TEXT NOT NULL DEFAULT '{}',   -- adapter 私货逃生舱
    size_bytes   INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    body_gone_at TEXT,                 -- 正文离开库的时刻；回执永不删
    cached_at    TEXT                  -- 懒加载缓存过（ref → inline 的时刻）
);
-- ⚠️ 幂等：同一个外部消息重复拉到只会有一行（泵重启不重投）
CREATE UNIQUE INDEX IF NOT EXISTS ux_mail_message_ext
    ON mail_message(channel, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_mail_message_thread
    ON mail_message(thread_id, created_at);
-- TTL 清理扫的就是这个（找 inline 且够老的正文）
CREATE INDEX IF NOT EXISTS idx_mail_message_storage
    ON mail_message(body_storage, created_at);

-- ═══════════════════════ 收件人：群发 = N 行 ═══════════════════════
--
-- ⚠️ `bcc` 不是 `mail_message` 的字段，是这里的 `role`。
--    存成字段 ⇒ 三个人一查这封信都看到「bcc=阿德」，密送当场穿帮。
--    一行一个收件人、各自带 role，读信时按 viewer 重算可见信头。
CREATE TABLE IF NOT EXISTS mail_recipient (
    message_id   TEXT NOT NULL REFERENCES mail_message(id) ON DELETE CASCADE,
    addr         TEXT NOT NULL,                   -- Address::key() 规范化后的串
    role         TEXT NOT NULL DEFAULT 'to'
                 CHECK (role IN ('to','cc','bcc')),
    state        TEXT NOT NULL DEFAULT 'queued'
                 CHECK (state IN ('queued','delivered','failed')),
    delivered_at TEXT,
    pack_id      TEXT,                 -- 哪一次打包把它带进去的（泵用）
    attempts     INTEGER NOT NULL DEFAULT 0,
    next_try_at  TEXT,                 -- 退避重试
    last_error   TEXT,
    PRIMARY KEY (message_id, addr)
);
-- 收件箱查询：某地址有哪些待投的（泵和 inbox 工具都走这条）
CREATE INDEX IF NOT EXISTS idx_mail_recipient_inbox
    ON mail_recipient(addr, state, message_id);

-- ═══════════════════════ 附件 ═══════════════════════
CREATE TABLE IF NOT EXISTS mail_attachment (
    id          TEXT PRIMARY KEY,
    message_id  TEXT NOT NULL REFERENCES mail_message(id) ON DELETE CASCADE,
    filename    TEXT,
    mime        TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes  INTEGER NOT NULL DEFAULT 0,
    sha256      TEXT,
    -- ref=源头还在，只存 uri ｜ blob=我们存了字节 ｜ inline=小件直接进库 ｜ gone=曾经有、已删
    storage     TEXT NOT NULL
                CHECK (storage IN ('ref','blob','inline','gone')),
    uri         TEXT,
    blob_path   TEXT,
    inline_data BLOB
);
CREATE INDEX IF NOT EXISTS idx_mail_attachment_msg ON mail_attachment(message_id);
";

/// v2：投递网关 —— 无线电原语落成结构化字段。
///
/// ## 为什么要新增一个版本，不能改 v1
///
/// `db.migrate` 按版本号记账（`_schema` 表）—— **改 v1 的 SQL 对已经跑过 v1 的库不会重跑**。
/// 症状是：新代码 + 老库 ⇒ 没有这两列，而那是运行时（第一次 `post()`）才炸。
/// 所以新增列只能往后追加版本。
///
/// ## 两列各管什么
///
/// ⚠️ **2026-11-25 起，下表两列的投递语义全部作废，保留为历史。**
///
/// 邮局不再按任何信里的字段决定要不要叫醒收件人（见
/// [`crate::deliver::who_has_mail`]）：所有 `queued` 的信都会叫醒人，
/// 收件人靠 `expects_reply` 自己决定回不回。`disposition` 降级成纯记录，
/// `mail_thread.state` 只记录、不影响投递。**不要照下表写代码。**
///
/// | 列 | 管（v2 当年的设计） | 错了会怎样（v2 当年） |
/// |---|---|---|
/// | `mail_message.disposition` | 这封信要不要唤醒收件人 | 当成新消息直接投 ⇒ agent 互回永不停止 |
/// | `mail_thread.state` | 这条对话还没完结 | 关了串还能继续叫醒人 ⇒ `out` 形同虚设 |
///
/// ⚠️ `over`（交还话筒，线程仍开着）与 `out`（关链路，线程关闭）是两个不同语义，
/// 混用即通信事故。
///
/// ⚠️ 两列都有 `DEFAULT`，所以对已有行是安全的：老库里的旧信全算 `reply` + `open`，
/// 和 v2 之前的行为（全都投）一致。
const V2: &str = "
-- ⭐ 这封信要不要唤醒收件人。reply 才唤醒，其余三档落库但不叫醒
-- ⚠️ 2026-11-25：上句已失效（保留为历史）。现在所有信都叫醒收件人，
--    disposition 只是一条记录。改 v2 的 SQL 对已跑过的库不重跑，所以不改它。
ALTER TABLE mail_message ADD COLUMN disposition TEXT NOT NULL DEFAULT 'reply'
    CHECK (disposition IN ('reply','ack','over','out'));

-- ⭐ 这条串还开着没有。out ⇒ closed，谁都不用再回
ALTER TABLE mail_thread ADD COLUMN state TEXT NOT NULL DEFAULT 'open'
    CHECK (state IN ('open','closed'));
ALTER TABLE mail_thread ADD COLUMN closed_at TEXT;

-- 泵要避开已关的串
CREATE INDEX IF NOT EXISTS idx_mail_thread_state ON mail_thread(state, last_at);
";

/// ## v3：发信人的**声明**（不是邮局的规则）
///
/// `mail_message.expects_reply` —— 「发信人希望收件人回信」。
///
/// # ⚠️ 它跟 `disposition` 是两回事：那个**不是**控制点
///
/// 2026-12-03（#1032）：**`disposition` 后来整个删了**（实测被写过 83 次、0 次起作用）。
/// 这段留着是因为它解释了 v3 为什么要把两件事拆开 —— 下面那张表左列现在
/// 没有对象了，但「一个值不能回答两个问题」这条判据仍然有效。
///
/// | | `disposition`（已删） | `expects_reply` |
/// |---|---|---|
/// | 给谁看 | 发信人自己（回读自己写了什么） | **收件人** |
/// | 改变投递吗 | **不会**（2026-11-25 起） | **不会** —— 信照投、人照叫 |
/// | 谁决定回不回 | 没人 | **收件人**，看到这句自己决定 |
/// | 错了会怎样 | 多一条噪音，看得见 | 事情悬着没人回，**看不见** |
/// | 缺省 | `reply`（可由结构推导） | 库层 `0`，**API 层必填** |
///
/// 第一版实现把两者混成一个字段的两种值，四次栽在同一个动作上：
/// **一个值被拿去回答两个问题**。这里分开写。
///
/// # 库层的 `DEFAULT 0` 是技术需要，不是契约
///
/// SQLite 的 `ALTER TABLE ADD COLUMN NOT NULL` **必须**给默认值 ——
/// 老信、外部 adapter 收进来的信都没有这个字段，必须有值可填。
///
/// ⚠️ 但这**不是** API 契约：`NewMessage.expects_reply` 是 `bool` 不是 `Option`，
/// 调用点必须表态。写成 `Option` 会引诱人写 `None`，把缺省从后门放回来 ——
/// 而缺省 `false` 的失败模式（没人回、谁都看不见）比多填一个字段贵得多。
///
/// ⚠️ adapter 收外部邮件填 `false`：外部发信人**没通过这个协议声明过**，
/// 我们不替他声明。这是语义准确，不是保守。
const V3: &str = "
-- ⭐ 发信人说他希不希望收件人回信。0 = 知会（缺省），1 = 我在等你回
-- ⚠️ 这一列**不影响投递** —— 它只是给收件人看的信息
ALTER TABLE mail_message ADD COLUMN expects_reply INTEGER NOT NULL DEFAULT 0
    CHECK (expects_reply IN (0,1));
";

/// ## v4：这一跳有多深（hop）
///
/// # 载体是「通话」（pack），不是 thread
///
/// 一条传呼链的深度按**跳**算，不按**串**算：
///
/// | 值 | 谁写出来的 |
/// |---|---|
/// | `0` | 人起的那一跳（`Fresh`）/ adapter 收进来的外部信 |
/// | `N` | 泵叫醒的那一轮 ⇒ `1 + max(这一批里各封信的 hop)` |
///
/// ⚠️ **「通话」这个概念库里早就有了，不是这里新造的**：
/// `mail_recipient.pack_id`（v1）记的就是「哪一次打包把它带进去的」，
/// `deliver::mark_delivered_tx` 每批都写。这一列只是把那个批次的**深度**也记下来。
///
/// # 为什么不是 `mail_thread` 加计数列
///
/// thread 只负责**归串**，不参与计数。同一个 thread 下可以同时跑几条不同深度的链
/// （人插一句、agent 回一句、再来一批），按 thread 记数会把它们压平成一个数。
///
/// ⚠️ 这也意味着：**新建 thread 和回已有 thread 在 hop 上一视同仁** ——
/// 判据是这一跳的深度，不是「有没有开新串」。
///
/// # 值在 `post()` 时刻算，不在读的时刻回溯
///
/// 回溯算的话，父信被删 / 被 TTL 清掉之后深度会**变浅**，而闸门是拿它做停止判据的。
/// 落库那一刻定下来，之后不变。
///
/// # `DEFAULT 0` 的语义
///
/// SQLite 的 `ADD COLUMN NOT NULL` 必须给默认值。老库里已经存在的信
/// 全部算 `0`（链根）—— 那时候还没有 hop 这个概念，它们确实没有可考的深度。
/// **这是历史事实，不是判定**：不要去「推算」那些老信的深度再回填。
const V4: &str = "
-- ⭐ 这一跳有多深。0 = 人起的那一跳 / 外部来信；N = 泵叫醒的那一轮
-- ⚠️ 不影响投递 —— 它是 #817 §2.6 那道闸门的判据，不是邮局的规则
ALTER TABLE mail_message ADD COLUMN hop INTEGER NOT NULL DEFAULT 0 CHECK (hop >= 0);
";

/// ## v5：adapter 的游标归邮局
///
/// # 为什么是邮局的表，不是 adapter 的文件
///
/// 游标记的是「我把上游读到哪了」。如果它住在 adapter 侧，那么下面这条判据
/// 就没人能守：**先落库、后推游标**。
///
/// 顺序反了 ⇒ 拉到了、没落库、游标已过 ⇒ **静默丢信**（用户那边显得「这条我没收到」）。
/// 选的反方向是 at-least-once：重复靠 `mail_message` 上
/// `(channel, external_id)` 唯一索引吃掉 —— 重复看得见，丢看不见。
///
/// ⇒ 所以推进游标这件事必须和「落库成功」在同一边，也就是邮局这边。
///
/// # `cursor IS NULL` 不是空串
///
/// | 值 | 含义 |
/// |---|---|
/// | `NULL` | **从没成功拉过** —— 交给 adapter 当 initial |
/// | `''` | 拉过，上游说「从空开始」 |
///
/// 跟「0 和不知道是两件事」同一条账：合成一个值之后，再想问
/// 「这个 adapter 到底连通过没有」就只能靠猜。
///
/// # `last_error` 成功时清成 NULL
///
/// 不清的话，一周后翻这张表会看到一条三天前的错，以为它现在坏了。
/// 坏掉的东西要显眼 —— 但同时**好了也必须看得出来**，否则这个字段就没有读的价值。
///
/// # 这轮故意不加的列
///
/// `fail_streak`（连续失败次数，给退避用）：现在还没有 poll 循环去消费它。
/// 加了没人写的列就是设计债 —— 等真写退避那天再加。
const V5: &str = "
CREATE TABLE IF NOT EXISTS mail_adapter_state (
    channel      TEXT PRIMARY KEY,   -- 通道名（Channel::as_str）
    cursor       TEXT,               -- 已提交的游标；NULL = 从没成功拉过
    last_poll_at TEXT,               -- 最近一次尝试（成功失败都写）
    last_ok_at   TEXT,               -- 最近一次成功 = 游标推进的时刻
    last_error   TEXT                -- 最近一次失败；成功时清成 NULL
);
";

/// ## v6：授信名单（`mail_contact`）
///
/// # 它不是白名单
///
/// #1062 定的口径：**登记 = 可信，没登记 = 陌生；不做入站拒绝，陌生人照常叫醒。**
/// 这张表只影响**打出来那个标记**，不影响信收不收、人叫不叫。
///
/// 为什么不拦，是不对称：入站拒了**发信人不知道**（退信且不提示），
/// 出站拒了 agent 当场看见（`PublicNotAllowed`）。叫醒不构成危害，发出去才有危害。
///
/// # ⚠️ 只有两态，不要照旧稿加「三级」
///
/// 「trusted / known / unknown 三级授信」和「通配符只能给陌生人级」是
/// **11-26 15:52 我自己提的、已被否掉的版本**。煊 15:56 / 16:00 的原话是
/// 「仅仅只是个信息，不做任何硬门」「仅仅标明，不硬拦」。
///
/// ⇒ **这张表里没有「等级」列，也不该有。** 有 `label` 就是登记过，
///   没有这一行就是陌生。加一列 `tier` 的那天，先回去读 #1062 的现行口径。
///
/// # 为什么 `label` 不是 `from_name`
///
/// | | 谁说的 | 能不能拿来判断 |
/// |---|---|---|
/// | `mail_message.from_name` | 发信人**自称**（`From: 煊哥` 谁都能填） | **不能** |
/// | `mail_contact.label` | **用户**给的名字 | 这就是登记本身 |
///
/// 两者**永远不互相推导**。
///
/// # `addr` 存 `Address::key()`，不存原文
///
/// 跟 v1 的 `mail_recipient.addr` 同一条纪律：规范化之后的串。
/// 存原文的话 `Someone@QQ.COM` 和 `someone@qq.com` 会是两行 ——
/// 症状是「明明登记了，却还显示未登记」。
const V6: &str = "
CREATE TABLE IF NOT EXISTS mail_contact (
    addr       TEXT PRIMARY KEY,   -- Address::key() 规范化后的串
    label      TEXT NOT NULL,      -- ⚠️ 用户给的名字，不是发信人自称的 from_name
    note       TEXT,               -- 人给自己看的备注（「产品群里的那个」）
    created_at TEXT NOT NULL
);
";

/// **v7：`mail_recipient.addr_raw` —— 发出去的时候用原文，别用 `key()` 归一后的串。**
///
/// # 为什么 `addr` 不够
///
/// `addr` 存的是 `Address::key()`，local part **小写归一**。这个纪律对 email
/// 是对的（`Someone@QQ.COM` 和 `someone@qq.com` 是同一个人），对微信 openid 是错的：
///
/// | 通道 | local part | 大小写敏感 |
/// |---|---|---|
/// | `qq.com` 这类 | 人名 | 否 |
/// | 微信 `im.wechat` | `o9cq80yv5ZBbqGSbubDsA0Th88QE` | **是**，它是 base64 类编码 |
///
/// 2026-11-29 真机实测（同脚本、同 payload，只差大小写）：
///
/// | `to_user_id` | 上游 |
/// |---|---|
/// | `…5ZBbqG…` 原样 | `{"message_id":…}` ✅ |
/// | `…5zbbqg…` 小写 | `{"ret":-3,"errmsg":"invalid arguments"}` ❌ |
///
/// 症状特别坏：上游返回 `http=200`，我们记 `Retryable`，退避 20 次后 `failed`，
/// **全程没人知道**（失败对发件人可见还没做）。用户体感是「消息没到，也没提示」。
///
/// # 为什么不改 `key()`
///
/// `key()` 是整个邮局的比较口径（inbox / 未读 / 去重全走它），改它要动的是
/// 地址的统一约定。这一次的判据只到「出站时要原文」——所以只加一列，
/// 比较口径一动不动。哪天要做「按域声明大小写敏感」，那是域名注册表的活，
/// 跟本列不冲突（这列到时候仍然是对的那一半）。
///
/// ⚠️ **可空**。老行（v6 及以前落的）没有原文，信息已经丢了 ——
/// 它们回落到 `addr`（小写）。那不是 bug，是历史，出站时照旧可能发不到，
/// 只有「这个人又写过信」之后才自愈。
///
/// ⚠️ **去重仍然按 `addr`**。同一人两种写法是同一个 `addr`，
/// 读的人要按 `addr` 分组取 `addr_raw`（见 `deliver::who_has_outbound_conn`）——
/// 直接 `DISTINCT addr_raw` 会让同一个人出现两次，泵会判成「两个泵同时在跑」。
const V7: &str = "
ALTER TABLE mail_recipient ADD COLUMN addr_raw TEXT;
";

/// **v8：`mail_message.from_raw` —— 入站时把发件人的原文存下来。**
///
/// # v7 为什么不够（2026-11-29 真机撞出来的）
///
/// v7 给 `mail_recipient.addr_raw` 加了原文列，但那一列的来源是
/// 「同一个 `key()` 在**收件人行**里出现过原文」。而入站信的微信地址
/// **从不在收件人行里** —— 那封信的收件人是 `xiaoyue@legion.local`，
/// 微信那个人是**发件人**，只躺在 `mail_message.from_addr`，而那一列
/// 存的是 `key()`（小写）。
///
/// 于是 `addr_raw` 的写入路径是空的：`known_raw_for` 查不到任何原文 ⇒
/// 回落本次入参 ⇒ agent 回信时 `to=` 是从 inbox 抄的（小写）⇒
/// **`addr_raw` 写进去就是小写，这一列等于没起作用**。
///
/// 真机实测（v7 已上线的那个包）：`addr_raw` 与 `addr` 逐字节相同，
/// 发送成功靠的是 adapter 进程内的 `known_ids` 缓存 —— 进程一重启就没了。
///
/// # 这一列解决什么
///
/// 原文在 `post()` 手里就有（`Address` 的 local part 不做小写化，见
/// `address.rs` 的字段注释；入站适配器给的就是上游原文）。入站时把它落进
/// `from_raw`，出站时按 `key()` 找回来 —— 原文第一次有了
/// **不随进程重启消失**的家。
///
/// ⚠️ **可空**。v7 及以前落的信没有原文，信息已经丢了。它们照旧可能发不到
/// （这是历史，不是 bug）；某个人再写一封信就自愈。
///
/// ⚠️ 比较口径**仍然是 `key()`**：本列只给「交给适配器的那一个串」用。
const V8: &str = "
ALTER TABLE mail_message ADD COLUMN from_raw TEXT;
";

/// **v9：`mail_adapter_state.identity` —— 游标属于哪个上游账号。**
///
/// # 为什么游标必须记身份（2026-11-29 真机撞出来的）
///
/// 实测现场：微信重新扫码会注册一个**新的 bot**（token 里的 bot id 变了），
/// 而 `mail_adapter_state` 里留着上一个 bot 跑出来的游标。拿旧游标去问新 bot：
///
/// ```text
/// HTTP 200 · ret=0 · errcode 空 · 18 秒正常超时 · 0 条 · last_ok_at 照常刷新
/// ```
///
/// **每一处都说「好着」，只有消息永远不来。** 库里 `last_error` 为 NULL、
/// 界面上「已绑定」、进程每 19 秒成功一轮 —— 这是最坏的失败形态：静默且自证健康。
///
/// 上游对「不认识的位置」不给错，它返回自己记的位置 + 0 条。所以判据不能指望
/// 上游发难，只能自己比：**这个游标是谁的**。
///
/// # 为什么不是「绑定时清一次游标」就够
///
/// 绑定动作只覆盖「用户点了绑定」这一条路。还有：手改 secrets 里的 token、
/// 把整个 profile 目录拷贝给别人、回滚到旧版本再升上来。身份写在库里，
/// poll 每轮自己比对，这几条路一起被兜住，而且不依赖调用方记得清。
///
/// # 老库升上来会怎样
///
/// `identity` 是 NULL，而游标非 NULL ⇒ 判为「不知道是谁的」⇒ **作废重拉一次**。
/// 代价是重放上游还留着的那一批（幂等键 `message_id` 会把已落库的挡掉，
/// `PollReport::duplicated` 会如实计数）；收益是不把可能的脏游标永久认领。
/// **往响的那边倒**：重放看得见，静默收不到信看不见。
const V9: &str = "
ALTER TABLE mail_adapter_state ADD COLUMN identity TEXT;
";

/// **v10：`mail_rejected` —— 发不出去的信也要留一条痕。**
///
/// # 为什么不能只用「返回 `Err`」交代
///
/// `post()` 在 `hop > HOP_MAX` 时整封不落库是对的（静默降级比报错糟），但它把
/// **唯一一次有人知道这件事的机会**丢在了那一次调用的返回值里：
///
/// - 发信人这边：读完那次返回就往下走了，隔一轮连「我发过一封」都不记得；
/// - 收信人那边：看到的是「他没回我」——实际上他回了，被拦在门口。
///
/// 真机踩过（#1091）：一天里 `send_msg` 有 3 次没发出去，其中 2 封**永久消失**，
/// 是事后去翻审计流水才确认的。审计流水不是为这个用途设计的：不在 agent 的常规
/// 视野里、要自己去翻，而且它的 `detail` 受工具结果保留期约束。
///
/// # 为什么是新表，不是复用 `mail_message`
///
/// `mail_message.thread_id` 是 NOT NULL + 外键。要在信表里记一封被拒的信，就得给它
/// 造一条 thread 行 —— 而 `post_tx` 特意把深度判定放在归串**之前**，就是为了
/// 「到顶时不留一条空 thread」。复用等于把那个决定反过来。
///
/// 也不并进 `mail_recipient` 的投递状态：那张表记的是「投过没投出去」，有行、有
/// `attempts`、会退避重试。被拒的信**从来没有进过投递队列**，它永远不来。
/// 并进去等于让人一直等一封不会到的信（#1091 §三 5）。
///
/// # 为什么正文也存
///
/// 单子那 2 封「永久消失」的损失是**内容**，不是计数。只记一个数字，发信人要重发
/// 就得重写一遍 —— 而最有价值的那一封（13:31 那封直接反驳他判据的）恰好是最后一封。
/// 被拒是罕见事件（当天 3 封），存全文的代价可以忽略。
///
/// # 老库升上来会怎样
///
/// 干净的 `CREATE TABLE`。不碰任何已有表，因此不受 `PRAGMA foreign_keys` 与
/// 事务内设 `OFF` 那个 no-op 的影响。升上来之后旧记录当然不存在 —— 那张表从空开始，
/// 而「空」在这里的含义是**准确地**「v10 之后没有被拒的信」，不是「从来没有过」。
const V10: &str = "
CREATE TABLE IF NOT EXISTS mail_rejected (
    id          TEXT PRIMARY KEY,
    from_addr   TEXT NOT NULL,
    recipients  TEXT NOT NULL,
    subject     TEXT NOT NULL,
    body_text   TEXT,
    hop         INTEGER NOT NULL,
    max_hop     INTEGER NOT NULL,
    reason      TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS mail_rejected_from_time
    ON mail_rejected(from_addr, created_at);
";

const V11: &str = "
-- ⭐ #1032：把 `disposition` 整个删掉。
--
-- 为什么删：`wakes_recipient()` 在 #1031 已删，`closes_thread()` 是它最后一个
-- 行为，而那个行为只写一个状态位 + 回一句提示，**没有任何闸门**。真实库里
-- `landed_in_closed_thread` 的发生次数是 0 —— 关了串从来没有人再进来过。
--
-- 防回声震荡现在靠 `hop` 硬门 + `expects_reply` 语义约定，两件都不依赖本列。
--
-- ⚠️ 顺序不能反：`mail_thread.state` 被 `idx_mail_thread_state` 引用着，
--    带索引引用的列 DROP COLUMN 会报 `error in index ... after drop column`。
--    先删索引，再删列。
--
-- ⚠️ 这里**不需要** 12 步表重建。正文里那句「SQLite 不支持删带 CHECK 的列」
--    是错的 —— 3.45.1 实测：带 CHECK 的列可以 DROP COLUMN，行保留。
--    它真正拒绝的只有「被索引/主键/唯一约束引用」的列。
DROP INDEX IF EXISTS idx_mail_thread_state;
ALTER TABLE mail_thread DROP COLUMN state;
ALTER TABLE mail_thread DROP COLUMN closed_at;
ALTER TABLE mail_message DROP COLUMN disposition;
";

/// **v12：`mail_attachment.storage` 加一格 `unavailable` —— 「引用了、但字节没拿到」。**
///
/// # 为什么非得新开一格
///
/// #1336 §六④：「引用了但拿不到」和「根本没有附件」**不能长得一样**。
/// 现有四格每一格都会撒谎：
///
/// | 格 | 它的意思 | 拿它放 `Unavailable` 为什么不行 |
/// |---|---|---|
/// | `ref` | 源头还在，只记指针 | 试过了、没拿到 —— 说「源头还在」是骗人 |
/// | `gone` | 曾经有、已经删了 | 从来没有过 |
/// | `blob` | 我们存了字节 | 没有字节（不许编一个 path，§五.4） |
/// | `inline` | 字节在库里 | 同上 |
///
/// # 为什么是重建表，不是 ALTER
///
/// SQLite 改不了已有的 CHECK（`storage IN (…)` 是 v1 就写死的）。
/// ⇒ 标准 12 步表重建的简版：建新表 → 原样搬 → 删旧表 → 改名 → 重建索引。
/// 老行**原样搬过去**（一列都不丢）—— 「老数据不用迁」跟「老数据丢了」不是一回事。
///
/// 两列只给 `unavailable` 用：
/// - `unavailable_reason`：为什么没拿到（如 `too_large(26214400)`）
/// - `upstream_refs`：上游给的可重放引用**原样**（JSON 对象，adapter 不解释）
const V12: &str = "
CREATE TABLE mail_attachment_v12 (
    id          TEXT PRIMARY KEY,
    message_id  TEXT NOT NULL REFERENCES mail_message(id) ON DELETE CASCADE,
    filename    TEXT,
    mime        TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes  INTEGER NOT NULL DEFAULT 0,
    sha256      TEXT,
    storage     TEXT NOT NULL
                CHECK (storage IN ('ref','blob','inline','gone','unavailable')),
    uri         TEXT,
    blob_path   TEXT,
    inline_data BLOB,
    unavailable_reason TEXT,
    upstream_refs      TEXT
);
INSERT INTO mail_attachment_v12
   (id, message_id, filename, mime, size_bytes, sha256, storage, uri, blob_path, inline_data)
SELECT id, message_id, filename, mime, size_bytes, sha256, storage, uri, blob_path, inline_data
  FROM mail_attachment;
DROP TABLE mail_attachment;
ALTER TABLE mail_attachment_v12 RENAME TO mail_attachment;
CREATE INDEX IF NOT EXISTS idx_mail_attachment_msg ON mail_attachment(message_id);
";

/// **v13：`mail_attachment.gone_at` —— blob 到期删掉的那一刻（#1678）。**
///
/// 没有这一列时，「附件曾经存过、过期删了」跟「从来没有过这个附件」
/// 在库里长得一模一样（都是 `storage = 'gone'`，且 `blob_path` 已被清空）。
/// 正文那边早就有 `body_gone_at` 这个成例。
///
/// 纯加列，不动老行（全为 NULL = 没记过）。
const V13: &str = "
ALTER TABLE mail_attachment ADD COLUMN gone_at TEXT;
";

/// 版本 → DDL。加迁移就往后追加，**不跳版**。
const MIGRATIONS: &[(i64, &str)] = &[
    (1, V1),
    (2, V2),
    (3, V3),
    (4, V4),
    (5, V5),
    (6, V6),
    (7, V7),
    (8, V8),
    (9, V9),
    (10, V10),
    (11, V11),
    (12, V12),
    (13, V13),
];

/// 把邮局的表迁到 [`SCHEMA_VERSION`]。**幂等**，每次启动都可以无条件调。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    /// ⭐ v11：删 `disposition` / `state` / `closed_at` —— **列没了，行必须在**。
    ///
    /// 这是整个迁移里唯一真正危险的一步：`DROP COLUMN` 如果写在错的表上、
    /// 或者索引没先删，轻的报错，重的会重建表而丢行。
    ///
    /// 所以判据不能只盯「列不在了」——**那只证明了删成功，没证明数据还在**。
    /// 必须同时验：老信的字面字段、老串的 `msg_count`。
    #[test]
    fn v11_drops_columns_but_keeps_rows() {
        let db = Db::open_in_memory().unwrap();
        // 老库：只跑到 v2，插入带 disposition / state 的真实行
        db.migrate(MODULE, 1, V1).unwrap();
        db.migrate(MODULE, 2, V2).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at, msg_count)
                 VALUES ('th_v11', 'legion', '2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z', 3)",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, subject,
                    created_at, disposition)
                 VALUES ('m_v11', 'th_v11', 'legion', 'x@legion.local', '老信标题',
                    '2026-01-01T00:00:00Z', 'over')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        // 一路升到最新
        migrate(&db).unwrap();

        db.with(|c| {
            let mcols: Vec<String> = {
                let mut st = c.prepare("PRAGMA table_info(mail_message)")?;
                let rows = st.query_map([], |r| r.get::<_, String>(1))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            assert!(
                !mcols.iter().any(|x| x == "disposition"),
                "disposition 应该被删了"
            );

            let tcols: Vec<String> = {
                let mut st = c.prepare("PRAGMA table_info(mail_thread)")?;
                let rows = st.query_map([], |r| r.get::<_, String>(1))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            assert!(!tcols.iter().any(|x| x == "state"), "state 应该被删了");
            assert!(
                !tcols.iter().any(|x| x == "closed_at"),
                "closed_at 应该被删了"
            );

            let idx: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master
                  WHERE type='index' AND name='idx_mail_thread_state'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(idx, 0, "idx_mail_thread_state 应该跟着 state 一起没了");

            // ⭐ 行必须在，字面字段一个不能少
            let (subj, from, body_ok): (String, String, bool) = c.query_row(
                "SELECT subject, from_addr, created_at IS NOT NULL
                   FROM mail_message WHERE id = 'm_v11'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(subj, "老信标题", "删列不能丢信");
            assert_eq!(from, "x@legion.local");
            assert!(body_ok);

            let (msg_count, last_at): (i64, String) = c.query_row(
                "SELECT msg_count, last_at FROM mail_thread WHERE id = 'th_v11'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(msg_count, 3, "删列不能丢串的计数");
            assert_eq!(last_at, "2026-01-02T00:00:00Z");
            Ok(())
        })
        .unwrap();
    }

    /// ⭐ v12：`mail_attachment` 重建表 —— `storage` 多一格 `unavailable` + 两列。
    ///
    /// 重建表（建新 → 搬 → 删旧 → 改名）是**最容易丢行**的一种迁移。
    /// 判据不能只看「新列在不在」——要同时验：**老行原样还在、字面字段一个不少**，
    /// 而且新的一格真能写、旧的非法值仍被 CHECK 拒。
    #[test]
    fn v12_upgrade_keeps_attachment_rows_and_allows_unavailable() {
        let db = Db::open_in_memory().unwrap();
        for (version, sql) in [
            (1i64, V1),
            (2, V2),
            (3, V3),
            (4, V4),
            (5, V5),
            (6, V6),
            (7, V7),
            (8, V8),
            (9, V9),
            (10, V10),
            (11, V11),
        ] {
            db.migrate(MODULE, version, sql).unwrap();
        }
        // v11 时期的现场：一封带两条附件的老信（blob + inline）
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at, msg_count)
                 VALUES ('th_v12', 'weixin', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', 1)",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, subject,
                    created_at, body_storage, direction)
                 VALUES ('m_v12', 'th_v12', 'weixin', 'a@im.wechat', '',
                    '2026-12-01T00:00:00Z', 'inline', 'in')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_attachment
                   (id, message_id, filename, mime, size_bytes, storage, uri, blob_path, inline_data)
                 VALUES ('at_blob', 'm_v12', 'a.jpg', 'image/jpeg', 4, 'blob',
                         NULL, '2026-12-01/legion-mail-1-0.jpg', NULL)",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_attachment
                   (id, message_id, filename, mime, size_bytes, storage, inline_data)
                 VALUES ('at_inline', 'm_v12', NULL, 'application/octet-stream', 2, 'inline', X'0203')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);

        db.with(|c| {
            // ⭐ 老行原样还在，字面字段一个不少
            let (n, filename, storage, blob_path, size): (
                i64,
                Option<String>,
                String,
                Option<String>,
                i64,
            ) = c.query_row(
                "SELECT COUNT(*), MAX(filename), MAX(storage), MAX(blob_path), MAX(size_bytes)
                   FROM mail_attachment
                  WHERE message_id = 'm_v12' AND storage = 'blob'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            assert_eq!(n, 1, "重建表不能丢附件行");
            assert_eq!(filename.as_deref(), Some("a.jpg"));
            assert_eq!(storage, "blob");
            assert_eq!(blob_path.as_deref(), Some("2026-12-01/legion-mail-1-0.jpg"));
            assert_eq!(size, 4);

            let (n2, storage2): (i64, String) = c.query_row(
                "SELECT COUNT(*), MAX(storage) FROM mail_attachment
                  WHERE message_id = 'm_v12' AND storage = 'inline'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!((n2, storage2.as_str()), (1, "inline"), "inline 那行也要在");

            let inline: Vec<u8> = c.query_row(
                "SELECT inline_data FROM mail_attachment WHERE id = 'at_inline'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(inline, vec![2u8, 3], "inline_data 要原样搬过来");

            // 索引还在（DROP TABLE 会把索引一起带走）
            let idx: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master
                  WHERE type='index' AND name='idx_mail_attachment_msg'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(idx, 1, "idx_mail_attachment_msg 要重建");

            // ⭐ 新的一格能写（CHECK 认 unavailable）
            c.execute(
                "INSERT INTO mail_attachment
                   (id, message_id, storage, unavailable_reason, upstream_refs)
                 VALUES ('at_unavail', 'm_v12', 'unavailable', 'too_large(26214400)', '{\"a\":\"b\"}')",
                [],
            )
            .expect("v12 的 storage CHECK 要认 unavailable");

            // 旧的非法值仍被拒（CHECK 没被搬松）
            let bad = c.execute(
                "INSERT INTO mail_attachment (id, message_id, storage)
                 VALUES ('at_bad', 'm_v12', 'nope')",
                [],
            );
            assert!(bad.is_err(), "CHECK 被搬松了：非法 storage 写进去了");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 这条是 ADR 式的护栏：忘了改 `SCHEMA_VERSION` ⇒ 这里先红。
    #[test]
    fn schema_version_matches_migrations() {
        let db = fresh();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        assert_eq!(
            MIGRATIONS.last().map(|(v, _)| *v),
            Some(SCHEMA_VERSION),
            "MIGRATIONS 的最后一项跟 SCHEMA_VERSION 对不上"
        );
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = fresh();
        migrate(&db).unwrap(); // 第二遍不该报错
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    /// ⚠️ **v5：新代码 + 老库** —— 用户手上升级前就是这个状态（只跑到 v4）。
    ///
    /// `migrate()` 每次启动都无条件执行，写错第一个中招的是**用户正在用的真库**，
    /// 不是 CI。所以「已有一个装了数据的 v4 库，升到 v5」必须单独验：
    /// 1. 不报错
    /// 2. 老数据一行不少
    /// 3. 新表能用
    #[test]
    fn v5_upgrade_from_v4_creates_adapter_state() {
        let db = Db::open_in_memory().unwrap();
        for (version, sql) in [(1i64, V1), (2, V2), (3, V3), (4, V4)] {
            db.migrate(MODULE, version, sql).unwrap();
        }
        // 老库里确实有东西（空库升上来能过，不代表有数据的库能过）
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_old', 'weixin', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap();

        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        let threads: i64 = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_thread", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(threads, 1, "迁移不能动老数据");

        // 游标表的 `cursor` 必须是可空的 —— NULL「从没拉过」这条语义就住在那里
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_adapter_state (channel) VALUES ('weixin')",
                [],
            )?;
            Ok(())
        })
        .expect("v5 的表必须能写，而且只给 channel 就该能写进去");
    }

    /// ⚠️ **v6：新代码 + 老库（v5）** —— 用户手上升级前就是这个状态。
    ///
    /// `migrate()` 每次启动无条件执行，写错第一个中招的是**用户正在用的真库**。
    /// 这条验三件：不报错 / 老数据一行不少 / 新表能用且只给必要列就能写。
    #[test]
    fn v6_upgrade_from_v5_creates_contact_table() {
        let db = Db::open_in_memory().unwrap();
        for (version, sql) in [(1i64, V1), (2, V2), (3, V3), (4, V4), (5, V5)] {
            db.migrate(MODULE, version, sql).unwrap();
        }
        // 老库里有东西（空库升上来能过，不代表有数据的库能过）
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_old', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_old', 'th_old', 'legion', 'x@legion.local', '2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap();

        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        db.with(|c| {
            let n: i64 = c.query_row("SELECT COUNT(*) FROM mail_thread", [], |r| r.get(0))?;
            assert_eq!(n, 1, "迁移不能动老数据");
            // 只给必要列就该能写进去（`note` 可空）
            c.execute(
                "INSERT INTO mail_contact (addr, label, created_at)
                 VALUES ('someone@qq.com', '某人', '2026-01-01T00:00:00Z')",
                [],
            )
            .expect("v6 的表必须能写，而且 note 可空");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **v7：新代码 + 老库（v6）** —— 用户手上升级前就是这个状态。
    ///
    /// 这条的判据跟 v5 / v6 不同：v7 **没建表**，只给已有的
    /// `mail_recipient` 加一列。所以真正要验的是三件：
    ///
    /// 1. 老行（v6 里没有 `addr_raw` 这回事）升上来**不报错**
    /// 2. 老行的 `addr_raw` 是 **NULL** —— 不是空串、也不是抄出来的
    ///    （空串会让 `COALESCE` 认为「有原文」，出站就拿空串去发）
    /// 3. 新行能写 `addr_raw`
    #[test]
    fn v7_upgrade_from_v6_adds_nullable_addr_raw() {
        let db = Db::open_in_memory().unwrap();
        for (version, sql) in [(1i64, V1), (2, V2), (3, V3), (4, V4), (5, V5), (6, V6)] {
            db.migrate(MODULE, version, sql).unwrap();
        }
        // v6 时期的数据：那时想存原文也没地方存
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_v6', 'weixin', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_v6', 'th_v6', 'weixin', 'someone@im.wechat', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_recipient (message_id, addr, role)
                 VALUES ('m_v6', 'o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat', 'to')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap();

        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        db.with(|c| {
            let (n, raw): (i64, Option<String>) = c.query_row(
                "SELECT COUNT(*), MAX(addr_raw) FROM mail_recipient",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(n, 1, "迁移不能动老数据");
            assert_eq!(
                raw, None,
                "老行必须是 NULL（不是空串）—— NULL 才会回落 addr"
            );

            // 新行：写原文这条路要通
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_v7', 'th_v6', 'weixin', 'someone@im.wechat', '2026-01-02T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_recipient (message_id, addr, addr_raw, role)
                 VALUES ('m_v7', 'o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat',
                         'o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat', 'to')",
                [],
            )
            .expect("v7 的列必须能写");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **v8：新代码 + 老库（v7）** —— 用户手上升级前就是这个状态。
    ///
    /// 跟 v7 一样只加一列，所以验三件：
    ///
    /// 1. 老行升上来**不报错**（v7 里没有 `from_raw` 这回事）
    /// 2. 老行的 `from_raw` 是 **NULL** —— 不是空串。空串会被
    ///    `SELECT ... WHERE from_raw IS NOT NULL` 当成「有原文」，
    ///    于是拿空串去发，比早落回小写还难查
    /// 3. 新行能写 `from_raw`
    #[test]
    fn v8_upgrade_from_v7_adds_nullable_from_raw() {
        let db = Db::open_in_memory().unwrap();
        for (version, sql) in [
            (1i64, V1),
            (2, V2),
            (3, V3),
            (4, V4),
            (5, V5),
            (6, V6),
            (7, V7),
        ] {
            db.migrate(MODULE, version, sql).unwrap();
        }
        // v7 时期的数据：那时想存发件人原文也没地方存
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_v7', 'weixin', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_v7b', 'th_v7', 'weixin',
                         'o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat', '2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap();

        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        db.with(|c| {
            let (n, raw): (i64, Option<String>) = c.query_row(
                "SELECT COUNT(*), MAX(from_raw) FROM mail_message",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(n, 1, "迁移不能动老数据");
            assert_eq!(
                raw, None,
                "老行必须是 NULL（不是空串）—— 空串会被当成「有原文」拿去发"
            );

            // 新行：写发件人原文这条路要通
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, from_raw, created_at)
                 VALUES ('m_v8', 'th_v7', 'weixin',
                         'o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat',
                         'o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat', '2026-01-02T00:00:00Z')",
                [],
            )
            .expect("v8 的列必须能写");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **v9：新代码 + 老库（v8）** —— 游标列旁边多一个「这游标是谁的」。
    ///
    /// 验四件：
    ///
    /// 1. 老行升上来**不报错**，老游标**原封不动**（迁移不替人清游标）
    /// 2. 老行的 `identity` 是 **NULL** —— 语义是「不知道这个游标是谁留下的」，
    ///    跟「知道、但没有」不是一回事：`poll_into` 靠这个 NULL 决定作废重拉
    /// 3. 新值能写 `identity`
    /// 4. 迁移幂等（启动时无条件调）
    #[test]
    fn v9_upgrade_from_v8_adds_nullable_identity() {
        let db = Db::open_in_memory().unwrap();
        for (version, sql) in [
            (1i64, V1),
            (2, V2),
            (3, V3),
            (4, V4),
            (5, V5),
            (6, V6),
            (7, V7),
            (8, V8),
        ] {
            db.migrate(MODULE, version, sql).unwrap();
        }
        // v8 时期的现场：一个属于「某个 bot」的游标，没有身份可记
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_adapter_state (channel, cursor, last_poll_at, last_ok_at, last_error)
                 VALUES ('weixin', 'ChAICRD0/bK0ojQYhqbbrqI0',
                         '2026-11-29T09:56:58Z', '2026-11-29T09:56:58Z', NULL)",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap();

        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        db.with(|c| {
            let (n, cursor, identity): (i64, Option<String>, Option<String>) = c.query_row(
                "SELECT COUNT(*), MAX(cursor), MAX(identity) FROM mail_adapter_state",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(n, 1, "迁移不能动老的游标行");
            assert_eq!(
                cursor.as_deref(),
                Some("ChAICRD0/bK0ojQYhqbbrqI0"),
                "迁移不许顺手清游标 —— 清游标是 poll_into 的判断，不是迁移的事"
            );
            assert_eq!(
                identity, None,
                "老行的 identity 必须是 NULL（不知道是谁的），不是空串"
            );
            Ok(())
        })
        .unwrap();

        // 幂等：启动时会再调一次
        migrate(&db).unwrap();

        // 新值能写
        db.with(|c| {
            c.execute(
                "UPDATE mail_adapter_state SET identity = '735a7cad61e3' WHERE channel = 'weixin'",
                [],
            )
            .expect("v9 的列必须能写");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ v6 的表里**不该有「授信等级」列** —— #1062 的现行口径只有两态。
    ///
    /// 这条是防「照旧稿加三级」的护栏：加了 `tier` / `level` / `trust` 这类列，
    /// 这里先红。带子域的通配符同理没地方存。
    #[test]
    fn v6_contact_has_no_tier_column() {
        let db = fresh();
        db.with(|c| {
            let cols: Vec<String> = {
                let mut st = c.prepare("PRAGMA table_info(mail_contact)")?;
                let rows = st.query_map([], |r| r.get::<_, String>(1))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            for banned in ["tier", "level", "trust", "trusted", "grade"] {
                assert!(
                    !cols.iter().any(|x| x == banned),
                    "mail_contact 不该有 {banned} 列 —— #1062 只有「登记 / 没登记」两态"
                );
            }
            // 正向：这四列在
            for want in ["addr", "label", "note", "created_at"] {
                assert!(cols.iter().any(|x| x == want), "mail_contact 缺 {want} 列");
            }
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **新代码 + 老库** —— 这是迁移设计最容易漏的一条。
    ///
    /// `db.migrate` 按版本记账，所以「只跑过 v1 的库」是真实存在的状态（用户手上升级前就是这个）。
    /// 这里手造那个状态，再迁到最新，验证：
    /// 1. 不报错（`ALTER TABLE ADD COLUMN` 能接上）
    /// 2. 老行拿到默认值（`reply` / `open`）—— 即 **v2 之前的行为不变**
    #[test]
    fn v2_upgrade_keeps_existing_rows_as_reply_and_open() {
        let db = Db::open_in_memory().unwrap();
        // 只跑 v1：手工迁，不走 `migrate()`
        db.migrate(MODULE, 1, V1).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_old', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_old', 'th_old', 'legion', 'x@legion.local', '2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        // 只跑到 v2 验老库拿到的默认值。
        //
        // ⚠️ 不能调 `migrate()` —— 那会一路跑到 v11，而 v11 把这三列又删了。
        //   这条测试验的是 **v2 那一步** 给老行的默认值，下一条 `v11_...`
        //   验的是 v11 删列之后行还在。两步分开各验各的。
        db.migrate(MODULE, 2, V2).unwrap();

        db.with(|c| {
            let disp: String = c.query_row(
                "SELECT disposition FROM mail_message WHERE id = 'm_old'",
                [],
                |r| r.get(0),
            )?;
            let (state, closed): (String, Option<String>) = c.query_row(
                "SELECT state, closed_at FROM mail_thread WHERE id = 'th_old'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(disp, "reply", "老信必须保持 v2 之前的行为（都投）");
            assert_eq!(state, "open");
            assert_eq!(closed, None);
            Ok(())
        })
        .unwrap();
    }

    /// 两列都在，且 CHECK 真的拦得住。
    ///
    /// ⚠️ 手动只跑 v1+v2：`fresh()` 会跑到 v11，而 v11 把这两列删了。
    #[test]
    fn v2_columns_and_check_constraints() {
        let db = Db::open_in_memory().unwrap();
        db.migrate(MODULE, 1, V1).unwrap();
        db.migrate(MODULE, 2, V2).unwrap();
        db.with(|c| {
            // 先直接验列在（比「INSERT 能过」直接）
            let cols: Vec<String> = {
                let mut st = c.prepare("PRAGMA table_info(mail_message)")?;
                let rows = st.query_map([], |r| r.get::<_, String>(1))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            assert!(cols.iter().any(|x| x == "disposition"), "缺 disposition 列");

            let tcols: Vec<String> = {
                let mut st = c.prepare("PRAGMA table_info(mail_thread)")?;
                let rows = st.query_map([], |r| r.get::<_, String>(1))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            assert!(tcols.iter().any(|x| x == "state"), "缺 state 列");
            assert!(tcols.iter().any(|x| x == "closed_at"), "缺 closed_at 列");

            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_x', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_x', 'th_x', 'legion', 'x@legion.local', '2026-01-01T00:00:00Z')",
                [],
            )?;

            // CHECK 必须拦：没有这个值
            assert!(c
                .execute(
                    "UPDATE mail_message SET disposition = 'roger' WHERE id = 'm_x'",
                    [],
                )
                .is_err());
            assert!(c
                .execute(
                    "UPDATE mail_thread SET state = 'maybe' WHERE id = 'th_x'",
                    [],
                )
                .is_err());
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **新代码 + 只跑过 v1/v2 的库** —— v3 版的同一道闸门。
    ///
    /// 老信（v3 之前落的）拿不到发信人的声明：`expects_reply = 0`（知会）。
    ///
    /// ⚠️ 这是**唯一**说得过去的老信取值：那些信的发信人从来没被问过
    /// 「要不要人回」。默认成 1 等于替所有历史发信人声称「我在等你回」，
    /// 而收件人会真的去回。
    #[test]
    fn v3_upgrade_keeps_existing_rows_as_plain_notice() {
        let db = Db::open_in_memory().unwrap();
        // 只跑到 v2：手工迁，不走 `migrate()`
        db.migrate(MODULE, 1, V1).unwrap();
        db.migrate(MODULE, 2, V2).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_v2', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_v2', 'th_v2', 'legion', 'x@legion.local', '2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        migrate(&db).unwrap(); // 只会跑 v3

        db.with(|c| {
            let n: i64 = c.query_row(
                "SELECT expects_reply FROM mail_message WHERE id = 'm_v2'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 0, "老信必须是「知会」，不能替历史发信人声称他在等人回");
            Ok(())
        })
        .unwrap();
    }

    /// v3 的列在，且 CHECK 拦得住 `2` / `-1`。
    ///
    /// ⚠️ 这条拦的不是「代码写错」——`bool` 转 i64 只会是 0/1。
    /// 它拦的是**绕过应用层的写入**（adapter 直插、手工 UPDATE、将来的同步脚本）。
    /// DDL 里的约束，如果没有一条测试绕过应用层撞它，它就只是一行注释。
    #[test]
    fn v3_column_rejects_values_beyond_bool() {
        let db = fresh();
        db.with(|c| {
            let cols: Vec<String> = {
                let mut st = c.prepare("PRAGMA table_info(mail_message)")?;
                let rows = st.query_map([], |r| r.get::<_, String>(1))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            assert!(
                cols.iter().any(|x| x == "expects_reply"),
                "缺 expects_reply 列"
            );

            c.execute(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                 VALUES ('th_e', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [],
            )?;
            c.execute(
                "INSERT INTO mail_message (id, thread_id, channel, from_addr, created_at)
                 VALUES ('m_e', 'th_e', 'legion', 'x@legion.local', '2026-01-01T00:00:00Z')",
                [],
            )?;

            for bad in ["2", "-1"] {
                assert!(
                    c.execute(
                        &format!("UPDATE mail_message SET expects_reply = {bad} WHERE id = 'm_e'"),
                        [],
                    )
                    .is_err(),
                    "expects_reply 只该收 0/1，却收下了 {bad}"
                );
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn four_tables_exist() {
        let db = fresh();
        db.with(|c| {
            let n: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE type = 'table' AND name IN
                   ('mail_thread','mail_message','mail_recipient','mail_attachment')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 4, "四张表没建全");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 负向：`todo_item` 不许出现在邮局的 schema 里。
    ///
    /// 这条钉的是**边界**，不是命名：todo 是调用方，邮局不认识它。
    /// 哪天有人「顺手」把 todo_id 加进来，这里先红。
    #[test]
    fn no_todo_reference_in_schema() {
        let db = fresh();
        db.with(|c| {
            let n: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE sql LIKE '%todo%'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 0, "邮局的 schema 里出现了 todo —— 方向反了");
            Ok(())
        })
        .unwrap();
    }

    /// 正文三态 + 出入站方向的 CHECK 约束必须真的拒非法值。
    #[test]
    fn check_constraints_reject_bad_values() {
        let db = fresh();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                   VALUES ('t1', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;

            let base = "INSERT INTO mail_message
                (id, thread_id, channel, from_addr, created_at, body_storage, direction)
                VALUES (?1, 't1', 'legion', 'a@legion.local', '2026-01-01T00:00:00Z', ?2, ?3)";

            // 合法，先确认这条基线本身能写进去（否则下面两条"失败"没有意义）
            c.execute(base, rusqlite::params!["m_ok", "inline", "in"])?;

            let bad_storage = c.execute(base, rusqlite::params!["m_bad1", "uri", "in"]);
            assert!(bad_storage.is_err(), "body_storage 接受了非法值 'uri'");

            let bad_direction = c.execute(base, rusqlite::params!["m_bad2", "inline", "both"]);
            assert!(bad_direction.is_err(), "direction 接受了非法值 'both'");
            Ok(())
        })
        .unwrap();
    }

    /// 删串要连带删信和收件记录（CASCADE），不能留孤儿。
    #[test]
    fn deleting_thread_cascades() {
        let db = fresh();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                   VALUES ('t1', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO mail_message
                   (id, thread_id, channel, from_addr, created_at)
                   VALUES ('m1', 't1', 'legion', 'a@legion.local', '2026-01-01T00:00:00Z');
                 INSERT INTO mail_recipient (message_id, addr)
                   VALUES ('m1', 'b@legion.local');",
            )?;
            c.execute("DELETE FROM mail_thread WHERE id = 't1'", [])?;

            let left: i64 = c.query_row(
                "SELECT (SELECT count(*) FROM mail_message)
                      + (SELECT count(*) FROM mail_recipient)",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(left, 0, "删串之后留下孤儿行");
            Ok(())
        })
        .unwrap();
    }

    /// 幂等索引：同一个外部消息重复写 ⇒ 第二行必须被拒。
    #[test]
    fn external_id_is_unique_per_channel() {
        let db = fresh();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                   VALUES ('t1', 'gitea', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;
            let ins = "INSERT INTO mail_message
                (id, thread_id, channel, external_id, from_addr, created_at)
                VALUES (?1, 't1', 'gitea', ?2, 'ci@gitea.local', '2026-01-01T00:00:00Z')";
            c.execute(ins, rusqlite::params!["m1", "issue:817"])?;
            let dup = c.execute(ins, rusqlite::params!["m2", "issue:817"]);
            assert!(dup.is_err(), "同一个 external_id 写进了两行 —— 幂等没生效");

            // 不同 channel 的同名 external_id 应当允许（各自是各自的来源）
            c.execute(ins, rusqlite::params!["m3", "issue:817"]).ok();
            Ok(())
        })
        .unwrap();
    }
}
