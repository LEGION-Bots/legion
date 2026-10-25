import { describe, expect, it } from "vitest";
import { createBus } from "$lib/events/bus";
import type { DomainEvent } from "$lib/events/events";
import { attachTelemetry } from "./attach";
import { newInstallId } from "./install-id";
import { toFirstTime, toTelemetry } from "./map";
import { pickTelemetryEnv } from "./env";
import { createReporter, memoryStorage } from "./report";
import { memoryTransport, type TelemetryEvent } from "./types";

/** 起一个 reporter，返回它收到的事件（测试里不用网络） */
function harness() {
  const { transport, sent } = memoryTransport();
  const storage = memoryStorage();
  const reporter = createReporter({
    transport,
    storage,
    appVersion: "9.9.9",
    os: "test-os",
  });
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

  /**
   * OS 维度（issue #2）。
   *
   * ⚠️ 为什么这条必须存在：`os` 是 SDK `systemProps` **拿不到**的字段
   * （JS SDK 在浏览器/Tauri 里不发 UA）—— 一旦它没进 props，
   * 「平台分布 / 按平台看留存」就永远做不了，而且**不会有任何报错**。
   */
  it("⭐ 自动补 os（OS 维度 —— SDK 拿不到，只能我们自己带）", () => {
    const { reporter, sent } = harness();
    reporter.report("app_started");

    expect(sent[0].props.os).toBe("test-os");
  });

  // ============ 环境字段不可被调用点覆盖（issue #66）============
  //
  // ⚠️ 这组的判据：**环境事实由出口说了算**，调用点无权改。
  //    原先 `...props` 展开在最后 ⇒ 后写的赢 ⇒ 三字段全能被覆盖（实测过）。
  //    `install_id` 是后台算留存的**唯一锚点**，被污染 = 当天数据作废，
  //    而埋点数据一次性，发现时补不回来。

  it("⚠️ 调用点传 install_id 覆盖不了环境值（留存锚点不可污染）", () => {
    const { reporter, sent } = harness();
    reporter.report("app_started", { install_id: "伪造id" });

    expect(sent[0].props.install_id).toBe(reporter.installId());
    expect(sent[0].props.install_id).not.toBe("伪造id");
  });

  it("⚠️ 调用点传 app_version 覆盖不了环境值", () => {
    const { reporter, sent } = harness();
    reporter.report("app_started", { app_version: "伪造版本" });

    expect(sent[0].props.app_version).toBe("9.9.9");
  });

  it("⚠️ 调用点传 os 覆盖不了环境值", () => {
    const { reporter, sent } = harness();
    reporter.report("app_started", { os: "伪造OS" });

    expect(sent[0].props.os).toBe("test-os");
  });

  it("⚠️ 三个一起传也覆盖不了（#66 的原始复现用例）", () => {
    const { reporter, sent } = harness();
    reporter.report("evil", {
      os: "伪造OS",
      install_id: "伪造id",
      app_version: "伪造版本",
    });

    expect(sent[0].props).toEqual({
      install_id: reporter.installId(),
      app_version: "9.9.9",
      os: "test-os",
    });
  });

  it("⭐ 但**业务字段**照常传得进去（修复不能把 props 一锅端）", () => {
    const { reporter, sent } = harness();
    reporter.report("workbench_opened", {
      workbench: "wb-web",
      count: 3,
      isFirst: true,
      os: "伪造OS", // 环境字段被拒
    });

    // 业务字段原样保留
    expect(sent[0].props.workbench).toBe("wb-web");
    expect(sent[0].props.count).toBe(3);
    expect(sent[0].props.isFirst).toBe(true);
    // 环境字段仍是环境值
    expect(sent[0].props.os).toBe("test-os");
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
    const r2 = createReporter({ transport, storage, appVersion: "9.9.9", os: "test-os" });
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
      os: "test-os",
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

// ============ 环境降级（issue #2）============

describe("pickTelemetryEnv —— 从壳拿的环境值怎么挑", () => {
  const ok = <T,>(v: T) => ({ status: "fulfilled", value: v }) as const;
  const fail = (e: unknown) => ({ status: "rejected", reason: e }) as const;

  it("都成功 ⇒ 原样用上", () => {
    const env = pickTelemetryEnv(ok("1.2.3"), ok({ osName: "windows", arch: "x86_64" }));
    expect(env).toEqual({ appVersion: "1.2.3", os: "windows" });
  });

  it("⭐ osInfo 失败（外部 viewer 走的就是这条）⇒ os 降级 unknown，版本不受连累", () => {
    const env = pickTelemetryEnv(ok("1.2.3"), fail(new Error("不支持")));
    expect(env).toEqual({ appVersion: "1.2.3", os: "unknown" });
  });

  it("版本失败 ⇒ 只有版本降级，os 照常", () => {
    const env = pickTelemetryEnv(fail(new Error("boom")), ok({ osName: "macos", arch: "aarch64" }));
    expect(env).toEqual({ appVersion: "0.0.0-dev", os: "macos" });
  });

  it("都失败 ⇒ 两个都降级（不抛）", () => {
    const env = pickTelemetryEnv(fail(new Error("a")), fail(new Error("b")));
    expect(env).toEqual({ appVersion: "0.0.0-dev", os: "unknown" });
  });

  /**
   * ⚠️ 这条是**跨语言字段名的第二道闸门**。
   *
   * 后端要是漏了 `#[serde(rename_all = "camelCase")]`，这里拿到的就是
   * `{ os_name: "windows" }` —— TS 类型声明是手写的，**编译期看不出来**。
   * 不防的话 `os` 会变成 `undefined`，JSON 序列化时字段整个消失，
   * 分析里就成了「没采集」而不是「采集错了」——**查都不知道从哪查**。
   */
  it("⚠️ 后端字段名写错（snake_case）⇒ 降级，不把 undefined 塞进 props", () => {
    const env = pickTelemetryEnv(ok("1.2.3"), ok({ os_name: "windows" } as { osName?: unknown }));
    expect(env.os).toBe("unknown");
    expect(env.os).not.toBeUndefined();
  });

  it("⚠️ osName 是空串 / null ⇒ 降级（空值不能当成有效值）", () => {
    expect(pickTelemetryEnv(ok("1"), ok({ osName: "" })).os).toBe("unknown");
    expect(pickTelemetryEnv(ok("1"), ok({ osName: null })).os).toBe("unknown");
    expect(pickTelemetryEnv(ok("1"), ok(null)).os).toBe("unknown");
    expect(pickTelemetryEnv(ok("1"), ok(undefined)).os).toBe("unknown");
  });

  it("⚠️ 版本是空串 ⇒ 降级（别把空版本号报上去）", () => {
    expect(pickTelemetryEnv(ok(""), ok({ osName: "linux" })).appVersion).toBe("0.0.0-dev");
  });
});
