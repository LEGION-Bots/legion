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
//! ## 退出路径的现状
//!
//! ⚠️ **按平台分**（issue #657）：菜单只有 macOS 上有，Windows / Linux 一个菜单都不建。
//!
//! | 路径 | 平台 | 拦住了吗 | 怎么拦的 |
//! |---|---|---|---|
//! | **Cmd+Q / 菜单「退出 legion」** | macOS | ✅ 确认 + 收尾 | 换掉默认菜单的 Quit 项 |
//! | **托盘菜单「退出 legion」** | 全平台 | ✅ 确认 + 收尾 | `TrayMenu` → 本文件的确认入口 |
//! | **关窗口（红灯 / Cmd+W / Alt+F4）** | 全平台 | ✅ **隐藏到托盘**（不再是退出） | `CloseRequested` → `tray::on_close` |
//! | `kill -TERM` / `Ctrl+C` / 系统关机 | 全平台 | ✅ 收尾（不确认） | SIGTERM / SIGINT 守卫 |
//! | Dock 图标右键 →「退出」 | macOS | ❌ | 走 AppKit 的 terminate，不过菜单、不发信号 |
//! | `kill -9` | 全平台 | ❌ | 内核直接收尸，物理上不可能 |
//!
//! ## ⚠️ 关窗 = 隐藏（2026-12-12 改，煊派单托盘方案第 1 条）
//!
//! 以前关窗算「退出」（单窗口应用，窗口没了 = 什么都没了）。
//! 有了托盘之后改了：关窗**只隐藏窗口**，应用带着所有还在跑的 agent 继续活在托盘里；
//! 想真退出走托盘菜单「退出 legion」（仍走本文件的确认 + drain + exit）。
//!
//! ⇒ **唯一的真退出入口从「关窗」搬到「托盘菜单退出」**；关窗那条路在
//!    托盘 ready 时根本不碰 `confirm_quit_and_exit`。
//!
//! ⚠️ **托盘没建起来时退回旧行为**：Linux 无 tray / 起 tray 失败 ⇒
//!    `tray::on_close` 返回 false ⇒ 关窗仍走「确认 + 收尾 + 退出」，
//!    不让应用变成「关不掉、也找不到」的孤儿。判据在 `tray::close_action`（有单测）。

use std::sync::atomic::{AtomicBool, Ordering};

// ⭐ 菜单相关的那一整套**只在 macOS 存在**（issue #657）——
// Windows / Linux 不建菜单，这些 import 在那两个平台上只会是未使用告警。
#[cfg(target_os = "macos")]
use tauri::menu::{Menu, MenuItem, MenuItemKind};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

use crate::agent_cmds::AgentState;

/// 主窗口 label —— `tray.rs` 显示/隐藏主窗口时按它找窗口。
/// 定义在这是为了避免 tray 反向依赖 `build_main_window` 里的字面量。
pub const MAIN_WINDOW_LABEL: &str = "main";

/// 我们自己的「退出」菜单项 id。`on_menu_event` 靠它认人。
///
/// ⚠️ 带 `legion-` 前缀：菜单 id 是**全局命名空间**，通用词（`quit` / `exit`）
/// 容易跟默认菜单里那些预定义项撞车。
///
/// ⚠️ **只有 macOS 有菜单**（issue #657）⇒ 这个常量也只在那一边存在。
#[cfg(target_os = "macos")]
pub const QUIT_MENU_ID: &str = "legion-quit-with-confirm";

/// 建菜单：拿 Tauri 的默认菜单，把 `Quit` 项换成「先确认再退出」。
///
/// 在 `tauri::Builder::menu(...)` 里调：
///
/// ```ignore
/// .menu(|app| quit_guard::build_menu(app))
/// ```
#[cfg(target_os = "macos")]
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
#[cfg(target_os = "macos")]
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
#[cfg(target_os = "macos")]
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, id: &tauri::menu::MenuId) {
    if id != QUIT_MENU_ID {
        return;
    }
    /*
     * 走**统一**的确认入口（与关窗path 同一套，用户 2026-11-11 拍板 B）。
     * 具体为何用 `show(回调)` 而不是 `blocking_show()`，见 `confirm_quit_and_exit`。
     */
    confirm_quit_and_exit(app, QuitReason::Menu);
}

/// **确认后的统一退出动作**：先收尾，再退。
///
/// ## 为什么抽成函数（而不是两处各写一遍）
///
/// 现在有**两条**用户意图明确的退出路径：
///
/// | 路径 | 谁调 |
/// |---|---|
/// | Cmd+Q / 菜单「退出 legion」 | `on_menu_event` |
/// | 关窗（红灯 / Cmd+W） | `on_close_requested` |
///
/// 两条都必须「先 drain 再 exit」—— 各写一遍必然漂移
/// （某天只给其中一条调了 timeout，另一条就退得比 agent 落库快）。
///
/// ## 为什么 spawn 而不是阻塞
///
/// 调用方可能是**主线程**（对话框回调 / 窗口事件都是从 AppKit 主 runloop 派发的）。
/// 收尾要轮询 `is_busy`，阻塞主线程 = 界面冻住、对话框卡在那儿。
/// ⇒ 丢给异步运行时，完了再 `exit(0)`。
pub fn quit_after_drain<R: Runtime>(handle: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        /*
         * ⭐⭐ **先关水龙头，再放水** —— 停传呼泵必须在 `drain_running` 之前。
         *
         * 泵是【新 turn 的唯一来源】，drain 是【等已有的 turn 结束】。
         * 顺序反了就是「一边等水排空、一边还在放水」（理由见 [`stop_mail_pump`]）。
         */
        /*
         * ⭐ 闹钟调度器**最先**停 —— 它是最上游的新信来源。
         *
         * 跟泵的先例同一条账：「先关水龙头，再放水」。调度器不停就 drain：
         * 下一拍落的 [闹钟] 信永远没人投 —— 攒在库里，下次启动已成过期点。
         */
        stop_schedule_runner(&handle);
        stop_mail_ingress(&handle);
        stop_mail_outbound(&handle);
        stop_mail_pump(&handle);
        /*
         * ⭐⭐ **确认了也要留收尾时间**（用户 2026-11-11 重申）
         *
         * > 「真的被我确认了，也有余地可以做收尾 abort，至少不断片。」
         *
         * ⇒ 确认 ≠ 立即死。中间必须跑 `drain_running`：
         *   叫停在跑的 agent → 等内核把这一轮落库 → 才 exit。
         *   否则用户点了「退出」，正在跑的那一轮照样被砍断。
         */
        drain_running(&handle).await;
        /*
         * ⭐⭐ **浏览器在 drain 之后关**，不是之前（2026-11-12）。
         *
         * 顺序有讲究：刚叫停的那个 agent 可能**正在用浏览器**（刚发了一条 CDP
         * 命令、正在等截图）。先关浏览器会让它报一个完全无关的错，
         * 那个错还可能被当成「abort 引发的真问题」写进日志。
         * ⇒ 先把人安顿好（落库），再收它的工具。
         */
        close_agent_spawned();
        handle.exit(0);
    });
}

/// ⭐⭐ **关水龙头** —— 在 drain **之前**停传呼泵。
///
/// ## 为什么必须在 drain **之前**
///
/// 泵是「新 turn 的唯一来源」，drain 是「等已有的 turn 结束」。
/// 顺序反了就是**一边等水排空、一边还在放水**：
///
/// | 顺序 | 症状 |
/// |---|---|
/// | 停泵 → drain | 泵不再叫醒谁，drain 等的是已有的那几轮 |
/// | drain → 停泵 | drain 刚看到「没人忙」放行，泵在这两秒里投了一封 |
/// | | ⇒ 新 turn 被 `exit(0)` 砍断，而日志里看不出是谁起的 |
///
/// 信不会因此丢（`state` 已经是 `delivered`，下次 `inbox` 还能看到），
/// 但那一轮 agent 白醒了 —— **被人叫起来又被按回去**。
///
/// ## ⚠️ 为什么不能塞进 `drain_running` / `drain_blocking`
///
/// 那两份都有「没人忙 ⇒ 立刻 return」的早退。停泵塞在里面会被早退绕过 ——
/// 而「没人忙」恰恰是**最常见**的退出路径（一个 agent 都没在跑）。
///
/// ## ⚠️ 停不下来也不拦退出
///
/// `stop()` 最坏等一轮 tick + 一个睡眠切片（100 ms 量级），失败也不真停死，
/// 但 **壳自己会退**，线程随进程消失。跟 `drain` 的「超时也要退」同一条判据。
pub fn stop_schedule_runner<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(state) = app.try_state::<AgentState>() else {
        return; // 没有 agent 状态（比如壳里的测试）⇒ 无事可做
    };
    let Ok(svc) = state.get() else {
        return; // 服务都没起来，调度器根本没被起过
    };
    svc.stop_schedule_runner();
}

pub fn stop_mail_pump<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(state) = app.try_state::<AgentState>() else {
        return; // 没有 agent 状态（比如壳里的测试）⇒ 无事可做
    };
    // `Broken` 也算「没事可做」—— 服务都没起来，泵根本没被起过
    let Ok(svc) = state.get() else {
        return;
    };
    svc.stop_mail_pump();
}

/// ⭐⭐ **关更上游的水龙头** —— 停微信入站循环。
///
/// ## 为什么它比 `stop_mail_pump` 更早
///
/// 入站 → 库 → 泵 → agent。入站是最上游：它落一封，泵才有一封可投。
/// 先停泵、再停入站的话，中间那个窗口里新落进来的信已经不会被投了
/// —— 它留在库里等下次启动，这倒不丢；但更坑的是入站线程还在跑，
/// 而壳已经认为「传呼停了」。
///
/// ## ⚠️ 它不会等那一轮 `poll()` 跑完
///
/// `IngressHandle::stop()` 只立旗子（理由见 `legion_ides::mail_ingress`
/// 模块文档：一个长轮询 45 秒，关闭应用不能等）。
/// 最坏情况线程还活一个周期，不会再拉新的一轮，进程退出时被 OS 收走。
pub fn stop_mail_ingress<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(state) = app.try_state::<AgentState>() else {
        return;
    };
    let Ok(svc) = state.get() else {
        return;
    };
    svc.stop_mail_ingress();
}

/// ⭐⭐ **停微信出站循环** —— 排在入站之后、泵之前。
///
/// ## 顺序为什么是这个
///
/// ```text
/// 入站（新信从这来） → 出站（把手里的发出去） → 泵（投给 agent）
/// ```
///
/// 先停入站：不再有新信。
/// 再停出站：手上那一封跑完就退，不会因为进程被砍而发一半。
/// 最后停泵：agent 那边的投递收尾。
///
/// ## ⚠️ 它不会等
///
/// `OutboundHandle::stop()` 只立旗子。正在一次 `send_message` 里的话，
/// 进程退出时被 OS 收走 —— 而那个收件人行会停在 `queued`，
/// 下次启动照常发（账没记上就不会丢）。
pub fn stop_mail_outbound<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(state) = app.try_state::<AgentState>() else {
        return;
    };
    let Ok(svc) = state.get() else {
        return;
    };
    svc.stop_mail_outbound();
}

/// ⭐⭐ **关掉所有我们 spawn 的东西** —— 浏览器 + 后台任务。
///
/// 2026-11-12 先只收了浏览器（当时还没有后台任务）；2026-11-14 阶段 ④
/// 把后台任务也挂在这里。**两份不各写一套退出逻辑** —— 那个理由下面说。
///
/// ## 为什么要做（翻了 2026-10-17 的定案）
///
/// 当初不关的理由是：
///
/// > 「浏览器进程没必要纠结跟 legion 生命周期对齐。**让用户自己关吧。**
/// >   那是用户看得见的窗口，他正看着的报告突然消失，比多留一个窗口更糟。」
///
/// 那个理由 **在 `#374` 把浏览器改成默认无头之后就失效了**：
/// 无头浏览器**没有窗口**，用户看不见、也没 ✕ 可点 ⇒ 「让用户自己关」
/// 不是一个选项，是一个不可能的动作。
///
/// 用户 2026-11-12 拍板：
///
/// > 「以前不随进程清理是因为不想提前引入复杂，不是不做。当时故意留余地，
/// >   看后面有没有问题，有问题就做清理。」
/// > 「其实随着 legion 一起杀也是合理。**因为毕竟是 legion agent 起的。**」
///
/// ⇒ **不区分有头/无头**，只要是我们 spawn 的就归我们收。
///
/// ## 为什么放在 `quit_guard`
///
/// **三条退出路径共用这一份**（菜单 Cmd+Q / 关窗红灯 / 信号）。
/// 各写一遍必然漂移 —— 而且很容易漏掉某一条（现状就是三条都没做）。
///
/// ## ⚠️ 它拦不住的
///
/// `kill -9` / 崩溃 / 断电 —— 退出流程根本不跑。那种情况靠启动时扫一遍
/// （[`close_agent_spawned`] 的姊妹：`cleanup_stale_browsers`）。两层都要有。
fn close_agent_spawned() {
    let n = legion_core::browser::registry::close_all();
    if n > 0 {
        eprintln!("[quit] 关掉了 {n} 个浏览器（legion 起的，跟着一起收）");
    }
    // ⭐ 后台任务也一起收（issue #495 阶段 ④）
    //
    // ## 为什么就挂在这里
    //
    // 同一个判据：**legion spawn 的就归 legion 收**（用户 2026-11-12 拍：
    // 「其实随着 legion 一起杀也是合理。因为毕竟是 legion agent 起的。」）
    //
    // 而且这里是**三条退出路径共用的那一个点**（菜单 Cmd+Q / 关窗红灯 / 信号）。
    // 各写一遍必然漂移，而且很容易漏掉某一条 —— 浏览器的账已经记过一次。
    //
    // ## ⚠️ 顺序：在 `drain_running` 之后
    //
    // 跟浏览器同一个理由：刚被叫停的 agent 可能正在等一个后台任务的结果。
    // 先杀进程会让它报一个完全无关的错（而且那错会被当成「abort 引发的真问题」）。
    //
    // ## ⚠️ 这里**不发结束通知**
    //
    // 整个进程都要没了，通知没人接（agent 的 runtime 也在退）。
    // `ProcessNotifier` 的文档里写明了这一条。
    let m = legion_core::processes::close_all();
    if m > 0 {
        eprintln!("[quit] 停掉了 {m} 个后台任务（legion 起的，跟着一起收）");
    }
}

/// **有人正在确认退出吗** —— 防重入（连点红灯不能弹两个框）。
///
/// 为什么用 `static` 而不是 App 状态：它就是进程级的一个布尔，
/// 不需要跟 Tauri 的生命周期绑；而且 `on_window_event` 回调拿不到 `State<T>` 的便利。
///
/// ⚠️ **一旦设上就不重置** —— 用户确认之后应用就要退了，没有"回来了"这个分支。
///   取消不退的话，在确认回调里把它清回去（见 `confirm_quit_and_exit`）。
static EXIT_CONFIRMING: AtomicBool = AtomicBool::new(false);

/// 弹退出确认框；确认了就**收尾后退**。
///
/// @param reason 这是从哪条路来的（`"menu"` / `"close"`）—— 只影响文案，
///               不影响行为（两条路必须完全一样，用户 2026-11-11 拍板）。
pub fn confirm_quit_and_exit<R: Runtime>(app: &AppHandle<R>, reason: QuitReason) {
    /*
     * ⚠️ **防重入**：用户可能连点红灯 / 连按 Cmd+Q。
     * 不加这道闸，会弹出两个确认框 —— 点"取消"也只取消其中一个。
     */
    if EXIT_CONFIRMING.swap(true, Ordering::SeqCst) {
        return;
    }

    /*
     * ⚠️ 用 `show(回调)` 而不是 `blocking_show()`。
     *
     * 这个回调跑在 **主线程**（菜单事件和窗口事件都是从 AppKit 主 runloop 派发的），
     * `blocking_show()` 会在这里原地等用户点按钮 ⇒ **死锁**（主线程被占着，对话框画不出来）。
     *
     * `show()` 是"弹出来就返回"，结果走回调 —— 那才是对的。
     */
    let handle = app.clone();
    app.dialog()
        .message(reason.message())
        .title("退出 legion")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "退出".to_string(),
            "取消".to_string(),
        ))
        .show(move |confirmed| {
            if !confirmed {
                // 取消 ⇒ 放回闸（用户可以之后再次尝试退出），窗口/应用原样待着
                EXIT_CONFIRMING.store(false, Ordering::SeqCst);
                return;
            }
            // 确认 ⇒ 先收尾再退。⚠️ 这里**不重置** EXIT_CONFIRMING：正在退，不能再弹
            quit_after_drain(handle);
        });
}

/// 退出请求的**来源** —— 只影响文案，不影响行为。
///
/// ## 为什么文案要分
///
/// 用户点红灯时心里想的是「关掉这个窗口」，而实际后果是**整个应用退出**
/// （因为我们只有一个窗口，窗口全关 = 应用退）。
/// 文案直接说"退出 legion"会让他意外；说清楚"关窗口 = 退出"才是诚实的。
///
/// ⚠️ **行为必须一样**（用户 2026-11-11 拍板 B：两条路走同一套），
///    只是说法贴合场景 —— 别把文案差异误读成"红灯不退出"。
#[derive(Debug, Clone, Copy)]
pub enum QuitReason {
    /// 菜单「退出 legion」/ Cmd+Q
    ///
    /// ⚠️ **只在 macOS 上存在**（issue #657）—— Windows / Linux 不建菜单，
    /// 这个来源根本不会出现；留着它在那两个平台上就是个永不构造的变体。
    #[cfg(target_os = "macos")]
    Menu,
    /// 关窗口（红灯 / Cmd+W）—— 仅在**托盘不可用**时才走到这（见 tray.rs）
    CloseWindow,
    /// 托盘菜单「退出 legion」—— 全平台都有（不像 `Menu` 只在 mac）
    TrayMenu,
}

impl QuitReason {
    fn message(self) -> &'static str {
        match self {
            #[cfg(target_os = "macos")]
            Self::Menu => "确定要退出 legion 吗？",
            /*
             * ⚠️ 把「关窗口 = 退出」说在前面。
             * legion 是单窗口应用，关掉它就什么都没了 —— 用户有权知道这一点，
             * 而不是点完红灯才发现应用整个退了。
             */
            Self::CloseWindow => "关闭窗口会退出 legion。确定吗？",
            Self::TrayMenu => "退出 legion 会先收尾正在运行的 agent，确定吗？",
        }
    }
}

/// **关窗请求**（红灯 / Cmd+W）—— 在 `on_window_event` 里调。
///
/// ## 我们的现状与选择
///
/// 之前**没处理任何关窗事件** ⇒ Tauri 默认行为：窗口没了，全没了就退应用。
/// 也就是说 **点红灯 ≈ 直接退出，没有任何提示**，而且不走 Cmd+Q 那个确认框。
///
/// 用户 2026-11-11 拍板 B：**红灯走同一套确认 + 收尾**。
///
/// ## ⚠️ 为什么必须 `prevent_close()`
///
/// 不拦的话窗口在事件回调里就已经开始关闭了，对话框弹出来时背景已经在拆 ——
/// 用户点"取消"也回不去了。
///
/// ⇒ 拦下来 ⇒ 问 ⇒ 确认了才走 `quit_after_drain`（它会 `exit(0)`，
///   `exit` 自己会把窗口收掉，不需要我们手动 close）。
pub fn on_close_requested<R: Runtime>(window: &tauri::Window<R>, api: &tauri::CloseRequestApi) {
    /*
     * ⭐ 先拦下 —— 无论随后是隐藏还是确认退出，都不能让窗口走 Tauri 默认销毁。
     */
    api.prevent_close();
    /*
     * ⭐⭐ **关窗 = 隐藏到托盘**（2026-12-12，煊派单方案第 1 条）。
     *
     * 托盘建成功时，红灯 / Alt+F4 / 任务栏关闭一律隐藏窗口，应用继续跑，
     * agent 不会被 drain、不会被 abort。想真正退出走托盘菜单「退出 legion」。
     *
     * ⚠️ 托盘**没**建起来（Linux 无 tray / 起 tray 失败）时 `tray::on_close` 返回 false，
     *    这里立刻退回原来的「确认 + 收尾 + 退出」—— 不让应用变成关不掉的孤儿。
     *    这条兜底是 `on_close` 返回 bool 的全部理由。
     */
    if crate::tray::on_close(window) {
        return;
    }
    confirm_quit_and_exit(window.app_handle(), QuitReason::CloseWindow);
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
#[cfg(unix)]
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
             *
             * ⚠️ 同样**先停泵再 drain**（跟 `quit_after_drain` 同一条判据）。
             *    两条路径的 drain 各写一份，但「关水龙头」这个动作
             *    共用 [`stop_mail_pump`] 一处实现。
             */
            stop_mail_ingress(&app);
            stop_mail_outbound(&app);
            stop_mail_pump(&app);
            drain_blocking(&app);
            // ⭐ 浏览器在 drain 之后关（理由见 `close_agent_spawned` 的注释）
            close_agent_spawned();
            /*
             * ⚠️ 用 `app.exit(0)` 而不是 `std::process::exit`：
             *    前者走 Tauri 的退出流程（会发 `RunEvent::Exit`）⇒
             *    `session_end` 那条日志能正常写上，下次启动不会被当成崩溃。
             */
            app.exit(0);
        }
    });
}

/// Windows：**没有 SIGTERM / SIGINT 这回事**，所以没有对应的守卫可装。
///
/// ## 为什么是空实现而不是「换个机制」
///
/// Windows 上「用户想退出」只有两条路：关窗、菜单退出。两条都走
/// [`confirm_quit_and_exit`] → [`quit_after_drain`]（**异步**版），
/// 收尾逻辑一样跑（`drain_running` → `close_agent_spawned` → `exit`）。
///
/// 也就是说：这里缺的不是「一个 Windows 版信号守卫」，而是
/// **「Windows 根本没有 SIGTERM / SIGINT」**。
/// 上面那个 unix 版存在的唯一理由，是补偿「信号不经过事件循环」——
/// 这个问题在 Windows 上不存在。
///
/// ⚠️ 真正的硬杀（任务管理器结束进程 / `TerminateProcess`）在所有平台上
///    都收不到通知，那不是这一段能解决的。
#[cfg(not(unix))]
pub fn install_signal_guard<R: Runtime>(_app: AppHandle<R>) {}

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
///
/// `pub` 是因为**三条退出路径共用它**（Cmd+Q 菜单 / 关窗 / 信号）：
/// 收尾逻辑只能有一份，三处各写一遍必然漂移。
pub async fn drain_running<R: Runtime>(app: &AppHandle<R>) {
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
#[cfg(unix)]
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

    /// 关窗和菜单的文案必须**说清楚各自的后果**（2026-11-11 用户拍板 B）。
    ///
    /// ⚠️ 2026-12-12 起关窗在托盘就绪时是「隐藏」，不再走这条文案；
    ///    这条 `CloseWindow` 只在**托盘没建起来**的兜底路径上出现 —— 那时关窗确实退出，
    ///    所以文案仍须点明「会退出」，不能含糊。
    #[test]
    fn 关窗兜底文案要说清楚会退出应用() {
        let close = QuitReason::CloseWindow.message();
        assert!(
            close.contains("退出"),
            "关窗兜底文案必须点明会退出应用，实际：{close}"
        );
    }

    /// 托盘菜单「退出」是全平台唯一的真退出入口（2026-12-12）——
    /// 文案要说清「会收尾 agent」，让用户知道不是粗暴杀掉。
    #[test]
    fn 托盘退出文案要说清楚会收尾() {
        let msg = QuitReason::TrayMenu.message();
        assert!(
            msg.contains("收尾"),
            "托盘退出的文案应点明会收尾，实际：{msg}"
        );
        assert!(
            msg.contains("退出"),
            "托盘退出的文案应点明是退出，实际：{msg}"
        );
    }

    /// 菜单那条就是普通退出确认。
    ///
    /// ⚠️ **只有 macOS 有菜单**（issue #657）—— Windows / Linux 上没有 `QuitReason::Menu`，
    /// 所以这条判据也跟着平台走，而不是删掉。
    #[cfg(target_os = "macos")]
    #[test]
    fn 菜单的文案要问是否退出() {
        let menu = QuitReason::Menu.message();
        assert!(menu.contains("退出"), "菜单文案应问是否退出，实际：{menu}");
    }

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
