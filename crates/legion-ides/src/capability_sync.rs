//! **turn 边界按输入框的开关对齐「付费能力」工具** —— #855 的 `websearch_toggle.rs`
//! 在这里重写成**表驱动**（#867）。
//!
//! # 它干什么
//!
//! ```text
//! Stage::TurnStart
//!   ① 本轮计数清零（`legion-websearch` 5 次 / `legion-datapro` 2 次，各清各的）
//!   ② 一次读出**全部**能力的开关
//!   ③ 算出目标集合，与当前工具表**一次性** diff
//! ```
//!
//! # ⚠️ 为什么是**一个** hook 管全部能力，而不是「一个能力一个 hook」
//!
//! 这是本单（#867）最重要的技术判断。
//!
//! 天真做法：再加一个 `DataproToggleHook`，各自 `sync()`。问题：
//!
//! `workbench_refresh.rs` 那条最贵的经验是 —— **tools 数组在 hashed request prefix
//! 的最前面**，顺序一变，tools + system + 全部历史**全价重算**。
//!
//! 两个 hook 各改一次表，就是**同一个 turn 里两次改表**。而每个 hook 只能看见
//! 自己那一个工具，**没法回答「这一轮整体有没有变」**：
//!
//! | 情形 | 两个 hook 会发生什么 |
//! |---|---|
//! | 两个都「状态没变」 | 两次都跳过 —— 没问题 |
//! | 一个开、一个关 | **两次 add/remove**，中间那张表是**半成品** |
//!
//! 「中间那张表被谁读到」不是理论问题：同一个 `Stage::TurnStart` 上还挂着
//! `chat_log` / `sensing` / `workbench_refresh`，它们的执行顺序不是我们能控的。
//!
//! ⇒ 合成一个 hook：**先读完全部 flag，算完目标集合，再一次性动表**。
//!
//! 这也是本单唯一的大重构，且**只有现在这个时机**：等第三个能力来了再改，就是三次。
//!
//! # ⚠️ 为什么「状态没变 ⇒ 一个 add / remove 都不调」
//!
//! `ToolSet` 内部是 `HashMap`，`specs()` 按 `.values()` 迭代 ⇒ **顺序由 hash 决定**。
//! 实测（12 个工具，集合一字不变，只做 5 轮「全删 + 全装」）：顺序变了 5 轮
//! ⇒ 每轮都在废 prompt cache，用户感觉是「变慢了」，看不出根因。
//!
//! ⇛ 判据同 `workbench_refresh`：**一字不差就一个字节都不动。**
//!
//! # ⚠️ 开关是 **per-agent** 的（= per-conversation）
//!
//! 完整推导在 `websearch_tool.rs` / `datapro_tool.rs` 的 `Runtime` 注释里
//! （`chat_turn` 表没有会话标识，索引就是 `(agent_id, seq DESC)`）。
//!
//! ## 身份在哪绑、值在哪读（两件事，别混）
//!
//! | 什么 | 什么时候定 | 为什么 |
//! |---|---|---|
//! | **绑哪个 agent**（本 hook 的 `agent_id`） | **构造时**，永不变 | `Hook::apply` 拿不到身份（`TurnCtx` 只有 `turn_id`） |
//! | **开关的值** | **每次 `TurnStart` 现读** | 用户可能刚点了 toggle |
//!
//! # ⚠️ 默认值与失败策略
//!
//! 从没表态（文件不存在 / 没这一格）⇒ **开**（2026-12-12 翻转，煊拍板：
//! 怕扣积分而默认关是考虑过度，用户按需关才合适）。显式 `false` 仍照读为关。
//! 但**读文件失败**仍当【关】—— 没读到 ≠ 确认没配过，不能替用户假设开；
//! 关着代价是「这次用不了」，可逆；开着代价是「可能花了用户的钱」。

use std::sync::Arc;

use async_trait::async_trait;
use ides_core::hook::{Hook, Stage};
use ides_core::tool::ToolSet;

use legion_core::domain::asr_tools;
use legion_core::domain::datapro_tools;
use legion_core::domain::ocr_tools;
use legion_core::domain::tts_tools;
use legion_core::domain::websearch_tools;

use crate::datapro_tool::{DataproRuntime, LegionDataproTool};
use crate::media_common::{MediaKind, MediaRuntime};
use crate::websearch_tool::{LegionWebSearchTool, WebSearchRuntime};

/// 媒体三件套的「工具名 ↔ 计数器」。
///
/// ⚠️ 名字从 `legion_core` 读（一处字面量），`MediaKind` 决定拿哪一格计数器。
/// 两张表拼起来的代价比「三处各写一遍名字 + 三处各 match 一次」便宜。
const MEDIA_TOOLS: [(MediaKind, &str); 3] = [
    (MediaKind::Asr, asr_tools::NAME),
    (MediaKind::Tts, tts_tools::NAME),
    (MediaKind::Ocr, ocr_tools::NAME),
];

/// 一次对齐动了什么（诊断 / 测试用）。
///
/// ⚠️ 两个能力**各有自己的字段**，没有「总体 changed」—— 因为「谁变了」和
/// 「有没有变」是两件事：日志里需要知道是哪一颗胶囊动的，而判「要不要动表」
/// 用的是各个自己的能力。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CapabilityReport {
    /// 联网：这一轮开关是开还是关。
    pub websearch_enabled: bool,
    /// 联网：这一轮真把工具装进去了。
    pub websearch_added: bool,
    /// 联网：这一轮真把工具摘掉了。
    pub websearch_removed: bool,

    /// 调研：这一轮开关是开还是关。
    pub datapro_enabled: bool,
    /// 调研：这一轮真把工具装进去了。
    pub datapro_added: bool,
    /// 调研：这一轮真把工具摘掉了。
    pub datapro_removed: bool,

    /// 媒体三件套（#1490）：这一轮开关是开还是关。
    ///
    /// ⚠️ 三个工具**共一个开关** ⇒ 不需要「三个工具各自的 enabled」，
    /// 但「装了/摘了」仍分开记：下一次排查「为什么 TTS 在、OCR 不在」
    /// 时，这两位的差异就是答案。
    pub media_enabled: bool,
    /// 这一轮真把 **任意一个** 媒体工具装进去了。
    pub media_added: bool,
    /// 这一轮真把 **任意一个** 媒体工具摘掉了。
    pub media_removed: bool,
}

impl CapabilityReport {
    /// 有没有动工具表。
    pub fn changed(&self) -> bool {
        self.websearch_added
            || self.websearch_removed
            || self.datapro_added
            || self.datapro_removed
            || self.media_added
            || self.media_removed
    }

    /// 动了几次（诊断用）。
    ///
    /// ⚠️ 媒体那一项**按「一次对齐」算 1**，不是按「动了几个工具」算 3 ——
    /// 这三个工具是同一次开关变化的结果，prompt cache 也只被废一次
    /// （同一轮里连装三个确实会改表三次，但那是同一次决策）。
    pub fn ops(&self) -> usize {
        [
            self.websearch_added,
            self.websearch_removed,
            self.datapro_added,
            self.datapro_removed,
            self.media_added,
            self.media_removed,
        ]
        .iter()
        .filter(|x| **x)
        .count()
    }
}

pub struct CapabilitySyncHook {
    /// **这个 hook 服务哪个 agent**（构造时绑死，见文件头那条两行表）。
    agent_id: String,
    /// 跟 agent 内部用的是**同一张表**（`ToolSet` clone 共享）。
    toolset: ToolSet,
    /// 联网的跨轮状态。`None` = 这个 agent 没接联网（那种环境不该有它）。
    websearch: Option<Arc<WebSearchRuntime>>,
    /// 调研的跨轮状态。`None` = 同上。
    datapro: Option<Arc<DataproRuntime>>,
    /// 媒体三件套的跨轮状态（#1490）。`None` = 同上。
    ///
    /// ⚠️ 一个 `Arc` 管**三个**工具（一个开关、三个计数器）——
    /// 所以下面的 `sync` 里媒体那段不是调 `align` 一次，而是自己一段
    /// （`align` 的签名是一个名字一个开关）。
    media: Option<Arc<MediaRuntime>>,
}

impl CapabilitySyncHook {
    pub fn new(
        agent_id: impl Into<String>,
        toolset: ToolSet,
        websearch: Option<Arc<WebSearchRuntime>>,
        datapro: Option<Arc<DataproRuntime>>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            toolset,
            websearch,
            datapro,
            media: None,
        }
    }

    /// 挂上媒体三件套（#1490）。
    ///
    /// ⚠️ **用 builder 而不是给 `new` 加第五个参数**：`new` 有十几处调用点
    /// （装配 2 处 + 本文件测试一堆），全得跟着加一个 `None` —— 那是纯噪音，
    /// 而且下一加能力又得全部再改一遍。
    pub fn with_media(mut self, media: Option<Arc<MediaRuntime>>) -> Self {
        self.media = media;
        self
    }

    /// 按开关把工具表对齐一次。**幂等**：状态已经对就什么都不做。
    ///
    /// ## ⚠️ 三段式的顺序不能换
    ///
    /// 1. **先读**（全部能力的 flag + 当前工具表的 present）
    /// 2. **再算**（目标集合 vs 现状）
    /// 3. **最后一次执行**（add / remove）
    ///
    /// 把「读」和「执行」交错写（读一个改一个）就退化成了两个 hook 的行为 ——
    /// 中间那张半成品的表会被同 Stage 的其他 hook 看到。
    pub fn sync(&self) -> CapabilityReport {
        let mut report = CapabilityReport::default();

        // ── ① 读：全部能力的开关（`None` = 这个 agent 没接这个能力）──
        let ws_on = self.websearch.as_ref().map(|rt| rt.enabled());
        let dp_on = self.datapro.as_ref().map(|rt| rt.enabled());

        // ── ② 读：当前工具表里有没有 ──
        let ws_present = self.has(websearch_tools::NAME);
        let dp_present = self.has(datapro_tools::NAME);

        // ── ③ 执行：一次性把两边都对齐 ──
        //
        // ⚠️ 两个能力共用**同一份对齐逻辑**（`align`）—— 不是复制两遍。
        //    复制一份的代价：下次改「什么时候该动表」的判据，两处只改一处。
        //    它们真正不同的只有三样：工具名、开关状态来源、执行体构造器。
        let (ws_enabled, ws_added, ws_removed) = align(
            &self.toolset,
            websearch_tools::NAME,
            ws_on,
            ws_present,
            || match &self.websearch {
                Some(rt) => Some(Arc::new(LegionWebSearchTool::new(Arc::clone(rt)))),
                None => None,
            },
        );
        report.websearch_enabled = ws_enabled.unwrap_or(false);
        report.websearch_added = ws_added;
        report.websearch_removed = ws_removed;

        let (dp_enabled, dp_added, dp_removed) = align(
            &self.toolset,
            datapro_tools::NAME,
            dp_on,
            dp_present,
            || match &self.datapro {
                Some(rt) => Some(Arc::new(LegionDataproTool::new(Arc::clone(rt)))),
                None => None,
            },
        );
        report.datapro_enabled = dp_enabled.unwrap_or(false);
        report.datapro_added = dp_added;
        report.datapro_removed = dp_removed;

        // ── 媒体三件套（#1490）：**一个开关、三个工具** ──
        //
        // ⚠️ 不能直接套 `align`：它的签名是「一个名字、一个开关」。
        //    但纪律一样 —— **先把三个 present 读完，再动表**（别读一个改一个）。
        let media_on = self.media.as_ref().map(|rt| rt.enabled());
        let media_present: [bool; 3] = [
            self.has(MEDIA_TOOLS[0].1),
            self.has(MEDIA_TOOLS[1].1),
            self.has(MEDIA_TOOLS[2].1),
        ];

        if let Some(on) = media_on {
            for ((kind, name), present) in MEDIA_TOOLS.iter().zip(media_present) {
                match (on, present) {
                    // 这最常见的一支：一个字节都不动（保护 prompt cache）
                    (true, true) | (false, false) => {}
                    (true, false) => {
                        // 「开着但造不出执行体」不该发生（`media_on` 是 `Some` ⇒ runtime 在）
                        if let Some(tool) = self.media_tool(*kind) {
                            self.toolset.add(tool);
                            report.media_added = true;
                        }
                    }
                    (false, true) => {
                        self.toolset.remove(name);
                        report.media_removed = true;
                    }
                }
            }
            report.media_enabled = on;
        }

        report
    }

    /// 按 `MediaKind` 造执行体（三个工具共一个 runtime）。
    fn media_tool(&self, kind: MediaKind) -> Option<Arc<dyn ides_core::tool::Tool>> {
        let rt = self.media.as_ref()?;
        Some(match kind {
            MediaKind::Asr => Arc::new(crate::asr_tool::LegionAsrTool::new(Arc::clone(rt))),
            MediaKind::Tts => Arc::new(crate::tts_tool::LegionTtsTool::new(Arc::clone(rt))),
            MediaKind::Ocr => Arc::new(crate::ocr_tool::LegionOcrTool::new(Arc::clone(rt))),
        })
    }

    fn has(&self, name: &str) -> bool {
        self.toolset.specs().iter().any(|s| s.name == name)
    }
    /// 一轮开始时该做的事（**`apply` 的全部内容**）。
    ///
    /// ⚠️ 抽出来是为了能测：`Hook::apply` 要 `&mut TurnCtx`，而造一个真的
    /// `TurnCtx` 得把整个 ides-core 的 turn 上下文搬来 —— 那是测「hook 装没装上」，
    /// 不是测「开关对齐对不对」。这两件事本来就该分开验。
    pub fn on_turn_start(&self) -> CapabilityReport {
        // ① 计数清零**先做**：哪怕下面 add/remove 出问题，本轮也该从 0 开始数。
        //    ⚠️ 两个能力**各清各的** —— 共用一个计数器会让「查了 1 次工商」
        //    把「搜 1 次线索」的额度吃掉。
        if let Some(rt) = &self.websearch {
            rt.begin_turn();
        }
        if let Some(rt) = &self.datapro {
            rt.begin_turn();
        }
        // 媒体三件套：**一个 runtime 里三个计数器一起清**
        if let Some(rt) = &self.media {
            rt.begin_turn();
        }
        self.sync()
    }
}

/// **一个能力的对齐动作** —— 两个能力共用这一份逻辑。
///
/// # 返回 `(开关值, 装了吗, 摘了吗)`
///
/// `enabled` 回 `None` 表示「这个能力没接」（`runtime` 是 `None`）—— 调用方据此
/// 不写 report。
///
/// # ⚠️ 为什么抽出来（而不是复制两遍）
///
/// 两个能力的判据必须**一字不差**：
///
/// | 情形 | 动作 |
/// |---|---|
/// | （开, 在）或（关, 不在） | **一个字节都不动**（保护 prompt cache）|
/// | （开, 不在） | `add` 一次 |
/// | （关, 在） | `remove` 一次 |
///
/// 复制一份的代价不是「代码难看」，是**判据漂移**：下次有人只改了一边，
/// 两个付费能力就开始行为不一致，而这种不一致**不会报错** ——
/// 只是某一个能力在特定组合下多废一次 cache。
///
/// ⚠️ `present` 由调用方算（传进来）而不是这里重算：那样 `sync` 能保证
/// 「读完全部 present 再动表」—— 交错读写会退化回两个 hook 的行为。
fn align(
    set: &ToolSet,
    name: &str,
    enabled: Option<bool>,
    present: bool,
    make: impl FnOnce() -> Option<Arc<dyn ides_core::tool::Tool>>,
) -> (Option<bool>, bool, bool) {
    // 没接这个能力 ⇒ 不碰它的工具（`legion_toolset` 里也不会装它）
    let Some(on) = enabled else {
        return (None, false, false);
    };

    match (on, present) {
        // **这是最常见的一支**，也是本文件存在的意义（别废 prompt cache）
        (true, true) | (false, false) => (Some(on), false, false),
        (true, false) => match make() {
            Some(tool) => {
                set.add(tool);
                (Some(on), true, false)
            }
            // 开关开着但造不出执行体 —— 不该发生（`enabled` 非 `None` ⇒ runtime 在）
            None => (Some(on), false, false),
        },
        (false, true) => {
            set.remove(name);
            (Some(on), false, true)
        }
    }
}

#[async_trait]
impl Hook for CapabilitySyncHook {
    fn name(&self) -> &str {
        // ⚠️ 改名了（#867：`websearch-toggle` → `capability-sync`）。旧名字已经没有
        //    消费者 —— 别两个名字都在，那样 `Hooks::add` 会把它们当成两个 hook。
        // ⚠️ 也别跟 `workbench-refresh` / `sensing` / `chat-log` 撞：
        //    `Hooks::add` 返回被顶掉的旧 hook（`None` 才是成功），撞名会静默丢功能。
        "capability-sync"
    }

    fn stage(&self) -> Stage {
        Stage::TurnStart
    }

    async fn apply(&self, _ctx: &mut ides_core::ctx::TurnCtx) -> anyhow::Result<()> {
        let report = self.on_turn_start();
        if report.changed() {
            // ⚠️ 不静默：用户开了开关却用不了 / 关了却还能用，
            //    日志里得能看出「是哪一轮、哪个能力」对齐的。
            tracing::info!(
                target: "legion::capability",
                agent = %self.agent_id,
                websearch = report.websearch_enabled,
                websearch_added = report.websearch_added,
                websearch_removed = report.websearch_removed,
                datapro = report.datapro_enabled,
                datapro_added = report.datapro_added,
                datapro_removed = report.datapro_removed,
                media = report.media_enabled,
                media_added = report.media_added,
                media_removed = report.media_removed,
                ops = report.ops(),
                "付费能力在 turn 边界改变了工具集"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::datapro_tools::MAX_CALLS_PER_TURN as DP_MAX;
    use legion_core::domain::websearch_tools::MAX_CALLS_PER_TURN as WS_MAX;
    use legion_core::preferences::Preferences;
    use std::collections::BTreeMap;

    /// 给 **t2** 设置开关（本文件所有测试的 hook 都绑在 "t2" 上）。
    ///
    /// ⚠️ `None` = **连这个字段都没有**（老用户的文件），不是「false」。
    fn set_flags(root: &std::path::Path, web: Option<bool>, data: Option<bool>) {
        let mk = |v: Option<bool>| {
            v.map(|v| {
                let mut m = BTreeMap::new();
                m.insert("t2".to_string(), v);
                m
            })
        };
        let prefs = Preferences {
            web_search: mk(web),
            data_pro: mk(data),
            ..Default::default()
        };
        legion_core::preferences::save(root, &prefs).unwrap();
    }

    fn names(set: &ToolSet) -> Vec<String> {
        set.specs().into_iter().map(|s| s.name).collect()
    }

    fn has(set: &ToolSet, name: &str) -> bool {
        names(set).iter().any(|n| n == name)
    }

    /// 造一个「两个能力都关着」的环境：toolset 里一个都没有（装配时的正常状态）。
    struct Env {
        set: ToolSet,
        ws: Arc<WebSearchRuntime>,
        dp: Arc<DataproRuntime>,
        dir: tempfile::TempDir,
    }

    fn env() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let ws = Arc::new(WebSearchRuntime::new(dir.path(), Some("t2".into())));
        let dp = Arc::new(DataproRuntime::new(dir.path(), Some("t2".into())));
        Env {
            set: ToolSet::new(),
            ws,
            dp,
            dir,
        }
    }

    fn hook(e: &Env) -> CapabilitySyncHook {
        CapabilitySyncHook::new(
            "t2",
            e.set.clone(),
            Some(Arc::clone(&e.ws)),
            Some(Arc::clone(&e.dp)),
        )
    }

    // ── 基本对齐 ────────────────────────────────────────────

    #[test]
    fn 两个都关_工具本来就不在_什么都不做() {
        let e = env();
        // 默认开之后，要显式关才是「关」；这里测的是「状态已对就不动表」
        set_flags(e.dir.path(), Some(false), Some(false));
        let r = hook(&e).sync();
        assert!(!r.websearch_enabled && !r.datapro_enabled);
        assert!(!r.changed(), "状态已经对，就不该动表（废缓存）");
        assert_eq!(r.ops(), 0);
    }

    #[test]
    fn 只开联网_只装联网() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(false));
        let r = hook(&e).sync();
        assert!(r.websearch_added && !r.datapro_added);
        assert!(has(&e.set, websearch_tools::NAME));
        assert!(!has(&e.set, datapro_tools::NAME));
        assert_eq!(r.ops(), 1);
    }

    #[test]
    fn 只开调研_只装调研() {
        let e = env();
        set_flags(e.dir.path(), Some(false), Some(true));
        let r = hook(&e).sync();
        assert!(r.datapro_added && !r.websearch_added);
        assert!(has(&e.set, datapro_tools::NAME));
        assert!(!has(&e.set, websearch_tools::NAME));
    }

    #[test]
    fn 两个都开_两个都装上() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(true));
        let r = hook(&e).sync();
        assert!(r.websearch_added && r.datapro_added);
        assert!(has(&e.set, websearch_tools::NAME));
        assert!(has(&e.set, datapro_tools::NAME));
        assert_eq!(r.ops(), 2, "两个都从无到有 ⇒ 必然动两次表");
    }

    #[test]
    fn 关掉必须从表里消失_而不是在但拒绝() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(true));
        let h = hook(&e);
        h.sync();
        assert!(has(&e.set, websearch_tools::NAME) && has(&e.set, datapro_tools::NAME));

        set_flags(e.dir.path(), Some(false), Some(false));
        let r = h.sync();
        assert!(r.websearch_removed && r.datapro_removed);
        assert!(!has(&e.set, websearch_tools::NAME));
        assert!(!has(&e.set, datapro_tools::NAME));
    }

    // ── 幂等 + 一个字节都不动 ───────────────────────────────

    #[test]
    fn 状态没变_顺序也必须一字不差() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(true));
        let h = hook(&e);
        h.sync();

        let before = names(&e.set);
        let r = h.sync();
        assert!(!r.changed(), "状态没变就一次 add/remove 都不该有");
        assert_eq!(names(&e.set), before, "顺序也必须一字不差");
    }

    #[test]
    fn 反复对齐不会越装越多() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(true));
        let h = hook(&e);
        for _ in 0..5 {
            h.sync();
        }
        let ws = names(&e.set)
            .iter()
            .filter(|n| n.as_str() == websearch_tools::NAME)
            .count();
        let dp = names(&e.set)
            .iter()
            .filter(|n| n.as_str() == datapro_tools::NAME)
            .count();
        assert_eq!((ws, dp), (1, 1), "幂等：装过就不再装");
    }

    /// ⭐⭐ **本单的核心判据**：两个能力同时翻转，也只在**一个** `TurnStart` 里
    /// 算完再动 —— 而不是两个 hook 各算一遍。
    ///
    /// 这条测的是「一个 hook 能同时看见两个能力」这件事本身。
    /// 如果退回两个 hook，每个 hook 的 `changed()` 都只知道自己那一个，
    /// 就没有任何一处能回答「这一轮整体变了什么」。
    #[test]
    fn 两个能力同时翻转_在同一个_sync_里算完() {
        let e = env();
        // 开局：联网开、调研关
        set_flags(e.dir.path(), Some(true), Some(false));
        let h = hook(&e);
        h.sync();

        // 翻转：联网关、调研开
        set_flags(e.dir.path(), Some(false), Some(true));
        let r = h.sync();

        assert!(r.websearch_removed, "联网该被摘掉");
        assert!(r.datapro_added, "调研该被装上");
        assert_eq!(r.ops(), 2, "两次表操作，但只经过**一个** hook 的一次 sync");
        assert!(!has(&e.set, websearch_tools::NAME));
        assert!(has(&e.set, datapro_tools::NAME));
    }

    // ── 计数分开 ───────────────────────────────────────────

    #[test]
    fn turn_start_两个能力各自清零() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(true));
        let h = hook(&e);

        // 假装上一轮两个都用满了
        for _ in 0..WS_MAX {
            e.ws.take_call();
        }
        for _ in 0..DP_MAX {
            e.dp.take_call();
        }
        assert!(e.ws.take_call().is_some(), "前提：联网已撞上限");
        assert!(e.dp.take_call().is_some(), "前提：调研已撞上限");

        h.on_turn_start();

        assert!(e.ws.take_call().is_none(), "turn 开始必须清联网的计数");
        assert!(e.dp.take_call().is_none(), "turn 开始必须清调研的计数");
    }

    /// ⚠️ 两个计数**不能共用一个池**：用户做一次调研时，查一次工商
    /// 不该把「搜线索」的额度也吃掉。
    #[test]
    fn 两个能力额度不互相抢() {
        let e = env();
        set_flags(e.dir.path(), Some(true), Some(true));
        let h = hook(&e);
        h.on_turn_start();

        // 把调研那两个额度用光
        for _ in 0..DP_MAX {
            assert!(e.dp.take_call().is_none());
        }
        assert!(e.dp.take_call().is_some(), "调研该满了");

        // 联网的额度一次都没动过
        assert!(
            e.ws.take_call().is_none(),
            "⚠️ 调研用满不该让联网也用不了 —— 两个额度池必须分开"
        );
    }

    // ── 保守方向 ───────────────────────────────────────────

    #[test]
    fn 没配过这两个键_按开处理() {
        let e = env();
        let prefs = Preferences {
            submit_mode: Some("send".into()),
            ..Default::default()
        };
        legion_core::preferences::save(e.dir.path(), &prefs).unwrap();

        // 从没表态 ⇒ 默认开，两个都要装上（toolset 初始是空的）
        let r = hook(&e).sync();
        assert!(r.websearch_enabled && r.datapro_enabled);
        assert!(r.websearch_added && r.datapro_added);
        assert!(has(&e.set, websearch_tools::NAME));
        assert!(has(&e.set, datapro_tools::NAME));
    }

    #[test]
    fn 没接某个能力_就不碰它的工具() {
        let e = env();
        // 只有联网，没有调研
        let h = CapabilitySyncHook::new("t2", e.set.clone(), Some(Arc::clone(&e.ws)), None);
        set_flags(e.dir.path(), Some(true), Some(true));

        let r = h.sync();
        assert!(r.websearch_added);
        assert!(!r.datapro_added, "没接调研就不该装它");
        assert!(!r.datapro_enabled);
        assert!(!has(&e.set, datapro_tools::NAME));
    }

    /// ⚠️ 没有身份 ⇒ `enabled()` 恒 false ⇒ 两个都不装（保守方向）。
    #[test]
    fn 没有身份时两个都不装() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Arc::new(WebSearchRuntime::new(dir.path(), None));
        let dp = Arc::new(DataproRuntime::new(dir.path(), None));
        let set = ToolSet::new();
        let h = CapabilitySyncHook::new("t2", set.clone(), Some(ws), Some(dp));

        let r = h.sync();
        assert!(!r.changed(), "没有身份就不该有任何能力");
        assert!(!has(&set, websearch_tools::NAME));
        assert!(!has(&set, datapro_tools::NAME));
    }
}
