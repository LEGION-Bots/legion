/**
 * 「文件字节」的形状归一 —— 一份实现，两个用户。
 *
 * | 用户 | 要形状 |
 * |---|---|
 * | `document/store.svelte.ts`（PDF） | `ArrayBuffer`（pdf.js 吃这个） |
 * | `document/html.ts` 那边的 HTML 预览 | 文本（`TextDecoder` 解一次） |
 *
 * ## 为什么三种形状
 *
 * - `ArrayBuffer`：Tauri 2 的 `ipc::Response`（二进制通道）走这条 —— **生产路径**
 * - `Uint8Array`：mock 夹具 / 别的适配器给的
 * - 普通数组：不该出现，但静默崩比报错更难查，防一手
 *
 * ⚠️ `Uint8Array` 那条**必须 slice**：直接取 `.buffer` 会把整个底层池子
 * （buffer pool）的冗余字节一起带上 —— 表现为「解出来的文本末尾全是垃圾」。
 */

export function toArrayBuffer(raw: unknown): ArrayBuffer {
  if (raw instanceof ArrayBuffer) return raw;
  if (raw instanceof Uint8Array) {
    return raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.byteLength) as ArrayBuffer;
  }
  if (Array.isArray(raw)) return new Uint8Array(raw).buffer as ArrayBuffer;
  // i18n-exempt: 内部断言 —— 正常路径不该走到这里（走到了说明 IPC 契约被破坏，
  //   这是给开发者看的诊断，不是给用户看的文案）
  throw new Error(`文件字节形状不认识：${Object.prototype.toString.call(raw)}`);
}

/** 字节 ⇒ UTF-8 文本（HTML / markdown 用）。 */
export function toUtf8Text(raw: unknown): string {
  return new TextDecoder("utf-8").decode(toArrayBuffer(raw));
}
