//! **账户域** —— 用户的账号信息（余额 / 用量 / 设备）。
//!
//! ## ⭐ 为什么它属于**平台**而不是某个 agent
//!
//! 账户是**用户**的，全体 agent 共用同一个账号 ⇒ **不跨房间**
//! （AGENTS.md D8 准入线）⇒ 够格进平台工具集，而不需要授权表盯着。
//!
//! ## ⚠️ 数据源现状（2026-10-18）
//!
//! **还没有真数据源** —— 余额 / 用量要等运营后台那条链（ten 那边）。
//! 所以 [`AccountInfo::signed_out`] 是现在唯一能如实返回的东西。
//!
//! ⚠️ **不许用 0 冒充"不知道"**：
//!
//! | 情况 | `balance` |
//! |---|---|
//! | 未登录 | `None`（界面显示「—」） |
//! | 已登录但没拿到数据 | `None` |
//! | 真的一分没有 | `Some(0)` |
//!
//! 三者必须能分开 —— 混成一个 0，用户会以为"我的额度被清零了"。
//!
//! ## 三态是**推出来的**，不是存的
//!
//! 前端 `lib/account/model.ts` 的 `quotaLevel()` 是同一套判据；
//! 这里给 [`QuotaLevel`] 只为了让 agent tool 返回时有个词可说。
//! ⚠️ **阈值只在一处定义**（前端那个 0.9）—— 这里不重复一份。

/// 账户信息（跨 IPC 的形状）。
///
/// ⚠️ 字段全 `Option`：**未知就是未知**，不要用默认值冒充事实。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AccountInfo {
    /// 登录状态 —— 唯一能区分三态的根本事实
    pub signed_in: bool,
    /// 显示名（未登录 = None）
    pub name: Option<String>,
    /// 邮箱（⚠️ **界面显示用；agent tool 不给**）
    pub email: Option<String>,
    /// 登录方式（"GitHub" / "邮箱" …）
    pub provider: Option<String>,
    /// 积分余额
    pub balance: Option<i64>,
    /// 今日已用积分
    pub used_today: Option<i64>,
    /// 本月已用积分
    pub used_this_month: Option<i64>,
    /// 本月额度上限（None = 无限 / 未知）
    pub monthly_quota: Option<i64>,
    /// 已登录设备数
    pub device_count: Option<i64>,
}

impl AccountInfo {
    /// 未登录 —— 现在（数据源没接上时）唯一诚实的答案。
    pub fn signed_out() -> Self {
        Self {
            signed_in: false,
            name: None,
            email: None,
            provider: None,
            balance: None,
            used_today: None,
            used_this_month: None,
            monthly_quota: None,
            device_count: None,
        }
    }
}

/// 三态的**词**（给 tool 返回用）。
///
/// ⚠️ 判定逻辑在前端（`quotaLevel`），这里只有标签 ——
/// 阈值不许在两个地方各写一份。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuotaLevel {
    /// 未登录 / 数据没接上
    Unknown,
    Ok,
    Low,
    Out,
}

/// ⭐ **读账户信息** —— 界面和 `legion_account` 工具**共用这一个入口**。
///
/// 判据（AGENTS.md §4.1）：**两个入口（人点界面 / agent 调 tool）必须走同一个函数。**
///
/// ⚠️ 现在只返回"未登录" —— 数据源接上后改这一个函数即可，两边自动跟着变。
pub fn current() -> AccountInfo {
    // TODO(账户数据源)：接上运营后台（ten）后在这里读真数据。
    //   在那之前**如实返回未登录** —— 编一个 12480 更好看，但那是假的。
    AccountInfo::signed_out()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_out_has_no_fake_numbers() {
        let a = AccountInfo::signed_out();
        assert!(!a.signed_in);
        assert!(a.name.is_none());
        assert!(a.balance.is_none(), "未登录不能有个余额数字");
        assert!(a.used_this_month.is_none());
        assert!(a.monthly_quota.is_none());
    }

    #[test]
    fn current_is_signed_out_until_datasource_is_wired() {
        // 数据源接上后这条测试会挂 —— **那是好事**，提醒改测（别让它悄悄骗人）
        assert!(!current().signed_in);
    }

    #[test]
    fn info_roundtrips_through_json() {
        let a = AccountInfo::signed_out();
        let j = serde_json::to_string(&a).unwrap();
        assert!(j.contains("\"signed_in\":false"));
        let back: AccountInfo = serde_json::from_str(&j).unwrap();
        assert_eq!(a, back);
    }
}
