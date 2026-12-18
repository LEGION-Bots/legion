/**
 * ⭐ 文档夹具（`legion_show` 的 mock 数据）。
 *
 * ⚠️ **为什么 mock 要内嵌一份真 PDF**：浏览器里没有文件 IO，
 * 而 viewer 的核心验证是「**pdf.js 能不能把这份东西渲染出来、文字层能不能选**」——
 * 不给真 PDF 就没法验。所以这里塞一份 3 页的最小 PDF（2.9KB）。
 *
 * ⇒ 它验的是 **UI 跑得通**；验不了「Rust 读写 PDF 对不对」—— 那必须慢通道。
 * （判据 AGENTS.md §2.1：一条命令能到达 + 每次结果一样。）
 *
 * ⚠️ 2026-11-23 加 `MOCK_DOC_HTML`：右栏文档 app 读的是 **HTML**，
 * 一律给 PDF 字节的话它会把 PDF 解成文本、屏幕上是一屏乱码。
 * **假数据的错法要跟真数据一样才叫模拟。**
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

/**
 * 快通道的 HTML 样本 —— 故意长得像 agent 生成的报告：
 * 标题、KPI 卡片、一张表、一段长中文（划词要能选中多个字）。
 *
 * ⚠️ 别在这里塞 `<script>`：选区桥是 `injectSelectionBridge` 注入的，
 * 样本自己带脚本会让人分不清「是样本的脚本还是桥在跑」。
 */
export const MOCK_DOC_HTML = `<!doctype html>
<html lang="zh"><head><meta charset="utf-8"><title>示例报告</title>
<style>
  body{font:14px/1.7 -apple-system,"PingFang SC",sans-serif;margin:0;padding:24px;color:#1f2328;background:#fff}
  h1{font-size:20px;margin:0 0 4px}
  .sub{color:#6b7280;font-size:12px;margin-bottom:20px}
  .kpi{display:flex;gap:12px;margin-bottom:20px}
  .card{flex:1;border:1px solid #e5e7eb;border-radius:8px;padding:12px}
  .card b{display:block;font-size:20px}
  table{border-collapse:collapse;width:100%}
  th,td{border-bottom:1px solid #eee;padding:6px 8px;text-align:left;font-size:13px}
  th{color:#6b7280;font-weight:600}
</style></head>
<body>
  <h1>示例报告</h1>
  <p class="sub">这份内容是 mock 里的样本，不是真文件 —— 真实现读的是你选的那一份。</p>
  <div class="kpi">
    <div class="card"><span>本周新增</span><b>128</b></div>
    <div class="card"><span>完成率</span><b>87%</b></div>
    <div class="card"><span>平均耗时</span><b>2.4h</b></div>
  </div>
  <table><thead><tr><th>项目</th><th>负责人</th><th>状态</th></tr></thead>
  <tbody>
    <tr><td>右栏文档预览</td><td>阿呆</td><td>进行中</td></tr>
    <tr><td>划词引用</td><td>阿呆</td><td>待验</td></tr>
  </tbody></table>
  <p>试着从上面这段话里拖选一小段 —— 应该浮出「引用 / 复制」两个按钮，点「引用」会插进聊天输入框。</p>
</body></html>`;

/**
 * ⭐ **一份 md 夹具**（2026-11-23，#910 发现 3）。
 *
 * ## 为什么需要它
 *
 * 快通道里 `docInfo` 原来**不返回 `kind`**，`readDocFile` 也只会给 PDF / HTML
 * ⇒ 走 `.md` 那条路时 viewer 永远当 PDF 渲染。于是「文档阅读器渲染 md」
 * **在快通道里根本跑不到** —— 一个测不到的场景，改坏了也不会有人发现。
 *
 * 判据：**假数据的错法要跟真数据一样才叫模拟**（同 `MOCK_DOC_HTML` 那次）。
 *
 * ## 内容为什么是这些
 *
 * 每一样都对着一个「两个渲染面必须一致」的点：
 *
 * | 夹具里有什么 | 验的是 |
 * |---|---|
 * | mermaid 围栏 | 图解卡片（er 量到的 svg = 0 就是这条）|
 * | js 围栏 | 代码着色（hljs token）|
 * | 非图片的 `![]()` | 附件卡片 —— 不接管的话占位是**空 span**，文件名整个消失 |
 * | 指向不存在文件的 `![]()` | 图片失效占位（真机上那个路径可能真不存在）|
 * | `[看起来能点](legion://ask)` | 文档里**不该**出现选项按钮（`askButtons: false`）|
 * | 表格 / 引用 / 列表 | 文档尺度的排版（`.md` 自己的 CSS）|
 */
export const MOCK_DOC_MD = `# 报告标题

一段正文，用来确认文档尺度的字号和行高（跟聊天读同一对 token，14px / 1.6）。

## 一、代码着色

\`\`\`js
const answer = 42;
// 注释应该是另一种颜色
export function add(a, b) { return a + b; }
\`\`\`

## 二、图解

\`\`\`mermaid
flowchart LR
  A["agent 调 legion_show"] --> B["右栏文档 app"]
  B --> C["用户看到报告"]
\`\`\`

## 三、附件与图片

![数据.pdf](/x/数据.pdf)

![一张不存在的图](/Users/nobody/missing.png)

## 四、表格与引用

| 格式 | 走哪 |
|---|---|
| html | 右栏 iframe |
| md | 本文档 |

> 引用块：两个渲染面用的是同一份渲染函数。

- 列表项甲
- 列表项乙

## 五、选项（在文档里应该是纯文字，不是按钮）

[我来看看 PR](legion://ask)
`;

/**
 * ⭐ **快通道的 Word 样本**（2026-11-28，docx 档上来的那天加的）。
 *
 * 1.4KB 的真 OOXML zip（手写的 `[Content_Types].xml` + `document.xml`），
 * 内容是**故意设计成一眼能定罪**的：
 *
 * | 里面有什么 | 坏了长什么样 |
 * |---|---|
 * | 一个红字 run + 一个蓝字 run | 彩色丢了 → 只剩黑字 |
 * | 一个 2×2 表格 | 表格没了 / 变成一坨文本 |
 * | 一个 `w:br w:type="page"` | 不断页 → 只有一张 3000px 的长纸 |
 * | 一行粗体 + 一行普通 | 粗体没生效 |
 *
 * ⚠️ 它验的是 **UI 跑得通 + 纸面/分页/颜色有没有生效**；
 * 验不了「docx-preview 对真实 Word 文件的兼容性」—— 那必须真样本
 * （`probe-1022/` 里那 12 份 POI 样本）和慢通道。
 */
const DOCX_BASE64 =
  "UEsDBBQAAAAIAHB2fF0XmADX6wAAALIBAAATAAAAW0NvbnRlbnRfVHlwZXNdLnhtbH1QyU4DMQy98xWRr2gmAweEUKc9sByBQ/kA" +
  "K/HMRM2mOC3t3+NpoQdUONpvs99itQ9e7aiwS7GHm7YDRdEk6+LYw8f6pbkHxRWjRZ8i9XAghtXyarE+ZGIl4sg9TLXmB63ZTBSQ" +
  "25QpCjKkErDKWEad0WxwJH3bdXfapFgp1qbOHiBmTzTg1lf1vJf96ZJCnkE9nphzWA+Ys3cGq+B6F+2vmOY7ohXlkcOTy3wtBNCX" +
  "I2bo74Qf4ZuUU5wl9Y6lvmIQmv5MxWqbzDaItP3f58KlaRicobN+dsslGWKW1oNvz0hAF88f6GPlyy9QSwMEFAAAAAgAcHZ8XT+t" +
  "/vqvAAAALAEAAAsAAABfcmVscy8ucmVsc43POw7CMAwA0J1TRN5pWgaEUEMXhNQVlQNEiZtWNB/F4dPbk4EBKgZG/57tunnaid0x" +
  "0uidgKoogaFTXo/OCLh0p/UOGCXptJy8QwEzEjSHVX3GSaY8Q8MYiGXEkYAhpbDnnNSAVlLhA7pc6X20MuUwGh6kukqDfFOWWx4/" +
  "DVigrNUCYqsrYN0c8B/c9/2o8OjVzaJLP3YsOrIso8Ek4OGj5vqdLjILPJ/Dv548vABQSwMEFAAAAAgAcHZ8XREAGLB/AgAAqQcA" +
  "ABEAAAB3b3JkL2RvY3VtZW50LnhtbMVVS0/bQBD+K6u9l01CFYUIB8Eh6rFSX2c/lsSS7bW8LiE5BXrgQECqQASqUJGoL4lHEGrV" +
  "NKXlv7Sx45z6Fzp+JAGJPKiEalmz9vrb+eabnR3PL6zqGlqhFleZIeD4TAwjashMUY2cgJ89zT5IYcRt0VBEjRlUwEXK8UJmvpBW" +
  "mPxSp4aNwIHB0wUB523bTBPC5TzVRT7DTGrAt2Vm6aINr1aOFJilmBaTKefgX9dIIhZLEl1UDey7lJhS9EfTN1ZgHgeDRHzLS6iQ" +
  "XhE1Ac8mMcyQwfcgiDQ3RRkiNC3KqbVCcQZCXEXO1XGv/Ka3tuMefXVrJ/4qO1wbWPMm4QhP3tVBp1X26hV3v+kenPkOv792Tqu/" +
  "y+vd2mantQXW+Vn1Pq4hAXXbrd5hw2l+g3mwgJlAGqmQmcasvsRsNgbXVDKvB9dtN8Kw/oHSJ8xm70zp7RzehVK6s6SLaufHjnPZ" +
  "9s5fjWKxJS0aIreS9gJkQVHO+VmER7toAoOyKmISAZagGKHugzdm9pPgF6ZG/RW8JOCHIVqjy/ZYgMRsm+ljIZaay493ohpcVeij" +
  "KTDPx2DITXHkelZCK4c2mpOjRM3eligyBE48I9cPmlf/hBbjt2wVGfLfTxRLY1jJIAX3mojFxH8RPoY1Ek4GB2Wit05rE3qYu9Xo" +
  "1b+gX+VduJHT3vWa752Ndnf7vHty0mlXnMsjaHaTj75kDZSZYo72W8yELnGj4yem6kthWBDz5JhGVfGHdfdtDfpPb6PiXtTdvVPw" +
  "9uey4jU/u/vbKNASKPGFIEB4jWPv7N0oPk5lO9rA3JNSuNXx+Fws6e91Hp6TqdlUJK2PJf0/IRn+ZTN/AVBLAQIUAxQAAAAIAHB2" +
  "fF0XmADX6wAAALIBAAATAAAAAAAAAAAAAACAAQAAAABbQ29udGVudF9UeXBlc10ueG1sUEsBAhQDFAAAAAgAcHZ8XT+t/vqvAAAA" +
  "LAEAAAsAAAAAAAAAAAAAAIABHAEAAF9yZWxzLy5yZWxzUEsBAhQDFAAAAAgAcHZ8XREAGLB/AgAAqQcAABEAAAAAAAAAAAAAAIAB" +
  "9AEAAHdvcmQvZG9jdW1lbnQueG1sUEsFBgAAAAADAAMAuQAAAKIEAAAAAA==";

/** 快通道的 Word 样本字节（惰性解码，别在模块顶层做正则拆 base64）。 */
export const MOCK_DOC_DOCX: Uint8Array = (() => {
  const bin = atob(DOCX_BASE64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
})();


/**
 * 快通道的 PowerPoint 样本字节（惰性解码，跟 `MOCK_DOC_DOCX` 同一个理由）。
 *
 * ⚠️ 必须是**真 zip 字节**：给文本的话 `parseZip` 会抛一个 JSZip 内部错，
 * 屏幕上是一句 zip 术语，看着像「组件坏了」而不是「夹具给错了」。
 *
 * 这一份是**裁出来的**：从 `pptxgenjs` 造的 4 页样本剥掉备注页（notesSlides /
 * notesMasters）和其中两页，73KB → **13KB**（base64 后 ~175 行，源码里不至于太扎眼）。
 *
 * ⚠️ 裁切**踩过一个坑**，写在这儿免得下一个人重踩：重写 `.rels` 时用
 * `xml.index("<Relationship")` 定位开标签，会命中 `<Relationships` 里面那个前缀
 * —— 结果把容器开标签整个切掉，包结构坏掉，而**库里静默解析出 0 页**。
 * 正确做法是用 `<Relationships\b` 定位。
 *
 * 内容：2 页、960×540、纯文字（标题 / 三个候选对比），没有图片 —— 够验渲染了。
 */
const PPTX_BASE64 =
  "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";

/** 快通道的 PowerPoint 样本字节（惰性解码，见上）。 */
export const MOCK_DOC_PPTX: Uint8Array = (() => {
  const bin = atob(PPTX_BASE64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
})();

/**
 * 快通道的 Excel 样本字节（惰性解码，跟 `MOCK_DOC_DOCX` 同一个理由）。
 *
 * ⚠️ 必须是**真 zip 字节**：给文本的话 `xlsx.load()` 抛的是 JSZip 的内部错
 * （`Can't find end of central directory`），屏幕上是一句 zip 术语，
 * 看着像「组件坏了」而不是「夹具给错了」。
 *
 * 这一份是 `exceljs` 现造的 8KB 样本（2 张表），内容**故意设计成一眼能定罪**：
 *
 * | 里面有什么 | 坏了长什么样 |
 * |---|---|
 * | 7 列，列宽 14/12/16/8/10/12/20 | 列宽全一样 ⇒ `colgroup` 没生效 |
 * | `A5:D5` 合并 + 一行文字 | 那行文字显示 4 遍 / 整行错位 |
 * | 公式**有**缓存值（`D2*E2` → 310） | 显示成 `=D2*E2` 而不是 ¥310.00 |
 * | 公式**没有**缓存值（跨表 `明细!D4`） | 显示成空 ⇒ 用户以为格子是空的 |
 * | 日期 / 货币 / 百分比三种 numFmt | 显示成 `45777` 这种序列号，或英文长日期 |
 * | 一格 70 字长文本 | 列宽被撑到两倍（`table width` 没显式设的表现） |
 * | 第二张表「汇总」 | 没有 sheet 切换入口 |
 *
 * ⚠️ 它验的是 **UI 跑得通 + 列宽/合并/公式/格式有没有生效**；验不了
 * 「`exceljs` 对真实业务表的兼容性」—— 那必须真样本（`probe-1022/business.xlsx`）。
 */
const XLSX_BASE64 =
  "UEsDBAoAAAAIACBOfF3qc8NaXAEAAHgFAAATAAAAW0NvbnRlbnRfVHlwZXNdLnhtbMVUyW7CMBC9" +
  "9ysiX1Fi4FBVFYFDaY8tUukHuPGEWDi25Rm2v+8kUFRVLEIgcYkVz9s8iWcwWtc2WUJE410uellX" +
  "JOAKr42b5eJr+pY+iQRJOa2sd5CLDaAYDR8G000ATJjsMBcVUXiWEosKaoWZD+C4UvpYK+LXOJNB" +
  "FXM1A9nvdh9l4R2Bo5QaDTEcjKFUC0vJ65q3t0EiWBTJyxbYeOVChWBNoYjrcun0P5d055Axs8Vg" +
  "ZQJ2GCDkQYemctxgx/vgzkSjIZmoSO+qZpRcW7nycf7t/Tw7LXIgpS9LU4D2xaJmSoYhgtJYAVBt" +
  "s3bNamVc57x/C0bZLr0bB9nrX5ijf6ccxP8dbJ/Xt6KVOWOItLGAt/78reg550pF0J8U+YLePMBf" +
  "7RNXZ3mlK/PHUa3Y5dhBGTqJPiCPigiXn/J3FjTsNLAQRDKnW7t3ZOmr2wpNrzToA96yHZzDH1BL" +
  "AwQKAAAAAAAgTnxdAAAAAAAAAAAAAAAABgAAAF9yZWxzL1BLAwQKAAAACAAgTnxd8p9J2ukAAABL" +
  "AgAACwAAAF9yZWxzLy5yZWxzrZLBTsMwDEDvfEXk+5puSAihpbsgpN0mND7AJG4btY2jxIPu74mQ" +
  "QAyNaQeOceznZ8vrzTyN6o1S9hwMLKsaFAXLzofOwMv+aXEPKgsGhyMHMnCkDJvmZv1MI0qpyb2P" +
  "WRVIyAZ6kfigdbY9TZgrjhTKT8tpQinP1OmIdsCO9Kqu73T6yYDmhKm2zkDauiWo/THSNWxuW2/p" +
  "ke1hoiBnWvzKKGRMHYmBedTvnIZX5qEqUNDnXVbXu/w9p55I0KGgtpxoEVOpTuLLWr91HNtdCefP" +
  "jEtCt/+5HJqFgiN3WQlj/DLSJzfQfABQSwMECgAAAAAAIE58XQAAAAAAAAAAAAAAAAMAAAB4bC9Q" +
  "SwMECgAAAAAAIE58XQAAAAAAAAAAAAAAAAkAAAB4bC9fcmVscy9QSwMECgAAAAgAIE58Xf6+kZLx" +
  "AAAARgMAABoAAAB4bC9fcmVscy93b3JrYm9vay54bWwucmVsc72SzWrDMBCE730KsfdatvtDKZFz" +
  "KYVcW/cBhLW2TGxJaLc/fvuqDW0cCKYH05OYFTvzMdJm+zEO4g0j9d4pKLIcBLrGm951Cl7qx8s7" +
  "EMTaGT14hwomJNhWF5snHDSnHbJ9IJFMHCmwzOFeSmosjpoyH9Clm9bHUXOSsZNBN3vdoSzz/FbG" +
  "uQdUJ55iZxTEnSlA1FPAv3j7tu0bfPDN64iOz0RI4mlI/KLWsUNWcNBZ8gF5Pr5cM57TLh7Tv+Vh" +
  "WCwxXK1agdURzTPH9MDzJubjJZjrNWHefdyTReQjyO/oCzUdi83c/DNM+QMjT75/9QlQSwMECgAA" +
  "AAAAIE58XQAAAAAAAAAAAAAAAA4AAAB4bC93b3Jrc2hlZXRzL1BLAwQKAAAACAAgTnxdNnNKRkMD" +
  "AADfCQAAGAAAAHhsL3dvcmtzaGVldHMvc2hlZXQxLnhtbJVW227bOBB971cIfGoD1JIoUr7AdtHE" +
  "crbAFlj0gn1mZMomKokCSeeyX98RpdgUrU0TP9gk55zDmcORqeWnx6oM7rnSQtYrFE8iFPA6lztR" +
  "71fo54/txxkKtGH1jpWy5iv0xDX6tH63fJDqlz5wbgIQqPUKHYxpFmGo8wOvmJ7IhtcQKaSqmIGp" +
  "2oe6UZztLKkqQxxFaVgxUaNOYaFeoyGLQuR8I/NjxWvTiSheMgPp64No9LNalb9GrmLq17H5mMuq" +
  "AYk7UQrzZEVRUOWLL/taKnZXQtmPMWH5s7adXMhXIldSy8JMQK5P9LLmeTgPQWm93AmooHU9ULxY" +
  "oc/x4jZF4XppsVub4z8q2PGCHUvzTT78xcX+YOCIKArk0ZSi5n/ze15CaIWi4dqNLO2aTXSxe9pw" +
  "nYNdK0Rpu0UuS22/g0q0hw7Fskf7+yB25gAjgoL8qI2s/u0XelpHwD0Bnwn4RULSE5IzIX2RQHoC" +
  "ORFmL+Jpj6fnDaIXCWlPSF9bwrQnTE8EPLpD2JlrT3HDDFsvlXwIlHVXN6x9UuLFdORoogmm0BZ5" +
  "i/3cgi0FAhpW79fRMrxv1XvE9SUiHiJuLhF4iNhcIpIhIusQ2EGQIWJ7iaBDxG2HSBxEekKEYM7J" +
  "IfwWh9wdp543bmzmueLG5p4feMylDNv8Secx9arbnqPFeoOvMmAX1snYO7HbDkk7F9MEzyYRidPu" +
  "Mx13JHmLI67D/ubXg6DfKYOg3yTJaGMkrilzb7dt4pqSXGVJbwqd+qYkninzCZ5Gs6T7jJtC3mIK" +
  "cUvzirgeBL3GvhkEvVPfkLEnLiOOKTj1TSGuKeQqI70pF8hbMjQliSZxQvte+Z9OoY4p9E+mULe0" +
  "1DOluyGsBefh5jzMqFPH959f32d4kZEPfTFpRMcTTJ0E4z8lmLoJ+hWHzn9rxdWe3/Cy1EEuj61O" +
  "jJzV/mqliy7/8AxfLxu251+Z2otaByUvbArQTqq7Ze3YyMaOoOI7aeCP/nl2gDudq3YG/VtIaZ4n" +
  "Yaf7nZtjE0gloDT7arJCjVRGMWGADOv/SQiUm0aAkXhO5ukUz0EX3sOMyEcCGhZ5e6nBnVMI80Oe" +
  "rpxueno5sGWe3s3WvwFQSwMECgAAAAgAIE58XaVpuQRhAgAAlwUAABgAAAB4bC93b3Jrc2hlZXRz" +
  "L3NoZWV0Mi54bWyVVN1u0zAUvucpjO9XJ07arlWSabSaQAIJwRDXruM01uI4st124wG45HrvwvvA" +
  "a3DitCHtKth6kfqcz993vuO/5OpeVWgrjJW6TnE4CjASNde5rNcp/nJ7c3GJkXWszlmla5HiB2Hx" +
  "VfYq2WlzZ0shHAKB2qa4dK6ZE2J5KRSzI92IGpBCG8UchGZNbGMEyz1JVYQGwYQoJmvcKczNczR0" +
  "UUgulppvlKhdJ2JExRzYt6Vs7EFN8efIKWbuNs0F16oBiZWspHvwohgpPn+3rrVhqwravg9jxg/a" +
  "PngiryQ32urCjUBub/RpzzMyI6CUJbmEDtpVR0YUKb4O54sYkyzxc2+8x48G5aJgm8p90ru3Qq5L" +
  "B1s0xkhvXCVr8V5sRQVQioPj3EJXPueNzvOHpbAclivF43FbguvK+i9Sst10aJbd+/+dzF0JI9h0" +
  "vrFOq6/7xJ7WEeieQP8S4n8Soj0h6gn0LIF0zvwSLJljWWL0DhlvzTasPWbhPDrTVzCiY1hT3s69" +
  "hsmQshBvs/AyIdtWeA++OQJnx+BiCNKgBwm46K3Ql1ihQ8HwxAqFdJH9evzx++f318s4IcXQyxGV" +
  "nvcSDbzQ/3mJhoLRiZdWKcUTD8aTaExHk/43PV88fknxeFg8Pike++JTDwajkEbxSUUyOBENW4sP" +
  "zKxlbVElCl9oipHpbocfO934EdyUlXZwxg5RCXdRmDaCfgut3SEgne5n4TYN0kZCA/5JSXGjjTNM" +
  "OiBD/psGoFo2Etqns3g2mdIZ6ML76SQ/A1hIwusRBnAZC+ludX/au7C/1P70929q9gdQSwMECgAA" +
  "AAgAIE58XZ28EEMAAgAApQMAABQAAAB4bC9zaGFyZWRTdHJpbmdzLnhtbHWTX2/SUBTA3/0UTd+3" +
  "AkZjTOkeTHzyUT9AA1cgobfILUbfOjeg7g9sSiks7A/KkCwyZoYD2zo+jD235Ymv4CVLZtJi0ofb" +
  "38n53XNOT8WNd0qee4uKJKfiJB9fj/Ecwik1ncOZJP/q5fO1JzxHNBmn5byKUZJ/jwi/IT0QCdE4" +
  "lopJks9qWuGpIJBUFikyWVcLCLPIa7WoyBp7LWYEUigiOU2yCGlKXkjEYo8FRc5hnkupJawl+cQj" +
  "nivh3JsSenYPJJHkJFGTYN+E+kQUNEkUluSOyhmEtTD0fzhwshumnvObmldhyrSeE9HCVT247EYM" +
  "ds9zWtS6mVvjcOzFWjwWi4cpPa75zpg2R5FAs0q7X1dKEmE6b82gVgnToDugZ+5Kw8NVhsOIgboN" +
  "v2dHWj8wWOsL12AH+HWzHHt5i920cPfmF3vBaJNTUDGDuGDWgtrpwv0YKWzW9qY6y6BmmW7XodKG" +
  "W2Nuzvyj7SW//OlNh6x95vMbA3p8fme9v4e2RnDQ99wjan+Bqk2NZqCX6c4OGBb9dAiuvizEnIHd" +
  "h9433+570y3Y3/SmFzC0/O99mPShfu13dtlDTYOedP7oHyIL4oxZfqRzPTJO6FXp9eA/e6A7K/Yp" +
  "mAzYlwHXZM2xIVLrzHc/w7DF5CtmRa1z2jmNlNe+BaNCR41/AYH9Z9JfUEsDBAoAAAAAACBOfF0A" +
  "AAAAAAAAAAAAAAAJAAAAeGwvdGhlbWUvUEsDBAoAAAAIACBOfF12mzDfIQYAABkfAAATAAAAeGwv" +
  "dGhlbWUvdGhlbWUxLnhtbO1ZTW/bNhi+71cQurfyl1InqFPEjt1ubdogcTv0SEu0xIYSBZJO4tvQ" +
  "HgcMGNYNuwzYbYdhW4EW2KX7Ndk6bB3Qv7BX1ocpm2qcJt1QIDk4IvU87xff9yVpX79xHDJ0SISk" +
  "POpY9as1C5HI5R6N/I51fzi40raQVDjyMOMR6VhTIq0bmx9dxxsqICFBQI/kBu5YgVLxhm1LF6ax" +
  "vMpjEsG7MRchVjAUvu0JfARiQ2Y3arU1O8Q0slCEQ5B6bzymLkHDRKS1iXLpfQYfkZKzGZeJfXem" +
  "U+ekaO+gPvsvp7LHBDrErGOBLo8fDcmxshDDUsGLjlWb/Vk2oO05jakqukYdzP5yak7xDhopVfij" +
  "glsftNavbc+1NDItBmi/3+/163OpKQS7LvhdX4a3Bu16t5Csw9Jng4Zezam1Fii6luYyZb3b7Trr" +
  "ZUpTo7SWKe3aWmurUaa0NIpj8KW71eutlSmORllbpgyura+1FigpLGA0OlgmJKs9X7Q5aMzZLTOj" +
  "DYx2kSEaztZSMJMRqcqMDPEjLgaASJceKxohNY3JGLuA7OFwJCieacEbBGuvsjlXLs8lCpF0BY1V" +
  "x/okxlA+c8yblz+9efkcvXn57OTxi5PHv548eXLy+BcT8xaOfJ35+ocv//nuM/T38+9fP/26giB1" +
  "wh8/f/77b19VIJWOfPXNsz9fPHv17Rd//fjUhN8SeKTjhzQkEt0lR2iPh+CfSQUZiTNShgGmJQoO" +
  "AGpC9lVQQt6dYmYEdkk5hg8EtAsj8ubkUcne/UBMFDUhbwdhCbnDOetyYfbpdqJO92kS+RX6xUQH" +
  "7mF8aFTfW1jl/iSG3KZGob2AlEzdZbDw2CcRUSh5xw8IMfEeUlqK7w51BZd8rNBDirqYmgMzpCNl" +
  "Zt2iISzQ1GgjrHopQjsPUJczo4JtcliGQoVgZhRKWCmaN/FE4dBsNQ6ZDr2DVWA0dH8q3FLgpYJF" +
  "9wnjqO8RKY2ke2JaMvk2hjZlzoAdNg3LUKHogRF6B3OuQ7f5QS/AYWy2m0aBDv5YHkDGYrTLldkO" +
  "Xq6ZZAwLgqPqlX9AiTpjsd+nfmBOluTNRBhrhPByjU7ZGJMo3wTKvTyk0Vs7O6PQ2i87+0Jn34Lt" +
  "zlhRi/28EviBdvFtPIl2CVTKZRO/bOKXTfxtFf4+WrfWrG39yJ5KCqsP8GPK2L6aMnJHpp1egpve" +
  "AGbT0YxX3BriAB5zpWWkL/BsgARXn1IV7Ac4Bl31VI0vc/m+RDGXcGWxqhWkV2MK/s8mneIyC3is" +
  "driXzjdLt9xCUjr0ZUldMxGyusrmtfOrrKfYlXXWnQqdzmk6bT3AUFsIJ19r1NcaqQWQRZgRL1mM" +
  "TEi+WO975eo1fekC7BHTvOZrvfn+4uuc0ZaLi3vNEHfbUHssWhiio4617jQcC7k47lhjOIbBYxiD" +
  "TJk0KMz8qGO5KvN1hdpd9H69IunqNafa+bKeWEi1jWWQEmfvii96Is2RhtNKgnJRnhi70Kq2NNv1" +
  "/90We2nByXhMXFU1pY3zt3yiiNgPvCM0YhOxh8GDVpp6HpWwbTTygYD0b2VZWS7zvIAWv07KKwuz" +
  "OMBZQbT1lEgJ6aCwIx3qRtpVPryzT80L9cm59Cnf+V04Eze92bMLBwWBUZLCHYsLFXBoXXFA3YGA" +
  "s0WqEexDUDqJaYglX6snNpNDrd2lUrLu6Adqj/pIUGiRKhCE7KrM49Pk1RulXTcXlbemudUyzh5G" +
  "5JCwYVLoa0kwLBTk7SePSopcWkjbWIQjf/ABHJNa77yPzdW1zraltvTdQ9tU1s9vyWq7u6a0UeF+" +
  "w3nLTra8jcdw9UHJB+wAVLhMOycP+R5kBiqOEghy9Uo7K9ZicgS2t3U/E2H/7bGrXZUJF3561eLf" +
  "rIr/qUrPE3/HEH7n1Ojbhpq2tYtSOlz+cY6PHoEF23AJm7BsSsYwzJ52Rer+iHvT/JnJtJdkgSk2" +
  "CBbtkTGi3nGx5AtRzn71mh8Z9jI9SSgKbnMVbsbQNqaC31iFX3A284tpwZ/dPI0ymKY/ZWQZMG+1" +
  "89ix6NxRXMmTiiia83z1KK60gu8URXV8ahTz2NnG/CTHSuBe/osepLqtJffmv1BLAwQKAAAACAAg" +
  "Tnxdkjq1gPUCAAABCQAADQAAAHhsL3N0eWxlcy54bWy9lt1umzAUx+/3FJZ7O2qggSURUC1JkSp1" +
  "1aRm0m4dMIlVfyBjumTTHmcvsiebDSQQ9WvtPnIR28fn/M7f9nGc6HzLGbgjqqJSxNA7dSEgIpM5" +
  "FesYflqmzhiCSmORYyYFieGOVPA8eRNVesfIzYYQDQxBVDHcaF1OEaqyDeG4OpUlEWamkIpjbYZq" +
  "japSEZxXNogz5LtuiDimAraEKc9+B8Kxuq1LJ5O8xJquKKN617Ag4Nn0ci2kwitmlG69Ec7A1guV" +
  "v8/QmO4l4TRTspKFPjVQJIuCZuS+1gmaIJz1JIN9HckLkOu3C08iUfOU6wpkshY6hv7BBNrmMjeH" +
  "Eo4gaLdgLnOzsp8/Tt6enLinrgvRg/7Bsf/OfBzOnTwHm82UcxuFusxJVEgxFACaTZreCvlFpHbK" +
  "AGHrlUSZZFIBbVZLrNlwCswp24E7zGywMTR7QVoDp+Y0GuPX1uA1MQLvHeaY0ZWijaA2Q/u96g1N" +
  "Y2VSxo72yRqSyBSBJkqkZgC6/nJXGnXClGvLbfye8V4rvPP8YBDQNCbvSqrcXI99ZrsXrSmJGCm0" +
  "CVB0vbGtliWyk1qbw0+inOK1FJhZ5D6i6xhsRhi7sXfoc3HE3haDk3TtOYpD1wjqui2mHVj+kNay" +
  "B9jxq7BgWxz4j0V7z0cDXJZsZwupK5gjVlfaL6Rd13xFVNpUeBP2TI7gP+QYvWhPH87xpPK/R/0n" +
  "Ul9WU49CUVe7gwtydD0OVmB/RGJ4bYPZALyqKdNUPHA1DDPf9reimdX2qTjOYhg5KXDN9PIwGcO+" +
  "/4HktOb+wesjvZO68+r7V/Y3wQttDrLVV5VuWlArGsNvF7N3k8VF6jtjdzZ2RmckcCbBbOEEo/ls" +
  "sUgnru/Ovw/erD94sbpnxkCmFTNeqltsJ/6mt8VwMGjlN/tnZA+1T/zQfR94rpOeuZ4zCvHYGYdn" +
  "gZMGnr8IR7OLIA0G2oNXvpEu8rxefDDVlBNGBTmWvxxazSGZ4ROLQPuTQP2fl+QXUEsDBAoAAAAA" +
  "ACBOfF0AAAAAAAAAAAAAAAAJAAAAZG9jUHJvcHMvUEsDBAoAAAAIACBOfF1fOHPOlwEAAD4DAAAQ" +
  "AAAAZG9jUHJvcHMvYXBwLnhtbJ1TsW7bMBDd+xUC95iKWwSFQTEonBYZGtSAnXS+UieLCEUS5EWw" +
  "O3Vqt879jc75H+c3SsmwLDdDgGzv7j08Ph6P4nLTmKzFELWzBTuf5CxDq1yp7bpgt6tPZ+9ZFgls" +
  "CcZZLNgWI7uUb8QiOI+BNMYsOdhYsJrIzziPqsYG4iTRNjGVCw1QKsOau6rSCq+cemjQEp/m+QXH" +
  "DaEtsTzzgyHbO85aeq1p6VSXL96ttj75SfHBe6MVULqkvNEquOgqyj5uFBrBx6RIRktUD0HTVuaC" +
  "j0uxVGBwnoxlBSai4MeGuEboZrYAHaIULc1aVORCFvX3NLUpy75BxC5OwVoIGiyxvWxf9Nj4SEF+" +
  "deE+1ogUBR+aPRxrx1i/k9NekMCpkA9BEj6NuNJkMH6pFhDopcR9BjbKuPvz++nx5zjfkfr7a/fj" +
  "8Vn0Q4j/jp27xoNNs+UDugELa+y0A/qs7X289St3BYSH4Z82xbKGgGV6r+Fxhoa4TrcIptPPa7Br" +
  "LA+a50S3Knf77yDPLyb52zzvN+TQE/y4+fIfUEsDBAoAAAAIACBOfF091wKHXwEAAOMCAAARAAAA" +
  "ZG9jUHJvcHMvY29yZS54bWydUstuwjAQvPcrIt+DE6gQRCFIbcWpSJVK1ao3117AJbEte2nI39d5" +
  "kIDKqbedndnxPpwuT0Ue/IB1UqsFiUcRCUBxLaTaLcjbZhXOSOCQKcFyrWBBKnBkmd2l3CRcW3ix" +
  "2oBFCS7wRsol3CzIHtEklDq+h4K5kVcoT261LRh6aHfUMH5gO6DjKJrSApAJhozWhqHpHUlnKXhv" +
  "aY42bwwEp5BDAQodjUcxHbQItnA3CxrmQllIrAzclJ7JXn1ysheWZTkqJ43U9x/Tj/XzazNqKFW9" +
  "Kg4kSwVPuAWG2mZv6qB0qVJ6kat5lJhD1qS70Efu+PUNHNt0D3wswHErDfo7teRVwp/jAFWprXCe" +
  "vUL1pRjCTtuqpQbkQc4crv25txLEQzX0+pdKu922M4AI/E6SdoNn5n3y+LRZkWwcjadhHIfj2Saa" +
  "J/fzJIo+656v6gfDonvk345ng26+q3+Z/QJQSwMECgAAAAgAIE58XYksw3F4AQAArwIAAA8AAAB4" +
  "bC93b3JrYm9vay54bWyNkrtOwzAUhneewvLeJukVqqaVECB1QR0Ku+uctFZ9k+30sjHBxsxrMPd9" +
  "4DU4SZsiVAl1iXNs/9/5f9vD8VZJsgbnhdEpTZoxJaC5yYRepPRp9tC4psQHpjMmjYaU7sDT8ehq" +
  "uDFuNTdmRVCvfUqXIdhBFHm+BMV801jQuJIbp1jA0i0ibx2wzC8BgpJRK457kWJC0wNh4C5hmDwX" +
  "HO4MLxTocIA4kCyge78U1tc0xS/BKeZWhW1woywi5kKKsKuglCg+mCy0cWwuMfU26dZk/D1DK8Gd" +
  "8SYPTUQdTZ7lTeIoSQ6RR8NcSHg+nDph1j4yVXaRlEjmw30mAmQpxZ7SbODPhCvsbSEkFjftuE2j" +
  "0ekmpo5kkLNChhm6qul4p71OnCSUYMsAburEmvEdTpfayp0/jqT6TrJyjejK0dfH+/f+tXoBAcu1" +
  "8ALPA10MBG5zk6xzovyqWyf159vXy/4fdbdUR7UJziTHEOVQmegncatf7agjjn4AUEsBAhQACgAA" +
  "AAgAIE58Xepzw1pcAQAAeAUAABMAAAAAAAAAAAAAAAAAAAAAAFtDb250ZW50X1R5cGVzXS54bWxQ" +
  "SwECFAAKAAAAAAAgTnxdAAAAAAAAAAAAAAAABgAAAAAAAAAAABAAAACNAQAAX3JlbHMvUEsBAhQA" +
  "CgAAAAgAIE58XfKfSdrpAAAASwIAAAsAAAAAAAAAAAAAAAAAsQEAAF9yZWxzLy5yZWxzUEsBAhQA" +
  "CgAAAAAAIE58XQAAAAAAAAAAAAAAAAMAAAAAAAAAAAAQAAAAwwIAAHhsL1BLAQIUAAoAAAAAACBO" +
  "fF0AAAAAAAAAAAAAAAAJAAAAAAAAAAAAEAAAAOQCAAB4bC9fcmVscy9QSwECFAAKAAAACAAgTnxd" +
  "/r6RkvEAAABGAwAAGgAAAAAAAAAAAAAAAAALAwAAeGwvX3JlbHMvd29ya2Jvb2sueG1sLnJlbHNQ" +
  "SwECFAAKAAAAAAAgTnxdAAAAAAAAAAAAAAAADgAAAAAAAAAAABAAAAA0BAAAeGwvd29ya3NoZWV0" +
  "cy9QSwECFAAKAAAACAAgTnxdNnNKRkMDAADfCQAAGAAAAAAAAAAAAAAAAABgBAAAeGwvd29ya3No" +
  "ZWV0cy9zaGVldDEueG1sUEsBAhQACgAAAAgAIE58XaVpuQRhAgAAlwUAABgAAAAAAAAAAAAAAAAA" +
  "2QcAAHhsL3dvcmtzaGVldHMvc2hlZXQyLnhtbFBLAQIUAAoAAAAIACBOfF2dvBBDAAIAAKUDAAAU" +
  "AAAAAAAAAAAAAAAAAHAKAAB4bC9zaGFyZWRTdHJpbmdzLnhtbFBLAQIUAAoAAAAAACBOfF0AAAAA" +
  "AAAAAAAAAAAJAAAAAAAAAAAAEAAAAKIMAAB4bC90aGVtZS9QSwECFAAKAAAACAAgTnxddpsw3yEG" +
  "AAAZHwAAEwAAAAAAAAAAAAAAAADJDAAAeGwvdGhlbWUvdGhlbWUxLnhtbFBLAQIUAAoAAAAIACBO" +
  "fF2SOrWA9QIAAAEJAAANAAAAAAAAAAAAAAAAABsTAAB4bC9zdHlsZXMueG1sUEsBAhQACgAAAAAA" +
  "IE58XQAAAAAAAAAAAAAAAAkAAAAAAAAAAAAQAAAAOxYAAGRvY1Byb3BzL1BLAQIUAAoAAAAIACBO" +
  "fF1fOHPOlwEAAD4DAAAQAAAAAAAAAAAAAAAAAGIWAABkb2NQcm9wcy9hcHAueG1sUEsBAhQACgAA" +
  "AAgAIE58XT3XAodfAQAA4wIAABEAAAAAAAAAAAAAAAAAJxgAAGRvY1Byb3BzL2NvcmUueG1sUEsB" +
  "AhQACgAAAAgAIE58XYksw3F4AQAArwIAAA8AAAAAAAAAAAAAAAAAtRkAAHhsL3dvcmtib29rLnht" +
  "bFBLBQYAAAAAEQARAAwEAABaGwAAAAA=";

/** 快通道的 Excel 样本字节（惰性解码，同 `MOCK_DOC_DOCX`）。 */
export const MOCK_DOC_XLSX: Uint8Array = (() => {
  const bin = atob(XLSX_BASE64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
})();

/**
 * 快通道的 3D 模型样本字节（`model` 档，2026-12-19）—— 一个橙色哑光立方体（base64 内嵌，1.5KB）。
 *
 * ⚠️ 必须是**真 GLB**：给别的字节 three 的 GLTFLoader 只会抛一句解析错，
 * 屏幕上是「这份文档打不开」，看着像组件坏了而不是夹具给错了。
 * 内容够验：网格 / 坐标轴 / 光照 / 旋转缩放。
 */
const GLB_BASE64 =
  "Z2xURgIAAADMBQAAKAMAAEpTT057ImFzc2V0Ijp7InZlcnNpb24iOiIyLjAiLCJnZW5lcmF0b3IiOiJsZWdpb24tbW9jay1jdWJl" +
  "In0sInNjZW5lIjowLCJzY2VuZXMiOlt7Im5vZGVzIjpbMF19XSwibm9kZXMiOlt7Im1lc2giOjB9XSwibWVzaGVzIjpbeyJwcmlt" +
  "aXRpdmVzIjpbeyJhdHRyaWJ1dGVzIjp7IlBPU0lUSU9OIjowLCJOT1JNQUwiOjF9LCJpbmRpY2VzIjoyLCJtYXRlcmlhbCI6MH1d" +
  "fV0sIm1hdGVyaWFscyI6W3sicGJyTWV0YWxsaWNSb3VnaG5lc3MiOnsiYmFzZUNvbG9yRmFjdG9yIjpbMC45NiwwLjU1LDAuMTQs" +
  "MV0sIm1ldGFsbGljRmFjdG9yIjowLCJyb3VnaG5lc3NGYWN0b3IiOjAuNTV9fV0sImFjY2Vzc29ycyI6W3siYnVmZmVyVmlldyI6" +
  "MCwiY29tcG9uZW50VHlwZSI6NTEyNiwiY291bnQiOjI0LCJ0eXBlIjoiVkVDMyIsIm1pbiI6Wy0wLjUsLTAuNSwtMC41XSwibWF4" +
  "IjpbMC41LDAuNSwwLjVdfSx7ImJ1ZmZlclZpZXciOjEsImNvbXBvbmVudFR5cGUiOjUxMjYsImNvdW50IjoyNCwidHlwZSI6IlZF" +
  "QzMifSx7ImJ1ZmZlclZpZXciOjIsImNvbXBvbmVudFR5cGUiOjUxMjMsImNvdW50IjozNiwidHlwZSI6IlNDQUxBUiJ9XSwiYnVm" +
  "ZmVyVmlld3MiOlt7ImJ1ZmZlciI6MCwiYnl0ZU9mZnNldCI6MCwiYnl0ZUxlbmd0aCI6Mjg4LCJ0YXJnZXQiOjM0OTYyfSx7ImJ1" +
  "ZmZlciI6MCwiYnl0ZU9mZnNldCI6Mjg4LCJieXRlTGVuZ3RoIjoyODgsInRhcmdldCI6MzQ5NjJ9LHsiYnVmZmVyIjowLCJieXRl" +
  "T2Zmc2V0Ijo1NzYsImJ5dGVMZW5ndGgiOjcyLCJ0YXJnZXQiOjM0OTYzfV0sImJ1ZmZlcnMiOlt7ImJ5dGVMZW5ndGgiOjY0OH1d" +
  "fSAgiAIAAEJJTgAAAAA/AAAAvwAAAL8AAAA/AAAAPwAAAL8AAAA/AAAAPwAAAD8AAAA/AAAAvwAAAD8AAAC/AAAAvwAAAD8AAAC/" +
  "AAAAPwAAAD8AAAC/AAAAPwAAAL8AAAC/AAAAvwAAAL8AAAC/AAAAPwAAAD8AAAA/AAAAPwAAAD8AAAA/AAAAPwAAAL8AAAC/AAAA" +
  "PwAAAL8AAAC/AAAAvwAAAL8AAAA/AAAAvwAAAL8AAAA/AAAAvwAAAD8AAAC/AAAAvwAAAD8AAAC/AAAAvwAAAD8AAAA/AAAAvwAA" +
  "AD8AAAA/AAAAPwAAAD8AAAC/AAAAPwAAAD8AAAA/AAAAvwAAAL8AAAC/AAAAvwAAAL8AAAC/AAAAPwAAAL8AAAA/AAAAPwAAAL8A" +
  "AIA/AAAAAAAAAAAAAIA/AAAAAAAAAAAAAIA/AAAAAAAAAAAAAIA/AAAAAAAAAAAAAIC/AAAAAAAAAAAAAIC/AAAAAAAAAAAAAIC/" +
  "AAAAAAAAAAAAAIC/AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAACAPwAAAAAAAAAAAACAPwAAAAAAAAAAAACAPwAAAAAAAAAAAACA" +
  "vwAAAAAAAAAAAACAvwAAAAAAAAAAAACAvwAAAAAAAAAAAACAvwAAAAAAAAAAAAAAAAAAgD8AAAAAAAAAAAAAgD8AAAAAAAAAAAAA" +
  "gD8AAAAAAAAAAAAAgD8AAAAAAAAAAAAAgL8AAAAAAAAAAAAAgL8AAAAAAAAAAAAAgL8AAAAAAAAAAAAAgL8AAAEAAgAAAAIAAwAE" +
  "AAUABgAEAAYABwAIAAkACgAIAAoACwAMAA0ADgAMAA4ADwAQABEAEgAQABIAEwAUABUAFgAUABYAFwA=";

/** 快通道的 GLB 样本字节（惰性解码，同 `MOCK_DOC_DOCX`）。 */
export const MOCK_DOC_GLB: Uint8Array = (() => {
  const bin = atob(GLB_BASE64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
})();
