//! **路径注册表** —— 持久化层的原语①。
//!
//! ## 它是什么
//!
//! **一堆路径计算**，没有别的。没有扫描、没有索引、没有文件监听 ——
//! 那些是**消费者自己的事**（见 `docs/arch/v6-persistence.html` §2）。
//!
//! 对齐 ides 的 `paths.rs`（347 行，大半是注释和跨平台分支）：
//! 持久化层对路径的职责就是「**统一引用**」—— 一个常量，不是一套机制。
//!
//! ## ⭐ 两棵树（2026-11-03 重定口径）
//!
//! | 树 | 根 | 是什么 | 卸载时 |
//! |---|---|---|---|
//! | **本体 + 用户资产** | `~/.legion` | `profiles/` agent 人格与记忆 · `legion.db` 聊天记录 · MCP 配置 · **`skills/` 装进来的技能** · 日志 / 构建产物 | **不删** —— 里面是 agent 的人格 |
//! | **agent 的合租房** | `~/Documents/legion_home` | 默认工作区（`workspace/<agent>`）· 资料库 | 也不删，但丢了不心疼 |
//!
//! ⚠️⚠️ **先纠正一个用错的判据**（2026-11-03）：
//!
//! 旧版这里写的是「**卸载后用户会想念的 → Documents；不会想念的 → `~/.legion`**」——
//! **这条跟实际直接打架**：`~/.legion/profiles/` 里是 agent 的记忆和人格、
//! `legion.db` 是聊天记录，**用户绝对会想念，而且卸载也不删**。
//!
//! 正确判据是**「身份 vs 产出」**，不是「想念 vs 不想念」：
//!
//! > **`~/.legion` = 这个 agent 是谁（本体 + 用户配过的东西）**
//! > **`legion_home` = 这个 agent 干了什么（产出区，随便搞）**
//!
//! 所以「卸载不删」这条约束**管的是 `~/.legion`，不是 `legion_home`**。
//!
//! ⚠️ **但是**：`~/.legion` 里现在**资产和垃圾平级摆着** ——
//!
//! ```text
//! ~/.legion/
//! ├── profiles/       ← 资产（agent 人格 + 记忆）
//! ├── legion.db       ← 资产（聊天记录）
//! ├── mcp/            ← 资产（用户自己装的，带 token）
//! ├── cron/           ← 配置
//! ├── logs/           ← 垃圾（可删）
//! ├── build/          ← 垃圾（可删，构建产物）
//! ├── attachments/    ← 副产品
//! └── legion.db.bak-* ← 垃圾（历史备份堆积，实测 6 个 / 700K）
//! ```
//!
//! **这才是「data 目录该放什么还不确定」的真正来源** —— 不是缺分类，是
//! 资产和垃圾住在一个屋檐下。⚠️ **清理策略是另一件事，别在路径层加新层级解决**
//! （那会把一个清理问题变成一个迁移问题）。
//!
//! ## ⭐ 四类归属（2026-11-03 定，比「两棵树」更完整）
//!
//! 「两棵树」只管**磁盘上的数据**。整个产品其实有四类东西，判据各不相同：
//!
//! | 类 | 例子 | 放哪 | 判据 |
//! |---|---|---|---|
//! | **① 程序本体** | Rust / JS 代码 | app bundle | 跟着版本走 |
//! | **② 随包资源** | TTS 引擎 · 随包 MCP · 内置工具 · 搜狗词库 | **`tauri resources`** | **只读 + 跟版本走 + 用户不该改** |
//! | **③ 可重建的重量级数据** | embedding 模型 | **`data`（`~/.legion`）** | **体积大 / 可懒下载 / 删了能重建** |
//! | **④ 用户资产** | `profiles/` 记忆 · `legion.db` · MCP 配置 | **`~/.legion`** | **用户改的 / 会想念的 / 卸载不删** |
//!
//! 一句话判据：
//!
//! > **用户会改它 / 会想念它 → ④ 用户资产**
//! > **只读、跟版本走 → ② resources（不管多重要）**
//! > **能重新获取、体积大 → ③ data（缓存区）**
//!
//! ⚠️ **legion 现在 `data` 里只有 ④，没有 ③** —— 因为我们还没用 embedding。
//! 等加了语音识别 / 本地 TTS / embedding，③ 才会出现。
//! （ides 有 embedding ⇒ 它确实需要 ③。）
//!
//! ⚠️ **③ 和 ④ 混在同一个 `~/.legion` 里是未来的风险点**：
//! 会出现「想清缓存结果把记忆删了」。但那是**将来有 ③ 了**才需要解决的问题，
//! 现在不动（别为没发生的事先造机制）。
//!
//! ## ⭐ 一条纪律：**这层不认识「agent」**
//!
//! 它只认「传进来的名字」—— [`Roots::workspace`] 拿一个 `&str`，拼出子目录。
//! 里面**没有** `if agent == "adai"` 这种判断，也没有「已注册 agent 列表」的概念。
//!
//! 判据：**加一个 agent，这层一行都不用改。**
//! 隔离靠**传进去的路径不同**，不是靠这层做决策。
//!
//! ## ⚠️ 纯函数纪律
//!
//! - 这里**只算路径**：不创建目录、不读盘、不查环境（除了 [`Roots::detect`]）
//! - 每个函数都有**可测的纯函数版本**（参数化 root）⇒ `cargo test -p legion-core` 单跑
//! - 目录什么时候建？调用方显式调 [`Roots::ensure_dirs`] —— **算路径和造目录是两件事**

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 家目录取不到 —— 带着「试过哪些变量」出来，进日志就是线索。
///
/// ⚠️ 这个类型存在的理由：**光说「取不到 home」查不出来**。
/// 得知道是「三个变量都没有」，还是「有但是相对路径」—— 后者是另一种病
/// （有人在某个 shell 里 `export USERPROFILE=.`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeUnavailable {
    /// 试过的变量名，按尝试顺序。
    pub tried: Vec<&'static str>,
}

impl std::fmt::Display for HomeUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "取不到家目录（试过：{}）—— 拒绝猜。\n\
             legion 的数据根（profiles/ 记忆、legion.db、mcp 配置）都从家目录算出来，\n\
             猜错了会让数据落在用户找不到的地方（比如从资源管理器双击启动 exe 时的\n\
             安装目录）。\n\
             ⇒ 请设置一个**绝对路径**的家目录变量，或用 LEGION_HOME 直接指定数据根。",
            self.tried.join(" / ")
        )
    }
}

impl std::error::Error for HomeUnavailable {}

/// 这个候选值能不能当家目录用。
///
/// 两条都要：**非空** + **绝对路径**。
///
/// ⚠️ 相对路径会随 cwd 漂 —— 在仓库根跑一次、在 `crates/` 跑一次，
/// 落到两个不同的库，而且**看起来都正常**。这种坑查起来极贵。
/// ⇒ 非绝对路径**直接忽略 + 继续试下一个**，不静默采用。
fn is_usable(p: &Path) -> bool {
    !p.as_os_str().is_empty() && p.is_absolute()
}

/// Windows 上找家目录的变量顺序。
///
/// ⚠️ `HOME` 排最后是**有意的** —— Windows 上它不是标准变量，只有 MSYS 会补，
/// 而补出来的是 `/c/Users/x` 这种 POSIX 形式（`is_absolute()` 为 false）。
/// 详见 [`Roots::try_detect`]。
const WINDOWS_HOME_VARS: &[&str] = &["USERPROFILE", "HOMEDRIVE+HOMEPATH", "HOME"];

/// Unix 上就只有 `HOME`。
const UNIX_HOME_VARS: &[&str] = &["HOME"];

/// 当前平台的顺序。
fn home_var_order() -> &'static [&'static str] {
    if cfg!(windows) {
        WINDOWS_HOME_VARS
    } else {
        UNIX_HOME_VARS
    }
}

/// 按给定顺序找家目录 —— **纯函数**（环境和顺序都由调用方注入）。
///
/// ⚠️ `order` 是参数而不是内部读 `cfg!(windows)`，**是为了能跨平台测 Windows 的顺序**：
/// 在 macOS / Linux 上也能把 `WINDOWS_HOME_VARS` 传进来验「第一个可用者胜出」
/// 这个机制（不能验的是 Windows 路径形态下的 `is_absolute`，那份归 `#[cfg(windows)]`）。
///
/// `lookup` 传 `std::env::var_os` 就是生产路径；测试传一个假环境查找
/// ⇒ **不用 `set_var`**（Rust 2024 已标 unsafe，且多线程测试里不安全）。
fn home_from_with_order(
    lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    order: &[&'static str],
) -> Result<PathBuf, HomeUnavailable> {
    let mut tried: Vec<&'static str> = Vec::with_capacity(order.len());

    for name in order {
        tried.push(name);

        // `HOMEDRIVE` + `HOMEPATH` 是两个变量拼一个，单独处理。
        let candidate = if *name == "HOMEDRIVE+HOMEPATH" {
            // ⚠️ 两个变量缺一不可 —— 只有一个也算没取到。
            match (lookup("HOMEDRIVE"), lookup("HOMEPATH")) {
                (Some(d), Some(p)) => Some(PathBuf::from(d).join(Path::new(&p))),
                _ => None,
            }
        } else {
            lookup(name).map(PathBuf::from)
        };

        if let Some(p) = candidate {
            if is_usable(&p) {
                return Ok(p);
            }
        }
    }

    Err(HomeUnavailable { tried })
}

/// 生产路径：用当前平台的顺序。
fn home_from(
    lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<PathBuf, HomeUnavailable> {
    home_from_with_order(lookup, home_var_order())
}

// ─────────── 测试进程隔离（issue #514）───────────

/// 当前进程**是不是 cargo 的 test harness**。
///
/// ## 判据为什么是 `deps/`，不是 `cfg!(test)`
///
/// ⚠️⚠️ **`cfg!(test)` 挡不住集成测试。**
/// `crates/*/tests/*.rs` 是**独立的测试 crate**，它们链接的是本 crate 的
/// **普通编译产物** —— `cfg!(test)` 在那里恒为 **false**。
/// 而污染恰恰大量发生在 `tests/` 里（`legion-ides/tests/mcp_manager_tool.rs` /
/// `legion-ides/tests/account_tool_e2e.rs` …）。
/// ⇒ 「在 `detect()` 里加一句 `debug_assert!(!cfg!(test))`」这条看着对的修法，
/// **只覆盖 unit test，覆盖不到同目录下一层的 `tests/`**。
///
/// 运行时判据：cargo 的 test harness 二进制**一定**在
/// `target/<profile>/deps/<name>-<hash>[.exe]` —— unit test 和集成测试都在那儿。
///
/// | 怎么起 | 二进制在哪 | 会误判吗 |
/// |---|---|---|
/// | `cargo test`（unit + 集成） | `target/<profile>/deps/` | ✅ **该命中** |
/// | `cargo run` | `target/<profile>/` | 否 |
/// | `cargo run --example x` | `target/<profile>/examples/` | 否 |
/// | 打包版 / `cargo install` | 安装目录 | 否 |
fn is_test_process() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy() == "deps"))
        .unwrap_or(false)
}

/// 测试进程用的隔离家目录 —— **同一进程内恒定**。
///
/// ⚠️ **必须恒定**（不能每次算一个新的）：`Roots::detect()` 在一个测试进程里
/// 会被调用很多次 —— 测试自己一次、被测的生产函数（如 `mcp::loader::load_one`）
/// 再一次。两次拿到不同的根 ⇒ 看着像「写进去的 secret 读不出来」，
/// 实际是两次 `detect` 各说各话，而且**报错位置跟真因无关**。
///
/// 用 `std::process::id()` 而不是随机数：一个测试进程一个根，进程内所有测试
/// 共享它 —— 跟真实环境一样是共享的（不比现状更糟），且不同进程之间互不干扰。
///
/// 返回 `&'static Path` 而不是 `PathBuf`：它只算一次，调用方不该拿到一份能随手
/// clone 的拷贝 —— 这是在热路径上（见 [`should_isolate_test_home`]）。
fn isolated_test_home() -> &'static Path {
    static ISOLATED: OnceLock<PathBuf> = OnceLock::new();
    ISOLATED
        .get_or_init(|| {
            std::env::temp_dir().join(format!("legion-test-home-{}", std::process::id()))
        })
        .as_path()
}

/// 隔离后的 [`Roots`] —— **整个进程只算一次**。
///
/// ⚠️ 不能每次 `detect()` 都重新 `from_home()`：那是两次 `PathBuf` 分配
/// （`data` + `output`），而 `detect()` 在**热路径**上。
fn isolated_roots() -> &'static Roots {
    static ROOTS: OnceLock<Roots> = OnceLock::new();
    ROOTS.get_or_init(|| Roots::from_home(isolated_test_home()))
}

/// 本进程要不要把测试的数据根隔离掉 —— **判一次就够**。
///
/// ## 它解决的是什么（issue #514）
///
/// 之前唯一的防线是几条测试注释里写的「验完就删，不污染用户数据」——
/// 那条**已经证伪**：
///
/// ```text
/// mcp/loader.rs 的两条测试
///   write_to(pdir, ..)  → 内部 create_dir_all(pdir)   ← 建了目录
///   验证完只 remove_file(pdir/name)                  ← 只删文件
/// ⇒ ~/.legion/profiles/t1/secrets/ 每跑一次 cargo test 就重建一次
/// ```
///
/// 而 CI 的 `windows` job 是 **host 模式**（直接跑在开发者这台 Windows 上，
/// `USERPROFILE` 就是真人），`cargo test --workspace` 一路落到真实 `~/.legion`。
///
/// 判据同 `legion-ides::account` 那条：**靠结构，不靠判断**。
/// 「记得设 `LEGION_HOME`」和「记得删」是同一类东西 —— 都会忘。
///
/// ## 为什么必须缓存（实测代价，不是猜的）
///
/// `detect()` 在**热路径**上：一转弯里 `context_builder` / 工具执行 / secret
/// 展开都会调。每次多做几次 `var_os` + 一次 `current_exe` 就够了 —— 实测：
///
/// | | `host_contract::deltas_arrive_in_real_time_not_batched` |
/// |---|---|
/// | 不缓存 | 整轮 **1.32~1.41s**，四次里**两次红** |
/// | 缓存后 | 整轮 **1.20s**，跟无改动基线一致 |
///
/// 那个测试量的是「首段增量到达时机」（阈值是整轮时长的一半），
/// 所以它对「每轮固定多出的开销」比任何帧测都敏感 —— 它先红是正常的。
///
/// 环境变量在进程生命周期内不变（Rust 2024 把 `set_var` 标 unsafe 也是这个
/// 前提）⇒ 缓存是安全的。
///
/// ## 三道放行（任一成立就**不**隔离）
///
/// 1. **`LEGION_ALLOW_REAL_HOME` 有值** —— 显式声明「我就要碰真实数据」
///    （真机探针、手工验数据这类）。给不解封的阀门是死路。
/// 2. **不是测试进程** —— 生产路径，一个字节都不改。
/// 3. **`LEGION_HOME` 已是绝对路径** —— CI / `gate.sh` 已经自己做过了，尊重它。
///
/// ⚠️ 第 3 条**必须验绝对路径**：相对路径会被 `detect_from` 忽略并只打一行
/// eprintln ⇒ 如果这里把它当成「已隔离」，测试照样落到真实根，
/// 而且**看起来是绿的**（那行 eprintln 淹没在测试输出里）。
fn should_isolate_test_home() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        // ① 显式 opt-in
        if std::env::var_os("LEGION_ALLOW_REAL_HOME").is_some() {
            return false;
        }

        // ② 生产路径：不是 test harness
        if !is_test_process() {
            return false;
        }

        // ③ 调用方已经隔离过（**必须是绝对路径**，理由见上面那条 ⚠️）
        let already_isolated = std::env::var_os("LEGION_HOME")
            .map(|v| !v.is_empty() && Path::new(&v).is_absolute())
            .unwrap_or(false);
        !already_isolated
    })
}

/// 隔离真的发生时，打一行提示 —— **只打一次**。
///
/// ⚠️ 不能每次 `detect()` 都打，两个后果都实测过：
///
/// 1. **刷屏**：一次 `cargo test --workspace` 里几百行一样的提示，
///    真问题的那一行淹在里面。
/// 2. ⚠️ **拖慢启动路径**：`mcp_start_all` 的「两个 server 并发连」测试
///    （两个各 sleep 400ms，阈值 650ms）从 **0.54s 变成 1.0s** ⇒ 直接红。
///    那 400ms 是公平性阈值 —— 所以这条 **不能** 靠改阈值绕过。
fn announce_test_isolation_once() {
    static ANNOUNCED: OnceLock<()> = OnceLock::new();
    ANNOUNCED.get_or_init(|| {
        eprintln!(
            "[legion] 🧪 测试进程：数据根已隔离到 {} —— \
             真实 ~/.legion 不会被读写。（要碰真实数据：LEGION_ALLOW_REAL_HOME=1）",
            isolated_roots().data().display()
        );
    });
}

/// `~/.legion/skills` —— **skills 根目录的单一事实源**。
///
/// ## ⚠️ 为什么单独一个自由函数（而不是各处 `data.join("skills")`）
///
/// 手上没有 [`Roots`] 的地方也会需要这个路径 —— 典型是壳（`src-tauri`）：
/// 那里只有一个 `data_root: PathBuf`，不知道 output 在哪、拼不出完整的 [`Roots`]。
///
/// 在那儿手拼一次，就等于在 `paths.rs` 外面又开了一个「路径从哪来」的口子 ——
/// 换根那天会漏掉它，而且**漏掉不报错**（目录不存在 ⇒ 静默没有 skill）。
///
/// ⇒ 壳调它，[`Roots::skills`] 也调它。两边只有一个地方知道布局。
pub fn skills_root_in(data: &Path) -> PathBuf {
    data.join("skills")
}

/// 换根**之前**（#763 / `7ed9736` 以前）skills 住的地方 —— `~/Documents/legion_home/skills`。
///
/// ## 为什么需要它（#1034）
///
/// `7ed9736` 把 skills 根从产出区搬进数据区，**没写迁移代码** —— 那个 commit 的
/// 注释是明说的：「旧根里的东西需要人工搬过去（一次性动作）」。
///
/// 但对**用户**来说这不是一次性动作，而是**静默失效**：换根前的 `ensure_dirs()`
/// 目录表里就摆着 `self.skills()` ⇒ 老版本每次启动都把旧根建出来、用户的几十本
/// 就装在那儿。换根后 `ensure_dirs()` 建的是新根**空壳**，旧根原地不动。
///
/// 而感知层是「这一组空 ⇒ 一个字都不注入」（[`crate::sensing`] 的 `SkillSensor::read`），
/// 于是那些机器上 `skills` 整段消失、**且不打任何日志** —— 跟「真的一本没装」
/// 长得一模一样。这个函数 + [`stale_skills_root`] 就是补那一行日志用的。
///
/// ⚠️ 它**只**用来做残留检测，不是布局的一部分 —— 别拿它去 `read` 或 `write`。
pub fn legacy_skills_root(output: &Path) -> PathBuf {
    output.join("skills")
}

/// 迁移残留的现场：旧根里有货、新根是空的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleSkills {
    /// 旧根绝对路径（`~/Documents/legion_home/skills`）
    pub root: PathBuf,
    /// 旧根里数出来的本数（[`count_skill_dirs`] 的粗判口径）
    pub count: usize,
}

/// 判断是不是「skills 换根之后没搬」的机器。
///
/// ## 三条全满足才报（缺一条都返回 `None`）
///
/// 1. 旧根是个目录
/// 2. 旧根顶层含 `SKILL.md` 的子目录数 **> 0**
/// 3. 新根同法计数 **== 0**
///
/// ## ⚠️ 为什么要求新根**为空**
///
/// 旧根有货、新根也有货 = 用户自己搬过、只是没删旧的。那种人**知道**发生了什么，
/// 再 warn 一遍就是噪音 —— 而噪音会让人学会忽略 warn，那就把这条也一起废掉了。
///
/// 反过来「新装机器、两个根都没有」也是常态，同样不报（新根由 `ensure_dirs()` 建）。
pub fn stale_skills_root(data: &Path, output: &Path) -> Option<StaleSkills> {
    let legacy = legacy_skills_root(output);
    if !legacy.is_dir() {
        return None;
    }
    let count = count_skill_dirs(&legacy);
    if count == 0 {
        return None;
    }
    if count_skill_dirs(&skills_root_in(data)) > 0 {
        return None;
    }
    Some(StaleSkills {
        root: legacy,
        count,
    })
}

/// 启动时把 skills 根的**现状**打一行日志（#1034）。
///
/// ## 为什么这件事必须有人做（而不是「出问题时自己去看」）
///
/// 感知层是「这一组空 ⇒ 一个字都不注入而且不打日志」（`SkillSensor::read`）。
/// 于是在「换根后没搬」的机器上，`skills` 整段消失 —— 用户（和 agent 自己）
/// 看到的是**什么都没有**，跟「真的一本没装」完全同形。没有任何地方能区分它们。
///
/// ⇒ 启动时把根和本数吐出来，再对「旧根有货 / 新根空」发一条 warn。
/// **零行为变化**：只写日志，不碰渲染、不碰感知（前缀稳定性是硬约束）。
///
/// ⚠️ 日志文案用**中文** —— 用英文关键词 grep 二进制会搜不到（#1034 里别人
/// 就因为这个把一条真存在的 warn 当成不存在了）。
///
/// ⚠️ `count` 是 [`count_skill_dirs`] 的**粗判**（顶层含 `SKILL.md` 的目录数），
/// 不是感知里真会出现的那份清单 —— 别拿这个数去对账。
pub fn log_skills_root(roots: &Roots) {
    let root = skills_root_in(roots.data());
    let count = count_skill_dirs(&root);
    tracing::info!(
        target: "legion::paths",
        root = %root.display(),
        count,
        "skills 根（启动时扫一次，粗判口径：顶层含 SKILL.md 的目录数）"
    );

    if let Some(stale) = stale_skills_root(roots.data(), roots.output()) {
        tracing::warn!(
            target: "legion::paths",
            legacy = %stale.root.display(),
            legacy_count = stale.count,
            current = %root.display(),
            "skills 换根后的迁移没做：旧根里有 {} 本，但当前根是空的 —— \
             感知里不会有 skills 清单，且不会报错。把旧根里的**子目录**\
             搬进当前根（不是搬整个目录）。",
            stale.count
        );
    }
}

/// 数一个 skills 根下面「顶层含 `SKILL.md` 的目录」有几本。
///
/// ⚠️ **粗判，不是清单**：不处理 hidden / `nested` / 生态根要多扫一层 ——
/// 那些规则在 `sensing` 里，这里是给日志用的，只回答一个问题：
/// 「这个根里到底有没有东西」。读不到目录 ⇒ 0（不是错误：新根不存在是常态）。
fn count_skill_dirs(root: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(root) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| e.path().is_dir() && e.path().join("SKILL.md").is_file())
        .count()
}

/// `~/.agents/skills` —— **生态架**（`npx skills` 的全局安装位置，#4）。
///
/// ## 为什么 legion 要认这个目录
///
/// `npx -y skills add <owner>/<repo> -g` 把 skill 装到 `~/.agents/skills`，
/// 那是 npm 生态里**大家共用**的位置（各种 agent / IDE 都扫它）。
/// legion 跟着认 ⇒ 用户在别处装过的 skill 直接能用，**不需要往 `~/.legion/skills`
/// 再搬一份**（搬一份的代价是两份会漂：一边更新了另一边还是旧的，而且都不报错）。
///
/// ⚠️ 实测（2026-11-23，本机）：`~/.agents/skills` 14 个顶层目录 / **18 个
/// `SKILL.md`** —— 差的那 4 个在 `daisyui/` 下面（`usage` / `colors` / `config` /
/// `install`）。⇒ 扫这个根**必须往下多扫一层**，否则静默少 4 本。
///
/// ## ⚠️ 这个根**不在** [`Roots`] 上
///
/// 它不属于 legion —— 是别的工具建的、别的工具也在写。legion 对它是**纯只读**，
/// 所以不给它一个 `Roots` 访问器（那会暗示「这是我们的布局」）。
pub fn agents_skills_root_in(home: &Path) -> PathBuf {
    home.join(".agents").join("skills")
}

/// 生产路径：当前用户家目录下的 `.agents/skills`。
///
/// 拿不到家目录 ⇒ **`None`，不回落到 `.`** —— 回落到相对路径会扫到「进程 cwd 下
/// 碰巧叫 `.agents` 的目录」，那是随机结果，而它看起来完全正常（#846 同款）。
///
/// ⚠️ 测试进程走隔离家目录（issue #514 那套），**不碰真实 `~/.agents`**：
/// 否则跑一次 `cargo test` 就会把开发机真实的 18 本真 skill 读进断言。
pub fn agents_skills_root() -> Option<PathBuf> {
    if should_isolate_test_home() {
        return Some(agents_skills_root_in(isolated_test_home()));
    }
    home_from(&|k| std::env::var_os(k))
        .ok()
        .map(|h| agents_skills_root_in(&h))
}

/// 两棵树的根 —— 持久化层所有路径都从这里派生。
///
/// ⚠️ **不要**在模块里自己拼 `format!("{}/...", home)`：路径只有一个来源，
/// 否则换布局时要满仓找字符串。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    /// ⭐ **本体 + 用户资产根**（`~/.legion`）—— **每用户**，不是全机器共享。
    ///
    /// ⚠️ 早先这里写「机器资产根」—— **措辞会误导**：让人以为是
    /// `/Library/Application Support` 那种「全机器共享」，
    /// 实际它是 `%APPDATA%` 那一档（每用户）。
    data: PathBuf,
    /// ⭐ **agent 的合租房**（`~/Documents/legion_home`）—— 产出区。
    output: PathBuf,
}

/// ⭐ 审计「调档」的落盘根（`<temp>/legion-audit-dump/<agent>/<YYYY-MM-DD>.txt`）。
///
/// ## ⚠️ 这是**缓存**，不是存储
///
/// 真相源是 `legion.db` 的 `chat_message` 表。这个目录整个删掉
/// **不影响任何功能** —— 下次要那一天会重新生成（实测 825 条 / 1.37 MB，21 毫秒）。
///
/// ⇒ 它**不需要备份、不需要迁移、不需要单独清理接口**，
/// 也**不应该**被当成接口 —— 用户手删这个目录是完全正当的操作。
///
/// ## 为什么是**系统临时目录**（2026-11-20 定）
///
/// 第一版落在 `~/.legion/audit-dump`，理由是「路径念得出来、系统不会清」。
/// 后来反过来 —— **「系统自己会清」正是想要的那条性质**：调档是回看用的缓存，
/// 不是资产，让它自己消失比让我写一个 prune 更省事、也更不容易删错。
///
/// 但「临时目录」有两种，差别**不是细节**：
///
/// | | 硬编码 `/tmp` | **`temp_dir()`（本函数）** |
/// |---|---|---|
/// | 权限 | 1777 **全体可写** ⇒ 别人能抢先放同名符号链接，把你的 `create()` 引到别处 | **700 per-user，天然挡掉** |
/// | 跨平台 | Windows 没有 `/tmp` | 统一（Linux 就是 `/tmp`，Windows 是 `%TEMP%`） |
/// | 谁清 | `tmp_cleaner`，3 天 | macOS 重启即清 / Linux systemd-tmpfiles 10 天 / Windows Storage Sense |
///
/// ⇒ 用 `temp_dir()` 之后**连 `mkdir(0700)` 那层兜底都不需要**（目录本身就是 700）。
///
/// ## 为什么**不写 prune**
///
/// 系统怎么清就怎么清。丢了用 `dump(date)` 重生成（27 毫秒）。
/// 代价说清楚：机器不重启会攒 —— 一天约 2 MB，30 天 60 MB 量级，可接受。
///
/// ## 测试进程走隔离根，**不是**真实 `TMPDIR`
///
/// 跟 [`Roots::try_detect`] 同一个隔离（issue #514）：测试进程里返回
/// `<测试 home>/.legion/audit-dump`。
/// 否则 `cargo test` 会往开发机真实的 `TMPDIR` 里倒文件 —— 而 macOS 的
/// `temp_dir()` 是 `/var/folders/.../T/`，**只有重启才清**（`tmp_cleaner` 只扫 `/tmp`）。
/// 那是「没人清」的地方，正是本项目曾经攒下 58 个 `legion-test-home-*` 的那种坑。
pub fn audit_dump_root() -> PathBuf {
    dump_root("audit-dump", audit_dump_root_production)
}

/// 生产分支 —— **抽出来是为了能直接测**。
///
/// ⚠️ 不抽的话，`audit_dump_root()` 在 test harness 里永远走隔离分支，
/// 「生产到底落在哪」就成了**测不到**的那一半（跟 `detect_from` 同一个手法，
/// 见本文件头「纯函数纪律」）。
fn audit_dump_root_production() -> PathBuf {
    std::env::temp_dir().join("legion-audit-dump")
}

/// 聊天记录档（`legion_chat_dump`）的落盘根。
///
/// 位置策略跟 [`audit_dump_root`] **完全一样**（系统临时目录、不进数据根），
/// 但**必须是不同的目录** —— 两份档的文件名长得一模一样
/// （`<agent>/<YYYY-MM-DD>.txt`），同一个根底下的同名文件会**静默互相覆盖**。
pub fn chat_dump_root() -> PathBuf {
    dump_root("chat-dump", chat_dump_root_production)
}

fn chat_dump_root_production() -> PathBuf {
    std::env::temp_dir().join("legion-chat-dump")
}

/// `legion_fetch` 把超大正文落盘时的根 —— **数据根下**的 `fetch-spill/`（issue #1086）。
///
/// # ⚠️ 为什么不跟上面两个调档根同一个位置
///
/// 上面两个（[`audit_dump_root`] / [`chat_dump_root`]）的生产路径都是
/// `std::env::temp_dir()` —— macOS 上是 `/var/folders/.../T/`，**重启即清**。
/// 它们付得起：丢了再 `dump(date)` 一次，27 毫秒。
///
/// 本目录付不起：回显里给 agent 的是 `body_path`，它后面**真的会去 `read` 它**。
/// 「抓完给你一个路径、你回头去读已经没了」正是 #1086 要治的那种静默失效
/// （ides-core 的 spill 用 `TempDir`，同一个坑已经踩过一次）。
///
/// ⇒ 落在数据根下，跟 `browser/` / `build/` 同级：进程重启、机器重启都还在，
///    也不会被 `git clean -fdx` 碰到（cwd 是 workspace，不是这里）。
///
/// # 谁清
///
/// 谁也不清 —— 这是**工具缓存**，整个目录删掉是安全的，代价只是老回显里的
/// `body_path` 失效（那些调用早就结束了）。不写 prune 的理由跟 `audit_dump_root`
/// 那条一样：先让它长，量过实际量级再决定。
pub fn fetch_spill_root() -> PathBuf {
    fetch_spill_root_in(Roots::detect().data())
}

/// 纯函数核 —— 测试直接打在「给定数据根算出哪个目录」上，不跟环境变量打架。
fn fetch_spill_root_in(data: &Path) -> PathBuf {
    data.join("fetch-spill")
}

/// webhook 原文落盘的根 —— **数据根下**的 `webhook-spool/`。
///
/// # 为什么不放 `temp_dir`
///
/// 通知正文里给 agent 的是一行 `原文: <path>`，它**后面真的会去 `read`**
/// （跟 [`fetch_spill_root`] 同一个理由，见上面那段 ⚠️）。
/// 重启即清的目录付不起：给了路径、回头去读已经没了 = 静默失效。
///
/// # 谁清
///
/// 不靠人清 —— 落盘时自带上限（[`crate::webhook::spool::MAX_SPOOL_FILES`]），
/// 超了删最老的。整个目录删掉也是安全的（只是老通知里的路径失效）。
pub fn webhook_spool_root() -> PathBuf {
    webhook_spool_root_in(Roots::detect().data())
}

fn webhook_spool_root_in(data: &Path) -> PathBuf {
    data.join("webhook-spool")
}

/// 两个调档根共用的「隔离 vs 生产」选择 —— **只写一处**。
fn dump_root(dir: &str, production: fn() -> PathBuf) -> PathBuf {
    if should_isolate_test_home() {
        isolated_roots().data().join(dir)
    } else {
        production()
    }
}

impl Roots {
    /// 从「家目录」算出两棵树 —— **纯函数**（测试就靠它）。
    pub fn from_home(home: &Path) -> Self {
        Self::from_home_with_data(home, None)
    }

    /// 同上，但允许**只覆盖数据根**（`LEGION_HOME` 用，见 [`Self::detect`]）。
    ///
    /// ⚠️ **抽成纯函数是有意的**：`detect()` 要读环境变量，而 `set_var` 在多线程
    /// 测试里不安全（Rust 2024 已标 unsafe）。把「读环境」和「算路径」分开，
    /// 测试就能全部打在纯函数上，不用跟进程环境打架。
    pub fn from_home_with_data(home: &Path, data_override: Option<&Path>) -> Self {
        Self {
            data: data_override
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home.join(".legion")),
            // ⚠️⚠️ **不能叫 `legion`**（2026-10-26 改）——
            //    开发时源码仓库恰好就在 `~/Documents/legion`，
            //    跟「agent 合租房」撞成同一个目录。后果：
            //    `git clean -fdx` / `rm -rf` 会**连用户数据一起删**
            //    （workspace 是 agent 的家，library 是用户的资料库）。
            //
            //    ⇒ 改叫 `legion_home`：**产品的数据目录不要用产品名本身**。
            //       源码在 `legion`，数据在 `legion_home`，天然分开 ——
            //       dev 环境不再需要环境变量覆盖。
            //
            // ⚠️ 这也跟「agent 的家」形成一致的隐喻：
            //    agent 的家 = `legion_home/workspace/<id>/`
            //    legion 的家 = `~/Documents/legion_home`
            output: home.join("Documents").join("legion_home"),
        }
    }

    /// 测试 / 特殊宿主（便携模式等）用：直接指定两个根。
    pub fn new(data: impl Into<PathBuf>, output: impl Into<PathBuf>) -> Self {
        Self {
            data: data.into(),
            output: output.into(),
        }
    }

    /// ⚠️ **唯一读环境的地方**（`HOME` / `LEGION_HOME`）。
    ///
    /// 拿不到 HOME 时退回当前目录 —— 不 panic
    /// （一个路径算不出来不该让整个 app 起不来）。
    ///
    /// # `LEGION_HOME`：数据根覆盖（issue #30 选项 C）
    ///
    /// ## 为什么需要它
    ///
    /// **dev 和打包版共用同一个 `~/.legion`**（实测：`profiles/adai/memory.redb`
    /// 就是同一个文件）。后果有两个，都是真的：
    ///
    /// 1. **文件锁竞争** —— 两个进程同时开同一个 `memory.redb`，
    ///    第二个报 `Database already open. Cannot acquire lock.`（2026-11-04 实测）
    /// 2. **破坏性测试会污染真实记忆** —— 删记忆 / 验 REM 提炼 / 模拟损坏，
    ///    打的是用户真正的 agent 人格
    ///
    /// ⇒ 需要一个「这次跑在别处」的开关。
    ///
    /// ## 为什么**只**覆盖数据根，不动 `output`
    ///
    /// 判据就是两棵树的判据（**身份 vs 产出**）：
    ///
    /// | 树 | 内容 | 要不要隔离 |
    /// |---|---|---|
    /// | `data`（`~/.legion`） | agent 记忆 / 人格 / 聊天记录 / MCP 配置 / skills | ✅ **必须** —— 这是「它是谁」 |
    /// | `output`（`legion_home`） | 工作区 / 资料库 | ❌ **不隔离** —— 同一个 agent 的家只有一间 |
    ///
    /// ⚠️ **代价要说清**：dev 里跑的 agent 和打包版里那个同名 agent
    /// **共用同一个工作区**（文件会互相看见），但**记忆是分开的**。
    /// 这是有意的 —— 想隔离工作区是另一件事（目前没做）。
    ///
    /// ## 为什么**不**默认隔离（煊 2026-10-24 定的 A 方案）
    ///
    /// 「dev 即真实使用」是当前的用法：dev 里聊的天要进真实记忆，
    /// 否则测不了跨会话。所以**默认共用，需要时才覆盖**。
    ///
    /// ## 判据：必须是**绝对路径**
    ///
    /// 相对路径会随 cwd 漂 —— 在仓库根跑一次、在 `crates/` 跑一次，
    /// 落到两个不同的库，而且**看起来都正常**。这种坑查起来极贵。
    /// ⇒ 非绝对路径**直接忽略 + 报警**，不静默采用。
    ///
    /// ## ⚠️ 家目录取不到 ⇒ **起不来**，不退回当前目录
    ///
    /// 旧版这里是 `HOME` 取不到就 `unwrap_or_else(|| PathBuf::from("."))`。
    /// 那条 fallback 在 macOS / Linux 上是**异常兜底**（`HOME` 基本不可能没有），
    /// 但在 **Windows 上它不是兜底，它变成了默认路径** —— 见 [`Self::try_detect`]。
    ///
    /// 判据：**一个路径算不出来，宁可让它起不来，也不能让它起在一个用户
    /// 永远找不到的地方。**
    ///
    /// > 一个起不来的 app，用户会来问；
    /// > 一个数据在安装目录里的 app，用户会在**丢数据那天**才发现。
    ///
    /// 这条跟 `init_db()` 那条纪律同源（「不用内存库兜底 —— 那等于告诉用户
    /// 你没有任何待办，而事实是读不到」）。
    ///
    /// # 为什么这个签名不是 `Result`
    ///
    /// 35 处调用点，绝大多数在「程序已经起来了」的路径上 —— 那时候取不到 home
    /// 说明环境真被破坏了，panic 是对的。**启动路径**要优雅报错，用
    /// [`Self::try_detect`]。
    pub fn detect() -> Self {
        Self::try_detect().unwrap_or_else(|e| panic!("{e}"))
    }

    /// [`Self::detect`] 的可失败版本 —— **启动路径用这个**。
    ///
    /// 失败时返回的错里带着「试过哪些环境变量」，照原样打进日志就是可查的线索。
    ///
    /// # ⚠️ 为什么 Windows 的读取顺序跟 Unix 不同
    ///
    /// | 平台 | 顺序 | 理由 |
    /// |---|---|---|
    /// | Unix | `HOME` | 唯一标准 |
    /// | Windows | `USERPROFILE` → `HOMEDRIVE`+`HOMEPATH` → `HOME` | 见下 |
    ///
    /// **`HOME` 在 Windows 上反而最不可信**：它不是 Windows 的标准变量
    /// （标准的是 `USERPROFILE`），只有 Git Bash / MSYS / Cygwin 那一层会自己补，
    /// 而补出来的是 **POSIX 形式**（`/c/Users/x`）—— `Path::is_absolute()` 在
    /// Windows 上对它返回 **false**（有 root 没 prefix）⇒ 会被 `is_usable` 拒掉。
    ///
    /// ⇒ 就算只有 MSYS 补了 `HOME`，只要 `USERPROFILE` 在，我们就拿到正确的
    /// `C:\Users\x`，而不是那个 POSIX 形式。
    ///
    /// # 为什么不引 `home` / `dirs`
    ///
    /// `home` crate 在 Windows 上做的就是「读 `USERPROFILE`」，一样的三行；
    /// `dirs` 还带 XDG / 各平台 known folder 一整套，用不上。
    /// 跟 [`crate::platform`] 那条「零依赖」纪律一致。
    pub fn try_detect() -> Result<Self, HomeUnavailable> {
        // ⭐ 测试进程兜底（issue #514）—— **放在最前面，连 home 环境变量都不读**。
        //
        // 两个好处：
        //   ① 隔离得彻底 —— 连「真实 home 是多少」都不去算，更不会用到它
        //   ② 不多花一次 `var_os` —— 这是热路径，理由见 [`should_isolate_test_home`]
        //
        // ⚠️ 隔离是**在纯函数核外面**做的：`detect_from` 保持「环境由调用方注入」
        //    的纯函数纪律，那些「造一个没有家目录的环境」的测试才能继续成立。
        if should_isolate_test_home() {
            announce_test_isolation_once();
            return Ok(isolated_roots().clone());
        }
        Self::detect_from(&|k| std::env::var_os(k))
    }

    /// [`Self::try_detect`] 的**纯函数核** —— 环境由调用方注入。
    ///
    /// ⚠️ **为什么要把这一层抽出来**（2026-11-14，写测试时发现的）：
    ///
    /// 一开始测试是打 `detect()` 的，但那条测试**永远绿** —— 开发机的 `HOME`
    /// 当然存在，旧版那条 `unwrap_or_else(|| ".")` 压根不触发。
    /// 负向验证（把 fallback 改回去）它照样绿 ⇒ **假测试**。
    ///
    /// 抽成注入式之后，测试能造一个「没有任何家目录变量的环境」，
    /// 真正走到那条分支。这跟 `from_home` / `from_home_with_data` 是同一个手法
    /// （见本文件头「纯函数纪律」）。
    fn detect_from(
        lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Result<Self, HomeUnavailable> {
        let home = home_from(lookup)?;

        let override_data = match lookup("LEGION_HOME") {
            None => None,
            Some(v) => {
                let p = PathBuf::from(&v);
                // 空值当没设（`LEGION_HOME=` 这种写法不该把数据根变成 ""）
                if v.is_empty() {
                    None
                } else if !p.is_absolute() {
                    eprintln!(
                        "[legion] ⚠️ LEGION_HOME 不是绝对路径，已忽略：{} —— \
                         相对路径会随 cwd 漂，落到哪个库不确定（改用绝对路径）",
                        p.display()
                    );
                    None
                } else {
                    Some(p)
                }
            }
        };

        Ok(Self::from_home_with_data(&home, override_data.as_deref()))
    }

    // ─────────── 根 ───────────

    /// ⭐ **本体 + 用户资产根**（`~/.legion`）
    ///
    /// ## ⚠️ 「data」这个名字有歧义，读之前先看这条
    ///
    /// 它**不是**「缓存 / 可重建的临时数据」那种 data，而是
    /// **「这个 agent 的本体和用户配过的东西」** ——
    ///
    /// ```text
    /// ~/.legion/profiles/<agent>/   agent 的人格 + 记忆   ← 卸载也不删
    /// ~/.legion/legion.db           聊天记录              ← 卸载也不删
    /// ~/.legion/mcp/*.toml          MCP 配置（带 token）  ← 卸载也不删
    /// ```
    ///
    /// ⚠️ 但同一层里也混着**垃圾**（`logs/` / `build/` / `legion.db.bak-*`）。
    /// 清理它是另一件事（见模块文档「资产和垃圾平级摆着」那条）。
    ///
    /// ## 作用域：**每用户**
    ///
    /// 不是「全机器共享」。对应关系：
    ///
    /// | 本函数 | Windows | macOS 同类 | 作用域 |
    /// |---|---|---|---|
    /// | `~/.legion` | `%APPDATA%` | `~/Library/Application Support/` | **每用户** |
    /// | （legion 暂无） | `C:\ProgramData\` | `/Library/Application Support/` | 全机器 |
    pub fn data(&self) -> &Path {
        &self.data
    }

    /// ⭐ **agent 的合租房**（`~/Documents/legion_home`）—— 产出区
    ///
    /// 煊的比喻：**agent 默认的工作区，用来拉粑粑的。**
    ///
    /// ⚠️ 它**不是**「用户资产」那一层 ——
    /// 用户资产（记忆 / 聊天记录 / 配置）在 [`Self::data`] 那棵树上。
    /// 这棵树上放的是**产出**：工作区、资料库。
    ///
    /// ⚠️ `skills/` **不在这棵树上**（#763）—— 它挪去了 `~/.legion/skills`。
    /// 旧版这句写的是「工作区、资料库、skills」，把知识当成产出了，
    /// 跟上面这两行的判据自相矛盾。
    ///
    /// # 为什么叫 `output`（2026-11-13 改名，issue #439）
    ///
    /// 早先叫 `documents` —— 说的是**位置**（`~/Documents` 下面那棵树），
    /// 不是**身份**。2026-10-26 目录从 `legion` 改叫 `legion_home` 之后，
    /// 这层「我在 Documents 里」的语义就断了：值是对的，名字在骗人。
    ///
    /// ⇒ 改成 `output`：跟 [`Self::data`]（身份）配对，正好是
    /// `AGENTS.md §5.1` 那对判据（**身份 vs 产出**）的原话；
    /// 也跟启动时打印的 `产出区 = …` 对上，不再两套叫法并存。
    ///
    /// ⚠️ **只改了名字，路径一个字节没动** —— `~/Documents/legion_home`
    /// 是对的（当初避开源码仓库同名正是为了它）。
    ///
    /// ⚠️ 但**也别把它当垃圾堆**：`library/`（资料库）是有价值的东西。
    /// 准确说：**丢了不心疼 ≠ 应该丢**。
    pub fn output(&self) -> &Path {
        &self.output
    }

    // ─────────── 本体 + 用户资产（~/.legion）───────────

    /// ⭐ 数据库文件 —— 一个 `legion.db`，模块共用（v6 纪律①）
    pub fn legion_db(&self) -> PathBuf {
        self.data.join("legion.db")
    }

    /// 本体根：一个目录 = 一个 agent（房间名 = 标识）
    pub fn profiles(&self) -> PathBuf {
        self.data.join("profiles")
    }

    /// ⭐ **组织关系的落点**（`~/.legion/org.toml`）—— #360。
    ///
    /// ## 为什么在 `data` 根下、不在某个房间
    ///
    /// 判据（煊 2026-11-10）：
    /// > 关系其实应该独自配置。**profile 代表的是这个人本身。
    /// > 组织关系是定义组织和那些人在组织里。**
    ///
    /// 一个 agent 在哪个部门、谁是总管 —— 这些**不属于任何一个 agent**，
    /// 属于「这栋楼」。所以它跟 `profiles/` 平级。
    ///
    /// ⚠️ 它**不是一个独立目录**，就是一个文件 ⇒ 返回文件名层面。
    pub fn org_toml(&self) -> PathBuf {
        self.data.join(crate::fs_org_store::ORG_TOML)
    }

    /// 某个 agent 的**本体**（gnm 记忆 / 配置）。
    ///
    /// ⚠️ **它不是 cwd** —— `cwd` 是所有工具的默认目标（`rm -rf *` 全打在那），
    /// 本体放那儿等于把命门摆在默认目标上（v5 三层模型）。
    pub fn profile(&self, agent: &str) -> PathBuf {
        self.profiles().join(agent)
    }

    /// 某个 agent 的**浏览器 profile**（登录态 / cookie / localStorage）—— issue #223。
    ///
    /// # 为什么不放 `profile(agent)/browser/`
    ///
    /// 也可以，但这两个东西的**生命周期语义不同**：
    ///
    /// | 目录 | 装什么 | 换掉它 = ? |
    /// |---|---|---|
    /// | `profiles/<agent>/` | memory.redb、persona | **换人** |
    /// | `browser/<agent>/` | 浏览器登录态 | **还是同一个人，只是要重登** |
    ///
    /// ⇒ 分开放，将来「重登一次」不必碰本体（本体里有 redb 文件锁，
    /// 动它会打断正在跑的 agent）。
    ///
    /// # ⚠️ 绝不能放 `output`（`~/Documents/legion_home/workspace/`）
    ///
    /// 那是 **cwd** —— agent 所有工具的默认作用目标。一次 `git clean -fdx`
    /// / `rm -rf *` 就把登录态删了。**这不是小概率，那正是它干活的地方。**
    pub fn browser_profile(&self, agent: &str) -> PathBuf {
        self.data.join("browser").join(agent)
    }

    /// 所有浏览器 profile 的**根目录**（`~/.legion/browser/`）。
    ///
    /// 用途：启动时扫一遍有没有上一回剩下的孤儿（[`crate::browser::reclaim`]）。
    /// 跟 [`Self::browser_profile`] 是父子关系 —— 只改一个会漂。
    pub fn browser_root(&self) -> PathBuf {
        self.data.join("browser")
    }

    /// 构建产物（node_modules / target）—— **不是资产**，可清理
    pub fn build_dir(&self, agent: &str) -> PathBuf {
        self.data.join("build").join(agent)
    }

    /// 会话附件 —— 某个会话的**副产品**，不跟着用户文档走（学 DSH）
    pub fn attachments(&self) -> PathBuf {
        self.data.join("attachments")
    }

    /// 定时任务脚本
    pub fn cron(&self) -> PathBuf {
        self.data.join("cron")
    }

    /// ⭐ **侧载 MCP 配置目录**（`~/.legion/mcp/`）—— 一个 server 一个 `.toml`。
    ///
    /// ## 位置：`~/.legion`，跟 `profiles/` 平级
    ///
    /// ⚠️ **先纠正一个容易搞反的分层**（2026-11-03 煊定的口径）：
    ///
    /// | 目录 | 是什么 | 卸载时 |
    /// |---|---|---|
    /// | `~/.legion/` | **本体 + 用户资产**（`profiles/` 记忆、`legion.db` 聊天记录、配置） | **不删** —— 里面是 agent 的人格 |
    /// | `~/Documents/legion_home/` | **agent 的合租房**：默认工作区，拉粑粑的地方 | 也不删，但丢了不心疼 |
    ///
    /// **MCP 配置属于用户资产**：用户自己装、自己试、留下的都是自己满意的，
    /// 而且 `[env]` 里带 token。⇒ 跟 `profiles/` 同住 `~/.legion`。
    ///
    /// ⚠️ **不配放 `legion_home`** —— 那是 agent 的产出区（工作产物），
    /// 不是「平台怎么连外部服务」的注册表。两者混了，就会变成
    /// 「清理工作区把配置一起清了」。
    ///
    /// 位置判断也跟同类应用一致：workbuddy 用 `~/.workbuddy/`、
    /// Claude Code 用 `~/.claude.json` —— 都是 **home 下的隐藏路径**。
    ///
    /// ## ⚠️ 为什么不叫 `mcp.json`
    ///
    /// 一个 server 一个文件 —— 删/改永远不碰别人的配置。
    /// 单文件全量写在 workbuddy 上静默吃掉过用户的 tdesign（2026-11-03 实证）。
    ///
    /// ## ⚠️ 已知的遗留（不属于本函数）
    ///
    /// `~/.legion/` 现在把**垃圾**（`logs/`、`legion.db.bak-*` 一堆历史备份）
    /// 和**资产**（`profiles/`、`legion.db`）平级摆着 —— 这才是
    /// 「data 目录该放什么还不确定」的真正来源。清理策略是另一件事，别在这加层。
    pub fn mcp(&self) -> PathBuf {
        self.data.join("mcp")
    }

    /// ⭐⭐ **某个 agent 的私有 MCP 配置目录**（`~/.legion/profiles/<agent>/mcp/`）。
    ///
    /// # 为什么私有 MCP 要单独一个目录（#465，2026-11-13 t2 实测提出）
    ///
    /// 之前公共和私人都平铺在 [`Self::mcp`] 里，靠文件名区分归属。代价是**靠自觉**：
    ///
    /// ```text
    /// ~/.legion/mcp/gitea.toml       ← 谁都能装一个同名 id，直接覆盖
    /// ~/.legion/mcp/mygitea.toml     ← 文件名看不出 owner
    /// ```
    ///
    /// 两个真实问题：
    ///
    /// | # | 问题 | 后果 |
    /// |---|---|---|
    /// | ① | **同 id install 会覆盖** | t2 装 `id=gitea` ⇒ kill 掉公共 gitea 的进程 + 覆盖配置 + owner 变 t2 |
    /// | ② | **生命周期不跟 agent** | agent 删了，它的配置和里面的 secret 引用留在原地 = 一个无主凭证 |
    ///
    /// ## ⚠️ 这**不是**安全边界
    ///
    /// 同一 uid + 文件 644 ⇒ 换个路径**拦不住**任何 agent（t1 实测能 `cat` t2 的 secret）。
    /// 真正拦越权的是代码里的 owner 检查（install / attach / remove）。
    ///
    /// ⇒ **判据：「放哪里」不是权限问题，是命名空间和生命周期问题。**
    ///    别拿「安全」当这条改动的理由 —— 那个理由是错的。
    pub fn profile_mcp(&self, agent: &str) -> PathBuf {
        self.profile(agent).join("mcp")
    }

    /// ⭐ **hub 缓存目录**（`~/.legion/mcp/hub-cache/`）—— 一个源一个 `<source-id>.json`。
    ///
    /// ## 为什么是「源的缓存」而不是「一张大表」
    ///
    /// 判据：**一个源挂了不该让另一个源的缓存失效。** 一个大文件里混着所有源，
    /// 任何一次写都要重写全部 —— 写到一半崩了，整批缓存全丢（含那些本来好的源）。
    ///
    /// ## ⚠️ 为什么放 `~/.legion` 而不是 `localStorage`
    ///
    /// ① 可能含**内网地址**（企业 registry 的 URL 不该进前端可读的跨页存储）
    /// ② 跟用户数据同类，该跟着 `~/.legion` 走（`LEGION_HOME` 隔离才管得住）
    ///
    /// ## ⚠️ 缓存是「③ 可重建的」，不是资产
    ///
    /// 删了能重新拉 —— 但**它跟 `mcp/*.toml` 同在 `mcp/` 下**，所以清理时
    /// 必须按子目录区分（`hub-cache/` 可删，`*.toml` 不可删）。
    pub fn hub_cache(&self) -> PathBuf {
        self.mcp().join("hub-cache")
    }

    /// ⭐ **订阅源列表**（`~/.legion/registries.toml`）—— 用户资产，卸载不删。
    ///
    /// ## 为什么是 `registries.toml` 而不是 `mcp/registries.toml`
    ///
    /// 它不是「某个 MCP server 的配置」，是**平台级的偏好**（跟 `hotkeys.json` /
    /// `preferences.json` 同级）。放进 `mcp/` 会被 `load_from_dir` 的
    /// `.toml` 前缀扫到 —— 那不是 server 配置，扫进去会当成坏配置报错。
    ///
    /// ⚠️ 这条不是洁癖：`mcp/*.toml` 的「文件名 = server id」是**注册表的键**，
    /// 多一个非 server 的 toml 进去，`failed` 列表里就永远挂一条。
    pub fn registries(&self) -> PathBuf {
        self.data.join("registries.toml")
    }

    /// ⭐⭐ **模型供应商目录**（`~/.legion/providers.toml`）—— #487。
    ///
    /// # 为什么住 `~/.legion/`（物业层）而不是 `profiles/<id>/`
    ///
    /// 凭据是**物业的东西**，不是房间的（`credentials.rs` 那条判据）。
    /// `profiles/<id>/` 里 agent 用 read 工具能读自己的房间 ——
    /// key 放那儿就是「把 key 塞进 agent 能读的文件」。
    ///
    /// # ⚠️ 这个文件里有没有真 key：**两种写法都行**（#630）
    ///
    /// | 写法 | 真值在哪 | 代价 |
    /// |---|---|---|
    /// | `api_key_secret = "名字"` | `~/.legion/secrets/<名字>`（600） | 要开 shell 建个文件 |
    /// | `api_key = "sk-..."` | **就在这个文件里** | 文件被误传 / 贴进 issue / 进了备份 ⇒ 漏 key |
    ///
    /// ⇒ 两者**只能二选一**（两个都写 `validate` 报错）。
    ///    选 `api_key_secret` 的，泄漏的只是「你有哪些 provider」；
    ///    选 `api_key` 的，那一层是明确接受的取舍。
    ///
    /// ⚠️ 但**日志那一层不变**：两种写法都不允许 key 出现在 `{:?}` 里 ——
    ///    靠 [`crate::providers::ProviderEntry`] 的手写 `Debug`。
    pub fn providers(&self) -> PathBuf {
        self.data.join("providers.toml")
    }

    /// ⭐⭐ **MCP 开关状态**（`~/.legion/mcp-state.json`）—— #473 / S2 修订。
    ///
    /// # 为什么不跟 `mcp/<id>.toml` 同居
    ///
    /// 1. **放不进 `mcp/`**：那个目录的 `.toml` 被 `load_from_dir` 逐个当 server 配置扫，
    ///    多一个非 server 文件进去，`failed` 列表里就永远挂一条（跟 [`Self::registries`] 同理）。
    /// 2. **它跟配置的「起源」不同**：配置是 `install` 写的一次性产物，
    ///    状态是人点开关的高频偏好。高频的东西不该去重写低频的文件
    ///    ——「为了记一个 bool 而重写整份配置」那天直接漏了一个 admin token。
    ///
    /// ⇒ 与 `registries.toml` 同级（平台级偏好），不在 `secrets/` 里（它装不下凭据）。
    pub fn mcp_state(&self) -> PathBuf {
        self.data.join("mcp-state.json")
    }

    /// ⭐ **回收站**（`<数据根>/trash/`）—— 删掉的东西先来这儿，不是直接 `rm`。
    ///
    /// ## 为什么它是个「根」而不是各自的子目录
    ///
    /// 现在有两类东西会进来，各自的子目录分开：
    ///
    /// | 子目录 | 谁写的 | 里面是什么 |
    /// |---|---|---|
    /// | `trash/profiles/` | `fs_profile_store::delete` | 整个 agent 目录 |
    /// | `trash/mcp/` | `mcp::install::remove` | 一份 server 配置 |
    ///
    /// ⚠️ **这个位置不能挪进 `mcp/` 或 `profiles/` 里面**：那两个目录是
    /// 「扫子项 = 一个实体」的语义（`scan_all` / `profiles().read_dir`），
    /// 回收站放进去会让被删的东西**继续出现在列表里**。
    /// 放外面是**结构上就扫不到**，比「记得过滤」可靠 —— 那条理由跟
    /// `fs_profile_store` 里选同一个位置时一字不差。
    pub fn trash(&self) -> PathBuf {
        self.data.join("trash")
    }

    /// ⭐ **秘密目录**（`~/.legion/secrets/`）—— `${secret:名字}` 的真值住这儿。
    ///
    /// ## 为什么跟 `mcp/` 分开
    ///
    /// | 文件 | 内容 | 会不会被分享出去 |
    /// |---|---|---|
    /// | `~/.legion/mcp/*.toml` | 配置 + **只有 `${secret:名字}` 引用** | 会（贴 issue / 发给同事 / 提交进 git） |
    /// | `~/.legion/secrets/<名字>` | **真值** | 不该 |
    ///
    /// ⇒ 判据：**配置可以到处飞，真值只留在原地**。两者混在一起时，
    /// 任何一次「把这行配置贴出去」都会顺手漏一个 token。
    ///
    /// ⚠️ **v1 不加密**（2026-11-10 煊拍）：加密防的是「密文被单独复制走」，
    /// 而这些威胁（跨机分发 / `.legion` 整体上云）现在还不存在。
    /// 有观测到再上 —— 别为没到来的问题买单。
    pub fn secrets(&self) -> PathBuf {
        self.data.join("secrets")
    }

    /// ⭐ **开发凭据文件**（`.env`）—— 打包版与 dev 各读各的（issue #30）。
    ///
    /// # 它解决什么
    ///
    /// `FakeAccount` 以前靠 **`CARGO_MANIFEST_DIR`** 往上找 `.env`。
    /// 而 `CARGO_MANIFEST_DIR` 是 **编译期写死的、构建机上的绝对路径** ——
    /// dmg 装到别人机器上，那个路径根本不存在。
    ///
    /// ⇒ 现在能 work，靠的是「**打包机 == 开发机 == 用户的机器**」这个巧合。
    /// 一旦真发给别人，就是「装上了、点不动、日志里一个看不懂的错」。
    ///
    /// # 两张表
    ///
    /// | 构建 | 读哪里 | 为什么 |
    /// |---|---|---|
    /// | **dev**（`cargo tauri dev`） | `<workspace>/.env` | 开发者的机器上就在仓库里，方便改 |
    /// | **打包版** | `~/.legion/.env` | 跟 `secrets/` 同住一层：**凭据归一处** |
    ///
    /// ⚠️ **`dev` 不是 `cfg!(debug_assertions)`**。
    /// 它由调用方从 tauri 的 `cfg!(dev)` 传进来 —— 那个 flag 才真正区分
    /// 「`tauri dev` / `tauri build --debug` / `tauri build`」。
    /// 用 `debug_assertions` 会把「打包一份 debug 包给用户调」误判成开发态。
    ///
    /// ⚠️ **判定不进这个函数**（这里是纯计算）：`paths.rs` 不依赖 tauri 是铁律，
    /// 而这个文件也**不读环境变量**。谁调就谁把自己的构建类型传进来。
    ///
    /// ## ⚠️ dev 的路径怎么算出来的
    ///
    /// 用 **`CARGO_MANIFEST_DIR`**（编译期常量，本 crate 的目录）往上两级：
    ///
    /// ```text
    /// <ws>/crates/legion-core      ← CARGO_MANIFEST_DIR
    /// <ws>/crates
    /// <ws>                         ← 要回到这
    /// ```
    ///
    /// ⚠️ **dev 用 `CARGO_MANIFEST_DIR` 是正当的，打包版不行** —— 这两件事
    /// 不一样：
    ///
    /// | | 它在说什么 |
    /// |---|---|
    /// | dev | “源码就在本机” —— 这本来就是 dev 的定义 |
    /// | 打包版 | “源码在本机” **不成立** —— 用户拿到的是 dmg |
    ///
    /// 所以说「`CARGO_MANIFEST_DIR` 靠不住」不够准 —— 准确的说法是：
    /// **它只对 dev 成立，而以前它被用在了两条路上。**
    ///
    /// ⚠️ `env!` 是**编译期常量**，不依赖框架、不读环境 —— 不破这个文件的规矩。
    ///
    /// ⚠️ 算出来的文件**存不存在不归这里管** —— 这里是纯计算，
    /// `exists()` 是 IO。调用方拿着路径去读，读不到再报错。
    pub fn credentials_env(&self, dev: bool) -> PathBuf {
        if dev {
            // `<ws>/crates/legion-core` 往上两级 = workspace 根
            //
            // ⚠️ 不写死 `../..` 字符串，也不靠 `data` 反推：
            //    `data` 默认是 `~/.legion`（不跟源码同住），
            //    而 `LEGION_HOME` 可以把它指到任何地方 ⇒ 从它推不出源码路径。
            //    （我第一版就是拿 `data` 往上数了两级 —— 在 macOS 上会落到
            //     `/Users/`。**算错了而且会静默用一个不存在的路径**。）
            let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            crate_dir
                .ancestors()
                .nth(2)
                .map(|p| p.join(".env"))
                .unwrap_or_else(|| crate_dir.join(".env"))
        } else {
            // ⚠️ 跟 `secrets/` 同一层：凭据的东西住一起，别一个在 `~/.legion/.env`
            //    一个在 `~/.legion/secrets/x` —— 那样找 token 要跑两个地方。
            self.data.join(".env")
        }
    }

    /// ⭐ 日志目录（`~/.legion/logs`）。
    ///
    /// ⚠️ **必须落在 `~/.legion`，不能落 `~/Documents/legion_home`** ——
    /// 后者是 OneDrive 同步目录：①会触发云同步 ②会产生同步冲突
    /// ③可能把日志里的路径/token 传到云上。
    ///
    /// ⚠️ 日志是**垃圾**（卸载后不会想念），但它跟资产同住 `~/.legion` ——
    /// 因为「不进云同步」这条比「是不是资产」更硬（见上）。
    ///
    /// ⚠️ 别把它理解成「`~/.legion` = 垃圾区」—— 那棵树里主要是**资产**。
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }

    // ─────────── agent 的合租房（~/Documents/legion_home）───────────

    /// ⭐ 资料库（公共区，用户和所有 agent 共用）
    pub fn library(&self) -> PathBuf {
        self.output.join("library")
    }

    /// ⭐ agent 的家 —— **cwd 在这**，随便搞
    pub fn workspace(&self, agent: &str) -> PathBuf {
        self.output.join("workspace").join(agent)
    }

    /// Skills 目录（用户自己往里放技能）—— `~/.legion/skills`
    ///
    /// ## 为什么在 `data` 而不是 `output`（#763，2026-11-22 煊拍板）
    ///
    /// 判据是本文件自己的「**身份 vs 产出**」（见文件头行 24-27）：
    /// skill **不是产出** —— 它是从踩坑里长出来的知识，丢了要人天重写。
    /// 用户装的 skill（agent 自己搜完放进去的也一样）是**用户配过的东西**，
    /// 跟 `profiles/` 同一层，不该落在「随便搞、丢了不心疼」的产出区。
    ///
    /// ⚠️ 换根时目录里已经有 43 本 / 11.36 MB —— 那是一次**真迁移**，
    /// 不是改一行常量。旧根 `~/Documents/legion_home/skills` 里的东西
    /// 需要人工搬过去（不写迁移代码：一次性动作，写成函数反而多一份会过期的东西）。
    pub fn skills(&self) -> PathBuf {
        skills_root_in(&self.data)
    }

    // ─────────── 造目录（显式动作）───────────

    /// ⭐ 确保**某个 agent 的家**存在（幂等）—— `~/Documents/legion_home/workspace/<agent>/`
    ///
    /// ## 为什么单独一个入口
    ///
    /// [`Self::ensure_dirs`] 明确**不建 agent 的子目录**（「那些由创建 agent 那个动作负责」）。
    /// 但 `read` / `write` / `bash` 需要一个真实存在的 cwd，否则第一个 `bash` 就报 `no_cwd`。
    ///
    /// ⇒ 这是「创建 agent」那个动作该调的一个幂等补全，不是「算路径」的一部分
    ///   （算路径仍然只有 [`Self::workspace`] 一处）。
    ///
    /// ⚠️ 只建**家**，不建**本体** —— 本体由 `FsProfileStore::create` 负责，
    /// 两者的语义不同（家是干活的地方，本体是命门）。
    pub fn ensure_agent_workspace(&self, agent: &str) -> std::io::Result<PathBuf> {
        let dir = self.workspace(agent);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// 把「这层该有的目录」建出来（幂等）。
    ///
    /// ⚠️ **不建 agent 的子目录** —— 那些由「创建 agent」那个动作负责。
    /// 这里只保证骨架存在（第一次启动时调用一次）。
    ///
    /// ⚠️ 也**不建** `build/`（构建产物目录按需建，省得空着）。
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        for dir in [
            self.data.clone(),
            self.profiles(),
            self.attachments(),
            self.cron(),
            self.logs(),
            self.output.clone(),
            self.library(),
            self.skills(),
            self.output.join("workspace"),
        ] {
            std::fs::create_dir_all(&dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> Roots {
        Roots::from_home(Path::new("/home/tester"))
    }

    #[test]
    fn two_trees_from_home() {
        let r = roots();
        assert_eq!(r.data(), Path::new("/home/tester/.legion"));
        assert_eq!(r.output(), Path::new("/home/tester/Documents/legion_home"));
    }

    // ─────────── #1034：skills 换根遗漏的迁移检测 ───────────

    /// 造 `n` 本「顶层含 `SKILL.md`」的目录（模拟真 skill）。
    fn bench_skills(root: &Path, n: usize) {
        std::fs::create_dir_all(root).unwrap();
        for i in 0..n {
            let d = root.join(format!("skill-{i}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        }
    }

    /// 正向：旧根有货（2 本）、新根空 ⇒ 报，且报的是旧根绝对路径 + 真切的本数。
    ///
    /// ⚠️ 这里断言 **root 是旧根**，不只是「返回了 Some」—— 日志里要把路径给人看，
    ///    回一个空路径或新根路径的实现在只看 `is_some()` 的测试下也是绿的。
    #[test]
    fn stale_skills_reported_when_legacy_has_and_new_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("legion");
        let output = tmp.path().join("legion_home");
        bench_skills(&legacy_skills_root(&output), 2);
        std::fs::create_dir_all(skills_root_in(&data)).unwrap();

        let got = stale_skills_root(&data, &output).expect("旧有货/新空 —— 应该报");
        assert_eq!(got.count, 2);
        assert_eq!(got.root, legacy_skills_root(&output));
        assert_eq!(got.root, output.join("skills"));
    }

    /// 反向 1：两边都有 ⇒ 不报（用户自己搬过、只是没删旧的，再 warn 就是噪音）。
    #[test]
    fn stale_skills_silent_when_both_roots_have_skills() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("legion");
        let output = tmp.path().join("legion_home");
        bench_skills(&legacy_skills_root(&output), 2);
        bench_skills(&skills_root_in(&data), 1);

        assert!(stale_skills_root(&data, &output).is_none());
    }

    /// 反向 2：旧根不存在 ⇒ 不报（新装机器是常态）。
    #[test]
    fn stale_skills_silent_when_legacy_root_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("legion");
        let output = tmp.path().join("legion_home");
        std::fs::create_dir_all(skills_root_in(&data)).unwrap();

        assert!(stale_skills_root(&data, &output).is_none());
    }

    /// 反向 3：旧根有目录但**没一本有 `SKILL.md`** ⇒ 不报。
    ///
    /// 这条拦的是「把『旧根非空』当成判据」 —— `logs/`、`workspace/` 这类
    /// 空壳目录也会让旧根非空，而它们跟 skill 一点关系都没有。
    #[test]
    fn stale_skills_silent_when_legacy_dir_has_no_skill_md() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("legion");
        let output = tmp.path().join("legion_home");
        let legacy = legacy_skills_root(&output);
        std::fs::create_dir_all(legacy.join("not-a-skill")).unwrap();
        std::fs::write(legacy.join("not-a-skill").join("README.md"), "x").unwrap();

        assert!(stale_skills_root(&data, &output).is_none());
    }

    // ─────── 日志那一层：不测它 = 重演「没人知道」那个病 ───────

    /// 最小事件捕获层：只记 `(level, message+字段串)`。
    ///
    /// ⚠️ 手写而不是用 `tracing_subscriber::fmt` —— 本 crate 的
    ///    `tracing-subscriber` 只开了 `registry` feature（没有 `fmt`），
    ///    而这里也不需要格式化，只需要「到底有没有发生」。
    #[derive(Clone, Default)]
    struct EventProbe(std::sync::Arc<std::sync::Mutex<Vec<(tracing::Level, String)>>>);

    impl EventProbe {
        fn run<R>(&self, f: impl FnOnce() -> R) -> R {
            use tracing_subscriber::layer::SubscriberExt;
            let sub = tracing_subscriber::registry().with(self.clone());
            tracing::subscriber::with_default(sub, f)
        }

        fn events(&self) -> Vec<(tracing::Level, String)> {
            self.0.lock().unwrap().clone()
        }
    }

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for EventProbe {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct Collect(String);
            impl Collect {
                fn push(&mut self, field: &tracing::field::Field, v: &str) {
                    if field.name() == "message" {
                        self.0 = v.to_string();
                    } else {
                        self.0.push_str(&format!(" {}={v}", field.name()));
                    }
                }
            }
            impl tracing::field::Visit for Collect {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.push(field, &format!("{value:?}"));
                }
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    self.push(field, value);
                }
                fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
                    self.push(field, &value.to_string());
                }
            }
            let mut c = Collect(String::new());
            event.record(&mut c);
            self.0
                .lock()
                .unwrap()
                .push((*event.metadata().level(), c.0));
        }
    }

    /// ✅ 正向：有残留时 **必须真发出一条 WARN**，而且它得说清三件事 ——
    /// 旧根路径、本数、当前根是空的。
    ///
    /// ⚠️ 断言「发了一条」而不是「函数返回 Some」：`stale_skills_root` 已经有
    ///    自己的四条测试，这里守的是**它有没有被真的写进日志** —— 这正是
    ///    #1034 里断掉的那一环（判定对了但没人打日志，等于没有）。
    #[test]
    fn log_skills_root_warns_when_migration_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = Roots::from_home(tmp.path());
        bench_skills(&legacy_skills_root(roots.output()), 3);
        std::fs::create_dir_all(skills_root_in(roots.data())).unwrap();

        let probe = EventProbe::default();
        probe.run(|| log_skills_root(&roots));
        let ev = probe.events();

        let infos: Vec<_> = ev
            .iter()
            .filter(|(l, _)| *l == tracing::Level::INFO)
            .collect();
        let warns: Vec<_> = ev
            .iter()
            .filter(|(l, _)| *l == tracing::Level::WARN)
            .collect();
        assert_eq!(infos.len(), 1, "常态那行 info 应该只有一条：{ev:?}");
        assert!(
            infos[0].1.contains(&roots.data().display().to_string()),
            "info 得报当前根：{ev:?}"
        );
        assert_eq!(warns.len(), 1, "有残留时应当且只当一条 warn：{ev:?}");
        let w = &warns[0].1;
        assert!(
            w.contains(&legacy_skills_root(roots.output()).display().to_string()),
            "warn 得带上旧根绝对路径（人要靠它去搬）：{w}"
        );
        assert!(w.contains("legacy_count=3"), "warn 得报本数：{w}");
        assert!(w.contains("3 本"), "正文里也得能读出本数：{w}");
    }

    /// ✅ 反向：新根里已经有 skill ⇒ **一条 warn 都不该有**（只有 info）。
    ///
    /// 这条与 `stale_skills_silent_when_both_roots_have_skills` 不同 ——
    /// 它守的是「日志层没自作主张地一直叫」。
    #[test]
    fn log_skills_root_is_quiet_when_migration_already_done() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = Roots::from_home(tmp.path());
        bench_skills(&legacy_skills_root(roots.output()), 3);
        bench_skills(&skills_root_in(roots.data()), 2);

        let probe = EventProbe::default();
        probe.run(|| log_skills_root(&roots));
        let ev = probe.events();

        assert!(
            ev.iter().all(|(l, _)| *l != tracing::Level::WARN),
            "搬过的机器不该被 warn：{ev:?}"
        );
    }

    #[test]
    fn machine_assets_live_under_data_root() {
        let r = roots();
        assert_eq!(r.legion_db(), Path::new("/home/tester/.legion/legion.db"));
        assert_eq!(r.profiles(), Path::new("/home/tester/.legion/profiles"));
        assert_eq!(
            r.profile("adai"),
            Path::new("/home/tester/.legion/profiles/adai")
        );
        assert_eq!(
            r.build_dir("adai"),
            Path::new("/home/tester/.legion/build/adai")
        );
        assert_eq!(
            r.attachments(),
            Path::new("/home/tester/.legion/attachments")
        );
        assert_eq!(r.cron(), Path::new("/home/tester/.legion/cron"));
        assert_eq!(r.logs(), Path::new("/home/tester/.legion/logs"));
    }

    // ============ `LEGION_HOME` 覆盖（issue #30）============

    /// 设了覆盖 ⇒ **数据根搬家，产出区不动**。
    ///
    /// 这就是「身份 vs 产出」这条判据在代码里的样子：
    /// 记忆/人格隔离（能跑破坏性测试），工作区不隔离（同一个 agent 的家只有一间）。
    #[test]
    fn data_override_moves_only_the_identity_tree() {
        let r = Roots::from_home_with_data(
            Path::new("/home/tester"),
            Some(Path::new("/tmp/legion-dev")),
        );

        // 数据根（身份）⇒ 搬
        assert_eq!(r.data(), Path::new("/tmp/legion-dev"));
        assert_eq!(r.legion_db(), Path::new("/tmp/legion-dev/legion.db"));
        assert_eq!(r.profiles(), Path::new("/tmp/legion-dev/profiles"));
        assert_eq!(
            r.profile("adai"),
            Path::new("/tmp/legion-dev/profiles/adai")
        );
        assert_eq!(r.mcp(), Path::new("/tmp/legion-dev/mcp"));

        // 产出区 ⇒ 不搬（这是**有意的**，不是漏了）
        assert_eq!(r.output(), Path::new("/home/tester/Documents/legion_home"));
        assert_eq!(
            r.workspace("adai"),
            Path::new("/home/tester/Documents/legion_home/workspace/adai")
        );
    }

    /// 不设覆盖 ⇒ 跟 `from_home` **一模一样**（默认行为不许变）。
    #[test]
    fn no_override_is_identical_to_from_home() {
        let home = Path::new("/home/tester");
        assert_eq!(
            Roots::from_home_with_data(home, None),
            Roots::from_home(home)
        );
    }

    /// ⚠️ 覆盖值必须**原样使用**，不许再拼 `.legion`。
    ///
    /// 判据：`LEGION_HOME=/tmp/x` 的意思是「数据根**就是** /tmp/x」，
    /// 不是「家目录是 /tmp/x」。搞混了会得到 `/tmp/x/.legion` ——
    /// 也能跑，所以**不会报错**，只会让人找不到自己的数据。
    #[test]
    fn override_is_the_data_root_itself_not_a_home() {
        let r = Roots::from_home_with_data(Path::new("/home/t"), Some(Path::new("/tmp/x")));
        assert_eq!(r.data(), Path::new("/tmp/x"));
        assert_ne!(r.data(), Path::new("/tmp/x/.legion"));
    }

    #[test]
    fn logs_never_live_in_the_synced_output_tree() {
        // 日志会被写得很勤、可能含路径/token ⇒ 绝不能进 OneDrive 同步目录
        let r = roots();
        assert!(r.logs().starts_with(r.data()));
        assert!(!r.logs().starts_with(r.output()));
    }

    /// ⚠️⚠️ **agent 合租房不能叫 `legion`**（2026-10-26 踩过，用测试钉死）。
    ///
    /// 开发时源码仓库恰好就在 `~/Documents/legion` —— 如果数据目录也叫
    /// `legion`，两者就是**同一个目录** ⇒ `git clean -fdx` / `rm -rf`
    /// 会连用户数据（agent 的家、资料库）一起删。
    ///
    /// ⇒ 判据：**产品的数据目录不要用产品名本身**。
    #[test]
    fn user_assets_dir_must_not_be_named_after_the_product() {
        let r = Roots::from_home(Path::new("/home/tester"));
        let name = r.output().file_name().unwrap().to_string_lossy();

        assert_ne!(
            name, "legion",
            "⚠️ 数据目录叫 `legion` 会跟源码仓库撞同一个目录 —— \
             开发时 `git clean -fdx` 会连用户数据一起删。改叫 `legion_home`。"
        );
        assert_eq!(name, "legion_home", "数据目录名是约定，别随手改");
    }

    #[test]
    fn user_assets_live_under_output() {
        let r = roots();
        assert_eq!(
            r.library(),
            Path::new("/home/tester/Documents/legion_home/library")
        );
        assert_eq!(
            r.workspace("adai"),
            Path::new("/home/tester/Documents/legion_home/workspace/adai")
        );
    }

    /// ⭐ 换根断言（#763 判据 2）—— 钉的是**路径值**，不是 `is_dir()`。
    ///
    /// ## ⚠️ 为什么必须单独一条
    ///
    /// `ensure_dirs()` 之后 `skills().is_dir()` 恒为真 —— 空目录也过，
    /// 而且它以前住在 `output` 下时也是过的。**「目录存在」证明不了「换根成功」**。
    /// 这条量的是值本身，外加一条反向断言（不许退回旧根）。
    #[test]
    fn skills_live_under_data_not_output() {
        let r = roots();
        assert_eq!(
            r.skills(),
            Path::new("/home/tester/.legion/skills"),
            "#763：「装进来的技能」是用户配过的东西（身份那棵树），不是产出"
        );
        assert_ne!(
            r.skills(),
            r.output().join("skills"),
            "#763：别退回 `legion_home/skills` —— 那是「丢了不心疼」的产出区"
        );
    }

    /// `~/.agents/skills` 在**家目录**下 —— 那是 `npx skills` 的全局安装位置（#4）。
    ///
    /// ⚠️ 钉死绝对的路径值，**不是** `is_dir()`：「目录存不存在」取决于跑测机
    /// 装没装 npx skills，拿它当判据就是一条环境相关性测试。
    #[test]
    fn agents_shelf_lives_under_home_not_under_data() {
        let p = agents_skills_root_in(Path::new("/home/tester"));
        assert_eq!(
            p,
            Path::new("/home/tester/.agents/skills"),
            "#4：生态架是家目录下的 .agents/skills（npx skills 的位置）"
        );
        assert!(
            !p.to_string_lossy().contains(".legion"),
            "生态架不属于 legion —— 别把它放到 `~/.legion` 下：{p:?}"
        );
    }

    #[test]
    fn agent_isolation_is_just_a_different_path() {
        // 这层的全部"隔离机制"就是这个：同一个函数，换个名字
        let r = roots();
        assert_ne!(r.workspace("adai"), r.workspace("xiaoyue"));
        assert_ne!(r.profile("adai"), r.profile("xiaoyue"));
        assert!(r.workspace("adai").ends_with("workspace/adai"));
    }

    #[test]
    fn build_and_workspace_are_different_trees() {
        // v5 那条纪律：产出（Documents）vs 中间产物（~/.legion）
        let r = roots();
        assert!(r.workspace("adai").starts_with(r.output()));
        assert!(r.build_dir("adai").starts_with(r.data()));
        assert_ne!(r.workspace("adai"), r.build_dir("adai"));
    }

    #[test]
    fn paths_are_pure_no_filesystem_touched() {
        // 算路径不该产生任何目录（临时根根本不存在）
        //
        // ⚠️ **名字必须唯一**（#697）：原来是一个固定名。它的断言是
        //    「`tmp` 不存在」—— 前提靠「全世界没人用过这个名字」撑着。
        //    一旦 `%TEMP%` 里真有一份残留（上一轮测试挂了、或者别人手工建的），
        //    这条就**永远红**；而如果有人先 `remove_dir_all` 再跑，又会隐掉真问题。
        //    把唯一性交给构造，前提就不再靠运气。
        let tmp = std::env::temp_dir().join(format!(
            "legion-paths-purity-nonexistent-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        let r = Roots::new(&tmp, &tmp);
        let _ = r.legion_db();
        let _ = r.workspace("nobody");
        assert!(!tmp.exists(), "算路径不应该创建目录");
    }

    #[test]
    fn ensure_dirs_creates_skeleton_only() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let r = Roots::from_home(home);
        r.ensure_dirs().unwrap();

        assert!(r.data().is_dir());
        assert!(r.profiles().is_dir());
        assert!(r.library().is_dir());
        // ⚠️ 这条只能证明「建了」，不能证明「建在哪」—— 证明换根的是
        //    `skills_live_under_data_not_output`。
        assert!(r.skills().is_dir());
        assert!(
            r.data().join("skills").is_dir(),
            "#763：skills 应该建在 data 下"
        );
        assert!(r.output().join("workspace").is_dir());

        // 不建 agent 的子目录，也不建 build/
        assert!(!r.profile("adai").exists());
        assert!(!r.output().join("workspace").join("adai").exists());
        assert!(!r.data().join("build").exists());

        // 幂等
        r.ensure_dirs().unwrap();
    }

    // ============ 家目录探测（issue #507）============

    /// 假环境 —— **不碰真环境变量**（`set_var` 在 Rust 2024 是 unsafe，
    /// 且多线程测试里会互相踩）。
    fn fake_env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |k| {
            owned
                .iter()
                .find(|(name, _)| name == k)
                .map(|(_, v)| std::ffi::OsString::from(v))
        }
    }

    /// ⭐ **取不到家目录 ⇒ Err，不是 `"."`**。
    ///
    /// 这条守着 issue #507 的根因：旧版 `unwrap_or_else(|| ".")` 在 Windows 上
    /// 不是兜底而是默认路径（从资源管理器双击启动的 GUI 进程 cwd = exe 目录）
    /// ⇒ 数据落到安装目录，不报错、能跑、用户永远不知道。
    #[test]
    fn no_home_at_all_is_an_error_not_a_relative_path() {
        let err = home_from(&fake_env(&[])).expect_err("一个变量都没有时必须报错");
        // 错误里得说清「试过哪些」—— 否则查不出来是哪一种情况
        assert!(err.tried.contains(&"HOME"), "错误里要带上试过的变量：{err}");
        assert!(err.to_string().contains("家目录"));
    }

    /// ⭐ **相对路径不算数** —— 继续试下一个，全都相对 ⇒ Err。
    ///
    /// 判据：相对路径会随 cwd 漂，落到哪个库不确定，而且看起来都正常。
    #[test]
    fn relative_home_is_rejected() {
        let err = home_from(&fake_env(&[("HOME", ".")]))
            .expect_err("`HOME=.` 必须被拒，这正是 #507 那条链的终点");
        assert!(err.tried.contains(&"HOME"));
    }

    /// 造一个**平台无关的绝对路径**。
    ///
    /// ⚠️ 测试里**不能写死** `/home/x` —— Windows 上 `Path::is_absolute()` 对它
    /// 返回 **false**（有 root 没 prefix），那会让这几条测试在 Windows CI 上必红。
    /// 这正是本 issue 要修的那个陷阱本身，测试不能自己踩进去。
    fn abs_path(leaf: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!(r"C:\{leaf}"))
        } else {
            PathBuf::from(format!("/{leaf}"))
        }
    }

    #[test]
    fn absolute_home_is_used_as_is() {
        let p = abs_path("home/tester");
        let home = home_from(&fake_env(&[("HOME", p.to_str().unwrap())])).unwrap();
        assert_eq!(home, p);
    }

    /// Unix 上 `USERPROFILE` 不参与 —— 免得有人在 Mac 上设了它就把家目录弄歪。
    #[cfg(unix)]
    #[test]
    fn unix_ignores_userprofile() {
        let err = home_from(&fake_env(&[("USERPROFILE", "/home/other")]))
            .expect_err("unix 不该认 USERPROFILE");
        assert_eq!(err.tried, vec!["HOME"]);
    }

    /// Windows 顺序：`USERPROFILE` → `HOMEDRIVE`+`HOMEPATH` → `HOME`。
    ///
    /// ⚠️ `HOME` 排最后是**有意的**：Windows 上它不是标准变量，只有 MSYS 会补，
    /// 而补出来的是 `/c/Users/x` 这种 POSIX 形式（`is_absolute()` 为 false）。
    #[cfg(windows)]
    #[test]
    fn windows_prefers_userprofile_over_home() {
        let home = home_from(&fake_env(&[
            ("USERPROFILE", r"C:\Users\tester"),
            ("HOME", "/c/Users/msys"),
        ]))
        .unwrap();
        assert_eq!(home, Path::new(r"C:\Users\tester"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_falls_back_to_drive_plus_path() {
        let home = home_from(&fake_env(&[
            ("HOMEDRIVE", "C:"),
            ("HOMEPATH", r"\Users\tester"),
        ]))
        .unwrap();
        assert_eq!(home, Path::new(r"C:\Users\tester"));
    }

    /// 半套 `HOMEDRIVE` / `HOMEPATH` 不算 —— 缺一不可。
    #[cfg(windows)]
    #[test]
    fn windows_needs_both_drive_and_path() {
        let err = home_from(&fake_env(&[("HOMEDRIVE", "C:")]))
            .expect_err("只有 HOMEDRIVE 时不能当成家目录");
        assert!(err.tried.contains(&"HOMEDRIVE+HOMEPATH"));
    }

    /// ⭐ **跨平台可验的那一半**：顺序机制本身 —— 第一个可用的胜出，
    /// 不可用的（相对路径 / 缺失）跳过继续试，全不行才 Err。
    ///
    /// ⚠️ 路径用 [`abs_path`] 造（平台无关），所以这条在 Windows CI 上也跑。
    /// **验证不了**的是「Windows 路径形态下 `is_absolute` 的边界行为」—— 那部分见
    /// 下面 `#[cfg(windows)]` 那几条。
    #[test]
    fn order_is_respected_first_usable_wins() {
        let order: &[&'static str] = &["FIRST", "SECOND", "THIRD"];
        let second = abs_path("home/second");
        let second_s = second.to_str().unwrap();

        // 第一个不在 ⇒ 用第二个
        let home = home_from_with_order(&fake_env(&[("SECOND", second_s)]), order).unwrap();
        assert_eq!(home, second);

        // 第一在但是相对路径 ⇒ 跳过，用第二个
        let home = home_from_with_order(&fake_env(&[("FIRST", "."), ("SECOND", second_s)]), order)
            .unwrap();
        assert_eq!(home, second);

        // 全都不行 ⇒ Err，且 tried 按顺序全部列出来
        let err = home_from_with_order(&fake_env(&[("FIRST", ".")]), order)
            .expect_err("全部不可用时必须 Err");
        assert_eq!(err.tried, vec!["FIRST", "SECOND", "THIRD"]);
    }

    /// 生产顺序常量本身的形状 —— 不含意外重复。
    #[test]
    fn home_var_orders_are_well_formed() {
        assert_eq!(UNIX_HOME_VARS, &["HOME"]);
        assert_eq!(
            WINDOWS_HOME_VARS,
            &["USERPROFILE", "HOMEDRIVE+HOMEPATH", "HOME"]
        );
        // ⚠️ Windows 上 `HOME` 必须在最后 —— 它是 MSYS 补的 POSIX 形态，最不可信
        assert_eq!(WINDOWS_HOME_VARS.last(), Some(&"HOME"));
    }

    /// ⭐⭐ **回归哨兵（真能红的版本）**：没有家目录时，`detect_from` 必须 **Err**，
    /// 不是返回一个以 `.` 开头的路径。
    ///
    /// ⚠️ 这条测试的来历值得记：最初版本打的是真环境 `Roots::detect()`，
    /// 只断言「非空」—— 旧 bug 的 `"."` 完全满足它，而开发机的 `HOME` 又永远存在，
    /// 于是**负向验证（把 fallback 改回去）它照样绿** ⇒ 它曾经是条假测试。
    ///
    /// 现在打注入式的 `detect_from`，能造出「一个家目录变量都没有」的环境。
    #[test]
    fn detect_from_without_home_is_err_never_a_relative_path() {
        let err =
            Roots::detect_from(&fake_env(&[])).expect_err("没有家目录时必须 Err —— 不能退到 `.`");
        assert!(err.tried.contains(&"HOME"));

        // 同一条链的另一个出口：家目录变量存在但是相对路径（`HOME=.`）
        let err2 =
            Roots::detect_from(&fake_env(&[("HOME", ".")])).expect_err("`HOME=.` 也必须 Err");
        assert!(err2.tried.contains(&"HOME"));
    }

    // ═══════════ 凭据文件（issue #30 · 打包运行时）═══════════

    /// ⭐ **打包版读 `~/.legion/.env`** —— 跟 `secrets/` 同住一层。
    #[test]
    fn packaged_credentials_live_under_data_root() {
        let r = roots();
        assert_eq!(
            r.credentials_env(false),
            Path::new("/home/tester/.legion/.env"),
            "打包版必须从数据根读 —— 跟 secrets/ 同一层"
        );
    }

    /// ⚠️ **它必须跟着 `LEGION_HOME` 走。**
    ///
    /// 这是 CI 要的：paxc 在 workflow 里设 `LEGION_HOME=/tmp/ci`，
    /// 那凭据也得从 `/tmp/ci/.env` 读 —— 否则 CI 会去碰用户真库那边的东西。
    ///
    /// ⚠️ 这条也是「显式 env 优先于任何默认值」的哨兵：
    /// `credentials_env` 里**不许**出现“为了方便”而写死的 `~/.legion`。
    #[test]
    fn packaged_credentials_follow_legion_home() {
        let r = Roots::from_home_with_data(
            Path::new("/home/tester"),
            Some(Path::new("/tmp/ci-legion")),
        );
        assert_eq!(
            r.credentials_env(false),
            Path::new("/tmp/ci-legion/.env"),
            "LEGION_HOME 改了，凭据路径必须跟着改 —— 否则 CI 会读到真库旁边的 .env"
        );
    }

    /// ⭐ **dev 读 workspace 根那个** —— 不是数据根。
    ///
    /// 断言「它以 `/.env` 结尾、而且**不在**数据根下面」——
    /// 不断言完整路径（那是构建机的绝对路径，换台机器就不一样）。
    #[test]
    fn dev_credentials_are_the_workspace_one() {
        let r = roots();
        let dev = r.credentials_env(true);
        assert_eq!(dev.file_name().unwrap(), ".env");
        assert!(
            !dev.starts_with(r.data()),
            "dev 的 .env 不该落在数据根下面（那是打包版的位置），实际：{}",
            dev.display()
        );
        assert!(dev.is_absolute(), "dev 路径该是绝对路径：{}", dev.display());

        // ⚠️⚠️ **这条才是真判据** —— 断言它的父目录**就是 workspace 根**。
        //
        // 只断言「以 .env 结尾 / 不在数据根下」是不够的：我第一版就是这么写的，
        // 然后做负向验证（把算法改成「从 data 往上数两级」）时**测试照样全绿** ——
        // 因为 `/home/.env` 也满足那两条。**形状对不等于算得对。**
        //
        // 判据：「workspace 根下面必须有 `crates/`」。
        // ⚠️ 这不是 IO 偶发依赖：CI 和本机都是从源码构建的，
        //    `CARGO_MANIFEST_DIR` 必然存在 ⇒ 它往上两级的 `crates/` 也必然存在。
        let parent = dev.parent().expect("算了 .env 就该有父目录");
        assert!(
            parent.join("crates").is_dir(),
            "⚠️ dev 的 .env 该在 workspace 根（下面有 crates/），\
             实际父目录：{} —— 算法是不是改成从 data 反推了？",
            parent.display()
        );
    }

    /// ⚠️ **`dev` 不能用 `cfg!(debug_assertions)` 推** —— 这条守的是「谁传这个值」。
    ///
    /// 断言的是**行为差异**：两种构建类型必须算出**不同**的路径。
    /// 相同的话，说明某个分支没生效（比如全走了 else）。
    #[test]
    fn dev_and_packaged_paths_must_differ() {
        let r = roots();
        assert_ne!(
            r.credentials_env(true),
            r.credentials_env(false),
            "⚠️ dev 和打包版算出同一个路径 —— 说明有一条分支是死的"
        );
    }

    /// 真实环境冒烟 —— 开发机 / CI 上 `HOME` 在，应该能正常算出来。
    ///
    /// ⚠️ 这条**不能**当回归哨兵（它只能证明「这台机器的环境是好的」），
    /// 真正守 bug 的是上面那条。
    #[test]
    fn detect_works_in_this_environment() {
        let r = Roots::detect();
        assert!(
            r.data().is_absolute(),
            "数据根必须是绝对路径，拿到：{}",
            r.data().display()
        );
        assert!(
            r.output().is_absolute(),
            "产出根必须是绝对路径，拿到：{}",
            r.output().display()
        );
    }

    // ═══════════════ 测试进程隔离（issue #514）═══════════════

    /// ⭐⭐ **回归哨兵：测试进程永远拿不到真实数据根。**
    ///
    /// 这条守的是「#514 那个洞」。它自己就是判据：
    /// 一旦 `apply_test_isolation` 被拆掉、或 `is_test_process()` 的判据失效，
    /// 这条测试立刻红。
    ///
    /// ⚠️ 它不能断言一个**具体路径** —— 那个路径就是开发机的路径，
    /// 写成常量等于把「开发机长什么样」当契约（换个用户就红）。
    /// 所以断言的是「**不等于真实那个**」。
    #[test]
    fn 测试进程里_detect_绝不落到真实数据根() {
        if !is_test_process() {
            eprintln!("⏭  跳过：不在 cargo test 的 test harness 里（判据是 exe 在 deps/ 下）");
            return;
        }
        if std::env::var_os("LEGION_ALLOW_REAL_HOME").is_some() {
            eprintln!(
                "⏭  跳过：LEGION_ALLOW_REAL_HOME 已设 —— 显式要碰真实数据，保护本来就不该生效"
            );
            return;
        }

        let r = Roots::detect();
        let real_home = home_from(&|k| std::env::var_os(k)).expect("这台机器上应当取得到家目录");
        let real_data = real_home.join(".legion");

        assert_ne!(
            r.data(),
            real_data.as_path(),
            "测试进程拿到了真实数据根 —— 这正是 #514 要堵的洞。\n\
             ~/.legion/profiles/ 里是 agent 的人格和记忆，测试不该碰它。\n\
             拿到：{}",
            r.data().display()
        );

        // 正向：根只能来自「临时目录」或「调用方（CI / gate.sh）指定的 LEGION_HOME」。
        // ⚠️ 这条正向断言很重要：光有 assert_ne 的话，一个 return 了空路径的实现也能过。
        let from_temp = r.data().starts_with(std::env::temp_dir());
        let from_env = std::env::var_os("LEGION_HOME")
            .map(|v| Path::new(&v).is_absolute() && r.data() == Path::new(&v))
            .unwrap_or(false);
        assert!(
            from_temp || from_env,
            "隔离根只能来自临时目录或 LEGION_HOME，实际：{}",
            r.data().display()
        );
    }

    /// **同一个进程里两次 `detect` 必须是同一个根。**
    ///
    /// ⚠️ 这条不是凑数：`Roots::detect()` 在一条测试里会被调多次
    /// （测试自己一次、被测生产函数一次）。两次不同 ⇒ 看着像「写进去的读不出来」，
    /// 而且报错位置跟真因无关 —— 比直接红还费时间。
    #[test]
    fn 检测两次拿到的是同一个根() {
        let a = Roots::detect();
        let b = Roots::detect();
        assert_eq!(a.data(), b.data(), "两次 detect 的数据根必须一致");
        assert_eq!(a.output(), b.output(), "两次 detect 的产出根必须一致");
    }
}

/// 调档落盘根的位置策略 —— 守的是「别又跟资产住一起」。
#[cfg(test)]
mod audit_dump_root_tests {
    use super::*;

    /// ⭐ 生产分支：落**系统临时目录**，不落数据根。
    ///
    /// ⚠️ 这条守的不是「拼字符串对不对」，是**位置策略**：
    /// 调档文件是缓存（能从库里 27 毫秒重生成），跟资产住一起会让
    /// 备份 / OneDrive 同步 / 「清理数据」把它当成真数据。
    #[test]
    fn production_root_is_the_system_temp_dir() {
        let p = audit_dump_root_production();
        assert!(
            p.starts_with(std::env::temp_dir()),
            "应当落在系统临时目录下，实际：{}",
            p.display()
        );
        assert!(p.ends_with("legion-audit-dump"), "{}", p.display());
    }

    /// 反方向：**不能**是 `~/.legion/audit-dump`。
    ///
    /// 跟上面那条不是重复 —— 「以 temp_dir 开头」和「不以数据根开头」在
    /// `HOME` 恰好被指到临时目录时（容器 / 某些 CI）会长得一样，
    /// 这条把那个口子单独钉住。
    #[test]
    fn production_root_is_not_under_the_data_root() {
        let p = audit_dump_root_production();
        let roots = Roots::from_home(Path::new("/home/tester"));
        let data = roots.data();
        assert!(
            !p.starts_with(data),
            "调档是缓存，不该跟资产住一起：{}",
            p.display()
        );
    }
}

/// 聊天记录档的位置策略 —— 跟 audit 那份同一套，但**目录必须分开**。
#[cfg(test)]
mod chat_dump_root_tests {
    use super::*;

    /// 生产分支落系统临时目录（不是数据根 —— 调档是缓存，不是资产）。
    #[test]
    fn production_root_is_the_system_temp_dir() {
        let p = chat_dump_root_production();
        assert!(
            p.starts_with(std::env::temp_dir()),
            "应当落在系统临时目录下，实际：{}",
            p.display()
        );
        assert!(p.ends_with("legion-chat-dump"), "{}", p.display());

        let roots = Roots::from_home(Path::new("/home/tester"));
        assert!(
            !p.starts_with(roots.data()),
            "调档是缓存，不该跟资产住一起：{}",
            p.display()
        );
    }

    /// ⭐⭐ **两个调档根不能是同一个目录。**
    ///
    /// 两份档的文件名形状一模一样（`<agent>/<YYYY-MM-DD>.txt`），
    /// 同一个根底下就是**同一个文件** —— 后写的静默覆盖先写的，
    /// 而且两个工具都会愉快地返回「已落盘」。
    #[test]
    fn chat_root_and_audit_root_are_different_directories() {
        assert_ne!(
            chat_dump_root_production(),
            audit_dump_root_production(),
            "聊天档和审计档会互相覆盖"
        );
    }

    /// 隔离分支（测试进程）同样要分开 —— 否则 `cargo test` 里两份档互相踩。
    #[test]
    fn isolated_roots_are_different_too() {
        assert_ne!(
            dump_root("chat-dump", chat_dump_root_production),
            dump_root("audit-dump", audit_dump_root_production)
        );
    }
}

/// `legion_fetch` 落盘根的位置策略 —— **必须在数据根下，不在临时目录**（issue #1086）。
#[cfg(test)]
mod fetch_spill_root_tests {
    use super::*;

    /// ⭐ 这条守的正是 #1086 的判据：回显里的 `body_path` 是给 agent **后面**去
    /// `read` 的，所以它不能落在「重启即清」的地方。
    #[test]
    fn spills_under_the_data_root_not_the_temp_dir() {
        let roots = Roots::from_home(Path::new("/home/tester"));
        let p = fetch_spill_root_in(roots.data());
        assert!(p.starts_with(roots.data()), "{}", p.display());
        assert!(p.ends_with("fetch-spill"), "{}", p.display());
        assert!(
            !p.starts_with(std::env::temp_dir()),
            "落盘根不该在临时目录里：{}",
            p.display()
        );
    }

    /// 别跟两个调档根撞成一个目录（它们之间已经踩过一次同名覆盖，见上）。
    #[test]
    fn is_not_any_of_the_dump_roots() {
        let roots = Roots::from_home(Path::new("/home/tester"));
        let p = fetch_spill_root_in(roots.data());
        assert_ne!(p, roots.data().join("audit-dump"));
        assert_ne!(p, roots.data().join("chat-dump"));
    }
}

/// webhook 原文落盘根的位置策略 —— 跟 `fetch-spill` 同一档：**数据根下，不在临时目录**。
#[cfg(test)]
mod webhook_spool_root_tests {
    use super::*;

    #[test]
    fn spools_under_the_data_root_and_nowhere_else() {
        let roots = Roots::from_home(Path::new("/home/tester"));
        let p = webhook_spool_root_in(roots.data());
        assert!(p.starts_with(roots.data()), "{}", p.display());
        assert!(p.ends_with("webhook-spool"), "{}", p.display());
        assert!(
            !p.starts_with(std::env::temp_dir()),
            "落盘根不该在临时目录里：{}",
            p.display()
        );
        assert_ne!(p, roots.data().join("fetch-spill"));
        assert_ne!(p, roots.data().join("audit-dump"));
        assert_ne!(p, roots.data().join("chat-dump"));
    }
}
