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
// ⭐ 宣传片演示夹具（`?promo=1`，2026-12-19）—— 见 `../ipc/promo-fixture.ts` 的 `promoInbox()`。
import { promoActive, promoInbox, promoInboxBodies } from "../ipc/promo-fixture";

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

/**
 * 一封信的**全文** —— 点开卡片时按 id 取（`userMessageDetail`）。
 *
 * 头部字段跟列表同形（但没有 `snippet` - 那是给卡片的一行摘要），多一个 `bodyText`：
 * 后端 `detail_json` **不截断**、原样带出。
 * `bodyText: null` = 这封信没有正文（`body_storage` 是 ref/gone，或发信时就没写）——
 * 不是错误，界面按「没有正文」说。
 */
export type UserInboxDetail = Omit<UserInboxMessage, "snippet"> & {
  bodyText: string | null;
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
const seedMessages = promoActive() ? promoInbox() : SEED;
let messages: UserInboxMessage[] = [...seedMessages];

/** 全文——默认夹具的 + promo 夹具的（`promoActive()` 时两份合起来，id 不撞）。 */
const PROMO_BODIES: Record<string, string> = promoActive() ? promoInboxBodies() : {};

// i18n-exempt-start: 模拟 agent 落进 user 收件箱的样本正文（数据，不是界面文案）
//
// 故意写得比卡片 snippet 长、带 markdown（加粗 / 列表 / 换行）——
// 快通道才看得出「点开看的是全文」而不是把 snippet 再摆一遍。
const MOCK_BODIES: Record<string, string> = {
  msg_demo_001:
    "安装流程顺畅化已做，选了第 2 条方案：红字墙 → 关框直接跳到已安装展开。\n\n**改动**：\n- 红字墙不再拦住安装\n- 关框后自动跳到「已安装」\n- 没改自动 OAuth（那是另一条路）\n\n问题请回信。",
  msg_demo_002:
    "代办右侧抽屉的 notes 输入框，打开后自动滚到底部。\n\n改法：打开抽屉时把 notes 的 scrollTop 设到 scrollHeight。\n\n**验过**：长 notes 打开直接看到最新的几行。",
  msg_demo_003:
    "PR #1511 的六道闸门终态：**6/6 全绿**，已合入 main。\n\n- frontend 四闸门\n- cargo test\n- windows clippy\n- refs 闸门\n\n无需回复。",
  msg_demo_004:
    "已关掉 #1472，另外开了一条 #1474：给阿呆的铃铛主动通知。\n\n那条单子会跟 #1467 用户通知中心联在一起看。",
  msg_demo_005:
    "闹钟模块开发 #1277 状态更新：\n\n1. 后端口径已定\n2. 面板在接\n3. 未验：真机 Tauri",
};
// i18n-exempt-end

export function messagesMockList(limit?: number): UserInboxMessage[] {
  const n = Math.max(1, Math.min(200, limit ?? 200));
  return messages.slice(0, n);
}

/**
 * 快通道读一封信的全文；没有的 id 返回 null（跟后端 `Ok(None)` 同语义）。
 *
 * ⚠️ 返回的是头部字段 + `bodyText`（**不**带 `snippet`）—— 跟后端 `detail_json` 同形。
 */
export function messagesMockDetail(messageId: string): UserInboxDetail | null {
  const m = messages.find((x) => x.id === messageId);
  if (!m) return null;
  const { snippet: _snippet, ...head } = m;
  return { ...head, bodyText: MOCK_BODIES[messageId] ?? PROMO_BODIES[messageId] ?? null };
}

/** 快通道调解里「用户回出去的信」的形状（只为快通道验证/单测看，不进真实现）。 */
export type UserInboxReply = {
  id: string;
  inReplyTo: string;
  to: string;
  subject: string;
  body: string;
};

const replies: UserInboxReply[] = [];
let replySeq = 0;

/**
 * 快通道「回一封信」—— 口径对齐真实现（`legion_ides::user_mail::reply`）：
 * 原信不在收件箱里 ⇒ 抛错；空正文 ⇒ 抛错；主题 `Re: …`（已带就不叠）；归同一串。
 *
 * ⚠️ 只是**快通道的假实现**（给界面接通、快通道真点用），真实现只有 Rust 那一份。
 */
export function messagesMockReply(args: {
  messageId: string;
  body: string;
}): { messageId: string; threadId: string } {
  const orig = messages.find((x) => x.id === args.messageId);
  // i18n-exempt: 快通道模拟 Rust 后端的错误原文（用户看到的仍是 t() 包的那两句），不是界面文案
  if (!orig) throw new Error("这封信已经不在你的收件箱里了");
  // i18n-exempt: 同上 —— 对齐 `legion_ides::user_mail::reply` 的空正文报错
  if (!args.body.trim()) throw new Error("回复内容不能为空");
  const id = `msg_reply_${++replySeq}`;
  const alreadyRe = orig.subject.trim().toLowerCase().startsWith("re:");
  replies.push({
    id,
    inReplyTo: orig.id,
    to: orig.from,
    subject: alreadyRe ? orig.subject : `Re: ${orig.subject}`,
    body: args.body,
  });
  return { messageId: id, threadId: `th_${orig.id}` };
}

/** 快通道已发出的回复（只读副本，测试 / 调试用）。 */
export function messagesMockReplies(): UserInboxReply[] {
  return replies.map((r) => ({ ...r }));
}

/** 单测/HMR 复位用。 */
export function resetMessagesMock(): void {
  messages = [...seedMessages];
  replies.length = 0;
  replySeq = 0;
}

/** 快通道 mock 的 handler 集合（供 mock-adapter 挂接）。 */
export const messagesMockHandlers = {
  userMessages: ({ limit }: { limit?: number }) => messagesMockList(limit),
  userMessageDetail: ({ messageId }: { messageId: string }) => messagesMockDetail(messageId),
  userMessageReply: (args: { messageId: string; body: string }) => messagesMockReply(args),
};
