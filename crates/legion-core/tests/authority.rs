//! 授权表的行为测试 —— **纯函数，不需要 Tauri / 窗口 / 真 agent**。
//!
//! 用**假身份**（一个字符串 id）就能验 —— 这正是"权限是规则层、不卡 `ides-core`"的意思。
//!
//! ## 这些测试验的是**判据**，不是实现
//!
//! 每条都对应 D8 / 本次讨论里定下的一条规矩。规矩变了，测试就该变 ——
//! 如果测试只是"跟着代码写的"，它就没有价值。

use legion_core::{AuthorityTable, Principal, Reason, ToolHints, ToolPolicy, ToolRef};

fn t(wb: &str, tool: &str) -> ToolRef {
    ToolRef::new(wb, tool)
}

/// 一个典型场景：管家 + 阿呆；自媒体工作台 + 支付工作台
fn 场景() -> (AuthorityTable, ToolRef, ToolRef) {
    let mut table = AuthorityTable::new();
    let 发布 = t("自媒体工作台", "publish_post"); // 危险不可逆 ✓
    let 看行情 = t("股票工作台", "quote"); // 只读 ✗

    table
        .grant(&Principal::Human, "adai", 发布.clone(), ToolPolicy::Ask)
        .unwrap();
    table
        .grant(&Principal::Human, "adai", 看行情.clone(), ToolPolicy::Allow)
        .unwrap();

    (table, 发布, 看行情)
}

// ============ 一、缺省 ============

#[test]
fn 缺省是拒绝不是允许() {
    // 这条决定了「新增工作台/工具时默认是安全的」——
    // 忘了配 = 用不了，而不是"悄悄全开"
    let table = AuthorityTable::new();
    let d = table.decide("adai", &t("随便什么台", "随便什么工具"));

    assert_eq!(d.policy, ToolPolicy::Deny);
    assert_eq!(d.reason, Reason::Default);
    assert!(d.denied());
}

#[test]
fn 表里没这个人也没这条工具_一样拒绝() {
    let (table, 发布, _) = 场景();
    // 人不对
    assert!(table.decide("er", &发布).denied());
    // 工具不对
    assert!(table
        .decide("adai", &t("自媒体工作台", "delete_all"))
        .denied());
}

// ============ 二、三态 ============

#[test]
fn 显式允许才放行() {
    let (table, _, 看行情) = 场景();
    let d = table.decide("adai", &看行情);
    assert!(d.allowed());
    assert_eq!(d.reason, Reason::Granted(ToolPolicy::Allow));
}

#[test]
fn 审批不是放行_要停机点() {
    let (table, 发布, _) = 场景();
    let d = table.decide("adai", &发布);

    assert!(!d.allowed(), "Ask 不该被当成 Allow");
    assert!(d.needs_consent());
    assert!(!d.denied());
}

#[test]
fn 显式写禁止也是禁止() {
    let mut table = AuthorityTable::new();
    let tool = t("支付工作台", "transfer");
    table
        .grant(&Principal::Human, "adai", tool.clone(), ToolPolicy::Deny)
        .unwrap();
    assert!(table.decide("adai", &tool).denied());
}

#[test]
fn 决策能被说出来_便于审计() {
    // 授权表要解决的是"审计环节" ⇒ "为什么放行/拒绝"必须能被说出来
    let (table, 发布, _) = 场景();
    let s = table.decide("adai", &发布).to_string();
    assert!(s.contains("自媒体工作台·publish_post"), "要有工具地址：{s}");
    assert!(s.contains("审批"), "要有策略：{s}");
}

// ============ 三、⭐ 自授防线（最重要的两条）============

#[test]
fn agent不能改授权表() {
    // D8：「管家能【用】平台能力，但不能【改授权表】」
    // 如果 agent 能改表 ⇒ 给自己写一条 Allow ⇒ 自授 ⇒ 整套权限白设
    let mut table = AuthorityTable::new();
    let tool = t("自媒体工作台", "publish_post");

    let 管家 = Principal::Agent("管家".into());
    let err = table
        .grant(&管家, "管家", tool.clone(), ToolPolicy::Allow)
        .unwrap_err();

    assert!(table.decide("管家", &tool).denied(), "没写进去才对");
    assert!(err.to_string().contains("不能改授权表"), "{err}");
}

#[test]
fn agent连收回自己的权限都不行() {
    // 反方向也一样：能"收"就能间接影响别人（比如先删掉再重写）
    let (mut table, 发布, _) = 场景();
    let 管家 = Principal::Agent("管家".into());
    assert!(table.revoke(&管家, "adai", &发布).is_err());
    // 原有那条不该被动到
    assert!(table.decide("adai", &发布).needs_consent());
}

#[test]
fn 只有人类能改() {
    let mut table = AuthorityTable::new();
    let tool = t("自媒体工作台", "publish_post");
    assert!(table
        .grant(&Principal::Human, "adai", tool.clone(), ToolPolicy::Allow)
        .is_ok());
    assert!(table.decide("adai", &tool).allowed());
}

#[test]
fn 委派不可传递_是结构上没有这个操作() {
    // 不是"禁止传递"，是**没有任何路径**能把权限转给别人：
    // 改表唯一的门是 Principal::Human，而 agent 永远不是 Human。
    // ⇒ B 拿到的权限，没有任何 API 能转给 C。
    let (mut table, 发布, _) = 场景();

    let 阿呆 = Principal::Agent("adai".into());
    // 阿呆想把"发布"这条转给 er —— **连表达的 API 都没有**（只能被拒绝）
    assert!(table
        .grant(&阿呆, "er", 发布.clone(), ToolPolicy::Allow)
        .is_err());

    assert!(
        table.decide("er", &发布).denied(),
        "er 不该因为阿呆的操作拿到任何东西"
    );
    assert!(
        table.decide("adai", &发布).needs_consent(),
        "阿呆自己那条不变"
    );
}

// ============ 四、工具地址（workbench 是本质，不只是防撞名）============

#[test]
fn 同名工具在不同工作台互不影响() {
    // 两个工作台都有个叫 `export` 的工具 —— 授了一个不等于授了另一个
    let mut table = AuthorityTable::new();
    table
        .grant(
            &Principal::Human,
            "adai",
            t("股票工作台", "export"),
            ToolPolicy::Ask,
        )
        .unwrap();

    assert!(table
        .decide("adai", &t("股票工作台", "export"))
        .needs_consent());
    assert!(
        table.decide("adai", &t("自媒体工作台", "export")).denied(),
        "另一个工作台的同名工具不该被顺带放行"
    );
}

#[test]
fn 同一个工作台的权限不会漏到别人身上() {
    let mut table = AuthorityTable::new();
    table
        .grant(
            &Principal::Human,
            "adai",
            t("支付工作台", "transfer"),
            ToolPolicy::Allow,
        )
        .unwrap();
    assert!(table.decide("adai", &t("支付工作台", "transfer")).allowed());
    assert!(table.decide("er", &t("支付工作台", "transfer")).denied());
}

// ============ 五、改主意 ============

#[test]
fn 同一条重复授权是覆盖不留两行() {
    let mut table = AuthorityTable::new();
    let tool = t("自媒体工作台", "publish_post");

    table
        .grant(&Principal::Human, "adai", tool.clone(), ToolPolicy::Deny)
        .unwrap();
    table
        .grant(&Principal::Human, "adai", tool.clone(), ToolPolicy::Allow)
        .unwrap();

    assert_eq!(table.grants().len(), 1, "该覆盖，不该留两行打架");
    assert!(table.decide("adai", &tool).allowed());
}

#[test]
fn 收回之后就回到缺省拒绝() {
    let (mut table, 发布, _) = 场景();
    table.revoke(&Principal::Human, "adai", &发布).unwrap();
    let d = table.decide("adai", &发布);
    assert!(d.denied());
    assert_eq!(d.reason, Reason::Default);
}

// ============ 六、⭐ server 自报的提示不进决策 ============

#[test]
fn 工具自报只读_也不能免检() {
    // 标准原文：ToolAnnotations 全是 **hints**，
    // "Clients should **never** make tool use decisions based on ToolAnnotations
    //  received from untrusted servers."
    //
    // 这条测试的意义：**一个自称只读的工具，表里没写 ⇒ 照样 Deny**。
    // （如果哪天有人"优化"成"只读的就放行"，这条会红。）
    let table = AuthorityTable::new();
    let tool = t("某个第三方工作台", "read_something");

    // 就算它这么自称 —— 也没有任何参数能把它喂进 decide()
    let hints = ToolHints {
        read_only_hint: Some(true),
        destructive_hint: Some(false),
    };
    let _ = hints; // 证明它存在，但决定不了任何事

    assert!(table.decide("adai", &tool).denied());
}

#[test]
fn 自报提示的建议默认值里没有允许() {
    // "别人的自述只能让事情更谨慎，不能让它更宽松"
    for hints in [
        ToolHints::default(),
        ToolHints {
            read_only_hint: Some(true),
            destructive_hint: Some(false),
        },
        ToolHints {
            read_only_hint: Some(false),
            destructive_hint: Some(true),
        },
    ] {
        assert_ne!(
            hints.suggest_default(),
            ToolPolicy::Allow,
            "自报再好也只能建议「审批」，不能建议「允许」：{hints:?}"
        );
    }
}

// ============ 七、能存成配置（人会去读、去审）============

#[test]
fn 授权表能序列化成人看得懂的形状() {
    let (table, _, _) = 场景();
    let json = serde_json::to_string_pretty(&table).unwrap();

    // 键名是工具地址 —— 人能一眼看懂"这条是哪个台的哪个工具"
    assert!(json.contains("自媒体工作台"), "{json}");
    assert!(json.contains("publish_post"), "{json}");
    assert!(json.contains("\"ask\""), "策略要是可读的小写：{json}");

    // 回得去
    let back: AuthorityTable = serde_json::from_str(&json).unwrap();
    assert_eq!(back, table);
}
