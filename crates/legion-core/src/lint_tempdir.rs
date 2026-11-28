//! **静态闸门**：测试与示例不许用**固定名**临时目录（#801 ②）。
//!
//! # 为什么这条闸门必须存在
//!
//! `temp_dir().join("legion-xxx")` 的名字**跟进程、时间都无关**，于是：
//!
//! | 场景 | 后果 |
//! |---|---|
//! | 两个 test binary 并行（`cargo test --workspace`） | 写同一份目录，互相删对方正在用的文件 |
//! | 上一次跑挂在中间没清理 | 下一次读到**上次的残留** ⇒ 在脏输入上通过（假绿）或失败（假红） |
//! | `remove_dir_all` → `create_dir_all` 之间有空窗 | 那一刻目录不存在，并行的同名测试直接翻车 |
//!
//! 这三条不是推演。`legion-core/src/test_support.rs` 的模块文档里记着实测账：
//! **「从不清理 ⇒ `%TEMP%` 堆了 3614 个 `legion*` 条目 / 156 次测试跑」**，
//! 以及「#319 就是两处**碰巧**同格式串撞的」。
//!
//! 那次收口的结果就是 [`TestDir`]：随机后缀 + 立即建好 + drop 自动删。
//! 但**收口只解决当时那批** —— 没有任何东西阻止下一个人再写一个固定名。
//! 这条闸门就是让那件事**红**。
//!
//! [`TestDir`]: crate::test_support::TestDir
//!
//! # 判据
//!
//! 扫 `crates/*/tests/**/*.rs` 与 `crates/*/examples/**/*.rs`：
//!
//! | 代码 | 判定 |
//! |---|---|
//! | `temp_dir().join("字面量")` | 🔴 违规 |
//! | `let mut p = temp_dir(); … p.push("字面量")` | 🔴 违规（同一条路，两种写法） |
//! | `temp_dir().join(format!("…", …))` | ✅ 名字里有变量 |
//! | `let mut p = temp_dir(); p.push(format!(…))` | ✅ |
//! | `TestDir::new("prefix")` | ✅ 唯一性由随机后缀保证（`prefix` 只给人看） |
//! | 注释里的 `temp_dir().join("x")` | ✅ 不算（先剥注释） |
//!
//! ## 形态 ③：名字里有变量，**但那个变量是时钟**（#958）
//!
//! | 代码 | 判定 |
//! |---|---|
//! | `join(format!("x-{}", SystemTime::now()…as_nanos()))` | 🔴 内联时钟 |
//! | `let nanos = …as_nanos(); join(format!("x-{nanos}"))` | 🔴 引用了时钟变量 |
//! | `join(format!("x-{}", std::process::id()))` | ✅ **故意不判**（见边界） |
//! | `tempfile::Builder::…tempdir()` | ✅ |
//!
//! ## 两个容易写错的地方
//!
//! **① 注释必须剥掉再判。** `tests/browser.rs:26`、`tests/shutdown_contract.rs:214`、
//! `tests/common/mod.rs:36` 的注释里就写着「原来是 `temp_dir().join("report.html")` 固定名」——
//! 不剥注释 ⇒ 闸门把**已经修好的证据**当成违规。
//!
//! **② 反过来，字符串的引号不能被剥掉。** 这一步是跟
//! `browser::lint_tests::strip_noise` 的**关键区别**：那边把字符串整段换成空格，
//! 于是 `join("abc")` 和 `join(format!(…))` 在掩码里长得**一模一样**，区分不出来。
//!
//! ⇒ 本模块用 [`mask_comments`]：注释打空格，**字符串只擦内容、保留引号**
//! （`"legion-x"` ⇒ `"        "`）。两个要求同时满足 —— 既看不见注释里的代码，
//! 又一眼分得清「字面量」和「表达式」。
//!
//! # 四个自检（没有它们，闸门本身就是假绿）
//!
//! | 自检 | 防的是 |
//! |---|---|
//! | [`扫描器能抓到固定名样本`] | 扫描器坏了 ⇒ 什么都不报（静默通过） |
//! | [`扫描器不会被注释里的固定名骗过`] | 剥注释失效 ⇒ 把旧证据当新违规 |
//! | [`扫描器不会冤枉带变量的样本`] | 无差别报违规 ⇒ 没有区分力 |
//! | [`扫描器能抓到先拿目录再push的写法`] | 只认 `join` ⇒ `push` 那条路整个漏掉 |
//! | [`扫描器能抓到拿时钟当唯一性的写法`] | 只看「字面量还是表达式」⇒ 时钟被放过去 |
//! | [`扫描器能抓到短名的时钟变量`] | 用「名字长度」防误报 ⇒ 真实违规被漏掉 |
//!
//! 再加 `files >= 30` / `temp_dir_sites >= 30` 兜底：扫描路径写错的表现，
//! 和「全部合规」**一模一样**。
//!
//! # 已知的边界（写清楚，免得当成保证）
//!
//! - **只管「名字是纯字面量」与「拿时钟当唯一性」两类**。`format!("legion-x")`
//!   （一个变量都没有）判不出来 —— 要判得做数据流分析。这条闸门不承诺那个。
//! - **`push` 只认紧跟 `= temp_dir()` 的那个变量名**。中间转手
//!   （`let q = p; q.push("x")`）漏。同样不承诺。
//! - **不扫 `src/` 下的 `#[cfg(test)]` 单测** —— 那里能用 [`TestDir`]，判据不同。
//! - **不扫 `/tmp/xxx` 这种硬编码绝对路径**。那是另一类问题（跨平台），不在 #801 ② 范围。
//! - **时钟变量名不限长度**（`MIN_VAR_LEN = 1`）。第一版设成 3 防误报，实测发现
//!   防误报的是 [`contains_word`] 的词边界，不是长度；而长度 3 会把
//!   `let n = …as_nanos()` 这种真实违规漏掉。两条护栏**没被任何判据覆盖**时，
//!   改回去也没人知道 —— 所以有了 [`扫描器能抓到短名的时钟变量`]。
//! - **同一个时间点只取一个变量**。`let a = SystemTime…; let b = a; join(…{b})` 漏
//!   （只看名字不看赋值链）。类数据流分析，不承诺。
//! - **`process::id()` 本身不判**。它跳 test binary 是有效的，且有真实用例
//!   （`paths.rs` 要的就是「进程内恒定」）。真正的问题是**同 binary 内并发** ——
//!   那要靠「与文件名无关的隔离」（`tempfile`），不是再加一个进程内不变量。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 白名单：`(相对仓库根的路径, 理由)`。
///
/// ⚠️ 三条硬规矩（跟 `browser::lint_tests::EXEMPT` 一致）：
/// 1. 理由不能为空 —— 空理由就是「我不知道，但我不想让它红」。
/// 2. 豁免项**必须真的还存在** —— 文件删了之后白名单自动过期会红。
/// 3. 理由要写**为什么它可以固定名**，不是「它一直是绿的」。
///
/// 现在是**空的**：`legion-ides/examples/` 那 8 处固定名已经在同一次提交里改掉。
/// 一条豁免都没有的闸门，才是真的闸门。
const EXEMPT: &[(&str, &str)] = &[];

/// 扫描统计（`total >= N` 自检用）。
#[derive(Default)]
struct Stats {
    files: usize,
    /// 扫到的 `temp_dir()` 出现次数 —— 这才是「扫描器真的在看东西」的证据。
    temp_dir_sites: usize,
    /// 按 crate 目录名累积 `(files, temp_dir_sites)`。
    ///
    /// ⚠️ 总量兜底分辨不出「漏了哪一个 crate」—— 见 [`CRATE_FLOORS`]。
    per_crate: BTreeMap<String, (usize, usize)>,
}

/// 每个**必须**被扫到的 crate 的下限：`(crate 目录名, 最少文件数, 最少 temp_dir() 处数)`。
///
/// # 为什么按 crate 断言，而不是只看总数（#971 实测的缺口）
///
/// 两条总量兜底（`files >= 30` / `temp_dir_sites >= 30`）对两个 crate 的**分辨力是单向的**：
///
/// | 漏扫谁 | 剩下来的 | files | `temp_dir()` | 闸门 |
/// |---|---|---|---|---|
/// | `legion-core` | `legion-ides` | 51 | 40 | ✅ **假绿** |
/// | `legion-ides` | `legion-core` | 47 | 11 | ❌ 红 |
///
/// ⇒ 只有「漏掉 core」会静默。而 `candidate_files()` 的循环被改坏、某个
/// `if dir.is_dir()` 写反、未来加 crate 忘了调阈值 —— 都会造成这一类漏扫。
///
/// # 下限怎么定
///
/// 取**实测值的一半左右**，不是贴近实测值：
/// · 贴近实测值（方案 B）⇒ 删一个文件就红，脆；
/// · 一半 ⇒ 日常增删不误伤，但「整个 crate 都被漏掉」(0) 和
///   「只扫到一个文件」(1) 都必红。
///
/// ⚠️ 实测会漂（2026-11-24 core 是 45 files / 14 sites，11-25 是 47 / 11）——
/// 所以下限不能写死成「今天的数」。
///
/// # 已知不覆盖
///
/// **漏掉一半以上但没漏光**的抖动（比如 20 个文件只扫到 8 个）。那需要按目录指纹比对，
/// 不在本闸门承诺范围 —— 写在这里，免得下一个人把它当保证。
///
/// # `legion-mail` 的 `temp_dir()` 下限为什么是 0
///
/// 它 2026-11-25 进 main（#1002）时是 **6 files / 0 sites** —— 那 6 个 `tests/*.rs`
/// 全用内存库，一个临时目录都不落。下限只能写 0，于是**第二道断言对它暂时是空转**
/// （`sites >= 0` 恒真）：它现在只靠第一道（`files >= 3`）防整个漏扫。
///
/// 这不是漏填，是它此刻的事实。哪天它开始落临时目录，把 0 抬到实测值的一半。
///
/// ⚠️ 别为了「好看」填一个大于 0 的数 —— 那会立刻红，然后有人把它调回 0。
///
/// # `legion-mail-weixin` 为什么是 **1 files / 0 sites**
///
/// 它 2026-11-28 进（PR #1181）时是 **1 file / 0 sites**，实测值（不是数的）：
/// 探针把两道下限分别设成 999，断言②逐条报回来的。
///
/// 那个唯一的 `tests/weixin_conformance.rs` 全用内存库（`Db::open_in_memory()`），
/// 不落一个临时目录 —— 跟 `legion-mail` 同一个道理。
///
/// 文件数下限为什么是 **1** 而不是「一半」的 0.5：
/// · 写 0 ⇒ `files >= 0` 恒真 ⇒ 这个 crate 的**第一道断言也变成空转**，
///   两道全空转，等于只靠第③道防它「彻底不在表里」。
/// · 写 1 ⇒ 漏光了就红，这是能写的最小有意义值。
///
/// ⇒ **这个 crate 现在只有「整个漏扫」这一种情形会被抓住。**
/// 文件数只比下限高 0 ⇒ 删掉那唯一一个测试文件会红 —— 那是**故意**的：
/// 它今天仅有的集成测试就是那一个，删了就该有人当面问一句。
/// 哪天它长了第二个 `tests/*.rs`，把 1 抬到新实测值的一半；
/// 哪天它开始落临时目录，把 0 抬起来。
const CRATE_FLOORS: &[(&str, usize, usize)] = &[
    ("legion-core", 20, 5),
    ("legion-ides", 25, 20),
    ("legion-mail", 3, 0),
    ("legion-mail-weixin", 1, 0),
];

struct Violation {
    /// 相对仓库根的路径（`crates/xxx/tests/yyy.rs`）。
    file: String,
    line: usize,
    snippet: String,
}

// ══════════════════════════════════════════════════════════════
// 掩码：剥注释、擦字符串内容但保留引号
// ══════════════════════════════════════════════════════════════

/// 把**注释**换成空格，把**字符串内容**换成空格（**保留引号**）。
///
/// 处理的形态：`//` 行注释、`/* */` **可嵌套**块注释、普通字符串（含 `\` 转义与
/// 续行）、raw string（`r"…"` / `r#"…"#`，`#` 个数任意）、字符字面量（`'\n'` / `'a'`）。
///
/// ⚠️ 为什么保留引号：判据只需要知道「`join(` 后面第一个 token 是不是字符串」，
/// 不需要内容。保留引号 ⇒ `join("abc")` 与 `join(format!(…))` 一眼可分；
/// 而擦掉内容 ⇒ 字符串里若出现 `temp_dir()` 字样不会被误当成代码。
///
/// ⚠️ 输出与输入**逐字节等长**（换行也保留）—— 判据靠这个字节偏移算行号。
pub(crate) fn mask_comments(src: &str) -> String {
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
                    out.push(b'"');
                    i += 1;
                    continue;
                }
                // raw string：`r"` / `r#"` / `r##"` …（`br` 前缀里的 `b` 已原样输出，无妨）
                if c == b'r' {
                    let mut j = i + 1;
                    let mut hashes = 0;
                    while j < n && b[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    if j < n && b[j] == b'"' {
                        st = St::Raw(hashes);
                        // 前缀 `r`+`#`*h+`"` 原样保留，内部再擦
                        out.extend_from_slice(&b[i..=j]);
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
                    // 转义：吞 `\` + 下一个字节。`\` + 换行是续行，换行要保留。
                    out.push(b' ');
                    if next == b'\n' {
                        out.push(b'\n');
                        i += 2;
                    } else if i + 1 < n {
                        out.push(b' ');
                        i += 2;
                    } else {
                        i += 1; // 文件末尾的孤立 `\`
                    }
                    continue;
                }
                if c == b'"' {
                    st = St::Code;
                    out.push(b'"');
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
                    while j < n && seen < hashes && b[j] == b'#' {
                        seen += 1;
                        j += 1;
                    }
                    if seen == hashes {
                        // 闭合：`"` + hashes 个 `#` 原样保留
                        out.extend_from_slice(&b[i..j]);
                        st = St::Code;
                        i = j;
                        continue;
                    }
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| panic!("掩码后的文本不是合法 UTF-8：{e}"))
}

// ══════════════════════════════════════════════════════════════
// 判据
// ══════════════════════════════════════════════════════════════

/// 参数是不是**纯字符串字面量**（`"…"` / `r"…"` / `r#"…"#`）。
///
/// 传进来的已经是掩码后的文本：字符串内容已擦成空格，引号还在。
fn is_string_literal(arg: &str) -> bool {
    let t = arg.trim_start();
    if t.starts_with('"') {
        return true;
    }
    // raw string：`r"` / `r#"` / `r##"`
    if let Some(rest) = t.strip_prefix('r') {
        return rest.trim_start_matches('#').starts_with('"');
    }
    false
}

/// 从 `=` 处往前找 `let` / `let mut` 声明的**变量名**（借自同一份 `masked`）。
fn let_binding_before(masked: &str, pos: usize) -> Option<&str> {
    let line_start = masked[..pos].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line = &masked[line_start..pos];
    let t = line.trim_start();
    let t = t.strip_prefix("let ")?;
    let t = t.trim_start();
    let t = t.strip_prefix("mut ").unwrap_or(t).trim_start();
    let len = t
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .count();
    if len == 0 {
        return None;
    }
    let name = &t[..len];
    if !name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
    {
        return None;
    }
    Some(name)
}

/// 时钟当唯一性的**指纹**。
///
/// 只收**墙钟**。⚠️ 故意**不收** `Instant::now()` —— 那是单调时钟，用于**计耗时**
/// （`let t = Instant::now(); … t.elapsed()`），跟「名字唯一性」无关。
/// 第一版收了它，结果 `examples/redb_open_floor.rs` / `chat_dump_probe.rs` 被误报 ——
/// 因为 `let t = Instant::now()` 收进来一个叫 `t` 的变量名，而 `arg.contains("t")`
/// 会命中 `forma**t**!` 里的那个 t。**误报比漏报更毒 —— 它会逼人写白名单。**
///
/// 同理不收 `as_millis()`：它在耗时代码里遍地都是。
const CLOCK_TOKENS: &[&str] = &["SystemTime", "as_nanos", "subsec_nanos"];

/// 变量名的**最小长度**。
///
/// ⚠️ **曾经是 3，现在是 1（等于不限）—— 那个护栏被删了。**
///
/// 删的理由不是「它没用」，是「它没用**而且有害**」：
///
/// | 它想防的 | 实际防住它的是 |
/// |---|---|
/// | `let t = …` 的 `t` 命中 `forma**t**!` | [`contains_word`] 的词边界（`t` 后面是 `!`、前面是 `m`）|
///
/// 实测（2026-11-25）：把它从 3 改成 1、把 `Instant::now` 加回 `CLOCK_TOKENS`，
/// **闸门仍然是绿的** —— 说明这两条护栏根本没被任何判据覆盖，
/// 真正在起作用的是词边界。
///
/// 而它造成的漏报是真的：`let n = …as_nanos(); join(format!("x-{n}"))` 在长度 3 下
/// **抓不到**（有专门的自检 [`扫描器能抓到短名的时钟变量`] 盯着这个）。
///
/// 保留成常量是为了把这段教训留在原地，不要当它是个可调参数。
const MIN_VAR_LEN: usize = 1;

fn has_clock_token(s: &str) -> bool {
    CLOCK_TOKENS.iter().any(|t| s.contains(t))
}

/// `hay` 里有没有**独立单词** `needle`（前后不是标识符字符）。
///
/// 不用裸 `contains`：`nanos` 在 `nanos_2` 里算不算？算（同一族）；
/// 但 `id` 在 `process::id` 里不算时就得靠这个 —— 前后必须是边界。
fn contains_word(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(rel) = hay[from..].find(needle) {
        let at = from + rel;
        let before_ok = hay[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        let after = at + needle.len();
        let after_ok = hay[after..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        if before_ok && after_ok {
            return true;
        }
        from = at + 1;
    }
    false
}

/// 本文件里「被赋了时钟值」的变量名（`let nanos = … as_nanos();`）。
///
/// ## 为什么必须有这一层
///
/// 2026-11-25 实测：只看 `join(...)` 的参数区间，`tests/mcp_split_lock.rs` /
/// `tests/mcp_keepalive.rs` / `src/mcp/transport.rs` **三处全漏了**。
/// 因为它们的时钟在**上一段**：
///
/// ```rust,ignore
/// let nanos = SystemTime::now().as_nanos();      // ← 时钟在这
/// temp_dir().join(format!("x-{nanos}"))          // ← 这里只看得见变量名
/// ```
///
/// 只看参数区间 ⇒ 判据只覆盖了「内联时钟」一半，而存量里**多数是变量形态**。
/// 这和「判据只覆盖一半就下全称结论」是同一个坑。
///
/// ## 边界
///
/// 按 `;` 切语句、**文件内**收集，不追踪作用域。
/// 误伤场景：同一文件里另有一个同名但无关的变量 —— 罕见，且名字本来就是为这个用途起的。
fn clock_vars(masked: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for stmt in masked.split(';') {
        if !has_clock_token(stmt) {
            continue;
        }
        let Some(p) = stmt.find("let ") else { continue };
        let t = stmt[p + 4..].trim_start();
        let t = t.strip_prefix("mut ").unwrap_or(t).trim_start();
        let len = t
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .count();
        if len == 0 || len < MIN_VAR_LEN {
            continue;
        }
        let name = &t[..len];
        if name
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
        {
            out.push(name);
        }
    }
    out
}

/// 从 `(` 之后取到**配平的** `)` 之前，返回参数区间。
///
/// 为什么要配平而不是「取到行尾」：`format!` 的参数常跨多行
/// （`tests/tracing_bridge_install.rs` 那段就是 8 行）。
///
/// 为什么配平在这里是**可靠**的：传进来的是 [`mask_comments`] 的输出 ——
/// 字符串内容已被擦成空格，所以 `"("` 这种不会干扰计数。
fn balanced_arg(after_paren: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (i, c) in after_paren.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return Some(&after_paren[..i]);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// 扫描一份已掩码的文本，返回 `(行号, 说明)`。
///
/// `raw` 是同一份**未掩码**原文。两者**逐字节等长**（`mask_comments` 的保证），
/// 所以偏移可以直接互用。
///
/// ## 为什么非需要 `raw` 不可
///
/// `format!("…{nanos}…")` 里的 `{nanos}` 是**字符串内容** —— 掩码会把它擦成空格。
/// 只看掩码文本 ⇒ `tests/mcp_split_lock.rs` 那种「只在格式串里捕获变量」的写法
/// **整个漏掉**（2026-11-25 实测：修前它不在违规列表里，而它明明是最典型的那个）。
///
/// 只拿 `raw` 做「变量名是否出现」这一件事 —— 不拿它判代码形态（那里必须用掩码，
/// 否则注释里的旧代码会被当成违规）。
fn scan_masked(masked: &str, raw: &str) -> Vec<(usize, String)> {
    const NEEDLE: &str = "temp_dir()";
    let cvars = clock_vars(masked);

    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(masked.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of = |pos: usize| -> usize {
        match line_starts.binary_search(&pos) {
            Ok(k) => k + 1,
            Err(k) => k,
        }
    };

    let mut hits: Vec<(usize, String)> = Vec::new();
    let mut from = 0;
    while let Some(rel) = masked[from..].find(NEEDLE) {
        let at = from + rel;
        from = at + NEEDLE.len();

        let after = &masked[at + NEEDLE.len()..];
        let trimmed = after.trim_start();
        let call_at = at + NEEDLE.len() + (after.len() - trimmed.len());

        // ── 形态 ②：`let mut p = temp_dir();` ⇒ 之后 `p.push("字面量")` ──
        if trimmed.starts_with(';') {
            if let Some(name) = let_binding_before(masked, at) {
                let push = format!("{name}.push(");
                if let Some(p2) = masked[call_at..].find(&push) {
                    let arg_pos = call_at + p2 + push.len();
                    if is_string_literal(&masked[arg_pos..]) {
                        hits.push((
                            line_of(arg_pos),
                            format!("`{name}.push(字面量)` —— 目录名固定"),
                        ));
                    }
                }
            }
            continue;
        }

        // ── 形态 ①：`temp_dir().join("字面量")` ──
        let Some(rest) = trimmed.strip_prefix(".join") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('(') else {
            continue;
        };
        let arg_pos = masked.len() - rest.len();
        if is_string_literal(rest) {
            hits.push((
                line_of(arg_pos),
                "`temp_dir().join(字面量)` —— 目录名固定".to_string(),
            ));
        } else if let Some(arg) = balanced_arg(rest) {
            // ── 形态 ③：`join(format!(…))` ──
            //
            // 名字里有变量，所以形态 ①② 放它过去了。**但那个变量可能是时钟。**
            // `SystemTime::now().as_nanos()` 在同一个进程里高频取样会拿到**重复值**
            // （实测：Windows 上 6000 次取样仅 1246 个不同值，重复率 79.2%），
            // 而 `cargo test` 的多条测试**跑在同一个进程里** ⇒ 并发启动的两条
            // 测试拿到同一个目录名，先结束的那条 drop 时把另一条的夹具删了。
            //
            // 两种形态都判：内联时钟，以及**引用了时钟变量**（`let nanos = …`）。
            let mut why: Option<&str> = None;
            if has_clock_token(arg) {
                why = Some("`join(format!())` 拿**时钟**当唯一性 —— 同进程内取样会重复");
            } else if let Some(v) = cvars
                .iter()
                .find(|v| contains_word(&raw[arg_pos..arg_pos + arg.len()], v))
            {
                let _ = v;
                why =
                    Some("`join(format!())` 引用了一个**由时钟赋值**的变量 —— 同进程内取样会重复");
            }
            if let Some(w) = why {
                hits.push((line_of(arg_pos), w.to_string()));
            }
        }
    }
    hits
}

// ══════════════════════════════════════════════════════════════
// 扫描整个仓库
// ══════════════════════════════════════════════════════════════

/// 仓库根。
///
/// ⚠️ **运行期优先，编译期常量只做退路**（#804，2026-11-24）。
///
/// 优先看 `cwd` 而不看 `env!("CARGO_MANIFEST_DIR")`，是因为后者是个**编译期写死的常量**：
/// 它记的是「编这个二进制的那个 checkout」，不是「现在跑它的这个 checkout」。
/// 本机 `CARGO_TARGET_DIR` 是全局共享的，于是这两个可以不是一回事：
///
/// | 形态 | 条件 | 现象 |
/// |---|---|---|
/// | 假红 | 编它的 checkout 已删 | `read_dir` 找不到 ⇒ 报「扫描路径写错」，实际是二进制来自别处 |
/// | **假绿** | 编它的 checkout 还活着 | 扫的是**别人的源码树**，对当前代码给出 PASS |
///
/// 两种都实测复现过（A 编 → 删 A / 留 A，从 B 跑 A 的二进制）：
/// 假绿那次 B 里放了一处真违规，闸门报 `7 passed; 0 failed`。
///
/// `cwd` 不会骗人 —— cargo 跑测试时把它固定成**当前包的目录**（两种跑法都实测过：
/// 仓库根 `cargo test -p …` 与包目录里 `cargo test`，cwd 都是 `crates/legion-core`）。
pub(crate) fn repo_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        for dir in cwd.ancestors() {
            // 用 `crates/legion-core` 而不是只有 `Cargo.toml` 当标记：
            // 后者会让「随便一个 rust 仓库的根」也命中。
            if dir.join("Cargo.toml").is_file() && dir.join("crates").join("legion-core").is_dir() {
                return dir.to_path_buf();
            }
        }
    }

    // 退路：cwd 在仓库外（人为 chdir / 某些测试会换目录）。
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Some(root) = manifest.parent().and_then(|p| p.parent()) {
        if root.join("crates").is_dir() {
            return root.to_path_buf();
        }
    }

    panic!(
        "定位不到仓库根，两个来源都没给对地方：\n\
         · cwd 向上找不到同时含 `Cargo.toml` 和 `crates/legion-core` 的目录（cwd={:?}）\n\
         · CARGO_MANIFEST_DIR={}（{}）\n\
         后者是**编译期**常量：在共享 `CARGO_TARGET_DIR` 下，它指向「编这个二进制的那个 checkout」。\n\
         先试 `cargo clean -p legion-core` 重编；反复出现就换成独立的 CARGO_TARGET_DIR。",
        std::env::current_dir().ok(),
        env!("CARGO_MANIFEST_DIR"),
        if manifest.exists() { "目录存在" } else { "目录不存在 ⇒ 基本可断定二进制来自别的 checkout" }
    )
}

/// 收集 `crates/*/tests/**/*.rs` 与 `crates/*/examples/**/*.rs`。
///
/// ⚠️ 这里的 IO 错误**一律 panic**，不许静默 `return` 空表 ——
/// 空表的表现和「全部合规」一模一样（2026-11-21 实测踩到：并发跑全量时
/// `read_dir` 出错，闸门报「只扫到 0 个 .rs」，而单跑是绿的）。
fn candidate_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let crates = repo_root().join("crates");
    let entries = std::fs::read_dir(&crates).unwrap_or_else(|e| {
        panic!(
            "read_dir({}) 失败：{e}\nCARGO_MANIFEST_DIR={}\ncwd={:?}",
            crates.display(),
            env!("CARGO_MANIFEST_DIR"),
            std::env::current_dir().ok()
        )
    });
    for e in entries {
        let e = e.unwrap_or_else(|err| panic!("遍历 {} 时出错：{err}", crates.display()));
        for sub in ["tests", "examples"] {
            let dir = e.path().join(sub);
            if dir.is_dir() {
                collect_rs(&dir, &mut out);
            }
        }
    }
    out.sort();
    out
}

pub(crate) fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir({}) 失败：{e}", dir.display()));
    for e in entries {
        let e = e.unwrap_or_else(|err| panic!("遍历 {} 时出错：{err}", dir.display()));
        let p = e.path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// 这个 crate 下有没有 `candidate_files()` **看得见**的 `.rs`（`tests/` / `examples/` 递归）。
///
/// 跟 [`candidate_files`] 用同一套规则 —— 判据要贴在同一段逻辑上，
/// 不能自己另写一份「什么算候选」的定义（两份一旦不一致，闸门就会说你漏扫了不该漏的）。
fn has_rs_candidates(crate_dir: &Path) -> bool {
    let mut probe = Vec::new();
    for sub in ["tests", "examples"] {
        let dir = crate_dir.join(sub);
        if dir.is_dir() {
            collect_rs(&dir, &mut probe);
        }
    }
    !probe.is_empty()
}

pub(crate) fn rel(path: &Path) -> String {
    path.strip_prefix(repo_root())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn exempted(file: &str) -> bool {
    EXEMPT.iter().any(|(f, _)| *f == file)
}

fn scan() -> (Stats, Vec<Violation>) {
    let mut stats = Stats::default();
    let mut violations = Vec::new();
    let crates_dir = repo_root().join("crates");
    for path in candidate_files() {
        let Ok(src) = std::fs::read_to_string(&path) else {
            continue;
        };
        let sites = src.matches("temp_dir()").count();
        stats.files += 1;
        stats.temp_dir_sites += sites;
        // 按 crate 归账。取路径第一段，不靠 `rel()` 的字符串切分 ——
        // `rel()` 在 cwd 落在仓库外时会返回绝对路径，那时切出来的是垃圾。
        let crate_name = path
            .strip_prefix(&crates_dir)
            .ok()
            .and_then(|p| p.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .unwrap_or_else(|| "<不在 crates/ 下>".to_string());
        let e = stats.per_crate.entry(crate_name).or_insert((0, 0));
        e.0 += 1;
        e.1 += sites;
        let file = rel(&path);
        let masked = mask_comments(&src);
        let raw_lines: Vec<&str> = src.lines().collect();
        for (line, what) in scan_masked(&masked, &src) {
            if exempted(&file) {
                continue;
            }
            violations.push(Violation {
                file: file.clone(),
                line,
                snippet: format!(
                    "{}    ← {}",
                    raw_lines
                        .get(line.saturating_sub(1))
                        .map(|s| s.trim())
                        .unwrap_or(""),
                    what
                ),
            });
        }
    }
    (stats, violations)
}

// ══════════════════════════════════════════════════════════════
// 闸门本体
// ══════════════════════════════════════════════════════════════

/// 🔴 **测试与示例不许用固定名临时目录。**
///
/// 这条红了怎么修，按优先级：
///
/// 1. `src/` 里的单测 ⇒ `let dir = TestDir::new("my-test");`（随机后缀 + drop 自动删）
/// 2. `tests/` / `examples/`（⚠️ `TestDir` 是 `#[cfg(test)]`，**集成测试看不见**）
///    ⇒ `tempfile::Builder::new().prefix("legion-xxx-").tempdir()`
///    （建目录**失败时重试**，不靠时钟赌）
/// 3. 确实必须固定（比如要跨进程共享同一个目录）⇒ 进 [`EXEMPT`]，**写清为什么**。
///
/// ## ⚠️ 别写 `process::id()`
///
/// 这条本来是写「`tests/` / `examples/` ⇒ 名字里带上进程号」的 —— **那是错的**。
/// 同一 test binary 里的多条测试**跑在同一个进程里**，pid 恒定。
/// 等于把 pid 写进文件名当一个常量。
#[test]
fn 测试与示例不许用固定名临时目录() {
    let (stats, violations) = scan();

    // ⚠️ 自检 0：一个文件/一处 `temp_dir()` 都没扫到 ⇒ 路径错了或文件过滤坏了。
    //    没有这条，扫描器坏掉的表现和「全部合规」**一模一样**。
    assert!(
        stats.files >= 30,
        "只扫到 {} 个 .rs（预期 ≥30）⇒ 扫描路径或递归坏了：{}。\
         这不是「都合规」，是闸门自己瞎了。",
        stats.files,
        repo_root().join("crates").display()
    );
    assert!(
        stats.temp_dir_sites >= 30,
        "只扫到 {} 处 `temp_dir()`（预期 ≥30）⇒ 判据的 NEEDLE 写错了：\
         文件和之前一样多，却看不见里面的 `temp_dir()`。",
        stats.temp_dir_sites
    );

    assert!(
        violations.is_empty(),
        "有 {} 处用了**固定名**临时目录：\n{}\n\n\
         为什么必须改：固定名 = 名字跟进程、时间都无关 ⇒\n\
         · 两个 test binary 并行时写同一份目录，互相删对方正在用的文件；\n\
         · 上一次跑挂在中间没清理 ⇒ 下一次在**脏输入**上跑（假绿/假红）。\n\
         实测账（test_support.rs 模块文档）：%TEMP% 堆了 3614 个 legion* 条目 / 156 次测试跑。\n\n\
         修法：\n\
         · src/ 里的单测 ⇒ let dir = TestDir::new(\"my-test\");\n\
         · tests/ examples/ ⇒ tempfile::Builder::new().prefix(\"legion-xxx-\").tempdir()\n\
         · ⚠️ 别写 format!(…, std::process::id()) —— 同一 binary 里 pid 恒定，等于没加\n\
         · 真要固定 ⇒ 进 EXEMPT 并写清理由",
        violations.len(),
        violations
            .iter()
            .map(|v| format!("  {}:{:<5} {}", v.file, v.line, v.snippet))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// 🔴 **每一个含有候选文件的 crate，都必须被扫到。**
///
/// 总量兜底（`files >= 30` / `temp_dir_sites >= 30`）分辨不出「漏了哪个 crate」——
/// 实测：漏扫 `legion-core` 时剩下来的 `legion-ides` 是 51 files / 40 sites，
/// **两条兜底都过线 ⇒ 假绿**；反过来漏扫 `legion-ides` 才会红。单向的分辨力等于没有。
///
/// 三道断言各防一种病：
/// 1. 表里的 crate 必须真的还在 ⇒ 防表变成僵尸（crate 改名/删了，下限还挂着）；
/// 2. 实际值 ≥ 下限 ⇒ 防漏扫（扫不到 ⇒ 0 ⇒ 红）；
/// 3. 磁盘上每个有候选文件的 crate 都在表里 ⇒ 防新成员静默。
///
/// ⚠️ 第 3 道才是这条闸门跟「把数字调得更像真的」的真正区别：
/// 新增 crate 会直接弄红，强迫人当面回答「这个要不要纳入闸门」。
#[test]
fn 每个crate都必须被扫到() {
    let (stats, _) = scan();
    let crates_dir = repo_root().join("crates");

    // ① 表不能指向不存在的东西。
    for (name, _, _) in CRATE_FLOORS {
        assert!(
            crates_dir.join(name).is_dir(),
            "`CRATE_FLOORS` 里的 `{name}` 在 {} 下不存在 ⇒ 这个下限已经管不到任何东西了\
             （crate 改名还是删了？）。\n\
             不能就这么留着：一个指向空处的下限，给人「这个 crate 有人看着」的错觉。",
            crates_dir.display()
        );
    }

    // ② 每个入表的 crate，实际值不能低于下限。
    for &(name, min_files, min_sites) in CRATE_FLOORS {
        let (files, sites) = stats.per_crate.get(name).copied().unwrap_or((0, 0));
        assert!(
            files >= min_files,
            "`{name}` 只扫到 {files} 个 .rs（预期 ≥{min_files}）⇒ 这个 crate 被漏扫了。\n\
             不是「它都合规」，是闸门根本没看它。\n\
             全集共 {} files / {} sites —— 总量兜底看不出这个缺口，\
             这正是本闸门存在的理由。\n\
             查 `candidate_files()` 里 `crates/*` 的循环，和那个 `if dir.is_dir()`。",
            stats.files,
            stats.temp_dir_sites
        );
        assert!(
            sites >= min_sites,
            "`{name}` 里只扫到 {sites} 处 `temp_dir()`（预期 ≥{min_sites}）⇒ \
             文件数过线了，但 NEEDLE 在这个 crate 里看不见东西。\n\
             全集共 {} 处，对比一下就知道是不是只有这里异常。",
            stats.temp_dir_sites
        );
    }

    // ③ 磁盘上有候选文件的 crate，一个都不能落在表外。
    let entries = std::fs::read_dir(&crates_dir)
        .unwrap_or_else(|e| panic!("read_dir({}) 失败：{e}", crates_dir.display()));
    let mut missing: Vec<String> = Vec::new();
    for entry in entries {
        let entry =
            entry.unwrap_or_else(|err| panic!("遍历 {} 时出错：{err}", crates_dir.display()));
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if CRATE_FLOORS.iter().any(|(n, _, _)| *n == name) {
            continue;
        }
        if has_rs_candidates(&entry.path()) {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "这些 crate 有 tests/ 或 examples/ 下的 .rs，但不在 `CRATE_FLOORS` 里：{missing:?}\n\
         它们现在**确实**被扫到了（`candidate_files()` 遍历 `crates/*`），\
         但没有各自的下限 ⇒ 哪天漏扫了也没人知道。\n\n\
         去 `CRATE_FLOORS` 里加上：`(\"<crate>\", 下限文件数, 下限 temp_dir() 处数)`。\n\
         下限取实测值的一半左右 —— 别贴着实测值写，那样删一个文件就红。\n\n\
         这条红不是错，是一个必须当面回答的问题：**新 crate 要不要纳入闸门？**"
    );
}

/// 白名单必须有理由，且**不能过期**。
///
/// 过期白名单比没有白名单更毒：它把闸门变成摆设，而没人会去数白名单有几条。
#[test]
fn 白名单每一项都写了理由而且文件还在() {
    let root = repo_root();
    for (file, why) in EXEMPT {
        assert!(
            !why.trim().is_empty(),
            "白名单 {file} 没写理由 —— 那就是「我不知道，但我不想让它红」"
        );
        assert!(
            root.join(file).is_file(),
            "白名单 {file} 已经不存在了 ⇒ 请删掉这一行。\
             过期白名单会让闸门静默失效。"
        );
    }
}

// ══════════════════════════════════════════════════════════════
// 自检：拿夹具喂扫描器
// ══════════════════════════════════════════════════════════════

const FIXTURE_FIXED_NAME: &str = r#"
fn tmp() -> std::path::PathBuf {
    std::env::temp_dir().join("legion-fixed-name")
}
"#;

const FIXTURE_FIXED_NAME_NO_PATH_PREFIX: &str = r#"
fn tmp() -> std::path::PathBuf {
    temp_dir().join("legion-fixed-name")
}
"#;

const FIXTURE_RAW_STRING: &str = r##"
fn tmp() -> std::path::PathBuf {
    temp_dir().join(r#"legion-fixed"#)
}
"##;

const FIXTURE_ONLY_IN_COMMENT: &str = r#"
// 原来是 temp_dir().join("legion-fixed")，现在改了
/* 块注释里也不能算：temp_dir().join("legion-fixed") */
fn tmp() -> std::path::PathBuf {
    temp_dir().join(format!("legion-ok-{}", std::process::id()))
}
"#;

const FIXTURE_WITH_VAR: &str = r#"
fn tmp() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("legion-{}-{}", tag, std::process::id()))
}
"#;

const FIXTURE_PUSH_FIXED: &str = r#"
fn tmp() -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push("legion-fixed-name");
    p
}
"#;

const FIXTURE_PUSH_OK: &str = r#"
fn tmp() -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("legion-{}-{}", tag, std::process::id()));
    p
}
"#;

const FIXTURE_JOIN_SUBPATH_OK: &str = r#"
fn files() -> Vec<std::path::PathBuf> {
    let dir = crate::test_support::TestDir::new("probe");
    vec![dir.join("red.png"), dir.join("green.png")]
}
"#;

/// 🔴 正例：名字里有变量，**但那个变量是时钟** —— `tests/mcp_split_lock.rs` 的原文。
///
/// 故意写成**跳行**的，一举两得：既证明形态 ③ 能跨行配平，
/// 又证明它真能把存量里的活样本拓下来。
const FIXTURE_CLOCK_UNIQUENESS: &str = r#"
fn mark_path(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "legion-splitlock-{tag}-{pid}-{nanos}.mark",
        pid = std::process::id()
    ))
}
"#;

/// ✅ 负例：`tempfile` 的随机后缀 —— 必须先建好，不能抱上「名字里有个变量就算过」。
const FIXTURE_TEMPFILE_OK: &str = r#"
fn fixture() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("legion-ls-test-").tempdir().unwrap()
}
"#;

/// ✅ 负例：只有 `process::id()`，没有时钟。
///
/// ⚠️ 这条是**故意不判**的（见模块头「已知的边界」）—— `examples/` 一个进程只跑一次，
/// pid 跳 binary 是够用的；而 `src/paths.rs` 里那处要的就是「进程内恒定」。
/// 判太宽会逼人把真实用例也全塞进白名单。
const FIXTURE_PID_ONLY_OK: &str = r#"
fn tmp() -> PathBuf {
    std::env::temp_dir().join(format!("legion-visibility-probe-{}", std::process::id()))
}
"#;

/// 🔴 正例：时钟变量叫一个**短名**（`n`）。
///
/// 守的是「`MIN_VAR_LEN` 不要再涨回去」。第一版把它设成 3，理由是「短名必误伤」——
/// 实测证明误伤是 `contains_word` 的词边界在防，跟长度无关；而长度 3 会让这条**漏掉**。
const FIXTURE_CLOCK_SHORT_NAME: &str = r#"
fn tmp() -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("legion-x-{n}"))
}
"#;

#[test]
fn 扫描器能抓到固定名样本() {
    for (label, src) in [
        ("std::env::temp_dir()", FIXTURE_FIXED_NAME),
        ("裸 temp_dir()", FIXTURE_FIXED_NAME_NO_PATH_PREFIX),
        ("raw string", FIXTURE_RAW_STRING),
    ] {
        let hits = scan_masked(&mask_comments(src), src);
        assert_eq!(
            hits.len(),
            1,
            "{label} 的固定名夹具没被抓到 ⇒ 扫描器坏了（这条闸门会静默放过所有违规）。\
             实际抓到 {hits:?}"
        );
    }
}

#[test]
fn 扫描器不会被注释里的固定名骗过() {
    let hits = scan_masked(
        &mask_comments(FIXTURE_ONLY_IN_COMMENT),
        FIXTURE_ONLY_IN_COMMENT,
    );
    assert!(
        hits.is_empty(),
        "注释里的固定名被当成了违规 ⇒ 剥注释失效。\
         真实后果：tests/browser.rs / shutdown_contract.rs 的注释里写着\
         「原来是 temp_dir().join(\"xxx\") 固定名」，闸门会把**修好的证据**判成违规。\
         实际抓到 {hits:?}"
    );
}

#[test]
fn 扫描器能抓到拿时钟当唯一性的写法() {
    let hits = scan_masked(
        &mask_comments(FIXTURE_CLOCK_UNIQUENESS),
        FIXTURE_CLOCK_UNIQUENESS,
    );
    assert_eq!(
        hits.len(),
        1,
        "`join(format!(… as_nanos()))` 没被抓到 ⇒ 形态 ③ 漏了。\
         后果：这个名字**看着唯一、实际会撞**（同进程内取样会重复），\
         而形态 ①② 会放它过去 —— 闸门变成「教人写错」。实际抓到 {hits:?}"
    );
    assert!(
        hits[0].1.contains("时钟"),
        "抓到了但理由写错了（应该是「拿时钟当唯一性」）：{:?}",
        hits[0]
    );
}

#[test]
fn 扫描器能抓到短名的时钟变量() {
    let hits = scan_masked(
        &mask_comments(FIXTURE_CLOCK_SHORT_NAME),
        FIXTURE_CLOCK_SHORT_NAME,
    );
    assert_eq!(
        hits.len(),
        1,
        "`let n = …as_nanos()` + `format!(\"…{{n}}\")` 没被抓到 ⇒ \
         很可能 `MIN_VAR_LEN` 又被涨回去了。实测：词边界（`contains_word`）已经能防住 \
         短名误伤，长度限制只会让这种真实违规漏掉。实际抓到 {hits:?}"
    );
}

#[test]
fn 扫描器不会冤枉带变量的样本() {
    for (label, src) in [
        ("join(format!)", FIXTURE_WITH_VAR),
        ("push(format!)", FIXTURE_PUSH_OK),
        ("对外层唯一目录再 join 子路径", FIXTURE_JOIN_SUBPATH_OK),
        ("tempfile 随机后缀", FIXTURE_TEMPFILE_OK),
        ("只有 process::id()（故意不判）", FIXTURE_PID_ONLY_OK),
    ] {
        let hits = scan_masked(&mask_comments(src), src);
        assert!(
            hits.is_empty(),
            "{label} 被冤枉了 ⇒ 没有区分力（报得太宽等于逼人全写进白名单）。\
             实际抓到 {hits:?}"
        );
    }
}

#[test]
fn 扫描器能抓到先拿目录再push的写法() {
    let hits = scan_masked(&mask_comments(FIXTURE_PUSH_FIXED), FIXTURE_PUSH_FIXED);
    assert_eq!(
        hits.len(),
        1,
        "`let mut p = temp_dir(); p.push(\"固定名\")` 没被抓到 ⇒ \
         只认 join 的话，push 那条路整个漏掉（而它是等价写法）。实际抓到 {hits:?}"
    );
}

/// 掩码本身的两条性质 —— 所有判据都靠它，它错了上面全错。
#[test]
fn 掩码擦掉字符串内容但保留引号且长度不变() {
    let src = "let a = temp_dir().join(\"legion-x\"); let b = 1;";
    let m = mask_comments(src);
    assert!(
        m.contains("join(\""),
        "引号被擦掉了 ⇒ 分不清字面量和表达式：{m:?}"
    );
    assert!(
        !m.contains("legion-x"),
        "字符串内容没擦掉 ⇒ 字符串里出现 temp_dir() 会被当成代码：{m:?}"
    );
    assert_eq!(m.len(), src.len(), "掩码改变了文本长度 ⇒ 行号会漂");
}
