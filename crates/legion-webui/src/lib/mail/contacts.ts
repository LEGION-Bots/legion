/**
 * 授信名单（#1283）——**纯类型 + 两条纯函数**，没有 IPC、没有状态。
 *
 * ## 这张单是什么
 *
 * 投影：**邮局见过**的外部地址（入站发件人 ∪ 出站收件人，按 `Address::key()` 去重），
 * 再并上 `mail_contact` 里已有的行。不是一张要用户手填的表 ——
 * 微信来的是 openid（32 个字符），让人手打一串去「登记」根本不成其为入口。
 *
 * 两态：`registered`（用户给过名字）/ `unknown`（没标过）。**不拦信、不放行出站**
 * （#1062 / #1275）—— 名字只影响那个标记怎么打出来。
 *
 * ⚠️ 真值在 Rust（`legion_mail::trust::seen_addresses`）—— 这里的类型是它的影子，
 * 由 `src-tauri/src/mail_contact_cmds.rs` 的 `MailContactRow` 序列化出来。
 */

/** 行状态 —— 跟 Rust 的 `FromTrust` 对齐（`Local` 不在这一层出现：投影已剔掉 `@legion.local`）。 */
export type MailContactState = "registered" | "unknown";

/** 授信名单里的一行 —— 对应 Rust `mail_contact_cmds::MailContactRow`。 */
export type MailContactRow = {
  /** `Address::key()`（小写归一）—— 写回时要原样传它 */
  addr: string;
  /** 原文（微信 openid 的大小写就靠它）；没有原文时 `null` */
  raw: string | null;
  state: MailContactState;
  /** 用户给的名字（不是发信人自称的 `from_name`）；未登记 ⇒ `null` */
  label: string | null;
  note: string | null;
  /** 最近一封**入站信**的通道（真机上是 `weixin`）；没见过信 ⇒ `null` */
  channel: string | null;
  received: number;
  sent: number;
  /** 最近一封（入站或出站）的 `created_at`（UTC RFC3339）；没见过信 ⇒ `null` */
  lastAt: string | null;
};

/**
 * 界面上显示哪个地址。
 *
 * ⚠️ **有原文就显原文**：微信 openid 大小写敏感（`schema.rs` v7 那段）——
 * 拿 `key()` 显示，用户对照微信里那个人就对不上号。没有原文才回落 `addr`。
 */
export function displayAddr(row: MailContactRow): string {
  return row.raw ?? row.addr;
}

/**
 * 这一行是不是**登记过**。
 *
 * ⚠️ 判据是 `state === "registered"` —— 不是 `label !== null`：
 * 两态是 Rust 算出来的（`trust::resolve`），前端不自己从字段反推。
 */
export function isRegistered(row: MailContactRow): boolean {
  return row.state === "registered";
}
