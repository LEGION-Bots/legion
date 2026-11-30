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

import { attachmentCard, type AttachmentAttrs } from "$lib/editor/attachment";
import { EXT_COLOR, extOf } from "$lib/editor/attachment-meta";
import { shortenPath } from "$lib/markdown/path-label";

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
 * 这里把它换成 `attachmentCard()`（跟输入框**同一个组件** ⇒ 视觉必然一致）。
 *
 * 为什么分两步做（而不是让 marked 直接输出卡片 HTML）：
 *  · 卡片 DOM 的构造只有一处定义（`attachment.ts`），markdown 层不该复制
 *  · 万一增强没跑（降级路径），占位是空的但不至于显示错误内容
 *
 * ## ⚠️⚠️ 这个函数现在**有状态了**（#558）
 *
 * 卡片是 `mount()` 出来的 Svelte 组件，而 `{@html}` 每次更新会
 * **整棵替换 innerHTML** —— Svelte 完全不知道。
 *
 * ⇒ 必须自己管卸载。**泄漏量过**：
 *
 * | 做法 | 20 帧后活着的实例 |
 * |---|---|
 * | 只 mount | **57**（DOM 里只剩 3 个）|
 * | 先清尸再 mount | **3** |
 *
 * 清尸的判据是 **「宿主还在不在 root 里」** —— 不靠帧号、不靠 diff：
 * `{@html}` 换过之后旧元素已经不在树上了，`contains()` 为 false。
 *
 * ⚠️ 验证过「对已脱离文档的实例调 `unmount()` 是安全的（不抛）」——
 * 所以不需要先摘 DOM 再卸，直接卸就行。
 *
 * @returns 换成卡片的个数（给测试/断言用）
 */
export function attachFileCards(
  root: HTMLElement,
  interactive = false,
  /**
   * 右键菜单（#1285）。不传 = 不挂（输入框 / 文档阅读面）。
   *
   * ⚠️ 它是 `attachmentCard()` 的一个参数，**不是第二条 mount 路径** ——
   * 卡片还是同一个 `mountedCards` 登记表、同一个 `attachmentCard()` 工厂。
   */
  menu?: AttachmentAttrs["menu"],
): number {
  /**
   * 登记表：**mount 的宿主元素 → 卸载函数**。
   *
   * ⚠️ 模块级而不是函数级 —— 同一个 root 会被 `update` 反复调，
   * 每次新建一个 Map 就什么都记不住，等于没清。
   * 用 `WeakMap` 的风格又不行（要遍历），所以就用 `Map` + 显式删。
   */
  sweepDetached();

  const marks = root.querySelectorAll<HTMLElement>("[data-file-card]");
  let n = 0;
  for (const el of marks) {
    const name = el.dataset.fileCard || "";
    const href = el.dataset.href || "";
    if (!href && !name) continue;
    /**
     * ⭐ `![]()` 的卡也要显示路径（#1285）—— 跟 `[]()` 那条**同一个形状**。
     *
     * 判据是「文件一律渲染成卡片、caption 显示路径」：同一个文件用
     * `![](…)` 写只有 `PDF`、用 `[](…)` 写却有 `PDF · …/probe/报告.pdf`，
     * 那是同一个东西两种长相（真机截图里一眼就看见了）。
     *
     * ⚠️ `![]()` 这条路**不查存在性**（历史上就是“写了就出卡”）——
     * 跟 `[]()` 那边不同，后者拿不到确认就不出卡。这个差异是故意的：
     * 改它等于把已有的嵌入行为换行为，不在这张单的范围内。
     */
    replaceWithCard(el, {
      name,
      href,
      size: "",
      interactive,
      menu,
      caption: href ? shortenPath(href) : "",
    });
    n++;
  }
  return n;
}

/**
 * 把 `el` 换成一张卡片，并登记进 `mountedCards` —— **唯一的 mount 路径**。
 *
 * 两处调用：`attachFileCards`（`![]()` 占位）和 `attachPathCards`
 * （`[]()` 本地文件链接，见 `path-cards.ts`）。
 *
 * ⚠️ 别在别处直接 `attachmentCard()` + `mount()` 而不登记 ——
 * 不登记就没任何东西会在 `{@html}` 冲掉子树后卸它（#558 实测每帧涨 3 个）。
 *
 * ⚠️ 也不要把 `mountedCards` 开成公开的 Map 让别人自己塞 ——
 * “怎么登记”也该只有一处。
 */
export function replaceWithCard(el: HTMLElement, attrs: AttachmentAttrs): void {
  const card = attachmentCard(attrs);
  el.replaceWith(card.el);
  mountedCards.set(card.el, card.destroy);
}

/** 全局登记表（见 `attachFileCards` 的注释） */
const mountedCards = new Map<HTMLElement, () => void>();

/**
 * 卡片实例该不该被卸掉。
 *
 * ⚠️⚠️ 判据是 `host.isConnected`，**不是 `root.contains(host)`**。
 *
 * ## 为什么（2026-11-19 真机踩到，用户报「你一回复 就没了」）
 *
 * 旧实现是：
 *
 * ```ts
 * function sweepDetached(root: HTMLElement) {
 *   for (const [host, destroy] of mountedCards) {   // ← 全局表，**所有消息**的卡片
 *     if (!root.contains(host)) destroy();          // ← 只问「是不是我这条的」
 *   }
 * }
 *
 * `root.contains(host)` 回答的是「**它属于当前这条消息吗**」，
 * 而不是「**它死了没**」。
 *
 * ⇒ agent 一回复就出事：
 *
 * | 时刻 | 发生什么 |
 * |---|---|
 * | 用户消息里有附件卡 | `attachFileCards(root_用户)` 登记 1 张 |
 * | agent 回复，新消息挂载 | `attachFileCards(root_回复)` |
 * | 开头一句 `sweepDetached(root_回复)` | 遍历到用户那张卡 |
 * | `root_回复.contains(卡)` = false | ⇒ **判定「已脱离」⇒ destroy** |
 *
 * 实测（真浏览器、真 `attachFileCards`）：挂完 A 有 1 张卡，挂完 B 变 0 张。
 * 现象就是用户那句话：**「你一回复 就没了」**。
 *
 * ## 为什么 `isConnected` 是对的
 *
 * 它问的正是「**这个节点现在还在不在文档里**」——
 * 这才是「被 `{@html}` 冲掉了没」的准确答案：
 *
 * | 情况 | isConnected | 该卸？ |
 * |---|---|---|
 * | `{@html}` 整块换过，旧卡片被换掉 | false | ✅ 该卸 |
 * | 别的消息里的卡片 | **true** | ❌ 不关我事 |
 * | 被移到别处（未来拖拽） | true | ❌ 活着 |
 *
 * 另外它是**真的全局判据** —— 不再需要把某个 root 传进来，
 * 也就不存在「拿错 root」这个错误面。
 */
function isDetached(host: HTMLElement): boolean {
  return !host.isConnected;
}

/**
 * 卸掉**已经不在文档里**的卡片实例。
 *
 * ⚠️ 不接 `root` 参数 —— 接了就又会有人拿它去问「是不是我这条的」。
 * 判据见 `isDetached`。
 */
function sweepDetached(): void {
  for (const [host, destroy] of mountedCards) {
    if (isDetached(host)) {
      destroy();
      mountedCards.delete(host);
    }
  }
}

/**
 * 卸载**属于这个 root** 的卡片实例（组件卸载时调）。
 *
 * ## 为什么这里要 `root.contains`，而 `sweepDetached` 不要
 *
 * 两个函数问的是**不同的问题**，判据不同是对的：
 *
 * | | 问什么 | 判据 |
 * |---|---|---|
 * | `sweepDetached` | 「哪些**死了**」 | `isConnected`（全局，不问归属） |
 * | `disposeFileCards(root)` | 「**我管的**这些」 | `root.contains`（我知道我管哪块） |
 *
 * 混用就出 bug：反过来写——「清自己被清掉的」用全局判据会漏（自己的节点
 * 此时还在文档里），「清理死掉的」用 root 判据会误杀别的消息（就是 #705）。
 *
 * ## ⚠️ 旧实现是全局清空（2026-11-19 一起修）
 *
 * ```ts
 * export function disposeFileCards(): void {
 *   for (const destroy of mountedCards.values()) destroy();   // ← 所有消息的
 *   mountedCards.clear();
 * }
 * ```
 *
 * 而 `MarkdownBody` 在 **每条消息**的 `destroy` 里都调它 ⇒
 * 任何一条消息卸载（滚出视野 / 切会话 / 历史裁剪）都会把
 * **其他还在屏幕上的消息**的卡片实例 `unmount` 掉。
 *
 * 比 `sweepDetached` 那个更隐蔽：不只「agent 一回复」，
 * 而是「任何一条消息消失」都触发。
 *
 * @param root 只卸这个元素里的；**省略 = 全卸**（测试 / 全局清理用）
 */
export function disposeFileCards(root?: HTMLElement): void {
  for (const [host, destroy] of mountedCards) {
    if (root && !root.contains(host)) continue;
    destroy();
    mountedCards.delete(host);
  }
}

/**
 * ⭐ **当前还有多少张卡片实例活着** —— 泄漏的度量衡（#558）。
 *
 * 为什么需要这个出口：
 *
 * 别的测试都只量得到 DOM（`querySelectorAll('[data-attachment-card]')`），
 * 而**泄漏的特征恰恰是 DOM 里没有、内存里还在**。
 *
 * ⇒ 拿这个数跟 DOM 里的卡片数对比：
 * · 相等 ⇒ 没漏
 * · 大于 ⇒ 漏了那些差额
 *
 * ⚠️ 生产代码不调它，但**不能删** —— 删了就没任何东西能验「没泄漏」，
 * 而泄漏是那种「不报错、不显形、跑一天才卡」的 bug。
 */
export function attachedCardCount(): number {
  return mountedCards.size;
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
