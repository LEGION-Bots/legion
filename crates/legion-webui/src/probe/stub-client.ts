/**
 * 桩 client —— 冒充「已连上的 MCP server」。
 *
 * ## 为什么桩它、不桩 Host（关键取舍）
 *
 * 要验的**正是 Host 那段代码**（两条通道要新接）。把 Host 也 mock 掉，
 * 就等于验了个假的 —— 什么都没验到。
 * 所以：Host 用真的（`lib/workbench/host.ts` 的同一批原语），只把这个
 * 「网络对面」的东西换掉。
 *
 * ## 它只需要 3 个方法
 *
 * 探明：`AppBridge` 内部只用到 client 的
 * `getServerCapabilities()` / `request()` / `setNotificationHandler()`。
 */

import type { Client } from "@modelcontextprotocol/client";

/** 桩 server 提供的工具（对着一个工具调用，Host 会转发到这里） */
const STUB_TOOLS = {
  "get-time": () => ({
    content: [
      {
        type: "text",
        text: `桩 server 说：现在 ${new Date().toLocaleTimeString("zh-CN")}`,
      },
    ],
  }),
};

export function createStubClient(opts: {
  log: (s: string) => void;
  /** 每次收到 tools/call 通知外面（宿主面板要把往返画出来） */
  onToolCall?: (name: string, args: unknown, result: unknown) => void;
}) {
  const stub = {
    getServerCapabilities: () => ({ tools: {}, resources: {} }),

    setNotificationHandler: () => {},

    /** Host 会把 View 的请求转到这里（tools/call 等） */
    request: async (req: { method: string; params?: unknown }) => {
      opts.log(`[桩 server] ← ${req.method} ${JSON.stringify(req.params ?? {}).slice(0, 70)}`);

      if (req.method === "tools/call") {
        const p = (req.params ?? {}) as { name?: string; arguments?: unknown };
        const fn = STUB_TOOLS[p.name as keyof typeof STUB_TOOLS];
        const result = fn
          ? fn()
          : { content: [{ type: "text", text: `桩 server：未知工具 ${p.name}` }], isError: true };
        opts.onToolCall?.(p.name ?? "?", p.arguments, result);
        return result;
      }

      if (req.method === "resources/read") {
        return { contents: [{ uri: "ui://stub", text: "<!doctype html><p>桩资源</p>" }] };
      }

      return {};
    },
  };

  // 只实现了一半接口 —— 这是**故意的**：桩只需要够 Host 跑起来
  return stub as unknown as Client;
}
