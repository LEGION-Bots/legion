//! `ProfileStore` 的文件系统实现 —— **扫目录发现 agent** + **建房间**。
//!
//! ## 布局（煊拍板）
//!
//! ```text
//! ~/.legion/profiles/
//!   ├── adai/          ← 一个目录 = 一个 agent（房间名 = agent 标识）
//!   │   ├── config.toml    （ides-core 的，legion **不解析**，只递路径）
//!   │   ├── legion.toml    （⭐ legion 自己的：昵称 + 个性底色，见下）
//!   │   └── data/          （它的聊天记录 —— D8 说的"日志"）
//!   ├── er/
//!   └── yue/
//! ```
//!
//! **隔离天然成立** —— 文件系统边界就是房间边界。
//!
//! ## ⚠️ 为什么**不解析 `config.toml`**（煊）
//!
//! > **「能发现就算胜利，config.toml 解析它其实没啥意义。」**
//! > 房间名 = agent 名标识，**不需要做另外的配置解析**。
//!
//! 这条仍然成立。但现在多了 `legion.toml` —— 那个**是 legion 自己的**，
//! 里面是昵称和个性底色，不是"内核配置"。
//!
//! ## ⭐ 为什么另起 `legion.toml` 而不塞进 `config.toml`
//!
//! `config.toml` 是 **ides-core 的文件**，legion 只递路径、不解析
//! （`AgentSpec.config: PathBuf` 的注释写着「legion 不读它，只递过去」）。
//! 塞进去就等于 legion 要开始解析别人的文件，两边 schema 一改就崩。
//!
//! ⭐ 判据：**目录还是那个目录（符合「目录就是配置」），但文件归属不混**
//! —— `config.toml` 是它的，`legion.toml` 是我的。

use std::path::{Path, PathBuf};

use crate::domain::{AgentProfile, AvatarSpec, Personality, ProfileError, Voice};
use crate::ports::ProfileStore;

/// legion 自己的 profile 元数据文件名（**不是** ides-core 的 `config.toml`）
const LEGION_TOML: &str = "legion.toml";
/// 回收站目录名（跟 `profiles/` 平级，**不在里面** —— 见 `delete` 的注释）
const TRASH_DIR: &str = "trash";
/// 单个评价标签的字数上限（**码点**）
const CUSTOM_MAX_CHARS: usize = 5;
/// 评价标签的**个数**上限
const TAG_MAX_COUNT: usize = 5;
/// 备注标签的字数上限（**码点**）—— 煊 2026-12-14 定：200 字
const NOTE_MAX_CHARS: usize = 200;

/// 评价标签的校验 —— **`create` 和 `update_tags` 共用这一份**（issue #772）。
///
/// ## ⚠️ 为什么抽成函数，而不是各写一遍
///
/// 两条入口都会写 `tags`：新建时给一组，之后在详情区改。判据必须**完全一致** ——
/// 不然「新建时第 6 个被拒、改的时候却存进去了」这种漂移迟早发生。
/// （本仓的老坑：同一判据两份实现，漂了才有人发现。）
///
/// ⚠️ **按码点算**（`chars().count()`）—— 不是字节、不是 UTF-16 码元。
fn validate_tags(tags: &[String]) -> Result<(), ProfileError> {
    if tags.len() > TAG_MAX_COUNT {
        return Err(ProfileError::TooManyTags {
            got: tags.len(),
            max: TAG_MAX_COUNT,
        });
    }
    for tag in tags {
        if tag.chars().count() > CUSTOM_MAX_CHARS {
            return Err(ProfileError::CustomTooLong(tag.clone()));
        }
        if tag.trim().is_empty() {
            return Err(ProfileError::EmptyTag);
        }
    }
    Ok(())
}

/// Windows 保留名 —— 它们是**非法目录名**，创建会失败或行为诡异。
///
/// ⚠️ 这个黑名单必须在**领域层**（不是只在 UI）：
/// 前端能挡一次，但绕过前端的路径（脚本 / 以后的 CLI）也必须挡住。
const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// 从磁盘上扫 agent 的 `ProfileStore`。
pub struct FsProfileStore {
    root: PathBuf,
}

impl FsProfileStore {
    /// 指定 profiles 根目录（**传进来，不写死** —— 好测、好换）。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 读 `legion.toml`。**文件不存在 ⇒ `None`**（老 profile，不是错误）。
    ///
    /// ⚠️ 但**文件存在却读不出/解析失败 ⇒ 报错**，不能静默当成"没有"。
    /// 「没有设定」和「设定坏了」是两件事，后者要让人看见。
    ///
    /// ## ⚠️ 为什么**不用** `path.exists()` 预检（#1200）
    ///
    /// `exists()` + `read_to_string()` 是**两步两张嘴**：中间有窗口，
    /// 文件在那窗口里被删掉 ⇒ 读的时候 `NotFound` ⇒ 走 `BadConfig` ⇒ **整份名单 Err**。
    /// 那不是「设定坏了」，是「这人正好在被删」。实测这条在 Windows 上占 `list()`
    /// 条目级错误的 **100%**（unix 上 `metadata()` 先炸，所以只占 9.4%）。
    ///
    /// 直接 `match` 读的 `NotFound` 只有一步，**那个窗口在结构上不存在**。
    /// 语义不变：`NotFound` = 没有这个文件 = 老 profile = `None`；
    /// 其余读错（权限 / IO）仍然报 `BadConfig`，不吞。
    fn read_meta(&self, home: &Path) -> Result<Option<LegionMeta>, ProfileError> {
        let path = home.join(LEGION_TOML);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(ProfileError::BadConfig {
                    path: path.clone(),
                    source: e.to_string(),
                })
            }
        };
        let meta: LegionMeta = toml::from_str(&text).map_err(|e| ProfileError::BadConfig {
            path: path.clone(),
            source: e.to_string(),
        })?;
        Ok(Some(meta))
    }

    /// 校验 id。**格式 + 保留名 + 长度**，跟 `contract.ts` 里那条注释是同一套规则。
    fn validate_id(id: &str) -> Result<(), ProfileError> {
        // 只用 ASCII 小写 + 数字 + 下划线：它是目录名，跨平台安全优先
        if id.len() < 2 {
            return Err(ProfileError::InvalidId("至少 2 个字符".into()));
        }
        if id.len() > 24 {
            return Err(ProfileError::InvalidId("最多 24 个字符".into()));
        }
        if !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(ProfileError::InvalidId(
                "只能用小写字母、数字、下划线".into(),
            ));
        }
        if RESERVED.contains(&id) {
            return Err(ProfileError::InvalidId(format!("「{id}」是系统保留名")));
        }
        Ok(())
    }
    /// ⭐ **读 → 只改一个字段 → 原子写回**，然后返回磁盘真相。
    ///
    /// ## 为什么抽成函数（而不是两个 update 各写一遍）
    ///
    /// `legion.toml` 是**整文件覆盖**写的，里面同时装着
    /// `nickname` + `personality` + `avatar`。
    /// 每个 update 都手写一遍「先读、只改一个字段」，**迟早有人漏掉**——
    /// 而漏掉的后果是静默清空别人的人格。
    ///
    /// ⇒ 把「不可能写坏别的字段」这件事**做成结构**，而不是靠每次记得。
    ///
    /// ## 原子写（`temp → rename`）
    ///
    /// 直接写目标文件的话，进程写一半被杀 ⇒ 用户拿到**截断的 toml**
    /// ⇒ 昵称、人格、头像一起没了。这几个都是低频操作，
    /// 但代价是「人格丢失」，不值得省这一步。
    fn write_meta_patched(
        &self,
        home: &Path,
        patch: impl FnOnce(&mut LegionMeta),
    ) -> Result<AgentProfile, ProfileError> {
        // ⚠️ `read_meta` 返回 None = 没有 legion.toml（历史 profile）
        //    ⇒ 用默认值起步，那时别的字段本来就是空的，不算丢
        let mut meta = self.read_meta(home)?.unwrap_or_default();
        patch(&mut meta);

        let path = home.join(LEGION_TOML);
        let text = toml::to_string_pretty(&meta).map_err(|e| ProfileError::BadConfig {
            path: path.clone(),
            source: e.to_string(),
        })?;

        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text.as_bytes()).map_err(ProfileError::Write)?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp); // 失败了别留垃圾
            ProfileError::Write(e)
        })?;

        // ⭐ 返回**重新读出来的**，不是把入参回显 —— 返回值必须代表磁盘真相
        let id = home
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        self.get(id)?
            .ok_or_else(|| ProfileError::NotFound(id.to_string()))
    }

    /// 遍历时读**一个房间**。
    ///
    /// 三态：`Some` = 读到了；`None` = 它不是房间 / 已经不在了；`Err` = **真的**读不了。
    ///
    /// ## ⚠️ 判据是「这个目录最终还在吗」，不是「拿到哪个 `ErrorKind`」（#1200）
    ///
    /// 删一个 agent 时，从删 `legion.toml` 到删目录之间，任何一次 `list()` 都会撞在窗口里。
    /// 那时读失败给的是什么**跨平台不一样**：
    ///
    /// | 平台 | 报的错 | 为什么 |
    /// |---|---|---|
    /// | unix | `NotFound` | `statx(fd, name)` 是真 syscall，条目没了就 ENOENT |
    /// | Windows（删挂起） | `PermissionDenied` | ACCESS_DENIED（原始码 5/32），**和真的 ACL 拒绝从 kind 上分不开** |
    ///
    /// ⇒ 按 kind 分支两条路都错：只跳 `NotFound` 在 Windows 上 **0 降**；
    /// 跳「所有条目级错误」会把真错吞掉 ——「磁盘坏了」和「那人不在了」长得一模一样。
    ///
    /// 所以**出错后复核目录还在不在**：
    ///
    /// - 还在 ⇒ 原样上报（坏 toml / ACL / IO，都该让人看见）
    /// - 不在 ⇒ `Ok(None)`（撞在删除窗口里；它本来就不该在名单里）
    /// - 复核本身失败 ⇒ 原样上报（**不猜**，fail-closed 方向不动）
    fn read_one(&self, path: &Path) -> Result<Option<AgentProfile>, ProfileError> {
        match self.read_one_inner(path) {
            Ok(v) => Ok(v),
            Err(e) => {
                // 出错的是**哪个路径**：
                //   `Entry`     ⇒ 房间目录本身（`metadata` 失败）
                //   `BadConfig` ⇒ 那个 `legion.toml`（读 / 解析失败）
                let culprit = match &e {
                    ProfileError::Entry { path, .. } | ProfileError::BadConfig { path, .. } => path,
                    _ => return Err(e),
                };
                if self.gone(culprit) {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
        }
    }

    /// 复核：`p` **最终**还在不在。只在错误路径上调用。
    ///
    /// ## 为什么复核「出错的那个路径」，而不是总是房间目录
    ///
    /// Windows 的 `remove_dir_all` **不是原子的**：先删里面的文件，最后 `rmdir` 目录。
    /// 在「`legion.toml` 已经被删、房间目录还在」的那一段，**房间目录 stat 是成功的** ——
    /// 只复核房间会判「它还在」，于是照样 Err（实测残余 1.79%，跟不修差不多）。
    ///
    /// ⇒ 复核出错的那个路径：
    /// - `Entry`（`metadata` 失败）⇒ 复核房间
    /// - `BadConfig`（读 / 解析 toml 失败）⇒ 复核那个 toml
    ///
    /// 「读 toml 失败 **且** 复核时它已经不在了」= 刚才它在、现在没了 = **正在被删**。
    /// 不会误伤老 profile：本来没有 `legion.toml` 时 `read_meta` 直接返回 `None`，
    /// 根本走不到这条错误分支。
    ///
    /// ## 为什么要给时间，而不是一次 `stat` 定论
    ///
    /// Windows 删文件 / 删目录有个 `delete-pending` 状态：条目还在、但已不可访问，
    /// 这时 `symlink_metadata` 给的是 `ACCESS_DENIED`（os error 5）—— **和真的 ACL 拒绝
    /// 同一个 `ErrorKind`**。一次 stat 定论的话这两种情况只能二选一：
    /// 要么把真错吞掉，要么白改。
    ///
    /// 区别在**时间**上：pending 是瞬时的（删完就 `NotFound`），ACL 拒绝等多久都一样。
    /// ⇒ 给一个小窗口（3 次 × 2ms），用「等完之后看到什么」来分，而不是按 kind 猜：
    ///
    /// | 情况 | 三次复核看到 | 判定 |
    /// |---|---|---|
    /// | 还在 | 第一次就 `Ok` | **在** ⇒ 原样上报 |
    /// | 真 ACL 拒绝 | 三次都 `ACCESS_DENIED` | **在** ⇒ 原样上报（不吞） |
    /// | 正在被删 | 某次变 `NotFound` | **不在** ⇒ 跳过 |
    /// | 三次都说不清 | 既不是 `Ok` 也不是 `NotFound` | **在** ⇒ 原样上报（不猜） |
    ///
    /// 窗口只有几毫秒、且只落在「本来就要报错」的那几次上 —— 正常路径零成本。
    fn gone(&self, p: &Path) -> bool {
        const TRIES: usize = 3;
        const PAUSE: std::time::Duration = std::time::Duration::from_millis(2);

        for attempt in 0..TRIES {
            match std::fs::symlink_metadata(p) {
                // 看得到 ⇒ 还在
                Ok(_) => return false,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
                // 说不清（删挂起最常见的 `PermissionDenied`）⇒ 给它落地的时间再看
                Err(_) if attempt + 1 < TRIES => std::thread::sleep(PAUSE),
                // 三次都说不清 ⇒ 不敢判「不在」，往 Err 倒（fail-closed）
                Err(_) => return false,
            }
        }
        false
    }

    /// [`Self::read_one`] 的本体。**错误在这里原样冒出去**，复核在外层做 ——
    /// 这样「复核」只有一处，不会三条路径各写一遍。
    fn read_one_inner(&self, path: &Path) -> Result<Option<AgentProfile>, ProfileError> {
        // 只认**目录** —— 一个目录 = 一个房间。
        // ⚠️ 用 path 查、**不用** `DirEntry::metadata()`：后者在 Windows 上吃
        //    `FindNextFileW` 的缓存、**不发 syscall**，删掉的目录它照样说是目录。
        //    本单的判据要看见「没了」，所以在 Windows 上必须走一次真的 stat。
        let dir_meta = std::fs::metadata(path).map_err(|e| ProfileError::Entry {
            path: path.to_path_buf(),
            source: e,
        })?;
        if !dir_meta.is_dir() {
            return Ok(None);
        }

        // 目录名 = agent 标识（**不解析 config.toml**）
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return Ok(None); // 名字不是合法 UTF-8，跳过（不崩）
        };
        // 跳过隐藏目录（.DS_Store 这类不会进，但 `.git` 之类要防）
        if name.starts_with('.') {
            return Ok(None);
        }

        // ⭐ 昵称 / 个性来自 legion.toml（**没有这个文件就是老 profile**）
        let meta = self.read_meta(path)?;
        let nickname = meta.as_ref().and_then(|m| m.nickname.clone());
        // ⚠️ avatar / model 要在 personality 之前取 —— `meta` 下一行就被 move 掉了
        let avatar = meta.as_ref().and_then(|m| m.avatar.clone());
        let model = meta.as_ref().and_then(|m| m.model.clone());
        // ⚠️ provider / effort 也要在 `meta` 被 move 掉之前取（同上一行的理由）
        let provider = meta.as_ref().and_then(|m| m.provider.clone());
        let effort = meta.as_ref().and_then(|m| m.effort);
        // ⚠️ 同理 —— voice 也必须在 `meta` 被 move 之前取（#1510）
        let voice = meta.as_ref().and_then(|m| m.voice);
        // ⚠️ 同理 —— note 必须在 `meta` 被 move 之前取
        let note = meta.as_ref().and_then(|m| m.note.clone());
        // ⚠️ 同理 —— 必须在 `meta` 被 move 之前
        let git_email = meta.as_ref().and_then(|m| m.git_email.clone());
        // ⚠️ 同理 —— #848 的两个字段也必须在 `meta` 被 move 之前取
        let git_username = meta.as_ref().and_then(|m| m.git_username.clone());
        let git_remote_base = meta.as_ref().and_then(|m| m.git_remote_base.clone());
        // ⭐ 软删除（#1523）：盘上没这个键 = 在编（默认 true）；显式 false = 已移除。
        let enabled = meta.as_ref().and_then(|m| m.enabled).unwrap_or(true);
        let personality = meta.and_then(|m| m.personality);

        // ⭐ 入职日期 = 目录创建时间（**不写进 legion.toml** —— 一个事实只存一处）
        let joined = created_date(path);

        Ok(Some(AgentProfile {
            id: name.to_string(),
            // 显示名：有昵称用昵称，没有退化成 id
            name: nickname.clone().unwrap_or_else(|| name.to_string()),
            home: path.to_path_buf(),
            joined,
            nickname,
            personality,
            avatar,
            model,
            provider,
            effort,
            voice,
            note,
            git_email,
            git_username,
            git_remote_base,
            enabled,
        }))
    }
}

/// `legion.toml` 的形状。
///
/// ⚠️ 字段名跟前端 `Personality` 一致（`expressiveness` / `thinking` / …），
/// 免得两边各叫一套、改的时候漏一处。
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct LegionMeta {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    personality: Option<Personality>,
    /// 头像（`open-bot-avatar` 的定义）—— **纯显示层**，可改。
    ///
    /// ⭐ 跟 `nickname` 归一类，不跟 `personality` 归一类：
    /// 人格是「出生时设定、创建后不可改」，头像只是外观，随时可以换。
    ///
    /// ⚠️ `None` = **没设过头像**（老 profile 全都没有）⇒ UI 退回首字母。
    /// 不要回填一个默认头像 —— 那等于平台替它决定「你长什么样」。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    avatar: Option<AvatarSpec>,
    /// ⭐ **它用哪个模型** —— **真模型名**（`auto/deepseek-flash`），不是逻辑名。
    ///
    /// ## ⚠️ 这里以前写的是「逻辑名」（#641 改正）
    ///
    /// 那句话跟 `domain/mod.rs` 里 `AgentProfile.model` 的注释**互相矛盾**，
    /// 而矛盾本身就是 bug 的一部分：`AgentSpec::route_name()` 信了「逻辑名」
    /// 那句话，把这个值当成逻辑名去查表（表 key 是 agent id）⇒ 永远查不到
    /// ⇒ 配了 model 的 agent 三样配置全失效。
    ///
    /// 逻辑名恒等于 **agent id**，由 `AgentSpec::route_name()` 算，**不存**。
    ///
    /// ⚠️ 这是第一层（用户偏好，agent 能读）。**凭据在第二层**
    /// （`~/.legion/secrets` 那侧，agent 碰不到）—— 混成一张表就是
    /// 把 key 塞进 agent 能读的文件。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    model: Option<String>,
    /// ⭐ **那个模型属于哪个 provider**（#487）。
    ///
    /// ⚠️ 跟 `model` 一样只存**引用**（provider 的 id），不存凭据 ——
    /// base_url / api_key 在 `providers.toml` + `secrets/` 那侧，agent 碰不到。
    ///
    /// ⚠️ `None` = **用平台默认 provider**（跟 `model: None` 同理，不编默认值）。
    /// 老 `legion.toml` 里没有这个键 ⇒ 反序列化成 `None` ⇒ 行为不变。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    provider: Option<String>,
    /// ⭐ **思考强度**（#612）—— 跟 `model` / `provider` 同属「用户偏好」那一层。
    ///
    /// ⚠️ 它**不是凭据**，所以住这里（agent 能读）而不是 `secrets/`。
    ///
    /// ⚠️ `None` = 用平台默认（= 不传 `reasoning_effort`，让上游用它的默认档）。
    /// 老 `legion.toml` 没有这个键 ⇒ `None` ⇒ 行为完全不变。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    effort: Option<crate::local_server::model_routes::ModelEffort>,
    /// ⭐ **音色偏好**（#1510）—— 同 `AgentProfile.voice`，缺格 `None`。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    voice: Option<Voice>,
    /// ⭐ **备注标签**（2026-12-14）—— 同 `AgentProfile.note`，纯展示、不进上下文。
    ///
    /// ⚠️ 老 `legion.toml` 没有这个键 ⇒ `None` ⇒ UI 不显示备注，行为不变。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    note: Option<String>,
    /// ⭐ **git 提交签名用的邮箱**（见 [`AgentProfile::git_email`]）。
    ///
    /// ⚠️ 它必须是 **Gitea 账号上已验证**（`email_address.is_activated=1`）
    /// 的那个地址 —— 写个「看起来像邮箱」的东西不会报错，但那条提交在网页上
    /// 会静默显示为**未关联**。
    ///
    /// ⚠️ **不要**把它当传呼地址用。传呼（`legion-mail` / #817，目前在分支
    /// `feat/817-mail-skeleton` 上）用的
    /// `<agent>@legion.local` 是进程内路由，两件事不该互相污染。
    ///
    /// ⚠️ 本文件里 `update_*` 全部是「`read_meta` → 改字段 → 整文件覆盖写」
    /// （同 `nickname` / `personality` / `avatar` 那三处反复警告的坑）。
    /// 只要守住那个模式，这个字段就不会被别人的 update 静默清掉。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    git_email: Option<String>,
    /// ⭐ **凭据库里的用户名**（#848）—— 见 [`AgentProfile::git_username`]。
    ///
    /// ⚠️ 不是 Gitea 登录名。填错的后果是**静默借人**（查不到就回落），
    /// 运行时的警告文案里也是这么说的，两处不要漂。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    git_username: Option<String>,
    /// ⭐ **凭据匹配用的 URL 基**（#848）—— 见 [`AgentProfile::git_remote_base`]。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    git_remote_base: Option<String>,
    /// ⭐ **是否在编**（软删除 / #1523）。
    ///
    /// 只有「禁用」时才写盘（`Some(false)`）；`None` = 正常在编 —— 于是在编
    /// profile 的 `legion.toml` 一个字都不多写，老 profile 也不用迁移。
    /// 恢复 = 把这个键清回 `None`（不是写 `Some(true)`），toml 回到原样。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    enabled: Option<bool>,
}

impl ProfileStore for FsProfileStore {
    fn list(&self) -> Result<Vec<AgentProfile>, ProfileError> {
        // 根目录还不存在 = 一个人都没有 ⇒ 空列表（**不是错误**）
        if !self.root.exists() {
            return Ok(Vec::new());
        }

        let entries = std::fs::read_dir(&self.root).map_err(ProfileError::Root)?;
        let mut out = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|e| ProfileError::Entry {
                path: self.root.clone(),
                source: e,
            })?;
            // ⚠️ 上面这一处（`readdir` 迭代器本身）**不参与下面的「条目消失」复核**：
            //    它失败是「读目录这个动作」坏了（EIO / EMFILE / 权限），
            //    不是「某个条目没了」。弄混会把真正的磁盘故障也吞掉。
            if let Some(profile) = self.read_one(&entry.path())? {
                // ⭐ 软删除（#1523）：已移除的 agent 从「在编名单」隐身。
                //    目录和记忆仍在盘上，只是不进任何面向用户/预热/工具的列表。
                if profile.enabled {
                    out.push(profile);
                }
            }
        }

        // 稳定排序：列表顺序不该随文件系统而变（否则 UI 会莫名跳动，测试也不稳）
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn list_disabled(&self) -> Result<Vec<AgentProfile>, ProfileError> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let entries = std::fs::read_dir(&self.root).map_err(ProfileError::Root)?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| ProfileError::Entry {
                path: self.root.clone(),
                source: e,
            })?;
            if let Some(profile) = self.read_one(&entry.path())? {
                if !profile.enabled {
                    out.push(profile);
                }
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn set_enabled(&self, id: &str, enabled: bool) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;
        let home = self.root.join(id);
        if !home.is_dir() {
            return Err(ProfileError::NotFound(id.to_string()));
        }
        // false ⇒ 写 Some(false)（禁用落盘）；true ⇒ 写 None（清键，toml 回原样）。
        let on_disk = if enabled { None } else { Some(false) };
        self.write_meta_patched(&home, |m| m.enabled = on_disk)
    }

    /// 覆写 trait 默认实现：默认走 `list()`，但 `list()` 会过滤已移除的 agent，
    /// 那样 `set_enabled(false)` 后 `write_meta_patched` 末尾的 `get()` 会把
    /// 刚写好的 profile 当成 `NotFound`，恢复入口也按 id 读不到它。
    /// 这里直接按目录读，不看 enabled —— 「取某一个」本就该能取到已移除的。
    fn get(&self, id: &str) -> Result<Option<AgentProfile>, ProfileError> {
        if !self.root.exists() {
            return Ok(None);
        }
        let path = self.root.join(id);
        self.read_one(&path)
    }

    fn create(
        &self,
        id: &str,
        nickname: &str,
        personality: Option<Personality>,
        model: Option<String>,
        provider: Option<String>,
        effort: Option<crate::local_server::model_routes::ModelEffort>,
    ) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        // ⚠️ **昵称必填**（2026-10-25 煊定）：工牌和左栏头像都取它。
        //    没有昵称，左栏一排 id 根本看不出谁是谁。
        if nickname.trim().is_empty() {
            return Err(ProfileError::NicknameRequired);
        }

        // 评价标签：跟 `update_tags` **同一份判据**（见 `validate_tags`）。
        //
        // ⚠️ 前端也挡，但**后端是最后一道** —— 绕过界面的路径也得挡住。
        if let Some(p) = &personality {
            validate_tags(&p.tags)?;
        }

        let home = self.root.join(id);

        // ⚠️ **已存在就拒**，绝不覆盖 —— 覆盖等于毁掉别人的记忆
        if home.exists() {
            return Err(ProfileError::AlreadyExists(id.to_string()));
        }

        // 根目录可能还不存在（第一次创建）
        std::fs::create_dir_all(&self.root).map_err(ProfileError::Write)?;
        std::fs::create_dir(&home).map_err(ProfileError::Write)?;

        // 写 legion.toml。
        // ⚠️ `personality` 一个都没设 ⇒ **不写这一段**（空对象 ≠ 没设定）
        let personality = personality.filter(|p| !p.is_empty());
        let meta = LegionMeta {
            nickname: Some(nickname.trim().to_string()),
            personality,
            // ⭐ 新建时不设头像 —— 头像走 `update_avatar`，且**不编默认值**
            avatar: None,
            // ⭐⭐ **模型由调用方给**（#649）—— 建的时候就把默认落盘，
            //    不再留 `None` 让 router 在运行期兜底。
            //
            // ⚠️ 旧的注释写的是「不编默认模型 —— 那是平台替它决定用什么」，
            //    那句话对 `avatar` 成立（缺了不碍事），对 `model` 不成立
            //    （缺了发不出消息）。两者不同类。
            //
            // ⚠️ 存储层**不判断该填什么** —— 跟 `update_model` 同一个分工：
            //    「哪个模型是默认」要知道平台在卖什么（网络 + 登录态），
            //    那是 IPC 层的事。这里给 `None` 说明调用方也没得给，
            //    那就如实留空（`update_model` 之后还能补）。
            model,
            provider,
            effort,
            // ⭐ 新建时不设音色 —— 跟 `avatar` 同类（随时可改的外观），
            //    事后在工牌上用男女 Toggle 设；**不编默认**（缺格消费层回落女声）。
            voice: None,
            // ⭐ 新建时不设备注 —— 用户事后在伙伴详情里填；**不编默认**。
            note: None,
            // ⭐ 新建时不设 git 签名邮箱 —— 它必须对应一个**外部系统里已存在的
            //    事实**（Gitea 账号上 `is_activated=1` 那行），
            //    建 profile 的那一刻没有这个事实。
            //
            // ⚠️ 不编默认值（比如 `{id}@legion.local`）—— 那个地址在 Gitea
            //    上没人认领，会把「没配」伪装成「配了」。
            //    要用就事后写进 `legion.toml`。
            git_email: None,
            // ⭐ 同理：#848 这两个也是**外部系统里的事实**
            //    （凭据库里那条记录的用户名 / 改写后的 gitea 地址），
            //    建 profile 时不存在。
            //    ⚠️ 不编默认值 —— 编出来的用户名会静默借走别人的凭据。
            git_username: None,
            git_remote_base: None,
            // ⭐ 新建 = 在编 ⇒ enabled 不写键（`None`），toml 里一个字不多。
            enabled: None,
        };

        // 昵称必填 ⇒ 这个文件**一定写**（老 profile 没有它是历史包袱，新建的一律有）
        if meta.nickname.is_some() || meta.personality.is_some() {
            let text = toml::to_string_pretty(&meta).map_err(|e| ProfileError::BadConfig {
                path: home.join(LEGION_TOML),
                source: e.to_string(),
            })?;
            std::fs::write(home.join(LEGION_TOML), text).map_err(ProfileError::Write)?;
        }

        // ⭐ 返回**重新读出来的**，不是把入参回显 —— 返回值必须代表磁盘真相
        self.get(id)?
            .ok_or_else(|| ProfileError::AlreadyExists(id.to_string()))
    }

    fn update_nickname(&self, id: &str, nickname: &str) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        // 跟 `create` 同一条规矩：昵称必填（工牌和左栏头像都取它）
        if nickname.trim().is_empty() {
            return Err(ProfileError::NicknameRequired);
        }

        let home = self.root.join(id);
        if !home.exists() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        /*
         * ⚠️⚠️ **必须先把原来的 meta 读出来，只替换 nickname**。
         *
         * `legion.toml` 里同时装着 `nickname` 和 `personality`，而写是**整文件覆盖**。
         * 如果这里图省事 `LegionMeta { nickname: Some(新), personality: None }`，
         * 就把这个人的人格**清空了** —— 而且是静默的：
         * 用户只是想改个名，结果它变了一个人。
         *
         * `read_meta` 返回 `None` = 没有 legion.toml（历史 profile）⇒ 用默认值起步，
         * 那时 personality 本来就是空的，不算丢。
         */
        let nickname = nickname.trim().to_string();
        self.write_meta_patched(&home, move |m| m.nickname = Some(nickname))
    }

    fn update_avatar(
        &self,
        id: &str,
        avatar: Option<AvatarSpec>,
    ) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        let home = self.root.join(id);
        if !home.exists() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        /*
         * ⚠️⚠️ 跟 `update_nickname` **完全同一个坑**，别图省事。
         *
         * `legion.toml` 是一次**整文件覆盖**写的，里面同时装着
         * `nickname` + `personality` + `avatar`。
         * 如果这里写成 `LegionMeta { avatar: 新的, ..Default::default() }`，
         * 就把**昵称和人格一起清空**了 —— 而且是静默的：
         * 用户只是换了个头像，结果它连名字和性格都没了。
         *
         * ⇒ 先读、只改一个字段、原子写。这条规矩两个 update 共用
         *   （抽成 `write_meta_patched`，见下）。
         */
        self.write_meta_patched(&home, |m| m.avatar = avatar)
    }

    /// ⭐ **改音色偏好**（#1510）—— 可改的外观，同上 `update_avatar`。
    ///
    /// ## 形状（同 `update_avatar`）
    ///
    /// 不含逻辑：走 `write_meta_patched`（读 → 只改 `voice` → 原子写回），
    /// 所以**不会弄丢 nickname / personality / avatar / model / …**。
    /// 那个「整文件覆盖会静默清空别的字段」的坑在 `write_meta_patched` 里一次性堵死。
    ///
    /// ⚠️ 传 `None` = **清除偏好**（回到没设过，消费层回落女声），不是「没改」。
    /// 工牌 Toggle 只有男女两态、没有「清除」按钮，所以 UI 侧只会传 `Some`；
    /// `None` 这一格是给脚本 / 未来用途留的，语义跟 `update_avatar(None)` 一致。
    fn update_voice(&self, id: &str, voice: Option<Voice>) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        let home = self.root.join(id);
        if !home.exists() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        self.write_meta_patched(&home, |m| m.voice = voice)
    }

    /// ⭐ **改备注标签**（2026-12-14）—— 纯展示，不进 system prompt。
    ///
    /// ## 形状（同 `update_voice`）
    ///
    /// 走 `write_meta_patched`（读 → 只换 note → 原子写回），不会弄丢其它字段。
    /// 字数按**码点**算，超 200 ⇒ `NoteTooLong`。空串 / 全空格 ⇒ `None`（清除），
    /// 前后空格去掉（`trim`）—— 跟昵称同一套「不留空串占位」的判据。
    fn update_note(&self, id: &str, note: Option<String>) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        let cleaned = note.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(s) = &cleaned {
            let got = s.chars().count();
            if got > NOTE_MAX_CHARS {
                return Err(ProfileError::NoteTooLong {
                    got,
                    max: NOTE_MAX_CHARS,
                });
            }
        }

        let home = self.root.join(id);
        if !home.exists() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        self.write_meta_patched(&home, |m| m.note = cleaned)
    }

    fn update_tags(&self, id: &str, tags: Vec<String>) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        // 跟 `create` 同一份判据（`validate_tags`）—— 别在两边各写一遍。
        validate_tags(&tags)?;

        let home = self.root.join(id);
        if !home.exists() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        /*
         * ⚠️⚠️ 这个比 `update_nickname` 多一层坑：`tags` 是 `Personality` 的字段，
         * 跟四轴**同一个结构体**。
         *
         * 所以不能写成
         * `LegionMeta { personality: Some(Personality { tags, ..Default::default() }) }`
         * —— 那会把表达量/思维/姿态/情绪**一起清空**，而且是静默的：
         * 用户只想改个评价，结果它的性格没了。
         *
         * 正确形状：
         *   ① 取出原来的 Personality（没有就 default，老 profile 就是这种情况）
         *   ② 只换 tags，四轴原样不动
         *   ③ ⭐ **改完如果整个 Personality 空了（四轴本来也没设、tags 也被清空），
         *      写回 `None`** —— 不能留一个空的 `[personality]` 段。
         *      这跟 `create` 里 `filter(|p| !p.is_empty())` 是**同一条不变量**：
         *      「一个都没设」在磁盘上的表示是「没有这一段」，不是「有一个空段」。
         */
        self.write_meta_patched(&home, move |m| {
            let mut p = m.personality.take().unwrap_or_default();
            p.tags = tags;
            m.personality = if p.is_empty() { None } else { Some(p) };
        })
    }

    fn update_model(
        &self,
        id: &str,
        model: Option<String>,
        provider: Option<String>,
        effort: Option<crate::local_server::model_routes::ModelEffort>,
    ) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        let home = self.root.join(id);
        if !home.exists() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        /*
         * ⚠️⚠️ 跟 `update_nickname` / `update_avatar` **完全同一个坑**。
         *
         * `legion.toml` 一次整文件覆盖写，里面同时装着 nickname / personality /
         * avatar / model / provider / effort。图省事 `LegionMeta { model: .., ..Default::default() }`
         * 会把**昵称、人格、头像一起清空** —— 而且是静默的：
         * 用户只是换了个模型，结果它名字和性格都没了。
         *
         * ⇒ 先读、只改这三个字段、原子写。
         */
        self.write_meta_patched(&home, |m| {
            // ⚠️ 三个一起写，不留中间态（见 trait 里那段「为什么一次写」）。
            m.model = model;
            m.provider = provider;
            m.effort = effort;
        })
    }

    /// 让一个 agent 离开 —— **移进回收站，不是 `rm -rf`**。
    ///
    /// ## ⚠️ 为什么必须是 move 不是 rm
    ///
    /// 这个目录里有 `memory.redb` —— **它的记忆 = 它的人格**。删了不可重建
    /// （重聊一遍补不回：记忆是「犯错被纠正后才长出的判据」，不是可补的存量）。
    ///
    /// 项目里已有先例：todo 的删除是软删除（`deleted_at`，可 restore）。
    /// 这里用**同一个思路**，只是载体从数据库行变成了文件系统：
    ///
    /// ```text
    /// <root>/<id>/  →  <root>/../trash/profiles/<id>-<YYYYMMDD-HHMMSS>/
    /// ```
    ///
    /// ## ⭐ 为什么回收站放在 `profiles/` **外面**
    ///
    /// `list()` 是「扫子目录 = 一个人」。回收站要是放在 `profiles/` 里面，
    /// 被删的人会**继续出现在列表里**（或者得在每个读的地方都记得过滤 `trash`）。
    ///
    /// ⇒ 放外面，**结构上就扫不到**。这比「记得过滤」可靠。
    fn delete(&self, id: &str) -> Result<PathBuf, ProfileError> {
        let home = self.root.join(id);

        // 不存在 ⇒ 报错（不是静默成功 —— 「删了个不存在的」和「删成功了」要分得开）
        if !home.is_dir() {
            return Err(ProfileError::NotFound(id.to_string()));
        }

        // 回收站 = 跟 profiles 平级的 trash/profiles/
        let trash_root = self
            .root
            .parent()
            .map(|p| p.join(TRASH_DIR))
            .unwrap_or_else(|| self.root.join(TRASH_DIR));
        let trash_dir = trash_root.join("profiles");
        std::fs::create_dir_all(&trash_dir).map_err(ProfileError::Write)?;

        // 落点名带时间戳。
        //
        // ⚠️ **秒级不够**：同一个人在同一秒内被删两次（测试里就是这样）会撞路径
        //    ⇒ 第二次 rename 会把第一次挤出回收站（或直接失败）。
        //    用**毫秒**，并且**撞了就加序号**（时间源精度不保证，不能赌）。
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut dest = trash_dir.join(format!("{id}-{stamp}"));
        let mut seq = 1;
        while dest.exists() {
            dest = trash_dir.join(format!("{id}-{stamp}-{seq}"));
            seq += 1;
            // 保险：极端情况下别死循环
            if seq > 1000 {
                return Err(ProfileError::Write(std::io::Error::other(
                    "回收站里同名落点太多，放弃",
                )));
            }
        }

        // ⚠️ 用 `rename`（同一文件系统内是原子操作）。
        //    跨设备会失败 —— 那时才退化成「拷贝 + 删」，但 legions 的 profiles
        //    和 trash 都在同一个家目录下，正常不会跨设备。
        std::fs::rename(&home, &dest).map_err(ProfileError::Write)?;

        Ok(dest)
    }
}

/// 目录的创建时间 → `YYYY-MM-DD`（工牌上那一行「加入」）。
///
/// ⚠️ **拿不到就返回 `None`**，不要编「今天」—— 那是编数据。
/// （某些文件系统不记 birth time；也有平台限制。）
fn created_date(path: &Path) -> Option<String> {
    let created = std::fs::metadata(path).ok()?.created().ok()?;
    let secs = created
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some(unix_to_ymd(secs))
}

/// Unix 秒 → `YYYY-MM-DD`（**本地时区**的日历日）。
///
/// ⚠️ 2026-12-24（#1767）：原来按 UTC 除 86400 取日期 —— 本地 00:00–08:00 之间
/// 创建的伙伴目录，工牌上那行「加入」会显示成前一天。现在按本地偏移算
/// （偏移**按那个时刻**从 `chrono::Local` 取，不拿「现在」的顶 —— DST 区不同季节不一样）。
fn unix_to_ymd(secs: u64) -> String {
    use chrono::TimeZone;
    let offset = chrono::Local
        .timestamp_opt(secs as i64, 0)
        .single()
        .map(|dt| dt.offset().local_minus_utc())
        .unwrap_or(0);
    unix_to_ymd_with_offset(secs, offset)
}

/// 纯函数（偏移当参数传）—— 单测注入固定偏移验凌晨边界，不依赖跑测机器的时区。
///
/// 日期算法复用 [`crate::logging::civil_from_days`]（同一份算法只留一处）。
fn unix_to_ymd_with_offset(secs: u64, offset_secs: i32) -> String {
    let days = (secs as i64 + offset_secs as i64).div_euclid(86_400);
    let (y, m, d) = crate::logging::civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AvatarEyes, Expressiveness, Thinking};

    fn store() -> (tempfile::TempDir, FsProfileStore) {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = FsProfileStore::new(dir.path().join("profiles"));
        (dir, s)
    }

    #[test]
    fn create_then_list_roundtrip() {
        let (_d, s) = store();
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            tags: vec!["较真".into(), "记性好".into()],
            ..Default::default()
        };
        let created = s
            .create("adai", "阿呆", Some(p), None, None, None)
            .expect("create 应该成功");

        assert_eq!(created.id, "adai");
        assert_eq!(created.nickname.as_deref(), Some("阿呆"));
        assert_eq!(created.name, "阿呆"); // 显示名 = 昵称

        // 真的落盘了 —— 重新 list 读得出来
        let all = s.list().expect("list");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "adai");
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆"));
        assert_eq!(
            all[0].personality.as_ref().map(|p| p.tags.clone()),
            Some(vec!["较真".to_string(), "记性好".to_string()]),
            "多个评价标签必须**全部**存下来（原来是单值 custom，其余会丢）"
        );
    }

    #[test]
    fn create_without_personality_writes_no_section() {
        let (_d, s) = store();
        // 一个都不设 ⇒ 语义上是"没设定"，不是"设了一组空的"
        let p = Personality::default();
        let created = s
            .create("bare", "小裸", Some(p), None, None, None)
            .expect("create");
        assert!(
            created.personality.is_none(),
            "空 personality 必须存成 None"
        );
        // ⚠️ 昵称**必填**（2026-10-25），所以这里有值；要验的是**个性**没被写
        assert_eq!(created.nickname.as_deref(), Some("小裸"));
    }

    // ══════════ 昵称必填（2026-10-25 煊定）══════════

    // ══════════════════════════════════════════════════════════
    //  改昵称（#360 后续）
    // ══════════════════════════════════════════════════════════

    // ── 模型 / provider / effort（#612）─────────────────────

    /// ⭐ 三个字段存得下、读得回。
    #[test]
    fn update_model_三个字段都存得下() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let after = s
            .update_model(
                "adai",
                Some("deepseek-flash".into()),
                Some("dgc".into()),
                Some(crate::local_server::model_routes::ModelEffort::High),
            )
            .expect("应该成功");

        assert_eq!(after.model.as_deref(), Some("deepseek-flash"));
        assert_eq!(after.provider.as_deref(), Some("dgc"));
        assert_eq!(
            after.effort,
            Some(crate::local_server::model_routes::ModelEffort::High)
        );

        // ⚠️ 重新列一遍也要是新的（不是只改了返回值）
        let all = s.list().unwrap();
        assert_eq!(all[0].model.as_deref(), Some("deepseek-flash"));
        assert_eq!(
            all[0].effort,
            Some(crate::local_server::model_routes::ModelEffort::High)
        );
    }

    /// ⚠️ **这是这个功能最危险的 bug**：改模型要重写整个 `legion.toml`，
    /// 如果拿默认值重建对象，昵称 / 人格 / 头像就被静默清空了。
    /// 用户只是换了个模型，结果它连名字和性格都没了。
    #[test]
    fn update_model_不能弄丢昵称人格头像() {
        let (_d, s) = store();
        // ⚠️ 必须是**非空**人格 —— `create` 会过滤掉空人格
        //    （`personality.filter(|p| !p.is_empty())`，空对象 ≠ 没设定）。
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            tags: vec!["较真".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p.clone()), None, None, None)
            .unwrap();
        s.update_avatar(
            "adai",
            Some(crate::domain::AvatarSpec {
                id: "bot-1".into(),
                path: "M 0 0 L 100 0 L 100 100 L 0 100 Z".into(),
                eyes: crate::domain::AvatarEyes {
                    x: 50.0,
                    y: 46.0,
                    spacing: 15.0,
                    scale: 1.0,
                },
                color: None,
            }),
        )
        .unwrap();

        s.update_model("adai", Some("m".into()), None, None)
            .expect("应该成功");

        let after = s.get("adai").unwrap().unwrap();
        assert_eq!(after.nickname.as_deref(), Some("阿呆"), "昵称不能丢");
        assert_eq!(after.personality, Some(p), "人格不能丢");
        assert!(after.avatar.is_some(), "头像不能丢");
    }

    /// ⭐ **git 身份三字段能从 `legion.toml` 读出来，且被任何一次 `update_*` 改文件时保住**。
    ///
    /// （`git_email` / `git_username` / `git_remote_base` —— 后两个是 #848 加的。）
    ///
    /// ## 为什么这一条比它看起来重要
    ///
    /// `legion.toml` 是**整文件覆盖写**（见 `write_meta_patched` 那段警告）。
    /// 新加一个字段而有人在某条 update 里用 `..Default::default()` 重建对象，
    /// 那个字段就**静默消失** —— 用户只是改了个名字，提交就全部回落成
    /// `@legion.local`（Gitea 上 = 未关联），**没有任何报错**。
    ///
    /// #848 之后更重：`git_username` 丢了 ⇒ 凭据注入回落成假名 ⇒
    /// **push 直接红**（至少是可见的）；而 `git_remote_base` 丢了 ⇒
    /// 拼不出 host 段 ⇒ **静默借人**（不可见）。后者才是最坏的。
    ///
    /// ⚠️ 另一个方向的坑（本仓现在没能力防）：**旧版 legion** 读这个文件时
    /// 不认识新键，反序列化丢掉、下次写回就真没了。
    /// ⇒ 上线顺序必须是「代码进 main → 打新包 → 才写 toml」。
    #[test]
    fn git_身份字段能被任意_update_保住() {
        let (_d, s) = store();
        s.create("pax", "PAXC", None, None, None, None).unwrap();

        // 模拟用户手写进 legion.toml（写入靠手写 / 将来的 UI）
        let home = s.root().join("pax");
        std::fs::write(
            home.join(LEGION_TOML),
            "nickname = \"PAXC\"\n\
             git_email = \"tckm_paxc@tachikoma-homebase.tailb3b369.ts.net\"\n\
             git_username = \"tckm.paxc\"\n\
             git_remote_base = \"http://192.168.0.16:3000\"\n",
        )
        .unwrap();

        // ① 读得出来
        let before = s.get("pax").unwrap().unwrap();
        assert_eq!(
            before.git_email.as_deref(),
            Some("tckm_paxc@tachikoma-homebase.tailb3b369.ts.net"),
            "legion.toml 里写了 git_email，list/get 就该拿到"
        );
        assert_eq!(before.git_username.as_deref(), Some("tckm.paxc"));
        assert_eq!(
            before.git_remote_base.as_deref(),
            Some("http://192.168.0.16:3000")
        );

        // ② 改别的字段不能把它们弄丢
        s.update_model("pax", Some("auto/x".into()), None, None)
            .unwrap();
        s.update_nickname("pax", "PAX-C").unwrap();

        let after = s.get("pax").unwrap().unwrap();
        assert_eq!(
            after.git_email.as_deref(),
            Some("tckm_paxc@tachikoma-homebase.tailb3b369.ts.net"),
            "⚠️ update_model / update_nickname 把 git_email 静默抹掉了 —— \
             那会让后续所有提交回落成 @legion.local（Gitea 未关联，无报错）"
        );
        assert_eq!(
            after.git_username.as_deref(),
            Some("tckm.paxc"),
            "⚠️ update_* 把 git_username 抹掉了 —— 之后这个 agent 的 push 会全部变红"
        );
        assert_eq!(
            after.git_remote_base.as_deref(),
            Some("http://192.168.0.16:3000"),
            "⚠️ update_* 把 git_remote_base 抹掉了 —— 拼不出 host 段 ⇒ **静默借人凭据**"
        );
        assert_eq!(after.nickname.as_deref(), Some("PAX-C"), "昵称该改成功");
    }

    /// ⚠️ **没写就是没写，不许从 id 编一个。**
    ///
    /// `None` 的含义是「这个 agent 没配过」 ⇒ `bash` 回落老行为。
    /// 若这里回填一个「看起来对」的域名，等于平台替 agent 编外部身份。
    #[test]
    fn 没写_git_email_就是_none() {
        let (_d, s) = store();
        s.create("t2", "T2", None, None, None, None).unwrap();
        assert_eq!(s.get("t2").unwrap().unwrap().git_email, None);
    }

    /// `None` = **回到平台默认**，不是「设成一个叫 None 的值」。
    #[test]
    fn update_model_传_none_是清除不是没改() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_model(
            "adai",
            Some("m".into()),
            Some("p".into()),
            Some(crate::local_server::model_routes::ModelEffort::Low),
        )
        .unwrap();

        let after = s.update_model("adai", None, None, None).expect("应该成功");
        assert_eq!(after.model, None);
        assert_eq!(after.provider, None);
        assert_eq!(after.effort, None);
    }

    #[test]
    fn update_model_找不到人就是_not_found() {
        let (_d, s) = store();
        assert!(matches!(
            s.update_model("nobody", Some("m".into()), None, None),
            Err(ProfileError::NotFound(_))
        ));
    }

    #[test]
    fn update_nickname_改得掉_而且返回磁盘真相() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let after = s.update_nickname("adai", "阿呆改过").expect("应该成功");
        assert_eq!(after.nickname.as_deref(), Some("阿呆改过"));
        assert_eq!(after.name, "阿呆改过", "显示名要跟着昵称走");
        assert_eq!(after.id, "adai", "id 绝不能变 —— 它是身份");

        // 重新列一遍也要是新的（不是只改了返回值）
        let all = s.list().unwrap();
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆改过"));
    }

    #[test]
    fn update_nickname_不能弄丢人格() {
        // ⭐ 这是这个功能**最危险的 bug**：改昵称要重写整个 legion.toml，
        //    如果拿默认值重建对象，personality 就被静默清空了 ——
        //    用户只想改个名，结果它变了一个人。
        let (_d, s) = store();
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            tags: vec!["较真".into(), "记性好".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p.clone()), None, None, None)
            .unwrap();

        let after = s.update_nickname("adai", "阿呆改过").expect("应该成功");

        assert_eq!(after.nickname.as_deref(), Some("阿呆改过"));
        assert_eq!(
            after.personality,
            Some(p),
            "⭐ 人格必须原封不动 —— 改昵称不是改人格"
        );
    }

    // ══════════════════ avatar（2026-11-12）══════════════════

    /// 造一个普通的头像 spec
    fn sample_avatar() -> AvatarSpec {
        AvatarSpec {
            id: "mug".into(),
            path: "M20 20 H80 V80 H20 Z".into(),
            eyes: AvatarEyes {
                x: 50.0,
                y: 46.0,
                spacing: 15.0,
                scale: 1.0,
            },
            color: Some("#ff6a1a".into()),
        }
    }

    #[test]
    fn update_avatar_存得下_也读得回() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let spec = sample_avatar();
        let after = s
            .update_avatar("adai", Some(spec.clone()))
            .expect("应该成功");

        assert_eq!(after.avatar, Some(spec.clone()));

        // ⭐ 关键是**重新 list 也要读得到** —— 只测返回值等于自证
        //    （返回值是从磁盘重读的，但这里再确认一次 list 这条路径也通）
        let all = s.list().unwrap();
        let found = all.iter().find(|p| p.id == "adai").unwrap();
        assert_eq!(found.avatar, Some(spec), "list 也必须能读出头像");
    }

    #[test]
    fn update_avatar_不能弄丢昵称和人格() {
        // ⚠️⚠️ 跟 `update_nickname_不能弄丢人格` 是**同一个坑的另一面**。
        //
        // legion.toml 是整文件覆盖写的。如果这里拿默认值重建 LegionMeta，
        // 换头像会把**昵称和人格一起清空** —— 用户只是想换个头像，
        // 结果它连名字和性格都没了。
        let (_d, s) = store();
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            tags: vec!["较真".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p.clone()), None, None, None)
            .unwrap();

        let after = s
            .update_avatar("adai", Some(sample_avatar()))
            .expect("应该成功");

        assert_eq!(
            after.nickname.as_deref(),
            Some("阿呆"),
            "⭐ 昵称不能被换头像弄没"
        );
        assert_eq!(after.personality, Some(p), "⭐ 人格不能被换头像弄没");
    }

    #[test]
    fn update_avatar_传_none_是清除_不是没改() {
        // ⚠️ 「清除头像」和「不动头像」是两件事，不能混成一个 None 语义。
        //    这里的接口传 None = 明确要求清掉。
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_avatar("adai", Some(sample_avatar())).unwrap();

        let after = s.update_avatar("adai", None).expect("应该成功");
        assert_eq!(after.avatar, None, "传 None 必须真的清掉");

        // 而且磁盘上也要没了
        let all = s.list().unwrap();
        let found = all.iter().find(|p| p.id == "adai").unwrap();
        assert_eq!(found.avatar, None);
    }

    #[test]
    fn update_avatar_找不到人就是_not_found() {
        let (_d, s) = store();
        let err = s
            .update_avatar("nobody", Some(sample_avatar()))
            .unwrap_err();
        assert!(matches!(err, ProfileError::NotFound(_)), "得到 {err:?}");
    }

    #[test]
    fn update_avatar_给没有_legion_toml_的老_profile_也能用() {
        // 老 profile 没有 legion.toml（nickname / personality / avatar 全空）
        // ⇒ 加头像要能凭空建出这个文件
        let (d, s) = store();
        // ⚠️ store 的根是 `<tmp>/profiles`（见 `store()`），别写少一级
        std::fs::create_dir_all(d.path().join("profiles").join("oldie")).unwrap();

        let after = s
            .update_avatar("oldie", Some(sample_avatar()))
            .expect("老 profile 也该能用");
        assert!(after.avatar.is_some());
        assert!(d
            .path()
            .join("profiles")
            .join("oldie")
            .join("legion.toml")
            .exists());
    }

    #[test]
    fn update_avatar_原子写不留_tmp_垃圾() {
        let (d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_avatar("adai", Some(sample_avatar())).unwrap();

        let leftovers: Vec<_> = std::fs::read_dir(d.path().join("profiles").join("adai"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不该留下临时文件：{leftovers:?}");
    }

    // ══════════════════ note（2026-12-14）══════════════════

    /// 正向：存得下、读得回，返回的是磁盘真相。
    #[test]
    fn update_note_存得下_读得回() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let after = s
            .update_note("adai", Some(" 负责支付与退款 ".into()))
            .expect("设备注该成功");
        assert_eq!(after.note.as_deref(), Some("负责支付与退款"));
        assert_eq!(
            s.get("adai").unwrap().unwrap().note.as_deref(),
            Some("负责支付与退款"),
            "必须重新读到磁盘上的值，且前后空格被去掉"
        );
    }

    /// 回归：改备注不能弄丢 nickname / personality / avatar / voice（整文件覆盖的坑）。
    #[test]
    fn update_note_不能弄丢其它字段() {
        let (_d, s) = store();
        let p = crate::domain::Personality {
            tags: vec!["严谨".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p.clone()), None, None, None)
            .unwrap();
        s.update_avatar("adai", Some(sample_avatar())).unwrap();
        s.update_voice("adai", Some(Voice::Male)).unwrap();

        let after = s.update_note("adai", Some("总协调".into())).unwrap();
        assert_eq!(after.note.as_deref(), Some("总协调"));
        assert_eq!(after.nickname.as_deref(), Some("阿呆"), "昵称不能丢");
        assert_eq!(after.personality, Some(p), "人格不能丢");
        assert!(after.avatar.is_some(), "头像不能丢");
        assert_eq!(after.voice, Some(Voice::Male), "音色不能丢");
    }

    /// 字数：200 码点能存，201 被拒（按码点不按字节 —— 中文一个字一个码点）。
    #[test]
    fn update_note_200字边界() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let at200 = "字".repeat(200);
        assert!(s.update_note("adai", Some(at200.clone())).is_ok());
        assert_eq!(
            s.get("adai").unwrap().unwrap().note.as_deref(),
            Some(at200.as_str())
        );

        let at201 = "字".repeat(201);
        let err = s.update_note("adai", Some(at201)).unwrap_err();
        assert!(
            matches!(err, ProfileError::NoteTooLong { got: 201, max: 200 }),
            "{err}"
        );
    }

    /// 空串 / 全空格 = 清除（写回 None，不是空串占位）。
    #[test]
    fn update_note_空串是清除() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_note("adai", Some("临时".into())).unwrap();

        let after = s.update_note("adai", Some("   ".into())).unwrap();
        assert_eq!(after.note, None, "全空格应归一化成 None");
        assert_eq!(s.get("adai").unwrap().unwrap().note, None);

        let after2 = s.update_note("adai", None).unwrap();
        assert_eq!(after2.note, None, "None 也是清除");
    }

    /// 边界：老 profile（无 legion.toml）也能设备注。
    #[test]
    fn update_note_给没有_legion_toml_的老_profile_也能用() {
        let (d, s) = store();
        std::fs::create_dir_all(d.path().join("profiles").join("oldie")).unwrap();

        let after = s.update_note("oldie", Some("老朋友".into())).unwrap();
        assert_eq!(after.note.as_deref(), Some("老朋友"));
        assert_eq!(
            s.get("oldie").unwrap().unwrap().note.as_deref(),
            Some("老朋友")
        );
    }

    // ══════════════════ voice（#1510，2026-12-13）══════════════════

    /// 正向：存得下、读得回，返回的是磁盘真相（不是入参回显）。
    #[test]
    fn update_voice_存得下_读得回() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let after = s
            .update_voice("adai", Some(Voice::Male))
            .expect("设音色该成功");
        assert_eq!(after.voice, Some(Voice::Male));
        assert_eq!(
            s.get("adai").unwrap().unwrap().voice,
            Some(Voice::Male),
            "必须重新读到磁盘上的值"
        );
    }

    /// 负向/回归：改音色不能弄丢 nickname / personality / avatar（整文件覆盖的坑）。
    #[test]
    fn update_voice_不能弄丢昵称人格头像() {
        let (_d, s) = store();
        let p = crate::domain::Personality {
            tags: vec!["严谨".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p.clone()), None, None, None)
            .unwrap();
        s.update_avatar("adai", Some(sample_avatar())).unwrap();

        let after = s.update_voice("adai", Some(Voice::Female)).unwrap();
        assert_eq!(after.voice, Some(Voice::Female));
        assert_eq!(after.nickname.as_deref(), Some("阿呆"), "昵称不能丢");
        assert_eq!(after.personality, Some(p), "人格不能丢");
        assert!(after.avatar.is_some(), "头像不能丢");
    }

    /// 边界：老 profile（无 legion.toml）也能设音色。
    #[test]
    fn update_voice_给没有_legion_toml_的老_profile_也能用() {
        let (d, s) = store();
        std::fs::create_dir_all(d.path().join("profiles").join("oldie")).unwrap();

        let after = s
            .update_voice("oldie", Some(Voice::Male))
            .expect("老 profile 也该能设");
        assert_eq!(after.voice, Some(Voice::Male));
        assert!(d
            .path()
            .join("profiles")
            .join("oldie")
            .join("legion.toml")
            .exists());
    }

    /// 默认语义：新建和缺格都是 None —— 存储层不编默认，回落是消费层的事。
    #[test]
    fn voice_缺格是_none_不回填默认() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        assert_eq!(
            s.get("adai").unwrap().unwrap().voice,
            None,
            "不编默认 female：让「没配」和「显式配了」分得开"
        );
    }

    /// 清除：传 None 是清掉偏好，不是「没改」。
    #[test]
    fn update_voice_传_none_是清除不是没改() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_voice("adai", Some(Voice::Male)).unwrap();
        let after = s.update_voice("adai", None).unwrap();
        assert_eq!(after.voice, None, "传 None 必须真的清掉");
    }

    /// 校验：非法 id / 找不到人 ⇒ 对应错误，不静默成功。
    #[test]
    fn update_voice_非法_id_和_找不到人_都报错() {
        let (_d, s) = store();
        assert!(matches!(
            s.update_voice("BadID", Some(Voice::Male)),
            Err(ProfileError::InvalidId(_))
        ));
        assert!(matches!(
            s.update_voice("nobody", Some(Voice::Male)),
            Err(ProfileError::NotFound(_))
        ));
    }

    /// 回归：原子写不留 .tmp。
    #[test]
    fn update_voice_原子写不留_tmp_垃圾() {
        let (d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_voice("adai", Some(Voice::Male)).unwrap();

        let leftovers: Vec<_> = std::fs::read_dir(d.path().join("profiles").join("adai"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不该留下临时文件：{leftovers:?}");
    }

    #[test]
    fn 老的_legion_toml_没有_avatar_字段_也能读() {
        // ⚠️ 向前兼容：现在磁盘上的 profile 全都没有 avatar 字段。
        //    加字段不能让它们读不出来（serde 的 default 兜住 + skip_serializing 不写空值）
        let (d, s) = store();
        let home = d.path().join("profiles").join("legacy");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(LEGION_TOML), "nickname = \"老家伙\"\n").unwrap();

        let all = s.list().unwrap();
        let found = all.iter().find(|p| p.id == "legacy").expect("必须能读出来");
        assert_eq!(found.nickname.as_deref(), Some("老家伙"));
        assert_eq!(found.avatar, None, "没有 avatar 字段 ⇒ None，不是报错");
    }

    // ────────── update_tags（issue #772）──────────

    #[test]
    fn update_tags_改得掉_而且返回磁盘真相() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let after = s
            .update_tags("adai", vec!["较真".into(), "记性好".into()])
            .expect("应该成功");

        let tags = after.personality.as_ref().map(|p| p.tags.clone());
        assert_eq!(tags, Some(vec!["较真".to_string(), "记性好".to_string()]));

        // ⭐ 返回的是**重新读出来的**，不是回显 —— 所以 list 也得看得到
        let found = s.get("adai").unwrap().unwrap();
        assert_eq!(
            found.personality.map(|p| p.tags),
            Some(vec!["较真".to_string(), "记性好".to_string()])
        );
    }

    #[test]
    fn update_tags_不能弄丢四轴和昵称头像() {
        // ⚠️⚠️ **这条是 issue #772 拍板的守门人**。
        //
        // `tags` 跟四轴**同一个 Personality 结构体**，而 `legion.toml` 是整文件覆盖写的。
        // 如果实现写成 `personality: Some(Personality { tags, ..default() })`，
        // 四轴会被一起清空 —— 用户只想改个评价，结果它的性格没了，而且是静默的。
        let (_d, s) = store();
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            tags: vec!["旧评价".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p), None, None, None).unwrap();
        s.update_avatar("adai", Some(sample_avatar())).unwrap();

        let after = s
            .update_tags("adai", vec!["新评价".into()])
            .expect("应该成功");

        assert_eq!(after.nickname.as_deref(), Some("阿呆"), "⭐ 昵称不能丢");
        assert!(after.avatar.is_some(), "⭐ 头像不能丢");
        let got = after
            .personality
            .expect("四轴还在，personality 不能变 None");
        assert_eq!(
            got.expressiveness,
            Some(Expressiveness::Terse),
            "⭐ 表达量不能丢"
        );
        assert_eq!(got.thinking, Some(Thinking::Rigorous), "⭐ 思维不能丢");
        assert_eq!(got.tags, vec!["新评价".to_string()], "tag 要换成新的");
    }

    #[test]
    fn update_tags_传空数组是清空不是报错() {
        // issue #772 验收第 6 条：空数组合法（= 清空评价，不是报错）
        let (_d, s) = store();
        let p = Personality {
            thinking: Some(Thinking::Rigorous),
            tags: vec!["较真".into()],
            ..Default::default()
        };
        s.create("adai", "阿呆", Some(p), None, None, None).unwrap();

        let after = s.update_tags("adai", vec![]).expect("清空不该报错");

        let got = after.personality.expect("四轴还在 ⇒ personality 仍然存在");
        assert!(got.tags.is_empty(), "tags 该空");
        assert_eq!(
            got.thinking,
            Some(Thinking::Rigorous),
            "⭐ 四轴不能被清空带走"
        );
    }

    #[test]
    fn update_tags_清空后若四轴也空则整段消失() {
        // ⭐ 那条不变量：「一个都没设」在磁盘上的表示是「没有 [personality] 这一段」，
        //    不是「有一个空段」。跟 `create` 里 `filter(|p| !p.is_empty())` 同一条。
        let (d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_tags("adai", vec!["较真".into()]).unwrap();

        let after = s.update_tags("adai", vec![]).expect("应该成功");
        assert_eq!(after.personality, None, "⭐ 全空 ⇒ 必须是 None，不是空对象");

        let toml =
            std::fs::read_to_string(d.path().join("profiles").join("adai").join("legion.toml"))
                .unwrap();
        assert!(
            !toml.contains("[personality]"),
            "磁盘上不该留空的 [personality] 段：\n{toml}"
        );
    }

    #[test]
    fn update_tags_超过五个被拒() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let err = s
            .update_tags(
                "adai",
                vec![
                    "一".into(),
                    "二".into(),
                    "三".into(),
                    "四".into(),
                    "五".into(),
                    "六".into(),
                ],
            )
            .unwrap_err();
        assert!(
            matches!(err, ProfileError::TooManyTags { got: 6, max: 5 }),
            "该是 TooManyTags，实际 {err:?}"
        );
    }

    #[test]
    fn update_tags_单个超五码点被拒() {
        // ⚠️ 按**码点**算："abcdef" 6 个码点 ⇒ 拒；"一二三四五" 5 个 ⇒ 过
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let err = s.update_tags("adai", vec!["abcdef".into()]).unwrap_err();
        assert!(
            matches!(err, ProfileError::CustomTooLong(_)),
            "实际 {err:?}"
        );

        s.update_tags("adai", vec!["一二三四五".into()])
            .expect("正好 5 个码点该过");
    }

    #[test]
    fn update_tags_纯空格被拒() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        let err = s.update_tags("adai", vec!["   ".into()]).unwrap_err();
        assert!(matches!(err, ProfileError::EmptyTag), "实际 {err:?}");
    }

    #[test]
    fn update_tags_找不到人就是_not_found() {
        let (_d, s) = store();
        let err = s.update_tags("nobody", vec!["较真".into()]).unwrap_err();
        assert!(matches!(err, ProfileError::NotFound(_)), "实际 {err:?}");
    }

    #[test]
    fn update_tags_原子写不留_tmp_垃圾() {
        let (d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_tags("adai", vec!["较真".into()]).unwrap();

        let leftovers: Vec<_> = std::fs::read_dir(d.path().join("profiles").join("adai"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不该留下临时文件：{leftovers:?}");
    }

    #[test]
    fn update_tags_给没有_legion_toml_的老_profile_也能用() {
        // 老 profile 没有 legion.toml（昵称/人格/头像全空）⇒ 写 tags 要能凭空建出这个文件
        let (d, s) = store();
        std::fs::create_dir_all(d.path().join("profiles").join("oldie")).unwrap();

        let after = s
            .update_tags("oldie", vec!["较真".into()])
            .expect("老 profile 也该能用");
        assert_eq!(
            after.personality.map(|p| p.tags),
            Some(vec!["较真".to_string()])
        );
    }

    #[test]
    fn update_nickname_空昵称被拒_且不改动磁盘() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();

        for bad in ["", "   ", "\t\n"] {
            let err = s.update_nickname("adai", bad).unwrap_err();
            assert!(
                matches!(err, ProfileError::NicknameRequired),
                "空昵称 {bad:?} 应该被拒，得到 {err:?}"
            );
        }

        // ⚠️ 被拒之后磁盘上还得是原来那个名字
        let all = s.list().unwrap();
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆"));
    }

    #[test]
    fn update_nickname_找不到人就是_not_found() {
        let (_d, s) = store();
        // ⚠️ 用合法格式的 id（中文 id 会先被 `validate_id` 拒成 InvalidId，
        //    那是另一条分支，这里要验的是「格式合法但人不存在」）
        let err = s.update_nickname("nobody", "新名").unwrap_err();
        assert!(matches!(err, ProfileError::NotFound(_)), "得到 {err:?}");
    }

    #[test]
    fn update_nickname_前后空格会被去掉() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        let after = s.update_nickname("adai", "  新名字  ").unwrap();
        assert_eq!(after.nickname.as_deref(), Some("新名字"));
    }

    #[test]
    fn update_nickname_原子写不留_tmp_垃圾() {
        let (d, s) = store();
        s.create("adai", "阿呆", None, None, None, None).unwrap();
        s.update_nickname("adai", "新名").unwrap();

        let home = d.path().join("profiles").join("adai");
        let leftovers: Vec<_> = std::fs::read_dir(&home)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不该留 .tmp：{leftovers:?}");
    }

    #[test]
    fn update_nickname_给没有_legion_toml_的老_profile_也能用() {
        // 历史 profile 可能没有 legion.toml（骨架期建的）
        let (d, s) = store();
        let home = d.path().join("profiles").join("old");
        std::fs::create_dir_all(&home).unwrap();

        let after = s.update_nickname("old", "老伙计").expect("应该成功");
        assert_eq!(after.nickname.as_deref(), Some("老伙计"));
    }

    #[test]
    fn empty_nickname_is_rejected() {
        let (_d, s) = store();
        for bad in ["", "   ", "\t\n"] {
            let err = s.create("adai", bad, None, None, None, None).unwrap_err();
            assert!(
                matches!(err, ProfileError::NicknameRequired),
                "空昵称 {bad:?} 应该被拒，得到 {err:?}"
            );
        }
        // 但不能留垃圾目录（拒绝要发生在建目录**之前**）
        assert!(!s.root().join("adai").exists(), "被拒的创建不该留下目录");
    }

    // ══════════ 删除 = 移进回收站（2026-10-25）══════════

    #[test]
    fn delete_moves_to_trash_not_removes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = FsProfileStore::new(dir.path().join("profiles"));
        s.create("adai", "阿呆", None, None, None, None)
            .expect("create");

        // 造一个「记忆」文件，证明**内容也没丢**
        let memory = s.root().join("adai").join("memory.redb");
        std::fs::write(&memory, b"fake memory bytes").expect("写记忆");

        let dest = s.delete("adai").expect("delete");
        let dest = dest.as_path();

        // ① 从列表里消失
        assert!(s.list().expect("list").is_empty(), "删完不该还在列表里");

        // ② 但**磁盘上还在**（在回收站里）—— 这是这条语义的核心
        assert!(dest.exists(), "回收站里的目录必须还在：{dest:?}");
        assert_eq!(
            std::fs::read(dest.join("memory.redb")).expect("读回收站里的记忆"),
            b"fake memory bytes",
            "记忆必须原样保留 —— 删的是位置，不是内容"
        );

        // ③ 回收站放在 profiles **外面**（否则 list 会扫到它）
        assert!(
            !dest.starts_with(s.root()),
            "回收站必须在 profiles 外面，否则会被 list 扫出来"
        );
    }

    #[test]
    fn delete_missing_is_an_error_not_silent_success() {
        let (_d, s) = store();
        let err = s.delete("nobody").unwrap_err();
        assert!(
            matches!(err, ProfileError::NotFound(_)),
            "删不存在的要报错，不能静默成功（得到 {err:?}）"
        );
    }

    #[test]
    fn deleting_same_id_twice_does_not_overwrite_trash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = FsProfileStore::new(dir.path().join("profiles"));

        s.create("adai", "第一代", None, None, None, None)
            .expect("first");
        let d1 = s.delete("adai").expect("delete 1");

        s.create("adai", "第二代", None, None, None, None)
            .expect("second");
        let d2 = s.delete("adai").expect("delete 2");

        // 两次落点必须不同 —— 否则第二次会覆盖第一次的回收站
        assert_ne!(d1, d2, "两次删除的回收站路径不能相同");
        assert!(d1.exists() && d2.exists(), "两次的都要留着");
    }

    // ══════════ 入职日期（从目录创建时间读）══════════

    #[test]
    fn joined_date_comes_from_directory_creation() {
        let (_d, s) = store();
        let p = s
            .create("adai", "阿呆", None, None, None, None)
            .expect("create");
        let joined = p.joined.expect("新建的目录应该有创建时间");
        // 格式必须是 YYYY-MM-DD（不能是空串/时间戳）
        assert_eq!(joined.len(), 10, "日期格式应是 YYYY-MM-DD，得到 {joined:?}");
        assert_eq!(joined.chars().filter(|c| *c == '-').count(), 2);
        assert!(joined.starts_with("20"), "应该是 20xx 年，得到 {joined:?}");
    }

    #[test]
    fn unix_to_ymd_known_dates() {
        // 固定偏移（东八区）验日期算法本身 —— 不依赖跑测机器的时区
        const CST: i32 = 8 * 3600;
        // 2026-10-25 00:00:00 UTC = 本地 08:00 → 2026-10-25
        assert_eq!(unix_to_ymd_with_offset(1_792_886_400, CST), "2026-10-25");
        // 1970-01-01
        assert_eq!(unix_to_ymd_with_offset(0, 0), "1970-01-01");
        // 2024-02-29（闰日）
        assert_eq!(unix_to_ymd_with_offset(1_709_164_800, 0), "2024-02-29");
    }

    /// ⭐ #1767：工牌的「加入」日期走**本地日** —— 凌晨创建的目录不能显示成前一天。
    #[test]
    fn unix_to_ymd_uses_local_day_not_utc() {
        const CST: i32 = 8 * 3600;
        let secs = |iso: &str| {
            chrono::DateTime::parse_from_rfc3339(iso)
                .unwrap()
                .timestamp() as u64
        };
        // 本地 12-24 00:30 = UTC 12-23 16:30 ⇒ 12-24
        assert_eq!(
            unix_to_ymd_with_offset(secs("2026-12-23T16:30:00Z"), CST),
            "2026-12-24"
        );
        // 本地 12-24 07:59 = UTC 12-23 23:59 ⇒ 12-24
        assert_eq!(
            unix_to_ymd_with_offset(secs("2026-12-23T23:59:00Z"), CST),
            "2026-12-24"
        );
        // 本地 12-23 23:59 = UTC 12-23 15:59 ⇒ 12-23
        assert_eq!(
            unix_to_ymd_with_offset(secs("2026-12-23T15:59:00Z"), CST),
            "2026-12-23"
        );
        // ⚠️ 负对照：UTC 除 86400（修之前的行为）会把前两点切成 12-23
        assert_eq!(
            unix_to_ymd_with_offset(secs("2026-12-23T16:30:00Z"), 0),
            "2026-12-23"
        );
        // `unix_to_ymd` 本体跟着本机时区走，不给固定值 —— 只钉它与 Local 一致
        assert_eq!(
            unix_to_ymd(secs("2026-12-23T16:30:00Z")),
            chrono::DateTime::parse_from_rfc3339("2026-12-23T16:30:00Z")
                .unwrap()
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        );
    }

    #[test]
    fn duplicate_id_is_rejected_not_overwritten() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None)
            .expect("first");
        // ⚠️ 这条最关键：重名必须拒，覆盖会毁掉记忆
        let err = s
            .create("adai", "别人的阿呆", None, None, None, None)
            .unwrap_err();
        assert!(
            matches!(err, ProfileError::AlreadyExists(_)),
            "得到 {err:?}"
        );

        // 确认原来的没被改掉
        let all = s.list().expect("list");
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆"));
    }

    #[test]
    fn invalid_ids_are_rejected() {
        let (_d, s) = store();
        for bad in ["a", "Abc", "ad ai", "阿呆", "con", "ad-ai"] {
            let err = s.create(bad, "阿呆", None, None, None, None).unwrap_err();
            assert!(
                matches!(err, ProfileError::InvalidId(_)),
                "{bad} 应该被拒，得到 {err:?}"
            );
        }
        // 合法的要过
        assert!(s
            .create("adai_bot_2026", "阿呆", None, None, None, None)
            .is_ok());
    }

    #[test]
    fn custom_tag_over_five_codepoints_is_rejected() {
        let (_d, s) = store();
        let p = Personality {
            tags: vec!["一二三四五六".into()], // 6 个码点
            ..Default::default()
        };
        let err = s
            .create("six_char", "阿呆", Some(p), None, None, None)
            .unwrap_err();
        assert!(
            matches!(err, ProfileError::CustomTooLong(_)),
            "得到 {err:?}"
        );

        // 5 个码点（含 emoji 也只算 1 个）要过
        let ok = Personality {
            tags: vec!["一二三四五".into()],
            ..Default::default()
        };
        assert!(s
            .create("five_char", "阿呆", Some(ok), None, None, None)
            .is_ok());
    }

    #[test]
    fn old_profile_without_legion_toml_reads_as_unset() {
        let (d, s) = store();
        // 手工造一个"老 profile"：有目录，没有 legion.toml
        let old = d.path().join("profiles").join("legacy");
        std::fs::create_dir_all(&old).expect("mkdir");

        let all = s.list().expect("list");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "legacy");
        // ⚠️ 关键：昵称和个性都是 None（**不编默认值**）
        assert!(all[0].nickname.is_none());
        assert!(all[0].personality.is_none());
        // 显示名退化成 id
        assert_eq!(all[0].name, "legacy");
    }

    #[test]
    fn missing_root_lists_empty_not_error() {
        let (_d, s) = store();
        // 根目录都不存在 ⇒ 空列表，不是错误
        assert_eq!(s.list().expect("list").len(), 0);
    }

    // ══════════════════════════════════════════════════════════
    //  #1200：条目在遍历中途消失 ≠ 整份名单读不到
    // ══════════════════════════════════════════════════════════

    /// 判据 1（正对照）：**坏根仍然是 `Err(Root)`** —— fail-closed 的方向不许动。
    ///
    /// 跟上面的 `missing_root_lists_empty_not_error` 成对：「没有根」和「根坏了」是两件事。
    #[test]
    fn broken_root_still_errors() {
        let (d, _s) = store();
        // root 的位置是个**文件** ⇒ read_dir 必败
        let root = d.path().join("profiles");
        std::fs::write(&root, b"not a dir").expect("写文件");
        let s = FsProfileStore::new(&root);

        let err = s.list().expect_err("坏根必须报错");
        assert!(
            matches!(err, ProfileError::Root(_)),
            "必须是 Root —— 不许被条目级逻辑吞掉，得到 {err:?}"
        );
    }

    /// 判据 3（负对照）：根里有人、且它**没在动** ⇒ 一条 Err 都没有，而且**真读出来了**。
    ///
    /// ⚠️ 只断言「0 Err」不够 —— 一个把条目全跳过的实现也是 0 Err。
    /// ⇒ 本条同时断言名单里有它。
    #[test]
    fn steady_root_reads_entry_with_no_error() {
        let (_d, s) = store();
        s.create("adai", "阿呆", None, None, None, None)
            .expect("create");

        let all = s.list().expect("常驻目录不该报错");
        assert_eq!(all.len(), 1, "名单里必须有它（0 Err ≠ 读到了）");
        assert_eq!(all[0].id, "adai");
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆"));
    }

    /// ⭐ 本单的核心：目录**在遍历中途没了** ⇒ `read_one` 三态里的中间那态，不是 Err。
    ///
    /// 喂给它一个已经不存在的 path（`list()` 撞上删除窗口时看到的就是它）——
    /// 这是**确定性构造**，不靠竞态复现。
    ///
    /// 分辨力：同一个函数对「还在」的那个必须给 `Some`，否则「总是 `None`」也能让本条绿。
    #[test]
    fn read_one_vanished_is_none_not_error() {
        let (d, s) = store();
        s.create("alive", "活着", None, None, None, None)
            .expect("create");
        let root = d.path().join("profiles");

        // 正对照：还在的，必须真读到
        let alive = s.read_one(&root.join("alive")).expect("还在的目录不该报错");
        assert_eq!(
            alive.map(|p| p.id),
            Some("alive".to_string()),
            "正对照：在的必须读到（否则这条测不出分辨力）"
        );

        // 被测格：已经没了的（`list()` 遍历到它时，别人刚删完）
        let gone = s
            .read_one(&root.join("gone"))
            .expect("消失的条目不该把整份名单拖成 Err");
        assert!(gone.is_none(), "消失的条目必须被跳过，不能再进名单");
    }

    /// 判据 5（负向对照，本单最容易做错的一格）：**目录还在、内容是坏的 ⇒ 仍要 Err**。
    ///
    /// 「复核目录还在不在」这条兜底，绝不能顺手把「设定坏了」也吞成「这人不在」。
    #[test]
    fn bad_toml_in_live_dir_still_errors() {
        let (d, s) = store();
        let home = d.path().join("profiles").join("broken");
        std::fs::create_dir_all(&home).expect("mkdir");
        // 夹具自检：先确认目录真的在 —— 否则测的就不是「真错」而是「消失」
        assert!(std::fs::metadata(&home).is_ok(), "夹具：目录必须在");
        std::fs::write(
            home.join("legion.toml"),
            b"nickname = [this is not toml".as_slice(),
        )
        .expect("写坏 toml");

        let err = s
            .list()
            .expect_err("坏 toml 必须报错，不许被当成「这人不在」");
        assert!(
            matches!(err, ProfileError::BadConfig { .. }),
            "必须是 BadConfig，得到 {err:?}"
        );
    }

    /// `read_meta` 的 `NotFound` 是「没有这个文件」，**不是「坏了」**（#1200 的 TOCTOU 那一半）。
    ///
    /// 跟 `bad_toml_in_live_dir_still_errors` 成对：缺文件 ⇒ `None`，坏文件 ⇒ `Err`。
    #[test]
    fn read_meta_missing_file_is_unset_not_error() {
        let (d, s) = store();
        let home = d.path().join("profiles").join("legacy");
        std::fs::create_dir_all(&home).expect("mkdir");
        assert!(
            s.read_meta(&home)
                .expect("缺 legion.toml 不是错误")
                .is_none(),
            "没有 legion.toml = 老 profile"
        );
    }

    /// `gone()` 的分辨力：同一个函数对「还在」和「不在了」必须给两个答案，
    /// 而且**同一个路径删前删后要翻转** —— 这才能排除恒真 / 恒假。
    ///
    /// ⚠️ 这条只测 `gone()` 本身，**证不了** Windows 那个「文件已删、目录还在」的
    /// 中间态被正确接线 —— 那个只能真跑（`probe-1200` 的 `sweep` 模式）。
    #[test]
    fn gone_tells_missing_from_live() {
        let (d, s) = store();
        let home = d.path().join("profiles").join("live");
        std::fs::create_dir_all(&home).expect("mkdir");
        let toml = home.join("legion.toml");
        std::fs::write(&toml, "nickname = \"x\"\n").expect("写");

        assert!(!s.gone(&home), "房间在 ⇒ 必须说「在」");
        assert!(!s.gone(&toml), "toml 在 ⇒ 必须说「在」");
        assert!(s.gone(&home.join("nope.toml")), "不存在 ⇒ 必须说「不在」");

        // 删掉 toml，**同一个路径**立刻翻转 —— 排除「恒 true」
        std::fs::remove_file(&toml).expect("删");
        assert!(s.gone(&toml), "删掉后 ⇒ 必须说「不在」");
    }

    // ══════════════ 软禁用（#1523）══════════════

    #[test]
    fn 软禁用_从在编列表消失_但目录和记忆还在() {
        let (d, s) = store();
        let home = d.path().join("profiles").join("test_agent");
        s.create("test_agent", "测试", None, None, None, None)
            .unwrap();
        // 放一个「记忆文件」占位，证明软禁用不碰盘上数据
        std::fs::write(home.join("memory.redb"), b"fake").unwrap();

        assert_eq!(s.list().unwrap().len(), 1, "禁用前在编列表有 1 个");

        let off = s.set_enabled("test_agent", false).unwrap();
        assert!(!off.enabled, "返回值反映磁盘真相：已禁用");

        assert!(s.list().unwrap().is_empty(), "⭐ 禁用后从在编列表消失");
        let disabled = s.list_disabled().unwrap();
        assert_eq!(disabled.len(), 1, "⭐ 出现在已移除列表");
        assert_eq!(disabled[0].id, "test_agent");

        // 目录和记忆文件原样在（这是软禁用区别于 rename 的核心）
        assert!(home.is_dir(), "⭐ 目录还在（没进回收站）");
        assert!(home.join("memory.redb").exists(), "⭐ 记忆还在");
    }

    #[test]
    fn 软禁用_只在toml写false一个键_恢复后清掉() {
        let (d, s) = store();
        s.create("test_agent", "测试", None, None, None, None)
            .unwrap();
        let toml_path = d
            .path()
            .join("profiles")
            .join("test_agent")
            .join("legion.toml");

        let before = std::fs::read_to_string(&toml_path).unwrap();
        assert!(!before.contains("enabled"), "新建的 toml 不该有 enabled 键");

        s.set_enabled("test_agent", false).unwrap();
        let off = std::fs::read_to_string(&toml_path).unwrap();
        assert!(off.contains("enabled = false"), "禁用时写 enabled = false");

        // 昵称要保住（整文件覆盖写的经典坑）
        assert!(off.contains("nickname"), "⭐ 禁用不能弄丢昵称");

        let on = s.set_enabled("test_agent", true).unwrap();
        assert!(on.enabled, "恢复后 enabled=true");
        let back = std::fs::read_to_string(&toml_path).unwrap();
        assert!(
            !back.contains("enabled"),
            "⭐ 恢复把 enabled 键清掉（toml 回原样）"
        );
        assert_eq!(s.list().unwrap().len(), 1, "恢复后回到在编列表");
        assert!(s.list_disabled().unwrap().is_empty(), "恢复后已移除列表空");
    }

    #[test]
    fn 恢复_能按id读到已禁用的profile() {
        let (_d, s) = store();
        s.create("test_agent", "测试", None, None, None, None)
            .unwrap();
        s.set_enabled("test_agent", false).unwrap();

        // ⭐ 这条挡的是：get() 若走 list()（过滤 disabled）就读不到，
        //    write_meta_patched 末尾的 get() 会把刚写的当成 NotFound。
        let got = s
            .get("test_agent")
            .unwrap()
            .expect("按 id 必须能读到已禁用的");
        assert_eq!(got.id, "test_agent");
        assert!(!got.enabled);
    }
}
