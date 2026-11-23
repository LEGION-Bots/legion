import { describe, expect, it } from "vitest";
import {
  BRIDGE_MARKER,
  DOC_IFRAME_SANDBOX,
  injectSelectionBridge,
  isHtmlPath,
  parseBridgeMessage,
  toolbarAt,
  SEL_BAR_HALF,
} from "./html";

/**
 * HTML 预览的选区桥 —— 判据全在这里。
 *
 * ⚠️ 这里测的是**纯函数**，不是「iframe 里真选中一段能不能弹按钮」。
 * 后者要真 DOM + 真跨源 iframe，走快通道（vite dev + 浏览器）手验，
 * PR 里贴读数。**别在这里假装覆盖了那条。**
 */

const html = (body: string) => `<!doctype html><html><body>${body}</body></html>`;

describe("injectSelectionBridge —— 把桥塞进报告里", () => {
  it("插在最后一个 </body> 前面（内容一个字不动）", () => {
    const out = injectSelectionBridge(html("<h1>报告</h1>"));
    expect(out).toContain("<h1>报告</h1>");
    expect(out.indexOf(BRIDGE_MARKER)).toBeLessThan(out.toLowerCase().lastIndexOf("</body>"));
    expect(out.indexOf(BRIDGE_MARKER)).toBeGreaterThan(out.indexOf("<h1>报告</h1>"));
  });

  it("大写 </BODY> 也认（浏览器不挑，我们也不该挑）", () => {
    const out = injectSelectionBridge("<html><BODY>正文</BODY></HTML>");
    expect(out.indexOf(BRIDGE_MARKER)).toBeLessThan(out.toUpperCase().lastIndexOf("</BODY>"));
  });

  it("有多个 </body> 时插最后一个（前面那个可能在注释 / 字符串里）", () => {
    const src = "<body>A</body><script>var s = '</body>';</script><body>B</body>";
    const out = injectSelectionBridge(src);
    expect(out.indexOf(BRIDGE_MARKER)).toBeGreaterThan(out.lastIndexOf("<body>B"));
  });

  it("没有 body 就追加到末尾（片段 / 极简 HTML）", () => {
    const out = injectSelectionBridge("<p>只有一段</p>");
    expect(out.startsWith("<p>只有一段</p>")).toBe(true);
    expect(out).toContain(BRIDGE_MARKER);
  });

  it("⭐ 幂等：调两次 == 调一次（否则一次选中会发两条消息、工具栏闪）", () => {
    const once = injectSelectionBridge(html("x"));
    const twice = injectSelectionBridge(once);
    expect(twice).toBe(once);
    expect(twice.split(BRIDGE_MARKER).length - 1).toBe(1);
  });
});

describe("parseBridgeMessage —— 父窗口只认自己那道消息", () => {
  const ok = { __legion: BRIDGE_MARKER, text: "选中的一段", rect: { left: 1, top: 2, width: 3, height: 4 } };

  it("形状对 ⇒ 拿到文本 + 矩形", () => {
    expect(parseBridgeMessage(ok)).toEqual({
      text: "选中的一段",
      rect: { left: 1, top: 2, width: 3, height: 4 },
    });
  });

  it("负向：不是我们的消息一律 null（报告自己也可能 postMessage）", () => {
    expect(parseBridgeMessage({ __legion: "别的", text: "x" })).toBeNull();
    expect(parseBridgeMessage({ type: "ui/message", text: "x" })).toBeNull();
    expect(parseBridgeMessage("字符串")).toBeNull();
    expect(parseBridgeMessage(null)).toBeNull();
    expect(parseBridgeMessage(undefined)).toBeNull();
  });

  it("text 不是字符串 ⇒ null（形状不对，不是「没选中」）", () => {
    expect(parseBridgeMessage({ __legion: BRIDGE_MARKER, text: 42 })).toBeNull();
  });

  it("⭐ 空白 ⇒ `{text: \"\"}`（**取消选区**，调用方据此收工具栏；不是 null）", () => {
    expect(parseBridgeMessage({ __legion: BRIDGE_MARKER, text: "   \n\t " })).toEqual({
      text: "",
      rect: null,
    });
  });

  it("rect 缺 / 形状不对 ⇒ 只丢矩形，**不丢文本**（浮层退到默认位置）", () => {
    const noRect = parseBridgeMessage({ __legion: BRIDGE_MARKER, text: "a" });
    expect(noRect).toEqual({ text: "a", rect: null });

    const bad = parseBridgeMessage({
      __legion: BRIDGE_MARKER,
      text: "a",
      rect: { left: 1, top: Number.NaN, width: 3, height: 4 },
    });
    expect(bad).toEqual({ text: "a", rect: null });
  });

  it("首尾空白**不裁**（裁了就改了用户选中的原文）", () => {
    const r = parseBridgeMessage({ __legion: BRIDGE_MARKER, text: "  前面有空格" });
    expect(r?.text).toBe("  前面有空格");
  });
});

describe("toolbarAt —— 浮层落点（夹住 + 翻转）", () => {
  it("正常情况：落在选区上方、水平居中在选区", () => {
    const p = toolbarAt({ left: 100, top: 200, width: 80, height: 20 }, 600);
    expect(p).toEqual({ x: 140, y: 200, below: false });
  });

  it("顶部空间不够 ⇒ 翻到选区下方", () => {
    const p = toolbarAt({ left: 100, top: 10, width: 80, height: 20 }, 600);
    expect(p.below).toBe(true);
    expect(p.y).toBe(30); // 选区底边
  });

  it("⭐ 横向夹住：贴左边 / 贴右边都不会被裁一半", () => {
    expect(toolbarAt({ left: 0, top: 200, width: 4, height: 20 }, 600).x).toBe(SEL_BAR_HALF);
    expect(toolbarAt({ left: 596, top: 200, width: 4, height: 20 }, 600).x).toBe(600 - SEL_BAR_HALF);
  });

  it("容器比工具栏还窄 ⇒ 夹到半宽（不返回负数）", () => {
    expect(toolbarAt({ left: 10, top: 200, width: 4, height: 20 }, 40).x).toBe(SEL_BAR_HALF);
  });

  it("量不到矩形 ⇒ 顶部居中朝下，**不猜坐标**", () => {
    expect(toolbarAt(null, 600)).toEqual({ x: 300, y: 8, below: true });
  });

  it("容器宽还没量到（0）⇒ 不做横向夹，别夹成负数", () => {
    const p = toolbarAt({ left: 100, top: 200, width: 80, height: 20 }, 0);
    expect(p.x).toBe(140);
  });
});

describe("DOC_IFRAME_SANDBOX —— 红哨兵", () => {
  it("⭐ 绝不许带 allow-same-origin（跟 allow-scripts 一起给 = 报告能读 legion 的 DOM / localStorage）", () => {
    expect(DOC_IFRAME_SANDBOX).not.toContain("allow-same-origin");
  });

  it("要 allow-scripts（桥脚本自己得跑）", () => {
    expect(DOC_IFRAME_SANDBOX).toContain("allow-scripts");
  });
});

describe("isHtmlPath —— 只认扩展名", () => {
  it("html / htm 大小写都算", () => {
    expect(isHtmlPath("/tmp/report.html")).toBe(true);
    expect(isHtmlPath("/tmp/REPORT.HTM")).toBe(true);
    expect(isHtmlPath("  /tmp/a.Html  ")).toBe(true);
  });

  it("负向：别的一律不算（包括 html 结尾但不是扩展名的）", () => {
    expect(isHtmlPath("/tmp/a.pdf")).toBe(false);
    expect(isHtmlPath("/tmp/a.html.bak")).toBe(false);
    expect(isHtmlPath("/tmp/htm")).toBe(false);
    expect(isHtmlPath("")).toBe(false);
  });
});
