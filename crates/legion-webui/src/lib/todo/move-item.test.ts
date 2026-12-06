/**
 * 条目「移动到别的列表」—— 结构判据 + 值转换判据。
 *
 * ## 为什么读源码而不是渲染
 *
 * 这里锁的东西有一半是**肉眼看不出来的**：
 * - 「菜单内容只有一份」这是设计约束（两处容器共用），渲染多少次都看不出来；
 * - 「空串 ⇄ null 的转换」写错一边照样能跑，只是**点了没反应**或勾永远不中。
 *
 * 实测过的失败形状（同一个教训今天已经吃过三次）：静默失效没有报错、没有红字、
 * 编译通过、其它测试全绿。只有判据自己去读那两个字符才拦得住。
 *
 * ## ⚠️ 必须剥注释
 *
 * 这个文件的源码注释里写着大量 `listId ?? ""` / `v === "" ? null : v` 这类
 * **说明性文字**。不剥的话，把真代码删掉、注释还在 ⇒ 判据照样绿
 * （`delete-wire.test.ts` 的原话：「不剥会自己给自己造绿」）。
 *
 * ⚠️ Svelte 的模板注释 `{/* … *\/}` 也要剥 —— `delete-wire` / `me-label`
 * 那两份 `stripComments` 就漏了这一条，处理不了 `.svelte` 文件里的模板注释。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 group-collapse.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { itemMenuValue, listIdFromMenuValue } from "./model";

const rawPanel = readFileSync(new URL("./TodoPanel.svelte", import.meta.url), "utf8");

const stripComments = (s: string) =>
  s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const src = stripComments(rawPanel);
const count = (re: RegExp) => (src.match(re) ?? []).length;

// ════════════════════════════════════════════════════════════════
// 1. 菜单内容只有一份（列表行 / 看板卡片共用）
// ════════════════════════════════════════════════════════════════

describe("菜单内容只有一份（跟 todoRowBody 同一个道理）", () => {
  it("snippet 定义恰好一处", () => {
    expect(count(/\{#snippet itemMenuContent\(item: TodoItem\)\}/g)).toBe(1);
  });

  it("恰好两处渲染（列表行 + 看板卡片）", () => {
    expect(count(/\{@render itemMenuContent\(item\)\}/g)).toBe(2);
  });

  it("菜单体只有一份 —— 谁复制出第二份就变 5", () => {
    // 原有 3 处：组行 / 组内列表 / 未分组列表。新增的这份 = 4。
    // ⚠️ 这里锁**精确条数**而不是 `>= 4`：`>=` 在「复制一份各写各的」时照样绿，
    //    而那正是这条判据要防的事。
    expect(count(/<ContextMenu\.Content>/g)).toBe(4);
  });

  it("RadioGroup 只有一处（复制了就有两份）", () => {
    expect(count(/<ContextMenu\.RadioGroup/g)).toBe(1);
  });

  it("列表项两处：组内的 + 未分组的", () => {
    // ⚠️ 少一处 = 「未分组的列表在菜单里选不到」，而那种列表恰恰是用户最容易忘的
    expect(count(/<ContextMenu\.RadioItem value=\{l\.id\} closeOnSelect>/g)).toBe(2);
  });

  it("「无列表」那一项在（value 必须是空串）", () => {
    expect(count(/<ContextMenu\.RadioItem value="" closeOnSelect>/g)).toBe(1);
    expect(src).toContain("t().todo.actions.moveToNone");
  });
});

// ════════════════════════════════════════════════════════════════
// 2. 包装：Trigger 不产生盒子、render 紧跟在它后面
// ════════════════════════════════════════════════════════════════

describe("包装正确（不然不报错，只是行会变形 / 菜单挂错地方）", () => {
  it("5 个 Root 全部配 class=\"contents\" 的 Trigger", () => {
    // 原有 3 个（左树）+ 新增 2 个（列表行 / 看板卡片）
    expect(count(/<ContextMenu\.Root>/g)).toBe(5);
    expect(count(/<ContextMenu\.Trigger class="contents">/g)).toBe(5);
  });

  it("每次 render 都紧跟在 Trigger 收尾之后（放在 Root 外面等于菜单没挂上）", () => {
    expect(count(/<\/ContextMenu\.Trigger>\s*\{@render itemMenuContent\(item\)\}/g)).toBe(2);
  });
});

// ════════════════════════════════════════════════════════════════
// 3. 空串 ⇄ null：菜单值和数据库值的互逆转换
// ════════════════════════════════════════════════════════════════

describe("空串 ⇄ null 转换（写了一边就会「点了没反应」）", () => {
  it("null → 菜单值 \"\"", () => {
    expect(itemMenuValue(null)).toBe("");
  });

  it("菜单值 \"\" → null", () => {
    expect(listIdFromMenuValue("")).toBe(null);
  });

  it("非空值原样通过（不会被当成空）", () => {
    expect(listIdFromMenuValue("l1")).toBe("l1");
    expect(itemMenuValue("l1")).toBe("l1");
  });

  it("往返一致 —— 只改一边就红", () => {
    for (const v of ["", "l1", "l2a1b3c4d5", "work-design"]) {
      expect(itemMenuValue(listIdFromMenuValue(v))).toBe(v);
    }
  });
});

// ════════════════════════════════════════════════════════════════
// 4. 接线
// ════════════════════════════════════════════════════════════════

describe("接线（读源码锁关键调用）", () => {
  it("RadioGroup 的 value 取自这一条的 listId", () => {
    expect(src).toContain("value={itemMenuValue(item.listId)}");
  });

  it("选中回调走 listIdFromMenuValue（不就地手写 `=== \"\" ? null`）", () => {
    expect(src).toContain(
      "onValueChange={(v) => void moveItemTo(item, listIdFromMenuValue(v))}",
    );
  });

  it("写入用 itemMenuValue —— 主路径 + 撤销，恰好两处", () => {
    expect(count(/patchItem\(item\.id, \{ listId: itemMenuValue\(/g)).toBe(2);
  });

  it("撤销存的是动手**之前**的值（顺序反了就是拿过期快照反推）", () => {
    const fromIdx = src.indexOf("const from = item.listId ?? null");
    const firstPatch = src.indexOf("patchItem(item.id, { listId: itemMenuValue(listId) }");
    expect(fromIdx, "找不到 `const from = item.listId ?? null`").toBeGreaterThan(-1);
    expect(firstPatch, "找不到主路径的 patchItem").toBeGreaterThan(-1);
    expect(fromIdx).toBeLessThan(firstPatch);
  });

  it("已经在目标列表就不发写请求（否则点当前那项也会刷一次）", () => {
    expect(src).toContain("if (from === listId)");
  });

  it("写失败要看得见（静默失败 = 用户会反复点）", () => {
    // 主路径 + 撤销路径各一个 catch → writeError
    expect(count(/writeError = e instanceof Error \? e\.message : String\(e\);/g)).toBeGreaterThanOrEqual(2);
  });
});

// ════════════════════════════════════════════════════════════════
// 5. 撤销 toast
// ════════════════════════════════════════════════════════════════

describe("撤销 toast", () => {
  it("纯提示不挡交互，带撤销时必须能点", () => {
    // ⚠️ 这两条是一对：只把 none 改成 auto 会让拖拽提示变成一堵墙；
    //    只留 none 则撤销按钮点不到 —— 两种都是静默的
    expect(src).toMatch(/\.drag-toast \{[^}]*pointer-events: none/);
    expect(src).toMatch(/\.drag-toast\.has-undo \{[^}]*pointer-events: auto/);
  });

  it("带撤销的留得更久（2.2s 不够读完 + 移鼠标 + 点）", () => {
    const ms = Number(src.match(/const TOAST_MS = (\d+)/)?.[1]);
    const undoMs = Number(src.match(/const TOAST_UNDO_MS = (\d+)/)?.[1]);
    expect(ms).toBeGreaterThan(0);
    expect(undoMs).toBeGreaterThan(ms);
  });

  it("先取出 undo 再清空 toast（顺序反了回调里就没得执行了）", () => {
    const take = src.indexOf("const run = dragToast?.undo;");
    expect(take, "找不到取出 undo 的那行").toBeGreaterThan(-1);
    const cleared = src.indexOf("dragToast = null;", take);
    expect(cleared, "取出之后没有清空 toast").toBeGreaterThan(take);
    const run = src.indexOf("void run?.();", cleared);
    expect(run, "清空之后没有真正执行撤销").toBeGreaterThan(cleared);
  });
});
