/**
 * 「这条消息现在要不要念」的**判据**（#1509）—— 纯函数，有单测。
 *
 * 从「一条消息的 markdown」+「界面三态」→「念什么 / 为什么不念」。
 * 真正的合成 + 播放 + toast 在 `tts-speak.ts`（那部分碰 IPC / Audio / 全局 toast，不进单测）。
 *
 * ## 为什么单独一个文件
 *
 * `tts-text.ts` 只管「抽文本」（给定文本 + 模式 → 挑哪份）；
 * `tts-mode.ts` 只管「三态」（off / full / smart）。
 * 这里是把两边接起来的那一句判据 —— 单独放，测试不用拉 IPC。
 */

import { pickModeOf, type TtsToggleMode } from "./tts-mode";
import { pickSpeech } from "./tts-text";

export type SpeakPlan =
  | { kind: "speak"; text: string; via: "all" | "highlights" }
  | {
      kind: "skip";
      /**
       * - `off`         —— 开关是关的（默认）
       * - `empty`       —— 抽不出可念的字（纯工具轮 / 空消息）
       * - `no-highlight`—— 智能模式下 ＞300 字且零重点 ⇒ 静音（**不**弹 toast）
       * - `too-long`    —— 超计费字符上限 ⇒ 不念，UI 弹 toast（煊 2026-12-14 定）
       */
      reason: "off" | "empty" | "no-highlight" | "too-long";
    };

/**
 * 一条消息 + 当前三态 ⇒ 念不念、念什么。
 *
 * ⚠️ `report` 传的是**界面显示的那段正文**（`extractReportText(message)` 的产物）——
 *    跟 `<MarkdownBody>` 同一份源，不另拼一套。
 */
export function planSpeak(report: string | null | undefined, mode: TtsToggleMode): SpeakPlan {
  if (mode === "off") return { kind: "skip", reason: "off" };
  const pick = pickSpeech(report ?? "", pickModeOf(mode));
  if (!pick.speak) return { kind: "skip", reason: pick.reason };
  return { kind: "speak", text: pick.text, via: pick.via };
}
