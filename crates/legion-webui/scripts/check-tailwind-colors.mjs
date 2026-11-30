#!/usr/bin/env node
/**
 * check-tailwind-colors.mjs —— 挡住「写了颜色工具类，但那个色名从没注册」。
 *
 * 由来：#451 的第 ③ 类（#733 实测：`AppearanceSection` 写 `bg-accent-soft ring-accent-line`，
 * 而 `--color-accent-soft` / `--color-accent-line` 从没注册 ⇒ **一条 CSS 都没生成**，
 * 色块一直是透明的、无描边，不报错、不影响构建、只有真渲染才看得见）。
 *
 * ════════════════════════════════════════════════════════════════════
 * ## 判据：让编译器自己说，不靠色名表
 * ════════════════════════════════════════════════════════════════════
 *
 * 对每个候选，用 `@tailwindcss/node` 的 `compile()` 真编译一遍，看有没有**新增规则**：
 *
 * ```
 * 候选 ——编译——> 新增了 CSS 规则   ⇒ 活（这个类在浏览器里有效果）
 *                一条都没有         ⇒ 死（写了个不存在的类）
 * ```
 *
 * **为什么不用「扫 `--color-*` 注册表 + 内置色名单」**：那要求我手里有一份
 * Tailwind 内置色清单（`red-500` / `zinc-800` / `white` / `current` / …）。
 * 那份清单会跟着版本腐化，腐化的后果是**把合法类报成死类**——比漏报更坏（#977 的教训：
 * 缺依据时给出的错答案口吻很确定，照着它修比不动更坏）。
 * 编译器不会腐化：它就是生成 CSS 的那个东西。
 *
 * ════════════════════════════════════════════════════════════════════
 * ## ⚠️ 一个被实测推翻的原始假设（#451 的 ①，别再来一遍）
 * ════════════════════════════════════════════════════════════════════
 *
 * #451 正文假设：`data-<name>:` 变体若没有对应的 `@custom-variant` 定义，就是死类。
 * **实测是错的。** Tailwind 4 内建 `data-<name>:` → `[data-<name>]`：
 *
 * ```
 * data-highlighted:bg-accent   （tailwind.css 里**没有** @custom-variant data-highlighted）
 *   ⇒ 编译出 .data-highlighted\:bg-accent[data-highlighted] { ... }   Δ=95B  —— 活的
 * ```
 *
 * 所以「缺 @custom-variant」**不是 bug**，① 那一半不该做成闸门。
 * 仓里那 8 个 `@custom-variant data-open/closed/checked/...` 的价值是**换选择器形态**
 * （`:where([data-state="checked"])` 去对齐 Radix/bits-ui 的属性约定），
 * 不是「让类生效」。分不清这两件事，就会写出一条永远在红、或者永远在绿、或者
 * 一上线就逼人删知识的闸门。
 *
 * ════════════════════════════════════════════════════════════════════
 * ## ⚠️ 扫描边界：只认字符串字面量，且先剥注释
 * ════════════════════════════════════════════════════════════════════
 *
 * 第一版是全文正则扫（`check-tailwind-classes.mjs` 对动画类就是这么做的）。
 * 在本仓实测：**67 处「死类」里绝大多数是误报**——
 *
 * | 误报源 | 例子 |
 * |---|---|
 * | **注释里的教学示例** | `radio-group-item.svelte:14` 注释里写着 `data-checked\:bg-primary[data-checked] { ... }`，那是在讲「它会生成什么」，不是用了它 |
 * | CSS 属性名 | `border-radius` / `text-align` / `stroke-width` |
 * | 文件名 / 路径 | `text-view.js`、`$lib/document/...` |
 * | 变体链被截断 | `group-hover/menu-button:bg-sidebar` 被切成 `menu-button:bg-sidebar` |
 *
 * **注释那一条最要命**：那些注释写的是「这个写法编译出什么选择器」这种
 * 别处查不到的知识（`sidebar-menu-button.svelte:69-76` 整段在讲 `[data-active]`
 * 是属性存在性选择器、`data-active="false"` 也会被当成选中）。闸门若把注释判死，
 * 人就会**把知识删掉来换绿**。这跟 #916 是同一种病：
 * 「讲这个语法的文档被这个语法判死」。
 *
 * ⇒ 三道边界，都是实测撞出来的：
 *
 * 1. **剥注释**（`<!-- -->` / `/* *\/` / 行首 `//`），换行保留、行号不变
 * 2. **只扫字符串字面量**（`"..."` / `'...'` / `` `...` ``）—— 类名在
 *    `class="..."`、`class={cn("...")}`、`tv({ variants: { ...: "..." } })` 里
 *    都是字符串。**不扫 `.ts`**：实测本仓 `src/**\/*.ts`（非 test）里
 *    真类名字符串 **0 处**，扫了只会引入 `icons.ts` 里 SVG 属性那种误报
 * 3. **排除 SVG / CSS 属性名**（下面 `CSS_AREA_PROPS`）—— 这是 W3C 固定的属性名集合，
 *    不是会腐化的名单。`setAttribute("stroke-width", "2.2")` 里那个不是类
 *
 * 这一套在本仓的实测效果：**67 → 3 → 0**（3 个都是 SVG 属性，排掉即清零）。
 *
 * ════════════════════════════════════════════════════════════════════
 * ## 兜底（#977 的教训，与 check-tailwind-classes.mjs 同一口径）
 * ════════════════════════════════════════════════════════════════════
 *
 * 「我没找到这个类」和「这个类不存在」是两句话，中间隔着一个**从没被校验过的前提**。
 * 依赖缺了、CSS 读不到、编译抛错时，那个前提是假的 —— 必须报「判据不可用」，退码 1，
 * 绝不静默放行，也绝不下「类不存在」的结论。
 *
 * | 兜底 | 触发 | 说什么 |
 * |---|---|---|
 * | U1 | `node_modules` 整个不存在 | 判据不可用 |
 * | U2 | `tailwindcss` / `@tailwindcss/node` 没装 | 判据不可用 |
 * | U3 | `src/tailwind.css` 不存在 | 跑错目录了 |
 * | U4 | `compile()` 抛错 | 判据不可用（附原始错误） |
 * | U5 | 一个候选都没扫到 | 判据失去对象（形状过时 or 该退休） |
 *
 * U5 是 #737 记过的病：`check-tokens` 第一版扫了 6514 行却报通过，实际一条都没匹配上。
 * 「扫了多少文件」看着正常 ≠ 拦住了东西。
 *
 * ════════════════════════════════════════════════════════════════════
 * ## 覆盖边界（如实写，不装作全覆盖）
 * ════════════════════════════════════════════════════════════════════
 *
 * | 挡得住 | 挡不住 |
 * |---|---|
 * | `bg-accent-soft`（色名没注册） | 类名拼在变量里（`bg-${x}`）——扫描只看字面量 |
 * | `ring-accent-line` / `text-brand-xxx` | 注册了但值写错（`--color-x: var(--nope)`，归 `check:tokens`） |
 * | `hover:` / `data-[...]:` / `dark:` 前缀的同类问题 | `.ts` 里动态拼的类名（实测本仓 0 处，变大再看） |
 * | `@apply` 里的同类问题 | 选择器对不上组件设的属性（如 `data-active` 存在性）——归人看 |
 *
 * ## 退出码
 *
 * 恒阻塞，**不读 `GATES_BLOCKING`** —— 这条闸门没有基线制、没有存量债（上线即 0 处），
 * 不存在「报告模式」这种中间态。加一个开关就等于给它留一条静默变松的路。
 */

import { readFileSync, readdirSync, statSync, existsSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");
const TAILWIND_CSS = join(SRC, "tailwind.css");
const NODE_MODULES = join(ROOT, "node_modules");

const RED = "\x1b[31m";
const GREEN = "\x1b[32m";
const YELLOW = "\x1b[33m";
const DIM = "\x1b[2m";
const BOLD = "\x1b[1m";
const OFF = "\x1b[0m";

/**
 * 可能产出「颜色」的工具类前缀。
 *
 * ⚠️ 这份表是**语义域**，不是色名表 —— 它不随 Tailwind 版本腐化，
 *    只决定「哪些 token 值得送进编译器问一句」。
 *    前缀表宽一点是安全的（多问一句而已），漏了才危险 ⇒ 宁可宽。
 */
const COLOR_PREFIX =
  "bg|text|border|ring|fill|stroke|outline|divide|from|via|to|decoration|placeholder|accent|caret";

/**
 * 整 token 形态：可选的变体链 + 一个颜色前缀工具类。
 *
 * 变体链允许：`hover:` / `dark:` / `data-[state=on]:` / `group-hover/menu:` / `*:` /
 * `[&_svg]:` / `has-data-[icon]:` …… 一句话：**冒号前的一切**。
 * 用 `[^\s:]+:` 而不是枚举，是因为变体世界比我能列出来的大得多。
 */
const CAND_RE = new RegExp(`^((?:[^\\s:]+:)*)(${COLOR_PREFIX})-([A-Za-z][\\w.\\-/\\[\\]%#(),]*)$`);

/**
 * SVG / CSS **属性名**（不是类名）。
 *
 * 判据来源：这些是规范固定集合（SVG 1.1/2 表现属性 + CSS 边框/文本属性），
 * 不是「我猜的名单」。实测本仓只撞到 3 个（`DocViewer.svelte` 里
 * `setAttribute("stroke-width", ...)` 那种），全是 SVG。
 *
 * ⚠️ 加之前先问自己：这是「属性名」还是「我懒得修的死类」？
 *    `border-radius` 是属性名；`bg-accent-soft` 不是（那是死类，该修）。
 */
const CSS_AREA_PROPS = new Set([
  // SVG 表现属性
  "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-dasharray",
  "stroke-dashoffset", "stroke-miterlimit", "stroke-opacity",
  "fill-rule", "fill-opacity",
  // CSS 属性（出现在 style="..." 或 css 文件里）
  "border-radius", "border-color", "border-width", "border-style", "border-collapse",
  "border-spacing", "border-image", "border-bottom", "border-top", "border-left",
  "border-right", "border-bottom-color", "border-top-color", "border-left-color",
  "border-right-color", "border-bottom-left-radius", "border-bottom-right-radius",
  "border-top-left-radius", "border-top-right-radius", "border-block", "border-inline",
  "text-align", "text-transform", "text-decoration", "text-overflow", "text-indent",
  "text-shadow", "text-size-adjust", "text-underline-offset", "text-rendering",
  "outline-style", "outline-width", "outline-offset", "outline-color",
  "ring-offset", "divide-width", "divide-style",
]);

// ────────────────────────────────────────────────────────────
// 剥注释（换行保留 ⇒ 行号不变）
// ────────────────────────────────────────────────────────────

/** 把一段文本里的注释替换成等长空白（换行符保留） */
function blank(m) {
  return m.replace(/[^\n]/g, " ");
}

function stripComments(text) {
  let out = text;
  // Svelte/HTML 注释：<!-- ... -->
  out = out.replace(/<!--[\s\S]*?-->/g, blank);
  // 块注释：/* ... */（CSS + JS 通用）
  out = out.replace(/\/\*[\s\S]*?\*\//g, blank);
  // 行注释：只在「行首或空白之后」的 //，避开 `http://` 和 `a//b`
  out = out.replace(/(^|[\s;{}()])\/\/[^\n]*/gm, (m, p1) => p1 + " ".repeat(m.length - p1.length));
  return out;
}

// ────────────────────────────────────────────────────────────
// 扫候选：字符串字面量 + @apply
// ────────────────────────────────────────────────────────────

const STR_RE = /"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`((?:[^`\\]|\\.)*)`/g;

/** @apply 行：CSS/Svelte 里 `@apply a b c;` */
const APPLY_RE = /@apply\s+([^;]+);/g;

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (name.endsWith(".svelte") || name.endsWith(".css")) out.push(p);
  }
  return out;
}

/**
 * 从一段纯类名文本里切出候选。
 * @param {string} text
 * @param {(tok: string) => boolean} keep
 */
function pickCandidates(text, keep) {
  const found = [];
  for (const raw of text.split(/\s+/)) {
    /**
     * ⚠️ 只按空白切，**不按逗号切**。
     *    第一版写了 `raw.split(/[,;]+/)`，于是 `[button,a]:focus-visible:border-ring`
     *    被切成 `[button` / `a]:focus-visible:border-ring` —— 后半截当成独立候选，
     *    在编译器里当然编不出来（假红 6 处）。变体的选择器列表里逗号是**合法分隔符**。
     */
    const tok = raw.replace(/^["'`]+|["'`,;]+$/g, "");
    if (!tok) continue;
    const m = CAND_RE.exec(tok);
    if (!m) continue;
    const base = `${m[2]}-${m[3]}`;
    if (CSS_AREA_PROPS.has(base)) continue;
    if (keep(tok)) found.push(tok);
  }
  return found;
}

/**
 * 扫描一个文件，返回 [{ token, line }]。
 *
 * 两种来源，都只认「类名出现的位置」：
 *  · 字符串字面量（class 属性 / cn() / tv() 的参数）
 *  · `@apply` 后面的整串
 */
function scanFile(file) {
  const raw = readFileSync(file, "utf8");
  const text = stripComments(raw);
  /** @type {{ token: string, line: number }[]} */
  const out = [];
  const lineAt = (idx) => text.slice(0, idx).split("\n").length;

  // ① 字符串字面量
  for (const m of text.matchAll(STR_RE)) {
    const s = m[1] ?? m[2] ?? m[3];
    if (!s) continue;
    // 排除明显不是类名串的：含 `$`（路径 / 插值）、含 `://`（URL）、含 `{`（Svelte 插值）
    if (s.includes("$") || s.includes("://") || s.includes("{")) continue;
    // 字符串里不该出现 `/` 开头的路径片段；`bg-` 值里的 `/`（透明度）是合法的，不在此列
    const line = lineAt(m.index);
    for (const tok of pickCandidates(s, () => true)) out.push({ token: tok, line });
  }

  // ② @apply
  for (const m of text.matchAll(APPLY_RE)) {
    const line = lineAt(m.index);
    for (const tok of pickCandidates(m[1], () => true)) out.push({ token: tok, line });
  }

  return out;
}

// ────────────────────────────────────────────────────────────
// 兜底层
// ────────────────────────────────────────────────────────────

function unavailable(why, fix, extra = []) {
  console.error(
    [
      `${RED}${BOLD}✗ 判据不可用${OFF} —— 颜色类存在性**没法判**，不是「都合规」。`,
      "",
      `  ${DIM}${why}${OFF}`,
      ...extra,
      "",
      `${GREEN}怎么修${OFF}`,
      "",
      `  ${BOLD}${fix}${OFF}`,
      "",
      `  ${YELLOW}⚠️ 别因为这句话是「不可用」就当它没红 —— 它的退码是 1，会拦住 CI。${OFF}`,
      `  ${YELLOW}   缺依赖时给一个确定的错答案（「这些类不存在」）比不给答案更坏。${OFF}`,
    ].join("\n")
  );
  process.exit(1);
}

if (!existsSync(NODE_MODULES)) {
  unavailable(
    "node_modules 整个不存在 —— 没有 Tailwind 编译器，任何「这个颜色类不存在」的结论都是瞎猜",
    "cd crates/legion-webui && npm ci"
  );
}
for (const pkg of ["tailwindcss", "@tailwindcss/node"]) {
  if (!existsSync(join(NODE_MODULES, pkg, "package.json"))) {
    unavailable(
      `node_modules/${pkg} 不存在 —— 编译器缺了，判不了`,
      "cd crates/legion-webui && npm ci"
    );
  }
}
if (!existsSync(TAILWIND_CSS)) {
  unavailable(`${relative(ROOT, TAILWIND_CSS)} 不存在（跑错目录了？）`, "确认 cwd 是 crates/legion-webui");
}

let compile;
try {
  ({ compile } = await import("@tailwindcss/node"));
} catch (e) {
  unavailable(`@tailwindcss/node 加载失败 —— ${e.message}`, "cd crates/legion-webui && npm ci");
}

// ────────────────────────────────────────────────────────────
// 自证：先证明「这套判据能红、也能绿」，再去判真源码
// ────────────────────────────────────────────────────────────
//
// 不这么做的话，闸门报绿只能证明「它跑完了」。这一层是 #916 那个
// `check-doc-budget.py --self-test` 的同一思路：**闸门先自己过一遍正负样本**。

const SELF_TEST_CSS = `
@import "tailwindcss";
@theme {
  --color-registered: oklch(50% 0.1 200);
}
`;

async function selfTest() {
  const c = await compile(SELF_TEST_CSS, { base: ROOT, onDependency() {} });

  /**
   * ⚠️ Tailwind 的 `build()` 是**累积**的：后一次的输出包含前一次。
   *    所以判「本次有没有新增」必须和**上一次的输出**比，且每个样本只能算一次
   *    （写两遍 `delta(x)` 第二遍必然得 0 —— 第一版自证就是这么假通过的）。
   */
  let prevOut = c.build([]);
  const deltaOf = (tok) => {
    const cur = c.build([tok]);
    const d = cur.length - prevOut.length;
    prevOut = cur;
    return d;
  };

  /** @type {{ name: string, ok: boolean, why: string }[]} */
  const checks = [];
  const expect = (name, ok, why) => checks.push({ name, ok, why });
  const expectDelta = (name, tok, wantAlive) => {
    const d = deltaOf(tok);
    expect(name, wantAlive ? d > 0 : d === 0, `${tok} ⇒ Δ=${d}B`);
  };

  // S1 注册过的色名 ⇒ 活
  expectDelta("S1 注册的色名判活", "bg-registered", true);

  // S2 没注册的色名 ⇒ 死（这就是本闸门存在的理由）
  expectDelta("S2 未注册的色名判死", "bg-not-registered", false);

  // S3 形状词（border / ring / shadow 裸词）⇒ 活，不能误报
  expectDelta("S3 形状裸词不误报", "border", true);

  // S4 字号（text- 前缀但不是色）⇒ 活
  expectDelta("S4 text-sm 不误报", "text-sm", true);

  // S5 Tailwind 内置色 ⇒ 活
  expectDelta("S5 内置色不误报", "bg-red-500", true);

  // S6 带变体前缀的未注册色名 ⇒ 死
  expectDelta("S6 变体前缀下的死类也判死", "hover:bg-not-registered", false);

  // S7 带变体前缀的注册色名 ⇒ 活
  expectDelta("S7 变体前缀下的活类判活", "hover:bg-registered", true);

  // S8 透明度修饰符下的未注册色名 ⇒ 死
  expectDelta("S8 未注册 + 透明度也判死", "bg-not-registered/50", false);

  // S9 SVG 属性名被排除（不是送进编译器的候选）
  expect("S9 SVG 属性名不进候选", CSS_AREA_PROPS.has("stroke-width"), "");

  // S10 剥注释后，注释里的类名不出现
  const sample = `// bg-not-registered\n/* text-not-registered */\n<!-- ring-not-registered -->\n`;
  const stripped = stripComments(sample);
  expect(
    "S10 注释里的类名被剥掉",
    !stripped.includes("bg-not-registered") &&
      !stripped.includes("text-not-registered") &&
      !stripped.includes("ring-not-registered"),
    ""
  );

  // S11 剥注释不改变行号
  const multi = "line1\n/* a\nb\nc */\nline5\n";
  expect("S11 剥注释保留行号", stripComments(multi).split("\n").length === multi.split("\n").length, "");

  // S12 候选切分：变体链完整保留，不被截断
  const got = pickCandidates("group-hover/menu:bg-x data-[a=b]:text-y p-2", () => true);
  expect(
    "S12 变体链完整",
    got.includes("group-hover/menu:bg-x") && got.includes("data-[a=b]:text-y") && !got.includes("p-2"),
    JSON.stringify(got)
  );

  // S13 SVG 属性名不进候选（走完整切分路径）
  const svg = pickCandidates("stroke-width text-align bg-registered", () => true);
  expect("S13 属性名在切分时被排除", svg.length === 1 && svg[0] === "bg-registered", JSON.stringify(svg));

  const failed = checks.filter((x) => !x.ok);
  for (const c2 of checks) {
    console.log(`  ${c2.ok ? `${GREEN}✅` : `${RED}❌`}${OFF} ${c2.name}${c2.ok ? "" : `   ${DIM}${c2.why}${OFF}`}`);
  }
  if (failed.length) {
    console.error(`\n${RED}${BOLD}✗ 自证失败 ${failed.length}/${checks.length}${OFF} —— 判据本身坏了，先修它。`);
    process.exit(1);
  }
  console.log(`${GREEN}🎉 自证通过（${checks.length} 条样本）。${OFF}\n`);
}

if (process.argv.includes("--self-test")) {
  console.log(`${BOLD}── 先自证闸门本身有效（正负样本）──${OFF}`);
  await selfTest();
  process.exit(0);
}

// ────────────────────────────────────────────────────────────
// 主流程
// ────────────────────────────────────────────────────────────

console.log(`${BOLD}── 先自证闸门本身有效（正负样本）──${OFF}`);
await selfTest();

console.log(`${BOLD}── 再跑真检查 ──${OFF}`);

if (!existsSync(SRC)) {
  unavailable(`${relative(ROOT, SRC)} 不存在（跑错目录了？）`, "确认 cwd 是 crates/legion-webui");
}

let compiler;
try {
  compiler = await compile(readFileSync(TAILWIND_CSS, "utf8"), { base: ROOT, onDependency() {} });
} catch (e) {
  unavailable(`编译 src/tailwind.css 时抛错 —— ${e.message}`, "本地先跑 npx vite build 看 CSS 链是否正常");
}

// 候选：token -> 出现位置（去重，最多记 3 处）
/** @type {Map<string, string[]>} */
const cands = new Map();
let scannedFiles = 0;
for (const file of walk(SRC)) {
  scannedFiles++;
  const rel = relative(ROOT, file).replace(/\\/g, "/");
  for (const { token, line } of scanFile(file)) {
    if (!cands.has(token)) cands.set(token, []);
    const at = cands.get(token);
    if (at.length < 3) at.push(`${rel}:${line}`);
  }
}

// U5：判据失去对象
if (cands.size === 0) {
  console.error(
    [
      `${YELLOW}${BOLD}⚠️ 判据失去对象${OFF} —— 扫了 ${scannedFiles} 个文件，**一个颜色工具类都没匹配上**。`,
      "",
      `  ${DIM}这道闸门靠「源码里真有颜色工具类」才有意义。匹配到 0 个时它的绿不构成任何证据${OFF}`,
      `  ${DIM}（#737 记过：check-tokens 第一版扫了 6514 行却报通过，实际一条都没匹配上）。${OFF}`,
      "",
      "  两种可能，必须人判：",
      `    ① ${BOLD}候选切分过时了${OFF}（源码换了写法）⇒ 改 ${BOLD}CAND_RE${OFF}`,
      `    ② ${BOLD}项目真的不用 Tailwind 颜色工具类了${OFF} ⇒ 这道闸门该退休`,
      "",
      `  ${YELLOW}退码 1 是故意的：让它红着，人必须来做一个决定，而不是永远绿着假装在守。${OFF}`,
    ].join("\n")
  );
  process.exit(1);
}

// ── 判定：累积差分（Tailwind 的 build() 是累积的，Δ=0 ⇒ 本次没新增任何规则）──
let prev = compiler.build([]); // 基线
const dead = [];
for (const [token, at] of [...cands.entries()].sort()) {
  const cur = compiler.build([token]);
  const delta = cur.length - prev.length;
  prev = cur;
  if (delta === 0) dead.push({ token, at });
}

if (dead.length > 0) {
  const out = [
    `${RED}${BOLD}✗ ${dead.length} 处颜色工具类编不出任何 CSS${OFF}`,
    "",
    `  ${DIM}扫了 ${scannedFiles} 个文件 / ${cands.size} 个不同的类，其中 ${cands.size - dead.length} 个有效。${OFF}`,
    "",
  ];
  for (const d of dead) out.push(`  ${d.at[0]}  ${BOLD}${d.token}${OFF}`);
  out.push(
    "",
    `  ${DIM}这些类编译后**一条规则都没有** ⇒ 渲染时什么都不会发生，`,
    `  而且不报错、不影响构建（#733：色块透明、无描边，藏了很久）。${OFF}`,
    "",
    `${GREEN}怎么修${OFF}`,
    "",
    "  ① 色名写错了 ⇒ 改成 `src/tailwind.css` 的 `@theme` 里注册过的名字",
    `     ${DIM}（grep '--color-' src/tailwind.css 看有哪些）${OFF}`,
    "  ② 确实需要这个颜色 ⇒ 在 `@theme` 里注册 `--color-<name>: var(--xxx)`",
    `     ${DIM}⚠️ 只加 --xxx 不够：Tailwind 只为「有 --color-* 的色名」生成 bg-*/text-* ${OFF}`,
    "  ③ 文件是 .ts 动态拼的 ⇒ 本闸门不覆盖这种（见脚本头「覆盖边界」）",
    "",
    `  ${YELLOW}⚠️ 别加进 CSS_AREA_PROPS 来让它变绿 —— 那是把闸门关掉，不是修好。${OFF}`,
    `  ${YELLOW}   那张表只收「规范里就叫这个名的 CSS/SVG 属性」。${OFF}`
  );
  console.error(out.join("\n"));
  process.exit(1);
}

console.log(
  [
    `${GREEN}✅ 颜色类校验通过${OFF} —— ${scannedFiles} 个文件 / ${cands.size} 个不同的类，全部能编出 CSS。`,
    `   ${DIM}判据：编译器实编，Δ=0 才算死（不靠色名表，不靠内置色清单）${OFF}`,
  ].join("\n")
);
process.exit(0);
