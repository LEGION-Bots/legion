/**
 * 导出主题 preset（#738）—— **构建期**脚本，不是运行时。
 *
 * ## 为什么是构建期，不是界面上点一下
 *
 * legion 是浏览器里跑的（Tauri WebView），运行时**读不到 CSS 源文件**，
 * 而 `getComputedStyle` 拿到的是 `light-dark()` **按当前 color-scheme 解完的
 * 单边颜色** —— 另一半（另一套主题）直接丢了。用 computed style 导出，
 * 导出来的永远只有"你此刻在看的那一套"。
 *
 * ⇒ 导出必须读**源文件**，所以放构建期。产物提交进仓库，diff 可见。
 *   界面上的「导出」只要下载这份产物即可，不需要自己算。
 *
 * ## 为什么不在这里重写一份 `light-dark()` 解析
 *
 * 解析逻辑只有一份：`src/lib/theme/preset.ts`（有 29 条单测）。
 * 这个脚本 import 它 —— **重复实现必然漂**，两份解析器迟早对不上。
 *
 * ## 用法
 *
 * ```
 * node_modules/.bin/vite-node scripts/export-theme-preset.ts          # 生成
 * node_modules/.bin/vite-node scripts/export-theme-preset.ts --check  # 只校验是否最新（CI 用）
 * ```
 */

import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { buildRegistryItem, collectFromCss } from "../src/lib/theme/preset.js";

const ROOT = path.resolve(import.meta.dirname, "..");
const OUT = path.join(ROOT, "src/lib/theme/preset.generated.json");

/** 读取顺序有感：`app.css` 在前（品牌色唯一事实源），`tailwind.css` 在后。 */
const SOURCES = ["src/app.css", "src/tailwind.css"] as const;

function generate(): string {
  const texts = SOURCES.map((rel) => {
    const abs = path.join(ROOT, rel);
    try {
      return readFileSync(abs, "utf8");
    } catch (e) {
      console.error(`读不到 ${rel}：${(e as Error).message}`);
      process.exit(2);
    }
  });

  const theme = collectFromCss(texts);
  const item = buildRegistryItem(theme, {
    name: "legion-theme",
    title: "Legion 默认主题",
    description:
      "由 scripts/export-theme-preset.ts 从 src/app.css + src/tailwind.css 生成，别手改。",
  });

  // 一条自检：一个色槽都没收集到 = 解析器跟 CSS 形状脱节了，必须响
  const count = Object.keys(item.cssVars.light).length;
  if (count === 0) {
    console.error("⚠️ 一个标准色槽都没收集到 —— 解析器与 CSS 形状已脱节，拒绝写出空文件。");
    process.exit(3);
  }

  return `${JSON.stringify(item, null, 2)}\n`;
}

const next = generate();

if (process.argv.includes("--check")) {
  let current = "";
  try {
    current = readFileSync(OUT, "utf8");
  } catch {
    /* 不存在 = 过期 */
  }
  if (current !== next) {
    console.error(
      `❌ ${path.relative(ROOT, OUT)} 已过期。跑 \`npm run theme:export\` 重新生成并提交。`
    );
    process.exit(1);
  }
  console.log(`✅ ${path.relative(ROOT, OUT)} 是最新的。`);
  process.exit(0);
}

writeFileSync(OUT, next);
const item = JSON.parse(next) as { cssVars: { light: Record<string, string>; dark: Record<string, string> } };
console.log(
  `✅ 写出 ${path.relative(ROOT, OUT)}（${Object.keys(item.cssVars.light).length} 个色槽）`
);
