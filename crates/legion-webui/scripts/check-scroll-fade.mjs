#!/usr/bin/env node
/**
 * check-scroll-fade.mjs —— 挡住「源码里用了 `scroll-fade-*`，但这个 utility 不存在」。
 *
 * ## 由来（2026-11-30）
 *
 * `components/ui/attachment/attachment-group.svelte:17` 的 class 串里**一直**写着
 * `scroll-fade-x` —— 而本仓的 `src/tailwind.css` 从来没导入过
 * `shadcn/tailwind.css`（那个 utility 的真实定义处）。
 *
 * ⇒ 那是个**死类**：编译不报错、构建不报错、`typecheck` 不报错、只有真的渲染
 *   才看得出（而「边缘渐隐不明显」没人会当成 bug 报）。它就那么躺了很久。
 *
 * 这正是 #446/#451 那一族（`tw-animate-css` 的 59 处动画类全是死的）的同一个形状：
 * **Tailwind 对不认识的类名是静默的**。
 *
 * ## 判据（两条，缺一不可）
 *
 * **A1** 源码里出现过的每个 `scroll-fade*` 类，都必须能在编译产物里找到对应规则。
 * **A2** 源码里**至少**有一处用到 —— 否则说明这个 utility 已经没人用，
 *        闸门失去判据对象，此时应报「无对象」而不是假绿（同 #737 的教训）。
 *
 * ## ⚠️ 为什么不用 vitest
 *
 * `frontend-dev` §8 记着：**vitest 把 CSS 文件 stub 成空字符串**
 * （`?raw` 和 `import.meta.glob` 都 `length: 0`）。
 * ⇒ 「要读/编译 CSS 文本」的检查只能放 `scripts/*.mjs`。
 *
 * 用法：`node scripts/check-scroll-fade.mjs`（`npm run check:scroll-fade`）
 */

import { readFileSync, readdirSync, existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compile } from "tailwindcss";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const SRC = join(ROOT, "src");
const NODE_MODULES = join(ROOT, "node_modules");

/* ── 0. 依赖齐不齐（缺依赖时「不知道」必须和「没有」分开，同 #977） ── */
if (!existsSync(join(NODE_MODULES, "tailwindcss"))) {
	console.error("❌ 判据不可用：node_modules/tailwindcss 不存在（先 npm ci）");
	process.exit(1);
}

/* ── 1. 扫源码：哪些 scroll-fade 类被用到了 ─────────────────────── */
const SOURCE_GLOB = ["svelte", "ts", "js"];

/** 递归收集 src 下的源码文件（不引额外依赖，自己走一遍） */
function walk(dir, out = []) {
	const entries = readdirSync(dir, { withFileTypes: true });
	for (const e of entries) {
		if (e.name === "node_modules") continue;
		const p = join(dir, e.name);
		if (e.isDirectory()) walk(p, out);
		else if (SOURCE_GLOB.some((x) => e.name.endsWith(`.${x}`))) out.push(p);
	}
	return out;
}

/**
 * ⚠️ 只在**字符串字面量和 class 属性**里找，不扫注释。
 *
 * 第一版直接对整份文件跑正则 ⇒ 把注释里举例的 `scroll-fade-x` 也算成「用了」，
 * 于是「删掉真用处、只留注释」也能绿（同 #383 ⑤ 那条：检查脚本自己也会错）。
 */
/**
 * ⚠️ 只在**字符串字面量和 class 属性**里找，不扫注释。
 *
 * 第一版直接对整份文件跑正则 ⇒ 把注释里举例的 `scroll-fade-x` 也算成「用了」，
 * 于是「删掉真用处、只留注释」也能绿（同 #383 ⑤ 那条：检查脚本自己也会错）。
 *
 * ⚠️⚠️ 负向后顾 `(?<![\w-])` **不能删**（实测踩到）：
 * 第一版的正则把 `[--scroll-fade-size:2rem]` 里的 `scroll-fade-size` 也当成类名，
 * 报了一个**完全不存在的违规** —— `--scroll-fade-*` 是 CSS 自定义属性，
 * 不是 utility 类。排除「前面紧跟着 `-`」就干净了。
 * （同一条坑 `check-tokens` 也踩过：CSS 变量里的 `#abc` 被当成 3 位 hex。）
 */
const CLASS_RE = /(?<![\w-])scroll-fade(-[a-z]+)*\b/g;

const used = new Map(); // 类名 → 出现过它的文件
for (const file of walk(SRC)) {
	const text = readFileSync(file, "utf8");
	// 粗剥注释（block + 行内）—— 不追求 AST 精度，够挡「只活在注释里」即可
	const stripped = text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
	for (const m of stripped.matchAll(CLASS_RE)) {
		const cls = m[0];
		if (!used.has(cls)) used.set(cls, new Set());
		used.get(cls).add(file.slice(ROOT.length + 1));
	}
}

/* A2：判据得有对象 */
if (used.size === 0) {
	console.error("❌ 判据失去对象：src 里一处 `scroll-fade*` 都没有（闸门没东西可验）");
	process.exit(1);
}

/* ── 2. 编译 tailwind.css，看这些类能不能产出声明 ───────────────── */
const entry = join(SRC, "tailwind.css");
const css = readFileSync(entry, "utf8");

let output;
try {
	const compiler = await compile(css, {
		base: SRC,
		onDependency() {},
		/*
		 * ⚠️ 自己实现 loadStylesheet：本仓只 @import 了三个包（不是文件路径）。
		 * 直接 readFile 会在 `@import "tw-animate-css"` 上炸。
		 * 按 Node 的解析顺序猜：文件 → 目录/pathsStyle → 包描述符的各字段。
		 * （该包的 `tw-animate-css` exports["."].style = "./dist/tw-animate.css"）
		 */
		loadStylesheet: async (id) => {
			const asFile = resolve(NODE_MODULES, id);
			if (existsSync(asFile)) {
				try {
					return { content: readFileSync(asFile, "utf8"), base: dirname(asFile) };
				} catch {
					/* 是目录 ⇒ 往下走 */
				}
			}

			const pkgDir = asFile;
			const pkgFile = join(pkgDir, "package.json");
			if (existsSync(pkgFile)) {
				const pkg = JSON.parse(readFileSync(pkgFile, "utf8"));
				const rel =
					pkg.exports?.["."]?.style ??
					pkg.exports?.["."]?.import ??
					pkg.style ??
					pkg.main;
				if (rel) {
					const p = resolve(pkgDir, rel);
					if (existsSync(p)) {
						return { content: readFileSync(p, "utf8"), base: dirname(p) };
					}
				}
			}

			for (const guess of ["index.css", "dist/index.css"]) {
				const p = join(pkgDir, guess);
				if (existsSync(p)) return { content: readFileSync(p, "utf8"), base: dirname(p) };
			}

			throw new Error(`解析不到 ${id}`);
		},
	});
	output = compiler.build([...used.keys()]);
} catch (e) {
	console.error(`❌ 判据不可用：tailwind 编译失败 —— ${e.message}`);
	process.exit(1);
}

/* ── 3. 逐类断言 ───────────────────────────────────────────────── */
const missing = [];
for (const cls of used.keys()) {
	// 产物里要有 `.cls {` 或 `.cls:hover {` 这类规则
	const re = new RegExp(`\\.${cls.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![\\w-])\\s*[,{]`);
	if (!re.test(output)) missing.push(cls);
}

if (missing.length > 0) {
	console.error("❌ 源码里用了这些 `scroll-fade` 类，但编译产物里没有对应规则：");
	for (const cls of missing) {
		console.error(`   · ${cls}  ← 出现在 ${[...used.get(cls)].join(", ")}`);
	}
	console.error("");
	console.error("  多半是 `src/tailwind.css` 里那段 utility 定义被删了/漏搬了。");
	console.error("  定义来源：shadcn 的 tailwind.css（@property + @theme keyframes + @utility）。");
	process.exit(1);
}

console.log(
	`✅ scroll-fade 校验通过 —— ${used.size} 个类（${[...used.keys()].join(", ")}）都能编译出规则。`
);
