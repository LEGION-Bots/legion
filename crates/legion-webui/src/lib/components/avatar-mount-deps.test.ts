// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `src/lib/markdown/bubble-css.test.ts` 的文件头。运行时没有任何问题，
//    只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * ⭐ **`AgentAvatar` 的挂载 effect 不许裸读响应式状态**（2026-11-21）。
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：这个文件**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * 项目的 vitest 环境是 **node**（没有 jsdom / happy-dom，这是本仓库若干处写明的
 * 刻意取舍：「不为一条测试加依赖」）。⇒ **这里跑不了 `$effect`，也就复现不出那个 bug。**
 *
 * 所以本文件钉的是「源码里写了什么」，**不是**「运行时真的没重建实例」。
 * 它防的是**回退**（有人把这层 `untrack` 去掉），不证明效果。
 *
 * 运行时那一半是这么验的（2026-11-21，证据见 PR）：
 *
 * | 判据 | 结果 |
 * |---|---|
 * | node 里直接喂库的 `createAnimator` | 同实例切 state 有 blend；新实例第一帧没有 |
 * | 页面里给 canvas 打标记，切选中项 | **标记全丢** ⇒ 确实重建了 |
 * | 同样实验 + `untrack` | **标记保留** ⇒ 不再重建 |
 * | 逐帧抓图（8 倍放大） | 有过渡：眼睛在 134→360ms 之间连续变形；无过渡：第一帧就是终态 |
 *
 * ══════════════════════════════════════════════════════════════
 * 这个不变量为什么值钱
 * ══════════════════════════════════════════════════════════════
 *
 * `open-bot-avatar` 的过渡状态（`animator.js` 的 `shown`）是**实例私有**的，
 * 420ms smoothstep 全靠它。「状态变了就 destroy + 重新 mount」⇒ 过渡整个消失，
 * 画面跳变。
 *
 * 而这个坑**只在形状级差异上看得见**：0.2.1 只有 `idle`/`thinking`/`happy`
 * 三个 mood，32px 下差异细微；0.3.0 的 `waiting`（横眼 vs 竖眼）就刺眼了。
 *
 * ⚠️ 也是「注释和代码不一致」的典型：那句「依赖里只放 `avatar` 和元素本身」
 *    早就写在注释里了，可代码一直在裸读 —— 注释拦不住任何人，闸门才行。
 */

const SRC = readFileSync(
  fileURLToPath(new URL("./AgentAvatar.svelte", import.meta.url)),
  "utf8",
);

/**
 * 剥掉注释。
 *
 * ⚠️ 必须剥 —— 这个文件的注释里**大段讨论** `state: avatarState` 和
 *    `untrack`，不剥的话「断言的文本」会命中注释（自己也骗自己）。
 *    同样的坑见 `bubble-css.test.ts` 里那段剥注释的注释。
 */
function stripComments(s: string): string {
  return s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/[^\n]*/g, "");
}

const CODE = stripComments(SRC);

/** 从 `from` 处的 `{` 开始做括号配对，返回配对结束的下标（不含）。 */
function matchBrace(s: string, from: number): number {
  const open = s.indexOf("{", from);
  if (open < 0) throw new Error("找不到 `{`");
  let depth = 0;
  for (let i = open; i < s.length; i++) {
    if (s[i] === "{") depth++;
    else if (s[i] === "}") {
      depth--;
      if (depth === 0) return i + 1;
    }
  }
  throw new Error("括号没配上 —— 源码被改得认不出来了");
}

/**
 * 取出**挂载用的那个** `$effect` 的整段。
 *
 * 定位方式：先找 `mounted = mountAvatar(el,`，再往前找最近的
 * `$effect(() => {`。不按行号、不按顺序数第几个 effect —— 那两种写法
 * 一加无关代码就漂。
 */
function mountEffect(): string {
  const call = CODE.indexOf("mounted = mountAvatar(el,");
  if (call < 0) {
    throw new Error(
      "找不到 `mounted = mountAvatar(el,` —— 组件结构变了，请更新本闸门的定位方式",
    );
  }
  const start = CODE.lastIndexOf("$effect(() => {", call);
  if (start < 0) throw new Error("mountAvatar 不在任何 `$effect` 里");
  return CODE.slice(start, matchBrace(CODE, start));
}

/**
 * 把 `untrack(...)` 调用的**整段**挖掉，返回剩下的部分。
 *
 * ⚠️ 判据必须落在「整块」上，不能只落在 `mountAvatar(...)` 的参数里：
 *    负向验证时试过「去掉 untrack、但把裸读挪到一个普通的 `const init = {...}`」——
 *    参数里只剩 `...init`，只盯参数的话这条闸门**照样是绿的**。
 *    这种「换个地方裸读」正是闸门最该拦住的形状。
 */
function stripUntrack(block: string): string {
  let out = block;
  for (;;) {
    const at = out.indexOf("untrack(");
    if (at < 0) return out;
    // 配对 `untrack(` 的右括号
    let depth = 0;
    let end = -1;
    for (let i = at + "untrack".length; i < out.length; i++) {
      if (out[i] === "(") depth++;
      else if (out[i] === ")") {
        depth--;
        if (depth === 0) {
          end = i + 1;
          break;
        }
      }
    }
    if (end < 0) throw new Error("untrack( 的括号没配上");
    out = out.slice(0, at) + out.slice(end);
  }
}

/** 裸读就会变成 effect 依赖的那几个 —— 一个都不许出现在挂载参数里。 */
const REACTIVE = ["avatarState", "mood", "label", "follow", "animated"];

describe("AgentAvatar 的挂载 effect 不吃响应式依赖", () => {
  it("前提自检：真的读到了源码，也真的定位到了挂载调用", () => {
    // ⚠️ 没有这条，下面每条断言都可能在「什么都没读到」时假绿
    expect(SRC.length).toBeGreaterThan(1000);
    expect(SRC).toContain("mountAvatar");
    expect(mountEffect()).toContain("mountAvatar(el,");
  });

  it("除了 untrack(...) 里面，整块都不许出现裸读", () => {
    // ⚠️ 先确认 `untrack` 真的被挖掉了 —— 否则下面这条在「untrack 缺失」时
    //    会变成「因为没东西可挖、所以干干净净」的假绿（负向验证踩过）
    const block = mountEffect();
    expect(block, "挂载 effect 里没有 untrack").toContain("untrack(");
    const rest = stripUntrack(block);
    expect(rest).not.toBe(block);

    for (const name of REACTIVE) {
      const hit = new RegExp(`\\b${name}\\b`).test(rest);
      expect(
        hit,
        `\`${name}\` 出现在 mountAvatar 的参数里 ⇒ 它成了这个 $effect 的依赖 ⇒ ` +
          `每次变化都会 destroy + 重建实例 ⇒ 库的 420ms 过渡消失、画面跳变。\n` +
          `修法：经 untrack() 取初值，之后的变化走 mounted.update()。\n` +
          `（实测证据见本文件头那段表）`,
      ).toBe(false);
    }
  });

  it("初值确实经 untrack() 取到（不是干脆不传了）", () => {
    const block = mountEffect();
    expect(block, "挂载 effect 里没有 untrack —— 响应式变量没法绕过依赖收集").toContain(
      "untrack(",
    );
    // 光有 untrack 不够：里面得真的把 state 取出来，否则状态永远不生效
    const untracked = block.slice(block.indexOf("untrack("));
    expect(untracked).toMatch(/\bstate:\s*avatarState\b/);
  });

  it("状态变化仍然走 mounted.update()（别为了过闸门把 update 删了）", () => {
    // 这条防的是「把裸读删干净、update 也一起弄丢」的假修复：
    // 那样确实不重建实例了，但头像再也不会变状态。
    expect(CODE).toMatch(/mounted\.update\(\{[^}]*\bstate:\s*avatarState\b/);
  });
});
