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
//! # ⚠️ 不截断正文
//!
//! 截断就是替 agent 决定「你要多少」—— 而它有 `bash`（`curl | head`）、
//! 有 `legion_browser`，判断力比这段代码强。
//!
//! 但**大小必须可见**（`content_chars` / `compression`），否则它抓完一个大页面
//! 才发现吃掉了半个上下文。可见 ≠ 替它截。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::fetch::{fetch, Fetched, Mode};

use crate::tools::platform_spec;

/// 「抓一个 URL」这个动作 —— 默认是真的 [`fetch`]。
///
/// # ⚠️ 为什么留一个注入点（照 `vision_tool` 的先例）
///
/// 端到端测试要验「参数解析 / 返回拼装 / 错误传播」，那些**都该是真的**；
/// 但真发网络请求会让测试依赖外网（慢、且会随机失败）。
/// 注入之后可以精确控制「抓到什么」，而解析和拼装仍走真代码。
type Fetcher = Arc<dyn Fn(&str, Mode) -> Result<Fetched, String> + Send + Sync>;

/// `legion_fetch` 的执行体。
pub struct LegionFetchTool {
    fetcher: Fetcher,
}

impl LegionFetchTool {
    /// 生产用：真的发 HTTP 请求。
    pub fn new() -> Self {
        Self {
            fetcher: Arc::new(|url, mode| fetch(url, mode).map_err(|e| e.to_string())),
        }
    }

    /// 测试用：注入假的抓取器（不碰网络）。需要的话在 `legion-ides/tests` 里用。
    #[cfg(test)]
    pub fn with_fetcher(f: Fetcher) -> Self {
        Self { fetcher: f }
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

        Ok(render(&got, mode))
    }
}

/// 把抓取结果拼成**给 agent 看的文本**。
///
/// ⚠️ 这个函数的形状就是本文件最上面那段注释说的：头部结构化、正文原样。
fn render(f: &Fetched, mode: Mode) -> String {
    let mut s = String::with_capacity(f.body.len() + 512);

    let opt = |v: &Option<String>| match v {
        Some(x) => x.clone(),
        None => "（无）".to_string(),
    };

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

    s.push_str("\n--- 正文 ---\n\n");
    s.push_str(&f.body);
    s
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

    /// 头部元信息该有的都有，且正文**原样**跟在分隔线后面。
    #[test]
    fn render_puts_body_verbatim_after_separator() {
        let f = fetched(true, "第一段\n\n第二段", 1000);
        let out = render(&f, Mode::Text);

        assert!(out.contains("url: https://example.com/p"));
        assert!(out.contains("extracted: true"));
        assert!(out.contains("raw_chars: 1000"));
        assert!(out.contains("content_chars: 8"));
        // ⚠️ 正文一个字符都不能被转义 —— 这是不用 JSON 的全部理由
        assert!(out.ends_with("第一段\n\n第二段"), "正文要原样收尾：{out:?}");
    }

    /// `None` 显示成「（无）」，不是空 —— 空会让人以为是空字符串。
    #[test]
    fn render_shows_none_explicitly() {
        let out = render(&fetched(true, "x", 10), Mode::Text);
        assert!(out.contains("byline: （无）"), "{out}");
    }

    /// ⭐ 关键回归：抽不到正文时**明说**，且不给任何「替身内容」。
    #[test]
    fn render_shouts_when_extraction_failed() {
        let out = render(&fetched(false, "", 5000), Mode::Text);

        assert!(out.contains("extracted: false"), "{out}");
        assert!(out.contains("没抽出正文"), "{out}");
        // 要给出下一步，而不是只说「失败了」
        assert!(out.contains("legion_browser"), "{out}");
        // ⚠️ 不许悄悄拿原始 HTML 顶替
        assert!(out.contains("不要替这页编内容"), "{out}");
    }

    /// 低压缩率要提醒（GitHub 那种 0.5%），但**不拦**。
    #[test]
    fn render_warns_on_suspiciously_low_compression() {
        let out = render(&fetched(true, &"x".repeat(1565), 320_264), Mode::Text);
        assert!(out.contains("compression < 1%"), "{out}");
    }

    /// 正常压缩率（MDN 那种 13.5%）不该响警报。
    #[test]
    fn render_is_quiet_on_healthy_compression() {
        let out = render(&fetched(true, &"x".repeat(27_254), 201_273), Mode::Text);
        assert!(!out.contains("compression < 1%"), "{out}");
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
}
