/**
 * ⭐ **lightbox 内核** —— 全屏浮层（蒙版 + 焦点 + 缩放 / 拖拽）。
 *
 * 图片预览和 mermaid 图 ↗ 全屏**共用这一个内核**，外观分两套。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么要有它（2026-11-15，issue #542）
 * ══════════════════════════════════════════════════════════════
 *
 * 改之前，legion 里**已经有两套蒙版**：
 *
 * | 已有 | 是什么 |
 * |---|---|
 * | `lg-figure-dialog`（原来在 `mermaid-figure.ts` 里） | mermaid 图的全屏层 |
 * | `card-preview.ts` | 附件卡片悬停弹 420px 小图 |
 *
 * 再给图片加一套就是**第三套**。三套各写各的 Esc / 点蒙版 / 焦点，必然漂移。
 *
 * ⇒ 把「层」这件事收成一处。`card-preview` 的悬停小图**不并进来** ——
 * 它是「悬停出提示」，不是「模态浮层」，两回事（见它的模块注释）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么不用 shadcn 的 `Dialog`
 * ══════════════════════════════════════════════════════════════
 *
 * 那是 Svelte 组件，而这里是**命令式 DOM 构造** —— 触发点是
 * `{@html}` 渲染出来的内容（点聊天气泡里的一张图），那一刻 Svelte 已经不
 * 认识那棵树了。硬要混用就得把整条增强链改成声明式，是另一个量级的重构。
 *
 * 判据跟 `card-preview.ts` 和原来的 `ensureDialog` 一致：**单例 + 懒创建**。
 *
 * ══════════════════════════════════════════════════════════════
 * 外观两套（`data-mode`）
 * ══════════════════════════════════════════════════════════════
 *
 * | mode | 谁用 | 长相 |
 * |---|---|---|
 * | `immersive` | 图片 | 无边框、图贴屏幕、按钮悬浮在右上角（悬停才显形） |
 * | `panel` | mermaid | 卡片式（背景 + 圆角 + 标题栏 + 可滚动） |
 *
 * ⚠️ 判断依据不是"好看"，是**内容需要什么**：
 * mermaid 的标题栏要显示图名（否则一堆图分不清哪个是哪个），图片不需要。
 */

import { createFocusTrap } from "./focus-trap";
import {
  ICON_CLOSE,
  ICON_DOWNLOAD,
  ICON_OPEN_FILE,
  ICON_REVEAL,
} from "./icons";
import "./lightbox.css";

/* ══════════════════════════════════════════════════════════════
   纯函数（可单测，不碰 DOM）
   ══════════════════════════════════════════════════════════════ */

/** 缩放下限 = 1（= 适配屏幕）。再小就没意义了，用户想退出就关掉。 */
export const ZOOM_MIN = 1;
/**
 * 缩放上限。
 *
 * 8 倍是「一张 1000px 的图放到 8000px」—— 已经到"看单个像素"的程度了。
 * 比这更大只会让用户迷路（拖半天找不到图在哪）。跟 Yet Another React Lightbox
 * 的 `maxZoom: 8` 取同一个值。
 */
export const ZOOM_MAX = 8;

export type ZoomState = {
  /** 1 = 适配屏幕 */
  zoom: number;
  /** 平移量（**屏幕像素**，不随 zoom 缩放 —— 拖 100px 就是 100px） */
  tx: number;
  ty: number;
};

export const ZOOM_IDENTITY: ZoomState = { zoom: 1, tx: 0, ty: 0 };

export function clampZoom(z: number): number {
  /**
   * ⚠️ **只挡 NaN，不挡 ±Infinity**。
   *
   * `Math.min/max` 本身就能把 `+Infinity` 夹到上限、`-Infinity` 夹到下限 ——
   * 而 NaN 会一路传染（`Math.min(8, NaN)` 还是 NaN ⇒ 传到 `scale(NaN)`
   * ⇒ 图整个消失且不报错）。所以只需要把 NaN 提前吃掉。
   *
   * ⚠️ 写成 `!Number.isFinite(z)` 会把 `+Infinity` 也吞成**下限 1** ——
   * 从“放大到极限”变成“缩到最小”，方向反了。（被单测抓到）
   */
  if (Number.isNaN(z)) return ZOOM_MIN;
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, z));
}

/**
 * ⭐ 以某个点为锚缩放 —— **锚点不动**，图从鼠标底下长出来。
 *
 * ## 为什么必须算这个（不做会怎样）
 *
 * 直接 `scale(z)` 是绕**元素中心**缩放的。鼠标在右上角滚轮，图却从中心往外长，
 * 视觉上就是"图往左上角飞"——用户得重新找自己刚才看的地方。
 *
 * ## 推导
 *
 * 设锚点（相对容器中心）为 `p`，当前平移 `t`、缩放 `z`。
 * 屏幕上 `p` 那个位置对应的**图像坐标**是 `I = (p - t) / z`。
 * 缩放后要让它还落在 `p`：`t' + I·z' = p`
 * ⇒ `t' = p - I·z' = p - (p - t)·(z'/z)`
 *
 * 令 `k = z'/z`：**`t' = p - k·(p - t)`**
 *
 * @param state    当前状态
 * @param nextZoom 目标缩放（会被 clamp）
 * @param p        锚点，**相对容器中心**
 */
export function zoomAtPoint(
  state: ZoomState,
  nextZoom: number,
  p: { x: number; y: number },
): ZoomState {
  const z = clampZoom(nextZoom);
  if (z === state.zoom) return state;
  const k = z / state.zoom;
  return {
    zoom: z,
    tx: p.x - k * (p.x - state.tx),
    ty: p.y - k * (p.y - state.ty),
  };
}

/**
 * 把平移量夹进合法范围 —— 不许把图拖到完全看不见。
 *
 * 允许平移的量 = 「放大后超出容器的部分」的一半（因为居中，两边各一半）。
 * 图比容器小时（`content·zoom < viewport`）⇒ 上界是 0 ⇒ 强制居中，
 * 这也正好是"缩回 1 倍时自动归位"。
 */
export function clampPan(
  state: ZoomState,
  content: { w: number; h: number },
  viewport: { w: number; h: number },
): ZoomState {
  const maxX = Math.max(0, (content.w * state.zoom - viewport.w) / 2);
  const maxY = Math.max(0, (content.h * state.zoom - viewport.h) / 2);
  /**
   * ⚠️ `c === 0 ? 0 : c` 是把 **`-0` 归一成 `0`**。
   *
   * `Math.min(0, Math.max(-0, -999))` 得到的是 **`-0`** —— 它在 CSS 里
   * （`translate(-0px, …)`）和数值上都无害，但 `Object.is(-0, 0)` 是 false，
   * 会让测试和任何严格比较莫名其妙地红。（被单测抓到）
   *
   * ⚠️ 写 `c + 0` 是**没用的** —— `-0 + 0` 还是 `-0`。
   */
  const clampOne = (v: number, max: number) => {
    const c = Math.min(max, Math.max(-max, v));
    return c === 0 ? 0 : c;
  };
  return {
    zoom: state.zoom,
    tx: clampOne(state.tx, maxX),
    ty: clampOne(state.ty, maxY),
  };
}

/**
 * 滚轮位移 → 缩放倍数。
 *
 * ⚠️ 用**指数**而不是加法：屏幕上"滚一格"的观感是**比例**变化，不是加法。
 * 加法在放大后会觉得"滚不动"（因为 1 像素的 delta 占比变小了）。
 *
 * `-deltaY` 是因为向下滚是正值，而人期望**向下滚 = 缩小**（Windows 照片的语义）。
 *
 * ⚠️ 还要挡住 `deltaMode`：
 * · `0` = 像素（绝大多数鼠标 / 触控板）
 * · `1` = 行（Firefox 某些配置）
 * 不归一会让同一个滚轮在两种模式下差几百倍。
 */
export function wheelToZoom(state: ZoomState, deltaY: number, deltaMode = 0): ZoomState {
  const px = deltaMode === 1 ? deltaY * 16 : deltaY;
  const next = state.zoom * Math.exp(-px * 0.0015);
  return { ...state, zoom: clampZoom(next) };
}

/* ══════════════════════════════════════════════════════════════
   文案
   ══════════════════════════════════════════════════════════════ */

export type LightboxActionId = "openFile" | "revealInFolder" | "saveAs";

export type LightboxLabels = {
  close: string;
  /**
   * 三个动作按钮的文案。
   *
   * ⚠️ **不传 = 一个动作按钮都不渲染** —— mermaid 的浮层只要关闭，
   * 逼它填三个用不上的文案只是噪音。
   */
  actions?: Partial<Record<LightboxActionId, string>>;
  /** 首次打开时浮一行（immersive 才有） */
  zoomHint?: string;
};

const ACTION_ICON: Record<LightboxActionId, string> = {
  openFile: ICON_OPEN_FILE,
  revealInFolder: ICON_REVEAL,
  saveAs: ICON_DOWNLOAD,
};

const ACTION_ORDER: LightboxActionId[] = ["openFile", "revealInFolder", "saveAs"];

/* ══════════════════════════════════════════════════════════════
   单例
   ══════════════════════════════════════════════════════════════ */

/**
 * 浮层的两套外观。
 *
 * @deprecated `"panel"` 已于 2026-11-18 **退役**（#677）—— mermaid 改走
 * `"immersive"`（煊：「当图片处理最好」）。对应的 CSS 也删了，现在传
 * `"panel"` 只会得到一个没有卡片外观的全屏浮层。
 *
 * 保留这个字符串只是为了避免破坏性 API 变更（删 union 成员会让所有
 * `LightboxMode` 的引用点重新检查一遍，收益为零）。全仓**无** `panel` 调用方。
 */
export type LightboxMode = "immersive" | "panel";
type LightboxEls = {
  root: HTMLDivElement;
  stage: HTMLDivElement;
  bar: HTMLDivElement;
  title: HTMLSpanElement;
  actions: HTMLDivElement;
  closeBtn: HTMLButtonElement;
  hint: HTMLDivElement;
};

let els: LightboxEls | null = null;
let trap: ReturnType<typeof createFocusTrap> | null = null;
/** 当前关闭时的收尾（清 stage / 解绑手势 / 还原滚动） */
let onCloseCleanup: (() => void) | null = null;

/**
 * 首次提示的**一次性**标记。
 *
 * ⚠️ 存 localStorage 而不是"每次打开都浮"：一行提示反复出现就是噪音，
 * 用户第二次就会开始烦它。**教一次够了。**
 * 读不到（隐私模式 / 无 storage）就当没看过 —— 多显示一次不致命，
 * 抛异常才致命。
 */
const HINT_STORAGE_KEY = "legion.lightbox.hintSeen";

function hintSeen(): boolean {
  try {
    return localStorage.getItem(HINT_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

function markHintSeen() {
  try {
    localStorage.setItem(HINT_STORAGE_KEY, "1");
  } catch {
    /* 无 storage：忽略，下次再显示一遍 */
  }
}

/**
 * 懒创建 / 复用单例。
 *
 * ⚠️ **`isConnected` 检查不能省** —— `card-preview.ts` 在 2026-10-22 踩过：
 * 元素被从文档里摘掉（`el.remove()` / 容器重建 / 热更新）而变量还指着它，
 * 之后所有操作都落在**脱离文档的幽灵元素**上：页面上什么都看不见，也不报错。
 * 症状是"创建成功但 `querySelector` 找不到"。
 */
function ensureEls(): LightboxEls {
  if (els && els.root.isConnected) return els;
  /**
   * ⚠️ 重建前必须把旧 trap 上的监听摘掉。
   * 旧 root 已经不在文档里了，但它的 `keydown` 监听还挂着 —— 那是**泄漏**，
   * 而且 `destroy()` 还会把焦点还给一个早就没了的元素。
   */
  trap?.destroy();
  trap = null;
  els = null;

  const root = document.createElement("div");
  root.className = "lg-lightbox";
  root.setAttribute("role", "dialog");
  root.setAttribute("aria-modal", "true");
  root.hidden = true;
  /**
   * `tabindex="-1"` —— **两个作用，缺一个都会出事**：
   *
   * ① 点蒙版（root 本身，不可聚焦元素）时，浏览器会把焦点扔给 `<body>`。
   *    而焦点陷阱的 `keydown` 监听挂在 **root** 上 ⇒ **Esc 就不灵了**。
   *    给了 tabindex 后，点它焦点就落在 root 上。
   *    原 `mermaid-figure.ts` 的 dialog 没这问题（它直接监听 `document`），
   *    但那只能有一个，不能两套各监听 document。
   * ② 它**不进 Tab 序列**（`-1`），所以不会跟浮层内的按钮抢焦点顺序。
   */
  root.tabIndex = -1;

  const inner = document.createElement("div");
  inner.className = "lg-lightbox-inner";

  const bar = document.createElement("div");
  bar.className = "lg-lightbox-bar";

  const title = document.createElement("span");
  title.className = "lg-lightbox-title";

  const actions = document.createElement("div");
  actions.className = "lg-lightbox-actions";

  const closeBtn = document.createElement("button");
  closeBtn.type = "button";
  closeBtn.className = "lg-lightbox-btn lg-lightbox-close";
  closeBtn.innerHTML = ICON_CLOSE;

  const stage = document.createElement("div");
  stage.className = "lg-lightbox-stage";
  /**
   * `tabindex="-1"` = **可编程聚焦，但不进 Tab 序列**。
   *
   * 用途：immersive 模式下初始焦点落在这里（见 `openLightbox` 的 `initialFocus`）。
   * 不落这里的话只能落关闭按钮 —— 那会让右上角的动作栏**一打开就显形**
   * （`:focus-within`），跟「悬停才显示」的约定打架。
   */
  stage.tabIndex = -1;

  const hint = document.createElement("div");
  hint.className = "lg-lightbox-hint";
  hint.hidden = true;

  bar.append(title, actions, closeBtn);
  inner.append(bar, stage);
  root.append(inner, hint);
  document.body.append(root);

  const created: LightboxEls = { root, stage, bar, title, actions, closeBtn, hint };
  els = created;

  closeBtn.addEventListener("click", () => closeLightbox());
  /**
   * 点蒙版关闭。
   *
   * ⚠️ 必须用 `pointerdown` + `pointerup` 配对判断，不能直接 `click`：
   * **拖拽结束的 pointerup 也会产生 click**。图放大后在蒙版上拖——松手那一刻
   * 如果判成"点了蒙版"，拖完就自动关掉了。判据：位移小于阈值才算"点"。
   */
  let downAt: { x: number; y: number } | null = null;
  root.addEventListener("pointerdown", (e) => {
    downAt = { x: e.clientX, y: e.clientY };
  });
  root.addEventListener("pointerup", (e) => {
    if (!downAt) return;
    const moved =
      Math.abs(e.clientX - downAt.x) + Math.abs(e.clientY - downAt.y);
    downAt = null;
    /**
     * ⚠️ 判据是「点在**背景**上」，不是「点在 root 上」。
     *
     * `immersive` 模式下 stage 铺满屏幕（图居中，四周一大片），
     * 那四周的 `target` 是 **stage** 而不是 root ——
     * 只认 `e.target === root` 的话，点图的旁边**什么都不会发生**。
     *
     * ⚠️ 但**不能**把「在 stage 上松手」一律当点击：拖拽 pan 时
     * `setPointerCapture` 把后续事件都派给 stage，`target` 也是 stage。
     * 所以 `moved > 4` 那道门必须留着（拖完松手 = 不是点）。
     */
    const hitBackdrop = e.target === root || e.target === stage;
    if (!hitBackdrop || moved > 4) return;
    closeLightbox();
  });

  trap = createFocusTrap(root);
  return created;
}

/* ══════════════════════════════════════════════════════════════
   打开 / 关闭
   ══════════════════════════════════════════════════════════════ */

export type LightboxAction = {
  id: LightboxActionId;
  /** 不可用（灰掉但**留在原位**）时传 false */
  enabled: boolean;
  run?: () => void | Promise<void>;
};

export type OpenLightboxOptions = {
  mode: LightboxMode;
  labels: LightboxLabels;
  /** 内容节点（会被 move 进 stage —— 调用方不要复用同一个节点开两个浮层） */
  content: HTMLElement;
  /** 标题（panel 模式才有位置显示；immersive 忽略） */
  title?: string;
  /** 右上角的动作按钮；不传 = 一个都不显示 */
  actions?: LightboxAction[];
  /**
   * 开启滚轮缩放 / 拖拽平移。
   *
   * ## ⚠️ 2026-11-18 改（#677）
   *
   * 这里原来写着：
   *
   * > 只有**图片**该传 true。SVG 图交给 CSS 缩放会糊，而且 mermaid 的
   * > panel 模式本来就是“滚动看全图”，跟 pan 语义冲突。
   *
   * **两句都错了：**
   * 1. 「SVG 会糊」—— 错。矢量图 `transform: scale()` 会重新光栅化，不会糊
   *    （实测 2x 导出依然清晰）。
   * 2. 「跟 pan 冲突」—— 那是 panel（`overflow:auto` 靠滚动条）的取舍。
   *    immersive 是 `overflow:hidden`，本来就只能靠 pan。
   *
   * 现在 mermaid 也传 true。
   */
  zoomable?: boolean;
};

/**
 * 打开（或复用）浮层。
 *
 * ⚠️ **重复调用会直接换内容**，不会叠第二个 —— 单例。这也是为什么
 * `mermaid-figure.ts` 的 `dispose` 不拆它：它会跨消息复用，拆掉会让别的
 * 消息的 ↗ 失效。
 *
 * @returns 舞台节点。调用方需要**先量尺寸再塞内容**时用它
 *   （mermaid 就是这样：`inlineSvg` 要从 stage 读主题变量）。
 */
export function openLightbox(opts: OpenLightboxOptions): HTMLElement {
  const e = ensureEls();
  // 上一次的收尾（可能还有手势监听挂着）
  onCloseCleanup?.();
  onCloseCleanup = null;

  e.root.dataset.mode = opts.mode;
  e.title.textContent = opts.title ?? "";

  /* ── 动作按钮 ── */
  e.actions.replaceChildren();
  for (const id of ACTION_ORDER) {
    const spec = opts.actions?.find((a) => a.id === id);
    if (!spec) continue; // 没提供 = 不显示这个按钮
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "lg-lightbox-btn";
    btn.dataset.action = id;
    btn.innerHTML = ACTION_ICON[id];
    // 文案缺了就用 id 兜底 —— 但正常情况不会走到（调用方走 i18n）
    const label = opts.labels.actions?.[id] ?? id;
    btn.title = label;
    btn.setAttribute("aria-label", label);
    /**
     * ⚠️ **禁用而不是隐藏** —— 隐藏会让剩下两个按钮**跳位置**，
     * 鼠标正要点的时候按钮换了，点错是分分钟的事。
     */
    btn.disabled = !spec.enabled || !spec.run;
    if (!btn.disabled && spec.run) {
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        void spec.run?.();
      });
    }
    e.actions.append(btn);
  }
  e.closeBtn.title = opts.labels.close;
  e.closeBtn.setAttribute("aria-label", opts.labels.close);

  /* ── 内容 ── */
  e.stage.replaceChildren(opts.content);
  e.stage.scrollTop = 0;
  e.stage.scrollLeft = 0;

  /* ── 缩放 / 拖拽（只有图片） ── */
  if (opts.zoomable) {
    onCloseCleanup = bindZoom(e, opts.content);
  }

  /* ── 首次提示 ── */
  if (opts.mode === "immersive" && opts.labels.zoomHint && !hintSeen()) {
    e.hint.textContent = opts.labels.zoomHint;
    e.hint.hidden = false;
    const t = window.setTimeout(() => {
      e.hint.hidden = true;
      markHintSeen();
    }, 2400);
    const prev = onCloseCleanup;
    onCloseCleanup = () => {
      window.clearTimeout(t);
      e.hint.hidden = true;
      prev?.();
    };
  }

  e.root.hidden = false;
  trap?.activate({
    onEscape: () => closeLightbox(),
    initialFocus: () =>
      /**
       * · `immersive` → **舞台**。让动作栏保持隐藏（它是 `:focus-within` 才亮的），
       *   用户 Tab 一下自然就进去了，那时再显形。
       * · `panel` → **关闭按钮**。它有可见的标题栏，聚焦在那儿不会让界面跳。
       */
      opts.mode === "immersive" ? e.stage : e.closeBtn,
  });

  return e.stage;
}

/** 关闭当前浮层（没有打开时是幂等的 no-op）。 */
export function closeLightbox(): void {
  if (!els || els.root.hidden) return;
  els.root.hidden = true;
  onCloseCleanup?.();
  onCloseCleanup = null;
  // 内容可能是几百个节点的 SVG / 一张大图 —— 关着还留着就是白占内存
  els.stage.replaceChildren();
  trap?.deactivate();
}

/** 当前是否有浮层打开（内部用 / 测试用） */
export function isLightboxOpen(): boolean {
  return !!els && !els.root.hidden;
}

/* ══════════════════════════════════════════════════════════════
   缩放 / 拖拽手势
   ══════════════════════════════════════════════════════════════ */

/**
 * 给 `stage` 挂上滚轮缩放 + 拖拽平移。
 *
 * ## 交互契约（2026-11-15 煊确认：「跟 Windows 照片查看器一致」）
 *
 * | 状态 | 左键 | 中键 | 滚轮 |
 * |---|---|---|---|
 * | 未放大（zoom = 1） | **点蒙版关闭** | 拖拽 pan | **缩放** |
 * | 已放大 | **拖拽 pan** | 拖拽 pan | 缩放 |
 *
 * ## ⚠️ 三个真坑
 *
 * ① **中键在 Windows 默认触发自动滚动**（那个四向圆圈图标）——
 *    `pointerdown` 里 `preventDefault()`，**还要拦 `auxclick`**（否则顺带触发
 *    新标签页 / 中键粘贴）。
 * ② **`wheel` 必须 `{ passive: false }`** 才能 `preventDefault()`。
 *    否则缩放到头会**溢出滚动背后的聊天记录** —— 用户滚图，聊天记录在动。
 * ③ **缩放锚点取鼠标位置**，见 `zoomAtPoint`。
 *
 * @returns 解绑函数（关闭浮层时调）
 */
function bindZoom(e: LightboxEls, content: HTMLElement): () => void {
  /**
   * ## ⚠️ 缩放目标用 **resolver**，不是一个固定元素（#677）
   *
   * mermaid 的时序是：先 `openLightbox({ content: 空div })` 拿到 stage，
   * 再 `inlineSvg()` 造出 `<svg>`，然后 `stage.replaceChildren()` 才塞进去。
   *
   * ⇒ 绑定时那个 div **已经被摘掉了**。绑定固定元素的话：
   *   · 滚轮设的 `--lb-z` 落在一个不在树上的 div 上
   *   · 量尺寸量到 0×0
   *   ⇒ 表面「滚了没反应」，查起来要绕很久。
   *
   * 用 resolver：**每次用到时才去问「现在该缩谁」**。
   * 绑定时还没有子元素也没关系 —— 事件触发时 svg 早就在了。
   */
  const target = (): HTMLElement => {
    const first = content.firstElementChild;
    return (first as HTMLElement | null) ?? content;
  };

  let state: ZoomState = { ...ZOOM_IDENTITY };

  const apply = () => {
    target().style.setProperty("--lb-z", String(state.zoom));
    target().style.setProperty("--lb-x", `${state.tx}px`);
    target().style.setProperty("--lb-y", `${state.ty}px`);
    e.root.dataset.zoomed = state.zoom > ZOOM_MIN ? "1" : "0";
    target().style.cursor = state.zoom > ZOOM_MIN ? "grab" : "";
  };

  const viewport = () => ({
    w: e.stage.clientWidth,
    h: e.stage.clientHeight,
  });
  /**
   * ## ⚠️ 尺寸要用 `getBoundingClientRect()` 除回 zoom
   *
   * `offsetWidth` 对 **SVG 元素不存在**（那是 `HTMLElement` 的属性，
   * `SVGSVGElement` 上没有）⇒ `contentSize()` 返回 `{w: undefined}`，
   * `clampPan` 里全是 `NaN` ⇒ 拖拽直接把图扔出屏幕。
   *
   * 但 `getBoundingClientRect()` **返回的是变换后的尺寸**（README 也这么写）——
   * 它已经乘过 `scale(var(--lb-z))`。直接拿去算 `content.w * state.zoom`
   * 就是**缩放乘两遍**，越放大可拖范围偏得越离谱。
   *
   * ⇒ 除回 `state.zoom` 拿布局尺寸。`translate(-50%,-50%)` 只影响位置不影响宽高，
   *   所以只需要除 zoom 这一个因子。
   */
  const contentSize = () => {
    const r = target().getBoundingClientRect();
    const z = state.zoom || 1;
    return { w: r.width / z, h: r.height / z };
  };

  /** 屏幕坐标 → 相对**容器中心** */
  const toCenter = (clientX: number, clientY: number) => {
    const r = e.stage.getBoundingClientRect();
    return {
      x: clientX - (r.left + r.width / 2),
      y: clientY - (r.top + r.height / 2),
    };
  };

  const settle = () => {
    state = clampPan(state, contentSize(), viewport());
    apply();
  };

  /* ── 滚轮缩放 ── */
  const onWheel = (ev: WheelEvent) => {
    ev.preventDefault();
    const next = wheelToZoom(state, ev.deltaY, ev.deltaMode);
    if (next.zoom === state.zoom) return;
    state = zoomAtPoint(state, next.zoom, toCenter(ev.clientX, ev.clientY));
    settle();
  };
  e.stage.addEventListener("wheel", onWheel, { passive: false });

  /* ── 拖拽平移 ── */
  let dragging: {
    pointerId: number;
    startX: number;
    startY: number;
    baseTx: number;
    baseTy: number;
  } | null = null;

  const onPointerDown = (ev: PointerEvent) => {
    // 左键（0）只有**放大后**才拖，否则要把左键留给「点蒙版关闭」
    const isLeft = ev.button === 0 && state.zoom > ZOOM_MIN;
    // 中键（1）什么时候都能拖 —— 笔记本触控板没有中键，这是补充通道
    const isMiddle = ev.button === 1;
    if (!isLeft && !isMiddle) return;

    // ⚠️① 中键的自动滚动就从这里挡住
    ev.preventDefault();
    dragging = {
      pointerId: ev.pointerId,
      startX: ev.clientX,
      startY: ev.clientY,
      baseTx: state.tx,
      baseTy: state.ty,
    };
    // 拖出浮层也要跟手（不然鼠标一离开图片就断）
    e.stage.setPointerCapture(ev.pointerId);
    target().style.cursor = "grabbing";
  };

  const onPointerMove = (ev: PointerEvent) => {
    if (!dragging || ev.pointerId !== dragging.pointerId) return;
    state = {
      zoom: state.zoom,
      tx: dragging.baseTx + (ev.clientX - dragging.startX),
      ty: dragging.baseTy + (ev.clientY - dragging.startY),
    };
    settle();
  };

  const endDrag = (ev: PointerEvent) => {
    if (!dragging || ev.pointerId !== dragging.pointerId) return;
    dragging = null;
    if (e.stage.hasPointerCapture(ev.pointerId)) {
      e.stage.releasePointerCapture(ev.pointerId);
    }
    apply();
  };

  /**
   * ⚠️① 后半段：`auxclick`。
   *
   * 中键在 Windows 上还会派发 `auxclick`（默认行为是自动滚动 / 打开链接）。
   * 只拦 `pointerdown` 不够 —— 那个只挡住"开始滚动"的视觉，浏览器仍会
   * 在松手时做它自己的事。
   */
  const onAuxClick = (ev: MouseEvent) => {
    if (ev.button === 1) ev.preventDefault();
  };

  /**
   * 窗口尺寸变了 ⇒ 可平移范围也变了。
   * 不重算的话，缩小窗口后图会被"卡"在屏幕外拖不回来。
   */
  const onResize = () => settle();

  e.stage.addEventListener("pointerdown", onPointerDown);
  e.stage.addEventListener("pointermove", onPointerMove);
  e.stage.addEventListener("pointerup", endDrag);
  e.stage.addEventListener("pointercancel", endDrag);
  e.stage.addEventListener("auxclick", onAuxClick);
  window.addEventListener("resize", onResize);

  apply();

  return () => {
    e.stage.removeEventListener("wheel", onWheel);
    e.stage.removeEventListener("pointerdown", onPointerDown);
    e.stage.removeEventListener("pointermove", onPointerMove);
    e.stage.removeEventListener("pointerup", endDrag);
    e.stage.removeEventListener("pointercancel", endDrag);
    e.stage.removeEventListener("auxclick", onAuxClick);
    window.removeEventListener("resize", onResize);
    // 复位，免得下次打开接着上次的缩放/平移
    target().style.removeProperty("--lb-z");
    target().style.removeProperty("--lb-x");
    target().style.removeProperty("--lb-y");
    delete e.root.dataset.zoomed;
  };
}

/* ══════════════════════════════════════════════════════════════
   图片入口
   ══════════════════════════════════════════════════════════════ */

export type OpenImageOptions = {
  /** **已经转过 `asset://` 的**显示地址（本地绝对路径必须先 `assetUrl()`） */
  src: string;
  /**
   * 本地绝对路径。**非本地图（远程 / data URL）传 null。**
   *
   * 用来决定三个按钮能不能点 + 另存为的默认文件名。
   */
  localPath: string | null;
  /** 另存为的默认文件名；不传就从 `localPath` 取末段 */
  fileName?: string;
  /** `alt` 文本 —— 同时当标题和无障碍名 */
  alt?: string;
  labels: LightboxLabels;
  onOpenFile?: (path: string) => void | Promise<void>;
  onRevealInFolder?: (path: string) => void | Promise<void>;
  onSaveAs?: (path: string, fileName: string) => void | Promise<void>;
};

/**
 * 从路径取文件名（带扩展名）。
 *
 * ⚠️ 同时认 `/` 和 `\` —— Windows 两种都有（`C:\a/b.png` 真会存在）。
 * 只用 `split("/")` 的话，Windows 路径会整条当文件名，另存为对话框里
 * 就是一个巨长的完整路径。
 */
export function baseName(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i >= 0 ? path.slice(i + 1) : path;
}

/**
 * 打开一张图的 lightbox。
 *
 * ## ⚠️ 「下载」对本地图 = **另存为**，不是"从网上下"
 *
 * 本地图本来就躺在磁盘上，「下载」这个词在这里的语义是**复制一份到别处**。
 * 行为按 src 类型自动切：
 *
 * | src | 打开文件 | 打开目录 | 下载 |
 * |---|---|---|---|
 * | 本地绝对路径 | ✓ | ✓ | 另存为 |
 * | 远程 `http(s)` | ✗ | ✗ | ✗（本轮不做，要 HTTP 拉取） |
 * | `data:image/*` | ✗ | ✗ | ✗（同上） |
 *
 * 不可用的**禁用而不是隐藏** —— 见 `openLightbox` 里那段注释。
 */
export function openImageLightbox(opts: OpenImageOptions): void {
  const img = document.createElement("img");
  img.className = "lg-lightbox-img";
  /**
   * ⚠️ `draggable = false`：默认情况下图片可以被**浏览器原生拖拽**，
   * 那会跟我们的 pan 抢 pointer 事件（拖出来一个幽灵缩略图，图却不动）。
   */
  img.draggable = false;
  img.alt = opts.alt ?? "";
  img.src = opts.src;

  const canUseFile = !!opts.localPath;
  const fileName = opts.fileName ?? baseName(opts.localPath ?? "");
  const path = opts.localPath ?? "";

  openLightbox({
    mode: "immersive",
    labels: opts.labels,
    content: img,
    zoomable: true,
    title: opts.alt,
    actions: [
      {
        id: "openFile",
        enabled: canUseFile && !!opts.onOpenFile,
        run: () => opts.onOpenFile?.(path),
      },
      {
        id: "revealInFolder",
        enabled: canUseFile && !!opts.onRevealInFolder,
        run: () => opts.onRevealInFolder?.(path),
      },
      // 本地图有路径才能"另存为"；远程图需要先下载，本轮不做
      {
        id: "saveAs",
        enabled: canUseFile && !!opts.onSaveAs,
        run: () => opts.onSaveAs?.(path, fileName),
      },
    ],
  });
}
