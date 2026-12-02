/**
 * **更新检查的状态机** —— 纯逻辑，不碰 IPC、不碰 DOM（可单测）。
 *
 * 为什么单独一层：这套状态有 10 个相位，而**最容易写错的地方是「哪些该合并」**。
 * 把判断散落在组件的 `if/else` 里，就没人能一眼看出
 * 「失败」和「已是最新」是不是同一条路 —— 而那正是这个功能最贵的 bug。
 *
 * ⚠️ 这里的 `switch` 都是**穷举**的（TS 联合类型 + `never` 兜底）：
 * Rust 侧加一个变体，这里编译期就红。
 */

import type { UpdateFailure, UpdateStatus } from "$lib/ipc/contract";

// ─────────────────────────────────────────────────────────────
// 状态
// ─────────────────────────────────────────────────────────────

/**
 * 界面上「更新」这件事此刻在哪个相位。
 *
 * ⚠️ `up-to-date` / `failed` / `cancelled` 是**三个不同的东西**：
 *
 * | 相位 | 用户看到 | 能不能再点 |
 * |---|---|---|
 * | `up-to-date` | 「已是最新版 0.6.2」 | 能（再查一次） |
 * | `failed` | 「检查失败：<原因>」 | **看原因**（见 `retryable`） |
 * | `cancelled` | 「已取消」 | 能 |
 *
 * 把后两个并进第一个 = 静默失败：用户以为自己最新，可能几年都是。
 */
export type UpdateUiState =
  | { phase: "idle" }
  | { phase: "checking" }
  | { phase: "up-to-date"; current: string }
  | {
      phase: "available";
      version: string;
      /** Unix 秒 */
      date: number | null;
      /** `null` = 这个 release 没写「用户可见」那一节（**不是加载中**） */
      notes: string | null;
    }
  | { phase: "downloading"; version: string; downloaded: number; total: number | null }
  | { phase: "downloaded"; version: string; size: number }
  | { phase: "installing"; version: string }
  | { phase: "installed"; version: string }
  | { phase: "cancelled" }
  | { phase: "failed"; reason: UpdateFailure; message: string };

/** 初始态：**还没查过**。不是「已是最新」。 */
export const IDLE: UpdateUiState = { phase: "idle" };

// ─────────────────────────────────────────────────────────────
// Rust 状态 → UI 状态
// ─────────────────────────────────────────────────────────────

/**
 * 把 `update_check` / `update_download` / `update_install` 的返回值翻译成相位。
 *
 * ⚠️ `available` 的 `current` 被丢掉了：界面上「有新版本」时用户关心的是新版号，
 * 当前版本号只在「已是最新」那句里需要。
 */
export function fromRust(status: UpdateStatus): UpdateUiState {
  switch (status.kind) {
    case "up_to_date":
      return { phase: "up-to-date", current: status.current };
    case "available":
      return {
        phase: "available",
        version: status.version,
        date: status.date,
        notes: status.notes,
      };
    case "downloaded":
      return { phase: "downloaded", version: status.version, size: status.size };
    case "installed":
      return { phase: "installed", version: status.version };
    case "cancelled":
      return { phase: "cancelled" };
    case "failed":
      return { phase: "failed", reason: status.reason, message: status.message };
    default: {
      // ⚠️ Rust 加了新变体而这层没跟上 —— **别静默当成功**。
      const exhaustive: never = status;
      return {
        phase: "failed",
        reason: "unknown",
        // i18n-exempt: 开发者向的降级诊断，不是 UI 文案 —— 真走到这里说明契约漂了，
        //               这句话只会出现在「出错细节」那栏（给报 bug 的人），不进主文案。
        message: `未识别的更新状态：${JSON.stringify(exhaustive)}`,
      };
    }
  }
}

// ─────────────────────────────────────────────────────────────
// 失败原因 → 用户该做什么
// ─────────────────────────────────────────────────────────────

/**
 * 这一种失败**该不该给「重试」按钮**。
 *
 * ⚠️ 这不是文案问题，是**行为**问题：
 *
 * | 原因 | 重试 | 为什么 |
 * |---|---|---|
 * | `network` | ✅ | 可能就是抖了一下 |
 * | `unknown` | ✅ | 说不清就给一次机会 |
 * | `install_failed` | ✅ | 可能只是文件临时被占 |
 * | `not_configured` | ❌ | 我们的配置错了，重试一万次也一样 |
 * | `bad_signature` | ❌ | 要么发错包，要么被中间人改了 `latest.json` —— 重试只会再撞一次，**要报给我们** |
 * | `unsupported_platform` | ❌ | 这个平台还没进 `latest.json`，重试不会变 |
 */
export function retryable(reason: UpdateFailure): boolean {
  switch (reason) {
    case "network":
    case "unknown":
    case "install_failed":
      return true;
    case "not_configured":
    case "bad_signature":
    case "unsupported_platform":
      return false;
    default: {
      const exhaustive: never = reason;
      void exhaustive;
      return true;
    }
  }
}

/**
 * 这一种失败**要不要吓用户**（红色告警）。
 *
 * 只有 `bad_signature` 是安全事件：签名对不上意味着「这个包不是我们为这个版本签的」。
 * 其余都是常规故障，用普通提示就行 —— 把网络抖动渲染成安全警告，
 * 用户会习惯性忽略真正的警告。
 */
export function alarming(reason: UpdateFailure): boolean {
  return reason === "bad_signature";
}

// ─────────────────────────────────────────────────────────────
// 自动检查的节流
// ─────────────────────────────────────────────────────────────

/**
 * 自动检查的最小间隔：**24 小时**。
 *
 * 为什么不是「每小时」：
 * ① 发版是「几天一次」，每小时查 24 次全是浪费；
 * ② 分发点在 nginx 后面，**限流按 IP** —— 用户多了以后「每次启动都查」会被当成攻击；
 * ③ 查太勤对用户没有价值（他不会一小时装一次）。
 *
 * ⚠️ **节流只管「自动」那一路**。用户在菜单里点「检查更新」永远真查 ——
 * 否则「我刚发了新版，点一下试试」会显示「已是最新」（假的）。
 */
export const AUTO_CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000;

/**
 * 这次启动要不要自动查。
 *
 * @param lastCheckAt 上次自动检查的时间戳（毫秒）。`null` = 从没查过。
 * @param now 现在（毫秒）。**必须传进来**，不许在函数里读时钟 —— 否则没法测。
 *
 * ⚠️ 时钟被往回调（改系统时间 / 夏令时）时 `now < lastCheckAt`，差值为负
 * ⇒ 不查。这个方向的错是安全的（宁可少查一次，也不要在时钟乱了时反复查）。
 */
export function shouldAutoCheck(lastCheckAt: number | null, now: number): boolean {
  if (lastCheckAt === null || !Number.isFinite(lastCheckAt)) return true;
  return now - lastCheckAt >= AUTO_CHECK_INTERVAL_MS;
}

// ─────────────────────────────────────────────────────────────
// 给界面用的纯函数
// ─────────────────────────────────────────────────────────────

/**
 * 下载进度（0-100 的整数）；**不知道总量就返回 `null`**。
 *
 * ⚠️ 不能返回 0：`0` 的意思是「一点都没下」，`null` 是「不知道下到哪了」。
 * 把不知道画成 0% 的进度条会让人以为卡住了。
 */
export function progressPercent(downloaded: number, total: number | null): number | null {
  if (total === null || !Number.isFinite(total) || total <= 0) return null;
  const pct = Math.round((downloaded / total) * 100);
  return Math.min(100, Math.max(0, pct));
}

/** `17825792` → `"17.0 MB"`。给「包多大」那一行用。 */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }
  return `${value.toFixed(1)} ${units[unitIndex]}`;
}

/**
 * Unix 秒 → 本地日期（`2026-12-02`）。
 *
 * `null` 返回 `null`（**不返回空串**）：调用方据此决定「这一行要不要显示」，
 * 而不是渲染一个空白行。
 */
export function formatReleaseDate(unixSeconds: number | null): string | null {
  if (unixSeconds === null || !Number.isFinite(unixSeconds)) return null;
  const d = new Date(unixSeconds * 1000);
  if (Number.isNaN(d.getTime())) return null;
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

/**
 * 这个相位**是不是「有事发生」** —— 决定菜单项上要不要加一个小点。
 *
 * ⚠️ 只有 `available` 和 `downloaded` 算。`installed` 不算（已经做完了，
 * 用户该看到的是「重启」按钮，不是一个还指着他的红点）。
 */
export function wantsAttention(state: UpdateUiState): boolean {
  return state.phase === "available" || state.phase === "downloaded";
}
