#!/usr/bin/env node
/**
 * 间距字面量校验 —— 拦「组件里写死间距」。
 *
 * ## 为什么要有这个（2026-10-25 加）
 *
 * 普查发现：组件里 `padding/margin/gap` **共 328 处**，
 * 实际用到的值有 **12 种**（1, 2, 4, 5, 6, 7, 8, 9, 10, 12, 14, 20）。
 *
 * ⇒ 那是 **有词汇、没语法**：每个组件都在即兴决定间距，
 *    造出来都不违法，但不构成一种语言。换设计风格时就得逐处改。
 *
 * ## ⚠️ 为什么用「基线」而不是直接全拦
 *
 * 328 处全拦 = **当天全红**，谁也不会有动力修（规矩一开始就把人挡住，
 * 人第一反应是关掉规矩）。
 *
 * ⇒ 记下**当前的欠债数**（`spacing-baseline.json`），之后：
 *   - 某个文件的间距字面量 **超过基线** ⇒ ❌ 报错（新增的不许有）
 *   - **少于基线** ⇒ ✅ 变好了，提示更新基线
 *
 * ⭐ 判据：**重做时痛不痛，取决于欠债是在停止增长，还是在持续增长。**
 *    现在停止增长，成本就是固定的。
 *
 * ## 规则
 *
 * ```css
 * gap: var(--sp-2);      // ✅ 走 token
 * gap: 10px;             // ❌ 新增会被拦
 * margin: 0;             // ✅ 0 和 auto 允许
 * ```
 *
 * ⚠️ 上面示例故意用 `//` 而不是 CSS 注释 —— **JSDoc 里嵌 `*` + `/` 会提前结束块注释**。
 *    同类坑：2026-10-25 在 YAML 的 `run: |` 里写反斜杠 n 被转义成真换行，把块切断了。
 *    判据：**在「字符串里的字符串」外面写东西，先想转义/终止符。**
 *
 * ## 豁免
 *
 * 行内或上方 5 行内写 `spacing-exempt: <理由>`。
 *
 * 用法：`npm run check:tokens`
 */

import { readFileSync, readdirSync, statSync, writeFileSync, existsSync } from "node:fs";
import { join, relative } from "node:path";
// ⚠️ Windows: `new URL(...).pathname` 给出 `/C:/...`（带前导斜杠），
//    拼上 join 就变 `C:\C:\...` ⇒ 这两个闸门在 Windows 上从来没真跑过。
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");
const BASELINE = join(ROOT, "scripts", "spacing-baseline.json");

/** 色值字面量：hex / rgb() / rgba() / hsl() */
const COLOR_RE = /#[0-9a-fA-F]{3,8}\b|\brgba?\([^)]*\)|\bhsla?\([^)]*\)/g;

/**
 * 间距字面量：`padding: 10px` / `margin-top: 6px` / `gap: 8px` 等。
 *
 * ⚠️ 只认 `px` 数值 —— `0` / `auto` / `inherit` / `var(...)` 不算。
 * ⚠️ `calc()` 里含 px 也算（那同样是硬编码的值）。
 */
// ⚠️ **不锚行首** —— 第一版写了 `^\s*padding`，结果 `.a { padding: 10px; }`
//    这种「一行里既有选择器又有声明」的写法**全都漏掉了**（实测扫了 6514 行却报通过）。
//    ⇒ 判据：**闸门必须做负向验证**（故意写个违规的，看它红不红），
//      否则「扫了多少行」看着很正常，实际一条都没匹配上。
const SPACING_RE =
  /\b(?:padding|margin|gap|row-gap|column-gap)(?:-(?:top|right|bottom|left|inline|block)(?:-(?:start|end))?)?\s*:\s*([^;{}]+);/g;

/** 一行间距值里有没有「写死的 px」 */
function hasHardcodedPx(value) {
  // 去掉 var(...) 引用（`var(--sp-2)` 是走 token 的，不算）
  const withoutVars = value.replace(/var\([^)]*\)/g, "");
  return /\b\d+(?:\.\d+)?px\b/.test(withoutVars);
}

/** 豁免标记 */
const EXEMPT_RE = /(?:token-exempt|spacing-exempt)/;

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    // ⚠️ `.css` 也要扫 —— 否则「把样式抽到独立 CSS 文件」就成了**绕过校验的后门**。
    else if (name.endsWith(".svelte") || name.endsWith(".css")) out.push(p);
  }
  return out;
}

// ────────────────────────────────────────────────────────────
// ① 色值（硬规则，从 2026-10-15 起就是 0 容忍）
// ────────────────────────────────────────────────────────────
const colorProblems = [];
let scanned = 0;

// ────────────────────────────────────────────────────────────
// ② 间距（基线制，只拦「新增」）
// ────────────────────────────────────────────────────────────
const spacingCounts = {};
const spacingDetails = [];

for (const file of walk(SRC)) {
  const lines = readFileSync(file, "utf8").split("\n");
  // ⚠️ Windows: `relative()` 给的是**反斜杠**（`src\App.svelte`），
  //    而基线 JSON 里存的是正斜杠 ⇒ key 对不上 ⇒ 每个文件都被当成「基线 0 → 新增 N」⇒ 全红。
  //    （这不是假设：cet 在 #47 / check-i18n.mjs:97 修过**同一个病**，
  //      我重写这个脚本时没照抄他的修法 —— 2026-10-25 自纠。）
  const rel = relative(ROOT, file).split("\\").join("/");

  // ⚠️ `app.css` 是 **token 定义处**（那里写色值/间距是本职），跳过。
  if (file.endsWith("app.css")) continue;

  const isCss = file.endsWith(".css");
  let inStyle = isCss; // 纯 .css 文件整份都是样式
  let count = 0;
  let inBlockComment = false; // ⚠️ 块注释状态机，见下面的 `codeOnly`
  let inHtmlComment = false; // ⚠️ HTML 注释状态机，见下面的 `noHtml`

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];

    /**
     * ⚠️⚠️ **先剥 HTML 注释，再判断 `<style>`** —— 否则注释里提到 `<style>`
     * 就会把 `inStyle` 提前打开，把**模板区**当成样式扫。
     *
     * 实测踩到（2026-11-10，v18）：我在 App.svelte 的模板注释里写了一句
     *
     *     `--wb-overlay-w` 由 CSS 按 `data-tier` 给（见下方 `<style>`）…
     *
     * 闸门就在**这一行**打开了 `inStyle`，于是从 976 行到真正的 `<style>`（1146）
     * 之间 170 行模板全被当样式代码扫 —— 其中注释里的 issue 号 `#321`
     * 又被当成 3 位 hex 色值，报了一个**完全莫名其妙的假阳性**。
     *
     * ⇒ 判据同 #328 那次：**凡是按行做文本匹配的闸门，都得分清「注释」和「代码」**。
     *    那次只剥了 CSS 的 `/* *\/`，这次补上 HTML 的 `<!-- -->`。
     */
    let noHtml = line;
    if (inHtmlComment) {
      const end = noHtml.indexOf("-->");
      if (end === -1) {
        noHtml = "";
      } else {
        noHtml = noHtml.slice(end + 3);
        inHtmlComment = false;
      }
    }
    for (;;) {
      const start = noHtml.indexOf("<!--");
      if (start === -1) break;
      const end = noHtml.indexOf("-->", start + 4);
      if (end === -1) {
        noHtml = noHtml.slice(0, start);
        inHtmlComment = true;
        break;
      }
      noHtml = noHtml.slice(0, start) + noHtml.slice(end + 3);
    }

    if (!isCss) {
      if (/<style[^>]*>/.test(noHtml)) inStyle = true;
      if (/<\/style>/.test(noHtml)) inStyle = false;
    }
    if (!inStyle) continue;

    scanned++;

    /**
     * ⚠️ **先剥掉块注释再匹配** —— 注释里的内容不是样式声明。
     *
     * 实测踩到的假阳性：注释里写 issue 号 `#321`，
     * `321` 全是十六进制字符 ⇒ 被 `COLOR_RE` 当成 **3 位 hex 色值**。
     * 一次 PR 里 13 处注释 `（v17 / #321）` 全被报成「硬编码颜色」。
     *
     * 这不是新病 —— skill 里记过它的**镜像**形态：
     * 代码高亮那次，白名单检查没剥注释 ⇒ 注释里写的 `.hljs-operator`
     * 被算成「已定义」⇒ **假绿**。同一天的这个是**假红**。
     * ⇒ 判据：**凡是按行做文本匹配的闸门，都必须先分清「注释」和「代码」。**
     *
     * ⚠️ 故意**不**处理 `//` —— CSS 的 `url(http://…)` 会被误切。
     *    CSS 里本来就没有行注释，`.svelte` 的 `<style>` 块同理。
     */
    let codeOnly = line;
    if (inBlockComment) {
      const end = codeOnly.indexOf("*/");
      if (end === -1) {
        codeOnly = "";
      } else {
        codeOnly = codeOnly.slice(end + 2);
        inBlockComment = false;
      }
    }
    // 同一行里可能有多段，循环剥干净
    for (;;) {
      const start = codeOnly.indexOf("/*");
      if (start === -1) break;
      const end = codeOnly.indexOf("*/", start + 2);
      if (end === -1) {
        codeOnly = codeOnly.slice(0, start);
        inBlockComment = true;
        break;
      }
      codeOnly = codeOnly.slice(0, start) + codeOnly.slice(end + 2);
    }

    // 豁免检查（往上 5 行）
    let exempt = false;
    for (let k = Math.max(0, i - 5); k <= i; k++) {
      if (EXEMPT_RE.test(lines[k])) {
        exempt = true;
        break;
      }
    }

    // ① 色值（匹配 `codeOnly`，报告用原文 `line` 方便定位）
    const colorHits = codeOnly.match(COLOR_RE);
    if (colorHits && !exempt) {
      colorProblems.push({ file: rel, line: i + 1, value: colorHits.join(", "), text: line.trim() });
    }

    // ② 间距（一行可能有多个声明 ⇒ 全找；同样只看代码部分）
    for (const m of codeOnly.matchAll(SPACING_RE)) {
      if (hasHardcodedPx(m[1]) && !exempt) {
        count++;
        spacingDetails.push({ file: rel, line: i + 1, text: line.trim() });
        break; // 同一行只记一次（够用来报位置）
      }
    }

    if (!isCss && /<\/style>/.test(line)) inStyle = false;
  }

  if (count > 0) spacingCounts[rel] = count;
}

// ────────────────────────────────────────────────────────────
// 报告
// ────────────────────────────────────────────────────────────
let failed = false;

// ① 色值
if (colorProblems.length > 0) {
  failed = true;
  console.error(`\n❌ 发现 ${colorProblems.length} 处色值字面量 —— 必须走 token\n`);
  for (const p of colorProblems) {
    console.error(`  ${p.file}:${p.line}  ${p.value}`);
    console.error(`      ${p.text}`);
  }
  console.error(`
怎么改：把色值换成 \`var(--token)\`（token 表见 src/app.css）。
确有必要保留字面量：在该行（或上一行）加注释 \`/* token-exempt: 理由 */\`。
`);
} else {
  console.log(`✅ 色值校验通过（扫了 ${scanned} 行样式代码，无字面量）`);
}

// ② 间距（基线制）
//
// ⚠️ **首次运行（没有基线文件）⇒ 生成基线并直接通过** ——
//    那是「初始化」，不是「回归」。否则第一次跑就全红，规矩一开始就把人挡住。
const isFirstRun = !existsSync(BASELINE);
if (isFirstRun) {
  writeFileSync(BASELINE, JSON.stringify(spacingCounts, null, 2) + "\n");
  const total = Object.values(spacingCounts).reduce((a, b) => a + b, 0);
  console.log(
    `📝 已生成间距基线：scripts/spacing-baseline.json` +
      `（${Object.keys(spacingCounts).length} 个文件 / ${total} 处）`
  );
  console.log(`   ⚠️ 这是**初始化**，之后新代码必须走 var(--sp-N)。`);
}

const baseline = isFirstRun
  ? spacingCounts
  : JSON.parse(readFileSync(BASELINE, "utf8"));
const regressions = []; // 超过基线的文件
const improved = []; // 比基线少的文件

for (const [file, n] of Object.entries(spacingCounts)) {
  const base = baseline[file] ?? 0;
  if (n > base) regressions.push({ file, got: n, base, over: n - base });
  else if (n < base) improved.push({ file, got: n, base });
}

if (regressions.length > 0) {
  failed = true;
  console.error(`\n❌ 间距字面量增长 —— 新代码必须走 \`var(--sp-N)\`\n`);
  for (const r of regressions) {
    console.error(`  ${r.file}: ${r.base} → ${r.got}（多了 ${r.over} 处）`);
    const details = spacingDetails.filter((d) => d.file === r.file).slice(-r.over);
    for (const d of details) console.error(`      L${d.line}  ${d.text}`);
  }
  console.error(`
阶梯：--sp-1(4) --sp-2(8) --sp-3(12) --sp-4(16) --sp-5(24) --sp-6(32)
允许不 token 的：0 / auto / inherit
确有必要（如某个第三方组件迁就原尺寸）：加注释 \`/* spacing-exempt: 理由 */\`

为什么：328 处间距用了 12 种值 = 有词汇没语法，换设计风格时得逐处改。
      规矩不拦住「新增」，欠债就会一直涨，「最后统一整一遍」的那个「最后」永远在远处。
`);
} else {
  const total = Object.values(spacingCounts).reduce((a, b) => a + b, 0);
  console.log(`✅ 间距校验通过（现有基线 ${total} 处，无增长）`);
}

// ③ 变好时提示更新基线（不失败）
if (improved.length > 0) {
  console.log(`\n💡 ${improved.length} 个文件的间距欠债少了 —— 可以更新基线：`);
  for (const i of improved) console.log(`   ${i.file}: ${i.base} → ${i.got}`);
  console.log(`   npm run token:baseline`);
}

process.exit(failed ? 1 : 0);
