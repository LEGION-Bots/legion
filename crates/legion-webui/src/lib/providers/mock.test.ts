/**
 * `providers/mock.ts` 的判据测试（#614）。
 *
 * # ⚠️ 这个文件测的是**判据**，不是「mock 能不能跑」
 *
 * 这里每一条都对应 `src-tauri/src/providers_cmds.rs` 里的一条 Rust 测试。
 * 两边各测一份是**故意的**：跨语言没法共享实现，而这条链上最容易出的事
 * 就是「Rust 改了、mock 没跟上」—— 那时快通道全绿（它测的是 mock），
 * 真机上是另一套行为。
 *
 * 具体盯的三件事：
 *
 * | 判据 | 搞错的后果 |
 * |---|---|
 * | `apiKey` 缺席 ⇒ **不改** | 用户不碰 key 字段、只改地址，保存时把 key 抹了 |
 * | `apiKey: ""` ⇒ **清空** | 用户想删 key，实际什么都没发生，而界面显示已清 |
 * | 换 key ⇒ `secretName` 一起清 | 两个都填 ⇒ Rust 的 `validate` 直接报错 |
 */

import { beforeEach, describe, expect, it } from "vitest";

import { applyDraft, mergeInto, providersMockHandlers, resetProvidersMock } from "./mock";
import type { ProviderDraft, ProviderRow } from "../ipc/contract";

function row(over: Partial<ProviderRow> = {}): ProviderRow {
  return {
    id: "magpie",
    displayName: "本地网关",
    kind: "custom",
    baseUrl: "http://127.0.0.1:3425",
    keyState: "plain",
    secretName: null,
    models: null,
    ...over,
  };
}

function draft(over: Partial<ProviderDraft> = {}): ProviderDraft {
  return {
    id: "magpie",
    displayName: null,
    baseUrl: "http://127.0.0.1:3425",
    ...over,
  };
}

beforeEach(() => {
  resetProvidersMock();
});

describe("apiKey 三态（跟 Rust 的 merge_draft 一一对应）", () => {
  it("缺席 ⇒ 不改已存的明文 key", () => {
    const got = applyDraft(row({ keyState: "plain" }), draft({ apiKey: undefined }));
    expect(got.keyState).toBe("plain");
  });

  it("null ⇒ 同样不改（前端传 null 和 undefined 一样）", () => {
    const got = applyDraft(row({ keyState: "plain" }), draft({ apiKey: null }));
    expect(got.keyState).toBe("plain");
  });

  it("⚠️ 缺席 ⇒ 连 secret 引用也不动（分家之后最要紧的一条）", () => {
    // 设置页只写明文，但**读**要认旧引用。用户只改地址时，
    // 那个 `api_key_secret = "magpie-key"` 必须原样留着。
    const got = applyDraft(
      row({ keyState: "secret", secretName: "magpie-key" }),
      draft({ apiKey: undefined, baseUrl: "http://new:1" }),
    );
    expect(got.keyState).toBe("secret");
    expect(got.secretName).toBe("magpie-key");
    expect(got.baseUrl).toBe("http://new:1");
  });

  it("空串 ⇒ 清空（两个都删）", () => {
    const got = applyDraft(
      row({ keyState: "secret", secretName: "magpie-key" }),
      draft({ apiKey: "" }),
    );
    expect(got.keyState).toBe("none");
    expect(got.secretName).toBeNull();
  });

  it("全空白 ⇒ 也算清空（不是「填了一个空格 key」）", () => {
    const got = applyDraft(row({ keyState: "plain" }), draft({ apiKey: "   " }));
    expect(got.keyState).toBe("none");
  });

  it("⚠️ 换新 key ⇒ 写成 plain，并把 secret 引用一起清掉", () => {
    // 两个都填 Rust 的 validate 会报错（#630 的「二选一」）
    const got = applyDraft(
      row({ keyState: "secret", secretName: "magpie-key" }),
      draft({ apiKey: "sk-new" }),
    );
    expect(got.keyState).toBe("plain");
    expect(got.secretName).toBeNull();
  });

  it("新的一条（prev 为 undefined）默认是 none", () => {
    const got = applyDraft(undefined, draft({ id: "new", apiKey: undefined }));
    expect(got.keyState).toBe("none");
  });
});

describe("mergeInto 的校验 —— 报错时**什么都不改**", () => {
  const base = [row({ id: "a", keyState: "plain" })];

  it("平台保留名 dgc 直接拒", () => {
    const { next, error } = mergeInto(base, draft({ id: "dgc", apiKey: "k" }));
    expect(error).toContain("平台保留");
    expect(next).toEqual(base);
  });

  it("id 空 ⇒ 拒", () => {
    const { error } = mergeInto(base, draft({ id: "  ", apiKey: "k" }));
    expect(error).toContain("id 不能为空");
  });

  it("没 base_url ⇒ 拒", () => {
    const { error } = mergeInto(base, draft({ id: "x", baseUrl: null, apiKey: "k" }));
    expect(error).toContain("必须写 base_url");
  });

  it("⚠️ 清空 key 之后过不了校验 ⇒ 列表原样不动", () => {
    // 跟 Rust 一致：validate 在落盘**之前**。如果这条错了，
    // 现象是「界面报错、但配置已经被改了」—— 比不报错还糟。
    const { next, error } = mergeInto(base, draft({ id: "a", apiKey: "" }));
    expect(error).toContain("还没配 key");
    expect(next).toEqual(base);
  });

  it("新增一条 ⇒ 追加在末尾、不动别条", () => {
    const { next, error } = mergeInto(base, draft({ id: "b", apiKey: "k" }));
    expect(error).toBeUndefined();
    expect(next.map((r) => r.id)).toEqual(["a", "b"]);
    expect(next[1].kind).toBe("custom");
  });

  it("改一条 ⇒ 就地在原位改", () => {
    const { next } = mergeInto(base, draft({ id: "a", baseUrl: "http://x:9", apiKey: "k2" }));
    expect(next).toHaveLength(1);
    expect(next[0].baseUrl).toBe("http://x:9");
  });

  it("⚠️ 不改入参（纯函数）", () => {
    const input = [row({ id: "a", baseUrl: "http://old:1" })];
    const snapshot = JSON.parse(JSON.stringify(input));
    mergeInto(input, draft({ id: "a", baseUrl: "http://new:1", apiKey: "k" }));
    expect(input).toEqual(snapshot);
  });
});

describe("handlers 的行为", () => {
  it("列表里**没有**平台那条", async () => {
    const v = await providersMockHandlers.listProviders();
    expect(v.providers.length).toBeGreaterThan(0);
    expect(v.providers.some((p) => p.id === "dgc")).toBe(false);
  });

  it("保存后列表真的多一条", async () => {
    const before = (await providersMockHandlers.listProviders()).providers.length;
    const out = await providersMockHandlers.saveProvider({
      draft: draft({ id: "extra", baseUrl: "https://x.example.com", apiKey: "sk-x" }),
    });
    expect(out.view.providers).toHaveLength(before + 1);
    expect(out.notice).toBeNull();
  });

  it("删掉后列表真的少一条", async () => {
    const before = (await providersMockHandlers.listProviders()).providers.length;
    const out = await providersMockHandlers.deleteProvider({ id: "corp" });
    expect(out.view.providers).toHaveLength(before - 1);
    expect(out.view.providers.some((p) => p.id === "corp")).toBe(false);
  });

  it("删不存在的 ⇒ 报错，不静默当成功", async () => {
    await expect(providersMockHandlers.deleteProvider({ id: "nope" })).rejects.toThrow(
      /没有 id/,
    );
  });

  it("删 dgc ⇒ 报错", async () => {
    await expect(providersMockHandlers.deleteProvider({ id: "dgc" })).rejects.toThrow(
      /平台保留/,
    );
  });

  it("测试连接成功 ⇒ 给模型条数和样例", async () => {
    const out = await providersMockHandlers.testProvider({
      draft: draft({ id: "magpie", apiKey: "sk-x" }),
    });
    expect(out.modelCount).toBeGreaterThan(0);
    expect(out.sample.length).toBeGreaterThan(0);
  });

  it("测试连接失败可以确定性触发（地址含 fail）", async () => {
    await expect(
      providersMockHandlers.testProvider({
        draft: draft({ id: "magpie", baseUrl: "https://fail.example.com", apiKey: "sk-x" }),
      }),
    ).rejects.toThrow(/401/);
  });

  it("留空 key 时用**已保存的**（编辑态只改地址也能测）", async () => {
    // 夹具里 magpie 是 secret 状态 ⇒ 有 key 可用
    const out = await providersMockHandlers.testProvider({
      draft: draft({ id: "magpie", apiKey: undefined }),
    });
    expect(out.modelCount).toBeGreaterThan(0);
  });

  it("留空 key 且这条根本没配过 ⇒ 报「还没填 key」而不是「连不上」", async () => {
    // 这两件事的处置完全不同：补 key vs 查网络
    await expect(
      providersMockHandlers.testProvider({
        draft: draft({ id: "从不存在的", baseUrl: "https://x.example.com", apiKey: undefined }),
      }),
    ).rejects.toThrow(/还没配 key/);
  });

  it("⚠️ 测试连接不落盘：测完列表一个字都没变", async () => {
    const before = await providersMockHandlers.listProviders();
    await providersMockHandlers.testProvider({
      draft: draft({ id: "magpie", apiKey: "sk-x" }),
    });
    const after = await providersMockHandlers.listProviders();
    expect(after).toEqual(before);
  });
});

// ── #902：手工模型清单 ────────────────────────────────────────────────
//
// 火山方舟 Agent Plan 那类上游**数据面没有 `/models`** —— 不填清单
// 就一个模型都选不到（菜单空 ⇒ 对话发不出去）。这三条守的是快通道侧
// 跟 Rust 侧同一条判据。
describe("手工模型清单（#902）", () => {
  it("草稿里填了清单 ⇒ 保存后带上（trim + 丢空项）", () => {
    const out = applyDraft(undefined, {
      id: "ark",
      displayName: null,
      baseUrl: "https://ark.cn-beijing.volces.com/api/plan/v3",
      apiKey: "sk-x",
      models: ["  ark-code-latest  ", "", "doubao-seed-2.1-pro"],
    });
    expect(out.models).toEqual(["ark-code-latest", "doubao-seed-2.1-pro"]);
  });

  it("清单清空 ⇒ `null`（回到自动拉，不留一个空数组）", () => {
    const out = applyDraft(
      row({ models: ["m1"] }),
      { id: "magpie", displayName: null, baseUrl: "http://127.0.0.1:3425", models: [] },
    );
    expect(out.models).toBeNull();
  });

  it("⭐ 填了清单 ⇒ 测试连接不发 /models 探测，并如实说明「没验网络」", async () => {
    // ⚠️ 关键：它**不能**去撞那个 `fail` 端点 —— 那正是「探测 /models」的行为。
    //    手工清单的意义就是「别猜」，所以这里连地址都是瞎写的。
    const out = await providersMockHandlers.testProvider({
      draft: {
        id: "ark",
        displayName: null,
        baseUrl: "https://fail.example.com/api/plan/v3",
        apiKey: "sk-x",
        models: ["ark-code-latest"],
      },
    });
    expect(out.modelCount).toBe(1);
    expect(out.sample).toEqual(["ark-code-latest"]);
    expect(out.note).toMatch(/没有探测/);
  });

  it("没填清单 ⇒ 走原来那条（note 为空）", async () => {
    const out = await providersMockHandlers.testProvider({
      draft: draft({ id: "magpie", apiKey: "sk-x" }),
    });
    expect(out.note).toBeNull();
  });
});
