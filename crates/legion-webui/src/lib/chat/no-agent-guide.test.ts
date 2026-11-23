/**
 * ⭐ **聊天区 empty 引导页的回归闸门**（煊 2026-11-23 要的那一屏）
 *
 * > 无 agent 的时候 聊天区不用显示输入框 应该改用一个 empty 引导页
 * > 比如一个「新建你第一个伙伴」按钮 让用户点击直接打开伙伴 settings
 *
 * # 这个文件守三层
 *
 * | 层 | 守什么 | 怎么守 |
 * |---|---|---|
 * | ① 判据 | `guideVariant()` 的真值表 | 纯函数单测（含顺序陷阱 + 全组合穷举） |
 * | ② 结构 | `{:else}` 里那棵子树**没有输入框** | 扫 `NoAgentGuide.svelte` 源码 |
 * | ③ 接线 | 按钮接的是**唯一的那处创建入口** | 扫 `App.svelte` 源码（真做分支解析，不是 includes） |
 *
 * # ⚠️ 为什么 ③ 要真解析，而不是 `expect(src).toContain("<NoAgentGuide")`
 *
 * `toContain` 只能证明「这个字符串在文件里」—— 它证明不了**在哪**。
 * 把 `<NoAgentGuide>` 挪到 `{#if view.agent}` **里面**（有伙伴时也显示引导页），
 * `toContain` 照样绿。所以这里把 `{#if …}{:else}{/if}` 按嵌套深度切开，
 * 分别断言「有伙伴那支只有 ChatPane」和「没有那支只有引导页」。
 *
 * # ⚠️ 折损（说清楚）
 *
 * 全仓 0 个 `.svelte.test.ts`、没有组件测试基建（同 `first-agent-bound.test.ts`），
 * 所以这里**不渲染组件**：① 是真实现单测，②③ 是源码结构闸门。
 * 真机观感（居中对不对、暗色下圆底够不够弱）**没有验**，只能人眼看。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts）
import { readFileSync } from "node:fs";
import { guideVariant, type GuideVariant } from "./no-agent-guide";

const readSrc = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 把 `.svelte` 里 `<script>` / `<style>` 块剥掉，只留模板区（HTML 注释也剥） */
function templateOnly(src: string): string {
  return src
    .replace(/<script[\s\S]*?<\/script>/g, "")
    .replace(/<style[\s\S]*?<\/style>/g, "")
    .replace(/<!--[\s\S]*?-->/g, "");
}

/**
 * 找到 `openAt` 那个 `{#if …}` 的**两支**内容（then / else）。
 *
 * 按 `{#if` / `{:else}` / `{/if}` 的嵌套深度切，不是 `indexOf` 猜 ——
 * 这条 if 里面还嵌着 `{#if agent.online …}` 之类的。
 */
function ifBranches(src: string, openAt: number): { then: string; else: string } {
  const openEnd = src.indexOf("}", openAt) + 1;
  let depth = 1;
  let elseAt = -1;
  let i = openEnd;
  while (i < src.length) {
    const nextIf = src.indexOf("{#if", i);
    const nextElse = src.indexOf("{:else}", i);
    const nextClose = src.indexOf("{/if}", i);
    const min = Math.min(
      ...[nextIf, nextElse, nextClose].filter((n) => n >= 0),
    );
    if (!Number.isFinite(min)) break;

    if (min === nextClose) {
      depth -= 1;
      if (depth === 0) {
        const closeAt = nextClose;
        const splitAt = elseAt >= 0 ? elseAt : closeAt;
        return {
          then: src.slice(openEnd, splitAt),
          else: elseAt >= 0 ? src.slice(elseAt + "{:else}".length, closeAt) : "",
        };
      }
      i = nextClose + "{/if}".length;
    } else if (min === nextElse) {
      // 只有**这一层**的 else 才算数（里层的 else 属于里层）
      if (depth === 1 && elseAt < 0) elseAt = nextElse;
      i = nextElse + "{:else}".length;
    } else {
      depth += 1;
      i = nextIf + "{#if".length;
    }
  }
  throw new Error("没找到配对的 {/if} —— 源码结构变了，先修这个 helper");
}

// ══════════════════════════════════════════════════════════════════
// ① 判据真值表（纯函数）
// ══════════════════════════════════════════════════════════════════

describe("① `guideVariant()` 真值表", () => {
  it("⚠️ 扫还没跑完 ⇒ loading，**不许**说「你一个都没有」", () => {
    // 这条是最容易写错的一条：写到一半时 agentCount 天然是 0
    expect(guideVariant({ agentsLoaded: false, agentsError: null, agentCount: 0 })).toBe("loading");
  });

  it("⚠️ 扫还没跑完、但列表里已经有旧值 ⇒ 仍是 loading（别抢答）", () => {
    expect(guideVariant({ agentsLoaded: false, agentsError: null, agentCount: 3 })).toBe("loading");
  });

  it("扫失败 ⇒ error（原因要念出来，不能咽掉）", () => {
    expect(guideVariant({ agentsLoaded: true, agentsError: "EACCES", agentCount: 0 })).toBe("error");
  });

  it("⚠️ 失败时 agentsLoaded 也是 true ⇒ error 必须赢过「空」", () => {
    // store 里两个字段是同时写的（store.svelte.ts:162），先判 loaded 就会显示成「空的」
    expect(guideVariant({ agentsLoaded: true, agentsError: "boom", agentCount: 0 })).toBe("error");
  });

  it("失败 + 但有旧列表 ⇒ 还是 error（先让人知道这次没扫成）", () => {
    expect(guideVariant({ agentsLoaded: true, agentsError: "boom", agentCount: 3 })).toBe("error");
  });

  it("扫完了、确实一个都没有 ⇒ create（全新安装唯一会看到的那一档）", () => {
    expect(guideVariant({ agentsLoaded: true, agentsError: null, agentCount: 0 })).toBe("create");
  });

  it("扫完了、有伙伴但一个都没选中 ⇒ pick（不是「还没有」）", () => {
    expect(guideVariant({ agentsLoaded: true, agentsError: null, agentCount: 1 })).toBe("pick");
  });

  it("全组合穷举：只吐这四种之一，且不抛", () => {
    const allowed: GuideVariant[] = ["loading", "error", "pick", "create"];
    const seen = new Set<GuideVariant>();
    for (const agentsLoaded of [true, false]) {
      for (const agentsError of [null, "x"]) {
        for (const agentCount of [0, 1, 7]) {
          const v = guideVariant({ agentsLoaded, agentsError, agentCount });
          expect(allowed).toContain(v);
          seen.add(v);
        }
      }
    }
    // 四种都真的可达（没有哪一档是死代码）
    expect(seen.size).toBe(4);
  });
});

// ══════════════════════════════════════════════════════════════════
// ② 结构：引导页那棵子树**不许有输入框**
// ══════════════════════════════════════════════════════════════════

describe("② `NoAgentGuide.svelte` 里没有输入框（用户要的那一条）", () => {
  const tpl = templateOnly(readSrc("../components/NoAgentGuide.svelte"));

  it("没有富文本输入框（`MarkdownInput` 就是聊天那个 composer 的核心）", () => {
    expect(tpl).not.toContain("<MarkdownInput");
  });

  it("没有裸 `<textarea>`", () => {
    expect(tpl.toLowerCase()).not.toContain("<textarea");
  });

  it("没有 `InputGroup`（输入框外壳）", () => {
    expect(tpl).not.toContain("InputGroup");
  });

  it("正对照：`create` 档那个按钮真的在，且 `onclick` 接的是 `onCreate`", () => {
    // 反证用 —— 上面三条「没有」如果碰巧整块被删空也会「绿」，这条把「空文件」挡掉
    expect(tpl).toContain('data-testid="guide-create"');
    expect(tpl).toContain("onclick={onCreate}");
  });

  it("正对照：四个 variant 分支都在（少一档 = 某一类处境没有话可说）", () => {
    for (const v of ["loading", "error", "pick"]) {
      expect(tpl).toContain(`variant === "${v}"`);
    }
    // `create` 是 else 收尾分支 —— 用按钮锚点反证它没被删
    expect(tpl).toContain("noAgentCta");
  });
});

// ══════════════════════════════════════════════════════════════════
// ③ 接线：有伙伴那支 / 没有那支，各是什么
// ══════════════════════════════════════════════════════════════════

describe("③ `App.svelte` 的分支接线", () => {
  const appSrc = readSrc("../../App.svelte");
  /*
   * ⚠️ 结构断言必须扫**剥掉注释**的版本（2026-11-23 当场撞到的假红）：
   * 我自己在 else 分支的注释里写了「为什么不是一个 `<ChatPane agent={null}>`」，
   * 于是 `not.toContain("<ChatPane")` 直接红。
   * 判据（同 `pin-residue.test.ts` 那次的教训）：
   * **门扫源码时，注释里的示例代码和真代码长得一模一样。**
   * 但 `openPartnerSettings` 那条断言**必须**看真 script 块，所以两份都要留。
   */
  const appTpl = templateOnly(appSrc);
  const openAt = appTpl.indexOf("{#if view.agent}");
  const { then: withAgent, else: withoutAgent } = ifBranches(appTpl, openAt);

  it("前置：真的找到了 `{#if view.agent}` 那一支", () => {
    expect(openAt).toBeGreaterThan(0);
    expect(withAgent.length).toBeGreaterThan(0);
    expect(withoutAgent.length).toBeGreaterThan(0);
  });

  it("有伙伴 ⇒ 只有 `ChatPane`，**没有**引导页（引导页不许漏到这一支）", () => {
    expect(withAgent).toContain("<ChatPane");
    expect(withAgent).not.toContain("<NoAgentGuide");
  });

  it("没伙伴 ⇒ 只有引导页，**没有** `ChatPane`（= 没有输入框）", () => {
    expect(withoutAgent).toContain("<NoAgentGuide");
    expect(withoutAgent).not.toContain("<ChatPane");
  });

  it("引导页的 `onCreate` 接的是 `openPartnerSettings`（唯一的那处创建入口）", () => {
    expect(withoutAgent).toContain("onCreate={openPartnerSettings}");
  });

  it("`openPartnerSettings` 真的就是 `openSettings(\"partners\")`（不是第二个入口）", () => {
    // 光断言「接了 openPartnerSettings」不够 —— 那个函数自己也可以被改成别的东西
    expect(appSrc).toMatch(
      /const openPartnerSettings = \(\) => openSettings\("partners"\);/,
    );
  });

  it("判据来自 store 三态，不是「有没有 agent」一个字：`agentsLoaded` / `agentsError` 都送进去了", () => {
    expect(withoutAgent).toContain("agentsLoaded: wb.agentsLoaded");
    expect(withoutAgent).toContain("agentsError: wb.agentsError");
    expect(withoutAgent).toContain("agentCount: wb.agents.length");
  });
});
