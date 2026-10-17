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
/** markdown 原文（`kind === "md"` 时有值；由 MarkdownView 渲染）。 */
let markdown = $state<string | null>(null);
/** 面板是否可见。 */
let visible = $state(false);
/** 状态提示（写标注成功 / 失败）。 */
let status = $state<{ text: string; error: boolean } | null>(null);
/** 正在忙（写标注时禁用交互）。 */
let busy = $state(false);

export const documentStore = {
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
  /** markdown 原文；`null` = 当前不是 markdown。 */
  get markdown() {
    return markdown;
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
  async loadExternal(path: string): Promise<void> {
    status = null;
    busy = true;
    external = null;
    try {
      const meta = await ipc.call("docInfo", { path });
      info = meta;
      original = path;
      editing = path; // 服务端已经保证这是副本（PDF）
      visible = true;

      if (meta.kind === "md") {
        // markdown：拿原文（UTF-8 文本），交给 MarkdownView 渲染
        const raw = await ipc.call("readDocFile", { path });
        bytes = toArrayBuffer(raw);
        markdown = new TextDecoder("utf-8").decode(bytes);
        annotations = [];
        return;
      }

      // PDF（或未知）：拿字节给 pdf.js
      bytes = null;
      const raw = await ipc.call("readDocFile", { path });
      bytes = toArrayBuffer(raw);
      if (bytes.byteLength === 0) throw new Error(t().docViewer.emptyFile);

      annotations = await ipc.call("readDocAnnotations", { path });
      markdown = null;
    } catch (e) {
      setStatus(t().docViewer.openFailed(errText(e)), true);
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
      // | 返回的 mode | 为什么在这边 | 前端做什么 |
      // |---|---|---|
      // | `inline` | PDF 要标注，得控制写入时机 | 打开内置 viewer |
      // | `external` | HTML 报告的价值在样式 | 提示"已在 XX 里打开" |
      //
      // ⚠️ 前端**不做判断** —— 判断在 core，因为 agent 调 tool 不经过前端。
      //    （之前前端先问 `showMode` 再分流，导致 agent 那条路是断的。）
      const r = await ipc.call("showDoc", { path });

      if (r.mode === "external") {
        // 外部窗口：清掉内置 viewer 的状态（否则会留着上一份 PDF 的残留）
        info = null;
        bytes = null;
        editing = null;
        original = null;
        annotations = [];
        visible = false;

        external = r.external ?? null;
        // 兜底名：理论上 external 一定在（mode=external 就是它开的），
        // 但契约里它是可选的 ⇒ 给个不依赖具体浏览器的说法，别写死 "Edge"。
        const browserName = r.external?.browser.name ?? t().docViewer.someBrowser;
        setStatus(t().docViewer.openedExternal(browserName));
        return;
      }

      // inline：开副本 → 读副本字节给 pdf.js
      //
      // ⚠️ **必须先把 `bytes` 清成 null，再设 `info`**（2026-10-17 实测的 bug）。
      //
      // 顺序错了会出这个：`info.path` 先变成 B ⇒ DocViewer 的 effect 立刻触发，
      // 但 `bytes` 还是 A 的（旧的）⇒ 用 A 的字节建页面；
      // 之后 B 的 bytes 到了，可 `lastPath` 已经是 B ⇒ **不再重建**
      // ⇒ 标题显示 B、内容还是 A。用户看到的就是"打开了但内容没变"。
      //
      // 清成 null 之后：effect 看到 bytes 为空会跳过（也不更新 lastPath），
      // 等新 bytes 到位再一次性建 —— 数据和标题永远同步。
      bytes = null;
      visible = false;

      editing = r.editing ?? null;
      original = r.original;
      info = {
        path: r.editing ?? r.original,
        name: r.original.split("/").pop() || "document",
        pages: r.pages ?? 0,
        size: 0,
      };
      annotations = r.annotations;

      if (!r.editing) {
        throw new Error(t().docViewer.emptyFile);
      }
      const raw = await ipc.call("readDocFile", { path: r.editing });
      bytes = toArrayBuffer(raw);
      if (bytes.byteLength === 0) {
        throw new Error(t().docViewer.emptyFile);
      }
      visible = true;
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

/**
 * 把「文件字节」归一到 `ArrayBuffer`（pdf.js 能吃）。
 *
 * 三种可能的形状：
 * - `ArrayBuffer`（Tauri 2 的 `ipc::Response` 走这条）
 * - `Uint8Array`（mock 夹具给的）
 * - 普通数组（不应出现，但防一手 —— 静默崩比报错更难查）
 */
function toArrayBuffer(raw: unknown): ArrayBuffer {
  if (raw instanceof ArrayBuffer) return raw;
  if (raw instanceof Uint8Array) {
    // ⚠️ 必须 slice：直接取 buffer 可能带上整个底层池子的多余字节
    return raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.byteLength) as ArrayBuffer;
  }
  if (Array.isArray(raw)) return new Uint8Array(raw).buffer as ArrayBuffer;
  // i18n-exempt: 内部断言 —— 正常路径不该走到这里（走到了说明 IPC 契约被破坏，
  //   这是给开发者看的诊断，不是给用户看的文案）
  throw new Error(`文件字节形状不认识：${Object.prototype.toString.call(raw)}`);
}
