//! `read` / `write` / `bash` 的**执行体**。
//!
//! 声明在 `legion_core::domain::fs_tools`（单一事实源），这里只管执行。
//!
//! # ⚠️ 三个工具共用一个 `FsScope`
//!
//! `Tool::call(&self, arguments)` **拿不到 turn 上下文** ⇒ scope 必须在
//! **构造时绑死**，每个 agent 一份实例：
//!
//! ```text
//! let scope = FsScope::new(paths.workspace(&spec.id));
//! set.add(Arc::new(ReadTool::new(scope.clone())));
//! set.add(Arc::new(WriteTool::new(scope.clone())));
//! set.add(Arc::new(BashTool::new(scope)));
//! ```
//!
//! ⇒ 这不是「全局工具」，是「绑了房间的工具」—— 所以给全体 agent 不构成跨房间。
//!
//! # ⚠️ 不拦
//!
//! 2026-10-26 煊拍的板：**默认给，不拦**。拦是另一层（`GuardedTool` wrap `call`），
//! 形状已经定好（`legion_core::domain::capability`），**实现还没接**。
//! ⇒ 别在这里加「先问用户」—— 那会把两层搅在一起。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;

use crate::tools::platform_spec;

/// 文件系统的**作用域** —— 一个 agent 的家。
///
/// ⚠️ 用它做「相对路径的基准」和「bash 的 cwd」，**不是沙箱**：
/// 绝对路径仍然能出去（那是刻意的 —— 「默认给，不拦」）。
#[derive(Debug, Clone)]
pub struct FsScope {
    root: PathBuf,
}

impl FsScope {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 相对路径 ⇒ 以家为基准；绝对路径 ⇒ 原样（不拦）。
    fn resolve(&self, p: &str) -> PathBuf {
        let path = Path::new(p);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }
}

/// 解析工具参数（空串 = 空对象，**不当错误**）。
fn parse_args(arguments: &str) -> anyhow::Result<Value> {
    if arguments.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
}

/// 统一的失败信封。
///
/// ⚠️ **失败也要给结构**（判据见 `docs/tool-design.md` §0.5.4）：
/// agent 需要知道「为什么失败、下一步怎么办」，不是一坨字符串。
fn err_envelope(code: &str, message: &str, hint: &str) -> String {
    json!({
        "error": code,
        "message": message,
        "hint": hint,
        "changed": []
    })
    .to_string()
}

// ══════════════════════════════════════════════════════════════
//  read
// ══════════════════════════════════════════════════════════════

/// 默认最多读多少行 —— 2 千行对上下文来说是安全量级（约 6–8 万字符）。
const READ_DEFAULT_LIMIT: usize = 2000;
/// 二进制嗅探：开头这么多字节里有 `\0` 就当二进制。
const BINARY_SNIFF_BYTES: usize = 8192;

/// 文件里那些 **agent 眼睛看不见、但会决定精确匹配成败**的字节属性。
///
/// 为什么要单独检测：`read` 显示的是「按行切好的文本」，
/// 而行尾（`\r\n` vs `\n`）和 BOM 在显示里**完全不可见**。
/// agent 照着看不见的东西去写锚点，必然失败，而且**失败得毫无线索**。
///
/// ⇒ 判据：**能提前说的，别让它事后猜。**
struct FileShape {
    /// UTF-8 BOM 的长度（0 或 3）。BOM 会黏在第一行开头。
    bom_len: usize,
    /// `"lf"` / `"crlf"` / `"mixed"` / `"none"`（空文件或单行无换行）
    line_endings: String,
    crlf_lines: usize,
    lf_lines: usize,
}

fn detect_shape(bytes: &[u8]) -> FileShape {
    let bom_len = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let body = &bytes[bom_len..];

    let crlf_lines = body.windows(2).filter(|w| w == b"\r\n").count();
    let total_lf = body.iter().filter(|b| **b == b'\n').count();
    let lf_lines = total_lf.saturating_sub(crlf_lines);
    let total_cr = body.iter().filter(|b| **b == b'\r').count();
    // 孤立的 `\r`（不带 `\n`）= Classic Mac 行尾。
    // ⚠️ 这个必须单独判：`str::lines()` 只按 `\n` 切，
    //    CR 行尾的文件会被当成**一整行**返回 —— 那才是灾难。
    let lone_cr = total_cr.saturating_sub(crlf_lines);

    let line_endings = if total_lf == 0 && lone_cr > 0 {
        "cr"
    } else if total_lf == 0 {
        "none"
    } else if lf_lines == 0 {
        "crlf"
    } else if crlf_lines == 0 {
        "lf"
    } else {
        "mixed"
    };

    FileShape {
        bom_len,
        line_endings: line_endings.to_string(),
        crlf_lines,
        lf_lines,
    }
}

pub struct ReadTool {
    scope: FsScope,
}

impl ReadTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("read")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;
        let Some(path) = args.get("path").and_then(|v| v.as_str()) else {
            return Ok(err_envelope(
                "missing_path",
                "read 需要 path 参数",
                "传一个文件路径，例如 {\"path\":\"notes.md\"}",
            ));
        };
        let abs = self.scope.resolve(path);

        // ── 分页参数 ──
        let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(READ_DEFAULT_LIMIT);

        // ── 元信息 ──
        let meta = match tokio::fs::metadata(&abs).await {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(err_envelope(
                    "not_found",
                    &format!("文件不存在：{}", abs.display()),
                    "确认路径拼对了。要看目录内容请用 bash 的 ls。",
                ))
            }
            Err(e) => {
                return Ok(err_envelope(
                    "metadata_failed",
                    &format!("读不了元信息：{e}"),
                    "可能是权限问题，或者路径中间某一级不是目录。",
                ))
            }
        };

        if meta.is_dir() {
            return Ok(err_envelope(
                "is_a_directory",
                &format!("这是一个目录，不是文件：{}", abs.display()),
                "看目录请用 bash：ls / find / tree",
            ));
        }

        // ── 二进制嗅探 ──
        // ⚠️ 不嗅探的话，agent 会把一张 PNG 当文本读，得到一堆乱码，
        //    然后可能试图「理解」它 —— 那是纯粹的浪费。
        let head = match tokio::fs::read(&abs).await {
            Ok(bytes) => bytes,
            Err(e) => {
                return Ok(err_envelope(
                    "read_failed",
                    &format!("读不了文件：{e}"),
                    "可能是权限问题，或者文件被独占锁住了。",
                ))
            }
        };

        let snout = &head[..head.len().min(BINARY_SNIFF_BYTES)];
        if snout.contains(&0) {
            return Ok(json!({
                "path": abs.display().to_string(),
                "error": "binary",
                "message": "这是二进制文件（图片 / PDF / 可执行等），不是文本",
                "hint": "别当文本读。要展示给用户看请用 legion_show；要处理请用 bash 调专门工具。",
                "bytes": head.len(),
                "changed": []
            })
            .to_string());
        }

        let shape = detect_shape(&head);

        // ⚠️ `lines()` 会把 `\r\n` 的 `\r` 吃掉 —— 这是**有意**的：
        //    显示给 agent 看的内容应该是干净的行，不该带不可见字符。
        //    但「文件实际用什么行尾」必须**另外说**（下面的 status + notice），
        //    否则 agent 会以为行尾就是 `\n`，用它做锚点必然失败、回写必然改坏。
        let text = String::from_utf8_lossy(&head[shape.bom_len..]);
        let all_lines: Vec<&str> = text.lines().collect();
        let total = all_lines.len();

        // 越界 offset ⇒ 如实说「没有那么多行」，别静默返回空
        if offset >= total && total > 0 {
            return Ok(err_envelope(
                "offset_out_of_range",
                &format!("offset={offset} 超出范围（文件只有 {total} 行）"),
                &format!("offset 从 0 开始，最大是 {}", total.saturating_sub(1)),
            ));
        }

        let end = (offset + limit).min(total);
        let slice = &all_lines[offset.min(total)..end];

        // 带行号（cat -n 风格）—— agent 引用行号时不会数错
        let numbered: String = slice
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:>6}\t{}", offset + i + 1, l))
            .collect::<Vec<_>>()
            .join("\n");

        // ── 把这些「看不见的属性」翻成人话 ──
        // ⚠️ 不写这段的话，agent 永远不会去看 status 里的字段名。
        let mut notes: Vec<String> = Vec::new();
        match shape.line_endings.as_str() {
            "crlf" => notes.push(
                "这个文件用 CRLF（\\r\\n）行尾。用 edit 写跨行锚点时，换行要写成 \\r\\n；\
                 或者只取同一行内的片段（更稳）。"
                    .to_string(),
            ),
            "mixed" => notes.push(format!(
                "这个文件混用了行尾：{} 处 CRLF、{} 处 LF。跨行锚点很容易对不上，\
                 建议只取单行片段来定位。",
                shape.crlf_lines, shape.lf_lines
            )),
            "cr" => notes.push(
                "⚠️ 这个文件用的是 CR（\\r）行尾，很罕见。下面显示的内容会被挤成一行 —— \
                 不是 read 坏了，是这种行尾只在 \\r 处换行。\
                 建议先用 bash 的 `tr '\\r' '\\n'` 转换，再回来处理。"
                    .to_string(),
            ),
            _ => {}
        }
        if shape.bom_len > 0 {
            notes.push(
                "文件开头有 UTF-8 BOM（已从下面显示的内容里剥掉，所以你看到的第一行是干净的）。\
                 edit 不受影响：BOM 在文件最开头，不影响子串匹配，改完也会原样保留。"
                    .to_string(),
            );
        }

        let mut status = json!({
            "offset": offset,
            "limit": limit,
            "encoding": "utf-8",
            "bytes": head.len(),
            // ⭐ 这三个字段是 #101 的核心：agent 光看 content 永远看不出行尾和 BOM
            "lineEndings": shape.line_endings,
            "bom": shape.bom_len > 0,
        });
        if shape.line_endings == "mixed" {
            status["crlfLines"] = json!(shape.crlf_lines);
            status["lfLines"] = json!(shape.lf_lines);
        }

        let mut out = json!({
            "path": abs.display().to_string(),
            "content": numbered,
            "lines": slice.len(),
            "totalLines": total,
            "truncated": end < total,
            "status": status,
            // 读操作没有 changed —— 给 `[]` 不省略（agent 不用猜「是没变还是没报」）
            "changed": []
        });
        if !notes.is_empty() {
            out["notice"] = json!(notes.join("\n"));
        }
        Ok(out.to_string())
    }
}

// ══════════════════════════════════════════════════════════════
//  edit
// ══════════════════════════════════════════════════════════════
//
// # ⚠️ 核心设计：**按字节偏移替换，不把文件切成行再拼回去**
//
// 这条不是风格偏好，是踩过的坑（见 `docs/research/tech/2026-10-27-agent-edit-tool-designs.md`）：
// `str::lines()` 会吃掉行尾 `\r`，`join("\n")` 重建时行尾信息已经没了
// ⇒ **CRLF 文件改一处，整个文件的行尾全变成 LF**。
//
// 所以这里全程用 `match_indices` 拿**原始字节偏移**，只拼接命中的区间，
// 未编辑的字节（包括它的 `\r\n` / BOM / 末尾换行）一个字都不碰。
//
// # ⚠️ 两阶段：先全部校验，再写
//
// 任意一条 edit 不合法 ⇒ **一个字都不写**。
// 边验证边写的话，第 2 条失败时第 1 条已经落盘了，agent 面对的是半新半旧的文件。

pub struct EditTool {
    scope: FsScope,
}

impl EditTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

/// 一条待执行的替换（已通过参数校验）。
struct EditSpec<'a> {
    index: usize,
    old: &'a str,
    new: &'a str,
    /// `all: true` ⇒ 允许多处命中（必须有 `expect`）
    expect: Option<u64>,
}

/// 一处已确定的替换。偏移**全部基于原始内容**。
struct Hit {
    start: usize,
    end: usize,
    repl: String,
    edit_index: usize,
}

/// 字节偏移 ⇒ 1-indexed 行号。
fn line_of(content: &str, byte_offset: usize) -> usize {
    content[..byte_offset]
        .bytes()
        .filter(|b| *b == b'\n')
        .count()
        + 1
}

/// 最长公共子序列长度（只用来给「最接近的那行」打分）。
fn lcs_len(a: &[char], b: &[char]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            cur[j] = if a[i - 1] == b[j - 1] {
                prev[j - 1] + 1
            } else {
                prev[j].max(cur[j - 1])
            };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn similarity(a: &str, b: &str) -> f64 {
    let (av, bv): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let max = av.len().max(bv.len());
    if max == 0 {
        return 1.0;
    }
    lcs_len(&av, &bv) as f64 / max as f64
}

/// 在文件里找「与 `needle` 最像的一行」。
///
/// ⭐ 这是给 `no_match` 用的：**回显文件里实际长什么样**，而不是只回显「我想找什么」。
/// 否则 agent 打错一个空格，看着错误信息完全不知道哪里错了，只能整段重读。
fn closest_line(content: &str, needle: &str) -> Option<(usize, String, f64)> {
    // ⚠️ 只用首行做探针：多行锚点要在这里做块匹配，复杂度和收益不成比例。
    // 对 agent 来说「最像的这一行」已经够它改对锚点了。
    let probe = needle
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let probe_len = probe.chars().count();
    if probe_len < 4 {
        return None;
    }

    let mut best: Option<(usize, String, f64)> = None;
    // ⚠️ 大文件里不可能对每行都跑 LCS（O(n×m)）。先按长度筛掉明显不是的，
    // 再给前 300 个候选打分 —— 这是错误路径，不需要极致准确，但必须快。
    let mut budget = 300usize;

    for (i, line) in content.lines().enumerate() {
        let t = line.trim();
        let l = t.chars().count();
        if l < 4 {
            continue;
        }
        // 长度差太远 ⇒ 不可能是同一行（差一个字符仍会保留，这才是最常见的错法）
        if l > probe_len * 2 + 10 || probe_len > l * 2 + 10 {
            continue;
        }
        if budget == 0 {
            break;
        }
        budget -= 1;

        let sim = similarity(probe, t);
        if best.as_ref().is_none_or(|(_, _, b)| sim > *b) {
            best = Some((i + 1, line.to_string(), sim));
        }
    }

    // 相似度太低说明「根本不是同一行」，报出来只会误导 agent 改错地方
    best.filter(|(_, _, sim)| *sim >= 0.4)
}

/// 原子写：temp → fsync → rename。
///
/// ⚠️ 不能写成 `tokio::fs::write` —— 那是 `O_TRUNC` 原地覆盖，
/// 中途被打断文件就剩半截，**原内容在 truncate 那一刻已经丢了**。
async fn atomic_write(path: &Path, data: &[u8], mode: Option<u32>) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{fname}.edit-{}-{nonce}.tmp", std::process::id()));

    let written = async {
        let mut f = tokio::fs::File::create(&tmp).await?;
        f.write_all(data).await?;
        f.sync_all().await?;
        Ok::<(), std::io::Error>(())
    }
    .await;

    if let Err(e) = written {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }

    // 保留原文件权限（新文件默认 644，会悄悄改掉可执行位）
    #[cfg(unix)]
    if let Some(m) = mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m)).await;
    }

    match tokio::fs::rename(&tmp, path).await {
        Ok(()) => {
            // ⚠️ 还要 fsync **父目录**，否则 rename 这个「目录项变更」可能只停在页缓存里
            //    —— 断电后 rename 丢失，文件还是旧的（甚至看不见）。
            //    这是 POSIX 上做原子替换的标准收尾，不是多余的保险。
            //    （`sync_all` 只保证**文件内容**落盘，不保证目录项。）
            sync_parent_dir(parent).await;
            Ok(())
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(e)
        }
    }
}

/// 把「目录项变更」（rename / create / unlink）刷到盘上。
///
/// Unix：`open(dir)` + `fsync(fd)`。目录 fd 上可以 fsync（Linux/macOS 都支持）。
/// Windows：没有「fsync 目录」这个概念，这里不做（MoveFileEx 自带持久化语义）。
async fn sync_parent_dir(dir: &Path) {
    #[cfg(unix)]
    {
        // std 没有「打开目录拿 fd 并 fsync」的稳定 API，用 OpenOptions + sync_all
        // ⚠️ 打不开（比如某些网络文件系统）就静默跳过 —— 不该因为收尾失败而报写失败，
        //    那样 agent 会以为文件没写进去。
        if let Ok(f) = std::fs::File::open(dir) {
            let _ = f.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

/// 把若干「相对于原内容的替换」应用到原文上。
///
/// 契约：`hits` 已按 `start` 升序、且已确认互不重叠。
fn splice(content: &str, hits: &[Hit]) -> String {
    let mut out = String::with_capacity(content.len() + 64);
    let mut last = 0usize;
    for h in hits {
        out.push_str(&content[last..h.start]);
        out.push_str(&h.repl);
        last = h.end;
    }
    out.push_str(&content[last..]);
    out
}

#[async_trait]
impl Tool for EditTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("edit")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;

        let (Some(path), Some(edits_val)) = (
            args.get("path").and_then(|v| v.as_str()),
            args.get("edits").and_then(|v| v.as_array()),
        ) else {
            return Ok(err_envelope(
                "missing_params",
                "edit 需要 path（字符串）和 edits（数组）两个参数",
                "例如 {\"path\":\"a.txt\",\"edits\":[{\"old\":\"x\",\"new\":\"y\"}]}",
            ));
        };
        if edits_val.is_empty() {
            return Ok(err_envelope(
                "empty_edits",
                "edits 是空数组，什么都不会改",
                "至少给一条 {\"old\": ..., \"new\": ...}。",
            ));
        }

        let abs = self.scope.resolve(path);

        // ── 读原文（**字节**，不是行）──
        let bytes = match tokio::fs::read(&abs).await {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(err_envelope(
                    "not_found",
                    &format!("文件不存在：{}", abs.display()),
                    "先用 read 确认路径（相对路径以家目录为基准），或者用 write 新建。",
                ));
            }
            Err(e) => {
                return Ok(err_envelope(
                    "read_failed",
                    &format!("读不了：{e}"),
                    "检查权限，或者它是不是目录。",
                ));
            }
        };
        if bytes.contains(&0) {
            return Ok(err_envelope(
                "binary",
                &format!("这是二进制文件，edit 只处理文本：{}", abs.display()),
                "二进制文件不要用 edit 改。",
            ));
        }
        // ⚠️ 关于 BOM：这里**不做剥离**，而且不需要。
        //
        //    实测确认过：BOM 只在文件最开头，`"alpha"` 这种子串照样能匹配上（BOM 在前面）。
        //    剥离与不剥离在可观察行为上没有差异 —— 那就别为了「看起来严谨」多写
        //    一段回填逻辑，回填本身才是新的 bug 面。
        //
        //    （`read` 那边剥了 BOM，是因为它要显示内容；这里是字节级替换，两回事。）
        let content = match std::str::from_utf8(&bytes) {
            Ok(s) => s,
            Err(_) => {
                return Ok(err_envelope(
                    "invalid_utf8",
                    "文件不是合法 UTF-8，edit 会破坏它",
                    "先确认文件编码，别用 edit 硬改。",
                ));
            }
        };

        // ── 解析 + 校验每条 edit（还没碰磁盘）──
        let mut specs: Vec<EditSpec> = Vec::new();
        for (i, v) in edits_val.iter().enumerate() {
            let (Some(old), Some(new)) = (
                v.get("old").and_then(|x| x.as_str()),
                v.get("new").and_then(|x| x.as_str()),
            ) else {
                return Ok(err_envelope(
                    "missing_params",
                    &format!("第 {i} 条 edit 缺 old 或 new"),
                    "每条 edit 都必须有 old 和 new 两个字符串字段。",
                ));
            };
            if old.is_empty() {
                return Ok(err_envelope(
                    "empty_old",
                    &format!("第 {i} 条 edit 的 old 是空串"),
                    "空串会匹配文件里每一个位置。要追加内容请用 bash 的 echo >>。",
                ));
            }
            if old == new {
                return Ok(err_envelope(
                    "no_change",
                    &format!("第 {i} 条 edit 的 old 和 new 完全一样，改了等于没改"),
                    "这条可以删掉。",
                ));
            }

            let all = v.get("all").and_then(|x| x.as_bool()).unwrap_or(false);
            let expect = v.get("expect").and_then(|x| x.as_u64());
            match (all, expect) {
                // all 必须配 expect
                (true, None) => {
                    return Ok(err_envelope(
                        "expect_required",
                        &format!("第 {i} 条 edit 写了 all: true，但没写 expect"),
                        "all 只声明了「要全改」，没声明「我以为有几处」。加上 expect: N（你预期的命中次数），实际不符我会拒绝。",
                    ));
                }
                // expect 不带 all：默认行为已经是「必须唯一」，这是多余参数
                (false, Some(_)) => {
                    return Ok(err_envelope(
                        "expect_without_all",
                        &format!("第 {i} 条 edit 写了 expect，但没写 all"),
                        "不带 all 时默认要求唯一命中，不需要 expect。要批量改就同时写 all: true 和 expect: N。",
                    ));
                }
                _ => {}
            }

            specs.push(EditSpec {
                index: i,
                old,
                new,
                expect,
            });
        }

        // ── 计算所有命中（仍然不碰磁盘）──
        let mut hits: Vec<Hit> = Vec::new();
        let mut summaries: Vec<Value> = Vec::new();

        for spec in &specs {
            let positions: Vec<usize> = content.match_indices(spec.old).map(|(i, _)| i).collect();

            // 0 处 ⇒ 拒绝，但给出「文件里最像的那行」
            if positions.is_empty() {
                let mut env = json!({
                    "error": "no_match",
                    "message": format!("第 {} 条 edit 找不到锚点（逐字节匹配）", spec.index),
                    "searched": spec.old,
                    "hint": "照着 closest 里的原文抄，不要凭记忆重猜。改不动就先 read 一遍。",
                    "changed": [],
                });
                if let Some((line, text, sim)) = closest_line(content, spec.old) {
                    let mut c = json!({
                        "line": line,
                        "text": text,
                        "similarity": (sim * 100.0).round() / 100.0,
                    });
                    // ⭐ 去掉空白后完全一致 ⇒ 差别**只可能在空白或行尾**。
                    // 这是最高频的失败原因，必须说清楚差在哪，否则 agent 只会重读一遍再错一次。
                    if sim >= 0.999 {
                        c["note"] = json!(if content.contains("\r\n") {
                            "这一行去掉首尾空白后和你给的完全一样 —— 文件是 CRLF(\\r\\n)，你的 old 里多半写的是 \\n。跨行锚点要把换行写成 \\r\\n，或者只取同一行里的片段。"
                        } else {
                            "这一行去掉首尾空白后和你给的完全一样 —— 差别在缩进或行内空白。照 closest.text 原样复制。"
                        });
                    }
                    env["closest"] = c;
                } else {
                    env["closest"] = Value::Null;
                    env["hint"] = json!(
                        "文件里没有相似的行。可能是路径错了，或者这段内容根本不在这里 —— 先 read 确认。"
                    );
                }
                return Ok(env.to_string());
            }

            // expect 给了 ⇒ 实际必须精确等于预期
            if let Some(exp) = spec.expect {
                if positions.len() as u64 != exp {
                    return Ok(json!({
                        "error": "expect_mismatch",
                        "message": format!(
                            "第 {} 条 edit 你预期 {} 处，实际命中 {} 处 —— 一个字都没改",
                            spec.index, exp, positions.len()
                        ),
                        "expected": exp,
                        "found": positions.len(),
                        "lines": positions.iter().map(|p| line_of(content, *p)).collect::<Vec<_>>(),
                        "hint": "要么把 expect 改成实际数（确认这些地方都该改），要么把 old 写长让它唯一。",
                        "changed": [],
                    })
                    .to_string());
                }
            } else if positions.len() > 1 {
                // 默认必须唯一
                return Ok(json!({
                    "error": "ambiguous",
                    "message": format!(
                        "第 {} 条 edit 的锚点命中 {} 处，但没说全改 —— 一个字都没改",
                        spec.index, positions.len()
                    ),
                    "found": positions.len(),
                    "lines": positions.iter().map(|p| line_of(content, *p)).collect::<Vec<_>>(),
                    "hint": "把 old 写长一点（带上上下几行）让它唯一；确实要全改就加 all: true 和 expect: N。",
                    "changed": [],
                })
                .to_string());
            }

            for &pos in &positions {
                hits.push(Hit {
                    start: pos,
                    end: pos + spec.old.len(),
                    repl: spec.new.to_string(),
                    edit_index: spec.index,
                });
            }
            summaries.push(json!({
                "index": spec.index,
                "matches": positions.len(),
                "lines": positions.iter().map(|p| line_of(content, *p)).collect::<Vec<_>>(),
            }));
        }

        // ── 区间重叠检查 ──
        // 两个 edit 改到同一段文本时，结果取决于执行顺序 ⇒ 直接拒绝
        hits.sort_by_key(|h| h.start);
        for w in hits.windows(2) {
            if w[0].end > w[1].start {
                return Ok(json!({
                    "error": "overlapping",
                    "message": format!(
                        "第 {} 条和第 {} 条 edit 改到了同一段文本（行 {} 附近）",
                        w[0].edit_index, w[1].edit_index, line_of(content, w[0].start)
                    ),
                    "hint": "把这两条合并成一条，或者让它们的 old 不重叠。",
                    "changed": [],
                })
                .to_string());
            }
        }

        // ── 生成新内容 + diff（仍然不碰磁盘）──
        let new_content = splice(content, &hits);

        let mut diff = String::new();
        for spec in &specs {
            let mine: Vec<&Hit> = hits.iter().filter(|h| h.edit_index == spec.index).collect();
            let old_lines = spec.old.lines().count().max(1);
            let new_lines = spec.new.lines().count().max(1);
            for h in &mine {
                let ln = line_of(content, h.start);
                diff.push_str(&format!("@@ -{ln},{old_lines} +{ln},{new_lines} @@\n"));
                for l in spec.old.lines() {
                    diff.push_str(&format!("-{l}\n"));
                }
                for l in spec.new.lines() {
                    diff.push_str(&format!("+{l}\n"));
                }
            }
        }

        // ── 原子写 ──
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::metadata(&abs)
                .await
                .ok()
                .map(|m| m.permissions().mode())
        };
        #[cfg(not(unix))]
        let mode: Option<u32> = None;

        if let Err(e) = atomic_write(&abs, new_content.as_bytes(), mode).await {
            return Ok(err_envelope(
                "write_failed",
                &format!("写不进去：{e}"),
                "原文件没有被修改。检查磁盘空间和权限。",
            ));
        }

        // ── 返回信封 ──
        let applied: usize = summaries
            .iter()
            .map(|s| s["matches"].as_u64().unwrap_or(0) as usize)
            .sum();

        Ok(json!({
            "path": abs.display().to_string(),
            "diff": diff,
            "status": {
                "applied": applied,
                "edits": summaries,
                "lines": {
                    "from": content.lines().count(),
                    "to": new_content.lines().count(),
                },
                "bytes": {
                    "from": content.len(),
                    "to": new_content.len(),
                },
            },
            "changed": hits.iter().map(|h| json!({
                "field": format!("line {}", line_of(content, h.start)),
                "from": content[h.start..h.end],
                "to": h.repl,
            })).collect::<Vec<_>>(),
        })
        .to_string())
    }
}

// ══════════════════════════════════════════════════════════════
//  write
// ══════════════════════════════════════════════════════════════

pub struct WriteTool {
    scope: FsScope,
}

impl WriteTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

#[async_trait]
impl Tool for WriteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("write")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;
        let (Some(path), Some(content)) = (
            args.get("path").and_then(|v| v.as_str()),
            args.get("content").and_then(|v| v.as_str()),
        ) else {
            return Ok(err_envelope(
                "missing_params",
                "write 需要 path 和 content 两个参数",
                "例如 {\"path\":\"a.txt\",\"content\":\"hello\"}",
            ));
        };
        let abs = self.scope.resolve(path);

        // ── 目标已存在？→ 这次是**覆盖**，必须回显 ──
        // 判据：写操作必须回显 changed。光回 {ok:true}，
        // agent 还得再调一次 read 才能确认自己干了什么。
        let before = tokio::fs::metadata(&abs).await.ok();
        if let Some(m) = &before {
            if m.is_dir() {
                return Ok(err_envelope(
                    "is_a_directory",
                    &format!("目标是目录，不能写文件：{}", abs.display()),
                    "换一个文件路径。",
                ));
            }
        }
        let old_bytes = before.as_ref().map(|m| m.len()).unwrap_or(0);
        let overwritten = before.is_some();

        // ── 父目录必须存在（不替 agent 猜「要不要建目录」）──
        if let Some(parent) = abs.parent() {
            if !parent.exists() {
                return Ok(err_envelope(
                    "no_parent",
                    &format!("父目录不存在：{}", parent.display()),
                    "先用 bash 的 mkdir -p 建目录，再回来写文件。",
                ));
            }
        }

        // ⚠️ 必须原子写。`tokio::fs::write` 是 `O_TRUNC` 原地覆盖 ——
        //    中途被打断（超时 / abort / 进程被杀）文件就剩半截，
        //    而且**原内容在 truncate 那一刻已经没了**，救不回来。
        //    原子写走 temp → fsync → rename：要么是全新的，要么还是全旧的。
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            before.as_ref().map(|m| m.permissions().mode())
        };
        #[cfg(not(unix))]
        let mode: Option<u32> = None;

        if let Err(e) = atomic_write(&abs, content.as_bytes(), mode).await {
            return Ok(err_envelope(
                "write_failed",
                &format!("写不进去：{e}"),
                "原文件没有被修改。可能是权限问题，或者磁盘满了。",
            ));
        }

        Ok(json!({
            "path": abs.display().to_string(),
            "bytes": content.len(),
            "created": !overwritten,
            // ⚠️ 这个字段很重要：agent 不该在不知情的情况下毁掉别人的文件
            "overwritten": overwritten,
            "status": { "totalBytes": content.len() },
            "changed": if overwritten {
                // 只报真变了的：长度没变也可能是内容变了，所以两个都报
                json!([{ "field": "content", "from": format!("<{old_bytes} 字节>"), "to": format!("<{} 字节>", content.len()) }])
            } else {
                json!([{ "field": "created", "from": null, "to": abs.display().to_string() }])
            }
        })
        .to_string())
    }
}

// ══════════════════════════════════════════════════════════════
//  bash
// ══════════════════════════════════════════════════════════════

/// 默认超时。长任务可以给更大，但**别给超大值**（卡住的命令会白占一整轮）。
const BASH_DEFAULT_TIMEOUT: u64 = 120;
/// stdout / stderr 各截断到多少字节。
const BASH_MAX_OUTPUT: usize = 32 * 1024;

pub struct BashTool {
    scope: FsScope,
}

impl BashTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

/// 杀掉整个**进程组**（`sh` + 它派生的一切）。
///
/// ⚠️ 为什么不是 `child.kill()`：那只杀 `sh` 本身。
/// `sh -c 'echo a; sleep 20'` 里的 `sleep` 会变成孤儿继续跑 ——
/// 实测过（agent 在慢通道里抓到的：工具报 timeout，`sleep` 的 PID 还在跑）。
///
/// 前提是子进程用 `process_group(0)` 起成了新进程组的组长（pgid = pid）。
///
/// Windows 上没有 `killpg` 这个概念 —— 那里退化成只杀直接子进程
/// （⚠️ 已知不足：Windows 上的孙进程杀不掉。要彻底得用 Job Object，
///   那是系统层的事，不在本次范围）。
fn kill_process_group(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(unix)]
    unsafe {
        // 负 pid = 「发给这个进程组」
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    {
        // 兜底：只能靠 kill_on_drop 杀直接子进程
        let _ = pid;
    }
}

/// shell 退出后，给读任务多少宽限把已缓冲的输出读干净。
///
/// ⚠️ 这只是「排空」，**不是**「等输出结束」—— 见 `bash` 里那段长注释：
/// 后台进程会继承管道写端，等 EOF 会一直等到它死。
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(200);

/// 把一个管道**分块**送进 channel（不攒到最后）。
///
/// 为什么不 `read_to_end` 然后返回整块：那个函数只在 EOF 时返回，
/// 而我们要在「shell 退出但后台进程还持有管道」时 abort 它 ——
/// 数据如果只在任务局部变量里，abort 就丢了（实测 stdout 变空）。
async fn pump<R>(mut pipe: Option<R>, tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut buf = [0u8; 8192];
    if let Some(p) = pipe.as_mut() {
        loop {
            match p.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    }
}

/// 把 channel 里已经到达的块收成一个 Vec。
fn drain_chunks(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    while let Ok(chunk) = rx.try_recv() {
        out.extend_from_slice(&chunk);
    }
    out
}

fn truncate_bytes(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_string(), false);
    }
    // ⚠️ 按字节切可能切在 UTF-8 中间 —— `from_utf8_lossy` 兜住
    let cut = &s.as_bytes()[..max];
    (String::from_utf8_lossy(cut).to_string(), true)
}

// ══════════════════════════════════════════════════════════════════════
// 用户 shell 的环境（PATH）
// ══════════════════════════════════════════════════════════════════════
//
// # 为什么需要这块（2026-11-04 修，t1 实测发现的）
//
// agent 在 `bash` 里 `cargo` 找不到 —— 而用户在自己的终端里明明有。
// 根因是**三层叠加**，每一层单独都不致命，合起来就是「用户有的命令 agent 没有」：
//
//   ① legion 是 launchd 启动的 GUI app（`ps` 里 PPID = 1），继承的是 macOS
//      给 GUI 进程的极简 PATH：`/usr/bin:/bin:/usr/sbin:/sbin`。
//      连 `/usr/local/bin` 都没有 —— 不是「少了 cargo」，是**少了几乎所有**。
//
//   ② `~/.cargo/bin` 写在 `/etc/paths.d/50-cargo` 里，而 `/etc/paths.d/*`
//      只有 **`path_helper` 被登录 shell 调用**时才会拼进 PATH。GUI app 不走那条路。
//
//   ③ `bash` 工具用 `sh -c`（非登录、非交互）⇒ `.zprofile` / `.zshrc`
//      **一个都不读**。于是 mise 管的 `node` / `uv` 也拿不到。
//      （⚠️ 这正是当初火山搜索 MCP 配置被迫写 `uvx` 绝对路径的原因 ——
//        当时以为是「谨慎」，其实是系统性的。）
//
// # 做法
//
// spawn 一次用户的**登录 + 交互** shell，把它的 `$PATH` 抓回来缓存。
// 这就是 VS Code / JetBrains 的 "shell env resolution"：
// 不猜路径，**问用户自己的 shell**。
//
// ⚠️ 只覆盖 `PATH`，不整体替换环境 —— 整体替换是另一个话题（密钥脱敏），
//    别混在一起。这里只解决「命令找得到吗」。
//
// ⚠️ 失败不能拖累工具：抓不到就退回静态兜底，绝不让 `bash` 卡住或者报错。

/// 抓一次就够 —— 用户中途改 `.zshrc` 要重启 legion 才生效，这跟别的配置一样。
///
/// ⚠️ 用 `tokio::sync::OnceCell` 不是 `std::sync::OnceLock`：抓取要 spawn
///    子进程 + 加超时，是 async 的，`OnceLock::get_or_init` 收不了 future。
static USER_SHELL_PATH: tokio::sync::OnceCell<Option<String>> = tokio::sync::OnceCell::const_new();

/// 抓取超时。
///
/// ⚠️ 用户 `.zshrc` 里可能有联网插件（版本管理器 / 提示符框架），最坏情况
/// 能停好几秒。**宁可退回静态兜底，也不能让 `bash` 工具卡住** ——
/// 一次 `ls` 等三秒，比找不到 `cargo` 更让人难受。
const SHELL_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// 用不可打印字符把 `$PATH` 包起来。
///
/// ⚠️ **必须用标记，不能取「最后一行」**：交互 shell 会往 stdout 打问候语、
///    插件提示、`Last login: ...`。实测 `zsh -l -i -c` 在 macOS 上就会输出。
///    取最后一行在「用户装了个开机打印日期的插件」那天就会静默取错。
const PROBE_START: &str = "\u{1}LEGION_PATH_START\u{1}";
const PROBE_END: &str = "\u{2}LEGION_PATH_END\u{2}";

/// 抓不到用户 shell 时**静态兜底**的目录。
///
/// 这些是「装完就有、但 GUI app 拿不到」的高频路径。宁可多列几个空目录
/// （PATH 里不存在的目录是无害的），也不要漏 —— 漏了就是下一个「找不到命令」。
fn fallback_path_entries() -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut v = vec![
        "/usr/local/bin".to_string(),
        "/opt/homebrew/bin".to_string(),
    ];
    if !home.is_empty() {
        v.push(format!("{home}/.cargo/bin"));
        v.push(format!("{home}/.local/bin"));
    }
    v
}

/// 从 `text` 里取出 `start` 与 `end` **之间**的内容。
///
/// 找不到任一端 ⇒ `None`（**不是空串** —— 空 PATH 和「没抓到」是两件事，
/// 前者会让命令全找不到）。多条时取**第一条**完整的。
fn extract_between(text: &str, start: &str, end: &str) -> Option<String> {
    let s = text.find(start)? + start.len();
    let e = text[s..].find(end)? + s;
    let inner = &text[s..e];
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_string())
    }
}

/// 合并两段 PATH：`primary` 在前，`extra` 里**没出现过的**接在后面。
///
/// 去重是必须的 —— 用户 shell 的 PATH 本来就包含 `/usr/bin` 这些，
/// 原样拼上去会让 PATH 里同一目录出现两次（每条命令多一次 stat）。
fn merge_paths(primary: &str, extra: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut out: Vec<&str> = Vec::new();
    for seg in primary.split(':').chain(extra.split(':')) {
        if seg.is_empty() || seen.contains(&seg) {
            continue;
        }
        seen.push(seg);
        out.push(seg);
    }
    out.join(":")
}

/// 解析用户**登录 + 交互** shell 的 `$PATH`。失败返回 `None`（调用方兜底）。
#[cfg(unix)]
async fn probe_user_shell_path() -> Option<String> {
    // `$SHELL` 是登录时定下的用户默认 shell。取不到就按 macOS 默认值猜。
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());

    // ⚠️ `-l`（登录）才会让 `/etc/zprofile` 跑 `path_helper` ⇒ 读到 `/etc/paths.d/*`
    //    `-i`（交互）才会读 `.zshrc` ⇒ 拿到 mise 挂的 node / uv
    //    少任何一个都会**只修一半**（这正是最初「只加 cargo 就够了吗」的答案：不够）
    let script = format!("printf '{PROBE_START}%s{PROBE_END}' \"$PATH\"");

    let mut cmd = tokio::process::Command::new(&shell);
    cmd.arg("-l")
        .arg("-i")
        .arg("-c")
        .arg(&script)
        // stdin 必须是 null：交互 shell 可能等输入，接管道会卡住。
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        // 交互 shell 会往 stderr 打「no job control」这类噪音，直接丢。
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let out = tokio::time::timeout(SHELL_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    extract_between(&text, PROBE_START, PROBE_END)
}

/// 非 unix 平台没有这套问题（也拿不到 `sh -c` 的同样语义），返回 `None`。
#[cfg(not(unix))]
async fn probe_user_shell_path() -> Option<String> {
    None
}

/// 给 `bash` 工具用的 `PATH`。
///
/// 优先序：**用户 shell 的 PATH** → 当前进程的 PATH → 静态兜底目录。
/// 三段都去重。
///
/// ⚠️ 当前进程的 PATH **必须留着**：它可能带着用户从终端启动 legion 时
///    手动加的路径（`bash` 里 `export PATH=... && legion`）。
async fn bash_tool_path() -> String {
    let probed = USER_SHELL_PATH
        .get_or_init(probe_user_shell_path)
        .await
        .clone()
        .unwrap_or_default();

    let current = std::env::var("PATH").unwrap_or_default();
    let fallback = fallback_path_entries().join(":");

    merge_paths(&merge_paths(&probed, &current), &fallback)
}

#[async_trait]
impl Tool for BashTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("bash")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;
        let Some(command) = args.get("command").and_then(|v| v.as_str()) else {
            return Ok(err_envelope(
                "missing_command",
                "bash 需要 command 参数",
                "例如 {\"command\":\"ls -la\"}",
            ));
        };
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(BASH_DEFAULT_TIMEOUT);

        // ⭐ cwd 绑到 agent 自己的家 —— **不是沙箱**，是挡「最常见的一次事故」：
        //    `rm -rf *` / `git clean -fdx` / `npm init` 应该打在**家**里，
        //    不是打在 legion 源码根目录（进程启动目录）。
        //    agent 仍然能 `cd /` 跑掉 —— 那是刻意的（不拦）。
        let cwd = self.scope.root().to_path_buf();
        if !cwd.is_dir() {
            return Ok(json!({
                "error": "no_cwd",
                "message": format!("家目录不存在：{}", cwd.display()),
                "hint": "这是平台侧的问题（创建 agent 时该建好家），不是你的错 —— 告诉用户。",
                "changed": []
            })
            .to_string());
        }

        // ⭐ PATH 用**用户 shell 的**（见本文件「用户 shell 的环境」那段）。
        //    ⚠️ 必须在 `started` 计时**之前**取 —— 首次要 spawn 一次 shell，
        //    那 ~0.1s 是平台开销，不该记在用户的命令头上。
        let shell_path = bash_tool_path().await;

        let started = Instant::now();

        // ⭐⭐ **超时必须真的把进程杀掉**（2026-10-26 慢通道发现的缺陷）
        //
        // 原来的写法是 `timeout(dur, cmd.output())` —— 那只是**放弃等待**，
        // 子进程照样跑。实测证据（agent 自己验的）：
        //
        //   > `sleep 20` 仍在运行（PID 45984，状态 `S+`，已运行 2 秒）。
        //   > 工具已经「超时放弃」了，但进程根本没有停
        //
        // `tokio` 的文档也明说：
        //   > a spawned process will, by default, **continue to execute
        //   > even after the `Child` handle has been dropped**
        //
        // 而且**光 `kill_on_drop` 不够**：`sh -c 'echo a; sleep 20'` 里
        // `sleep` 是 `sh` 的**子进程**，杀掉 `sh` 之后 `sleep` 会变孤儿。
        //
        // ⇒ 两步：
        //   ① `process_group(0)`：让 sh 成为**新进程组**的组长（pgid = pid）
        //   ② 超时时 `killpg(-pid)`：把**整组**杀掉（sh + 它派生的一切）
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(command)
            .current_dir(&cwd)
            // ⭐ 换掉从 launchd 继承的极简 PATH（见「用户 shell 的环境」那段）。
            //    ⚠️ 只改 PATH，不 env_clear —— 其余变量原样继承。
            .env("PATH", &shell_path)
            .kill_on_drop(true) // 兜底：万一下面那条路没走到
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0); // 独立进程组 ⇒ 能整组杀

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return Ok(err_envelope(
                    "spawn_failed",
                    &format!("起不了进程：{e}"),
                    "可能是 sh 不在 PATH，或者 cwd 不可访问。",
                ))
            }
        };
        // 先记下 pid —— 后面 killpg 要用
        let pid = child.id();

        // ⚠️⚠️ **不能用 `wait_with_output()`**（2026-10-26 CI 抓到的真 bug）
        //
        // 它**消费** `child`。超时的时候，future 被 drop ⇒ `child` 被 drop
        // ⇒ `kill_on_drop(true)` 先把 `sh` 杀了**并回收 pid** ⇒ 等轮到
        // `killpg(-pid)` 时，那个进程组已经失效了。
        //
        // 在 macOS 上碰巧赶上了（时序不同），**Linux CI 上没赶上** ——
        // 测试直接报「孙进程还活着」。
        //
        // ⇒ 改用 `child.wait()`（借 `&mut self`，**不消费**），
        //   这样 killpg 执行时 child 仍然活着，进程组一定有效。
        //
        // 代价：输出管道要**并发读**，否则子进程写满管道缓冲会卡死。
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        // ⚠️ 读任务**分块读 + channel 送出来**，不要 `read_to_end` 后返回整块。
        //
        // 因为：`read_to_end` 会一直读到 EOF，而**后台进程持有管道写端**时
        // EOF 永远不来 ⇒ 我们必须在 shell 退出后 abort 它。
        // 但如果数据在任务的局部变量里，abort 就**丢了**（实测：stdout 变空）。
        //
        // ⇒ 分块送 channel：abort 只是「不再等」，**已经读到的块还在**。
        let (tx_out, mut rx_out) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let (tx_err, mut rx_err) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();

        let mut read_out = tokio::spawn(pump(stdout_pipe, tx_out));
        let mut read_err = tokio::spawn(pump(stderr_pipe, tx_err));

        let wait = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()).await;

        let out = match wait {
            Ok(Ok(status)) => {
                // ⚠️⚠️ **不能 `read_out.await` 等 EOF**（2026-10-26 慢通道抓到的 bug）
                //
                // 现象（agent 报的）：`timeout_secs: 10`，命令体是后台起 daemon
                // + 立刻 echo，但工具跑了 **60027ms**，而且 `exitCode: 0`、没超时。
                //
                // 根因：**`sh` 退出 ≠ 输出结束**。
                //   `cd /tmp && nohup sleep 60 & echo hi`
                //   `&` 作用于整个 `cd … && …` 列表 ⇒ 会开一个**子 shell**
                //   ⇒ 子 shell **继承了 stdout 管道** ⇒ 它哪怕一个字都不写，
                //     也**持有写端** ⇒ `read_to_end` 等不到 EOF ⇒ 一直等到它死。
                //
                // 实测（同一台机器，`sleep 2` 做对照）：
                //   `sleep 2 >/dev/null & echo hi`              → 0.01s ✅
                //   `cd /tmp && sleep 2 >/dev/null & echo hi`   → 2.02s ❌
                //   `nohup sleep 2 >/dev/null & echo hi`        → 0.01s ✅
                //   `cd /tmp && nohup sleep 2 … & echo hi`      → 2.02s ❌（截图原样）
                //
                // ⇒ 语义应该是：**shell 退出 = 命令结束**。
                //   管道里剩下的东西读**一小段宽限**就够（shell 退出时它写的输出
                //   一定已经在管道缓冲里），读不完就 abort —— 绝不等 daemon 死。
                //
                // ⚠️ 为什么宽限是安全的：输出超过管道缓冲（64KB）时，shell 写会阻塞，
                //    而我们在并发读 ⇒ shell 退出时管道里剩的必然 ≤ 64KB，读完是毫秒级。
                // ⚠️⚠️ **不能无条件 `sleep(宽限)`**（2026-10-26 自查抓到）
                //
                // 第一版是 `sleep(PIPE_DRAIN_GRACE)` 然后 abort —— 能修好
                // 「等 daemon」的 bug，但代价是**每条命令都白等 200ms**：
                // 实测 `echo hi` 从几毫秒变成 **206ms**。
                //
                // ⇒ 正确语义：**读任务结束了就不等了**；只有它还在等（后台进程
                //   还持有管道）才用宽限兜底。
                //
                //   普通命令：shell 退出 + 管道 EOF ⇒ 读任务立刻结束 ⇒ 零等待
                //   有 daemon：shell 退出但管道没 EOF ⇒ 读任务挂着 ⇒ 宽限后 abort
                for task in [&mut read_out, &mut read_err] {
                    if tokio::time::timeout(PIPE_DRAIN_GRACE, &mut *task)
                        .await
                        .is_err()
                    {
                        task.abort();
                    }
                }
                std::process::Output {
                    status,
                    stdout: drain_chunks(&mut rx_out),
                    stderr: drain_chunks(&mut rx_err),
                }
            }
            Ok(Err(e)) => {
                read_out.abort();
                read_err.abort();
                return Ok(err_envelope(
                    "wait_failed",
                    &format!("等进程结束时出错：{e}"),
                    "进程可能被外部杀掉了。",
                ));
            }
            Err(_) => {
                // ⭐ 杀**整个进程组**（不是只杀 sh）—— 此刻 child 还活着，pgid 有效
                kill_process_group(pid);

                // ⚠️ 回收僵尸，但**绝不能无限等**。
                //
                // 原来的写法是裸 `child.wait().await` —— 如果 killpg 因为任何
                // 原因没生效（权限 / 平台差异 / pgid 失效），sh 会一直跑到命令
                // 自己结束（例：`sleep 30` 就等 30 秒）。
                // ⇒ 「超时」变成了「等更久」，比不超时还糟。
                //
                // 实测证据（2026-10-26 负向验证）：拿掉 killpg 后那条测试
                // **仍然通过**，但从 1.3 秒变成 **30.33 秒** —— 它就是等到
                // sleep 自然结束才去检查进程状态，自然「看不到活着的进程」。
                //
                // ⇒ 只给 2 秒：够 SIGKILL 生效，不够任何长命令自然跑完。
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;

                // 管道会在进程组死后 EOF，读任务自然结束
                read_out.abort();
                read_err.abort();

                // ⚠️ 超时**不是命令失败**，是「它跑太久了，我把它停了」——
                //    要说清楚「已终止」，否则 agent 会以为有个东西还在后台跑。
                return Ok(json!({
                    "error": "timeout",
                    "message": format!(
                        "命令超过 {timeout_secs} 秒还没结束，已终止该进程组"
                    ),
                    "hint": "换个更快的做法，或者把 timeout_secs 给大一点。⚠️ 别盲目重试同样的命令 —— 它会再超时一次。",
                    "cwd": cwd.display().to_string(),
                    "status": { "killed": true, "timeoutSecs": timeout_secs },
                    "changed": []
                })
                .to_string());
            }
        };

        let duration_ms = started.elapsed().as_millis() as u64;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let (stdout_t, cut_out) = truncate_bytes(&stdout, BASH_MAX_OUTPUT);
        let (stderr_t, cut_err) = truncate_bytes(&stderr, BASH_MAX_OUTPUT);

        // ⚠️ 退出码非 0 **不算工具失败**（`grep` 没匹配到就是 1）。
        //    工具失败只有：超时 / 起不了进程 / cwd 不存在。
        Ok(json!({
            "exitCode": out.status.code(),
            "stdout": stdout_t,
            "stderr": stderr_t,
            "cwd": cwd.display().to_string(),
            "durationMs": duration_ms,
            "status": {
                "truncatedStdout": cut_out,
                "truncatedStderr": cut_err,
                "signaled": out.status.code().is_none()
            },
            "changed": []
        })
        .to_string())
    }
}

/// 造**绑了 scope** 的三个工具（read / write / bash）。
///
/// ⚠️ 每个 agent 调一次 —— 家不同，实例就不同。
/// 它们不是「全局工具」，所以给全体 agent 不构成跨房间。
pub fn scoped_tools(scope: FsScope) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ReadTool::new(scope.clone())),
        Arc::new(EditTool::new(scope.clone())),
        Arc::new(WriteTool::new(scope.clone())),
        Arc::new(BashTool::new(scope)),
    ]
}

// ══════════════════════════════════════════════════════════════════════
// 单元测试：PATH 解析的**纯逻辑**
// ══════════════════════════════════════════════════════════════════════
//
// ⚠️ 这里只测纯函数。**真实抓取**（spawn 用户登录 shell）依赖本机配置，
//    放到 `tests/fs_tools.rs` 里的 `#[ignore]` 冒烟测试 —— 那一条跑不跑
//    由人决定，不假装它在 CI 里被验了。
#[cfg(test)]
mod shell_path_tests {
    use super::*;

    /// 交互 shell 会往 stdout 打问候语 / 插件提示 —— 标记法必须能精确剔除。
    ///
    /// ⚠️ 这条就是「为什么不取最后一行」：真实输出里标记后面还有东西。
    #[test]
    fn extract_between_ignores_shell_greeting() {
        let raw = format!(
            "Last login: Tue Nov  4 18:00:00 on ttys002\nWelcome back!\n\
             {PROBE_START}/a:/b{PROBE_END}\ntrailing noise"
        );
        assert_eq!(
            extract_between(&raw, PROBE_START, PROBE_END).as_deref(),
            Some("/a:/b")
        );
    }

    /// ⚠️ 「没抓到」必须是 `None`，**不能退化成空串** ——
    /// 空 PATH 会让**所有**命令都找不到，比现在更糟。
    #[test]
    fn extract_between_missing_or_half_marker_is_none() {
        assert_eq!(extract_between("no markers", PROBE_START, PROBE_END), None);
        assert_eq!(
            extract_between(&format!("{PROBE_START}only start"), PROBE_START, PROBE_END),
            None
        );
        assert_eq!(
            extract_between(&format!("only end{PROBE_END}"), PROBE_START, PROBE_END),
            None
        );
    }

    #[test]
    fn extract_between_empty_content_is_none() {
        let raw = format!("{PROBE_START}{PROBE_END}");
        assert_eq!(extract_between(&raw, PROBE_START, PROBE_END), None);
    }

    /// 多条完整标记时取**第一条**（防御：用户 shell 配置里 echo 了我们那个标记）。
    #[test]
    fn extract_between_takes_first_complete_pair() {
        let raw = format!("{PROBE_START}/first{PROBE_END}{PROBE_START}/second{PROBE_END}");
        assert_eq!(
            extract_between(&raw, PROBE_START, PROBE_END).as_deref(),
            Some("/first")
        );
    }

    #[test]
    fn merge_paths_dedups_and_keeps_priority() {
        assert_eq!(merge_paths("/a:/b:/c", "/b:/d"), "/a:/b:/c:/d");
    }

    /// 空段在 PATH 里等价于「当前目录」—— 不该留（安全问题）。
    #[test]
    fn merge_paths_drops_empty_segments() {
        assert_eq!(merge_paths("/a::/b:", ""), "/a:/b");
    }

    #[test]
    fn merge_paths_handles_empty_primary() {
        assert_eq!(merge_paths("", "/x:/y"), "/x:/y");
    }

    #[test]
    fn merge_paths_handles_both_empty() {
        assert_eq!(merge_paths("", ""), "");
    }

    /// ⭐ 本次修的**直接目标**：兜底里必须有 `~/.cargo/bin`。
    ///
    /// 没有它，抓 shell 一旦失败（超时 / 用户换了个怪 shell），cargo 又不见了。
    #[test]
    fn fallback_contains_cargo_bin() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            return; // 无 HOME 的环境（某些 CI 容器）不适用这条
        }
        let entries = fallback_path_entries();
        let want = format!("{home}/.cargo/bin");
        assert!(
            entries.contains(&want),
            "兜底必须含 {want}，实际 {entries:?}"
        );
    }
}
