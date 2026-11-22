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
const EVENTS = stripComments(read("../events/events.ts"));
const WIRE = stripComments(read("../events/wire.ts"));
const TELEMETRY = stripComments(read("../telemetry/map.ts"));
const ZH = stripComments(read("../i18n/messages/zh.ts"));
const EN = stripComments(read("../i18n/messages/en.ts"));
const CONTRACT = stripComments(read("../ipc/contract.ts"));
const MANAGER_TYPES = stripComments(read("../managers/types.ts"));
const MANAGER_AGENTS = stripComments(read("../managers/agents.ts"));
const MGR_PANEL = stripComments(read("../components/ManagersPanel.svelte"));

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

// ─────────────────────────────────────────────────────────────
// 第 2 步：事件 + 遥测 + 播报（断了上游）
// ─────────────────────────────────────────────────────────────

describe("第 2 步 · `workbench/pin` 事件链（零 emit 站点，已删）", () => {
  it("`events.ts` 里没有 `workbench/pin` 事件类型", () => {
    expect(EVENTS).not.toContain('"workbench/pin"');
  });

  it("`wire.ts` 里没有 pin 的 handler，也没有它依赖的 `togglePin` / `isPinned`", () => {
    expect(WIRE).not.toContain('"workbench/pin"');
    expect(WIRE).not.toContain("togglePin");
    expect(WIRE).not.toContain("isPinned");
    // 正对照：这两个必须还在 —— 否则上面三条可能是「文件读错了」造成的假绿
    expect(WIRE).toContain("togglePane");
  });

  it("`telemetry/map.ts` 不再上报 `workbench_pinned`", () => {
    expect(TELEMETRY).not.toContain("workbench_pinned");
    // 正对照：同文件里的别的上报还在
    expect(TELEMETRY).toContain("workbench_closed");
  });

  it("中英两边都没有 `unpinned` 播报了", () => {
    expect(ZH).not.toContain("unpinned");
    expect(EN).not.toContain("unpinned");
  });
});

// ─────────────────────────────────────────────────────────────
// 第 3 步：store 的三个动作（断了中转）
// ─────────────────────────────────────────────────────────────

describe("第 3 步 · store 里的 pin 动作（零调用点，已删）", () => {
  it("`store.svelte.ts` 不再有 `togglePin` / `togglePinById` / `isPinned`", () => {
    expect(STORE).not.toContain("togglePin");
    expect(STORE).not.toContain("isPinned");
    // 正对照：同一个 store 里其它动作还在（否则上面两条可能是读错了文件）
    expect(STORE).toContain("togglePane");
    expect(STORE).toContain("closeTabById");
  });
});

// ─────────────────────────────────────────────────────────────
// 第 4 步：类型 + 契约（Tab.pinned / Agent.pinnedTabs / orderTabs）
// ─────────────────────────────────────────────────────────────

describe("第 4 步 · 类型与契约层（pin 的最后一层）", () => {
  it("`model.ts` 里没有 `pinned` / `orderTabs` / `togglePinOf`", () => {
    expect(MODEL).not.toContain("pinned");
    expect(MODEL).not.toContain("orderTabs");
    expect(MODEL).not.toContain("togglePinOf");
    // 正对照：不相关的导出还在
    expect(MODEL).toContain("deriveView");
    expect(MODEL).toContain("closeTabById");
  });

  it("`Agent` 契约里没有 `pinnedTabs`", () => {
    expect(CONTRACT).not.toContain("pinnedTabs");
    // 正对照：相邻的 `openTabs` 必须还在（否则可能是读错了文件/剥过头）
    expect(CONTRACT).toContain("openTabs");
  });

  it("managers 侧没有 `pinnedTabs`", () => {
    expect(MANAGER_TYPES).not.toContain("pinnedTabs");
    expect(MANAGER_AGENTS).not.toContain("pinnedTabs");
    expect(MANAGER_AGENTS).toContain("openTabs");
  });

  it("`ManagersPanel` 那一列不再读 `pinnedTabs`", () => {
    expect(MGR_PANEL).not.toContain("pinnedTabs");
    expect(MGR_PANEL).toContain("openTabs");
  });

  it("`store.svelte.ts` 里一个 `pinned` 都不剩", () => {
    expect(STORE).not.toContain("pinned");
  });
});

// ─────────────────────────────────────────────────────────────
// 第 5 步：i18n 死 key（单独一个 commit，审的人分开看）
// ─────────────────────────────────────────────────────────────

describe("第 5 步 · i18n 死 key（零消费者）", () => {
  it("中英两边都没有 `pinnedWorkbench`", () => {
    expect(ZH).not.toContain("pinnedWorkbench");
    expect(EN).not.toContain("pinnedWorkbench");
  });

  it("中英两边都没有 `workbench` 命名空间段（自 2026-11-11 起零消费者）", () => {
    expect(ZH).not.toContain("  workbench: {");
    expect(EN).not.toContain("  workbench: {");
    // 正对照：相邻的 `dock` 段必须还在（那是现在真在用的）
    expect(ZH).toContain("  dock: {");
    expect(EN).toContain("  dock: {");
    // 正对照：`workbenchEvent` **不是** `workbench`，它还在用（opened/closed/…）
    expect(ZH).toContain("  workbenchEvent: {");
    expect(EN).toContain("  workbenchEvent: {");
  });
});
