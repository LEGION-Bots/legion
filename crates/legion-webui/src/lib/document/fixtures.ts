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
