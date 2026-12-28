//! **`legion-asr` 的声明**（issue #1490）—— dgc 托管的语音转文字。
//!
//! # 它跟谁长得像、跟谁不一样
//!
//! | 工具 | 输入 | 输出 | 花钱 |
//! |---|---|---|---|
//! | `legion-websearch` | 一段文字 | 线索（JSON） | 1 积分/次 |
//! | **`legion-asr`（本工具）** | **一个本地音频文件** | **识别文本（JSON）** | **1 积分/分钟，向上取整** |
//!
//! # ⚠️ desc 里必须写清「哪个格式能用」
//!
//! dgc 只收 **16 位 PCM WAV / Ogg Opus**。而 TTS 的 `format=pcm` 是
//! **无 header 的裸 PCM** —— 把它直接喂 ASR 会 **400**。
//! 「TTS 出的音频能不能再转回文字」的答案是：**能，但得用 `wav`**。
//! 这一条不写，agent 会拿 pcm 去试，然后照着 400 换措辞重试（每次都可能扣钱）。
//!
//! # ⚠️ 空文本 = 502，不是「用户没说话」
//!
//! dgc 的判据：空转写几乎总是录音链路故障（静音文件 / 编码错 / 通道断）。
//! 所以它把「200 + 空串」明确排除掉了。legion 这侧**不要把 502 翻成空结果** ——
//! 那会让 agent 回一句「你说的话我没听到」，而真实原因是链路坏了。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// 工具名（执行体、hook、前端都读它，别各写一份）。
pub const NAME: &str = "legion-asr";

/// 单轮最多转几次（硬闸）。
///
/// # ⚠️ 这个数是**暂定值**，等煊拍（#1490 §6.1）
///
/// 按「防循环」定，不按「防单次很大」定：
///
/// | 护栏 | 挡住什么 | 在哪 |
/// |---|---|---|
/// | 本常量 | 一轮里循环调 5 次以上 | 这里 |
/// | 文件 ≤ 8 MiB / 时长 ≤ 120 秒 | 单次特别大 | 本地，**发请求之前** |
/// | dgc 余额熔断 | 真没钱了 | 服务端 |
///
/// 5 次 ≈ 最多 10 积分（每次顶到 120 秒），跟 `legion-websearch` 原来的 5 次一个量级
/// —— 它那个 2026-12-28 已按煊拍板取消，本常量没动。
/// 拍板后只改这一行 —— 执行体读的是常量，没有第二处字面量。
pub const MAX_CALLS_PER_TURN: usize = 5;

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        // ⚠️ **≤200 字**（`toolset_desc_rules.rs` 的硬闸门），首行 ≤100。
        // 必须留下的三件事（都是**选择依据**，不是用法说明）：
        // ① 会扣积分；② 只收什么格式（否则会拿 pcm 去试）；③ 产物在返回里。
        description: Some(
            "把本地音频文件转成文字（dgc 托管 ASR）。**每次调用扣 dgc 积分**（1 积分/分钟，向上取整）。\n\
             只收 16 位 PCM WAV 或 Ogg Opus，≤8 MiB、≤120 秒。要接在 TTS 后面的话，合成时得选 `format=wav`。"
                .to_string(),
        ),
        input_schema: Some(json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "本地音频的**绝对路径**（.wav / .ogg / .opus）。不支持远程 URL —— 先下载再转"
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
