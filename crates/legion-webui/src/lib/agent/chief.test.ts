/**
 * 总协调（chief）的前端状态 —— 单测（issue #1111）。
 *
 * 覆盖两类东西：
 *
 * 1. **纯函数**（`chiefIdOf` / `staleIdOf` / `pickInitialAgentId`）——
 *    它们是三态判定的唯一出口，别处不许自己挖 `kind`。
 * 2. **store**（`createChiefStore`）—— 注入内存 storage，不碰 IPC。
 *
 * ⚠️ 这里**不测** Svelte 组件（那颗皇冠）。它的证据只可能来自实机点击 ——
 * 单测里能画出来的 DOM 不代表 Tauri webview 里能点。见 PR 的「没做到的」。
 */

import { describe, expect, it } from "vitest";
import type { OrgView } from "$lib/ipc/contract";
import {
  chiefIdOf,
  createChiefStore,
  isChiefOf,
  memoryChiefStorage,
  pickInitialAgentId,
  staleIdOf,
} from "./chief.svelte";

const withChief = (id: string): OrgView => ({
  sections: {},
  chief: { kind: "chief", id },
  path: "~/.legion/org.toml",
});
const vacant: OrgView = {
  sections: {},
  chief: { kind: "vacant" },
  path: "~/.legion/org.toml",
};
const withStale = (id: string): OrgView => ({
  sections: {},
  chief: { kind: "stale", id },
  path: "~/.legion/org.toml",
});

describe("chiefIdOf —— 只有「有效的」才算有总管", () => {
  it("chief ⇒ 那个 id", () => {
    expect(chiefIdOf(withChief("er"))).toBe("er");
  });

  it("vacant ⇒ null", () => {
    expect(chiefIdOf(vacant)).toBeNull();
  });

  /**
   * ⚠️ **这条是整组里最重要的一条。**
   *
   * `stale` 也带一个 id，但那个人**已经不在**了。就地读 `view.chief.id`
   * 会把它当成总管 ⇒ 启动时选一个不存在的会话、邮局投给一个死收件人。
   * 那种失败是静的：不报错、没人被叫醒、两边日志都干净。
   */
  it("stale ⇒ null（配了个死人不等于有总管）", () => {
    expect(chiefIdOf(withStale("已删除的"))).toBeNull();
  });

  it("还没读到（null / undefined）⇒ null，不当成 vacant", () => {
    expect(chiefIdOf(null)).toBeNull();
    expect(chiefIdOf(undefined)).toBeNull();
  });
});

describe("staleIdOf —— 只管「指错人」这一件事", () => {
  it("stale ⇒ 那个 id（界面要用它判断要不要提示）", () => {
    expect(staleIdOf(withStale("已删除的"))).toBe("已删除的");
  });

  it("chief / vacant / 未读 ⇒ null", () => {
    expect(staleIdOf(withChief("er"))).toBeNull();
    expect(staleIdOf(vacant)).toBeNull();
    expect(staleIdOf(null)).toBeNull();
  });
});

describe("isChiefOf", () => {
  it("是总管 ⇒ true；stale 指向自己也不算", () => {
    expect(isChiefOf(withChief("er"), "er")).toBe(true);
    expect(isChiefOf(withChief("er"), "rush")).toBe(false);
    expect(isChiefOf(withStale("er"), "er")).toBe(false);
    expect(isChiefOf(vacant, "er")).toBe(false);
    expect(isChiefOf(null, "er")).toBe(false);
  });
});

describe("pickInitialAgentId —— 启动时选谁", () => {
  const agents = [{ id: "adai" }, { id: "er" }, { id: "rush" }];

  it("有总管 ⇒ 选总管（不是字典序第一个）", () => {
    expect(pickInitialAgentId(agents, "rush")).toBe("rush");
  });

  it("没有总管 ⇒ 回落第一个（跟改之前逐字一致）", () => {
    expect(pickInitialAgentId(agents, null)).toBe("adai");
  });

  /**
   * ⚠️ 两个快照之间的窗口：后端说总管是 er，前端这份列表还没刷到 er。
   * 选一个不存在的 id ⇒ 会话区全空，看起来像应用坏了。
   */
  it("总管不在这次拿到的列表里 ⇒ 回落第一个，不选一个不存在的", () => {
    expect(pickInitialAgentId([{ id: "adai" }], "er")).toBe("adai");
  });

  it("一个 agent 都没有 ⇒ 空串（跟改之前一致）", () => {
    expect(pickInitialAgentId([], "er")).toBe("");
    expect(pickInitialAgentId([], null)).toBe("");
  });
});

describe("store", () => {
  it("初始状态：没读到 ⇒ value 是 null，不是 vacant", async () => {
    const store = createChiefStore(memoryChiefStorage({ known: ["er"] }));
    // ⚠️ 读之前不能假装「没有总管」—— 那会让界面先闪一个错的状态
    expect(store.value).toBeNull();
    expect(store.ready).toBe(false);
    expect(store.id).toBeNull();
  });

  it("读到 chief ⇒ id 有值、stale 为空", async () => {
    const store = createChiefStore(
      memoryChiefStorage({ chief: "er", known: ["er", "rush"] }),
    );
    await store.load();
    expect(store.id).toBe("er");
    expect(store.stale).toBeNull();
    expect(store.isChief("er")).toBe(true);
    expect(store.isChief("rush")).toBe(false);
    expect(store.ready).toBe(true);
  });

  it("读到「指了个不存在的人」⇒ id 空、stale 有值", async () => {
    const store = createChiefStore(
      memoryChiefStorage({ chief: "已删除的", known: ["er"] }),
    );
    await store.load();
    expect(store.id).toBeNull();
    expect(store.stale).toBe("已删除的");
  });

  /**
   * ⚠️ 读失败**不能 reject**（调用点在启动链上），但也**不能伪装成 vacant**。
   * 判据：`error` 有值 + `value` 保持 null —— 界面才知道「不知道」，
   * 而不是「没有」。
   */
  it("读失败 ⇒ 不抛、ready、value 保持 null、error 有值", async () => {
    const store = createChiefStore({
      load: async () => {
        throw new Error("org.toml 语法错");
      },
      setChief: async () => vacant,
    });
    await expect(store.load()).resolves.toBeUndefined();
    expect(store.ready).toBe(true);
    expect(store.value).toBeNull();
    expect(store.error).toContain("org.toml");
    expect(store.id).toBeNull();
  });

  it("设总管 ⇒ 用后端回执整个替换（不局部 patch）", async () => {
    const store = createChiefStore(memoryChiefStorage({ known: ["er", "rush"] }));
    await store.load();
    expect(store.id).toBeNull();

    await store.setChief("rush");
    expect(store.id).toBe("rush");
    expect(store.isChief("rush")).toBe(true);
  });

  it("取消总管 ⇒ 回到 vacant", async () => {
    const store = createChiefStore(
      memoryChiefStorage({ chief: "er", known: ["er", "rush"] }),
    );
    await store.load();
    await store.setChief(null);
    expect(store.id).toBeNull();
    expect(store.stale).toBeNull();
    expect(store.value?.chief.kind).toBe("vacant");
  });

  /**
   * ⚠️ 设失败要**两件事都做**：记进 `error`（界面要显示，全仓没有 toast）
   * 和抛出去（调用方要知道这次没成）。少任何一个都是「点了没反应」。
   */
  it("设一个不存在的人 ⇒ 抛出 + error 记下 + 旧值不动", async () => {
    const store = createChiefStore(
      memoryChiefStorage({ chief: "er", known: ["er"] }),
    );
    await store.load();

    await expect(store.setChief("查无此人")).rejects.toThrow(/not found/);
    expect(store.error).toContain("not found");
    // 旧值不能被写坏
    expect(store.id).toBe("er");
  });

  it("失败之后再成功一次 ⇒ error 清掉", async () => {
    const store = createChiefStore(memoryChiefStorage({ known: ["er"] }));
    await store.load();

    await expect(store.setChief("查无此人")).rejects.toThrow();
    expect(store.error).not.toBeNull();

    await store.setChief("er");
    expect(store.error).toBeNull();
    expect(store.id).toBe("er");
  });
});
