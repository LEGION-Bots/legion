/**
 * 事件总线单测 —— 纯逻辑，秒级。
 *
 * 覆盖三件事：
 *   ① pub/sub 基本行为（多订阅者 / 退订）
 *   ② **一处记全部**（onRecord 收到每一个事件）
 *   ③ ⭐ 接线板的**策略点**：`workbench/say` 的**落点 = 那个会话**
 *      （2026-10-16 改：不再是"找主理人"）
 */

import { describe, expect, it, vi } from "vitest";
import { createBus, type LogEntry } from "./bus";
import { describe as describeEvent, type DomainEvent } from "./events";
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
    const off = bus.on("workbench/toggle", fn);
    bus.emit({ type: "workbench/toggle" });
    off();
    bus.emit({ type: "workbench/toggle" });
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
    bus.on("workbench/toggle", () => {
      throw new Error("订阅者炸了");
    });
    expect(() => bus.emit({ type: "workbench/toggle" })).toThrow("订阅者炸了");
    expect(log).toHaveLength(1); // ← 记录还在
  });

  it("describe() 只挑有信息量的字段（纯函数）", () => {
    expect(
      describeEvent({
        type: "workbench/say",
        agentId: "a1",
        workbenchId: "wb-stock",
        text: "你好",
      }),
    ).toEqual({ wb: "wb-stock", text: "你好" });
    expect(describeEvent({ type: "workbench/toggle" })).toEqual({});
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
  const stopped: boolean[] = [];
  const calls: string[] = [];
  const bus = createBus();

  /**
   * ⭐ 提出来当有名变量：`togglePane` 要能**真的翻转** `collapsed`。
   *
   * ⚠️ 2026-11-22 踩的坑：它原来只是 `calls.push("togglePane")`，`collapsed` 永远 `false`。
   *    于是 `wire.ts` 里任何 `if (collapsed 变了) say(...)` 的条件**永远不成立** ——
   *    把 `say()` 加回去，测试**照样全绿**（假绿）。
   *    桩不跟着动，就等于没接线。
   */
  const view = {
    blank: false,
    agent: { id: "a1", name: "阿呆" },
    collapsed: false,
    tabs: [{ id: "wb-media", name: "自媒体工作台" }],
    active: { id: "wb-media", name: "自媒体工作台" } as {
      id: string;
      name: string;
    } | null,
  };

  const deps = {
    bus,
    chat: {
      send: (text: string) => sent.push(text),
      stop: () => stopped.push(true),
      messages: [] as unknown[],
    },
    wb: {
      view,
      workbenches: [
        { id: "wb-stock", name: "股票工作台" },
        { id: "wb-media", name: "自媒体工作台" },
      ],
      selectAgent: (id: string) => calls.push(`selectAgent:${id}`),
      openTab: (id: string) => calls.push(`openTab:${id}`),
      closeTab: (id: string) => calls.push(`closeTab:${id}`),
      activateTab: (id: string) => calls.push(`activateTab:${id}`),
      togglePane: () => {
        // ⭐ 必须真的翻转 —— 否则 `wire.ts` 里任何「变了才说」的分支永远不进，测试假绿
        view.collapsed = !view.collapsed;
        calls.push("togglePane");
      },
      nameOf: (id: string) => id,
    },
    say: (m: string) => said.push(m),
    loadMessages: async (id: string) => {
      calls.push(`load:${id}`);
    },
    // ⭐ 运行态释放（防泄漏 —— 见 runtimes 文件头）
    runtimes: {
      close: (agentId: string, workbenchId: string) =>
        calls.push(`runtimes.close:${agentId}:${workbenchId}`),
      releaseAgent: (agentId: string) => calls.push(`runtimes.releaseAgent:${agentId}`),
    },
  };

  const disconnect = wireEvents(deps);
  return { deps, said, sent, calls, bus, disconnect };
}

describe("⭐ 接线板 —— workbench/say 的落点（策略点）", () => {
  it("⭐ 落点 = **那个会话**（agentId 匹配当前会话）→ 转成 chat/send", () => {
    const f = fakes();
    f.bus.emit({
      type: "workbench/say",
      agentId: "a1",
      workbenchId: "wb-media",
      text: "帮我剪一下",
    });
    expect(f.sent).toEqual(["帮我剪一下"]); // chat.send 被调了
    expect(f.said.some((s) => s.includes("代你说话"))).toBe(true);
    f.disconnect();
  });

  it("⭐ **别的会话的实例在说话 → 不静默丢弃，给提示**（落点不在当前会话）", () => {
    const f = fakes();
    f.bus.emit({
      type: "workbench/say",
      agentId: "a2", // 不是当前会话
      workbenchId: "wb-media",
      text: "帮我看看",
    });
    expect(f.sent).toEqual([]); // 没进对话
    expect(f.said).toHaveLength(1);
    expect(f.said[0]).toContain("落点不在当前会话");
    f.disconnect();
  });

  it("工作台 id 不存在时也不崩", () => {
    const f = fakes();
    expect(() =>
      f.bus.emit({
        type: "workbench/say",
        agentId: "a1",
        workbenchId: "不存在的",
        text: "x",
      }),
    ).not.toThrow();
    f.disconnect();
  });
});

describe("接线板 —— 打开 / 关掉 / pin", () => {
  it("⭐ 打开工作台 = 注册（走 openTab）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/open", workbenchId: "wb-stock" });
    expect(f.calls).toContain("openTab:wb-stock");
    expect(f.said.some((s) => s.includes("注册给"))).toBe(true);
    f.disconnect();
  });

  it("⭐ 关掉工作台 = 卸载（走 closeTab）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/close", workbenchId: "wb-media" });
    expect(f.calls).toContain("closeTab:wb-media");
    expect(f.said.some((s) => s.includes("卸载"))).toBe(true);
    f.disconnect();
  });

  it("⭐⭐ 关掉工作台时**同时释放运行态**（防泄漏 —— 之前漏了这一步）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/close", workbenchId: "wb-media" });
    expect(f.calls).toContain("runtimes.close:a1:wb-media");
    f.disconnect();
  });

  it("⭐ 切会话时释放**旧会话**的实例引用（状态保留）", () => {
    const f = fakes();
    f.bus.emit({ type: "agent/select", agentId: "a2" });
    expect(f.calls).toContain("runtimes.releaseAgent:a1"); // 旧的是 a1
    expect(f.calls).toContain("selectAgent:a2");
    f.disconnect();
  });

  it("切到**当前**会话 → 什么也不做（不重复释放）", () => {
    const f = fakes();
    f.bus.emit({ type: "agent/select", agentId: "a1" }); // 已经是 a1
    expect(f.calls).toEqual([]);
    f.disconnect();
  });

  it("⭐ `workbench/pin` 不再是合法事件类型（#844 第 2 步；加回去就编译红）", () => {
    // 这条测试在 **vitest 里永远是绿的** —— 它钉的是**类型**，由 `npm run typecheck` 守着：
    // `@ts-expect-error` 一旦用不上（= 事件类型被加回来了），tsc 就报
    // "Unused '@ts-expect-error' directive" ⇒ 想恢复 pin 事件的人必须正面碰上这条。
    //
    // ⭐ 为什么不能用「删掉那条 pin 用例」了事：那条用例本来是自己 emit
    //    `workbench/pin` 再去断言 `togglePin` 被调 —— `wire.ts` 的 handler 就算被
    //    误删，它照样绿。删掉它之后，**没有任何东西看着上游了**，所以换成这条类型闸。
    // @ts-expect-error —— DomainEvent 里已经没有 `workbench/pin`（#844 第 2 步删的）
    const back: DomainEvent = { type: "workbench/pin", workbenchId: "wb-media" };
    expect(back.type).toBe("workbench/pin");
  });

  it("撤掉接线后事件不再触发（卸载要清干净）", () => {
    const f = fakes();
    f.disconnect();
    f.bus.emit({ type: "workbench/open", workbenchId: "wb-stock" });
    expect(f.calls).toEqual([]);
  });
});

describe("接线板 —— 开合右栏（#239 / #836）", () => {
  it("开合 → 调 togglePane()（不卸载 tab）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/toggle" });
    expect(f.calls).toEqual(["togglePane"]);
  });

  it("⭐⭐ 开合**不往聊天里留言**（煊 2026-11-22：可逆的视觉状态不是事件）", () => {
    const f = fakes();
    f.bus.emit({ type: "workbench/toggle" });

    // ⚠️ 下面两条必须一起看，单看 `said` 是**假绿**：
    //    如果接线根本不存在（handler 没注册 / 名字写错），`said` 也同样是空的。
    //    先钉住「真被处理了」，再钉住「处理时不说话」。
    //    ⚠️ 别把第一行删了当冗余 —— 删了之后这条测试就变成了恒真断言。
    expect(f.calls).toEqual(["togglePane"]);
    expect(f.said).toEqual([]);

    // 连点两次也一样（开→关是可逆的，不是两个“事件”）
    f.bus.emit({ type: "workbench/toggle" });
    expect(f.calls).toEqual(["togglePane", "togglePane"]);
    expect(f.said).toEqual([]);
  });
});
