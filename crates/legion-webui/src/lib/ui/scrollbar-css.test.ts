// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node）
import { readdirSync, readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * 全局滚动条规约（issue #880）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 先读这段：为什么必须有这条测试
 * ══════════════════════════════════════════════════════════════
 *
 * 这个坑的可怕之处是**它不会红**。整个仓库曾经这么写着：
 *
 * ```css
 * .scroll {
 *   scrollbar-width: thin;                              ← 标准属性
 *   scrollbar-color: var(--border-strong) transparent;  ← 标准属性
 * }
 * .scroll::-webkit-scrollbar { width: 8px; }            ← 伪元素
 * ```
 *
 * 读代码的人（包括我）看到 `::-webkit-scrollbar { width: 8px }` 会以为
 * 「细滚动条已经做好了」。但规范里**标准属性优先于伪元素**：只要写了
 * `scrollbar-width` 或 `scrollbar-color` 中任意一个，整段伪元素就被忽略。
 *
 * 实测（Chromium，量 `offsetWidth - clientWidth`）：
 *
 * | 组合 | 占宽 |
 * |---|---|
 * | 只写伪元素 | 10px（8 + 2px 边框） |
 * | 伪元素 + `scrollbar-color` | 2px ← 伪元素整段失效 |
 * | 伪元素 + `scrollbar-width` | 2px ← 伪元素整段失效 |
 *
 * ⇒ **两个都是杀手，不是只有 `thin`。** 这就是为什么下面第 2 组断言
 * 要同时禁止这两条属性，而不是只盯 `thin`。
 *
 * 而且它坏得没有声音：macOS 原生滚动条是 overlay（不占位、平时隐形），
 * 所以「伪元素失效」在 mac 上**看起来完全正常**。只有 Windows 一开
 * 「始终显示滚动条」才暴露 —— 一条带 ▲ 箭头按钮的原生灰条。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 剥注释这一步不是洁癖，是这个测试能不能成立的前提
 * ══════════════════════════════════════════════════════════════
 *
 * `app.css` 里那段说明文字**本身就写着 `scrollbar-width` / `scrollbar-color`
 * 这几个词**（就在讲它们为什么有害）。不剥注释，第 2 组断言会匹配到注释、
 * 于是无论代码写得多对都恒红 —— 反过来，如果有人把「禁止」写成「允许」的
 * 宽松正则，又会恒绿。
 *
 * 所以：**先剥 `/* ... *\/`，再断言**，并且第一条用例先证明「真的读到规则了」。
 */

const cssPath = fileURLToPath(new URL("../../app.css", import.meta.url));
const raw = readFileSync(cssPath, "utf8");

/** 剥掉所有 CSS 注释 —— 见文件头第二节。 */
const css = raw.replace(/\/\*[\s\S]*?\*\//g, "");

/**
 * 把 CSS 拆成 `{ 选择器表, 声明块 }` 的列表。
 *
 * ⚠️ **别用「正则匹配一整段」代替它** —— 第一版就是这么写的：
 * `.no-scrollbar\s*\{[^}]*scrollbar-width` 看着很合理，但实际 CSS 是
 * **分组选择器**（`.no-scrollbar,\n.scrollbar-none { ... }`），类名后面跟着
 * 逗号而不是 `{`，于是无论代码多正确都恒红。
 * 而 `@media` 块里还有嵌套，所以这里按花括号配对，不按行扫。
 */
function rules(cssText: string): { selectors: string[]; body: string }[] {
  const out: { selectors: string[]; body: string }[] = [];
  const re = /([^{}]*)\{([^{}]*)\}/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(cssText))) {
    const selectors = m[1]
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    if (selectors.length) out.push({ selectors, body: m[2] });
  }
  return out;
}

/** 找「选择器里有这个类的普通规则」（排除 `::-webkit-scrollbar` 那种伪元素尾巴）。 */
function ruleForClass(list: ReturnType<typeof rules>, cls: string) {
  return list.filter((r) => r.selectors.includes(cls));
}

/** 找「选择器以 `<cls>::<pseudo>` 结尾」的伪元素规则。 */
function ruleForPseudo(list: ReturnType<typeof rules>, cls: string, pseudo: string) {
  return list.filter((r) => r.selectors.some((s) => s === `${cls}::${pseudo}`));
}

describe("app.css 里的滚动条规约", () => {
  it("真的读到了 app.css（防止全绿但什么都没测）", () => {
    expect(raw.length).toBeGreaterThan(1000);
    expect(css.length).toBeGreaterThan(1000);
    // 注释确实被剥掉了：原文里有说明文字，剥完就没了
    expect(css.length).toBeLessThan(raw.length);
  });

  describe("① 全局伪元素规则存在，且是**裸**选择器", () => {
    it("`::-webkit-scrollbar` 不带任何前缀，宽 8px", () => {
      // 行首（或紧跟 }）出现，说明前面没有 `.scroll` 之类的前缀
      const m = css.match(/(?:^|\n)\s*::-webkit-scrollbar\s*\{([^}]*)\}/);
      expect(m, "找不到裸的 ::-webkit-scrollbar 规则").not.toBeNull();
      expect(m![1]).toMatch(/width:\s*8px/);
    });

    it("`::-webkit-scrollbar-button` 显式归零（Windows 的 ▲ 箭头）", () => {
      const m = css.match(/(?:^|\n)\s*::-webkit-scrollbar-button\s*\{([^}]*)\}/);
      expect(m, "找不到 ::-webkit-scrollbar-button —— Windows 上会冒出箭头按钮").not.toBeNull();
      expect(m![1]).toMatch(/display:\s*none/);
    });

    it("thumb 有圆角、跟随主题", () => {
      const m = css.match(/::-webkit-scrollbar-thumb\s*\{([^}]*)\}/);
      expect(m).not.toBeNull();
      expect(m![1]).toMatch(/border-radius:\s*4px/);
      expect(m![1]).toMatch(/background:\s*var\(--border-strong\)/);
    });

    it("track / corner 透明（不留白底灰框）", () => {
      expect(css).toMatch(/::-webkit-scrollbar-track\s*\{[^}]*background:\s*transparent/);
      expect(css).toMatch(/::-webkit-scrollbar-corner\s*\{[^}]*background:\s*transparent/);
    });
  });

  describe("② 一条标准属性都不许留（它们会把伪元素整段打死）", () => {
    it("`scrollbar-color` 出现 0 次", () => {
      expect(css).not.toMatch(/scrollbar-color\s*:/);
    });

    it("`scrollbar-width` 只允许 `none`（隐藏用），不许 `thin` / `auto`", () => {
      const vals = [...css.matchAll(/scrollbar-width\s*:\s*([a-z]+)/g)].map((m) => m[1]);
      // `.no-scrollbar` / `.scrollbar-none` 那组是**隐藏**滚动条，用 none 是对的
      expect(vals.every((v) => v === "none"), `不允许的 scrollbar-width: ${vals.join(", ")}`).toBe(true);
    });

    it("`.scroll` 块里没有任何 scrollbar 属性", () => {
      const m = css.match(/\.scroll\s*\{([^}]*)\}/);
      expect(m, "找不到 .scroll 规则").not.toBeNull();
      expect(m![1]).not.toMatch(/scrollbar/);
      // 它现在还该干的事：让内容能滚
      expect(m![1]).toMatch(/overflow:\s*auto/);
    });
  });

  describe("③ 两个「幽灵类」现在有定义了", () => {
    // 调用方早就写着这两个类名，但此前全仓零定义 —— 挂上去等于没挂。
    const list = rules(css);

    for (const cls of [".no-scrollbar", ".scrollbar-none"]) {
      it(`${cls} 声明 scrollbar-width: none`, () => {
        const found = ruleForClass(list, cls);
        expect(found.length, `找不到 ${cls} 的规则`).toBeGreaterThan(0);
        expect(
          found.some((r) => /scrollbar-width:\s*none/.test(r.body)),
          found.map((r) => r.body).join(" | "),
        ).toBe(true);
      });

      it(`${cls}::-webkit-scrollbar 是 display: none`, () => {
        const found = ruleForPseudo(list, cls, "-webkit-scrollbar");
        expect(found.length, `找不到 ${cls}::-webkit-scrollbar`).toBeGreaterThan(0);
        expect(found.some((r) => /display:\s*none/.test(r.body))).toBe(true);
      });
    }
  });

  describe("④ 全仓再扫一遍（不只 app.css）", () => {
    // ⚠️ 只守 app.css 不够 —— 谁在某个 .svelte 的 `<style>` 里写一句
    // `scrollbar-width: thin`，那个容器就又退回原生，而本文件上面的断言照样绿。
    // 所以把 `src/` 下所有 .css / .svelte 都扫一遍。
    const srcRoot = fileURLToPath(new URL("../..", import.meta.url));

    /** 递归收集文件（不跟随 node_modules）。 */
    function walk(dir: string, acc: string[] = []): string[] {
      for (const ent of readdirSync(dir, { withFileTypes: true })) {
        const p = `${dir}/${ent.name}`;
        if (ent.isDirectory()) {
          if (ent.name === "node_modules" || ent.name.startsWith(".")) continue;
          walk(p, acc);
        } else if (/\.(css|svelte)$/.test(ent.name)) {
          acc.push(p);
        }
      }
      return acc;
    }

    const files = walk(srcRoot);

    it(`真的找到了样式文件（${files.length} 个）`, () => {
      // 防止 walk 写错、返回空数组 → 下面两条循环恒绿
      expect(files.length).toBeGreaterThan(50);
      expect(files.some((f) => f.endsWith("app.css"))).toBe(true);
      expect(files.some((f) => f.endsWith(".svelte"))).toBe(true);
    });

    it("没有任何文件声明 `scrollbar-color`", () => {
      const bad = files.filter((f) =>
        // 先剥注释：注释里会提到这个属性名（就是本文件在干的事）
        /scrollbar-color\s*:/.test(readFileSync(f, "utf8").replace(/\/\*[\s\S]*?\*\//g, "")),
      );
      expect(bad, `这些文件写了 scrollbar-color，会把伪元素规则打死：\n${bad.join("\n")}`).toEqual([]);
    });

    it("`scrollbar-width` 只允许 `none`，不许 `thin` / `auto`", () => {
      const bad: string[] = [];
      for (const f of files) {
        const text = readFileSync(f, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
        for (const m of text.matchAll(/scrollbar-width\s*:\s*([a-z]+)/g)) {
          if (m[1] !== "none") bad.push(`${f}: scrollbar-width: ${m[1]}`);
        }
      }
      expect(bad, `这些地方会让滚动条退回原生：\n${bad.join("\n")}`).toEqual([]);
    });
  });
});
