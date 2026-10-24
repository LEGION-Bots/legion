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

use legion_core::{
    AgentEvent, AgentEventSink, AgentHost, AgentSpec, HostError, PlatformToolset, Reply,
    ToolDescriptor, WorkbenchMount,
};

// ============ 桩：一个不聪明的 agent 内核 ============

/// 记下收到的每个 `AgentSpec`，并对 `run` 吐固定的事件序列。
#[derive(Default)]
struct FakeHost {
    created: RefCell<Vec<AgentSpec>>,
}

impl AgentHost for FakeHost {
    type Handle = String;

    fn create(&self, spec: &AgentSpec) -> Result<Self::Handle, HostError> {
        self.created.borrow_mut().push(spec.clone());
        Ok(spec.id.clone())
    }

    fn run(
        &self,
        handle: &Self::Handle,
        message: &str,
        sink: &mut dyn AgentEventSink,
    ) -> Result<Reply, HostError> {
        if !self.created.borrow().iter().any(|s| &s.id == handle) {
            return Err(HostError::NoSuchAgent(handle.clone()));
        }
        // 假装跑了一轮：先想 → 调个工具 → 再吐字
        sink.emit(AgentEvent::Delta {
            text: "我看看…".into(),
        });
        sink.emit(AgentEvent::ToolCall {
            name: "get-time".into(),
            args: "{}".into(),
        });
        sink.emit(AgentEvent::ToolResult {
            name: "get-time".into(),
            result: "2026-10-14".into(),
        });
        sink.emit(AgentEvent::Delta {
            text: "现在是 2026-10-14。".into(),
        });
        Ok(Reply {
            message_id: "m1".into(),
            text: format!("（收到：{message}）现在是 2026-10-14。"),
        })
    }
}

/// 把所有事件按顺序攒起来（测试用）
#[derive(Default)]
struct Collector {
    events: Vec<AgentEvent>,
    /// 顺便验一件事：sink 能不能在过程中做副作用（真实实现要往 IPC 转发）
    seen_deltas: usize,
}

impl AgentEventSink for Collector {
    fn emit(&mut self, event: AgentEvent) {
        if matches!(event, AgentEvent::Delta { .. }) {
            self.seen_deltas += 1;
        }
        self.events.push(event);
    }
}

fn 一份规格() -> AgentSpec {
    AgentSpec {
        id: "adai".into(),
        home: "/tmp/legion/adai".into(),
        config: "/tmp/legion/adai/config.toml".into(),
        workbenches: vec![WorkbenchMount {
            id: "自媒体工作台".into(),
            name: "自媒体工作台".into(),
            tools: vec![
                ToolDescriptor {
                    name: "publish_post".into(),
                    description: Some("发一条内容".into()),
                    input_schema: None,
                    ui_resource: None,
                },
                ToolDescriptor {
                    name: "delete_draft".into(),
                    description: None,
                    input_schema: None,
                    ui_resource: None,
                },
            ],
        }],
        // ⭐ 平台工具：真实用法就是拿内置工具集那一份（不用手写）
        platform_tools: PlatformToolset::legion_default().tools().to_vec(),
    }
}

// ============ ① create ============

#[test]
fn create收到的是房间名_路径_和三样东西() {
    let host = FakeHost::default();
    let spec = 一份规格();

    let handle = host.create(&spec).unwrap();
    assert_eq!(handle, "adai");

    let got = host.created.borrow();
    assert_eq!(got.len(), 1);
    // ⚠️ config 是**路径**，不是解析后的结构 —— legion 不解析它（D8「能发现就算胜利」）
    assert!(got[0].config.ends_with("config.toml"));
    assert!(got[0].home.ends_with("adai"));
    assert_eq!(got[0].workbenches.len(), 1);
}

#[test]
fn create把工作台的工具面一起交过去() {
    // 只有"工作台 id"是不够的 —— agent 得知道它有哪些工具（靠名字/说明决定调不调，D8）
    let host = FakeHost::default();
    host.create(&一份规格()).unwrap();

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
    host.create(&一份规格()).unwrap();

    let got = host.created.borrow();
    let names: Vec<&str> = got[0]
        .platform_tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        names.contains(&"legion_theme"),
        "平台工具没交过去：{names:?}"
    );
}

#[test]
fn 平台工具和工作台工具是两列_来源分得开() {
    // ⚠️ 为什么不把它们混成一列：**来源**是信息（将来审计/授权要用）。
    // 混了之后"这条工具是谁给的"就查不出来了。
    let host = FakeHost::default();
    host.create(&一份规格()).unwrap();

    let got = host.created.borrow();
    let wb_tools: Vec<&str> = got[0].workbenches[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();

    assert!(
        !wb_tools.contains(&"legion_theme"),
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
    assert!(names.contains(&"legion_theme"), "主题工具不在内置集里");
    assert!(!names.is_empty(), "内置集不该是空的");
}

#[test]
fn 同一个房间可以被重建_但每次都是新的把手() {
    // 现在不规定"重复 create 算不算错"（还没这个需求）——
    // 但**必须能重复调**（比如崩溃后重建），不能炸
    let host = FakeHost::default();
    assert!(host.create(&一份规格()).is_ok());
    assert!(host.create(&一份规格()).is_ok());
    assert_eq!(host.created.borrow().len(), 2);
}

// ============ ② run ============

#[test]
fn run的过程走信号_终态走返回值() {
    let host = FakeHost::default();
    let h = host.create(&一份规格()).unwrap();
    let mut sink = Collector::default();

    let reply = host.run(&h, "现在几点", &mut sink).unwrap();

    // 终态
    assert_eq!(reply.message_id, "m1");
    assert!(reply.text.contains("2026-10-14"));

    // 过程：顺序 + 内容
    assert_eq!(
        sink.events,
        vec![
            AgentEvent::Delta {
                text: "我看看…".into()
            },
            AgentEvent::ToolCall {
                name: "get-time".into(),
                args: "{}".into()
            },
            AgentEvent::ToolResult {
                name: "get-time".into(),
                result: "2026-10-14".into()
            },
            AgentEvent::Delta {
                text: "现在是 2026-10-14。".into()
            },
        ]
    );
}

#[test]
fn sink能在过程中做副作用_不必等run返回() {
    // 这条是流式的**根本理由**：UI 要"一个字一个字出来"，不能等 run 返回才有内容
    let host = FakeHost::default();
    let h = host.create(&一份规格()).unwrap();
    let mut sink = Collector::default();
    host.run(&h, "x", &mut sink).unwrap();
    assert_eq!(sink.seen_deltas, 2, "过程里就该能收到增量，而不是攒到最后");
}

#[test]
fn 事件里没有done和error_终态由返回值表达() {
    // 设计选择：事件流给"看过程"，返回值给"要结果" —— 不冗余
    let host = FakeHost::default();
    let h = host.create(&一份规格()).unwrap();
    let mut sink = Collector::default();
    let _ = host.run(&h, "x", &mut sink).unwrap();

    for e in &sink.events {
        assert!(
            matches!(
                e,
                AgentEvent::Delta { .. }
                    | AgentEvent::ToolCall { .. }
                    | AgentEvent::ToolResult { .. }
            ),
            "不该出现终态类事件：{e:?}"
        );
    }
}

#[test]
fn 没创建的agent不能run() {
    let host = FakeHost::default();
    let mut sink = Collector::default();
    let err = host.run(&"不存在".to_string(), "x", &mut sink).unwrap_err();

    assert_eq!(err, HostError::NoSuchAgent("不存在".into()));
    assert!(sink.events.is_empty(), "失败了就不该吐事件");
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
fn 进出口只有两个_不需要更多() {
    // 这条测试是**文档**：如果有人想往 AgentHost 上加方法，
    // 先回答"这是第三个进出口吗？" —— 煊说过「进出口没那么多」。
    //
    // 现在的两个：create（实例化）/ run（进出）。
    // 没有 stop / destroy / list / status —— 没有需求就别加。
    //
    // 实现上怎么保证？靠**review**，不靠测试（下面是形式化的提醒）。
    let _ = "AgentHost 只有 create 和 run";
}

#[test]
fn 契约不预设并发模型() {
    // 语义是阻塞的（给消息 → 等回复），但**内部怎么不阻塞不归契约管**。
    // 这条用"能连续跑两轮"来侧面证明 handle 是可复用的（不是一次性消耗品）。
    let host = FakeHost::default();
    let h = host.create(&一份规格()).unwrap();

    let mut a = Collector::default();
    let mut b = Collector::default();
    let r1 = host.run(&h, "第一句", &mut a).unwrap();
    let r2 = host.run(&h, "第二句", &mut b).unwrap();

    assert!(r1.text.contains("第一句"));
    assert!(r2.text.contains("第二句"));
    assert_eq!(a.events.len(), b.events.len(), "两轮各自独立");
}
