/**
 * ⭐ 文档夹具（`legion_show` 的 mock 数据）。
 *
 * ⚠️ **为什么 mock 要内嵌一份真 PDF**：浏览器里没有文件 IO，
 * 而 viewer 的核心验证是「**pdf.js 能不能把这份东西渲染出来、文字层能不能选**」——
 * 不给真 PDF 就没法验。所以这里塞一份 3 页的最小 PDF（2.9KB）。
 *
 * ⇒ 它验的是 **UI 跑得通**；验不了「Rust 读写 PDF 对不对」—— 那必须慢通道。
 * （判据 AGENTS.md §2.1：一条命令能到达 + 每次结果一样。）
 */

/** 3 页最小 PDF（每页一行英文），base64 内嵌。 */
const PDF_BASE64 =
  "JVBERi0xLjcKJcK1wrYKCjEgMCBvYmoKPDwvVHlwZS9DYXRhbG9nL1BhZ2VzIDIgMCBSPj4KZW5kb2JqCgoyIDAgb2JqCjw8L1R5" +
  "cGUvUGFnZXMvQ291bnQgMy9LaWRzWzQgMCBSIDEwIDAgUiAxNSAwIFJdPj4KZW5kb2JqCgozIDAgb2JqCjw8L0ZvbnQ8PC9oZWx2" +
  "IDUgMCBSPj4+PgplbmRvYmoKCjQgMCBvYmoKPDwvVHlwZS9QYWdlL01lZGlhQm94WzAgMCA1OTUgODQyXS9Sb3RhdGUgMC9SZXNv" +
  "dXJjZXMgMyAwIFIvUGFyZW50IDIgMCBSL0NvbnRlbnRzWzYgMCBSIDcgMCBSIDggMCBSXT4+CmVuZG9iagoKNSAwIG9iago8PC9U" +
  "eXBlL0ZvbnQvU3VidHlwZS9UeXBlMS9CYXNlRm9udC9IZWx2ZXRpY2EvRW5jb2RpbmcvV2luQW5zaUVuY29kaW5nPj4KZW5kb2Jq" +
  "Cgo2IDAgb2JqCjw8L0xlbmd0aCAxMDIvRmlsdGVyL0ZsYXRlRGVjb2RlPj4Kc3RyZWFtCnjaFYsxCoRQDET7nCI3MIn+CcJiIdhs" +
  "J6QTG/XLFruFjec3yxTzeMzQRWOQsmSU3dg74/hR86nfmxUcJy8v7Chw9DhRTXBkt9iSuj95SVNQ8yp2mLhAc11MWh3WeNMUNNMD" +
  "DtEYbgplbmRzdHJlYW0KZW5kb2JqCgo3IDAgb2JqCjw8L0xlbmd0aCAxMzAvRmlsdGVyL0ZsYXRlRGVjb2RlPj4Kc3RyZWFtCnja" +
  "LYyxDgIxDEP3fEX+gMZt456EGJBY2JC6IRbgKgYYWPh+cnCyEtnRc+Qt+y6mKWRKKA3aX7J5zM+Pmmkfet7W4s0nZqR1W4yHbyys" +
  "hNdfHgQSF/afjZklXI6L+RyqfkNCc0RnkMxelw5GUHcfQV5XV+LHhHl36Uc5dDnJF1apJfcKZW5kc3RyZWFtCmVuZG9iagoKOCAw" +
  "IG9iago8PC9MZW5ndGggMTE1L0ZpbHRlci9GbGF0ZURlY29kZT4+CnN0cmVhbQp42h1LuwoCMRDs9yv2Dy67l8xcQK44sLET0omN" +
  "mmChhY3f754MDPOUj2xNTFPAlK6oru0t07O/vmqmbejlkIHKhZmFjuIJwKB7Ysby9w8MzLiFMmQY96bsi8gRfEcBUcP1MjjHa5De" +
  "12s7ybHJWX4LkB7rCmVuZHN0cmVhbQplbmRvYmoKCjkgMCBvYmoKPDwvRm9udDw8L2hlbHYgNSAwIFI+Pj4+CmVuZG9iagoKMTAg" +
  "MCBvYmoKPDwvVHlwZS9QYWdlL01lZGlhQm94WzAgMCA1OTUgODQyXS9Sb3RhdGUgMC9SZXNvdXJjZXMgOSAwIFIvUGFyZW50IDIg" +
  "MCBSL0NvbnRlbnRzWzExIDAgUiAxMiAwIFIgMTMgMCBSXT4+CmVuZG9iagoKMTEgMCBvYmoKPDwvTGVuZ3RoIDEwMi9GaWx0ZXIv" +
  "RmxhdGVEZWNvZGU+PgpzdHJlYW0KeNoVi7EKg2AMhPc8Rd7AJJoLQukguLgVspUu1V866NClz9/IDffxcUdfmpKUpaIcxjEY50nd" +
  "px0/VnDu/LxhhSMwYkczwVbd4100XBRextHqKraZhEBr7Sa93V+50Jz0oD8O3BhvCmVuZHN0cmVhbQplbmRvYmoKCjEyIDAgb2Jq" +
  "Cjw8L0xlbmd0aCAxMzAvRmlsdGVyL0ZsYXRlRGVjb2RlPj4Kc3RyZWFtCnjaLYyxDgIxDEP3fEX+gMZt456EGJBY2JC6IRbgKgYY" +
  "WPh+cnCyEtnRc+Qt+y6mKWRKKA3aX7J5zM+Pmmkfet7W4s0nZqR1W4yHbyyshNdfHgQSF/afjZklXI6L+RyqfkNCc0RnkMxelw5G" +
  "UHcfQV5XV+LHhHl36Uc5dDnJF1apJfcKZW5kc3RyZWFtCmVuZG9iagoKMTMgMCBvYmoKPDwvTGVuZ3RoIDExNS9GaWx0ZXIvRmxh" +
  "dGVEZWNvZGU+PgpzdHJlYW0KeNodS7sKAjEQ7Pcr9g8uu5fMXECuOLCxE9KJjZpgoYWN3++eDAzzlI9sTUxTwJSuqK7tLdOzv75q" +
  "pm3o5ZCByoWZhY7iCcCge2LG8vcPDMy4hTJkGPem7IvIEXxHAVHD9TI4x2uQ3tdrO8mxyVl+C5Ae6wplbmRzdHJlYW0KZW5kb2Jq" +
  "CgoxNCAwIG9iago8PC9Gb250PDwvaGVsdiA1IDAgUj4+Pj4KZW5kb2JqCgoxNSAwIG9iago8PC9UeXBlL1BhZ2UvTWVkaWFCb3hb" +
  "MCAwIDU5NSA4NDJdL1JvdGF0ZSAwL1Jlc291cmNlcyAxNCAwIFIvUGFyZW50IDIgMCBSL0NvbnRlbnRzWzE2IDAgUiAxNyAwIFIg" +
  "MTggMCBSXT4+CmVuZG9iagoKMTYgMCBvYmoKPDwvTGVuZ3RoIDEwMi9GaWx0ZXIvRmxhdGVEZWNvZGU+PgpzdHJlYW0KeNoVi7EK" +
  "hEAMRPt8Rf7AbNadIBxXCDZ2QjqxUVeu0MLG77/IFPN4zNBNvVNiiSQ2ZWuV/aLmV8+HE9gPnj/YUGDocKCqYI/OWIPal6yEKahx" +
  "Fd1VTJBiXVRy/i4+0uA00R8O5xhwCmVuZHN0cmVhbQplbmRvYmoKCjE3IDAgb2JqCjw8L0xlbmd0aCAxMzAvRmlsdGVyL0ZsYXRl" +
  "RGVjb2RlPj4Kc3RyZWFtCnjaLYyxDgIxDEP3fEX+gMZt456EGJBY2JC6IRbgKgYYWPh+cnCyEtnRc+Qt+y6mKWRKKA3aX7J5zM+P" +
  "mmkfet7W4s0nZqR1W4yHbyyshNdfHgQSF/afjZklXI6L+RyqfkNCc0RnkMxelw5GUHcfQV5XV+LHhHl36Uc5dDnJF1apJfcKZW5k" +
  "c3RyZWFtCmVuZG9iagoKMTggMCBvYmoKPDwvTGVuZ3RoIDExNS9GaWx0ZXIvRmxhdGVEZWNvZGU+PgpzdHJlYW0KeNodS7sKAjEQ" +
  "7Pcr9g8uu5fMXECuOLCxE9KJjZpgoYWN3++eDAzzlI9sTUxTwJSuqK7tLdOzv75qpm3o5ZCByoWZhY7iCcCge2LG8vcPDMy4hTJk" +
  "GPem7IvIEXxHAVHD9TI4x2uQ3tdrO8mxyVl+C5Ae6wplbmRzdHJlYW0KZW5kb2JqCgp4cmVmCjAgMTkKMDAwMDAwMDAwMCA2NTUz" +
  "NSBmIAowMDAwMDAwMDE2IDAwMDAwIG4gCjAwMDAwMDAwNjIgMDAwMDAgbiAKMDAwMDAwMDEyOCAwMDAwMCBuIAowMDAwMDAwMTY5" +
  "IDAwMDAwIG4gCjAwMDAwMDAyODggMDAwMDAgbiAKMDAwMDAwMDM3NyAwMDAwMCBuIAowMDAwMDAwNTQ4IDAwMDAwIG4gCjAwMDAw" +
  "MDA3NDcgMDAwMDAgbiAKMDAwMDAwMDkzMSAwMDAwMCBuIAowMDAwMDAwOTcyIDAwMDAwIG4gCjAwMDAwMDEwOTUgMDAwMDAgbiAK" +
  "MDAwMDAwMTI2NyAwMDAwMCBuIAowMDAwMDAxNDY3IDAwMDAwIG4gCjAwMDAwMDE2NTIgMDAwMDAgbiAKMDAwMDAwMTY5NCAwMDAw" +
  "MCBuIAowMDAwMDAxODE4IDAwMDAwIG4gCjAwMDAwMDE5OTAgMDAwMDAgbiAKMDAwMDAwMjE5MCAwMDAwMCBuIAoKdHJhaWxlcgo8" +
  "PC9TaXplIDE5L1Jvb3QgMSAwIFIvSURbPDZGMkQ3MzQ2QzNBMTJGNjJDMkIzQzM5QkMzODFDMzkxPjxDNDJFNzEwQUEzMzY2MkMy" +
  "OUJDQTIzNjlENDQ2RTQwMz5dPj4Kc3RhcnR4cmVmCjIzNzUKJSVFT0YK";

/** 解码成字节。挂在模块加载时算一次（不是每次命令都算）。 */
export const MINIMAL_PDF: Uint8Array = (() => {
  const bin = atob(PDF_BASE64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
})();

/**
 * 夹具标注 —— 三条，正好演示三种形态：
 * 用户高亮 / 用户手绘 / agent 写的高亮。
 *
 * ⚠️ 坐标是**左上原点、y 向下**（跟真实现一致，别在这里偷懒）。
 */
export const MOCK_DOC_ANNOTATIONS: import("../ipc/contract").DocAnnotation[] = [
  {
    id: "mock-1a",
    page: 1,
    kind: "highlight",
    rects: [[72, 88, 380, 106]],
    content: "legion mock document - page 1",
    strokes: [],
    author: "",
  },
  {
    id: "mock-1i",
    page: 1,
    kind: "ink",
    rects: [[60, 130, 420, 210]],
    content: "",
    strokes: [
      [
        [240, 135],
        [330, 140],
        [410, 165],
        [400, 195],
        [300, 210],
        [180, 205],
        [70, 180],
        [90, 150],
        [200, 136],
        [300, 138],
      ],
    ],
    author: "",
  },
  {
    id: "mock-2a",
    page: 2,
    kind: "highlight",
    rects: [
      [72, 88, 300, 106],
      [72, 112, 210, 130],
    ],
    content: "【agent】跨两行的一条标注 —— 两个矩形，列表里只有一条",
    strokes: [],
    author: "legion:agent",
  },
];
