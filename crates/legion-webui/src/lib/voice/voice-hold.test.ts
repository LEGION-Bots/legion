import { describe, it, expect } from "vitest";
import { VoiceHoldMachine, HOLD_MS } from "./voice-hold";

type Over = Partial<{
  matches: boolean;
  repeat: boolean;
  isComposing: boolean;
  keyCode: number;
  key: string;
}>;
const down = (at: number, over: Over = {}) => ({
  type: "keydown" as const,
  at,
  matches: over.matches ?? true,
  repeat: over.repeat ?? false,
  isComposing: over.isComposing ?? false,
  keyCode: over.keyCode,
  key: over.key,
});

describe("VoiceHoldMachine（语音长按手势判据，issue #1490）", () => {
  it("短按 ⇒ prevent 后 tap-space，不起语音", () => {
    const m = new VoiceHoldMachine();
    expect(m.handle(down(1000))).toEqual({ type: "prevent" });
    // 阈值前一 tick：什么也不做
    expect(m.handle({ type: "tick", at: 1000 + HOLD_MS - 1 })).toEqual({ type: "none" });
    expect(m.state).toBe("pending");
    // 松手：补空格
    expect(m.handle({ type: "keyup", at: 1000 + HOLD_MS - 1 })).toEqual({ type: "tap-space" });
    expect(m.state).toBe("idle");
  });

  it("★ 长按到阈值 ⇒ record-start，松手 ⇒ record-stop", () => {
    const m = new VoiceHoldMachine();
    m.handle(down(1000));
    expect(m.handle({ type: "tick", at: 1000 + HOLD_MS })).toEqual({ type: "record-start" });
    expect(m.state).toBe("recording");
    expect(m.handle({ type: "keyup", at: 1000 + HOLD_MS + 500 })).toEqual({ type: "record-stop", fill: true });
    expect(m.state).toBe("idle");
  });

  it("没命中绑定键 ⇒ 完全不接管（不 prevent，让浏览器打字）", () => {
    const m = new VoiceHoldMachine();
    expect(m.handle(down(1000, { matches: false }))).toEqual({ type: "none" });
    expect(m.state).toBe("idle");
  });

  it("输入法组字中（isComposing 标准标志）⇒ 不接管", () => {
    const m = new VoiceHoldMachine();
    expect(m.handle(down(1000, { isComposing: true }))).toEqual({ type: "none" });
    expect(m.state).toBe("idle");
  });

  it("★ WKWebView：isComposing=false 但 keyCode 229 ⇒ 不接管（空格选字不误触语音）", () => {
    const m = new VoiceHoldMachine();
    // compositionend 早于空格 keydown 触发 ⇒ 判据拿到的 isComposing 已是 false，
    // 但 IME 触发的 keydown 恒为 229（物理空格键永不产生）—— 靠它兜底。
    expect(m.handle(down(1000, { isComposing: false, keyCode: 229, key: " " }))).toEqual({
      type: "none",
    });
    expect(m.state).toBe("idle");
  });

  it("Process / Unidentified 键名兜底 ⇒ 不接管", () => {
    const m = new VoiceHoldMachine();
    expect(m.handle(down(1000, { key: "Process" }))).toEqual({ type: "none" });
    expect(m.handle(down(1000, { key: "Unidentified" }))).toEqual({ type: "none" });
    expect(m.state).toBe("idle");
  });

  it("★ 负向对照：实体空格键（keyCode 32 / key 空格）照常接管，语音键不失效", () => {
    const m = new VoiceHoldMachine();
    expect(m.handle(down(1000, { keyCode: 32, key: " " }))).toEqual({ type: "prevent" });
    expect(m.state).toBe("pending");
  });

  it("OS repeat keydown ⇒ 不重置计时、不重复触发", () => {
    const m = new VoiceHoldMachine();
    m.handle(down(1000));
    expect(m.handle(down(1200, { repeat: true }))).toEqual({ type: "none" });
    // 仍按第一次 1000 计时：1259 不触发，1260 触发
    expect(m.handle({ type: "tick", at: 1259 })).toEqual({ type: "none" });
    expect(m.handle({ type: "tick", at: 1260 })).toEqual({ type: "record-start" });
  });

  it("pending 中失焦 ⇒ 补空格收尾，不留悬空计时", () => {
    const m = new VoiceHoldMachine();
    m.handle(down(1000));
    expect(m.handle({ type: "cancel" })).toEqual({ type: "tap-space" });
    expect(m.state).toBe("idle");
    // 取消后再来 tick 不会误触发
    expect(m.handle({ type: "tick", at: 9999 })).toEqual({ type: "none" });
  });

  it("★ 录音中失焦 ⇒ record-stop 停麦，且不因后续 keyup 二次触发", () => {
    const m = new VoiceHoldMachine();
    m.handle(down(1000));
    m.handle({ type: "tick", at: 1260 });
    expect(m.handle({ type: "cancel" })).toEqual({ type: "record-stop", fill: false });
    expect(m.handle({ type: "keyup", at: 2000 })).toEqual({ type: "none" });
  });

  it("idle 下的 keyup / cancel 是 no-op", () => {
    const m = new VoiceHoldMachine();
    expect(m.handle({ type: "keyup", at: 1000 })).toEqual({ type: "none" });
    expect(m.handle({ type: "cancel" })).toEqual({ type: "none" });
  });
});
