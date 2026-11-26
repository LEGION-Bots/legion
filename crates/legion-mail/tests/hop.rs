//! `mail_message.hop` —— 这一跳有多深（`schema::V4`）。
//!
//! 判据的锚在 `PostOrigin` 上，不在「有没有开新串」上：
//!
//! | 起点 | 谁写 | hop |
//! |---|---|---|
//! | `Fresh` | 人说话 / 引擎的其他注入 | `0` |
//! | `External` | adapter 收进来的外部信 | `0` |
//! | `Woken(ids)` | 泵叫醒的那一轮 | `1 + max(ids 各自的 hop)` |
//!
//! ⚠️ 这些走的是**公开 API**（`post()`），不是直接写 SQL ——
//! 否则测的是「列建对了」，不是「深度算对了」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{post, NewRecipient, PostError, PostOrigin, HOP_MAX};
use legion_mail::schema::migrate;

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

/// 一封内部消息，起点由调用方指定，**不带** `in_reply_to`
/// （hop 只看 `origin`，不看 `in_reply_to` —— 这是本 PR 的口径）。
fn msg(from: &str, to: &str, subject: &str, origin: PostOrigin) -> legion_mail::NewMessage {
    let mut m = legion_mail::NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    m.origin = origin;
    m
}

fn count(db: &Db, sql: &str) -> i64 {
    db.with(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .unwrap()
}

// ─────────────────── 三态各自的深度 ───────────────────

#[test]
fn 人起的那一跳是零() {
    let db = fresh();
    let out = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "在吗",
            PostOrigin::Fresh,
        ),
    )
    .unwrap();
    assert_eq!(out.hop, 0, "人起的那一跳是链根");
}

#[test]
fn 外部来信也是零() {
    let db = fresh();
    let out = post(
        &db,
        msg(
            "xuan@weixin.local",
            "xiaoyue@legion.local",
            "外部",
            PostOrigin::External,
        ),
    )
    .unwrap();
    assert_eq!(out.hop, 0, "adapter 收进来的信本来就是链根");
}

#[test]
fn 被叫醒的下一跳是父信加一() {
    let db = fresh();
    let root = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "起",
            PostOrigin::Fresh,
        ),
    )
    .unwrap();

    let next = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "回",
            PostOrigin::Woken {
                message_ids: vec![root.message_id.clone()],
            },
        ),
    )
    .unwrap();
    assert_eq!(next.hop, 1, "被叫醒 = 链往下走了一跳");
}

// ─────────────────── 一批混深浅：取 max ───────────────────

/// 造一条 `n` 跳的链，返回最末一封的 id。`n = 0` 只有链根。
fn chain_to(db: &Db, n: i64) -> String {
    let mut cur = post(
        db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "根",
            PostOrigin::Fresh,
        ),
    )
    .unwrap();
    for _ in 0..n {
        cur = post(
            db,
            msg(
                "ade@legion.local",
                "xiaoyue@legion.local",
                "下一跳",
                PostOrigin::Woken {
                    message_ids: vec![cur.message_id.clone()],
                },
            ),
        )
        .unwrap();
    }
    cur.message_id
}

#[test]
fn 一批里深浅不一取最大值() {
    let db = fresh();
    let shallow = chain_to(&db, 0); // hop 0
    let deep = chain_to(&db, 2); // hop 2

    let out = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "两个父信",
            PostOrigin::Woken {
                message_ids: vec![shallow, deep],
            },
        ),
    )
    .unwrap();
    assert_eq!(
        out.hop, 3,
        "取 max 不是 min：2 + 1 = 3。取小了会把一条深链洗成浅链，闸门从此不触发"
    );
}

// ─────────────────── 到顶：拒发 ───────────────────

#[test]
fn 到顶的那一封落不进库_而且什么也没留下() {
    let db = fresh();
    // 链根 0 → 1 → 2 → 3，再写一封就是 4
    let last = chain_to(&db, HOP_MAX);
    let before_msgs = count(&db, "SELECT COUNT(*) FROM mail_message");
    let before_threads = count(&db, "SELECT COUNT(*) FROM mail_thread");
    let before_rcpts = count(&db, "SELECT COUNT(*) FROM mail_recipient");

    let err = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "第 4 跳",
            PostOrigin::Woken {
                message_ids: vec![last],
            },
        ),
    )
    .expect_err("到顶必须拒发，不是不叫醒、不是降级");

    match err {
        PostError::HopExceeded { hop, max } => {
            assert_eq!(hop, HOP_MAX + 1, "报出来的必须是实际深度");
            assert_eq!(max, HOP_MAX, "报出来的必须是实际上限");
        }
        other => panic!("错的错误类型：{other:?}"),
    }

    // ⚠️ 拒发必须是**整封不落**：留下一条空 thread 或一行孤儿收件人，
    //    下一个人分不清「拒了」和「写了一半」。
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_message"),
        before_msgs,
        "被拒的信不能在 mail_message 里留下任何行"
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_thread"),
        before_threads,
        "被拒的信不能留下一条空串"
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_recipient"),
        before_rcpts,
        "被拒的信不能留下孤儿收件人"
    );
}

#[test]
fn 刚好到顶是允许的() {
    let db = fresh();
    let last = chain_to(&db, HOP_MAX - 1); // hop 2
    let out = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "第 3 跳",
            PostOrigin::Woken {
                message_ids: vec![last],
            },
        ),
    )
    .unwrap();
    assert_eq!(out.hop, HOP_MAX, "上限是「最多 N 跳」，N 本身不算超");
}

// ─────────────────── 父信不可考的两种 ───────────────────

#[test]
fn 空批次算一跳() {
    let db = fresh();
    let out = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "空批",
            PostOrigin::Woken {
                message_ids: Vec::new(),
            },
        ),
    )
    .unwrap();
    assert_eq!(
        out.hop, 1,
        "被叫醒了就是跳了一步。算 0 会把它洗成链根，那个方向的错看不见"
    );
}

#[test]
fn 父信查不到也算一跳() {
    let db = fresh();
    let out = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "父信没了",
            PostOrigin::Woken {
                message_ids: vec!["m_不存在".to_string()],
            },
        ),
    )
    .unwrap();
    assert_eq!(
        out.hop, 1,
        "链确实往下走了一跳，只是父信的深度不可考 —— 不能算 0"
    );
}

// ─────────────────── 幂等 ───────────────────

#[test]
fn 幂等命中报库里的深度不重新算() {
    let db = fresh();
    let mut m = msg(
        "xiaoyue@legion.local",
        "ade@legion.local",
        "带 external_id",
        PostOrigin::Fresh,
    );
    m.external_id = Some("ext-1".to_string());
    let first = post(&db, m.clone()).unwrap();
    assert_eq!(first.hop, 0);

    // 同一封再落一次（泵重启重拉）：库里的值说了算
    let again = post(&db, m).unwrap();
    assert!(!again.inserted, "幂等命中不该新插一行");
    assert_eq!(again.hop, 0, "幂等命中时 hop 是库里那条原值");
}

// ─────────────────── 结构闸门：迁移真加上了这列 ───────────────────

#[test]
fn 迁移之后_hop列存在且老库默认零() {
    let db = fresh();
    // 直接读 PRAGMA：这条不看行为，看结构 —— 列名错了行为测试也可能是绿的
    let cols: Vec<String> = db
        .with(|c| {
            let mut st = c.prepare("PRAGMA table_info(mail_message)")?;
            let rows = st.query_map([], |r| r.get::<_, String>(1))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .unwrap();
    assert!(
        cols.iter().any(|c| c == "hop"),
        "mail_message 上必须有 hop 列，实际：{cols:?}"
    );

    // DEFAULT 0：老信（V4 之前落的）确实没有深度可考
    let out = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "普通",
            PostOrigin::Fresh,
        ),
    )
    .unwrap();
    let got: i64 = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT hop FROM mail_message WHERE id = ?1",
                [&out.message_id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(got, 0);
}

// ─────────────────── in_reply_to 换不掉这一跳 ───────────────────

/// 真环境踩过的坑：到顶之后以为「把 `in_reply_to` 改挂一封浅父信就合法了」，
/// 试了两次都被拒 —— hop 读的是**这一轮怎么起的**（`PostOrigin`），
/// 跟 `in_reply_to` 指向哪一封没有关系。
///
/// ⚠️ 上面那个 `msg()` 一律不设 `in_reply_to`，所以「挂浅父信 + 深起点」
/// 这个组合原本一条测试都没有：一个读过 `hop_of()` 的人很容易猜成
/// 「按 `in_reply_to` 递推」，然后照那个猜法去绕，绕不掉还以为是别的原因。
#[test]
fn 到顶之后挂浅父信也换不掉这一跳() {
    let db = fresh();

    let root = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "根",
            PostOrigin::Fresh,
        ),
    )
    .unwrap();
    assert_eq!(root.hop, 0);

    let mut deepest = root.message_id.clone();
    for i in 1..=HOP_MAX {
        let out = post(
            &db,
            msg(
                "ade@legion.local",
                "xiaoyue@legion.local",
                &format!("第 {i} 跳"),
                PostOrigin::Woken {
                    message_ids: vec![deepest.clone()],
                },
            ),
        )
        .unwrap();
        assert_eq!(out.hop, i, "链要真的长到 {HOP_MAX}");
        deepest = out.message_id;
    }

    let before = count(&db, "SELECT COUNT(*) FROM mail_message");

    let mut m = msg(
        "xiaoyue@legion.local",
        "ade@legion.local",
        "挂浅父信",
        // 起点仍然是最深的那一封 —— 这一轮就是这么被叫醒的
        PostOrigin::Woken {
            message_ids: vec![deepest],
        },
    );
    // ⚠️ 挂链根（hop = 0），看能不能把这一跳“洗浅”
    m.in_reply_to = Some(root.message_id.clone());

    let err = post(&db, m).expect_err("hop 看起点、不看 in_reply_to，这条仍然超");
    match err {
        PostError::HopExceeded { hop, max } => {
            assert_eq!(
                hop,
                HOP_MAX + 1,
                "报出来的深度必须还是起点算的 —— 挂浅父信不能把它洗浅"
            );
            assert_eq!(max, HOP_MAX);
        }
        other => panic!("错的错误类型：{other:?}"),
    }
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_message"),
        before,
        "被拒的信不能落库"
    );
}

// ─────────────────── 被拒时模型看到的那一句话 ───────────────────

/// 被拒时模型能拿到的**唯一提示**就是这条 `Display`。
/// 文案把「为什么被拒」写成一句猜测，模型就会照着那个猜法去改，
/// 而真因（这一轮起点太深）一点没变 —— 白烧一轮。
///
/// ⚠️ 这条故意断言「不许出现某个词」：文案里没有的东西才是判据，
/// 因为「说了什么」容易随版本漂，而「不许替人判原因」是一条稳定口径。
#[test]
fn 到顶的报错要说清状态和出路_不替人判原因() {
    let db = fresh();
    let last = chain_to(&db, HOP_MAX);
    let err = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "再一跳",
            PostOrigin::Woken {
                message_ids: vec![last],
            },
        ),
    )
    .unwrap_err();
    let text = err.to_string();

    assert!(
        text.contains(&format!("第 {} 跳", HOP_MAX + 1)),
        "要报出实际深度，实际：{text}"
    );
    assert!(
        text.contains(&format!("超过上限 {HOP_MAX}")),
        "要报出实际的上限，实际：{text}"
    );
    assert!(
        text.contains("整封没落库"),
        "要说清后果是「整封没落库」，不是「没叫醒」—— 实际：{text}"
    );
    assert!(
        text.contains("换一个新起点"),
        "要给一条出路，否则模型只会反复重试同一封，实际：{text}"
    );
    assert!(
        !text.contains("互回"),
        "不许把「再往下就是 agent 互回」当成被拒的唯一原因说出去：\
         真环境里被拒的那封是「有一句实况非说不可，但链深到发不出」。\
         实际：{text}"
    );
}
