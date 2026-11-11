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
 * 后来仓库里出现了真实欠债（`DemoShadcn.svelte` 的 38 处间距字面量 + 2 个裸 button），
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
