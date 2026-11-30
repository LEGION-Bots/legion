//! ⭐ **模型供应商设置页的 IPC 转发**（#614）—— 壳里只做「叫 core 干活 + 转出去」。
//!
//! 业务在 [`legion_core::providers`]（43 条测试）。这里只有四件事：
//!
//! | 命令 | 干什么 |
//! |---|---|
//! | [`list_providers`] | 读 `providers.toml`，转成**不含 key** 的行 |
//! | [`save_provider`] | 写一条（新增或改），然后**热更 router** |
//! | [`delete_provider`] | 删一条，然后同样热更 |
//! | [`test_provider`] | 打一次 `/v1/models` —— **就测这一次，不落盘** |
//!
//! # ⚠️⚠️ 一：key **绝不回前端**
//!
//! [`ProviderRow`] 里没有 `api_key`，只有 `key_state`（`plain` / `secret` / `none`）
//! 和 `secret_name`（`secrets/` 下那个**文件名**，不是 key 本身）。
//!
//! 这跟 `ProviderEntry` 手写 `Debug` 是同一条判据：**靠「记得别传出去」是拦不住的，
//! 要让「能传出去的东西」里根本没有它。** 设置页需要的只是「配没配」。
//!
//! # ⚠️⚠️ 二：保存后**不用重启**
//!
//! 这条以前被误解过（#614 原文写着「必须重启」，已经过期）。
//!
//! ```text
//! agent 拿到的 base_url = 127.0.0.1:<port>/v1      ← 永远是本机地址，不变
//! 真上游活在 router 内部那张表里：Arc<RwLock<HashMap<id, ProviderTarget>>>
//! ```
//!
//! 而 [`legion_core::local_server::Server::sync_llm_providers`] 是**整表替换**，
//! 登录后填凭据走的就是这条路（`auth_cmds::prime_after_login`）。
//! ⇒ 这里写完立刻调一次，**本次进程内就生效**。
//!
//! 但仍然要处理「没生效」：`sync` 返回 0 时把话说清楚（见 [`sync_router`]），
//! 不许静默假装成功 —— 那正是「以为的和做的不一样」。
//!
//! # ⚠️⚠️ 三：测试连接**不落盘**（煊 2026-11-20 拍）
//!
//! > 「这个结果是以前的，不代表之后。而且这个测试跟邮箱测试连接、数据库工具
//! >  测试数据库连接是一样的作用。仅仅当时 test 一下。」
//!
//! ⇒ 没有任何 `last_tested` 字段，不写进 `providers.toml`。
//! 把会过期的事实存成静止的绿勾 = 让界面撒谎。
//!
//! # ⚠️ 四：删 provider **不删 `secrets/` 里的文件**（煊 2026-11-20 拍）
//!
//! 两条理由，都不是洁癖：
//!
//! 1. `secrets::` 里**根本没有 delete** —— 为一个不可撤销的动作专门开一个 API
//! 不划算；
//! 2. 更要紧的：`secrets/` 是 **MCP 与 provider 共用**的同一层名字空间
//!    （`mcp/loader.rs` 和 `providers.rs` 读的是同一个目录、同一套名字）。
//!    删 provider 顺手删掉 secret，会连带打掉一个同名 MCP server 的凭据，
//!    而且**不报错** —— 下次连接时才「read 不到」。
//!
//! ⇒ 只删 `providers.toml` 里那一段。弹窗里把文件路径明确写出来。

use legion_core::paths::Roots;
use legion_core::providers::{self, ProviderEntry, ProviderKind, ProviderList, DGC_PROVIDER_ID};

use crate::resolve_provider_sources;

/// 数据根（`~/.legion`）—— 跟 MCP 配置同级。
fn data_root() -> std::path::PathBuf {
    Roots::detect().data().to_path_buf()
}

/// 测试连接的超时。
///
/// ⚠️ 比 `model_refresh::TIMEOUT`（15s，后台线程）短：这一条是**用户点了按钮在等**。
/// 但也不能太短 —— dgc dev server 在 WSL 里、还要过一层端口转发。
const TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// 保存/删除 provider 之后**重拉模型清单**的超时。
///
/// ⚠️ 跟 [`TEST_TIMEOUT`] 不是一回事：那个是用户点了按钮在等屏幕，
/// 这个是用户**已经拿到「保存成功」之后**才跑的后台活 —— 可以慢一点。
/// 但也不能太慢：拖 N 分钟的话用户早就点开菜单了，菜单里还是旧的。
const CATALOG_REFRESH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// ⭐⭐ 保存 / 删除 provider 之后，在**后台**重拉模型清单，拉完再通知前端。
///
/// # 为什么必须有这一步（#890）
///
/// 保存 provider 原来只做两件事：写 `providers.toml` + `sync_router()`。
/// 但「发消息能走通」和「菜单里能选到」是**两份数据**：
///
/// | 数据 | 谁写 | 保存时更了吗 |
/// |---|---|---|
/// | llm-router 的转发路由（内存） | `sync_router` | ✅ |
/// | `models-cache.json` | 启动时的 `fetch_all` | ❌ **从来没人更** |
///
/// ⇒ 现象是「保存成功、测试能列出模型、菜单里一条都没有，除非重启」。
/// 这比完全不生效更毒 —— 用户看到的是「成功」。
///
/// # ⚠️⚠️ 顺序不能反
///
/// [`fetch_and_store`](legion_core::model_catalog::fetch_and_store) 先落盘，
/// **落盘成功之后**才 emit。前端的 `models` handler 是 `modelsStore.load()`
/// （只读缓存，不打网络）——
/// 先 emit 后落盘的后果是「事件发了、界面没变、而且不报错」，最坏的形态。
/// 这条判据在 `change-wire.ts` 那侧已经写死了，这里必须对齐。
///
/// # ⚠️ 为什么 spawn 而不是同步做
///
/// 要打 N 个 provider（每个一次请求 + 超时）。同步做会让「保存」按钮卡
/// N × 超时秒。而用户此时要的只是「文件写好了」这个答复 ——
/// 菜单晚一两秒刷新完全可以接受。
///
/// # ⚠️ 失败只吭声，不回溯影响保存结果
///
/// 文件已经写对了，保存就是成功的。拉不到模型是另一件事，
/// 打日志（跟 `main.rs` 启动链同一个格式）而不是把保存报成失败。
/// 重拉之后要不要通知前端「模型清单变了」。
///
/// 两个「磁盘已经变了」的理由，任一成立就得发：
///
/// - `stored` —— 这次重拉真的落盘了（部分成功也算）
/// - `cache_changed` —— 调用方在 spawn **之前**已经改过缓存
///   （删 provider 时的精确剔除，那一步不依赖网络）
///
/// ⚠️ 两个都假 ⇒ **不许发**。发的时候磁盘还没变 ⇒ 前端 `load()` 读到旧缓存 ⇒
/// 事件发了、界面没变、而且不报错（见下面的「顺序不能反」）。
///
/// ⭐ 抽成纯函数是因为第三个分支容易被漏掉：删 provider 时如果离线，
/// 剔缓存成功了、重拉失败了 —— 磁盘对、界面还是旧的，用户能选到
/// 一个发不出去的模型（#890 判据 3 的离线分支）。
fn should_emit_models_changed(stored: bool, cache_changed: bool) -> bool {
    stored || cache_changed
}

fn spawn_catalog_refresh(app: tauri::AppHandle, root: std::path::PathBuf, cache_changed: bool) {
    std::thread::spawn(move || {
        let sources = resolve_provider_sources(&root);
        let out =
            legion_core::model_catalog::fetch_and_store(&root, &sources, CATALOG_REFRESH_TIMEOUT);

        // ⚠️ 一个 provider 挂了不中断，但必须吭声（同 `main.rs` 的写法）——
        //    否则现象是「菜单里少了几个 provider」而没人知道为什么。
        for (id, err) in &out.failures {
            eprintln!("[models] ⚠️ provider {id:?} 拉取失败：{err}");
        }

        if !should_emit_models_changed(out.stored, cache_changed) {
            // 没落盘、调用方也没改过缓存 ⇒ 不发事件 ——
            // 发了前端读到的还是旧缓存（见上面「顺序」）。
            eprintln!(
                "[models] ⚠️ 改动后重拉没落盘：{}",
                out.skipped.as_deref().unwrap_or("原因未知")
            );
            return;
        }
        if !out.stored {
            // ⭐ 走到这儿说明缓存**已经被调用方改过了**（删 provider 的精确剔除），
            //    磁盘是对的、只是没拉到新清单 —— 不发事件界面就会停在旧状态。
            eprintln!("[models] ⚠️ 重拉没落盘，但缓存已被改动过 —— 照样通知前端重读");
        }

        eprintln!(
            "[models] ✅ 改动后重拉：{} 条（{} 个 provider）",
            out.models, out.providers
        );

        // ⭐ 落盘**之后**才发 —— 顺序见函数注释。
        crate::change_events::emit_domain_changed(
            &app,
            "models",
            crate::change_events::ChangedBy::System,
        );
    });
}

// ── 出口类型 ─────────────────────────────────────────────────────────

/// ⭐ key 存在哪 —— **三态**，不是 `bool`。
///
/// ⚠️ 用 `bool has_key` 会把「明文在 toml 里」和「引用 secrets/ 下的文件」
/// 说成同一件事，而那两件事对用户的意义完全不同（前者会进备份 / 进对话）。
#[derive(serde::Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum KeyState {
    /// 明文 `api_key` 就在 `providers.toml` 里（#630）。
    Plain,
    /// `api_key_secret` 指向 `secrets/<名字>`。
    Secret,
    /// 两样都没配。
    None,
}

/// 一行的**对外**形状 —— ⚠️ **没有 key 字段，一个都没有**。
///
/// ⚠️⚠️ **`rename_all = "camelCase"` 不是风格问题，是契约**（2026-11-20 真机翻车）：
/// 前端读的是 JSON 键（`r.baseUrl` / `r.keyState`），少了这行会输出 `base_url`，
/// 前端一个字段也读不到 —— 列表上每条都显示 `—`，详情说「没配 key」，
/// 而**没有任何地方报错**。
#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRow {
    pub id: String,
    pub display_name: Option<String>,
    /// `"custom"` —— 平台那条（`dgc`）**不出现在这个列表里**（煊 2026-11-20：
    /// 「平台 dgc 的就不用显示上去了，那个是内置的隐藏的」）。
    pub kind: String,
    pub base_url: Option<String>,
    pub key_state: KeyState,
    /// `key_state == secret` 时那个**文件名**（不是 key 本身）。
    pub secret_name: Option<String>,
    /// 用户手工指定的模型清单（#902）。`None` = 没写 = 自动拉 `/models`。
    ///
    /// ⚠️ 它要回传给前端 —— 编辑态得把现有清单回填进输入框，
    /// 否则用户一进编辑就把自己写的清单"弄丢"了。
    pub models: Option<Vec<String>>,
}

/// 列表 + 配置文件在哪（界面上要显示路径，用户可能想手改）。
#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersView {
    pub providers: Vec<ProviderRow>,
    /// `~/.legion/providers.toml` 的绝对路径。
    pub path: String,
}

/// 保存 / 测试的输入。
///
/// ⚠️ 这里**没有** `Debug` 派生 —— 下面手写了一份遮蔽 key 的。
///
/// ⚠️⚠️ **`rename_all = "camelCase"` 同样是契约**，而且这条更阴：
/// 前端发 `{displayName, baseUrl, apiKey}`，少了这行 ⇒ serde 找不到
/// `display_name` 等字段。而这些字段全是 `Option<T>`，serde 对**缺失的
/// Option 不报错、直接给 None** ⇒ 三个字段被静默丢掉，一路走到
/// `validate()` 才吭声「必须写 base_url」—— 看起来像用户没填，
/// 其实是**填了没接住**。key 也一样会丢（存下去的配置没有 key）。
#[derive(serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDraft {
    pub id: String,
    pub display_name: Option<String>,
    pub base_url: Option<String>,
    /// ⭐ **三态**，别合并成两个：
    ///
    /// | 值 | 含义 |
    /// |---|---|
    /// | `None` | **不改**（编辑态留空 = 保留原来的 key；新增态 = 没填） |
    /// | `Some("")` / 全空白 | **清空**（两个 key 字段都删掉）|
    /// | `Some("sk-...")` | 用这个新 key，写成**明文** `api_key` |
    ///
    /// ⚠️ 「没填」和「填了个空」必须拆开 —— 合并成一种的话，
    /// 用户清空输入框想删 key，结果变成「不改」，而界面上看着像删了。
    pub api_key: Option<String>,
    /// 手工模型清单（#902）。**不需要三态** —— 它跟 key 不一样：
    ///
    /// - key 不能让前端回填（回填等于把明文塞进界面），所以「没动过」和
    ///   「清空」必须靠 `Option` 区分。
    /// - 模型清单本来就该回填（编辑态显示现有的），所以前端永远发得出来
    ///   当前的全量值 ⇒ `None` / `Some(空)` 都当「清空」。
    pub models: Option<Vec<String>>,
}

impl std::fmt::Debug for ProviderDraft {
    /// ⚠️ 手写：这个结构里躺着明文 key，而 `{:?}` 到处都在用。
    /// 同 [`ProviderEntry`] 那条判据 —— 让 `{:?}` 本身安全。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderDraft")
            .field("id", &self.id)
            .field("display_name", &self.display_name)
            .field("base_url", &self.base_url)
            .field(
                "api_key",
                &self.api_key.as_deref().map(legion_core::credentials::mask),
            )
            .finish()
    }
}

/// 测试连接成功时给界面看的东西。
#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TestOutcome {
    /// 打通了，`/models` 里有多少个模型（手工清单时就是清单条数）。
    pub model_count: usize,
    /// 前几个模型名（界面上给一行样例，让人确认「这真是我要的那个网关」）。
    ///
    /// ⚠️ 只取前几个：几百个全传过去只是让 payload 变大。
    pub sample: Vec<String>,
    /// ⚠️ **这一档到底验了什么**（#902）。
    ///
    /// 手工填了模型清单时不探测 `/models`（火山那类上游没这个端点），
    /// 于是「测试通过」的含义变弱了 —— 必须让界面说出来，
    /// 不能让人以为「测试通过 = 一定能发对话」。
    pub note: Option<String>,
}

// ── 转换 ─────────────────────────────────────────────────────────────

fn row_of(e: &ProviderEntry) -> ProviderRow {
    // ⚠️ 用「填了哪个字段」判，不用 `resolve_api_key` —— 后者会**真去读文件**，
    //    而这里只需要知道「引用还指不指着」。文件丢了的引用仍然是 `secret`
    //    （界面上该显示「引用在这儿、文件不在」，不是「没配」）。
    let (key_state, secret_name) = if e.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
        (KeyState::Plain, None)
    } else if let Some(name) = e.api_key_secret.as_deref().filter(|s| !s.trim().is_empty()) {
        (KeyState::Secret, Some(name.to_string()))
    } else {
        (KeyState::None, None)
    };
    ProviderRow {
        id: e.id.clone(),
        display_name: e.display_name.clone(),
        kind: e.kind.as_str().to_string(),
        base_url: e.base_url.clone(),
        key_state,
        secret_name,
        models: e.models.clone(),
    }
}

/// 读到的清单 → 界面用的视图。
///
/// ⚠️ **平台那条（`dgc`）在这里被滤掉**，不是在前端滤 ——
/// 「界面上有哪几条」是这一层的事实，前端再滤一遍等于两份判据。
/// 而 `with_platform_entries` 那种「dgc 恒在最前」是**装配**用的，别混。
fn view_of(list: &ProviderList) -> ProvidersView {
    ProvidersView {
        providers: list
            .providers
            .iter()
            .filter(|e| e.id != DGC_PROVIDER_ID)
            .map(row_of)
            .collect(),
        path: providers::path(&data_root()).display().to_string(),
    }
}

/// 读现有清单（**不掺平台条目** —— 写回时不能把 dgc 写进用户文件）。
fn load_list(root: &std::path::Path) -> Result<ProviderList, String> {
    // ⚠️ 文件不存在 ⇒ 空清单（`default_list()` 里**有 dgc**，
    //    写回去就成了用户文件里的一条 dgc —— 而那不该落盘）。
    Ok(providers::load(root)?.unwrap_or_default())
}

/// 把草稿合进清单（纯函数 —— 好测，也不碰磁盘）。
///
/// # key 的三态处理（见 [`ProviderDraft::api_key`]）
fn merge_draft(list: &mut ProviderList, draft: &ProviderDraft) -> Result<(), String> {
    let base_url = draft
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut entry = match list.providers.iter().position(|e| e.id == draft.id) {
        Some(i) => list.providers.remove(i),
        None => ProviderEntry {
            id: draft.id.clone(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: None,
            api_key: None,
            api_key_secret: None,
            models: None,
        },
    };

    entry.display_name = draft
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    entry.base_url = base_url;

    match draft.api_key.as_deref() {
        // ① 不改 —— 原来的两个 key 字段原样留着
        None => {}
        // ② 清空 —— 两样都删（**注意**：custom 没 key 过不了 `validate`，
        //    所以这条实际会报错。文案在 validate 里，不在这里另写一份）
        Some(k) if k.trim().is_empty() => {
            entry.api_key = None;
            entry.api_key_secret = None;
        }
        // ③ 换新 key —— 写明文，并把 `api_key_secret` 清掉
        //
        // ⚠️ 必须清：`validate` 要求两个**二选一**，留着就成了「两个都填」⇒ 报错。
        //    而且留着更糟 —— 用户以为自己换了 key，实际生效的可能是旧引用。
        Some(k) => {
            entry.api_key = Some(k.trim().to_string());
            entry.api_key_secret = None;
        }
    }

    // 手工模型清单（#902）：
    //
    // - `None` / 空 ⇒ 清空（回到「自动拉 /models」）
    // - 非空 ⇒ 逐项 trim 后写进去
    //
    // ⚠️ **空串项在这里就滤掉**，不留到 `validate` —— 前端把多行文本
    //    按行切开时很容易留下尾随空行，那不是用户的意图，报错只会
    //    让人对着一个看不见的空行发愁。
    //    （`validate` 那道仍然保留：手改配置文件的人绕过界面。）
    entry.models = draft.models.as_ref().map(|ids| {
        ids.iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    });
    if entry.models.as_ref().is_some_and(|v| v.is_empty()) {
        entry.models = None;
    }

    list.providers.push(entry);
    Ok(())
}

/// 保存后把凭据**填进 router**（热更）。
///
/// # ⚠️ 为什么返回 `Result` 而不是打个日志就算
///
/// `sync` 返回 0 有两种完全不同的原因，而**界面该怎么显示取决于哪一种**：
///
/// | 情况 | 用户该做什么 |
/// |---|---|
/// | 没起 server（viewer / 测试） | 什么都不用做 —— 功能不适用 |
/// | 保存了但一条凭据都没解析出来 | ⚠️ 要说「这次的改动还发不出去」 |
///
/// 都当成成功，用户会以为「保存了就能用」，然后撞一个 503 去查网络。
///
/// ⚠️ 但**不能因此让保存失败**：文件已经写好了，配置是对的。
/// 返回的是「生效情况」的说明，不是错误。
fn sync_router(root: &std::path::Path) -> Option<String> {
    let sources = resolve_provider_sources(root);
    match legion_core::local_server::global() {
        Some(srv) => {
            let n = srv.sync_llm_providers(&sources);
            if n == 0 {
                return Some(
                    "配置已保存，但一条可用的凭据都没解析出来 —— \
                     现在发请求仍会失败。检查一下 key 和各 provider 的地址。"
                        .to_string(),
                );
            }
            eprintln!("[providers] ⭐ 热更完成：{n} 个 provider 生效");
            None
        }
        // viewer / 测试里没有 server —— 这件事不适用，不是错
        None => None,
    }
}

// ── 命令 ─────────────────────────────────────────────────────────────

/// 列出自定义 provider（**平台 dgc 那条不在里面**）。
///
/// 文件读不了 ⇒ `Err`（不吞）。⚠️ 但**调用方要能区分**「一条都没配」和
/// 「读挂了」：前者是空 `providers`，后者是 reject。
#[tauri::command]
pub fn list_providers() -> Result<ProvidersView, String> {
    let root = data_root();
    let list = providers::load(&root)?.unwrap_or_default();
    Ok(view_of(&list))
}

/// 新增 / 修改一条 provider。
///
/// 返回新的整份视图 + 一句「生效情况」的话（`None` = 一切正常）。
#[tauri::command]
pub fn save_provider(app: tauri::AppHandle, draft: ProviderDraft) -> Result<SaveOutcome, String> {
    let root = data_root();

    // ⚠️ 平台那条**不许从设置页改**（煊：内置的、隐藏的）。
    //    `id` 就等于 `dgc` 时直接拒 —— 界面上看不见它，但 IPC 是能直接调的。
    if draft.id.trim() == DGC_PROVIDER_ID {
        return Err(format!(
            "provider id {DGC_PROVIDER_ID:?} 是**平台保留**的名字（Legion 云端那条），\
             设置页不能改它。换一个 id。"
        ));
    }

    let mut list = load_list(&root)?;
    merge_draft(&mut list, &draft)?;
    providers::save(&root, &list)?;

    // ⭐ 热更**转发路由** —— 保存完立刻能发消息，不用重启
    let notice = sync_router(&root);
    let view = view_of(&list);

    // ⭐⭐ 重拉**模型清单** —— 另一份数据，`sync_router` 管不到（#890）
    //
    // `cache_changed = false`：保存路径没动过缓存，磁盘变没变得看重拉的结果。
    spawn_catalog_refresh(app, root, false);

    Ok(SaveOutcome { view, notice })
}

/// 删一条 provider。
///
/// ⚠️ **只删 `providers.toml` 里那一段**，`secrets/` 里的文件**不动**
/// —— 见文件头第 4 条（跟 MCP 共用名字空间）。
#[tauri::command]
pub fn delete_provider(app: tauri::AppHandle, id: String) -> Result<SaveOutcome, String> {
    let root = data_root();

    if id.trim() == DGC_PROVIDER_ID {
        return Err(format!(
            "provider id {DGC_PROVIDER_ID:?} 是**平台保留**的名字，设置页不能删它。"
        ));
    }

    let mut list = load_list(&root)?;
    let before = list.providers.len();
    list.providers.retain(|e| e.id != id);
    if list.providers.len() == before {
        // 没有这条 —— 不静默当成功（界面会显示「已删除」而其实什么都没发生）
        return Err(format!("没有 id 为 {id:?} 的 provider，可能已经被删掉了"));
    }

    providers::save(&root, &list)?;
    let notice = sync_router(&root);
    let view = view_of(&list);

    // ⭐⭐ **先把缓存里这条的模型剔掉**，再重拉（#890 验收判据 3）。
    //
    // 为什么不能只靠后面的重拉：重拉可能失败（离线 / 剩下的 provider 全挂），
    // 而失败时缓存**不会更新** —— 于是已删 provider 的模型一直留在菜单里，
    // 用户选一个发出去 404/502，原因指向一个早就删掉的供应商。
    //
    // 剔这一下是**不依赖网络**的，所以它才是判据 3 的真正保障；
    // 重拉只是把剩下的那些刷新一遍。
    let mut cache_changed = false;
    match legion_core::model_catalog::remove_provider(&root, &id) {
        Ok(0) => {}
        Ok(n) => {
            // ⭐ 磁盘真的变了 —— 后面重拉失败也得让前端重读（判据 3 的离线分支）。
            cache_changed = true;
            eprintln!("[models] 🗑️ 已从缓存剔掉 {n} 条（provider {id:?}）");
        }
        // 剔不掉不是致命错（缓存可能不存在 / 读坏了）—— 后面的重拉会兜，
        // 但要说一声，否则「删了还在」会变成下次排障的黑洞。
        Err(e) => eprintln!("[models] ⚠️ 从缓存剔 provider {id:?} 失败：{e}"),
    }

    spawn_catalog_refresh(app, root, cache_changed);

    Ok(SaveOutcome { view, notice })
}

/// ⭐ **测试连接** —— 打一次 `/v1/models`。
///
/// # ⚠️ 这个结果**不落盘**（煊 2026-11-20）
///
/// 跟邮箱测试、数据库工具测连接是同一类东西：**只反映当时**。
///
/// # key 从哪来
///
/// 1. 草稿里填了 → 用草稿的（用户在试一个新 key，还没保存）
/// 2. 草稿留空 → 用**已保存的**（编辑态里「不改 key 只改地址」也要能测）
///
/// ⚠️ 都不行就是错，而且要说清是「没填 key」而不是「连不上」——
/// 这两件事的处置完全不同（补 key vs 查网络）。
#[tauri::command]
pub fn test_provider(draft: ProviderDraft) -> Result<TestOutcome, String> {
    let root = data_root();
    let base_url = draft
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "还没填地址 —— 测试连接需要知道打到哪".to_string())?
        .to_string();

    let key = match draft
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(k) => k.to_string(),
        None => {
            // 用已保存的那条
            let saved = providers::load(&root)?
                .and_then(|l| l.providers.into_iter().find(|e| e.id == draft.id));
            match saved {
                Some(e) => e
                    .resolve_api_key(&root.join("secrets"))?
                    .ok_or_else(|| "这条 provider 还没配 key —— 填一个再试".to_string())?,
                None => return Err("还没填 key —— 测试连接要带凭据".to_string()),
            }
        }
    };

    // ⭐ 手工模型清单（#902）：用户写了清单就**不探测** `/models`。
    //
    // ⚠️ 火山方舟 Agent Plan 的数据面根本没有 `/models` —— 探测只会回 404，
    //    让用户以为「我配错了」，而他其实配得完全对。
    //
    // ⚠️ 代价要如实说：这一档**没验到任何网络**。`note` 会写清楚，
    //    界面照原样显示 —— 不能让人以为「测试通过 = 一定能发对话」。
    if let Some(ids) = draft.models.as_deref() {
        let ids: Vec<String> = ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !ids.is_empty() {
            return Ok(TestOutcome {
                model_count: ids.len(),
                sample: ids.iter().take(3).cloned().collect(),
                note: Some(format!(
                    "模型清单是你手工指定的（{} 条）—— 这一项**没有探测** `/models` 端点，\
                     所以只能说明清单填好了，不能说明上游通了。",
                    ids.len()
                )),
            });
        }
    }

    let models = legion_core::model_catalog::fetch_from(&draft.id, &base_url, &key, TEST_TIMEOUT)?;
    Ok(TestOutcome {
        model_count: models.len(),
        sample: models
            .iter()
            .take(3)
            .map(|m| m.label().to_string())
            .collect(),
        note: None,
    })
}

/// 保存 / 删除的结果。
#[derive(serde::Serialize, Clone, Debug)]
pub struct SaveOutcome {
    pub view: ProvidersView,
    /// 生效情况的一句话说明；`None` = 一切正常（热更成功或本来就不适用）。
    ///
    /// ⚠️ 这**不是错误**：文件已经写对了。它是「你这次改的东西现在能不能发出去」。
    pub notice: Option<String>,
}

// ── 测试 ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(id: &str, url: &str, key: Option<&str>) -> ProviderDraft {
        ProviderDraft {
            id: id.into(),
            display_name: None,
            base_url: Some(url.into()),
            api_key: key.map(str::to_string),
            models: None,
        }
    }

    fn list_with(e: ProviderEntry) -> ProviderList {
        ProviderList {
            providers: vec![e],
            unknown: Default::default(),
        }
    }

    fn plain(id: &str, key: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key: Some(key.into()),
            api_key_secret: None,
            models: None,
        }
    }

    fn via_secret(id: &str, name: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key: None,
            api_key_secret: Some(name.into()),
            models: None,
        }
    }

    // ── key 三态（`None` = 不改 / `""` = 清空 / 有值 = 换） ──────────

    #[test]
    fn 草稿留空_不动已存的明文_key() {
        let mut l = list_with(plain("magpie", "sk-old"));
        merge_draft(&mut l, &draft("magpie", "http://new:1", None)).unwrap();
        assert_eq!(l.providers[0].api_key.as_deref(), Some("sk-old"));
        assert_eq!(l.providers[0].base_url.as_deref(), Some("http://new:1"));
    }

    #[test]
    fn 草稿留空_不动已存的_secret_引用() {
        // ⚠️ 这条是「分家」之后最要紧的一条：设置页只写明文，
        //    但**读**要认旧引用。留空保存不能把老引用抹掉。
        let mut l = list_with(via_secret("magpie", "magpie-key"));
        merge_draft(&mut l, &draft("magpie", "http://127.0.0.1:3425", None)).unwrap();
        assert_eq!(l.providers[0].api_key_secret.as_deref(), Some("magpie-key"));
        assert!(l.providers[0].api_key.is_none());
    }

    #[test]
    fn 草稿填空串_把两个_key_字段都清掉() {
        let mut l = list_with(plain("magpie", "sk-old"));
        merge_draft(
            &mut l,
            &draft("magpie", "http://127.0.0.1:3425", Some("   ")),
        )
        .unwrap();
        assert!(l.providers[0].api_key.is_none());
        assert!(l.providers[0].api_key_secret.is_none());
    }

    #[test]
    fn 草稿填新_key_写明文_并清掉_secret_引用() {
        // 两个都填 `validate` 会报错（#630 的「二选一」），
        // 所以换 key 时必须把引用**一起**清掉，不然这次保存直接失败。
        let mut l = list_with(via_secret("magpie", "magpie-key"));
        merge_draft(
            &mut l,
            &draft("magpie", "http://127.0.0.1:3425", Some("sk-new")),
        )
        .unwrap();
        assert_eq!(l.providers[0].api_key.as_deref(), Some("sk-new"));
        assert!(l.providers[0].api_key_secret.is_none());
    }

    #[test]
    fn 新的一条_走_new_分支_不碰别条() {
        let mut l = list_with(plain("a", "sk-a"));
        merge_draft(&mut l, &draft("b", "http://b:1", Some("sk-b"))).unwrap();
        assert_eq!(l.providers.len(), 2);
        assert_eq!(l.providers[0].id, "a");
        assert_eq!(l.providers[1].id, "b");
        assert_eq!(l.providers[1].kind, ProviderKind::Custom);
    }

    #[test]
    fn base_url_两边空白被削掉() {
        let mut l = ProviderList::default();
        merge_draft(&mut l, &draft("x", "  http://x:1  ", Some("k"))).unwrap();
        assert_eq!(l.providers[0].base_url.as_deref(), Some("http://x:1"));
    }

    // ── 视图：key 不出去 ──────────────────────────────────────────

    #[test]
    fn 视图里没有_key_只有状态() {
        let l = list_with(plain("magpie", "sk-super-secret"));
        let v = view_of(&l);
        let s = serde_json::to_string(&v).unwrap();
        assert!(!s.contains("sk-super-secret"), "⚠️ key 漏进视图了：{s}");
        assert_eq!(v.providers[0].key_state, KeyState::Plain);
    }

    #[test]
    fn 视图里_secret_只给文件名() {
        let l = list_with(via_secret("magpie", "magpie-key"));
        let v = view_of(&l);
        assert_eq!(v.providers[0].key_state, KeyState::Secret);
        assert_eq!(v.providers[0].secret_name.as_deref(), Some("magpie-key"));
    }

    #[test]
    fn 平台那条不出现在视图里() {
        // 煊 2026-11-20：「平台 dgc 的就不用显示上去了，那个是内置的隐藏的」
        let l = ProviderList {
            providers: vec![
                ProviderEntry {
                    id: DGC_PROVIDER_ID.into(),
                    display_name: Some("Legion 云端".into()),
                    kind: ProviderKind::Dgc,
                    base_url: None,
                    api_key: None,
                    api_key_secret: None,
                    models: None,
                },
                plain("magpie", "k"),
            ],
            unknown: Default::default(),
        };
        let v = view_of(&l);
        assert_eq!(v.providers.len(), 1, "dgc 不该露出来");
        assert_eq!(v.providers[0].id, "magpie");
    }

    #[test]
    fn 没配_key_是_none_不是_secret() {
        let mut e = plain("magpie", "k");
        e.api_key = None;
        e.api_key_secret = Some("   ".into()); // 全空白 = 没填
        let v = view_of(&list_with(e));
        assert_eq!(v.providers[0].key_state, KeyState::None);
    }

    // ── Draft 的 Debug 也必须遮蔽 ─────────────────────────────────

    #[test]
    fn 草稿的_debug_里也不能出现_key_原文() {
        let d = draft("magpie", "http://x:1", Some("sk-super-secret"));
        let s = format!("{d:?}");
        assert!(!s.contains("sk-super-secret"), "key 从 Debug 漏了：{s}");
        assert!(s.contains("magpie"));
    }

    // ── ⭐ 线格式：JSON 键必须是 camelCase ──────────────────────────
    //
    // **真机翻车过（2026-11-20，煊打 Windows 包第一眼）**：前端读的是 JSON 键
    // （`r.baseUrl` / `draft.displayName`），不是 Rust 字段名。而 serde 对
    // `Option<T>` 字段**缺失时不报错、给 `None`** —— 于是少写一行
    // `rename_all = "camelCase"` 的后果不是报错，是**字段被静默丢掉**：
    // 用户明明填了地址，保存却说「必须写 base_url」。
    //
    // 快通道（Chromium + mock）永远发现不了这一类错 —— mock 天生就是
    // camelCase，两边一致地「对」。所以守这条线的必须是**线格式测试**，
    // 不是界面测试（同 `audit_cmds::dto_serializes_to_camel_case` 的判据）。

    #[test]
    fn 行对象的_json_键是_camel_case() {
        let mut e = plain("magpie", "sk-1");
        e.display_name = Some("本地网关".into());
        let json = serde_json::to_string(&view_of(&list_with(e))).unwrap();
        for k in [
            "\"displayName\"",
            "\"baseUrl\"",
            "\"keyState\"",
            "\"secretName\"",
        ] {
            assert!(json.contains(k), "前端读 {k} —— 线上必须有：{json}");
        }
        for k in ["\"display_name\"", "\"base_url\"", "\"key_state\""] {
            assert!(!json.contains(k), "漏了 snake_case {k}：{json}");
        }
    }

    #[test]
    fn 草稿从_camel_case的_json_读得回来() {
        // ⚠️ 这个形状就是前端 `currentDraft()` 发出来的那个，别按 Rust 习惯改。
        let json = r#"{"id":"magpie2","displayName":"公司网关","baseUrl":"http://10.0.0.2:3425","apiKey":"sk-abc"}"#;
        let d: ProviderDraft = serde_json::from_str(json).unwrap();
        assert_eq!(d.id, "magpie2");
        assert_eq!(d.display_name.as_deref(), Some("公司网关"));
        assert_eq!(d.base_url.as_deref(), Some("http://10.0.0.2:3425"));
        assert_eq!(
            d.api_key.as_deref(),
            Some("sk-abc"),
            "⭐ key 被静默丢了 —— 真机上就是「填了说没填」，而且存下去还没有 key"
        );
    }

    #[test]
    fn 草稿里没有_apikey_等于不改() {
        // 编辑态「没碰过 key」⇒ 前端发 `undefined` ⇒ JSON 里没这个键
        let d: ProviderDraft =
            serde_json::from_str(r#"{"id":"m","displayName":null,"baseUrl":null}"#).unwrap();
        assert_eq!(
            d.api_key, None,
            "缺 apikey 必须是 None（不改），不能是 Some 空串"
        );
    }

    #[test]
    fn 测试结果的_json_键是_camel_case() {
        let json = serde_json::to_string(&TestOutcome {
            model_count: 12,
            sample: vec!["deepseek-flash".into()],
            note: None,
        })
        .unwrap();
        assert!(json.contains("\"modelCount\""), "前端读 modelCount：{json}");
        assert!(!json.contains("model_count"), "漏了 snake_case：{json}");
    }

    // ══════════════════════════════════════════════════════
    //  ⭐⭐ #890：源码闸门 —— 「保存后到底有没有重拉」只能这样守
    // ══════════════════════════════════════════════════════
    //
    // 这两条（`save_provider` / `delete_provider` 到底接没接重拉）**没法用
    // 行为测试守**：它们需要真的 `AppHandle`（Tauri 运行时），而单测里没有。
    // 但它们恰恰是 #890 的全部内容 —— 少了那一行，前面所有测试照样绿。
    //
    // ⇒ 扫自己的源码。⚠️ 必须先剥注释：这个文件里到处是「为什么要重拉」的
    //    说明文字，不剥的话**注释本身就能把断言喂绿**。
    //
    // ⚠️ 只扫 `#[cfg(test)]` 之前那段（生产代码）。测试模块里本来就有
    //    `spawn_catalog_refresh` 这些字符串，一起扫等于自欺。

    /// 剥掉 `//` 行注释和 `/* */` 块注释（字符串字面量里的不算）。
    ///
    /// 保留换行、字节位置长度不变 —— 用空格替换，这样后续 `find` 的位置
    /// 仍然对得上原文。
    fn strip_comments(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut it = src.chars().peekable();
        let (mut in_str, mut in_block, mut in_line) = (false, false, false);
        while let Some(c) = it.next() {
            if in_line {
                if c == '\n' {
                    in_line = false;
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                continue;
            }
            if in_block {
                if c == '*' && it.peek() == Some(&'/') {
                    it.next();
                    in_block = false;
                    out.push_str("  ");
                } else if c == '\n' {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                continue;
            }
            if in_str {
                out.push(c);
                if c == '\\' {
                    if let Some(n) = it.next() {
                        out.push(n);
                    }
                } else if c == '"' {
                    in_str = false;
                }
                continue;
            }
            match c {
                '"' => {
                    in_str = true;
                    out.push(c);
                }
                '/' if it.peek() == Some(&'/') => {
                    it.next();
                    in_line = true;
                    out.push_str("  ");
                }
                '/' if it.peek() == Some(&'*') => {
                    it.next();
                    in_block = true;
                    out.push_str("  ");
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// 要被扫的源文件（`include_str!` 要编译期字面量，所以列成这样）。
    const SRC_PROVIDERS: &str = include_str!("providers_cmds.rs");
    const SRC_MODEL: &str = include_str!("model_cmds.rs");
    /// ⚠️ `main.rs` 只为了扫一条装配（#902 的手工模型清单）—— 它是唯一
    /// 把 `ProviderEntry` 变成 `ProviderSource` 的生产路径。
    ///
    /// ⚠️⚠️ **`main.rs` 里所有 `#[cfg(test)]` 必须排在生产代码之后**（#1287 踩过）。
    ///
    /// `prod_src` 是在**第一个** `#[cfg(test)]` 处截断的。往 main.rs 中间随手
    /// 插一个内联测试模块，`resolve_provider_sources` 就被当成“测试代码”切掉，
    /// 本文件的闸门随即报「生产代码里找不到 `fn resolve_provider_sources`」——
    /// 那句话听起来像是函数被改名了，真相却是一个跟它毫无关系的测试模块。
    ///
    /// 判据：要么把测试模块放到文件末尾，要么把 `prod_src` 改成能剥掉测试模块
    /// 的解析器（后者动静太大，没做）。
    const SRC_MAIN: &str = include_str!("main.rs");

    /// 某份源码的生产代码那一段（`#[cfg(test)]` 之前，已剥注释）。
    fn prod_src(all: &str) -> String {
        let cut = all.find("#[cfg(test)]").unwrap_or(all.len());
        strip_comments(&all[..cut])
    }

    /// 切出 `fn <name>` 的函数体（花括号配对）。
    fn fn_body(code: &str, name: &str) -> String {
        let pat = format!("fn {name}");
        let at = code
            .find(&pat)
            .unwrap_or_else(|| panic!("生产代码里找不到 `{pat}`"));
        let open = at + code[at..].find('{').expect("函数没有函数体");
        let mut depth = 0i32;
        for (i, ch) in code[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return code[open..=open + i].to_string();
                    }
                }
                _ => {}
            }
        }
        panic!("`{pat}` 的花括号没闭合");
    }

    /// ⭐⭐ **装配必须把「手工模型清单」传下去**（#902）。
    ///
    /// # 为什么这里是源码闸门而不是行为测试
    ///
    /// `resolve_provider_sources` 里读 `providers.toml` 那句走的是**编译期常量**
    /// `BYOK_ENABLED` —— 默认 feature 下怎么写都读不到 custom provider
    /// （#909 已把这个可测性缺陷记在 PR 里）。于是行为测试覆盖不到这一步，
    /// 只能守源码。
    ///
    /// # 漏了它的现象
    ///
    /// 用户在设置里填了模型清单 → 保存成功 → `providers.toml` 里也对 →
    /// **菜单里一个模型都没有**。因为装配时把它丢了，`fetch_all` 不知道
    /// 该用清单，只好去拉 `/models`（而那个上游根本没有）。
    #[test]
    fn 闸门_装配必须把手工模型清单传下去() {
        let code = prod_src(SRC_MAIN);
        let body = fn_body(&code, "resolve_provider_sources");
        // ⚠️⚠️ 判据必须盯**值从哪来**，不能只盯字段名。
        //
        // 第一版写的是 `body.contains("manual_models")` —— 负向注入
        // （把它改成 `manual_models: Vec::new()`）照样**全绿**：
        // 字段名还在，只是值不再来自 `p.models`。那是个空闸门。
        let flat: String = body.split_whitespace().collect();
        assert!(
            flat.contains("manual_models:p.models"),
            "resolve_provider_sources 没把 `p.models` 传下去 —— \
             用户填了也白填，菜单里还是空的（#902）"
        );
    }

    /// ⭐⭐ **保存一条 provider 之后必须触发重拉**（#890 的主判据）。
    ///
    /// 漏了这一行的现象：保存成功、测试连接能列出模型、菜单里一条都没有，
    /// 除非重启。而且**没有任何报错**。
    #[test]
    fn 闸门_save_provider_必须触发重拉() {
        let code = prod_src(SRC_PROVIDERS);
        let body = fn_body(&code, "save_provider");
        assert!(
            body.contains("spawn_catalog_refresh"),
            "save_provider 没接重拉 —— 加完供应商必须重启才看得到模型（#890）"
        );
    }

    /// ⭐ 删一条 provider 之后**既要剔缓存、也要重拉**。
    ///
    /// 只重拉不行：重拉失败（离线 / 剩下的全挂）时缓存不更新，
    /// 已删 provider 的模型会一直留着，用户能选到一个发不出去的模型。
    #[test]
    fn 闸门_delete_provider_必须剔缓存并重拉() {
        let code = prod_src(SRC_PROVIDERS);
        let body = fn_body(&code, "delete_provider");
        assert!(
            body.contains("remove_provider"),
            "delete_provider 没剔缓存 —— 删掉的供应商的模型会留在菜单里（#890 判据 3）"
        );
        assert!(
            body.contains("spawn_catalog_refresh"),
            "delete_provider 没接重拉（#890 判据 3）"
        );
    }

    /// ⭐ **离线分支**：剔缓存成功、重拉失败时也得发事件。
    ///
    /// 否则：磁盘里已经没有这条了，前端菜单还在显示它的模型 ——
    /// 用户选一个发出去 404/502，原因指向一个早就删掉的供应商。
    #[test]
    fn 闸门_delete_provider_必须把剔缓存的结果传给重拉() {
        let code = prod_src(SRC_PROVIDERS);
        let body = fn_body(&code, "delete_provider");
        assert!(
            !body.contains("spawn_catalog_refresh(app, root, false)"),
            "delete_provider 把 cache_changed 写死了 false —— 离线删除后界面会停在旧状态"
        );
        assert!(
            body.contains("spawn_catalog_refresh(app, root, cache_changed)"),
            "delete_provider 没把「缓存已经变了」传给重拉（#890 判据 3 的离线分支）"
        );
    }

    /// `should_emit_models_changed` 的真值表。
    ///
    /// 四格里只有一格是「不发」：两个理由都不成立。
    /// 那一格是**顺序判据**的实体 —— 发了就是「事件发了界面没变还不报错」。
    #[test]
    fn 发不发事件的真值表() {
        assert!(
            !should_emit_models_changed(false, false),
            "磁盘没变 —— 不许发"
        );
        assert!(
            should_emit_models_changed(true, false),
            "重拉落盘了 —— 必须发"
        );
        assert!(
            should_emit_models_changed(false, true),
            "重拉失败但调用方已改过缓存 —— 必须发（判据 3 离线分支）"
        );
        assert!(
            should_emit_models_changed(true, true),
            "两个都真 —— 只发一次"
        );
    }

    /// ⭐⭐⭐ **顺序判据**：落盘必须发生在 emit **之前**。
    ///
    /// 反了的后果是**最坏的那种**：事件发了 → 前端 `modelsStore.load()` 去读缓存
    /// → 读到的是**旧的** → 界面没变、而且不报错。看起来什么都做了。
    ///
    /// 这条是 issue #890 原文点名的「防顺序反了的唯一手段」。
    #[test]
    fn 闸门_必须先落盘再发事件() {
        let code = prod_src(SRC_PROVIDERS);
        let body = fn_body(&code, "spawn_catalog_refresh");

        let fetch = body
            .find("fetch_and_store")
            .expect("spawn_catalog_refresh 里没有 fetch_and_store");
        let emit = body
            .find("emit_domain_changed")
            .expect("spawn_catalog_refresh 里没有 emit_domain_changed");

        assert!(
            fetch < emit,
            "emit 在落盘之前！前端会读到旧缓存：发了事件、界面没变、还不报错"
        );
    }

    /// ⭐⭐ **`byok_choices` 必须把 `force` 透传下去**。
    ///
    /// # 为什么需要这条（真实的漏洞）
    ///
    /// 行为测试测的是 `byok_choices_with`（sources 注入版，不依赖 `byok` feature）。
    /// 但生产入口是 `byok_choices` —— 它负责「把 force 接过来 + 把 sources 算出来」。
    /// 那层连线**没有任何行为测试覆盖**：把 `force` 写成 `false` 传下去，
    /// 所有行为测试照样绿，而线上那个「刷新」又变回假按钮。
    ///
    /// 这是我自己做负向注入时抓到的 —— 注入后一条都没红。
    #[test]
    fn 闸门_byok_choices_必须把_force_传下去() {
        let code = prod_src(SRC_MODEL);
        let body = fn_body(&code, "byok_choices(");
        assert!(
            body.contains("byok_choices_with(data_root, force"),
            "byok_choices 没把 force 透传 —— 菜单里的「刷新」对 BYOK 又是假按钮（#890）"
        );
    }

    // ── 全链路：issue #890 的**主判据** ────────────────────────────────
    //
    // 「配一条 provider → 保存 → 菜单里出现它的模型」这条链有四个环节：
    //
    //   ① providers.toml 里有一条 custom provider        ← 本测试覆盖
    //   ② `resolve_provider_sources` 把它读成 ProviderSource  ← 本测试覆盖（生产代码）
    //   ③ `fetch_and_store` 真发 HTTP 拉到模型并落盘      ← 本测试覆盖（生产代码）
    //   ④ `emit_domain_changed` → 前端重读                ← **覆盖不了**（要 AppHandle）
    //
    // 这条把 ①→③ 串起来，用的**全是生产代码**，只跳过 ④。
    // PR 里说「端到端没验」指的就是 ④ 那一跳；缺口从「整条链」缩到「一次事件通知」。
    //
    // ⚠️ **必须跑在 `--features byok` 下**：`resolve_provider_sources` 走
    //    `providers::load`，而它用的是**编译期** `BYOK_ENABLED`。默认闸门不带
    //    这个 feature ⇒ 这条会被 skip（编译期常量是 false，写进去的 providers.toml
    //    根本不会被读）。所以它守的是「开了 BYOK 的包里，这条链通不通」。
    #[cfg(feature = "byok")]
    mod 全链路带feature {
        use super::*;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        /// 起一个只回一次 `/models` 的假网关（真 TCP、真 HTTP）。
        fn serve_models(body: &'static str) -> u16 {
            let l = TcpListener::bind("127.0.0.1:0").expect("绑端口");
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for stream in l.incoming() {
                    let Ok(mut s) = stream else { break };
                    let mut buf = [0u8; 4096];
                    let _ = s.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes());
                }
            });
            port
        }

        #[test]
        fn 全链路_含生产装配_配了一条_provider_保存后菜单里就有它的模型() {
            let dir = tempfile::tempdir().expect("临时目录");
            let root = dir.path();
            let port = serve_models(
                r#"{"object":"list","data":[{"id":"deepseek-chat"},{"id":"deepseek-reasoner"}]}"#,
            );

            // ① 用户配了一条 —— 走生产的写盘路径
            let entry = ProviderEntry {
                id: "deepseek-official".into(),
                display_name: None,
                kind: ProviderKind::Custom,
                base_url: Some(format!("http://127.0.0.1:{port}/v1")),
                api_key: Some("sk-test-not-a-real-key".into()),
                api_key_secret: None,
                models: None,
            };
            legion_core::providers::save_with(root, &list_with(entry), true)
                .expect("写 providers.toml");

            // ② 生产装配真的把它读出来了
            //
            // ⚠️ 别断言 `sources.len() == 1`：dgc 那条在「已登录」的机器上会多出来。
            //    断言「有它」而不是「只有它」—— 断多了会让这条测试在别人机器上假红。
            let sources = crate::resolve_provider_sources(root);
            assert!(
                sources.iter().any(|s| s.id == "deepseek-official"),
                "providers.toml 里那条没被读成 source：{sources:?}"
            );

            // ③ 真发 HTTP、真落盘
            let out = legion_core::model_catalog::fetch_and_store(
                root,
                &sources,
                std::time::Duration::from_secs(5),
            );
            assert!(
                !out.failures.iter().any(|(id, _)| id == "deepseek-official"),
                "自己这条拉失败了：{:?}",
                out.failures
            );
            assert!(
                out.stored,
                "没落盘：skipped={:?} failures={:?}",
                out.skipped, out.failures
            );

            // ④ 前端读的就是这份缓存 ⇒ 菜单里会出现这两条
            let cache = legion_core::model_catalog::load_cache(root)
                .expect("读缓存不该报错")
                .expect("缓存该存在");
            for want in ["deepseek-chat", "deepseek-reasoner"] {
                assert!(
                    cache
                        .models
                        .iter()
                        .any(|m| m.provider_id == "deepseek-official" && m.model_id == want),
                    "菜单里没有 {want}：{:?}",
                    cache
                        .models
                        .iter()
                        .map(|m| (m.provider_id.as_str(), m.model_id.as_str()))
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    // ── 全链路（CI 版本，不依赖 feature）────────────────────────────────
    //
    // 上面 `全链路带feature` 那条测的是 `resolve_provider_sources`（生产装配层），
    // 但它 `#[cfg(feature = "byok")]`，而 **CI 的 `cargo test --workspace`
    // 不带这个 feature**（只有 clippy 的 `--all-features` 会编译它，但 clippy 不运行）。
    //
    // ⇒ 那条在 CI 上等于空壳。这条补上 CI 真跑的那一半：
    //
    //   providers::save_with(root, list, true)   ← 生产写盘路径
    //   providers::load_with(root, true)         ← 生产读盘路径（显式开开关）
    //   fetch_and_store(root, &sources, …)       ← 生产代码，真 HTTP 打到本地假网关
    //   load_cache(root)                         ← 前端读的就是这份
    //
    // 跳过的是 `resolve_provider_sources` 里「读 providers.toml」那一句 ——
    // 它用的是**编译期常量** `BYOK_ENABLED`，所以在默认 feature 下
    // 无论怎么写都读不到 custom provider（那是可测性缺陷，不是本单能改的）。
    //
    // ⚠️ 也就是说：`resolve_provider_sources` 的装配逻辑（含 #646 的
    //    `with_platform_entries` 那条）**在 CI 上没有测试**。这条缺口写在 PR 里。
    #[test]
    fn 全链路_配了_provider_保存后缓存里就有它的模型_ci可跑() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let l = TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let body = r#"{"object":"list","data":[{"id":"deepseek-chat"},{"id":"deepseek-reasoner"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();

        // ① 用户配了一条（生产写盘路径）
        let entry = ProviderEntry {
            id: "deepseek-official".into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some(format!("http://127.0.0.1:{port}/v1")),
            api_key: Some("sk-test-not-a-real-key".into()),
            api_key_secret: None,
            models: None,
        };
        legion_core::providers::save_with(root, &list_with(entry), true)
            .expect("写 providers.toml");

        // ② 生产读盘路径把它读回来（**显式**开开关 —— 生产用编译期常量）
        let list = legion_core::providers::load_with(root, true)
            .expect("读 providers.toml 不该报错")
            .expect("该读到（不是「没配过」）");
        let sources: Vec<_> = list
            .providers
            .iter()
            .filter(|p| p.kind == ProviderKind::Custom)
            .filter_map(|p| {
                Some(legion_core::model_catalog::ProviderSource {
                    id: p.id.clone(),
                    base_url: p.base_url.clone()?,
                    api_key: p.resolve_api_key(&root.join("secrets")).ok().flatten()?,
                    // ⚠️ 这里必须跟生产装配（`main.rs::resolve_provider_sources`）**一致**，
                    //    否则这条全链路测试测的就不是真那条路了（#902）。
                    manual_models: p.models.clone().unwrap_or_default(),
                })
            })
            .collect();
        assert_eq!(sources.len(), 1, "该只装配出我们刚写的那一条：{sources:?}");

        // ③ 真 HTTP、真落盘
        let out = legion_core::model_catalog::fetch_and_store(
            root,
            &sources,
            std::time::Duration::from_secs(5),
        );
        assert!(
            !out.failures.iter().any(|(id, _)| id == "deepseek-official"),
            "自己这条拉失败了：{:?}",
            out.failures
        );
        assert!(
            out.stored,
            "没落盘：skipped={:?} failures={:?}",
            out.skipped, out.failures
        );

        // ④ 前端读的就是这份 ⇒ 菜单里会出现这两条
        let cache = legion_core::model_catalog::load_cache(root)
            .expect("读缓存不该报错")
            .expect("缓存该存在");
        for want in ["deepseek-chat", "deepseek-reasoner"] {
            assert!(
                cache
                    .models
                    .iter()
                    .any(|m| m.provider_id == "deepseek-official" && m.model_id == want),
                "菜单里没有 {want}：{:?}",
                cache
                    .models
                    .iter()
                    .map(|m| (m.provider_id.as_str(), m.model_id.as_str()))
                    .collect::<Vec<_>>()
            );
        }
    }

    // ── #902：手工模型清单 ─────────────────────────────────────────
    //
    // 火山方舟 Agent Plan 那类上游**数据面没有 `/models`** —— 光修
    // base_url 路径（不再补 /v1）它仍然是「配得上、选不到模型」。
    // 这一组守的是「用户能自己填清单，且填了就不再猜」。

    #[test]
    fn 草稿的模型清单_写进条目() {
        let mut list = ProviderList::default();
        let mut d = draft(
            "ark",
            "https://ark.cn-beijing.volces.com/api/plan/v3",
            Some("sk-x"),
        );
        d.models = Some(vec![
            "ark-code-latest".into(),
            "  ".into(),
            " glm-5.3 ".into(),
        ]);
        merge_draft(&mut list, &d).expect("该合并成功");

        let got = list
            .providers
            .iter()
            .find(|p| p.id == "ark")
            .expect("该有一条");
        assert_eq!(
            got.models.as_deref().map(|v| v.to_vec()),
            Some(vec!["ark-code-latest".to_string(), "glm-5.3".to_string()]),
            "trim 之后、空白项要丢掉"
        );
    }

    /// 清空清单 ⇒ `None`（回到自动拉），不留一个空 `Vec`。
    #[test]
    fn 草稿清单为空_条目里是_none() {
        let mut list = ProviderList::default();
        let mut d = draft("ark", "https://x.example.com", Some("sk-x"));
        d.models = Some(vec![]);
        merge_draft(&mut list, &d).expect("该合并成功");
        assert!(list.providers[0].models.is_none());

        // 再存一次，这次填清单
        let mut d2 = draft("ark", "https://x.example.com", Some("sk-x"));
        d2.models = Some(vec!["m1".into()]);
        merge_draft(&mut list, &d2).expect("该合并成功");
        assert_eq!(
            list.providers[0].models.as_deref(),
            Some(["m1".to_string()].as_slice())
        );

        // 清空 —— 必须真的回到 None（不是留一个空数组）
        let mut d3 = draft("ark", "https://x.example.com", Some("sk-x"));
        d3.models = Some(vec!["".into(), "   ".into()]);
        merge_draft(&mut list, &d3).expect("该合并成功");
        assert!(
            list.providers[0].models.is_none(),
            "空白项滤完就是空的 ⇒ 该是 None"
        );
    }

    /// ⭐ 填了清单 ⇒ `test_provider` **一次网络都不碰**。
    ///
    /// ⚠️ 地址用 `.invalid` 顶级域 —— 它**保证解析不了**（RFC 2606）。
    /// 只要它真去探测，这条就会报错/超时；而判据正是「根本没探测」。
    #[test]
    fn 手工清单的_测试连接_不碰网络() {
        let out = test_provider(ProviderDraft {
            id: "ark".into(),
            display_name: None,
            base_url: Some("https://ark.example.invalid/api/plan/v3".into()),
            api_key: Some("sk-x".into()),
            models: Some(vec!["ark-code-latest".into(), "  ".into()]),
        })
        .expect("手工清单不该碰网络 —— 它连 DNS 都不该查");

        assert_eq!(out.model_count, 1, "空白项该被丢掉");
        assert_eq!(out.sample, vec!["ark-code-latest".to_string()]);
        let note = out.note.expect("必须说明「这一档没验网络」");
        assert!(note.contains("没有探测"), "实际：{note}");
    }

    /// ⭐⭐ 全链路（CI 真会跑）：**保存手工清单 ⇒ 菜单里就有它，且不发请求**。
    ///
    /// 跟 `全链路_..._ci可跑` 那条同一条装配路径，只是把「拉 `/models`」
    /// 换成「用用户自己写的清单」。死端口证明**没发请求**。
    ///
    /// 没有这条，火山那类上游就是「保存成功、菜单空着」——
    /// 而这单的全部意义就是让它能选到模型。
    #[test]
    fn 全链路_手工清单_保存后缓存里就有它_ci可跑() {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();

        // ① 用户配了一条**数据面没有 /models** 的上游（死端口，连不上）
        let entry = ProviderEntry {
            id: "ark".into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:1/api/plan/v3".into()),
            api_key: Some("sk-test-not-a-real-key".into()),
            api_key_secret: None,
            models: Some(vec!["ark-code-latest".into(), "doubao-seed-2.1-pro".into()]),
        };
        legion_core::providers::save_with(root, &list_with(entry), true)
            .expect("写 providers.toml");

        // ② 生产读盘路径读回来
        let list = legion_core::providers::load_with(root, true)
            .expect("读 providers.toml 不该报错")
            .expect("该读到");
        let sources: Vec<_> = list
            .providers
            .iter()
            .filter(|p| p.kind == ProviderKind::Custom)
            .filter_map(|p| {
                Some(legion_core::model_catalog::ProviderSource {
                    id: p.id.clone(),
                    base_url: p.base_url.clone()?,
                    api_key: p.resolve_api_key(&root.join("secrets")).ok().flatten()?,
                    manual_models: p.models.clone().unwrap_or_default(),
                })
            })
            .collect();
        assert_eq!(sources.len(), 1, "该只装配出刚写的那条：{sources:?}");

        // ③ 拉 + 落盘：**不该有任何失败**（127.0.0.1:1 上没人听，
        //    真去连就是连接被拒 ⇒ failures 非空）
        let out = legion_core::model_catalog::fetch_and_store(
            root,
            &sources,
            std::time::Duration::from_millis(200),
        );
        assert!(
            out.failures.is_empty(),
            "手工清单不该发请求（死端口被碰过说明真去连了）：{:?}",
            out.failures
        );
        assert!(out.stored, "该落盘：{out:?}");

        // ④ 前端读的就是这份缓存
        let cache = legion_core::model_catalog::load_cache(root)
            .expect("读缓存")
            .expect("该有缓存");
        for want in ["ark-code-latest", "doubao-seed-2.1-pro"] {
            assert!(
                cache
                    .models
                    .iter()
                    .any(|m| m.provider_id == "ark" && m.model_id == want),
                "菜单里没有 {want}：{:?}",
                cache
                    .models
                    .iter()
                    .map(|m| (m.provider_id.as_str(), m.model_id.as_str()))
                    .collect::<Vec<_>>()
            );
        }
    }
}
