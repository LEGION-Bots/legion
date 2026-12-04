/**
 * 充值支付的**纯逻辑**（#655）—— 零 IPC、零 DOM，可单测。
 *
 * ## 为什么单独一个文件（不是塞进 `model.ts`）
 *
 * `model.ts` 是「账户信息怎么显示」（余额、额度、401 归因）。
 * 这里是「买积分这条流程怎么走」——两个不同的域，混在一起会长成屎山。
 *
 * 按 AGENTS.md 的判据：**业务规则放进纯函数**，`store` 只持有状态 + 调 IPC。
 * 这份文件的每个导出都该能被 `vitest` 直接调用，不需要起 Tauri。
 *
 * ## 形状跟着 Rust 走
 *
 * `legion_core::domain::account::{PaymentPlan, PaymentOrder, OrderStatus, PaymentError}`
 * （`#[serde(rename_all = "camelCase")]` + 枚举 `tag = "kind"`）。
 *
 * ⚠️ 改这里必须同步改那边。TypeScript 的穷尽检查**拦不住**跨语言漂移，
 * 唯一的防线是 Rust 侧那条 `过桥字段是_camelCase` 测试。
 */

// ═══════════════════════ 类型（跟 Rust 一一对应）═══════════════════════

/**
 * 一个积分档位（`GET /v1/payment/plans` 的一项）。
 *
 * ⚠️ 服务端还会回 `currency`（`"CNY"` / `"USD"`）—— **本类型暂时不建模**。
 *    2026-12-04 起 dgc 按请求 IP 下发本区域档位（#1365），但字段没增没减没改名，
 *    serde 会把 `currency` 静默丢掉。展示全靠 `amountYuan` 里的符号。
 *    真要按币种分支时再加，**别提前加个没人读的字段**。
 *
 * ⚠️ 而且 `currency` 不能当「通道」的代理：档位响应里**没有 `gateway`**
 *    （它只在订单 `OrderOut` 上），`intl → paddle` 是固定表，`cn` 走配置
 *    （`payment_gateway`，dev=fake / 生产=alipay）。「cn = 支付宝」是配置现状、
 *    不是契约 —— 写进文案，改配置那天就撒谎，而且不会有测试红。
 *    ⇒ 选档那一刻通道**本来就不确定**，按钮只说中性话。
 */
export type PaymentPlan = {
  code: string;
  name: string;
  credits: number;
  amountCents: number;
  /**
   * 售价展示串，如 `¥100` / `$5` —— **直接用，不要重算**。
   *
   * ⚠️ 字段名里那个 `yuan` 是历史包袱：海外 IP 拿到的价格是 `$5`。
   *    dgc 只加不改（币种走新字段 `currency`），所以这个名字不会改。
   *    ⇒ **别按名字假设币种**，也**别拿它做算术**（两句话，两个理由）。
   */
  amountYuan: string;
  /** 每积分单价展示串，如 `¥0.10` / `$0.10` —— **直接用，不要重算**（同上，名字里的 `yuan` 不作数）。 */
  unitPriceYuan: string;
};

/**
 * 订单状态。
 *
 * ⚠️ `kind` 是**白名单**，认不出的走 `unknown` 且带回原始串。
 * 绝不要写 `kind ?? "pending"` 之类的兜底 —— 那会让一个未知状态
 * 永远停在「等待支付」，用户付了钱看着转圈到过期。
 */
export type OrderStatus =
  | { kind: "pending" }
  | { kind: "paid" }
  | { kind: "expired" }
  | { kind: "refunded" }
  | { kind: "unknown"; raw: string };

/** 一张充值订单。 */
export type PaymentOrder = {
  orderNo: string;
  status: OrderStatus;
  credits: number;
  amountCents: number;
  amountYuan: string;
  /**
   * 收银页地址。
   *
   * ## 真实形状（2026-11-22 三态实测，别凭印象改）
   *
   * | 何时 | `payUrl` |
   * |---|---|
   * | 下单响应（POST /orders） | **总有**（刚建的单必然是 pending） |
   * | 查单`pending` | **有** |
   * | 查单`paid` / `expired` / `refunded` | **`null`** |
   *
   * 实测记录（本地 dgc 实例，真 HTTP，非 mock）：
   *
   * ```
   * CREATE      status=pending pay_url='http://127.0.0.1:8093/pay?order=PO…'
   * GET[pending] status=pending pay_url='http://127.0.0.1:8093/pay?order=PO…'
   * GET[paid]    status=paid    pay_url=None
   * GET[expired] status=expired pay_url=None
   * ```
   *
   * ## ⚠️ 历史（这段不写清就会被人当成 bug 重现）
   *
   * **2026-11-18 之前查单恒为 `null`**（只有下单响应带）—— 当时的客户端只能靠
   * `topup-store` 里那道兜底记住旧地址。dgc `f35e41e`（11-18 16:16，
   * 「查单响应也带 pay_url（仅 pending），修客户端『按钮变哑』」）之后才变成上表。
   *
   * ⇒ 兜底留着（`topup-store.svelte.ts` 那个 `keptPayUrl`），但**命中要可观测** ——
   *   服务端再退回去时不能又变成静默失效。
   *
   * ## 服务端怎么算的
   *
   * dgc `api/v1/payment.py` 的 `_pending_pay_url()`：
   * `if order.status != OrderStatus.PENDING: return None` ——
   * 所以**只有 pending 有值**，不是「只有下单响应有」。
   *
   * ## ⚠️ `expired` 不是查单时判定的
   *
   * 订单到期后服务端**不会**在查单时即时改状态：它靠一个后台循环
   * （`_expire_orders_loop`，默认每 60 秒）把超时单置 `expired`。
   * 所以在「TTL 已到」到「清扫跑过」之间，查单仍返回 `pending` + 有 `payUrl`。
   * 前端自己按 `expiresAt` 判过期是对的（`shouldKeepPolling`），
   * 但两者会有一个最长 60 秒的窗口不一致 —— 那不是 bug，是既有设计。
   */
  payUrl: string | null;
  /** ISO 8601，前端自己算倒计时。 */
  expiresAt: string | null;
  paidAt: string | null;
  tradeNo: string | null;
};

/** 充值失败。`kind` 决定界面说什么（**5xx 可重试，4xx 多半不行**）。 */
export type PaymentError =
  | { kind: "unsupported" }
  | { kind: "not_logged_in" }
  | { kind: "net"; why: string }
  | { kind: "rejected"; status: number; message: string }
  | { kind: "bad_response"; why: string };

// ═══════════════════════ 解析 Rust 的错误串 ═══════════════════════

/**
 * 从 IPC 抛出的**字符串**里解析出 `PaymentError`。
 *
 * ## 为什么错误是「JSON 串」而不是对象
 *
 * Tauri 的 `Result<_, String>` 只能带字符串过桥（`Err` 部分的类型必须可序列化
 * 成字符串给前端 `catch`）。所以 Rust 侧把它 `serde_json::to_string` 了。
 *
 * ⚠️ **解析失败必须有兜底** —— 不能因为错误格式不对就再抛一个异常，
 * 那会把「下单失败」变成「界面崩了」。
 */
export function parsePaymentError(raw: unknown): PaymentError {
  // 已经是对象（某些路径可能直接给对象）
  if (raw && typeof raw === "object" && "kind" in raw) {
    return raw as PaymentError;
  }
  if (typeof raw === "string") {
    try {
      const v = JSON.parse(raw);
      if (v && typeof v === "object" && typeof v.kind === "string") {
        return v as PaymentError;
      }
      // 能解析但不是我们认得的形状 ⇒ 当服务端原话用
      return { kind: "bad_response", why: raw };
    } catch {
      // 压根不是 JSON（比如 Tauri 自己的 "Command failed"）⇒ 原样留着
      return { kind: "bad_response", why: raw };
    }
  }
  // i18n-exempt: 诊断字段（进日志/折叠区），不是界面文案。界面按 `kind` 走 t() 的通用提示。
  return { kind: "bad_response", why: String(raw ?? "未知错误") };
}

/** 这个错误**能不能重试**（界面据此决定给不给「重试」按钮）。 */
export function isRetryable(e: PaymentError): boolean {
  switch (e.kind) {
    case "net":
      return true;
    case "rejected":
      // ⚠️ 5xx 是服务端暂时不行 ⇒ 等一下能好；4xx 是请求本身不对 ⇒ 重试多少次都一样。
      return e.status >= 500;
    case "not_logged_in":
      // 重试没用，得去登录
      return false;
    case "unsupported":
      // 环境不支持，重试也没用
      return false;
    case "bad_response":
      // 多半是接口变了，重试无用；但网络中间层也可能给坏响应 —— 给个机会
      return true;
  }
}

/**
 * 这个错误**用户该做什么**。
 *
 * ⚠️ 花钱的界面报错，**必须回答「我是不是已经被扣钱了」** ——
 * 不说清楚，用户会去查账单、甚至找客服。
 *
 * ## 为什么是四个值，不是三个（#1365）
 *
 * 原来 4xx 全归 `giveUp`，于是那一屏只能说一句通用的话：要么写成
 * 「晚点再来」（只对 409 成立 —— 运营开关关了，开了就好），要么写成
 * 「关掉重开会重新拉价目表」（只对 400 成立 —— 客户端手里的档位表过期了）。
 * **一句话不可能对两种情形同时为真**，而这两个确实需要用户做不同的事。
 *
 * | 状态 | dgc 侧语义 | 用户的真出路 |
 * |---|---|---|
 * | 400 | `BadRequestError` —— 下单路径有**两个**子类：`UnknownPlanError`（档位不存在）、`PlanNotAvailableError`（档位存在但不在本区域） | 重开 dialog 重拉 `/plans`，可能换掉输入 |
 * | 409 | `CheckoutDisabledError` —— 运营开关关着（海外全员、几天窗口态） | **没有** —— 重开还是那四档，重传还是 409 |
 * | 422 | 请求体形状不对（我们自己的 bug） | 没有 |
 *
 * 所以 400 单独一个值。⚠️ 它绑的是**整个 400 类**，不是「跨区域那一种」：
 * 那个口径会随 dgc 变动失效（今天是 `UnknownPlanError` + `PlanNotAvailableError`
 * 两个子类，明天可能多一个）。正确的口径是行为而不是枚举：**400 = 请求本身
 * 说不通，重发同样的东西结果不变，但重拉可能换掉输入**。
 *
 * ⚠️ 只认**状态码**，不认 dgc 的 `code` 字段：`code` 是 dgc 的内部词，跟着它走
 * 等于把两边的部署耦合起来，而且它盖不住「明天新增的第三种 400」。
 *
 */
export type PayErrorAction = "retry" | "relogin" | "refreshPlans" | "giveUp";

export function payErrorAction(e: PaymentError): PayErrorAction {
  switch (e.kind) {
    case "not_logged_in":
      return "relogin";
    case "unsupported":
      return "giveUp";
    case "net":
    case "bad_response":
      return "retry";
    case "rejected":
      if (e.status >= 500) return "retry";
      // ⚠️ 只给 400 开「重拉档位」的口子，**不是所有 4xx**：
      //    409 重拉无效（`/plans` 不看运营开关，返回还是那四档），
      //    422 是请求体形状不对，重拉更不相关。
      return e.status === 400 ? "refreshPlans" : "giveUp";
  }
}

/**
 * 服务端拒绝时，**给用户看的那句话**。
 *
 * ## 为什么要剥一层 JSON
 *
 * dgc 的错误正文是 FastAPI 形状（`{"detail": "该支付方式暂不可用"}`），
 * 原样贴到界面上，用户看到的是花括号和引号。
 *
 * ## ⚠️ 剥不出来必须原样返回
 *
 * 不是 JSON / 没有 `detail` / `detail` 不是字符串 ⇒ **原样返回**。
 * 理由同 `Rejected.message` 的约定（#640）：把服务端原话换成概括，
 * 真因就永远查不出来了。宁可难看，不可丢失。
 *
 * ## ⚠️ 只解析形状，**不匹配文案**
 *
 * 绝不认「该支付方式暂不可用」这种字符串 —— 文案会变，判据挂在文案上就会静默失效。
 * 要按类型分支，让服务端给一个稳定字段（`code`），别在这里做字符串嗅探。
 */
export function payErrorMessage(e: PaymentError): string {
  switch (e.kind) {
    case "rejected": {
      const raw = e.message.trim();
      if (!raw.startsWith("{")) return raw;
      try {
        const v: unknown = JSON.parse(raw);
        const d = (v as { detail?: unknown } | null)?.detail;
        if (typeof d === "string" && d.trim()) return d.trim();
      } catch {
        // 不是 JSON ⇒ 落到下面原样返回
      }
      return raw;
    }
    case "net":
    case "bad_response":
      return e.why;
    default:
      // not_logged_in / unsupported 有各自的界面文案，没有「服务端原话」这回事
      return "";
  }
}

// ═══════════════════════ 档位展示 ═══════════════════════

/**
 * ⭐ **全档单价相同时，一句总说明；不同时返回 `null`**。
 *
 * ## 为什么需要这个判断（不是偷懒）
 *
 * 现在的三个档位单价**完全相同**（`¥50/500 = ¥100/1000 = ¥300/3000 = ¥0.10`）。
 * 在每张卡下面写三遍一模一样的小字，不帮助决策，只让人怀疑自己看错了。
 *
 * ⇒ 同价时用一句总说明代替三份重复；一旦 dgc 上了梯度折扣（买多有优惠），
 * 自动改回**逐档显示各自单价**。
 *
 * ## ⚠️ 判据是「单价串是否全等」，不是「档位数」
 *
 * 比对的是**服务端给的展示串**（`unitPriceYuan`），不是自己算出来的数。
 * 前端不算钱（契约 §三③）—— 这里只做「是不是同一个字符串」的比较。
 *
 * @returns 全档同价时的说明文案；有差异时 `null`（调用方改为逐档显示）。
 */
export function samePriceUnit(plans: PaymentPlan[]): { unit: string } | null {
  // 0 或 1 个档位谈不上「相同」—— 让调用方照常逐档显示（虽然也只有一档）
  if (plans.length < 2) return null;

  const first = plans[0].unitPriceYuan;
  if (!first) return null;
  if (!plans.every((p) => p.unitPriceYuan === first)) return null;

  // ⚠️ **只返回数据，返回文案** —— 文案是 `i18n` 的事（`t().topup.samePrice`）。
  //    纯逻辑文件里出现界面文案 = 加一门语言要改这里，且 `check:i18n` 会红。
  return { unit: first };
}

/** 千分位（`1000` → `1,000`）。积分是给人看的数，别让人数零。 */
export function formatCredits(n: number): string {
  return n.toLocaleString("zh-CN");
}

// ═══════════════════════ 轮询节奏 ═══════════════════════

/**
 * ⭐ **下一次轮询该等多久**。
 *
 * ## 为什么不照抄 issue 里的「2 秒一次，上限 5 分钟」
 *
 * 订单实际 **30 分钟**才过期（`expires_at`）。5 分钟就停止轮询等于
 * 「**明明还能付，界面先放弃**」—— 用户在第 6 分钟付完款，回来看到的是
 * 「查不到支付结果」，而他真的付了。
 *
 * ## 现在的节奏（退避）
 *
 * | 已过去 | 间隔 |
 * |---|---|
 * | < 1 分钟 | 2 秒（刚付完，最重要） |
 * | ≥ 1 分钟 | 10 秒（还在付，别打太勤） |
 *
 * 总计约 `30 + 174 = 204` 次请求，而不是 30 分钟 ÷ 2 秒 = 900 次。
 * 既覆盖完整有效期，又少八成流量。
 *
 * @param elapsedMs 从下单起过了多久
 */
export function pollDelayMs(elapsedMs: number): number {
  const FIRST_MINUTE = 60_000;
  return elapsedMs < FIRST_MINUTE ? 2_000 : 10_000;
}

/**
 * **还要不要继续轮询**。
 *
 * ## ⚠️ 三条停止条件（少一条都会坏事）
 *
 * 1. **状态是终态**（`paid` / `expired` / `refunded` / `unknown`）
 *    —— 尤其 `unknown`：认不出的状态可能是终态，一直转圈是最坏的假象。
 * 2. **过期时间到了** —— 订单都过期了，再查也不会变 paid。
 * 3. **没有过期时间**（`expiresAt` 为 null）—— 拿不到上限就没法保证会停，
 *    宁可停在保守的默认值上，也不要无限轮询。
 *
 * @param elapsedMs 从下单起过了多久
 * @param expiresAt 订单过期时间（ISO 8601，可能为 null）
 * @param now 当前时间戳（传进来便于单测）
 */
export function shouldKeepPolling(
  elapsedMs: number,
  expiresAt: string | null,
  now: number,
): boolean {
  // 拿不到过期时间 ⇒ 用一个保守上限（30 分钟），绝不无限
  const FALLBACK_LIMIT_MS = 30 * 60_000;

  if (expiresAt) {
    const end = Date.parse(expiresAt);
    // ⚠️ 解析失败（格式不认识）时不能当成「已过期」—— 那会让刚下的单立刻停轮询。
    //    退回保守上限。
    if (Number.isFinite(end)) {
      return now < end;
    }
  }
  return elapsedMs < FALLBACK_LIMIT_MS;
}

/**
 * 距离过期还有多久（毫秒）。`null` = 不知道 / 已过期。
 *
 * ⚠️ 用于界面上那个「28 分 12 秒后过期」。**别显示负数**。
 */
export function remainingMs(expiresAt: string | null, now: number): number | null {
  if (!expiresAt) return null;
  const end = Date.parse(expiresAt);
  if (!Number.isFinite(end)) return null;
  const left = end - now;
  return left > 0 ? left : null;
}

/**
 * ⚠️ **时间串带时区标记吗**（`Z` 或 `+08:00` 这种）。
 *
 * ## 为什么需要单独判这个
 *
 * JS 的 `Date.parse("2026-11-18T10:08:10")` 对**无标记**的 date-time
 * 按**本地时间**解析；带 `Z` 的按 UTC。同一串差 8 小时（+08 时区）。
 *
 * dgc 曾经返回过无标记但语义是 UTC 的 `expires_at` ⇒ 客户端把过期时刻算早 8 小时
 * ⇒ **下单 1 分钟后界面就说「已过期」**（那次现场）。
 * 他们已修（`d38b690`，带 `Z` 了），但服务端**可能再次回退**。
 *
 * ⇒ 解析得了但没标记时，打一条 warn（用户无感，我们查得到）。
 *   **不要静默容忍** —— 这跟「兜底要留、但要可观测」是同一条判据。
 */
export function hasTimezoneMarker(iso: string | null): boolean {
  if (!iso) return false;
  // 末尾 Z，或者 T 之后出现 ±HH:MM / ±HHMM
  return /Z$/i.test(iso) || /[+-]\d{2}:?\d{2}$/.test(iso);
}

// ═══════════════════════ 结果态判定 ═══════════════════════

/** 结果屏该画哪一种。 */
export type ResultKind = "paid" | "expired" | "refunded" | "unknown" | "pending";

/**
 * ⭐⭐ **结果态该画哪一屏** —— 不能直接用 `status.kind`。
 *
 * ## 为什么需要这个函数（我踩过）
 *
 * 轮询有**两种**停止方式（见 store 的 `pollOnce`）：
 *
 * | 停的原因 | `status.kind` | 该显示 |
 * |---|---|---|
 * | 服务端给了终态 | `paid` / `expired` / `refunded` / `unknown` | 对应那屏 |
 * | **本地判定过期**（`expires_at` 到了） | 仍然是 **`pending`** ⚠️ | **「订单已过期」** |
 *
 * 最后一行是关键：**服务端不会因为时间到了就主动改 `status`** —— 它只是不再给新的。
 * 客户端自己知道「这单不可能再付了」，而 `status` 还停在 `pending`。
 *
 * ## 我第一版的 bug
 *
 * 直接拿 `status.kind` 当结果类型 ⇒ 本地判过期时 `resultKind === "pending"`，
 * 落进模板最后的 `{:else}`（那是 `unknown` 的分支）⇒ 界面显示
 * **「服务器返回了一个我们还认不出的状态（—）」**。
 *
 * **文案把人指向完全相反的方向**（用户以为系统坏了，实际只是订单不能付了）——
 * 比不显示更糟。
 *
 * ## ⚠️ 那次真正的触发原因是**时区**（我一开始归因错了）
 *
 * 当时 dgc 返回的 `expires_at` 是 `2026-11-18T10:08:10.509168` —— **无时区标记，
 * 语义是 UTC**。而 JS 的 `Date.parse` 对无标记的 date-time 按**本地时间**解析
 * ⇒ 客户端算出的过期时刻比真实值早 8 小时（+08 时区）⇒ **下单后立刻判定过期**。
 *
 * 我第一版把这个写成「订单 7 小时前就过期了」—— 那是**把订单号里的 UTC
 * 当成了本地时间**，算错了。真实情况是「订单刚建 1 分钟，被误判成 8 小时前过期」。
 *
 * 两件事要分开：
 *
 * | | 对不对 |
 * |---|---|
 * | 修法（`pending` + 结果态 ⇒ `expired`） | ✅ 对，它挡住了「显示成 unknown」 |
 * | 我的归因（订单真的过期了） | ❌ 错，实际是时区导致**误判**过期 |
 *
 * dgc 已修（`expires_at` / `created_at` / `paid_at` 都带 `Z` 了）。
 * 但**这道防线仍然必要** —— 否则任何一个「客户端认为过期、服务端仍说 pending」
 * 的场合都会显示成「未知状态」。
 *
 * @param status 当前订单状态（`null` = 还没下单）
 * @param phaseIsResult 是不是已经停在结果态（`phase === "result"`）
 */
export function resultKindOf(
  status: OrderStatus | null,
  phaseIsResult: boolean,
): ResultKind {
  if (!status) return "pending";
  // ⚠️ 只有「已经停在结果态 + status 仍是 pending」才是本地判过期。
  //    还在轮询时 status 是 pending 属正常，不能当过期。
  if (status.kind === "pending" && phaseIsResult) return "expired";
  return status.kind;
}

/**
 * 倒计时拆成「分 / 秒」两个数。
 *
 * ⚠️ **不在这里拼成 `"28 分 12 秒"`** —— 那是界面文案，归 `i18n` 管
 * （`t().topup.remaining(m, s)`）。纯逻辑只给数据。
 */
export function remainingParts(ms: number | null): { minutes: number; seconds: number } | null {
  if (ms === null || ms <= 0) return null;
  const total = Math.floor(ms / 1000);
  return { minutes: Math.floor(total / 60), seconds: total % 60 };
}
