//! **静态闸门**：碰进程表的测试必须拿 [`super::TEST_SERIAL`]（#801）。
//!
//! # 为什么这条闸门必须存在
//!
//! `registry` 是**进程内全局表**，而 `register()` 第一句就调 `reap_locked()` ——
//! 它扫的是**全表**，把「已退出」的条目 `t.remove(i)` 静默删掉，**跟 port 无关**。
//! 于是「等自己子进程死讯」的用例会被任何中间调 `register()` 的用例**偷走死讯**：
//! `take_exited(port)` 返回 `None` ⇒ `wait_cdp_ready` 把它当「还活着」⇒ 等满 15 秒。
//!
//! ## 2026-11-21 的实测（#697 / #800）
//!
//! | 组（Linux/WSL，lib 全量 `--test-threads=24`） | 二进制 md5 | ×3 轮结果 |
//! |---|---|---|
//! | 带锁 | `9aadcf23…` | 863 passed / 5 failed，端口竞态 **0/3** |
//! | 去掉锁（= main 原版） | `f83482e0…` | **862 passed / 6 failed**，端口竞态 **3/3** |
//!
//! 起因是 `launch.rs` 里 16 条 `#[test]` **只有 4 处拿锁**，第 1025 行那条漏了。
//! 补上那一行是一次性的；**这条闸门防的是下一次**。
//!
//! ⚠️ 现实是：这个仓库踩过三次同型 —— 进程表并行干扰（#495 加 `TEST_SERIAL`）、
//! 端口复用（`PORT_RESERVED`）、现在这次。前两次的解法都是「加一把锁」，
//! 而**锁只管它自己那个进程**，且**没人检查新用例有没有拿**。
//!
//! # 判据
//!
//! 扫 `src/browser/*.rs` 里每个 `#[test]` / `#[tokio::test]`，看它的**函数体**：
//!
//! | 函数体里 | 要求 |
//! |---|---|
//! | 调了进程表入口（见 [`PROCESS_TABLE_CALLS`] / [`OPEN_CALL`]） | **必须**拿锁 |
//! | 没调 | 不管 |
//!
//! 白名单 [`EXEMPT`] 可以豁免，但**必须写理由**，且会被断言「理由不为空」+
//! 「豁免项确实还存在」—— 白名单过期比没有白名单更毒：它会让闸门静默失效。
//!
//! # 三个自检（没有它们，闸门本身就是假绿）
//!
//! | 自检 | 防的是 |
//! |---|---|
//! | [`扫描器能抓到漏锁的样本`] | 扫描器坏了 ⇒ 什么都不报（静默通过） |
//! | [`扫描器不会被注释里的锁骗过`] | 只在注释里写 `TEST_SERIAL` 就算「有锁」 |
//! | [`扫描器不会冤枉拿了锁的样本`] | 无差别报违规 ⇒ 没有区分力 |
//!
//! ⚠️ 第二条是**真踩过的坑**：`launch.rs:1025` 那条漏锁用例的 doc comment 里
//! 正好写着 `必须拿 TEST_SERIAL`。只做子串匹配的扫描器会把它读成「有锁」，
//! 然后放过真正的违规 —— 这正是本仓库反复出现的「看见 0 和没看见长得一模一样」。
//!
//! # 已知的边界（写清楚，免得当成保证）
//!
//! - **只看函数体**：测试调用了本模块的 helper、而锁在 helper 里 ⇒ 会被判违规。
//!   这是往严格方向错（会红，不会静默放过），要豁免就进 [`EXEMPT`] 写理由。
//! - **按缩进切函数体**（不配平花括号）：依赖 `rustfmt` 把测试体缩进到 `fn` 下面。
//! - **不检查 `legion-ides/tests/browser_tool.rs`**：那个 binary 用跨进程锁
//!   （`browser::test_lock`）+ 自己的 `browser_lock()`，是**另一套机制**，不在本闸门范围。

use std::path::{Path, PathBuf};

/// 调了这些 = 碰**进程内全局进程表** ⇒ 必须拿锁。
///
/// ⚠️ 匹配用「宽松规则」：只要前面不是标识符字符就算（`registry::register(`、
/// `super::register(` 都算）。这些名字不可能指向别的东西。
const PROCESS_TABLE_CALLS: &[&str] = &[
    "register",
    "reap_locked",
    "close_all",
    "close_by_port",
    "wait_cdp_ready",
    "launch_browser",
];

/// `open` 单独列出来 —— 这个名字太常见，必须用严格规则。
///
/// `File::open` / `fs::File::open` 是读文件，跟进程表无关。
/// 判定：前面是 `::` 时，`::` 之前那段必须以 `super` / `self` / `crate` 结尾。
/// 反过来说：**测试里要调本模块的 `open`，写 `open(...)` 或 `super::open(...)`**。
const OPEN_CALL: &str = "open";

/// 白名单：`(文件名, 测试名, 理由)`。
///
/// ⚠️ 三条硬规矩：
/// 1. 理由不能为空（有人写 `""` 就等于「我不知道，但我不想让它红」）。
/// 2. 豁免项**必须真的存在** —— 测试改名/删掉之后白名单自动过期会红，
///    强制你回来删掉这一行（否则白名单越来越长，闸门变成摆设）。
/// 3. 理由要写**为什么这条不碰共享状态**，不是「它一直是绿的」。
const EXEMPT: &[(&str, &str, &str)] = &[];

/// 拿锁的两种写法：
///
/// | 写法 | 出现在 |
/// |---|---|
/// | `let _g = crate::browser::TEST_SERIAL.lock()…` | `launch.rs` / `reclaim_tests.rs` |
/// | `let _g = serial();`（本模块 helper） | `registry_tests.rs` |
///
/// ⚠️ **`let _ = …lock()` 不算** —— guard 立刻 drop，锁等于没拿。
///    这种假锁比不拿锁更毒：肉眼看着「有锁」，行为上完全没有。
fn takes_lock(body: &str) -> bool {
    for line in body.lines() {
        let t = line.trim_start();
        if !t.starts_with("let ") {
            continue;
        }
        let has_lock = t.contains("TEST_SERIAL") || t.contains("serial()");
        if !has_lock {
            continue;
        }
        // `let X = …`，X 不能是裸 `_`（`let _ =` 会立刻释放 guard）
        let after_let = &t["let ".len()..];
        let binding = match after_let.split('=').next() {
            Some(b) => b.trim(),
            None => continue,
        };
        if binding == "_" || binding.is_empty() {
            continue;
        }
        return true;
    }
    false
}

/// 这个函数体调了哪个进程表入口（返回命中的名字，便于报错时指出来）。
fn touches_process_table(body: &str) -> Option<&'static str> {
    for &name in PROCESS_TABLE_CALLS {
        if calls_loose(body, name) {
            return Some(name);
        }
    }
    if calls_open(body) {
        return Some(OPEN_CALL);
    }
    None
}

/// 宽松匹配：`name` 后面跟 `(`，且前面**不是标识符字符**。
fn calls_loose(code: &str, name: &str) -> bool {
    let bytes = code.as_bytes();
    let mut from = 0;
    while let Some(pos) = code[from..].find(name) {
        let at = from + pos;
        from = at + 1;
        if at > 0 {
            let prev = bytes[at - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                continue; // 是更长标识符的一部分
            }
        }
        if code[at + name.len()..].trim_start().starts_with('(') {
            return true;
        }
    }
    false
}

/// 严格匹配 `open(`：排除 `File::open` / `fs::File::open` 这类读文件的调用。
fn calls_open(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut from = 0;
    while let Some(pos) = code[from..].find(OPEN_CALL) {
        let at = from + pos;
        from = at + 1;
        if at > 0 {
            let prev = bytes[at - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                continue;
            }
            if prev == b'.' {
                continue; // 方法调用，不是自由函数
            }
            if prev == b':' && at >= 2 && bytes[at - 2] == b':' {
                let head = &code[..at - 2];
                let ok =
                    head.ends_with("super") || head.ends_with("self") || head.ends_with("crate");
                if !ok {
                    continue; // `File::open` / `fs::File::open`
                }
            }
        }
        if code[at + OPEN_CALL.len()..].trim_start().starts_with('(') {
            return true;
        }
    }
    false
}

/// 一个 `#[test]` 函数。
struct TestFn {
    file: String,
    /// `#[test]` 所在行（1-based），报错时好定位。
    line: usize,
    name: String,
    body: String,
}

/// 把注释和字符串字面量替换成空格（换行保留）—— **这是本闸门最容易出错的一步**。
///
/// 处理的形态：`//` 行注释、`/* */` **可嵌套**块注释、普通字符串（含 `\` 转义与
/// 续行）、raw string（`r"…"` / `r#"…"#`，`#` 个数任意）、字符字面量（`'\n'` / `'a'`）。
///
/// ⚠️ 生命周期 `'static` 不能当字符字面量吞掉 —— 判据是 `'` 后面紧跟着「一个字符 + `'`」。
///
/// 为什么非剥不可：`launch.rs:1025` 那条**漏锁**用例的 doc comment 里就写着
/// `必须拿 TEST_SERIAL`。不剥注释 ⇒ 漏锁被判成有锁 ⇒ 闸门自己成了假绿。
fn strip_noise(src: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum St {
        Code,
        Line,
        Block(u32),
        Str,
        Raw(usize),
    }

    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
    let mut st = St::Code;
    let mut i = 0;

    while i < n {
        let c = b[i];
        let next = if i + 1 < n { b[i + 1] } else { 0 };
        match st {
            St::Code => {
                if c == b'/' && next == b'/' {
                    st = St::Line;
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if c == b'/' && next == b'*' {
                    st = St::Block(1);
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if c == b'"' {
                    st = St::Str;
                    out.push(b' ');
                    i += 1;
                    continue;
                }
                // raw string：`r"` / `r#"` / `r##"` …（`b` / `br` 前缀在 `r` 之前就输出了，无妨）
                if c == b'r' {
                    let mut j = i + 1;
                    let mut hashes = 0;
                    while j < n && b[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    if j < n && b[j] == b'"' {
                        st = St::Raw(hashes);
                        out.resize(out.len() + (j + 1 - i), b' ');
                        i = j + 1;
                        continue;
                    }
                }
                // 字符字面量 vs 生命周期
                if c == b'\'' {
                    if next == b'\\' {
                        // `'\n'` / `'\''` / `'\x41'`：找闭合的 `'`
                        let mut j = i + 2;
                        while j < n && b[j] != b'\'' && b[j] != b'\n' {
                            j += 1;
                        }
                        if j < n && b[j] == b'\'' {
                            out.resize(out.len() + (j + 1 - i), b' ');
                            i = j + 1;
                            continue;
                        }
                    } else if i + 2 < n && b[i + 2] == b'\'' {
                        // `'a'`
                        out.extend_from_slice(b"   ");
                        i += 3;
                        continue;
                    }
                    // `'static` 这类生命周期：原样输出
                    out.push(c);
                    i += 1;
                    continue;
                }
                out.push(c);
                i += 1;
            }
            St::Line => {
                if c == b'\n' {
                    st = St::Code;
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                i += 1;
            }
            St::Block(depth) => {
                if c == b'/' && next == b'*' {
                    st = St::Block(depth + 1);
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if c == b'*' && next == b'/' {
                    st = if depth <= 1 {
                        St::Code
                    } else {
                        St::Block(depth - 1)
                    };
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
            St::Str => {
                if c == b'\\' {
                    // 转义：吞两个字节（`\` + 下一个）。`\` + 换行是续行，换行要保留。
                    out.push(b' ');
                    if next == b'\n' {
                        out.push(b'\n');
                    } else if i + 1 < n {
                        out.push(b' ');
                    }
                    i += 2;
                    continue;
                }
                if c == b'"' {
                    st = St::Code;
                    out.push(b' ');
                    i += 1;
                    continue;
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
            St::Raw(hashes) => {
                if c == b'"' {
                    let mut j = i + 1;
                    let mut seen = 0;
                    while j < n && b[j] == b'#' && seen < hashes {
                        seen += 1;
                        j += 1;
                    }
                    if seen == hashes {
                        st = St::Code;
                        out.resize(out.len() + (j - i), b' ');
                        i = j;
                        continue;
                    }
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| panic!("剥注释后的文本不是合法 UTF-8：{e}"))
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// 从**已剥噪声**的文本里切出每个 `#[test]` / `#[tokio::test]` 的函数体。
///
/// 切法按缩进（不配平花括号）：从 `fn` 那行往下，遇到「非空且缩进 ≤ fn 的缩进」就停。
/// 比配平花括号稳：字符串里的 `{` / `}` 已经被剥成空格了，而闭包不影响行首缩进。
fn tests_in(file: &str, clean: &str) -> Vec<TestFn> {
    let lines: Vec<&str> = clean.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim_start();
        let is_test_attr = t.starts_with("#[test]") || t.starts_with("#[tokio::test]");
        if !is_test_attr {
            i += 1;
            continue;
        }
        let attr_line = i + 1;
        // 往下找 `fn`（中间可能有 `#[should_panic]` 之类的属性）
        let mut j = i + 1;
        let mut name = None;
        while j < lines.len() && j - i <= 10 {
            let tj = lines[j].trim_start();
            if let Some(rest) = tj.strip_prefix("fn ") {
                let end = rest
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len());
                name = Some(rest[..end].to_string());
                break;
            }
            if tj.starts_with("#[test]") || tj.starts_with("#[tokio::test]") {
                break;
            }
            j += 1;
        }
        let name = match name {
            Some(n) => n,
            None => {
                i += 1;
                continue;
            }
        };
        let base = indent_of(lines[j]);
        let mut body = String::from(lines[j]);
        body.push('\n');
        let mut k = j + 1;
        while k < lines.len() {
            let lk = lines[k];
            if !lk.trim().is_empty() && indent_of(lk) <= base {
                break;
            }
            body.push_str(lk);
            body.push('\n');
            k += 1;
        }
        out.push(TestFn {
            file: file.to_string(),
            line: attr_line,
            name,
            body,
        });
        i = k.max(i + 1);
    }
    out
}

/// `crates/legion-core/src/browser`。
///
/// ⚠️ **运行期优先，编译期常量只做退路**（#804，2026-11-24；跟 `lint_tempdir::repo_root` 同型）。
///
/// `env!("CARGO_MANIFEST_DIR")` 是编译期常量 —— 在共享 `CARGO_TARGET_DIR` 下它是「编这个二进制的
/// 那个 checkout」。后果实测过两种：编它的 checkout 被删 ⇒ 假红（读不到目录）；
/// 它还活着 ⇒ **假绿**（扫的是别人的 `src/browser`，对你手上的代码给 PASS）。
fn browser_src_dir() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        for dir in cwd.ancestors() {
            let cand = dir.join("src").join("browser");
            if cand.is_dir() {
                return cand;
            }
        }
    }

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fallback = manifest.join("src").join("browser");
    if fallback.is_dir() {
        return fallback;
    }

    panic!(
        "定位不到 `src/browser`，两个来源都没给对地方：\n\
         · cwd 向上找不到含 `src/browser` 的目录（cwd={:?}）\n\
         · CARGO_MANIFEST_DIR={}（{}）\n\
         后者是**编译期**常量：在共享 `CARGO_TARGET_DIR` 下，它指向「编这个二进制的那个 checkout」。\n\
         先试 `cargo clean -p legion-core` 重编。",
        std::env::current_dir().ok(),
        env!("CARGO_MANIFEST_DIR"),
        if manifest.exists() { "目录存在" } else { "目录不存在 ⇒ 基本可断定二进制来自别的 checkout" }
    )
}

fn exempted(file: &str, test: &str) -> Option<&'static str> {
    EXEMPT
        .iter()
        .find(|(f, t, _)| *f == file && *t == test)
        .map(|(_, _, why)| *why)
}

/// 每个文件至少该有多少个 `#[test]`：`(文件名, 下限)`。
///
/// **为什么光有一个总数兜底不够（#971）**：原来只有 [`碰进程表的测试都必须拿锁`]
/// 里的 `total >= 38` 一道。2026-11-25（加这道闸门之前）实测各文件 `#[test]` 数：
///
/// | 文件 | 条数 | 漏读后剩 | 总数 38 还能过吗 |
/// |---|---|---|---|
/// | `launch.rs` | 16 | 36 | ❌ 红了（唯一能被抓到的一个）|
/// | `reclaim_tests.rs` | 11 | 41 | ✅ 绿 ⇒ 静默 |
/// | `lint_tests.rs` | 10 | 42 | ✅ 绿 ⇒ 静默 |
/// | `portfile.rs` | 6 | 46 | ✅ 绿 ⇒ 静默 |
/// | `test_lock.rs` | 5 | 47 | ✅ 绿 ⇒ 静默 |
/// | `registry_tests.rs` | 4 | 48 | ✅ 绿 ⇒ 静默 |
///
/// 也就是说：**只有漏掉最大的那个文件才会红**，其余 5 个整块漏读一个都发现不了。
///
/// ⚠️ 下限取实测值的**一半左右**，用途是「抓整块漏读」，**不是「锁死当前数量」**：
/// · 贴着实测值写 ⇒ 删一个测试就红，没人受得了，最后必然被调低成摆设；
/// · 定得太低 ⇒ 「只扫到一个」（1）和「整个文件漏掉」（0）区分不开。
///
/// **不覆盖的**：漏掉一半以上但没漏光的改动（比如 20 个测试只切出 8 个）。
/// 那要靠 [`tests_in`] 自己的自检，文件级下限拦不住 —— 写在这里免得被当成保证。
const FILE_FLOORS: &[(&str, usize)] = &[
    ("launch.rs", 8),
    ("reclaim_tests.rs", 5),
    ("lint_tests.rs", 5),
    ("portfile.rs", 3),
    ("test_lock.rs", 2),
    ("registry_tests.rs", 2),
];

/// `src/browser/` 下所有 `.rs` 文件，按文件名排序。
///
/// ⚠️ **只此一份过滤。** [`scan`] 和 [`tests_per_file`] 都必须用它 ——
/// 两边各写一份 ⇒ 「哪些文件算数」的口径会漂，文件级下限量的就不是总数量的那个集合。
fn browser_src_files() -> Vec<PathBuf> {
    let dir = browser_src_dir();
    let entries =
        std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("读不到 {}：{e}", dir.display()));

    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    files
}

/// 每个文件的 `#[test]` 数，`(文件名, 条数)`，顺序同 [`browser_src_files`]。
fn tests_per_file() -> Vec<(String, usize)> {
    browser_src_files()
        .into_iter()
        .map(|path| {
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()));
            let file = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let n = tests_in(&file, &strip_noise(&src)).len();
            (file, n)
        })
        .collect()
}

/// 扫描整个 `src/browser/`，返回 `(全部 #[test] 数, 违规列表)`。
fn scan() -> (usize, Vec<String>) {
    let mut total = 0usize;
    let mut violations = Vec::new();
    for path in browser_src_files() {
        let src = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()));
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let clean = strip_noise(&src);
        for t in tests_in(&file, &clean) {
            total += 1;
            if takes_lock(&t.body) {
                continue;
            }
            let Some(trigger) = touches_process_table(&t.body) else {
                continue;
            };
            if exempted(&t.file, &t.name).is_some() {
                continue;
            }
            violations.push(format!(
                "  {}:{:<5} {}    ← 调了 `{}`",
                t.file, t.line, t.name, trigger
            ));
        }
    }
    (total, violations)
}

// ══════════════════════════════════════════════════════════════
// 闸门本体
// ══════════════════════════════════════════════════════════════

/// 🔴 **碰进程表的测试必须拿 `TEST_SERIAL`。**
///
/// 这条红了怎么修：在测试函数体第一行加
/// `let _g = crate::browser::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());`
///
/// 真的不该拿（比如它其实不碰共享状态）⇒ 说明 [`touches_process_table`] 的判据有误，
/// 先修判据，别急着进白名单。
#[test]
fn 碰进程表的测试都必须拿锁() {
    let (total, violations) = scan();

    // ⚠️ 自检 0：一个 `#[test]` 都没扫到 ⇒ 路径错了 / 文件过滤坏了。
    //    没有这条，扫描器坏掉的表现和「全部合规」**一模一样**。
    assert!(
        total >= 38,
        "只扫到 {total} 个 #[test]（预期 ≥38）⇒ 扫描路径或文件过滤坏了：{}。\n\
         这不是「都合规」，是闸门自己瞎了。",
        browser_src_dir().display()
    );

    assert!(
        violations.is_empty(),
        "有 {} 个测试碰了进程内全局进程表却没拿 `TEST_SERIAL`：\n{}\n\n\
         为什么必须拿：`register()` 第一句 `reap_locked()` 扫的是**全表**，\n\
         会把别的用例正在等的「已退出」条目静默删掉 ⇒ `take_exited` 返回 None\n\
         ⇒ `wait_cdp_ready` 当成「还活着」⇒ 等满 15 秒报一条假消息。\n\
         实测（2026-11-21）：带锁 0/3 红，去掉锁 3/3 红。\n\n\
         修法：函数体第一行加\n\
         \x20   let _g = crate::browser::TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());",
        violations.len(),
        violations.join("\n")
    );
}

/// 白名单必须有理由，且**不能过期**。
///
/// 过期白名单比没有白名单更毒：它把闸门变成摆设，而没人会去数白名单有几条。
#[test]
fn 白名单每一项都还活着而且写了理由() {
    let dir = browser_src_dir();
    for (file, test, why) in EXEMPT {
        assert!(
            !why.trim().is_empty(),
            "白名单 {file}::{test} 没写理由 —— 那就是「我不知道，但我不想让它红」"
        );
        let path = dir.join(file);
        let src = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("白名单指向的文件读不到 {}：{e}", path.display()));
        let clean = strip_noise(&src);
        let exists = tests_in(file, &clean).iter().any(|t| t.name == *test);
        assert!(
            exists,
            "白名单 {file}::{test} 已经不存在了 ⇒ 请删掉这一行。\n\
             过期白名单会让闸门静默失效。"
        );
    }
}

/// 🔴 **每个有测试的文件都必须被真的扫到。**
///
/// 三道断言，各守一个方向（缺任意一道，另两道都有绕过路径）：
///
/// 1. **表里每一项在磁盘上都还在** —— 防表变僵尸。文件改名/删了、下限还挂着，
///    等于给一个不存在的文件签了个「已覆盖」。
/// 2. **每个文件实际条数 ≥ 它的下限** —— 防整块漏读。扫描器瞎了 ⇒ 实际 0 ⇒ 红。
///    这是本文件最要紧的一道：[`碰进程表的测试都必须拿锁`] 那个 `total >= 38`
///    对 6 个文件里的 5 个是瞎的。
/// 3. **磁盘上每个有测试的文件都在表里** —— 防新成员静默。
///    加一个带测试的文件、不更新表 ⇒ 那个文件永远不受闸门保护，而总数上看不出来。
///
/// ⚠️ 不要求「没有测试的文件也进表」（`cdp.rs` / `mod.rs` / `reclaim.rs` / `registry.rs`）：
/// 下限 0 什么都守不住，只是噪音。
#[test]
fn 每个文件都必须被扫到() {
    let per_file = tests_per_file();
    let count = |name: &str| {
        per_file
            .iter()
            .find(|(f, _)| f.as_str() == name)
            .map(|(_, n)| *n)
    };

    // 断言 1：表里的每一项在磁盘上都真实存在。
    //
    // ⚠️ 用 `is_file()` 而不是 `count(file).is_some()`：后者把「文件被删」和
    //    「文件在、但扫描器的过滤坏了」混成同一个失败，报错会指错方向。
    //    分开之后：①管磁盘存在性，②管扫描器真的读到了。
    for &(file, _) in FILE_FLOORS {
        let path = browser_src_dir().join(file);
        assert!(
            path.is_file(),
            "FILE_FLOORS 里的 `{file}` 在 {} 下不存在了 ⇒ 删掉这一行。\n\
             过期条目会让文件级闸门静默失效（跟 EXEMPT 过期同一条道理）。",
            browser_src_dir().display()
        );
    }

    // 断言 2：每个文件都真的被扫到了。
    for &(file, floor) in FILE_FLOORS {
        let got = count(file).unwrap_or(0);
        assert!(
            got >= floor,
            "`{file}` 只扫到 {got} 个 #[test]（下限 {floor}）⇒ 这个文件被整块漏读了。\n\
             这**不是**「这个文件的测试变少了」，是扫描器没读到它。\n\n\
             真的把测试删了 ⇒ 把 FILE_FLOORS 里这一行删掉，\n\
             并在 commit message 里写清为什么这个文件不再需要这道闸门。"
        );
    }

    // 断言 3：有测试的文件一个都不能漏在表外。
    let unlisted: Vec<&str> = per_file
        .iter()
        .filter(|(f, n)| *n > 0 && !FILE_FLOORS.iter().any(|&(name, _)| name == f.as_str()))
        .map(|(f, _)| f.as_str())
        .collect();
    assert!(
        unlisted.is_empty(),
        "这些文件有 #[test] 但不在 FILE_FLOORS 里：{unlisted:?} ⇒ 把它们加进去。\n\
         不加 ⇒ 整个文件不受这道闸门保护，而总数上看不出来。"
    );
}

// ══════════════════════════════════════════════════════════════
// 自检：证明扫描器有区分力
// ══════════════════════════════════════════════════════════════

/// 自检夹具：**漏锁**的测试。
const FIXTURE_MISSING_LOCK: &str = r#"
mod fake {
    #[test]
    fn 漏锁的例子() {
        let child = std::process::Command::new("sh").spawn().unwrap();
        register(child, None, 19100, true, tail());
    }
}
"#;

/// 自检夹具：**只在注释里写了** `TEST_SERIAL`，代码里没拿。
///
/// ⚠️ 这不是编出来的场景 —— `launch.rs:1025` 那条真漏锁的用例，
/// doc comment 里就写着 `必须拿 TEST_SERIAL`。
const FIXTURE_LOCK_ONLY_IN_COMMENT: &str = r#"
mod fake {
    #[test]
    fn 注释里写了锁但没拿() {
        // ⚠️ 必须拿 TEST_SERIAL，跟本模块所有会 register 的用例共用这把锁
        //    不拿 ⇒ 上面那段「互相偷死讯」当场复发。
        let child = std::process::Command::new("sh").spawn().unwrap();
        register(child, None, 19101, true, tail());
    }
}
"#;

/// 自检夹具：**正确拿了锁**的测试（正向对照）。
const FIXTURE_OK: &str = r#"
mod fake {
    #[test]
    fn 正确拿了锁() {
        let _g = crate::browser::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let child = std::process::Command::new("sh").spawn().unwrap();
        register(child, None, 19102, true, tail());
    }
}
"#;

/// 🟢 自检 1：漏锁的样本**必须**被抓住。
///
/// 没有这条，扫描器坏掉（比如 `touches_process_table` 永远返回 `None`）
/// 会表现成「全部合规」—— 闸门变成纯装饰。
#[test]
fn 扫描器能抓到漏锁的样本() {
    let clean = strip_noise(FIXTURE_MISSING_LOCK);
    let found = tests_in("fake.rs", &clean);
    assert_eq!(
        found.len(),
        1,
        "夹具里应该切出 1 个 #[test]，实际 {}",
        found.len()
    );
    assert!(
        !takes_lock(&found[0].body),
        "夹具本来就没拿锁，`takes_lock` 却说拿了"
    );
    assert_eq!(
        touches_process_table(&found[0].body),
        Some("register"),
        "漏锁 + 调了 register 的样本没被判成「碰进程表」⇒ 闸门抓不到真正要防的东西"
    );
}

/// 🟢 自检 2：**只在注释里写锁**的样本必须仍被判违规。
///
/// 这条直接防「剥注释没生效」。而这个坑本仓库真踩过：真漏锁那用例的注释里
/// 恰好写着 `TEST_SERIAL`，只做子串匹配的扫描器会把它当成有锁。
#[test]
fn 扫描器不会被注释里的锁骗过() {
    let clean = strip_noise(FIXTURE_LOCK_ONLY_IN_COMMENT);
    assert!(
        !clean.contains("TEST_SERIAL"),
        "剥注释之后还能看到 TEST_SERIAL ⇒ 剥噪声失效，闸门会被注释骗过"
    );
    let found = tests_in("fake.rs", &clean);
    assert_eq!(found.len(), 1, "夹具里应该切出 1 个 #[test]");
    assert!(
        !takes_lock(&found[0].body),
        "代码里根本没拿锁，`takes_lock` 却被注释骗成了 true"
    );
    assert!(
        touches_process_table(&found[0].body).is_some(),
        "夹具调了 register，却没被判成碰进程表"
    );
}

/// 🟢 自检 3：正确拿锁的样本**不许**被冤枉。
///
/// 没有这条，一个「什么都报违规」的扫描器也能让自检 1、2 全绿 ——
/// 那种闸门没有区分力，只会被人加满白名单然后关掉。
#[test]
fn 扫描器不会冤枉拿了锁的样本() {
    let clean = strip_noise(FIXTURE_OK);
    let found = tests_in("fake.rs", &clean);
    assert_eq!(found.len(), 1, "夹具里应该切出 1 个 #[test]");
    assert!(
        takes_lock(&found[0].body),
        "夹具明明 `let _g = …TEST_SERIAL.lock()`，`takes_lock` 却说没拿 ⇒ 闸门会冤枉合规代码"
    );
    assert_eq!(
        touches_process_table(&found[0].body),
        Some("register"),
        "夹具确实调了 register"
    );
}

/// 🟢 自检 4：`let _ = …lock()` 是**假锁**，不许算数。
///
/// `let _ = guard` 会立刻 drop ⇒ 锁等于没拿。这种写法肉眼看着「有锁」，
/// 行为上完全没有 —— 比不写更毒。
#[test]
fn 立刻释放的假锁不算拿锁() {
    let body = r#"
    fn 假锁() {
        let _ = crate::browser::TEST_SERIAL.lock();
        register(child, None, 19103, true, tail());
    }
"#;
    assert!(
        !takes_lock(body),
        "`let _ = …lock()` 会把 guard 立刻 drop，锁没生效 —— 这种写法不算拿锁"
    );
}

/// 🟢 自检 5：`open` 的严格规则两边都要对。
///
/// `File::open` 是读文件（跟进程表无关，不该被要求拿锁）；
/// `open(...)` / `super::open(...)` 是本模块拉浏览器（必须拿锁）。
#[test]
fn open_的判定既不误伤也不漏抓() {
    // ① 读文件的 `File::open` 必须**排除**（不然会误伤所有读文件的测试）
    assert!(
        !calls_open(r#"let f = File::open(path)?;"#),
        "`File::open` 被当成了拉浏览器 ⇒ 会误伤所有读文件的测试"
    );
    assert!(
        !calls_open(r#"let f = std::fs::File::open(path)?;"#),
        "`std::fs::File::open` 被当成了拉浏览器"
    );
    assert!(
        calls_open(r#"let b = open(&spec, opts).unwrap();"#),
        "直接调 `open(` 没被抓住 ⇒ 拉浏览器的测试会漏过闸门"
    );
    assert!(
        calls_open(r#"let b = super::open(&spec, opts).unwrap();"#),
        "`super::open(` 没被抓住 ⇒ 同模块里最自然的写法成了绕过路径"
    );
}
