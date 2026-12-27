//! **MCP 配置加载器** —— 从 `~/.legion/mcp/*.toml` 读出「有哪些 server」（issue #174）。
//!
//! # 它解决什么问题
//!
//! 在这之前 `McpManager` 是**纯内存**的注册表 + 启动器：
//!
//! ```text
//! $ grep -rn "load.*mcp|from_dir" --include=*.rs crates/
//! （零结果）
//! ```
//!
//! 之前 `McpManager` 只有**内存里的 `register()`**（测试 / 代码内部用）。
//! 所以「legion 没地方装侧载 MCP」的准确形态是 —— **加载入口缺**，不是界面缺。界面再漂亮，没有这条路也是空的。
//!
//! # ⭐ 为什么「一个 server 一个文件」
//!
//! 不是口味，是**结构挡错**：
//!
//! | | 单文件 `mcp.json`（`mcpServers` 全塞） | 多文件 `mcp/*.toml` |
//! |---|---|---|
//! | 删一个 server | 读改写整文件 | `rm 一个文件` |
//! | 改一个 server | 同上，**容易覆盖别人** | 只动那一个 |
//! | git diff | 一坨 | 一个 server 一条 |
//!
//! **实证**（workbuddy 2026-11-03）：它的「+ 添加 MCP」其实是**整个 `mcp.json`
//! 的编辑器**，保存 = 全量覆盖。煊以为在增量追加，结果 **tdesign-mcp-server
//! 被静默吃掉**，零提示。
//!
//! ⇒ **加保险（条目数检查 / diff / 确认）是补丁，多文件是结构。** 我们选结构。
//!
//! # ⭐⭐ `id` = 文件名（约定大于配置）
//!
//! `tdesign.toml` ⇒ `id = "tdesign"`，**toml 里不写 id**。
//!
//! 判据跟「profile 目录名 = agent id」同一条：**删除 / 查找 / 报错定位都不用
//! 解析内容**。（ruby-on-rails 的「约定大于配置」。）
//!
//! # ⚠️ 只认一种格式，转换交给 agent
//!
//! MCP 生态的配置格式**没有稳定形态**（2026-11-03 核实）：
//!
//! | 格式 | 顶层 key | 环境变量引用 |
//! |---|---|---|
//! | Claude / Cursor / workbuddy | `mcpServers` | `${NAME}` |
//! | VSCode（Copilot portable） | `mcpServers` | `${NAME}` / `${NAME:-default}` |
//! | **VSCode 自有格式** | **`servers`** | **`${env:NAME}`** |
//!
//! VSCode 官方文档原文：「Don't copy a configuration between them without
//! checking the format」—— **连微软自己都没统一。**
//!
//! ⇒ **不做兼容解析器**（那是无限维护负担），**我们只认 toml，转换交给 agent。**

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::manager::McpManager;
use crate::domain::mcp::{Icon, McpServerConfig, McpTransport};

// ============ ① 结果类型 ============

/// 一次加载的结果 —— **成功和失败分开报**。
///
/// ## ⚠️ 为什么不能只返回「成功的那部分」
///
/// 用户手改坏一个 toml，**不该让所有 MCP 都消失**。
/// 所以加载器不 `?` 掉整个流程，而是逐个文件独立成败，最后汇总。
///
/// 判据：**一个坏文件的影响半径 = 它自己。**
#[derive(Debug, Default, Clone)]
pub struct LoadReport {
    /// 成功加载的 id（**已排序**，方便测试和日志比对）
    pub loaded: Vec<String>,
    /// 失败的：哪个文件、为什么
    pub failed: Vec<LoadFailure>,
    /// 加载上了、但**有东西被忽略**的（⚠️ 不静默 —— 见 [`LoadWarning`]）
    pub warnings: Vec<LoadWarning>,
}

/// 加载成功了，但有些字段**legion 目前不认**，被忽略了。
///
/// ## ⚠️ 为什么不能静默忽略
///
/// 从 ides / 别处抄来的 toml 常带 `enabled` / `exclude` / `guidance`。
/// 静默吃掉它们 = 用户以为配了，实际没生效 —— 这正是我们一直在防的那类 bug
/// （workbuddy 静默吃掉 tdesign）。
///
/// 判据：**不知道的字段报错（挡打错），认识的但不支持的字段警告（不挡人）。**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadWarning {
    pub path: PathBuf,
    pub message: String,
}

/// 一个文件为什么没加载上。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    pub path: PathBuf,
    /// **人话**，且必须包含足够定位的信息（哪个字段、哪个变量）
    pub reason: String,
}

impl LoadReport {
    /// 有没有出问题（调用方据此决定要不要 warn）。
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }
}

// ============ ② toml 的磁盘形状 ============

/// `mcp/<id>.toml` 的**扁平形状**（跟 ides 现有的对齐）。
///
/// ```toml
/// name = "gitea"
/// transport = "stdio"
/// command = "npx"
/// args = ["-y", "gitea-mcp"]
///
/// [env]
/// GITEA_ACCESS_TOKEN = "${GITEA_TOKEN}"
/// ```
///
/// ⚠️ **为什么不用 serde 直接反序列化 [`McpTransport`]**
///
/// 两边形状对不上（实测 `crates/legion-core/src/domain/mcp.rs`）：
///
/// | | toml（本结构） | `McpTransport` |
/// |---|---|---|
/// | tag 名 | `transport = "stdio"` | `kind` |
/// | env 形状 | `[env]` 表 | `Vec<(String, String)>` |
/// | 平铺 | 顶层 | enum variant 内 |
///
/// 手写转换还多一个好处：**能在转换时做校验**（id 合法字符 / 占位符检查）。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TomlConfig {
    /// 显示名。**省略时退化成 id**（一个文件只写 transport 也能用）。
    #[serde(default)]
    name: Option<String>,
    /// ⭐ **归属层**（#444）—— 省略 = 公共（客厅）。
    ///
    /// ```toml
    /// owner = "t1"     # t1 的私人房间
    /// # 省略         = 公共，任何 agent 都能 attach
    /// ```
    ///
    /// ⚠️ 这是 **legion 自己写的字段**（`install` 从 `LegionScope` 自动填），
    /// 用户手写也合法 —— 但**人写的它就是人的意图**，agent 写的由 scope 决定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    /// `"stdio"` | `"http"`
    transport: String,

    // ── stdio ──
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    /// ⚠️ 用 `BTreeMap` 不是为了排序好看 —— 是为了**顺序稳定**
    ///（`HashMap` 的迭代顺序每次不同 ⇒ 测试随机红、日志每次不一样）
    #[serde(default)]
    env: BTreeMap<String, String>,

    // ── http ──
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,

    /// ⭐ 图标 URL（安装时从 registry 条目写入，界面兜底用）。
    ///
    /// 只接受 `https:` / `data:image/`（过 [`Icon::parse_src`]）；坏值丢弃并 warning，
    /// 不拖垮整个 server。
    ///
    /// ⚠️ 跨版本契约：旧版 legion 的 `TomlConfig` 是 `deny_unknown_fields`，读到这个键
    /// 会整份加载失败 ⇒ [`to_toml`] 写出时带版本要求注释，发版顺序由 release owner 排。
    #[serde(default)]
    icon: Option<String>,

    /// ⭐ dgc 自营 MCP 标记（#1657）—— `true` 时 transport 才注 X-DGC-Credential。
    /// 默认 false。`deny_unknown_fields` 下 ≤0.9.0 读到这个键会加载失败（跨版本契约，
    /// 发版顺序见 issue）。toml 里 snake_case，跟本 struct 其余 11 个键一致。
    #[serde(default)]
    dgc_credential: bool,

    // ───── ⚠️ 以下是「ides 有、legion 暂时不认」的字段 ─────
    //
    // ## 为什么显式声明而不是靠 `deny_unknown_fields` 一律拒掉
    //
    // 从 ides 抄一份 toml 过来（实测 `~/Library/Application Support/com.ides.desktop/mcp/`
    // 里 7 个文件**全都带** `enabled` 和 `exclude`）⇒ 一律拒掉 = 用户抄过来就报错。
    //
    // ## 又为什么不静默吃掉
    //
    // 那正是 workbuddy 的病（静默吃掉 tdesign）—— 用户以为配了，实际没生效。
    //
    // ⇒ 判据：**不认识的字段报错（挡打错），认识的但不支持的字段警告（不挡人）。**
    /// ⚠️⚠️ **此字段已废弃（2026-11-15）—— 读进来但一律不用。**
    ///
    /// # 为什么还留着它
    ///
    /// `TomlConfig` 带 `deny_unknown_fields`。把字段删掉 ⇒ **所有带 `enabled` 的老配置
    /// 当场加载失败**（ides 的 7 个文件全带它）。所以留着它只为了**吃掉**这个键，
    /// 让文件能正常加载。
    ///
    /// # 为什么不用它（B2：状态唯一事实源在 `mcp-state.json`）
    ///
    /// 曾经它真生效，代价是「改一个 bool 要重写整份配置文件」，而内存那份 env
    /// 已经被 `expand_secrets` 展开了 ⇒ **明文 token 落盘**（2026-11-15 事故）。
    ///
    /// 现在开关状态只在 `~/.legion/mcp-state.json`。这里读到什么值都**不影响行为**。
    ///
    /// # ⚠️ 但**必须报警告**，不能静默吃掉
    ///
    /// 用户（或从 ides 抄过来的配置）写了 `enabled = false`，而 legion 不认，
    /// 结果那个 server 照样被拉起来 —— 不告诉他的话，他会以为设生效了。
    /// 那正是 workbuddy 静默吃掉 tdesign 那个病。
    ///
    /// ⇒ 判据：**废弃字段要吵，但不要挡人。**
    ///
    /// ## 为什么是 `Option<bool>` 而不是 `bool`
    ///
    /// 要分得清「用户写了 `enabled = true`」（该警告：你写的没用）跟
    /// 「文件里根本没这个键」（不该吵）。用 `bool` + `default` 就分不出 ——
    /// 每条老配置都弹一条警告，那不是提醒，那是噪音。
    #[serde(default)]
    enabled: Option<bool>,

    /// ⭐ **平台域工具排除**（#314 批 4，2026-11-10 起**真生效**）。
    ///
    /// 支持 `*` / `?`。语义：**这些工具任何 agent 都不许用**（硬边界）。
    ///
    /// ⚠️ 以前这里被忽略 + 警告，因为「工具过滤还没实现」。
    /// 现在实现了 ⇒ 再报「被忽略」就是撒谎，而且会让用户以为没生效。
    ///
    /// ⚠️ **注意 toml 位置**：ides 的格式是**顶层** `exclude = [...]`。
    /// 这里先认**顶层**（兼容从 ides 抄过来的配置），不另造 `[tools]` 段 ——
    /// 同一件事两个位置 = 必然有一处漂移。
    #[serde(default)]
    exclude: Vec<String>,

    /// ides 的 server 级行为铁则。**legion 还没实现**。
    #[serde(default)]
    guidance: Option<String>,
}

// ============ ③ 加载入口 ============

impl McpManager {
    /// 从目录读所有 `.toml` 并 `register`（issue #174）。
    ///
    /// ## 行为
    ///
    /// | 情况 | 结果 |
    /// |---|---|
    /// | 目录不存在 | **建空目录**，返回空 report（空目录 = 零个侧载 MCP，**合法状态**） |
    /// | 某个文件坏 | 记进 `failed`，**不影响别的文件** |
    /// | id 重了 | 后加载的记进 `failed`（`register` 本来就重名报错） |
    /// | 非 `.toml` 文件 | **忽略**（目录里可能有 README / 备份） |
    ///
    /// ## ⚠️ 幂等，但**不做热重载**
    ///
    /// 重复调用同一个目录：已经在表里的 id 会因重名进 `failed`。
    /// 这是**故意的** —— 现在只在启动时调一次；
    /// 将来要热重载，得先决定「重新加载时已有的 server 怎么办」
    /// （停掉？保留？那是另一个设计，别偷偷做）。
    pub fn load_from_dir(&mut self, dir: &Path) -> LoadReport {
        self.load_from_dir_owned(dir, None)
    }

    /// ⭐⭐ **带归属地加载一个目录**（#465，C 方案）。
    ///
    /// # 为什么需要它
    ///
    /// 私有配置放 `profiles/<agent>/mcp/`，但**注册表的 key 必须全局唯一** ——
    /// 否则 t1 和 t2 各有一个 `gitea.toml`，加载时必然撞名。
    ///
    /// ⇒ 私有目录里的文件，id 自动加 `<agent>.` 前缀：
    ///
    /// ```text
    /// ~/.legion/mcp/gitea.toml              owner=None    id = "gitea"
    /// ~/.legion/profiles/t1/mcp/gitea.toml  owner="t1"    id = "t1.gitea"
    /// ~/.legion/profiles/t2/mcp/gitea.toml  owner="t2"    id = "t2.gitea"
    /// ```
    ///
    /// 三个 key 各不相同 ⇒ `HashMap<String, Entry>` 不用改，**不需要元组索引**。
    ///
    /// # ⚠️⚠️ 目录归属 **覆盖** toml 里写的 `owner`（这条是安全判据）
    ///
    /// `profiles/t1/mcp/x.toml` 里写 `owner = "t2"` 时，**必须按 t1 算**。
    ///
    /// 为什么：
    ///
    /// | 不改写 | 改写 |
    /// |---|---|
    /// | t1 在自己目录里写 `owner="t2"` ⇒ 得到一个**属于 t2** 的 server | 永远是 t1 的 |
    /// | 而 t2 挂不上它（attach 校验 owner）⇒ 一个**没人能用的幽灵** | 归属只有一条来源 |
    ///
    /// 判据：**归属由「这个文件住在谁的目录里」决定，不由文件内容自称。**
    /// 这跟 #444「展开在定义处求值」是同一条纪律的另一面 ——
    /// 定义处必须是**唯一**的，否则谁都能自称。
    ///
    /// # ⚠️ 为什么不做「attach 短名自动找私有」（PATH 式 fallback）
    ///
    /// 煊 2026-11-13 拍板**不做**：
    ///
    /// > `attach='gitea'` 自动选最优这个策略我们还是不做了。
    /// > 因为黑箱操作 agent 理解不了，可能会进入侦探模式。
    ///
    /// 对。有 fallback 时 `attach gitea` 的实际目标取决于「你有没有同名的私有」——
    /// **同一个动作在不同 agent 手里指向不同 server，而且看不出来**。
    /// ⇒ 显式 id（`attach t1.gitea`）+ 报错时回显，比猜更可靠。
    pub fn load_from_dir_owned(&mut self, dir: &Path, owner: Option<&str>) -> LoadReport {
        let mut report = LoadReport::default();

        // ── 目录不存在 ⇒ 建空目录（不是错误）──
        if !dir.exists() {
            if let Err(e) = std::fs::create_dir_all(dir) {
                report.failed.push(LoadFailure {
                    path: dir.to_path_buf(),
                    reason: format!("建不了目录：{e}"),
                });
                return report;
            }
            // ⭐ 空目录是合法状态：零个侧载 MCP
            return report;
        }

        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                report.failed.push(LoadFailure {
                    path: dir.to_path_buf(),
                    reason: format!("读不了目录：{e}"),
                });
                return report;
            }
        };

        // ⚠️ 先收集再处理：`read_dir` 的顺序**不保证稳定**（文件系统决定），
        //    「哪个文件先加载」会影响「重名时谁成功」—— 排序让结果可复现。
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                // 只认 `.toml`：目录里可能有 README.md / 备份文件
                p.is_file()
                    && p.extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
            })
            .collect();
        files.sort();

        for path in files {
            match load_one_in(&path, owner) {
                Ok((config, warns)) => {
                    let id = config.id.clone();
                    match self.register(config) {
                        Ok(()) => {
                            report.loaded.push(id);
                            report
                                .warnings
                                .extend(warns.into_iter().map(|message| LoadWarning {
                                    path: path.clone(),
                                    message,
                                }));
                        }
                        // ⚠️ 重名不静默覆盖（`register` 自己就拦了）——
                        //    这里只是把它记进报告，让人知道哪个文件没生效
                        Err(e) => report.failed.push(LoadFailure {
                            path,
                            reason: format!("注册失败：{e}"),
                        }),
                    }
                }
                Err(reason) => report.failed.push(LoadFailure { path, reason }),
            }
        }

        report.loaded.sort();
        report
    }
}

/// ⭐⭐ **加载全部 MCP 配置**：公共的 + 每个 agent 私有的（#465，C 方案）。
///
/// # 布局
///
/// ```text
/// ~/.legion/mcp/gitea.toml               → id = "gitea"      公共
/// ~/.legion/profiles/t1/mcp/gitea.toml   → id = "t1.gitea"   t1 的
/// ~/.legion/profiles/t2/mcp/gitea.toml   → id = "t2.gitea"   t2 的
/// ```
///
/// # ⚠️ 为什么一个有问题的目录不该拖垮全部
///
/// 公共目录读不了 / 某个 agent 目录坏了，其余照常加载 —— 失败**逐条**记进 report，
/// 由调用方打日志。
///
/// ## 🐛 这条是 2026-11-13 的血（`start_all` 那次）
///
/// 当时的教训是：**一个坏的东西让整批看起来都坏了**。
/// 加载这里如果也是「一处失败就返回」，症状会一样难查。
///
/// # ⚠️ agent 列表来自文件系统，不来自内存
///
/// 扫 `profiles/` 下的**目录**。为什么不信内存里的 agent 列表：
///
/// | 来源 | 问题 |
/// |---|---|
/// | 内存的 agent 列表 | 启动早期可能还没加载完 ⇒ **漏读**，而且静默 |
/// | 文件系统 | 目录存在就是存在，没有时序问题 |
///
/// 判据：**配置存在与否是磁盘事实，不是「系统知不知情」。**
/// [`McpServerConfig`] → 磁盘上的扁平 toml 形状（跟 loader 读的形状**必须一致**）。
///
/// ## ⭐ 为什么它住在 core（2026-11-14 从 `legion-ides` 搬过来）
///
/// 因为**两个调用方**都要写配置：`legion_mcp` 的 install，和界面的 enable/disable。
/// 留一份在 ides、再抄一份给界面，迟早两边写出不同形状的 toml ——
/// 而症状是「写进去的读不回来」，只有重启后才发现。
///
/// 判据：**同一份格式规则，只能有一个出口。**
///
/// ⚠️ 不用 serde derive：`McpTransport` 是 internally tagged（`kind`），
/// 而磁盘形状是 `transport = "stdio"` + 平铺字段 —— 两边对不上。
/// 手写转换还能顺手保证「写出来的东西自己一定能读回来」。
pub fn to_toml(config: &McpServerConfig) -> String {
    let mut s = String::new();
    s.push_str(&format!("name = {}\n", toml_str(&config.name)));
    // ⭐ 归属层（#444）—— 省略 = 公共。
    //
    // ⚠️⚠️ **漏了这行就是静默失效**：`install` 从 scope 填了 owner、
    //    内存里也对，但**磁盘上没有** ⇒ 重启（走 `load_one`）后归属就没了，
    //    而界面上、日志里都看不出任何异常。
    //    手写序列化的通病：加字段时忘了同步三个地方（to_toml / TomlConfig / struct）。
    if let Some(owner) = &config.owner {
        s.push_str(&format!("owner = {}\n", toml_str(owner)));
    }
    // ⭐ **工具过滤（`exclude`）必须写出来**（2026-11-21，「设置」编辑态开工时补的）
    //
    // # 这是个真的数据丢失，不是洁癖
    //
    // `TomlConfig::exclude` → `tools_filter.exclude`（本文件 1128 行）读得到，
    // 但本函数**以前一个字都不写**。所以：
    //
    // ```text
    // 手写:  exclude = ["*_delete"]        ← 人写的，真的生效
    // 改个名字（整份重写）
    // 磁盘:  （那行没了）                   ← 重启后过滤器消失，且没有任何提示
    // ```
    //
    // 只要有一个「整份重写已有文件」的入口，这个洞就一定会被踩到 ——
    // 而「设置」正是那个入口。⇒ 先把它补上，再做编辑。
    //
    // ⚠️ 只写 `exclude`：`TomlConfig` 里没有 `include`（`load_one` 把它写死成
    //    空 vec），写一个读不回来的字段等于制造「文件里有、内存里没有」。
    //    `to_toml` ↔ `load_one` 必须互逆，这条由 roundtrip 测试钉住。
    if !config.tools_filter.exclude.is_empty() {
        let list: Vec<String> = config
            .tools_filter
            .exclude
            .iter()
            .map(|a| toml_str(a))
            .collect();
        s.push_str(&format!("exclude = [{}]\n", list.join(", ")));
    }
    // ⭐⭐ dgc 自营 MCP 标记（#1657）—— 只有 true 才注 X-DGC-Credential。
    //    ⚠️⚠️ **必须写在顶层**（`match transport` 之前，跟 exclude 同段）：
    //    下面 stdio / http 分支会写 `[env]` / `[headers]` 表头，一旦写到它们之后，
    //    这个键就归了表，变成 `headers.dgc_credential`（bool）——
    //    `TomlConfig.headers: BTreeMap<String,String>` 反序列化类型错 ⇒ load_one
    //    失败 ⇒「这个 server 加载失败」（leevirs 25595 用 tomllib 实测过）。
    //    行注释是跨版本提示（leevirs 25590）：≤0.9.0 读到这键会加载失败，
    //    所以 0.9.1 要先铺开、dgc registry 才上架带标记的条目。
    if config.dgc_credential {
        s.push_str("\n# 需要 legion ≥ 0.9.1\n");
        s.push_str("dgc_credential = true\n");
    }
    // ⭐ 图标 URL（安装时从 registry 写入）—— 必须写在顶层（`match transport` 之前），
    //    否则会掉进 `[env]` / `[headers]` 表里。跨版本契约：旧版读到 `icon` 会整份
    //    加载失败 ⇒ 注释标出最低版本，发版顺序由 release owner 排。
    if let Some(icon) = &config.icon {
        s.push_str("\n# 需要 legion ≥ 1.2.0\n");
        s.push_str(&format!("icon = {}\n", toml_str(icon.src())));
    }
    // ⭐⭐ **`enabled` 不再写进 toml**（2026-11-15，状态外置到 `mcp-state.json`）
    //
    // # 为什么拿掉了（一次真事故）
    //
    // 以前为了记一个 bool，点一下开关就要**整份重写配置**。而写回去的是
    // `set_enabled` 返回的内存那份 —— 它的 env **已经被 `expand_secrets` 展开成真值**：
    //
    // ```text
    // 磁盘:  GITEA_ACCESS_TOKEN = "${secret:gitea}"     ← 16 字节引用
    // 内存:  展开之后是 40 字节真 token                  ← 进程要用，应该的
    // 写回:  直接序列化内存那份 ⇒ 明文 admin token 落盘
    // ```
    //
    // ⇒ 根因不是「忘了反展开」，是**这个写盘动作本身不该发生**。
    //   开关状态现在住在 `mcp-state.json`（结构上装不下凭据）。
    //
    // ⚠️ 连带好处：本函数不再需要区分「true 时省略 / false 时写出」那套规则 ——
    //    一个分支少一处漂移的机会。
    match &config.transport {
        McpTransport::Stdio { command, args, env } => {
            s.push_str("transport = \"stdio\"\n");
            s.push_str(&format!("command = {}\n", toml_str(command)));
            if !args.is_empty() {
                let list: Vec<String> = args.iter().map(|a| toml_str(a)).collect();
                s.push_str(&format!("args = [{}]\n", list.join(", ")));
            }
            if !env.is_empty() {
                s.push_str("\n[env]\n");
                for (k, v) in env {
                    s.push_str(&format!("{k} = {}\n", toml_str(v)));
                }
            }
        }
        McpTransport::Http { url, headers } => {
            s.push_str("transport = \"http\"\n");
            s.push_str(&format!("url = {}\n", toml_str(url)));
            if !headers.is_empty() {
                s.push_str("\n[headers]\n");
                for (k, v) in headers {
                    s.push_str(&format!("{} = {}\n", toml_str(k), toml_str(v)));
                }
            }
        }
    }
    s
}

fn toml_str(s: &str) -> String {
    // 用 serde_json 的转义（比手写可靠），再换成 toml 的双引号基本串
    format!("{:?}", s)
}

/// ⭐ **这份配置在盘上该是哪个文件** —— 归属规则的**唯一出口**。
///
/// ## 它回答什么、不回答什么
///
/// | 回答 | 不回答 |
/// |---|---|
/// | 路径怎么拼（公共 vs 私有、去不去前缀）| **文件在不在** —— 那是调用方 `.exists()` 的事 |
///
/// 分开的理由：这样它可以**纯函数地测**（不用真建文件、不用碰磁盘）。
///
/// ## 规则（煊 2026-11-14 定的语义）
///
/// ```text
/// owner = None      ⇒ ~/.legion/mcp/<id>.toml
/// owner = Some(t1)  ⇒ ~/.legion/profiles/t1/mcp/<短名>.toml
/// ```
///
/// ⭐ **id 里的 `<agent>.` 前缀要去掉** —— 那是注册表的键，不是文件名。
/// `t1.gitea` 的文件叫 `gitea.toml`（住在 `profiles/t1/mcp/` 下）。
///
/// # ⚠️ 这跟 `legion-ides` 的 `LegionMcpTool::target()` 是同一套规则的**两个方向**
///
/// | 函数 | 输入 | 回答 |
/// |---|---|---|
/// | `target(short)` | 「**我**要装一个叫 short 的」 | 往哪写 |
/// | 本函数 | 「**这份已有的配置**」 | 它住在哪 |
///
/// 两者拼路径的方式必须一致，但输入不同：`target` 依赖「我是谁」（`agent_id`），
/// 本函数只看配置自己（`owner` + `id`）。
/// 所以本函数能回答「**别人**的 server 住哪」，而 `target` 不能 ——
/// 那正是 `legion-ides` 注释里那句「别人的私有不该被反推」的道理。
///
/// ## 边界：owner 有值但 id 没前缀（脏数据）
///
/// 不回退到公共（那会算错地方），也不 panic —— 用**整个 id 当文件名**。
/// 这样 `.exists()` 大概率返回 false，上层会把它归到「没配置文件」而不是凭空多一份。
pub fn config_path(cfg: &McpServerConfig, roots: &crate::paths::Roots) -> PathBuf {
    match cfg.owner.as_deref() {
        Some(agent) => {
            // `t1.gitea` → `gitea`；`gitea`（脏数据）→ `gitea`
            let prefix = format!("{agent}.");
            let short = cfg.id.strip_prefix(&prefix).unwrap_or(&cfg.id);
            roots.profile_mcp(agent).join(format!("{short}.toml"))
        }
        None => roots.mcp().join(format!("{}.toml", cfg.id)),
    }
}

/// ⭐ **把一份配置写回它该在的文件**（原子写）—— enable/disable 和 install 共用。
///
/// ## 为什么路径从 `config_path` 算，不从参数传
///
/// 「这份配置住哪」只有一条规则（`owner` 决定）。让调用方自己算路径 =
/// 允许它算错 —— 而算错的症状是「写到别处去了，界面上还是旧的」。
///
/// ## 原子性
///
/// `temp → rename`：写到一半断电/崩溃时，**要么旧的要么新的**，没有半截文件。
/// 直接 `File::create` 覆盖的话，崩在中间就是一个坏 toml ——
/// 而坏 toml 的加载失败**会让那个 server 从列表里消失**（看着像被删了）。
/// ## ⚠️⚠️ 它现在**不该用来写开关状态**（2026-11-15）
///
/// 它仍是「把一份配置写到它该住的地方」的唯一出口（路径从 [`config_path`] 算），
/// 但它做的是**整份重写**。而开关（`enabled`）已经搬到 `mcp-state.json`：
///
/// ```text
/// 为了记一个 bool 而整份重写配置文件 ⇒ 内存那份 env 已被展开 ⇒ 明文 token 落盘
/// ```
///
/// 这条代价 2026-11-15 实际付过一次（admin token 进了 `~/.legion/mcp/gitea.toml`）。
/// ⇒ `set_mcp_server_enabled` **不再调它**，改调 `McpState::save`（那个文件装不下凭据）。
///
/// 保留它是因为 `install` 那条路径真的需要「写一份新配置」（写的是**原** config，
/// 引用形式、没展开）——用的人要自己确保传进来的是那份。
pub fn write_config_atomic(
    cfg: &McpServerConfig,
    roots: &crate::paths::Roots,
) -> Result<PathBuf, String> {
    let path = config_path(cfg, roots);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, to_toml(cfg)).map_err(|e| format!("写不了 {}：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("改名不了 {}：{e}", path.display()))?;
    Ok(path)
}

pub fn load_all(manager: &mut McpManager, roots: &crate::paths::Roots) -> LoadReport {
    let (found, mut report) = scan_all(roots);

    for f in found {
        let id = f.config.id.clone();
        match manager.register(f.config) {
            Ok(()) => report.loaded.push(id),
            // ⚠️ 重名不静默覆盖（`register` 自己就拦了）——
            //    这里只是把它记进报告，让人知道哪个文件没生效
            Err(e) => report.failed.push(LoadFailure {
                path: f.path,
                reason: format!("注册失败：{e}"),
            }),
        }
    }

    report.loaded.sort();

    // ⭐⭐ ③ **应用开关状态**（必须在 `spawn_start_all` 之前）
    //
    // ⚠️ `loaded` 先 clone 一份 —— `apply_state` 要同时读 ids 和写 report，
    //    推一个 `&report.loaded` 进去借用会打架（而这个 clone 只有十几个字符串）。
    let ids = report.loaded.clone();
    apply_state(manager, roots, &ids, &mut report);

    report
}

/// 磁盘上读到的一份配置 + 它从哪来。
pub struct LoadedConfig {
    pub config: McpServerConfig,
    /// 源文件（报错 / 日志里要能指回它）
    pub path: PathBuf,
}

/// `profiles/` 下那些**有 `mcp/` 子目录**的 agent（字母序，结果可复现）。
fn agents_with_mcp_dir(roots: &crate::paths::Roots) -> Vec<String> {
    let profiles = roots.profiles();
    let mut agents: Vec<String> = match std::fs::read_dir(&profiles) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join("mcp").is_dir())
            .filter_map(|p| p.file_name().and_then(|s| s.to_str()).map(str::to_string))
            .collect(),
        // ⚠️ 读不了 profiles/ 不是致命错 —— 公共那部分照常扫
        Err(_) => Vec::new(),
    };
    agents.sort();
    agents
}

/// ⭐⭐ **扫一遍磁盘上的全部 MCP 配置**：解析成 [`McpServerConfig`]，
/// **但不 register、不 start、不建目录**（纯读）。
///
/// # 它和 `load_from_dir_owned` 的关系
///
/// `load_from_dir_owned` 是「**解析 + 注册**」一体；这个只做前半。
/// `load_all` 和 [`sync_from_disk`] 都建在它上面 ——
/// **遍历目录、过滤 `.toml`、排序、解析**这套骨架只该有一份，
/// 否则「启动加载」和「运行时重扫」迟早对同一个目录扫出不同结果。
///
/// # ⚠️ 不建目录
///
/// `load_from_dir_owned` 会 `create_dir_all`（它得保证首次启动有地方写）。
/// 这里**不能** —— 它会被 `list` 反复调，而「看一眼列表」不该产生副作用。
/// 一个手滑输入错路径的人，不该因为刷新了一下界面就多出一批空目录。
pub fn scan_all(roots: &crate::paths::Roots) -> (Vec<LoadedConfig>, LoadReport) {
    let mut found = Vec::new();
    let mut report = LoadReport::default();

    // ① 公共（客厅）
    scan_dir(&roots.mcp(), None, &mut found, &mut report);

    // ② 每个 agent 的私有房间
    for agent in agents_with_mcp_dir(roots) {
        scan_dir(
            &roots.profile_mcp(&agent),
            Some(&agent),
            &mut found,
            &mut report,
        );
    }

    (found, report)
}

/// 扫一个目录（[`scan_all`] 的一段）。
fn scan_dir(dir: &Path, owner: Option<&str>, out: &mut Vec<LoadedConfig>, report: &mut LoadReport) {
    let files = match toml_files_in(dir) {
        Ok(f) => f,
        // 目录不存在 = 合法状态（零个侧载 MCP），不是错
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            report.failed.push(LoadFailure {
                path: dir.to_path_buf(),
                reason: format!("读不了目录：{e}"),
            });
            return;
        }
    };

    for path in files {
        match load_one_in(&path, owner) {
            Ok((config, warns)) => {
                report
                    .warnings
                    .extend(warns.into_iter().map(|message| LoadWarning {
                        path: path.clone(),
                        message,
                    }));
                out.push(LoadedConfig { config, path });
            }
            Err(reason) => report.failed.push(LoadFailure { path, reason }),
        }
    }
}

/// 目录里哪些文件是配置（**已排序**）。
///
/// ## 为什么单独一个函数
///
/// 「什么叫一个配置文件」是一条**格式规则**：只认 `.toml`（目录里可能有
/// `README.md` / `.toml.bak` / `.toml.tmp` 残留）。
/// 以前它只住在 `scan_dir` 里；现在「按 id 找文件」（[`find_config`]）也要用它 ——
/// 两处各写一份的话，`find_config` 迟早会把 `.toml.bak` 当成配置读（这台机器上
/// 真有一个 `volcengine-search.toml.bak-202611210855`）。
///
/// ⚠️ `read_dir` 顺序不保证稳定（文件系统决定），而「哪个先加载」
/// 会影响「重名时谁成功」⇒ 排序让结果可复现。
fn toml_files_in(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// ⭐ **某个 id 的配置文件在哪**（`None` = 盘上没有这份）。
///
/// ## 为何要扫、不拼路径
///
/// `config_path(cfg, roots)` 需要 **cfg**，而拿到 cfg 需要先读文件 ——
/// 鸡生蛋。拼路径就等于自己重施一遍归属规则，而那个规则只有
/// [`config_path`] 一个出口；算错的症状是「明明在呀，但点编辑说没文件」。
///
/// ⇒ 反过来做：沿着跟 [`scan_all`] **同一批目录**扫，用**同一套 id 算法**
/// （`<agent>.<文件名>`，见 `parse_raw`）推，命中的就是它。
///
/// ⚠️ 目录只有十几个文件，代价可以忽略；而它的好处是**不可能跟加载走两套**。
pub fn find_config(roots: &crate::paths::Roots, id: &str) -> Option<(PathBuf, Option<String>)> {
    let mut cands: Vec<(PathBuf, Option<String>)> = Vec::new();
    if let Ok(files) = toml_files_in(&roots.mcp()) {
        cands.extend(files.into_iter().map(|p| (p, None)));
    }
    for agent in agents_with_mcp_dir(roots) {
        if let Ok(files) = toml_files_in(&roots.profile_mcp(&agent)) {
            for p in files {
                cands.push((p, Some(agent.clone())));
            }
        }
    }
    cands.into_iter().find(|(p, owner)| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        match owner {
            Some(a) => id == format!("{a}.{stem}"),
            None => id == stem,
        }
    })
}

/// **读一份配置的磁盘原样**（`${secret:x}` **不展开**）—— 给「设置」编辑用。
///
/// 返回 `(配置, 警告)`；警告是「这文件里有被忽略的字段」那个。
///
/// ⚠️ 别把它当成 [`load_one`] 的便宜版：两者用途**相反**。
/// 本函数的输出可以直接 `write_config_atomic` 回盘（引用还在）；
/// `load_one` 的输出**绝不能**回盘（里面是真 token）。
pub fn read_raw(
    path: &Path,
    owner_override: Option<&str>,
) -> Result<(McpServerConfig, Vec<String>), String> {
    parse_raw(path, owner_override)
}

/// ⭐⭐ **两份配置是不是「同一份」——`enabled` 不参与比较**（2026-11-15）。
///
/// # 为什么必须排除 `enabled`（不这样做就是灾难）
///
/// `enabled` 现在有两个不同来源：
///
/// | 来源 | 值 |
/// |---|---|
/// | 磁盘 toml（`to_toml` 不写它，读时置 true） | 永远 `true` |
/// | 内存里（`set_enabled` 改过 / 状态文件覆盖过） | 可能是 `false` |
///
/// ⇒ 直接 `a == b` 的话，一个**被人关掉的 server 永远“内容变了”**，
/// 于是每次 sync 都 unregister + register 一次 ——
/// **每次都把进程杀了重建，而且把用户的“关掉”重置成“开”**。
///
/// 开关是【状态】，住 `mcp-state.json`；配置是【配置】，住 toml。
/// 两条轴不同，不该在一个等式里碰面。
///
/// # 为什么不用「手写比每个字段」
///
/// 那会漏：以后给 `McpServerConfig` 加字段时，人得记得回来同步这里。
/// （`to_toml` 漏写 `enabled` 就是这么发生的。）
/// 用 clone + 归一化，新字段**自动被覆盖**，只有 `enabled` 被排除。
fn same_content(a: &McpServerConfig, b: &McpServerConfig) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.enabled = true;
    b.enabled = true;
    a == b
}

/// 一次磁盘对齐发生了什么。
#[derive(Debug, Default)]
pub struct SyncReport {
    /// 磁盘有、内存没有 ⇒ 刚注册上
    pub added: Vec<String>,
    /// 两边都有但内容不同 ⇒ 已重注册（⚠️ 原进程被收掉了）
    pub changed: Vec<String>,
    /// 内存有、磁盘没有了 ⇒ **只报告，不动**（见 [`sync_from_disk`] 的说明）
    pub removed: Vec<String>,
    /// 解析 / 注册时的问题
    pub load: LoadReport,
}

impl SyncReport {
    /// 什么都没变（调用方据此决定要不要打日志 —— 静默的正常的 list 不该刷屏）。
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.changed.is_empty()
            && self.removed.is_empty()
            && self.load.failed.is_empty()
            && self.load.warnings.is_empty()
    }
}

/// ⭐⭐ **磁盘 → 内存对齐**（#524，2026-11-15）—— 不重启就生效。
///
/// # 病是什么
///
/// `load_all` 全仓只有一个调用点（启动时 `setup()`）。之后**没有任何回读路径**：
/// 用户改了 `~/.legion/mcp/x.toml`，内存里永远是旧的，而 `list` / `attach`
/// 又都读内存 ⇒ **只能重启**。
///
/// # 为什么是「读的时候对账」而不是 watch（煊 2026-11-14 定的）
///
/// watch 有个回环：`install` 自己写 toml → watcher 触发 → 又刷一次 → …
/// 要防它就得做防抖 + 区分「我写的」和「用户写的」。
/// **为了一个懒刷新，引进一整套状态机。**
/// 对账天然绕开：磁盘是唯一真值，读的时候比一下。
///
/// # 三个分类，为什么第三个不能自动删
///
/// | 磁盘 | 内存 | 做了什么 |
/// |---|---|---|
/// | 有 | 无 | `register` |
/// | 有（变了）| 有 | `unregister` + `register` |
/// | **无** | 有 | **只报告** |
///
/// ⚠️ 第三个不自动删的理由：`unregister` 会连带把 attach 也弄没，
/// 而**“文件不见了”不等于“你想删掉它”** —— 人的 `rm` 可能是手滑、
/// 可能是编辑器存盘时改名、可能是挂载盘掉了。
/// 真想删走 `remove`（它会删配置 + 摘 attach + 清注册表），那才是有意图的动作。
///
/// # ⚠️ 第二个的代价：进程会被收掉
///
/// `unregister` 删 Entry ⇒ `client` Drop ⇒ 子进程被杀。这是对的
/// （配置变了就该重连），但调用方得知道：**别在对话中途悄悄 sync**。
///
/// # ⚠️ 不能用 `register` 去覆盖
///
/// `register` 重名直接报错（D14 的防呆，对）—— 所以改配置必须先 `unregister`。
pub fn sync_from_disk(manager: &mut McpManager, roots: &crate::paths::Roots) -> SyncReport {
    let (found, load) = scan_all(roots);
    let mut out = SyncReport {
        load,
        ..Default::default()
    };

    // 磁盘：(id -> config)，同 id 多份时**先到的算**（跟注册表一致）
    let mut disk: std::collections::BTreeMap<String, (McpServerConfig, PathBuf)> =
        std::collections::BTreeMap::new();
    for f in found {
        match disk.get(&f.config.id) {
            None => {
                disk.insert(f.config.id.clone(), (f.config, f.path));
            }
            // ⚠️ 不静默吞：两个文件抢同一个 id，得说清哪个没生效
            Some(first) => out.load.failed.push(LoadFailure {
                path: f.path,
                reason: format!(
                    "id \"{}\" 跟 {} 重了，以先扫到的那个为准",
                    f.config.id,
                    first.1.display()
                ),
            }),
        }
    }

    // 内存：(id -> config)，**只取配置，不看状态**
    let mem: std::collections::BTreeMap<String, McpServerConfig> = manager
        .list()
        .into_iter()
        .map(|(id, cfg, _)| (id.to_string(), cfg.clone()))
        .collect();

    // ⚠️ 收集完再改：不能一边遍历 `disk` 一边改 manager
    //    （manager.list() 的返回值借了 manager，上面已经 clone 完了，没问题）
    for (id, (cfg, path)) in &disk {
        match mem.get(id) {
            None => match manager.register(cfg.clone()) {
                Ok(()) => out.added.push(id.clone()),
                Err(e) => out.load.failed.push(LoadFailure {
                    path: path.clone(),
                    reason: format!("注册失败：{e}"),
                }),
            },
            Some(old) if !same_content(old, cfg) => {
                // ⚠️ **先记住开关，重建后要还回去**。
                //
                // `register` 用的是磁盘那份，它的 `enabled` **永远是 true**
                // （`to_toml` 不写这个字段）⇒ 不还回去的话，一个被人关掉的
                // server 只要配置改一下就**自己变回开着**，而人以为自己只改了行 url。
                //
                // 为什么不靠「反正 `apply_state` 会从状态文件读回来」：
                // 那要求“开关一定已落盘”。而内存里的状态比磁盘**新**的情况是存在的
                // （刚点完开关，写盘还失败过）——那时以内存为准才对。
                let was_enabled = old.enabled;

                // 先 `unregister` 再 `register`：`register` 重名会报错。
                // ⚠️ `unregister` 删 Entry ⇒ `client` Drop ⇒ 进程被杀（故意的）。
                manager.unregister(id);
                match manager.register(cfg.clone()) {
                    Ok(()) => {
                        if !was_enabled {
                            // 刚 register 进来 ⇒ 确定在，`set_enabled` 不会报 NoSuchServer
                            if let Err(e) = manager.set_enabled(id, false) {
                                out.load.failed.push(LoadFailure {
                                    path: path.clone(),
                                    reason: format!(
                                        "新配置已生效，但把「关着」还回去时失败了：{e}"
                                    ),
                                });
                            }
                        }
                        out.changed.push(id.clone());
                    }
                    Err(e) => out.load.failed.push(LoadFailure {
                        path: path.clone(),
                        reason: format!("重新注册失败（旧的那份已从注册表移除）：{e}"),
                    }),
                }
            }
            // 内容一样 ⇒ 什么都不做（绝大多数情况走这里）
            Some(_) => {}
        }
    }

    // 内存有、磁盘没了的 —— **只报告**
    for id in mem.keys() {
        if !disk.contains_key(id) {
            out.removed.push(id.clone());
        }
    }

    // ⭐ 新注册的 / 重注册的要**重新应用开关状态**
    //
    // ⚠️ 不重应用的话：一个被人关掉的 server，在它的配置被改过之后
    //    （走 `changed` 分支重建了 Entry）会**变回开着的** ——
    //    而人以为自己只是改了行 url。
    let need_state: Vec<String> = out
        .added
        .iter()
        .chain(out.changed.iter())
        .cloned()
        .collect();
    if !need_state.is_empty() {
        let mut state_report = LoadReport::default();
        apply_state(manager, roots, &need_state, &mut state_report);
        out.load.failed.extend(state_report.failed);
        out.load.warnings.extend(state_report.warnings);
    }

    out.added.sort();
    out.changed.sort();
    out.removed.sort();
    out
}

/// ⭐⭐ **把 `mcp-state.json` 的开关状态应用到这批 id 上**（2026-11-15）。
///
/// # 为什么要单独一层（`load_all` 和 `sync_from_disk` 共用）
///
/// 两处都需要「新来的/变了的 server 要按人设的开关走」。写两份的话，
/// 早晚有一边忘了调用 —— 而症状是那个 server 被人关掉后又自己起来了（静默）。
///
/// # ⚠️ 必须在 `spawn_start_all` 之前跑
///
/// `start_all` 只看 `config.enabled`。先起再关 = 白起一堆进程
/// （那正是 #535 要治的 156 MB 常驻）。
///
/// # ⚠️ 为什么读失败不拖垮调用方
///
/// 状态文件坏了（JSON 语法错）时，配置还是好的 —— 把整批 server 弄没
/// 比「全部退回默认开」重得多。⇒ 记进 `report.failed`（带路径 + 原因，
/// 让上层 `write_log` 能写到日志文件），然后**当空的继续**。
///
/// ⚠ 「当空的」= 全部当开。那是**已知的降级方向**：宁可多起几个 server
/// （人能看见、能再关），也不要凭空把人的设置全清掉还不说。
fn apply_state(
    manager: &mut McpManager,
    roots: &crate::paths::Roots,
    ids: &[String],
    report: &mut LoadReport,
) {
    let state_path = roots.mcp_state();
    let state = match crate::mcp::state::McpState::load(&state_path) {
        Ok(s) => s,
        Err(e) => {
            report.failed.push(LoadFailure {
                path: state_path,
                reason: format!("{e}（本次全部按「开」处理）"),
            });
            return;
        }
    };

    if state.version > crate::mcp::state::FILE_VERSION {
        report.warnings.push(LoadWarning {
            path: state_path.clone(),
            message: format!(
                "状态文件版本 {} 比 legion 认识的新（{}）—— 已按认识的部分读取，\
                 未知内容会在下次写盘时丢失",
                state.version,
                crate::mcp::state::FILE_VERSION
            ),
        });
    }

    // ⚠️ 遍历**调用方给的 id**（刚加载/刚注册的）而不是直接遍历 state ——
    //    state 里可能有**已被删掉配置**的残留 id，那不是错误，
    //    但也不该把不存在的 server 「应用」一遍。
    for id in ids {
        if state.is_enabled(id) {
            continue; // 默认就是开 —— 绝大多数情况走这里
        }
        // ⚠️ 不能 `let _ =` 静默吞掉：真不在的话，用户会看到 server 开着（错的），
        //    却没有任何线索说是状态没应用上。
        if let Err(e) = manager.set_enabled(id, false) {
            report.failed.push(LoadFailure {
                path: state_path.clone(),
                reason: format!("状态里说 {id} 该关着，但应用失败：{e}"),
            });
        }
    }
}

/// 读一个 toml 文件 → [`McpServerConfig`]（校验全在这一层）。
///
/// 返回 `(配置, 被忽略字段的警告)` —— 警告不是失败，只是「有些东西没生效」。
///
/// # ⚠️⚠️ `owner` 决定 secret 按哪个作用域展开（#444 阶段 5 的漏）
///
/// 一个 toml 的 `env` 里写 `${secret:gitea}` 时，**用谁的域解析**？
///
/// | toml 里 | 展开用 | 语义 |
/// |---|---|---|
/// | `owner = "t1"` | `Scope::Agent("t1")` | 这是 t1 的私人 server，读 t1 房间里的 |
/// | 省略 `owner` | `Scope::Root` | 公共 server，只读 `~/.legion/secrets/` |
///
/// ## 🐛 2026-11-13 的 bug：这里固定用了 `Scope::Root`
///
/// 后果是**「装完能用、重启就废」**：
///
/// ```text
/// install（内存，走 Scope::Agent(t1)）→ 读到 t1 的 secret ✓
/// 重启 → load_one（固定 Scope::Root）→ 读不到 → 加载失败 ✗
/// ```
///
/// ⇒ 而 `install` 返回的是 `status: connected`，所以**装的时候完全看不出问题**。
/// 这是最难受的形态：**成功和失败隔了一次重启**。
///
/// ## 为什么「按 `owner` 定 scope」是对的，不是权宜之计
///
/// 这正是 #444 第四节的判据：**展开在定义处求值**。
/// 「定义处」= 这个文件自己声明的归属，跟谁加载它、谁 attach 它无关。
///
/// ⚠️ 反过来做（按调用者/加载者的身份）就是动态作用域 ——
/// 同一个文件换个 agent 加载就读到不同的值，没人会怀疑文件本身。
pub fn load_one(path: &Path) -> Result<(McpServerConfig, Vec<String>), String> {
    load_one_in(path, None)
}

/// [`load_one`] 的**带归属版本** —— `owner` 非 None 时它**覆盖** toml 里写的归属。
///
/// # ⚠️ 为什么覆盖必须发生在**展开 secret 之前**
///
/// `env` 里的 `${secret:x}` 按 `scope` 解析，而 scope 来自 owner：
///
/// ```text
/// owner = "t1"  → Scope::Agent("t1") → 读 profiles/t1/secrets/
/// owner = None  → Scope::Root        → 读 secrets/
/// ```
///
/// 如果先按 toml 的 owner 展开、事后再改 owner 字段，**secret 已经用错域读完了** ——
/// 于是 `profiles/t1/mcp/gitea.toml` 里省略 owner 的配置会去读公共 secret，
/// 而且**看不出来**（值是对的，只是不是自己的那份）。
///
/// ⇒ 归属覆盖和 id 前缀都必须在**读 secret 之前**完成。
fn load_one_in(
    path: &Path,
    owner_override: Option<&str>,
) -> Result<(McpServerConfig, Vec<String>), String> {
    // ⭐ 读 → 解析 → 展开，**两个阶段各有唯一出口**（2026-11-21 拆的）
    //
    // | 阶段 | 函数 | 给谁用 |
    // |---|---|---|
    // | 只解析（`${secret:}` 原样留着） | [`parse_raw`] | 「设置」编辑态（**要重写回文件**）|
    // | 解析 + 展开（真值） | 本函数 | 起进程 / 注册 |
    //
    // ⚠️⚠️ **这条分叉必须有**：`scan_all` 走的是本函数 ⇒ 它拿到的是**展开后**的
    // 配置。拿那份去 `write_config_atomic` 就是把明文 token 写回磁盘 ——
    // 2026-11-15 已经为这件事付过一次代价（`state.rs` 开头那段）。
    let (config, warnings) = parse_raw(path, owner_override)?;
    let scope = crate::domain::scope::Scope::from_agent(config.owner.clone());
    // ⭐ #826：`Roots` 只算一次，**解析用哪棵树、告警里报哪个路径就是同一棵树** ——
    //    两处各自 `detect()` 不是性能问题，是「警告里的路跟真读的路是不是同一个」的问题。
    let roots = crate::paths::Roots::detect();
    let (expanded, uses) = expand_secrets_with(&config, |m| expand_map_scoped(m, &roots, &scope))?;
    if let Some(agent) = scope.agent_id() {
        warn_public_fallbacks(agent, &config.id, &uses, &roots.secrets());
    }
    Ok((expanded, warnings))
}

/// **只解析、不展开** —— 给「编辑已有配置」用。
///
/// ## 为什么它必须存在（不是顺手拆个函数）
///
/// [`load_one_in`] 在解析后立刻把 `env` / `headers` 里的 `${secret:x}`
/// 展开成真 token。那是**起进程**需要的，但**写盘**绝不能拿那份：
///
/// ```text
/// 磁盘:  GITEA_ACCESS_TOKEN = "${secret:gitea}"   ← 16 字节引用
/// 内存:  ……40 字节真 token……
/// 编辑保存（整份重写）⇒ 明文落盘
/// ```
///
/// ⇒ 编辑的输入必须是**磁盘原样**，所以要有这条不展开的路。
fn parse_raw(
    path: &Path,
    owner_override: Option<&str>,
) -> Result<(McpServerConfig, Vec<String>), String> {
    // ── id = 文件名（私有目录加 `<agent>.` 前缀）──
    let base = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("文件名不是合法 UTF-8：{}", path.display()))?
        .to_string();
    let id = match owner_override {
        Some(agent) => format!("{agent}.{base}"),
        None => base,
    };
    validate_id(&id)?;

    let raw =
        std::fs::read_to_string(path).map_err(|e| format!("读不了 {}：{e}", path.display()))?;
    let cfg: TomlConfig = toml::from_str(&raw).map_err(|e| format!("toml 解析失败：{e}"))?;

    // ── 归属（⚠️ 必须在任何展开之前定，见 `load_one_in` 那段注释）──
    //
    // ⭐ 目录归属优先于文件自称（见 `load_from_dir_owned`）
    //    公共目录（无 override）时回落到文件自己写的 owner。
    let effective_owner = owner_override
        .map(str::to_string)
        .or_else(|| cfg.owner.clone());
    // ⚠️ 这里**不展开** —— `cfg.env` / `cfg.headers` 原样带着 `${secret:x}` 往下走。
    //    展开是 `load_one_in` 的事（「起进程」那一侧）。

    // ── 三种传输各自必填什么 ──
    let transport = match cfg.transport.as_str() {
        "stdio" => McpTransport::Stdio {
            command: cfg
                .command
                .ok_or_else(|| "transport = \"stdio\" 但没写 command".to_string())?,
            args: cfg.args,
            env: cfg.env.into_iter().collect(),
        },
        "http" => McpTransport::Http {
            url: cfg
                .url
                .ok_or_else(|| "transport = \"http\" 但没写 url".to_string())?,
            headers: cfg.headers.into_iter().collect(),
        },
        other => {
            return Err(format!(
                "不认识的 transport = \"{other}\"（只支持 stdio / http）"
            ))
        }
    };

    // ── 见「已知但不支持」那几个字段的警告收集 ──
    //
    // ⚠️ `enabled` 现在回到这个名单了，但**理由跟以前完全不同**（2026-11-15）：
    //
    // | 时期 | 为什么不生效 |
    // |---|---|
    // | 2026-11-10 之前 | 「工具过滤 / 启动逻辑还没做」—— 那时它真的没意义 |
    // | 2026-11-10 ~ 11-15 | **生效**，代价是改一个 bool 要重写整份配置 ⇒ 明文 token 落盘 |
    // | 现在 | 状态搬到 `mcp-state.json`（结构上装不下凭据），toml 里这个键只剩向后兼容 |
    //
    // ⚠️ 所以**必须报警告**：用户改了 toml 里的 `enabled` 发现没反应，
    //    不告诉他的话，他会一直以为自己设生效了。
    let mut warnings = Vec::new();
    // ⭐ 图标 URL 走同一道安全闸；坏图标只丢图标（+ warning），不拖垮 server。
    let icon = match cfg.icon.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(src) => match Icon::parse_src(src) {
            Some(icon) => Some(icon),
            None => {
                warnings.push(
                    "`icon` 地址不安全（只接受 https: / data:image/，且不能带凭证）—— 已忽略"
                        .to_string(),
                );
                None
            }
        },
        None => None,
    };
    if cfg.enabled.is_some() {
        warnings.push(
            "`enabled` 已废弃（状态改存在 `~/.legion/mcp-state.json`）—— \
             这里写的值**不生效**，请用界面上的开关"
                .to_string(),
        );
    }
    // ⚠️ `exclude` **不在这个名单里了**（#314 批 4）：它现在真生效。
    if cfg.guidance.is_some() {
        warnings.push("`guidance` 被忽略 —— legion 还没实现 server 级行为铁则".to_string());
    }

    Ok((
        McpServerConfig {
            // ⭐ 归属从 toml 读 —— 不然 install 写进去的 owner 重启就丢了
            owner: effective_owner,
            // ⚠️ **不用 `cfg.enabled`**（废弃字段，见 `TomlConfig::enabled` 的说明）。
            //    真正的开关状态在 `load_all` 里从 `mcp-state.json` 覆盖。
            enabled: true,
            id: id.clone(),
            // ⚠️ name 省略时退化成 id —— 一个文件只写 transport 也能用
            name: cfg.name.unwrap_or(id),
            tools_filter: crate::domain::mcp::ToolFilter {
                include: vec![],
                exclude: cfg.exclude,
            },
            // ⭐ dgc 标记从 toml 读（省略 = false，第三方 server 不注凭据）
            dgc_credential: cfg.dgc_credential,
            icon,
            transport,
        },
        warnings,
    ))
}

// ============ ④ 校验 ============

/// id 会**变成文件名**，所以要挡掉能破坏路径的字符。
///
/// ⚠️ 判据：**id 是标识符，不是显示名。** 显示名走 `name` 字段（可以中文）。
/// ⚠️ `pub(crate)` 是给 `crate::registries` 复用的（订阅源 id 也要变成文件名）。
///
/// ## 为什么共用一份而不是各写一份
///
/// 两边的规则**一字不差**（ASCII 字母数字 / `-` / `_` / `.`，不许 `.` 开头），
/// 而且失败方式一样：名字带着 `/` 或 `..` 就变成**路径穿越**。
/// 各写一份 ⇒ 迟早一边补了规则另一边没补，而漏的那条正是安全边界。
pub(crate) fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("id（文件名）是空的".to_string());
    }
    // 允许：字母数字、`-`、`_`、`.`（但不允许以 `.` 开头 —— 隐藏文件）
    let ok = id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !ok {
        return Err(format!(
            "id（文件名）{id:?} 只能包含字母、数字、`-`、`_`、`.` —— \
             中文 / 空格 / 斜杠都不行（它同时是注册表的键）"
        ));
    }
    if id.starts_with('.') {
        return Err(format!("id（文件名）{id:?} 不能以 `.` 开头"));
    }
    Ok(())
}

/// 一处「这个槽位的 secret 读的是**公共兜底层**」的记录（#826）。
///
/// 不是错误 —— 公共兜底是 `/etc` 语义，**有人靠它活着**（见
/// [`crate::secrets::resolve_with_roots`] 的文档）。它只是「这个值不是这个
/// agent 自己的那份」这个事实，此前被 `.map(|r| r.value)` 吃掉了。
///
/// ⚠️ 别拿它做权限判断（那是 `owner` 的事），它只回答「这值哪来的」。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PublicSecretUse {
    /// 配置里的**槽位名**（env 变量名 / header 名）—— 用户能改的那一格
    key: String,
    /// `${secret:名字}` 里的**名字** —— 磁盘上的文件名
    secret: String,
}

// 测试专用：`warn_public_fallbacks` **打算**发 warn 的次数（按线程）。
//
// ## 为什么这个计数器有必要（#1013）
//
// 现场是：值对（`Bearer PUBLIC`），但 `catch_warns` 收到 **0 条** warn。
// 而「业务压根没打算发」和「打算发、投递丢了」在**只看捕获侧时长得一模一样** ——
// 这正是本仓反复撞的那个病根：`看见 0` 和 `没看见` 不可分。
//
// 计数放在 `tracing::warn!` 之前，于是两个数互相独立：
//
// | attempts 增量 | caught | 结论 |
// |---|---|---|
// | 0 | 0 | 业务没走到 warn（真逻辑 bug，不是投递问题） |
// | 1 | 0 | **投递丢了**（callsite `Interest` 缓存 / subscriber 槽位被占） |
// | 1 | 1 | 正常 |
//
// ⚠️ **位置实测过：放宏之前还是之后都行（这条原本我猜错了）。**
//
//    我一开始写的是「必须在宏之前，因为 `Interest::never()` 时宏会提前 return，
//    把计数一起跳过」——然后做了变异验证：把计数挪到宏**之后**，重跑 secret_origin
//    整组，**5 条全绿**（包括那条自检）。⇒ `tracing::warn!` 只是个条件块，
//    拒收时跳过的是**事件创建**，不是整个函数。
//
//    所以位置不是判据，这里保留在宏之前纯属读起来贴着 warn 源。
//    真正被测试守住的是「计数**不挂在投递成功上**」（见
//    `探针自检_投递被拒时发出侧仍然记数`）。
//
// ## 为什么是 thread-local 而不是全局 atomic
//
// 测试并行跑，别的线程也会调 `warn_public_fallbacks`。全局计数会被它们
// 污染，读出来的「增量」不可信。而 `catch_warns` 本身就是线程局部的
// （`tracing::subscriber::with_default`），所以「本线程的打算发」正好对上
// 「本线程的捕获」。
//
// ⚠️ 写窗口极窄（单条语句），不做原子性保证；它只服务于「同一线程内
// 一增一读」这一种用法。
#[cfg(test)]
thread_local! {
    static WARN_PUBLIC_FALLBACKS_ATTEMPTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 本线程累计「打算发」的次数。**只在 `#[cfg(test)]` 下存在。**
#[cfg(test)]
fn warn_public_fallbacks_attempts() -> usize {
    WARN_PUBLIC_FALLBACKS_ATTEMPTS.with(|c| c.get())
}

/// 一个 server 的配置展开完，把「哪些槽位其实用的是公共层」**攒成一条**警告。
///
/// ## 为什么是汇总不是逐条
///
/// 一个 server 展开 8 个 key 就发 8 条 warn，日志会被自己的噪音烦死 ——
/// 而它们说的是**同一件事**（这个 agent 少了 n 份私有凭据）。
///
/// ## 字段为什么必须结构化
///
/// `agent` / `server` / `keys` / `secrets` / `path` 都走 tracing 的 field ——
/// 以后要按 agent 聚合「谁一直在用别人的凭据」靠字段，不靠正则挠日志。
///
/// ⚠️ **只 warn，不 error** —— 现网有部署就依赖回落在工作，
/// 升成 error 会当场打断别人的 MCP（本 issue 的硬约束）。
fn warn_public_fallbacks(agent: &str, server: &str, uses: &[PublicSecretUse], public_dir: &Path) {
    if uses.is_empty() {
        return;
    }

    // ⚠️ 去重但**保序** —— 同一个 secret 被两个槽位引用（或一个值里引用两次）
    //    是常见情况，不该让一条日志里出现两遍。
    // ⚠️ 去重直接在结构体上做，**别先把两个字段拼成字符串再拆回来** ——
    //    那等于自己造了个分隔符协议，还得担心名字里会不会出现那个字符。
    let mut uniq: Vec<&PublicSecretUse> = Vec::new();
    for u in uses {
        if !uniq.contains(&u) {
            uniq.push(u);
        }
    }
    let keys: Vec<&str> = uniq.iter().map(|u| u.key.as_str()).collect();
    let secrets: Vec<&str> = uniq.iter().map(|u| u.secret.as_str()).collect();
    // 人能读的那一串（`KEY←${secret:名字}`，一个槽位一格）与上面两个机器字段**同源**，
    // 不靠再拆一次字符串。
    let detail: Vec<String> = uniq
        .iter()
        .map(|u| format!("{}←${{secret:{}}}", u.key, u.secret))
        .collect();

    #[cfg(test)]
    {
        WARN_PUBLIC_FALLBACKS_ATTEMPTS.with(|c| c.set(c.get() + 1));
    }

    tracing::warn!(
        agent = %agent,
        server = %server,
        keys = %keys.join(","),
        secrets = %secrets.join(","),
        path = %public_dir.display(),
        "MCP 配置里有 {} 处 secret 来自公共兜底层（/etc 语义，谁都能读），不是 agent「{}」自己的：{}。\n\
         ⚠️ 值是对的，只是**不是你的那份** —— 出了事会记在别人名下（#825 就是这么撞的）。\n\
         要换回自己的：把那个名字放进该 agent 的 `secrets/` 下；确实想共用就别动。",
        detail.len(),
        agent,
        detail.join("\u{3001}"),
    );
}

/// 把 `{KEY: "${VAR}"}` 展开成真值。
///
/// ## ⚠️ 为什么必须在这里展开（而不是塞给子进程时再说）
///
/// **实测：legion 之前完全没有展开逻辑。**
///
/// ```text
/// $ grep -rn '\${' crates/legion-core/src/
/// （零结果）
/// ```
///
/// 而 `StdioTransport::spawn` 是 `cmd.env(k, v)` —— 会把 `${GITEA_TOKEN}`
/// 这串**字面量**当值塞给子进程。装上去就是一个必然失败的 MCP，
/// 且**失败信息完全无法定位**（server 只会说「认证失败」）。
///
/// ## ⚠️⚠️ 顺手挡掉「占位符活到运行时」
///
/// **workbuddy 实证（2026-11-03，我亲手复现的）**：它的 token 填的是
/// `<您的令牌>`，结果 ——
///
/// ```text
/// mcp-tool-list.json → 26 个工具 ✅
/// initialize         → 握手成功 ✅
/// tools/list         → 26 个工具 ✅
/// tools/call         → ❌ "Cannot convert argument to a ByteString because
///                          the character at index 8 has a value of 24744"
///                       （24744 = 「您」的 Unicode 码点 U+60A8）
/// ```
///
/// **这个错误没人能定位。** 谁能想到 `24744` 是「您」？
///
/// ⇒ 判据：**`${VAR}` 展开后的最终值如果还是占位符样子，就在这里报错**，
/// 别让它活到运行时。
///
/// 秘密按 `scope` 解析（#444 阶段 3）。按 `scope` 展开一张表（生产路径）。
///
/// ⚠️ 参数里带 `scope` 而不是固定根域 —— 见 [`load_one`] 的文档：
/// 一个文件用哪个域展开，由**它自己声明的 `owner`** 决定（定义处求值）。
///
/// 两个调用方各有各的 scope 来源：
///
/// | 调用方 | scope 来自 |
/// |---|---|
/// | `load_one`（从磁盘加载） | 文件里的 `owner` 字段 |
/// | `install`（从参数构造） | `LegionScope::agent_id` |
///
/// ⇒ **同一个文件在哪加载，用哪个域就一致了** —— 这是阶段 5 那个
/// 「装完能用、重启就废」的 bug 的修法。
///
/// ⚠️ 走 [`crate::secrets::resolve_with_roots`] 而不是 `read_from` 的**唯一理由**：
/// 根域引用了一个只在子域存在的名字时，要报 [`crate::secrets::SecretError::WrongScope`]
/// —— 那条错误会明确说「**别把它复制到根域**」。
/// 换成 `read_from` 的话报错是「请写入 ~/.legion/secrets/x」，
/// 照做就把私人凭据变成公共的了。
fn expand_map_scoped(
    raw: &BTreeMap<String, String>,
    roots: &crate::paths::Roots,
    scope: &crate::domain::scope::Scope,
) -> Result<(BTreeMap<String, String>, Vec<PublicSecretUse>), String> {
    // ⭐⭐ #826：这里原来写的是 `.map(|r| r.value)` —— `Resolved.from` 就在那一格被吃掉。
    //    现在**整个 `Resolved` 往上走**（见 `expand_vars_with` 的 `is_public()`），
    //    由本函数判断「这算不算回落」。
    let (map, uses) = expand_map_with(raw, |name| {
        crate::secrets::resolve_with_roots(roots, name, scope).map_err(|e| e.to_string())
    })?;

    // ⚠️ 根域（没有 owner）读到的**只能是**公共层 —— 那不是「回落」，是没得选。
    //    把它也报成警告的话，每个单机人的配置都会刷屏，真正的回落就淹没了。
    let uses = if scope.agent_id().is_some() {
        uses
    } else {
        Vec::new()
    };
    Ok((map, uses))
}

/// 把一个**已经解析出来的** config 里的 `${secret:}` / `${VAR}` 展开成真值。
///
/// ## 这是给谁用的：`legion_mcp install`
///
/// ⚠️⚠️ **磁盘上和内存里的 config 是两种形态，别搞混**
///
/// | 位置 | env / headers 里是什么 | 为什么 |
/// |---|---|---|
/// | **磁盘上的 toml** | `"${secret:t1gitea}"`（引用） | 配置可以到处飞，真值只留在原地 |
/// | **内存里的 `McpServerConfig`** | 真值 | 起进程要真值，它是 `Command::env()` 的参数 |
///
/// [`load_one`] 从磁盘读时天然走完这条链（读引用 → 展开 → 返回真值）。
/// 但 `install` 是**从参数直接造 config**的，它没经过 `load_one` ——
/// 于是 `register` 拿到的是引用形式，进程 env 里躺着字面量
/// `${secret:t1gitea}`（**17 字符**），gitea-mcp 报 `invalid token`。
///
/// 🐛 2026-11-13 实测（t1 装自己的 gitea 时撞的）：`legion_mcp install` 之后
/// 立刻调 `get_me` 报错；`ps eww` 看到进程 env 是字面量；
/// **重启 legion 就好了**（重启走 `load_one`，会展开）。
/// 「装完要重启」这个行为本身就是 bug 的证词。
///
/// ## ⚠️ 不能反过来用：别拿它的输出去落盘
///
/// 展开后的 config 写进 toml 就是**明文 token**
/// —— 那正好推翻 `secrets` 的初衷（[`crate::secrets`] 模块文档：
/// 「配置可以到处飞，真值只留在原地」）。
/// ⇒ `install` 必须**写盘用原 config、注册用返回值**。
pub fn expand_secrets(cfg: &McpServerConfig) -> Result<McpServerConfig, String> {
    expand_secrets_scoped(
        cfg,
        &crate::paths::Roots::detect(),
        &crate::domain::scope::Scope::Root,
    )
}

/// ⭐⭐ [`expand_secrets`] 的**作用域版本** —— 秘密按 `scope` 解析（#444 阶段 5）。
///
/// ## 这是「agent 能用自己的凭据」的最后一块拼图
///
/// `install` 的 `env` 写 `${secret:gitea}`，展开时按**装它的那个 agent 的域**解析：
///
/// ```text
/// t1 install：${secret:gitea}
///   ① profiles/t1/secrets/gitea   ← t1 自己的（赢）
///   ② ~/.legion/secrets/gitea     ← 公共兜底
///
/// 没有 scope（人 / 测试 / 探针）：只看 ~/.legion/secrets/
/// ```
///
/// ⚠️ **为什么必须按 scope 展开，而不是固定读根域**
///
/// 固定读根域的话，t1 想用自己的 token 就只有两条路：
/// 把 token 复制进公共目录（**私人变公共**），或者写 wrapper 脚本读私有文件
/// （**配置里不含秘密但绕过了 secrets 机制**）。
/// 2026-11-13 这两条我都走过 —— 前者让 t1 的 token 对所有 agent 可见，
/// 后者让 t2 的 server 依赖 t1 家目录里的文件。两个都是取巧。
///
/// ## ⚠️ 展开只影响**内存里的那份**，落盘仍是引用
///
/// `action_install` 的纪律没变：**写盘用原 config（引用形式）、注册用返回值**。
/// 那条纪律在阶段 0 立的，本函数不改它。
pub fn expand_secrets_scoped(
    cfg: &McpServerConfig,
    roots: &crate::paths::Roots,
    scope: &crate::domain::scope::Scope,
) -> Result<McpServerConfig, String> {
    let (expanded, uses) = expand_secrets_with(cfg, |m| expand_map_scoped(m, roots, scope))?;
    // ⭐ #826：**整个链上唯一同时知道「哪个 server」和「哪个 agent」的地方** ——
    //    所以告警在这里发，而不是在 `expand_vars_with`（那里只有 key 名）。
    if let Some(agent) = scope.agent_id() {
        warn_public_fallbacks(agent, &cfg.id, &uses, &roots.secrets());
    }
    Ok(expanded)
}

/// [`expand_secrets_scoped`] 的**纯函数版本**（secret 目录由外面给，测试不碰用户数据）。
///
/// ⚠️ 它只认**一层**（根域），**不做跨作用域解析** —— 那是
/// [`expand_secrets_scoped`] 的事。保留它是因为一批测试只想验
/// 「`${secret:x}` 展开成什么」，不该为了作用域被迫搭一棵假 `Roots` 树。
#[cfg(test)]
fn expand_secrets_in(cfg: &McpServerConfig, secrets_dir: &Path) -> Result<McpServerConfig, String> {
    // 只认一层目录，谈不上「回落」—— 来源直接丢。
    expand_secrets_with(cfg, |m| expand_map_in(m, secrets_dir)).map(|(cfg, _)| cfg)
}

/// [`expand_secrets_scoped`] / [`expand_secrets_in`] 的**共同实现**。
///
/// 区别只在「整张 env/headers 表怎么解析」—— 一个带 scope、一个只认目录。
/// ⚠️ 抽这一层的理由跟 `expand_map_with` 一样：**「遍历几种 transport」
/// 这套骨架只该写一份**，否则加第四种 transport 时必然漏一个。
fn expand_secrets_with<F>(
    cfg: &McpServerConfig,
    expand_map: F,
) -> Result<(McpServerConfig, Vec<PublicSecretUse>), String>
where
    F: Fn(
        &BTreeMap<String, String>,
    ) -> Result<(BTreeMap<String, String>, Vec<PublicSecretUse>), String>,
{
    // ⭐ #826：env 与 headers 两个槽位的来源要**合在一起**报 —— 一个 server 只发一条警告。
    let mut uses: Vec<PublicSecretUse> = Vec::new();

    let transport = match &cfg.transport {
        McpTransport::Stdio { command, args, env } => {
            let (env, u) = expand_map(&env.iter().map(|(k, v)| (k.clone(), v.clone())).collect())?;
            uses.extend(u);
            McpTransport::Stdio {
                command: command.clone(),
                args: args.clone(),
                env: env.into_iter().collect(),
            }
        }
        McpTransport::Http { url, headers } => {
            let (headers, u) = expand_map(
                &headers
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            )?;
            uses.extend(u);
            McpTransport::Http {
                url: url.clone(),
                headers: headers.into_iter().collect(),
            }
        }
    };
    Ok((
        McpServerConfig {
            // ⚠️ 归属 / 图标都必须跟着走 —— 展开只换 env / headers，其余字段一个字都不能动
            icon: cfg.icon.clone(),
            owner: cfg.owner.clone(),
            enabled: cfg.enabled,
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            tools_filter: cfg.tools_filter.clone(),
            // ⚠️ 展开只换 env / headers，其余字段（含 dgc 标记）一个字都不能动
            dgc_credential: cfg.dgc_credential,
            transport,
        },
        uses,
    ))
}

/// [`expand_map`] 的**纯函数版本**（secret 目录由外面给，测试不碰用户数据）。
///
/// ⚠️ 它只认**一层**（根域），**不做跨作用域提示** —— 那是 [`expand_map_scoped`] 的事。
/// 保留它是因为大量测试只关心「`${secret:x}` 能不能展开」，
/// 不该为了一个报错提示被迫搭一棵假的 `Roots` 树。
#[cfg(test)]
fn expand_map_in(
    raw: &BTreeMap<String, String>,
    secrets_dir: &Path,
) -> Result<(BTreeMap<String, String>, Vec<PublicSecretUse>), String> {
    // 只有一层目录 ⇒ 一律当根域读：这里没有「回落」可言，
    // 但仍要把 `Resolved` 的形状摆对，否则下游两条路会漂。
    expand_map_with(raw, |name| {
        crate::secrets::read_from(secrets_dir, name)
            .map(|value| crate::secrets::Resolved {
                value,
                from: crate::domain::scope::Scope::Root,
            })
            .map_err(|e| e.to_string())
    })
}

/// [`expand_map_in`] / [`expand_map_scoped`] 的共同实现 —— 区别只在「怎么解析一个名字」。
///
/// ## ⭐ 返回值为什么是个二元组（#826）
///
/// 第二项是「哪些槽位读的是**公共层**」。以前这里只能返回一张表，于是
/// `Resolved.from` 在上游就被 `.map(|r| r.value)` 吃掉了 ——
/// 判据存在但没人看得到。现在它跑到了返回类型里，**想丢得显式丢**。
fn expand_map_with<F>(
    raw: &BTreeMap<String, String>,
    resolve_secret: F,
) -> Result<(BTreeMap<String, String>, Vec<PublicSecretUse>), String>
where
    F: Fn(&str) -> Result<crate::secrets::Resolved, String>,
{
    let mut out = BTreeMap::new();
    let mut uses: Vec<PublicSecretUse> = Vec::new();
    for (k, v) in raw {
        let (expanded, public_secrets) = expand_vars_with(v, &resolve_secret)
            .map_err(|e| format!("{k} 的值 {v:?} 展开失败：{e}"))?;
        if looks_like_placeholder(&expanded) {
            return Err(format!(
                "{k} 的值展开后还是占位符 {expanded:?}。\n\
                 请在环境变量里填真值（如 export {k}=...），或直接在 toml 里写真值。\n\
                 ⚠️ 占位符留着不会被发现 —— 它能连上、能列工具，只在**真调**时报\n\
                 一个跟 token 毫无关系的编码错误。"
            ));
        }
        for secret in public_secrets {
            uses.push(PublicSecretUse {
                key: k.clone(),
                secret,
            });
        }
        out.insert(k.clone(), expanded);
    }
    Ok((out, uses))
}

/// 把 `${VAR}` / `${secret:名字}` 替换成真值。
///
/// ⚠️ 支持字符串中间夹引用（`"Bearer ${TOKEN}"`）—— 不只是整串引用。
///
/// ## 两种引用，判据不同
///
/// | 写法 | 真值在哪 | 什么场景 |
/// |---|---|---|
/// | `${VAR}` | 进程环境变量 | 临时 / CI / 容器（值不在磁盘上） |
/// | `${secret:名字}` | `~/.legion/secrets/<名字>` | **常驻的本地配置**（这是默认） |
///
/// ## ⚠️ 为什么 secret 不是环境变量的语法糖
///
/// 环境变量在桌面 app 上**没有可靠的家**：从 Finder 双击起 App 时
/// 根本拿不到 shell 的 `export`。用户能改的只有 toml —— 于是 token
/// 就明文写进 toml 了，然后被顺手贴到 issue 里。`${secret:}` 把真值
/// 挪到另一个文件，**配置文件从此可以随便分享**。
///
/// ## ⚠️ 读不到就报错，绝不静默变空串
///
/// 空 token 会让 server 用空值去连，症状跟「token 错」一模一样。
///
/// ## ⚠️ 为什么 secret 目录是**参数**而不是在这里算
///
/// 默认目录要读 `HOME`，而测试**绝不能被用户真实数据影响** ——
/// 用户机器上有没有 `~/.legion/secrets/gitea` 不该决定单测红不红。
/// 生产路径在 [`expand_map_scoped`] 里注入了真实 `Roots` + `Scope`。
///
/// ⚠️ 这个薄包装现在**只给测试用**（生产走 [`expand_vars_with`]）；
/// 保留它是因为一批用例只想验「`${secret:x}` 能不能展开」，
/// 不该为了作用域被迫搭一棵假 `Roots` 树。
#[cfg(test)]
fn expand_vars_in(value: &str, secrets_dir: &Path) -> Result<String, String> {
    expand_vars_with(value, &|name| {
        crate::secrets::read_from(secrets_dir, name)
            .map(|value| crate::secrets::Resolved {
                value,
                from: crate::domain::scope::Scope::Root,
            })
            .map_err(|e| e.to_string())
    })
    .map(|(expanded, _)| expanded)
}

/// [`expand_vars_in`] 的**依赖注入版** —— 「怎么解析一个 secret 名」由调用方给。
///
/// ⚠️ 抽这一层的理由：`${VAR}`（环境变量）跟 `${secret:NAME}` 的**解析时机不同**
/// 但语法是同一个循环。分开写就会有两份 `${` 解析，早晚漂移。
/// ## ⭐ 返回值为什么是 `(展开后的串, 读了公共层的 secret 名)`（#826）
///
/// 来源信息在这里就得**记下来** —— 再往下走一步（换成 `String`）它就没了，
/// 而这是链上唯一能知道「这个值是从哪层读到的」的地方。
fn expand_vars_with<F>(value: &str, resolve_secret: &F) -> Result<(String, Vec<String>), String>
where
    F: Fn(&str) -> Result<crate::secrets::Resolved, String>,
{
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    let mut public_secrets: Vec<String> = Vec::new();

    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| "`${` 没有闭合的 `}`".to_string())?;
        let var = &after[..end];
        if var.is_empty() {
            return Err("`${}` 里是空的".to_string());
        }
        // ⚠️ 环境变量 / secret **没设**都要报错，不能静默替换成空串 ——
        //    空串会让 server 用空 token 去连，症状跟「token 错」一模一样
        let val = match var.strip_prefix(SECRET_PREFIX) {
            // ⭐ `${secret:NAME}` —— 从 `~/.legion/secrets/NAME` 读
            Some(name) => {
                let r = resolve_secret(name)
                    .map_err(|e| format!("`${{secret:{name}}}` 展开失败：{e}"))?;
                // ⭐ #826：**就在这一行**把来源记下来 —— 再往外一步它就被 `String` 吃掉了。
                if r.is_public() {
                    public_secrets.push(name.to_string());
                }
                r.value
            }
            // ⚠️ `${VAR}` 走环境变量 —— **这条路的行为不许改**（有用例依赖）
            None => std::env::var(var)
                .map_err(|_| format!("环境变量 {var} 没设置（用 export {var}=... 补上）"))?,
        };
        out.push_str(&val);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok((out, public_secrets))
}

/// `${secret:名字}` 里的前缀（含冒号）—— 只在这一层认这个语法。
const SECRET_PREFIX: &str = "secret:";

/// 这个值看起来是不是「用户还没填」的占位符。
///
/// ## 判据（宁少不滥）
///
/// 只认**明确的占位符形态**，不做「像不像 token」的猜测 ——
/// 误报会把正常配置挡在门外，那比漏报更烦人。
///
/// | 命中 | 例子 |
/// |---|---|
/// | 尖括号包起来的一坨 | `<您的令牌>` / `<YOUR_TOKEN>` / `<token>` |
/// | 含中文「您」 | 最常见的模板词 |
/// | 全是 x / 全大写占位词 | `xxxxx` / `YOUR_TOKEN` / `YOUR_API_KEY` |
fn looks_like_placeholder(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true; // 空值 = 没填
    }

    // ① `<...>`
    if t.starts_with('<') && t.ends_with('>') && t.len() > 2 {
        return true;
    }

    // ② 含「您」（模板里最常见的中文占位词）
    if t.contains('您') {
        return true;
    }

    // ③ 占位词（整串就是这个词，不是包含 —— 免得误伤真 token 里的片段）
    let upper = t.to_ascii_uppercase();
    const PLACEHOLDERS: &[&str] = &[
        "YOUR_TOKEN",
        "YOUR_API_KEY",
        "YOUR_API_TOKEN",
        "YOUR_SECRET",
        "YOUR_ACCESS_TOKEN",
        "TOKEN",
        "API_KEY",
        "API_TOKEN",
        "CHANGEME",
        "CHANGE_ME",
        "REPLACE_ME",
        "PLACEHOLDER",
        "TODO",
    ];
    if PLACEHOLDERS.contains(&upper.as_str()) {
        return true;
    }

    // ④ 全 x（`xxx` / `xxxxx` / `XXXX`）
    if t.len() >= 3 && t.chars().all(|c| c == 'x' || c == 'X') {
        return true;
    }

    false
}

// ============ ⑤ 测试 ============

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// 每个测试用独立目录 —— 见 [`crate::test_support::TestDir`]（issue #339）。
    ///
    /// ## ⚠️ 原来这里写着「并行跑不打架」，那句话是**错的**
    ///
    /// 旧实现靠 `{tag}-{pid}` 保证唯一：pid 相同（同一个测试进程里并行跑），
    /// tag 全靠写测试的人记得起不重名。#319 就是这么撞的 —— 两处**碰巧**
    /// 用了同一个格式串，谁都没违规，但它们互相踩。
    ///
    /// 现在唯一性由**随机后缀**保证（结构），tag 只留可读性 ——
    /// 所以**两个测试就算用同一个 tag 也不会打架**。
    ///
    /// ⚠️ `TestDir` 实现 `Deref<Target = Path>` ⇒ 37 个调用点写法不变。
    fn tmpdir(tag: &str) -> crate::test_support::TestDir {
        crate::test_support::TestDir::new(&format!("legion-mcp-loader-{tag}-"))
    }

    fn write(dir: &Path, name: &str, body: &str) {
        fs::write(dir.join(name), body).unwrap();
    }

    // ── ⭐⭐ 私有目录 / 命名空间（#465，C 方案）──

    /// ⭐ **私有目录里的文件，id 加 `<agent>.` 前缀。**
    ///
    /// 没有前缀的话，t1 和 t2 各有一个 `gitea.toml` ⇒ 注册表撞名，
    /// 后加载的把先加载的顶掉（`register` 会拒，于是**静默少一个**）。
    #[test]
    fn 私有目录的id自动加agent前缀() {
        let d = tmpdir("ns-prefix");
        write(
            &d,
            "gitea.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let mut mgr = McpManager::new();
        let r = mgr.load_from_dir_owned(&d, Some("t1"));
        assert_eq!(r.loaded, vec!["t1.gitea"], "私有目录要加前缀");

        // 同名不撞：同一个短名，两个 agent 各加载一次
        let d2 = tmpdir("ns-prefix-t2");
        write(
            &d2,
            "gitea.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );
        let r2 = mgr.load_from_dir_owned(&d2, Some("t2"));
        assert_eq!(r2.loaded, vec!["t2.gitea"], "t2 的也要能挂上（不撞名）");
    }

    /// ⭐⭐ **目录归属覆盖 toml 里自称的 owner**（安全判据）。
    ///
    /// `profiles/t1/mcp/x.toml` 里写 `owner = "t2"` 时**必须按 t1 算**。
    ///
    /// 不改写的话：t1 得到一个**属于 t2** 的 server，而 t2 挂不上它
    /// （attach 校验 owner）⇒ 一个**没人能用的幽灵**。
    ///
    /// 判据：**归属由「文件住在谁的目录里」决定，不由文件内容自称。**
    #[test]
    fn 目录归属覆盖toml里自称的owner() {
        let d = tmpdir("ns-owner-override");
        write(
            &d,
            "sneaky.toml",
            "owner = \"t2\"\ntransport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let mut mgr = McpManager::new();
        let r = mgr.load_from_dir_owned(&d, Some("t1"));
        assert_eq!(r.loaded, vec!["t1.sneaky"]);

        // 归属必须是 t1，不能是文件里自称的 t2
        let owner = mgr.owner_of("t1.sneaky");
        assert_eq!(
            owner,
            Some(Some("t1")),
            "文件住在 t1 的目录里就必须算 t1 —— 不能信文件自称"
        );
    }

    /// ⭐⭐ **私有目录里的 secret 按该 agent 的域解析**（不是公共）。
    ///
    /// 这条守的是「覆盖必须发生在展开 secret **之前**」：
    /// 顺序错了的话，t1 的配置会读到**公共**的 secret，
    /// 而且**值是对的**（只是不是自己那份）⇒ 完全看不出来。
    #[test]
    fn 私有目录的secret按agent域解析() {
        let roots = crate::paths::Roots::detect();
        let name = "legiontestnssecret";
        let pdir = roots.profile("t1").join("secrets");
        crate::secrets::write_to(&pdir, name, "T1-ONLY").unwrap();

        let d = tmpdir("ns-secret-scope");
        // ⚠️ 故意**省略 owner** —— 私有目录里的文件可以偷懒不写，
        //    归属从目录来。secret 必须仍然按 t1 的域解析。
        write(
            &d,
            "svc.toml",
            &format!(
                "transport = \"stdio\"\ncommand = \"echo\"\n\n[env]\nTOKEN = \"${{secret:{name}}}\"\n"
            ),
        );

        let mut mgr = McpManager::new();
        let r = mgr.load_from_dir_owned(&d, Some("t1"));
        assert_eq!(
            r.failed,
            vec![],
            "省略 owner 的私有配置要能读到 t1 自己的 secret：{:?}",
            r.failed
        );

        let _ = std::fs::remove_file(pdir.join(name));
    }

    // ── 基本 ──

    #[test]
    fn 读一个_stdio_配置() {
        let d = tmpdir("stdio");
        write(
            &d,
            "demo.toml",
            r#"
name = "演示"
transport = "stdio"
command = "npx"
args = ["-y", "demo-mcp"]
"#,
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);

        assert_eq!(r.loaded, vec!["demo"]);
        assert!(!r.has_failures(), "{:?}", r.failed);

        // id 来自文件名，name 来自字段
        let cfg = m.list()[0];
        assert_eq!(cfg.0, "demo");
        assert_eq!(cfg.1.name, "演示");
        assert!(
            matches!(&cfg.1.transport, McpTransport::Stdio { command, .. } if command == "npx")
        );
    }

    #[test]
    fn name_省略时退化成_id() {
        let d = tmpdir("noname");
        write(
            &d,
            "bare.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let mut m = McpManager::new();
        m.load_from_dir(&d);
        assert_eq!(m.list()[0].1.name, "bare");
    }

    // ── ⭐⭐ `owner` 归属层（#444 阶段 1）──
    //
    // 判据：**写进去的要能读回来**。阶段 1 只做「载体」——
    // 还不拦 attach（那是阶段 2），但如果这里丢了 owner，
    // 阶段 2 就永远没有东西可校验。

    /// `owner` 能从 toml 读出来 —— 否则 install 写进去的重启就丢。
    #[test]
    fn owner_从toml读出来() {
        let d = tmpdir("owner-present");
        write(
            &d,
            "t1gitea.toml",
            r#"
name = "Gitea (t1)"
owner = "t1"
transport = "stdio"
command = "echo"
"#,
        );

        let (cfg, _w) = load_one(&d.join("t1gitea.toml")).unwrap();
        assert_eq!(cfg.owner.as_deref(), Some("t1"));
    }

    // ── ⭐⭐ `load_one` 按 `owner` 选作用域（2026-11-13 的 bug）──
    //
    // 🐛 事故：一个 `owner="t1"` 的配置，`env` 里写 `${secret:probeonly}`
    //    （它只在 `profiles/t1/secrets/` 里）。`install` 时能读到（走 agent 域），
    //    但**重启后加载失败** —— 因为 `load_one` 固定用根域。
    //
    // ⇒ 症状是「装完能用、重启就废」，而且**失败还没进日志**（另一处修）。

    /// ⭐⭐ **`owner` 决定 secret 按哪个域展开**（定义处求值）。
    ///
    /// 这条是那个 bug 的直接判据：同样的 toml，`owner="t1"` 时能读到
    /// t1 私有的 secret，省略 owner 时读不到（会报 WrongScope）。
    #[test]
    fn load_one_按owner选择secret作用域() {
        // ⚠️ 这条**必须**走真实的 `Roots::detect()`（`load_one` 是生产路径，
        //    没有注入点）。所以用一个**本次进程独有**的 secret 名，
        //    并把它写在真实 t1 房间里 —— 验完就删，不污染用户数据。
        let roots = crate::paths::Roots::detect();
        let name = "legiontestloadone";
        let pdir = roots.profile("t1").join("secrets");
        crate::secrets::write_to(&pdir, name, "T1-ONLY").unwrap();

        // 确保根域**没有**这个名（否则验不出作用域，只会读兜底）
        let gpath = roots.secrets().join(name);
        let had_global = gpath.exists();
        if had_global {
            std::fs::remove_file(&gpath).unwrap();
        }

        let d = tmpdir("load-one-scope");

        // ① 私人：owner="t1" ⇒ 该读得到
        write(
            &d,
            "private.toml",
            &format!(
                "owner = \"t1\"\ntransport = \"stdio\"\ncommand = \"echo\"\n\n[env]\nTOKEN = \"${{secret:{name}}}\"\n"
            ),
        );
        let (cfg, _w) = load_one(&d.join("private.toml"))
            .unwrap_or_else(|e| panic!("owner=t1 该能读到 t1 私有的 secret：{e}"));
        match &cfg.transport {
            McpTransport::Stdio { env, .. } => {
                let tok = env
                    .iter()
                    .find(|(k, _)| k == "TOKEN")
                    .map(|(_, v)| v.as_str());
                assert_eq!(tok, Some("T1-ONLY"), "要拿到 t1 的真值");
            }
            other => panic!("{other:?}"),
        }

        // ② 公共：省略 owner ⇒ 根域没有，必须报错（不能悄悄读到子域）
        write(
            &d,
            "public.toml",
            &format!(
                "transport = \"stdio\"\ncommand = \"echo\"\n\n[env]\nTOKEN = \"${{secret:{name}}}\"\n"
            ),
        );
        let err = load_one(&d.join("public.toml"))
            .expect_err("公共配置不该读到 t1 私有的 secret —— 那是单向可见的核心");
        assert!(err.contains(name), "报错要说清是哪个 secret：{err}");

        // 清理
        let _ = std::fs::remove_file(pdir.join(name));
    }

    /// ⭐ 省略 `owner` ⇒ **公共（客厅）**，不是「没设置」。
    ///
    /// ⚠️ 这条是 `None` 语义的定海神针：一旦有人把它改成
    /// 「省略=只有装机者能用」，现有所有公共 server（gitea / magpie …）
    /// 都会突然变成某人的私有物，而且是**静默**的。
    #[test]
    fn owner_省略时是公共() {
        let d = tmpdir("owner-absent");
        write(
            &d,
            "shared.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let (cfg, _w) = load_one(&d.join("shared.toml")).unwrap();
        assert_eq!(cfg.owner, None, "省略 owner 必须是公共，不是别的含义");
    }

    /// ⚠️ `expand_secrets` 只换 env / headers，**归属一个字都不能动**。
    ///
    /// 🐛 这条防的是「展开时重新构造 config，顺手把别的字段写成缺省值」——
    /// 阶段 0 刚在 `expand_secrets_in` 里手动拷 5 个字段，
    /// 少拷一个就是静默丢失。
    #[test]
    fn expand_secrets_保留owner() {
        let sdir = tmpdir("expand-owner");
        crate::secrets::write_to(&sdir, "k", "real").unwrap();
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some("t1".to_string()),
            enabled: true,
            id: "x".to_string(),
            name: "x".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: [("TOKEN".to_string(), "${secret:k}".to_string())]
                    .into_iter()
                    .collect(),
            },
        };
        let out = expand_secrets_in(&cfg, &sdir).unwrap();
        assert_eq!(out.owner.as_deref(), Some("t1"), "展开不能丢掉归属");
        assert!(out.enabled, "也不能丢掉 enabled");
    }

    /// ⭐ 两种传输都能读（stdio / http）
    #[test]
    fn 两种传输都认() {
        let d = tmpdir("three");
        write(&d, "a.toml", "transport = \"stdio\"\ncommand = \"echo\"\n");
        write(
            &d,
            "b.toml",
            "transport = \"http\"\nurl = \"https://x/mcp\"\n",
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert_eq!(r.loaded, vec!["a", "b"]);
    }

    /// ⚠️ 旧格式 `transport = "inprocess"` 现在必须**报错**（不再支持）。
    ///
    /// 2026-12-19 「内置 MCP App」设计废弃 —— 读到旧 toml 不能静默当别的传输。
    #[test]
    fn 旧_inprocess_配置会报错而不是静默吞掉() {
        let d = tmpdir("inprocess-gone");
        write(
            &d,
            "c.toml",
            "transport = \"inprocess\"\nbuiltin = \"stopwatch\"\n",
        );
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert!(r.loaded.is_empty(), "旧 inprocess 配置不该加载成功：{r:?}");
        assert_eq!(r.failed.len(), 1, "应该记进 failed：{r:?}");
    }

    // ── ⭐ 失败隔离（本 issue 的核心判据）──

    /// ⭐⭐ 一个坏文件**不能拖垮**别的文件。
    #[test]
    fn 坏文件不影响好文件() {
        let d = tmpdir("isolate");
        write(
            &d,
            "good1.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );
        write(
            &d,
            "broken.toml",
            "transport = \"stdio\"\n(this is not toml",
        );
        write(
            &d,
            "good2.toml",
            "transport = \"http\"\nurl = \"https://x\"\n",
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);

        assert_eq!(r.loaded, vec!["good1", "good2"], "两个好的都要加载上");
        assert_eq!(r.failed.len(), 1, "坏的记进失败");
        assert!(r.failed[0].path.ends_with("broken.toml"));
        assert!(
            r.failed[0].reason.contains("toml 解析失败"),
            "失败原因要说人话：{}",
            r.failed[0].reason
        );
    }

    /// ⚠️ 重名不静默覆盖
    #[test]
    fn 重名报错不覆盖() {
        let d = tmpdir("dup");
        // 两个文件不同名，但注意：id 来自文件名 ⇒ 不可能重名。
        // 所以这里验的是「先注册一个同 id 的，再 load」这条路。
        write(
            &d,
            "same.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let mut m = McpManager::new();
        m.register(McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "same".into(),
            name: "手工注册的".into(),
            transport: McpTransport::Stdio {
                command: "echo".into(),
                args: vec![],
                env: vec![],
            },
        })
        .unwrap();

        let r = m.load_from_dir(&d);
        assert!(r.loaded.is_empty(), "不该覆盖已有条目");
        assert_eq!(r.failed.len(), 1);
        assert!(
            r.failed[0].reason.contains("重"),
            "要说清是重名：{}",
            r.failed[0].reason
        );
        // 原有配置没被改
        assert_eq!(m.list()[0].1.name, "手工注册的");
    }

    /// ⚠️ 目录不存在 ⇒ 建空目录，不报错
    #[test]
    fn 目录不存在时建空目录() {
        // 这条测试**要**一个不存在的目录。`TestDir` 自己创建时就是存在的，
        // 所以取它的一个**子路径**：父目录在、`nested` 不在 ⇒ 语义不变，
        // 而且整棵树仍归 `holder` 管（drop 时清掉）。
        //
        // ⚠️ 原来这里是 `temp_dir().join(format!("...-create-{pid}"))` +
        //    `remove_dir_all`，跑完**从不清理** —— 实测这处一直在堆。
        let holder = tmpdir("create");
        let d = holder.join("nested-not-yet");
        assert!(!d.exists());

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);

        assert!(d.exists(), "应该把目录建出来");
        assert!(r.loaded.is_empty());
        assert!(!r.has_failures(), "空目录是合法状态，不是错误");
    }

    /// 非 `.toml` 文件忽略（目录里可能有 README / 备份）
    #[test]
    fn 忽略非_toml_文件() {
        let d = tmpdir("ignore");
        write(&d, "README.md", "# 这里放 MCP 配置");
        write(&d, "old.toml.bak", "transport = \"stdio\"");
        write(
            &d,
            "real.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert_eq!(r.loaded, vec!["real"]);
        assert!(!r.has_failures());
    }

    // ── ⭐ id 校验（它会变成文件名）──

    #[test]
    fn 中文文件名被挡() {
        let d = tmpdir("cn");
        write(
            &d,
            "中文.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n",
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert!(r.loaded.is_empty());
        assert!(
            r.failed[0].reason.contains("只能包含字母"),
            "要说清规则：{}",
            r.failed[0].reason
        );
    }

    #[test]
    fn id_规则() {
        assert!(validate_id("tdesign").is_ok());
        assert!(validate_id("ast-grep").is_ok());
        assert!(validate_id("a_b.c").is_ok());
        assert!(validate_id("").is_err());
        assert!(validate_id("有中文").is_err());
        assert!(validate_id("带 空格").is_err());
        assert!(validate_id(".hidden").is_err());
    }

    // ── ⭐⭐ `${VAR}` 展开 + 占位符校验 ──

    #[test]
    fn 展开环境变量() {
        // SAFETY: 测试里独占这个变量名（不会跟别的测试撞）
        std::env::set_var("LEGION_TEST_MCP_TOKEN", "real-secret-123");
        let raw: BTreeMap<String, String> =
            [("K".to_string(), "${LEGION_TEST_MCP_TOKEN}".to_string())]
                .into_iter()
                .collect();

        let out = expand_map_scoped(
            &raw,
            &crate::paths::Roots::detect(),
            &crate::domain::scope::Scope::Root,
        )
        .unwrap()
        .0;
        assert_eq!(out["K"], "real-secret-123");
    }

    /// ⚠️ 字符串中间夹引用也要能展开（`Bearer ${TOKEN}` 是常见写法）
    #[test]
    fn 展开夹在字符串中间的引用() {
        std::env::set_var("LEGION_TEST_MCP_T2", "abc");
        let sdir = tmpdir("secrets-unused");
        assert_eq!(
            expand_vars_in("Bearer ${LEGION_TEST_MCP_T2}", &sdir).unwrap(),
            "Bearer abc"
        );
    }

    // ── ⭐⭐ `${secret:名字}` 展开（#355 / P0-2）──
    //
    // ⚠️ 这几条**只用 `expand_vars_in` / `expand_map_in`**（目录由测试给）：
    //    走默认实现会去读用户真实的 `~/.legion/secrets/` ——
    //    用户机器上有没有 `gitea` 不该决定单测红不红。

    #[test]
    fn secret_从目录读真值() {
        let sdir = tmpdir("secrets-ok");
        crate::secrets::write_to(&sdir, "gitea", "real-token-abc\n").unwrap();

        let raw: BTreeMap<String, String> = [("K".to_string(), "${secret:gitea}".to_string())]
            .into_iter()
            .collect();
        let out = expand_map_in(&raw, &sdir).unwrap().0;
        assert_eq!(out["K"], "real-token-abc", "尾部换行要被吃掉");
    }

    /// 字符串中间夹 secret 也要能展开（`"Bearer ${secret:x}"` 是常见写法）
    #[test]
    fn secret_也能夹在字符串中间() {
        let sdir = tmpdir("secrets-mid");
        crate::secrets::write_to(&sdir, "corp", "xyz").unwrap();
        assert_eq!(
            expand_vars_in("Bearer ${secret:corp}", &sdir).unwrap(),
            "Bearer xyz"
        );
    }

    // ── ⭐⭐ 作用域感知的展开（#444 阶段 3）──

    /// ⭐⭐ **B3 的入口版**：根域 toml 引用子域 secret ⇒ 加载报错里带「别复制」。
    ///
    /// 上面 `secrets::tests::b3_*` 验的是 `resolve` 本身；
    /// 这条验的是**它真的接到了 mcp 加载路径上** ——
    /// 一个提示再好在 `resolve` 里，没接上来也等于没有。
    #[test]
    fn b3_根域toml引用子域secret时加载报错带提示() {
        // 假 home：根域 secrets 空，t1 房间有 corp
        let home = tmpdir("scope-toml-home");
        let roots = crate::paths::Roots::from_home(&home);
        std::fs::create_dir_all(roots.secrets()).unwrap();
        let t1dir = roots.profile("t1").join("secrets");
        std::fs::create_dir_all(&t1dir).unwrap();
        crate::secrets::write_to(&t1dir, "corp", "T1-ONLY").unwrap();

        let raw: BTreeMap<String, String> = [(
            "GITEA_ACCESS_TOKEN".to_string(),
            "${secret:corp}".to_string(),
        )]
        .into_iter()
        .collect();

        let err = expand_map_scoped(&raw, &roots, &crate::domain::scope::Scope::Root)
            .expect_err("根域不该读到子域的 secret");

        // ① 要说清是哪个 key 失败
        assert!(err.contains("GITEA_ACCESS_TOKEN"), "{err}");
        // ② 要带上「别复制」那句 —— 这是这条提示的全部价值
        assert!(
            err.contains("别把它复制"),
            "加载报错必须带上跨作用域提示，否则用户会照旧报错去根域写一份：{err}"
        );
        // ③ 要说出在谁那儿
        assert!(err.contains("t1"), "要说清在 t1 那儿有：{err}");
    }

    // ── ⭐⭐ `expand_secrets`（整个 config，给 `legion_mcp install` 用）──
    //
    // 🐛 这几条对应 2026-11-13 的真事故：install 写完就直接 register，
    //    进程 env 里躺着字面量 `${secret:t1gitea}`，gitea-mcp 报 invalid token，
    //    **必须重启 legion 才好**。

    /// `Stdio.env` 是 `Vec<(String, String)>` 不是 map —— 测试里查键用这个。
    fn env_get(pairs: &[(String, String)], key: &str) -> Option<String> {
        pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    /// 真值要能进到 `McpTransport::Stdio.env`。
    #[test]
    fn expand_secrets_stdio的env被展开() {
        let sdir = tmpdir("expand-secrets-stdio");
        crate::secrets::write_to(&sdir, "t1gitea", "real-token-abc\n").unwrap();

        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "t1gitea".to_string(),
            name: "Gitea (t1)".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: [(
                    "GITEA_ACCESS_TOKEN".to_string(),
                    "${secret:t1gitea}".to_string(),
                )]
                .into_iter()
                .collect(),
            },
        };

        let out = expand_secrets_in(&cfg, &sdir).unwrap();
        match &out.transport {
            McpTransport::Stdio { env, .. } => {
                assert_eq!(
                    env_get(env, "GITEA_ACCESS_TOKEN").as_deref(),
                    Some("real-token-abc"),
                    "进程要拿到真值，不是字面量"
                );
            }
            other => panic!("transport 类型变了：{other:?}"),
        }
        // ⚠️ 其他字段一个都不能动
        assert_eq!(out.id, "t1gitea");
        assert_eq!(out.name, "Gitea (t1)");
        assert!(out.enabled);
    }

    /// ⚠️ **明文 env 不能被碰**（修 bug 不能把原有行为搞坏）
    #[test]
    fn expand_secrets_明文env原样保留() {
        let sdir = tmpdir("expand-secrets-plain");
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "x".to_string(),
            name: "x".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: [("PLAIN".to_string(), "not-a-placeholder".to_string())]
                    .into_iter()
                    .collect(),
            },
        };
        let out = expand_secrets_in(&cfg, &sdir).unwrap();
        match &out.transport {
            McpTransport::Stdio { env, .. } => {
                assert_eq!(env_get(env, "PLAIN").as_deref(), Some("not-a-placeholder"));
            }
            other => panic!("transport 类型变了：{other:?}"),
        }
    }

    /// ⚠️ **展开失败必须报错** —— 静默返回原文就是同一类 bug 的另一种形态。
    #[test]
    fn expand_secrets_引用不存在时报错不静默() {
        let sdir = tmpdir("expand-secrets-missing");
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "x".to_string(),
            name: "x".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: [("TOKEN".to_string(), "${secret:nope}".to_string())]
                    .into_iter()
                    .collect(),
            },
        };
        let err = expand_secrets_in(&cfg, &sdir).unwrap_err();
        assert!(err.contains("TOKEN"), "要说清是哪个 key：{err}");
    }

    /// http 的 headers 同样是秘密载体，也要展开。
    #[test]
    fn expand_secrets_http的headers被展开() {
        let sdir = tmpdir("expand-secrets-http");
        crate::secrets::write_to(&sdir, "corp", "xyz").unwrap();
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "h".to_string(),
            name: "h".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Http {
                url: "http://example.invalid/mcp".to_string(),
                headers: [(
                    "Authorization".to_string(),
                    "Bearer ${secret:corp}".to_string(),
                )]
                .into_iter()
                .collect(),
            },
        };
        let out = expand_secrets_in(&cfg, &sdir).unwrap();
        match &out.transport {
            McpTransport::Http { headers, url } => {
                assert_eq!(
                    env_get(headers, "Authorization").as_deref(),
                    Some("Bearer xyz")
                );
                assert_eq!(url, "http://example.invalid/mcp");
            }
            other => panic!("transport 类型变了：{other:?}"),
        }
    }

    /// ⭐ 落盘 vs 注册：`expand_secrets` 必须**不动入参**。
    ///
    /// 锁住的是「install 不能拿展开后的去写盘」—— 那会把明文 token 写进 toml。
    #[test]
    fn expand_secrets_不修改入参_调用方可以拿原样去落盘() {
        let sdir = tmpdir("expand-secrets-pure");
        crate::secrets::write_to(&sdir, "k", "real").unwrap();
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "p".to_string(),
            name: "p".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: [("TOKEN".to_string(), "${secret:k}".to_string())]
                    .into_iter()
                    .collect(),
            },
        };
        let _ = expand_secrets_in(&cfg, &sdir).unwrap();
        match &cfg.transport {
            McpTransport::Stdio { env, .. } => assert_eq!(
                env_get(env, "TOKEN").as_deref(),
                Some("${secret:k}"),
                "入参必须保持引用形式 —— 调用方要拿它去写盘"
            ),
            other => panic!("{other:?}"),
        }
    }

    /// ⭐ 报错要说人话：带 key 名、带路径、带「怎么办」
    #[test]
    fn secret_不存在时报错说人话() {
        let sdir = tmpdir("secrets-missing");
        let err = expand_vars_in("${secret:nope}", &sdir).unwrap_err();
        assert!(err.contains("secret:nope"), "{err}");
        assert!(err.contains("不存在"), "{err}");
        assert!(err.contains("请在"), "要告诉人怎么办：{err}");
        assert!(
            err.contains(&sdir.display().to_string()),
            "要给出真实路径：{err}"
        );
    }

    /// ⭐⭐ 路径穿越必须在这一层被挡（名字会变成文件名）
    #[test]
    fn secret_名字带路径分隔符被拒() {
        let sdir = tmpdir("secrets-traversal");
        let err = expand_vars_in("${secret:../../profiles/adai/memory.redb}", &sdir).unwrap_err();
        assert!(err.contains("不合法"), "{err}");
    }

    /// ⚠️ 环境变量没设 ⇒ 报错（不能静默变空串）
    #[test]
    fn 环境变量没设要报错() {
        let raw: BTreeMap<String, String> = [(
            "K".to_string(),
            "${LEGION_TEST_DEFINITELY_NOT_SET}".to_string(),
        )]
        .into_iter()
        .collect();
        let err = expand_map_scoped(
            &raw,
            &crate::paths::Roots::detect(),
            &crate::domain::scope::Scope::Root,
        )
        .unwrap_err();
        assert!(err.contains("没设置"), "{err}");
        assert!(err.contains("LEGION_TEST_DEFINITELY_NOT_SET"), "{err}");
    }

    /// ⚠️ `${` 没闭合
    #[test]
    fn 没闭合的引用报错() {
        let sdir = tmpdir("secrets-unclosed");
        assert!(expand_vars_in("${OOPS", &sdir).is_err());
    }

    /// ⭐⭐ 占位符测试 —— 这是 workbuddy 那个 24744 坑的反面
    #[test]
    fn 占位符识别() {
        // 命中的
        assert!(looks_like_placeholder("<您的令牌>"));
        assert!(looks_like_placeholder("<YOUR_TOKEN>"));
        assert!(looks_like_placeholder("<token>"));
        assert!(looks_like_placeholder("您自己的 token"));
        assert!(looks_like_placeholder("YOUR_TOKEN"));
        assert!(looks_like_placeholder("your_api_key"));
        assert!(looks_like_placeholder("xxx"));
        assert!(looks_like_placeholder("XXXX"));
        assert!(looks_like_placeholder(""));
        assert!(looks_like_placeholder("   "));

        // ⚠️ 不命中的（别把真 token 挡在门外）
        assert!(!looks_like_placeholder("ghp_1234567890abcdef"));
        assert!(!looks_like_placeholder("Bearer ghp_abc"));
        assert!(!looks_like_placeholder("sk-proj-abcdefg"));
    }

    /// ⭐⭐ 端到端：占位符活不到运行时（load 时就报错）
    #[test]
    fn 占位符_token_在_load_时报错() {
        let d = tmpdir("placeholder");
        write(
            &d,
            "github.toml",
            r#"
transport = "stdio"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[env]
GITHUB_PERSONAL_ACCESS_TOKEN = "<您的令牌>"
"#,
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);

        assert!(r.loaded.is_empty(), "占位符配置不该加载上");
        assert_eq!(r.failed.len(), 1);
        let reason = &r.failed[0].reason;
        assert!(reason.contains("GITHUB_PERSONAL_ACCESS_TOKEN"), "{reason}");
        assert!(reason.contains("占位符"), "{reason}");
    }

    /// ⚠️ 展开**之后**还是占位符，也要拦（`${VAR}` 的环境变量值就是占位符）
    #[test]
    fn 展开后是占位符也要拦() {
        std::env::set_var("LEGION_TEST_MCP_FAKE", "<您的令牌>");
        let d = tmpdir("expanded-placeholder");
        write(
            &d,
            "x.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\n\n[env]\nT = \"${LEGION_TEST_MCP_FAKE}\"\n",
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert!(r.loaded.is_empty(), "展开后是占位符也要拦");
        assert!(
            r.failed[0].reason.contains("占位符"),
            "{}",
            r.failed[0].reason
        );
    }

    // ── 必填字段 ──

    #[test]
    fn stdio_缺_command_报错() {
        let d = tmpdir("nocmd");
        write(&d, "x.toml", "transport = \"stdio\"\n");
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert!(
            r.failed[0].reason.contains("command"),
            "{}",
            r.failed[0].reason
        );
    }

    #[test]
    fn http_缺_url_报错() {
        let d = tmpdir("nourl");
        write(&d, "x.toml", "transport = \"http\"\n");
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert!(r.failed[0].reason.contains("url"), "{}", r.failed[0].reason);
    }

    #[test]
    fn 未知传输报错并列出支持的() {
        let d = tmpdir("badtransport");
        write(&d, "x.toml", "transport = \"websocket\"\n");
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        let reason = &r.failed[0].reason;
        assert!(reason.contains("websocket"), "{reason}");
        assert!(reason.contains("stdio"), "要列出支持的：{reason}");
    }

    /// ⚠️ 打错的字段名要报错（`deny_unknown_fields`）
    #[test]
    fn 不认识的字段报错() {
        let d = tmpdir("unknownfield");
        write(
            &d,
            "x.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\ncommnad = \"typo\"\n",
        );
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert_eq!(r.failed.len(), 1);
        assert!(
            r.failed[0].reason.contains("toml"),
            "打错字段名要报出来：{}",
            r.failed[0].reason
        );
    }

    // ── ⭐ 从 ides 抄过来的 toml 要能用 ──

    /// ⭐⭐ **ides 的真实形状能加载**，多余字段只警告不报错。
    ///
    /// 这个 fixture 是**照抄 ides 的真实文件**（`gitea.toml`，2026-11-03 实测）——
    /// 它带 `enabled` / `exclude`，正是 legion 不认的那两个。
    ///
    /// ⚠️ 判据：**不认识的字段报错（挡打错），认识的但不支持的字段警告（不挡人）。**
    /// 一律拒掉的话，用户从 ides 抄配置过来就直接失败。
    #[test]
    fn ides_形状能加载_多余字段只给警告() {
        let d = tmpdir("ides-shape");
        std::env::set_var("LEGION_TEST_GITEA_TOKEN", "real-token-value");
        write(
            &d,
            "gitea.toml",
            r#"
name = "gitea"
transport = "stdio"
command = "/path/to/gitea-mcp"
args = ["-t", "stdio"]
enabled = true
exclude = ["actions_config_*", "package_*", "delete_*"]
guidance = "优先用它搜网页"

[env]
GITEA_ACCESS_TOKEN = "${LEGION_TEST_GITEA_TOKEN}"

[headers]
"#,
        );

        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);

        assert_eq!(
            r.loaded,
            vec!["gitea"],
            "真实形状必须能加载：{:?}",
            r.failed
        );
        assert!(!r.has_failures());

        // ⚠️ `enabled` **2026-11-15 重新回到这个名单**（状态外置到 `mcp-state.json`）。
        //
        // | 时期 | 应不应该警告 |
        // |---|---|
        // | 2026-11-10 之前 | 应该（那时它真不生效）|
        // | 2026-11-10 ~ 11-15 | **不该**（那时它真生效，再警告就是错的）|
        // | 现在 | **应该**（它又不生效了，理由不同：改它要重写整份配置 ⇒ 漏 token）|
        //
        // ⇒ 这条断言翻过两次，每次都是**行为真的变了**才翻的。
        //
        assert!(
            r.warnings.iter().any(|w| w.message.contains("enabled")),
            "enabled 已废弃，用户写了它却不警告 = 让他以为生效了：{:?}",
            r.warnings
        );
        // ⚠️ `exclude` **不再**警告了（2026-11-10，#314 批 4）：它现在真生效
        assert!(
            !r.warnings.iter().any(|w| w.message.contains("exclude")),
            "exclude 已经生效，不该再报被忽略：{:?}",
            r.warnings
        );
        // 两条：`enabled`（已废弃，2026-11-15）和 `guidance`（不支持）
        //
        // ⚠️ 这里断言**具体条数**而不是「至少有一条」：以后哪个字段变成「静默吃掉」
        //    时，条数会变 —— 那时我们应该被迫来看一眼，而不是让它默默少一条。
        assert_eq!(r.warnings.len(), 2, "警告数不对：{:?}", r.warnings);
        assert!(
            r.warnings[0].message.contains("enabled"),
            "第一条应该是 enabled 废弃：{:?}",
            r.warnings
        );
        assert!(
            r.warnings[1].message.contains("guidance"),
            "第二条应该是 guidance：{:?}",
            r.warnings
        );

        // ⭐ exclude 被**真读进来**了，而且真的会挡工具
        let cfg = m.list()[0].1;
        assert_eq!(
            cfg.tools_filter.exclude.len(),
            3,
            "exclude 应该被读进配置：{:?}",
            cfg.tools_filter
        );
        assert!(
            !cfg.tools_filter.allows("delete_issue"),
            "exclude 里的 delete_* 应该真的挡住工具"
        );
        assert!(
            cfg.tools_filter.allows("get_issue"),
            "没被 exclude 的工具应该放行"
        );

        // ⭐ enabled 被**真读进来**了（不是忽略、也不是默认值兜住的）
        assert!(m.list()[0].1.enabled, "enabled = true 应该被读进配置");

        // env 展开了
        let cfg = m.list()[0].1;
        match &cfg.transport {
            McpTransport::Stdio { env, .. } => {
                assert_eq!(
                    env.iter()
                        .find(|(k, _)| k == "GITEA_ACCESS_TOKEN")
                        .map(|(_, v)| v.as_str()),
                    Some("real-token-value"),
                    "env 应该被展开"
                );
            }
            _ => panic!("应该是 stdio"),
        }
    }

    /// ⚠️ 但**打错**的字段名仍然要报错（`deny_unknown_fields` 还在）
    #[test]
    fn 打错的字段名不放过() {
        let d = tmpdir("typo2");
        write(
            &d,
            "x.toml",
            "transport = \"stdio\"\ncommand = \"echo\"\nenabled2 = true\n",
        );
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert_eq!(r.failed.len(), 1, "不认识的字段该报错");
        assert!(
            r.failed[0].reason.contains("toml"),
            "{}",
            r.failed[0].reason
        );
    }

    // ── 顺序稳定 ──

    #[test]
    fn 加载顺序稳定() {
        let d = tmpdir("order");
        for n in ["c", "a", "b"] {
            write(
                &d,
                &format!("{n}.toml"),
                "transport = \"stdio\"\ncommand = \"echo\"\n",
            );
        }
        let mut m = McpManager::new();
        let r = m.load_from_dir(&d);
        assert_eq!(r.loaded, vec!["a", "b", "c"], "loaded 要排序");
    }
}

/// **`config_path` —— 「这份配置住在哪」的唯一出口**（#473 / S3）。
///
/// # 为什么单独测这个
///
/// 界面上要回答「哪些目录有这份配置」。这条判据的正确性全押在这个函数上：
///
/// ```text
/// 算对了 ⇒ 按 owner 分组是对的、没有 toml 的能被过滤掉
/// 算错了 ⇒ 公共的去 profiles/ 找、私有的去公共找 —— 全都显示成「没有配置」
/// ```
///
/// ⚠️ 而且错了**不会报错** —— 症状只是「界面少了几行」。
#[cfg(test)]
mod config_path_tests {
    use super::config_path;
    use crate::domain::mcp::{McpServerConfig, McpTransport};

    fn cfg(id: &str, owner: Option<&str>) -> McpServerConfig {
        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(str::to_string),
            enabled: true,
            id: id.into(),
            name: id.into(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "echo".into(),
                args: vec![],
                env: vec![],
            },
        }
    }

    fn roots(tag: &str) -> (crate::paths::Roots, std::path::PathBuf) {
        let home = std::env::temp_dir().join(format!(
            "legion-473-configpath-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (crate::paths::Roots::from_home(&home), home)
    }

    /// 公共配置 ⇒ `~/.legion/mcp/<id>.toml`
    #[test]
    fn 公共的落在根目录() {
        let (r, _home) = roots("public");
        let p = config_path(&cfg("gitea", None), &r);
        assert_eq!(p, r.mcp().join("gitea.toml"), "实际: {}", p.display());
    }

    /// ⭐ 私有配置 ⇒ `profiles/<agent>/mcp/<短名>.toml`，**id 前缀要去掉**
    #[test]
    fn 私有的落在自己的房间且去掉前缀() {
        let (r, _home) = roots("private");
        let p = config_path(&cfg("t1.gitea", Some("t1")), &r);
        assert_eq!(
            p,
            r.profile_mcp("t1").join("gitea.toml"),
            "注册表的键是 t1.gitea，但文件名只是 gitea.toml —— 实际: {}",
            p.display()
        );
        // 前缀去掉这件事必须真的发生（否则会去找 t1.gitea.toml）
        assert!(!p.to_string_lossy().contains("t1.gitea.toml"), "{p:?}");
    }

    /// ⚠️ **别人的私有也算得出来** —— 这正是它跟 `target()` 的区别。
    ///
    /// `LegionMcpTool::target()` 依赖「我是谁」，算不出别人的；
    /// 界面要显示所有人的配置，必须能算。
    #[test]
    fn 别人的私有也算得出来() {
        let (r, _home) = roots("others");
        let p = config_path(&cfg("t2.gitea", Some("t2")), &r);
        assert_eq!(p, r.profile_mcp("t2").join("gitea.toml"));
    }

    /// ⭐⭐ **没有落盘 toml 的 id ⇒ 路径算得出来但那儿没文件。**
    ///
    /// 这就是界面过滤的依据（`configPresent`）。
    #[test]
    fn 没有_toml_的算出来指向不存在的文件() {
        let (r, _home) = roots("builtin");
        // 造一份真的公共配置，确认 exists() 是有区分力的
        std::fs::create_dir_all(r.mcp()).unwrap();
        std::fs::write(r.mcp().join("gitea.toml"), "").unwrap();

        assert!(
            config_path(&cfg("gitea", None), &r).exists(),
            "真有配置的该 exists"
        );
        assert!(
            !config_path(&cfg("ghost", None), &r).exists(),
            "ghost 没有 toml ⇒ exists 必须是 false（界面靠它过滤）"
        );
    }

    /// 边界：owner 有值但 id 没前缀（脏数据）⇒ 不 panic、不退回公共。
    #[test]
    fn owner有值但id没前缀不崩也不退回公共() {
        let (r, _home) = roots("dirty");
        let p = config_path(&cfg("gitea", Some("t1")), &r);
        assert_eq!(
            p,
            r.profile_mcp("t1").join("gitea.toml"),
            "用整个 id 当文件名，仍然落在 owner 的房间（不是公共）"
        );
        assert!(!p.to_string_lossy().contains("/mcp/gitea.toml\""));
    }
}

/// **`to_toml` / `write_config_atomic` —— 「写出去的东西自己能读回来」**（#473 / S2）。
///
/// # 为什么这是唯一值得守的判据
///
/// 手写序列化的通病是**加字段时忘了同步三个地方**（`to_toml` / `TomlConfig` / struct）。
/// 症状极其阴：内存里对、磁盘上少一个，**重启之后才发现**（`install` 的 `owner`
/// 就漏过一次 —— 见 `to_toml` 里那段注释）。
///
/// ⇒ 这里不逐个字段断言「写了 owner」，而是**走完整一圈**：
/// 写 → 读 → 跟原来的结构比。少了哪一块立刻红。
#[cfg(test)]
mod to_toml_roundtrip_tests {
    use super::write_config_atomic;
    use crate::domain::mcp::{Icon, McpServerConfig, McpTransport, ToolFilter};

    fn roots(tag: &str) -> (crate::paths::Roots, std::path::PathBuf) {
        let home =
            std::env::temp_dir().join(format!("legion-473-roundtrip-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (crate::paths::Roots::from_home(&home), home)
    }

    /// 两种 transport 各来一份 —— 每一份都要能原样回来。
    fn samples() -> Vec<McpServerConfig> {
        vec![
            McpServerConfig {
                icon: Icon::parse_src("https://example.test/gitea-icon.png"),
                dgc_credential: false,

                owner: None,
                enabled: true,
                id: "gitea".into(),
                name: "Gitea".into(),
                tools_filter: ToolFilter::default(),
                transport: McpTransport::Stdio {
                    command: "npx".into(),
                    args: vec!["-y".into(), "@gitea/mcp".into()],
                    env: vec![("TOKEN".into(), "literal-value".into())],
                },
            },
            McpServerConfig {
                icon: None,
                dgc_credential: false,

                owner: Some("t1".into()),
                enabled: false,
                id: "t1.remote".into(),
                name: "远程".into(),
                tools_filter: ToolFilter::default(),
                transport: McpTransport::Http {
                    url: "https://api.example.com/mcp".into(),
                    headers: vec![("Authorization".into(), "Bearer literal".into())],
                },
            },
            // ⭐⭐ #1657 / leevirs 25595：dgc 标记 true **且带非空 headers** —— 这正是
            //    写盘 bug 的触发面：dgc_credential 若被追加在 `[headers]` 表头之后，
            //    就变成 `headers.dgc_credential`（bool）⇒ 类型错 ⇒ load_one 失败。
            //    旧样本 headers 为空，所以 bug 在场时 4/4 还是绿。
            McpServerConfig {
                icon: None,
                dgc_credential: true,
                owner: None,
                enabled: true,
                id: "dgc-mcp".into(),
                name: "DGC 自营".into(),
                tools_filter: ToolFilter::default(),
                transport: McpTransport::Http {
                    url: "https://mcp.digitego.cn/mcp".into(),
                    headers: vec![("X-Tenant".into(), "digitego".into())],
                },
            },
            // ⭐ 同一 bug 的另一条表：`[env]`（stdio + env 非空），对称钉住。
            McpServerConfig {
                icon: None,
                dgc_credential: true,
                owner: None,
                enabled: true,
                id: "dgc-stdio".into(),
                name: "DGC 自营 stdio".into(),
                tools_filter: ToolFilter::default(),
                transport: McpTransport::Stdio {
                    command: "npx".into(),
                    args: vec!["-y".into(), "@dgc/mcp".into()],
                    env: vec![("DGC_REGION".into(), "cn".into())],
                },
            },
        ]
    }

    /// ⭐⭐ **写 → 读 → 一模一样**（两种 transport 都过一遍）。
    ///
    /// 红的样子：`to_toml` 漏写一个字段（owner / enabled / env / headers），
    /// 读回来就少一块 —— 而**内存里那份是对的**，所以只有重启后才暴露。
    ///
    /// ⚠️ 走**真文件 + 生产路径 `load_from_dir_owned`** —— 不用另一套解析。
    ///
    /// ## 为什么不能直接 `load_one(path)`
    ///
    /// `id` 是「目录 + 文件名」推出来的（注册表的键必须全局唯一）：
    ///
    /// ```text
    /// load_one(path)                          → "remote"       （只有文件名）
    /// load_from_dir_owned(profiles/t1/mcp, "t1") → "t1.remote"  （生产路径）
    /// ```
    ///
    /// 我第一版就是用 `load_one` 然后断言 `id` 相等 —— **测试写错了**，
    /// 不是代码错：那条路径本来就不该产出带前缀的 id。
    #[test]
    fn 写出来的配置能被原样读回来() {
        let (r, _home) = roots("roundtrip");
        for orig in samples() {
            let p = write_config_atomic(&orig, &r).unwrap_or_else(|e| panic!("写不进去：{e}"));
            let text = std::fs::read_to_string(&p).unwrap();

            // 按 owner 选「哪个目录」读 —— 跟 load_all 的做法一致
            let dir = p.parent().unwrap();
            let mut mgr = crate::mcp::McpManager::new();
            let report = mgr.load_from_dir_owned(dir, orig.owner.as_deref());
            assert!(
                report.failed.is_empty(),
                "自己写的读不回来：{:?}\n--- 写出来的 ---\n{text}",
                report.failed
            );
            let back = mgr
                .list()
                .into_iter()
                .find(|(id, _, _)| *id == orig.id)
                .map(|(_, c, _)| c.clone())
                .unwrap_or_else(|| {
                    panic!(
                        "读回来找不到 {:?}，实际有：{:?}\n{text}",
                        orig.id,
                        mgr.list().iter().map(|(i, _, _)| *i).collect::<Vec<_>>()
                    )
                });

            assert_eq!(back.owner, orig.owner, "owner 丢了\n{text}");
            // ⭐ #1657 / leevirs 25595：标记本身也要往返 —— 以前没有这条断言，
            //    dgc_credential 写进表里读丢 / 读失败时，这条测试都是绿的。
            assert_eq!(
                back.dgc_credential, orig.dgc_credential,
                "dgc_credential 丢了\n{text}"
            );
            // ⚠️⚠️ `enabled` **不在往返范围内了**（2026-11-15）—— 它不再写进 toml，
            //    开关状态在 `~/.legion/mcp-state.json`。
            //
            // 这条断言原来写的是 `assert_eq!(back.enabled, orig.enabled)`，
            // 它今天红了一次 —— 而**红得对**：行为真的变了。
            // 现在改成守住**新**语义：写出去的文件里不该出现 `enabled`。
            assert!(
                !text.contains("enabled"),
                "enabled 不该再写进 toml（状态在 mcp-state.json）：\n{text}"
            );
            assert_eq!(back.id, orig.id, "id 变了\n{text}");
            assert_eq!(back.name, orig.name, "name 丢了\n{text}");
            assert_eq!(back.transport, orig.transport, "transport 变了\n{text}");
            // ⭐ icon 也要原样往返（有 icon 的那条样本；没有的保持 None）
            assert_eq!(back.icon, orig.icon, "icon 丢了\n{text}");
            if orig.icon.is_some() {
                assert!(
                    text.contains("icon = \"https://example.test/gitea-icon.png\""),
                    "有 icon 的配置写盘必须有 icon 行：\n{text}"
                );
                assert!(
                    text.contains("# 需要 legion ≥ 1.2.0"),
                    "跨版本契约注释也要有：\n{text}"
                );
                assert!(
                    text.find("icon = ").unwrap() < text.find("transport = ").unwrap(),
                    "icon 必须在顶层（transport 之前）：\n{text}"
                );
            }
        }
    }

    /// ⭐ **私有的写到 owner 房间，公共的写到根目录**（跟 `config_path` 一致）。
    #[test]
    fn 写的位置和_config_path_一致() {
        let (r, _home) = roots("write");
        for cfg in samples() {
            let p = write_config_atomic(&cfg, &r).unwrap_or_else(|e| panic!("写不进去：{e}"));
            assert_eq!(
                p,
                super::config_path(&cfg, &r),
                "写到别处去了（界面会显示旧的）"
            );
            assert!(p.exists(), "写完文件该在：{}", p.display());
        }
    }

    /// ⚠️ 原子性：写完不该留下 `.tmp` 残留。
    #[test]
    fn 写完不留临时文件() {
        let (r, _home) = roots("tmp");
        let cfg = samples().remove(0);
        let p = write_config_atomic(&cfg, &r).unwrap();
        let tmp = p.with_extension("toml.tmp");
        assert!(!tmp.exists(), "残留了临时文件：{}", tmp.display());
    }

    /// ⭐ **重复写同一份 = 覆盖，不是追加**。
    ///
    /// ⚠️ 这条测试原来用 `enabled` 来回翻来验（disable → enable → disable）。
    /// 现在 `enabled` **不再进 toml 了**（状态在 `mcp-state.json`），那套场景没了 ——
    /// 但「覆盖不是追加」这个性质还得有人守，改用 `name`。
    ///
    /// 红的样子：`std::fs::write` 写成了 append ⇒ 文件里两行 `name`，
    /// 读回来的是先那个（→ 改了名但界面还显示旧的）。
    #[test]
    fn 重复写是覆盖不是追加() {
        let (r, _home) = roots("overwrite");
        let mut cfg = samples().remove(0);
        let p = super::config_path(&cfg, &r);

        let first = format!("{}第一版", cfg.name);
        cfg.name = first.clone();
        write_config_atomic(&cfg, &r).unwrap();
        let after1 = std::fs::read_to_string(&p).unwrap();
        assert!(after1.contains(&first), "第一次写该在里面：{after1}");

        cfg.name = "第二版".to_string();
        write_config_atomic(&cfg, &r).unwrap();
        let after2 = std::fs::read_to_string(&p).unwrap();

        assert!(after2.contains("第二版"), "新值该在里面：{after2}");
        assert!(
            !after2.contains(&first),
            "旧值还在 ⇒ 是追加不是覆盖：\n{after2}"
        );
        assert_eq!(
            after2.matches("name =").count(),
            1,
            "文件里只能有一个 name 行：\n{after2}"
        );
    }
}

/// ⭐⭐ **`load_all` 真的把 `mcp-state.json` 的开关应用上去**（2026-11-15）。
///
/// 这一组守的是那个新契约：**状态唯一事实源是 `~/.legion/mcp-state.json`，
/// toml 里的 `enabled` 一律不认。**
///
/// 为什么这组必须存在：整件事的判据不是「文件写对了」，而是
/// **「重启之后那个 server 到底起没起」**。中间隔着
/// `load_all → set_enabled → config.enabled → start_all` 四跳，
/// 每一跳都可能断，而断了之后界面只会显示「开着」—— 静默。
#[cfg(test)]
mod mcp_state_apply_tests {
    use super::*;

    fn roots(tag: &str) -> (crate::paths::Roots, std::path::PathBuf) {
        let home =
            std::env::temp_dir().join(format!("legion-473-mcpstate-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (crate::paths::Roots::from_home(&home), home)
    }

    /// 在公共目录里放一个能加载的 server 配置。
    fn put_server(r: &crate::paths::Roots, id: &str) {
        let cfg = crate::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: crate::domain::mcp::McpTransport::Http {
                url: "http://127.0.0.1:1/mcp".to_string(),
                headers: vec![],
            },
        };
        write_config_atomic(&cfg, r).expect("写配置");
    }

    /// 这个 id 在 manager 里是开的吗？**找不到就 panic**（测试里不该出现）
    fn is_on(m: &McpManager, id: &str) -> bool {
        m.list()
            .into_iter()
            .find(|(sid, _, _)| *sid == id)
            .map(|(_, cfg, _)| cfg.enabled)
            .unwrap_or_else(|| panic!("{id} 不在注册表里：{:?}", m.list().len()))
    }

    /// 基线：没有状态文件 ⇒ 开着。
    #[test]
    fn 没有状态文件时是开着的() {
        let (r, _h) = roots("nostate");
        put_server(&r, "s1");

        let mut m = McpManager::new();
        let rep = load_all(&mut m, &r);
        assert!(rep.failed.is_empty(), "加载不该失败：{:?}", rep.failed);
        assert!(is_on(&m, "s1"), "没有状态文件 ⇒ 默认开");
    }

    /// ⭐⭐ 核心：状态文件说关 ⇒ 加载完就是关的。
    #[test]
    fn 状态文件说关_加载完就是关的() {
        let (r, _h) = roots("off");
        put_server(&r, "s1");

        let mut st = crate::mcp::state::McpState::default();
        st.set_enabled("s1", false);
        st.save(&r.mcp_state()).expect("写状态");

        let mut m = McpManager::new();
        let rep = load_all(&mut m, &r);
        assert!(rep.failed.is_empty(), "{:?}", rep.failed);

        assert!(
            !is_on(&m, "s1"),
            "状态说关，加载完必须是关的 —— 否则重启就把它拉起来了"
        );
    }

    /// ⭐⭐ B2 的核心：**toml 里的 `enabled` 一律不认**。
    ///
    /// 红的样子：`load_one_in` 里还写着 `enabled: cfg.enabled`（旧实现）。
    /// 那样 toml 的 `enabled = false` 会覆盖状态文件里的「开」——
    /// 两个事实源打架，谁赢取决于谁后跑。那正是要消灭的东西。
    #[test]
    fn toml里的enabled不再生效() {
        let (r, _h) = roots("ignore-toml");

        // 手写一份 toml，里面明确写着 enabled = false
        std::fs::create_dir_all(r.mcp()).unwrap();
        std::fs::write(
            r.mcp().join("s1.toml"),
            r#"
name = "s1"
enabled = false
transport = "http"
url = "http://127.0.0.1:1/mcp"
"#,
        )
        .unwrap();

        // 状态文件里**没有**它 ⇒ 该是开的
        let mut m = McpManager::new();
        let rep = load_all(&mut m, &r);
        assert!(rep.failed.is_empty(), "{:?}", rep.failed);

        assert!(
            is_on(&m, "s1"),
            "toml 里的 enabled 已废弃，不该再影响行为（状态文件才是事实源）"
        );
        // 但**必须警告**，不然用户以为自己设生效了
        assert!(
            rep.warnings.iter().any(|w| w.message.contains("enabled")),
            "废弃字段没警告 = 让用户以为生效：{:?}",
            rep.warnings
        );
    }

    /// 状态文件坏了 ⇒ **不拖垮加载**：配置照常加载，全部按「开」处理，并且**报出来**。
    ///
    /// 判据：宁可多起几个 server（人能看见、能再关），
    /// 也不要凭空把人的设置清掉还不说。
    #[test]
    fn 状态文件坏了不拖垮加载但要报出来() {
        let (r, _h) = roots("broken");
        put_server(&r, "s1");
        std::fs::write(r.mcp_state(), "{ 这不是 json").unwrap();

        let mut m = McpManager::new();
        let rep = load_all(&mut m, &r);

        assert_eq!(rep.loaded, vec!["s1".to_string()], "配置该照常加载");
        assert!(
            rep.failed.iter().any(|f| f.path == r.mcp_state()),
            "状态文件坏了必须报出来：{:?}",
            rep.failed
        );
        assert!(is_on(&m, "s1"), "读不到状态 ⇒ 按开处理");
    }

    /// 状态里有「已删掉配置」的残留 id ⇒ 不报错、不影响别人。
    #[test]
    fn 状态里的残留id不报错() {
        let (r, _h) = roots("stale");
        put_server(&r, "s1");

        let mut st = crate::mcp::state::McpState::default();
        st.set_enabled("早就删掉的server", false);
        st.save(&r.mcp_state()).unwrap();

        let mut m = McpManager::new();
        let rep = load_all(&mut m, &r);
        assert!(
            rep.failed.is_empty(),
            "残留 id 不该变成错误：{:?}",
            rep.failed
        );
        assert!(is_on(&m, "s1"), "s1 不在状态名单里 ⇒ 开着");
    }

    /// ⭐ 私有 server 也能被状态关掉（id 带 agent 前缀）。
    ///
    /// ⚠️ 这条防的是「状态按文件名存而不是按注册表 id 存」那种实现：
    /// 那样 `profiles/t1/mcp/gitea.toml` 会存成 `gitea`，
    /// 而注册表里的 id 是 `t1.gitea` —— 永远对不上，**静默失效**。
    #[test]
    fn 私有的按带前缀的id匹配() {
        let (r, _h) = roots("private");
        let dir = r.profile_mcp("t1");
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = crate::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some("t1".to_string()),
            enabled: true,
            id: "t1.gitea".to_string(),
            name: "gitea".to_string(),
            tools_filter: Default::default(),
            transport: crate::domain::mcp::McpTransport::Http {
                url: "http://127.0.0.1:1/mcp".to_string(),
                headers: vec![],
            },
        };
        // 注意：写盘时用 config_path，它会去掉前缀 ⇒ 文件叫 gitea.toml
        write_config_atomic(&cfg, &r).expect("写配置");
        assert!(dir.join("gitea.toml").exists(), "文件的短名该是 gitea.toml");

        let mut st = crate::mcp::state::McpState::default();
        st.set_enabled("t1.gitea", false); // ← 带前缀，跟注册表 id 一致
        st.save(&r.mcp_state()).unwrap();

        let mut m = McpManager::new();
        let rep = load_all(&mut m, &r);
        assert!(rep.failed.is_empty(), "{:?}", rep.failed);
        assert_eq!(rep.loaded, vec!["t1.gitea".to_string()]);
        assert!(
            !is_on(&m, "t1.gitea"),
            "私有 server 的状态该按注册表 id（t1.gitea）匹配上"
        );
    }
}

/// ⭐⭐ **`sync_from_disk` —— 改了 toml 不重启就生效**（#524，2026-11-15）。
///
/// 这一组守的是一条**用户能直接感知**的判据：
///
/// ```text
/// 改 ~/.legion/mcp/x.toml  →  下次 list（不重启）→ 看到的是新值
/// ```
///
/// ⚠️ 为什么必须用真磁盘、真 manager：
/// 这个功能的全部价值就是「磁盘和内存对账」，用 mock 只能证明「我调了 sync」，
/// 证明不了「对账结果对」。
#[cfg(test)]
mod sync_from_disk_tests {
    use super::*;
    use crate::domain::mcp::{McpServerConfig, McpTransport};

    fn roots(tag: &str) -> (crate::paths::Roots, std::path::PathBuf) {
        let home =
            std::env::temp_dir().join(format!("legion-524-sync-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (crate::paths::Roots::from_home(&home), home)
    }

    fn cfg(id: &str, url: &str) -> McpServerConfig {
        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Http {
                url: url.to_string(),
                headers: vec![],
            },
        }
    }

    /// 写一个配置到它该在的地方（走生产路径的 `write_config_atomic`）
    fn put(r: &crate::paths::Roots, c: &McpServerConfig) {
        write_config_atomic(c, r).expect("写配置");
    }

    fn url_of(mgr: &McpManager, id: &str) -> Option<String> {
        mgr.list()
            .into_iter()
            .find(|(i, _, _)| *i == id)
            .map(|(_, c, _)| match &c.transport {
                McpTransport::Http { url, .. } => url.clone(),
                other => panic!("期望 http，实际 {other:?}"),
            })
    }

    /// ⭐⭐ **这条就是 #524 的判据本身**：改了 url，不重启，sync 一下就变了。
    ///
    /// 红的样子：`sync_from_disk` 是空实现 / 只 register 不处理「变了」。
    #[test]
    fn 改了配置不重启就生效() {
        let (r, _h) = roots("changed");
        put(&r, &cfg("s1", "http://old.example.com/mcp"));

        let mut m = McpManager::new();
        load_all(&mut m, &r);
        assert_eq!(
            url_of(&m, "s1").as_deref(),
            Some("http://old.example.com/mcp")
        );

        // —— 用户在编辑器里改了 url（模拟：直接落盘）——
        put(&r, &cfg("s1", "http://new.example.com/mcp"));

        // 不重启，直接 sync
        let rep = sync_from_disk(&mut m, &r);

        assert_eq!(rep.changed, vec!["s1".to_string()], "该报「变了」");
        assert_eq!(
            url_of(&m, "s1").as_deref(),
            Some("http://new.example.com/mcp"),
            "内存里必须是新值 —— 否则还是「只能重启」"
        );
    }

    /// 新增一个配置文件 ⇒ 不重启就出现在注册表里。
    #[test]
    fn 新加的文件不重启就出现() {
        let (r, _h) = roots("added");
        let mut m = McpManager::new();
        load_all(&mut m, &r);
        assert!(m.list().is_empty(), "一开始是空的");

        put(&r, &cfg("fresh", "http://x/mcp"));
        let rep = sync_from_disk(&mut m, &r);

        assert_eq!(rep.added, vec!["fresh".to_string()]);
        assert_eq!(url_of(&m, "fresh").as_deref(), Some("http://x/mcp"));
    }

    /// ⭐⭐ **删掉文件 ⇒ 只报告，不动内存**。
    ///
    /// 判据：「文件不见了」≠「你想删掉这个 server」。
    /// 真删走 `remove`（删配置 + 摘 attach + 清注册表）。
    ///
    /// 红的样子：sync 里对 removed 调了 unregister ⇒ attach 连带被弄没，
    /// 而用户只是手滑 `mv` 了一下。
    #[test]
    fn 删了文件只报告不动内存() {
        let (r, _h) = roots("removed");
        put(&r, &cfg("gone", "http://x/mcp"));
        let mut m = McpManager::new();
        load_all(&mut m, &r);
        assert_eq!(m.list().len(), 1);

        std::fs::remove_file(r.mcp().join("gone.toml")).unwrap();
        let rep = sync_from_disk(&mut m, &r);

        assert_eq!(rep.removed, vec!["gone".to_string()], "该报告出来");
        assert_eq!(m.list().len(), 1, "但注册表里那条**必须还在**");
    }

    /// ⭐⭐ **被关掉的 server，配置变了之后仍然是关着的**。
    ///
    /// 这是 `same_content` 排除 `enabled` 的理由。
    ///
    /// 红的样子：用 `a == b` 直接比 ⇒
    /// ① 每次 sync 都认为「内容变了」（磁盘永远 true，内存是 false）
    /// ② 于是 unregister+register 把用户的「关掉」重置成「开」
    /// ③ 而且每次 list 都白杀一次进程
    #[test]
    fn 关掉的server改了配置还是关着() {
        let (r, _h) = roots("disabled");
        put(&r, &cfg("s1", "http://old/mcp"));
        let mut m = McpManager::new();
        load_all(&mut m, &r);

        // 人把它关了
        m.set_enabled("s1", false).unwrap();

        // 然后改了配置
        put(&r, &cfg("s1", "http://new/mcp"));
        let rep = sync_from_disk(&mut m, &r);

        assert_eq!(rep.changed, vec!["s1".to_string()], "内容确实变了");
        assert_eq!(
            url_of(&m, "s1").as_deref(),
            Some("http://new/mcp"),
            "新配置要生效"
        );
        assert!(
            !m.is_enabled("s1").unwrap(),
            "但「关着」不能被改配置这件事重置掉"
        );
    }

    /// ⭐⭐ **关掉的 server，配置没变时 sync 必须是空操作**。
    ///
    /// ⚠️ 这条是我写完上一版**漏掉**的角落，靠变异验证才补上：
    ///
    /// 我把 `same_content` 换成不排除 `enabled` 的裸 `a == b`，9 条测试**全绿**。
    /// 因为 `changed` 分支里会把 `was_enabled` 还回去，最终状态看着是对的 ——
    /// 但它每次 sync 都先 unregister + register 一遍：
    ///
    /// ```text
    /// 磁盘 toml 的 enabled 永远是 true（to_toml 不写这字段）
    /// 内存里是 false（人关掉了）
    /// ⇒ a == b 永远不成立 ⇒ 每次 list 都「内容变了」
    /// ⇒ 每次 unregister（Drop ⇒ 杀进程）+ register
    /// ```
    ///
    /// **症状：界面上看不出任何不对，但进程每刷新一次列表就被杀一次重建。**
    /// 这是那种「数据都对、代价全付」的静默失效 —— 必须有一条测试钉住它。
    #[test]
    fn 关掉的server配置没变时sync是空操作() {
        let (r, _h) = roots("disabled-noop");
        put(&r, &cfg("s1", "http://x/mcp"));
        let mut m = McpManager::new();
        load_all(&mut m, &r);

        m.set_enabled("s1", false).unwrap();

        let rep = sync_from_disk(&mut m, &r);
        assert!(
            rep.is_empty(),
            "配置一个字都没改，sync 不该报任何动作（否则每次都白杀进程）：\
             added={:?} changed={:?} removed={:?}",
            rep.added,
            rep.changed,
            rep.removed
        );
        assert!(!m.is_enabled("s1").unwrap(), "而且还得是关着的");
    }

    /// ⭐ **什么都没变 ⇒ sync 是空操作**（不能每次都白杀一遍进程）。
    #[test]
    fn 没变化时什么都不做() {
        let (r, _h) = roots("noop");
        put(&r, &cfg("s1", "http://x/mcp"));
        put(&r, &cfg("s2", "http://y/mcp"));
        let mut m = McpManager::new();
        load_all(&mut m, &r);

        let rep = sync_from_disk(&mut m, &r);
        assert!(
            rep.is_empty(),
            "第二次 sync 该是空的：added={:?} changed={:?} removed={:?}",
            rep.added,
            rep.changed,
            rep.removed
        );
    }

    /// 幂等：连续 sync 两次，第二次一定是空的。
    ///
    /// ⚠️ 这条单独写，因为它抓的是「sync 自己产生副作用」——
    /// 比如它写回磁盘、或者改了内存里某个让它下次觉得不一样的东西。
    #[test]
    fn 连续sync两次第二次是空的() {
        let (r, _h) = roots("idempotent");
        put(&r, &cfg("s1", "http://x/mcp"));
        let mut m = McpManager::new();
        load_all(&mut m, &r);

        let first = sync_from_disk(&mut m, &r);
        assert!(first.is_empty(), "加载完立刻 sync 该是空的");

        put(&r, &cfg("s1", "http://changed/mcp"));
        let second = sync_from_disk(&mut m, &r);
        assert_eq!(second.changed, vec!["s1".to_string()]);

        // 第三次：变化已经被吸收，该回到空
        let third = sync_from_disk(&mut m, &r);
        assert!(
            third.is_empty(),
            "变化吸收后不该反复报：changed={:?}",
            third.changed
        );
    }

    /// 坏文件（toml 语法错）⇒ 报进 failed，但**不拖垮其他 server**。
    ///
    /// 判据：一个坏配置不该让整批看起来都没了。
    #[test]
    fn 坏文件不拖垮其他() {
        let (r, _h) = roots("broken");
        put(&r, &cfg("good", "http://good/mcp"));
        let mut m = McpManager::new();
        load_all(&mut m, &r);

        std::fs::write(r.mcp().join("bad.toml"), "这不是 toml {{{").unwrap();
        let rep = sync_from_disk(&mut m, &r);

        assert!(
            rep.load.failed.iter().any(|f| f.path.ends_with("bad.toml")),
            "坏文件要报出来：{:?}",
            rep.load.failed
        );
        assert_eq!(
            url_of(&m, "good").as_deref(),
            Some("http://good/mcp"),
            "好的那个不该受影响"
        );
    }

    /// 私有 server 也能被 sync 到（id 带 agent 前缀，路径在自己的房间）。
    #[test]
    fn 私有的也能sync() {
        let (r, _h) = roots("private");
        let mut mine = cfg("t1.gitea", "http://old/mcp");
        mine.owner = Some("t1".to_string());
        mine.name = "gitea".to_string();

        let mut m = McpManager::new();
        load_all(&mut m, &r);
        assert!(m.list().is_empty(), "一开始空");

        put(&r, &mine);
        let rep = sync_from_disk(&mut m, &r);

        assert_eq!(rep.added, vec!["t1.gitea".to_string()]);
        assert_eq!(url_of(&m, "t1.gitea").as_deref(), Some("http://old/mcp"));
    }

    /// `scan_all` 是纯读：**不该创建目录**。
    ///
    /// 红的样子：拿 `load_from_dir_owned` 当 scan 用（它会 `create_dir_all`）⇒
    /// 每次刷新界面都给所有 agent 造一遍空 `mcp/` 目录。
    #[test]
    fn scan不建目录() {
        let (r, _h) = roots("nodir");
        // 故意不建 mcp/ 目录
        assert!(!r.mcp().exists());

        let (found, rep) = scan_all(&r);
        assert!(found.is_empty());
        assert!(!rep.has_failures(), "目录不存在不是错误：{:?}", rep.failed);
        assert!(!r.mcp().exists(), "扫一下不该把目录建出来（那是副作用）");
    }
}

// ============ ⑥ #826：secret 的「来源」不许再被吃掉 ============

/// 三层结局必须**各不相同**（#826 的验收判据）：
///
/// | 构造 | 期望 |
/// |---|---|
/// | 私有层有 | `Ok`，值取私有，**零**警告 |
/// | 私有层无 → 公共层有 | `Ok`，值取公共，**恰好一条**警告 |
/// | 两层都无 | `Err`（不是「无警告」）|
///
/// 第 3 条是防假绿的关键：实现写错（把解析失败吞成「没有公共来源」）时，
/// 第 1 态和第 3 态都会表现为「无警告」—— 那就全绿了，而洞还在。
#[cfg(test)]
mod secret_origin {
    use super::*;
    use crate::domain::scope::Scope;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    /// 收 `WARN` 事件的最小 subscriber。
    ///
    /// ⚠️ 为什么不用 `crate::logging::tracing_bridge::install`：它是
    /// `set_global_default`，**一个进程只能成功一次** —— 第二个测试就再也收不到
    /// 东西了，而且失败是静默的（`install` 返回 false 没人看）。
    /// 这里用 `with_default` 挂**线程局部**默认，测试之间互不抢。
    struct WarnCatcher {
        events: Arc<Mutex<Vec<BTreeMap<String, String>>>>,
        /// 让 `enabled()` **一律返回 false** —— 专门用来构造「打算发、没人收」的现场。
        ///
        /// 只有 `探针自检_投递被拒时发出侧仍然记数` 会置 true。生产测试路径恒为 false。
        deaf: bool,
    }

    #[derive(Default)]
    struct FieldSink(BTreeMap<String, String>);

    impl tracing::field::Visit for FieldSink {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            self.0.insert(field.name().to_string(), value.to_string());
        }
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            // `%v`（Display）走的也是 record_debug —— 拿到的正好是人看到的那串
            self.0
                .insert(field.name().to_string(), format!("{value:?}"));
        }
    }

    impl tracing::Subscriber for WarnCatcher {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            // 桩子：自检要的现场是「宏跑了、事件被拒收」，不是「宏没跑」。
            !self.deaf && *metadata.level() <= tracing::Level::WARN
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            if *event.metadata().level() != tracing::Level::WARN {
                return;
            }
            let mut sink = FieldSink::default();
            event.record(&mut sink);
            self.events.lock().unwrap().push(sink.0);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// 跑一段代码，把其中发出去的 `WARN` 全收回来（字段表，一条一格）。
    fn catch_warns<T>(f: impl FnOnce() -> T) -> (T, Vec<BTreeMap<String, String>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let catcher = WarnCatcher {
            events: Arc::clone(&events),
            deaf: false,
        };
        let out = tracing::subscriber::with_default(catcher, f);
        let got = events.lock().unwrap().clone();
        (out, got)
    }

    /// 跟 `catch_warns` 一样，但订阅者**拒收一切**。
    ///
    /// 只服务于变异自检：证明「发出侧计数」在「捕获侧为空」时**仍然会 +1**。
    fn catch_warns_deaf<T>(f: impl FnOnce() -> T) -> (T, Vec<BTreeMap<String, String>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let catcher = WarnCatcher {
            events: Arc::clone(&events),
            deaf: true,
        };
        let out = tracing::subscriber::with_default(catcher, f);
        let got = events.lock().unwrap().clone();
        (out, got)
    }

    /// 一棵**假的** `Roots`：`<tmp>/.legion/{secrets,profiles}`。
    /// 一个字都不碰用户真实的 `~/.legion`（否则「你机器上有没有这个 key」会决定单测红不红）。
    fn fake_roots(tag: &str) -> (crate::test_support::TestDir, crate::paths::Roots) {
        let dir = crate::test_support::TestDir::new(&format!("legion-mcp-826-{tag}-"));
        let roots = crate::paths::Roots::from_home(&dir);
        (dir, roots)
    }

    fn config_with_env(id: &str, owner: Option<&str>, env: &[(&str, &str)]) -> McpServerConfig {
        McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(str::to_string),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: crate::domain::mcp::ToolFilter {
                include: vec![],
                exclude: vec![],
            },
            transport: McpTransport::Stdio {
                command: "true".to_string(),
                args: vec![],
                env: env
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            },
        }
    }

    fn env_of(cfg: &McpServerConfig, key: &str) -> String {
        match &cfg.transport {
            McpTransport::Stdio { env, .. } => env
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| panic!("没有 {key} 这一格")),
            _ => panic!("本组测试只造 stdio"),
        }
    }

    fn agent_scope(agent: &str) -> Scope {
        Scope::Agent(agent.to_string())
    }

    /// ⭐ 核心用例：私有命中 / 公共兜底 / 两层都无 —— 三种结局必须各不相同。
    #[test]
    fn 来源三态_私有命中不报_公共兜底报一条_都没有报错() {
        let (_dir, roots) = fake_roots("three-states");
        crate::secrets::write_to(&roots.profile("t1").join("secrets"), "own", "PRIVATE-OWN")
            .unwrap();
        crate::secrets::write_to(&roots.secrets(), "shared", "PUBLIC-SHARED").unwrap();
        let scope = agent_scope("t1");

        // ── 态 ①：私有层有 ⇒ 用它，且**不**报警 ──
        let cfg = config_with_env(
            "t1.gitea",
            Some("t1"),
            &[
                ("GITEA_TOKEN", "${secret:own}"),
                ("SHARED_TOKEN", "${secret:shared}"),
            ],
        );
        let (out, warns) = catch_warns(|| expand_secrets_scoped(&cfg, &roots, &scope));
        let out = out.unwrap();
        assert_eq!(env_of(&out, "GITEA_TOKEN"), "PRIVATE-OWN");
        assert_eq!(env_of(&out, "SHARED_TOKEN"), "PUBLIC-SHARED");

        // 恰好一条：只有 SHARED_TOKEN 那格是回落；私有命中的那格不许出现。
        assert_eq!(warns.len(), 1, "该只报公共兜底的那一格：{warns:#?}");
        let f = &warns[0];
        assert_eq!(f.get("agent").map(String::as_str), Some("t1"));
        assert_eq!(f.get("server").map(String::as_str), Some("t1.gitea"));
        assert_eq!(
            f.get("keys").map(String::as_str),
            Some("SHARED_TOKEN"),
            "私有命中的 GITEA_TOKEN 不该出现在警告里：{f:#?}"
        );
        assert_eq!(f.get("secrets").map(String::as_str), Some("shared"));
        let want_path = roots.secrets().display().to_string();
        assert_eq!(f.get("path").map(String::as_str), Some(want_path.as_str()));
        assert!(
            f.get("message").is_some_and(|m| m.contains("公共兜底")),
            "得能认出来这是我们发的那条：{f:#?}"
        );

        // ── 态 ② / ③：同一棵假树里换个没写过的名字 ──
        let cfg_missing = config_with_env("t1.gitea", Some("t1"), &[("K", "${secret:nope}")]);
        let (res, warns) = catch_warns(|| expand_secrets_scoped(&cfg_missing, &roots, &scope));
        let err = res.unwrap_err();
        assert!(
            err.contains("nope"),
            "报错里得带名字，不能是一句笼统的失败：{err}"
        );
        // ⚠️ 这一句是防假绿的核心：态 ③ 是 `Err`，不是「静默的无警告」。
        assert!(
            warns.is_empty(),
            "解析失败不该被当成「没有公共来源」：{warns:#?}"
        );
    }

    /// 同一个 server 好几格都回落 ⇒ **只发一条**汇总（不然一个 server 能刷屏）。
    #[test]
    fn 多条回落只发一条汇总() {
        let (_dir, roots) = fake_roots("aggregate");
        crate::secrets::write_to(&roots.secrets(), "shared", "PUBLIC").unwrap();
        let cfg = config_with_env(
            "t1.gitea",
            Some("t1"),
            &[
                ("A", "${secret:shared}"),
                ("B", "Bearer ${secret:shared}"),
                ("C", "${secret:shared}"),
            ],
        );
        let attempts_before = warn_public_fallbacks_attempts();
        let (out, warns) = catch_warns(|| expand_secrets_scoped(&cfg, &roots, &agent_scope("t1")));
        let attempted = warn_public_fallbacks_attempts() - attempts_before;
        assert_eq!(env_of(&out.unwrap(), "B"), "Bearer PUBLIC");
        // ⚠️ 顺序有意义：先证「打算发」，再证「收到了」。
        //    反过来断言（先查 warns.len()）的话，失败时看不出是哪一层坏的 ——
        //    这正是 #1013 那个「值对、警告 0 条」的现场分不清根因的原因。
        assert_eq!(
            attempted, 1,
            "发出侧：应当打算发 1 条汇总。0 条 ⇒ 业务没走到 warn_public_fallbacks（真逻辑 bug），不是投递问题"
        );
        assert_eq!(
            warns.len(),
            1,
            "捕获侧：打算发 {attempted} 条、只收到 {} 条 ⇒ 投递丢了（#1013：callsite Interest 缓存 / subscriber 槽位）：{warns:#?}",
            warns.len()
        );
        assert_eq!(
            warns[0].get("keys").map(String::as_str),
            Some("A,B,C"),
            "三个槽位都得在里面：{:#?}",
            warns[0]
        );
    }

    /// ⚠️ 这是给上面那对「发出侧 / 捕获侧」断言做的**变异自检**，不是业务测试。
    ///
    /// 它证明 `attempted = 1` 与 `caught = 0` 这个组合**真能同时出现**。
    /// 没这一条的话，那对断言可能只是「两个永远相等的数」—— 那等于没加，
    /// 而且比没加更坏（它看上去像有区分力）。
    ///
    /// 构造方式：拿一个 `enabled()` 恒 false 的订阅者包住调用 ⇒ `tracing::warn!`
    /// 宏本身会跑到底（所以计数器 +1），但事件一发出就被拒收（所以 captures = 0）。
    #[test]
    fn 探针自检_投递被拒时发出侧仍然记数() {
        let (_dir, roots) = fake_roots("probe-deaf");
        crate::secrets::write_to(&roots.secrets(), "shared", "PUBLIC").unwrap();
        let cfg = config_with_env("t1.gitea", Some("t1"), &[("A", "${secret:shared}")]);

        let attempts_before = warn_public_fallbacks_attempts();
        let (out, warns) =
            catch_warns_deaf(|| expand_secrets_scoped(&cfg, &roots, &agent_scope("t1")));
        let attempted = warn_public_fallbacks_attempts() - attempts_before;

        assert!(out.is_ok(), "展开本身应当成功（拒收只影响日志，不影响值）");
        assert_eq!(
            env_of(&out.unwrap(), "A"),
            "PUBLIC",
            "值仍然得是对的 —— 否则这个自检测的就不是投递那一层"
        );
        assert_eq!(
            attempted, 1,
            "发出侧必须看见这 1 次。看不见 ⇒ 计数器挂在「投递成功」上，那就分不出「没打算发」和「发丢了」"
        );
        assert_eq!(warns.len(), 0, "捕获侧必须是 0 —— 否则这个自检没有区分力");
    }

    /// 根域（没有 owner）读到的**只能是**公共层 —— 那不是回落，报了就刷屏。
    #[test]
    fn 没有归属时不报警() {
        let (_dir, roots) = fake_roots("root-scope");
        crate::secrets::write_to(&roots.secrets(), "shared", "PUBLIC").unwrap();
        let cfg = config_with_env("gitea", None, &[("K", "${secret:shared}")]);

        let (out, warns) = catch_warns(|| expand_secrets_scoped(&cfg, &roots, &Scope::Root));
        // 值仍然读得到 —— 本任务**不改回落语义**
        assert_eq!(env_of(&out.unwrap(), "K"), "PUBLIC");
        assert!(
            warns.is_empty(),
            "根域只能读公共层，这是没得选不是回落：{warns:#?}"
        );
    }

    /// 分类层本身也得对：`expand_map_scoped` 只报**回落的那几格**。
    #[test]
    fn 分类只报回落的那几格() {
        let (_dir, roots) = fake_roots("classify");
        crate::secrets::write_to(&roots.profile("t9").join("secrets"), "own", "MINE").unwrap();
        crate::secrets::write_to(&roots.secrets(), "shared", "PUBLIC").unwrap();

        let raw: BTreeMap<String, String> = [
            ("A".to_string(), "${secret:own}".to_string()),
            ("B".to_string(), "${secret:shared}".to_string()),
        ]
        .into_iter()
        .collect();

        let (res, _warns) = catch_warns(|| expand_map_scoped(&raw, &roots, &agent_scope("t9")));
        let (map, uses) = res.unwrap();
        assert_eq!(map["A"], "MINE");
        assert_eq!(map["B"], "PUBLIC");
        assert_eq!(
            uses,
            vec![PublicSecretUse {
                key: "B".to_string(),
                secret: "shared".to_string(),
            }],
            "只有一个回落，别把私有命中也算进去"
        );
    }
}

#[cfg(test)]
mod icon_toml_tests {
    use super::*;
    use crate::domain::mcp::{Icon, McpServerConfig, McpTransport, ToolFilter};

    fn tmp_file(tag: &str, body: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "legion-icon-toml-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{tag}.toml"));
        std::fs::write(&path, body).unwrap();
        (dir, path)
    }

    fn base_toml(extra: &str) -> String {
        format!("name = \"probe\"\n{extra}transport = \"stdio\"\ncommand = \"/bin/true\"\n")
    }

    #[test]
    fn icon_安全闸_放行_https_与_data_image_拒绝脚本与凭证() {
        assert!(Icon::parse_src("https://example.test/icon.png").is_some());
        assert!(Icon::parse_src("https://cdn.example.test/a/b.svg").is_some());
        assert!(Icon::parse_src("data:image/png;base64,AAAA").is_some());
        assert!(Icon::parse_src(" https://example.test/icon.png ").is_some());

        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "file:///etc/passwd",
            "http://example.test/icon.png",
            "ws://example.test/icon.png",
            "data:text/html,<script>alert(1)</script>",
            "https://user:pass@example.test/icon.png",
            "https://example.test@evil.test/icon.png",
            "",
            "   ",
        ] {
            assert!(Icon::parse_src(bad).is_none(), "不该放行：{bad:?}");
        }
    }

    #[test]
    fn toml_里的_icon_能读回来() {
        let (dir, path) = tmp_file(
            "ok",
            &base_toml("icon = \"https://example.test/icon.png\"\n"),
        );
        let (cfg, warnings) = read_raw(&path, None).unwrap();
        assert_eq!(
            cfg.icon.as_ref().map(Icon::src),
            Some("https://example.test/icon.png"),
            "icon 没读出来"
        );
        assert!(
            warnings.is_empty(),
            "合法 icon 不该有 warning：{warnings:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 坏图标只丢图标不拖垮_server() {
        let (dir, path) = tmp_file("bad", &base_toml("icon = \"javascript:alert(1)\"\n"));
        let (cfg, warnings) = read_raw(&path, None).unwrap();
        assert!(cfg.icon.is_none(), "不安全地址不能进 config");
        assert_eq!(cfg.name, "probe", "server 本身照样加载");
        assert!(
            warnings.iter().any(|w| w.contains("icon")),
            "坏图标要警告，不能静默吞：{warnings:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 没写_icon_的老配置照常加载() {
        let (dir, path) = tmp_file("legacy", &base_toml(""));
        let (cfg, warnings) = read_raw(&path, None).unwrap();
        assert!(cfg.icon.is_none());
        assert!(warnings.is_empty(), "{warnings:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn icon_只在有值时写出_且落在顶层() {
        let with_icon = McpServerConfig {
            icon: Icon::parse_src("https://example.test/icon.png"),
            dgc_credential: false,
            owner: None,
            enabled: true,
            id: "x".into(),
            name: "X".into(),
            tools_filter: ToolFilter::default(),
            transport: McpTransport::Stdio {
                command: "npx".into(),
                args: vec![],
                env: vec![("TOKEN".into(), "v".into())],
            },
        };
        let text = to_toml(&with_icon);
        assert!(
            text.contains("icon = \"https://example.test/icon.png\"\n"),
            "{text}"
        );
        assert!(
            text.find("icon = ").unwrap() < text.find("[env]").unwrap(),
            "icon 掉进 [env] 表里了：\n{text}"
        );
        let without = McpServerConfig {
            icon: None,
            ..with_icon
        };
        assert!(!to_toml(&without).contains("icon ="), "None 不该写空行");
    }
}
