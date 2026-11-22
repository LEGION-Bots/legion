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

import { writeFileSync, unlinkSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const FIXTURE = join(ROOT, "src", "__gate-negative-fixture.svelte");
const GATE = join(ROOT, "scripts", "check-tokens.mjs");
const ICONS_GATE = join(ROOT, "scripts", "check-icons.mjs");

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
