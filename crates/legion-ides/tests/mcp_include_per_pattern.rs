//! **`include` 逐 pattern 判定**（#1139）。
//!
//! # 这批测试守什么
//!
//! 第一版判的是「这堆 pattern 里有没有**任意一个**命中」：
//!
//! ```text
//! include="get_me,issue_readd"  ⇒  tool_count: 1, 零提示
//! ```
//!
//! `issue_readd` 一个工具都没匹配上，但整次 attach 全部成功，返回里一个字都没提它。
//! 人是一次列一串的，所以「对 19 个 + 错 1 个」才是日常 —— 而它表现成「少一个工具」，
//! agent 下一轮看到「未知工具」会读成「这个能力本来不存在」。
//!
//! # ⚠️ 为什么走完整链路而不是单元测那个函数
//!
//! `ensure_include_matches` 是私有函数，单独测它只能证明「函数写得对」，
//! 测不到「调用点在 `reg.attach` 之前」这件事 —— 而 #471 的教训正是
//! 「函数写得对 ≠ 调用点接上了」。所以这里全部经 `LegionMcpTool::call`。

use std::sync::{Arc, Mutex};

use ides_core::tool::{Tool, ToolSet};
use legion_core::domain::mcp::{McpServerConfig, McpTransport, ToolFilter};
use legion_core::WorkbenchCaller;
use legion_ides::mcp_manager_tool::LegionMcpTool;
use legion_ides::mcp_registry::McpRegistry;
use legion_ides::workbench_refresh::{ManagerMountSource, ToolsetMounter};

struct NoopCaller;

impl WorkbenchCaller for NoopCaller {
    fn call_tool(
        &self,
        _server: &str,
        _tool: &str,
        _args: serde_json::Value,
    ) -> Result<serde_json::Value, legion_core::domain::mcp::McpError> {
        Ok(serde_json::json!({"ok": true}))
    }
}

struct Harness {
    tool: Arc<LegionMcpTool>,
    registry: Arc<Mutex<McpRegistry>>,
    toolset: ToolSet,
    /// server 的**全量**工具名（不经任何过滤）—— 判据要引用被测系统，不硬编码。
    all: Vec<String>,
    home: std::path::PathBuf,
}

impl Harness {
    /// `platform_filter` 是写进 server 配置的**平台域**规则（人的开关）。
    fn new(tag: &str, platform_filter: ToolFilter) -> Self {
        let manager = Arc::new(Mutex::new(legion_core::McpManager::new()));
        manager
            .lock()
            .unwrap()
            .register(McpServerConfig {
                icon: None,
                dgc_credential: false,

                owner: Some("t1".to_string()),
                enabled: true,
                id: "sw".to_string(),
                name: "sw".to_string(),
                tools_filter: platform_filter,
                transport: McpTransport::Stdio {
                    command: "python3".to_string(),
                    args: vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../legion-core/tests/fixtures/probe_mcp_server.py")
                        .to_string_lossy()
                        .to_string()],
                    env: vec![],
                },
            })
            .unwrap();
        manager.lock().unwrap().start("sw").unwrap();
        let all: Vec<String> = manager
            .lock()
            .unwrap()
            .capability("sw")
            .map(|c| c.tools.iter().map(|t| t.name.clone()).collect())
            .unwrap_or_default();
        assert!(!all.is_empty(), "夹具该有工具，否则整批测试没对象");

        let registry = Arc::new(Mutex::new(McpRegistry::new()));
        let toolset = ToolSet::new();
        let mounter = Arc::new(ToolsetMounter::new(
            toolset.clone(),
            Arc::new(ManagerMountSource {
                manager: Arc::clone(&manager),
                caller: Arc::new(NoopCaller),
                registry: Arc::clone(&registry),
            }),
        ));

        let home = std::env::temp_dir().join(format!("legion-1139-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let roots = legion_core::Roots::from_home(&home);
        let dir = roots.profile_mcp("t1");
        std::fs::create_dir_all(&dir).unwrap();

        let tool = Arc::new(
            LegionMcpTool::new(Some("t1"), Arc::clone(&registry), Arc::clone(&manager), dir)
                .with_roots(roots)
                .with_mount_now(mounter),
        );

        Self {
            tool,
            registry,
            toolset,
            all,
            home,
        }
    }

    async fn attach(&self, include: &str) -> Result<serde_json::Value, String> {
        let args = serde_json::json!({"action": "attach", "id": "sw", "include": include});
        match self.tool.call(&args.to_string()).await {
            Ok(s) => Ok(serde_json::from_str(&s).expect("attach 的返回该是 JSON")),
            Err(e) => Err(e.to_string()),
        }
    }

    /// 「真装进 ToolSet 了吗」——不是只看报告说装了。
    fn mounted_count(&self) -> usize {
        self.toolset
            .specs()
            .into_iter()
            .filter(|s| s.name.starts_with("mcp_sw__"))
            .count()
    }

    /// 注册表里当前对这个 agent 生效的 `include` 清单。
    fn registered_include(&self) -> Option<Vec<String>> {
        let reg = self.registry.lock().unwrap();
        let servers = reg.servers_of("t1");
        if !servers.iter().any(|s| s == "sw") {
            return None;
        }
        Some(
            reg.filter_of("t1", "sw")
                .map(|f| f.include.clone())
                .unwrap_or_default(),
        )
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// 取一个真实工具名 + 一个「多打一个字母」的错名 —— 不硬编码名字。
fn good_and_typo(all: &[String], prefix: &str) -> (String, String) {
    let good = all
        .iter()
        .find(|n| n.starts_with(prefix))
        .unwrap_or_else(|| panic!("夹具该有 {prefix}* 的工具，实际 {all:?}"))
        .clone();
    let typo = format!("{good}d");
    (good, typo)
}

// ═══════════════ 判据 1：漏一个名字必须报错，并且点名 ═══════════════

/// ⭐⭐ **#1139 的核心**：`include` 里对 1 个 + 错 1 个 ⇒ 必须 `Err`。
///
/// ⚠️ 断言写法有两个坑，都踩过：
///
/// 1. **不能只断言「返回 Err」** —— 那被任何红满足（比如参数校验先炸）。
/// 2. **不能断言「错误文本不含正确那个」（裸名）** —— 报错文案会列出全部可用工具，
///    那段清单里**就有** `probe_read` 这样的裸名 ⇒ 永远失败。adai 在
///    #1139 comment 21058 里指出了这条。
///
/// 区别在**引号**：pattern 回显带引号（`{:?}`），可用工具清单是**裸名**（`join(", ")`）。
/// 所以断言「含 `"<错名>"`（带引号）」+「不含 `"<对名>"`（带引号）」才既严又不会假红。
#[tokio::test]
async fn include_里漏一个名字必须报错并点名是哪一个() {
    let h = Harness::new("typo", ToolFilter::default());
    let (good, typo) = good_and_typo(&h.all, "probe_st");

    let err = h
        .attach(&format!("{good},{typo}"))
        .await
        .expect_err("对 1 个 + 错 1 个：必须报错，不能静默挂上那一半");

    assert!(
        err.contains(&format!("{typo:?}")),
        "错误文本该点名写错的 pattern {typo:?}（带引号）：\n{err}"
    );
    assert!(
        !err.contains(&format!("{good:?}")),
        "错误文本不该把**正确的** {good:?} 列为未匹配 —— 那说明文案把整串 include 打出来了，\
         这条断言就是为了防它：\n{err}"
    );
    // 「点数量」不够，必须点名字：#1139 明确写了「只说有 2 个没匹配上
    // 等于把改一个字变成二分查找」。
    assert!(
        err.contains("1 个 pattern 一个工具都没匹配上"),
        "该报出「1 个」而不是整串：\n{err}"
    );
}

// ═══════════════ 判据 2：失败的 attach 不能留下脏注册表 ═══════════════

/// ⭐ **校验必须在 `reg.attach` 之前**（`mcp_manager_tool.rs:970` < `:982`）。
///
/// 注册表一旦挂上就留了一个**空集合**，agent 会以为「挂上了」其实什么都没有 ——
/// 比静默少一个工具更难查。所以这条钉顺序：失败了就不能有 `sw`。
#[tokio::test]
async fn 失败的_attach_不留注册表痕迹() {
    let h = Harness::new("dirty", ToolFilter::default());
    let (good, typo) = good_and_typo(&h.all, "probe_st");

    let err = h.attach(&format!("{good},{typo}")).await.unwrap_err();
    assert!(err.contains(&typo), "{err}");

    assert!(
        h.registered_include().is_none(),
        "失败的 attach 不该在注册表里留下 sw，实际有：{:?}",
        h.registered_include()
    );
    assert_eq!(h.mounted_count(), 0, "失败后不该有 mcp_sw__ 工具进 ToolSet");
}

// ═══════════════ 判据 3/4：正向控制，别改坏 ═══════════════

#[tokio::test]
async fn 两个都对_照常挂上一个不多一个不少() {
    let h = Harness::new("ok2", ToolFilter::default());
    let (a, _) = good_and_typo(&h.all, "probe_st");
    let b = h
        .all
        .iter()
        .find(|n| n.starts_with("probe_re"))
        .expect("夹具该有 read")
        .clone();

    let out = h
        .attach(&format!("{a},{b}"))
        .await
        .expect("两个名字都对，该成功");

    assert_eq!(out["tool_count"].as_u64(), Some(2), "{out}");
    assert_eq!(
        out["installed_tools"].as_array().map(|a| a.len()),
        Some(2),
        "两条式子必须指向同一个事实：{out}"
    );
    assert_eq!(h.mounted_count(), 2, "ToolSet 里该真有 2 个");
}

/// ⚠️ glob 不能被误判成「没命中」—— 1 个 pattern 匹配 N 个工具是**正常**的。
///
/// 这条同时钉住 adai 那条代用判据（「include 项数 == tool_count」）为什么不能用：
/// 它在 glob 上必然假红。
#[tokio::test]
async fn glob_一个_pattern_挂多个工具是正常的() {
    let h = Harness::new("glob", ToolFilter::default());

    let out = h.attach("probe_*").await.expect("glob 该成功");
    assert_eq!(
        out["tool_count"].as_u64(),
        Some(h.all.len() as u64),
        "probe_* 该挂上全部 {} 个：{out}",
        h.all.len()
    );
    assert!(
        h.all.len() > 1,
        "样本得有多个工具，否则「1 项挂 N 个」这件事没被验到：{:?}",
        h.all
    );
}

// ═══════════════ 判据 5：全错仍走 #471 那条文案 ═══════════════

#[tokio::test]
async fn 全错仍然报原来那条文案() {
    let h = Harness::new("allwrong", ToolFilter::default());
    let err = h.attach("nope_xyz_没有这个名字").await.unwrap_err();

    assert!(err.contains("一个工具都没匹配上"), "{err}");
    assert!(
        err.contains(&format!("它现在有这 {} 个工具", h.all.len())),
        "全错那条文案（#471）已被真机读过，别改坏：\n{err}"
    );
}

// ═══════════════ 判据 6：平台域那档要分得出来 ═══════════════

/// 命中但**全被**平台域 `exclude` 挡掉 ⇒ `Err`，且文案说「被平台域 exclude 挡掉」。
///
/// 这一档和「名字写错」要 agent 做的事**完全不同**：前者找用户，后者改名字。
/// 混成一句「没匹配上」会让 agent 在硬边界上白折腾。
#[tokio::test]
async fn 平台域全挡_文案指向人的开关() {
    let h = Harness::new(
        "platall",
        ToolFilter {
            include: vec![],
            exclude: vec!["probe_*".to_string()],
        },
    );
    let (good, _) = good_and_typo(&h.all, "probe_st");

    let err = h.attach(&good).await.unwrap_err();
    assert!(err.contains("平台域 exclude"), "该说是平台域挡的：\n{err}");
    assert!(
        err.contains("让用户"),
        "该指向「找用户」，因为 agent 自己改不了：\n{err}"
    );
    assert_eq!(h.mounted_count(), 0);
}

/// ⭐ **部分被平台挡**也要报 —— 跟「漏一个名字」同一条规则（#1139 逐 pattern）。
///
/// 这条在修之前是静默的：任意一个 pattern 过了平台域就放行，另一个被挡掉的
/// 一个字都不提。方向是「少给」，但成因是人的开关，agent 改名字永远改不好。
#[tokio::test]
async fn 平台域部分挡_也要点名是哪几个() {
    let h = Harness::new(
        "platpart",
        ToolFilter {
            include: vec![],
            // 挡掉 start / stop，放行 read / list
            exclude: vec!["probe_st*".to_string()],
        },
    );
    let (start, _) = good_and_typo(&h.all, "probe_st");
    let read = h
        .all
        .iter()
        .find(|n| n.starts_with("probe_re"))
        .expect("夹具该有 read")
        .clone();

    let err = h
        .attach(&format!("{start},{read}"))
        .await
        .expect_err("有 pattern 被平台域挡掉，必须报错");

    assert!(
        err.contains(&format!("{start:?}")),
        "该点名被挡掉的 {start:?}：\n{err}"
    );
    assert!(
        err.contains("平台域 exclude"),
        "该说是平台域挡的（找用户），不是名字写错（改名字）：\n{err}"
    );
}

// ═══════════════ 上一次成功的规则会不会被失败的 attach 改掉 ═══════════════

/// adai 在 #1139 comment 21058 里问的那个边界：**失败之后，上一次成功挂上的还在吗？**
///
/// 答案（这条钉住它）：**还在**。校验在 `reg.attach` 之前，失败直接 `?` 返回，
/// 注册表一个字都没动。
///
/// 这是刻意的：一次失败的操作**不该撤销上一次成功的**。但它有一个副作用 ——
/// 报错文案不能说「什么都没挂上」，那是假的（旧清单还在生效）。
/// 所以文案写的是「这次没有改动任何东西 / 旧清单仍然生效」，这条也一起断言。
#[tokio::test]
async fn 失败的_attach_不改上一次成功的规则() {
    let h = Harness::new("keepold", ToolFilter::default());
    let (a, typo) = good_and_typo(&h.all, "probe_st");
    let b = h
        .all
        .iter()
        .find(|n| n.starts_with("probe_re"))
        .expect("夹具该有 read")
        .clone();

    // ① 先成功挂 2 个
    h.attach(&format!("{a},{b}")).await.expect("第一次该成功");
    assert_eq!(h.mounted_count(), 2);

    // ② 再发一次错的
    let err = h.attach(&format!("{b},{typo}")).await.unwrap_err();

    // ③ 旧规则原样还在
    assert_eq!(
        h.registered_include(),
        Some(vec![a.clone(), b.clone()]),
        "失败的 attach 不该改动上一次成功的规则"
    );
    assert_eq!(h.mounted_count(), 2, "旧工具该还在 schema 里");

    // ④ 文案不能说「什么都没挂上」——那是假话，旧清单还生效着
    assert!(
        err.contains("旧清单仍然生效"),
        "失败但旧规则还在时，文案必须说清这一点，否则 agent 以为现在一个都没有：\n{err}"
    );
}
