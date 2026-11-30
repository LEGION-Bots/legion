/**
 * 代码块 probe —— 用**项目自己的** marked 渲染，看真实效果。
 *
 * 判据：**看到什么就是什么** —— 不手抄样式，直接引真实 CSS、调真实函数。
 * （为了看一个组件远征操作主界面是错的方法，见 frontend-dev skill）
 */
import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";
import { attachCodeCopy } from "$lib/markdown/code-copy";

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
  /**
   * ⭐ 2026-11-30：复制按钮的真机验在这里。
   *
   * 探针页不接 i18n（只给开发看），文案写死。**必须挂 attach** ——
   * 不挂的话按钮是个没文案、点了没反应的壳（渲染期只出结构）。
   *
   * ⚠️ 没挂 dompurify / 没有 jsdom（全仓只有 node 环境测试）⇒
   *    「点击 → 剪贴板里真有什么」这条只能在真浏览器里验，这里是唯一入口。
   */
  attachCodeCopy(el, () => ({
    copy: "复制",
    copied: "已复制",
    copyFailed: "复制失败",
  }));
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

  // ══════════ 复制按钮（2026-11-30）══════════
  const wraps = document.querySelectorAll("#case-now .md-code");
  const btns = document.querySelectorAll("#case-now [data-code-copy]");
  lines.push("");
  lines.push(`.md-code 数量: ${wraps.length} / 按钮数量: ${btns.length}`);
  if (btns[0]) {
    const cs = getComputedStyle(btns[0]);
    const wrapRect = (btns[0].closest(".md-code") as HTMLElement).getBoundingClientRect();
    const r = btns[0].getBoundingClientRect();
    lines.push(
      `按钮: position=${cs.position} opacity=${cs.opacity} size=${Math.round(r.width)}x${Math.round(r.height)}`,
    );
    lines.push(
      `按钮相对卡片: top=${Math.round(r.top - wrapRect.top)} right=${Math.round(wrapRect.right - r.right)}`,
    );
    lines.push(
      `title=${(btns[0] as HTMLElement).title || "(空)"} aria-label=${btns[0].getAttribute("aria-label") || "(空)"}`,
    );
  }

  /**
   * ⚠️ 这个探针页**只能验结构 / 位置 / 文案**，验不了“剪贴板里到底是什么”——
   *    真机里要点得是真鼠标，`btn.click()` 是合成事件，浏览器不认作 user gesture
   *    ⇒ `writeText` 会被拒，测出来的是“权限不对”而不是“代码不对”。
   *    真要验内容：CDP 真鼠标点 + 劫持 `navigator.clipboard.writeText` 记下入参（一次就够）。
   */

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
