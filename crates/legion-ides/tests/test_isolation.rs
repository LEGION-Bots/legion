//! #697 的闸门：测试的「家」到底是不是**每个测试一份**。
//!
//! # 为什么这条测试必须存在
//!
//! `common::temp_home` 的正确性靠**一个实现前提**：libtest 默认每个测试跑在自己的
//! 线程里，而 `temp_home` 用 `thread_local` 存 `TempDir`。
//!
//! 这个前提**不是类型系统保证的** —— 有人把实现换成「返回一个进程级的固定目录」，
//! 或者换成「每次调都新建」，代码都能编译、大部分测试也都能过。
//! 那时 #697 会**静默复发**：症状是「单跑绿、全量偶尔红」，而且每次红的测试不一样。
//!
//! ⇒ 把「唯一性」和「同一测试内稳定」这两条**直接断言出来**。

mod common;

/// 不同线程必须拿到不同目录 —— 这就是「每个测试一份」的实现机制。
#[test]
fn 不同线程拿到不同的家() {
    let main_thread = common::temp_home("isolation-main-");

    // 子线程里拿一份，然后把路径带回来。
    let other = std::thread::spawn(|| common::temp_home("isolation-other-"))
        .join()
        .expect("子线程挂了");

    assert_ne!(
        main_thread,
        other,
        "两个线程拿到了同一个「家」：{}\n\
         ⇒ `temp_home` 的 thread_local 实现坏了（或被换成了固定目录），\n\
         而这个 binary 里并行的测试会共写一个目录 —— #697 原样复发。",
        main_thread.display()
    );

    // 主线程这一份必须**真的存在**：`agent_for_test` 之类会往里写 memory.db / 日志，
    // 路径存在但目录不存在的话，症状是「建文件失败」，跟隔离问题混在一起。
    assert!(
        main_thread.is_dir(),
        "家不是目录：{}",
        main_thread.display()
    );

    // ⭐ **子线程的那份必须已经被删掉** —— 这是设计的一部分，不是副作用：
    //    「目录生命周期 = 线程生命周期」正是「测试结束就清干净」的实现方式。
    //    实测（2026-11-20）：子线程 join 之后目录已经不在了。
    assert!(
        !other.exists(),
        "子线程退出后它的家还在：{} ⇒ 清理没生效，%TEMP% 会一直堆",
        other.display()
    );
}

/// 同一个线程里多次调用必须拿到**同一个**目录。
///
/// 这不是「顺带」，是**故意的语义**：有些测试写
/// `home: tmp_ws().join(".home"), workspace: tmp_ws()`，
/// 靠的就是「同一个测试里是同一个家」。要是每次调用都新建，
/// 那个测试的 `home` 和 `workspace` 会变成**两棵无关的树**，
/// 而它仍然能跑绿 —— 静默变了语义。
#[test]
fn 同一线程里多次调用是同一个家() {
    let a = common::temp_home("isolation-same-a-");
    let b = common::temp_home("isolation-same-b-");

    assert_eq!(
        a,
        b,
        "同一个线程两次调用拿到了不同的家（{a:?} vs {b:?}）\n\
         ⇒ 那些 `home: tmp_ws().join(\".home\"), workspace: tmp_ws()` 的测试\n\
         会静默变成「两棵无关的树」，而它们照样能跑绿。",
        a = a.display(),
        b = b.display()
    );
}
