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

/// 测试用的「家」—— **每个测试一份**（#697），跑完自动删。
///
/// 实现从「`temp_dir().join(固定名)`」换成了 [`common::temp_home`]：
/// 固定名会让同一个 binary 里并行的测试**共写一个目录**。
fn tmp_ws() -> std::path::PathBuf {
    common::temp_home("assembly-ws-")
}

use async_trait::async_trait;
use ides_core::hook::Stage;
use ides_core::{FakeLlm, Hook, Memory, TurnCtx};

mod common;

use common::{agent_for_test, streaming_agent_for_test};
use legion_ides::{memory_db_path, open_memory, open_memory_in_ram};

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

    let assembled = agent_for_test(fake_llm(), "测试用 system prompt", memory, tmp_ws()).build();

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
    let plain = agent_for_test(fake_llm(), "测试用 system prompt", memory, tmp_ws()).build();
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
    let streaming = streaming_agent_for_test(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(NoopDelta),
        tmp_ws(),
    )
    .build();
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
    // ⚠️ 改成从 `providers.toml` 读之后，`.env` 的加载归 `main.rs`，
    //    这里直接问凭据源即可（它就是「此刻能用哪组凭据」的唯一答案）。
    //    见 `tests/host.rs` 里那段说明（2026-10-24 实测踩到）。
    use legion_core::CredentialSource;
    let account = legion_ides::ProvidersCredentials::from_env();
    let creds = match account.llm_credentials() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("⏭  跳过：{e}（这条要真 LLM）");
            return;
        }
    };
    let (api_key, base_url) = (creds.api_key, creds.base_url);
    // ⚠️ `IDES_MODEL` 已退役（#487）—— 模型改由 providers/gents 配置决定。
    //    这条 e2e 只是「能不能真的跑通」，给个保守的默认即可。
    let model = std::env::var("LEGION_E2E_MODEL").unwrap_or_else(|_| "deepseek-flash".into());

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
    let assembled = agent_for_test(chat, "你是一个简洁的助手。", memory.clone(), tmp_ws()).build();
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
    let plain = agent_for_test(fake_llm(), "测试用 system prompt", memory, tmp_ws()).build();
    let names = plain.agent.hooks().names();
    assert!(
        names.iter().any(|n| n == "sensing"),
        "`assemble_agent` 造出来的 agent 没装感知 hook（实际有：{names:?}）"
    );

    // ② 流式（真 host 走这条）
    let memory = open_memory_in_ram(fake_llm());
    let streaming = streaming_agent_for_test(
        fake_llm(),
        "测试用 system prompt",
        memory,
        Arc::new(NoopDelta),
        tmp_ws(),
    )
    .build();
    let names = streaming.agent.hooks().names();
    assert!(
        names.iter().any(|n| n == "sensing"),
        "`assemble_streaming`（真 host 走的路）没装感知 hook（实际有：{names:?}）——\
         非流式那条有、这条没有 = 测试环境验不出、真跑就瞎"
    );
}

// ============================================================================
// ⭐ issue #222 第 1 步：身份不再依赖落盘
// ============================================================================

/// **`chat_log == None` 时，装配仍然知道「我是谁」，且能正常产出 agent。**
///
/// # 这条守的是什么
///
/// 修之前：`agent_id` 是从 `ChatLogTarget` 借的
/// （`match chat_log { Some(t) => scope.with_agent(t.agent_id), None => scope }`）
/// ⇒ **`chat_log == None` ⇒ 没有身份** ⇒ `legion_browser` 退回临时 profile
/// （用户莫名其妙要重扫一次码）。
///
/// 生产路径**真的会** `None`：`agent_cmds.rs:290` 持久化层起不来时就走那条。
///
/// # ⚠️ 这条证明什么、不证明什么
///
/// - ✅ 证明：`chat_log == None` + 有身份 ⇒ 装配不 panic、agent 正常产出，
///   且**身份到达了 scope**（末尾那条 `assert_eq!` 是核心断言）
/// - ❌ 不证明：身份到达了**具体的工具**（`Arc<dyn Tool>` downcast 不了，
///   `Tool::call()` 也没有上下文 ⇒ 这个缺口记在 #222）
///
/// 下一节的 `identity_reaches_scope` 守 `LegionScope` 那一层的语义。
#[test]
fn assembles_with_identity_and_without_chat_log() {
    let identity = legion_core::domain::AgentIdentity {
        id: "身份测试".to_string(),
        home: tmp_ws().join(".home"),
        workspace: tmp_ws(),
    };

    // ⚠️ 不传 chat_log（就是那条会丢身份的路径）
    let assembled = agent_for_test(
        fake_llm(),
        "测试用 system prompt",
        open_memory_in_ram(fake_llm()),
        tmp_ws(),
    )
    .identity(identity)
    .build();

    assert!(
        assembled.agent.tool_output().is_some(),
        "无 chat_log 时装配应当正常产出 agent"
    );

    // ⭐ **核心断言**：身份仍然到达了 scope（`legion_browser` 问「我是谁」就靠它）
    //
    // ⚠️ 这条是**真正抓 bug** 的那条：
    //    把 `assembly.rs` 里的 `.with_agent(agent.id.clone())` 删掉 ⇒ 这里变 `None` ⇒ 红。
    assert_eq!(
        assembled.scope.agent_id(),
        Some("身份测试"),
        "chat_log == None 时身份也必须到得了 scope —— \
         否则 legion_browser 会静默退回临时 profile（用户要重扫一次码）"
    );
}

/// **身份从参数进 `scope`，不再从 `chat_log` 借。**
///
/// # 这条守的是「到达」那一段
///
/// `assembly.rs` 里现在是：
///
/// ```ignore
/// LegionScope::bare(agent.workspace.clone())
///     .audit(...)
///     .with_agent(agent.id.clone())      // ← 从参数，不从 chat_log
/// ```
///
/// 这里验的是**下半段**：`with_agent` 之后 `agent_id()` 确实拿得到
/// （`legion_browser` 构造时问「我是谁」就靠它）。
///
/// ⚠️ 上半段（`assemble_*` 把 `agent.id` 传进 `with_agent`）由
/// `assembles_with_identity_and_without_chat_log` 间接覆盖 ——
/// 真正端到端验需要能读到 toolset 里 browser tool 绑的 profile，
/// 而 `Tool::call()` 没有上下文、`Arc<dyn Tool>` 也无法 downcast。
/// **这个缺口记在 #222。**
#[test]
fn identity_reaches_scope() {
    let scope = legion_ides::scope::LegionScope::bare(tmp_ws()).with_agent("t1");
    assert_eq!(
        scope.agent_id(),
        Some("t1"),
        "`with_agent` 之后 scope 必须知道「我是谁」（legion_browser 的 profile 就靠它）"
    );

    // 反证：没调 with_agent 的 scope 确实没有身份（guest 路径还在）
    let bare = legion_ides::scope::LegionScope::bare(tmp_ws());
    assert!(
        bare.agent_id().is_none(),
        "bare 的 scope 不该凭空有身份（那会让测试互相踩 profile 锁）"
    );
}

// ══════════════════════════════════════════════════════════════
//  git 签名邮箱：装配链最后一公里（2026-11-25）
// ══════════════════════════════════════════════════════════════
//
// ## 为什么这一条必须走**完整装配链**
//
// `BashTool::new(scope).with_git_email(x)` 那两条测试（`tests/fs_tools.rs`）
// 证明的是「工具拿到值会用它」—— 它们**绕过了装配层**。
//
// 于是装配层断线时它们照样全绿：
//
// ```
// AssembleOpts { git_email: Some(..) }   ← 字段在
//   → scope 没装（断线）                  ← 没人报错
//   → 生产路径所有提交回落 @legion.local  ← Gitea 未关联
// ```
//
// ⇒ 这正是「能力存在 ≠ 能力可见」：字段在，没接线。只有真调一次
//   装配产出的那个 `bash` 工具，才能看见「值到底走到子进程没有」。
//
// ⚠️ 为什么这里能端到端、而 `identity_reaches_scope` 那段注释说不能：
//    那边要验的是 `legion_browser` 绑的 profile（`Arc<dyn Tool>` 无法
//    downcast）；这里只调 `Tool::call`，**不需要 downcast** —— 判据是
//    子进程的 stdout，不是对象内部字段。

/// ⭐⭐ **装配链把凭据归属交给 `bash` 工具**（#848）。
///
/// 跟下面那条 `git_email` 同形状、同一个坑：四段
/// （`AssembleOpts → LegionScope → scoped_tools_for → BashTool`）
/// 断任何一段都不报错，只会静默退回「没配」。
///
/// ⚠️ 这里的后果比邮箱那条更重：
///
/// | 丢了 | 后果 | 可见吗 |
/// |---|---|---|
/// | `git_email` | 提交显示未关联 | 网页上看得出 |
/// | `git_username` | 半配 ⇒ 一条都不注 ⇒ **静默借人凭据** | ❌ 只看 commit author 看不出 |
/// | **`git_remote_base`** | **拼不出 host 段 ⇒ 静默借人凭据** | ❌ **看不见** |
///
/// ⚠️ 这张表原先写「`git_username` 丢了 ⇒ push 当场红、看得见」——
/// 那是被否掉的初版方案（注假名让 push 红）。现行是**不配齐就一条都不注**，
/// 两个字段丢了的后果**完全一样**，都是静默借人 + 一条 warning。
/// ⇒ 于是这个判据的价值也变了：它守的不是「看得见」，是**别静默借人**。
#[tokio::test]
async fn 装配链把凭据归属交给_bash_工具() {
    let base = "http://192.168.0.16:3000";
    let assembled = agent_for_test(
        fake_llm(),
        "测试用 system prompt",
        open_memory_in_ram(fake_llm()),
        tmp_ws(),
    )
    .with_git_credential("tckm.paxc", base)
    .build();

    let bash = assembled
        .toolset
        .get("bash")
        .expect("装配出来的 toolset 里该有 bash 工具");

    let raw = bash
        .call(
            &serde_json::json!({
                "command": format!("git config --get \"credential.{base}.username\"")
            })
            .to_string(),
        )
        .await
        .expect("bash 该能跑 git config");
    let out: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({ "raw": raw }));

    assert_eq!(
        out["exitCode"], 0,
        "⚠️ 装配链断了：`AssembleOpts.git_username` 有这个值，但没走到 bash 的子进程 —— {out}\n\
         查这四段：AssembleOpts → LegionScope → scoped_tools_for → BashTool"
    );
    assert_eq!(
        out["stdout"].as_str().unwrap_or("").trim(),
        "tckm.paxc",
        "⚠️ 子进程里的 username 不是配的那个 —— {out}"
    );
}

#[tokio::test]
async fn 装配链把_git_email_交给_bash_工具() {
    let assembled = agent_for_test(
        fake_llm(),
        "测试用 system prompt",
        open_memory_in_ram(fake_llm()),
        tmp_ws(),
    )
    .with_git_email("tckm_paxc@configured.test")
    .build();

    let bash = assembled
        .toolset
        .get("bash")
        .expect("装配出来的 toolset 里该有 bash 工具");

    let raw = bash
        .call(&serde_json::json!({ "command": "git var GIT_AUTHOR_IDENT" }).to_string())
        .await
        .expect("bash 该能跑 git var");
    let out: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({ "raw": raw }));

    let stdout = out["stdout"].as_str().unwrap_or("");
    assert!(
        stdout.contains("test-agent <tckm_paxc@configured.test>"),
        "⚠️ 装配链断了：`AssembleOpts.git_email` 有这个值，但没走到 bash 的子进程 —— {stdout:?}\n\
         该看到 `test-agent <tckm_paxc@configured.test>`。\n\
         查这四段：AssembleOpts → LegionScope → scoped_tools_for → BashTool"
    );
    assert!(
        !stdout.contains("@legion.local"),
        "⚠️ 配了 git_email 却还是注入了 @legion.local（Gitea 上未关联）—— {stdout:?}"
    );
}

// ============================================================================
// ⭐ Phase1·Step4：切换闸门 —— toolset 只注册新 browser，不注册老 browser
// ============================================================================

/// **切换判据**：老 `legion_browser` 必须从 toolset 摘除，新 `legion_browser_ex` 必须在。
///
/// # 为什么这条会红（反向验证）
/// 切换前 tools.rs 同时 `set.add` 了老 tool 和新 tool ⇒ 第一条断言红。
/// 摘掉老 tool 那行 `set.add` 后转绿。两名不同（`browser_tools::NAME` =
/// `legion_browser` / `browser_tools_ex::NAME` = `legion_browser_ex`），
/// 所以 `.get(name)` 精确匹配，不会误判。
///
/// # 守的是什么
/// agent 工具面只剩新地基的 browser tool；老 tool 的执行体/模块原地冻结不删
/// （还被 reclaim / quit_guard / show_external 依赖），只是不再注册给 agent。
#[test]
fn toolset_只注册新_browser_不注册老_browser() {
    let assembled = agent_for_test(
        fake_llm(),
        "测试用 system prompt",
        open_memory_in_ram(fake_llm()),
        tmp_ws(),
    )
    .build();

    assert!(
        assembled
            .toolset
            .get(legion_core::domain::browser_tools::NAME)
            .is_none(),
        "⚠️ 老 `legion_browser` 还在 toolset 里 —— Phase1·Step4 切换没生效（tools.rs 老 set.add 没摘）"
    );
    assert!(
        assembled
            .toolset
            .get(legion_core::domain::browser_tools_ex::NAME)
            .is_some(),
        "⚠️ 新 `legion_browser_ex` 不在 toolset 里 —— 摘老 tool 时把新 tool 也误伤了"
    );
}
