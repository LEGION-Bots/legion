import { describe, it, expect } from "vitest";
import { isDangerousAttr, DANGEROUS_TAGS } from "./mermaid-figure";

/**
 * 图解的内联方案——安全判据。
 *
 * ## ⚠️ 为什么这组测试重要
 *
 * 2026-11-14 之前，mermaid 的 SVG 是塞进 `iframe sandbox=""` 里的 ——
 * 那是一层**浏览器级隔离**，就算内容有问题也跑不出来。
 *
 * 之后真机上 iframe 不显示（见 `inlineSvg` 的事故记录），改成**内联进主文档**。
 * 隔离没了 ⇒ **这组判据成了唯一的安全防线**。
 *
 * ⚠️ 这里**只测纯逻辑**（`isDangerousAttr` / 标签名单）——
 *    因为 vitest 环境没有 DOM，`sanitizeSvg` 本身跑不了。
 *    ⇒ 这是「测得到的部分先钉死」，剩下靠真机验。
 */
describe("isDangerousAttr —— 哪些属性必须剥掉", () => {
  it("⭐ 所有 on* 事件处理器都要剥（内联后它们直接在主文档执行）", () => {
    for (const name of [
      "onclick",
      "onload",
      "onerror",
      "onmouseover",
      "onbegin",
      "onanimationstart",
      "ONCLICK", // 大小写
    ]) {
      expect(isDangerousAttr(name, "doSomething()")).toBe(true);
    }
  });

  it("⭐ javascript: URL 要剥（href / xlink:href / src 三处都算）", () => {
    expect(isDangerousAttr("href", "javascript:alert(1)")).toBe(true);
    expect(isDangerousAttr("xlink:href", "javascript:alert(1)")).toBe(true);
    expect(isDangerousAttr("src", "javascript:void(0)")).toBe(true);
    // ⚠️ 前导空白不能绕过
    expect(isDangerousAttr("href", "  javascript:alert(1)")).toBe(true);
    // ⚠️ 大小写不能绕过
    expect(isDangerousAttr("href", "JaVaScRiPt:alert(1)")).toBe(true);
  });

  it("vbscript: 和 data:text/html 也要剥", () => {
    expect(isDangerousAttr("href", "vbscript:msgbox")).toBe(true);
    expect(isDangerousAttr("src", "data:text/html,<script>x</script>")).toBe(true);
  });

  /**
   * ⚠️ **不能误伤** —— 这条比上面几条更容易造成真 bug。
   *
   * `data:image/svg+xml` 是 mermaid 嵌图标可能用的；
   * `href="#id"` 是 SVG 内部引用（箭头 marker 用的就是 `url(#...)`）；
   * 正常几何属性更是一个都不能碰。
   */
  it("⭐ 不误伤：data:image / 相对路径 / 内部引用 / 几何属性", () => {
    // 图片数据（不是可执行的）
    expect(isDangerousAttr("href", "data:image/svg+xml;base64,AAA")).toBe(false);
    expect(isDangerousAttr("href", "data:image/png;base64,AAA")).toBe(false);
    // 内部引用 —— mermaid 的箭头 marker 全靠它
    expect(isDangerousAttr("href", "#arrow-marker")).toBe(false);
    expect(isDangerousAttr("xlink:href", "#m1")).toBe(false);
    // 正常 URL
    expect(isDangerousAttr("href", "https://example.com")).toBe(false);
    // 几何属性
    for (const a of ["x", "y", "width", "height", "d", "fill", "stroke", "viewBox"]) {
      expect(isDangerousAttr(a, "0")).toBe(false);
    }
  });
});

describe("DANGEROUS_TAGS —— 哪些整个标签都删", () => {
  it("挡住能执行/能加载的标签", () => {
    const need = ["script", "iframe", "object", "embed"];
    for (const t of need) expect(DANGEROUS_TAGS as readonly string[]).toContain(t);
  });

  /**
   * ⚠️ **`foreignObject` 绝对不能在这个名单里**。
   *
   * mermaid 把节点文字放在 `<foreignObject><div>…</div></foreignObject>` 里 ——
   * 删了它，所有卡片的文字就全没了（图还在，但一个字都看不见）。
   * 我们只删它内部的 `<script>`（那是 `script` 标签，已被上面覆盖）。
   */
  it("⭐ foreignObject 不能删（mermaid 的节点文字全在它里面）", () => {
    expect(DANGEROUS_TAGS as readonly string[]).not.toContain("foreignObject");
  });

  it("svg / g / path / text / marker 这些结构标签也不能删", () => {
    for (const t of ["svg", "g", "path", "text", "marker", "defs", "rect", "style"]) {
      expect(DANGEROUS_TAGS as readonly string[]).not.toContain(t);
    }
  });
});
