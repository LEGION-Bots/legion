/**
 * ⭐ **用户反馈的线格式** —— `POST /api/v0/feedback`（#1557 §3 → #1234）。
 *
 * ## 为什么单独一个文件（同 `telemetry/wire.ts` 的手法）
 *
 * **纯函数、零 IO**：校验 / 拼 body / 状态码分流 三件事在这里，能单测。
 * 真发网络在 `submit.ts`（调壳的 `telemetryPost`）。
 *
 * ## 契约（#1557 §3，逐条对）
 *
 * | 字段 | 必填 | 说明 |
 * |---|---|---|
 * | `message` | ⚠️ 必填 | 1~2000 **字符**（全空白 → 400） |
 * | `contact` | 可选 | ≤200 字（邮箱 / QQ / 微信）—— **不预填**（煊 2026-12-15：有人是手机验证码登录，没有邮箱） |
 * | `category` | 可选 | `bug` / `idea` / `other`（煊 2026-12-15：带选择） |
 * | `clientId` | ⭐ | **幂等键** —— 客户端生成，重试不变（同一条） |
 * | `timestamp` | 可选 | 客户端时钟；服务端可信的是 `received_at` |
 * | `installId` | 可选 | 也「可放 props.install_id」；我们走**顶层这个字段**（文档样例里的位置） |
 * | `systemProps` | —— | `osName` / `appVersion` / `locale` |
 *
 * ⚠️ **不收附件 / 截图**（ten 2026-12-15 在 #1557 补的：煊已拍）—— 表单不要做上传 UI，
 * 让人选了图才发现发不出去是更糟的体验。真要发截图 → 官方支持邮箱。
 *
 * ## ⚠️ 这是唯一「不可丢」的上报口
 *
 * 埋点 / 报错都可以丢（2xx 静默），**反馈是用户亲手写的字** —— 服务端出错时客户端
 * 要留着重试（`submit.ts` 的本地待发队列）。所以这里的**状态码分流**（{@link classifyFeedbackStatus}）
 * 是契约的一半，不是装饰。
 */

/** 反馈分类（#1557 §3：`bug` / `idea` / `other`） */
export type FeedbackCategory = "bug" | "idea" | "other";

export const FEEDBACK_CATEGORIES: readonly FeedbackCategory[] = ["bug", "idea", "other"];

/** `message` 上限（字符数 —— 用码点算，跟服务端 `len()` 同口径） */
export const MESSAGE_MAX = 2000;
/** `contact` 上限 */
export const CONTACT_MAX = 200;

/** 表单里的原始输入（还没校验、还没 trim） */
export type FeedbackInput = {
  message: string;
  /** 没选 = `null` / `undefined` ⇒ body 里**不出现这个键**（不送空串冒充「选了别的」） */
  category?: FeedbackCategory | null;
  contact?: string;
};

export type FeedbackInvalidReason = "empty" | "too-long" | "contact-too-long";

export type FeedbackValidation =
  | { ok: true }
  | { ok: false; reason: FeedbackInvalidReason };

/** 按码点数（中文 / emoji 各算 1 个字符）—— 跟 `string.length` 不一样，emoji 是 2 */
function charCount(s: string): number {
  return [...s].length;
}

/**
 * 校验表单输入（纯函数）。
 *
 * ⚠️ **先 trim 再数**：全是空白的 `message` 服务端会 400，不如本地就拦住（少一次往返，
 * 也少一条会被标成「数据错」的记录）。
 */
export function validateFeedback(input: FeedbackInput): FeedbackValidation {
  const msg = input.message.trim();
  if (msg.length === 0) return { ok: false, reason: "empty" };
  if (charCount(msg) > MESSAGE_MAX) return { ok: false, reason: "too-long" };
  if (charCount((input.contact ?? "").trim()) > CONTACT_MAX) {
    return { ok: false, reason: "contact-too-long" };
  }
  return { ok: true };
}

/** `POST /api/v0/feedback` 的 body（#1557 §3） */
export type FeedbackPayload = {
  clientId: string;
  timestamp: string;
  sessionId: string;
  category?: FeedbackCategory;
  message: string;
  contact?: string;
  installId: string;
  systemProps: {
    osName: string;
    appVersion: string;
    locale: string;
  };
  props: {
    where: "settings";
  };
};

/** 拼 body 要用的环境（注入 ⇒ 可测） */
export type FeedbackPayloadContext = {
  clientId: string;
  sessionId: string;
  installId: string;
  osName: string;
  appVersion: string;
  locale: string;
  now: () => Date;
};

/**
 * 表单输入 + 环境 → 线上 body（纯函数）。
 *
 * ⚠️ **可选字段为空 ⇒ 不写那个键**（不是空串 / null）：
 * 「用户没填」和「用户填了个空串」在 `feedbacks` 表里是两件事，别合并成一种。
 */
export function buildFeedbackPayload(
  input: FeedbackInput,
  ctx: FeedbackPayloadContext,
): FeedbackPayload {
  const category = input.category ?? null;
  const contact = (input.contact ?? "").trim();

  return {
    clientId: ctx.clientId,
    timestamp: ctx.now().toISOString(),
    sessionId: ctx.sessionId,
    ...(category ? { category } : {}),
    message: input.message.trim(),
    ...(contact ? { contact } : {}),
    installId: ctx.installId,
    systemProps: {
      osName: ctx.osName,
      appVersion: ctx.appVersion,
      locale: ctx.locale,
    },
    props: { where: "settings" },
  };
}

/**
 * 一次投递的结果分类 —— **照 #1557 §3 的状态码表**（逐行对）。
 *
 * | 状态码 | 含义 | 处理 |
 * |---|---|---|
 * | `2xx` | 落库成功（含幂等命中） | 删本地队列 |
 * | `400` | 数据错（缺 message / 超长 / 非对象） | **不重试**（重发同一条坏数据没意义） |
 * | `401` | App-Key 无效 | 停发 → 提示配置错 |
 * | `429` | 限流（30 次/小时/IP） | 稍后重试 |
 * | `5xx` | 服务端问题 | ⭐ **保留并重试**（「不可丢」的那一半） |
 *
 * 其余 4xx（403/404…）当 `retry`：**定位不到是哪条数据的错** ⇒ 保守不丢用户的字
 * （同 `lib/audit/upload.ts` 的判据：配置错 ≠ 数据错）。
 */
export type FeedbackOutcome = "ok" | "invalid" | "auth" | "rate-limited" | "retry";

export function classifyFeedbackStatus(status: number): FeedbackOutcome {
  if (status >= 200 && status < 300) return "ok";
  if (status === 400) return "invalid";
  if (status === 401) return "auth";
  if (status === 429) return "rate-limited";
  return "retry";
}

/**
 * 新的幂等键（UUID v4）—— 优先 `crypto.randomUUID`，没有就用 `getRandomValues` 手拼。
 *
 * ⚠️ 它**不是身份标识**：每次提交一个新的，只用来「同一条重试不重复落库」。
 */
export function newClientId(): string {
  const c = globalThis.crypto;
  if (c?.randomUUID) return c.randomUUID();

  const b = new Uint8Array(16);
  if (c?.getRandomValues) c.getRandomValues(b);
  else for (let i = 0; i < 16; i++) b[i] = Math.floor(Math.random() * 256);
  // UUID v4 的版本位 / variant 位
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;

  const hex = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
