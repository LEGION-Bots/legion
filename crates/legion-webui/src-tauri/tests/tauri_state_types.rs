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
//! 2. 扫所有取 state 的地方，T 必须在里面
//! 3. **另一条测试**保证 `MANAGED` 没腐烂 —— 每一项都必须真的出现在
//!    某个 `.manage(...)` 附近，否则说明白名单过期了
//!
//! ## ⚠️ 三种取 state 的写法，失败方式不同
//!
//! | 写法 | 没 manage 时 | 隐蔽程度 |
//! |---|---|---|
//! | `State<'_, T>`（命令参数） | 调用时返回 `state not managed` | 有错，看得见 |
//! | `app.state::<T>()` | **panic** | 明显 |
//! | `app.try_state::<T>()` | 返回 `None` | ⚠️⚠️ **最隐蔽** |
//!
//! `try_state` 是 2026-11-20（#640）为「记日志失败不能把发事件搞挂」引进的 ——
//! 那个 `else { return; }` 是对的，但**如果类型名写错了，它就永远 `return`**：
//! 编译绿、测试绿、真机上日志一次都不写，且**不报任何错**。
//! ⇒ 它必须和 `State` 同等对待。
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
    "PlatformState",       // MCP manager + Roots
    "AgentState",          // agent 服务（枚举：Ready / Broken）
    "TodoDb",              // 待办库
    "AppLog",              // 日志写入器
    "SessionId",           // 本次会话 id
    "UpdateState",         // 更新器手上那一次更新（检查 → 下载 → 装，三段同一个版本）
    "PreviewNavAllowlist", // MCP hub 预览的动态放行集合（守卫 + 两条 IPC 命令共用）
    "WebhookState",        // webhook 接收端（config + 跑着的 listener，设置页三条命令共用）
    "DeepLinkQueue",       // `legion://` 深链队列（deeplink.rs；`deep_link_take` 取走）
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

/// 从 `pos` 之后取出类型路径（允许 `::` 分隔，取到 `>` 或其它字符）。
fn type_after(line: &str, pos: usize) -> String {
    line[pos..]
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
        .collect()
}

/// 取路径最后一段（`crate::logging_bridge::AppLog` ⇒ `AppLog`）。
fn last_segment(ty: &str) -> String {
    ty.rsplit("::").next().unwrap_or(ty).to_string()
}

/// 从**一行源码**里取出所有被取用的 state 类型（只保留路径最后一段）。
///
/// 三种写法都认：`State<'_, T>` / `state::<T>()` / `try_state::<T>()`。
///
/// ## ⚠️ `try_state::<` 里含 `state::<` 子串
///
/// 所以必须先扫 `try_state::<`，再扫 `state::<` 时把它那一段排除掉。
/// 否则 `try_state::<Foo>()` 会被数成两处 —— 不影响上面的白名单判断，
/// 但会让「扫到多少处」这个防空转断言变得不可信。
///
/// 抽成纯函数是为了能单独测（`state_types()` 要读文件系统，没法喂夹具）。
fn types_in_line(line: &str) -> Vec<String> {
    let t = line.trim();
    // 注释里会写**反例**（本仓库的注释就写了，含本文件头），不能算
    if t.starts_with("//") || t.starts_with("*") {
        return Vec::new();
    }

    let mut out = Vec::new();

    // ① 命令参数：`State<'_, T>`
    if let Some(pos) = line.find("State<'_,") {
        let ty = type_after(line, pos + "State<'_,".len());
        if !ty.is_empty() {
            out.push(last_segment(&ty));
        }
    }

    // ② `try_state::<T>()` —— 必须先扫（它的字面里含 `state::<`）
    for (pos, _) in line.match_indices("try_state::<") {
        let ty = type_after(line, pos + "try_state::<".len());
        if !ty.is_empty() {
            out.push(last_segment(&ty));
        }
    }

    // ③ `state::<T>()` —— 排除 `try_state` 里的那一段
    //
    // ⚠️ 用 `ends_with("try_")` 而不是算偏移：`try_` 是 4 个字符，
    //    我第一版写成 `&line[pos - 5..pos] == "try_"` —— 错了**一位**，
    //    `try_state::<Foo>()` 被数成两处（是测试抓到的，不是看出来的）。
    for (pos, _) in line.match_indices("state::<") {
        if line[..pos].ends_with("try_") {
            continue;
        }
        let ty = type_after(line, pos + "state::<".len());
        if !ty.is_empty() {
            out.push(last_segment(&ty));
        }
    }

    out
}

/// 收集所有取 Tauri state 的地方 —— 返回 (文件, 类型, 行号)。
fn state_types() -> Vec<(String, String, usize)> {
    let mut out = Vec::new();
    for f in rs_files() {
        let s = std::fs::read_to_string(&f).unwrap_or_default();
        let fname = f.file_name().unwrap().to_string_lossy().to_string();
        for (i, line) in s.lines().enumerate() {
            for ty in types_in_line(line) {
                out.push((fname.clone(), ty, i + 1));
            }
        }
    }
    out
}

/// ⭐⭐ **每个取 state 的类型都必须被 `.manage()` 过。**
///
/// 红的样子：加了一条命令，`State` 里写了个壳没管理的类型 ——
/// 编译绿、测试绿，真机上那个命令一调就报 `state not managed`。
///
/// ⚠️ `try_state::<T>()` 写错类型**连报错都没有** —— 它永远返回 `None`，
/// 调用方 `else { return; }` 静默跳过（#640 的日志就写在这种路径上）。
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

    // 注释行不算（`// .manage(db)` 这种被注释掉的不算数）。
    //
    // ⚠️ 2026-12-02 实测出来的洞：原版 ①/② 都不排除注释行，
    // 而「注释掉一行 `.manage()`」恰恰是破坏它最自然的写法。
    // 变异：把 `.manage(update_cmds::UpdateState::default())` 改成
    // `// MUTATION: .manage(...)` ⇒ **本测试依旧全绿**（整行删掉才红）。
    // 那意味着白名单可以挂在一条已经不生效的注释上。
    let is_code = |l: &str| {
        let t = l.trim();
        !t.starts_with("//") && !t.starts_with('*')
    };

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
            // 注释掉的不算 —— 否则白名单会挂在一条已不生效的行上
            if !is_code(line) {
                return false;
            }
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

// ══════════════════════════════════════════════════════════════════
// 扫描器自身的判据
// ══════════════════════════════════════════════════════════════════
//
// ⚠️ 为什么这些必须有：`state_types()` 要读文件系统，喂不了夹具
// ⇒ 抽出了 `types_in_line()`。**没有这一组，扩展扫描可能是空转**：
// 加了 `try_state::<` 的匹配分支，但如果写错了前缀，上面那条白名单测试
// 依然全绿（它只是没扫到东西而已，而「没扫到」和「都合法」在断言里长得一样）。

/// 三种写法各喂一行，看认不认得出来。
#[test]
fn 一行里三种写法都认得出来() {
    // ① 命令参数
    assert_eq!(
        types_in_line("    platform: tauri::State<'_, PlatformState>,"),
        vec!["PlatformState"]
    );
    // ② 代码里取（panic 版）
    assert_eq!(
        types_in_line("    let log = app.state::<logging_bridge::AppLog>().0.clone();"),
        vec!["AppLog"]
    );
    // ③ 代码里取（静默 None 版）—— 路径带 `::`，只留最后一段
    assert_eq!(
        types_in_line(
            "        let Some(log) = self.app.try_state::<crate::logging_bridge::AppLog>() else {"
        ),
        vec!["AppLog"]
    );
}

/// ⚠️ `try_state::<` 里含 `state::<` 子串 —— 不能数成两处。
///
/// 数成两处本身不改判断，但会让 `state_types().len()` 虚高，
/// 而那个数正是防空转断言的依据。
#[test]
fn try_state_不会被数成两处() {
    let got = types_in_line("self.app.try_state::<Foo>()");
    assert_eq!(
        got,
        vec!["Foo"],
        "`try_state::<` 含 `state::<` 子串，被数成了多处：{got:?}"
    );
}

/// 注释里的反例不算（本仓库注释里写了不少 `State<'_, WrongType>` 的例子）。
#[test]
fn 注释行不算() {
    assert!(types_in_line("// try_state::<Foo>()").is_empty());
    assert!(types_in_line(" * /// State<'_, Foo>").is_empty());
    assert!(types_in_line("    // let x = app.state::<Bar>();").is_empty());
}

/// ⭐ 防空转 ②：`try_state` 那一处必须**真的扫到了**。
///
/// 这一条守的是「扩展了扫描」本身 —— 而不是「扫描结果合法」。
#[test]
fn 扫到了_try_state_的用法() {
    let states = state_types();
    let hit = states
        .iter()
        .any(|(f, ty, _)| f == "agent_cmds.rs" && ty == "AppLog");
    assert!(
        hit,
        "没扫到 `agent_cmds.rs` 里的 `try_state::<AppLog>()` —— \
         要么扫描逻辑没生效，要么那行被删了。\n\
         ⚠️ 这处是 #640 的日志落点：扫不到它，那条 `else {{ return; }}` \
         写错类型时不会有任何东西变红（编译绿、测试绿、真机上日志一次不写）。\n\
         扫到的全部：{states:?}"
    );
}

/// ⭐⭐ **`AgentEvent::Error` 分支必须真的调日志落点**（#640）
///
/// # 为什么必须单独守这一条
///
/// 上面所有「取的 state 类型合法」的测试**都守不住它**。
/// 实测：把 `self.log_to_file(...)` 那一行删掉，本文件 **7 条全绿** ——
/// 因为 `log_to_file` 方法本身还在（里面的 `try_state` 依然被扫到），
/// 只是**没人调它**。
///
/// 而那一行正是 release 包里错误原文的**唯一落点**：
/// 界面已改成兜底文案，打包版的 stderr 是 `/dev/null`。
/// 删掉它 ⇒ 用户报错后，日志里 `grep` 命中 0 次，只能靠「它没出现」反推。
///
/// # ⚠️ 这是文本级判据，有局限
///
/// 它认的是「`AgentEvent::Error` 那一臂里出现了 `log_to_file(`」。
/// 重构把处理挪进另一个函数时它会红 —— 那是**该更新测试**，不是该删测试。
#[test]
fn error_分支真的调了日志落点() {
    let path = src_dir().join("agent_cmds.rs");
    let s = std::fs::read_to_string(&path).unwrap_or_default();
    let lines: Vec<&str> = s.lines().collect();

    let is_code = |l: &str| {
        let t = l.trim();
        !t.starts_with("//") && !t.starts_with('*')
    };

    // ① 找 `AgentEvent::Error {` 那一臂
    let Some(start) = lines
        .iter()
        .position(|l| is_code(l) && l.trim().starts_with("AgentEvent::Error {"))
    else {
        panic!(
            "在 agent_cmds.rs 里找不到 `AgentEvent::Error {{` 的 match 臂 —— \
             要么事件改名了，要么这条测试的定位词过期了。\n\
             ⚠️ 这一臂是 release 包里错误原文**唯一落点**，不能默默丢失。"
        );
    };

    // ② 该臂的范围：到下一个 `AgentEvent::` / `_ =>` 为止
    let end = lines[start + 1..]
        .iter()
        .position(|l| {
            is_code(l) && (l.trim().starts_with("AgentEvent::") || l.trim().starts_with("_ =>"))
        })
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());

    // ③ 范围内必须出现调用（排除注释行 —— 注释里写一遍不算）
    let called = lines[start..end]
        .iter()
        .any(|l| is_code(l) && l.contains("log_to_file("));

    assert!(
        called,
        "`AgentEvent::Error` 分支里**没有调用 `log_to_file(`**（agent_cmds.rs:{}~{end}）。\n\
         \n\
         ⚠️⚠️ release 构建里界面上只剩兜底文案，这一臂是错误原文的唯一落点。\n\
         没有它 = 用户报错后日志里查不到任何东西（打包版 stderr 是 /dev/null）。\n\
         \n\
         实测过：删掉那一行，本文件其它测试**全绿** —— 所以这条不能少。",
        start + 1
    );
}
