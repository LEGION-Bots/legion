/**
 * 切会话落位诊断日志（临时排障用，抓到现场后可整文件删除）。
 *
 * ## 为什么需要它（2026-12-09 煊报）
 *
 * 「切到正在干活的 agent，有时没滚到最新消息」——非必现，多 agent 同时干活时明显。
 * 这是**时序竞态**，无法稳定复现 ⇒ 静态读码只能给嫌疑，必须在真机上留现场。
 *
 * #717 修的是反方向（A 在流 → 切到不流的 B）；这次是「切到正在流的 A」，
 * 且多 agent 并发放大了「切过去刚好撞上 turn 结束边沿」的概率。
 *
 * ## 纪律（别把日志写成新的 bug）
 *
 * 1. **只在低频决策点记** —— 切会话 / pinned 翻转 / 流式边沿 / snapToTurnStart。
 *    ⚠️ **绝不进 `snapToBottom` / `roContent` 每帧路径**：流式时每帧一条会刷爆日志，
 *    而且写日志（IPC）本身会拖慢那一帧、改变正在观测的时序 —— 那就是观测污染被测物。
 * 2. **每条自带完整现场** —— 复现后一条日志就能还原当时是哪个 agent、几条消息、
 *    在不在流、吸底意图、几何差。不依赖「前后文还在」。
 * 3. **prod 可见** —— `logWarn`（prod 默认级别 WARN，见 logging.rs::default_for_build），
 *    用户零配合；`logInfo` 在 prod 会被丢。
 * 4. **不改行为** —— 本文件全是只读观测，不写任何 DOM / state。
 */

import { logWarn } from "$lib/logger";

/** 总开关：抓到现场、诊断结束后设 false（或直接删调用点）。 */
let enabled = true;

export function setScrollDiagEnabled(v: boolean): void {
  enabled = v;
}

export function isScrollDiagEnabled(): boolean {
  return enabled;
}

/** 一条日志里固定带的现场字段。 */
export type ScrollSnapshot = {
  /** 会话身份（= agent id，来自 ChatView 的 resetKey） */
  key: string;
  /**
   * ⭐ 这一帧 `messages` **属于谁**（`chat.agentId`）。
   *
   * ⚠️ 它跟 `key` 不一致 = **错配帧**：界面已经切过去了，数据还没换过来。
   * 那一刻 `msgs` / `streaming` / `gap` 量的都是**上一个人**的东西 ——
   * 2026-12-11 那次误判就是栽在这儿（把 `key=er gap=2909` 当成了 er 的现场）。
   * 看到 `owner !== key` 的条目，几何一律不能当判据。
   */
  owner: string;
  /** 当前消息条数 */
  msgs: number;
  /** 是否流式（isStreaming(messages)） */
  streaming: boolean;
  /** 吸底意图；false = 用户接管/被 turn-start 顶走 */
  pinned: boolean;
  /** 距底像素（0 = 贴底）；>0 且 pinned=true = 还没跟上 */
  gap: number;
  /** scrollTop */
  top: number;
  /** scrollHeight */
  height: number;
  /** 视口高 */
  view: number;
};

/**
 * 记一条切会话落位诊断。msg 用英文避免 check:i18n 误判（它只拦 CJK）；
 * 中文语义放这里注释，日志消费者按 tag 过滤。
 *
 * @param tag 事件标签，见下方各调用点：
 *   - `switch`     切会话（resetKey 变化）
 *   - `pin-flip`   pinnedToBottom 翻转
 *   - `stream-edge` 流式状态边沿（含 turn 结束）
 *   - `turn-start` snapToTurnStart 实际执行（把视口顶到本轮提问）
 *   - `settle`    切会话 1.5s 后的最终落位（覆盖 mermaid 异步渲染窗口）
 * @param snap 现场
 * @param extra 事件专属字段（如 from/to、justEnded、reason）
 */
export function scrollDiag(
  tag: "switch" | "pin-flip" | "stream-edge" | "turn-start" | "settle",
  snap: ScrollSnapshot,
  extra?: Record<string, unknown>,
): void {
  if (!enabled) return;
  logWarn(`[scroll-diag] ${tag}`, { ...snap, ...(extra ?? {}) });
}
