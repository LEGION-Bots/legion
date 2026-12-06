/**
 * 列表视图分组折叠 —— 纯逻辑判据。
 *
 * ⚠️ 这些是全在 `collapsed.ts` 里的纯函数；持久化的 try/catch 在
 * `store.svelte.ts`（那一层没有单测，只有这里的语义有）。
 */
import { describe, expect, it } from "vitest";
import {
  COLLAPSED_STORAGE_KEY,
  DEFAULT_COLLAPSED,
  LIST_GROUP_ORDER,
  isGroupCollapsed,
  parseCollapsed,
  serializeCollapsed,
  toggleCollapsed,
} from "./collapsed";
import type { TodoStatus } from "./model";

describe("折叠状态的默认值", () => {
  it("默认只收起归档性质的两组：已完成 + 已取消", () => {
    expect([...DEFAULT_COLLAPSED].sort()).toEqual(["cancelled", "done"]);
  });

  /**
   * ⚠️ 这条锁的是「别顺手把正在干的活也藏起来」。
   * `doing` / `pending` 默认看不见会让人以为列表空了。
   */
  it("默认**不许**收起 doing / pending", () => {
    expect(DEFAULT_COLLAPSED).not.toContain("doing");
    expect(DEFAULT_COLLAPSED).not.toContain("pending");
  });

  it("四个分组顺序固定：进行中 → 待办 → 已完成 → 已取消", () => {
    expect(LIST_GROUP_ORDER).toEqual(["doing", "pending", "done", "cancelled"]);
  });

  it("存储键带 legion.todo. 前缀（跟其它界面状态分开）", () => {
    expect(COLLAPSED_STORAGE_KEY.startsWith("legion.todo.")).toBe(true);
  });
});

describe("parseCollapsed：三种「空」必须分开", () => {
  /**
   * ⭐ 本文件最重要的一条。
   * 键不存在 ⇒ 从没用过 ⇒ 默认（收起已完成/已取消）。
   */
  it("键不存在（null）⇒ 默认", () => {
    expect(parseCollapsed(null)).toEqual([...DEFAULT_COLLAPSED]);
  });

  /**
   * ⭐⭐ 用户手点开了四个组 ⇒ 存的是 `"[]"` ⇒ **必须读回空数组**。
   * 如果这里塌缩成默认，用户「全部展开」这个选择就丢了 ——
   * 记住状态的功能等于失效，而且失效得没人能看出来。
   */
  it("存的是空数组 `\"[]\"` ⇒ 空数组（不是默认）", () => {
    expect(parseCollapsed("[]")).toEqual([]);
  });

  it("存储坏了（非 JSON）⇒ 默认", () => {
    expect(parseCollapsed("不是 json")).toEqual([...DEFAULT_COLLAPSED]);
  });

  it("空串 ⇒ 默认（空串不是「空数组」）", () => {
    expect(parseCollapsed("")).toEqual([...DEFAULT_COLLAPSED]);
  });

  it("JSON 但不是数组（对象 / 字符串 / 数字）⇒ 默认", () => {
    expect(parseCollapsed('{"done":true}')).toEqual([...DEFAULT_COLLAPSED]);
    expect(parseCollapsed('"done"')).toEqual([...DEFAULT_COLLAPSED]);
    expect(parseCollapsed("42")).toEqual([...DEFAULT_COLLAPSED]);
  });

  it("单项非法（\"trash\" / 数字）⇒ 丢掉那一项，其余照读", () => {
    expect(parseCollapsed('["trash","done",7]')).toEqual(["done"]);
  });

  it("重复项去重并按固定顺序返回", () => {
    expect(parseCollapsed('["cancelled","done","done"]')).toEqual(["done", "cancelled"]);
  });

  it("大小写不对 ⇒ 当成非法项丢掉（不猜）", () => {
    expect(parseCollapsed('["Done"]')).toEqual([]);
  });
});

describe("toggleCollapsed", () => {
  it("收起 → 展开", () => {
    expect(toggleCollapsed(["done", "cancelled"], "done")).toEqual(["cancelled"]);
  });

  it("展开 → 收起（新项补在末尾）", () => {
    expect(toggleCollapsed(["cancelled"], "pending")).toEqual(["cancelled", "pending"]);
  });

  it("翻两次回到原样", () => {
    const start: ReturnType<typeof toggleCollapsed> = ["done"];
    expect(toggleCollapsed(toggleCollapsed(start, "doing"), "doing")).toEqual(start);
  });

  it("不改入参（返回新数组）", () => {
    const before: ReturnType<typeof toggleCollapsed> = ["done"];
    toggleCollapsed(before, "pending");
    expect(before).toEqual(["done"]);
  });
});

describe("serializeCollapsed / parseCollapsed 往返", () => {
  it("往返一致", () => {
    const cases: TodoStatus[][] = [[], ["done"], ["cancelled"], ["done", "cancelled"], [...LIST_GROUP_ORDER]];
    for (const value of cases) {
      expect(parseCollapsed(serializeCollapsed(value))).toEqual(value);
    }
  });

  /**
   * ⚠️ 存进去的串必须按固定顺序 —— 否则「同一个状态」会有多种写法，
   * 字符串比对（以及人肉看存储）都没法用。
   */
  it("序列化按固定顺序（乱序输进 ⇒ 规范串）", () => {
    expect(serializeCollapsed(["cancelled", "done"])).toBe('["done","cancelled"]');
  });

  it("序列化丢掉非法项", () => {
    // 故意塞非法值（运行期兜底，类型上不合法）
    const dirty = ["trash", "done"] as unknown as TodoStatus[];
    expect(serializeCollapsed(dirty)).toBe('["done"]');
  });
});

describe("isGroupCollapsed", () => {
  it("在集合里就是收起", () => {
    expect(isGroupCollapsed(["done"], "done")).toBe(true);
    expect(isGroupCollapsed(["done"], "cancelled")).toBe(false);
    expect(isGroupCollapsed([], "done")).toBe(false);
  });
});
