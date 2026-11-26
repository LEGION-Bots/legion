//! **静态闸门**：测试代码不许「写」一个会被读的进程环境变量（#1015）。
//!
//! # 现场（2026-11-25）
//!
//! CI 上 `processes::registry_tests::stop_does_not_rewrite_an_already_finished_status`
//! 偶发红，报 `起 sh 不该失败: NotFound`。根因不是这条测试写错了：
//!
//! ```text
//! thread A（spawn::tests）  set_var("PATH", "<注入值>:/usr/bin:/bin")
//! thread B（registry_tests）Command::new("sh").spawn() → 按 PATH 找 sh → 找不到
//! ```
//!
//! `std::env` 是**进程级**的，而 `cargo test` 默认多线程。原来 `spawn::tests`
//! 里有一把私有的 `ENV_LOCK`，`processes` 有另一把 `TEST_SERIAL` —— **两把锁 = 没锁**
//! （#385 在 `browser` 那边已经踩过同一个形状）。
//!
//! 修法不是「再加一把锁」（那要把 40 多处读方全串行化，且漏一个就复发），
//! 而是**把写方归零**。这一条闸门守住「不许再长出来」。
//!
//! # 判据
//!
//! **按 crate 求交集**（不同 crate 是不同进程，环境不共享）：
//!
//! ```text
//! 违规 ⇔ ∃ v ∈  测试区里 set_var / remove_var 的变量名
//!            ∩  本 crate 全部 .rs 里 env::var / var_os 的变量名
//! ```
//!
//! ## 为什么是「交集」而不是「一律禁止写」
//!
//! 一个**没有读者**的变量，写它谁也污染不到 —— 比如 `LEGION_TEST_MCP_TOKEN`
//! 是测试自己造、自己读的一次性变量，禁掉它只是逼人加白名单。
//!
//! 反过来，凡是**有读者**的变量（`PATH` / `DGC_BASE_URL` / …）都可能踩到别人，
//! 无论读者在测试里还是生产代码里 —— 生产代码也在同一个 binary 里跑。
//!
//! 这个口径是**算出来的**，不是列出来的：新增一处 `set_var` 不需要谁记得回来
//! 更新白名单，闸门自己会去找「有没有人读它」。
//!
//! # 不覆盖的（写清楚，免得被当成全称保证）
//!
//! - **变量名不是字面量、也不是同文件 `const`** 的写入点（跨文件常量 / `format!` 拼的 /
//!   函数返回的）**扫不出名字**。这种不进白名单，而是计进「未判定」并由
//!   [`扫描器必须能判定绝大多数写入点`] 兜住 —— 判据是「未判定必须为 0」。
//! - **遍历读**（`env::vars()` / `vars_os()`）一次读出全部变量，闸门没法从里面得到变量名 ——
//!   所以**不猜，改成登记**：每个遍历点必须进 [`TRAVERSAL_READS`]，并写明它按什么前缀
//!   收窄。前缀从代码里的 `const` **现算**（不抄值：抄了就会和代码漂开）。
//!   后果两件：没登记的遍历点 ⇒ [`遍历读必须逐点登记`] 红；登记了 ⇒ 以该前缀开头的
//!   测试写入**直接算违规**，哪怕没人 `env::var` 点名读它。
//!   ⚠️ 登记要求「一定有前缀收窄」。真出现不过滤的遍历读（= 能读到一切），
//!   登记不出来就红 —— 那时该改的是那段生产代码，不是闸门。
//! - ⚠️ **读点是全仓并集，不是本 crate。**
//!   原来这里写的是「跨 crate 的污染不存在（各自一个进程）」—— **那句是错的**：
//!   `legion-ides` 的测试 binary 里跑的就是 `legion-core` 的代码（依赖方向
//!   ides → core），那边测试写的 `TZ` 会直接生效在 `core/src/sensing.rs` 的
//!   `env::var("TZ")` 上。2026-11-26 现场验过：同一个 `set_var("TZ", ..)` 写进
//!   `legion-core/tests/` 立刻红，写进 `legion-ides/tests/` 则 16 绿 —— 差别只
//!   在 crate 边界。
//!   代价是**多报**一个具体方向：`legion-core` 自己的测试 binary **不链接** `legion-ides`，
//!   所以 `ides` 那些读点在 core 的进程里根本不会执行，却仍然算进 core 的判据 ——
//!   以后在 core 侧看到「多报」不要以为判据坏了，这是并集的安全侧（2026-11-26 er 在
//!   review #1048 指出、要求把方向写明白）。
//! - **遍历读的前缀**按「**代码结果会不会因某前缀变量的值而改变**」分流（`pollutes` 字段）：
//!   [`TRAVERSAL_READS`] 里今天唯一的实例在 `spawn.rs`，循环体只做 `cmd.env_remove(&k)`
//!   （改的是**子进程**的 `Command` 环境表），本进程一个字没动 ⇒ `pollutes: false`，
//!   前缀只在本 crate 生效。今天实测：前缀全局化会多报
//!   `legion-ides/src/dgc_account.rs:2371/2389` 两条。
//!
//!   ⚠️ **判据式而不是列举**（2026-11-26 er 在 review #1048 指出的）：
//!   先写的是「写回进程环境 / 落盘 / 据值分支」，漏了最容易出现的那一类 —— **透传**。
//!   `cmd.env_remove(&k)` 改成 `cmd.env(&k, &v)` 只有一字之差，而那时测试写的值
//!   **真的**进了子进程 ⇒ 该写 `pollutes: true`。按列举式的清单，有人会照着写 `false`。
//!   所以口径是：**代码结果（本进程的行为、子进程看得见的环境）会不会因为这个前缀变量的值而变**
//!   —— 会（包括透传）⇒ `true`，不会（只读不用、剔掉不进子进程）⇒ `false`。
//!   拿不准就往 `true` 倒：那只是多报，不会漏报。
//!
//!   ⚠️ **没有自动 tripwire，这个字段只能靠人声明。** “文件里出现 `set_var` 就算污染”
//!   这种廉价判据被生产区自己的代码否掉了：`spawn.rs:595`（`ensure_path`）写 `set_var("PATH")`，
//!   跟遍历读无关 ⇒ 会假红。常驻样本只钉住分流行为（[`pollutes_决定前缀进哪个集`]），
//!   钉不住「这条登记该写 true 还是 false」—— 后者只能靠 review。
//!
//!   将来出现真会污染本进程的遍历读（`std::env::remove_var(k)` / `cmd.env(&k, &v)`），
//!   登记时写 `pollutes: true`，前缀自动进全局集 —— **口径靠字段表达，不靠注释约定**。
//! - 那两条 `dgc_account.rs:2371/2389` **不加 `EXEMPT`**：全仓 `IDES_BASE_URL` 零生产读点
//!   （唯一一处是注释），它们今天绿是因为「今天没人读」；那里的写入是**反证条件**
//!   （验它不生效，#487）。一旦有人加回 `std::env::var("IDES_BASE_URL")`，它们自己就红 ——
//!   加豁免会把这个信号**永久关掉**（`exempted()` 优先于 `is_violation`）。
//!   它跟已豁免的 `DGC_BASE_URL` 不同类：那个生产代码真读，只能豁免。
//! - 本文件自身不参与扫描（下面的 `FIXTURE_*` 常量是给自检用的样本，
//!   不排除的话会被自己抓成违规）。
//! - ⚠️ **字符串字面量里出现的 `set_var(...)` 会被当成真代码。**
//!   剥注释时字符串内容是**保留**的（不保留就读不到变量名），所以
//!   `lint_tests.rs` 那类「把代码样本写成 raw string 常量」的文件会被误判。
//!   目前全仓只有本文件这么做，而本文件被排除了。真要往别处写代码样本，
//!   把变量名写成 `SETVAR_PROBE` 之类的占位，或者进白名单说明理由。
//!   这条负向验证过：把 [`self_rel_path`] 改成指向一个不存在的路径 ⇒
//!   闸门立刻红，报的正是本文件 `FIXTURE_*` 里那 5 处。
//! - 同理，字符串里出现的 `::vars()` 也会被算成一个**遍历读点** ⇒ 会要求你登记。
//!   方向是保守的（多扫 ≠ 漏扫），但它确实是个假红源头；真撞上就把字符串拆开写。
//! - 前缀匹配是 `starts_with`：`MISE_` 能盖住 `MISE_DATA_DIR`，盖不住 `X_MISE_`。
//!   这条只能靠「前缀写对」保证，推不出来 —— 登记里的 `why` 就是给人看这个的。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::lint_tempdir::{collect_rs, rel, repo_root};

/// **只剥注释、保留字符串内容**的 mask。
///
/// ⚠️ 不能用 [`crate::lint_tempdir::mask_comments`]：那一把把**字符串内容**
/// 也换成了空格（它关心的是「有没有调 `temp_dir()`」，代码里不放字符串也不影响），
/// 而本闸门的判据全在字符串里（`set_var("PATH", …)` 的变量名）。
/// 拿它扫，会得出一堆空白变量名 —— 闸门看起来在跑，实际什么都没看到。
///
/// 替掉注释的字节用空格（**保留换行**），行号不会漂。
fn strip_comments(src: &str) -> String {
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
                    out.push(c);
                    i += 1;
                    continue;
                }
                // raw string：`r"` / `r#"` / `r##"` …
                if c == b'r' {
                    let mut j = i + 1;
                    let mut hashes = 0;
                    while j < n && b[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    if j < n && b[j] == b'"' {
                        st = St::Raw(hashes);
                        out.extend_from_slice(&b[i..=j]);
                        i = j + 1;
                        continue;
                    }
                }
                out.push(c);
                i += 1;
            }
            St::Line => {
                if c == b'\n' {
                    st = St::Code;
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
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
                    st = if depth == 1 {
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
                if c == b'\\' && i + 1 < n {
                    out.push(c);
                    out.push(b[i + 1]);
                    i += 2;
                    continue;
                }
                if c == b'"' {
                    st = St::Code;
                }
                out.push(c);
                i += 1;
            }
            St::Raw(h) => {
                if c == b'"' {
                    let closes = if h == 0 {
                        true
                    } else {
                        i + h < n && (1..=h).all(|k| b[i + k] == b'#')
                    };
                    if closes {
                        let end = if h == 0 { i + 1 } else { i + 1 + h };
                        out.extend_from_slice(&b[i..end]);
                        i = end;
                        st = St::Code;
                        continue;
                    }
                }
                out.push(c);
                i += 1;
            }
        }
    }

    // 逐字节拼回来：多字节 UTF-8 在 Code / Str / Raw 下是原样 push 的，
    // 只有在注释里才被换成了空格 —— 所以不会把汉字一分为二。
    String::from_utf8_lossy(&out).into_owned()
}

/// 白名单：`(仓库相对路径, 变量名, 为什么它是安全的)`。
///
/// ⚠️ 每一项都必须**还活着**（[`白名单每一项都还活着而且写了理由`] 断言它此刻
/// 真的还在违规清单里）—— 否则清理时忘了删这行，白名单会悄悄腐烂，
/// 下一次真违规就这样被一条过期的豁免放过去。
const EXEMPT: &[(&str, &str, &str)] = &[(
    "crates/legion-ides/src/dgc_account.rs",
    "DGC_BASE_URL",
    "「都没配 ⇒ 报 NoBaseUrl」这条只能靠**真的清掉**环境变量来验（没有任何参数能表达
     「环境里不存在它」）。已改为拿 crate 级 `serial()` 锁 + drop guard 恢复原值，
     所以它不再泄漏给后面的测试。把 `resolve_base_url` 拆成显式传参可以彻底躲开这个豁免，
     但那是另一个重构，不塞进 #1015。",
)];

/// 遍历读（`env::vars()` / `env::vars_os()`）的**登记表**。
///
/// 为什么不是「扫出来自动判」：遍历读返回的是 `(String, String)` 的迭代器，
/// 静态拿不到变量名。能自动判的只有「它在哪」和「它按什么前缀收窄」——
/// 而「它到底能看见哪些变量」只有写那段代码的人知道。
///
/// 所以这里把「不知道」变成一个**必须显式声明的事实**，并且两头都会红：
/// 多了（文件里没遍历读了）红，少了（新遍历点没登记）红。
struct TraversalRead {
    /// 仓库相对路径。
    file: &'static str,
    /// 前缀列表从哪个 `const` 取。
    ///
    /// ⚠️ **不抄值**：把 `["MISE_", "IDES_"]` 抄在这里，代码改了这边不会红，
    /// 而它红了也没人知道该改哪边（同一事实两处定义）。现算就不会漂：
    /// `const` 改名 / 清空 / 挪走 ⇒ [`遍历读必须逐点登记`] 立刻红。
    prefix_const: &'static str,
    /// 这个遍历点会不会**把读到的内容带进本进程的行为**（写回进程环境 / 落盘 / 据值
    /// 分支）。
    ///
    /// 它决定前缀的生效范围，而且这个字段本身就是判据 —— 2026-11-26 er 的 review ③：
    ///
    /// - `false`：它对「有谁写了这些变量」**不敏感**（当前唯一一例只把命中的键从
    ///   **子进程**的环境表里 `env_remove` 掉，本进程一个字没改）⇒ 别的 crate 的测试
    ///   写这些前缀**改不了它的结果** ⇒ 前缀只在本 crate 生效就够。
    /// - `true`：敏感（按读到的值分支 / 写回当前进程 / 落盘）⇒ 依赖它的 crate 里写这
    ///   些前缀**就是**污染 ⇒ 前缀必须**全局**生效。
    ///
    /// ⚠️ 原来这里没有这个字段，用的是「前缀一律只算本 crate」。那条口径是**错的原因
    /// 写对了结论**：它让下一个人栽 —— 将来有人在 core 加一个**真写进程环境**的遍历
    /// 读，按旧口径它的前缀仍然只算 core，于是 ides 那个进程里的写入**整份漏掉**。
    pollutes: bool,
    /// 为什么这个遍历点不会造成「测试写坏别人」：写清楚它看见什么、看不见什么。
    why: &'static str,
}

const TRAVERSAL_READS: &[TraversalRead] = &[TraversalRead {
    file: "crates/legion-core/src/spawn.rs",
    prefix_const: "HOST_INJECTED_ENV_PREFIXES",
    // 不敏感：循环体只有 `cmd.env_remove(&k)`，改的是**子进程**的 `Command` 环境表，
    // 当前进程一个字没动（`spawn.rs:411-421`）。谁来写这些前缀，探测 shell 都拿不到
    // 它们 —— 结果不变。
    pollutes: false,
    why: "只用于「剔除宿主 app 注入的变量」：`for (k, _) in std::env::vars()` 后只对
           `MISE_` / `IDES_` 前缀调 `env_remove`，不把值带出去也不落盘。
           所以它能«看见»的写入只有这两个前缀下的变量 —— 而它们里唯一被测试写的是
           `tests/spawn_path_e2e.rs` 的 `MISE_DATA_DIR` / `IDES_HOME`，那个文件只有
           一个 `#[test]`（文件头写着：拆成三个 ⇒ 8 次跑 2 次红），整份被「单测试 ⇒
           天然串行」放行，且它是**独立 test binary**，与本 crate 的 lib 测试不同进程。
           一旦那个文件加第二个测试，这两处写入就会变成违规 —— 那是对的，到时就该
           把它们改掉，而不是把这条登记改宽。",
}];

/// 每个 crate 至少该被扫到多少个 `.rs`（抓「整块漏读」）。
///
/// ⚠️ 下限取实测值的**一半左右**，用途是「抓到 0」而不是「锁死当前数量」：
/// 贴着实测值写 ⇒ 删一个文件就红，最后必然被调低成摆设。
///
/// 2026-11-26 实测：`legion-core` 112 · `legion-ides` 69 · `legion-mail` 16 ·
/// `legion-webui` 21（`src-tauri/src`，排除 `examples` / `benches` / `build.rs`）。
const CRATE_FLOORS: &[(&str, usize)] = &[
    ("legion-core", 60),
    ("legion-ides", 35),
    ("legion-mail", 8),
    ("legion-webui", 10),
];

/// **本文件自己的仓库相对路径**（扫描时跳过它，理由见模块文档最后一条）。
///
/// ## 为什么是算出来的，不是一个 `const` 字符串
///
/// 第一版是个手写常量，还加了一条自检去比对它。自检**立刻红了** ——
/// `file!()` 在 workspace 构建下已经是 `crates/legion-core/src/lint_test_env.rs`，
/// 再拼 `CARGO_MANIFEST_DIR` 就成了 `.../crates/legion-core/crates/legion-core/...`。
///
/// 手写常量 + 比对自检，本质上是「同一个事实两处定义」；换文件名那天它就会漂，
/// 而漂的后果不是多报：下面那些 `FIXTURE_*` 里**真的有** `set_var("PATH")`，
/// 一旦不再跳过自身，闸门会把它自己的 fixture 判成真违规 —— **假红**。
/// 看见假红的人很可能去改 fixture 而不是改路径。
///
/// ⇒ 直接用 `file!()`（编译期就定死，不会漂）。
fn self_rel_path() -> String {
    let f = file!().replace('\\', "/");
    if f.starts_with("crates/") {
        // workspace 构建：`file!()` 已经是仓库相对。
        f
    } else {
        // crate 单独构建：`file!()` 是 crate 相对（`src/lint_test_env.rs`）。
        format!("crates/legion-core/{f}")
    }
}

/// ⭐ **`self_rel_path()` 必须真的指向本文件。**
///
/// 算出来的路径也可能算错（上面的分支就是猜的），所以还要验它**展开成一个存在的文件**。
/// 不验的话，一旦算错，闸门会静默地把自身的 `FIXTURE_*` 当成真违规 ——
/// 或者反过来，把一个真文件当成自身跳掉。
#[test]
fn 排除自身用的是真实路径() {
    let p = self_rel_path();
    assert!(
        p.ends_with("src/lint_test_env.rs"),
        "`self_rel_path()` 算出来 {p:?}，尾段不对"
    );
    assert!(
        repo_root().join(&p).is_file(),
        "`self_rel_path()` 算出来 {p:?}，但 {} 不是一个存在的文件 —— 跳过的就不是「自身」了",
        repo_root().join(&p).display()
    );
}

// ============================================================================
// 提取
// ============================================================================

/// 一个「写进程环境」的点。
#[derive(Debug, Clone)]
struct Write {
    file: String,
    line: usize,
    /// 解析出来的变量名（`None` ⇒ 静态判不出来，见模块文档）。
    var: Option<String>,
    /// 原文那一行，报错时贴出来让人一眼定位。
    raw: String,
}

/// 从 `masked`（已剥注释）里挑出所有 `callee(...)` 调用，返回参数字符串。
///
/// `callee` **不带括号**；本函数负责确认它后面紧跟 `(`。
///
/// ⚠️ 返回值是 `Option<String>`：`None` 表示「**找到了调用点，但括号没在本行闭合**」
/// （跨行写法）。
///
/// 2026-11-26 实测（review #1038）：原来这种写法被 `if let Some(arg)` **静默丢掉**，
/// 于是
///
/// ```text
/// std::env::set_var(
///     "PATH",
///     "/x",
/// );
/// ```
///
/// 在 11 条闸门测试下**全绿** —— 不是「放行」，是「看不见」。而它连
/// [`扫描器必须能判定绝大多数写入点`] 都躲过了（那条只管 `var: None`，
/// 而这里根本没产出 `Write`）。跨行是 rustfmt 对长参数的自然结果，迟早会出现。
fn calls(masked: &str, callee: &str) -> Vec<Option<String>> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(found) = masked[from..].find(callee) {
        let at = from + found;
        let after = &masked[at + callee.len()..];
        let trimmed = after.trim_start();
        if trimmed.starts_with('(') {
            let open = at + callee.len() + (after.len() - trimmed.len());
            if let Some(arg) = first_arg(masked, open) {
                out.push(Some(arg));
            } else {
                // 括号跨了行 —— 记成「有这个写入点但判不出名字」，交给
                // [`扫描器必须能判定绝大多数写入点`] 去红。
                out.push(None);
            }
        }
        from = at + callee.len();
    }
    out
}

/// 取 `open`（指向 `(`）之后到**顶层** `,` 或 `)` 之间的内容。
///
/// 认字符串（含转义），所以 `foo("a,b")` 不会被逗号切错。
fn first_arg(text: &str, open: usize) -> Option<String> {
    let b = text.as_bytes();
    let mut depth = 0i32;
    let mut start = None;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'(' => {
                depth += 1;
                if depth == 1 {
                    start = Some(i + 1);
                }
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return start.map(|s| text[s..i].to_string());
                }
            }
            b',' if depth == 1 => {
                return start.map(|s| text[s..i].to_string());
            }
            b'"' => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if b[i] == b'"' {
                        break;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 同文件里的 `const NAME: &str = "VALUE";`。
///
/// ⚠️ 只认同文件 —— 跨文件的常量要继续追 `use`，那是小型类型检查器了，
/// 收益抵不上复杂度。判不出来的会进「未判定」被 [`扫描器必须能判定绝大多数写入点`] 拦住。
fn str_consts(masked: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in masked.lines() {
        let Some(pos) = line.find("const ") else {
            continue;
        };
        let rest = &line[pos + "const ".len()..];
        let Some(eq) = rest.find(" = \"") else {
            continue;
        };
        let head = rest[..eq].trim();
        let Some(colon) = head.find(':') else {
            continue;
        };
        let ident = head[..colon].trim();
        if ident.is_empty() {
            continue;
        }
        let after = &rest[eq + " = \"".len()..];
        let Some(endq) = after.find('"') else {
            continue;
        };
        out.insert(ident.to_string(), after[..endq].to_string());
    }
    out
}

/// 把调用参数解析成变量名：字面量，或同文件 `const`。
fn resolve_name(arg: &str, consts: &BTreeMap<String, String>) -> Option<String> {
    let t = arg.trim();
    if let Some(inner) = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return Some(inner.to_string());
    }
    consts.get(t).cloned()
}

/// 这个文件**整体**是不是测试代码（`tests/` 下的集成测试、`*_tests.rs`）。
fn is_test_file(rel_path: &str) -> bool {
    rel_path.contains("/tests/")
        || rel_path.ends_with("_tests.rs")
        || rel_path.ends_with("/tests.rs")
}

/// 文件里**测试项**的个数（`#[test]` / `#[tokio::test]` / `#[rstest]` / `#[test_case]` …）。
///
/// 用途只有一个：集成测试文件是**独立进程**，只有一个测试项 ⇒ 天然串行。
///
/// ⚠️ 2026-11-26 改（review #1038）：原来只认**字面** `#[test]`，于是
/// `#[tokio::test]` 一个都不数。后果不是「少报一点」，而是**放行的前提是假的**：
/// 全仓实测 **11** 个 `tests/*.rs` 因此被判成「单测试」（`browser_tool.rs` 实际 24 个、
/// `mcp_manager_tool.rs` 实际 61 个），它们**整份文件被跳过**。
/// 现场验过：往 `browser_tool.rs` 的一个 tokio 测试里塞 `set_var("PATH", …)`，
/// 11 条闸门测试全绿。
///
/// ⚠️ 数字口径（2026-11-26，hemo 复核后我改的）：`tests/` 下 `.rs` 共 **67** 个 ——
/// 误跳过 **11** · 正确跳过（两条规则都 ≤1）**7** · 本来就在扫 **49**。
/// 我第一版写「12」，是把 `account_tool_e2e.rs` 算进去了（它两条规则下都是 1，
/// 从来没被误跳过）。
///
/// ⇒ 判据换成「任何带 `test` 的注解」（超集，偏保守：多算 = 多扫，漏算才是洞）。
///
/// ⚠️ 2026-11-26 改第二轮（hemo 在 #1038 review 里点的，分工到「谁被豁免」这一侧）：
/// 判据从「逐**行**」换成「逐**注解组**」。
///
/// 逐行版被格式骗过去 —— 这一行
///
/// ```ignore
/// #[cfg(test)] mod x { #[test] fn t() { … } }
/// ```
///
/// 以 `#[cfg(test` 开头，被排除条件吞掉，里面的 `#[test]` 一个都不数 ⇒
/// `test_count` 返回 0 ⇒ 「单测试 ⇒ 天然串行」放行 ⇒ 整份文件跳过。
/// 这是我验自己补丁时撞到的：写成一行时闸门**绿**，拆成多行才红。
///
/// 新判据：`#[` 起头、括号内配对、`]` 收尾 = 一组。每组去掉尾部 `(...)`
/// 之后看头 —— `cfg` / `cfg_attr` 开头不算（条件编译不是测试项），含 `test` 的算
/// （`#[test]` / `#[tokio::test]` / `#[rstest]` / `#[test_case(…)]`）。
///
/// 全仓实测（67 个 `tests/*.rs`）：新旧规则**逐个文件完全一致**，0 个文件变化
/// ⇒ 收紧零代价，只是把单行写法的洞补上。
fn test_count(masked: &str) -> usize {
    let b = masked.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] != b'#' || b[i + 1] != b'[' {
            i += 1;
            continue;
        }
        // 这一组的结尾 `]`；`(` `{` 让深度加一，`)` `}` 减一。
        let start = i + 2;
        let mut depth = 0i32;
        let mut j = start;
        while j < b.len() {
            match b[j] {
                b'(' | b'{' => depth += 1,
                b')' | b'}' => depth -= 1,
                b']' if depth <= 0 => break,
                _ => {}
            }
            j += 1;
        }
        if j >= b.len() {
            break; // 没闭合，不往下猜（剩下的当看不见，比编一个数诚实）
        }
        let inner = &masked[start..j];
        let head = inner.split('(').next().unwrap_or("").trim();
        if !head.starts_with("cfg") && inner.contains("test") {
            n += 1;
        }
        i = j + 1;
    }
    n
}

/// 这个 `.rs` 是不是**独立测试 target 的 crate root**。
///
/// cargo 只给下面两种路径生成 test target，其余都是**被 `mod` 进去**的子模块：
///
/// | 路径 | crate root？ | 谁在跑它 |
/// |---|---|---|
/// | `tests/<name>.rs` | ✅ | 自己一个进程 |
/// | `tests/<name>/main.rs` | ✅ | 自己一个进程 |
/// | `tests/common/mod.rs` | ❌ | 被 `mod` 进**别人的** binary |
/// | `tests/<dir>/<other>.rs` | ❌ | 同上 |
///
/// ⚠️ 2026-11-26 修（这是 #1038 review 之后剩下的第四个洞）：原判据是
/// `rel_path.contains("/tests/")`，于是 `crates/legion-ides/tests/common/mod.rs`
/// 也被当成「独立进程」。它有 **0** 个测试项，天然满足「≤1」⇒ 整份文件被跳过。
/// 但它被 **21 个** test 文件 `mod common;` 进去，跟着那 21 个 binary 各自并行跑。
/// 现场验过：往它里面塞 `set_var("PATH", …)`，13 条闸门测试**全绿**。
///
/// 判据用路径结构，不查「谁引用了我」—— 后者要解析 `mod` 树，写半吊子必然
/// 静默漏读（跟 #1038 里拒掉「依赖闭包」是同一个理由）。
fn is_test_crate_root(rel_path: &str) -> bool {
    let Some((pre, rest)) = rel_path.split_once("/tests/") else {
        return false;
    };
    // ⚠️ `/tests/` 前面那段必须是 **package 根**。
    //
    // `crates/x/src/tests/foo.rs` 字面上也含 `/tests/`、`rest` 也只有一段 ——
    // 但它是 lib test binary 的**一部分**（被 `mod` 进去跟着整个 binary 并行跑），
    // 不是独立进程，前提跟 `tests/common/mod.rs` 一样是假的。
    //
    // ⚠️ 按**段**判，不按子串判：`crates/legion-webui/src-tauri/tests/x.rs` 里
    // `src-tauri` 是一段，不是 `src` —— 它确实是个独立 package 的 tests 目录。
    // 写成 `pre.contains("src")` 就会把这种真 crate root 一起误杀（静默变成「多扫」，
    // 表面上无害，但判据从此不再描述它声称描述的东西）。
    if pre.split('/').any(|seg| seg == "src") {
        return false;
    }
    matches!(
        rest.split('/').collect::<Vec<_>>().as_slice(),
        [_] | [_, "main.rs"]
    )
}

/// 「集成测试文件只有一个测试项 ⇒ 天然串行，谁也污染不到」这条豁免。
///
/// 抽成函数**只为能测**：判据埋在 `scan_with` 的循环里就没法验，只能靠往真文件
/// 注入 —— 而注入这件事本身会被「注入写错」骗过去（我这轮栽过一次：`Add-Content`
/// 参数没转义，文件根本没改，13 条绿被我当成「洞在」的证据）。
fn exempt_as_single_test(rel_path: &str, masked: &str) -> bool {
    is_test_crate_root(rel_path) && test_count(masked) <= 1
}

/// 一个文件里**测试区**的所有写入点。
///
/// 测试区的界线：整份文件是测试 ⇒ 全程；否则从第一次出现 `cfg(test` 的那行起。
/// 这条界线**偏保守**（多算测试区），因为漏算生产区的写入不会造成污染，
/// 而漏算测试区的写入正是本闸门要抓的东西。
fn writes_in(rel_path: &str, masked: &str) -> Vec<Write> {
    let masked = fold_path_spaces(masked);
    let masked = masked.as_str();
    let consts = str_consts(masked);
    let mut in_test = is_test_file(rel_path);
    let mut out = Vec::new();

    for (idx, line) in masked.lines().enumerate() {
        if !in_test && line.contains("cfg(test") {
            in_test = true;
        }
        if !in_test {
            continue;
        }
        for callee in ["set_var", "remove_var"] {
            for arg in calls(line, callee) {
                out.push(Write {
                    file: rel_path.to_string(),
                    line: idx + 1,
                    var: arg.as_deref().and_then(|a| resolve_name(a, &consts)),
                    raw: line.trim().to_string(),
                });
            }
        }
    }
    out
}

/// 把 `::` **两侧的行内空白**折叠掉：`std :: env :: var` → `std::env::var`。
///
/// 为什么需要：四处识别（[`reads_in`] / [`traversal_sites`] / [`writes_in`] /
/// [`env_import_hazards`]）都靠字面 `::` 定位。Rust 允许 `::` 两侧留空白，于是
/// `std :: env :: var("TZ")` 让点名读消失、`std :: env :: vars()` 让遍历读消失、
/// `use std :: env :: set_var as sv` 让写入点消失 —— 换排版就能同时失明三处，
/// **而排版不是语义**。2026-11-26 er 在 review #1048 报了 import 侧，我把调用点侧三种
/// 也实测拓出来了。
///
/// 只折**行内**空白，不折换行：折换行会改变行号，而报红必须报准物理行。
/// 代价是 `std::` `↵` `env`（把路径断在 `::` 之后的写法）仍看不见 —— 今天全仓 0 处，
/// 记作边界而不是假装盖住了。
///
/// 跳过字符串字面量内部（含 `\"` 转义）：那里的 `::` 是数据不是路径，折了会让
/// `resolve_name` 拿到不同的字符串。
/// 在 `use` 语句里找 `env` **作为路径段**、后面（可留行内空白）紧跟 `::` 的位置，
/// 返回 `::` 之后的部分。
///
/// 为什么不用 `split_once("env::")`：`fold_path_spaces` 只折 `::` **后**侧的空白
/// （折前侧会把 `use ::std::env` 变成 `use::std::env`，关键字后的空格一没，
/// `find("use ")` 当场失明）。于是 `std :: env :: set_var` 折出来是
/// `std ::env ::set_var` —— `env` 和 `::` 之间那个空格还在，
/// `split_once("env::")` 找不到。**判据这边容忍前侧空白**，比在 fold 里赌
/// 哪个空格是关键字分隔符更稳。
///
/// 边界：`environment` 这种词里的 `env` 会被 find 命中，但后面不是 `::` ⇒ 不算。
fn after_env_path(s: &str) -> Option<&str> {
    let mut from = 0usize;
    while let Some(p) = s[from..].find("env") {
        let at = from + p;
        let after = &s[at + 3..];
        let trimmed = after.trim_start_matches([' ', '\t']);
        if let Some(b) = trimmed.strip_prefix("::") {
            return Some(b);
        }
        from = at + 3;
    }
    None
}

fn fold_path_spaces(src: &str) -> String {
    let ch: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut in_str = false;
    while i < ch.len() {
        let c = ch[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < ch.len() {
                out.push(ch[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
            continue;
        }
        // ⚠️ 只折 `::` **后面**的空白，不折前面的。
        //    `std ::env::var` 里 `::var` 照样能命中，够用；而折前面的会把
        //    `use ::std::env::*` 变成 `use::std::env::*` —— 关键字和路径之间的
        //    空格被吃掉，`line.find("use ")` 当场失明（2026-11-26 实测撞到，
        //    19 形态表里 `use ::std::env::*` 那条红了）。
        // `::`：原样输出，再吃掉后面的行内空白。
        if c == ':' && i + 1 < ch.len() && ch[i + 1] == ':' {
            out.push_str("::");
            i += 2;
            while i < ch.len() && (ch[i] == ' ' || ch[i] == '\t') {
                i += 1;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// 一个文件里所有**被点名读取**的变量名（`env::var` / `var_os`）。
fn reads_in(masked: &str) -> Vec<(usize, Option<String>)> {
    let masked = fold_path_spaces(masked);
    let masked = masked.as_str();
    let consts = str_consts(masked);
    let mut out = Vec::new();
    for (idx, line) in masked.lines().enumerate() {
        for callee in ["::var", "::var_os"] {
            for arg in calls(line, callee).into_iter().flatten() {
                out.push((idx + 1, resolve_name(&arg, &consts)));
            }
        }
    }
    out
}

// ============================================================================
// 收集
// ============================================================================
/// 一个文件里所有**遍历读**的行号（`::vars()` / `::vars_os()`）。
///
/// 为什么要单独列：这种读**拿不到变量名**，但它能看见的变量比任何一个点名读都多 ——
/// 正是闸门最容易被它绕过的地方（review #1038 的 er 提的 ②）。
///
/// 只认带 `::` 的形式（`std::env::vars()` / `env::vars_os()`）：`foo.vars()` 那种
/// 跟进程环境没关系，拿它当遍历读只会造假红。
///
/// ⚠️ 这条规则的**代价**：`use std::env::vars;` 之后写 `vars()`，行里就没有 `::vars()`
/// 了 ⇒ 这个调用点看不见。2026-11-26 er 实测过（16/16 全绿），我也按代码结构确认
/// 过：`contains("::vars()")` 不可能命中 `vars()`。
/// 所以配套一条 [`遍历读不许起别名`]：别名 import 本身就直接红 —— 否则「把 env::vars
/// 起个别名」就能把整个遍历读从闸门眼皮下拿走，而且是**改东西**而不是加东西才看得见。
fn traversal_sites(masked: &str) -> Vec<usize> {
    let masked = fold_path_spaces(masked);
    masked
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains("::vars()") || l.contains("::vars_os()"))
        .map(|(i, _)| i + 1)
        .collect()
}

/// `use std::env::…` 把读写名字弄成**闸门看不见**的行号。
///
/// 为什么需要它：闸门的三处识別（[`reads_in`] / [`traversal_sites`] / [`writes_in`]）
/// 都是**行内字面子串**判据，都依赖调用点带 `::` 或带原名。于是任何「把名字先弄进作
/// 用域」的写法都会把对应调用点整份蒸发 —— 这不是「多报少报」两可，是静默失明。
///
/// 三族（第一族 2026-11-26 我在 review #1041 补的，后两族是 er 在 review #1048 实测出来的）：
///
/// 1. **glob**：`use std::env::*;` ⇒ `vars()` / `var("X")` / `set_var(..)` 全都不带
///    `::`，读点、遍历点、写入点**三处同时**消失。旧判据要行里有 `vars` 子串，而 glob
///    行只有 `env::*` ⇒ 两道都看不见（er 实测 17 全绿）。
/// 2. **点名读**：`use std::env::var;` / `use std::env::var as read_env;` ⇒ 调用点写作
///    `var("X")` / `read_env("X")`，`::var` 命不中 ⇒ 被点名读蒸发（就是 er 的 ②B）。
/// 3. **写入起别名**：`use std::env::set_var as sv;` ⇒ `sv("X", ..)` 里没有 `set_var`
///    子串 ⇒ 写入点蒸发。
///    （不写别名、直接 `use std::env::set_var;` **不算**：`set_var(` 子串照样命中，
///    报红只会逼大家去加 `#[allow]`。）
///
/// ⚠️ **已知边界，没盖**（不假装它不存在）：`let f = std::env::var;` / 把函数当值传出去
/// 这类「不是 import 的绑定」。行内文本判据分不清「把函数当值用」和「调用它」需要 AST，
/// 静态文本做不到 —— 已在 #1015 记下。今天的实际收益是 0（全仓 `use std::env::*` /
/// 三种别名写法实测 **0 处**），所以这条不改变当前判定结果，只堵住以后的路。
fn env_import_hazards(masked: &str) -> Vec<(usize, &'static str)> {
    const READ_ITEMS: [&str; 4] = ["var", "var_os", "vars", "vars_os"];
    const WRITE_ITEMS: [&str; 2] = ["set_var", "remove_var"];

    // `std :: env :: set_var` 这种空格分隔先折掉（否则下面 `split_once("env::")` 找不到）。
    let folded = fold_path_spaces(masked);
    let lines: Vec<&str> = folded.lines().collect();
    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < lines.len() {
        let line = lines[idx];
        let start_line = idx + 1; // 拼合后报红仍报 use 语句的**起始**行
        let Some(at) = line.find("use ") else {
            idx += 1;
            continue;
        };
        // ⚠️ use 语句可以写很多行：
        //     use std::env::{
        //         set_var as sv,
        //     };
        // 逐行判的话第一行拿到 `{`、token 为空 ⇒ 放走；后两行没有 `use ` ⇒ 不进来。
        // 所以先把这条语句拼到 `;` 再判 —— **报红仍报起始行**（`idx + 1`）。
        // 2026-11-26 er 在 review #1048 实测了这个形态，同一天我把 `std :: env :: …`
        // 那族（`::` 两侧空白）也拓到调用点侧。
        let mut stmt = line[at..].to_string();
        let mut last = idx;
        while !stmt.contains(';') && last + 1 < lines.len() {
            last += 1;
            stmt.push(' ');
            stmt.push_str(lines[last].trim());
        }
        idx = last + 1;

        let rest = stmt.as_str();
        // 认「`env` 作为路径段、后面还接着 `::`」的任何写法，**不要求 `std::env` 紧邻**：
        //   use std::env::var;   use std::{env::var};   use super::env::*;
        // ⚠️ 旧写法要求 `rest.contains("std::env") || rest.contains(" env::")`，于是
        //    `use std::{env::var};` / `use std::{env::*};` / `use std::{env::{self, var}};` /
        //    `use super::env::var;` / `use crate::env::*;` 五个形态全部放走（2026-11-26 实测漏 4 个）。
        //    这不是「少报一点」—— 它们让调用点写作 `var(…)` / `vars()`，三处识别同时失明。
        let Some(body) = after_env_path(rest) else {
            continue;
        };
        // ① glob：`env::*`（body 以 `*` 起头；`std::{env::*}` 也走这条）
        if body.trim_start().starts_with('*') {
            out.push((
                start_line,
                "`use std::env::*`（glob）—— 调用点不带 `::`，点名读 / 遍历读 / 写入点\
                 三处同时从闸门眼里消失",
            ));
            continue;
        }
        // ②③ 逐个 token 看：读名字一律算，写名字只在后面跟 `as` 时算。
        let toks: Vec<&str> = body
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|t| !t.is_empty())
            .collect();
        for (i, t) in toks.iter().enumerate() {
            if READ_ITEMS.contains(t) {
                out.push((
                    start_line,
                    "`use std::env::var…` —— 调用点写作 `var(…)`，行里没有 `::var`，\
                     被点名读和遍历读都看不见",
                ));
                break;
            }
            if WRITE_ITEMS.contains(t) && toks.get(i + 1) == Some(&"as") {
                out.push((
                    start_line,
                    "`use std::env::set_var as …` —— 调用点写作别名，行里没有 `set_var`，\
                     写入点从此看不见",
                ));
                break;
            }
        }
    }
    out
}

/// 把 `const NAME: &[&str] = &["A", "B"];` 里的 **字面量列表**取出来。
///
/// 只认同一行 / 同一个 `;` 之前的声明。取不到（改名、改成函数返回、挪到别的文件）
/// 就返回 `None` —— 调用方把它当**登记失效**报红，不要猜一个默认值。
fn str_slice_const(masked: &str, name: &str) -> Option<Vec<String>> {
    let needle = format!("const {name}");
    // ⚠️ 必须要求**名字边界**：`find("const NAME")` 会命中 `const NAME_RENAMED`，
    // 于是「把常量改名」这种改动它照样能解析出旧值 —— 闸门看着有牙，实际
    // 已经和代码漂开了。（验 N2 时现场拓到的：注入 `_RENAMED` 之后仍然绿。）
    let at = {
        let mut found = None;
        let mut from = 0usize;
        while let Some(i) = masked[from..].find(&needle) {
            let p = from + i;
            let next = masked[p + needle.len()..].chars().next();
            if !next.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                found = Some(p);
                break;
            }
            from = p + needle.len();
        }
        found?
    };
    let decl = &masked[at..];
    let decl = &decl[..decl.find(';')?];

    let mut out = Vec::new();
    // 按 `"` 切开之后，偶数位是「引号之间」，奇数位是「一对引号之间」。
    // 用 `chunks(2)` 而不是 `while let Some(x) = it.next()`：后者 clippy 会报
    // `while_let_on_iterator`（CI 是 `-D warnings`）。
    for pair in decl.split('"').skip(1).collect::<Vec<_>>().chunks(2) {
        if pair.len() == 2 {
            out.push(pair[0].to_string());
        }
    }
    Some(out)
}

/// 一个写入点是不是违规 —— **这条判定只有这一处**。
///
/// 两个来源：
/// 1. 变量名被**点名读**（`env::var` / `var_os`）；
/// 2. 变量名命中某个**已登记的遍历读**的前缀 —— 没人点名读它，但遍历会看见它。
///
/// ⚠️ 第 2 条就是 review #1038 的 ②：只做第 1 条时，
/// `set_var("MISE_DATA_DIR", …)` 在全部闸门测试下**全绿**（没人按名读它），
/// 而生产代码的 `for (k, _) in std::env::vars()` 明明看得见它。
/// 把一条遍历读登记解析出的前缀按 `pollutes` 分到两个集里。
///
/// 抽成函数是为了**能被常驻测试直接钉住**：字段本身若无样本，哪天它被改成死代码
/// （恒 false，或干脆不再参与判定），没有任何测试会红 —— 而那时它的失效形态
/// 和「全仓合规」一模一样。2026-11-26 er 在 review #1048 指出的就是这个：
/// `pollutes` 当时只有手工实验（Y1）活着。
fn route_traversal_prefixes(
    pollutes: bool,
    sentinel: String,
    list: Vec<String>,
    global: &mut Vec<String>,
    local: &mut Vec<String>,
) {
    if pollutes {
        global.push(sentinel);
        global.extend(list);
    } else {
        local.push(sentinel);
        local.extend(list);
    }
}

fn is_violation(var: &str, reads: &BTreeSet<String>, prefixes: &[String]) -> bool {
    reads.contains(var) || prefixes.iter().any(|p| var.starts_with(p.as_str()))
}

/// `crates/` 下每个 crate 的 `.rs`，`(crate 名, 文件表)`。
///
/// 跳过 `examples/` / `benches/` / `target/` / `node_modules/` / `build.rs`：
/// 前三类是**独立进程**（各自一个 binary，环境不共享），`build.rs` 是编译期。
fn crate_files() -> Vec<(String, Vec<PathBuf>)> {
    let crates_dir = repo_root().join("crates");
    let entries = std::fs::read_dir(&crates_dir).unwrap_or_else(|e| {
        panic!(
            "read_dir({}) 失败：{e}\nCARGO_MANIFEST_DIR={}\ncwd={:?}",
            crates_dir.display(),
            env!("CARGO_MANIFEST_DIR"),
            std::env::current_dir().ok()
        )
    });

    let mut out: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for e in entries {
        let e = e.unwrap_or_else(|err| panic!("遍历 {} 时出错：{err}", crates_dir.display()));
        if !e.path().is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let mut all = Vec::new();
        collect_rs(&e.path(), &mut all);

        let mut files: Vec<PathBuf> = all
            .into_iter()
            .filter(|p| {
                let s = p.to_string_lossy().replace('\\', "/");
                !s.contains("/examples/")
                    && !s.contains("/benches/")
                    && !s.contains("/target/")
                    && !s.contains("/node_modules/")
                    && p.file_name().is_some_and(|n| n != "build.rs")
            })
            .collect();
        files.sort();
        out.push((name, files));
    }
    out.sort();
    out
}

fn read_file(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()))
}

// ============================================================================
// 扫描
// ============================================================================

#[derive(Debug, Default)]
struct Report {
    /// `(crate, 扫到的文件数)`。
    per_crate: Vec<(String, usize)>,
    /// 违规：`(crate, file:line, 变量名, 原文)`。
    violations: Vec<(String, String, String, String)>,
    /// 判不出变量名的写入点：`(crate, file:line, 原文)`。
    unjudged: Vec<(String, String, String)>,
    /// 遍历读登记出问题：`(crate, file:line, 说明)`。
    ///
    /// 三类：新遍历点没登记 / 登记的 `const` 取不到 / 登记的遍历点已经不存在。
    /// 第四类（2026-11-26）：把 `env` 的读写名字弄进了作用域 —— 别名、花括号 import、
    /// glob。调用点于是不带 `::` 或原名，[`traversal_sites`] / [`reads_in`] /
    /// [`writes_in`] 三处都看不见（判据在 [`env_import_hazards`]）。
    traversal_problems: Vec<(String, String, String)>,
}

fn scan() -> Report {
    scan_with(false)
}

/// 同 [`scan_with`]，但**不看白名单**。
///
/// ⚠️ 2026-11-26（review #1038）：这里原来是一份 `scan()` 的**手抄副本**，
/// 两边只差一个 `!exempted(..)` 判断。同一份逻辑写两份必然漂 —— 而且它已经漂了：
/// 副本里 `if let Some(var) = w.var` 把「未判定」写入点直接丢了（`unjudged` 恒空）。
/// 更危险的是：以后改 `scan()`（比如加上「遍历读」口径）忘了同步这里，
/// [`白名单每一项都还活着而且写了理由`] 就会拿一个**过期的模型**去验证白名单。
/// ⇒ 合并成一个函数，用参数开关。
fn scan_with(ignore_exempt: bool) -> Report {
    let mut report = Report::default();
    // 已经碰到过的**已登记**遍历点（用于「登记了但现在没了」的反向检）。
    let mut seen_registered: BTreeSet<&'static str> = BTreeSet::new();

    // ⚠️ 2026-11-26：读点为什么是**全局**而不是本 crate。
    //
    // 被保护的东西是**进程环境**，它是进程级的；而依赖关系让它跨过 crate 边界：
    // `legion-ides` 的测试 binary 里跑的就是 `legion-core` 的代码 —— 那边测试写的
    // `TZ`，会直接生效在 `legion-core/src/sensing.rs` 的 `env::var("TZ")` 上。
    //
    // 原来每个 crate 只跟自己比交集，于是这种写入**整份看不见**。现场验过：
    // 往 `crates/legion-ides/tests/hud_language.rs` 塞 `set_var("TZ", ..)`，
    // 闸门 16 passed / 0 failed 全绿；同一个 `set_var` 写进 `legion-core/tests/`
    // 就立刻红 —— 差别只在 crate 边界。
    //
    // 取**并集**而不是算依赖闭包，是故意的：并集是安全侧上近似（可能多报、绝不
    // 漏报），而手写依赖表 / 半吊子 Cargo.toml 解析器都会**静默失准**，那种失准
    // 和「全仓合规」长得一模一样。代价是可能多报一个「依赖不到它」的读点 —— 那时
    // 改法是给它换名字或进 `EXEMPT`，不会变成假绿。
    //
    // 2026-11-26 量过：全仓测试区写到的 10 个变量里，**0 个**是跨 crate 才有人读的，
    // 所以这个改动不改变今天的判定结果，只堵住以后的路。
    let mut global_reads: BTreeSet<String> = BTreeSet::new();
    // ⚠️ 遍历读的前缀**按登记的 `pollutes` 分两组**（2026-11-26 er 的 review ③）。
    //
    // 原来写的是「前缀**一律**只算本 crate」，结论对（今天 dgc 那 2 条确实不该红）但
    // **理由是错的**：我当时写的是「那两条属于『改它本身就是被测行为』⇒ 只能进
    // `EXEMPT`」。er 拿 A/B 实测否掉了这个理由 —— 只要有人加回**字面**
    // `std::env::var("IDES_BASE_URL")`，那两行立刻自己变红（报 3 条）；它们今天绿是
    // 「今天没人读」，不是「安全」。加 `EXEMPT` 会把「将来有人加回读点」这个信号
    // **永久关掉**，所以**不加豁免**（er 反对得对，白名单归他，但这条根本不该进白名单）。
    //
    // 真正的原因在读取方：`spawn.rs:411-421` 的循环体只有 `cmd.env_remove(&k)` ——
    // 改的是**子进程**的 `Command` 环境表，当前进程一个字没动。谁来写 `IDES_*`，
    // 探测 shell 都拿不到它们，结果不变 ⇒ 那个前缀不需要跨 crate 生效。
    //
    // 而「前缀一律只算本 crate」这个口径会让下一个人栽：将来有人在 core 加一个
    // **真写进程环境**的遍历读，按旧口径它的前缀仍然只算 core，于是 ides 那个进程里
    // 的写入整份漏掉 —— 而它绿的形态和「全仓合规」一模一样。
    // ⇒ 把「为什么只在本 crate」变成**每条登记自己的声明**（`pollutes: false`），
    //    `pollutes: true` 的前缀进全局集。
    let mut global_prefixes: Vec<String> = Vec::new();

    // 每个 crate 的扫描中间结果，留给第二遍查写入。
    // **前缀按 crate 带着走**（只有 `pollutes: false` 的那部分，见上面那段）。
    struct Pending {
        name: String,
        files: Vec<(String, String)>,
        prefixes: Vec<String>,
    }
    let mut pending: Vec<Pending> = Vec::new();

    for (crate_name, files) in crate_files() {
        report.per_crate.push((crate_name.clone(), files.len()));

        // 第一遍：本 crate 的**全部**读点（生产 + 测试都算 —— 同一个 binary）。
        let mut parsed = Vec::with_capacity(files.len());
        let mut reads: BTreeSet<String> = BTreeSet::new();
        // 本 crate 里的遍历读点：`(file, line)`。
        let mut traversal: Vec<(String, usize)> = Vec::new();
        for path in &files {
            let rel_path = rel(path);
            if rel_path == self_rel_path() {
                continue;
            }
            let masked = strip_comments(&read_file(path));
            for (_, var) in reads_in(&masked) {
                if let Some(v) = var {
                    reads.insert(v);
                }
            }
            for line in traversal_sites(&masked) {
                traversal.push((rel_path.clone(), line));
            }
            // 别名 / glob import：调用点在后面写作 `vars()` / `var("X")`，光看调用点
            // 抓不到 ⇒ 在这里拦。
            for (line, why) in env_import_hazards(&masked) {
                report.traversal_problems.push((
                    crate_name.clone(),
                    format!("{rel_path}:{line}"),
                    why.to_string(),
                ));
            }
            parsed.push((rel_path, masked));
        }

        // 第一遍半：遍历读**逐点登记**。前缀从代码里的 `const` 现算，不抄值。
        //
        // 没登记的遍历点、或登记的 `const` 取不到 ⇒ 进 `traversal_problems`（
        // 由 [`遍历读必须逐点登记`] 报红）。**不静默忽略**：看不见的读点
        // 比「没有读点」危险得多。
        let mut prefixes: Vec<String> = Vec::new();
        for (file, line) in &traversal {
            let Some(entry) = TRAVERSAL_READS.iter().find(|t| t.file == file.as_str()) else {
                report.traversal_problems.push((
                    crate_name.clone(),
                    format!("{file}:{line}"),
                    "本 crate 有 `env::vars()` / `vars_os()` 遍历读，但没在 `TRAVERSAL_READS`\
                     里登记 —— 闸门看不见它到底能读到哪些变量"
                        .to_string(),
                ));
                continue;
            };
            seen_registered.insert(entry.file);

            // 同一个文件多处遍历读只报一次。
            if prefixes
                .iter()
                .any(|p| p == &format!("#{}#{}", entry.file, entry.prefix_const))
                || global_prefixes
                    .iter()
                    .any(|p| p == &format!("#{}#{}", entry.file, entry.prefix_const))
            {
                continue;
            }
            let resolved = parsed
                .iter()
                .find(|(f, _)| f == file)
                .and_then(|(_, m)| str_slice_const(m, entry.prefix_const));
            match resolved {
                Some(list) if !list.is_empty() => {
                    // 打一个哨兵（ `#file#const`）防止重复扩展同一份前缀。
                    let sentinel = format!("#{}#{}", entry.file, entry.prefix_const);
                    // pollutes ⇒ 前缀进**全局**集（别的 crate 里写这些前缀就是污染）；
                    // 不 pollutes ⇒ 只进本 crate 集。
                    route_traversal_prefixes(
                        entry.pollutes,
                        sentinel,
                        list,
                        &mut global_prefixes,
                        &mut prefixes,
                    );
                }
                _ => report.traversal_problems.push((
                    crate_name.clone(),
                    format!("{file}:{line}"),
                    format!(
                        "登记里说前缀取 `{}`，但在 `{file}` 里取不到它（改名 / 删了 / 挪走了）\
                         —— 这条登记已经和代码漂开了，闸门不知道该把哪些写入算违规",
                        entry.prefix_const
                    ),
                )),
            }
        }
        // 哨兵去掉：`is_violation` 只该看真前缀（哨兵以 `#` 开头，匹配不上任何
        // 合法环境变量名，但留着会让报错信息变脏）。
        prefixes.retain(|p| !p.starts_with('#'));

        // 第一遍收尾：本 crate 的读点并进全局集合；**前缀只有 `pollutes: true`
        // 的进全局集**（见上面那段）。
        global_reads.append(&mut reads);
        pending.push(Pending {
            name: crate_name,
            files: parsed,
            prefixes,
        });
    }

    // 全局前缀的哨兵也去掉（同上）。要等第一遍全跑完才能用：前缀是跨 crate 生效的，
    // 扫到早期 crate 时还没见过后期 crate 登记的 `pollutes: true` 条目。
    global_prefixes.retain(|p| !p.starts_with('#'));

    // 第二遍：**所有** crate 的测试区写入点，统一用全局读点判。名字解析不出来就进
    // 「未判定」，不静默忽略。
    for Pending {
        name: crate_name,
        files: parsed,
        prefixes,
        ..
    } in pending
    {
        //
        // 本 crate 的判定前缀 = 全局（`pollutes: true` 那些）+ 本 crate（`pollutes: false`
        // 那些）。放在第二遍里合，因为全局集要等第一遍跑完。
        let mut pfx: Vec<String> = global_prefixes.clone();
        pfx.extend(prefixes.iter().cloned());
        //
        // 例外：集成测试文件 = **独立进程**，只要里面只有一个测试项就天然串行，
        // 谁也污染不到 —— 那正是 `spawn_path_e2e.rs` 2026-11-05 学到的做法
        // （它文件头写着「拆成三个测试 ⇒ 8 次跑 2 次红 ⇒ 合成一个」）。
        //
        // ⇒ 闸门把那条教训变成**可执行的东西**：再给它加第二个测试，
        // 这里立刻红，不用等 CI 偶发。
        //
        // ⚠️ 前提是**独立进程**，所以必须是 crate root —— `tests/common/mod.rs`
        // 看着也像「单测试文件」，实际被 21 个 binary `mod` 进去并行跑。
        for (rel_path, masked) in &parsed {
            if exempt_as_single_test(rel_path, masked) {
                continue;
            }
            for w in writes_in(rel_path, masked) {
                let Some(var) = w.var else {
                    report.unjudged.push((
                        crate_name.clone(),
                        format!("{}:{}", w.file, w.line),
                        w.raw,
                    ));
                    continue;
                };
                if is_violation(&var, &global_reads, &pfx)
                    && (ignore_exempt || !exempted(&w.file, &var))
                {
                    report.violations.push((
                        crate_name.clone(),
                        format!("{}:{}", w.file, w.line),
                        var,
                        w.raw,
                    ));
                }
            }
        }
    }

    // 全局：登记的遍历点必须**还在**。少一个说明代码改了，这条登记该重写而不是留着。
    for t in TRAVERSAL_READS {
        if !seen_registered.contains(t.file) {
            report.traversal_problems.push((
                "<全仓>".to_string(),
                t.file.to_string(),
                "`TRAVERSAL_READS` 里登记了这个遍历点，但现在那里**没有** `env::vars()` /\
                 `vars_os()`（或者文件不在了）—— 删掉这条登记，它已经在遮东西了"
                    .to_string(),
            ));
        }
    }

    report
}

fn exempted(file: &str, var: &str) -> bool {
    EXEMPT.iter().any(|(f, v, _)| *f == file && *v == var)
}

// ============================================================================
// 闸门
// ============================================================================

/// ⭐ **测试代码不许改一个「有读者」的进程环境变量。**
///
/// 它红了怎么改（按代价从低到高）：
///
/// 1. **把写方删掉** —— 绝大多数测试写 env 是为了「造一个场景」，而那个场景
///    往往可以直接传参（#1015 的 `resolve_path_with_inherited` 就是这么来的）。
/// 2. **换成一个没人读的变量名** —— 只在测试内部造数据时够用（`LEGION_TEST_*` 这类）。
/// 3. **进 `EXEMPT` 并写清理由** —— 只有当「改动它」本身就是被测行为时才配得上。
///    进白名单的代价是它对**所有**读者永久敞开，慎用。
#[test]
fn 测试不许改一个生产代码会读的环境变量() {
    let r = scan();

    assert!(
        r.violations.is_empty(),
        "有 {} 处测试代码改了「本 crate 里有人读」的环境变量：\n{}\n\n\
         进程环境是全局的，同 binary 里并行跑的测试会互相踩（#1015：\n\
         `registry_tests` 起 `sh` 拿到 NotFound）。\n\
         改法见本测试的文档注释（优先「别写」，其次「换个没人读的名字」）。",
        r.violations.len(),
        r.violations
            .iter()
            .map(|(c, at, var, raw)| format!("  · [{c}] {at} 改 `{var}`\n      {raw}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// ⭐ **每个 crate 都必须被扫到**，而且每个 crate 至少扫到 [`CRATE_FLOORS`] 那么多文件。
///
/// 没有这一条，「扫描器一个文件都没读到」和「全仓都合规」长得一模一样
/// （#804 / #801 的形状：0 == 0 不能报绿）。
#[test]
fn 每个crate都必须被扫到() {
    let r = scan();
    let dirs = crate_files();
    assert!(
        dirs.len() >= 4,
        "只找到 {} 个 crate（{:?}）—— 仓库结构变了，或者 `crates/` 读不到",
        dirs.len(),
        dirs.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );

    let got: BTreeMap<&str, usize> = r.per_crate.iter().map(|(n, c)| (n.as_str(), *c)).collect();

    for (name, _) in &dirs {
        let n = *got
            .get(name.as_str())
            .unwrap_or_else(|| panic!("crate `{name}` 一个文件都没扫到"));
        assert!(n > 0, "crate `{name}` 扫到 0 个 .rs");
    }

    for (name, floor) in CRATE_FLOORS {
        let n = *got
            .get(name)
            .unwrap_or_else(|| panic!("`CRATE_FLOORS` 里列了 `{name}`，但没扫到这个 crate"));
        assert!(
            n >= *floor,
            "crate `{name}` 只扫到 {n} 个 .rs（下限 {floor}）—— 有整块目录漏读了。\n\
             实际扫到的：{got:?}"
        );
    }
}

/// ⭐ **判不出变量名的写入点必须为 0。**
///
/// 这不是「苛刻」，是「不许用动态名字绕过闸门」：`set_var(&format!("{k}"), v)`
/// 这种写法扫不出名字，闸门就会静默放过它 —— 那正是「扫 0 个文件的闸门」的变体。
/// 真需要动态名字时，把它写成字面量或同文件 `const`，或者进白名单并说明理由。
#[test]
fn 扫描器必须能判定绝大多数写入点() {
    let r = scan();
    assert!(
        r.unjudged.is_empty(),
        "有 {} 处写入点的变量名扫不出来（既不是字面量，也不是同文件 `const`）：\n{}",
        r.unjudged.len(),
        r.unjudged
            .iter()
            .map(|(c, at, raw)| format!("  · [{c}] {at}\n      {raw}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// 白名单每一项都必须（①）写了理由（②）此刻真的还在违规清单里。
///
/// 少了 ②，清理代码时忘了删白名单条目，就会留下一条**永久豁免**，
/// 下一次真违规从这里溜过去。
#[test]
fn 白名单每一项都还活着而且写了理由() {
    assert!(
        EXEMPT
            .iter()
            .all(|(f, v, why)| !f.is_empty() && !v.is_empty() && why.trim().len() >= 10),
        "白名单每项都要有文件、变量名，和一句说得清的理由（≥10 字）：{EXEMPT:?}"
    );

    let r = scan();
    // 这里要的是「不看白名单」的原始违规集，否则白名单条目天然被过滤掉了。
    let raw = scan_ignoring_exempt();
    for (file, var, _) in EXEMPT {
        assert!(
            raw.violations
                .iter()
                .any(|(_, at, v, _)| at.starts_with(&format!("{file}:")) && v == var),
            "白名单里的 `{file}` / `{var}` 现在**不违规**了 —— 要么代码已经改对了、\
             要么扫描口径变了。无论哪种，这行豁免都该删掉（否则它会遮住下一次真违规）。\n\
             当前原始违规：{:#?}",
            raw.violations
        );
    }
    // 提醒：白名单不该同时用来「凑数」—— 数量涨得比被测代码快就说明大家在绕过闸门。
    let _ = r;
}

/// 同 [`scan`]，但**不看白名单**（白名单自检要用原始违规集）。
fn scan_ignoring_exempt() -> Report {
    scan_with(true)
}

// ============================================================================
// 扫描器自检（fixture 不是「例子」，是判据的一部分）
// ============================================================================

/// 违规样本：测试区里改了 `PATH`，而 `PATH` 有人读。
const FIXTURE_VIOLATION: &str = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::env::set_var("PATH", "/tmp/x");
    }
}

fn read_path() -> String {
    std::env::var("PATH").unwrap_or_default()
}
"#;

/// 生产区写入的样本：**不在**测试区，不该被算进违规。
const FIXTURE_PROD_WRITE: &str = r#"
pub fn ensure() {
    std::env::set_var("PATH", "/tmp/x");
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        assert_eq!(super::read_path_len() >= 0, true);
    }
}

fn read_path() -> String {
    std::env::var("PATH").unwrap_or_default()
}
"#;

/// 干净样本：改的变量没人读。
const FIXTURE_CLEAN: &str = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::env::set_var("LEGION_TEST_ONLY_NOBODY_READS", "1");
    }
}

fn read_path() -> String {
    std::env::var("PATH").unwrap_or_default()
}
"#;

/// 只在**注释**里写了 `set_var("PATH")`：剥注释之后应当什么都不剩。
const FIXTURE_COMMENT_ONLY: &str = r#"
// 以前这里是 std::env::set_var("PATH", "/usr/bin:/bin") —— 删了（#1015）
/// 文档里也提一句 `set_var("PATH", …)`，不该被当成代码
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        assert!(true);
    }
}

fn read_path() -> String {
    std::env::var("PATH").unwrap_or_default()
}
"#;

/// 同一份源码跑一遍「写 ∩ 读」，只返回**测试区**里的交集。
fn fixture_violations(src: &str) -> Vec<String> {
    let masked = strip_comments(src);
    let mut reads = BTreeSet::new();
    for (_, var) in reads_in(&masked) {
        if let Some(v) = var {
            reads.insert(v);
        }
    }
    writes_in("crates/x/tests/fixture.rs", &masked)
        .into_iter()
        .filter_map(|w| w.var.filter(|v| reads.contains(v)))
        .collect()
}

#[test]
fn 扫描器能抓到违规样本() {
    let got = fixture_violations(FIXTURE_VIOLATION);
    assert_eq!(
        got,
        vec!["PATH".to_string()],
        "测试区里 `set_var(\"PATH\")` 而有人读 PATH，扫描器必须报出来。实际：{got:?}"
    );
}

#[test]
fn 扫描器不会冤枉干净的样本() {
    let got = fixture_violations(FIXTURE_CLEAN);
    assert!(got.is_empty(), "改的是没人读的变量，不该报。实际：{got:?}");
}

#[test]
fn 注释里的写入不算违规() {
    let got = fixture_violations(FIXTURE_COMMENT_ONLY);
    assert!(
        got.is_empty(),
        "`FIXTURE_COMMENT_ONLY` 里的 `set_var` 全在注释里，剥完应当什么都不剩。实际：{got:?}"
    );
}

/// 生产区的写入不算违规（`ensure_path()` 是唯一一处、且它写的是**修好的** PATH）。
///
/// ⚠️ 这条断言是「界线划在哪里」的可执行版本：一旦有人把测试区判定改宽
/// （比如把 `cfg(test` 匹配写成 `test`），`ensure_path` 的 `set_var("PATH")` 就会
/// 立刻把整个仓库打成红的 —— 那说明界线错了，而不是代码错了。
#[test]
fn 生产区的写入不算违规() {
    let masked = strip_comments(FIXTURE_PROD_WRITE);
    let writes = writes_in("crates/x/src/spawn.rs", &masked);
    assert!(
        writes.is_empty(),
        "生产区（`#[cfg(test)]` 之前）的 `set_var` 不该被算，实际抓到 {:?}",
        writes.iter().map(|w| &w.raw).collect::<Vec<_>>()
    );

    // 反过来：同一份源码，如果它是在 `tests/` 下，**整份都是测试区** ⇒ 会抓到。
    let as_test_file = writes_in("crates/x/tests/spawn.rs", &masked);
    assert_eq!(
        as_test_file.len(),
        1,
        "集成测试文件里整份都是测试区，应当抓到那 1 处"
    );
}

/// 同文件 `const` 形式的变量名要能解开（`remove_var(BASE_URL_ENV)`）。
#[test]
fn 同文件常量形式的变量名能解开() {
    let src = r#"
const BASE_URL_ENV: &str = "DGC_BASE_URL";

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::env::remove_var(BASE_URL_ENV);
    }
}

fn read_it() -> Option<String> {
    std::env::var("DGC_BASE_URL").ok()
}
"#;
    let got = fixture_violations(src);
    assert_eq!(
        got,
        vec!["DGC_BASE_URL".to_string()],
        "`remove_var(BASE_URL_ENV)` 必须解成 `DGC_BASE_URL` 才算抓得到。实际：{got:?}"
    );
}

/// 判不出变量名时，`var` 必须是 `None`（交给 [`扫描器必须能判定绝大多数写入点`] 去红），
/// 而不是被当成「没违规」。
#[test]
fn 动态变量名不会被当成没违规() {
    let src = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let k = String::from("PATH");
        std::env::set_var(&k, "/tmp/x");
    }
}
"#;
    let masked = strip_comments(src);
    let writes = writes_in("crates/x/tests/fixture.rs", &masked);
    assert_eq!(writes.len(), 1, "应当抓到 1 处写入");
    assert!(
        writes[0].var.is_none(),
        "动态名字解析不出来，必须标成 None，实际 {:?}（否则闸门会静默放过它）",
        writes[0].var
    );
}

/// **跨行调用不许变成「看不见」**（review #1038 现场：原来 11 条测试全绿）。
fn writes_multiline() -> Vec<Write> {
    let src = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::env::set_var(
            "PATH",
            "/tmp/x",
        );
    }
}
"#;
    writes_in("crates/x/tests/fixture.rs", &strip_comments(src))
}

#[test]
fn 跨行调用必须进未判定而不是消失() {
    let w = writes_multiline();
    assert_eq!(
        w.len(),
        1,
        "跨行写的 set_var 必须仍然产出一个写入点（否则它连「未判定」都躲过了），实际抓到 {} 处",
        w.len()
    );
    assert!(
        w[0].var.is_none(),
        "跨行写法的变量名在本行内判不出来，必须标 None（交给「未判定必须为 0」去红）"
    );
}

/// **`#[tokio::test]` 也算测试项** —— 否则 `tests/*.rs` 的「单测试 ⇒ 天然串行」放行
/// 就会放掉一个 61 条并发测试的文件（review #1038 实测）。
#[test]
fn 非字面test注解也要计入测试项数量() {
    let src = r#"
#[tokio::test]
async fn a() {}

#[tokio::test]
async fn b() {}

#[rstest]
fn c() {}

#[test]
fn d() {}
"#;
    let masked = strip_comments(src);
    assert_eq!(
        test_count(&masked),
        4,
        "`#[tokio::test]` / `#[rstest]` 都要计数（原来只数 `#[test]` ⇒ 得 1）"
    );
    assert!(
        test_count(&masked) > 1,
        "这个文件有 4 个测试，绝不能被当成「单测试 ⇒ 天然串行」而整份跳过"
    );
}

/// ⭐ **遍历读必须逐点登记**（review #1038 的 ②）。
///
/// 遍历读（`env::vars()`）一次拿到全部变量，闸门没法从里面得到名字。三种情况都要红：
/// 新遍历点没登记 / 登记的 `const` 取不到 / 登记的遍历点已经不存在。
///
/// 为什么不能「只做点名读就够了」：`set_var("MISE_DATA_DIR", …)` 没人 `env::var` 读它，
/// 但生产代码的 `for (k, _) in std::env::vars()` 明明看得见 —— 那正是「闸门静默失明」。
#[test]
fn 遍历读必须逐点登记() {
    for t in TRAVERSAL_READS {
        assert!(
            t.why.trim().len() >= 10,
            "`TRAVERSAL_READS` 每条登记都要写清「它看得见什么、看不见什么」，`{}` 没写",
            t.file
        );
    }

    let r = scan();
    assert!(
        r.traversal_problems.is_empty(),
        "遍历读登记有问题（{} 条）：\n{}",
        r.traversal_problems.len(),
        r.traversal_problems
            .iter()
            .map(|(c, at, why)| format!("  · [{c}] {at}\n      {why}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// 把 `env` 的读写名字弄进作用域（别名 / 花括号 / glob）必须被拦。
///
/// 为什么：闸门的三处识别都是**行内字面子串**判据，依赖调用点带 `::` 或带原名。
/// 所以把名字先弄进作用域就能让对应调用点静默蒸发：
///
/// - `use std::env::vars;` → `vars()`：遍历读消失（我在 review #1041 补的）
/// - `use std::env::var as read_env;` → `read_env("X")`：被点名读消失（er 的 ②B）
/// - `use std::env::*;` → `vars()` / `var("X")` / `set_var(..)`：三处**同时**消失
///   （er review #1048 实测：旧判据要行里有 `vars` 子串，glob 行只有 `env::*`
///   ⇒ 17 全绿。这是**改东西**而不是加东西才看得见的那类洞。）
///
/// 六个方向都验：别名 / glob / 读名字 import（带不带 `as`）/ 花括号 / 写入起别名要抓到；
/// 同时正常写法、`use std::env::set_var;`（不起别名）、注释里写别名都不许误报。
#[test]
fn env_读写名字不许弄进作用域() {
    let h = |s: &str| env_import_hazards(&strip_comments(s)).len();

    // ① 遍历读别名要被抓到，而且同一行里调用点确实看不见（自证这条闸门为何必须存在）。
    let aliased = strip_comments("fn a() { use std::env::vars; let n = vars().count(); }");
    assert_eq!(env_import_hazards(&aliased).len(), 1, "起别名没被抓到");
    assert_eq!(
        traversal_sites(&aliased).len(),
        0,
        "起别名之后遍历点仍被抓到 —— 那这条闸门就不需要了，样本也不对"
    );

    // ② 正常写法不能被误报（否则大家会去加 #[allow]，闸门就废了）。
    assert_eq!(
        h("fn a() { let n = std::env::vars().count(); }"),
        0,
        "正常写法被误报"
    );
    // `use std::env;` 之后写 `env::var(..)` 是**带** `::` 的，不靠 import 蒸发。
    assert_eq!(
        h("use std::env;\nfn a() { let n = env::var(\"X\"); }"),
        0,
        "`use std::env` 被误报"
    );
    // 写入直接 import（不起别名）：`set_var(` 子串照样命中，报红只会逼大家加 allow。
    assert_eq!(
        h("use std::env::set_var;\nfn t() { set_var(\"X\", \"1\"); }"),
        0,
        "不写别名的 set_var import 被误报"
    );

    // ③ 花括号形式同样算（`{vars, vars_os}` 两个名字都进来了）。
    assert_eq!(h("use std::env::{vars, vars_os};"), 1, "花括号形式没被抓到");

    // ④ 点名读 import（带不带 `as` 都算）—— er 的 ②B。
    assert_eq!(
        h("use std::env::var as read_env;"),
        1,
        "读名字起别名没被抓到"
    );
    assert_eq!(h("use std::env::var;"), 1, "读名字直接 import 没被抓到");
    // 名字边界：`variants` 不能被当成 `var`（子串匹配会，token 匹配不会）。
    assert_eq!(
        h("use crate::std::env::variants;"),
        0,
        "`variants` 被当成了 `var`"
    );

    // ⑤ glob —— er 的 ④（17 全绿那个洞）。
    assert_eq!(h("use std::env::*;"), 1, "glob import 没被抓到");
    assert_eq!(h("use ::std::env::*;"), 1, "`::std::env::*` 没被抓到");

    // ⑥ 写入起别名（`sv(..)` 里没有 `set_var` 子串 ⇒ 写入点蒸发）。
    assert_eq!(
        h("use std::env::set_var as sv;"),
        1,
        "set_var 起别名没被抓到"
    );

    // ⑦ 注释里写别名不能被当成代码（剥注释之后应当什么都不剩）。
    assert_eq!(
        h("// use std::env::vars;\nfn a() {}"),
        0,
        "注释里的别名被当成代码"
    );

    // ⑨ `::` 两侧留空白 —— 排版不是语义。
    //    这一族 er 在 review #1048 报了 import 侧，我把**调用点侧**也拓出来了：
    //    `std :: env :: var("TZ")` 让点名读消失、`std :: env :: vars()` 让遍历读消失。
    //    注意写入点没这个洞：`set_var` 是裸名字，`calls(line, "set_var")` 照样命中
    //    （我一开始把探针写成“它也该消失”，实测发现是我探针错了）。
    let masked = strip_comments(
        "fn a() {\n    let _ = std :: env :: var(\"TZ\");\n    let _ = std :: env :: vars();\n    std :: env :: set_var(\"P\", \"1\");\n}",
    );
    assert_eq!(reads_in(&masked).len(), 1, "`std :: env :: var` 没被抓到");
    assert_eq!(
        traversal_sites(&masked).len(),
        1,
        "`std :: env :: vars` 没被抓到"
    );
    assert_eq!(
        writes_in("crates/x/tests/a.rs", &masked).len(),
        1,
        "写入点本来就靠裸名命中，不该消失"
    );

    // ⑧ 路径换个写法不能把闸门绕开 —— `std::{env::var}` / `super::env::var` 这类。
    //    这五个不在 er 的 14 形态表里：他要求「`env` 作为独立路径段」，我原来要求 `std::env` 紧邻
    //    —— 两种写法讲同一件事，但只有后者会漏掉嵌套花括号。实测：旧判据在这五个里漏 4 个。
    for (src, expect) in [
        ("use std::{env::var};", 1),
        ("use std::{env::*};", 1),
        ("use std::{env::{self, var}};", 1),
        ("use super::env::var;", 1),
        ("use crate::env::*;", 1),
        ("use std::{env};", 0),
        ("use std::env as e;", 0),
    ] {
        assert_eq!(h(src), expect, "形态表不符：{src}");
    }
}

/// **形态表**：哪些 import 写法会让调用点从三处识别里蒸发。
///
/// 期望值不是「我实现的输出」，是 **Rust 名字解析规则**：
/// `use std::env;` 引入模块名（调用必须写 `env::`，闸门看得见）；
/// `use std::env::var;` 引入函数名本身（调用写 `var(…)`，闸门看不见）。
/// 其余各行由这条规则推出。所以这条测试**不是自证**，是对着语言规则校的。
///
/// 表的来源：er 在 review #1048 给的 14 形态（他填的期望值）+ 我补的嵌套花括号 / 前缀路径五个。
/// 两组期望值**都是人填的** ⇒ 它只证明「实现 == 我们共同的理解」；独立锚点只有语言规则。
#[test]
fn 别名_import_的形态表() {
    let cases: [(&str, usize); 24] = [
        // —— er 的 14 形态（review #1048）——
        ("use std::env;", 0),
        ("use std::env ;", 0),
        ("    use std::env;", 0),
        ("use std::env::var;", 1),
        ("use std::env::var as r;", 1),
        ("use std::env::vars;", 1),
        ("use std::env::{vars, vars_os};", 1),
        ("use std::env::{self, var_os};", 1),
        ("use std::env::*;", 1),
        ("use std::env::VarKind;", 0),
        ("use std::env::var_os;", 1),
        (r#"let x = std::env::var("A");"#, 0),
        ("use std::process::Command;", 0),
        ("use std::env; // 以后可能…", 0),
        // —— er 在 review #1048 后续实测的两形态（跨行 / 空格）——
        ("use std::env::{\n    set_var as sv,\n};", 1),
        ("use std :: env :: set_var as sv;", 1),
        ("use std::env::{\n    vars,\n};", 1),
        ("use std::env::{\n    self,\n};", 0), // 只引模块名，不许误报
        ("use ::std::env::*;", 1),             // 前侧空白不能被折掉（折了 `use ` 就没了）
        // —— 我补的五形态（嵌套花括号 / 前绕路径）——
        ("use std::{env::var};", 1),
        ("use std::{env::*};", 1),
        ("use std::{env::{self, var}};", 1),
        ("use super::env::var;", 1),
        ("use crate::env::*;", 1),
    ];
    let mut wrong = Vec::new();
    for (src, expect) in cases {
        let got = env_import_hazards(&strip_comments(src)).len();
        if got != expect {
            wrong.push(format!("{src}  期望 {expect} 实得 {got}"));
        }
    }
    assert!(wrong.is_empty(), "形态表不符：{wrong:#?}");
}

/// `pollutes` 字段的**常驻样本**：true 进全局集、false 只进本 crate 集。
///
/// 为什么单列一条：这个字段决定「别的 crate 里写这些前缀算不算污染」。
/// 它一旦变成死代码（永远走 false 分支），`spawn.rs` 那条今天是对的、
/// 将来有人加一条真写回本进程的遍历读时就会**静默漏掉**，
/// 而漏掉的形态和「全仓合规」一模一样。手工实验（review #1048 的 Y1）不算常驻证据。
#[test]
fn pollutes_决定前缀进哪个集() {
    let list = vec!["MISE_".to_string(), "IDES_".to_string()];
    let sentinel = "#spawn.rs#HOST_INJECTED_ENV_PREFIXES".to_string();

    // ① pollutes: true ⇒ 进全局集，本 crate 集里不该有（否则两个 crate 都会重复算）。
    let (mut g, mut l) = (Vec::new(), Vec::new());
    route_traversal_prefixes(true, sentinel.clone(), list.clone(), &mut g, &mut l);
    assert_eq!(
        g,
        vec![sentinel.clone(), "MISE_".to_string(), "IDES_".to_string()]
    );
    assert!(l.is_empty(), "pollutes: true 的前缀不该同时进本 crate 集");

    // ② pollutes: false ⇒ 只进本 crate 集。
    let (mut g2, mut l2) = (Vec::new(), Vec::new());
    route_traversal_prefixes(false, sentinel.clone(), list.clone(), &mut g2, &mut l2);
    assert!(g2.is_empty(), "pollutes: false 的前缀不该进全局集");
    assert_eq!(l2, vec![sentinel, "MISE_".to_string(), "IDES_".to_string()]);

    // ③ 两个集加起来必须恰好是「一份哨兵 + 一份前缀」—— 不多不少。
    //    （这条防的是「改坏」：把 push 改成 extend 两次、或漏掉哨兵，前两条都可能还绿。）
    assert_eq!(g2.len() + l2.len(), 3, "分流的条目数不对");
}

/// 判据的**可执行样本**：前缀命中的写入要算违规，不命中的不算。
///
/// 这条不调用 [`scan`]（那扫的是真仓库），而是直接用同一份 [`is_violation`] ——
/// 判定只有一处实现，样本才不会验到一个「已经漂开的影子判据」。
#[test]
fn 遍历读登记的前缀能兜住写入() {
    let src = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::env::set_var("MISE_DATA_DIR", "/injected");
        std::env::set_var("LEGION_TEST_ONLY_NOBODY_READS", "1");
    }
}

pub fn probe() {
    for (k, _) in std::env::vars() {
        if is_host_injected_env(&k) {}
    }
}
"#;
    let masked = strip_comments(src);

    // 装置自检：这份样本里确实有 1 个遍历点、2 个写入点。
    assert_eq!(
        traversal_sites(&masked).len(),
        1,
        "样本里应当只有 1 个遍历读"
    );
    let writes = writes_in("crates/x/tests/fixture.rs", &masked);
    assert_eq!(writes.len(), 2, "样本里应当有 2 个写入点");

    let reads: BTreeSet<String> = BTreeSet::new(); // 没有任何点名读
    let prefixes = vec!["MISE_".to_string(), "IDES_".to_string()];

    let hit: Vec<_> = writes
        .iter()
        .filter_map(|w| w.var.as_deref())
        .filter(|v| is_violation(v, &reads, &prefixes))
        .collect();
    assert_eq!(
        hit,
        vec!["MISE_DATA_DIR"],
        "只有前缀命中的那个该算违规（`LEGION_TEST_*` 没人读、也不在前缀里）"
    );

    // 负向：前缀为空时，这处写入就**看不见**了 —— 这就是 ② 原来的形态。
    let none: Vec<_> = writes
        .iter()
        .filter_map(|w| w.var.as_deref())
        .filter(|v| is_violation(v, &reads, &[]))
        .collect();
    assert!(
        none.is_empty(),
        "对照组：不给前缀时应当一处都抓不到（说明上面的命中确实来自前缀那一条），实际：{none:?}"
    );
}

/// `str_slice_const` 要能把前缀**现算**出来，而不是靠人抄。
#[test]
fn 前缀从代码里的常量现算() {
    let src = r#"
const HOST_INJECTED_ENV_PREFIXES: &[&str] = &["MISE_", "IDES_"];
"#;
    let got = str_slice_const(&strip_comments(src), "HOST_INJECTED_ENV_PREFIXES");
    assert_eq!(
        got,
        Some(vec!["MISE_".to_string(), "IDES_".to_string()]),
        "要按字面量顺序取出前缀列表"
    );

    // 常量改名 ⇒ 取不到，调用方必须据此报红（不许猜默认值）。
    assert_eq!(str_slice_const(&strip_comments(src), "RENAMED"), None);

    // ⭐ 名字**边界**：`NAME_RENAMED` 不能被当成 `NAME` 的子串命中。
    //
    // 这条是验 N2 时现场拓到的：第一版用 `find("const NAME")`，把常量改名成
    // `NAME_RENAMED` 之后**仍然能解析出旧值** ⇒ 闸门看着有牙，实际已经和代码漂开了，
    // 而且它绿的形态和「一切正常」一模一样。
    let renamed = r#"
const HOST_INJECTED_ENV_PREFIXES_RENAMED: &[&str] = &["MISE_", "IDES_"];
"#;
    assert_eq!(
        str_slice_const(&strip_comments(renamed), "HOST_INJECTED_ENV_PREFIXES"),
        None,
        "改名后不能靠子串命中旧名 —— 那会让「登记和代码漂开」永远不红"
    );
}

/// **豁免的前提是「独立进程」，所以只有 crate root 配吃这条豁免。**
///
/// `crates/legion-ides/tests/common/mod.rs` 有 0 个测试项，看着完美符合
/// 「单测试 ⇒ 天然串行」；但它被 21 个 test 文件 `mod common;` 进去，
/// 跟着那 21 个 binary **各自并行**跑 —— 前提在它身上是假的。
#[test]
fn 只有独立进程的测试文件才配单测试豁免() {
    // crate root（自己一个进程）+ 0/1 个测试项 ⇒ 确实天然串行
    assert!(
        exempt_as_single_test("crates/legion-core/tests/spawn_path_e2e.rs", ""),
        "tests/<name>.rs 是 crate root，单测试项确实天然串行"
    );
    assert!(
        exempt_as_single_test("crates/legion-core/tests/foo/main.rs", ""),
        "tests/<name>/main.rs 也是 crate root"
    );
    assert!(
        exempt_as_single_test(
            "crates/legion-webui/src-tauri/tests/tauri_state_types.rs",
            ""
        ),
        "嵌套 crate 的 tests/ 同样算 —— 判据看 `/tests/` 之后的结构，不看前面有几层"
    );

    // 子模块（被 `mod` 进别人的 binary）⇒ 不配
    assert!(
        !exempt_as_single_test("crates/legion-ides/tests/common/mod.rs", ""),
        "tests/common/mod.rs 被 21 个 test 文件 `mod common;`，跟着那些 binary 并行跑 —— \
         原判据 `contains(\"/tests/\")` 把它整份跳过了"
    );
    assert!(
        !exempt_as_single_test("crates/legion-ides/tests/common/helper.rs", ""),
        "tests/<dir>/<other>.rs 不是 crate root"
    );

    // `src/tests/` ⇒ lib test binary 的一部分，不是独立进程（hemo 在审 #1040 时摸到的）
    assert!(
        !exempt_as_single_test("crates/legion-core/src/tests/foo.rs", ""),
        "`/tests/` 字面命中但前面是 `src` ⇒ 被 `mod` 进 lib test binary 并行跑，不配豁免"
    );
    assert!(
        !exempt_as_single_test("crates/x/src/foo/tests/bar.rs", ""),
        "`src` 不在紧邻位置也算 —— 判据是「路径里有 src 这段」，不是「ends_with"
    );
    // ⭐ 正对照：`src-tauri` 是一段、不是 `src` ⇒ 它确实是个独立 package 的 tests 目录。
    // 写成 `pre.contains("src")` 会把这条真 crate root 一起误杀。
    assert!(
        exempt_as_single_test(
            "crates/legion-webui/src-tauri/tests/tauri_state_types.rs",
            ""
        ),
        "`src-tauri` 不是 `src` —— 按段判才不会误杀真实 crate root"
    );

    // crate root 但有 2 个测试项 ⇒ 不豁免（这是原有那条，别在修新洞时丢掉）
    let two = "#[test]\nfn a() {}\n#[test]\nfn b() {}\n";
    assert!(
        !exempt_as_single_test("crates/legion-core/tests/x.rs", two),
        "crate root 有两个测试就不叫「天然串行」了"
    );

    // 不在 tests/ 下的文件：本来就走扫描，豁免必须**恒** false
    assert!(
        !exempt_as_single_test("crates/legion-core/src/foo_tests.rs", ""),
        "`*_tests.rs` 不是集成测试 target，不能靠豁免绕过扫描"
    );
}

/// **把两个测试压成一行也要数到 2** —— 逐行的判据会被这种写法骗过去。
///
/// 这一行以 `#[cfg(test` 开头，逐行版把整行排除、里面的 `#[test]` 一个都不数
/// ⇒ `test_count` 返回 0 ⇒ 「单测试 ⇒ 天然串行」放行 ⇒ 整份文件跳过。
/// 拆成多行时会红、写成一行时绿 —— **格式把判据骗过去**，而绿的形态和「一切正常」
/// 一模一样。这是我验自己补丁时撞到的真事，所以留成常驻样本，不是一次性注入。
#[test]
fn 压成一行的测试项也要数清() {
    let one_line = "#[cfg(test)] mod x { #[test] fn a() {} #[test] fn b() {} }\n";
    let two_line = "#[test]\nfn a() {}\n#[test]\nfn b() {}\n";

    assert_eq!(
        test_count(&strip_comments(one_line)),
        2,
        "一行里的两个 `#[test]` 都要数到（逐行判据会数出 0）"
    );
    assert_eq!(
        test_count(&strip_comments(one_line)),
        test_count(&strip_comments(two_line)),
        "同一份代码的两种排版必须得同一个数 —— 否则判据是被格式决定的，不是被内容决定的"
    );

    // 单行的 tokio 测试也一样
    let tokio_one = "#[cfg(test)] mod x { #[tokio::test] async fn a() {} }\n";
    assert_eq!(test_count(&strip_comments(tokio_one)), 1);

    // `#[cfg(test)]` 自己**不**占一格（它是条件编译，不是测试项）
    assert_eq!(
        test_count(&strip_comments("#[cfg(test)]\nmod x {}\n")),
        0,
        "`#[cfg(test)]` 加了组级判据也不能被当成一个测试项（否则把 0 测试的文件数成 1）"
    );

    // 嵌套括号的 cfg 同样不算
    assert_eq!(
        test_count(&strip_comments("#[cfg(all(unix, test))]\nfn f() {}\n")),
        0,
        "`cfg(...)` 里含 test 也不能算测试项"
    );
}
