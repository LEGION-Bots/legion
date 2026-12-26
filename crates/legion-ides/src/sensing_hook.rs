//! **SensingHook** —— 把感知层的内容注入对话（issue #145）。
//!
//! ## 它做什么（就三步）
//!
//! ```text
//! ① 遍历所有 sensor 读一遍
//! ② 拼成纯内容（legion_core::sensing::compose）
//! ③ ctx.push_tail(TailBlock::new("perception", .., TailLifetime::Turn))
//! ```
//!
//! ⚠️ **就这三步。** 别在这里加判断 —— 判断都在 sensor 里（纯函数，好测）。
//!
//! ## ⭐⭐ 为什么是 `push_tail` 而不是 `push_section`（ides-core#63 / PR #70）
//!
//! ### 改之前：它住在 system prompt 里，是**最后一块**
//!
//! ```text
//! system = base → SELF → 经历 → recall → perception
//!                                           ^^^^^^^^^^ 每轮排最后
//! ```
//!
//! 看起来「它后面没东西了，损失只有它自己」。⚠️ **但真实代价是：
//! `perception` 拿到的是一整段 system，它一变，从它开始往后的全部缓存作废。**
//! 而在 #63 之前，recall 每轮在变 ⇒ 整个 system 早就 0% 命中了。
//!
//! ### 改之后：它住在 tail，system 可以完全冻结
//!
//! ```text
//! system  = base → SELF                      ← 天级才变，可以整天命中
//! messages= [hist][本轮 input]  +  tail        ← tail 排在 input 之后
//!                                   ↑ perception 在这里
//! ```
//!
//! `tail` 由 `TurnCtx::for_request()` 在**发请求时**拼进视图，**不进 `messages`** ⇒
//! 不落盘、不进 raw、`own_messages()` 看不到它。
//!
//! ### ⭐ 位置为什么是「钉在 input 之后」而不是「拼在末尾」
//!
//! 这是实测出来的（四种形状算公共前缀）：
//!
//! | 形状 | iter1↔iter2 公共前缀 |
//! |---|---|
//! | **拼在末尾** | **4 / 6 条** —— 断在 `tail` vs `assistant` |
//! | **钉在 input 之后**（现在这个） | **6 / 6 条** —— iter1 整体是 iter2 的前缀 |
//!
//! 原因：`messages` 在 turn 内持续增长（`exec_tools` 之后 push assistant + tool），
//! 拼在末尾的 tail 会被推到后面去 ⇒ **tail 每个 iter 都全价重算。**
//!
//! `tail_at` 由 core 在 `begin_turn` 里记下，之后一个字不改 —— 这里不用操心。
//!
//! ## ⭐ 幂等是**内核给的**，不用自己防
//!
//! `ides-core` 的 system prompt 是**结构化**的（`SystemPrompt = base + sections`），
//! `push_section(name, content)` 的语义是：
//!
//! > **同名 ⇒ 替换内容，位置不动；不同名 ⇒ 追加。**
//!
//! ⇒ 同一个块注入两次**只有一份**。所以这里**不需要**「记住上一次渲染过没」那种状态。
//! （`tests::does_not_accumulate_within_one_turn` 钉住这个假设 ——
//! 内核若改成 append，那条会红。）
//!
//! ## ⚠️ 挂 `TurnStart`，不挂 `PerIteration`
//!
//! 虽然同名替换不会累积，但**每轮只需一次**：
//! 一轮只有几秒到几十秒，「时间在 turn 中途变」没有信息量。
//!
//! 而且 `begin_turn` 每轮 `TurnCtx::new(..., system_prompt.clone())` ⇒ 全新 ctx，
//! 天然不跨轮残留。
//!
//! ## ⚠️⚠️ 块名有校验，写错了会**静默失败**
//!
//! `SystemPrompt::put()` 里：
//!
//! ```text
//! is_valid_name: 非空 && len <= 64 && 每个字符 ∈ [A-Za-z0-9_-]
//! 不合法 ⇒ debug_assert!（dev/test 炸）+ 返回 false（release 静默不插）
//! ```
//!
//! ⇒ **release 下名字写错 = agent 永远瞎着，且没有任何报错。**
//! 所以这里**必须检查返回值并 warn**（见 [`SensingHook::apply`]）。
//! 名字本身是常量 `"perception"`，合法。
//!
//! ## ⚠️ 失败怎么办
//!
//! | 情况 | 处理 |
//! |---|---|
//! | 某个 sensor 读不到 | 它自己返回空（`core` 侧已 log），这里照常拼剩下的 |
//! | **全部 sensor 都空** | **完全不注入**（`compose` 返回 `None`）—— 不塞空块 |
//! | `push_section` 返回 false | ⚠️ **warn**（名字非法/内容空）—— 这是唯一的静默失败点 |
//!
//! ## ⚠️ 名字必须唯一
//!
//! `Hooks::add` 是**按名字静默覆盖**的 —— 同名会顶掉前一个，且**不报错**。
//! `chat_log_hook.rs` 里踩过（两个实例得叫 `chat-log-start` / `chat-log-end`）。
//!
//! `tests::hook_name_is_stable` 钉住这个名字，改它等于改契约。

use std::sync::Arc;

use async_trait::async_trait;
use ides_core::ctx::{TailBlock, TailLifetime, TurnCtx};
use ides_core::hook::Stage;
use ides_core::Hook;
use legion_core::sensing::{
    compose, BuildSensor, HostnameSensor, LegionSensor, PlatformSensor, Reading, Sensor, TimeSensor,
};

/// ⭐ 注入用的块名。
///
/// ⚠️ 必须是 `[A-Za-z0-9_-]`（内核 `is_valid_name` 的规则），且**全局唯一**
/// —— 和别人用同名会互相替换内容。
const SECTION_NAME: &str = "perception";

/// 感知注入 hook。
pub struct SensingHook {
    /// ⚠️ **顺序 = 输出顺序**。
    ///
    /// 调用方负责把**稳定的放前面、易变的放后面**（prompt caching 是前缀匹配，
    /// 前面的行一变，后面全部重算）。这里刻意**不自动排序** —— 那是加机制，
    /// 而且排序规则藏在代码里，读的人看不见。
    sensors: Vec<Arc<dyn Sensor>>,
}

impl SensingHook {
    /// 用给定的 sensor 列表构造（**顺序即输出顺序**）。
    pub fn new(sensors: Vec<Arc<dyn Sensor>>) -> Self {
        Self { sensors }
    }

    /// 第一批默认 sensor（顺序按「稳定 → 易变」排好）。
    ///
    /// | 顺序 | sensor | 为什么在这个位置 |
    /// |---|---|---|
    /// | 1 | `legion` | **整个进程一个值**（#283） |
    /// | 2 | `build` | **这一份二进制一个值**（#963）—— 编出来就定死，进程内不变 |
    /// | 3 | `platform` | 一辈子不变 |
    /// | 4 | `hostname` | 一辈子不变（进程内缓存） |
    /// | 5 | `time` | **每分钟变** → 靠后 |
    ///
    /// ⚠️ `build` 跟 `legion` 排在一起的理由：两个都是「**我是谁**」（版本 / 哪一份代码），
    /// 而且**都只在换了二进制时才变** —— 进程活着期间一个字符都不动 ⇒ 前缀最稳。
    ///
    /// ⚠️ `session-focus` 需要 agent 身份和状态源，所以**不在**这里 ——
    /// 装配方自己构造并用 [`Self::with_session_focus`] 追加到末尾。
    /// ⚠️ **不含路径** —— 身份锚（`host.rs::whereabouts`）已经给了
    /// 「你的家 / 本体 / 资料库 / 平台根」，而且给的是 agent 视角。
    /// 感知再报 `cwd`（进程从哪启动）会跟它打架，见 `sensing.rs` 模块文档。
    pub fn default_sensors() -> Vec<Arc<dyn Sensor>> {
        vec![
            Arc::new(LegionSensor),
            Arc::new(BuildSensor),
            Arc::new(PlatformSensor),
            Arc::new(HostnameSensor),
            Arc::new(TimeSensor),
        ]
    }

    /// 在 **`time` 之前**插入 `agent-info`（同事通讯录，#354）。
    ///
    /// ## ⚠️ 为什么不能 append 到末尾
    ///
    /// 同 [`Self::with_mcp`] 那条理由：prompt caching 是**前缀匹配**。
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `platform` / `hostname` | 一辈子不变 |
    /// | `mcp` | 开关 tab 时变 |
    /// | **`agent-info`** | **加 / 删 agent 才变** |
    /// | `time` | **每分钟变** |
    ///
    /// ⇒ 通讯录必须排在 `time` **前面**。排后面的话，每分钟 time 一变，
    /// 它之后就跟着重算 —— 明明没人加进来。
    pub fn with_agent_info(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        Self::insert_before_time(sensors, sensor)
    }

    /// 在 **`time` 之前**插入 `agent-level`（自己的等级，#528）。
    ///
    /// ## ⚠️⚠️ 排 `time` 之前的理由要说准
    ///
    /// **不是**「几十条才变一次」—— 那一行带了精确条数，**这个理由不成立**：
    /// `160/250` 在**有 REM 被提炼的那一轮**就变。
    ///
    /// 正确的说法：**它只在有记忆被提炼的那轮变，比 `time` 的每分钟一次稀疏。**
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `platform` / `hostname` | 一辈子不变 |
    /// | `agent-info` | 加 / 删 agent 才变 |
    /// | **`agent-level`** | **有记忆被提炼的那轮**（比每分钟稀疏） |
    /// | `time` | **每分钟变** |
    ///
    /// 写错理由的后果：下一个人看到这行会变，会当成 bug 去「修」
    /// （改成只注入 Lv 不带条数 —— 那就丢掉了「这是事实不是评价」这一层）。
    pub fn with_agent_level(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        Self::insert_before_time(sensors, sensor)
    }

    /// 追加 `agent-status`（同事态势，#354）到**末尾**。
    ///
    /// ## ⚠️ 为什么必须排最后（比 `session-focus` 还易变）
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `session-focus` | 用户切走才变（可能几十分钟一次） |
    /// | **`agent-status`** | **每轮都可能变**（几秒一次） |
    ///
    /// ⇒ 它排在**所有** sensor 之后。装配方必须**先** `with_session_focus`
    /// **再**调这个 —— 反过来会让每轮都变的态势挡在前面。
    ///
    /// ⚠️ 但它**通常不产出任何内容**（只列非 idle，没人忙就返回空）——
    /// 见 `AgentStatusSensor` 的注释。「可能最易变」和「通常为空」
    /// 两个性质同时成立，这才是它被放在最后仍然便宜的原因。
    pub fn with_agent_status(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        let mut sensors = sensors;
        sensors.push(sensor);
        sensors
    }

    /// 在 **`time` 之前**插入 `todo`（我的待办，2026-12-06）。
    ///
    /// ## 为什么排 `time` 之前
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `skills` / `mcp` | 装一本 / 开关 tab |
    /// | **`todo`** | **派活 / 改状态才变**（比每分钟稀疏） |
    /// | `time` | 每分钟 |
    ///
    /// ⇒ 排在 `time` 前，每分钟的 time 变化不会带着它重算。
    /// ⚠️ 用 `insert_before_time`（按名字定位），理由同 `with_mcp`。
    pub fn with_todos(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        Self::insert_before_time(sensors, sensor)
    }

    /// 在 **`time` 之前**插入 `board`（部门白板：章程 + 计数 hint，#1748）。
    ///
    /// ## 为什么排 `time` 之前
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | **`board`** | **章程改版 / 发帖 / 读帖才变**（比每分钟稀疏） |
    /// | `time` | 每分钟 |
    ///
    /// ⇒ 排在 `time` 前，每分钟的 time 变化不会带着它重算。
    /// ⚠️ 一个 sensor 出两个 reading，**顺序即输出顺序**：`board_charter` 在前、
    ///    `board_hint` 在后（charter 更稳，hint 更易变）。
    pub fn with_board(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        Self::insert_before_time(sensors, sensor)
    }

    /// 把 sensor 插在 `time` 之前（找不到 time 就 append）。
    ///
    /// ⚠️ 「按名字找 `time` 的位置」看着有点隐晦，但**比硬编码下标好**：
    /// 下标会在别人插入 sensor 时静默错位，名字不会。
    fn insert_before_time(
        mut sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        let pos = sensors
            .iter()
            .position(|s| s.name() == "time")
            .unwrap_or(sensors.len());
        sensors.insert(pos, sensor);
        sensors
    }

    /// 在列表末尾追加 `session-focus`（最易变，所以放最后）。
    pub fn with_session_focus(
        mut sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        sensors.push(sensor);
        sensors
    }

    /// 追加 `user-presence`（issue #155）。
    ///
    /// ## ⚠️ 位置：`session-focus` 之后、`agent-status` 之前
    ///
    /// 变化频率跟 `session-focus` 同档（都是「用户行为变了才变」）：
    /// 只有 `Present`↔`Away` 切换、以及 `since` 跨档才变。
    /// 比 `agent-status`（每轮都可能变）稳得多 ⇒ 必须在它前面。
    ///
    /// ## ⭐ 它是普通 `push`，不像 `mcp` 那样插中间
    ///
    /// 因为它本来就在末尾区域 —— 不需要「插在 time 之前」那种手段。
    pub fn with_user_presence(
        mut sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        sensors.push(sensor);
        sensors
    }

    /// 在 **`time` 之前**插入 `work-signature`（工作签名，2026-12-26）。
    ///
    /// ## 为什么排 `time` 之前
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | **`work-signature`** | **用户改签名才变**（比每分钟稀疏） |
    /// | `time` | 每分钟 |
    ///
    /// ⇒ 排在 `time` 前，每分钟的 time 变化不会带着它重算。
    /// ⚠️ 用 `insert_before_time`（按名字定位），理由同 `with_mcp`。
    ///
    /// ⚠️ 它跟 `user-presence` 是两根轴：不排在一起、互不覆盖。
    /// 签名是用户手写的（稳定），presence 会自己变（易变）⇒ 两者本就不同档。
    pub fn with_work_signature(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        Self::insert_before_time(sensors, sensor)
    }

    /// 在 **`time` 之前**插入 `mcp` 清单（issue #173）。
    ///
    /// ## ⚠️ 为什么不能 append 到末尾
    ///
    /// prompt caching 是**前缀匹配** —— 哪一行变了，它之后的全要重算。
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `platform` / `hostname` | 一辈子不变 |
    /// | **`mcp`** | **只在开/关 tab 时变**（比 time 稳得多） |
    /// | `time` | **每分钟变** |
    /// | `session-focus` | 用户随时可能切走 |
    ///
    /// ⇒ MCP 清单必须排在 `time` **前面**。排后面的话，每分钟 time 一变，
    /// 它之后的 mcp 行也跟着重算 —— 明明没变，白花钱。
    ///
    /// ⚠️ 「按名字找 `time` 的位置」看着有点隐晦，但**比硬编码下标好**：
    /// 下标会在别人插入 sensor 时静默错位，名字不会。
    /// `tests::mcp_sits_before_time` 钉住这个顺序。
    pub fn with_mcp(
        sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        Self::insert_before_time(sensors, sensor)
    }

    /// 在 **`mcp` 之前**插入 skills 清单（#765）。
    ///
    /// ## 为什么不是「插在 `time` 之前」（跟 `with_mcp` 一样）
    ///
    /// 那样的话 `skills` 和 `mcp` 的先后就**取决于调用顺序**了 ——
    /// 谁先调谁靠前，而那个顺序**没人钉**。靠「记得按对的顺序调」是脆的；
    /// 按名字定位才是硬的（同 `insert_before_time` 的理由）。
    ///
    /// ## 为什么 skills 比 mcp 稳
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `platform` / `hostname` | 一辈子不变 |
    /// | **`skills`** | **装一本才变**（天级） |
    /// | `mcp` | 开 / 关 tab 变（小时级） |
    /// | `time` | 每分钟 |
    ///
    /// ⇒ skills 排在 mcp 前面。`tests::skills_sits_before_mcp` 钉住这个顺序。
    pub fn with_skills(
        mut sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        // 优先贴 mcp；没装 mcp 就退到 time 之前；连 time 都没有就 append。
        let pos = sensors
            .iter()
            .position(|s| s.name() == "mcp")
            .or_else(|| sensors.iter().position(|s| s.name() == "time"))
            .unwrap_or(sensors.len());
        sensors.insert(pos, sensor);
        sensors
    }

    /// 在 **`skills` 之前**插入语言偏好（#859）。
    ///
    /// ## 为什么比 skills 还稳
    ///
    /// | sensor | 多久变一次 |
    /// |---|---|
    /// | `platform` / `hostname` | 一辈子不变 |
    /// | **`language`** | **改设置才变**（比装 skill 还稀疏） |
    /// | `skills` | 装一本才变（天级） |
    /// | `mcp` | 开 / 关 tab 变（小时级） |
    /// | `time` | 每分钟 |
    ///
    /// ⚠️ 顺序靠**按名字定位**，不靠「记得按对顺序调」——
    /// 理由同 [`Self::with_skills`]（那个函数的注释里写了「谁先调谁靠前，而那个顺序没人钉」）。
    pub fn with_language(
        mut sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        // 优先贴 skills；没装 skills 就退到 mcp 之前；连 mcp 都没有就 time 之前；
        // 都没有才 append。**每一层都是「比下一个更稳的放前面」**，不是随便排的。
        let pos = sensors
            .iter()
            .position(|s| s.name() == "skills")
            .or_else(|| sensors.iter().position(|s| s.name() == "mcp"))
            .or_else(|| sensors.iter().position(|s| s.name() == "time"))
            .unwrap_or(sensors.len());
        sensors.insert(pos, sensor);
        sensors
    }

    /// 在列表末尾追加 `workbench-context`（#1668）。
    ///
    /// 它随 MCP App 每次 `ui/update-model-context` 变（用户点 1h/24h 之类），
    /// 跟 `agent-status` 同属最易变档 ⇒ 放最后，不破坏前面各行的缓存前缀。
    pub fn with_workbench_context(
        mut sensors: Vec<Arc<dyn Sensor>>,
        sensor: Arc<dyn Sensor>,
    ) -> Vec<Arc<dyn Sensor>> {
        sensors.push(sensor);
        sensors
    }

    /// 读一遍所有 sensor（放开给测试与调试用）。
    pub fn read_all(&self) -> Vec<Reading> {
        // ⚠️ 故意**不加** catch_unwind：`Sensor` 的契约是「不许 panic」，
        //    静默吞掉 panic 会让"写错的 sensor"永远不被发现。
        //    （失败要返回空 + 自己 log，不是 panic。）
        self.sensors.iter().flat_map(|s| s.read()).collect()
    }
}

impl Default for SensingHook {
    fn default() -> Self {
        Self::new(Self::default_sensors())
    }
}

#[async_trait]
impl Hook for SensingHook {
    /// ⚠️ 改这个名字等于改契约（同名会被 `Hooks::add` 静默覆盖）。
    fn name(&self) -> &str {
        "sensing"
    }

    fn stage(&self) -> Stage {
        Stage::TurnStart
    }

    async fn apply(&self, ctx: &mut TurnCtx) -> anyhow::Result<()> {
        // ── ① 读 ──
        let readings = self.read_all();

        // ── ② 拼（全空 ⇒ 什么都不注入）──
        let Some(body) = compose(&readings) else {
            return Ok(());
        };

        // ── ③ 注入 ──
        //
        // ⭐ 走 `push_tail`，不是 `push_section`（ides-core#63 / PR #70）——
        //    理由见文件头「为什么是 push_tail」。
        //
        // ⚠️⚠️ **标签得我们自己包**。`TailBlock::to_message` 刻意不包
        //    `<name>..</name>`，因为统一包会把 DYM 的 `<memory_hint>`
        //    套成「这是记忆召回」——两层标签互相矛盾。
        //    所以约定是「**产出方自带标签**」，而 perception 的产出方就是这里。
        //
        // ⚠️ 而且 `compose()` 明确**不许**自己包标签（`sensing.rs` 的注释：
        //    「core 不许自己包标签 —— 那是渲染格式」）。⇒ 包在这里，只能在这里。
        let block = format!("<{SECTION_NAME}>\n{body}\n</{SECTION_NAME}>");

        // ⚠️⚠️ 必须检查返回值：`false` = 名字非法或内容为空 ⇒ **静默不插**。
        //    这是整个链路唯一的静默失败点，不 warn 的话表现是
        //    「agent 一直不知道现在几点」，而查不到任何错误。
        let inserted = ctx.push_tail(TailBlock::new(
            SECTION_NAME,
            block,
            // ⚠️ **不用 `Iter`**：判据是「内容需要在一个 turn 内多次更新」，
            //    而不是「它变化频率高」。`TurnStart` 已经把频率钳在 turn 上了。
            TailLifetime::Turn,
        ));
        if !inserted {
            tracing::error!(
                target: "legion::sensing",
                section = SECTION_NAME,
                "感知注入被拒绝（块名非法或内容为空）—— 本轮的感知内容**没有进对话**"
            );
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::sensing::{MemoryActiveAgent, SessionFocusSensor};

    /// 造一个「永远产出固定行」的假 sensor（测注入链路本身，
    /// 不掺真 sensor 的不确定性）。
    struct FixedSensor {
        name: &'static str,
        lines: Vec<Reading>,
    }

    impl Sensor for FixedSensor {
        fn name(&self) -> &str {
            self.name
        }
        fn read(&self) -> Vec<Reading> {
            self.lines.clone()
        }
    }

    fn fixed(name: &'static str, k: &str, v: &str) -> Arc<dyn Sensor> {
        Arc::new(FixedSensor {
            name,
            lines: vec![(k.to_string(), v.to_string())],
        })
    }

    fn ctx() -> TurnCtx {
        TurnCtx::new(1, "q", "BASE")
    }

    /// ⭐ **渲染后的完整对话文本** —— system + 全部消息（含 tail）。
    ///
    /// ## 为什么不能再用 `rendered(&c)`
    ///
    /// `push_tail` 之后，`<perception>` **不在 system 里了** —— 它在 tail，
    /// 由 `for_request()` 在发请求时拼进去。所以「内容有没有进到 agent 眼前」
    /// 这件事，只能看渲染后的视图，不能看 system。
    ///
    /// ⚠️ 这不是为了让测试好写才加的 —— **它是新的判据**。
    /// 「注入成功」=「agent 看得到」，而 agent 看到的是 `for_request()` 的结果。
    /// 盯 `system_prompt()` 反而会漏掉 tail 那一路。
    fn rendered(c: &TurnCtx) -> String {
        c.for_request()
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ── 契约 ──

    #[test]
    fn hook_name_is_stable() {
        // ⚠️ 改名字会让「注册两个 hook」互相覆盖。钉住它。
        assert_eq!(SensingHook::default().name(), "sensing");
    }

    #[test]
    fn stage_is_turn_start() {
        assert_eq!(SensingHook::default().stage(), Stage::TurnStart);
    }

    /// ⚠️ 块名必须符合内核的 `is_valid_name`（`[A-Za-z0-9_-]`、≤64、非空）。
    /// 不合法 ⇒ release 下**静默不插**。
    #[test]
    fn section_name_is_legal() {
        assert!(!SECTION_NAME.is_empty());
        assert!(SECTION_NAME.len() <= 64);
        assert!(
            SECTION_NAME
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "块名非法，release 下会静默不插：{SECTION_NAME:?}"
        );
    }

    // ── 版本的位置（issue #283）──

    /// ⭐⭐ **legion 版本必须排在 `time` 之前**（准确说是：默认清单第一个）。
    ///
    /// 版本整个进程生命周期不变 —— 它一旦落到 `time` 后面，那行每分钟
    /// 跟着重算，白烧钱。判据同 `mcp_sits_before_time`。
    #[test]
    fn legion_sits_before_time() {
        let sensors = SensingHook::default_sensors();
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();

        let legion_pos = names
            .iter()
            .position(|n| *n == "legion")
            .unwrap_or_else(|| panic!("默认清单里必须有 legion，实际：{names:?}"));
        let time_pos = names
            .iter()
            .position(|n| *n == "time")
            .unwrap_or_else(|| panic!("默认清单里应该有 time，实际：{names:?}"));
        assert!(
            legion_pos < time_pos,
            "legion 必须排在 time 之前（格式：{names:?}）—— 否则每分钟跟着重算"
        );
        assert_eq!(legion_pos, 0, "版本是最稳的一条，应排第一：{names:?}");
    }

    // ── MCP 清单的位置（issue #173）──

    /// ⭐⭐ **mcp 必须排在 time 之前** —— 这条是缓存判据，不是口味。
    ///
    /// prompt caching 是前缀匹配：`time` 每分钟变，排在它**后面**的行
    /// 每分钟都会跟着重算。而 mcp 只在开关 tab 时变（稳得多），
    /// 排后面就是白花钱。
    #[test]
    fn mcp_sits_before_time() {
        let sensors = SensingHook::default_sensors();
        // 先确认默认清单里真有 time（不然这条测试是空的）
        assert!(
            sensors.iter().any(|s| s.name() == "time"),
            "默认清单里应该有 time"
        );

        let sensors = SensingHook::with_mcp(sensors, fixed("mcp", "mcp", "x"));
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();

        let mcp_pos = names.iter().position(|n| *n == "mcp").expect("mcp 在");
        let time_pos = names.iter().position(|n| *n == "time").expect("time 在");
        assert!(
            mcp_pos < time_pos,
            "mcp 必须排在 time 之前（格式：{:?}）—— 否则每分钟跟着重算",
            names
        );
    }

    // ── work-signature 的位置（2026-12-26）──

    /// 工作签名用户改才变（比每分钟的 time 稳）⇒ 必须排 time 前。
    #[test]
    fn work_signature_sits_before_time() {
        let sensors = SensingHook::with_work_signature(
            SensingHook::default_sensors(),
            fixed("work-signature", "user_signature", "在忙"),
        );
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        let sig_pos = names
            .iter()
            .position(|n| *n == "work-signature")
            .expect("work-signature 在");
        let time_pos = names.iter().position(|n| *n == "time").expect("time 在");
        assert!(
            sig_pos < time_pos,
            "work-signature 必须排在 time 之前（用户改签名才变）\n实际：{names:?}"
        );
    }

    // ── skills 清单的位置（#765）──

    /// ⭐ skills 必须排在 **`mcp` 之前**。
    ///
    /// 装一本 skill 是天级事件；mcp 开一个 tab 就变（小时级）。
    /// 排在 mcp 后面 ⇒ 每开一次 tab 就带着 skills 整段一起重算。
    ///
    /// ## ⚠️ 为什么故意「后装 skills」
    ///
    /// 如果 `with_skills` 只是 `insert_before_time`，后装就会落在 mcp **后面**
    /// —— 那正是要防的形状。按名字定位才能无视调用顺序。
    #[test]
    fn skills_sits_before_mcp() {
        let sensors = SensingHook::default_sensors();
        let sensors = SensingHook::with_mcp(sensors, fixed("mcp", "mcp", "x"));
        let sensors = SensingHook::with_skills(sensors, fixed("skills", "skills", "s"));

        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        let skills_pos = names
            .iter()
            .position(|n| *n == "skills")
            .expect("skills 在");
        let mcp_pos = names.iter().position(|n| *n == "mcp").expect("mcp 在");
        assert!(
            skills_pos < mcp_pos,
            "skills 必须排在 mcp 之前（装 skill 是天级、mcp 开 tab 就变）\n实际：{names:?}"
        );
    }

    /// 负向：没装 mcp 时，skills 退到 `time` 之前（不许 append 到末尾）。
    #[test]
    fn with_skills_falls_back_to_before_time_without_mcp() {
        let sensors = SensingHook::with_skills(
            SensingHook::default_sensors(),
            fixed("skills", "skills", "s"),
        );

        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        let skills_pos = names
            .iter()
            .position(|n| *n == "skills")
            .expect("skills 在");
        let time_pos = names.iter().position(|n| *n == "time").expect("time 在");
        assert!(
            skills_pos < time_pos,
            "没 mcp 时要退到 time 之前\n实际：{names:?}"
        );
    }

    // ── 语言偏好的位置（#859）──

    /// ⭐ `language` 必须排在 **`skills` 之前**。
    ///
    /// 改设置才变 vs 装一本才变 —— 前者更稀疏。排后面 ⇒ 每装一本 skill 就带着它一起重算。
    ///
    /// ## ⚠️ 为什么故意「最后装 language」
    ///
    /// 跟 `skills_sits_before_mcp` 同一个手法：如果 `with_language` 只是
    /// 「插到 skills 前面」而靠调用顺序，那后装会落在 skills **后面**。
    /// 按名字定位才能无视顺序。
    #[test]
    fn language_sits_before_skills() {
        let sensors = SensingHook::default_sensors();
        let sensors = SensingHook::with_skills(sensors, fixed("skills", "skills", "s"));
        // ⚠️ 故意最后装
        let sensors = SensingHook::with_language(sensors, fixed("language", "language", "zh"));

        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        let lang_pos = names
            .iter()
            .position(|n| *n == "language")
            .expect("language 在");
        let skills_pos = names
            .iter()
            .position(|n| *n == "skills")
            .expect("skills 在");
        assert!(
            lang_pos < skills_pos,
            "language 必须排在 skills 之前（改设置才变 < 装一本才变）\n实际：{names:?}"
        );
    }

    /// 负向：没装 skills 时，language 退到 `mcp` 之前（不许 append 到末尾）。
    #[test]
    fn with_language_falls_back_to_before_mcp_without_skills() {
        let sensors = SensingHook::default_sensors();
        let sensors = SensingHook::with_mcp(sensors, fixed("mcp", "mcp", "x"));
        let sensors = SensingHook::with_language(sensors, fixed("language", "language", "zh"));

        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        let lang_pos = names
            .iter()
            .position(|n| *n == "language")
            .expect("language 在");
        let mcp_pos = names.iter().position(|n| *n == "mcp").expect("mcp 在");
        assert!(
            lang_pos < mcp_pos,
            "没 skills 时要退到 mcp 之前\n实际：{names:?}"
        );
    }

    /// 负向：清单里只剩 `platform` 这类（没 skills / mcp / time）⇒ 退化成 append。
    #[test]
    fn with_language_appends_when_nothing_else_present() {
        let sensors = vec![fixed("a", "k", "v")];
        let sensors = SensingHook::with_language(sensors, fixed("language", "language", "zh"));
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        assert_eq!(names, vec!["a", "language"], "没错位、没丢 sensor");
    }

    /// ⚠️ 负向：如果清单里**没有** time，退化成 append（不许 panic、不许丢 sensor）。
    #[test]
    fn with_mcp_appends_when_no_time() {
        let sensors = vec![fixed("a", "k", "v")];
        let sensors = SensingHook::with_mcp(sensors, fixed("mcp", "mcp", "x"));
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        assert_eq!(names, vec!["a", "mcp"], "没 time 就追加到末尾");
    }

    /// ⭐ 端到端：mcp 那行真的出现在 `<perception>` 块里。
    #[tokio::test]
    async fn mcp_line_reaches_the_rendered_view() {
        let hook = SensingHook::new(vec![fixed("mcp", "mcp", "stopwatch (ready, 3 tools)")]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(
            sp.contains("mcp: stopwatch (ready, 3 tools)"),
            "MCP 清单必须进 system prompt，实际：{sp}"
        );
    }

    // ── 自己的等级的位置（#528）──

    /// ⭐⭐ **`agent-level` 必须排在 `time` 之前**（阿呆 2026-11-15 点名要的）。
    ///
    /// ⚠️ 这是**顺序断言**，不是「存在断言」—— 只断言「列表里有它」
    /// 根本拦不住「它被 append 到了末尾」那个错（append 也满足存在）。
    ///
    /// ⚠️ 理由要说准：加这一行**不是**因为「几十条才变一次」
    /// （带了精确条数，这行在有 REM 被提炼的那轮就变）——
    /// 而是因为它比 `time` 的**每分钟一次**稀疏。
    #[test]
    fn agent_level_sits_before_time() {
        let sensors = SensingHook::default_sensors();
        assert!(
            sensors.iter().any(|s| s.name() == "time"),
            "默认清单里应该有 time，否则这条测试是空的"
        );

        let sensors = SensingHook::with_agent_level(sensors, fixed("agent-level", "level", "Lv.4"));
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();

        let level_pos = names
            .iter()
            .position(|n| *n == "agent-level")
            .unwrap_or_else(|| panic!("agent-level 必须在，实际：{names:?}"));
        let time_pos = names.iter().position(|n| *n == "time").expect("time 在");
        assert!(
            level_pos < time_pos,
            "agent-level 必须排在 time 之前（实际：{names:?}）——\
             排在后面会被每分钟的 time 带着重算"
        );
        // 且它不该跑到 legion / platform / hostname 前面去（那些一辈子不变）
        assert!(
            level_pos > 0 && level_pos >= names.iter().position(|n| *n == "hostname").unwrap_or(0),
            "agent-level 不该插到最前面（最前面应该是永远不变的）：{names:?}"
        );
    }

    /// ⭐ 端到端：等级那行真的进了 `<perception>` 块。
    #[tokio::test]
    async fn agent_level_line_reaches_the_rendered_view() {
        let hook = SensingHook::new(vec![fixed(
            "agent-level",
            "level",
            "Lv.4 (160 / 250 条，还差 90 条升级)",
        )]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(
            sp.contains("level: Lv.4 (160 / 250 条，还差 90 条升级)"),
            "等级那行必须进 system prompt，实际：{sp}"
        );
    }

    /// ⚠️ 负向：读不出来 ⇒ **一个字都不注入**（走**真** sensor，不是假值）。
    ///
    /// ## ⚠️ 为什么这里必须用真 `AgentLevelSensor`
    ///
    /// 我第一次写这条测试时用的是 `fixed("agent-level", "level", "")` ——
    /// 模拟「sensor 返回一个空字符串」。但它**当场红了**，而且红得对：
    ///
    /// ```text
    /// <perception>
    /// level:
    /// </perception>
    /// ```
    ///
    /// 因为 `compose` 不会过滤空值（`format!("{k}: {v}")`）。
    /// 而我的 sensor **根本不会返回空字符串** —— 它返回的是**空 Vec**。
    /// ⇒ 那条测试测的是一个不存在的路径。
    ///
    /// 真正的契约在 sensor 那一层：「读不出来就一个字也不给」。
    /// 所以这里用真 sensor + 一个「永远不知道」的数据源，把整条链路跑一遍。
    #[tokio::test]
    async fn unknown_level_injects_nothing() {
        struct NeverKnows;
        impl legion_core::sensing::AgentMemorySource for NeverKnows {
            fn rem_count_of(&self, _agent_id: &str) -> Option<usize> {
                None
            }
        }

        let sensor = Arc::new(legion_core::sensing::AgentLevelSensor::new(
            "t3",
            Arc::new(NeverKnows),
        )) as Arc<dyn Sensor>;

        let hook = SensingHook::new(vec![sensor]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();
        let sp = rendered(&c);
        assert!(
            !sp.contains("level"),
            "读不出来时不该有 level 行，实际：{sp}"
        );
        assert!(!sp.contains("Lv.0"), "更不能编成 Lv.0，实际：{sp}");
        assert!(
            !sp.contains("<perception>"),
            "全空 ⇒ 整个块都不该出现，实际：{sp}"
        );
    }

    // ── 注入 ──

    #[tokio::test]
    async fn injects_perception_block() {
        let hook = SensingHook::new(vec![fixed("a", "platform", "macos")]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(
            sp.starts_with("BASE"),
            "不能把原来的 system prompt 弄丢，实际：{sp}"
        );
        // ⚠️ 标签**不是内核按块名生成的**（#63 之后）—— `TailBlock::to_message`
        //    刻意不包标签（见它的文档），所以这三个断言守的是
        //    「**我们自己在 `SensingHook` 里把它包上了**」。
        //    删了那句 `format!("<{SECTION_NAME}>..")` ⇒ 这三条全部红。
        assert!(sp.contains("<perception>"), "标签得我们自己包：{sp}");
        assert!(sp.contains("platform: macos"), "实际：{sp}");
        assert!(sp.contains("</perception>"), "实际：{sp}");
        // ⚠️ 而且不能包两层
        assert_eq!(sp.matches("<perception>").count(), 1, "标签包了两层：{sp}");
    }

    /// ⭐⭐⭐ **perception 必须真的在 tail 里，不在 system 里**（ides-core#63）。
    ///
    /// ## 这条守的是钱
    ///
    /// 它留在 system 里的话，**每轮一变就把 system 后面的一切作废**；
    /// 挪到 tail 之后，system 是 `base + SELF`，天级才变 ⇒ 可以整天命中。
    ///
    /// ## 断言了四件事，缺一不可
    ///
    /// | 断言 | 守什么 |
    /// |---|---|
    /// | `system_prompt()` **不含** `<perception>` | 真的挪出来了，不是两份都写 |
    /// | `tail_blocks()` 里有一个叫 `perception` 的 | 确实进了 tail，不是丢了 |
    /// | 它的 lifetime 是 `Turn` | 「一个 turn 内不重算」 |
    /// | 渲染时它排在**本轮 input 之后** | 这是那个 6/6 vs 4/6 的实测判据 |
    ///
    /// ## 负向验证（改的时候真红过）
    ///
    /// 把 `push_tail(..)` 换回 `ctx.system.push_section(SECTION_NAME, block)`
    /// ⇒ 第一条断言立刻红。
    #[tokio::test]
    async fn perception_lives_in_tail_not_in_system() {
        let hook = SensingHook::new(vec![fixed("a", "platform", "macos")]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        // ① system 里不该再有它
        assert!(
            !c.system_prompt().contains("<perception>"),
            "perception 还在 system 里 —— system 前缀会因为它每轮全废。system：{}",
            c.system_prompt()
        );

        // ② 确实在 tail
        let blocks = c.tail_blocks();
        let perception = blocks
            .iter()
            .find(|b| b.name == SECTION_NAME)
            .unwrap_or_else(|| {
                panic!(
                    "tail 里没有 perception —— 它既不在 system 也不在 tail，就是丢了。实际：{:?}",
                    blocks.iter().map(|b| &b.name).collect::<Vec<_>>()
                )
            });

        // ③ 是 turn 级，不是 iter 级
        assert!(
            matches!(perception.lifetime, TailLifetime::Turn),
            "perception 应该是 Turn 级（TurnStart 已经把频率钳在 turn 上了）"
        );

        // ④ ⭐ 位置：渲染时必须排在本轮 input **之后**
        //
        // 实测（四种形状算公共前缀）：拼末尾 4/6 条、钉 input 后 6/6 条。
        // 排错了 iter2 开始每个 iter 都把 tail 全价重算。
        let view = c.for_request();
        let perception_at = view
            .iter()
            .position(|m| m.content.contains("<perception>"))
            .expect("渲染视图里应该有 perception");
        let input_at = view
            .iter()
            .position(|m| m.content == "q")
            .expect("渲染视图里应该有本轮 input");
        assert!(
            perception_at > input_at,
            "perception（下标 {perception_at}）必须在本轮 input（下标 {input_at}）**之后** —— \
             否则每个 iter 都会把 tail 全价重算"
        );
    }

    /// ⚠️ 不许双份标签（core 包了 + 内核又包一层）。
    #[test]
    fn no_double_wrapping() {
        let hook = SensingHook::new(vec![fixed("a", "k", "v")]);
        let body = compose(&hook.read_all()).unwrap();
        assert!(!body.contains("<perception>"), "compose 不该带标签：{body}");
    }

    #[tokio::test]
    async fn keeps_sensor_order() {
        let hook = SensingHook::new(vec![
            fixed("a", "platform", "macos"),
            fixed("b", "now_utc", "2026-10-31T09:20Z"),
        ]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        let p = sp.find("platform:").unwrap();
        let t = sp.find("now_utc:").unwrap();
        assert!(p < t, "顺序必须原样保留，实际：{sp}");
    }

    #[tokio::test]
    async fn injects_nothing_when_all_sensors_empty() {
        let hook = SensingHook::new(vec![]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();
        // ⚠️ 别断言整个视图 == "BASE" —— 渲染视图里还有本轮 user input（`q`）。
        //    要守的是「**不留 perception 痕迹**」，不是「视图是空的」。
        let view = rendered(&c);
        assert!(!view.contains("<perception>"), "空感知不该注入块：{view}");
        assert!(
            c.tail_blocks().is_empty(),
            "空感知不该在 tail 里留任何块：{:?}",
            c.tail_blocks().iter().map(|b| &b.name).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn skips_empty_sensor_but_keeps_others() {
        let empty: Arc<dyn Sensor> = Arc::new(FixedSensor {
            name: "broken",
            lines: vec![],
        });
        let hook = SensingHook::new(vec![empty, fixed("ok", "cwd", "/tmp")]);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(
            sp.contains("cwd: /tmp"),
            "好的那个不能被坏的影响，实际：{sp}"
        );
    }

    // ── ⭐ 幂等（依赖内核「同名替换」的语义）──

    #[tokio::test]
    async fn does_not_accumulate_within_one_turn() {
        // 同一轮被调三次 —— 只该有一份
        //
        // ⚠️ 这条钉的是**内核的语义**（同名替换），不是我们的防御。
        //    内核若改成 append，这里会红。
        let hook = SensingHook::new(vec![fixed("a", "platform", "macos")]);
        let mut c = ctx();
        for _ in 0..3 {
            hook.apply(&mut c).await.unwrap();
        }
        let count = rendered(&c).matches("<perception>").count();
        assert_eq!(count, 1, "同名块必须替换而不是追加：{}", rendered(&c));
    }

    #[tokio::test]
    async fn injects_again_on_a_new_turn() {
        let hook = SensingHook::new(vec![fixed("a", "platform", "macos")]);

        let mut c1 = ctx();
        hook.apply(&mut c1).await.unwrap();
        assert!(rendered(&c1).contains("<perception>"));

        let mut c2 = TurnCtx::new(2, "q2", "BASE");
        hook.apply(&mut c2).await.unwrap();
        assert!(
            rendered(&c2).contains("<perception>"),
            "新的轮次必须重新注入（否则第二轮就瞎了）"
        );
    }

    /// ⚠️ 内容变了要**跟着变**（同名替换 = 用新内容覆盖旧的）。
    #[tokio::test]
    async fn replaces_stale_content_on_next_turn() {
        let hook = SensingHook::new(vec![fixed("a", "platform", "macos")]);
        let mut c1 = ctx();
        hook.apply(&mut c1).await.unwrap();

        // 同一轮里内容变了（模拟状态源更新）—— 再调一次应覆盖
        let hook2 = SensingHook::new(vec![fixed("a", "platform", "linux")]);
        hook2.apply(&mut c1).await.unwrap();

        let sp = rendered(&c1);
        assert!(sp.contains("linux"), "新内容要进，实际：{sp}");
        assert!(!sp.contains("macos"), "旧内容要消失，实际：{sp}");
    }

    // ── 端到端：session focus 真的会改变注入内容 ──

    #[tokio::test]
    async fn elsewhere_changes_the_prompt() {
        let src = Arc::new(MemoryActiveAgent::new());
        src.set(Some("t2")); // 用户在别的 agent 那边

        let sensors = SensingHook::with_session_focus(
            vec![fixed("a", "platform", "macos")],
            Arc::new(SessionFocusSensor::new("t1", src)),
        );
        let hook = SensingHook::new(sensors);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(sp.contains("session_focus:"), "实际：{sp}");
        assert!(sp.contains("not watching"), "实际：{sp}");
        // ⚠️ 进来之后也不许带平台结构（issue #248）
        assert!(
            !sp.contains("another agent"),
            "prompt 泄露了「别的 agent」：{sp}"
        );
    }

    #[tokio::test]
    async fn mine_does_not_add_session_focus() {
        let src = Arc::new(MemoryActiveAgent::new());
        src.set(Some("t1")); // 用户正在看 t1

        let sensors = SensingHook::with_session_focus(
            vec![fixed("a", "platform", "macos")],
            Arc::new(SessionFocusSensor::new("t1", src)),
        );
        let hook = SensingHook::new(sensors);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(
            !sp.contains("session_focus"),
            "常态不该占 token，实际：{sp}"
        );
    }

    // ── 默认清单 ──

    #[tokio::test]
    async fn default_sensors_produce_a_usable_block() {
        let hook = SensingHook::default();
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let sp = rendered(&c);
        assert!(sp.contains("platform:"), "实际：{sp}");
        assert!(sp.contains("now_utc:"), "实际：{sp}");
        // #283：版本真的进了 prompt（不只是 sensor 清单里有）
        assert!(
            sp.contains(&format!("legion: {}", env!("CARGO_PKG_VERSION"))),
            "实际：{sp}"
        );

        // #963：`build:` 真进了 prompt，而且是**带 sha 的完整值**。
        //
        // ⚠️ 这里守的是「接线」（默认清单里真的有它），不是值能不能用 ——
        //    值的形状由 `sensing.rs::build_sensor_reports_a_usable_sha_and_time` 守。
        //    两段各一条：单测测函数，真装配路径测接线。
        assert!(
            sp.contains(&format!("build: {}", legion_core::sensing::BUILD_ID)),
            "默认感知里没有 build 行（或值没走同一份常量）—— \
             意味着 agent 又回到「分不清这一包是哪份代码」的状态。实际：{sp}"
        );

        // ⚠️ 默认清单**不该**有路径 —— 身份锚已经说过（t1 真机踩出来的坑）
        for forbidden in ["cwd", "home"] {
            assert!(
                !sp.contains(forbidden),
                "默认感知出现了 {forbidden:?}，会跟身份锚的「你的家」打架：{sp}"
            );
        }
    }

    /// ⚠️ 同一分钟内的读数必须**逐字节相同**（否则 prompt 缓存永远不命中）。
    ///
    /// ## 这条断言有个前置条件（#1213）
    ///
    /// `read()` 是**分钟精度**（`format_minute_local` 把秒归零），而这里两个读数相隔 5ms。
    /// 两次读只要**跨过整分边界**，读数就差一分钟 ⇒ 必然红。起跑时刻随机，
    /// 概率 ≈ 5ms/60000ms ≈ 0.008%/次 —— 低，但它随机落在别人身上，
    /// 红的人第一反应是先怀疑自己的改动（#1213 就是这么撞上 t3 的）。
    ///
    /// ⇒ 取样前先把自己挪出危险区（离边界不足 3s 就等到下一分钟开始），
    ///   取完再**核对前置条件真的成立**。不核的话，哪天等待逻辑失效了，
    ///   报出来的会是「感知不一致」，把人往完全错误的方向引。
    ///
    /// ⚠️ 别改成「比较分钟相等」—— 那等于把判据放宽成同义反复，
    ///   「缓存能命中」这条原意就没了；也别靠重跑过日子。
    #[test]
    fn time_readings_are_stable_within_a_minute() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        // 「epoch 第几毫秒」——整除 60_000 就是「第几分钟」，正好是被格式化的那个单位。
        let now_ms = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        };
        const SAFE_AHEAD_MS: u128 = 3_000;

        let s = TimeSensor;
        let mut pair = None;
        for _ in 0..3 {
            let into = now_ms() % 60_000;
            if into >= 60_000 - SAFE_AHEAD_MS {
                std::thread::sleep(Duration::from_millis((60_000 - into) as u64 + 1));
            }
            let before = now_ms();
            let a = s.read();
            std::thread::sleep(Duration::from_millis(5));
            let b = s.read();
            if before / 60_000 == now_ms() / 60_000 {
                pair = Some((a, b));
                break;
            }
            // 只有线程被抢占超过 3s 才会走到这里 —— 那个取样无效，重来，不是被测行为出错。
        }

        let (a, b) = pair.expect("三次取样都没落进同一分钟（墙钟被跳了？）—— 前置条件建立不起来");
        assert_eq!(a, b, "同一分钟内感知必须完全一致");
    }

    // ═══════════════ 工作台上下文快照进 prompt（#1668 验收①②）═══════════════

    #[tokio::test]
    async fn workbench_context_快照进渲染视图_带perception标签_不进system() {
        // 真 source + 真 sensor（不掺假）—— 验的是「快照→感知块→agent 眼前」整条。
        let store = legion_core::sensing::MemoryWorkbenchContext::new();
        store.set("t1", "Sentry 现在显示 7d / count()", 7);
        let sensor = legion_core::sensing::WorkbenchContextSensor::new(
            "t1",
            Arc::new(store) as Arc<dyn legion_core::sensing::WorkbenchContextSource>,
        );
        let sensors =
            SensingHook::with_workbench_context(SensingHook::default_sensors(), Arc::new(sensor));
        let hook = SensingHook::new(sensors);

        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();

        let view = rendered(&c);
        // ⭐ 验收①：读真实发出去的视图，快照文本必须出现
        assert!(
            view.contains("Sentry 现在显示 7d / count()"),
            "快照没进 agent 眼前：{view}"
        );
        assert!(view.contains("workbench_context:"), "快照行缺 key：{view}");
        // ⭐ 安全：作为 <perception> 数据被包裹，不进 system 前缀
        assert!(view.contains("<perception>"), "快照应在感知块里：{view}");
        assert!(
            !c.system_prompt().contains("Sentry 现在显示"),
            "快照不该进 system prompt（会废掉缓存前缀）"
        );
    }

    #[tokio::test]
    async fn workbench_context_只取自己会话的快照() {
        let store = legion_core::sensing::MemoryWorkbenchContext::new();
        store.set("t1", "t1 的图", 1);
        store.set("t2", "t2 的图", 1);
        // 给 t2 装 hook —— 它只能看到自己的快照
        let sensor = legion_core::sensing::WorkbenchContextSensor::new(
            "t2",
            Arc::new(store) as Arc<dyn legion_core::sensing::WorkbenchContextSource>,
        );
        let sensors =
            SensingHook::with_workbench_context(SensingHook::default_sensors(), Arc::new(sensor));
        let hook = SensingHook::new(sensors);
        let mut c = ctx();
        hook.apply(&mut c).await.unwrap();
        let view = rendered(&c);
        assert!(view.contains("t2 的图"), "t2 要看到自己的：{view}");
        assert!(
            !view.contains("t1 的图"),
            "t2 不该看到 t1 的快照（会话隔离）：{view}"
        );
    }
    // ── 部门白板（#1748）──

    /// ⭐⭐ **board 必须排在 `time` 之前**（缓存判据，同 todo）。
    ///
    /// 而且同一个 sensor 出两个 reading：**`board_charter` 在前、`board_hint` 在后**。
    #[test]
    fn board_sits_before_time_and_charter_comes_before_hint() {
        struct BoardPair;
        impl Sensor for BoardPair {
            fn name(&self) -> &str {
                "board"
            }
            fn read(&self) -> Vec<Reading> {
                vec![
                    ("board_charter".to_string(), "章程".to_string()),
                    ("board_hint".to_string(), "计数".to_string()),
                ]
            }
        }
        let sensors = SensingHook::with_board(SensingHook::default_sensors(), Arc::new(BoardPair));
        let names: Vec<&str> = sensors.iter().map(|s| s.name()).collect();
        let board_pos = names.iter().position(|n| *n == "board").unwrap();
        let time_pos = names.iter().position(|n| *n == "time").unwrap();
        assert!(
            board_pos < time_pos,
            "board 必须在 time 之前（否则每分钟跟着重算）：{names:?}"
        );

        // 输出里的顺序 = reading 的顺序（compose 不排序）
        let board = sensors[board_pos].read();
        let composed = compose(&board).unwrap();
        let ci = composed.find("board_charter:").unwrap();
        let hi = composed.find("board_hint:").unwrap();
        assert!(ci < hi, "charter 在前、hint 在后：{composed}");
    }
}
