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
fn 内置集里有legion_account_账户工具() {
    let set = PlatformToolset::legion_default();
    let names: Vec<&str> = set.tools().iter().map(|t| t.name.as_str()).collect();
    assert!(
        names.contains(&"legion_account"),
        "缺 legion_account，有的是：{names:?}"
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
        icons: vec![],
        name: "legion_clock".to_string(),
        description: Some("读当前时间".to_string()),
        input_schema: Some(serde_json::json!({"type": "object", "properties": {}})),
        ui_resource: None,
        visibility: None,
        entrypoints: None,
    }]);
    assert_eq!(custom.tools().len(), 1);
    assert_eq!(custom.tools()[0].name, "legion_clock");
}

/// ⭐ `legion_audit` 的 description 必须写清「`ok` 不能用来筛业务失败」。
///
/// # 为什么锁这段文本
///
/// `ok` 的语义是**技术成功**（工具跑起来了吗），不是业务成功。
/// 但这个区别**光说「ok 不是业务成功」不够** —— t1 实测时读完仍然
/// 绕了两圈：他知道 `ok=true` 不代表成功，但**不知道该拿它筛什么**。
///
/// 缺的是那句**推论**：「⇒ 别拿 `ok` 筛业务上失败」。
///
/// ⇒ 所以这里锁的不是措辞，是**「判据 + 推论」必须成对出现**。
/// 只写判据不写推论，读的人还得自己推一遍（而 agent 那一遍可能推歪）。
#[test]
fn audit_description_says_what_ok_cannot_be_used_for() {
    let set = PlatformToolset::legion_default();
    let audit = set
        .tools()
        .iter()
        .find(|t| t.name == "legion_audit")
        .expect("legion_audit 必须在平台声明里");

    let desc = audit.description.as_deref().unwrap_or_default();

    // ① 判据本身
    assert!(desc.contains("技术成功"), "要写清 ok 是技术成功：{desc}");
    assert!(desc.contains("不是业务成功"), "要说清它**不是**什么");

    // ② ⭐ 推论（缺的就是这句）
    assert!(
        desc.contains("别拿 `ok` 筛"),
        "⚠️ 只写「ok 不是业务成功」不够 —— 必须给出推论「别拿它筛业务失败」，\
         否则读的人（尤其 agent）还得自己推一遍，可能推歪"
    );

    // ③ 替代方案：那该看什么
    assert!(
        desc.contains("返回内容"),
        "否认一个用法之后必须给出替代方案，不然读的人无所适从"
    );
}

/// ⭐⭐ **`legion_show` 的 desc 把「产物默认要展示」说出来**（2026-11-26）
///
/// # 守的是什么
///
/// 同一条规矩在 `guidance()` 里也有一份（`host_contract.rs` 的
/// `prompt_tells_agent_to_show_artifacts_not_just_link`）—— 两份不是重复：
/// guidance 是「每次会话都注入的整体纪律」，desc 是「这一行工具」；
/// **agent 挑工具时看的是 desc，不会回头翻 guidance**。
///
/// # ⚠️ 为什么只查关键词、不抄全文
///
/// desc 有 200 字硬上限（`toolset_desc_rules.rs`），调措辞是常态。
/// 抄全文 ⇒ 改一个字就双份维护，最后一定有人为了让它绿而放宽成 `contains("")`。
/// 判据只锁「意思在不在」：① 这是**默认**动作 ② 别只贴路径。
///
/// # ⚠️ 这是字符串级断言，为什么可以
///
/// 一般反对「文件里出现过这个串」—— 同串多处、改别处照样绿。
/// 这里不同：判的就是**一段面向 agent 的文案**，文案本身就是唯一交付物；
/// 而且它被 200 字闸门夹着，不存在「加一段更长的把关键词遮掉」这种走法。
#[test]
fn legion_show_的_desc_说了产物默认要展示() {
    let set = PlatformToolset::legion_default();
    let t = set
        .tools()
        .iter()
        .find(|t| t.name == "legion_show")
        .expect("该有 legion_show");
    let desc = t.description.as_deref().unwrap_or_default();

    assert!(
        desc.contains("默认交付动作"),
        "desc 没写清「这是产物的默认交付动作」—— agent 会继续以为 show 只是可选项：{desc}"
    );
    assert!(
        desc.contains("别只贴路径"),
        "desc 没说「别只贴路径」—— 只给链接等于把「看」留在外面：{desc}"
    );
}
