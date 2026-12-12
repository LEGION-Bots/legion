/**
 * ⭐ 「＋」选文件入口的接线闸门（#966 回归；2026-12-12 @ 入口取消后收敛）。
 *
 * ══════════════════════════════════════════════════════════════
 * 这份文件原来测什么，现在测什么
 * ══════════════════════════════════════════════════════════════
 * 原来（#966）测「@」和「＋」两个选文件入口的行为一致：
 * `@` 插裸路径文本、「＋` 插附件卡片 —— 用户连着用两次看到两种东西。
 * 修法是让两条路都走 `insertAttachment`。
 *
 * 2026-12-12：用户反馈词首 `@` 弹系统对话框不好用，整条 `@` 链路取消
 * （`pickFileForAt` 删除、`file` mode 移除）。于是这里收敛成**只守「＋」**：
 * · 「＋」仍走节点插入、仍接住 IPC 抛错、取消仍还焦点
 * · 反向钉死 `@` 接线不在（防止有人把 `pickFileForAt` 加回来却没测试）
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这个文件测的是**接线**，不是行为
 * ══════════════════════════════════════════════════════════════
 * vitest 环境是 **node**（没有 jsdom / happy-dom，本仓库刻意取舍，见
 * `chat-draft-lifecycle.test.ts` 文件头）⇒ 挂不了 `MarkdownInput`，
 * 跑不了 ProseMirror、跑不了真 IPC、按不了真按钮。
 *
 * 所以这里只回答一个问题：**`MarkdownInput.svelte` 里那几段代码还在不在。**
 *
 * ⚠️ 判据是**文本级**的，粒度刻意最小：不断言行号、不断言格式。
 *    格式改动不会误红，删掉那条分支一定红。
 *
 * ⚠️ **抓不到什么**（变异验证实测过，不是推测）：把修复行裹成
 *    `if (false) withView(...)` —— 文字还在、不会执行，照样绿。
 *    源码契约测试**天生分不清「写了」和「会跑」**。
 *    ⇒ 它守的是「有人把代码删了」，不是「有人把代码绕过去」。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 `bubble-css.test.ts`）
import { readFileSync } from "node:fs";

/**
 * ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`：
 *    vitest 的 cwd 在不同 runner 上不一定是包根（CI 里踩过）。
 */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * 剔注释（块注释 + 行注释）。
 *
 * ⚠️ **必须剔**：源文件注释里写着 `insertText` / `view.focus()` 这些词，
 * 不剔的话下面的负向断言会被注释文字绕过（假绿）。
 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

/**
 * 按**花括号配平**切出一个函数体。
 *
 * 不用正则：这段里有嵌套的 `(`、`{`、`for (...) { ... }`，非贪婪正则切不准，
 * 切不准的后果是断言跑在**别的函数**上 —— 那是最坏的一种假绿。
 */
function fnBody(src: string, signature: string): string {
  const start = src.indexOf(signature);
  if (start < 0) throw new Error(`切不出函数体：源码里找不到 ${signature}`);
  const open = src.indexOf("{", start + signature.length - 1);
  if (open < 0) throw new Error(`${signature} 后面没有 { `);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}") {
      depth--;
      if (depth === 0) return src.slice(open, i + 1);
    }
  }
  throw new Error(`${signature} 的花括号没配平 —— 这个文件的结构变了，先修测试`);
}

const rawInput = read("./MarkdownInput.svelte");
const inputSrc = stripComments(rawInput);

describe("「＋」选文件入口的接线", () => {
  it("前提：源码真的读到了，「＋」函数体切得出来（否则下面全是假绿）", () => {
    expect(rawInput.length).toBeGreaterThan(10_000);
    // 一个只有这个文件才有的锚点
    expect(rawInput).toContain("MarkdownInput");

    // 切得出来，且不短 —— 短了说明过滤器或配平出了问题
    expect(
      fnBody(inputSrc, "pickAndInsert: async () =>").length,
    ).toBeGreaterThan(200);
  });

  it("⭐ 「＋」接住 IPC 抛错（不接受未捕获的 rejection）", () => {
    const plus = fnBody(inputSrc, "pickAndInsert: async () =>");
    expect(plus).toContain("try {");
    expect(plus).toMatch(/catch\s*\{/);
  });

  it("⭐ 「＋」取消路径也还焦点（循环一次都没跑时靠它）", () => {
    const plus = fnBody(inputSrc, "pickAndInsert: async () =>");
    /**
     * 这个洞的形状很刁：**选中文件时它是冗余的**
     * （`insertAttachment` / `insertImage` 内部各自调了 `view.focus()`），
     * 只有 `paths = []`（取消 / 一个都没选）时才暴露 ——
     * `for` 循环一趟都不跑 ⇒ 没有任何一处碰焦点，而浏览器点 `<button>`
     * 时焦点已经跑到按钮上了。
     *
     * ⇒ 判据定成「循环之后还有一次 focus」，不定成「出现了焦点」。
     *
     * ⚠️ 而且必须是**函数体的最后一条语句**。
     */
    const loopAt = plus.indexOf("for (const p of paths)");
    expect(loopAt).toBeGreaterThan(-1);
    const tail = plus.slice(loopAt).replace(/\s+/g, "");
    expect(tail).toMatch(/view\.focus\(\)/);
    expect(tail).toMatch(/view\.focus\(\)\);\}$/);
  });

  it("「＋」还接在 UI 上（别只改函数、把按钮留成孤岛）", () => {
    /**
     * 防「拆口子」：函数改对了但没人调，等于没改。
     * 本仓踩过两次 —— #730 删掉 `self.log_to_file(...)` 7 条测试全绿；
     * `9336a0b` → `652c649` 渲染器被换走，中间没有任何东西变红。
     */
    expect(inputSrc).toContain("pickFiles: () => void api.pickAndInsert()");
  });

  it("⭐ `@` 入口确实拔干净了（2026-12-12，防加回）", () => {
    /**
     * 反向判据：`@` 触发整条链路删除后，`MarkdownInput.svelte` 里
     * 不该再有 `pickFileForAt` 的定义或调用。有人把 `@` 加回来却只改了
     * `keys.ts` 时，这条会红，提醒他把整条链路一起补上（或别加）。
     */
    expect(inputSrc).not.toContain("pickFileForAt");
    expect(inputSrc).not.toContain('snap.palette.mode === "file"');
    expect(inputSrc).not.toContain('void pickFileForAt()');
  });
});
