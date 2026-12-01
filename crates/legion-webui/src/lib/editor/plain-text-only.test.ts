/**
 * `remarkPlainTextOnly` 的判据 —— **md 语法一概不转，但链接不能丢**。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件守的是什么（issue #557）
 * ══════════════════════════════════════════════════════════════
 *
 * 现象：从网页复制一个带标题的链接粘进输入框，**URL 直接消失**，只剩标题。
 *
 * 根因是两层的：
 *  1. `cardOnlySchema` 里没有 link mark ⇒ 粘贴（走 DOMParser）时 `<a>` 被丢弃
 *  2. 这一层（remark）把 `link` 列在拍平清单里 ⇒ 纯文本粘贴时也变字面量
 *
 * 只修 ① 不够 —— 两条路会给出不同结果（双胞胎）：
 *
 * | 来源 | 路径 | 修 ① 之前 | 修 ① 之后（不修 ② 时） |
 * |---|---|---|---|
 * | 网页复制（剪贴板带 html） | DOMParser → linkSchema | 丢 URL | 真链接 ✓ |
 * | 地址栏复制（只有 text） | remark → 拍平 | 字面量 | **仍是字面量** ✗ |
 *
 * ⇒ 两边都得改。这个文件守的就是第 ② 条。
 *
 * ⚠️ **同时守住「md 语法一概不转」**（2026-11-04 煊拍板的）——
 * 那是这个输入框存在的理由（「他转换后格式变了反而更影响我编辑」）。
 * 所以这里既要断言 `link` 保住了，也要断言 `# 标题` / `**粗**` **仍然被拍平**。
 * 只测一头的话，下一次改动很容易把另一头搞坏。
 */

import { beforeAll, describe, expect, it } from "vitest";
import { plainTextOnlyTransform } from "./plain-text-only";

/** 认最小可用的 remark 形状，避免为一个测试引入 @types/mdast */
type AnyNode = {
  type?: string;
  value?: string;
  url?: string;
  title?: string | null;
  children?: AnyNode[];
};

/**
 * 跑一遍转换。
 *
 * ⚠️ **不用 `unified().use(remarkParse)`**：`remark` 的 `parse` 只做解析，
 * 而我们要的是「解析 → 拍平」这两步，拍平那步才是被测对象。
 * 手工把 `file.value` 传进去 —— 那正是 position 切片的依据（不能少）。
 */
async function run(md: string): Promise<AnyNode[]> {
  const { remark } = await import("remark");
  const { default: gfm } = await import("remark-gfm");
  const tree = remark().use(gfm).parse(md) as AnyNode;
  plainTextOnlyTransform(tree, { value: md });
  return tree.children ?? [];
}

/** 把树里所有节点类型拍平成一串，方便断言结构 */
function types(nodes: AnyNode[]): string[] {
  const out: string[] = [];
  const walk = (ns: AnyNode[]) => {
    for (const n of ns) {
      if (n.type) out.push(n.type);
      if (n.children) walk(n.children);
    }
  };
  walk(nodes);
  return out;
}

/** 收集所有 text 节点的字面量 */
function textOf(nodes: AnyNode[]): string {
  const out: string[] = [];
  const walk = (ns: AnyNode[]) => {
    for (const n of ns) {
      if (n.type === "text" && n.value) out.push(n.value);
      if (n.children) walk(n.children);
    }
  };
  walk(nodes);
  return out.join("");
}

/**
 * 预热 remark 链（#1300）。
 *
 * `run()` 是全仓库唯一在**用例体内**动态 import 的测试工具（`await import("remark")`
 * + `remark-gfm`，拖进 micromark 整条链）。首次调用要冷加载它，这份开销原先被算进
 * **第一个用例**的 5s 预算里 —— CI 上冷加载慢，2026-11-30 那次 5090ms 顶穿了 5000ms
 * 默认超时（同一棵树 PR 绿 / main 红，rerun 又绿）。
 *
 * 把加载挪到 `beforeAll`：它走 `hookTimeout`（默认 10s），不进任何用例的 `testTimeout`。
 *
 * ⚠️ **不加 `testTimeout` 兜底**（那是抬阈值治症状）：这条链将来真的变慢，应该让
 * 预热的这一步先红，而不是让首个用例在 15s 里默默变慢。
 */
beforeAll(async () => {
  await import("remark");
  await import("remark-gfm");
});

describe("link 必须保住（issue #557）", () => {
  it("⭐ md 链接节点原样留下，url 一个字节不丢", async () => {
    const md = "[Building Blocks for the Web - shadcn-svelte](https://shadcn-svelte.com/docs)";
    const nodes = await run(md);

    expect(types(nodes)).toContain("link");
    expect(nodes[0].children?.[0].type).toBe("link");
    expect(nodes[0].children?.[0].url).toBe("https://shadcn-svelte.com/docs");
  });

  it("链接前后的正文都还在（不是只剩一个链接）", async () => {
    const md = "看这个 [文档](https://a.com/x) 很有用";
    const nodes = await run(md);
    expect(textOf(nodes)).toContain("看这个");
    expect(textOf(nodes)).toContain("很有用");
    expect(types(nodes)).toContain("link");
  });

  it("一段话里多个链接 ⇒ 全部保住", async () => {
    const md = "[一](https://a.com) 和 [二](https://b.com) 和 [三](https://c.com)";
    const nodes = await run(md);
    const links = (nodes[0].children ?? []).filter((n) => n.type === "link");
    expect(links).toHaveLength(3);
    expect(links.map((l) => l.url)).toEqual([
      "https://a.com",
      "https://b.com",
      "https://c.com",
    ]);
  });

  it("链接里套粗体 ⇒ 链接节点在，内层仍被拍平（不丢字）", async () => {
    const md = "[**粗**字](https://a.com)";
    const nodes = await run(md);
    const link = nodes[0].children?.find((n) => n.type === "link");
    expect(link).toBeDefined();
    expect(link?.url).toBe("https://a.com");
    // 内层的 strong 被拍平，但「粗」这个字不能没
    expect(textOf(nodes)).toContain("粗");
  });

  it("带 title 的链接：url 和 title 都在", async () => {
    const md = '[x](https://a.com "标题")';
    const nodes = await run(md);
    const link = nodes[0].children?.find((n) => n.type === "link");
    expect(link?.url).toBe("https://a.com");
    expect(link?.title).toBe("标题");
  });
});

describe("md 语法仍然不转（2026-11-04 的原则，不能回归）", () => {
  it("`# 标题` 仍是字面量，不出现 heading 节点", async () => {
    const nodes = await run("# 这是标题");
    expect(types(nodes)).not.toContain("heading");
    expect(textOf(nodes)).toContain("# 这是标题");
  });

  it("`**粗**` 仍是字面量，不出现 strong 节点", async () => {
    const nodes = await run("这是 **粗体** 文字");
    expect(types(nodes)).not.toContain("strong");
    expect(textOf(nodes)).toContain("**粗体**");
  });

  it("`- 列表` 仍是字面量", async () => {
    const nodes = await run("- 一\n- 二");
    expect(types(nodes)).not.toContain("list");
  });

  it("`` `行内码` `` 仍是字面量", async () => {
    const nodes = await run("用 `code` 表示");
    expect(types(nodes)).not.toContain("inlineCode");
    expect(textOf(nodes)).toContain("`code`");
  });
});

describe("边界", () => {
  it("空文档不炸", async () => {
    const nodes = await run("");
    expect(nodes).toEqual([]);
  });

  it("裸 URL（无 markdown 链接语法）原样是文本", async () => {
    // 这一条保住「用户手打一个 URL」的行为：GFM autolink 会把它变成 link，
    // 但拍平那一层不该把它搞丢 —— URL 必须在文本里。
    const nodes = await run("看 https://example.com/a 这个");
    expect(textOf(nodes)).toContain("https://example.com/a");
  });

  it("拿不到 position 时不抛异常（兜底递归而不是崩）", () => {
    const ast = {
      type: "root",
      children: [{ type: "paragraph", children: [{ type: "text", value: "无位置" }] }],
    };
    expect(() => plainTextOnlyTransform(ast, { value: "" })).not.toThrow();
  });

  it("非 root 的输入直接返回（不崩）", () => {
    expect(() => plainTextOnlyTransform(null, { value: "" })).not.toThrow();
    expect(() => plainTextOnlyTransform({ type: "paragraph" }, { value: "" })).not.toThrow();
  });
});
