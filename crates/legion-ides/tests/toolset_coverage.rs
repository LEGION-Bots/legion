//! **声明 ↔ 执行体 的对账** —— 守住 issue #105 / #113 那个病。
//!
//! # 这个病长什么样
//!
//! `PlatformToolset` 里有声明（名字 + description + schema），
//! 但 `legion_toolset()` 里没 `set.add` ⇒ **agent 看得到说明书、调就失败**
//! （`unknown tool`）。
//!
//! ⚠️ **它特别难发现**，因为：
//!
//! | 检法 | 能不能发现 |
//! |---|---|
//! | 编译 | ❌ 两处都在，都能编过 |
//! | 单测每个工具 | ❌ 每个执行体自己工作良好 |
//! | 前端工具列表 | ❌ 列表读的是**声明**，`legion_account` 会正常显示 |
//! | ⭐ **只有「声明集 vs 执行集」对账** | ✅ |
//!
//! ⇒ 所以这条测试不是「再多一条覆盖率」，它是**唯一能挡住这个病的形状**。
//! 历史依据：`legion_account` / `legion_show` 从 2026-10-16 声明到 10-28
//! 一直没执行体，中间过了一打 PR、全绿。
//!
//! # ⚠️ 豁免清单**已经全部清零**（2026-12-03 阶段三）
//!
//! ## 这里曾经有一条 `DEFERRED_PREFIX = "legion_todo_"` + `DEFERRED_COUNT = 9`
//!
//! todo 那 9 条从 2026-10-21 声明起，一直到 2026-12-03 都**没有执行体**，
//! 靠这条豁免蒙着 —— 那段时间 agent 手里根本没有这些工具
//! （界面上有、对话里没有），而所有测试是绿的。
//!
//! 两个阶段把它拆了：
//!
//! | 阶段 | 接了什么 | `DEFERRED_COUNT` |
//! |---|---|---|
//! | 一（#1352） | `delete`（软闸唯一的可验证入口） | 9 → 8 |
//! | 二（#1353） | —（收掉 `update` 旁边两条旁路，工具数不变） | 8 |
//! | 三（本单） | 其余 8 条 | 8 → **0** |
//!
//! ## ⚠️ 现在不许再有豁免
//!
//! 机制整个删掉了（不是改成 0）：**没有前缀、没有数量**，`every_declared_tool_has_an_executor`
//! 一条都不放行。以后想「先声明、回头实现」，唯一的合法做法是
//! **先别声明** —— 声明了不实现，agent 会拿到一份调不通的说明书，
//! 那是比"没有这个能力"坏得多的一种状态。
//!
//! ## 顺带订正一段旧注释
//!
//! 旧注释把「暂不接入」的依据写成「`docs/business.md`：搞定聊天和基础工具之前不接 todo」。
//! 实测：`docs/business.md`（427 行）**全文搜不到 todo**，全仓搜那句中文
//! 也只有本文件自己 —— 那是一条**自引用**的依据，不是可查的出处。
//! 真正可查的是 `docs/design/feature/todo-tool/v1-tool-interface.html`（设计）
//! 与煊 2026-12-03 拍的四阶段路线。

use std::collections::BTreeSet;

use legion_core::PlatformToolset;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};

mod common;

fn declared() -> BTreeSet<String> {
    PlatformToolset::legion_default()
        .tools()
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

/// ⭐ 造一个「满配」的 scope —— **带上 MCP 能力**。
///
/// ## ⚠️ 为什么不能只用 `bare`
///
/// `legion_mcp`（#175）是**条件性工具**：它要 registry + manager + dir
/// 才装得上（没有这三样，装一个调不通的空壳比不装更糟）。
///
/// 用 bare scope 验「声明都有执行体」的话，它必然缺 —— 然后就会有人想给
/// 它开一条豁免蒙过去。**那是掩盖，不是解决**（而且 2026-12-03 起
/// 豁免机制已经整个删掉了，想蒙也蒙不了）。
///
/// 正解：**给一个能力齐备的 scope**，让它真的有执行体。
/// 条件性本身另有一条测试（`legion_mcp_needs_mcp_access`）专门验。
fn full_scope(home: &std::path::Path) -> LegionScope {
    use std::sync::{Arc, Mutex};
    // ⚠️ **要给 db**（2026-11-25 加的，传呼中心 #817）。
    //
    // `send_msg` / `inbox` 跟 `legion_mcp` 一样是**条件性工具**：没身份或者
    // 没库就不装（装上去 agent 会调，然后拿到「发不了」—— 它以为工具坏了）。
    //
    // 这里跟当年加 MCP 能力是同一条判据：**给一个能力齐备的 scope**，
    // 让它真的有执行体 —— 不是开豁免蒙过去。
    // 条件性本身另有测试（`mail_tools_need_identity_and_db`）专门验。
    //
    // ⚠️ 内存库、不跑迁移：这条测试验的是「声明 ↔ 执行体对账」，
    //    不是「能不能真发信」。碰磁盘会让它变慢、CI 上还可能撞锁。
    let db = Arc::new(legion_core::db::Db::open_in_memory().expect("内存库都开不起来"));
    LegionScope::with_audit(home, db, "__probe__").with_mcp(
        Arc::new(Mutex::new(legion_ides::mcp_registry::McpRegistry::new())),
        Arc::new(Mutex::new(legion_core::McpManager::new())),
        home.join("mcp"),
    )
}

/// 一个**内存**记忆视图 —— 只为让记忆三件套有执行体。
///
/// ⚠️ 用 `InMemoryStore` 而不是真 redb：这条测试验的是「声明 ↔ 执行体对账」，
/// 不是「记忆能不能存」。碰磁盘会让它变慢、且在 CI 上可能撞锁。
fn probe_memory() -> legion_ides::memory_view::LegionMemoryView {
    let store: std::sync::Arc<dyn ides_core::gnm::Store> =
        std::sync::Arc::new(ides_core::gnm::InMemoryStore::new());
    legion_ides::memory_view::LegionMemoryView::new(store)
}

/// 一个**内存里的**联网开关运行时 —— 只为让 `legion-websearch` 有执行体。
///
/// ⚠️ 数据根指向这个测试自己的临时 home（`common::temp_home`）——
/// 别让它读到真实的 `~/.legion/preferences.json`（那是隔离之外的盘）。
fn probe_websearch(
    home: &std::path::Path,
) -> std::sync::Arc<legion_ides::websearch_tool::WebSearchRuntime> {
    std::sync::Arc::new(legion_ides::websearch_tool::WebSearchRuntime::new(
        home,
        Some("__probe__".into()),
    ))
}

/// 同上的调研版（#867）—— 形状完全同构，只是另一个 runtime。
fn probe_datapro(
    home: &std::path::Path,
) -> std::sync::Arc<legion_ides::datapro_tool::DataproRuntime> {
    std::sync::Arc::new(legion_ides::datapro_tool::DataproRuntime::new(
        home,
        Some("__probe__".into()),
    ))
}

/// 媒体的探针运行时（#1490）—— 三个工具共用它。
///
/// ⚠️ 数据根同样指这个测试自己的临时 home —— 别读到真实的 `~/.legion`。
fn probe_media(home: &std::path::Path) -> std::sync::Arc<legion_ides::media_common::MediaRuntime> {
    std::sync::Arc::new(legion_ides::media_common::MediaRuntime::new(
        home,
        Some("__probe__".into()),
    ))
}

/// 一个**内存里的** agent 管理替身 —— 只为让 `legion_agent_*` 四条有执行体。
///
/// ⚠️ 方法一律不真干活（`list` 给空数组，写操作报「替身不干活」）——
/// 这条测试验的是「声明 ↔ 执行体对账」，不是「能不能真建人」。
/// 真链路的验证在 `legion-ides/src/agent_tool.rs` 的单元测试 + 壳里。
struct ProbeAgentAdmin;

impl legion_core::ports::AgentAdmin for ProbeAgentAdmin {
    fn list(&self) -> Result<Vec<legion_core::AgentProfile>, String> {
        Ok(vec![])
    }
    fn create(
        &self,
        _draft: legion_core::ports::AgentDraft,
    ) -> Result<legion_core::AgentProfile, String> {
        Err("探针不真建".to_string())
    }
    fn update(
        &self,
        _id: &str,
        _patch: legion_core::ports::AgentPatch,
    ) -> Result<legion_core::AgentProfile, String> {
        Err("探针不真改".to_string())
    }
    fn delete(&self, _id: &str) -> Result<legion_core::ports::AgentRemoval, String> {
        Err("探针不真删".to_string())
    }
}

fn executors() -> BTreeSet<String> {
    // ⚠️ **每个测试一份**（#697）—— 原来是固定名 `legion-toolset-coverage-probe`
    let home = common::temp_home("legion-toolset-probe-");
    legion_toolset(
        ToolDeps::new(full_scope(&home))
            .with_memory(probe_memory())
            // ⚠️ 联网搜索（#855）也是条件性的：没给「开关运行时」就不装。
            //    这里给一份（临时目录当数据根）⇒ 它的执行体在 `/v1/` 里对得上账。
            .with_websearch(probe_websearch(&home))
            // ⚠️ 专业数据集（#867）同理 —— 两份 runtime **必须都装**，
            //    否则 `every_declared_tool_has_an_executor` 会因为
            //    「legion-datapro 有声明没执行体」而红。
            .with_datapro(probe_datapro(&home))
            // ⚠️ 媒体三件套（#1490）：一个 runtime 装出三个工具，
            //    不给它的话 `every_declared_tool_has_an_executor` 会红三条。
            .with_media(probe_media(&home))
            // ⚠️ agent 管理（2026-12-07）也是条件性的：没给 admin 就不装。
            //    这里给一份替身 ⇒ 那四条的执行体在 `/v1/` 里对得上账。
            .with_agent_admin(std::sync::Arc::new(ProbeAgentAdmin)),
    )
    .specs()
    .iter()
    .map(|s| s.name.clone())
    .collect()
}

/// ⭐⭐ `legion_mcp` 是**条件性工具**：没有 MCP 能力就不装。
///
/// ## 为什么这条测试重要
///
/// 它同时钉住两件事：
///
/// | 环境 | 期望 | 不做会怎样 |
/// |---|---|---|
/// | `bare`（没 MCP 能力） | **不装** | 装一个一调就报错的空壳 —— agent 会一直试 |
/// | 有 MCP 能力 | **装**（且声明对得上） | agent 不知道自己能装 MCP |
///
/// ⚠️ 光验「有就装」不够 —— 那不能证明「没有就不装」。
/// 而「装了个空壳」恰恰是最坏的一种：**它看起来能用**。
#[test]
fn legion_mcp_needs_mcp_access() {
    // ⚠️ **每个测试一份**（#697）—— 原来是固定名。
    let home = common::temp_home("legion-toolset-mcpcond-");

    let bare: BTreeSet<String> = legion_toolset(ToolDeps::new(LegionScope::bare(&home)))
        .specs()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert!(
        !bare.contains("legion_mcp"),
        "没有 MCP 能力时**不该**装 legion_mcp —— \
         装一个调不通的空壳会让 agent 反复试错"
    );

    let full: BTreeSet<String> = legion_toolset(ToolDeps::new(full_scope(&home)))
        .specs()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert!(
        full.contains("legion_mcp"),
        "有 MCP 能力时**必须**装 legion_mcp —— 否则 agent 装不了 MCP"
    );
}

/// ⭐⭐ 记忆三件套是**条件性工具**：没接记忆就不装。
///
/// ## 为什么这条重要
///
/// | 环境 | 期望 | 不做会怎样 |
/// |---|---|---|
/// | 没接记忆（测试 / 探针） | **不装** | 装了之后 agent 一调就得到「记忆库还是空的」—— 那不是诚实，是**假象**（它以为有记忆体，其实这个环境根本没有） |
/// | 接了记忆 | **装**（且声明对得上） | agent 不知道自己能查记忆 |
///
/// ⚠️ 光验「有就装」不够 —— 那不能证明「没有就不装」。而「装了个空壳」
/// 恰恰是最坏的一种：**它看起来能用**。
#[test]
fn memory_tools_need_memory_access() {
    // ⚠️ **每个测试一份**（#697）—— 原来是固定名。
    let home = common::temp_home("legion-toolset-memcond-");

    let names = |deps: ToolDeps| -> BTreeSet<String> {
        legion_toolset(deps)
            .specs()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };

    // 没接记忆 → 三个都不装
    let bare = names(ToolDeps::new(full_scope(&home)));
    for want in ["recall_memory", "read_memory", "memory_status"] {
        assert!(
            !bare.contains(want),
            "没接记忆时**不该**装 `{want}` —— 装一个只会说「记忆库还是空的」的\n\
             空壳，会让 agent 以为自己有记忆体"
        );
    }

    // 接了记忆 → 三个都在
    let with_mem = names(ToolDeps::new(full_scope(&home)).with_memory(probe_memory()));
    for want in ["recall_memory", "read_memory", "memory_status"] {
        assert!(
            with_mem.contains(want),
            "接了记忆时**必须**装 `{want}` —— 否则 agent 不知道自己能查记忆"
        );
    }
}

/// ⭐⭐ 联网搜索是**条件性工具**：没有「开关运行时」就不装。
///
/// ## ⚠️ 这条测试守的**不是**「开关默认关」
///
/// 「开关关 ⇒ 工具从 schema 消失」在 turn 边界发生，是
/// `capability_sync` 的单元测试守的（那边有临时目录、能真读写开关）。
///
/// ⚠️ #867 之后那个文件同时管联网与调研两个能力 —— 本文件里的
/// `legion_datapro_*` 两条守的是**同一层**的同一个道理。
///
/// 这条守的是更靠前一层：**这个环境根本不该有它**。
/// 没有 `preferences.json` 的环境（探针 / 纯工具集测试）装上它，
/// 就是一个「agent 能调、每调一次尝试发一次网络请求」的口子。
#[test]
fn legion_websearch_needs_switch_runtime() {
    let home = common::temp_home("legion-toolset-wscond-");

    let names = |deps: ToolDeps| -> BTreeSet<String> {
        legion_toolset(deps)
            .specs()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };

    let bare = names(ToolDeps::new(full_scope(&home)));
    assert!(
        !bare.contains("legion-websearch"),
        "没有开关运行时**不该**装 legion-websearch ——\n\
         那等于给 agent 一个「随时能花用户钱」的工具，而没有任何开关能拦住它"
    );

    let with_rt = names(ToolDeps::new(full_scope(&home)).with_websearch(probe_websearch(&home)));
    assert!(
        with_rt.contains("legion-websearch"),
        "给了开关运行时就**必须**装 —— 否则 `every_declared_tool_has_an_executor` 会红"
    );
}

/// ⭐⭐ **专业数据集（#867）与联网同一个门：没有「开关运行时」就不装。**
///
/// 这条跟上面那条**不是复制粘贴**——它守的是一个更贵的口子：
/// `legion-datapro` 单次成本是 websearch 的 **4.8 倍**（0.024 vs 0.005 元），
/// 体积最高 107 倍。一个没有开关能拦住的 datapro，比没有 websearch 严重得多。
#[test]
fn legion_datapro_needs_switch_runtime() {
    let home = common::temp_home("legion-toolset-dpcond-");

    let names = |deps: ToolDeps| -> BTreeSet<String> {
        legion_toolset(deps)
            .specs()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };

    let bare = names(ToolDeps::new(full_scope(&home)));
    assert!(
        !bare.contains("legion-datapro"),
        "没有开关运行时**不该**装 legion-datapro ——\n\
         那等于给 agent 一个「随时能花用户 1 积分」的工具，而没有任何开关能拦住它"
    );

    let with_rt = names(ToolDeps::new(full_scope(&home)).with_datapro(probe_datapro(&home)));
    assert!(
        with_rt.contains("legion-datapro"),
        "给了开关运行时就**必须**装 —— 否则 `every_declared_tool_has_an_executor` 会红"
    );

    // ⚠️ 反方向也要钉：只给 datapro **不该**把 websearch 带着装出来
    let only_dp = names(ToolDeps::new(full_scope(&home)).with_datapro(probe_datapro(&home)));
    assert!(
        !only_dp.contains("legion-websearch"),
        "⚠️ 两个能力是两个独立开关（`websearch` / `datapro` 字段）——\n\
         装一个不该把另一个带出来"
    );
}

/// ⭐⭐ 核心：**每一条声明都必须有执行体** —— 一条都不豁免。
#[test]
fn every_declared_tool_has_an_executor() {
    let declared = declared();
    let executors = executors();

    let unimplemented: Vec<&String> = declared.difference(&executors).collect();

    assert!(
        unimplemented.is_empty(),
        "\n⚠️ 这些工具**有声明、没执行体** ⇒ agent 看得到说明书、调就报 unknown tool：\n\
         {unimplemented:#?}\n\
         \n\
         修法：在 `crates/legion-ides/src/tools.rs::legion_toolset()` 里补一条 `set.add(...)`，\n\
         或者（如果确实不打算实现）把**声明**删掉。\n\
         ⚠️ 豁免机制已整个删掉（2026-12-03）—— 没有「先声明、回头实现」这条路了。\n"
    );
}

/// ⭐ 反向：**装了但没声明** 更坏（agent 不知道它存在，它却在占位）。
#[test]
fn every_executor_has_a_declaration() {
    let declared = declared();
    let executors = executors();

    let undeclared: Vec<&String> = executors.difference(&declared).collect();
    assert!(
        undeclared.is_empty(),
        "\n⚠️ 这些工具装了执行体、但 `PlatformToolset` 里没有声明：\n{undeclared:#?}\n\
         ⇒ agent 拿不到说明（`platform_spec` 会 panic），等于装了个不能用也不敢用的工具。\n"
    );
}

/// ⭐⭐ todo 那 9 条**每一条**都真的在 agent 手里（2026-12-03 阶段三）。
///
/// ## 为什么这条要单独钉，而不是靠上面那条
///
/// 上面那条只保证「声明集 ⊆ 执行集」。这条保证的是**具体那 10 个名字**
/// 都在 —— 少了它，将来有人把 `legion_todo_my` 的声明删掉（而不是实现它），
/// 上面那条照样绿，而 agent 那边是静默少了一个能力。
///
/// ⚠️ 数量写死 10 是有意的：加减 todo 工具的时候**必须来改这一行**，
/// 顺便回答一句「为什么是 10 不再是 9」—— 第 10 个是省 token 的
/// `legion_todo_notify`（2026-12-07 补）。
#[test]
fn all_ten_todo_tools_are_wired() {
    let executors = executors();
    let expected = [
        "legion_todo_list",
        "legion_todo_my",
        "legion_todo_status",
        "legion_todo_groups",
        "legion_todo_add",
        "legion_todo_update",
        "legion_todo_note",
        "legion_todo_claim",
        "legion_todo_delete",
        "legion_todo_notify",
    ];
    assert_eq!(expected.len(), 10);

    let missing: Vec<&str> = expected
        .iter()
        .copied()
        .filter(|n| !executors.contains(*n))
        .collect();
    assert!(
        missing.is_empty(),
        "\n⚠️ 这些 todo 工具声明了但没接执行体（agent 调不通）：\n{missing:#?}\n\
         \n\
         ⚠️ 豁免前缀已经整个删掉了 —— 现在只有「实现」和「删声明」两种选择。\n"
    );
}

/// ⚠️ 没有身份/库时，todo 的一条都不装（不装空壳）。
///
/// 跟 `legion_mcp` / `send_msg` 同一条判据：装一个「一调就报没身份」的工具，
/// agent 会把它当成「工具坏了」去排查，而不是「我这里没这个能力」。
#[test]
fn todo_tools_need_identity_and_db() {
    let home = common::temp_home("legion-toolset-todo-bare-");

    let names = |deps: ToolDeps| -> BTreeSet<String> {
        legion_toolset(deps)
            .specs()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };

    // ⚠️ bare scope：没库、没 agent_id
    let bare = names(ToolDeps::new(LegionScope::bare(&home)));
    let todo: Vec<&String> = bare
        .iter()
        .filter(|n| n.starts_with("legion_todo_"))
        .collect();
    assert!(
        todo.is_empty(),
        "没有身份 + 库时不该装 todo 工具，实际装了：{todo:#?}"
    );
}

// ⭐ #1032：这里曾有 `send_msg_schema_exposes_disposition`（模型能不能填那四个值）。
// 参数本身删了，这条没对象了 —— 它守的「声明、执行体、guidance 三处必须同时存在」
// 仍然成立，只是那条成对关系已经不成立：`disposition` 既不在 schema 里，
// 也不在 guidance 里，也不在库层。

/// `send_msg` 的 schema 里必须有 `expects_reply`，且它在 `required` 里。
///
/// ## 为什么「在 `required` 里」比「在 `properties` 里」重要
///
/// `properties` 只决定模型**能不能**填；`required` 决定它第**一遍**填不填。
/// 缺了 `required`：模型第一次不写 → 工具报错 → 它才回头补，
/// 每次发信都多一轮 turn（而且它可能把「多一轮」归因为「这个工具麻烦」）。
///
/// 而「必填」在这里的收益不只是填对了 —— 它**把决策定在写信那一刻**：
/// 「你需不需要对方回信」是一个必须在发信前想清楚的问题，
/// 允许缺省就等于允许不想。
///
/// ⚠️ 库层 `mail_message.expects_reply` 是有 `DEFAULT 0` 的（SQLite 的技术需要），
/// 所以「库层有缺省」看起来跟「API 层必填」矛盾。它们不矛盾：
/// 一个是 **DDL**（旧行得有值可填），一个是 **契约**（调用点得表态）。
/// 这条测试守的是**契约**那边。
#[test]
fn send_msg_schema_requires_expects_reply() {
    let home = std::env::temp_dir().join(format!("legion-coverage-er-{}", std::process::id()));
    let set = legion_toolset(ToolDeps::new(full_scope(&home)));
    let spec = set
        .specs()
        .into_iter()
        .find(|s| s.name == "send_msg")
        .expect("send_msg 该在工具表里");

    let schema: serde_json::Value =
        serde_json::from_str(&spec.parameters).expect("parameters 必须是合法 JSON");

    let prop = schema
        .get("properties")
        .and_then(|p| p.get("expects_reply"))
        .unwrap_or_else(|| panic!("schema 里没有 expects_reply —— agent 看不见这个参数：{schema}"));
    assert_eq!(
        prop.get("type").and_then(|t| t.as_str()),
        Some("boolean"),
        "它得是 boolean：{prop}"
    );

    let required: Vec<&str> = schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    assert!(
        required.contains(&"expects_reply"),
        "`expects_reply` 必须在 required 里 —— 只写在 properties 里等于「可填可不填」，\
         模型第一遍就不写，每次发信都多一轮报错才知道要填：{required:?}"
    );

    // 描述得说清它**不改投递**，否则 agent 会以为它跟 disposition 是一回事。
    let desc = prop
        .get("description")
        .and_then(|d| d.as_str())
        .unwrap_or_default();
    assert!(
        describes_delivery_fact(desc),
        "描述得陈述投递的真实行为（{DELIVERY_FACT}）—— \
         只说「不改投递」这类否定短语不够：同义的「不影响投递」会被误判成红，\
         而一句把 `expects_reply` 当投递开关的错话照样能过：{desc}"
    );

    // ⭐ **判据自身的判据**：上面那条 assert 有可能退化成一个恒真的东西
    //    （#1104 的原始版本就是 `contains(\"不改投递\") || contains(\"不改投\")` ——
    //    后者是前者的子串，第一个分支永远轮不到生效）。
    //
    //    这里喂两份**必须被判 false** 的样本：判据一旦变恒真，这两条先红。
    //    注意这是判**函数**的区分力，不是判文案 —— 文案本身由上面那条守。
    // ⭐⭐⭐ 第零组自检：**两张表都不许缩水**，而且必须**第一个跑**。
    //
    //    xiaoyue 在 review 里实测出来的洞：自检原来只喂 `WRONG_CLAIMS[0]` 那一条，
    //    于是「把表从 4 项删到只剩第 1 项」会**静默全绿** —— 闸门无声地少守三道。
    //
    //    两条都必须有：只断言长度，`any()` 被改坏了照样测不出来（见下面逐条喂的那段）；
    //    只逐条喂，表缩水后循环只跑剩下的项，照样绿。**成对的东西必须成对写。**
    //
    //    ⚠️ **位置也是判据的一部分**：放后面的话，删表项会被下面几条硬编码样本
    //    （「这个字段决定投递」「它会影响叫醒」）先红掉，长度断言永远轮不到执行 ——
    //    那就成了一条不可达的护栏（V-H' 实测：放后面时删项红在「否定式打掩护」那条，
    //    归因错了一个位置）。挪到最前面之后 V-H' 红在这里，V-L（加项）也红在这里。
    assert_eq!(
        WRONG_CLAIMS.len(),
        4,
        "WRONG_CLAIMS 期望 4 项，对不上了（见上面的 left/right）—— 删一项是给那条错话开绿灯，\
         加一项是新判据、要连文档和这个期望值一起改：{WRONG_CLAIMS:?}"
    );
    assert_eq!(
        NEGATIONS.len(),
        4,
        "NEGATIONS 期望 4 个，对不上了（见上面的 left/right）—— 删一个是让「没/未/无」这类\
         正确措辞开始假红，加一个是新的否定词、要确认它真的能当否定词：{NEGATIONS:?}"
    );

    let without_fact = desc.replace(DELIVERY_FACT, "");
    assert!(
        !describes_delivery_fact(&without_fact),
        "判据失去区分力：把行为事实句（{DELIVERY_FACT}）抠掉之后仍然通过 —— \
         这条断言现在恒真，等于没有闸门"
    );
    let with_wrong_claim = format!("{desc}\n这个字段决定投递。");
    assert!(
        !describes_delivery_fact(&with_wrong_claim),
        "判据失去区分力：描述里加了一句「把 `expects_reply` 当投递开关」的错话，\
         断言仍然通过 —— 反面那道判据被删掉了"
    );

    // ⭐ 第三条自检：**不假红**。
    //
    //    反面判据查的是「影响投递」这类肯定式，而「不影响投递」把它当子串包着。
    //    直接 contains 会把**正确**的同义措辞判成错话 —— V-E 就是这么红的。
    //    逐条过整张表（不只测一条）：这样「NEGATIONS 被缩成只剩『不』」也会被看见。
    for w in WRONG_CLAIMS {
        let negated = format!("{desc}\n（它不{w}。）");
        assert!(
            describes_delivery_fact(&negated),
            "判据开始假红了：正确措辞「不{w}」被判成夹带错话 —— \
             反面判据把否定式当成了肯定式"
        );
    }

    // 反面：否定式不能给它打掩护 —— 「不影响投递」+「但它会影响叫醒」里，后半句是错话。
    let negated_then_wrong = format!("{desc}\n它不影响投递，但它会影响叫醒。");
    assert!(
        !describes_delivery_fact(&negated_then_wrong),
        "判据被否定式骗过去了：同一段里既有「不影响投递」又有「会影响叫醒」，仍然通过"
    );

    // ⭐ 第四条自检：同一个词条**先否定、后肯定**。
    //
    //    上面那条用的是**两个不同**词条（影响投递 / 影响叫醒），所以它钉不住
    //    「只看第一处命中」的退化：把 `match_indices().any()` 换成 `.next()`
    //    或 `find()`，第一处「影响投递」被「不」放过，第二个词条另有肯定式仍然会红，
    //    整套自检 10 passed 全绿 —— 变异存活（xiaoyue 二轮实测）。
    //    同词条先否定后肯定，才只有「挨个看每一处命中」这一种写法能判红。
    let same_word_negated_then_wrong = format!("{desc}\n它不影响投递，但它真的影响投递。");
    assert!(
        !describes_delivery_fact(&same_word_negated_then_wrong),
        "判据只看第一处命中：同一个词条先被否定、后面又肯定了一遍，仍然通过 —— \
         否定式只在它自己那一处算数，同一段里别处的肯定式照样是错话"
    );

    // （长度断言已经在自检最前面跑过 —— 不重复写，免得两处各自漂）。
    for w in WRONG_CLAIMS {
        let probe = format!("{desc}\n这个字段{w}。");
        assert!(
            !describes_delivery_fact(&probe),
            "判据失去区分力：`{w}` 在表里却不被判红 —— 反面判据没读这张表"
        );
    }
}

/// 这条断言要求的**行为事实**：投递不看 `expects_reply`。
///
/// ## 为什么不是查「不改投递」
///
/// `contains("不改投递")` 只能证明**某个否定短语在**，证不了「那句话说的是真的」：
/// - 文案换成同义的「不影响投递」⇒ 红，而意思完全对（#1031 亲历，那一版的 guidance
///   断言就是这么假红了一次，修法见 `host_contract::guidance_教了怎么收口`）；
/// - 文案换成一句「它决定要不要叫醒对方」⇒ **照样绿**，而那是错话。
///
/// 所以改成查**行为事实**：描述里必须陈述「投递照旧」这件事
/// （只有投递真的不看这个字段，这句话才是真的），并且不许出现把它当投递开关的说法。
///
/// ⚠️ 局限先写在前面：这仍然是措辞匹配，只是方向从「禁止说错」翻成了「必须说对」。
/// 文案改成一个**新的**等价措辞时会红 —— 那不是假红，是需要人来确认新措辞
/// 是否仍说清了行为（文案是给模型看的，改它本来就该有人看一眼）。
const DELIVERY_FACT: &str = "信照投、人照叫";

/// 「把 `expects_reply` 当成投递开关」的几种写法 —— 肯定式的，一个都不许出现。
///
/// 这几个都不是正确的等价表述，出现即说明两个控制点又粘回一个了。
///
/// ⚠️ **必须恰好 4 项**（自检开头有断言守着长度）：
/// - 删一项等于给那条错话开绿灯 —— 没有长度断言的话，删到只剩 1 项会**静默全绿**
///   （自检喂的样本恰好是第一项）；
/// - 加一项是新判据，要连这条文档、自检里的逐条样本、和那个期望值一起改。
const WRONG_CLAIMS: &[&str] = &["决定投递", "影响投递", "决定是否叫醒", "影响叫醒"];

/// 这些字紧挨在被禁短语**前面**时，那句是否定式（正确），不算夹带错话。
///
/// 「不决定投递」「没影响投递」都是合法措辞，而它们把肯定式当子串包着。
/// 这个集合也必须恰好 4 个（自检守着长度）：少一个是让「没/未/无」这类正确措辞开始假红，
/// 多一个是新的否定词、要确认它真的能当否定词。
const NEGATIONS: &[char] = &['不', '没', '未', '无'];

/// 描述里是否陈述了投递的真实行为（且没夹带错话）。
fn describes_delivery_fact(desc: &str) -> bool {
    desc.contains(DELIVERY_FACT) && !mentions_wrong_claim(desc)
}

/// 描述里有没有出现「把 `expects_reply` 当投递开关」的**肯定式**断言。
///
/// ⚠️ **不能写成 `desc.contains(w)`** —— 否定形式把肯定形式当子串包住了：
/// 「不影响投递」里有「影响投递」。V-E 实测过：直接 contains 会让正确的同义措辞
/// 假红 —— 那正是这条断言被重写的原因，重写的时候又踩一次（xiaoyue 在 review 里
/// 对第一版又提了一次）。
///
/// 所以逐个命中位置看**紧前一个字**是不是否定词：是 ⇒ 这一处是「不X」，跳过；
/// 但同一段里另一处肯定式仍然要红（「不影响投递，但它会影响叫醒」必须判错）。
///
/// 局限：只认**紧邻**一个否定词。写成「不会影响投递」（中间隔一个字）还是会被判错话 ——
/// 那种措辞会红，人来确认一次即可（宁可假红一次，也不要假绿）。
fn mentions_wrong_claim(desc: &str) -> bool {
    WRONG_CLAIMS.iter().any(|w| {
        desc.match_indices(w).any(|(at, _)| {
            // `match_indices` 给的是合法 UTF-8 边界，切片安全。
            !desc[..at]
                .chars()
                .next_back()
                .is_some_and(|c| NEGATIONS.contains(&c))
        })
    })
}

///
/// 上面那几条测试验的是「集合关系」，这条验的是**具体名字**：
/// 万一有人把两条声明一起删了，集合关系反而「一致」（都少了），
/// 但功能没了。**两条一起删是合法的一致状态，所以需要点名。**
#[test]
fn the_two_tools_this_issue_was_about_are_executable() {
    let executors = executors();
    for want in ["legion_show", "legion_account"] {
        assert!(
            executors.contains(want),
            "⚠️ `{want}` 不在执行体里 —— 它就是这个 issue 要补的东西，别又退回纯声明状态"
        );
    }
}

/// ⭐⭐ agent 管理四条是**条件性工具**：没有 `agent_admin` 就一条都不装。
///
/// ## 为什么这条重要
///
/// 2026-12-07 之前「创建 / 删除 agent」是**人的动作**（界面命令），
/// 代码里四处写着「不要注册进 PlatformToolset」。现在开放给 agent 了，
/// 但**结构性保险不能拆**：谁能管伙伴取决于装配层给不给 admin ——
/// 给了才装、没给就不在工具面里。
///
/// ⚠️ 光验「有就装」不够 —— 那不能证明「没有就不装」。而「装了个只会
/// 报『这里没有这个能力』的空壳」恰恰是最坏的一种：**它看起来能用**。
#[test]
fn agent_tools_need_admin() {
    let home = common::temp_home("legion-agent-admin-cond-");

    let names = |deps: ToolDeps| -> BTreeSet<String> {
        legion_toolset(deps)
            .specs()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };

    let four = [
        "legion_agent_list",
        "legion_agent_create",
        "legion_agent_update",
        "legion_agent_delete",
    ];

    // 没接 admin ⇒ 四条都不装
    let bare = names(ToolDeps::new(full_scope(&home)));
    for want in four {
        assert!(
            !bare.contains(want),
            "没接 agent_admin 时**不该**装 `{want}` —— 装一个调不通的空壳会让 agent 反复试"
        );
    }

    // 接了 admin ⇒ 四条都在（且声明对得上 —— 由上面 `every_declared_tool_has_an_executor` 兜）
    let with_admin = names(
        ToolDeps::new(full_scope(&home)).with_agent_admin(std::sync::Arc::new(ProbeAgentAdmin)),
    );
    for want in four {
        assert!(
            with_admin.contains(want),
            "接了 agent_admin 时**必须**装 `{want}` —— 否则 agent 不知道自己能管伙伴"
        );
    }
}

/// `send_msg` 的 schema 里必须有 `attachments`，而且它**不许**在 `required` 里。
///
/// 成对的两半：
/// - 在 `properties` 里 ⇒ 模型看得见（看不见就永远不知道能带附件）
/// - **不在** `required` 里 ⇒ 不带附件的信照发（#1336 阶段 F 是可选能力）
///
/// ⚠️ 跟 `expects_reply` 那条正好相反 —— 那个是必填（不问就会丢决策），
///    这个是可选（没有它才是「普通的信」）。
#[test]
fn send_msg_schema_exposes_optional_attachments() {
    let home = std::env::temp_dir().join(format!("legion-coverage-f-{}", std::process::id()));
    let set = legion_toolset(ToolDeps::new(full_scope(&home)));
    let spec = set
        .specs()
        .into_iter()
        .find(|s| s.name == "send_msg")
        .expect("send_msg 该在工具表里");

    let schema: serde_json::Value =
        serde_json::from_str(&spec.parameters).expect("parameters 必须是合法 JSON");

    let prop = schema
        .get("properties")
        .and_then(|p| p.get("attachments"))
        .unwrap_or_else(|| panic!("schema 里没有 attachments —— agent 看不见这个参数：{schema}"));
    assert_eq!(
        prop.get("type").and_then(|t| t.as_str()),
        Some("array"),
        "它得是 array：{prop}"
    );

    let required: Vec<&str> = schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    assert!(
        !required.contains(&"attachments"),
        "attachments 是**可选**的 —— 放进 required 等于逼每封信都表态带不带附件：{required:?}"
    );
}
