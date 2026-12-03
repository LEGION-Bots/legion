/**
 * ⭐ **文档阅读器里的相对路径图片**（2026-12-03）。
 *
 * # 这条路守什么
 *
 * 症状：md 里写 `![](img/a.png)`，右栏打开后图片显示成「失效」chip，
 * 而文件好好地在 md 旁边。
 *
 * 根因不是「路径没解析好」，是**当初故意不解析**：`needsAssetScheme()` 的
 * 判据表最后一行「相对路径 ⇒ 不转，保留原样」，理由是对**聊天气泡**成立
 * （气泡没有「所在目录」这个参照物）。于是 `<img src="img/a.png">` 进 DOM 后
 * 被 webview 当 **http 相对路径** 去请求 origin ⇒ 404 ⇒ 被 `attachImageFallback`
 * 换成失效 chip。
 *
 * 文档有确定的所在目录 ⇒ 相对路径有唯一解。`resolveDocSrc()` 就是那个解。
 *
 * # ⚠️ 单测能证到哪
 *
 * 能证「解析成什么」，证不到「webview 认不认 asset 协议」——
 * `assetUrl()` 在快通道（非 Tauri）是恒等变换。后者只能真机验，
 * 判据见 `verify-discipline`：**能区分两种做法的地方才该放断言**。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node，同 `bubble-css.test.ts`）
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
// @ts-expect-error —— 同上
import { tmpdir } from "node:os";
// @ts-expect-error —— 同上
import { join } from "node:path";
import { renderBubbleMarkdown, resolveDocSrc } from "./render-bubble";

describe("resolveDocSrc（相对路径按文档目录解析）", () => {
  /**
   * ⚠️ 前提行，别删：没参照物时必须是**恒等变换**。
   *
   * 这一条要是红了，说明气泡那边的旧行为被改了 —— 那是另一个面的事，
   * 不该被「修文档图片」顺手带上。
   */
  it("前提：没有 baseDir ⇒ 原样返回（气泡 / 笔记的旧行为）", () => {
    expect(resolveDocSrc("img/a.png")).toBe("img/a.png");
    expect(resolveDocSrc("img/a.png", "")).toBe("img/a.png");
    expect(resolveDocSrc("img/a.png", null)).toBe("img/a.png");
    expect(resolveDocSrc("", "C:\\doc")).toBe("");
  });

  it("Windows：相对路径拼在 md 所在目录后面（分隔符跟 baseDir 走）", () => {
    expect(resolveDocSrc("img/a.png", "C:\\doc")).toBe("C:\\doc\\img\\a.png");
    expect(resolveDocSrc("img/a.png", "C:\\doc\\sub")).toBe("C:\\doc\\sub\\img\\a.png");
  });

  it("POSIX：同一套判据，分隔符换成 /", () => {
    expect(resolveDocSrc("img/a.png", "/doc")).toBe("/doc/img/a.png");
    // ⚠️ baseDir 尾部带斜杠不能拼出 `//`
    expect(resolveDocSrc("img/a.png", "/doc/")).toBe("/doc/img/a.png");
    expect(resolveDocSrc("img/a.png", "C:\\doc\\")).toBe("C:\\doc\\img\\a.png");
  });

  it("`.` 段丢掉、`..` 弹栈", () => {
    expect(resolveDocSrc("./img/a.png", "/doc")).toBe("/doc/img/a.png");
    expect(resolveDocSrc("../up.png", "C:\\doc\\sub")).toBe("C:\\doc\\up.png");
    expect(resolveDocSrc("../../up.png", "C:\\doc\\sub")).toBe("C:\\up.png");
    // ⚠️ `..` 不许把根弹掉：`C:` / `/` 弹掉之后拼出来的路径是坏的
    expect(resolveDocSrc("../../../x.png", "C:\\doc")).toBe("C:\\x.png");
    expect(resolveDocSrc("../x.png", "/doc")).toBe("/x.png");
  });

  it("⭐ 先解 URL 编码 —— `a%20b.png` 是**文件名里的空格**", () => {
    // 不解码的话拼出来是 `a%20b.png` 这个不存在的文件名（assetUrl 还会再 encode 一次）
    expect(resolveDocSrc("img/a%20b.png", "C:\\doc")).toBe("C:\\doc\\img\\a b.png");
    expect(resolveDocSrc("%E4%B8%AD%E6%96%87.png", "/doc")).toBe("/doc/中文.png");
    // 孤立 `%` 解不开 ⇒ 保留原样，不该抛（一篇文档不该被一个坏路径炸掉）
    expect(resolveDocSrc("100%done.png", "/doc")).toBe("/doc/100%done.png");
  });

  /**
   * ⭐ 这几条是**反向**断言：绝不能二次拼接。
   *
   * 拼错了的表现比「不显示」更坏 —— 一个看起来像路径的垃圾会进 DOM、
   * 进 `data-href`，将来任何点击行为都会拿它去撞文件系统。
   */
  it("⭐ 绝对地址一个字都不动（盘符 / scheme / UNC / POSIX / 协议相对）", () => {
    const base = "C:\\doc";
    for (const abs of [
      "C:\\x\\a.png",
      "C:/x/a.png",
      "https://x.com/a.png",
      "http://x.com/a.png",
      "data:image/png;base64,AAA",
      "asset://localhost/C%3A/x/a.png",
      "\\\\srv\\share\\a.png",
      "//host/a.png",
      "/abs/a.png",
    ]) {
      expect(resolveDocSrc(abs, base)).toBe(abs);
    }
  });

  it("带 `?` / `#` 的不猜（那是 URL 语义，不是文件路径）", () => {
    expect(resolveDocSrc("a.png?raw=1", "/doc")).toBe("a.png?raw=1");
    expect(resolveDocSrc("a.png#top", "/doc")).toBe("a.png#top");
  });
});

/**
 * 端到端：**渲染出来的 `<img src>`** 才是用户真正拿到的东西。 *
 * ⚠️ 快通道里 `assetUrl()` 是恒等变换，所以这里断言的是「解析后的绝对路径」，
 * 不是 `asset://…`。真 Tauri 窗口里那一步只能真机验。
 */
describe("文档图片端到端（renderBubbleMarkdown）", () => {
  it("⭐ 给了 baseDir ⇒ 相对路径被解析成绝对路径", () => {
    const html = renderBubbleMarkdown("![图](img/a.png)", { baseDir: "C:\\doc" });
    expect(html).toContain('src="C:\\doc\\img\\a.png"');
    // 反向：不能还剩一个相对路径（那样 webview 照样 404）
    expect(html).not.toContain('src="img/a.png"');
  });

  it("⚠️ 不给 baseDir ⇒ 输出跟改动前一模一样（气泡那边零影响）", () => {
    const html = renderBubbleMarkdown("![图](img/a.png)");
    expect(html).toContain('src="img/a.png"');
  });

  it("远程图 / data URL 不受 baseDir 影响", () => {
    const remote = renderBubbleMarkdown("![x](https://x.com/a.png)", { baseDir: "C:\\doc" });
    expect(remote).toContain('src="https://x.com/a.png"');
    const data = renderBubbleMarkdown("![x](data:image/png;base64,AAA)", { baseDir: "C:\\doc" });
    expect(data).toContain('src="data:image/png;base64,AAA"');
  });

  /**
   * ⚠️ 这条是**做法**的判据，不是功能的：解析发生在 token 层，
   * 所以代码块里那段 `![]()` 是**字面量**，不会被当成图去拼路径。
   *
   * 如果有人把这件事改成「进 marked 之前用正则替换 md 源」，
   * 这条会红 —— 那个做法会把文档里的示例代码一起改掉。
   */
  it("⚠️ 代码块里的 `![]()` 是字面量，不解析（判据：解析住在 token 层）", () => {
    const html = renderBubbleMarkdown("```md\n![图](img/a.png)\n```", { baseDir: "C:\\doc" });
    expect(html).not.toContain("C:\\doc");
    expect(html).toContain("img/a.png");
  });
});

/**
 * ⭐ **硬证据：拼出来的路径真的指向一个存在的文件**（不是“字符串长得像”）。
 *
 * 上面那些都是拿拼法对拼法 —— 两边都错成一样时它们全绿。
 * 这一条把结果丢回**真文件系统**：在临时目录里按 md 作者的习惯摆一个
 * `img/shot.png`，看 `resolveDocSrc()` 给出的路径能不能 `existsSync`。
 *
 * ⚠️ 它仍然证不到「webview 能不能加载 `asset://`」—— 那是另一条链
 * （`assetUrl` → Tauri 协议），快通道里是恒等变换，只能真机验。
 */
describe("真实文件系统往返", () => {
  it("⭐ 相对路径拼出的绝对路径 = 真文件所在的路径", () => {
    const root = mkdtempSync(join(tmpdir(), "mdimg-"));
    try {
      // 摆一个像模像样的文档目录：demo.md 旁边一个 img/shot.png
      mkdirSync(join(root, "img"));
      // ⚠️ `Uint8Array` 不是 `Buffer` —— 仓库没装 @types/node，`Buffer` 会 TS2580
      writeFileSync(join(root, "img", "shot.png"), new Uint8Array([0x89, 0x50, 0x4e, 0x47]));
      writeFileSync(join(root, "demo.md"), "# demo\n");
      mkdirSync(join(root, "sub"));

      // 三种常见写法都得指向同一个真文件
      for (const rel of ["img/shot.png", "./img/shot.png", "sub/../img/shot.png"]) {
        const abs = resolveDocSrc(rel, root);
        expect(existsSync(abs), `${rel} ⇒ ${abs}`).toBe(true);
      }

      // 反向：不存在的就是不存在（拼法不能“总能找到一个文件”）
      expect(existsSync(resolveDocSrc("img/nope.png", root))).toBe(false);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
