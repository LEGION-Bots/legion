/**
 * 主题 preset 的**纯逻辑**（#738）—— 不碰 DOM、不碰存储，所以能单测（AGENTS.md §2.3）。
 *
 * ## 「preset」到底指什么（2026-11-27 查实，别照目录名想当然）
 *
 * 社区有两个**不同的**东西都叫 preset，混为一谈会写错：
 *
 * | | 形状 | 能不能装下我们的琥珀 |
 * |---|---|---|
 * | React `shadcn` 的 preset **code** | 10 个枚举位压成一个 base62 串（`packages/cli/src/preset/preset.ts`） | ❌ 只有 `theme:"amber"`=`#FD9A00`，不是我们的 `#9c6400/#f5a524` |
 * | registry item 的 **`cssVars`** | `{light:{...}, dark:{...}}` 任意值映射 | ✅ 原样装得下 |
 *
 * 我们用的是 **shadcn-svelte**，它的 CLI 连 `preset` 子命令都没有
 * （只有 `add / apply / init / registry`），`apply` 还依赖网络拉 `/init?preset=`。
 * ⇒ 本模块实现的是**第二种**：`registry:theme` 形状的 cssVars 导入导出。
 * 名字仍叫 preset，因为 issue / 界面上都这么说，但**它不是那个压缩 code**。
 *
 * ## 为什么导入走 inline style，而不是改写源文件
 *
 * legion 是浏览器里跑的（Tauri WebView），**运行时写不了 `app.css`**。而
 * `tailwind.css` 里标准槽写了两遍半：
 *
 * ```
 * :root                        { --border: light-dark(浅, 深) }   ← 第 1 层
 * .dark, :root[data-theme=..]  { --border: 深 }                    ← 第 2 层（特异度高）
 * :root[data-theme="light"]    { --border: 浅 }                    ← 第 3 层
 * ```
 *
 * `[data-theme]` 特异度**高于** `:root` ⇒ 只改第 1 层那行，深色模式**静默不生效**
 * （跟 `--color-accent-soft` 从来没注册过那次空壳同一个坑：不报错，就是不生效）。
 *
 * ⇒ 导入 = 把 `light-dark(浅, 深)` 打到 `documentElement.style`。inline 胜过一切
 * 选择器，一次写对三个人层；`light-dark()` 本身仍跟 `color-scheme` 走，
 * 所以「自动 / 浅色 / 深色」三态照旧。
 *
 * 想把它**落进源码**（提交给所有人），用 `formatCssBlock()` 导出可粘贴的 CSS 片段。
 *
 * ## 白名单：扩展族永远不会被 preset 冲掉（issue 第 3 条）
 *
 * shadcn 的词表里没有 `--brand-soft` / `--brand-line` / `--effort-*` / `--text-1`
 * 这些 legion 扩展族。如果导入时"把 JSON 里的都写进去"或"整块替换 `:root`"，
 * 用户从社区导一个主题回来就会把它们冲成空 —— 而 CSS 变量没定义就是透明/继承，
 * **界面上不会报错**。
 *
 * ⇒ `parsePreset()` 只接受白名单内的槽，其余**原样列进 `ignored` 返回给调用方**
 * （报告出来，而不是默默丢掉）。
 */

/** 一个 token 的浅/深两值（`light-dark(a, b)` 拆开来） */
export type ThemePair = { light: string; dark: string };

/**
 * shadcn 标准色槽 —— **白名单**。扩展族一个都不在里面。
 *
 * 顺序 = shadcn 文档 theming 页的排列（不是随便排的，方便对照）。
 */
export const STANDARD_COLOR_TOKENS = [
  "background",
  "foreground",
  "card",
  "card-foreground",
  "popover",
  "popover-foreground",
  "primary",
  "primary-foreground",
  "secondary",
  "secondary-foreground",
  "muted",
  "muted-foreground",
  "accent",
  "accent-foreground",
  "destructive",
  "border",
  "input",
  "ring",
  "chart-1",
  "chart-2",
  "chart-3",
  "chart-4",
  "chart-5",
  "sidebar",
  "sidebar-foreground",
  "sidebar-primary",
  "sidebar-primary-foreground",
  "sidebar-accent",
  "sidebar-accent-foreground",
  "sidebar-border",
  "sidebar-ring",
] as const;

export type StandardColorToken = (typeof STANDARD_COLOR_TOKENS)[number];

/** 非颜色的标准槽（只有圆角，shadcn 也放在 `cssVars.theme` 里） */
export const STANDARD_SINGLE_TOKENS = ["radius"] as const;
export type StandardSingleToken = (typeof STANDARD_SINGLE_TOKENS)[number];

const COLOR_SET: ReadonlySet<string> = new Set(STANDARD_COLOR_TOKENS);
const SINGLE_SET: ReadonlySet<string> = new Set(STANDARD_SINGLE_TOKENS);

/** 收集结果：色槽两值 + 单值槽 */
export type CollectedTheme = {
  pairs: Partial<Record<StandardColorToken, ThemePair>>;
  singles: Partial<Record<StandardSingleToken, string>>;
};

/**
 * 把 `light-dark(浅, 深)` 拆成两值。**认不出就返回 `null`**（不猜）。
 *
 * 三个必须认对的形状（都在我们仓库里真实存在）：
 * - `light-dark(#9c6400, #f5a524)`
 * - `light-dark(oklch(1 0 0), oklch(0.145 0 0))` —— 值里带空格
 * - `light-dark(rgba(156, 100, 0, 0.12), rgba(245, 165, 36, 0.14))` —— 值里带逗号！
 *
 * ⚠️ 最后那种要求按**括号深度**切逗号，不能简单 `split(",")` —— 那会把
 * `rgba(156, 100, 0, 0.12)` 切成四段。这是本模块最容易写错的一行。
 */
export function splitLightDark(value: string): ThemePair | null {
  const v = value.trim();
  if (!/^light-dark\(/i.test(v)) return null;
  if (!v.endsWith(")")) return null;

  const body = v.slice("light-dark(".length, -1);
  let depth = 0;
  for (let i = 0; i < body.length; i++) {
    const c = body[i];
    if (c === "(") depth++;
    else if (c === ")") depth--;
    else if (c === "," && depth === 0) {
      const light = body.slice(0, i).trim();
      const dark = body.slice(i + 1).trim();
      if (!light || !dark) return null; // 空半边 = 不是对的形状，别硬凑
      return { light, dark };
    }
  }
  return null; // 只有一个值 ⇒ 不是 light-dark
}

/** 两值 → `light-dark(浅, 深)`（`splitLightDark` 的逆；幂等到 `splitLightDark(join(x)) === x`） */
export function joinLightDark(pair: ThemePair): string {
  return `light-dark(${pair.light}, ${pair.dark})`;
}

/**
 * 从若干份 CSS 文本里收集主题槽。
 *
 * 只收 **`light-dark()` 形式的声明** —— 这个约束一箭双雕：
 * 1. `tailwind.css` 第 2/3 层写的是裸值（`--border: oklch(...)`），天然被排除，
 *    所以我们取到的永远是**唯一那份两值表达**，不会把深色值误当成"浅色"。
 * 2. `--sidebar-primary: var(--primary)` / `--primary-hover: color-mix(...)`
 *    这类**派生值**也自动跳过（它们是引用，不是源）。
 *
 * ⚠️ 传多份时**先到先得**（同一 token 后来的不覆盖）：`tailwind.css` 在
 * `app.css` 之后加载，且它刻意不重定义品牌色；先到先得等价于「品牌色以
 * `app.css` 那份为准」。这条有单测钉住。
 */
export function collectFromCss(cssTexts: readonly string[]): CollectedTheme {
  const pairs: Partial<Record<StandardColorToken, ThemePair>> = {};
  const singles: Partial<Record<StandardSingleToken, string>> = {};

  for (const css of cssTexts) {
    // ⚠️ **必须先剥注释**，否则会静默漏槽（2026-11-27 真踩过）：
    //
    // `app.css` 里有一条注释写着「不再需要 `--color-accent: var(--hover)` 那道旁路」——
    // 注释里有冒号、**没有分号**。正则会从那里起跑，把后面的真声明
    // `--accent: light-dark(#eef0f4, #23232b);` 整条吞进 value，于是
    // `--color-accent` 不在白名单 ⇒ 整段丢弃 ⇒ **`--accent` 静默丢失**。
    // 导出会少一个色槽，而界面上看不出任何异常。
    const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
    const declRe = /(--[a-z0-9-]+)\s*:\s*([^;{}]+);/gi;
    let m: RegExpExecArray | null;
    while ((m = declRe.exec(stripped)) !== null) {
      const name = m[1]!.slice(2); // 去掉 `--`
      const rawValue = m[2]!.trim();

      if (SINGLE_SET.has(name)) {
        const key = name as StandardSingleToken;
        if (singles[key] === undefined && rawValue) singles[key] = rawValue;
        continue;
      }
      if (!COLOR_SET.has(name)) continue; // 扩展族 / 非标准槽：不收

      const key = name as StandardColorToken;
      if (pairs[key] !== undefined) continue; // 先到先得
      const pair = splitLightDark(rawValue);
      if (pair) pairs[key] = pair;
    }
  }

  return { pairs, singles };
}

/** `registry:theme` 形状（shadcn 的 registry item，cssVars 分 light/dark） */
export type ThemeRegistryItem = {
  $schema?: string;
  name?: string;
  type: "registry:theme";
  title?: string;
  description?: string;
  cssVars: {
    theme?: Record<string, string>;
    light: Record<string, string>;
    dark: Record<string, string>;
  };
};

/**
 * 导出：收集到的主题 → `registry:theme` JSON。
 *
 * ⚠️ **只导出白名单内的槽**。扩展族（`--brand-*` 等）不在 shadcn 词表里，
 * 写进去别的工具也不认，反而会让「导出的文件」和「能导入的东西」不对称。
 * 想备份扩展族请用 `formatCssBlock()`（那是给源码看的）。
 */
export function buildRegistryItem(
  theme: CollectedTheme,
  meta: { name?: string; title?: string; description?: string } = {}
): ThemeRegistryItem {
  const light: Record<string, string> = {};
  const dark: Record<string, string> = {};
  const themeVars: Record<string, string> = {};

  // 按白名单顺序输出 ⇒ 导出文件 diff 稳定（不是按对象键顺序）
  for (const token of STANDARD_COLOR_TOKENS) {
    const pair = theme.pairs[token];
    if (!pair) continue;
    light[token] = pair.light;
    dark[token] = pair.dark;
  }
  for (const token of STANDARD_SINGLE_TOKENS) {
    const v = theme.singles[token];
    if (v !== undefined) themeVars[token] = v;
  }

  return {
    $schema: "https://ui.shadcn.com/schema/registry-item.json",
    name: meta.name ?? "legion-theme",
    type: "registry:theme",
    ...(meta.title ? { title: meta.title } : {}),
    ...(meta.description ? { description: meta.description } : {}),
    cssVars: {
      ...(Object.keys(themeVars).length > 0 ? { theme: themeVars } : {}),
      light,
      dark,
    },
  };
}

/**
 * 导入结果 —— **三态，不塌缩成 boolean**。
 *
 * `parsePreset` 的三种结局要能让调用方分开处理：
 * - `ok: true`  —— 至少认出一个槽（可能同时有 `ignored`，那是正常的）
 * - `ok: false` + `reason: "shape"` —— 根本不是 preset 形状（JSON 坏了 / 没有 cssVars）
 * - `ok: false` + `reason: "no-standard-tokens"` —— 形状对，但一个白名单槽都没有
 *   （典型：用户贴了 React 压缩 code，或者贴了只有扩展族的自定义文件）
 *
 * ⚠️ 别把后两种合并成"导入失败，请检查" —— 用户没有任何线索该改哪儿。
 *
 * ## ⚠️ `detail` 是**开发者诊断**，不是界面文案
 *
 * 它用英文、面向写代码的人（console / 测试断言）。界面要显示时**必须按
 * `reason` 查消息表**（`check:i18n` 也拦着：纯逻辑层不许产出用户文案）——
 * 这样加一门语言不用回来翻这里。
 */
export type ParseResult =
  | {
      ok: true;
      theme: CollectedTheme;
      /** 形状对但不在白名单里、被**有意跳过**的 token（报告出来，不静默丢） */
      ignored: string[];
    }
  | { ok: false; reason: "shape" | "no-standard-tokens"; detail: string };

/** CSS 值里出现这些字符就拒绝 —— 防注入（我们要把它拼进 `:root` / 导出文件） */
const UNSAFE_VALUE = /[;{}<>]/;

function isSafeValue(v: unknown): v is string {
  return typeof v === "string" && v.trim().length > 0 && !UNSAFE_VALUE.test(v);
}

/** 从任意输入里取出 `{theme?, light, dark}`；认不出返回 null */
function extractCssVars(input: unknown): {
  theme?: Record<string, unknown>;
  light: Record<string, unknown>;
  dark: Record<string, unknown>;
} | null {
  if (typeof input !== "object" || input === null) return null;
  const obj = input as Record<string, unknown>;

  // 形状 A：完整 registry item —— { type, cssVars: { light, dark } }
  const vars = obj["cssVars"];
  if (typeof vars === "object" && vars !== null) {
    const v = vars as Record<string, unknown>;
    const light = v["light"];
    const dark = v["dark"];
    if (typeof light === "object" && light !== null && typeof dark === "object" && dark !== null) {
      const theme = v["theme"];
      return {
        ...(typeof theme === "object" && theme !== null
          ? { theme: theme as Record<string, unknown> }
          : {}),
        light: light as Record<string, unknown>,
        dark: dark as Record<string, unknown>,
      };
    }
  }

  // 形状 B：裸的 { light, dark }（用户手写 / 别的工具导出的都可能长这样）
  const light = obj["light"];
  const dark = obj["dark"];
  if (typeof light === "object" && light !== null && typeof dark === "object" && dark !== null) {
    const theme = obj["theme"];
    return {
      ...(typeof theme === "object" && theme !== null
        ? { theme: theme as Record<string, unknown> }
        : {}),
      light: light as Record<string, unknown>,
      dark: dark as Record<string, unknown>,
    };
  }

  return null;
}

/**
 * 导入：任意 JSON 文本/对象 → 白名单内的主题槽。
 *
 * 只认**两边都有**的槽（`light` 和 `dark` 缺一边就跳过该槽并记进 `ignored`）——
 * 因为我们的表达是 `light-dark(浅, 深)`，缺一半就没法表达。硬凑成
 * "缺的那边用另一边" 会让深色模式突然变成浅色，比不导入更坏。
 */
export function parsePreset(input: unknown): ParseResult {
  let data: unknown = input;
  if (typeof input === "string") {
    try {
      data = JSON.parse(input);
    } catch (e) {
      return { ok: false, reason: "shape", detail: `not valid JSON: ${(e as Error).message}` };
    }
  }

  const vars = extractCssVars(data);
  if (vars === null) {
    return {
      ok: false,
      reason: "shape",
      detail: "no cssVars.light / cssVars.dark (and not a bare {light, dark})",
    };
  }

  const pairs: Partial<Record<StandardColorToken, ThemePair>> = {};
  const singles: Partial<Record<StandardSingleToken, string>> = {};
  const ignored: string[] = [];

  // 人给的所有键（两档并起来）—— 只用来做「一个标准槽都没有」的诊断
  const seen = new Set<string>([
    ...Object.keys(vars.light).map((k) => k.trim()),
    ...Object.keys(vars.dark).map((k) => k.trim()),
  ]);

  // 按对象回填：必须两边都有值
  for (const token of STANDARD_COLOR_TOKENS) {
    const l = vars.light[token];
    const d = vars.dark[token];
    if (l === undefined && d === undefined) continue;
    if (!isSafeValue(l) || !isSafeValue(d)) {
      // 缺一边（或值不安全）⇒ 跳过，并记账
      if (!ignored.includes(token)) ignored.push(token);
      continue;
    }
    pairs[token] = { light: l.trim(), dark: d.trim() };
  }

  // 白名单外的键：一律记进 ignored（扩展族永远不被覆盖，但要如实报告）
  for (const name of seen) {
    if (!COLOR_SET.has(name) && !SINGLE_SET.has(name) && !ignored.includes(name)) {
      ignored.push(name);
    }
  }

  // 单值槽（radius 之类，放 cssVars.theme 或顶层 theme 里）
  if (vars.theme) {
    for (const token of STANDARD_SINGLE_TOKENS) {
      const v = vars.theme[token];
      if (v === undefined) continue;
      if (isSafeValue(v)) singles[token] = v.trim();
      else if (!ignored.includes(token)) ignored.push(token);
    }
  }

  if (Object.keys(pairs).length === 0 && Object.keys(singles).length === 0) {
    return {
      ok: false,
      reason: "no-standard-tokens",
      detail:
        seen.size === 0
          ? "cssVars has no entries at all"
          : `${seen.size} key(s) found, none of them a standard shadcn token (whitelist has ${STANDARD_COLOR_TOKENS.length})`,
    };
  }

  return { ok: true, theme: { pairs, singles }, ignored: ignored.sort() };
}

/**
 * 运行时应用：把两值打到根元素的 inline style。
 *
 * ⚠️ 为什么是 inline（不是改 CSS 文件、不是加 `<style>` 块）：见文件头
 * 「为什么导入走 inline style」。inline 胜过 `[data-theme]` 那两个覆盖层。
 *
 * `root` 抽成接口是为了**可单测，不必真 DOM**（跟 `mode.ts` 的 `ThemeRoot` 同一套路）。
 */
export type StyleRoot = {
  style: {
    setProperty(name: string, value: string): void;
    removeProperty(name: string): void;
  };
};

/** 我们写过的所有 token（用于「还原默认」时精确摘掉，不多删别人的 inline 值） */
export function appliedTokens(theme: CollectedTheme): string[] {
  return [
    ...STANDARD_COLOR_TOKENS.filter((t) => theme.pairs[t] !== undefined).map((t) => `--${t}`),
    ...STANDARD_SINGLE_TOKENS.filter((t) => theme.singles[t] !== undefined).map((t) => `--${t}`),
  ];
}

export function applyToRoot(root: StyleRoot, theme: CollectedTheme): void {
  for (const token of STANDARD_COLOR_TOKENS) {
    const pair = theme.pairs[token];
    if (pair) root.style.setProperty(`--${token}`, joinLightDark(pair));
  }
  for (const token of STANDARD_SINGLE_TOKENS) {
    const v = theme.singles[token];
    if (v !== undefined) root.style.setProperty(`--${token}`, v);
  }
}

/** 撤销 `applyToRoot` 写下的那些 token（回到 CSS 文件里的值） */
export function clearFromRoot(root: StyleRoot, theme: CollectedTheme): void {
  for (const token of appliedTokens(theme)) root.style.removeProperty(token);
}

/**
 * 导出可粘贴的 CSS —— 给「想把主题落进源码」的人。
 *
 * 输出的是**第 1 层**（`:root` 里的 `light-dark()`）。⚠️ 若直接贴进
 * `tailwind.css`，`[data-theme=dark]` 那层仍然会盖住它 —— 所以贴的时候必须
 * **同时删掉第 2/3 层里对应的那几行**，否则深色不生效。这条写进返回值上方的
 * 注释里，因为贴的人不会读源码。
 */
export function formatCssBlock(theme: CollectedTheme): string {
  const lines: string[] = [];
  lines.push("/* ⚠️ 贴进 tailwind.css 的 :root，并**删掉** [data-theme=dark] / [data-theme=light]");
  lines.push("   里同名的那几行 —— 不然深色/浅色那两层特异度更高，会盖住这里。 */");
  lines.push(":root {");
  for (const token of STANDARD_COLOR_TOKENS) {
    const pair = theme.pairs[token];
    if (pair) lines.push(`  --${token}: ${joinLightDark(pair)};`);
  }
  for (const token of STANDARD_SINGLE_TOKENS) {
    const v = theme.singles[token];
    if (v !== undefined) lines.push(`  --${token}: ${v};`);
  }
  lines.push("}");
  return lines.join("\n");
}
