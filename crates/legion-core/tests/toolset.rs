//! **平台工具集** 的行为 —— 从外部看它是不是"够 agent 用"。
//!
//! ⚠️ 判据（AGENTS.md §3）：`cargo test -p legion-core` **不依赖 Tauri** 就能过。
//! 这个文件里没有窗口、没有文件系统、没有 IPC —— 只有纯数据。

use legion_core::PlatformToolset;

#[test]
fn 内置集不是空的() {
    // 空格子 = 这一跳白做（"有物料"是它存在的意义）
    let set = PlatformToolset::legion_default();
    assert!(!set.is_empty(), "legion 内置工具集不该是空的");
}

#[test]
fn 内置集里有legion_theme() {
    let set = PlatformToolset::legion_default();
    let names: Vec<&str> = set.tools().iter().map(|t| t.name.as_str()).collect();
    assert!(
        names.contains(&"legion_theme"),
        "缺 legion_theme，有的是：{names:?}"
    );
}

#[test]
fn 每条工具都要有说明() {
    // agent 靠说明决定调不调 —— 没有说明的工具等于没暴露
    for t in PlatformToolset::legion_default().tools() {
        let d = t.description.as_deref().unwrap_or("");
        assert!(!d.trim().is_empty(), "工具 {} 没有说明", t.name);
    }
}

#[test]
fn 工具名不重复() {
    // 重名 = agent 分不清该调哪个
    let set = PlatformToolset::legion_default();
    let mut names: Vec<&str> = set.tools().iter().map(|t| t.name.as_str()).collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total, "工具有重名");
}

#[test]
fn 空集是合法的() {
    // 没有工具不是错误状态 —— 只是"还没有"
    let empty = PlatformToolset::new(vec![]);
    assert!(empty.is_empty());
    assert_eq!(empty.tools().len(), 0);
}

#[test]
fn 构造可复现() {
    // 前端列表每次打开都该一样（不然 UI 会莫名跳动）
    assert_eq!(
        PlatformToolset::legion_default(),
        PlatformToolset::legion_default(),
    );
}

#[test]
fn 能自己组一个集() {
    // 将来"加一个平台工具"= 往这里传一条，不用改别处
    use legion_core::ToolDescriptor;
    let custom = PlatformToolset::new(vec![ToolDescriptor {
        name: "legion_clock".to_string(),
        description: Some("读当前时间".to_string()),
        input_schema: Some(serde_json::json!({"type": "object", "properties": {}})),
        ui_resource: None,
    }]);
    assert_eq!(custom.tools().len(), 1);
    assert_eq!(custom.tools()[0].name, "legion_clock");
}
