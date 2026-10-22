#!/usr/bin/env node
/**
 * 色值字面量校验 —— 拦「组件里写死颜色」。
 *
 * ## 为什么要有这个脚本
 *
 * 2026-10-15 实测：全项目 185 处硬编码色值里，**只有 11 处在走 token** ——
 * `app.css` 的 token 表是「理想值」，组件是照设计稿**肉眼配的近似值**，
 * 配着散、散着又配，最后同一件事有 97 种值。
 *
 * 那次归并（97 → 36 token）是**一次性**的。但**人会继续写新的** ——
 * 归并做完不加校验，三个月后又是 185 处。
 * 所以规矩必须能**自动执行**，而不是写在文档里靠自觉。
 * （同「TS 强制 mock adapter 同步」的手法：让工具挡住，别靠记性。）
 *
 * ## 判据
 *
 * - **规则**（`display:flex` / `gap:6px`）归组件 —— 随便写
 * - **值**（颜色）必须来自 `app.css` —— 一律 `var(--token)`
 *
 * ## 豁免
 *
 * 行内（或紧邻上一行）写 `token-exempt: <理由>` 注释即可。
 * 目前只有一处：iframe 的默认白底（表达的是「web 的默认底」，不是我们的主题色）。
 *
 * 用法：`npm run check:tokens`
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
// ⚠️ Windows: `new URL(...).pathname` 给出 `/C:/...`（带前导斜杠），
//    拼上 join 就变 `C:\C:\...` ⇒ 这两个闸门在 Windows 上从来没真跑过。
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");

/** 色值字面量：hex / rgb() / rgba() / hsl() */
const COLOR_RE = /#[0-9a-fA-F]{3,8}\b|\brgba?\([^)]*\)|\bhsla?\([^)]*\)/g;

/** 豁免标记（行内或上一行） */
const EXEMPT_RE = /token-exempt/;

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    // ⚠️ `.css` 也要扫（2026-10-22 加）—— 否则「把样式抽到独立 CSS 文件」
    // 就成了**绕过校验的后门**。规矩不该因为文件后缀而失效。
    else if (name.endsWith(".svelte") || name.endsWith(".css")) out.push(p);
  }
  return out;
}

const problems = [];
let scanned = 0;

for (const file of walk(SRC)) {
  const lines = readFileSync(file, "utf8").split("\n");

  // ⚠️ `app.css` 是 **token 定义处**（那里写色值是本职），跳过。
  // 组件级 `.css` 文件则整份都是样式 —— 直接扫全部行。
  if (file.endsWith("app.css")) continue;
  if (file.endsWith(".css")) {
    for (let i = 0; i < lines.length; i++) {
      const hits = lines[i].match(COLOR_RE);
      if (!hits) continue;
      let exempt = false;
      for (let k = Math.max(0, i - 5); k <= i; k++) {
        if (EXEMPT_RE.test(lines[k])) exempt = true;
      }
      if (!exempt) problems.push({ file, line: i + 1, text: lines[i].trim(), hits });
    }
    scanned += lines.length;
    continue;
  }

  // 只查 <style> 块（<script> / 模板里的字符串不算 —— 那是数据不是样式）
  let inStyle = false;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/<style[^>]*>/.test(line)) inStyle = true;
    if (inStyle) {
      const hits = line.match(COLOR_RE);
      if (hits) {
        // 豁免注释可能在**多行注释**里 → 往上找 5 行内有没有这个标记
        let exempt = false;
        for (let k = Math.max(0, i - 5); k <= i; k++) {
          if (EXEMPT_RE.test(lines[k])) {
            exempt = true;
            break;
          }
        }
        if (!exempt) {
          problems.push({
            file: relative(ROOT, file),
            line: i + 1,
            value: hits.join(", "),
            text: line.trim(),
          });
        }
      }
      scanned++;
    }
    if (/<\/style>/.test(line)) inStyle = false;
  }
}

if (problems.length === 0) {
  console.log(`✅ 色值校验通过（扫了 ${scanned} 行样式代码，无字面量）`);
  process.exit(0);
}

console.error(`\n❌ 发现 ${problems.length} 处色值字面量 —— 必须走 token\n`);
for (const p of problems) {
  console.error(`  ${p.file}:${p.line}  ${p.value}`);
  console.error(`      ${p.text}`);
}
console.error(`
怎么改：把色值换成 \`var(--token)\`（token 表见 src/app.css）。
确有必要保留字面量：在该行（或上一行）加注释 \`/* token-exempt: 理由 */\`。

为什么：散落的色值 = 换肤时「底子换了、组件还穿着旧衣服」。
      2026-10-15 实测过：185 处里只有 11 处走 token。
`);
process.exit(1);
