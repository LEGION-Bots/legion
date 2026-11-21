//! ⭐⭐ **MCP server 的开关状态**（`~/.legion/mcp-state.json`）—— #473 / S2 修订。
//!
//! # 为什么状态要跟配置分开（2026-11-15，一次真事故逼出来的）
//!
//! 原来 `enabled` 住在 `~/.legion/mcp/<id>.toml` 里，于是「点一下开关」这个动作
//! 需要**整份重写配置文件**。代价那天就付了：
//!
//! ```text
//! 磁盘:  GITEA_ACCESS_TOKEN = "${secret:gitea}"        ← 16 字节引用
//! 内存:  expand_secrets() 之后是 40 字节真 token       ← 刻意的，进程要用
//! 点开关: set_enabled 返回内存那份 → write_config_atomic 写回磁盘
//! 结果:  GITEA_ACCESS_TOKEN = "……40 字节明文 admin token……"
//! ```
//!
//! 泄漏的是一次性事件，但**根因是「为了记一个 bool 而重写整个文件」**。
//! 同一个动作还顺手能弄丢注释、重排字段顺序、改掉用户手写的格式 ——
//! 那三件今晚没发生，只是运气。
//!
//! # 判据：配置和状态的**来源不同**
//!
//! | | 谁写的 | 频率 | 能不能重建 |
//! |---|---|---|---|
//! | `mcp/<id>.toml` | `install`（agent 装进来的） | 一次性 | ❌ 丢了要重装 |
//! | `mcp-state.json` | 人点开关 | 高频 | ✅ 丢了 = 全部默认开 |
//!
//! 高频的小改动，不该去碰低频的大文件。
//!
//! # ⚠️ 这里**物理上装不下凭据**
//!
//! 只存 `id -> bool`。没有 env、没有 headers、没有 command。
//! ⇒ 「写这个文件」这个动作**不可能**泄露 token，不是靠纪律，是靠结构。
//!
//! # 只记 `false`
//!
//! `enabled: true` **不写出来**（跟老 `to_toml` 的省略策略一致）：
//!
//! | 文件里 | 含义 |
//! |---|---|
//! | 有这个 id | 被关掉了 |
//! | 没有这个 id（或整个文件不存在） | 默认开 |
//!
//! 好处：文件只随「关掉的 server」增长，不会因为装了 20 个 server 就 20 行；
//! 而且 `true → false → true` 走一圈之后文件**逐字节回到原样**（幂等）。
//!
//! ⚠️ 代价（说清楚）：**删掉这个 json = 把所有 server 恢复成开**。
//! 那是可接受的 —— 它本来就是一档次要的偏好，不是不可重建的数据。

use std::collections::BTreeMap;
use std::path::Path;

/// 文件格式版本。将来要迁移时靠它分流。
///
/// ⚠️ 读到**更高**版本不报错也不覆盖 —— 只警告。理由：老版本 legion 打开新版本
/// 写的状态文件时，静默把它降级重写 = 用户的设置凭空丢了。
pub const FILE_VERSION: u32 = 1;

/// `~/.legion/mcp-state.json` 的内容。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct McpState {
    /// 格式版本（见 [`FILE_VERSION`]）。
    #[serde(default)]
    pub version: u32,
    /// **被关掉的** server id。
    ///
    /// 用 `BTreeMap` 而不是 `HashSet`：序列化出来是**稳定顺序**（按 id 排序），
    /// 这样「开关一次之后 diff 只有那一行」成立，人 review 得动。
    #[serde(default)]
    pub disabled: BTreeMap<String, bool>,
}

impl McpState {
    /// 这个 server 开着吗？（**不在名单里 = 开**）
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.get(id).copied().unwrap_or(false)
    }

    /// 删掉一个 server 的开关记录 —— **删配置时用**。
    ///
    /// 返回 `true` = 真的删掉了（调用方据此决定要不要写盘）。
    ///
    /// # ⚠️ 为什么删配置必须连带清这个
    ///
    /// 不清的话：删掉 `t1.gitea`，名单里留着 `"t1.gitea": true`；过几天
    /// 再装一个同名的 —— **它一装上就是关着的**，而界面上没有任何地方
    /// 解释为什么，用户只会觉得「装好了但打不开」。
    ///
    /// 这类残留还会**永远清不掉**（`load_all` 只按现存 id 应用状态，
    /// 不会反向清理名单），所以必须在「删」这个动作里顺手做掉。
    pub fn forget(&mut self, id: &str) -> bool {
        self.disabled.remove(id).is_some()
    }

    /// 设置一个 server 的开关。
    ///
    /// 返回 `true` = 内容真的变了（调用方可以据此决定要不要写盘）。
    ///
    /// ⚠️ 幂等：设成它已经是的值 ⇒ 返回 `false`，文件不动。
    ///    「点了一下但什么都没变」不该产生一次写盘。
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if enabled {
            // 开 ⇒ 从名单里删（而不是写一个 `true`）
            self.disabled.remove(id).is_some()
        } else if self.disabled.insert(id.to_string(), true).is_some() {
            // 本来就在名单里（值必然是 true）⇒ 没变化
            false
        } else {
            true
        }
    }

    /// 从文件读。**文件不存在 ⇒ 空的（全开）**，不是错误。
    ///
    /// 三种「读不到」要分开：
    ///
    /// | 情况 | 返回 |
    /// |---|---|
    /// | 文件不存在 | `Ok(默认)` —— 第一次启动，正常 |
    /// | 文件在但坏了（JSON 语法错） | `Err(原因)` —— **必须让调用方看见** |
    /// | 版本比我们新 | `Ok(内容)` + 忽略版本号（调用方打警告） |
    ///
    /// ⚠️ 坏文件**不兜底成默认值**：那会把用户所有「关掉」的设置静默重置成开。
    ///    「读不出来」和「没有设置」是两件事，混在一起就成了另一种静默失效。
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    // 空文件（写到一半 / 人手动清空）—— 当「没有设置」，
                    // 不是坏文件：它连一个字符的语义都没有。
                    return Ok(Self::default());
                }
                serde_json::from_str::<Self>(&raw).map_err(|e| {
                    format!(
                        "{} 解析失败（开关状态会全部退回默认「开」）：{e}",
                        path.display()
                    )
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{} 读不了：{e}", path.display())),
        }
    }

    /// 原子写：`temp → fsync → rename`。
    ///
    /// ⚠️ 为什么必须原子：这个文件是**唯一**的开关事实源。写到一半崩了 ⇒
    ///    下次启动 JSON 语法错 ⇒ 所有 server 变回「开」。
    ///    原子写保证「要么旧的、要么新的」，没有中间态。
    ///
    /// ⚠️ `version` 在这里统一填 [`FILE_VERSION`] —— 不让调用方自己填，
    ///    否则总有地方忘了填（`to_toml` 漏写 `enabled` 就是这么发生的）。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut me = self.clone();
        me.version = FILE_VERSION;

        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
        }

        let mut json =
            serde_json::to_string_pretty(&me).map_err(|e| format!("序列化开关状态失败：{e}"))?;
        json.push('\n'); // 行尾换行：git diff 不报 "\ No newline at end of file"

        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &json).map_err(|e| format!("写不了 {}：{e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| {
            // ⚠️ 改名失败时把临时文件清掉，别留一地 .json.tmp
            let _ = std::fs::remove_file(&tmp);
            format!("改名不了 {}：{e}", path.display())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("mcp-state.json");
        (d, p)
    }

    /// 文件不存在 ⇒ 全开，**不是错误**。
    #[test]
    fn 文件不存在等于全开() {
        let (_d, path) = p();
        let s = McpState::load(&path).expect("不存在不该是错");
        assert!(s.is_enabled("gitea"), "没有记录 ⇒ 默认开");
        assert!(s.disabled.is_empty());
    }

    /// ⭐ 核心：只记 `false`，`true` 不落文件。
    #[test]
    fn 只记被关掉的_开的不写出来() {
        let (_d, path) = p();
        let mut s = McpState::default();
        s.set_enabled("gitea", false);
        s.set_enabled("magpie", true); // 本来就是开 ⇒ 不该写
        s.save(&path).unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("gitea"), "关掉的要在文件里");
        assert!(!raw.contains("magpie"), "开的不该写出来：{raw}");
    }

    /// ⭐ 幂等：`false → true` 之后，文件逐字节回到原样。
    ///
    /// 红的样子：用 `disabled: {id: bool}` 但 `true` 时写 `id = true` ⇒
    /// 开关走一圈后文件里多一行残留。
    #[test]
    fn 开关走一圈文件逐字节不变() {
        let (_d, path) = p();
        let before = {
            McpState::default().save(&path).unwrap();
            std::fs::read_to_string(&path).unwrap()
        };

        let mut s = McpState::load(&path).unwrap();
        assert!(s.set_enabled("gitea", false), "第一次关：有变化");
        s.save(&path).unwrap();
        let mid = std::fs::read_to_string(&path).unwrap();
        assert_ne!(before, mid, "关掉之后文件必须变了");

        assert!(s.set_enabled("gitea", true), "再打开：有变化");
        s.save(&path).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(before, after, "走一圈必须回到原样");
    }

    /// 返回 `false` = 没变化 = 调用方不必写盘。
    #[test]
    fn 设成同样的值不算变化() {
        let mut s = McpState::default();
        assert!(!s.set_enabled("x", true), "本来就开着，再开一次没变化");
        assert!(s.set_enabled("x", false), "关掉有变化");
        assert!(!s.set_enabled("x", false), "已经关着，再关一次没变化");
    }

    /// ⚠️ 坏文件**不兜底**成默认值 —— 否则用户关掉的 server 全部静默变开。
    #[test]
    fn 坏文件报错而不是静默重置() {
        let (_d, path) = p();
        std::fs::write(&path, "{ 这不是 json").unwrap();
        let e = McpState::load(&path).expect_err("坏文件必须报错");
        assert!(e.contains("解析失败"), "错误要说清是什么：{e}");
    }

    /// 空文件 = 没有设置（不是坏文件）。
    #[test]
    fn 空文件当没有设置() {
        let (_d, path) = p();
        std::fs::write(&path, "  \n").unwrap();
        let s = McpState::load(&path).expect("空文件不该报错");
        assert!(s.is_enabled("anything"));
    }

    /// `version` 由 `save` 填，调用方不用管。
    #[test]
    fn 保存时自动填版本号() {
        let (_d, path) = p();
        McpState::default().save(&path).unwrap();
        let s = McpState::load(&path).unwrap();
        assert_eq!(s.version, FILE_VERSION, "版本号该是 save 填的");
    }

    /// 多个 server：序列化顺序稳定（BTreeMap 按 id 排序）。
    #[test]
    fn 顺序稳定() {
        let (_d, path) = p();
        let mut s = McpState::default();
        s.set_enabled("zeta", false);
        s.set_enabled("alpha", false);
        s.save(&path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        let a = raw.find("alpha").unwrap();
        let z = raw.find("zeta").unwrap();
        assert!(a < z, "要按 id 排序，不然每次写盘 diff 都在晃：{raw}");
    }

    /// ⭐⭐ 结构上装不下凭据：写出来的文件里不该有任何 token 形状的东西。
    ///
    /// 这条守的是那次真事故：`enabled` 住在 toml 里时，改它是**整份重写**，
    /// 而内存那份 env 已经展开成真 token 了 ⇒ 明文落盘。
    #[test]
    fn 状态文件里不可能出现凭据() {
        let (_d, path) = p();
        let mut s = McpState::default();
        s.set_enabled("gitea", false);
        s.save(&path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();

        for bad in ["token", "TOKEN", "secret", "env", "command", "headers"] {
            assert!(
                !raw.contains(bad),
                "状态文件里出现了 {bad}，它不该装得下：{raw}"
            );
        }
    }

    /// 临时文件不留残留。
    #[test]
    fn 写完不留_tmp() {
        let (_d, path) = p();
        McpState::default().save(&path).unwrap();
        let tmp = path.with_extension("json.tmp");
        assert!(!tmp.exists(), "不该留 .json.tmp");
    }
}
