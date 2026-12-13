//! `assert_memory_db_unlocked` 的正负对照（#1523 返工）。
//!
//! 判据来自 redb 的底层文件锁独占性（ides-gnm `redb_is_exclusive_per_path`）：
//! 同一路径第二把 open 必 Err。这里验的是我们在那个机制之上封装的探测器
//! 「能不能正确区分锁已放 / 未放」，不是重测 redb 本身。

use ides_core::gnm::RedbStore;
use legion_ides::assembly::{assert_memory_db_unlocked, memory_db_path};
use tempfile::TempDir;

#[test]
fn probe_ok_when_no_db_file_and_creates_nothing() {
    // 从没预热过：profile 目录里没有 memory.redb ⇒ Ok，且绝不凭空造一个。
    let tmp = TempDir::new().unwrap();
    let profile = tmp.path().join("never_prewarmed");
    std::fs::create_dir_all(&profile).unwrap();
    let db = memory_db_path(&profile);
    assert!(!db.exists());

    assert!(assert_memory_db_unlocked(&profile).is_ok());
    assert!(
        !db.exists(),
        "探测不该创建库文件 —— 从没预热过的 agent 删除是正常路径"
    );
}

#[test]
fn probe_ok_when_lock_released_and_probe_does_not_hold_lock() {
    // 正：库存在但没人持有句柄 ⇒ Ok。
    // 而且探测完探针必须已 drop —— 紧接着再 open 一次（模拟 rename）要能成功，
    // 否则就是「探针自己又占住锁」的静默假通过。
    let tmp = TempDir::new().unwrap();
    let profile = tmp.path().join("released");
    std::fs::create_dir_all(&profile).unwrap();
    let db = memory_db_path(&profile);

    // 造一个真实库，随即 drop ⇒ 锁释放。
    let first = RedbStore::open_without_maintenance(&db).unwrap();
    drop(first);

    assert!(assert_memory_db_unlocked(&profile).is_ok());

    // 探针若还攥着锁，这一次 open 会 Err ⇒ 证明探针即开即 drop。
    let after = RedbStore::open_without_maintenance(&db);
    assert!(
        after.is_ok(),
        "探测后必须还能独占打开 —— 探针自己不能占着锁，否则 rename 照样失败"
    );
    drop(after.unwrap());
}

#[test]
fn probe_err_when_lock_still_held_then_ok_after_drop() {
    // 负：库被一个活句柄占着 ⇒ 探测必须 Err（这是这次修复的核心判据）。
    let tmp = TempDir::new().unwrap();
    let profile = tmp.path().join("held");
    std::fs::create_dir_all(&profile).unwrap();
    let db = memory_db_path(&profile);

    let holder = RedbStore::open_without_maintenance(&db).unwrap();

    let err = assert_memory_db_unlocked(&profile).unwrap_err();
    assert!(
        err.contains("仍被占用") || err.contains("lock") || err.contains("already open"),
        "锁未释放时必须明确报错、且错误信息能定位：{err}"
    );

    // drop 持有者后再探 ⇒ Ok，证明不是假阳性（不是「探测永远报 Err」）。
    drop(holder);
    assert!(assert_memory_db_unlocked(&profile).is_ok());
}
