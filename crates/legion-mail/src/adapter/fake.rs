//! [`FakeAdapter`] —— **契约的载体**，不是测试替身。
//!
//! ## 为什么它得存在（而不是「等真 adapter 来了再测」）
//!
//! 契约里有三条判据，真 adapter **造不出来**：
//!
//! | 要测的行为 | 真 adapter 怎么造 | FakeAdapter 怎么造 |
//! |---|---|---|
//! | poll 报可重试错误 ⇒ 游标不前进 | 让它恰好断网 | `.fail_next_poll(Retryable)` |
//! | 未就绪 ⇒ poll / send 被拒 | 让微信恰好退出登录 | `.not_ready(Need::Login)` |
//! | send 报不可重试 ⇒ 不重投 | 让对方恰好把我们拉黑 | `.fail_next_send(Fatal)` |
//!
//! 「恰好」三件事都没法在 CI 里稳定地发生。⇒ 这三条如果是「上线后靠运气才测得到」，
//! 那它们基本上永远不会被测。
//!
//! ## 它自己的游标格式
//!
//! 十进制下标（`"3"` = 前 3 条已经交出去了）。**这是 FakeAdapter 的私事** ——
//! 邮局不知道、也不该知道。把 `Cursor` 做成不透明新类型就是为了这里：
//! 如果它是裸 `String`，很容易写出一个「邮局在比较两个游标大小」的测试，
//! 那条测试在真 adapter 上没有任何意义（`sync_buf` 不能比大小）。
//!
//! ## 它守的另外两条（真 adapter 也必须守，见 trait 文档）
//!
//! - `send` 按 `message_id` 幂等：同一 id 再发一次，返回第一次的回执，**不再真发**
//! - `ready == false` 时自己拒 `poll` / `send`，不指望调用方先问 `status`

use std::collections::BTreeMap;

use super::{
    AdapterError, AdapterStatus, Cursor, InboundItem, MailAdapter, Need, OutboundItem, PollBatch,
    SendReceipt,
};
use crate::address::{Address, Channel};
use crate::id::{epoch_now, rfc3339};

/// 见模块文档。
pub struct FakeAdapter {
    channel: Channel,
    /// `Some` = 未就绪，且卡在这一步
    need: Option<Need>,
    detail: String,
    messages: Vec<InboundItem>,
    fail_next_poll: Option<AdapterError>,
    fail_next_send: Option<AdapterError>,
    /// 真发出去的那几条（判据 8：重发不该让它变长）
    sends: Vec<OutboundItem>,
    /// `message_id → 回执`（幂等表）
    receipts: BTreeMap<String, SendReceipt>,
    /// 每次 poll 收到的游标 —— 用来验「邮局真的把库里的值递进来了」
    poll_calls: Vec<Cursor>,
    /// 这个 adapter 宣称自己代表的上游账号（`None` = 不声明）
    identity: Option<String>,
}

impl Default for FakeAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeAdapter {
    /// 就绪、没有消息、`channel = fake.local`。
    pub fn new() -> Self {
        Self {
            channel: Channel::Local("fake".to_string()),
            need: None,
            detail: "fake adapter：已就绪".to_string(),
            messages: Vec::new(),
            fail_next_poll: None,
            fail_next_send: None,
            sends: Vec::new(),
            receipts: BTreeMap::new(),
            poll_calls: Vec::new(),
            identity: None,
        }
    }

    /// 声称自己代表哪个上游账号。游标身份闸门的用例靠它。
    pub fn with_identity(mut self, id: impl Into<String>) -> Self {
        self.identity = Some(id.into());
        self
    }

    /// 换一个通道名（`fake.local` → `weixin.local` 之类）。
    pub fn with_channel(mut self, channel: Channel) -> Self {
        self.channel = channel;
        self
    }

    /// 制造「未就绪」—— 下一次 `status()` 会返回 `ready=false`，
    /// 并且 `poll` / `send` 都会自己拒。
    pub fn not_ready(mut self, need: Need) -> Self {
        self.need = Some(need);
        self
    }

    /// 换一句给人看的 detail（就绪与未就绪共用这一个字段）。
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// 上游手上有这几条（按顺序）。游标就是「交到第几条」。
    pub fn with_messages(mut self, messages: Vec<InboundItem>) -> Self {
        self.messages = messages;
        self
    }

    /// 下一次 `poll` 报这个错（**只报一次**）。
    pub fn fail_next_poll(mut self, err: AdapterError) -> Self {
        self.fail_next_poll = Some(err);
        self
    }

    /// 下一次 `send` 报这个错（**只报一次**，且不污染幂等表 —— 判据 9）。
    pub fn fail_next_send(mut self, err: AdapterError) -> Self {
        self.fail_next_send = Some(err);
        self
    }

    /// 真发出去的那几条。判据 8 断言它「没变长」。
    pub fn sends(&self) -> &[OutboundItem] {
        &self.sends
    }

    // ── `&mut self` 版（conformance 的 rig 用）────────────────────────
    //
    // builder 风格那几条（`not_ready` / `fail_next_*`）是 `mut self -> Self` ——
    // 用在「已经 poll 过一轮、现在要把它弄坏」的场景里就得重建整个对象。
    // 12 条断言里 c04 / c05 / c06 / c07 / c09 / c10 全是那种场景。

    /// 换掉上游手上的消息列表（不动游标或幂等表）。
    pub fn set_messages(&mut self, messages: Vec<InboundItem>) {
        self.messages = messages;
    }

    /// `Some(need)` = 未就绪；`None` = 回到就绪。
    pub fn set_not_ready(&mut self, need: Option<Need>) {
        self.need = need;
    }

    /// 让下一次 poll 报这个错（`fail_next_poll` 的 `&mut self` 版）。
    pub fn arm_fail_next_poll(&mut self, err: AdapterError) {
        self.fail_next_poll = Some(err);
    }

    /// 让下一次 send 报这个错（`fail_next_send` 的 `&mut self` 版）。
    pub fn arm_fail_next_send(&mut self, err: AdapterError) {
        self.fail_next_send = Some(err);
    }

    /// 每次 `poll` 收到的游标（按调用顺序）。
    pub fn poll_calls(&self) -> &[Cursor] {
        &self.poll_calls
    }

    /// 未就绪时的那道门 —— `poll` / `send` 进来自查。
    fn gate(&self) -> Result<(), AdapterError> {
        match self.need {
            None => Ok(()),
            Some(need) => Err(AdapterError::NotReady { need }),
        }
    }

    /// 游标 → 起始下标。空游标 ⇒ 0；不是本格式 ⇒ `Fatal`（参数非法，重试没用）。
    fn position_of(&self, cursor: &Cursor) -> Result<usize, AdapterError> {
        if cursor.is_initial() {
            return Ok(0);
        }
        cursor
            .as_str()
            .parse::<usize>()
            .map_err(|_| AdapterError::Fatal {
                detail: format!("游标不是 FakeAdapter 的格式：{cursor}"),
            })
    }
}

impl MailAdapter for FakeAdapter {
    fn channel(&self) -> Channel {
        self.channel.clone()
    }

    fn identity(&self) -> Option<String> {
        self.identity.clone()
    }

    fn status(&mut self) -> AdapterStatus {
        match self.need {
            None => AdapterStatus::ready(self.detail.clone()),
            Some(need) => AdapterStatus::blocked(need, self.detail.clone()),
        }
    }

    fn poll(&mut self, cursor: &Cursor) -> Result<PollBatch, AdapterError> {
        // ⚠️ 先记调用再验门：只有记下来了，测试才能断言
        //    「未就绪时邮局到底有没有打这一通」
        self.poll_calls.push(cursor.clone());
        self.gate()?;

        if let Some(err) = self.fail_next_poll.take() {
            return Err(err);
        }

        let start = self.position_of(cursor)?;
        let items: Vec<InboundItem> = self.messages.iter().skip(start).cloned().collect();
        Ok(PollBatch {
            items,
            // 交出去的是**最后一条的位置**，不是「上游最新」——两者在截断时不同
            next_cursor: Cursor::new(self.messages.len().to_string()),
        })
    }

    fn send(&mut self, item: &OutboundItem) -> Result<SendReceipt, AdapterError> {
        self.gate()?;

        // 判据 11：空 message_id 是调用方的错，不能当成一条正常消息发出去
        if item.message_id.is_empty() {
            return Err(AdapterError::Fatal {
                detail: "message_id 是空的 —— 没有幂等键就不许发".to_string(),
            });
        }

        // 判据 8：同一个 id 再发一次 ⇒ 返回第一次的回执，不再真发
        if let Some(receipt) = self.receipts.get(&item.message_id) {
            return Ok(receipt.clone());
        }

        // 判据 9：失败**不写** receipts —— 下一次重投必须能成功
        if let Some(err) = self.fail_next_send.take() {
            return Err(err);
        }

        let receipt = SendReceipt {
            external_id: format!("fake-{}", self.sends.len() + 1),
            sent_at: rfc3339(epoch_now()),
        };
        self.sends.push(item.clone());
        self.receipts
            .insert(item.message_id.clone(), receipt.clone());
        Ok(receipt)
    }
}

/// 造一个合法地址（测试和装配演示共用）。
///
/// ⚠️ `.local` 域的 local part 就是名字，不归一小写 —— 所以这里不 normalize。
pub fn fake_address(name: &str) -> Address {
    Address::parse(&format!("{name}@fake.local")).expect("fake 地址必须能解析")
}
