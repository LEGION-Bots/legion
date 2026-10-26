/**
 * 代码块 probe —— 用**项目自己的** marked 渲染，看真实效果。
 *
 * 判据：**看到什么就是什么** —— 不手抄样式，直接引真实 CSS、调真实函数。
 * （为了看一个组件远征操作主界面是错的方法，见 frontend-dev skill）
 */
import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";

const SAMPLE = `
前面一段正文，说明接下来是代码。

\`\`\`typescript
export function isStreaming(messages: ChatMessage[]): boolean {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.kind === "assistant") return m.status === "streaming";
  }
  return false;
}
\`\`\`

中间夹一句说明，还有内联 \`inline code\` 混排。

\`\`\`bash
npm run typecheck && npm run check:tokens
\`\`\`

\`\`\`
没有语言标签的裸块
第二行
\`\`\`

后面的正文继续。
`;

function fill(id: string) {
  const el = document.getElementById(id);
  if (!el) return;
  el.innerHTML = renderBubbleMarkdown(SAMPLE);
  // 改法 B：把 lang 提到 pre 的 data-lang 上（CSS ::before 读它）
  el.querySelectorAll("pre > code").forEach((code) => {
    const cls = [...code.classList].find((c) => c.startsWith("language-"));
    const lang = cls ? cls.replace("language-", "") : "";
    if (lang) (code.parentElement as HTMLElement).dataset.lang = lang;
  });
}

fill("case-now");
fill("case-a");
fill("case-b");

// ══════════ 测量：code 块的**实际**背景色 vs 消息区背景色 ══════════
requestAnimationFrame(() => {
  const lines: string[] = [];

  const msgs = document.querySelector(".msgs");
  const bgMsgs = msgs ? getComputedStyle(msgs).backgroundColor : "?";

  lines.push(`消息区 (.msgs) 背景: ${bgMsgs}`);
  lines.push("");

  const cases: [string, string][] = [
    ["现状", "#case-now"],
    ["改法A", "#case-a"],
    ["改法B", "#case-b"],
  ];

  for (const [name, sel] of cases) {
    const pre = document.querySelector(`${sel} pre`);
    if (!pre) {
      lines.push(`${name}: 没找到 pre ❌`);
      continue;
    }
    const cs = getComputedStyle(pre);
    lines.push(
      `${name}: bg=${cs.backgroundColor} border=${cs.borderColor} radius=${cs.borderRadius}`,
    );
  }

  // 关键判据：code 块背景 跟 消息区背景 是不是同一个色
  const preNow = document.querySelector("#case-now pre");
  if (preNow && msgs) {
    const a = getComputedStyle(preNow).backgroundColor;
    const b = getComputedStyle(msgs).backgroundColor;
    lines.push("");
    lines.push(
      a === b
        ? `⚠️ 现状：code 块背景 **跟消息区同色** (${a}) ⇒ 只靠 1px 边框区分`
        : `✅ 现状：code 块背景 (${a}) ≠ 消息区 (${b}) ⇒ 有对比`,
    );
  }

  // pre 数量 + 语言标签情况
  const pres = document.querySelectorAll("#case-now pre").length;
  const langs = [...document.querySelectorAll("#case-now pre > code")]
    .map((c) => [...c.classList].find((x) => x.startsWith("language-")) ?? "(无)")
    .join(" / ");
  lines.push("");
  lines.push(`pre 数量: ${pres}`);
  lines.push(`语言 class: ${langs}`);

  const out = document.getElementById("out");
  if (out) out.textContent = lines.join("\n");
});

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
