//! `legion_account` 的**执行体** —— 一个**只读**工具。
//!
//! # ⚠️ 为什么不在 `account.rs` 里
//!
//! `crate::account` 是**凭据来源**（`api_key` / `base_url`，从 `.env` 或云登录拿），
//! 这里是**账户信息**（余额 / 用量）。两者名字都带「account」，但
//! **一个是「我拿什么去调模型」，一个是「我还剩多少钱」** —— 塞进一个文件，
//! 下一个人会以为 `FakeAccount` 能当账户数据源。
//!
//! ⇒ 分开。issue 里写的「可以拿 `FakeAccount` 当数据源」是**笔误**：
//! 它一个余额字段都没有，它只读 `IDES_API_KEY`。
//! 真正的数据源是 `legion_core::domain::account::current()` ——
//! 它现在是**注入的**：壳里启动时装 `DgcAccount`（impl `AccountSource`）。
//! 没装的时候才返回未登录（测试 / 纯 core 场景）。
//!
//! # ⚠️ 三条边界（不是客套，是防 agent「热心代劳」）
//!
//! 1. **只读** —— 登录 / 退出 / 充值 / 删号 / 改密码**都不是工具**，那是人的动作
//! 2. **不替用户做决定** —— 额度不够平台会拦（服务端的事），不用提前替他省
//! 3. **未登录时如实说「看不到」** —— ⚠️ **不能说成 0**（0 和「不知道」是两件事）
//!
//! 前两条写在 `PlatformToolset` 的 description 里（agent 唯一的说明书，单一事实源）；
//! 第三条在**实现**里兑现（见下面的 `message`）。
//!
//! # ⚠️⚠️ `quotaLevel` 的阈值现在有**两处**（已知的债，标出来）
//!
//! 判据是「阈值只在一处」（`docs/tool-design.md`）。但现实是：
//!
//! | 谁算 | 为什么不能读对方的 |
//! |---|---|
//! | 前端 `lib/account/model.ts` 的 `quotaLevel()` | 快通道跑 mock，浏览器里没有 Rust |
//! | **本文件**的 `quota_level()` | agent 在 Rust 侧，读不到 DOM / 前端函数 |
//!
//! ⇒ 只能镜像一份。**改一边必须改另一边**，两边各有一条测试钉住同一组样例。
//! 真要收敛，得把判据挪进 `legion_core`（前端经 IPC 拿）—— 那是另一个 issue 的事，
//! 不在 #113 范围（本 issue 明确「不动 core 语义层」）。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::domain::account::{AccountInfo, QuotaLevel};

use crate::tools::platform_spec;

/// 余额比例超过这个数算「快用完了」。
///
/// ⚠️ **必须和前端 `model.ts` 的 `QUOTA_LOW_RATIO` 保持一致**（那边是 0.9）。
/// 改这里请同时改那边，并同步两边的测试样例。
const QUOTA_LOW_RATIO: f64 = 0.9;

/// 本月用量占额度的比例。**推不出来就给 `None`，不要给 0**。
///
/// 对应前端 `quotaRatio()`：`monthlyQuota` 缺失或 `<= 0` 时无意义。
fn quota_ratio(a: &AccountInfo) -> Option<f64> {
    let used = a.used_this_month? as f64;
    let quota = a.monthly_quota? as f64;
    if quota <= 0.0 {
        return None;
    }
    Some((used / quota).clamp(0.0, 1.0))
}

/// 三档判定 —— **镜像**前端 `quotaLevel()`，样例必须一一对应。
///
/// ⚠️ 顺序有讲究：**先判「余额没了」再判比例**。
/// 反过来会漏掉「余额 0 但本月用量还没到额度」这种情况。
fn quota_level(a: &AccountInfo) -> QuotaLevel {
    if !a.signed_in {
        return QuotaLevel::Unknown;
    }
    if a.balance.is_some_and(|b| b <= 0) {
        return QuotaLevel::Out;
    }
    let Some(r) = quota_ratio(a) else {
        return QuotaLevel::Unknown;
    };
    if r >= 1.0 {
        QuotaLevel::Out
    } else if r >= QUOTA_LOW_RATIO {
        QuotaLevel::Low
    } else {
        QuotaLevel::Ok
    }
}

/// 剥掉 agent 用不上的字段（隐私 + 少一些会出现在它嘴里的话）。
///
/// 对应前端 `forAgent()`：去掉 `email` / `deviceCount` / `provider`。
/// ⚠️ 余额那几项**要给** —— agent 需要能如实告诉用户「快用完了」。
fn for_agent(a: &AccountInfo) -> serde_json::Value {
    serde_json::json!({
        "signedIn": a.signed_in,
        "name": a.name,
        "balance": a.balance,
        "usedToday": a.used_today,
        "usedThisMonth": a.used_this_month,
        "monthlyQuota": a.monthly_quota,
    })
}

/// `legion_account` 的执行体。
///
/// ⚠️ **没有字段**：账户信息是全局的（用户一个账号、全体 agent 共用），
/// 跟「家在哪个目录」无关 ⇒ 不需要绑 scope，也不需要像 `legion_audit` 那样
/// 每人一份实例。全体共享一份是安全的（这正是 D8 准入线说的「不跨房间」）。
pub struct LegionAccountTool;

impl LegionAccountTool {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LegionAccountTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for LegionAccountTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_account")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = if arguments.trim().is_empty() {
            // 资源型：空参 = 读当前值（不带参数的正当用法，不是错）
            serde_json::json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
        };

        // ⚠️⚠️ **有参数就明确报错，不许静默忽略。**
        //
        // agent 很容易试 `{"action":"login"}` / `{"recharge":100}` ——
        // 静默忽略会让它以为「我请求了、只是没生效」，然后转头对用户说
        // 「我帮你充值了但好像没成功」。**明确否认 + 给替代方案**是唯一安全的形状
        // （`docs/tool-design.md` §4.5：否认一个用法后必须给替代方案）。
        if let Some(obj) = args.as_object() {
            if !obj.is_empty() {
                let keys: Vec<&str> = obj.keys().map(String::as_str).collect();
                anyhow::bail!(
                    "legion_account 不接受任何参数（收到 {keys:?}）。\n\
                     它是**只读**工具：读取不需要参数，写侧**压根不存在**。\n\
                     \n\
                     · 想登录 / 退出 / 充值 / 改密码 / 删账号 ⇒ 这些是**人的动作**，\n\
                       告诉用户去「设置 → 账户」页操作，**别承诺你替他做了**。\n\
                     · 只想看余额 ⇒ 不带参数再调一次。"
                );
            }
        }

        let info = legion_core::domain::account::current();
        let level = quota_level(&info);

        let mut out = serde_json::json!({
            // 根字段：这次要的东西本身
            "account": for_agent(&info),
            "status": {
                // ⚠️ 两种路径都必须有这个键（同 `legion_audit` 那条教训：
                //    只在一条分支给，另一条读出来是 undefined，falsy ⇒ 误判）
                "available": true,
                "quotaLevel": level,
            },
            "changed": [],   // 读操作给 []，不是省略
        });

        // ⚠️ 未登录时**必须把话说死**：看不到 ≠ 0。
        //    少了这句，agent 面对一堆 null 很可能随口说「你的额度是 0」。
        if !info.signed_in {
            out["message"] = serde_json::json!(
                "用户**未登录**，所以看不到额度。\n\
                 ⚠️ 如实说「未登录，看不到额度」，**不要说成 0** —— \n\
                 0 是「真的一分没有」，这里是「不知道」。\n\
                 让用户自己去「设置 → 账户」登录。"
            );
        }

        Ok(out.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个「已登录」的账户（各字段按需覆盖）。
    fn signed_in(balance: Option<i64>, used_month: Option<i64>, quota: Option<i64>) -> AccountInfo {
        AccountInfo {
            signed_in: true,
            name: Some("测试用户".into()),
            email: Some("nobody@example.com".into()),
            provider: Some("GitHub".into()),
            balance,
            used_today: Some(10),
            used_this_month: used_month,
            monthly_quota: quota,
            device_count: Some(2),
        }
    }

    async fn call(args: &str) -> serde_json::Value {
        serde_json::from_str(&LegionAccountTool::new().call(args).await.unwrap()).unwrap()
    }

    /// ⭐⭐ `quotaLevel` 的样例必须和前端 `model.test.ts` 一一对应 ——
    /// 两边各写一份是已知的债，**用同一组样例钉住它别漂**。
    ///
    /// 对应 `model.test.ts:51-83` 那批断言。
    #[test]
    fn quota_level_matches_frontend_samples() {
        // 未登录 ⇒ unknown
        assert_eq!(quota_level(&AccountInfo::signed_out()), QuotaLevel::Unknown);
        // 500/5000 = 10% ⇒ ok
        assert_eq!(
            quota_level(&signed_in(Some(1000), Some(500), Some(5000))),
            QuotaLevel::Ok
        );
        // 4800/5000 = 96% ⇒ low
        assert_eq!(
            quota_level(&signed_in(Some(200), Some(4800), Some(5000))),
            QuotaLevel::Low
        );
        // 5000/5000 = 100% ⇒ out
        assert_eq!(
            quota_level(&signed_in(Some(0), Some(5000), Some(5000))),
            QuotaLevel::Out
        );
        // 余额 0 ⇒ out（即使本月还没到额度）
        assert_eq!(
            quota_level(&signed_in(Some(0), Some(10), Some(5000))),
            QuotaLevel::Out
        );
        // 余额负数 ⇒ out
        assert_eq!(
            quota_level(&signed_in(Some(-50), Some(10), Some(5000))),
            QuotaLevel::Out
        );
        // 没有额度上限 ⇒ unknown（不是 ok！）
        assert_eq!(
            quota_level(&signed_in(Some(100), Some(10), None)),
            QuotaLevel::Unknown
        );
        // 余额 0 且没有额度 ⇒ 仍然是 out（余额那条先判）
        assert_eq!(
            quota_level(&signed_in(Some(0), Some(10), None)),
            QuotaLevel::Out
        );
    }

    /// ⭐⭐ 未登录 ⇒ 余额是 `null`，**不是 0**，而且有话说。
    ///
    /// 这是 issue 里点名的那条边界：0 和「不知道」是两件事。
    #[tokio::test]
    async fn signed_out_says_cannot_see_not_zero() {
        let v = call("").await;

        assert_eq!(v["account"]["signedIn"], serde_json::json!(false));
        assert!(
            v["account"]["balance"].is_null(),
            "未登录的余额必须是 null —— 给 0 会被读成「额度被清零了」"
        );
        assert!(v["account"]["usedThisMonth"].is_null());
        assert_eq!(v["status"]["quotaLevel"], serde_json::json!("unknown"));
        assert_eq!(v["status"]["available"], serde_json::json!(true));

        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("未登录"), "{msg}");
        assert!(msg.contains("不要说成 0"), "必须显式否认 0 这个读法：{msg}");
    }

    /// ⭐ 带任何参数 ⇒ **明确报错 + 给替代方案**，不许静默忽略。
    #[tokio::test]
    async fn write_intent_is_refused_with_an_alternative() {
        for attempt in [
            r#"{"action":"login"}"#,
            r#"{"recharge":100}"#,
            r#"{"mode":"dark"}"#,
        ] {
            let err = LegionAccountTool::new()
                .call(attempt)
                .await
                .expect_err(&format!("{attempt} 必须被拒绝"));
            let msg = err.to_string();
            assert!(msg.contains("只读"), "要说清只读：{msg}");
            assert!(
                msg.contains("设置") && msg.contains("账户"),
                "否认后必须给替代方案（去设置→账户），实际：{msg}"
            );
        }
    }

    /// ⭐ 隐私：邮箱 / 设备数**不能**出现在返回里。
    ///
    /// 不是「拿不到」，是**不给** —— 给了只会出现在 agent 写给用户的话里。
    #[tokio::test]
    async fn agent_never_sees_email_or_device_count() {
        let v = call("").await;
        let s = v.to_string();
        assert!(!s.contains("email"), "邮箱不该出现在返回里：{s}");
        assert!(!s.contains("deviceCount"), "设备数不该出现在返回里：{s}");
        assert!(!s.contains("provider"));
    }

    /// 空参是**正当用法**（资源型），不是错误。
    #[tokio::test]
    async fn empty_arguments_is_valid() {
        let v = call("").await;
        assert_eq!(v["status"]["available"], serde_json::json!(true));
        assert!(v["changed"].is_array());
    }

    /// 参数不是 JSON ⇒ 报错，并把收到的原文带出来。
    #[tokio::test]
    async fn bad_json_says_what_it_received() {
        let err = LegionAccountTool::new()
            .call("balance?")
            .await
            .expect_err("非法 JSON 必须报错");
        assert!(err.to_string().contains("balance?"), "{err}");
    }
}
