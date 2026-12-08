/**
 * 闹钟面板 **接线判据** —— 面板真的从 store 拿数据吗？
 *
 * ## 为什么这个文件存在
 *
 * `store.svelte.ts` 一直是活的：`change-wire.ts:113` 在 `domain:changed{schedule}` 时
 * 调 `scheduleStore.refresh()`。可是面板的 `board` 是：
 *
 * ```ts
 * const board = $derived(boardProp ?? (isTauri ? EMPTY_BOARD : quickBoard(range)));
 * ```
 *
 * 而 `platform/registry.ts` 就一句 `component: SchedulePanel`——**一个 prop 都不传**。
 * ⇒ 真机上 `boardProp` 永远是 `undefined` ⇒ 永远走 `EMPTY_BOARD`。
 *
 * **用户点开闹钟看到的是「数据还没接上」，而 store 在后台空转。**
 *
 * 这件事没有任何闸门会红：`tsc` 绿（类型都对）、55 条 schedule 测试绿（它们要么测纯
 * 函数、要么显式传 `board`）、快通道绿（`npm run dev` 走 mock，有数据）。
 * 只有**在真机上点开看一眼**才发现是空的 —— 而这台机器点不动 WKWebView。
 *
 * ## 判据的形式：为什么是源码文本
 *
 * 本仓既有的做法（`geometry.test.ts` / `agent-names.test.ts` 都这么干）：读组件源码，
 * 断言那几行关键表达式**还在**。理由不是懒，是**没有组件渲染基建**：
 * `svelte/server` 的 `render` 能出一次 HTML，但**做不出「点了后端有没有被调」**，
 * 而这里要钉的恰恰是「数据从哪来」这条接线，不是渲染结果。
 *
 * ⚠️ **它们的边界**：这是**回归守卫**，不是「行为已验证」。它保证不了接线真的跑通
 * （那只有真机 Tauri 能验），只保证「有人把这条线改回假数据/空板时，这里会红」。
 *
 * ## ⭐ 最值钱的是第 3 条（成环）
 *
 * `$effect` 里要是**读**了 `scheduleStore.board`，就成环：
 *
 * ```text
 * effect 读 board ⇒ refresh 改 board ⇒ effect 重跑 ⇒ 再 refresh ⇒ 无限请求
 * ```
 *
 * 它不会红在任何闸门上：类型合法、逻辑「看起来对」、快通道根本没走这条路。
 * 真机上表现是**请求风暴**，而且会随打开面板的时间线性增长。
 */

// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { ScheduleBoard } from "./model";
import type { createScheduleStore } from "./store.svelte";

const panel = () => readFileSync(new URL("./SchedulePanel.svelte", import.meta.url), "utf8");
const store = () => readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

/** 去掉注释，免得注释里提到某个词就把判据骗过去（本仓这种骗法真发生过） */
function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

/**
 * 取出所有 `$effect(() => { ... });` 的函数体（按大括号配平，不靠缩进）。
 *
 * ⚠️ 不能只 `indexOf("$effect")` 再加固定长度切窗口 —— 那样加了注释就错位，
 * 判据会「因为无关的编辑变红」，然后被人删掉。
 */
function effectBodies(src: string): string[] {
  const out: string[] = [];
  const re = /\$effect\s*\(\s*\(\s*\)\s*=>\s*\{/g;
  for (let m = re.exec(src); m; m = re.exec(src)) {
    let i = re.lastIndex;
    let depth = 1;
    for (; i < src.length && depth > 0; i++) {
      if (src[i] === "{") depth++;
      else if (src[i] === "}") depth--;
    }
    out.push(src.slice(re.lastIndex, i - 1));
  }
  return out;
}

describe("store.board 的形状只许有一个来源（model.ts）", () => {
  it("StoreBoard 必须能当 ScheduleBoard 用 —— 内联窄形状会让这一行红", () => {
    type StoreBoard = ReturnType<typeof createScheduleStore>["board"];
    // ⭐ 判据本体。别为了让报错消失改成 any / unknown。
    const guard: ScheduleBoard = null as unknown as StoreBoard;
    expect(guard).toBeNull();
  });
});

describe("store 只存一份 board —— 不存它的派生字段", () => {
  it("没有 `let alarms/days/skipped = $state(...)` 这种二次存储", () => {
    const src = stripComments(store());
    // 存了就各自会漂：本仓已经栽过一次（`days` 内联窄类型丢了 counts / fired）。
    for (const field of ["alarms", "days", "skipped"]) {
      expect(src).not.toMatch(new RegExp(`let\\s+${field}\\s*=\\s*\\$state`));
    }
    // 正面：board 本身是 $state
    expect(src).toMatch(/let\s+board\s*=\s*\$state<ScheduleBoard>/);
  });

  it("refresh 拿一次 IPC 换整份 board —— 不拆成三份，且记下它是哪个 range 的", () => {
    const src = stripComments(store());
    // ① 一次调用拿整份（不是三次各取一个字段）
    expect(src.match(/ipc\.call\(\s*"scheduleBoard"/g) ?? []).toHaveLength(1);
    // ② 成功时**两个都记**：board 本身 + 它是哪次 range 取到的。
    //    只记 board 的话，「刷新失败时这份旧数据能不能画」就无从判断
    //    （见 `model.ts::panelData` 的两个错法）。
    expect(src).toMatch(/boardRange\s*=\s*asked/);
    expect(src).toMatch(/board\s*=\s*next/);
    // ③ 失败分支里**两个都不许动** —— 清了就等于「我的闹钟都没了」
    const caught = src.slice(src.indexOf("catch"));
    expect(caught).not.toMatch(/board(Range)?\s*=\s*(\{\s*alarms|\[\]|null)/);
  });
});

describe("SchedulePanel 真机上的数据来源", () => {
  it("真机分支指向 scheduleStore.board（不是 EMPTY_BOARD、不是 mock）", () => {
    const src = stripComments(panel());
    // 判据钉的是「同一个三元表达式里三件事都还在」：
    // ① 外层给了 board 就用它  ② 真机走 store  ③ 快通道走 mock
    const m = src.match(/const\s+board\s*=\s*\$derived\(([\s\S]*?)\);/);
    expect(m, "找不到 `const board = $derived(...)` —— 接线被改写了").toBeTruthy();
    const expr = m![1]!;
    expect(expr).toContain("boardProp");
    expect(expr).toContain("isTauri");
    expect(expr).toContain("scheduleStore.board");
    expect(expr).toContain("quickBoard(range)");
    // 空板常量已经删了 —— 它一回来就说明真机又退回「还没接」
    expect(expr).not.toContain("EMPTY_BOARD");
  });

  it("快通道不走 store（store 走 IPC，dev 里没有壳）", () => {
    const src = stripComments(panel());
    // 快通道那一侧必须是面板自己调 mock handler —— 不是 store
    expect(src).toContain('import { scheduleMockHandlers } from "./mock"');
    expect(src).toMatch(/isTauri\s*\?\s*scheduleStore\.board\s*:\s*quickBoard\(/);
  });

  it("⭐ 刷新用的 $effect 只**调** setRange —— 任何从 store 取数据的写法都成环", () => {
    const bodies = effectBodies(stripComments(panel()));
    expect(bodies.length, "面板里一个 $effect 都没有？").toBeGreaterThan(0);

    const refreshers = bodies.filter((b) => b.includes("scheduleStore.setRange"));
    expect(refreshers.length, "找不到调 scheduleStore.setRange 的 $effect —— 换范围不会重新取数").toBe(1);

    const body = refreshers[0]!;
    /**
     * ⭐ **白名单，不是黑名单。**
     *
     * 上一版是 `expect(body).not.toContain("scheduleStore.board")` 三条，注释却写着
     * 「任何读 board 的写法都会成环，一个都不许有」—— 那句是**假的**。
     * 字符串黑名单挡字面，不挡语义（t3 在 #1424 review 里逐组注过）：
     *
     * | 写法 | 旧判据 | 真会成环 |
     * |---|---|---|
     * | `scheduleStore.board` | 红 | 是 |
     * | `scheduleStore["board"]` | **绿** | 是 |
     * | `const { board } = scheduleStore` | **绿** | 是 |
     * | `const b = scheduleStore; b.board` | **绿** | 是 |
     *
     * 最后一种是最自然的写法，而且它是同一个洞的三种表面：
     * **只要从 store 取了任何东西，就能再读 board**。
     * 所以反过来判：每一处 `scheduleStore` 后面必须紧跟 `.setRange(`。
     * 解构 / 起别名 / 括号 / 方括号在那一步就全被拦下了，不用穷举。
     */
    const hits = [...body.matchAll(/scheduleStore/g)];
    expect(hits.length, "effect 里根本没提 scheduleStore？").toBeGreaterThan(0);
    for (const h of hits) {
      const after = body.slice(h.index + "scheduleStore".length);
      expect(
        after.startsWith(".setRange("),
        `effect 里以 ${JSON.stringify(after.slice(0, 24))} 的形式用了 scheduleStore。` +
          `只许调 .setRange() —— 从 store 取任何数据都会成环：` +
          `refresh 改 board ⇒ effect 重跑 ⇒ 无限请求（只在真机上发作，快通道撞不到）`,
      ).toBe(true);
    }
    // 正面：外层传了 board 就完全不碰 IPC（40 条视觉测试走这条）
    expect(body).toContain("boardProp");
  });

  it("「没拿到数据」和「就是没有闹钟」是两句不同的话", () => {
    const src = stripComments(panel());
    // 画不画、画什么，全交给纯函数（四象限在 model.test.ts）
    expect(src).toContain("panelData(");
    // 读失败要把原因说出来 —— 默默转圈最坑
    expect(src).toContain("scheduleStore.error");
    // ⚠️ 旧版的两颗布尔已拆：`unwired` 把「第一格还没到」和「切了范围失败」
    //    搞成了同一个分支，后者会白丢手上已经拿到的数据。
    expect(src).not.toContain("const unwired");
  });
});
