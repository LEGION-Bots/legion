/**
 * 注入上下文块的**出口剥壳**（issue #1318）。
 *
 * ══════════════════════════════════════════════════════════════
 * 它修的是什么
 * ══════════════════════════════════════════════════════════════
 * 模型的输故障（deepseek 老毛病）：assistant 把**框架注入进 tail 的上下文块**
 * 当成「还没说完的话」续写了出来，于是气泡里出现 7000+ 字的
 * `<memory_experience>` / `<memory_recall>` 原文，**零边界**接在汇报后面。
 *
 * ⚠️ 这不是 ides-core 的逻辑 bug —— 装配、落库、裁剪都是对的（shi 在 #1318
 *    里逐条排除过，全库严格判据只 1 次）。所以**不改库里、不改 tail 设计**，
 *    只在气泡出口加边界：raw 是历史，不洗不迁；脏是既成事实，出口转码。
 *
 * ## 这是**止血**，不是根治
 *
 * 命中就折叠，没命中就不管。命中说明模型真把注入续写出来了 ——
 * 用户展开仍能看见原文。**病灶在模型侧，这里只保证「不再零边界地糊在汇报后面」**。
 *
 * ══════════════════════════════════════════════════════════════
 * 判据：**块形态签名**，不是「提到标签」
 * ══════════════════════════════════════════════════════════════
 * 命中条件只有一个：**标签独占一行**（第 0 列起，行尾只允许空白）。
 *
 * ```
 * <memory_experience>          ← 命中（真实注入的形状）
 * 正文里提到 <memory_recall> 是行内 ——   ← 不命中（同一行还有别的字）
 * ```
 *
 * ⚠️ **不接受「标签出现在任意位置」**：shi 查这单时自己写了 11 条含裸标签的
 *    正文，被自己的判据判成故障 ——「提到」不是「复述」。agent 正常讨论记忆机制、
 *    或者引用一段注入原文来说明问题，都不该被吃掉。
 *
 * ⚠️ **不绑下一行内容**（issue 原文写的是 `<memory_recall>\n态势`）：
 *    实测 `render_recall` 的首行随 `RecallStatus` 变 —— 空库是「记忆库还是空的」、
 *    未命中是「没有找到与…相关的记忆」、成功才是「态势：…」（四档里三档首行不同）。
 *    绑「态势」会漏掉三档，而「标签独占一行」这一条已经把「行内提及」挡在外面了。
 *
 * ⚠️ **围栏（``` / ~~~）里的不算**：报告里把注入原文引用进代码块是**正常写作**，
 *    不是故障（shi 那 11 条假红里就有一半是这种）。
 * ⚠️ **缩进不命中**：签名要求第 0 列，所以四空格缩进代码块天然免疫。
 *
 * ══════════════════════════════════════════════════════════════
 * 块尾怎么定
 * ══════════════════════════════════════════════════════════════
 * 1. 先找**同名闭合标签**（`</memory_experience>` 独占一行）——
 *    真实注人是闭合的，而且三种标签会**嵌套**（`<memory_hint>` 常被包在
 *    `<memory_recall>` 里），所以不能「见到下一个签名就断」。
 * 2. 找不到闭合（现场就是**未闭合**的，见 #1318 的证据）⇒ 到下一个块签名之前，
 *    没有下一个签名就到文末。
 *
 * ⚠️ 已知取舍：未闭合块后面如果**很远**的正文里出现了字面的同名闭合标签，会被
 *    一起吞进折叠块。真实注入不会这样，代价认了 —— 反过来（见到签名就断）会让
 *    嵌套的 hint 把 recall 块切成两截，那个更常见。
 *
 * ══════════════════════════════════════════════════════════════
 * 输出形态：`<details>`，默认折叠、可展开
 * ══════════════════════════════════════════════════════════════
 * 为什么不是「直接删掉」：信息不该丢 —— 用户想核就能核。所以折叠条带字数，
 * 展开是**逐字原文**（放在 `<pre>` 里，不做二次 markdown 渲染：
 * 「逐字一致」这条判据要能一眼验）。
 *
 * 为什么走得通：`<details>` 是浏览器原生交互，**不需要任何 JS 增强**
 * （不需要像 `attachFileCards` / `attachMermaidFigures` 那样挂载后接线）。
 * 渲染层产出的 HTML 直接进 `{@html}` 就能点开。
 */

import { t } from "$lib/i18n/index.svelte";
import { escapeAttr, escapeHtml } from "./escape";

/**
 * 会被折叠的注入块标签。
 *
 * 三个都在 ides-core 的 tail 装配里产出（`crates/ides-core/src/memory.rs` /
 * `gnm_memory.rs`）。`<perception>` **不在列**：现场那次没漏它，
 * 而且它是每 turn 都在的结构性上下文，折叠它等于藏起传感器的读数 ——
 * 要不要折是另一个决定，不在这张单里顺带做。
 */
export const INJECTED_TAGS = [
  "memory_experience",
  "memory_recall",
  "memory_hint",
] as const;

export type InjectedTag = (typeof INJECTED_TAGS)[number];

/**
 * 块签名：标签**独占一行**。
 *
 * ⚠️ 第 0 列起（不 `\s*` 开头）—— 缩进就留给「四空格代码块」和「列表里的引用」。
 */
const OPEN_RE = new RegExp(`^<(${INJECTED_TAGS.join("|")})>\\s*$`);

/**
 * 占位行在 HTML 里的形态。
 *
 * ⭐ 为什么用 `<div ...></div>` 而不是一个纯文本占位串（实测，2026-12-02）：
 * marked 对**独占一行的 `<div>`** 产出**单个 block html token**，`token.text`
 * 精确等于那一行（前后空行时不会吞邻行）。这样一来 `html` renderer 能拿到
 * 一个干净的「这其实是我的占位」信号，比「纯文本占位 + 渲染完再做字符串替换」
 * 少一步脆弱的 `<p>` 包裹猜测。
 *
 * ⚠️ 代价：占位**必须前后各有一行空行**，否则 marked 的 html block 会把
 *    后续行一起吞进 token（实测：`<div ...></div>\n正文` 是**一个** token）。
 *    `collapseInjectedBlocks` 负责补空行。
 */
export const INJECTED_PLACEHOLDER_RE =
  /^<div data-injected-collapsed="(\d+)"><\/div>$/;

/** 一个被折叠的注入块。 */
export interface InjectedBlock {
  /** 标签名（不含尖括号） */
  tag: InjectedTag;
  /** 块原文 —— **逐字**（含开闭标签行，不含前后空行） */
  text: string;
}

export interface CollapseResult {
  /** 剥壳后的 markdown 源（交给 marked） */
  src: string;
  /** 按占位里的下标排队；`html` renderer 用它取正文 */
  blocks: InjectedBlock[];
}

/**
 * 逐行判断「这一行是不是在代码围栏里」。
 *
 * 开围栏行和闭围栏行**自己也算围栏内**（它们不可能是签名，跳过去也无害），
 * 这样调用方只需要 `if (inside[i]) continue`。
 *
 * ⚠️ 只认 ``` 和 ~~~（CommonMark 的两种围栏），不认四空格缩进 ——
 *    那个由 `OPEN_RE` 要求第 0 列免费挡掉，不需要第二套判据。
 */
function scanFenceStates(lines: readonly string[]): boolean[] {
  const inside: boolean[] = [];
  let open: { ch: string; len: number } | null = null;

  for (const line of lines) {
    const m = /^ {0,3}(`{3,}|~{3,})/.exec(line);
    if (open) {
      // 闭合行：同字符、长度不短于开围栏、行尾只剩空白
      const closes =
        m !== null &&
        m[1][0] === open.ch &&
        m[1].length >= open.len &&
        /^\s*$/.test(line.slice(m[0].length));
      if (closes) open = null;
      inside.push(true);
    } else if (m) {
      open = { ch: m[1][0], len: m[1].length };
      inside.push(true);
    } else {
      inside.push(false);
    }
  }

  return inside;
}

/**
 * 把源码里的注入上下文块换成占位行。
 *
 * 没命中 ⇒ 原样返回（`blocks` 为空），一点成本都不多花。
 */
export function collapseInjectedBlocks(src: string): CollapseResult {
  if (!src) return { src, blocks: [] };

  const lines = src.split("\n");
  const inside = scanFenceStates(lines);

  // ① 找出所有围栏外的块签名
  const opens: { index: number; tag: InjectedTag }[] = [];
  for (let i = 0; i < lines.length; i++) {
    if (inside[i]) continue;
    const m = OPEN_RE.exec(lines[i]);
    if (m) opens.push({ index: i, tag: m[1] as InjectedTag });
  }
  if (opens.length === 0) return { src, blocks: [] };

  // ② 逐块定界 + 替换（块之间可能有重叠：被前一块吞掉的签名，`cursor` 之后才处理）
  const out: string[] = [];
  const blocks: InjectedBlock[] = [];
  let cursor = 0;

  for (const { index, tag } of opens) {
    if (index < cursor) continue; // 已被前面的块覆盖（嵌套的 `<memory_hint>`）

    const end = findBlockEnd(lines, inside, index, tag);

    // 块之前的行原样保留
    for (let i = cursor; i < index; i++) out.push(lines[i]);

    blocks.push({ tag, text: lines.slice(index, end).join("\n") });

    // ⚠️ 前后各补一行空行：见 `INJECTED_PLACEHOLDER_RE` 的注释（marked 的 html block
    //    在有相邻非空行时会吞行）。多出来的空行在 markdown 里不产出任何节点。
    out.push("", `<div data-injected-collapsed="${blocks.length - 1}"></div>`, "");

    cursor = end;
  }

  for (let i = cursor; i < lines.length; i++) out.push(lines[i]);

  return { src: out.join("\n"), blocks };
}

/**
 * 块的 **end**（不含）。规则见文件头「块尾怎么定」。
 */
function findBlockEnd(
  lines: readonly string[],
  inside: readonly boolean[],
  start: number,
  tag: InjectedTag,
): number {
  const closeRe = new RegExp(`^</${tag}>\\s*$`);

  // ① 同名闭合标签优先（真实注人是闭合的；嵌套时 hint 的签名不该切碎 recall）
  for (let j = start + 1; j < lines.length; j++) {
    if (inside[j]) continue;
    if (closeRe.test(lines[j])) return j + 1;
  }

  // ② 未闭合 ⇒ 到下一个块签名之前
  for (let j = start + 1; j < lines.length; j++) {
    if (inside[j]) continue;
    if (OPEN_RE.test(lines[j])) return j;
  }

  // ③ 都没遇到 ⇒ 到文末
  return lines.length;
}

/**
 * 折叠条的 HTML。由 `html` renderer 在认出占位时直接返回（**不再转义**）。
 *
 * ⚠️ `block.text` 是**用户可见内容**，进 DOM 之前必须 `escapeHtml` ——
 *    它里面可能有 `</pre>`，不转义就直接破坏元素边界。
 *
 * ⚠️ 摘要文案走 `t()`（`check:i18n` 闸门盯着）：以前这里写死了中文，
 *    CI 的 i18n 闸门当场逮到（#1332）。**每次调用重新读** `t()`，
 *    不在模块顶层快照 —— 切语言后已经渲染过的旧内容不会变，但新渲染的跟着变。
 */
export function injectedBlockHtml(block: InjectedBlock): string {
  const count = block.text.length;
  // 语序属于文案（`{n}` / `{tag}` 是模板占位），不在代码里拼字符串
  const summary = t()
    .chat.injectedCollapsed.replace("{n}", String(count))
    .replace("{tag}", block.tag);
  return (
    `<details class="md-injected" data-injected-block="${escapeAttr(block.tag)}">` +
    `<summary>${escapeHtml(summary)}</summary>` +
    `<pre>${escapeHtml(block.text)}</pre>` +
    `</details>`
  );
}
