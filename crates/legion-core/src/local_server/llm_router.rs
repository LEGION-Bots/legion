//! **LLM router** —— `/v1/*` 的转发端点（issue #548）。
//!
//! ## 它解决什么
//!
//! `ChatClient` 的配置在 `create` 时**就烤死了**（`base_url` / `api_key` / `model` / `effort`
//! 全在同一个 `ChatConfig` 里）。于是「给某个 agent 换个模型」现在做不到，改完还得重启。
//!
//! 这个端点把那些字段变成**可以每请求现算**的：
//!
//! ```text
//! client 侧（烤死，但烤的都是不会变的值）       router 侧（每请求现算）
//! ─────────────────────────────────────       ──────────────────────
//! base_url = 127.0.0.1:PORT/v1          →     查表：逻辑名 → 真模型
//! api_key  = 本地虚拟 token              →     注入：真 key
//! model    = 逻辑名（adai / refine）      →     改写成真模型名
//! ```
//!
//! ## ⚠️ 第 1 步只做**直通**
//!
//! 这一步**不改写任何东西** —— `model` 原样传、key 用配置里那个。
//! 验收判据是**负向的**：legion 行为跟现在**完全一样**，任何差异都是 bug。
//!
//! 先证明「多一跳没问题」（尤其**流式**），第 2 步才敢往上加逻辑名和配置表。
//!
//! ## ⚠️ 认证跟 viewer 那条路**不是一套**
//!
//! viewer 用 `?token=xxx`（浏览器地址栏能带）。LLM client 是 HTTP 客户端，
//! 它带的是 `Authorization: Bearer ...`。
//!
//! ⇒ 两条路的 token 校验方式不同，**不能共用**。这里认 Bearer。
//!
//! 但 `Host` 和 `Origin` 两层在 `router::handle` 里**已经过了**
//! （`origin_ok(None, ..)` = true —— HTTP 客户端不发 Origin，那是正常情况）。
//!
//! ## ⚠️⚠️ 流式必须自己写 —— 不能用 `Response::new(..)`
//!
//! 这是 2026-11-15 **实测出来的**，不是猜的（#548 第七节说的「唯一可能推翻
//! 方案的技术风险」真的成立了）。
//!
//! 第一版用的是「官方姿势」：
//!
//! ```text
//! let reader = res.body_mut().as_reader();      // 惰性，看着很对
//! let resp = Response::new(status, .., reader, None, None);
//! req.respond(resp);                            // ❌ 全部攒完才吐
//! ```
//!
//! 实测（30 个 20 字节 delta，各隔 20ms）：
//!
//! | | 首字节 | 总耗时 |
//! |---|---|---|
//! | 直连上游 | **2.1ms** | 703ms |
//! | 经过第一版 router | **680.9ms** | 681ms |
//!
//! ## 根因（读 tiny_http 源码读出来的）
//!
//! `Response::write_back` 里是：
//!
//! ```text
//! let mut writer = Encoder::new(writer);
//! io::copy(&mut reader, &mut writer)?;   // ← 不 flush
//! ```
//!
//! 而 `writer` 底下是 `BufWriter::with_capacity(1024, ...)`（`client.rs:63`）。
//! ⇒ **凑不满 1024 字节就不落 socket**，而 SSE 的 delta 往往只有几十字节。
//! 短回答（< 1KB）会被**从头攒到尾**，用户看到的是「憋半天然后一次性吐出来」。
//!
//! ## 绕法：`into_writer()` + 自己 flush
//!
//! `Request::into_writer()` 给一个 `Box<dyn Write + Send>`，**自己控制 flush**：
//!
//! ```text
//! let mut w = req.into_writer();
//! w.write_all(head)?; w.flush()?;
//! loop { w.write_all(chunk_frame)?; w.flush()?; }   // ← 每块都 flush
//! ```
//!
//! 同样条件实测：**首字节 2.5ms**（跟直连一样）。
//!
//! ⚠️ 代价：不能再用 `Response`，要自己写 chunked 帧。但那就十几行，
//! 而且换来的是「跟现在一模一样」—— 这正是第 1 步的验收判据。

use std::io::Read;
use std::sync::Arc;

use tiny_http::{Header, Method, Request, Response, StatusCode};

use super::router::Ctx;

/// 零配置时那个 provider 的 id —— **就是 dgc 那条**。
///
/// # ⚠️ 为什么是个常量，而不是让调用方各传各的
///
/// 它必须在**三个地方**保持一致：
/// - `LlmUpstream` 里那张 provider 表（谁能当上游）
/// - `RouteTable` 的 `default_provider`（查不到时落到谁）
/// - `providers.toml` 里 dgc 那条的 `id`（用户会照着 example 抄）
///
/// 三处各写一个字面量 ⇒ 迟早不一致 ⇒ 现象是「零配置时一句模型都发不出去」，
/// 而且日志里只能看到 `provider "default" 不存在`（看不出是谁写错了）。
///
/// ⇒ **一处定义**，别处都引它。
///
/// ⚠️ 值从 `"default"` 改成 `"dgc"`（2026-11-16）：`providers.toml.example` 里
///    写的是 `id = "dgc"` —— 用户会照着抄。两边不一致的后果是
///    「用户配了 dgc，代码却在找 default」。**名字要跟用户看到的那份一致。**
pub const DEFAULT_PROVIDER_ID: &str = "dgc";

/// 一个 provider 的上游目标 —— 转发时真正要用的那两样。
///
/// ⚠️ `Debug` 是手写的（遮蔽 key）。`derive(Debug)` 会把 key 打进日志 ——
/// 同 `credentials::LlmCredentials` 那条判据。
#[derive(Clone)]
pub struct ProviderTarget {
    /// 上游根地址，**不带 `/v1`**（见 [`LlmUpstream::new`] 那段长注释）。
    pub base_url: String,
    /// 上游真 key。**只在这个进程里出现**，绝不交给 agent。
    pub api_key: String,
}

impl std::fmt::Debug for ProviderTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderTarget")
            .field("base_url", &self.base_url)
            .field("api_key", &crate::credentials::mask(&self.api_key))
            .finish()
    }
}

// ⚠️ 遮蔽函数**不在这里** —— 以前这里有一份 `mask_key`，跟
//    `credentials::mask` 逻辑相同、短 key 的星号数不同。
//    #630 加第四处明文 key 时就该变成第三份了 ⇒ 两处已合到
//    [`crate::credentials::mask`]，全仓一个判据。

/// 上游网关的配置。
///
/// # ⚠️ 第 2 步：从「一个上游」变成「一张表」（#487）
///
/// 第 1 步时这里是一对 `(base_url, api_key)`，注释里就写着「第 2 步会是一个 map」。
/// 现在多 provider 落地了：
///
/// ```text
/// 请求 model = 逻辑名 "adai"
///   → RouteTable::resolve  ⇒ (provider_id, model, effort)
///   → 按 provider_id 查这张表 ⇒ (base_url, api_key)
///   → 转发
/// ```
///
/// ## ⚠️⚠️ 查不到那个 provider 时报错，**不静默回落默认**
///
/// 「用户选了 A provider 的模型，结果悄悄用 B 的 key 发出去」——
/// 这正是 `provider_id` 这个字段存在要防的事。回落会让它重新发生，
/// 而且**花的钱变了、界面上看不出来**。
#[derive(Debug, Clone)]
pub struct LlmUpstream {
    /// provider_id → 该 provider 的上游。
    ///
    /// ⚠️ 用 `RwLock` 让壳能在运行期加/换 provider（不用重建整个 `LlmUpstream`，
    /// 它在 `Ctx` 里被 `Arc` 包着、还是单例 ⇒ 重建不了）。
    /// 读多写极少（每次请求读一次）⇒ `RwLock` 正好。
    providers: Arc<std::sync::RwLock<std::collections::HashMap<String, ProviderTarget>>>,
    /// 我们自己的虚拟 token —— agent 侧拿的是这个，不是真 key。
    ///
    /// ⚠️ **空串 = 不校验 = 谁都能用**。所以空串直接拒绝这条路
    /// （见 [`is_configured`]）。
    pub inbound_token: String,
    /// ⭐ **逻辑名 → (provider, 真模型, effort)**（#548 第 2 步 / #487 加 provider）。
    ///
    /// ## ⚠️ 为什么是 `Arc<RouteTable>` 而不是直接持有
    ///
    /// 因为「改配置下一轮就生效」要求**别处能把表换掉**。
    /// 壳里拿到同一个 `Arc`，改完 agent 的模型就 `replace_all` 一次，
    /// 请求进来现查 —— 不用重启、不用重建 agent。
    ///
    /// ## ⚠️⚠️ 它里面那一行 `REFINE_EFFORT` 是硬编码的
    ///
    /// 提炼的 effort 从**这张表里读不到任何可配的东西** —— 见
    /// `model_routes::REFINE_EFFORT` 的文档。
    pub routes: Arc<super::model_routes::RouteTable>,
}

impl LlmUpstream {
    /// 构造，只**削尾斜杠**，`/v1` 一个字不动（#902 / #946）。
    ///
    /// ⚠️ 这里以前会自动把尾部 `/v1` 削掉（为了让手上有 `IDES_BASE_URL`
    /// 的调用方不至于 404）—— 那是在**猜上游的路径形状**，换个上游就再坏
    /// 一次（方舟 Agent Plan 的根是 `.../api/plan/v3`，削了就错）。
    /// 现在 base_url 原样透传，拼路径的活儿在 [`upstream_url`]。
    ///
    /// ## ⚠️ 默认模型**不在这里给**（#612）
    ///
    /// 以前第 5 个参数是 `default_model: impl Into<String>`，调用方写死一个
    /// `"deepseek-flash"`。那个写死有两个毛病：
    ///
    /// 1. **它靠巧合工作** —— magpie 会做裸名透传，所以零配置碰巧能跑；
    ///    换成不认这个名字的网关就是 404，而报错看不出是我们的锅
    /// 2. **它启动时定死** —— 而真实来源是 dgc 的 `available-models`，
    ///    那要登录 + 网络，启动那一刻可能两者都没就绪（跟 #609 一个病）
    ///
    /// ⇒ 现在构造出来的表**默认模型是 `None`**，等拉到清单后
    /// `routes.set_default_model(m)` 热填。
    ///
    /// 单测要固定默认值时用 [`Self::with_default_model`]。
    ///
    /// ## ⚠️ 这里造出来的表里只有**一个** provider（[`DEFAULT_PROVIDER_ID`]）
    ///
    /// 多出来的用 [`Self::with_provider`] 追加。**零配置的行为跟以前完全一样** ——
    /// 这是 #487 能安全上线的前提。
    /// ## ⚠️⚠️ 第一个参数是 **provider_id**，不是可省的
    ///
    /// `providers.toml` 里那条 provider 叫 `magpie`，它就必须以 `magpie` 的身份
    /// 进表。**不能固定用 [`DEFAULT_PROVIDER_ID`]** —— 否则：
    ///
    /// | 场景 | 结果 |
    /// |---|---|
    /// | 零配置（`provider: None`） | 碰巧能跑（两边都叫 dgc）|
    /// | 用户配了 `provider = "magpie"` | **查不到 ⇒ 400**（不能回落默认） |
    ///
    /// ⇒ 「配了反而挂，不配反而能跑」—— 那是最难查的那种 bug。
    /// （回归测试：`默认那条_provider_的_id_必须跟装配方给的一致`）
    pub fn new(
        provider_id: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        let base = normalize_base(base_url);
        let provider_id = provider_id.into();

        let mut providers = std::collections::HashMap::new();
        providers.insert(
            provider_id.clone(),
            ProviderTarget {
                base_url: base,
                api_key: api_key.into(),
            },
        );

        Self {
            providers: Arc::new(std::sync::RwLock::new(providers)),
            inbound_token: token.into(),
            // ⚠️ default_provider 跟上面那个 key **必须同一个值**（不是同一个常量）：
            //    「表里装了哪条」和「查不到时落到哪条」是同一个答案，两处各写一遍必然漂。
            //
            // ⚠️ 表是**空的**，等 `load_from_profiles` 填（#648 之后没有「默认模型」了）。
            routes: Arc::new(super::model_routes::RouteTable::new(provider_id)),
        }
    }

    /// 造一个**还没有任何 provider** 的上游（#622）。
    ///
    /// ## ⚠️⚠️ 为什么需要它（这是「倒反天罡」的修法）
    ///
    /// 以前 `main.rs` 是这么写的：
    ///
    /// ```text
    /// let sources = resolve_sources();       // dgc 要登录才拿得到
    /// match sources.split_first() {
    ///     None => None,                       // ← 首次安装的用户必然走这条
    ///     Some(def) => Some(LlmUpstream::new(..)),
    /// }
    /// ```
    ///
    /// 首次安装的用户**启动那一刻必然没登录** ⇒ `sources` 空 ⇒ `llm = None`
    /// ⇒ 而且 `local_server::init` 是**幂等**的（起了就不再起）
    /// ⇒ **登录之后永远填不进来**。
    ///
    /// 现象（#622 实测日志）：
    ///
    /// ```text
    /// [models] 拉到了默认模型 "deepseek-flash"，但没起 router ⇒ 不填
    /// ```
    ///
    /// 清单拉到了、默认模型拿到了，**但填不进去** —— 因为 router 根本不存在。
    ///
    /// ⇒ 现在无条件建一个空表的，登录后 `sync_providers()` 往里填。
    ///
    /// ## `is_configured()` 是 false
    ///
    /// 空表 ⇒ 没有可用 provider ⇒ `/v1/*` 回 503，**日志里说清缺什么**。
    /// 这正是「还没就绪」该有的样子，而不是一个不存在的 router。
    pub fn pending(provider_id: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            providers: Arc::new(std::sync::RwLock::new(std::collections::HashMap::new())),
            inbound_token: token.into(),
            routes: Arc::new(super::model_routes::RouteTable::new(provider_id)),
        }
    }

    /// ⭐ **运行期加/换一个 provider**（`&self` 版，`with_provider` 是消费型）。
    ///
    /// 给「登录成功后把凭据填进来」用（#622）。`providers` 本来就是 `RwLock`，
    /// 它的注释写着「让壳能在运行期加/换 provider」—— 这个方法是那件事的入口。
    pub fn upsert_provider(
        &self,
        provider_id: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) {
        let target = ProviderTarget {
            base_url: normalize_base(base_url),
            api_key: api_key.into(),
        };
        if let Ok(mut w) = self.providers.write() {
            w.insert(provider_id.into(), target);
        }
    }

    /// ⭐ **把一份凭据清单整体同步进表**（#622）—— 登录后 / 登出时调。
    ///
    /// # 返回
    ///
    /// 现在的 provider 条数。
    ///
    /// # ⚠️ 是「整体替换」不是「追加」
    ///
    /// 追加的话，用户**删掉**一条 provider 配置之后它还留在表里
    /// （表现为「配置里没了，但还是能选到它」）。
    /// 跟 `RouteTable::replace_all` 同一条判据。
    ///
    /// # ⚠️ 登出时传空 slice
    ///
    /// 那会把 dgc 那条也清掉 —— **正是想要的**：登出了就不该再拿 dgc 的 key。
    pub fn sync_providers(&self, sources: &[super::super::model_catalog::ProviderSource]) -> usize {
        let mut next = std::collections::HashMap::new();
        for s in sources {
            next.insert(
                s.id.clone(),
                ProviderTarget {
                    base_url: normalize_base(s.base_url.clone()),
                    api_key: s.api_key.clone(),
                },
            );
        }
        let n = next.len();
        if let Ok(mut w) = self.providers.write() {
            *w = next;
        }
        n
    }

    // ⚠️ **`with_default_model` 已删**（#648）。
    //
    // 它给测试钉一个「所有逻辑名都落到这个模型」的默认值。默认模型这个概念没了
    // ⇒ 测试改用 `routes().set(name, ModelPreset { .. })` 显式配一条 route。
    //
    // ⚠️ 这也顺带修正了那些测试的**语义**：它们以前验的是「零配置直通」，
    //    而「零配置」这条路已经不存在了 —— 现在验的应该是
    //    「配了这条 route 之后，body 怎么被改写」。

    /// ⭐ 追加一个 provider（#487）。
    ///
    /// 同名会**覆盖** —— 这是有意的：壳里「用户改了 key 重建一遍」时
    /// 用的是同一个 id，覆盖才符合预期（追加成两条会让先加的那条永远活着）。
    pub fn with_provider(
        self,
        provider_id: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Self {
        let target = ProviderTarget {
            base_url: normalize_base(base_url),
            api_key: api_key.into(),
        };
        if let Ok(mut w) = self.providers.write() {
            w.insert(provider_id.into(), target);
        }
        self
    }

    /// 按 `provider_id` 找一个上游。**找不到返回 `None`** —— 调用方必须报错，
    /// 不许回落默认（见结构体上那段）。
    pub fn target(&self, provider_id: &str) -> Option<ProviderTarget> {
        self.providers
            .read()
            .ok()
            .and_then(|t| t.get(provider_id).cloned())
    }

    /// 现在有哪几个 provider（日志 / 排查用）。
    pub fn provider_ids(&self) -> Vec<String> {
        self.providers
            .read()
            .map(|t| {
                let mut v: Vec<String> = t.keys().cloned().collect();
                v.sort();
                v
            })
            .unwrap_or_default()
    }

    /// 换一张已经存在的路由表（让壳能热更新同一个 `Arc`）。
    pub fn with_routes(mut self, routes: Arc<super::model_routes::RouteTable>) -> Self {
        self.routes = routes;
        self
    }

    /// 配置完整吗？缺一样就不该开这条路。
    ///
    /// ⚠️ **不完整的配置不能静默降级成「不校验」** —— 那等于把
    /// router 变成一个开着门的代理。宁可整条路 503。
    ///
    /// ⚠️ 「有一个 provider 的 base_url / key 不全」**不算**没配置好 ——
    ///    那只影响那一个 provider（转发时会给明确的错），不该让整条路 503。
    pub fn is_configured(&self) -> bool {
        let any_usable = self
            .providers
            .read()
            .map(|t| {
                t.values()
                    .any(|p| !p.base_url.trim().is_empty() && !p.api_key.trim().is_empty())
            })
            .unwrap_or(false);
        any_usable && !self.inbound_token.trim().is_empty()
    }
}

/// 规整用户填的 `base_url` —— **只削尾部斜杠，不碰 `/v1`**（#902）。
///
/// # ⚠️ 这里以前叫 `strip_v1`，会削掉尾部的 `/v1`
///
/// 那时候的约定是「`base_url` 不带 `/v1`，代码统一补」。这个约定是**猜**：
/// 它假设每个上游都在 `/v1` 下面，而火山方舟 Agent Plan 的
/// OpenAI 兼容根是 `https://ark.cn-beijing.volces.com/api/plan/v3`
/// —— 路径里**没有 v1 段**，补一个上去必然 404，而且用户没有任何办法绕开
/// （填带 `/v1` 的被削掉、填不带的被补上，两条路通到同一个 404）。
///
/// 现在的语义（#902，煊拍板）—— **`base_url` 就是上游的完整前缀，不削不补**：
///
/// | 用户填的 | 拉清单 | 对话 |
/// |---|---|---|
/// | `https://api.deepseek.com/v1` | `/v1/models` | `/v1/chat/completions` |
/// | `https://api.deepseek.com` | `/models` | `/chat/completions` |
/// | `.../api/plan/v3` | `/api/plan/v3/models` | `/api/plan/v3/chat/completions` |
/// | `http://127.0.0.1:3425` | `/models` | `/chat/completions` |
///
/// ⚠️ 尾部斜杠还是要削 —— 否则会拼出 `https://x//chat/completions`。
///
/// ⚠️ 抽成自由函数是因为**多个入口**都要走它（[`LlmUpstream::new`]、
/// [`LlmUpstream::upsert_provider`]、[`LlmUpstream::sync_providers`]、
/// [`LlmUpstream::with_provider`]）—— 抄几遍迟早有一遍忘掉。
fn normalize_base(raw: impl Into<String>) -> String {
    raw.into().trim().trim_end_matches('/').to_string()
}

/// 把「本地 client 发来的 path」拼到「用户填的 base_url」后面。
///
/// # ⚠️ 为什么要把 `/v1` 从前缀剥掉（#902）
///
/// 两边都可能带 `/v1`，而拼起来的 URL 里**只能有一个**：
///
/// | base_url | path | 拼出 |
/// |---|---|---|
/// | `https://api.deepseek.com/v1` | `/v1/chat/completions` | `/v1/chat/completions` |
/// | `https://api.deepseek.com` | `/v1/chat/completions` | `/chat/completions` |
/// | `.../api/plan/v3` | `/v1/chat/completions` | `/api/plan/v3/chat/completions` |
///
/// `path` 恒带 `/v1/` 前缀（client 的 `base_url` 是 `127.0.0.1:PORT/v1`，
/// 见 [`owns`] 只收支 `/v1` 路径），所以**剥 path 的那一个**、
/// **不动用户填的 base_url** —— 用户写什么，上游就收到什么。
///
/// ⚠️ `strip_prefix` 只匹配开头，不会误伤 `/v1/proxy` 这种中间路径；
///    `/v1extra/x` 也不会（它开头不是 `/v1`，而且 `owns` 本来就不收）。
///
/// ⚠️ 抽成纯函数是为了**能直接单测** —— 拼接在 `handle` 里，那条路要起
///    HTTP 上下文才能跑到，而「拼出什么 URL」是这单最容易错的一行。
fn upstream_url(base_url: &str, path: &str) -> String {
    let rel = path.strip_prefix("/v1").unwrap_or(path);
    format!("{}{}", base_url.trim().trim_end_matches('/'), rel)
}

/// 请求体上限。
///
/// chat completions 的请求会随对话变长 —— 长对话 + 大工具结果能到几 MB。
/// 但**不能无限**：这是个只绑 loopback 却仍要防「自己这边出 bug 把内存打爆」的端点。
///
/// ⚠️ 撞到上限要**明确报错**，不能截断后转发（截断的 JSON 会在上游炸出
/// 一个跟真实原因毫无关系的 400）。
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// 上游整体超时。
///
/// ⚠️ 流式对话可能跑很久（长工具链），但**不能无限** —— 否则一个卡住的上游
/// 会把这个线程永久占住（`tiny_http` 是每请求一线程的模型）。
///
/// 600s 的依据：比任何一次正常对话都长，又不至于让人以为「没反应」。
const UPSTREAM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// 这个路径归 llm_router 管吗。
pub fn owns(path: &str) -> bool {
    path.starts_with("/v1/")
}

/// 把请求体里的**逻辑名**换成真模型，并按路由表设 effort。
///
/// # 三个不能坏的性质
///
/// | 性质 | 为什么 |
/// |---|---|
/// | 只动 `model` 和 `reasoning_effort` 两个字段 | 其余一字不改 —— 请求体是上游的契约，我们的职责只有这两个 |
/// | 解析失败就**原样转发** | 不是 JSON / 没 `model` ⇒ 我们不碰。上游会报它自己的错，比我们猜一个「可能是这个意思」安全 |
/// | **提炼的 effort 永远是 Low** | 见 `model_routes::REFINE_EFFORT` |
///
/// # ⚠️ 为什么 `effort` 为 `None` 时要**删掉**那个字段
///
/// 因为「router 是 effort 的唯一决定者」。如果只在 `Some` 时覆盖，
/// client 自己带的 `reasoning_effort` 就会漏到上游 ——
/// 那正是 #951 那个事故的形状（client 侧一个参数决定了后台任务的行为）。
///
/// 删掉 = 明确要求上游用它的默认 —— 跟「没设」等价。
/// 改完的请求体 + **该发去哪个 provider**（#487）。
///
/// ⚠️ 两样一起返回，因为它们来自**同一次 `resolve`**。
/// 分两次调 `resolve` 会造出「body 用 A 的结果、上游用 B 的结果」——
/// 而中间那张表可能被 `replace_all` 换掉过。
struct Rewritten {
    body: Vec<u8>,
    provider_id: String,
    /// 请求体里的逻辑名（`adai` / `deepseek` …）；非 JSON / 没 `model` ⇒ `None`
    logical_model: Option<String>,
    /// 解析出的真模型（价表按它查）；没解析到 ⇒ `None`
    real_model: Option<String>,
}

fn rewrite_request_body(
    up: &LlmUpstream,
    body: &[u8],
) -> Result<Rewritten, super::model_routes::RouteError> {
    // 「什么都不改」的那两个早退：body 原样，provider 用默认的。
    let dflt = || Rewritten {
        body: body.to_vec(),
        provider_id: up.routes.default_provider().to_string(),
        logical_model: None,
        real_model: None,
    };

    // ⚠️ 不是 JSON ⇒ 原样转发。现在这个端点的调用方都是 OpenAI 兼容 client，
    //    真出现非 JSON 就是上游该报的错，不是我们该猜的。
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Ok(dflt());
    };

    // ⚠️ 没有 `model` 字段也一样不碰。
    let Some(logical) = v.get("model").and_then(|m| m.as_str()).map(str::to_string) else {
        return Ok(dflt());
    };

    // ⚠️ #612 之后 resolve 会失败：**默认模型还没拉下来**。
    //    这个错必须原样往上走 —— 静默挑一个模型名发到上游，
    //    用户看到的是「model not found」，完全看不出是我们的锅。
    let resolved = up.routes.resolve(&logical)?;

    // ⚠️⚠️ **短路：什么都没变时，逐字返回原 body。**
    //
    // # 为什么它不是「兜底」
    //
    // 它是**幂等优化**，不是决策：前提是上面 `resolve` **已经查到了**（查不到
    // 直接 `?` 报错了）。这里只判断「解析结果跟请求里写的是不是一样」，一样就不动。
    //
    // 兜底是「**没信息时替你决定**」；这里是「**有信息、且结果相同，那就不碰**」。
    //
    // # 为什么必须留着（不是为了省 CPU）
    //
    // 重新序列化会**改变字段顺序**（`serde_json::Value` 是 BTreeMap）。
    // 而「body 逐字透传」是集成测试的判据之一 —— 没有短路的话，
    // 即使一个字符的语义都没变，那条判据也会红，而红的原因看不出是改写导致的。
    //
    // 更实际的：**没配 effort、模型名就是它自己**这种情形，用户完全有理由期望
    // 「我的请求原样发出去」，而不是被我们重排一遍字段。
    //
    // # 判据（三个条件全满足才短路）
    //
    // | 条件 | 说明 |
    // |---|---|
    // | `logical == resolved.model` | 逻辑名解析出来就是它自己，没有改名 |
    // | `resolved.effort.is_none()` | 不要求设 effort |
    // | body 里本来也没有 `reasoning_effort` | 否则得删掉它（那是「不设」的语义）|
    //
    // ⚠️ 少一个都不能短路 —— 特别是第三个：body 里有 effort 而表里没配，
    //    我们必须把它删掉（「不配 = 不传这个字段」），那不是「什么都不变」。
    let body_has_effort = v.get("reasoning_effort").is_some();
    if logical == resolved.model && resolved.effort.is_none() && !body_has_effort {
        return Ok(Rewritten {
            body: body.to_vec(),
            provider_id: resolved.provider_id,
            logical_model: Some(logical),
            real_model: Some(resolved.model),
        });
    }

    // ⚠️ **这里不再打日志**（#648 删掉了那条 warn）。
    //
    // 以前这里有一条：`if source == Default { eprintln!("查不到配置 ⇒ 用平台默认") }`。
    // 那是对的 —— 因为 `Default` 是静默的错，得靠日志让它可见。
    //
    // 现在**查不到直接报错**（上面的 `?`），用户当场就能看到错因和指向的动作，
    // 不再需要一条日志来「事后发现」。
    //
    // ⚠️ 而且**绝不能每个请求打一行**：这条路每 turn 都走，
    //    打一行就是持续噪音（原注释里也写着这条判据）。
    //    真要排查「配了没生效」，现在是看错误信息，不是翻日志。

    v["model"] = serde_json::Value::String(resolved.model.clone());

    match resolved.effort {
        Some(e) => {
            v["reasoning_effort"] = serde_json::Value::String(e.as_str().to_string());
        }
        None => {
            if let Some(o) = v.as_object_mut() {
                o.remove("reasoning_effort");
            }
        }
    }

    Ok(Rewritten {
        body: serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec()),
        provider_id: resolved.provider_id,
        logical_model: Some(logical),
        real_model: Some(resolved.model),
    })
}

/// 处理一个 `/v1/*` 请求（**永不 panic** —— 错误都变成 HTTP 响应）。
///
/// 调用方（`router::handle`）已经过了 Host / Origin 两层。
pub fn handle(mut req: Request, ctx: &Arc<Ctx>, path: &str) {
    let Some(up) = ctx.llm.as_deref().filter(|u| u.is_configured()) else {
        // ⚠️ 503 而不是 404：这条路径**存在**，只是没配好。
        //    404 会让人去查路由，503 才是「上游没配」这个真实原因。
        return reply_text(
            req,
            503,
            "LLM router 未配置上游（base_url / api_key / token 缺一）",
        );
    };

    // ── 认证：Bearer ──
    //
    // 校验失败一律 401 且**不说缺什么** —— 这个端点绑在 loopback 上，
    // 可能被浏览器里的恶意页面盲扫；告诉它「token 格式不对」等于帮忙。
    let got = header_value(&req, "Authorization")
        .and_then(|v| v.strip_prefix("Bearer ").map(|s| s.trim().to_string()));
    if !super::auth::token_ok(&up.inbound_token, got.as_deref()) {
        return reply_text(req, 401, "unauthorized");
    }

    // ── 方法：GET（/v1/models）和 POST（/v1/chat/completions）放行 ──
    let is_get = req.method() == &Method::Get;
    let is_post = req.method() == &Method::Post;
    if !is_get && !is_post {
        return reply_text(req, 405, "method not allowed");
    }

    // ── 读请求体（GET 没有）──
    let body = if is_post {
        match read_body(&mut req) {
            Ok(b) => b,
            Err(e) => return reply_text(req, e.0, e.1),
        }
    } else {
        Vec::new()
    };

    // ── 上游带来的 agent 标识（ides-core#49 的 `x-ides-agent`）──
    //
    // ⭐⭐ 这一跳**只做透传，不自己算**。agent 名的事实源在 ides-core 那侧
    //    （`ChatConfig::agent_tag`，由 legion-ides 打上 `legion/<逻辑名>`）。
    //
    // ⚠️ 为什么不能在这里从 `body.model` 反推：下一段就要把 `model` 改写成
    //    真模型名（`er` → `deepseek-flash`）⇒ 反推出来的东西马上就没了，
    //    而且「谁发的」和「发给哪个模型」本来就是两件事（refine 也要能区分）。
    //
    // ⚠️ 空串当成没有：发一个空的 `x-ides-agent` 等于「看着标了、其实没标」
    //    （ides-core 的 `validate_agent_tag` 也是这个判据）。
    let agent_tag = header_value(&req, "x-ides-agent").filter(|s| !s.trim().is_empty());

    // ── 改写请求体：逻辑名 → 真模型 + effort（#548 第 2 步）──
    //
    // ⚠️ **只改 POST 的 chat/completions**。`/v1/models` 是 GET、没 body，
    //    硬改只会多一个可能错的路径。
    let mut logical_model: Option<String> = None;
    let mut real_model: Option<String> = None;
    let (body, provider_id) = if is_post && path.ends_with("/chat/completions") {
        match rewrite_request_body(up, &body) {
            Ok(r) => {
                logical_model = r.logical_model;
                real_model = r.real_model;
                (r.body, r.provider_id)
            }
            // ⚠️⚠️ **400 而不是 503**（#648 改了这里）。
            //
            // 以前是 503，理由是「我们这边还没就绪（模型清单没拉下来）」。
            // 那是**兜底时代的错因** —— 当时查不到就说明平台默认模型还不知道。
            //
            // 现在兜底拆了，查不到的错因**变了**：是**这个 agent 没配模型**。
            // 那不是「服务端还没准备好」，是**确定性失败** ——
            // 重试一万次也一样，用户得去选择器里选一个。
            //
            // ⇒ 用 400：
            //   · 上层 `ChatClient` 对 4xx 直接报错，不会重试（503 会被当可重试）
            //   · 语义也对：请求要求解析的逻辑名没有对应的配置
            //
            // ⚠️ 错误原文原样带出去 —— 它写清了「去选择器里选一个」这个动作。
            Err(e) => return reply_text(req, 400, &e.to_string()),
        }
    } else {
        // GET（`/v1/models`）没有 model 字段可言 ⇒ 用默认 provider 的上游。
        (body, up.routes.default_provider().to_string())
    };

    // ── ⭐ 按 provider_id 找上游（#487）──
    //
    // ⚠️⚠️ **找不到就报错，不回落默认。**
    //
    // 「用户选了 A provider 的模型，结果用 B 的 key 发出去」——
    // 这正是 `provider_id` 这个字段存在要防的事。回落会让它重新发生，
    // 而且花的钱变了、界面上看不出来。
    //
    // ⚠️ **400 而不是 502**（#646）—— 状态码必须跟错因匹配。
    //
    // 以前是 502。理由写的是「这是上游配置问题」—— 错因判断对了，但**码选错了**：
    // 502 是 5xx，上层（ides-core 的 `ChatClient`）把它当**可重试**，于是：
    //
    // ```text
    // 用户看到：一次失败
    // 实际发生：01:15:03 → :04 → :08 → :13（指数退避，间隔 1s/4s/5s）
    // ```
    //
    // 而「这台机器上没有这个 provider 的上游」是**确定性失败** —— 重试一万次
    // 结果一样，只是把一次报错拖成一串。
    //
    // ⚠️ 这条判据我在 #640 里刚写过（不能把 401 包成 5xx 让客户端疯狂重试），
    //    然后发现自己在 #487 里就犯了 —— 同一个错，两个方向。
    //
    // 用 400：请求本身没毛病，但它要求的那个 provider 在这台机器上不存在。
    // 上层会对 4xx 直接报错，不再重试。
    let Some(target) = up.target(&provider_id) else {
        // ⚠️ 文案要指向**真因**。dgc 那条最常见的成因是「没登录」或
        //    「登录了但拿不到凭据」—— 而不是用户以为的「网络/网关坏了」。
        //    （命令 `providers.toml` 没登记是 BYOK 那边的成因，现在 dgc 恒在了，
        //     所以只对自定义 provider 成立。）
        let hint = if provider_id == crate::providers::DGC_PROVIDER_ID {
            "`dgc` 是平台内置的（不需要写进 providers.toml）。\n\
             它现在没进上游表，最可能是**没登录**，或者登录了但拿不到云端凭据。\n\
             可以去设置里重新登录一次；这不是网络问题。"
                .to_string()
        } else {
            format!(
                "这个 provider 没在 `providers.toml` 里登记，\
                 或者它的 base_url / api_key 缺一个。\n\
                 现在能用的 provider：{:?}",
                up.provider_ids()
            )
        };
        return reply_text(
            req,
            400,
            &format!("provider {provider_id:?} 没有可用的上游 —— 这不是网络问题。\n{hint}"),
        );
    };

    // ── 拼上游 URL ──
    //
    // ⚠️ #902 起 `base_url` 是**上游的完整前缀**（可能带 `/v1`，也可能不带），
    //    而 `path` 恒带 `/v1/` 前缀（client 的 `base_url` 是 `127.0.0.1:PORT/v1`，
    //    它拼出来就是 `/v1/chat/completions` —— 见 [`owns`] 只收支 /v1 路径）。
    //
    //    ⇒ 两边不能都带：这里把 `path` 的 `/v1` **剥掉**再拼。
    //
    // | base_url | path | 拼出 |
    // |---|---|---|
    // | `https://api.deepseek.com/v1` | `/v1/chat/completions` | `/v1/chat/completions` |
    // | `https://api.deepseek.com` | `/v1/chat/completions` | `/chat/completions` |
    // | `.../api/plan/v3` | `/v1/chat/completions` | `/api/plan/v3/chat/completions` |
    //
    // ⚠️ 只剥**前缀那一个** `/v1`，不动中间路径里的 v1（`/v1/proxy` 这种）。
    //    `strip_prefix` 天然只匹配开头，`/v1extra/x` 也不会被误剥（它开头不是 `/v1`）。
    let url = upstream_url(&target.base_url, path);

    // ── 自报家门（爹 2026-11-20 在 magpie 上看到的是 `ureq`）──
    //
    // `ureq` 的默认 UA 是 `ureq/<ver>`（`ureq-3.4.2/src/config.rs:937`）
    // ⇒ 网关只知道「有个 rust 客户端」，不知道是 legion。
    //
    // 带上 agent 标识更好：网关能按 agent 分账。这正好补上
    // `legion-ides/src/usage_trace.rs:83-88` 记的那个缺口 ——
    // 「网关看到的只有模型 id 和客户端库名，逻辑名只存在于 legion 本地」。
    //
    // ⚠️ 用**请求级** header 不用 `agent.user_agent(..)`：Agent 每请求新建，
    //    config 也是每请求现拼，两个都行 —— 但只写一处才少一个「记得两处都设」。
    let ua = match &agent_tag {
        Some(t) => format!("{} (agent={t})", crate::USER_AGENT),
        None => crate::USER_AGENT.to_string(),
    };

    // ── 会话名（网关的 `Sessions` 分组，2026-12-03 实测反推）──
    //
    // ⚠️ legion **没有会话概念**：一个进程从起到退就是同一场，没有 new session，
    //    也没有「什么时候该换」这种时刻可等。所以这里不发明会话，只给一个
    //    **能分账的自然边界**：一天 × 一个 agent。同一天同一个 agent 跑一百轮
    //    共用一个名 —— 那正是事实，不是近似。
    //
    // ⚠️ **UA 保持 `legion/...` 不动**（爹 2026-12-03 定的）：网关拿 UA 分的
    //    是**卡片**那一层，跟着 agent 走就会把面板切成一堆碎卡；分账靠的是
    //    `Sessions` —— 一个与 `Agents` **并列**的维度（magpie 二进制里
    //    `Summary.Sessions []Group` 紧挨着 `Agents []Group`，同样在 `by` 之外）。
    //
    // ⚠️⚠️ **日期每请求现算**，不能在 `Server::new` 里算一次：router 是长驻
    //    进程，启动时算一次 ⇒ 过了午夜之后一整天都记在前一天名下，
    //    而且这种错**不会报错**，只是账目悄悄错位。
    let session_id = session_id_for(
        &chrono::Local::now().format("%Y-%m-%d").to_string(),
        agent_tag.as_deref(),
    );

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(UPSTREAM_TIMEOUT))
        // ⚠️⚠️ **必须关掉「4xx/5xx 当错误」**（#640）。
        //
        // ureq 默认把非 2xx 变成 `Err(StatusCode(u16))` —— 那个错误**只带码不带正文**。
        //
        // 以前这里就吃这个亏：拿到码之后自己拼一句
        // `"upstream returned an error status"` 发回去，服务端那句
        // `{"error":{"message":"Invalid token …"}}` **从头到尾没到过任何人手里**：
        //
        //   · 界面：显示「上游响应无法识别（协议不兼容）」—— 错因
        //   · 日志：ides-core 打的「完整原文见本条日志」，存的其实是那句占位符
        //     （还多带一条 `json_error: expected value at line 1 column 1`，
        //      因为它拿一句英文散文去 JSON 解析）
        //
        // ⇒ 让所有响应都从 `Ok` 出来，状态码 + 正文都拿得到，判断交给上层。
        //
        // ⚠️ 同一个库、同一个项目、同一个问题 —— `dgc_account.rs:212` 早踩过并修过一次。
        .http_status_as_error(false)
        .build()
        .into();

    // ⚠️⚠️ **从干净的 header 重建，不在原 header 上加**。
    //
    // 这是 #548 第七节坑② 的落地。`egg` 的实账：
    // 不同 provider 的 auth header 名不同（`x-api-key` vs `Authorization`），
    // 往**已经有旧 header 的 dict** 里注入新凭据**不会覆盖旧的** ——
    // 结果是「旧 key 和真 key 同时出现」，而上游可能认的是旧那个。
    //
    // ⇒ 这里只放五样：Content-Type / Accept / 我们自己的 Authorization
    //    / 上游带来的 `x-ides-agent` / 我们自己算的 `x-session-id`。
    //    **其它一律不转发**（包括 client 带来的任何认证头、Cookie、Referer）。
    //
    // ⚠️ `x-ides-agent` 和 `x-session-id` 是**故意破例**的：它们不是凭据，
    //    是 agent 标识（ides-core#49）和分账用的会话名，本来就要让网关看见。
    //    上面的铁律防的是「旧凭据偷偷跟着走」，不是「什么头都不准过」。

    // ⚠️ ureq 的 `RequestBuilder` 是 **typestate**：`post()` 给
    //    `RequestBuilder<WithBody>`，`get()` 给 `RequestBuilder<WithoutBody>`。
    //    两者**不是一个类型**，不能塞进同一个 `if/else` 表达式。
    //
    // ⭐ 但 header 那几行**不必写两遍**：`header` 挂在
    //    `impl<Any> RequestBuilder<Any>` 上（`ureq-3.4.2/src/request.rs:55,86`），
    //    返回 `Self` ⇒ 泛型函数可行，抽到 [`upstream_headers`]。
    //    （2026-11-20 改：原注释写着「抽泛型函数也不行」，实际可行 ——
    //      抄下来的判据不等于实现跟上了。）
    let sent = if is_post {
        upstream_headers(
            agent.post(&url),
            target.api_key.as_str(),
            &ua,
            agent_tag.as_deref(),
            &session_id,
        )
        .send(body.as_slice())
    } else {
        upstream_headers(
            agent.get(&url),
            target.api_key.as_str(),
            &ua,
            agent_tag.as_deref(),
            &session_id,
        )
        .call()
    };

    let mut res = match sent {
        Ok(r) => r,
        // ⚠️ 走到这里的只有「连不上 / 超时」这类**没有 HTTP 响应**的错。
        //
        // ⚠️ 非 2xx **不再走这里**（#640）：`http_status_as_error(false)` 之后
        //    4xx/5xx 也是 `Ok`，带着状态码 + 正文一起下来，下面原样透传。
        //    以前这里有一段 `Err(ureq::Error::StatusCode(code))`，它把正文丢了 ——
        //    那正是 #640 的成因。
        Err(e) => {
            // ⚠️ **把实际发出的 URL 一起报出来**（#946）：base_url 缺一段时，
            //    `{e}` 只说「连不上」，看的人无从判断到底打到了哪。URL 自己说话。
            return reply_text(req, 502, &format!("连不上上游：{e}\n请求的是：{url}"));
        }
    };

    let status = res.status().as_u16();
    let reason = res.status().canonical_reason().unwrap_or("OK").to_string();

    // ⚠️ 只搬 `Content-Type` —— 别的都**不搬**。
    //
    // 特别是 `Content-Length` / `Transfer-Encoding`：
    // 那是上游那一跳的编码决定，我们这一跳全走 chunked（见下）。
    // 照搬 Content-Length 会让客户端按错误的长度读。
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();

    // ⚠️ 非 2xx 现在**原样透传**（#640）—— 但要说一声。
    //
    // 不说的话，出事时排障的人只拿得到客户端那边的报错（而客户端那句
    // 可能是「协议不兼容」这种把错因指错的句子），完全不知道 router 这边
    // 已经拿到了什么。只打状态码 + 类型，**不打正文** —— 正文可能带 key。
    if !(200..300).contains(&status) {
        eprintln!(
            "[llm-router] ⚠️ 上游 {status} {reason}（Content-Type: {content_type}）\
             \n   正文原样回给客户端（#640）。如果界面显示的错因对不上，看客户端日志里那个 body。"
        );
    }

    // ⭐⭐ **A 层防线：上游返回 HTML ⇒ 那是错误页，不是 API 响应**（#632）
    //
    // # 为什么必须有这一条
    //
    // OpenAI 兼容 API 的正确响应**只有两种**：
    //   · `application/json`      —— 非流式
    //   · `text/event-stream`     —— 流式
    //
    // **任何 `text/html` 都一定不是 API 响应**，而是某个网页：
    // 网关的 SPA 兜底页 / 反代的 502 页 / 维护公告页 / 登录跳转页。
    //
    // # 不拦会怎样（2026-11-17 真实事故）
    //
    // 路径少一个 `/v1` ⇒ 落到 New API 的 SPA 兜底 ⇒ `200 + text/html`。
    // 流式客户端把 HTML 当 SSE 读：里面没有 `data:` 行 ⇒ **0 个事件** ⇒
    // `Ok(空回复)` ⇒ agent 静默回一条**空气泡**，用户看不到任何错误。
    //
    // ⚠️ 它比「报错」难查得多：`200` 看起来是成功的，界面只是「什么都没说」。
    //    非流式那条（REM 提炼）至少还会 serde 失败打日志，流式这条完全静默。
    //
    // # 为什么判 `text/html` 而不是「非 event-stream 就拦」
    //
    // 因为 `application/json` 是**正常的**（非流式请求、`/v1/models`）。
    // 判据要窄：只拦那个**无论如何都不该出现**的类型。
    // 这样不会因为误判把正常请求打死 —— 修一个 bug 造一个 bug 更糟。
    //
    // # 状态码怎么给
    //
    // · `200 + HTML` ⇒ **502**：上游不符合协议，是**我们这边**的配置问题
    //   （路径拼错 / 网关指错），不是客户端能修好的。
    // · 非 200 + HTML ⇒ **保留原状态码**，只把 body 换成可读的说明。
    //   ⚠️ 不能一律改成 502：上层 `ChatClient` 靠状态码判断要不要重试
    //   （429 / 5xx 可重试，401 不可），改掉会让它对必败的事疯狂重试。
    if content_type.to_ascii_lowercase().contains("text/html") {
        let code = if (200..300).contains(&status) {
            502
        } else {
            status
        };
        return reply_text(
            req,
            code,
            &format!(
                "上游返回了 HTML 网页（Content-Type: {content_type}）而不是 API 响应。\n\
                 这不是「模型没说话」，是请求根本没到 LLM 接口。\n\
                 请求的是：{url}\n\
                 常见原因：\n\
                 · base_url 少了 `/v1`（New API 会把非 /v1 路径交给 SPA 兜底，返回 200 + HTML）\n\
                 · 网关地址指错了（打到控制台 / 登录页）\n\
                 · 反代或 CDN 吐了错误页\n\
                 见 issue #632。"
            ),
        );
    }

    // ⭐⭐ **从这里开始自己接管连接**（不再用 `Response`）。
    //
    // 为什么：`Response` 内部的 `io::copy` 不 flush，而底下的
    // `BufWriter` 是 1024 字节的 —— SSE 的 delta 几十字节一块，
    // 凑不满就一直不落 socket。实测首字节从 2ms 拖到 681ms。
    // 详见文件头那段。
    let mut sink = req.into_writer();

    // ⚠️ 写完头要**立刻 flush** —— 否则客户端连状态码都看不到。
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Transfer-Encoding: chunked\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n"
    );
    if sink
        .write_all(head.as_bytes())
        .and_then(|_| sink.flush())
        .is_err()
    {
        return; // 客户端已经断了，没什么可做的
    }

    // ── 边读上游边转，**每块 flush** ──
    //
    // ⚠️ 不攒批：上游吐多少就转多少。这是「行为跟现在完全一样」的全部含义。
    //
    // ⭐ 用量账本挂在**旁路**：同一片字节另喂一份 `UsageProbe`（只解析 usage，不攒整份 body）。
    //    它出错静默吞掉，不挡首字节、不改转发字节。
    let mut probe = super::usage_ledger::UsageProbe::new(&content_type);
    let mut client_gone = false;
    let mut upstream = res.body_mut().as_reader();
    let mut buf = [0u8; 8192];
    loop {
        let n = match upstream.read(&mut buf) {
            Ok(0) => break, // 上游吐完了
            Ok(n) => n,
            Err(_) => break, // 上游断了 —— 下面的 0 帧会告诉客户端「到此为止」
        };
        // chunked 帧：`<十六进制长度>\r\n<payload>\r\n`
        let frame = format!("{:x}\r\n", n);
        if sink.write_all(frame.as_bytes()).is_err()
            || sink.write_all(&buf[..n]).is_err()
            || sink.write_all(b"\r\n").is_err()
            || sink.flush().is_err()
        {
            // 客户端断开（用户切走了 / 关了）—— 直接停，不报错。
            // ⚠️ 这跟「上游出错」是两件事，别混淆成 502。
            client_gone = true;
            break;
        }
        probe.feed(&buf[..n]);
    }

    // ── 记账（旁路：采到 usage 才记；没采到就不记，不编 0）──
    probe.finish();
    if is_post && path.ends_with("/chat/completions") {
        if let (Some(u), Some(real)) = (probe.usage(), real_model.as_deref()) {
            ctx.usage.record(super::usage_ledger::UsageRecord {
                ts_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
                agent_tag: agent_tag.clone().unwrap_or_default(),
                provider_id: provider_id.clone(),
                logical_model: logical_model.clone().unwrap_or_default(),
                real_model: real.to_string(),
                input_tokens: u.input_tokens,
                cached_tokens: u.cached_tokens,
                output_tokens: u.output_tokens,
            });
        }
    }

    if client_gone {
        return;
    }

    // 结束帧
    let _ = sink.write_all(b"0\r\n\r\n");
    let _ = sink.flush();
}

// ─────────────────────── 小工具 ───────────────────────

/// 读 body，超上限明确报错。
fn read_body(req: &mut Request) -> Result<Vec<u8>, (u16, &'static str)> {
    let mut buf = Vec::new();
    // 多读 1 字节用来判断「是不是超了」——
    // 只读到 MAX 就停的话，分不清「刚好 MAX」和「超过 MAX」。
    let n = req
        .as_reader()
        .take(MAX_BODY_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| (400, "读请求体失败"))?;
    if n > MAX_BODY_BYTES {
        // ⚠️ 413 而不是 400：让上游/客户端知道是**大小**问题。
        //    截断后转发是最差的选择 —— 上游会报一个跟真实原因无关的 400。
        return Err((413, "请求体超过 16MB 上限"));
    }
    Ok(buf)
}

/// magpie 会话名的上限（实测：超过 128 个字符它**静默截断**，不报错也不拒收）。
///
/// 我们自己也截一遍，是为了让「legion 记的」和「网关记的」是同一个字符串 ——
/// 否则一个超长 agent 名会在两边显示成两个不同长度的名字，而没有任何地方会提示。
const SESSION_ID_MAX_CHARS: usize = 128;

/// 把 agent 标识压成会话名里那一段 slug。
///
/// `legion/er` → `er`；`legion/er:refine` → `er:refine`；`legion/ a b ` → `a-b`。
///
/// ⚠️ 三条清洗都是**实测**反推的（2026-12-03 直读 magpie 的 `usage.jsonl`）：
/// - **空白会截断**：`aa bb` 落库就是 `aa` ⇒ 空白必须换成 `-`，不能指望它原样留。
/// - `legion/` 前缀是纯噪声（会话列表里每行都顶着它）⇒ 剥掉。
/// - `:refine` **保留**：refine 和普通对话要分开记 —— 这正是不用 UA 分账的全部理由。
fn session_slug(agent_tag: &str) -> Option<String> {
    let t = agent_tag.trim();
    let t = t.strip_prefix("legion/").unwrap_or(t);
    let mut out = String::with_capacity(t.len());
    for c in t.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':') {
            out.push(c);
        } else {
            // ⚠️ 不是「删掉」而是「换成 `-`」：删掉会让 `a/b` 和 `ab` 撞成同一个会话。
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    (!out.is_empty()).then(|| out.to_string())
}

/// 这一次请求的会话名：`2026-12-03-er` / `2026-12-03-er:refine` / `2026-12-03`。
///
/// ⚠️ `day` 由调用方给，**不在这个函数里读时钟** —— 否则这函数没法用表驱动钉住。
fn session_id_for(day: &str, agent_tag: Option<&str>) -> String {
    let id = match agent_tag.and_then(session_slug) {
        Some(slug) => format!("{day}-{slug}"),
        // 没有 agent 标识 ⇒ 只留日期，**不编一个假的 slug**（编出来的比没有更坏）。
        None => day.to_string(),
    };
    id.chars().take(SESSION_ID_MAX_CHARS).collect()
}

/// 两个 typestate 共用的那几行 header —— **只写一份**。
///
/// 凭据规则（#548 第七节坑②）仍然成立：**不转发 client 带来的任何认证头 / Cookie / Referer**，
/// 这里只有五样 —— Content-Type / Accept / 我们自己的 Authorization / agent 标识 / 会话名。
///
/// ⚠️ `x-ides-agent` 和 `x-session-id` 是**故意破例**的：它们不是凭据，
/// 是 ides-core#49 定的 agent 标识和本文件 [`session_id_for`] 算出来的分账用会话名，
/// 本来就要让网关看见。
fn upstream_headers<B>(
    rb: ureq::RequestBuilder<B>,
    api_key: &str,
    ua: &str,
    agent_tag: Option<&str>,
    session_id: &str,
) -> ureq::RequestBuilder<B> {
    let mut rb = rb
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Authorization", &format!("Bearer {api_key}"))
        .header("User-Agent", ua);
    if let Some(t) = agent_tag {
        rb = rb.header("x-ides-agent", t);
    }
    rb.header("x-session-id", session_id)
}

/// 取一个 header（同名多个时取第一个）。
///
/// ⚠️ 两个 tiny_http 的坑：
/// - `HeaderField::equiv` 要求 `&'static str`（它内部拿字面量做比较）——
///   所以参数是 `&'static str` 而不是 `&str`。字面量调用照写就行。
/// - `HeaderValue` 没有 `to_str()`；它 Deref 到 `AsciiStr`，而 `AsciiStr` 有 `Display`
///   ⇒ 直接 `to_string()`。
fn header_value(req: &Request, name: &'static str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.to_string())
}

fn reply_text(req: Request, code: u16, msg: &str) {
    let mut resp = Response::from_data(msg.as_bytes().to_vec()).with_status_code(StatusCode(code));
    if let Ok(h) = Header::from_bytes(b"Content-Type", b"text/plain; charset=utf-8") {
        resp.add_header(h);
    }
    let _ = req.respond(resp);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 默认 provider 的 base_url —— base_url 语义那批用例只关心它。
    fn base_of(u: &LlmUpstream) -> String {
        u.target(DEFAULT_PROVIDER_ID)
            .expect("默认 provider 该存在（new 里面必插一条）")
            .base_url
    }

    fn up(base: &str, key: &str, token: &str) -> LlmUpstream {
        // ⚠️ 这些单验证的是 base_url 的规整（只削尾斜杠）
        //    ⇒ 表可以是空的（#648 之后没有「默认模型」要给了）。
        LlmUpstream::new(DEFAULT_PROVIDER_ID, base, key, token)
    }

    /// ⚠️ 这条**改过断言**（#902）：以前守的是「削掉尾部的 `/v1`」，
    /// 现在守的是「**只削尾部斜杠，`/v1` 一个字都不动**」。
    ///
    /// 语义变了的理由见 [`normalize_base`]：`/v1` 是不是该有，取决于上游，
    /// 代码猜不得（火山方舟 Agent Plan 的路径里就没有 v1 段）。
    #[test]
    fn new_only_trims_trailing_slashes() {
        // `/v1` 原样保留
        assert_eq!(
            base_of(&up("http://127.0.0.1:3425/v1", "k", "t")),
            "http://127.0.0.1:3425/v1"
        );
        // 没 /v1 的也不动
        assert_eq!(
            base_of(&up("https://api.deepseek.com", "k", "t")),
            "https://api.deepseek.com"
        );
        // 尾部斜杠要削（否则会拼出 `//chat/completions`）
        assert_eq!(base_of(&up("http://x:1/v1/", "k", "t")), "http://x:1/v1");
        assert_eq!(base_of(&up("http://x:1/", "k", "t")), "http://x:1");
        assert_eq!(base_of(&up("http://x:1/v1///", "k", "t")), "http://x:1/v1");
        // 大写 V1 也**不削**了（以前会削 —— 那是同一个猜测的两面）
        assert_eq!(base_of(&up("http://x:1/V1", "k", "t")), "http://x:1/V1");
        // 中间有 v1 的自然也不动
        assert_eq!(
            base_of(&up("http://x:1/v1/proxy", "k", "t")),
            "http://x:1/v1/proxy"
        );
    }

    /// ⭐ 端到端拼 URL —— 这是 #902 最容易错的一行。
    ///
    /// 两边都可能带 `/v1`，拼出来**只能有一个**；而**没有** v1 段的上游
    /// （火山方舟 Agent Plan）一个字都不能被塞进去。
    #[test]
    fn upstream_url_表() {
        // ① base 带 /v1 ⇒ 剥 path 的那个
        assert_eq!(
            upstream_url("http://127.0.0.1:3425/v1", "/v1/chat/completions"),
            "http://127.0.0.1:3425/v1/chat/completions"
        );
        // ② base 是裸根 ⇒ 打 /chat/completions（deepseek / magpie 实测都通）
        assert_eq!(
            upstream_url("https://api.deepseek.com", "/v1/chat/completions"),
            "https://api.deepseek.com/chat/completions"
        );
        // ③ ⭐ 没有 v1 段的上游（火山方舟 Agent Plan）—— 一个字都不该多
        assert_eq!(
            upstream_url(
                "https://ark.cn-beijing.volces.com/api/plan/v3",
                "/v1/chat/completions"
            ),
            "https://ark.cn-beijing.volces.com/api/plan/v3/chat/completions"
        );
        // ④ base 尾部斜杠不产生 `//`
        assert_eq!(
            upstream_url("http://x:1/v1/", "/v1/chat/completions"),
            "http://x:1/v1/chat/completions"
        );
        // ⑤ 前缀只剥一次，中间路径里的 v1 不动（`/v1/proxy` 那种 agent 形态）
        assert_eq!(
            upstream_url("http://x:1", "/v1/models"),
            "http://x:1/models"
        );
    }

    #[test]
    fn owns_only_v1_paths() {
        assert!(owns("/v1/chat/completions"));
        assert!(owns("/v1/models"));
        // ⚠️ 别把 viewer 那几条吃进去
        assert!(!owns("/doc"));
        assert!(!owns("/api/docMeta"));
        assert!(!owns("/assets/index.js"));
        // 相似前缀但不是
        assert!(!owns("/v1extra/x"));
    }

    #[test]
    fn configured_requires_all_three() {
        assert!(up("http://x", "sk-1", "tok").is_configured());
        // ⚠️ 空 token 必须判成「没配好」—— 否则就是一个开着门的代理
        assert!(!up("http://x", "sk-1", "").is_configured());
        assert!(!up("http://x", "", "tok").is_configured());
        assert!(!up("", "sk-1", "tok").is_configured());
        // 只有空白也不行
        assert!(!up("  ", "sk-1", "tok").is_configured());
    }

    // ─────────────────── 会话名（`x-session-id`）───────────────────

    /// ⭐⭐ **表驱动钉住清洗规则** —— 每一条都由网关的**实测行为**反推，
    /// 不是「我觉得这样好看」（2026-12-03 直读 magpie 的 `usage.jsonl`）。
    ///
    /// ⚠️ 这些规则一旦错，后果是「名字静默变短 / 两个 agent 撞成一个会话」：
    /// 本地一切正常，只有站在网关那一侧才看得见 —— 所以必须在这里钉死。
    #[test]
    fn session_id_表() {
        // ① 普通 agent：`legion/` 前缀剥掉（会话列表里每行都顶着它，纯噪声）
        assert_eq!(
            session_id_for("2026-12-03", Some("legion/er")),
            "2026-12-03-er"
        );
        // ② refine **单列** —— 这正是不用 UA 分账的全部理由
        assert_eq!(
            session_id_for("2026-12-03", Some("legion/er:refine")),
            "2026-12-03-er:refine"
        );
        // ③ 没有 agent 标识 ⇒ 只留日期，**不编一个假的 slug**
        assert_eq!(session_id_for("2026-12-03", None), "2026-12-03");
        // ④ 空串 / 纯空白 = 没有（跟 `agent_tag` 那条过滤同一条判据）
        assert_eq!(session_id_for("2026-12-03", Some("")), "2026-12-03");
        assert_eq!(session_id_for("2026-12-03", Some("   ")), "2026-12-03");
        // ⑤ 空白换成 `-` —— 实测 `aa bb` 会被网关**截成 `aa`**，原样留等于天天丢后缀
        assert_eq!(
            session_id_for("2026-12-03", Some("legion/a b")),
            "2026-12-03-a-b"
        );
        // ⑥ 前缀只剥**一次**，而且只在开头剥（中间那个 `legion` 是名字的一部分）
        assert_eq!(
            session_id_for("2026-12-03", Some("legion/legion/x")),
            "2026-12-03-legion-x"
        );
        assert_eq!(
            session_id_for("2026-12-03", Some("a/legion/b")),
            "2026-12-03-a-legion-b"
        );
        // ⑦ 不可用字符是**换成 `-` 不是删掉** —— 删掉会让 `a/b` 和 `ab` 撞成同一个会话
        assert_ne!(
            session_id_for("2026-12-03", Some("legion/a/b")),
            session_id_for("2026-12-03", Some("legion/ab"))
        );
        // ⑧ 整段都不可用（中文）⇒ 退回只留日期，而不是一串孤立连字符
        assert_eq!(
            session_id_for("2026-12-03", Some("legion/阿德")),
            "2026-12-03"
        );
        // ⑨ 日期是**入参**不是常量：换一天必须换名，否则跨午夜就全天错位
        assert_ne!(
            session_id_for("2026-12-03", Some("legion/er")),
            session_id_for("2026-12-04", Some("legion/er"))
        );
    }

    /// ⚠️ 超长 agent 名：我们**自己先截**到网关的上限（128）。
    ///
    /// 不截的后果不是报错 —— 是网关静默截、我们不截，两边显示成两个长度不同的名字。
    #[test]
    fn session_id_在网关上限处自己截断() {
        let long = format!("legion/{}", "x".repeat(200));
        let id = session_id_for("2026-12-03", Some(&long));
        assert_eq!(id.chars().count(), SESSION_ID_MAX_CHARS);
        assert!(
            id.starts_with("2026-12-03-"),
            "截断不能把日期截掉，实际：{id}"
        );
        assert!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._:".contains(c)),
            "截出来的是 header 值，不能带控制字符或空白：{id}"
        );
    }
}
