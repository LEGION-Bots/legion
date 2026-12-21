/**
 * 「Webhook 接收」设置页的**纯逻辑** —— 静音名单的口径 + 目标 URL 的拼法。
 *
 * ## 为什么单独一个文件（跟 `partners-logic.ts` 同一个理由）
 *
 * 「这格静音名单到底命中谁」「取消勾选会不会留下第二种写法」「URL 该怎么拼」
 * 跟 Svelte 无关、能单测 ⇒ 不该埋在 `.svelte` 的 `$derived` 里。
 *
 * ## ⚠️ 静音名单的比较口径是**后端**的，这里只是镜像
 *
 * 后端 `legion_core::webhook::config::normalize_target` 把 `zg` / `zg@legion.local`
 * （大小写也归一）算成同一个人。前端要比「这个人静音了没有」必须用**同一个口径**，
 * 否则：名单里写的是 `zg@legion.local`，界面上 `zg` 那颗开关却显示「没静音」。
 * 哪天后端改了归一规则，这里要跟着改（`webhook-logic.test.ts` 钉着几条样例）。
 */

/** 后端 `legion_core::webhook::PATH` 的同值字面量（`crates/legion-core/src/webhook/server.rs`）。 */
export const WEBHOOK_PATH = "/api/webhook";

/** 后端 `legion_core::webhook::config::LEGION_DOMAIN` 的同值字面量。 */
export const LEGION_DOMAIN = "legion.local";

/**
 * 静音名单里一格 → **比较用的 key**（= 地址的 local part，小写）。
 *
 * 认不出来（空 / 带空白 / 别的域 / 多个 `@`）⇒ `null` —— 跟后端 `normalize_target`
 * 的「这一格写错了、不生效」同一判断（后端把它列进 `unparsedMuted`）。
 */
export function mutedKey(raw: string): string | null {
  const s = raw.trim().toLowerCase();
  if (!s) return null;
  if (/\s/.test(s)) return null;
  const addr = s.includes("@") ? s : `${s}@${LEGION_DOMAIN}`;
  const parts = addr.split("@");
  if (parts.length !== 2) return null;
  const [local, domain] = parts;
  if (!local || domain !== LEGION_DOMAIN) return null;
  return local;
}

/** 这个 agent 现在在不在静音名单里（按 {@link mutedKey} 的口径比）。 */
export function isMuted(muted: readonly string[], id: string): boolean {
  const k = mutedKey(id);
  if (k === null) return false;
  return muted.some((m) => mutedKey(m) === k);
}

/**
 * 勾上 / 取消一个人。
 *
 * - 勾上写**裸 id**（`zg`）—— 后端两种写法都认，截短了更好读。
 * - 取消要把**同 key 的所有写法**一起去掉（`zg` 和 `zg@legion.local` 是同一个人；
 *   只删一条的话另一条还在 ⇒ 关了开关却还在静音）。
 */
export function toggleMuted(muted: readonly string[], id: string, on: boolean): string[] {
  const k = mutedKey(id);
  const rest = k === null ? [...muted] : muted.filter((m) => mutedKey(m) !== k);
  return on ? [...rest, id] : rest;
}

/**
 * 名单里**认得出、但不在 agent 名单里**的那几格 —— 也要显示成开关。
 *
 * 来源：手写过完整地址、或那个 agent 已经被删了。
 * ⚠️ 不显示出来的话，用户一按保存它们就**悄悄没了**（界面里根本没有这颗开关）。
 */
export function mutedNotInRoster(muted: readonly string[], agentIds: readonly string[]): string[] {
  const roster = new Set(
    agentIds.map((id) => mutedKey(id)).filter((k): k is string => k !== null),
  );
  const seen = new Set<string>();
  const out: string[] = [];
  for (const m of muted) {
    const k = mutedKey(m);
    if (k === null || roster.has(k) || seen.has(k)) continue;
    seen.add(k);
    out.push(m);
  }
  return out;
}

/**
 * 「目标 URL」—— 拿去 Gitea 的 Webhook URL 那一格里填的东西。
 *
 * 从**表单里现在写的** bind + port 拼（改 IP / 端口时这一行跟着变，不用先保存才看得见）；
 * 拼不出来（空 / 端口不是数字）⇒ `""`，界面给占位，不显示半截地址。
 *
 * ⚠️ IPv6 字面量要加方括号（`[::1]`）—— 不然 `http://::1:18990/...` 不是合法 URL。
 */
/**
 * 「保存」按钮该不该亮（2026-12-21 煊：保存成功直接置灰，有修改才亮）。
 *
 * 把**表单里现在写的**跟**上次读/保存到的 `status`** 比：
 *
 * | 字段 | 怎么比 |
 * |---|---|
 * | `enabled` | 直接比 |
 * | `bind` | 表单那侧先 trim（保存时也是这么 trim 的） |
 * | `portText` | 不是数字 / 跟 `status.port` 不等 ⇒ 脏（非数字保存时会送 0） |
 * | `muted` | 按 `mutedKey` 归一后排序比 —— `zg` 和 `zg@legion.local` 是同一个人，
 *   顺序也不算修改 |
 *
 * ⚠️ 拿 **`status`** 当基线而不是「上次点保存时的表单快照」：
 *    轮换 token 之类别处会把 `status` 换掉（`adopt`），基线跟着变才对。
 */
export type WebhookForm = {
  enabled: boolean;
  bind: string;
  portText: string;
  muted: readonly string[];
};

export type WebhookSaved = {
  enabled: boolean;
  bind: string;
  port: number;
  muted: readonly string[];
};

/** 静音名单的比较签名：每格归一后的 key（认不出的用原样），排序。 */
function mutedSig(muted: readonly string[]): string {
  return muted
    .map((m) => mutedKey(m) ?? m)
    .slice()
    .sort()
    .join("\n");
}

export function webhookDirty(form: WebhookForm, saved: WebhookSaved): boolean {
  if (form.enabled !== saved.enabled) return true;
  if (form.bind.trim() !== saved.bind) return true;
  const p = form.portText.trim();
  if (!/^\d+$/.test(p) || Number(p) !== saved.port) return true;
  return mutedSig(form.muted) !== mutedSig(saved.muted);
}

export function webhookTargetUrl(bind: string, portText: string): string {
  const b = bind.trim();
  const p = portText.trim();
  if (!b || !/^\d+$/.test(p)) return "";
  const host = b.includes(":") && !b.startsWith("[") ? `[${b}]` : b;
  return `http://${host}:${p}${WEBHOOK_PATH}`;
}
