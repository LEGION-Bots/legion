//! 「扫目录发现 agent」的行为测试。
//!
//! ## ⚠️ 这个文件本身**就是铁律的验证**
//!
//! AGENTS.md：「平台能力代码绝不能进 `src-tauri`」，判据是 **core 能单跑**。
//! 下面这些测试**不需要 Tauri、不需要窗口、不需要前端** ——
//! `cargo test -p legion-core` 直接过，就证明这条铁律成立。

use legion_core::{AgentProfile, FsProfileStore, ProfileStore};

/// 造一个临时 profiles 根目录，按名字建若干房间
fn root_with(names: &[&str]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("建临时目录");
    for n in names {
        std::fs::create_dir_all(tmp.path().join(n)).expect("建房间");
    }
    tmp
}

#[test]
fn 目录不存在时返回空列表而不是报错() {
    // 第一次跑还没有 profiles 是正常状态 —— 不该当错误
    let tmp = tempfile::tempdir().unwrap();
    let store = FsProfileStore::new(tmp.path().join("还不存在"));
    assert_eq!(store.list().unwrap(), vec![]);
}

#[test]
fn 每个子目录就是一个agent() {
    let tmp = root_with(&["adai", "er", "yue"]);
    let store = FsProfileStore::new(tmp.path());

    let got: Vec<String> = store.list().unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(got, vec!["adai", "er", "yue"]);
}

#[test]
fn 排序稳定不随文件系统变() {
    // 不然 UI 列表会莫名跳动，测试也不稳
    let tmp = root_with(&["zeta", "alpha", "mid"]);
    let store = FsProfileStore::new(tmp.path());
    let ids: Vec<String> = store.list().unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, vec!["alpha", "mid", "zeta"]);
}

#[test]
fn 只认目录不认文件() {
    let tmp = root_with(&["adai"]);
    std::fs::write(tmp.path().join("README.md"), "x").unwrap();
    std::fs::write(tmp.path().join("config.toml"), "x").unwrap();

    let store = FsProfileStore::new(tmp.path());
    let ids: Vec<String> = store.list().unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, vec!["adai"], "散落文件不该被当成 agent");
}

#[test]
fn 隐藏目录不算agent() {
    let tmp = root_with(&["adai", ".git", ".DS_Store"]);
    let store = FsProfileStore::new(tmp.path());
    let ids: Vec<String> = store.list().unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, vec!["adai"]);
}

#[test]
fn id就是目录名_不解析里面的配置() {
    // 煊：「能发现就算胜利，config.toml 解析没啥意义」
    // 往房间里塞一个**格式完全对的** config.toml，也不该影响发现结果
    let tmp = root_with(&["adai"]);
    std::fs::write(
        tmp.path().join("adai/config.toml"),
        "[model]\nname = \"claude\"\n",
    )
    .unwrap();

    let store = FsProfileStore::new(tmp.path());
    let got = store.list().unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "adai");
    assert_eq!(got[0].name, "adai");
    // home 指向那个房间
    assert!(got[0].home.ends_with("adai"));
}

#[test]
fn home指向真实目录() {
    let tmp = root_with(&["adai"]);
    let store = FsProfileStore::new(tmp.path());
    let p: AgentProfile = store.list().unwrap().pop().unwrap();
    assert!(p.home.is_dir(), "home 应该是个真目录：{:?}", p.home);
    assert!(p.home.join("..").canonicalize().unwrap() == tmp.path().canonicalize().unwrap());
}

#[test]
fn get能取到也能取不到() {
    let tmp = root_with(&["adai", "er"]);
    let store = FsProfileStore::new(tmp.path());

    assert_eq!(store.get("er").unwrap().unwrap().id, "er");
    assert!(store.get("不存在").unwrap().is_none());
}

#[test]
#[cfg(unix)]
fn 嵌套目录里的子目录不算agent() {
    // 房间里面再建目录（比如 adai/data）不该被当成新 agent
    let tmp = root_with(&["adai", "adai/data", "er"]);
    let store = FsProfileStore::new(tmp.path());
    let ids: Vec<String> = store.list().unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, vec!["adai", "er"], "只看一层，不递归");
}
