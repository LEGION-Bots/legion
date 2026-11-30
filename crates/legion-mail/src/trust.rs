//! **授信** —— 「这个发信人是谁，我信他到哪一步」。
//!
//! # 一句话
//!
//! 三态：**家里人 / 已经登记过的外面人 / 不认识的人**。只标，不拦。
//!
//! # 这不是白名单
//!
//! #1062 定的口径是**授信名单**，不是白名单：
//!
//! | | 登记了 | 没登记 |
//! |---|---|---|
//! | 收信 | ✅ | ✅ **照收** |
//! | 叫醒 | ✅ | ✅ **照叫** |
//! | 打得出来那个标记 | `Registered` | `Unknown` |
//!
//! 入站**不做拒绝**。理由是不对称：
//!
//! | 方向 | 拦了会怎样 |
//! |---|---|
//! | 入站 | 退信且**不提示**，发信人根本不知道有信来过 |
//! | 出站 | `PublicNotAllowed` 当场报错，agent 立刻知道 |
//!
//! **叫醒不构成危害，发出去才有危害。** 所以「陌生人能叫醒我、但回不出去」
//! 现在就成立，不需要这里加任何东西 —— 出站闸在 [`crate::outbound`]。
//!
//! # 唯一一条硬编码规则：`legion.local` 恒可信
//!
//! ⚠️ **判据必须写 `domain() == "legion.local"`，不能写 `is_local()`。**
//!
//! [`Scope::Local`](crate::Scope) 认的是**整个 `*.local`**：
//!
//! | 地址 | `scope` | 谁发的 |
//! |---|---|---|
//! | `xiaoyue@legion.local` | `Local` | 进程内 `post()` |
//! | `xuan@weixin.local` | **`Local`** | **微信 adapter 的正常来信** |
//!
//! 拿 `is_local()` 当判据 ⇒ 每一条微信来信都会被记成「家里人」，
//! 也就是**把最该被审视的那一层直接升成可信**。#1147 在入站闸门上栽过一次
//! （实测红了 9 条），这里不重犯。
//!
//! 顺带排除另一种写法：`*.legion.local`（带子域）**不存在** ——
//! [`Address::parse`](crate::Address::parse) 对 `a@b.c.local` 直接报
//! `NestedChannel`。本地通道只有一层，所以 `legion.local` 就是一个元素，
//! 不是一个通配的家族。
//!
//! # `from_name` 永远不参与
//!
//! 发信人**自称**的名字（`from_name`）可以随便写，`From: 煊哥` 谁都能填。
//! 它只用来给人看（「对方自称张三，未登记」），**不参与任何判断**。
//! 这条有测试盯着（`from_name_never_affects_trust`）。
//!
//! # 标记在读取时算，不在落库时存
//!
//! `label` 会变。今天把某人从「陌生人」登记成「老婆」，
//! **昨天那封信也显示「老婆」** —— 这是故意的（单一真相）。
//!
//! ⚠️ 代价必须写明：**这个 label 是「现在」的判断，不是「当时」的判断。**
//! 将来拿历史信的 label 当「我当时就知道他是谁」的证据，是错的。
//! 要把「当时的判断」留下来，得另外存一份快照，那是另一个决定 —— 现在没做。

use rusqlite::Connection;

use crate::{Address, Channel};

/// 这张表的名字 —— 也只在 SQL 里出现一次。
pub const CONTACT_TABLE: &str = "mail_contact";

/// 「这个人是谁、我信他到哪一步」。
///
/// # ⚠️ 为什么不是 `Option<String>`
///
/// 塌成 `Option` 之后，「家里人」和「登记过的外面人」就都变成了
/// `Some(label)` —— 而这两件事的**根据完全不同**：
///
/// | 态 | 根据 | 会说谎吗 |
/// |---|---|---|
/// | `Local` | 地址域恒可信（硬编码） | 不会（#1147 挡住了 adapter 伪造） |
/// | `Registered` | 用户手工登记过 | 会（用户可能登记错人） |
/// | `Unknown` | 查无此人 | — |
///
/// 合成一个值以后，想再问「这条可信标记是系统给的还是用户给的」就只能靠猜。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FromTrust {
    /// 家里人 —— `x@legion.local`。`agent` 是 local part。
    Local { agent: String },
    /// 外面的人，用户在 `mail_contact` 里登记过。`label` 是**用户给的名字**。
    Registered { label: String },
    /// 不认识 —— 没登记、也不是家里人。**照收照叫醒**，只是标出来。
    Unknown,
}

impl FromTrust {
    /// 是不是「自己人」（家里人 **或** 登记过的）。
    ///
    /// ⚠️ 这个名字故意不叫 `trusted()` —— 「可信」在 #1062 里已经是一个
    /// **具体判断**（登记＝可信），这里回答的是更粗的一件事：
    /// 「我要不要把这个发信人当陌生的」。
    pub fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// 给人看的一句话。`Unknown` 必须显式说出来 —— 那才是这个字段存在的理由。
    ///
    /// | 态 | 渲染 |
    /// |---|---|
    /// | `Local` | `家里人：xiaoyue` |
    /// | `Registered` | `登记：老婆` |
    /// | `Unknown` | `未登记` |
    pub fn label(&self) -> String {
        match self {
            Self::Local { agent } => format!("家里人：{agent}"),
            Self::Registered { label } => format!("登记：{label}"),
            Self::Unknown => "未登记".to_string(),
        }
    }
}

impl std::fmt::Display for FromTrust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

/// 算一个地址的授信态。**纯读，零副作用，永不失败。**
///
/// # 顺序是有意的
///
/// 先判 `legion.local`（纯内存，一次字符串比较），再查表。
/// 家里人占绝大多数调用（agent 互通），让它永远不碰磁盘。
///
/// # 为什么永不失败
///
/// 它坐在**读信路径**上（`inbox` / `pending` → 渲染摘要）。
/// 让它报错 ⇒ 登记表一出问题就**整封读不出来**，而 #1062 的 E 条要求
/// 「表不存在也要降级成 `Unknown`，不 panic 也不整封拒收」。
///
/// ⇒ 所以所有查询失败一律降级成 `Unknown`（**不信**是安全方向：
/// 最差把熟人当陌生人，反过来才是灾难）。
///
/// ⚠️ **代价必须写明：这个函数把「查不了」和「不认识他」抹成了同一个值。**
/// 谁想看见区别，调 [`resolve_checked`] —— 它把两种失败分成 `NoTable` 和 `Db`。
/// 现在没有任何生产代码调它（读信路径不该为诊断失败），它留给下一步：
/// 设置页 / 健康检查要知道「登记表到底跑起来了没有」，只能靠它。
pub fn resolve(conn: &Connection, addr: &Address) -> FromTrust {
    // ⚠️ `resolve_checked` 唯一的失败来源是查表；域判断那支永不报错
    resolve_checked(conn, addr).unwrap_or(FromTrust::Unknown)
}

/// 同 [`resolve`]，但**把失败分开报**。
///
/// # 为什么两种失败要分开
///
/// | `TrustError` | 意味着 | 该谁管 |
/// |---|---|---|
/// | `NoTable` | `mail_contact` 不在 —— 迁移没跑过 / 库是旧的 | **不是 bug**，降级就对 |
/// | `Db(..)` | 表在，但查不了 —— 列名改了 / 库损坏 | **是 bug**，静默降级会变成「所有人都未登记」 |
///
/// 合成一种的话，（b）的症状就是「登记了却不生效」而没有任何报错 ——
/// 那是我今天已经记过三次的那类失败：**把「查不到」编码成「没问题」**。
///
/// ⚠️ 它按**错误消息**（`no such table`）判，不按 `ErrorCode` ——
/// rusqlite 把 `SQLITE_ERROR` 同时用于「没有这张表」和一大票语法/约束问题，
/// 拿错误码当判据 ⇒ 任何 SQL 写错都会被误归成「表不存在」。
pub fn resolve_checked(conn: &Connection, addr: &Address) -> Result<FromTrust, TrustError> {
    // ⚠️ `domain()` 比较，**不是** `is_local()` —— 见模块文档那张表
    if addr.domain() == Channel::LEGION_DOMAIN {
        return Ok(FromTrust::Local {
            agent: addr.local_part().to_string(),
        });
    }

    let sql = format!("SELECT label FROM {CONTACT_TABLE} WHERE addr = ?1");
    let mut stmt = conn.prepare(&sql).map_err(|e| {
        if is_no_table(&e) {
            TrustError::NoTable
        } else {
            TrustError::Db(e.to_string())
        }
    })?;

    let key = addr.key();
    match stmt.query_row([key.as_str()], |r| r.get::<_, String>(0)) {
        Ok(label) => Ok(FromTrust::Registered { label }),
        // 表在、人不在 —— 这是「不认识他」，不是错误
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(FromTrust::Unknown),
        Err(e) => Err(TrustError::Db(e.to_string())),
    }
}

/// 查授信态时的两种失败。**不许合成一种** —— 见 [`resolve_checked`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustError {
    /// `mail_contact` 不在。迁移没跑过 / 库是旧的 —— **预期状态，不是 bug**。
    NoTable,
    /// 表在，但查不了。代码和库对不上 —— **这是 bug**。
    Db(String),
}

impl std::fmt::Display for TrustError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTable => write!(
                f,
                "{} 表不在（迁移没跑过 / 库是旧的）—— 所有人都会是「未登记」",
                CONTACT_TABLE
            ),
            Self::Db(e) => write!(f, "{} 查不了：{e}", CONTACT_TABLE),
        }
    }
}

/// `no such table: mail_contact`
fn is_no_table(e: &rusqlite::Error) -> bool {
    let msg = e.to_string();
    msg.contains("no such table") && msg.contains(CONTACT_TABLE)
}

// ─────────────────────── 登记（写侧） ───────────────────────

/// 往名单里加一个人 / 改一个人的名字。
///
/// 没有界面之前，代码和手工 SQL 都走这一个入口 ——
/// 两份实现迟早漂，而「漂了」的表现是**登记了却还是显示未登记**。
pub fn remember(
    conn: &Connection,
    addr: &Address,
    label: &str,
    note: Option<&str>,
    at: &str,
) -> rusqlite::Result<()> {
    let sql = format!(
        "INSERT INTO {CONTACT_TABLE} (addr, label, note, created_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(addr) DO UPDATE SET label = excluded.label, note = excluded.note"
    );
    conn.execute(&sql, rusqlite::params![addr.key(), label, note, at])?;
    Ok(())
}

/// 从名单里去掉一个人。
///
/// ⚠️ 只删这一行，**不动历史信** —— 那些信照旧在，只是从此显示「未登记」。
/// 历史信里没有存快照（见模块文档「标记在读取时算」）。
pub fn forget(conn: &Connection, addr: &Address) -> rusqlite::Result<usize> {
    let sql = format!("DELETE FROM {CONTACT_TABLE} WHERE addr = ?1");
    conn.execute(&sql, [addr.key()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::migrate;
    use legion_core::db::Db;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn a(s: &str) -> Address {
        Address::parse(s).unwrap()
    }

    /// 三种态各一条，且**互不相等** —— 塌成一个值的回归会在这里红。
    #[test]
    fn three_states_are_distinct() {
        let db = fresh();
        db.with(|c| {
            remember(c, &a("laopo@qq.com"), "老婆", None, "2026-11-27T00:00:00Z").unwrap();
            assert_eq!(
                resolve(c, &a("xiaoyue@legion.local")),
                FromTrust::Local {
                    agent: "xiaoyue".to_string()
                }
            );
            assert_eq!(
                resolve(c, &a("laopo@qq.com")),
                FromTrust::Registered {
                    label: "老婆".to_string()
                }
            );
            assert_eq!(resolve(c, &a("stranger@qq.com")), FromTrust::Unknown);
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 这条是模块文档那张表的护栏：`*.local` 里**只有 `legion.local` 恒可信**。
    ///
    /// 微信 adapter 的来信域是 `weixin.local`，`Scope::Local` 但**不是家里人**。
    /// 判据写成 `is_local()` ⇒ 这里第一行就红（家人 → Unknown 是错的方向，
    /// 真错的更严重：陌生人被升成家里人）。
    #[test]
    fn only_legion_local_counts_as_family() {
        let db = fresh();
        db.with(|c| {
            assert!(
                matches!(
                    resolve(c, &a("xiaoyue@legion.local")),
                    FromTrust::Local { .. }
                ),
                "legion.local 必须是家里人"
            );
            assert_eq!(
                resolve(c, &a("xuan@weixin.local")),
                FromTrust::Unknown,
                "weixin.local 不是家里人 —— 拿 is_local() 当判据就会把它升成 Local"
            );
            assert_eq!(
                resolve(c, &a("someone@fake.local")),
                FromTrust::Unknown,
                "任何别的 *.local 都不是家里人"
            );
            Ok(())
        })
        .unwrap();
    }

    /// E：表不存在 ⇒ 全 `Unknown`，不 panic、不拒收。
    #[test]
    fn missing_table_degrades_to_unknown() {
        let db = Db::open_in_memory().unwrap();
        // 故意**不跑** migrate：模拟「迁移没执行 / 库是旧的」
        db.with(|c| {
            assert_eq!(
                resolve(c, &a("laopo@qq.com")),
                FromTrust::Unknown,
                "表不存在时必须降级成 Unknown"
            );
            // 家里人那条不查表，所以表不在也照样认得出来
            assert!(matches!(
                resolve(c, &a("xiaoyue@legion.local")),
                FromTrust::Local { .. }
            ));
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 「表不在」和「表坏了」**必须分得开**。
    ///
    /// `resolve` 把两者抹成同一个 `Unknown`（读信路径不该为诊断失败）——
    /// 那正是为什么要有 `resolve_checked`。
    ///
    /// 判据：造一张**叫 `mail_contact` 但没有 `label` 列**的表。
    /// 这时 `resolve_checked` 必须是 `Db(..)`（bug），**不是 `NoTable`**（老库）。
    /// 两者都降级成 `Unknown` 的话，症状是「所有人都未登记」而没有一行报错。
    #[test]
    fn checked_distinguishes_no_table_from_broken_table() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            // (a) 表根本不在
            assert_eq!(
                resolve_checked(c, &a("laopo@qq.com")),
                Err(TrustError::NoTable),
                "表不在 ⇒ NoTable（预期状态）"
            );

            // (b) 表在，但形状对不上
            c.execute("CREATE TABLE mail_contact (x TEXT)", [])?;
            match resolve_checked(c, &a("laopo@qq.com")) {
                Err(TrustError::Db(_)) => {}
                other => panic!("表坏了必须是 Db(..)，实际：{other:?}"),
            }
            Ok(())
        })
        .unwrap();
    }

    /// 家里人那条**不查表** —— 表坏了也照样认得出来。
    ///
    /// 判据是「故障面不会传导」：登记表挂了不该把家里人降成陌生人。
    /// （`resolve` 里那一段在 `resolve_checked` 的**前面**，这条守着顺序。）
    #[test]
    fn broken_table_does_not_affect_family() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            c.execute("CREATE TABLE mail_contact (x TEXT)", [])?;
            assert_eq!(
                resolve(c, &a("xuan@legion.local")),
                FromTrust::Local {
                    agent: "xuan".to_string()
                },
                "登记表坏了不该把家里人降成陌生人"
            );
            Ok(())
        })
        .unwrap();
    }

    /// #1062：`from_name` **永远不参与**可信判断。
    ///
    /// 判据是结构性的：`resolve` 的签名里根本没有 `from_name` 这一项。
    /// 这条测试守的是「将来有人给它加一个参数」。
    #[test]
    fn from_name_never_affects_trust() {
        let db = fresh();
        db.with(|c| {
            // 自称煊哥的陌生地址 —— 依然是 Unknown
            assert_eq!(resolve(c, &a("someone@qq.com")), FromTrust::Unknown);
            // 而真正家里人的名字不是自称来的，是地址域来的
            assert_eq!(
                resolve(c, &a("xuan@legion.local")),
                FromTrust::Local {
                    agent: "xuan".to_string()
                }
            );
            Ok(())
        })
        .unwrap();
    }

    /// 改 label 之后，**老地址立刻显示新名字** —— C1「单一真相」。
    ///
    /// ⚠️ 这条同时钉住了代价：历史信也显示新 label。
    /// 想要「当时的判断」就必须另存快照，那是另一个决定。
    #[test]
    fn label_change_is_visible_immediately() {
        let db = fresh();
        db.with(|c| {
            let addr = a("someone@qq.com");
            remember(c, &addr, "某个人", None, "2026-11-27T00:00:00Z").unwrap();
            assert_eq!(
                resolve(c, &addr),
                FromTrust::Registered {
                    label: "某个人".to_string()
                }
            );
            remember(c, &addr, "老婆", Some("改成真的了"), "2026-11-27T01:00:00Z").unwrap();
            assert_eq!(
                resolve(c, &addr),
                FromTrust::Registered {
                    label: "老婆".to_string()
                },
                "改名字必须立刻生效（读取时算，不是落库快照）"
            );
            Ok(())
        })
        .unwrap();
    }

    /// `remember` 是 upsert，不是 insert —— 第二次登记同一个地址不该报错。
    #[test]
    fn remember_is_upsert() {
        let db = fresh();
        db.with(|c| {
            let addr = a("someone@qq.com");
            remember(c, &addr, "A", None, "2026-11-27T00:00:00Z").unwrap();
            remember(c, &addr, "B", None, "2026-11-27T00:00:00Z").unwrap();
            let n: i64 = c.query_row("SELECT COUNT(*) FROM mail_contact", [], |r| r.get(0))?;
            assert_eq!(n, 1, "同一个地址只该有一行");
            Ok(())
        })
        .unwrap();
    }

    /// 去掉登记之后回到 `Unknown`，历史行（那封信）不受影响。
    #[test]
    fn forget_returns_to_unknown() {
        let db = fresh();
        db.with(|c| {
            let addr = a("someone@qq.com");
            remember(c, &addr, "某人", None, "2026-11-27T00:00:00Z").unwrap();
            assert!(resolve(c, &addr).is_known());
            assert_eq!(forget(c, &addr).unwrap(), 1);
            assert_eq!(resolve(c, &addr), FromTrust::Unknown);
            // 再删一次：0 行，不报错
            assert_eq!(forget(c, &addr).unwrap(), 0);
            Ok(())
        })
        .unwrap();
    }

    /// `label()` 三种**态**都要说人话，而且 `Unknown` **必须是显式的**。
    ///
    /// ⚠️ 名字曾经叫 `label_renders_all_three` —— 那个名字把两件事撞在一起了：
    /// 这里验的是**三个变体**的 Display，不是「名单里三行同 label」。后者见
    /// [`same_label_three_rows_all_resolve_to_it`]。改名的理由跟 #1062 判据③ 有关：
    /// 旧名字让人（包括本文件作者）读成「判据③ 已经测了」，实际没有。
    #[test]
    fn label_renders_three_states() {
        assert_eq!(
            FromTrust::Local {
                agent: "xiaoyue".into()
            }
            .label(),
            "家里人：xiaoyue"
        );
        assert_eq!(
            FromTrust::Registered {
                label: "老婆".into()
            }
            .label(),
            "登记：老婆"
        );
        assert_eq!(FromTrust::Unknown.label(), "未登记");
    }

    /// **同一人的多个账号 = 多行同 label。** 不需要 person 表、不需要 group。
    ///
    /// 这是 #1062 判据③ 的载体：「同一 label 三行 ⇒ 三条消息都 `Registered { label: "老婆" }`」。
    ///
    /// 修之前这条**没有测试**，而名字撞车掩盖了这一点（`label_renders_all_three`
    /// 看着像覆盖了「三行」，实际测的是三个变体）。占上一条测试的旧名在这里被改掉了。
    ///
    /// 三个地址必须真的不同人：不同通道、不同域。
    /// 只靠 `addr` 是主键这一条结构事实是不够的 —— 那只能证明「能存三行」，
    /// 证明不了「三行读回来都是那个人」。
    #[test]
    fn same_label_three_rows_all_resolve_to_it() {
        let db = fresh();
        db.with(|c| {
            let wx = a("o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat");
            let qq = a("laopo@qq.com");
            let wk = a("laopo@weixin.local");
            for addr in [&wx, &qq, &wk] {
                remember(c, addr, "老婆", None, "2026-11-27T00:00:00Z").unwrap();
            }

            // 三行真的都在（没有因为 label 相同被去重/覆盖）
            let n: i64 = c
                .query_row(&format!("SELECT COUNT(*) FROM {CONTACT_TABLE}"), [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(n, 3, "三行同 label 必须都存下来，不能被 label 去重");

            // 三条读回来都指向同一个人，但**地址各自保真**
            for addr in [&wx, &qq, &wk] {
                assert_eq!(
                    resolve(c, addr),
                    FromTrust::Registered {
                        label: "老婆".to_string()
                    },
                    "{} 没读到登记",
                    addr.key()
                );
            }
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 地址存的是 `key()`（规范化后），不是原文。
    /// 大小写不同的域名必须命中同一行 —— 否则「登记了却还是未登记」。
    #[test]
    fn registration_is_keyed_by_normalized_address() {
        let db = fresh();
        db.with(|c| {
            remember(
                c,
                &a("Someone@QQ.COM"),
                "某人",
                None,
                "2026-11-27T00:00:00Z",
            )
            .unwrap();
            assert_eq!(
                resolve(c, &a("someone@qq.com")),
                FromTrust::Registered {
                    label: "某人".to_string()
                },
                "域名大小写不同必须命中同一条登记"
            );
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **同一个人 = 完整地址相同，不是 local part 相同。**
    ///
    /// 这条守的是「两边一起错」：`remember` 存 `local_part`、`resolve` 也查
    /// `local_part`，两边一致 ⇒ 上面那条 `registration_is_keyed_by_normalized_address`
    /// （它只验大小写）照样全绿，而真正的事故是「`a@qq.com` 登记了，`a@gmail.com`
    /// 也被当成他」—— 换了个域名就是另一个人，却显示已登记。
    ///
    /// 变异测试里 M9 只破坏写那一半（只 remember 丢域名）会被一堆用例抓住；
    /// 但**两边一起丢**只有这一条能抓。所以这条不是锦上添花。
    #[test]
    fn different_domain_is_a_different_person() {
        let db = fresh();
        db.with(|c| {
            remember(
                c,
                &a("someone@qq.com"),
                "老婆",
                None,
                "2026-11-27T00:00:00Z",
            )
            .unwrap();
            assert_eq!(
                resolve(c, &a("someone@gmail.com")),
                FromTrust::Unknown,
                "同一个 local part、不同域名 —— 这是另一个人，不能被认成已登记"
            );
            // 对照组：真本人还是能认出来（防止这条断言靠「谁都认不出」通过）
            assert_eq!(
                resolve(c, &a("someone@qq.com")),
                FromTrust::Registered {
                    label: "老婆".to_string()
                },
                "对照组：本人必须仍然是已登记"
            );
            Ok(())
        })
        .unwrap();
    }
}
