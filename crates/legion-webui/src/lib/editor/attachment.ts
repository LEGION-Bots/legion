/**
 * 内联附件节点 —— markdown 里的 `![名](路径)` 渲染成卡片。
 *
 * ══════════════════════════════════════════════════════════════
 * ⭐ 核心判据：**md 是数据，卡片是渲染**
 * ══════════════════════════════════════════════════════════════
 * 编辑器里看到的是一张卡片，存盘存的是
 * `![合页总图.pdf](/Users/x/Desktop/合页总图.pdf)` —— 纯文本。
 * ⇒ **存储层 / IPC 契约 / db schema 一个字都不用改**。
 *
 * 用 `![]()`（图片语法）而不是 `[]()`（链接语法）的理由：
 *   · `![]()` 在 markdown 里本来就是 **inline 原子节点**，ProseMirror 天生支持
 *     ⇒ 卡片 / 光标穿越 / 整卡删除全部免费
 *   · `[]()` 是 **mark**（包在文字上的样式），做卡片很别扭
 * 代价：PDF 用 `![]()` 语义略歪，看起来像图片。
 * 跟 Obsidian 的 `![[file.pdf]]` 是同一个思路（表示**嵌入**）。
 *
 * 设计稿：docs/design/feature/rich-editor/v1-inline-attachment-input.html
 */

import { $nodeSchema, $view, $remark } from "@milkdown/kit/utils";
import { imageSchema } from "@milkdown/kit/preset/commonmark";
import { assetUrl } from "$lib/ipc";

/** 图片扩展名 —— 这些走 ProseMirror 内置 `image` 节点（缩略图） */
const IMAGE_EXT = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "ico"]);

/**
 * 判断一个 src 是不是图片。
 *
 * ⚠️ **必须认 data URL**（踩过）：`data:image/png;base64,...` 没有扩展名，
 * 只按扩展名判断会把它误判成文件卡片。
 */
export function isImagePath(p: string | null | undefined): boolean {
  const s = (p ?? "").trim();
  if (!s) return false;
  // data URL：看 MIME（`data:` 之后、`;` 或 `,` 之前）
  if (s.startsWith("data:")) {
    return s.slice(5).split(/[;,]/, 1)[0].startsWith("image/");
  }
  const clean = s.split(/[?#]/)[0];
  return IMAGE_EXT.has(clean.slice(clean.lastIndexOf(".") + 1).toLowerCase());
}

/**
 * 从路径里取文件名（`/a/b/c.pdf` → `c.pdf`）。
 * 兼 macOS / Windows 分隔符。
 */
export function baseName(path: string): string {
  const s = (path ?? "").trim();
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  return i >= 0 ? s.slice(i + 1) : s;
}

/** 从路径取扩展名（小写，不带点） */
export function extOf(path: string): string {
  const name = baseName(path);
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}

/**
 * 文件类型角标的配色。
 *
 * ⚠️ 这些是**数据不是样式** —— 表达「这是什么类型的文件」（PDF 红 / Excel 绿），
 * 跟主题色无关，深色模式下也不该变。
 * `check:tokens` 只查 `<style>` 块，写在 `<script>` 里的字符串不算样式
 * （脚本自己的判据：「<script>/模板里的字符串不算 —— 那是数据不是样式」）。
 * 所以这里刻意**不走 token**，走 token 反而是错的（主题切了文件类型色不该跟着切）。
 */
export const EXT_COLOR: Record<string, string> = {
  pdf: "#e0483f",
  dxf: "#3b7ddd",
  dwg: "#3b7ddd",
  doc: "#2b579a",
  docx: "#2b579a",
  xls: "#217346",
  xlsx: "#217346",
  csv: "#217346",
  ppt: "#d24726",
  pptx: "#d24726",
  zip: "#8a6d3b",
  json: "#c47c00",
  md: "#5a5a63",
  txt: "#6a6a72",
};

export type AttachmentAttrs = {
  /** 显示名（md 里的 alt） */
  name: string;
  /** 真实路径（md 里的 url）；插进去就是磁盘上的那个文件，不落盘不复制 */
  href: string;
  /** 可选的大小文字（如 `429.6K`）；空串 = 不显示 */
  size: string;
};

/**
 * `attachment` 节点：**inline + atom**。
 *
 * - `inline: true` ⇒ 能跟文字**混排同一行**（微信那个效果）
 * - `atom: true` ⇒ 内部不可编辑，删除以「整块」为粒度
 */
export const attachmentSchema = $nodeSchema("attachment", () => ({
  inline: true,
  group: "inline",
  atom: true,
  selectable: true,
  draggable: true,
  marks: "",
  attrs: {
    name: { default: "" },
    href: { default: "" },
    size: { default: "" },
  },
  parseDOM: [
    {
      tag: "span[data-attachment]",
      getAttrs: (dom) => {
        const el = dom as HTMLElement;
        return {
          name: el.getAttribute("data-name") || "",
          href: el.getAttribute("data-href") || "",
          size: el.getAttribute("data-size") || "",
        };
      },
    },
  ],
  toDOM: (node) => [
    "span",
    {
      "data-attachment": "",
      "data-name": node.attrs.name,
      "data-href": node.attrs.href,
      "data-size": node.attrs.size,
    },
  ],
  parseMarkdown: {
    // ⚠️ 只 match 已被 remark 改写好的 type —— 不要试图在这里跟内置 `image` 抢。
    //    见下方 remarkAttachment 的注释（P1）。
    match: (node) => node.type === "attachment",
    runner: (state, node, type) => {
      state.addNode(type, {
        name: (node.alt as string) || "",
        href: (node.url as string) || "",
        size: "",
      });
    },
  },
  toMarkdown: {
    match: (node) => node.type.name === "attachment",
    runner: (state, node) => {
      // 存回标准 markdown 图片语法
      state.addNode("image", undefined, undefined, {
        url: node.attrs.href,
        alt: node.attrs.name,
        title: "",
      });
    },
  },
}));

/**
 * ⭐ 坑 P1（实测）：**Milkdown 的 schema 匹配不看 `priority`**。
 *
 * transformer 的 `#matchTarget` 是 `Object.values(schema.nodes).find(...)` ——
 * 按 key 顺序取第一个匹配，`priority: 1000` 完全不生效。
 * ⇒ 想让自定义节点抢在内置 `image` 前面，在 schema 层注定失败。
 *
 * **正解：在 remark 层改 AST** —— 解析阶段就把非图片的 `image` 节点
 * 改写成 `attachment`，两个 schema 各 match 各的，不冲突。
 */
export const remarkAttachment = $remark("remark-attachment", () => () => (ast: unknown) => {
  const walk = (node: { type?: string; url?: string; children?: unknown[] } | null | undefined) => {
    if (!node || typeof node !== "object") return;
    if (node.type === "image" && !isImagePath(node.url)) {
      node.type = "attachment";
    }
    if (Array.isArray(node.children)) node.children.forEach((c) => walk(c as typeof node));
  };
  walk(ast as Parameters<typeof walk>[0]);
});

/**
 * ⭐ 造一张文件卡片（**唯一出口**）。
 *
 * 两处共用：
 *  · 输入框 —— `attachmentView`（ProseMirror NodeView）
 *  · 聊天气泡 —— `attachFileCards`（把渲染后的占位换成卡片）
 *
 * 判据：卡片长什么样只该有一个定义。两处各写一遍必然漂移
 * （「看起来像同一个控件，细节不一样」是最难查的一类不一致）。
 *
 * ## 图片类文件显示**缩略图**
 *
 * `png/jpg/...` 这类不再显示 `PNG` 文字角标，而是**真的把图缩小显示**
 * （用户一眼能认出是哪张图）。文件格式角标缩到**左下角**保住类型信息 ——
 * 光有缩略图分不清「这是原图还是预览稿」。
 *
 * ⚠️ 缩略图**加载失败**时退化成原来的文字角标（不能留破图，见 P7）。
 */
export function createAttachmentCard(opts: AttachmentAttrs): HTMLSpanElement {
  const { name, href, size } = opts;
  const ext = extOf(name || href);
  const color = EXT_COLOR[ext] ?? "#8b8b90";
  const isImage = isImagePath(href || name);

  const dom = document.createElement("span");
  dom.className = "lg-att";
  dom.setAttribute("data-attachment-card", "");
  dom.title = href;
  // `data-href` 给点击处理器用（气泡那边靠它调 openWithDefault）
  if (href) dom.setAttribute("data-href", href);

  /** 角标：图片缩到左下角，其他照旧占左边 */
  const makeBadge = () => {
    const ico = document.createElement("span");
    ico.className = "lg-att-ico";
    ico.style.background = color;
    ico.textContent = (ext.slice(0, 4) || "FILE").toUpperCase();
    return ico;
  };

  const meta = document.createElement("span");
  meta.className = "lg-att-meta";

  const nameEl = document.createElement("span");
  nameEl.className = "lg-att-name";
  nameEl.textContent = name || baseName(href) || "—";
  meta.appendChild(nameEl);

  if (size) {
    const sizeEl = document.createElement("span");
    sizeEl.className = "lg-att-size";
    sizeEl.textContent = size;
    meta.appendChild(sizeEl);
  }

  if (isImage) {
    // 缩略图主体 + 左下角格式角标
    const thumb = document.createElement("span");
    thumb.className = "lg-att-thumb";

    const img = document.createElement("img");
    img.className = "lg-att-thumb-img";
    img.alt = "";
    img.loading = "lazy";
    img.src = assetUrl(href);

    // ⭐ 悬停预览用（`attachCardPreview` 靠这个属性认「这张卡有得预览」）
    dom.setAttribute("data-preview-src", assetUrl(href));
    // ⚠️ 加载失败 ⇒ 退回文字角标（不留破图）
    img.onerror = () => {
      thumb.replaceWith(makeBadge());
    };
    thumb.appendChild(img);

    const badge = makeBadge();
    badge.classList.add("lg-att-ico-corner");
    thumb.appendChild(badge);

    dom.append(thumb, meta);
    return dom;
  }

  dom.append(makeBadge(), meta);
  return dom;
}

/**
 * 输入框里的附件节点（ProseMirror NodeView）。
 *
 * ⚠️ NodeView 只负责**把节点交出去的 DOM 还回来**；卡片本身长什么样
 * 由 `createAttachmentCard` 决定（跟气泡共用）。
 */
export const attachmentView = $view(attachmentSchema.node, () => (node) => ({
  dom: createAttachmentCard(node.attrs as AttachmentAttrs),
}));

/**
 * ⭐ 输入框里的**图片节点渲染** —— 与内置 `image` 的唯一区别：
 * **显示时把裸路径转成 `asset://` URL**。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么必须补这一层（2026-11-10 真机踩到，用户报「permission denied」）
 * ══════════════════════════════════════════════════════════════
 * Milkdown 内置 `image` 节点的 `toDOM` 就是 `<img src="裸路径">`。
 * webview 会把它当 **http 相对路径**去请求（dev 下 =
 * `http://localhost:1420/var/folders/.../legion-paste-xxx.png`）
 * ⇒ **vite 拒绝访问项目目录外的文件** ⇒ 403 `permission denied`
 * ⇒ 图显示不出来。
 *
 * 症状极具欺骗性：
 * · **发出去的消息气泡里能正常显示**（气泡走 `render-bubble.ts`，那里
 *   早就过了 `assetUrl()`，2026-10-31 t1 真机踩出来过同一个坑）
 * · **只有输入框里不行** —— 同一个文件两种表现，人就容易往
 *   「签名 / 权限 / 沙箱」上猜，其实是渲染路径没转协议。
 *
 * 之前一直没暴露：`pickFiles` 是死的、粘贴也只是插文本 ⇒
 * **输入框里从来没真正出现过图片**，这条路是新的。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 只改「显示」，不改「存储」
 * ══════════════════════════════════════════════════════════════
 * `node.attrs.src` **必须保持裸路径** —— 它会被 `toMarkdown` 写成 md，
 * agent 要按真实路径去读那个文件。塞 `asset://` 进去存盘就坏了
 * （存盘的是 legion 内部协议，换台机器 / 换 agent 读都打不开）。
 *
 * ⇒ 裸路径留在 `data-raw-src` 上 —— 它同时是**失效判据的钥匙**：
 * `makeBrokenImage` 比的是 `node.attrs.src`，而 `onImgError` 只能从 DOM
 * 读到**显示值**（asset URL）。不对齐的话，图真的失效时占位根本不会出现。
 */
export const imageView = $view(imageSchema.node, () => (node) => {
  const img = document.createElement("img");

  /** 把一份 attrs 画到 img 上（初次创建 与 update 共用） */
  const paint = (attrs: { src?: string; alt?: string; title?: string }) => {
    const raw = (attrs.src as string) ?? "";
    // ⚠️ 先写 data-raw-src：它是「这个节点是哪个文件」的真相
    img.setAttribute("data-raw-src", raw);
    // 再看显示值 —— assetUrl 在非 Tauri 环境（快通道）是恒等变换，不影响测试
    img.src = assetUrl(raw);
    img.alt = (attrs.alt as string) ?? "";
    img.title = (attrs.title as string) ?? "";
  };

  paint(node.attrs as { src?: string; alt?: string; title?: string });
  img.draggable = true;

  return {
    dom: img,
    /**
     * 属性变了（换图 / 改 alt）—— **改属性，不换元素**。
     *
     * ⚠️ 不能 `dom.replaceWith(新img)`：ProseMirror 记着旧 `dom` 的引用，
     * 换了之后它往一个**已脱离文档**的幽灵节点上写东西（静默无效）。
     */
    update(next) {
      if (next.type !== node.type) return false;
      paint(next.attrs as { src?: string; alt?: string; title?: string });
      return true;
    },
    /** 图片内部没有可编辑内容 —— DOM 变化（src 加载态等）不归 PM 管 */
    ignoreMutation: () => true,
  };
});
