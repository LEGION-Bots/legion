/**
 * ⭐ **解读 B 判据**（煊 2026-12-14）：浏览器实例只在用户**真正关 browser-cast tab ✕**时退出，
 * 切 agent / cleanup 只停帧源、绝不误退。
 *
 * # 这条守什么
 *
 * 浏览器生命周期跟 browser app 对齐后，`castCloseTab`（停帧源 + 退实例）是一条**独立**动作，
 * 只绑在 `closeTabById` 且被关的是 browser-cast tab 那条线上。切 agent 走 `agent/select` →
 * `releaseAgent` + CastApp cleanup → 只发 `castClose`（停帧源，不动浏览器）。
 * 两条语义混在一起的后果是真的：切个会话就把人家的浏览器退掉，页面/视频进度全丢。
 *
 * # 两层判据，为什么不都靠驱动 store
 *
 * - **行为层**（真跑）：cast-store.close 只发 castClose、绝不发 castCloseTab —— 这是切 agent
 *   真正走的那条线，可以干净注入假 IPC 真跑。
 * - **接线层**（扫源码）：`castCloseTab` 只在 `closeTabById` 里发、且带 browser-cast 判定。
 *   workbench store 构造时会异步 `loadAgents()` 重置 activeAgentId，驱动它做 IPC 断言不稳，
 *   而这条接线的判据本就是「代码写对没有」—— 源码断言（pin-residue / dock.test 同款惯例）
 *   比一个会竞态的行为测试更能钉住它。
 */
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 pin-residue / cast-effect 测试）
import { readFileSync } from "node:fs";
import type { IpcAdapter } from "$lib/ipc";
import { createCastStore } from "$lib/workbench/cast-store.svelte";

describe("解读 B：切 agent 的 cleanup 只停帧源，不退实例", () => {
  it("cast-store.close 只发 castClose，绝不发 castCloseTab", async () => {
    const calls: Array<{ cmd: string; args: unknown }> = [];
    const adapter = {
      mode: "mock" as const,
      call: vi.fn(async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        return cmd === "castStart" ? "http://x/api/cast?session=yan" : undefined;
      }),
      listen: vi.fn(async () => () => {}),
    } as unknown as IpcAdapter;
    const castStore = createCastStore(adapter);
    await castStore.start("yan");
    calls.length = 0;

    // CastApp cleanup（切 agent 时也对旧 id 跑）走这里
    await castStore.close("yan");

    expect(calls.some((c) => c.cmd === "castClose")).toBe(true);
    expect(calls.some((c) => c.cmd === "castCloseTab")).toBe(false);
  });
});

describe("解读 B：退实例只绑在真正关 browser-cast tab ✕（接线判据）", () => {
  const src = readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

  it("castCloseTab 只在 workbench store 的 closeTabById 里发", () => {
    const hits = src.match(/castCloseTab/g) ?? [];
    // 注释里也会提到，取 ipc.call 的实际调用点数
    const callHits = src.match(/ipc\.call\(\s*["']castCloseTab["']/g) ?? [];
    expect(callHits, "实际发 castCloseTab 的调用点必须恰好一处").toHaveLength(1);
    expect(hits.length).toBeGreaterThan(0);
  });

  it("发 castCloseTab 前先判 browser-cast，且不在 closeTab 之外的动作里", () => {
    // 紧邻调用点必须有 BROWSER_CAST_APP_ID 判定 —— 防止有人把它挪到切 agent/别处。
    expect(src).toMatch(
      /appId === BROWSER_CAST_APP_ID[\s\S]{0,120}ipc\.call\(\s*["']castCloseTab["']/,
    );
  });
});
