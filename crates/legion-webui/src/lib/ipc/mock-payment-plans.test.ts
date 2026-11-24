/**
 * 快通道的档位表：**形状要自洽、要含首充档、不能混进 hidden 档**
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么这条测试存在（#814）
 * ══════════════════════════════════════════════════════════════
 *
 * 快通道的 `MOCK_PAYMENT_PLANS` 是 **dgc `services/payment/plans.py` 的副本**。
 * 副本必然漂移 —— 事实上它已经漂了一次：dgc 11-18 16:25 加了 `starter-mini`
 * （¥5/50 积分，**公开档**），而 legion 的副本 11-18 16:44 写的时候还是 3 档。
 *
 * 后果不是「少显示一行」而是：
 *
 * | 现象 | 谁看得见 |
 * |---|---|
 * | 快通道里下单 `starter-mini` → `档位 starter-mini 不存在`（422） | 写测试的人，困惑一分钟 |
 * | **¥5 首充档的前端流程从没在快通道里走过一遍** | 没人看得见 |
 *
 * 第二行才是问题：这是 #814 那条判据的另一个面 ——
 * 「造不出来的状态等于从没被看过」。一模一样。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这里**不写一份价格副本**
 * ══════════════════════════════════════════════════════════════
 *
 * 期望值只用**关系**表达（自洽、递增、最小档是谁），不抄具体金额。
 * 理由：价格是 dgc 的事权，抄进 legion 的测试就是第三份事实源；
 * 而我们要锁的从来不是「¥5」这个数，是「有这一档、它是最低的、它算得对」。
 *
 * ⇒ 改价不会让这条红（本来就该由 dgc 决定），**结构错了会红**。
 *
 * ══════════════════════════════════════════════════════════════
 * 测不到什么（先读这段再信它）
 * ══════════════════════════════════════════════════════════════
 *
 * - **挡不住「dgc 加了一档、mock 没跟」** —— 那是跨仓库的漂移，vitest 在 CI 上
 *   根本看不到 digitego-cloud 那个仓库（本地有，CI 没有 ⇒ 若写成「有就比对、
 *   没有就 skip」，CI 上就永远 skip，等于假绿。所以不做）。
 * - 挡不住 `unitPriceYuan` 该不该跟金额联动之类的产品判断，只管形状。
 *
 * 跨仓库对账的正确做法在 dgc 侧（`test_payment.py` 锁的是它自己的 `PLANS`）。
 * legion 这边能做的只有：**形状自洽 + 把「权威在 dgc」写在代码注释里**。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { createMockAdapter } from "./mock-adapter";

/** 快通道场景由 URL 参数决定（`mockPayMode()` 读 `globalThis.location.search`）。 */
function setPayMode(mode: string): void {
  Object.defineProperty(globalThis, "location", {
    value: { search: mode ? `?pay=${mode}` : "" },
    configurable: true,
    writable: true,
  });
}

type Adapter = ReturnType<typeof createMockAdapter>;

type Plan = {
  code: string;
  name: string;
  credits: number;
  amountCents: number;
  amountYuan: string;
  unitPriceYuan: string;
};

async function plansOf(ipc: Adapter): Promise<Plan[]> {
  return (await ipc.call("paymentPlans" as never, undefined as never)) as Plan[];
}

/**
 * dgc 侧 `public_plans()` 里**一定**有的那个首充档的 code。
 *
 * ⚠️ 只锁 code（身份），不锁价格 —— 见文件头「不写一份价格副本」。
 */
const FIRST_TOPUP_CODE = "starter-mini";

/** dgc 侧唯一的 hidden 档位（¥1 联调），它**不该**出现在 `/plans` 的副本里。 */
const HIDDEN_CODE = "sandbox";

describe("快通道档位表（mock-adapter）", () => {
  let ipc: Adapter;

  beforeEach(() => {
    setPayMode("");
    ipc = createMockAdapter();
  });

  it("⭐ 含首充档 starter-mini，而且它是金额最低的那一档", async () => {
    const plans = await plansOf(ipc);
    const codes = plans.map((p) => p.code);

    expect(codes).toContain(FIRST_TOPUP_CODE);

    // 「首充档」的语义：门槛最低 ⇒ 金额严格最小（不只是并列最小）
    const minCents = Math.min(...plans.map((p) => p.amountCents));
    const mini = plans.find((p) => p.code === FIRST_TOPUP_CODE)!;
    expect(mini.amountCents).toBe(minCents);
    expect(plans.filter((p) => p.amountCents === minCents)).toHaveLength(1);
  });

  it("不含 hidden 档（/plans 只返回公开档）", async () => {
    const codes = (await plansOf(ipc)).map((p) => p.code);
    expect(codes).not.toContain(HIDDEN_CODE);
  });

  it("档位按金额严格递增（界面照返回顺序渲染，乱序会让用户看到 ¥50 排在 ¥5 前面）", async () => {
    const amounts = (await plansOf(ipc)).map((p) => p.amountCents);
    for (let i = 1; i < amounts.length; i++) {
      expect(amounts[i], `第 ${i} 档没有比前一档贵`).toBeGreaterThan(amounts[i - 1]);
    }
  });

  it("每档自洽：amountYuan 与 amountCents 对得上、unitPrice 与 credits 对得上", async () => {
    for (const p of await plansOf(ipc)) {
      // ¥5 / ¥50 / ¥100 / ¥300 —— 整数元。有角分就要认真写格式，那时再改这条。
      expect(p.amountYuan, `${p.code} 的展示价与金额不符`).toBe(`¥${p.amountCents / 100}`);
      // 单价（分）必须由金额和积分算得出来，且是个整数分
      expect(p.credits, `${p.code} 积分是 0`).toBeGreaterThan(0);
      const unitCents = p.amountCents / p.credits;
      expect(Number.isInteger(unitCents), `${p.code} 的单价不是整数分`).toBe(true);
      expect(p.unitPriceYuan, `${p.code} 的单价展示与金额/积分不符`).toBe(
        unitCents % 100 === 0 ? `¥${unitCents / 100}` : `¥${(unitCents / 100).toFixed(2)}`,
      );
    }
  });

  it("全档单价一致（否则 samePriceUnit() 返回 null，界面静默不显示单价）", async () => {
    const plans = await plansOf(ipc);
    // samePriceUnit 的判据就是「所有人 unitPriceYuan 相同」。
    // 这里锁住的是**当前定价口径**（D17 线性定价），不是实现细节：
    // 哪天要做阶梯优惠，这条会红 —— 那时候该改的是它，连带改 samePriceUnit 的用法。
    const first = plans[0].unitPriceYuan;
    for (const p of plans) expect(p.unitPriceYuan).toBe(first);
  });

  it("⭐ 每一档都下得了单，且下单回显的积分/金额就是那一档的", async () => {
    // 这条才是「首充档的流程真的能走一遍」的证据：
    // 加进档位表但 createPaymentOrder 认不出它，等于表上有一行、路上是断的。
    for (const p of await plansOf(ipc)) {
      const order = (await ipc.call("createPaymentOrder" as never, {
        planCode: p.code,
      } as never)) as { credits: number; amountCents: number };

      expect(order.credits, `${p.code} 下单回显的积分不对`).toBe(p.credits);
      expect(order.amountCents, `${p.code} 下单回显的金额不对`).toBe(p.amountCents);
    }
  });
});
