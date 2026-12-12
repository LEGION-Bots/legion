//! **媒体三件套（ASR / TTS / OCR）共用的地基**（issue #1490）。
//!
//! # 为什么它们共用一层，而 websearch / datapro 各自独立
//!
//! 那两个人的差异在**业务语义**（线索 vs 证据），共用代码只有一行计费；
//! 这三个的差异在**接口形状**（multipart / 二进制 / 响应头计费），
//! 而**共用的东西反而是最脏的那几块**：
//!
//! | 共用物 | 谁用 | 为什么不能各写一份 |
//! |---|---|---|
//! | [`multipart`] | ASR / OCR | 手拼 multipart 是最容易「看起来对、服务端 400」的一段；两份必然漂 |
//! | [`billing_line_from_headers`] | TTS（唯一） | 但它必须落到**同一个**格式化函数上（见下） |
//! | [`explain`] | 三个 | 错误码 → 人话的映射要一致，只有**数字**不同（超时秒数、限流条数） |
//! | [`MediaRuntime`] | 三个 | 开关与落盘根是同一份；**只有计数器分开** |
//!
//! # ⚠️ 为什么计费串要绕到 `websearch_tool::billing_line`
//!
//! `billing_echo.py` 的 docstring 明写「字段名被 legion 消费」。计费行要是
//! 三个付费工具各拼一份，漂一个字段**不会报错** —— 只是用户永远看到
//! 「本次消耗未知」。所以 TTS 从**响应头**拿到四个数之后，**拼成和 JSON 端点
//! 同形的 `{"billing": {…}}`** 再交给同一个函数渲染。多一次 `json!` 分配，
//! 换掉「两条渲染路径」。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use crate::dgc_account::{DgcError, DgcResponse};

// ─────────────────────────────────────────────────────────────
// 端点与超时
// ─────────────────────────────────────────────────────────────

pub const ASR_PATH: &str = "/v1/asr/transcribe";
pub const TTS_PATH: &str = "/v1/tts/synthesize";
pub const OCR_PATH: &str = "/v1/ocr/recognize";

/// **客户端**超时（不是 dgc 的上游超时）。
///
/// # ⚠️ 判据：客户端必须比服务端**更**耐心，不能更急
///
/// | 谁 | 上限 | 到了会怎样 |
/// |---|---|---|
/// | dgc → DeepSeek | ASR/TTS 120 秒、OCR 200 秒 | 服务端自己返回 502/错误 |
/// | **legion → dgc** | **下面这三个数（多留 25%）** | 客户端断开，**而服务端还在跑、还在计费** |
///
/// 客户端先放弃的后果跟 datapro 那个坑一模一样：断开 → 我们重试 →
/// 落进 dgc **新的幂等桶** → **扣两遍钱**。
/// 所以宁可让用户多等，也不能让客户端比服务端先放弃。
pub const ASR_TIMEOUT: Duration = Duration::from_secs(150);
pub const TTS_TIMEOUT: Duration = Duration::from_secs(150);
pub const OCR_TIMEOUT: Duration = Duration::from_secs(240);

/// 三个端点各自的上限（抄自 #1490 第二节的契约，**不是**估的）。
pub const ASR_MAX_BYTES: u64 = 8 * 1024 * 1024;
pub const ASR_MAX_SECS: f64 = 120.0;
pub const OCR_MAX_BYTES: u64 = 100 * 1024 * 1024;
pub const TTS_MAX_BILLING_CHARS: usize = 10_000;

// ─────────────────────────────────────────────────────────────
// multipart（手拼，不引 crate）
// ─────────────────────────────────────────────────────────────

/// multipart 的一个字段。
pub struct Part<'a> {
    /// 表单字段名（服务端按它取；ASR / OCR 都是 `file`）。
    pub name: &'a str,
    /// 有文件名 ⇒ 带 `filename="…"`（文件字段必须有，否则某些实现当普通字段读）。
    pub filename: Option<&'a str>,
    /// 这一段的 `Content-Type`（音频要写 `audio/wav`，服务端据此选解码器）。
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
}

/// 拼一个完整的 `multipart/form-data` 体。
///
/// 返回 `(body, content_type)` —— **两个必须一起用**：`content_type` 里带着
/// 这次的 boundary，拆开传就等于把请求打成一团乱文本。
///
/// # ⚠️ 为什么手拼（不引 `multipart` crate）
///
/// 我们只需要「一个文件字段 + 偶尔一个文本字段」，`multipart` crate 那一串
/// 依赖（`mime` / `httparse`…）换不到任何东西 —— 而这段代码的**正确性判据
/// 只有一个**：服务端能解析。所以它是在真机上验的，不是靠库的抽象。
///
/// # ⚠️ boundary 从哪来
///
/// 时间戳 + 进程内自增计数。**不引 rand**：boundary 的敌人是「出现在内容里」，
/// 而这个形状（`----legion<16 位十六进制>-<计数>`）撞上二进制内容的概率
/// 低于传输层出错 —— 真要更严，判据是「扫描内容里有没有这个串」，
/// 那是服务端的事，不是我们的（我们不解析别人的包）。
pub fn multipart(parts: &[Part<'_>]) -> (Vec<u8>, String) {
    let boundary = next_boundary();

    // 粗略预分配：省几次扩容，不用算准
    let hint: usize = parts.iter().map(|p| p.body.len() + 128).sum();
    let mut out = Vec::with_capacity(hint + 64);

    for p in parts {
        out.extend_from_slice(b"--");
        out.extend_from_slice(boundary.as_bytes());
        out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        out.extend_from_slice(p.name.as_bytes());
        out.extend_from_slice(b"\"");
        if let Some(f) = p.filename {
            out.extend_from_slice(b"; filename=\"");
            // ⚠️ 文件名**必须过一遍消毒**：中文名直接进头 = 非 ASCII 头值，
            //    某些 HTTP 栈会拒收整包，错因跟真实原因（编码）毫无关系。
            //    服务端只用它猜格式，所以只保留扩展名 + 一个安全的占位名。
            out.extend_from_slice(ascii_filename(f).as_bytes());
            out.extend_from_slice(b"\"");
        }
        out.extend_from_slice(b"\r\n");
        if let Some(ct) = p.content_type {
            out.extend_from_slice(b"Content-Type: ");
            out.extend_from_slice(ct.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(p.body);
        out.extend_from_slice(b"\r\n");
    }

    out.extend_from_slice(b"--");
    out.extend_from_slice(boundary.as_bytes());
    out.extend_from_slice(b"--\r\n");

    (out, format!("multipart/form-data; boundary={boundary}"))
}

fn next_boundary() -> String {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("----legion{ts:x}-{n}")
}

/// 把文件名消毒成纯 ASCII，**保留扩展名**（服务端按它猜格式）。
///
/// `我的录音.wav` → `upload.wav`；`x.WAV` → `x.WAV`。
/// 没有扩展名 → `upload`。
fn ascii_filename(raw: &str) -> String {
    // 只取最后一段（带路径的名字不该整条进头）
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let (_, ext) = match base.rfind('.') {
        Some(i) => base.split_at(i),
        None => (base, ""),
    };
    let ext_ok = !ext.is_empty()
        && ext.len() <= 8
        && ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    if ext_ok {
        format!("upload{ext}")
    } else {
        "upload".to_string()
    }
}

// ─────────────────────────────────────────────────────────────
// 计费（TTS 走响应头）
// ─────────────────────────────────────────────────────────────

/// 从**响应头**拼出计费行 —— 只有 TTS 走这条路。
///
/// # ⚠️ 为什么要绕一次 `json!` 而不是直接 `format!`
///
/// 见文件头：计费行的渲染必须只有一份（`websearch_tool::billing_line`）。
/// 这里只做「头 → 和 JSON 端点同形的结构」，渲染交给那个函数。
///
/// # ⚠️ `X-Dgc-Reason` 是 **percent-encoded**
///
/// 原样展示用户会看到 `%E5%90%8C%E4%B8%80…`。dgc 侧这么编码是为了头值只能是
/// ASCII（HTTP 头的规矩），不是「它就是给人看的」。所以读出来要解码。
pub fn billing_line_from_headers(resp: &DgcResponse) -> String {
    let credits = resp
        .header("x-dgc-credits")
        .and_then(|s| s.trim().parse::<i64>().ok());
    let balance = resp
        .header("x-dgc-balance")
        .filter(|s| !s.trim().is_empty())
        .and_then(|s| s.trim().parse::<i64>().ok());
    // ⚠️ **缺头 ≠ false**：只有明确 "1" 才是免费；头不在时给 `null`，
    //    让 billing_line 走「未知」那一支（不是「收费了」也不是「免费」）。
    let free = resp
        .header("x-dgc-free")
        .map(|s| s.trim() == "1")
        .map(Value::Bool);
    let reason = resp
        .header("x-dgc-reason")
        .map(percent_decode)
        .filter(|s| !s.trim().is_empty());

    let mut billing = serde_json::Map::new();
    if let Some(c) = credits {
        billing.insert("credits".into(), json!(c));
    }
    if let Some(b) = balance {
        billing.insert("balance".into(), json!(b));
    }
    if let Some(f) = free {
        billing.insert("free".into(), f);
    }
    if let Some(r) = reason {
        billing.insert("reason".into(), json!(r));
    }

    crate::websearch_tool::billing_line(&json!({ "billing": Value::Object(billing) }))
}

/// `%E4%B8%AD` → `中`。解不出来就原样返回（**不能**把整个计费行变成空的）。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        // ⚠️ `+` 在 query 里是空格，在**路径/头**里是加号本身 —— 这里按后者
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ─────────────────────────────────────────────────────────────
// 跨轮状态
// ─────────────────────────────────────────────────────────────

/// 三个媒体工具**共用**的跨轮状态（形状同 `WebSearchRuntime` / `DataproRuntime`）。
///
/// # ⚠️ 一个 runtime、**三个计数器**
///
/// | | 共用 | 分开 |
/// |---|---|---|
/// | 开关 | ✅（`enabled()`，per-agent） | |
/// | 落盘根 | ✅（`data_root`） | |
/// | **单轮计数** | | ❌ ASR / TTS / OCR 各一格 |
///
/// 分开的理由跟 datapro 不同池一样：转一段语音不该吃掉一次 OCR 的额度
/// （OCR 单次成本可以高一个数量级）。共用一个池 = 「谁先调谁占便宜」。
///
/// ⚠️ 一个 runtime 而不是三个：开关只有**一份**（“媒体工具”开不开），
/// 三个 runtime 就得三份读盘 + 三份 `enabled()`，而它们必然一致 —— 那是
/// 三份会漂的事实源。
pub struct MediaRuntime {
    data_root: PathBuf,
    /// 服务哪个 agent（`None` ⇒ 开关恒关，判据见 `WebSearchRuntime::enabled`）。
    agent_id: Option<String>,
    asr_calls: AtomicUsize,
    tts_calls: AtomicUsize,
    ocr_calls: AtomicUsize,
}

/// 哪个媒体能力（计数器 / 上限 / 落盘子目录都按它分派）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Asr,
    Tts,
    Ocr,
}

impl MediaKind {
    /// 落盘子目录名。
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::Asr => "asr",
            Self::Tts => "tts",
            Self::Ocr => "ocr",
        }
    }

    /// 单轮上限（**只有一份字面量**：在 `legion_core` 的声明里）。
    pub fn max_calls_per_turn(self) -> usize {
        match self {
            Self::Asr => legion_core::domain::asr_tools::MAX_CALLS_PER_TURN,
            Self::Tts => legion_core::domain::tts_tools::MAX_CALLS_PER_TURN,
            Self::Ocr => legion_core::domain::ocr_tools::MAX_CALLS_PER_TURN,
        }
    }

    /// 人话名（只进提示文案）。
    pub fn label(self) -> &'static str {
        match self {
            Self::Asr => "语音转文字",
            Self::Tts => "文字转语音",
            Self::Ocr => "文字识别",
        }
    }
}

impl MediaRuntime {
    pub fn new(data_root: impl Into<PathBuf>, agent_id: Option<String>) -> Self {
        Self {
            data_root: data_root.into(),
            agent_id,
            asr_calls: AtomicUsize::new(0),
            tts_calls: AtomicUsize::new(0),
            ocr_calls: AtomicUsize::new(0),
        }
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    pub fn agent_id(&self) -> Option<&str> {
        self.agent_id.as_deref()
    }

    /// **这个 agent** 开了媒体工具没有？
    ///
    /// 判据跟 `websearch` / `datapro` **一字不差**（见 `WebSearchRuntime::enabled` 的表）：
    /// 显式值照读；缺格 / 没文件 ⇒ 开（2026-12-12 拍板：默认开、用户按需关）；
    /// 没身份 / 读盘失败 ⇒ 关（花别人的钱比用不了更糟）。
    ///
    /// # ⚠️ 2026-12-12 的现状：开关值有了，**界面上还没有胶囊**
    ///
    /// 输入框那三颗胶囊（联网 / 调研）由 `CapabilityChip.svelte` 渲染，
    /// 加第三颗属应用层（#1490 §6.2 要煊拍），本单不做。
    /// 所以现在「关」只能改 `preferences.json` 的 `mediaTools`。
    /// 这不是设计意图，是**刻意的分阶段**：先让执行体能真跑通、能验，
    /// 界面后补 —— 别把「没有开关」当成「不需要开关的证据」。
    pub fn enabled(&self) -> bool {
        let Some(agent) = &self.agent_id else {
            return false;
        };
        match legion_core::preferences::load(&self.data_root) {
            Ok(Some(p)) => p
                .media_tools
                .as_ref()
                .and_then(|m| m.get(agent))
                .copied()
                .unwrap_or(true),
            Ok(None) => true,
            Err(e) => {
                tracing::warn!(
                    target: "legion::media",
                    agent = %agent,
                    "读 preferences.json 失败，媒体工具开关按【关】处理：{e}"
                );
                false
            }
        }
    }

    /// 新的一轮 —— **三个计数器一起清**。
    pub fn begin_turn(&self) {
        self.asr_calls.store(0, Ordering::Relaxed);
        self.tts_calls.store(0, Ordering::Relaxed);
        self.ocr_calls.store(0, Ordering::Relaxed);
    }

    /// 本轮还有额度吗？有就消耗一次。`Some(已用)` = 撞上限了。
    pub(crate) fn take_call(&self, kind: MediaKind) -> Option<usize> {
        let counter = match kind {
            MediaKind::Asr => &self.asr_calls,
            MediaKind::Tts => &self.tts_calls,
            MediaKind::Ocr => &self.ocr_calls,
        };
        let used = counter.fetch_add(1, Ordering::Relaxed) + 1;
        if used > kind.max_calls_per_turn() {
            Some(used - 1)
        } else {
            None
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 落盘
// ─────────────────────────────────────────────────────────────

/// 造一个本次调用的产物目录：`<data_root>/<kind>/<时间戳>-<序号>`。
///
/// ⚠️ 形状照 `datapro_tool::save_items` 的目录 —— 用户按目录名就能认出
/// 「哪一次调用留下的」，而不用去翻审计流水。
pub fn new_artifact_dir(data_root: &Path, kind: MediaKind) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        // 1970 都没到？退回 0 —— 目录名难看一点，不该让整次调用失败
        .unwrap_or(0);
    data_root
        .join(kind.dir_name())
        .join(format!("{secs}-{n:04}"))
}

/// 写一个产物文件（目录会建）。
///
/// ⚠️ 原子写（`.tmp` + rename）：写一半被 kill 会留下一个**坏的**音频文件，
/// 而它看起来「有文件」—— 用户拿去播才发现坏了。
pub fn write_artifact(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("建目录 {} 失败：{e}", dir.display()))?;
    let path = dir.join(name);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("替换 {} 失败：{e}", path.display())
    })?;
    Ok(path)
}

// ─────────────────────────────────────────────────────────────
// 错误 → 人话
// ─────────────────────────────────────────────────────────────

/// 一个端点的「数字」（错误提示里会用到的那几个）。
pub struct Endpoint {
    /// 人话名（"语音转文字"）。
    pub label: &'static str,
    /// 客户端超时秒数（提示要跟真实值一致，不能写一个泛指的数）。
    pub timeout_secs: u64,
    /// 每 IP+actor 每分钟的限流条数。
    pub per_minute: u32,
}

/// `DgcError` → `(错误码, 人话, 怎么办)`。
///
/// # ⚠️ 为什么参数化「数字」而不是抄三份
///
/// `datapro_tool::explain` 的文件头写着「不能跟 websearch 共用，因为文案里有
/// 三个 datapro 特有的数字」。那结论对**硬编码**的共用函数成立；
/// 但更根本的毛病是那些数字被写进了文案。这里把数字做成 [`Endpoint`] 的字段，
/// 映射表仍然只有一份 —— 加第四个端点只加一行数据。
pub fn explain(e: &DgcError, ep: &Endpoint) -> (&'static str, String, String) {
    match e {
        DgcError::NoBaseUrl => (
            "no_base_url",
            format!("没配 {}", crate::dgc_account::BASE_URL_ENV),
            format!(
                "设 {} 环境变量，或换一个装了地址的构建",
                crate::dgc_account::BASE_URL_ENV
            ),
        ),
        DgcError::NotLoggedIn => (
            "not_logged_in",
            "没登录 dgc（或者 session 文件坏了）".to_string(),
            "先在设置里登录 dgc —— 这三个端点都要 Bearer".to_string(),
        ),
        DgcError::Unauthorized(why) => (
            "unauthorized",
            format!("dgc 说这个身份不行：{}", trim(why, 300)),
            "重新登录一次；还是不行就是账号侧的问题，不是这次调用的问题".to_string(),
        ),
        DgcError::Status { code: 400, body } => (
            "bad_request",
            format!("{}：请求本身不合法 —— {}", ep.label, trim(body, 400)),
            "看服务端那句话。常见是：音频格式不对（裸 PCM 要封 WAV 头）、文件超时长、文本超 10000 计费字符。**改参数再来，别原样重试**".to_string(),
        ),
        DgcError::Status { code: 401, body } | DgcError::Status { code: 403, body } => (
            "unauthorized",
            format!("dgc 说这个身份不行：{}", trim(body, 300)),
            // ⚠️ 走到这里意味着**已经重试过一次了**（`call_with_auth_retry`）：
            //    再试一次不会变好 ⇒ 指引是「重新登录」，不是「稍后再试」。
            "刷新 token 后重试也不行 ⇒ 需要重新登录一次；还是不行就是账号侧的问题".to_string(),
        ),
        DgcError::Status { code: 402, .. } => (
            "insufficient_balance",
            "dgc 积分不足，这次没做成".to_string(),
            "告诉用户充值；充值后自动恢复，不用改代码".to_string(),
        ),
        DgcError::Status { code: 413, .. } => (
            "too_large",
            "文件超过服务端上限（OCR 100 MiB）".to_string(),
            "压小一点再来（拆页 / 降分辨率）；本地那道闸本该先拦住，漏过来了".to_string(),
        ),
        DgcError::Status { code: 429, .. } => (
            "rate_limited",
            format!("{}被限流了（每分钟 {} 次）", ep.label, ep.per_minute),
            "等一分钟再来。⚠️ **别立刻重试** —— 那只会继续撞限流".to_string(),
        ),
        DgcError::Status { code: 502, body } => (
            "upstream_error",
            format!("dgc 的上游出错了：{}", trim(body, 400)),
            "这是**上游**抽风，不是本次参数的问题。可以等会儿再试一次；⚠️ **同一个文件别连续重试** —— 每次都会打到上游".to_string(),
        ),
        DgcError::Status { code: 503, body } => (
            "not_configured",
            format!("dgc 侧没配这个能力的 key：{}", trim(body, 300)),
            "这是**部署配置**问题（运维侧），你改不了。告诉用户即可，**别重试**".to_string(),
        ),
        DgcError::Status { code, body } => (
            "dgc_error",
            format!("dgc 返回 {code}：{}", trim(body, 400)),
            "看上面那句话；不是能自己重试就好的那种".to_string(),
        ),
        DgcError::Net(why) => (
            "network",
            format!("连不上 dgc：{}", trim(why, 300)),
            format!(
                "检查网络 / {} 是否可达。⚠️ 本端点超时 {} 秒（上游就要那么久），超时不等于失败 —— 服务端可能还在跑、可能已经计费，**别立刻重发**",
                crate::dgc_account::BASE_URL_ENV,
                ep.timeout_secs
            ),
        ),
        DgcError::BadResponse(why) => (
            "bad_response",
            format!("dgc 回的响应看不懂：{}", trim(why, 300)),
            "多半是版本不匹配（dgc 契约漂了）—— 报告出来，别自己重试".to_string(),
        ),
        DgcError::UnsupportedChannel(c) => (
            "unsupported_channel",
            format!("这个构建不支持登录通道 `{c}`"),
            "换个登录方式".to_string(),
        ),
        DgcError::Session(why) => (
            "session_error",
            format!("session 读写失败：{why}"),
            "检查 ~/.legion 的权限；坏文件可以删掉重新登录".to_string(),
        ),
    }
}

/// 按字符截断（错误正文可能是一大段 HTML）。
pub fn trim(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}…")
}

// ─────────────────────────────────────────────────────────────
// 本地预检（发请求之前拦住）
// ─────────────────────────────────────────────────────────────

/// 本地预检失败 —— **不是** dgc 的错误，所以单独一个类型
/// （措辞差异：「你这个文件不对」vs「服务端说不行」）。
#[derive(Debug, Clone)]
pub struct PrecheckError {
    pub code: &'static str,
    pub message: String,
    pub hint: String,
}

impl PrecheckError {
    fn new(code: &'static str, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.into(),
        }
    }
}

/// 检查一个待上传的文件：存在、是文件、不超上限。
///
/// ⚠️ **尺寸按字节算**（服务端的限制就是字节），不是「大小看起来差不多」。
pub fn precheck_file(
    raw_path: &str,
    max_bytes: u64,
    what: &str,
) -> Result<(PathBuf, Vec<u8>), PrecheckError> {
    let path = PathBuf::from(raw_path);
    if raw_path.trim().is_empty() {
        return Err(PrecheckError::new(
            "bad_arguments",
            "缺 `path`",
            "给一个本地文件的**绝对路径**",
        ));
    }
    let meta = std::fs::metadata(&path).map_err(|e| {
        PrecheckError::new(
            "file_not_found",
            format!("读不到 {what} {}：{e}", path.display()),
            "确认路径存在、是这个用户能读的。⚠️ 远程 URL 不行 —— 先下载到本地",
        )
    })?;
    if !meta.is_file() {
        return Err(PrecheckError::new(
            "not_a_file",
            format!("{} 不是一个文件（是目录？）", path.display()),
            "给文件的完整路径，不是目录",
        ));
    }
    if meta.len() > max_bytes {
        return Err(PrecheckError::new(
            "too_large",
            format!(
                "{what} {} 字节，超过上限 {} 字节（{:.1} MiB）",
                path.display(),
                meta.len(),
                max_bytes as f64 / 1024.0 / 1024.0
            ),
            "先在本地压小 / 拆开再上传 —— 这一步在发请求前就拦住了，**没有花钱**",
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| {
        PrecheckError::new(
            "read_failed",
            format!("读 {} 失败：{e}", path.display()),
            "检查文件权限 / 是不是被别的程序独占",
        )
    })?;
    Ok((path, bytes))
}

/// WAV 头解析出来的信息。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavInfo {
    /// 时长（秒）。`data` 块大小 / 每秒字节数。
    pub secs: f64,
    pub sample_rate: u32,
    pub bits: u16,
    pub channels: u16,
}

/// 认一下这个文件**是不是带头 WAV**，是的话顺便算出时长。
///
/// # ⚠️ 为什么要自己解（不引 `hound`）
///
/// 只为了两件事：① 在**发请求之前**挡掉 >120 秒的文件；② 认出击穿
/// 「裸 PCM 冒充 wav」这个错（TTS 的 `format=pcm` 产物就长这样）。
/// 两个判据都只需要读几十字节，引一个 crate 换不到东西。
///
/// 返回 `None` = 不是 WAV（可能是 Ogg / 裸 PCM / 别的）。**这不是错误** ——
/// Ogg Opus 是合法输入，只是本地算不出时长（服务端会算）。
pub fn parse_wav(bytes: &[u8]) -> Option<WavInfo> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12usize;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut channels = 0u16;
    let mut byte_rate = 0u32;

    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let size =
            u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        let body = i + 8;
        match id {
            b"fmt " if body + 16 <= bytes.len() => {
                channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]);
                sample_rate = u32::from_le_bytes([
                    bytes[body + 4],
                    bytes[body + 5],
                    bytes[body + 6],
                    bytes[body + 7],
                ]);
                byte_rate = u32::from_le_bytes([
                    bytes[body + 8],
                    bytes[body + 9],
                    bytes[body + 10],
                    bytes[body + 11],
                ]);
                bits = u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]);
            }
            b"data" => {
                // ⚠️ `data` 块的大小**可能写着 0xFFFFFFFF**（流式录出来的文件），
                //    那时按文件剩余长度算 —— 比「报 0 秒」有用得多。
                let declared = if size == 0 || size == usize::MAX || size > bytes.len() {
                    bytes.len() - body
                } else {
                    size
                };
                let per_sec = if byte_rate > 0 {
                    byte_rate as f64
                } else if sample_rate > 0 && bits > 0 && channels > 0 {
                    (sample_rate as f64 * channels as f64 * (bits / 8) as f64).max(1.0)
                } else {
                    return None;
                };
                return Some(WavInfo {
                    secs: declared as f64 / per_sec,
                    sample_rate,
                    bits,
                    channels,
                });
            }
            _ => {}
        }
        // 块大小可能是奇数 ⇒ 有 1 字节 padding
        i = body + size + (size & 1);
    }
    None
}

/// 计费字符数：**汉字算 2、其它算 1**（dgc 的口径）。
///
/// # ⚠️ 这是**我们自己的**近似，服务端才是权威
///
/// 只用它来「本地先挡掉明显超限的请求」（省一次 400 往返，**不省钱** ——
/// 400 本来不计费）。所以判错的方向必须偏向「放行」：
/// 我们的数**偏大**会误拒一个合法请求（用户会莫名其妙），
/// 偏小只是让服务端回 400（用户看到一句我能看懂的话）。
///
/// 汉字的范围：CJK 统一表意文字（含扩展 A）+ 兼容表意 + 扩展 B 之后的主平面。
fn is_han(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF      // 扩展 A
        | 0x4E00..=0x9FFF    // 基本区
        | 0xF900..=0xFAFF    // 兼容表意
        | 0x20000..=0x3FFFF  // 扩展 B 及以后（SIP）
    )
}

pub fn billing_chars(text: &str) -> usize {
    text.chars().map(|c| if is_han(c) { 2 } else { 1 }).sum()
}

// ────────────────────────────────────────────────
// 调用模板（三个端点共用）
// ────────────────────────────────────────────────

/// 一次调用的结果（已过 401 重试）。
pub enum Attempt {
    /// 2xx 且正文是 JSON。
    Ok(Value),
    /// 其他 —— 交给 [`explain`] 翻成人话。
    Failed(DgcError),
}

/// 发一次请求，**401/403 时作废本会话的 token 缓存再重试一次**。
///
/// # ⚠️ 为什么只重试一次
///
/// 第二次还 401 ⇒ refresh token 也废了 ⇒ 那是「重新登录」，不是「再试一次」。
/// 无限重试会让一个过期的账号把限流撞满。
///
/// # ⚠️ 作废缓存用 `invalidate_token_cache_for_self`
///
/// 不是全局那个：缓存是进程级单槽，全局清会顶掉**别的会话**刚刷好的 token
/// （`dgc_account` 里记着实测撞到的形状）。
pub fn call_with_auth_retry<F>(
    api: &crate::dgc_account::DgcAccount,
    f: F,
) -> Result<DgcResponse, DgcError>
where
    F: Fn(&crate::dgc_account::DgcAccount) -> Result<DgcResponse, DgcError>,
{
    match f(api) {
        Ok(resp) if resp.status == 401 || resp.status == 403 => {
            api.invalidate_token_cache_for_self();
            f(api)
        }
        other => other,
    }
}

/// 把一次 HTTP 结果变成 [`Attempt`]。
///
/// ⚠️ **非 2xx 也要先试一把 `detail`**：dgc 的错误信封是
/// `{"detail": "<人话>"}`，直接把整段 JSON 凸给 agent 会多一层噪音。
/// 抽不出来就原样给（服务端可能回了 HTML 网关页 —— 那也是一种信息）。
pub fn json_attempt(resp: DgcResponse) -> Attempt {
    if !resp.is_success() {
        return Attempt::Failed(DgcError::Status {
            code: resp.status,
            body: detail_or_body(&resp.body),
        });
    }
    match resp.json() {
        Ok(v) => Attempt::Ok(v),
        Err(e) => Attempt::Failed(DgcError::BadResponse(e)),
    }
}

/// 从错误信封里抠 `detail`（抽不出就返回原文）。
pub fn detail_or_body(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(d) = v.get("detail").and_then(Value::as_str) {
            return d.to_string();
        }
    }
    body.to_string()
}

// ────────────────────────────────────────────────
// 测试脚手架（三个 `*_tool` 的单元测试共用）
// ────────────────────────────────────────────────

/// 给三个工具的单测用：假传输 + 临时 home + 一个绑好它的账户。
///
/// ⚠️ **为什么放在这里而不是各工具自己的 `tests` 里**：三个工具要验的东西不同，
/// 但「怎么造一个能跑通 token 链路的账户」是同一件事 —— 抄三份的话，
/// 下次改 `DgcAccount::with_transport` 签名就只改一处。
#[cfg(test)]
pub mod testkit {
    use super::*;
    use crate::dgc_account::{
        DgcAccount, DgcRequest, DgcResult, DgcResponse, DgcTransport, SESSION_FILE,
    };
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};

    /// 脚本里的一发响应。
    #[derive(Clone)]
    pub struct Resp {
        pub status: u16,
        pub body: Vec<u8>,
        pub headers: Vec<(String, String)>,
    }

    impl Resp {
        pub fn json(status: u16, body: impl Into<String>) -> Self {
            Self {
                status,
                body: body.into().into_bytes(),
                headers: vec![("content-type".into(), "application/json".into())],
            }
        }

        /// 二进制响应（TTS 用）。`ct` 决定传输层把它归到 `body_bytes`。
        pub fn binary(status: u16, bytes: Vec<u8>, ct: &str) -> Self {
            Self {
                status,
                body: bytes,
                headers: vec![("content-type".into(), ct.to_string())],
            }
        }

        pub fn header(mut self, k: &str, v: &str) -> Self {
            self.headers.push((k.to_ascii_lowercase(), v.to_string()));
            self
        }
    }

    pub struct Fake {
        pub seen: Mutex<Vec<DgcRequest>>,
        script: Mutex<VecDeque<Resp>>,
        refreshes: AtomicUsize,
    }

    impl Fake {
        pub fn new(script: Vec<Resp>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                script: Mutex::new(script.into()),
                refreshes: AtomicUsize::new(0),
            })
        }

        /// 除刷 token 以外的请求（= 真正打到业务端点的）。
        pub fn biz(&self) -> Vec<DgcRequest> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|r| !r.path.ends_with("/v1/auth/refresh"))
                .cloned()
                .collect()
        }
    }

    impl DgcTransport for Fake {
        fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse> {
            self.seen.lock().unwrap().push(req.clone());

            // 刷 token：**无条件成功**（本模块的测试验的不是登录）
            if req.path.ends_with("/v1/auth/refresh") {
                let n = self.refreshes.fetch_add(1, Ordering::SeqCst);
                return Ok(DgcResponse {
                    status: 200,
                    body: json!({
                        "access_token": format!("a{n}"),
                        "refresh_token": format!("r{n}"),
                        "token_type": "Bearer",
                        "expires_in": 7200
                    })
                    .to_string(),
                    ..Default::default()
                });
            }

            let mut q = self.script.lock().unwrap();
            assert!(!q.is_empty(), "脚本已用尽，但又收到了请求：{req:?}");
            let r = q.pop_front().unwrap();

            // 把 Resp 转成真传输层会给的形状：按 Content-Type 分派文本 / 二进制
            let ct = r
                .headers
                .iter()
                .find(|(k, _)| k == "content-type")
                .map(|(_, v)| v.clone());
            let is_text = ct
                .as_deref()
                .map(|c| c.contains("json") || c.starts_with("text/"))
                .unwrap_or(true);
            let (body, body_bytes) = if is_text {
                (String::from_utf8_lossy(&r.body).into_owned(), None)
            } else {
                (String::new(), Some(r.body))
            };

            Ok(DgcResponse {
                status: r.status,
                body,
                body_bytes,
                headers: r.headers,
            })
        }
    }

    pub struct Fixture {
        pub dir: tempfile::TempDir,
        pub account: Arc<DgcAccount>,
        pub fake: Arc<Fake>,
        pub runtime: Arc<MediaRuntime>,
    }

    /// 临时 home + 绑了假传输的账户 + 一个媒体 runtime（agent = `t2`）。
    pub fn fixture(script: Vec<Resp>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        std::fs::write(
            &path,
            "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
        )
        .unwrap();
        let fake = Fake::new(script);
        let account = Arc::new(DgcAccount::with_transport(
            "http://dgc.test",
            fake.clone() as Arc<dyn DgcTransport>,
            &path,
        ));
        let runtime = Arc::new(MediaRuntime::new(dir.path(), Some("t2".into())));
        Fixture {
            dir,
            account,
            fake,
            runtime,
        }
    }

    // ── 造几种固定的音频 ──

    /// 一个合法 WAV（`secs` 秒、24kHz 16bit mono）。
    pub fn wav(secs: f64) -> Vec<u8> {
        let byte_rate = 48000u32;
        let data_len = (byte_rate as f64 * secs) as u32;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVE");
        v.extend_from_slice(b"fmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&24000u32.to_le_bytes());
        v.extend_from_slice(&byte_rate.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.resize(v.len() + data_len as usize, 0);
        v
    }

    /// 把字节写成一个临时文件，返回路径。
    pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart_形状对_且带_boundary() {
        let (body, ct) = multipart(&[
            Part {
                name: "file",
                filename: Some("我的录音.wav"),
                content_type: Some("audio/wav"),
                body: b"RIFFxxxx",
            },
            Part {
                name: "purpose",
                filename: None,
                content_type: None,
                body: b"text_recognition",
            },
        ]);
        let text = String::from_utf8_lossy(&body).to_string();

        // content_type 里的 boundary 必须真的出现在体里（否则服务端解析不出）
        let boundary = ct
            .split("boundary=")
            .nth(1)
            .expect("content_type 里没有 boundary");
        assert!(
            text.contains(&format!("--{boundary}\r\n")),
            "体里没有开分隔线：{text}"
        );
        assert!(
            text.ends_with(&format!("--{boundary}--\r\n")),
            "结尾分隔线不对：{text}"
        );

        // 每个字段的形状
        assert!(
            text.contains("Content-Disposition: form-data; name=\"file\"; filename=\"upload.wav\"")
        );
        assert!(text.contains("Content-Type: audio/wav"));
        assert!(text.contains("Content-Disposition: form-data; name=\"purpose\""));

        // ⚠️ 中文文件名必须被消毒成纯 ASCII（进头会坏）
        assert!(
            body.is_ascii() || !body.windows(12).any(|w| w == "我的录音".as_bytes()),
            "文件名没消毒"
        );
        assert!(text.contains("RIFFxxxx"), "文件内容丢了");
        assert!(text.contains("text_recognition"));
    }

    #[test]
    fn 文件名消毒_保留扩展名_不要路径() {
        assert_eq!(ascii_filename("我的录音.wav"), "upload.wav");
        assert_eq!(ascii_filename(r"C:\tmp\a.OGG"), "upload.OGG");
        assert_eq!(ascii_filename("no-ext"), "upload");
        // 扩展名不像扩展名（空格 / 太长）⇒ 不要
        assert_eq!(ascii_filename("a.verylongext"), "upload");
        assert_eq!(ascii_filename("a. wav"), "upload");
    }

    #[test]
    fn percent_decode_中文与坏输入() {
        assert_eq!(percent_decode("%E4%B8%AD%E6%96%87"), "中文");
        // 坏转义原样返回（不能把计费行变成空的）
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%ZZb"), "a%ZZb");
    }

    fn resp_with(pairs: &[(&str, &str)]) -> DgcResponse {
        DgcResponse {
            status: 200,
            headers: pairs
                .iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn tts_计费从响应头拼出_且_reason_被解码() {
        let r = resp_with(&[
            ("X-Dgc-Credits", "0"),
            ("X-Dgc-Balance", "42"),
            ("X-Dgc-Free", "1"),
            (
                "X-Dgc-Reason",
                "%E5%90%8C%E4%B8%80%E5%B9%82%E7%AD%89%E7%AA%97%E5%8F%A3%E5%86%85%E5%B7%B2%E6%89%A3%E8%BF%87",
            ),
        ]);
        let line = billing_line_from_headers(&r);
        assert!(line.contains("本次消耗 0 积分"), "没读到 credits：{line}");
        assert!(line.contains("余额 42"), "没读到 balance：{line}");
        // ⚠️ reason 只在 credits == 0 时拼（billing_line 的判据），并要**解码**
        assert!(
            line.contains("同一幂等窗口内已扣过"),
            "reason 没解码/没拼上：{line}"
        );
        assert!(!line.contains('%'), "reason 还是原文：{line}");
    }

    #[test]
    fn tts_响应头都没有时_说未知而不是免费() {
        let r = resp_with(&[]);
        let line = billing_line_from_headers(&r);
        assert!(line.contains("未知"), "缺头必须说未知：{line}");
        assert!(!line.contains("0 积分"), "缺头不能说成「消耗 0」：{line}");
    }

    #[test]
    fn tts_余额空串不算_0() {
        // dgc 的契约里 `X-Dgc-Balance` **可能是空串**
        let r = resp_with(&[("X-Dgc-Credits", "3"), ("X-Dgc-Balance", "")]);
        let line = billing_line_from_headers(&r);
        assert!(line.contains("本次消耗 3 积分"), "{line}");
        assert!(line.contains("余额未知"), "空串余额被当成 0 了：{line}");
    }

    fn wav_bytes(byte_rate: u32, data_len: u32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&36u32.to_le_bytes());
        v.extend_from_slice(b"WAVE");
        v.extend_from_slice(b"fmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes()); // PCM
        v.extend_from_slice(&1u16.to_le_bytes()); // mono
        v.extend_from_slice(&24000u32.to_le_bytes());
        v.extend_from_slice(&byte_rate.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes()); // block align
        v.extend_from_slice(&16u16.to_le_bytes()); // bits
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.resize(v.len() + data_len as usize, 0);
        v
    }

    #[test]
    fn wav_时长按_data_块算() {
        // 24000 采样 × 2 字节 = 48000 字节/秒；48000 字节 = 1.0 秒
        let w = wav_bytes(48000, 48000);
        let info = parse_wav(&w).expect("该认出是 WAV");
        assert!((info.secs - 1.0).abs() < 0.01, "时长算错：{}", info.secs);
        assert_eq!(info.sample_rate, 24000);
        assert_eq!(info.bits, 16);
    }

    #[test]
    fn 裸_pcm_不被认成_wav() {
        // TTS 的 format=pcm 产物：24kHz 16bit mono 裸流，没有头
        let raw = vec![0u8; 48000];
        assert!(parse_wav(&raw).is_none(), "裸 PCM 被当成 WAV 了");
    }

    #[test]
    fn 计费字符_汉字算_2_其它算_1() {
        assert_eq!(billing_chars("中文"), 4);
        assert_eq!(billing_chars("ab"), 2);
        assert_eq!(billing_chars("中a"), 3);
        assert_eq!(billing_chars("，"), 1, "全角标点不是汉字，算 1");
        assert_eq!(billing_chars(""), 0);
    }

    #[test]
    fn 本地预检_超上限在发请求前拦住() {
        let dir =
            std::env::temp_dir().join(format!("legion-media-precheck-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.bin");
        std::fs::write(&p, vec![0u8; 1024]).unwrap();

        let err = precheck_file(p.to_str().unwrap(), 512, "音频").expect_err("该被拦住");
        assert_eq!(err.code, "too_large");
        assert!(err.message.contains("超过上限"), "{}", err.message);

        // 同一个小文件、上限够 ⇒ 过，并且**字节内容真读出来了**
        let (_, bytes) = precheck_file(p.to_str().unwrap(), 2048, "音频").expect("该通过");
        assert_eq!(bytes.len(), 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 本地预检_目录不是文件() {
        let dir = std::env::temp_dir().join(format!("legion-media-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = precheck_file(dir.to_str().unwrap(), 1 << 20, "音频").expect_err("目录该被拒");
        assert_eq!(err.code, "not_a_file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
