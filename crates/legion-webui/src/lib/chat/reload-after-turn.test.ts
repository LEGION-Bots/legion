import { describe, expect, it } from "vitest";

import { shouldReloadAfterTurnEnd } from "./reload-after-turn";

/**
 * 四道闸、一条正例 —— **每一格都要有断言**。
 *
 * ⚠️ 只测正例（归属对上、没半截 ⇒ 读）的话，把这个函数写成 `return true`
 * 也全绿 —— 而那正好是「别的伙伴跑完一轮就把你在看的那份重置」那个 bug。
 * ⇒ 三条「不读」各自单独一条，谁被改坏谁变红。
 */
describe("shouldReloadAfterTurnEnd（一轮落库后要不要重读当前会话）", () => {
  const base = { eventAgent: "t1", viewing: "t1", hasLiveStream: false };

  it("⭐ 归属对上、且没有正在流的一轮 ⇒ 读", () => {
    expect(shouldReloadAfterTurnEnd(base)).toBe(true);
  });

  it("别的伙伴跑完了 ⇒ 不读（重读会把你看的那份重置回首屏）", () => {
    expect(shouldReloadAfterTurnEnd({ ...base, eventAgent: "t2" })).toBe(false);
  });

  it("事件没说清是谁 ⇒ 不读（不猜目标）", () => {
    expect(shouldReloadAfterTurnEnd({ ...base, eventAgent: undefined })).toBe(false);
  });

  it("没在看任何会话 ⇒ 不读", () => {
    expect(shouldReloadAfterTurnEnd({ ...base, viewing: "" })).toBe(false);
  });

  it("⚠️ 正在吐的那一轮还在 ⇒ 不读（库里没有半截，读了会抹掉）", () => {
    expect(shouldReloadAfterTurnEnd({ ...base, hasLiveStream: true })).toBe(false);
  });

  it("空串归属（不是 undefined，但同样没说清）⇒ 不读", () => {
    expect(shouldReloadAfterTurnEnd({ ...base, eventAgent: "" })).toBe(false);
  });
});
