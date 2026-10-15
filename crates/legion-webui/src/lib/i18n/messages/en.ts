/**
 * 英文消息表 —— ⭐ **必须跟基准（`zh.ts`）同形状**
 *
 * `const en: Messages` 这一行就是全部机制：
 *   缺 key / 多 key / 值类型不对 → **编译期报错**（TS 编译器就是校验器，零依赖）。
 *
 * ## 复数怎么表达
 *
 * 英文有复数（`1 item` / `2 items`），中文没有 ⇒ **用函数**。
 * 为什么不上 ICU MessageFormat：我们只有中/英，
 * 英文的复数规则就是 one/other 两条 —— **为一个我们自己能解决的问题引依赖，不值得**。
 * （判据同「不需要通信的东西不该付通信的代价」。）
 * 将来真要支持阿拉伯语那种 6 种复数的语言，再考虑引入。
 *
 * `n` 的类型是**自动推导**的（来自 `Messages`），不用手写。
 *
 * ## 标点也跟着换
 *
 * 中文用 `「」`，英文用 `""`；分隔符 `·` 两边都留（它是我们的视觉记号）。
 */

import type { Messages } from "./zh";

export const en: Messages = {
  nav: {
    tools: "Tools",
    chat: "Chat",
    agents: "Agents",
    settings: "Settings",
    dev: "Dev panel",
  },

  agent: {
    online: "Online",
    offline: "Offline",
    noWorkbench: "No workbench",
    boundWorkbench: "Its workbench",
  },

  sessions: {
    title: "Sessions",
    newSession: "New session",
  },

  chat: {
    empty: "No messages yet",
    placeholder: "Say something…",
    attach: "Attach",
    send: "Send",
    noSelection: "No session selected",
    workbenchEntry: "Attach a workbench",
    attachWorkbench: "Attach a workbench to this agent",
    toggleWorkbench: "Show / hide workbench",
    me: "Me",
    toolRunning: "Running…",
  },

  workbench: {
    title: "Workbench",
    unclaimed: "Unclaimed",
    claim: "Assign owner",
    claimedBy: (name) => `Owner: ${name}`,
    hide: "Hide workbench",
    notMounted: "No workbench mounted",
    mountFailed: "Workbench failed to mount",
    serverHint: "Are the server (:3001) and View (:8089) both running?",
    tipOwned: (name, owner) => `${name} · owner ${owner}`,
    tipOwnerless: (name) => `${name} · unclaimed · click to open`,

    pickTitle: (agentName) => `Attach a workbench to ${agentName}`,
    pickPitch1: `A workbench is the agent's "shop" — it's where the agent gets things done.`,
    pickPitch2: `Attach one and it gets a desk of its own.`,
    pickUnclaimed: (agentName) => `Unclaimed · goes to ${agentName} once claimed`,
    canMount: "Available",
    installNew: "Install from marketplace",
    installSub: "Install a third-party MCP App",
    claimPending: "Claim flow TBD (1:1 — taken agents can't be selected)",
  },

  workbenchEvent: {
    switched: (name, owner) => `Switched to "${name}" · owner ${owner}`,
    openedOwnerless: (name) =>
      `Opened "${name}" · unclaimed, not bound to a session`,
    expanded: (name) => `Expanded "${name}" · chat fills the area`,
    noWorkbench: (agent) => `${agent} has no workbench · click "＋ Attach a workbench"`,
    pickFor: (agent) => `Pick a workbench for ${agent}`,
    collapsed: "Workbench collapsed · chat fills the area",
    expandedWith: (name) => `Workbench expanded · ${name}`,
    closed: (backTo) => `Workbench closed · back to ${backTo}`,
    spokeForYou: (text) => `Workbench speaks for you: ${text}`,
    nobodyListens: (name) => `"${name}" has no owner — nobody hears this`,
  },

  status: {
    noUiTool: (tool, available) =>
      `No UI-bearing tool "${tool}" on the server (available: ${available})`,
  },
};
