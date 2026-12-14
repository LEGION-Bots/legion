/**
 * 聊天消息块朗读的**三态开关**（#1509）—— 纯逻辑，有单测。
 *
 * ## 三态（煊 2026-12-14 定）
 *
 * | 态 | 图标 | 含义 |
 * |---|---|---|
 * | `off`  | `VolumeX`  | 不自动朗读（**默认**） |
 * | `full` | `Volume2`  | 自动朗读全文 |
 * | `smart`| `Sparkles` | 自动朗读「智能」：整条 ≤300 字念全文，＞300 只念重点那几行 |
 *
 * 点一下往下推一格：关闭 → 全量 → 智能 → 关闭。
 *
 * ## ⚠️ 跟 `tts-text.ts` 的 `TtsMode` **不是同一个东西**
 *
 * - `tts-text.ts` 的 `TtsMode`（`manual` / `auto` / `smart`）是**抽取器的入参**：
 *   决定「挑哪一份文本」。
 * - 这里的三态是**用户在界面上看到的**：还多了一个「关」（抽取器不该关心开没开）。
 *
 * 换算在 `pickModeOf`（一处，别在各调用点各写一个三元）。
 */

/** 界面上那个单按钮的三态 */
export type TtsToggleMode = "off" | "full" | "smart";

/** localStorage 的键（跟主题的 `legion.theme` 同一命名习惯） */
export const TTS_MODE_KEY = "legion.ttsMode";

/** 存储里读出来的原始串 → 三态。缺省 / 垃圾值 ⇒ `off`（默认关闭）。 */
export function parseTtsToggle(raw: string | null | undefined): TtsToggleMode {
  return raw === "full" || raw === "smart" ? raw : "off";
}

/** 点一下 → 下一格：关闭 → 全量 → 智能 → 关闭 */
export function nextTtsToggle(mode: TtsToggleMode): TtsToggleMode {
  return mode === "off" ? "full" : mode === "full" ? "smart" : "off";
}

/**
 * 三态 → 抽取器的模式。
 *
 * - `full` ⇒ `auto`（念全文；`manual` / `auto` 在 `pickSpeech` 里是同一份文本）
 * - `smart` ⇒ `smart`
 * - `off` ⇒ 调用方不该走到这里（不念）；兜底给 `auto`，**不**静默变成 `smart`
 */
export function pickModeOf(mode: TtsToggleMode): "auto" | "smart" {
  return mode === "smart" ? "smart" : "auto";
}
