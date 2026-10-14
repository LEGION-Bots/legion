/**
 * 事件总线单测 —— 纯逻辑，秒级。
 *
 * 覆盖三件事：
 *   ① pub/sub 基本行为（多订阅者 / 退订）
 *   ② **一处记全部**（onRecord 收到每一个事件）
 *   ③ ⭐ 接线板的**策略点**：`workbench/say` 有主理人 / 没主理人 两条分支
 */

import { describe, expect, it, vi } from "vitest";
import { createBus, type LogEntry } from "./bus";
import { describe as describeEvent } from "./events";
import { wireEvents } from "./wire";

describe("createBus —— pub/sub", () => {
  it("发出的每个事件都到订阅者", () => {
    const bus = createBus();
    const got: string[] = [];
    bus.on("agent/select", (e) => got.push(e.agentId));
    bus.emit({ type: "agent/select", agentId: "a1" });
    bus.emit({ type: "agent/select", agentId: "a2" });
    expect(got).toEqual(["a1", "a2"]);
  });

  it("⭐ 同一类型可以有多个订阅者（观察者模式的全部意义）", () => {
    const bus = createBus();
    const a = vi.fn();
    const b = vi.fn();
    bus.on("chat/send", a);
    bus.on("chat/send", b);
    bus.emit({ type: "chat/send", text: "hi", source: "user" });
    expect(a).toHaveBeenCalledOnce();
    expect(b).toHaveBeenCalledOnce();
  });

  it("只收到自己订阅的类型", () => {
    const bus = createBus();
    const fn = vi.fn();
    bus.on("workbench/open", fn);
    bus.emit({ type: "agent/select", agentId: "a1" });
    expect(fn).not.toHaveBeenCalled();
  });

  it("退订之后不再收到", () => {
    const bus = createBus();
    const fn = vi.fn();
    const off = bus.on("workbench/hide", fn);
    bus.emit({ type: "workbench/hide" });
    off();
    bus.emit({ type: "workbench/hide" });
    expect(fn).toHaveBeenCalledOnce();
  });

  it("count / total 反映订阅数（调试用）", () => {
    const bus = createBus();
    bus.on("agent/select", () => {});
    bus.on("agent/select", () => {});
    bus.on("chat/send", () => {});
    expect(bus.count("agent/select")).toBe(2);
    expect(bus.total()).toBe(3);
  });
});

describe("⭐ 一处记全部（D13 的「没有统一 hook 点」答案）", () => {
  it("每个事件都过 onRecord，且带序号", () => {
    const log: LogEntry[] = [];
    const bus = createBus({ onRecord: (e) => log.push(e) });
    bus.emit({ type: "agent/select", agentId: "a1" });
    bus.emit({ type: "workbench/open", workbenchId: "wb-media" });
    expect(log.map((e) => e.seq)).toEqual([1, 2]);
    expect(log.map((e) => e.type)).toEqual(["agent/select", "workbench/open"]);
  });

  it("**先记录、再派发** —— 订阅者抛错也留下了痕迹", () => {
    const log: LogEntry[] = [];
    const bus = createBus({ onRecord: (e) => log.push(e) });
    bus.on("workbench/hide", () => {
      throw new Error("订阅者炸了");
    });
    expect(() => bus.emit({ type: "workbench/hide" })).toThrow("订阅者炸了");
    expect(log).toHaveLength(1); // ← 记录还在
  });

  it("describe() 只挑有信息量的字段（纯函数）", () => {
    expect(
      describeEvent({ type: "workbench/say", workbenchId: "wb-stock", text: "你好" }),
    ).toEqual({ wb: "wb-stock", text: "你好" });
    expect(describeEvent({ type: "workbench/hide" })).toEqual({});
  });
});

// ============ 接线板：策略点 ============

/**
 * 造一份假依赖。
 *
 * wire 的入参是**结构化类型**（不是具体类），所以很好造 ——
 * 见 skill：「桩不用完整实现，先看调用方实际用了哪几个方法」。
 */
function fakes() {
  const said: string[] = [];
  const sent: string[] = [];
  const calls: string[] = [];
  const bus = createBus();

  const deps = {
    bus,
    chat: {
      send: (text: string) => sent.push(text),
      messages: [] as unknown[],
    },
    wb: {
      view: {
        state: "ownerless",
        agent: { id: "a1", name: "阿呆" },
        collapsed: false,
        workbench: null as { id: string; name: string } | null,
      },
      workbenches: [
        { id: "wb-stock", name: "股票工作台", owner: null as string | null },
        { id: "wb-media", name: "自媒体工作台", owner: "a1" as string | null },
      ],
      selectAgent: (id: string) => calls.push(`selectAgent:${id}`),
      selectWorkbench: (w: { id: string }) => calls.push(`selectWorkbench:${w.id}`),
      togglePane: () => calls.push("togglePane"),
      hidePane: () => calls.push("hidePane"),
      claimWorkbench: (wbId: string, agentId: string) =>
        `认领 ${wbId} → ${agentId}（待定）`,
      nameOf: (id: string) => id,
    },
    say: (m: string) => said.push(m),
    loadMessages: async (id: string) => {
      calls.push(`load:${id}`);
    },
  };

  const disconnect = wireEvents(deps);
  return { deps, said, sent, calls, bus, disconnect };
}

describe("⭐ 接线板 —— workbench/say 的落点判定（策略点）", () => {
  it("有主理人 → 转成 chat/send", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/say", workbenchId: "wb-media", text: "帮我剪一下" });
    expect(f.sent).toEqual(["帮我剪一下"]); // chat.send 被调了
    expect(f.said.some((s) => s.includes("代你说话"))).toBe(true);
    f.disconnect();
  });

  it("⭐ **没有主理人 → 不静默丢弃，给提示**（这就是策略点）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/say", workbenchId: "wb-stock", text: "帮我看看" });
    expect(f.sent).toEqual([]); // 没进对话
    expect(f.said).toEqual(["「股票工作台」没有主理人，这句话没人接"]);
    f.disconnect();
  });

  it("工作台 id 不存在时也不崩", () => {
    const f = fakes();
    expect(() =>
      f.bus.emit({ type: "workbench/say", workbenchId: "不存在的", text: "x" }),
    ).not.toThrow();
    f.disconnect();
  });
});

describe("接线板 —— 其余动作", () => {
  it("点左栏工作台 → 交给 selectWorkbench（1:1 的落点由它决定）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/open", workbenchId: "wb-media" });
    expect(f.calls).toContain("selectWorkbench:wb-media");
    f.disconnect();
  });

  it("认领 → 走 claimWorkbench（§3：用户自己指定主理人）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/claim", workbenchId: "wb-stock", agentId: "a1" });
    expect(f.said.some((s) => s.includes("认领"))).toBe(true);
    f.disconnect();
  });

  it("撤掉接线后事件不再触发（卸载要清干净）", () => {
    const f = fakes();
    f.disconnect();
    f.bus.emit({ type: "workbench/hide" });
    expect(f.calls).toEqual([]);
  });
});
