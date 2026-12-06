/**
 * ⭐ **侧栏环的第三条输入**（issue #1109）—— 判据在这儿。
 *
 * # 这条线到底在修什么
 *
 * `chatStore` 对**从没被用户点开过**的 agent 完全不收事件
 * （`chatStore.svelte.ts:305` 的早退）。传呼中心叫醒的正是这种 agent ⇒
 * 「最该看见它在干活」的无人值守长 turn，恰恰是**最看不见**的那个。
 *
 * # 各条判据守什么（跟 issue 里那七条对得上）
 *
 * | issue 判据 | 这里怎么守 |
 * |---|---|
 * | ① 没打开过也会亮 | `turnStart` ⇒ `isBusy` true，`done` ⇒ false |
 * | ② 切换不跳变 | 合并用「或」⇒ 没有切换那一刻（`isRingBusy` 第四参） |
 * | ③ 摘掉兜底必红 | 见 `--` 负向：本文件「不带第四参」那组就是老行为的对照 |
 * | ④ **守 C**（不许让 `byAgent` 多键） | 扫 `chatStore` 源码，早退必须还在 |
 * | ⑤ 不许存正文 | 扫 store 源码 + 喂带巨长正文的事件断言字段集 |
 * | ⑥ 老路径逐字一致 | `isRingBusy` 三参调用的断言 |
 * | ⑦ `cron` / `watchdog` 不算忙 | 本路压根不看后台任务（那是 `hasLiveBackground`） |
 */

// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node，
// 跟 src/lib/ui/scrollbar-css.test.ts 同一处理）
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentStreamEvent } from "$lib/ipc/contract";
import {
  IDLE_STATE,
  LIVE_STATE_FIELDS,
  isLiveBusy,
  reduceLive,
  shouldClearOnReconcile,
  type LiveAgentState,
} from "./live-agents";
import { isBusyPhase, isRingBusy } from "./phase";

/* ══════════════════════════════════════════════════════════════
 * 假 IPC —— 记录调用、能手动触发事件、能指定后端「忙不忙」
 * ══════════════════════════════════════════════════════════════ */

const h = vi.hoisted(() => ({
    /** 订阅回调（`start()` 之后才有） */
    handler: null as ((p: unknown) => void) | null,
    /** 每次 IPC 命令名，按顺序 */
    calls: [] as string[],
    /** 后端真值：agentId → 忙不忙 */
    busy: {} as Record<string, boolean>,
    /** 后端调用次数 */
    polled: [] as string[],
  }));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string, args: { agentId: string }) => {
      h.calls.push(cmd);
      h.polled.push(args.agentId);
      return { busy: h.busy[args.agentId] ?? false };
    },
    listen: async (_e: string, handler: (p: unknown) => void) => {
      h.handler = handler;
      return () => {
        h.handler = null;
      };
    },
  },
}));

import { createLiveAgents } from "./live-agents.svelte";

/** 造一条事件（只填 reducer 会读的字段） */
function ev(type: AgentStreamEvent["type"], agentId: string, turnId = "T1"): AgentStreamEvent {
  return { type, agentId, turnId } as AgentStreamEvent;
}

beforeEach(() => {
  h.handler = null;
  h.calls.length = 0;
  h.polled.length = 0;
  h.busy = {};
});

/* ══════════════════════════════════════════════════════════════
 * ① reducer：事件 → 忙闲
 * ══════════════════════════════════════════════════════════════ */

describe("reduceLive —— 事件怎么改忙闲", () => {
  it("⭐ turnStart ⇒ thinking（本单主判据：从来没打开过的 agent 也会亮）", () => {
    const next = reduceLive(IDLE_STATE, ev("turnStart", "t2"), 100);
    expect(next).toEqual({ phase: "thinking", turnId: "T1", at: 100 });
    expect(isLiveBusy(next)).toBe(true);
  });

  it.each(["delta", "thinkingDelta", "toolCall"] as const)("%s ⇒ working", (type) => {
    const thinking: LiveAgentState = { phase: "thinking", turnId: "T1", at: 1 };
    expect(reduceLive(thinking, ev(type, "t2"), 2)?.phase).toBe("working");
  });

  it.each(["done", "error"] as const)("%s ⇒ idle（失败也是一轮结束，环必须停）", (type) => {
    const working: LiveAgentState = { phase: "working", turnId: "T1", at: 1 };
    expect(reduceLive(working, ev(type, "t2"), 2)).toEqual({
      phase: "idle",
      // ⚠️ turnId **留着**（墓碑）—— 迟到的同轮 delta 靠它认出来
      turnId: "T1",
      at: 2,
    });
  });

  it.each(["iterStart", "iterDone", "toolResult"] as const)(
    "%s 不改变忙闲（返回 null ⇒ 调用方不写，省一帧渲染）",
    (type) => {
      const working: LiveAgentState = { phase: "working", turnId: "T1", at: 1 };
      expect(reduceLive(working, ev(type, "t2"), 2)).toBeNull();
    },
  );

  it("已经从 idle 收到 done ⇒ 不重复写（返回 null）", () => {
    expect(reduceLive(IDLE_STATE, ev("done", "t2"), 2)).toBeNull();
  });

  it("⚠️ `done` 之后迟到的 `delta` 不许把环重新点亮（turnId 配对）", () => {
    const ended: LiveAgentState = { phase: "idle", turnId: "T1", at: 2 }; // done 后留的墓碑
    // 迟到的那条 delta 属于**已经结束**的 T1
    expect(reduceLive(ended, ev("delta", "t2", "T1"), 3)).toBeNull();
  });

  it("⚠️ 别的轮次的 `done` 不许清掉我跟踪的这一轮", () => {
    const running: LiveAgentState = { phase: "working", turnId: "T2", at: 1 };
    // 收到 T1 的 done —— T1 是上一轮，T2 还在跑
    expect(reduceLive(running, ev("done", "t2", "T1"), 2)).toBeNull();
  });

  it("⚠️ 别的轮次的 delta 不许改写我跟踪的档位", () => {
    const running: LiveAgentState = { phase: "thinking", turnId: "T2", at: 1 };
    expect(reduceLive(running, ev("delta", "t2", "T1"), 2)).toBeNull();
  });

  it("⭐ 本路**忙**时，别的轮次的 delta 不许劫持（正在跑的那轮优先）", () => {
    const running: LiveAgentState = { phase: "working", turnId: "T2", at: 1 };
    expect(reduceLive(running, ev("delta", "t2", "T1"), 2)).toBeNull();
  });

  it("⭐ 本路**闲**时，不同轮次的 delta ⇒ 收养（我们丢了 turnStart，不能一直显示闲着）", () => {
    const ended: LiveAgentState = { phase: "idle", turnId: "T1", at: 1 };
    const next = reduceLive(ended, ev("delta", "t2", "T2"), 2);
    expect(next).toEqual({ phase: "working", turnId: "T2", at: 2 });
  });

  it("没收到过 turnStart 时的 delta ⇒ 收养它（订阅晚了一步也不该一直显示闲着）", () => {
    const next = reduceLive(IDLE_STATE, ev("delta", "t2", "T9"), 5);
    expect(next).toEqual({ phase: "working", turnId: "T9", at: 5 });
  });

  it("turnStart 总是采纳（新一轮优先级最高，哪怕轮次对不上）", () => {
    const running: LiveAgentState = { phase: "working", turnId: "T1", at: 1 };
    const next = reduceLive(running, ev("turnStart", "t2", "T2"), 2);
    expect(next).toEqual({ phase: "thinking", turnId: "T2", at: 2 });
  });

  it("同一轮的重复 turnStart ⇒ 不写（幂等）", () => {
    const thinking: LiveAgentState = { phase: "thinking", turnId: "T1", at: 1 };
    expect(reduceLive(thinking, ev("turnStart", "t2"), 2)).toBeNull();
  });
});

/* ══════════════════════════════════════════════════════════════
 * ⑤ 不许存正文（issue 判据 5）
 * ══════════════════════════════════════════════════════════════ */

describe("⑤ 只读事件类型，一个字节的正文都不进", () => {
  it("⭐ 字段集恒等于 phase / turnId / at（三个）", () => {
    const next = reduceLive(IDLE_STATE, ev("delta", "t2"), 1)!;
    expect(Object.keys(next).sort()).toEqual([...LIVE_STATE_FIELDS].sort());
    expect(LIVE_STATE_FIELDS).toEqual(["phase", "turnId", "at"]);
  });

  it("⭐ 喂一条带巨长正文 + args 的 delta，状态里不许出现那些字", () => {
    const secret = "用户的私密正文".repeat(500);
    const e = {
      type: "delta",
      agentId: "t2",
      turnId: "T1",
      iter: 1,
      text: secret,
      args: secret,
      detail: secret,
    } as unknown as AgentStreamEvent;

    const next = reduceLive(IDLE_STATE, e, 1)!;
    const serialized = JSON.stringify(next);
    expect(serialized).not.toContain("私密");
    // 值全是短标量：phase 是枚举、turnId 是 id、at 是数字
    expect(Object.values(next).every((v) => typeof v === "string" || typeof v === "number")).toBe(
      true,
    );
    expect((next.turnId as string).length).toBeLessThan(64);
  });

  it("⭐ 扫 store 源码：不许出现对正文属性的读取（防后来人顺手加一句）", () => {
    const src = readFileSync(new URL("./live-agents.svelte.ts", import.meta.url), "utf8")
      // 注释里说明「不许读正文」，那是文字不是代码 —— 去掉注释再扫
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");
    expect(src).not.toMatch(/\.(text|args|detail)\b/);
  });
});

/* ══════════════════════════════════════════════════════════════
 * ④ 守 C（issue 判据 4）
 * ══════════════════════════════════════════════════════════════ */

describe("④ 守 C —— 不许让 chatStore 变成「全量历史进内存」的近路", () => {
  it("⭐ #1373 合法改了早退：建的是**空骨架**，不拉库、不碰 liveAgents 的键", () => {
    const src = readFileSync(new URL("../chat/chatStore.svelte.ts", import.meta.url), "utf8");
    /*
     * #1109 当初守的是「删早退 ⇒ 所有 agent 的完整聊天记录进内存」。
     * #1373 确实合法地删了早退（被唤醒的一轮要有正常 assistant 消息块、能中断），
     * 按原注释指示「改这行时把断言一起改，别删了了事」。
     *
     * 新架构下 #1109 担心的后果**没有发生**：route 建的是 `blankChat()` 空骨架
     * （只有事件流喂进来的内容），拉全量库仍只在用户主动切过去时（loadMessages）。
     * 所以这里改钉两条新不变量：
     *   ① 建 state 用的是 blankChat（不预填历史）；
     *   ② 这路不 import liveAgents（两个 store 各算各的，不共享键）。
     * 判据从「钉死那行在不在」升级成「钉死新架构的边界」——看语义，不看形状。
     */
    expect(src).toContain("blankChat()");
    expect(src).not.toMatch(/from ["'][^"']*live-agents/);
  });

  it("本路不 import chatStore（结构上不可能动它的键）", () => {
    const src = readFileSync(new URL("./live-agents.svelte.ts", import.meta.url), "utf8");
    expect(src).not.toMatch(/from ["']\$lib\/chat\//);
    expect(src).not.toMatch(/from ["'][^"']*chatStore/);
  });
});

/* ══════════════════════════════════════════════════════════════
 * ⑥ 老路径逐字一致 + 合并是「或」
 * ══════════════════════════════════════════════════════════════ */

describe("isRingBusy —— 第三条输入", () => {
  it("⑥ 不带第四参 ⇒ 跟 #972 时逐字一致（老调用点不受影响）", () => {
    expect(isRingBusy(null, [], "t2")).toBe(false);
    expect(isRingBusy(null, null, "t2")).toBe(false);
    expect(isRingBusy(null, [], "t2", undefined)).toBe(false);
    expect(isRingBusy(null, [], "t2", "idle")).toBe(false);
  });

  it("⭐ 本路说 working ⇒ 环转（这条是「没打开过也亮」的断言版）", () => {
    expect(isRingBusy(null, [], "t2", "working")).toBe(true);
    expect(isRingBusy(null, [], "t2", "thinking")).toBe(true);
  });

  it("任何一路说忙就是忙（或，不是覆盖）", () => {
    // 后台任务那路忙、本路闲
    // ⚠️ 形状照 `phase.test.ts` 的 `live()` 抄 —— `status` 是 `{ state }` 对象不是字符串，
    //    自己编一个字符串 "running" 会让 `isTerminalStatus` 判成终态，测试就测了个假东西。
    const rows = [
      {
        row: {
          id: "proc_1",
          agent: "t2",
          kind: "bash",
          name: "npm run dev",
          title: null,
          command: "npm run dev",
          cwd: "/tmp",
          pid: 1,
          startedAt: "2026-11-27T00:00:00Z",
          endedAt: null,
          status: { state: "running" },
          lastOutputAt: null,
        },
        elapsedSecs: 3,
      },
    ] satisfies Parameters<typeof isRingBusy>[1];
    expect(isRingBusy(null, rows, "t2", "idle")).toBe(true);
  });

  it("档位判据只有一处：isBusyPhase（thinking / working 算忙，idle 不算）", () => {
    expect(isBusyPhase("thinking")).toBe(true);
    expect(isBusyPhase("working")).toBe(true);
    expect(isBusyPhase("idle")).toBe(false);
    expect(isBusyPhase(undefined)).toBe(false);
    expect(isBusyPhase(null)).toBe(false);
  });
});

/* ══════════════════════════════════════════════════════════════
 * 对账：事件漏一条也不许永久卡住
 * ══════════════════════════════════════════════════════════════ */

describe("shouldClearOnReconcile —— 后端说不忙就认错", () => {
  const busy: LiveAgentState = { phase: "working", turnId: "T1", at: 1 };

  it("后端说忙 ⇒ 不动", () => {
    expect(shouldClearOnReconcile(busy, busy, true)).toBe(false);
  });

  it("⭐ 后端说不忙 ⇒ 清（这是「事件漏了导致环永久卡转」的兜底）", () => {
    expect(shouldClearOnReconcile(busy, busy, false)).toBe(true);
  });

  it("⚠️ 对账期间换了轮次 ⇒ 这次答案不适用（异步回来的陈旧判据）", () => {
    const nowRunning: LiveAgentState = { phase: "working", turnId: "T2", at: 9 };
    expect(shouldClearOnReconcile(busy, nowRunning, false)).toBe(false);
  });

  it("已经没有记录了 ⇒ 没什么可清", () => {
    expect(shouldClearOnReconcile(busy, undefined, false)).toBe(false);
  });

  it("本来就闲 ⇒ 不清（避免无意义写入）", () => {
    const idle: LiveAgentState = { phase: "idle", turnId: null, at: 1 };
    expect(shouldClearOnReconcile(idle, idle, false)).toBe(false);
  });
});

/* ══════════════════════════════════════════════════════════════
 * store 本身（订阅 → 状态 → 对账）
 * ══════════════════════════════════════════════════════════════ */

describe("createLiveAgents —— 订阅与对账", () => {
  it("⭐ ① 主判据：没打开过会话的 agent，turnStart 进来就会忙，done 进来就闲", async () => {
    const store = createLiveAgents();
    await store.start();
    expect(h.handler).not.toBeNull();

    expect(store.isBusy("t2")).toBe(false); // 一开始：不知道 = 不转（不编）

    h.handler!(ev("turnStart", "t2", "T1"));
    expect(store.isBusy("t2")).toBe(true);
    expect(store.phaseOf("t2")).toBe("thinking");

    h.handler!(ev("delta", "t2", "T1"));
    expect(store.phaseOf("t2")).toBe("working");

    h.handler!(ev("done", "t2", "T1"));
    expect(store.isBusy("t2")).toBe(false);

    store.stop();
    expect(store.running).toBe(false);
    expect(h.handler).toBeNull(); // 卸载后不该还挂着监听
  });

  it("多 agent 互不串台（t2 忙不许点亮 t3）", async () => {
    const store = createLiveAgents();
    await store.start();
    h.handler!(ev("turnStart", "t2", "T1"));
    expect(store.isBusy("t2")).toBe(true);
    expect(store.isBusy("t3")).toBe(false);
    store.stop();
  });

  it("缺 agentId 的事件直接忽略（契约破了不猜主人）", async () => {
    const store = createLiveAgents();
    await store.start();
    h.handler!({ type: "turnStart", turnId: "T1" } as AgentStreamEvent);
    expect(store.isBusy("t2")).toBe(false);
    store.stop();
  });

  it("⚠️ 对账只问「本路认为忙」的那些（闲的一个都不问）", async () => {
    const store = createLiveAgents();
    await store.start();
    h.handler!(ev("turnStart", "t2", "T1"));
    h.handler!(ev("done", "t3", "T1")); // t3 从没忙过

    h.polled.length = 0;
    await store.reconcile();

    expect(h.polled).toEqual(["t2"]); // 只问了 t2
    expect(h.calls).toContain("agentIsBusy");
    store.stop();
  });

  it("⭐ 事件漏了 done：对账能把它清掉（不会永久卡转）", async () => {
    const store = createLiveAgents();
    await store.start();
    h.handler!(ev("turnStart", "t2", "T1"));
    expect(store.isBusy("t2")).toBe(true);

    h.busy["t2"] = false; // 后端：其实已经跑完了
    await store.reconcile();
    expect(store.isBusy("t2")).toBe(false);
    store.stop();
  });

  it("对账读到忙 ⇒ 保持忙（不误清）", async () => {
    const store = createLiveAgents();
    await store.start();
    h.handler!(ev("turnStart", "t2", "T1"));
    h.busy["t2"] = true;
    await store.reconcile();
    expect(store.isBusy("t2")).toBe(true);
    store.stop();
  });

  it("start() 幂等：重复调不会挂第二个监听", async () => {
    const store = createLiveAgents();
    await store.start();
    const first = h.handler;
    await store.start();
    expect(h.handler).toBe(first);
    store.stop();
  });
});
