/**
 * ⭐ **只留卡片的解析层** —— md 语法一概不转，原样当文本。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么要有这个（2026-11-04 煊拍板）
 * ══════════════════════════════════════════════════════════════
 * 输入框用富文本**只为了一件事**：图片/文件链接显示成卡片。
 * 用户原话：
 *
 *   「md 的支持，我体验了下感到非常难受 —— 因为他转换后格式变了反而更影响我编辑。」
 *   「有样式反而不舒服。workbuddy 等带卡片但不带样式，用着反而舒服。」
 *
 * workbuddy 的做法是 **自洽** 的：md 一概不转，只有文件转卡。
 * 我们之前是「半转」—— 打 `# ` 变标题（真的大了），打 `- ` 没圆点，
 * 打 `> ` 毫无变化。**半转比全不转更让人困惑**：先给承诺，再逐条失信。
 *
 * ══════════════════════════════════════════════════════════════
 * 做法：在 **remark 层**把非卡片结构拍平成纯文本
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么不在 schema 层硬删节点：那会**丢内容** ——
 * mdast 解析出 heading，schema 里没有 heading ⇒ 整段消失。
 * 所以必须**先拍平 AST，再交给 schema**，内容一个字符都不丢。
 *
 * 切片用 `node.position` + 原始 markdown（`file.value`），
 * **不是自己重拼** `#`.repeat(depth) —— 那会把 `*` 列表重拼成 `-`，
 * 用户原文被悄悄改写。位置切片保证 round-trip 逐字一致。
 *
 * ══════════════════════════════════════════════════════════════
 * 保留什么、拍平什么
 * ══════════════════════════════════════════════════════════════
 * 保留（这几样是「编辑器的骨架」和「卡片」，不是 md 语法）：
 *   root / paragraph / text / break    —— 段落、文字、换行
 *   image                              —— 图片缩略图（会被 remarkAttachment 改成卡片）
 *   attachment                         —— 文件卡片本体 *
 * 拍平（全部变字面量文本）：
 *   heading / blockquote / list / listItem / code / emphasis /
 *   strong / inlineCode / html / thematicBreak / table …
 *
 * ⚠️ `link` **不在这份清单里**（2026-11-15, issue #557）——
 * 见 `flattenInline` 的 `INLINE_KEEP` 注释：它是结构不是排版，
 * 而且 `cardOnlySchema` 现在装了 link mark，两边必须一致。
 *
 * 判据：**会不会让用户看到「这不是我打的字符」**。
 * 会 ⇒ 拍平。卡片是唯一例外，因为它表达的是「这个文件在这儿」，不是排版。
 */

import { $remark } from "@milkdown/kit/utils";

/** 这些节点原样保留（结构骨架 + 卡片），其余一律拍平 */
const KEEP = new Set(["root", "paragraph", "text", "break", "image", "attachment"]);

type MdNode = {
  type?: string;
  value?: string;
  children?: MdNode[];
  position?: {
    start?: { offset?: number };
    end?: { offset?: number };
  };
};

/**
 * 把一段**含换行的字面量**变成 ProseMirror 能接受的 inline 序列。
 *
 * ⚠️ text 节点**不能含换行**（PM 的硬约束），
 * 所以换行要拆成 `break` 节点，否则整段文本会被吞掉。
 */
function literalToInline(literal: string): MdNode[] {
  const out: MdNode[] = [];
  literal.split("\n").forEach((line, i) => {
    if (i > 0) out.push({ type: "break" });
    if (line) out.push({ type: "text", value: line });
  });
  return out;
}

/**
 * 把 inline 层的一串节点拍平成文本。
 *
 * paragraph 里可能有 strong/emphasis/inlineCode/link 这些**包裹型**节点，
 * 它们的字面量（`**粗**`、`` `码` ``、`[文字](url)`）就是原文切片。
 *
 * ⚠️ **`link` 单独处理**（2026-11-15, issue #557）：
 *
 * 它不能像其余那样切片成字面量 —— 因为 `MarkdownInput.svelte` 的
 * `cardOnlySchema` 现在**装了 link mark**（为了保住粘贴进来的 URL）。
 * 切回字面量的话，schema 里那个 mark 就是死的，两条路给出不同结果：
 *
 * | 来源 | 路径 | 结果（不特殊处理时） |
 * |---|---|---|
 * | 网页复制的链接（剪贴板带 html） | DOMParser + linkSchema | 真链接 ✓ |
 * | 地址栏复制的 URL（只有 text） | remark + 拍平 | 字面量 `[文字](url)` ✗ |
 *
 * ⇒ 把 link 保留下来，交给 `linkSchema.parseMarkdown` 变成 mark。
 * 两边都是真链接，行为一致。
 *
 * 会不会跟「md 语法一概不转」冲突？**不会**：
 * 那条约束的是**用户手打的 md 语法**（`# ` 变标题之类）。
 * 链接是**结构不是排版** —— 用户看到 `[文字](url)` 变成「文字」加下划线，
 * 丢的不是“我打的字符”，而是多余的语法噪音；而 URL **一个字节都不会丢**
 * （藏在 `href` 里，悬停/右键/复制链接都在）。
 *
 * ⚠️ **`image` 仍然保留在 `KEEP` 里**，不受这条影响。
 */
const INLINE_KEEP = new Set(["link"]);

function flattenInline(nodes: MdNode[], src: string): MdNode[] {
  const out: MdNode[] = [];
  for (const n of nodes) {
    if (!n.type || KEEP.has(n.type) || INLINE_KEEP.has(n.type)) {
      // 保留：image / text / break / link
      out.push(n);
      continue;
    }
    const sliced = slice(n, src);
    if (sliced != null) {
      out.push(...literalToInline(sliced));
    } else if (Array.isArray(n.children)) {
      // 拿不到位置就递归（至少不丢子内容）
      out.push(...flattenInline(n.children, src));
    }
  }
  return out;
}

/** 用 position 从原始 markdown 精确切片；拿不到返回 null */
function slice(node: MdNode, src: string): string | null {
  const s = node.position?.start?.offset;
  const e = node.position?.end?.offset;
  if (typeof s !== "number" || typeof e !== "number") return null;
  return src.slice(s, e);
}

/**
 * ⭐ 纯转换函数 —— **把逻辑从 `$remark` 里抽出来，是为了能单测**。
 *
 * `$remark` 返回的是一个要吃 Milkdown `ctx` 的 composable，
 * 直接调它需要一整个 editor 上下文 —— 那会把一条断言测试变成集成测试。
 * 抽出来后：`remark().parse(md)` 得到 mdast，直接喂进来就能验。
 *
 * @param ast  mdast 树（会被**原地修改** `root.children`）
 * @param file remark 的 vfile（只用到 `.value` = 原文，用于 position 切片）
 */
export function plainTextOnlyTransform(
  ast: unknown,
  file?: { value?: unknown },
): void {
  const root = ast as MdNode;
  if (!root || !Array.isArray(root.children)) return;

  const src = typeof file?.value === "string" ? file.value : "";

  const walkBlocks = (nodes: MdNode[]): MdNode[] => {
    const out: MdNode[] = [];
    for (const n of nodes) {
      if (!n.type) continue;

      if (KEEP.has(n.type)) {
        if (n.type === "paragraph" && Array.isArray(n.children)) {
          out.push({ ...n, children: flattenInline(n.children, src) });
        } else {
          out.push(n);
        }
        continue;
      }

      // ── 需要拍平 ──
      const sliced = slice(n, src);
      if (sliced != null) {
        out.push({
          type: "paragraph",
          children: literalToInline(sliced),
          ...(n.position ? { position: n.position } : {}),
        });
      } else if (Array.isArray(n.children)) {
        // 兜底：拿不到位置就往下走（容器类节点如 blockquote/list）
        const inner = walkBlocks(n.children);
        out.push(...(inner.length ? inner : []));
      }
      // 什么都没有就丢掉（比如 thematicBreak 无位置）—— 但正常都有位置
    }
    return out;
  };

  root.children = walkBlocks(root.children);
}

/**
 * 主插件：遍历整棵 mdast，块级非保留节点 → 一个 paragraph 包字面量文本。
 */
export const remarkPlainTextOnly = $remark(
  "remark-plain-text-only",
  () => () => plainTextOnlyTransform,
);
