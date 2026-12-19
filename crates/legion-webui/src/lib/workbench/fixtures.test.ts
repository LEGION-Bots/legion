/**
 * 工作台目录的**结构约束**。
 *
 * ⚠️ 2026-11-23：目录换血了（五条假工作台删掉，只剩内建 `doc-viewer`），
 * 所以原来那个「每个夹具的 `mcp.tool` 都是读操作」的循环**今天一条都不跑**。
 * 空跑的闸门等于没有闸门 —— 下面第一条用例专门盯着这件事（有 MCP app
 * 回来时它会红，提醒把闸门接回来）。
 *
 * ## 这条守的是什么（2026-11-02 真踩过）
 *
 * `Workbench.mcp.tool` 这个字段不是「随便挑一个工具」，它有明确语义：
 *
 * > **挂载工作台时自动调一次，用来给 View 喂初始数据**
 * > （见 `runtimes.svelte.ts` 的 `feedTool`）
 *
 * 我一开始给一个计数台填的是 `counter_start` —— 当时心想「反正它返回一个表，
 * 界面就有数据了」。
 *
 * ⇒ 结果：**每挂载一次就凭空多一个计数器**。
 *
 * ```text
 * 打开工作台      → +1 个表
 * 切到别的 agent  → +1 个表     （每个 agent 各 mount 一次）
 * 切回来          → +1 个表
 * ```
 *
 * 用户看到的是「我什么都没点，怎么越来越多表」。
 *
 * ## 判据
 *
 * **挂载 = 打开看一眼，它不该产生副作用。**
 * 所以这个字段必须是**幂等的读操作**（list / read / get / status），不能是写。
 *
 * ⚠️ 这条约束**没法从类型上表达**（它是个字符串），所以用测试守住。
 */

import { describe, expect, it } from "vitest";
import { WORKBENCHES } from "./fixtures";
import { appNameOf, appSrcOf } from "./model";
import { applyLocaleChoice, getLocaleChoice } from "$lib/i18n/index.svelte";

/**
 * 明显是「写」的工具名前缀 / 词干。
 *
 * ⚠️ 这是启发式，不是完备的语法判断 —— 目的是**挡住最常见的错**，
 * 不是「证明所有工具都安全」。判断依据靠人，测试只做最后一道绊马索。
 */
const WRITE_VERBS = [
  "start",
  "create",
  "add",
  "new",
  "insert",
  "delete",
  "remove",
  "stop",
  "update",
  "write",
  "set",
  "push",
  "post",
  "save",
  "run",
  "exec",
  "send",
  "toggle",
];

/** 这个工具名看起来像写操作吗 */
function looksLikeWrite(tool: string): string | null {
  const parts = tool.toLowerCase().split(/[_\-\s.]+/);
  for (const v of WRITE_VERBS) {
    // 整词匹配（避免 "restart" 撞 "start" 之类的误报）
    if (parts.includes(v)) return v;
  }
  return null;
}

describe("工作台目录 —— 结构约束", () => {
  it("⭐ 每条目录项都必须有 `mount`（不许再放「还没有 server」的占位）", () => {
    const placeholders = WORKBENCHES.filter((w) => !w.mount).map((w) => w.id);
    expect(
      placeholders,
      "\n目录里出现了没有 mount 的条目 —— 那是 2026-11-23 删掉的那种假货：\n" +
        "界面上看得见、点开什么都没有。要让它出现，先让它真有界面。\n",
    ).toEqual([]);
  });

  it("⚠️ `WORKBENCHES` 常量里没有 MCP app（MCP App 已改成从 catalog.ts 发现，不手写）", () => {
    const mcpApps = WORKBENCHES.filter((w) => w.mount?.kind === "mcp").map((w) => w.id);
    expect(
      mcpApps,
      "\n`WORKBENCHES` 只是**内建平台 app** 的常量了（阶段 1 2026-12-19）。\n" +
        "MCP App 由 `catalog.ts` 的 `catalogOf()` 从已安装 server 的 `tools[].uiResource` 发现\n" +
        "（闸门在 `catalog.test.ts`）—— 别再手写回这个常量里。\n",
    ).toEqual([]);
  });

  it("内建 app 不该编一个像 server 的名字", () => {
    for (const w of WORKBENCHES) {
      if (w.mount?.kind !== "builtin") continue;
      // 内建 app 的界面是我们自己的组件，它**不连任何 server**
      expect(appSrcOf(w)).not.toMatch(/server\s*[:：]/i);
    }
  });
});

/**
 * ⭐ #1555：内建 app 的卡片文案走 i18n。
 *
 * 煊真机报的：右栏启动台「文档 / 浏览器」那两张卡片切英文仍是中文。
 * 根因：`name` / `src` 写死在 `fixtures.ts`，而那个文件在 `check:i18n` 的豁免表里
 * （豁免的初衷是「夹具假数据」，但这份目录已经是**真 UI 数据源**了）。
 *
 * ⇒ 修法：目录里内建条目只填 `nameKey` / `srcKey`，文案搬进 `dock.catalog`；
 *    渲染走 `appNameOf` / `appSrcOf`。外部 MCP app 的名字由 server 给、译不了 ⇒ 原样用 `name`。
 */
describe("内建 app 的卡片文案走 i18n（#1555）", () => {
  it("内建 app 只填 nameKey / srcKey，不写字面 name / src（中文只留 zh.ts 一份）", () => {
    for (const w of WORKBENCHES) {
      if (w.mount?.kind !== "builtin") continue;
      expect(w.name, `${w.id}: 内建 app 不该同时写 name（字面文案只能有一份）`).toBeUndefined();
      expect(w.src, `${w.id}: 内建 app 不该同时写 src`).toBeUndefined();
      expect(w.nameKey, `${w.id}: 缺 nameKey`).toBeTruthy();
      expect(w.srcKey, `${w.id}: 缺 srcKey`).toBeTruthy();
    }
  });

  it("切语言 ⇒ 启动台卡片的名字 / 描述跟着变（报的就是「切英文仍是中文」）", () => {
    const doc = WORKBENCHES.find((w) => w.id === "doc-viewer")!;
    const prev = getLocaleChoice();
    try {
      applyLocaleChoice("zh");
      expect(appNameOf(doc)).toBe("交付");
      expect(appSrcOf(doc)).toBe("内置 · Agent 交付产物查看");

      applyLocaleChoice("en");
      expect(appNameOf(doc)).toBe("Delivery");
      expect(appSrcOf(doc)).toBe("Built-in · Agent deliverables viewer");
    } finally {
      // 还原全局语言 —— 别把同进程里别的测试带偏
      applyLocaleChoice(prev);
    }
  });

  it("外部 MCP app（没有 key）原样用 name / src —— 译不了不等于丢", () => {
    const ext = { id: "ext", name: "Third-party app", src: "MCP · demo" };
    expect(appNameOf(ext)).toBe("Third-party app");
    expect(appSrcOf(ext)).toBe("MCP · demo");
  });
});

/**
 * ## 这条守的是什么（2026-11-02 真踩过）
 *
 * `mount.tool`（MCP 型）这个字段不是「随便挑一个工具」，它有明确语义：
 *
 * > **挂载工作台时自动调一次，用来给 View 喂初始数据**
 * > （见 `runtimes.svelte.ts` 的 `feedTool`）
 *
 * 我一开始给一个计数台填的是 `counter_start` —— 当时心想「反正它返回一个表，
 * 界面就有数据了」。
 *
 * ⇒ 结果：**每挂载一次就凭空多一个计数器**（打开 +1、切 agent +1、切回来 +1）。
 * 用户看到的是「我什么都没点，怎么越来越多表」。
 *
 * **判据：挂载 = 打开看一眼，它不该产生副作用。**
 *
 * ⚠️ 2026-12-19（阶段 1）：MCP App 改成从已安装 server 的 `tools[].uiResource`
 * **发现**（`catalog.ts`），`WORKBENCHES` 只剩内建平台 app ⇒ 这个循环只对那两条跑，
 * 对发现的 MCP App 不适用（工具是 server 声明的 UI 入口，不是我们挑的）。
 * 下面还有一条专门钉住「`WORKBENCHES` 里不许再出现 mcp 条目」。
 */
describe("工作台目录 —— 挂载不许有副作用", () => {
  it("每个 mcp 型 app 的挂载工具都不是写操作", () => {
    const offenders: string[] = [];

    for (const wb of WORKBENCHES) {
      if (wb.mount?.kind !== "mcp") continue;
      const hit = looksLikeWrite(wb.mount.tool);
      if (hit) {
        offenders.push(
          `${wb.id}: tool="${wb.mount.tool}" 含写动词 "${hit}" —— ` +
            `挂载时会真的执行一次，可能产生副作用（比如凭空多一个资源）`,
        );
      }
    }

    expect(
      offenders,
      `\n挂载工作台会自动调一次 mount.tool 喂数据，所以它必须是**读**操作。\n\n` +
        `踩过的例子：tool="counter_start" ⇒ 每挂载一次多一个计数器。\n\n` +
        offenders.join("\n"),
    ).toEqual([]);
  });

  /**
   * 这条守的是「启发式本身没坏」—— 如果 `looksLikeWrite` 把所有东西都放过了，
   * 上面那条会**永远为真**（假绿灯）。
   *
   * 判据：**验证器本身也要被验证。**
   */
  it("检测器本身有效（负向：写动词能被认出来）", () => {
    expect(looksLikeWrite("counter_start")).toBe("start");
    expect(looksLikeWrite("todo_add")).toBe("add");
    // ⚠️ 2026-11-13：这里原本拿 `legion_theme` 当反例，那个工具已删（#453）。
    //    换成同样「名字里不含写动词」的 `legion_account`（它还在）。
    expect(looksLikeWrite("legion_account")).toBeNull();
    // 整词匹配 —— "restart" 不该被 "start" 误伤
    expect(looksLikeWrite("get-time")).toBeNull();
  });
});
