//! 「泵投什么」这条判据，**只许有一个真相源**。
//!
//! # 为什么需要这条测试
//!
//! 泵只投「要回答的（`reply`）」且「串还开着的（`open`）」信 —— 这条判据落在
//! **两处 SQL** 里（`read::pending_at` 打包 + `deliver::who_has_mail` 问库谁有信）。
//!
//! 一开始这两处都写的是字面量 `m.disposition = 'reply'` / `t.state = 'open'`。
//! 问题不是「现在错了」，是**错了不会有任何症状**：
//!
//! | 改动 | 症状 |
//! |---|---|
//! | 有人把 `as_str()` 的 `"reply"` 改掉 | 两处 SQL 还写着 `'reply'`，泵停投 —— 这个能被行为测试抓到 |
//! | 有人只改了其中一处 SQL | 另一处还写着字面量，行为**刚好不变**（值相同） |
//!
//! 第二种就是本文守的东西：**行为测试抓不到它**，因为行为没变。
//! 它唯一的表现是「同一判据又有两处真相了」，等第三次修改时才炸。
//!
//! ⇒ 只能读源码守。这也是仓库里 `lint_tempdir` 那条全树闸门的同一个思路。
//!
//! # 为什么是 `read.rs` / `deliver.rs` 而不是整个 src
//!
//! `post.rs` 里 `Disposition::as_str()` 本来就要写 `"reply"` —— 那是**定义**，
//! 不是重复。查整个 src 会把定义一起打掉。

use std::path::PathBuf;

fn src(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}：{e}", p.display()))
}

/// 两处投递 SQL 里不许再出现唤醒判据的字面量。
#[test]
fn 投递_sql_里不许出现唤醒判据的字面量() {
    // 注意：`r.state = 'queued'` 是**投递状态**，不是唤醒判据，所以不查它。
    let forbidden = [
        (
            "disposition = '",
            "改用 `crate::post::Disposition::Reply.as_str()`",
        ),
        ("state = 'open'", "改用 `crate::post::THREAD_OPEN`"),
    ];

    for file in ["read.rs", "deliver.rs"] {
        let s = src(file);
        for (bad, fix) in forbidden {
            assert!(
                !s.contains(bad),
                "src/{file} 里出现了字面量 `{bad}` —— {fix}。\n\
                 两处 SQL（read::pending_at / deliver::who_has_mail）必须共用同一个值，\n\
                 各写一份字面量就是四处真相：改一处不改其余三处，测试全绿、行为全变。"
            );
        }
    }
}

/// 常量与枚举本身必须是那对值 —— 否则上面的 grep 只是「大家一致地错」。
///
/// ⚠️ 这条**不验**「值是不是对的」，只验「两处用的是同一个」。
/// 值对不对由行为测试守（`disposition.rs` 的泵入口测试）。
#[test]
fn 常量与_as_str_互相对得上() {
    use legion_mail::post::{Disposition, THREAD_CLOSED, THREAD_OPEN};

    assert_eq!(Disposition::Reply.as_str(), "reply");
    assert!(Disposition::Reply.wakes_recipient());
    // 另外三个都不唤醒 —— 少一个就会有人以为「over 也回个话吧」
    assert!(!Disposition::Ack.wakes_recipient());
    assert!(!Disposition::Over.wakes_recipient());
    assert!(!Disposition::Out.wakes_recipient());

    assert_eq!(THREAD_OPEN, "open");
    assert_eq!(THREAD_CLOSED, "closed");
    assert_ne!(
        THREAD_OPEN, THREAD_CLOSED,
        "两个状态写成同一个值 ⇒ 串一关就再也投不出去（或者永远关不上）"
    );
}
