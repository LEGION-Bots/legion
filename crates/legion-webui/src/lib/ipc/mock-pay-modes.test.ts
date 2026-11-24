/**
 * ⭐ **快通道里每一个 `?pay=` 失败态都必须真的造得出来** —— 把注释里的纪律变成机制
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么这条测试存在
 * ══════════════════════════════════════════════════════════════
 *
 * `mock-adapter.ts` 的充值那一段自己写着一条判据：
 *
 * > 判据：**每个失败态都必须有办法在快通道里造出来**。造不出来的失败态
 * > 等于从没被看过 —— 那它就是「上线后第一次出现」。
 *
 * 这句话是**对的**，但它当时只是注释。注释会腐化：谁把 `unknown` 那个分支
 * 删掉/改坏，没有任何东西会红 —— 而 `unknown` 恰恰是「服务端给了个我们认不出的
 * 状态」那条兜底，删了它，上线后第一次撞见就是第一次看见。
 *
 * 这就是 `#814` 里「`?pay=unknown` 我有没有点过 —— 记忆里找不到」的成因：
 * **不是人懒，是没有东西在替人盯着。**
 *
 * ══════════════════════════════════════════════════════════════
 * 这条测试锁的是什么（两层，缺一层就没用）
 * ══════════════════════════════════════════════════════════════
 *
 * ① **每个模式真的造得出来** —— 逐个调 IPC，断言形态；
 * ② ⭐ **注释里列的每个模式都被 ① 覆盖了** —— 扫源码文本比对。
 *
 * ⚠️ 只有 ① 没用：新增第 7 个失败态时，只要没人在本文件的表里加一行，
 * ① 照样全绿，而新模式又变成「从没被看过」。② 补的就是这个洞。
 *
 * 这跟 `mermaid-brand-token.test.ts` / `avatar-mount-deps.test.ts` 是同一个套路
 * （本仓库多处用「读源码文本」当闸门），也跟 `command-name.test.ts` 的想法一致：
 * **一条防线如果覆盖范围是手写的，它的覆盖范围就等于「上一次踩坑时那几条」。**
 *
 * ══════════════════════════════════════════════════════════════
 * 测不到什么（先读这段）
 * ══════════════════════════════════════════════════════════════
 *
 * 本仓库 vitest 是 **node 环境**（没有 jsdom / happy-dom，刻意不加依赖）。
 * ⇒ 这里验的是**数据层**：mock 造出的 status 对不对。
 * **不验** `TopupDialog` 把 `unknown` 渲染成 `topup-result-unknown` 那块 ——
 * 那需要 DOM，只能真机看。两件事别混。
 */

// @ts-expect-error —— TS2307：本仓库没装 @types/node（tsconfig 只 include src），运行时存在
import { readFileSync } from "node:fs";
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

/** 每个模式 → 一个探针。探针返回该模式「应该被观测到的形态」。 */
const PROBES: Record<string, (ipc: Adapter, orderNo: string) => Promise<Record<string, unknown>>> = {
  "plans-fail": async (ipc, orderNo) => {
    try {
      await ipc.call("paymentPlans" as never, undefined as never);
      return { threw: false };
    } catch (e) {
      return { threw: true, body: JSON.parse(String(e)) };
    }
  },
  "create-fail": async (ipc, orderNo) => {
    try {
      await ipc.call("createPaymentOrder" as never, { planCode: "starter" } as never);
      return { threw: false };
    } catch (e) {
      return { threw: true, body: JSON.parse(String(e)) };
    }
  },
  slow: async (ipc, orderNo) => {
    const o = (await ipc.call("paymentOrder" as never, { orderNo } as never)) as never;
    return { kind: (o as { status: { kind: string } }).status.kind };
  },
  expired: async (ipc, orderNo) => {
    const o = (await ipc.call("paymentOrder" as never, { orderNo } as never)) as never;
    const r = o as { status: { kind: string }; payUrl: string | null };
    return { kind: r.status.kind, payUrl: r.payUrl };
  },
  "poll-fail": async (ipc, orderNo) => {
    try {
      await ipc.call("paymentOrder" as never, { orderNo } as never);
      return { threw: false };
    } catch (e) {
      return { threw: true, body: JSON.parse(String(e)) };
    }
  },
  unknown: async (ipc, orderNo) => {
    const o = (await ipc.call("paymentOrder" as never, { orderNo } as never)) as never;
    const r = o as { status: { kind: string; raw?: string } };
    return { kind: r.status.kind, raw: r.status.raw };
  },
};

describe("快通道 ?pay= 每个失败态都造得出来", () => {
  let ipc: Adapter;
  let orderNo = "";

  beforeEach(async () => {
    setPayMode("");
    ipc = createMockAdapter();
    // 每次建单重置模块级 `mockPayOrder` —— 让各用例互不串台
    // ⚠️ 订单号必须用**真实建出来的那个**：`paymentOrder` 会校验 orderNo，
    //    传一个假号会先撞 404（`rejected`），把真正的模式分支挡住 —— 我第一版就是这么错的。
    const created = (await ipc.call("createPaymentOrder" as never, {
      planCode: "starter",
    } as never)) as { orderNo: string };
    orderNo = created.orderNo;
  });

  // ── ② 机制：注释里列的每个模式，都必须在上面的覆盖表里 ──
  it("⭐ 注释里列出的每个 `?pay=` 模式都被覆盖（加新模式忘了测 ⇒ 这条红）", () => {
    const src = readFileSync(new URL("./mock-adapter.ts", import.meta.url), "utf-8");
    // 注释里的写法：`//     ?pay=plans-fail     档位拉不到`
    const documented = [...src.matchAll(/^\s*\/\/\s+\?pay=([a-z][a-z-]*)/gm)].map((m) => m[1]);

    // 自检：抽不到任何模式 ⇒ 正则坏了，别把它当成「没有模式」
    expect(documented.length).toBeGreaterThanOrEqual(6);

    const uncovered = documented.filter((m) => !(m in PROBES));
    expect(
      uncovered,
      `mock-adapter.ts 注释里列了但本文件没测的模式：${uncovered.join(", ")}。` +
        `\n要么补一条探针，要么把注释里那行删掉 —— 但别让它留在注释里假装被验过。`,
    ).toEqual([]);
  });

  // 反向自检：正则本身是好的（否则上面那条是假绿）
  it("反向自检：覆盖表里的模式反过来也都写在注释里（防止表里塞了不存在的模式）", () => {
    const src = readFileSync(new URL("./mock-adapter.ts", import.meta.url), "utf-8");
    const documented = new Set([...src.matchAll(/^\s*\/\/\s+\?pay=([a-z][a-z-]*)/gm)].map((m) => m[1]));
    const phantom = Object.keys(PROBES).filter((m) => !documented.has(m));
    expect(phantom, `覆盖表里有注释没提的模式：${phantom.join(", ")}`).toEqual([]);
  });

  // ── ① 每个模式真能造出来，且形态对 ──
  it("plans-fail：拉档位抛错（前端才有 plansError 可渲染）", async () => {
    setPayMode("plans-fail");
    const r = await PROBES["plans-fail"](ipc, orderNo);
    expect(r.threw).toBe(true);
    expect((r.body as { kind: string }).kind).toBe("net");
  });

  it("create-fail：下单抛 rejected", async () => {
    setPayMode("create-fail");
    const r = await PROBES["create-fail"](ipc, orderNo);
    expect(r.threw).toBe(true);
    expect((r.body as { kind: string }).kind).toBe("rejected");
  });

  it("slow：一直 pending（停在「等待支付」那屏）", async () => {
    setPayMode("slow");
    expect((await PROBES["slow"](ipc, orderNo)).kind).toBe("pending");
  });

  it("expired：expired 且 payUrl 为 null", async () => {
    setPayMode("expired");
    const r = await PROBES["expired"](ipc, orderNo);
    expect(r.kind).toBe("expired");
    expect(r.payUrl).toBeNull();
  });

  it("poll-fail：查单抛 net（供 store 累计到阈值）", async () => {
    setPayMode("poll-fail");
    const r = await PROBES["poll-fail"](ipc, orderNo);
    expect(r.threw).toBe(true);
    expect((r.body as { kind: string }).kind).toBe("net");
  });

  it("⭐ unknown：认不出的状态带 raw 原文（唯一能从没被看过的那条兜底）", async () => {
    setPayMode("unknown");
    const r = await PROBES["unknown"](ipc, orderNo);
    expect(r.kind).toBe("unknown");
    // raw 必须带回来 —— 报障时这是唯一线索（TopupDialog 会原样显示它）
    expect(typeof r.raw).toBe("string");
    expect((r.raw as string).length).toBeGreaterThan(0);
  });
});
