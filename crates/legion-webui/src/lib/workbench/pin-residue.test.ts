/**
 * ⭐ **工作台 pin 的残留层清掉之后，不许回来**（issue #844，2026-11-22）
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：这个文件测的是什么，以及它**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * pin 的**界面**在 PR #843 就摘干净了（煊 2026-11-22 拍：pin 的界面摘掉）。
 * 从那一刻起整条链就成了零入口死代码：
 *
 * ```
 * 图钉按钮        ❌ #843 摘了
 *   ↓
 * workbench/pin   ⚠️ 类型在、handler 在，**零 emit 站点**
 *   ↓
 * togglePin / togglePinById / isPinned
 *   ↓
 * Tab.pinned → orderTabs（真在链上，但 pinned 恒 false ⇒ 排序永不触发）
 *   ↓
 * tabsOfAgent().pinned → Agent.pinnedTabs → ManagersPanel 那一列
 * ```
 *
 * 本文件钉的是「源码里**不再有**这些东西」——**不是**「删对了、行为没变」。
 * 后者靠 `model.test.ts` / `store.test.ts` / `bus.test.ts` 那批真值测试，
 * 以及删之前跑的那一遍全绿。
 *
 * # 为什么需要它（否则这次清理会自己长回来）
 *
 * 这条清理删掉的全是「`not.toContain` / `toBeUndefined`」型的断言 —— **天生恒真**：
 * 你把代码加回去，原本那批测试**一条都不会红**（它们只是没看着那里）。
 * 所以每删一层，都在这里补一条「源码里不许再出现」的断言：谁加回去，这里红。
 *
 * ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）——
 *    同样的取舍和写法见 `src/lib/components/avatar-mount-deps.test.ts`
 *    与 `src/lib/components/chat-dock-toggle.test.ts` 的文件头。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/**
 * 剥掉注释，只留真代码。
 *
 * ⚠️ **必须剥**：这次清理的每一步都在注释里留下了「这里删了什么、为什么」的记录，
 * 而记录里当然会复述被删的名字（`pinnedBadges`、`badgesOf`、`workbench/pin`…）。
 * 不剥的话断言会命中注释 ⇒ **自己骗自己**（这个坑见 `chat-dock-toggle.test.ts`）。
 *
 * 代价：剥掉注释之后，`// @ts-expect-error` 这类也是注释 —— 这里不需要。
 */
function stripComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const MODEL = stripComments(read("./model.ts"));
const STORE = stripComments(read("./store.svelte.ts"));

// ─────────────────────────────────────────────────────────────
// 第 1 步：`pinnedBadges` / `badgesOf`（零消费者）
// ─────────────────────────────────────────────────────────────

describe("第 1 步 · 会话行招牌那两个函数（零消费者，已删）", () => {
  it("`model.ts` 不再导出 `pinnedBadges`", () => {
    expect(MODEL).not.toContain("pinnedBadges");
  });

  it("`store.svelte.ts` 不再有 `badgesOf`", () => {
    expect(STORE).not.toContain("badgesOf");
  });
});
