/**
 * #693 骨架高度查证：骨架态高度 → 图最终高度，验证「永不长高」。
 *
 * ## 要回答的两个问题
 *
 * ① 骨架态到底有多高？（CSS 写 500，但 body 还有 max-height / padding，
 *    实际渲染出来是不是真的 500？**量出来才算**）
 * ② 图出来之后，会不会比骨架高？—— 只要有一张比骨架高，
 *    煊报的「卡片长高、滚动条被移上去」就还在。
 *
 * ## 为什么走真的 `attachMermaidFigures`
 *
 * 判据：查证环境必须跟真环境同形。自己 new 一个 mermaid 实例来量，
 * 量的是「mermaid 在默认配置下的高度」，不是「我们卡片里的高度」——
 * 我们的 `renderSvg` 还带串行队列、消毒、修图、smart-fit。
 *
 * ## 宽度为什么是 640
 *
 * 聊天气泡（~500-720）的中间值。宽度**会**影响图高：mermaid 按可用宽布局。
 */

import { attachMermaidFigures } from "$lib/markdown/mermaid-figure";

const BUBBLE_WIDTH = 640;

const SAMPLES: { name: string; src: string }[] = [
  { name: "flowchart LR 3 节点（超扁）", src: `flowchart LR\n  A[收到请求] --> B[查缓存] --> C[返回]` },
  { name: "flowchart TD 4 节点", src: `flowchart TD\n  A[开始] --> B[判断]\n  B --> C[分支一]\n  B --> D[分支二]` },
  {
    name: "flowchart TD 5 节点（常见）",
    src: `flowchart TD\n  A[用户提问] --> B[检索]\n  B --> C[拼上下文]\n  C --> D[调模型]\n  D --> E[返回]`,
  },
  {
    name: "flowchart TD 8 节点",
    src: `flowchart TD\n  A[入口] --> B[鉴权]\n  B --> C{有效?}\n  C -->|是| D[读配置]\n  C -->|否| E[拒绝]\n  D --> F[建连接]\n  F --> G[发请求]\n  G --> H[收响应]`,
  },
  {
    name: "flowchart TD 12 节点（高）",
    src: `flowchart TD\n  A[开始] --> B[步骤一]\n  B --> C[步骤二]\n  C --> D[步骤三]\n  D --> E[步骤四]\n  E --> F[步骤五]\n  F --> G[步骤六]\n  G --> H[步骤七]\n  H --> I[步骤八]\n  I --> J[步骤九]\n  J --> K[步骤十]\n  K --> L[结束]`,
  },
  {
    name: "sequenceDiagram 3 参与者 / 5 消息",
    src: `sequenceDiagram\n  participant U as 用户\n  participant A as Agent\n  participant L as LLM\n  U->>A: 提问\n  A->>L: 组装 prompt\n  L-->>A: 流式返回\n  A->>U: 渲染\n  A->>A: 存记忆`,
  },
  {
    name: "sequenceDiagram 5 参与者 / 10 消息",
    src: `sequenceDiagram\n  participant U as 用户\n  participant W as WebUI\n  participant A as Agent\n  participant T as Tool\n  participant L as LLM\n  U->>W: 输入\n  W->>A: 转发\n  A->>L: 请求\n  L-->>A: tool_call\n  A->>T: 执行\n  T-->>A: 结果\n  A->>L: 二次请求\n  L-->>A: 回答\n  A-->>W: 流式\n  W-->>U: 显示`,
  },
  {
    name: "classDiagram 4 类",
    src: `classDiagram\n  class Agent {\n    +String id\n    +run()\n  }\n  class Message {\n    +String role\n    +String text\n  }\n  class Tool {\n    +String name\n    +call()\n  }\n  class Memory {\n    +recall()\n    +save()\n  }\n  Agent --> Message\n  Agent --> Tool\n  Agent --> Memory`,
  },
  {
    name: "stateDiagram 5 态",
    src: `stateDiagram-v2\n  [*] --> Idle\n  Idle --> Thinking: 收到提问\n  Thinking --> ToolCall: 需要工具\n  ToolCall --> Thinking: 结果回来\n  Thinking --> Done: 生成完\n  Done --> [*]`,
  },
  { name: "pie 4 项", src: `pie title 时间分配\n  "写代码" : 45\n  "查问题" : 30\n  "开会" : 15\n  "其他" : 10` },
  {
    name: "gantt 5 任务",
    src: `gantt\n  title 排期\n  dateFormat YYYY-MM-DD\n  section 一期\n  设计 :a1, 2026-01-01, 5d\n  开发 :a2, after a1, 10d\n  section 二期\n  测试 :b1, after a2, 5d\n  修 bug :b2, after b1, 3d\n  发布 :b3, after b2, 1d`,
  },
  { name: "flowchart LR 长链 6 节点（极扁）", src: `flowchart LR\n  A[A] --> B[B] --> C[C] --> D[D] --> E[E] --> F[F]` },
];

type Row = {
  name: string;
  skeletonHeight: number;
  finalHeight: number;
  /** final - skeleton。**正数 = 长高（这就是要消灭的）** */
  growth: number;
  ok: boolean;
};

async function run() {
  const root = document.getElementById("app")!;
  root.innerHTML = "";
  root.style.cssText = `width:${BUBBLE_WIDTH}px;margin:0 auto;padding:20px 0`;

  const hosts: { name: string; host: HTMLElement }[] = [];
  for (const s of SAMPLES) {
    const host = document.createElement("div");
    host.className = "probe-host";
    host.style.marginBottom = "24px";
    const ph = document.createElement("div");
    ph.setAttribute("data-mermaid", "1");
    ph.setAttribute("data-src", encodeURIComponent(s.src));
    ph.textContent = s.src;
    host.append(ph);
    root.append(host);
    hosts.push({ name: s.name, host });
  }

  const labels = {
    kinds: new Proxy({}, { get: () => "图" }),
    expandHint: "点击展开",
    fullScreen: "全屏",
    close: "关闭",
    failTags: { loadFailed: "加载失败", loadTimeout: "加载超时", renderFailed: "渲染失败" },
    errorAtLine: (n: number, m: string) => `(第 ${n} 行) ${m}`,
    repairHelp: new Proxy({}, { get: () => "" }),
    repairedNote: (n: number) => `已自动修正 ${n} 处`,
  } as never;

  const handle = attachMermaidFigures(root, { mode: "expanded", labels });

  /**
   * ⭐ 骨架高度：**attach 返回后立刻量**。
   *
   * `createFigureCard` 是同步的（`renderSvg` 才是异步），所以这一刻
   * 所有卡片都还在 `data-state="loading"`。
   * 晚一拍就量不到了 —— 图可能已经渲染完、骨架已经被拆掉。
   */
  await new Promise((r) => requestAnimationFrame(r));
  const skelHeights = new Map<string, number>();
  for (const { name, host } of hosts) {
    const body = host.querySelector<HTMLElement>(".lg-figure-body");
    skelHeights.set(name, body ? Math.round(body.getBoundingClientRect().height) : -1);
  }

  // 等全部渲染完（含失败）+ 过渡收尾（FADE_MS + 40）+ updateClipped
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const cards = [...root.querySelectorAll<HTMLElement>(".lg-figure")];
    const settled =
      cards.length === SAMPLES.length &&
      cards.every((c) => {
        const body = c.querySelector<HTMLElement>(".lg-figure-body");
        const fallback = c.querySelector<HTMLElement>(".lg-figure-fallback");
        if (fallback && !fallback.hidden) return true;
        return body && !body.querySelector(".lg-figure-skeleton");
      });
    if (settled) break;
    await new Promise((r) => setTimeout(r, 100));
  }
  await new Promise((r) => setTimeout(r, 800));

  const rows: Row[] = [];
  for (const { name, host } of hosts) {
    const body = host.querySelector<HTMLElement>(".lg-figure-body");
    const fallback = host.querySelector<HTMLElement>(".lg-figure-fallback");
    const ok = !!body && !(fallback && !fallback.hidden);
    const finalHeight = body ? Math.round(body.getBoundingClientRect().height) : 0;
    const skeletonHeight = skelHeights.get(name) ?? -1;
    rows.push({ name, skeletonHeight, finalHeight, growth: finalHeight - skeletonHeight, ok });
  }

  handle.dispose();

  const okRows = rows.filter((r) => r.ok);
  const grew = okRows.filter((r) => r.growth > 0);
  const shrank = okRows.filter((r) => r.growth < 0);
  const same = okRows.filter((r) => r.growth === 0);
  const maxGrowth = okRows.reduce((m, r) => Math.max(m, r.growth), 0);
  const maxShrink = okRows.reduce((m, r) => Math.min(m, r.growth), 0);

  const result = {
    bubbleWidth: BUBBLE_WIDTH,
    count: rows.length,
    rows,
    summary: {
      skeletonHeights: [...new Set(okRows.map((r) => r.skeletonHeight))],
      grewCount: grew.length,
      shrankCount: shrank.length,
      sameCount: same.length,
      maxGrowth,
      maxShrink,
      /** ⭐ 唯一的硬判据：一张都不许长高 */
      zeroGrowth: grew.length === 0,
    },
  };

  (window as unknown as { __result: unknown }).__result = result;

  const pre = document.createElement("pre");
  pre.style.cssText = "padding:16px;background:#111;color:#ddd;font-size:12px;line-height:1.5";
  pre.textContent =
    `气泡宽 ${BUBBLE_WIDTH}px · ${okRows.length}/${rows.length} 渲染成功\n` +
    `骨架高度（去重）: ${[...new Set(okRows.map((r) => r.skeletonHeight))].join(", ")}px\n\n` +
    `长高: ${grew.length}（最大 +${maxGrowth}px）  缩回: ${shrank.length}（最大 ${maxShrink}px）  不变: ${same.length}\n` +
    `⭐ 零长高: ${grew.length === 0 ? "✅ 是" : "❌ 否"}\n\n` +
    rows
      .map(
        (r) =>
          `${r.ok ? "✓" : "✗"} ${r.name.padEnd(34)} 骨架 ${String(r.skeletonHeight).padStart(4)}  最终 ${String(r.finalHeight).padStart(4)}  ` +
          `Δ ${String(r.growth).padStart(5)}`,
      )
      .join("\n");
  document.body.append(pre);
  console.log(JSON.stringify(result, null, 2));
}

run().catch((e) => {
  (window as unknown as { __result: unknown }).__result = { error: String(e) };
  document.body.textContent = "探针出错: " + String(e);
});
