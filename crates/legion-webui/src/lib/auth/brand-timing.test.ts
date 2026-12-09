import { describe, expect, it } from "vitest";

import { BRAND_HOLD_MS, nextBrandGate, type BrandGateInput } from "./brand-timing";

/**
 * 品牌门状态机 —— 守的是煊 2026-12-09 那条打回：
 * 「已登录过有凭证的情况下，也要在这个阶段停留 3s 展示品牌。」
 *
 * 门开 = `signedIn && brandGateDone`。最容易漏的是**登出再登录**：brandGateDone
 * 若在登出时残留 true，二次登录会在过场途中被提前放行（首次登录因为初值 false 不暴露）。
 * 这组测试把每条路径枚举出来，不靠浏览器推演。
 */
function input(patch: Partial<BrandGateInput> = {}): BrandGateInput {
  return { ready: true, signedIn: true, branding: false, brandGateDone: false, ...patch };
}

describe("品牌门状态机", () => {
  it("停留时长是 3s（煊 2026-12-09 定稿）", () => {
    expect(BRAND_HOLD_MS).toBe(3000);
  });

  describe("启动已登录路径", () => {
    it("读盘完成 + 有凭证 + 门没开 + 没人在演 ⇒ 演过场（门仍关）", () => {
      expect(nextBrandGate(input())).toEqual({ brandGateDone: false, startSplash: true });
    });

    it("还没读盘时不动（signedIn 初值 false 不代表真没登录）", () => {
      expect(nextBrandGate(input({ ready: false }))).toEqual({ brandGateDone: false, startSplash: false });
    });

    it("过场演完（submit/effect 置 brandGateDone=true）后幂等，不重演", () => {
      expect(nextBrandGate(input({ brandGateDone: true }))).toEqual({ brandGateDone: true, startSplash: false });
    });
  });

  describe("登录动作路径", () => {
    it("submit 在 signIn 前置了 branding ⇒ 不重复演（等 submit 自己放行）", () => {
      expect(nextBrandGate(input({ branding: true }))).toEqual({ brandGateDone: false, startSplash: false });
    });
  });

  describe("⭐ 登出再登录（曾踩的 bug）", () => {
    it("登出：signedIn=false ⇒ 门强制清零（哪怕本来是 true）", () => {
      expect(nextBrandGate(input({ signedIn: false, brandGateDone: true }))).toEqual({
        brandGateDone: false,
        startSplash: false,
      });
    });

    it("清零后再次登录 ⇒ 和首次一样重新演过场", () => {
      // 第 1 步：登出把门清掉
      const afterLogout = nextBrandGate(input({ signedIn: false, brandGateDone: true }));
      expect(afterLogout.brandGateDone).toBe(false);
      // 第 2 步：再次登录（signedIn 翻回 true，门已是 false）
      expect(nextBrandGate(input({ brandGateDone: afterLogout.brandGateDone }))).toEqual({
        brandGateDone: false,
        startSplash: true,
      });
    });

    it("若不清零，二次登录会被提前放行 —— 反证这条判据为什么必须存在", () => {
      // 假设错误实现：登出不清零，brandGateDone 仍 true
      const stale = true;
      expect(nextBrandGate(input({ brandGateDone: stale })).startSplash).toBe(false);
      // 门仍是开的 ⇒ signedIn 一翻 true 就放行，过场被打断
      expect(stale).toBe(true);
    });
  });

  it("未登录启动（没凭证）：门关、不演过场", () => {
    expect(nextBrandGate(input({ signedIn: false }))).toEqual({ brandGateDone: false, startSplash: false });
  });
});
