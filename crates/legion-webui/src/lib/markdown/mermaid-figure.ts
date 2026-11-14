/**
 * ⭐ **回复里的图解**（```` ```mermaid ```` 围栏 ⇒ 一张可展开的图卡片）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么是 mermaid，不是自创 ```` ```svg ````
 * ══════════════════════════════════════════════════════════════
 * 煊说：「给一个更强的表述方式，比画字符画做图解方便。」
 *
 * 试过手写 SVG 那条路，被数据打回来了（trazo 作者的 Codex 实测，8 任务 × 3 轮）：
 *
 * | 方案 | 布局缺陷率 | Token |
 * |---|---|---|
 * | agent 手写 SVG | **20/24 = 83%** | 最贵（3200 vs 900） |
 * | mermaid | 7/24 = 29% | 基准 |
 *
 * 结论：**这是训练分布问题，不是能力问题** —— 模型在 GitHub README 里见过
 * 海量 mermaid 样本，几乎没见过「人写的正确 SVG」。改提示词补不上。
 *
 * 而且 mermaid 让 agent **只写结构、不写坐标**（「layout is the product」），
 * 一个 5 行的柱状图就够，token 还省 3-4 倍。
 *
 * ══════════════════════════════════════════════════════════════
 * 三层安全（缺一层就是洞，实测过）
 * ══════════════════════════════════════════════════════════════
 * ① `securityLevel: "strict"` —— mermaid 自己清洗
 *    ⚠️ **不全**：实测 `<img src="x">` 元素原样留着（只剥掉了 `onerror`）
 * ② `sandbox=""` —— **完全空沙箱**（连 `allow-scripts` 都不给）
 *    ⭐ 纯 SVG 不需要 JS ⇒ 可以比「允许脚本」严一档，还更便宜
 *    实测：空沙箱下 SVG 正常渲染、`<script>` 被拦、父页面读不到内部 DOM
 *    ⚠️ **但它不挡外部资源加载** —— 实测无 CSP 时
 *       `<image href="http://evil/x">` 的请求**真发出去**了
 * ③ CSP `default-src 'none'` —— 堵住 ② 漏的那个口子
 *
 * ══════════════════════════════════════════════════════════════
 * 交互设计（煊 2026-11-14 定）
 * ══════════════════════════════════════════════════════════════
 * | | 模式 1 `expanded`（默认） | 模式 2 `collapsed` |
 * |---|---|---|
 * | 初始 | 直接展开 300px | 只剩 header 一行 |
 * | 点 header | — | 原地展开成 300px |
 * | 点 ↗ | 弹 dialog 看大图 | 同左 |
 *
 * ⚠️ **全局偏好只决定初始状态**，单条展开/收起是**那条消息的临时状态**，
 *    不会倒改偏好。否则用户点开一张图，后面所有图都变展开了 —— 莫名其妙。
 */

import { MERMAID_MARK } from "./render-bubble";

/**
 * 卡片展开后的高度。
 *
 * 240px 是初版，实测 xychart 的文字会缩到约 7px（默认输出 700×500，
 * 塞进 240px 高就剩 34%）—— 得点全屏才看得舒服。煊拍板加到 300px。
 */
const FIGURE_HEIGHT = 300;

/** CSP —— 见文件头「三层安全」③ */
const CSP = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;";

/**
 * mermaid 单次渲染的最长等待（毫秒）。
 *
 * ⚠️ 为什么要超时：mermaid 解析是**同步 CPU 活**（大数据集可能卡住），
 * 而 `render()` 返回的 Promise 不会自己超时。没有这道闸，一条画错的图
 * 能把整条消息的增强无限期挂住。
 */
const RENDER_TIMEOUT_MS = 8000;

/**
 * mermaid **代码块**加载的最长等待。
 *
 * ## ⚠️⚠️ 这个常量是补一个真实事故的（2026-11-14，煊真机报告）
 *
 * 煊在 Tauri 里看到：**图卡片出来了、标题和「↗ 全屏」都在，但 body 是空白，
 * 而且没有降级成源码**。
 *
 * 排查过程（值得记下来，因为环境层面全都被排除了）：
 *
 * | 测的 | 结果 |
 * |---|---|
 * | Chromium + 6 种 iframe/sandbox/CSP 组合 | ✅ 全过 |
 * | **WKWebView** + 同样 6 种组合 | ✅ 全过 |
 * | WKWebView + 生产构建（http） | ✅ 图正常 |
 * | WKWebView + **`tauri://` 自定义协议** + 生产构建 | ✅ 图正常 |
 *
 * ⇒ 环境没问题。**唯一的解释是卡在 `await loadMermaid()` 上** ——
 * `import("mermaid")` 是**动态 import 一个大 chunk（684KB）**，
 * 在自定义协议下完全可能**挂起**（既不 resolve 也不 reject）。
 *
 * 而原来的代码：
 *
 * ```ts
 * const mermaid = await loadMermaid();   // ← 没有超时保护！
 * if (!mermaid) return null;             // ← 只有 reject 才会走到这
 * ```
 *
 * 挂起 ⇒ `renderSvg` 永远 pending ⇒ **既不显示图、也不走降级** ⇒
 * 卡片永久空白。**而且 `↗ 全屏` 按钮还亮着**（它只依赖 `mode === "expanded"`，
 * 不依赖渲染成功）—— 这个细节把我一开始的排查带偏过。
 *
 * ⭐ 教训：**任何 `await` 一个可能挂起的异步操作，都要有超时**。
 *    超时之后至少能**降级成看得见的源码 + 一句原因**，比永久空白好一万倍。
 */
const LOAD_TIMEOUT_MS = 10000;

/** 图解展示模式（用户偏好，见 `appearance/figure-prefs.svelte.ts`） */
export type FigureMode = "expanded" | "collapsed";

/**
 * mermaid 图类型的中文名。
 *
 * ⚠️ **由调用方（Svelte 组件）从 i18n 传进来** —— 本模块是纯 `.ts`，
 * 直接调 `t()` 会绕开「文案必须走消息表」这条纪律（`check:i18n` 闸门抓的就是这个）。
 */
export type FigureKinds = {
  chart: string;
  flow: string;
  sequence: string;
  classDiagram: string;
  state: string;
  er: string;
  gantt: string;
  pie: string;
  mindmap: string;
  timeline: string;
  journey: string;
  git: string;
  quadrant: string;
  /** 认不出类型时的兜底 */
  generic: string;
};

/** 卡片上所有要显示的文案 */
export type MermaidFigureLabels = {
  kinds: FigureKinds;
  /** collapse 模式下 header 右侧的提示（「点击展开」） */
  expandHint: string;
  /** 全屏按钮 */
  fullScreen: string;
  /** 大图 dialog 的关闭按钮 aria-label */
  close: string;
  /**
   * 失败原因 → 显示在源码上方的那行。
   *
   * ⚠️ **分三类是刻意的**：真机出问题时用户只能截图，
   * 笼统的「渲染失败」定位不了任何东西（见 `LOAD_TIMEOUT_MS` 的事故记录）。
   */
  failTags: Record<MermaidFailReason, string>;
};

/**
 * 这个环境能不能渲染图解。
 *
 * ⚠️ 单测环境（vitest / node）**没有 DOM** —— 本模块所有 DOM 操作都要先过这道闸，
 * 否则 `document is not defined` 会让整条渲染链崩掉。
 * 判据：**能力探测，不是环境判断**（`typeof document` 比读 NODE_ENV 稳）。
 */
function hasDom(): boolean {
  return typeof document !== "undefined" && typeof window !== "undefined";
}

/* ══════════════════════════════════════════════════════════════
   mermaid 懒加载 + 串行渲染
   ══════════════════════════════════════════════════════════════ */

type MermaidApi = {
  initialize(cfg: Record<string, unknown>): void;
  render(id: string, src: string): Promise<{ svg: string }>;
};

/**
 * 加载结果。
 *
 * ⚠️ **为什么要区分失败原因**：真机事故里最痛的是「空白且不知道为什么」。
 * 把原因显示在卡片上（而不是只 `console.warn`），用户截个图我就能定位。
 */
type LoadOutcome = { api: MermaidApi } | { fail: MermaidFailReason };

/** 图解失败的三类原因（会显示在降级卡片的 tag 上） */
export type MermaidFailReason = "loadFailed" | "loadTimeout" | "renderFailed";

let mermaidPromise: Promise<LoadOutcome> | null = null;

/**
 * 动态 import mermaid（**首屏零成本**）。
 *
 * ⚠️ 必须动态：`npm i mermaid` 是 123MB / 1405 个文件，就算构建时 tree-shake，
 * 静态 import 也会把它拉进主 chunk。动态 import 让 vite 切成独立 chunk，
 * 不画图的会话**永远不会加载它**。
 *
 * ⚠️ 失败返回 `null` 而不是抛 —— 图渲染不了不该让整条消息挂掉（降级成源码）。
 */
function loadMermaid(): Promise<LoadOutcome> {
  if (!mermaidPromise) {
    mermaidPromise = Promise.race([
      import("mermaid").then(
        (m): LoadOutcome => ({ api: (m.default ?? m) as unknown as MermaidApi }),
      ),
      /**
       * ⚠️ **超时兜底** —— 见 `LOAD_TIMEOUT_MS` 的注释（真机事故）。
       * 注意 `Promise.race` 不会取消那个 import，只是不再等它 ——
       * 对这里够用（大不了那次 chunk 加载白费，但界面不会永远空白）。
       */
      new Promise<LoadOutcome>((resolve) =>
        setTimeout(() => resolve({ fail: "loadTimeout" }), LOAD_TIMEOUT_MS),
      ),
    ]).catch((e): LoadOutcome => {
      console.error("[mermaid] 加载失败", e);
      return { fail: "loadFailed" };
    });
  }
  return mermaidPromise;
}

/**
 * ⚠️⚠️ **渲染必须串行**（这是踩出来的坑，不是保守）。
 *
 * `mermaid.initialize()` 是**全局状态**。浅色和深色两边的图并发渲染时，
 * 后一次 `initialize` 会覆盖前一次的 `themeVariables` ——
 * 现象：**浅色主题的图画成了深色底**，而且每张图颜色随机漂。
 *
 * 实测（2026-11-14 预览）：用 `Promise.all` 渲染 4 张图，浅色那两张
 * 全部拿到 `background: #171717`（深色值）。
 *
 * ⇒ 用一个 Promise 链把所有渲染串起来。代价是 N 张图排队（每张 100-180ms），
 *    换来的是**颜色确定**。这个交换值得。
 */
let renderQueue: Promise<unknown> = Promise.resolve();

function serialize<T>(fn: () => Promise<T>): Promise<T> {
  const next = renderQueue.then(fn, fn);
  // 不让一次失败卡死整条队列
  renderQueue = next.catch(() => undefined);
  return next;
}

/* ══════════════════════════════════════════════════════════════
   颜色：legion 是 oklch 世界，mermaid 是 rgb 世界
   ══════════════════════════════════════════════════════════════ */

/**
 * 把任意 CSS 颜色转成 `#rrggbb`。
 *
 * ## ⚠️⚠️ 为什么必须有这一步（两个独立的坑叠在一起）
 *
 * **坑 1：mermaid 不认 oklch。**
 * legion 全套 token 都是 `oklch(…)`，直接传给 `themeVariables` 会抛：
 * `Uncaught Error: Unsupported color format: "oklch(1 0 0)"`
 * —— 整个渲染失败，图变空白。
 *
 * **坑 2：mermaid 不认带空格的 `rgba()`。**
 * 它按逗号 split 解析颜色，`rgba(245, 165, 36, 0.75)` 里逗号后有空格
 * ⇒ split 出来是 `rgba(245` ⇒ 写进 SVG 的 `fill` 变成非法值 ⇒ **柱子全黑**。
 * 所以输出必须是 `#rrggbb`（无逗号、无空格）。
 *
 * ## 为什么用 canvas 而不是 getComputedStyle
 *
 * 实测：`getComputedStyle(el).color` 对 oklch 值**原样返回** `oklch(1 0 0)`，
 * 转不了。而 canvas 的 `fillStyle` 会做真实解析，`getImageData` 拿到的
 * 就是 sRGB 分量 —— 这是浏览器里唯一不依赖第三方库的可靠转换。
 *
 * ⚠️ 无效颜色的陷阱：`fillStyle` 赋值无效时**保持上一次的值**，不报错。
 * 所以先显式设成 `#000` 打底，再设目标值 —— 这样「解析失败」至少是确定的黑，
 * 而不是上一张图的颜色（那会产出「莫名沿用别处颜色」的幽灵 bug）。
 */
function toHex(color: string): string {
  if (!hasDom()) return "#000000";
  const cv = document.createElement("canvas");
  cv.width = cv.height = 1;
  const ctx = cv.getContext("2d");
  if (!ctx) return "#000000";
  ctx.fillStyle = "#000000";
  ctx.fillStyle = color;
  ctx.fillRect(0, 0, 1, 1);
  const d = ctx.getImageData(0, 0, 1, 1).data;
  const hex = (n: number) => n.toString(16).padStart(2, "0");
  return `#${hex(d[0])}${hex(d[1])}${hex(d[2])}`;
}

/**
 * 从宿主元素读一个 CSS 变量并转成 hex。
 *
 * ## ⚠️⚠️ 为什么不能直接 `getPropertyValue`（踩过大坑）
 *
 * `getComputedStyle(el).getPropertyValue('--card')` 返回的是
 * **未求值的原始文本**：
 * ```text
 * "light-dark(oklch(1 0 0), oklch(0.205 0 0))"
 * ```
 * 因为 CSS 自定义属性是**纯文本替换** —— 浏览器**不会**在 var 里求值
 * `light-dark()` / `calc()` / 任何函数。它只在被**真实属性**引用时才展开。
 *
 * 后果（实测）：满屏的图都是**黑底黑字** —— 因为 canvas 不认识那串文本，
 * `fillStyle` 保持上一次的值（我打的底是 `#000000`）。
 *
 * ⇒ **造一个探针元素，把 var 赋给 `color` 这种真实属性**，浏览器才会真解析它。
 * 拿到的 `getComputedStyle(probe).color` 就是解完 `light-dark()` 的 `rgb(…)`。
 *
 * ⚠️ 探针必须挂在**传入的那个元素下**（不能是 `document.body`）——
 * 主题 token 可能定义在某个作用域上（`.`dark` / 侧栏 / 工作台），
 * 挂在别处会拿到外层主题的值。
 */
function readVar(el: Element, name: string, fallback: string): string {
  if (!hasDom()) return fallback;
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  // 不参与布局、不可见、不拦截交互 —— 只是为了把 var 送进 style 解析器
  probe.style.cssText += ";position:absolute;opacity:0;pointer-events:none;width:0;height:0";
  el.appendChild(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  if (!resolved) return fallback;
  const hex = toHex(resolved);
  /**
   * ⚠️ `toHex` 解不了时回退到黑色 —— 但“黑色”对一个**浅色主题**来说是
   * 非常坏的结果（满屏黑底）。所以这里多一道：解不出来就用调用方给的兜底值。
   */
  return hex === "#000000" && resolved !== "rgb(0, 0, 0)" ? fallback : hex;
}

/** hex → [r,g,b] */
function hexToRgb(hex: string): [number, number, number] {
  return [
    parseInt(hex.slice(1, 3), 16),
    parseInt(hex.slice(3, 5), 16),
    parseInt(hex.slice(5, 7), 16),
  ];
}

/** [r,g,b] → hex */
function rgbToHex(rgb: [number, number, number]): string {
  const h = (n: number) =>
    Math.max(0, Math.min(255, Math.round(n)))
      .toString(16)
      .padStart(2, "0");
  return `#${h(rgb[0])}${h(rgb[1])}${h(rgb[2])}`;
}

/**
 * 两色混合：`t=0` 取 `a`，`t=1` 取 `b`。
 *
 * ⭐ **为什么要这个函数** —— 我们需要「品牌色的低透明度版」当节点填充。
 * 直接给 mermaid 传 `rgba(…)` 会让柱子变黑（见 `toHex()` 的坑 2），
 * 而让 CSS 自己算透明度拿不到不透明值。
 * ⇒ 在 JS 里把「半透明叠加到背景上」等价换算成**不透明的 hex**：
 *    `mix(bg, brand, 0.16)` ≡ 把 16% 不透明的 brand 叠在 bg 上。
 */
function mix(a: string, b: string, t: number): string {
  const A = hexToRgb(a);
  const B = hexToRgb(b);
  return rgbToHex([
    A[0] + (B[0] - A[0]) * t,
    A[1] + (B[1] - A[1]) * t,
    A[2] + (B[2] - A[2]) * t,
  ]);
}

/**
 * 把一个颜色朝白色提亮 `t`。
 *
 * ## ⭐ 为什么浅色模式下要提亮（实测，不是拍脑袋）
 *
 * `--accent` 在浅色下是 `#9c6400`（深棕，为了**文字对比度**压深的）。
 * 那是「当文字用」的最优解 —— 但拿来当**柱子的填充色**就显闷：
 * 深棕色的柱子在白底上像一坨阴影，而深色模式下的 `#f5a524` 亮橙则很精神。
 * 两边的**视觉重量差太远**，同一张图在两种主题下不像同一个东西。
 *
 * ⇒ 浅色时把品牌色朝白色提亮 22%（实测手感最好）。
 * 深色模式不用处理 —— 亮橙本身就是对的。
 */
function lighten(hex: string, t: number): string {
  return mix(hex, "#ffffff", t);
}

/**
 * 深色还是浅色？
 *
 * ⚠️ 判据用**背景色的亮度**，不读 `prefers-color-scheme` 也不读那个
 * `data-theme` 属性 —— 因为 legion 的主题是 `light-dark()` + 手动切换，
 * 系统偏好和实际渲染色可能是两回事。**按实际渲染出来的颜色判**最准。
 */
function isDarkHost(el: Element): boolean {
  if (!hasDom()) return false;
  const bg = getComputedStyle(el).backgroundColor;
  const hex = toHex(bg);
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  // 感知亮度（ITU-R BT.601）—— 比简单平均更接近人眼感受
  return (r * 0.299 + g * 0.587 + b * 0.114) / 255 < 0.5;
}

/**
 * mermaid 的主题变量。
 *
 * ⚠️ **全部是 `#rrggbb`** —— 见 `toHex()` 的注释（rgba 带空格会让柱子变黑）。
 */
function themeVarsFor(host: Element): Record<string, unknown> {
  const dark = isDarkHost(host);
  const bg = readVar(host, "--card", dark ? "#171717" : "#ffffff");
  const fg = readVar(host, "--text-1", dark ? "#e6e6ec" : "#16161c");
  const muted = readVar(host, "--text-3", dark ? "#8f8f99" : "#6b6b75");
  /**
   * 品牌橙 —— **从 token 读，不硬编码**。
   * `--accent` 是 `light-dark(#9c6400, #f5a524)`：浅色深、深色亮。
   */
  const accent = readVar(host, "--accent", dark ? "#f5a524" : "#9c6400");
  /**
   * ⚠️ 当**填色**用时浅色要提亮（理由见 `lighten()`）。
   * 深色模式保持原样 —— 亮橙本来就是对的。
   */
  const brand = dark ? accent : lighten(accent, 0.22);
  /** 节点填充 = 品牌色叠在背景上（等效不透明 hex，不能传 rgba） */
  const brandSoft = mix(bg, brand, 0.16);
  const brandFaint = mix(bg, brand, 0.06);

  return {
    background: bg,
    primaryColor: brandSoft,
    primaryTextColor: fg,
    primaryBorderColor: brand,
    lineColor: brand,
    textColor: fg,
    mainBkg: brandSoft,
    nodeBorder: brand,
    clusterBkg: brandFaint,
    titleColor: fg,
    edgeLabelBackground: bg,
    // xychart 系列（数据图表）
    xyChart: {
      backgroundColor: bg,
      titleColor: fg,
      xAxisLabelColor: muted,
      yAxisLabelColor: muted,
      plotColorPalette: brand,
    },
  };
}

/* ══════════════════════════════════════════════════════════════
   渲染：源码 → SVG → iframe srcdoc
   ══════════════════════════════════════════════════════════════ */

/**
 * 把 SVG 包成 iframe 的 `srcdoc`。
 *
 * ⭐ **不用把整套主题变量注进 iframe** —— 只给背景/前景两个值，
 * SVG 里的 `currentColor` 自动跟随。比自己原先想的「注入全套变量」轻一个量级。
 *
 * `overflow:hidden` + flex 居中 = 图完整缩放进容器、不产生内部滚动条
 * （跟煊定的 B+C 一致：气泡里**不滚**，细看进 dialog）。
 */
function srcdocFor(svg: string, host: Element): string {
  const bg = readVar(host, "--card", "#ffffff");
  const fg = readVar(host, "--text-1", "#16161c");
  /**
   * ⚠️ `box-sizing: border-box` 是**必须的**（实测踩过）。
   *
   * 不加的话：html/body 的 `height:100%` + `padding:6px` 会让 body 的
   * **实际高度 = 视口 + 12px**（content-box 的经典行为）
   * ⇒ svg 的 `max-height:100%` 量的是「视口高」而不是「视口 − 内边距」
   * ⇒ SVG 底部超出 12px ⇒ **x 轴标签（中文那行）被裁掉**。
   *
   * 现象很容易误判成「mermaid 没生成 x 轴标签」—— 实际是生成了、看不见。
   *
   * ⚠️ 另外：这段 CSS 注释**不能留在模板字符串里** ——
   *    里面有反引号会把模板字符串提前截断（我第一次就这么写的，白屏）。
   */
  return `<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${CSP}">
<style>
  html,body{margin:0;padding:6px;height:100%;box-sizing:border-box;
    overflow:hidden;background:${bg};color:${fg};
    font-family:-apple-system,"PingFang SC",system-ui,sans-serif}
  body{display:flex;align-items:center;justify-content:center}
  svg{max-width:100%;max-height:100%;width:auto;height:auto;display:block}
</style>${svg}`;
}

/** 一个递增 id —— mermaid.render 要求全局唯一，重复会抛错 */
let renderSeq = 0;

/**
 * 渲染一段 mermaid 源码成 SVG。
 *
 * @returns SVG 串；失败返回 `null`（调用方降级成源码展示）
 */
type RenderOutcome = { svg: string } | { fail: MermaidFailReason };

async function renderSvg(src: string, host: Element): Promise<RenderOutcome> {
  const loaded = await loadMermaid();
  if ("fail" in loaded) return loaded;
  const mermaid = loaded.api;

  return serialize(async (): Promise<RenderOutcome> => {
    try {
      /**
       * ⚠️ 每次渲染前都 `initialize` —— 因为深浅色是**每条消息各自**的宿主决定的，
       * 而 initialize 是全局的。串行队列保证这里不会被别的渲染插队。
       */
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: "strict",
        theme: "base",
        fontFamily: '-apple-system,"PingFang SC",system-ui,sans-serif',
        themeVariables: themeVarsFor(host),
      });

      const id = `legion-mermaid-${++renderSeq}`;
      /**
       * ⚠️ 超时闸：`render()` 内部是同步解析 + 异步排版，
       * 一条画错的图可能很久不返回。超时后降级成源码，**不让消息无限期挂着**。
       */
      const result = await Promise.race([
        mermaid.render(id, src),
        new Promise<null>((resolve) => setTimeout(() => resolve(null), RENDER_TIMEOUT_MS)),
      ]);
      if (!result) {
        console.warn(`[mermaid] 渲染超时（${RENDER_TIMEOUT_MS}ms）`);
        return { fail: "renderFailed" };
      }
      return { svg: result.svg };
    } catch (e) {
      // 语法错 / 不支持的图类型都走这里 —— 正常降级，不是异常
      console.warn("[mermaid] 渲染失败", e);
      return { fail: "renderFailed" };
    }
  });
}

/* ══════════════════════════════════════════════════════════════
   图类型 → 中文标签
   ══════════════════════════════════════════════════════════════ */

/**
 * 从 mermaid 源码推断一个给人看的标签。
 *
 * ## 为什么不用自创的 `title=` 围栏属性
 *
 * 那要发明语法，而且模型不知道有这个属性就永远不会写。
 * **从源码第一行推断**零学习成本 —— 源码是标准 mermaid，模型本来就会写。
 *
 * 优先级：
 * 1. 源码里的 `title "xxx"`（xychart / gantt / pie 等自带）
 * 2. 图类型的中文名（流程图 / 时序图 / …）
 * 3. 兜底「图解」
 */
export function figureLabel(src: string, kinds: FigureKinds): string {
  // ① 提取 `title "..."` —— 注意要吃掉引号
  const m = /^\s*title\s+"?([^"\n]+)"?\s*$/m.exec(src);
  if (m?.[1]) return m[1].trim();

  // ② 按第一行判类型
  const first = (src.trim().split("\n")[0] ?? "").trim().toLowerCase();
  const map: [RegExp, keyof FigureKinds][] = [
    [/^xychart/, "chart"],
    [/^flowchart|^graph/, "flow"],
    [/^sequencediagram/, "sequence"],
    [/^classdiagram/, "classDiagram"],
    [/^statediagram/, "state"],
    [/^erdiagram/, "er"],
    [/^gantt/, "gantt"],
    [/^pie/, "pie"],
    [/^mindmap/, "mindmap"],
    [/^timeline/, "timeline"],
    [/^journey/, "journey"],
    [/^gitgraph/, "git"],
    [/^quadrantchart/, "quadrant"],
  ];
  for (const [re, key] of map) if (re.test(first)) return kinds[key];
  return kinds.generic;
}

/* ══════════════════════════════════════════════════════════════
   卡片 DOM
   ══════════════════════════════════════════════════════════════ */

/**
 * 一张图卡片的全部状态。
 *
 * ⚠️ `svg` 缓存住，点全屏时**不用二次调用 mermaid.render**（省一次 100ms+，
 * 而且避免第二次渲染出来的图跟气泡里那张不完全一致）。
 */
type FigureState = {
  src: string;
  svg: string | null;
  expanded: boolean;
  failed: boolean;
};

/** 全页面唯一的大图 dialog（单例，跟 `card-preview.ts` 同一个判据） */
let dialogEl: HTMLElement | null = null;
let dialogFrame: HTMLIFrameElement | null = null;
let dialogTitleEl: HTMLElement | null = null;
let dialogCloseEl: HTMLButtonElement | null = null;

/**
 * 懒创建大图 dialog。
 *
 * ⚠️ 不用 shadcn 的 `Dialog` 组件：那是 Svelte 组件，而这里是**命令式 DOM 构造**
 * （占位元素换成卡片的那一刻，Svelte 已经不知道这棵树了）。
 * 硬要混用就得把整条增强链改成声明式 —— 那是另一个量级的重构，不值得。
 *
 * 行为对齐 `card-preview.ts` 的既有做法：单例 + Esc 关闭 + 点遮罩关闭。
 */
function ensureDialog(): {
  root: HTMLElement;
  frame: HTMLIFrameElement;
  title: HTMLElement;
  /** ⚠️ setter：每次打开时更新（换语言后不该还留着旧语言的 aria-label） */
  closeLabel: string;
} {
  if (dialogEl && dialogFrame && dialogTitleEl && dialogCloseEl) {
    return {
      root: dialogEl,
      frame: dialogFrame,
      title: dialogTitleEl,
      get closeLabel() {
        return dialogCloseEl!.getAttribute("aria-label") ?? "";
      },
      set closeLabel(v: string) {
        dialogCloseEl!.setAttribute("aria-label", v);
      },
    };
  }

  const root = document.createElement("div");
  root.className = "lg-figure-dialog";
  root.setAttribute("role", "dialog");
  root.setAttribute("aria-modal", "true");
  root.hidden = true;

  const panel = document.createElement("div");
  panel.className = "lg-figure-dialog-panel";

  const head = document.createElement("div");
  head.className = "lg-figure-dialog-head";

  const title = document.createElement("span");
  title.className = "lg-figure-dialog-title";

  const close = document.createElement("button");
  close.type = "button";
  close.className = "lg-figure-dialog-close";
  /**
   * ⚠️ `aria-label` **不在这里写死** —— dialog 是**懒创建**的，创建那一刻
   * 还不知道当前语言（而且换语言时也不该留着旧文案）。
   * ⇒ 每次打开时由 `closeLabel` setter 填（见 `ensureDialog` 的返回类型）。
   * 不填之前 dialog 是 `hidden` 的，键盘也到不了，不存在「无标签可聚焦」的窗口。
   */
  close.textContent = "✕";

  const frame = document.createElement("iframe");
  /**
   * ⚠️⚠️ `sandbox=""` —— **完全空**，连 `allow-scripts` 都不给。
   * 实测：空沙箱下纯 SVG 正常渲染，`<script>` 被拦，父页面读不到内部 DOM。
   * 图不需要 JS，所以这里不需要任何能力。
   */
  frame.setAttribute("sandbox", "");
  frame.className = "lg-figure-dialog-frame";
  frame.title = "";

  head.append(title, close);
  panel.append(head, frame);
  root.append(panel);
  document.body.append(root);

  const closeDialog = () => {
    root.hidden = true;
    // 清掉 srcdoc —— 否则 dialog 关着也占着一个文档上下文
    frame.srcdoc = "";
  };
  close.addEventListener("click", closeDialog);
  root.addEventListener("click", (e) => {
    if (e.target === root) closeDialog();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !root.hidden) closeDialog();
  });

  dialogEl = root;
  dialogFrame = frame;
  dialogTitleEl = title;
  dialogCloseEl = close;
  return {
    root,
    frame,
    title,
    get closeLabel() {
      return close.getAttribute("aria-label") ?? "";
    },
    set closeLabel(v: string) {
      close.setAttribute("aria-label", v);
    },
  };
}

/**
 * 建一张图卡片。
 *
 * 视觉语言对齐气泡里已有的附件卡片（`createAttachmentCard`）：
 * 角标 + 名字 + 元信息 + 右侧操作。判据：**同一个气泡里不该有两种卡片方言**。
 */
function createFigureCard(
  source: HTMLElement,
  src: string,
  mode: FigureMode,
  labels: MermaidFigureLabels,
  onRendered: () => void,
): HTMLElement {
  const state: FigureState = {
    src,
    svg: null,
    expanded: mode === "expanded",
    failed: false,
  };

  const fig = document.createElement("div");
  fig.className = "lg-figure";
  fig.setAttribute("data-figure", "");

  /* ── header ── */
  const head = document.createElement("div");
  head.className = "lg-figure-head";

  // ⚠️ header 可点 **只在 collapse 模式**下 —— expanded 模式下点 header 没有任何动作，
  //    给它 cursor:pointer 是骗人（用户会以为能点）。
  if (mode === "collapsed") {
    head.classList.add("lg-figure-head-toggle");
    head.setAttribute("role", "button");
    head.setAttribute("tabindex", "0");
    head.setAttribute("aria-expanded", String(state.expanded));
  }

  const caret = document.createElement("span");
  caret.className = "lg-figure-caret";
  caret.textContent = state.expanded ? "▾" : "▸";

  const icon = document.createElement("span");
  icon.className = "lg-figure-icon";
  icon.textContent = "📊";

  const label = document.createElement("span");
  label.className = "lg-figure-label";
  label.textContent = figureLabel(src, labels.kinds);

  const kind = document.createElement("span");
  kind.className = "lg-figure-kind";
  kind.textContent = mode === "collapsed" && !state.expanded ? labels.expandHint : "";

  const grow = document.createElement("span");
  grow.className = "lg-figure-grow";

  const fullBtn = document.createElement("button");
  fullBtn.type = "button";
  fullBtn.className = "lg-figure-full";
  fullBtn.textContent = `↗ ${labels.fullScreen}`;
  fullBtn.hidden = !state.expanded;

  head.append(caret, icon, label, kind, grow, fullBtn);

  /* ── body ── */
  const body = document.createElement("div");
  body.className = "lg-figure-body";
  body.style.height = `${FIGURE_HEIGHT}px`;
  body.hidden = !state.expanded;

  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "");
  frame.className = "lg-figure-frame";
  frame.title = figureLabel(src, labels.kinds);
  body.append(frame);

  /* ── 降级区（渲染失败时才填） ── */
  const fallback = document.createElement("div");
  fallback.className = "lg-figure-fallback";
  fallback.hidden = true;

  fig.append(head, body, fallback);

  /* ── 渲染 ── */
  const render = async () => {
    if (state.svg || state.failed) return;
    const out = await renderSvg(state.src, fig);
    if ("fail" in out) {
      /**
       * ⚠️ 降级必须是**看得见的难看**，不能静默。
       * 静默的话：agent 画了图、用户看到一片空白、双方都不知道发生了什么，
       * agent 从此不再尝试 —— 这正是 issue #208 要避免的那个坑。
       *
       * ## ⚠️⚠️ 而且**必须说出原因**（2026-11-14 真机事故换来的）
       *
       * 原来这里只显示一句笼统的「图渲染失败」。真机出问题时，
       * 用户只能截一张**空白卡片**给我，我完全不知道卡在哪一步 ——
       * 最后靠我在 WKWebView 里搭一整套模拟环境才定位到
       * 「动态 import 挂起」。
       *
       * ⇒ 现在把三类原因分开显示（加载失败 / 加载超时 / 渲染失败）。
       *    代价是两句 i18n 文案，收益是**用户截一张图就能定位**。
       */
      state.failed = true;
      body.hidden = true;
      fallback.hidden = false;
      fallback.textContent = state.src;
      const tag = document.createElement("span");
      tag.className = "lg-figure-fallback-tag";
      tag.textContent = labels.failTags[out.fail];
      fallback.prepend(tag);
      fullBtn.hidden = true;
      return;
    }
    state.svg = out.svg;
    frame.srcdoc = srcdocFor(out.svg, fig);
    onRendered();
  };

  /* ── 展开/收起 ── */
  const setExpanded = (next: boolean) => {
    state.expanded = next;
    body.hidden = !next;
    caret.textContent = next ? "▾" : "▸";
    kind.textContent = next ? "" : labels.expandHint;
    fullBtn.hidden = !next;
    head.setAttribute("aria-expanded", String(next));
    /**
     * ⭐ **懒渲染**：折叠状态下根本不调 `mermaid.render()`。
     * 实测意义：一个图 100-180ms，一屏 10 张折叠图能省 1-2 秒。
     */
    if (next) void render();
  };

  if (mode === "collapsed") {
    const toggle = () => setExpanded(!state.expanded);
    head.addEventListener("click", (e) => {
      // 点「全屏」不该顺带折叠 —— 那是两个不同强度的动作
      if ((e.target as HTMLElement).closest(".lg-figure-full")) return;
      toggle();
    });
    head.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        toggle();
      }
    });
  }

  /* ── 全屏 ── */
  fullBtn.addEventListener("click", () => {
    if (!state.svg) return;
    const dlg = ensureDialog();
    dlg.title.textContent = figureLabel(state.src, labels.kinds);
    dlg.closeLabel = labels.close;
    dlg.frame.srcdoc = srcdocFor(state.svg, fig);
    dlg.root.hidden = false;
  });

  // 初始状态：expanded 立即渲染；collapsed 等到点开
  if (state.expanded) void render();

  // 占位换成卡片
  source.replaceWith(fig);
  return fig;
}

/* ══════════════════════════════════════════════════════════════
   对外入口
   ══════════════════════════════════════════════════════════════ */

export type MermaidFigureOpts = {
  /** 初始展示模式（来自用户偏好）。⚠️ 只决定**初始**状态，不锁死。 */
  mode: FigureMode;
  /** 文案（从 i18n 来，见 `MermaidFigureLabels`） */
  labels: MermaidFigureLabels;
};

export type MermaidFigureHandle = {
  /** 重扫一遍（`{@html}` 更新后调） */
  sweep: () => void;
  /** 摘掉挂过的监听 / 清掉 DOM */
  dispose: () => void;
};

/**
 * 扫一遍容器，把 `[data-mermaid]` 占位换成图卡片。
 *
 * ⚠️ **必须能重复调用**（`{@html}` 每次更新都会换掉子树）——
 * 判据：处理完就把占位换成了 `.lg-figure`，所以重扫是幂等的
 * （找不到 `[data-mermaid]` 就什么都不做）。
 */
export function attachMermaidFigures(
  node: HTMLElement,
  opts: MermaidFigureOpts,
): MermaidFigureHandle {
  if (!hasDom()) {
    return { sweep: () => {}, dispose: () => {} };
  }

  const sweep = () => {
    const placeholders = node.querySelectorAll<HTMLElement>(`[${MERMAID_MARK}]`);
    for (const ph of placeholders) {
      const raw = ph.getAttribute("data-src") ?? "";
      let src = "";
      try {
        src = decodeURIComponent(raw);
      } catch {
        // 编码坏了 ⇒ 当空源码处理，下面会走降级
        src = raw;
      }
      if (!src.trim()) {
        ph.remove();
        continue;
      }
      createFigureCard(ph, src, opts.mode, opts.labels, () => {});
    }
  };

  sweep();

  return {
    sweep,
    dispose: () => {
      // 单例 dialog 是全局的，**不在这里拆** ——
      // 它会跨消息复用，拆掉会让别的消息的↗失效。
    },
  };
}
