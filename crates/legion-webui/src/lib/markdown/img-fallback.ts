/**
 * 图片失效时的占位（**共用**：输入框 NodeView / 聊天气泡）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么不能只靠 CSS 给 `<img>` 上色
 * ══════════════════════════════════════════════════════════════
 * `<img>` 是**替换元素**：
 *  · 加载失败时，**浏览器自己画**一个「破图图标 + alt 文字」
 *    —— 这是 UA 的替换内容，我们的 CSS **盖不掉它**
 *  · `img::after { content: "×" }` **不渲染**（伪元素对替换元素无效）
 *
 * 2026-10-22 实测：第一版就是想在 img 上画 ×，结果浏览器破图图标
 * **跟我的虚线框叠在一起**，比不处理还难看。
 *
 * ⇒ **正解：失效时不靠 `<img>` 显示任何东西，换成另一个元素。**
 *    这样它跟文件卡片可以用同一套视觉语言。
 */

import { createAttachmentCard, extOf, EXT_COLOR } from "$lib/editor/attachment";

function baseName(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const name = i >= 0 ? path.slice(i + 1) : path;
  /**
   * ⚠️ 浏览器会把 `img.src` **归一化成 URL 编码**（`现场照片.png` → `%E7%8E%B0…png`）。
   * 不做这一步，占位上显示的就是一串 `%E7%8E%B0`（实测踩到）。
   * 解码失败就原样返回 —— 显示编码总比抛错好。
   */
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}

/**
 * 造一个「文件失效」占位元素。
 *
 * 视觉跟文件卡片同构（角标 + 名称 + 失效标记），但**整体是灰的** ——
 * 一眼能看出「这里本该有个东西，但它没了」。
 *
 * @param failedSrc 原始 src（用来提取文件名做显示）
 * @param hint      可选提示（进 `title`，如「文件已失效或无法读取」）
 */
export function createBrokenChip(
  failedSrc: string,
  /** 短标签（挤在角标旁边的那一行，要**短**） */
  label: string,
  /** 长一点的解释，进 `title`（hover 才看得到） */
  title = ""
): HTMLSpanElement {
  // ⚠️ 文件名兜底用 `—`（无语义的符号，不需要翻译）。
  //    这里**不留中文默认值** —— 那是 UI 文案，必须由调用方走 t() 传进来。
  const name = baseName(failedSrc || "") || "—";
  const ext = extOf(name);

  const chip = document.createElement("span");
  chip.className = "lg-broken";
  chip.setAttribute("data-broken-chip", "");
  if (title) chip.title = title;

  const ico = document.createElement("span");
  ico.className = "lg-broken-ico";
  // 灰度显示：失效的东西不该还是彩色的
  ico.style.background = EXT_COLOR[ext] ?? "#8b8b90";
  ico.style.filter = "grayscale(1)";
  ico.style.opacity = "0.55";
  ico.textContent = (ext.slice(0, 4) || "IMG").toUpperCase();

  const meta = document.createElement("span");
  meta.className = "lg-broken-meta";

  const nm = document.createElement("span");
  nm.className = "lg-broken-name";
  nm.textContent = name;
  meta.appendChild(nm);

  const state = document.createElement("span");
  state.className = "lg-broken-state";
  // ⚠️ 这里是**用户看得见的文案** ⇒ 由调用方传进来（走 i18n）
  state.textContent = label;
  meta.appendChild(state);

  chip.append(ico, meta);
  return chip;
}

/**
 * ⭐ 把 md 渲染出的「文件占位」换成真卡片（**气泡侧**用）。
 *
 * `render-bubble.ts` 的 `renderer.image` 对非图片的 `![]()` 输出：
 *   `<span data-file-card="合页总图.pdf" data-href="/x/a.pdf"></span>`
 * 这里把它换成 `createAttachmentCard`（跟输入框**同一个工厂** ⇒ 视觉必然一致）。
 *
 * 为什么分两步做（而不是让 marked 直接输出卡片 HTML）：
 *  · 卡片 DOM 的构造只有一处定义（`attachment.ts`），markdown 层不该复制
 *  · 万一增强没跑（降级路径），占位是空的但不至于显示错误内容
 *
 * @returns 换成卡片的个数（给测试/断言用）
 */
export function attachFileCards(root: HTMLElement): number {
  const marks = root.querySelectorAll<HTMLElement>("[data-file-card]");
  let n = 0;
  for (const el of marks) {
    const name = el.dataset.fileCard || "";
    const href = el.dataset.href || "";
    if (!href && !name) continue;
    el.replaceWith(createAttachmentCard({ name, href, size: "" }));
    n++;
  }
  return n;
}

/**
 * ⭐ 点卡片 ⇒ 用**系统默认程序**打开那个文件（**气泡侧**用）。
 *
 * ## 为什么只给气泡挂，不给输入框挂
 *
 * 同一个卡片组件，两处**语义不同**：
 *  · **输入框里的卡片 = 编辑对象** —— 点了应该选中它 / 移动光标，
 *    绝不能打开文件（用户只是想编辑内容，不是想开文件）
 *  · **气泡里的卡片 = 已发出的内容** —— 点了是"我要打开这个文件"
 *
 * ⇒ 点击行为由**外层增强**挂（这里），不在 `createAttachmentCard` 里写死。
 *    卡片工厂只管造 DOM，行为归场景 —— 这也是为什么它没绑 onclick。
 *
 * ## 事件委托
 *
 * 卡片是动态插入的（`attachFileCards` 换完就有），逐个挂监听在时序上很难对齐；
 * 而且卡片会被替换（占位 → 卡片），逐个挂的监听会丢。
 */
export function attachCardClick(
  root: HTMLElement,
  open: (path: string) => void | Promise<void>
): { dispose: () => void } {
  const onClick = (e: Event) => {
    const target = e.target;
    if (!(target instanceof Element)) return;
    const card = target.closest<HTMLElement>("[data-attachment-card]");
    if (!card) return;
    const href = card.dataset.href;
    if (!href) return;
    e.preventDefault();
    void open(href);
  };

  root.addEventListener("click", onClick);
  return { dispose: () => root.removeEventListener("click", onClick) };
}

/**
 * 给一个容器挂上「图片失效自动换占位」的监听（**气泡侧**用）。
 *
 * ⚠️ `error` 事件**不冒泡** ⇒ 必须用捕获阶段。
 * ⚠️ 返回清理函数 —— 组件卸载时要解绑，否则 Svelte 组件反复创建会攒监听。
 */
export function attachImageFallback(
  root: HTMLElement,
  /**
   * ⚠️ 传**函数**而不是字符串 —— 这里面的文案要随时读最新的（切语言后会变）。
   * 传死值的话，切换语言后已有的占位仍是旧语言。
   */
  getText: () => { label: string; title: string }
): {
  /** 解绑监听（组件卸载时调） */
  dispose: () => void;
  /** 手动重扫一遍（`{@html}` 内容更新后调） */
  sweep: () => void;
} {
  /** 把一张已确认失败的 img 换成占位（**替掉 img**，不是藏在它后面 —— 破图图标盖不掉） */
  const replaceOne = (img: HTMLImageElement) => {
    if (img.dataset.lgFailed === "1") return;
    const src = img.getAttribute("src") || img.getAttribute("alt") || "";
    img.dataset.lgFailed = "1";
    const { label, title } = getText();
    img.replaceWith(createBrokenChip(src, label, title));
  };

  const onError = (e: Event) => {
    const el = e.target as HTMLElement | null;
    if (!el || el.tagName !== "IMG") return;
    replaceOne(el as HTMLImageElement);
  };

  root.addEventListener("error", onError, true);

  /**
   * ⚠️ **竞态**（2026-10-22 实测抓到）：`error` 可能在我们挂上监听**之前**就烧掉了。
   *
   * 现场：历史消息一进页面就渲染，图立刻 404 ⇒ error 早于 Svelte action 挂监听
   * ⇒ 气泡里留着破图，只有**新插入**的图才会被兜住（截图里就是这个症状：
   * 输入框正常、上方历史气泡仍是破图）。
   *
   * ⇒ 挂上监听后**主动扫一遍**已经结束加载且失败的图。
   *    判据：`img.complete === true && img.naturalWidth === 0` = 加载完但是空的（失败）。
   *    （只看 `complete` 不够 —— 成功加载的图也是 complete。）
   */
  const sweep = () => {
    const imgs = root.querySelectorAll("img");
    for (const img of imgs) {
      if (img.complete && img.naturalWidth === 0) replaceOne(img);
    }
  };
  sweep();
  // 再补一次：有些图在这一拍还没 complete（同一帧内的微任务时序）
  queueMicrotask(sweep);

  return {
    dispose: () => {
      root.removeEventListener("error", onError, true);
    },
    /** 手动再扫一遍（`{@html}` 更新后调 —— 那时新渲染出来的图还没被检查过） */
    sweep,
  };
}
