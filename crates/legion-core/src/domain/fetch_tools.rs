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
             ⚠️ 不执行 JS、不带 cookie、不会登录 —— SPA / 要登录的 / 反爬的抓不到，换 `legion_browser`。\n\
             ⚠️ 返回 `extracted: false` 表示没抽到正文 —— 别替这页编内容。\n\
             ⚠️ 要交互（点、填、翻页）一律走 `legion_browser`。"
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
        entrypoints: None,
    }]
}
