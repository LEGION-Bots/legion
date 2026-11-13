//! **`legion_fetch` 的声明**（issue #441）—— 纯 HTTP 抓网页正文。
//!
//! # 它补的是哪一档
//!
//! legion 抓网页原来只有两条路，中间那档是空的：
//!
//! | 路 | 问题 |
//! |---|---|
//! | `bash curl` | 拿到原始 HTML。rust doc 931KB 里 90% 是导航和内联 JS，agent 读不了 |
//! | `legion_browser` | 真 Edge。重、**单会话**（开第二个把第一个关掉）、还要吃端口/锁那套事故面 |
//! | **`legion_fetch`（本工具）** | **纯 HTTP、可并发、不出进程、不占浏览器会话** |
//!
//! # 跟 `legion_browser` 的分工（工具描述里必须写清，否则 agent 以为它能抓一切）
//!
//! 纯 HTTP 拿到的是**服务器给的那份 HTML** ⇒ 这三类拿不到：
//!
//! - **SPA**（前端渲染）—— 拿到的是空壳
//! - **要登录的** —— 拿到的是登录页
//! - **反爬** —— 拿到的是拦截页
//!
//! 这三类仍走 `legion_browser`。
//!
//! # ⚠️ 为什么不照抄 hermes 的 `WebFetchTool`
//!
//! 它带 `method` / `headers` / `body` / `format` 四件套，是给 agent 当 curl 用 ——
//! **那是把 bash 重写一遍，不该包成工具**。这里只做一件事：GET 一个 URL → 返回正文。
//!
//! 参数里只有两个：`url` 必填；`mode` 可选（`text` 默认 / `html`）。
//!
//! # ⚠️ 提取失败必须能被发现（这是本工具最典型的失效形态）
//!
//! 实测 `dom_smoothie` 在 GitHub 仓库首页上：HTTP 200、title 正确、excerpt 正确，
//! **但正文只抽出 1565 字符（原始 320KB，压缩率 0.5%）** —— 看着像成功，
//! 其实只抽到 README 一段。同类工具 `mcp-server-fetch` 在 rust doc 上
//! 回退后只返回 933 字符。
//!
//! ⇒ 返回里必须带 `extracted` + 两个大小，让 agent 自己判断拿到的是正文还是空壳。
//! **不替它硬编码阈值** —— 一篇短的正常页面和一篇抽失败的页面，字符数可能一样，
//! 给原始大小让它自己看压缩率才是诚实的。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// `legion_fetch` 工具的名字（执行体那边也要用，别各写一份）。
pub const NAME: &str = "legion_fetch";

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        description: Some(
            "抓一个网页的**正文**：纯 HTTP GET，可并发、不出进程、不占浏览器会话。\n\
             \n\
             只做一件事 —— `legion_fetch({url})` 就够。拿到的不是原始 HTML，\
             而是剥掉导航/侧栏/广告之后的正文（Readability 那一套）。\n\
             \n\
             · `url` —— 必填。要带 scheme（`https://…`）。支持 `http` / `file://` /\
             内网地址（`127.0.0.1` 也能抓，跟 `bash curl` 一样）\n\
             · `mode` —— 可选。`text`（默认，纯文本）/ `html`（带标签的正文，\
             token 大约 3 倍）。想要啃结构时才用 `html`\n\
             \n\
             **返回里的字段**：\n\
             \n\
             · `text` 或 `html` —— 正文（按 mode）\n\
             · `title` / `byline` / `site_name` / `excerpt` —— 元信息，可能为 null\n\
             · `extracted` —— **正文有没有真抽到**。false ⇒ 别信上面那些元信息，\
             内容基本是空的\n\
             · `raw_chars` / `content_chars` —— 原始 HTML 字符数 / 正文字符数。\
             **自己看压缩率**：低于 1%（比如 GitHub 仓库首页 320KB → 1.5K）说明\
             这页是导航堆出来的，抽到的只是一小段\n\
             · `compression` —— 上面两个的比值，方便直接判断\n\
             \n\
             ⚠️ **这三类它抓不到**，别浪费时间，直接换 `legion_browser`：\n\
             ① SPA（前端渲染）拿到的是空壳 ② 要登录的拿到的是登录页\
             ③ 反爬的拿到的是拦截页\n\
             \n\
             ⚠️ **`extracted: false` 时不要替这页编内容** —— 如实告诉用户抓不到，\
             或者换 `legion_browser` / `bash curl` 再试。\n\
             \n\
             ⚠️ 它**不执行 JS、不带 cookie、不会登录**。要交互（点、填、翻页）\
             一律走 `legion_browser`。"
                .to_string(),
        ),
        input_schema: Some(json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "要抓的 URL（必须带 scheme，如 https://example.com/page）"
                },
                "mode": {
                    "type": "string",
                    "enum": ["text", "html"],
                    "description": "返回正文的形式。text（默认）= 纯文本；html = 保留标签的正文，token 约 3 倍"
                }
            },
            "required": ["url"]
        })),
        // 平台工具没有界面（D8：「形状一样」不是「它们真的一样」）
        ui_resource: None,
        // 平台工具不走 MCP、没有 `_meta` ⇒ 「没声明」是**事实**，不是占位
        visibility: None,
    }]
}
