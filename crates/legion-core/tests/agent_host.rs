//! agent 契约的行为测试 —— **用桩验语义，等 `ides-core` 来了换真实现**。
//!
//! ## 为什么要用桩（不是偷懒）
//!
//! 我们要验的是**契约的形状**：进出口够不够、给的东西对不对、语义清不清楚。
//! 这些都**不依赖真内核** —— 真内核反而会把它搅浑（分不清"是契约错了还是内核错了"）。
//!
//! （skill 那条：**桩验语义，真验端到端** —— 两件事都要做，但顺序是先桩后真。）
//!
//! ## 桩不是模拟器
//!
//! 它不"假装智能"，只做两件事：**记下你给它什么**、**按约定吐事件**。
//! 每次跑结果一样 —— 跟 AGENTS.md §2.1 的 mock 哲学一致。

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use legion_core::domain::input::Input;
use legion_core::domain::AgentIdentity;
use legion_core::{
    AgentEvent, AgentEventSink, AgentHost, AgentSpec, HostError, PlatformToolset, ToolDescriptor,
    WorkbenchMount,
};

// ============ 桩：一个不聪明的 agent 内核 ============

/// 记下收到的每个 `AgentSpec`；`submit` 时按剧本吐一串事件。
///
/// ⚠️ 2026-10-24：`create` 时装 sink（不再每次 `run` 传），
/// `submit` 立刻返回（不再有 `Reply` 返回值）—— 跟真实实现同一个形状。
#[derive(Default)]
struct FakeHost {
    created: RefCell<Vec<AgentSpec>>,
    /// 每个 agent 一个事件出口（`create` 时装进来的）
    sinks: RefCell<std::collections::HashMap<String, Arc<dyn AgentEventSink>>>,
    /// 有没有 turn 在跑（`is_busy` 的假实现）
    busy: RefCell<std::collections::HashSet<String>>,
    /// 收到过几次 abort（按 handle 数）—— 用来断言「STOP 真的送到了内核」
    aborted: RefCell<std::collections::HashMap<String, usize>>,
    /// 被 destroy 掉的 handle（#1523）—— 用来断言「移除真的先卸载了运行态」
    destroyed: RefCell<std::collections::HashSet<String>>,
    /// **收到过的每条输入，按顺序** —— 用来断言「谁说的」这个信息没在
    /// 契约里丢掉（#292 / #276：`submit` 收 `Input` 而不是裸 `&str`）。
    received: RefCell<Vec<Input>>,
}

impl AgentHost for FakeHost {
    type Handle = String;

    fn create(
        &self,
        spec: &AgentSpec,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<Self::Handle, HostError> {
        self.created.borrow_mut().push(spec.clone());
        self.sinks.borrow_mut().insert(spec.id().to_string(), sink);
        Ok(spec.id().to_string())
    }

    fn submit(&self, handle: &Self::Handle, input: impl Into<Input>) -> Result<(), HostError> {
        // 这个 FakeHost 只关心正文（测试在验事件串，不验来源）——
        // 但**来源仍然是可观测的**，见 `submit_能区分_user_和_system` 那条用例。
        let input = input.into();
        let message = input.text().to_string();
        self.received.borrow_mut().push(input);
        let sink = self
            .sinks
            .borrow()
            .get(handle)
            .cloned()
            .ok_or_else(|| HostError::NoSuchAgent(handle.clone()))?;

        let tid = "adai#1".to_string();
        // 假装跑了一轮（**含 iter 层**，跟真实形状一致）：
        //   turn_start → iter 1（正文 → 工具 → 正文）→ iter_done → done
        sink.emit(AgentEvent::TurnStart {
            turn_id: tid.clone(),
        });
        sink.emit(AgentEvent::IterStart {
            turn_id: tid.clone(),
            iter: 1,
        });
        sink.emit(AgentEvent::Delta {
            turn_id: tid.clone(),
            iter: 1,
            text: format!("（收到：{message}）"),
        });
        sink.emit(AgentEvent::ToolCall {
            turn_id: tid.clone(),
            iter: 1,
            call_id: "c1".into(),
            name: "get-time".into(),
            args: "{}".into(),
        });
        sink.emit(AgentEvent::ToolResult {
            turn_id: tid.clone(),
            iter: 1,
            call_id: "c1".into(),
            name: "get-time".into(),
            result: "2026-10-14".into(),
            ok: true,
            elapsed_ms: 12,
            detail: String::new(),
        });
        sink.emit(AgentEvent::Delta {
            turn_id: tid.clone(),
            iter: 1,
            text: "现在是 2026-10-14。".into(),
        });
        sink.emit(AgentEvent::IterDone {
            turn_id: tid.clone(),
            iter: 1,
            has_message: true,
            end_reason: None,
        });
        sink.emit(AgentEvent::Done {
            turn_id: tid,
            elapsed_ms: None,
            last_finish: None,
            usage: None,
        });
        Ok(())
    }

    fn is_busy(&self, handle: &Self::Handle) -> bool {
        self.busy.borrow().contains(handle)
    }

    fn abort(&self, handle: &Self::Handle) -> Result<(), HostError> {
        // 桩也遵守契约：**没有这个 agent 就报错，不假装成功**。
        if !self.sinks.borrow().contains_key(handle) {
            return Err(HostError::NoSuchAgent(handle.clone()));
        }
        *self.aborted.borrow_mut().entry(handle.clone()).or_insert(0) += 1;
        Ok(())
    }

    fn destroy(&self, handle: &Self::Handle) -> Result<(), HostError> {
        // 桩也遵守契约的两个要点（#1523）：
        // ① 幂等 —— 没建过 / 已卸载过都 Ok（移除场景里这是正常竞态）。
        // ② 真从「活跃表」摘掉 —— sink 拿掉，之后 submit 会 NoSuchAgent，
        //    模拟「停机后循环不在了，消息只会躺在队列里」。
        self.sinks.borrow_mut().remove(handle);
        self.destroyed.borrow_mut().insert(handle.clone());
        Ok(())
    }
}

/// 把所有事件按顺序攒起来（测试用）
#[derive(Default)]
/// ⚠️ 用 `Mutex` 而不是 `RefCell`：契约要求 `Send + Sync`（事件可能跨线程来），
/// `RefCell` **不是 `Sync`** ⇒ 塞不进 `Arc<dyn AgentEventSink>`。
/// 这正是「实现方自己上锁」那句话的体现。
struct Collector {
    events: Mutex<Vec<AgentEvent>>,
    /// 顺便验一件事：sink 能不能在过程中做副作用（真实实现要往 IPC 转发）
    seen_deltas: Mutex<usize>,
}

impl AgentEventSink for Collector {
    fn emit(&self, event: AgentEvent) {
        // ⚠️ 2026-10-24：`&self` 了 —— 要实现方自己上锁（契约不该替实现决定）
        let is_delta = matches!(event, AgentEvent::Delta { .. });
        let mut ev = self.events.lock().unwrap_or_else(|e| e.into_inner());
        ev.push(event);
        drop(ev);
        if is_delta {
            *self.seen_deltas.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        }
    }
}

fn 一份规格() -> AgentSpec {
    AgentSpec::new(
        AgentIdentity {
            id: "adai".into(),
            home: "/tmp/legion/adai".into(),
            workspace: "/tmp/legion/workspace/adai".into(),
        },
        "/tmp/legion/adai/config.toml".into(),
        vec![WorkbenchMount {
            id: "自媒体工作台".into(),
            name: "自媒体工作台".into(),
            tools: vec![
                ToolDescriptor {
                    icons: vec![],
                    name: "publish_post".into(),
                    description: Some("发一条内容".into()),
                    input_schema: None,
                    ui_resource: None,
                    visibility: None,
                    entrypoints: None,
                },
                ToolDescriptor {
                    icons: vec![],
                    name: "delete_draft".into(),
                    description: None,
                    input_schema: None,
                    ui_resource: None,
                    visibility: None,
                    entrypoints: None,
                },
            ],
        }],
        // ⭐ 平台工具：真实用法就是拿内置工具集那一份（不用手写）
        PlatformToolset::legion_default().tools().to_vec(),
        None,
    )
}

// ============ ① create ============

#[test]
fn create收到的是房间名_路径_和三样东西() {
    let host = FakeHost::default();
    let spec = 一份规格();

    let handle = host.create(&spec, Arc::new(Collector::default())).unwrap();
    assert_eq!(handle, "adai");

    let got = host.created.borrow();
    assert_eq!(got.len(), 1);
    // ⚠️ config 是**路径**，不是解析后的结构 —— legion 不解析它（D8「能发现就算胜利」）
    assert!(got[0].config.ends_with("config.toml"));
    assert!(got[0].home().ends_with("adai"));
    assert_eq!(got[0].workbenches.len(), 1);
}

#[test]
fn create把工作台的工具面一起交过去() {
    // 只有"工作台 id"是不够的 —— agent 得知道它有哪些工具（靠名字/说明决定调不调，D8）
    let host = FakeHost::default();
    host.create(&一份规格(), Arc::new(Collector::default()))
        .unwrap();

    let got = host.created.borrow();
    let wb = &got[0].workbenches[0];
    assert_eq!(wb.id, "自媒体工作台");
    assert_eq!(wb.tools.len(), 2);
    assert_eq!(wb.tools[0].name, "publish_post");
    assert_eq!(wb.tools[0].description.as_deref(), Some("发一条内容"));
}

#[test]
fn create把平台工具也一起交过去() {
    // ⭐ 平台工具（legion 自己的，非 MCP）跟工作台**并列**交给 agent ——
    // 在 agent 眼里两者形状一样（都是 ToolDescriptor），差别只在来源/传输。
    let host = FakeHost::default();
    host.create(&一份规格(), Arc::new(Collector::default()))
        .unwrap();

    let got = host.created.borrow();
    let names: Vec<&str> = got[0]
        .platform_tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    // ⚠️ 2026-11-13：样本原先用 `legion_theme`，那个工具已删（#453）。换成 `legion_account`。
    assert!(
        names.contains(&"legion_account"),
        "平台工具没交过去：{names:?}"
    );
}

#[test]
fn 平台工具和工作台工具是两列_来源分得开() {
    // ⚠️ 为什么不把它们混成一列：**来源**是信息（将来审计/授权要用）。
    // 混了之后"这条工具是谁给的"就查不出来了。
    let host = FakeHost::default();
    host.create(&一份规格(), Arc::new(Collector::default()))
        .unwrap();

    let got = host.created.borrow();
    let wb_tools: Vec<&str> = got[0].workbenches[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();

    assert!(
        !wb_tools.contains(&"legion_account"),
        "平台工具漏进工作台那一列了"
    );

    // ⚠️ 断言**语义**（哪些工具在），不写死数量 ——
    //    数量会随「加一条平台工具」而变，那不是回归，是这个集在长大。
    //    （2026-10-17：加 `legion_show` 时这条断言挂了，它写死 len == 1。）
    let names: Vec<&str> = got[0]
        .platform_tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(names.contains(&"legion_account"), "账户工具不在内置集里");
    assert!(!names.is_empty(), "内置集不该是空的");
}

#[test]
fn 同一个房间可以被重建_但每次都是新的把手() {
    // 现在不规定"重复 create 算不算错"（还没这个需求）——
    // 但**必须能重复调**（比如崩溃后重建），不能炸
    let host = FakeHost::default();
    assert!(host
        .create(&一份规格(), Arc::new(Collector::default()))
        .is_ok());
    assert!(host
        .create(&一份规格(), Arc::new(Collector::default()))
        .is_ok());
    assert_eq!(host.created.borrow().len(), 2);
}

// ============ ② submit ============

#[test]
fn submit的过程和终态都走同一串事件() {
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink.clone()).unwrap();

    host.submit(&h, "现在几点").unwrap();

    // ⚠️ 2026-10-24：终态也在事件流里（`Done`），**不再有返回值**
    assert_eq!(
        sink.events.lock().unwrap().clone(),
        vec![
            AgentEvent::TurnStart {
                turn_id: "adai#1".into()
            },
            AgentEvent::IterStart {
                turn_id: "adai#1".into(),
                iter: 1
            },
            AgentEvent::Delta {
                turn_id: "adai#1".into(),
                iter: 1,
                text: "（收到：现在几点）".into()
            },
            AgentEvent::ToolCall {
                turn_id: "adai#1".into(),
                iter: 1,
                call_id: "c1".into(),
                name: "get-time".into(),
                args: "{}".into()
            },
            AgentEvent::ToolResult {
                turn_id: "adai#1".into(),
                iter: 1,
                call_id: "c1".into(),
                name: "get-time".into(),
                result: "2026-10-14".into(),
                ok: true,
                elapsed_ms: 12,
                detail: String::new()
            },
            AgentEvent::Delta {
                turn_id: "adai#1".into(),
                iter: 1,
                text: "现在是 2026-10-14。".into()
            },
            AgentEvent::IterDone {
                turn_id: "adai#1".into(),
                iter: 1,
                has_message: true,
                end_reason: None
            },
            AgentEvent::Done {
                turn_id: "adai#1".into(),
                elapsed_ms: None,
                last_finish: None,
                usage: None,
            },
        ]
    );
}

#[test]
fn submit立刻返回_不等turn跑完() {
    // ⭐ 这条是 2026-10-24 那次大改的**根本理由**：
    //    旧契约 `run(...) -> Result<Reply>` 强制调用方阻塞到 turn 结束，
    //    而前端是事件驱动的，根本不需要等。
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink.clone()).unwrap();

    let t0 = std::time::Instant::now();
    host.submit(&h, "x").unwrap();
    let cost = t0.elapsed();

    // FakeHost 是同步吐完的，所以这条在假实现上只能验「签名是 ()」
    // （真实现的「立刻返回」由 legion-ides 的 `submit 立刻返回` 那条测试守）
    assert!(
        cost < std::time::Duration::from_millis(50),
        "submit 花了 {cost:?}"
    );

    // 而事件**已经全到了**（假实现是同步的）—— 说明不需要等返回值
    assert_eq!(*sink.seen_deltas.lock().unwrap(), 2);
}

#[test]
fn sink能在过程中做副作用_不必等run返回() {
    // 这条是流式的**根本理由**：UI 要"一个字一个字出来"，不能等 run 返回才有内容
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink.clone()).unwrap();
    host.submit(&h, "x").unwrap();
    assert_eq!(
        *sink.seen_deltas.lock().unwrap(),
        2,
        "过程里就该能收到增量，而不是攒到最后"
    );
}

#[test]
fn 终态也在事件流里_但done不带正文() {
    // ⚠️ 2026-10-24 改设计：旧版是「过程走事件，终态走返回值」，
    // 那强制调用方阻塞到 turn 结束。现在终态也走事件（`Done` / `Error`）。
    //
    // ⭐ 但 `Done` **不带正文** —— 正文已经逐字经 `Delta` 流过了，
    // 再发一遍 = 前端要么渲染两遍，要么得自己去重。契约层就把它掐掉。
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink.clone()).unwrap();
    host.submit(&h, "x").unwrap();

    let events = sink.events.lock().unwrap().clone();

    // ① 有且只有一个 Done，而且是最后一个
    let done_at: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, AgentEvent::Done { .. }))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(done_at.len(), 1, "一轮应当恰好一个 Done");
    assert_eq!(done_at[0], events.len() - 1, "Done 必须是最后一个事件");

    // ② Done 只带 turn_id（+ 可选耗时）—— 结构上就没有 text 字段
    //    ⚠️ 这条用**模式匹配穷举**而不是 `..`：将来有人给 Done 加字段，
    //       这里会编译失败，比运行时断言更早挡住。
    match &events[events.len() - 1] {
        AgentEvent::Done {
            turn_id,
            elapsed_ms,
            last_finish: _,
            usage: _,
        } => {
            assert_eq!(turn_id, "adai#1");
            assert_eq!(*elapsed_ms, None, "适配器不掐表，耗时由前端算");
        }
        other => panic!("最后应当是 Done，实际: {other:?}"),
    }

    // ③ 正文只经 Delta 到达，且拼起来就是全文
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Delta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "（收到：x）现在是 2026-10-14。");
}

#[test]
fn 没创建的agent不能submit() {
    let host = FakeHost::default();
    let err = host.submit(&"不存在".to_string(), "x").unwrap_err();

    assert_eq!(err, HostError::NoSuchAgent("不存在".into()));
}

#[test]
fn 内核失败能被表达出来() {
    // 重要：**失败要能表达**（跟 list_agents 那个 Result 同一个理由）——
    // 不能靠"空字符串"让上层猜
    let err = HostError::Kernel("模型加载失败".into());
    assert!(err.to_string().contains("模型加载失败"));
}

// ============ ③ 这个契约为什么"够用" ============

#[test]
fn 进出口按需求长到五个_依然不多() {
    // 这条测试是**文档**：如果有人想往 AgentHost 上加方法，
    // 先回答"这是第几个进出口、哪个需求逼出来的" —— 煊说过「进出口没那么多」。
    //
    // 五个，各有明确需求，没有一个是「将来可能要」：
    // - create（实例化 + 装事件出口）/ submit（投消息）/ is_busy（读忙闲）
    // - abort（2026-10 加，用户按 STOP 要打断当前一轮）
    // - destroy（#1523，2026-12-13 加，移除 agent 前要先放掉 redb 文件锁）
    //
    // 依然没有 list / status / stop —— 没有需求就别加。destroy 不是 stop：
    // abort 只打断一轮、实例还在，destroy 是终止实例、释放全部资源。
    //
    // ⚠️ `is_busy` 的理由（2026-10-24）：上游明确说「**不要靠事件维护忙闲状态**」
    //    （万一 `Done` 没发出去，靠事件重建的状态会永久失真）⇒ 直接读内核真实状态。
    //
    // 实现上怎么保证？靠 **review**，不靠测试。
    let _ = "AgentHost = create / submit / is_busy / abort / destroy";
}

#[test]
fn 契约不预设并发模型() {
    // ⚠️ 2026-10-24 改：契约**语义不再是阻塞的**（`submit` 立刻返回），
    //    所以「能连续跑两轮」现在验的是：**handle 可复用 + 事件不串台**。
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink.clone()).unwrap();

    host.submit(&h, "第一句").unwrap();
    host.submit(&h, "第二句").unwrap();

    let all = sink.events.lock().unwrap().clone();
    let done = all
        .iter()
        .filter(|e| matches!(e, AgentEvent::Done { .. }))
        .count();
    assert_eq!(done, 2, "两轮各有一个 Done");
    // 两轮的正文都能在事件流里找到
    let text: String = all
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Delta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(text.contains("第一句"), "实际: {text}");
    assert!(text.contains("第二句"), "实际: {text}");
}

// ============ abort（用户按 STOP） ============

/// STOP 必须真的送到内核 —— 不是「前端改个状态就算停了」。
///
/// ⚠️ 这条测的是**契约的形状**：`abort` 有没有到达实现。
/// 真正的「打断之后 turn 怎么收尾」是内核的事，在 `ides-core` 那边测。
#[test]
fn abort把停止请求送到内核() {
    let host = FakeHost::default();
    let h = host
        .create(&一份规格(), Arc::new(Collector::default()))
        .unwrap();

    host.abort(&h).unwrap();

    let n = host.aborted.borrow().get(&h).copied().unwrap_or(0);
    assert_eq!(n, 1, "内核应该收到一次 abort");
}

/// **反复按 STOP 不是错误** —— 用户连点几下很正常。
///
/// 内核那边重复 abort 就是重复置标志（幂等），不该报错。
#[test]
fn 重复abort不报错() {
    let host = FakeHost::default();
    let h = host
        .create(&一份规格(), Arc::new(Collector::default()))
        .unwrap();

    for _ in 0..3 {
        host.abort(&h).expect("重复 abort 不该报错");
    }
    assert_eq!(*host.aborted.borrow().get(&h).unwrap(), 3);
}

/// ⭐ **停止一个不存在的 agent 必须报错**（不能假装成功）。
///
/// 跟 `is_busy` 刻意不同：
/// - `is_busy` 问「状态」⇒ 没有 agent 就是「不忙」，兜底是诚实的
/// - `abort` 是「动作」⇒ 静默成功会让前端以为 STOP 生效了，实际什么都没发生
///
/// 判据：**查询可以兜底，动作不能假装。**
#[test]
fn abort一个不存在的agent要报错_不能假成功() {
    let host = FakeHost::default();

    let err = host.abort(&"没这个人".to_string()).unwrap_err();

    match err {
        HostError::NoSuchAgent(id) => assert_eq!(id, "没这个人"),
        other => panic!("该报 NoSuchAgent，实际: {other:?}"),
    }
}

// ============ #292 / #276：`submit` 的「谁说的」 ============
//
// ⚠️ 这组用例验的**不是**上游怎么处理 origin（那是 ides-core 的事），
//    而是 **legion 的契约有没有把「谁说的」这个信息弄丢**。
//    旧签名 `submit(&str)` 会把它压成「永远是用户说的」——
//    那时「继续」按钮没法表达自己不是用户打的字。

#[test]
fn submit_能区分_user_和_system() {
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink).unwrap();

    // 老写法（裸 &str）⇒ 用户说的
    host.submit(&h, "我打的字").unwrap();
    // 新写法 ⇒ 界面插的
    host.submit(&h, Input::system("用户点击了「继续」"))
        .unwrap();
    host.submit(&h, Input::user("又是我打的")).unwrap();

    let got = host.received.borrow();
    assert_eq!(got.len(), 3, "三条都该到内核手上");
    assert!(got[0].is_user(), "裸 &str 默认是用户说的（向后兼容）");
    assert_eq!(got[0].text(), "我打的字");
    assert!(
        !got[1].is_user(),
        "⭐ system 必须能表达出来 —— 否则「继续」只能伪装成用户消息"
    );
    assert!(got[2].is_user());
}

#[test]
fn destroy_幂等_且摘表后不能再submit() {
    let host = FakeHost::default();
    let h = host
        .create(&一份规格(), Arc::new(Collector::default()))
        .unwrap();

    // 第一次 destroy：记下 handle。
    host.destroy(&h).unwrap();
    assert!(host.destroyed.borrow().contains(&h));

    // 第二次 destroy（幂等）：不报错。移除场景里「已经没了」是正常竞态。
    host.destroy(&h).unwrap();

    // 停机后循环不在了 ⇒ submit 找不到出口，报错（不能假成功）。
    let e = host.submit(&h, Input::user("喂")).unwrap_err();
    assert_eq!(e, HostError::NoSuchAgent(h));

    // 从没建过的 agent 直接 destroy 也 Ok（幂等）。
    host.destroy(&"从来没建过".to_string()).unwrap();
}

#[test]
fn 注入消息的正文原样到达_不被改写() {
    let host = FakeHost::default();
    let sink = Arc::new(Collector::default());
    let h = host.create(&一份规格(), sink).unwrap();

    let text = "用户点击了「继续」，请接着往下做。";
    host.submit(&h, Input::system(text)).unwrap();

    let got = host.received.borrow();
    assert_eq!(
        got[0].text(),
        text,
        "正文一个字都不能改 —— 前端看到的就是内核收到的"
    );
}
