/**
 * 电脑操控活跃检测（#1688）—— **纯函数**：两个 deadline 推「该画什么」。
 *
 * 机制（煊定的模型）：只有两个时间戳，没有状态位。
 *
 * ```text
 * agentDeadline = 最近一次 desktop 工具调用 + T
 * userDeadline  = 最近一次用户鼠标活动   + T
 *
 * 绿 = now < userDeadline
 * 蓝 = now < agentDeadline（且不是绿）
 * 都不在 → 指示条消失
 * ```
 *
 * ⚠️ 这份文件里**不许碰 ipc / 定时器 / DOM** —— 好让测试直接调。
 * 组件（`DesktopActivityIsland.svelte`）负责轮询和动画；这里只管「怎么算」。
 */

/** 阈值五档（秒）—— 必须跟 Rust `legion_core::desktop_activity::TTL_OPTIONS` 一字不差。 */
export const DESKTOP_ACTIVITY_TTL_OPTIONS: readonly number[] = [5, 10, 20, 30, 60];

/** 缺省档（秒）—— 对齐 Rust 的 `DEFAULT_TTL_SECS`。 */
export const DEFAULT_DESKTOP_ACTIVITY_TTL = 30;

/** `desktopActivityStatus` 的返回（Rust `ActivitySnapshot`，camelCase）。 */
export type ActivitySnapshot = {
  /** 谁在操控（最近一次调 desktop 的 agent id）；`null` = 还没有人调过 */
  agentId: string | null;
  /** 当前阈值（秒）= 进度条的分母 */
  ttlSecs: number;
  /** 蓝条还剩多久（毫秒） */
  agentRemainingMs: number;
  /** 绿条还剩多久（毫秒） */
  userRemainingMs: number;
};

/** 画什么：`off` = 不显示 */
export type ActivityMode = "off" | "blue" | "green";

/**
 * 两个剩余毫秒 ⇒ 该画什么。
 *
 * ⚠️ **绿优先**：两个 deadline 都还没过期时（用户在动的时候 agent 刚调过），
 *    该说的是「你正在操控电脑」—— 用户是最后动的那一个。
 */
export function activityMode(s: ActivitySnapshot): ActivityMode {
  if (s.userRemainingMs > 0) return "green";
  if (s.agentRemainingMs > 0) return "blue";
  return "off";
}

/** 进度（0..1）= 剩余 / 阈值；`off` ⇒ 0。 */
export function activityProgress(
  mode: ActivityMode,
  remainingMs: number,
  ttlSecs: number,
): number {
  if (mode === "off") return 0;
  const total = Math.max(1, ttlSecs * 1000);
  return Math.min(1, Math.max(0, remainingMs / total));
}

/** 倒计时还剩几秒（向上取整）。 */
export function activitySecondsLeft(remainingMs: number): number {
  return Math.max(0, Math.ceil(remainingMs / 1000));
}

/** 模式切换时要发给 agent 的那句话的 key。 */
export type ActivityNotice = "userTookOver" | "userReturned";

/**
 * 模式切换 ⇒ 要不要给 agent 发系统消息。
 *
 * | 切换 | 发什么 |
 * |---|---|
 * | 蓝 → 绿 | `userTookOver`（「用户正在操控电脑」）|
 * | 绿 → 蓝 | `userReturned`（「用户已归还操控」）|
 * | 其他（→off / off→蓝 / 绿→off） | 不发 |
 *
 * ⚠️ `off → 绿` 不会出现（钩子只在岛亮着时才算事），但真出现了也不发 ——
 *    那是「没人在操控，用户自己动了鼠标」，给谁发都不对。
 */
export function activityNotice(prev: ActivityMode, next: ActivityMode): ActivityNotice | null {
  if (prev === "blue" && next === "green") return "userTookOver";
  if (prev === "green" && next === "blue") return "userReturned";
  return null;
}
