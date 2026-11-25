#!/usr/bin/env node
/**
 * check-tailwind-classes.mjs —— 挡住「用了 tw-animate-css 的动画类，但那个族根本不存在」。
 *
 * 由来：#446（`@custom-variant` 缺失 + `tw-animate-css` 没装，59 处动画类全是死的、
 * 不报错、不影响构建、只有真的渲染才看得见）、#451（本闸门）。
 *
 * ────────────────────────────────────────────────────────────
 * ## 只做一条判据（#451 的施工范围，别扩）
 * ────────────────────────────────────────────────────────────
 *
 * **A1**：源码里出现的**动画类**，必须能在 `tw-animate-css` 里找到对应族。
 *
 * 明确**不做**（留白，别以为是漏了）：
 *
 * | 不做 | 为什么 |
 * |---|---|
 * | `data-<name>:` 变体有没有 `@custom-variant` 定义 | #451 的另一半，另一张单。它**不依赖 node_modules**（只看 `src/tailwind.css`），跟这里的兜底不是一回事，混进来会让两种坏味道压平成一条报警 |
 * | 类名**值**对不对（`fade-in-0` vs `fade-in-99`） | `@utility fade-in-*` 是 Tailwind 4 的**任意值通配**：`fade-in-00` / `fade-in-[17%]` 在编译期都合法。想挡这个必须走 `@tailwindcss/node` 的 `compile()`，成本远超收益 |
 * | 动画**真的跑了 / 手感对不对** | #451 正文已写明闸门挡不住，必须人看。这道闸门只负责「机制层的静默失效」 |
 * | `delay-*` / `duration-*` / `running` / `paused` 等 | 与 Tailwind 原生类名重叠（`delay-150` 是 transition-delay）。把它们纳入形状判据会把原生类误报成「动画族缺失」 |
 *
 * ────────────────────────────────────────────────────────────
 * ## 为什么先判「依赖齐不齐」（#977 的教训，直接抄过来）
 * ────────────────────────────────────────────────────────────
 *
 * 静态扫描能给的只有两句话之一：「这个族存在」/「我没找到它」。
 * 把第二句读成「它不存在」，需要一个**从来没被校验过的前提**：
 * 「我看过了所有可能有定义的地方」。
 *
 * 缺 `node_modules` 时那个前提是假的 —— 而缺依赖时给出的报警**口吻很确定、
 * 结论全错**，照着它修比不动更坏（#977 里 `--shadow-sm` 就是这么被冤枉的，
 * 那是个 Tailwind 真提供的变量）。
 *
 * ⇒ 「不知道」必须和「没有」分开。不知道就报不知道，退码 1，绝不静默放行。
 *
 * ────────────────────────────────────────────────────────────
 * ## 两个来源，缺一不可（实测，别只扫一个）
 * ────────────────────────────────────────────────────────────
 *
 * | 源码里的类 | 它在包里的来源 |
 * |---|---|
 * | `animate-in` / `animate-out` | `@theme` 的 `--animate-in` / `--animate-out` |
 * | `animate-accordion-down` / `-up` … | `--animate-accordion-down` … |
 * | `fade-in-0` / `zoom-in-95` / `slide-in-from-top-2` | `@utility fade-in-*` / `zoom-in-*` / `slide-in-from-top-*` |
 *
 * ⚠️ Tailwind 4 里 `--animate-<name>` 会**自动生成** `animate-<name>` 工具类，
 * 所以 `animate-*` 这一族**不在 `@utility` 里**。
 *
 * 这一条是实测出来的，不是推的：写第一版探针时只扫 `@utility`，
 * `animate-in` 当场被判「找不到来源」——**差点新造一个假红**。
 *
 * ────────────────────────────────────────────────────────────
 * ## 判据为什么能红（防死代码）
 * ────────────────────────────────────────────────────────────
 *
 * 形状判据（`ANIMATE_SHAPE`）是**写死的语义域**，与包提供的内容**无关**；
 * 而 resolve 查的是**包**。两者不对称，所以判据有红的可能：
 *
 * - 包升级删/改了某族（`blur-in` 没了）⇒ `blur-in-0` 匹配形状、resolve 失败 ⇒ **红**
 * - 包整个没装 ⇒ U2 先拦，报「判据不可用」（不是「类不存在」）
 *
 * 另有一条 U5 防**逆向空转**：源码里一个动画类都没扫到（`N === 0`）⇒ 报
 * 「判据失去对象」并退码 1。
 * 这是 #737 记过的病：`check-tokens.mjs` 第一版没锚行首，**扫了 6514 行却报通过，
 * 实际一条都没匹配上**。「扫了多少行」看着正常，不等于拦住了东西。
 * 将来源码真的不用动画类了 ⇒ 这道闸门该退休（删掉它），而不是让它永远绿着。
 *
 * ## 一个刻意的取舍：注释里的类名也算「引用」
 *
 * 扫描是**按行全文正则**，不解析 `class` 属性。于是注释 / 文档里提到的类名也会
 * 被算成一次引用 —— 实测 `src/tailwind.css` 那段 #446 的说明里就有 5 个
 * （`animate-in` / `fade-in-0` / `zoom-in-95` / `animate-out` / `fade-out-0`）。
 *
 * **为什么不做字符串/注释解析器**：注释里提到某个族而包里没有 ⇒ 那段注释本身
 * 就在教人用一个不存在的类，报了是对的（文档与包的一致性）。为一个罕见形态写
 * 一个 50 行状态机，收益抵不上它自己出 bug 的风险。
 *
 * ⚠️ 唯一跳过的是含 `*` 的 token（`slide-in-from-*`）—— 那是讲概念的抽象写法，
 *    不是真类名。若把它当引用，会永远解析不到（包里没有星号族）。
 *
 * ⚠️ 同理，注释里写 `fade-in-0` 而包升级删了 `fade-in` 族时，这条会跟着红。
 *    那不是误报：注释该改。
 *
 * ## 退出码
 *
 * 恒阻塞，**不读 `GATES_BLOCKING`** —— 这条闸门没有基线制、没有存量债，
 * 不存在「报告模式」这种中间态。加一个开关就等于给它留一条静默变松的路。
 */

import { readFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { join, dirname, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const NODE_MODULES = join(ROOT, "node_modules");
const PKG_DIR = join(NODE_MODULES, "tw-animate-css");

const RED = "\x1b[31m";
const GREEN = "\x1b[32m";
const YELLOW = "\x1b[33m";
const DIM = "\x1b[2m";
const BOLD = "\x1b[1m";
const OFF = "\x1b[0m";

/**
 * 动画类的**形状** —— 只覆盖 `tw-animate-css` 的语义域。
 *
 * ⚠️ 这是**人定的语义边界**，不是从包里推导出来的。
 *    正因为它不依赖包，resolve 查包时才可能出现「形状像、包里没有」⇒ 判据能红。
 *
 * ⚠️ 故意不收 `delay-` / `duration-` / `running` / `paused` / `repeat-` /
 *    `direction-` / `fill-mode-` / `play-state-` / `animation-duration-`：
 *    它们与 Tailwind 原生类名（或通用语义词）重叠，收进来就是一片假红。
 *    代价是这几族「包缺了也发现不了」—— 如实记在这里，不装作覆盖了。
 */
const ANIMATE_SHAPE =
  /(?<![\w-])((?:animate-(?:in|out|accordion-down|accordion-up|collapsible-down|collapsible-up|caret-blink)|(?:fade|zoom|spin|blur)-(?:in|out)|slide-(?:in-from|out-to)-(?:top|bottom|left|right|start|end))(?:[\w-]+)?)/g;

/** 源码扫描范围：样式、模板、以及可能拼类名的脚本 */
const SCAN_EXT = [".svelte", ".css", ".ts", ".js"];

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (SCAN_EXT.some((e) => name.endsWith(e))) out.push(p);
  }
  return out;
}

// ────────────────────────────────────────────────────────────
// 兜底层：包到底在不在、能不能读。任一不成立 ⇒ 「判据不可用」
// ────────────────────────────────────────────────────────────

/**
 * 读包的 CSS 入口。
 *
 * ⚠️ **不硬编码 `dist/tw-animate.css`**：包一升级改了产物路径，硬编码就跟不上，
 *    闸门会静默变松（以为读到了、其实读的是不存在的文件 ⇒ 这里会报 U3，还好；
 *    更坏的是「读到了旧路径但内容变了」）。跟着包自己的声明走。
 *
 * 顺序：`exports["."].style` → `main` → `dist/` 下所有 `.css` 并集。
 */
function readPackageCss() {
  if (!existsSync(NODE_MODULES)) {
    return {
      ok: false,
      why: `node_modules 整个不存在 —— 读不到 tw-animate-css，任何「这个动画类不存在」的结论都是瞎猜`,
      fix: "cd crates/legion-webui && npm ci",
    };
  }
  if (!existsSync(PKG_DIR)) {
    return {
      ok: false,
      why: `node_modules/tw-animate-css 不存在 —— 包没装（或装了一半），动画类在运行时全是死的`,
      fix: "cd crates/legion-webui && npm ci",
    };
  }

  const tried = [];
  let entry = null;
  try {
    const pkg = JSON.parse(readFileSync(join(PKG_DIR, "package.json"), "utf8"));
    const ex = pkg.exports?.["."];
    const declared = (typeof ex === "string" ? ex : ex?.style ?? ex?.default) ?? pkg.main;
    if (declared) {
      const p = join(PKG_DIR, declared);
      tried.push(relative(ROOT, p));
      if (existsSync(p)) entry = p;
    }
  } catch (e) {
    tried.push(`package.json 读不动（${e.message}）`);
  }

  if (!entry) {
    // 退路：包里所有 .css 并起来读。宁可多读，不漏。
    const dist = join(PKG_DIR, "dist");
    if (existsSync(dist)) {
      const css = readdirSync(dist)
        .filter((n) => n.endsWith(".css"))
        .map((n) => join(dist, n));
      if (css.length) {
        tried.push(`dist/*.css（${css.length} 个）`);
        return { ok: true, text: css.map((p) => readFileSync(p, "utf8")).join("\n") };
      }
    }
    return {
      ok: false,
      why: `tw-animate-css 装是装了，但找不到它的 CSS 产物（找过：${tried.join(" / ") || "无声明"}）`,
      fix: "cd crates/legion-webui && npm ci（包升级可能改了产物路径，值得看一眼包的 exports）",
    };
  }

  return { ok: true, text: readFileSync(entry, "utf8") };
}

// ────────────────────────────────────────────────────────────
// 解析「包里提供了哪些动画族」
// ────────────────────────────────────────────────────────────

/**
 * @typedef {{ name: string, wild: boolean, from: string }} Family
 *   `wild=true` 表示 `@utility fade-in-*` 这种任意值通配（匹配 `fade-in` 及 `fade-in-<任何>`）
 */

function harvestFamilies(css) {
  /** @type {Family[]} */
  const families = [];

  // ① `@utility <name>{` / `@utility <name>-*{`
  //    ⚠️ 包里是**压缩成一行**的，不能用按行匹配。
  for (const m of css.matchAll(/@utility\s+(-?[\w-]+?)(-\*)?\s*\{/g)) {
    families.push({ name: m[1], wild: Boolean(m[2]), from: `@utility ${m[1]}${m[2] ?? ""}` });
  }

  // ② `@theme` 里的 `--animate-<name>:` ⇒ 生成 `animate-<name>`
  //    ⚠️ 这一支是实测补上的：只扫 `@utility` 时 `animate-in` 会被判「找不到来源」。
  for (const m of css.matchAll(/--animate-([\w-]+)\s*:/g)) {
    families.push({ name: `animate-${m[1]}`, wild: false, from: `--animate-${m[1]}` });
  }

  return families;
}

/** 源码里的类名能否在包里找到来源 */
function resolveFamily(cls, families) {
  for (const f of families) {
    if (f.wild ? cls === f.name || cls.startsWith(f.name + "-") : cls === f.name) return f;
  }
  return null;
}

// ────────────────────────────────────────────────────────────
// 主流程
// ────────────────────────────────────────────────────────────

const pkg = readPackageCss();
if (!pkg.ok) {
  console.error(
    [
      `${RED}${BOLD}✗ 判据不可用${OFF} —— 动画类存在性**没法判**，不是「都合规」。`,
      "",
      `  ${DIM}${pkg.why}${OFF}`,
      "",
      `${GREEN}怎么修${OFF}`,
      "",
      `  ${BOLD}${pkg.fix}${OFF}`,
      "",
      `  ${YELLOW}⚠️ 别因为这句话是「不可用」就当它没红 —— 它的退码是 1，会拦住 CI。${OFF}`,
      `  ${YELLOW}   缺依赖时给一个确定的错答案（「这些类不存在」）比不给答案更坏。${OFF}`,
    ].join("\n")
  );
  process.exit(1);
}

const families = harvestFamilies(pkg.text);
if (families.length === 0) {
  console.error(
    [
      `${RED}${BOLD}✗ 判据不可用${OFF} —— 读到了 tw-animate-css 的 CSS，但从里面**一个动画族都没解析出来**。`,
      "",
      `  ${DIM}读到的内容 ${pkg.text.length} 字节。这是「解析逻辑失效」的信号，不是「包里没有动画」。${OFF}`,
      `  ${DIM}常见原因：包换了产物形态（比如不再用 @utility / @theme）。${OFF}`,
      "",
      "  去看一眼：",
      `    ${BOLD}node -e "const fs=require('fs');const s=fs.readFileSync('node_modules/tw-animate-css/dist/tw-animate.css','utf8');console.log(s.slice(0,2000))"${OFF}`,
    ].join("\n")
  );
  process.exit(1);
}

// ── 扫源码 ──
const SRC = join(ROOT, "src");
if (!existsSync(SRC)) {
  console.error(`${RED}✗ 判据不可用${OFF} —— ${relative(ROOT, SRC)} 不存在（跑错目录了？）`);
  process.exit(1);
}

/** @type {{ file: string, line: number, cls: string }[]} */
const hits = [];
for (const file of walk(SRC)) {
  const lines = readFileSync(file, "utf8").split("\n");
  lines.forEach((line, i) => {
    for (const m of line.matchAll(ANIMATE_SHAPE)) {
      const cls = m[1];
      // ⚠️ 跳过含 `*` 的 token：那是注释里的**抽象写法**（`slide-in-from-*` 讲概念），
      //    不是真类名。真类名不会有 `*`。
      if (cls.includes("*")) continue;
      // 去掉贪婪尾巴可能多吃进来的 `-`（`fade-in-` 后面直接跟引号时）
      const clean = cls.replace(/-+$/, "");
      hits.push({ file: relative(ROOT, file), line: i + 1, cls: clean });
    }
  });
}

// ── U5：逆向空转护栏 ──
if (hits.length === 0) {
  console.error(
    [
      `${YELLOW}${BOLD}⚠️ 判据失去对象${OFF} —— 扫了 ${walk(SRC).length} 个文件，**一个动画类都没匹配上**。`,
      "",
      `  ${DIM}这道闸门靠「源码里真有动画类」才有意义。匹配到 0 个时它的绿不构成任何证据${OFF}`,
      `  ${DIM}（#737 记过：check-tokens 第一版扫了 6514 行却报通过，实际一条都没匹配上）。${OFF}`,
      "",
      "  两种可能，必须人判：",
      `    ① ${BOLD}形状判据过时了${OFF}（源码换了写法）⇒ 改 ${BOLD}ANIMATE_SHAPE${OFF}`,
      `    ② ${BOLD}项目真的不再用 tw-animate-css${OFF} ⇒ 这道闸门该退休，删掉它和它的 CI 步骤`,
      "",
      `  ${YELLOW}退码 1 是故意的：让它红着，人必须来做一个决定，而不是永远绿着假装在守。${OFF}`,
    ].join("\n")
  );
  process.exit(1);
}

// ── A1 判定 ──
const violations = [];
for (const h of hits) {
  const fam = resolveFamily(h.cls, families);
  if (!fam) violations.push(h);
}

if (violations.length > 0) {
  const uniq = [...new Set(violations.map((v) => v.cls))].sort();
  const out = [
    `${RED}${BOLD}✗ ${violations.length} 处动画类在 tw-animate-css 里找不到来源${OFF}`,
    "",
    `  ${DIM}包的版本：${(() => {
      try {
        return JSON.parse(readFileSync(join(PKG_DIR, "package.json"), "utf8")).version;
      } catch {
        return "未知";
      }
    })()} ／ 解析到 ${families.length} 个族${OFF}`,
    "",
  ];
  for (const v of violations) {
    out.push(`  ${v.file}:${v.line}  ${BOLD}${v.cls}${OFF}`);
  }
  out.push(
    "",
    `  ${DIM}这些类名形状上属于 tw-animate-css 的语义域（${uniq.length} 个不同的类），`,
    `  但包里没有对应的 @utility / --animate-* 定义 ⇒ 渲染时它们**什么都不会发生**，`,
    `  而且**不报错、不影响构建**（这正是 #446 藏了很久的原因）。${OFF}`,
    "",
    `${GREEN}怎么修${OFF}`,
    "",
    `  ${BOLD}cd crates/legion-webui && npm ci${OFF}   ${DIM}（先排除「包装歪了」）${OFF}`,
    "",
    `  ${DIM}装完还红 ⇒ 是在真的用了包里没有的族：${OFF}`,
    `    ① 改类名（对照 node_modules/tw-animate-css/dist/tw-animate.css 里的 @utility）`,
    `    ② 或在 src/tailwind.css 里自己 @utility 定义它`,
    `    ③ 若是包升级删掉了某个族，看一眼包的 CHANGELOG 再决定`,
    "",
    `  ${YELLOW}⚠️ 别改 ANIMATE_SHAPE 来让它变绿 —— 那是把闸门关掉，不是修好。${OFF}`
  );
  console.error(out.join("\n"));
  process.exit(1);
}

// ── 绿 ──
const uniqCls = new Set(hits.map((h) => h.cls));
console.log(
  [
    `${GREEN}✅ 动画类校验通过${OFF} —— ${hits.length} 处引用 / ${uniqCls.size} 个不同的类，全部能在 tw-animate-css 里找到来源。`,
    `   ${DIM}包里解析到 ${families.length} 个族（@utility ${families.filter((f) => f.from.startsWith("@utility")).length} 个 + --animate-* ${families.filter((f) => f.from.startsWith("--animate")).length} 个）${OFF}`,
  ].join("\n")
);
process.exit(0);
