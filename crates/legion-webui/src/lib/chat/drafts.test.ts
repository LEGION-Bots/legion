import { describe, expect, it } from "vitest";
import { createDraftStore, switchDraft } from "./drafts";

/**
 * #348 —— 输入框草稿按 agent 隔离。
 *
 * 挡的是四类语义错误（都会悄悄发生、界面上看着还挺正常）：
 * - 切走没存 ⇒ 切回来字没了
 * - 切回来没取 ⇒ 草稿丢失
 * - 先取后存 ⇒ 旧草稿被新内容覆盖（**数据丢失**）
 * - 发送后没清 ⇒ 切回来已发的内容「复活」
 */

describe("createDraftStore", () => {
  it("存了能取回来", () => {
    const d = createDraftStore();
    d.save("a", "给 A 的草稿");
    expect(d.take("a")).toBe("给 A 的草稿");
  });

  it("两个 agent 互不干扰", () => {
    const d = createDraftStore();
    d.save("a", "A 的");
    d.save("b", "B 的");
    expect(d.take("a")).toBe("A 的");
    expect(d.take("b")).toBe("B 的");
  });

  it("⭐ 取出即删 —— 不能留第二份事实源", () => {
    const d = createDraftStore();
    d.save("a", "x");
    expect(d.take("a")).toBe("x");
    expect(d.take("a")).toBe(""); // 第二次没了
    expect(d.size()).toBe(0);
  });

  it("⚠️ 空串要删键，不是记一条空草稿（否则无限长）", () => {
    const d = createDraftStore();
    d.save("a", "有内容");
    d.save("a", ""); // 用户清空了输入框
    expect(d.size()).toBe(0);
    expect(d.take("a")).toBe("");
  });

  it("纯空白也算空（不占坑）", () => {
    const d = createDraftStore();
    d.save("a", "   \n  ");
    expect(d.size()).toBe(0);
  });

  it("空 agentId 不存（防脏数据）", () => {
    const d = createDraftStore();
    d.save("", "内容");
    expect(d.size()).toBe(0);
  });

  it("drop 掉之后取不到（发送后用）", () => {
    const d = createDraftStore();
    d.save("a", "已发送的内容");
    d.drop("a");
    expect(d.take("a")).toBe("");
  });

  it("同一 agent 再存会覆盖（不是追加）", () => {
    const d = createDraftStore();
    d.save("a", "第一版");
    d.save("a", "第二版");
    expect(d.take("a")).toBe("第二版");
  });
});

describe("switchDraft（切 agent 的两个动作）", () => {
  it("A → B：A 的存起来，B 的取出来", () => {
    const d = createDraftStore();
    d.save("b", "B 以前写的");

    // 现在是 A，输入框里有「A 正在写的」，切到 B
    const got = switchDraft(d, "a", "b", "A 正在写的");

    expect(got).toBe("B 以前写的"); // 切过去看到 B 的
    expect(d.take("a")).toBe("A 正在写的"); // A 的被存住了
  });

  it("⭐ 切回 A 草稿还在（B 方案的全部意义）", () => {
    const d = createDraftStore();
    switchDraft(d, "a", "b", "打了一半"); // 切到 b
    const back = switchDraft(d, "b", "a", ""); // b 是空的，切回 a
    expect(back).toBe("打了一半");
  });

  it("B 没有草稿 ⇒ 切过去是空的（不带着 A 的走）", () => {
    const d = createDraftStore();
    const got = switchDraft(d, "a", "b", "A 的字");
    expect(got).toBe("");
  });

  it("⭐⭐ 顺序：先存后取 —— 反过来会丢旧草稿", () => {
    // 这条是**回归防线**：如果实现写成「先 take(to) 再 save(from, ...)」，
    // 且 save 用的是「取完之后输入框的内容」，就会把旧草稿盖掉。
    const d = createDraftStore();
    d.save("b", "B 的旧草稿");
    const got = switchDraft(d, "a", "b", "A 的字");
    expect(got).toBe("B 的旧草稿");
    expect(d.take("a")).toBe("A 的字"); // A 的没丢
  });

  it("⚠️ from === to ⇒ 原样返回，不动存储（effect 会重跑）", () => {
    const d = createDraftStore();
    d.save("a", "存档里的");
    const got = switchDraft(d, "a", "a", "输入框里的");
    expect(got).toBe("输入框里的"); // 不能被存档覆盖
    expect(d.take("a")).toBe("存档里的"); // 存档也没被动过
  });

  it("⚠️ 首次挂载（from=undefined）不 save —— 不写空草稿", () => {
    const d = createDraftStore();
    const got = switchDraft(d, undefined, "a", "挂载时的初始内容");
    expect(got).toBe(""); // 没有存档 ⇒ 空
    expect(d.size()).toBe(0); // 什么都没存进去
  });

  it("来回切多次，两边都保留各自的", () => {
    const d = createDraftStore();
    // a 打字 "A1"，切到 b
    switchDraft(d, "a", "b", "A1");
    // b 打字 "B1"，切回 a
    let t = switchDraft(d, "b", "a", "B1");
    expect(t).toBe("A1");
    // a 改成 "A2"，再切到 b
    t = switchDraft(d, "a", "b", "A2");
    expect(t).toBe("B1");
    // 再切回 a
    t = switchDraft(d, "b", "a", "B1");
    expect(t).toBe("A2");
  });
});
