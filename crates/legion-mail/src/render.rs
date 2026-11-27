//! 投递文案 —— 泵把一批信交给宿主时，agent 看到的那段文本。
//!
//! # 它为什么是一个纯函数
//!
//! 因为它有**三条必须成立的判据**，每条都能悄悄错：
//!
//! 1. **消息 id 必须是完整的** —— 截断成 `m_3f8a…` 很好看，
//!    但 agent 拿它去 `send_msg(in_reply_to=…)` 就回不了信了。
//!    回不了信是**静默**失败：agent 以为自己回了，发件人等不到。
//! 2. **要标出这封信是哪个 adapter 送来的**（煊 2026-11-25）——
//!    `来自email` / `来自weixin` / `来自legion` 决定了这封信的可信度和它的箱子在哪。
//! 3. **不许写死任何人名**（同一轮拍板）—— legion 是产品，
//!    别的部署里用户不叫煊。「这一轮不是你爹发起的」这种句子写进 prompt 就是事故。
//!
//! # 正文为什么不在里面
//!
//! 泵只搬摘要，不搬正文 —— 「源头有箱子，所以感知层敢只发摘要」
//! （ides `layer.rs` 的原话，见 `arch/mail-skeleton.md` §3 判断 F）。
//!
//! ⚠️ 但**必须明确告诉 agent 正文在哪**。只给 subject 的话，
//! 它会以为「主题」就是全文，读完就答 —— 那比不投递更糟。

use crate::deliver::DeliveryPack;
use crate::read::PendingItem;
use crate::trust::FromTrust;

/// 投递消息的标记前缀。
///
/// ⚠️ **这个名字是成对的**：投递侧写它，`guidance()` 里读它
/// （`host.rs` 的「关于传呼中心的消息」一节按这个前缀教 agent 认出它）。
/// 改一边不改另一边 = agent 认不出传呼消息 ⇒ 它会把信当成用户说的话。
pub const MARKER: &str = "【传呼】";

/// 一次最多列几条摘要。
///
/// `pack_limit` 是 20（见 `deliver::MAX_PACK_LIMIT`），但**全列出来没人看得完**；
/// 列 10 条 + 一句「还有 N 封」比列 20 条更可能被真的处理掉。
pub const DEFAULT_MAX_LISTED: usize = 10;

/// 渲染参数。
///
/// 工具名做成可覆盖的，是为了不在 crate 里写死一个**它并不拥有**的事实 ——
/// `legion-mail` 不知道 `legion-ides` 最终把工具叫什么。
/// 默认值取的是 2026-11-25 已经拍定的那两个名字。
#[derive(Debug, Clone)]
pub struct RenderOpts {
    pub max_listed: usize,
    pub inbox_tool: String,
    pub send_tool: String,
}

impl Default for RenderOpts {
    fn default() -> Self {
        Self {
            max_listed: DEFAULT_MAX_LISTED,
            inbox_tool: "inbox".to_string(),
            send_tool: "send_msg".to_string(),
        }
    }
}

/// 按默认参数渲染。
pub fn render_pack(pack: &DeliveryPack) -> String {
    render_pack_with(pack, &RenderOpts::default())
}

/// 渲染一批待投递的信。
///
/// 空包返回**空串** —— 泵不该拿空包去调 `submit`
/// （`pump::tick` 的 `empty_pack_never_calls_submit` 守这条）。
pub fn render_pack_with(pack: &DeliveryPack, opts: &RenderOpts) -> String {
    if pack.is_empty() {
        return String::new();
    }

    let total = pack.len();
    let shown = total.min(opts.max_listed.max(1));
    let mut out = String::with_capacity(256 + shown * 96);

    out.push_str(MARKER);
    out.push_str(&format!(" {total} 封信等你\n\n"));

    for (i, item) in pack.items.iter().take(shown).enumerate() {
        out.push_str(&format!("{} {}\n", circled(i + 1), line(item)));
    }

    if total > shown {
        out.push_str(&format!(
            "……还有 {} 封没列，{} 能看全\n",
            total - shown,
            opts.inbox_tool
        ));
    }

    out.push_str(&format!(
        "\n正文不在这里，调 {}（pack_id={}）看全文。\n回信：{}，带 in_reply_to = 那封的 id。\n",
        opts.inbox_tool, pack.pack_id, opts.send_tool
    ));

    // ⭐ 「**叫醒 ≠ 要你回**」—— 缺省是 `expects_reply = false`（知会），
    //    所以「被叫醒但没人等你回」是**常态**。不说这句话，agent 会按
    //    「被叫醒 = 有活」的直觉回一封，而缺省设计就白费了。
    //
    // ⚠️ 这句话只能由**发信人的声明**决定 —— 不能按 `to` / `cc` 推导。
    //    那是替发信人做决定（渲染层没这个权），也跟 `VisibleMessage.expects_reply` 两套口径。
    let asks = pack.items.iter().filter(|i| i.expects_reply).count();
    out.push_str(&if asks == 0 {
        "\n这批信都是**知会**：没有一封在等你的回信，读过就行。\n".to_string()
    } else if asks == total {
        format!("\n这 {asks} 封都在等你的回信。\n")
    } else {
        format!(
            "\n其中 {asks} 封发信人在等你回信，其余 {} 封只是知会（不必回）。\n",
            total - asks
        )
    });

    out
}

/// 一条摘要：`来自legion 主题 · 发件人 · 时间 · 完整 id`
///
/// # 授信标记只对「外面的人」打
///
/// | 态 | 渲染 | 为什么 |
/// |---|---|---|
/// | `Local` | **不追加** | 前面那句 `来自legion` 已经说了是自己家，再说一遍是噪音 |
/// | `Registered` | `（登记：老婆）` | 用户给的名字，比地址好认 |
/// | `Unknown` | `（未登记）` | ⭐ **必须显式** —— 这就是这个字段存在的理由 |
///
/// ⚠️ 不要为了「统一」给 `Local` 也加一个 `（家里人）`：
/// 摘要每多一个字符，agent 就多看一眼；而这条线**本该是零噪音的**。
/// 真要紧的是那个「未登记」—— 它一眼就能看见，就够了。
fn line(item: &PendingItem) -> String {
    // ⚠️ 主题可能是空串（邮件允许无主题）。空主题要显式说出来，
    //    不能留成两个连续的分隔符 —— 那读起来像渲染坏了。
    let subject = if item.subject.trim().is_empty() {
        "(无主题)".to_string()
    } else {
        item.subject.trim().to_string()
    };

    // 家里人不说第二遍；外面的人必须标出来
    let trust = match &item.from_trust {
        FromTrust::Local { .. } => String::new(),
        other => format!("（{}）", other.label()),
    };

    format!(
        "来自{} {} · {}{} · {} · {}",
        item.from.channel().as_str(),
        one_line(&subject),
        item.from,
        trust,
        short_time(&item.created_at),
        // ⚠️ 完整 id，绝不截断 —— 截了 agent 就回不了信（见文件头判据 1）
        item.message_id
    )
}

/// 主题里如果有换行，会把「一条摘要」拆成两行，后面每条的编号就对不上了。
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

/// `2026-11-25T08:19:00Z` → `11-25 08:19`
///
/// ⚠️ **格式不对就原样返回**，不 panic 也不猜 —— 时间显示错了是小事，
/// 让渲染把一个坏时刻吃掉、导致整批投递失败才是大事。
fn short_time(rfc3339: &str) -> String {
    let b = rfc3339.as_bytes();
    // 至少要 `YYYY-MM-DDTHH:MM`
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' {
        return rfc3339.to_string();
    }
    // ⚠️ 按字节切的前提是上面已经确认过它全是 ASCII 分隔符；
    //    非 ASCII 会在前面的 `b[..]` 比较里就落到原样返回那一支。
    if !rfc3339.is_ascii() {
        return rfc3339.to_string();
    }
    format!("{} {}", &rfc3339[5..10], &rfc3339[11..16])
}

/// 1..=20 → ①..⑳
fn circled(n: usize) -> String {
    const CIRCLED: [&str; 20] = [
        "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑪", "⑫", "⑬", "⑭", "⑮", "⑯", "⑰", "⑱",
        "⑲", "⑳",
    ];
    CIRCLED
        .get(n.saturating_sub(1))
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{n}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Address;

    fn item(from: &str, subject: &str, id: &str) -> PendingItem {
        let from = Address::parse(from).unwrap();
        // ⚠️ `from_trust` 现在是必填字段。这里只复刻 `trust::resolve` 的
        //    **第一步**（按域判）—— 这些渲染测试没有登记表，
        //    所以非 legion.local 一律 `Unknown`。
        //    要验登记表的那几条在 `trust.rs` 自己的测试里，不走这个 helper。
        let from_trust = if from.domain() == crate::Channel::LEGION_DOMAIN {
            FromTrust::Local {
                agent: from.local_part().to_string(),
            }
        } else {
            FromTrust::Unknown
        };
        PendingItem {
            message_id: id.to_string(),
            thread_id: "th_1".to_string(),
            addr: Address::parse("ade@legion.local").unwrap(),
            subject: subject.to_string(),
            from,
            from_trust,
            created_at: "2026-11-25T08:19:00Z".to_string(),
            attempts: 0,
            next_try_at: None,
            last_error: None,
            // 大部分测试只关心渲染形状，不管发信人要不要回
            expects_reply: false,
        }
    }

    /// 发信人**在等回信**的那一封。
    fn asking(from: &str, subject: &str, id: &str) -> PendingItem {
        let mut it = item(from, subject, id);
        it.expects_reply = true;
        it
    }

    fn pack(items: Vec<PendingItem>) -> DeliveryPack {
        DeliveryPack {
            pack_id: "p_7d1e".to_string(),
            addr: Address::parse("ade@legion.local").unwrap(),
            packed_at: "2026-11-25T08:20:00Z".to_string(),
            items,
        }
    }

    /// ⚠️ 这条守的是「回信可能」：id 截断了 agent 就回不了信，而且没人会发现。
    #[test]
    fn full_message_id_is_never_truncated() {
        let full = "m_3f8a1c2d-9e4b-4a11-8f22-7c5d6e0a1b2c";
        let out = render_pack(&pack(vec![item("er@legion.local", "x", full)]));
        assert!(out.contains(full), "完整 id 必须在文案里：{out}");
    }

    /// ⚠️ 这条守的是「别写死人名」：legion 是产品，别的部署里用户不叫煊。
    #[test]
    fn never_mentions_a_specific_person() {
        let out = render_pack(&pack(vec![item("er@weixin.local", "x", "m_1")]));
        for bad in ["煊", "爹", "DENGXUAN", "kalul"] {
            assert!(!out.contains(bad), "投递文案不许出现 {bad:?}：{out}");
        }
    }

    /// 每条摘要要标出 adapter 名（煊 2026-11-25 拍）。
    #[test]
    fn every_line_names_its_adapter() {
        let out = render_pack(&pack(vec![
            item("er@legion.local", "a", "m_1"),
            item("er@weixin.local", "b", "m_2"),
            item("someone@qq.com", "c", "m_3"),
        ]));
        assert!(out.contains("来自legion "), "域内消息要标 legion：{out}");
        assert!(out.contains("来自weixin "), "微信消息要标 weixin：{out}");
        assert!(out.contains("来自email "), "公网邮件要标 email：{out}");
    }

    /// ⭐ 授信标记的渲染：三种态各长什么样（#1062）。
    ///
    /// 判据是**成对的** —— 只验「陌生人要出现 `未登记`」那半边的话，
    /// 把三种态全渲染成 `未登记` 也能过。
    ///
    /// | 态 | 必须 | 必须不 |
    /// |---|---|---|
    /// | `Local` | — | `未登记` **和** `家里人：` |
    /// | `Registered` | `登记：<label>` | `未登记` |
    /// | `Unknown` | `未登记` | `登记：` |
    #[test]
    fn trust_marker_distinguishes_the_three_states() {
        // ── 家里人：不追加任何标记（`来自legion` 已经说了） ──
        let local = render_pack(&pack(vec![item("er@legion.local", "x", "m_1")]));
        assert!(local.contains("来自legion x"), "渲染形状变了：{local}");
        assert!(!local.contains("未登记"), "家里人不是「未登记」：{local}");
        assert!(
            !local.contains("家里人："),
            "家里人不该重复标 —— 前面已有「来自legion」：{local}"
        );
        assert!(!local.contains("登记："), "家里人不是「登记过」：{local}");

        // ── 陌生人：必须显式说出来 ──
        let unknown = render_pack(&pack(vec![item("someone@qq.com", "x", "m_2")]));
        assert!(
            unknown.contains("未登记"),
            "陌生人必须标「未登记」（这是这个字段存在的理由）：{unknown}"
        );
        assert!(
            !unknown.contains("登记："),
            "陌生人不该显示成登记过：{unknown}"
        );

        // ── 登记过：显示**用户给的名字**，不是地址、不是自称 ──
        let mut registered = item("laopo@qq.com", "x", "m_3");
        registered.from_trust = FromTrust::Registered {
            label: "老婆".to_string(),
        };
        let out = render_pack(&pack(vec![registered]));
        assert!(
            out.contains("登记：老婆"),
            "登记过的人要显示用户给的 label：{out}"
        );
        assert!(!out.contains("未登记"), "登记过的不许显示「未登记」：{out}");
    }

    /// ⚠️ 授信标记排在地址**后面**，且中间不能把分隔符弄丢。
    ///
    /// 这条守的是排版：`xiaoyue@qq.com（未登记）· 11-25 08:19`
    /// —— 滑到 `xiaoyue@qq.com未登记` 上就是两个字段糊在一起了。
    #[test]
    fn trust_marker_sits_after_the_address() {
        let out = render_pack(&pack(vec![item("someone@qq.com", "x", "m_1")]));
        assert!(
            out.contains("someone@qq.com（未登记） · "),
            "标记该紧跟在地址后面（带全角括号），后接分隔符：{out}"
        );
    }

    /// 空包不该产出任何东西 —— 泵据此判断「没东西可投」。
    #[test]
    fn empty_pack_renders_nothing() {
        assert_eq!(render_pack(&pack(vec![])), "");
    }

    /// 超过上限要截断，**并且明说还有几封** —— 悄悄删掉等于让 agent 以为什么都收到了。
    #[test]
    fn over_limit_says_how_many_are_left() {
        let items: Vec<_> = (1..=13)
            .map(|i| item("er@legion.local", &format!("s{i}"), &format!("m_{i}")))
            .collect();
        let out = render_pack(&pack(items));
        assert!(out.contains("③"), "{out}");
        assert!(!out.contains("⑪"), "第 11 条不该被列出：{out}");
        assert!(out.contains("还有 3 封没列"), "截断必须说清剩几封：{out}");
    }

    /// 无主题要显式写出来，不能留成空档。
    #[test]
    fn empty_subject_is_spelled_out() {
        let out = render_pack(&pack(vec![item("er@legion.local", "  ", "m_1")]));
        assert!(out.contains("(无主题)"), "{out}");
    }

    /// 主题里的换行会把编号挤错行。
    #[test]
    fn subject_newlines_do_not_break_the_list() {
        let out = render_pack(&pack(vec![item("er@legion.local", "a\nb", "m_1")]));
        assert!(out.contains("来自legion a b"), "{out}");
    }

    /// 时刻格式不对就原样放过，不 panic、不产出半个时间。
    #[test]
    fn malformed_timestamp_is_passed_through() {
        assert_eq!(short_time("not-a-time"), "not-a-time");
        assert_eq!(short_time("2026-11-25T08:19:00Z"), "11-25 08:19");
    }

    /// 标记跟 guidance 那一段是**成对**的：这里改了名字，agent 就认不出传呼消息。
    #[test]
    fn marker_is_the_documented_one() {
        assert_eq!(MARKER, "【传呼】");
        let out = render_pack(&pack(vec![item("er@legion.local", "x", "m_1")]));
        assert!(out.starts_with(MARKER), "首行必须是标记：{out}");
    }

    /// ⭐ 「**叫醒 ≠ 要你回**」—— 摘要末尾必须说清这批里有几封在等人回。
    ///
    /// 缺省是 `expects_reply = false`，所以「被叫醒但没人等你回」是**常态**。
    /// 不说这句话，agent 会按「被叫醒 = 有活」的直觉回一封，
    /// 于是缺省不欠回的设计完全白费。
    ///
    /// ⚠️ **这条测试被负向验证打回过一次**（2026-11-25）。原版断言只查了
    /// `contains("知会")` 和 `contains("不必回")` —— 而混合分支的输出
    /// 「其中 0 封发信人在等你回信，其余 2 封只是知会（不必回）」两个词都有。
    /// 于是「全是知会」那一支被删掉后输出变成「其中 0 封…」，句子已经坏了，
    /// 测试却全绿。⇒ 断言必须能区分**哪一支**，不能只凑关键词。
    #[test]
    fn pack_says_how_many_are_asking() {
        // ① 全是知会 —— 必须用「这批信都是」那一支
        let out = render_pack(&pack(vec![
            item("er@legion.local", "a", "m_1"),
            item("er@legion.local", "b", "m_2"),
        ]));
        assert!(out.contains("这批信都是"), "全是知会时得用那一支：{out}");
        assert!(
            out.contains("不必回") || out.contains("读过就行"),
            "得说清不用回：{out}"
        );
        // ⚠️ 反向断言：「其中 0 封…」是把全知会错落到混合支，句子已经坏了
        assert!(
            !out.contains("其中"),
            "只有两封要么全知会要么全在等，不该用「其中」：{out}"
        );
        assert!(
            !out.contains("0 封"),
            "不该出现「0 封」这句——那是分支错的症状：{out}"
        );

        // ② 全在等
        let out = render_pack(&pack(vec![
            asking("er@legion.local", "a", "m_1"),
            asking("er@legion.local", "b", "m_2"),
        ]));
        assert!(out.contains("2 封都在等你的回信"), "{out}");
        assert!(!out.contains("知会"), "全是待回时不该反过来提知会：{out}");
        assert!(!out.contains("其中"), "全是待回时不该用「其中」：{out}");

        // ③ 混合 —— 两个数字都得对
        let out = render_pack(&pack(vec![
            asking("er@legion.local", "a", "m_1"),
            item("er@legion.local", "b", "m_2"),
        ]));
        assert!(out.contains("其中 1 封发信人在等你回信"), "{out}");
        assert!(out.contains("其余 1 封只是知会"), "{out}");
        // ⚠️ 混合支必须真的说「其中」，不能掉回全知会那句
        assert!(
            !out.contains("这批信都是"),
            "有 1 封在等就说不得「这批信都是知会」：{out}"
        );
    }

    /// ⚠️ 这条守的是「**不能按 role 推导**」：
    ///
    /// 同一封信，`to` 的人与 `cc` 的人看到的那句话必须**一模一样** ——
    /// 因为它是发信人的声明，不是我们对「你想不想让他回」的猜测。
    ///
    /// 曾经写过一版：`to` 算欠回、`cc` 不算。那叫**替发信人做决定**，
    /// 而且它把一句元信息变成了规则。
    #[test]
    fn asking_count_does_not_depend_on_recipient_role() {
        // 一封只有 cc 收件人的信，发信人说了在等回信 —— 照样算「在等」
        let mut it = item("er@legion.local", "a", "m_1");
        it.expects_reply = true;
        let out = render_pack(&pack(vec![it]));
        assert!(out.contains("都在等你的回信"), "cc 也照样算：{out}");
    }
}
