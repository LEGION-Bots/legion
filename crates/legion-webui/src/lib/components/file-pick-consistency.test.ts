/**
 * ⭐ **两个「选文件」入口的接线闸门** —— #966 的回归测试。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个 bug 是什么（一句话）
 * ══════════════════════════════════════════════════════════════
 * 同一个动作（选一个本地文件插进聊天框），`@` 和「＋」长得不一样：
 * `@` 插**裸路径文本**，「＋」插**附件卡片**。用户连着用两次，看到两种东西。
 *
 * 根因不是「少写了功能」，是**两条路各写了一遍**：
 * `pickFileForAt()` 走 `insertText(picked)`，`pickAndInsert()` 走 `insertAttachment`。
 *
 * 顺带两个洞（同一次实测抓到的）：
 * · `pickAndInsert` 没有 try/catch ⇒ IPC 抛错 = **未捕获的 rejection**
 * · `pickAndInsert` 选中路径上会 `focus()`（insert 内部调的），但**取消路径**没人调
 *   ⇒ 点「＋」再取消，焦点卡在按钮上，接着打字打空
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这个文件测的是**接线**，不是行为
 * ══════════════════════════════════════════════════════════════
 * vitest 环境是 **node**（没有 jsdom / happy-dom，本仓库刻意取舍，见
 * `chat-draft-lifecycle.test.ts` 文件头）⇒ 挂不了 `MarkdownInput`，
 * 跑不了 ProseMirror、跑不了真 IPC、按不了真按钮。
 *
 * 所以这里只回答一个问题：**`MarkdownInput.svelte` 里那两段代码还在不在。**
 *
 * 运行时那一半是这么验的（2026-11-25，vite 快通道 + CDP 真鼠标事件，
 * 证据见 PR #1019）：
 *
 * | 判据 | 未修 | 修后 | 注释掉修复 | 恢复 |
 * |---|---|---|---|---|
 * | 「＋」取消后焦点 | `BUTTON` ❌ | 编辑器 ✅ | 回 `BUTTON` ❌ | 编辑器 ✅ |
 * | 「＋」IPC 抛错 | 2 条未捕获 | 0 条 | 2 条 | 0 条（整页重载）✅ |
 * | `@` + POSIX 路径 | 弹 `/` 面板 ❌ | 不弹 ✅ | 复现 | 不弹 ✅ |
 *
 * ⚠️ **没验的边界**（写在这里，免得后人以为盖住了）：
 * · 没上 Tauri 真壳 —— `pickFiles` 是 mock，没经过系统文件对话框
 * · `@` 选**图片**那条路没跑过（mock 只返回 PDF），断的是「有这两行」不是「跑得通」
 *
 * ⚠️ 判据是**文本级**的，粒度刻意最小：不断言行号、不断言格式。
 *    格式改动不会误红，删掉那两个分支一定红。
 *
 * ⚠️ **抓不到什么**（变异验证实测过，不是推测）：把修复行裹成
 *    `if (false) withView(...)` —— 文字还在、不会执行，照样绿。
 *    源码契约测试**天生分不清「写了」和「会跑」**。
 *    ⇒ 它守的是「有人把代码删了」，不是「有人把代码绕过去」；
 *      后者只能靠运行时那一半（上表）+ code review。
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
 * ⚠️ **必须剔**：这个文件的修复注释里就写着 `insertText` /
 *    `button[aria-label="添加文件"]` / `view.focus()` —— 不剔的话下面那条
 *    负向断言（「不许再用 insertText 插路径」）会**假绿**：注释里那句
 *    「原来是 insertText」会把它绕过。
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
 * 不用正则：这两段里都有嵌套的 `(`、`{`、`.map(...)`，非贪婪正则切不准，
 * 切不准的后果是断言跑在**别的函数**上 —— 那是最坏的一种假绿
 * （它会一直绿，直到有人删掉真正该守的那段）。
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

describe("两个选文件入口的行为一致（#966）", () => {
  it("前提：源码真的读到了，两个函数体都切出来了（否则下面全是假绿）", () => {
    expect(rawInput.length).toBeGreaterThan(10_000);
    // 一个只有这个文件才有的锚点
    expect(rawInput).toContain("MarkdownInput");

    // 两个都切得出来，且不短 —— 短了说明过滤器或配平出了问题
    expect(
      fnBody(inputSrc, "pickFileForAt()").length,
    ).toBeGreaterThan(200);
    expect(
      fnBody(inputSrc, "pickAndInsert: async () =>").length,
    ).toBeGreaterThan(200);
  });

  it("⭐ `@` 插的是**节点**（卡片/图片），不再插裸路径文本", () => {
    const at = fnBody(inputSrc, "pickFileForAt()");
    /**
     * 正向那半：两个分支都得在 —— 图片走 `insertImage`、其余走
     * `insertAttachment`。少哪个分支，那一类文件就会掉回纯文本。
     */
    expect(at).toContain("insertImage");
    expect(at).toContain("insertAttachment");
    /**
     * ⚠️ 负向那半才是这次的重点：`insertText` 一回来，`@` 就又和「＋」
     * 长得不一样了 —— 而且不报错、不崩，只是用户看到两种东西。
     *
     * 为什么插文本还有个副作用：路径里的 `/` 会被当成斜杠命令的前缀，
     * 弹出 `/` 命令面板（#966 原报的那个现象，Windows 上一样复现 ——
     * mock 返回的就是 POSIX 路径）。
     */
    expect(at).not.toContain("insertText");
  });

  it("⭐ `@` 取消/抛错也把 `@` 删掉（不留一个「按了没反应」的 `@`）", () => {
    const at = fnBody(inputSrc, "pickFileForAt()");
    /**
     * `dropTrigger()` 至少出现两次：
     * · catch 分支（IPC 炸了）
     * · try 之后（正常返回 / 取消都在这里）
     * 少任何一处，都会留下一个僵尸 `@`。
     */
    const drops = at.match(/dropTrigger\(\)/g) ?? [];
    expect(drops.length).toBeGreaterThanOrEqual(2);
  });

  it("⭐ 「＋」接住 IPC 抛错（不接受未捕获的 rejection）", () => {
    const plus = fnBody(inputSrc, "pickAndInsert: async () =>");
    expect(plus).toContain("try {");
    expect(plus).toMatch(/catch\s*\{/);
    /**
     * 而且 catch 里必须**还焦点**：对话框已经关了，不还焦点用户看到的
     * 只有「我点了、什么都没发生」。判据不查 catch 里具体写什么，
     * 只查这个函数体里 `view.focus()` 的数量 —— 见下一条。
     */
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
     * ⇒ 判据定成「循环之后还有一次 focus」，不定成「出现了 focus」。
     *   后者会被 insert 内部那两次白白满足。
     *
     * ⚠️ 而且必须是**函数体的最后一条语句**。
     *   第一版只写了 `plus.slice(loopAt)` 里要有 `view.focus()` ——
     *   变异验证当场抽回来：把它改成 `if (false) withView(...)` 照样绿
     *   （文字还在，只是不会跑）。⇒ 改成断尾。
     *
     * ⚠️ 断尾时**先把空白全剔掉**再匹配 —— 否则换一种折行方式（prettier、
     *    参数过长拆成多行）就会误红，那跟文件头承诺的「格式改动不误红」相矛。
     */
    const loopAt = plus.indexOf("for (const p of paths)");
    expect(loopAt).toBeGreaterThan(-1);
    const tail = plus.slice(loopAt).replace(/\s+/g, "");
    expect(tail).toMatch(/view\.focus\(\)/);
    expect(tail).toMatch(/view\.focus\(\)\);\}$/);
  });

  it("两个入口都还接在 UI 上（别只改函数、把按钮留成孤岛）", () => {
    /**
     * 这一条是防「拆口子」：函数改对了但没人调，等于没改。
     * 本仓踩过两次 —— #730 删掉 `self.log_to_file(...)` 7 条测试全绿；
     * `9336a0b` → `652c649` 渲染器被换走，中间没有任何东西变红。
     */
    expect(inputSrc).toContain("pickFiles: () => void api.pickAndInsert()");
    expect(inputSrc).toContain("void pickFileForAt()");
  });
});
