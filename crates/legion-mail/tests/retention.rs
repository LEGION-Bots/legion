//! 保留期（TTL 焚正文）的验收 —— **纯库，不起 legion、不跑 turn**。
//!
//! 这些测试钉的是「五不烧 + 三性质」：
//!
//! | 不烧 | 为什么 |
//! |---|---|
//! | 出站 | 出站我们自己就是源头，烧了就真没了 |
//! | `ref` | 本来就不该我存 |
//! | 还没投出去的 | 还没人读过，烧了就是静默丢别人的话 |
//! | 没到期的 | 基本盘 |
//! | 附件里的 `blob` | 字节在盘上，只烧指针会留孤儿 |
//!
//! | 性质 | 判据 |
//! |---|---|
//! | 只烧正文不删行 | 三张表 `COUNT(*)` 前后相等 |
//! | 幂等 | 跑两遍，第二遍 0 行 |
//! | 有上限 | 撞上批量上限报 `capped`，下一轮接着烧 |
//!
//! ⚠️ 全部靠**给时刻**验，不靠 `sleep` —— 睡出来的测试在 CI 上时而过时而挂，
//! 挂的时候还长得像「代码坏了」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::id::{epoch_now, rfc3339};
use legion_mail::post::{
    post, AttachStorage, BodyStorage, Direction, NewAttachment, NewMessage, NewRecipient,
    PostOrigin,
};
use legion_mail::retention::{RetentionConfig, Sweeper};
use legion_mail::schema::migrate;
use rusqlite::params;

// ─────────────────────── 底座 ───────────────────────

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

fn mail_to(db: &Db, to: &str) -> String {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "主题",
    );
    m.body_text = Some("这是一段别人的话。".to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    post(db, m).unwrap().message_id
}

/// 把这封信「做旧」—— 直接改 `created_at`。
///
/// ⚠️ **这是唯一的正确做法**：`post()` 不接受外部时间（它自己取 `now()`），
/// 而 TTL 的判据就是 `created_at`。用手改库模拟「一年前的信」比等一年快。
fn age(db: &Db, message_id: &str, secs_ago: i64) {
    let ts = rfc3339(epoch_now() - secs_ago);
    db.with(|c| {
        c.execute(
            "UPDATE mail_message SET created_at = ?2 WHERE id = ?1",
            params![message_id, ts],
        )?;
        Ok(())
    })
    .unwrap();
}

/// 把这一封标成「已经投出去过了」。
///
/// ⚠️ **不标就不烧** —— 清扫器不许碰还没人读过的信（见模块文档「五种行绝不烧」）。
/// 所以每个验 TTL 本身的用例都必须先调这个，否则它验的是那条排除规则，
/// 不是「到期了没有」。
fn deliver(db: &Db, message_id: &str) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_recipient SET state = 'delivered' WHERE message_id = ?1 AND state = 'queued'",
            params![message_id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn storage_of(
    db: &Db,
    message_id: &str,
) -> (String, Option<String>, Option<String>, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT body_storage, body_text, body_html, body_gone_at
               FROM mail_message WHERE id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

fn counts(db: &Db) -> (i64, i64, i64, i64) {
    db.with(|c| {
        let n = |t: &str| -> Result<i64, legion_core::db::DbError> {
            Ok(c.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))?)
        };
        Ok((
            n("mail_thread")?,
            n("mail_message")?,
            n("mail_recipient")?,
            n("mail_attachment")?,
        ))
    })
    .unwrap()
}

const DAY: i64 = 86_400;

fn sweeper(ttl_days: i64) -> Sweeper {
    Sweeper::new(RetentionConfig {
        body_ttl_secs: Some(ttl_days * DAY),
        ..Default::default()
    })
}

// ─────────────────────── 基本盘 ───────────────────────

#[test]
fn 到期的入站正文被焚_而信还在() {
    let db = fresh();
    let id = mail_to(&db, "ade@legion.local");
    age(&db, &id, 40 * DAY);
    deliver(&db, &id);

    let before = counts(&db);
    let r = sweeper(30).sweep(&db, epoch_now()).unwrap();
    let after = counts(&db);

    assert_eq!(r.bodies_gone, 1, "到期的那一封该被烧");
    assert_eq!(
        before, after,
        "⚠️ 一行都不许删 —— hop 递推和幂等索引都靠行在"
    );

    let (storage, text, html, gone_at) = storage_of(&db, &id);
    assert_eq!(storage, "gone");
    assert_eq!(text, None, "正文该清空");
    assert_eq!(html, None);
    assert!(gone_at.is_some(), "`body_gone_at` 记下正文离开的时刻");
}

#[test]
fn 没到期的一封都不碰() {
    let db = fresh();
    let id = mail_to(&db, "ade@legion.local");
    age(&db, &id, 2 * DAY);
    deliver(&db, &id);

    let r = sweeper(30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.bodies_gone, 0);
    assert!(r.is_noop());
    let (storage, text, _, _) = storage_of(&db, &id);
    assert_eq!(storage, "inline");
    assert!(text.is_some(), "没到期的正文一个字都不能少");
}

// ─────────────────────── 五不烧 ───────────────────────

/// ⭐ 这一条是**硬判据**：出站烧了就是真没了。
///
/// SMTP 发出去之后我们手里这份是唯一一份 —— 源头（收件人那边）不会替我们留。
/// 正文在 `validate()` 里被强制 `inline`（`OutboundMustBeInline`），
/// 所以「出站 + inline + 很老」这个状态**是真实存在的**，必须靠 direction 挡住。
#[test]
fn 出站正文永不焚_因为我们是唯一一份() {
    let db = fresh();
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "我回出去的信",
    );
    m.direction = Direction::Out;
    m.body_text = Some("这段只有我们库里还有。".to_string());
    m.recipients = vec![NewRecipient::to(a("ade@legion.local"))];
    m.origin = PostOrigin::Fresh;
    let out = post(&db, m).unwrap().message_id;
    age(&db, &out, 400 * DAY);
    deliver(&db, &out);

    // 同一条库、同一个清扫器：入站的该烧，出站的不能烧
    let inn = mail_to(&db, "ade@legion.local");
    age(&db, &inn, 400 * DAY);
    deliver(&db, &inn);

    let r = sweeper(30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.bodies_gone, 1, "只该烧掉那封入站的");
    let (storage, text, _, _) = storage_of(&db, &out);
    assert_eq!(storage, "inline", "⚠️ 出站不许离开 inline");
    assert!(text.is_some(), "⚠️ 出站正文永远不焚");
    assert_eq!(storage_of(&db, &inn).0, "gone");
}

#[test]
fn ref_永不焚_本来就不该我存() {
    let db = fresh();
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("ade@legion.local"),
        "邮件里的一份",
    );
    m.body_storage = BodyStorage::Ref;
    m.body_ref = Some("imap:uid:42".to_string());
    m.body_text = None;
    m.recipients = vec![NewRecipient::to(a("xiaoyue@legion.local"))];
    let id = post(&db, m).unwrap().message_id;
    age(&db, &id, 400 * DAY);
    deliver(&db, &id);

    let r = sweeper(30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.bodies_gone, 0);
    let (storage, _, _, gone_at) = storage_of(&db, &id);
    assert_eq!(storage, "ref", "源头有箱子 ⇒ 轮不到我们焚");
    assert_eq!(gone_at, None);
}

/// ⭐ 这条守的是「系统坏了不该靠删掉来信收场」。
///
/// 一封信用天级的时间还没投出去 ⇒ adapter / pump 早就坏了。
/// 正确的表达是「它还在队列里，很显眼」，不是「把它烧了，库里干净了」。
#[test]
fn 还没投出去的信不焚_它还没被读过() {
    let db = fresh();
    let id = mail_to(&db, "ade@legion.local");
    age(&db, &id, 400 * DAY);

    let r = sweeper(30).sweep(&db, epoch_now()).unwrap();
    assert_eq!(r.bodies_gone, 0, "收件行还是 queued ⇒ 不许烧");
    assert_eq!(storage_of(&db, &id).0, "inline");

    // 投出去之后，它才进入 TTL 的射程
    db.with(|c| {
        c.execute(
            "UPDATE mail_recipient SET state = 'delivered' WHERE message_id = ?1",
            params![id],
        )?;
        Ok(())
    })
    .unwrap();

    let r2 = sweeper(30).sweep(&db, epoch_now()).unwrap();
    assert_eq!(r2.bodies_gone, 1, "投过了、也够老了 ⇒ 该烧");
    assert_eq!(storage_of(&db, &id).0, "gone");
}

#[test]
fn 附件只烧库内那份_blob_不碰() {
    let db = fresh();
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("ade@legion.local"),
        "带两个附件",
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a("xiaoyue@legion.local"))];
    m.attachments = vec![
        NewAttachment {
            filename: Some("小小的一张图".to_string()),
            mime: Some("image/png".to_string()),
            storage: AttachStorage::Inline {
                data: vec![0x89, b'P', b'N', b'G'],
            },
        },
        NewAttachment {
            filename: Some("大文件".to_string()),
            mime: None,
            storage: AttachStorage::Blob {
                path: "blobs/aa/bb".to_string(),
                size: 1_000_000,
            },
        },
    ];
    let id = post(&db, m).unwrap().message_id;
    age(&db, &id, 400 * DAY);
    deliver(&db, &id);

    let s = Sweeper::new(RetentionConfig {
        attach_ttl_secs: Some(30 * DAY),
        ..Default::default()
    });
    let r = s.sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.attachments_gone, 1, "只有库内那份该烧");
    let rows: Vec<(String, Option<Vec<u8>>)> = db
        .with(|c| {
            let mut st = c.prepare(
                "SELECT storage, inline_data FROM mail_attachment
                  WHERE message_id = ?1 ORDER BY rowid",
            )?;
            let it = st.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(it.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap();
    assert_eq!(rows[0].0, "gone");
    assert!(rows[0].1.is_none(), "库内字节要真清掉");
    assert_eq!(rows[1].0, "blob", "⚠️ 盘上那份不能只烧指针 —— 会留孤儿");
}

// ─────────────────────── 三性质 ───────────────────────

#[test]
fn 跑两遍跟跑一遍一样() {
    let db = fresh();
    for i in 0..3 {
        let id = mail_to(&db, "ade@legion.local");
        age(&db, &id, (100 + i) * DAY);
        deliver(&db, &id);
    }
    let now = epoch_now();
    let s = sweeper(30);

    let first = s.sweep(&db, now).unwrap();
    let second = s.sweep(&db, now).unwrap();

    assert_eq!(first.bodies_gone, 3);
    assert_eq!(second.bodies_gone, 0, "第二遍没东西可烧");
    assert!(second.is_noop());
}

#[test]
fn 撞上批量上限报_capped_下一轮接着烧() {
    let db = fresh();
    for _ in 0..5 {
        let id = mail_to(&db, "ade@legion.local");
        age(&db, &id, 400 * DAY);
        deliver(&db, &id);
    }

    let s = Sweeper::new(RetentionConfig {
        body_ttl_secs: Some(30 * DAY),
        batch: 2,
        max_batches: 2,
        ..Default::default()
    });
    let now = epoch_now();

    let r = s.sweep(&db, now).unwrap();
    assert_eq!(r.bodies_gone, 4, "2 批 × 2 行");
    assert!(r.capped, "烧不完要说出来 —— 不能让人以为清干净了");

    let r2 = s.sweep(&db, now).unwrap();
    assert_eq!(r2.bodies_gone, 1, "下一轮接着烧");
    assert!(!r2.capped, "烧完了就不该再报 capped");
}

#[test]
fn 一批刚好烧完时不报_capped() {
    // 「正好等批」和「还有剩」长得一样，这条挡住误报
    let db = fresh();
    for _ in 0..2 {
        let id = mail_to(&db, "ade@legion.local");
        age(&db, &id, 400 * DAY);
        deliver(&db, &id);
    }
    let s = Sweeper::new(RetentionConfig {
        body_ttl_secs: Some(30 * DAY),
        batch: 2,
        max_batches: 2,
        ..Default::default()
    });
    let r = s.sweep(&db, epoch_now()).unwrap();
    assert_eq!(r.bodies_gone, 2);
    assert!(!r.capped);
}

/// ⭐ 烧的是**正文**，不是**这封信存在过**这件事。
///
/// 用户会问「你有没有收到过我说 XX」—— 那问的是元信息（谁、什么时候、主题），
/// 行留着就能答；正文烧了只影响「能不能再读一遍原话」。
/// 这条同时守住「`gone` 不是 `None`」：读侧必须能区分
/// 「本来就没正文」和「我们存过、已经删了」。
#[test]
fn 烧过之后信还读得到_只少了正文() {
    let db = fresh();
    let id = mail_to(&db, "ade@legion.local");
    age(&db, &id, 400 * DAY);
    deliver(&db, &id);
    sweeper(30).sweep(&db, epoch_now()).unwrap();

    let viewer = a("ade@legion.local");
    let got = legion_mail::read::read_message(&db, &id, &viewer)
        .unwrap()
        .expect("行还在 ⇒ 这封信必须还读得到");
    assert_eq!(got.subject, "主题");
    assert_eq!(got.from.key(), a("xiaoyue@legion.local").key());
    assert_eq!(
        got.body_storage,
        BodyStorage::Gone,
        "⚠️ 必须是 Gone，不能塌成「没有正文」"
    );
    assert!(got.body_text.is_none());

    // 收件箱里也还在（回执没丢）
    let list = legion_mail::read::inbox(&db, &legion_mail::read::InboxQuery::new(viewer)).unwrap();
    assert!(
        list.iter().any(|m| m.id == id),
        "投递回执还在 ⇒ 它该留在收件箱列表里"
    );
}

// ═══════════════════ blob 附件到期（#1678） ═══════════════════
//
// 判据是**文件层**的：按 `blob_path` 分组，按**最晚**那封信的 `created_at` 算。
// 到期 → 所有指向它的行 `storage='gone'` + `blob_path=NULL` → 文件删掉。
// ⚠️ 根是**注入**的（`RetentionConfig::blob_root`）—— 全指到临时目录。

use std::path::{Path, PathBuf};

/// 独占的附件根（并行的测试各用各的）。
fn fresh_root(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("legion-blob-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// 在根下写一个 blob 文件，返回**相对**的 `blob_path`（`<日期>/legion-mail-…`）。
fn put_blob(root: &Path, day: &str, name: &str) -> String {
    let dir = root.join(day);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), b"bytes").unwrap();
    format!("{day}/{name}")
}

/// 发一封带 blob 附件的信。`out = true` ⇒ 出站。
fn mail_with_blob(db: &Db, blob_path: &str, out: bool) -> String {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "带附件的信",
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a("ade@legion.local"))];
    m.attachments = vec![NewAttachment {
        filename: Some("一张图".to_string()),
        mime: Some("image/jpeg".to_string()),
        storage: AttachStorage::Blob {
            path: blob_path.to_string(),
            size: 5,
        },
    }];
    if out {
        m.direction = Direction::Out;
        m.origin = PostOrigin::Fresh;
    }
    post(db, m).unwrap().message_id
}

/// 打开 blob 清扫的清扫器（根注入进去）。
fn blob_sweeper(root: &Path, ttl_days: i64) -> Sweeper {
    Sweeper::new(RetentionConfig {
        attach_ttl_secs: Some(ttl_days * DAY),
        blob_root: Some(root.to_path_buf()),
        ..Default::default()
    })
}

/// `(storage, blob_path, gone_at)`
fn att_row(db: &Db, message_id: &str) -> (String, Option<String>, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT storage, blob_path, gone_at FROM mail_attachment
              WHERE message_id = ?1 ORDER BY rowid LIMIT 1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    })
    .unwrap()
}

// ───────── 判据 1：文件层、取最晚 ─────────

#[test]
fn blob_到期按最晚那封信算_老信到期不删文件() {
    let db = fresh();
    let root = fresh_root("newest");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-1-0.jpg");

    // 夹具照真库那对形状：`in` 老 + `out` 新，共享一个 blob_path（引用式共享是真数据）
    let old = mail_with_blob(&db, &rel, false);
    age(&db, &old, 40 * DAY);
    deliver(&db, &old);
    let new = mail_with_blob(&db, &rel, true);
    age(&db, &new, 2 * DAY);
    deliver(&db, &new);

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.blobs_gone, 0, "按最晚那封算：还没到期：{r:?}");
    assert_eq!(r.files_removed, 0, "{r:?}");
    assert!(root.join(&rel).is_file(), "⚠️ 老信到期 ≠ 文件到期");
    assert_eq!(att_row(&db, &old).0, "blob");
    assert_eq!(att_row(&db, &new).0, "blob");
}

#[test]
fn blob_出站行也算活引用_方向不筛() {
    // 不数出站行 ⇒ 出站行指着被删的文件 ⇒ 悬空
    let db = fresh();
    let root = fresh_root("out");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-2-0.jpg");
    let out = mail_with_blob(&db, &rel, true);
    age(&db, &out, 40 * DAY);
    deliver(&db, &out);

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.blobs_gone, 1, "出站的 blob 到期也算到期：{r:?}");
    assert!(!root.join(&rel).exists());
    assert_eq!(att_row(&db, &out).0, "gone");
}

// ───────── 判据 2：到期 ─────────

#[test]
fn blob_到期_文件没了_所有指向它的行_gone_且清掉_blob_path() {
    let db = fresh();
    let root = fresh_root("expire");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-3-0.jpg");
    let a_id = mail_with_blob(&db, &rel, false);
    let b_id = mail_with_blob(&db, &rel, true);
    for id in [&a_id, &b_id] {
        age(&db, id, 40 * DAY);
        deliver(&db, id);
    }

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.blobs_gone, 2, "两行都改 gone：{r:?}");
    assert_eq!(r.files_removed, 1, "⚠️ 行数 ≠ 文件数：{r:?}");
    assert!(!root.join(&rel).exists(), "文件该删了");
    for id in [&a_id, &b_id] {
        let (storage, path, gone_at) = att_row(&db, id);
        assert_eq!(storage, "gone", "{id}");
        assert_eq!(
            path, None,
            "⚠️ blob_path 必须清 —— 否则给 agent 一条走不通的路径"
        );
        assert!(gone_at.is_some(), "gone_at 记下附件离开的时刻：{id}");
    }
}

// ───────── 判据 3：queued 保护 ─────────

#[test]
fn blob_还有_queued_的信就整组不删() {
    let db = fresh();
    let root = fresh_root("queued");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-4-0.jpg");
    let id = mail_with_blob(&db, &rel, false);
    age(&db, &id, 40 * DAY);
    // ⚠️ 不 deliver：收件行还是 queued ⇒ 还没人读过 ⇒ 不许删

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();
    assert_eq!(r.blobs_gone, 0, "{r:?}");
    assert!(r.is_noop(), "{r:?}");
    assert!(root.join(&rel).is_file());
    assert_eq!(att_row(&db, &id).0, "blob");

    // 投出去之后，它才进 TTL 的射程
    deliver(&db, &id);
    let r2 = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();
    assert_eq!(r2.blobs_gone, 1, "{r2:?}");
    assert_eq!(att_row(&db, &id).0, "gone");
}

// ───────── 判据 4：根不存在 ⇒ 跳过（一行都不改） ─────────

#[test]
fn 根不存在或拿不到_这一轮跳过_blob_清扫_一行都不改() {
    let db = fresh();
    let root = fresh_root("noroot");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-5-0.jpg");
    let id = mail_with_blob(&db, &rel, false);
    age(&db, &id, 40 * DAY);
    deliver(&db, &id);

    // ① 根指到一个**不存在**的目录
    let missing = blob_sweeper(&root.join("no-such-dir"), 30);
    let r = missing.sweep(&db, epoch_now()).unwrap();
    assert!(
        r.blob_skipped_no_root,
        "根不存在要说出来（跟「烧了 0 行」是两件事）"
    );
    assert!(
        !r.is_noop(),
        "跳过了不算空转 —— 不然后台那条日志（`!is_noop()`）不打印：{r:?}"
    );
    assert_eq!(r.blobs_gone, 0, "{r:?}");
    assert_eq!(r.files_removed, 0, "{r:?}");
    assert_eq!(att_row(&db, &id).0, "blob", "⚠️ 一行都不许改");
    assert!(root.join(&rel).is_file());

    // ② 根本来就没有（`blob_root: None`）
    let none = Sweeper::new(RetentionConfig {
        attach_ttl_secs: Some(30 * DAY),
        ..Default::default()
    });
    let r2 = none.sweep(&db, epoch_now()).unwrap();
    assert!(r2.blob_skipped_no_root);
    assert_eq!(r2.blobs_gone, 0);
    assert_eq!(att_row(&db, &id).0, "blob");
}

// ───────── 判据 5：脏数据不 panic ─────────

#[test]
fn blob_行缺_blob_path_不_panic_也不误删() {
    let db = fresh();
    let root = fresh_root("nullpath");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-6-0.jpg");
    let id = mail_with_blob(&db, &rel, false);
    age(&db, &id, 40 * DAY);
    deliver(&db, &id);
    // 打成脏数据：storage='blob' 但 blob_path 是 NULL
    db.with(|c| {
        c.execute(
            "UPDATE mail_attachment SET blob_path = NULL WHERE message_id = ?1",
            params![id],
        )?;
        Ok(())
    })
    .unwrap();

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.blobs_gone, 0, "没路径的挑不出来：{r:?}");
    assert!(root.join(&rel).is_file(), "不许拿空路径去删东西");
}

// ───────── 判据 7：失败方向 ─────────

/// 让 `path` 删不掉：**在它的位置放一个目录**。
///
/// 为什么不用「只读文件」：实测（Windows）`set_readonly(true)` 之后
/// `std::fs::remove_file` 照样删掉了（现代 std 对只读文件会自己清位）；
/// Unix 上 unlink 看的是**目录**的写位，跟文件权限位无关。
/// 「那个位置是个目录」两种平台上 `remove_file` 都失败 —— 同一条夹具、同一个断言。
fn block_path(path: &Path) {
    std::fs::remove_file(path).unwrap();
    std::fs::create_dir(path).unwrap();
}

/// 放回「那里又是个普通文件了」（模拟锁松开）。
fn unblock_path(path: &Path) {
    std::fs::remove_dir(path).unwrap();
    std::fs::write(path, b"bytes").unwrap();
}

#[test]
fn 删文件失败_行已经_gone_不留悬空路径_下一轮孤儿回收收走() {
    let db = fresh();
    let root = fresh_root("faildel");
    // 日期目录得**早于 cutoff 日**（本地时区）：孤儿回收按日期目录挑
    let rel = put_blob(&root, "2026-01-01", "legion-mail-7-0.jpg");
    let id = mail_with_blob(&db, &rel, false);
    age(&db, &id, 40 * DAY);
    deliver(&db, &id);

    let abs = root.join(&rel);
    block_path(&abs);

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.blobs_gone, 1, "行该先改 gone：{r:?}");
    assert_eq!(r.files_removed, 0, "文件删不掉：{r:?}");
    assert!(r.files_failed >= 1, "删失败要数出来：{r:?}");
    let (storage, path, gone_at) = att_row(&db, &id);
    assert_eq!(storage, "gone");
    assert_eq!(path, None, "⚠️ 不能留下一条指向不存在文件的路径");
    assert!(gone_at.is_some());
    assert!(abs.is_dir(), "那里还占着（等下一轮）");

    // 下一轮：锁松开了 ⇒ 孤儿回收按日期目录 + 前缀把它收走
    unblock_path(&abs);
    let r2 = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();
    assert_eq!(r2.blobs_gone, 0, "行已经 gone 了：{r2:?}");
    assert_eq!(r2.orphans_removed, 1, "孤儿回收该收走它：{r2:?}");
    assert_eq!(r2.files_removed, 1, "{r2:?}");
    assert!(!abs.exists());
}

// ───────── 判据 8：越界 ─────────

#[test]
fn blob_path_越界_不删_也不碰根外的文件() {
    let db = fresh();
    let root = fresh_root("escape");
    // 根外（根的上一级）放一个文件，blob_path 用 `..` 指它
    let outside = root.parent().unwrap().join("legion-mail-evil.jpg");
    std::fs::write(&outside, b"evil").unwrap();
    let rel = format!("../{}", outside.file_name().unwrap().to_string_lossy());

    let id = mail_with_blob(&db, &rel, false);
    age(&db, &id, 40 * DAY);
    deliver(&db, &id);

    let r = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();

    assert_eq!(r.blob_paths_rejected, 1, "越界要报出来：{r:?}");
    assert_eq!(r.files_removed, 0, "{r:?}");
    assert!(outside.is_file(), "⚠️ 根外的文件一个字节都不许动");

    // ⚠️ 被拒的那一行**保持 blob 原样**（李维斯 25852）：标了 gone + blob_path=NULL
    //    就再也挑不到它了 —— 报一次之后静默。留着它 = 每小时重挑、每小时报。
    assert_eq!(r.blobs_gone, 0, "越界的行不许标 gone：{r:?}");
    let (storage, path, gone_at) = att_row(&db, &id);
    assert_eq!(storage, "blob", "越界 ⇒ 行原样不动：{r:?}");
    assert_eq!(path, Some(rel.clone()), "blob_path 不许清：{r:?}");
    assert!(gone_at.is_none(), "gone_at 不许写：{r:?}");
    assert!(
        !r.is_noop(),
        "被拒也算不得空转 —— 不然泵里那条日志不打印：{r:?}"
    );

    // 下一轮还在候选里、还会报 —— 不静默
    let again = blob_sweeper(&root, 30).sweep(&db, epoch_now()).unwrap();
    assert_eq!(
        again.blob_paths_rejected, 1,
        "下一轮还要挑得到它：{again:?}"
    );
    assert_eq!(again.blobs_gone, 0, "{again:?}");
    assert_eq!(att_row(&db, &id).0, "blob", "{again:?}");

    let _ = std::fs::remove_file(&outside);
}

// ───────── 判据 10：幂等 ─────────

#[test]
fn blob_扫两遍跟扫一遍一样() {
    let db = fresh();
    let root = fresh_root("idem");
    let rel = put_blob(&root, "2026-12-20", "legion-mail-8-0.jpg");
    let id = mail_with_blob(&db, &rel, false);
    age(&db, &id, 40 * DAY);
    deliver(&db, &id);

    let s = blob_sweeper(&root, 30);
    let now = epoch_now();
    let first = s.sweep(&db, now).unwrap();
    let second = s.sweep(&db, now).unwrap();

    assert_eq!(first.blobs_gone, 1, "{first:?}");
    assert_eq!(
        second.blobs_gone, 0,
        "第二遍挑不到（blob_path 已经是 NULL）：{second:?}"
    );
    assert_eq!(second.files_removed, 0, "{second:?}");
    assert!(second.is_noop(), "{second:?}");
}
