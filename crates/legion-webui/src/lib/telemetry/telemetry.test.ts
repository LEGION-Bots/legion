import { describe, expect, it } from "vitest";
import { createBus } from "$lib/events/bus";
import type { DomainEvent } from "$lib/events/events";
import { attachTelemetry } from "./attach";
import { newInstallId } from "./install-id";
import { toFirstTime, toTelemetry } from "./map";
import { createReporter, memoryStorage } from "./report";
import { memoryTransport, type TelemetryEvent } from "./types";

/** 起一个 reporter，返回它收到的事件（测试里不用网络） */
function harness() {
  const { transport, sent } = memoryTransport();
  const storage = memoryStorage();
  const reporter = createReporter({ transport, storage, appVersion: "9.9.9" });
  return { reporter, sent, storage };
}

// ============ install id ============

describe("install id", () => {
  it("两次取到的是同一个（落盘了，否则留存算不出来）", () => {
    const { reporter } = harness();
    const a = reporter.installId();
    const { reporter: r2 } = harness();
    // 不同实例（不同 storage）→ 不同 id；重点是**同一实例内稳定**
    expect(a).toBe(reporter.installId());
    expect(r2.installId()).not.toBe(a);
  });

  it("格式：32 位十六进制（16 字节）", () => {
    expect(newInstallId()).toMatch(/^[0-9a-f]{32}$/);
  });

  it("⭐ 不读硬件信息 —— 两次生成互不相同（纯随机）", () => {
    expect(newInstallId()).not.toBe(newInstallId());
  });
});

// ============ report（统一出口）============

describe("report", () => {
  it("⭐ 自动补 install_id / app_version（调用点不用管）", () => {
    const { reporter, sent } = harness();
    reporter.report("workbench_opened", { workbench: "wb-web" });

    expect(sent).toHaveLength(1);
    expect(sent[0].name).toBe("workbench_opened");
    expect(sent[0].props.install_id).toBe(reporter.installId());
    expect(sent[0].props.app_version).toBe("9.9.9");
    expect(sent[0].props.workbench).toBe("wb-web");
  });

  it("⚠️ props **不**带时间戳（用协议层那个 —— 2026-10-16 煊拍，别加回来）", () => {
    const { reporter, sent } = harness();
    reporter.report("app_started");

    const keys = Object.keys(sent[0].props);
    // 时间戳由 aptabase 协议 body 顶层提供（ISO），我们**不重复存**
    expect(keys).not.toContain("at");
    expect(keys).not.toContain("ts");
    expect(keys).not.toContain("timestamp");
  });

  it("once：第二次静默跳过（标记落盘 ⇒ 重启也不重报）", () => {
    const { reporter, sent, storage } = harness();
    reporter.report("first_run", {}, { once: "first_run" });
    reporter.report("first_run", {}, { once: "first_run" });

    expect(sent).toHaveLength(1);

    // 换个 reporter 但**同一个 storage**（模拟重启）→ 仍不重报
    const { transport, sent: sent2 } = memoryTransport();
    const r2 = createReporter({ transport, storage, appVersion: "9.9.9" });
    r2.report("first_run", {}, { once: "first_run" });
    expect(sent2).toHaveLength(0);
  });

  it("transport 抛错**不炸业务**（埋点坏了不该中断应用）", () => {
    const reporter = createReporter({
      transport: () => {
        throw new Error("network down");
      },
      storage: memoryStorage(),
      appVersion: "9.9.9",
    });
    expect(() => reporter.report("app_started")).not.toThrow();
  });
});

// ============ map（映射）============

describe("toTelemetry", () => {
  it("workbench/open → workbench_opened", () => {
    expect(toTelemetry({ type: "workbench/open", workbenchId: "wb-web" })).toEqual({
      name: "workbench_opened",
      props: { workbench: "wb-web" },
    });
  });

  it("⭐⭐ 红线：chat/send 的**正文绝不进 props**", () => {
    const secret = "我的银行卡密码是 123456";
    const m = toTelemetry({ type: "chat/send", text: secret, source: "user" });

    expect(m).not.toBeNull();
    // 整个事件序列化后都不该出现正文
    expect(JSON.stringify(m)).not.toContain(secret);
    expect(JSON.stringify(m)).not.toContain("123456");
    expect(m!.props).toEqual({ source: "user" }); // 只报 source
  });

  it("切 tab / 收起展开 **不上报**（纯界面动作，会淹没真信号）", () => {
    expect(toTelemetry({ type: "workbench/activate", workbenchId: "wb-web" })).toBeNull();
    expect(toTelemetry({ type: "workbench/toggle" })).toBeNull();
  });

  it("⚠️ 工作台代说话 / 报状态 **不上报**（含用户内容）", () => {
    expect(
      toTelemetry({ type: "workbench/say", agentId: "a1", workbenchId: "wb", text: "x" }),
    ).toBeNull();
    expect(
      toTelemetry({ type: "workbench/context", agentId: "a1", workbenchId: "wb", text: "x" }),
    ).toBeNull();
  });

  it("每种领域事件都有结论（不漏 —— 漏了就是默默不上报）", () => {
    const all: DomainEvent[] = [
      { type: "agent/select", agentId: "a1" },
      { type: "workbench/open", workbenchId: "w" },
      { type: "workbench/close", workbenchId: "w" },
      { type: "workbench/activate", workbenchId: "w" },
      { type: "workbench/pin", workbenchId: "w" },
      { type: "workbench/toggle" },
      { type: "chat/send", text: "hi", source: "user" },
      { type: "workbench/say", agentId: "a1", workbenchId: "w", text: "hi" },
      { type: "workbench/context", agentId: "a1", workbenchId: "w", text: "hi" },
    ];
    // 能跑完不抛就行（每个分支都有交代）
    for (const e of all) expect(() => toTelemetry(e)).not.toThrow();
  });
});

describe("toFirstTime（新手漏斗）", () => {
  it("chat/send → first_message_sent（aha moment 门槛）", () => {
    expect(toFirstTime({ type: "chat/send", text: "你好", source: "user" })).toEqual({
      name: "first_message_sent",
      props: {},
      once: "first_message_sent",
    });
  });

  it("workbench/open → first_workbench_opened", () => {
    expect(toFirstTime({ type: "workbench/open", workbenchId: "w" })?.name).toBe(
      "first_workbench_opened",
    );
  });

  it("无关事件 → null", () => {
    expect(toFirstTime({ type: "workbench/toggle" })).toBeNull();
  });
});

// ============ attach（接线）============

describe("attachTelemetry", () => {
  it("⭐ 总线事件流 → 上报（含首次漏斗）", () => {
    const bus = createBus();
    const { reporter, sent } = harness();
    const detach = attachTelemetry(bus, reporter);

    bus.emit({ type: "workbench/open", workbenchId: "wb-web" });
    bus.emit({ type: "chat/send", text: "第一条消息", source: "user" });

    const names = sent.map((e: TelemetryEvent) => e.name);
    expect(names).toContain("workbench_opened");
    expect(names).toContain("first_workbench_opened");
    expect(names).toContain("message_sent");
    expect(names).toContain("first_message_sent");

    // ⭐ 红线：整批事件里都不该有聊天正文
    expect(JSON.stringify(sent)).not.toContain("第一条消息");

    detach();
  });

  it("首次事件只报一次（后续同类不再报 first_*）", () => {
    const bus = createBus();
    const { reporter, sent } = harness();
    attachTelemetry(bus, reporter);

    bus.emit({ type: "chat/send", text: "a", source: "user" });
    bus.emit({ type: "chat/send", text: "b", source: "user" });

    expect(sent.filter((e) => e.name === "first_message_sent")).toHaveLength(1);
    expect(sent.filter((e) => e.name === "message_sent")).toHaveLength(2);
  });

  it("detach 之后不再上报", () => {
    const bus = createBus();
    const { reporter, sent } = harness();
    const detach = attachTelemetry(bus, reporter);

    bus.emit({ type: "workbench/open", workbenchId: "w" });
    const n = sent.length;
    detach();
    bus.emit({ type: "workbench/open", workbenchId: "w" });

    expect(sent).toHaveLength(n);
  });

  it("onAny 退订干净（不残留）", () => {
    const bus = createBus();
    const { reporter } = harness();
    const detach = attachTelemetry(bus, reporter);
    detach();
    expect(bus.total()).toBe(0);
  });
});
