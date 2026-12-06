/**
 * 传呼飞行的**纯映射** —— 从一条 `agent:stream` 事件算出「有没有信、从谁飞到谁」。
 *
 * ## 为什么是纯函数
 *
 * 状态转移逻辑住这里（vitest 覆盖），store 只持有 `$state` 接事件（AGENTS.md §2.3）。
 * 更要紧的是：**语义边界要能被单测钉死** —— 别让「什么算一次飞行」散落在组件里。
 *
 * ## ⚠️ 这条动画表达的是什么（别夸大成「已送达」）
 *
 * `send_msg` 是**工具调用**：它在 agent 决定发信的那一刻触发（`toolCall` 事件），
 * 而 `send_msg` 的执行体（后端 `mail_tool.rs`）**只把信放进邮局**——
 * 不投递、不唤醒对方、不感知对方在不在。投递是传呼泵稍后的事。
 *
 * ⇒ 这个动画表达的是「**有一封信被投向了对方**」，
 *   **不是**「对方收到了」「对方看了」。文案据此用「已投递邮局」而非「已送达」。
 *   把 toolCall 当成送达回执，是我自己反复警告的「部分链路打通 ≠ 全链路完成」。
 *
 * ## 收件地址 → agent id
 *
 * 传呼地址形如 `ade@legion.local`，agent 的 `id` 就是 `@` 前的 profile 名。
 * 映射不到本域（`*.@legion.local` 之外的）、或收件人不在当前 agent 列表里的，
 * 一律**不飞** —— 宁可少一次动画，不对着空气画一条弧线。
 */

/** 传呼地址的后缀。跟 domain/mod.rs 的 `passive email` 约定一致。 */
export const LEGION_MAIL_DOMAIN = "@legion.local";

/** 一次飞行的指令 —— 两端都是**已确认存在**的 agent id。 */
export type Flight = {
  /** 发信 agent（事件的 agentId） */
  from: string;
  /** 收件 agent（从 to[i] 映射，落在列表里） */
  to: string;
  /** 去重键：同一次 toolCall 只飞一次 */
  callId: string;
};

/**
 * 把 `x@legion.local`（大小写不敏感）解析成 agent id（`x`）。
 * 非本域 / 空 / 带多余 @ / 带路径分隔 ⇒ 返回 null。
 */
export function agentIdFromAddress(addr: string): string | null {
  const s = addr.trim().toLowerCase();
  if (!s.endsWith(LEGION_MAIL_DOMAIN)) return null;
  const local = s.slice(0, -LEGION_MAIL_DOMAIN.length);
  // 本地部分必须是单个 profile 名，不许再含 @ / 空白 / 路径分隔
  if (!local || /[\s@/\\]/.test(local)) return null;
  return local;
}

/**
 * 从 `send_msg` 的 args（JSON 字符串）里取所有收件人地址。
 * 结构不对 / JSON 坏了 ⇒ 空数组（不抛，事件流不该被一条坏 args 打断）。
 */
export function recipientsFromArgs(args: string): string[] {
  if (!args) return [];
  try {
    const parsed: unknown = JSON.parse(args);
    if (!parsed || typeof parsed !== "object") return [];
    const to = (parsed as Record<string, unknown>).to;
    if (!Array.isArray(to)) return [];
    return to.filter((v): v is string => typeof v === "string");
  } catch {
    return [];
  }
}

/**
 * 事件 → 飞行指令。三个条件全满足才飞：
 *   1. `type === "toolCall"` 且 `name === "send_msg"`
 *   2. 发信人 agentId 非空
 *   3. 收件人里**至少有一个**映射到 `knownIds` 里的 agent（自己发给自己也飞，视觉上是个小回环）
 *
 * 收件人多个时取**第一个**能映射的 —— 一次调用只画一条弧线，
 * 群里群发不画成一把乱麻（好玩归好玩，不能糊成一团）。
 */
export function flightFromEvent(
  event: {
    type: string;
    name?: string;
    args?: string;
    callId?: string;
    agentId?: string;
  },
  knownIds: readonly string[],
): Flight | null {
  if (event.type !== "toolCall" || event.name !== "send_msg") return null;
  const from = event.agentId?.trim();
  if (!from) return null;

  const known = new Set(knownIds);
  for (const addr of recipientsFromArgs(event.args ?? "")) {
    const id = agentIdFromAddress(addr);
    if (id && known.has(id)) {
      return { from, to: id, callId: event.callId ?? `${from}:${addr}` };
    }
  }
  return null;
}
