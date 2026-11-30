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
import { mount, unmount } from "svelte";
import { assetUrl } from "$lib/ipc";
import AttachmentCard from "./AttachmentCard.svelte";

/**
 * 纯数据部分（判图片 / 取名字 / 取扩展名 / 配色）—— 拆去 `attachment-meta.ts`。
 *
 * ⚠️ 这里 **re-export** 是为了不打断现有调用方（测试和 `img-fallback.ts`
 * 一直从本文件 import 它们）。新代码请直接从 `attachment-meta` 拿。
 */
export { EXT_COLOR, baseName, extOf, isImagePath } from "./attachment-meta";
import { baseName, extOf, isImagePath } from "./attachment-meta";

export type AttachmentAttrs = {
  /** 显示名（md 里的 alt） */
  name: string;
  /** 真实路径（md 里的 url）；插进去就是磁盘上的那个文件，不落盘不复制 */
  href: string;
  /** 可选的大小文字（如 `429.6K`）；空串 = 不显示 */
  size: string;
  /**
   * 这张卡**能不能点**（#680）。默认 `false`。
   *
   * ⚠️ 不是「样式开关」，是**语义开关**：它决定要不要渲染 shadcn 的
   * `Attachment.Trigger`（一个铺满整卡的真 `<button>`）。
   *
   * | 调用方 | 值 | 因为 |
   * |---|---|---|
   * | 气泡（`attachFileCards`） | `true` | 外面挂了 `attachCardClick` → `openWithDefault` |
   * | 输入框（`attachmentView`） | `false` | 没有任何点击处理 |
   *
   * 输入框里给 `true` = 光标变手、键盘能聚焦、**点了什么都不发生**——
   * 那比「看不出能点」更糟：一个不报错的谎。
   */
  interactive?: boolean;
  /**
   * 副标题里那行**路径**（#1285）。不传 = 老行为（只显示类型）。
   *
   * 给的是**缩短后的**显示值（`out/x.dmg`），完整路径仍然进 `title`
   * （`AttachmentCard` 的 `title={href}`）——卡片只有 250px 宽，
   * 90 个字符的绝对路径塞不进去，塞进去也是把名字挤没了。
   */
  caption?: string;
  /**
   * 右键菜单的两个**需要 IPC** 的动作（#1285）。不传 = 不挂菜单。
   *
   * ⚠️「复制路径」**不在这里** —— 它是纯前端（`copyText`），组件自己做完就完了。
   * 把不需要 IPC 的东西也变成回调，只会让每个调用方都得写一遍同一份实现。
   *
   * 为什么不由组件直接调 IPC：输入框、文档阅读面用的是**同一个组件**，
   * 而那里不该出现「在文件夹中显示」（它们是编辑对象 / 没有 ipc 的只读面）。
   */
  menu?: AttachmentMenu;
};

/**
 * 文件卡右键菜单的两个动作（#1285）。
 *
 * 两个**都是 IPC**，而且**都是“失败要让用户看见”**的 —— 所以实现在调用方
 * （`MarkdownBody` 已经有一份 `openWithDefault` 的错误处理，复用同一份）。
 */
export type AttachmentMenu = {
  onOpen: (path: string) => void | Promise<void>;
  onReveal: (path: string) => void | Promise<void>;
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
/**
 * 建一张附件卡 —— ⭐ **返回 DOM 和销毁函数**（#558）。
 *
 * ## 为什么不再是「返回一个元素」
 *
 * 卡片现在是 **Svelte 组件**（`AttachmentCard.svelte`，包 shadcn Attachment），
 * 而 Svelte 组件一旦被 `mount()` 就有生命周期 —— **不 `unmount()` 就泄漏**。
 *
 * ## 泄漏是实测过的，不是推测
 *
 * 探针页（真 `mount()` + 真组件 + 真 innerHTML 替换）量出来：
 *
 * | 做法 | 20 帧后的实例数 |
 * |---|---|
 * | 只 mount，不管旧的 | **57**（DOM 里只有 3 个，每帧涨 3） |
 * | 谁不在树上就卸谁 | **3**（每帧序列 `3,3,3,…`） |
 *
 * ⇒ **调用方必须**把 `destroy` 接进自己的生命周期：
 *
 * | 消费者 | 怎么接 |
 * |---|---|
 * | 输入框（NodeView） | 接进 NodeView 的 `destroy()` |
 * | 气泡（`attachFileCards`） | 登记起来，sweep 时卸掉「宿主已脱离文档」的 |
 *
 * ⚠️ **别在这里偷偷不管** —— 那正是 57 那个数字。
 *
 * ## 三个 data 属性是外部契约（组件内部挂了，改名要同步改调用方）
 *
 * · `data-attachment-card` —— `attachCardClick` / `attachCardPreview` 的委托锚点
 * · `data-href` —— **裸路径**（不是 `asset://`）
 * · `data-preview-src` —— 只有图片卡有
 */
export function attachmentCard(opts: AttachmentAttrs): {
  el: HTMLElement;
  destroy: () => void;
} {
  const host = document.createElement("span");
  /**
   * ⚠️ `display: contents` 让这个壳**不参与布局** ——
   * 它只是 mount 的落点，卡片自己的盒子由里面的 shadcn 组件负责。
   * 不加的话会多出一个行内盒子，卡片高度跟周围对不齐。
   */
  host.style.display = "contents";

  const inst = mount(AttachmentCard, {
    target: host,
    props: {
      name: opts.name,
      href: opts.href,
      size: opts.size,
      interactive: opts.interactive ?? false,
      caption: opts.caption ?? "",
      menu: opts.menu,
    },
  });

  return { el: host, destroy: () => unmount(inst) };
}

/**
 * 输入框里的附件节点（ProseMirror NodeView）。
 *
 * ⚠️ NodeView 只负责**把节点交出去的 DOM 还回来**；卡片本身长什么样
 * 由 `AttachmentCard` 决定（跟气泡同一个组件）。
 *
 * ## ⚠️⚠️ `destroy` 不是可选的
 *
 * 卡片是 `mount()` 出来的 Svelte 组件。ProseMirror 把节点删掉时
 * **只会把 DOM 摘走，不会通知 Svelte** —— 不接这个钩子就是纯泄漏。
 *
 * 实测：只 mount 不 unmount，20 帧后 57 个实例活着（DOM 里只有 3 个）。
 */
export const attachmentView = $view(attachmentSchema.node, () => (node) => {
  const card = attachmentCard(node.attrs as AttachmentAttrs);
  return {
    dom: card.el,
    /** ProseMirror 把节点删了 ⇒ 把 Svelte 实例也收掉 */
    destroy: card.destroy,
  };
});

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
