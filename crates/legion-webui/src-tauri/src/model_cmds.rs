//! ⭐ **模型选择的 IPC**（#612）—— 聊天输入框那两个选择器要的两条命令。
//!
//! | 命令 | 干什么 |
//! |---|---|
//! | [`list_models`] | 平台现在卖哪些模型（带 `context` / `vision` / `default` 标记）|
//! | [`set_agent_model`] | 把某个 agent 改成用哪个模型 + 什么思考强度 |
//!
//! ## ⚠️ 它跟 `model_refresh` 的分工
//!
//! | 模块 | 管什么 |
//! |---|---|
//! | `model_refresh` | **平台默认**（`available-models` 的 `default_model` → 路由表）|
//! | 本文件 | **单个 agent 的选择**（`legion.toml` → 路由表）|
//!
//! 两条路都落到同一张 `RouteTable`，所以「谁决定这个 agent 用哪个模型」只有一处答案。
//!
//! ## ⚠️⚠️ 为什么改完必须重载路由表
//!
//! 路由表是**内存**里的（每请求现查），而 `set_agent_model` 写的是**磁盘**。
//! 中间没人搬这一下的话，现象是：
//!
//! ```text
//! 用户在输入框选了新模型 → IPC 返回 ok → 下一轮发消息 → 还是旧模型
//! ```
//!
//! 而且**不报错**。这正是 #548 要解决的问题（「改完要重启」），
//! 不能在 IPC 这一层把它重新引回来。

use legion_core::fs_profile_store::FsProfileStore;
use legion_core::local_server::model_routes::ModelEffort;
use legion_core::model_catalog::{AvailableModel, AvailableModels};
use legion_core::paths::Roots;
use legion_core::ports::ProfileStore;
use serde::Serialize;

/// `list_models` 的一条 —— **给前端的形状**。
///
/// ## ⚠️ 为什么不直接返回 `AvailableModel`
///
/// 那个结构里有 `channel` / `group` / `is_default` —— 后端排障用的，界面不一定要。
/// 但更重要的原因是：**契约要能独立演进**。直接在 core 的类型上加 `#[serde]`
/// 就让「界面的形状」跟「dgc 的响应形状」绑死了，dgc 改一个字段前端就跟着抖。
///
/// ⇒ 多这一层转换，两边各自演进。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /// 模型 id —— **直接作为 `model` 传给 LLM 网关**，不做任何映射。
    ///
    /// ⚠️ 前端**不要**把它显示名化再传回来。`model` 和 `display` 是两个东西，
    /// 拿显示名当 model 参数会 400（#612 实测过）。
    pub model: String,
    /// 展示名。服务端保证非空，但我们仍然兜底成 `model`（**不编名字**）。
    pub display: String,
    /// 上下文窗口。**0 = 未知**（不是「零上下文」）。
    pub context: u64,
    /// 能否看图。
    ///
    /// ⚠️ `null` = **未知**，`false` = 不能。**前端要区分这两个**：
    /// 把未知当 `false` 会让能看图的模型被置灰；把未知当 `true` 会让用户
    /// 传图撞 `[Unsupported Image]`。
    pub vision: Option<bool>,
    /// 服务端标的默认（UI 打标用）。
    ///
    /// ⚠️ 判断「当前是哪个默认」请用响应里的 `defaultModel`，**不要遍历这个**。
    pub is_default: bool,
}

/// `list_models` 的返回。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoices {
    /// 可选模型（**顺序 = 服务端给的顺序**，前端不要重排 —— 那是商品排序）。
    pub models: Vec<ModelOption>,
    /// 平台默认模型。`null` = **还不知道**（没登录 / 拉不到）。
    ///
    /// ⚠️ 前端别用 `models[0]` 兜底 —— 那是把「服务端没说」变成「我们替它选」。
    pub default_model: Option<String>,
    /// 一个在售模型都没有。
    ///
    /// ⚠️ **不是错误**（#612）—— 是「还没配货」的正常状态。
    /// 界面提示「暂无可选模型」，别显示成网络故障。
    pub empty: bool,
    /// 清单拉不到的原因（`null` = 拉到了）。
    ///
    /// ⚠️ 有这个就该显示出来 —— 否则用户看到空下拉框会以为是我们坏了。
    pub unavailable_reason: Option<String>,
    /// ⭐ 这份清单是**什么时候拉的**（epoch 秒）；`null` = 刚刚拉的（就是这次请求的结果）。
    ///
    /// ## ⚠️ 为什么必须让界面知道
    ///
    /// 清单现在走缓存（`list_models` 不强制刷时读 `available-models.json`）。
    /// 如果界面不显示时间，用户会对着**一份三天前的清单**以为是实时的，
    /// 选了一个服务端已经下架的模型，然后收到一个看不懂的 404
    /// （同 `model_catalog` 模块头那条判据：**过期不删，但必须标出来**）。
    pub cached_at: Option<u64>,
    /// ⭐ 这份缓存**可能过时了**（超过 TTL）。
    ///
    /// ## ⚠️ 为什么是 Rust 算、不是前端算
    ///
    /// TTL 是 Rust 的常量（`model_refresh::TTL_SECS`）。前端再写一个同样的数字
    /// = 同一份判据两处维护，迟早漂（一处改了另一处不知道）。
    ///
    /// ## ⚠️ 它只影响**展示**，不影响能不能用
    ///
    /// 过期的清单比「什么都没有」有用得多（离线场景的唯一来源）——
    /// 但**必须标出来**：服务端下架了模型而客户端还在用，
    /// 现象是「用户选了一个不存在的模型，报一个看不懂的 404」。
    pub stale: bool,
}

/// ⭐ 平台现在卖哪些模型。
///
/// # ⚠️ 什么时候会「空」
///
/// | 情况 | `models` | `unavailableReason` |
/// |---|---|---|
/// | 正常 | 有 | `null` |
/// | 没登录 | 空 | 有（说清要登录）|
/// | 登录了但 dgc 挂了 | 空 | 有（说清是网络/服务问题）|
/// | 登录了、dgc 说还没配货 | 空且 `empty: true` | `null`（**这不是错误**）|
///
/// # ⚠️⚠️ 它现在**默认不打网络**（2026-11-17 改）
///
/// 以前每次调用都实打实拉一轮（15s 超时）。后果是两条：
///
/// 1. 用户点开模型菜单要**干等一轮网络**
/// 2. 登录后 Rust 已经把清单拉好、默认模型也填了，**前端却还得再拉一遍**
///
/// ⇒ 现在先读 `model_refresh` 那份落盘缓存（`available-models.json`）。
/// `force: true` 才强制重新拉（用户的「刷新」按钮、或缓存确实没有时）。
///
/// # 参数
///
/// - `force` —— `true` = 忽略缓存重新拉。省略 = `false`。
#[tauri::command]
pub fn list_models(force: Option<bool>) -> ModelChoices {
    use legion_ides::dgc_account::DgcAccount;

    let force = force.unwrap_or(false);
    let empty = ModelChoices {
        models: Vec::new(),
        default_model: None,
        empty: false,
        unavailable_reason: Some("还没拉过模型清单".to_string()),
        cached_at: None,
        stale: false,
    };

    let dgc = match DgcAccount::from_env() {
        Ok(d) => d,
        // ⚠️ 这不是「用户没登录」，是**包打错了**（没 DGC_BASE_URL）。
        Err(e) => {
            return ModelChoices {
                unavailable_reason: Some(format!(
                    "这个包没配 DGC 服务地址 —— 是构建配置的问题，不是你的操作。{e}"
                )),
                ..empty
            }
        }
    };

    // ⚠️ **登录态先判，在读缓存之前**：那份缓存是「这个账户能买什么」，
    //    登出之后它不再是事实 —— 展示它等于让用户对着一个发不出去的清单做选择。
    //    （登出时 `clear_cached` 也会删，但「另一个进程登出」这种路径靠这条兜住。）
    if !dgc.is_signed_in() {
        return ModelChoices {
            unavailable_reason: Some(
                "还没登录 —— 模型清单要登录后才能拿到。登录后会自动刷新。".to_string(),
            ),
            ..empty
        };
    }

    let data_root = legion_core::Roots::detect().data().to_path_buf();

    // ── ① 不强制 ⇒ 先看缓存（**这一步不打网络**）──
    if !force {
        match crate::model_refresh::load_cached(&data_root) {
            Ok(Some(c)) => return to_choices_cached(&c),
            // 没缓存（首次安装 / 刚登出删了）⇒ 往下走，老老实实拉一次
            Ok(None) => {}
            // ⚠️ 坏缓存**不是故障**：当成没有，重新拉
            Err(e) => eprintln!("[models] ⚠️ 缓存坏了（{e}）⇒ 当成没有，重新拉一次"),
        }
    }

    // ── ② 打网络（首次 / 强制刷新 / 缓存坏了）──
    let jwt = match dgc.access_token() {
        Ok(t) => t,
        Err(e) => {
            return ModelChoices {
                unavailable_reason: Some(format!("拿登录凭据失败：{e}")),
                ..empty
            }
        }
    };

    match legion_core::model_catalog::fetch_available(
        dgc.base_url(),
        &jwt,
        std::time::Duration::from_secs(15),
    ) {
        Ok(a) => {
            // 拉到就写缓存 —— 跟 `model_refresh::refresh` 走**同一个**写入函数，
            // 免得两处各写一遍、格式迟早漂。
            if let Err(e) = crate::model_refresh::save_cached(&data_root, &a) {
                eprintln!("[models] ⚠️ 缓存写不进去（不影响本次使用）：{e}");
            }
            to_choices(&a)
        }
        Err(e) => ModelChoices {
            unavailable_reason: Some(format!("拉模型清单失败：{e}")),
            ..empty
        },
    }
}

/// `AvailableModels` → 前端形状（**只做形状转换，不改事实**）。
///
/// `cached_at = None` ⇒ 这是**这次请求刚拉的**。
fn to_choices(a: &AvailableModels) -> ModelChoices {
    ModelChoices {
        models: a.models.iter().map(model_option).collect(),
        default_model: a.default_model().map(str::to_string),
        empty: a.empty,
        unavailable_reason: None,
        cached_at: None,
        stale: false,
    }
}

/// 缓存那份 → 前端形状。**多带一个 `cached_at`**（界面要能显示「N 分钟前」）。
fn to_choices_cached(c: &crate::model_refresh::CachedAvailable) -> ModelChoices {
    let now = legion_core::model_catalog::now_secs();
    ModelChoices {
        cached_at: Some(c.fetched_at),
        stale: !c.is_fresh(now),
        ..to_choices(&c.models)
    }
}

fn model_option(m: &AvailableModel) -> ModelOption {
    ModelOption {
        model: m.model.clone(),
        // ⚠️ 跟 `AvailableModel::label()` 同一条判据：没显示名就显示 id，**不编**。
        display: m.label().to_string(),
        context: m.context_window,
        vision: m.vision,
        is_default: m.is_default,
    }
}

/// `set_agent_model` 的结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetModelResult {
    /// 真的存进去了。
    pub ok: bool,
    /// 存完之后磁盘上的真相（**不是把入参回显**）。
    ///
    /// ⚠️ 前端该用它刷新界面，别用自己刚传的那个 —— 两者不一致时
    /// （比如 trim 过、被拒过）以这个为准。
    pub applied: Option<AppliedModel>,
    /// 失败原因（`None` = 成功）。
    pub error: Option<String>,
}

/// 存档之后**实际生效**的三个值。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedModel {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub effort: Option<String>,
}

/// ⭐ **改某个 agent 用哪个模型 / provider / 思考强度**。
///
/// # 参数
///
/// - `effort` —— `"minimal"` / `"low"` / `"medium"` / `"high"` / `"xhigh"`。
///   **`null` = 用平台默认**（不传这个字段，让上游用它自己的默认档）。
///   传一个不认识的字符串**会报错**，不静默当成 `null` —— 那等于
///   「你说的话我不认识，我替你忽略掉」。
///
/// # ⚠️⚠️ 三件事必须一起做（少一件就是「改了没生效」）
///
/// | 步 | 做什么 | 少了的后果 |
/// |---|---|---|
/// | ① | 写 `legion.toml` | 重启就丢 |
/// | ② | **重载路由表** | 这轮生效不了（表是内存的）|
/// | ③ | 返回磁盘真相 | 前端显示的和实际的会漂 |
///
/// ② 是最容易漏的一条，而它的症状「改了没生效、也不报错」恰好最难查。
///
/// # ⚠️ 为什么不在写之前校验「模型在不在清单里」
///
/// 因为**清单可能是空的**（没登录），而用户配 `providers.toml` 里的自定义
/// provider 时，那个模型**本来就不在 dgc 的清单里**。在写入时强校验会把
/// 合法的自定义 provider 拦死。
///
/// ⇒ 校验放在**真正发请求**那一刻（`RouteTable::resolve` 查不到就报
/// `NoDefaultModel`），那里才是唯一能给出准确判断的地方。
#[tauri::command]
pub fn set_agent_model(
    agent_id: String,
    model: Option<String>,
    provider: Option<String>,
    effort: Option<String>,
) -> SetModelResult {
    let fail = |msg: String| SetModelResult {
        ok: false,
        applied: None,
        error: Some(msg),
    };

    // ── ① effort 解析（不认识就报错，不吞）──
    let effort_parsed = match effort.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(s) => match ModelEffort::parse(s) {
            Some(e) => Some(e),
            None => {
                return fail(format!(
                    "不认识的思考强度 {s:?} —— 只能是 \
                     minimal / low / medium / high / xhigh 之一（或留空用平台默认）"
                ))
            }
        },
    };

    // ⚠️ 空串一律当「没给」—— 前端清空输入框时会传 `""`，
    //    存进配置里会变成 `model = ""`，然后拿空模型名去发请求。
    let norm = |s: Option<String>| -> Option<String> {
        s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    };
    let model = norm(model);
    let provider = norm(provider);

    // ── ② 写盘 ──
    let roots = Roots::detect();
    let store = FsProfileStore::new(roots.profiles());
    let saved = match store.update_model(&agent_id, model, provider, effort_parsed) {
        Ok(p) => p,
        Err(e) => return fail(format!("保存失败：{e}")),
    };

    // ── ③ 重载路由表（**这一步漏了就是「改了没生效」**）──
    //
    // ⚠️ 走 `load_from_profiles` 而不是「只 set 这一条」：
    //    那个函数用 `replace_all`，能正确处理「用户把配置清空了」的情况。
    //    逐条 set 的话，用户删掉的旧记录会永远留在表里。
    let reloaded = match reload_routes(&roots) {
        Ok(n) => n,
        Err(e) => {
            // ⚠️ 盘写成功了、表没重载成功 —— 这是**半成功**，必须说出来。
            //    不说的后果：用户以为改好了，实际下一轮还是旧模型。
            return fail(format!(
                "已经写进配置了，但路由表重载失败 ⇒ 这一轮不会生效（重启后才行）：{e}"
            ));
        }
    };
    let _ = reloaded;

    SetModelResult {
        ok: true,
        applied: Some(AppliedModel {
            model: saved.model,
            provider: saved.provider,
            effort: saved.effort.map(|e| e.as_str().to_string()),
        }),
        error: None,
    }
}

/// 把磁盘上所有 agent 的模型配置搬进内存路由表。
///
/// # 返回
///
/// 搬进去几条。
///
/// # ⚠️ 没起 router 时返回 `Ok(0)` 而不是错
///
/// viewer 模式 / 测试里压根没有路由表，这时「平台默认模型」这个概念不适用。
/// 把它当成错误会让这两种场景下改模型直接失败。
fn reload_routes(roots: &Roots) -> Result<usize, String> {
    let Some(routes) = legion_core::local_server::global().and_then(|s| s.routes()) else {
        return Ok(0);
    };
    let profiles = FsProfileStore::new(roots.profiles())
        .list()
        .map_err(|e| format!("读 profile 列表失败：{e}"))?;
    Ok(legion_core::local_server::model_routes::load_from_profiles(
        &routes, &profiles,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_body() -> AvailableModels {
        // ten 在 #612 里贴的真实响应（跟 model_catalog 的测试同源）
        legion_core::model_catalog::parse_available(
            r#"{
              "models": [{
                "model": "deepseek-flash",
                "display": "DeepSeek V4.1 Flash",
                "context": 1048576,
                "vision": true,
                "channel": "deepseek-official",
                "group": "default",
                "is_default": true
              }],
              "default_model": "deepseek-flash",
              "empty": false,
              "revision": "1-1794861367"
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn 形状转换不改事实() {
        let c = to_choices(&real_body());
        assert_eq!(c.models.len(), 1);
        assert_eq!(c.models[0].model, "deepseek-flash", "id 逐字不变");
        assert_eq!(c.models[0].display, "DeepSeek V4.1 Flash");
        assert_eq!(c.models[0].context, 1048576);
        assert_eq!(c.models[0].vision, Some(true));
        assert!(c.models[0].is_default);
        assert_eq!(c.default_model.as_deref(), Some("deepseek-flash"));
        assert!(!c.empty);
        assert!(c.unavailable_reason.is_none());
    }

    /// ⚠️ `vision: null` 必须原样传到前端 —— 前端要靠它区分「不能看图」和「不知道」。
    #[test]
    fn vision_未知要原样传下去() {
        let a = legion_core::model_catalog::parse_available(
            r#"{"models":[{"model":"x"}],"default_model":"x"}"#,
        )
        .unwrap();
        let c = to_choices(&a);
        assert_eq!(c.models[0].vision, None, "未知就是未知，别变成 false");
    }

    /// `empty: true` 要传下去，且**不该被当成错误**。
    #[test]
    fn empty_传下去且不算错误() {
        let a = legion_core::model_catalog::parse_available(
            r#"{"models":[],"default_model":"","empty":true}"#,
        )
        .unwrap();
        let c = to_choices(&a);
        assert!(c.empty);
        assert!(c.models.is_empty());
        assert!(
            c.unavailable_reason.is_none(),
            "还没配货不是「拉不到」，别给一个错误原因"
        );
        assert_eq!(c.default_model, None, "空串要当「没给」");
    }

    /// effort 的词表要跟前端对得上（前端只能传这五个 + null）。
    #[test]
    fn effort_词表就这五个() {
        for (s, want) in [
            ("minimal", ModelEffort::Minimal),
            ("low", ModelEffort::Low),
            ("medium", ModelEffort::Medium),
            ("high", ModelEffort::High),
            ("xhigh", ModelEffort::Xhigh),
        ] {
            assert_eq!(ModelEffort::parse(s), Some(want), "{s} 应该认");
            assert_eq!(want.as_str(), s, "{s} 写回去要一致");
        }
        assert_eq!(
            ModelEffort::parse("HIGH"),
            Some(ModelEffort::High),
            "大小写不敏感"
        );
        assert_eq!(ModelEffort::parse("highest"), None, "不认识的必须 None");
    }
}
