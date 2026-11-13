/**
 * 工作台夹具的**结构约束** —— 防止「挂载就产生副作用」。
 *
 * ## 这条守的是什么（2026-11-02 真踩过）
 *
 * `Workbench.mcp.tool` 这个字段不是「随便挑一个工具」，它有明确语义：
 *
 * > **挂载工作台时自动调一次，用来给 View 喂初始数据**
 * > （见 `runtimes.svelte.ts` 的 `feedTool`）
 *
 * 我一开始给秒表填的是 `stopwatch_start` —— 当时心想「反正它返回一个表，
 * 界面就有数据了」。
 *
 * ⇒ 结果：**每挂载一次就凭空多一个秒表**。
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

describe("工作台夹具 —— 挂载时必须用读操作", () => {
  it("WORKBENCHES 里每个 mcp.tool 都不是写操作", () => {
    const offenders: string[] = [];

    for (const wb of WORKBENCHES) {
      if (!wb.mcp) continue;
      const hit = looksLikeWrite(wb.mcp.tool);
      if (hit) {
        offenders.push(
          `${wb.id}: tool="${wb.mcp.tool}" 含写动词 "${hit}" —— ` +
            `挂载时会真的执行一次，可能产生副作用（比如凭空多一个资源）`
        );
      }
    }

    expect(
      offenders,
      `\n挂载工作台会自动调一次 mcp.tool 喂数据，所以它必须是**读**操作。\n\n` +
        `踩过的例子：tool="stopwatch_start" ⇒ 每挂载一次多一个秒表。\n\n` +
        offenders.join("\n")
    ).toEqual([]);
  });

  /**
   * 这条守的是「启发式本身没坏」—— 如果 `looksLikeWrite` 把所有东西都放过了，
   * 上面那条会**永远为真**（假绿灯）。
   *
   * 判据：**验证器本身也要被验证。**
   */
  it("检测器本身有效（负向：写动词能被认出来）", () => {
    expect(looksLikeWrite("stopwatch_start")).toBe("start");
    expect(looksLikeWrite("todo_add")).toBe("add");
    // ⚠️ 2026-11-13：这里原本拿 `legion_theme` 当反例，那个工具已删（#453）。
    //    换成同样「名字里不含写动词」的 `legion_account`（它还在）。
    expect(looksLikeWrite("legion_account")).toBeNull();
    // ⚠️ 整词匹配 —— "restart" 不该被 "start" 误伤（虽然它其实也算写…
    //    但那是另一个判断，这里只保证不误报）
    expect(looksLikeWrite("get-time")).toBeNull();
  });

  /** 秒表用 list，正是为了让「挂载」无副作用 */
  it("秒表的挂载工具是 stopwatch_list（不是 start）", () => {
    const sw = WORKBENCHES.find((w) => w.id === "wb-stopwatch");
    expect(sw, "夹具里没有秒表工作台").toBeTruthy();
    expect(sw?.mcp?.tool).toBe("stopwatch_list");
  });
});
