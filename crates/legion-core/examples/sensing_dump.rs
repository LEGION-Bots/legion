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
    compose, HostnameSensor, LegionSensor, MemoryActiveAgent, PlatformSensor, Sensor,
    SessionFocusSensor, TimeSensor,
};
use std::sync::Arc;

fn main() {
    println!("=== 默认清单（不含 session-focus）===\n");

    // ⚠️ 顺序 = 装配顺序（稳定在前、易变在后）
    let sensors: Vec<Box<dyn Sensor>> = vec![
        Box::new(LegionSensor),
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
}
