/**
 * ⭐ **`browser:closed` 那一跳的判据**（煊 2026-12-14「A 才对称」）。
 *
 * # 这条守什么
 *
 * agent 用 `legion_browser_ex({action:"close"})` 真把浏览器退掉之后，界面必须把它的
 * 投屏 tab 销掉。不销的后果不是「少收个 tab」，而是**界面在骗人**：
 * 帧源断流走的是正常 multipart EOF（`cast.rs` 的 `fill_eof`），`<img>` 不报错，
 * 右栏就冻在最后一帧上 —— 用户看不出浏览器已经没了。
 *
 * # 三个失败模式，全是静默的
 *
 * | 失败模式 | 后果 | 这里怎么钉 |
 * |---|---|---|
 * | 事件名两头拼错 | 后端 emit 了、前端永远收不到 | 钉字面量（Rust 侧也有对称的一条） |
 * | 缺 `agentId` 时猜一个 | 销掉**别人**会话的 tab | `ignored-no-owner` |
 * | 顺手回叫 `castCloseTab` | 晚到的那条按 profile 反查，退掉 agent 刚重建的新实例 | 扫源码：不许出现 |
 *
 * # ⚠️ 为什么 store 那一侧只扫源码
 *
 * `closeBrowserCastTab` 写在 workbench store 里，而 store 构造时会异步 `loadAgents()`
 * 重置 `activeAgentId` —— 驱动它做行为断言会竞态（`cast-close-tab.test.ts` 判过同一件事）。
 * 这里要钉的两条不变量本来就是「代码写对没有」：**必须直接写那个 agent 的 tab 槽**
 * （`commitTabs` 只认当前会话）、**绝不发退实例的命令**（浏览器已经没了）。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 pin-residue / cast-close-tab 测试）
import { readFileSync } from "node:fs";
import {
  applyBrowserClosed,
  BROWSER_CLOSED_EVT,
  BROWSER_OPEN_EVT,
  type BrowserClosedDeps,
} from "./wire";

/** 造一份依赖：记录被销的是哪个 agent，不碰真 store。 */
function deps(hasTab = true): BrowserClosedDeps & { closed: string[] } {
  const closed: string[] = [];
  return {
    closeCastTab: (agentId) => {
      if (!hasTab) return false;
      closed.push(agentId);
      return true;
    },
    closed,
  };
}

describe("applyBrowserClosed —— 按事件归属销投屏 tab", () => {
  it("带了 agentId ⇒ 销那个会话的 tab", () => {
    const d = deps();
    expect(applyBrowserClosed({ agentId: "t1" }, d)).toBe("closed-tab");
    expect(d.closed).toEqual(["t1"]);
  });

  it("⭐ 不判当前会话：别的 agent 的浏览器没了也要销（不然切回去看到的是冻住的假画面）", () => {
    // 这条跟 browser:open 故意不同 —— 那里「别的会话」要忽略，这里必须处理。
    // 依赖里压根没有 currentAgentId 这个入参，就是这条判据的结构保证。
    const d = deps();
    expect(applyBrowserClosed({ agentId: "t2" }, d)).toBe("closed-tab");
    expect(d.closed).toEqual(["t2"]);
  });

  it("那边本来就没开投屏 ⇒ no-tab（正常路径，不是错）", () => {
    const d = deps(false);
    expect(applyBrowserClosed({ agentId: "t1" }, d)).toBe("no-tab");
  });

  it("缺 agentId（契约破了）⇒ 不销任何东西，也不猜一个", () => {
    const d = deps();
    expect(applyBrowserClosed({ agentId: "" }, d)).toBe("ignored-no-owner");
    expect(d.closed).toEqual([]);
  });

  it("agentId 带空白会被 trim", () => {
    const d = deps();
    expect(applyBrowserClosed({ agentId: "  t1  " }, d)).toBe("closed-tab");
    expect(d.closed).toEqual(["t1"]);
  });
});

describe("事件名是跨语言契约（Rust `EVT_BROWSER_CLOSED` 必须逐字一致）", () => {
  it("字面量钉死", () => {
    expect(BROWSER_CLOSED_EVT).toBe("browser:closed");
  });

  it("跟 browser:open 不是同一个名字", () => {
    // 同一个名字的话两条订阅会互相串 —— 开屏时销 tab、关屏时开 tab。
    expect(BROWSER_CLOSED_EVT).not.toBe(BROWSER_OPEN_EVT);
  });
});

describe("反向那一跳不许回叫退实例（源码判据）", () => {
  /**
   * 剥掉注释再扫。
   *
   * ⚠️ 不剥就是假红：这两处注释里**故意**写了 `castCloseTab` / `commitTabs`
   * 来解释「为什么不用它」—— 扫字符串会把解释当实现。判据要落在**代码**上。
   */
  const stripComments = (src: string): string =>
    src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/[^\n]*/g, "");

  const wireSrc = stripComments(readFileSync(new URL("./wire.ts", import.meta.url), "utf8"));
  const storeSrc = stripComments(
    readFileSync(new URL("../workbench/store.svelte.ts", import.meta.url), "utf8"),
  );

  /** 取 `closeBrowserCastTab` 的函数体（到函数结尾的 `\n  }` 为止）。 */
  const castCloseBody = (): string => {
    const start = storeSrc.indexOf("function closeBrowserCastTab");
    expect(start, "找不到 closeBrowserCastTab —— 判据的落点没了").toBeGreaterThan(-1);
    const end = storeSrc.indexOf("\n  }", start);
    expect(end, "取不到函数体结尾").toBeGreaterThan(start);
    return storeSrc.slice(start, end);
  };

  it("wire.ts 里没有任何 castCloseTab 调用", () => {
    // 只认「真的发了」的形状（`ipc.call("castCloseTab"` / 裸字符串），
    // 注释已在上面剥掉。
    expect(wireSrc.match(/castCloseTab/g) ?? []).toHaveLength(0);
  });

  it("store 的 closeBrowserCastTab 不碰 IPC（浏览器已经没了，再退一次会误杀新建的实例）", () => {
    const body = castCloseBody();
    expect(body.length).toBeGreaterThan(0);
    expect(body.match(/ipc\.call/g) ?? []).toHaveLength(0);
    expect(body.match(/castCloseTab/g) ?? []).toHaveLength(0);
  });

  it("store 的 closeBrowserCastTab 直接写那个 agent 的 tab 槽（commitTabs 只认当前会话）", () => {
    const body = castCloseBody();
    expect(body).toContain("tabs = { ...tabs, [agentId]: after }");
    // ⚠️ 不能用 commitTabs：它只写 `tabs[activeAgentId]`，而这个事件带的 agent
    //    常常不是用户当前看的那个会话。
    expect(body).not.toContain("commitTabs");
  });
});
