/**
 * CSP 注入（`lib/workbench/csp.ts`）—— 阶段 1 的硬前提。
 *
 * 守两件事：
 * 1. **声明的域名真进了指令**（真 Excalidraw 的 esm.sh 白名单）；
 * 2. **没声明就走安全默认**（`frame-src 'none'` / `base-uri 'none'` / 不出现外网域名）——
 *    而且域名条目里带 `;` / 引号 / 空格的一律丢掉（注入不了新指令）。
 */

import { describe, expect, it } from "vitest";
import { buildCspContent, sanitizeCspDomains, toSpecPermissions, withCspMeta } from "./csp";

describe("sanitizeCspDomains —— 白名单不是注入口", () => {
  it("放行正常域名（含通配子域 / wss）", () => {
    expect(
      sanitizeCspDomains(["https://esm.sh", "https://*.example.com", "wss://x.test"]),
    ).toEqual(["https://esm.sh", "https://*.example.com", "wss://x.test"]);
  });

  it("带 `;` / 引号 / 空格的条目整条丢掉（别让它们切出新指令）", () => {
    expect(
      sanitizeCspDomains([
        "https://a.test",
        "https://b.test; script-src 'unsafe-eval'",
        "https://c.test'",
        'https://d.test"',
        "https://e.test 'unsafe-inline'",
        "https://f.test\nscript-src x",
        "",
      ]),
    ).toEqual(["https://a.test"]);
  });

  it("不是数组 ⇒ 空（容错，不抛）", () => {
    expect(sanitizeCspDomains(undefined)).toEqual([]);
    expect(sanitizeCspDomains(null)).toEqual([]);
  });
});

describe("buildCspContent —— 照官方 basic-host 的指令表", () => {
  it("声明了 esm.sh ⇒ script/style/connect 都放它，frame/base 仍是 'none'", () => {
    const c = buildCspContent({
      resourceDomains: ["https://esm.sh"],
      connectDomains: ["https://esm.sh"],
    });
    expect(c).toContain("script-src 'self' 'unsafe-inline' 'unsafe-eval' blob: data: https://esm.sh");
    expect(c).toContain("style-src 'self' 'unsafe-inline' blob: data: https://esm.sh");
    expect(c).toContain("connect-src 'self' https://esm.sh");
    expect(c).toContain("frame-src 'none'");
    expect(c).toContain("base-uri 'none'");
    expect(c).toContain("object-src 'none'");
  });

  it("★ 没给 csp ⇒ 不出现任何外网域名（安全默认，不是不限）", () => {
    for (const c of [buildCspContent(), buildCspContent(null), buildCspContent({})]) {
      expect(c).toContain("connect-src 'self'");
      expect(c).toContain("frame-src 'none'");
      expect(c).not.toContain("https://");
    }
  });

  it("frameDomains / baseUriDomains 给了才放行", () => {
    const c = buildCspContent({
      frameDomains: ["https://frame.test"],
      baseUriDomains: ["https://base.test"],
    });
    expect(c).toContain("frame-src https://frame.test");
    expect(c).toContain("base-uri https://base.test");
  });
});

describe("withCspMeta —— 把 CSP meta 摆在文档最前面（紧跟 doctype）", () => {
  const csp = { resourceDomains: ["https://esm.sh"] };

  it("紧跟 <!doctype> 之后、在 <html> 之前（不依赖 server 怎么写 <head>）", () => {
    const html = "<!doctype html><html><head><title>x</title></head><body></body></html>";
    const out = withCspMeta(html, csp);
    const meta = '<meta http-equiv="Content-Security-Policy" content="';
    expect(out.startsWith(`<!doctype html>${meta}`)).toBe(true);
    expect(out.indexOf("Content-Security-Policy")).toBeLessThan(out.indexOf("<html>"));
    expect(out).toContain("https://esm.sh");
    expect(out).toContain("<title>x</title>"); // 内容不丢
  });

  it("没有 doctype ⇒ 放最前面（内容不丢）", () => {
    const out = withCspMeta("<div>hi</div>", csp);
    expect(out.startsWith('<meta http-equiv="Content-Security-Policy"')).toBe(true);
    expect(out).toContain("<div>hi</div>");
  });

  it("⚠️ 对方开头写 <!-- <head> --> 骗不过去（meta 在最前面，不是注进注释里）", () => {
    const out = withCspMeta("<!-- <head> --><html><head><script>1</script></head></html>", csp);
    expect(out.startsWith('<meta http-equiv="Content-Security-Policy"')).toBe(true);
  });
});

describe("toSpecPermissions —— 布尔形态 → 规范的 { key: {} }", () => {
  it("clipboardWrite: true ⇒ { clipboardWrite: {} }", () => {
    expect(toSpecPermissions({ clipboardWrite: true })).toEqual({ clipboardWrite: {} });
  });

  it("全 false / null ⇒ undefined（别让沙箱按「有权限」设 allow）", () => {
    expect(toSpecPermissions({})).toBeUndefined();
    expect(
      toSpecPermissions({ camera: false, microphone: false, geolocation: false, clipboardWrite: false }),
    ).toBeUndefined();
    expect(toSpecPermissions(null)).toBeUndefined();
  });
});
