/**
 * 授信名单的**纯函数**（#1283）—— 两条，都是「别让判据散在组件里」那种。
 *
 * 这里测不到的（别假装覆盖了）：
 * - 点「保存」之后真的写进了库 —— 靠快通道（mock 只存内存）和真 Tauri 验；
 * - 列表的加载 / 空 / 错三态 —— 靠 `ContactsSection.test.ts` 的 SSR 初态 + 快通道。
 */

import { describe, expect, it } from "vitest";
import { displayAddr, isRegistered, type MailContactRow } from "./contacts";

function row(over: Partial<MailContactRow> = {}): MailContactRow {
  return {
    addr: "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat",
    raw: "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat",
    state: "unknown",
    label: null,
    note: null,
    channel: "weixin",
    received: 32,
    sent: 28,
    lastAt: "2026-12-20T14:03:37Z",
    ...over,
  };
}

describe("displayAddr", () => {
  it("⭐ 有原文就显原文 —— 微信 openid 大小写敏感，拿 key() 显示对不上号", () => {
    expect(displayAddr(row())).toBe("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat");
  });

  it("没有原文（raw = null）回落 addr", () => {
    expect(displayAddr(row({ raw: null, addr: "laopo@qq.com" }))).toBe("laopo@qq.com");
  });
});

describe("isRegistered", () => {
  it("看的是 state，不是 label 有没有值", () => {
    expect(isRegistered(row({ state: "registered", label: "老婆" }))).toBe(true);
    expect(isRegistered(row({ state: "unknown", label: null }))).toBe(false);
    // 造一个「状态说未登记、却带着 label」的怪行 —— 判据必须只听 state（Rust 算的）
    expect(isRegistered(row({ state: "unknown", label: "不该看这个" }))).toBe(false);
  });
});
