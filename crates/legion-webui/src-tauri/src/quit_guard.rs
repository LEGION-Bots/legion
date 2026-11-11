//! **退出确认** —— 拦 Cmd+Q，别让它把应用直接杀掉。
//!
//! ══════════════════════════════════════════════════════════════
//! 为什么必须住在 Rust 侧（前端接不住）
//! ══════════════════════════════════════════════════════════════
//!
//! macOS 上 **Cmd+Q 是「应用菜单」的快捷键，不是 webview 的键盘事件** ——
//! AppKit 在菜单层就把它吃掉，`keydown` 根本派发不到页面。
//!
//! ⇒ 前端 `addEventListener("keydown")` 收不到 Cmd+Q，**纯前端拦不住**。
//!
//! ## 那这个菜单是谁建的？
//!
//! 我们 `tauri.conf.json` 里没配菜单，`main.rs` 里也没建 —— 但 **Tauri 会自己建一个**：
//!
//! ```rust
//! // tauri-2.12.3/src/app.rs:2412
//! #[cfg(target_os = "macos")]
//! if self.menu.is_none() && self.enable_macos_default_menu {
//!   self.menu = Some(Box::new(|app_handle| crate::menu::Menu::default(app_handle)));
//! }
//! ```
//!
//! 而 `Menu::default()` 里就有 `PredefinedMenuItem::quit`（见 `menu/menu.rs:194`），
//! 在 macOS 上它绑的是 AppKit 的 `terminate:` selector —— **点了就进程退出，没有商量**。
//!
//! ══════════════════════════════════════════════════════════════
//! 做法：保留默认菜单，只换掉 Quit 那一项
//! ══════════════════════════════════════════════════════════════
//!
//! ⚠️ **不能整个菜单自己重建**：macOS 上 `Cmd+C` / `Cmd+V` / `Cmd+Z` 这些
//! **依赖 Edit 菜单里的菜单项存在**（系统把快捷键路由到菜单项，再由它转给 responder chain）。
//! 自己重建时漏掉任何一项，对应的系统快捷键就**静默失效** —— 那是比"多按一次确认"严重得多的事故。
//!
//! ⇒ 正确做法：`Menu::default()` 拿现成的，**只把 Quit 项换掉**，
//!   其它一字不动。新项的 accelerator 还是 `CmdOrCtrl+Q`，
//!   行为改成"先问一句"。
//!
//! ## ⚠️ 拦不住的那些退出路径（如实记下，别当成已解决）
//!
//! | 路径 | 拦住了吗 |
//! |---|---|
//! | **Cmd+Q / 菜单「退出 legion」** | ✅ 本模块干的 |
//! | Dock 图标右键 →「退出」 | ❌ 走 AppKit 的 terminate，不过菜单 |
//! | 系统关机 / 注销 | ❌ 同上 |
//! | `kill -TERM <pid>` | ❌ 信号，管不着 |
//! | 关窗口（Cmd+W / 红点） | ❌ 那是关窗，不是退出（见下） |
//!
//! ⚠️ 最后一行要澄清：**macOS 上关掉窗口 ≠ 退出应用**（应用还在 Dock 里）。
//! 所以「关窗确认」是另一个问题，不在本模块范围内。

use tauri::menu::{Menu, MenuItem, MenuItemKind};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

use crate::agent_cmds::AgentState;

/// 我们自己的「退出」菜单项 id。`on_menu_event` 靠它认人。
///
/// ⚠️ 带 `legion-` 前缀：菜单 id 是**全局命名空间**，通用词（`quit` / `exit`）
/// 容易跟默认菜单里那些预定义项撞车。
pub const QUIT_MENU_ID: &str = "legion-quit-with-confirm";

/// 建菜单：拿 Tauri 的默认菜单，把 `Quit` 项换成「先确认再退出」。
///
/// 在 `tauri::Builder::menu(...)` 里调：
///
/// ```ignore
/// .menu(|app| quit_guard::build_menu(app))
/// ```
pub fn build_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;

    /*
     * ⚠️ 找不到 Quit 项时**必须留痕**，不能静默放过。
     *
     * 后果是「用户以为有确认、其实 Cmd+Q 还是直接退」—— 假绿灯比红灯更危险。
     * Tauri 升级后默认菜单结构变了，就是这里会响。
     */
    if !swap_quit_item(app, &menu)? {
        eprintln!(
            "[legion] ⚠️ 默认菜单里没找到 Quit 项 —— Cmd+Q 仍是直接退出（退出确认没装上）。\
             多半是 Tauri 升级后菜单结构变了，检查 quit_guard::swap_quit_item。"
        );
    }

    Ok(menu)
}

/// 在菜单树里找到 `Quit` 预定义项，原位换成我们自己的项。
///
/// @returns 找到了并换掉了没。
///
/// ⚠️ **只往子菜单里找一层** —— 够用，而且是刻意的：
/// 默认菜单里 Quit 只出现在顶层子菜单里（macOS 的 `legion` 菜单、
/// Windows/Linux 的 `File` 菜单）。往深了扫会误伤「设置子菜单里某个叫 Quit xxx 的项」，
/// 那种误伤比找不到更难查。
fn swap_quit_item<R: Runtime>(app: &AppHandle<R>, menu: &Menu<R>) -> tauri::Result<bool> {
    for item in menu.items()? {
        let MenuItemKind::Submenu(sub) = item else {
            continue;
        };

        for (idx, child) in sub.items()?.iter().enumerate() {
            let MenuItemKind::Predefined(p) = child else {
                continue;
            };

            /*
             * ⚠️ 判据是 **text 以 "Quit" 开头**，不是 id。
             *
             * 原因：`PredefinedMenuItem` 的 id 是 muda 内部生成的，
             * 没暴露成公开常量；而 text 是稳定的 ——
             * muda 在 macOS 上写死 `format!("Quit {}", app_name())`
             * （`platform_impl/macos/mod.rs:364`），非 macOS 平台是本地化的 "Quit"。
             *
             * ⚠️ 代价如实说：如果以后 Tauri 把它改成中文「退出」，
             * 这个判据就失效 —— 那时 `build_menu` 会 eprintln 告警，不会静默。
             */
            let text = p.text().unwrap_or_default();
            if !text.starts_with("Quit") {
                continue;
            }

            sub.remove_at(idx)?;
            let ours = MenuItem::with_id(
                app,
                QUIT_MENU_ID,
                // 沿用默认的文案（macOS 上是 "Quit legion"）—— 别自己起名字，
                // 用户在这个位置的预期就是那一条。
                &text,
                true,
                // 跟默认 Quit 一样的键位：macOS → Cmd+Q，其他平台 → Ctrl+Q
                Some("CmdOrCtrl+Q"),
            )?;
            sub.insert(&ours, idx)?;
            return Ok(true);
        }
    }

    Ok(false)
}

/// 菜单事件入口 —— 在 `tauri::Builder::on_menu_event(...)` 里调。
///
/// ```ignore
/// .on_menu_event(|app, event| quit_guard::on_menu_event(app, event.id()))
/// ```
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, id: &tauri::menu::MenuId) {
    if id != QUIT_MENU_ID {
        return;
    }

    /*
     * ⚠️ 用 `show(回调)` 而不是 `blocking_show()`。
     *
     * 这个回调跑在 **主线程**（macOS 的菜单事件是从 AppKit 的主 runloop 派发的），
     * `blocking_show()` 会在这里原地等用户点按钮 ⇒ **死锁**（主线程被占着，对话框画不出来）。
     *
     * `show()` 是"弹出来就返回"，结果走回调 —— 那才是对的。
     */
    let handle = app.clone();
    app.dialog()
        .message("确定要退出 legion 吗？")
        .title("退出 legion")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "退出".to_string(),
            "取消".to_string(),
        ))
        .show(move |confirmed| {
            if !confirmed {
                return;
            }
            /*
             * ⭐⭐ **确认后不是直接退，而是先收尾**（2026-11-11 用户要求）
             *
             * > 「正常 quit 操作系统都会给点时间去做工作收尾。
             * >   我希望在这个时间里对正在工作的 agent 做个 abort，保证工作记忆落库。」
             *
             * ## 为什么必须放在这里（而不是 `RunEvent`）
             *
             * 查过源码：macOS 的 Cmd+Q 走 AppKit 的 `applicationWillTerminate:`
             * → tao 的 `AppState::exit()` → 直接发 `RunEvent::LoopDestroyed`。
             * **既没有 `ExitRequested` 也没有 `prevent_exit()` 的机会** ——
             * 哪怕用原生路径，也一毫秒都抸不到。
             *
             * ⇒ 我们已经在 PR #401 拦下了 Cmd+Q（它走的是**我们自己的**菜单项），
             *   所以这里就是唯一能拿到“退出前那点时间”的地方。
             *
             * ## 为什么 spawn 而不是阻塞
             *
             * 这个回调跑在主线程。收尾要等（轮询 `is_busy`）—— 阻塞主线程
             * 就是界面冻住 + 对话框卡在那儿。⇒ 丢给异步运行时，完了再 `exit(0)`。
             */
            let h = handle.clone();
            tauri::async_runtime::spawn(async move {
                drain_running(&h).await;
                h.exit(0);
            });
        });
}

/// **装 SIGTERM / SIGINT 的守卫** —— 在 `setup` 里调一次。
///
/// ## 为什么还要单独处理信号
///
/// Cmd+Q 那条路我们已经拦下了（菜单项），但**下面这些不经过菜单**：
///
/// | 路径 | 发什么 | 拦得住吗 |
/// |---|---|---|
/// | 终端 `kill <pid>` | SIGTERM | ✅ 本函数 |
/// | 终端 `Ctrl+C`（`cargo tauri dev` 很常用） | SIGINT | ✅ 本函数 |
/// | 系统关机 / 注销 | SIGTERM | ✅ 本函数 |
/// | `kill -9` | SIGKILL | ❌ **不可能**（内核直接收尸，不给任何时间） |
///
/// 用户原话：「只要不是被强杀，正常的 quit 操作系统都会给点时间做收尾。」
/// ⇒ SIGTERM / SIGINT 正是「给点时间」的那一类（一旦装了 handler，内核就不再执行默认的终止）。
///
/// ## 为什么要专用线程（而不是在 handler 里直接干活）
///
/// 信号处理函数里**只能做 async-signal-safe 的事** —— 不能 `malloc`、不能拿 `Mutex`。
/// 而我们的收尾必须拿锁（`busy_agents()` / `abort()`）。
/// 在 handler 里直接调 = **随机死锁**（如果主线程恰好持着那把锁）。
///
/// ⇒ `signal_hook::iterator::Signals` 用 self-pipe 把信号转成**普通事件流**，
///   我们在自己的线程里 `for` 它 —— 那就是一个普通线程，想加锁加锁。
///   这就是用 `signal-hook` 而不是裸 `libc::signal` 的全部理由。
pub fn install_signal_guard<R: Runtime>(app: AppHandle<R>) {
    use signal_hook::consts::{SIGINT, SIGTERM};

    /*
     * ⚠️ `Signals::new` 失败（极少见，比如系统限制了 signal fd）⇒ **只告警不阻止启动**。
     *    没有信号守卫的后果是「这些退出路径不保证落库」——
     *    比让整个应用起不来轻得多。
     */
    let mut signals = match signal_hook::iterator::Signals::new([SIGTERM, SIGINT]) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[quit] ⚠️ 装不上信号守卫（SIGTERM/SIGINT 退出时不会收尾）：{e}");
            return;
        }
    };

    std::thread::spawn(move || {
        /*
         * ⚠️ 只要**第一个**信号（`forever()` + `return` 会被 clippy 判成
         *    「这个循环其实不循环」）。确实只需要一个：
         *    处理完就退出了，第二个信号永远不会到。
         */
        if let Some(sig) = signals.forever().next() {
            eprintln!("[quit] 收到信号 {sig}，先收尾再退");
            /*
             * ⚠️ 这里用**同步版** `drain_blocking`，不是 `.await` 那个 ——
             *    这是个普通线程，没有 tokio 上下文。阻塞它正好（业务就是"等"）。
             */
            drain_blocking(&app);
            /*
             * ⚠️ 用 `app.exit(0)` 而不是 `std::process::exit`：
             *    前者走 Tauri 的退出流程（会发 `RunEvent::Exit`）⇒
             *    `session_end` 那条日志能正常写上，下次启动不会被当成崩溃。
             */
            app.exit(0);
        }
    });
}

/// 退出前收尾的**默认上限**（毫秒）。
///
/// 为什么是 3 秒：
/// - 太短 ⇒ 内核还没跑到检查点就被砍了，白做
/// - 太长 ⇒ 用户按了 Cmd+Q 后乾等着，会以为卡死了
///
/// 实测依据：abort 后的收尾是「结算 turn + 落 raw + 补悬空 tool_call」——
/// 本地写入，不涉及网络重试，正常在几百毫秒内完成。3 秒是给慢机器留的余量。
pub const DRAIN_TIMEOUT_MS: u64 = 3_000;

/// 轮询间隔。50ms 足够细（用户感知不到），又不至于把 CPU 跑满。
const DRAIN_POLL_MS: u64 = 50;

/// 收尾轮询的**下一步**。
///
/// 抽成纯函数是为了能测 —— 「等多久、什么时候放弃」是这段逻辑里唯一
/// 容易写错又很难在真机上观测的部分（真机上只能看到「卡了一下」）。
#[derive(Debug, PartialEq, Eq)]
pub enum DrainStep {
    /// 没人忙了 —— 收尾完成，可以退
    Done,
    /// 还没完，但已经等超时了 —— 也退，但要告警
    TimedOut,
    /// 还没完，继续等
    KeepWaiting,
}

/// 根据「还有谁在跑」+ 「已经等了多久」决定下一步。
///
/// ⚠️ **`still` 非空优先于超时判定** —— 两个条件的顺序反过来会出错：
/// 如果先判超时，那么「刚好在超时那一瞬间完成」的收尾会被当成没写完，
/// 白白报一条假告警。而反过来（先判空）最坏只是多等一个轮询周期。
///
/// 判据：**能确定成功时，不要报失败。**
pub fn next_drain_step(still: &[String], elapsed_ms: u64, timeout_ms: u64) -> DrainStep {
    if still.is_empty() {
        return DrainStep::Done;
    }
    if elapsed_ms >= timeout_ms {
        return DrainStep::TimedOut;
    }
    DrainStep::KeepWaiting
}

/// **退出前收尾**：叫停所有在跑的 agent，等它们把这一轮落完库。
///
/// ## 为什么需要这一步
///
/// 内核里的 `drive()` 有一条硬保证：
///
/// > 「**收尾是无条件的** —— 不管正常结束、abort、超迭代、还是出错，
/// >   `settle` 和 `TurnEnd` 都必须跑」
/// > 「`TurnEnd` 是落 raw 的地方。不跑 ⇒ 这一轮对话丢了。」
///
/// ⇒ 只要 `abort()` 的请求能在进程死之前被内核看到，这一轮的对话（含半截）
///   就会被写进 `memory.redb`。我们要做的就是**把进程撑到那一刻**。
///
/// ## 它做了什么
///
/// ```text
/// ① 拿在跑的 agent 列表（`busy_agents()`）
/// ② 对每一个发 `abort()`（只是请求，立即返回 —— 内核在下一个检查点发现）
/// ③ 轮询 `is_busy()` 直到全部不忙，或超时
/// ```
///
/// ⚠️ **超时也要退** —— 不能因为一个卡死的 agent 让用户永远退不出去。
///   超时后如实打日志（哪个 agent 没停下来），下次查问题时能对上。
async fn drain_running<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<AgentState>() else {
        return; // 没有 agent 状态（比如壳里的测试）⇒ 无事可做
    };

    // `Broken` 状态也算“没事可做”——服务都没起来，不可能有在跑的 agent
    let Ok(svc) = state.get() else {
        return;
    };

    let busy = svc.busy_agents();
    if busy.is_empty() {
        return; // 最常见的路径：没人在跑，直接退
    }

    eprintln!(
        "[quit] {} 个 agent 还在跑，先叫停再退：{busy:?}",
        busy.len()
    );

    for id in &busy {
        if let Err(e) = svc.abort(id) {
            // ⚠️ 单个 abort 失败不该拦住退出 —— 但要留痕，不能静默
            eprintln!("[quit] abort {id} 失败（继续收尾其它）：{e}");
        }
    }

    /*
     * ⭐ **轮询等它们停下来**。
     *
     * 为什么不是“等 Done 事件”：那需要跨模块接一条事件流，
     * 而 `is_busy()` 本来就读的是**内核的真实状态**（见 host.rs 的注释：
     * 「读内核的真实状态，不靠事件重建（上游明确要求）」）。
     * 用现成的真值源，比新接一条事件链更不容易漂移。
     */
    let start = std::time::Instant::now();
    loop {
        let still = svc.busy_agents();
        match next_drain_step(&still, start.elapsed().as_millis() as u64, DRAIN_TIMEOUT_MS) {
            DrainStep::Done => {
                eprintln!("[quit] 全部收尾完成（{}ms）", start.elapsed().as_millis());
                return;
            }
            DrainStep::TimedOut => {
                /*
                 * ⚠️ **超时了就如实报告是谁没停**。
                 *
                 * 不报的话，用户会看到「退出时卡了一下」，而日志里什么都没有 ——
                 * 下次查「为什么退出丢了一轮对话」时无从下手。
                 */
                eprintln!(
                    "[quit] ⚠️ 收尾超时（{}ms），仍在跑：{still:?} —— 照常退出（不拖死用户）",
                    start.elapsed().as_millis()
                );
                return;
            }
            DrainStep::KeepWaiting => {
                tokio::time::sleep(std::time::Duration::from_millis(DRAIN_POLL_MS)).await;
            }
        }
    }
}

/// **同步版**收尾 —— 给信号线程用（那里没有 tokio 上下文）。
///
/// ⚠️ 为什么有两份（`drain_running` async / 本函数 sync）：
///
/// | 调用方 | 环境 | 能 `.await` 吗 |
/// |---|---|---|
/// | Cmd+Q 的确认回调 | 主线程 → 丢进 `async_runtime` | ✅ |
/// | src 信号守卫 | 普通线程 | ❌ |
///
/// 两份之间唯一不同的是「怎么等」—— **判据共用 `next_drain_step`**（有单测），
/// 所以不存在「两份逻辑漂移」的风险：真要改等待策略，只有那一处。
fn drain_blocking<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<AgentState>() else {
        return;
    };
    let Ok(svc) = state.get() else {
        return;
    };

    let busy = svc.busy_agents();
    if busy.is_empty() {
        return;
    }

    eprintln!(
        "[quit/sig] {} 个 agent 还在跑，先叫停再退：{busy:?}",
        busy.len()
    );
    for id in &busy {
        if let Err(e) = svc.abort(id) {
            eprintln!("[quit/sig] abort {id} 失败（继续收尾其它）：{e}");
        }
    }

    let start = std::time::Instant::now();
    loop {
        let still = svc.busy_agents();
        match next_drain_step(&still, start.elapsed().as_millis() as u64, DRAIN_TIMEOUT_MS) {
            DrainStep::Done => {
                eprintln!(
                    "[quit/sig] 全部收尾完成（{}ms）",
                    start.elapsed().as_millis()
                );
                return;
            }
            DrainStep::TimedOut => {
                eprintln!(
                    "[quit/sig] ⚠️ 收尾超时（{}ms），仍在跑：{still:?} —— 照常退出",
                    start.elapsed().as_millis()
                );
                return;
            }
            DrainStep::KeepWaiting => {
                std::thread::sleep(std::time::Duration::from_millis(DRAIN_POLL_MS));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// 收尾轮询的判据（用户 2026-11-11 要求：退出时先把正在跑的 agent abort 掉，保证落库）
    ///
    /// ⚠️ 这张表就是判据本身 —— 改动 `next_drain_step` 必须让其中一条红。
    #[test]
    fn 没人忙就立刻放行() {
        assert_eq!(next_drain_step(&[], 0, 3_000), DrainStep::Done);
    }

    #[test]
    fn 没人忙的时候哪怕超时了也算完成() {
        // ⭐ 这条是「能确定成功时不要报失败」的直接体现
        assert_eq!(next_drain_step(&[], 99_999, 3_000), DrainStep::Done);
    }

    #[test]
    fn 还有人跑且没超时就继续等() {
        assert_eq!(
            next_drain_step(&ids(&["t1"]), 500, 3_000),
            DrainStep::KeepWaiting
        );
    }

    #[test]
    fn 还有人跑且刚好到上限就放弃() {
        assert_eq!(
            next_drain_step(&ids(&["t1"]), 3_000, 3_000),
            DrainStep::TimedOut
        );
    }

    #[test]
    fn 还有人跑且超过上限就放弃() {
        assert_eq!(
            next_drain_step(&ids(&["t1", "t2"]), 3_001, 3_000),
            DrainStep::TimedOut
        );
    }

    #[test]
    fn 差一毫秒不放弃() {
        // 边界要精确：2999 还在等，3000 才放弃
        assert_eq!(
            next_drain_step(&ids(&["t1"]), 2_999, 3_000),
            DrainStep::KeepWaiting
        );
    }

    /// 退出前收尾的默认上限必须有值，且不能长得离谱（用户会以为卡死）。
    ///
    /// ⚠️ 用 `const` block 而不是 `#[test]`：
    ///    `DRAIN_TIMEOUT_MS` 是编译期常量 ⇒ 让它**在编译期**就挡住，
    ///    比等测试跑起来才发现更早（clippy 的 `assertions_on_constants` 也是这个意思）。
    const _: () = {
        assert!(
            DRAIN_TIMEOUT_MS >= 1_000,
            "太短：内核还没跑到检查点就被砍了"
        );
        assert!(DRAIN_TIMEOUT_MS <= 10_000, "太长：用户会以为应用卡死了");
    };
}
