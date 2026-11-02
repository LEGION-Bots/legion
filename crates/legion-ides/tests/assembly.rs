//! 装配链的契约测试。
//!
//! # 这批测试守什么
//!
//! 守的是「legion 侧接 ides-core 的**姿势**对不对」——不是 core 的行为（那是上游的测试）。
//! 一旦上游改接口形状，这里会红；红了说明**契约变了，要重新对齐**，不是「测试过时了」。
//!
//! # 为什么前两个不用真 LLM
//!
//! 装配链不需要「模型会说话」，只需要「类型接得上、hook 装得进」。
//! 用 `FakeLlm` 就能验，不联网、不花钱、跑得快。
//! ⭐ 真 LLM 那条单独放在最后，且有 key 才跑 —— 两件事分开验，坏了能分清是哪层。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 测试用的「家」—— 建一个临时目录（bash 工具需要 cwd 真实存在）。
fn tmp_ws() -> std::path::PathBuf {
    let d = std::env::temp_dir().join("legion-test-workspace");
    std::fs::create_dir_all(&d).ok();
    d
}

use async_trait::async_trait;
use ides_core::hook::Stage;
use ides_core::{FakeLlm, Hook, Memory, TurnCtx};

use legion_ides::{assemble_agent_with_refresh, memory_db_path, open_memory, open_memory_in_ram};

/// 测试用的假 hook：只记「我被调了几次」。
struct CountingHook {
    name: &'static str,
    hits: Arc<AtomicUsize>,
}

#[async_trait]
impl Hook for CountingHook {
    fn name(&self) -> &str {
        self.name
    }

    fn stage(&self) -> Stage {
        Stage::TurnStart
    }

    async fn apply(&self, _ctx: &mut TurnCtx) -> anyhow::Result<()> {
        self.hits.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn fake_llm() -> Arc<FakeLlm> {
    // 空剧本：这批测试不该真的向 LLM 要回复。
    Arc::new(FakeLlm::new(vec![]))
}

#[test]
fn memory_db_path_is_one_per_profile() {
    // 纯函数，不碰磁盘。
    let p = memory_db_path("/home/u/.legion/profiles/alice");
    assert_eq!(
        p,
        std::path::Path::new("/home/u/.legion/profiles/alice/memory.redb")
    );
    // ⚠️ 文件名是契约的一部分：一个 profile 一个库是 redb 文件锁的硬约束，
    //    改了这里等于改了「哪些 agent 能同时跑」。
    assert_eq!(p.file_name().unwrap(), "memory.redb");
}

#[tokio::test]
async fn memory_recall_on_empty_db_is_ok_none() {
    // ⭐ 这条验的是「召回语义」，不是「落盘」⇒ 用内存存储就够。
    //    分开的好处：磁盘那条路径单独由 real_llm_end_to_end_writes_memory 守，
    //    这条不为它付 tempfile 的开销和清理责任。
    let memory = open_memory_in_ram(fake_llm());

    // ② 空库召回 = Ok(None)，**不是 Err**
    //    ⚠️ 这条是语义断言：调用方要能区分「召回空」和「召回失败」。
    let recalled = memory.recall("随便问点什么").await.expect("不该报错");
    assert!(recalled.is_none(), "空库应当返回 None（正常降级）");

    // ③ 常驻注入同理
    let exps = memory.recent_experiences().await.expect("不该报错");
    assert!(exps.is_none(), "空库没有自画像，应当 None");
}

#[tokio::test]
async fn hooks_are_hot_swappable_without_clobbering_memory() {
    // ⭐ 同样只验 hook 装配，不验磁盘 ⇒ 内存存储。
    let memory = open_memory_in_ram(fake_llm());

    let assembled = assemble_agent_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook
    );

    // ① with_memory 装进去的 hook 在
    let names_before = assembled.agent.hooks().names();
    assert!(
        names_before.iter().any(|n| n == "memory-recall"),
        "记忆召回 hook 应当已装上，实际: {names_before:?}"
    );
    assert!(
        names_before.iter().any(|n| n == "memory-record"),
        "记忆记录 hook 应当已装上，实际: {names_before:?}"
    );

    // ② 热拔插：拿到 Arc<Agent> 之后还能加（这是 &self 的意义）
    let hits = Arc::new(AtomicUsize::new(0));
    assembled.agent.hooks().add(Arc::new(CountingHook {
        name: "legion-test-probe",
        hits: hits.clone(),
    }));

    let names_after = assembled.agent.hooks().names();
    assert!(
        names_after.iter().any(|n| n == "legion-test-probe"),
        "自己的 hook 应当加进去了，实际: {names_after:?}"
    );

    // ③ ⭐ 核心断言：加自己的东西**不能**弄掉别人的
    //    这正是 `with_hooks` 从「替换」改成「合并」要解决的那件事。
    for keep in ["memory-recall", "memory-record"] {
        assert!(
            names_after.iter().any(|n| n == keep),
            "加自己的 hook 之后 {keep} 被冲掉了！实际: {names_after:?}"
        );
    }

    // ④ 反向验证：同名才会覆盖（「想接管某个关注点」才用同名）
    let removed = assembled.agent.hooks().add(Arc::new(CountingHook {
        name: "legion-test-probe",
        hits: Arc::new(AtomicUsize::new(0)),
    }));
    assert!(
        removed.is_some(),
        "同名 add 应当把旧的顶回来（返回 Some），否则热替换无法观测"
    );
    assert_eq!(
        assembled.agent.hooks().len(),
        names_after.len(),
        "同名覆盖不该让 hook 总数变多"
    );
}

/// 什么都不做的 `ScopedDeltaSink` —— 这条测试不关心流式。
///
/// ⚠️ 是 `ScopedDeltaSink` 而不是老的 `DeltaSink`：装配层现在装的是
/// `with_scoped_delta_sink`（老接口拿不到归属，用它就得再记一次状态）。
struct NoopDelta;

impl ides_core::agent::ScopedDeltaSink for NoopDelta {
    fn on_content(&self, _turn_id: u64, _iter: usize, _text: &str) {}
}

/// ⭐ **守一个前提，不是守行为**：`Agent::new` 默认装「工具大输出落盘器」。
///
/// # 为什么这条值得单独存在
///
/// legion 的**全部**工具（今天的 `read` / `write` / `bash`，将来的 `fetch`）
/// 都靠 ides-core 的 spill 防爆。而 legion 侧**一行装配代码都没写** ——
/// 这条防线是「升级依赖就自动获得」的。
///
/// ⇒ 它是**隐式契约**：上游哪天把默认值从 `Some(store)` 改成 `None`
/// （比如「落盘该由下游显式开启」这种合理诉求），
/// legion 会**静默失去防护** —— 编译过、测试绿、等到某次 `cat` 了二进制
/// 把请求打爆才发现。
///
/// 这条测试就是那个哨兵：上游改默认值时它会红，
/// 红了的意思是「**现在必须由 legion 自己显式装了**」，不是「测试过时了」。
///
/// # 为什么不断言阈值 / 预览行数
///
/// 那些是**上游的实现选择**（`with_threshold` 明确可调）。
/// 把 32KiB 写进 legion 的测试 = 用我们的测试锁死别人能改的东西。
/// 只锁「有没有」，不锁「多少」。
#[tokio::test]
async fn agent_ships_with_tool_output_spill_enabled() {
    // ① 非流式装配路径
    let memory = open_memory_in_ram(fake_llm());
    let plain = assemble_agent_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook
    );
    assert!(
        plain.agent.tool_output().is_some(),
        "`assemble_agent` 造出来的 agent 没有落盘器！\
         这意味着 legion 的所有工具都没有大输出防爆（#75）—— \
         上游大概改了 `Agent::new` 的默认值，legion 需要自己 `.with_tool_output(Some(..))` 了"
    );

    // ② 流式装配路径（真 host 走这条）—— 两条都得有，
    //    因为它们是两份独立的 builder 链，一条漏了就是「开发环境好好的，
    //    真 host 一跑就爆」。
    let memory = open_memory_in_ram(fake_llm());
    let streaming = legion_ides::assemble_streaming_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(NoopDelta),
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook
    );
    assert!(
        streaming.agent.tool_output().is_some(),
        "`assemble_streaming`（真 host 走的路）没有落盘器！\
         非流式那条有、这条没有 = 测试环境验不出、生产一跑就爆"
    );
}

#[tokio::test]
async fn real_llm_end_to_end_writes_memory() {
    // ⚠️ 没凭据就跳过，**不 fail** —— 这条验的是外部服务，不该卡住本地开发。
    //
    // ⚠️ 必须**先问 FakeAccount**（它才会加载 `.env`），不能先读 env 再构造 ——
    //    见 `tests/host.rs` 里那段说明（2026-10-24 实测踩到）。
    use legion_core::CredentialSource;
    let account = legion_ides::FakeAccount::new();
    let creds = match account.llm_credentials() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("⏭  跳过：{e}（这条要真 LLM）");
            return;
        }
    };
    let (api_key, base_url) = (creds.api_key, creds.base_url);
    let model = std::env::var("IDES_MODEL").unwrap_or_else(|_| "deepseek-chat".into());

    let chat = Arc::new(
        ides_llm_chat::ChatClient::with_endpoint(
            &api_key,
            &base_url,
            ides_llm_chat::ChatConfig::new(&model),
        )
        .expect("建 ChatClient 失败"),
    );

    let dir = tempfile::tempdir().unwrap();
    let db = memory_db_path(dir.path());
    let memory = open_memory(&db, chat.clone()).unwrap();
    let assembled = assemble_agent_with_refresh(
        chat,
        "你是一个简洁的助手。",
        memory.clone(),
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook
    );
    let rt = legion_ides::spawn_runtime(&assembled);

    // 灌一句「值得被记住」的话
    rt.submit(ides_core::Input::user("我叫煊，最近在做 legion 这个项目。"));
    // ⚠️ 生成是流式的，得等；这里用固定等待，不稳但够用（真要精确等见 gnm_demo 的轮询法）
    tokio::time::sleep(std::time::Duration::from_secs(12)).await;

    // 关键断言：库里真的落了东西。
    //
    // ⚠️⚠️ 这里**不能** `RedbStore::open(&db)` 重开一次来读 ——
    //    redb 有文件锁，`memory` 还活着时再开同一路径会
    //    `Database already open. Cannot acquire lock.`
    //    （2026-10-24 我写第一版时就这么错了，而 gnm_demo 的注释里早写着这条）
    //    ⇒ 要用**同一个句柄**查，也就是走 `Memory` 自己的接口。
    //
    // ⭐ 两条路一起看，因为它们对应记忆的两个层次：
    //    `recent_turns` = raw（短期窗口，刚聊完就在）
    //    `overview`     = REM（长期，后台提炼后才有）
    //    只查 REM 会误判「没落盘」（提炼是异步的）；只查 raw 会漏掉已提炼的部分。
    let turns = memory.recent_turns().await.expect("读 raw 失败");
    let ov = memory.overview(1).await.expect("读 overview 失败");
    eprintln!(
        "📊 落盘: raw_turns={}, rem_recent={}",
        turns.len(),
        ov.recent.len()
    );

    assert!(
        !turns.is_empty() || !ov.recent.is_empty(),
        "聊完之后库里应当有东西（raw={}, rem={}）",
        turns.len(),
        ov.recent.len()
    );
}

/// ⭐ **哨兵：两条装配路径都装了感知 hook**（issue #145）。
///
/// # 为什么这条值得单独存在
///
/// `assemble_agent` 和 `assemble_streaming` 是**两份独立的 builder 链**
/// （真 host 走后者）。历史教训出现过三次同一个病：
/// **「用哪条路径建 agent，悄悄决定它有什么能力」** ——
/// tools、chat_log 都踩过，这里是第三个。
///
/// ⇒ 只装一条 = 开发环境好好的、生产一跑就瞎。
///
/// ⚠️ 这条红了的意思是「**两条路径漏了一条**」，不是「测试过时了」。
#[tokio::test]
async fn both_assembly_paths_install_the_sensing_hook() {
    // ① 非流式
    let memory = open_memory_in_ram(fake_llm());
    let plain = assemble_agent_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook
    );
    let names = plain.agent.hooks().names();
    assert!(
        names.iter().any(|n| n == "sensing"),
        "`assemble_agent` 造出来的 agent 没装感知 hook（实际有：{names:?}）"
    );

    // ② 流式（真 host 走这条）
    let memory = open_memory_in_ram(fake_llm());
    let streaming = legion_ides::assemble_streaming_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(NoopDelta),
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook
    );
    let names = streaming.agent.hooks().names();
    assert!(
        names.iter().any(|n| n == "sensing"),
        "`assemble_streaming`（真 host 走的路）没装感知 hook（实际有：{names:?}）——\
         非流式那条有、这条没有 = 测试环境验不出、真跑就瞎"
    );
}
