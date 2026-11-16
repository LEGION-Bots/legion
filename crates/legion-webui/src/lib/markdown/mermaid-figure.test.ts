import { describe, it, expect } from "vitest";
import {
  isDangerousAttr,
  DANGEROUS_TAGS,
  shouldContainFit,
  SMART_FIT_MIN_SCALE,
  SMART_FIT_MIN_RATIO,
} from "./mermaid-figure";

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

/**
 * 智能 fit（#568）—— 「差一点点就装下」的图才改成 contain。
 *
 * ## ⚠️ 为什么这组测试不能省
 *
 * 这个判据直接决定了「用户看到的是整图还是裁切」。判错的两种后果都很实：
 *
 * | 判错方向 | 后果 |
 * |---|---|
 * | 太宽（该裁却 contain） | 纵向长图被压成 26%，字看不清（2026-11-14 实控过）|
 * | 太严（该 contain 却裁） | 只超几十 px 的图白丢一半内容 |
 *
 * ## 基准尺寸
 *
 * `343 × 484` 不是拍的：卡片内宽 429（`mermaid-figure.ts` 注释里的实测值）
 * × `bubble.css` 里 svg 的 `width: 80%` = 343；`body` 的 `max-height` 500
 * 减去上下 padding 16 = 484。
 */
describe("shouldContainFit —— 智能 fit 只在「差一点点」时生效", () => {
  const AVAIL_W = 343;
  const AVAIL_H = 484;

  it("⭐ 宽 fit 本来就完整的图，一个像素都不该动", () => {
    // 宽扁流程图 / xychart / 饼图 —— 三张真实典型图
    expect(shouldContainFit(1012, 189, AVAIL_W, AVAIL_H)).toBe(false);
    expect(shouldContainFit(700, 500, AVAIL_W, AVAIL_H)).toBe(false);
    expect(shouldContainFit(610, 450, AVAIL_W, AVAIL_H)).toBe(false);
  });

  it("⭐ 只超一点的图 ⇒ contain（这是 C 策略唯一要救的场景）", () => {
    // 400×650：宽 fit 后 557（超 73px），contain 缩到 74%，相对 0.87
    expect(shouldContainFit(400, 650, AVAIL_W, AVAIL_H)).toBe(true);
    // 400×570：宽 fit 后 489（只超 5px），几乎不缩就能装下
    expect(shouldContainFit(400, 570, AVAIL_W, AVAIL_H)).toBe(true);
  });

  it("⭐ 纵向长图 ⇒ 缩太狠，维持裁切（不许为了完整牺牲可读性）", () => {
    // 360×1263 contain 后只剩 38% —— 字约 5.7px
    expect(shouldContainFit(360, 1263, AVAIL_W, AVAIL_H)).toBe(false);
    // 262×1140 —— 就是 2026-11-14 被压成 26% 的那张
    expect(shouldContainFit(262, 1140, AVAIL_W, AVAIL_H)).toBe(false);
  });

  it("边界：宽 fit 后恰好等于可用高，算「本来就完整」", () => {
    // 343×484 宽 fit 后正好 484
    expect(shouldContainFit(343, 484, AVAIL_W, AVAIL_H)).toBe(false);
    // 亚像素取整也得吃（跟 `updateClipped` 里那个 `+1` 同一判据）
    expect(shouldContainFit(343, 484.5, AVAIL_W, AVAIL_H)).toBe(false);
  });

  it("非法输入一律 false —— 不许因为算不出就瞎 contain", () => {
    expect(shouldContainFit(0, 0, AVAIL_W, AVAIL_H)).toBe(false);
    expect(shouldContainFit(400, 650, 0, AVAIL_H)).toBe(false);
    expect(shouldContainFit(400, 650, AVAIL_W, 0)).toBe(false);
    expect(shouldContainFit(Number.NaN, 650, AVAIL_W, AVAIL_H)).toBe(false);
    expect(shouldContainFit(400, Number.POSITIVE_INFINITY, AVAIL_W, AVAIL_H)).toBe(false);
  });

  it("两个阈值就是判据本身，钉住——改它得先改这条测试", () => {
    expect(SMART_FIT_MIN_SCALE).toBe(0.6);
    expect(SMART_FIT_MIN_RATIO).toBe(0.8);
  });
});
