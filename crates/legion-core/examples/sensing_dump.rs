//! 手验工具：看一眼感知层**真实输出**长什么样。
//!
//! ```bash
//! cargo run -p legion-core --example sensing_dump
//! ```
//!
//! ## 为什么要这个
//!
//! 单测断言的是「有 platform / 有 cwd」，但**看不出拼起来像不像话**：
//! 顺序对不对、内容是不是给人（给模型）看的、时间精度是不是太高。
//!
//! `AGENTS.md` §3 的「实测：`cargo run --example <手验工具>` 看真数据」。
//! 加新 sensor 时先跑这个，比读代码快。

use legion_core::sensing::{
    compose, AgentLevelSensor, AgentMemorySource, BuildSensor, HostnameSensor, LegionSensor,
    MemoryActiveAgent, PlatformSensor, Sensor, SessionFocusSensor, TimeSensor,
};
use std::sync::Arc;

/// 手验用的假条数源 —— 只认识 `t3`。
struct FakeCounts(Vec<(&'static str, Option<usize>)>);

impl AgentMemorySource for FakeCounts {
    fn rem_count_of(&self, agent_id: &str) -> Option<usize> {
        self.0
            .iter()
            .find(|(id, _)| *id == agent_id)
            .and_then(|(_, n)| *n)
    }
}

fn main() {
    println!("=== 默认清单（不含 session-focus）===\n");

    // ⚠️ 顺序 = 装配顺序（稳定在前、易变在后）
    let sensors: Vec<Box<dyn Sensor>> = vec![
        Box::new(LegionSensor),
        Box::new(BuildSensor),
        Box::new(PlatformSensor),
        Box::new(HostnameSensor),
        Box::new(TimeSensor),
    ];

    let mut readings = Vec::new();
    for s in &sensors {
        let r = s.read();
        println!("[{:>10}] {r:?}", s.name());
        readings.extend(r);
    }

    println!("\n--- compose 结果（ides-core 会包上 <perception> 标签）---");
    match compose(&readings) {
        Some(body) => println!("{body}"),
        None => println!("(空 —— 完全不注入)"),
    }

    println!("\n=== session-focus 三种状态 ===\n");
    let src = Arc::new(MemoryActiveAgent::new());

    for (label, active) in [
        ("Unknown（没人写状态）", None),
        ("Mine（用户在看 t1）", Some("t1")),
        ("Elsewhere（用户在看 t2）", Some("t2")),
    ] {
        match active {
            Some(id) => src.set(Some(id)),
            None => src.set(None::<String>),
        }
        let sensor = SessionFocusSensor::new("t1", src.clone());
        let r = sensor.read();
        println!("{label:<26} -> {r:?}");
    }

    println!("\n=== agent-level（自己的等级，#528）=== \n");
    for (label, count) in [
        ("t3 = 160 条", Some(160usize)),
        ("t3 = 3 条（未满 Lv.1）", Some(3)),
        ("读不出来（没 create / 读失败）", None),
    ] {
        let sensor = AgentLevelSensor::new(
            "t3",
            Arc::new(FakeCounts(vec![("t3", count), ("adai", Some(3664))])),
        );
        let r = sensor.read();
        println!("{label:<30} -> {r:?}");
        // ⚠️ 同事的 3664 条就在同一个源里 —— 看这个 sensor 会不会把它念出来
        match compose(&r) {
            Some(body) => println!("{:<30}    compose: {body}", ""),
            None => println!("{:<30}    compose: (空 —— 一个字都不注入)", ""),
        }
    }
}
