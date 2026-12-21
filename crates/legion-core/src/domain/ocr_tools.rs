//! **`legion-ocr` 的声明**（issue #1490）—— dgc 托管的图片 / PDF 文字识别。
//!
//! # ⚠️ 结果必须**落盘再读**（跟 `legion-datapro` 同一条判据）
//!
//! 一页 PDF 的识别文本可能几千字，一份几十页的直接上百 KB。
//! 塞进上下文等于「花一次钱、再烧一大截 token」，而且 agent 通常只需要其中几段。
//!
//! ⇒ 执行体把**逐页文本各写一个文件**，返回里给：
//!
//! ```text
//! page_count / provider / 落盘目录 / 每页的文件名 / 前几页的开头几行 / 计费行
//! ```
//!
//! # ⚠️ `pages` 是**上游原样透传**
//!
//! 每页可能只有 `text` + `finish_reason`，也可能带版面标记（`ref` / `box`）。
//! 所以别对结构做假设：执行体只保证「一页一个文件 + 原文不丢」，
//! 不保证「每页只有一个 text 字段」。
//!
//! # ⚠️ 按**成功页数**计费
//!
//! 1 积分 / 10 页（向上取整），`page_count = len(pages)`。
//! 拿 `page_count` 当「我该不该重试」的判据要小心：0 页 + 200 是「服务端没识别出东西」，
//! 不是「文件不合法」—— 后者是 400。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// 工具名（执行体、hook、前端都读它，别各写一份）。
pub const NAME: &str = "legion-ocr";

/// 单轮最多识别几个文件（硬闸）。
///
/// # ⚠️ 这个数是**暂定值**，等煊拍（#1490 §6.1）
///
/// 为什么是 2 而不是 5：**单次成本没有上界**。
/// 单次上限 100 MiB 的 PDF 可能有上千页 ⇒ 一次就 100+ 积分
/// （对照：`legion-datapro` 单次 0.024 元、`legion-websearch` 0.005 元）。
/// 一轮两次 = 「识别一份 + 补一张图」，够用；再多轮再说。
///
/// 拍板后只改这一行 —— 执行体读的是常量，没有第二处字面量。
pub const MAX_CALLS_PER_TURN: usize = 2;

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        // ⚠️ **≤200 字**（`toolset_desc_rules.rs` 的硬闸门），首行 ≤100。
        // 必须留下的三件事：① 会扣积分；② 结果落盘、返回是路径（否则 agent 以为没识别出来）；
        // ③ 别整份贴进回复（含身份证号 / 手机号）。
        description: Some(
            "识别图片 / PDF 里的文字（dgc 托管 OCR）。**每次调用扣 dgc 积分**（1 积分/10 页，向上取整），文件 ≤100 MiB。\n\
             逐页文本**已落盘**：先读返回里的 `pages[].file`，别整份贴进回复（可能含身份证号 / 手机号）。"
                .to_string(),
        ),
        input_schema: Some(json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "本地图片 / PDF 的**绝对路径**。不支持远程 URL —— 先下载再识别"
                },
                "purpose": {
                    "type": "string",
                    "enum": ["text_recognition", "rich_layout_recognition"],
                    "description": "`text_recognition`（默认，只要文字）/ `rich_layout_recognition`（带版面结构）。后者更贵也更慢，只有需要表格/分栏结构时才选"
                }
            },
            "required": ["path"]
        })),
        // 平台工具没有界面（D8：「形状一样」不是「它们真的一样」）
        ui_resource: None,
        // 平台工具不走 MCP、没有 `_meta` ⇒ 「没声明」是**事实**，不是占位
        visibility: None,
        entrypoints: None,
    }]
}
