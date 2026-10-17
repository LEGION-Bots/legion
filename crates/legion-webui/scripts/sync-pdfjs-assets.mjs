/**
 * 把 `pdfjs-dist` 的**运行时资源**（CMap / 标准字体）复制到 `public/pdfjs/`。
 *
 * ## 为什么需要
 *
 * 中文 / 日文 / 韩文 PDF 用 **CMap 编码**（`UniGB-UCS2-H` 这类）。
 * 这些 PDF **往往不嵌字体**（依赖阅读器的内置字体）⇒ pdf.js 必须去
 * `cMapUrl` 指向的目录取 `.bcmap` 文件，否则：
 *
 * ```
 * Warning: Error during font loading: Ensure that the `cMapUrl` API parameter is provided.
 * ```
 * ⇒ **整页空白**（只画得出图形，画不出字）。
 *
 * （实测：`/tmp/docviewer-test.pdf` 就是这个情况 —— 3 页、中文、字体没嵌入。
 *  而 `/tmp/test-en.pdf`（Helvetica）正常，因为它不需要 CMap。）
 *
 * ## 为什么复制而不是直接用 node_modules
 *
 * 开发时 vite 能服务 node_modules，但 **`vite build` 之后不会打包它们** ⇒
 * 生产包里就 404 了。复制到 `public/` 才能进 `dist/`。
 *
 * ## 为什么不在仓库里存一份
 *
 * 169 个 .bcmap ≈ 1.4MB，是**依赖的产物**，入库会跟 `pdfjs-dist` 版本脱钩
 * （升级 pdf.js 后忘了更新 ⇒ 中文突然不显示）。
 * ⇒ 每次 `dev` / `build` 前自动从 node_modules 同步。
 */

import { cp, mkdir, readdir, stat } from "node:fs/promises";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const src = join(root, "node_modules", "pdfjs-dist");
const dst = join(root, "public", "pdfjs");

/** 要复制哪些子目录（其余的不需要）。 */
const DIRS = ["cmaps", "standard_fonts"];

/** 只复制这些扩展名（跳过 .map 之类，省体积）。 */
const KEEP = /\.(bcmap|pfb|ttf|otf)$/;

async function copyFiltered(from, to) {
  await mkdir(to, { recursive: true });
  const entries = await readdir(from, { withFileTypes: true });
  for (const e of entries) {
    const s = join(from, e.name);
    const d = join(to, e.name);
    if (e.isDirectory()) {
      await copyFiltered(s, d);
    } else if (KEEP.test(e.name)) {
      await cp(s, d);
    }
  }
}

if (!existsSync(src)) {
  console.error(`❌ 找不到 pdfjs-dist：[${src}] —— 先 npm install`);
  process.exit(1);
}

let copied = 0;
for (const dir of DIRS) {
  const from = join(src, dir);
  if (!existsSync(from)) {
    console.warn(`⚠️ 跳过（不存在）：${dir}`);
    continue;
  }
  await copyFiltered(from, join(dst, dir));
  const files = (await readdir(join(dst, dir))).length;
  copied += files;
  console.log(`  ✅ ${dir}: ${files} 个文件`);
}

// 记一下来源版本（排查"为什么中文突然不显示"时有用）
const pkg = JSON.parse(
  await (await import("node:fs/promises")).readFile(join(src, "package.json"), "utf8"),
);
const { writeFile } = await import("node:fs/promises");
await writeFile(
  join(dst, "VERSION"),
  `pdfjs-dist ${pkg.version}\n由 scripts/sync-pdfjs-assets.mjs 自动生成，请勿手改。\n`,
);

const total = await stat(dst);
console.log(`✅ pdf.js 运行时资源已同步到 public/pdfjs（${copied} 个文件，含 VERSION）`);
