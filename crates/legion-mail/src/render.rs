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

/// 那批「有外部来信但没人声明要回」的信，尾巴上必须说的那句。
///
/// 为什么它是个常量而不是两句各写一遍：**两处必须逐字一致** ——
/// 它是这一支的判据本身（「没说」≠「不必回」），不是修饰语。
/// 将来有人想改措辞，改一处就都变了；改一处改漏了就是两套口径。
const UNDERDECLARED_TAIL: &str = "「没说」**不等于**「不必回」，正文里有事要办得自己看。";

/// 一封信在「要不要回」这件事上，属于哪一类。
///
/// ⚠️ 是 `enum` 不是 `bool`，为的是让「三类」变成**编译期**的事：
///    [`count_asks`] 里那个 `match` **不写 `_` 分支**，将来谁加一类，
///    编译器当场报 `non-exhaustive patterns`，逼他在计数和文案里都表态。
///    换成 `bool` + 两个 `filter` 就没有这道门 —— 加一类照样编过。
enum Ask {
    /// 发信人明确说了在等回信（内部通道的 `expects_reply == true`）
    Asked,
    /// 外部通道来的：那头的人没地方声明（`false` 的意思是「**没机会说**」）
    Undeclared,
    /// 内部来的、明确说了不用回（`send_msg` 的 `expects_reply` 必填，#1028）
    Declined,
}

impl Ask {
    /// ⚠️ 三类之间的**边界只在这里定义一处**；计数和下面每一支文案都从它派生。
    ///
    /// 判据用 `is_legion()`（这条边是不是 agent ↔ agent），不用通道名字符串：
    /// 将来加 telegram / 企微，它们一样没有声明入口，一样该落 `Undeclared`。
    /// ⚠️ 也**不要**改成「加字段让 adapter 声明」—— 那是替陌生人做决定。
    fn of(item: &PendingItem) -> Self {
        if item.expects_reply {
            Ask::Asked
        } else if item.from.channel().is_legion() {
            Ask::Declined
        } else {
            Ask::Undeclared
        }
    }
}

/// 数出三类各有多少封。（`asks`, `undeclared`, `declined`）
///
/// # 为什么不是「总数减去前两类」（#1244）
///
/// 原来写的是 `let declined = total - asks - undeclared;`，后面跟一条
/// `debug_assert_eq!(asks + undeclared + declined, total)`。那条断言
/// **代数上恒真** —— `declined` 是减出来的，代回去等号必然成立 ——
/// 所以它一次都没可能炸，不是我写它时以为的那道守护。
/// 减出来的穷尽性守护不了任何东西：它能证明的只有「减法算得对」。
///
/// # 为什么也不是把 `debug_assert!` 换成真 `assert!`
///
/// `render_pack` 唯一的生产调用点在**泵的投递闭包**里
/// （`legion-ides/src/host.rs:2548`，`HostDeliverer::submit` 里的
/// `mark_then_deliver(.., || runtime.submit(Input::system(
/// legion_mail::render::render_pack(pack))))`）；`HostDeliverer` 由传呼泵驱动，
/// 所以这段跑在 **`legion-mail-pump` 线程**上（`legion-ides/src/mail_pump.rs:127`
/// 的 `thread::Builder::name("legion-mail-pump")`）。这条链上**没有**任何
/// `catch_unwind`（实测：`legion-mail` 全 crate 调用 **0 处**，`render.rs` 里
/// `catch_unwind` 只出现在本段文字里），泵线程 panic 之后也**没有**重启机制
/// （`mail_pump.rs:131` 只 `match` 了 `Err` —— 那个 `match` 接不到 panic）。
///
/// ⚠️ **别把它跟 `HostProcessNotifier::finished()` 搞混**（#1265 记的就是这一格）：
/// 那个方法（`host.rs:2560`）投的是 `notice.message()`，**不碰 `render_pack`**，
/// 它跟 `stalled()`（`:2589`）一样跑在 `legion-core/src/processes/notify.rs` 起的
/// **`legion-proc-notify`** 线程上。两条线程都在裸奔，但**本段说的风险属于泵** ——
/// 按错的线程去加守护，泵这边一格没动，而它才是「信不再投递」的那条。
///
/// ⚠️ **#1245 把 `[profile.release]` 从 `abort` 改成了 `unwind`，这段的
/// 后果跟着变了** —— 结论不变，理由是新的：
///
/// | profile | 断言失败之后 |
/// |---|---|
/// | `abort`（#1245 之前）| **整个 legion 进程 abort** —— 那批信还在 `queued`，重启再捡再 abort，用户每次开 legion 都崩在收信 |
/// | `unwind`（现在是这个）| **`legion-mail-pump` 线程死掉，进程活着**（实测：spawn 的线程里 panic，进程 exit=0）|
///
/// 第二行**比第一行更难发现**：死的是**泵线程本身**，没人再 `tick()` ——
/// 于是之后每一批信都停在 `queued`，一封也不再投出去，**包括 agent ↔ agent 的**。
/// 而界面上完全看不出：`PumpHandle` 只有 `stop()` / `is_stopped()`（`mail_pump.rs:247`），
/// 后者的语义是「**有人叫它停吗**」、不是「线程还活着吗」—— 泵线程 panic 之后
/// 那个旗子仍是 `false`，所以连状态显示都会说「还在跑」。
///
/// `catch_unwind` 现在**能**救（unwind 下它真的 unwind 了）—— 所以
/// 「包一层再 assert」**技术上已是退路**，但那是把「崩」换成「静默残废」，
/// 换的是失败形态、没消除失败。⇒ 真正的守护仍是下面那条编译期穷尽。
/// 要不要给泵线程 / 通知线程加守护，是另一件事（#1265 / #1268，不在 #1245 里）。
///
/// # 真正的守护是编译期穷尽
///
/// 下面那个 `match` 不写 `_`，加一类编译器就报错。
/// 代数闭合由「每个 item 恰好落一个桶」这个**构造**保证 ——
/// 没有减法，也就没有「减出来的穷尽性」可以骗自己。
///
/// # 那条「三桶之和 == items.len()」的断言守什么、不守什么（#1244）
///
/// ⚠️ 它**不是**穷尽性的判据。`match` 穷尽 ⇒ 每个 item 恰好 +1 到一个桶
/// ⇒ 三桶和**构造上恒等** `items.len()`，跟分类对不对无关。
/// 它能红的条件很窄，只有这一种：
///
///   谁给 `match` 加了 `_` 臂、且那个臂不计数 —— 部分 item 没进桶 → 和 < len。
///
/// 想加第四类：**先被 E0004 拦，跑不到那条断言**（`_` 还不存在的时候）。
/// 所以顺序是：`E0004` 是第一道门，三桶和是第二道 —— 只在第一道
/// 被人为拆掉之后才起作用。**别把第二道当主判据。**
/// 真正守「分类对不对」的是 `every_item_lands_in_exactly_one_bucket` 里
/// 那句 `(2, 2, 1)`：分类改坏了，它红；三桶和照样绿。
///
/// # 实测（2026-11-29，两轮成对，`tools/mutate.ps1`）
///
/// · 只给 `match` 加 `_ => {}`（三臂仍在，`_` 不可达）→ 16 passed，**绿**
/// · 加第四变体 + `of()` 返回它 + `_` 接住不计数 → **红**在下面那条 `assert_eq!`
///   （`render.rs:410` `asks=2 undeclared=0 declined=1 total=5`）
///
/// 绿/红两边都验过，才能说「它只在后面那个组合下才会红」。
fn count_asks(pack: &DeliveryPack) -> (usize, usize, usize) {
    let (mut asked, mut undeclared, mut declined) = (0usize, 0usize, 0usize);
    for item in &pack.items {
        // ⚠️ 故意**不写** `_ =>` —— 见本函数文档「真正的守护是编译期穷尽」。
        match Ask::of(item) {
            Ask::Asked => asked += 1,
            Ask::Undeclared => undeclared += 1,
            Ask::Declined => declined += 1,
        }
    }
    (asked, undeclared, declined)
}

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
    // ⭐ 「0 封声明要回」只对**有声明入口**的通道等于「0 封在等」（#1240）。
    //
    //    外部通道（weixin / email）那头的人就是直接打字，没有 header、没有协议位；
    //    `adapter::state` 把他们的 `expects_reply` 钉成 `false`，那格的原话是
    //    「外部发信人没走过这个协议，**不替他声明**」。所以那个 `false` 的意思是
    //    「**他没机会说**」，不是「他说了不用回」。
    //
    //    2026-11-29 真发生过：煊在微信里写「回复我微信，才是真收尾」，
    //    摘要尾巴照样写「没有一封在等你的回信，读过就行」—— 收信人读了这句，
    //    就把一封真在等的信**当知会跳过了**。文案把「没声明」说成了「没在等」。
    //
    //    ⚠️ 判据用 `is_legion()`（这条边是不是 agent ↔ agent），不用通道名字符串：
    //    将来加 telegram / 企微，它们一样没有声明入口，一样该落这一支。
    //    ⚠️ 也**不要**改成「加字段让 adapter 声明」—— 那是替陌生人做决定，
    //    跟上面那条红线同形状，只是换了个方向。
    // ⚠️ 「没声明」的口径 = `expects_reply == false` **且** 不是 agent 之间的那条边。
    //   两个条件都要：光看 `!expects_reply` 会把「内部明确说了不必回」也算进来，
    //   那是**它说了**，不是没说。混着算两个口径会打架。
    let (asks, undeclared, declined) = count_asks(pack);

    out.push_str(&if asks == 0 {
        if undeclared == 0 {
            // 全内部：`send_msg` 的 `expects_reply` 是必填的（#1028），
            // 所以「没有一封在等」在这一支**是真话**，一个字都不改。
            "\n这批信都是**知会**：没有一封在等你的回信，读过就行。\n".to_string()
        } else if declined == 0 {
            format!(
                "\n这批信都来自外部通道 —— 那头的人没地方声明要不要回信。{}\n",
                UNDERDECLARED_TAIL
            )
        } else {
            format!(
                "\n这批信没有一封**声明**要回信，其中 {undeclared} 封来自外部通道 —— \
                 那头的人没地方声明这件事，{}\n",
                UNDERDECLARED_TAIL
            )
        }
    } else if asks == total {
        // 外部信说不了 `true`，所以「全部在等」天然蕴含「没有 external」—— 不用分叉。
        format!("\n这 {asks} 封都在等你的回信。\n")
    } else if undeclared == 0 {
        // 混合支，但没声明的那几封**全是内部**明确说了不必回 —— 原句是真话，一个字都不改。
        format!("\n其中 {asks} 封发信人在等你回信，其余 {declined} 封只是知会（不必回）。\n")
    } else if declined == 0 {
        // 混合支，没声明的全是外部：不能说「只是知会」
        format!(
            "\n其中 {asks} 封发信人在等你回信，其余 {undeclared} 封来自外部通道 —— \
             那头的人没地方声明要不要回，别当知会跳过。{}\n",
            UNDERDECLARED_TAIL
        )
    } else {
        // 混合支，两种都有一点：分开数，不能把外部的算进「只是知会」
        format!(
            "\n其中 {asks} 封发信人在等你回信，另有 {declined} 封只是知会（不必回），\
             还有 {undeclared} 封来自外部通道 —— 那头的人没地方声明，{}\n",
            UNDERDECLARED_TAIL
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
        // ⚠️ **库里那一列**，不是 `item.from.channel()`（后缀推断）。
        //    真机：`o9cq…@im.wechat` 不以 `.local` 结尾 ⇒ 推断成 `email`，
        //    而那封信是从微信来的。渲染「这封信从哪来」只有库里的列是事实（#1241）。
        item.channel,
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
        let channel = from.channel().as_str().to_string();
        PendingItem {
            message_id: id.to_string(),
            thread_id: "th_1".to_string(),
            addr: Address::parse("ade@legion.local").unwrap(),
            subject: subject.to_string(),
            // ⚠️ 本 helper 拿**地址推断**填 channel，只因为这些样本（`@legion.local` /
            //    普通公网邮箱）推出来的值恰好等于库里会写的那一列。
            //    要验「推断 ≠ 事实」的用例请用 `item_with_channel` 显式给值 ——
            //    `@im.wechat` 就是那个反例（#1241）。
            channel,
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

    /// 同上，但 **channel 由调用方给** —— 模拟「库里那一列」。
    ///
    /// 判据：要验「推断 ≠ 事实」就必须把两个值分开给，否则永远验不到（#1241）。
    fn item_with_channel(from: &str, channel: &str, subject: &str, id: &str) -> PendingItem {
        let mut it = item(from, subject, id);
        it.channel = channel.to_string();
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

    /// ⚠️ 这条守的是「三类互斥且**穷尽**」（#1244）。
    ///
    /// 它守的不是「这三个数算得对」—— 那是 `count_asks` 自己就该保证的；
    /// 它守的是**有没有信被漏在两个桶之间**。
    /// `declined` 从 `total` 减出来的年代，这类泄漏在数值上不可能被发现：
    /// 减出来的数会让「三桶之和 == total」永远成立。
    /// 所以这条测试直接数桶、并且让三桶之和对上 `pack.len()`。
    #[test]
    fn every_item_lands_in_exactly_one_bucket() {
        let p = pack(vec![
            asking("er@legion.local", "a", "m_1"), // 内部明确要回
            item("er@legion.local", "b", "m_2"),   // 内部明确说了不用回
            item("o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat", "c", "m_3"), // 外部（真机地址形态）
            item("x@weixin.local", "d", "m_4"),    // 外部（`Local("weixin")`）
            asking("ade@legion.local", "e", "m_5"),
        ]);
        let (asks, undeclared, declined) = count_asks(&p);
        // ⚠️ 这条守的是「遍历没漏 item」，**不是**「分类对不对」：
        //    `match` 穷尽 ⇒ 每个 item 恰好 +1 → 三桶和构造上恒等于 len，
        //    分类改坏了它照样绿。它只在「加了 `_` 臂且那个臂不计数」时才红。
        assert_eq!(
            asks + undeclared + declined,
            p.len(),
            "有信没落进任何一个桶：asks={asks} undeclared={undeclared} declined={declined} total={}",
            p.len()
        );
        // ⭐ 分类的判据在这一句：改坏分类它红，上面那条不会。
        assert_eq!((asks, undeclared, declined), (2, 2, 1));
    }

    /// ⭐⭐ 微信来信的通道名要念 `weixin`，不是 `email`（#1241）
    ///
    /// 真机形态（2026-11-29 实测）：`o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat`。
    /// 它不以 `.local` 结尾 ⇒ `Address::parse` 推成 `Channel::Email`；
    /// 而库里那一行是 `channel='weixin'`（adapter 入站时写的）。
    ///
    /// 差别不是「差一个词」：那封信的真实箱子在微信，标成 email 会让
    /// 「按通道回信」去找 email adapter —— 而那个箱子里没有这个人。
    ///
    /// ⚠️ 这条测试跑在任何 adapter 都**没登记**的进程里（路由表是空的），
    /// 所以它同时证明了：**显示不依赖路由表**。来路是历史事实，不该因为
    /// adapter 此刻没起就改写（#1241 判据 1）。
    #[test]
    fn 微信来信的通道名念_weixin_不念_email() {
        let it = item_with_channel(
            "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat",
            "weixin",
            "怎么样啦？",
            "m_wx1",
        );

        // ① 先把前提钉住：地址推断**确实**会给另一个答案。
        //    这句红了 = 前提变了（有人让解析器认得 `im.wechat` 了），
        //    那时下面两句就不再证明「读列」这件事，得重新想判据。
        assert_eq!(
            it.from.channel().as_str(),
            "email",
            "前提变了：后缀推断已经能认出 im.wechat ⇒ 这条测试不再证明任何东西"
        );

        let out = render_pack(&pack(vec![it]));
        assert!(out.contains("来自weixin "), "微信来信要标 weixin：{out}");
        assert!(!out.contains("来自email"), "不能标成 email：{out}");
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

    /// #1240：「0 封**声明**要回」不能说成「0 封**在等**」。
    ///
    /// 外部通道（weixin / email）没有声明入口 —— adapter 把他们的
    /// `expects_reply` 钉成 `false`，那是「不代他声明」，不是「他说了不用回」。
    ///
    /// ⚠️ ④ 和 ⑤ **必须成对**。只写 ④ 的话，有人把那句整个删掉也能过：
    /// 删了以后既不含「没有一封在等」、也不含「知会」，所有反向断言全绿。
    /// ⑤ 拿全内部那一支做正向对照，把「删掉」这条路堵死。
    #[test]
    fn no_declaration_is_not_the_same_as_no_one_asking() {
        const PHONE: &str = "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat";

        // ④ 全知会 + 含外部来信：不许替它下「没在等」的结论
        let out = render_pack(&pack(vec![item(PHONE, "回复我微信 ，才是真收尾", "m_1")]));
        assert!(
            !out.contains("没有一封在等"),
            "外部通道没机会声明，不许替它下结论：{out}"
        );
        assert!(
            !out.contains("读过就行"),
            "「读过就行」是免回许可，外部批里不能给：{out}"
        );
        assert!(
            out.contains("没地方声明"),
            "得说清是「没地方声明」而不是「没人要回」：{out}"
        );
        assert!(out.contains("不等于"), "必须明说「没说 ≠ 不必回」：{out}");

        // ④b 混合（内部知会 + 外部）：全外部与混合是两句不同的话，都得点到
        let out = render_pack(&pack(vec![
            item("er@legion.local", "a", "m_1"),
            item(PHONE, "b", "m_2"),
        ]));
        assert!(!out.contains("没有一封在等"), "{out}");
        assert!(
            out.contains("其中 1 封来自外部通道"),
            "混合支得点名有几封是外部：{out}"
        );

        // ④c 同一封信的另一种地址形态：`@weixin.local` 解析成 Local("weixin") 而不是
        // Email，但它同样是外部人（只是这台机器上的通道账号）—— 两种形态都得走外部文案。
        //
        // 这一格守的是「判据别写成 `!is_local()`」：那种写法把 Local("weixin") 当内部，
        // 今天用 @im.wechat 测照样绿，将来真出现 @weixin.local 就静默回归成「没有一封在等」。
        let out = render_pack(&pack(vec![item("x@weixin.local", "b", "m_2")]));
        assert!(
            !out.contains("没有一封在等"),
            "Local(\"weixin\") 也是外部人，不许下「没在等」的结论：{out}"
        );
        assert!(
            out.contains("没地方声明"),
            "@weixin.local 也得走「没地方声明」那支：{out}"
        );

        // ⑤ 正向对照：全内部那支，原来的准话必须留着（防把两支改成一句）
        let out = render_pack(&pack(vec![item("er@legion.local", "a", "m_1")]));
        assert!(
            out.contains("没有一封在等你的回信"),
            "内部全都明确说不必回时，那句是真话：{out}"
        );
        assert!(out.contains("读过就行"), "{out}");
        assert!(!out.contains("外部通道"), "全内部时不必提外部：{out}");

        // ⑥ 混合支（有在等 + 有外部没声明）：那半句「其余 N 封只是知会」
        //    作用在外部信身上就是编的 —— 它没说，不是它说了不必回。
        let out = render_pack(&pack(vec![
            asking("er@legion.local", "a", "m_1"),
            item(PHONE, "b", "m_2"),
        ]));
        assert!(out.contains("1 封发信人在等你回信"), "{out}");
        assert!(
            !out.contains("只是知会"),
            "混合支里外部那封不能说成「只是知会」：{out}"
        );
        assert!(
            !out.contains("（不必回）"),
            "「（不必回）」是免回许可，不能给外部信：{out}"
        );
        assert!(out.contains("来自外部通道"), "得点名那封是外部通道：{out}");
        assert!(
            !out.contains("这批信都是"),
            "有 1 封在等就说不得「这批信都是知会」：{out}"
        );

        // ⑥c 正向对照：混合支但没声明的那些**全是内部**明确说了不必回 ——
        //     那句「只是知会（不必回）」是真话，必须留着。
        //     防的是「为了让 ⑥ 绿，把这句话从内部信身上也删了」。
        let out = render_pack(&pack(vec![
            asking("er@legion.local", "a", "m_1"),
            item("er@legion.local", "b", "m_2"),
        ]));
        assert!(
            out.contains("其余 1 封只是知会（不必回）"),
            "全内部的混合支，那句是真话：{out}"
        );
        assert!(!out.contains("外部通道"), "全内部时不该提外部：{out}");

        // ⑦ 三类共存（在等 / 内部说了不必回 / 外部没声明）：得分开数，不能糊成一句
        let out = render_pack(&pack(vec![
            asking("er@legion.local", "a", "m_1"),
            item("er@legion.local", "b", "m_2"),
            item(PHONE, "c", "m_3"),
        ]));
        assert!(out.contains("1 封发信人在等你回信"), "{out}");
        assert!(out.contains("另有 1 封只是知会"), "{out}");
        assert!(out.contains("还有 1 封来自外部通道"), "{out}");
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
