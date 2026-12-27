//! **legion-core** —— 合租房的框架（平台内核）。
//!
//! ## 它是什么
//!
//! 煊的话：**「`ides-core` 是客人的设计图，`legion-core` 是合租房的」** ——
//! 两个不一样的东西。`legion-core` 管的是**平台**（住户 / 房间 / 工作台 / 权限 / 事件）；
//! agent 内核（将来从 hermes-core/gNM 抽出的 `ides-core`）是**客人自己**的设计图。
//! ⇒ 将来 **`legion-core` 依赖 `ides-core`**，不是反过来。
//!
//! ## ⭐ 铁律（AGENTS.md）
//!
//! > **平台能力代码绝不能进 `src-tauri`。**
//!
//! **判据：本 crate 能单跑** —— `cargo test -p legion-core` 不需要 Tauri、不需要窗口。
//! 所以 **Cargo.toml 里没有 tauri 依赖**，而且以后也不许加。
//!
//! ## 现在有什么（骨架期）
//!
//! | 模块 | 是什么 |
//! |---|---|
//! | [`domain`] | 纯类型（`AgentProfile` / `ToolDescriptor` / `ToolPolicy`），无 IO |
//! | [`domain::toolset`] | ⭐ **平台工具集** —— legion 自己给 agent 的能力（非 MCP，D8） |
//! | [`domain::mcp`] | MCP / 工作台领域类型（配置 / 状态 / UI 资源） |
//! | [`mcp`] | ⭐ **MCP 客户端** —— 启动器 + 注册表（**spawn 真进程**，stdio / HTTP） |
//! | [`ports`] | trait（`ProfileStore`）—— 领域对象不碰具体实现 |
//! | [`fs_profile_store`] | 实现：**扫目录发现 agent** |
//! | [`authority`] | **授权表** —— 谁 + 哪条工作台工具 → 允许/审批/禁止 |
//!
//! ## 第一块真肉为什么是「profile 发现」
//!
//! 1. **有真实语义**：不是编的，是**扫出来的**（跟 IDES 的「一个 profile = 一个房间」接上）
//! 2. **是「多 agent」的地基**：要管 agent，先得知道有哪些
//! 3. **当场验证铁律**：这个 crate 一建，「平台代码不进壳」+「core 能单跑」第一次成立
//!
//! ⚠️ **刻意不做的事**（煊）：**不解析 `config.toml`** —— *「能发现就算胜利」*。
//! 房间名 = agent 标识，**不需要另外的配置解析**。
//! （将来做配置修改 / 管理时，能找到它就"信手拈来"。）

pub mod authority;
/// ⭐ **浏览器能力**：定位系统 Chromium 系浏览器、拉起独立窗口、等 CDP 就绪。
///
/// 判据：至少三类场景要用它（展示 HTML 报告 / agent 驱动真浏览器 / 打开 PDF），
/// 每个 tool 各写一遍必然有人漏 `--user-data-dir`（然后 CDP 永远连不上）。
pub mod browser;
/// ⭐ **token 费用估算**（#1720）—— 模型名 + input / 缓存命中 / output token → USD。
///
/// 纯算价（[`cost::estimate`]）不碰网络；价表三档：**新鲜拉取 > 本地缓存 > 内嵌快照**。
/// 价表来源（`price_source`）与日期（`price_updated_at`）跟着结果一起给 ——
/// 用兜底算出来的钱要能看出是旧价。
pub mod cost;
/// ⭐ **凭据从哪来** —— trait 表达，不碰具体实现（同 [`ports`] 的手法）。
///
/// 判据：同一句「拿 api_key / base_url」，开发（`.env`）和生产（云服务下发）
/// 答案完全不同 ⇒ 组装方只认 trait，不认来源。
pub mod credentials;
pub mod delta_counter;
/// ⭐ **最近打开的文档历史**（issue #1468）—— 按 agent 持久化的列表，跟 `shown` 正交。
pub mod doc_history;
/// ⭐ **文档域**：PDF 标注的读写（供 `legion_show` 用）。
/// 判据：文件 IO 在 Rust 一次做完，只把标注 JSON 传给前端。
pub mod document;
pub mod domain;
/// ⭐ **组织关系**（#360）—— 一张「分工图」：谁在哪个部门、谁是总管。
///
/// 判据：**profile 代表这个人本身，组织关系是定义组织和那些人在组织里。**
/// 所以它**单独一个文件**（`~/.legion/org.toml`），不塞进 `legion.toml`。
pub mod fs_org_store;
pub mod fs_profile_store;
/// ⭐ **本地 HTTP 服务**（平台能力）：给外部浏览器窗口供页面 + 文件 API。
///
/// 判据：**同一个能力被两处需要 ⇒ 它是平台能力** ——
/// 当前服务 viewer（外部浏览器窗口 + 文件 API）。
pub mod local_server;
pub mod mcp;
pub mod model_catalog;
pub mod org;
/// ⭐ **平台信息原语**（issue #2）—— 「壳开原语」的模板。
///
/// 判据（`AGENTS.md` §3「壳归壳」）：**壳只给原语，判断在前端**。
/// 这里只回答「平台是什么」（纯 `std::env::consts`，零依赖、无 Tauri），
/// 报不报、报哪个字段全在前端。壳那边只做一行转发。
pub mod platform;
pub mod ports;
pub mod processes;
pub mod providers;
/// ⭐ **感知层**（issue #145）—— agent 的 HUD：时间 / 平台 / 路径 / **用户是否在看它**。
///
/// 判据：**纯业务逻辑，零 UI，零 Tauri** ⇒ `cargo test -p legion-core` 能单跑。
/// 注入点是 `legion-ides` 的 `SensingHook`（`TurnStart` → `push_section`）。
///
/// ⚠️ 核心一条：**「不知道」和「不在」必须在类型层面分开**
/// （[`sensing::SessionFocus::Unknown`] vs `Elsewhere`）——
/// 混了会让正在跟用户聊天的 agent 以为没人在看，然后不说话了。
pub mod sensing;
/// ⭐ **webhook 接收**（#1534）—— 外部系统（Gitea / CI）POST 进来转成传呼。
///
/// ⚠️ 跟 `local_server` 是**两个口**：那个只绑 127.0.0.1（viewer / LLM router），
/// 这个绑用户配的那张网卡（Gitea / runner 在别的机器上）。理由见模块文档。
pub mod webhook;

/// ⭐ `/` 技能补全面板的清单形状（#4 阶段 2）—— 跟感知块同一份数据源，
/// 只是多带一个 `SKILL.md` 绝对路径。
pub mod skill_catalog;

/// ⭐ **skill 架子的唯一真相源** —— 「有哪些根、按什么顺序」。
///
/// ## ⚠️ 这个模块答的问题，以前散在四处
///
/// 加生态架（#4）那次，`vec![primary] + push(ecosystem)` 这个动作在感知装配、
/// `/` 面板、两个 example 里各写了一遍。每处都对，但「加第三个根」要改四处，
/// 漏一处的后果是**静默的**（agent 看不见书 / 面板里搜不到，都不报错）。
///
/// 现在只有 [`skill_shelf::SkillShelf`] 知道根有哪些，消费方只问它。
pub mod skill_shelf;

/// ⭐ **持久化层** —— 两个原语，就这两个（`docs/arch/v6-persistence.html`）。
///
/// | 原语 | 是什么 | 不是什么 |
/// |---|---|---|
/// | [`paths`] | 路径注册表（纯函数，可单测） | **不是**扫描 / 索引 / 监听 |
/// | [`db`] | 一个 `legion.db` 实例（启动建好，模块共用） | **不是**每个模块一个连接 |
///
/// 判据：**只有一个消费者的能力，放消费者自己那儿。**
pub mod db;
pub mod paths;

/// ⭐ **电脑操控活跃检测** —— 两个 deadline 的共享时间戳（#1688）。
///
/// 判据：**壳（鼠标钩子 / 轮询）+ 执行体（`legion_desktop` 的拒门）两边都要读写同一张表**，
/// 住在任何一边都会让另一边够不着 —— 这一层是中立的。
pub mod desktop_activity;

/// ⭐ **spawn 地基** —— PATH 分层 + 孤儿回收（issue #200）。
///
/// 判据：**这是所有 spawn 点共用的地基，不是某个消费者的私事。**
/// 9 个 `Command::new` 此前各写各的：MCP 用 `SIGTERM` 无宽限、
/// bash 工具用 `SIGKILL` + 2 秒宽限、browser 手写 `kill`/`taskkill`。
///
/// 两条核心结论（都有实测支撑，见模块文档）：
///
/// 1. **修地基是一处，修消费者是每处** —— `Command::new` 默认继承父进程
///    全部 env，所以 `ensure_path()` 设一次，所有裸 spawn 自动受益。
/// 2. **PATH 只能承诺 L0+L1+L2**，用户 shell 的 rc（L3）是加成不是契约。
pub mod spawn;

/// ⭐ **图片编码** —— 本地图片 → `data:` URL（issue #194 vision）。
///
/// 判据：**token 按分辨率算，不按字节**（实测：同一张 512×512，1.8KB 和
/// 769.6KB 都是 219 prompt_tokens）⇒ 控制成本靠**缩像素**，不靠压体积。
///
/// ⚠️ 这里**不做模型能力检查**。煊 2026-11-05 拍板：「发过去等于你自己看，
/// 看不看得见你自己知道」—— 而且探测成功 ≠ 这次能看见（给的是会过期的保证）。
pub mod vision;

/// ⭐ **日志** —— 前后端统一 JSONL，崩溃也留证据。
///
/// 判据：**崩溃诊断是平台能力**（所有 agent / 所有模块都要），而且必须能单测 ——
/// 放壳里就等于放弃验证「强杀时不丢」这件事（那正是 ides 的病）。
///
/// ⚠️ 内部只用 `File` 直写，**绝不包 `BufWriter` / `non_blocking`**（见模块文档）。
pub mod logging;

/// ⭐ **聊天记录** —— 一轮对话落盘（给用户回顾用，**不是** gnm 的 raw）。
///
/// 判据：**gnm raw 里没有 `reasoning`**（只有 role/content/tool_calls/tool_call_id），
/// 而且它的目标读者是**提炼**不是人 ⇒ 从 raw 派生聊天记录会丢思维链。
/// 两者同源（都来自 `TurnCtx.own_messages()`），不是双事实源。
///
/// 写的时候**只存事实不裁剪**（shi 2026-10-27 的判据：不可逆的决定留给读的时候）。
pub mod chat_log;

/// ⭐ **会话附件（贴图）的落盘与过期清理**（#1097）。
///
/// 判据：贴图是**缓存**，不是用户资产 —— 它的生命周期跟着那段聊天走。
/// 以前落系统临时目录，等于把清理权交给 OS（何时清、清多少全看系统心情）；
/// 现在落 `~/.legion/attachments/<日期>/` + 自己的保留期，**到期就删、不涨**。
///
/// ⚠️ 只动磁盘，**不碰** `chat_message` 正文 —— 图没了之后那段 markdown
/// 由渲染侧的 `img-fallback.ts` 降级成「文件已失效」占位。
pub mod attachment_store;

/// ⭐ **Todo** —— 用户的待办（本地「用户 + 多 agent」协作看板）。
///
/// 三层实体 `group → list → item`；四个智能视图**全是查询不是字段**。
/// 见 [`domain::todo`]（类型 + 纯函数）与本模块（SQL）。
pub mod todo;

/// ⭐ **部门白板（section board）**（#1746 / #1747）—— 一个 section 一块帖子板。
///
/// 四种帖子：`charter` / `notice` / `propose` / `reply`（同表不同 kind）。
/// 类型在 [`domain::board`]，SQL 在本模块。
///
/// 判据（煊 2026-12-24）：**不是群聊、不是 todo、不是 issue**；
/// 板不叫醒人（只有 urgent notice 和 @ 两个例外，都在上层）。
pub mod board;

/// ⭐ 快捷键配置的持久化（`~/.legion/hotkeys.json`）。
///
/// 跟 `todo` 一样：**业务判断住 core，壳只转发**。
/// 能单跑：`cargo test -p legion-core hotkeys`。
pub mod hotkeys;

/// ⭐ **测试专用工具**（issue #339）—— 只在 `#[cfg(test)]` 下编译，不进产品二进制。
///
/// 目前只有 [`test_support::TestDir`]：测试临时目录的**唯一**做法。
///
/// ⚠️ **不要再自己写 `std::env::temp_dir().join(format!("...-{tag}-{pid}"))`** ——
/// 那个模式有三个缺陷（唯一性靠人记得、remove/create 空窗、从不清理），
/// 详见模块文档。判据：**唯一性要靠结构保证，不能靠「人记得起不重名的 tag」。**
#[cfg(test)]
pub mod test_support;

/// **静态闸门**：测试与示例不许用**固定名**临时目录（#801 ②）。
///
/// 跟 [`test_support::TestDir`] 是一对：那个给出**唯一正确做法**，
/// 这条让**绕开它的写法红**。判据、掩码、四个自检见模块文档。
#[cfg(test)]
mod lint_tempdir;

/// **静态闸门**：测试代码不许改一个「有读者」的进程环境变量（#1015）。
///
/// 与 [`lint_tempdir`] 同一族：一条测试闸门守的是「临时目录不许固定名」，
/// 这条守的是「进程环境不许被测试写」——两个都是「全局共享状态 + 并行测试」。
#[cfg(test)]
mod lint_test_env;

/// ⭐ **偏好设置文件的通用读写**（原子写 / 坏数据降级）。
///
/// 抽出来是因为**第二个消费者出现了**（`preferences` 的 submitMode）——
/// 判据：第二个用户出现才抽，不是提前设计。
pub mod prefs;

/// ⭐ **偏好设置**（`~/.legion/preferences.json`）—— 目前只有「回车发送方式」。
///
/// ⚠️ 跟 `hotkeys` 分文件：那是**键位映射**（参与派发匹配），
/// 这是**行为偏好**（不参与任何匹配）。塞一起将来拆不开。
pub mod preferences;

/// ⭐ **MCP 订阅源列表**（`~/.legion/registries.toml`）—— issue #355 / P2。
///
/// 回答「**从哪几处找可装的 MCP server**」，只此一件。
/// ⚠️ 不拉网络（拉取归前端 `HubSource`）、不是已装列表（那是 `mcp/*.toml`）。
/// ⚠️ `secret_ref` **只存名字**，类型里根本没有能装真值的字段。
pub mod registries;
/// ⭐ **闹钟**（#1277）—— 到点唤醒常驻 agent 本体的规则与仓储。
pub mod schedule;

/// ⭐ **秘密存储**（`~/.legion/secrets/<名字>`，600）—— `${secret:名字}` 的真值。
///
/// 判据：**配置可以到处飞（`mcp/*.toml` 里只留引用），真值只留在原地。**
/// 名字会变成文件名 ⇒ 这层的名字校验就是**路径穿越防线**（不是洁癖）。
///
/// ⚠️ v1 不加密、不碰钥匙串 —— 理由见模块文档（都是实测出来的）。
pub mod secrets;

/// ⭐ **网页正文抓取**（issue #441）—— `legion_fetch` 的语义层。
///
/// 判据：抓 + 提取是**有 IO 的语义**（跟 `vision` / `document` 同层），
/// 不收参数、不拼返回 —— 那是 `legion-ides::fetch_tool` 的事。
pub mod fetch;

/// ⭐ **视频站的封面 + 标题**（#719 第二刀）—— 卡片不再是一张白卡。
///
/// 判据：抓 HTTP / 解析 JSON / 校验 id 是**业务判断** ⇒ 归 core（不在壳里）。
/// ⚠️ 这里的 id 校验是**安全边界**，不是「查不到就算」——见模块头。
pub mod video;

pub use domain::todo as todo_domain;

pub use db::{Db, DbError};
pub use paths::{audit_dump_root, Roots};

pub use authority::{AuthorityTable, Grant};
pub use credentials::{
    clear_bearer_source, install_bearer_source, BearerSource, CredentialError, CredentialSource,
    LlmCredentials,
};
pub use domain::account::{AccountInfo, QuotaLevel};
pub use domain::agent::{AgentEvent, AgentSpec, HostError, ToolDescriptor, WorkbenchMount};
pub use domain::capability::{
    AuthorityError, Decision, Principal, Reason, ToolHints, ToolPolicy, ToolRef,
};
pub use domain::mcp::{
    AuthChallenge, CapabilityProbe, DeclaredCapabilities, Icon, McpCost, McpError, McpServerConfig,
    McpServerStatus, McpTransport, ResourceRef, ServerCapability, ToolCost, UiResource,
    UiResourceCsp, UiResourceMeta, UiResourcePermissions,
};
pub use domain::toolset::{PlatformToolset, EXPECTS_REPLY_KEY};
pub use domain::{AgentProfile, ProfileError};
pub use fs_profile_store::FsProfileStore;
pub use mcp::{McpClient, McpManager};
pub use ports::{
    AgentAdmin, AgentDraft, AgentEventSink, AgentHost, AgentPatch, AgentRemoval, OrgStore,
    ProfileStore, WorkbenchCaller,
};

/// 默认的 profiles 根目录：`~/.legion/profiles/`
///
/// **一个 agent = 一个房间 = 一个子目录**（D8）。
/// 隔离天然成立 —— **文件系统边界就是房间边界**。
///
/// ⚠️ 这里只**算路径**，不创建、不读盘。
/// 目录在哪儿由调用方决定（壳 / 测试 / 将来别的宿主）—— 领域层不写死环境。
///
/// # ⚠️⚠️ **不要再自己拼 `home.join(".legion")`**（2026-11-04 改）
///
/// 这里原来独立算了一遍「HOME + `.legion/profiles`」，跟
/// [`paths::Roots::detect`] 是**同一件事的两个实现**。后果很具体：
/// 加 `LEGION_HOME` 覆盖时只改一边 ⇒ **profiles 走新根、`legion.db` 走旧根**
/// —— 数据劈成两半，而且两边看起来都正常。
///
/// ⇒ 现在**委托给唯一的事实源**：`Roots::detect().profiles()`。
/// 判据：路径只有一个来源（本文件 `paths.rs` 的模块纪律原文）。
pub fn default_profiles_root() -> std::path::PathBuf {
    paths::Roots::detect().profiles()
}

/// **组织关系的落点**（`~/.legion/org.toml`）—— #360。
///
/// ⭐ 同样的纪律：**委托给唯一事实源** `Roots::detect()`，
/// 别在外面自己拼 `home.join(".legion/org.toml")` ——
/// 那会让 `LEGION_HOME` 覆盖时又劈成两半（见上面那段 2026-11-04 的教训）。
pub fn default_org_toml_path() -> std::path::PathBuf {
    paths::Roots::detect().org_toml()
}

/// 我们往 HTTP 上游自报家门时用的产品名 + 版本（`legion/0.5.0`）。
///
/// # 为什么要有这个常量
///
/// 2026-11-20 爹在 magpie 上看到 legion 的请求被标成 `ureq` —— 因为
/// `ureq` 的默认 UA 是 `ureq/<ver>`，而**转发给网关的几处 Agent 没设 UA**。
///
/// ⚠️ 关键是「设了一次」不算数：一设就要在 8 个 `ureq::Agent` 上设，
/// 写在各个模块里就是**同一份字符串写 N 份**，下次谁加一个新的出口必然漏掉。
/// ⇒ 前缀收敛到这一个常量，各出口只决定**后缀**（谁在用这个出口）。
///
/// 格式照着 ureq 的默认形状：`product/version (注释)` —— 括号里放
/// 「哪个组件在用」，网关那边能直接读 product 段。
pub const USER_AGENT: &str = concat!("legion/", env!("CARGO_PKG_VERSION"));
