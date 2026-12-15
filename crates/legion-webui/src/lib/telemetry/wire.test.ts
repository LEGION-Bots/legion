import { describe, expect, it } from "vitest";
import { SDK_VERSION, toWireEvent, newSessionId } from "./wire";
import type { TelemetryEvent } from "./types";

describe("newSessionId", () => {
  it("epoch 秒 + 8 位随机（aptabase JS SDK 同算法）", () => {
    const id = newSessionId(1760588880123, () => 0.12345678);
    expect(id).toBe("1760588880" + "12345678");
    expect(id).toHaveLength(18);
  });

  it("随机数不足 8 位要补前导零（否则 sessionId 长度会漂）", () => {
    expect(newSessionId(1760588880000, () => 0.00000001)).toBe("176058888000000001");
    expect(newSessionId(1760588880000, () => 0)).toBe("176058888000000000");
  });

  it("默认用 Math.random（不注入也能出 18 位数字串）", () => {
    const id = newSessionId(Date.now());
    expect(id).toMatch(/^\d{18}$/);
  });
});

describe("toWireEvent", () => {
  const baseEvent: TelemetryEvent = {
    name: "heartbeat",
    props: { duration_sec: 3600, install_id: "inst-abc", app_version: "0.8.15", os: "windows" },
  };

  const ctx = {
    sessionId: "176058888012345678",
    appVersion: "0.8.15",
    isDebug: false,
    locale: "zh-CN",
    now: () => new Date("2026-12-15T04:28:00.123Z"),
  };

  it("线格式的五个顶层字段齐（#1557 §1）", () => {
    const w = toWireEvent(baseEvent, ctx);
    expect(w).toEqual({
      timestamp: "2026-12-15T04:28:00.123Z",
      sessionId: "176058888012345678",
      eventName: "heartbeat",
      systemProps: {
        isDebug: false,
        locale: "zh-CN",
        appVersion: "0.8.15",
        sdkVersion: SDK_VERSION,
      },
      props: baseEvent.props,
    });
  });

  it("props 原样带过去（install_id 是 DAU 的锚点，一个字不能丢）", () => {
    const w = toWireEvent(baseEvent, ctx);
    expect(w.props.install_id).toBe("inst-abc");
    expect(w.props.duration_sec).toBe(3600);
  });

  it("timestamp 是【发送那一刻】的 UTC ISO（不是事件身上存的）", () => {
    // 同一个事件、两个不同的「现在」⇒ 两条不同的 timestamp
    const a = toWireEvent(baseEvent, ctx);
    const b = toWireEvent(baseEvent, {
      ...ctx,
      now: () => new Date("2026-12-15T05:28:00.000Z"),
    });
    expect(a.timestamp).not.toBe(b.timestamp);
    expect(b.timestamp).toBe("2026-12-15T05:28:00.000Z");
  });
});
