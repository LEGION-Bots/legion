//! ⭐ **偏好设置的 IPC 转发** —— 壳里只做「叫 core 干活 + 转出去」。
//!
//! 目前只有「回车发送方式」（`submitMode`）。业务在
//! `legion_core::preferences`（含 18 条测试）。
//!
//! ## 为什么单独一个命令对，而不是塞进 hotkeys
//!
//! 两个理由（都是语义上的，不是洁癖）：
//!
//! 1. **`submitMode` 不是键位** —— 四档里 `double-enter` 是「连点 Enter」的语义，
//!    没有对应的组合键。放进 hotkeys 表它就成了一个「没有键的键位」，自相矛盾。
//! 2. **读它的人不同** —— hotkeys 由全局派发器消费；submitMode 由
//!    `MarkdownInput` 内部消费。合成一条命令，两边都得接受自己不关心的字段。
//!
//! ⚠️ 同一处判断标准（跟 `hotkey_cmds` 一致）：**读失败返回 `None`，不抛前端**。
//! 设置读不到就用默认档位（`send`），比让输入框打不出字好得多。

use legion_core::paths::Roots;
use legion_core::preferences::{self, Preferences};

/// 数据根（`~/.legion`）—— 跟 MCP 配置同级。
fn data_root() -> std::path::PathBuf {
    Roots::detect().data().to_path_buf()
}

/// 读偏好设置。
///
/// `null` = 文件不存在 / 坏了 ⇒ 前端全用默认值。
#[tauri::command]
pub fn read_preferences() -> Option<Preferences> {
    match preferences::load(&data_root()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[legion] 偏好设置读取失败，已回退到默认：{e}");
            None
        }
    }
}

/// 写偏好设置。
///
/// `false` = 没存住。⚠️ **前端不该因此报错** —— 内存里已经生效了。
///
/// ## ⚠️⚠️ 参数名叫 `prefs` 而不是 `prefs_value`（2026-11-10 修复）
///
/// `#[tauri::command]` 生成的 wrapper 带 `rename_all = "camelCase"`
/// ⇒ Rust 侧的 `prefs_value` 会期待前端传 **`prefsValue`**。
/// 而契约（`contract.ts`）和调用方传的是 **`prefs`** ⇒ key 对不上
/// ⇒ Tauri 报「missing required key」⇒ `submit-mode` 的 `set()` 里
/// `.catch(() => {})` 把它吞了。
///
/// ### 症状有多静
///
/// · 界面上勾选**立刻生效**（内存里改了）
/// · 但 `~/.legion/preferences.json` **根本没被创建过**（一次都没存成）
/// · 重开应用 ⇒ 又是默认档位 ⇒ 用户报「这玩意儿没有记忆能力」
///
/// ### 为什么快通道 / 单测都抓不到
///
/// mock adapter 的 `writePreferences: async ({ prefs }) => ...`
/// **跟着错的那一侧写的**（它只能对齐契约，看不到 Rust 签名）
/// ⇒ mock 与前端互相印证、一致地错，测试全绿。
///
/// ### 为什么改成单词而不是把前端改成 `prefsValue`
///
/// 单词没有大小写转换环节 ⇒ **这个坑从结构上不存在**。
/// 同一个文件里的 `write_hotkeys(bindings)` 就是先例（它一直是好的）。
#[tauri::command]
pub fn write_preferences(prefs: Preferences) -> bool {
    match preferences::save(&data_root(), &prefs) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[legion] 偏好设置保存失败（本次生效，重启后会丢）：{e}");
            false
        }
    }
}

/// ⭐ **设置 MCP attach 的 TTL**（#1135）—— `null` = **永久不摘**（默认）。
///
/// # 为什么需要一条专用命令（`read/write_preferences` 已经在了）
///
/// 前端**不许**自己拼一份 `Preferences` 再 `write_preferences`：
/// 那样要先把整份读上来、改一个字段、再整份写回去 —— 两次 IPC 之间有漂移窗口，
/// 而且别的 agent 进程刚写过的东西会被这份旧快照覆盖。
/// 同一个判据见 `set_user_idle_threshold`（在场阈值）。
///
/// # ⚠️ 只有**一个**写入入口
///
/// 消费侧（`workbench_refresh`）**每 turn 现读盘** ⇒ 改完下一个 turn 就生效，
/// 不需要重启，也不需要另写一份内存态 —— **没有第二份就没有能漂的东西**。
///
/// # ⚠️ 读不出来时**拒绝写入**，不要拿默认值覆盖
///
/// 这个文件里可能还有用户的其它设置（`submitMode` / 在场阈值 / 各种开关）。
/// 如果 `load` 失败就用 `Preferences::default()` 接着写，等于**把手改坏的文件
/// 整份抹掉**，而用户只是点了一下 TTL 档位。
/// ⇒ 宁可这次改不成，也不静默毁掉别的设置。
///
/// # 返回值
///
/// 落盘后的**实际值**（`null` = 永久）。前端拿它回写显示，不自己猜。
#[tauri::command]
pub fn set_mcp_attach_ttl_secs(secs: Option<u64>) -> Result<Option<u64>, String> {
    let root = data_root();
    let mut prefs = match preferences::load(&root) {
        Ok(Some(p)) => p,
        // 文件不存在 / 空 —— 新装或用户从没改过任何设置，从默认起步是安全的
        Ok(None) => Preferences::default(),
        Err(e) => {
            return Err(format!(
                "preferences.json 读不出来，这次没有写入（免得用默认值把你的其它设置覆盖掉）：{e}"
            ))
        }
    };
    prefs.mcp_attach_ttl_secs = secs;
    preferences::save(&root, &prefs)?;
    Ok(prefs.mcp_attach_ttl_secs)
}

/// ⭐ **agent turn 结束系统通知开关**（2026-12-21）。
///
/// # ⚠️ 只有一个写入入口
///
/// 前端不许自己拼一份 `Preferences` 再 `writePreferences` —— 同 `setMcpAttachTtlSecs`。
///
/// # ⚠️ 读不出来时**拒绝写入**
///
/// 这个文件里可能还有用户的其它设置。`load` 失败就拿默认值接着写 =
/// 把手改坏的文件整份抹掉。宁可这次改不成，也不静默毁掉别的设置。
///
/// # 返回值
///
/// 落盘后的**实际值**：`null` = 没设过（= 默认开）；`true` / `false` = 显式选择。
/// 前端拿它回写显示，不自己猜。
#[tauri::command]
pub fn set_notify_on_done(enabled: Option<bool>) -> Result<Option<bool>, String> {
    let root = data_root();
    let mut prefs = match preferences::load(&root) {
        Ok(Some(p)) => p,
        Ok(None) => Preferences::default(),
        Err(e) => {
            return Err(format!(
                "preferences.json 读不出来，这次没有写入（免得用默认值把你的其它设置覆盖掉）：{e}"
            ))
        }
    };
    prefs.notify_on_done = enabled;
    preferences::save(&root, &prefs)?;
    Ok(prefs.notify_on_done)
}

/// ⭐ **消息附件缓存超时清理**的档位（`mailAttachKeepDays`，#1678 C2）。
///
/// # ⚠️ 只有一个写入入口
///
/// 前端不许自己拼一份 `Preferences` 再 `writePreferences` —— 同 `setMcpAttachTtlSecs`。
///
/// # ⚠️ 读不出来时**拒绝写入**
///
/// 这个文件里可能还有用户的其它设置。`load` 失败就拿 `Preferences::default()`
/// 接着写 = 把手改坏的文件**整份抹掉**，而用户只是点了一下档位。
/// ⇒ 宁可这次改不成，也不静默毁掉别的设置。
///
/// # 返回值
///
/// 落盘后的**实际值**：`null` = 没设过（泵按缺省 **30 天**）；`0` = **永不清理**。
/// 前端拿它回写显示，不自己猜。
#[tauri::command]
pub fn set_mail_attach_keep_days(days: Option<u64>) -> Result<Option<u64>, String> {
    apply_mail_attach_keep_days(&data_root(), days)
}

/// `set_mail_attach_keep_days` 的实体 —— 抽出来是为了能用临时目录单测（判据 9）。
fn apply_mail_attach_keep_days(
    root: &std::path::Path,
    days: Option<u64>,
) -> Result<Option<u64>, String> {
    let mut prefs = match preferences::load(root) {
        Ok(Some(p)) => p,
        // 文件不存在 / 空 —— 新装或用户从没改过任何设置，从默认起步是安全的
        Ok(None) => Preferences::default(),
        Err(e) => {
            return Err(format!(
                "preferences.json 读不出来，这次没有写入（免得用默认值把你的其它设置覆盖掉）：{e}"
            ))
        }
    };
    prefs.mail_attach_keep_days = days;
    preferences::save(root, &prefs)?;
    Ok(prefs.mail_attach_keep_days)
}

/// ⭐ **电脑操控活跃检测的阈值**（`desktopActivityTtlSecs`，#1688）。
///
/// 跟 `set_mcp_attach_ttl_secs` 同一条路子（一个入口、`load` 失败就拒绝写入），多一步：
/// **写进内存里那一份**（`legion_core::desktop_activity::set_ttl_secs`）——
/// 执行体（`desktop_tool` 的拒门）不读盘、只读内存 ⇒ 「改档位当次生效」全靠这一次写入。
///
/// ⚠️ 只认五档（`TTL_OPTIONS`）：传别的值直接拒（不静默夹到最近档）。
///
/// # 返回值
///
/// 落盘后的**实际值**（秒）。前端拿它回写显示，不自己猜。
#[tauri::command]
pub fn set_desktop_activity_ttl_secs(secs: u64) -> Result<u64, String> {
    apply_desktop_activity_ttl_secs(&data_root(), secs)
}

/// `set_desktop_activity_ttl_secs` 的实体 —— 抽出来为了能用临时目录单测。
fn apply_desktop_activity_ttl_secs(root: &std::path::Path, secs: u64) -> Result<u64, String> {
    if !legion_core::desktop_activity::TTL_OPTIONS.contains(&secs) {
        return Err(format!(
            "不是合法档位：{secs}（只有 5 / 10 / 20 / 30 / 60 秒）"
        ));
    }
    let mut prefs = match preferences::load(root) {
        Ok(Some(p)) => p,
        // 文件不存在 / 空 —— 新装或用户从没改过任何设置，从默认起步是安全的
        Ok(None) => Preferences::default(),
        Err(e) => {
            return Err(format!(
                "preferences.json 读不出来，这次没有写入（免得用默认值把你的其它设置覆盖掉）：{e}"
            ))
        }
    };
    prefs.desktop_activity_ttl_secs = Some(secs);
    preferences::save(root, &prefs)?;
    // ⚠️ 落盘成功后才写内存 —— 反了就会出现「界面显示改了、其实没存下」。
    legion_core::desktop_activity::set_ttl_secs(secs);
    Ok(secs)
}

/// ⭐ **工作签名**（2026-12-26）—— 用户自己写的一句话，给它写盘。
///
/// 空串 / 全空白 = **清掉**（落成 `None`，不是空串）—— 感知那边就不注入了。
///
/// # ⚠️ 只有一个写入入口
///
/// 前端不许自己拼一份 `Preferences` 再 `writePreferences` —— 同 `setMailAttachKeepDays`。
/// 归一（去空白、压行、截断）也在 Rust 这边做（`normalize_work_signature`）—— 前端的 maxlength 只是提前拦一道。
///
/// # 返回值
///
/// 落盘后的**实际值**：`null` = 没设（被清掉）；否则是归一后的文本。前端拿它回写显示。
#[tauri::command]
pub fn set_work_signature(signature: String) -> Result<Option<String>, String> {
    apply_set_work_signature(&data_root(), &signature)
}

/// `set_work_signature` 的实体 —— 抽出来为了能用临时目录单测。
fn apply_set_work_signature(
    root: &std::path::Path,
    signature: &str,
) -> Result<Option<String>, String> {
    let mut prefs = match preferences::load(root) {
        Ok(Some(p)) => p,
        Ok(None) => Preferences::default(),
        Err(e) => {
            return Err(format!(
                "preferences.json 读不出来，这次没有写入（免得用默认值把你的其它设置覆盖掉）：{e}"
            ))
        }
    };
    let normalized = preferences::normalize_work_signature(signature);
    prefs.work_signature = normalized.clone();
    preferences::save(root, &prefs)?;
    Ok(normalized)
}

/// ⭐ **工作签名的备选列表**（2026-12-26）—— 用户在弹窗里自己加减的那一列，整份写盘。
///
/// 空列表也存（`Some(vec![])`）—— 「我把列表删光了」是一个真实选择，
/// 不能变成 `None`（那会悄悄变回内置默认）。
///
/// # 返回值
///
/// 落盘后的**实际值**（归一后：去空、去重、限条数）。前端拿它回写显示。
#[tauri::command]
pub fn set_work_signature_presets(presets: Vec<String>) -> Result<Vec<String>, String> {
    apply_set_work_signature_presets(&data_root(), &presets)
}

/// `set_work_signature_presets` 的实体 —— 同 `apply_set_work_signature`。
fn apply_set_work_signature_presets(
    root: &std::path::Path,
    presets: &[String],
) -> Result<Vec<String>, String> {
    let mut prefs = match preferences::load(root) {
        Ok(Some(p)) => p,
        Ok(None) => Preferences::default(),
        Err(e) => {
            return Err(format!(
                "preferences.json 读不出来，这次没有写入（免得用默认值把你的其它设置覆盖掉）：{e}"
            ))
        }
    };
    let normalized = preferences::normalize_work_signature_presets(presets);
    prefs.work_signature_presets = Some(normalized.clone());
    preferences::save(root, &prefs)?;
    Ok(normalized)
}

#[cfg(test)]
mod work_signature_ipc_tests {
    use super::{apply_set_work_signature, apply_set_work_signature_presets};
    use legion_core::preferences;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("legion-pref-sig-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 写进去什么读回来就是什么；空串 = 清掉（落 `None`），不是落一个空串。
    #[test]
    fn 签名写完能读回_清掉是_none() {
        let root = tmp_root("sig");
        assert_eq!(
            apply_set_work_signature(&root, "  生病难受中 ").unwrap(),
            Some("生病难受中".to_string())
        );
        assert_eq!(
            preferences::load(&root).unwrap().unwrap().work_signature,
            Some("生病难受中".to_string())
        );

        assert_eq!(apply_set_work_signature(&root, "   ").unwrap(), None);
        assert_eq!(
            preferences::load(&root).unwrap().unwrap().work_signature,
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 备选列表：归一后落盘；空列表 = `Some(vec![])`（不是 `None` —— 那会变回内置默认）。
    #[test]
    fn 备选列表落盘_空列表不变成_none() {
        let root = tmp_root("presets");
        let got = apply_set_work_signature_presets(
            &root,
            &[" 在忙 ".to_string(), "".to_string(), "在忙".to_string()],
        )
        .unwrap();
        assert_eq!(got, vec!["在忙".to_string()]);
        assert_eq!(
            preferences::load(&root)
                .unwrap()
                .unwrap()
                .work_signature_presets,
            Some(vec!["在忙".to_string()])
        );

        assert_eq!(
            apply_set_work_signature_presets(&root, &[]).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            preferences::load(&root)
                .unwrap()
                .unwrap()
                .work_signature_presets,
            Some(vec![]),
            "空列表要存成 Some([]) —— 存成 None 就变回内置默认了"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 读不出来时拒绝写入，盘上的文件一个字节都不动。
    #[test]
    fn 文件坏了就拒写() {
        let root = tmp_root("broken");
        let p = preferences::path(&root);
        std::fs::write(&p, "{ 这不是 json").unwrap();
        assert!(apply_set_work_signature(&root, "在忙").is_err());
        assert!(apply_set_work_signature_presets(&root, &["在忙".to_string()]).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ 这不是 json");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod desktop_activity_ttl_ipc_tests {
    use super::apply_desktop_activity_ttl_secs;
    use legion_core::preferences;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("legion-pref-dact-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 返回值 = 落盘后的实际值；而且**内存里那份 TTL 也改了**（当次生效）。
    #[test]
    fn 写了盘也写了内存() {
        let root = tmp_root("ok");
        assert_eq!(apply_desktop_activity_ttl_secs(&root, 10).unwrap(), 10);
        assert_eq!(
            preferences::load(&root)
                .unwrap()
                .unwrap()
                .desktop_activity_ttl_secs,
            Some(10)
        );
        assert_eq!(
            legion_core::desktop_activity::ttl_secs(),
            10,
            "没写内存 ⇒ 改档位不是当次生效"
        );
        legion_core::desktop_activity::set_ttl_secs(
            legion_core::desktop_activity::DEFAULT_TTL_SECS,
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 不在五档里的值直接拒（不静默夹到最近档），也不改盘。
    #[test]
    fn 非法档位拒掉() {
        let root = tmp_root("bad");
        let err = apply_desktop_activity_ttl_secs(&root, 7).unwrap_err();
        assert!(err.contains("不是合法档位"), "{err}");
        assert!(
            preferences::load(&root).unwrap().is_none(),
            "拒了就不该写盘"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod mail_keep_days_ipc_tests {
    use super::apply_mail_attach_keep_days;
    use legion_core::preferences;

    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("legion-pref-mkd-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 判据 9：返回值 = **落盘后的实际值**（写进去什么，读回来就是什么）。
    #[test]
    fn returns_what_actually_landed() {
        let root = tmp_root("ok");
        assert_eq!(
            apply_mail_attach_keep_days(&root, Some(90)).unwrap(),
            Some(90)
        );
        assert_eq!(
            preferences::load(&root)
                .unwrap()
                .unwrap()
                .mail_attach_keep_days,
            Some(90),
            "返回值和盘上不一致 —— 前端会显示一个没生效的数"
        );

        // 0 = 永不清理，必须原样落盘（不是 None / 不是 30）
        assert_eq!(
            apply_mail_attach_keep_days(&root, Some(0)).unwrap(),
            Some(0)
        );
        assert_eq!(
            preferences::load(&root)
                .unwrap()
                .unwrap()
                .mail_attach_keep_days,
            Some(0)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 判据 9：读不出来时**拒绝写入**，盘上的文件一个字节都不动。
    #[test]
    fn refuses_to_write_when_the_file_is_unreadable() {
        let root = tmp_root("broken");
        let p = preferences::path(&root);
        std::fs::write(&p, "{ 这不是 json").unwrap();

        let err = apply_mail_attach_keep_days(&root, Some(7)).unwrap_err();
        assert!(err.contains("没有写入"), "错误要说清没写：{err}");
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "{ 这不是 json",
            "拒绝写入却改了文件（用默认值把手改坏的文件覆盖了）"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 李维斯 25922 nit：`None`（清回缺省 = 30 天）也要走一遍。
    ///
    /// ⚠️ 它跟 `Some(0)`（永不清理）不是一回事 —— 落成 0 就是「从此再也不烧」。
    #[test]
    fn clearing_back_to_default_is_not_zero() {
        let root = tmp_root("clear");
        assert_eq!(
            apply_mail_attach_keep_days(&root, Some(90)).unwrap(),
            Some(90)
        );
        assert_eq!(apply_mail_attach_keep_days(&root, None).unwrap(), None);
        assert_eq!(
            preferences::load(&root)
                .unwrap()
                .unwrap()
                .mail_attach_keep_days,
            None,
            "清回缺省却落成了另一个值（0 = 永不清理，会再也烧不起来）"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
