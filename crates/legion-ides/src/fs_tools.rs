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
//! let scope = FsScope::new(paths.workspace(spec.id()));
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

/// 后台任务「跑太久」的默认阀值 —— **别名，不是定义**（issue #692）。
///
/// 真值在 [`legion_core::domain::fs_tools::DEFAULT_NOTIFY_AFTER_SECS`]。
///
/// ## ⚠️ 为什么这里不写第二份 600
///
/// 因为这个数**有两个消费者**：工具声明的 `input_schema.default`（在 core）
/// 和本文件的参数解析。两处各写一份的话会漂，而漂了**没人会发现**
/// —— schema 说 600、实际按 300 算，两边看起来都对。
///
/// 声明层是唯一真相源，执行层引用它。
use legion_core::domain::fs_tools::DEFAULT_NOTIFY_AFTER_SECS as BASH_DEFAULT_NOTIFY_AFTER;
use legion_core::domain::scope::Scope;
use legion_core::paths::Roots;
use legion_core::secrets;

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
    ///
    /// ⭐ **`pub(crate)`：这是「相对路径怎么解」的**唯一实现**（2026-11-23）。
    ///
    /// 以前 `legion_show` 自己写了一份（`root.join` 手写），两份在 Windows 上
    /// 立刻分叉：这里 `root.join(Path::new("tmp/x"))` 保留原 `/`，
    /// 而“两次 join”的写法会把分隔符归一成 `\` —— **同一个文件两个字符串**。
    /// CI 的 windows/cargo test 抓到过这个分叉（#912）。
    ///
    /// ⇒ 拍板：需要解相对路径的模块都调这个，不再各自写一份。
    pub(crate) fn resolve(&self, p: &str) -> PathBuf {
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

/// `between` 不给 `max_removed` 时用的默认上限（字节）。
///
/// # 这个数字怎么来的
///
/// 实测（`/tmp/editlab/lab4.py`）：锚点选错时，一条 `between` **静默删掉了
/// 742 字节（全文 812）**，而且不报错 —— 我以为只是改一句。
///
/// 6000 是个「正常改一大段文档注释肯定够、但不会一瞬间删掉整个源文件」的量级。
/// 超了就拒绝并**报出实际会删多少**，让我自己判断是不是锚点选错了。
pub const DEFAULT_MAX_REMOVED: usize = 6000;

impl EditTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

/// 一条待执行的替换（已通过参数校验）。
///
/// # ⚠️ 为什么是 enum 而不是「一个结构体加可选字段」
///
/// 两种锚点的**语义完全不同**：
///
/// | | `Replace` | `Between` |
/// |---|---|---|
/// | 定位方式 | `old` 唯一命中一处 | `start` / `end` **两个**锚点夹住一段 |
/// | 能不能唯一定位 | 靠 `old` 自己 | 靠 `start` 和 `end` 各自唯一 |
/// | 失败模式 | no_match / ambiguous | 拓点选错 ⇒ **静默删掉一大段** ⇒ 必须要 `max_removed` |
///
/// 用可选字段的话，会有「`between` 和 `old` 同时给了怎么办」这种**根本不存在的状态**
/// —— 让它在类型上就不可能，比在运行时报错好。
enum EditSpec<'a> {
    /// 字符串锚点：找 `old`，换成 `new`。
    Replace {
        index: usize,
        old: &'a str,
        new: &'a str,
        /// `all: true` ⇒ 允许多处命中（必须有 `expect`）
        expect: Option<u64>,
        /// `occurrence: N` ⇒ 多处命中时**只改第 N 处**
        ///
        /// ⭐ 这是「不用把 old 写长」的关键：
        /// `let x = 1;` 出现 5 次，我只想改第 3 次 ⇒ 以前必须把 old 写长（带上
        /// 上下文）来让它唯一，而写长就容易漂，漂了就 `no_match`。
        /// 现在只需 `occurrence: 3`。
        occurrence: Option<u64>,
    },

    /// 两短锚点切片：把 `start` 和 `end` **之间**的内容换成 `new`。
    ///
    /// ⭐ 这是今天对照实验里最快的方案（100% 成功、1.00 次、134 字节）。
    /// 因为**锚点短了就不会漂** —— 复述 128 字节的 old 几乎必然漂一个字符，
    /// 复述 20 字节的首行几乎不会。
    ///
    /// ## ⚠️ 它有个致命风险：静默删太多
    ///
    /// 实测：正常用删 61 字节（对的）；**锚点选错删了 742 字节（全文 812），而且不报错**。
    /// 这跟 fuzzy matching 是同一个病 —— 「改对了地方，顺手多改了别处」。
    ///
    /// ⇒ 所以 `max_removed` 是**必填护栏**（可给默认值），
    ///    跟 `all: true` 必须配 `expect` 是同一个判据：
    ///    **让工具来推翻我的预期，而不是让我的预期悄悄通过。**
    Between {
        index: usize,
        start: &'a str,
        end: &'a str,
        new: &'a str,
        /// 夹住的那段最多允许多少字节。超了就拒绝。
        max_removed: usize,
    },
}

impl EditSpec<'_> {
    fn index(&self) -> usize {
        match self {
            Self::Replace { index, .. } | Self::Between { index, .. } => *index,
        }
    }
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

/// ⭐ **多行锚点时，找「第几行开始不一致」**（issue #210）。
///
/// # 为什么需要 —— 这条推翻了 2026-10-27 的一个判断
///
/// `closest_line` 的注释当时写着：
///
/// > ⚠️ 只用首行做探针：多行锚点要在这里做块匹配，复杂度和收益不成比例。
/// > 对 agent 来说「最像的这一行」已经够它改对锚点了。
///
/// **2026-11-05 实测推翻**：改一段 4 行注释时，`closest` 报 `similarity: 1.0`
/// —— 因为**首行完全匹配**（谁会连第一行都打错？）。而整块 `no_match`。
///
/// ⇒ 只报首行 = 等于没报。真正漂移的是**中间**。
///
/// # 返回值
///
/// `Some((anchor_lines, file_lines, k))`：锚点从文件第 `file_lines[k]` 行开始对齐，
/// 第 `k` 行开始不一致。
fn first_mismatch<'a>(
    content: &'a str,
    anchor: &'a str,
) -> Option<(Vec<&'a str>, Vec<&'a str>, usize, usize)> {
    // ⚠️ 用 `split('\n')` 而不是 `lines()`：前者保留 `\r`，而 CRLF 文件里
    //    「只差一个 \r」正是最高频的失败原因之一。逐字节就是要逐字节。
    let anchor_lines: Vec<&str> = anchor.split('\n').collect();
    if anchor_lines.len() < 2 {
        return None; // 单行锚点没有「第几行」可言
    }
    let file_lines: Vec<&str> = content.split('\n').collect();

    // ① 拿锚点里**第一个非空行**做探针，估出它在文件里对应哪一行。
    let probe_idx = anchor_lines.iter().position(|l| !l.trim().is_empty())?;
    let probe = anchor_lines[probe_idx];

    let mut best: Option<(usize, f64)> = None;
    for (i, line) in file_lines.iter().enumerate() {
        let sim = similarity(probe.trim(), line.trim());
        if best.is_none_or(|(_, b)| sim > b) {
            best = Some((i, sim));
        }
    }
    let (probe_file_idx, probe_sim) = best?;
    // 太不像 ⇒ 根本不是同一段，别硬对齐（会指错地方，比不指更糟）
    if probe_sim < 0.5 {
        return None;
    }

    // ② 往回推锚点的起始行。
    let start = probe_file_idx.saturating_sub(probe_idx);

    // ③ 逐行比，找第一个不一致。
    for k in 0..anchor_lines.len() {
        let ci = start + k;
        if ci >= file_lines.len() {
            // 文件不够长 —— 锚点比文件还长，起点估错了
            return Some((anchor_lines, file_lines, start, k));
        }
        if anchor_lines[k] != file_lines[ci] {
            return Some((anchor_lines, file_lines, start, k));
        }
    }

    // 所有行都对上了却还没匹配上 ⇒ 不可能（除非上游有 bug），退回 closest
    None
}

/// `no_match` 的完整信封 —— **把「差在哪」说干净，让我不用重读文件**。
///
/// # 判据（我自己的验收标准）
///
/// **光看这个返回，我要能直接改对，不需要再 `read` 一次。**
///
/// 这是 2026-10-27 那份调研里最值钱的一条（引自 `pi-semantic-edit` 的设计说明）：
///
/// > **Hints, not dead ends.** No-match errors quote the closest real text,
/// > name the differing lines, and say what to copy; retries stop being blind.
///
/// # 三层降级
///
/// 1. 多行锚点 + 能行对齐 ⇒ 报 `first_mismatch`（第几行 + 两边内容）
/// 2. 单行 / 对不上 ⇒ 报 `closest`（最像的一行 + 差在哪）
/// 3. 连相似行都没有 ⇒ 提示「路径错了 / 内容不在这里」
fn no_match_envelope(index: usize, anchor: &str, content: &str, what: &str) -> String {
    let mut env = json!({
        "error": "no_match",
        "message": format!("第 {index} 条 edit {what}"),
        "searched": anchor,
        "changed": [],
    });

    // ── 第一层：多行锚点逐行对齐 ──
    if let Some((anchor_lines, file_lines, start, k)) = first_mismatch(content, anchor) {
        let you = anchor_lines.get(k).copied().unwrap_or("");
        let file = file_lines
            .get(start + k)
            .copied()
            .unwrap_or("（文件到这里就结束了）");
        env["first_mismatch"] = json!({
            "your_line_index": k + 1,
            "file_line": start + k + 1,
            "you_wrote": you,
            "file_has": file,
            // ⭐ 最常见的情况单独点出来：去掉空白后一样 ⇒ 差在缩进/行尾
            "identical_after_trim": you.trim() == file.trim(),
        });
        // ⚠️ **同时把 closest 也填上** —— `closest.note` 是一条已有的产品保证
        //    （`tests/fs_tools.rs::edit_crlf_file_with_lf_anchor_explains_line_endings`
        //    钉着它）。逐行对齐是更精确的信息，但**不能因此丢掉旧保证**。
        env["closest"] = json!({
            "line": start + k + 1,
            "text": file,
            "similarity": (similarity(you.trim(), file.trim()) * 100.0).round() / 100.0,
        });

        env["hint"] = json!(if you.trim() == file.trim() {
            if content.contains("\r\n") && !anchor.contains('\r') {
                "你给的第 {} 行和文件里那行**去掉首尾空白后完全一样** —— 文件是 CRLF（\\r\\n），你的锚点里写的是 \\n。跨行锚点要把换行写成 \\r\\n，或者只取同一行里的片段。"
                    .replace("{}", &(k + 1).to_string())
            } else {
                format!(
                    "你给的第 {} 行和文件里那行**去掉首尾空白后完全一样** —— 差别在缩进或行内空白。照 file_has 原样抄。",
                    k + 1
                )
            }
        } else {
            format!(
                "从你给的第 {} 行（文件第 {} 行）开始不一致。**只改这一行**，其余不用动 —— 把 you_wrote 换成 file_has 再发一次。",
                k + 1,
                start + k + 1
            )
        });

        // ⭐ `closest.note` 填上「差在哪」—— 这是给「只差空白」那种情况准备的，
        //    它比 hint 更贴近「这一行该怎么改」（`tests/fs_tools.rs` 钉着这条）。
        if you.trim() == file.trim() {
            env["closest"]["note"] = json!(if content.contains("\r\n") && !anchor.contains('\r') {
                "这一行去掉首尾空白后和你给的完全一样 —— 文件是 CRLF(\\r\\n)，你的 old 里多半写的是 \\n。跨行锚点要把换行写成 \\r\\n，或者只取同一行里的片段。"
            } else {
                "这一行去掉首尾空白后和你给的完全一样 —— 差别在缩进或行内空白。照 closest.text 原样复制。"
            });
        }
        return env.to_string();
    }

    // ── 第二层：单行锚点 / 对不上 ⇒ 最像的一行 ──
    if let Some((line, text, sim)) = closest_line(content, anchor) {
        let mut c = json!({
            "line": line,
            "text": text,
            "similarity": (sim * 100.0).round() / 100.0,
        });
        if sim >= 0.999 {
            c["note"] = json!(if content.contains("\r\n") {
                "这一行去掉首尾空白后和你给的完全一样 —— 文件是 CRLF(\\r\\n)，你的 old 里多半写的是 \\n。跨行锚点要把换行写成 \\r\\n，或者只取同一行里的片段。"
            } else {
                "这一行去掉首尾空白后和你给的完全一样 —— 差别在缩进或行内空白。照 closest.text 原样复制。"
            });
        }
        env["closest"] = c;
        env["hint"] = json!("照着 closest 里的原文抄，不要凭记忆重猜。改不动就先 read 一遍。");
        return env.to_string();
    }

    // ── 第三层：什么都没有 ──
    env["closest"] = Value::Null;
    env["hint"] =
        json!("文件里没有相似的行。可能是路径错了，或者这段内容根本不在这里 —— 先 read 确认。");
    env.to_string()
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
    //
    // ⚠️ `mode` 只有 unix 用得上 —— 但**参数不能去掉**：调用方按平台无关的方式
    //    传它，去掉会让签名跟平台耦合。下面这行是「显式声明 Windows 上不用」，
    //    不是掩盖（改叫 `_mode` 会让「这参数干嘛的」变含糊，见 #280）。
    #[cfg(not(unix))]
    let _ = mode;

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
        //
        // ⭐ **两种锚点形状**（2026-11-05，issue #210）：
        //
        // | 形状 | 例子 | 什么时候用 |
        // |---|---|---|
        // | `{old, new}` | `{"old": "fn main() {", "new": "fn main() -> R {"}` | 改一小段 |
        // | `{between: [start, end], new}` | `{"between": ["// 起", "// 止"], "new": "..."}` | **替换一大段中间内容** |
        //
        // 第二种是这次加的重点：对照实验（`/tmp/editlab/`）显示它
        // **100% 成功、1.00 次、134 字节** —— 因为锚点短了就不会漂。
        let mut specs: Vec<EditSpec> = Vec::new();
        for (i, v) in edits_val.iter().enumerate() {
            // ── 形状一：两短锚点切片 ──
            //
            // ⚠️ 先判这个：给了 `between` 就按切片处理，不看 `old`。
            if let Some(b) = v.get("between") {
                if v.get("old").is_some() {
                    return Ok(err_envelope(
                        "ambiguous_shape",
                        &format!("第 {i} 条 edit 同时给了 between 和 old —— 我不知道你要哪种"),
                        "二选一：要么 {old, new}（字符串锚点），要么 {between: [start, end], new}（切片）。",
                    ));
                }
                let (Some(start), Some(end)) = (
                    b.get(0).and_then(|x| x.as_str()),
                    b.get(1).and_then(|x| x.as_str()),
                ) else {
                    return Ok(err_envelope(
                        "bad_between",
                        &format!("第 {i} 条 edit 的 between 必须是两个字符串：[start, end]"),
                        "例如 {\"between\": [\"// 从这里开始\", \"// 到这里结束\"], \"new\": \"...\"}",
                    ));
                };
                let Some(new) = v.get("new").and_then(|x| x.as_str()) else {
                    return Ok(err_envelope(
                        "missing_params",
                        &format!("第 {i} 条 edit 缺 new"),
                        "between 形状也要给 new（用空串表示「中间全删掉」）。",
                    ));
                };
                if start.is_empty() || end.is_empty() {
                    return Ok(err_envelope(
                        "empty_old",
                        &format!("第 {i} 条 edit 的 between 里有空锚点"),
                        "两个锚点都不能是空串 —— 空串会匹配每一个位置。",
                    ));
                }
                // ⚠️ max_removed 是**护栏**，不是可选项：见 EditSpec::Between 的文档。
                let max_removed = v
                    .get("max_removed")
                    .and_then(|x| x.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(DEFAULT_MAX_REMOVED);
                specs.push(EditSpec::Between {
                    index: i,
                    start,
                    end,
                    new,
                    max_removed,
                });
                continue;
            }

            // ── 形状二：字符串锚点（原有行为，一个字节都没变）──
            let (Some(old), Some(new)) = (
                v.get("old").and_then(|x| x.as_str()),
                v.get("new").and_then(|x| x.as_str()),
            ) else {
                return Ok(err_envelope(
                    "missing_params",
                    &format!("第 {i} 条 edit 缺 old 或 new（或者用 between: [start, end]）"),
                    "两种形状：{\"old\": ..., \"new\": ...} 或 {\"between\": [start, end], \"new\": ...}。",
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
            let occurrence = v.get("occurrence").and_then(|x| x.as_u64());

            // `occurrence` 和 `all`/`expect` 是**互斥**的两种「多处命中」处理方式：
            //   · occurrence = 只改第 N 处
            //   · all + expect = 全改，且我预期有 N 处
            // 同时给会变成「全改第 N 处」这种没意义的要求 ⇒ 拒绝。
            if occurrence.is_some() && all {
                return Ok(err_envelope(
                    "conflicting_params",
                    &format!("第 {i} 条 edit 同时给了 occurrence 和 all"),
                    "occ 只改一处，all 全改 —— 二选一。只改某一处用 occurrence: N；全改用 all: true + expect: N。",
                ));
            }
            if occurrence == Some(0) {
                return Ok(err_envelope(
                    "bad_occurrence",
                    &format!("第 {i} 条 edit 的 occurrence 是 0"),
                    "occurrence 从 1 开始数（第 1 处、第 2 处……）。",
                ));
            }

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

            specs.push(EditSpec::Replace {
                index: i,
                old,
                new,
                expect,
                occurrence,
            });
        }

        // ── 计算所有命中（仍然不碰磁盘）──
        let mut hits: Vec<Hit> = Vec::new();
        let mut summaries: Vec<Value> = Vec::new();

        for spec in &specs {
            // ⭐ 两种锚点走两条路。共同点是：**都在这里把错报干净**，
            //    不能拖到写盘之后 —— 那时已经改坏文件了。
            match spec {
                EditSpec::Between {
                    index,
                    start,
                    end,
                    new,
                    max_removed,
                } => {
                    // ① 两个锚点都必须**唯一**。
                    //
                    // ⚠️ 不唯一就拒绝，不能「用第一处」—— 那等于静默替我选了一个位置，
                    //    跟 fuzzy matching 是同一个病（改对了地方，顺手多改了别处）。
                    for (which, anchor) in [("start", *start), ("end", *end)] {
                        let n = content.match_indices(anchor).count();
                        if n == 0 {
                            return Ok(no_match_envelope(
                                *index,
                                anchor,
                                content,
                                &format!("between 的 {which} 锚点在文件里找不到"),
                            ));
                        }
                        if n > 1 {
                            let lines: Vec<usize> = content
                                .match_indices(anchor)
                                .map(|(p, _)| line_of(content, p))
                                .collect();
                            return Ok(json!({
                                "error": "ambiguous",
                                "message": format!(
                                    "第 {index} 条 edit 的 {which} 锚点在文件里出现 {n} 处 —— 一个字都没改"
                                ),
                                "which": which,
                                "anchor": anchor,
                                "found": n,
                                "lines": lines,
                                "hint": "把锚点写长一点让它唯一（多带几个字），或者改用 {old, new} 形状。",
                                "changed": [],
                            })
                            .to_string());
                        }
                    }

                    // ② 顺序必须在：end 得在 start 之后，否则是反向区间。
                    let a = content.find(start).expect("上面刚校验过唯一存在");
                    let start_end = a + start.len();
                    let b = content.find(end).expect("上面刚校验过唯一存在");
                    if b < start_end {
                        return Ok(err_envelope(
                            "bad_between",
                            &format!(
                                "第 {index} 条 edit 的 end 锚点在 start 锚点**之前**（行 {} vs 行 {}）",
                                line_of(content, b),
                                line_of(content, a)
                            ),
                            "between 是「把 start 和 end 之间的内容换掉」—— start 必须在前面。检查是不是把两个锚点写反了。",
                        ));
                    }

                    // ③ ⭐ 护栏：切掉太多就拒绝。
                    //
                    // 实测（`/tmp/editlab/lab4.py`）：锚点选错时一条 between
                    // **静默删掉 742 字节（全文 812）而且不报错**。
                    // 这跟 `all: true` 不配 `expect` 是同一个病 ——
                    // 我以为只改一句，实际删了大半个文件。
                    let removed = b - start_end;
                    if removed > *max_removed {
                        return Ok(json!({
                            "error": "removes_too_much",
                            "message": format!(
                                "第 {index} 条 edit 会删掉 {removed} 字节，超过上限 {max_removed} —— 一个字都没改"
                            ),
                            "would_remove": removed,
                            "max_removed": max_removed,
                            "your_new_len": new.len(),
                            "start_line": line_of(content, a),
                            "end_line": line_of(content, b),
                            "hint": if new.len() * 10 < removed {
                                format!("你要写入的只有 {} 字节，却会删掉 {removed} 字节 —— 多半是锚点选错了（选到了文件开头/结尾？）。先 read 确认边界。", new.len())
                            } else {
                                "确实要删这么多就显式给 max_removed（比如 max_removed: 20000）。".to_string()
                            },
                            "changed": [],
                        })
                        .to_string());
                    }

                    hits.push(Hit {
                        start: start_end,
                        end: b,
                        repl: new.to_string(),
                        edit_index: *index,
                    });
                    summaries.push(json!({
                        "index": index,
                        "kind": "between",
                        "lines": [line_of(content, a), line_of(content, b)],
                        "removed_bytes": removed,
                        "added_bytes": new.len(),
                    }));
                }

                EditSpec::Replace {
                    index,
                    old,
                    new,
                    expect,
                    occurrence,
                } => {
                    let positions: Vec<usize> =
                        content.match_indices(old).map(|(i, _)| i).collect();

                    // 0 处 ⇒ 拒绝，但给出「第几行开始不一致」
                    if positions.is_empty() {
                        return Ok(no_match_envelope(
                            *index,
                            old,
                            content,
                            "找不到锚点（逐字节匹配）",
                        ));
                    }

                    // ⭐ occurrence：只改第 N 处
                    if let Some(occ) = occurrence {
                        let idx = *occ as usize;
                        if idx > positions.len() {
                            return Ok(json!({
                                "error": "occurrence_out_of_range",
                                "message": format!(
                                    "第 {index} 条 edit 要第 {occ} 处，但只命中 {} 处 —— 一个字都没改",
                                    positions.len()
                                ),
                                "found": positions.len(),
                                "lines": positions.iter().map(|p| line_of(content, *p)).collect::<Vec<_>>(),
                                "hint": "occurrence 从 1 开始数。看看上面这些行号，确认你要的是第几处。",
                                "changed": [],
                            })
                            .to_string());
                        }
                        let pos = positions[idx - 1];
                        hits.push(Hit {
                            start: pos,
                            end: pos + old.len(),
                            repl: new.to_string(),
                            edit_index: *index,
                        });
                        summaries.push(json!({
                            "index": index,
                            "kind": "replace",
                            "matches": positions.len(),
                            "occurrence": occ,
                            "lines": [line_of(content, pos)],
                        }));
                        continue;
                    }

                    // expect 给了 ⇒ 实际必须精确等于预期
                    if let Some(exp) = expect {
                        if positions.len() as u64 != *exp {
                            return Ok(json!({
                                "error": "expect_mismatch",
                                "message": format!(
                                    "第 {index} 条 edit 你预期 {} 处，实际命中 {} 处 —— 一个字都没改",
                                    exp, positions.len()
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
                        //
                        // ⭐ 这里多给一条出路：`occurrence: N`。
                        //    以前只能说「把 old 写长一点」—— 而写长就容易漂，
                        //    漂了就 no_match，于是我只能换 python。这正是这次要解决的循环。
                        return Ok(json!({
                            "error": "ambiguous",
                            "message": format!(
                                "第 {index} 条 edit 的锚点命中 {} 处，但没说改哪一处 —— 一个字都没改",
                                positions.len()
                            ),
                            "found": positions.len(),
                            "lines": positions.iter().map(|p| line_of(content, *p)).collect::<Vec<_>>(),
                            "hint": "三种出路：① 只改一处就给 occurrence: N（N 是上面行号里的第几个）；② 全改就加 all: true 和 expect: N；③ 把 old 写长让它唯一。**推荐 ①** —— 不用重抄原文。",
                            "changed": [],
                        })
                        .to_string());
                    }

                    for &pos in &positions {
                        hits.push(Hit {
                            start: pos,
                            end: pos + old.len(),
                            repl: new.to_string(),
                            edit_index: *index,
                        });
                    }
                    summaries.push(json!({
                        "index": index,
                        "kind": "replace",
                        "matches": positions.len(),
                        "lines": positions.iter().map(|p| line_of(content, *p)).collect::<Vec<_>>(),
                    }));
                }
            }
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
            let mine: Vec<&Hit> = hits
                .iter()
                .filter(|h| h.edit_index == spec.index())
                .collect();
            // ⚠️ diff 直接从**文件里的真实内容**取（h.start..h.end），
            //    不从 spec.old 取 —— 两种锚点共用一条 diff 路径，
            //    而且 between 的「被切掉那段」只有内容里有。
            for h in &mine {
                let ln = line_of(content, h.start);
                let removed = &content[h.start..h.end];
                let old_lines = removed.split('\n').count().max(1);
                let new_lines = h.repl.split('\n').count().max(1);
                diff.push_str(&format!("@@ -{ln},{old_lines} +{ln},{new_lines} @@\n"));
                for l in removed.lines() {
                    diff.push_str(&format!("-{l}\n"));
                }
                for l in h.repl.lines() {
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

/// ⭐ 把 `notify_after_secs` 参数解成「要不要叫、超过多久叫」（issue #692）。
///
/// ## 为什么抽成纯函数
///
/// 因为这四种形态的语义**很容易写混**，而混了的后果全都不可见：
///
/// | 输入 | 语义 |
/// |---|---|
/// | 没给 key | 默认 600 秒（开着） |
/// | `null` | **别管我** —— 显式关掉 |
/// | `0` | **别管我** —— 同 `null`，两种写法都接 |
/// | 正整数 | 超过它叫一次 |
/// | 别的类型 | 用默认（**故意不报错**） |
///
/// ⚠️ 最要命的一条：`null` 和「没给 key」**意思相反**。用
/// `unwrap_or(default)` 的话两者会被当成同一件事 ⇒ agent 想关的时候
/// 只能不给，而不给就是开 ⇒ **这个开关永远关不掉**。
///
/// ## ⚠️ 为什么不校验类型、不报错
///
/// bash 是逃生舱。提醒阀值填歪了（写成字符串、负数、小数）不该让
/// 整条命令起不来 —— 一条能跑的命令比一份漂亮的参数校验重要。
/// 落回默认值（开着）是安全的那一侧：最坏情况是多提醒一次，
/// 而不是「任务起了但永远不会被叫」。
fn notify_after_from_args(args: &Value) -> Option<Duration> {
    let default = || Some(Duration::from_secs(BASH_DEFAULT_NOTIFY_AFTER));

    match args.get("notify_after_secs") {
        None => default(),
        Some(Value::Null) => None,
        Some(v) => match v.as_u64() {
            // ⚠️ `0` = 关掉，不是「立刻叫」—— 0 秒阈值等于每拍都命中
            Some(0) => None,
            Some(n) => Some(Duration::from_secs(n)),
            None => default(),
        },
    }
}

/// ⭐ 后台任务的**人话名**（issue #883）—— `None` = 没填 / 填了空白。
///
/// ## 为什么只在这里收敛「有没有」，不在这里截断
///
/// 截断（60 字符 + `…`）在 `processes::register` 里做 —— 表是真相源，
/// 进去的就是最终形态。这里只回答一个问题：**agent 到底填没填**。
/// 空串 / 全空白 / `null` 都算没填（`None`），否则 UI 会显一个空标题，
/// 比不显更糟。
///
/// ⚠️ 非字符串（比如误传数字）也当没填 —— 不能因此拒掉整条后台命令，
/// 名字只是辅助信息，不该变成拒绝理由。
fn title_from_args(args: &Value) -> Option<String> {
    let raw = args.get("title")?.as_str()?.trim();
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

/// ⭐ **子进程的 stdin：一个立刻 EOF 的源**（issue #709）。
///
/// ## 为什么必须是它（不是「不设」）
///
/// 不设 `.stdin()` ⇒ 子进程**继承父进程的 stdin**。如果父进程（legion 壳）
/// 从终端启动，那个 stdin 就是一个**开着等输入的控制台** —— 于是：
///
/// ```text
/// 一条缺必选参数的命令去读 stdin
///   ⇒ 没人敲字
///     ⇒ 它干等，直到工具超时
/// ```
///
/// 实测（#709，tckm.paxc 报的）：
///
/// | | |
/// |---|---|
/// | 它会失败吗 | **不会**。exitCode 0，输出看起来完全正常 |
/// | 会报错吗 | **不会**。提示在 stderr，很容易当成噪音 |
/// | 唯一症状 | **变慢**。一条 1 秒的收工检查跑了 **96.8 秒** |
///
/// 「看着没坏、只是慢」是这类 bug 的全部价值 —— 没人会去查一条成功返回的命令。
///
/// ## 哪些命令会这样
///
/// 不止 `echo`：
///
/// | | |
/// |---|---|
/// | PowerShell 任何 cmdlet 的必选参数 | 裸 `echo` = `Write-Output` 缺 `-InputObject` ⇒ 提示并等输入 |
/// | `Read-Host` / `Get-Credential` | 设计上就读输入 |
/// | 任何等 TTY 的交互式程序 | `git commit`（无 `-m`）、`ssh`、`npm init`（无 `-y`）|
///
/// ⇒ **agent 写错一个有副作用的命令，代价不是报错，是静默挂到超时。**
///
/// ## ⚠️ 为什么不会破坏 `|` 和 `<`（有人会担心）
///
/// 因为那两条**根本不经过继承来的 stdin** —— shell 在内部就重新绑定了：
///
/// ```bash
/// echo "hi" | cat        # cat 的 stdin 是 shell 建的管道
/// git apply < patch      # 重定向，同上
/// python - <<< "code"    # 同上
/// ```
///
/// 实测（本机，stdin=DEVNULL）：`echo hi | cat`、`cat < 文件`、`printf | tr`
/// 全部正常。关掉只影响「**没人重定向，而程序自己主动去读 stdin**」那条路
/// —— 而那正是我们要它立刻失败的场景。
///
/// ## ⚠️ 为什么不加「允许交互」的参数
///
/// legion 的纪律：**真第二个使用者出现之前不抽**。现在这种使用者是 0 个
/// （真要喂 stdin，shell 里 `<<<` / heredoc 就够了）。默认开着的代价是
/// 「偶尔静默挂 96 秒且查不出来」，两者不对称。
///
/// ## ⚠️ 两个 spawn 点都要调
///
/// 前台（`tokio::process::Command`）和后台（`std::process::Command`）各一处。
/// 漏一处 = **一半形态的命令**会静默挂，而测试很可能碰巧只走了其中一种。
fn stdin_eof() -> std::process::Stdio {
    std::process::Stdio::null()
}

pub struct BashTool {
    scope: FsScope,
    /// ⭐ 起这个工具的 agent（后台任务要登记归属，issue #495 阶段 ②）。
    ///
    /// ## 为什么不能从 `FsScope` 里掏
    ///
    /// `FsScope` 只有 `root`（家目录）。「我是谁」是**身份**，不是路径 ——
    /// 混进 `FsScope` 会让「按路径解析相对路径」和「我是哪个 agent」两件事
    /// 挤在一个类型里，而且它被十几处测试/example 用着。
    ///
    /// ⚠️ `None` = 不知道（测试 / 探针）。这时后台模式**拒绝**而不是
    /// 登记一个 `agent: ""` 的空行 —— 进程表里出现无主的行，UI 和
    /// 「这个 agent 跑了几个任务」的计数全是错的。
    agent: Option<String>,
    /// ⭐ **git 提交签名用的邮箱**（`AgentProfile::git_email`）。
    ///
    /// 来源只有一条：装配层从 `legion.toml` 读出来、经 `LegionScope` 传到这里。
    /// 本文件**不解析任何配置**（没有 agent → 邮箱的映射表、不猜域名）。
    ///
    /// ⚠️ `None` = 没配过 ⇒ 注入回落成 `{agent}@legion.local`（老行为）。
    ///
    /// ## 为什么不像 `agent` 那样直接从 `FsScope` 取
    ///
    /// 同上：`FsScope` 只有 `root`（家目录）——那是路径，不是身份。
    /// 而且邮箱是**外部系统的事实**（Gitea 里那行 `is_activated=1`），
    /// 不是从路径推得出来的东西。
    git_email: Option<String>,
    /// ⭐ **Gitea 登录名**（#848）—— 决定 `git credential` 拿谁的凭据。
    ///
    /// ## 跟 `git_email` 是两件事，别合并
    ///
    /// | | 用途 | 谁消费 |
    /// |---|---|---|
    /// | `git_email` | **提交签名**（`%ae` / `%ce`） | git 本身 |
    /// | `git_username` | **凭据查表**（`git credential fill` 的 username 字段） | credential store |
    ///
    /// 实测（2026-11-26）：`pax` 的邮箱是 `tckm_paxc@…`，登录名是
    /// `tckm.paxc` —— **下划线 vs 点、前缀 vs 全名，两个字符串推不出来**。
    ///
    /// ## ⚠️ `None` = 「这个 agent 没配」 ⇒ **什么都不注入 + result 里警告**
    ///
    /// 不硬拦（煊 11-26 定）：不是每个用户都懂得给 agent 配凭据，把它们本来
    /// 能用的 git 直接弄红等于废掉这个功能。没配 ⇒ `GIT_CONFIG_*` 一条不注，
    /// git 照用户环境本来的样子跑；但 push/pull/clone 时
    /// [`git_credential_warning`] 会在 result 里点名说「你可能借了别人」。
    ///
    /// ⚠️ 这意味着**没配的 agent 仍然会借人** —— #848 的那条病仍在，
    /// 只是从「静默」变成「明说」。可见性交给 result，不交给 exit code。
    git_username: Option<String>,
    /// ⭐ **凭据匹配用的 URL 基**（#848）—— 形如 `http://192.168.0.16:3000`。
    ///
    /// ## 为什么必须有它（不能省成一个 catch-all）
    ///
    /// 试过 `credential.username = X`（不带 host 段），**硬否决**：
    /// 它会把 github 也一起改掉，实测 `git credential fill` 对
    /// `https://github.com` 从「拿到 kaluluosi 的 40 字符 token」变成
    /// `fatal: could not read Password for 'https://<假名>@github.com'`。
    ///
    /// 带 host 段则逐字无影响（github 侧 user / len / sha 全一样）。
    ///
    /// ## ⚠️ 它必须是 **git 改写之后**的地址
    ///
    /// `~/.gitconfig` 里有 `url."http://192.168.0.16:3000/".insteadOf =
    /// "https://tachikoma-homebase.../"`。git **先改写 remote URL，再问凭据**，
    /// 所以段名写改写前的域名**完全不生效、也不报错** —— 实测仍然回落别人。
    ///
    /// ⇒ 这里要配**改写后**那个。`profiles/<agent>/mcp/gitea.toml` 里的
    /// `GITEA_HOST` 是**改写前**的，照抄无效。
    ///
    /// ## ⚠️ 没配则 **整段不注入**（与 `git_username` 同一条规则）
    ///
    /// 没 base 就拼不出段名 —— 这正好符合「不配就不碰」。
    /// 注意：这也意味着 `credential.interactive=false` 不注（它不是
    /// 无条件项），否则就是在用户没委托我们管凭据时改它的交互行为。
    /// 见 [`git_identity_env`]。
    git_remote_base: Option<String>,
}

impl BashTool {
    pub fn new(scope: FsScope) -> Self {
        Self {
            scope,
            agent: None,
            git_email: None,
            git_username: None,
            git_remote_base: None,
        }
    }

    /// 绑上 agent 身份（生产装配走这条）。
    pub fn with_agent(mut self, agent: impl Into<String>) -> Self {
        self.agent = Some(agent.into());
        self
    }

    /// 绑上 git 提交签名用的邮箱（生产装配走这条）。
    ///
    /// ⚠️ 它**不**影响 `GIT_AUTHOR_NAME` —— 名字仍是 agent id。
    /// Gitea 关联只看邮箱，所以名字不必等于 Gitea 账号名。
    pub fn with_git_email(mut self, email: impl Into<String>) -> Self {
        self.git_email = Some(email.into());
        self
    }

    /// 绑上 Gitea 登录名（#848）—— 决定 `git credential` 拿谁的凭据。
    ///
    /// ⚠️ 必须跟 [`Self::with_git_remote_base`] **一起配**才有用：
    /// 只有用户名、没有 host 段，就拼不出 `credential.<base>.username`。
    pub fn with_git_username(mut self, username: impl Into<String>) -> Self {
        self.git_username = Some(username.into());
        self
    }

    /// 绑上凭据匹配用的 URL 基（#848）—— 形如 `http://192.168.0.16:3000`。
    ///
    /// ⚠️ 要**改写之后**的地址，理由见字段文档（`insteadOf` 会在查凭据前
    /// 把 tailscale 域名换成本机 IP）。
    pub fn with_git_remote_base(mut self, base: impl Into<String>) -> Self {
        self.git_remote_base = Some(base.into());
        self
    }
}

// ══════════════════════════════════════════════════════════════
//  `${secret:名字}` 展开（issue #825）
// ══════════════════════════════════════════════════════════════

/// 引用前缀 —— **唯一的事实源**（扫描、报错文案都读它）。
const SECRET_PREFIX: &str = "${secret:";

/// 后台命令的**两个**版本。
///
/// ## 为什么必须是两个、而且必须打包
///
/// `effective` 是真值（`${secret:x}` 已展开），`display` 是原文。
/// 它们一路相邻传下去，而两个都是 `&str` —— 单看调用点
/// `spawn_background(a, b, ...)` 根本看不出谁是谁，**传反了编译器一声不响**。
///
/// 传反的后果都是实打实的：
///
/// | 传反 | 后果 |
/// |---|---|
/// | `effective` 当 display | **明文 token 落进进程表 + 界面**，而且留在 `legion.db` 里 |
/// | `display` 当 effective | shell 收到 `${secret:x}` 字面量 ⇒ `bad substitution` |
///
/// ⇒ 打包成结构体，让字段名替调用点说话。
struct BackgroundCommand<'a> {
    /// ⭐ 真值 —— **只**给 `spawn`。绝不进日志 / 进程表 / 返回信封。
    effective: &'a str,
    /// ⭐ 原文（引用原样）—— 给进程表（`ProcessMeta.command`）、界面、
    /// 以及 agent 事后认领「这条任务是我起的」。
    display: &'a str,
}

/// 展开命令里的 `${secret:名字}` —— **按本 agent 的归属解析**。
///
/// # 它治的是什么（#825）
///
/// MCP 通道里 `env = { TOKEN = "${secret:gitea}" }` 由平台按归属解析，
/// 身份正确是**结构**保证的。而 bash 通道以前什么都不认 ⇒ agent 只能手搓
/// 绝对路径，而候选路径不止一个：
///
/// ```text
/// ~/.legion/secrets/gitea                    ← 公共兜底
/// ~/.legion/profiles/<自己>/secrets/gitea    ← 自己的
/// ```
///
/// 2026-11-21 我在 bash 里读了公共层那份，5 次写操作全记在别人名下，
/// **事后不可追溯**（`get_run` 没有 actor 字段，admin audit 要管理员）。
/// 记性不是防线 —— 11-19 我才亲手比过四个 agent 的 token 哈希。
///
/// # 语义：**比 MCP 更严格**（2026-11-25 煊拍板选 A）
///
/// | 通道 | 私有层 | 公共层 |
/// |---|---|---|
/// | MCP（[`secrets::resolve`]） | 优先 | **兜底** |
/// | bash（本函数） | 优先 | **不兜底，命中即报错** |
///
/// ⚠️ 这两条**不一样** —— 别以为「一个入口」就是语义相同。
/// 为什么 bash 这边更严：MCP 的 `env` 是**写死的配置**，谁配谁负责；
/// 而 bash 的命令行是 agent 当场编的，走的是「我以为这是我的 token」那条路。
/// 2026-11-21 的 5 次误记身份就发生在后者。
///
/// 代价说清楚：公共层那些共用品（现在只剩 `magpie-key`）在 bash 里用不了，
/// agent 想用得在自己私有层放一份。这是刻意的 —— 公共凭据不一定是你的。
///
/// # ⚠️ 跟 #826 的「不改回落语义」**有张力**，说清楚为什么仍然这么做
///
/// #826 写了硬约束：「不许把 warn 直接升级成 error。**现网有部署依赖回落工作**，
/// 改成 error 会当场打断别人的 MCP。」
///
/// 那条约束的**理由**在 bash 通道上不成立：
///
/// | | MCP 通道 | bash 通道 |
/// |---|---|---|
/// | 改动前有人用吗 | 有（10 个 `gitea.toml`） | **没有** —— 这个语法是本 PR 新加的 |
/// | 改严了会打断谁 | 那些依赖回落的部署 | 零人 |
///
/// ⇒ 「私有优先、公共兜底」的 `/etc` 语义没被推翻（MCP 还是那样）；
/// 这里只是**新开的一条路**选了更严的那档：它是新路、零存量依赖，
/// 而它要治的正是「静默拿到别人的凭据」。
///
/// 要改成跟 MCP 一致（兜底 + 只警告），**只改下面 `match` 的第一个分支**
/// （`Ok(r) if !r.is_public()` → `Ok(r)`），其余不动。
///
/// ⚠️ 「不许静默回落」是 #825 的负向判据：只做正向 = 假绿。
/// 原来的 bug 恰恰是「正向永远成功」（公共兜底总在），而负向那条路没人走过。
///
/// # 它**不**做什么
///
/// - 不碰 shell 语法：纯文本替换，`'${secret:x}'` 单引号里也会被替换。
/// - 不做转义：目前写不出字面量 `${secret:x}`（`$$` 在 bash 里是 PID，
///   拿它当转义会撞车）。需要字面量的场合极少，先不加语法。
/// - 不读环境变量 / `.env`：只认 `~/.legion/` 下那两层。
/// - **没有引用时零动作**：一条 `contains` 都不命中的命令原样返回，
///   连 `Roots::detect()` 都不碰 —— 不打断任何现有用法。
fn expand_secret_refs(command: &str, agent: Option<&str>) -> Result<String, Vec<String>> {
    if !command.contains(SECRET_PREFIX) {
        return Ok(command.to_string());
    }
    expand_secret_refs_with(command, agent, &Roots::detect())
}

/// [`expand_secret_refs`] 的**可注入根版本** —— 测试能造一棵假目录树。
///
/// ⚠️ 跟 [`secrets::resolve_with_roots`] 同一个纪律：测试不该读用户真实的
/// `~/.legion`，否则「你机器上有没有这个 secret」会决定单测红不红。
fn expand_secret_refs_with(
    command: &str,
    agent: Option<&str>,
    roots: &Roots,
) -> Result<String, Vec<String>> {
    if !command.contains(SECRET_PREFIX) {
        return Ok(command.to_string());
    }
    // ⚠️ 没有身份 ⇒ **拒绝**，不猜、不退回 `Scope::Root`。
    //    退回根域等于「读公共层冒充自己」—— 正是 #825 要治的病。
    let Some(agent) = agent else {
        return Err(vec![format!(
            "命令里用了 `{SECRET_PREFIX}名字}}`，但这个 bash 不知道是谁在跑\
             （装配时没绑 agent）—— 没身份就没法按归属解析。\
             这是平台侧的问题，不是你的错：告诉用户。"
        )]);
    };
    let scope = Scope::Agent(agent.to_string());
    expand_with(command, |name| {
        match secrets::resolve_with_roots(roots, name, &scope) {
            // ⭐ 私有层命中 —— 这就是「我的」
            Ok(r) if !r.is_public() => Ok(r.value),
            // ⚠️ 命中了公共层 —— **A 语义下不许用**。
            //
            // 这里能给出比 `NotFound` 更有用的话：它告诉 agent
            // 「东西在，但不是你的」，并直接给出该写到哪。
            Ok(_) => Err(format!(
                "只有公共层有（{}），而 bash 通道**不兜底公共层** —— 公共凭据不一定是你的。\
                 要它就用你自己那份：写到 {}",
                roots.secrets().join(name).display(),
                roots.profile(agent).join("secrets").join(name).display()
            )),
            // 两层都没有 ⇒ `NotFound`（「去写一个」）/ `WrongScope`
            // （「别写公共，它在别人房间里」）—— 后者的文案很重要，原样透传。
            Err(e) => Err(e.to_string()),
        }
    })
}

/// 扫描 + 替换。**纯函数** —— 解析器由外面给，这是它能被测的原因。
///
/// # 为什么错误是 `Vec` 而不是第一个就返回
///
/// agent 一次写了三个名字、其中两个不存在 ⇒ 一次告诉它两个。
/// 只报第一个，它得试错三轮才改完，而每轮都是一次工具调用。
///
/// # 为什么未闭合也要报错
///
/// 静默把 `${secret:` 原样交给 shell 的话，bash 会报 `bad substitution` ——
/// 那个报错里**没有**「是 legion 的 secret 语法写错了」这层信息，
/// agent 会去查 shell 方言。**错要报在能解释它的那一层。**
fn expand_with<F>(command: &str, mut resolve: F) -> Result<String, Vec<String>>
where
    F: FnMut(&str) -> Result<String, String>,
{
    let mut out = String::with_capacity(command.len());
    let mut errors: Vec<String> = Vec::new();
    let mut rest = command;

    while let Some(at) = rest.find(SECRET_PREFIX) {
        out.push_str(&rest[..at]);
        let after = &rest[at + SECRET_PREFIX.len()..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match resolve(name) {
                    Ok(value) => out.push_str(&value),
                    Err(reason) => errors.push(format!("`{SECRET_PREFIX}{name}}}`：{reason}")),
                }
                rest = &after[end + 1..];
            }
            None => {
                // 没有 `}` 了 —— 剩下全算进这个没闭合的引用里。
                errors.push(format!(
                    "`{SECRET_PREFIX}{after}` 少了闭合的 `}}` —— 名字后面要有 `}}`"
                ));
                rest = "";
            }
        }
    }
    out.push_str(rest);

    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// 展开失败时的返回信封。
///
/// ⚠️ **一条命令都不跑**。这是判据的一部分：名字写错了就全别动，
/// 否则「错了一半的命令」会带着部分真值执行 —— 那比完全不动更糟。
fn secret_refs_error_envelope(errors: &[String], agent: Option<&str>) -> String {
    let where_to_look = match agent {
        Some(a) => format!("`~/.legion/profiles/{a}/secrets/`"),
        None => "`~/.legion/profiles/<你的 id>/secrets/`".to_string(),
    };
    err_envelope(
        "secret_ref_failed",
        &format!(
            "命令里的 secret 引用解析不了（{} 处）：\n{}",
            errors.len(),
            errors
                .iter()
                .map(|e| format!("  · {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        &format!(
            "写法是 `{SECRET_PREFIX}名字}}`，按你自己的归属解析（私有优先、公共兜底）。\
             查你有哪些：`ls {where_to_look}`（**只列文件名，别 cat**）。\
             两层都没有就报这个 —— 它**不会**静默回落到别人的那份。"
        ),
    )
}

/// git 提交签名要注入的四个环境变量（issue #518）。
///
/// ⚠️ **本注释里的输出对照块全都标了 `text`：不参与编译，也没有任何测试在守它们。**
/// 它们是手核的（每条真跑过一遍才写进来），但**改了下面这段逻辑不会变红**——
/// 那 6 块曾经是 doctest，CI 会编它们；改成 text 之后 CI 一眼都不看。
/// 动了 git 身份 / 凭据作用域这块，请回来把这 6 块重跑一遍。
/// 另：`cargo test -p legion-ides --doc` 现在的输出是 `0 passed; 2 ignored`——
/// **零执行**。它绿不构成任何证据。
///
/// # 它解决什么
///
/// 这台机器上 `git config` 三级（system / global / local）**全空**，
/// 于是 git 回落到 GECOS ⇒ **任何 agent 提交，`git log` 都记成「邓煊」**。
/// 5 个 agent 一起干活之后，「哪个 commit 是谁写的」这个唯一客观依据就没了。
///
/// # ⚠️ 四个都必须设
///
/// 只设 `GIT_AUTHOR_*` 的话，`%an` 对了但 `%cn` 还是邓煊。
///（2026-11-15 实测：干净环境下只设 AUTHOR，`git log --format='%cn'` 出的是「邓煊」。）
///
/// # 为什么是 `@legion.local`
///
/// 煊 2026-11-14 定的：邮箱中心做好之后每个 agent 会有个 `legion.local` 本地邮箱，
/// **自动映射**。所以现在就写这个地址 —— 而不是先编一个再回头改代码。
///
/// ⚠️ **但这个地址现在收不到信**（本地邮箱中心还没做）。
/// 它不是「即将可用」，是「地址先占着」—— 别据此认为能给 agent 发邮件。
/// 唯一能用的场景：`git log` 里看得出这是谁。
///
/// # ⚠️ 为什么用 `cmd.env()` 而不是拼在命令前面
///
/// 拼前缀（`GIT_AUTHOR_NAME=x git commit`）是 **shell 方言相关**的：
/// POSIX 能这么写，pwsh 要写 `$env:GIT_AUTHOR_NAME='x'`，cmd 又是另一种。
/// 而 legion 有三种 shell 家族（让 `effective_shell()` 探测）。
///
/// `.env()` 设的是**进程环境块** —— 子进程直接继承，**跟 shell 方言无关**。
/// 一种写法盖住三个家族。
///
/// # ⚠️ 无条件注入，但**不锁死**
///
/// 用 `cmd.env()`（覆盖），不是「没设才注入」—— 有意识的取舍：
/// legion spawn 的这个 shell 是**给 agent 用的**，agent 的提交就该记成 agent。
///
/// 谁要临时用别的身份，命令里显式写就行 —— git 的优先级是
/// 「命令行 env > 环境变量 > config > GECOS」，实测仍然能盖掉。
///
/// # ⭐ `git_email`：为什么名字和邮箱是两个参数
///
/// `agent` 是 **profile 目录名**（= 房间名 = 领域 id），它决定 `GIT_AUTHOR_NAME`。
/// `git_email` 是 **Gitea 上验证过的那个地址**，它决定 `*_EMAIL`。
///
/// 这两件事**不是同一个字符串**（`pax` ↔ `tckm_paxc@tachikoma-homebase...`）。
/// 合成一个参数就必须在函数里查表，而查表需要 IO —— 那会把这个纯函数变成
/// 要读配置的脏函数，也就没法单测了。
///
/// ⚠️ `None` = **这个 agent 没配过** ⇒ 回落老的 `{agent}@legion.local`。
///
/// 🧨 **2026-11-26 复测推翻了这里原先的说法**（原话：「那个地址在 Gitea 上
/// 没有账号认领，新提交会显示未关联」）—— **错的**。实测：
/// `pax@legion.local` 在账号上 `verified=true`，带这个邮箱的提交（如 `842d14d`）
/// 在服务器上**归属到 paxc**。xiaoyue / ade / adai / rush 的 `@legion.local`
/// 同样都关联得上。
///
/// ⇒ 回落**不丢身份**，只是「身份是猜的而不是配的」。真正未关联的只有
/// 测试里的 `test-agent` 那类假名字 —— 那也无害。
///
/// ⚠️ 也记一笔机制：Gitea 的提交归属是**请求时按当前邮箱表解析**的，
/// 不是提交时固化的 ⇒ 给账号补一个邮箱，历史提交会**追溯性**地认领上。
/// 所以「未关联」是当下的快照，不是提交的属性；写进代码的实测结论要标日期。
///
/// ---
///
/// 🧨🧨 **另一条被实测推翻的说法（2026-11-26 晚）**：
///
/// 曾写过「worktree 共享那份 `.git/config` ⇒ 任何 agent 不覆盖身份就签成
/// 它里面那个老 `[user]`」。**机制说反了 —— 恰恰相反：**
///
/// | 路径 | author 从哪来 |
/// |---|---|
/// | 走 `bash` 工具（本函数的 op 无条件注入四个变量） | **注入值** —— 仓级 config 一句都不说 |
/// | 绕过 legion 的 git 进程（用户自己敲 / 别的脚本） | 仓级 config |
///
/// env **永远压过** config，而本函数是**无条件**注入的（见下面 `out` 的初始四项，
/// `git_email = None` 也回落 `{agent}@legion.local`）。所以仓级 config 对
/// **agent 自己提交**零影响，它只对「不经过 legion 的那条路」说话。
///
/// ⇒ 那个老 `[user]` 真正的坑在**发版路径**：`.ides/release/SKILL.md` 的
/// `cargo release X.Y.Z -x --no-tag --no-push` 若在**无注入的 shell** 里跑，
/// 它就去读仓级 config。
///
/// ## 范围（⚠️ 别写大 —— 写大了整条结论都会被拖掉）
///
/// 全仓 8 个 tag，**坏的只有连续三个**，起点 `v0.5.1`（11-23 13:39）：
///
/// | tag | commit 的 author | Gitea 归属 |
/// |---|---|---|
/// | v0.1.0 / v0.2.0 | `dengxuan` | ✅ |
/// | v0.3.0 / v0.4.0 | `tckm.xiaoyue` | ✅ |
/// | v0.5.0 | `dengxuan` | ✅ |
/// | v0.5.1 / v0.5.2 / v0.5.3 | `tckm.rush <tckm.rush@noreply.localhost>` | ❌ `author = null` |
///
/// **不是「每发一次版多一个」** —— 前五个都好。谁照着一个更大的范围去查，
/// 会先发现前面几个是干净的，然后把整条结论一起丢掉。
///
/// ⚠️ 顺带：这张表也再次坐实「`@legion.local` / 非 tailnet 地址**不是**未关联的原因」——
/// `v0.4.0` 的 author 是 `xiaoyue@tachikoma-homebase.local`，照样归属到 xiaoyue。
/// 全仓唯一未关联的形状是 `@noreply.localhost` 这一种。
///
/// ## 每个坏 tag 其实是**两个**身份
///
/// 注释 tag 的 tag object 自己还带一份 `tagger`，`git for-each-ref` 打出来：
///
/// ```text
/// v0.5.1/2/3     tagger = tckm.rush <tckm.rush@noreply.localhost>
/// v0.3.0         tagger = tckm.xiaoyue <tckm_xiaoyue@…tailb3b369.ts.net>
/// v0.1.0/0.2.0   tagger = tckm.dai <tckm.dai@tachikoma-homebase.local>
/// v0.4.0/0.5.0   objecttype=commit，**没有 tagger**（lightweight）
/// ```
///
/// ⚠️ 这是**摘录不是全集** —— 没列出来的 tag 一律 `git for-each-ref` 现查。
/// `v0.1.0/0.2.0` 就是被漏过的一行：它们是注释 tag、有 tagger，只是当时没写进来。
/// **「不适用」和「有值但没列」在读的人眼里是同一种形状** —— 下面那节专门讲这个
/// 三义性，这次出现在这张表自己身上。
///
/// ⇒ 「把 commit author 改成 dengxuan」只修一半，tag object 里的 tagger 还是
/// `tckm.rush`。真要清干净得重打 tag = 改历史。
/// **已决定不重打**（2026-11-26，拍板口径转述自 leevirs）—— 这不是待办。
/// 谁哪天顺手把 tag 重写了，历史一改更难收。
///
/// ## 🧨 一个判据坑：空值不是「坏」，也不是「好」，是**这一格不适用**
///
/// `v0.4.0` / `v0.5.0` 是 lightweight tag，**没有 tagger**。谁写扫描脚本：
///
/// - 「tagger 必须是已知用户」→ 这两版**假红**（拿到的字段根本不存在）
/// - 「tagger 是 tckm.rush 就坏」→ 这两版**假绿**（那一格被跳过）
///
/// 别让下一个人把「不适用」和「两种结果」映成同一个形状。
///
/// ⚠️ **别「优化」成只注一半**（比如只注 EMAIL 不注 NAME）：实测
/// `git var GIT_AUTHOR_IDENT` 会得到 `tckm.rush <tckm_paxc@…>` —— 名字来自
/// config、邮箱来自 env，**拼出一个两边都不认的混合身份**。四个要么全注，
/// 要么不注。
///
/// ### ⚠️ 想复现上面这个对照实验的话：**控组默认是脏的**
///
/// 在 legion 的 `bash` 里，「不注入」那个臂**不存在** —— 本函数已经把四个变量
/// 无条件写进子进程了。不先 scrub 就去读 `git var GIT_AUTHOR_IDENT`，
/// 得到的是注入值，不是 config 的值。
///
/// 实测（不 scrub，环境里原本就带着）——是我刚在 `legion` 仓里量的：
///
/// ```text
/// Get-ChildItem Env:GIT_*          →  GIT_AUTHOR_NAME=pax  GIT_AUTHOR_EMAIL=pax@legion.local
///                                     GIT_COMMITTER_NAME=pax  GIT_COMMITTER_EMAIL=pax@legion.local
/// git var GIT_AUTHOR_IDENT         →  pax <pax@legion.local>
/// git var GIT_COMMITTER_IDENT      →  pax <pax@legion.local>      ← 注入的，不是控组
///
/// 只拔掉 AUTHOR 两个：
/// git var GIT_AUTHOR_IDENT         →  tckm.rush <tckm.rush@noreply.localhost>   ← config 说话
/// git var GIT_COMMITTER_IDENT      →  pax <pax@legion.local>               ← 仍是被盖过的
/// ```
///
/// 第二段最阴的一点：只拔 AUTHOR 那两个之后，**一个进程里同时存在两个身份** ——
/// author 读 config、committer 读 env。拿它算「控组」或者拿来提交，签出来的东西
/// 两个 owner 都不认。
///
/// ⇒ 同一种病：**控组没被验，结论就是绿的**。谁做这个对照，先把四个变量
/// `Remove-Item` 掉，再拿 `git var` 打一遍当「控组自检」。
///
/// ## 怎么复跑上面那张表（以及复跑本身会静默出错的三种形态）
///
/// 所有「Gitea 归属」结论都来自 API：
/// `GET /api/v1/repos/{owner}/{repo}/git/commits/{sha}`，看 `author` 是不是 `null`。
///
/// ⚠️ 但这三种写法都会**给你一个看起来正常的错误答案**（实测 pwsh 7，2026-11-26）：
///
/// **① 失败不清变量** —— `$c = Invoke-RestMethod …` 抛异常时赋值不发生，`$c` 保留
/// **上一轮**的值。循环里这一条最毒：这一行拿到的是上一行的 author。而且它不报错。
///
/// **② 别把 cmdlet 写在 `@()` 里面** —— `Invoke-RestMethod` 拿到 JSON 数组时当成
/// **单个**对象吐出、不走管道枚举，于是：
///
/// ```text
/// $d  = Invoke-RestMethod …          → Count 5   Object[]
/// @(Invoke-RestMethod …)             → Count 1   Object[]    ← [0] 是整包
/// $d = Invoke-RestMethod … ; @($d)   → Count 5               ← ✅ 安全写法
/// ```
///
/// `Count = 1` 不报错、不抛异常、`foreach` 只迭代一次 —— 它给出了一个数，
/// 只是不是被测物的数。（同族的 `@($json | ConvertFrom-Json)` 反而没事：
/// 走管道会被枚举。所以问题不在 `@()`，在**把 cmdlet 放进去**。）
///
/// **③ 死的错误分支** —— 最阴的一种。`$_` 在 `catch` 里是 `ErrorRecord`，
/// **它没有 `StatusCode` 属性**（实测 `PSObject.Properties` 里就没有这一项），
/// 状态码在 `$_.Exception.Response.StatusCode`：
///
/// ```text
/// catch { $err = $_.StatusCode }                        ← 永远 $null，里面那一支永不触发
/// catch { $err = $_.Exception.Response.StatusCode }     ← NotFound / UnprocessableEntity
/// ```
///
/// 后果：`$c` 保持 `$null`，`$c.commit.author` 输出空串 —— 「查不到」被渲染成
/// 「查到了、值为空」，而 `null` 在归属判据里**恰好是个有含义的值**。
/// 前两种会递给你**别人**的数，这一种连数都不给，直接安静地伪装成「未关联」。
///
/// ⇒ 别拿「`author` 是 null」当唯一判据，加一道状态码自检。干净写法：
///
/// ```text
/// $r = Invoke-WebRequest -SkipHttpErrorCheck …/git/commits/$sha -Headers $h
/// if ($r.StatusCode -ne 200) { continue }    # 404 与「未关联」必须走不同分支
/// ```
///
/// **④ URL 里多一个空格 —— 这一条是我自己踩的，而且踩完还归因错了**
///
/// 实测（Gitea 1.2x，2026-11-26）逐臂隔离：
///
/// ```text
/// sha 格式错：zzz / 7 位 / 非 hex 40 位 / 空      → 404
/// sha 格式对但不存在：40 位全 f                   → 404
/// sha + 空格 + 任意内容（含 "-x"）                → 422 UnprocessableEntity
/// ```
///
/// 我当时拼的 URL 结尾多了一个 ` -x`（不知从哪条命令复制残留的），拿到 422，
/// 然后把它归因成「sha 格式不对」。**完全反了 —— 格式错是 404，422 是
/// 「这个 ref 名字非法」（空格是非法 ref 字符）。** leevirs 说他复现不出 422，
/// 因为他测的是真格式错；我们测的不是同一个东西。
///
/// ⇒ 一条比前面三条都狠的教训：**探针自己带杂质时，你看到的现象会被你
/// 归因给被测对象。** 状态码是 422 不等于「参数错」，也可能是 URL 本身坏了。
/// 拿到 422 先打印一次完整 URL，别急着解释参数。
///
/// （同类："hex + 空格 + 内容" 给 422，"hex + `?` / `#` / `+`" 给 404 ——
/// 因为后三者会被 URL 解析器吃掉/转义成查询串，路径里根本没多出东西。）
///
/// 顺手一条范围统计的坑：`git log --all --exclude=refs/stash` **不等于**排除 stash ——
/// `--exclude` 只对**它后面**的 `--all` / `--glob` 生效，位置写反了它一声不响地
/// 什么都不排除。实测：`--all --exclude=…` 命中 3 个 stash 提交，
/// `--exclude=… --all` 命中 0 个。差出来的那几个数就是从这里来的。
fn git_identity_env(
    agent: &str,
    git_email: Option<&str>,
    git_username: Option<&str>,
    git_remote_base: Option<&str>,
    inherited: usize,
) -> Vec<(String, String)> {
    // ⚠️ `agent` 来自 profile 目录名（字母数字 / `-` / `_` / `.`），
    //    拼进 email 不会出非法字符。不在这里做校验/转义 ——
    //    那等于造第二套身份规则，真出问题应该在装配层拦。
    let email = match git_email {
        Some(e) => e.to_string(),
        None => format!("{agent}@legion.local"),
    };
    let mut out: Vec<(String, String)> = vec![
        ("GIT_AUTHOR_NAME".to_string(), agent.to_string()),
        ("GIT_AUTHOR_EMAIL".to_string(), email.clone()),
        ("GIT_COMMITTER_NAME".to_string(), agent.to_string()),
        ("GIT_COMMITTER_EMAIL".to_string(), email),
    ];

    // ── ⭐⭐ 凭据（#848）───────────────────────────────────
    //
    // ## 铁律：**不配就不碰**
    //
    // 这条线的第一原则不是「拿到谁的凭据」，是**别妨碍 agent 干活**。
    // 两类用户必须完全无感：
    //   ① 机器上没有 git、用户也不用 git；
    //   ② 有 git，但用户不知道要给 agent 配凭据 —— 现实里是大多数。
    //
    // ⇒ 只要 `git_username` + `git_remote_base` **没配齐**，就一条
    //   `GIT_CONFIG_*` 都不注。bash 照跑，git 照用户环境本来的样子走。
    //   代价：仍然可能借到共享 store 里别人的凭据 —— 那由
    //   [`git_credential_warning`] 在 **result 里**点出来，**不硬拦**。
    //
    // ## ⚠️ 这里推翻过一个版本（2026-11-26，煊否掉）
    //
    // 早先的写法是「username 没配 ⇒ 注一个库里必然不存在的假名，
    // 让 push 当场红」。理由听起来很硬（「可见的失败好过静默借人」）。
    // 但它错了，错两层：
    //
    // · **产品层**：不是每个用户都懂得给 agent 配凭证。硬拦截等于把这个
    //   功能对大多数机器直接废掉 —— 而他们本来用得好好的。
    // · **诊断层**：它产生的红**没有读者**。agent 拿到的是
    //   `fatal: Cannot prompt because user interactivity has been disabled`，
    //   看不懂，只会当网络问题重试。红出现在没人看得懂的地方 =
    //   跟绿色没区别。
    //
    // ⇒ 可见性交给 **result 里的 warning**，不交给 exit code。
    let mut cfg: Vec<(String, String)> = Vec::new();
    if let (Some(base), Some(user)) = (git_remote_base, git_username) {
        // ⚠️ 必须是 **host 段**（`credential.<url>.username`），不能是
        //    catch-all（`credential.username`）—— 后者会把 github 一起改掉。
        //    实测：catch-all 使 `https://github.com` 从「拿到 kaluluosi 的
        //    40 字符 token」变成 `fatal: could not read Password for
        //    'https://<名字>@github.com'`。host 段则逐字无影响。
        cfg.push((format!("credential.{base}.username"), user.to_string()));

        // ⭐ 关交互**只在确实接管了凭据时**才注（两个字段都齐）。
        //
        // 它的作用**不是**「实现失败」—— 实测挡不住借人，store 里有别人
        // 那条记录时会直接应答、根本不进 prompt。它唯一的作用是
        // **失败时不要弹窗**：配错的 agent 一 push，GCM 会在用户屏幕上
        // 跳一个要密码的窗口（实测遇到过，那就是一次事故）。
        //
        // ⚠️ 半配状态**不注**：那时候我们什么都没接管，凭什么改用户的
        //    交互行为。宁可它按用户本来的配置弹窗，也不替用户做决定。
        cfg.push(("credential.interactive".to_string(), "false".to_string()));
    }

    // 什么都没配 ⇒ 一个 `GIT_CONFIG_*` 都不注（连 `COUNT` 都不注）。
    // ⚠️ 别改成「注一个空的 COUNT」—— 那会把父进程可能带着的那组
    //    `GIT_CONFIG_*` 整组摸掉（`COUNT` 是整组总数，见下）。
    if cfg.is_empty() {
        return out;
    }

    // ⚠️ `COUNT` 必须跟 `KEY_n`/`VALUE_n` **一起**注。
    //    丢了 COUNT 整串被当垃圾忽略，静默回落别人（这个口子实测复现过）。
    //
    // ⚠️⚠️ **`COUNT` 是「整组的总数」，不是「我要追加几条」**（2026-11-26 实测）：
    //
    // | 父进程 | 我写的 COUNT | 父进程那几条的下场 |
    // |---|---|---|
    // | 3 条 | 2 | **整组被替掉**，`other.setting` 直接消失 |
    // | 1 条 | 5（只给 1 对） | `fatal: unable to parse command-line config` |
    //
    // ⇒ 直接写 `cfg.len()` 会**把父进程的配置全部抹掉** —— 不只是凭据，
    //   `safe.directory` / `core.autocrlf` 这种也会一并消失，而且不报错。
    //
    // ⇒ 所以从 `inherited` 那个下标开始追加，COUNT 写总数。
    let total = inherited + cfg.len();
    out.push(("GIT_CONFIG_COUNT".to_string(), total.to_string()));
    for (i, (k, v)) in cfg.into_iter().enumerate() {
        out.push((format!("GIT_CONFIG_KEY_{}", inherited + i), k));
        out.push((format!("GIT_CONFIG_VALUE_{}", inherited + i), v));
    }
    out
}

/// 父进程已经注了几条 `GIT_CONFIG_*`（= 我的追加起点）。
///
/// ## ⚠️ 子进程会挂继父进程的环境块
///
/// legion 自己就可能被另一个 agent / 用户 shell 起，那层可能带着一组
/// `GIT_CONFIG_*`（比如 `safe.directory`、`core.autocrlf`）。
/// 直接写 `COUNT = 自己条数` 会把那组**整组摸掉**，实测不报错。
///
/// 当前仓里只有本文件一处注入（`git grep GIT_CONFIG_COUNT`），所以返回 0 是常态；
/// 但这一层不应该是「今天恰好没人用」。
fn inherited_git_config_count() -> usize {
    std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// `None` 路径要按名字一个个清掉的那些键。
///
/// ⭐ 不只是那 4 个签名变量，还要清 `GIT_CONFIG_*`（#848）：
/// 父进程（比如 legion 自己就是被另一个 agent 起的）可能带着
/// 一套注入过的 `credential.<host>.username`，不清就是**継承来的冒充**。
const GIT_IDENTITY_KEYS: [&str; 9] = [
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_KEY_0",
    "GIT_CONFIG_VALUE_0",
    "GIT_CONFIG_KEY_1",
    "GIT_CONFIG_VALUE_1",
];

/// ⭐ **往子进程环境块里做的一个动作**。
///
/// 抽出这个枚举（而不是直接写 `cmd.env()`）的理由：
/// 两个 spawn 点用的 `Command` 类型不同（`std` 的 / `tokio` 的），
/// 但**决定做什么**是同一件事。分开之后那个决定是纯函数，能直接测。
#[derive(Debug, PartialEq, Eq, Clone)]
enum EnvOp {
    // ⚠️ 键名是 `String` 而不是 `&'static str` —— #848 之后键名是
    //    **拼出来的**（`credential.<base>.username` / `GIT_CONFIG_KEY_0`），
    //    不再是一组编译期常量。
    Set(String, String),
    Remove(&'static str),
}

/// ⭐⭐ **决定给子进程的 git 身份环境块做什么** —— 纯函数，不碰任何 `Command`。
///
/// # 两个分支
///
/// | `agent` | 动作 |
/// |---|---|
/// | `Some(id)` | 设那 4 个变量为 `id` / `id@legion.local` |
/// | **`None`** | **把那 4 个变量清掉**（`Remove`） |
///
/// # ⚠️⚠️ 为什么 `None` 必须**清掉**，而不是「什么都不做」
///
/// 原来就是「什么都不做」，而那是错的 —— 2026-11-16 抓到的：
///
/// **子进程会继承父进程的环境块。** legion 自己跑在一个带着
/// `GIT_AUTHOR_NAME` 的进程里时（比如它自己就是被另一个 agent 起的），
/// 或者用户在 shell 里 `export` 过 —— 那些值会直接被 git 读到。
///
/// 后果有两层：
///
/// 1. **测试在本地必然红**（`bash_without_agent_identity_does_not_inject`）：
///    它断言「输出里不能有 `@legion.local`」，而继承来的值正好就是。
///    而且**不能靠 `env -u` 绕** —— 那等于要求每个人记住带一长串前缀跑测试，
///    「加一个会忘的手动步骤」正是我们要避免的东西。
/// 2. **语义上就不对**：「不知道是谁」时让环境里一个不知道哪来的值
///    静默生效，那**也是冒充** —— 只是冒充的不是我们编的。
///
/// ⇒ 不知道是谁就不编，**也不让环境里的脏值冒充**。清掉之后 git 会自己回落
/// （config / GECOS）或直接报错，两种都是诚实的结果。
///
/// ⚠️ 影响面很小：生产里每个 `BashTool` 都带着 agent；`None` 只出现在
///    测试 / 探针路径。
///
/// ⚠️ `git_email` 只在 `agent` 是 `Some` 时有意义 —— `None` 分支把四个变量
///    全清掉，那时候邮箱是什么都无所谓。
fn git_identity_ops(
    agent: Option<&str>,
    git_email: Option<&str>,
    git_username: Option<&str>,
    git_remote_base: Option<&str>,
    inherited: usize,
) -> Vec<EnvOp> {
    match agent {
        Some(agent) => git_identity_env(agent, git_email, git_username, git_remote_base, inherited)
            .into_iter()
            .map(|(k, v)| EnvOp::Set(k, v))
            .collect(),
        // ⚠️ `None` 路径只需要删 `COUNT`：实测 `COUNT` 不在时，残留的
        //    `KEY_n` 整组被忽略（不生效）。所以不用枚举到 100。
        None => GIT_IDENTITY_KEYS
            .iter()
            .copied()
            .map(EnvOp::Remove)
            .collect(),
    }
}

/// 本 agent 的 git 凭据**没配齐**时，往 result 里塞的一句人话。
///
/// # 为什么是 warning，不是让 push 失败
///
/// 煊 11-26 定的口径：**硬拦截不行**。不是每个用户都懂得给 agent 配凭据，
/// 把他们本来能用的 git 直接弄红，等于把这个功能对大多数机器废掉。
///
/// 但「不拦」不等于「不说」：不配就必然可能借到共享 store 里别人的
/// 凭据（#848 的病根），agent 有权利知道自己正在以别人的身份 push。
/// ⇒ **能跑，但跑得明白**。
///
/// # 什么时候不喷
///
/// ⚠️ `command` 看起来不碰 git 远程 ⇒ **一个字都不加**。
/// 这条是「不妨碍 bash」的落地点：跑 `ls` / `cargo build` / `npm test`
/// 的 agent 不应该每轮都顶着一条跟它无关的黄色警告（看多了就是背景噪音，
/// 等于没警告）。只在**真的要 push / pull / clone** 的时候才提醒。
///
/// ⚠️ 两个字段齐了 ⇒ 也不喷（已经配了，警告没意义）。
fn git_credential_warning(
    agent: Option<&str>,
    git_username: Option<&str>,
    git_remote_base: Option<&str>,
    command: &str,
) -> Option<String> {
    let agent = agent?;
    // 配齐了就没什么可提醒的
    if git_username.is_some() && git_remote_base.is_some() {
        return None;
    }
    if !looks_like_git_remote_command(command) {
        return None;
    }
    // 缺哪个说哪个 —— 笼统一句「没配」会让 agent 没法转述给用户去配
    let missing = match (git_username, git_remote_base) {
        (None, None) => "git_username / git_remote_base 都没配",
        (None, Some(_)) => "缺 git_username",
        (Some(_), None) => "缺 git_remote_base",
        (Some(_), Some(_)) => unreachable!(),
    };
    Some(format!(
        "⚠️ 本 agent（{agent}）的 git 凭据{missing}。这条命令可能借用了本机共享的默认凭据 \
         —— 也就是说，**提交/推送可能以别人的身份完成**，而本地一点异样都看不出来。\
         不拦你，命令照跑；但请把这一句转告用户：给这个 agent 配好 git_username 和 \
         git_remote_base（前者是凭据库里的用户名，不是 Gitea 登录名）。"
    ))
}

/// 这条命令看起来会碰 git 的**远程**吗？
///
/// ## 判据：子命令位置，不是「随便哪个 token」
///
/// 想判准只能真解析 shell（引号、变量、函数、别名、`xargs git`……），
/// 所以这里**不**追求准。但有一种粗必须避开：
/// 拿任意一个 token 去撞名单 —— 那么 `git commit -m "fix remote handling"`
/// 也会报，因为提交信息里有个 `remote`。而那行警告对 agent 是「你可能在用别人的
/// 凭据」，报在一个 commit 上就是纯噪音 —— **一个为了「不妨碍」而存在的功能，
/// 死在噪音上就失去意义了**。
///
/// ⇒ 只看 `git` 后面那个**子命令**（跳过开头的 option 及其值）。
/// 认不得的形态（`xargs git push`、变量拼出来的）就认不得 —— 漏报可接受，
/// 静默借人由「配齐了就没事」兜底；而误报会让真警告失去可信度。
fn looks_like_git_remote_command(command: &str) -> bool {
    // 不含 git 字样的（绝大多数）直接早退 —— 不给下面几个循环白跑
    if !command.contains("git") {
        return false;
    }
    const REMOTE_SUBCOMMANDS: [&str; 6] = ["push", "pull", "fetch", "clone", "ls-remote", "remote"];
    // 这些全局 option 会**吃一个值**，得连着跳过两个 token，
    // 否则 `git -C /path push` 会被当成子命令 `/path`。
    const OPTIONS_WITH_VALUE: [&str; 5] = ["-C", "-c", "--git-dir", "--work-tree", "--namespace"];

    let tokens: Vec<&str> = command.split_whitespace().collect();
    for i in 0..tokens.len() {
        // 认 `git` / `git.exe` / `C:/...\git.exe`（Windows 上真有人写全路径）
        let t = tokens[i].trim_matches('"').trim_matches('\'');
        let is_git = t == "git"
            || t == "git.exe"
            || t.ends_with("/git")
            || t.ends_with("/git.exe")
            || t.ends_with("\\git.exe");
        if !is_git {
            continue;
        }
        // 往右走：跳过 option，第一个非 option 的 token 就是子命令
        let mut j = i + 1;
        while j < tokens.len() {
            let tok = tokens[j].trim_matches('"').trim_matches('\'');
            if OPTIONS_WITH_VALUE.contains(&tok) {
                j += 2; // 跳 option + 它的值
                continue;
            }
            if tok.starts_with('-') {
                j += 1;
                continue;
            }
            // 到子命令了
            return REMOTE_SUBCOMMANDS.contains(&tok);
        }
    }
    false
}

/// 把 warning 挂到 result 信封上。
///
/// `None` ⇒ **不添字段**（不是添一个空数组）。
/// 理由：老 agent / 老测试都会读到这个 JSON，凭空多一个 `warnings: []`
/// 是没必要的形状变化；没话说的时候就当没这个字段。
fn attach_warnings(mut envelope: serde_json::Value, warnings: &[String]) -> serde_json::Value {
    if !warnings.is_empty() {
        envelope["warnings"] = serde_json::json!(warnings);
    }
    envelope
}
///
/// 这个文件里有**两个**往 shell 里 spawn 的地方（后台 `std::process::Command`
/// / 前台 `tokio::process::Command`），两个都调了。
///
/// ⚠️ **漏一个不会报错** —— 那个形态的提交静默还是「邓煊」。
/// 所以测试对两种形态各有一条注入断言（`bash_foreground_injects_git_identity`
/// / `bash_background_injects_git_identity`），漏一处就有一半红。
///
/// 决定做什么归 [`git_identity_ops`]（纯函数，有单测）；这里只负责「执行」。
///
/// ⚠️ **只有一个闭包参数**（不是「一个设、一个删」两个）：
/// 两个闭包会同时可变借用 `cmd` —— 直接 E0499。
/// 而两个 spawn 点的 `Command` 类型本来就不同，能共用的只有「做哪个动作」。
fn apply_git_identity<F>(
    agent: Option<&str>,
    git_email: Option<&str>,
    git_username: Option<&str>,
    git_remote_base: Option<&str>,
    mut apply: F,
) where
    F: FnMut(EnvOp),
{
    // 只在这里读一次父进程的计数 —— 纯函数保持无 env 依赖，好测。
    let inherited = inherited_git_config_count();
    for op in git_identity_ops(agent, git_email, git_username, git_remote_base, inherited) {
        apply(op);
    }
}

/// 给 **tokio** 子进程建「整棵进程树」回收护栏。
///
/// ## 2026-11-05（#200）：语义搬到 `legion_core::spawn`
/// ## 2026-11-08（#70）：**从「只给 pid」改成「必须给 child」**
///
/// 旧签名是 `kill_process_group(pid: Option<u32>)`，只有 pid。那在 unix 上够用
/// （pid = pgid），但 **Windows 上建不出 Job**（Job 要进程句柄，pid ≠ HANDLE）
/// ⇒ Windows 侧整条 bash 工具都没有孤儿回收。
///
/// ⇒ 改成在 **spawn 之后立刻**建护栏，再交给调用方持有。
///
/// ⚠️ 为什么要单独一个函数而不用 `ProcessGroup::attach`：
/// `attach` 接的是 `std::process::Child`，而这里是 `tokio::process::Child`。
/// **`legion-core` 故意不知道 tokio 的存在**（契约纯同步），所以这层转换
/// 只能放在适配层 —— 也就是这儿。
///
/// ⚠️ **这个函数不 wait** —— 回收（`wait`）是调用方的事。
fn process_group_for(child: &tokio::process::Child) -> legion_core::spawn::ProcessGroup {
    #[cfg(unix)]
    {
        match child.id() {
            Some(pid) => legion_core::spawn::ProcessGroup::from_child_id(pid),
            None => legion_core::spawn::ProcessGroup::none(),
        }
    }
    #[cfg(windows)]
    {
        // ⚠️ 不用 `use AsRawHandle`：tokio 的 `Child::raw_handle()` 是**固有方法**
        //    （不是 trait 方法），引了反而 unused。
        // `raw_handle()` 在子进程已被回收后返回 `None`（跟 `id()` 同款时序）。
        match child.raw_handle() {
            Some(h) => legion_core::spawn::ProcessGroup::attach_handle(h as isize),
            None => legion_core::spawn::ProcessGroup::none(),
        }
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

/// ⭐ **排空一个管道**，把内容塞进进程表的输出缓冲（issue #495 阶段 ③）。
///
/// ## 参数
///
/// - `pipe`：`child.stdout` / `child.stderr`（`Option` 是因为 `take()` 出来的）
/// - `id`：哪个进程的
/// - `label`：`stdout` / `stderr`（**只用于线程名**，不参与逻辑）
///
/// ## ⚠️ 为什么 stderr 也塞同一个缓冲
///
/// 阶段 ③ 先不区分通道 —— agent 关心的是「它说了什么、错在哪」，
/// 分开反而要两套游标（`pending` × 2）。真需要区分时再加一个字段，不是现在。
///
/// ## ⚠️ 线程什么时候退出
///
/// 1. `read` 返回 0（EOF）⇒ 进程退了、写端全关
/// 2. `read` 报错 ⇒ 管道坏了（进程被杀时常见，**正常**）
/// 3. `push_output` 返回 `false` ⇒ **表里没这个 id 了**（被 `reap` 清掉，或宿主退出 `close_all`）
///
/// 第 3 条是刻意加的：**表说不要了，就别再给它攒东西**（继续读就是白烧
/// CPU，而且永远塞不进去）。
///
/// ⚠️ **`process_stop` 不在这条路上**（阶段 ④ 改的）：停掉之后**行还在**
/// （状态 `Killed`）—— 因为 agent 往往停完还想读最后一段输出。
/// 所以停一个后台任务靠的是第 1 条（SIGKILL ⇒ 管道 EOF），不是第 3 条。
///
/// （旧注释这里写的是「`process_stop` 之后表里就没那行了」—— 在阶段 ④ 之前
/// 是对的；改完语义没回头改这句，它就成了错误依据。）
fn daemon_drain(
    pipe: Option<impl std::io::Read + Send + 'static>,
    id: legion_core::processes::ProcessId,
    label: &'static str,
) {
    // ⚠️ `pipe` 是 `None`（调用方没接这个通道）⇒ **根本没线程**，
    //    所以 `expect_drains` 那边也不该数它（调用方用 `is_some()` 算的）。
    //    ⇒ 这里直接返回，不报 finished。
    let Some(mut pipe) = pipe else {
        return;
    };

    std::thread::Builder::new()
        .name(format!("bg-drain-{label}-{}", id.as_str()))
        .spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match pipe.read(&mut buf) {
                    // EOF：进程退了，写端全关
                    Ok(0) => break,
                    Ok(n) => {
                        if !legion_core::processes::push_output(&id, &buf[..n]) {
                            // 表里没这个 id 了 —— 被 stop 掉了，别白读
                            break;
                        }
                    }
                    // ⚠️ 被杀进程时 `read` 报错是**正常**的（EINTR / EPIPE），
                    //    不是要上报的故障。
                    Err(_) => break,
                }
            }
            // ⚠️⚠️ **每条退出路径都要报**（EOF / 管道坏 / 被 stop）——
            //    漏了的话 `pending_drains` 永远减不到 0 ⇒ agent 以为输出还没完。
            legion_core::processes::mark_drain_finished(&id);
        })
        .ok(); // ⚠️ 线程起不来（资源耗尽）不致命：读不到输出 ≠ 命令跑不了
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
// PATH：**不在这里算了**（2026-11-05 #200 收敛）
// ══════════════════════════════════════════════════════════════════════
//
// 这里原来有整套 PATH 探测：`OnceCell` 缓存 / 标记提取 / 合并去重 / 静态兜底 /
// 3 秒超时 —— 全部搬到 `legion_core::spawn` 了。
//
// # 为什么搬
//
// PATH 不是 `bash` 工具专属的：
//
// - `mcp/transport.rs` 起 server 时要（`uvx` / `npx` 都在 L3 里）
// - `browser/launch.rs` 要
// - 以后子代理 spawn 也要
//
// 留在 `fs_tools.rs` 就是**只有第一个消费者受益** —— 这正是 #200 要治的病：
// 「每加一个消费者就补一次丁」。搬进 `legion-core` 之后是**一处修、全通**。
//
// # 现在 bash 靠什么拿 PATH
//
// **继承。** `ensure_path()` 在进程启动时 `set_var` 一次，之后所有
// `Command::new` 自动继承（实测：子进程拿到的 PATH 跟主进程一字不差）。
//
// 所以这里**不再 `.env("PATH", ...)`**：
//
// ⚠️ 原来那行显式覆盖是有害的 —— 用户在这个 shell 里 `export PATH=...`
//    的临时改动会被它盖掉，而且它让 bash 工具走一条跟别的 spawn 点
//    **不一样**的环境，出了问题要查两套。

/// 确保进程 PATH 已经修好过一次（幂等）。
///
/// # 为什么这里还要有这一句
///
/// 正常路径是 `main()` 里同步调 `legion_core::spawn::ensure_path()`。
/// 但**测试**、**独立跑某个工具**时不走 `main`，那时 PATH 还是残的。
///
/// 这一层是**兜底**，不是主要路径 —— 主路径在 `main`。
///
/// ⚠️ 用 `spawn_blocking`：`ensure_path()` 会 spawn 用户的登录 shell（最多 3 秒），
///    直接在 async 上下文里调会阻塞 tokio 的 worker 线程。
async fn ensure_path_ready() {
    if legion_core::spawn::current_path_resolution().is_some() {
        return; // 已经好了（主路径走过）
    }
    let _ = tokio::task::spawn_blocking(legion_core::spawn::ensure_path).await;
}

impl BashTool {
    /// ⭐ **后台起一条命令，立刻返回 handle**（issue #495 阶段 ②）。
    ///
    /// ## 返回什么
    ///
    /// ```json
    /// { "background": true, "id": "proc_0000000a", "pid": 41234,
    ///   "shellHint": "bash (/bin/bash)", "cwd": "/…", "command": "npm run dev" }
    /// ```
    ///
    /// - `id` —— **agent 后面要靠它查输出 / 停掉**（阶段 ③④）
    /// - `pid` —— 给人看的观察值（用户说「那个 41234 是啥」时能对上）
    ///
    /// ## ⭐ 输出接回来了（阶段 ③）
    ///
    /// 管道 + **两个排空线程**，一直读到 EOF。内容进
    /// [`legion_core::processes`] 的输出缓冲，agent 用 `process_output` 增量取。
    ///
    /// ## ⚠️ 为什么必须有人排空（阶段 ② 丢输出就是为了躲这个）
    ///
    /// 管道缓冲（约 64KB）满了而**没人读**，写端会**阻塞**
    /// ⇒ 后台命令跑到第 65KB 就卡死，而 agent 以为它还在跑。
    ///
    /// 阶段 ② 用 `Stdio::null()` 绕开它（代价是看不到输出）；
    /// 阶段 ③ 用排空线程正面解决 —— `daemon_drain` 的存在理由就是这个。
    ///
    /// ## ⚠️ `timeout_secs` 在这里**没有意义**
    ///
    /// 后台模式存在的理由就是「这条命令要跑很久」（煊 11-14 拍的口子 A）。
    /// 给它一个默认 120 秒的超时等于把它变回前台模式。
    ///
    /// ## ⭐ 但「跑太久」会叫你一声（issue #692）
    ///
    /// 超时不 kill，**只插一条消息**。阈值由 `notify_after_secs` 决定：
    ///
    /// | 值 | 行为 |
    /// |---|---|
    /// | 不给 | 默认 [`BASH_DEFAULT_NOTIFY_AFTER`]（600 秒） |
    /// | `N` | 跑超过 N 秒叫一次 |
    /// | `null` / `0` | **别管我**（dev server 这类本来就该常驻的） |
    ///
    /// ⚠️ **oneshot —— 只叫一次**。不是每隔 600 秒就叫。理由：周期性提醒
    /// 会变成噪音，agent 很快学会无视它；而且一个任务一辈子只叫一次，
    /// 不可能造成「被叫醒 → 起新任务 → 再被叫醒」的自激（#495 §十 遗留 4）。
    ///
    /// ⚠️ **不 kill** 是煊拍的：平台猜不准一条命令该跑多久（`npm run dev`
    /// 本来就该一直跑），判断权该留给 agent —— 它知道自己起的是什么。
    /// 这里改成 `processes::stop()` 就把那个判断权抢走了。
    ///
    /// ## ⚠️ 那个定时器**不能写进 legion-core**
    ///
    /// 那边故意不引 tokio（契约纯同步）。所以落地在 `notify.rs` 那个
    /// **已经存在的 1 秒 sweeper** 上 —— 同一拍顺手扫一遍，零新增线程。
    async fn spawn_background(
        &self,
        // ⚠️ 传结构体不传两个 `&str` —— 见 [`BackgroundCommand`] 的文档，
        //    `effective` / `display` 传反了编译器不会响。
        command: BackgroundCommand<'_>,
        cwd: &std::path::Path,
        notify_after: Option<std::time::Duration>,
        title: Option<String>,
    ) -> String {
        // ⚠️ 没有身份就拒绝 —— 不能登记一个 `agent: ""` 的无主行。
        //
        // 进程表里出现无主的行，UI 和「这个 agent 跑了几个任务」的计数
        // 全是错的，而且**不报错**（那些行就静静躺在那儿）。
        let Some(agent) = self.agent.clone() else {
            return err_envelope(
                "no_agent",
                "后台模式需要知道是哪个 agent 起的（进程表要记归属）",
                "这是平台侧的装配问题，不是你的错 —— 告诉用户。                 前台模式（不带 background）不受影响。",
            );
        };

        let shell_name = legion_core::platform::effective_shell();
        let shell_flag = legion_core::platform::get_shell_args(&shell_name);

        // ⚠️⚠️ **用 `std::process::Command`，不是 `tokio::process::Command`**
        //
        // 两件事决定了这个选择：
        //
        // 1. **进程表持的是 `std::process::Child`** —— `processes::register`
        //    要拿走它的所有权来 `try_wait` / `wait`。tokio 的 Child 是另一个类型。
        // 2. **`legion-core` 故意不引 tokio**（契约纯同步）—— 那条纪律让
        //    「表」和「执行」解耦，表才能在纯同步的测试里跑。
        //
        // 那前台的 tokio 是干什么用的？——**等**和**读管道**（`child.wait()`、
        // `pump` 读 stdout）。后台这两样都不做（立刻返回、输出丢弃）
        // ⇒ `std::process::Command::spawn` 就够，而且它本身很快（不等任何东西）。
        let mut cmd = std::process::Command::new(&shell_name);

        // ⭐⭐ **git 提交签名 = 这个 agent**（issue #518）
        //
        // 不注入的话，`git config` 三级全空 ⇒ git 回落到 GECOS ⇒
        // 后台命令里所有 `git commit` 都记成「邓煊」，而且**不报错**。
        //
        // ⚠️ 前台那个 spawn 点也必须调（下文），漏一个就是「一种形态静默错」。
        //
        // ⚠️ 邮箱单独传 —— 它和 agent id 不是同一个字符串（`pax` ↔
        //    `tckm_paxc@tachikoma-homebase...`）。`None` = 没配过 ⇒ 回落老行为。
        apply_git_identity(
            Some(&agent),
            self.git_email.as_deref(),
            self.git_username.as_deref(),
            self.git_remote_base.as_deref(),
            |op| match op {
                EnvOp::Set(key, value) => {
                    cmd.env(key, value);
                }
                EnvOp::Remove(key) => {
                    cmd.env_remove(key);
                }
            },
        );

        cmd.arg(shell_flag)
            .arg(command.effective)
            .current_dir(cwd)
            // ⚠️ 不设 PATH —— 继承主进程的（已由 `ensure_path()` 修好）。
            //    和前台同一个理由：显式覆盖会盖掉用户当场的 `export PATH=…`。
            //
            // ⭐ **输出接回来了**（issue #495 阶段 ③）—— 但**必须有人排空**。
            //
            // ⚠️ 只 piped 不读 = 更糟：管道缓冲（约 64KB）满了写端会**阻塞**
            //    ⇒ 后台命令跑到第 65KB 就卡死，而 agent 以为它还在跑。
            //    所以下面会起两个排空线程，一直读到 EOF。
            .stdin(stdin_eof())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            cmd.process_group(0); // 独立进程组 ⇒ 能整组杀
        }

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return err_envelope(
                    "spawn_failed",
                    &format!("起不了进程：{e}"),
                    &format!("可能是 {shell_name} 不在 PATH，或者 cwd 不可访问。"),
                )
            }
        };

        // ⭐⭐ **紧贴 spawn 建整树回收护栏**（和前台同一个理由，见 `fs_tools.rs`
        //    里 `process_group_for` 的注释）：Windows 的 assign 只能事后做，
        //    中间插任何活都在放大「孙进程逃出 Job」的窗口。
        //
        // ⚠️ 这里用 `ProcessGroup::attach`（收 `std::process::Child`），
        //    不是前台的 `process_group_for`（收 `tokio::process::Child`）。
        //    两者做的事情一样：unix 拿 pid 做 pgid，Windows 拿 HANDLE 建 Job。
        let group = legion_core::spawn::ProcessGroup::attach(&child);

        let mut child = child;
        // ⭐ 在把 child 交给表**之前**把管道摘出来 —— 之后它归表所有，
        //    我们再也拿不到 `child.stdout` 了。
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let row = legion_core::processes::register(
            child,
            group,
            legion_core::processes::ProcessMeta {
                agent,
                kind: legion_core::processes::ProcessKind::Bash,
                command: command.display.to_string(),
                cwd: cwd.display().to_string(),
                title,
            },
            notify_after,
        );

        // ⭐⭐ **起两个排空线程**（issue #495 阶段 ③）。
        //
        // ## 为什么必须是线程而不是 tokio task
        //
        // 1. 这里是 `std::process::Child`（不是 tokio 的），阻塞 `read` 天然同步
        // 2. `legion-core` 的 `push_output` 是纯同步 API —— 线程直接调，不用桥
        // 3. 这两条线程的活就是「阻塞在 read 上」，**用 async 反而要 spawn_blocking**
        //
        // ## ⚠️ 它们什么时候退出
        //
        // ① 管道 EOF（进程退出 + 所有写端关闭）—— 正常路径
        // ② `push_output` 返回 `false`（这个 id 已经从表里没了）—— 表说不要了
        //
        // ② 很重要：`process_stop` 之后表里就没这行了，读取线程再往里塞
        // 就是白烧 CPU（而且永远塞不进去）。看到 false 就退出。
        let n_drains = usize::from(stdout_pipe.is_some()) + usize::from(stderr_pipe.is_some());
        legion_core::processes::expect_drains(&row.id, n_drains);

        // ⚠️ **必须先报数再起线程** —— 反过来的话线程可能先跑完并
        //    `mark_drain_finished`，而那时 `pending_drains` 还是 0，
        //    saturating_sub 就把它保持在 0（看起来"已经排空"，其实没到）。
        daemon_drain(stdout_pipe, row.id.clone(), "stdout");
        daemon_drain(stderr_pipe, row.id.clone(), "stderr");

        // ⭐ 后台命令同样要能报「你可能在借人」—— 它跑的是同一条命令。
        //    异步不是不说的理由，而且后台 push 反而更常见（agent 起一条就不管了，
        //    等通知回来时才发现「怎么又是别人合进去的」）。
        let warnings: Vec<String> = git_credential_warning(
            self.agent.as_deref(),
            self.git_username.as_deref(),
            self.git_remote_base.as_deref(),
            &row.command,
        )
        .into_iter()
        .collect();

        attach_warnings(
            json!({
            "background": true,
            // ⭐ agent 后面靠它查输出 / 停掉
            "id": row.id.as_str(),
            // 给人看的观察值（不是我们的 key —— pid 会被系统复用）
            "pid": row.pid,
            "command": row.command,
            "cwd": row.cwd,
            // 和前台一样报真实 shell —— agent 写命令前该知道用哪种语法
            "shellHint": legion_core::platform::shell_hint(),
            // ⭐ 输出**能取了**（阶段 ③）—— 明确告诉它怎么取，否则只会盯着信封发呆
            //
            // ⚠️ 旧文案写的是「目前还没有停掉它的工具」—— **那句在阶段 ④ 合入后就是错的**
            //    （`process_stop` 就躺在隔壁的 `process_tools.rs` 里）。
            //    改完实现没回头改旧话，它立刻变成**错误依据** ——
            //    下一个 agent 读到会以为停不了，转而去 `kill` 或者干脆不管。
            // ⚠️ 旧文案漏了「跑完会通知你」（2026-11-16）—— 实测 agent 拿到 id 后
            //    的默认反应是 `sleep` 一下再回来取输出，而那**结构上等不到**：
            //    通知走 `submit()` 排队，要等这一轮结束才进来。
            //
            // ⭐ **字段名是 `hint`，不是 `note`**（煊 11-16）：
            //    这是「你下一步该怎么做」的**指令**，跟 `err_envelope` 的
            //    `hint`、`process_output` 的 `hint` 是同一类东西，平台里统一叫 hint。
            //    `note` 留给中性的补充说明（如 `process_list` 空列表那句）。
            //
            // ⭐ **顺序就是重点**：agent 读信封时注意力递减，
            //    「会通知你、别 sleep」必须排在最前面 —— 参数描述它可能不读，
            //    但这是它拿到 id 的同一刻的返回值，**它一定会读**。
            //    讲机制（通知走队列、要等这轮结束）而不是下禁令 ——
            //    LLM 的训练先验里 sleep 等后台太常见，不说清为什么它照睡。
            "hint": "⭐ **这条命令跑完会主动通知你** —— 平台会插一条消息回对话（带 id 和耗时），你不用等。\n⚠️ **千万别写 `sleep` 去等它**：通知走队列、**要等这一轮结束才进来**，\n你睡多久它都不会来，只是白占时间 —— 起完就去干别的，把这轮正常结束，通知会把你叫醒。\n⭐ **跑太久（默认 600 秒）也会叫你一次** —— 只叫一次，**不会 kill 它**；本来就该常驻的任务加 `notify_after_secs: null` 就别叫。\n输出用 `process_output` 增量取（读了就清），停掉用 `process_stop`。",
            "changed": []
        }),
            &warnings,
        )
        .to_string()
    }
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

        // ⭐ PATH 不用在这里算 —— 主进程已经 `ensure_path()` 修好了，
        //    子进程**自动继承**（见 `legion_core::spawn` 模块文档）。
        //
        //    ⚠️ 仍然要保证一次（幂等）：测试 / 独立跑工具时不走 `main`。
        //    ⚠️ 必须在 `started` 计时**之前** —— 首次可能要 spawn 一次探测 shell，
        //    那 ~0.1s 是平台开销，不该记在用户的命令头上。
        ensure_path_ready().await;

        // ⭐⭐ **`${secret:名字}` 展开**（issue #825）—— 位置是有理由的
        //
        // 三件事必须同时成立，只有这里满足：
        //  ① 拿得到 `self.agent`（归属）；
        //  ② **还没进任何持久层** —— 审计（`tool_audit`）记的是 `arguments`
        //     原文（在 `Tool::call` 之外），进程表记的是 `display`；
        //  ③ 出错时能**一条命令都不跑**。
        //
        // ⚠️ 也必须在 `started` 计时**之前** —— 解析耗时不该记在命令头上。
        //
        // ⚠️ 真值只出现在 `sh -c` 的 argv 里 ⇒ 同机 `ps` 可见。这**不是**
        //    新增暴露面（同用户的进程本来就能 `cat` 那个 secret 文件），
        //    但它防的是「用错身份」，**不是**防同机窥探。
        let effective = match expand_secret_refs(command, self.agent.as_deref()) {
            Ok(v) => v,
            Err(errors) => return Ok(secret_refs_error_envelope(&errors, self.agent.as_deref())),
        };

        // ⭐⭐ **后台形态**（issue #495 阶段 ②）—— 起进程、登记、**立刻返回**。
        //
        // 判据：agent 不该在一条长命令上卡死一整个 turn。它拿到 id + pid
        // 就能继续干别的，跑完了再回来取（阶段 ③ 的输出通道 / 阶段 ④ 的通知）。
        //
        // ⚠️ 分支放在 `ensure_path_ready` **之后**：后台命令同样要正确的
        //    PATH（否则 `cargo` / `node` 一进去就找不到）。
        if args
            .get("background")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            let notify_after = notify_after_from_args(&args);
            let title = title_from_args(&args);
            return Ok(self
                .spawn_background(
                    BackgroundCommand {
                        effective: &effective,
                        display: command,
                    },
                    &cwd,
                    notify_after,
                    title,
                )
                .await);
        }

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
        //   ① `process_group(0)`：让 shell 成为**新进程组**的组长（pgid = pid）
        //   ② 超时时 `killpg(-pid)`：把**整组**杀掉（shell + 它派生的一切）
        //
        // ⭐⭐ **用哪个 shell 不再写死**（issue #391，2026-11-14）
        //
        // 以前这里是 `Command::new("sh")` + `.arg("-c")`，代价三个：
        //   ① Windows 上根本找不到 `sh` —— 整条路废
        //   ② macOS 上 `/bin/sh` 是 bash 3.2 的 **POSIX 受限模式**
        //      （不是 4/5，`readarray` / `${x^^}` / `shopt globstar` 全无）
        //   ③ 描述里写「sh -c 语义」 —— **那句话是错的**
        //
        // ⚠️ 提示和执行必须是**同一个解析**：`shell_hint()`（发给 agent 的）
        //    和这里的 `effective_shell()` / `get_shell_args()` 只差一次包装。
        //    两边各写一份 `cfg!(windows)` 必然漂。
        let shell_name = legion_core::platform::effective_shell();
        let shell_flag = legion_core::platform::get_shell_args(&shell_name);

        let mut cmd = tokio::process::Command::new(&shell_name);

        // ⭐⭐ **git 提交签名 = 这个 agent**（issue #518）
        //
        // 和后台那个 spawn 点同一个理由、同一个函数。
        // ⚠️ 这一处漏了的话，**前台 bash 的提交静默还是「邓煊」**，
        //    而测试里后台那条照样绿 —— 所以两种形态各有一条注入测试。
        //
        // ⚠️ `agent` 是 `None` 时（没身份的测试 / 探针）**把那 4 个变量清掉** ——
        //    不知道是谁就不编，也不让环境里的脏值冒充。详见 `git_identity_ops`。
        apply_git_identity(
            self.agent.as_deref(),
            self.git_email.as_deref(),
            self.git_username.as_deref(),
            self.git_remote_base.as_deref(),
            |op| match op {
                EnvOp::Set(key, value) => {
                    cmd.env(key, value);
                }
                EnvOp::Remove(key) => {
                    cmd.env_remove(key);
                }
            },
        );

        cmd.arg(shell_flag)
            .arg(&effective)
            .current_dir(&cwd)
            // ⚠️ **不设 `.env("PATH", ...)`** —— 继承主进程的（已由
            //    `ensure_path()` 修好）。显式覆盖会盖掉用户在本 shell 里
            //    `export PATH=...` 的临时改动，而且让这条路跟别的 spawn 点不一样。
            .kill_on_drop(true) // 兜底：万一下面那条路没走到
            .stdin(stdin_eof())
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
                    // ⚠️ 这里**不能写死 shell 名** —— 一旦写死，这个 hint 就
                    //    变成第二个事实源（issue #391 的 S1 同样适用于它）。
                    &format!("可能是 {shell_name} 不在 PATH，或者 cwd 不可访问。"),
                ));
            }
        };
        // ⭐⭐ **紧贴 spawn 建整树回收护栏**（2026-11-08，issue #70）。
        //
        // 为什么必须紧贴：Windows 的 assign 只能**事后**做 —— 从 `CreateProcess`
        // 返回到 `AssignProcessToJobObject` 之间，子进程若已经 spawn 了孙进程，
        // 后者就逃在 job 外。中间插任何活都在放大这个窗口。
        //
        // ⚠️ 为什么不能沿用 `kill_process_group(pid)`（只有 pid）：
        //    Windows 上 Job 要**进程句柄**，pid ≠ HANDLE ⇒ 建不出来。
        let group = process_group_for(&child);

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
                // ⭐ 杀**整棵进程树**（不是只杀 sh）—— 此刻 child 还活着，护栏有效。
                //
                // unix：`kill(-pgid, SIGKILL)`
                // windows：放掉 Job ⇒ `KILL_ON_JOB_CLOSE` 带走整棵树
                //
                // ⚠️ 别退回 `kill_process_group(pid)` —— 那在 Windows 上退化成
                //    `child.kill()`，只杀 sh，`sleep`/`node` 这些孙进程会变孤儿。
                group.kill();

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
        // ⭐ 前台也一样：配不齐就在 result 里说一句，**不拦命令**。
        //    只在命令真的碰 git 远程时才出现（跑 ls / cargo 的 agent 无感）。
        let warnings: Vec<String> = git_credential_warning(
            self.agent.as_deref(),
            self.git_username.as_deref(),
            self.git_remote_base.as_deref(),
            command,
        )
        .into_iter()
        .collect();

        Ok(attach_warnings(
            json!({
                "exitCode": out.status.code(),
                "stdout": stdout_t,
                "stderr": stderr_t,
                // ⭐ 常驻返回：**agent 事后看到自己用的是哪个 shell**（issue #391）
                //
                // 为什么不只在失败时给：agent 在**写**命令之前就该知道该用哪种
                // 语法 / 路径写法。#385 修的是「踩了」，这个字段修的是「不用踩」。
                //
                // ⚠️ 与 `Command::new(&shell_name)` 用**同一个解析**（见上面）。
                //    提示和执行不一致比没提示更糟 —— 那会让 agent 建立错误认知。
                "shellHint": legion_core::platform::shell_hint(),
                "cwd": cwd.display().to_string(),
                "durationMs": duration_ms,
                "status": {
                    "truncatedStdout": cut_out,
                    "truncatedStderr": cut_err,
                    "signaled": out.status.code().is_none()
                },
                "changed": []
            }),
            &warnings,
        )
        .to_string())
    }
}

/// 造**绑了 scope** 的三个工具（read / write / bash）。
///
/// ⚠️ 每个 agent 调一次 —— 家不同，实例就不同。
/// 它们不是「全局工具」，所以给全体 agent 不构成跨房间。
pub fn scoped_tools(scope: FsScope) -> Vec<Arc<dyn Tool>> {
    scoped_tools_for(scope, GitIdentity::none())
}

/// ⭐ **装配时传给 `bash` 的那一束 git 身份**（#848）。
///
/// ## 为什么不直接摊成 4 个 `Option<&str>` 参数
///
/// 那四个值的类型**完全一样**（`Option<&str>`），调用点写成
/// `scoped_tools_for(scope, Some(a), Some(b), Some(c), Some(d))` 时
/// **传反了编译器一声不响** —— 而错的后果都是实打实的：
/// `username` 和 `email` 撞了会变成「用邮箱去查凭据」（查不到 ⇒ 静默借人）。
/// 这是本文件里已经写过两遍的同一个纪律（`BackgroundCommand`）。
#[derive(Debug, Clone, Copy, Default)]
pub struct GitIdentity<'a> {
    /// profile 目录名（= 房间名）—— 决定 `GIT_AUTHOR_NAME`。
    pub agent: Option<&'a str>,
    /// Gitea 已验证的邮箱 —— 决定 `*_EMAIL`。
    pub email: Option<&'a str>,
    /// Gitea 登录名 —— 决定凭据拿谁的（#848）。
    pub username: Option<&'a str>,
    /// 凭据匹配用的 URL 基（**insteadOf 改写之后**的）—— #848。
    pub remote_base: Option<&'a str>,
}

impl GitIdentity<'_> {
    /// 什么都没有 —— 测试 / 探针路径。效果等于老行为，且 `agent` 是 `None`。
    pub fn none() -> Self {
        Self::default()
    }
}

/// 同上，但**绑上 agent 身份**（生产装配走这条）。
///
/// ## 为什么参数是 `Option<&str>` 而不是必填 `&str`
///
/// 只有 `bash` 的后台模式需要身份（进程表要记归属）。另外三个工具
/// （read / edit / write）跟身份无关，测试和 example 也用不着编一个假 id。
///
/// ⚠️ `None` 的后果是**受限的**：后台模式会拒绝（`no_agent`），前台完全不受影响。
/// 这比「让测试必须编个假 agent」诚实 —— 编出来的假 id 一旦真进了表，
/// 就是无主的行。
///
/// ⚠️ `git_email` 跟 `agent` 是**两个独立的可选值**：
/// 有 agent 但没配邮箱（老 profile）是**合法状态**（回落 `@legion.local`），
/// 没 agent 有邮箱不可能（邮箱是从身份上长出来的）—— 那种组合也允许传入，
/// 只是 `git_identity_ops` 的 `None` 分支会把四个变量全清掉，邮箱用不上。
pub fn scoped_tools_for(scope: FsScope, git: GitIdentity<'_>) -> Vec<Arc<dyn Tool>> {
    let bash = match git.agent {
        Some(a) => {
            let mut b = BashTool::new(scope.clone()).with_agent(a);
            if let Some(e) = git.email {
                b = b.with_git_email(e);
            }
            if let Some(u) = git.username {
                b = b.with_git_username(u);
            }
            if let Some(r) = git.remote_base {
                b = b.with_git_remote_base(r);
            }
            b
        }
        None => BashTool::new(scope.clone()),
    };
    vec![
        Arc::new(ReadTool::new(scope.clone())),
        Arc::new(EditTool::new(scope.clone())),
        Arc::new(WriteTool::new(scope.clone())),
        Arc::new(bash),
    ]
}

#[cfg(test)]
mod git_identity_ops_tests {
    use super::{git_identity_ops, EnvOp};

    /// 只取签名那 4 条（把 `GIT_CONFIG_*` 滤掉）—— 老测试的判据。
    fn sig_ops(ops: &[EnvOp]) -> Vec<EnvOp> {
        ops.iter()
            .filter(|op| match op {
                EnvOp::Set(k, _) => k.starts_with("GIT_AUTHOR_") || k.starts_with("GIT_COMMITTER_"),
                EnvOp::Remove(_) => true,
            })
            .cloned()
            .collect()
    }

    /// 取所有 `Set` 的 (键, 值)，按插入顺序。
    fn sets(ops: &[EnvOp]) -> Vec<(String, String)> {
        ops.iter()
            .filter_map(|op| match op {
                EnvOp::Set(k, v) => Some((k.clone(), v.clone())),
                EnvOp::Remove(_) => None,
            })
            .collect()
    }

    fn get<'a>(ops: &'a [EnvOp], key: &str) -> Option<&'a str> {
        ops.iter().find_map(|op| match op {
            EnvOp::Set(k, v) if k == key => Some(v.as_str()),
            _ => None,
        })
    }

    /// ⭐ **读一条 `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n` 配对**。
    ///
    /// ## ⚠️ 为什么不能用 [`get`] 直接按配置键名找
    ///
    /// 注入的形状注定了「配置键名」**不是 `EnvOp` 的键**：
    ///
    /// ```text
    /// EnvOp::Set("GIT_CONFIG_KEY_0",   "credential.http://…/username")  ← 键名在人家的**值**里
    /// EnvOp::Set("GIT_CONFIG_VALUE_0", "tckm.paxc")
    /// ```
    ///
    /// 按 `EnvOp` 键去找 `credential.…` 永远 `None` —— 那样的测试**永远是绿的**，
    /// 什么也锁不住。（2026-11-26 第一版就是这样写的，三条测试当场红，才知道写的不是被测物。）
    fn cfg_get<'a>(ops: &'a [EnvOp], key: &str) -> Option<&'a str> {
        let n: usize = get(ops, "GIT_CONFIG_COUNT")?.parse().ok()?;
        for i in 0..n {
            if get(ops, &format!("GIT_CONFIG_KEY_{i}")) == Some(key) {
                return get(ops, &format!("GIT_CONFIG_VALUE_{i}"));
            }
        }
        None
    }

    /// 所有真正会被 git 当**配置项**看的东西（即 `KEY_n` 的值）。
    fn cfg_keys(ops: &[EnvOp]) -> Vec<String> {
        sets(ops)
            .into_iter()
            .filter(|(k, _)| k.starts_with("GIT_CONFIG_KEY_"))
            .map(|(_, v)| v)
            .collect()
    }

    /// ⭐ **有身份 ⇒ 设那四个变量**（issue #518 的行为，不能变）。
    ///
    /// #848 之后多了 `GIT_CONFIG_*`，所以这里只比签名那四条。
    #[test]
    fn some_agent_sets_all_four() {
        let ops = git_identity_ops(Some("t2"), None, None, None, 0);
        assert_eq!(
            sig_ops(&ops),
            vec![
                EnvOp::Set("GIT_AUTHOR_NAME".into(), "t2".into()),
                EnvOp::Set("GIT_AUTHOR_EMAIL".into(), "t2@legion.local".into()),
                EnvOp::Set("GIT_COMMITTER_NAME".into(), "t2".into()),
                EnvOp::Set("GIT_COMMITTER_EMAIL".into(), "t2@legion.local".into()),
            ]
        );
    }

    /// ⭐⭐ **配了 `git_email` ⇒ 用它，别拼 `@legion.local`**。
    ///
    /// ## 这条测的是什么
    ///
    /// Gitea 只认**账号上已验证**的那个地址。拼出来的 `pax@legion.local`
    /// 在那台服务器上没有任何行认领 ⇒ 提交显示**未关联**（无头像、不计贡献图）。
    ///
    /// 2026-11-25 真机实测（`tckm.paxc` / Gitea 1.28）：
    ///
    /// | commit email | `author.username` |
    /// |---|---|
    /// | `tckm_paxc@tachikoma-homebase.tailb3b369.ts.net` | `tckm.paxc` |
    /// | `pax@legion.local` | 空 ⇒ 未关联 |
    ///
    /// 🧨 **2026-11-26 复测：第二行不成立。**
    /// `/api/v1/user/emails` 返回 `pax@legion.local` `verified=true`，
    /// 带这个邮箱的提交（`842d14d` 等）归属到 `paxc`。xiaoyue / ade / adai / rush
    /// 的 `@legion.local` 全部关联得上 ⇒ 「拼出来的地址一定未关联」是错的。
    ///
    /// ⇒ 这条测试**仍然成立**，但理由要换：不是「不配就丢身份」，是
    /// **身份不能靠拼**——`{agent}@legion.local` 只在恰好注册过时才指向本 agent，
    /// 换个 agent id / 换台服务器就不一定，那是碰运气。配了 `git_email` 才是确定的。
    ///
    /// ⚠️ 机制补充：归属是**请求时**按当前邮箱表解析的，不是提交时固化的 ——
    /// 给账号补邮箱，历史提交会追溯性认领。所以「未关联」是快照不是属性。
    ///
    /// ⚠️ 注意 `NAME` **不变** —— 名字仍是 agent id，Gitea 关联只看邮箱。
    #[test]
    fn configured_git_email_wins_over_default() {
        let ops = git_identity_ops(Some("pax"), Some("tckm_paxc@example.test"), None, None, 0);
        assert_eq!(
            sig_ops(&ops),
            vec![
                EnvOp::Set("GIT_AUTHOR_NAME".into(), "pax".into()),
                EnvOp::Set("GIT_AUTHOR_EMAIL".into(), "tckm_paxc@example.test".into()),
                EnvOp::Set("GIT_COMMITTER_NAME".into(), "pax".into()),
                EnvOp::Set(
                    "GIT_COMMITTER_EMAIL".into(),
                    "tckm_paxc@example.test".into()
                ),
            ]
        );
    }

    /// ⚠️ **负向：没配就是没配，不许编一个「看起来对」的域名。**
    ///
    /// 两条路都会错：
    /// - 编一个（比如自动拼 `@tachikoma-homebase...`）⇒ 平台替 agent 编身份
    /// - 直接不注入 ⇒ git 回落到 GECOS ⇒ 所有提交变「邓煊」
    ///
    /// 所以 `None` **必须** 回到老行为 `{agent}@legion.local`，且这个值
    /// 必须能跟「配过的」区分开 —— 上一条测的就是那半边。
    #[test]
    fn without_git_email_falls_back_to_legion_local() {
        let ops = git_identity_ops(Some("who-am-i"), None, None, None, 0);
        let emails: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                EnvOp::Set(k, v) if k.ends_with("_EMAIL") => Some(v.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            emails,
            vec!["who-am-i@legion.local", "who-am-i@legion.local"],
            "没配 git_email 时必须回落 {{agent}}@legion.local（不是编一个真实域名）"
        );
    }

    /// ⭐⭐ **没身份 ⇒ 把注入过的键全清掉**（2026-11-16 改的，2026-11-26 扩到 `GIT_CONFIG_*`）。
    ///
    /// ## 为什么「什么都不做」是错的
    ///
    /// 子进程会**继承父进程的环境块**。父进程里如果有 `GIT_AUTHOR_NAME`
    /// （legion 自己就是被另一个 agent 起的 / 用户 shell 里 export 过），
    /// git 就直接读到它 —— 那**也是冒充**，只是冒充的不是我们编的。
    ///
    /// 而且它让 `bash_without_agent_identity_does_not_inject` 在本地
    /// **必然红**：那条断言「输出里不能有 `@legion.local`」，
    /// 而继承来的值正好就是。
    ///
    /// ⚠️ 不能把这条改成「验环境干净」—— 那是「加一个会忘的手动步骤」
    ///    （每个人跑测试都得带 `env -u ...`），正是要避免的。
    ///    产品自己清掉，机器就关上了。
    #[test]
    fn no_agent_removes_every_injected_key() {
        let ops = git_identity_ops(None, None, Some("whoever"), Some("http://h:1"), 0);
        let removed: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                EnvOp::Remove(k) => Some(*k),
                _ => None,
            })
            .collect();
        for k in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_0",
            "GIT_CONFIG_VALUE_0",
        ] {
            assert!(removed.contains(&k), "`None` 分支必须清掉 {k}");
        }
        assert!(
            sets(&ops).is_empty(),
            "没身份时不能设任何值（继承来的也是冒充）"
        );
    }

    // ══════════════════════════════════════════════════════════════
    //  #848：凭据归属
    // ══════════════════════════════════════════════════════════════

    const BASE: &str = "http://192.168.0.16:3000";

    /// ⭐⭐ **配了 username + base ⇒ 注入 host 段的 `username`**。
    ///
    /// 判据不是「有 Set」而是「键名真的是 `credential.<base>.username`」——
    /// 写成 catch-all 也会有 Set，而那会把 github 一起改掉。
    #[test]
    fn credential_username_lands_in_a_host_segment() {
        let ops = git_identity_ops(Some("pax"), None, Some("tckm.paxc"), Some(BASE), 0);
        let key = format!("credential.{BASE}.username");
        assert_eq!(
            cfg_get(&ops, &key),
            Some("tckm.paxc"),
            "username 必须落在 host 段里"
        );
    }

    /// ⚠️⚠️ **永远不用 catch-all `credential.username`**。
    ///
    /// 2026-11-26 实测：catch-all 让 `https://github.com` 从「拿到 kaluluosi
    /// 的 40 字符 token」变成
    /// `fatal: could not read Password for 'https://<名字>@github.com'`。
    /// ⇒ 这条是**负向锁**，不是风格偏好。
    #[test]
    fn never_uses_catch_all_credential_username() {
        for (user, base) in [
            (Some("tckm.paxc"), Some(BASE)),
            (None, Some(BASE)),
            (Some("tckm.paxc"), None),
            (None, None),
        ] {
            let ops = git_identity_ops(Some("pax"), None, user, base, 0);
            // ⚠️ 扒两处：`KEY_n` 的值（真正的配置名）和 `EnvOp` 的键
            //    （防有人绕过 GIT_CONFIG_* 直接注）。
            for k in cfg_keys(&ops) {
                assert_ne!(
                    k, "credential.username",
                    "不许用 catch-all 改 github 的凭据"
                );
                assert_ne!(k, "credential.helper", "不许动 helper 链（会弄断 github）");
            }
            for (k, _) in sets(&ops) {
                assert_ne!(k, "credential.username");
                assert_ne!(k, "credential.helper");
            }
            // ⚠️ 反空转：上面那些 `assert_ne!` 在「什么都没注」时 тоже 全绿，
            //    所以这里必须分开说两句，而不是笼统一句「非空」。
            //    （11-26 改了行为：半配不再注假名，所以这个分支从「全注」
            //    变成「注 / 不注」两种，正好把新规则也锁住。）
            if user.is_some() && base.is_some() {
                assert!(
                    !cfg_keys(&ops).is_empty(),
                    "配齐时必须真的注入，否则上面的负向断言就是空转"
                );
            } else {
                assert!(
                    cfg_keys(&ops).is_empty(),
                    "半配 / 没配时一条都不许注（user={user:?}, base={base:?}）—— \
                     不配就不碰，这是「不妨碍 bash」的底线"
                );
            }
        }
    }

    /// ⭐⭐ **提交信息里带「remote / push」不算碰到远程**（不误报）。
    ///
    /// 这是子命令判定的核心用例：一个为了「不妨碍」而存在的功能，
    /// 死在噪音上就失去意义了。`git commit -m "fix remote handling"`
    /// 是日常里最常见的一条，它**绝不能**带警告。
    #[test]
    fn warning_ignores_remote_words_inside_arguments() {
        for cmd in [
            "git commit -m 'fix remote handling'",
            "git commit -m 'push 前先 rebase'",
            "git log --grep=push",
            "grep -r remote .",
            "git remote",
        ] {
            // `git remote` 本身在名单里，单独拿出来说 —— 见下面那条断言
            let got = super::git_credential_warning(Some("hemo"), None, None, cmd);
            if cmd == "git remote" {
                assert!(got.is_some(), "`git remote` 会读凭据，应该报：{cmd}");
            } else {
                assert_eq!(got, None, "`{cmd}` 不该报 —— 参数里的词不是子命令");
            }
        }
    }

    /// ⭐ **子命令前面带全局 option 也要认得出来**。
    ///
    /// `git -C /path push` 是最常见的形态之一（agent 很爱用）。
    /// 如果不跳 option 及其值，子命令位置会被当成 `/path` ⇒ 漏报。
    #[test]
    fn warning_looks_past_global_options() {
        for cmd in [
            "git -C /srv/repo push",
            "git -c core.autocrlf=false pull",
            "git --git-dir=/srv/repo/.git fetch",
            "git.exe push",
        ] {
            assert!(
                super::git_credential_warning(Some("hemo"), None, None, cmd).is_some(),
                "`{cmd}` 应该报"
            );
        }
    }

    /// ⭐ **配置齐了 ⇒ 一句废话都不说**。
    #[test]
    fn warning_is_silent_when_fully_configured() {
        let w = super::git_credential_warning(
            Some("pax"),
            Some("tckm.paxc"),
            Some(BASE),
            "git push origin main",
        );
        assert_eq!(w, None, "配齐了还喷，就是刷屏噪音");
    }

    /// ⭐ **没配 + 真的 push ⇒ 必须说，而且要说清缺哪个**。
    #[test]
    fn warning_fires_on_push_when_unconfigured() {
        let cases = [
            (None, None, "git_username / git_remote_base 都没配"),
            (None, Some(BASE), "缺 git_username"),
            (Some("tckm.paxc"), None, "缺 git_remote_base"),
        ];
        for (user, base, expect) in cases {
            let w = super::git_credential_warning(Some("hemo"), user, base, "git push origin main")
                .unwrap_or_else(|| panic!("没配 + push 必须警告（user={user:?}, base={base:?}）"));
            assert!(w.contains(expect), "警告要说清缺什么，实际：{w}");
            // ⚠️ 必须点名 agent —— 不然 agent 不知道这条是不是在说它
            assert!(w.contains("hemo"), "警告要点名是哪个 agent：{w}");
            // ⚠️ 必须给出可执行的下一步，不然「知道了」也没用
            assert!(
                w.contains("git_username") && w.contains("git_remote_base"),
                "要告诉 agent 该让用户配什么：{w}"
            );
        }
    }

    /// ⭐⭐ **不碰 git 的命令 ⇒ 一个字都不能多**。
    ///
    /// 这条就是「不能妨碍 agent bash」的判据：跑 `ls` / `cargo build` /
    /// `npm test` 的 agent 不应该每轮都顶着一条跟它无关的黄色警告。
    #[test]
    fn warning_is_silent_for_non_git_commands() {
        for cmd in [
            "ls -la",
            "cargo build --release",
            "npm test",
            "cat README.md",
            // ⚠️ 带 git 字样但不碰远程 —— 也是零噪音
            "git status",
            "git log --oneline -5",
            "git diff HEAD~1",
            "git commit -m 'wip'",
        ] {
            assert_eq!(
                super::git_credential_warning(Some("hemo"), None, None, cmd),
                None,
                "`{cmd}` 不该触发凭据警告（它是噪音，不是信息）"
            );
        }
    }

    /// ⭐ 没 agent（测试 / 探针路径）⇒ 不喷（不知道说谁）。
    #[test]
    fn warning_is_silent_without_agent() {
        assert_eq!(
            super::git_credential_warning(None, None, None, "git push"),
            None
        );
    }

    /// 认识所有真正会走 `git credential` 的子命令。
    #[test]
    fn warning_covers_all_credential_subcommands() {
        for cmd in [
            "git push",
            "git pull --rebase",
            "git fetch origin",
            "git clone https://x/y.git",
            "git ls-remote origin",
            "git remote -v",
        ] {
            assert!(
                super::git_credential_warning(Some("hemo"), None, None, cmd).is_some(),
                "`{cmd}` 会读凭据，漏了就是静默借人"
            );
        }
    }

    /// ⭐ **没配 username ⇒ 一个 `credential.*.username` 都不注**（不硬拦）。
    ///
    /// 煊 11-26 定的口径：不是每个用户都懂得给 agent 配凭据，硬拦截
    /// 等于把这个功能对大多数机器废掉。代价是仍然会借人 —— 但 push/pull
    /// 时 [`super::git_credential_warning`] 会在 result 里明说。
    ///
    /// ⚠️ 反向断言：必须真的**没有** `credential.<base>.username`。
    /// 如果哪天有人把「注假名」加回来，这条会红。
    #[test]
    fn unconfigured_username_injects_nothing_at_all() {
        let ops = git_identity_ops(Some("hemo"), None, None, Some(BASE), 0);
        let key = format!("credential.{BASE}.username");
        assert_eq!(
            cfg_get(&ops, &key),
            None,
            "没配 username 时不许注任何东西（含假名）—— 那不是「不配置」，是「替你失败」"
        );
        assert!(
            cfg_get(&ops, "GIT_CONFIG_COUNT").is_none(),
            "半配状态连 COUNT 都不该出现，否则就是在动用户环境"
        );
    }

    /// ⚠️ **没配 base ⇒ 拼不出段名 ⇒ 整段都不注**（含 interactive）。
    ///
    /// 这一格是「不妨碍 bash」最硬的一条：什么字段都没配的机器
    /// （包括装了没什么都不懂的用户的机器），环境里**多一个变量都不能有**。
    #[test]
    fn missing_base_injects_no_credential_config_at_all() {
        let ops = git_identity_ops(Some("pax"), None, Some("tckm.paxc"), None, 0);
        for k in cfg_keys(&ops) {
            assert!(
                !k.starts_with("credential.") && !k.starts_with("GIT_CONFIG_KEY"),
                "没 base 时一条 `credential.*` / `GIT_CONFIG_KEY_*` 都不许有：{k}"
            );
        }
        assert!(
            cfg_get(&ops, "credential.interactive").is_none(),
            "我们没接管凭据，就没资格改用户的交互行为"
        );
        assert!(cfg_get(&ops, "GIT_CONFIG_COUNT").is_none());
    }

    /// ⭐ **关交互只在两个字段都齐时才注**。
    ///
    /// 作用不是「实现失败」（挡不住借人，store 直接应答），是
    /// 「失败时不要弹窗」—— 配错的 agent 一 push，GCM 会在用户屏幕上
    /// 弹要密码的窗口（2026-11-26 真机遇到过）。
    ///
    /// ⚠️ **半配不注**：那时候我们什么都没接管，凭什么改用户的交互行为。
    #[test]
    fn interactive_is_disabled_only_when_fully_configured() {
        // 齐 ⇒ 注
        let ops = git_identity_ops(Some("pax"), None, Some("tckm.paxc"), Some(BASE), 0);
        assert_eq!(cfg_get(&ops, "credential.interactive"), Some("false"));

        // 半配 / 全空 ⇒ 一律不注
        for (user, base) in [(None, Some(BASE)), (Some("tckm.paxc"), None), (None, None)] {
            let ops = git_identity_ops(Some("pax"), None, user, base, 0);
            assert_eq!(
                cfg_get(&ops, "credential.interactive"),
                None,
                "没委托我们管凭据就不许改交互行为（user={user:?}, base={base:?}）"
            );
        }
    }

    /// ⭐⭐ **父进程已注过 `GIT_CONFIG_*` ⇒ 从它后面追加，不许抹掉**（2026-11-26 实测）。
    ///
    /// ## 实测出来的机制（这个不测就是静默事故）
    ///
    /// `GIT_CONFIG_COUNT` 是**整组的总数**，不是「我要追加几条」：
    ///
    /// | 父进程 | 我写的 COUNT | 结果 |
    /// |---|---|---|
    /// | 3 条 | 2 | **整组被替掉**，`other.setting` 直接消失 |
    /// | 1 条 | 5（只给 1 对） | `fatal: unable to parse command-line config` |
    ///
    /// ⇒ 直接写 `cfg.len()` 会把父进程的 `safe.directory` / `core.autocrlf`
    /// 一起抹掉，而且**不报错**。这就是那个“加能力踩别人脚”的形态。
    #[test]
    fn appends_after_inherited_config_instead_of_replacing() {
        let inherited = 3;
        let ops = git_identity_ops(Some("pax"), None, Some("tckm.paxc"), Some(BASE), inherited);

        // COUNT = 继承的 3 条 + 我的 2 条
        assert_eq!(
            get(&ops, "GIT_CONFIG_COUNT"),
            Some("5"),
            "COUNT 必须写总数（继承 + 自己），写成自己的条数会抹掉父进程那组"
        );

        // ⚠️ 关键的负向：`KEY_0..KEY_2` 是**人家的**，我一个都不能写
        for i in 0..inherited {
            assert!(
                get(&ops, &format!("GIT_CONFIG_KEY_{i}")).is_none(),
                "KEY_{i} 属于父进程，写它就是静默踩掉别人的配置"
            );
            assert!(
                get(&ops, &format!("GIT_CONFIG_VALUE_{i}")).is_none(),
                "VALUE_{i} 属于父进程"
            );
        }

        // 我的两条落在 KEY_3 / KEY_4，而且真的能按配置名读回来
        let user_key = format!("credential.{BASE}.username");
        assert_eq!(get(&ops, "GIT_CONFIG_KEY_3"), Some(user_key.as_str()));
        assert_eq!(cfg_get(&ops, &user_key), Some("tckm.paxc"));
        assert_eq!(cfg_get(&ops, "credential.interactive"), Some("false"));
    }

    /// ⚠️ **继承计数非法 / 不存在 ⇒ 当 0**（不让一个脏 env 把整组废掉）。
    ///
    /// `GIT_CONFIG_COUNT=abc` 这种值如果被原样拼进去，git 会
    /// `fatal: unable to parse command-line config` —— 一 push 就挂，
    /// 而原因在一个跟 git 毫无关系的环境变量上。
    #[test]
    fn inherited_zero_is_the_default_shape() {
        let ops = git_identity_ops(Some("pax"), None, Some("tckm.paxc"), Some(BASE), 0);
        assert_eq!(get(&ops, "GIT_CONFIG_COUNT"), Some("2"));
        let user_key = format!("credential.{BASE}.username");
        assert_eq!(get(&ops, "GIT_CONFIG_KEY_0"), Some(user_key.as_str()));
    }

    /// ⭐⭐ **`GIT_CONFIG_COUNT` 必须跟 `KEY_n`/`VALUE_n` 一起注**。
    ///
    /// 丢了 COUNT 整串被 git 当垃圾**静默忽略**，回落别人。
    /// 这个口子 2026-11-25 实测复现过，所以这里把三者**配对**断言。
    #[test]
    fn count_matches_the_number_of_pairs() {
        let ops = git_identity_ops(Some("pax"), None, Some("tckm.paxc"), Some(BASE), 0);
        let n: usize = get(&ops, "GIT_CONFIG_COUNT")
            .expect("必须注 COUNT")
            .parse()
            .expect("COUNT 必须是数字");
        assert_eq!(n, 2, "host 段 username + interactive 两对");
        for i in 0..n {
            assert!(
                get(&ops, &format!("GIT_CONFIG_KEY_{i}")).is_some(),
                "缺 KEY_{i}"
            );
            assert!(
                get(&ops, &format!("GIT_CONFIG_VALUE_{i}")).is_some(),
                "缺 VALUE_{i} ⇒ 整串会静默失效"
            );
        }
        assert!(
            get(&ops, &format!("GIT_CONFIG_KEY_{n}")).is_none(),
            "COUNT 之外不该再多注（否则 count 和实际条数对不上）"
        );
    }
}

#[cfg(test)]
mod notify_after_args_tests {
    use super::{notify_after_from_args, BASH_DEFAULT_NOTIFY_AFTER};
    use serde_json::json;
    use std::time::Duration;

    fn default_dur() -> Option<Duration> {
        Some(Duration::from_secs(BASH_DEFAULT_NOTIFY_AFTER))
    }

    /// ⭐ 不给 ⇒ 默认 600 秒（**开着**）。
    ///
    /// ⚠️ 这条防「默认关掉」：那样能力的实际使用者是 0，而所有测试都绿。
    #[test]
    fn missing_key_falls_back_to_the_default_which_is_on() {
        assert_eq!(notify_after_from_args(&json!({})), default_dur());
        assert_eq!(
            notify_after_from_args(&json!({ "background": true })),
            default_dur()
        );
    }

    /// ⭐ `null` ⇒ **关掉**。
    ///
    /// ## ⚠️ 这是整个开关能不能用的判据
    ///
    /// `null` 和「没给」在 JSON 上是两件事，但 `unwrap_or` 系的方法会把它们
    /// 当成同一件 ⇒ agent **永远关不掉**提醒（想关只能不给，而不给就是开）。
    #[test]
    fn null_turns_it_off() {
        assert_eq!(
            notify_after_from_args(&json!({ "notify_after_secs": null })),
            None,
            "⚠️ `null` 被当成了「没给」—— 那 agent 就没法关掉提醒"
        );
    }

    /// ⭐ `0` 也是关掉，不是「立刻叫」。
    ///
    /// ⚠️ 0 秒阈值 = 每拍都命中。当成「立刻叫」的话，agent 写 0 想关掉，
    /// 实际结果是**立刻被叫一次**；而 oneshot 让这件事看起来还挺像
    /// 「关掉了」（只叫一次）—— 更难查。
    #[test]
    fn zero_turns_it_off_too() {
        assert_eq!(
            notify_after_from_args(&json!({ "notify_after_secs": 0 })),
            None,
            "⚠️ `0` 被当成了阈值 0 秒 —— 那等于每拍都命中，不是关掉"
        );
    }

    /// 正整数就是它自己。
    #[test]
    fn a_positive_integer_is_used_as_is() {
        assert_eq!(
            notify_after_from_args(&json!({ "notify_after_secs": 30 })),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            notify_after_from_args(&json!({ "notify_after_secs": 7200 })),
            Some(Duration::from_secs(7200))
        );
    }

    /// ⭐ 类型写歪了 ⇒ 落回默认（**开着**），不报错。
    ///
    /// ## ⚠️ 为什么是「开着」那一侧
    ///
    /// bash 是逃生舱，参数填歪不该让命令起不来。而两个失败方向里：
    ///
    /// - 落回「开着」⇒ 最坏是多提醒一次（可恢复）
    /// - 落回「关掉」⇒ 任务永远没人叫（**静默失效**，没人发现）
    ///
    /// ⇒ 选可恢复的那个。
    #[test]
    fn a_wrong_type_falls_back_to_the_default_not_off() {
        for weird in [
            json!({ "notify_after_secs": "600" }),
            json!({ "notify_after_secs": -1 }),
            json!({ "notify_after_secs": 1.5 }),
            json!({ "notify_after_secs": true }),
        ] {
            assert_eq!(
                notify_after_from_args(&weird),
                default_dur(),
                "写歪的值 {weird} 该落回默认（开着），而不是关掉 —— \
                 落回关掉的话任务永远没人叫，且没有任何症状"
            );
        }
    }

    /// 默认值必须还是 600 —— 这个数变了两处（schema / 解析）会一起变，
    /// 但**这条测试钉的是「它没被随手改成别的数」**。
    #[test]
    fn the_default_is_still_600_seconds() {
        assert_eq!(
            BASH_DEFAULT_NOTIFY_AFTER, 600,
            "煊 11-19 拍的是 600 秒。真要改，连着 issue #692 一起改。"
        );
    }
}

#[cfg(test)]
mod spawn_stdin_gate_tests {
    /// 读本文件源码（运行时读 —— `include_str!` 会把自己也嵌进去，
    /// 于是这个测试里的样例字符串也成了「代码」，自己干扰自己）。
    fn this_file() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/fs_tools.rs"))
            .expect("读不到自己 —— 闸门失效")
    }

    /// 只要生产代码那半 —— 第一个 `#[cfg(test)]` 之前。
    ///
    /// ## ⚠️ 为什么必须截断
    ///
    /// 本文件末尾的测试里有**样例字符串**，里面写着 `Command::new(...)` 和
    /// `.spawn()`（就是下面那两条自检用的）。不截的话闸门会把它们当成
    /// 真的 spawn 点报错 —— 而那种假警报会让人直接把闸门关掉。
    fn production_code(src: &str) -> String {
        match src.find("#[cfg(test)]") {
            Some(i) => src[..i].to_string(),
            None => src.to_string(),
        }
    }

    /// 把源码里的**注释行**去掉（注释里写 `Command::new` 是常有的事）。
    ///
    /// ## ⚠️ 保留**原始行号**
    ///
    /// 返回 `(原始行号, 内容)`。不留行号的话，报出来的是「去掉注释后的第 N 行」，
    /// 而那个 N **在编辑器里跳不到** —— 报错的人按行号找到的是一段无关代码，
    /// 然后就会开始怀疑闸门在瞎报。（这个坑我自己踩了一次才改的。）
    fn strip_comments(src: &str) -> Vec<(usize, String)> {
        src.lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().starts_with("//"))
            .map(|(i, l)| (i + 1, l.to_string()))
            .collect()
    }

    /// 找每一条 `Command::new(...) → ... → .spawn()` 的构造链，
    /// 返回 `(起始行号, 链里有没有 .stdin(`。
    ///
    /// ## ⚠️ 判据是「链」不是「文件」
    ///
    /// 只要文件里出现过一次 `.stdin(` 就过的话，**修好一处、漏掉另一处也会绿**。
    /// 而漏一处 = 只有一半形态（前台 / 后台）的命令会挂，恰好是最难发现的形态。
    fn spawn_chains(lines: &[(usize, String)]) -> Vec<(usize, bool)> {
        let mut out: Vec<(usize, bool)> = Vec::new();
        let mut chain: Option<(usize, bool)> = None;

        for (lineno, raw) in lines {
            let t = raw.trim();

            // 已经在一条链里：只找 `.stdin(` 和终点 `.spawn(`
            if let Some((start, has_stdin)) = chain {
                let mut has = has_stdin;
                if t.contains(".stdin(") {
                    has = true;
                }
                if t.contains(".spawn(") {
                    out.push((start, has));
                    chain = None;
                } else {
                    chain = Some((start, has));
                }
                continue;
            }

            // 开一条新链
            if t.contains("Command::new(") {
                chain = Some((*lineno, t.contains(".stdin(")));
            }
        }

        // 扫到文件尾还没见到 `.spawn(` 的链 —— 不报：那可能是别的用途
        // （`Command::new(...).output()` 走的是另一条路，`.output()` 内部
        //  已经把 stdin 设成 null 了，不需要我们管）。
        out
    }

    /// ⭐⭐ **每一处 spawn 都必须设 stdin**（issue #709）。
    ///
    /// ## 为什么这条闸门是**唯一可靠**的那一半
    ///
    /// 配对的行为测试（`a_command_reading_stdin_gets_eof_immediately`）
    /// 在「跑测试的进程 stdin 本身就是 EOF」时会**假绿** —— 这是实测过的：
    /// 把两处 `.stdin(stdin_eof())` 全删掉，那条测试照样通过（本机）。
    ///
    /// ⇒ 那条守「真机上管用」，这条守「**代码里写了**」。两条各守一半。
    #[test]
    fn every_spawn_sets_stdin() {
        let src = production_code(&this_file());
        let lines = strip_comments(&src);
        let chains = spawn_chains(&lines);

        assert!(
            chains.len() >= 2,
            "只找到 {} 条 `Command::new → .spawn()` 链，但生产路径至少有两条\
             （前台 tokio / 后台 std）—— 扫描逻辑可能失效了，先修闸门本身。",
            chains.len()
        );

        let missing: Vec<usize> = chains
            .iter()
            .filter(|(_, has)| !has)
            .map(|(line, _)| *line)
            .collect();

        assert!(
            missing.is_empty(),
            "⚠️ 这些 spawn 点没设 stdin（`fs_tools.rs` 第 {missing:?} 行开头）——\n\
             子进程会**继承父进程的 stdin**。如果 legion 从终端启动，\n\
             那个 stdin 是开着等输入的控制台 ⇒ 一条缺必选参数的命令\n\
             （比如 pwsh 里裸写 `echo`）会静默挂到超时：\n\
             一条 1 秒的命令跑 96 秒，而且 exitCode 0、ok: true。\n\
             \n\
             修法：那条构造链上加 `.stdin(stdin_eof())`。\n\
             ⚠️ 两个 spawn 点都要 —— 漏一处只是一半形态会挂，更难查。"
        );
    }

    /// 闸门自己得是**活的** —— 造违规 / 合规两段，看它判得对不对。
    ///
    /// ## ⚠️ 为什么这条不能省
    ///
    /// 扫描类闸门最容易病的地方是「扫了几千行、报通过」—— 锚点写错、
    /// 或者压根没匹配上。那样它看着在工作，实际一条都没守。
    /// （#63 踩过：正则锚了行首 ⇒ 一行多声明的 CSS 全漏掉 ⇒ 报「✅ 通过」。）
    #[test]
    fn the_stdin_gate_actually_rejects_a_missing_stdin() {
        // 违规：有 Command::new、有 .spawn()、中间没有 .stdin(
        let bad = "    let mut cmd = Command::new(\"sh\");\n\
                       cmd.arg(\"-c\").arg(\"echo\");\n\
                       cmd.stdout(Stdio::piped());\n\
                       let child = cmd.spawn().unwrap();";
        let chains = spawn_chains(&strip_comments(bad));
        assert_eq!(chains.len(), 1, "扫描逻辑没找到那条链");
        assert!(
            !chains[0].1,
            "⚠️ 闸门瞎了 —— 违规代码被判成「有 stdin」。这种闸门比没有更糟：\
             它会给出一份假的安心。"
        );

        // 合规：同一段，加上 .stdin(
        let good = "    let mut cmd = Command::new(\"sh\");\n\
                        cmd.arg(\"-c\").arg(\"echo\");\n\
                        cmd.stdin(Stdio::null());\n\
                        cmd.stdout(Stdio::piped());\n\
                        let child = cmd.spawn().unwrap();";
        let chains = spawn_chains(&strip_comments(good));
        assert_eq!(chains.len(), 1);
        assert!(chains[0].1, "闸门把合规代码判成不合规了");
    }

    /// 注释里写 `Command::new` **不该**被当成 spawn 点。
    ///
    /// ⚠️ 本文件里全是这类注释（「为什么用 std 不用 tokio」）。
    /// 不跳过的话闸门会对着解释报「这里没设 stdin」—— 那种噪音
    /// 会让人把闸门关掉，而关掉之后就什么都不守了。
    #[test]
    fn comments_mentioning_command_new_are_ignored() {
        let src = "    // 这里用 Command::new 而不是别的\n\
                       /// doc 里也提 Command::new\n\
                       let mut cmd = Command::new(\"sh\");\n\
                       cmd.stdin(Stdio::null());\n\
                       let c = cmd.spawn().unwrap();";
        let chains = spawn_chains(&strip_comments(src));
        assert_eq!(
            chains.len(),
            1,
            "注释里的 `Command::new` 被当成 spawn 点了 —— 闸门会报假警"
        );
        assert!(chains[0].1);
    }

    /// ⭐ `stdin_eof()` 的实现必须真的是 `Stdio::null()`。
    ///
    /// ## 为什么这条值得单独钉
    ///
    /// 「关掉 stdin」有几种写法，其中 `Stdio::inherit()` 看起来也像
    /// 「明确指定了」，但**它恰恰是这个 bug 本身**（继承父进程的控制台）。
    ///
    /// ⚠️ 不能靠 `format!("{:?}", ...)` 比 —— `Stdio` 的 Debug 是
    /// `Stdio { .. }`，`null()` 和 `inherit()` 打出来一模一样（实测）。
    /// 所以只能看源码。
    #[test]
    fn stdin_eof_is_really_null_not_inherit() {
        let src = production_code(&this_file());
        let i = src
            .find("fn stdin_eof()")
            .expect("找不到 `stdin_eof` —— 函数被改名了？闸门要跟着改");
        let body = &src[i..];
        let body = &body[..body.find('}').expect("函数体没闭合")];

        assert!(
            body.contains("Stdio::null()"),
            "`stdin_eof()` 的实现不是 `Stdio::null()`。函数体：{body}"
        );
        assert!(
            !body.contains("Stdio::inherit()"),
            "⚠️ `stdin_eof()` 变成了 `inherit` —— 那就是 issue #709 的 bug 本身：\
             子进程继承父进程的控制台，缺必选参数的命令会静默挂到超时。函数体：{body}"
        );
    }
}

#[cfg(test)]
mod secret_refs_tests {
    //! `${secret:名字}` 展开（issue #825）。
    //!
    //! ## 两类判据分开测，别混
    //!
    //! | 层 | 测什么 | 它管不着什么 |
    //! |---|---|---|
    //! | [`expand_with`]（纯函数） | 扫描 / 替换 / 报错聚合 / 未闭合 | 不知道「谁是主人」 |
    //! | [`expand_secret_refs_with`]（假目录树） | 归属 / 公共层 / 跨 agent | 文本形状 |
    //!
    //! 端到端那条（真 spawn、子进程真收到值）在 `crates/legion-ides/tests/fs_tools.rs`
    //! —— 只有它在验「调用点接上了」。

    use super::{expand_secret_refs_with, expand_with};
    use legion_core::paths::Roots;
    use std::cell::Cell;
    use std::path::{Path, PathBuf};

    /// 假目录树 + **自动清理**。
    ///
    /// ⚠️ 不清理的话 `temp_dir` 会攒垃圾 —— `paths.rs` 已经为这个付过一次
    /// 代价（攒下 58 个 `legion-test-home-*`）。
    struct FakeRoots {
        base: PathBuf,
        roots: Roots,
    }

    impl Drop for FakeRoots {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    /// 造一棵假的目录树：公共层 + 任意几个 agent 房间。
    ///
    /// ⚠️ 这里拼的 `profile(x)/secrets` 是**平台布局**（跟
    /// `secrets::resolve_with_roots` 里同一处拼法）。布局变了，这里要跟着变 ——
    /// 但它没有第二个可选事实源可用，只能照抄。
    fn fake_roots(tag: &str, agents: &[&str]) -> FakeRoots {
        let base = std::env::temp_dir().join(format!("legion-825-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let roots = Roots::from_home(&base);
        std::fs::create_dir_all(roots.secrets()).unwrap();
        for a in agents {
            std::fs::create_dir_all(roots.profile(a).join("secrets")).unwrap();
        }
        FakeRoots { base, roots }
    }

    fn put(dir: &Path, name: &str, value: &str) {
        legion_core::secrets::write_to(dir, name, value).unwrap();
    }

    // ── 纯函数层：扫描 / 替换 / 报错 ──

    /// 没有引用 ⇒ 原样，且**解析器一次都不调**。
    ///
    /// 守的是「不打断现有用法」：绝大多数 bash 命令里没有这个语法，
    /// 它们不该多一次文件系统探测，更不该因为 secret 系统出问题而失败。
    #[test]
    fn 没有引用时原样返回且不碰解析器() {
        let calls = Cell::new(0);
        let got = expand_with("echo hi && ls -la | grep x", |_| {
            calls.set(calls.get() + 1);
            Ok("不该被调用".to_string())
        })
        .expect("没有引用不该失败");
        assert_eq!(got, "echo hi && ls -la | grep x");
        assert_eq!(calls.get(), 0, "命令里没有引子，却调了解析器");
    }

    /// 单个引用被替换，前后文本原样保留。
    #[test]
    fn 单个引用被替换且保留前后文本() {
        let got = expand_with(
            "curl -H 'Authorization: token ${secret:gitea}' https://x",
            |n| {
                assert_eq!(n, "gitea", "传进来的名字不对");
                Ok("REAL".to_string())
            },
        )
        .unwrap();
        assert_eq!(got, "curl -H 'Authorization: token REAL' https://x");
    }

    /// 多个引用**都要**换 —— 不能只换第一个。
    #[test]
    fn 多个引用都被替换() {
        let got = expand_with("a=${secret:one} b=${secret:two}", |n| Ok(format!("<{n}>"))).unwrap();
        assert_eq!(got, "a=<one> b=<two>");
    }

    /// ⭐ 多个失败**一次列全**。
    ///
    /// 只报第一个的话，agent 得试错三轮才改完，而每轮都是一次工具调用。
    #[test]
    fn 多个失败一次报全() {
        let errs = expand_with("${secret:aaa} ${secret:bbb}", |n| {
            Err(format!("找不到 {n}"))
        })
        .unwrap_err();
        assert_eq!(
            errs.len(),
            2,
            "两个都失败了却只报 {} 条：{errs:?}",
            errs.len()
        );
        assert!(errs[0].contains("aaa"), "{errs:?}");
        assert!(errs[1].contains("bbb"), "{errs:?}");
    }

    /// 未闭合 ⇒ 报错，**不静默把 `${secret:` 丢给 shell**。
    ///
    /// 丢给 shell 的话 bash 会报 `bad substitution` —— 那个报错里没有
    /// 「是 legion 的语法写错了」这层信息，agent 会去查 shell 方言。
    #[test]
    fn 未闭合的引用报错() {
        let errs = expand_with("echo ${secret:gitea", |_| Ok("X".to_string())).unwrap_err();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("gitea"), "要说清是哪一段：{errs:?}");
        assert!(errs[0].contains('}'), "要告诉它缺了 `}}`：{errs:?}");
    }

    // ── 归属层（假目录树）──

    /// ⭐ 正向：私有层有 ⇒ 用私有那份，**不因公共层也有而改变**。
    #[test]
    fn 私有层命中就用私有那份() {
        let f = fake_roots("private", &["t2"]);
        put(&f.roots.profile("t2").join("secrets"), "gitea", "MINE");
        put(&f.roots.secrets(), "gitea", "PUBLIC");

        let got = expand_secret_refs_with("echo ${secret:gitea}", Some("t2"), &f.roots).unwrap();
        assert_eq!(got, "echo MINE", "私有层有一份，就不该拿公共的");
    }

    /// ⭐⭐ **负向（#825 的核心判据）：只有公共层有 ⇒ 报错，不许兜底。**
    ///
    /// 这正是 2026-11-21 那次事故的直接防线：公共层那份是别人的 token，
    /// 静默用上去 = 借身份。
    #[test]
    fn 只有公共层有就报错不兜底() {
        let f = fake_roots("public-only", &["t2"]);
        put(&f.roots.secrets(), "shared", "NOT-YOURS");

        let errs = expand_secret_refs_with("echo ${secret:shared}", Some("t2"), &f.roots)
            .expect_err("只有公共层有，A 语义下必须报错");
        let all = errs.join("\n");
        assert!(all.contains("公共层"), "要说清「只有公共层有」：{all}");
        assert!(
            !all.contains("NOT-YOURS"),
            "⚠️ 报错里**绝不能**把公共层的值打出来：{all}"
        );
    }

    /// 两层都没有 ⇒ 报错（而不是把 `${secret:x}` 原样交给 shell）。
    #[test]
    fn 两层都没有就报错() {
        let f = fake_roots("none", &["t2"]);
        let errs =
            expand_secret_refs_with("echo ${secret:nope}", Some("t2"), &f.roots).unwrap_err();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("nope"), "{errs:?}");
    }

    /// ⭐ **不许借别人的**：名字只在 t1 的房间里。
    ///
    /// 两条判据：① 报错；② 报错里**不能有 t1 的值** ——
    /// 错误信息也是一条泄漏面，而且它会被 agent 原样转述给用户。
    #[test]
    fn 别人房间里的不许读() {
        let f = fake_roots("other-agent", &["t1", "t2"]);
        put(
            &f.roots.profile("t1").join("secrets"),
            "only-t1",
            "T1-SECRET",
        );

        let errs = expand_secret_refs_with("echo ${secret:only-t1}", Some("t2"), &f.roots)
            .expect_err("t2 不该读得到 t1 的");
        let all = errs.join("\n");
        assert!(
            !all.contains("T1-SECRET"),
            "⚠️ 报错把 t1 的值打印出来了：{all}"
        );
        assert!(
            all.contains("t1"),
            "该提示「它在 t1 那儿」，否则人会跑去公共层写一份：{all}"
        );
    }

    /// 没身份 + 用了引用 ⇒ 报错。**不许退回根域**（那等于读公共层冒充自己）。
    #[test]
    fn 没身份时用引用就报错() {
        let f = fake_roots("no-agent", &[]);
        put(&f.roots.secrets(), "gitea", "PUBLIC");
        let errs = expand_secret_refs_with("echo ${secret:gitea}", None, &f.roots).unwrap_err();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].contains("不知道是谁") || errs[0].contains("没绑 agent"),
            "{errs:?}"
        );
    }

    /// 没身份 + 没用引用 ⇒ 照常（不打扰）。
    #[test]
    fn 没身份但没用引用就照常() {
        let f = fake_roots("no-agent-plain", &[]);
        let got = expand_secret_refs_with("echo hi", None, &f.roots).unwrap();
        assert_eq!(got, "echo hi");
    }
}
