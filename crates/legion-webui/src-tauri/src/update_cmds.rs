//! **更新检查 / 下载 / 安装**（#700 S4b）。
//!
//! 契约在前端 `lib/ipc/contract.ts`，本文件是它的另一半。
//!
//! ## ⚠️ 这一段为什么算「壳」，不算越线
//!
//! AGENTS.md §3 的铁律是「壳只放窗口 + IPC 转发，业务逻辑进 `legion-core`」。
//! 更新器是**例外且应当的例外** —— 跟 `auth_cmds` / `clipboard_cmds` 同类，
//! 属于**平台原语**：
//!
//! | | 为什么不能进 core |
//! |---|---|
//! | 依赖 `tauri::AppHandle` | core **不依赖 tauri**（它能单跑） |
//! | `install()` 要退出/重启进程 | 那是壳的生命周期，core 没有进程 |
//! | `pkexec` 弹的是**这个进程**的父窗口 | 同上 |
//!
//! 判据仍然是「有没有业务判断」：这里全是**翻译** —— 把插件的 `Error`
//! 翻成前端的联合类型、把进度回调翻成事件。**没有一个 `if` 是在决定要不要更新**
//! （那个判断在插件的版本比较器里）。
//!
//! ## ⭐ 三态不能塌成两态
//!
//! `已是最新` / `有新版本` / `检查失败(原因)` 是**三件事**。
//!
//! 最常见的错法：网络一挂就 `return Ok(false)` ⇒ 界面显示「已是最新」。
//! 用户以为自己是最新版，**可能几年都是**，而且永远不会有人发现 ——
//! 「拿不到状态绝不能降级成已是最新」。
//!
//! ⇒ 本模块的 `update_check` **不返回 `Result`**：每一种结局都是一个
//! 显式的枚举变体，前端 `switch` 必须穷举。`Result::Err` 在这里反而更差 ——
//! Tauri 把它转成 Promise reject，前端一个 `catch` 就把三种失败原因吞成一种。
//!
//! ## ⭐ 用户取消 ≠ 失败
//!
//! Linux 上安装要弹 polkit 密码框。**用户点「取消」是他的选择，不是故障。**
//! 插件把它报成 `Error::AuthenticationFailed`，这里**必须拆出来** ——
//! 否则用户看到「更新失败」，会以为是我们坏了，然后来报 bug。
//!
//! ## ⚠️ Windows 上 `install()` 不会返回
//!
//! 插件在 Windows 上 `std::process::exit(0)`（把安装器拉起来之后）。
//! ⇒ 前端**收不到** `update_install` 的返回值。
//! 这不是 bug，是设计：前端必须把「调用后 N 秒没回来」当成**正常**，
//! 而不是当成超时失败（见 `contract.ts` 里那段说明）。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

/// 下载进度事件名 —— 前端 `listen` 这个。
///
/// ⚠️ 名字里带 `:`，跟前端其它事件（`agent-event`）的命名空间区分开。
pub const PROGRESS_EVENT: &str = "update:download-progress";

/// 进度事件的节流间隔。
///
/// ⚠️ **必须节流**：`on_chunk` 是按 HTTP 分块调的，一个 64MB 的包能有几百次。
/// 每次都 `emit` ⇒ 前端每秒重渲染几十次进度条（IPC + Svelte 更新都白烧）。
/// 200ms 对肉眼足够（5 帧/秒）。
const PROGRESS_THROTTLE: Duration = Duration::from_millis(200);

// ─────────────────────────────────────────────────────────────
// 传输形状 —— 对齐 `contract.ts` 的 `UpdateStatus`
// ─────────────────────────────────────────────────────────────

/// 状态机的一步。
///
/// ⚠️ **只加变体，别改已有名字**：前端是 `kind` 上的 `switch`（穷举检查），
/// 改名等于让那里的分支静默失效。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpdateStatus {
    /// 已是最新（或者：当前版本比线上还新 —— dev 构建时会发生）。
    UpToDate {
        /// 当前运行的版本
        current: String,
    },
    /// 线上有新版本，且还没下载。
    Available {
        current: String,
        /// 线上宣布的版本
        version: String,
        /// 发布时间（**Unix 秒**）。
        ///
        /// ⚠️ 不给格式化好的字符串：前端要按用户时区显示。
        /// 给 `OffsetDateTime` 的 `Display` 会得到 `2026-12-02 13:27:57.0 +00:00:00`
        /// 这个既不是 RFC3339 也不好看的东西，前端还得再解析一遍。
        date: Option<i64>,
        /// 更新说明（= `latest.json` 的 `notes`，由发版时 release body 的
        /// `## 用户可见` 那一节抽出来）。
        ///
        /// ⚠️ `None` 是**真实状态**（发版时没写那一节），不是「加载中」。
        /// 界面该显示「这版没有更新说明」，不该显示空白或者转圈。
        notes: Option<String>,
    },
    /// 包已经下载、**并且已经验过签名**，等用户点「安装」。
    Downloaded {
        version: String,
        /// 包多大（字节）—— 给界面显示用，也是「真的下到了东西」的证据。
        size: usize,
    },
    /// 装完了，**需要重启**才能跑到新版本（macOS / Linux）。
    ///
    /// ⚠️ Windows 上走不到这里：那边安装器一起来进程就退了（见模块文档）。
    Installed { version: String },
    /// ⭐ 用户自己取消了（polkit 密码框点了「取消」）—— **不是故障**。
    Cancelled,
    /// 失败 —— **必须带原因**，原因决定用户该做什么。
    Failed {
        reason: UpdateFailure,
        /// 原始错误文本。给日志 / 「详情」折叠用，**不该直接当主文案**：
        /// 里面会有 `minisign`、`extract_path` 这类词。
        message: String,
    },
}

/// 失败原因 —— **给代码 switch 的，不是文案**。
///
/// 跟 `AuthFailureReason` 同一个理由：不同的原因，用户该做的事**完全不同**。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateFailure {
    /// 没配端点（`tauri.conf.json` 的 `plugins.updater.endpoints` 空）。
    ///
    /// 打包错 / 配置漂了才会出现 —— **不该让用户看见**，是我们的锅。
    NotConfigured,
    /// 网络不通 / 端点 4xx-5xx / 返回的不是合法 manifest。
    ///
    /// 用户该做：等会儿重试。**不是**「已是最新」。
    Network,
    /// ⭐ 签名不对，**或者签名里的版本和端点声明的不一致**。
    ///
    /// 两种可能：
    /// ① 我们发错包了（自己人）；
    /// ② 有人在中间改了 `latest.json`（把 version 写大、url 指向旧包做降级攻击）。
    ///
    /// ⇒ **这一条最严重**，文案要把 ② 说出来，别只说「更新失败」。
    BadSignature,
    /// 当前平台在 manifest 里没有条目（比如 Linux 还没进 `platforms`）。
    ///
    /// 用户该做：手动去下载页装。不该装作「已是最新」。
    UnsupportedPlatform,
    /// 下载成功但装不上（deb 装失败 / 写盘失败 / 回滚也失败）。
    InstallFailed,
    /// 说不清。
    Unknown,
}

/// 失败 + 取消的二选一 —— `Error::AuthenticationFailed` 走后者。
enum Classified {
    Failed {
        reason: UpdateFailure,
        message: String,
    },
    Cancelled,
}

/// 把插件的 `Error` 翻成前端的联合类型。
///
/// ⚠️ `Error` 是 `#[non_exhaustive]` ⇒ **必须**有 `_` 兜底。
/// 兜底给 `Unknown` 而不是 `Network`：新版本插件加的错误我们没见过，
/// 说「未知」是诚实，猜成「网络」会让用户一直重试。
fn classify(err: tauri_plugin_updater::Error) -> Classified {
    use tauri_plugin_updater::Error as E;

    let message = err.to_string();
    let reason = match &err {
        // ── 配置问题（我们的锅） ──
        // `InsecureTransportProtocol` 也算：endpoints 写了 http，那是配错，
        // 不是网络问题（release 构建下它在**解析配置时**就报，请求都没发出去）。
        E::EmptyEndpoints | E::InsecureTransportProtocol => UpdateFailure::NotConfigured,

        // ── ⭐ 用户取消（不是失败） ──
        // polkit 密码框点了取消 / 认证超时。**必须单独一档**：见模块文档。
        E::AuthenticationFailed => return Classified::Cancelled,

        // ── ⭐ 签名 / 版本绑定 ──
        // `SignedVersionMismatch` / `MissingSignedVersion` 跟 `Minisign` 归一类：
        // 三者都是「这个包不是我们为这个版本签的那个包」。
        E::SignedVersionMismatch { .. }
        | E::MissingSignedVersion
        | E::Minisign(_)
        | E::Base64(_)
        | E::SignatureUtf8(_) => UpdateFailure::BadSignature,

        // ── 平台没条目 ──
        E::TargetNotFound(_) | E::TargetsNotFound(_) | E::UnsupportedOs | E::UnsupportedArch => {
            UpdateFailure::UnsupportedPlatform
        }

        // ── 网络 ──
        E::ReleaseNotFound | E::Network(_) | E::Reqwest(_) => UpdateFailure::Network,

        // ── 装不上 ──
        E::DebInstallFailed
        | E::PackageInstallFailed
        | E::InvalidUpdaterFormat
        | E::BinaryNotFoundInArchive
        | E::TempDirNotFound
        | E::TempDirNotOnSameMountPoint
        | E::PreviousAppNotRestored(_) => UpdateFailure::InstallFailed,

        // ── 兜底（插件加了新错误，我们不认识） ──
        _ => UpdateFailure::Unknown,
    };

    Classified::Failed { reason, message }
}

fn failed(err: tauri_plugin_updater::Error) -> UpdateStatus {
    match classify(err) {
        Classified::Failed { reason, message } => UpdateStatus::Failed { reason, message },
        Classified::Cancelled => UpdateStatus::Cancelled,
    }
}

// ─────────────────────────────────────────────────────────────
// 进程内状态 —— 「检查到的那次更新」
// ─────────────────────────────────────────────────────────────

/// 存「已经检查出来、还没装掉」的那次更新。
///
/// ## ⚠️ 为什么要有它（而不是每个命令各自 check 一遍）
///
/// 三段式（检查 → 下载 → 安装）里，**版本必须是同一个**。
/// 每段都重新 `check()` 会有两个后果：
/// ① 多打两次网络（限流 / 慢）；
/// ② 更坏：用户看着 0.6.2 的公告点「下载」，中途线上发了 0.6.3，
///    第二段 check 拿到 0.6.3 ⇒ **装上的版本和用户看到的公告对不上**。
///
/// ⇒ `download` / `install` 都带上 `expected_version`，跟这里存的比，
///    不一致就拒 —— 让「看到什么」和「装什么」是同一个事实。
#[derive(Default)]
pub struct UpdateState {
    inner: Mutex<Option<Session>>,
}

struct Session {
    update: Update,
    /// `download` 之后才有。
    ///
    /// ⚠️ 存**字节**不是路径：插件的 `install()` 收 `&[u8]`。
    /// 落盘再读回来只多一次 IO，还多一个「临时文件被清了」的失败态。
    /// 代价是下载期间内存里压着一个包（msi 17MB / dmg 26MB / deb 16MB）——
    /// 装完或取消就还回去。
    bytes: Option<Vec<u8>>,
}

impl UpdateState {
    /// 丢掉手上的这次更新（用户点「以后再说」/ 重新检查前）。
    fn clear(&self) {
        if let Ok(mut g) = self.inner.lock() {
            *g = None;
        }
    }
}

// ─────────────────────────────────────────────────────────────
// IPC 命令
// ─────────────────────────────────────────────────────────────

/// **检查更新** —— 一次网络往返，不发包。
///
/// 返回**永远**是 `UpdateStatus`，不是 `Result`：见模块文档「三态不能塌成两态」。
#[tauri::command]
pub async fn update_check(app: AppHandle) -> UpdateStatus {
    // 上一次的结果作废 —— 用户要么改主意了，要么这是手动重查。
    app.state::<UpdateState>().clear();

    let updater = match app.updater() {
        Ok(u) => u,
        Err(e) => return failed(e),
    };

    match updater.check().await {
        // `None` = 端点回 204 或者版本不比当前新。**两种都真的是最新。**
        Ok(None) => UpdateStatus::UpToDate {
            current: env!("CARGO_PKG_VERSION").to_string(),
        },
        Ok(Some(update)) => {
            let status = UpdateStatus::Available {
                current: update.current_version.clone(),
                version: update.version.clone(),
                date: update.date.map(|d| d.unix_timestamp()),
                notes: update.body.clone(),
            };
            // ⚠️ 先存、再返回：`download` 只认这里存的那个。
            if let Ok(mut g) = app.state::<UpdateState>().inner.lock() {
                *g = Some(Session {
                    update,
                    bytes: None,
                });
            }
            status
        }
        Err(e) => failed(e),
    }
}

/// **下载** —— 下完就验签，验不过不会有字节留下。
///
/// `expected_version` 是用户在界面上看到的那个版本。跟 state 里存的不一致
/// ⇒ 拒（见 `UpdateState` 的文档）。
#[tauri::command]
pub async fn update_download(app: AppHandle, expected_version: String) -> UpdateStatus {
    // 先把 update 从 state 里取出来。
    //
    // ⚠️ 取出来而不是借用：`download` 要 await 好几秒（其实是几十秒），
    //    拿锁跨 await 会把这个 Mutex 变成全局瓶颈（`install` 就进不来了）。
    let update = {
        let state = app.state::<UpdateState>();
        let Ok(mut g) = state.inner.lock() else {
            return UpdateStatus::Failed {
                reason: UpdateFailure::Unknown,
                message: "更新状态锁不可用".into(),
            };
        };
        match g.as_ref() {
            None => {
                return UpdateStatus::Failed {
                    reason: UpdateFailure::Unknown,
                    message: "还没有检查到可下载的更新（先调 update_check）".into(),
                }
            }
            Some(s) if s.update.version != expected_version => {
                return UpdateStatus::Failed {
                    reason: UpdateFailure::Unknown,
                    message: format!(
                        "要下载的版本（{expected_version}）和检查到的版本（{}）不一致，请重新检查",
                        s.update.version
                    ),
                }
            }
            Some(_) => g.take().unwrap(),
        }
    };

    let version = update.update.version.clone();

    // 进度事件。闭包是 `FnMut`，被 `download` 在每一次 HTTP 分块时调用。
    //
    // ⚠️ 这里捕获的是 `AppHandle` 的克隆，不是 `&AppHandle` ——
    //    闭包要活到 `download().await` 结束，借用活不了那么久。
    let emitter = app.clone();
    let mut last_emit = Instant::now();
    let mut downloaded: u64 = 0;

    let result = update
        .update
        .download(
            move |chunk_len, content_len| {
                downloaded += chunk_len as u64;
                let done = content_len.is_some_and(|t| downloaded >= t);
                if last_emit.elapsed() >= PROGRESS_THROTTLE || done {
                    last_emit = Instant::now();
                    let _ = emitter.emit(
                        PROGRESS_EVENT,
                        Progress {
                            downloaded,
                            total: content_len,
                        },
                    );
                }
            },
            || {},
        )
        .await;

    match result {
        // ⭐ `download` 内部**已经验过签名**（`verify(&buffer)` 在返回前）。
        //    所以走到这里 = 字节是好的。再验一遍没意义，验签的判据只有一处。
        Ok(bytes) => {
            let size = bytes.len();
            if let Ok(mut g) = app.state::<UpdateState>().inner.lock() {
                *g = Some(Session {
                    update: update.update,
                    bytes: Some(bytes),
                });
            }
            UpdateStatus::Downloaded { version, size }
        }
        Err(e) => failed(e),
    }
}

/// **安装** —— 用完就把 state 清空（几 MB 的字节不要留着）。
///
/// ## ⚠️ 三平台的差别（都是平台的，不是我们的选择）
///
/// | | 行为 | 前端看到 |
/// |---|---|---|
/// | Windows | 拉起 msi 安装器后 `exit(0)` | **调用不返回**（正常） |
/// | macOS | 替换 `.app` 后返回 | `Installed{..}` ⇒ 提示重启 |
/// | Linux | `pkexec dpkg -i` 装完返回 | `Installed{..}` ⇒ 提示重启 |
///
/// ⚠️ Linux 走的是插件内置的 `install_deb`（`pkexec` → zenity/kdialog → `sudo`
/// 三层兜底）。**我们没有自己写这一段** —— 判断依据是：打包时二进制里的
/// `__TAURI_BUNDLE_TYPE_VAR_DEB` 标记（`tauri-utils` 的 `bundle_type()` 读它），
/// 有它插件才走 deb 分支而不是 AppImage 分支。
#[tauri::command]
pub async fn update_install(app: AppHandle, expected_version: String) -> UpdateStatus {
    let session = {
        let state = app.state::<UpdateState>();
        let Ok(mut g) = state.inner.lock() else {
            return UpdateStatus::Failed {
                reason: UpdateFailure::Unknown,
                message: "更新状态锁不可用".into(),
            };
        };
        match g.take() {
            None => {
                return UpdateStatus::Failed {
                    reason: UpdateFailure::Unknown,
                    message: "没有待安装的更新（先下载）".into(),
                }
            }
            Some(s) if s.update.version != expected_version => {
                return UpdateStatus::Failed {
                    reason: UpdateFailure::Unknown,
                    message: format!(
                        "要安装的版本（{expected_version}）和下载的版本（{}）不一致，请重新检查",
                        s.update.version
                    ),
                }
            }
            Some(s) => s,
        }
    };

    let Some(bytes) = session.bytes else {
        return UpdateStatus::Failed {
            reason: UpdateFailure::Unknown,
            message: "包还没下载（先调 update_download）".into(),
        };
    };

    let version = session.update.version.clone();

    // ⚠️ 必须 `spawn_blocking`：插件的 `install()` 是**同步**的，
    //    Linux 上它在 `pkexec ... .status()` 里等用户输密码 —— 几秒到几十秒。
    //    直接在 async 上下文里调会把 tokio worker 钉住（界面/IPC 一起卡）。
    let handle = tauri::async_runtime::spawn_blocking(move || session.update.install(&bytes));

    match handle.await {
        // spawn_blocking 自己的 JoinError（线程 panic / runtime 关了）
        Err(e) => UpdateStatus::Failed {
            reason: UpdateFailure::Unknown,
            message: format!("安装线程异常：{e}"),
        },
        Ok(Ok(())) => UpdateStatus::Installed { version },
        Ok(Err(e)) => failed(e),
    }
}

/// 丢掉手上的更新（用户点「以后再说」）—— 把下载的字节还回去。
#[tauri::command]
pub fn update_discard(app: AppHandle) {
    app.state::<UpdateState>().clear();
}

/// 重启到新版本（macOS / Linux 装完必须重启）。
///
/// ⚠️ Windows 上装完进程已经退了，这个命令不会被执行到；
///    新版由安装器自己拉起（msi 带 `AUTOLAUNCHAPP=True`）。
#[tauri::command]
pub fn update_relaunch(app: AppHandle) {
    app.restart()
}

#[derive(Clone, Serialize)]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

/// `classify` 的单测。
///
/// ## ⚠️ 为什么这个纯函数值得四条测试
///
/// 它决定的是**用户看到什么**，而错法**不报错**：
///
/// - 把 `AuthenticationFailed` 归到 `InstallFailed` ⇒ 用户在 polkit 框上点了取消，
///   界面却说「更新失败」（然后他来报 bug，而其实是他的选择）
/// - 把 `SignedVersionMismatch` 归到 `Unknown` ⇒ 降级攻击的告警被埋在一句「出了点意外」里
///
/// 两个都是**能编译、能跑、结果错**。
#[cfg(test)]
mod tests {
    use super::*;
    use tauri_plugin_updater::Error as E;

    /// 取出失败原因；如果被归成「取消」就当作测试失败（靠它区分两档）
    fn reason_of(err: E) -> UpdateFailure {
        match classify(err) {
            Classified::Failed { reason, .. } => reason,
            Classified::Cancelled => panic!("期望当成失败，实际归成了「用户取消」"),
        }
    }

    #[test]
    fn auth_failure_is_cancelled_not_failed() {
        // polkit 密码框点取消 —— **用户的选择，不是故障**
        assert!(matches!(
            classify(E::AuthenticationFailed),
            Classified::Cancelled
        ));
    }

    #[test]
    fn signature_family_is_bad_signature() {
        assert_eq!(
            reason_of(E::MissingSignedVersion),
            UpdateFailure::BadSignature
        );
        assert_eq!(
            reason_of(E::SignedVersionMismatch {
                signed: "0.6.1".into(),
                announced: "0.6.2".into(),
            }),
            UpdateFailure::BadSignature
        );
    }

    #[test]
    fn target_errors_are_unsupported_platform() {
        assert_eq!(
            reason_of(E::TargetNotFound("linux-x86_64".into())),
            UpdateFailure::UnsupportedPlatform
        );
        assert_eq!(
            reason_of(E::TargetsNotFound(vec!["a".into(), "b".into()])),
            UpdateFailure::UnsupportedPlatform
        );
        assert_eq!(
            reason_of(E::UnsupportedOs),
            UpdateFailure::UnsupportedPlatform
        );
        assert_eq!(
            reason_of(E::UnsupportedArch),
            UpdateFailure::UnsupportedPlatform
        );
    }

    #[test]
    fn network_family_is_network() {
        assert_eq!(reason_of(E::ReleaseNotFound), UpdateFailure::Network);
        assert_eq!(
            reason_of(E::Network("status 502".into())),
            UpdateFailure::Network
        );
    }

    #[test]
    fn install_family_is_install_failed() {
        for err in [
            E::DebInstallFailed,
            E::PackageInstallFailed,
            E::InvalidUpdaterFormat,
            E::BinaryNotFoundInArchive,
            E::TempDirNotFound,
            E::TempDirNotOnSameMountPoint,
            E::PreviousAppNotRestored(std::path::PathBuf::from("/tmp/x")),
        ] {
            assert_eq!(reason_of(err), UpdateFailure::InstallFailed);
        }
    }

    #[test]
    fn config_errors_are_not_configured() {
        assert_eq!(reason_of(E::EmptyEndpoints), UpdateFailure::NotConfigured);
        assert_eq!(
            reason_of(E::InsecureTransportProtocol),
            UpdateFailure::NotConfigured
        );
    }

    /// ⚠️ 守「取消」和「失败」是**互斥**的：
    /// 上面那条只证明 AuthenticationFailed ⇒ 取消；这条反向证明
    /// 「没有别的错误被误归到取消」（误归的话用户点重试会毫无反应，因为界面
    /// 认为他自己取消的）。
    #[test]
    fn only_auth_failure_is_cancelled() {
        let not_cancelled = [
            E::EmptyEndpoints,
            E::ReleaseNotFound,
            E::UnsupportedOs,
            E::MissingSignedVersion,
            E::DebInstallFailed,
            E::Network("x".into()),
        ];
        for err in not_cancelled {
            assert!(
                matches!(classify(err), Classified::Failed { .. }),
                "有错误被误归成了「用户取消」"
            );
        }
    }
}
