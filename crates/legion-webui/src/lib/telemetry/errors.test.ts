import { describe, expect, it } from "vitest";
import {
  classifyError,
  shouldReportError,
  toErrorPayload,
  MAX_DISTINCT_ERRORS,
  type ErrorPayloadContext,
} from "./errors";

describe("classifyError —— 红线：只送分类", () => {
  it("window.error：只留类名，模板拼分类串", () => {
    const e = new TypeError("Cannot read properties of undefined (reading 'x')");
    expect(classifyError("window.error", e)).toEqual({
      errorType: "TypeError",
      message: "uncaught TypeError",
      severity: "error",
    });
  });

  it("unhandledrejection：Error 取 name", () => {
    const e = new RangeError("boom");
    expect(classifyError("unhandledrejection", e)).toEqual({
      errorType: "RangeError",
      message: "unhandledrejection RangeError",
      severity: "error",
    });
  });

  it("unhandledrejection：非 Error（字符串 / null）→ unknown，不猜", () => {
    expect(classifyError("unhandledrejection", "something broke")).toEqual({
      errorType: "unknown",
      message: "unhandledrejection unknown",
      severity: "error",
    });
    expect(classifyError("unhandledrejection", null).errorType).toBe("unknown");
    expect(classifyError("window.error", undefined).errorType).toBe("unknown");
  });

  it("ResizeObserver loop（ev.error 为 null，只有固定文案）→ 可辨认分类，不再是 unknown", () => {
    expect(classifyError("window.error", "ResizeObserver loop completed with undelivered notifications.")).toEqual({
      errorType: "ResizeObserverLoop",
      message: "uncaught ResizeObserverLoop",
      severity: "error",
    });
    expect(classifyError("window.error", "ResizeObserver loop limit exceeded").errorType).toBe(
      "ResizeObserverLoop",
    );
  });

  it("Script error.（跳源脚本）→ ScriptError", () => {
    expect(classifyError("window.error", "Script error.")).toEqual({
      errorType: "ScriptError",
      message: "uncaught ScriptError",
      severity: "error",
    });
  });

  it("白名单只认逐字相等 —— 近似 / 夹带原文的字符串仍是 unknown", () => {
    expect(
      classifyError("window.error", "ResizeObserver loop completed with undelivered notifications. secret").errorType,
    ).toBe("unknown");
    expect(classifyError("window.error", "Script error. /Users/kalul").errorType).toBe("unknown");
    expect(classifyError("window.error", "ResizeObserver loop").errorType).toBe("unknown");
  });

  it("⭐ 原文永远不进分类 —— 含路径 / 密钥的异常，序列化后一个字都不出现", () => {
    const secret = "/Users/kalul/.legion/profiles/t1/secrets/gitea_access_token Bearer xxxx";
    const e = new TypeError(`failed to read ${secret}`);
    const out = JSON.stringify(classifyError("window.error", e));
    expect(out).not.toContain("secrets");
    expect(out).not.toContain("Bearer");
    expect(out).not.toContain("kalul");
    expect(out).not.toContain("failed to read");
  });

  it("name 被设成长文本时截到 40 字符（不给长文本留口子）", () => {
    const e = new Error("x");
    e.name = "A".repeat(100);
    expect(classifyError("window.error", e).errorType).toHaveLength(40);
  });
});

describe("shouldReportError —— 去重 + 封顶", () => {
  it("同一分类只报第一次", () => {
    const seen = new Set<string>();
    expect(shouldReportError(seen, "Error|uncaught Error")).toBe(true);
    expect(shouldReportError(seen, "Error|uncaught Error")).toBe(false);
    expect(shouldReportError(seen, "TypeError|uncaught TypeError")).toBe(true);
  });

  it("最多 MAX_DISTINCT_ERRORS 种分类", () => {
    const seen = new Set<string>();
    for (let i = 0; i < MAX_DISTINCT_ERRORS; i++) {
      expect(shouldReportError(seen, `kind-${i}`)).toBe(true);
    }
    expect(shouldReportError(seen, "one-too-many")).toBe(false);
  });
});

describe("toErrorPayload", () => {
  const ctx: ErrorPayloadContext = {
    sessionId: "176058888012345678",
    osName: "windows",
    appVersion: "0.8.15",
    isDebug: false,
    installId: "inst-abc",
    now: () => new Date("2026-12-15T07:20:00.000Z"),
  };

  it("字段齐（#1557 §2）+ 没有 stack（红线：不带栈原文）", () => {
    const p = toErrorPayload(classifyError("window.error", new TypeError("x")), ctx, "window.error");
    expect(p).toEqual({
      timestamp: "2026-12-15T07:20:00.000Z",
      sessionId: "176058888012345678",
      severity: "error",
      errorType: "TypeError",
      message: "uncaught TypeError",
      systemProps: { osName: "windows", appVersion: "0.8.15", isDebug: false },
      props: { install_id: "inst-abc", where: "webui", hook: "window.error" },
    });
    expect("stack" in p).toBe(false);
  });

  it("hook 记下是哪个钩子（两条上报通道分得开）", () => {
    const p = toErrorPayload(classifyError("unhandledrejection", "x"), ctx, "unhandledrejection");
    expect(p.props.hook).toBe("unhandledrejection");
    expect(p.message).toBe("unhandledrejection unknown");
  });
});
