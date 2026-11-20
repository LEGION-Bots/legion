//! **网页正文抓取** —— `legion_fetch` 的语义层（issue #441）。
//!
//! # 分层（跟 `vision` / `document` 同款）
//!
//! 这一层管「抓 + 提取」这个**有 IO 的语义**，不碰任何工具协议。
//! 收参数 / 包返回是 `legion-ides::fetch_tool` 的事
//! （铁律 3：`legion-ides` 只翻译，不决策）。
//!
//! # 它补的是哪一档
//!
//! | 路 | 问题 |
//! |---|---|
//! | `bash curl` | 拿到原始 HTML。rust doc 931KB 里 90% 是导航和内联 JS，agent 读不了 |
//! | `legion_browser` | 真 Edge。重、单会话、吃端口/锁那套事故面 |
//! | **本模块** | **纯 HTTP、可并发、不出进程、不占浏览器会话** |
//!
//! ⚠️ 纯 HTTP 拿到的是**服务器给的那份 HTML** ⇒ SPA / 要登录 / 反爬
//! 这三类拿不到正文。那三类仍走 `legion_browser`（工具描述里写清了）。
//!
//! # ⚠️⚠️ 这类工具最典型的失效形态是「静默失效」
//!
//! 实测 `dom_smoothie` 在 GitHub 仓库首页上：**HTTP 200、title 正确、excerpt 正确**，
//! 但正文只抽出 1565 字符（原始 320KB，压缩率 **0.5%**）—— 看着像成功，
//! 其实只抽到 README 一段。同类工具 `mcp-server-fetch` 在 rust doc 上
//! 回退路径只返回 933 字符。
//!
//! ⇒ 所以 [`Fetched`] 里的 `extracted` **不是「HTTP 成没成功」**，是
//! **「正文有没有真抽到」**；而且**同时给出原始大小和正文大小**，
//! 让 agent 自己看压缩率。
//!
//! # ⚠️ 为什么不硬编码一个「太少」的阈值
//!
//! 一篇 800 字的正常短文和一个抽失败的页面，字符数可能一样。
//! 硬阈值会在两者之间随机误判 —— 而误判的代价是**agent 相信了一份空壳**。
//!
//! 给原始大小 + 正文大小 + 压缩率，判断权交给有上下文的那个（agent）。
//!
//! # 实测（2026-11-13，本机）
//!
//! | 页面 | 原始 | 正文 | 压缩率 |
//! |---|---|---|---|
//! | MDN Promise | 201,273 | 27,254 | 13.5% |
//! | rust doc `Vec` | 947,161 | 181,417 | 19.2% |
//! | GitHub /rust-lang | 320,264 | **1,565** | **0.5%** ⚠️ 静默失效的标本 |
//! | 阮一峰周刊 | 101,913 | 6,846 | 6.7% |

use dom_smoothie::{Config, Readability};

/// 一次抓取的**响应体大小上限**。
///
/// ⚠️ 这不是「够不够用」，是**防内存**：一个恶意的 / 配置错的 URL
/// 可以回几个 GB。8MB 远超正常网页（rust doc 最大那页 931KB），
/// 超过它的一律报错而不是截断 —— **截断出来的 HTML 解析出来是残缺的**，
/// 那正是「静默失效」最爱的形状。
pub const MAX_BODY_BYTES: u64 = 8 * 1024 * 1024;

/// 请求超时。
///
/// 30s 是「慢但还愿意等」的量级。`legion_browser` 那边是 15s 起浏览器，
/// 抓一个静态页不该比开浏览器还慢。
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// 返回正文的**形式**。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// 纯文本（默认）—— 便宜，够读。
    #[default]
    Text,
    /// 带标签的正文 HTML —— token 约 3 倍（rust doc 实测 543KB vs 186KB）。
    ///
    /// 存在的理由：agent 偶尔要**啃结构**（表格 / 代码块 / 层级），
    /// 纯文本把它们压平了。不是默认，因为大多数时候它只是贵三倍。
    Html,
}

impl Mode {
    /// 从参数解析。**未知值明确报错**，不静默回落 ——
    /// 静默回落会让 agent 以为自己拿到了 html，其实拿到的是 text。
    pub fn parse(s: &str) -> Result<Self, FetchError> {
        match s {
            "text" => Ok(Self::Text),
            "html" => Ok(Self::Html),
            other => Err(FetchError::BadMode(other.to_string())),
        }
    }
}

/// 一次抓取的结果。
///
/// ⚠️ **所有字段都是给 agent 判断用的，不是给人看的日志**
/// （那是 `logging` 的事）。特别是 `extracted` / `raw_chars` / `content_chars`
/// 三个 —— 它们的存在就是为了让「抓到了空壳」这件事**不可能被忽略**。
#[derive(Debug, Clone)]
pub struct Fetched {
    /// 请求的 URL（原样返回，方便 agent 对上号）。
    pub url: String,
    /// HTTP 状态码。
    pub status: u16,
    /// 页面标题（抽不到就是 `None`，**不编**）。
    pub title: Option<String>,
    /// 作者（`byline`）—— 很多页面没有，`None` 是正常的。
    pub byline: Option<String>,
    /// 站点名（如 `Some("MDN Web Docs")`）。
    pub site_name: Option<String>,
    /// 摘要（Readability 给的 excerpt）。
    pub excerpt: Option<String>,
    /// 正文 —— 按 [`Mode`] 是纯文本或带标签的 HTML。
    ///
    /// ⚠️ `extracted == false` 时这里是**空串**（不是「原样的 HTML」）——
    /// 见 [`Fetched::extracted`]。
    pub body: String,
    /// ⭐ **正文有没有真抽到。**
    ///
    /// `false` 的判据只有一条：**提取器报错，或者抽出来的正文 trim 后是空的**。
    ///
    /// ⚠️ 它**不判断「抽得好不好」** —— GitHub 那种 0.5% 会是 `true`
    /// （确实抽到了 README 那一段）。「好没好」看 `compression`。
    pub extracted: bool,
    /// 原始 HTML 的字符数（不是字节 —— 中文页面两者差很远）。
    pub raw_chars: usize,
    /// 正文的字符数。
    pub content_chars: usize,
}

impl Fetched {
    /// 压缩率 = 正文 / 原始（0.0 ~ 1.0）。
    ///
    /// ⚠️ 低于 `0.01` 基本可以认定「这页是导航堆出来的，只抽到一小段」
    /// （GitHub 仓库首页实测 0.005）。但**我不在代码里判** ——
    /// 这是给 agent 的一个数，不是一个自动结论。
    pub fn compression(&self) -> f64 {
        if self.raw_chars == 0 {
            return 0.0;
        }
        self.content_chars as f64 / self.raw_chars as f64
    }
}

/// 抓取失败的原因。
///
/// ⚠️ 分得比「就一个字符串」细，是因为**处置方式不同**：
/// 网络错该重试 / 换 URL，`BadUrl` 该让 agent 自己补 scheme，
/// `TooLarge` 该换 `legion_browser`。糊成一句话，agent 只能瞎试。
#[derive(Debug)]
pub enum FetchError {
    /// URL 不合法（没 scheme / 解析不了 / 非 http(s)）。
    BadUrl(String),
    /// 网络层失败（连不上 / DNS / TLS / 超时）。
    Net(String),
    /// HTTP 状态码不是 2xx。
    ///
    /// ⚠️ 单独一类而不是并进 `Net`：404 是「这页没了」，
    /// 连不上是「网络不好」，agent 的下一步完全不同。
    Status { code: u16, url: String },
    /// 响应体超过 [`MAX_BODY_BYTES`]。
    TooLarge { bytes: u64, limit: u64 },
    /// `mode` 参数不是 `text` / `html`。
    BadMode(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadUrl(why) => write!(
                f,
                "URL 不合法：{why}。要带 scheme（如 `https://example.com/page`），\
                 且只支持 http / https / file"
            ),
            Self::Net(why) => write!(f, "网络请求失败：{why}"),
            Self::Status { code, url } => {
                write!(f, "HTTP {code}（{url}）—— 页面不存在或拒绝访问")
            }
            Self::TooLarge { bytes, limit } => write!(
                f,
                "响应体 {bytes} 字节，超过上限 {limit} 字节。\
                 这么大的页面用 `legion_browser` 更合适（它能流式渲染，不整页读进内存）"
            ),
            Self::BadMode(m) => write!(f, "未知 mode `{m}`，只能是 text / html"),
        }
    }
}

impl std::error::Error for FetchError {}

/// ⭐ **抓一个 URL 并抽出正文** —— 这个模块唯一的入口。
///
/// 同步阻塞（秒级），调用方负责 `spawn_blocking`。
pub fn fetch(url: &str, mode: Mode) -> Result<Fetched, FetchError> {
    // ── ① 抓 ──────────────────────────────────────────────
    //
    // ⚠️ `ureq` 是**阻塞**客户端。用它的理由不是「够用」——
    //    是它**已经在树上**（MCP 的 http 传输在用）⇒ 零新增依赖。
    //    hermes 那边为此专门引了 reqwest + tokio 全家桶。
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // ⚠️ 带 UA 不是「礼貌」，是有些站**不给 UA 就回 403 或精简页**。
        //
        // ⚠️ 前缀走 [`crate::USER_AGENT`] —— 以前这里是 `concat!("legion/", …)`，
        //    同一个字符串在几个出口各写一遍；现在只保留**后缀**（「哪个出口在用」）。
        .user_agent(format!("{} (fetch tool)", crate::USER_AGENT))
        .build()
        .into();

    let mut resp = match agent.get(url).call() {
        Ok(r) => r,
        // ⚠️ ureq 3.x 对 4xx/5xx 返回 Err，但**状态码是有的** ——
        //    所以要拆出来单独报，不能糊成「网络失败」。
        Err(ureq::Error::StatusCode(code)) => {
            return Err(FetchError::Status {
                code,
                url: url.to_string(),
            });
        }
        Err(e) => return Err(FetchError::Net(e.to_string())),
    };

    let status = resp.status().as_u16();

    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .map_err(|e| match e {
            // limit 超了 ureq 报的是 BodyExceedsLimit
            ureq::Error::BodyExceedsLimit(n) => FetchError::TooLarge {
                bytes: n,
                limit: MAX_BODY_BYTES,
            },
            other => FetchError::Net(other.to_string()),
        })?;

    // ⚠️ **非 UTF-8 用 lossy 而不是报错**：不少中文站的 `charset` 写的是 GBK
    //    但 ureq 按字节给了我们 —— 直接报错等于「这个站抓不了」，
    //    而 lossy 至少能读到大部分正文（乱码的部分 agent 看得出来）。
    //
    //    ⚠️ 已知缺陷（issue #441 里记的「没验的」之一）：
    //    **不解析 `charset` 声明** ⇒ GBK / Shift-JIS 页面会有乱码。
    //    修法是读 `Content-Type` 的 charset 再转码，那是另一件事。
    let html = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    let raw_chars = html.chars().count();

    // ── ② 抽正文 ──────────────────────────────────────────
    //
    // ⚠️ `Readability::new` 的第二个参数是**文档 URL**，Readability.js 用它
    //    解析相对链接。`Some(..)` 要求是绝对 URL —— 传进来之前 agent
    //    就该给了带 scheme 的，所以这里错了就是 `BadUrl`。
    //
    //    ⚠️ 用 `Config::default()` 而不是调参：默认值就是 Edge / Firefox
    //    阅读模式那一套。实测在四个真实页面上抽得对，**没理由先动它**。
    let mut readability = match Readability::new(html.as_str(), Some(url), Some(Config::default()))
    {
        Ok(r) => r,
        Err(e) => return Err(FetchError::BadUrl(e.to_string())),
    };

    // ⚠️ **提取失败不是「工具失败」** —— 它是「这页抽不出正文」，
    //    一个合法结果。所以不返回 Err，返回 `extracted: false` 的空结果，
    //    让 agent 自己决定换 `legion_browser` 还是 `curl`。
    //
    //    这正是 issue #441 的判据 2：「提取失败必须能被发现」——
    //    **能被发现 ≠ 必须报错**。报错会让 agent 以为工具坏了，
    //    而实际上工具好得很，是这页没有正文。
    let article = readability.parse().ok();

    let (title, byline, site_name, excerpt, body, extracted) = match article {
        Some(a) => {
            let raw_body = match mode {
                Mode::Text => a.text_content.to_string(),
                Mode::Html => a.content.to_string(),
            };
            let body = normalize(&raw_body);
            let ok = !body.trim().is_empty();
            (
                non_empty(a.title),
                a.byline.and_then(non_empty),
                a.site_name.and_then(non_empty),
                a.excerpt.and_then(non_empty),
                if ok { body } else { String::new() },
                ok,
            )
        }
        // 抽不出来：所有元信息都是 None，正文空 —— **不拿原始 HTML 顶替**。
        //
        // ⚠️ 这是有意的取舍（煊 2026-11-13 拍板）：「识别不出来的页面就坦诚相告，
        //    agent 自己会想办法用 curl 或者 browser 截图之类的来看。**不用替他 fallback**」。
        //
        //    替它回退到「原始 HTML 去标签」看着贴心，实际是把
        //    「我抽失败了」伪装成「这就是正文」—— 正是静默失效。
        None => (None, None, None, None, String::new(), false),
    };

    let content_chars = body.chars().count();

    Ok(Fetched {
        url: url.to_string(),
        status,
        title,
        byline,
        site_name,
        excerpt,
        body,
        extracted,
        raw_chars,
        content_chars,
    })
}

/// 空串当 `None`。
///
/// ⚠️ 为什么要这一步：`dom_smoothie` 的 `title` 在抽不到时是**空字符串**
/// 而不是 `None`。直接把 `Some("")` 交给 agent，它会以为这页标题是空白的 ——
/// 那是**编出来的信息**。空就是没有。
fn non_empty(s: String) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// **把正文的空白压干净。**
///
/// # 为什么必须做（实测）
///
/// `text_content` 保留了大量原始排版空白。阮一峰周刊那篇抽出 6,846 字符，
/// 但开头是这么一串：
///
/// ```text
///  ⏎  ⏎                                      ⏎  这里记录每周值得分享的科技内容，周五发布。
/// ```
///
/// ⇒ 一大半 token 花在缩进上。这不只是浪费 —— 它会**把真正的结构信号淹掉**
/// （段落之间的那个空行，和行首的二十个空格，看起来一样）。
///
/// # 规则（三条，都只在「明显是排版垃圾」时才动手）
///
/// | 做什么 | 为什么 |
/// |---|---|
/// | 行尾空白去掉 | 纯垃圾，一个都不该留 |
/// | 连续空行压成一个 | 保留段落分隔，去掉「为了对齐而堆的」空行 |
/// | 行首**公共**缩进剥掉 | 代码块内部相对缩进保住；只剥所有行都有的那一截 |
///
/// ⚠️ **不折行、不合并段落** —— 那是改写内容。只碰空白。
fn normalize(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut blank_run = 0usize;

    for line in text.lines() {
        let trimmed_end = line.trim_end();
        if trimmed_end.trim().is_empty() {
            blank_run += 1;
            continue;
        }
        // 两个非空行之间的空行：留一个（段落分隔），多余的扔掉。
        //
        // ⚠️ 开头不留空行（`out.is_empty()` 时），结尾也不留（后面统一 trim）。
        if blank_run > 0 && !out.is_empty() {
            out.push("");
        }
        blank_run = 0;
        out.push(trimmed_end);
    }

    // 剥「所有行都有的」行首缩进。
    //
    // ⚠️ 只剥公共那一截：HTML 里 `<pre>` 抽出来的代码块，各行的相对缩进
    //    是**语义**，剥多了代码就废了。
    let common = out
        .iter()
        .filter(|l| !l.is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);

    let mut result = String::with_capacity(text.len());
    for (i, line) in out.iter().enumerate() {
        if i > 0 {
            result.push('\n');
        }
        if line.is_empty() {
            continue;
        }
        // ⚠️ 按**字节**切会切碎 UTF-8（中文一个字三字节）。
        //    这里缩进只可能是 ASCII 空格 / tab，所以按字节切是安全的 ——
        //    但为了将来有人改成非 ASCII 缩进时不静默出错，用 char 数算。
        let skip = line.chars().take_while(|c| c.is_whitespace()).count();
        let skip = skip.min(common);
        result.extend(line.chars().skip(skip));
    }

    result.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_parses_known_values() {
        assert_eq!(Mode::parse("text").unwrap(), Mode::Text);
        assert_eq!(Mode::parse("html").unwrap(), Mode::Html);
    }

    /// ⚠️ 未知 mode **报错**，不静默回落到 text ——
    /// 静默回落会让 agent 以为自己拿到了 html 结构，其实拿到的是纯文本。
    #[test]
    fn mode_rejects_unknown_value() {
        let e = Mode::parse("markdown").unwrap_err();
        assert!(matches!(e, FetchError::BadMode(_)));
        assert!(e.to_string().contains("markdown"));
    }

    #[test]
    fn normalize_strips_trailing_whitespace_and_collapses_blank_runs() {
        let raw = "  第一段  \n\n\n\n  第二段\t\n   \n  第三段  \n\n";
        assert_eq!(normalize(raw), "第一段\n\n第二段\n\n第三段");
    }

    /// ⭐ 关键回归：**代码块的相对缩进不能剥**。
    ///
    /// 公共缩进（这里 4 空格）剥掉，但 `if` 比 `fn` 多出来的那 4 格必须保住 ——
    /// 那是语义，剥多了代码就废了。
    #[test]
    fn normalize_keeps_relative_indentation_of_code() {
        let raw = "    前言\n    \n    fn main() {\n        println!();\n    }";
        let got = normalize(raw);
        assert_eq!(got, "前言\n\nfn main() {\n    println!();\n}");
    }

    /// 中文按**字符**不按字节 —— 剥缩进不能切碎 UTF-8。
    #[test]
    fn normalize_handles_cjk_without_breaking_utf8() {
        let raw = "    中文第一行，很长很长\n    中文第二行";
        assert_eq!(normalize(raw), "中文第一行，很长很长\n中文第二行");
    }

    #[test]
    fn normalize_on_empty_is_empty() {
        assert_eq!(normalize(""), "");
        assert_eq!(normalize("   \n\n\t\n  "), "");
    }

    /// 压缩率：原始 0 时不能除零（NaN 会让 agent 的判据失效）。
    #[test]
    fn compression_is_zero_when_raw_is_zero() {
        let f = Fetched {
            url: "x".into(),
            status: 200,
            title: None,
            byline: None,
            site_name: None,
            excerpt: None,
            body: String::new(),
            extracted: false,
            raw_chars: 0,
            content_chars: 0,
        };
        assert_eq!(f.compression(), 0.0);
    }

    #[test]
    fn compression_matches_the_measured_github_case() {
        // GitHub 仓库首页的真实数字：320,264 → 1,565（0.5%）
        let f = Fetched {
            url: "x".into(),
            status: 200,
            title: None,
            byline: None,
            site_name: None,
            excerpt: None,
            body: "x".repeat(1565),
            extracted: true,
            raw_chars: 320_264,
            content_chars: 1565,
        };
        assert!(f.compression() < 0.01, "GitHub 那种 0.5% 要能被看出来");
    }

    /// 空串 → `None`，不是 `Some("")`。编出来的「空标题」比没有更糟。
    #[test]
    fn non_empty_string_becomes_none() {
        assert_eq!(non_empty(String::new()), None);
        assert_eq!(non_empty("   \n\t ".to_string()), None);
        assert_eq!(non_empty(" 标题 ".to_string()), Some("标题".to_string()));
    }
}
