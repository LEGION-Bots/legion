#!/usr/bin/env node
/**
 * 代码高亮覆盖检查 —— **hljs 产出的每个 class，bubble.css 都要有颜色规则**。
 *
 * # 为什么需要它（真实缺陷，2026-10-26）
 *
 * 慢通道截图发现：**HTML 代码块整块看起来没高亮**（`<div class="x">` 全是正文色）。
 * 根因：`highlight.js` 的 xml 语言产出 `hljs-tag` / `hljs-name`，
 *      而 `bubble.css` 里**没有这两个 class 的规则** ⇒ 继承正文色。
 *
 * 后果是「**看起来有点闷**」，不报错、不掉样式、测试也全绿 ——
 * 最难查的那一类。
 *
 * # 为什么不能放进 vitest
 *
 * vitest 会把 CSS 文件 stub 成空字符串（实测 `?raw` 和 `import.meta.glob`
 * 都拿到长度 0）。而这个检查**必须读 CSS 文本** ⇒ 只能放脚本里。
 *
 * # 判据
 *
 * 覆盖面不是靠**记得**补，而是靠**对差集**：
 *   ① 把注册的每种语言各喂一段代码，收集 hljs 真正产出的 class
 *   ② 读 bubble.css，抽出实际定义了规则的 class
 *   ③ 差集必须为空（白名单里的是**故意不染色**的）
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import hljs from "highlight.js/lib/core";

import bash from "highlight.js/lib/languages/bash";
import c from "highlight.js/lib/languages/c";
import cpp from "highlight.js/lib/languages/cpp";
import css from "highlight.js/lib/languages/css";
import diff from "highlight.js/lib/languages/diff";
import go from "highlight.js/lib/languages/go";
import ini from "highlight.js/lib/languages/ini";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import kotlin from "highlight.js/lib/languages/kotlin";
import markdown from "highlight.js/lib/languages/markdown";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import swift from "highlight.js/lib/languages/swift";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const BUBBLE_CSS = join(ROOT, "src/lib/markdown/bubble.css");

/**
 * ⚠️ **故意不染色**的 class —— 保持正文色。
 *
 * 染色会让代码块「每个字符都有颜色」，噪音压过结构。
 * 加进这个名单要有理由，不是「懒得配」。
 */
const INTENTIONALLY_PLAIN = new Set([
  "operator", // `+` `=` `=>` `===`
  "punctuation", // `<` `>` `,` `:` `;`
]);

const LANGS = {
  bash,
  c,
  cpp,
  css,
  diff,
  go,
  ini,
  java,
  javascript,
  json,
  kotlin,
  markdown,
  python,
  rust,
  sql,
  swift,
  typescript,
  xml,
  yaml,
};

/** 每种语言一段**有代表性**的样本（要能触发该语言的主要 token 类型） */
const SAMPLES = {
  bash: '#!/bin/bash\n# c\nfor f in *.txt; do echo "$f"; done\nx=42\nr=$(date)',
  c: '#include <stdio.h>\nint main(void) { int x = 42; /* c */ return x; }',
  cpp: '#include <vector>\nclass A { public: int f() { return 1; } };',
  css: ".a { color: #fff; margin: 0; }\n/* c */\n@media (min-width: 10px) {}",
  diff: "--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new",
  go: 'package main\nimport "fmt"\nfunc main() { var x int = 42 }',
  ini: '[sec]\nkey = "v"\n# c',
  java: "public class A { private int x = 1; /* c */ }",
  javascript: "const a = (b) => `t${b}`;\nclass C {}\n// c\nlet n = 1;\nnew D();",
  json: '{"a": 1, "b": [true, null]}',
  kotlin: 'fun main() { val x: Int = 1; println("hi") }',
  markdown: "# H\n**b** *i* `c`\n[l](u)\n> q",
  python:
    'def f(n: int) -> int:\n    """doc"""\n    return n + 1\n@dec\nclass K: pass',
  rust: 'fn main() { let s: &str = "x"; }\nstruct S;\nimpl S {}\n#[derive(Debug)]',
  sql: "SELECT a, COUNT(*) FROM t WHERE x = 1; -- c",
  swift: 'let x: Int = 1\nfunc f() -> String { return "a" }',
  typescript:
    "interface I { a: number }\nconst f = (x: string): void => {};\nenum E { A }",
  xml: '<div class="c" id=\'i\'><p>text</p><!-- c --></div>',
  yaml: 'a: 1\nb:\n  - x\nc: "s"\n# c',
};

// ══════════ ① 收集 hljs 真正产出的 class ══════════
for (const [name, def] of Object.entries(LANGS)) {
  hljs.registerLanguage(name, def);
}

const produced = new Map(); // class -> Set(语言)
for (const [lang, code] of Object.entries(SAMPLES)) {
  const { value } = hljs.highlight(code, { language: lang, ignoreIllegals: true });
  for (const m of value.matchAll(/class="([^"]+)"/g)) {
    for (const c of m[1].split(/\s+/)) {
      if (!c.startsWith("hljs-")) continue;
      const bare = c.slice(5);
      if (!produced.has(bare)) produced.set(bare, new Set());
      produced.get(bare).add(lang);
    }
  }
}

// ══════════ ② 读 CSS（**排除注释**）══════════
const rawCss = readFileSync(BUBBLE_CSS, "utf8");
// ⚠️ 必须先剥注释 —— 第一版直接用 grep，把注释里写的 `.hljs-operator`
//    也当成「已定义」，白名单形同虚设，检查假绿。
const cssNoComments = rawCss.replace(/\/\*[\s\S]*?\*\//g, "");
const defined = new Set(
  [...cssNoComments.matchAll(/\.hljs-([a-z_-]+)/g)].map((m) => m[1]),
);

// ══════════ ③ 对差集 ══════════
const missing = [...produced.keys()]
  .filter((c) => !defined.has(c) && !INTENTIONALLY_PLAIN.has(c))
  .sort();

// 反向：白名单里的如果压根不产出了，说明可以删（防名单腐烂）
const staleWhitelist = [...INTENTIONALLY_PLAIN]
  .filter((c) => !produced.has(c))
  .sort();

// 反向：CSS 定义了但没有任何语言产出的 class（可能是死代码 / 拼错）
const dead = [...defined]
  .filter((c) => !produced.has(c) && !INTENTIONALLY_PLAIN.has(c))
  .sort();

// 注册表 vs 实际 import（防止「加了语言忘了注册」）
//
// ⚠️ 2026-11-28：注册表从 `markdown/render-bubble.ts` 挪到了 `$lib/code/hljs.ts`
//    （代码视图和 md 代码块要共用同一份）。这个路径**必须跟着走** ——
//    不改的话下面的 `notRegistered` 会对一个已经不存在的注册表做比对，
//    而表现是「检查通过」：它抽出来的是一个空集，跟谁都能对齐。
const RENDER_TS = join(ROOT, "src/lib/code/hljs.ts");
const renderSrc = readFileSync(RENDER_TS, "utf8");
const registeredInSrc = new Set(
  [...renderSrc.matchAll(/\["(\w+)",\s*\w+\]/g)].map((m) => m[1]),
);
const notRegistered = Object.keys(LANGS)
  .filter((l) => !registeredInSrc.has(l))
  .sort();

let failed = false;

if (missing.length) {
  failed = true;
  console.error(
    `❌ ${missing.length} 个 hljs class 产出但 bubble.css 没有颜色规则：`,
  );
  for (const c of missing) {
    const langs = [...produced.get(c)].join(", ");
    console.error(`     .hljs-${c}   ← 来自 ${langs}`);
  }
  console.error(
    "   ⇒ 会静默退成正文色（看起来「没高亮」）。\n" +
      "      补规则，或者加进本脚本的 INTENTIONALLY_PLAIN（要写理由）。",
  );
}

if (notRegistered.length) {
  failed = true;
  console.error(
    `❌ 本脚本检查了但这些语言不在 render-bubble.ts 的注册表里：${notRegistered.join(", ")}`,
  );
  console.error("   ⇒ 说明「注册表」和「检查表」漂了，两边对齐。");
}

if (staleWhitelist.length) {
  failed = true;
  console.error(
    `❌ INTENTIONALLY_PLAIN 里这些 class 已经不产出了：${staleWhitelist.join(", ")}`,
  );
  console.error("   ⇒ 从白名单删掉（防名单腐烂）。");
}

if (dead.length) {
  // ⚠️ 只是提醒，不失败 —— 多定义几组备用的 class 无害，
  //    而且换样本可能就产出了，不值得为它红。
  console.warn(
    `⚠️  ${dead.length} 个 class 有规则但当前样本没产出（可能无害）：${dead.join(", ")}`,
  );
}

if (!failed) {
  console.log(
    `✅ 代码高亮覆盖完整（检查了 ${Object.keys(LANGS).length} 种语言，` +
      `产出 ${produced.size} 个 class，CSS 定义 ${defined.size} 个）`,
  );
}

process.exit(failed ? 1 : 0);
