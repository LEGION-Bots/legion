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
const rawStore = readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");
const rawToast = readFileSync(new URL("./toast.svelte.ts", import.meta.url), "utf8");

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
/** ⚠️ 2026-12-15：「移动条目」的干活代码搬去了 `store.moveItemToList`（抽屉也走同一个入口）—— 这几条判据跟着搬 */
const storeSrc = stripComments(rawStore);
const countStore = (re: RegExp) => (storeSrc.match(re) ?? []).length;
/** 提示条（`todoToast`）也是从 TodoPanel 提出来的一份，常量和撤销顺序都在那儿 */
const toastSrc = stripComments(rawToast);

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

  it("RadioGroup 恰好两处：移动到 + 派给（各自一个子菜单）", () => {
    // ⚠️ 这条以前写的是 `toBe(1)`，本意是「菜单内容不许被复制第二份」。
    //    2026-12-07 加了「派给 ▸」（煊派单：右键菜单加入 assign）—— 于是**真有两个**，
    //    但它们是**同一个 `itemMenuContent` 里的两个子菜单**，不是复制出来的两份菜单。
    //
    //    ⇒ 「不许复制」这件事现在靠上面两条锁：snippet 定义数 = 1、render 数 = 2。
    //       数字变成一个不防复制的纯计数器。
    expect(count(/<ContextMenu\.RadioGroup/g)).toBe(2);
  });

  it("列表项两处：组内的 + 未分组的", () => {
    // ⚠️ 少一处 = 「未分组的列表在菜单里选不到」，而那种列表恰恰是用户最容易忘的
    expect(count(/<ContextMenu\.RadioItem value=\{l\.id\} closeOnSelect>/g)).toBe(2);
  });

  it("两个 `value=\"\"`：移动到「无列表」+ 派给「未指派」", () => {
    // ⚠️ 两个都用空串表示「无」—— 这是契约（后端：空串 = 清空），不是巧合。
    //    少一个就会「点了没反应」，多一个就是有人又复制了一份菜单。
    const blanks = count(/<ContextMenu\.RadioItem value="" closeOnSelect>/g);
    expect(blanks, "应该有且只有两处空串选项（无列表 / 未指派）").toBe(2);
    expect(src).toContain("t().todo.actions.moveToNone");
    expect(src, "「派给」子菜单里的「未指派」").toContain("t().todo.actions.assignNone");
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

  it("写入用 itemMenuValue —— 主路径 + 撤销，恰好两处（在 store.moveItemToList）", () => {
    // ⚠️ 2026-12-15：搬去了 `store.svelte.ts` 的 `moveItemToList`——
    //    抽屉的「列表」下拉和右键「移动到 ▸」**共用这一个入口**。
    expect(countStore(/patchItem\(item\.id, \{ listId: itemMenuValue\(/g)).toBe(2);
  });

  it("「派给」的 RadioGroup 值走 assigneeMenuValue（null 进 DOM 会变成字符串 \"null\"）", () => {
    // ⚠️ `item.assignee` 是 `null | string`，而 DOM 属性只要字符串 ——
    //    直接把 null 塞进 value，它会变成字面量 "null"，于是「未指派」那一项永远不中。
    //    这种失效编译过、页面不报错，只有点到才发现勾不对。
    expect(src).toContain("value={assigneeMenuValue(item.assignee)}");
    expect(
      src,
      "选中回调直接喂 assignItem —— 菜单值和 patch 值同形（空串都是「未指派」），不需要转换",
    ).toContain("onValueChange={(v) => void assignItem(item, v)}");
  });

  it("「派给 ▸」子菜单四项接线都在（删一个就红，别只锁 value）", () => {
    // ⚠️ 只锁 `value=` / `onValueChange=` 不够 —— 把 SubTrigger 的文案换成「移动到」，
    //    两颗 `value` 判据照样绿，但菜单里会出现两行「移动到」。
    //    注入 ⑤ 组就是这条路：加个属性（不该红）+ 抽掉 Trigger 文案（必须红）。
    expect(src, "子菜单入口文案").toContain(
      "<ContextMenu.SubTrigger>{t().todo.actions.assignTo}</ContextMenu.SubTrigger>",
    );
    expect(src, "「未指派」那一项").toContain("t().todo.actions.assignNone");
    expect(src, "候选人循环").toMatch(/\{#each assignees as name \(name\)\}/);
    expect(src, "候选值前缀是 `agent:`（跟库里存的同形）").toContain("value={`agent:${name}`}");
  });

  it("候选**共用一份**：抽屉和右键都不许自己调 managers.agents.list()", () => {
    // ⚠️ 这条锁的是「同一逻辑只留一个入口」。两边各写一套不会报错，
    //    只会某天变成「抽屉里选得到小肆、右键里没有」—— 那种漂移没人查得出来。
    const drawer = stripComments(
      readFileSync(new URL("./TodoDrawer.svelte", import.meta.url), "utf8"),
    );
    for (const [who, text] of [
      ["TodoPanel", src],
      ["TodoDrawer", drawer],
    ] as const) {
      expect(text, `${who} 不许自己调 getManagers().agents.list() —— 走 agent-ids 模块`).not.toMatch(
        /getManagers\(\)\.agents\.list\(\)/,
      );
      expect(text, `${who} 的候选必须来自共用的 agentIds.ids`).toMatch(/agentIds\.ids/);
    }
    // 拉取也只该有一个入口
    expect(drawer, "抽屉的 $effect 里只调 agentIds.load()").toContain("void agentIds.load();");
    expect(src, "面板也用同一个 load（幂等，模块级只发一次）").toContain("void agentIds.load();");
  });

  it("撤销存的是动手**之前**的值（顺序反了就是拿过期快照反推）", () => {
    const fromIdx = storeSrc.indexOf("const from = item.listId ?? null");
    const firstPatch = storeSrc.indexOf("patchItem(item.id, { listId: itemMenuValue(listId) }");
    expect(fromIdx, "找不到 `const from = item.listId ?? null`").toBeGreaterThan(-1);
    expect(firstPatch, "找不到主路径的 patchItem").toBeGreaterThan(-1);
    expect(fromIdx).toBeLessThan(firstPatch);
  });

  it("已经在目标列表就不发写请求（否则点当前那项也会刷一次）", () => {
    expect(storeSrc).toContain("if (from === listId)");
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
    // ⚠️ 超时常量 2026-12-15 跟着 toast 状态一起搬去了 `toast.svelte.ts`
    const ms = Number(toastSrc.match(/const TOAST_MS = (\d+)/)?.[1]);
    const undoMs = Number(toastSrc.match(/const TOAST_UNDO_MS = (\d+)/)?.[1]);
    expect(ms).toBeGreaterThan(0);
    expect(undoMs).toBeGreaterThan(ms);
  });

  it("先取出 undo 再清空 toast（顺序反了回调里就没得执行了）", () => {
    const take = src.indexOf("const run = todoToast.current?.undo;");
    expect(take, "找不到取出 undo 的那行").toBeGreaterThan(-1);
    const cleared = src.indexOf("todoToast.dismiss();", take);
    expect(cleared, "取出之后没有清空 toast").toBeGreaterThan(take);
    const run = src.indexOf("await run();", cleared);
    expect(run, "清空之后没有真正执行撤销").toBeGreaterThan(cleared);
  });
});
