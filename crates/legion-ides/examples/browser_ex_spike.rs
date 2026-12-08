//! Step0 先头部队 spike：证明 legion 进程里能接上 computer-use 的 browser 地基。
//!
//! 判据（真发命令看回不回，不是「能编译」就算通）：
//!   1. path 依赖能链接（这个 example 能编 = 接线成立）
//!   2. `launch` 真能起一个 managed Chromium（headless，temp profiles_root）
//!   3. 在 **spawn_blocking** 里 `browser::run(Tabs)` 拿到真实 target 列表
//!      —— 同时证明「从 tokio runtime 调同步 dispatch 必须 spawn_blocking」那条雷的解法成立
//!
//! per-agent profile 绑死 / 不另起实例 / 12 条判据是 Step1 的事，这里不验。
//!
//! 跑法：`cargo run -p legion-ides --example browser_ex_spike`
//! 收尾：`launch::quit` + 删 temp profiles_root（跑完机器零残留）。

use computer_use::browser::launch::{self, LaunchRequest};
use computer_use::browser::{self, BrowserCommand, BrowserOptions};

fn main() {
    // lint_tempdir 判据：examples/ 不许用固定名临时目录（两个 binary 并行会互相删）。
    // 用 tempfile::Builder 造唯一名；TempDir 在 main 结尾 drop 时兜底删除。
    let root = tempfile::Builder::new()
        .prefix("legion-browser-ex-spike-")
        .tempdir()
        .expect("spike: create temp profiles_root");
    let root_path = root.path();

    // 1) launch：managed、headless、temp profiles_root（不碰真实 ~/.legion/browser）。
    //    owner 用固定名，这么多次跑复用同一个 profile，也顺带看出 pid 是否复用。
    let launched = launch::launch(LaunchRequest {
        headless: true,
        owner: Some("browser-ex-spike"),
        profiles_root: Some(root_path),
        url: Some("data:text/html,<title>browser-ex-spike</title>hello"),
        ..Default::default()
    });
    let launched = match launched {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[spike] FAIL launch: {e:?}");
            let _ = std::fs::remove_dir_all(root_path);
            std::process::exit(1);
        }
    };
    println!("[spike] LAUNCH ok: {launched}");

    // 2) 建一个 multi-thread runtime（贴近 Tauri async handler 的形状），
    //    在 spawn_blocking 里调同步的 browser::run。
    //    ⚠️ 直接在 rt.block_on 里调 browser::run 会 panic：
    //       computer-use 内部自建 current-thread runtime 再 block_on
    //       ⇒ "Cannot start a runtime from within a runtime"。spawn_blocking 是解法。
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("spike: build tokio runtime");

    let result = rt.block_on(async {
        tokio::task::spawn_blocking(|| {
            browser::run(BrowserCommand::Tabs, &BrowserOptions::default())
        })
        .await
        .expect("spike: spawn_blocking join failed")
    });

    match result {
        Ok(v) => {
            let tabs = v
                .get("tabs")
                .and_then(|t| t.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            println!("[spike] PASS run(Tabs) ok, tabs={tabs}, raw={v}");
            assert!(
                tabs > 0,
                "spike 判据要红：launch 起了浏览器但 Tabs 列表是空的 —— attach 没连上"
            );
        }
        Err(e) => {
            eprintln!("[spike] FAIL run(Tabs): {e:?}");
            let _ = launch::quit(Some("browser-ex-spike"), true);
            let _ = std::fs::remove_dir_all(root_path);
            std::process::exit(1);
        }
    }

    // 3) 收尾：退出浏览器 + 删 temp profile。
    //    ⚠️ quit 按 **session 名** 找记录，不是 owner！launch 返回的 session 是
    //       时间戳（browser-<ts>），owner 是 browser-ex-spike —— 传错键会报
    //       `killed:false, reason:no managed browser session` 却整体 ok，静默失败。
    let session_name = launched
        .get("session")
        .and_then(|v| v.as_str())
        .expect("spike: launch 返回里没有 session");
    match launch::quit(Some(session_name), true) {
        Ok(v) => {
            let killed = v.get("killed").and_then(|b| b.as_bool()).unwrap_or(false);
            println!("[spike] QUIT: {v}");
            assert!(
                killed,
                "spike 判据要红：quit 报 ok 但 killed=false —— session 名传错了"
            );
        }
        Err(e) => panic!("[spike] quit 失败: {e:?}"),
    }
    // ⚠️ 别用 `let _ =` 吞掉删目录的错误 —— chrome 刚退可能还占着句柄。
    //    删不掉就 panic，让残留可见，而不是假装「机器零残留」。
    if let Err(e) = std::fs::remove_dir_all(root_path) {
        eprintln!("[spike] WARN 删 profile 目录失败（可能句柄未释放）: {e:?}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::fs::remove_dir_all(root_path).expect("spike: 二次删 profile 目录仍失败 —— 手工清残留");
    }
    println!("[spike] DONE — 三判据全过，机器零残留");
}
