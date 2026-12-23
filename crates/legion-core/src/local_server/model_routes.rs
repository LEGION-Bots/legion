//! **逻辑名 → 真模型 + effort** 的路由表（issue #548 第 2 步）。
//!
//! # 一句话
//!
//! agent 的 `ChatClient.cfg.model` 里装的是**逻辑名**（`adai`），不是真模型名。
//! 真模型由这张表在**每次请求时**现查 —— 所以改配置下一轮就生效。
//!
//! # ⚠️⚠️ 这个文件里最重要的三个字：**硬编码**
//!
//! 提炼（`refine`）的 effort **必须是 `Low`，而且没有任何配置入口**。
//! 这不是「默认值」，是「唯一值」—— 差别看 [`REFINE_EFFORT`] 那段注释。
//!
//! # 逻辑名的形状
//!
//! | 是谁 | 逻辑名 | 例 |
//! |---|---|---|
//! | 某个 agent 的**对话** | `<agent_id>` | `adai` |
//! | 某个 agent 的**提炼** | `<agent_id>:refine` | `adai:refine` |
//!
//! ## ⚠️ 为什么提炼要带 agent 前缀，而不是固定一个 `refine`
//!
//! 早先的设计是「所有 agent 共用一个固定逻辑名 `refine`」。那个形状在
//! **「提炼模型继承主 agent」**这条定了之后就不成立了 —— 固定名没有「谁的主 agent」这个信息。
//!
//! 而 `adai:refine` 自带那个信息 ⇒ 一个逻辑名就能同时表达：
//!
//! ```text
//! 模型：继承 adai 的（记账正确 —— 用户用谁家模型，提炼就用谁家的）
//! effort：硬编码 Low（跟 adai 配了什么**完全无关**）
//! ```
//!
//! ⇒ 「继承 model」和「锁死 effort」在同一处实现，结构上不可能只做到一半。

use std::collections::HashMap;
use std::sync::RwLock;

/// 提炼逻辑名的后缀。
///
/// ⚠️ 用 `:` 不用 `-` / `.`：逻辑名里可能出现 `-`（`my-agent`），
/// 用 `-refine` 会把 `my-agent-refine` 这种**合法 agent 名**误判成提炼。
/// `:` 在 agent id 里是非法字符（id 就是目录名，macOS/Windows 都不允许），
/// 所以拿它做分隔符**不可能撞车**。
pub const REFINE_SUFFIX: &str = ":refine";

/// 思考强度档位。
///
/// ⚠️ 这个词表必须跟上游 `ReasoningEffort` 的序列化形式**逐字一致**
/// （`ides-llm-chat` 的 `ChatConfig.reasoning_effort` 最终序列化成这些字符串）。
/// 对不上的后果是上游 400，而报错完全看不出是我们的锅。
///
/// ## ⚠️ serde 用 `snake_case`（#612）
///
/// 因为要进 `legion.toml`（`AgentProfile.effort`）—— 用户在配置文件里看到
/// `effort = "xhigh"` 比 `"Xhigh"` 自然，也跟 `as_str()` 一致。
/// **同一个值不该有两种拼法**：配置里一种、请求体里另一种，迟早对不上。
///
/// `rename_all` 之后 `Xhigh` → `"xhigh"`，跟 [`Self::as_str`] 逐字一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelEffort {
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
}

impl ModelEffort {
    /// 给请求体用的字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
        }
    }

    /// 从配置里读（`legion.toml` 里人会写 `"high"`）。
    ///
    /// ⚠️ 大小写不敏感，但**只认这几个词** —— 拼错了要能报出来，
    /// 不能悄悄当成 `None`（那等于用户以为设了 high，实际是默认最重档）。
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "minimal" => Some(Self::Minimal),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" => Some(Self::Xhigh),
            _ => None,
        }
    }
}

/// ⚠️⚠️⚠️ **提炼的 effort —— 硬编码，全仓唯一来源。**
///
/// # 为什么是 `const` 而不是「默认值」
///
/// ```text
/// ❌ 默认值 —— 能改，等于留了个口子
///    let effort = cfg.refine_effort.unwrap_or(ModelEffort::Low);
///
/// ✅ 硬编码 —— 没有任何其他来源
///    let effort = REFINE_EFFORT;
/// ```
///
/// 这个 `const` **不进 `legion.toml`、不从 `AgentSpec` 读、没有环境变量、
/// 不解析请求体**。想改它只能改这一行源码并重新编译。
///
/// # 为什么这条不让步（实测数据，不是理论担忧）
///
/// `deepseek-v4-pro`，同一道题各测 3 次取中位：
///
/// | 配置 | reasoning 中位 |
/// |---|---|
/// | 不传 effort | **169 字符** |
/// | 只传 `low` | **86** |
///
/// ⇒ **「不设 ≠ 用默认档，而是用最重档」。**
///
/// 后果两个，都不是「慢一点」：
///
/// 1. **写小作文** —— 思考越长越在正文里发散，提炼结果变散文，**没法当 REM 用**
/// 2. **卡死代谢队列** —— 提炼是后台串行任务，一次思考几分钟把整个代谢堵住。
///    而「堵住」的意思是**记忆不再更新，但没有任何报错**，用户只觉得「它变笨了」
///
/// ⇒ 这是整个方案里**唯一一个「一旦漏掉就静默坏掉」的参数**。
///   别处可以「遇到问题再解决」，这条不行 —— 因为它的失败**没有信号**。
///
/// 事故档案：`docs/postmortems/951-self-refine-metabolism.md`（180s 超时 + nginx 504）。
pub const REFINE_EFFORT: ModelEffort = ModelEffort::Low;

/// 一个逻辑名对应什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPreset {
    /// ⭐ **哪个 provider 的模型**。
    ///
    /// # ⚠️⚠️ 为什么这个字段不能省（#487）
    ///
    /// 不同 provider **必然重名** —— `gpt-4o`、`deepseek-flash` 谁都有。
    /// 只按 `model` 标识的话，用户切了 provider，另一个 provider 的**同名模型会静默生效**：
    ///
    /// - 花钱的账户变了
    /// - 模型能力可能完全不同
    /// - **界面上看不出来任何变化**
    ///
    /// ⇒ 唯一标识必须是 `(provider_id, model)`。
    ///
    /// 这跟 [`REFINE_EFFORT`] 是同一条判据：**「漏了就静默坏掉」的参数**。
    /// 漏它不报错，只让用户悄悄花错钱。
    pub provider_id: String,
    /// 真模型名（`deepseek-flash` / `opencode-go/qwen3.8-flash` …）。
    ///
    /// ⚠️ 用 `/models` 返回的 **`id`**，不是 `name`。拿显示名当 model 会 400
    /// （实测：`deepseek-v4.1-flash` / `deepseek-v4.1-flash-vision` 都 400）。
    pub model: String,
    /// 思考档位。`None` = **不传这个字段**（⚠️ 不等于「默认档」，见 [`REFINE_EFFORT`]）。
    pub effort: Option<ModelEffort>,
}

/// 逻辑名里角色那一段的解析结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteRole {
    /// 跟用户对话。
    Chat,
    /// 记忆提炼。**effort 会被强制成 [`REFINE_EFFORT`]。**
    Refine,
}

/// 拼一个 agent 的**对话**逻辑名。
pub fn chat_route_name(agent_id: &str) -> String {
    agent_id.to_string()
}

/// 拼一个 agent 的**提炼**逻辑名。
pub fn refine_route_name(agent_id: &str) -> String {
    format!("{agent_id}{REFINE_SUFFIX}")
}

/// 拆逻辑名：`"adai:refine"` → `("adai", Refine)`；`"adai"` → `("adai", Chat)`。
///
/// ⚠️ 只剥**一次**后缀。`a:refine:refine` 会被当成「agent 叫 `a:refine` 的对话」——
/// 那不是合法 agent id，但这里**不做合法性校验**（那是创建 agent 时的事）。
/// 硬塞合法性检查只会让这个纯函数多一个不可能失败的错误分支。
pub fn split_route_name(name: &str) -> (&str, RouteRole) {
    match name.strip_suffix(REFINE_SUFFIX) {
        Some(base) => (base, RouteRole::Refine),
        None => (name, RouteRole::Chat),
    }
}

/// 一次解析的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRoute {
    /// ⭐ 该发给**哪个** provider（见 [`ModelPreset::provider_id`]）。
    pub provider_id: String,
    /// 该发给上游的真模型名。
    pub model: String,
    /// 该发给上游的 effort。`None` = 不带这个字段。
    pub effort: Option<ModelEffort>,
    /// 这个结果是怎么来的 —— **排查时全靠它**。
    pub source: RouteSource,
}

/// [`ResolvedRoute`] 的来源。日志里要打出来，否则「为什么用了这个模型」没法查。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteSource {
    /// 查表命中（对话）。
    Configured,
    /// 提炼：模型继承同 agent 的对话，effort 硬编码。
    Refine,
    // ⚠️ **没有 `Default` 变体了** —— #648 删掉的，别再加回来。
    //
    // 它曾经是「查不到 ⇒ 用平台默认」的标记，而且是个**合法返回值**而不是错误分支。
    // 那正是 #641 能藏那么久的原因：配了 model 的 agent 静默落 Default，
    // 三样配置全失效，却没有任何错误、日志里也看不出。
    //
    // 现在查不到就是 `Err(RouteError::LogicNameNotConfigured)`。
    // 枚举里只有「真的解析出了一个模型」的两种方式，**失败不进这个枚举**。
}

/// [`resolve`] 失败的原因。
///
/// ## 为什么需要它（#612）
///
/// 以前「逻辑名查不到」会静默换成写死的 `deepseek-flash`。
/// 那等于「你说的名字我不认识，我替你换一个」：
///
/// - 用户配了 custom provider ⇒ 一个他不认识的模型名发到上游 ⇒ 404，
///   而报错完全看不出是我们的锅
/// - 就算上游碰巧认（magpie 会裸名透传）—— 那是**巧合**，不是结构
///
/// ⇒ 宁可报「还没有默认模型」，也不要报「model not found」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteError {
    /// 表里没有这个逻辑名 —— **这个 agent 没配模型**。
    ///
    /// # ⚠️⚠️ 这条错误取代了旧的 `NoDefaultModel`（#648）
    ///
    /// 以前查不到会落 `RouteSource::Default`，用平台默认模型兜底。拆掉兜底之后
    /// 它就是**明确的失败**，而且**错因变了**：
    ///
    /// | | 旧文案 | 新文案 |
    /// |---|---|---|
    /// | 说的是 | 「平台没有默认模型」 | 「**这个 agent 没配模型**」 |
    /// | 指向的动作 | 去登录 | **去选择器里选一个** |
    ///
    /// ⚠️ 这个区别很重要：兜底拆掉之后，#649 保证了「进主页时清单一定齐」，
    ///    所以「平台没默认模型」这个错因**基本不会出现**了。
    ///    现在查不到的真因几乎只有一个：**这个 agent 的 `legion.toml` 里没有 `model`**。
    ///
    ///    把文案继续写成「去登录」会把人指到错误的方向 —— 他了登录，然后还是不行。
    LogicNameNotConfigured {
        /// 请求里带的逻辑名（日志 / 报错里要说清是哪个）。
        logical: String,
    },
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LogicNameNotConfigured { logical } => write!(
                f,
                "模型路由失败：逻辑名 {logical:?} 没有配置模型。\n\
                 这不是网络问题，也不是登录问题 —— **是这个 agent 自己没选模型**。\n\
                 去模型选择器里给它选一个（会写进 `legion.toml` 的 `model` + `provider`）。\n\
                 \n\
                 ⚠️ 如果它的 `legion.toml` 里**明明有** `model`，那是另一回事：\
                    说明路由表没跟着重载，属真 bug，请带这条日志报障。"
            ),
        }
    }
}

impl std::error::Error for RouteError {}

/// 路由表：逻辑名 → [`ModelPreset`]。
///
/// # ⚠️ 为什么用 `RwLock` 而不是「构造时定死」
///
/// 第 2 步的验收判据是**「改配置下一轮就生效」** —— 不重启。
/// 表必须能在运行期被换掉（壳里改完 agent 的模型就 `replace_all` 一次）。
///
/// 读多写极少（每轮请求读、用户点一次选择器写一次）⇒ `RwLock` 正好。
/// 用 `Mutex` 会让所有并发请求排队，而它们其实互不影响。
///
/// ⚠️ **锁里只做查表**：不在持锁期间发网络请求。`resolve` 只用 `&self` +
///    极短的读锁，返回的是**克隆出来的值**，锁立刻释放。
/// ⚠️ `Debug` 是给 `LlmUpstream` 的 derive 用的（它那个结构体整体 derive Debug）。
/// 打出来的内容**不含凭据** —— 表里只有模型名和档位。
#[derive(Debug)]
pub struct RouteTable {
    presets: RwLock<HashMap<String, ModelPreset>>,
    /// ⭐ **平台自营的那个 provider 叫什么**。
    ///
    /// # ⚠️⚠️ 它跟 `default_model` 不是一对（#648 之后尤其是）
    ///
    /// 以前它俩是「查不到时用哪个 provider 的哪个模型」的两半。模型那半删了，
    /// 它留下来是因为**它回答的不是同一个问题**：
    ///
    /// | 用到它的地方 | 问的是什么 |
    /// |---|---|
    /// | `rewrite_request_body` 的 `dflt()`（请求非 JSON / 没有 `model` 字段）| 这次请求没带 provider 信息，该发给谁 |
    /// | `GET /v1/models` | 没有 body，该转发给谁 |
    /// | `load_from_profiles`（`legion.toml` 没写 `provider` 的老 profile）| 没指定就是平台自营那条 |
    ///
    /// ⇒ 它回答的是「**没指定时是哪个**」，不是「**查不到时替你挑一个模型**」。
    ///   前者是**事实**（平台就一条自营的），后者是**决策**。决策归 model-selector。
    ///
    /// ⚠️ 由**装配层**决定它叫什么（dgc / env / …）—— core 不猜。
    /// 猜一个字面量就等于隐式约定，而隐式约定是错的。
    default_provider: String,
    // ⚠️⚠️ **这里没有 `default_model` / `default_effort`** —— #648 删掉的，别再加回来。
    //
    // 以前有两个字段回答「逻辑名查不到时用哪个模型的哪个档」，`resolve` 查不到就落
    // `RouteSource::Default` 用它们兜底。那条路拆了（煊 2026-11-18）：
    //
    // > 「默认模型自动策略我觉得 router 不用管，应该是 model-selector 的行为。
    // >  router 静默兜底越兜越莫名其妙。」
    //
    // 现在「用哪个模型」的唯一来源是 `presets`（= 用户的 `legion.toml`）：
    // 查到就用，查不到就**报错**。
    //
    // 「用户没选过的时候用什么」这件事归 **model-selector**，它的产物是
    // **显式写进 `legion.toml` 的 model + provider**（#649 第二步：建 agent 时
    // 就定下来，老的登录时自动补齐）。
    //
    // ⚠️ `default_provider` **保留**，但它的语义变了 —— 见那个字段的注释。
}

impl RouteTable {
    /// 造一张表 —— **空表**，`presets` 等 `load_from_profiles` 来填。
    ///
    /// # ⚠️ 为什么没有「默认模型」参数（#648）
    ///
    /// 以前有 `new(default_provider, default_model)` 和
    /// `new_pending(default_provider)` 两个构造器，区别就是「知不知道默认模型」。
    /// 默认模型这个概念删掉之后，**两个构造器变成同一个** ⇒ 合并。
    ///
    /// 以前 `new_pending` 的文档里写着：
    ///
    /// > 默认模型要等 dgc 回 `available-models`（#612），或者等用户登录。
    /// > 在那之前 `resolve()` 碰上查不到的逻辑名会返回 `NoDefaultModel`
    /// > —— **不会静默挑一个**。
    ///
    /// 现在**永远**是这个行为：查不到就报错，不等任何东西。
    ///
    /// ## ⚠️ 这跟「零配置也能跑」的取舍
    ///
    /// 以前写死 `deepseek-flash` 保证了「表空也能跑」。但那个保证是**假的**：
    /// 它靠的是上游网关恰好认这个名字（magpie 做了裸名透传）。换到不认的网关，
    /// 现象是 404，而且**报错完全看不出是我们的锅**。
    ///
    /// 后来改成「落平台默认模型」，但那条路每加一层就多一个「看着正常其实错了」
    /// 的状态（#641 就是这么藏住的）。
    ///
    /// ⇒ 现在：**查不到就说查不到**。而「一定有模型」这件事由创建/迁移保证（#649）。
    pub fn new(default_provider: impl Into<String>) -> Self {
        Self {
            presets: RwLock::new(HashMap::new()),
            default_provider: default_provider.into(),
        }
    }

    /// 平台默认 provider（日志 / 报错里要说清楚是哪个）。
    pub fn default_provider(&self) -> &str {
        &self.default_provider
    }

    /// 设/改一条。
    pub fn set(&self, name: impl Into<String>, preset: ModelPreset) {
        if let Ok(mut w) = self.presets.write() {
            w.insert(name.into(), preset);
        }
    }

    /// 整表替换 —— 壳里「重新读一遍配置」时用这个。
    ///
    /// ⚠️ 用替换而不是「清空 + 逐条 insert」：后者中间会有一个**空表的瞬间**，
    /// 那个瞬间进来的请求全部落到 `Default`，表现为「偶尔一次用了默认模型」。
    pub fn replace_all(&self, presets: HashMap<String, ModelPreset>) {
        if let Ok(mut w) = self.presets.write() {
            *w = presets;
        }
    }

    /// 当前表的一份快照（测试 / 排查用）。
    pub fn snapshot(&self) -> HashMap<String, ModelPreset> {
        self.presets.read().map(|r| r.clone()).unwrap_or_default()
    }

    /// ⭐ **核心**：逻辑名 → 真模型 + effort。
    ///
    /// # 规则（三条，按优先级）
    ///
    /// | 输入 | model | effort |
    /// |---|---|---|
    /// | `adai:refine` | 查表 `adai` 的 → 没有就 `default_model` | **`REFINE_EFFORT`（硬编码）** |
    /// | `adai`（表里有） | 表里的 | 表里的 |
    /// | `adai`（表里没有） | `default_model` | `default_effort` |
    ///
    /// # ⚠️⚠️ refine 那条为什么「继承 model 但不继承 effort」
    ///
    /// 两件事分开的原因完全不同：
    ///
    /// - **model 跟随**是**记账正确的必然结果**：用户选我们的模型就走 new-api
    ///   （成本已在 token 税里收过）；用户选自己的 provider，提炼就用他自己的
    ///   key、他自己的账单。跟随就够了，不需要写「自定义 provider 就换个便宜模型」的分支。
    /// - **effort 不跟随**是**唯一不能松的**：见 [`REFINE_EFFORT`]。
    ///
    /// # ⚠️ 现在是 `Result`（#612）
    ///
    /// 以前返回裸 `ResolvedRoute`，查不到时静默填一个写死的模型名。
    /// 现在默认模型的真来源是 dgc 的 `available-models`，**它可能还没拉下来**
    /// （没登录 / 没网）—— 那种情况下必须报错，不能编一个。
    pub fn resolve(&self, logical: &str) -> Result<ResolvedRoute, RouteError> {
        let (base, role) = split_route_name(logical);
        let table = self.presets.read().ok();

        // ── 提炼：先单独处理 ──
        //
        // ⚠️ 这一段**故意在所有分支之前**，而且**不读表的 effort 字段**。
        //    把它写进下面那个通用分支里（比如 `preset.effort.or(Some(Low))`）
        //    就变成了「用户配了 effort 就听用户的」—— 那正是 #951 复活的形状。
        if role == RouteRole::Refine {
            // ⚠️ provider 跟 model **一起继承** —— 两者必须来自同一条 preset。
            //    分别取会造出「模型来自 A、上游来自 B」这种组合，而那个组合
            //    没有对应的真实上游。
            // ⚠️ 没命中 ⇒ **报错**，不再继承什么默认模型（#648）。
            //
            //    以前那条 `None => (default_provider, default_model)` 分支在兜底：
            //    主对话都没配模型的 agent，提炼也替它挑一个。现在不挑了。
            //
            //    ⚠️ 这条**必须**跟对话路径同一个判据 —— 否则会出现
            //       「对话报错、提炼却还在偷偷用一个模型」，那是更差的形状：
            //       用户看到对话失败，后台却在花钱。
            let Some(p) = table.as_ref().and_then(|t| t.get(base)) else {
                return Err(RouteError::LogicNameNotConfigured {
                    logical: logical.to_string(),
                });
            };
            let (provider_id, model) = (p.provider_id.clone(), p.model.clone());

            return Ok(ResolvedRoute {
                provider_id,
                model,
                // ⚠️⚠️ 硬编码。没有 `unwrap_or`、没有配置入口、没有 fallback。
                effort: Some(REFINE_EFFORT),
                source: RouteSource::Refine,
            });
        }

        // ── 对话：查表 ──
        if let Some(p) = table.as_ref().and_then(|t| t.get(logical)) {
            return Ok(ResolvedRoute {
                provider_id: p.provider_id.clone(),
                model: p.model.clone(),
                effort: p.effort,
                source: RouteSource::Configured,
            });
        }

        // ── 查不到：**报错**，不兜底（#648）──
        //
        // 煊 2026-11-18：
        //
        // > 「默认模型自动策略我觉得 router 不用管，应该是 model-selector 的行为。
        // >  router 静默兜底越兜越莫名其妙。」
        //
        // # 为什么删掉兜底（而不是换个更好的默认值）
        //
        // 同一条链上它已经**退化过三次**：
        //
        // | 兜底层 | 它掩盖了什么 |
        // |---|---|
        // | 写死 `deepseek-flash` | 「平台默认模型」这个事实根本不存在 | 换网关就 404 |
        // | 落平台默认模型 | 默认 provider 和默认模型来自**两个不同的 provider** | magpie 透传才碰巧能跑 |
        // | `Default` 是**合法路径**而非错误分支 | 「配了没生效」全静默 | #641 配了 model 反而挂 |
        //
        // 规律：**每加一层兜底，就多一个「看起来正常但其实错了」的状态，
        // 而下一层兜底会把上一层的错掩盖掉。**
        //
        // ⇒ 现在它是一条**明确的错误**。而「一定有模型」由别处保证：
        //   · 新建 agent 时就落盘（#649 第二步）
        //   · 老 agent 登录时自动补齐（同一步）
        Err(RouteError::LogicNameNotConfigured {
            logical: logical.to_string(),
        })
    }

    /// 这个逻辑名**配过**吗（不算默认路径）。
    ///
    /// 给日志用：`resolve` 返回 `Default` 时打一条 warn，
    /// 否则「我明明配了 adai 怎么没用」会被当成代码 bug 查半天。
    pub fn is_configured(&self, logical: &str) -> bool {
        let (base, role) = split_route_name(logical);
        let key = if role == RouteRole::Refine {
            base
        } else {
            logical
        };
        self.presets
            .read()
            .map(|t| t.contains_key(key))
            .unwrap_or(false)
    }
}

/// ⭐ 把「用户给每个 agent 配的模型」装进路由表。
///
/// # 为什么需要它（不然整条链是断的）
///
/// `AgentProfile.model` 只是**存在磁盘上**。router 每请求查的是**表**。
/// 中间没人搬这一下的话，现象是：用户改了配置、重启、**什么都没变** ——
/// 而且没有任何报错（`resolve` 会静默落到 `Default`）。
///
/// # ⚠️ 用 `replace_all` 而不是逐条 `set`
///
/// 因为「用户把某个 agent 的模型**删了**」也必须生效 —— 逐条 set 的话
/// 那条旧记录会永远留在表里，表现为「删了配置它还在用旧的」。
///
/// ⚠️ 只搬 `Some(model)` 的。`None`（没配过）**不进表** ——
/// 进表反而把它钉死成某条 route，而 `None` 的语义是「用 agent id 当逻辑名，
/// 等用户来填」，那是 `AgentSpec::route_name()` 的事。
///
/// # ⚠️⚠️ 表 key 是 **agent id**，value.model 是 **真模型名**
///
/// 这两件事以前被搞混过（#641）：`AgentSpec::route_name()` 拿 `profile.model`
/// （真模型名）当逻辑名去查表 ⇒ 永远查不到 ⇒ 配了 model 的 agent 三样全失效。
/// 所以这里插的 key **只能是 `p.id`**，而请求侧的逻辑名也只能是 agent id。
/// 两边任何一个改成「用户配的名字」，这个 bug 就原样复活。
pub fn load_from_profiles<'a>(
    table: &RouteTable,
    profiles: impl IntoIterator<Item = &'a crate::AgentProfile>,
) -> usize {
    let mut map: HashMap<String, ModelPreset> = HashMap::new();
    for p in profiles {
        if let Some(model) = &p.model {
            // ⚠️ 绊线（#641）：`model` 字段里塞了个**逻辑名**就长这样 ——
            //    历史上那条错注释（「存的是 `adai` 这种逻辑名」）正是教人往里写 id 的。
            //
            //    不拦（罕见情况下模型 id 真可能跟 agent 同名），但必须喊一声：
            //    不喊的话现象是上游 404 `model not found`，从报错上完全看不出
            //    是我们的字段语义搞错了。
            if model == &p.id {
                eprintln!(
                    "[llm-router] ⚠️ agent {:?} 的 model 字段写的是 {:?}，跟它的 id 一样。\
                     \n   这通常是「逻辑名」被写进了 `model` —— 那个字段只装**真模型名**。",
                    p.id, model
                );
            }
            map.insert(
                p.id.clone(),
                ModelPreset {
                    // ⚠️ profile 里没写 provider ⇒ **平台默认**（老 profile 都是这种）。
                    //    写成空串或 "custom" 都是编默认值 —— 那会让「没配」
                    //    和「配了一个叫 custom 的」分不开。
                    provider_id: p
                        .provider
                        .clone()
                        .unwrap_or_else(|| table.default_provider().to_string()),
                    model: model.clone(),
                    // ⭐ effort 现在也进表了（#612）—— `AgentProfile.effort` 有了。
                    //
                    // ⚠️ 它只影响**对话**那条路。提炼走 `REFINE_EFFORT`（硬编码 low），
                    //    在 `resolve` 里连看都不看表的 effort —— 那是 #951 事故换来的判据。
                    effort: p.effort,
                },
            );
        }
    }
    let n = map.len();
    table.replace_all(map);
    n
}

/// 整表替换的**进程级串行锁**（#721）—— 从壳（`model_cmds.rs`）搬来（#1738）。
///
/// # 为什么需要它
///
/// 重读路由表（[`reload_from_profiles`]）不是「增量改表」，而是**从盘读全表 →
/// `replace_all` 整表替换**。两个写者交错时，先读快照的那个会把后写的那个盖掉：
///
/// ```text
/// auth_login    读盘快照 {old}          ← 此刻 t1 还没写
/// create_agent  写 t1，替换成 {old, t1}
/// auth_login    替换成 {old}            ← t1 从内存表消失，但盘上有
/// ```
///
/// ⇒ **重启才自愈**。症状与 #654 一模一样，成因完全不同。
///
/// # ⚠️ 这是真并发，不是理论上的可能
///
/// | 调用者 | 形状 | 跑在哪 |
/// |---|---|---|
/// | `auth_login` → `prime_after_login` → `migrate_missing_models_at` | `async fn` | runtime 线程 |
/// | `create_agent` | 同步 `fn` | 主线程 |
///
/// 触发窗口：**登录成功后立刻新建 agent**。
///
/// # ⚠️ 所有整表替换都要走这里
///
/// 现在有两条 `load_from_profiles` 调用链（启动装表 / 写盘后重载），两条都走
/// 这把锁。**别在外面直接调 `load_from_profiles`** —— 那等于让不变量只在一处成立，
/// 而「同一个不变量只在一处成立」就是 #654 的成因。
///
/// # ⚠️ 别在闭包里调 `apply_agent_write`
///
/// std 的 `Mutex` **不可重入**，会当场死锁。现在三个调用点都只是「写一次盘」。
///
/// # 中毒怎么办
///
/// 吃下去继续用（`unwrap_or_else`）。这把锁保护的是「两次整表替换不要交错」，
/// 不是「数据必须绝对正确」—— 毒化后直接失败会让后续所有改模型都不可用，那更糟。
pub fn with_table_write<T>(f: impl FnOnce() -> T) -> T {
    static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    f()
}

/// 真正干活的那一段（**不拿锁** —— 调用方要么已持锁，要么走 [`reload_from_profiles`]）。
fn reload_routes_now(roots: &crate::paths::Roots) -> Result<usize, String> {
    use crate::ports::ProfileStore as _;

    let Some(routes) = crate::local_server::global().and_then(|s| s.routes()) else {
        // 没起 server / 没接 llm ⇒ 没有路由表（测试、viewer）—— 不是错误
        return Ok(0);
    };
    let profiles = crate::FsProfileStore::new(roots.profiles())
        .list()
        .map_err(|e| format!("读 profile 列表失败：{e}"))?;
    Ok(load_from_profiles(&routes, &profiles))
}

/// 从**盘上的 profiles** 重读整张路由表（**自己拿 [with_table_write] 的锁**）。
///
/// 壳的启动（在 `migrate_missing_models` 之后）和将来的 CLI 都走这里 ——
/// 以前这段「读 profile 列表 → `load_from_profiles`」在两个地方各写一遍
/// （壳的 `main.rs` 装表 + `model_cmds.rs` 重载），#1738 收成一处。
///
/// # 返回
///
/// 装进去几条。没起 router ⇒ `Ok(0)`（不是错，见 [`reload_routes_now`]）。
pub fn reload_from_profiles(roots: &crate::paths::Roots) -> Result<usize, String> {
    with_table_write(|| reload_routes_now(roots))
}

/// 跟 [`reload_from_profiles`] 一样，**但调用方已经拿着 [with_table_write] 的锁**。
///
/// 给「写盘 + 重载」必须在同一个临界区里的那条链用（壳的 `apply_agent_write`）。
/// ⚠️ 没拿锁就别调它 —— 那是把 #721 绕过去。
pub fn reload_from_profiles_locked(roots: &crate::paths::Roots) -> Result<usize, String> {
    reload_routes_now(roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> RouteTable {
        let t = RouteTable::new("test-provider");
        t.set(
            "adai",
            ModelPreset {
                provider_id: "test-provider".into(),
                model: "deepseek-v4-pro".into(),
                effort: Some(ModelEffort::High),
            },
        );
        t.set(
            "t1",
            ModelPreset {
                provider_id: "test-provider".into(),
                model: "qwen3.8-flash".into(),
                effort: None,
            },
        );
        t
    }

    // ── 逻辑名 ──────────────────────────────────────────────

    #[test]
    fn 提炼逻辑名带_agent_前缀_因为模型要继承主_agent() {
        assert_eq!(refine_route_name("adai"), "adai:refine");
        assert_eq!(refine_route_name("t1"), "t1:refine");
        // 对话那条就是 agent id 本身
        assert_eq!(chat_route_name("adai"), "adai");
    }

    #[test]
    fn 拆逻辑名_只剥一次后缀() {
        assert_eq!(split_route_name("adai"), ("adai", RouteRole::Chat));
        assert_eq!(split_route_name("adai:refine"), ("adai", RouteRole::Refine));
        // 带 `-` 的 agent 名不会被误判 —— 这正是用 `:` 不用 `-` 的理由
        assert_eq!(split_route_name("my-agent"), ("my-agent", RouteRole::Chat));
        assert_eq!(
            split_route_name("my-agent:refine"),
            ("my-agent", RouteRole::Refine)
        );
    }

    // ── ⚠️⚠️ 这里开始是「不能坏」的判据 ──────────────────────

    #[test]
    fn 提炼永远_low_哪怕主_agent_配了_high() {
        // 这是整个方案里最重要的一条。
        //
        // 事故档案 951：提炼的 effort 继承了主 agent ⇒ 180s 超时 + 卡死代谢队列。
        // 那次是「复用同一个 client」造成的；router 化之后两个请求长得一样，
        // 如果这里漏了，事故**原样复活**，而且隔着一层 router 更难查。
        let t = table();
        let r = t.resolve("adai:refine").unwrap();

        assert_eq!(r.model, "deepseek-v4-pro", "模型要继承主 agent");
        assert_eq!(
            r.effort,
            Some(ModelEffort::Low),
            "⚠️ effort 必须是 Low —— 主 agent 配的是 High，这里绝不能跟着"
        );
        assert_eq!(r.source, RouteSource::Refine);
    }

    #[test]
    fn 提炼_low_跟主_agent_的每个档位都无关() {
        // 穷举：主 agent 配任何档位（含不配），提炼都必须是 Low。
        // 只测「high → low」不够 —— 漏掉的可能是某个特定分支。
        for effort in [
            None,
            Some(ModelEffort::Minimal),
            Some(ModelEffort::Low),
            Some(ModelEffort::Medium),
            Some(ModelEffort::High),
            Some(ModelEffort::Xhigh),
        ] {
            let t = RouteTable::new("test-provider");
            t.set(
                "a",
                ModelPreset {
                    provider_id: "test-provider".into(),
                    model: "m".into(),
                    effort,
                },
            );
            assert_eq!(
                t.resolve("a:refine").unwrap().effort,
                Some(ModelEffort::Low),
                "主 agent 配 {effort:?} 时，提炼仍然必须是 Low"
            );
        }
    }

    /// ⚠️ **主 agent 没配过 ⇒ 提炼也报错**（#648 改了这里的语义）。
    ///
    /// # 以前为什么是 `ok` + 落默认
    ///
    /// 那时候有兜底，所以「没配过」是个能跑的合法状态，测试只能验「effort 仍是 Low」。
    ///
    /// # 现在为什么必须报错
    ///
    /// 兜底拆了，提炼那边**同样是查不到**。如果它还返回 `Ok`，就会出现最差的形状：
    ///
    /// ```text
    /// 对话：报错（用户看得到）
    /// 提炼：偷偷用一个模型跑着（用户看不到，还在花钱）
    /// ```
    ///
    /// ⇒ 两条路必须用**同一条判据**。这条测试守的就是这个一致性。
    ///
    /// ⚠️ 而「一定配了模型」由 #649 保证（建 agent 时落盘 / 老 agent 登录时补齐），
    ///    所以生产上不该出现这个错 —— 真出现了说明迁移或创建那条链断了。
    #[test]
    fn 主_agent_没配过_提炼也报错_不再偷偷落默认() {
        let t = RouteTable::new("test-provider");
        let err = t
            .resolve("never-configured:refine")
            .expect_err("主 agent 没配过，提炼也不该能跑");

        assert!(
            matches!(err, RouteError::LogicNameNotConfigured { .. }),
            "必须是配置缺失那条错误，实际：{err:?}"
        );
    }

    // ⚠️ `平台默认_effort_永远不影响提炼` 已删（#648）——
    //    `default_effort` 这个字段整个没了，没有「平台默认 effort」可波及。
    //    提炼「永远 Low」那条判据仍在，见上面那两条测试。

    // ── 对话那条 ────────────────────────────────────────────

    #[test]
    fn 对话查表命中就用表里的() {
        let r = table().resolve("adai").unwrap();
        assert_eq!(r.model, "deepseek-v4-pro");
        assert_eq!(r.effort, Some(ModelEffort::High));
        assert_eq!(r.source, RouteSource::Configured);
    }

    /// ⭐⭐ **#648 的核心判据：表里没配 ⇒ 报错，不兜底。**
    ///
    /// 这条取代了以前的 `对话表里没配就落回平台默认_零配置也能跑`。
    /// 「零配置也能跑」**不再是一个要保住的性质** —— 它正是兜底的来源。
    #[test]
    fn 对话表里没配就报错_不落任何默认() {
        let t = table();
        let err = t
            .resolve("whoever")
            .expect_err("表里没配就该报错，不能落默认");

        assert!(
            matches!(err, RouteError::LogicNameNotConfigured { .. }),
            "实际：{err:?}"
        );
        // ⚠️ 错误文案要**指向动作**（去选择器里选一个），而不是指向登录。
        //    兜底拆掉之后「没默认模型」这个错因基本不会出现了（#649 保证了清单一定齐）。
        let msg = err.to_string();
        assert!(
            msg.contains("选择器") || msg.contains("没选模型") || msg.contains("没有配置模型"),
            "文案要指向「去选一个模型」，实际：{msg}"
        );
        // ⚠️ 判据不是「不许出现『登录』这两个字」—— 文案里那句
        //    「**不是**登录问题」恰恰是在**排除**这个错因，是有用的。
        //    要禁的是「把登录当成出路」（「登录后会自愈」那种）。
        for bad in ["登录后", "请登录", "重新登录", "先登录"] {
            assert!(
                !msg.contains(bad),
                "⚠️ 文案里出现了 {bad:?} —— 那会把人指到错误方向（他登录了也还是不行）。实际：{msg}"
            );
        }
    }

    // ── ⚠️⚠️ 「默认模型」这一整节已删（#648）──────────────────
    //
    // 删掉的测试：
    //
    // | 测试 | 为什么没了 |
    // |---|---|
    // | `默认模型能热填_填之前查不到要报错` | `set_default_model` 没了 |
    // | `提炼在没默认模型时也报错_不是用空字符串` | 同上（那条判据现在由 `对话表里没配就报错` 覆盖）|
    // | `登出后清掉默认模型_又回到报错` | `clear_default_model` 没了 |
    // | `空串不算默认模型` | 字段都没了，无从谈空串 |
    //
    // **它们守的东西没有丢** —— 变成了更硬的一条：
    // 「查不到就报错」现在是**唯一**行为，不需要靠「填/清」来切换。

    /// 表里有多条时，各走各的 —— 不能串味。
    ///
    /// # 这条取代了 `配过的_agent_不受默认模型未知影响`
    ///
    /// 以前那条防的是「为了修一个场景把另一个场景搞挂」：如果 `resolve` 在开头
    /// 就检查默认模型，配过的 agent 也会被拦下来。
    ///
    /// 现在没有「默认模型」可检查了，但**同样的风险换了个形状**：
    /// 拆兜底的时候很容易顺手写成「先检查表空不空」之类的全局条件。
    /// ⇒ 用「一条查得到、一条查不到」并存来钉住：能查到的那个**必须**照常工作。
    #[test]
    fn 一条查不到不影响另一条能查到() {
        let t = RouteTable::new("dgc");
        t.set(
            "adai",
            ModelPreset {
                provider_id: "magpie".into(),
                model: "auto/deepseek-flash".into(),
                effort: None,
            },
        );

        // 配过的：照常路由
        let r = t.resolve("adai").expect("配过就必须能路由");
        assert_eq!(r.model, "auto/deepseek-flash");
        assert_eq!(r.provider_id, "magpie");

        // 没配的：报错，而且**不该影响上面那条**
        assert!(t.resolve("someone-else").is_err());
        assert!(t.resolve("adai").is_ok(), "另一条报错之后，这条还得能路由");
    }

    #[test]
    fn effort_为_none_就是不带这个字段() {
        let r = table().resolve("t1").unwrap();
        assert_eq!(r.effort, None, "None = 不传该字段，不是「传空串」");
    }

    // ── 整表替换 ────────────────────────────────────────────

    #[test]
    fn 整表替换_旧键消失() {
        let t = table();
        let mut new = HashMap::new();
        new.insert(
            "only".to_string(),
            ModelPreset {
                provider_id: "test-provider".into(),
                model: "m2".into(),
                effort: None,
            },
        );
        t.replace_all(new);

        assert!(
            t.resolve("adai").is_err(),
            "旧键该没了 —— 以前这里断 `source == Default`，现在查不到就是报错"
        );
        assert_eq!(t.resolve("only").unwrap().model, "m2");
    }

    // ── effort 解析 ─────────────────────────────────────────

    #[test]
    fn effort_解析认大小写_但不认错词() {
        assert_eq!(ModelEffort::parse("high"), Some(ModelEffort::High));
        assert_eq!(ModelEffort::parse("HIGH"), Some(ModelEffort::High));
        assert_eq!(ModelEffort::parse(" High "), Some(ModelEffort::High));

        // ⚠️ 拼错要能报出来（返回 None 让调用方报错），不能悄悄当成「没设」
        assert_eq!(ModelEffort::parse("hight"), None);
        assert_eq!(ModelEffort::parse(""), None);
    }

    // ── 从 profile 搬表 ─────────────────────────────────────

    fn prof(id: &str, model: Option<&str>) -> crate::AgentProfile {
        prof_with_provider(id, model, None)
    }

    fn prof_with_provider(
        id: &str,
        model: Option<&str>,
        provider: Option<&str>,
    ) -> crate::AgentProfile {
        crate::AgentProfile {
            id: id.into(),
            name: id.into(),
            home: std::path::PathBuf::from(format!("/tmp/{id}")),
            nickname: None,
            joined: None,
            personality: None,
            avatar: None,
            model: model.map(str::to_string),
            provider: provider.map(str::to_string),
            effort: None,
            voice: None,
            note: None,
            git_email: None,
            git_username: None,
            git_remote_base: None,
            enabled: true,
        }
    }

    #[test]
    fn 搬表_只搬配过_model_的() {
        let t = RouteTable::new("test-provider");
        let ps = vec![prof("adai", Some("deepseek-v4-pro")), prof("t1", None)];
        let n = load_from_profiles(&t, &ps);

        assert_eq!(n, 1, "只有 adai 配了 model");
        assert_eq!(t.resolve("adai").unwrap().model, "deepseek-v4-pro");
        // 没配的那个不进表 ⇒ **查不到就报错**（#648 之前是「走 Default」）
        assert!(
            t.resolve("t1").is_err(),
            "没配 model 的 agent 不该能路由出来"
        );
    }

    #[test]
    fn 搬表_provider_也跟着走() {
        // ⚠️ 这条防的是「模型搬过去了、provider 没搬」——
        //    现象是：用户配了 `provider = "my-openai"`，
        //    请求却发到平台默认网关（并可用默认 key），**花钱的账户错了**。
        let t = RouteTable::new("platform");
        let ps = vec![
            prof_with_provider("adai", Some("gpt-4o"), Some("my-openai")),
            prof_with_provider("t1", Some("deepseek-flash"), None),
        ];
        let n = load_from_profiles(&t, &ps);
        assert_eq!(n, 2);

        let a = t.resolve("adai").unwrap();
        assert_eq!(
            a.provider_id, "my-openai",
            "profile 里配的 provider 必须跟过去"
        );
        assert_eq!(a.model, "gpt-4o");

        // 没配 provider 的那个落到**平台默认**（不是空串、不是猜）
        assert_eq!(t.resolve("t1").unwrap().provider_id, "platform");
    }

    #[test]
    fn 提炼也继承_provider_而不是落回默认() {
        // ⚠️ 提炼走的是**另一条分支**（`RouteRole::Refine`），
        //    那条分支里的 provider 必须跟 model **一起**继承。
        //
        //    漏了的话：主对话用 my-openai、提炼偷偷用平台默认 ——
        //    而提炼是每轮都跑的（代谢），错得最多。
        let t = RouteTable::new("platform");
        let ps = vec![prof_with_provider(
            "adai",
            Some("gpt-4o"),
            Some("my-openai"),
        )];
        load_from_profiles(&t, &ps);

        let r = t.resolve("adai:refine").unwrap();
        assert_eq!(r.source, RouteSource::Refine);
        assert_eq!(
            r.provider_id, "my-openai",
            "提炼必须跟主模型同一个 provider"
        );
        assert_eq!(r.model, "gpt-4o", "模型也继承");
        assert_eq!(r.effort, Some(REFINE_EFFORT), "effort 仍是硬编码的 low");
    }

    /// ⚠️ **这条判据反过来了**（#648）。
    ///
    /// 以前叫 `零配置时_provider_落到平台默认`，断的是「没配过的 agent 行为一个字
    /// 都不变」—— 那是 #487 上线时的安全前提。
    ///
    /// 现在「没配过」**不再是一个能跑的状态**，所以判据变成：
    /// **没配过就必须报错，而且不能拿平台默认凑数**。
    ///
    /// ⚠️ 特别断「报错信息里不能出现任何模型名」—— 那会让人以为它替你选了。
    #[test]
    fn 没配过时_不能拿平台默认凑数() {
        let t = RouteTable::new("platform");
        let err = t.resolve("adai").expect_err("没配过就该报错");

        let msg = err.to_string();
        // 报错里不该出现「哪个模型被选中了」的暗示
        for bad in ["deepseek-flash", "platform-default", "platform"] {
            assert!(
                !msg.contains(bad),
                "警告：报错文案里出现了 {bad:?} —— 会让人以为我们替他选了一个。实际：{msg}"
            );
        }
    }

    #[test]
    fn 搬表_被删掉的配置真的会消失() {
        // ⚠️ 这条防的是「用户把 model 删了，但旧记录还留在表里」。
        //    用 `set` 逐条搬就会出这个 bug —— 所以必须 `replace_all`。
        let t = RouteTable::new("test-provider");
        load_from_profiles(&t, &[prof("adai", Some("m1"))]);
        assert_eq!(t.resolve("adai").unwrap().model, "m1");

        // 用户把 model 删了
        load_from_profiles(&t, &[prof("adai", None)]);
        assert!(
            t.resolve("adai").is_err(),
            "⚠️ 配置删了之后必须查不到，不能还留着 m1"
        );
    }

    // ── ⚠️⚠️ 端到端：profile → 表 → `AgentSpec::route_name()` → resolve ──
    //
    // 下面这一组是本文件里**唯一走完整条链**的测试。上面那些全都直接
    // `t.resolve("adai")`  ——  逻辑名是**测试自己写好的**；而真实调用链里
    // 那个名字是 `AgentSpec::route_name()` 算出来的。
    //
    // 测试和真实调用链之间那道缝，正是 #641 藏了那么久的地方。

    /// 造一个只关心 id 的 spec（路由只看 id，其它字段都不影响它）。
    fn spec_for(id: &str) -> crate::domain::agent::AgentSpec {
        crate::domain::agent::AgentSpec::new(
            crate::domain::agent::AgentIdentity {
                id: id.into(),
                home: format!("/tmp/{id}").into(),
                workspace: format!("/tmp/{id}/workspace").into(),
            },
            format!("/tmp/{id}/config.toml").into(),
            vec![],
            vec![],
            None,
        )
    }

    #[test]
    fn 配了_model_的_agent_走完整条链仍命中自己那条_route() {
        // ⚠️ **#641 的回归测试。** 要复现的那个 bug：
        //
        //   profile.model = "group/legion-dev"（真模型名）
        //   表 key = "ade"（agent id）
        //   请求里的逻辑名 = route_name() = **真模型名** ⇒ 查不到 ⇒ 落 Default
        //   ⇒ provider / model / effort 三样全失效，**不报错、不打日志**
        let t = RouteTable::new("platform");
        let p = prof_with_provider("ade", Some("group/legion-dev"), Some("magpie"));
        load_from_profiles(&t, [&p]);

        let spec = spec_for("ade");

        // 判据一：逻辑名恒等于 agent id（不从模型名推导）
        assert_eq!(
            spec.route_name(),
            "ade",
            "⚠️ 逻辑名必须恒等于 agent id —— 从模型名推导的话表里永远查不到"
        );

        // 判据二：拿**算出来的**逻辑名去查，必须命中配置
        let r = t.resolve(spec.route_name()).unwrap();
        assert_eq!(
            r.source,
            RouteSource::Configured,
            "⚠️ 配了 model 的 agent 必须走 Configured，落 Default 就是 #641 复活"
        );
        assert_eq!(r.provider_id, "magpie", "配的 provider 必须真的用上");
        assert_eq!(r.model, "group/legion-dev", "配的模型名必须真的发出去");

        // 判据三：提炼那条也命中同一个 preset（provider + model 一起继承）
        let rr = t.resolve(&refine_route_name(spec.route_name())).unwrap();
        assert_eq!(rr.source, RouteSource::Refine);
        assert_eq!(rr.provider_id, "magpie");
        assert_eq!(rr.model, "group/legion-dev");
        assert_eq!(rr.effort, Some(REFINE_EFFORT), "提炼仍是硬编码 low");
    }

    #[test]
    fn 没配_model_的_agent_逻辑名也是_id_但会报错() {
        // 对照组：逻辑名算得对（恒等于 id），但**表里没有就报错**。
        //
        // 「配了反而挂、不配反而对」这个形状当年之所以藏得住，就是两边都没钉住。
        // 现在两边都钉：配了必须命中，没配必须报错。
        let t = RouteTable::new("platform");
        load_from_profiles(&t, [&prof("ade", None)]);

        let spec = spec_for("ade");
        assert_eq!(spec.route_name(), "ade");

        // ⚠️ 逻辑名对，但表里没有这一条 ⇒ **报错**（#648）
        assert!(
            t.resolve(spec.route_name()).is_err(),
            "没配 model 的 agent 现在该报错，不再落默认"
        );
    }

    /// ⭐ **effort 真的进了表**（#612）—— 改配置下一轮就生效。
    ///
    /// ⚠️ 这条守的是「搬表时忘了带 effort」这个错误：
    ///    忘了的话，用户选了 high 但请求里**没有** `reasoning_effort`
    ///    （`resolve` 返回 `None` ⇒ router 会把这个字段删掉），
    ///    而现象是「选了没反应」—— 不报错、不提示。
    #[test]
    fn 搬表把_effort_也搬进去() {
        let t = RouteTable::new("test-provider");
        let p = crate::AgentProfile {
            id: "adai".into(),
            name: "adai".into(),
            home: std::path::PathBuf::from("/tmp/adai"),
            nickname: None,
            joined: None,
            personality: None,
            avatar: None,
            model: Some("deepseek-flash".into()),
            provider: Some("dgc".into()),
            effort: Some(ModelEffort::High),
            voice: None,
            note: None,
            git_email: None,
            git_username: None,
            git_remote_base: None,
            enabled: true,
        };
        load_from_profiles(&t, [&p]);

        let r = t.resolve("adai").unwrap();
        assert_eq!(r.model, "deepseek-flash");
        assert_eq!(
            r.effort,
            Some(ModelEffort::High),
            "profile 里配了 high，表里必须是 high（否则请求里不会带这个字段）"
        );
    }

    /// ⚠️ 但**提炼那条永远不看它** —— 这是 #951 事故换来的判据。
    ///
    /// 用户给 agent 配了 `high`，提炼必须还是 `low`。
    /// 配 `xhigh` 也一样，配什么都不影响。
    #[test]
    fn 配了_effort_也不影响提炼() {
        let t = RouteTable::new("test-provider");
        let p = crate::AgentProfile {
            id: "adai".into(),
            name: "adai".into(),
            home: std::path::PathBuf::from("/tmp/adai"),
            nickname: None,
            joined: None,
            personality: None,
            avatar: None,
            model: Some("m".into()),
            provider: None,
            effort: Some(ModelEffort::Xhigh),
            voice: None,
            note: None,
            git_email: None,
            git_username: None,
            git_remote_base: None,
            enabled: true,
        };
        load_from_profiles(&t, [&p]);

        assert_eq!(t.resolve("adai").unwrap().effort, Some(ModelEffort::Xhigh));
        assert_eq!(
            t.resolve("adai:refine").unwrap().effort,
            Some(ModelEffort::Low),
            "⚠️ 提炼必须永远 low —— 主 agent 配了 xhigh 也不行（#951）"
        );
    }

    #[test]
    fn 搬表之后_提炼仍然是_low() {
        // 整条链走一遍：配了 model → 进表 → 提炼解析。
        let t = RouteTable::new("test-provider");
        load_from_profiles(&t, &[prof("adai", Some("deepseek-v4-pro"))]);

        let r = t.resolve("adai:refine").unwrap();
        assert_eq!(r.model, "deepseek-v4-pro", "继承主 agent 的模型");
        assert_eq!(r.effort, Some(ModelEffort::Low), "⚠️ 仍然是 low");
    }

    #[test]
    fn effort_字符串跟上游序列化一致() {
        // 对不上就上游 400，而报错完全看不出是我们的锅。
        assert_eq!(ModelEffort::Low.as_str(), "low");
        assert_eq!(ModelEffort::High.as_str(), "high");
        assert_eq!(ModelEffort::Xhigh.as_str(), "xhigh");
    }
}
