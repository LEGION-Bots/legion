//! **路径注册表** —— 持久化层的原语①。
//!
//! ## 它是什么
//!
//! **一堆路径计算**，没有别的。没有扫描、没有索引、没有文件监听 ——
//! 那些是**消费者自己的事**（见 `docs/arch/v6-persistence.html` §2）。
//!
//! 对齐 ides 的 `paths.rs`（347 行，大半是注释和跨平台分支）：
//! 持久化层对路径的职责就是「**统一引用**」—— 一个常量，不是一套机制。
//!
//! ## ⭐ 两棵树（v5 定的）
//!
//! | 树 | 根 | 是什么 |
//! |---|---|---|
//! | **机器资产** | `~/.legion` | 本体 / db / 构建产物 / 索引（不进云同步，卸载也不删） |
//! | **用户资产** | `~/Documents/legion_home` | 资料库 / agent 工作空间（云同步是特性） |
//!
//! 判据（v5）：**卸载后用户会想念的 → Documents；不会想念的 → `~/.legion`**。
//!
//! ## ⭐ 一条纪律：**这层不认识「agent」**
//!
//! 它只认「传进来的名字」—— [`Roots::workspace`] 拿一个 `&str`，拼出子目录。
//! 里面**没有** `if agent == "adai"` 这种判断，也没有「已注册 agent 列表」的概念。
//!
//! 判据：**加一个 agent，这层一行都不用改。**
//! 隔离靠**传进去的路径不同**，不是靠这层做决策。
//!
//! ## ⚠️ 纯函数纪律
//!
//! - 这里**只算路径**：不创建目录、不读盘、不查环境（除了 [`Roots::detect`]）
//! - 每个函数都有**可测的纯函数版本**（参数化 root）⇒ `cargo test -p legion-core` 单跑
//! - 目录什么时候建？调用方显式调 [`Roots::ensure_dirs`] —— **算路径和造目录是两件事**

use std::path::{Path, PathBuf};

/// 两棵树的根 —— 持久化层所有路径都从这里派生。
///
/// ⚠️ **不要**在模块里自己拼 `format!("{}/...", home)`：路径只有一个来源，
/// 否则换布局时要满仓找字符串。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    /// 机器资产根（`~/.legion`）
    data: PathBuf,
    /// 用户资产根（`~/Documents/legion_home`）
    documents: PathBuf,
}

impl Roots {
    /// 从「家目录」算出两棵树 —— **纯函数**（测试就靠它）。
    pub fn from_home(home: &Path) -> Self {
        Self {
            data: home.join(".legion"),
            // ⚠️⚠️ **不能叫 `legion`**（2026-10-26 改）——
            //    开发时源码仓库恰好就在 `~/Documents/legion`，
            //    跟「用户资产根」撞成同一个目录。后果：
            //    `git clean -fdx` / `rm -rf` 会**连用户数据一起删**
            //    （workspace 是 agent 的家，library 是用户的资料库）。
            //
            //    ⇒ 改叫 `legion_home`：**产品的数据目录不要用产品名本身**。
            //       源码在 `legion`，数据在 `legion_home`，天然分开 ——
            //       dev 环境不再需要环境变量覆盖。
            //
            // ⚠️ 这也跟「agent 的家」形成一致的隐喻：
            //    agent 的家 = `legion_home/workspace/<id>/`
            //    legion 的家 = `~/Documents/legion_home`
            documents: home.join("Documents").join("legion_home"),
        }
    }

    /// 测试 / 特殊宿主（便携模式等）用：直接指定两个根。
    pub fn new(data: impl Into<PathBuf>, documents: impl Into<PathBuf>) -> Self {
        Self {
            data: data.into(),
            documents: documents.into(),
        }
    }

    /// ⚠️ **唯一读环境的地方**（`HOME`）。
    ///
    /// 拿不到 HOME 时退回当前目录 —— 跟 [`crate::default_profiles_root`] 同一个兜底策略，
    /// 不 panic（一个路径算不出来不该让整个 app 起不来）。
    pub fn detect() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::from_home(&home)
    }

    // ─────────── 根 ───────────

    /// 机器资产根（`~/.legion`）
    pub fn data(&self) -> &Path {
        &self.data
    }

    /// 用户资产根（`~/Documents/legion_home`）
    pub fn documents(&self) -> &Path {
        &self.documents
    }

    // ─────────── 机器资产（~/.legion）───────────

    /// ⭐ 数据库文件 —— 一个 `legion.db`，模块共用（v6 纪律①）
    pub fn legion_db(&self) -> PathBuf {
        self.data.join("legion.db")
    }

    /// 本体根：一个目录 = 一个 agent（房间名 = 标识）
    pub fn profiles(&self) -> PathBuf {
        self.data.join("profiles")
    }

    /// 某个 agent 的**本体**（gnm 记忆 / 配置）。
    ///
    /// ⚠️ **它不是 cwd** —— `cwd` 是所有工具的默认目标（`rm -rf *` 全打在那），
    /// 本体放那儿等于把命门摆在默认目标上（v5 三层模型）。
    pub fn profile(&self, agent: &str) -> PathBuf {
        self.profiles().join(agent)
    }

    /// 构建产物（node_modules / target）—— **不是资产**，可清理
    pub fn build_dir(&self, agent: &str) -> PathBuf {
        self.data.join("build").join(agent)
    }

    /// 会话附件 —— 某个会话的**副产品**，不跟着用户文档走（学 DSH）
    pub fn attachments(&self) -> PathBuf {
        self.data.join("attachments")
    }

    /// 定时任务脚本
    pub fn cron(&self) -> PathBuf {
        self.data.join("cron")
    }

    /// ⭐ **侧载 MCP 配置目录**（`~/.legion/mcp/`）—— 一个 server 一个 `.toml`。
    ///
    /// ## 位置：`~/.legion`，跟 `profiles/` 平级
    ///
    /// ⚠️ **先纠正一个容易搞反的分层**（2026-11-03 煊定的口径）：
    ///
    /// | 目录 | 是什么 | 卸载时 |
    /// |---|---|---|
    /// | `~/.legion/` | **本体 + 用户资产**（`profiles/` 记忆、`legion.db` 聊天记录、配置） | **不删** —— 里面是 agent 的人格 |
    /// | `~/Documents/legion_home/` | **agent 的合租房**：默认工作区，拉粑粑的地方 | 也不删，但丢了不心疼 |
    ///
    /// **MCP 配置属于用户资产**：用户自己装、自己试、留下的都是自己满意的，
    /// 而且 `[env]` 里带 token。⇒ 跟 `profiles/` 同住 `~/.legion`。
    ///
    /// ⚠️ **不配放 `legion_home`** —— 那是 agent 的产出区（工作产物），
    /// 不是「平台怎么连外部服务」的注册表。两者混了，就会变成
    /// 「清理工作区把配置一起清了」。
    ///
    /// 位置判断也跟同类应用一致：workbuddy 用 `~/.workbuddy/`、
    /// Claude Code 用 `~/.claude.json` —— 都是 **home 下的隐藏路径**。
    ///
    /// ## ⚠️ 为什么不叫 `mcp.json`
    ///
    /// 一个 server 一个文件 —— 删/改永远不碰别人的配置。
    /// 单文件全量写在 workbuddy 上静默吃掉过用户的 tdesign（2026-11-03 实证）。
    ///
    /// ## ⚠️ 已知的遗留（不属于本函数）
    ///
    /// `~/.legion/` 现在把**垃圾**（`logs/`、`legion.db.bak-*` 一堆历史备份）
    /// 和**资产**（`profiles/`、`legion.db`）平级摆着 —— 这才是
    /// 「data 目录该放什么还不确定」的真正来源。清理策略是另一件事，别在这加层。
    pub fn mcp(&self) -> PathBuf {
        self.data.join("mcp")
    }

    /// ⭐ 日志目录（`~/.legion/logs`）。
    ///
    /// ⚠️ **必须落在 `~/.legion`，不能落 `~/Documents/legion_home`** ——
    /// 后者是 OneDrive 同步目录：①会触发云同步 ②会产生同步冲突
    /// ③可能把日志里的路径/token 传到云上。
    ///
    /// 按 v5 判据：日志属于「**卸载后不会想念的**」⇒ 归机器资产。
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }

    // ─────────── 用户资产（~/Documents/legion_home）───────────

    /// ⭐ 资料库（公共区，用户和所有 agent 共用）
    pub fn library(&self) -> PathBuf {
        self.documents.join("library")
    }

    /// ⭐ agent 的家 —— **cwd 在这**，随便搞
    pub fn workspace(&self, agent: &str) -> PathBuf {
        self.documents.join("workspace").join(agent)
    }

    /// Skills 目录（用户自己往里放技能）
    pub fn skills(&self) -> PathBuf {
        self.documents.join("skills")
    }

    // ─────────── 造目录（显式动作）───────────

    /// ⭐ 确保**某个 agent 的家**存在（幂等）—— `~/Documents/legion_home/workspace/<agent>/`
    ///
    /// ## 为什么单独一个入口
    ///
    /// [`Self::ensure_dirs`] 明确**不建 agent 的子目录**（「那些由创建 agent 那个动作负责」）。
    /// 但 `read` / `write` / `bash` 需要一个真实存在的 cwd，否则第一个 `bash` 就报 `no_cwd`。
    ///
    /// ⇒ 这是「创建 agent」那个动作该调的一个幂等补全，不是「算路径」的一部分
    ///   （算路径仍然只有 [`Self::workspace`] 一处）。
    ///
    /// ⚠️ 只建**家**，不建**本体** —— 本体由 `FsProfileStore::create` 负责，
    /// 两者的语义不同（家是干活的地方，本体是命门）。
    pub fn ensure_agent_workspace(&self, agent: &str) -> std::io::Result<PathBuf> {
        let dir = self.workspace(agent);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// 把「这层该有的目录」建出来（幂等）。
    ///
    /// ⚠️ **不建 agent 的子目录** —— 那些由「创建 agent」那个动作负责。
    /// 这里只保证骨架存在（第一次启动时调用一次）。
    ///
    /// ⚠️ 也**不建** `build/`（构建产物目录按需建，省得空着）。
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        for dir in [
            self.data.clone(),
            self.profiles(),
            self.attachments(),
            self.cron(),
            self.logs(),
            self.documents.clone(),
            self.library(),
            self.skills(),
            self.documents.join("workspace"),
        ] {
            std::fs::create_dir_all(&dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> Roots {
        Roots::from_home(Path::new("/home/tester"))
    }

    #[test]
    fn two_trees_from_home() {
        let r = roots();
        assert_eq!(r.data(), Path::new("/home/tester/.legion"));
        assert_eq!(
            r.documents(),
            Path::new("/home/tester/Documents/legion_home")
        );
    }

    #[test]
    fn machine_assets_live_under_data_root() {
        let r = roots();
        assert_eq!(r.legion_db(), Path::new("/home/tester/.legion/legion.db"));
        assert_eq!(r.profiles(), Path::new("/home/tester/.legion/profiles"));
        assert_eq!(
            r.profile("adai"),
            Path::new("/home/tester/.legion/profiles/adai")
        );
        assert_eq!(
            r.build_dir("adai"),
            Path::new("/home/tester/.legion/build/adai")
        );
        assert_eq!(
            r.attachments(),
            Path::new("/home/tester/.legion/attachments")
        );
        assert_eq!(r.cron(), Path::new("/home/tester/.legion/cron"));
        assert_eq!(r.logs(), Path::new("/home/tester/.legion/logs"));
    }

    #[test]
    fn logs_never_live_in_the_synced_documents_tree() {
        // 日志会被写得很勤、可能含路径/token ⇒ 绝不能进 OneDrive 同步目录
        let r = roots();
        assert!(r.logs().starts_with(r.data()));
        assert!(!r.logs().starts_with(r.documents()));
    }

    /// ⚠️⚠️ **用户资产根不能叫 `legion`**（2026-10-26 踩过，用测试钉死）。
    ///
    /// 开发时源码仓库恰好就在 `~/Documents/legion` —— 如果数据目录也叫
    /// `legion`，两者就是**同一个目录** ⇒ `git clean -fdx` / `rm -rf`
    /// 会连用户数据（agent 的家、资料库）一起删。
    ///
    /// ⇒ 判据：**产品的数据目录不要用产品名本身**。
    #[test]
    fn user_assets_dir_must_not_be_named_after_the_product() {
        let r = Roots::from_home(Path::new("/home/tester"));
        let name = r.documents().file_name().unwrap().to_string_lossy();

        assert_ne!(
            name, "legion",
            "⚠️ 数据目录叫 `legion` 会跟源码仓库撞同一个目录 —— \
             开发时 `git clean -fdx` 会连用户数据一起删。改叫 `legion_home`。"
        );
        assert_eq!(name, "legion_home", "数据目录名是约定，别随手改");
    }

    #[test]
    fn user_assets_live_under_documents() {
        let r = roots();
        assert_eq!(
            r.library(),
            Path::new("/home/tester/Documents/legion_home/library")
        );
        assert_eq!(
            r.workspace("adai"),
            Path::new("/home/tester/Documents/legion_home/workspace/adai")
        );
        assert_eq!(
            r.skills(),
            Path::new("/home/tester/Documents/legion_home/skills")
        );
    }

    #[test]
    fn agent_isolation_is_just_a_different_path() {
        // 这层的全部"隔离机制"就是这个：同一个函数，换个名字
        let r = roots();
        assert_ne!(r.workspace("adai"), r.workspace("xiaoyue"));
        assert_ne!(r.profile("adai"), r.profile("xiaoyue"));
        assert!(r.workspace("adai").ends_with("workspace/adai"));
    }

    #[test]
    fn build_and_workspace_are_different_trees() {
        // v5 那条纪律：产出（Documents）vs 中间产物（~/.legion）
        let r = roots();
        assert!(r.workspace("adai").starts_with(r.documents()));
        assert!(r.build_dir("adai").starts_with(r.data()));
        assert_ne!(r.workspace("adai"), r.build_dir("adai"));
    }

    #[test]
    fn paths_are_pure_no_filesystem_touched() {
        // 算路径不该产生任何目录（临时根根本不存在）
        let tmp = std::env::temp_dir().join("legion-paths-purity-nonexistent");
        let r = Roots::new(&tmp, &tmp);
        let _ = r.legion_db();
        let _ = r.workspace("nobody");
        assert!(!tmp.exists(), "算路径不应该创建目录");
    }

    #[test]
    fn ensure_dirs_creates_skeleton_only() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let r = Roots::from_home(home);
        r.ensure_dirs().unwrap();

        assert!(r.data().is_dir());
        assert!(r.profiles().is_dir());
        assert!(r.library().is_dir());
        assert!(r.skills().is_dir());
        assert!(r.documents().join("workspace").is_dir());

        // 不建 agent 的子目录，也不建 build/
        assert!(!r.profile("adai").exists());
        assert!(!r.documents().join("workspace").join("adai").exists());
        assert!(!r.data().join("build").exists());

        // 幂等
        r.ensure_dirs().unwrap();
    }

    #[test]
    fn detect_does_not_panic_without_home() {
        // 不能依赖环境，这里只断言它返回一个非空路径
        let r = Roots::detect();
        assert!(!r.data().as_os_str().is_empty());
    }
}
