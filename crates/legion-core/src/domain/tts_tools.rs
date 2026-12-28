//! **`legion-tts` 的声明**（issue #1490）—— dgc 托管的文本转语音。
//!
//! # ⚠️ 这是全项目唯一「计费不走 JSON」的端点
//!
//! 音频塞进 JSON 要 base64（膨胀 33%），所以 dgc 直接回**二进制**，
//! 计费放在**响应头**（`X-Dgc-Credits` / `X-Dgc-Balance` / `X-Dgc-Free` / `X-Dgc-Reason`）。
//! 执行体侧对应读 `DgcResponse::header()`，不要去找 `billing` 字段。
//!
//! # ⚠️ 产物**落盘**，只回路径
//!
//! 一次合成的 wav 可能有几十 MB。把音频塞进上下文既没用（模型听不了）
//! 又昂贵。所以执行体写进 `data_root/tts/…` 再回路径 + 时长/字节数 + 计费行。
//!
//! # ⚠️ `format` 只有两个合法值，而且**默认 wav**
//!
//! | format | 内容 | 能干嘛 |
//! |---|---|---|
//! | `wav`（默认） | 带头 WAV | 能播、**能再喂 `legion-asr`** |
//! | `pcm` | 无头裸 PCM（24kHz 16bit mono） | 只能自己拿去封头或喂播放器 |
//!
//! 默认给 `wav` 不是偏好，是**失败成本**：选 `pcm` 之后想转文字会吃 400，
//! 而那个错因（「音频格式不对」）看不出是「我选错了 format」。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// 工具名（执行体、hook、前端都读它，别各写一份）。
pub const NAME: &str = "legion-tts";

// ⚠️ **没有单轮次数上限**（2026-12-28 煊拍板取消）。
//
// 原来这里有一道 `MAX_CALLS_PER_TURN = 3` 的硬闸（#1490 §6.1 的「暂定值」：
// 只管循环调 —— 单次价格随文本长度变，那是 `text` 的 10000 计费字符上限在管），
// 跟 websearch 那道 5 次一起被煊拍掉：「其实 legion 侧都可以去掉。不限制。
// 将来被投诉了再说。省事。」
//
// ⇒ 剩下的防线三条，**都不是**本仓的软门：
//
// | 层 | 作用 | 在哪 |
// |---|---|---|
// | ① per-agent 媒体开关（意图） | 让三个工具从 schema 消失 | `preferences.json` 的 `mediaTools` + `capability_sync.rs` |
// | ② 计费回显（知情） | 每次告诉用户花了多少 | 调用结果里的 `billing` 行 |
// | ③ **余额准入 + 欠账熔断（-10）+ 限流** | 真挡住 | **dgc 服务端**（本仓改不了，也不该重造一份） |
//
// ⚠️ 本地**输入校验**没动（`text` ≤ 10000 计费字符）—— 那是 dgc 契约的镜像，
//    删了只会把本地可读提示变成 400。

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        // ⚠️ **≤200 字**（`toolset_desc_rules.rs` 的硬闸门），首行 ≤100。
        // 必须留下的三件事：① 会扣积分（按字数）；② 产物落盘、返回的是路径；
        // ③ wav vs pcm 的后果（选错 = 拿不到能喂 ASR 的文件）。
        description: Some(
            "把文本合成语音（dgc 托管 TTS）。**每次调用扣 dgc 积分**（1 积分/100 计费字符，汉字算 2）。\n\
             音频**落盘**，返回的是文件路径 —— 别指望在返回里读到音频内容。\n\
             `format=wav`（默认）才能再喂 `legion-asr`；`pcm` 是无头裸流。"
                .to_string(),
        ),
        input_schema: Some(json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "要朗读的文本，1~10000 **计费字符**（汉字算 2、其它算 1）。纯符号/空白会被服务端 400"
                },
                "voice_id": {
                    "type": "string",
                    "enum": ["stella", "tide"],
                    "description": "音色：`stella` 女声 / `tide` 男声。不传 = stella"
                },
                "format": {
                    "type": "string",
                    "enum": ["wav", "pcm"],
                    "description": "`wav`（默认，带头、能再喂 ASR）/ `pcm`（无头裸 PCM，24kHz 16bit mono）"
                },
                "filter_markdown": {
                    "type": "boolean",
                    "description": "朗读前是否剥掉 markdown 记号（`**`、`#`、表格竖线）。默认 true —— 否则会把符号念出来"
                }
            },
            "required": ["text"]
        })),
        // 平台工具没有界面（D8：「形状一样」不是「它们真的一样」）
        ui_resource: None,
        // 平台工具不走 MCP、没有 `_meta` ⇒ 「没声明」是**事实**，不是占位
        visibility: None,
        entrypoints: None,
    }]
}
