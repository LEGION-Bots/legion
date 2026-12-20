/**
 * 语音输入的长按手势状态机 —— 纯逻辑，不碰 DOM / 媒体 API（issue #1490 A 阶段）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么抽成状态机
 * ══════════════════════════════════════════════════════════════
 *
 * 「短按 = 普通空格，长按 = 语音，录音中失焦 = 停」这几条判据散在组件的
 * keydown/keyup/timer 里就会互相踩（尤其是「授权期间已经松手」「失焦后
 * 定时器还在」这类竞态）。抽成一个吃事件、吐 action 的纯机：
 *
 *   · 判据能单测（先证明会红，再证明会绿）
 *   · 组件只负责「执行 action」—— 开麦 / 补空格 / 回填，不再做判断
 *
 * ⚠️ 时间全部由事件带 `at`（毫秒），状态机自己不读时钟 —— 单测可喂假时间。
 */

import { isImeComposing } from "../ime";

/** 长按阈值：按下到这个时长才认语音；短于它按普通键处理。 */
export const HOLD_MS = 260;

export type VoiceHoldEvent =
  | {
      type: "keydown";
      at: number;
      /** 这次 keydown 是否命中绑定的语音键 */
      matches: boolean;
      /** OS 按住不放的重复派发 —— 忽略，不重置计时 */
      repeat: boolean;
      /**
       * 输入法组字相关原始字段 —— 判定交给 isImeComposing（四标志）。
       * ⚠️ macOS WKWebView 上 compositionend 早于空格 keydown，isComposing
       *    会提前变 false，必须靠 keyCode 229 兜底，不能单看 isComposing。
       */
      isComposing: boolean;
      keyCode?: number;
      key?: string;
    }
  | { type: "keyup"; at: number }
  | { type: "tick"; at: number }
  | { type: "cancel" }; // 失焦 / 卸载：无条件收尾

export type VoiceHoldAction =
  | { type: "none" }
  /** 命中键：阻止默认（否则空格先上屏，长按时再拦已经晚了） */
  | { type: "prevent" }
  /** 短按结束：调用方补一个普通空格 */
  | { type: "tap-space" }
  /** 长按成立：开始录音 */
  | { type: "record-start" }
  /** 录音结束：调用方停麦、关流；fill=true 才回填（失焦取消不填） */
  | { type: "record-stop"; fill: boolean };

type Phase = "idle" | "pending" | "recording";

export class VoiceHoldMachine {
  private phase: Phase = "idle";
  private downAt = 0;

  get state(): Phase {
    return this.phase;
  }

  handle(e: VoiceHoldEvent): VoiceHoldAction {
    switch (e.type) {
      case "keydown": {
        // 组字 / 重复 / 没命中：完全不接管，让输入法与浏览器自己走
        if (isImeComposing(e) || e.repeat || !e.matches) return { type: "none" };
        // 已经在 pending（真正的第一次）或 recording（按住不放）时，重复 keydown 一律忽略
        if (this.phase !== "idle") return { type: "none" };
        this.phase = "pending";
        this.downAt = e.at;
        return { type: "prevent" };
      }

      case "tick": {
        if (this.phase !== "pending") return { type: "none" };
        if (e.at - this.downAt < HOLD_MS) return { type: "none" };
        this.phase = "recording";
        return { type: "record-start" };
      }

      case "keyup": {
        if (this.phase === "pending") {
          // 阈值前松手 = 短按：补普通空格，不起语音
          this.phase = "idle";
          return { type: "tap-space" };
        }
        if (this.phase === "recording") {
          this.phase = "idle";
          return { type: "record-stop", fill: true };
        }
        return { type: "none" };
      }

      case "cancel": {
        if (this.phase === "idle") return { type: "none" };
        // pending 被取消：补一个空格（用户本来在打字）；recording 被取消：停麦但不回填
        const was = this.phase;
        this.phase = "idle";
        return was === "pending" ? { type: "tap-space" } : { type: "record-stop", fill: false };
      }
    }
  }
}
