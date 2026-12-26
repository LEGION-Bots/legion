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
import {
  isNewAt,
  markFresh,
  type UserInboxDetail,
  type UserInboxMessage,
  type FreshMessage,
} from "./model";

/** 卡片渲染用的形状（model 里定义的纯类型别名，这里再导出供组件用）。 */
export type DisplayMessage = FreshMessage;

type State = "idle" | "loading" | "ready" | "error";

const READ_KEY = "legion.messages.readAt";

/**
 * 取数上限：必须显式传，否则后端 `InboxQuery` 默认只给 20 条（DEFAULT_INBOX_LIMIT）。
 * 200 对齐后端 MAX_INBOX_LIMIT——前端传再多也会被 clamp，传 200 即拿到服务端天花板。
 * refresh（面板装载）与 pollUnread（红点）两处共用，别只改一处。
 */
const USER_MESSAGES_LIMIT = 200;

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
    const next: UserInboxMessage[] = await ipc.call("userMessages", { limit: USER_MESSAGES_LIMIT });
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

/**
 * ⭐ 后台重算侧栏红点（#1467 后续）—— 只写 unreadCount，不碰别的。
 *
 * 为什么单独一个函数而不是复用 refresh()：refresh 会用当前水位重算
 * `items = markFresh(...)`，把卡片上固化的 `isNew` 快照冲掉 —— 那会让
 * 「打开面板时才看到的 new 徽标」提前消失，破坏煊拍的「下次打开才清」。
 * 侧栏红点和卡片 new 徽标生命周期本来就不同（见文件头表），这里只重读数据、
 * 只重算红点数。
 *
 * 触发：窗口 focus / 重新可见 / 定时（见 startUnreadWatcher）。真事件通道
 * （domain:changed{messages}）还没接，这是「先让红点能用」的兜底。
 */
async function pollUnread(): Promise<void> {
  // refresh 正在跑时跳过：它自己会算 unreadCount，别用竞态结果覆盖它
  if (state === "loading") return;
  try {
    const next: UserInboxMessage[] = await ipc.call("userMessages", { limit: USER_MESSAGES_LIMIT });
    // 水位此时已由 ensureLoaded 的首次 refresh 初始化；readWatermark 幂等，
    // 正常路径只读不写（首次缺水位才写 now，那也是该初始化的）。
    const watermark = readWatermark();
    unreadCount = next.reduce((n, m) => n + (isNewAt(m.createdAt, watermark) ? 1 : 0), 0);
  } catch {
    // 后台轮询失败静默：不动 unreadCount、不设 error（面板可能根本没打开，
    // 把红点弄没或弹错误都比「少刷新一次」更糟）
  }
}

/** 后台轮询间隔：红点不需要秒级，1 分钟够，ipc 只读很轻。 */
const UNREAD_POLL_MS = 60_000;

/**
 * 点开卡片时的**全文**三态（#1467 后续）。
 *
 * | kind | 含义 | 界面怎么说 |
 * |---|---|---|
 * | `ready` | 拿到了 | 显示正文 |
 * | `missing` | 后端说 `null` —— 不在收件箱里了 | 「这封信已不在你的收件箱里」 |
 * | `error` | 调用抛了错 | 「读全文失败：…」 |
 *
 * ⚠️ `missing` 和 `error` 不合并：一个是「事实」（信真的没了），一个是「没读到」
 * （壳 / 调用出错）—— 合并了就会把真故障说成「信没了」。
 */
export type MessageDetailOutcome =
  | { kind: "ready"; detail: UserInboxDetail }
  | { kind: "missing" }
  | { kind: "error"; message: string };

/**
 * ⭐ **回一封信**（2026-12-26）的两态。
 *
 * | kind | 含义 |
 * |---|---|
 * | `sent` | 发出去了 —— `messageId` 是新回信自己的 id，`threadId` 是所在串 |
 * | `error` | 没发出去 —— `message` 就是后端给的人话（或是 ipc 的异常） |
 */
export type MessageReplyOutcome =
  | { kind: "sent"; messageId: string; threadId: string }
  | { kind: "error"; message: string };

/**
 * ✅ 按 id 取一封信的**全文**（点开卡片时调）。
 *
 * ⚠️ 只读不写：不碰 items / 水位 / unreadCount / state —— 那是列表的事。
 * 失败也不往 store 的 error 里写（列表的错误态不该被一次详情失败污染）。
 */
async function loadDetail(id: string): Promise<MessageDetailOutcome> {
  try {
    const detail: UserInboxDetail | null = await ipc.call("userMessageDetail", {
      messageId: id,
    });
    return detail ? { kind: "ready", detail } : { kind: "missing" };
  } catch (e) {
    return { kind: "error", message: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * ⭐ **回一封信**（2026-12-26）—— 以 `user@legion.local` 的名义回给原信发件人。
 *
 * 口径全在后端（`legion_ides::user_mail::reply`）：收件人是原信的 `from`（前端传不了），
 * `in_reply_to` 挂原信（归同一串），`expects_reply=false`，过出站闸。
 *
 * ⚠️ 跟 loadDetail 同一约束：只写回信，不碰 items / 水位 / unreadCount / state。
 * （回出去的信不是投给 user 的，不会出现在「你的消息」列表里 —— 别瞎刷新。）
 */
async function reply(messageId: string, body: string): Promise<MessageReplyOutcome> {
  try {
    const out: { messageId: string; threadId: string } = await ipc.call("userMessageReply", {
      messageId,
      body,
    });
    return { kind: "sent", messageId: out.messageId, threadId: out.threadId };
  } catch (e) {
    return { kind: "error", message: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * 注册「窗口 focus / 重新可见 / 定时」三种触发，统一走 pollUnread。
 *
 * 抄 presence / update/store 的成熟三件套：visibilitychange 管最小化/切 tab，
 * window.focus 管被别的 app 抢焦点（最常见的离开姿态），定时器兜底常驻窗口。
 * 三者可能重复触发，pollUnread 幂等，无害。
 *
 * @returns cleanup，App 卸载时调（跟 ensureLoaded 同一个 onMount）
 */
function startUnreadWatcher(): () => void {
  const onVisible = (): void => {
    if (globalThis.document?.visibilityState === "visible") void pollUnread();
  };
  const onFocus = (): void => {
    void pollUnread();
  };
  globalThis.document?.addEventListener("visibilitychange", onVisible);
  globalThis.window?.addEventListener("focus", onFocus);
  const timer = globalThis.setInterval(() => void pollUnread(), UNREAD_POLL_MS);
  return () => {
    globalThis.document?.removeEventListener("visibilitychange", onVisible);
    globalThis.window?.removeEventListener("focus", onFocus);
    globalThis.clearInterval(timer);
  };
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
  pollUnread,
  startUnreadWatcher,
  loadDetail,
  reply,
};
