/**
 * ⭐ 附件卡片的**悬停预览**（hover 时弹一张大图）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么自己做，不用 `title` 属性
 * ══════════════════════════════════════════════════════════════
 * `title` 是浏览器原生 tooltip：
 *  · **延迟约 1 秒**，用户鼠标扫过去根本等不到
 *  · **样式完全不可控**（字号、圆角、位置都由系统/浏览器定）
 *  · 只能放文字，**放不了图**
 * ⇒ 想要「移上去就看见更大的缩略图」必须自己画。
 *
 * ══════════════════════════════════════════════════════════════
 * 设计取舍
 * ══════════════════════════════════════════════════════════════
 *  · **单例**：全页面只有一个预览层（多个卡片同时在页面上，不能各建一个）
 *  · **fixed 定位 + 避让视口**：气泡可能贴边，预览不能跑到屏幕外
 *  · **只对图片**：pdf 预览等于要把 pdf 渲染出来，那是另一个量级的事
 *  · 用 `pointerenter` / `pointerleave`（比 mouseover 少抖动）+
 *    一个小延迟，避免鼠标划过一排卡片时疯狂闪
 */

/** 全页面唯一的预览层（懒创建） */
let tipEl: HTMLDivElement | null = null;
let showTimer: number | undefined;
let hideTimer: number | undefined;

/** 悬停多久才弹（太短会在划过时闪，太长用户等不到） */
const SHOW_DELAY = 220;
/** 移出后多久才收（给用户足够时间把鼠标移进预览图） */
const HIDE_DELAY = 120;

/** 预览图最大尺寸 —— 足够看清是什么图，又不会盖住半个屏幕 */
const MAX_W = 420;
const MAX_H = 420;
/** 离鼠标/卡片的间距 */
const GAP = 10;
/** 离视口边缘的最小留白 */
const MARGIN = 12;

function ensureTip(): HTMLDivElement {
  /**
   * ⚠️ `isConnected` 检查是必须的（2026-10-22 踩到）。
   *
   * 模块级单例最怕这种：元素被**从文档里摘掉**（`el.remove()` / 容器重建 /
   * 热更新），但变量还指着它 ⇒ 之后所有操作都落在一个**已脱离文档的幽灵元素**上，
   * 页面上什么都看不见，而且不报错。
   *
   * 实测症状：预览层"创建成功"但 `document.querySelector(".lg-preview")` 找不到。
   * ⇒ 每次都确认它还活着，死了就重建。
   */
  if (tipEl && tipEl.isConnected) return tipEl;
  if (tipEl) {
    // 有引用但已脱离文档：丢弃重建（旧元素不用 remove，它已经不在树上了）
    tipEl = null;
  }
  const el = document.createElement("div");
  el.className = "lg-preview";
  el.setAttribute("role", "tooltip");
  // 默认不可见：用 opacity + visibility（不要 display:none —— 那样没法过渡）
  el.style.opacity = "0";
  el.style.visibility = "hidden";
  document.body.appendChild(el);

  // 鼠标移进预览图 ⇒ 取消收起（用户可能想细看）
  el.addEventListener("pointerenter", () => window.clearTimeout(hideTimer));
  el.addEventListener("pointerleave", hideNow);

  tipEl = el;
  return el;
}

function hideNow() {
  window.clearTimeout(showTimer);
  if (!tipEl) return;
  tipEl.style.opacity = "0";
  tipEl.style.visibility = "hidden";
}

/**
 * 在某个锚点元素附近显示图片预览。
 *
 * @param anchor 锚点（卡片元素）—— 用来算位置
 * @param src    图片地址（**已转 asset URL 的**）
 */
function showAt(anchor: Element, src: string) {
  const tip = ensureTip();
  const img = document.createElement("img");
  img.className = "lg-preview-img";
  img.src = src;
  img.alt = "";

  // 图片加载失败 ⇒ 干脆不弹（弹个破图比不弹更糟）
  img.onerror = () => hideNow();

  tip.replaceChildren(img);
  tip.style.opacity = "1";
  tip.style.visibility = "visible";

  // ⚠️ 先让它按内容排版，再量尺寸（不然量到的是上一张图的尺寸）
  tip.style.left = "0px";
  tip.style.top = "0px";
  const tw = Math.min(tip.offsetWidth, MAX_W);
  const th = Math.min(tip.offsetHeight, MAX_H);

  const r = anchor.getBoundingClientRect();

  /**
   * 位置策略：**优先显示在卡片上方**（不挡着用户正在看的对话），
   * 上方放不下就翻到下方。左右居中于卡片，再夹进视口。
   */
  let top: number;
  if (r.top - th - GAP >= MARGIN) {
    top = r.top - th - GAP; // 上方
  } else {
    top = Math.min(r.bottom + GAP, window.innerHeight - th - MARGIN); // 下方
  }
  let left = r.left + r.width / 2 - tw / 2;
  left = Math.max(MARGIN, Math.min(left, window.innerWidth - tw - MARGIN));

  tip.style.left = `${Math.round(left)}px`;
  tip.style.top = `${Math.round(Math.max(MARGIN, top))}px`;
}

/**
 * 给一个容器挂上「悬停卡片 → 弹预览」。
 *
 * 用**事件委托**（监听容器而不是每个卡片逐个挂）：
 *  · 卡片是动态插入的（md 渲染 / NodeView），逐个挂在时序上很难对齐
 *  · 卡片会被替换（`attachFileCards` 把占位换成真卡片），逐个挂的监听会丢
 *
 * @returns dispose 解绑 + 收起预览
 */
export function attachCardPreview(root: HTMLElement): { dispose: () => void } {
  /** 当前悬停的卡片（用于判断 pointerleave 该不该收） */
  let current: Element | null = null;

  const cardOf = (target: EventTarget | null): HTMLElement | null => {
    if (!(target instanceof Element)) return null;
    return target.closest<HTMLElement>("[data-preview-src]");
  };

  const onEnter = (e: PointerEvent) => {
    const card = cardOf(e.target);
    if (!card) return;
    const src = card.dataset.previewSrc;
    if (!src) return; // 非图片没有预览

    current = card;
    window.clearTimeout(hideTimer);
    window.clearTimeout(showTimer);
    // 稍等一下再弹 —— 鼠标扫过一排卡片时不会疯狂闪
    showTimer = window.setTimeout(() => showAt(card, src), SHOW_DELAY);
  };

  const onLeave = (e: PointerEvent) => {
    const card = cardOf(e.target);
    if (!card || card !== current) return;
    current = null;
    window.clearTimeout(showTimer);
    hideTimer = window.setTimeout(hideNow, HIDE_DELAY);
  };

  // `pointerover/out` 会冒泡（`pointerenter/leave` 不冒泡，没法委托）
  root.addEventListener("pointerover", onEnter);
  root.addEventListener("pointerout", onLeave);

  return {
    dispose: () => {
      root.removeEventListener("pointerover", onEnter);
      root.removeEventListener("pointerout", onLeave);
      hideNow();
    },
  };
}

/** 卸载时把预览层也清掉（整个应用退出时才需要） */
export function destroyCardPreview() {
  hideNow();
  tipEl?.remove();
  tipEl = null;
}
