/**
 * ⭐ 「你的消息」的模块级 store —— 调 `ipc.call("userMessages")`、`$state` 装载，
 * 外加「新消息」水位。
 *
 * ## 为什么是模块级单例
 *
 * 切走再切回要回到原处（skill §4 判据）。组件卸载会丢 `$state`，但 store 不会。
 *
 * ## ⭐ 「新」的语义（煊 2026-12-13 拍板，别改成同步刷新！）
 *
 * 水位是 localStorage 里的一个时间戳 `legion.messages.readAt`，记「上次打开面板的时刻」。
 * `isNew` 在 **refresh 时算好固化到每条 item 上**，之后水位再变也不去重算items ——
 * 这正是煊说的「数据上标记已读，但前端不要同步刷新」：
 *
 * - **打开面板**：先 `refresh()`（用旧水位算 isNew → 本次卡片仍显示 new），
 *   再 `markRead()`（水位推到 now、侧栏数字清 0，**不碰 items.isNew**）。
 * - **下次打开**：再 `refresh()`，这次用上次写的新水位算 → 那批消息全变非 new。
 *
 * 「每次要打开界面才刷状态」——对需要同步的界面是 bug，对这里是**功能**。
 * 所以 `markRead()` 绝不调 refresh，`refresh()` 也绝不在 markRead 之后被自动触发。
 *
 * ## 两个「红点」的不同时机（别混）
 *
 * | | 读什么 | 何时清 |
 * |---|---|---|
 * | 侧栏 nav 数字徽标 | `unreadCount`（独立状态） | `markRead()` 立即清 |
 * | 卡片标题 new 徽标 | `item.isNew`（刷新时的快照） | 下次打开 refresh 才清 |
 *
 * ## ⚠️ 首次没有水位
 *
 * 首次 refresh 读到水位缺失 → 写入 now 当水位 → 所有存量消息 createdAt < now →
 * 全算非 new。装上那天不会满屏「新」（煊认可的默认口径）。
 */
import { ipc } from "$lib/ipc";
import { markFresh, type UserInboxMessage, type FreshMessage } from "./model";

/** 卡片渲染用的形状（model 里定义的纯类型别名，这里再导出供组件用）。 */
export type DisplayMessage = FreshMessage;

type State = "idle" | "loading" | "ready" | "error";

const READ_KEY = "legion.messages.readAt";

let items = $state<DisplayMessage[]>([]);
let state = $state<State>("idle");
let error = $state<string | null>(null);
/** 侧栏 nav 数字徽标（跟卡片 isNew 分开，见文件头表）。 */
let unreadCount = $state(0);

/** 安全读写水位 —— 快通道 / 隐私模式 / 测试下 localStorage 可能不可用。 */
function readWatermark(): number {
  let raw: string | null = null;
  try {
    raw = globalThis.localStorage?.getItem(READ_KEY) ?? null;
  } catch {
    /* 读不到当没有 */
  }
  if (raw != null) {
    const n = Number(raw);
    if (Number.isFinite(n)) return n;
  }
  // 首次：以 now 当水位并写盘（存量不算新）
  const now = Date.now();
  writeWatermark(now);
  return now;
}

function writeWatermark(ms: number): void {
  try {
    globalThis.localStorage?.setItem(READ_KEY, String(ms));
  } catch {
    /* 写不进不致命：本次会话内 isNew 仍按刚读到的水位算 */
  }
}

/** 只测试/HMR 用：清掉水位，模拟「首次安装」。 */
export function resetMessageWatermark(): void {
  try {
    globalThis.localStorage?.removeItem(READ_KEY);
  } catch {
    /* noop */
  }
}

/** 只有第一次（或上次失败）不闪 loading —— 全量刷新时闪「加载中」比不闪更糟。 */
async function refresh(): Promise<void> {
  if (state !== "ready") state = "loading";
  try {
    const next: UserInboxMessage[] = await ipc.call("userMessages", {});
    const watermark = readWatermark();
    // isNew 固化在 item 上 —— 之后 markRead 写新水位也不会改这些快照
    items = markFresh(next, watermark);
    unreadCount = items.reduce((n, m) => n + (m.isNew ? 1 : 0), 0);
    state = "ready";
    error = null;
  } catch (e) {
    // ⚠️ 保留上次的数据：失败时把面板变白，用户会以为「我的消息都没了」。
    state = "error";
    error = e instanceof Error ? e.message : String(e);
  }
}

function ensureLoaded(): void {
  if (state === "idle") void refresh();
}

/**
 * 打开面板后调：**数据上标记已读**，但**不刷新视图**。
 *
 * - 水位推到 now（下次 refresh 时这批消息都算非 new）
 * - 侧栏数字徽标立即归零
 * - ⚠️ **不碰 items.isNew** —— 本次渲染的卡片 new 徽标要留着
 */
function markRead(): void {
  writeWatermark(Date.now());
  unreadCount = 0;
}

export const messagesStore = {
  get items() {
    return items;
  },
  get state() {
    return state;
  },
  get error() {
    return error;
  },
  get unreadCount() {
    return unreadCount;
  },
  refresh,
  ensureLoaded,
  markRead,
};
