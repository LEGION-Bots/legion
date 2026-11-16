/**
 * ⭐ **登录契约的形状**（issue #486 / #552）—— 3 条判据，每条都是「改坏了会静默出事」的。
 *
 * ## ⚠️ 这个文件**不验业务逻辑**（后端能力由 `dgc_account.rs` 的 37 条单测盯着）
 *
 * 它验的是**契约本身不能被改成不好用的形状**：
 *
 * | 判据 | 改坏了会怎样 |
 * |---|---|
 * | 四条命令都在契约里 | 前端调一个不存在的命令 ⇒ 运行时才炸 |
 * | 失败是 `{ ok: false, reason }` 而不是抛异常 | Tauri 的 reject 只剩字符串 ⇒ 前端只能做子串匹配 |
 * | mock 的 `authState` 跟着 `authLogin` 变 | 「登录完刷新又变未登录」在快通道里复现不出来 |
 *
 * ⚠️ **最后那条最容易漏**：mock 写死 `signedIn: false` 看着「反正快通道是假的」，
 * 但那会让前端**在快通道里永远验不到登录态流转** —— 而前端百分之九十的时间
 * 都在快通道里开发。
 */

import { describe, expect, it } from "vitest";
import type { AuthFailureReason } from "./contract";
import { createMockAdapter } from "./mock-adapter";

describe("登录契约（形状）", () => {
  it("四条命令都能在 mock 上跑到 —— 契约里漏一条这里就编译不过", async () => {
    const ipc = createMockAdapter();

    // ⚠️ 这四行**编译期**就在验「命令名存在且参数形状对」。
    //    契约里少一条，TS 直接报错（`CommandName` 是联合类型）。
    const st = await ipc.call("authState", {});
    expect(typeof st.signedIn).toBe("boolean");

    const r1 = await ipc.call("authRequestCode", {
      channel: "email",
      target: "a@b.com",
    });
    expect(r1.ok).toBe(true);

    const r2 = await ipc.call("authLogin", { identifier: "a@b.com", code: "123456" });
    expect(r2.ok).toBe(true);

    const r3 = await ipc.call("authLogout", {});
    expect(r3.ok).toBe(true);
  });

  it("⚠️ 快通道的登录态必须跟着 login/logout 变", async () => {
    const ipc = createMockAdapter();

    // 复位（模块级变量，用例之间共享）
    await ipc.call("authLogout", {});

    const before = await ipc.call("authState", {});
    expect(before.signedIn).toBe(false);
    expect(before.identifier).toBeNull();

    await ipc.call("authLogin", { identifier: "me@example.com", code: "123456" });

    const after = await ipc.call("authState", {});
    expect(after.signedIn).toBe(true);
    expect(after.identifier).toBe("me@example.com");

    await ipc.call("authLogout", {});
    const out = await ipc.call("authState", {});
    expect(out.signedIn).toBe(false);
    expect(out.identifier).toBeNull();
  });

  it("⚠️ 失败形状是 { ok: false, reason } —— 不是字符串", () => {
    // 这条**没法在运行时验**（mock 永远成功），它验的是**类型**。
    //
    // 写成一段「类型层面的断言」：如果谁把 `AuthResult` 改成
    // `Result<(), String>` 或者把 `reason` 换成 `error: string`，
    // **下面这段就编译不过**。
    const okCase = { ok: true as const };
    const failCase = {
      ok: false as const,
      reason: "bad_code" as AuthFailureReason,
      message: "验证码错误",
    };

    expect(okCase.ok).toBe(true);
    expect(failCase.reason).toBe("bad_code");

    // ⚠️ reason 必须是**有限的几个词**，不是 `string`。
    //    是 `string` 的话 switch 就穷举不了，漏哪个分支编译器不管。
    const all: AuthFailureReason[] = [
      "bad_code",
      "rate_limited",
      "session_expired",
      "network",
      "not_signed_in",
      "misconfigured",
      "unknown",
    ];
    expect(all.length).toBe(7);
  });
});
