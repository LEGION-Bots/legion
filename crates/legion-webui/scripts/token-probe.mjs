#!/usr/bin/env node
/**
 * Token 探针 —— 把「老 token 还剩多少引用」量成一张地图。
 *
 * ══════════════════════════════════════════════════════════════
 * ⭐ 为什么需要这个（2026-11-11 煊定的 A 策略）
 * ══════════════════════════════════════════════════════════════
 *
 * webui 切成 shadcn 组件化，但 `app.css` 那 113 个老 token **不现在删**。
 *
 * 理由（煊的原话，比我的判断准）：
 *
 *   > 最后这些 Token 都会变成孤岛和引用的探针，用来清扫剩下的角落。
 *   > 最后扫干净了就是孤岛，那么就可以删除掉了。
 *   > **现在删掉带来的问题很大。将来你没有一个 root 去 grep 出哪里还残留。**
 *
 * ⇒ **token 是唯一的索引。** 删掉 = 把地图烧了再找路。
 *   只要 `--pane` 还有引用，就说明那块还没迁。
 *
 * ## 这个脚本干什么
 *
 * 把「还有多少没迁」变成一个可以直接看的数字，两个视角：
 *
 *   ① **按 token** —— 哪个 token 最顽固（引用最多 ⇒ 最后才死）
 *   ② **按文件** —— 哪个文件欠债最重（⇒ 下一个该迁它）
 *
 * ## 用法
 *
 *   node scripts/token-probe.mjs            # 两个视角都打
 *   node scripts/token-probe.mjs --by-token # 只看 token
 *   node scripts/token-probe.mjs --by-file  # 只看文件
 *   node scripts/token-probe.mjs --json     # 给脚本用
 *
 * ⚠️ 这是**报告工具**，不是闸门 —— 永远 exit 0，不拦任何东西。
 *    它的价值是「看得见」，不是「挡得住」。
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");
const APP_CSS = join(SRC, "app.css");

const asJson = process.argv.includes("--json");
const onlyToken = process.argv.includes("--by-token");
const onlyFile = process.argv.includes("--by-file");
const showAll = process.argv.includes("--all");

/** 从 app.css 抓全部 token 定义 */
function readTokens() {
  const out = [];
  for (const line of readFileSync(APP_CSS, "utf8").split("\n")) {
    const m = line.match(/^\s*(--[a-z0-9-]+)\s*:/);
    if (m) out.push(m[1]);
  }
  return [...new Set(out)].sort();
}

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else if (/\.(svelte|css|ts)$/.test(name)) out.push(p);
  }
  return out;
}

const tokens = readTokens();
const files = walk(SRC).filter((f) => f !== APP_CSS);

/**
 * 统计引用。
 *
 * ⚠️ 只认 `var(--x)` 形式 —— 那才是**真的在用**。
 *    注释里提到 `--pane` 不算（否则 `app.css` 自己的决策注释会把所有 token 都算成「在用」）。
 *
 * ⚠️ 不剥 CSS 块注释。代价是「注释里写 var(--x)」会误算，
 *    但那种情况极少，而实现完整的注释状态机成本高、且这脚本不影响交付。
 *    判据：**报告工具的精度要求低于闸门** —— 宁可多算一个，不能漏算。
 */
function countRefs() {
  /** @type {Map<string, {count: number, files: Map<string, number>}>} */
  const byToken = new Map(tokens.map((t) => [t, { count: 0, files: new Map() }]));
  /** @type {Map<string, {count: number, tokens: Map<string, number>}>} */
  const byFile = new Map();

  for (const file of files) {
    const rel = relative(ROOT, file).split("\\").join("/");
    const src = readFileSync(file, "utf8");

    for (const t of tokens) {
      const re = new RegExp(`var\\(\\s*${t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*[,)]`, "g");
      const n = (src.match(re) || []).length;
      if (n === 0) continue;
      const ent = byToken.get(t);
      ent.count += n;
      ent.files.set(rel, n);

      if (!byFile.has(rel)) byFile.set(rel, { count: 0, tokens: new Map() });
      const fe = byFile.get(rel);
      fe.count += n;
      fe.tokens.set(t, n);
    }
  }
  return { byToken, byFile };
}

const { byToken, byFile } = countRefs();

const totalRefs = [...byToken.values()].reduce((a, e) => a + e.count, 0);
const deadTokens = tokens.filter((t) => byToken.get(t).count === 0);
const liveTokens = tokens.filter((t) => byToken.get(t).count > 0);

if (asJson) {
  console.log(
    JSON.stringify(
      {
        tokens: Object.fromEntries(
          [...byToken.entries()]
            .map(([t, e]) => [t, { count: e.count, files: Object.fromEntries(e.files) }])
            .sort((a, b) => b[1].count - a[1].count)
        ),
        files: Object.fromEntries(
          [...byFile.entries()]
            .map(([f, e]) => [f, { count: e.count, tokens: Object.fromEntries(e.tokens) }])
            .sort((a, b) => b[1].count - a[1].count)
        ),
        summary: {
          tokenTotal: tokens.length,
          tokenLive: liveTokens.length,
          tokenDead: deadTokens.length,
          refTotal: totalRefs,
          fileTotal: byFile.size,
        },
      },
      null,
      2
    )
  );
  process.exit(0);
}

// ────────────────────────────────────────────────────────────
// 报告
// ────────────────────────────────────────────────────────────

console.log(`
════════ Token 探针 ════════
  token 总数    ${tokens.length}
  还有引用      ${liveTokens.length}   ← 它们是「清扫进度条」的分母
  零引用        ${deadTokens.length}   ← 可以删了（但留着也无害）
  引用总数      ${totalRefs} 处
  涉及文件      ${byFile.size}
`);

if (!onlyFile) {
  console.log("── ① 按 token（引用多的 = 最顽固，最后才死）──\n");
  const sorted = [...byToken.entries()].sort((a, b) => b[1].count - a[1].count);
  const limit = showAll ? sorted.length : 30;
  for (const [t, e] of sorted.slice(0, limit)) {
    if (e.count === 0) continue;
    const bar = "█".repeat(Math.min(30, Math.round(e.count / 4)));
    console.log(`  ${String(e.count).padStart(4)} 处 ${String(e.files.size).padStart(2)} 文件  ${t.padEnd(22)} ${bar}`);
  }
  if (!showAll && sorted.length > limit) {
    console.log(`  … 还有 ${sorted.filter(([, e]) => e.count > 0).length - limit} 个（--all 看全）`);
  }
}

if (!onlyToken) {
  console.log("\n── ② 按文件（欠债重的 = 下一个该迁它）──\n");
  const sortedF = [...byFile.entries()].sort((a, b) => b[1].count - a[1].count);
  const limitF = showAll ? sortedF.length : 20;
  for (const [f, e] of sortedF.slice(0, limitF)) {
    console.log(`  ${String(e.count).padStart(4)} 处  ${f}`);
  }
  if (!showAll && sortedF.length > limitF) {
    console.log(`  … 还有 ${sortedF.length - limitF} 个文件（--all 看全）`);
  }
}

if (deadTokens.length > 0) {
  console.log(`\n── 零引用（孤岛，已可删）──\n`);
  for (const t of deadTokens) console.log(`  ${t}`);
}

console.log(`
💡 怎么用这张表：
   · 迁完一个界面 ⇒ 相关 token 的引用数会掉 ⇒ **再跑一次就能看见**
   · 一个 token 的引用降到 0 ⇒ 它就是孤岛 ⇒ 可以删
   · 全部归零的那天 = 老 token 体系正式退休

   详细：node scripts/token-probe.mjs --all
`);
