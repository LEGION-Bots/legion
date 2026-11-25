/**
 * ⭐ 文档域的**状态**（`legion_show` 的界面这一面）。
 *
 * ## 分层（AGENTS.md §2.3）
 *
 * | 层 | 在哪 | 怎么测 |
 * |---|---|---|
 * | 坐标换算 / 选区判定 | `document/geometry.ts`（纯函数） | vitest |
 * | 状态接线 | 本文件（`.svelte.ts`，runes） | 通过纯函数间接覆盖 |
 * | 渲染 | `components/DocViewer.svelte` | 快通道 CDP |
 *
 * ## ⚠️ 这里没有「一份文档的列表」
 *
 * `legion_show` 一次只展示**一份**文档（要换就再调一次）。
 * 多份并排是**没验证过的需求**，等有人真需要再说 —— 别提前造。
 */

import type { DocAnnotation, DocInfo, NewHighlight, OpenedBrowser } from "../ipc/contract";
import type { LoadedDoc, ViewerLoader } from "./viewer-registry";
import { ipc } from "../ipc";
import { t } from "../i18n/index.svelte";

/** 当前展示的文档（`null` = 没在展示）。 */
let info = $state<DocInfo | null>(null);
/** 它的标注（从**文件里**读的，不是我们自己记的）。 */
let annotations = $state<DocAnnotation[]>([]);
/** PDF 原始字节（给 pdf.js；只在打开时读一次，读的是**副本**）。 */
let bytes = $state<ArrayBuffer | null>(null);
/**
 * ⭐ **该读写的那份**（副本路径）。
 *
 * 原件永不被改动；用户要留标注，自己另存为。
 * 所有写操作（标高亮）都落在这条路径上。
 */
let editing = $state<string | null>(null);
/** 用户的原件（只用来显示"这是从哪来的"，不读写）。 */
let original = $state<string | null>(null);
/**
 * 最近一次打开的**外部浏览器窗口**（HTML 报告走这条）。
 *
 * ⚠️ 我们**不管它的生命周期** —— 用户自己关，或者下次打开时换一个。
 * 这里只留着信息（浏览器名 / CDP 端口），方便界面提示"已经在 Edge 里打开了"。
 */
let external = $state<OpenedBrowser | null>(null);
/**
 * 解码好的**文本**（markdown 源码 / 纯文本 / HTML 源码由它来）。
 *
 * ⚠️ 2026-11-25 改名（原 `markdown`）：它现在喂三档（markdown / plainText /
 * sandboxedHtml），叫 `markdown` 就是「名字说了不存在的限制」—— 下一档要文本时
 * 会以为得再加一个字段。**一份数据一个格子**。
 */
let text = $state<string | null>(null);
/** 面板是否可见。 */
let visible = $state(false);
/** 状态提示（写标注成功 / 失败）。 */
let status = $state<{ text: string; error: boolean } | null>(null);
/** 正在忙（写标注时禁用交互）。 */
let busy = $state(false);

/**
 * ⭐ **「把这一份摆到右栏」的出口** —— 由 `App.svelte` 启动时绑一次。
 *
 * ## 为什么是回调，不是 `import { wb }`
 *
 * `document` 域管「文件内容与标注」，`workbench` 域管「tab / 右栏布局」。
 * 让本模块直接拿 workbench store 有两个代价：
 *
 * | 问题 | 具体后果 |
 * |---|---|
 * | 单向依赖被破 | 两个域互引，拆分 / 单测都得拖另一域进来 |
 * | **`wb` 不是模块级单例** | 它是 `createWorkbenchStore()` 造出来的（测试可造两份），本模块 import 不到“当前那一份” |
 *
 * 所以方向反过来：workbench 那边把「怎么开」交给本模块（同 `wire.ts` 的 deps 套路）。
 *
 * ## ⚠️ 没绑时的行为
 *
 * 不静默、也不崩：不调，但 `show()` 仍返回已拿到的那份、并在 console 留一条 warn。
 * 「agent 说打开了、屏幕上什么都没有」已经够难查了，不能再多个静默分支。
 */
let dockOpener: ((path: string, editing: string | null) => void) | null = null;

export const documentStore = {
  /**
   * 把「这份摆到右栏」这件外部的事绑进来（由 `App.svelte` 启动时调一次）。
   *
   * ⚠️ 第二个参数是**可写件**（PDF 的副本）—— 原样传，`null` = 这份不能标注。
   */
  bindDockOpener(fn: (path: string, editing: string | null) => void): void {
    dockOpener = fn;
  },
  get info() {
    return info;
  },
  get annotations() {
    return annotations;
  },
  get bytes() {
    return bytes;
  },
  /** ⭐ 该读写的那份（副本）。`null` = 没在展示。 */
  get editing() {
    return editing;
  },
  /** 用户的原件（不读写，只为显示来源）。 */
  get original() {
    return original;
  },
  /** 最近打开的外部浏览器窗口（HTML 报告）；`null` = 没开过。 */
  get external() {
    return external;
  },
  /** 文本（markdown / 纯文本 / HTML 源码）；`null` = 当前这一档不需要文本。 */
  get text() {
    return text;
  },
  get visible() {
    return visible;
  },
  get status() {
    return status;
  },
  get busy() {
    return busy;
  },

  /**
   * ⭐ 打开一份文档给用户看（= `legion_show({path})` 的界面落点）。
   *
   * 三件事：读信息 → 读字节（给 pdf.js）→ 读标注（给侧栏）。
   * ⚠️ 字节只在**打开时读一次**；之后刷新标注不再碰文件字节。
   */
  /**
   * ⭐ **外部 viewer 的入口**：把一份文档直接加载出来显示。
   *
   * ## 跟 `show()` 的区别
   *
   * | | `show()` | `loadExternal()` |
   * |---|---|---|
   * | 谁调 | Tauri 里的界面（人点工具卡）/ agent 的 tool | **外部 viewer 页面自己** |
   * | 干什么 | 决策 + 开浏览器窗口 + 开副本 | **只加载**（路径已经是服务端给好的副本） |
   *
   * ⚠️ 外部 viewer 里**不能**调 `show()` —— 那会又开一个新窗口（无限套娃）。
   */
  async loadExternal(
    /**
     * ⭐ 这份文件的元信息（**调用方已经问过了**）。
     *
     * ⚠️ **不在这里再问一次 `docInfo`**：调用方要 `kind` 才能选组件，它必然先问过。
     * 两边各问一次只是多花一次 IPC —— 但那是「同一件事问两遍」的雏形，
     * 将来 `docInfo` 多带一个字段（比如 md 的 `baseDir`）就会当场变成两个真相源。
     */
    meta: DocInfo,
    /**
     * ⭐ **该读写的那份**。`null` = 这份不能标注（html / md / 图片…）。
     *
     * ⚠️ 没有默认值，故意的。以前这里写的是 `editing = path`，注释
     * 「服务端已经保证这是副本」—— 那句话只对外部窗口成立。右栏传原件进来
     * 就会把标注写进用户文件（#943 那个 P0 换条路重演）。
     * 给个默认值就等于把那个错误变成「沉默的默认行为」。
     */
    editingPath: string | null,
    /**
     * ⭐ **怎么取数据** —— 由 `viewer-registry` 那张表给（`entry.load`）。
     * `null` = 这一档什么都不读（`unsupported`：连字节都不需要）。
     *
     * ## 为什么不在这里 `if (kind === …)`
     *
     * 这里原来有一段 `if (meta.kind === "markdown") … else …` 的取数分支，
     * 那是「同一件事散成多处」的**最后一处**：加一档就得来这儿加一个 `if`，
     * 忘一处就是静默错（拿字节去解码、或者拿文本去喂 pdf.js，都不报错）。
     *
     * 现在「要读什么」写在表里，每档一行（`#918` 第 3 步）。
     */
    load: ViewerLoader | null,
  ): Promise<void> {
    status = null;
    busy = true;
    external = null;
    try {
      info = meta;
      original = meta.path;
      editing = editingPath;
      // ⚠️ **先清三格再读**：不清的话，换到新一份的空档里 `ready()` 会拿着
      //    **上一份**的 `bytes` / `text` 返回 `true`，组件就会把上一份的内容
      //    画在新文件名下面 —— 看着像坏了，其实是数据串了。
      bytes = null;
      text = null;
      annotations = [];
      visible = true;

      const got: LoadedDoc = load ? await load(meta.path) : {};
      bytes = got.bytes ?? null;
      text = got.text ?? null;
      annotations = got.annotations ?? [];
    } catch (e) {
      // ⭐ **抛出去**：调用方要能区分「读失败了」和「还没读完」——
      //   不抛的话右栏只能显示 forever-loading，用户以为卡了。
      //   `status` 也留着：外部窗口（`ViewerApp`）只有它这一条显示通道。
      setStatus(t().docViewer.openFailed(errText(e)), true);
      throw e;
    } finally {
      busy = false;
    }
  },

  async show(path: string): Promise<void> {
    status = null;
    busy = true;
    try {
      // ⭐ 一条命令，**决策在 Rust**（`legion_core::document::show`）。
      //
      // ⚠️ 前端**不做判断** —— 判断在 core，因为 agent 调 tool 不经过前端。
      //    （之前前端先问 `showMode` 再分流，导致 agent 那条路是断的。）
      //
      // 现在 core 一律回 `external`（PDF / md 都交给外部 browser 里的 viewer）。
      // 前端只做一件事：把"已在 XX 里打开"告诉用户。
      const r = await ipc.call("showDoc", { path });

      // ⭐ **一律右栏**（#914 ①）。core 的 `show_in` 现在只回 `inline` / `embedded`，
      // `external` 那条路留给「用户自己点按钮」（本 issue ②）。
      //
      // ## 为什么这里只是「把内容交给 docApp」、不自己渲染
      //
      // 右栏那个 tab 由 `workbench` 管、渲染由 `DocApp` 管。
      // 这个 store 只负责**文件内容与标注**（`info` / `bytes` / `annotations`）。
      // 让它去开 tab 就是「一个 store 管两件事」。
      //
      // ⚠️ 以前这里遇到非 external 是**抛错**（`inlineGone`）——
      //    那是因为当时主界面确实没有内置 viewer。现在右栏有了，
      //    继续抛错就是「agent 说已打开、用户屏幕上什么都没有」。
      if (r.mode !== "external") {
        // 清掉上一份的残留（这几格是给工具卡 debug 面板看的；
        // 右栏那份自己会重新读，两边不共用这几个字段）
        info = null;
        bytes = null;
        text = null;
        editing = null;
        original = null;
        annotations = [];
        visible = false;
        external = null;

        // ⭐ **副本路径原样交下去**。`r.editing` 由 core 的 `show_inline` 给
        // （PDF 才有）。这里**不许**退化成 `r.original` —— 那就是写原件。
        if (dockOpener) dockOpener(r.original, r.editing ?? null);
        else {
          // 没绑 = 启动顺序出了问题（或单测里没装 UI）。留痕，不假装成功。
          console.warn("[doc] 右栏出口未绑定，这份没有地方显示：", r.original);
        }
        setStatus(t().docViewer.openedInDock);
        return;
      }

      // ── 外部窗口：表里已经没有任何类型走这里了，留着给「用户点按钮」 ──
      // 清掉上一份文档的残留状态（`editing` 还给工具卡的 debug 面板用；
      // 留着旧值会显示上一次的副本路径）。
      info = null;
      bytes = null;
      text = null;
      editing = null;
      original = null;
      annotations = [];
      visible = false;

      external = r.external ?? null;
      // 兜底名：理论上 external 一定在（mode=external 就是它开的），
      // 但契约里它是可选的 ⇒ 给个不依赖具体浏览器的说法，别写死 "Edge"。
      const browserName = r.external?.browser.name ?? t().docViewer.someBrowser;
      setStatus(t().docViewer.openedExternal(browserName));
    } catch (e) {
      setStatus(t().docViewer.openFailed(errText(e)), true);
    } finally {
      busy = false;
    }
  },

  /** 重读标注（用户在别处标过 / agent 标过之后刷新用）。 */
  async refreshAnnotations(): Promise<void> {
    if (!editing) return;
    try {
      annotations = await ipc.call("readDocAnnotations", { path: editing });
    } catch (e) {
      setStatus(t().docViewer.refreshFailed(errText(e)), true);
    }
  },

  /**
   * 给用户标一段（= `legion_show({path, highlight})`）。
   *
   * ⚠️ 写入会**改文件**（存成 PDF 标准标注）。
   * 返回的 `true/false` 让界面决定要不要清选区。
   */
  async addHighlight(hl: NewHighlight): Promise<boolean> {
    // ⚠️ 写到 **editing**（副本），不是原件
    if (!editing) return false;
    busy = true;
    try {
      annotations = await ipc.call("addDocHighlight", {
        path: editing,
        highlight: hl,
      });
      // ⚠️ 一次 `addHighlight` = **一条**标注（跨行也是），`rects.length` 是**段数**
      //    （跨了几行），不是"写了几条"。文案别把它说成"处"（2026-10-18 改）。
      setStatus(t().docViewer.written(hl.rects.length));
      return true;
    } catch (e) {
      setStatus(t().docViewer.writeFailed(errText(e)), true);
      return false;
    } finally {
      busy = false;
    }
  },

  close(): void {
    visible = false;
    info = null;
    annotations = [];
    bytes = null;
    editing = null;
    original = null;
    external = null;
    status = null;
  },
};

function setStatus(text: string, error = false) {
  status = { text, error };
  // 4 秒后自动消失（只消失"没被替换掉"的那条）
  const mine = text;
  setTimeout(() => {
    if (status?.text === mine) status = null;
  }, 4000);
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}
