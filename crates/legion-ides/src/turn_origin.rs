//! **这一轮是谁起的** —— 工具层唯一读得到的渠道。
//!
//! # 缺口在哪
//!
//! 上游 `Tool::call(&self, arguments)` **拿不到 `TurnCtx`**
//! （`platform-tool-dev` §10，`scope.rs` 文件头也写着同一条）。所以
//! 「本轮是用户说话起的，还是传呼中心叫醒的」这个事实，只能在 turn 边界采、
//! 存进一个工具读得到的地方。**本模块存在的全部理由就是这个缺口。**
//!
//! # ⚠️ 为什么不去解析文本前缀
//!
//! 上游早就把这个事实**类型化**了：
//!
//! ```text
//! Input::User(..)   → Message { origin: Origin::User }      ← 人打的字
//! Input::System(..) → Message { origin: Origin::Injected }  ← 引擎注入
//! ```
//!
//! 唯一的翻译点是 `TurnCtx::with_inputs_and_abort`（`nc::Input::origin`）。
//! ⇒ 这里只需读 [`Message::origin`]，**绝不要**改用「前缀是不是 【传呼】」
//! 这类文本判据 —— 那等于把已经类型化的事实重新压回字符串，然后靠猜。
//!
//! # 为什么不是 `Input` 一进来就记
//!
//! `submit` 与「哪一轮」之间隔着队列：`submit` 立刻返回，turn 可能还要等
//! 前一轮跑完。所以「投递」和「本轮」是两个时刻，必须靠 [`Wake`] 这个
//! 待认领槽桥接 —— 泵投完先放进去，`TurnStart` 再认领成本轮的起点。
//!
//! # ⚠️ 认领错了会怎样（保守方向是「多算」）
//!
//! | 情形 | 结果 | 后果 |
//! |---|---|---|
//! | 泵投了、但那一轮一直没起（agent 被关掉） | `pending` 残留到下一次 | 下一次非说话的轮会被认成 `Woken` |
//! | 人说话与泵投递同处一轮 | `talked` 优先 ⇒ `Fresh` | 少算一跳 |
//!
//! 第一行是**多算**（下一跳会更早撞上限 ⇒ 更早收口），第二行是**少算**
//! （晚一拍收口）。两者都不静默 —— 起点的值就摆在工具返回里。
//! 这里**不加时间阈值去修第一行**：那会引入一个「多少秒算过期」的拍脑袋数字，
//! 而多算本来就是安全侧。

use std::sync::Mutex;

use ides_core::ctx::TurnCtx;
use ides_core::hook::{Hook, Stage};
use ides_core::message::Role;

/// 泵投进来的一批信 —— `DeliveryPack` 里那两样能定位它的东西。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wake {
    /// 这一批的标记（`DeliveryPack::pack_id`，落到 `mail_recipient.pack_id`）。
    pub pack_id: String,
    /// 这批里的消息 id（`DeliveryPack::message_ids()`，顺序跟它一致）。
    pub message_ids: Vec<String>,
}

/// 本轮是怎么起的。
///
/// ⚠️ **两档，不是三档**：`talked` 与「引擎的其他注入」（记忆提炼完成、
/// abort 告知）对传呼链是同一个行为 —— **都不是链的延续**。分成两档会让
/// 下游多一个没人维护的分支，而它们的处置一模一样。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOrigin {
    /// **不是传呼链的延续**：本轮有人说过话，或者起这一轮的是别的引擎注入。
    Fresh,
    /// **泵叫醒的**，带上那一批信（下一跳从这批里读链号）。
    Woken(Wake),
}

#[derive(Default)]
struct Inner {
    /// 泵刚投完、还没被哪一轮认领的那一批。新的一批覆盖旧的（只认最后一批）。
    pending: Option<Wake>,
    /// 本轮起点。`TurnEnd` 清 —— 不清的话下一轮会读到上一轮的结论。
    current: Option<TurnOrigin>,
}

/// 每个 agent 一份，`Arc` 共享给**工具集**和**两个 hook**。
///
/// ⚠️ 必须是**同一个 `Arc`**（同 `WebSearchRuntime` / `DataproRuntime` 那条判据：
/// 传两份就变成「hook 写了一个槽、执行体读的是另一个」）。
pub struct TurnOriginRuntime {
    inner: Mutex<Inner>,
}

impl Default for TurnOriginRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnOriginRuntime {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }

    /// 泵投完一批之后调 —— **必须在 `submit` 之前**（那一批就是下一轮的原因）。
    ///
    /// 连投两批时后一批覆盖前一批：只认最后一批。少认一批的后果是
    /// `Fresh`（重置），不是崩，也不是静默丢信。
    pub fn mark_wake(&self, pack_id: impl Into<String>, message_ids: Vec<String>) {
        let mut inner = self.lock();
        inner.pending = Some(Wake {
            pack_id: pack_id.into(),
            message_ids,
        });
    }

    /// `TurnStart`：定下这一轮的起点。
    ///
    /// `talked` = 本轮的输入里有**人说的**话（`own_messages()` 里任一条
    /// `role == User && origin.is_user()`）。
    ///
    /// ⚠️ `talked` 时**不清** `pending`：那是留给**下一个**轮的。同一次
    /// `submit` 里用户和泵都可能各排一轮，清了就把泵那一轮算成 `Fresh`。
    pub fn begin_turn(&self, talked: bool) -> TurnOrigin {
        let mut inner = self.lock();
        let origin = if talked {
            TurnOrigin::Fresh
        } else {
            match inner.pending.take() {
                Some(wake) => TurnOrigin::Woken(wake),
                // 没有待认领的批次 ⇒ 起这一轮的是别的引擎注入（也 `Fresh`）
                None => TurnOrigin::Fresh,
            }
        };
        inner.current = Some(origin.clone());
        origin
    }

    /// `TurnEnd`：清掉本轮。下一轮没被 `begin_turn` 认领过时读到的就是 `None`。
    pub fn end_turn(&self) {
        let mut inner = self.lock();
        inner.current = None;
    }

    /// 工具读这一轮。
    ///
    /// `None` = **不知道**（hook 没装 / 探针环境 / 当前没有轮在跑）——
    /// 跟 `legion_audit` 那条「0 和不知道是两件事」同一条判据：
    /// 别把 `None` 说成 `Fresh`。
    pub fn current(&self) -> Option<TurnOrigin> {
        self.lock().current.clone()
    }

    /// 这个 agent 有没有「投了还没被认领」的一批（诊断 / 测试用）。
    pub fn has_pending(&self) -> bool {
        self.lock().pending.is_some()
    }

    /// 毒锁不 panic：这里只读写两个字段，带病继续比整条投递链停摆强
    /// （同 `host.rs` 里那三处「故意的静默返回」）。
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// **先记「这批叫醒了谁」，再投** —— 把顺序做成一个写不反的形状。
///
/// # 为什么要有这个函数，而不是两行并排写
///
/// `mark_wake` 和 `submit` 之间只隔一行。写反了**不报错**、不崩、测试也不红 ——
/// 症状是「那个轮永远读到 `Fresh`」，而它要到 hop 计数上线之后才变成
/// 「上限永远不触发」。**注释守不住这种错**，所以把两件事收进一个函数：
/// `deliver` 闭包只会在 `mark_wake` 之后被调用，测试可以当场断言
/// 「闭包跑的时候槽已经满了」。
///
/// ⚠️ 闭包里**不要**做长时间阻塞的事 —— 泵是在自己的线程上按批走。
pub fn mark_then_deliver<D: FnOnce()>(
    turn_origin: &TurnOriginRuntime,
    pack_id: &str,
    message_ids: Vec<String>,
    deliver: D,
) {
    turn_origin.mark_wake(pack_id.to_owned(), message_ids);
    deliver();
}

/// 把「本轮起点」写进 runtime 的两个 hook。
///
/// # ⚠️ 必须两个都装
///
/// 只装 `start`：起点永远是最后的那个，`current()` 会一直说「某轮是 Woken」。
/// 只装 `end`：没人写起点，`current()` 恒 `None`（工具读到「不知道」）。
/// 两种都**不报错** —— 所以 `tests/` 里有哨兵测试。
pub struct TurnOriginHook {
    runtime: std::sync::Arc<TurnOriginRuntime>,
    stage: Stage,
}

impl TurnOriginHook {
    /// 一对 hook（先 start 后 end），共享同一个 runtime。
    pub fn pair(runtime: std::sync::Arc<TurnOriginRuntime>) -> (Self, Self) {
        (
            Self {
                runtime: std::sync::Arc::clone(&runtime),
                stage: Stage::TurnStart,
            },
            Self {
                runtime,
                stage: Stage::TurnEnd,
            },
        )
    }

    /// 名字必须带 stage 后缀 —— 否则 `Hooks::add` 会按名字互相覆盖。
    fn hook_name(stage: Stage) -> &'static str {
        match stage {
            Stage::TurnStart => "turn-origin-start",
            Stage::TurnEnd => "turn-origin-end",
            // 这个结构只注册两档
            Stage::PerIteration => "turn-origin-iter",
        }
    }
}

/// 这一轮的输入里有没有**人说的**话。
///
/// ⚠️ 只看 `role == User` 的：本轮的工具往返（assistant / tool）也都在
/// `own_messages()` 里，它们不是输入。
///
/// ⚠️ `own_messages()` 已经跳过了 system 与注入的历史（它按 `history_len` 切），
/// 所以这里读到的是**本轮的输入**，不管 `TurnStart` 时历史插没插进来。
fn talked_this_turn(ctx: &TurnCtx) -> bool {
    ctx.own_messages()
        .iter()
        .any(|m| m.role == Role::User && m.origin.is_user())
}

#[async_trait::async_trait]
impl Hook for TurnOriginHook {
    fn name(&self) -> &str {
        Self::hook_name(self.stage)
    }

    fn stage(&self) -> Stage {
        self.stage
    }

    async fn apply(&self, ctx: &mut TurnCtx) -> anyhow::Result<()> {
        match self.stage {
            Stage::TurnStart => {
                let talked = talked_this_turn(ctx);
                self.runtime.begin_turn(talked);
            }
            Stage::TurnEnd => self.runtime.end_turn(),
            Stage::PerIteration => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ides_core::nc::Input;

    fn ctx_with(inputs: Vec<Input>) -> TurnCtx {
        TurnCtx::with_inputs(1, inputs, "SYS")
    }

    /// 上游的事实地基：`Input::System` 翻成 `Origin::Injected`。
    ///
    /// ⚠️ 这条**不是在测我们**，是在测上游有没有改那次翻译。它红了 ⇒
    /// 整个判据垮了，而症状会是很远的「hop 计数永远不触发」。
    #[test]
    fn upstream_still_marks_injected_inputs() {
        let ctx = ctx_with(vec![
            Input::user("人说的"),
            Input::system("【传呼】引擎插的"),
        ]);
        let inputs: Vec<_> = ctx
            .own_messages()
            .iter()
            .filter(|m| m.role == Role::User)
            .map(|m| m.origin.is_user())
            .collect();
        assert_eq!(inputs, vec![true, false], "上游把 origin 翻译改了");
    }

    #[test]
    fn 只有注入的轮不算说过话() {
        let ctx = ctx_with(vec![Input::system("【传呼】补上了")]);
        assert!(!talked_this_turn(&ctx));
    }

    #[test]
    fn 人说过话的轮算说过话() {
        let ctx = ctx_with(vec![Input::user("看看这个")]);
        assert!(talked_this_turn(&ctx));
    }

    /// N 条插嘴 = 一个 turn：**任一条**是人说的就算。
    #[test]
    fn 人说过话就算_不管排在第几条() {
        let ctx = ctx_with(vec![
            Input::system("【传呼】先到"),
            Input::user("后到的人话"),
        ]);
        assert!(talked_this_turn(&ctx));
    }

    #[test]
    fn 泵投过就认领成_woken() {
        let rt = TurnOriginRuntime::new();
        rt.mark_wake("pack-1", vec!["m-1".into(), "m-2".into()]);
        let origin = rt.begin_turn(false);
        assert_eq!(
            origin,
            TurnOrigin::Woken(Wake {
                pack_id: "pack-1".into(),
                message_ids: vec!["m-1".into(), "m-2".into()],
            })
        );
        assert_eq!(rt.current(), Some(origin));
        assert!(!rt.has_pending(), "认领之后不该再留着");
    }

    #[test]
    fn 人说话时泵那批留着给下一轮() {
        let rt = TurnOriginRuntime::new();
        rt.mark_wake("pack-1", vec!["m-1".into()]);
        assert_eq!(rt.begin_turn(true), TurnOrigin::Fresh);
        assert!(rt.has_pending(), "清了就把泵那一轮算成 Fresh 了");
        // 下一个轮（没人说话）认领它
        assert!(matches!(rt.begin_turn(false), TurnOrigin::Woken(_)));
    }

    #[test]
    fn 没投过的注入轮是_fresh() {
        let rt = TurnOriginRuntime::new();
        assert_eq!(rt.begin_turn(false), TurnOrigin::Fresh);
    }

    #[test]
    fn 结束之后读不到上一轮的结论() {
        let rt = TurnOriginRuntime::new();
        rt.mark_wake("pack-1", vec![]);
        rt.begin_turn(false);
        assert!(rt.current().is_some());
        rt.end_turn();
        assert_eq!(rt.current(), None, "残留会让下一轮读到上一轮");
    }

    #[test]
    fn 没被认领过就是不知道() {
        let rt = TurnOriginRuntime::new();
        assert_eq!(rt.current(), None);
    }

    /// 连投两批：只认最后一批（少认一批的后果是 `Fresh`，不是崩）。
    #[test]
    fn 后一批覆盖前一批() {
        let rt = TurnOriginRuntime::new();
        rt.mark_wake("pack-1", vec!["m-1".into()]);
        rt.mark_wake("pack-2", vec!["m-2".into()]);
        match rt.begin_turn(false) {
            TurnOrigin::Woken(w) => assert_eq!(w.pack_id, "pack-2"),
            other => panic!("该是 pack-2：{other:?}"),
        }
    }

    /// **全链路**：hook 真的从 `TurnCtx` 读出起点写进 runtime。
    ///
    /// 上面那些测的是 runtime 自己的账；这条测的是「两边接对了没有」——
    /// 接错（比如读了 `ctx.messages` 而不是 `own_messages()`，或者忘了把
    /// 本轮 input 跟历史区分开）不会报错，只会让起点永远是同一个值。
    #[tokio::test]
    async fn hook_把这一轮的起点写进_runtime() {
        use ides_core::Hook;

        let rt = std::sync::Arc::new(TurnOriginRuntime::new());
        let (start, end) = TurnOriginHook::pair(std::sync::Arc::clone(&rt));

        // ① 泵叫醒的一轮：输入里只有注入
        rt.mark_wake("pack-1", vec!["m-1".into()]);
        let mut ctx =
            TurnCtx::with_inputs(1, vec![Input::system("【传呼】仓库里有人给你写信")], "SYS");
        start.apply(&mut ctx).await.unwrap();
        match rt.current() {
            Some(TurnOrigin::Woken(w)) => assert_eq!(w.pack_id, "pack-1"),
            other => panic!("该认领 pack-1：{other:?}"),
        }

        // ② 轮结束 ⇒ 槽清空（不然下一轮读到的是上一轮的结论）
        end.apply(&mut ctx).await.unwrap();
        assert_eq!(rt.current(), None);

        // ③ 人说话的一轮：就算有泵的 pending 也不认领成 Woken
        rt.mark_wake("pack-2", vec!["m-2".into()]);
        let mut ctx = TurnCtx::with_inputs(2, vec![Input::user("看看这个")], "SYS");
        start.apply(&mut ctx).await.unwrap();
        assert_eq!(rt.current(), Some(TurnOrigin::Fresh));
        assert!(rt.has_pending(), "人说话的那一批不该被吃掉");
    }

    /// **顺序闸**：`deliver` 闭包跑的那一刻，待认领槽必须已经填好了。
    ///
    /// 这条守的不是 runtime 的账，是 `HostDeliverer::submit` 里那个顺序。
    /// 写反了（先 `submit` 再 `mark_wake`）不会报错、不崩 —— 症状是那个轮
    /// 永远读到 `Fresh`，而它要到 hop 计数上线之后才现成「上限永远不触发」。
    #[test]
    fn 投递那一刻_叫醒标记已经写进去了() {
        let rt = TurnOriginRuntime::new();
        let seen = std::cell::Cell::new(false);
        mark_then_deliver(&rt, "pack-1", vec!["m-1".into()], || {
            // 这就是 `runtime.submit(..)` 入队的那一刻 —— 槽空着的话
            // 空闲中的 agent 已经开始跑了，而它会认领到空气。
            seen.set(rt.has_pending());
        });
        assert!(
            seen.get(),
            "投递闭包跑的时候槽还是空的 ⇒ 顺序写反了（先投后记）"
        );

        // 投完槽还在，等那一轮来认领
        match rt.begin_turn(false) {
            TurnOrigin::Woken(w) => {
                assert_eq!(w.pack_id, "pack-1");
                assert_eq!(w.message_ids, vec!["m-1".to_owned()]);
            }
            other => panic!("该认领 pack-1：{other:?}"),
        }
    }
}
