//! `send_msg` / `inbox` 的**执行体**验收 —— 真工具 → 真库。
//!
//! # 为什么不走真 agent 循环
//!
//! `audit_tool_e2e.rs` 走整条循环，因为它要验「装配点漏传」那类断链。
//! 这里要验的是**这一层自己的决定**：哪些参数被接受、哪句话被拼出来、
//! 失败时 agent 看到什么。直接调 `call()` 就够，而且能把每一条判据验死。
//!
//! ⇒ 装配链那条（声明 ↔ 执行体 ↔ 真的能跑）由 `toolset_coverage.rs` 的
//! `every_declared_tool_has_an_executor` 负责，不重复。
//!
//! ⚠️ 投递用**真的** `deliver::pack` + `mark_delivered_at`，不手搓 SQL。
//! 之前 `tests/read.rs` 里那个直接 `UPDATE` 的 helper 是个隐患 ——
//! 它造出来的状态可以跟泵造的不一样，而测试照样绿。

use std::sync::Arc;

use ides_core::Tool;
use legion_core::db::Db;
use legion_mail::schema::migrate;

use legion_ides::mail_tool::{LegionInboxTool, LegionSendMsgTool};
use legion_ides::scope::LegionScope;

/// 这个 test binary 专用的临时根。
///
/// ⚠️ **必须带进程号，不许写成固定名** —— 仓库里有一条全树扫描的闸门
/// （`legion_core::lint_tempdir`）专门拦这个：固定名 ⇒ 两个 test binary
/// 并行时互相删对方正在用的文件，或者上一次跑挂在中间、下一次在脏输入上跑。
///
/// 这条闸门是 2026-11-25 的 CI 抓出来的（`windows / cargo test` 红在
/// `lint_tempdir::测试与示例不许用固定名临时目录`）—— 我本地只跑了
/// `-p legion-ides --lib`，而这条闸门住在 `legion-core --lib` 里，没被跑到。
fn probe_home() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("legion-mail-tool-probe-{}", std::process::id()))
}

/// 一个「满配」的 scope：有库（建好表）、有身份。
fn scope(agent: &str) -> LegionScope {
    let db = Db::open_in_memory().expect("内存库");
    migrate(&db).expect("建表");
    LegionScope::with_audit(probe_home(), Arc::new(db), agent)
}

/// 同一个库、另一个身份 —— 模拟「两个人通信」。
fn other_scope(agent: &str, db: &Arc<Db>) -> LegionScope {
    LegionScope::with_audit(probe_home(), Arc::clone(db), agent)
}

fn db_of(scope: &LegionScope) -> Arc<Db> {
    scope
        .audit_target()
        .expect("满配 scope 必有库")
        .db()
        .clone()
}

fn send_tool(scope: &LegionScope) -> LegionSendMsgTool {
    LegionSendMsgTool::from_scope(scope).expect("满配 scope 该装得上 send_msg")
}

fn inbox_tool(scope: &LegionScope) -> LegionInboxTool {
    LegionInboxTool::from_scope(scope).expect("满配 scope 该装得上 inbox")
}

async fn call(tool: &dyn Tool, args: serde_json::Value) -> String {
    tool.call(&args.to_string())
        .await
        .expect("这一次调用不该失败")
}

fn parse(s: &str) -> serde_json::Value {
    serde_json::from_str(s).expect("工具返回必须是 JSON")
}

/// 把**所有**排队给 `to` 的信标成已投递（走泵的公开 API，不是手搓 SQL），
/// 返回这一批的 `pack_id`。
///
/// ⚠️ **必须把 `pack_id` 回传**，不能让调用方去库里猜「哪一批是第二批」。
/// 两批如果落在同一秒，`delivered_at` 完全相同，排序就掉到 `pack_id` ——
/// 而 `pack_id` 是随机 uuid，比大小毫无意义。
/// 之前 `pack_id_narrows_to_one_delivery` 就因此闹过一次 flaky：
/// 单跑绿、连跑红，看起来像「换个环境就坏」。
fn deliver_all(db: &Db, to: &str) -> String {
    let addr = legion_mail::address::Address::parse(to).expect("地址");
    let p = legion_mail::deliver::pack(db, &addr, &legion_mail::now(), 20).expect("挑信");
    let pack_id = p.pack_id.clone();
    legion_mail::deliver::mark_delivered_at(db, &p, legion_mail::pump::now_secs()).expect("标投递");
    pack_id
}

// ─────────────────────── 条件性安装 ───────────────────────

/// ⚠️ 没有身份 ⇒ **不装**。
///
/// 装一个「一调就报没身份」的空壳比不装更糟：agent 会把这当成工具坏了，
/// 然后反复试（跟 `legion_mcp` 那条同一条判据）。
#[test]
fn no_identity_means_no_tool() {
    let bare = LegionScope::bare(std::env::temp_dir());
    assert!(LegionSendMsgTool::from_scope(&bare).is_none());
    assert!(LegionInboxTool::from_scope(&bare).is_none());
}

/// ⚠️ 有身份但**没有库** ⇒ 也不装。
#[test]
fn no_db_means_no_tool() {
    let agent_only = LegionScope::bare(std::env::temp_dir()).with_agent("ade");
    assert!(LegionSendMsgTool::from_scope(&agent_only).is_none());
    assert!(LegionInboxTool::from_scope(&agent_only).is_none());
}

/// ⚠️ profile 目录名里带空白 ⇒ 拼不出合法地址 ⇒ 不装。
///
/// **不装比报错好**：装了之后每次 `send_msg` 都失败，而失败原因
/// （「你的名字里有空格」）应该在装配时就暴露，不是等 agent 撞上。
#[test]
fn identity_with_bad_chars_means_no_tool() {
    let s = scope("阿 德");
    assert!(LegionSendMsgTool::from_scope(&s).is_none());
    assert!(LegionInboxTool::from_scope(&s).is_none());
}

// ─────────────────────── send_msg ───────────────────────

/// 发出去的 `from` 是**平台填的**，不是参数。
///
/// ⚠️ 这条守的是「伪造发件人」：schema 里根本没有 `from`，
/// 传了也必须被无视 —— 回信必须回到真发信人。
#[tokio::test]
async fn from_is_filled_by_platform_not_by_argument() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "测试",
                "body": "正文",
                // ⚠️ 下面这个是攻击面：伪造的发件人必须被无视
                "from": "someone-else@legion.local",
            }),
        )
        .await,
    );

    let from: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT from_addr FROM mail_message WHERE id = ?1",
                [out["message_id"].as_str().unwrap()],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(from, "xiaoyue@legion.local", "发件人被参数改了");
}

/// 群发：一封信 N 个收件人，各带各的角色。
#[tokio::test]
async fn group_send_writes_one_message_many_recipients() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local", "er@legion.local"],
                "cc": ["shi@legion.local"],
                "bcc": ["yan@legion.local"],
                "subject": "群发",
                "body": "正文",
            }),
        )
        .await,
    );
    assert_eq!(out["recipients"], 4, "回显的收件人数不对：{out}");

    // ⚠️ 一封信，不是四封 —— 拆成四封的话 bcc 就没处藏了
    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 1, "群发被拆成了多封信");

    let rows: Vec<(String, String)> = db
        .with(|c| {
            let mut stmt =
                c.prepare("SELECT addr, role FROM mail_recipient ORDER BY role, addr")?;
            let it = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut v = Vec::new();
            for x in it {
                v.push(x?);
            }
            Ok(v)
        })
        .unwrap();
    assert_eq!(
        rows,
        vec![
            ("yan@legion.local".to_string(), "bcc".to_string()),
            ("shi@legion.local".to_string(), "cc".to_string()),
            ("ade@legion.local".to_string(), "to".to_string()),
            ("er@legion.local".to_string(), "to".to_string()),
        ]
    );
}

/// 同一人写两遍（大小写不同）⇒ 只落一行，回显也算一个，**并且明说合并了**。
///
/// ⚠️ `post` 碰到重复是 **报错**；工具层把它收下（笔误不值得报错），
/// 但必须**说出来** —— 静默合并就是「我写了 2 个人，怎么只到了 1 个」的来源。
#[tokio::test]
async fn duplicate_recipient_is_merged_and_reported() {
    let me = scope("xiaoyue");
    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ADE@legion.local", "ade@legion.local"],
                "subject": "重复",
                "body": "正文",
            }),
        )
        .await,
    );
    assert_eq!(out["recipients"], 1, "{out}");
    let deduped = out["deduplicated"].as_array().expect("该给出被合并的地址");
    assert_eq!(deduped.len(), 1, "{out}");
}

/// ⭐ 同一个人既在 `to` 又在 `cc` ⇒ 保留 `to`（先到先得）。
///
/// 角色清了就暗了：如果反过来保留 `cc`，他会以为自己只是被告知，
/// 而发件人以为他在办事。
#[tokio::test]
async fn to_wins_over_cc_for_the_same_person() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let _ = call(
        &send_tool(&me),
        serde_json::json!({
            "to": ["ade@legion.local"],
            "cc": ["ade@legion.local"],
            "subject": "同时 to 和 cc",
            "body": "正文",
        }),
    )
    .await;

    let role: String = db
        .with(|c| Ok(c.query_row("SELECT role FROM mail_recipient", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(role, "to", "同一人该按 to 算");
}

/// ⚠️ 公网地址：**整封拒**，不是「只丢那一个收件人」。
///
/// 丢掉一个的症状是「我明明写给了她，她说没收到」，而发件人这边
/// 看到的是成功 —— 两边日志都干净。
#[tokio::test]
async fn public_address_rejects_the_whole_letter() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let err = send_tool(&me)
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "cc": ["someone@qq.com"],
                "subject": "混了公网",
                "body": "正文",
            })
            .to_string(),
        )
        .await
        .expect_err("公网地址不该发出去");
    let msg = format!("{err:#}");
    assert!(msg.contains("someone@qq.com"), "得说清是谁发不出去：{msg}");
    assert!(msg.contains("整封"), "得说清整封都没发：{msg}");

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "被拒之后还落了半封信");
}

/// 只给 `cc` 不给 `to` ⇒ 报错（抄送不是投递）。
#[tokio::test]
async fn missing_to_is_an_error() {
    let me = scope("xiaoyue");
    let err = send_tool(&me)
        .call(
            &serde_json::json!({
                "cc": ["ade@legion.local"],
                "subject": "没有 to",
                "body": "正文",
            })
            .to_string(),
        )
        .await
        .expect_err("没有 to 该报错");
    assert!(format!("{err:#}").contains("`to` 是空的"), "{err:#}");
}

/// ⚠️ `in_reply_to` 指向不存在的信 ⇒ 报错，不静默新开串。
#[tokio::test]
async fn unknown_parent_is_an_error() {
    let me = scope("xiaoyue");
    let err = send_tool(&me)
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "回一封不存在的信",
                "body": "正文",
                "in_reply_to": "m_不存在",
            })
            .to_string(),
        )
        .await
        .expect_err("父信不存在该报错");
    let msg = format!("{err:#}");
    assert!(msg.contains("m_不存在"), "得说清是哪个 id 不存在：{msg}");
}

/// 回信会进同一条串。
#[tokio::test]
async fn reply_joins_the_same_thread() {
    let me = scope("xiaoyue");
    let first = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({"to": ["ade@legion.local"], "subject": "话题", "body": "第一封"}),
        )
        .await,
    );
    let second = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "re: 话题",
                "body": "第二封",
                "in_reply_to": first["message_id"],
            }),
        )
        .await,
    );
    assert_eq!(second["thread_id"], first["thread_id"], "{second}");
    assert_eq!(second["thread_created"], false);
}

/// 地址写错（没有 `@`）⇒ 报错，而且要说清正确写法。
#[tokio::test]
async fn bad_address_error_tells_you_the_shape() {
    let me = scope("xiaoyue");
    let err = send_tool(&me)
        .call(&serde_json::json!({"to": ["ade"], "subject": "s", "body": "b"}).to_string())
        .await
        .expect_err("`ade` 不是地址");
    let msg = format!("{err:#}");
    assert!(msg.contains("@legion.local"), "得给出正确写法：{msg}");
}

// ─────────────────────── inbox ───────────────────────

/// ⭐ **这条是这一片最重要的一条**：泵没接上时不能假装「没信」。
///
/// 症状是静默的 —— `inbox` 返回空列表，长得跟「今天没人找你」一模一样。
/// agent 会据此说「没收到」，而信就躺在 `queued` 里。
#[tokio::test]
async fn inbox_says_how_many_are_still_queued() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);

    // 两封都还在排队
    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "A", "body": "x"}),
    )
    .await;
    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "B", "body": "y"}),
    )
    .await;

    let none_yet = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    assert_eq!(none_yet["count"], 0, "{none_yet}");
    assert_eq!(none_yet["queued_not_delivered"], 2, "{none_yet}");
    let msg = none_yet["message"].as_str().unwrap();
    assert!(
        msg.contains("不是「没人找你」"),
        "全排队时不许说成没信：{msg}"
    );

    // 投一封 ⇒ 一投一排
    deliver_all(&db, "ade@legion.local");
    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    assert_eq!(got["count"], 2, "{got}");
    assert_eq!(got["queued_not_delivered"], 0, "{got}");
}

/// 真没信的时候就是 0 —— 别把「没人找你」说成「可能有信」。
#[tokio::test]
async fn empty_inbox_is_honest() {
    let me = scope("xiaoyue");
    let ade = other_scope("ade", &db_of(&me));
    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    assert_eq!(got["count"], 0);
    assert_eq!(got["queued_not_delivered"], 0);
    assert_eq!(got["message"], "没有信。");
}

/// ⚠️ `bcc` 在工具层也不许外泄 —— `to` 收件人看不到。
///
/// `legion-mail` 那边验过一遍；这条守的是**工具层没有再摊开一次**
/// （比如顺手 `SELECT *` 出来塞进 JSON）。
#[tokio::test]
async fn inbox_never_leaks_bcc_to_to_recipients() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);

    let _ = call(
        &send_tool(&me),
        serde_json::json!({
            "to": ["ade@legion.local"],
            "bcc": ["yan@legion.local"],
            "subject": "有密送",
            "body": "正文",
        }),
    )
    .await;
    deliver_all(&db, "ade@legion.local");

    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    let body = got.to_string();
    assert!(
        !body.contains("yan@legion.local"),
        "bcc 从工具返回里泄出来了：{body}"
    );
    assert!(
        got["messages"][0]["bcc"]
            .as_array()
            .expect("bcc 该是数组")
            .is_empty(),
        "{got}"
    );
}

/// 正文给得出来 —— 内部消息一律 inline，不存在 `ref` / `gone`。
#[tokio::test]
async fn inbox_returns_inline_body() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);

    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "S", "body": "正文在这"}),
    )
    .await;
    deliver_all(&db, "ade@legion.local");

    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    assert_eq!(got["messages"][0]["body"], "正文在这", "{got}");
    assert_eq!(got["messages"][0]["mine"], "to", "{got}");
    assert!(got["messages"][0]["body_note"].is_null(), "{got}");
    assert_eq!(
        got["messages"][0]["from"], "xiaoyue@legion.local",
        "发件人得看得出来：{got}"
    );
}

/// `pack_id` 只读那一批 —— 泵叫醒 agent 时靠它「只看这次的」。
#[tokio::test]
async fn pack_id_narrows_to_one_delivery() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);

    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "第一批", "body": "1"}),
    )
    .await;
    let _first_pack = deliver_all(&db, "ade@legion.local");

    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "第二批", "body": "2"}),
    )
    .await;
    let second_pack = deliver_all(&db, "ade@legion.local");

    let all = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    assert_eq!(all["count"], 2, "{all}");

    // ⚠️ 用**刚才返回的** pack_id，不去库里猜哪一批是第二批
    let only = parse(
        &call(
            &inbox_tool(&ade),
            serde_json::json!({ "pack_id": second_pack }),
        )
        .await,
    );
    assert_eq!(only["count"], 1, "pack_id 没筛住：{only}");
    assert_eq!(only["messages"][0]["subject"], "第二批", "{only}");
}
