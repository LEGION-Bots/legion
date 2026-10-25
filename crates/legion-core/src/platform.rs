//! **平台信息原语** —— 「壳开原语」的模板实现（issue #2）。
//!
//! ## 它回答什么
//!
//! 「这个进程跑在什么平台」—— **只回答事实，不做任何判断**
//! （`AGENTS.md` §3「壳归壳」）。
//!
//! 报不报、报哪个字段、怎么分析，**全在前端**。
//! 所以这里连「埋点需要什么」都不该知道 —— 它只是把平台事实摆出来。
//!
//! ## 为什么放在 core 而不是壳里
//!
//! 用 `std::env::consts::*`：**零依赖、零系统调用、跨平台一致**，
//! 且**没有任何 Tauri 依赖** ⇒ `cargo test -p legion-core` 能单跑
//! （这就是「壳归壳」铁律的验证方式）。
//!
//! 壳那边只做**一行转发**。
//!
//! ## ⚠️ 为什么不给 `osVersion`
//!
//! 需求（`docs/telemetry.md` §4.1）说的是「**平台分布 / 按平台看留存**」——
//! `osName` 就够（windows / macos / linux 三分）。
//!
//! 而 `osVersion` 在 Rust **std 里没有**，必须二选一：
//!
//! | 做法 | 代价 |
//! |---|---|
//! | 加依赖（`sysinfo` / `os_info`） | 一个只为一格埋点引入的整包依赖 |
//! | 三平台各写一段（Windows 读注册表 / macOS 起 `sw_vers` / Linux 读 `/etc/os-release`） | 三个平台分支 + 起子进程 |
//!
//! 两个都不划算 **在「还不确定要它」的时候**。
//! ⇒ 先不做。**需要时再加是加实现，不是改契约**（`OsInfo` 加字段向后兼容）。
//!
//! ⚠️ 但要记住这个代价：**埋点数据是一次性的 —— 没采集就永远没有。**
//! 如果将来确实要「Win10 vs Win11」这种细分，那今天这一段就得补，
//! 而**补不回历史数据**。
//!
//! ## 为什么带 `arch`
//!
//! `std::env::consts::ARCH` 同样是编译期常量，**零成本**。
//! 而它的分析价值高于 `osVersion`：**Apple Silicon 与 Intel 的差异，
//! 比 macOS 大版本之间的差异更可能影响留存**。
//!
//! ⚠️ 但**原语给全、前端只取所需** —— 埋点报不报 `arch` 是前端决定的事，
//! 不是这里替它砍掉的理由。这就是「壳只给原语，判断在前端」的具体样子。

use serde::Serialize;

/// 平台信息。
///
/// ⚠️ **字段是编译期常量，不是运行时探测。**
///
/// 来自 `std::env::consts`：交叉编译时它们反映的是**目标平台**，
/// 不是编译机 —— 这正是我们要的语义（「这个二进制会在什么平台跑」）。
///
/// ⚠️ `rename_all = "camelCase"` **必须有**：
/// 前端契约（`contract.ts`）是 camelCase，Rust 字段是 snake_case。
/// 少了这行，前端拿到的是 `os_name` 而 TS 声明 `osName`
/// ⇒ **类型检查全绿、运行值是 `undefined`**（最典型的假绿）。
/// `tests::serializes_to_camel_case` 就是钉这个的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OsInfo {
    /// OS 名 —— `windows` / `macos` / `linux`
    /// （`std::env::consts::OS` 的取值，小写、无空格）。
    pub os_name: String,
    /// CPU 架构 —— `x86_64` / `aarch64` / `x86` 等
    /// （`std::env::consts::ARCH` 的取值）。
    pub arch: String,
}

/// 当前平台信息。
///
/// 纯函数（返回值只由编译目标决定）⇒ 可单测、无副作用。
pub fn os_info() -> OsInfo {
    OsInfo {
        os_name: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已知的 `std::env::consts::OS` 取值（我们实际会遇到的）。
    const KNOWN_OSES: [&str; 3] = ["windows", "macos", "linux"];

    #[test]
    fn os_name_is_non_empty_and_known() {
        let info = os_info();
        assert!(!info.os_name.is_empty(), "osName 不该是空串");
        assert!(
            KNOWN_OSES.contains(&info.os_name.as_str()),
            "osName 不在已知集合里：{}（若是新平台，补进 KNOWN_OSES）",
            info.os_name
        );
    }

    #[test]
    fn arch_is_non_empty() {
        let info = os_info();
        assert!(!info.arch.is_empty(), "arch 不该是空串");
    }

    /// ⭐ **钉住序列化形状** —— 这是跨到前端的那一层。
    ///
    /// `rename_all` 忘了写 ⇒ 前端 `osName` 是 `undefined`，
    /// 而 TS 类型检查**看不出来**（契约是手写的）。
    /// 所以必须在 Rust 侧断言真实的 JSON 键名。
    #[test]
    fn serializes_to_camel_case() {
        let json = serde_json::to_value(os_info()).expect("OsInfo 必须能序列化");
        let obj = json.as_object().expect("应该序列化成对象");

        assert!(
            obj.contains_key("osName"),
            "缺 osName 键 —— 是不是漏了 #[serde(rename_all = \"camelCase\")]？实际：{obj:?}"
        );
        assert!(obj.contains_key("arch"), "缺 arch 键。实际：{obj:?}");
        assert!(
            !obj.contains_key("os_name"),
            "出现了 snake_case 的 os_name —— rename_all 没生效。实际：{obj:?}"
        );
    }

    /// 两次调用结果一致（纯函数，没有隐藏状态）。
    #[test]
    fn is_deterministic() {
        assert_eq!(os_info(), os_info());
    }
}
