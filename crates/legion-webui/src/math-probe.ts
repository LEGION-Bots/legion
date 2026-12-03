/**
 * 数学公式 probe —— 用**项目自己的**渲染器，看真实效果。
 *
 * 判据同 `code-probe.ts`：**看到什么就是什么** —— 不手抄样式、不手抄 HTML，
 * 直接引真实 CSS、调真实函数。为了看一屏渲染远征主界面是错的方法。
 *
 * ⚠️ 这个探针**只验「看起来对不对」**：字体加载、基线、居中、超宽滚动、深浅两套。
 *    它验不了流式（那要看 `withHighlight: false` 那条路 + 真实增量节奏）。
 */

import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";

const SAMPLE = `# 数学公式

行内：设 $a_1 + b_2 = c^2$，当 $\\alpha \\to 0$ 时收敛。

块级：

$$
\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}
$$

分数与矩阵：

$$
\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}
\\begin{pmatrix} x \\\\ y \\end{pmatrix}
= \\begin{pmatrix} ax + by \\\\ cx + dy \\end{pmatrix}
$$

## 不该被认成公式的（这一段必须**原样**显示）

单价 $50，总价 $500，省了。
卖 $5 一 $10，别犹豫。
环境变量 $HOME 和 $PATH 都要。
`

const WRONG = `坏公式：$\\badcmd$ 和 $\\frac{1}{$ —— 后面这句必须还在。`

const WIDE = `超宽公式（应该**横向滚动**，不许撑破容器）：

$$
\\sum_{i=1}^{n} \\left( \\frac{\\partial^2 u}{\\partial x_i^2} + \\frac{\\partial^2 u}{\\partial y_i^2} + \\frac{\\partial^2 u}{\\partial z_i^2} \\right) = \\iiint_{\\Omega} \\rho(x,y,z,t) \\, \\varphi(x,y,z) \\, dx \\, dy \\, dz
$$
`

const CODE = `代码里的 \`$a$\` 和：

\`\`\`bash
echo $HOME and $PATH
\`\`\`
`

const md = [SAMPLE, WRONG, WIDE, CODE].join("\n\n");

function main(): void {
  const host = document.getElementById("case-body");
  if (!host) return;

  const t0 = performance.now();
  host.innerHTML = renderBubbleMarkdown(md, { withHighlight: true });
  const t1 = performance.now();

  const mathEls = host.querySelectorAll("[data-math]");
  const blocks = host.querySelectorAll(".md-math-block");
  const katexEls = host.querySelectorAll(".katex");
  const errors = host.querySelectorAll('[style*="var(--danger)"]');
  const mml = host.querySelectorAll(".katex-mathml");

  const lines: string[] = [];
  lines.push(`渲染 ${md.length} 字符：${(t1 - t0).toFixed(2)}ms`);
  lines.push(`data-math: ${mathEls.length}（块级 ${blocks.length} / .katex ${katexEls.length}）`);
  lines.push(`走 errorColor 的：${errors.length} 个（坏公式那两条）`);
  lines.push(`MathML 副本：${mml.length} 个（output 是 htmlAndMathml 时 = 公式数）`);

  // 字体到底到没到 —— katex 的 CSS 如果没被 @import 进来，这里会是 0 且公式会塌
  const fonts = document.fonts;
  const katexFonts = ["KaTeX_Main", "KaTeX_Math", "KaTeX_Size1", "KaTeX_Size2", "KaTeX_AMS"];
  lines.push(
    `document.fonts.size = ${fonts.size}；KaTeX 家族在册：` +
      katexFonts.filter((f) => fonts.check(`16px ${f}`) || [...fonts].some((x) => x.family.includes(f))).join(", "),
  );

  // 超宽公式的滚动容器真的在滚吗
  const wide = blocks[blocks.length - 1] as HTMLElement | undefined;
  if (wide) {
    const cs = getComputedStyle(wide);
    lines.push(`超宽块: overflow-x=${cs.overflowX} client=${wide.clientWidth} scroll=${wide.scrollWidth}`);
  }

  const out = document.getElementById("out");
  if (out) out.textContent = lines.join("\n");
}

void main();

declare global {
  interface Window {
    setTheme?: (m: string, b: HTMLElement) => void;
  }
}

window.setTheme = (mode: string, btn: HTMLElement) => {
  document.documentElement.dataset.theme = mode;
  document
    .querySelectorAll(".modes button")
    .forEach((b) => b.setAttribute("aria-pressed", "false"));
  btn.setAttribute("aria-pressed", "true");
};
