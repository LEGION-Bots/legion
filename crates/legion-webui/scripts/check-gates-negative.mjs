#!/usr/bin/env node
/**
 * 闸门负向验证 —— 故意写违规/合规的代码，断言闸门红/绿。
 *
 * ⚠️ **为什么需要这个**（2026-11-11，#386 Phase 0 验收项）：
 *
 * `check-tokens.mjs` 自己被坑过：第一版没锚行首，扫了 6514 行却报通过，
 * 实际一条都没匹配上。**「扫了多少行」看着很正常，不等于拦住了东西。**
 *
 * ⇒ 判据：**新加一条闸门，必须同时给出「违规会红」和「合规不红」的证据。**
 *    只验前者会漏掉假阳性，只验后者会漏掉假阴性。
 *
 * 跑法：`node scripts/check-gates-negative.mjs`
 * 退出码：0 = 全部断言成立；1 = 有断言失败。
 */

import {
  writeFileSync,
  unlinkSync,
  existsSync,
  mkdtempSync,
  mkdirSync,
  copyFileSync,
  readdirSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { execFileSync, spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// 直接 import 被测函数（纯函数，零副作用）—— 见 #1370。
import { formatRegression } from "./lib/baseline-report.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const FIXTURE = join(ROOT, "src", "__gate-negative-fixture.svelte");
const CSS_FIXTURE = join(ROOT, "src", "__gate-negative-fixture.css");
const GATE = join(ROOT, "scripts", "check-tokens.mjs");
const ICONS_GATE = join(ROOT, "scripts", "check-icons.mjs");
const TAILWIND_GATE = join(ROOT, "scripts", "check-tailwind-classes.mjs");
const COLORS_GATE = join(ROOT, "scripts", "check-tailwind-colors.mjs");
const COLORS_FIXTURE = join(ROOT, "src", "__gate-colors-fixture.svelte");

/**
 * 跑一次闸门，返回 { code, out }
 *
 * ⚠️ **必须用 GATES_BLOCKING=1 跑** —— 闸门默认是「报告模式」（不 exit 1，
 *    见 check-tokens.mjs 的 BLOCKING 说明）。不设这个环境变量，
 *    所有「违规应该红」的断言都会以为闸门没拦住。
 *
 * ⇒ 判据：**被测对象有开关时，测试必须显式钉住它要测的那一档。**
 */
function runGate() {
  try {
    const out = execFileSync(process.execPath, [GATE], {
      cwd: ROOT,
      encoding: "utf8",
      stdio: "pipe",
      env: { ...process.env, GATES_BLOCKING: "1" },
    });
    return { code: 0, out };
  } catch (e) {
    return { code: e.status ?? 1, out: (e.stdout ?? "") + (e.stderr ?? "") };
  }
}

/**
 * 跑一次**图标闸门**。
 *
 * ⚠️ 同样必须钉住 `ICONS_BLOCKING=1` —— 它默认也是报告模式
 *    （煊 2026-11-12：「不用硬栏，有提示就行」）。
 */
function runIconsGate() {
  try {
    const out = execFileSync(process.execPath, [ICONS_GATE], {
      cwd: ROOT,
      encoding: "utf8",
      stdio: "pipe",
      env: { ...process.env, ICONS_BLOCKING: "1" },
    });
    return { code: 0, out };
  } catch (e) {
    return { code: e.status ?? 1, out: (e.stdout ?? "") + (e.stderr ?? "") };
  }
}

let failures = 0;
const results = [];

function expect(name, cond, detail = "") {
  results.push({ name, ok: !!cond, detail });
  if (!cond) failures++;
}

/**
 * ⚠️ **断言「fixture 有没有被拦」，不是「整个仓库干不干净」。**
 *
 * 踩过的（2026-11-11）：一开始 B1/C1/E1 这些「应该绿」的断言写的是 `code === 0`。
 * 后来仓库里出现了真实欠债（当时的 shadcn 试穿页有 38 处间距字面量 + 2 个裸 button），
 * 闸门当然会红 ⇒ **四条跟 fixture 毫无关系的断言全挂**。
 *
 * ⇒ 判据：**负向验证测的是「这段代码会不会被这条规则拦住」，
 *    而不是「这个仓库此刻有没有欠债」。** 后者是 check:tokens 的工作。
 *
 * 所以「应该绿」= 报错里**不含 fixture 文件名**；「应该红」= 含。
 */
const FIXTURE_NAME = "__gate-negative-fixture.svelte";
const mentionsFixture = (out) => out.includes(FIXTURE_NAME);

/** 写 fixture → 跑闸门 → 删 fixture */
function withFixture(content, fn) {
  writeFileSync(FIXTURE, content, "utf8");
  try {
    return fn();
  } finally {
    if (existsSync(FIXTURE)) unlinkSync(FIXTURE);
  }
}

/** 写 css fixture → 跑闸门 → 删 fixture（变量的定义来源只从 `.css` 收，见 walk） */
function withCssFixture(content, fn) {
  writeFileSync(CSS_FIXTURE, content, "utf8");
  try {
    return fn();
  } finally {
    if (existsSync(CSS_FIXTURE)) unlinkSync(CSS_FIXTURE);
  }
}

// ════════════════════════════════════════════════════════════
// A. 违规必须红
// ════════════════════════════════════════════════════════════

withFixture(
  `<script lang="ts">
  let x = 1;
</script>

<div>
  <button onclick={() => x++}>{x}</button>
</div>

<style>
  .a {
    border-radius: 7px;
  }
</style>
`,
  () => {
    const { code, out } = runGate();
    expect("A1 新增裸 <button> → 闸门红", code === 1, `exit=${code}`);
    expect("A2 报错指向 裸元素", /裸元素增长/.test(out), out.includes("裸元素增长") ? "" : "没报裸元素");
    expect("A3 报错带文件名", out.includes("__gate-negative-fixture.svelte"), "");
    expect(
      "A4 报错带 tag 名",
      /<button>/.test(out),
      ""
    );
    expect("A5 新增 border-radius: 7px → 闸门红", /圆角字面量增长/.test(out), "");
    expect("A6 报错带具体圆角值", /border-radius:\s*7px/.test(out), "");
  }
);

// ════════════════════════════════════════════════════════════
// B. 数值边界：圆角白名单必须绿、灰区必须红
// ════════════════════════════════════════════════════════════

withFixture(
  `<div class="a"></div>

<style>
  /* 白名单：形状语义，不是尺寸 */
  .c1 { border-radius: 50%; }
  .c2 { border-radius: 999px; }
  .c3 { border-radius: 99px; }
  .c4 { border-radius: var(--r-sm); }
  .c5 { border-radius: 0; }
  .c6 { border-top-left-radius: 100px; }
</style>
`,
  () => {
    const { code, out } = runGate();
    expect(
      "B1 圆角白名单（50% / 999px / 99px / var / 0 / >=99px）不产生 fixture 报错",
      !mentionsFixture(out),
      `exit=${code}\n${out.slice(-600)}`
    );
    expect("B2 没有假阳性圆角报错", !mentionsFixture(out), "");
  }
);

withFixture(
  `<div class="a"></div>

<style>
  .c { border-radius: calc(var(--r-sm) - 2px); }
</style>
`,
  () => {
    const { code, out } = runGate();
    expect("B3 calc(var(--r-sm) - 2px) 算欠债 → 红（判据是「含不含字面量」，不是「含不含 var」）", code === 1, `exit=${code}`);
  }
);

// ════════════════════════════════════════════════════════════
// C. 假阳性防线：注释 / script / style 里的 <button> 不能算元素
// ════════════════════════════════════════════════════════════

withFixture(
  `<!-- 模板注释里的 <button> 和 <input> 不是元素 -->
<script lang="ts">
  /**
   * JSDoc 里的用法示例：
   *   <button>点我</button>
   *   <input bind:value={x} />
   *   <textarea />
   */
  let x = 1;
</script>

<div class="a"></div>

<style>
  /* CSS 注释里的 <button> 也不是元素 */
  .a button {
    padding: 0;
  }
  button:hover {
    opacity: 1;
  }
</style>
`,
  () => {
    const { code, out } = runGate();
    expect(
      "C1 注释 / script JSDoc / style 选择器里的 <button> 都不算裸元素",
      !mentionsFixture(out),
      `exit=${code}\n${out.slice(-800)}`
    );
  }
);

// ════════════════════════════════════════════════════════════
// D. 多行标签必须数到（踩过的坑：前瞻漏掉行末）
// ════════════════════════════════════════════════════════════

withFixture(
  `<div>
  <button
    onclick={() => {}}
  >多行标签</button>
  <input
    type="text"
  />
</div>
`,
  () => {
    const { code, out } = runGate();
    expect("D1 多行 <button> / <input> 能被数到 → 红", code === 1, `exit=${code}`);
  }
);

// ════════════════════════════════════════════════════════════
// E. 相似标签不误伤（<buttons> 不是 <button>）
// ════════════════════════════════════════════════════════════

withFixture(
  `<div>
  <!-- 下面这些是自定义元素，不是原生控件，不该被算裸元素 -->
  <button-group></button-group>
  <input-group></input-group>
</div>
`,
  () => {
    const { code, out } = runGate();
    // <button-group> 不是 <button>，前瞻 (?=[\s/>]|$) 应该挡住
    // 但 <input-group> 同理
    expect("E1 <button-group> / <input-group> 不被误算", !mentionsFixture(out), `exit=${code}\n${out.slice(-500)}`);
  }
);

// ════════════════════════════════════════════════════════════
// F. 基元目录豁免
// ════════════════════════════════════════════════════════════

// ⚠️ 豁免路径写死在脚本里是 `src/lib/ui/`，fixture 得放那儿才测得到。
// 这里不建真文件（怕误留），改为**结构断言**：「常量存在且真的用上了」。
// 这种证据比跑一次弱，但比不测强，且不会留垃圾。
{
  const fs = await import("node:fs");
  const text = fs.readFileSync(GATE, "utf8");
  expect(
    "F1 豁免路径含 src/lib/ui/ 和 src/lib/components/ui/",
    text.includes('"src/lib/ui/"') && text.includes('"src/lib/components/ui/"'),
    ""
  );
  expect("F2 豁免条件真的用上了", /UI_PRIMITIVES\.some/.test(text), "");
}

// ════════════════════════════════════════════════════════════
// I. 图标纪律（check-icons.mjs）—— 2026-11-12 加
// ════════════════════════════════════════════════════════════
//
// ⚠️ 这一组要验的是**四件事**，后两件最容易被忽略：
//   ① 拿字符当图标会被拦（含 **ASCII 图案** `[|]` —— #841 补，I9/I10）
//   ② 手写 <svg> 会被拦
//   ③ **注释里的 ⚠️ ⭐ ⇒ 不能被拦** —— 那是判据标记语法，全仓 200+ 文件在用。
//      （I11 是它的孪生：**下标 `[x]` 也不能被拦** —— 收窄判据的边界）
//      只验 ①② 的话，一个「把整个文件都扫」的实现照样全绿，
//      然后仓库里 219 个文件全红。

// I1/I2：违规（模板区里有 ✕ 和手写 svg）⇒ 必须红
withFixture(
  `<script lang="ts">
  // ⚠️ 这是注释里的判据标记 —— 不该被算成图标
  // ⭐ 计划：以后换成 lucide
  let x = 1;
</script>

<div>
  <span>✕</span>
  <svg viewBox="0 0 24 24"><path d="M1 2h3" /></svg>
</div>

<style>
  .a { color: red; }
</style>
`,
  () => {
    const { code, out } = runIconsGate();
    expect("I1 模板区字符图标 + 手写 svg → 闸门红", code === 1, `exit=${code}`);
    expect("I2 报错指向 字符图标", /字符图标增长/.test(out), out.slice(-500));
    expect("I3 报错指向 手写 SVG", /手写 SVG增长/.test(out), out.slice(-500));
    expect("I4 报错带文件名", out.includes(FIXTURE_NAME), "");
  }
);

// I5：合规写法 ⇒ 不该红
//
//   · lucide 组件（`<X />`）—— 不是字符，也不是手写 svg
//   · sprite（`<svg><use href="#i-x"/></svg>`）—— 引用已有 symbol，闸门豁免
//   · HTML 注释里的 ⚠️
//   · 排版字符（`·` `–` `→`）—— 不是图标
withFixture(
  `<script lang="ts">
  import { X } from "@lucide/svelte";
</script>

<!-- ⚠️ 这是 HTML 注释里的判据标记 —— 不该被算成图标 -->
<div>
  <X />
  <svg class="mi"><use href="#i-plus" /></svg>
  <span>a · b</span>
  <span>30s → 0s</span>
  <span>2020–2021</span>
</div>
`,
  () => {
    const { out } = runIconsGate();
    expect(
      "I5 lucide / sprite / 注释里的标记 / 排版字符 → 都不报 fixture",
      !mentionsFixture(out),
      out.slice(-800)
    );
  }
);

// I6：`/script` 之后的内联处理器里，`// ⚠️` 也不能被算成图标
//
// ⚠️ 踩过：第一版只剥 HTML 注释，`TodoDrawer.svelte` 里
//    `e.stopPropagation(); // ⚠️ 同标题` 报了 4 处假阳性。
withFixture(
  `<div
  onclick={(e) => {
    // ⚠️ 行尾注释不能被算成图标
    e.stopPropagation();
  }}
>
  ok
</div>
`,
  () => {
    const { out } = runIconsGate();
    expect("I6 模板区内联处理器里的 // 注释不算图标", !mentionsFixture(out), out.slice(-600));
  }
);

// I6b：表达式里的 `/* */` 块注释也不能被算成图标
//
// ⚠️ 踩过（2026-11-12，写 #433 的 tooltip 时）：
//    在 `tooltipContentProps={{ /* 含 ⭐ / ⚠️ 的说明 */ hidden: ... }}` 里写了注释，
//    闸门报「App.svelte: 0 → 5」，全是假阳性 —— 剥注释只剥了 HTML 和 `//`，
//    漏了 `{}` 表达式里的块注释。
withFixture(
  `<div
  props={{ /* ⭐ 判据：这次改的是什么 ⚠️ 坑在哪 */ hidden: true }}
  other={{ /* 跨行
    块注释里的 ⭐ 也不算 */
    x: 1
  }}
>
  ok
</div>
`,
  () => {
    const { out } = runIconsGate();
    expect("I6b 模板区表达式里的 /* */ 块注释不算图标", !mentionsFixture(out), out.slice(-600));
  }
);

// I7：i18n 文件整个不管（煊 2026-11-12 拍板：那是文案不是图标）
//
// ⚠️ 结构断言（不落真文件）：闸门只 walk `.svelte`，且 i18n 是 `.ts`。
{
  const fs = await import("node:fs");
  const text = fs.readFileSync(ICONS_GATE, "utf8");
  expect(
    "I7 图标闸门只扫 .svelte（i18n 是 .ts，天然不扫）",
    text.includes('name.endsWith(".svelte")') && !text.includes('name.endsWith(".ts")'),
    ""
  );
  expect("I8 默认报告模式（不硬拦）", text.includes("ICONS_BLOCKING"), "");
}

// I9/I10：**ASCII 图案**图标（`[|]`）也必须被拦 —— #841 补的洞
//
// ⚠️ 这一组测的是**扫描面**，不是判定逻辑：`CHAR_ICONS` 原来全是 Unicode 区间，
//    模板区放 `[|]` 实测 14 → 14 零增长（闸门绿、什么都没拦）。
//    I1 那条（`✕`）一直是绿的 —— 说明旧的能拦 Unicode 符号，漏的只是 ASCII 那一族。
withFixture(
  `<script lang="ts">
  let n = 1;
</script>

<div>
  <span>{n} [|] 收放</span>
</div>
`,
  () => {
    const { code, out } = runIconsGate();
    expect("I9 模板区 ASCII 图案 `[|]` → 闸门红", code === 1, `exit=${code}`);
    expect("I10 报错把那几个字符带出来", /\[\|\]/.test(out), out.slice(-500));
  }
);

// I11：ASCII 图案的**收窄边界** —— 下标不能被算成图标
//
// ⚠️ 只验 I9 会漏掉「故意放宽到把字母/数字也算图标」的实现：那样 `{list[x]}`、
//    `arr[-1]` 全变假阳性 ⇒ 没人受得了 ⇒ 闸门被关掉（文件头 L99 那条判据：
//    「假阳性会让人关掉闸门」）。所以红的那边和绿的那边各钉一条。
withFixture(
  `<script lang="ts">
  let x = 0;
</script>

<div>
  <span>{list[x]}</span>
  <span>{arr[-1]}</span>
</div>
`,
  () => {
    const { out } = runIconsGate();
    expect("I11 下标 `[x]` / `[-1]` 不算图标（收窄边界）", !mentionsFixture(out), out.slice(-600));
  }
);

// ══════════════════════════════════════════════════════════
// G. 未定义 CSS 变量（#722）
//
// ⚠️ G3 是这一组的**核心**：它把「静态扫描只看 src 会误报 --shadow-sm」
//    那次教训钉成回归测试。如果哪天有人把 harvestImportedDefs 删了，
//    G3 会红，而不是等到某个组件莫名其妙没阴影。
// ══════════════════════════════════════════════════════════

withFixture(
  `<div class="g"></div>

<style>
  .g { color: var(--gate-neg-undefined-var); }
</style>
`,
  () => {
    const { code, out } = runGate();
    expect("G1 引用不存在的变量 → 闸门红", code === 1, `exit=${code}`);
    expect("G2 报错点名了那个变量", out.includes("--gate-neg-undefined-var"), out.slice(-800));
    expect("G3 报错带文件名", mentionsFixture(out), out.slice(-800));
  }
);

withFixture(
  `<div class="g"></div>

<style>
  .g { border-radius: var(--gate-neg-unknown, 4px); }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "G4 未定义但**带 fallback** → 不算债（var(--x, 4px) 自带兜底）",
      !mentionsFixture(out),
      out.slice(-600)
    );
  }
);

withFixture(
  `<div class="g"></div>

<style>
  .g { box-shadow: var(--shadow-sm); }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "G5 Tailwind theme 提供的变量（--shadow-sm）→ 不误报（真实 @import 链）",
      !mentionsFixture(out),
      out.slice(-600)
    );
  }
);

withCssFixture(
  `/* @import "no-such-package-977/x.css"; */\n.g { box-shadow: var(--shadow-sm); }\n`,
  () => {
    const { out } = runGate();
    expect(
      "G7 注释掉的 @import 不构成依赖边（否则闸门会白报「不可用」）",
      !out.includes("判据**不可用**"),
      out.slice(-800)
    );
  }
);

// ══════════════════════════════════════════════════════════
// G6. 「不知道」≠「没有」（#977）
//
// 背景：缺 node_modules 时，闸门把 Tailwind 真提供的 --shadow-sm 报成
// 「未定义变量增长」——一条口吻确定、结论全错的假红。照它修会把那个
// **真变量**改成一个不存在的名字（比不动更坏）。
//
// ⚠️ 用**假 root** 测，而不是去动真 node_modules：
//    把脚本复制到 <tmp>/scripts/ 后，闸门的 ROOT 就变成 <tmp>，
//    NODE_MODULES = <tmp>/node_modules 自然不存在。
//    这样不用给闸门加测试专用开关 —— 那种开关迟早会被误用成「绕过闸门」。
// ══════════════════════════════════════════════════════════

function makeFakeRoot({ emptyNodeModules = false } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "ct977-"));
  mkdirSync(join(dir, "scripts"), { recursive: true });
  mkdirSync(join(dir, "src"), { recursive: true });
  /**
   * ⚠️ 拷**所有** `scripts/*.mjs` + `scripts/lib/**`，不要只拷入口文件。
   *
   * 踩过（#1370）：一直只拷 `check-tokens.mjs` 就够了 —— 直到它开始
   *   `import { formatRegression } from "./lib/baseline-report.mjs"`。
   * 那之后临时 root 里 import 立刻 ERR_MODULE_NOT_FOUND，
   * G6/G6e/G8/G8b 四条跟「缺 node_modules」**毫无关系**的断言一起挂。
   *
   * ⇒ 「拷一份脚本去假 root 跑」等价于**复刻它的全部本地依赖**。
   *   硬编码文件名清单就是把这个依赖关系写了第二份，迟早漏。改成扫目录。
   */
  const SCRIPT_DIR = join(ROOT, "scripts");
  for (const name of readdirSync(SCRIPT_DIR)) {
    if (name.endsWith(".mjs")) copyFileSync(join(SCRIPT_DIR, name), join(dir, "scripts", name));
  }
  const LIB_DIR = join(SCRIPT_DIR, "lib");
  if (existsSync(LIB_DIR)) {
    mkdirSync(join(dir, "scripts", "lib"), { recursive: true });
    for (const name of readdirSync(LIB_DIR)) {
      copyFileSync(join(LIB_DIR, name), join(dir, "scripts", "lib", name));
    }
  }
  writeFileSync(
    join(dir, "src", "tailwind.css"),
    `@import "tailwindcss/theme.css" layer(theme);\n`,
    "utf8"
  );
  // ⚠️ 这一行就是当年被误报的那个：Tailwind 真提供的变量
  writeFileSync(join(dir, "src", "use.css"), `.g { box-shadow: var(--shadow-sm); }\n`, "utf8");
  /**
   * ⚠️ 必须**预先落一份空基线**。否则基线不存在时 `checkBaseline()` 走
   *    「📝 已生成基线 → 直接通过」那条初始化路，**不会打印回归表头** ——
   *    G6b 就变成一个永远不可能红的假断言。
   *    （实测就是这么漏的：拆掉报告护栏后 G6e/G6f 红了，G6b 还绿着。）
   */
  writeFileSync(join(dir, "scripts", "undefined-vars-baseline.json"), "{}\n", "utf8");
  /**
   * G8 用：`node_modules` **在、但里面什么都没有**。
   *
   * 这是另一种「不全」——`existsSync(NODE_MODULES)` 为真，所以第一条判据（整个不存在）
   * 放行；真正拦住的必须是 `unresolvedImports`（包被删了 / 装歪了 / 换了 import 写法）。
   * 没这个用例的话，那一条分支在 CI 里**零覆盖**（真仓库里 unresolved 是空的）。
   */
  if (emptyNodeModules) mkdirSync(join(dir, "node_modules"), { recursive: true });
  return dir;
}

function runFakeGate(dir, env, args = []) {
  const gate = join(dir, "scripts", "check-tokens.mjs");
  /**
   * ⚠️ 用 `spawnSync` 而不是 `execFileSync` + try/catch：
   *    后者只在**非零退出**时才能拿到 stderr，于是一个 exit 0 的运行
   *    会丢掉全部 `console.error` 内容 ⇒ 断言变成「隐式依赖退出码」。
   *    （实测踩过：M2 变异时 G6 跟着红了，原因不是 bug 而是这条。
   *      G6c 已经单测了退出码，G6 不该被它绑住。）
   */
  const r = spawnSync(process.execPath, [gate, ...args], {
    cwd: dir,
    encoding: "utf8",
    env: { ...process.env, ...env },
  });
  return { code: r.status ?? 1, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

{
  const dir = makeFakeRoot();
  try {
    const blocking = runFakeGate(dir, { GATES_BLOCKING: "1" });
    expect(
      "G6 缺 node_modules ⇒ 报「判据不可用」",
      blocking.out.includes("判据**不可用**"),
      blocking.out.slice(-800)
    );
    expect(
      "G6b 缺 node_modules ⇒ **不**报「未定义变量增长」（那条是假红， #977）",
      // ⚠️ 这里必须卡 `checkBaseline()` 的真回归表头（带破折号那句），
      //    不能只卡「未定义变量增长」六个字 —— 上面那段提示文案里就写着
      //    「报成「未定义变量增长」」，只卡关键词的话断言会被**自己的文案**满足。
      //    第一次就是这么写的，G6b 直接假红（自证陷阱）。
      !blocking.out.includes("未定义变量增长 ——"),
      blocking.out.slice(-800)
    );
    expect("G6c 缺 node_modules ⇒ 退出码 1", blocking.code === 1, `exit=${blocking.code}`);

    // ⚠️ 报告模式（不设 GATES_BLOCKING）下也必须红：
    //    BLOCKING 管的是「欠债」，环境坏掉不是欠债。
    const report = runFakeGate(dir, { GATES_BLOCKING: "" });
    expect(
      "G6d 缺 node_modules ⇒ 报告模式也拦（不受 BLOCKING 豁免）",
      report.code === 1,
      `exit=${report.code}\n${report.out.slice(-500)}`
    );

    // ⚠️ G6e：缺依赖时刷基线会把 `undefined-vars-baseline.json` 刷成空的（债从此看不见），
    //    且它长得像个成功的操作（「✅ 基线已重刷」）—— 必须拒绕。
    const baseline = runFakeGate(dir, { GATES_BLOCKING: "1" }, ["--baseline"]);
    expect(
      "G6e 缺 node_modules ⇒ 拒绝刷基线（别把未定义变量基线刷成 0）",
      baseline.code === 1 && baseline.out.includes("拒绝刷基线"),
      `exit=${baseline.code}\n${baseline.out.slice(-600)}`
    );
    expect(
      "G6f 缺 node_modules ⇒ 不报「基线已重刷」",
      !baseline.out.includes("基线已重刷"),
      baseline.out.slice(-600)
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/**
 * G8：`node_modules` 在但**是空的**（包装歪 / 包被删）—— 拦住它的必须是
 * `unresolvedImports` 那条判据，不是「整个不存在」那条。
 */
{
  const dir = makeFakeRoot({ emptyNodeModules: true });
  try {
    const r = runFakeGate(dir, { GATES_BLOCKING: "1" });
    expect(
      "G8 node_modules 在但 @import 解析不到 ⇒ 同样判「不可用」（不是只有「整个不存在」才算）",
      r.out.includes("判据**不可用**") && r.out.includes("解析不到"),
      r.out.slice(-800)
    );
    expect(
      "G8b 解析不到时点名了那个 spec（帮下一个人分清「包错」和「写错」）",
      r.out.includes("tailwindcss/theme.css"),
      r.out.slice(-800)
    );
    expect("G8c 这条分支退出码也是 1", r.code === 1, `exit=${r.code}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// ══════════════════════════════════════════════════════════
// H. `light-dark()` 的参数必须是颜色（#722 的尾巴）
//
// ⚠️ H1 是这一组的**核心**：它就是 `--shadow-*` 一族全部失效的那个写法。
//    H3 是它的**镜像**（跨行）—— 按行扫只能看到第一个参数，很容易写成
//    「只查第一个」的闸门，于是把真正写坏的第二种形态漏掉。
//    H4/H5 是判据的两条边界：关键字开头、参数个数不对。
// ══════════════════════════════════════════════════════════

withFixture(
  `<div class="g"></div>

<style>
  .g { box-shadow: light-dark(0 10px 28px oklch(0.1 0 0), 0 10px 28px oklch(0.1 0 0)); }
</style>
`,
  () => {
    const { code, out } = runGate();
    expect("H1 整个 box-shadow 包进 light-dark() → 闸门红", code === 1, `exit=${code}`);
    expect("H1b 报错点名了 light-dark()", /light-dark\(\) 参数不是颜色/.test(out), out.slice(-800));
    expect("H1c 报错带文件名", mentionsFixture(out), out.slice(-800));
    expect("H1d 报错指出了是哪个参数、什么开头", /第 1 个参数以/.test(out), out.slice(-800));
  }
);

withFixture(
  `<div class="g"></div>

<style>
  .g { box-shadow: 0 4px 18px light-dark(oklch(0.9 0 0), oklch(0.5 0 0)); }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "H2 只把**颜色**交给 light-dark()（几何在外）→ 不误报",
      !mentionsFixture(out),
      out.slice(-600)
    );
  }
);

withFixture(
  `<div class="g"></div>

<style>
  .g {
    box-shadow: light-dark(
      0 10px 28px oklch(0.1 0 0),
      0 10px 28px oklch(0.1 0 0)
    );
  }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "H3 跨行写法必须也拦得住（按行扫会只看第一个参数）",
      mentionsFixture(out),
      out.slice(-600)
    );
  }
);

withFixture(
  `<div class="g"></div>

<style>
  .g { box-shadow: light-dark(inset 0 1px 2px oklch(0.1 0 0), inset 0 1px 2px oklch(0.1 0 0)); }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "H4 以布局关键字（inset）开头 → 也算不是颜色",
      mentionsFixture(out),
      out.slice(-600)
    );
  }
);

withFixture(
  `<div class="g"></div>

<style>
  .g { color: light-dark(oklch(0.9 0 0), oklch(0.5 0 0), oklch(0.5 0 0)); }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "H5 参数个数 ≠ 2（三个）→ 同样无效声明，要拦",
      mentionsFixture(out),
      out.slice(-600)
    );
  }
);

// ⚠️ `var()` 静态推不出是不是颜色 —— 宁可漏报也不误报。
//    （两个变量在这里一并定义，否则被 ⑤ 未定义变量闸门拦住，这条断言就测不到本意了。）
withFixture(
  `<div class="g"></div>

<style>
  .g {
    --gate-neg-bg-l: oklch(0.9 0 0);
    --gate-neg-bg-d: oklch(0.5 0 0);
    box-shadow: 0 4px 18px light-dark(var(--gate-neg-bg-l), var(--gate-neg-bg-d));
  }
</style>
`,
  () => {
    const { out } = runGate();
    expect(
      "H6 参数是 var() 静态推不出颜色 → 不误报",
      !mentionsFixture(out),
      out.slice(-600)
    );
  }
);

// ══════════════════════════════════════════════════════════
// T1–T9：`check-tailwind-classes.mjs`（#446 / #451）
//
// 背景：#446 —— `tw-animate-css` 没装，59 处动画类**全是死的**。
// 这类错是零成本的：不报错、不影响构建、tsc 也看不出，只有真渲染才看得见。
//
// ⚠️ 同样用假 root（脚本复制进 `<tmp>/scripts/` ⇒ `ROOT=<tmp>`），
//    不去动真 node_modules、不给闸门加测试专用开关。
//
// ⚠️ T8 是这份测试**最值钱的一条**：它锁住「两个来源」这个事实。
//    写第一版探针时只扫 `@utility`，`animate-in` 当场被判「找不到来源」——
//    Tailwind 4 里 `--animate-<name>` 自动生成 `animate-<name>`，
//    这一族**根本不在 `@utility` 里**。没 T8 的话，谁都可以把第二个来源
//    删掉，而所有断言依旧全绿。
// ══════════════════════════════════════════════════════════

/** 一份「够用」的假包 CSS：两个来源各一族（`@utility fade-in-*` + `--animate-in`） */
const TL_FULL_PKG = `
@utility fade-in{--tw-enter-opacity: 0;}
@utility fade-in-*{--tw-enter-opacity: calc(--value(number)/100);}
@utility zoom-in{--tw-enter-scale: 0;}
@utility zoom-in-*{--tw-enter-scale: calc(--value(number)*1%);}
@theme inline{--animate-in: enter .15s ease;--animate-out: exit .15s ease;}
`;

function makeFakeTailwindRoot({ pkgCss = null, srcText = null, pkgDirNoCss = false, emptyNodeModules = false } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "ct451-"));
  mkdirSync(join(dir, "scripts"), { recursive: true });
  mkdirSync(join(dir, "src"), { recursive: true });
  copyFileSync(TAILWIND_GATE, join(dir, "scripts", "check-tailwind-classes.mjs"));
  if (srcText !== null) writeFileSync(join(dir, "src", "x.svelte"), srcText, "utf8");

  /**
   * ⚠️ T11 用：`node_modules` **在、但里面没有 tw-animate-css**。
   *
   * 这是另一种「不全」—— `existsSync(NODE_MODULES)` 为真，所以 U1（整个不存在）
   * 放行；真正拦住的必须是 U2（包没装）。
   *
   * 没这个用例的话，U1 和 U2 只能靠**文案**区分，而 T1/T3 只卡「判据不可用」——
   * 两层兜底任一层都满足它 ⇒ **U1 被删了也不会红**（变异 M2 实测就是这么漏的）。
   */
  if (emptyNodeModules) mkdirSync(join(dir, "node_modules"), { recursive: true });

  const pkgDir = join(dir, "node_modules", "tw-animate-css");
  if (pkgCss !== null || pkgDirNoCss) {
    mkdirSync(pkgDir, { recursive: true });
    writeFileSync(
      join(pkgDir, "package.json"),
      JSON.stringify({
        name: "tw-animate-css",
        version: "1.4.0",
        main: "./dist/tw-animate.css",
        exports: { ".": { style: "./dist/tw-animate.css" } },
      }),
      "utf8"
    );
  }
  if (pkgCss !== null) {
    mkdirSync(join(pkgDir, "dist"), { recursive: true });
    writeFileSync(join(pkgDir, "dist", "tw-animate.css"), pkgCss, "utf8");
  }
  return dir;
}

function runFakeTailwindGate(dir) {
  const gate = join(dir, "scripts", "check-tailwind-classes.mjs");
  const r = spawnSync(process.execPath, [gate], {
    cwd: dir,
    encoding: "utf8",
    env: { ...process.env },
  });
  return { code: r.status ?? 1, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

/** T1–T3：包根本不在（新建 worktree 的常态） */
{
  const dir = makeFakeTailwindRoot({ srcText: `<div class="animate-in fade-in-0"></div>\n` });
  try {
    const r = runFakeTailwindGate(dir);
    expect("T1 缺 node_modules ⇒ 报「判据不可用」", r.out.includes("判据不可用"), r.out.slice(-700));
    expect(
      "T10 缺 node_modules ⇒ 点名「node_modules 整个不存在」（U1 专属文案，与 U2 区分开）",
      r.out.includes("node_modules 整个不存在"),
      r.out.slice(-700)
    );
    expect(
      "T2 缺依赖时**不**报「找不到来源」（那条是假红 —— #977 的 --shadow-sm 就是这么被冤枉的）",
      // ⚠️ 卡 A1 的完整表头，不卡「找不到来源」四个字 —— 兜底文案里也写类似的话，
      //    只卡关键词会被自己的文案满足（#977 的 G6b 第一次就是这么写废的）。
      !r.out.includes("处动画类在 tw-animate-css 里找不到来源"),
      r.out.slice(-700)
    );
    expect("T3 缺 node_modules ⇒ 退码 1", r.code === 1, `exit=${r.code}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T4：包在，但**缺一族** ⇒ A1 必须红（证明判据不是死代码） */
{
  const dir = makeFakeTailwindRoot({
    pkgCss: `@utility fade-in{--tw-enter-opacity: 0;}\n@utility fade-in-*{--tw-enter-opacity: .5;}\n`,
    srcText: `<div class="fade-in-0 zoom-in-95"></div>\n`,
  });
  try {
    const r = runFakeTailwindGate(dir);
    expect(
      "T4 包缺 zoom-in 族、源码用 zoom-in-95 ⇒ 报违规（A1 真能红）",
      r.code === 1 && r.out.includes("处动画类在 tw-animate-css 里找不到来源") && r.out.includes("zoom-in-95"),
      `exit=${r.code}\n${r.out.slice(-700)}`
    );
    expect(
      "T4b 同一份里 fade-in-0 有来源 ⇒ **不**冤枉它（只报缺的那一族）",
      // ⚠️ 卡裸类名，不卡带行号的形式 —— 违规行是
      //    `  x.svelte:1  ${BOLD}zoom-in-95${OFF}`，**中间夹着 ANSI 码**，
      //    写 `includes("x.svelte:1  fade-in-0")` 会永远为真（永远不可能红的假断言）。
      //    `fade-in-0` 只可能出现在违规列表里（绿的时候不打印类名），所以卡裸名是安全的。
      !r.out.includes("fade-in-0"),
      r.out.slice(-700)
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T5：包在，但 CSS 里一个族都解析不出来（包换了产物形态） */
{
  const dir = makeFakeTailwindRoot({ pkgCss: `/* nothing here */\n`, srcText: `<div class="fade-in-0"></div>\n` });
  try {
    const r = runFakeTailwindGate(dir);
    expect(
      "T5 包里一个族都解析不到 ⇒ 判「不可用」，不是「类不存在」",
      r.code === 1 && r.out.includes("判据不可用") && r.out.includes("一个动画族都没解析出来"),
      `exit=${r.code}\n${r.out.slice(-700)}`
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T6：健康路径 —— 包完整 + 源码用的都是包里有的 ⇒ 绿 */
{
  const dir = makeFakeTailwindRoot({
    pkgCss: TL_FULL_PKG,
    srcText: `<div class="data-open:animate-in data-closed:fade-in-0 zoom-in-95"></div>\n`,
  });
  try {
    const r = runFakeTailwindGate(dir);
    expect("T6 包完整 + 类都有来源 ⇒ 绿（退码 0）", r.code === 0, `exit=${r.code}\n${r.out.slice(-700)}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T7：判据失去对象（源码里一个动画类都没有） */
{
  const dir = makeFakeTailwindRoot({ pkgCss: TL_FULL_PKG, srcText: `<div class="p-4 text-sm"></div>\n` });
  try {
    const r = runFakeTailwindGate(dir);
    expect(
      "T7 源码里一个动画类都没有 ⇒ 报「判据失去对象」并退码 1（防#737 那种「扫了几千行却一条没匹配上」）",
      r.code === 1 && r.out.includes("判据失去对象"),
      `exit=${r.code}\n${r.out.slice(-700)}`
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T8：**第二来源**（`--animate-*`）不能少 —— 锁住「两个来源」这个事实 */
{
  const dir = makeFakeTailwindRoot({
    pkgCss: `@theme inline{--animate-in: enter .15s ease;}\n`,
    srcText: `<div class="animate-in"></div>\n`,
  });
  try {
    const r = runFakeTailwindGate(dir);
    expect(
      "T8 只在 @theme 里给 --animate-in、源码用 animate-in ⇒ 绿（只扫 @utility 会在这里假红）",
      r.code === 0 && r.out.includes("动画类校验通过"),
      `exit=${r.code}\n${r.out.slice(-700)}`
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T9：包在，但 CSS 产物路径对不上（包升级改了 dist） */
{
  const dir = makeFakeTailwindRoot({ pkgDirNoCss: true, srcText: `<div class="fade-in-0"></div>\n` });
  try {
    const r = runFakeTailwindGate(dir);
    expect(
      "T9 包在但 CSS 产物找不到 ⇒ 报「判据不可用」并点名找过的路径",
      r.code === 1 && r.out.includes("判据不可用") && r.out.includes("tw-animate.css"),
      `exit=${r.code}\n${r.out.slice(-700)}`
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** T11：`node_modules` 在、但包里没有 tw-animate-css（U2 分支的独立覆盖） */
{
  const dir = makeFakeTailwindRoot({
    emptyNodeModules: true,
    srcText: `<div class="fade-in-0"></div>\n`,
  });
  try {
    const r = runFakeTailwindGate(dir);
    expect(
      "T11 node_modules 在但包不在 ⇒ 点名「tw-animate-css 不存在」（U2，不是 U1）",
      r.code === 1 && r.out.includes("判据不可用") && r.out.includes("node_modules/tw-animate-css 不存在"),
      `exit=${r.code}\n${r.out.slice(-700)}`
    );
    expect(
      "T11b 同一份里不说「整个不存在」（那是 U1 的话，说错了会害人去重装整个 node_modules）",
      !r.out.includes("node_modules 整个不存在"),
      r.out.slice(-700)
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// ══════════════════════════════════════════════════════════
// T12–T13：`check-tailwind-colors.mjs`（#451 第 ③ 类）
//
// 背景：#733 —— `bg-accent-soft ring-accent-line` 两个类，而 `--color-accent-soft`
// 从没注册 ⇒ **一条 CSS 都没生成**，色块透明、无描边，藏了很久。
//
// ⚠️ **走真 ROOT，不建假 root**（与 T1–T11 不同）。这条闸门真的需要
//    `node_modules/tailwindcss` 去 compile，假 root 里没法搭一个能编译的
//    Tailwind 环境。代价是要往 `src/` 放 fixture —— 所以必须在 finally 里删。
//
// ⚠️ **不断言整仓 exit code**（见上面那条注释）：本仓现在 0 处死类，但明天
//    可能就有；断言 `code === 1` 会让这两条 T 随着无关改动全挂。
//    这里只问两件事：「这个死类名有没有出现在输出里」/「注释里的有没有」。
// ══════════════════════════════════════════

function runColorsGate() {
  const r = spawnSync(process.execPath, [COLORS_GATE], {
    cwd: ROOT,
    encoding: "utf8",
    env: { ...process.env },
  });
  return { code: r.status ?? 1, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

/** 一个保证没注册的色名 —— 带 fixture 前缀，不可能与仓内真色名撞车 */
const DEAD_COLOR = "bg-gate-negative-fixture-missing";

/** T12：真死类写在 class 属性里 ⇒ 必须被点名（证明判据不是死代码） */
{
  writeFileSync(COLORS_FIXTURE, `<div class="${DEAD_COLOR}"></div>\n`, "utf8");
  try {
    const r = runColorsGate();
    expect(
      "T12 未注册色名 ⇒ 输出点名到它（判据能红）",
      r.out.includes(DEAD_COLOR),
      `exit=${r.code}\n${r.out.slice(-900)}`
    );
    expect("T12b 未注册色名 ⇒ 退码 1", r.code === 1, `exit=${r.code}`);
  } finally {
    if (existsSync(COLORS_FIXTURE)) unlinkSync(COLORS_FIXTURE);
  }
}

/**
 * T13：同一个死类只写在注释里 ⇒ **不能**被点名（那些注释是知识，不是用法）
 *
 * 这条锁的是「剥注释」那个边界。删掉剥注释逻辑，T13 立刻红。
 */
{
  writeFileSync(
    COLORS_FIXTURE,
    `<script lang="ts">
  // ${DEAD_COLOR} —— 这一行是 JS 行注释
  /* ${DEAD_COLOR} —— 这一行是块注释 */
  const ok = "bg-primary";
</script>
<!-- ${DEAD_COLOR} —— 这一行是 HTML 注释 -->
<div class={ok}></div>
`,
    "utf8"
  );
  try {
    const r = runColorsGate();
    expect(
      "T13 只在注释里出现 ⇒ **不**被点名（剥注释边界）",
      !r.out.includes(DEAD_COLOR),
      `exit=${r.code}\n${r.out.slice(-900)}`
    );
  } finally {
    if (existsSync(COLORS_FIXTURE)) unlinkSync(COLORS_FIXTURE);
  }
}

// ════════════════════════════════════════════════════════════
// L. 基线增长的**定位诚实性**（#1370）
//
// ⚠️ 这一节测不了「真闸门 + fixture」—— fixture 是新建文件，基线 0 → 1，
//    over 恒等于总处数，**永远不可能暴露「指错行」**。
//    触发条件必须是「文件在基线里已有欠债，又新增一处」。
//
// ⇒ 所以直接测函数。#1370 的 bug 全在**输出怎么拼**这一步，跟扫描无关。
// ════════════════════════════════════════════════════════════

const locRows = (s) => [...s.matchAll(/^      L(\d+)/gm)].map((m) => m[1]);

{
  /** 已有 2 处欠债，新增的那处在**文件中间**（L20） */
  const d = [
    { file: "src/Old.svelte", line: 10, text: "padding: 0;" },
    { file: "src/Old.svelte", line: 20, text: "gap: 5px;" },
    { file: "src/Old.svelte", line: 30, text: "margin: 3px;" },
  ];
  const out = formatRegression({
    file: "src/Old.svelte",
    base: 2,
    got: 3,
    over: 1,
    details: d,
  });
  const rows = locRows(out);

  expect(
    "L1 已有欠债 + 中间新增 ⇒ 明确说「判定不了」（不猜）",
    /判定不了/.test(out),
    out
  );
  /**
   * ⭐ 本节最硬的一条。旧实现是 `slice(-over)`，over=1 ⇒ **只列 1 条**，
   *    而且是文件末尾那条（L30 的旧代码），**真正新增的 L20 根本不出现**。
   */
  expect(
    "L2 必须列出全部 3 处（旧实现只列 over=1 条）",
    rows.length === 3,
    `实际列了 ${rows.length} 条：${rows.join(",")}`
  );
  expect(
    "L3 真正新增的那处（L20）必须在输出里",
    rows.includes("20"),
    `rows=${rows.join(",")}`
  );
  expect(
    "L4 给出去 git diff 自查的路（否则人只能自己 grep）",
    /git diff -U0 src\/Old\.svelte/.test(out),
    out
  );
}

{
  /** 新文件（基线 0）—— 这种能**确定**，不该说「判定不了」 */
  const out = formatRegression({
    file: "src/New.svelte",
    base: 0,
    got: 2,
    over: 2,
    details: [
      { file: "src/New.svelte", line: 3, text: "padding: 5px;" },
      { file: "src/New.svelte", line: 9, text: "gap: 7px;" },
    ],
  });
  expect("L5 基线 0 ⇒ 能确定，说「全部是新增」", /全部是新增/.test(out), out);
  expect("L6 基线 0 ⇒ 不该说「判定不了」（那是放弃能确定的信息）", !/判定不了/.test(out), out);
  expect("L7 基线 0 ⇒ 两处都列出来", locRows(out).length === 2, locRows(out).join(","));
}

{
  /** 截断：超过 maxList 时要说清还有多少没列，不能默默少给 */
  const many = Array.from({ length: 5 }, (_, i) => ({
    file: "src/Big.svelte",
    line: i + 1,
    text: "padding: 9px;",
  }));
  const out = formatRegression({
    file: "src/Big.svelte",
    base: 1,
    got: 5,
    over: 4,
    details: many,
    maxList: 2,
  });
  expect("L8 超 maxList ⇒ 只列 2 条", locRows(out).length === 2, locRows(out).join(","));
  expect("L9 超 maxList ⇒ 明说还有 3 处没列（不默默少给）", /还有 3 处没列/.test(out), out);
}

{
  /**
   * ⭐ **负控**：把旧实现原样抄一份，证明 L2 的判据在它身上**必挂**。
   *
   * 不写这条的话，L2 只能证明「新实现列 3 条」，证明不了「它能区分新旧」。
   * 万一 L2 是条永远成立的假断言（比如正则写宽了匹配到标题行），没人会发现。
   */
  const d = [
    { file: "src/Old.svelte", line: 10 },
    { file: "src/Old.svelte", line: 20 },
    { file: "src/Old.svelte", line: 30 },
  ];
  const oldRows = locRows(
    d
      .filter((x) => x.file === "src/Old.svelte")
      .slice(-1) // ← 旧实现：假定新增在末尾
      .map((x) => `      L${x.line}`)
      .join("\n")
  );
  expect(
    "L10 负控：旧实现只列 1 条、且漏掉真正新增的 L20 ⇒ L2 的判据在它身上必挂",
    oldRows.length !== 3 && !oldRows.includes("20"),
    `旧实现列了：${oldRows.join(",")}`
  );
}

// ════════════════════════════════════════════════════════════
// M. i18n 闸门 —— 硬编码英文（#1555）
// ════════════════════════════════════════════════════════════
//
// check-i18n.mjs 新加了两条规则：
//   ① 任何 `.svelte` 的 `sr-only` 里文本不许是字面英文
//   ② `lib/components/ui/`（shadcn 基座）里的文本节点不许是字面英文
//
// ⚠️ 跟上面那些闸门**不一样**：check-i18n 没有 GATES_BLOCKING 开关，
//    发现问题就直接 exit 1。

const I18N_GATE = join(ROOT, "scripts", "check-i18n.mjs");
function runI18nGate() {
  try {
    const out = execFileSync(process.execPath, [I18N_GATE], {
      cwd: ROOT,
      encoding: "utf8",
      stdio: "pipe",
    });
    return { code: 0, out };
  } catch (e) {
    return { code: e.status ?? 1, out: (e.stdout ?? "") + (e.stderr ?? "") };
  }
}

// M1：sr-only 里写死英文 ⇒ 必须红
withFixture('<span class="sr-only">Close</span>\n', () => {
  const r = runI18nGate();
  expect("M1 sr-only 字面英文 ⇒ 红", r.code === 1 && mentionsFixture(r.out), r.out);
});

// M2：sr-only 走 t() ⇒ 不红（假阳性防线）
withFixture('<span class="sr-only">{t().common.close}</span>\n', () => {
  const r = runI18nGate();
  expect("M2 sr-only 走 t() ⇒ 不红", !mentionsFixture(r.out), r.out);
});

// M3：sr-only 容器包着子元素（sidebar 那个形状：Header.sr-only > Title）⇒ 也要红
withFixture(
  '<Sheet.Header class="sr-only">\n  <Sheet.Title>Sidebar</Sheet.Title>\n  <Sheet.Description>Displays the mobile sidebar.</Sheet.Description>\n</Sheet.Header>\n',
  () => {
    const r = runI18nGate();
    expect("M3 sr-only 容器里的子元素字面英文 ⇒ 红", r.code === 1 && mentionsFixture(r.out), r.out);
  }
);

// M4：非 ui / 非 sr-only 的英文文本节点 ⇒ 不红（故意不扩大扫描面：品牌名 / 技术标识）
withFixture('<div class="app-title">LEGION</div>\n<code>startedAt</code>\n', () => {
  const r = runI18nGate();
  expect("M4 品牌名/技术标识不误伤（扫描面窄是故意的）", !mentionsFixture(r.out), r.out);
});

// M5：shadcn 基座（lib/components/ui/）里写死英文 ⇒ 必须红
const UI_FIXTURE = join(ROOT, "src", "lib", "components", "ui", "__i18n-gate-fixture.svelte");
function withUiFixture(content, fn) {
  writeFileSync(UI_FIXTURE, content, "utf8");
  try {
    return fn();
  } finally {
    if (existsSync(UI_FIXTURE)) unlinkSync(UI_FIXTURE);
  }
}

withUiFixture('<button>Close</button>\n', () => {
  const r = runI18nGate();
  expect(
    "M5 ui 基座里字面英文 ⇒ 红",
    r.code === 1 && r.out.includes("__i18n-gate-fixture.svelte"),
    r.out
  );
});

// M6：ui 基座走 t() ⇒ 不红
withUiFixture('<button>{t().common.close}</button>\n', () => {
  const r = runI18nGate();
  expect("M6 ui 基座走 t() ⇒ 不红", !r.out.includes("__i18n-gate-fixture.svelte"), r.out);
});

// M7：ui 基座的 `aria-label` 字面英文 ⇒ 必须红（sidebar-rail 那个漏网）
withUiFixture('<button aria-label="Toggle Sidebar">x</button>\n', () => {
  const r = runI18nGate();
  expect(
    "M7 ui 基座 aria-label 字面英文 ⇒ 红",
    r.code === 1 && r.out.includes("__i18n-gate-fixture.svelte"),
    r.out
  );
});

// M8：ui 基座的 aria-label 走 t() ⇒ 不红
withUiFixture('<button aria-label={t().sidebar.toggle}>x</button>\n', () => {
  const r = runI18nGate();
  expect("M8 ui 基座 aria-label 走 t() ⇒ 不红", !r.out.includes("__i18n-gate-fixture.svelte"), r.out);
});

// ════════════════════════════════════════════════════════════
// 报告
// ════════════════════════════════════════════════════════════

console.log("\n══════ 闸门负向验证 ══════\n");
for (const r of results) {
  console.log(`${r.ok ? "✅" : "❌"} ${r.name}`);
  if (!r.ok && r.detail) {
    for (const line of r.detail.split("\n").slice(0, 12)) console.log(`     ${line}`);
  }
}
console.log(`\n${failures === 0 ? "✅ 全部通过" : `❌ ${failures} 条断言失败`}（共 ${results.length} 条）\n`);

if (existsSync(FIXTURE)) unlinkSync(FIXTURE);
process.exit(failures === 0 ? 0 : 1);
