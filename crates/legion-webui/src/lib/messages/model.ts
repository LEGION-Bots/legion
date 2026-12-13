/**
 * 「你的消息」—— #1467 用户通知中心的前端类型 + 快通道假数据。
 *
 * ## 这是什么
 *
 * 数据来自 `user@legion.local` 的已投递信。后端 `user_messages` command 把
 * `legion-mail::read::VisibleMessage` 挑成下面这 8 个字段 —— 前端**不碰** SQL。
 *
 * ## ⚠️ 保留 `channel`（第 4 条云端公告的接口）
 *
 * 煊 2026-12-13 拍板：dgc 云端公告暂不做，但留接口。本地信的 channel 是
 * `"legion"`；将来云端公告若以别的 channel 落进同一张表，前端靠这个字段
 * 区分来源，**不用改 contract**。本模块现在不实现任何入站通道。
 */
/** 卡片渲染用的形状：后端字段 + 前端固化的 isNew 快照。 */
export type FreshMessage = UserInboxMessage & { isNew: boolean };

/**
 * 单条消息在给定水位下算不算新（纯函数）。
 *
 * `markFresh`（卡片 new 徽标）和 `pollUnread`（侧栏红点的后台轮询）共用这一处
 * 判断，避免「卡片说新、红点说旧」这种两处逻辑漂移。边界时刻（正好等于水位）
 * 和坏串都算非新，跟原来的口径一致。
 */
export function isNewAt(createdAt: string, watermark: number): boolean {
  const t = Date.parse(createdAt);
  return Number.isFinite(t) && t > watermark;
}

/**
 * 按水位给消息打「新」标记（纯函数，可单测）。
 *
 * `createdAt > watermark` 才算新 —— 边界时刻（正好等于水位）算**非新**，
 * 免得「上次打开那一刻到的信」永远甩不掉。坏时间串保守算非新（不误报）。
 */
export function markFresh(messages: UserInboxMessage[], watermark: number): FreshMessage[] {
  return messages.map((m) => ({ ...m, isNew: isNewAt(m.createdAt, watermark) }));
}

export type UserInboxMessage = {
  id: string;
  /** 通道名（`legion` / 将来的云端通道）—— 来源区分，暂只展示语义不展示字面值。 */
  channel: string;
  /** 发件人地址（`t3@legion.local`）—— 结构化的来源。 */
  from: string;
  /** 发件人自称（不可信，只给人看；可能 null）。 */
  fromName: string | null;
  /** 主题（原文展示，不摘要）—— 卡片的主标题。 */
  subject: string;
  /** RFC3339 UTC 时间串（后端原样带出）。 */
  createdAt: string;
  /** 等我回信？true = 需要用户拍板；false = 知会一下。 */
  expectsReply: boolean;
  /** 正文摘要（后端限长 140 字，已展平换行）。 */
  snippet: string;
};

// ───────────────────── 快通道假数据 ─────────────────────
//
// 画像照 2026-12-13 真库里的 27 条：多是 `[变更]` 前缀的 todo_notify 知会，
// 少数 `expectsReply=true` 的请求。来源分布 t3/adai/t1 等。
// ⚠️ 快通道只看形态，不验真数据 —— 真数据在慢通道（真 SQLite）里。

// i18n-exempt-start: 模拟 agent 落进 user 收件箱的样本数据（不是界面文案）—— 真值时是用户在哪儿写的什么就显什么，见 processes/mock.ts 同款。
const SEED: UserInboxMessage[] = [
  {
    id: "msg_demo_001",
    channel: "legion",
    from: "t1@legion.local",
    fromName: null,
    subject: "安装流程顺畅化已做（选了第2条，非自动OAuth）：红字墙→关框跳已安装展开",
    createdAt: "2026-12-13T00:31:17Z",
    expectsReply: true,
    snippet: "安装流程顺畅化已做，选了第 2 条方案…",
  },
  {
    id: "msg_demo_002",
    channel: "legion",
    from: "adai@legion.local",
    fromName: null,
    subject: "[变更] 代办右侧抽屉 notes 我希望打开来后自动滚到底部",
    createdAt: "2026-12-13T00:19:19Z",
    expectsReply: false,
    snippet: "代办右侧抽屉 notes 打开后自动滚到底部，已改。",
  },
  {
    id: "msg_demo_003",
    channel: "legion",
    from: "adai@legion.local",
    fromName: null,
    subject: "PR #1511 CI 终态：6/6 全绿，已合入 main",
    createdAt: "2026-12-13T00:19:16Z",
    expectsReply: false,
    snippet: "PR #1511 六道闸门全绿，已合入 main。",
  },
  {
    id: "msg_demo_004",
    channel: "legion",
    from: "alex@legion.local",
    fromName: "阿历",
    subject: "已关 #1472、另开 #1474 铃铛主动通知给阿呆",
    createdAt: "2026-12-11T11:28:16Z",
    expectsReply: false,
    snippet: "关掉 #1472，另开 #1474 跟进铃铛通知。",
  },
  {
    id: "msg_demo_005",
    channel: "legion",
    from: "t2@legion.local",
    fromName: null,
    subject: "[变更] 闹钟模块开发 #1277",
    createdAt: "2026-12-08T00:58:03Z",
    expectsReply: false,
    snippet: "闹钟模块开发 #1277 的状态更新。",
  },
];
// i18n-exempt-end

/** 快通道读的消息（模块级，跟 schedule/todo mock 同构）。 */
let messages: UserInboxMessage[] = [...SEED];

export function messagesMockList(limit?: number): UserInboxMessage[] {
  const n = Math.max(1, Math.min(200, limit ?? 200));
  return messages.slice(0, n);
}

/** 单测/HMR 复位用。 */
export function resetMessagesMock(): void {
  messages = [...SEED];
}

/** 快通道 mock 的 handler 集合（供 mock-adapter 挂接）。 */
export const messagesMockHandlers = {
  userMessages: ({ limit }: { limit?: number }) => messagesMockList(limit),
};
