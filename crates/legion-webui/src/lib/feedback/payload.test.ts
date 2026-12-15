import { describe, expect, it } from "vitest";
import {
  buildFeedbackPayload,
  classifyFeedbackStatus,
  CONTACT_MAX,
  MESSAGE_MAX,
  newClientId,
  validateFeedback,
  type FeedbackPayloadContext,
} from "./payload";

describe("validateFeedback", () => {
  it("空 / 全空白 ⇒ empty", () => {
    expect(validateFeedback({ message: "" })).toEqual({ ok: false, reason: "empty" });
    expect(validateFeedback({ message: "   \n\t " })).toEqual({ ok: false, reason: "empty" });
  });

  it("超过 2000 字符 ⇒ too-long；正好 2000 可以", () => {
    expect(validateFeedback({ message: "字".repeat(MESSAGE_MAX + 1) })).toEqual({
      ok: false,
      reason: "too-long",
    });
    expect(validateFeedback({ message: "字".repeat(MESSAGE_MAX) })).toEqual({ ok: true });
  });

  it("emoji 按码点算 1 个字符（跟 string.length 不一样）", () => {
    // 2000 个 emoji：`.length` 是 4000，但码点只有 2000 ⇒ 合法
    const emoji = "😀".repeat(MESSAGE_MAX);
    expect(emoji.length).toBe(4000);
    expect(validateFeedback({ message: emoji })).toEqual({ ok: true });
  });

  it("contact 超 200 ⇒ contact-too-long；不填可以", () => {
    expect(validateFeedback({ message: "hi", contact: "a".repeat(CONTACT_MAX + 1) })).toEqual({
      ok: false,
      reason: "contact-too-long",
    });
    expect(validateFeedback({ message: "hi" })).toEqual({ ok: true });
  });
});

describe("buildFeedbackPayload", () => {
  const ctx: FeedbackPayloadContext = {
    clientId: "c-1",
    sessionId: "176058888012345678",
    installId: "inst-abc",
    osName: "windows",
    appVersion: "0.8.15",
    locale: "zh-CN",
    now: () => new Date("2026-12-15T01:00:00.000Z"),
  };

  it("必填字段齐（#1557 §3）", () => {
    const p = buildFeedbackPayload({ message: "  点发送没反应  " }, ctx);
    expect(p).toEqual({
      clientId: "c-1",
      timestamp: "2026-12-15T01:00:00.000Z",
      sessionId: "176058888012345678",
      message: "点发送没反应",
      installId: "inst-abc",
      systemProps: { osName: "windows", appVersion: "0.8.15", locale: "zh-CN" },
      props: { where: "settings" },
    });
  });

  it("⭐ 没选 category / 没填 contact ⇒ 这两个键**不存在**（不是空串）", () => {
    const p = buildFeedbackPayload({ message: "hi", category: null, contact: "   " }, ctx);
    expect("category" in p).toBe(false);
    expect("contact" in p).toBe(false);
  });

  it("选了 / 填了 ⇒ 带上（contact 先 trim）", () => {
    const p = buildFeedbackPayload({ message: "hi", category: "idea", contact: "  me@x.com " }, ctx);
    expect(p.category).toBe("idea");
    expect(p.contact).toBe("me@x.com");
  });
});

describe("classifyFeedbackStatus —— 照 #1557 §3 的状态码表", () => {
  it("2xx ⇒ ok（含 200 幂等命中）", () => {
    expect(classifyFeedbackStatus(200)).toBe("ok");
    expect(classifyFeedbackStatus(201)).toBe("ok");
  });

  it("400 ⇒ invalid（不重试）", () => {
    expect(classifyFeedbackStatus(400)).toBe("invalid");
  });

  it("401 ⇒ auth（停发，提示配置错）", () => {
    expect(classifyFeedbackStatus(401)).toBe("auth");
  });

  it("429 ⇒ rate-limited（稍后重试）", () => {
    expect(classifyFeedbackStatus(429)).toBe("rate-limited");
  });

  it("5xx ⇒ retry（不可丢的那一半）", () => {
    expect(classifyFeedbackStatus(500)).toBe("retry");
    expect(classifyFeedbackStatus(503)).toBe("retry");
  });

  it("定位不到的 4xx（403/404）⇒ retry（保守：不丢用户的字）", () => {
    expect(classifyFeedbackStatus(403)).toBe("retry");
    expect(classifyFeedbackStatus(404)).toBe("retry");
  });
});

describe("newClientId", () => {
  it("是 UUID v4 的形状", () => {
    const id = newClientId();
    expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  });

  it("每次都不一样（幂等键不能撞）", () => {
    expect(newClientId()).not.toBe(newClientId());
  });
});
