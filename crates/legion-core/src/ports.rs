//! **端口**（port）—— 领域需要的能力，**用 trait 表达，不碰具体实现**。
//!
//! 这是 legion 已经用了三次的**同一手法**（AGENTS.md §2）：
//!
//! | 层 | 接口 | 真实现 | 假实现 |
//! |---|---|---|---|
//! | 前端 IPC | `IpcAdapter` | `tauri-adapter` | `mock-adapter` |
//! | 平台内核 | `ProfileStore` | `FsProfileStore`（扫磁盘） | 测试里的内存假实现 |
//!
//! **好处**：core 不认识文件系统/Tauri；将来换实现（远程 profile / 加密存储）**不动领域**。

use crate::domain::agent::{AgentEvent, AgentSpec, HostError};
use crate::domain::input::Input;
use crate::domain::{AgentProfile, AvatarSpec, ProfileError};

use std::path::PathBuf;
use std::sync::Arc;

/// 读 / 建 agent profile 的地方。
///
/// ⚠️ **「写」只有"创建"，没有"改"和"删"** —— 这不是还没做，是**故意不做**：
///
/// | 动作 | 为什么 |
/// |---|---|
/// | **创建** | 房东决定楼里有没有这个房间 ⇒ 人类动作（本 trait 提供） |
/// | **改 id** | `id` = 目录名，**已经进了记忆**（agent 醒来就用它自我介绍）。改目录名只是搬家，记忆里那句还是旧的 ⇒ **永久不做** |
/// | **改个性** | 出生纸。要变就让 SELF 去长（那是运行时的事，不是配置的事） |
/// | **删除** | 删的是**人格**（`memory.redb`），不是配置。语义（二次确认/备份/谁清理）还没定 ⇒ 不提供 |
///
/// ⭐ 判据（design.md D8 / AGENTS.md 2026-10-24）：**能改的是昵称，不是 id**。
/// 昵称是纯显示层，不刻入上下文，所以它有单独的更新路径（后续再加）。
pub trait ProfileStore {
    /// 列出**在编**的 agent。
    ///
    /// 语义：**扫出来的** —— 根目录下每个子目录 = 一个 agent，但已移除的
    /// （`enabled=false`，软删除 #1523）**不返回**：目录和记忆仍在盘上，
    /// 只是从面向用户 / 预热 / 工具的名单里隐身。要看它们用 `list_disabled()`。
    /// 根目录不存在时返回**空列表**（不是错误）—— 第一次跑还没有 profiles 是正常状态。
    fn list(&self) -> Result<Vec<AgentProfile>, ProfileError>;

    /// 列出**已移除**的 agent（软删除 #1523）—— `list()` 的补集。
    /// 给恢复入口用：用户能看到「被移除的」并把它们请回来。
    fn list_disabled(&self) -> Result<Vec<AgentProfile>, ProfileError>;

    /// 设一个 agent 的在编状态（软删除 #1523）。
    ///
    /// `false` = 移除（写盘 `enabled=false`，目录和记忆保留）；
    /// `true` = 恢复（清掉标记，toml 回到原样）。
    /// 返回**改完重新读出来的** profile（磁盘真相）。
    fn set_enabled(&self, id: &str, enabled: bool) -> Result<AgentProfile, ProfileError>;

    /// 创建一个 agent（= 建一个房间）。
    ///
    /// ## 语义
    ///
    /// 1. **id 已存在 ⇒ 报 `AlreadyExists`**，绝不覆盖 —— 覆盖等于毁掉别人的记忆
    /// 2. 目录 + `legion.toml` 一起建；`personality` 为空则**不写** `[personality]` 段
    ///    （空对象和"没设定"在语义上不同）
    /// 3. 返回**建好之后重新读出来的** profile（不是把入参原样回显 ——
    ///    那样返回值就不代表磁盘真相了）
    /// ## ⭐ 为什么 `model` 也在这里（#649）
    ///
    /// 以前没有这三个参数，`create` 里硬写 `model: None`，注释理由是
    /// 「**不编默认模型** —— 那是平台替它决定用什么（同头像的判据）」。
    ///
    /// **那条理由对头像成立，对 model 不成立**：
    ///
    /// | 缺了会怎样 |
    /// |---|
    /// | `avatar: None` ⇒ UI 退回首字母，**功能完好** |
    /// | `model: None` ⇒ 这个 agent **发不出消息**（router 不知道发哪个模型）|
    ///
    /// ⇒ 两者不同类，不能套同一条判据。煊 2026-11-18 拍：
    /// 「agent 创建的那一下处理：如果新创建 agent model 是空的，要给他用哪个
    ///   provider 和 model 的问题。」
    ///
    /// 填什么由 **IPC 层**决定（那里拿得到清单和平台默认）——存储层只负责落盘。
    /// 这跟 `update_model` 的分工一致：**存储层不判断「该用什么模型」**。
    fn create(
        &self,
        id: &str,
        nickname: &str,
        personality: Option<crate::domain::Personality>,
        model: Option<String>,
        provider: Option<String>,
        effort: Option<crate::local_server::model_routes::ModelEffort>,
    ) -> Result<AgentProfile, ProfileError>;

    /// ⭐ **改昵称**（#360 后续）—— 唯一允许改的字段。
    ///
    /// ## 为什么只有它可改
    ///
    /// | 字段 | 可改 | 为什么 |
    /// |---|---|---|
    /// | `nickname` | ✅ | **纯显示层**，不进 system prompt |
    /// | `id` | ❌ | 它是身份，改了 = 换人（记忆里那句自我介绍还是旧 id） |
    /// | `personality` | ❌ | **会注入 system prompt**，改了等于改人格 |
    ///
    /// ⚠️ 这条不是推测 —— `system_prompt_for()` 用的是 `spec.id()`，
    /// **从头到尾没读 nickname**（`crates/legion-ides/src/host.rs`）。
    ///
    /// ## ⚠️ 实现方的硬要求：**必须保住 `personality`**
    ///
    /// `legion.toml` 里同时装着 nickname 和 personality。改昵称要重写整个文件，
    /// **读-改-写中间任何一步偷懒（比如拿默认值重建对象）= 人格被清空**。
    ///
    /// ⇒ 必须：读出原 `LegionMeta` → 只替换 `nickname` → 写回。
    ///   并且要**原子写**（先 `.tmp` 再 rename），否则写一半崩了文件就废了。
    ///
    /// ## 语义
    ///
    /// - 昵称为空（trim 后）⇒ `NicknameRequired`
    /// - 这个人不存在 ⇒ `NotFound`
    /// - 返回**改完重新读出来的** profile（不是把入参回显）
    fn update_nickname(&self, id: &str, nickname: &str) -> Result<AgentProfile, ProfileError>;

    /// 换一个 agent 的头像（或清除：传 `None`）。
    ///
    /// ## 语义
    ///
    /// - `None` ⇒ **清掉头像**，UI 退回首字母（不是「设成默认头像」）
    /// - 这个人不存在 ⇒ `NotFound`
    /// - 返回**改完重新读出来的** profile
    ///
    /// ## ⚠️ 跟 `update_nickname` 完全同一个坑
    ///
    /// `legion.toml` 是整文件覆盖写的。必须先读、只改 `avatar`、原子写回 ——
    /// 否则会把 `nickname` 和 `personality` 一起清空（静默的）。
    ///
    /// ## 为什么不校验 `path` 的形状
    ///
    /// 「这个 path 画出来到底像什么」是渲染层的事，不是存储层的事。
    /// 存储层只负责**诚实存放**用户选的那个 spec。
    /// 真正需要拦的（JSON 能否解析、路径是不是闭合、坐标是不是 0-100）
    /// 应该在**写入前的 IPC 层**做，那里拿得到完整的错误信息能给用户看。
    fn update_avatar(
        &self,
        id: &str,
        avatar: Option<AvatarSpec>,
    ) -> Result<AgentProfile, ProfileError>;

    /// ⭐ **改音色偏好**（#1510）—— 可改的外观，跟 `update_avatar` 同类。
    ///
    /// `voice: None` = 清除偏好（回到没设过，消费层回落女声），不是「没改」。
    /// 实现必须走 `write_meta_patched`（读 → 只换 voice → 原子写回），
    /// 否则整文件覆盖会静默清空 nickname / personality / avatar。
    fn update_voice(
        &self,
        id: &str,
        voice: Option<crate::domain::Voice>,
    ) -> Result<AgentProfile, ProfileError>;

    /// ⭐ **改评价标签**（issue #772）—— 用户对它的看法，**可改**。
    ///
    /// ## 为什么这个能改，四轴不能
    ///
    /// 同样是 `Personality` 的字段，但两者不是一类东西：
    ///
    /// | | 四轴（表达量 / 思维 / 姿态 / 情绪） | `tags` |
    /// |---|---|---|
    /// | 怎么填 | 从**固定枚举**里挑 | 用户**自由写** |
    /// | 语义 | 「它是谁」 | 「用户怎么描述它」 |
    /// | 存储 | 4 个 `Option<Enum>` | `Vec<String>` |
    ///
    /// 用户当然有资格改自己的看法。（2026-11-20 煊拍板：**只放开 tags，四轴继续锁死**。）
    ///
    /// ⚠️ 所以**千万不要**把它实现成「改整个 personality」—— 那样四轴也能改，
    ///    等于把上面那条拍板绕过去了。这个方法的形状就是冲着一件事：**只动 tags**。
    ///
    /// ## 语义
    ///
    /// - 空 `Vec` = **清空评价**，合法（不是报错）
    /// - 多于 5 个 ⇒ `TooManyTags`；单个超 5 码点 ⇒ `CustomTooLong`；只有空格 ⇒ `EmptyTag`
    /// - 这个人不存在 ⇒ `NotFound`
    /// - 返回**改完重新读出来的** profile（不是把入参回显）
    ///
    /// ## ⚠️ 跟 `update_nickname` 同一个坑，还多一层
    ///
    /// `legion.toml` 是整文件覆盖写的 ⇒ 必须「读 → 只换 tags → 原子写回」。
    ///
    /// ⭐ **多出来的那层**：`tags` 跟四轴**同一个结构体**。必须只在原有
    /// `Personality` 上换 tags，四轴原样保留；而且清空后若整个 `Personality`
    /// 也空了（四轴本来就没设），要写回 `None`，不能留一个空的 `[personality]` 段。
    fn update_tags(&self, id: &str, tags: Vec<String>) -> Result<AgentProfile, ProfileError>;

    /// ⭐ **改备注标签** —— 用户给伙伴贴的一句话，纯展示、**不进 system prompt**。
    ///
    /// ## 语义
    ///
    /// - `note: None` ⇒ **清除备注**（不是设成空字符串）
    /// - 超过 200 个码点 ⇒ `NoteTooLong`
    /// - 这个人不存在 ⇒ `NotFound`
    /// - 返回**改完重新读出来的** profile
    ///
    /// ## ⚠️ 跟 `update_nickname` 完全同一个坑
    ///
    /// `legion.toml` 是整文件覆盖写的 ⇒ 必须走 `write_meta_patched`
    /// （读 → 只换 note → 原子写回），否则会静默清空 nickname / personality / avatar。
    fn update_note(&self, id: &str, note: Option<String>) -> Result<AgentProfile, ProfileError>;

    /// ⭐ **改这个 agent 用哪个模型 / 哪个 provider / 什么思考强度**（#612）。
    ///
    /// ## ⭐ 三个字段是一个整体，一次写
    ///
    /// | 字段 | 为什么必须和另外两个一起给 |
    /// |---|---|
    /// | `model` | 只给 model 不给 provider ⇒ 用平台默认 provider 的同名模型，**而不同 provider 必然重名**（`gpt-4o` 谁都有）—— 花钱的账户变了、界面上看不出来 |
    /// | `provider` | 只给 provider 不给 model ⇒ 那个 provider 用哪个模型？没答案 |
    /// | `effort` | 跟 model 绑定的（换模型可能换了支持档位的那一套） |
    ///
    /// ⇒ 拆成三个方法会造出「改了一半」的中间态，而那个中间态**是能跑起来的**
    ///   （用一个谁也不认识的组合去请求上游）。所以一次写。
    ///
    /// ## 语义
    ///
    /// - `None` = **回到平台默认**（不是「设成一个叫 None 的值」）
    /// - 这个人不存在 ⇒ `NotFound`
    /// - 返回**改完重新读出来的** profile（不是把入参回显）
    ///
    /// ## ⚠️ 跟 `update_nickname` 完全同一个坑
    ///
    /// `legion.toml` 是整文件覆盖写的。必须先读 `LegionMeta`、只改这三个字段、
    /// 原子写回 —— 否则会把 `nickname` / `personality` / `avatar` 一起清空（静默的）。
    ///
    /// ## ⚠️ 为什么不在这里校验「模型名存不存在」
    ///
    /// 存储层不该知道「平台现在卖哪些模型」（那要网络 + 登录态，
    /// 而且随时会变）。校验归**IPC 层** —— 那里拿得到 `available-models`，
    /// 也能把「这个模型不在清单里」说成一句用户看得懂的话。
    fn update_model(
        &self,
        id: &str,
        model: Option<String>,
        provider: Option<String>,
        effort: Option<crate::local_server::model_routes::ModelEffort>,
    ) -> Result<AgentProfile, ProfileError>;

    /// 让一个 agent 离开（= 把它的房间整个挪走）。
    ///
    /// ## ⭐⭐ 语义：**移进回收站，不是 `rm -rf`**（2026-10-25 煊定）
    ///
    /// 一个 profile 目录里是 **`memory.redb`** —— 那是这个 agent 的记忆，
    /// 也就是它的**人格**。删掉**不可重建**。
    ///
    /// 项目里已有先例：todo 的删除是**软删除**（`deleted_at`，可 restore，
    /// 「清空废纸篓」也只是再标记一次）。**同一套思路**：
    ///
    /// ```text
    /// 删除 → <root>/../trash/profiles/<id>-<时间戳>/
    /// ```
    ///
    /// ⭐ 判据：**用户数据是用户资产。** 让用户有后悔的机会 ——
    /// 代价只是一个 `rename`，不是 `rm`。
    ///
    /// ⚠️ 这里**不提供「彻底删除」**。要彻底删，让用户自己去删那个目录。
    ///
    /// 返回：回收站里的落点路径（给 UI 用来说「还能找回来」）。
    fn delete(&self, id: &str) -> Result<PathBuf, ProfileError>;

    /// 取某一个（`None` = 没有这个人）。
    ///
    /// 默认实现走 `list()` —— 骨架期数据量小，够用；
    /// 将来 profile 多了可以覆写成直接查目录。
    fn get(&self, id: &str) -> Result<Option<AgentProfile>, ProfileError> {
        Ok(self.list()?.into_iter().find(|p| p.id == id))
    }
}

// ============ agent 运行时（D10 说的那个「门」）============

/// 事件的去处 —— **`create` 时装一次，长期存在**（一般就是壳，它转成 IPC 事件）。
///
/// 用 trait 而不是闭包：实现方能决定"怎么接"（攒起来 / 直接转发 IPC / 记日志）。
///
/// # ⚠️ 2026-10-24：`&mut self` → `&self` + `Send + Sync`
///
/// **这是接 Tauri 时暴露出来的**：`&mut dyn` **不能 `Send`**，
/// 所以事件只能留在调用线程，调用方被迫**阻塞等**（`legion-ides` 为此写了
/// 一整套 channel 桥 + `rt.spawn` 绕法，还专门造了个「电话总机」）。
///
/// 而上游 `ides_core::event::EventSink` 是 **`Send + Sync` + `&self`** ——
/// 事件天然能跨线程直接推到 `app.emit()`。
///
/// ⇒ 改成 `&self` 之后：**channel 桥、阻塞、电话总机全部消失**。
/// 实现方要可变状态就自己上 `Mutex`（那是实现细节，不该由契约替它决定）。
/// **组织关系**的存储 —— 读写 `~/.legion/org.toml`（#360）。
///
/// ## ⚠️ 跟 [`ProfileStore`] 分开，不是懒
///
/// 煊 2026-11-10：
/// > 关系其实应该独自配置。**profile 代表的是这个人本身。
/// > 组织关系是定义组织和那些人在组织里。**
///
/// | 放哪 | 装什么 | 判据 |
/// |---|---|---|
/// | `profiles/<id>/legion.toml` | 昵称 / 个性 | **这个人本身** |
/// | `~/.legion/org.toml` | 部门 / 总管 | **关系** |
///
/// ## ⚠️ 为什么「总管唯一」必须放在一个文件里
///
/// 「全局只有一个总管」是**跨人的约束**。写成每个 `legion.toml` 一个
/// `chief_of_staff = true`，那「两个房间都写 true」在磁盘上**是合法的**，
/// 只能靠代码遍历全部目录去清理 —— 跨文件、不在同一事务、中途失败会出现
/// 两个总管或零个。放进一个文件，**这个约束在结构上就不可能违反**。
///
/// ## 语义
///
/// - **没有 `org.toml`** ⇒ 空组织（**不是错误**）。刚装的 legion 就是这状态。
/// - **文件坏了** ⇒ 实现方应留痕并退回空组织（agent 的人格跟这个文件无关，
///   不该因为它坏了而起不来）。⚠️ 但**必须 log** —— 静默返回空会让
///   「文件坏了」和「还没有组织」长得一模一样。
pub trait OrgStore: Send + Sync {
    /// 读整张分工图。
    fn read(&self) -> Result<crate::org::OrgChart, crate::ProfileError>;

    /// 覆盖写整张分工图（**原子写** —— 先写 `.tmp` 再 rename）。
    ///
    /// ⚠️ 为什么是「整张覆盖」而不是「改一个部门」：
    /// 组织就是**一个 map**（煊：「就是一个 map 而已」），整体读、整体写。
    /// 拆成细粒度 API 反而要处理「改到一半」的中间状态。
    fn write(&self, chart: &crate::org::OrgChart) -> Result<(), crate::ProfileError>;

    /// 文件在哪（给 UI 显示「配置存在哪」/ 测试断言用）。
    fn path_hint(&self) -> Option<std::path::PathBuf> {
        None
    }
}

pub trait AgentEventSink: Send + Sync {
    fn emit(&self, event: AgentEvent);
}

/// ⭐ **agent 运行时** —— 跟 agent 之间的**全部约定**（进出口只有两个）。
///
/// ## ⚠️ 一个 `AgentHost` 管 **N 个** agent —— 它是**管理器**，不是单个 agent
///
/// 「Host」在这里是「**宿主 / 托管方**」的意思，跟这些是同一个用法：
///
/// | | Host 指谁 | 管几个 |
/// |---|---|---|
/// | hypervisor | 宿主机 | 多个 VM |
/// | MCP Host（Claude Desktop） | 宿主应用 | 多个 MCP server |
/// | **`AgentHost`（我们）** | 一个 host 实例 | **多个 agent** |
///
/// 证据就在下面：`create` 每次产出一个 `Handle`（**复数**存在），
/// `run` 按 `handle` 指定「这一次跟哪个 agent 说话」。
/// ⇒ 容器是 `HashMap<Handle, 运行态>`，**不是 `Option<运行态>`**。
///
/// ⚠️ 为什么值得专门写这一段（2026-10-24）：煊看到 `AgentHost` 这个名字，
/// 第一反应是「单一 host」—— **说明这个命名对中文语感确实有歧义**。
/// 名字不改（契约已定 + 有英文先例），但把语义写在门口，省下一个人的误解。
///
/// ## 它现在为什么能设计（虽然还没有 `ides-core`）
///
/// 因为**定的是"约定"，不是"实现"** —— 这正是 legion 一直在用的手法：
///
/// | 层 | 接口 | 真实现 | 假实现 |
/// |---|---|---|---|
/// | 前端 IPC | `IpcAdapter` | `tauri-adapter` | `mock-adapter` |
/// | 住户 | `ProfileStore` | `FsProfileStore` | 测试里的临时目录 |
/// | **agent** | **`AgentHost`** | ⬜ 将来 = `ides-core` | **桩**（`tests/agent_host.rs`） |
///
/// ⇒ **没有 `ides-core` 也能定形状、能验语义**；等它来了**换实现，不动契约**。
///
/// ## ⚠️ 语义是**阻塞**的（有意）
///
/// `run` 调用者视角是"给消息 → 等回复"（煊原话：「run 然后拿到返回值，完事」）。
/// **内部怎么不阻塞是实现的事**（可以起线程 / 用 channel）。
/// **trait 不预设并发模型** —— 这样进程内多实例（D10）怎么调度都行。
///
/// ## ⚠️ 生命周期的第五个口：`destroy`（#1523，2026-12-13 加）
///
/// 原来这里只有四个口、有意不加 `stop` / `destroy`——「没有需求时加了就是猜」。
/// 现在需求来了：**移除一个 agent 到废纸篓**时，必须先卸载它的运行态、放掉
/// `memory.redb` 的文件锁，否则整目录 `rename` 会失败（Windows `os error 5`）。
/// ⇒ 兑现当年那句「将来真需要再加一个方法」——只加 [`AgentHost::destroy`] 这一个口，
///   不重构前四个。跟 `abort` 的分工：`abort` 只打断当前一轮、实例还在；
///   `destroy` 是**终止实例本身**、释放它持有的全部资源（含 redb）。
pub trait AgentHost {
    /// 一次实例化产出的把手（实现自己决定是什么：id / `Arc<Agent>` / …）
    type Handle;

    /// ① **实例化** —— 组装并起一个 agent（[`AgentSpec`] 见下），**并装好事件出口**。
    ///
    /// ⚠️ `sink` 在这里给，不是每次发消息给 —— 这是**上游的模型**
    /// （`Agent::with_event_sink` 是 builder，装一次）。
    /// 好处：事件出口跟 agent 同生命周期，**不会出现「这一轮还没收完、下一轮就来了」的串台**。
    fn create(
        &self,
        spec: &AgentSpec,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<Self::Handle, HostError>;

    /// ② **投一条消息，立刻返回** —— **不等回复**。
    ///
    /// 回复（逐字 / 工具调用 / 终态）全部经 `create` 时装的 `sink` 冒出来。
    ///
    /// # ⚠️ 为什么不是 `run(...) -> Result<Reply>`
    ///
    /// 旧签名**强制调用方阻塞到 turn 结束**。但：
    /// - 前端是事件驱动的（`agent:stream` 一条条收），本来就不等
    /// - 上游 `AgentRuntime::submit` 就是「立刻返回，不等回复」
    /// - 阻塞还带来一串并发症（放哪个线程？会不会冻 UI？）
    ///
    /// ⇒ **没人需要那个返回值**，它只是把异步模型压成同步的代价。
    ///
    /// agent loop 怎么跑、怎么调工具 —— **已经在里面了**（那是内核的事，legion 不管）。
    ///
    /// # ⭐ `input` 而不是 `message: &str`（#292 / #276，2026-11-10）
    ///
    /// 旧签名收 `&str`，语义被**写死成「用户说的」**（适配层里直接
    /// `Input::user(message)`）。但界面上有一些消息不是用户打的字 ——
    /// 最典型的就是「继续」按钮：**人点的，但没打这个字**。
    ///
    /// 如果它被当成用户消息，聊天记录里会**多出一条用户没打过的用户气泡**
    /// （上游 `ctx.rs` 的 `push_abort_notice` 注释原话：
    /// 「前端靠 origin 决定不把它画成用户气泡」，说明这个坑踩过）。
    ///
    /// ⇒ 「谁说的」升为**契约的一部分**，见 [`crate::domain::input::Input`]。
    ///
    /// # ⚠️ 为什么是 `impl Into<Input>` 而不是 `Input`
    ///
    /// `From<&str> for Input` 把裸字符串解释成「用户说的」——
    /// 于是**所有老调用点（30+ 处测试与壳）一行都不用改，语义也完全不变**。
    /// 要发注入消息就得显式写 `Input::system(..)`，**歧义留给写的人，不留给猜的人**。
    ///
    /// 代价：本 trait 因此**不再是 object-safe**（不能 `dyn AgentHost`）。
    /// 当前全仓没有 `dyn AgentHost` 用法（宿主是具体类型 `Arc<IdesAgentHost>`）
    /// ⇒ 现在零成本。**将来真要 dyn，改回具体 `Input` + 全调用点补
    /// `Input::user(..)` 即可**，不是死路。
    fn submit(&self, handle: &Self::Handle, input: impl Into<Input>) -> Result<(), HostError>;

    /// ③ **有没有 turn 正在跑** —— UI 状态展示读这个。
    ///
    /// ⚠️ 上游原话（`AgentRuntime::is_busy`）：
    /// 「**不要靠事件维护** —— 万一 `Done` 因为任何原因没发出去，
    /// 靠事件重建的状态会永久失真；这里读的是内核的真实状态。」
    ///
    /// ⇒ 壳在前端问「它在忙吗」时**直接转发**，别自己拿事件拼一个。
    fn is_busy(&self, handle: &Self::Handle) -> bool;

    /// ④ **打断当前这一轮**（用户按 STOP）—— **立刻返回**，不等收尾。
    ///
    /// # 语义：只是「请求打断」，不是「已经停了」
    ///
    /// 内核在**下一个检查点**才会发现这个请求，然后收尾并 emit `Done`
    /// （`end_reason = aborted`）。所以：
    ///
    /// | 谁 | 该信什么 |
    /// |---|---|
    /// | 这个方法 | 只表示「请求送到了」，**不代表 turn 已经结束** |
    /// | UI | 等 `Done` 事件才把「生成中」转成终态 |
    ///
    /// ⚠️ **别在调用后自己把 UI 置成「已停止」** —— 那会跟真实状态打架
    /// （turn 可能还要跑几十毫秒收尾，期间还有增量涌出来）。
    /// 判据：**状态由事件驱动，不由命令的返回驱动。**
    ///
    /// # 什么都不做也算成功
    ///
    /// 当前没有 turn 在跑时调用 ⇒ 上游 `abort()` 就置个标志，下一轮开始会复位。
    /// **不报错** —— 「按了 STOP 但正好已经跑完了」是正常竞态，不是错误。
    fn abort(&self, handle: &Self::Handle) -> Result<(), HostError>;

    /// ⑤ **卸载一个 agent 的运行态**（#1523）—— 停掉它的后台循环、放掉
    ///   `memory.redb` 文件锁，并从宿主表里摘掉它。
    ///
    /// # 用在哪
    /// 移除 agent 到废纸篓的**前置步骤**：必须先 `destroy`，再 rename profile 目录。
    /// 顺序反了就会撞文件锁（`Database already open` / Windows `os error 5`）。
    ///
    /// # 语义（实现方必须兑现）
    /// - **返回即资源已释放**：调用方据此确信此刻可以安全 rename / 删目录。
    ///   `abort` 是「请求打断、立刻返回」，`destroy` 反过来是**等收尾完成才返回**。
    /// - **幂等**：没有这个 agent（没建过 / 已卸载）⇒ 返回 `Ok(())`，不报错。
    ///   移除场景里「它从没预热过」是正常竞态，不是错误。
    /// - ⚠️ 停机后**不要再 `submit`** —— 循环已经不在了，消息只会躺在队列里。
    ///
    /// # 同步签名，内部怎么等由实现方定
    /// 上游的停机接口是 async（`shutdown_ref(&self)`），但本 trait 是同步契约
    /// （调用方在 tauri 命令、agent 工具执行体里，不能要求它们改 async）。
    /// ⇒ 实现方自己起 runtime 驱动那个 async 停机；**别复用宿主的 runtime**
    ///   （移除可能从 agent 自己的执行体发起，在宿主 runtime 里再 `block_on` 会 panic）。
    fn destroy(&self, handle: &Self::Handle) -> Result<(), HostError>;
}

/// ⭐ **调一个工作台的工具** —— 工作台工具执行体跟 MCP 连接之间的那层。
///
/// ## 为什么需要它（2026-11-02，A 方案第一步撞上的）
///
/// 两边的**依赖方向和借用性都反着**：
///
/// | 谁 | 在哪 | 签名 |
/// |---|---|---|
/// | `McpManager::call_tool` | Tauri 层（`Arc<Mutex<McpManager>>`） | `&mut self` |
/// | `Tool::call`（工作台工具的执行体） | `legion-ides` | `&self` |
///
/// 而 `legion-ides` **不许 import tauri**（依赖方向只能 tauri → ides → core）。
/// ⇒ 中间垫一个 trait：**core 定契约，Tauri 实现**。
///
/// ## ⭐ 2026-11-22（#812）：实现那一侧不再是「上锁 + `call_tool`」
///
/// 上表写的是**借用性**的问题，它没变（`McpManager::call_tool` 仍然要 `&mut self`）。
/// 但现在 Tauri 实现走的是 [`crate::mcp::manager::call_tool_shared`]：
/// **短锁拿句柄 → 锁外调 → 需要时短锁救一次**。
///
/// 为什么非改不可：`Arc<Mutex<McpManager>>` 是**全平台一把**的锁，而这次调用是一次
/// 真往返（HTTP 与 stdio 都最长 `HTTP_TIMEOUT_GLOBAL` / 120s，见 #857）。拿着整把锁做，一个 server 不吭声就把
/// 所有人的 MCP 操作（别人的工具调用、`list`、HUD 态势）一起排住。
///
/// ⇒ 判据：**这个 trait 的实现里不该出现 `.lock()` 跨着网络调用**。
///   壳那边有一条静态闸门盯着（`legion-webui/src-tauri/src/main.rs` 的 `mcp_lock_gate`）。
///
/// 这是 legion 已经用了三次的**同一手法**（见本文件抬头那张表），不是新机制。
///
/// ## ⚠️ 为什么 `&self` 而不是 `&mut self`
///
/// 同 [`AgentEventSink`] 的理由：契约**不预设并发模型**。
/// 实现方要可变状态就自己上 `Mutex`（那是实现细节）——
/// 定成 `&mut` 会把它传染给每一个调用方（`Tool::call` 就只能是 `&mut` 了）。
///
/// ## ⚠️ 为什么是**同步**签名
///
/// `legion-core` 故意不引 `tokio` / `async-trait`（契约是纯同步的，桥只存在于适配层）。
/// 调用方（`WorkbenchTool::call`，是 `async`）自己用 `spawn_blocking` 包 ——
/// MCP 调用可能几百毫秒到几秒，**不能阻塞执行器线程**。
///
/// ## ⚠️ 为什么参数要 `server_id`
///
/// [`ToolDescriptor`] 只有 name / description / input_schema，**没有「我属于哪个 server」**。
/// 工作台工具平铺进 `ToolSet` 之后，这个信息只能在构造时绑死（同 `FsScope` 的手法）。
pub trait WorkbenchCaller: Send + Sync {
    /// 调 `server_id` 这个 server 的 `tool`，参数是原样的 JSON。
    ///
    /// 返回的是 MCP 的 `CallToolResult` **原样**（不在这里揉成人类可读文本）——
    /// 怎么呈现是 agent 的事，中间层不该替它决定。
    fn call_tool(
        &self,
        server_id: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, crate::domain::mcp::McpError>;
}

// ============================================================================
// 「打开一个网址」—— 壳注入（#1615）
// ============================================================================

/// **用系统默认浏览器打开一个网址** —— `legion_mcp action=auth` 拿到授权地址之后要的那一下。
///
/// # 为什么是 port（core 定 trait、壳实现）
///
/// 能开浏览器的只有壳（`tauri_plugin_opener`），而 `legion-ides` 不许 import tauri。
/// 手法同 [`WorkbenchCaller`]：**契约在 core、实现在壳、测试用假的**。
///
/// # ⚠️ 它在做什么、不在做什么
///
/// 它**只**把地址递给系统 —— 登录态与「同意」永远发生在浏览器里、由人点
/// （「agent 发起 ≠ 同意」，见 `mcp::oauth` 的头注释）。
/// 返回 `Err` 不算授权失败：调用方还要把 url 原样交给用户自己复制。
pub trait UrlOpener: Send + Sync {
    /// 用系统默认浏览器打开 `url`。返回 `Err` = 没打开（原因给人看）。
    fn open_url(&self, url: &str) -> Result<(), String>;
}

// ============================================================================
// 后台任务的通知出口（issue #495 阶段 ①）
// ============================================================================

/// **后台任务跑完了，告诉 agent 一声**。
///
/// ## 为什么需要这个 port（而不是直接用 `AgentHost::submit`）
///
/// [`AgentHost`] 的 `submit` 签名是：
///
/// ```text
/// fn submit(&self, handle: &Self::Handle, input: impl Into<Input>) -> Result<(), HostError>;
/// ```
///
/// `impl Into<Input>` 让这个 trait **不是 object-safe** —— `ports.rs` 里
/// `AgentHost::submit` 的文档自己写了这件事。
///
/// ⇒ **后台线程不能持 `Arc<dyn AgentHost>`**。而进程结束是在后台线程里发生的
/// （我们不可能也不应该阻塞在工具调用里等它）。
///
/// 所以这里开一个**只做一件事**的小 port：
///
/// - 实现方在 `legion-ides`（内部转成 `host.submit(&id, Input::system(text))`）
/// - 假实现只要记下「收到了什么」，测试里能断言「通知确实发了」
/// - [`crate::processes`] 不认识 `AgentHost`，依赖方向干净
///
/// ## ⚠️ 只在**结束时**通知，不做中间进度
///
/// 煊 2026-11-14 下午拍的：**中间进度太频繁会打断 agent 正在做的工作。**
///
/// ⇒ 现在只实现「跑完了 / 挂了」这一条。签名留了 `ProcessNotice` 这个
/// 枚举形状 —— 将来真要加「进度」是加一个变体，不是改方法签名。
///
/// ⚠️ 但**别提前加**。真第二个使用者出现之前不抽（legion 自己的纪律）。
pub trait ProcessNotifier: Send + Sync {
    /// 一个后台进程**结束了**。
    ///
    /// ## 谁调它
    ///
    /// - [`crate::processes::stop`]（我们主动停的）
    /// - 后台 wait 线程（它自己退出的）
    /// - [`crate::processes::close_all`]（宿主退出 —— ⚠️ 这时**不该**通知，
    ///   因为整个进程都要没了，见 §4.1 的讨论）
    ///
    /// ## ⚠️ 实现方必须**不阻塞**
    ///
    /// 调用点在后台线程 / 持锁的路径上。实现里只该做「投递」，不该做 IO 等待。
    fn finished(&self, agent: &str, notice: ProcessNotice);

    /// 一个后台进程**还在跑，但跑太久了**（issue #692）。
    ///
    /// ## 为什么它是一个单独的方法，不是 `finished` 的一个变体
    ///
    /// 「结束了」和「还在跑」是**两件不同的事**，而且后果完全不同：
    ///
    /// | | `finished` | `stalled` |
    /// |---|---|---|
    /// | 名字是否成真 | 任务真的结束了 | 任务**没**结束 |
    /// | agent 该做什么 | 去取输出 | **自己判断**（停 / 继续等 / 不管） |
    /// | 平台的态度 | 告知结果 | **只提醒，绝不替它决定** |
    ///
    /// 合成一个方法的话，实现方就得在内部再分支一次，而且
    /// 「`status` 是 `Running` 还发结束通知」这件事看起来就像 bug。
    ///
    /// ## ⚠️ **oneshot** —— 一个任务一辈子只会调一次
    ///
    /// 去重不靠实现方，靠 [`crate::processes::registry`] 里那个 `stall_notified` bool
    /// （在同一个锁内置位）。实现方不需要自己防重。
    ///
    /// ## ⚠️ 实现方必须**不阻塞**（同 `finished`）
    fn stalled(&self, agent: &str, notice: ProcessStall);

    /// 投递一条**自带文案**的通知（issue #221 watchdog）。
    ///
    /// ## 为什么单独开一个方法，不复用 `finished`
    ///
    /// `finished` 的文案在 [`ProcessNotice::message`] 里写死成「后台任务结束」，
    /// 而 watchdog 要说的是「条件达到了 / 超时 / 失败」——语义不同。
    /// 让 watchdog 自带文案、走这个方法，[`ProcessNotice`] 一字不动，
    /// bash / cron 的现有通知零回归。
    ///
    /// ## ⚠️ 默认空实现是刻意的
    ///
    /// 现存的实现（3 个测试 Fake + stall_probe + HostProcessNotifier）
    /// 大多不关心 watchdog ⇒ 给默认实现，它们一行不用改。
    /// 生产环境只有 `HostProcessNotifier` 覆盖它去 `submit(Input::system(text))`；
    /// watchdog 的测试自己造 Fake 断言收到了通知。
    ///
    /// 实现方必须**不阻塞**（同 `finished`：调用点在后台线程）。
    fn notify(&self, agent: &str, text: String) {
        let _ = (agent, text);
    }
}

// ============================================================================
// watchdog 的 MCP tool 探针：调一次 tool（#1645）
// ============================================================================

/// **watchdog 的 tool 探针要用的调用口** —— 宿主替 agent 反复调一个 MCP tool，
/// 命中才叫醒 agent。
///
/// ## 为什么单开一个 port，不复用 [`WorkbenchCaller`]
///
/// | | [`WorkbenchCaller`] | 这个 |
/// |---|---|---|
/// | 谁在用 | 工作台工具执行体（`Tool::call`） | watchdog 的轮询线程 |
/// | 授权 | 调用方已过 toolset 门（attach 了才有那个 tool） | **没有 toolset 门** —— 宿主进程内直调，得在这里自己判（公共 / 本人 attach 的，见 `legion-ides::watchdog_probe::authorize`） |
/// | 失败怎么分 | 一律 `McpError` | 要分「永久失败 → 终局」/「这一拍没成 → 下一拍再试」 |
///
/// 授权判据住在实现层（`legion-ides`）：谁 attach 了什么（`McpRegistry`）只有那里知道；
/// `processes::watchdog` 不认识 `McpRegistry`。
///
/// ## ⚠️ 必须**同步**（同 [`WorkbenchCaller`] 的理由）
///
/// watchdog 的轮询驻在自己的 `std::thread` 里；MCP 层 `call_tool_shared` 也是同步的。
/// 「锁只在短活上持有」那条纪律由实现方负责 —— 不许 `.lock()` 跨着网络调用。
pub trait McpProbeCaller: Send + Sync {
    /// 调 `server` 的 `tool`，`args` 原样传给 MCP。
    ///
    /// 返回的是 MCP `CallToolResult` **原样**（怎么呈现、怎么匹配是 watchdog 的事）。
    fn call_tool(
        &self,
        server: &str,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, ProbeCallError>;
}

/// 探针这一拍**为什么没拿到结果** —— 分两类，因为处置完全不同。
///
/// ⚠️ 靠**类型**分，不靠文案匹配（同 `McpError::is_timeout` 那条纪律）：
/// 改一个字不该静默改变「是终局还是接着等」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeCallError {
    /// **永久性失败**（没权限 / 没这个 server / 没这个工具 / 要登录……）
    /// ⇒ watchdog 直接走失败终局，别白等 timeout。
    Fatal(String),
    /// **这一拍没拿到**（超时 / 传输抖动）
    /// ⇒ 当未命中，下一拍接着试。
    Transient(String),
}

/// 一个后台进程结束时，agent 需要知道的最小事实集。
///
/// ## ⚠️ 这里**故意不带输出全文**
///
/// 输出走 [`crate::processes`] 的双游标（阶段 ③）。通知只负责说
/// 「它结束了，你自己去取 / 或者这是摘要」。
///
/// 理由：`Input::System` 是**一条注入消息**，塞几 MB 输出进去会把上下文撑爆。
/// hermes 那边截到 4000 字节，我们这里让工具层决定塞多少（阶段 ②/③），
/// 这个类型只管事实。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessNotice {
    /// 哪个进程（agent 拿这个去 `process_output` 取增量）
    pub id: String,
    /// 人类的短名（`npm run dev`）—— 消息里要能一眼认出是哪个任务
    pub name: String,
    /// 哪一类（bash / watchdog / cron / subagent）
    ///
    /// ⚠️ **它在这，不是 `message()` 的参数**（阶段 ④ 改的）。
    /// 原来让调用方把 kind 传给 `message(kind)` —— 那是**两个地方各知道一次**
    /// 「这是什么类型的任务」，迟早传错一个（而传错了没人能发现：
    /// 消息会照样发出去，只是把 cron 说成 bash）。
    pub kind: crate::processes::ProcessKind,
    /// 结束了没有 / 怎么结束的
    pub status: crate::processes::ProcessStatus,
    /// 跑了多久（秒）
    pub elapsed_secs: u64,
}

impl ProcessNotice {
    /// 拼成给 agent 看的一句话。
    ///
    /// ## ⚠️ 为什么文案在 core 而不是在工具层
    ///
    /// 四个 kind（bash / watchdog / cron / subagent）都要发这条通知。
    /// 文案放工具层 ⇒ 四份，迟早漂。放这里 ⇒ 一处。
    ///
    /// `kind` 的差异通过 [`crate::processes::ProcessKind::label`] 带进来 ——
    /// 从 `self.kind` 取，不由调用方传。
    pub fn message(&self) -> String {
        format!(
            "【后台{}结束】{} —— {}，耗时 {} 秒。\n取输出：`process_output`（id: {}）",
            self.kind.label(),
            self.name,
            self.status.label(),
            self.elapsed_secs,
            self.id
        )
    }
}

/// 一个后台进程**还在跑、但跑太久了** —— agent 需要知道的最小事实集（issue #692）。
///
/// ## ⚠️ 它**没有** `status` 字段
///
/// 跟 [`ProcessNotice`] 的关键差别。`ProcessNotice::status` 回答「它怎么结束的」，
/// 而这个类型的全部前提就是「**它没有结束**」。带一个恒为 `Running` 的字段
/// 只会让读者去找「那什么时候是别的值」。
///
/// ## ⚠️ 文案只给事实，**不下判断**
///
/// `types.rs` 里写死了一条纪律：[`crate::processes::ProcessStatus`]
/// **不回答**「它是不是卡死了」。而一个 `npm run dev` 静默半小时
/// **完全正常**。
///
/// ⇒ 这条消息里**不许出现**「卡住 / 卡死 / 可能挂了 / 建议终止」这类判断，
/// 只报三个能对账的数：跑了多久、最后一次输出是什么时候、agent 当初给的阈值是多少。
/// 判断留给 agent —— 它知道自己起的是什么命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessStall {
    /// 哪个进程（agent 拿这个去 `process_stop` / `process_output`）
    pub id: String,
    /// 人类的短名（`npm run dev`）
    pub name: String,
    /// 哪一类（bash / watchdog / cron / subagent）
    pub kind: crate::processes::ProcessKind,
    /// 已经跑了多少秒
    pub elapsed_secs: u64,
    /// agent 当初给的阈值（秒）—— 文案要说「超过了你给的 N」
    ///
    /// ⚠️ 必须带上：不带的话 agent 会以为是平台自己随手定的一个数，
    /// 而不知道「这个数是我自己设的」⇒ 它就不会去调整它。
    pub notify_after_secs: u64,
    /// 最后一次输出是什么时候（RFC3339，`None` = 从来没出过任何输出）
    ///
    /// ⚠️ **软观测** —— 这是判断「它是不是真不动了」唯一可用的信号，
    /// 但它本身证明不了任何事（`types.rs` §4.3）。
    pub last_output_at: Option<String>,
}

impl ProcessStall {
    /// 拼成给 agent 看的一段话。
    ///
    /// ## 文案的三条决定
    ///
    /// 1. **先给三个数**（跑了多久 / 最后输出什么时候 / 你给的阈值）——
    ///    这是 agent 判断的全部依据，要排在前面
    /// 2. **明说「没有出错，也不是被停掉了」** —— 否则 agent 会以为任务挂了，
    ///    跑去做没用的事（比如重新起一个）
    /// 3. **告诉它下次怎么关掉** —— 不说这句的话，它的反应会是
    ///    「被提醒 → 杀掉 → 下次照起」，而不是「这次就该加 null」
    pub fn message(&self) -> String {
        let last_output = match &self.last_output_at {
            Some(t) => format!("最后一次输出在 {t}"),
            None => "它到现在**一个字节都没输出过**".to_string(),
        };

        format!(
            "【后台{}还在跑】{} —— 已运行 {} 秒，{last_output}。\n\
             没有出错，也不是被停掉了 —— 只是超过了你起的时候给的 {} 秒。\n\
             要停：`process_stop`（id: {}）；要看它现在在干嘛：`process_output`。\n\
             ⚠️ 我不知道它是不是该结束了 —— 这一点只有你能判断。\
             如果它本来就该一直跑，下次起的时候加 `notify_after_secs: null`，我就不会再叫你了。",
            self.kind.label(),
            self.name,
            self.elapsed_secs,
            self.notify_after_secs,
            self.id
        )
    }
}

// ============ agent 管理（工具的写侧）============

/// 新建一个 agent 的输入 —— **工具侧**的形状。
///
/// ⚠️ 跟 [`ProfileStore::create`] 的参数**一一对应**，不是另一套语义：
/// 这一层只负责「把工具的参数原样抬到壳里」，校验全在 core 的 store 里。
#[derive(Debug, Clone, PartialEq)]
pub struct AgentDraft {
    /// 目录名 = 身份。⚠️ **定下就永远不能改**（它已经进了记忆）
    pub id: String,
    /// 显示名。**必填**（工牌和左上头像都取它）
    pub nickname: String,
    /// 个性底色（出生纸）。`None` = 没设定，**不编默认值**
    pub personality: Option<crate::domain::Personality>,
    /// 真模型名（不是逻辑名）。`None` = 平台默认
    pub model: Option<String>,
    /// 模型属于哪个 provider。`None` = 平台默认
    pub provider: Option<String>,
    /// 思考强度。`None` = 平台默认
    pub effort: Option<crate::local_server::model_routes::ModelEffort>,
}

/// 改一个 agent 的**可改字段** —— `None` = 不改这一项。
///
/// ## 为什么没有 `id` / `personality` / `avatar`
///
/// - `id`：**永久不做**（`ProfileStore` 的定案，它是身份）
/// - `personality`：出生纸，创建后锁死（`docs/design.md`「能改的是昵称」）
/// - `avatar`：这一版**故意不给**（形状是一份嵌套 JSON：path + 眼睛 + 颜色，
///   让 agent 拼它等于让它画头像；人想要就自己在界面上换）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentPatch {
    pub nickname: Option<String>,
    /// **全量替换**（空数组 = 清空）—— 跟 `update_tags` 的语义一致
    pub tags: Option<Vec<String>>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub effort: Option<crate::local_server::model_routes::ModelEffort>,
}

impl AgentPatch {
    /// 一个字段都没给 ⇒ `true`。执行体拿它拦「空 update」——
    /// 静默成功的空操作会让 agent 以为改了什么。
    pub fn is_empty(&self) -> bool {
        self.nickname.is_none()
            && self.tags.is_none()
            && self.model.is_none()
            && self.provider.is_none()
            && self.effort.is_none()
    }
}

/// 移除一个 agent 的结果 —— 回收站里的落点（给「还能找回来」一个可查的事实）。
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRemoval {
    pub id: String,
    /// `<legion>/trash/profiles/<id>-<时间戳>/`
    ///
    /// ⚠️ **给 agent 看的不是这个路径**（技术细节不上 UI）——
    /// 它只该知道「移走了、可找回」，路径留给排查和后端日志。
    pub trash: std::path::PathBuf,
}

/// **agent 管理**的写侧 —— 工具的「创建 / 修改 / 移除」够不到的副作用都在这。
///
/// # 为什么必须是 port（不是工具自己动手）
///
/// 工具执行体跑在 `legion-ides`（agent 进程内），它够得到 `FsProfileStore`，
/// 但**够不到三件必须一起发生的事**：
///
/// | 副作用 | 不做会怎样 |
/// |---|---|
/// | **重载路由表**（#654） | 新建的 agent **发不出消息**，必须重启才自愈 |
/// | **写组织收尾**（#1102） | 删掉的人还挂在 `org.toml` 里 ⇒ 总管指向死人 |
/// | **通知界面**（`domain:changed`） | 用户开着「伙伴」页看不见 agent 的改动 |
///
/// 这三件事都住在壳里（`AppHandle` / 路由表全局状态），
/// 而 `legion-core` **不碰 tauri** ⇒ 只能用 port 倒过来。
///
/// # `None` 的语义（装配层）
///
/// `None` = **这个环境没有 agent 管理能力**（测试 / 探针 / 命令行）⇒
/// `legion_toolset` **一条都不装**。装一个一调就报「不能用」的空壳
/// 比不装更糟（同 `legion_mcp` 的判据）。
pub trait AgentAdmin: Send + Sync {
    /// 全部 agent 的完整档案（不是只有 id / 昵称 —— 改之前要看得见现状）。
    fn list(&self) -> Result<Vec<AgentProfile>, String>;

    /// 建一个（目录 + `legion.toml`）。id 重名 ⇒ 报错，**绝不覆盖**。
    fn create(&self, draft: AgentDraft) -> Result<AgentProfile, String>;

    /// 改可改字段。**至少一项**（`AgentPatch::is_empty()` 由调用方拦）。
    fn update(&self, id: &str, patch: AgentPatch) -> Result<AgentProfile, String>;

    /// 移进回收站（不是 `rm -rf`）。**不能是总管**——那条由实现方拦（它看得见组织）。
    fn delete(&self, id: &str) -> Result<AgentRemoval, String>;
}
