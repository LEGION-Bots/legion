//! ⭐ **授信名单的 IPC 转发**（#1283）—— 壳里只做「叫 legion-mail 干活 + 转出去」。
//!
//! ## ⚠️ 铁律回顾（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! ⇒ 这个文件里**一行业务判断都没有**：
//!
//! | 这一层干的 | 不干的 |
//! |---|---|
//! | `SeedAddress` → 前端的 `MailContactRow`（形状翻译） | 哪些地址该在名单上（投影在 `legion_mail::trust::seen_addresses`） |
//! | `Result<_, LabelError>` → `Result<_, String>`（格式） | `addr` / `label` 的校验（在 `legion_mail::trust::set_label`） |
//! | `TodoDb::Broken` 的原因原样转出去 | 把坏了装成空列表（**不许**） |
//!
//! ## 三条命令
//!
//! | 前端（camelCase） | Rust（snake_case） | 谁调 |
//! |---|---|---|
//! | `listMailContacts` | [`list_mail_contacts`] | 设置 → 授信名单（挂载时） |
//! | `setMailContactLabel` | [`set_mail_contact_label`] | 设置 → 授信名单（点「保存」） |
//! | `deleteMailContact` | [`delete_mail_contact`] | 设置 → 授信名单（点「删除」） |
//!
//! ⚠️ 前端 `contract.ts` 写 camelCase，`tauri-adapter.ts` 用 `toSnake()` 转成 snake_case。
//! 漏了这步真环境报 `Command not found`，而快通道不报（`pref_cmds.rs` 那条 `prefs_value`
//! 事故，2026-11-10）。
//!
//! ## ⚠️ 改了标什么时候生效
//!
//! **下一封就生效**（不用重启）：`trust::resolve` 在读信路径上每封现算
//! （`read.rs:561` / `:1052`，无缓存）。界面这边写完自己刷新列表即可 —— 不需要
//! 事件推送（agent 工具是只读的，没有第二个写者）。
//!
//! ## ⚠️ 为什么用 `TodoDb`（不是另起一个状态）
//!
//! 一套库一个实例（v6 纪律①）—— `TodoDb` 是那个 `legion.db` 的句柄，名字是历史遗留。
//! 再开一个连接就是两份事实源。

use serde::Serialize;
use tauri::State;

use crate::TodoDb;

// ============ IPC 形状（跟前端 contract.ts 对齐）============

/// ⭐ 授信名单里的一行（IPC 形状）—— 对应前端的 `MailContactRow`。
///
/// ⚠️ 这个 DTO 住在壳里（不是 `legion_mail` 的类型直接 `Serialize`）——
/// 域类型不该为某个下游的命名习惯加 `serde(rename_all)`（跟 `TurnDto` 同一条）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailContactRow {
    /// `Address::key()`（小写归一）—— 去重键，也是 `setMailContactLabel` 认的那个串
    pub addr: String,
    /// 原文（微信 openid 的大小写就靠它）—— 没有原文时是 `null`，界面回落 `addr`
    pub raw: Option<String>,
    /// `"registered"` / `"unknown"` —— 从 `FromTrust` 映射（#1062 只有这两态）
    pub state: &'static str,
    /// 用户给的名字（不是发信人自称的 `from_name`）。`unknown` ⇒ `null`
    pub label: Option<String>,
    /// 备注（用户自己看的）
    pub note: Option<String>,
    /// 最近一封**入站信**的通道（真机上是 `weixin`）；只出站过 / 只在名单里 ⇒ `null`
    pub channel: Option<String>,
    pub received: u32,
    pub sent: u32,
    /// 最近一封（入站或出站）的 `created_at`（UTC RFC3339）；没见过信 ⇒ `null`
    pub last_at: Option<String>,
}

/// `SeenAddress` → 前端那一行。**只翻译，不判断**。
fn row_of(s: legion_mail::trust::SeenAddress) -> MailContactRow {
    use legion_mail::trust::FromTrust;
    let (state, label) = match s.trust {
        FromTrust::Registered { label } => ("registered", Some(label)),
        FromTrust::Unknown => ("unknown", None),
        // ⚠️ 投影已经把 `@legion.local` 剔掉了，`Local` 到不了这一行。
        //    真到了也不能把它说成「登记过」—— 按未登记递出去（不静默编一个 label）。
        FromTrust::Local { .. } => ("unknown", None),
    };
    MailContactRow {
        addr: s.addr,
        raw: s.raw,
        state,
        label,
        note: s.note,
        channel: s.channel,
        received: s.received,
        sent: s.sent,
        last_at: s.last_at,
    }
}

// ============ 三条命令 ============

/// ⭐ 授信名单列表（见过的地址投影 + 各自的标记）。
///
/// ⚠️ **查不了 ≠ 空列表**：`TodoDb::Broken` 的原因、`mail_contact` 表不在、
/// 库报错 —— 一律 `Err(原因)`。前端把它显示成错误态，不渲染成「还没人来过信」。
#[tauri::command]
pub fn list_mail_contacts(db: State<'_, TodoDb>) -> Result<Vec<MailContactRow>, String> {
    list_from_state(&db)
}

/// 从 `TodoDb` 拿连接 —— 抽出来为了不借 tauri `State` 也能单测 `Broken` 那一支。
fn list_from_state(db: &TodoDb) -> Result<Vec<MailContactRow>, String> {
    list_contacts(db.get()?)
}

/// `list_mail_contacts` 的实体 —— 拿 `legion_core::db::Db`，不借 tauri `State` 也能单测。
fn list_contacts(db: &legion_core::db::Db) -> Result<Vec<MailContactRow>, String> {
    legion_mail::trust::seen_addresses(db)
        .map(|rows| rows.into_iter().map(row_of).collect())
        .map_err(|e| e.to_string())
}

/// ⭐ 给名单里一行打上名字（登记）。
///
/// `addr` 必须是列表里那一行的 `addr`（`key()` 形态）；`label` 去空白后不能是空 ——
/// 两条都在 `legion_mail::trust::set_label` 里拒（判据 9），这里只转错误文案。
#[tauri::command]
pub fn set_mail_contact_label(
    db: State<'_, TodoDb>,
    addr: String,
    label: String,
    note: Option<String>,
) -> Result<(), String> {
    set_label_for(db.get()?, &addr, &label, note.as_deref())
}

/// `set_mail_contact_label` 的实体。
fn set_label_for(
    db: &legion_core::db::Db,
    addr: &str,
    label: &str,
    note: Option<&str>,
) -> Result<(), String> {
    legion_mail::trust::set_label(db, addr, label, note).map_err(|e| e.to_string())
}

/// ⭐ 去掉一个人的标（回到「未登记」）。
///
/// ⚠️ 只删那一行标，**不动历史信** —— 那些信照旧在，只是从此显示「未登记」。
#[tauri::command]
pub fn delete_mail_contact(db: State<'_, TodoDb>, addr: String) -> Result<(), String> {
    delete_contact_for(db.get()?, &addr)
}

/// `delete_mail_contact` 的实体。
fn delete_contact_for(db: &legion_core::db::Db, addr: &str) -> Result<(), String> {
    legion_mail::trust::clear_label(db, addr).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::db::Db;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        db
    }

    /// 打标 ⇒ 列表里那行 `registered` + 名字；去掉 ⇒ 回到「未登记」（判据 6）。
    #[test]
    fn set_then_list_then_delete_round_trip() {
        let db = fresh();
        let key = "laopo@qq.com";
        set_label_for(&db, key, "老婆", Some("产品群里的那个")).unwrap();

        let rows = list_contacts(&db).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].addr, key);
        assert_eq!(rows[0].state, "registered");
        assert_eq!(rows[0].label.as_deref(), Some("老婆"));
        assert_eq!(rows[0].note.as_deref(), Some("产品群里的那个"));
        assert_eq!(rows[0].received, 0);
        assert_eq!(rows[0].last_at, None);

        delete_contact_for(&db, key).unwrap();
        let rows = list_contacts(&db).unwrap();
        assert!(rows.is_empty(), "去标之后没有信的人就不在单上了");
    }

    /// 判据 9：非法 `addr` / 没归一的 `addr` / 空 `label` —— 都带着原因回来，不是静默。
    #[test]
    fn bad_input_comes_back_as_a_message() {
        let db = fresh();
        let e = set_label_for(&db, "不是地址", "老婆", None).unwrap_err();
        assert!(e.contains("不是合法地址"), "错误文案要能给人看：{e}");
        let e = set_label_for(&db, "Laopo@QQ.com", "老婆", None).unwrap_err();
        assert!(e.contains("laopo@qq.com"), "要说出该传什么：{e}");
        let e = set_label_for(&db, "laopo@qq.com", "   ", None).unwrap_err();
        assert!(e.contains("名字不能是空"), "{e}");
        // 三次被拒之后名单上一个字都没多
        assert!(list_contacts(&db).unwrap().is_empty());
    }

    /// 判据 10：**查不了 ≠ 空列表** —— 没迁表的内存库要 `Err`，不是 `Ok([])`。
    #[test]
    fn list_errors_instead_of_returning_an_empty_list() {
        let db = Db::open_in_memory().unwrap();
        assert!(
            list_contacts(&db).is_err(),
            "空库不是「没人来过」—— 必须说出为什么查不了"
        );
    }

    /// 判据 10 的另一半：`TodoDb::Broken` 的原因**原样**转出去（不是假装空列表）。
    ///
    /// 李维斯 26001 nit：这一支先前没有单测 —— 只有「没迁表的内存库」那一半。
    /// 李维斯 26007 nit：前缀 `待办不可用：`（`TodoDb::get` 写的）也要钉 —— 只
    /// `contains("disk gone")` 的话，换成「持久化层不可用：」照样绿。
    #[test]
    fn broken_db_reason_reaches_the_caller() {
        let broken = TodoDb::Broken("disk gone".to_string());
        let e = list_from_state(&broken).unwrap_err();
        assert_eq!(e, "待办不可用：disk gone", "要把原因原样带出来：{e}");
    }

    /// IPC 形状：字段名是 camelCase 的 `lastAt`，`state` 是那两个字符串之一。
    /// 前端 `contract.ts` 对不上这个名字时，快通道（mock）不会红 —— 所以钉在这里。
    #[test]
    fn row_serializes_with_the_camel_case_keys_the_contract_expects() {
        let db = fresh();
        set_label_for(&db, "laopo@qq.com", "老婆", None).unwrap();
        let rows = list_contacts(&db).unwrap();
        let v = serde_json::to_value(&rows[0]).unwrap();
        for key in [
            "addr", "raw", "state", "label", "note", "channel", "received", "sent", "lastAt",
        ] {
            assert!(v.get(key).is_some(), "缺字段 {key}：{v}");
        }
        assert_eq!(v["state"], "registered");
        assert_eq!(v["label"], "老婆");
    }
}
