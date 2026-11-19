#!/usr/bin/env node
/**
 * 样式纪律校验 —— 四条闸门，一个脚本。
 *
 * | # | 管什么 | 机制 |
 * |---|---|---|
 * | ① | 色值字面量（`#fff` / `rgb()` / `hsl()`） | **硬规则**，0 容忍 |
 * | ② | 间距字面量（`padding` / `margin` / `gap`） | 基线制（`spacing-baseline.json`） |
 * | ③ | 圆角字面量（`border-radius`） | 基线制（`radius-baseline.json`） |
 * | ④ | 裸元素（`<button>` / `<input>` / `<textarea>` / `<select>`） | 基线制（`bare-elements-baseline.json`）+ `src/lib/ui/**` 豁免 |
 *
 * ⚠️ ③④ 是 2026-11-11 加的（#386 Phase 0）。
 *    ③ 补的是 #383 §2.5 指出的盲区：`border-radius` **从来不在覆盖范围**。
 *    ④ 是「先上闸门，后上基元」的第一步（#383 P8）—— 但**只上基线制**，
 *       因为基元还没有，收紧成硬规则会让新代码没东西可用（详见 #386 §三）。
 *
 * ## 为什么四条挤在一个脚本里（而不是拆成四个工具）
 *
 * 它们共用**同一套扫描底座**：同一个 `walk()`、同一套「先剥注释再匹配」的
 * 四层状态机（HTML 注释 / `<style>` 块 / `<script>` 块 / CSS 块注释）。
 * 拆开就得把这套底座复制四份 —— 而它恰好是**踩坑最多**的地方（见下）。
 *
 * ⚠️ 拆文件应该单独一个 PR，别混进加规则的那个。
 *
 * ## 间距字面量校验（原主体部分）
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
 * ⇒ 记下**当前的欠债数**（`*-baseline.json`），之后：
 *   - 某个文件的字面量 **超过基线** ⇒ ❌ 报错（新增的不许有）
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
 * 行内或上方 5 行内写 `spacing-exempt: <理由>` / `token-exempt: <理由>`。
 * 裸元素另有：`src/lib/ui/**` 整个目录豁免（基元住那儿）。
 *
 * 用法：`npm run check:tokens`
 */

import { readFileSync, readdirSync, statSync, writeFileSync, existsSync, rmSync } from "node:fs";
import { join, relative } from "node:path";
// ⚠️ Windows: `new URL(...).pathname` 给出 `/C:/...`（带前导斜杠），
//    拼上 join 就变 `C:\C:\...` ⇒ 这两个闸门在 Windows 上从来没真跑过。
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");
const SPACING_BASELINE = join(ROOT, "scripts", "spacing-baseline.json");
const RADIUS_BASELINE = join(ROOT, "scripts", "radius-baseline.json");
const BARE_BASELINE = join(ROOT, "scripts", "bare-elements-baseline.json");

/**
 * ⭐ UI 组件目录 —— **裸元素闸门的豁免区**。
 *
 * ## 为什么是两个路径
 *
 * | 路径 | 里面是什么 |
 * |---|---|
 * | `src/lib/ui/` | 我们自己的逻辑工具：`clipboard.ts` / `modal-trap.ts` / `follow-bottom.ts` |
 * | `src/lib/components/ui/` | **shadcn 生成的组件**（`npx shadcn-svelte add xxx` 的默认落点） |
 *
 * 两者都在豁免区：前者是行为层、后者是基元层，都不是「业务组件手捧裸元素」。
 *
 * ⚠️ 为什么用 shadcn 的惯例而不是把它拽到 `src/lib/ui/`：
 *    改 `components.json` 的 `aliases.ui` 也能做到，但那样 shadcn 的组件就跟
 *    我们的逻辑工具混在一个目录里（`button.svelte` 旁边放 `clipboard.ts`），
 *    而它们生命周期差很远（前者 vendored、后者自己维护）。
 *    分开放，以后升级/删改互不干扰。
 *
 * ⚠️ 豁免不是免费的：基元层的样式纪律靠 **code review + #383 的 P5/P6** 守，
 *    闸门不管。因为基元本来就得直接写样式。
 */
const UI_PRIMITIVES = ["src/lib/ui/", "src/lib/components/ui/"];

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

/**
 * 圆角字面量：`border-radius: 5px` / `border-top-left-radius: 4px` 等。
 *
 * ⚠️ **与间距的关键区别：圆角有两种语义，不能一视同仁。**
 *
 *   · **尺寸语义**（`4px` / `5px` / `6px` / `7px`）—— 那是「多大圆角」，
 *     应该走 `var(--r-sm)` / `var(--r-item)` 那套 token。这就是要收的东西。
 *   · **形状语义**（`50%` = 圆、`999px` / `99px` = pill）—— 那是「什么形状」，
 *     不是「多少像素」。而 token 表里**没有** `--r-pill` / `--r-round`，
 *     强行拦下只会逼人写 `50%` 加一行 `token-exempt` 注释。
 *
 * ⇒ 所以分两层：
 *   1. **白名单**（不算欠债）：`var(...)` / `0` / `50%` / `>=99px` / 关键字
 *   2. **其余进制基线制**（只拦新增）
 *
 * ⚠️ `calc(var(--r-sm) - 2px)` **算欠债** —— 它确实含 `var()`，
 *    但 `- 2px` 是个没名字的微调值，正是「即兴决定尺寸」的形态。
 *    判据：**看含不含字面量，不是看含不含 `var`。**
 */
const RADIUS_RE = /\bborder(?:-(?:top|right|bottom|left|start|end))*-radius\s*:\s*([^;{}]+);/g;

/**
 * 圆角值算不算欠债。
 *
 * 白名单的四个分支都在这里，**不要在调用处再判断** —— 一处定义，到处一致。
 */
function radiusIsDebt(value) {
  const v = value.trim().toLowerCase();
  // ① 纯关键字 / 0
  if (/^(?:0|inherit|initial|unset|revert)$/.test(v)) return false;
  // ② 纯 var() 引用，**不含任何其它字面量**
  if (/^var\([^)]*\)$/.test(v)) return false;
  // ③ 形状语义：50% = 圆；>=99px = pill（比任何元素都大 ⇒ 实际就是随元素变圆）
  if (v === "50%") return false;
  const pxOnly = v.match(/^(\d+(?:\.\d+)?)px$/);
  if (pxOnly && Number(pxOnly[1]) >= 99) return false;
  // ④ 其余：只要含数值单位（px / % / rem / em）就算欠债
  return /\b\d+(?:\.\d+)?(?:px|%|rem|em)\b/.test(v);
}

/**
 * 裸元素 —— 「绕过基元直接写原生控件」。
 *
 * ⚠️ **`<select>` 是 0，但也要列上**：一旦有人加第一个，闸门得拦得住。
 *    只拦「当前非 0 的标签」就是拿现状给未来开口子。
 */
const BARE_TAGS = ["button", "input", "textarea", "select"];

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

// ────────────────────────────────────────────────────────────
// ③ 圆角（基线制，只拦「新增」）
// ────────────────────────────────────────────────────────────
const radiusCounts = {};
const radiusDetails = [];

// ────────────────────────────────────────────────────────────
// ④ 裸元素（基线制，只拦「新增」；`src/lib/ui/**` 豁免）
// ────────────────────────────────────────────────────────────
const bareCounts = {}; // { "src/x.svelte": { button: 3, input: 1 } }
const bareDetails = []; // { file, line, tag, text }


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
  let radiusCount = 0;
  let inBlockComment = false; // ⚠️ 块注释状态机，见下面的 `codeOnly`
  let inHtmlComment = false; // ⚠️ HTML 注释状态机，见下面的 `noHtml`
  // ⚠️ `<script>` 块状态机 —— 里面的 `<button>` 是 JSDoc/字符串，不是元素。
  //    实测：光靠 HTML 注释不夠，src/ 里有 **10 处** `<button>` / `<input>` / `<textarea>`
  //    躺在 `<script>` 块的 JSDoc 里（DbgRow / ToolCard / MarkdownInput 的用法示例）。
  let inScript = false;

  // 基元目录整个豁免裸元素闸门（见 UI_PRIMITIVES 注释）
  const isUiPrimitive = UI_PRIMITIVES.some((p) => rel.startsWith(p));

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

    // ⭐ ④ 裸元素 —— 只扫**模板区**。
    //
    // ⚠️ 条件用的是「处理这一行**之前**」的 inStyle / inScript ——
    //    因为 `<style>` 块里的 `button` 是 CSS 选择器，
    //    `<script>` 块里的 `<button>` 是 JSDoc 示例或字符串，**都不是元素**。
    //
    // ⚠️ 用 `(?=[\s/>]|$)` 而不是裸 `<button` —— 否则 `<buttons>` 这种会被误算。
    //
    // ⚠️⚠️ 结尾那个 `|$` **不可省**，踩过的：
    //    多行标签的写法是
    //        <button
    //          onclick={...}>
    //    `<button` 落在**行末**，而 `split("\n")` 已经去掉了换行符 ——
    //    前瞻 `(?=[\s/>])` 对空尾巴失败 ⇒ **15 个多行标签全漏了**
    //    （实测 TodoPanel 只数出 7 个，真实 29 个）。
    //
    //    ⇒ 判据与脚本头那条「不锚行首」**同一个病**：
    //      **按行做文本匹配的闸门，必须为「跨行语法」留出口。**
    //      行首、行尾，两边都得想一遍。
    if (!isCss && !inStyle && !inScript && !isUiPrimitive) {
      for (const tag of BARE_TAGS) {
        const re = new RegExp(`<${tag}(?=[\\s/>]|$)`, "g");
        const hits = noHtml.match(re);
        if (!hits) continue;
        bareCounts[rel] = (bareCounts[rel] ?? 0) + hits.length;
        for (let k = 0; k < hits.length; k++) {
          bareDetails.push({ file: rel, line: i + 1, tag, text: line.trim().slice(0, 110) });
        }
      }
    }

    if (!isCss) {
      // ⚠️ script 状态**先于** style 判断 —— 两者独立，但同一行可能同时收尾。
      if (/<script[^>]*>/.test(noHtml)) inScript = true;
      if (/<\/script>/.test(noHtml)) inScript = false;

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

    // ③ 圆角（同上，但白名单判定在 radiusIsDebt 里一处做完）
    //
    // ⚠️ 这里**不 break** —— 与间距不同，圆角想报到具体是哪个值，
    //    同比往基线里存的也是「处数」，一致就行。
    for (const m of codeOnly.matchAll(RADIUS_RE)) {
      if (radiusIsDebt(m[1]) && !exempt) {
        radiusCount++;
        radiusDetails.push({ file: rel, line: i + 1, value: m[1].trim(), text: line.trim() });
      }
    }

    if (!isCss && /<\/style>/.test(line)) inStyle = false;
  }

  if (count > 0) spacingCounts[rel] = count;
  if (radiusCount > 0) radiusCounts[rel] = radiusCount;
}

// ────────────────────────────────────────────────────────────
// 报告
// ────────────────────────────────────────────────────────────

/**
 * ⭐ 阻塞开关（2026-11-11 焕定）
 *
 * ## 为什么降级
 *
 * webui 要大改（全盘 shadcn 组件化）。中间态会有大量「正在迁一半」的违规：
 * 一个组件刚拆成 shadcn 版、调用的地方还没改，两道同时存在。
 * 要阻塞的话，这个重构期间**一个 PR 都合不了**。
 *
 * ⇒ 降级成**报告模式**：照跑、照打印、**不 exit 1**。
 *
 * ## ⚠️ 为什么不直接删掉
 *
 * 焕最初担心的不是「有违规」，是「**看不见违规**」（原话：害怕风格继续腐化下去、没按住）。
 * 降级成报告，欠债是在涨还是跌一直看得见；
 * 删掉就真的黑了 —— 那才是「没按住」的定义。
 *
 * ## 🔄 怎么切回阻塞
 *
 * `GATES_BLOCKING=1 npm run check:tokens`
 * （负向验证脚本 `check-gates-negative.mjs` 就是这么跑的 —— 它必须验证闸门真能红）
 */
const BLOCKING = process.env.GATES_BLOCKING === "1";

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

// ────────────────────────────────────────────────────────────
// 通用基线制校验 —— ② 间距 / ③ 圆角 / ④ 裸元素 三条共用
//
// ⚠️ **抽成一个函数而不是复制三遍**：复制三遍的代码，三份会漂移。
//    而这三条恰好都在同一批“容易写错”的地方上（isFirstRun 的语义、
//    improved 的提示、details 的 slice 取法）—— 一处对就全对。
// ────────────────────────────────────────────────────────────
const countTotal = (obj) => Object.values(obj).reduce((a, b) => a + b, 0);

/**
 * ⭐ **基线涨了之后的规矩**（#683）—— 三条基线制闸门共用。
 *
 * ## 为什么需要它
 *
 * #591 之前，`icons-baseline.json` 的 `_note` 只写了「**只能降**」，
 * 没写「**实际涨了怎么办**」。于是：
 *
 *   2026-11-14 t1 修 bug 顺手加了个 `⚠️`（闸门只报告不拦）
 *   2026-11-10 阿呆建视图顺手加了第 6 个 `<button>`
 *   → 基线「只能降不能涨」→ **红灯从那天起就没灭过**
 *
 * 三天内债从 7 处长到 11 处（#591）。
 *
 * ## 判据
 *
 * **闸门的价值不在「能拦住」，在「被当真」。一条常亮的红灯等于没有闸门。**
 *
 * 而且危害不只是「没拦住新增」—— 是会让人**学会无视这段输出**，
 * 于是真正的新增债混在旧噪音里看不出来。那正是这套闸门存在的理由。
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

/**
 * 跑一条基线制闸门。
 *
 * @returns {{ failed: boolean, improved: string[] }}
 */
function checkBaseline({ label, baselinePath, counts, details, unit, renderDetail, help, guide }) {
  const baselineRel = relative(ROOT, baselinePath);

  // ⚠️ **首次运行（没有基线文件）⇒ 生成基线并直接通过** ——
  //    那是「初始化」，不是「回归」。否则第一次跑就全红，规矩一开始就把人挡住。
  if (!existsSync(baselinePath)) {
    writeFileSync(baselinePath, JSON.stringify(counts, null, 2) + "\n");
    console.log(
      `📝 已生成${label}基线：${baselineRel}` +
        `（${Object.keys(counts).length} 个文件 / ${countTotal(counts)} ${unit}）`
    );
    console.log(`   ⚠️ 这是**初始化**，之后${help.short}`);
    return { failed: false, improved: [] };
  }

  const baseline = JSON.parse(readFileSync(baselinePath, "utf8"));
  const regressions = [];
  const improved = [];

  /**
   * ⚠️ **遍历两边，不是只遍历 `counts`**（#683）。
   *
   * ## 原来的写法漏了一半事实
   *
   * 旧的循环是 `for (const [file, n] of Object.entries(counts))` ——
   * 只走「**当前扫到**的文件」。于是：
   *
   * | 情况 | 旧行为 | 应该是 |
   * |---|---|---|
   * | 基线 6 / 现在 3 | ✅ 报 improved | 同 |
   * | 基线 6 / 现在 **0（文件里一个都没了）** | ❌ **完全静默** | 报 improved |
   * | 基线 6 / 现在 **文件都删了** | ❌ **完全静默** | 报 improved |
   *
   * 后者不是罕见情况 —— #683 实测：
   * `PartnersSection` / `HotkeyPanel` / `SettingsPanel` / `App.svelte`
   * 那批文件早被兄弟迁到 shadcn 基元了（裸元素归零），
   * 而闸门**三年没告诉过任何人「你可以刷基线了」**。
   *
   * ## ⚠️ 但这里有一个更要命的对称面
   *
   * 「文件整个消失」和「**扫描器坏了 / 文件被 walk 漏掉**」在输出上
   * **完全无法区分**。两种都是「静默变绿」。
   *
   * ⇒ 所以 improved 里要带上 `gone: true` 标记，让刷基线的人看得见
   *   「这条不是债降了，是这个文件不再产出计数了」—— 能多看一眼。
   */
  const files = new Set([...Object.keys(baseline), ...Object.keys(counts)]);
  for (const file of files) {
    const n = counts[file] ?? 0;
    const base = baseline[file] ?? 0;
    if (n > base) regressions.push({ file, got: n, base, over: n - base });
    else if (n < base) improved.push({ file, got: n, base, gone: counts[file] === undefined });
  }

  if (regressions.length > 0) {
    console.error(`\n❌ ${label}增长 —— ${guide}\n`);
    for (const r of regressions) {
      console.error(`  ${r.file}: ${r.base} → ${r.got}（多了 ${r.over} ${unit}）`);
      // ⚠️ slice(-over)：details 是**按行序**堆积的，超出的部分在尾巴上。
      //    取全部会吧陈年旧账一起打出来，噪音淹没了真信号。
      const ds = details.filter((d) => d.file === r.file).slice(-r.over);
      for (const d of ds) console.error(renderDetail(d));
    }
    console.error(`\n${help.text}\n`);
    console.error(BASELINE_POLICY);
    return { failed: true, improved };
  }

  console.log(`✅ ${label}校验通过（现有基线 ${countTotal(counts)} ${unit}，无增长）`);
  return { failed: false, improved };
}

/** 统一打印「欠债少了」的提示（不失败） */
function reportImproved(label, improved) {
  if (improved.length === 0) return;
  console.log(`\n💡 ${improved.length} 个文件的${label}欠债少了 —— 可以更新基线：`);
  const sorted = [...improved].sort((a, b) => b.base - b.got - (a.base - a.got));
  for (const i of sorted) {
    /**
     * ⚠️ `gone` 的意思是「**这个文件不再产出计数了**」，不是「一个个修完了」。
     *
     * 两者对刷基线的人含义完全不同：
     *  · 逐处修完 ⇒ 真的可以刷，放心刷
     *  · 整个文件消失 ⇒ **先确认它是被我迁走了还是扫描器漏了它**
     *
     * 这个标记就是防止「静默变绿」的最后一道人眼。
     */
    console.log(`   ${i.file}: ${i.base} → ${i.got}${i.gone ? "（整个文件无计数 —— 确认是重构掉的还是扫描器漏了）" : ""}`);
  }
  console.log(`   npm run token:baseline`);
}

/**
 * ⭐ `--baseline`：把**当前扫描结果**直接写盘，不比对、不报错。
 *
 * ## 为什么改在这里（#683）
 *
 * 原来 `package.json` 里写的是：
 *
 *     "token:baseline": "rm -f scripts/*-baseline.json && node scripts/check-tokens.mjs"
 *
 * **`rm` 是 sh 的命令，Windows 的 npm 跑的是 cmd ⇒ 直接报
 * `'rm' is not recognized as an internal or external command`。**
 *
 * 后果不是「少个便利脚本」—— 是**刷基线这条路在 Windows 上根本走不通**。
 * #591 那三天债从 7 处长到 11 处，除了「没定规矩」，还有这一条：
 * 定了规矩也执行不了。
 *
 * ⇒ 删文件不靠 shell，交给 node 自己（`rmSync`）。跨平台，且跟
 * `check-icons.mjs --baseline` 同一种用法 —— 两个脚本一套心智。
 */
if (process.argv.includes("--baseline")) {
  for (const p of [SPACING_BASELINE, RADIUS_BASELINE, BARE_BASELINE]) rmSync(p, { force: true });
  const s = Object.values(spacingCounts).reduce((a, b) => a + b, 0);
  const r = Object.values(radiusCounts).reduce((a, b) => a + b, 0);
  const b = Object.values(bareCounts).reduce((a, b) => a + b, 0);
  writeFileSync(SPACING_BASELINE, JSON.stringify(Object.fromEntries(Object.entries(spacingCounts).sort()), null, 2) + "\n");
  writeFileSync(RADIUS_BASELINE, JSON.stringify(Object.fromEntries(Object.entries(radiusCounts).sort()), null, 2) + "\n");
  writeFileSync(BARE_BASELINE, JSON.stringify(Object.fromEntries(Object.entries(bareCounts).sort()), null, 2) + "\n");
  console.log(`✅ 基线已重刷：间距 ${s} 处 / 圆角 ${r} 处 / 裸元素 ${b} 个`);
  console.log(`   ${relative(ROOT, SPACING_BASELINE)}`);
  console.log(`   ${relative(ROOT, RADIUS_BASELINE)}`);
  console.log(`   ${relative(ROOT, BARE_BASELINE)}`);
  console.log(`\n⚠️ 刷基线是**第 ② 种情形**（真修不了 / 会改外观）—— commit message 里必须写明理由。`);
  process.exit(0);
}

// ② 间距
const spacingResult = checkBaseline({
  label: "间距字面量",
  baselinePath: SPACING_BASELINE,
  counts: spacingCounts,
  details: spacingDetails,
  unit: "处",
  renderDetail: (d) => `      L${d.line}  ${d.text}`,
  guide: "新代码必须走 `var(--sp-N)`",
  help: {
    short: "新代码必须走 var(--sp-N)。",
    text: `阶梯：--sp-hair(2) --sp-1(4) --sp-2(8) --sp-3(12) --sp-4(16) --sp-5(24) --sp-6(32)
允许不 token 的：0 / auto / inherit
确有必要（如某个第三方组件迁就原尺寸）：加注释 /* spacing-exempt: 理由 */

--sp-hair 是什么（#683）：阶梯下面的一块阶石，**只解决「字形微调」**。
  错误条里标题跟正文的缝、分组头对列表的横向内缩 —— 这类拉到 --sp-1 会翻倍。
  它**不是**新阶梯，不要再加 1px / 3px。真需要 1px 的地方（如 chip 内边距）
  那是字形驱动，用 spacing-exempt。

为什么：328 处间距用了 12 种值 = 有词汇没语法，换设计风格时得逐处改。
      规矩不拦住「新增」，欠债就会一直涨，「最后统一整一遍」的那个「最后」永远在远处。`,
  },
});
failed ||= spacingResult.failed;

// ③ 圆角
const radiusResult = checkBaseline({
  label: "圆角字面量",
  baselinePath: RADIUS_BASELINE,
  counts: radiusCounts,
  details: radiusDetails,
  unit: "处",
  renderDetail: (d) => `      L${d.line}  border-radius: ${d.value}`,
  guide: "新代码必须走 `var(--r-*)`",
  help: {
    short: "新代码必须走 var(--r-*)。",
    text: `可用：--r-win(14) --r-pane(12) --r-item(10) --r-sm(8) --r-bubble(12)
允许不 token 的（形状语义，不是尺寸）：
  0 / inherit / initial / unset    50%（圆）    >=99px（pill）
确有必要：加注释 /* token-exempt: 理由 */

为什么：border-radius 之前**完全不在闸门覆盖范围**（#383 §2.5 的盲区），
      实测有 4px / 5px / 6px / 7px 四种圆角并存，一声不嗝。`,
  },
});
failed ||= radiusResult.failed;

// ④ 裸元素
const bareResult = checkBaseline({
  label: "裸元素",
  baselinePath: BARE_BASELINE,
  counts: bareCounts,
  details: bareDetails,
  unit: "个",
  renderDetail: (d) => `      L${d.line}  <${d.tag}>${d.text.slice(0, 80)}`,
  guide: "新代码必须用基元 —— `src/lib/components/ui/`（shadcn）或 `src/lib/ui/`（行为层）",
  help: {
    short: "新代码必须用基元。",
    /**
     * ⚠️ 2026-11-19（#683）修了一处**指错路**：
     *
     * 原文案只写了 `src/lib/ui/`，但那个目录里**一个 .svelte 基元都没有**
     * （只有 `clipboard.ts` / `modal-trap.ts` / `lightbox.ts` 这些行为层）。
     *
     * 而 shadcn 的基元在 `src/lib/components/ui/`（`button` / `dialog` / `input` …），
     * 两者**都**在 `UI_PRIMITIVES` 豁免区（见该常量注释）。
     *
     * 后果：谁照旧文案去 `src/lib/ui/` 找 `<Button>` 都找不到 —— 然后继续手搓。
     * **一条错的指路比 11 处债更贵**：债是「该修没修」，指错路是「想修也修不了」。
     */
    text: `基元在哪：
  src/lib/components/ui/  ← shadcn 生成的（button / dialog / input / select …）⬅ 大概率你要找的
  src/lib/ui/             ← 我们自己的行为层（只有 .ts，没有 .svelte）

两者都在裸元素闸门的豁免区（基元自己就得用裸元素）。

确有必要写裸元素（如迁移前的旧样式体系）：把基线显式刷上去并写明理由，别默默手搓。

为什么：#383 P8「先上闸门，后上基元」—— 基元写完没人用 100% 会发生
      （AI 不知道它存在，或觉得手搓快）。`,
  },
});
failed ||= bareResult.failed;

// ⑤ 变好时提示（不失败）
reportImproved("间距", spacingResult.improved);
reportImproved("圆角", radiusResult.improved);
reportImproved("裸元素", bareResult.improved);

// ⭐ 报告模式：有问题也 exit 0（只是打印）。见文件头 BLOCKING 的说明。
if (failed && !BLOCKING) {
  console.log("\nℹ️  **报告模式**：上面这些不阻塞交付（GATES_BLOCKING=1 可切回阻塞）。");
  console.log("   大重构期间刻意降级 —— 但请随时看欠债是在涨还是在跌。\n");
}
process.exit(BLOCKING && failed ? 1 : 0);
