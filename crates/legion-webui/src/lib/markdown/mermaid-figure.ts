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
 * 两层安全（2026-11-14 从「三层」降下来的，见 `inlineSvg` 的事故记录）
 * ══════════════════════════════════════════════════════════════
 * ① `securityLevel: "strict"` —— mermaid 自己清洗
 *    ⚠️ **不全**：实测 `<img src="x">` 元素原样留着（只剥掉了 `onerror`）
 * ② `sanitizeSvg()` —— **我们自己的白名单 + 事件属性剥离**
 *
 * ## ⚠️ 原来还有一层 iframe `sandbox=""` + CSP，为什么去掉了
 *
 * 那层是**浏览器级的隔离**，本来是这里最强的保障。但真机上它导致
 * 图**根本不显示**（详见 `inlineSvg` 的注释），而内联是验证过可行的。
 *
 * 煊的判断（2026-11-14）：
 *
 * > 直接内联吧…感觉也没差，iframe 是为了安全，
 * > agent 自己输出的东西怎么看都没必要防。
 *
 * **这个判断站得住**：这里的输入不是任意网页，是**我们自己的 agent**
 * 生成的 mermaid，而且已经过 ①。
 *
 * 但隔离没了 ⇒ ② 的分量变重了：所有 `on*` 事件属性、
 * `<script>`、`javascript:` URL 都要剥掉。见 `sanitizeSvg()`。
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
import { openLightbox } from "$lib/ui/lightbox";
import { ICON_CHEVRON, ICON_DIAGRAM, ICON_FULLSCREEN } from "$lib/ui/icons";
/**
 * ⚠️ 走 `$lib/ipc` 的 `ipc.call`，**不许**直接 import `@tauri-apps/api`
 * （组件的硬约束：那样快通道就散架了）。
 *
 * 同 `render-bubble.ts` 的做法。存 PNG 走的是 `saveBytesAs`（#677）。
 */
import { ipc } from "$lib/ipc";

/**
 * ⭐ 引号兜底（#640 续）—— `repairMermaidSource` 的判据和用法写在那里。
 *
 * ⚠️ 只引入纯函数和类型，不引入任何 DOM / 状态 —— 这个文件已经够大了。
 */
import {
  repairMermaidSource,
  type MermaidRepair,
  type MermaidRuleId,
} from "./mermaid-repair";

/**
 * 卡片展开后的高度上限（**超出就裁掉**，靠「↗ 全屏」看全）。
 *
 * ## 演进（每次都是实测驱动的）
 *
 * | 值 | 结果 |
 * |---|---|
 * | 240px | xychart 文字缩到约 7px，读不了 |
 * | 300px | 好些，但 **xychart（mermaid 默认输出 700×500）仍被裁掉 34%** |
 * | **500px** | ✅ **单图表能完整显示了** |
 *
 * ## 为什么是 500（煊 2026-11-14 定的）
 *
 * > 看来 300px 我们给少了 应该跟他们一样给 500px 溢出不显示，
 * > 然后水平靠 fit，更多就靠用户自己打开来。
 *
 * 判据来自实测（卡片内宽 429px 时各图按宽度缩放后的实际高度）：
 *
 * | 图型 | viewBox | 缩放后高 | 300px | **500px** |
 * |---|---|---|---|---|
 * | **xychart** | 700×500 | **306px** | ❌ 裁 6px | ✅ 完整 |
 * | **pie** | 524×450 | **368px** | ❌ 裁 68px | ✅ 完整 |
 * | flowchart LR | 1280×272 | 91px | ✅ | ✅ 完整 |
 * | 纵向长图 | 360×1802 | 2147px | 裁 | 裁（本来就该裁）|
 *
 * ⇒ 500px 刚好让 xychart / 饼图这类「中等方正」的图**完整装下**，
 *    而纵向超长流程图仍然被裁 + 底部渐隐（那是预期内的，管不着）。
 *
 * ⚠️ 参考系是 VS Code：它是「宽度 fit + 高度自然撑高 + 面板滚动」。
 *    我们选了「宽度 fit + 高度封顶 + 裁切」，因为聊天流里不能让
 *    一条消息无限撑高（会把上下文挤出屏幕）。
 */
/**
 * 图的**显示高上限**（px）。
 *
 * ⚠️ 两个地方同时用它，改一处不改另一处就是 bug：
 *   · `body.style.maxHeight` —— 图本身最多这么高（超出就裁 + 底部渐隐）
 *   · **骨架高度**（`bubble.css` 里 `.lg-figure-body[data-state="loading"]`）
 *     —— 必须**等于**这个值，才能保证「骨架→图」永远不会**长高**
 *     （长高会把下方内容往下推出视口，煊 2026-11-20 真机报的就是这个）。
 *     有闸门守着，见 `bubble-css.test.ts`。
 */
export const FIGURE_HEIGHT = 500;

/**
 * 骨架 → 图的交叉淡出时长（ms）。
 *
 * 判据：**比一次渲染略长一点**。mermaid 渲染实测 100-180ms，首次还要加
 * 一次动态 import（那个 chunk 是 1MB 级，300-800ms）。200ms 的淡出刚好
 * 把「骨架消失」和「图浮现」缝成同一个动作；再长就会让「明明画好了还在灰着」
 * 变得可疑。
 *
 * ⚠️ 必须与 `bubble.css` 里这两处**时长一致**：
 *    · `.lg-figure-body` 的 `transition: height 200ms`
 *    · `[data-state="ready"] .lg-figure-skeleton` 的 `lg-figure-skel-out`
 *    （改一处不改另一处 = 骨架先没、图后到位，或者图出来了骨架还在上面盖着）
 */
const FADE_MS = 200;

/* ══════════════════════════════════════════════════════════════
   智能 fit：只救「差一点点」的（煊 2026-11-16 定的「C 策略」）
   ══════════════════════════════════════════════════════════════ */

/**
 * contain 后的**绝对**缩放比不得低于这个值。
 *
 * 判据用字高：mermaid 基础字号 15px，`15 × 0.6 = 9px` —— 低于 9px 就
 * 不是「小」，是「读不动」。
 *
 * ⚠️ 这个数不是拍的：2026-11-14 无条件 contain 那次，纵向图被压到 **26%**
 *    （字约 3.9px），煊的原话是「字根本看不清」。那次的结论不是
 *    「contain 不行」，是「拿 contain 去救本来救不了的图不行」。
 */
export const SMART_FIT_MIN_SCALE = 0.6;

/**
 * contain 之后相对「宽 fit」的缩放比不得低于这个值 —— 即**只允许多缩 20%**。
 *
 * 为什么需要这条（绝对缩放比不够）：
 *
 * | 图 | 宽fit后高 | contain 缩放 | 判断 |
 * |---|---|---|---|
 * | 400×650 | 557 | 77% | 缩 23% 换「整图完整」—— 值 |
 * | 360×1263 | 1204 | 40% | 缩 58% 换「整图完整」—— 不值，不如裁 |
 *
 * 两条同时成立才是「差一点点」。单看绝对缩放比的话，一张本来就很小的
 * 图（比如 200×600）宽 fit 已经放大过，contain 再压回来反而更难看。
 */
export const SMART_FIT_MIN_RATIO = 0.8;

/**
 * 这张图该不该从「宽 fit + 裁切」改成「contain 整图缩进去」？
 *
 * ## 输入
 *
 * · `w` / `h` —— SVG 的 `viewBox` 宽高（mermaid 算的，不是像素）
 * · `availW` / `availH` —— **真实可用**宽高（已扣掉容器的 padding）
 *
 * ## 为什么抽成纯函数
 *
 * 它是整条策略里唯一的判断，而判断是最该被测试钉住的东西。
 * 抽出来之后 `shouldContainFit(...)` 不用 DOM 就能测边界
 * —— 跟 PR #559 把 `plainTextOnlyTransform` 从 `$remark` 里抽出来同一个道理：
 * **拿 DOM 当被测对象的测试会把「断言」变成「集成」。**
 *
 * ## 三道门，任一不过就维持现状（裁切）
 *
 * 1. 宽 fit 后本来就不超 ⇒ 不关这事
 * 2. contain 后字太小 ⇒ 不装
 * 3. 为了完整要多缩太多 ⇒ 不装
 */
export function shouldContainFit(
  w: number,
  h: number,
  availW: number,
  availH: number,
): boolean {
  if (!(w > 0) || !(h > 0) || !(availW > 0) || !(availH > 0)) return false;

  /** `+1` 是容忍亚像素取整 —— 跟 `updateClipped()` 里那个 `+1` 同一判据 */
  const widthFitHeight = (availW * h) / w;
  if (widthFitHeight <= availH + 1) return false;

  const containScale = Math.min(availW / w, availH / h);
  if (containScale < SMART_FIT_MIN_SCALE) return false;

  const widthFitScale = availW / w;
  if (containScale / widthFitScale < SMART_FIT_MIN_RATIO) return false;

  return true;
}

/**
 * 全屏时图**最多放大到几倍**（#677，2026-11-18）。
 *
 * 等价于「字封 24px」：mermaid 默认字号 16px，24 / 16 = 1.5。
 *
 * ## 为什么不用原来的 2 倍
 *
 * 旧的 `DIALOG_MAX_SCALE = 2` 是给 **panel**（卡片、有标题栏、1600px 宽上限）
 * 算的，而且它只是「封顶」，真正的尺寸由 `stageAvailableSize` 决定。
 * panel 退役、改 immersive 全屏后，光靠 fit 会把 737×174 的宽图撑到 1.95 倍，
 * 字 31px —— 实测（preview-mermaid-immersive）**像在看放大镜**，
 * 跟周围 UI 完全脱节。
 *
 * ⇒ 煊 2026-11-18 拍：**字封 24px**。1.5 倍比 fit 更保守，比「不放大」更可读。
 *
 * ## 它只封上限，下限交给 fit
 *
 * 竖长图（403×806）的 fit 只有 0.97 倍，**小于 1** —— 那时本常量不生效，
 * 因为它永远取 `min(kFit, kMax)`。这是对的：装得下优先于字号。
 */
const FULLSCREEN_MAX_FONT_SCALE = 1.5;

/**
 * ⚠️ **已退役**（#677）：panel 模式下的「最多放大 2 倍」封顶。
 *
 * 保留一行注释而不是直接删，是为了让下次有人 `git log -S DIALOG_MAX_SCALE`
 * 能找到它去哪了 —— 它的职责被 `FULLSCREEN_MAX_FONT_SCALE` 接管了。
 */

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
  /**
   * 带上行号的错误摘要（#548）：`(第 3 行) Parse error on line 3:`
   *
   * ## ⚠️ 为什么这条值得一句 i18n
   *
   * 它是**给 agent 看的**（人也可以看，但主要受益者是写图的那个）。
   * 以前这里只显示「渲染失败」四个字，agent 只能猜原因 ——
   * 实测有一次 agent 写 `16:51:05` 撞了 timeline 的分隔符,
   * 而 user 因此以为「mermaid 不支持 timeline」。
   *
   * 有了行号，agent 自己就能定位。
   */
  errorAtLine: (line: number, message: string) => string;
  /**
   * ⭐ **兜底规则 → 「这个坑怎么绕」**（#640 续）
   *
   * ## 为什么是 `Record<MermaidRuleId, string>`，不是可选
   *
   * 新增一条兜底规则时**必须先写它的 help 才能编译** —— 这是故意的。
   * 只修不说，等于把「为什么会坏」的知识藏在代码里，agent 下次还会踩。
   *
   * ## ⚠️ help 是挂在**规则**上的，不是挂在报错 token 上
   *
   * 实测同一个 `\"` 误用会报 `DIAMOND_START` 或 `STR`（看它在哪个标签里）。
   * 拿 token 做归因，方向本身就是错的。
   */
  repairHelp: Record<MermaidRuleId, string>;
  /**
   * 自动修正成功后的提示 —— 参数是改了多少处。
   *
   * ⚠️ **必须说**：图能看了不代表源码跟渲染结果一致。
   * 不说的话，agent 永远不知道自己写错过（这次就是 23 次失败一次都不知道）。
   */
  repairedNote: (count: number) => string;
  /**
   * 全屏浮层里「存为图片」按钮的文案（#677）。
   *
   * ⚠️ **不传 = 不出这个按钮**（跟 `openLightbox` 的 `actions` 同一个语义：
   * 逼调用方填用不上的文案只是噪音）。现在是**必传的**，因为全屏的唯一
   * 新能力就是它 —— 但类型上仍做成可选，免得其他调用点被牵连。
   */
  savePng?: string;
  /** 「保存中…」/ 失败提示（可选，不传就用 `savePng` 兼底） */
  savePngBusy?: string;
  savePngFailed?: string;
  /**
   * 首次打开全屏时的提示（#677）—— 「滚轮缩放 · 放大后拖动」。
   *
   * ⚠️ 这个提示的**存在理由**就是「滚轮缩放没有可见入口」：
   * 没有加号按钮、没有菜单项，不教一次用户一辈子发现不了。
   * 所以只能显示一次（`hintSeen()` 用 `localStorage` 记），
   * 反复出现就变噪音。
   *
   * 不传 = 不显示（旧行为）。图片那边一直传，mermaid 本次补上。
   */
  zoomHint?: string;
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
 * mermaid 图的品牌色从哪个 token 读 —— **只改这一处就能换方案**。
 *
 * ## ⚠️ 为什么不是一个手写常量，而是必须从 `--primary` 读
 *
 * 2026-11-20（#733）词表对齐 shadcn 之前，品牌橙放在 `--accent` 上，
 * 这里读 `--accent` **是对的**。迁移之后：
 *
 *   · `--primary`（= 品牌橙）= 强调实底 / 图标 / 描边 → **图用它**
 *   · `--accent` （= 悬停浅灰）= hover / focus / active 底色
 *
 * 代码没改 ⇒ 整张图从暖橙褪成灰的：节点描边灰、连线灰、填充灰。
 *
 * ## 为什么这块能同时躲过迁移脚本和五条闸门
 *
 * | 环节 | 为什么看不见 |
 * |---|---|
 * | 迁移脚本 | 它改 `var(--accent)` 这种 **CSS 字面量**；这里是**字符串参数** |
 * | ⑤ 未定义变量 | 只认 `var(--x)`；且 `--accent` 一直有定义（只是语义变了） |
 * | 单测 | vitest 没 DOM，`themeVarsFor()` 根本调不到 |
 *
 * ⇒ 只剩一条机器能守的路：把「读哪个 token」变成一个**有名有姓、被测试盯住**的东西。
 * 驱动它的用例在 `mermaid-brand-token.test.ts`。
 */
export const MERMAID_BRAND_TOKEN = "--primary";

/**
 * 把一个颜色朝白色提亮 `t`。
 *
 * ## ⭐ 为什么浅色模式下要提亮（实测，不是拍脑袋）
 *
 * `--primary` 在浅色下是 `#9c6400`（深棕，为了**文字对比度**压深的）。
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
   *
   * ## ⚠️ 这里读的是 `--primary`，不是 `--accent`（2026-11-20 修正）
   *
   * `--accent` 曾经就是品牌橙，那时读它是对的。但 #733 把词表对齐了 shadcn：
   *   · `--primary`（= 品牌橙）= 强调实底 / 图标 / 描边
   *   · `--accent` （= 悬停浅灰）= hover / focus / active 底色
   * 于是这里读 `--accent` 拿到的是**灰色**，整张图从暖橙褪成灰的。
   *
   * 为什么当时的迁移脚本漏了：它改的是 `var(--accent)` 这种 **CSS 字面量**，
   * 而这里的变量名是 `readVar()` 的**字符串参数**，正则扫不到引号里的名字。
   * 同理 `check:tokens` 第 ⑤ 条也看不见 —— 它只查 `var(--x)` 形式，
   * 而 `--accent` 一直有定义（只是语义变了），所以闸门必然是绿的。
   */
  const brandRaw = readVar(host, MERMAID_BRAND_TOKEN, dark ? "#f5a524" : "#9c6400");
  /**
   * ⚠️ 当**填色**用时浅色要提亮（理由见 `lighten()`）。
   * 深色模式保持原样 —— 亮橙本来就是对的。
   */
  const brand = dark ? brandRaw : lighten(brandRaw, 0.22);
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
   配色可读性校正（#531）—— 渲染后纠偏
   ══════════════════════════════════════════════════════════════ */

/**
 * WCAG AA 正文门槛。低于它就算「看不清」，不是「有点淡」。
 */
export const MIN_CONTRAST = 4.5;

/** `rgb(219, 234, 254)` / `#dbeafe` → `[r,g,b]`；解析不了返回 `null`。 */
function parseRgbString(s: string): [number, number, number] | null {
  const m = /rgba?\(([^)]+)\)/i.exec(s);
  if (!m) return null;
  const p = m[1].split(",").map((x) => parseFloat(x.trim()));
  if (p.length < 3 || p.slice(0, 3).some((n) => !Number.isFinite(n))) return null;
  return [p[0], p[1], p[2]];
}

/** hex（`#rgb` / `#rrggbb`）→ `[r,g,b]`；解析不了返回 `null`。 */
function parseHexColor(s: string): [number, number, number] | null {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(s.trim());
  if (!m) return null;
  const h = m[1];
  if (h.length === 3) {
    return [
      parseInt(h[0] + h[0], 16),
      parseInt(h[1] + h[1], 16),
      parseInt(h[2] + h[2], 16),
    ];
  }
  return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
}

/**
 * 一个颜色串 → `[r,g,b]`。只认 **hex 和 `rgb()`**，别的（命名色 / `oklch()`）返回 `null`。
 *
 * ⚠️ **只认这两种是刻意的**：这里处理的是 **agent 手写在 mermaid 源码里的颜色**，
 *    它们几乎全是 `#dbeafe` / `#fee` / `rgb(...)`。认不出来的保守跳过 ——
 *    跳过 = 维持原样 = 跟今天一样，不会比现在更糟。
 */
export function parseColor(s: string | null | undefined): [number, number, number] | null {
  if (!s) return null;
  const t = s.trim();
  if (!t) return null;
  return parseHexColor(t) ?? parseRgbString(t);
}

/** WCAG 相对亮度（含 sRGB 线性化 —— 直接用 0-255 平均是错的）。 */
function relativeLuminance(rgb: [number, number, number]): number {
  const lin = (c: number) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
}

/**
 * WCAG 对比度，`1`（同色）~ `21`（纯黑纯白）。
 *
 * 任一边解析不了 ⇒ 返回 `0` —— 调用方据此**不动**（保守：看不懂就不改）。
 */
export function contrastRatio(a: string, b: string): number {
  const A = parseColor(a);
  const B = parseColor(b);
  if (!A || !B) return 0;
  const la = relativeLuminance(A);
  const lb = relativeLuminance(B);
  const hi = Math.max(la, lb);
  const lo = Math.min(la, lb);
  return (hi + 0.05) / (lo + 0.05);
}

/**
 * ⭐ **这条 bug 的心脏**：背景已经定了，文字该用黑还是白 —— 还是说根本不用动。
 *
 * @param bg    节点实际的填充色（hex）
 * @param current 当前文字色（hex）；`null` = 不知道
 * @returns 要写的新颜色；`null` = **已达标，一个像素都别动**
 *
 * ## 判据是「对比度」，不是「深色模式」
 *
 * 双向都要管：深色主题里 `fill:#dbeafe`（浅底浅字）是 1.02:1，
 * 浅色主题里 `fill:#1a1a1a`（深底深字）是 1.04:1 —— **两个方向一样坏**。
 * 所以这里不接收 "dark/light"，只算数值。
 *
 * ## 为什么只在 `#000` / `#fff` 里挑
 *
 * 节点底色是**别人给的**（可能是任意颜色），要在这个底色上保证 4.5:1，
 * 黑或白总有一个够（数学上：任何底色的 max(黑对比, 白对比) ≥ 4.58）。
 * 挑个「更配主题的中间色」反而可能不达标 —— 为好看牺牲可读性是反的。
 */
export function pickReadableTextColor(bg: string, current: string | null): string | null {
  const bgRgb = parseColor(bg);
  if (!bgRgb) return null;
  /**
   * ⚠️ `current === null`（不知道当前字色）⇒ **不动**。
   *
   * 这条跟「看不懂就不改」是同一个原则。实际调用链里拿不到的情况几乎不会发生
   * （`fixNodeTextContrast` 已经确保主题字色可解析），所以这只是防御性保守 ——
   * 但方向要一致：**没把握的事不做**，别在「我不知道」的时候赌一把。
   */
  if (!current || !parseColor(current)) return null;
  // 已经够清楚 ⇒ 不动（这是 A2/A5 那两条负向验收的落点）
  if (contrastRatio(bg, current) >= MIN_CONTRAST) return null;

  const black = contrastRatio(bg, "#000000");
  const white = contrastRatio(bg, "#ffffff");
  const best = black >= white ? "#000000" : "#ffffff";
  // 黑/白都救不回来（理论上不会发生）⇒ 别瞎改
  return Math.max(black, white) >= MIN_CONTRAST ? best : null;
}

/**
 * 从内联 style 串里取 `fill` 的值。
 *
 * `"fill:#dbeafe !important"` → `"#dbeafe"`
 * 没有 fill → `null`。
 *
 * ⚠️ 用**字符串解析**而不是 `el.style.getPropertyValue("fill")`：
 *    这条路径要在**还没挂进文档**的元素上跑（`template` 里），
 *    属性串是唯一不依赖 CSSOM 求值的来源。
 */
export function fillFromInlineStyle(style: string | null | undefined): string | null {
  if (!style) return null;
  const m = /(?:^|;)\s*fill\s*:\s*([^;]+)/i.exec(style);
  if (!m) return null;
  const v = m[1].replace(/!important/i, "").trim();
  if (!v || v === "none" || /^url\(/i.test(v)) return null;
  return v;
}

/** 从内联 style 串里取 `color` 的值（同上，字符串解析）。 */
export function colorFromInlineStyle(style: string | null | undefined): string | null {
  if (!style) return null;
  const m = /(?:^|;)\s*color\s*:\s*([^;]+)/i.exec(style);
  if (!m) return null;
  const v = m[1].replace(/!important/i, "").trim();
  return v || null;
}

/**
 * 遍历 SVG 里的节点，把「底色和字色对比度不达标」的那些的文字色改掉。
 *
 * ## 只动**不达标**的（这是全部设计里最重要的约束）
 *
 * | 节点 | 对比度 | 动不动 |
 * |---|---|---|
 * | 没写 style / classDef（主题默认） | 10.6:1 | **不动** |
 * | 写了风格合适的深底 | 达标 | **不动** |
 * | 显式写了 `color:` 且合适 | 15.5:1 | **不动** |
 * | 浅底 + 主题浅字 | 1.02:1 | 改 |
 *
 * 最大的风险不是「改错了」，而是「顺手把所有节点都改成黑白」——
 * 那会把精心调过的主题色（深棕底 + 浅字）一起毁掉。
 *
 * ## ⚠️ 为什么不需要把 SVG 挂进文档
 *
 * 触发这条 bug 的填充色**一定是内联的**（`style fill:` / `classDef` 都会被
 * mermaid 写成 `rect style="fill:#xxx !important"`，2026-11-15 实测）。
 * 内联值在 `template` 里就能读，所以不用挂载、不用 `getComputedStyle`、
 * **不用触发一次布局**。
 *
 * 反过来：没写内联 fill 的节点用的是 `<style>` 里的主题规则（本身就是好的），
 * 我们**根本不去碰**它们 —— 连读都不读。
 *
 * @returns 改了几个节点（0 = 这张图本来就是好的）
 */
export function fixNodeTextContrast(svg: Element, themeTextColor: string): number {
  if (!hasDom()) return 0;
  const themeColor = parseColor(themeTextColor) ? themeTextColor : null;
  let fixed = 0;

  for (const node of Array.from(svg.querySelectorAll("g.node"))) {
    let fill: string | null = null;
    for (const shape of Array.from(node.querySelectorAll("rect, polygon, path, circle, ellipse"))) {
      fill = fillFromInlineStyle(shape.getAttribute("style"));
      if (fill) break;
    }
    // 没有自己改过底色 ⇒ 主题默认配色（已验证 10.6:1）⇒ 不碰
    if (!fill) continue;

    /**
     * 节点自己的字色：如果它显式写了 `color:`（mermaid 会落到 span 的内联 style 上），
     * 就用它；否则是主题给的字色。
     */
    let current: string | null = null;
    for (const lab of Array.from(node.querySelectorAll("span, div, text, tspan"))) {
      current = colorFromInlineStyle(lab.getAttribute("style"));
      if (current) break;
    }
    const next = pickReadableTextColor(fill, current ?? themeColor);
    if (!next) continue;

    /**
     * ⚠️ 两类元素、两个属性：
     * · `foreignObject` 里的 HTML（div / span / p）→ `color`
     * · 原生 SVG 文本（text / tspan）→ `fill`（`color` 对它们无效）
     *
     * 都带 `important`：mermaid 自己写的就是 `color:#111 !important`，
     * 不带就跟它同一优先级、按出现顺序赌运气。
     */
    for (const el of Array.from(node.querySelectorAll("div, span, p"))) {
      (el as HTMLElement).style?.setProperty("color", next, "important");
    }
    for (const el of Array.from(node.querySelectorAll("text, tspan"))) {
      (el as SVGElement).style?.setProperty("fill", next, "important");
    }
    fixed++;
  }
  return fixed;
}

/* ══════════════════════════════════════════════════════════════
   渲染：源码 → SVG → **内联进 DOM**
   ══════════════════════════════════════════════════════════════ */

/**
 * 清洗 mermaid 输出的 SVG —— **内联方案的安全底线**。
 *
 * ## ⚠️ 为什么内联之后"清洗"反而更重要了
 *
 * 原来走 iframe + `sandbox=""`，是一层**浏览器级的隔离**：就算 SVG 里有恶意
 * 内容，它也在一个没有脚本权限、跨源的独立文档里。
 *
 * 内联之后这层没了 —— SVG 直接活在主文档里。所以必须自己剥一遍。
 *
 * ## 为什么敢去掉 iframe（煊 2026-11-14 拍）
 *
 * > 直接内联吧…感觉也没差，iframe 是为了安全，
 * > agent 自己输出的东西怎么看都没必要防。
 *
 * 判断依据：这里的输入是**我们自己的 agent** 生成的 mermaid，不是任意网页。
 * 而且 mermaid 已经过 `securityLevel: "strict"` 一轮。
 *
 * 但 **`strict` 不全**（实测过）：`<img src="x">` 元素原样留着
 * （只剥掉了 `onerror`）。所以这里再兜一层。
 *
 * ## 清洗判据：**白名单 + 剥事件属性**
 *
 * | 处理 | 什么 |
 * |---|---|
 * | 删整个节点 | `script` / `foreignObject` 里的脚本 / `iframe` / `object` / `embed` |
 * | 删属性 | 所有 `on*`（事件处理器）+ `href`/`xlink:href` 里的 `javascript:` |
 * | 保留 | 其余全部（mermaid 的输出结构很复杂，白名单太窄会画不出来） |
 *
 * ⚠️ **`foreignObject` 必须保留** —— mermaid 把节点文字放在它里面。
 *    只删它内部的 `script`，不删 `foreignObject` 本身。
 */
/**
 * 整个删掉的危险标签。
 *
 * ⚠️ 导出是为了**单测**（vitest 没有 DOM，测不了 `sanitizeSvg` 本身，
 * 但可以测这份名单 + `isDangerousAttr` 的判据）。
 */
export const DANGEROUS_TAGS = [
  "script", "iframe", "object", "embed", "link", "meta", "base", "form",
] as const;

/**
 * 这个属性要不要剥掉？—— 纯函数，可单测。
 *
 * 两类：
 * ① **事件处理器**（`onclick` / `onload` / `onerror` …）—— 内联之后它们
 *    直接在主文档里执行，这是最直接的一条路
 * ② **可执行 URL**（`javascript:` / `vbscript:` / `data:text/html`）
 *
 * ⚠️ 注意 `data:image/svg+xml` **不拦** —— mermaid 可能用它嵌图标。
 *    只拦 `data:text/html`（那才是可执行的）。
 */
export function isDangerousAttr(name: string, value: string): boolean {
  const n = name.toLowerCase();
  if (n.startsWith("on")) return true;
  if (n === "href" || n === "xlink:href" || n === "src") {
    /**
     * ⚠️ 分隔符是「`:` **或** `,`」—— `javascript:` 用冒号，
     * 而 `data:` URL 是 `data:text/html,<内容>`（逗号）。
     * 我第一次只写了 `:`，测试当场红：`data:text/html,<script>` 没被拦住。
     */
    return /^\s*(javascript|vbscript)\s*:|^\s*data:text\/html[;,\s]/i.test(value);
  }
  return false;
}

/**
 * 清洗 mermaid 输出的 SVG —— 内联方案的**唯一安全防线**（见文件头「两层安全」②）。
 *
 * ⚠️ 这里只做「剥掉能执行的东西」，**不做白名单**：
 *    mermaid 的输出结构很复杂（`marker` / `foreignObject` / `defs` / 各种
 *    `style` 内联），白名单太窄会直接画不出来。判据是
 *    「**不需要的先剥干净，需要的全留**」而不是「只留我认识的那种」。
 */
export function sanitizeSvg(svg: string): string {
  if (!hasDom()) return svg;
  const tpl = document.createElement("template");
  tpl.innerHTML = svg;

  // ① 危险标签整个删掉
  for (const tag of DANGEROUS_TAGS) {
    for (const el of Array.from(tpl.content.querySelectorAll(tag))) el.remove();
  }

  // ② 逐个元素剥危险属性
  const walker = document.createTreeWalker(tpl.content, NodeFilter.SHOW_ELEMENT);
  const all: Element[] = [];
  while (walker.nextNode()) all.push(walker.currentNode as Element);

  for (const el of all) {
    for (const attr of Array.from(el.attributes)) {
      if (isDangerousAttr(attr.name, attr.value)) el.removeAttribute(attr.name);
    }
  }
  return tpl.innerHTML;
}

/**
 * 把 SVG 内联进容器。
 *
 * ## ⚠️⚠️ 为什么不再用 iframe（2026-11-14 真机事故）
 *
 * 煊在 Tauri 里看到的是**空白的卡片**（标题和「↗ 全屏」都在，body 纯白）。
 * 排查发现：
 *
 * | 现象 | 说明 |
 * |---|---|
 * | `srcdoc` 里有**完整**的 SVG（1276×272，节点/边/文字全在） | 不是 mermaid 的问题 |
 * | 把同一份 SVG **内联**到页面顶部 | ✅ **正常显示** |
 * | 同一份 SVG 放进 iframe | ❌ 空白 |
 *
 * 而我在真 WKWebView 里搭了一整套模拟环境（自定义 `tauri://` scheme handler），
 * 所有 iframe 组合都正常渲染 —— **复现不了**。
 *
 * ⇒ 既然内联是已验证可行的路，而且它顺带解决了另外三个问题，就走内联：
 *
 * | | iframe | 内联 |
 * |---|---|---|
 * | 真机 | ❌ 空白 | ✅ 验证过 |
 * | 尺寸 | 算错（实测缩成 404×86） | 原生按比例 |
 * | 内部滚动 | 要自己处理嵌套 | 不存在 |
 * | 主题色 | 要拼 CSS 注进去 | 直接继承 |
 * | 安全 | sandbox + CSP 隔离 | **靠 `sanitizeSvg()`** |
 *
 * ## 尺寸策略
 *
 * `width:100%; height:auto` —— SVG 自带 `viewBox`，浏览器会按比例缩放。
 * 外层容器的 `max-height` 兜住极端长图（见 `.lg-figure-body` 的 CSS）。
 *
 * ⚠️ mermaid 输出的 `<svg>` 带 inline `style="max-width:1276px"`，
 *    那是它自己算的**上限**，不影响我们的「撑满容器、按比例」。
 */
/**
 * 舞台的**真实可用尺寸**（内容区，已扣 padding）—— immersive 模式用。
 *
 * ## 为什么不读 `inner` 的 `max-height` 了（#677）
 *
 * 那是 **panel** 的做法：panel 的 inner 是 `max-height: 88vh` 的卡片，
 * stage 高度由 flex 分配，所以旧代码要去减标题栏高度（#567 的根）。
 *
 * immersive 的 inner 是 `width/height: 100%`，stage 是 `flex: 1` ——
 * **铺满视口，没有标题栏占位**（bar 是 `position: absolute`，不参与 flex）。
 * 所以直接读 stage 自己的盒尺寸就对了，不用减任何东西。
 *
 * ## ⚠️ 退回视口：防的到底是什么
 *
 * 调用方（`inlineSvg`）是在 `openLightbox()` **返回之后**才调的，
 * 那时 `e.root.hidden = false` 已经执行，布局已就绪，正常量得到。
 *
 * 但 `hasDom()` 为假（SSR / 单测 / node 环境）时 `clientWidth` 是 `undefined`，
 * 算出来是 `NaN` —— `NaN` 会杀掉后面所有比较（`min(NaN, x)` 永远是 `NaN`），
 * 图直接变 0×0。退回视口值至少能出一个能看的图。
 */
function immersiveAvailSize(host: Element): { w: number; h: number } {
  if (!hasDom()) return { w: 0, h: 0 };

  const cs = getComputedStyle(host);
  const padX = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
  const padY = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);

  let w = (host.clientWidth || 0) - padX;
  let h = (host.clientHeight || 0) - padY;

  if (!(w > 0) || !(h > 0)) {
    w = (window.innerWidth || 1280) - padX;
    h = (window.innerHeight || 800) - padY;
  }

  return { w: Math.max(1, w), h: Math.max(1, h) };
}

function inlineSvg(
  svg: string,
  host: Element,
  /**
   * `"fit"` = 卡片里，撑满容器宽、按比例缩（看形状）
   * `"actual"` = dialog 里，用 **viewBox 的原始尺寸**（看细节，超出就滚）
   */
  mode: "fit" | "actual" = "fit",
): SVGSVGElement | null {
  if (!hasDom()) return null;
  const tpl = document.createElement("template");
  tpl.innerHTML = sanitizeSvg(svg);
  const el = tpl.content.querySelector("svg") as SVGSVGElement | null;
  if (!el) return null;

  /**
   * #531 —— 有人给节点改过底色（`style fill:` / `classDef`）时才校正字色。
   *
   * ⚠️ **预检在前**：`querySelector` 只遍历 DOM 树、不触发布局，而
   * `themeVarsFor()` 会 append 探针读 4 个 CSS 变量（会强制样式计算）。
   * 绝大多数图没有 style 指令 ⇒ 连预检就返回，**一个字都不多算**。
   *
   * ⚠️ 校正失败不能连累出图 —— 宁可字色差，也不能整张图没了。
   */
  try {
    if (el.querySelector('g.node [style*="fill"]')) {
      const themed = themeVarsFor(host) as Record<string, unknown>;
      const fg = themed.primaryTextColor;
      if (typeof fg === "string" && fg) fixNodeTextContrast(el, fg);
    }
  } catch (e) {
    console.warn("[mermaid] 字色校正失败（忽略，不影响出图）", e);
  }

  /**
   * ⚠️ 去掉 mermaid 写的 inline `max-width` —— 它按**它自己算的**宽度限制。
   *    内联之后我们按容器重新算，留着它只会干扰。
   */
  el.style.maxWidth = "";
  el.style.display = "block";

  if (mode === "fit") {
    /**
     * ⚠️⚠️ **这里一个字都不设**（宽度/高度/边距全交给 `bubble.css`）。
     *
     * ## 踩过三次，全是同一个坑
     *
     * | 我写过的内联 style | 后果 |
     * |---|---|
     * | `maxHeight = "100%"` | 父级只有 max-height，百分比解析不了，等于没写 |
     * | CSS 里加 `var(--figure-max-h)` | 被这行内联 `maxHeight` **静默盖掉** |
     * | `width = "100%"` | CSS 改成 80% 后**又被这行盖掉**（就是现在这次）|
     *
     * **内联 style 的优先级高于任何选择器** ⇒ 只要这里写了一句，
     * `bubble.css` 里对应的规则就永久失效，而且**不报错、不警告**。
     *
     * 所以：**样式只在一个地方定义**（`bubble.css` 的 `.lg-figure-body > svg`），
     * JS 这边清掉 mermaid 自带的干扰后就撒手。
     *
     * ⚠️ `el.style.maxWidth = ""` 上面那几行仍然必要 —— 那是**清除**
     *    mermaid 写的 inline style（它按自己算的宽度限制），不是设置。
     */
    return el;
  }

  /**
   * `actual` —— 大图 dialog 里的显示。
   *
   * ## 两条硬约束（互相拉扯）
   *
   * ① **不能小于原始尺寸** —— 点全屏就是为了看细节。430px 宽的卡片里
   *    已经缩成 413×88（字约 5px），再缩还是看不清。
   * ② **能大就要大** —— 屏幕大时不能浪费空间（2026-11-14 煊报的 4K 问题）。
   *
   * ## 做法：`min(100%, 原始宽 × 2)` + `min-width: 原始宽`
   *
   * ```text
   * 容器宽 1576（4K）  → min(1576, 1400) = 1400   ← 放大 2 倍
   * 容器宽  705（小屏）→ min( 705, 1400) =  705   ← 跟随容器
   * 容器宽  500（更小）→ min( 500, 1400) =  500
   *                      min-width: 700 生效 ⇒ 700  ← 保底不缩，横向滚
   * ```
   *
   * ## 为什么封 2 倍
   *
   * SVG 是矢量的，放大**不会糊**，所以理论上可以无限大。
   * 但再大下去字会大得跟周围 UI 脱节（20px → 60px+），像在看放大镜。
   * 2 倍在 4K 上刚好等价于 1080p 的原始视觉尺寸。
   *
   * ## 已知代价
   *
   * 纵向长图（如 552×1474）放大后要滚得更久。煊的判断是
   * **「纵向超长流程图我们管不着」** —— 那本来就不是 dialog 能一眼看完的东西。
   *
   * ⚠️ 高度必须用 `auto`（跟宽度按 viewBox 比例联动），
   *    写死 `height: ${h}px` 的话宽度变了高度不变，图会拉伸变形。
   */
  const vb = el.getAttribute("viewBox");
  const nums = vb ? vb.trim().split(/[\s,]+/).map(Number) : [];
  const w = nums.length === 4 && Number.isFinite(nums[2]) ? nums[2] : 0;
  const h = nums.length === 4 && Number.isFinite(nums[3]) ? nums[3] : 0;

  if (w > 0 && h > 0) {
    /**
     * ⚠️ `max-width: none` 是必须的 —— 全局 `img/svg` 类规则可能会限制它。
     * ⚠️ `min-width: ${w}px` 是「不许缩小」的保底（容器比图窄时横向滚动）。
     *
     * ## 为什么还要第三个限制（`calc(78vh - 24px) × 宽高比`）
     *
     * 只封「2 倍」会在**宽屏但矮的窗口**（如 1920×1080 全屏）上爆高度：
     *
     * | 屏幕 | panel | 只封 2x 的图 | stage 可用高 | 结果 |
     * |---|---|---|---|---|
     * | 4K | 1600 | 1400×1000 | 1685 | ✅ 装下 |
     * | 1080p | 1600 | 1400×1000 | **842** | ❌ **要滚动** |
     *
     * 那个 842 是 `.lg-lightbox-stage` 的 `max-height`（`--lb-panel-stage-h`）。
     * 加上这条后，1080p 上图会缩到 1145×818，**仍然比原来的 700×500 大**，
     * 而且一眼能看全 —— 比「更大但要滚」好。
     *
     * 纵向长图（如 552×1474）算出来比 `min-width` 还小，
     * ⇒ `min-width` 生效，保持原始尺寸 + 滚动（那是预期内的）。
     *
     * ## ⚠️ 2026-11-16 改了量的对象（#567）
     *
     * 上面那个 `842` 是**用 `78vh` 算的**，而 `78vh` 是视口百分比 —— 它
     * **没扣标题栏**。矮窗口下差的那几十 px 直接把图的顶部裁掉。
     *
     * ⇒ 现在改成 `stageAvailableSize()` 直接量「inner 的 max-height − bar − padding」。
     *    公式不变（还是「宽不要超过 `可用高 × 宽高比`」），只是输入变真了。
     */
    const avail = immersiveAvailSize(host);
    /**
     * ⭐ **策略 D：fit 装得下 + 小图放大到字可读（字封 24px）**（#677，煊 2026-11-18 拍的）
     *
     * ## 为什么不是「初始尺寸限制 80%」
     *
     * 煊最初的顾虑是「全屏会不会过于巨大」，提了限 80%。实测（真 mermaid、
     * 真 token、1440×780 视口）：
     *
     * | 图型 | viewBox | 原始尺寸 | fit | 限 80% |
     * |---|---|---|---|---|
     * | 宽图 | 737×174 | 51%w | 51%w | **51%w（无变化）** |
     * | 竖长图 | 403×806 | **103%h 被裁** | 100%h | **80%h，字 12.4px** |
     * | 中等 | 544×102 | 38%w | 38%w | **38%w（无变化）** |
     * | 方形 | 565×450 | 39%w | 39%w | **39%w（无变化）** |
     *
     * ⇒ 80% 是**上限**，而上限只能往上收：对三张本来就小的图**零效果**，
     *   只把本来装不下的竖长图**压得更小**（字 15.5 → 12.4px）。
     *   **它解决不了「太大」，只会加剧「太小」。**
     *
     * 真正的问题相反：**全屏了还用不到一半屏幕**。737×174 的图在 1440 屏上
     * 只占 51%，字跟气泡里一样大 —— 点全屏就是为了看细节，结果细节没变大。
     *
     * ## 公式
     *
     * ```text
     * kFit = min(availW / vbW, availH / vbH)   // 保证不溢出（immersive 是 overflow:hidden）
     * kMax = 24 / 16 = 1.5                      // 字封 24px（mermaid 默认字号 16px）
     * k    = min(kFit, kMax)
     * ```
     *
     * 实测四张图（1440×780）：
     *
     * | 图型 | kFit | k | 结果 | 实际字号 |
     * |---|---|---|---|---|
     * | 宽图 737×174 | 1.95 | **1.5** | 1106×261 | 24px |
     * | 竖长图 403×806 | 0.97 | **0.97** | 390×780 | 15.5px |
     * | 中等 544×102 | 2.65 | **1.5** | 816×153 | 24px |
     * | 方形 565×450 | 1.73 | **1.5** | 848×675 | 24px |
     *
     * ## ⚠️ 为什么可以小于 1（缩小）
     *
     * 旧代码有 `min-width: 原始宽`「不许缩小」—— 对竖长图是灾难：
     * 403×806 在 780 高的容器里必须缩到 0.97 才装得下，强制不缩就溢出被裁。
     * SVG 是矢量，缩小不损信息，而**装不下就是真的看不全**。
     */
    const kFit = Math.min(avail.w / w, avail.h / h);
    const k = Math.min(kFit, FULLSCREEN_MAX_FONT_SCALE);
    const dispW = Math.max(1, Math.round(w * k));
    const dispH = Math.max(1, Math.round(h * k));

    el.style.width = `${dispW}px`;
    el.style.height = `${dispH}px`;
    el.style.maxWidth = "none";
    el.style.maxHeight = "none";
    /** ⚠️ 不能留 `minWidth` —— 见上面「为什么可以小于 1」 */
    el.style.minWidth = "";
    el.setAttribute("width", String(dispW));
    el.setAttribute("height", String(dispH));
  } else {
    // viewBox 缺失（不该发生，但别让图消失）—— 退回撑满
    el.style.width = "100%";
    el.style.height = "auto";
  }
  return el;
}

/** 一个递增 id —— mermaid.render 要求全局唯一，重复会抛错 */
let renderSeq = 0;

/**
 * ⭐ **把一个 mermaid 的 `<svg>` 导成 PNG base64**（#677）。
 *
 * 返回的字符串**不带** `data:image/png;base64,` 前缀 —— 直接能传给
 * `saveBytesAs`（契约就是这么定的，见 `lib/ipc/contract.ts`）。
 *
 * ⚠️ 纯浏览器 API，不碰 Tauri —— 所以快通道（`npm run dev`）里也能完整跑通，
 * 只是最后存盘会走 mock 返回 `null`。
 *
 * ══════════════════════════════════════════════════════════════
 * 三个坑 —— 全部是 2026-11-18 实测撞出来的，不是查文档来的
 * ══════════════════════════════════════════════════════════════
 *
 * ① **必须剥掉 mermaid 的 `style` 和旧的 `width`/`height` 属性**
 *
 * mermaid 输出的 `<svg>` 带 `style="max-width:704.9px"` 和 `width="100%"`。
 * 原样当 image 载入，自然尺寸解析不出来 ⇒ **图被裁切并放大**。
 * 而且屏幕上的 `width` 可能已经被我们改成策略 D 的显示尺寸（比如 1106），
 * 拿它导出会得到一个**被缩过的位图**。
 * ⇒ 必须重新按 `viewBox` 设回原始尺寸。
 *
 * ② **必须用 data URL，不能用 Blob URL**
 *
 * ```
 * Blob URL → SecurityError: Failed to execute 'getImageData':
 *            The canvas has been tainted by cross-origin data.
 * ```
 *
 * 这里虽然不调 `getImageData`，但 `toDataURL` 同样会碰「污染」判据。
 * data URL 那条路正常。
 *
 * ③ **必须填背景色**
 *
 * 实测 `opaque_ratio: 0.28` ⇒ **72% 是透明的**。节点是实心的还能看，
 * 但**连线/箭头是浅灰**，贴到白底文档（微信 / Word）上直接消失。
 * 填了之后 `opaque_ratio: 1.0`。
 *
 * ⚠️ 填的是**当前主题背景**（`themeVarsFor().background`），不是白也不是黑 ——
 * 深色主题导出深色卡，跟用户屏幕上看到的一致。代价是贴白底是个深色方块，
 * 但内容完整可读，比线条消失好得多。
 *
 * @param scale 2 = 2x 高清。mermaid 默认 1440 宽的图出 2880px 宽，够了。
 */
export async function exportMermaidPng(  svgEl: SVGSVGElement,
  opts: { background: string; scale?: number },
): Promise<string> {
  if (!hasDom()) throw new Error("没有 DOM 环境，导不了图");

  const scale = opts.scale ?? 2;

  /** ⚠️ 必从 `viewBox` 取，不能读 `clientWidth` —— 那是被策略 D 缩过的显示尺寸 */
  const vb = (svgEl.getAttribute("viewBox") || "").trim().split(/[\s,]+/).map(Number);
  const vbW = vb.length === 4 && Number.isFinite(vb[2]) ? vb[2] : 0;
  const vbH = vb.length === 4 && Number.isFinite(vb[3]) ? vb[3] : 0;
  if (!(vbW > 0) || !(vbH > 0)) throw new Error("SVG 没有合法的 viewBox，导不了图");

  const clone = svgEl.cloneNode(true) as SVGSVGElement;
  clone.setAttribute("xmlns", "http://www.w3.org/2000/svg");
  /** 坑①：剥掉 `max-width` / `display` / 任何我们或 mermaid 写上去的内联样式 */
  clone.removeAttribute("style");
  /** 坑①：按 viewBox 的原始尺寸重设，不用屏幕上那个显示尺寸 */
  clone.setAttribute("width", String(vbW));
  clone.setAttribute("height", String(vbH));

  const svgStr = new XMLSerializer().serializeToString(clone);

  /** 坑②：data URL（`encodeURIComponent` 比 base64 安全，中文/引号都不会坏） */
  const url = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svgStr);

  const img = await new Promise<HTMLImageElement>((resolve, reject) => {
    const i = new Image();
    i.onload = () => resolve(i);
    i.onerror = () => reject(new Error("SVG 载入为图片失败"));
    i.src = url;
  });

  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(vbW * scale));
  canvas.height = Math.max(1, Math.round(vbH * scale));
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("拿不到 2d 上下文");

  /** 坑③：先铺背景再画 —— 要不 72% 的透明区域会跟着导出去 */
  ctx.fillStyle = opts.background;
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(img, 0, 0, canvas.width, canvas.height);

  const dataUrl = canvas.toDataURL("image/png");
  const i = dataUrl.indexOf(",");
  if (i < 0) throw new Error("PNG 编码失败");
  return dataUrl.slice(i + 1);
}

/**
 * 全屏浮层里点「存为图片」→ 导出 PNG → 弹系统保存框。
 *
 * ## 为什么要单独一个函数
 *
 * 它跨了三层：DOM（拿 svg）+ 纯浏览器（canvas 导出）+ IPC（写盘）。
 * 塞进 `click` 回调里会让那个回调又长又难读。
 *
 * ## ⚠️ 失败必须让用户看见
 *
 * 点了没反应 = 用户以为「卡了」，会再点三次。
 * 但也不能把异常原文直接砸给用户 —— 先 `console.error` 留完整堆栈，
 * `alert` 只给一句话 + 原因摘要。
 *
 * ## ⚠️ 文件名
 *
 * mermaid 图**没有名字**（`figureLabel` 只能给「流程图」这类类别名），
 * 所以带上时间戳避免两次保存互相覆盖。
 */
async function saveFullscreenPng(
  stage: HTMLElement,
  holder: HTMLElement,
  labels: MermaidFigureLabels,
): Promise<void> {
  const svgEl = holder.querySelector("svg") as SVGSVGElement | null;
  if (!svgEl) {
    console.warn("[mermaid] 导出：找不到 svg 节点");
    return;
  }

  try {
    /** 背景色从**当前宿主**读（深浅色主题各取各的），不硬编码 */
    const themed = themeVarsFor(stage) as Record<string, unknown>;
    const bg = typeof themed.background === "string" ? themed.background : "#ffffff";

    const dataBase64 = await exportMermaidPng(svgEl, { background: bg });

    const stamp = new Date()
      .toISOString()
      .replace(/[:.]/g, "-")
      .slice(0, 19);
    await ipc.call("saveBytesAs", {
      dataBase64,
      fileName: `mermaid-${stamp}.png`,
    });
    /** 用户取消也是正常返回 `null` —— 不提示，不报错 */
  } catch (e) {
    console.error("[mermaid] 导出 PNG 失败", e);
    const msg = e instanceof Error ? e.message : String(e);
    alert(`${labels.savePngFailed ?? labels.savePng ?? "保存图片失败"}\n\n${msg}`);
  }
}
/**
 * 渲染一段 mermaid 源码成 SVG。
 *
 * @returns SVG 串；失败返回 `null`（调用方降级成源码展示）
 */
/**
 * 把错误详情做成降级块里的一个折叠区（#548）。
 *
 * ## 为什么是 `<details>` 而不是直接铺开
 *
 * 卡片里默认要看到的是**一句人话 + 源码**。错误详情是给「想深挖的人 / agent」的：
 * 展开才有，不展开不占地方。
 *
 * ## ⚠️ 全程 `textContent`，不拼 HTML
 *
 * 这段文本里有**agent 写的源码片段**（mermaid 报错会回显那一行）——
 * 里面完全可能有 `<` `>` `&`。用 `textContent` 就不可能被解析成标签。
 * （这个仓已经因为「以为反正会转义」踩过坑，见 `render-bubble.ts` 的注释。）
 */
function buildErrorDetail(
  detail: MermaidErrorDetail,
  labels: MermaidFigureLabels,
  /**
   * 试过兜底但没救回来时带上 —— 它决定要不要多给一句 help。
   *
   * ⚠️ **不传 = 不显示**：没命中规则时不要凭空说「引号有问题」，
   * 那是在猜（同一个报错可能完全是别的原因）。
   */
  repair?: MermaidRepairAttempt,
): HTMLElement {
  const wrap = document.createElement("details");
  wrap.className = "lg-figure-error";

  const summary = document.createElement("summary");
  summary.className = "lg-figure-error-summary";
  /**
   * ⚠️ 摘要行就是**最有用的那一句**：有行号就带行号。
   * agent 看到「第 3 行」就知道去改哪里，看到「渲染失败」就只能猜。
   */
  summary.textContent =
    detail.line !== null
      ? labels.errorAtLine(detail.line, detail.message)
      : detail.message;
  wrap.append(summary);

  /** 完整原文（mermaid 那段带 `Expecting …` 的长串）—— 默认收起 */
  if (detail.raw && detail.raw !== detail.message) {
    const pre = document.createElement("pre");
    pre.className = "lg-figure-error-raw";
    pre.textContent = detail.raw;
    wrap.append(pre);
  }

  /**
   * ⭐ **按规则给的 help**（#640 续）
   *
   * ## ⚠️ 为什么不按报错里的 token 名翻译
   *
   * 实测（mermaid 12.3.0，2026-11-20）：同一个 `\"` 误用，
   * 在节点标签里报 `DIAMOND_START`，在圆括号标签里报 `STR`。
   * ⇒ token → 人话的映射表**方向本身就是错的**（同一个因、两个果）。
   *
   * 所以 help 挂在**规则**上：我们知道是哪条规则命中过，
   * 就说那条规则对应的坑。命中不了就一句不说。
   */
  if (repair && !repair.ok) {
    const helps = repair.rules.map((r) => labels.repairHelp[r.id]).filter(Boolean);
    if (helps.length > 0) {
      const help = document.createElement("p");
      help.className = "lg-figure-error-help";
      help.textContent = helps.join(" ");
      wrap.append(help);
    }
  }
  return wrap;
}

/**
 * ⭐ **从 mermaid 的报错里取出「该怎么改」的信息**（#548）。纯函数，可单测。
 *
 * ## 为什么需要它（2026-11-15 真机事故）
 *
 * 一张 timeline 图渲染失败了。卡片只显示「⚠ 图渲染失败，下面是原始内容」，
 * 而 user 看到后的结论是「**mermaid 不支持 timeline**」—— 那是错的。
 * 真相是时间点写了 `16:51:05`，而 timeline 用 `:` 做分隔符。
 *
 * ```text
 * Parse error on line 3:
 * ...16:51:05 : legion 启动
 * ----------------------^
 * Expecting 'EOF', 'SPACE', ..., got 'INVALID'
 * ```
 *
 * ⇒ **这条报错本来就在手上**，只是被 `console.warn` 吞了。
 *    agent 看不到它 ⇒ 只能猜 ⇒ 猜错方向（“不支持” = 功能缺失，而实际上只是语法）。
 *
 * ## ⚠️ 为什么要“取”而不是直接显示原串
 *
 * mermaid 的错误是多行 + 带一大段 `Expecting '...'` 列表。直接塞进卡片：
 * 1. 把 UI 撑爆（那段 Expecting 就三百字）
 * 2. 人看不懂，agent 也只要「哪一行 + 什么坏了」
 *
 * ⇒ 只抽 **行号 + 单行消息**，原文放折叠里。
 */
export type MermaidErrorDetail = {
  /** 出错在第几行（mermaid 报的是源码的行号；拿不到就是 `null`） */
  line: number | null;
  /** 一行话的错误描述（取了 mermaid 的 `got 'XXX'`，没有就用原串首行） */
  message: string;
  /** 原始完整错误（放进可折叠里，供 agent 深看） */
  raw: string;
};

export function parseMermaidError(e: unknown): MermaidErrorDetail {
  const raw = e instanceof Error ? e.message : String(e ?? "");
  const text = raw.trim();

  /** `Parse error on line 3:` → 3 */
  const lineMatch = /\bon line (\d+)/i.exec(text);
  const line = lineMatch ? Number(lineMatch[1]) : null;

  /**
   * ⚠️ 只要**首个** `got '…'` —— 后面跟的是一串 `Expecting`，对改代码没帮助。
   * （实测原文：`Expecting 'EOF', 'SPACE', ..., got 'INVALID'`）
   */
  const gotMatch = /got '([^']+)'/i.exec(text);
  const got = gotMatch?.[1];

  /**
   * 人读的那一行优先用 mermaid 的第一句（`Parse error on line 3:`），
   * 因为它已经是引擎给出的**归因**；`got 'INVALID'` 只当补充。
   */
  const firstLine = text.split(/\r?\n/)[0]?.trim() ?? "";
  let message = firstLine || "未知错误";
  if (got && !message.includes(got)) message = `${message}（got '${got}'）`;

  return { line, message: scrub(message), raw: scrub(text) };
}

/**
 * 把一段不可控文本洗成**可以安全放进 DOM** 的纯文本。
 *
 * ## 为什么需要（不是过度防御）
 *
 * 这段文本来自 mermaid 的解析器，而输入是 **agent 写的任意字符串** ——
 * 报错里会原样包含那段源码（`...16:51:05 : legion 启动`）。
 * 那意味着这段“错误信息”里会有 `<` `>` `&`（图里可能有 HTML / 实体）。
 *
 * ⚠️ 只要把 `innerText` / `textContent` 就能避开注入，但本项目已有两处
 * 因为「以为反正会转义」而踩坑（见 `render-bubble.ts` 的转义注释）。
 * ⇒ 统一在**入口**处把长度截断并归一化空白，让下游能放心用 textContent。
 */
function scrub(s: string): string {
  const MAX = 600;
  const flat = s.replace(/\s+/g, " ").trim();
  return flat.length > MAX ? `${flat.slice(0, MAX)}…` : flat;
}

/**
 * 卡在一个已知坑上时，记录试过什么兜底。
 *
 * ## 为什么失败分支也要带它
 *
 * “修了不行”和“没得可修”对看报错的人意义完全不同：
 * 前者说明源码里的引号确实被改过（但还有别的错），后者说明这条路不适用。
 * 只说“渲染失败”就又回到 #548 之前那种「只能猜」的状态。
 */
export type MermaidRepairAttempt = {
  /** 命中的规则与次数（按代码形态归类，不按 token 名） */
  rules: { id: MermaidRuleId; count: number }[];
  /** 修完能不能用。`false` ⇒ 下面那条 `fail` 才是真正的错 */
  ok: boolean;
};

type RenderOutcome =
  | { svg: string; repair?: MermaidRepairAttempt }
  | { fail: MermaidFailReason; detail?: MermaidErrorDetail; repair?: MermaidRepairAttempt };

async function renderSvg(src: string, host: Element): Promise<RenderOutcome> {
  const loaded = await loadMermaid();
  if ("fail" in loaded) return loaded;
  const mermaid = loaded.api;

  return serialize(async (): Promise<RenderOutcome> => {
    /**
     * ⚠️ 必须在 `try` **外面** —— `finally` 里的兑底清理要用它（#553）。
     * 容器 id 是 `d` + 这个 id（见下面那句 `document.getElementById`）。
     */
    const id = `legion-mermaid-${++renderSeq}`;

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
        /**
         * ⭐⭐ **不画那张 150px 的「Syntax error in text」大图**（#553）
         *
         * ## 不加这行的后果（2026-11-15 真机截图）
         *
         * legion 窗口**左下角**盖着一张巨大的错误图，压住侧栏底部和输入框，
         * 没有任何关闭入口。那不是我们画的卡片 —— 是 mermaid 包自己
         * 往 `document.body` 上插的残留。
         *
         * ## 为什么它会留下来
         *
         * `mermaid.core.mjs` 的 `render()` 末尾（实测 12.3.0）：
         *
         * ```js
         * const svgCode = serializeSvg();
         * if (parseEncounteredException) {
         *   throw parseEncounteredException;   // ← 先抛
         * }
         * removeTempElements();                 // ← 后清，永远到不了
         * ```
         *
         * ⇒ **`removeTempElements()` 排在 `throw` 之后**。解析一失败，
         *   那个 `#dlegion-mermaid-N` 就永久留在 body 上（而且会累积）。
         *
         * 开了这个开关后走的是另一条路：
         * `removeTempElements(); throw error;` —— **先清再抛**，
         * 异常照样抛给我们，下面的 catch 原样接住降级。
         *
         * ## 判据：那张图对我们零价值
         *
         * 真正有用的是 `Parse error on line 3: …` 那条信息 —— 它现在已经
         * 在卡片上了（#548），而且完整原文在 `console.warn` 里。
         * 一张铺满 body 宽度的 150px 错误图只会撞别人的脸。
         */
        suppressErrorRendering: true,
      });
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
      /**
       * 语法错 / 不支持的图类型都走这里 —— 正常降级，不是异常。
       *
       * ⚠️ **但错误必须被留下**（#548）：以前这里只 `console.warn`，
       * 卡片上只显示一句笼统的「渲染失败」—— 导致 agent 和 user
       * 只能猜原因（实测：user 因此以为「mermaid 不支持 timeline」）。
       * ⇒ 把摘要带到 UI 上去。
       */
      const detail = parseMermaidError(e);
      console.warn("[mermaid] 渲染失败：", detail.message);

      /**
       * ⭐⭐ **兜底：先修一次再试**（#640 续，2026-11-20 真机事故）
       *
       * ## 为什么修在这里
       *
       * 这是**唯一确定失败过**的位置。`repairMermaidSource` 的不变量是
       * 「合法输入上 no-op」，但光靠那个不够 —— 修好的图必须**重新 parse 通过**
       * 才算数。放在 catch 里，两个条件天然都满足：
       *
       * ```text
       * 渲染成功 ⇒ 根本不到这里 ⇒ 原本能跑的图不可能被改
       * 到这里   ⇒ 修完必须再 render 成功才采用
       * ```
       *
       * ## ⚠️ 修完还是不行 ⇒ 报**原文**的错，不报修复后的错
       *
       * 因为原文那条错才是真正的错因（只是它可能同时包含了引号问题）。
       * 拿修复后那条错去展示，会把用户引到一个已经改过的地方。
       *
       * ## ⚠️ 重试也要超时闸
       *
       * 第一次的超时闸盖不住这里 —— 一张坏图修正后仍可能卡住。
       * 用同一个 `RENDER_TIMEOUT_MS`，不另定一个数。
       */
      const fixed = repairMermaidSource(src);
      if (fixed) {
        /**
         * ⚠️ 换一个 id —— 复用同一个 id 会跟 finally 里那次清理撞车
         * （自己的容器被提前删掉，svg 拿不到尺寸）。
         */
        const fixId = `${id}-fix`;
        try {
          const retry = await Promise.race([
            mermaid.render(fixId, fixed.src),
            new Promise<null>((resolve) =>
              setTimeout(() => resolve(null), RENDER_TIMEOUT_MS),
            ),
          ]);
          if (retry) {
            console.warn(`[mermaid] 已自动修正（${fixed.rules.map((r) => `${r.id}×${r.count}`).join(", ")}）`);
            return { svg: retry.svg, repair: { rules: fixed.rules, ok: true } };
          }
          console.warn("[mermaid] 自动修正后仍超时");
        } catch (retryErr) {
          console.warn("[mermaid] 自动修正无效：", parseMermaidError(retryErr).message);
        } finally {
          try {
            document.getElementById(`d${fixId}`)?.remove();
          } catch {
            /* 清理失败不影响降级 */
          }
        }
        return { fail: "renderFailed", detail, repair: { rules: fixed.rules, ok: false } };
      }
      return { fail: "renderFailed", detail };
    } finally {
      /**
       * ⭐ **兑底清理**（#553）—— `suppressErrorRendering` 只盖住「解析失败」那条路。
       *
       * 它盖不住的两条：
       *
       * | 场景 | 为什么盖不住 |
       * |---|---|
       * | **超时**（`RENDER_TIMEOUT_MS`）| `Promise.race` 先 resolve，`render()` 还在跑。它内部那个 await 继续走，可能晚一步才结束 |
       * | mermaid 将来改实现 | 开关名 / 行为变了，我们不知道 |
       *
       * ⇒ 按 id 精确清。`id` 是我们自己生成的，容器 id 就是 `d${id}` ——
       *   **不用模糊匹配**（`[id^="dlegion-mermaid-"]` 那种会误删别人正在渲染的）。
       *
       * ⚠️ 前缀是 `d`（`enclosingDivID = "d" + id38`），svg 自己的 id 是裸 id。
       *    `getElementById(id)` 会拿到 svg，`getElementById("d"+id)` 才是容器。
       *
       * ⚠️ 这里**不能抛错** —— 它在 finally 里，抛了会盖掉上面真正的返回值。
       */
      try {
        document.getElementById(`d${id}`)?.remove();
      } catch {
        // 清理失败不影响出图 —— 宁可留个残留，也不能让消息卡死
      }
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

  /**
   * 折叠箭头 —— lucide `chevron-right`，展开态用 CSS 旋转成朝下。
   *
   * ⚠️ 以前是 `▾` / `▸` 两个字符（2026-11-16 换的）。
   *    符号的问题是它不跟 `currentColor`，想让它变淡就得换字符，
   *    而且 `▸` 在小字号下跟周围文字对不齐。
   *
   * ⚠️ **不用跟着 `setExpanded` 换 innerHTML** —— 旋转是纯 CSS
   *    （`[data-expanded="true"] .lg-figure-caret svg`），状态只有一个来源。
   */
  const caret = document.createElement("span");
  caret.className = "lg-figure-caret";
  caret.innerHTML = ICON_CHEVRON;

  const icon = document.createElement("span");
  icon.className = "lg-figure-icon";
  icon.innerHTML = ICON_DIAGRAM;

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
  /**
   * 图标 + 文字。
   *
   * ⚠️ **文字不能省**（以前是 `↗ 全屏`）：
   *    这是个真按钮，光一个四角图标没人知道点下去是「放大」还是「新窗口」。
   *    图标负责「一眼认出」，文字负责「一眼看懂」。
   */
  fullBtn.innerHTML = `${ICON_FULLSCREEN}<span>${labels.fullScreen}</span>`;
  fullBtn.hidden = !state.expanded;

  head.append(caret, icon, label, kind, grow, fullBtn);
  /**
   * 展开态放 **data 属性**上，CSS 据此旋转箭头。
   *
   * ⚠️ 不靠 `aria-expanded` 兼职：它只在 collapse 模式存在（expanded 模式下
   *    header 不可点，没有那个语义），拿它做样式选择器会让两种模式表现不一致。
   */
  head.dataset.expanded = String(state.expanded);

  /* ── body ── */
  const body = document.createElement("div");
  body.className = "lg-figure-body";
  /**
   * ⚠️ 高度用 `max-height` 而不是固定 `height`（内联方案的直接好处）。
   *
   * iframe 时代必须给死 300px（它不会自己量内容），于是**扁图**（比如
   * 4.69:1 的横排流程图）在 300px 里被居中、四周一大片空白；
   * 而**高图**则溢出。
   *
   * 内联之后浏览器知道 SVG 的真实比例 ⇒ 让高度**跟着比例走**，
   * 只用 `max-height` 兜住极端情况。图会自己长得刚刚好。
   */
  /**
   * 高度上限（煊 2026-11-14 定：「不用全显示，显示顶部 300px」）。
   *
   * ⚠️ **从顶部裁**，不是居中裁 —— flex 居中会上下各裁掉一半，
   *    那正是「只剩中间两个框」的原因（见 `bubble.css` 的注释）。
   *
   * ⚠️ **不要给 `<svg>` 设 `max-height`** —— 实测纵向图会被压成 69×300
   *    （缩放 26%，字看不清）。这里只限制 body，让 SVG 自然超出。
   */
  body.style.maxHeight = `${FIGURE_HEIGHT}px`;
  body.hidden = !state.expanded;
  /**
   * 状态标记：`loading` / `ready`。
   *
   * ⚠️ 用 `data-state` 而不是几个布尔 class —— 骨架态和图态是**互斥**的，
   *    一个属性说清「现在处在哪一态」，CSS 也只需要一条
   *    `[data-state="ready"]` 选择器。失败时**整个摘掉**（那时 body 已经
   *    `hidden`，换降级区上场，不该还剩一个假装在加载的状态）。
   */
  body.setAttribute("data-state", "loading");

  /**
   * ⭐⭐ 加载骨架（2026-11-19 加，煊要的：
   * 「加载的时候用骨架占着，然后再淡出到 mermaid」）。
   *
   * ## 没有它的时候是什么样
   *
   * `renderSvg` 是异步的：动态 `import("mermaid")` + `serialize()` 串行队列
   * （一屏 5 张图要排队，每张 100-180ms）+ 渲染本身。这段窗口里卡片
   * **只有一条 header**，于是：
   *
   * | 症状 | 根因 |
   * |---|---|
   * | 卡片是个空壳，图「啪」地凭空出现 | body 里什么都没有 |
   * | 下面的内容被推一下 | body 高度从 padding（≈16px）跳到图高（最多 500） |
   * | 排队靠后的几张像卡死了 | 第 5 张要等 1 秒多，期间毫无反馈 |
   *
   * ## 为什么不用 `ui/skeleton` 那个组件
   *
   * 它是 Svelte 组件（得 `mount()` 才能进 DOM），而这里整套卡片结构是
   * **命令式创建**的。判据跟 `attachment.ts` 一样：能命令式就别混两种建法，
   * 否则销毁/复用要跨两套生命周期（#558 就是漏了的那个后果）。
   */
  const skeleton = document.createElement("div");
  skeleton.className = "lg-figure-skeleton";
  /** ⚠️ 纯装饰 —— 读屏该念的是 header 上那句图名，不是「骨架」 */
  skeleton.setAttribute("aria-hidden", "true");
  /**
   * 两层：**面**负责呼吸，**图标**负责「这是在画图」。
   *
   * ⚠️ 刻意**不做**「几条灰色横杠」那种骨架：mermaid 图不是文本流，
   *    横杠会暗示「马上出现的是几行字」，而图长什么样我们并不知道。
   *    不假装知道（「不做假功能」）。
   */
  const skeletonFace = document.createElement("span");
  skeletonFace.className = "lg-figure-skeleton-face";
  const skeletonIcon = document.createElement("span");
  skeletonIcon.className = "lg-figure-skeleton-icon";
  skeletonIcon.innerHTML = ICON_DIAGRAM;
  skeleton.append(skeletonFace, skeletonIcon);
  body.append(skeleton);

  /* ── 降级区（渲染失败时才填） ── */
  const fallback = document.createElement("div");
  fallback.className = "lg-figure-fallback";
  fallback.hidden = true;

  fig.append(head, body, fallback);

  /**
   * 失败收尾 —— 两个失败入口（渲染失败 / 清洗后拿不到 SVG）共用。
   *
   * ⚠️ 抽出来不是为了少写几行，是为了**不漏收尾**：骨架、`data-state`、
   *    内联 height 三样东西，两份复制版迟早会有一份漏掉，症状是
   *    「降级卡片上方永远留着一块在呼吸的灰面」。
   */
  const revealFailure = (
    tagText: string,
    detail?: MermaidErrorDetail,
    repair?: MermaidRepairAttempt,
  ) => {
    state.failed = true;
    body.hidden = true;
    body.removeAttribute("data-state");
    body.style.removeProperty("height");
    skeleton.remove();
    fallback.hidden = false;
    fallback.textContent = state.src;
    const tag = document.createElement("span");
    tag.className = "lg-figure-fallback-tag";
    tag.textContent = tagText;
    fallback.prepend(tag);
    if (detail) fallback.append(buildErrorDetail(detail, labels, repair));
    fullBtn.hidden = true;
  };

  /* ── 渲染 ── */
  /**
   * 内容比 body 高吗？是 ⇒ 打 `data-clipped`，CSS 就会画底部渐隐。
   *
   * ⚠️ 必须在 **body 可见** 时量（`hidden` 的元素 `clientHeight` 是 0，
   *    会把「溢出」判成「不溢出」）—— 所以 `setExpanded` 里也要再调一次。
   *
   * ⚠️ 用 `scrollHeight > clientHeight + 1` 而不是拿 svg 高度比：
   *    padding / border 都会影响，直接量容器自己最可靠。
   *    `+1` 是容忍亚像素取整误差。
   */
  /**
   * 智能 fit 的 DOM 半边 —— 量真实尺寸，判断交给 `shouldContainFit()`。
   *
   * ⚠️ **必须先清属性再量**：展开/收起会反复调这里，残留上一次的
   *    `data-fit="contain"` 会让「本来完整的图」量出被压窄的宽度 ——
   *    判断就会基于一个已经变过的尺寸，而且越调越窄。
   *    删掉属性后读 `clientWidth` 会强制 layout flush，拿到的是复位后的真值。
   */
  const applySmartFit = () => {
    body.removeAttribute("data-fit");
    body.style.removeProperty("--figure-fit-h");

    const svgEl = body.querySelector("svg");
    if (!svgEl) return;

    const vb = svgEl.getAttribute("viewBox");
    const nums = vb ? vb.trim().split(/[\s,]+/).map(Number) : [];
    if (nums.length !== 4) return;

    /**
     * ⚠️ 要扣掉 padding 才是**内容可用高** —— `clientHeight` 含 padding。
     *
     * 不扣的话 contain 之后会正好超出 padding 那一截，
     * 然后又被下面的 `scrollHeight` 判成「溢出」，白做一回。
     */
    const cs = getComputedStyle(body);
    const padY =
      (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);

    const availW = svgEl.clientWidth;
    const availH = body.clientHeight - padY;

    if (!shouldContainFit(nums[2], nums[3], availW, availH)) return;

    body.style.setProperty("--figure-fit-h", `${availH}px`);
    body.setAttribute("data-fit", "contain");
  };

  const updateClipped = () => {
    if (body.hidden) return;
    // 下一帧再量 —— 布局还没完成时 scrollHeight 可能不准
    requestAnimationFrame(() => {
      if (body.hidden) return;
      /*
       * ① 先决定要不要 contain —— 它会改变尺寸，必须排在溢出判断之前。
       *    （同一帧内改完再读 scrollHeight 会强制 layout flush，拿得到新值）
       */
      applySmartFit();
      /* ② 再判溢出 —— contain 生效后这一步应该得到「不溢出」 */
      const clipped = body.scrollHeight > body.clientHeight + 1;
      if (clipped) body.setAttribute("data-clipped", "");
      else body.removeAttribute("data-clipped");
    });
  };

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
      /**
       * ⭐ #548：把**具体原因**也带上（行号 + 引擎给的归因）。
       *
       * ⚠️ 以前这里什么都没有 —— 一条 timeline 图的 `16:51:05` 因为冒号
       * 撞了分隔符，而卡片只说「渲染失败」，于是 user 的结论变成了
       * 「mermaid 不支持 timeline」（错，而且会让人去“加上支持”）。
       *
       * ⇒ agent 自己看到「第 3 行」就能改，不需要我们预判每个语法坑。
       */
      revealFailure(labels.failTags[out.fail], out.detail, out.repair);
      return;
    }
    state.svg = out.svg;
    const node = inlineSvg(out.svg, fig);
    if (!node) {
      /**
       * 清洗后找不到 `<svg>` ⇒ 跟渲染失败同样处理。
       * ⚠️ 不能留个空白 — 那正是这次事故最难查的形态。
       */
      // ⚠️ 用 `renderFailed` 那一条（清洗失败本质上就是拿不到可用的图）
      revealFailure(labels.failTags.renderFailed);
      return;
    }
    /**
     * ⭐⭐ 交叉淡出：骨架淡出、图淡入，**同时** body 高度从骨架高过渡到真实高。
     *
     * ## 顺序是有讲究的
     *
     * ① 先量 `from`（骨架态的实测高）—— `append` 之后就量不到了
     * ② `append(node)` 让 SVG 进文档；它的淡入由 CSS 的 `lg-figure-fade-in`
     *    在插入那一刻自动播，**不需要 JS 加类**
     * ③ 量 `target` = `min(scrollHeight, FIGURE_HEIGHT)`。
     *    ⚠️ 用 `scrollHeight` 而不是 `getBoundingClientRect().height`：
     *    前者对 `overflow: hidden` + `max-height` 的容器返回**内容完整高度**
     *    （含被裁掉的部分），后者返回的是**当前被钳住的高度**。
     * ④ 先把 height 钉在 `from`（不钉的话 append 那一帧就跳了），
     *    下一帧才改成 `target` —— 同一帧里连续赋值浏览器不会做过渡，
     *    中间必须隔一帧（所以是 `requestAnimationFrame`，不是直接写）。
     *
     * ## ⚠️ 为什么 `from <= 0` 就不做过渡
     *
     * 那一刻 `body` 可能还 `hidden`（或整张卡片已经被 `{@html}` 冲掉），
     * `getBoundingClientRect()` 拿到 0。从 0 过渡到 `target` 会人为制造
     * 一次「从无到有」的长高，不如直接把高度交给内容决定。
     */
    const from = body.getBoundingClientRect().height;
    body.append(node);

    /**
     * ⭐ **改过就说一句**（#640 续）
     *
     * ## 为什么这句不能省
     *
     * 图能看了不等于源码对。不标的话：
     * - agent 永远不知道自己写错过 —— 这次就是 23 次失败一次都不知道
     * - user 看到一张和源码不完全一样的图，没有解释
     *
     * 位置放在 svg **之后**、量 `scrollHeight` **之前** ——
     * 这样高度定位（包括下面的 `data-clipped` 判定）会把这一行算进去。
     */
    if (out.repair?.ok) {
      const n = out.repair.rules.reduce((s, r) => s + r.count, 0);
      const note = document.createElement("p");
      note.className = "lg-figure-repaired";
      note.textContent = labels.repairedNote(n);
      body.append(note);
    }

    const target = Math.min(body.scrollHeight, FIGURE_HEIGHT);
    if (from > 0) {
      body.style.height = `${from}px`;
      body.setAttribute("data-state", "ready");
      requestAnimationFrame(() => {
        body.style.height = `${target}px`;
      });
    } else {
      body.setAttribute("data-state", "ready");
    }
    /**
     * 过渡收尾：清掉内联 height + 拆掉骨架 + 重算裁切。
     *
     * ⚠️ **必须清掉内联 height** —— 窗口变窄时 SVG 按 `viewBox` 重算尺寸，
     *    固定高度会留一片白（或被多裁一截）。清掉之后交回 CSS 自适应，
     *    跟没有骨架时完全一样。
     *
     * ⚠️ 用 `setTimeout` 而不是 `transitionend`：过渡可能被「用户点收起」
     *    「`{@html}` 把卡片冲掉」「窗口失焦」打断，那时事件永远不来，
     *    骨架就永久盖在图上。
     *
     * ⚠️ `updateClipped()` 从原来的「append 后立即调」挪到这里：
     *    它内部会量 `clientHeight` 做 smart-fit 判断，而高度还在 220px 的
     *    那一帧量出来的是**假的可用高**（会把本来装得下的图 contain 掉）。
     */
    window.setTimeout(() => {
      body.style.removeProperty("height");
      skeleton.remove();
      updateClipped();
    }, FADE_MS + 40);
    onRendered();
  };

  /* ── 展开/收起 ── */
  const setExpanded = (next: boolean) => {
    state.expanded = next;
    body.hidden = !next;
    head.dataset.expanded = String(next);
    kind.textContent = next ? "" : labels.expandHint;
    fullBtn.hidden = !next;
    head.setAttribute("aria-expanded", String(next));
    /**
     * ⚠️ 展开后**必须重新量一次** —— 收起状态下 body 是 `hidden`，
     *    `clientHeight` 为 0，那一刻的溢出判断毫无意义。
     */
    if (next && state.svg) updateClipped();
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
    /**
     * ⚠️ **先开浮层拿到 stage，再 inlineSvg** —— 顺序不能反。
     *
     * `inlineSvg(..., "actual")` 会调 `themeVarsFor(host)` 读 4 个 CSS 变量做字色纠偏。
     * 而 CSS 变量靠 **DOM 祖先链**继承 —— 一个还没插进文档的节点
     * 读不到 `:root` 上的值（实测拿到的全是空串）。
     * 所以 host 必须是**已经在文档里的** stage。
     *
     * ⭐ 2026-11-18（#677）：`panel` **已退役**，改成 `immersive` —— 跟图片完全一致。
     * 煊的原话：「全屏直接展示图片就行了，标题边框不重要，当图片处理最好」。
     *
     * 附带好处：#567（矮窗口下图被标题栏压住）**天然消失** —— 没有标题栏，
     * 也没有「高度预算算错」这回事了。
     */
    const holder = document.createElement("div");
    const stage = openLightbox({
      mode: "immersive",
      labels: {
        close: labels.close,
        actions: labels.savePng ? { saveAs: labels.savePng } : undefined,
        /** ⚠️ 「滚轮缩放没有可见入口」⇒ 不教一次用户永远不知道 */
        zoomHint: labels.zoomHint,
      },
      content: holder,
      /** 滚轮缩放 + 拖拽平移，跟图片一样（target 用 resolver，见 `bindZoom`） */
      zoomable: true,
      actions: labels.savePng
        ? [
            {
              id: "saveAs",
              enabled: true,
              run: () => {
                void saveFullscreenPng(stage, holder, labels);
              },
            },
          ]
        : undefined,
    });
    /**
     * ⚠️ 尺寸要用 `stage` 量（它是文档里的、铺满视口），但节点挂到 `holder` 里。
     * 之所以不直接 `stage.append(node)`：
     * `bindZoom` 认 `content.firstElementChild` 当缩放目标 ——
     * 挂到 stage 上的话 content（holder）就空了，resolver 只能退回 holder 本身，
     * 而 holder 是个空 block（尺寸跟图无关）⇒ 缩放/平移全错。
     */
    const node = inlineSvg(state.svg, stage, "actual");
    holder.replaceChildren();
    if (node) {
      /**
       * ⭐ 两个钩子，缺一不可：
       *
       * ① `lg-lightbox-svg` —— `lightbox.css` 靠这个类名把**缩放变换**全套
       *    （absolute 居中 + `--lb-z` / `--lb-x` / `--lb-y`）搭上去。
       *    ⚠️ SVG 没有 `className` 字符串（那是 `SVGAnimatedString`），
       *    必须用 `setAttribute`。写成 `node.className = "..."` 在浏览器里
       *    会静默失败（或抛 TypeError，看打包方式）—— 图能看见但**缩不动**。
       *
       * ② 挂进 `holder` 而不是 `stage` —— `bindZoom` 的 target 是
       *    `content.firstElementChild`（content 就是 holder）。
       */
      node.setAttribute("class", "lg-lightbox-svg");
      holder.append(node);
    }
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
