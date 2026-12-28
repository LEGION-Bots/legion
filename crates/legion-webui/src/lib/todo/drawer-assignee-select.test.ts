/**
 * 抽屉「归属」字段 → shadcn Select 下拉（煊 2026-12-28 派单：
 * 「待办的归属指派 这个形态很难找人，希望能够改成跟待办主页右键指派菜单一样的形态」）。
 *
 * ## 锁的是什么
 *
 * 归属是**条目右键「派给 ▸」的第二个入口**（跟 `drawer-list-select.test.ts` 的「列表」同型）。
 * 原来抽屉是 17 个内联 Button 胶囊 `flex-wrap` 铺成 4 行，难找人。现在改成跟「列表」
 * 同一副 shadcn `Select`：竖排列表、当前项带勾，跟右键子菜单同形。
 *
 * 静默失效的形状：
 *
 * | 写错了 | 看得见吗 |
 * |---|---|
 * | `value` 直接喂 `item.assignee` | `null` 进 DOM 变字符串 `"null"` ⇒ 勾永远不中 |
 * | 自己拼一份候选 | 某天一边能选到的人、另一边没有 |
 * | 空串不落到 `""` | 「未指派」那一项选不动 / 选了没反应 |
 * | 旧的内联胶囊还在 | 形态没改过来（用户原话就是「这个形态很难找人」） |
 *
 * ## ⚠️ 必须剥注释
 *
 * 注释里复述了被禁的写法和 `value=""` 之类文本 —— 不剥的话，把真代码删掉、
 * 注释还在，判据照样绿（同 `delete-wire.test.ts` 的原话）。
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
const panelSrc = stripComments(read("./TodoPanel.svelte"));
/** 条目右键菜单的「派给 ▸」2026-12-28 抽去了组件（待办页 + 部门白板右栏共用） */
const menuSrc = stripComments(read("./TodoItemMenu.svelte"));

// ════════════════════════════════════════════════════════════════
// 1. 外形：shadcn Select（跟「列表」那一行同一副）
// ════════════════════════════════════════════════════════════════

describe("抽屉「归属」下拉 —— 用 shadcn Select（跟「列表」同一副）", () => {
  it("import 了 ui/select", () => {
    expect(src).toContain('import * as Select from "$lib/components/ui/select/index.js";');
  });

  it("归属那一行是 Select.Root + 带 aria-label 的 Trigger", () => {
    expect(template).toContain(
      '<Select.Trigger class={fieldSelect} aria-label={t().todo.drawer.assignee}>',
    );
  });

  it("旧的「点一下原地展开胶囊」形态已删干净", () => {
    // 剥完注释还找得到 = 真代码还在
    expect(template, "`.e-menu` 内联胶囊容器还在").not.toContain('class="e-menu"');
    expect(src, "`optBtn` / `optOn` 常量还在").not.toMatch(/\bconst opt(?:Btn|On)\b/);
    expect(template, "还在用 editing === \"assignee\" 那套内联展开").not.toContain(
      'editing === "assignee"',
    );
    expect(template, "还在用胶囊 onclick 调 setAssignee").not.toContain(
      'onclick={() => void setAssignee(',
    );
  });
});

// ════════════════════════════════════════════════════════════════
// 2. 值转换：菜单值 ⇄ assignee（跟右键菜单同一对）
// ════════════════════════════════════════════════════════════════

describe("抽屉「归属」下拉 —— 值转换（写错一边就是「点了没反应」）", () => {
  it("`value` 走 assigneeMenuValue（assignee 是 null 时 DOM 会变字符串 \"null\"）", () => {
    expect(src).toContain("    assigneeMenuValue,\n");
    expect(template).toContain("value={assigneeMenuValue(item.assignee)}");
  });

  it("选中回调直接把菜单值交给 setAssignee（空串 = 未指派，两边同形）", () => {
    expect(template).toContain("onValueChange={(v) => void setAssignee(v)}");
    expect(src).toContain("await todoStore.patchItem(cur.id, { assignee: v });");
  });

  it("「未指派」是 value=\"\"（patch 收到空串 = 清空）", () => {
    expect(template).toContain(
      '<Select.Item value="">{t().todo.drawer.assigneeNone}</Select.Item>',
    );
  });

  it("「@我」是 value=\"user\"，agent 是 value=agent:<id>", () => {
    expect(template).toContain('<Select.Item value="user">{`@${myName}`}</Select.Item>');
    expect(template).toContain(
      "<Select.Item value={`agent:${name}`}>{`@${labelOf(name)}`}</Select.Item>",
    );
  });

  it("已经是这个人 ⇒ 不白写一次（同右键 assignItem）", () => {
    expect(src).toContain('if ((cur.assignee ?? "") === v) return;');
  });
});

// ════════════════════════════════════════════════════════════════
// 3. 单一来源：候选跟右键「派给 ▸」共用一份
// ════════════════════════════════════════════════════════════════

describe("抽屉「归属」下拉 —— 跟右键「派给 ▸」共用同一份候选", () => {
  it("候选就是 assigneeCandidates(items, agentIds.ids)", () => {
    expect(src).toContain("assigneeCandidates(todoStore.items, agentIds.ids)");
  });

  it("模板按 candidates 列 Select.Item（漏了就选不到人）", () => {
    expect(template).toContain("{#each candidates as name (name)}");
  });

  it("右键「派给 ▸」也还在（在 TodoItemMenu 组件里）、并且走同一个 assigneeCandidates", () => {
    expect(menuSrc).toContain("assigneeCandidates(todoStore.items, agentIds.ids)");
    expect(menuSrc).toContain("assigneeMenuValue(item.assignee)");
    // 不许两处各写一份候选：面板本身不再有 assigneeCandidates
    expect(panelSrc).not.toContain("assigneeCandidates(");
  });

  it("拉不到 agent 列表时要看得见（不是静默只剩两项）", () => {
    expect(template).toContain("{#if agentLoadFailed}");
    expect(template).toContain("{t().todo.drawer.assigneeLoadFailed}");
  });
});
