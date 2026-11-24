//! 视频站的**封面 + 标题** —— 卡片不再是一张白卡（#719 第二刀）。
//!
//! ══════════════════════════════════════════════════════════════
//! 这一层在补什么
//! ══════════════════════════════════════════════════════════════
//! 第一刀（#936）只做到「点开才加载的播放器卡片」，卡片上除了「▶ 点击播放」
//! 什么都没有 —— 一页五条视频长得一模一样，用户看不出点开是哪个。
//!
//! 卡上真正缺的不是封面，是**识别信息**：标题。封面只是它的视觉替身。
//! 而标题只有站方的 API 给得了（链接里没有）。
//!
//! # 为什么在 core 而不在壳里
//!
//! AGENTS.md §3「壳归壳」：壳只做翻译。抓 HTTP、解析 JSON、校验 id 合法性
//! 都是**业务判断** ⇒ 归 `legion-core`。壳里那个 `video_meta` 命令
//! （`src-tauri/src/video_cmds.rs`）只是把 `(provider, id)` 原样递进来、
//! 把结果原样递出去，一行 `if` 都没有。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️⚠️ 安全：`id` 是**不可信输入**，而且会拼进 URL
//! ══════════════════════════════════════════════════════════════
//! 前端传的是 `provider` + `id`，**不是完整 URL** —— 这样前端没法指挥 Rust
//! 去抓任意地址（这是第一道闸：域名写死在本文件里）。
//!
//! ⚠️ 但**光有第一道闸不够**：id 会被原样拼进 query。
//!
//! ```text
//! https://api.bilibili.com/x/web-interface/view?bvid=<id>
//! ```
//!
//! 如果 id 里能出现 `&` / `#` / `?` / 空格，就能往 query 里塞参数或截断它
//! （`BV…&aid=1`）。所以**这里必须自己再校验一遍 id 格式**，不能因为
//! 「前端已经校验过」就信 —— 前端不是边界，能调 IPC 的代码也不止一处。
//!
//! ⚠️ 这份判定跟 `legion-webui/src/lib/markdown/video-embed.ts` 里那几条是
//!    **同一个判据的两个副本**，会漂。各自都有测试锁着
//!    （本文件的 `#[cfg(test)]` / 那边的 `video-embed.test.ts`）。
//!    **改一处必须改两处**；而且「必须存在的那一份」是**这里的这一份**
//!    —— 边界在内侧。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 刻意**不做缓存**
//! ══════════════════════════════════════════════════════════════
//! 「同一条视频只抓一次」由**前端**负责（`markdown/video-meta.ts` 里的 Map，
//! 生命周期跟着组件走）。这边保持纯函数，理由：
//!
//! · AGENTS.md：**不给库加进程级全局可变状态**（去重缓存会让「修好又坏回去」
//!   不再报）;
//! · 落盘缓存的失效 / 清理 / 路径都是新债，而封面和标题基本不会变 ——
//!   真要省那一次请求，一个会话的生命周期已经够。
//!
//! ══════════════════════════════════════════════════════════════
//! 实测（2026-11-24，本机 `curl.exe`）
//! ══════════════════════════════════════════════════════════════
//! | 请求 | 结果 |
//! |---|---|
//! | `api.bilibili.com/x/web-interface/view?bvid=…`（**无 Referer 无 Origin**） | **200**，2980 字节 |
//! | 同上 + `Referer: https://www.bilibili.com/` | 200（**非必需**） |
//! | 同上 + `Origin: http://localhost:1420` | **403** ← 主因是这个头 |
//! | `youtube.com/oembed?url=…&format=json` | 200，868 字节，给 title / author_name / thumbnail_url |
//! | `i0.hdslb.com/…jpg` 无 Referer | 200 |
//! | `i0.hdslb.com/…jpg` + `Referer: tauri://localhost` | **403** ← 图床防盗链 |
//!
//! ⇒ 两条结论：
//! ① **请求里绝不能带 `Origin`**（`ureq` 默认不带，所以这里不需要额外做什么，
//!    但别「顺手加上」）；
//! ② **封面 `<img>` 必须挂 `referrerpolicy="no-referrer"`** —— 那是前端的事，
//!    见 `video-embed.ts`。漏了的话 b 站封面会**静默变灰块**（不报错）。

use serde::{Deserialize, Serialize};

/// 一次元信息查询的**响应体上限**。
///
/// 这个 API 正常 3KB 级别；1MB 是「防一个配置错的域名回几个 GB」的量级，
/// 不是「够不够用」。
const MAX_BODY_BYTES: u64 = 1024 * 1024;

/// 一次查询的超时。
///
/// ⚠️ 这个值直接决定「用户盯着没封面的卡等多久」。卡片是**先出来、后补封面**的，
/// 所以超时的代价不是「卡住界面」，是「这张卡一直没封面」。
///
/// 8s：b 站 API 正常 200ms 内；YouTube oembed 在**国内网络**是不通的
/// （这就是为什么要设一个不算太长的值 —— 它注定会走超时分支）。
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// 视频的元信息。**只有展示要用的四样，故意不含 url / embedUrl。**
///
/// ⚠️ `cover_url` 是**我们校验过的**，不是原样搬运站方给的 ——
///    见 `bilibili_cover()` 里对协议和域名的处理。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoMeta {
    /// 标题。拿不到就是空串（**不是**「用 id 冒充标题」—— 那会误导用户）。
    pub title: String,
    /// 作者 / UP 主。拿不到就是空串。
    pub author: String,
    /// 封面图地址。**可能是空串**（拿不到 / 站方没给 / 域名不认）。
    pub cover_url: String,
    /// 时长（秒）。站方没给就是 `None` —— 不拿 0 冒充。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoError {
    /// `provider` 不认识（只有 bilibili / youtube 两个）。
    ///
    /// ⚠️ 单独一档而不是并进 `BadId`：这两件事的**修法完全不同**
    /// （一个是「调用方传错了」，一个是「链接少了个字符」）。
    Unsupported,
    /// id 格式不合法。**这是安全边界**，不是「查不到」。
    BadId,
    /// 站方明确说「不存在 / 已删除」（b 站 `code != 0`、YouTube oembed 404）。
    ///
    /// ⚠️ 跟 `Net` 分开：这条是**稳定结论**（负缓存有意义），
    /// `Net` 是**临时故障**（下次可能就好了）。
    NotFound,
    /// 网络层失败 / 超时 / 响应不是合法 JSON。
    Net(String),
}

impl std::fmt::Display for VideoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(f, "unsupported provider"),
            Self::BadId => write!(f, "bad video id"),
            Self::NotFound => write!(f, "video not found"),
            Self::Net(e) => write!(f, "network error: {e}"),
        }
    }
}

/// bilibili 的 BV 号：`BV` + 10 位官方 base58 变体。
///
/// 字符集**不含 `0` `O` `I` `l`**（防混淆）—— 跟 `video-embed.ts` 的 `BV_ID`
/// 判据一致，只是那边写成正则、这边写成字符判定。
///
/// ⚠️ 为什么不引 `regex`：core 里没有这个 crate（查过 Cargo.toml），
///    为三条定长规则引一个编译期不便宜的依赖，代价不对等。
///    而三条规则都能用「长度 + 逐字符」表达，**比正则更短也更直观**。
fn is_bv_id(s: &str) -> bool {
    s.len() == 12
        && s.starts_with("BV")
        && s[2..].chars().all(
            |c| matches!(c, '1'..='9' | 'A'..='H' | 'J'..='N' | 'P'..='Z' | 'a'..='k' | 'm'..='z'),
        )
}

/// bilibili 的 av 号：`av` + 1~12 位数字。
fn is_av_id(s: &str) -> bool {
    s.len() >= 3
        && s.len() <= 14
        && s.starts_with("av")
        && s[2..].bytes().all(|b| b.is_ascii_digit())
}

/// YouTube 的 video id：11 位，字母数字 + `_` `-`。
fn is_yt_id(s: &str) -> bool {
    s.len() == 11
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 查一条视频的元信息。**同步**（`ureq` 是阻塞客户端）—— 调用方负责
/// 把它扔到阻塞线程池（壳里用 `tauri::async_runtime::spawn_blocking`）。
///
/// ## 为什么不是 `async fn`
///
/// `ureq` 没有 async 版。把 `tokio` 拉进 core 只为了包一层，代价不对等
/// （core 契约是纯同步的，见 `ports.rs` / `spawn.rs` 顶部注释）。
pub fn fetch_meta(provider: &str, id: &str) -> Result<VideoMeta, VideoError> {
    match provider {
        "bilibili" => bilibili(id),
        "youtube" => youtube(id),
        _ => Err(VideoError::Unsupported),
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // ⚠️ UA 不是「礼貌」——站方对空 UA 会回 403 或精简页。
        //    后缀只标「哪个出口在用」，前缀走 core 的统一值。
        .user_agent(format!("{} (video meta)", crate::USER_AGENT))
        .build()
        .into()
    // ⚠️ **不要在这里加 `.header("Origin", …)`** —— 实测 b 站 API 见 Origin 就 403。
}

/// 抓一个 URL 的响应体，转成字符串。
fn get_text(agent: &ureq::Agent, url: &str) -> Result<String, VideoError> {
    let mut resp = match agent.get(url).call() {
        Ok(r) => r,
        // ⚠️ ureq 3.x 对 4xx/5xx 返回 Err，但状态码是有的 —— 拆出来别糊成「网络失败」。
        Err(ureq::Error::StatusCode(code)) => {
            return if code == 404 {
                Err(VideoError::NotFound)
            } else {
                Err(VideoError::Net(format!("HTTP {code}")))
            };
        }
        Err(e) => return Err(VideoError::Net(e.to_string())),
    };

    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .map_err(|e| VideoError::Net(e.to_string()))?;

    String::from_utf8(bytes).map_err(|e| VideoError::Net(format!("non-utf8 body: {e}")))
}

// ─────────────────────────────────────────────────────────────
// bilibili
// ─────────────────────────────────────────────────────────────

/// `api.bilibili.com/x/web-interface/view` 的最小反序列化形状。
///
/// ⚠️ **只声明要用的字段**。站方随时会加字段（`tid_v2` / `tname_v2` 就是
///    2026 年新加的），多声明一个就用不上、还会因为改名而炸。
///
/// ⚠️ 内部字段全部 `Option` —— 改名 / 缺失时退化成空串，而不是整条失败。
///    判据：**「拿不到标题」不该等于「这次查询失败」**，封面还能用。
#[derive(Deserialize)]
struct BiliEnvelope {
    /// `0` = 成功。非 0 是「视频不存在 / 被删 / 私有」。
    code: i64,
    data: Option<BiliData>,
}

#[derive(Deserialize)]
struct BiliData {
    title: Option<String>,
    /// ⚠️ 站方给的是 **`http://`**（实测 `http://i0.hdslb.com/bfs/archive/….jpg`）。
    ///    要升级成 https —— 混协议在 webview 里会被拦。
    pic: Option<String>,
    owner: Option<BiliOwner>,
    /// 秒。
    duration: Option<u64>,
}

#[derive(Deserialize)]
struct BiliOwner {
    name: Option<String>,
}

fn bilibili(id: &str) -> Result<VideoMeta, VideoError> {
    // ── 边界：id 是前端来的，必须自己校验 ──────────────────────
    //
    // ⚠️ `is_bv_id` / `is_av_id` 都是**整串**判定（长度卡死 + 逐字符）——
    //    不是前缀匹配。前缀匹配会让 `BV1xx411c7mD&aid=1` 通过，
    //    而那正是要挡的东西。
    let is_bv = is_bv_id(id);
    let is_av = !is_bv && is_av_id(id);
    if !is_bv && !is_av {
        return Err(VideoError::BadId);
    }

    // BV 走 bvid=；av 走 aid=（API 要的是数字，不带前缀）
    let query = if is_bv {
        format!("bvid={id}")
    } else {
        // 已经校验过是 `av` + 1~12 位数字 ⇒ 这里切掉前两个字节是安全的
        format!("aid={}", &id[2..])
    };

    let url = format!("https://api.bilibili.com/x/web-interface/view?{query}");
    let body = get_text(&agent(), &url)?;

    let env: BiliEnvelope =
        serde_json::from_str(&body).map_err(|e| VideoError::Net(format!("bad json: {e}")))?;

    // ⚠️ `code != 0` 是**站方的明确结论**（视频不存在 / 已删），走 NotFound。
    //    别把它当成网络错误 —— 那会让前端反复重试一个不存在的视频。
    if env.code != 0 {
        return Err(VideoError::NotFound);
    }
    let data = env.data.ok_or(VideoError::NotFound)?;

    Ok(VideoMeta {
        title: data.title.unwrap_or_default(),
        author: data.owner.and_then(|o| o.name).unwrap_or_default(),
        cover_url: data.pic.as_deref().map(bilibili_cover).unwrap_or_default(),
        duration_secs: data.duration.filter(|d| *d > 0),
    })
}

/// 把 b 站给的封面地址规整成「我们能安全塞进 `<img src>`」的形式。
///
/// 做两件事：
/// 1. **http → https**（站方给的是 http，webview 里混协议会被拦）；
/// 2. 只认 `*.hdslb.com` —— 不认就返回空串。
///
/// ⚠️ 第 2 条不是多余的：`pic` 是站方返回的字段，正常情况下永远是 hdslb，
///    但它一旦被改（或接口被顶替），那就是**一个外部可控的 URL 直接进了
///    `<img src>`**。判据：**能不带一个外部 URL 出门就不带。**
fn bilibili_cover(raw: &str) -> String {
    let https = match raw.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => raw.to_string(),
    };
    let host_ok = https
        .strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .map(|host| host == "hdslb.com" || host.ends_with(".hdslb.com"))
        .unwrap_or(false);
    if host_ok {
        https
    } else {
        String::new()
    }
}

// ─────────────────────────────────────────────────────────────
// YouTube
// ─────────────────────────────────────────────────────────────

/// `youtube.com/oembed` 的响应 —— **只取标题和作者**。
///
/// ⚠️ 它的 `thumbnail_url` 我们**不用**：那个是 `hqdefault.jpg`（480×360，
///    **4:3 带黑边**）。我们自己的 `mqdefault`（320×180，纯 16:9 无黑边，
///    实测 10KB）在 16:9 的缩略槽里不用裁。
#[derive(Deserialize)]
struct OEmbed {
    title: Option<String>,
    author_name: Option<String>,
}

fn youtube(id: &str) -> Result<VideoMeta, VideoError> {
    if !is_yt_id(id) {
        return Err(VideoError::BadId);
    }

    // ⚠️ `url` 参数要 percent-encode —— id 本身只含 `[A-Za-z0-9_-]`，
    //    所以这里拼进去是安全的（不需要通用编码器）。
    let url = format!(
        "https://www.youtube.com/oembed?url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3D{id}&format=json"
    );
    let body = get_text(&agent(), &url)?;
    let o: OEmbed =
        serde_json::from_str(&body).map_err(|e| VideoError::Net(format!("bad json: {e}")))?;

    Ok(VideoMeta {
        title: o.title.unwrap_or_default(),
        author: o.author_name.unwrap_or_default(),
        cover_url: format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"),
        // oembed 不给时长
        duration_secs: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ 这一组是**安全边界**的测试。判据一句话：
    ///
    /// > 一个攻击者可控的 id 字符串，能不能走到 URL 里？
    ///
    /// 全是负向用例才是重点 —— 正例绿了只说明「认得出」，
    /// 负例绿了才说明「认不出的真的认不出」。
    #[test]
    fn bv_id_只认官方字符集() {
        assert!(is_bv_id("BV1j3yHznECD"));
        // 长度不对
        assert!(!is_bv_id("BV1j3yHznEC"));
        assert!(!is_bv_id("BV1j3yHznECDD"));
        // 官方 base58 不含 0 / O / I / l
        assert!(!is_bv_id("BV0j3yHznECD"));
        assert!(!is_bv_id("BVOj3yHznECD"));
        assert!(!is_bv_id("BVlJ3yHznECD"));
        // 前缀不是 BV
        assert!(!is_bv_id("bv1j3yHznECD"));
    }

    #[test]
    fn bv_id_挡住_query_注入() {
        // ⭐ 这几条是**这个函数存在的全部理由**
        assert!(!is_bv_id("BV1j3yHznECD&aid=1"));
        assert!(!is_bv_id("BV1j3yHznECD#x"));
        assert!(!is_bv_id("BV1j3yHznECD?x=1"));
        assert!(!is_bv_id("BV1j3yHznECD/../x"));
        assert!(!is_bv_id("BV1j3yHznECD "));
        assert!(!is_bv_id("BV1j3yHznEC%"));
        // 多字节字符（⚠️ 不能 panic，只能返回 false）
        assert!(!is_bv_id("BV1j3yHz中文"));
    }

    #[test]
    fn av_id_只认数字() {
        assert!(is_av_id("av170001"));
        assert!(is_av_id("av1"));
        assert!(!is_av_id("av"));
        assert!(!is_av_id("av0000000000000")); // 13 位超限
        assert!(!is_av_id("av170001&aid=2"));
        assert!(!is_av_id("AV170001")); // 大小写
    }

    #[test]
    fn yt_id_只认_11_位() {
        assert!(is_yt_id("dQw4w9WgXcQ"));
        assert!(!is_yt_id("dQw4w9WgXc")); // 10 位
        assert!(!is_yt_id("dQw4w9WgXcQQ")); // 12 位
        assert!(!is_yt_id("dQw4w9WgXc/")); // 11 位但含 `/`
    }

    #[test]
    fn 不认识的_provider_单独一档() {
        assert_eq!(
            fetch_meta("vimeo", "123"),
            Err(VideoError::Unsupported),
            "不认识的 provider 不该走到网络"
        );
    }

    #[test]
    fn 非法_id_在发请求之前就被拒() {
        // ⚠️ 判据：这几条**不许**产生任何网络请求。
        //    测试跑在离线环境里，如果它们偷偷请求了，这里会超时红。
        assert_eq!(fetch_meta("bilibili", "BVbad"), Err(VideoError::BadId));
        assert_eq!(
            fetch_meta("bilibili", "BV1j3yHznECD&aid=1"),
            Err(VideoError::BadId)
        );
        assert_eq!(fetch_meta("youtube", "short"), Err(VideoError::BadId));
    }

    #[test]
    fn 封面必须升到_https_且只认_hdslb() {
        // 站方给的原始形态（实测）
        assert_eq!(
            bilibili_cover("http://i0.hdslb.com/bfs/archive/abc.jpg"),
            "https://i0.hdslb.com/bfs/archive/abc.jpg"
        );
        // 已经是 https 就不动
        assert_eq!(
            bilibili_cover("https://i0.hdslb.com/bfs/archive/abc.jpg"),
            "https://i0.hdslb.com/bfs/archive/abc.jpg"
        );
        // ⭐ 负向：不认的域一律空串（别把外部 URL 塞进 <img src>）
        assert_eq!(bilibili_cover("https://evil.com/a.jpg"), "");
        assert_eq!(bilibili_cover("https://evilhdslb.com/a.jpg"), "");
        assert_eq!(bilibili_cover("javascript:alert(1)"), "");
        assert_eq!(bilibili_cover(""), "");
    }

    #[test]
    fn 元信息序列化成前端要的_camelcase() {
        let m = VideoMeta {
            title: "标题".into(),
            author: "UP".into(),
            cover_url: "https://i0.hdslb.com/x.jpg".into(),
            duration_secs: Some(356),
        };
        let j = serde_json::to_string(&m).unwrap();
        assert!(j.contains(r#""coverUrl":"#), "前端读的是 coverUrl: {j}");
        assert!(j.contains(r#""durationSecs":356"#), "{j}");

        // 时长未知时不出现这个键（**不是** `durationSecs: 0`）
        let m2 = VideoMeta {
            duration_secs: None,
            ..m
        };
        let j2 = serde_json::to_string(&m2).unwrap();
        assert!(!j2.contains("durationSecs"), "未知时长不许用 0 冒充: {j2}");
    }
}
