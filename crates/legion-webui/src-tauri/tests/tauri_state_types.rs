//! **`State<'_, T>` 里的 `T` 必须是 `.manage()` 过的类型** —— 一条结构性防线。
//!
//! # 为什么需要它（2026-11-14 真机撞的）
//!
//! 我写了：
//!
//! ```ignore
//! async fn set_mcp_server_enabled(
//!     agents: tauri::State<'_, agent_cmds::AgentService>,  // ← 错
//! )
//! ```
//!
//! 而壳里 `.manage(agent_state)` 管的是 **`AgentState`**（枚举），
//! 根本不存在 `AgentService` 这个 State。
//!
//! ## ⚠️ 三层绿灯，只有真机会红
//!
//! | 检查 | 结果 | 为什么拦不住 |
//! |---|---|---|
//! | `cargo check` | ✅ | `State<T>` 是**运行时**解析的泛型 |
//! | `cargo test` | ✅ | 单测不启动 Tauri，碰不到 State |
//! | `npm run typecheck` | ✅ | 前端只发一个命令名字符串 |
//!
//! 真机症状：点开关 → 转一下 → 什么都不变（**而且当时连错误都不显示**）。
//!
//! # 做法：白名单 + 反腐烂检查
//!
//! 1. 下面 `MANAGED` 列出壳里 `.manage()` 的类型
//! 2. 扫所有 `State<'_, T>`，T 必须在里面
//! 3. **另一条测试**保证 `MANAGED` 没腐烂 —— 每一项都必须真的出现在
//!    某个 `.manage(...)` 附近，否则说明白名单过期了
//!
//! ⚠️ 为什么白名单不自动扫出来（试过，失败了）：`.manage(agent_state)` 的是**变量**，
//! 要反查 `let agent_state = match ... { => AgentState::Ready(..) }` 里的类型 ——
//! 文本匹配根本认不准，扫出来会得到 `"match"` 这种垃圾，
//! 结果是**测试自己坏了**（第一次跑就红了，红的是测试不是代码）。
//! 手写白名单 + 反腐烂检查，比"智能"匹配可靠得多。

use std::path::{Path, PathBuf};

/// ⭐ 壳里用 `.manage()` 注册过的 State 类型。
///
/// **加一个新的 `.manage(...)` 时，记得把类型加到这里** ——
/// 不然用它的命令会被 `每个_state_类型都被_manage_过` 拦下（那正是我们要的）。
const MANAGED: &[&str] = &[
    "PlatformState", // MCP manager + Roots
    "AgentState",    // agent 服务（枚举：Ready / Broken）
    "TodoDb",        // 待办库
    "AppLog",        // 日志写入器
    "SessionId",     // 本次会话 id
];

fn src_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR = crates/legion-webui/src-tauri
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rs_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(src_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// 收集所有 `State<'_, T>` 里的 T（跳过注释行）。
fn state_types() -> Vec<(String, String, usize)> {
    let mut out = Vec::new();
    for f in rs_files() {
        let s = std::fs::read_to_string(&f).unwrap_or_default();
        let fname = f.file_name().unwrap().to_string_lossy().to_string();
        for (i, line) in s.lines().enumerate() {
            let t = line.trim();
            // 注释里会写**反例**（本仓库的注释就写了），不能算
            if t.starts_with("//") || t.starts_with("*") {
                continue;
            }
            let Some(pos) = line.find("State<'_,") else {
                continue;
            };
            let rest = &line[pos + "State<'_,".len()..];
            let ty: String = rest
                .chars()
                .skip_while(|c| c.is_whitespace())
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            if ty.is_empty() {
                continue;
            }
            let last = ty.rsplit("::").next().unwrap_or(&ty).to_string();
            out.push((fname.clone(), last, i + 1));
        }
    }
    out
}

/// ⭐⭐ **每个 `State<'_, T>` 的 T 都必须被 `.manage()` 过。**
///
/// 红的样子：加了一条命令，`State` 里写了个壳没管理的类型 ——
/// 编译绿、测试绿，真机上那个命令一调就报 `state not managed`。
#[test]
fn 每个_state_类型都被_manage_过() {
    let states = state_types();
    assert!(
        states.len() >= 20,
        "只扫到 {} 处 State —— 文本匹配坏了（先修测试，别信结论）",
        states.len()
    );

    let mut bad = Vec::new();
    for (file, ty, line) in &states {
        if !MANAGED.contains(&ty.as_str()) {
            bad.push(format!("  {file}:{line}  State<'_, {ty}>"));
        }
    }

    assert!(
        bad.is_empty(),
        "这些 State 的类型**没被 .manage() 管理过** ——\n\
         编译能过，但真机上一调这个命令就返回 \"state not managed\"：\n{}\n\
         \n\
         已知被 manage 的类型：{MANAGED:?}\n\
         \n\
         ⚠️ 这个 bug 的特征是「三层绿灯」（check / test / typecheck 全绿），\n\
         只有真机点一下才红。2026-11-14 就栽过：写成 `State<'_, AgentService>`，\n\
         而壳里 manage 的是 `AgentState`。\n\
         \n\
         修法：要么改用已有的 State（多半你要的类型包在它里面），\n\
         要么在 main.rs 加 `.manage()` 并把这个类型加进 `MANAGED`。",
        bad.join("\n")
    );
}

/// ⭐ **白名单不能腐烂** —— 每一项都必须真的被某个 `.manage()` 管着。
///
/// 为什么需要这条：如果哪天某个 `.manage()` 被删了/改名了，而 `MANAGED` 里
/// 还留着旧名字，**上一条测试就会放行一个实际不存在的类型** —— 防线失效但不报错。
///
/// # 两种 manage 形状都要认
///
/// ```ignore
/// .manage(PlatformState { mcp, roots })   // ① 直接给类型
/// .manage(db)                             // ② 给变量 —— 回去找 `let db = ...`
/// ```
///
/// ⚠️ ② 那种**不能靠固定距离找**：`let db = match init_db() {...}` 在 1161 行，
/// 而 `.manage(db)` 在 1353 行 —— 隔着 190 行。
/// （我第一版用「.manage 前后 5 行」的窗口，结果 **`TodoDb` 被判过期**，
///   而它明明是被 manage 的 —— 那是**测试错了不是代码错**。）
#[test]
fn 白名单里的每一项都真的被_manage_了() {
    let mut all = String::new();
    for f in rs_files() {
        all.push_str(&std::fs::read_to_string(&f).unwrap_or_default());
        all.push('\n');
    }
    let lines: Vec<&str> = all.lines().collect();

    /// `.manage(ident)` 里的 ident（不是类型时）
    fn manage_var(line: &str) -> Option<String> {
        let i = line.find(".manage(")?;
        let rest = &line[i + ".manage(".len()..];
        let ident: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        // 后面紧跟 `)` 才算「纯变量」；`PlatformState {` 或 `X(` 是类型
        let after = rest[ident.len()..].trim_start();
        if ident.is_empty() || !after.starts_with(')') {
            return None;
        }
        Some(ident)
    }

    let mut stale = Vec::new();
    for ty in MANAGED {
        let found = lines.iter().any(|line| {
            // ① `.manage(Type...)` —— 同一行
            if line.contains(".manage(") && line.contains(ty) {
                return true;
            }
            // ② `.manage(var)` —— 去找 var 的 `let` 声明，看那一段里有没有这个类型
            let Some(var) = manage_var(line) else {
                return false;
            };
            let decl = format!("let {var}");
            lines.iter().enumerate().any(|(j, l)| {
                let t = l.trim();
                if !t.starts_with(&decl) {
                    return false;
                }
                // `let var = match ... { => Type::Variant(..) }` 会跨十几行
                let hi = (j + 20).min(lines.len());
                lines[j..hi].iter().any(|x| x.contains(ty))
            })
        });
        if !found {
            stale.push(*ty);
        }
    }

    assert!(
        stale.is_empty(),
        "`MANAGED` 里这些类型**找不到对应的 .manage()** —— 白名单过期了：\n  {stale:?}\n\
         \n\
         ⚠️ 过期白名单的危险：上一条测试会**放行**一个实际不存在的 State 类型，\n\
         防线静默失效。删掉的类型请从 `MANAGED` 里移除。"
    );
}

/// 防空转：至少要能扫到几条真实命令（防止 `src_dir()` 指错地方导致全绿）。
#[test]
fn 扫到了真实的命令() {
    let states = state_types();
    assert!(
        !states.is_empty(),
        "一个 State 都没扫到 —— `src_dir()` 是不是指错了？"
    );
    // 顺带确认几个已知命令在里面
    let joined: String = states
        .iter()
        .map(|(f, t, l)| format!("{f}:{l} {t}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        joined.contains("PlatformState"),
        "扫到的 State 里没有 PlatformState —— 结果不可信：\n{joined}"
    );
}
