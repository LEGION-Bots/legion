//! **MCP 注册表** —— 「这个 agent 当前拥有哪些 MCP server」。
//!
//! # 它解决什么问题
//!
//! 之前：`ready_mounts()` 把**所有 Ready 的 server 挂给所有 agent**。
//!
//! ```text
//! // ❌ 删掉的写法
//! let ready: Vec<String> = mcp.list().filter(|s| s.is_ready()).collect();
//! ready.iter().filter_map(|id| mcp.mount(id).ok()).collect()
//! ```
//!
//! 后果：秒表一启动（原 `registerDemoServers` 里「注册完立刻 start」，
//! 2026-11-15 已拆），**t1、t2、所有人都拿到秒表工具** —— 哪怕根本没打开过那个工作台 tab。
//!
//! 这违反了两条既有设计：
//!
//! 1. **工作台属于会话**：打开 tab 即注册 / 关掉即卸载（AGENTS.md）
//! 2. **工具名不撞**：两个 agent 各挂一个同名 server 会出重名工具
//!
//! # ⭐ 核心概念分离：注册 ≠ 生效
//!
//! | 概念 | 含义 | 存在哪 |
//! |---|---|---|
//! | **注册**（本模块） | 这个 agent **当前拥有**这些 server | `HashMap<agentId, HashSet<serverId>>` |
//! | **生效** | toolset 里**真的能调** | `ToolSet`，**只在 turn 开始变** |
//!
//! > 「注册≠已经 toolset.add 进去了。只是说明这个 agent 当前拥有这些 mcp，
//! >  turn 启动的时候才加 toolset。」—— 煊 2026-11-02
//!
//! ## 为什么要分
//!
//! | 如果不分（实时改 toolset） | 分了之后 |
//! |---|---|
//! | turn 中间开关 tab ⇒ **当前 turn 的工具集变** | 当前 turn **完全不受影响** |
//! | `tools` 数组反复变 ⇒ **prompt cache 反复失效** | 一个 turn 内只变一次（TurnStart）|
//! | 开关 tab 可能跟 turn 抢跑 | **不抢跑**，对齐只发生在 turn 边界 |
//!
//! ⚠️ **cache 这条有硬依据**：`tools` 数组在 hashed request prefix 的**最前面**，
//! 改它——哪怕只增删一个工具——整个 prefix 就变了，**cache 全废**。
//! （Anthropic 的 `tool_addition` / `tool_removal` 也因此定在 **turn 之间**。）
//!
//! # ⭐ 三类 MCP 一视同仁
//!
//! 这个注册表**不区分** server 的类型：
//!
//! | 类型 | 怎么进注册表 |
//! |---|---|
//! | **内置 MCP App**（秒表） | 打开工作台 tab |
//! | **第三方 MCP App** | 打开工作台 tab |
//! | **侧载 MCP**（无 UI） | 将来由 MCP hub / agent 配置（#133）|
//!
//! ⇒ **挂载环节完全不区分。** 都是「查注册表 → `manager.mount(id)` → 装工具」。
//!
//! > 「如果我们的设计无法涵盖 mcp、mcp app（builtin）、mcp app（3party），
//! >  那我们的设计就有点问题了。」—— 煊 2026-11-02
//!
//! 判断「是不是工作台」只是**一个标记**（有 UI + `isWorkbench`），
//! **不影响挂载**。
//!
//! # ⚠️ 它不管什么
//!
//! - **不管 server 生命周期**（起来/停掉/重建）—— 那是 `McpManager` 的事
//! - **不管持久化** —— pin 持久化（#172）将来是「启动时往这里塞」
//! - **不管授权** —— 授权表管「许不许调」，这里管「有没有」

use std::collections::HashMap;
use std::time::{Duration, Instant};

use legion_core::domain::mcp::ToolFilter;

/// 「一个候选档位：**2 小时**」（#314 批 3 的原始口径；#1135 降级为候选）。
///
/// # ⚠️ 它**不再**是默认值（#1135，2026-11-27）
///
/// 默认已经是 **永久不摘**（`preferences.json` 里没 `mcpAttachTtlSecs` ⇒ 不扫 TTL）。
/// 这个常量现在只代表「设置页那几颗按钮里 2 小时那一档」，
/// **生产路径不读它** —— 真值来自 preferences，每 turn 现读盘。
///
/// 改名的理由就是防「同一个字符串两个答案」：旧名字 `ATTACH_TTL`
/// 读起来像「TTL 就这么长」，而它已经不掌事了。
///
/// # 数从哪来
///
/// 煊给的原始口径是「**2 小时 / 20 turn**」。这里取**墙钟 2 小时**为唯一判据，
/// 「≈20 turn」只是给人看的换算参照（一个活跃会话大致 6 分钟一轮）。
///
/// ## ⚠️ 为什么是墙钟，不是「轮数」
///
/// #314 §5.3 当时倾向「轮」，理由是「agent 不知道自己多久没说话了」。
/// 但**计时单位**和**扫描时机**是两件事，不该混：
///
/// | | 用什么 |
/// |---|---|
/// | 计时（TTL 有多长） | **墙钟** `Instant` —— 语义直白，且不依赖 turn 计数 |
/// | 扫描（什么时候摘） | **turn 边界** —— 别的地方摘了也不生效（工具集只在 turn 开始对齐）|
///
/// 用「轮」还要额外维护一个每 agent 的 turn 计数器，而它和墙钟表达的是同一件事 ——
/// 多一份状态就多一处能对不上。
///
/// ⚠️ **不要在别处再写一个 2 小时的魔法数** —— 要改就改设置页的档位表。
pub const ATTACH_TTL_2H: Duration = Duration::from_secs(2 * 60 * 60);

/// 「哪个 agent 拥有哪些 MCP server」。
///
/// ⚠️ **内存态**。持久化（pin 死）是另一个问题（#172），
/// 将来是「启动时读配置往这里塞」。
/// 一条 attach 记录 —— **规则 + 时间**（#314 批 3 / 4）。
///
/// ⚠️ 两者放一起不是图省事：它们回答的是**同一个问题的两个面** ——
/// 「这个 agent 现在还用不用它」。
/// 拆成两个表会出现「规则还在、时间没了」这种不可能状态。
#[derive(Debug, Clone)]
pub struct AttachEntry {
    /// ⭐ **agent 域过滤规则**（#314 批 4）。
    ///
    /// ⚠️ 存的是**规则**不是**快照** —— 每次 turn 按**当前**工具面重新求值。
    /// 存快照会退化成会过期的缓存，**跟懒启动是同一个错误**。
    pub filter: ToolFilter,
    /// TTL 起点（最后一次真正用它的时刻）
    pub last_used: Instant,
}

#[derive(Debug, Default)]
pub struct McpRegistry {
    by_agent: HashMap<String, HashMap<String, AttachEntry>>,
}

impl McpRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册：这个 agent 拥有这个 server（幂等），并**记下起始时间**。
    ///
    /// ## ⭐ 起始时间是什么（#314 批 3）
    ///
    /// 是 **TTL 的起点** —— 「这个 agent 上一次真正用它」的时刻。
    /// attach 那一刻也算用（人/agent 刚刚明确要它）。
    ///
    /// ⚠️ 已经挂着再 `attach` 一次**不重置**起点。
    /// 判据：**重复 attach 不是「使用」**。如果重置，agent 只要反复 attach
    /// 就能把 TTL 无限续上 —— 那 TTL 就形同虚设（绕过机制 = 机制不存在）。
    /// 真正续期只有一条路：[`Self::touch`]（工具真被调了）。
    pub fn attach(&mut self, agent_id: &str, server_id: &str, filter: ToolFilter) {
        use std::collections::hash_map::Entry;
        match self
            .by_agent
            .entry(agent_id.to_string())
            .or_default()
            .entry(server_id.to_string())
        {
            // 第一次挂：记规则 + 起点
            Entry::Vacant(v) => {
                v.insert(AttachEntry {
                    filter,
                    last_used: Instant::now(),
                });
            }
            // ⚠️ 已经挂着再 attach：**只更新规则，不重置计时**
            //
            // 两件事分开的理由：
            // - 规则该更新：agent 改主意（「我要 issue_* 而不是全部」）是**正当意图**
            // - 时间不能重置：重复 attach 不是「使用」。能重置的话，
            //   agent 只要反复 attach 就能把 TTL 无限续上 ⇒ 机制形同虚设
            Entry::Occupied(mut o) => {
                o.get_mut().filter = filter;
            }
        }
    }

    /// 注销。返回「本来有吗」——
    ///
    /// ⚠️ 返回值不是装饰：调用方靠它区分「真关掉了」和「本来就没开」。
    /// 不返回的话，前端关一个没开的 tab 也显示成功，出问题查不出来。
    pub fn detach(&mut self, agent_id: &str, server_id: &str) -> bool {
        self.by_agent
            .get_mut(agent_id)
            .map(|m| m.remove(server_id).is_some())
            .unwrap_or(false)
    }

    /// ⭐ **续期**：这个 agent 刚刚**真的用了**这个 server。
    ///
    /// 判据见 [`Self::attach`]：只有「工具被调用」才算用。
    ///
    /// 返回 `false` = 它本来就没挂着（或不归这个 agent）—— 调用方据此判断
    /// 「这次调用需不需要补挂」，不要静默变成一次隐式 attach：
    /// **用 = 续期，不是 = 新建**。没挂过就调不到，能调到必然挂着。
    pub fn touch(&mut self, agent_id: &str, server_id: &str) -> bool {
        match self
            .by_agent
            .get_mut(agent_id)
            .and_then(|m| m.get_mut(server_id))
        {
            Some(e) => {
                e.last_used = Instant::now();
                true
            }
            None => false,
        }
    }

    /// ⭐ **扫掉过期的**（turn 边界调用），返回被摘掉的 `(agent_id, server_id)`。
    ///
    /// ## 为什么在 turn 边界扫，而不是开 timer
    ///
    /// 整个注册表的设计就是「**只在 turn 开始改工具集**」（为了不破 prompt cache）。
    /// 在 turn 之外摘掉**没有任何效果** —— 工具集要等下一个 turn 才对齐。
    /// 开 timer 只是制造第二套时间源，还会在 turn 中间改状态，那是白改。
    ///
    /// ## ⚠️ 为什么按 agent 分别算，不按 server 全局算
    ///
    /// 「t2 在用 gitea」**不能**让 t1 的 attach 续命 —— t1 的上下文照样被占着。
    /// 平台域（server 要不要跑）和 agent 域（这个 agent 挂不挂）是两个维度，
    /// 合并会得出「别人用了我就不用过期」这种荒唐结论。
    pub fn sweep_expired(&mut self, ttl: Option<Duration>) -> Vec<(String, String)> {
        // ⭐ `None` = **永久不摘**（#1135 默认）—— 直接返回，一个都不扫。
        //
        // ⚠️ **不要用 `Duration::MAX` 兜**：那让「永久」变成一个魔数，
        //    等价语义全靠读的人自己推（#1135 正文里定过这条）。
        //    而「不扫」是一个**行为**，用一个 `Option` 说清比用一个够大的数装得像
        //    「反正不会到」要诚实得多 —— 后者在时钟回拨/溢出面前会有另一个答案。
        let Some(ttl) = ttl else {
            return Vec::new();
        };
        let now = Instant::now();
        let mut expired = Vec::new();
        for (agent, servers) in self.by_agent.iter_mut() {
            // ⚠️ 先收集再删 —— 边遍历边 remove 拿不到可变借用
            let dead: Vec<String> = servers
                .iter()
                .filter(|(_, e)| now.duration_since(e.last_used) >= ttl)
                .map(|(id, _)| id.clone())
                .collect();
            for id in dead {
                servers.remove(&id);
                expired.push((agent.clone(), id));
            }
        }
        expired
    }

    /// 这个 agent 拥有哪些 server（**排序过**，输出稳定）。
    ///
    /// ⚠️ 排序是为了让「同样的注册表两次调用结果一样」——
    /// `HashMap` 的顺序是随机的，不排会让日志/测试难比对。
    pub fn servers_of(&self, agent_id: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .by_agent
            .get(agent_id)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// ⭐ **这个 agent 对这个 server 的过滤规则**（没挂过 ⇒ `None`）。
    ///
    /// `mount_source` 每次 turn 拿它去筛工具 —— 所以拿到的必须是**规则**，
    /// 由调用方按当前工具面重新求值（不能存快照）。
    pub fn filter_of(&self, agent_id: &str, server_id: &str) -> Option<&ToolFilter> {
        self.by_agent
            .get(agent_id)
            .and_then(|m| m.get(server_id))
            .map(|e| &e.filter)
    }

    /// 这个 server 被**任何** agent 挂着吗
    ///
    /// ⚠️ **不是**「server 能不能停」的判据（#314 §11.6：进程不做空闲停机）。
    /// 它只回答「还有没有人在用」，要不要据此做事由调用方决定。
    pub fn is_referenced(&self, server_id: &str) -> bool {
        self.by_agent.values().any(|m| m.contains_key(server_id))
    }

    /// 某个 server 在某个 agent 上挂了多久（诊断 / 测试用）。
    pub fn attached_for(&self, agent_id: &str, server_id: &str) -> Option<Duration> {
        self.by_agent
            .get(agent_id)
            .and_then(|m| m.get(server_id))
            .map(|e| e.last_used.elapsed())
    }

    /// ⚠️ **只给测试用**：把某条 attach 的起始时间往前挪（模拟「很久以前挂的」）。
    ///
    /// ## 为什么需要它
    ///
    /// TTL 是真 2 小时。测试不可能 `sleep(2h)`，而 `Instant` **造不出任意时刻**
    /// （只能 `now()`），所以没法直接塞一个「过去的时间点」进去。
    ///
    /// 引 `Clock` trait 做可注入时钟是另一种办法，但那是**为一处测试改产品结构** ——
    /// 这个钩子更小，且语义直白（「把起点往回拨」）。
    ///
    /// ⚠️ `#[doc(hidden)]` + 名字带 `for_test`：这不是给人用的 API，
    ///    产品代码里出现它就说明有人想绕过正常的时间语义。
    #[doc(hidden)]
    pub fn backdate_for_test(&mut self, agent_id: &str, server_id: &str, age: Duration) -> bool {
        match self
            .by_agent
            .get_mut(agent_id)
            .and_then(|m| m.get_mut(server_id))
        {
            Some(e) => {
                // checked_sub 防下溢（age 比「开机到现在」还大时）
                if let Some(earlier) = e.last_used.checked_sub(age) {
                    e.last_used = earlier;
                }
                true
            }
            None => false,
        }
    }

    /// server 被删时清干净（不留悬空引用）
    /// 把某个 server 从**所有** agent 的清单里删掉，返回**从几个 agent 身上摘下来**。
    ///
    /// ⚠️ 删一个 server 是**全局动作**（`legion_mcp` 的 `remove` 用它）——
    /// 只删「我」那一份会留下别人的悬空引用（他们的工具会指向一个不存在的 server）。
    ///
    /// 返回值给 `remove` 用来如实报告「影响了几个 agent」，不是给人看的装饰。
    pub fn forget_server(&mut self, server_id: &str) -> usize {
        let mut n = 0;
        for m in self.by_agent.values_mut() {
            if m.remove(server_id).is_some() {
                n += 1;
            }
        }
        n
    }

    /// 全部清掉（agent 销毁时）
    pub fn forget_agent(&mut self, agent_id: &str) {
        self.by_agent.remove(agent_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_是幂等的() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch", ToolFilter::default());
        r.attach("t1", "stopwatch", ToolFilter::default());
        assert_eq!(r.servers_of("t1"), vec!["stopwatch"]);
    }

    /// ⭐ 核心：两个 agent 的注册表互不影响
    #[test]
    fn 两个_agent_互不影响() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch", ToolFilter::default());
        r.attach("t2", "excalidraw", ToolFilter::default());

        assert_eq!(r.servers_of("t1"), vec!["stopwatch"]);
        assert_eq!(r.servers_of("t2"), vec!["excalidraw"]);

        r.detach("t1", "stopwatch");
        assert!(r.servers_of("t1").is_empty());
        assert_eq!(r.servers_of("t2"), vec!["excalidraw"], "t2 不该受影响");
    }

    #[test]
    fn detach_返回本来有没有() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch", ToolFilter::default());
        assert!(r.detach("t1", "stopwatch"), "本来有 ⇒ true");
        assert!(!r.detach("t1", "stopwatch"), "本来没有 ⇒ false");
        assert!(
            !r.detach("没这个 agent", "stopwatch"),
            "没这个 agent ⇒ false"
        );
    }

    #[test]
    fn 没注册过的_agent_给空列表() {
        let r = McpRegistry::new();
        assert!(r.servers_of("ghost").is_empty());
    }

    #[test]
    fn servers_of_排序稳定() {
        let mut r = McpRegistry::new();
        for s in ["zebra", "alpha", "mike"] {
            r.attach("t1", s, ToolFilter::default());
        }
        // HashSet 顺序随机 ⇒ 必须排序才能断言
        assert_eq!(r.servers_of("t1"), vec!["alpha", "mike", "zebra"]);
    }

    #[test]
    fn is_referenced_看所有_agent() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch", ToolFilter::default());
        r.attach("t2", "stopwatch", ToolFilter::default());
        assert!(r.is_referenced("stopwatch"));
        assert!(!r.is_referenced("nobody"));

        r.detach("t1", "stopwatch");
        assert!(r.is_referenced("stopwatch"), "t2 还有 ⇒ 仍被引用");
        r.detach("t2", "stopwatch");
        assert!(!r.is_referenced("stopwatch"));
    }

    #[test]
    fn forget_server_清掉所有悬空引用() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch", ToolFilter::default());
        r.attach("t2", "stopwatch", ToolFilter::default());
        r.forget_server("stopwatch");
        assert!(r.servers_of("t1").is_empty());
        assert!(r.servers_of("t2").is_empty());
    }
}
