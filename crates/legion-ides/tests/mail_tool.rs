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

use legion_ides::mail_tool::{
    LegionDeliveryStatusTool, LegionInboxTool, LegionMailContactsTool, LegionSendMsgTool,
};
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
    enroll_fixtures();
    std::env::temp_dir().join(format!("legion-mail-tool-probe-{}", std::process::id()))
}

/// 「空房间」夹具的名字 —— 见 [`enroll_fixtures`] 与 `empty_room_counts_as_enrolled`（#1193）。
///
/// ⚠️ 它是**常驻夹具**：造一次、永不删。别在哪条测试里给它加 `remove_dir`。
const EMPTY_ROOM: &str = "empty_room";

/// 让这道测试进程的隔离 profiles 目录里**在册**这几个 agent。
///
/// ## ⚠️ 为什么必须造（而且这不是 fixture 偷懒）
///
/// `send_msg` 的域内闸（#1182）读的是 `Roots::detect().profiles()`。
/// 测试进程的 `Roots` 是隔离的（`temp_dir/legion-test-home-<pid>`），
/// 那里**一个 profile 目录都没有** ⇒ 所有人都不在册 ⇒ 任何内部发信都被拒。
///
/// **那就是闸真的生效了的样子**，不是 bug。测试要发信给谁，就得先让它在册。
///
/// 名单写在这里而不是逐条测试里 enroll：这个 binary 的每一条发信测试
/// 都会过 `probe_home()`，集中一份好处是「一改全改」、漏一个一目了然。
/// 以后新测试要发信给新名字，在这里加一个就行。
fn enroll_fixtures() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let root = legion_core::paths::Roots::detect().profiles();
        for id in ["xiaoyue", "ade", "er", "shi", "yan", "cet", "hemo", "paxc"] {
            std::fs::create_dir_all(root.join(id)).expect("造 profile 目录");
        }
        // ⭐ 空房间也是**常驻**的（造一次、永不删）—— 理由见 #1193：
        // 在这个 binary 里删 profiles 下的条目，就会和别的测试的
        // `FsProfileStore::list()` 抢同一个目录，撞上就是整份名单读不到。
        std::fs::create_dir_all(root.join(EMPTY_ROOM)).expect("造空房间");
    });
}

/// 一份**自己造的**在册名单 —— 只含这几个名字。
///
/// 闸 3 的「不在册」类断言必须用它，**不能靠真实 `profiles/` 目录里没有某个名字**。
/// 理由（2026-11-28 CI 实测）：`LEGION_HOME` 是整个 `cargo test --workspace`
/// 所有测试二进制共享的一份，别的测试随时可能造出 `profiles/t1/` ——
/// 那时「t1 不在册」这个前提就没了，而失败的样子是「信发出去了」，
/// 看起来像闸根本没接。
///
/// 判据自己造，不跟别人抢同一份全局状态。
fn roster_of(names: &'static [&'static str]) -> legion_mail::outbound::LocalRoster {
    std::sync::Arc::new(move || {
        Ok(names
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect::<std::collections::BTreeSet<_>>())
    })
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
                "expects_reply": false,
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
                "expects_reply": false,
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
                "expects_reply": false,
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
            "expects_reply": false,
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
                "expects_reply": false,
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
                "expects_reply": false,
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
                "expects_reply": false,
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
            serde_json::json!({"to": ["ade@legion.local"], "subject": "话题", "body": "第一封", "expects_reply": false}),
        )
        .await,
    );
    let second = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "re: 话题",
                "expects_reply": false,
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
        .call(&serde_json::json!({"to": ["ade"], "subject": "s", "body": "b", "expects_reply": false}).to_string())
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
        serde_json::json!({"to": ["ade@legion.local"], "subject": "A", "body": "x", "expects_reply": false}),
    )
    .await;
    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "B", "body": "y", "expects_reply": false}),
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
            "expects_reply": false,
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
        serde_json::json!({"to": ["ade@legion.local"], "subject": "S", "body": "正文在这", "expects_reply": false}),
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
        serde_json::json!({"to": ["ade@legion.local"], "subject": "第一批", "body": "1", "expects_reply": false}),
    )
    .await;
    let _first_pack = deliver_all(&db, "ade@legion.local");

    let _ = call(
        &send_tool(&me),
        serde_json::json!({"to": ["ade@legion.local"], "subject": "第二批", "body": "2", "expects_reply": false}),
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

// ─────────────────────── expects_reply（收口原语）───────────────────────
//
// 「两个 agent 会不会来回不停」不能靠**猜轮数**治 —— 那是把语义问题降级成计数。
// 判据是「接下来该谁说」，由发件人在这封信上声明：`expects_reply: true / false`。
//
// ⭐ 2026-12-03（#1032 ①）：**`disposition` 整个概念已删。** 它被写过 83 次
//    （over 52 / ack 25 / out 6）、**0 次起过作用** —— 投递判断早在 #1031 就砍了，
//    剩下的「关串」也没有闸门（关掉之后下一封信照样落进来）。
//    它活着的唯一效果是让读代码的人以为「这儿有个投递开关」。
//
// ⇒ 收口只剩一个原语，这条链只有两环：
//
// | 环 | 谁负责 | 漏了会怎样 |
// |---|---|---|
// | 写侧能表达 | `send_msg` 的 `expects_reply`（**必填**） | agent 想说「不必回」也说不出口 |
// | 读侧能看见 | `inbox` 的 `expects_reply`（跟写侧同一个键名） | 收到 `false` 看不出「不用回」，照样再回一封 |
//
// ⚠️ 投递**没有**第二个开关：所有信都会叫醒收件人，`expects_reply` 只说欠不欠回。
//    这条判据在 `legion-mail/tests/wake.rs`（投递侧）和这里（工具面）各守一遍。

/// 回信照样叫醒人 —— **「回信」不是收口**。
///
/// ⚠️ 上一版这条叫 `explicit_over_does_not_stop_waking`，守的是「`disposition: over`
/// 也照样叫醒」。`over` 这个值已经删了，但**它当初防的那个病还在**：
/// 有人把「我这是回信」当成「这一轮结束了」，于是对方永远不知道话说完了。
/// 所以把判据从「某个值不拦投递」改成「回信这个形状不拦投递」。
#[tokio::test]
async fn a_reply_still_wakes() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    let first = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({"to": ["ade@legion.local"], "subject": "问", "body": "在吗", "expects_reply": false}),
        )
        .await,
    );
    let parent = first["message_id"].as_str().expect("有 id").to_string();

    // 先把第一封投掉，否则它本来就在唤醒名单里，
    // 断言就变成了「验别的信」。
    let _ = deliver_all(&db, "ade@legion.local");

    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "回",
                "expects_reply": false,
                "body": "就这样",
                "in_reply_to": parent,
            }),
        )
        .await,
    );

    assert_eq!(out["wakes_recipient"], true, "回信照样叫醒：{out}");

    let text = out["message"].as_str().expect("有文案");
    assert!(
        text.contains("对方空闲时才会收到"),
        "文案得跟事实一致：{text}"
    );
    assert!(
        !text.contains("不会叫醒"),
        "❌ 这句现在是假话（所有信都进唤醒名单）：{text}"
    );

    // ⭐ 这条才是真闸门：**泵的入口**得把这个人算进来。
    //    只验 `wakes_recipient: true` 是验我们自己的返回字段，
    //    验不到「泵真会不会叫他」。
    let roster = legion_mail::deliver::who_has_mail(&db, &legion_mail::now()).expect("问库");
    assert!(
        roster.iter().any(|a| a.to_string() == "ade@legion.local"),
        "回信**必须**进泵的唤醒名单：{roster:?}"
    );
}

/// 读侧：`inbox` 把发信人声明的那句话原样带出来。
///
/// 一条守「信会叫醒他」，一条守「他醒来自己查时能看出欠不欠回」。
/// 只做前者，手动打开 inbox 的人/agent 仍然会把「不必回」当成一句待回的话。
#[tokio::test]
async fn inbox_shows_expects_reply() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);

    let first = parse(
        &call(
            &send_tool(&me),
            // 发信人明说「我在等你回」
            serde_json::json!({"to": ["ade@legion.local"], "subject": "问", "body": "在吗", "expects_reply": true}),
        )
        .await,
    );
    let parent = first["message_id"].as_str().expect("有 id").to_string();

    let _ = call(
        &send_tool(&me),
        serde_json::json!({
            "to": ["ade@legion.local"],
            "subject": "回",
            "expects_reply": false,
            "body": "就这样",
            "in_reply_to": parent,
        }),
    )
    .await;

    let _ = deliver_all(&db, "ade@legion.local");

    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    let msgs = got["messages"].as_array().expect("有数组");
    let answer = msgs
        .iter()
        .find(|m| m["subject"] == "回")
        .unwrap_or_else(|| panic!("没找到那封回信：{got}"));

    assert_eq!(
        answer["expects_reply"], false,
        "发信人声明了不欠回：{answer}"
    );

    let ask = msgs
        .iter()
        .find(|m| m["subject"] == "问")
        .expect("有那封问");
    assert_eq!(ask["expects_reply"], true, "发信人明说了他在等回信：{ask}");
}

/// ⚠️ `expects_reply` **必填**：不传就得停在这里重新想一下。
///
/// # 为什么这一条值得单独一条测试
///
/// 它有**两个**失败方向，而且都不是编译期的：
///
/// 1. 偷偷给了缺省（`unwrap_or(false)`）⇒ 遗忘的信静默变成「不必回」，
///    事情悬着，而两边日志都是干净的；
/// 2. 把 shape 写太窄（只收 `Bool`）⇒ 模型写 `"true"` 就报错，
///    而那是它一直在用的写法 —— 多报两次之后它就 `expects_reply` 也不写了。
///
/// 第二种失败比第一种「好」：能看见。但它同样会让 agent 绕开这个字段。
#[tokio::test]
async fn expects_reply_is_required() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let tool = send_tool(&me);

    // 不传 ⇒ 报错，且文案要问出那个**决定**，不能只说「缺参数」
    let err = tool
        .call(
            &serde_json::json!({"to": ["ade@legion.local"], "subject": "s", "body": "b"})
                .to_string(),
        )
        .await
        .expect_err("不传 expects_reply 必须报错");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("expects_reply") && msg.contains("回信"),
        "报错得点名这个字段、并问出那句话：{msg}"
    );

    // ⚠️ 报错就什么都不该落库 —— 否则就是「拒了但信已经到了」
    let roster = legion_mail::deliver::who_has_mail(&db, &legion_mail::now()).expect("问库");
    assert!(roster.is_empty(), "报错了就什么都不该落库：{roster:?}");

    // 字符串 `"true"` / `"false"` 也收 —— 模型一直在这么写
    for (raw, want) in [("true", true), ("false", false)] {
        let got = parse(
            &call(
                &tool,
                serde_json::json!({
                    "to": ["er@legion.local"],
                    "subject": "s",
                    "body": "b",
                    "expects_reply": raw,
                }),
            )
            .await,
        );
        assert_eq!(got["expects_reply"], want, "字符串形式要收：{got}");
    }

    // 不认识的词 ⇒ 报错，**不默认成 false**
    let bad = tool
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "s",
                "body": "b",
                "expects_reply": "maybe",
            })
            .to_string(),
        )
        .await
        .expect_err("认不出的值必须报错，不能默认成 false");
    assert!(format!("{bad:#}").contains("maybe"), "得回显收到的值");
}

/// ⭐ `expects_reply` 只有一个来源：**发信人自己写的那句话**。
///
/// | expects_reply | 叫醒 | inbox 读回 | 意味 |
/// |---|---|---|---|
/// | true | ✓ | true | 叫醒你，并且我在等你 |
/// | false | ✓ | false | 叫醒你，但你不欠回 |
///
/// ⚠️ 2026-12-03（#1032 ①）：这个测试原来有**四格** —— 那是
/// `disposition × expects_reply` 的笛卡尔积。`disposition` 删了，格子自然坍缩成两格：
/// **不是判据缩水，是那个维度没了。**
///
/// 挪走的那个维度守的东西（「一个值不许回答两个问题」）现在归另外两处：
/// ① 本测试的「两封都进泵名单」—— 投递不看任何字段；
/// ② `legion-mail/tests/wake.rs` —— 投递侧的同一件事。
#[tokio::test]
async fn expects_reply_follows_the_declaration_only() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);
    let er = other_scope("er", &db);

    // ① true
    let sent = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"], "subject": "A", "body": "x", "expects_reply": true
            }),
        )
        .await,
    );
    assert_eq!(sent["expects_reply"], true, "{sent}");
    assert_eq!(sent["wakes_recipient"], true, "{sent}");
    // ⭐ 发信人当场看得见自己声明了什么 —— 填错就在这一秒发现
    assert!(
        sent["message"].as_str().unwrap().contains("我在等你回信"),
        "返回值要回显刚声明的那句话：{sent}"
    );

    // ② false（**缺省格**）
    let sent = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["er@legion.local"], "subject": "B", "body": "x", "expects_reply": false
            }),
        )
        .await,
    );
    assert_eq!(sent["expects_reply"], false, "{sent}");
    assert_eq!(
        sent["wakes_recipient"], true,
        "⚠️ false 不改投递 —— 信照投、人照叫：{sent}"
    );
    assert!(
        sent["message"].as_str().unwrap().contains("不必回"),
        "{sent}"
    );

    // ── 投递：两封**都**进泵名单（没有第二个开关）──
    let roster = legion_mail::deliver::who_has_mail(&db, &legion_mail::now()).expect("问库");
    assert_eq!(roster.len(), 2, "两封都该进泵名单：{roster:?}");

    for who in ["ade@legion.local", "er@legion.local"] {
        let _ = deliver_all(&db, who);
    }

    // ── 逐格对：`expects_reply` 原样转述 ──
    for (viewer, subject, want) in [(&ade, "A", true), (&er, "B", false)] {
        let got = parse(&call(&inbox_tool(viewer), serde_json::json!({})).await);
        let m = got["messages"]
            .as_array()
            .and_then(|a| a.iter().find(|m| m["subject"] == subject))
            .unwrap_or_else(|| {
                panic!(
                    "{} 没收到 {subject}：{got}",
                    viewer.agent_id().unwrap_or("?")
                )
            });
        assert_eq!(
            m["expects_reply"], want,
            "{subject} 这封的 expects_reply 只能是发信人声明的：{m}"
        );
    }
}

/// 发信人写的那个键名，必须就是收件人读到的那个键名。
///
/// # 为什么这条值得单独一条（2026-11-25 实测）
///
/// 第一版：发信人写 `expects_reply`，收件人在 `inbox` 里读到 `needs_reply`
/// —— **值原样转过去了，名字没有。** 阿德第一次实测就点出来了：
/// 「`expects_reply` 这个键在 inbox 返回里根本不出现」。
///
/// 它能活下来的原因很具体：**测试断言里写的就是同一个字符串**
/// （`m["needs_reply"]`）。改名时测试跟着实现一起改，永远绿。
///
/// ⇒ 这条**一个键名字面量都不写**：从 `send_msg` 的 schema 里把键名读出来，
///   再拿它去发信、去读 `inbox`。四处只要有一处名字不一样，它就红。
#[tokio::test]
async fn the_key_senders_write_is_the_key_recipients_read() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);

    // ① schema：这个键得在 `properties` 里，而且必须必填
    let spec = send_tool(&me).spec();
    let schema: serde_json::Value =
        serde_json::from_str(&spec.parameters).expect("send_msg 的 schema 是 JSON");
    let key = legion_core::EXPECTS_REPLY_KEY;
    assert!(
        schema["properties"].get(key).is_some(),
        "schema 里没有 `{key}` 这个参数：{schema}"
    );
    assert!(
        schema["required"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == key)),
        "`{key}` 必须是必填项 —— 忘填了得当场报错，不能有缺省：{schema}"
    );

    // ② 用它发一封 —— 键名从上一步来，不写字面量
    let mut args = serde_json::Map::new();
    args.insert("to".to_string(), serde_json::json!(["ade@legion.local"]));
    args.insert("subject".to_string(), serde_json::json!("键名一致"));
    args.insert("body".to_string(), serde_json::json!("确认一下"));
    args.insert(key.to_string(), serde_json::json!(true));
    let sent = parse(&call(&send_tool(&me), serde_json::Value::Object(args)).await);
    assert_eq!(
        sent[key], true,
        "`send_msg` 的返回里也得用同一个键回显刚声明的那句话：{sent}"
    );

    // ③ 收件人读到的，必须是**同一个**键、同一个值
    let _ = deliver_all(&db, "ade@legion.local");
    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    let m = got["messages"]
        .as_array()
        .expect("有数组")
        .iter()
        .find(|m| m["subject"] == "键名一致")
        .unwrap_or_else(|| panic!("没收到那封：{got}"));

    assert_eq!(
        m[key], true,
        "发信人写的是 `{key}`，收件人读到的却不是这个键 —— 值转了、名字没转：{m}"
    );
    assert!(
        m.get("needs_reply").is_none(),
        "旧名字 `needs_reply` 还在 —— 两个名字并存比只有一个错名字更糟：{m}"
    );
}

// ─────────────────── hop：上半扇门真的接上了吗 ───────────────────

/// 泵叫醒的那一轮写出的信，`hop` 是「这一批里最深的父信 + 1」。
///
/// # ⚠️ 这条测的是**接线**，不是算术
///
/// 算术（三态 / max / 到顶）在 `legion-mail/tests/hop.rs` 里，那边是一层纯库测试。
/// 这里要证的是另一件事：`send_msg` 真的把 `turn_origin` 读进了 `NewMessage.origin`。
///
/// 如果那一行没接，`hop` 永远是 `0` —— 而 `0` 是**合法值**（链根）。
/// 不崩、不报错、别处也不红，症状要到「闸门永不触发」才看得见。
/// 这正是上半扇门最容易漏的地方：读的时机在 `post()` 之前，不是之后。
#[tokio::test]
async fn woken_round_writes_hop_from_the_pack() {
    use legion_ides::turn_origin::TurnOriginRuntime;

    // ⚠️ `scope()` 的参数是 agent **名**不是地址（"xiaoyue" ⇒ `xiaoyue@legion.local`）
    let me = scope("xiaoyue");

    // ① 链根：人说话那一轮写的第一封 ⇒ hop 0
    let root = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "起",
                "body": "人起的那一跳",
                "expects_reply": false,
            }),
        )
        .await,
    );
    assert_eq!(
        root["hop"], 0,
        "没接 turn_origin 时 hop 就是 0 —— 这是链根，合法：{root}"
    );

    // ② 泵叫醒的那一轮：mark_wake 之后再把信发出去
    let rt = Arc::new(TurnOriginRuntime::new());
    rt.mark_wake(
        "pack-hop-1",
        vec![root["message_id"].as_str().expect("有 id").to_string()],
    );
    rt.begin_turn(false);
    let woken_tool = send_tool(&me).with_turn_origin(Arc::clone(&rt));

    let next = parse(
        &call(
            &woken_tool,
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "回",
                "body": "被叫醒那一跳",
                "expects_reply": false,
            }),
        )
        .await,
    );
    assert_eq!(
        next["hop"], 1,
        "被叫醒的一轮写出的信是 hop 1。读到 0 说明 `post_origin()` 没接上（或者接在了 post 之后）: {next}"
    );
    assert_eq!(
        next["turn_origin"], "woken:pack-hop-1",
        "同一封信上这两样必须一致 —— 一个回显、一个判据，都从同一个 runtime 读: {next}"
    );
}

/// ⭐ 「不知道这一轮谁起的」**要说出来** —— 否则它静默变成 hop 0。
///
/// # 这是第二道防线，不是第一道
///
/// 第一道是 `workbench_wiring.rs::两条装配路径都接上了本轮起点` —— 数装配点。
/// 它守得住「新加的装配路径忘了接」，但守不住另外两种：
///
/// | 情况 | `current()` | 装配点计数 |
/// |---|---|---|
/// | 新加装配路径没接 `with_turn_origin` | `None` | **会红** |
/// | 接了，但 hook 没挂到 runtime 上 | `None` | 绿 |
/// | hook 挂了，但当前真的没轮在跑 | `None` | 绿 |
///
/// 后两种在生产里都是「这一封的 `hop` 是兜底算的」，而 `0` 是**合法值**。
///
/// # ⚠️ 为什么必须成对，缺一半就白测
///
/// | 只测这一半 | 判定写成恒 `true` 时 | 结果 |
/// |---|---|---|
/// | 「不知道时有这句话」 | 每封信都喊狼来了 | **全绿** ← 假的 |
/// | 「知道时没这句话」 | 这一格永远静默 | **全绿** ← 假的 |
///
/// 两条断言在同一个测试里，各自守一边。
///
/// ⚠️ 断言用的是 `message` 里的**字面量**，不是某个常量 ——
/// 拿被测常量当期望值是「自己跟自己比」，把常量改错也全绿。
#[tokio::test]
async fn 不知道本轮起点时_返回里要说出来() {
    use legion_ides::turn_origin::TurnOriginRuntime;

    let me = scope("xiaoyue");
    let body = || {
        serde_json::json!({
            "to": ["ade@legion.local"],
            "subject": "接线",
            "body": "同一个动作，两种轮次",
            "expects_reply": false,
        })
    };

    // ① 没接 `turn_origin`（= 探针 / 测试环境，或者装配漏了）⇒ 必须说出来
    let unknown = parse(&call(&send_tool(&me), body()).await);
    assert_eq!(
        unknown["origin_known"], false,
        "没接 turn_origin 时 `origin_known` 必须是 false —— 这就是「不知道」这个事实: {unknown}"
    );
    assert!(
        unknown["message"]
            .as_str()
            .unwrap_or_default()
            .contains("不知道这一轮是谁起的"),
        "hop 兜底算成 0 了就得当场说 —— 字段有 `origin_known` 不等于人看得见: {unknown}"
    );

    // ② 接上了、而且这一轮是人起的（`Fresh` 是**事实**）⇒ 不许喊狼来了
    let rt = Arc::new(TurnOriginRuntime::new());
    rt.begin_turn(true); // 人说话的那一轮
    let known = parse(&call(&send_tool(&me).with_turn_origin(Arc::clone(&rt)), body()).await);
    assert_eq!(
        known["origin_known"], true,
        "接上了却说不知道 ⇒ 每封信都喊狼来了，这句提示就废了: {known}"
    );
    assert!(
        !known["message"]
            .as_str()
            .unwrap_or_default()
            .contains("不知道这一轮是谁起的"),
        "知道的时候不该有这句 —— 天天喊的提示等于没有提示: {known}"
    );
}

/// ⭐ 踩在被拒上限上的那一封，**返回的话里要说出来** ——
/// 字段有了不等于人看得见（#1238 那族：两个事实分开存，中间那一格静默）。
///
/// #1091 的真实事故：一天里三封被拒、两封永久消失，而**最有价值的那封正好是
/// 最后一封**。发信人不知道自己只剩这一封 —— 等对方回了、要补一句，整封被拒。
///
/// ⚠️ 这条守**渲染层**；值本身由 `legion-mail/tests/hop.rs` 的
/// `踩在上限上的那一封要报出来_浅的不要说` 守。两边分开是有意的：
/// 只测字段 ⇒ 症状是「字段对、人看不到」；只测这句话 ⇒ 症状是「话说得漂亮、值算错」。
#[tokio::test]
async fn at_hop_limit_is_spoken_out_in_the_reply() {
    use legion_ides::turn_origin::TurnOriginRuntime;

    let me = scope("xiaoyue");
    let rt = Arc::new(TurnOriginRuntime::new());

    // ① 链根：人说话那一轮
    let mut last = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "起",
                "body": "链根",
                "expects_reply": false,
            }),
        )
        .await,
    );
    assert_eq!(last["hop"], 0);
    assert_eq!(last["at_hop_limit"], false, "链根离上限最远: {last}");

    // ② 一跳一跳往上走，直到 HOP_MAX
    for hop in 1..=legion_mail::HOP_MAX {
        rt.mark_wake(
            format!("pack-hop-{hop}"),
            vec![last["message_id"].as_str().expect("有 id").to_string()],
        );
        rt.begin_turn(false);
        let out = parse(
            &call(
                &send_tool(&me).with_turn_origin(Arc::clone(&rt)),
                serde_json::json!({
                    "to": ["ade@legion.local"],
                    "subject": "下一跳",
                    "body": "接着",
                    "expects_reply": false,
                }),
            )
            .await,
        );
        assert_eq!(out["hop"], hop, "第 {hop} 跳算错了: {out}");

        let text = out["message"].as_str().expect("message 是字符串");
        if hop == legion_mail::HOP_MAX {
            assert_eq!(out["at_hop_limit"], true, "踩在上限上必须报 true: {out}");
            assert!(
                text.contains("要一次性说全"),
                "最后一封要在返回的话里直接说出来 —— 只给个字段不算，\
                 发信人看不到字段。实际: {text}"
            );
        } else {
            // ── 负对照：还不到顶的时候不许也说这句（否则提示恒亮，等于没有）──
            assert_eq!(out["at_hop_limit"], false, "还不到顶: {out}");
            assert!(
                !text.contains("要一次性说全"),
                "第 {hop} 跳还有余量，不该说「最后一封」。实际: {text}"
            );
        }
        last = out;
    }
}

// ─────────────── 闸 3：域内在册（#1182）───────────────

/// ⭐ 这封信发给一个**这台机器上没有的** agent ⇒ 发都发不出去，库里零行。
///
/// #1182 的现实形状：`t1@legion.local` / `adai@legion.local` / `alex@legion.local`
/// 这些地址曾经能过闸、落库、然后每分钟重试一次、空转 54.8 小时。
///
/// 判据是**库里零行**，不是「返回了一个错」——
/// 只报错但落了库，等于僵尸队列照旧。
#[tokio::test]
async fn unknown_local_recipient_is_rejected_before_it_lands() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    // 名单是**自己给的**：只有 ade / xiaoyue，`t1` 真的不在里面。
    // （不加注释的话下一个人会以为「t1 不在真实目录里」—— 那个前提并不成立，
    //   CI 的共享 LEGION_HOME 里真有一个 profiles/t1/，见 `roster_of`。）
    let err = send_tool(&me)
        .with_local_roster(roster_of(&["ade", "xiaoyue"]))
        .call(
            &serde_json::json!({
                "to": ["t1@legion.local"],
                "subject": "发给空气",
                "expects_reply": false,
                "body": "正文",
            })
            .to_string(),
        )
        .await
        .expect_err("不在册的收件人不该发出去");

    let msg = format!("{err:#}");
    assert!(
        msg.contains("不在册"),
        "得说清是「人没有」而不是「路没接」：{msg}"
    );
    assert!(
        msg.contains("ade"),
        "得把在册的都有谁带出来，不然排查还得翻目录：{msg}"
    );

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "被拒之后还落了信 —— 那正是 #1182 的僵尸队列");
}

/// ⭐ 一封信里既有在册的也有不在册的 ⇒ **整封都不发**。
///
/// 跟 `public_address_rejects_the_whole_letter` 同一条纪律：
/// 「丢掉一个收件人」是最坏的形状 —— 发件人看到成功，那一个人永远收不到。
#[tokio::test]
async fn mixed_known_and_unknown_local_is_rejected_as_a_whole() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    let err = send_tool(&me)
        .with_local_roster(roster_of(&["ade", "xiaoyue"]))
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local", "t1@legion.local"],
                "subject": "一半人在一半人不在",
                "expects_reply": false,
                "body": "正文",
            })
            .to_string(),
        )
        .await
        .expect_err("有一个不在册就该整封拒");
    assert!(format!("{err:#}").contains("t1@legion.local"), "{err:#}");

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "半封信落了库");
}

/// ⭐ 闸装上了 —— 不是 `safe_default()` 那个 fail-open。
///
/// ⚠️ 这是给**装配点**的守护：`from_scope()` 哪天把 `with_local_roster` 掉了，
/// 这条必须变红。
///
/// # 为什么只验结构，不验行为（2026-11-28 CI 红完重写）
///
/// 第一版这条发一封信给 `t1`、期望被拒。它有两个毛病，第二个是致命的：
///
/// 1. 更早一版验「发给在册的人能成功」—— 没闸的时候也绿，抓不住掉链子。
/// 2. 改用 `t1` 当「不在册」之后，判据变成了
///    「真实 `profiles/` 目录里没有 `t1`」。**这个前提不受我控制**：
///    CI 的 `LEGION_HOME` 是整个 `cargo test --workspace` 共享的，
///    别的测试造了 `profiles/t1/` 于是这条路就红了（真发生了）。
///
/// ⇒ 拆成两条各管一事：
///
/// | 判据 | 验什么 | 稳定性 |
/// |---|---|---|
/// | **本条**（结构）| 装配点接上了名单 | 不碰文件系统，稳定 |
/// | `unknown_local_recipient_is_rejected_before_it_lands`（行为）| 接上后真的会拦 | 用自己注入的名单，稳定 |
///
/// 两条合起来 = 原来的意图，而且都是确定性判据。
#[test]
fn from_scope_always_connects_the_local_roster() {
    let me = scope("xiaoyue");
    assert!(
        send_tool(&me).has_local_roster(),
        "`from_scope()` 没接 `with_local_roster` —— 写错一个名字就能落库然后无限重试（#1182）"
    );
}

/// ⭐ 这道闸答的是「**房间在**」，不是「**人在**」—— 把这条限制钉成测试。
///
/// `FsProfileStore::list()` 只列目录名、**不解析 config.toml**
/// （`fs_profile_store.rs:269` 原文），所以一个空目录照样算在册。
///
/// ⚠️ 这条测试不是在庆祝一个缺陷，是**防止将来有人拿它当存活检查**。
/// 真要判「人在不在」得去读 `config.toml`，是另一件事。
///
/// ## 为什么房间是常驻的，不在这里造删（#1193）
///
/// 原来这条测试自己在 `Roots::detect().profiles()` 下 `create_dir_all` → 发信
/// → `remove_dir`。而**这个 binary 里几乎所有发信测试**都会经过
/// `default_local_roster()` → `FsProfileStore::list()`（一次 `read_dir` +
/// 逐条 `DirEntry::metadata()`）读**同一个目录**。
///
/// 两边一撞，`list()` 里那行
/// `entry.metadata().map_err(ProfileError::Entry)?`
/// 就拿到 ENOENT ⇒ **整份名单 Err** ⇒ `check_local_roster` fail-closed ⇒
/// 那封信被拒发 ⇒ 正在跑的另一条测试炸在 `call()` 上。失败的是**随机的另一条**
/// 测试、报错逐字相同 —— macOS 上实测 12 轮红 3 轮（#1193）。
///
/// ⇒ 房间改成「造一次、永不删」（在 [`enroll_fixtures`] 里）：**没有任何删除
/// 窗口**，竞态从根上不存在；而这条测试要验的东西（一个没有 `legion.toml` 的
/// 空目录算在册）一个字没变。
///
/// ⚠️ **别把 `remove_dir` 加回来。** 要清理就清整个临时根（进程退出后系统会清
/// `temp_dir`），**不许在共享的 `profiles/` 下删条目**。
///
/// ⚠️ **Windows 上这条 flaky 结构上不会红**（不是「概率低」）：Windows 的
/// `DirEntry::metadata()` 是 `Ok(self.data.into())`，拿的是 `FindNextFileW`
/// 早已返回的缓存，不发 syscall；只有 unix 的 `statx(fd, name)` 才会 ENOENT。
/// ⇒ 验证这个修复必须在 Linux/macOS 上跑，Windows 全绿什么都证明不了。
#[tokio::test]
async fn empty_room_counts_as_enrolled() {
    let me = scope("xiaoyue");
    let room = legion_core::paths::Roots::detect()
        .profiles()
        .join(EMPTY_ROOM);

    // 夹具的**前提自检** —— 房间常驻之后，不能再靠「刚建的一定是空的」；
    // 得显式把「它真的是空的」钉住，否则哪天别人往夹具里塞了东西，
    // 这条测试会变成「验一个完整 profile」，名字还在骗人。
    //
    // ⚠️ 判据用「目录里 0 个条目」而不是「没有 legion.toml」：后者会随
    // `fs_profile_store.rs` 里那个文件名常量漂移（改名后就成恒真断言）。
    assert!(room.is_dir(), "夹具没造出空房间：{}", room.display());
    let entries = std::fs::read_dir(&room).expect("读空房间");
    assert_eq!(
        entries.count(),
        0,
        "空房间必须真的空（0 个条目）—— 这条测试验的就是「空」也算在册：{}",
        room.display()
    );

    let out = call(
        &send_tool(&me),
        serde_json::json!({
            "to": ["empty_room@legion.local"],
            "subject": "发给一个空房间",
            "expects_reply": false,
            "body": "正文",
        }),
    )
    .await;
    assert_eq!(
        parse(&out)["recipients"],
        1,
        "闸只判目录在不在 —— 空目录也算在册（这是已知边界，不是 bug）: {out}"
    );
}

// ═══════════════════ delivery_status（#1207） ═══════════════════

fn delivery_tool(scope: &LegionScope) -> LegionDeliveryStatusTool {
    LegionDeliveryStatusTool::from_scope(scope).expect("满配 scope 该装得上 delivery_status")
}

/// 把一封已落的信的 `created_at` 往前推 `secs_ago` 秒 —— 造「排了很久」的形状。
///
/// ⚠️ 只改**时间列**，不碰 `state` / `attempts` / `last_error` ——
/// 那三列正是被测对象要看的东西，动了就等于自己画靶子。
fn backdate(db: &Db, message_id: &str, secs_ago: i64) {
    let ts = legion_mail::id::after(-secs_ago);
    db.with(|c| {
        c.execute(
            "UPDATE mail_message SET created_at = ?1 WHERE id = ?2",
            // ⚠️ 不用 `rusqlite::params!` —— 这个 test binary 不直接依赖 rusqlite，
            //    数组已经实现了 `Params`，而且 `ts` 是我们自己生成的合法时刻。
            [ts.as_str(), message_id],
        )?;
        Ok(())
    })
    .unwrap()
}

/// 发一封，返回 `message_id`。
async fn send_get_id(scope: &LegionScope, to: &str, subject: &str) -> String {
    let out = parse(
        &call(
            &send_tool(scope),
            serde_json::json!({
                "to": [to],
                "subject": subject,
                "expects_reply": false,
                "body": "正文",
            }),
        )
        .await,
    );
    out["message_id"]
        .as_str()
        .expect("send_msg 该回 message_id")
        .to_string()
}

/// 走**生产路径**把排队给 `to` 的信标成失败（`max_attempts: 1` ⇒ 第一次就到顶）。
fn fail_all(db: &Db, to: &str, err: &str) {
    let addr = legion_mail::address::Address::parse(to).expect("合法地址");
    let p = legion_mail::deliver::pack(db, &addr, &legion_mail::now(), 20).expect("挑信");
    let policy = legion_mail::deliver::RetryPolicy {
        max_attempts: 1,
        ..Default::default()
    };
    legion_mail::deliver::mark_failed_at(db, &p, legion_mail::pump::now_secs(), err, &policy)
        .expect("标失败");
}

/// **默认只看自己发的** —— 别人发的卡信不许混进我的结果。
///
/// 这条是「作用域」判据。写成全局查询它也「确实能找到卡住的信」，
/// 但一个 agent 拿到的清单里混着别人的信，它会去关心不属于它的那几行。
#[tokio::test]
async fn delivery_status_defaults_to_my_own_mail() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let other = other_scope("ade", &db);

    let mine = send_get_id(&me, "er@legion.local", "我发的卡住了").await;
    backdate(&db, &mine, 3600);

    let theirs = send_get_id(&other, "er@legion.local", "别人发的卡住了").await;
    backdate(&db, &theirs, 3600);

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({})).await);
    assert_eq!(out["scope"], "mine", "默认作用域该是 mine：{out}");
    assert_eq!(
        out["counts"]["total"], 1,
        "默认只该看我发的（实际拿到：{out}）"
    );
    let rows = out["rows"].as_array().expect("rows 该是数组");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["subject"], "我发的卡住了");
    // ⚠️ 钉住 `from_addr` 的形态假设：库里存的是 `key()`（local part 小写归一）。
    //    工具层按同一个形态比才对得上；哪天 `post` 改成存原文，这条先红。
    assert_eq!(
        rows[0]["from"], "xiaoyue@legion.local",
        "from_addr 应该是 key() 形态"
    );
}

/// `all=true` 才看全邮局 —— 而且那时候两个人的都要在。
#[tokio::test]
async fn delivery_status_all_shows_everyone() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let other = other_scope("ade", &db);

    let mine = send_get_id(&me, "er@legion.local", "我发的").await;
    backdate(&db, &mine, 3600);
    let theirs = send_get_id(&other, "er@legion.local", "别人发的").await;
    backdate(&db, &theirs, 3600);

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({"all": true})).await);
    assert_eq!(out["scope"], "all");
    assert_eq!(out["counts"]["total"], 2, "all=true 该看到两个人的：{out}");
    let subs: Vec<String> = out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["subject"].as_str().unwrap().to_string())
        .collect();
    assert!(subs.contains(&"我发的".to_string()), "少了我的：{subs:?}");
    assert!(
        subs.contains(&"别人发的".to_string()),
        "少了别人的：{subs:?}"
    );
}

/// **我加的判据（小月 2026-11-29 揪出的盲区）**：`from_addr` 的比较必须走 `key()`
/// （local part 小写归一），不是 `to_string()`（原样）。
///
/// # 为什么单独一条 —— 上一版的判据没有分辨力
///
/// 上一版只用 `scope("xiaoyue")` 造数据，那种情况下 `key() == to_string()`，
/// **实现改成 `to_string()` 也照样绿**。小月核出来的：
///
/// ```text
/// key()     = local_part.to_ascii_lowercase()@domain   （address.rs:233）
/// Display   = local_part@domain                        （原样还原）
/// ```
///
/// 两者只在 **local part 含大写** 时分叉。所以真实形状是
/// 「**大小写不一致时静默漏一格**」，不是「永远漏」—— 我上一版说「永远命中 0 条」
/// 是错的，这里更正。
///
/// 本测试用 `Xiaoyue` 当 agent id：`me.key()` 与库里 `from_addr`
/// （`post` 写的是 `msg.from.key()`）一致，而 `me.to_string()` 带大写、不一致。
/// ⇒ 实现若比 `to_string()`，这条红；比 `key()`，这条绿。
#[tokio::test]
async fn from_addr_matching_is_case_insensitive() {
    // ── 前提自检：分叉必须真的存在 ──
    //
    // ⚠️ 没有这一段，这条测试**可能变成假测试**：哪年 `Address::parse` 开始
    //    归一 local_part（或者 Display 改成小写），`key() == to_string()`，
    //    于是「比 to_string() 也命中」——测试照样绿，而它守的东西已经没了。
    //    前提错的时候该红，不该静默通过。
    let probe = legion_mail::address::Address::parse("Xiaoyue@legion.local").expect("合法地址");
    assert_eq!(
        probe.key(),
        "xiaoyue@legion.local",
        "前提：key() 必须把 local part 归一成小写"
    );
    assert_eq!(
        probe.to_string(),
        "Xiaoyue@legion.local",
        "前提：Display 必须原样保留大写"
    );
    assert_ne!(
        probe.key(),
        probe.to_string(),
        "前提：含大写时 key() 与 to_string() 必须分叉 —— \
         否则这条测试测不出任何东西"
    );

    // ── 造一行：发信人身份全小写（在册），库里 from_addr 就是小写 ──
    let sender = scope("xiaoyue");
    let db = db_of(&sender);
    let id = send_get_id(&sender, "er@legion.local", "大小写要能对上").await;
    backdate(&db, &id, 3600);

    // 库里真的是小写形态（钉住 `post` 写 `key()` 这个假设）
    let stored_from: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT from_addr FROM mail_message WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(stored_from, "xiaoyue@legion.local", "库里该存 key() 形态");

    // ── 同一个库、**local part 带大写** 的身份来查 ──
    let cased = other_scope("Xiaoyue", &db);
    let tool = LegionDeliveryStatusTool::from_scope(&cased)
        .expect("带大写的 agent id 也该装得上（address.rs 允许大写）");

    let out = parse(&call(&tool, serde_json::json!({})).await);
    assert_eq!(
        out["counts"]["total"], 1,
        "`me.key()` 是小写、库里也是小写 ⇒ 必须命中。\
         拿到 0 说明实现比的是 `to_string()`（带大写）：{out}"
    );
    assert_eq!(out["rows"][0]["subject"], "大小写要能对上");
}

/// 两类**分开计数、分开可读** —— 不许合成一句「有 N 封没投出去」。
#[tokio::test]
async fn delivery_status_separates_the_two_pains() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    // ① failed
    let f = send_get_id(&me, "ade@legion.local", "失败的那封").await;
    fail_all(&db, "ade@legion.local", "no such user");

    // ② stuck（从来没人碰过：attempts=0 / last_error=NULL）
    let s = send_get_id(&me, "er@legion.local", "没人碰过的那封").await;
    backdate(&db, &s, 3600);
    let _ = f;

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({})).await);
    assert_eq!(out["counts"]["failed"], 1, "失败数不对：{out}");
    assert_eq!(out["counts"]["stuck"], 1, "卡住数不对：{out}");
    assert_eq!(out["counts"]["total"], 2);

    let rows = out["rows"].as_array().unwrap();
    let kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"failed"), "少了 failed：{kinds:?}");
    assert!(kinds.contains(&"stuck"), "少了 stuck：{kinds:?}");

    let stuck_row = rows.iter().find(|r| r["kind"] == "stuck").unwrap();
    assert_eq!(stuck_row["attempts"], 0);
    assert!(
        stuck_row["last_error"].is_null(),
        "它没失败过 —— last_error 该是 null，而不是空串或一句假话"
    );
    // 那句人话里两类都要提到，且不能混成一句
    let msg = out["message"].as_str().unwrap();
    assert!(msg.contains("投递失败"), "message 该点明 failed：{msg}");
    assert!(msg.contains("卡在排队"), "message 该点明 stuck：{msg}");
}

/// **「没有异常」必须说成「查了、真的没有」**，不是返回个空数组让调用方自己猜。
///
/// 这条钉的是「看见 0 和没看见长得一样」—— 一个空的 `rows` 既可能是
/// 「全送到了」也可能是「查询坏了」。工具层必须把这句话说出来。
#[tokio::test]
async fn delivery_status_clean_answer_says_it_was_checked() {
    let me = scope("xiaoyue");
    let out = parse(&call(&delivery_tool(&me), serde_json::json!({})).await);

    assert_eq!(out["counts"]["total"], 0);
    let msg = out["message"].as_str().expect("必须有一句人话");
    assert!(
        msg.contains("查了") && msg.contains("真的没有"),
        "「没有」和「没查成」必须分开 —— 现在的 message 是：{msg}"
    );
}

/// 负阈值被拒 —— 否则 `age >= 0 恒 > -1` 会让「有没有卡住的」变成恒真。
#[tokio::test]
async fn delivery_status_rejects_negative_threshold() {
    let me = scope("xiaoyue");
    let err = delivery_tool(&me)
        .call(&serde_json::json!({"stuck_secs": -1}).to_string())
        .await
        .expect_err("负阈值该报错，不该静默夹到 0");
    assert!(
        err.to_string().contains("不能是负数"),
        "报错文案该说清楚为什么：{err}"
    );
}

/// 行数被 limit 截断时，**必须明说还剩多少** —— 不许让人以为看到的就是全部。
#[tokio::test]
async fn delivery_status_says_how_many_rows_were_hidden() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    for i in 0..4 {
        let id = send_get_id(&me, "er@legion.local", &format!("第 {i} 封")).await;
        backdate(&db, &id, 3600);
    }

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({"limit": 2})).await);
    assert_eq!(out["counts"]["total"], 4, "总数该是 4：{out}");
    assert_eq!(out["shown"], 2);
    assert_eq!(out["hidden"], 2);
    let msg = out["message"].as_str().unwrap();
    assert!(
        msg.contains("2 行没列出来"),
        "被截断时必须明说，否则「看到 2 行」会被读成「只有 2 封」：{msg}"
    );
}

/// 负向：已送达的信**永远不出现**（哪怕很老）。
#[tokio::test]
async fn delivery_status_never_lists_delivered_mail() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let id = send_get_id(&me, "er@legion.local", "已经送到了").await;
    backdate(&db, &id, 86_400); // 一天前落的，但已送达
    deliver_all(&db, "er@legion.local");

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({})).await);
    assert_eq!(
        out["counts"]["total"], 0,
        "已送达的不许出现 —— 它不是「列出所有收件人」：{out}"
    );
}

// ═══════════════════ 被拒的信（#1091 §三 1） ═══════════════════

/// 造一条深度到 `HOP_MAX` 的链，返回链尾那封信的 id。
///
/// ⚠️ 走**真的** `post()`，不手搓 SQL。跟本文件其它地方同一个纪律：
/// 手搓出来的状态可以跟生产的那个分支不一样，而测试照样绿。
fn chain_to_top(db: &Arc<Db>, from: &str, to: &str) -> String {
    use legion_mail::address::{Address, Channel};
    use legion_mail::post::{post, NewRecipient, PostOrigin, HOP_MAX};

    let a = |s: &str| Address::parse(s).expect("测试地址必须合法");
    let mk = |f: &str, t: &str, sub: &str, origin: PostOrigin| {
        let mut m = legion_mail::NewMessage::internal_in(
            Channel::Local(Channel::LEGION.to_string()),
            a(f),
            sub,
        );
        m.body_text = Some(format!("{sub} 的正文"));
        m.recipients = vec![NewRecipient::to(a(t))];
        m.origin = origin;
        m
    };

    let first = post(db, mk(from, to, "链根", PostOrigin::Fresh)).expect("链根该能发");
    let mut last = first.message_id;
    for i in 1..=HOP_MAX {
        let out = post(
            db,
            mk(
                to,
                from,
                &format!("第 {i} 跳"),
                PostOrigin::Woken {
                    message_ids: vec![last.clone()],
                },
            ),
        )
        .expect("到顶之前每一跳都该能发");
        last = out.message_id;
    }
    last
}

/// 造一条到顶的链，再让**一封超限**被拒。返回 `(被拒那封的标题, 它本来的正文)`。
fn reject_one(db: &Arc<Db>, from: &str, to: &str, subject: &str) -> (String, String) {
    use legion_mail::address::{Address, Channel};
    use legion_mail::post::{post, NewRecipient, PostOrigin};

    let tail = chain_to_top(db, from, to);
    let a = |s: &str| Address::parse(s).expect("测试地址必须合法");
    let mut m = legion_mail::NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        subject,
    );
    let body = format!("{subject} 的正文");
    m.body_text = Some(body.clone());
    m.recipients = vec![NewRecipient::to(a(to))];
    m.origin = PostOrigin::Woken {
        message_ids: vec![tail],
    };
    let err = post(db, m).expect_err("超过上限必须被拒");
    assert!(
        matches!(err, legion_mail::post::PostError::HopExceeded { .. }),
        "被拒的原因该是 HopExceeded，拿到 {err:?}"
    );
    (subject.to_string(), body)
}

/// 正对照：拒发之后 **新开一轮** `inbox`，必须出现那一行。
#[tokio::test]
async fn 拒发之后_inbox_会说出你有几封没发出去() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    reject_one(
        &db,
        "xiaoyue@legion.local",
        "ade@legion.local",
        "这一封发不出去",
    );

    // ⚠️ 「新开一轮」不是修饰：拒发那一次调用已经结束了，这里是**之后**的一次独立读。
    let out = parse(&call(&inbox_tool(&me), serde_json::json!({})).await);

    assert_eq!(
        out["rejected_not_sent"], 1,
        "inbox 必须报出「你有 1 封没发出去」：{out}"
    );
    let msg = out["message"].as_str().expect("message 必须是字符串");
    assert!(
        msg.contains("1 封没发出去"),
        "摘要里要有一行能一眼看见：{msg}"
    );
    assert!(
        msg.contains("delivery_status(rejected=true)"),
        "只报数不给取回办法，人还是拿不回那封信：{msg}"
    );
}

/// 负对照：**只有**正常发出的信时，那一行不能出现。
///
/// ⚠️ 没有这一条，「拒发之后看得见」可以用「凡是发过信就报一句」蒙过去 ——
/// 而那样这一行会变成噪音，人两天就学会无视它。
#[tokio::test]
async fn 正常发出的信不会让_inbox_多出那一行() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    // 只造到顶的正常链，**不发**超限那一封
    let _tail = chain_to_top(&db, "xiaoyue@legion.local", "ade@legion.local");

    let out = parse(&call(&inbox_tool(&me), serde_json::json!({})).await);

    assert_eq!(
        out["rejected_not_sent"], 0,
        "链上那些信都发出去了，一个都不该算进「没发出去」：{out}"
    );
    let msg = out["message"].as_str().expect("message 必须是字符串");
    assert!(!msg.contains("没发出去"), "正常信不许触发那一行：{msg}");
}

/// 取回：`delivery_status(rejected=true)` 要把正文原样还回来。
///
/// 这是这张表**存在的核心理由** —— 单子那两封「永久消失」丢的是内容。
/// 只报一个数字，发信人还得重写一遍。
#[tokio::test]
async fn delivery_status_取回被拒信要带正文() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let (_subject, body) = reject_one(
        &db,
        "xiaoyue@legion.local",
        "ade@legion.local",
        "丢了就找不回来",
    );

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({"rejected": true})).await);

    assert_eq!(out["count"], 1, "该有 1 封：{out}");
    let items = out["items"].as_array().expect("items 必须是数组");
    assert_eq!(
        items[0]["body"].as_str(),
        Some(body.as_str()),
        "正文必须原样还回来，否则「取回」只是取回一个标题"
    );
    assert_eq!(items[0]["recipients"][0]["addr"], "ade@legion.local");
    assert_eq!(items[0]["recipients"][0]["role"], "to");
    assert_eq!(items[0]["reason"], "hop_exceeded");

    let msg = out["message"].as_str().expect("message 必须是字符串");
    assert!(
        msg.contains("换个起点"),
        "要说清「在这条链上再发一次还会被拒」：{msg}"
    );
}

/// 负对照：默认调 `delivery_status`（不带 `rejected`）时，被拒的信**不能**混进来。
///
/// ⚠️ 混进来就会被当成「排队中、等一会儿就到」，而它永远不会到。
#[tokio::test]
async fn 默认的_delivery_status_不许把被拒信算进排队() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    reject_one(
        &db,
        "xiaoyue@legion.local",
        "ade@legion.local",
        "不许混进来",
    );

    let out = parse(&call(&delivery_tool(&me), serde_json::json!({})).await);
    assert_eq!(
        out["counts"]["total"], 0,
        "被拒的信从来没进过投递队列，默认视图里必须是 0：{out}"
    );
}

// ─────────────── 闸 1：自发自收（#1444）───────────────

/// 一个助手：造一个「自己 + 在册的 ade」都在内的名单。
///
/// ⚠️ 自发自收测试必须显式把自己放进 roster —— 否则 `xiaoyue` 不在册，
/// 信会被「在册」闸先拒掉，测试就红在错误的断言上（假绿）。
/// 判据自己造，不靠 enroll_fixtures 碰运气。
fn self_and_ade_roster() -> legion_mail::outbound::LocalRoster {
    roster_of(&["xiaoyue", "ade"])
}

/// ⭐ 判据 1：`to` 里填自己 ⇒ 整封拒、明确报错、库里零行。
///
/// adai 2026-12-10 踩过：回闹钟信时 `to` 填了 `adai@legion.local`，
/// 投递成功、转手又投回自己，读到的只是上一轮写过的结论 —— 零新信息。
#[tokio::test]
async fn self_in_to_rejects_the_whole_letter() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let err = send_tool(&me)
        .with_local_roster(self_and_ade_roster())
        .call(
            &serde_json::json!({
                "to": ["xiaoyue@legion.local"],
                "subject": "发给自己",
                "expects_reply": false,
                "body": "自我回声",
            })
            .to_string(),
        )
        .await
        .expect_err("发给自己不该发出去");
    let msg = format!("{err:#}");
    assert!(msg.contains("发给自己"), "得说清是自发自收：{msg}");
    assert!(msg.contains("整封"), "得说清整封都没发：{msg}");

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "被拒之后还落了信 —— 那是自我回声的源头");
}

/// ⭐ 判据 2：`cc` / `bcc` 里夹自己 ⇒ 同样整封拒（角色无关）。
#[tokio::test]
async fn self_in_cc_or_bcc_rejects_the_whole_letter() {
    for role in ["cc", "bcc"] {
        let me = scope("xiaoyue");
        let db = db_of(&me);
        let mut args = serde_json::json!({
            "to": ["ade@legion.local"],
            "subject": format!("抄送自己 via {role}"),
            "expects_reply": false,
            "body": "正文",
        });
        args[role] = serde_json::json!(["xiaoyue@legion.local"]);

        let err = send_tool(&me)
            .with_local_roster(self_and_ade_roster())
            .call(&args.to_string())
            .await
            .expect_err(&format!("{role} 里有自己不该发出去"));
        let msg = format!("{err:#}");
        assert!(msg.contains("发给自己"), "{role} 得说清是自发自收：{msg}");
        assert!(msg.contains("整封"), "{role} 得说清整封都没发：{msg}");

        let n: i64 = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(n, 0, "{role} 被拒之后还落了信");
    }
}

/// ⭐ 判据 3：自己 + 他人混合 ⇒ 整封拒，别人那封也不能悄悄发出去。
///
/// 「别人收到了、自己那封被丢」是最坏形状：发件人看到成功，
/// 而实际落了一半 —— 跟同段「丢掉一个收件人」是同一条纪律。
#[tokio::test]
async fn self_plus_other_rejects_as_a_whole() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let err = send_tool(&me)
        .with_local_roster(self_and_ade_roster())
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local", "xiaoyue@legion.local"],
                "subject": "一半别人一半自己",
                "expects_reply": false,
                "body": "正文",
            })
            .to_string(),
        )
        .await
        .expect_err("混了自己就该整封拒");
    assert!(
        format!("{err:#}").contains("xiaoyue@legion.local"),
        "得说清是哪个人撞了闸：{err:#}"
    );

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "ade 那封也不该落 —— 整封拒，不是丢掉自己那个");
}

/// ⭐ 判据 4：大小写变体（`Xiaoyue@legion.local`）照样命中。
///
/// 证明走的是 `Address::key()` 归一（local part 小写），不是字符串直比。
/// ⚠️ domain 不归一 —— 这里只变 local part，跟 `key()` 的口径一致。
#[tokio::test]
async fn case_variant_of_self_is_rejected() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    send_tool(&me)
        .with_local_roster(self_and_ade_roster())
        .call(
            &serde_json::json!({
                "to": ["Xiaoyue@legion.local"],
                "subject": "大小写变体",
                "expects_reply": false,
                "body": "正文",
            })
            .to_string(),
        )
        .await
        .expect_err("大小写变体也该认出是自己");

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "大小写变体还是自己，不该落库");
}

/// ⭐ 判据 5（负对照）：正常发给别人（不含自己）不受影响，照常投递。
///
/// 这道对照必须有 —— 否则「闸一直在拒」也会让前四条绿。
#[tokio::test]
async fn letter_to_others_only_still_sends() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let out = call(
        &send_tool(&me).with_local_roster(self_and_ade_roster()),
        serde_json::json!({
            "to": ["ade@legion.local"],
            "subject": "正常发给别人",
            "expects_reply": false,
            "body": "正文",
        }),
    )
    .await;
    assert!(out.contains("recipients"), "正常信该投递成功：{out}");

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 1, "正常信该落库一封");
}

// ═══════════════════ 附件渲染（#1336 阶段 D） ═══════════════════

/// `blob` 的 `blob_path` 在库里是**相对附件根**的路径（§七.5）——
/// inbox 渲染给 agent 之前要拼成绝对路径（否则它照那串 `read` 打不开）；
/// `unavailable` 要带 `unavailable_reason` + `upstream_refs`（「拿不到」不是「没有」）。
#[tokio::test]
async fn inbox_renders_blob_as_absolute_path_and_unavailable_with_reason() {
    use legion_mail::address::{Address, Channel};
    use legion_mail::post::{post, AttachStorage, NewAttachment, NewRecipient, PostOrigin};

    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);
    let a = |s: &str| Address::parse(s).expect("测试地址必须合法");

    let mut m = legion_mail::NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "带附件",
    );
    m.body_text = Some("见附件".to_string());
    m.recipients = vec![NewRecipient::to(a("ade@legion.local"))];
    m.origin = PostOrigin::Fresh;
    m.attachments = vec![
        NewAttachment {
            filename: Some("a.jpg".to_string()),
            mime: Some("image/jpeg".to_string()),
            storage: AttachStorage::Blob {
                path: "2026-12-20/legion-mail-1-0.jpg".to_string(),
                size: 4,
            },
        },
        NewAttachment {
            filename: None,
            mime: None,
            storage: AttachStorage::Unavailable {
                reason: "too_large(26214400)".to_string(),
                upstream: [("encrypt_query_param".to_string(), "q-x".to_string())]
                    .into_iter()
                    .collect(),
            },
        },
    ];
    post(&db, m).expect("信该能落");
    deliver_all(&db, "ade@legion.local");

    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    let ats = got["messages"][0]["attachments"]
        .as_array()
        .expect("attachments 该是数组");
    assert_eq!(ats.len(), 2, "{got}");

    let root = legion_core::paths::Roots::detect().attachments();
    let expect_abs = root.join("2026-12-20/legion-mail-1-0.jpg");
    assert_eq!(ats[0]["storage"], "blob", "第一行是 blob：{got}");
    assert_eq!(
        ats[0]["blob_path"],
        serde_json::json!(expect_abs.to_string_lossy().to_string()),
        "blob_path 要拼成绝对路径（相对根 ⇒ 绝对）：{got}"
    );
    assert!(ats[0]["unavailable_reason"].is_null(), "{got}");

    assert_eq!(ats[1]["storage"], "unavailable", "{got}");
    assert!(
        ats[1]["blob_path"].is_null(),
        "unavailable 不许有 blob_path：{got}"
    );
    assert_eq!(
        ats[1]["unavailable_reason"],
        serde_json::json!("too_large(26214400)"),
        "{got}"
    );
    assert_eq!(
        ats[1]["upstream_refs"]["encrypt_query_param"],
        serde_json::json!("q-x"),
        "上游可重放引用要带上：{got}"
    );
}

/// `gone` 的附件（#1678）：**一律不吐 `blob_path`** + 一句 `note`
/// （「曾经有过」不是「本来就没有」）。
///
/// 两格都要钉：
/// ① 清扫器干完之后的样子（`storage='gone'` / `blob_path=NULL` / `gone_at` 有值）
/// ② 脏数据：`storage='gone'` 但库里 `blob_path` 还留着（老行 / 手工改）—— 照样不许吐
#[tokio::test]
async fn inbox_renders_gone_attachment_without_blob_path_and_with_note() {
    use legion_mail::address::{Address, Channel};
    use legion_mail::post::{post, AttachStorage, NewAttachment, NewRecipient, PostOrigin};

    let me = scope("xiaoyue");
    let db = db_of(&me);
    let ade = other_scope("ade", &db);
    let a = |s: &str| Address::parse(s).expect("测试地址必须合法");

    let mut m = legion_mail::NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "附件已过保留期",
    );
    m.body_text = Some("见附件".to_string());
    m.recipients = vec![NewRecipient::to(a("ade@legion.local"))];
    m.origin = PostOrigin::Fresh;
    m.attachments = vec![
        NewAttachment {
            filename: Some("干净gone.jpg".to_string()),
            mime: Some("image/jpeg".to_string()),
            storage: AttachStorage::Blob {
                path: "2026-12-20/legion-mail-9-0.jpg".to_string(),
                size: 4,
            },
        },
        NewAttachment {
            filename: Some("脏gone.jpg".to_string()),
            mime: Some("image/png".to_string()),
            storage: AttachStorage::Blob {
                path: "2026-12-20/legion-mail-9-1.png".to_string(),
                size: 4,
            },
        },
    ];
    post(&db, m).expect("信该能落");
    deliver_all(&db, "ade@legion.local");

    let ts = legion_mail::id::after(-60);
    db.with(|c| {
        // ① 清扫器干完后的样子
        c.execute(
            "UPDATE mail_attachment SET storage='gone', blob_path=NULL, gone_at=?1 \
              WHERE filename=?2",
            [ts.as_str(), "干净gone.jpg"],
        )?;
        // ② 脏数据：`storage='gone'` 但 `blob_path` 还留着
        c.execute(
            "UPDATE mail_attachment SET storage='gone', gone_at=?1 WHERE filename=?2",
            [ts.as_str(), "脏gone.jpg"],
        )?;
        Ok(())
    })
    .unwrap();

    let got = parse(&call(&inbox_tool(&ade), serde_json::json!({})).await);
    let ats = got["messages"][0]["attachments"]
        .as_array()
        .expect("attachments 该是数组");
    assert_eq!(ats.len(), 2, "{got}");

    for name in ["干净gone.jpg", "脏gone.jpg"] {
        let at = ats
            .iter()
            .find(|x| x["filename"] == serde_json::json!(name))
            .unwrap_or_else(|| panic!("找不到 {name}：{got}"));
        assert_eq!(at["storage"], "gone", "{got}");
        assert!(
            at["blob_path"].is_null(),
            "⚠️ `gone` 一律不吐 blob_path（库里还留着也不吐）：{got}"
        );
        assert!(
            at["note"].as_str().is_some_and(|s| !s.is_empty()),
            "`gone` 要带一句人话：{got}"
        );
    }
}

// ─────────────────────── send_msg 带附件（#1336 阶段 F） ───────────────────────

/// 在**这个 test binary 专用**的家里造一个文件，返回它的绝对路径。
///
/// ⚠️ 放进 `probe_home()`（= 这个 scope 的 workspace、也是一条免检根）——
///    跟真实布局一样：agent 在 `workspace/<id>`、附件根在 `~/.legion/attachments`。
fn workspace_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let p = probe_home().join(name);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).expect("造 workspace 子目录");
    }
    std::fs::write(&p, bytes).expect("写 workspace 文件");
    p
}

/// 一条信的 `mail_attachment` 行：`(storage, blob_path, filename, size_bytes)`。
fn att_rows(db: &Db, message_id: &str) -> Vec<(String, Option<String>, Option<String>, i64)> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT storage, blob_path, filename, size_bytes FROM mail_attachment \
             WHERE message_id = ?1 ORDER BY rowid",
        )?;
        let it = stmt.query_map([message_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        let mut v = Vec::new();
        for x in it {
            v.push(x?);
        }
        Ok(v)
    })
    .expect("查 mail_attachment")
}

fn message_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .expect("数 mail_message")
}

/// 附件根里有没有哪个文件**逐字节**带着这串字节（给「不留孤儿」那条当判据）。
///
/// ⚠️ 不数文件个数 —— 附件根是整个 test binary 共享的，并行兄弟测试随时会写它。
fn files_carrying(root: &std::path::Path, needle: &[u8]) -> usize {
    let mut n = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if std::fs::read(&p).map(|b| b == needle).unwrap_or(false) {
                n += 1;
            }
        }
    }
    n
}

/// 造一个**在两条免检根之外**、带点目录的文件（R1 的靶子）。
fn dot_dir_file_outside(tag: &str) -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!(
        "legion-mail-f-outside-{tag}-{}",
        std::process::id()
    ));
    let p = base.join(".ssh").join("id_rsa");
    std::fs::create_dir_all(p.parent().unwrap()).expect("造 .ssh");
    std::fs::write(&p, b"PRIVATE KEY").expect("写 id_rsa");
    p
}

#[tokio::test]
async fn send_msg_with_attachment_lands_blob_row_and_real_bytes() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let bytes = b"%PDF-1.7 hello-xiaoyue-f";
    let src = workspace_file("f-stage-report.pdf", bytes);

    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "带附件",
                "expects_reply": false,
                "body": "见附件",
                "attachments": [src.to_string_lossy()],
            }),
        )
        .await,
    );
    let mid = out["message_id"].as_str().expect("要有 message_id");

    let rows = att_rows(&db, mid);
    assert_eq!(rows.len(), 1, "该落一行 mail_attachment：{out}");
    let (storage, blob_path, filename, size) = rows[0].clone();
    assert_eq!(storage, "blob");
    let rel = blob_path.expect("blob 必须有 blob_path");
    assert!(!rel.contains('\\'), "blob_path 用 / 分隔：{rel}");
    assert!(
        !std::path::Path::new(&rel).is_absolute(),
        "blob_path 存相对附件根（§七.5）：{rel}"
    );
    assert_eq!(size, bytes.len() as i64);
    assert_eq!(filename.as_deref(), Some("f-stage-report.pdf"));

    let root = legion_core::paths::Roots::detect().attachments();
    assert_eq!(
        std::fs::read(root.join(&rel)).expect("库里写了有 ⇒ 盘上必须真有"),
        bytes,
        "字节要逐字节相等"
    );
    assert_eq!(out["attachments"][0]["referenced"], false, "{out}");
}

#[tokio::test]
async fn send_msg_attachment_under_attachments_root_is_referenced_not_copied() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let root = legion_core::paths::Roots::detect().attachments();
    let day = root.join("2026-12-20");
    std::fs::create_dir_all(&day).expect("造日期目录");
    let blob = day.join("legion-mail-f-ref-test.jpg");
    std::fs::write(&blob, b"jpeg-ref-bytes").expect("写 blob");

    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "引用已有 blob",
                "expects_reply": false,
                "body": "见附件",
                "attachments": [blob.to_string_lossy()],
            }),
        )
        .await,
    );
    let mid = out["message_id"].as_str().expect("要有 message_id");
    let rows = att_rows(&db, mid);
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(
        rows[0].1.as_deref(),
        Some("2026-12-20/legion-mail-f-ref-test.jpg"),
        "已在附件根下 ⇒ 引用原路径，不另拷一份（§六⑪）"
    );
    assert_eq!(out["attachments"][0]["referenced"], true, "{out}");
    assert_eq!(
        std::fs::read(&blob).expect("原 blob 仍在"),
        b"jpeg-ref-bytes"
    );
}

#[tokio::test]
async fn send_msg_rejects_dot_dir_attachment_and_sends_nothing() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let f = dot_dir_file_outside("r1");

    let err = send_tool(&me)
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "不能发",
                "expects_reply": false,
                "body": "x",
                "attachments": [f.to_string_lossy()],
            })
            .to_string(),
        )
        .await
        .expect_err("点目录里的文件不该发出去");
    let msg = format!("{err:#}");
    assert!(msg.contains("R1"), "要说清命中了哪条规则：{msg}");
    assert!(msg.contains("整封都没发"), "{msg}");
    assert_eq!(message_count(&db), 0, "被拒的信不该落库");
    assert_eq!(
        files_carrying(
            &legion_core::paths::Roots::detect().attachments(),
            b"PRIVATE KEY"
        ),
        0,
        "被拒时一个字节都不该进附件根"
    );
}

#[tokio::test]
async fn send_msg_rejects_directory_oversize_and_missing_attachments() {
    let me = scope("xiaoyue");
    let db = db_of(&me);

    let base = serde_json::json!({
        "to": ["ade@legion.local"],
        "subject": "不能发",
        "expects_reply": false,
        "body": "x",
    });

    // 目录 ⇒ R5
    let d = probe_home().join("f-subdir");
    std::fs::create_dir_all(&d).unwrap();
    let mut a = base.clone();
    a["attachments"] = serde_json::json!([d.to_string_lossy()]);
    let e = send_tool(&me)
        .call(&a.to_string())
        .await
        .expect_err("目录不该发");
    assert!(format!("{e:#}").contains("R5"), "{e:#}");

    // 超 25 MiB ⇒ R6（用字面量 26214401 造，不引用 MAX_OUTBOUND_BYTES —— 同源假绿）
    let big = probe_home().join("f-big.bin");
    let fh = std::fs::File::create(&big).unwrap();
    fh.set_len(26_214_401).unwrap();
    drop(fh);
    let mut a = base.clone();
    a["attachments"] = serde_json::json!([big.to_string_lossy()]);
    let e = send_tool(&me)
        .call(&a.to_string())
        .await
        .expect_err("超 25 MiB 不该发");
    assert!(format!("{e:#}").contains("R6"), "{e:#}");

    // 不存在 ⇒ 说「路径不存在」，不是「安全拒绝」
    let missing = probe_home().join("f-nope-xyz.bin");
    let _ = std::fs::remove_file(&missing);
    let mut a = base.clone();
    a["attachments"] = serde_json::json!([missing.to_string_lossy()]);
    let e = send_tool(&me)
        .call(&a.to_string())
        .await
        .expect_err("不存在的文件不该发");
    let m = format!("{e:#}");
    assert!(m.contains("路径不存在"), "{m}");
    assert!(
        !m.contains("命中出站安全规则"),
        "Missing 不是 Rejected（下一步动作不同）：{m}"
    );

    assert_eq!(message_count(&db), 0, "整封拒 —— 一封都没落");
}

#[tokio::test]
async fn send_msg_without_attachments_lands_zero_attachment_rows() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "没附件",
                "expects_reply": false,
                "body": "x",
            }),
        )
        .await,
    );
    let mid = out["message_id"].as_str().expect("要有 message_id");
    assert!(
        att_rows(&db, mid).is_empty(),
        "不给 attachments ⇒ 一行附件都不该有"
    );
    assert_eq!(out["attachments"], serde_json::json!([]), "{out}");
}

#[tokio::test]
async fn send_msg_empty_attachment_path_is_an_error_not_an_absent_attachment() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let e = send_tool(&me)
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "空路径",
                "expects_reply": false,
                "body": "x",
                "attachments": [""],
            })
            .to_string(),
        )
        .await
        .expect_err("空路径该报错");
    let m = format!("{e:#}");
    assert!(m.contains("空路径"), "{m}");
    assert_eq!(message_count(&db), 0, "空路径不是「没附件」—— 整封不发");
}

#[tokio::test]
async fn send_msg_removes_copied_blob_when_post_fails() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let magic = b"ORPHAN-CHECK-f-stage-7c1f2a";
    let src = workspace_file("f-orphan.bin", magic);
    let root = legion_core::paths::Roots::detect().attachments();
    assert_eq!(files_carrying(&root, magic), 0, "开跑前该是 0");

    // 让 post 在事务里失败：把 mail_message 表拿走（post 第一步就要写它）
    db.with(|c| {
        c.execute_batch("DROP TABLE mail_message")?;
        Ok(())
    })
    .unwrap();

    send_tool(&me)
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "post 会失败",
                "expects_reply": false,
                "body": "x",
                "attachments": [src.to_string_lossy()],
            })
            .to_string(),
        )
        .await
        .expect_err("post 失败该报错");

    assert_eq!(
        files_carrying(&root, magic),
        0,
        "post 没落成 ⇒ 本次新拷的 blob 不留孤儿"
    );
}

/// 复核（#1673 comment 25743）第 1 条：**prepare 中途失败的回滚分支**要有覆盖。
///
/// 第 1 条合法（拷进附件根成新 blob）+ 第 2 条是 .ssh 里的文件 ⇒ 第 2 条被 R1 拒、
/// 整封不发、**第 1 条刚拷进去的那个文件要删掉**（不留孤儿）。
///
/// 删掉 `mail_tool.rs` 里那段 `for f in &new_blob_files { remove_file }` 这条就会红。
#[tokio::test]
async fn send_msg_midway_attachment_failure_rolls_back_earlier_copies() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let magic = b"MIDWAY-ROLLBACK-f-stage-9a3b";
    let ok_src = workspace_file("f-midway-ok.bin", magic);
    let bad = dot_dir_file_outside("midway");
    let root = legion_core::paths::Roots::detect().attachments();
    assert_eq!(files_carrying(&root, magic), 0, "开跑前该是 0");

    let e = send_tool(&me)
        .call(
            &serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "第二条过不了守卫",
                "expects_reply": false,
                "body": "x",
                "attachments": [ok_src.to_string_lossy(), bad.to_string_lossy()],
            })
            .to_string(),
        )
        .await
        .expect_err("第二条是点目录 ⇒ 整封不发");
    let m = format!("{e:#}");
    assert!(m.contains("R1"), "要说清命中了哪条规则：{m}");
    assert!(m.contains("整封都没发"), "{m}");
    assert_eq!(message_count(&db), 0, "整封拒 —— 一封都不该落");
    assert_eq!(
        files_carrying(&root, magic),
        0,
        "第一条已经拷进附件根的那个新 blob 要回滚掉（不留孤儿）"
    );
}

/// 复核（#1673 comment 25743）第 2 条：`{path, filename?, mime?}` 对象形态要有人走。
///
/// `filename` 覆写 + `mime` 透传给到 `mail_attachment` 行；同时收**单个对象**
/// （不是数组）—— schema 描述恰好教模型走这条路。
#[tokio::test]
async fn send_msg_attachment_object_form_overrides_filename_and_passes_mime() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    let src = workspace_file("f-obj-src.bin", b"%PDF-1.4 obj-form-payload");

    // ⚠️ 这里**给的是单个对象**，不是数组 —— 跟 `addr_list` 同一条判据：单值也收。
    let out = parse(
        &call(
            &send_tool(&me),
            serde_json::json!({
                "to": ["ade@legion.local"],
                "subject": "对象形态",
                "expects_reply": false,
                "body": "见附件",
                "attachments": {
                    "path": src.to_string_lossy(),
                    "filename": "季度报告.pdf",
                    "mime": "application/pdf",
                },
            }),
        )
        .await,
    );
    let mid = out["message_id"].as_str().expect("要有 message_id");

    let row: (Option<String>, String) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT filename, mime FROM mail_attachment WHERE message_id = ?1",
                [mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        row.0.as_deref(),
        Some("季度报告.pdf"),
        "filename 覆写要落到 mail_attachment.filename"
    );
    assert_eq!(row.1, "application/pdf", "mime 要原样透传");
}

// ─────────────────────── mail_contacts（#1283） ───────────────────────

fn contacts_tool(scope: &LegionScope) -> LegionMailContactsTool {
    LegionMailContactsTool::from_scope(scope).expect("满配 scope 该装得上 mail_contacts")
}

/// ⚠️ 跟其他三个传呼工具同一条：没身份 / 没库 ⇒ 不装。
#[test]
fn mail_contacts_is_conditional_too() {
    let bare = LegionScope::bare(std::env::temp_dir());
    assert!(LegionMailContactsTool::from_scope(&bare).is_none());
    let agent_only = LegionScope::bare(std::env::temp_dir()).with_agent("ade");
    assert!(LegionMailContactsTool::from_scope(&agent_only).is_none());
}

/// ⭐ 名单 = 见过的外部地址（入站发件人）+ 用户打过的标；`未登记` 要显式说出来。
#[tokio::test]
async fn mail_contacts_reports_seen_addresses_and_their_labels() {
    use legion_mail::address::{Address, Channel};
    use legion_mail::post::{post, BodyStorage, Direction, NewMessage, NewRecipient};

    let me = scope("xiaoyue");
    let db = db_of(&me);
    let a = |s: &str| Address::parse(s).expect("测试地址必须合法");

    // 一封外部来信（微信 openid 那种形状）—— 它自己该冒到名单上
    let wx_key = "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat";
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::WEIXIN.to_string()),
        a(wx_key),
        "在吗",
    );
    m.direction = Direction::In;
    m.body_text = Some("在吗".to_string());
    m.body_storage = BodyStorage::Inline;
    m.recipients = vec![NewRecipient::to(a("xiaoyue@legion.local"))];
    post(&db, m).expect("信该能落");

    // 用户打过的标（没来过信也要在名单上）—— 走生产那个入口
    legion_mail::trust::set_label(&db, "laopo@qq.com", "老婆", None).expect("打标");

    let out = parse(&call(&contacts_tool(&me), serde_json::json!({})).await);
    assert_eq!(out["count"], 2, "{out}");
    let items = out["items"].as_array().expect("items 该是数组");
    let wx = items
        .iter()
        .find(|i| i["addr"] == wx_key)
        .expect("微信那个地址该在名单上");
    assert_eq!(wx["state"], "unknown", "没标过 ⇒ 未登记：{out}");
    assert_eq!(wx["received"], 1);
    assert_eq!(wx["sent"], 0);
    assert_eq!(
        wx["channel"], "weixin",
        "通道取入站信那一列，不是 Address::channel() 猜的"
    );
    let lp = items
        .iter()
        .find(|i| i["addr"] == "laopo@qq.com")
        .expect("打过标的那个人该在名单上");
    assert_eq!(lp["state"], "registered");
    assert_eq!(lp["label"], "老婆");

    // ⚠️ 「未登记」必须显式出现在给人看的那段里（它就是这个字段存在的理由）
    let msg = out["message"].as_str().expect("message 该是字符串");
    assert!(msg.contains("未登记"), "未登记要显式说出来：{msg}");
    assert!(
        msg.contains("登记：老婆"),
        "登记过的要显示用户给的名字：{msg}"
    );
    assert!(msg.contains("只标不拦"), "不能让人把登记当白名单：{msg}");

    // 去掉标 ⇒ 那个没来过信的人整行消失（名单 = 见过的地址 ∪ 打过标的人）；
    // 微信那个人还在（信来过是事实，不随标走）。
    legion_mail::trust::clear_label(&db, "laopo@qq.com").expect("去标");
    let after = parse(&call(&contacts_tool(&me), serde_json::json!({})).await);
    let items = after["items"].as_array().expect("items 该是数组");
    assert!(
        items.iter().all(|i| i["addr"] != "laopo@qq.com"),
        "没见过信、又去掉了标 ⇒ 不该还在名单上：{after}"
    );
    assert!(
        items.iter().any(|i| i["addr"] == wx_key),
        "微信那行还在：{after}"
    );

    // 去过标的人也回来过信的话，那一行仍然在、只是回到未登记
    let mut m2 = NewMessage::internal_in(
        Channel::Local(Channel::WEIXIN.to_string()),
        a("laopo@qq.com"),
        "来了",
    );
    m2.direction = Direction::In;
    m2.body_text = Some("来了".to_string());
    m2.body_storage = BodyStorage::Inline;
    m2.recipients = vec![NewRecipient::to(a("xiaoyue@legion.local"))];
    post(&db, m2).expect("信该能落");
    let after2 = parse(&call(&contacts_tool(&me), serde_json::json!({})).await);
    let lp = after2["items"]
        .as_array()
        .expect("items 该是数组")
        .iter()
        .find(|i| i["addr"] == "laopo@qq.com")
        .expect("来过信之后那一行该在");
    assert_eq!(lp["state"], "unknown", "去标之后回到未登记：{after2}");
}

/// ⭐ 只读：名单里没有 `raw` 原文（要原文从 inbox 抄）。
#[tokio::test]
async fn mail_contacts_never_exposes_the_raw_spelling() {
    let me = scope("xiaoyue");
    let db = db_of(&me);
    legion_mail::trust::set_label(&db, "laopo@qq.com", "老婆", None).expect("打标");
    let out = call(&contacts_tool(&me), serde_json::json!({})).await;
    assert!(out.contains("laopo@qq.com"));
    assert!(!out.contains("\"raw\""), "不该带 raw 字段：{out}");
}
