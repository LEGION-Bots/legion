//! `legion_fetch` 的**执行体** —— 纯 HTTP 抓网页正文（issue #441）。
//!
//! # 分层（跟 `show_tool` / `browser_tool` 同款）
//!
//! 「抓 + 提取」的语义在 [`legion_core::fetch`]，这一层只做三件事：
//! **收参数 → 调语义层 → 包返回**（铁律 3：`legion-ides` 只翻译，不决策）。
//!
//! # ⚠️ 返回**不是 JSON** —— 这个决定值得写清楚
//!
//! 正文动辄几万字符（rust doc 181K），如果套进 `json!({"text": ...})`：
//!
//! | | 大小 | 为什么 |
//! |---|---|---|
//! | 纯文本 | 181K | 原样 |
//! | JSON 转义 | **~200K+** | 每个 `\n` 变两个字符、每个 `"` 变 `\"` |
//!
//! ⇒ 白涨 ~10% token，而 agent 读带 `\n` 转义的正文比读原样文本更吃力。
//!
//! 所以用**头部元信息 + 分隔线 + 原样正文**的文本格式：
//! 元信息那几行是结构化的、能一眼读；正文一个字节都不动。
//!
//! # ⚠️ 「不截断正文」那句话的前提，已经被落盘换掉了（2026-11-27，issue #1086）
//!
//! 这里原来写的是：
//!
//! > 截断就是替 agent 决定「你要多少」—— 而它有 `bash`（`curl | head`）、
//! > 有 `legion_browser`，判断力比这段代码强。
//!
//! 那句话在写下的当时是对的：**那时还没有落盘机制**（spill 2026-10-25 才有）。
//! 它成立的前提是「信息会丢」。
//!
//! 有了落盘，前提不成立：正文写文件、回显路径，**一个字节都没少**。
//! 这时工具决定的不是「你要多少」，是「你从哪条路拿」—— 那是工具该做的判断。
//!
//! ⇒ **不是推翻原文，是那句话的前提被换掉了。**
//!
//! 所以现在：正文超过 [`SPILL_THRESHOLD_BYTES`]（24 KiB）时 ——
//!
//! - 11 行元信息**永远完整**（`url` / `status` / `extracted` / `compression` 一个不丢）
//! - 正文回显**开头**（[`PREVIEW_HEAD_LINES`] 行 / [`PREVIEW_HEAD_BYTES`] 取先到者）
//!   —— 文档 / 论文 / API 文档的有用部分都在开头，结尾是索引、版权、附录
//! - 明说全文字节数、行数、落盘路径
//!
//! ⚠️ 仍然**不替 agent 判断内容**，三条边界不许退：
//!
//! | 情况 | 行为 |
//! |---|---|
//! | 小页（≤ 阈值） | 一个字节都不包 —— 不加任何落盘前缀 / 提示 |
//! | `extracted: false` | **不落盘、不截断**（正文本来就是空的，落个空文件只会让人白找） |
//! | 落盘失败 | 只给开头 + 明说「丢了 M 字符」，**绝不退回全量** |
//!
//! 最后一条特别记一下：退回全量是拿「不丢数据」顶掉「不炸请求」，
//! 而后者才是第一目的（#1084 里写错过一次，已撤回）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::fetch::{fetch, Fetched, Mode};

use crate::tools::platform_spec;

/// 正文超过这么多字节 ⇒ **工具自己**落盘（issue #1086）。
///
/// # ⚠️ 比 ides-core 的 spill 阈值（32 KiB）低一档是有意的
///
/// spill 是**防溢口**，是防御性编程，不是机制（煊 2026-11-26）。
/// 业务上明确有巨大返回的工具，理应自己考虑落盘回显 ——
/// 等兜底来切，切的是**尾部** 200 行，对文档来说正好是最没用的那段。
pub const SPILL_THRESHOLD_BYTES: usize = 24 * 1024;

/// 落盘后回显正文开头的**行数**上限。
pub const PREVIEW_HEAD_LINES: usize = 200;

/// 落盘后回显正文开头的**字节**上限 —— 跟行数取先到者。
///
/// 两个闸门各自管一种形状：常规段落行长 ~45 字节 ⇒ 200 行先到（约 9 KB）；
/// 压成一行的 JSON / 页面 ⇒ 字节闸门先到（16 KiB）。
/// 有它兜底，回显总量才**结构上**低于 spill 的 32 KiB，不会被二次落盘。
pub const PREVIEW_HEAD_BYTES: usize = 16 * 1024;

/// 「抓一个 URL」这个动作 —— 默认是真的 [`fetch`]。
///
/// # ⚠️ 为什么留一个注入点（照 `vision_tool` 的先例）
///
/// 端到端测试要验「参数解析 / 返回拼装 / 错误传播」，那些**都该是真的**；
/// 但真发网络请求会让测试依赖外网（慢、且会随机失败）。
/// 注入之后可以精确控制「抓到什么」，而解析和拼装仍走真代码。
type Fetcher = Arc<dyn Fn(&str, Mode) -> Result<Fetched, String> + Send + Sync>;

/// 落盘策略：**写哪儿**、**多大才写**。
///
/// 两个值都可注入（测试要能造「目录不可写」「阈值 0」两种极端），
/// 生产走 [`SPILL_THRESHOLD_BYTES`] + [`legion_core::paths::fetch_spill_root`]。
struct Spill {
    root: PathBuf,
    threshold: usize,
}

/// `legion_fetch` 的执行体。
pub struct LegionFetchTool {
    fetcher: Fetcher,
    /// `None` ⇒ 走 [`legion_core::paths::fetch_spill_root`]（延迟到调用时算，
    /// 免得在构造期读一次家目录 —— 构造可能发生在测试 / 早期启动路径上）。
    spill_root: Option<PathBuf>,
    spill_threshold: usize,
}

impl LegionFetchTool {
    /// 生产用：真的发 HTTP 请求。
    pub fn new() -> Self {
        Self {
            fetcher: Arc::new(|url, mode| fetch(url, mode).map_err(|e| e.to_string())),
            spill_root: None,
            spill_threshold: SPILL_THRESHOLD_BYTES,
        }
    }

    /// 测试用：注入假的抓取器（不碰网络）。需要的话在 `legion-ides/tests` 里用。
    #[cfg(test)]
    pub fn with_fetcher(f: Fetcher) -> Self {
        Self {
            fetcher: f,
            spill_root: None,
            spill_threshold: SPILL_THRESHOLD_BYTES,
        }
    }

    /// 落盘根换成别处 —— 测试用（生产不传，走 [`legion_core::paths::fetch_spill_root`]）。
    pub fn with_spill_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.spill_root = Some(root.into());
        self
    }

    /// 阈值换成别的 —— **只给负向验证用**（调成 0 让所有页都走落盘，
    /// 那时 `fetch_small_page_returns_verbatim` 必须红，否则它没在验真东西）。
    #[cfg(test)]
    pub fn with_spill_threshold(mut self, bytes: usize) -> Self {
        self.spill_threshold = bytes;
        self
    }
}

impl Default for LegionFetchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for LegionFetchTool {
    fn spec(&self) -> ToolSpec {
        // ⚠️ 声明只在 `PlatformToolset` 写一份，这里从它读（读不到就 panic）
        platform_spec(legion_core::domain::fetch_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = serde_json::from_str(arguments)
            .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?;

        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("缺少 url（要带 scheme，如 https://example.com/page）"))?
            .trim()
            .to_string();

        if url.is_empty() {
            anyhow::bail!("url 是空的");
        }

        // mode 缺省 = text（**空参数是正当用法**，跟 legion_theme 同款）
        let mode = match args.get("mode").and_then(|v| v.as_str()) {
            None => Mode::Text,
            // ⚠️ 未知 mode 报错而不是静默回落 —— 回落会让 agent
            //    以为自己拿到了 html 结构，其实拿到的是纯文本。
            Some(m) => Mode::parse(m).map_err(|e| anyhow::anyhow!(e.to_string()))?,
        };

        // ⚠️ 抓取是**同步阻塞**的（秒级），不能卡在 async 线程上 ——
        //    跟 `browser_tool` / `show_tool` 的 `spawn_blocking` 同款。
        let fetcher = Arc::clone(&self.fetcher);
        let got = tokio::task::spawn_blocking(move || fetcher(&url, mode))
            .await
            .map_err(|e| anyhow::anyhow!("抓取任务挂了：{e}"))?
            .map_err(|e| anyhow::anyhow!(e))?;

        // ⚠️ 拼装里可能**写文件**（落盘也是阻塞 IO）⇒ 同样别卡在 async 线程上。
        let spill_root = self.spill_root.clone();
        let threshold = self.spill_threshold;
        let rendered = tokio::task::spawn_blocking(move || {
            let spill = Spill {
                root: spill_root.unwrap_or_else(legion_core::paths::fetch_spill_root),
                threshold,
            };
            render(&got, mode, &spill)
        })
        .await
        .map_err(|e| anyhow::anyhow!("拼装返回时挂了：{e}"))?;

        Ok(rendered)
    }
}

/// 把抓取结果拼成**给 agent 看的文本**。
///
/// ⚠️ 这个函数的形状就是本文件最上面那段注释说的：头部结构化、正文原样。
/// 正文大小超过 `spill.threshold` 时才走落盘（[`render_spilled`]）。
fn render(f: &Fetched, mode: Mode, spill: &Spill) -> String {
    let mut s = String::with_capacity(f.body.len().min(spill.threshold) + 512);

    s.push_str(&format!("url: {}\n", f.url));
    s.push_str(&format!("status: {}\n", f.status));
    s.push_str(&format!("title: {}\n", opt(&f.title)));
    s.push_str(&format!("byline: {}\n", opt(&f.byline)));
    s.push_str(&format!("site_name: {}\n", opt(&f.site_name)));
    s.push_str(&format!("excerpt: {}\n", opt(&f.excerpt)));
    s.push_str(&format!(
        "mode: {}\n",
        if mode == Mode::Html { "html" } else { "text" }
    ));
    s.push_str(&format!("extracted: {}\n", f.extracted));
    s.push_str(&format!("raw_chars: {}\n", f.raw_chars));
    s.push_str(&format!("content_chars: {}\n", f.content_chars));
    s.push_str(&format!("compression: {:.2}%\n", f.compression() * 100.0));

    // ⚠️ 失败时**明说**，别让 agent 从「正文是空的」去猜。
    //
    //    这正是煊 2026-11-13 的判据：识别不出来就**坦诚相告**，
    //    agent 自己会想办法用 curl 或者 browser 截图来看。
    //    **不替它 fallback** —— 回退到「原始 HTML 去标签」把
    //    「我抽失败了」伪装成「这就是正文」，那是静默失效。
    //
    //    ⚠️ 这一支**不落盘也不截断**（#1086 §5 的负向判据）：
    //       正文本来就是空的，落一个空文件只会让人白找。
    if !f.extracted {
        s.push_str(
            "\n⚠️ extracted: false —— **这页没抽出正文**。\
             \n可能原因：① SPA（前端渲染，HTML 里本来就没内容）② 要登录\
             ③ 反爬拦截页 ④ 这页真的没有正文（纯图片 / 纯列表）。\
             \n下一步建议：换 `legion_browser` 打开它（能跑 JS、能截图），\
             或者用 `bash` 的 `curl` 看原始 HTML 判断是不是被拦了。\
             \n**不要替这页编内容。**\n",
        );
        return s;
    }

    // 压缩率低于 1% 的提醒。
    //
    // ⚠️ 这是**提醒**不是**判定** —— 我们不知道这页该有多少内容，
    //    只知道「抽出来的东西只占原始 HTML 的百分之零点几」。
    //    实测 GitHub 仓库首页就是 0.5%（320KB → 1.5K），抽到的只是 README 一段。
    if f.compression() < 0.01 {
        s.push_str(
            "\n⚠️ compression < 1% —— 正文相对原始 HTML 非常小。\
             这页大概是**导航 / 列表堆出来的**（GitHub 仓库首页实测 0.5%），\
             你拿到的可能只是其中一小段。需要更多内容的话，\
             用 `mode: \"html\"` 再抓一次，或者换 `legion_browser`。\n",
        );
    }

    // ── 分流：小页原样，大页自己落盘 ──
    //
    // ⚠️ 小页**一个字节都不许包**：不加 `body_path`、不加「已落盘」提示。
    //    随手编出来的提示会让「小页」和「大页」在文本上长得像，
    //    agent 下次就得先检查有没有落盘提示才知道自己拿到了什么。
    if f.body.len() <= spill.threshold {
        s.push_str("\n--- 正文 ---\n\n");
        s.push_str(&f.body);
        return s;
    }

    render_spilled(&mut s, f, spill);
    s
}

fn opt(v: &Option<String>) -> String {
    match v {
        Some(x) => x.clone(),
        None => "（无）".to_string(),
    }
}

/// 正文超阈值时的那一半：**先落盘，再回显开头**。
///
/// 落盘成功 ⇒ 三条硬信息（全文多大、写在哪、这里给了多少）；
/// 落盘失败 ⇒ 只给开头 + **明说丢了多少**，绝不退回全量。
fn render_spilled(s: &mut String, f: &Fetched, spill: &Spill) {
    let total_bytes = f.body.len();
    let total_lines = f.body.lines().count();
    let p = head_preview(&f.body);
    let rest_bytes = total_bytes - p.bytes;
    let rest_lines = total_lines.saturating_sub(p.lines);

    // ⚠️ 大小写在**尝试落盘之前**：写失败了，这两个数也还是真的。
    s.push_str(&format!("body_bytes: {total_bytes}\n"));
    s.push_str(&format!("body_lines: {total_lines}\n"));

    match write_spill(&spill.root, f) {
        Ok(path) => {
            s.push_str(&format!("body_path: {}\n", path.display()));
            s.push_str(&format!(
                "body_shown: 开头 {} 行 / {} 字节（{:.1}%）\n",
                p.lines,
                p.bytes,
                p.bytes as f64 / total_bytes as f64 * 100.0
            ));
            s.push_str("\n--- 正文（开头，全文在 body_path） ---\n\n");
            s.push_str(&p.text);
            if rest_bytes > 0 {
                s.push_str(&format!(
                    "\n⋯（还有 {rest_lines} 行 / {rest_bytes} 字节没显示 —— \
                     用 `read` 打开上面的 body_path 看全量）⋯\n"
                ));
            }
        }
        Err(e) => {
            let rest_chars = f.body.chars().count() - p.text.chars().count();
            s.push_str(&format!(
                "⚠️ 全文没写出去（{e}）—— 这里只有开头，\
                 丢了 {rest_chars} 字符 / {rest_bytes} 字节，没别的副本\n"
            ));
            s.push_str("\n--- 正文（只有开头，后面的没拿到） ---\n\n");
            s.push_str(&p.text);
        }
    }
}

/// 正文开头的一小段 —— 行数与字节取先到者。
struct Preview {
    text: String,
    lines: usize,
    bytes: usize,
}

fn head_preview(body: &str) -> Preview {
    let mut text = String::new();
    let mut lines = 0usize;

    // `split_inclusive` 保证每片都是完整的字符序列（不会切在 UTF-8 中间），
    // 而且每片至少覆盖一行 —— 所以片数就是行数（尾行没换行也算一行）。
    for piece in body.split_inclusive('\n') {
        if lines >= PREVIEW_HEAD_LINES || text.len() + piece.len() > PREVIEW_HEAD_BYTES {
            break;
        }
        text.push_str(piece);
        lines += 1;
    }

    // 第一行就比字节上限还长（压成一行的 JSON / 长段落）⇒ 按 char 边界硬切。
    if lines == 0 && !body.is_empty() {
        let mut cut = PREVIEW_HEAD_BYTES.min(body.len());
        while cut > 0 && !body.is_char_boundary(cut) {
            cut -= 1;
        }
        text.push_str(&body[..cut]);
        lines = text.lines().count();
    }

    let bytes = text.len();
    Preview { text, bytes, lines }
}

/// 把正文原样写进落盘目录，返回路径。
///
/// ⚠️ 文件名 = 毫秒时间戳 + **进程内序号** + 正文哈希。
///
/// 前两版都试过，都被 `two_spills_of_the_same_body_do_not_collide` 抓了：
/// ① 只用毫秒 ⇒ 同一毫秒内两次抓同一个页面直接撞；
/// ② 毫秒 + 正文哈希 ⇒ 那个测试自己就是「同一毫秒 + 同一个 body」，照样撞。
/// ⇒ 加一个进程内自增序号，**同进程内结构上不可能重复**。
/// 跨进程时毫秒/序号可能相同，但那时正文哈希也相同 ⇒ 覆盖的是同一份内容，无害。
fn write_spill(root: &Path, f: &Fetched) -> std::result::Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    std::fs::create_dir_all(root).map_err(|e| format!("建目录 {} 失败：{e}", root.display()))?;

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    f.body.hash(&mut hasher);
    let tag = hasher.finish();
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = root.join(format!("fetch-{ms}-{seq:04}-{tag:016x}.txt"));

    std::fs::write(&path, &f.body).map_err(|e| format!("写 {} 失败：{e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetched(extracted: bool, body: &str, raw_chars: usize) -> Fetched {
        Fetched {
            url: "https://example.com/p".to_string(),
            status: 200,
            title: Some("示例标题".to_string()),
            byline: None,
            site_name: Some("Example".to_string()),
            excerpt: Some("摘要".to_string()),
            body: body.to_string(),
            extracted,
            raw_chars,
            content_chars: body.chars().count(),
        }
    }

    /// 永不落盘（阈值极大）—— 给「老行为」那批测试用。
    fn no_spill() -> Spill {
        Spill {
            root: PathBuf::from("/nonexistent-never-used"),
            threshold: usize::MAX,
        }
    }

    fn spill_at(dir: &Path) -> Spill {
        Spill {
            root: dir.to_path_buf(),
            threshold: SPILL_THRESHOLD_BYTES,
        }
    }

    /// 一个大到必然落盘的页面：每行 `x` 重复，行长固定，便于算行数。
    fn big_body(lines: usize, line_len: usize) -> String {
        let mut s = String::with_capacity(lines * (line_len + 1));
        for i in 0..lines {
            s.push_str(&format!("{:0width$}\n", i, width = line_len));
        }
        s
    }

    // ─────────── 头部元信息 + 小页原样 ───────────

    /// 头部元信息该有的都有，且正文**原样**跟在分隔线后面。
    #[test]
    fn render_puts_body_verbatim_after_separator() {
        let f = fetched(true, "第一段\n\n第二段", 1000);
        let out = render(&f, Mode::Text, &no_spill());

        assert!(out.contains("url: https://example.com/p"));
        assert!(out.contains("extracted: true"));
        assert!(out.contains("raw_chars: 1000"));
        assert!(out.contains("content_chars: 8"));
        // ⚠️ 正文一个字符都不能被转义 —— 这是不用 JSON 的全部理由
        assert!(out.ends_with("第一段\n\n第二段"), "正文要原样收尾：{out:?}");
    }

    /// ⭐ #1086 §5 正向判据：小页**一个字节都不许包**。
    ///
    /// 不落盘、不给路径、不给「已落盘」提示 —— 连 `body_bytes` 这种
    /// 「顺手报一下大小」也不许：那会让两种返回长得像。
    #[test]
    fn fetch_small_page_returns_verbatim() {
        let dir = tempdir();
        let body = "小页正文\n第二行";
        let out = render(&fetched(true, body, 500), Mode::Text, &spill_at(&dir));

        assert!(out.ends_with(body), "小页正文必须原样收尾：{out:?}");
        for banned in ["body_path", "body_bytes", "body_lines", "已落盘", "落盘"] {
            assert!(!out.contains(banned), "小页不该出现 {banned:?}：{out}");
        }
        // 目录都不该被建出来 —— 「决定不落盘」要落在副作用上，不只是文案上
        assert!(!dir.exists(), "小页不该建落盘目录：{}", dir.display());
    }

    /// `None` 显示成「（无）」，不是空 —— 空会让人以为是空字符串。
    #[test]
    fn render_shows_none_explicitly() {
        let out = render(&fetched(true, "x", 10), Mode::Text, &no_spill());
        assert!(out.contains("byline: （无）"), "{out}");
    }

    /// ⭐ 关键回归：抽不到正文时**明说**，且不给任何「替身内容」。
    #[test]
    fn render_shouts_when_extraction_failed() {
        let out = render(&fetched(false, "", 5000), Mode::Text, &no_spill());

        assert!(out.contains("extracted: false"), "{out}");
        assert!(out.contains("没抽出正文"), "{out}");
        // 要给出下一步，而不是只说「失败了」
        assert!(out.contains("legion_browser"), "{out}");
        // ⚠️ 不许悄悄拿原始 HTML 顶替
        assert!(out.contains("不要替这页编内容"), "{out}");
    }

    /// ⭐ #1086 §5 负向判据：`extracted: false` 时**不落盘、不截断**。
    ///
    /// 正文本来就是空的，落一个空文件只会让 agent 白找一趟。
    ///
    /// ⚠️ 这条用的是**合成**的非空 body：生产上 `extracted == false` ⇒ body 恒为空串
    /// （`fetch.rs:109` 写明的不变量），那种情况下「不落盘」由大小闸门顺手满足，
    /// 验的是空气。这条守的是**代码里那条早退** —— 将来谁把「抽失败就回退原始 HTML」
    /// 那套加回来，body 就不再是空的，那时它会真红。
    #[test]
    fn extraction_failure_never_spills_even_when_body_is_big() {
        let dir = tempdir();
        // 阈值调成 0 ⇒ 「大小」这一维全部满足落盘条件，只能靠 extracted 早退拦住
        let spill = Spill {
            root: dir.clone(),
            threshold: 0,
        };
        let body = big_body(1000, 60);
        let out = render(&fetched(false, &body, 5000), Mode::Text, &spill);

        assert!(out.contains("没抽出正文"), "{out}");
        assert!(!out.contains("body_path"), "抽失败不该给落盘路径：{out}");
        assert!(!dir.exists(), "抽失败不该建目录：{}", dir.display());
        // 也不许把这段 body 悄悄吐出来 —— 那正是「抽失败就回退原始 HTML」那个坑
        // （把「我没抽到」伪装成「这就是正文」）
        assert!(!out.contains(&body), "抽失败不该把正文吐出来：{out:?}");
    }

    /// 低压缩率要提醒（GitHub 那种 0.5%），但**不拦**。
    #[test]
    fn render_warns_on_suspiciously_low_compression() {
        let out = render(
            &fetched(true, &"x".repeat(1565), 320_264),
            Mode::Text,
            &no_spill(),
        );
        assert!(out.contains("compression < 1%"), "{out}");
    }

    /// 正常压缩率（MDN 那种 13.5%）不该响警报。
    #[test]
    fn render_is_quiet_on_healthy_compression() {
        let out = render(
            &fetched(true, &"x".repeat(27_254), 201_273),
            Mode::Text,
            &no_spill(),
        );
        assert!(!out.contains("compression < 1%"), "{out}");
    }

    // ─────────── 大页：自己落盘 + 回显开头（#1086）───────────

    /// ⭐⭐ #1086 §5 正向判据：大页**元信息全在、正文开头在、有路径、总量 < 32 KiB**。
    ///
    /// 32 KiB 是 ides-core 的 spill 阈值 —— 回显必须结构上低于它，
    /// 否则白落一次盘还会被兜底再切一遍（这次切的是尾巴，等于两头的坑都踩）。
    #[test]
    fn fetch_big_page_keeps_metadata_and_spills_body() {
        let dir = tempdir();
        let body = big_body(1000, 60); // ~61 KB，超过 24 KiB 阈值
        let f = fetched(true, &body, 400_000);

        let out = render(&f, Mode::Text, &spill_at(&dir));

        // ① 元信息一条不少
        assert!(out.contains("url: https://example.com/p"), "{out}");
        assert!(out.contains("status: 200"), "{out}");
        assert!(out.contains("extracted: true"), "{out}");
        assert!(
            out.contains(&format!("compression: {:.2}%", f.compression() * 100.0)),
            "{out}"
        );

        // ② 正文**开头**在（不是结尾）
        assert!(out.contains("0000000000"), "开头第一行必须在：{out}");
        assert!(
            !out.contains(&format!("{:0width$}", 999, width = 60)),
            "最后一行不该出现在回显里（那是尾部窗口的行为）：{out}"
        );

        // ③ 有路径，且文件真的存在、内容一个字节没少
        let path = body_path_from(&out);
        let written = std::fs::read_to_string(&path).expect("落盘文件该存在");
        assert_eq!(written, body, "落盘内容必须是正文原样");
        assert!(
            out.contains(&format!("body_bytes: {}", body.len())),
            "{out}"
        );

        // ④ 总量 < spill 阈值（32 KiB）
        assert!(
            out.len() < 32 * 1024,
            "回显总量 {} 超过 spill 阈值，会被兜底二次切",
            out.len()
        );

        // ⑤ 明说后面还有多少
        assert!(out.contains("没显示"), "要说清没显示多少：{out}");
        assert!(out.contains("`read`"), "要指路怎么拿全量：{out}");
    }

    /// 落盘目录不可写 ⇒ 只给开头 + **明说丢了多少**，且**不许把丢掉那截补回来**。
    #[test]
    fn spill_failure_says_how_much_was_lost_and_never_returns_everything() {
        // 拿一个**文件**当落盘根 ⇒ create_dir_all 必失败（跨平台稳）
        let file = std::env::temp_dir().join(format!(
            "legion-fetch-spill-not-a-dir-{}.txt",
            std::process::id()
        ));
        std::fs::write(&file, b"x").expect("造一个文件当假目录");

        let body = big_body(1000, 60);
        let out = render(&fetched(true, &body, 400_000), Mode::Text, &spill_at(&file));

        let total_chars = body.chars().count();
        let preview = out
            .split("--- 正文（只有开头，后面的没拿到） ---")
            .nth(1)
            .expect("失败分支要有分隔线")
            .trim_start_matches('\n');
        let lost = total_chars - preview.chars().count();

        assert!(out.contains("全文没写出去"), "{out}");
        assert!(out.contains("丢了"), "要明说丢了多少：{out}");
        assert!(
            !out.contains(&format!("{:0width$}", 999, width = 60)),
            "丢掉的那截不许悄悄补回来：{out}"
        );
        // 报出的数字要**真的**对得上（不是随手写的）
        let claimed: usize = out
            .split("丢了 ")
            .nth(1)
            .and_then(|s| s.split(' ').next())
            .and_then(|s| s.parse().ok())
            .expect("要能解析出丢了多少字符");
        assert_eq!(claimed, lost, "报的字符数跟实际不符：{out}");

        let _ = std::fs::remove_file(&file);
    }

    /// 单行巨长（压成一行的 JSON / 无换行页面）也要落在字节上限内，
    /// 而且**不许切在 UTF-8 字符中间**（切了就是 `str::from_utf8` 那种崩法）。
    #[test]
    fn preview_never_splits_a_codepoint() {
        // 每字符 3 字节（中文），总长 20 KiB ⇒ 必然触发字节闸门
        let body = "汉".repeat(7_000);
        let p = head_preview(&body);
        assert!(p.bytes <= PREVIEW_HEAD_BYTES, "预览超字节上限：{}", p.bytes);
        assert!(body.is_char_boundary(p.bytes), "切在字符中间了");
        assert_eq!(p.lines, 1, "单行正文该报 1 行：{}", p.lines);
    }

    /// 行多到超行数闸门时，预览正好 `PREVIEW_HEAD_LINES` 行。
    #[test]
    fn preview_stops_at_the_line_cap() {
        let body = big_body(PREVIEW_HEAD_LINES * 3, 10);
        let p = head_preview(&body);
        assert_eq!(p.lines, PREVIEW_HEAD_LINES);
        assert!(p.bytes <= PREVIEW_HEAD_BYTES);
        // 收回来的就是**开头**那 200 行，不是中间或结尾
        assert!(p.text.starts_with(&format!("{:010}\n", 0)));
        assert!(p
            .text
            .trim_end()
            .ends_with(&format!("{:010}", PREVIEW_HEAD_LINES - 1)));
    }

    /// 同一个页面抓两次不许撞名（撞了就静默覆盖前一次的文件）。
    #[test]
    fn two_spills_of_the_same_body_do_not_collide() {
        let dir = tempdir();
        let f = fetched(true, &big_body(1000, 60), 400_000);

        let a = write_spill(&dir, &f).expect("第一次落盘");
        let b = write_spill(&dir, &f).expect("第二次落盘");
        assert_ne!(a, b, "同名会静默覆盖：{}", a.display());
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    }

    // ─────────── `call()` 的参数解析 ───────────

    /// 缺 url ⇒ 明确报错（不能默默抓个空串）。
    #[tokio::test]
    async fn call_rejects_missing_url() {
        let tool = LegionFetchTool::with_fetcher(Arc::new(|_, _| panic!("不该发请求")));
        let e = tool.call(r#"{"mode":"text"}"#).await.unwrap_err();
        assert!(e.to_string().contains("url"), "{e}");
    }

    /// 未知 mode ⇒ 报错，**不静默回落成 text**。
    ///
    /// 回落会让 agent 以为自己拿到了 html 结构，其实拿到的是纯文本 ——
    /// 跟「引擎编数据」同一类错。
    #[tokio::test]
    async fn call_rejects_unknown_mode_instead_of_falling_back() {
        let tool = LegionFetchTool::with_fetcher(Arc::new(|_, _| panic!("不该发请求")));
        let e = tool
            .call(r#"{"url":"https://example.com","mode":"markdown"}"#)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("markdown"), "{e}");
    }

    /// 不给 mode ⇒ 默认 text（空参数是正当用法）。
    #[tokio::test]
    async fn call_defaults_to_text_mode() {
        let tool = LegionFetchTool::with_fetcher(Arc::new(|_, mode| {
            assert_eq!(mode, Mode::Text, "缺省必须是 text");
            Ok(fetched(true, "正文", 100))
        }));
        let out = tool.call(r#"{"url":"https://example.com"}"#).await.unwrap();
        assert!(out.contains("mode: text"), "{out}");
    }

    /// `mode: html` 要真的传下去，且返回里标明是 html。
    #[tokio::test]
    async fn call_passes_through_html_mode() {
        let tool = LegionFetchTool::with_fetcher(Arc::new(|_, mode| {
            assert_eq!(mode, Mode::Html, "mode 不能被吃掉");
            Ok(fetched(true, "<p>正文</p>", 100))
        }));
        let out = tool
            .call(r#"{"url":"https://example.com","mode":"html"}"#)
            .await
            .unwrap();
        assert!(out.contains("mode: html"), "{out}");
        assert!(out.contains("<p>正文</p>"), "{out}");
    }

    /// 语义层的错误要**原样传给 agent**（带上处置建议），不能变成
    /// 一句「工具调用失败」。
    ///
    /// ⚠️ 大页落盘那条路也得算在内：报错分支比 body 分支更早返回，
    /// 落盘代码根本没机会跑。
    #[tokio::test]
    async fn call_propagates_fetch_error_message() {
        let tool = LegionFetchTool::with_fetcher(Arc::new(|_, _| {
            Err("HTTP 404（https://example.com/x）—— 页面不存在或拒绝访问".to_string())
        }));
        let e = tool
            .call(r#"{"url":"https://example.com/x"}"#)
            .await
            .unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("404"), "{msg}");
        assert!(msg.contains("页面不存在"), "{msg}");
    }

    /// url 前导后尾空白要吃掉（agent 从文本里复制链接常带）。
    #[tokio::test]
    async fn call_trims_url() {
        let tool = LegionFetchTool::with_fetcher(Arc::new(|url, _| {
            assert_eq!(url, "https://example.com/a", "url 该被 trim");
            Ok(fetched(true, "x", 10))
        }));
        tool.call(r#"{"url":"  https://example.com/a  "}"#)
            .await
            .unwrap();
    }

    /// ⭐ 端到端：`call()` 真把大页写进注入的目录，返回里给的是那个路径。
    ///
    /// 单测 `render` 走的是纯函数；这条守的是**接线**（call 有没有把
    /// `spill_root` 传下去、写盘有没有落在 spawn_blocking 里）。
    #[tokio::test]
    async fn call_spills_a_big_page_into_the_injected_root() {
        let dir = tempdir();
        let body = big_body(1000, 60);
        let tool = LegionFetchTool::with_fetcher(Arc::new(move |_, _| {
            Ok(fetched(true, &big_body(1000, 60), 400_000))
        }))
        .with_spill_root(&dir);

        let out = tool
            .call(r#"{"url":"https://example.com/big"}"#)
            .await
            .unwrap();

        let path = body_path_from(&out);
        assert!(
            path.starts_with(&dir),
            "要落在注入的根里：{}",
            path.display()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
    }

    /// ⭐⭐ #1086 §5 第三条的**机器版**负向配对：同一个 body，**只改阈值**，
    /// 行为必须翻转。
    ///
    /// 为什么非要有这一条：`fetch_small_page_returns_verbatim` 只证明
    /// 「小页返回原样」，证明不了「它**是因为大小闸门**才原样的」——
    /// 阈值真被写死成 0 或 `usize::MAX` 时，那一条照样绿。
    /// §5 原文要求的是「把阈值调成 0 ⇒ 上一条必须红」，那是一次手工注入；
    /// 手工跑过的，明天就没人知道它跑过。这里把同一个对照钉成测试：
    /// 两条腿共用一个 fetcher、一个 body、一个断言口径，唯一变量是阈值。
    #[tokio::test]
    async fn threshold_alone_decides_verbatim_vs_spilled() {
        let body = "小页正文\n第二行";
        let plain_dir = tempdir();
        let forced_dir = tempdir();

        // 同一个 body 的 fetcher —— 两条腿共用，杜绝「差异来自内容」
        let make = |dir: &Path| {
            LegionFetchTool::with_fetcher(Arc::new(|_: &str, _: Mode| {
                Ok(fetched(true, "小页正文\n第二行", 500))
            }))
            .with_spill_root(dir)
        };

        // 腿 A：生产阈值 ⇒ 原样，连落盘目录都不许被建出来
        let verbatim = make(&plain_dir)
            .call(r#"{"url":"https://example.com/p"}"#)
            .await
            .unwrap();
        assert!(
            verbatim.ends_with(body),
            "阈值正常时小页要原样：{verbatim:?}"
        );
        for banned in ["body_path", "body_bytes"] {
            assert!(!verbatim.contains(banned), "阈值正常时不该有 {banned:?}");
        }
        assert!(!plain_dir.exists(), "阈值正常时不该建落盘目录");

        // 腿 B：**只**把阈值调成 0 ⇒ 同一个 body 必须走落盘
        let spilled = make(&forced_dir)
            .with_spill_threshold(0)
            .call(r#"{"url":"https://example.com/p"}"#)
            .await
            .unwrap();
        assert!(
            body_path_from(&spilled).starts_with(&forced_dir),
            "阈值 0 时同一个 body 必须落盘：{spilled:?}"
        );
        assert!(
            spilled.contains(&format!("body_bytes: {}", body.len())),
            "落盘时要说清全文字节数（{}）：{spilled:?}",
            body.len()
        );

        // ⚠️ 两条腿的差异只许来自阈值 —— 别改测试去适配实现
        assert_ne!(verbatim, spilled, "同一个 body 只改阈值，返回必须不同");
    }

    // ─────────── 小工具 ───────────

    /// 每条用例一个独立目录，跑完不互相看（也方便出问题时翻现场）。
    fn tempdir() -> PathBuf {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "legion-fetch-spill-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn body_path_from(out: &str) -> PathBuf {
        let line = out
            .lines()
            .find(|l| l.starts_with("body_path: "))
            .unwrap_or_else(|| panic!("回显里没有 body_path：{out}"));
        PathBuf::from(line.trim_start_matches("body_path: "))
    }
}
