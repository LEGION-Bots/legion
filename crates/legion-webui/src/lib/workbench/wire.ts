/**
 * ⭐ **MCP App 的「带真 elements 打开」最后一公里**（#1617 阶段 3）。
 *
 * ```text
 * 对话里 agent 调 mcp_Excalidraw__create_view({elements:"[…]"})
 *   → agent:stream 的 toolCall（name + args）
 *   → agent:stream 的 toolResult（name + result，ok=true）
 *   → 本文件（applyAgentEvent，纯逻辑）
 *       · 工具名对回目录里的 App（app-seed.ts 的 mcpAppOfTool）
 *       · args/result 解成种子（seedOfCall）
 *       · 当前会话 ⇒ 先 runtimes.setSeed(...) 再 wb.openOrFocusApp(appId)
 *   → DockResident 挂 iframe → runtimes.sync() 见到种子 ⇒ 直接推
 *     tool-input / tool-result（**不再拿 `{}` 去调一次 server**）
 * ```
 *
 * ## 为什么挂 `agent:stream` 而不是后端再发一条事件
 *
 * 那条流里**本来就带着**需要的一切（`toolCall.args` / `toolResult.result`），
 * 而且它带 `agentId`（`chatStore.route` 靠它分属主 —— 同一份判据）。后端不必
 * 再多一个「agent 调了带界面的工具」的通知面。
 *
 * ## ⚠️ 只有**当前会话**的调用会当场打开
 *
 * 别的会话（后台被唤醒的 agent）调 `create_view` 时：**不动右栏**（用户正在看
 * 别的东西，抢焦点是错的），也不存种子（**未做**：`doc:show` 那边有「待看」队列，
 * 这条还没有 —— 见 PR 遗留）。日志里会看到 `ignored-other-agent`，不是静默丢弃。
 */

import { ipc, type AgentStreamEvent, type UnlistenFn } from "$lib/ipc";
import type { McpServerView } from "$lib/ipc/contract";
import { mcpAppOfTool, seedOfCall, type ToolSeed } from "./app-seed";

/** 接线需要的外部依赖（composition root 传进来 —— 本文件不认识具体 store/实例） */
export type SeedWireDeps = {
  /** 用户**现在**在看谁（每次事件现读，不缓存）—— 跟 `doc:show` 同一个判据 */
  currentAgentId: () => string;
  /** 已安装 MCP server（`mcpStore.installed`）—— 工具名对回 App 的真源 */
  servers: () => McpServerView[];
  /** 把 App 摆到用户眼前（`wb.openOrFocusApp`：同一个 App 不堆 tab） */
  openApp: (appId: string) => void;
  /** 记下种子并推给已挂载的实例（`runtimes.setSeed`） */
  seed: (agentId: string, appId: string, seed: ToolSeed) => void;
};

/**
 * 一条 `agent:stream` 事件落到界面上做了什么 —— **每种结果都要能说出来**。
 *
 * ⚠️ `ignored-*` 必须跟「本来就不是 App 工具」(`not-app-tool`) 分开：
 *    后者是常态（绝大多数工具都没有界面），前者是**该动而没动**（排查起点）。
 */
export type SeedOutcome =
  /** `toolCall`：这是个 App 入口工具，先把 args 记下来（等它的 `toolResult`） */
  | "pending-args"
  /** `toolResult`：当前会话 + ok ⇒ 已种子 + 已聚焦该 App tab */
  | "seeded"
  /** 不是带界面的工具（绝大多数事件走这条） */
  | "not-app-tool"
  /** 工具没成功（`ok: false`）—— 失败的结果不该拿去渲染 */
  | "ignored-not-ok"
  /** 没见过配对的 `toolCall`（缺 args，可能漏了事件） */
  | "ignored-no-args"
  /** args 不是 JSON 对象（形状不对，不推给 App） */
  | "ignored-bad-args"
  /** 调用的不是当前会话 —— 不动右栏 */
  | "ignored-other-agent";

/**
 * 一条 `agent:stream` 事件 → 是否要打开 / 种子一个 MCP App。
 *
 * ⚠️ **纯函数**（`pendingArgs` 是调用方持有的 Map，用来把 `toolCall.args` 交给
 *    后面的 `toolResult`——`toolResult` 事件自己**不带 args**）。这样能直接单测
 *    「哪种事件该动界面、哪种不该」。
 *
 * ⚠️ 顺序：**先 `seed` 再 `openApp`** —— `openApp` 会挂 tab、触发
 *    `DockResident` 的 effect → `runtimes.sync()`；先放种子，sync 一进场就能取到。
 */
export function applyAgentEvent(
  e: AgentStreamEvent,
  deps: SeedWireDeps,
  pendingArgs: Map<string, string>,
): SeedOutcome {
  if (e.type !== "toolCall" && e.type !== "toolResult") return "not-app-tool";

  const hit = mcpAppOfTool(e.name, deps.servers());
  if (!hit) return "not-app-tool";

  const owner = e.agentId ?? "";
  const key = `${owner}:${e.callId}`;

  if (e.type === "toolCall") {
    pendingArgs.set(key, e.args);
    return "pending-args";
  }

  const args = pendingArgs.get(key);
  pendingArgs.delete(key);

  if (!e.ok) return "ignored-not-ok";
  if (args === undefined) return "ignored-no-args";
  if (owner === "" || owner !== deps.currentAgentId()) return "ignored-other-agent";

  const seed = seedOfCall(args, e.result);
  if (!seed) return "ignored-bad-args";

  deps.seed(owner, hit.appId, seed);
  deps.openApp(hit.appId);
  return "seeded";
}

/**
 * 挂上 `agent:stream` 订阅。**返回 `unlisten`**。
 *
 * ⚠️ `listen` 是异步注册的 —— `App.svelte` 里要 `await`（同 `wireDocShow` 的教训）。
 * ⚠️ 跟 `chat.connect()` 是**两条独立订阅**（Tauri / MockBus 都支持多订阅者）。
 */
export async function wireMcpAppSeed(deps: SeedWireDeps): Promise<UnlistenFn> {
  const pendingArgs = new Map<string, string>();
  return ipc.listen("agent:stream", (e) => {
    const out = applyAgentEvent(e, deps, pendingArgs);
    // 只有工具类事件才有 name 可打 —— 其余事件连日志都不用
    if (e.type !== "toolCall" && e.type !== "toolResult") return;
    if (out === "ignored-other-agent" || out === "ignored-no-args") {
      console.warn(`[mcp-app] 没打开（${out}）：`, e.type, e.name);
    } else if (out === "seeded") {
      console.info(`[mcp-app] 用对话里那次调用打开 App：${e.name}`);
    }
  });
}
