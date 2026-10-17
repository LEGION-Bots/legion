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

import type { DocAnnotation, DocInfo, NewHighlight } from "../ipc/contract";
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
      bytes = await ipc.call("readDocFile", { path: r.editing });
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
