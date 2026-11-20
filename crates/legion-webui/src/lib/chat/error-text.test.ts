import { describe, expect, it } from "vitest";

import { displayError } from "./error-text";

/**
 * ⚠️ 这里的夹具**是事故原文**（#640 真机截图 2026-11-16），不是编的。
 *
 * 判据：release 下这句里的每一个后端细节都不能出现在界面上。
 */
const REAL_403 =
  "chat completion 流式请求失败: 403 Forbidden new_api_error: token quota is not " +
  "enough, token remain quota: $ 0.020000, need quota: $ 0.067700 (request id: " +
  "202611161257337568190638268d9d7U7d4Wd) (param: ) (code: pre_consume_token_quota_failed)";

/** 这段里的东西用户不该看到 —— 逐条列出来，别只断言「等于兜底文案」。 */
const LEAKS = [
  "403", // 状态码
  "new_api_error", // 中转站内部 type
  "token remain quota", // 计费单位
  "$ 0.020000", // 余额
  "request id", // 请求追踪 id
  "pre_consume_token_quota_failed", // 内部错误码
];

/**
 * 兜底文案的测试夹具。
 *
 * ⚠️ 真实的在 `i18n/messages/zh.ts::chat.errorUnknown`（唯一出处）——
 * 这里不 import 它：这个函数是纯的，不该依赖 i18n 运行时。
 */
const FALLBACK = "[fallback]";

describe("displayError —— release 不许漏后端细节", () => {
  it("⚠️ release：界面文本里一个后端细节都不许有", () => {
    const got = displayError(REAL_403, false, FALLBACK);

    expect(got.text).toBe(FALLBACK);
    expect(got.redacted).toBe(true);

    for (const leak of LEAKS) {
      expect(got.text, `release 文本里漏了「${leak}」`).not.toContain(leak);
    }
  });

  it("⚠️ isDev = null（buildInfo 读失败）⇒ 按 release 处理", () => {
    const got = displayError(REAL_403, null, FALLBACK);

    expect(got.text).toBe(FALLBACK);
    expect(got.redacted).toBe(true);
  });
});

describe("displayError —— dev 必须看得见原文", () => {
  it("dev：原文**逐字**透出（截断、改写都不行，排障要靠它）", () => {
    const got = displayError(REAL_403, true, FALLBACK);

    expect(got.text).toBe(REAL_403);
    expect(got.redacted).toBe(false);
  });

  it("dev：前后空白会被 trim（后端拼接时偶尔带换行）", () => {
    expect(displayError("  boom \n", true, FALLBACK).text).toBe("boom");
  });
});

describe("displayError —— 空原文", () => {
  it("空串 / undefined / null ⇒ 兜底文案（空的红色 ✕ 什么都不说）", () => {
    for (const raw of ["", "   ", undefined, null]) {
      const got = displayError(raw, true, FALLBACK);

      expect(got.text, `raw=${JSON.stringify(raw)}`).toBe(FALLBACK);
      expect(got.redacted).toBe(true);
    }
  });
});
