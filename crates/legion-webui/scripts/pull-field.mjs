/**
 * 从 shadcn-svelte registry 拉 `field` 组件，按 legion 的 components.json 替换 alias。
 *
 * ⚠️ 为什么要脚本而不是手抄：11 个文件、几百行，手抄必然抄错一两个字符，
 *    而那种错通常在 typecheck 里报得莫名其妙。registry 里的 `content` 就是
 *    官方 CLI 要写进磁盘的原文 —— 原样落 + 换 alias 是最忠实的做法。
 *
 * 用法：node scripts/pull-field.mjs   （在 crates/legion-webui 下跑）
 */
import { writeFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";

const REGISTRY = "https://shadcn-svelte.com/registry/field.json";
const OUT_DIR = join("src", "lib", "components", "ui", "field");

/**
 * alias 对照表 —— 抄自 components.json。
 *
 * ⚠️ 顺序要紧：`$UI$` 必须在 `$COMPONENTS$` 之前替换吗？其实不会冲突
 * （两个 token 字面不同），但 `$UTILS$` 后面跟着 `.js` 是 registry 的写法
 * （`$UTILS$.js` → `$lib/utils.js`），所以只换 token 本身，别碰后缀。
 */
const ALIASES = {
  $UTILS$: "$lib/utils",
  $UI$: "$lib/components/ui",
  $COMPONENTS$: "$lib/components",
  $HOOKS$: "$lib/hooks",
  $LIB$: "$lib",
};

const res = await fetch(REGISTRY);
if (!res.ok) {
  console.error(`registry 取不到：HTTP ${res.status}`);
  process.exit(1);
}
const item = await res.json();

mkdirSync(OUT_DIR, { recursive: true });

let count = 0;
for (const f of item.files) {
  const name = f.target.split("/").pop();
  if (!name) continue;
  let body = f.content;
  for (const [token, value] of Object.entries(ALIASES)) {
    body = body.split(token).join(value);
  }
  // ⚠️ registry 用的是 tab 缩进，legion 的 .editorconfig / prettier 也认 tab —— 不动它。
  writeFileSync(join(OUT_DIR, name), body, "utf8");
  count++;
  console.log(`  ${name.padEnd(28)} ${body.length} B`);
}

console.log(`\n✅ 落了 ${count} 个文件到 ${OUT_DIR}`);
