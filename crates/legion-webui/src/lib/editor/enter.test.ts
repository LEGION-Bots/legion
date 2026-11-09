import { describe, it, expect } from "vitest";
import { decideEnter, DOUBLE_ENTER_MS, SUBMIT_MODE_ORDER, type EnterInput, type SubmitMode } from "./enter";

/**
 * 造一个 keydown 输入。默认是「干净的裸 Enter」，
 * 各用例只覆盖自己要动的那一两个字段 —— 免得每个用例都抄一遍 6 个字段。
 */
function key(over: Partial<EnterInput> = {}): EnterInput {
  return {
    key: "Enter",
    shiftKey: false,
    metaKey: false,
    ctrlKey: false,
    isComposing: false,
    keyCode: 13,
    ...over,
  };
}

/** 跑一次判定，返回 decision（大多数用例只关心这个） */
function decide(
  mode: SubmitMode,
  over: Partial<EnterInput> = {},
  opts: Partial<{ lastEnterAt: number; now: number; singleLine: boolean; hasContent: boolean }> = {},
) {
  return decideEnter(key(over), {
    mode,
    lastEnterAt: 0,
    now: 1000,
    singleLine: false,
    hasContent: true,
    ...opts,
  });
}

describe("decideEnter — 非 Enter 键", () => {
  it("别的键一律 ignore（不能拦，否则所有按键都失效）", () => {
    expect(decide("send", { key: "a" }).decision).toBe("ignore");
    expect(decide("send", { key: "Backspace" }).decision).toBe("ignore");
  });
});

describe("decideEnter — IME 双保险（最严重的一类回归）", () => {
  it("isComposing 时 ignore —— 选字回车不能发送", () => {
    expect(decide("send", { isComposing: true }).decision).toBe("ignore");
    expect(decide("double-enter", { isComposing: true }).decision).toBe("ignore");
  });

  it("keyCode 229 时 ignore —— WebKit 上 compositionend 早于 keydown", () => {
    expect(decide("send", { keyCode: 229 }).decision).toBe("ignore");
    expect(decide("cmd-enter", { keyCode: 229, ctrlKey: true }).decision).toBe("ignore");
  });

  it("⚠️ IME 时按两下 Enter 也不能发送（双击判定必须在 IME 之后）", () => {
    // 第一下：被 IME 挡掉，且**不能**记时间
    const first = decide("double-enter", { isComposing: true }, { now: 1000 });
    expect(first.decision).toBe("ignore");
    expect(first.nextLastEnterAt).toBe(0);

    // 第二下紧随其后：仍然是 ignore（没有待判定的第一下）
    const second = decide("double-enter", { isComposing: true }, { now: 1010 });
    expect(second.decision).toBe("ignore");
    expect(second.nextLastEnterAt).toBe(0);
  });
});

describe("decideEnter — send 档（回车直发）", () => {
  it("裸 Enter ⇒ 发送", () => {
    expect(decide("send").decision).toBe("submit");
  });

  it("Shift+Enter ⇒ 换行（多行）", () => {
    expect(decide("send", { shiftKey: true }).decision).toBe("newline");
  });

  it("Shift+Enter ⇒ 还是发送（单行没有换行可插）", () => {
    expect(decide("send", { shiftKey: true }, { singleLine: true }).decision).toBe("submit");
  });
});

describe("decideEnter — cmd-enter 档（Ctrl/Cmd+Enter 发送）", () => {
  it("Ctrl+Enter ⇒ 发送", () => {
    expect(decide("cmd-enter", { ctrlKey: true }).decision).toBe("submit");
  });

  it("Cmd+Enter ⇒ 发送（macOS）", () => {
    expect(decide("cmd-enter", { metaKey: true }).decision).toBe("submit");
  });

  it("裸 Enter ⇒ 换行", () => {
    expect(decide("cmd-enter").decision).toBe("newline");
  });

  it("Shift+Enter ⇒ 换行", () => {
    expect(decide("cmd-enter", { shiftKey: true }).decision).toBe("newline");
  });
});

describe("decideEnter — newline 档（Enter 永远换行）", () => {
  it("裸 Enter ⇒ 换行", () => {
    expect(decide("newline").decision).toBe("newline");
  });

  it("Ctrl+Enter 也换行（这档就是「只能点按钮发送」）", () => {
    expect(decide("newline", { ctrlKey: true }).decision).toBe("newline");
  });
});

describe("decideEnter — double-enter 档（双击发送）", () => {
  it("第一次 ⇒ 换行，并记下时刻", () => {
    const r = decide("double-enter", {}, { now: 1000 });
    expect(r.decision).toBe("newline");
    expect(r.nextLastEnterAt).toBe(1000);
  });

  it("窗口内第二次 ⇒ 发送", () => {
    const r = decide("double-enter", {}, { lastEnterAt: 1000, now: 1000 + DOUBLE_ENTER_MS - 1 });
    expect(r.decision).toBe("submit");
  });

  it("发送后时间戳清零（避免第三次连按又触发一次发送）", () => {
    const r = decide("double-enter", {}, { lastEnterAt: 1000, now: 1100 });
    expect(r.decision).toBe("submit");
    expect(r.nextLastEnterAt).toBe(0);
  });

  it("超出窗口 ⇒ 不算双击，重新计时", () => {
    const r = decide("double-enter", {}, { lastEnterAt: 1000, now: 1000 + DOUBLE_ENTER_MS });
    expect(r.decision).toBe("newline");
    expect(r.nextLastEnterAt).toBe(1000 + DOUBLE_ENTER_MS);
  });

  it("Shift+Enter ⇒ 换行，且**不**累计双击（不会「Shift+Enter 然后 Enter」就发出去）", () => {
    const r = decide("double-enter", { shiftKey: true }, { lastEnterAt: 1000, now: 1100 });
    expect(r.decision).toBe("newline");
    expect(r.nextLastEnterAt).toBe(0);
  });

  it("⚠️ 空内容时第二次也不发送 —— 用户会看到「按了没反应」", () => {
    const r = decide("double-enter", {}, { lastEnterAt: 1000, now: 1100, hasContent: false });
    expect(r.decision).toBe("newline");
    expect(r.nextLastEnterAt).toBe(0);
  });

  it("连续按三下 ⇒ 第二下发送并清零，第三下重新当第一次", () => {
    const r1 = decide("double-enter", {}, { now: 1000 });
    expect(r1.nextLastEnterAt).toBe(1000);

    const r2 = decide("double-enter", {}, { lastEnterAt: r1.nextLastEnterAt, now: 1100 });
    expect(r2.decision).toBe("submit");
    expect(r2.nextLastEnterAt).toBe(0);

    const r3 = decide("double-enter", {}, { lastEnterAt: r2.nextLastEnterAt, now: 1150 });
    expect(r3.decision).toBe("newline");
  });
});

describe("SUBMIT_MODE_ORDER", () => {
  it("四档都在，且从「易误发」到「不易误发」排列", () => {
    expect(SUBMIT_MODE_ORDER).toEqual(["send", "cmd-enter", "double-enter", "newline"]);
  });
});
