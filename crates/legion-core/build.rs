//! 把「这份二进制是哪个 commit、什么时候编出来的」烧进感知（#963）。
//!
//! ```text
//! 感知里多一行：  build: 6eaa832 · 2026-11-24 18:18:39
//! ```
//!
//! ## 为什么需要（2026-11-24 真机踩的）
//!
//! 那天同一个版本号 `0.5.1` 打了**两个**包。要判断「这个包里含不含刚合的 PR」，
//! 版本号一条判据都没帮上忙 —— 还得先查「0.5.1 对应哪个 commit」，
//! 而**那张「版本 → commit」的表本身没有唯一来源**（同号两包就是反例）。
//!
//! ⇒ 升版本号该做（发布节奏、给人看），但它**不能当核验判据**。
//! 能让 `git merge-base --is-ancestor <PR 的 merge commit> <build sha>` 一条命令定论的，
//! 只有烧进二进制里的 commit。
//!
//! ## ⚠️ 为什么 build.rs 在 `legion-core`，不是 `src-tauri`
//!
//! 读它的是 [`legion_core::sensing::BuildSensor`]，而 `cargo:rustc-env` **只对本 crate 生效**。
//!
//! 放 `src-tauri`（那里本来就有一个 build.rs）的路线是把值从壳里一路搬到感知：
//! `AssembleOpts` → `SensingTarget` 加字段。那条路更贵（三处构造点、契约面变大），
//! 而且有一个**更要命的性质**：测试路径只能传 `None` ⇒ 单测绿的是一段
//! **生产上可能没接的线**。那天我刚栽过这个跟头（`cargo test -p legion-core`
//! 当成「全量」，漏了整个 `legion-ides`）。
//!
//! 放这里 ⇒ 测试和生产读的是**同一个**编译期常量，没有「测试里没注入」这一档。
//!
//! ## ⚠️⚠️ 代价（实测，2026-11-24 本机 dev profile，`unset CARGO_TARGET_DIR`）
//!
//! | 场景 | 代价 |
//! |---|---|
//! | 改 `legion-core` / `legion-ides` / 前端源码或 `dist` | **0** —— 本来就要重编 |
//! | 只有 commit 变了（`.git/HEAD` 动） | legion-core 重编 **3.3s**，连带下游重编+链接 **~50s** |
//! | 什么都没变 | **0** —— build.rs 不重跑 ⇒ 不重编（实测 0.39s 返回） |
//!
//! 这就是下面 [`watch`] 那份清单的取舍：**只盯「会进二进制的源码 + git 状态」**。
//!
//! 盯全仓 / 每次强制重跑能让 `-dirty` 更"新鲜"，但代价是**每次构建 +50s** ——
//! 那会把这个信息的价钱抬到没人愿意付，最后的结果不是「更准」，是「被删掉」。
//!
//! ⚠️ 由此有一条**已知的、刻意的**行为：`-dirty` 只在**会进二进制的源码**变动时刷新。
//! 只改 `docs/` 里的字，`build:` 行不会变脏 —— 因为那份二进制确实没变。
//! 这条写在这里，是为了让下一个读到的人知道它是**判据**，不是漏。
//!
//! ## 没有 git 的环境
//!
//! sha 记成 `unknown`，**构建不失败**（CI 浅克隆、源码包解压出来都能编）。
//! ⚠️ 但会 `cargo:warning=` 喊一声 —— 「静静少一个判据」是最难查的那种。

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("cargo 总会给 CARGO_MANIFEST_DIR"),
    );
    // crates/legion-core → 仓库根
    let repo = manifest.join("../..");

    watch(&manifest, &repo);

    // ── commit ──
    //
    // `-dirty` 不是洁癖：工作区有未提交改动时，hash 会显示 `6eaa832` 而代码里
    // 有别的东西 —— 那正是「hash 对、代码不对」，比没有 hash 更危险。
    //
    // ⚠️ `--untracked-files=no` 是**故意的**：未跟踪文件不在这个 commit 里，
    //    但它们也不在二进制里（真要进二进制，得先进源码目录 ⇒ 上面 watch 会看见）。
    let sha = match git(&repo, &["rev-parse", "--short=7", "HEAD"]) {
        Some(s) => {
            let dirty = git(&repo, &["status", "--porcelain", "--untracked-files=no"])
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if dirty {
                format!("{s}-dirty")
            } else {
                s
            }
        }
        None => {
            println!(
                "cargo:warning=拿不到 git commit（不在 git 仓库里 / 没装 git）—— \
                 感知里 build 行会显示 unknown，就没法用它判断「这份包是哪份代码」了"
            );
            "unknown".to_string()
        }
    };

    // ── 构建时刻 ──
    //
    // ⚠️ 本地时间，不是 UTC：用户对着 Finder / `ls -l` 看的是本地时钟，
    //    给个 UTC 会让他每次心算 8 小时（`timezone` 那个坑的形状，见 sensing.rs）。
    let at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    println!("cargo:rustc-env=LEGION_BUILD_SHA={sha}");
    println!("cargo:rustc-env=LEGION_BUILD_AT={at}");
}

/// 什么时候**重跑这个脚本**（= 什么时候允许 `LEGION_BUILD_*` 变）。
///
/// ⚠️ **必须打印至少一条 `rerun-if-changed`，否则 cargo 退回默认行为**
/// （本 package 任何文件变了就重跑）—— 那个默认行为在这里是**对的**，
/// 但只覆盖 `legion-core`；`legion-ides` / 前端源码变了它看不见。
///
/// ⚠️ **只对存在的路径打印**：cargo 对「rerun-if-changed 指向不存在的路径」的
/// 处理是**每次重跑**。`.git/packed-refs` 在多数 clone 里不存在 ⇒ 不判存在性的话
/// 每次构建白付 50s，而没人会想到是这个原因。
///
/// ⚠️ 「存在」还不够，**盯什么也很要紧**：盯目录 = 「里面任何文件变了就跑」。
/// 所以只盯「真进二进制」的东西，别盯那些变了也不影响二进制的（典型：`.git` 目录、
/// 前端源码）。
fn watch(manifest: &Path, repo: &Path) {
    let mut paths: Vec<PathBuf> = vec![
        // 本 crate（`src` 是目录 ⇒ cargo 会递归看）
        manifest.join("src"),
        manifest.join("Cargo.toml"),
        manifest.join("build.rs"),
        // 会进二进制、但不在本 package 里的源码
        repo.join("crates/legion-ides/src"),
        repo.join("crates/legion-webui/src-tauri/src"),
        // ⚠️ **不盯 `crates/legion-webui/src`**（前端源码）：它不进二进制，
        // 真正被嵌入的是 `dist`。盯它只会让 `npm run dev` 时每改一个 `.svelte`
        // 白付 ~50s Rust 重编 —— 而 dev 快通道根本不编 Rust。
        // ⇒ 改完前端源码要自己跑 `npm run build`（dist 变了这里就会重编）。
        // 前端构建产物（`frontendDist` = `../dist`）。
        //
        // ⚠️ 新 clone / 新 worktree 里 **它不存在**（要 npm run build 才有）⇒
        //    靠下面那个 `exists()` 门禁拿住；强行打印一个不存在的路径
        //    会让 build.rs **每次**都重跑。
        //
        // ⚠️ 它变了就该重编：dist 是被嵌进二进制的东西，
        //    不然会出现「前端换了、`build:` 时间没变」—— 那正是这个 sensor 要防的。
        repo.join("crates/legion-webui/dist"),
        repo.join("crates/legion-webui/package.json"),
        repo.join("Cargo.toml"),
        repo.join("Cargo.lock"),
    ];

    // git 状态：commit / 切分支 / 打 tag 都要让 sha 跟着变。
    //
    // ⚠️⚠️ **不能直接 watch `<repo>/.git/HEAD`** —— 在 worktree 里 `.git` 是个
    // **文件**（`gitdir: .../worktrees/<name>`），不是目录，那个路径根本不存在。
    // 后果是：在 worktree 里 commit 了，sha 却不刷新（而 agent 几乎总在 worktree 里干活）。
    // ⇒ 用 git 自己说的路径：HEAD 在 `--absolute-git-dir`，refs 在 `--git-common-dir`
    //   （worktree 共享同一套 refs）。
    if let Some(git_dir) = git(repo, &["rev-parse", "--absolute-git-dir"]).map(PathBuf::from) {
        paths.push(git_dir.join("HEAD"));
        // ⚠️ `<repo>/.git` 只在 **worktree** 里是文件（gitdir 指针）；主仓里是目录。
        //
        // 主仓里千万不能盯目录：`git status` 会在 index 需要刷新 stat 时**重写** `.git/index`。
        // 实测（主仓）：
        // · 平白连跑三次 `git status` ⇒ index mtime **不变**（已新鲜，不重写）
        // · `touch README.md`（内容未变）后第一次 `git status` ⇒ mtime …1772 → …7681 **变了**
        //
        // ⇒ 开发中只要编辑过任何文件（编辑器保存 / checkout / touch），下一次 status 就会写 index。
        // 而 cargo 对目录的判据是「目录里任何文件变了就跑」⇒ 每次改完文件白付 ~50s 重编。
        // 这正是本文件开头说要避免的那种代价。
        //
        // worktree 的指针文件（`gitdir: ...`）不随 `git status` 变（实测两次 status mtime 不变），
        // 盯它无害，还能盖住「换 worktree 指针」。
        let dot_git = repo.join(".git");
        if dot_git.is_file() {
            paths.push(dot_git);
        }

        let common = git(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .map(PathBuf::from)
        .unwrap_or_else(|| git_dir.clone());
        paths.push(common.join("refs"));
        paths.push(common.join("packed-refs"));
    }

    for p in paths {
        if p.exists() {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    }
}

/// 跑一条 git 命令，返回 **trim 过的 stdout**。
///
/// `None` = 起不来 / 非 0 退出（两种都当「拿不到」，不编一个看起来合理的值）。
fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
