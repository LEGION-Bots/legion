/**
 * 充值 store —— 把 `payment.ts` 的纯逻辑接到 `$state` + IPC 上（**薄**）。
 *
 * 按 AGENTS.md：业务规则在 `payment.ts`（纯函数，26 个单测），
 * 这里只做三件事：持有状态、调 IPC、把结果装进 `$state`。
 *
 * ## 为什么单独一个 store（不塞进 `account/store`）
 *
 * 账户 store 的生命周期是「整个应用」，充值 store 的生命周期是
 * **「一个 dialog 打开到关闭」**。混在一起会让「关掉 dialog」变成
 * 「重置半个账户 store」。
 *
 * ## ⭐ 状态机（界面照着它渲染）
 *
 * ```text
 * idle ──open()──▶ loading ──成功──▶ choosing ──选档─▶ (choosing 变了 selection)
 *                     │                 │
 *                     └──失败──▶ plansError      └──下单──▶ creating
 *                                                                │
 *                                        ┌───────成功───────────┤
 *                                        │                      └──失败──▶ createError
 *                                        ▼
 *                                    waiting（轮询中）
 *                                        │
 *                    ┌───────────────────┼──────────────────┐
 *                    ▼                   ▼                  ▼
 *                result(paid)     result(expired/...)   pollError
 * ```
 *
 * ## ⚠️ 三条硬规矩
 *
 * 1. **只有轮询拿到 `paid` 才算成功** —— 浏览器回跳不算（契约铁律②）。
 * 2. **关 dialog 必须停轮询** —— 不让它变成没有主人的后台任务。
 * 3. **`payUrl` 用系统默认浏览器打开** —— 支付宝要输支付密码。
 */

import { ipc } from "$lib/ipc";
// ⚠️ 路径必须带 `.svelte` 后缀 —— 这个模块是 `index.svelte.ts`（runes 版），
//    `$lib/i18n` 解析不到它。全仓其他地方也都这么引。
import { t } from "$lib/i18n/index.svelte";
import { getAccountStore } from "./store.svelte";
import {
  hasTimezoneMarker,
  parsePaymentError,
  pollDelayMs,
  shouldKeepPolling,
  type PaymentError,
  type PaymentOrder,
  type PaymentPlan,
} from "./payment";

/** dialog 的阶段。界面 `{#if}` 它。 */
export type TopupPhase =
  | "idle"
  | "loading"
  | "plansError"
  | "choosing"
  | "creating"
  | "createError"
  | "waiting"
  | "pollError"
  | "result";

function createTopupStore() {
  const account = getAccountStore();

  let phase = $state<TopupPhase>("idle");
  let plans = $state<PaymentPlan[]>([]);
  let plansError = $state<PaymentError | null>(null);
  /** 用户选的档位（`null` = 未选，底部按钮灰） */
  let selected = $state<PaymentPlan | null>(null);
  /** 下单/查单失败的原因 */
  let orderError = $state<PaymentError | null>(null);
  /** 当前订单（`waiting` / `result` 阶段用） */
  let order = $state<PaymentOrder | null>(null);
  /** 打开浏览器失败了（下成功单但打不开收银页 —— 必须能重试） */
  let openFailed = $state<string | null>(null);
  /** 界面用来倒计时的「现在」（每 2 秒推一次，只读） */
  let now = $state(Date.now());
  /** 轮询连续失败次数（>0 时界面提示「查不到」） */
  let pollFailures = $state(0);

  // ── 内部：轮询控制 ──────────────────────────────────
  //
  // ⚠️ 用**手写的 setTimeout 链**而不是 setInterval ——
  // 因为间隔会变（退避：前 1 分钟 2s，之后 10s）。
  // setInterval 改间隔要 clear + 重建，反而更容易漏。
  let timer: ReturnType<typeof setTimeout> | null = null;
  /** 这一轮轮询的幂等标记 —— 关 dialog / 重开时 +1，让旧回调自己失效 */
  let runId = 0;
  let startedAt = 0;

  function stopPolling(): void {
    runId += 1; // 让挂着的那次回调失效
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function reset(): void {
    stopPolling();
    phase = "idle";
    plans = [];
    plansError = null;
    selected = null;
    orderError = null;
    order = null;
    openFailed = null;
    pollFailures = 0;
  }

  /** 把 `err` 统一收成 `PaymentError`（IPC 抛的是 JSON 串）。 */
  const asErr = (e: unknown): PaymentError => parsePaymentError(e);

  /**
   * ⭐ 用**系统默认浏览器**打开收银页。
   *
   * ⚠️ 打开失败**不能静默** —— 单已经下了，用户看不到收银页就等于
   * 「点了付款什么都没发生」。必须留一个「重新打开」的入口。
   */
  async function openPayUrl(url: string): Promise<void> {
    openFailed = null;
    try {
      await ipc.call("openWithDefault", { path: url });
    } catch (e) {
      openFailed = e instanceof Error ? e.message : String(e);
    }
  }

  /**
   * 一次查单 + 安排下一次。
   *
   * ⚠️ `myRun !== runId` 就是「dialog 已经关了 / 重新开始了」——
   * 这时**直接返回，不写状态**，否则会把新一次流程的状态覆盖掉。
   */
  async function pollOnce(myRun: number): Promise<void> {
    if (myRun !== runId || !order) return;

    // ⚠️ 先把 `order` 捉进局部变量 —— `await` 之后 TS 的 null 收窄会失效
    //    （它不知道这期间有没有别人改过 `order`），直接用会报 TS18047。
    const prev = order;
    const orderNo = prev.orderNo;
    try {
      const latest = await ipc.call("paymentOrder", { orderNo });
      if (myRun !== runId) return;

      pollFailures = 0;
      // ⭐ `payUrl`：**服务端已经给了，但还是留一道兜底**。
      //
      // ## 契约（2026-11-18 dgc `f35e41e` 起，我实测过）
      //
      // | 场景 | `pay_url` |
      // |---|---|
      // | 下单响应 | 一定有 |
      // | 查单 · `pending` | **有** |
      // | 查单 · `paid` / `expired` / `refunded` | `null` |
      //
      // 所以正常情况下 `latest.payUrl` 在 pending 期间一直有，`??` 兜底用不上。
      //
      // ## 那为什么还留着兜底 + 为什么还要打日志
      //
      // 1. **兜底本身是对的**：`prev.payUrl` 就是同一个订单的收银页地址。
      //    哪怕服务端某次没给，用户点「重新打开」也应该能打开 —— 而不是看到
      //    「没有可用的支付链接，请重新下单」（那句话在订单其实还 pending 时
      //    是**错的**，会诱导用户重复下单）。
      // 2. **但要能看见**。如果服务端将来回退了（pending 却不给 pay_url），
      //    光有兜底就是「悄悄把 bug 藏起来」。所以这里打一条 warn ——
      //    用户无感，但我们查得到。
      //
      // 判据：**兜底要留，但兜底命中必须是可观测的**。
      const keptPayUrl = latest.payUrl ?? prev.payUrl;
      if (!latest.payUrl && latest.status.kind === "pending" && prev.payUrl) {
        // i18n-exempt: 开发者日志（console，不进界面），不需要翻译
        const warnMsg = "[topup] pending 状态下查单没有 pay_url，已沿用下单时的地址（契约：dgc f35e41e）";
        console.warn(warnMsg);
      }
      order = { ...latest, payUrl: keptPayUrl };
      now = Date.now();

      // ⚠️ 时间串必须带时区标记（`Z` / `+08:00`）。
      //
      // dgc 曾经返回过「无标记但语义是 UTC」的 `expires_at` ⇒ JS 按本地解析
      // ⇒ 过期时刻算早 8 小时 ⇒ **下单 1 分钟后界面就说「已过期」**。
      // 他们已修（带 `Z`），但服务端可能回退 —— 回退了要能查到，
      // 不能又一次变成「悄悄差 8 小时」。
      if (prev.expiresAt !== latest.expiresAt && !hasTimezoneMarker(latest.expiresAt)) {
        // i18n-exempt: 开发者日志（console，不进界面）
        const warnTz = "[topup] expires_at 没有时区标记，客户端可能算错过期时刻（dgc 曾回退过）";
        console.warn(warnTz, latest.expiresAt);
      }

      // ⭐ 终态（含 unknown）⇒ 停
      if (latest.status.kind !== "pending") {
        stopPolling();
        phase = "result";
        // ⭐ 拿到 paid ⇒ 余额账本一定变了 ⇒ 让账户 store 重新读
        //    （Rust 侧已经作废了缓存，这里读到的就是新的）
        if (latest.status.kind === "paid") {
          void account.load();
        }
        return;
      }

      // 还没终态，但已过期 / 超过上限 ⇒ 停（别无限转圈）
      if (!shouldKeepPolling(Date.now() - startedAt, order.expiresAt, Date.now())) {
        stopPolling();
        phase = "result";
        return;
      }
    } catch (e) {
      if (myRun !== runId) return;
      pollFailures += 1;
      // ⚠️ 一次网络抖动不算失败 —— 轮询每 2~10 秒一次，抖一下很常见。
      //    连续 3 次才认为「真的查不到」，避免用户白紧张。
      if (pollFailures >= 3) {
        stopPolling();
        orderError = asErr(e);
        phase = "pollError";
        return;
      }
    }

    if (myRun !== runId) return;
    const delay = pollDelayMs(Date.now() - startedAt);
    timer = setTimeout(() => void pollOnce(myRun), delay);
  }

  return {
    // ── 读 ──
    get phase() {
      return phase;
    },
    get plans() {
      return plans;
    },
    get plansError() {
      return plansError;
    },
    get selected() {
      return selected;
    },
    get orderError() {
      return orderError;
    },
    get order() {
      return order;
    },
    get openFailed() {
      return openFailed;
    },
    get now() {
      return now;
    },
    get pollFailures() {
      return pollFailures;
    },

    /**
     * ⭐ 打开 dialog —— 同时开始拉档位。
     *
     * ⚠️ 档位**在打开时才拉**，不在 onMount。用户不点「购买积分」
     * 就不该打这个请求（`plans` 免鉴权但也是网络往返）。
     */
    async open(): Promise<void> {
      reset();
      phase = "loading";
      try {
        plans = await ipc.call("paymentPlans", {});
        // ⚠️ 空列表不等于错误，但界面会显示「暂无档位」——
        //    那是服务端真的没配，不是我们出错。保持 choosing 阶段。
        phase = "choosing";
      } catch (e) {
        plansError = asErr(e);
        phase = "plansError";
      }
    },

    /** 重新拉档位（`plansError` 的「重试」）。 */
    retryPlans(): void {
      void this.open();
    },

    /** 选一档（`null` = 取消选择）。 */
    select(p: PaymentPlan | null): void {
      selected = p;
      // ⚠️ 换档位 = 换一个请求 —— 上一次的失败不该继续挂在这个选择上（#1365）。
      //    尤其 `payErrorAction === "giveUp"` 会把「支付」按钮锁掉，
      //    错误不清的话，用户选了别的档也点不动，界面成了死巷。
      if (phase === "createError") {
        phase = "choosing";
        orderError = null;
      }
    },

    /**
     * ⭐ **下单** —— 只传 `planCode`，金额由服务端算。
     *
     * 成功后：打开浏览器 + 进 `waiting` 开始轮询。
     */
    async createOrder(): Promise<void> {
      if (!selected || phase === "creating") return;
      phase = "creating";
      orderError = null;

      let created: PaymentOrder;
      try {
        created = await ipc.call("createPaymentOrder", {
          planCode: selected.code,
        });
      } catch (e) {
        // ⚠️ 失败回到「已选」状态，**不关 dialog、不清选择** ——
        //    用户的档位选择不该因为一次网络抖动丢掉。
        orderError = asErr(e);
        phase = "createError";
        return;
      }

      order = created;
      startedAt = Date.now();
      now = startedAt;
      pollFailures = 0;
      phase = "waiting";

      // 开浏览器（失败也不阻塞轮询 —— 单已经下了，能付款就行）
      if (created.payUrl) {
        await openPayUrl(created.payUrl);
      }

      // 开始轮询
      const myRun = ++runId;
      timer = setTimeout(() => void pollOnce(myRun), pollDelayMs(0));
    },

    /**
     * 「重新打开支付页面」—— **只是再开同一个 URL，绝不重新下单**。
     *
     * ⚠️ 重新下单会多出一个订单：用户付了一个、另一个挂着过期。
     *
     * ⚠️ `payUrl` 为空时**要说话**，不能静默返回 —— 用户点了按钮什么都没发生，
     * 会以为界面坏了。（理论上不会发生：`pollOnce` 已经保住它了，但防线要留。）
     */
    async reopenPayUrl(): Promise<void> {
      const url = order?.payUrl;
      if (!url) {
        // ⚠️ 文案走 i18n，不写死在这里（`check:i18n` 会拦，也确实该拦）。
        openFailed = t().topup.noPayUrl;
        return;
      }
      await openPayUrl(url);
    },

    /** 「立即查询」/ `pollError` 的「重新查询」—— 手动触发一次。 */
    async checkNow(): Promise<void> {
      if (!order) return;
      stopPolling();
      pollFailures = 0;
      if (phase === "pollError") phase = "waiting";
      const myRun = ++runId;
      await pollOnce(myRun);
    },

    /** 刷新「现在」（界面倒计时用；由组件的 ticker 调）。 */
    tick(): void {
      now = Date.now();
    },

    /** 关闭（停轮询、清状态）。`phase === "waiting"` 时界面要先确认。 */
    close(): void {
      reset();
    },

    /** 测试用。 */
    _peek() {
      return { runId, hasTimer: timer !== null };
    },
  };
}

export type TopupStore = ReturnType<typeof createTopupStore>;

let singleton: TopupStore | null = null;

/** 单例（dialog 全局只有一个） */
export function getTopupStore(): TopupStore {
  singleton ??= createTopupStore();
  return singleton;
}
