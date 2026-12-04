/**
 * ⭐ **归属位显示名的回归闸门** —— 不许再把登录账号（手机号）当名字用
 *
 * # 这个 bug 是什么
 *
 * `myName = account.info.name ?? t().todo.badge.me` —— `account.info.name`
 * 是**登录账号**（`legion_account` 的 `name`），你那份是 `13242851945`。
 * 于是面板上：归属位 `@13242851945`、归属下拉 `@13242851945`、
 * 记录位 `#13242851945`。而 `badge.me`（「我」）写在那里**永远不生效** ——
 * `??` 左边总有值，右边是死分支。
 *
 * 2026-12-04 煊看截图说「ui 层面看起来不好理解」，问要不要统一改成「我」。
 *
 * # 为什么纯函数单测守不住
 *
 * `ownerName("user", meLabel)` 忠实地返回 `meLabel` ——
 * `model.test.ts` 传进去的就是 `"我"`，所以那条永远绿。
 * 病根在**注入点**（组件里那个 `??`），不在判据里。
 * 这是「纯函数全绿、界面在漏」的活标本，所以闸门必须落在组件源码这一层。
 *
 * # 为什么扫源码而不是渲染
 *
 * 全仓 0 个 `.svelte.test.ts`、没有 testing-library
 * （同 `chat/first-agent-bound.test.ts` 里记的那条折损）。
 * 要真验「屏幕上是不是「我」」只能真机截图 —— 那一步在 PR 里明写，不在这个文件里假装。
 * 这一层只保证「不会有人把它改回去」。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 chat/first-agent-bound.test.ts）
import { readFileSync } from "node:fs";

/*
 * ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`：
 *    vitest 的 cwd 在不同 runner 上不一定是包根。
 */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * ⚠️ 剔注释 —— 这两个文件的注释里**故意**写着 `account.info.name`
 * （讲为什么不许用它）。不剔就是自己给自己造红。
 *
 * 三种都得剔：块注释 `/* *\/`、行注释 `//`、**以及 Svelte 的 `<!-- -->`**
 * —— 后两种是本仓的厚注释风格，漏一种就可能红在一个合法的说明句上。
 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const FILES = ["TodoPanel.svelte", "TodoDrawer.svelte"] as const;

describe("todo 归属位 / 记录位的显示名", () => {
  for (const file of FILES) {
    it(`${file}：不把登录账号当显示名`, () => {
      const src = stripComments(read(file));
      expect(
        src,
        "`account.info.name` 是登录账号（手机号），不是给人看的名字 —— 见组件里 myName 上的注释",
      ).not.toContain("account.info.name");
    });

    it(`${file}：myName 取 i18n 的 badge.me`, () => {
      const src = stripComments(read(file));
      // 钉死形状是有意的：将来要接 `displayName`，就得先改这条 ——
      // 那时候它会把「别顺手改回 account.info.name」这件事再提醒一遍。
      expect(src).toMatch(/const myName = \$derived\(t\(\)\.todo\.badge\.me\)/);
    });
  }
});
