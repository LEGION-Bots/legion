/**
 * 抽屉「列表」字段 → 下拉改所属列表（煊 2026-12-15 派单：
 * 「给待办 的 抽屉 todo列表字段 加个下拉选择 改. 外面的右键菜单可以改」）。
 *
 * ## 锁的是什么
 *
 * 这是「条目右键 ▸ 移动到」**同一个动作的第二个入口**。静默失效的形状：
 *
 * | 写错了 | 看得见吗 |
 * |---|---|
 * | 抽屉自己手写 `patchItem(id, { listId })` | 编译过、也不报错 —— 但值转换 / 撤销 / 提示三样没跟上（右键有、抽屉没有） |
 * | `value` 直接喂 `item.listId` | `null` 进 DOM 变字符串 `"null"` ⇒ 勾永远不中 |
 * | 抽屉自己拼一份候选 | 某天一边有分组标题、另一边没有 |
 * | 写失败吞掉 | 点了没反应、用户反复选 |
 *
 * 全是编译能过、页面不报的 —— 只能读源码锁（同 `move-item.test.ts` / `drawer-shadcn.test.ts`）。
 *
 * ## ⚠️ 必须剥注释
 *
 * 这个文件的注释里**复述了**那些被禁的写法和 `value=""` 之类的文本 ——
 * 不剥的话，把真代码删掉、注释还在，判据照样绿（同 `delete-wire.test.ts` 的原话）。
 */

// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 group-collapse.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const stripComments = (s: string) =>
  s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

const src = stripComments(read("./TodoDrawer.svelte"));
/** 模板区（`<style>` 之前）—— 只看模板里的接线 */
const template = src.split("<style>")[0] ?? "";
const storeSrc = stripComments(read("./store.svelte.ts"));
/** 条目右键菜单（移动到 ▸）2026-12-28 抽去了组件；面板本身不再持有那段 */
const panelSrc = stripComments(read("./TodoItemMenu.svelte"));

// ════════════════════════════════════════════════════════════════
// 1. 外形：shadcn Select（老板拍的 A：下拉，不是「归属」那种内联展开）
// ════════════════════════════════════════════════════════════════

describe("抽屉「列表」下拉 —— 用 shadcn Select（不是手搓 <select>）", () => {
  it("import 了 ui/select,模板里 Root / Trigger / Content 都在", () => {
    expect(src).toContain('import * as Select from "$lib/components/ui/select/index.js";');
    expect(template).toContain("<Select.Root");
    expect(template).toContain("<Select.Trigger");
    expect(template).toContain("<Select.Content>");
  });

  it("触发器有 aria-label（读屏念得出这是个「列表」下拉）", () => {
    expect(template).toContain('aria-label={t().todo.drawer.list}');
  });

  it("这一行不再是只读的 `.d-field.ro`", () => {
    // ⚠️ `.d-field.ro:hover { background: transparent }` —— 只读行不给 hover 高亮，
    //    也不该挂 ro：这一行现在能点，挂 ro 就是「看着不让点」。
    // 锁的写法：ro 那行后面必须不是「列表」的标签（不然又变回只读）
    expect(template).not.toMatch(
      /<div class="d-field ro">\s*<span class="k">\{t\(\)\.todo\.drawer\.list\}<\/span>/,
    );
    expect(template, "列表那一行现在是可编辑态（写失败时才亮 editing）").toContain(
      "class:editing={listError !== null}",
    );
  });
});

// ════════════════════════════════════════════════════════════════
// 2. 值转换：菜单值 ⇄ listId（跟右键菜单同一对互逆函数）
// ════════════════════════════════════════════════════════════════

describe("抽屉「列表」下拉 —— 值转换（写错一边就是「点了没反应」）", () => {
  it("`value` 走 itemMenuValue（item.listId 是 null 时 DOM 会变字符串 \"null\"）", () => {
    expect(template).toContain("value={itemMenuValue(item.listId)}");
  });

  it("选中回调走 listIdFromMenuValue 翻回 null —— 不就地手写 `=== \"\" ? null`", () => {
    expect(template).toContain("onValueChange={(v) => void pickList(v)}");
    expect(src).toContain("await todoStore.moveItemToList(cur, listIdFromMenuValue(v));");
  });

  it("末尾「无列表」是 value=\"\"（跟后端「空串 = 清空」的契约同形）", () => {
    expect(template).toContain('<Select.Item value="">{t().todo.actions.moveToNone}</Select.Item>');
  });
});

// ════════════════════════════════════════════════════════════════
// 3. 单一入口：候选树、写库动作都跟右键「移动到 ▸」共用
// ════════════════════════════════════════════════════════════════

describe("抽屉「列表」下拉 —— 跟右键「移动到 ▸」共用同一份（不许复制第二套）", () => {
  it("候选树就是 buildTree(todoStore.groups, todoStore.lists)", () => {
    expect(src).toContain("buildTree(todoStore.groups, todoStore.lists)");
  });

  it("模板按分组标题列选项，未分组也列（漏了就选不到未分组的列表）", () => {
    expect(template).toContain("{#each tree.groups as entry (entry.group.id)}");
    expect(template).toContain("<Select.GroupHeading>{entry.group.name}</Select.GroupHeading>");
    expect(template).toContain("t().todo.sections.ungrouped");
    expect(template).toContain("{#each tree.ungrouped as l (l.id)}");
  });

  it("写库走 todoStore.moveItemToList —— 抽屉不许自己 patchItem(listId)", () => {
    expect(src).toContain("await todoStore.moveItemToList(cur, listIdFromMenuValue(v));");
    expect(src).not.toMatch(/patchItem\([^)]*listId/);
  });

  it("🔴 两个入口 + store：moveItemToList 全仓只有一份（store 定义，面板与抽屉各调用一次）", () => {
    // ⚠️ 锁**精确条数**：多一份实现 = 有人复制了「移动条目」的逻辑。
    const def = (storeSrc.match(/async function moveItemToList\(/g) ?? []).length;
    expect(def, "store 里应恰好一个 moveItemToList 定义").toBe(1);
    expect(
      (panelSrc.match(/todoStore\.moveItemToList\(/g) ?? []).length,
      "右键菜单（TodoItemMenu，待办页 + 白板共用）应有一处调用",
    ).toBe(1);
    // 面板与白板都不许自己再调一遍（共用那一份就已经够了）
    expect(
      (stripComments(read("./TodoPanel.svelte")).match(/todoStore\.moveItemToList\(/g) ?? []).length,
      "TodoPanel 不再另写一处",
    ).toBe(0);
    expect(
      (src.match(/todoStore\.moveItemToList\(/g) ?? []).length,
      "抽屉应有一处调用",
    ).toBe(1);
  });
});

// ════════════════════════════════════════════════════════════════
// 4. 失败要看得见
// ════════════════════════════════════════════════════════════════

describe("抽屉「列表」下拉 —— 写失败必须看得见（静默失败 = 用户反复选）", () => {
  it("catch 写进 listError，模板里渲染出来", () => {
    expect(src).toContain("listError = e instanceof Error ? e.message : String(e);");
    expect(template).toContain("{#if listError}");
    expect(template).toContain("{listError}");
  });

  it("listError 不跨条目残留（换条目 / 关抽屉都清）", () => {
    const resets = (src.match(/listError = null;/g) ?? []).length;
    // 三处：pickList 成功时 + 关抽屉时 + 换条目时
    expect(resets, "listError 的重置点不够 —— 上一个条目的红字会挂到下一个条目上").toBe(3);
  });
});
