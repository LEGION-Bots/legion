import { describe, it, expect } from "vitest";
import SRC from "./mermaid-figure.ts?raw";

/**
 * #640 续 —— **钉住「兜底真的被调用」**，不是「兜底函数存在」。
 *
 * ## 为什么需要这条（不是我多疑，是踩过两次）
 *
 * ### ① 这个仓库里发生过一次
 *
 * `9336a0b` 修过「用户气泡不渲染 markdown」，`652c649` 重构时又退回了纯文本，
 * **中间没有任何东西变红** —— 因为 `render-bubble.test.ts` 测的是渲染器本身，
 * 不是「`ChatMessage` 真的用它」。
 *
 * ### ② 我自己在 #730 也踩过
 *
 * 把 `self.log_to_file(...)` 那一行**删掉**，7 条 Rust 测试**全绿** ——
 * 因为 `log_to_file` 方法本身还在，只是**没人调它**。
 *
 * ## 所以这条测试的性质
 *
 * 它测的是**接线**，不是逻辑。逻辑已经被 `mermaid-repair.test.ts`（13 条纯函数）
 * 和一次真浏览器端到端验证盖住了；这里只回答一个问题：
 * **`renderSvg` 的 catch 里到底有没有真的去修。**
 *
 * ⚠️ 文本级判据是**故意选的最小粒度** —— 不断言行号、不断言格式，
 * 只断言「这几件事同时出现在源码里」。改格式不会误红，删调用一定红。
 *
 * ⚠️ 用 `?raw` 而不是 `node:fs`：这个项目的 tsconfig **没装 @types/node**
 * （`lib` 只有 DOM 系），`import "node:fs"` 直接 TS2307。`?raw` 走 vite/client 的类型，
 * 不用为一个测试往 package.json 里加依赖。
 */

describe("renderSvg 的兜底是**接上的**，不只是定义了", () => {
  it("源码真的读到了（防止 `?raw` 拿到空串让后面三条假绿）", () => {
    /**
     * ⚠️ 这条不是凑数：如果 `?raw` 因配错拿到空字符串，
     * `toContain` 全部会红（好事），但 `not.toContain` 全绿（坏事）。
     * 先把「源码真的到手了」钉死。
     */
    expect(SRC.length).toBeGreaterThan(50_000);
    expect(SRC).toContain("export async function exportMermaidPng");
  });
  it("catch 分支里真的调了 repairMermaidSource(src)", () => {
    /**
     * ⚠️ 用 `repairMermaidSource(src)` 而不是 `repairMermaidSource(` ——
     * 后者会被 import 那行误命中（`import { repairMermaidSource,`）。
     */
    expect(SRC).toContain("repairMermaidSource(src)");
  });

  it("修好之后**必须重新渲染**才采用（不是改完直接用）", () => {
    /**
     * 这是整套设计的第二个条件：「改对了」和「改完能跑」是两件事。
     * 少了这次 `render`，一张仍会失败的图会拿着修过的源码去喂下游。
     */
    expect(SRC).toContain("mermaid.render(fixId, fixed.src)");
  });

  it("两条返回值都在：成功带 ok:true、失败带 ok:false", () => {
    /**
     * 少了 `ok: true` ⇒ 「已自动修正」那句永远不显示（agent 永远不知道自己写错过）。
     * 少了 `ok: false` ⇒ 修不好时不给 help 文案（回到 #548 之前「只能猜」的状态）。
     */
    expect(SRC).toContain("ok: true");
    expect(SRC).toContain("ok: false");
  });

  it("重试用的是**另一个 id**（复用会跟 finally 的清理撞车）", () => {
    expect(SRC).toContain("const fixId = `${id}-fix`");
  });
});
