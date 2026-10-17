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
  async show(path: string): Promise<void> {
    status = null;
    busy = true;
    try {
      // ⭐ 第零步：这个文件该走内置 viewer 还是外部浏览器窗口？
      //
      // | 类型 | 走哪 | 为什么 |
      // |---|---|---|
      // | PDF  | 内置 viewer | 要标注，得我们自己控制写入时机 |
      // | HTML | 外部 --app 窗口 | 报告的价值就在样式，塞进 iframe 显示不出该有的样子 |
      //
      // ⚠️ 判断在 Rust（`document::show_mode_for`，有单测），
      //    前端只按结果分流 —— 规则写一处，两个入口（人/agent）共用。
      const mode = await ipc.call("showMode", { path });
      if (mode === "external") {
        // ⚠️ 先清掉内置 viewer 的状态 ——
        //    否则"刚看完 PDF、再开一份 HTML 报告"时，viewer 会留着上一份 PDF 的残留
        //    （info/bytes 还在），用户会看到两个东西同时"打开着"。
        info = null;
        bytes = null;
        editing = null;
        original = null;
        annotations = [];
        visible = false;

        const opened = await ipc.call("openExternal", { path });
        external = opened;
        setStatus(t().docViewer.openedExternal(opened.browser.name));
        return; // 外部窗口，不用内置 viewer
      }

      // ⭐ 第一步：开副本。Rust 侧决定 editing（原件永不被改），并记进进程内状态。
      const r = await ipc.call("showDoc", { path });
      editing = r.editing;
      original = r.original;
      info = {
        path: r.editing,
        name: r.original.split("/").pop() || r.editing.split("/").pop() || "document",
        pages: r.pages,
        size: 0,
      };
      annotations = r.annotations;

      // 第二步：读**副本**的字节给 pdf.js（原件那份不碰）
      //
      // ⚠️ 这里做一次**类型归一化**：设计上 Tauri 的 `ipc::Response` 会把
      //    `Vec<u8>` 以 `ArrayBuffer` 送到前端（已核 tauri 源码：
      //    `Vec<u8> → InvokeResponseBody::Raw → ArrayBuffer`），
      //    但 mock 那边给的是 `Uint8Array`。两种都认，免得将来某一侧改了形状就静默崩。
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
