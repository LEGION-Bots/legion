import { describe, expect, it } from "vitest";

import { shouldMountLoginGate } from "./login-gate";

/**
 * 这组测试守的是一条**安全性质**，不是交互细节：
 *
 * > **release 构建里没有任何办法跳过登录。**
 *
 * 写错一次 = 给所有装了 release 包的人开后门，而且 dev 下工作完全正常，
 * 肉眼看不出来。
 */
describe("登录门开关", () => {
  describe("⭐⭐ release 构建：跳过登录**结构上不可能**", () => {
    it("?skip-login=1 在 release 里无效", () => {
      expect(shouldMountLoginGate("?skip-login=1", false)).toBe(true);
    });

    it("各种花样的 skip-login 都不行", () => {
      for (const q of [
        "?skip-login",
        "?skip-login=1",
        "?skip-login=true",
        "?skip-login=yes",
        "?a=1&skip-login",
        "?skip-login=1&login=",
      ]) {
        expect(shouldMountLoginGate(q, false), `release 下 ${q} 不该放行`).toBe(true);
      }
    });

    it("⚠️ buildInfo 读失败（isDev=null）⇒ 按 release 处理", () => {
      // 这是安全默认：宁可多要一次登录，不可放过没登录的人
      expect(shouldMountLoginGate("?skip-login=1", null)).toBe(true);
      expect(shouldMountLoginGate("", null)).toBe(true);
    });
  });

  describe("dev 构建：留一条逃生阀", () => {
    it("?skip-login=1 能进主界面", () => {
      // 判据：登录页是唯一入口时，它坏了就等于应用坏了
      expect(shouldMountLoginGate("?skip-login=1", true)).toBe(false);
    });

    it("不带参数时仍然是登录门（默认就是正式走登录流程）", () => {
      expect(shouldMountLoginGate("", true)).toBe(true);
    });
  });

  describe("?login=1 永远幂等", () => {
    it("两种构建、有没有 skip-login，都能强制进登录门", () => {
      for (const isDev of [true, false, null]) {
        expect(shouldMountLoginGate("?login=1", isDev)).toBe(true);
      }
      // ⚠️ login 优先于 skip-login：显式要求登录时不该被跳过参数盖掉
      expect(shouldMountLoginGate("?login=1&skip-login=1", true)).toBe(true);
    });
  });

  it("默认（什么都没传）就是挂登录门 —— 这是 2026-11-16 翻转后的正式行为", () => {
    for (const isDev of [true, false, null]) {
      expect(shouldMountLoginGate("", isDev)).toBe(true);
    }
  });
});
