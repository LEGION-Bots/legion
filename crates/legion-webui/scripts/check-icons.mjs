#!/usr/bin/env node
/**
 * 图标纪律校验 —— 两条，都是**基线制**（只拦新增）。
 *
 * | # | 管什么 | 机制 |
 * |---|---|---|
 * | ① | **emoji / 符号当图标用**（模板区里的 `✕` `★` `⚠` `▶` …） | 基线制（`icons-baseline.json`） |
 * | ①b | **ASCII 图案当图标用**（`[|]` `[_]` `[+]` …）—— #841 补 | 跟 ① 同一个计数器 |
 * | ② | **手写 `<svg>`**（把路径数据直接写进 `.svelte`） | 基线制（`icons-baseline.json`） |
 *
 * ⚠️ **①b 是补洞补出来的（2026-11-22，#841）**：① 原来只有 Unicode 区间，
 *    `[|]` 这种 **ASCII** 图案压根不在扫描面里 —— 模板区放一个 `[|]`，闸门 14 → 14
 *    零增长；换成 `✕` 立刻 0 → 1 打红。⇒ 那拐真正拦住 `[|]` 的是单测里那条
 *    `not.toMatch(/\[\|\]/)`，**闸门的绿对 ASCII 图案不构成证据**。
 *
 * ## 为什么要有这个（煊 2026-11-12）
 *
 * > 我觉得可以加门禁？ 禁止前端emoji
 * > 禁止手写图标，即便要手写也要统一svg放到一个icons 里引入而不是写死 svelte 里面
 *
 * 两件事分开说：
 *
 * · **emoji 当图标**：`✕` 和 `<X />` 在**深色主题下跳色 / 尺寸对不齐 / 读屏器念成
 *   「乘号」**。而且它不能跟着 `currentColor` 走 —— 想让它变灰就得改字符。
 * · **手写 `<svg>`**：一段 path 数据写死在组件里，**别处要用只能复制**。
 *   复制出去之后改一处漏一处，最后同一个图标有三个版本、粗细还不一样。
 *
 * ## ✅ 正确做法（判据，别只记「不许」）
 *
 * 1. **先查 lucide** —— `@lucide/svelte` 是 shadcn-svelte 的官方搭配，
 *    `X` / `Star` / `AlertTriangle` / `Play` / `Check` / `Plus` 这些全都有。
 * 2. lucide 里确实没有的 → 把 SVG 字符串放进 **`icons.ts`**（就近：
 *    `src/lib/todo/icons.ts` 就是现成的先例），组件里 import 那个常量。
 * 3. **sprite（`<use href="#i-xxx">`）豁免** —— 那正是「统一放进 icons 里」的做法之一，
 *    不是写死。
 *
 * ## ⚠️ 只管「模板区」和「文案值」，注释一概不管
 *
 * 这个仓库的注释里 `⚠️` `⭐` `⇒` 是**判据标记语法**，全仓 200+ 个文件在用
 * （`⚠️` = 坑 / `⭐` = 判据 / `❌` = 不做的事）。
 * **禁掉它们等于把文档废掉** —— 所以扫描范围严格限定：
 *
 * | 扫 | 不扫 |
 * |---|---|
 * | 模板区（最后一个 `</script>` 之后、第一个 `<style>` 之前） | `<script>` 块（含 JSDoc） |
 * | 剥掉 HTML 注释和内联处理器里的 `//` 注释 | `<style>` 块 |
 * | — | `src/lib/i18n/messages/*.ts`（**那是文案不是图标**，煊 2026-11-12 拍板留着） |
 * | — | `src/lib/components/ui/**`（shadcn 基元，官方代码） |
 *
 * ## ⚠️ 为什么是基线制而不是硬拦
 *
 * 煊：「不用硬栏，有提示就行。」
 *
 * 存量 15 处符号 + 12 处手写 svg（`RecordsDialog.svelte` 一个文件占 15 处）。
 * 硬拦 = 当天全红 = 没人有动力修。基线制让**新增停止**，存量跟着「重做那个组件」
 * 自然清掉 —— 跟 `check-tokens` 的四条闸门是同一套判据：
 * **重做时痛不痛，取决于欠债是在停止增长，还是在持续增长。**
 *
 * ## ⚠️ 这个脚本本身有没有被验过「违规会红」？
 *
 * 有。`scripts/check-gates-negative.mjs` 里有对应的负向用例（`I1` / `I2` / `I3`）——
 * 落一个故意违规的 fixture 再删掉，断言这一条红。
 * 判据（`check-tokens` 的教训）：**一条闸门如果没被验过「违规会红」，它的绿不构成证据。**
 *
 * ## 用法
 *
 *     npm run check:icons
 *     ICONS_BLOCKING=1 npm run check:icons    # 变成阻塞（CI 里暂不开启）
 *     npm run icons:baseline                  # 重刷基线（只在**欠债减少**时用）
 *
 * ⚠️ **`icons:baseline` 走 `--baseline` 参数，不是 `rm + 跑一次`。**
 *    `check-tokens` 用的是 `rm -f baseline && node check-tokens.mjs` 那个 trick，
 *    我照抄后实测**写出来是空基线** —— 因为「基线文件不存在」时我让它写了个空壳
 *    然后继续比对，于是所有存量都成了「新增」，基线却还是空的。
 *    ⇒ 判据：**「重刷基线」是一个独立的动作，不要拿「基线不存在」这个状态去兼。**
 *    这里明写 `--baseline`：扫描 → 直接把当前数字写盘 → 退出 0，不比对。
 */

import { readFileSync, writeFileSync, readdirSync, statSync } from "node:fs";
import { join, relative, dirname } from "node:path";
import { fileURLToPath } from "node:url";

// ⚠️ 增长明细的渲染跟 `check-tokens.mjs` **共用一份**（#1370）。
//    下面这段注释以前写着「两份拷贝会漂，但只漂文案、不会误判」——
//    对 BASELINE_POLICY 那种纯提示文案成立；但**定位逻辑**漂了就是
//    「修了 token 闸门、图标闸门继续指错行」。逻辑不重复，文案随便重复。
import { formatRegression } from "./lib/baseline-report.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SRC = join(ROOT, "src");
const BASELINE = join(ROOT, "scripts", "icons-baseline.json");

/** 有问题也 exit 0（只是打印）。跟 `check-tokens.mjs` 的开关同名同语义。 */
const BLOCKING = process.env.ICONS_BLOCKING === "1";

/**
 * 基元目录 —— 整个豁免。
 *
 * ⚠️ shadcn 的 `ui/` 是 vendored 官方代码（`npx shadcn-svelte add` 会重新生成），
 *    改它下次更新就白改。而且它内部本来就 import lucide，不是手搓。
 */
const EXEMPT_PREFIXES = ["src/lib/components/ui/"];

/**
 * 字符图标。
 *
 * ⚠️ **收窄过**：第一版用了「所有非 ASCII 非 CJK 符号」，把 `·`（间隔号）、
 *    `–`（en dash）、`−`（减号）都算成图标了 —— 那些是排版字符，不是图标。
 *
 * ⚠️ **不包含箭头**（`→` `←`）：`"30s → 0s"` 这种是**文案里的表达**，
 *    不是「拿箭头当图标」。区分不了的话宁可放过 —— 假阳性会让人关掉闸门。
 */
const CHAR_ICONS =
  "[" +
  "\\u{1F000}-\\u{1FAFF}" + // 表情 / 杂项符号（🀀-🫿）
  "\\u{2600}-\\u{27BF}" + // 杂项符号 + dingbats（★ ✕ ✓ ⚠ ❌ ✂ ▶…）
  "\\u{2B00}-\\u{2BFF}" + // 杂项符号和箭头（⬛ ⭐…）
  "\\u{25A0}-\\u{25FF}" + // 几何图形（● ○ ■ □ ◆）
  "\\u{FE0F}" + // 变体选择符（⚠️ 里那个，跟着前一个字符走）
  "]";

const CHAR_RE = new RegExp(CHAR_ICONS, "gu");

/**
 * ASCII 图案图标 —— 方括号里包 1–3 个**纯标点**：`[|]` `[_]` `[ ]` `[+]` …
 *
 * ⚠️ 为什么单独一条：`CHAR_ICONS` 全是 Unicode 区间，**ASCII 天生不在扫描面里**
 *    （#841 实测：模板区放 `[|]`，闸门 14 → 14 零增长）。
 *
 * ⚠️ **只收标点，不收字母数字** —— `[x]` 看着最像复选框图标，但 `x` 在模板区是
 *    合法的数组下标变量（`{list[x]}`）。**区分不了就放过**：假阳性会让人关掉闸门
 *    （跟上面「不包含箭头」是同一条判据）。同理 `[-1]` 因为含数字也不匹配。
 */
const ASCII_ICON_RE = /\[[ |_+\-=*#<>]{1,3}\]/g;

/**
 * 模板区 —— 最后一个 `</script>` 之后、第一个 `<style>` 之前。
 *
 * ⚠️ 用**最后一个** `</script>`：一个组件可以有两个 script
 *    （`<script module>` + `<script>`），用第一个会把第二个也算成模板。
 */
function templateRegion(text) {
  const lines = text.split("\n");
  let start = 0;
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].includes("</script>")) start = i + 1;
  }
  let end = lines.length;
  for (let i = start; i < lines.length; i++) {
    if (/<style[^>]*>/.test(lines[i])) {
      end = i;
      break;
    }
  }
  return { lines: lines.slice(start, end), startLine: start + 1 };
}

/**
 * 剥注释 —— 两种都要剥，而且**踩过才知道两种都要**：
 *
 * 1. **HTML 注释**：模板里 `<-- ⚠️ 这里不能这么写 -->` 是判据，不是图标
 * 2. **内联处理器里的 `//` 注释**：Svelte 的 `onkeydown={(e) => { ... }}` 可以跨多行，
 *    里面 `// ⚠️ 同标题` 跟 HTML 注释长得完全不一样 —— 第一版只剥 HTML 注释，
 *    于是 `TodoDrawer.svelte` 报了 4 处**假阳性**。
 *
 * ⚠️ 剥 `//` 要避开协议：`https://x` 里的 `//` 不是注释（`(?<!:)` 挡住）。
 */
function stripComments(lines) {
  const out = [];
  let inHtmlComment = false;
  let inBlockComment = false;

  for (const line of lines) {
    let s = line;

    // ⓪ JS 块注释 `/* ... */`（可跨行）
    //
    // ⚠️ 2026-11-12 补：这一条是**踩出来的**。
    //    我在 `App.svelte` 的 `tooltipContentProps={{ /* 长注释 */ hidden: ... }}`
    //    里写了含 `⭐` / `⚠️` 的说明 ⇒ 闸门报「字符图标增长 0 → 5」，
    //    全是**假阳性**（那是 `{}` 表达式里的 JS 注释，不是模板文本）。
    //
    //    模板区的注释有三种写法，之前只剥了一种半：
    //      · `<!-- -->`  HTML 注释      ✅ 有
    //      · `//`       表达式里的行注释 ✅ 有
    //      · `/* */`    表达式里的块注释 ❌ 缺这个
    //
    // ⚠️ 顺序要在 ② `//` **之前**处理，否则 `/* a // b */` 会先被 `//` 切断，
    //    `*/` 配对不上，把后面整段代码当注释吞掉。
    //    ⇒ 但如果本行 `//` 出现在 `/*` **之前**，那 `/*` 是行注释里的文字，不能当块注释。
    if (inBlockComment) {
      const end = s.indexOf("*/");
      if (end === -1) {
        s = "";
      } else {
        s = s.slice(end + 2);
        inBlockComment = false;
      }
    }
    for (;;) {
      const start = s.indexOf("/*");
      if (start === -1) break;
      const lineComment = s.search(/(?<!:)\/\//);
      if (lineComment !== -1 && lineComment < start) break;
      const end = s.indexOf("*/", start + 2);
      if (end === -1) {
        s = s.slice(0, start);
        inBlockComment = true;
        break;
      }
      s = s.slice(0, start) + s.slice(end + 2);
    }
    if (!s.trim()) {
      out.push(s);
      continue;
    }

    // ① HTML 注释（可跨行）
    if (inHtmlComment) {
      const end = s.indexOf("-->");
      if (end === -1) {
        s = "";
      } else {
        s = s.slice(end + 3);
        inHtmlComment = false;
      }
    }
    for (;;) {
      const start = s.indexOf("<!--");
      if (start === -1) break;
      const end = s.indexOf("-->", start + 4);
      if (end === -1) {
        s = s.slice(0, start);
        inHtmlComment = true;
        break;
      }
      s = s.slice(0, start) + s.slice(end + 3);
    }

    // ② 行尾 `//` 注释（避开 `https://`）
    const slashes = s.search(/(?<!:)\/\//);
    if (slashes !== -1) s = s.slice(0, slashes);

    out.push(s);
  }

  return out;
}

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else if (name.endsWith(".svelte")) out.push(p);
  }
  return out;
}

// ────────────────────────────────────────────────────────────
// 扫描
// ────────────────────────────────────────────────────────────

const charCounts = {}; // { "src/x.svelte": 3 }
const charDetails = []; // { file, line, char, text }
const svgCounts = {}; // { "src/x.svelte": 15 }
const svgDetails = []; // { file, line, text }

for (const file of walk(SRC)) {
  const rel = relative(ROOT, file).split("\\").join("/");
  if (EXEMPT_PREFIXES.some((p) => rel.startsWith(p))) continue;

  const raw = readFileSync(file, "utf8");
  const { lines, startLine } = templateRegion(raw);
  const code = stripComments(lines);

  // ① 字符图标（① Unicode 符号 / ①b ASCII 图案 —— 同一个计数器，同一套基线）
  code.forEach((line, i) => {
    for (const m of line.matchAll(CHAR_RE)) {
      charCounts[rel] = (charCounts[rel] ?? 0) + 1;
      charDetails.push({
        file: rel,
        line: startLine + i,
        char: m[0],
        text: lines[i].trim().slice(0, 100),
      });
    }
    for (const m of line.matchAll(ASCII_ICON_RE)) {
      charCounts[rel] = (charCounts[rel] ?? 0) + 1;
      charDetails.push({
        file: rel,
        line: startLine + i,
        char: m[0],
        text: lines[i].trim().slice(0, 100),
      });
    }
  });

  /*
   * ② 手写 `<svg>`
   *
   * ⚠️ **sprite 豁免**：`<svg><use href="#i-xxx"/></svg>` 是「引用一个已有的 symbol」，
   *    正是我们想让人做的形态（图标集中在一处）。只有**内容**写在这儿才算违规。
   *
   * ⚠️ 要跨行匹配：`<svg` 和 `</svg>` 中间隔十几行是常态（`RecordsDialog` 就是）。
   */
  const joined = code.join("\n");
  for (const m of joined.matchAll(/<svg\b[^>]*>([\s\S]*?)<\/svg>/g)) {
    const inner = m[1];
    if (/<use\b/.test(inner)) continue; // sprite 引用，豁免
    const line = startLine + joined.slice(0, m.index).split("\n").length - 1;
    svgCounts[rel] = (svgCounts[rel] ?? 0) + 1;
    svgDetails.push({ file: rel, line, text: lines[line - startLine]?.trim().slice(0, 100) ?? "" });
  }
}

// ────────────────────────────────────────────────────────────
// 基线比对
// ────────────────────────────────────────────────────────────

/**
 * ⚠️ 基线文件**不存在**时：写一份空的然后退出，不报错。
 *    否则第一次 clone 下来跑闸门就是红的（而且没人知道该怎么变绿）。
 */
function loadBaseline() {
  try {
    return JSON.parse(readFileSync(BASELINE, "utf8"));
  } catch {
    /*
     * ⚠️ 基线不存在时写的是**当前状态**，不是空壳。
     *
     * 写空壳的话，存量全成了「新增」⇒ 刚 clone 下来第一次跑就是 15 处红，
     * 而且没人知道该怎么变绿（这跟「规矩一开始就把人挡住」是同一个病，
     * 见 check-tokens.mjs 文件头那段）。
     */
    const fresh = {
      _note: NOTE,
      charIcons: Object.fromEntries(Object.entries(charCounts).sort()),
      svg: Object.fromEntries(Object.entries(svgCounts).sort()),
    };
    writeFileSync(BASELINE, JSON.stringify(fresh, null, 2) + "\n");
    console.log(`ℹ️  基线不存在，已按当前状态生成：${relative(ROOT, BASELINE)}`);
    return fresh;
  }
}

const NOTE = [
  "图标纪律的欠债基线（check-icons.mjs）。",
  "",
  "charIcons = 模板区里拿字符当图标用的处数（✕ ★ ⚠ ▶ ❌ …）",
  "svg       = 模板区里手写 <svg> 的处数（内容写死在组件里，不含 sprite 引用）",
  "",
  "⚠️ 这两个数只能**降**。要清哪个文件，就把那个组件的图标换成 lucide 或 icons.ts，",
  "   然后跑 npm run icons:baseline 重刷。",
  "⚠️ 别为了让闸门绿而手工改小这里的数字 —— 那是把仪表盘砸了。",
  "⚠️ 注释里的 ⚠️ ⭐ ⇒ 是**判据标记**，不算图标，不在统计范围。",
];

/**
 * `--baseline`：把**当前扫描结果**直接写盘，不比对、不报错。
 *
 * ⚠️ 跟「基线不存在就写空壳」是两件事，别混（见文件头那段踩坑）。
 */
if (process.argv.includes("--baseline")) {
  const payload = {
    _note: NOTE,
    charIcons: Object.fromEntries(Object.entries(charCounts).sort()),
    svg: Object.fromEntries(Object.entries(svgCounts).sort()),
  };
  writeFileSync(BASELINE, JSON.stringify(payload, null, 2) + "\n");
  const c = Object.values(charCounts).reduce((a, b) => a + b, 0);
  const v = Object.values(svgCounts).reduce((a, b) => a + b, 0);
  console.log(`✅ 基线已重刷：字符图标 ${c} 处 / ${Object.keys(charCounts).length} 个文件，手写 SVG ${v} 处 / ${Object.keys(svgCounts).length} 个文件`);
  console.log(`   ${relative(ROOT, BASELINE)}`);
  process.exit(0);
}

const baseline = loadBaseline();

/**
 * ⭐ **基线涨了之后的规矩**（#683）—— 跟 `check-tokens.mjs` 的 `BASELINE_POLICY` **同文**。
 *
 * ⚠️ 两份拷贝是有代价的（会漂）。但这两个脚本是**独立入口**
 * （`npm run check:tokens` / `check:icons` 分开跑），抽公共模块要新建文件 + 两处 import，
 * 而这段文案只在**红灯时**才打印 —— 漂了也只是提示文案不一致，不会误判。
 *
 * 真到了要改的那一天，两处一起改（搜 `涨了怎么办` 能同时找到两份）。
 */
const BASELINE_POLICY = `
涨了怎么办（按优先级）：

  ① **能在同一个 PR 里修掉的 ⇒ 当场修，不许刷基线。**

  ② **修不了 / 会改外观的 ⇒ 显式刷基线**，并在 commit message 里写明：
     新增 N 处、理由 Y、留谁来还、跟哪个 issue。
     刷基线的 PR 正文必须列清楚「欠的是什么、为什么这次不修」。

  ③ ⛔ **为了让闸门绿而手工改小数字** —— 那是把仪表盘砸了。
     数字只能通过「真把债还了」或「② 显式刷」来变。

刷基线：npm run token:baseline  /  npm run icons:baseline`;

function checkBaseline({ label, key, counts, details, guide, help }) {
  const base = baseline[key] ?? {};
  const regressions = [];
  const improved = [];

  const files = new Set([...Object.keys(base), ...Object.keys(counts)]);
  for (const file of files) {
    const n = counts[file] ?? 0;
    const b = base[file] ?? 0;
    if (n > b) regressions.push({ file, got: n, base: b, over: n - b });
    else if (n < b) improved.push({ file, got: n, base: b });
  }

  if (regressions.length > 0) {
    console.error(`\n❌ ${label}增长 —— ${guide}\n`);
    for (const r of regressions.sort((a, b) => b.over - a.over)) {
      // ⚠️ 标题行也由 formatRegression 打（整块一个单元，好独立验）。
      console.error(
        formatRegression({
          file: r.file,
          base: r.base,
          got: r.got,
          over: r.over,
          details,
        })
      );
    }
    console.error(`\n${help}\n`);
    console.error(BASELINE_POLICY);
    return { failed: true, improved };
  }

  const total = Object.values(counts).reduce((a, b) => a + b, 0);
  console.log(`✅ ${label}校验通过（现有基线 ${Object.values(base).reduce((a, b) => a + b, 0)} 处，无增长；实际 ${total} 处）`);
  return { failed: false, improved };
}

const HOW_TO_FIX = `正确做法（三选一，按优先级）：
  ① 先查 lucide —— @lucide/svelte 是 shadcn-svelte 的官方搭配
     X / Star / AlertTriangle / Play / Check / Plus / Scissors 全都有
     import { X } from "@lucide/svelte";
  ② lucide 里确实没有 → SVG 字符串放进 icons.ts，组件里 import 那个常量
     先例：src/lib/todo/icons.ts（这一族本来就这么做的）
  ③ sprite（<svg><use href="#i-xxx"/></svg>）也可以 —— 闸门豁免它

⚠️ 注释里的 ⚠️ ⭐ ⇒ 是判据标记，不管。这个闸门只管**模板区**。`;

let failed = false;

// ① 字符图标
const charResult = checkBaseline({
  label: "字符图标",
  key: "charIcons",
  counts: charCounts,
  details: charDetails,
  guide: "模板区不要拿字符当图标",
  help: `拿 \`✕\` \`★\` 当图标的问题：
  · 深色主题下**跳色**（emoji 自带颜色，不跟 currentColor）
  · 字号一变**尺寸对不齐**
  · 读屏器念成「乘号」「五角星」，不是「关闭」「收藏」

${HOW_TO_FIX}`,
});
failed ||= charResult.failed;

// ② 手写 svg
const svgResult = checkBaseline({
  label: "手写 SVG",
  key: "svg",
  counts: svgCounts,
  details: svgDetails,
  guide: "图标要放 icons.ts，不要写死在组件里",
  help: `一段 path 写死在组件里，**别处要用只能复制** —— 复制出去之后
改一处漏一处，最后同一个图标有三个版本、粗细还不一样。

${HOW_TO_FIX}`,
});
failed ||= svgResult.failed;

// 变好的提示
for (const [label, r] of [
  ["字符图标", charResult],
  ["手写 SVG", svgResult],
]) {
  if (r.improved.length === 0) continue;
  console.log(`\n💡 ${r.improved.length} 个文件的${label}欠债少了 —— 可以更新基线：`);
  for (const i of r.improved) console.log(`   ${i.file}: ${i.base} → ${i.got}`);
  console.log(`   npm run icons:baseline`);
}

if (failed && !BLOCKING) {
  console.log("\nℹ️  **报告模式**：上面这些不阻塞交付（ICONS_BLOCKING=1 可切回阻塞）。");
  console.log("   煊 2026-11-12：「不用硬栏，有提示就行。」但**欠债要停止增长**。\n");
}

process.exit(BLOCKING && failed ? 1 : 0);
