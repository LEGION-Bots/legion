//! **会话附件的落盘与过期清理** —— 贴图（剪贴板图片）回家 + 按时清理（#1097）。
//!
//! ══════════════════════════════════════════════════════════════
//! 为什么这件事需要一层「策略」，而不只是「换个目录」
//! ══════════════════════════════════════════════════════════════
//! 贴进来的图**本质是缓存**，不是用户资产：
//!
//! · 它的生命周期跟着**那段聊天**走，而不是跟着用户的文件走；
//! · 用户从来没有「管理」过它，也不该被要求去管理；
//! · 丢了它，坏的是「这条消息少一张图」，不是「我丢了个东西」。
//!
//! 以前落 `tempfile` 的系统临时目录，等于**把清理权交给 OS** ——
//! 什么时候清、清多少、清不清，全看系统心情（Windows 的存储感知、
//! 磁盘清理工具、`%TEMP%` 的手动清理都会动它）。后果实测过：
//! 103 个唯一贴图里 28 个在某天之后就不再存在（#1097），
//! 而**没人知道是哪一天、因为什么**没的。
//!
//! ⇒ 换成「自己的目录 + 自己的保留期」：位置可预期、清理可解释、
//!    「为什么没了」有答案（保留期到了）。这跟「往用户家目录堆几个 G」
//!    的区别就在**这里有闸门**：到期就删，不涨。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 这里**只管磁盘上的附件**，不碰 `chat_message`
//! ══════════════════════════════════════════════════════════════
//! 消息正文里的 `![](路径)` 是**用户的历史记录**，一个字都不改。
//! 图没了之后那段 markdown 只是一条指向不存在文件的引用 ——
//! 渲染侧的 `img-fallback.ts`（`attachImageFallback`）把它换成
//! 「文件已失效」占位角标，属**优雅降级**，不是崩。
//!
//! ⚠️ 别在清理时顺手去改消息正文（把路径抹成「[图片已失效]」之类）：
//!    那会**篡改历史记录**，而且改写是不可逆的 —— 用户哪天把
//!    `LEGION_ATTACHMENT_KEEP_DAYS` 调大也回不来了。
//!
//! ══════════════════════════════════════════════════════════════
//! 布局：按天分目录
//! ══════════════════════════════════════════════════════════════
//! ```text
//! ~/.legion/attachments/
//! ├── 2026-11-27/
//! │   ├── legion-paste-a1b2c3d4.png
//! │   └── legion-paste-e5f6a7b8.png
//! └── 2026-11-28/
//!     └── …
//! ```
//!
//! **为什么按天分目录，而不是散着放 + 按 mtime 判断**：
//!
//! | 判据 | 后果 |
//! |---|---|
//! | 散着放、按文件 `mtime` | 拷备份 / 移动目录 / 某些同步工具会**改 mtime** ⇒ 该删的不删或不该删的删了 |
//! | 散着放、按解析文件名里的时间戳 | 文件名格式一改就静默失效（解析失败 ⇒ 当成「不认得的文件」⇒ 永远不删） |
//! | ⇐ **按天分目录** | 清理单位是**目录**，一次 `rmdir` 搞定；名字就是判据，不依赖任何文件属性 |
//!
//! 并且「删一整天」是个**用户能理解**的动作 —— 跟「我昨天之前的贴图没了」
//! 对得上，不会出现「同一个对话里的图删了一半」这种诡异状态。

use std::path::{Path, PathBuf};

/// 会话附件保留多少天。
///
/// ## 为什么是 30 天
///
/// 跟 [`crate::chat_log::TOOL_HISTORY_KEEP_DAYS`] 同一个数、同一个理由：
/// 出事基本在当天/当周查，30 天是「留足复盘窗口」和「磁盘别涨」之间的折中。
///
/// ⚠️ 但它**不跟** `LEGION_TOOL_KEEP_DAYS` 联动：那个现在被设成 7 天
/// （工具结果 99% 是噪音），而贴图是**用户自己贴进来的东西**，
/// 拿 7 天清掉太狠。两个保留期各自独立、各自可配。
pub const ATTACHMENT_KEEP_DAYS: i64 = 30;

/// 覆盖保留天数的环境变量。
///
/// | 值 | 行为 |
/// |---|---|
/// | 没设 | [`ATTACHMENT_KEEP_DAYS`] |
/// | 正整数 | 用它 |
/// | `0` / 负数 / 解析不了 | **不清理**（并 `eprintln` 一句）|
///
/// ⚠️ 表里最后一行是**故意**的，跟 [`crate::chat_log::TOOL_TTL_ENV`] 同一条纪律：
/// 写错时回落到默认值 = 「用户以为关掉了，实际照删」。删数据宁可不动 ——
/// 少清一次只是多占点盘，多清一次是图没了。
pub const ATTACHMENT_TTL_ENV: &str = "LEGION_ATTACHMENT_KEEP_DAYS";

/// 附件目录名里的日期格式（定宽，字典序 == 时间序）。
const DAY_FMT: &str = "%Y-%m-%d";

/// 一次清理的战果。全 `0` = 今天没东西可清（**正常**，不是失败）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AttachmentPruneStats {
    /// 用的截止日（`YYYY-MM-DD`）：目录名 **严格小于** 它的才删。
    pub cutoff: String,
    /// 删掉的日期目录数。
    pub days_removed: usize,
    /// 跟着删掉的文件数（删之前数的）。
    pub files_removed: usize,
    /// 跟着回收的字节数（删之前算的）。
    pub bytes_freed: u64,
    /// 删失败的目录数。`0` 是正常；非 `0` 时目录还在、下次启动会再试。
    pub failures: usize,
    /// 因为**是 mail 的 blob**（`legion-mail-*`）而没删的文件数。
    ///
    /// ⚠️ 这些文件归 mail 的 sweeper 按「文件层判据」管（#1678 A 段）——
    /// 这里只跳过、不删。它们的日期目录**因此留了下来**（不空）。
    pub mail_blobs_skipped: usize,
}

impl AttachmentPruneStats {
    /// 什么都没删 —— 启动时不值得为它打一行日志。
    pub fn is_empty(&self) -> bool {
        self.days_removed == 0 && self.failures == 0
    }
}

/// 保留天数：环境变量优先，缺省 [`ATTACHMENT_KEEP_DAYS`]。
///
/// `None` = **不清理**（写错 / `0` / 负数都走这条，见 [`ATTACHMENT_TTL_ENV`] 的表）。
pub fn attachment_keep_days() -> Option<i64> {
    let Ok(raw) = std::env::var(ATTACHMENT_TTL_ENV) else {
        return Some(ATTACHMENT_KEEP_DAYS);
    };
    match raw.trim().parse::<i64>() {
        Ok(d) if d > 0 => Some(d),
        Ok(d) => {
            eprintln!(
                "[legion] {ATTACHMENT_TTL_ENV}={d} ⇒ 附件清理关闭\
                 （0/负数是「关」，不是「立刻全删」）"
            );
            None
        }
        Err(_) => {
            eprintln!(
                "[legion] {ATTACHMENT_TTL_ENV} 不是整数（收到 {raw:?}）⇒ 附件清理关闭\
                 （不回落默认值：写错时宁可不删）"
            );
            None
        }
    }
}

/// 某个日期（按**本地时区**，`days_ago` 天前）的目录名 `YYYY-MM-DD`。
///
/// ⚠️ **为什么用本地时区**：这个目录名的唯一读者是用户（他在文件管理器里看）
/// 和「今天/昨天」这个直觉。用 UTC 的话，东八区在 08:00 之前贴的图会被
/// 记到「昨天」那个目录里 —— 用户看着别扭，而**没有任何技术收益**。
///
/// ⚠️ 它跟 `chat_*.started_at`（UTC 带 `Z`）**不是同一个时间轴**，也不该互相比。
/// 这里只跟「目录名之间」比，两边都本地，自洽。
pub fn day_dir_name(days_ago: i64) -> String {
    let d = chrono::Local::now() - chrono::Duration::days(days_ago);
    d.format(DAY_FMT).to_string()
}

/// 给定 unix 秒，算出它**本地时区**的日期目录名 `YYYY-MM-DD`（跟 [`day_dir_name`] 同一个口径）。
///
/// 何时需要它：调用方手上有一个**算好的时刻**（而不是「现在」）——
/// 比如 mail 的 sweeper 用 `now - ttl` 算 `cutoff`，要给「日期目录名」一条路
/// （#1678 的孤儿回收）。别在那边重新用 `chrono::Local::now()`：那样就跟
/// 「给进去的 now」不是同一个时间轴了（测试也给不了确定的时刻）。
///
/// `None` = 那个时刻本地区域解不出来（实测碰不到；碰到就不做按日期挑的活）。
pub fn day_name_of(secs: i64) -> Option<String> {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|d| d.format(DAY_FMT).to_string())
}

/// 今天（本地）的附件目录。
///
/// ⚠️ 只**算路径**，不建目录 —— 建目录是调用方的事（同一个纪律：
/// `paths.rs` 只算路径）。
pub fn today_dir(root: &Path) -> PathBuf {
    root.join(day_dir_name(0))
}

/// 建好「今天」的附件目录并返回它（幂等）。
///
/// 这是**写盘前唯一该调的东西** —— 别在调用方自己拼 `root/日期`：
/// 日期格式是这里的判据（[`is_date_dir_name`] 认的形态），
/// 拼错一格（比如 `2026_11_27`）就会造出一个**永远不被清理**的目录，
/// 而且全程不报错。
pub fn ensure_today_dir(root: &Path) -> std::io::Result<PathBuf> {
    let dir = today_dir(root);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// 进程内粘贴序号 —— 同一毫秒贴两张图时不撞名。
static PASTE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 给一张新粘贴的图造文件名（**不含目录**）。
///
/// 形态：`legion-paste-<毫秒时间戳>-<进程内序号>.png`。
///
/// ⚠️ 为什么不是随机串：同一毫秒贴两张图是真实可能的（连按两次 ⌘V），
/// 而 `save_to_path` 会**静默覆盖**同名文件 —— 后一张吃掉前一张，
/// 消息里两条引用指向同一个文件。带上进程内递增序号就没有这个窗口。
///
/// ⚠️ `.png` 后缀不能省：agent 侧的 vision 工具**按扩展名**认图片。
pub fn new_paste_file_name() -> String {
    use std::sync::atomic::Ordering;
    let ms = chrono::Utc::now().timestamp_millis();
    let n = PASTE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("legion-paste-{ms}-{n}.png")
}

/// 这个目录名是不是**严格**的 `YYYY-MM-DD`。
///
/// # ⚠️ 为什么必须严格
///
/// 清理是**删目录**。判据一松，`attachments/` 下任何别的东西
/// （将来的 `tmp/`、`cache/`、别人建的 `2026-11-19-backup/`）都会被当成
/// 「过期的日期目录」删掉。
///
/// 判据：10 个字符、`4-2-2` 分组全数字、分隔符是 `-`。
/// **不**校验「这个日期真实存在」（`2026-02-31` 会被放行）——
/// 那个校验对清理没有意义：我们只比字典序，不解析它。真写错了名的目录，
/// 后果也只是「按字典序被当成某一天」，而不是删错别人的东西。
pub fn is_date_dir_name(name: &str) -> bool {
    let b = name.as_bytes();
    if b.len() != 10 {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(|c| c.is_ascii_digit());
    digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10)
}

/// 删掉 `root` 下**名字严格早于** `cutoff_day` 的日期目录里的文件。
///
/// 参数是字符串而不是 `chrono::NaiveDate`：目录名的判据就是**字典序**，
/// 定宽同形 ⇒ 字典序 == 时间序（跟 `chat_log::cutoff_days_ago` 同一条判据）。
/// 转成日期再比只会多一次可能失败的解析，不多一分正确性。
///
/// 返回值里的 `files_removed` / `bytes_freed` 是**删之前**数的
/// —— 删完就数不出来了。
///
/// # ⚠️ 逐文件删，不是 `remove_dir_all`（#1678 B 段）
///
/// 目录里可能有 **mail 的 blob**（`legion-mail-*`，见 [`MAIL_BLOB_PREFIX`]）——
/// 它们的到期判据是**文件层**的（按引用它的最晚那封信算），归 mail 的 sweeper
/// （`legion_mail::retention`）管。整目录 `remove_dir_all` 会把还活着的 blob
/// 连着删掉（晚信引的可能是早目录里的文件）⇒ 「库里有、盘上没有」。
///
/// 所以：逐文件删，**跳过 `legion-mail-*`**，删完把空目录收掉。
/// 两个机制从此不耦合：这边的目录清理只管贴图等别的文件。
///
/// # 边界
///
/// | 情形 | 行为 |
/// |---|---|
/// | `root` 不存在 | `Ok`，全 `0`（第一次启动就这样，不是错误）|
/// | `root` 不是目录 | `Ok`，全 `0`（别在这里报错打断启动）|
/// | 某个文件删失败 | 记进 `failures`，**继续删别的**，不中断 |
/// | 目录里有 `legion-mail-*` | **不删它**，记进 `mail_blobs_skipped`；目录不空 ⇒ 不收掉 |
/// | `root` 下的散文件 | **不动**（它们不是「某一天的目录」）|
/// | 名字不是严格日期 | **不动** |
///
/// 不返回值型 `io::Error` 的原因是逐条失败不该整体失败 ——
/// 一个被占用的文件（Windows 上很常见：资源管理器开着、杀毒在扫）
/// 不该让其余几天的清理也停掉。
pub fn prune_attachments(root: &Path, cutoff_day: &str) -> AttachmentPruneStats {
    let mut stats = AttachmentPruneStats {
        cutoff: cutoff_day.to_string(),
        ..Default::default()
    };

    let entries = match std::fs::read_dir(root) {
        Ok(it) => it,
        // 不存在 / 读不了 ⇒ 没东西可清，不是故障（见边界表）。
        Err(_) => return stats,
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue; // 非 UTF-8 名字不可能是我们建的日期目录
        };
        if !is_date_dir_name(name) || name >= cutoff_day {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let Ok(it) = std::fs::read_dir(&path) else {
            stats.failures += 1;
            continue;
        };

        let mut hit_failure = false;
        let mut kept_mail = 0usize;
        for f in it.flatten() {
            let fname = f.file_name();
            let fname = fname.to_string_lossy();
            if fname.starts_with(MAIL_BLOB_PREFIX) {
                // ⚠️ mail 的 blob：归 mail 的 sweeper 管，这里只跳过。
                kept_mail += 1;
                continue;
            }
            let p = f.path();
            if p.is_dir() {
                // 不该有子目录（我们是扁平落盘的）；有就不动它，也不算删掉。
                hit_failure = true;
                continue;
            }
            // 先量再删：删完就数不出来了。
            let bytes = f.metadata().map(|m| m.len()).unwrap_or(0);
            match std::fs::remove_file(&p) {
                Ok(()) => {
                    stats.files_removed += 1;
                    stats.bytes_freed += bytes;
                }
                // 删失败：文件还在、下次启动会再试。数不进 `files_removed`
                // —— 那个字段的语义是「真的没了」，不是「本来打算删」。
                Err(_) => hit_failure = true,
            }
        }
        stats.mail_blobs_skipped += kept_mail;
        if hit_failure {
            stats.failures += 1;
            continue;
        }
        // 目录空了才收掉。⚠️ 有 `legion-mail-*` 留着 ⇒ `remove_dir` 会失败
        // （ENOTEMPTY）—— 那不是故障，是「这天的 blob 还归 mail 管」。
        match std::fs::remove_dir(&path) {
            Ok(()) => stats.days_removed += 1,
            Err(_) if kept_mail > 0 => {}
            Err(_) => stats.failures += 1,
        }
    }

    stats
}

/// 启动时做一次的入口：读保留天数、算截止日、清理。
///
/// `None` = 清理被关掉（[`ATTACHMENT_TTL_ENV`] 设成了关闭值）。
/// `Some((days, stats))` = 跑了（`stats.is_empty()` 时调用方保持安静）。
///
/// ⚠️ **桌面没有 cron** ⇒ 跟 `logging` / `chat_log` 的 TTL 同一个判据：
/// 启动时做一次。代价是「一直不重启就一直不清」—— 可接受：
/// 一天贴几张图，30 天不重启也就几百 MB，不会失控。
pub fn prune_attachments_on_startup(root: &Path) -> Option<(i64, AttachmentPruneStats)> {
    let days = attachment_keep_days()?;
    let cutoff = day_dir_name(days);
    Some((days, prune_attachments(root, &cutoff)))
}

// ─────────────────────── 邮件入站附件（#1336 阶段 D） ───────────────────────

/// 邮件入站附件的前缀 —— 跟聊天贴图（`legion-paste-*`）分开（#1336 §六⑥）。
pub const MAIL_BLOB_PREFIX: &str = "legion-mail-";

/// 邮件附件的进程内序号 —— 同一毫秒落两个附件不许撞名。
static MAIL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 按**魔数**认后缀 —— 这是定后缀，**不是猜 mime**（mime 仍由上游给，不知道就 `None`）。
///
/// 只认最常见的几种；认不出就 `None`（不编一个 `.bin` 之类的假后缀）。
pub fn sniff_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("png");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.starts_with(b"%PDF-") {
        return Some("pdf");
    }
    None
}

/// 从上游给的文件名里取一个**安全的**后缀（1~8 位 ASCII 字母数字，转小写）。
///
/// 不信任上游串：路径分隔符、点、空白一律不要；取不到就 `None`（不编）。
pub fn safe_ext_from_filename(name: &str) -> Option<String> {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, ext) = file.rsplit_once('.')?;
    let ok = (1..=8).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric());
    if ok {
        Some(ext.to_ascii_lowercase())
    } else {
        None
    }
}

/// 给一封**邮件**的入站附件落盘（#1336 阶段 D）。
///
/// 位置：`<root>/<今天>/legion-mail-<毫秒>-<序号>[.<后缀>]`。
/// 返回**相对 `root`** 的路径（`<日期>/<文件名>`，分隔符统一 `/`）——
/// 库里 `mail_attachment.blob_path` 存的就是它（#1336 §七.5），读时拼根。
///
/// ⚠️ 落盘是「库里写着有 ⇒ 盘上真有」那条判据的第一步：
/// 写失败必须冒泡（调用方不推游标、下一轮重来），**不许**吞掉之后继续写行。
pub fn save_mail_blob(root: &Path, bytes: &[u8], ext: Option<&str>) -> std::io::Result<String> {
    use std::sync::atomic::Ordering;
    let dir = ensure_today_dir(root)?;
    let ms = chrono::Utc::now().timestamp_millis();
    let n = MAIL_SEQ.fetch_add(1, Ordering::Relaxed);
    let ext = ext
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{}", e.trim_start_matches('.').to_ascii_lowercase()));
    let name = format!("{MAIL_BLOB_PREFIX}{ms}-{n}{}", ext.unwrap_or_default());
    std::fs::write(dir.join(&name), bytes)?;
    // 相对路径用 `/`：DB 里那串是逻辑路径，不跟着 Windows 的反斜杠跑。
    Ok(format!("{}/{}", day_dir_name(0), name))
}

// ────────────── 工作台 model-context 报来的附件（#1668 后续） ──────────────

/// 工作台 `ui/update-model-context` 报来的二进制（图 / 音频 / resource blob）—— 文件名前缀。
///
/// 跟用户贴图（`legion-paste-*`）、邮件附件（`legion-mail-*`）分开：
/// 「这个文件哪来的」从文件名就能看出来，排查时不用翻库。
pub const WORKBENCH_BLOB_PREFIX: &str = "legion-wb-";

/// 一个工作台报来的附件的上限（解码后的字节数）。
///
/// 为什么要有：`ui/update-model-context` 是**第三方 App** 说了算的通道，
/// 它传多大我们没得商量 —— 落盘 + 进快照都会把进程拖住。
/// 超了明确拒绝（Err），不悄悄写一个半截文件。
pub const MAX_WORKBENCH_BLOB_BYTES: usize = 10 * 1024 * 1024;

/// 工作台附件的进程内序号 —— 同一毫秒落两个不许撞名（`std::fs::write` 会静默覆盖）。
static WORKBENCH_BLOB_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `mimeType` → 文件后缀的白名单。
///
/// ⚠️ **只认这张表** —— App 给的 mimeType 是一个外部字符串，绝不拿来直接拼
/// 文件名（`../../x` 之类）。认不出就 `None`（不编假后缀）。
///
/// 为什么需要它：`sniff_ext` 只认图 / pdf 的魔数；音频（ogg/wav/mp3…）和
/// 纯文本 blob 没有魔数可认，只能靠 mime —— 但只认白名单里的那几个。
pub fn ext_from_mime(mime: &str) -> Option<&'static str> {
    // `audio/ogg; codecs=opus` 这种带参数的也算 audio/ogg。
    let base = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    Some(match base.as_str() {
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/webm" => "webm",
        "audio/flac" | "audio/x-flac" => "flac",
        "text/plain" => "txt",
        "text/markdown" => "md",
        "text/html" => "html",
        "text/csv" => "csv",
        "application/json" => "json",
        "application/pdf" => "pdf",
        _ => return None,
    })
}

/// 把工作台报来的一个二进制附件落盘，返回**绝对路径**。
///
/// ## 为什么是「落盘 + 路径」而不是把 base64 塞进 prompt
///
/// 2026-12-20 用户定的口径：**用路径就够了**。无条件把多模态灌进上下文
/// 价值不高（图 / 音频平时用不上、还每轮重发）。写一行路径进 `<perception>`：
/// agent 想看就自己 `legion_vision`、想听就自己 `legion-asr`。
///
/// ## 后缀：魔数优先，mime 白名单兜底
///
/// 1. 魔数认得出（png/jpg/gif/webp/pdf）⇒ 就用它（魔数比对方所述的 mime 可信）；
/// 2. 认不出 ⇒ 查 `ext_from_mime`（音频 / 文本只有 mime 可认）；
/// 3. 仍认不出 ⇒ `Err`。
///
/// 不落 `.bin` 这种假后缀 —— agent 侧的 vision / asr **按扩展名**认格式，
/// 假后缀等于附件看不见。
///
/// ## 落哪、什么时候没
///
/// `<root>/<今天>/`（附件区），跟着 `prune_attachments` 的保留期走。
/// 它跟用户贴图一样是**缓存**，不是用户的资产。
pub fn save_workbench_blob(
    root: &Path,
    bytes: &[u8],
    mime: Option<&str>,
) -> std::io::Result<String> {
    use std::sync::atomic::Ordering;
    if bytes.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "附件数据是空的",
        ));
    }
    if bytes.len() > MAX_WORKBENCH_BLOB_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "附件太大（{} 字节 > 上限 {MAX_WORKBENCH_BLOB_BYTES}）",
                bytes.len()
            ),
        ));
    }
    let ext = match sniff_ext(bytes) {
        Some(e @ ("png" | "jpg" | "gif" | "webp" | "pdf")) => Some(e),
        _ => mime.and_then(ext_from_mime),
    };
    let Some(ext) = ext else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("认不出的附件格式（魔数不是图/pdf，mimeType 也不在白名单：{mime:?}）"),
        ));
    };
    let dir = ensure_today_dir(root)?;
    let ms = chrono::Utc::now().timestamp_millis();
    let n = WORKBENCH_BLOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{WORKBENCH_BLOB_PREFIX}{ms}-{n}.{ext}"));
    std::fs::write(&path, bytes)?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDir;

    /// 造一个 `<root>/<name>/` 目录，里面放 `files` 个各 `size` 字节的文件。
    fn mk_day(root: &Path, name: &str, files: usize, size: usize) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..files {
            std::fs::write(dir.join(format!("legion-paste-{i}.png")), vec![0u8; size]).unwrap();
        }
    }

    fn names(root: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// ⭐ 主格：只删**严格日期名 + 严格早于截止日**的目录。
    ///
    /// 一条测试同时钉住四件事（少任何一件，下面每一种错法都会静默通过）：
    ///   ① 老的日期目录被删；
    ///   ② 截止日**当天**不删（边界，`<` 不是 `<=`）；
    ///   ③ 非日期名（`tmp` / `2026-11-19-backup` / `20261119`）不删
    ///      —— 这条守的是「判据一松就删别人的东西」；
    ///   ④ `root` 下的散文件不删。
    #[test]
    fn prune_removes_only_strict_date_dirs_older_than_cutoff() {
        let t = TestDir::new("attach-prune");
        let root = t.path();
        mk_day(root, "2026-11-19", 2, 10); // 老 ⇒ 删
        mk_day(root, "2026-11-20", 1, 10); // = cutoff ⇒ 留
        mk_day(root, "2026-11-27", 1, 10); // 新 ⇒ 留
        mk_day(root, "tmp", 1, 10); // 非日期 ⇒ 留
        mk_day(root, "2026-11-19-backup", 1, 10); // 非严格日期 ⇒ 留
        mk_day(root, "20261119", 1, 10); // 格式不对 ⇒ 留
        std::fs::write(root.join("legion-paste-stray.png"), b"x").unwrap(); // 散文件 ⇒ 留

        let st = prune_attachments(root, "2026-11-20");

        assert_eq!(st.days_removed, 1, "该删的只有 2026-11-19 一天：{st:?}");
        assert_eq!(st.failures, 0, "夹具都在本地盘上，不该删失败：{st:?}");
        assert_eq!(
            names(root),
            vec![
                "2026-11-19-backup",
                "2026-11-20",
                "2026-11-27",
                "20261119",
                "legion-paste-stray.png",
                "tmp",
            ],
            "留下的集合不对 —— 多删了就是删了别人的东西"
        );
    }

    /// 统计数必须是**真的**（删之前数的），不是零。
    ///
    /// ⚠️ 这条守的是「先量后删」这个顺序：如果实现改成删完再数，
    /// `files_removed` / `bytes_freed` 会恒为 0 —— 而主格照样全绿
    /// （它只看目录集合），日志里就永远是「删了 1 天 / 0 个文件」。
    #[test]
    fn prune_counts_files_and_bytes_before_deleting() {
        let t = TestDir::new("attach-count");
        let root = t.path();
        mk_day(root, "2026-01-01", 3, 100);
        mk_day(root, "2026-06-01", 2, 7);

        let st = prune_attachments(root, "2026-12-31");

        assert_eq!(st.days_removed, 2);
        assert_eq!(st.files_removed, 5, "3 + 2 个文件");
        assert_eq!(st.bytes_freed, 314, "3*100 + 2*7");
        assert!(names(root).is_empty(), "两天都该没了：{:?}", names(root));
    }

    /// `is_date_dir_name` 的正负对照 —— 判据松一格就会删错东西。
    #[test]
    fn is_date_dir_name_is_strict() {
        for ok in ["2026-11-27", "0000-00-00", "9999-99-99"] {
            assert!(is_date_dir_name(ok), "{ok} 应当被认成日期目录名");
        }
        for bad in [
            "2026-11-2",   // 少一位
            "2026-1-27",   // 月少一位
            "2026-11-270", // 多一位
            "20261127",    // 没分隔符
            "2026/11/27",  // 斜杠
            "2026-11-27x", // 尾巴
            "2026-11-27/", // 尾斜杠
            "x026-11-27",  // 非数字
            "tmp",
            "",
        ] {
            assert!(!is_date_dir_name(bad), "{bad:?} 不该被认成日期目录名");
        }
    }

    /// `ensure_today_dir` 真的把目录建出来了，且形态是「root/日期」。
    ///
    /// ⚠️ 这条守的是「写盘前必须建目录」：不建的话第一次粘贴就写失败，
    /// 而失败只会在壳里变成一句 IPC 报错 —— 用户看到「粘贴没反应」。
    #[test]
    fn ensure_today_dir_creates_the_day_directory() {
        let t = TestDir::new("attach-ensure");
        let root = t.path();
        let dir = ensure_today_dir(root).unwrap();
        assert!(dir.is_dir(), "目录没建出来：{}", dir.display());
        assert_eq!(dir, today_dir(root));
        // 幂等：再调一次不报错、不换名字。
        assert_eq!(ensure_today_dir(root).unwrap(), dir);
    }

    /// 文件名：`legion-paste-…png`，连续两次**不同**（防覆盖）。
    ///
    /// ⚠️ 「不同」这条不能省：`save_to_path` 覆盖同名文件是**静默**的，
    /// 撞名不会有任何报错，只会让两条消息指向同一张图。
    #[test]
    fn paste_file_names_differ_and_keep_png_suffix() {
        let a = new_paste_file_name();
        let b = new_paste_file_name();
        assert_ne!(a, b, "连续两次撞名了 —— 后一张会覆盖前一张");
        assert!(
            a.ends_with(".png"),
            "后缀不能丢（vision 按扩展名认图）：{a}"
        );
        assert!(
            a.starts_with("legion-paste-"),
            "前缀变了会影响什么？先钉住：{a}"
        );
    }

    /// 目录布局与「今天」的形态：`<root>/YYYY-MM-DD`。
    ///
    /// 这条**不**断言具体日期（那会让测试在午夜前后 flake），只钉：
    /// 形如日期、昨天 < 今天（字典序），以及 `today_dir` 真的拼在 root 下。
    #[test]
    fn today_dir_has_date_shape() {
        // ⚠️ 用 `TestDir` 而不是硬编码 `/tmp/...`：`Path::new("/tmp/x")` 在 Windows 上
        //    **不会**失败（`Path` 是纯词法的，不碰磁盘），所以这条测试在两种平台上
        //    都能过 —— 但过的方式不一样，`parent()` 比的是那个假的绝对路径。
        //    一旦将来 `today_dir` 真去建目录（现在不建，见它的文档），Windows 上就会
        //    去创建盘符根下的 `/tmp` —— 那时这条测试会是第一个炸的，且炸得像「路径算错了」。
        //    用真临时目录，两种平台上验的就是同一个形状。
        let t = TestDir::new("attach-shape");
        let root = t.path();
        let today = today_dir(root);
        assert_eq!(today.parent(), Some(root), "应当直接挂在 root 下");
        let name = today.file_name().unwrap().to_string_lossy().into_owned();
        assert!(is_date_dir_name(&name), "目录名 {name:?} 不是日期形态");
        assert!(
            day_dir_name(1) < day_dir_name(0),
            "昨天 {} 应当字典序小于今天 {}",
            day_dir_name(1),
            day_dir_name(0)
        );
    }

    /// ⭐ **#1678 B 段栅栏**：目录过期了，但里面有 `legion-mail-*` ⇒ **不删那个文件**。
    ///
    /// 删掉「跳过前缀」那两行 ⇒ 这条红（文件没了）；改回 `remove_dir_all` 也红。
    ///
    /// 为什么：mail 的 blob 到期判据是**文件层**的（按引用它的最晚那封信算），
    /// 归 mail 的 sweeper 管。整目录删会把还活着的 blob 删掉
    /// （晚信引的可能是早目录里的文件）。
    #[test]
    fn prune_skips_mail_blobs_and_keeps_the_dir() {
        let t = TestDir::new("attach-prune-mail");
        let root = t.path();
        mk_day(root, "2026-11-19", 2, 10);
        let dir = root.join("2026-11-19");
        let blob = dir.join("legion-mail-1797755063806-0.jpg");
        std::fs::write(&blob, vec![0u8; 32]).unwrap();

        let st = prune_attachments(root, "2026-11-20");

        assert!(
            blob.is_file(),
            "⚠️ mail 的 blob 归 mail 的 sweeper 管 —— 这里只跳过：{st:?}"
        );
        assert_eq!(st.mail_blobs_skipped, 1, "{st:?}");
        assert_eq!(st.days_removed, 0, "目录里还有 blob ⇒ 不收掉：{st:?}");
        assert_eq!(st.files_removed, 2, "那两个贴图该删：{st:?}");
        assert!(dir.is_dir(), "目录还在（里面还有 blob）");
        assert_eq!(st.failures, 0, "有 blob 留着不是故障：{st:?}");

        // 对照：同一天把 blob 拿走（模拟 mail sweeper 删掉了它）⇒ 目录就能收掉。
        std::fs::remove_file(&blob).unwrap();
        let st2 = prune_attachments(root, "2026-11-20");
        assert_eq!(st2.days_removed, 1, "目录空了就该收掉：{st2:?}");
        assert!(!dir.exists());
    }

    /// 边界：`root` 不存在 / 不是目录 ⇒ 不报错、不 panic，全 0。
    ///
    /// 第一次启动就是这样（`ensure_dirs()` 之前），或者用户手动删了目录。
    /// 这里**不能** throw —— 清理是维护动作，不该拦住启动。
    #[test]
    fn prune_missing_root_is_not_an_error() {
        let t = TestDir::new("attach-missing");
        let ghost = t.path().join("nope");
        let st = prune_attachments(&ghost, "2026-11-27");
        assert!(st.is_empty(), "{st:?}");
        assert_eq!(st.cutoff, "2026-11-27", "截止日仍要回填（日志要用）");

        // 对照：root 存在但空 ⇒ 同样全 0，不 panic。
        let st0 = prune_attachments(t.path(), "2026-11-27");
        assert!(st0.is_empty(), "{st0:?}");
    }
}

#[cfg(test)]
mod mail_blob_tests {
    use super::*;

    #[test]
    fn save_mail_blob_writes_under_today_and_returns_relative() {
        let t = crate::test_support::TestDir::new("mail-blob");
        let root = t.path();
        let rel = save_mail_blob(root, b"%PDF-1.4 hello", Some("pdf")).unwrap();

        // 相对根、以日期目录开头、带 legion-mail- 前缀（#1336 §六⑥）
        let (day, name) = rel.split_once('/').expect("相对路径要带日期目录");
        assert!(is_date_dir_name(day), "日期目录名要是清理认的形态：{rel}");
        assert!(name.starts_with(MAIL_BLOB_PREFIX), "{rel}");
        assert!(name.ends_with(".pdf"), "{rel}");
        // 盘上真有，字节一模一样
        let abs = root.join(&rel);
        let got = std::fs::read(&abs).unwrap();
        assert_eq!(got, b"%PDF-1.4 hello");
    }

    #[test]
    fn two_blobs_in_the_same_millisecond_never_collide() {
        let t = crate::test_support::TestDir::new("mail-blob-two");
        let a = save_mail_blob(t.path(), b"a", Some("jpg")).unwrap();
        let b = save_mail_blob(t.path(), b"b", Some("jpg")).unwrap();
        assert_ne!(a, b, "同毫秒两次落盘不许撞名（会静默覆盖）");
        assert_eq!(std::fs::read(t.path().join(&a)).unwrap(), b"a");
        assert_eq!(std::fs::read(t.path().join(&b)).unwrap(), b"b");
    }

    #[test]
    fn sniff_ext_reads_magic_but_never_guesses() {
        assert_eq!(sniff_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(
            sniff_ext(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("png")
        );
        assert_eq!(sniff_ext(b"GIF89a...."), Some("gif"));
        assert_eq!(sniff_ext(b"RIFF....WEBPVP8 "), Some("webp"));
        assert_eq!(sniff_ext(b"%PDF-1.4"), Some("pdf"));
        // 认不出 ⇒ None（不编一个假后缀）
        assert_eq!(sniff_ext(b"hello world"), None);
        assert_eq!(sniff_ext(b""), None);
    }

    #[test]
    fn safe_ext_rejects_paths_and_junk() {
        assert_eq!(safe_ext_from_filename("合同.PDF").as_deref(), Some("pdf"));
        assert_eq!(safe_ext_from_filename("a.tar.gz").as_deref(), Some("gz"));
        assert_eq!(safe_ext_from_filename("noext"), None);
        assert_eq!(safe_ext_from_filename("a."), None);
        assert_eq!(safe_ext_from_filename("../etc/passwd"), None);
        assert_eq!(safe_ext_from_filename("a.\"x\""), None);
        assert_eq!(safe_ext_from_filename(""), None);
    }

    // ───────────── 工作台 model-context 报来的附件（#1668 后续） ─────────────

    const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];

    /// 主格：真落盘、回**绝对路径**（agent 要能直接读）、后缀按魔数定。
    #[test]
    fn workbench_blob_lands_with_absolute_path_and_magic_suffix() {
        let t = crate::test_support::TestDir::new("wb-blob-main");
        let path = save_workbench_blob(t.path(), PNG_MAGIC, Some("image/png")).unwrap();
        let p = std::path::Path::new(&path);
        assert!(
            p.is_absolute(),
            "返回的必须是绝对路径（agent 直接读）：{path}"
        );
        assert!(p.is_file(), "盘上没这个文件：{path}");
        assert_eq!(std::fs::read(p).unwrap(), PNG_MAGIC);
        let name = p.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with(WORKBENCH_BLOB_PREFIX), "{name}");
        assert!(name.ends_with(".png"), "vision 按扩展名认图：{name}");
        // 落在今天的日期目录下（跟 prune_attachments 的粒度对齐）。
        assert_eq!(p.parent(), Some(today_dir(t.path()).as_path()));
    }

    /// 后缀只信魔数：jpeg 魔数 ⇒ `.jpg`；认不出的 ⇒ Err（不编 `.bin`）。
    #[test]
    fn workbench_blob_suffix_comes_from_magic_not_from_caller() {
        let t = crate::test_support::TestDir::new("wb-blob-ext");
        let jpg = save_workbench_blob(t.path(), &[0xFF, 0xD8, 0xFF, 0xE0], None).unwrap();
        assert!(jpg.ends_with(".jpg"), "{jpg}");
        // mime 说有图、魔数说不是 ⇒ 不信 mime（image/png 不在白名单里）
        let e = save_workbench_blob(t.path(), b"hello world", Some("image/png")).unwrap_err();
        assert!(e.to_string().contains("认不出"), "{e}");
        let e = save_workbench_blob(t.path(), b"hello world", None).unwrap_err();
        assert!(e.to_string().contains("认不出"), "{e}");
        // 空数据 ⇒ Err（不是写一个 0 字节文件）
        let e = save_workbench_blob(t.path(), &[], Some("text/plain")).unwrap_err();
        assert!(e.to_string().contains("空"), "{e}");
    }

    /// 音频 / 文本没有魔数可认 ⇒ 靠 mime **白名单**（带参数的 mime 也算）。
    /// 不认识 / 想注入的 mime ⇒ 不落盘。
    #[test]
    fn workbench_blob_audio_and_text_use_the_mime_whitelist() {
        let t = crate::test_support::TestDir::new("wb-blob-mime");
        let ogg =
            save_workbench_blob(t.path(), b"OggS....", Some("audio/ogg; codecs=opus")).unwrap();
        assert!(ogg.ends_with(".ogg"), "{ogg}");
        let wav = save_workbench_blob(t.path(), b"RIFF....WAVE", Some("audio/wav")).unwrap();
        assert!(wav.ends_with(".wav"), "{wav}");
        let txt = save_workbench_blob(t.path(), b"hello", Some("text/plain")).unwrap();
        assert!(txt.ends_with(".txt"), "{txt}");

        assert_eq!(ext_from_mime("audio/ogg; codecs=opus"), Some("ogg"));
        assert_eq!(ext_from_mime("audio/wav"), Some("wav"));
        assert_eq!(ext_from_mime("text/plain"), Some("txt"));
        // 白名单里没有的、想注入的 ⇒ None
        assert_eq!(ext_from_mime("application/octet-stream"), None);
        assert_eq!(ext_from_mime("../../etc/passwd"), None);
        assert_eq!(ext_from_mime("audio/ogg\"><script>"), None);
        assert_eq!(ext_from_mime(""), None);
    }

    /// 超限 ⇒ Err（不落盘）。上限本身也得是「我们说了算」，不是 App 说了算。
    #[test]
    fn workbench_blob_over_limit_is_rejected() {
        let t = crate::test_support::TestDir::new("wb-blob-big");
        let mut big = PNG_MAGIC.to_vec();
        big.resize(MAX_WORKBENCH_BLOB_BYTES + 1, 0);
        let e = save_workbench_blob(t.path(), &big, Some("image/png")).unwrap_err();
        assert!(e.to_string().contains("太大"), "{e}");
        // 没落出半截文件（目录里一个东西都没有）
        let dir = today_dir(t.path());
        assert!(
            !dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none(),
            "拒绝时不许留下文件"
        );
    }

    /// 同一毫秒两个不许撞名（`fs::write` 是静默覆盖的）。
    #[test]
    fn two_workbench_blobs_never_collide() {
        let t = crate::test_support::TestDir::new("wb-blob-two");
        let a = save_workbench_blob(t.path(), PNG_MAGIC, Some("image/png")).unwrap();
        let mut b2 = PNG_MAGIC.to_vec();
        b2.push(9);
        let b = save_workbench_blob(t.path(), &b2, Some("image/png")).unwrap();
        assert_ne!(a, b, "同毫秒撞名了 —— 后一个会覆盖前一个");
        assert_eq!(std::fs::read(&a).unwrap(), PNG_MAGIC);
        assert_eq!(std::fs::read(&b).unwrap(), b2);
    }
}
