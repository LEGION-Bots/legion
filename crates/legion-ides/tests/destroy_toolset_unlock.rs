//! `destroy` 必须同时摘掉 toolsets 表、放掉 memory.redb 锁（#1523 三进）。
//!
//! # 这次要钉死的 bug
//!
//! `IdesAgentHost` 有两张只增不减的表：`agents`（Entry）和 `toolsets`（ToolSet）。
//! 第一版 destroy 只摘 `agents`，漏了 `toolsets` —— 而 toolset 里装着记忆工具的
//! `LegionMemoryView → Arc<dyn Store>`，正是 memory.redb 的文件句柄。
//! 于是「Entry 放掉了、toolset 还攥着锁」⇒ rename 必 `os error 5`。
//!
//! # 判据（能复现，不是假绿）
//!
//! 走**真 host + 真库**：create 后 toolset_of=Some 且库被锁；destroy 后
//! toolset_of=None 且库能独占打开。修复前这两条必红 —— 因为旧 destroy 不碰
//! toolsets 表，锁永远放不掉。

mod common;

use std::sync::Arc;

use common::Recorder;
use ides_core::LlmClient;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::{AgentHost, WorkbenchMount};
use legion_ides::assembly::{assert_memory_db_unlocked, memory_db_path};
use legion_ides::IdesAgentHost;

fn spec_in(dir: &std::path::Path, id: &str) -> AgentSpec {
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: dir.to_path_buf(),
            workspace: dir.join("workspace"),
        },
        dir.join("config.toml"),
        Vec::<WorkbenchMount>::new(),
        Vec::new(),
        None,
    )
}

fn stub_host() -> IdesAgentHost {
    IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn LlmClient>)
    })
    .expect("建 host")
}

#[test]
fn destroy_drops_toolset_and_releases_memory_db_lock() {
    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "holder");
    let db = memory_db_path(dir.path());
    let host = stub_host();

    let handle = host.create(&spec, Recorder::new()).expect("create");
    assert_eq!(handle, "holder");

    // create 后：toolsets 表有这一项。
    assert!(
        host.toolset_of("holder").is_some(),
        "create 必须把 toolset 存进表 —— 否则这条测试没在测真路径"
    );
    // create 后：库文件存在，且被持有的 store 锁着（不是探针自己造的）。
    assert!(db.exists(), "create 应在 home 下开真 memory.redb");
    assert!(
        assert_memory_db_unlocked(dir.path()).is_err(),
        "create 后库应被运行态/store 锁着 —— 否则下面的「放锁」断言没意义"
    );

    // destroy：先摘 agents 表 → shutdown_ref → drop entry → 摘 toolsets 表 → 探测。
    host.destroy(&handle).expect("destroy 应当成功并放掉锁");

    // ① 核心判据：toolsets 表被清空（修复前这一条就会红）。
    assert!(
        host.toolset_of("holder").is_none(),
        "destroy 必须摘掉 toolsets 表那一份 —— 它攥着 store Arc，不摘锁永远放不掉"
    );
    // ② 端到端判据：库能独占打开（等价于真机可以 rename profile 目录）。
    assert!(
        assert_memory_db_unlocked(dir.path()).is_ok(),
        "destroy 后 memory.redb 必须能独占打开 —— 否则真机 rename 照样 os error 5"
    );
}

#[test]
fn destroy_is_idempotent_and_also_clears_residual_toolset() {
    // 真机现场态：Entry 已经不在（被上一次 destroy 摘走），但 toolset 可能残留。
    // 无条件先摘 toolsets 的实现能在这种态下把锁放掉；旧实现会在 `else return Ok`
    // 提前退出、永远碰不到残留 toolset。
    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "residual");
    let host = stub_host();

    let handle = host.create(&spec, Recorder::new()).expect("create");
    host.destroy(&handle).expect("第一次 destroy");
    // 第二次：agents 表已空、toolsets 表也已空 ⇒ 幂等 Ok。
    host.destroy(&handle).expect("重复 destroy 必须幂等 Ok");
    assert!(host.toolset_of("residual").is_none());
    assert!(assert_memory_db_unlocked(dir.path()).is_ok());
}
