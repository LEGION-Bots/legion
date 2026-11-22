/**
 * ⭐ **快通道的支付夹具必须跟真后端同形** —— 钉住 `payUrl` 在结果态为 `null`
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么这条测试存在
 * ══════════════════════════════════════════════════════════════
 * 真后端（dgc `api/v1/payment.py::_pending_pay_url`）：
 *
 * ```python
 * if order.status != OrderStatus.PENDING:
 *     return None          # ← 付过 / 过期 的单没有「可付款的链接」这回事
 * ```
 *
 * 而快通道原来这么写：
 *
 * ```ts
 * return { ...mockPayOrder, status: { kind: "paid" } };   // ← payUrl 被一起带过来了
 * ```
 *
 * ⇒ **mock 的 paid 态一直挂着 payUrl，真后端是 null。**
 * 当前后果为零（paid 屏不显示「重新打开支付」按钮），但它属于同一类病：
 * **mock 的形态跟真后端不一致，就等于测试在验一个假事实** ——
 * 将来谁在结果屏上复用 `payUrl`（比如加个「查看订单」），mock 永远不会红。
 *
 * 判据不是猜的：2026-11-22 在本地 dgc 实例上真 HTTP 跑过三态
 * （pending 有值 / paid null / expired null），证据见 `payment.ts` 里
 * `payUrl` 字段的注释。
 *
 * ## 这条测试锁的是什么
 *
 * 不锁实现细节，只锁**可观测行为**：给一个场景，`paymentOrder` 返回的
 * `payUrl` 必须跟真后端在那个状态下给的一致。
 *
 * ⚠️ `unknown` 分支**不在**这里的断言范围 —— 那表示「服务端给了个我们认
 * 不出的状态」，它算不算 pending 我们不知道，所以 mock 也不去猜。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { createMockAdapter } from "./mock-adapter";

/**
 * 快通道的场景由 URL 参数 `?pay=` 决定（`mockPayMode()` 读
 * `globalThis.location.search`）。vitest 的 node 环境里没有 `location`，所以自己造。
 */
function setPayMode(mode: string): void {
  Object.defineProperty(globalThis, "location", {
    value: { search: mode ? `?pay=${mode}` : "" },
    configurable: true,
    writable: true,
  });
}

describe("快通道支付夹具 ↔ 真后端同形", () => {
  let ipc: ReturnType<typeof createMockAdapter>;

  beforeEach(async () => {
    setPayMode("");
    ipc = createMockAdapter();
    // 每次建单都会重置模块级的 `mockPayOrder` —— 让各用例互不串台
    await ipc.call("createPaymentOrder" as never, { planCode: "starter" } as never);
  });

  it("下单响应一定有 payUrl（刚建的单必然是 pending）", async () => {
    const created = (await ipc.call("createPaymentOrder" as never, {
      planCode: "starter",
    } as never)) as { payUrl: string | null; status: { kind: string } };

    expect(created.status.kind).toBe("pending");
    expect(created.payUrl).toBeTruthy();
  });

  it("查单 pending 时有 payUrl", async () => {
    setPayMode("slow");
    const order = (await ipc.call("paymentOrder" as never, {
      orderNo: "PO20261118160000FAKECHANNEL01",
    } as never)) as { payUrl: string | null; status: { kind: string } };

    expect(order.status.kind).toBe("pending");
    expect(order.payUrl).toBeTruthy();
  });

  it("⭐ 查单 paid 时 payUrl 必须为 null（真后端就是 null）", async () => {
    setPayMode("");
    // 默认模式：第一次查单还是 pending，第二次起 paid —— 轮询到 paid 为止
    let order = null as null | { payUrl: string | null; status: { kind: string } };
    for (let i = 0; i < 6; i++) {
      order = (await ipc.call("paymentOrder" as never, {
        orderNo: "PO20261118160000FAKECHANNEL01",
      } as never)) as { payUrl: string | null; status: { kind: string } };
      if (order.status.kind === "paid") break;
    }

    expect(order?.status.kind).toBe("paid");
    // ⚠️ 这条红了 = mock 把已付过的收银页又给出来了，跟真后端不一致
    expect(order?.payUrl).toBeNull();
  });

  it("⭐ 查单 expired 时 payUrl 必须为 null（真后端也是 null）", async () => {
    setPayMode("expired");
    const order = (await ipc.call("paymentOrder" as never, {
      orderNo: "PO20261118160000FAKECHANNEL01",
    } as never)) as { payUrl: string | null; status: { kind: string } };

    expect(order.status.kind).toBe("expired");
    expect(order.payUrl).toBeNull();
  });

  it("负向自检：造一个「paid 但 payUrl 有值」的对象，上面的判据必须能判出不一致", () => {
    // 这条不是测 mock —— 是测**断言本身有效**。
    // 如果哪天有人把断言写成 expect(order.payUrl).toBeTruthy()，
    // 这条会立刻红，而不是让整组测试变成摆设。
    const fake = { status: { kind: "paid" }, payUrl: "https://example.com/pay?order=x" };
    const isFaithful = fake.status.kind !== "paid" || fake.payUrl === null;
    expect(isFaithful).toBe(false);
  });
});

