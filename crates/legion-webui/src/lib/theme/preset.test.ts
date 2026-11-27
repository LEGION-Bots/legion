// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node，
// 跟 src/lib/ui/scrollbar-css.test.ts 同一处理）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  applyToRoot,
  buildRegistryItem,
  clearFromRoot,
  collectFromCss,
  formatCssBlock,
  joinLightDark,
  parsePreset,
  splitLightDark,
  STANDARD_COLOR_TOKENS,
  type StyleRoot,
} from "./preset";

/** 记录 inline style 的假根元素（不必真 DOM） */
function fakeRoot(): StyleRoot & { props: Record<string, string> } {
  const props: Record<string, string> = {};
  return {
    props,
    style: {
      setProperty: (n, v) => void (props[n] = v),
      removeProperty: (n) => void delete props[n],
    },
  };
}

describe("splitLightDark —— 拆 light-dark()", () => {
  it("⭐ 值里带逗号（rgba）也要拆对 —— 按括号深度切，不能 split(',')", () => {
    // 这条是 `--brand-soft` 的真实形状：简单 split(',') 会切成 4 段
    expect(splitLightDark("light-dark(rgba(156, 100, 0, 0.12), rgba(245, 165, 36, 0.14))")).toEqual({
      light: "rgba(156, 100, 0, 0.12)",
      dark: "rgba(245, 165, 36, 0.14)",
    });
  });

  it("oklch 带空格也认", () => {
    expect(splitLightDark("light-dark(oklch(1 0 0), oklch(0.145 0 0))")).toEqual({
      light: "oklch(1 0 0)",
      dark: "oklch(0.145 0 0)",
    });
  });

  it("十六进制（我们品牌色的真实形状）", () => {
    expect(splitLightDark("light-dark(#9c6400, #f5a524)")).toEqual({
      light: "#9c6400",
      dark: "#f5a524",
    });
  });

  it("⚠️ 认不出就返回 null，不猜", () => {
    expect(splitLightDark("oklch(0.145 0 0)")).toBeNull(); // 裸值（.dark 那层）
    expect(splitLightDark("var(--primary)")).toBeNull(); // 派生引用
    expect(splitLightDark("color-mix(in oklch, var(--primary), black 20%)")).toBeNull();
    expect(splitLightDark("light-dark(#fff)")).toBeNull(); // 只有一个值
    expect(splitLightDark("light-dark(#fff, )")).toBeNull(); // 空半边
    expect(splitLightDark("light-dark(#fff, #000")).toBeNull(); // 没闭合
    expect(splitLightDark("")).toBeNull();
  });

  it("split ∘ join = 恒等（往返不丢信息）", () => {
    const pair = { light: "rgba(1, 2, 3, 0.5)", dark: "#abcdef" };
    expect(splitLightDark(joinLightDark(pair))).toEqual(pair);
  });
});

describe("collectFromCss —— 从 CSS 文本收集主题槽", () => {
  // 真实形状：:root 用 light-dark()，.dark 那层用裸值
  const TAILWIND = `
    :root {
      --radius: 0.625rem;
      --background: light-dark(oklch(1 0 0), oklch(0.145 0 0));
      --border: light-dark(oklch(0.922 0 0), oklch(1 0 0 / 10%));
      --sidebar-primary: var(--primary);
    }
    .dark, :root[data-theme="dark"] {
      --background: oklch(0.145 0 0);
      --border: oklch(1 0 0 / 10%);
    }
    :root[data-theme="light"] {
      --background: oklch(1 0 0);
    }
  `;
  const APP = `
    :root {
      --primary: light-dark(#9c6400, #f5a524);
      --brand-soft: light-dark(rgba(156, 100, 0, 0.12), rgba(245, 165, 36, 0.14));
      --primary-hover: color-mix(in oklch, var(--primary), black 20%);
    }
  `;

  it("⭐ 只收 light-dark() 形式 —— .dark 那层的裸值不会污染浅色值", () => {
    const got = collectFromCss([APP, TAILWIND]);
    // 若把裸值也收进来，浅色会变成 oklch(0.145 0 0)（深色值），这是最恶心的静默错
    expect(got.pairs.background).toEqual({ light: "oklch(1 0 0)", dark: "oklch(0.145 0 0)" });
  });

  it("带逗号的 rgba 槽完整保留", () => {
    const got = collectFromCss([APP]);
    // 扩展族不在白名单 ⇒ 不收集（用 toHaveProperty 而不是取属性：白名单外的键
    // 在类型上根本不存在，能直接取到反而是类型漏了）
    expect(got.pairs).not.toHaveProperty("brand");
    expect(got.pairs.primary).toEqual({ light: "#9c6400", dark: "#f5a524" });
  });

  it("派生值（var / color-mix）跳过", () => {
    const got = collectFromCss([TAILWIND]);
    expect(got.pairs["sidebar-primary"]).toBeUndefined();
  });

  it("单值槽 radius 单独收（它不是颜色、没有两档）", () => {
    expect(collectFromCss([TAILWIND]).singles.radius).toBe("0.625rem");
  });

  it("先到先得：品牌色以 app.css 那份为准", () => {
    const later = `:root { --primary: light-dark(#ff0000, #00ff00); }`;
    expect(collectFromCss([APP, later]).pairs.primary).toEqual({
      light: "#9c6400",
      dark: "#f5a524",
    });
  });

  it("CSS 注释里的假声明不会被当成真声明", () => {
    // 我们文件里注释密度极高，注释里常出现 `--accent-soft` 这种历史名
    const withComment = `
      :root {
        /* 以前叫 --brand-soft: light-dark(#111, #222); 现在改名了 */
        --border: light-dark(#e2e2e7, #232329);
      }
    `;
    const got = collectFromCss([withComment]);
    expect(got.pairs.border).toEqual({ light: "#e2e2e7", dark: "#232329" });
  });

  it("⭐ 注释里有冒号但**没分号**时，不许吞掉后面那条真声明（2026-11-27 真踩过）", () => {
    // 真实形状（app.css 第 52-56 行）：注释里引了一句代码样例，样例带冒号、
    // 但整条注释**没有分号**收尾。旧实现会从注释里起跑，把真声明
    // `--accent: light-dark(...)` 整条吞进上一个匹配的 value ⇒ `--accent` 静默丢失。
    // 上面那条测试为什么没抓到：它注释里的假声明**自己带分号**，正好收尾 —— 测了个假形状。
    const css = `
      :root {
        /* ⚠️ 不再需要 \`--color-accent: var(--hover)\` 那道旁路。 */
        --accent: light-dark(#eef0f4, #23232b);
      }
    `;
    expect(collectFromCss([css]).pairs.accent).toEqual({ light: "#eef0f4", dark: "#23232b" });
  });

  it("⭐ 回归：真读磁盘上的 app.css + tailwind.css，31 个白名单槽里只有 2 个派生值缺（这条最拦得住脱节）", () => {
    // 上面那些用的是手写片段 —— 片段能绿不代表真文件能跑。
    // 2026-11-27 就是这回事：手写片段全绿，真文件里 --accent 静默丢失。
    const appCss = readFileSync(new URL("../../app.css", import.meta.url), "utf8");
    const tailwindCss = readFileSync(new URL("../../tailwind.css", import.meta.url), "utf8");
    const got = collectFromCss([appCss, tailwindCss]);

    // 品牌色必须收得到（不是 shadcn 默认 neutral）
    expect(got.pairs.primary).toEqual({ light: "#9c6400", dark: "#f5a524" });
    // 悬停底 —— 就是当初被注释吞掉的那个
    expect(got.pairs.accent).toEqual({ light: "#eef0f4", dark: "#23232b" });
    // 单值槽
    expect(got.singles.radius).toBe("0.625rem");

    // 完整的只有这两个派生值缺（var() 引用）—— 其他都得到
    const missing = STANDARD_COLOR_TOKENS.filter((t) => got.pairs[t] === undefined);
    expect(missing.sort()).toEqual(["sidebar-primary", "sidebar-primary-foreground"]);
  });
});

describe("buildRegistryItem —— 导出", () => {
  const theme = collectFromCss([
    `:root {
       --primary: light-dark(#9c6400, #f5a524);
       --border: light-dark(#e2e2e7, #232329);
       --radius: 0.625rem;
     }`,
  ]);

  it("输出 registry:theme 形状，light/dark 分摊", () => {
    const item = buildRegistryItem(theme, { name: "legion-amber" });
    expect(item.type).toBe("registry:theme");
    expect(item.name).toBe("legion-amber");
    expect(item.cssVars.light.primary).toBe("#9c6400");
    expect(item.cssVars.dark.primary).toBe("#f5a524");
    expect(item.cssVars.theme?.radius).toBe("0.625rem");
  });

  it("键顺序按白名单（不是对象插入顺序）⇒ 导出文件 diff 稳定", () => {
    const keys = Object.keys(buildRegistryItem(theme).cssVars.light);
    const order = STANDARD_COLOR_TOKENS.filter((t) => (keys as string[]).includes(t));
    expect(keys).toEqual(order);
  });

  it("⚠️ 导出里绝不出现扩展族（shadcn 不认，写了反而不对称）", () => {
    const withBrand = collectFromCss([
      `:root { --primary: light-dark(#a, #b); --brand-soft: light-dark(#c, #d); }`,
    ]);
    const json = JSON.stringify(buildRegistryItem(withBrand));
    expect(json).not.toContain("brand");
  });

  it("导出 → 导入 往返不丢", () => {
    const back = parsePreset(buildRegistryItem(theme));
    expect(back.ok).toBe(true);
    if (!back.ok) return;
    expect(back.theme.pairs.primary).toEqual({ light: "#9c6400", dark: "#f5a524" });
    expect(back.theme.singles.radius).toBe("0.625rem");
  });
});

describe("parsePreset —— 导入（三态）", () => {
  it("完整 registry item 能认", () => {
    const r = parsePreset({
      type: "registry:theme",
      cssVars: { light: { primary: "#111" }, dark: { primary: "#eee" } },
    });
    expect(r.ok).toBe(true);
    if (r.ok) expect(r.theme.pairs.primary).toEqual({ light: "#111", dark: "#eee" });
  });

  it("裸 {light, dark} 也能认（用户手写的）", () => {
    const r = parsePreset({ light: { border: "#222" }, dark: { border: "#333" } });
    expect(r.ok).toBe(true);
    if (r.ok) expect(r.theme.pairs.border).toEqual({ light: "#222", dark: "#333" });
  });

  it("JSON 文本（用户粘贴）也能认", () => {
    const r = parsePreset(`{"light":{"ring":"#444"},"dark":{"ring":"#555"}}`);
    expect(r.ok).toBe(true);
  });

  it("坏 JSON ⇒ reason=shape（跟『形状对但没槽』要分开）", () => {
    const r = parsePreset("{oops");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toBe("shape");
  });

  it("形状对但一个标准槽都没有 ⇒ reason=no-standard-tokens", () => {
    const r = parsePreset({ light: { brandSoft: "#1", brandLine: "#2" }, dark: {} });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toBe("no-standard-tokens");
  });

  it("⭐ 扩展族被忽略，且如实报告进 ignored（issue 第 3 条）", () => {
    const r = parsePreset({
      cssVars: {
        light: { primary: "#111", "brand-soft": "#c" },
        dark: { primary: "#eee", "brand-soft": "#d" },
      },
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.theme.pairs.primary).toEqual({ light: "#111", dark: "#eee" });
    // 关键：扩展族绝不能进 pairs（否则一次导入就把 50 处冲掉）
    expect(r.theme.pairs).not.toHaveProperty("brand-soft");
    expect(r.ignored).toContain("brand-soft");
  });

  it("⭐ 只给了一边（只有 light）⇒ 该槽跳过并记账，不硬凑", () => {
    const r = parsePreset({ cssVars: { light: { border: "#111" }, dark: {} } });
    expect(r.ok).toBe(false); // 一个完整槽都没有
    if (!r.ok) {
      expect(r.reason).toBe("no-standard-tokens");
    }
  });

  it("半边缺失但另一个槽完整 ⇒ 缺的那个进 ignored", () => {
    const r = parsePreset({
      cssVars: { light: { border: "#111", ring: "#222" }, dark: { ring: "#333" } },
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.theme.pairs.ring).toEqual({ light: "#222", dark: "#333" });
    expect(r.theme.pairs.border).toBeUndefined();
    expect(r.ignored).toContain("border");
  });

  it("⚠️ 负向注入：值里带 ;{} 的拒绝（我们要把它拼进 CSS）", () => {
    const r = parsePreset({
      cssVars: {
        light: { border: "red; } body { display: none", ring: "#222" },
        dark: { border: "#000", ring: "#333" },
      },
    });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.theme.pairs.border).toBeUndefined(); // 恶意值没被采纳
    expect(r.theme.pairs.ring).toEqual({ light: "#222", dark: "#333" }); // 好值照收
    expect(r.ignored).toContain("border");
  });

  it("空值 / 非字符串不采纳", () => {
    const r = parsePreset({
      cssVars: { light: { border: "", ring: 123 }, dark: { border: "#000", ring: "#333" } },
    });
    expect(r.ok).toBe(false);
  });
});

describe("applyToRoot / clearFromRoot —— 运行时落地", () => {
  const theme = collectFromCss([
    `:root { --primary: light-dark(#9c6400, #f5a524); --radius: 0.625rem; }`,
  ]);

  it("⭐ 写成 light-dark(...) 一整个 —— 不是分成两档（否则要靠 data-theme 切换）", () => {
    const root = fakeRoot();
    applyToRoot(root, theme);
    expect(root.props["--primary"]).toBe("light-dark(#9c6400, #f5a524)");
    expect(root.props["--radius"]).toBe("0.625rem");
  });

  it("撤销后回到空（inline style 摘干净，不留残值）", () => {
    const root = fakeRoot();
    applyToRoot(root, theme);
    clearFromRoot(root, theme);
    expect(root.props["--primary"]).toBeUndefined();
    expect(root.props["--radius"]).toBeUndefined();
  });

  it("只摘自己写的那些（不误删别人的 inline 值）", () => {
    const root = fakeRoot();
    root.props["--unrelated"] = "keep-me";
    applyToRoot(root, theme);
    clearFromRoot(root, theme);
    expect(root.props["--unrelated"]).toBe("keep-me");
  });
});

describe("formatCssBlock —— 导出可粘贴的源码片段", () => {
  it("有 :root 包裹 + 带那条『要删掉第 2/3 层』的警告", () => {
    const theme = collectFromCss([`:root { --primary: light-dark(#a, #b); }`]);
    const css = formatCssBlock(theme);
    expect(css).toContain(":root {");
    expect(css).toContain("--primary: light-dark(#a, #b);");
    expect(css).toContain("删掉"); // 不看源码的人也得看到这个警告
  });
});
