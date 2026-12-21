import { describe, it, expect } from "vitest";
import {
  isMuted,
  mutedKey,
  mutedNotInRoster,
  toggleMuted,
  webhookDirty,
  webhookTargetUrl,
} from "./webhook-logic";

describe("mutedKey — 跟后端 normalize_target 同一口径", () => {
  it("裸 id / 完整地址 / 大小写 ⇒ 同一个 key", () => {
    expect(mutedKey("zg")).toBe("zg");
    expect(mutedKey("zg@legion.local")).toBe("zg");
    expect(mutedKey("  ZG  ")).toBe("zg");
    expect(mutedKey("ZG@Legion.Local")).toBe("zg");
  });

  it("认不出来的格子 ⇒ null（正是后端 unparsedMuted 那批）", () => {
    expect(mutedKey("")).toBeNull();
    expect(mutedKey("   ")).toBeNull();
    expect(mutedKey("zg@other.com")).toBeNull();
    expect(mutedKey("a@b@legion.local")).toBeNull();
    expect(mutedKey("zg @legion.local")).toBeNull();
  });
});

describe("isMuted — 名单里写的是完整地址，裸 id 也得亮着", () => {
  it("`zg` 静音了 ⇒ 问 `zg` / `zg@legion.local` 都说在名单里", () => {
    expect(isMuted(["zg"], "zg")).toBe(true);
    expect(isMuted(["zg@legion.local"], "zg")).toBe(true);
    expect(isMuted(["zg"], "ade")).toBe(false);
  });
});

describe("toggleMuted", () => {
  it("勾上写裸 id；取消把同 key 的写法一起去掉", () => {
    expect(toggleMuted([], "zg", true)).toEqual(["zg"]);
    expect(toggleMuted(["zg@legion.local", "ade"], "zg", false)).toEqual(["ade"]);
  });

  it("⚠️ 取消一条 `zg` 后，`zg@legion.local` 不许还留着", () => {
    const got = toggleMuted(["zg", "zg@legion.local", "ade"], "zg", false);
    expect(got).toEqual(["ade"]);
    expect(isMuted(got, "zg")).toBe(false);
  });

  it("不改原数组（名单来自 store / 上次保存的结果）", () => {
    const before = ["ade"];
    toggleMuted(before, "zg", true);
    expect(before).toEqual(["ade"]);
  });
});

describe("mutedNotInRoster", () => {
  it("不在 agent 名单里的（删掉的人 / 手写地址）要露出来", () => {
    expect(mutedNotInRoster(["zg", "oldgone"], ["zg", "ade"])).toEqual(["oldgone"]);
    expect(mutedNotInRoster(["zg@legion.local", "ade"], ["zg", "ade"])).toEqual([]);
  });

  it("认不出来的（写错）不在这里 —— 走后端的 unparsedMuted 那行红字", () => {
    expect(mutedNotInRoster(["zg@other.com"], ["zg"])).toEqual([]);
  });

  it("同一个人两种写法只出一行", () => {
    expect(mutedNotInRoster(["gone", "gone@legion.local"], ["zg"])).toEqual(["gone"]);
  });
});

describe("webhookDirty — 保存按钮亮不亮", () => {
  const saved = { enabled: false, bind: "127.0.0.1", port: 18990, muted: ["er"] };
  const form = (over: Partial<Parameters<typeof webhookDirty>[0]> = {}) => ({
    enabled: false,
    bind: "127.0.0.1",
    portText: "18990",
    muted: ["er"],
    ...over,
  });

  it("刚读回来（表单 == status）⇒ 不脏（按钮置灰）", () => {
    expect(webhookDirty(form(), saved)).toBe(false);
  });

  it("改任一项 ⇒ 脏", () => {
    expect(webhookDirty(form({ enabled: true }), saved)).toBe(true);
    expect(webhookDirty(form({ bind: "192.168.0.8" }), saved)).toBe(true);
    expect(webhookDirty(form({ portText: "18991" }), saved)).toBe(true);
    expect(webhookDirty(form({ muted: [] }), saved)).toBe(true);
  });

  it("bind 前后空格不算修改（保存时也会 trim）；端口是空串/非数字算脏", () => {
    expect(webhookDirty(form({ bind: " 127.0.0.1 " }), saved)).toBe(false);
    expect(webhookDirty(form({ bind: " 127.0.0.1", portText: " 18990 " }), saved)).toBe(false);
    expect(webhookDirty(form({ portText: "" }), saved)).toBe(true);
    expect(webhookDirty(form({ portText: "abc" }), saved)).toBe(true);
  });

  it("静音名单：写法不同 / 顺序不同不算修改", () => {
    expect(webhookDirty(form({ muted: ["ER@legion.local"] }), saved)).toBe(false);
    expect(
      webhookDirty(form({ muted: ["er", "zg"] }), { ...saved, muted: ["zg", "er"] }),
    ).toBe(false);
  });

  it("⚠️ 后端返回的 `zg` vs 表单 `zg@legion.local`：不算脏（同一人）", () => {
    expect(webhookDirty(form({ muted: ["zg@legion.local"] }), { ...saved, muted: ["zg"] })).toBe(
      false,
    );
  });
});

describe("webhookTargetUrl", () => {
  it("拼出来跟后端 status.url 同形", () => {
    expect(webhookTargetUrl("127.0.0.1", "18990")).toBe("http://127.0.0.1:18990/api/webhook");
    expect(webhookTargetUrl(" 192.168.0.8 ", " 18990 ")).toBe(
      "http://192.168.0.8:18990/api/webhook",
    );
  });

  it("IPv6 加方括号", () => {
    expect(webhookTargetUrl("::1", "18990")).toBe("http://[::1]:18990/api/webhook");
  });

  it("拼不出来 ⇒ 空串（界面给占位，不显示半截地址）", () => {
    expect(webhookTargetUrl("", "18990")).toBe("");
    expect(webhookTargetUrl("127.0.0.1", "")).toBe("");
    expect(webhookTargetUrl("127.0.0.1", "abc")).toBe("");
  });
});
