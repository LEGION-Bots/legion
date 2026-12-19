/**
 * MCP App 沙箱的 CSP —— 把 `resources/read` 带回来的 `_meta.ui.csp` 翻成
 * 真正的 `Content-Security-Policy`（mapping 照官方 `basic-host/serve.ts`）。
 *
 * ## 为什么需要它（阶段 1 硬前提）
 *
 * 真 Excalidraw 的 HTML 里 JS / CSS / 字体全从 `https://esm.sh` 加载，而它在
 * `contents[0]._meta.ui.csp` 里明确声明了这份白名单。之前我们：
 *
 * 1. Rust 的 `read_resource` 把 `_meta` 整块丢了（`UiResource` 只有 uri/mime/html）；
 * 2. Host 拿到 HTML 直接塞进 iframe，**没有任何 CSP** ⇒ 第三方 App 可以随便连外网。
 *
 * 现在两头都补上：`meta` 一路传到 `attachView`，再由 `withCspMeta` 把一条
 * `<meta http-equiv="Content-Security-Policy">` 插在 View 文档最前面。
 *
 * ## ⚠️ 为什么是 meta 不是 HTTP 头
 *
 * 官方 basic-host 用 HTTP 头（serve.ts 按 `?csp=` 发头），因为「头比 meta
 * 不可篡改」。但 legion 的 `sandbox.html` 是静态资源（dev 走 vite、真包走
 * tauri 内嵌协议），**没法按每个 App 的白名单动态发头** ⇒ 退一步用 meta。
 * 它挡的是「App 自己去连没声明的域名」这件实事；不是防「App 跟宿主同源
 * 时偷看宿主」（那是隔离那条线，G8）。
 *
 * ## 默认口径（规范原文）
 *
 * `resourceDomains` / `connectDomains` 省略或空 ⇒ **对应的指令走 `'none'`**
 * （安全默认），不是「不限」。
 */

import type { McpUiResourceCsp, McpUiResourcePermissions } from "$lib/ipc/contract";

/**
 * 一个域名条目里**绝对不能出现**的字符（照官方 `sanitizeCspDomains`）：
 * - `;` / 换行：切出下一条指令
 * - `'` / `"`：注入 CSP 关键字（如 `'unsafe-eval'`）
 * - 空格 / tab：一个条目里塞多个源
 *
 * 不合格的**整条丢掉**（不是转义）—— 这是白名单，宁可少一个也不放坏东西。
 */
const UNSAFE_DOMAIN = /[;\r\n'" \t]/;

/** 只留像样的域名条目；不是数组 ⇒ 空（跟 Rust 侧 `csp_domains` 同一个容错口径） */
export function sanitizeCspDomains(domains?: string[] | null): string[] {
  if (!Array.isArray(domains)) return [];
  return domains.filter(
    (d): d is string => typeof d === "string" && d.length > 0 && !UNSAFE_DOMAIN.test(d),
  );
}

/**
 * 拼出 CSP 的内容串（不含 `<meta …>` 外壳）。
 *
 * 指令表照抄官方 `examples/basic-host/serve.ts` 的 `buildCspHeader`：
 * 允许同源 + inline（打包过的 App 需要），外网来源只看声明的那几个白名单。
 */
export function buildCspContent(csp?: McpUiResourceCsp | null): string {
  const resource = sanitizeCspDomains(csp?.resourceDomains).join(" ");
  const connect = sanitizeCspDomains(csp?.connectDomains).join(" ");
  const frame = sanitizeCspDomains(csp?.frameDomains).join(" ");
  const base = sanitizeCspDomains(csp?.baseUriDomains).join(" ");
  const directives = [
    "default-src 'self' 'unsafe-inline'",
    `script-src 'self' 'unsafe-inline' 'unsafe-eval' blob: data: ${resource}`.trim(),
    `style-src 'self' 'unsafe-inline' blob: data: ${resource}`.trim(),
    `img-src 'self' data: blob: ${resource}`.trim(),
    `font-src 'self' data: blob: ${resource}`.trim(),
    `media-src 'self' data: blob: ${resource}`.trim(),
    `connect-src 'self' ${connect}`.trim(),
    `worker-src 'self' blob: ${resource}`.trim(),
    frame ? `frame-src ${frame}` : "frame-src 'none'",
    "object-src 'none'",
    base ? `base-uri ${base}` : "base-uri 'none'",
  ];
  return directives.join("; ");
}

/**
 * 把 CSP `<meta>` 插进 HTML —— **紧跟在 `<!doctype>` 后面**（没有 doctype 就放最前面）。
 *
 * ## ⚠️ 为什么不是「插进 `<head>` 里」
 *
 * 最早写的是 `/<head\b[^>]*>/` 正则找位置插。但 HTML 是**第三方 server 给的**：
 * 如果它开头写个 `<!-- <head> -->` 再放真内容，正则就会把 meta 插进注释里
 * ⇒ CSP 静默不生效（又是「探针/防线看起来在、其实没接上」那种）。
 *
 * ⇒ 不依赖 HTML 里有没有 `<head>`：直接摆在最前面。按 HTML 解析规则，
 * 文档开头的 `<meta>` 会被入到 `<head>` 里（「before html」遇到 meta ⇒ 建 html/head
 * 后重新处理该 token）——既不过时也不依赖 server 的写法。
 *
 * ⚠️ content 不用 HTML 转义：域名已经过 [`sanitizeCspDomains`]（引号全被拒），
 * 指令串里只有单引号和空格 —— 放在双引号属性里是安全的。
 */
export function withCspMeta(html: string, csp?: McpUiResourceCsp | null): string {
  const meta = `<meta http-equiv="Content-Security-Policy" content="${buildCspContent(csp)}">`;
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html);
  const at = doctype ? doctype.index + doctype[0].length : 0;
  return `${html.slice(0, at)}${meta}${html.slice(at)}`;
}

/**
 * 把 Rust 侧的布尔形态权限（`{clipboardWrite: true}`）翻成 ext-apps 规范的
 * `{ clipboardWrite: {} }`（键存在 = 要这个权限）—— `sendSandboxResourceReady`
 * 的参数类型要的是后者。
 *
 * 一个都没要 ⇒ `undefined`（不是空对象，别让沙箱按「有权限」去设 allow）。
 */
export function toSpecPermissions(
  p?: McpUiResourcePermissions | null,
): { camera?: {}; microphone?: {}; geolocation?: {}; clipboardWrite?: {} } | undefined {
  if (!p) return undefined;
  const out: { camera?: {}; microphone?: {}; geolocation?: {}; clipboardWrite?: {} } = {};
  if (p.camera) out.camera = {};
  if (p.microphone) out.microphone = {};
  if (p.geolocation) out.geolocation = {};
  if (p.clipboardWrite) out.clipboardWrite = {};
  return Object.keys(out).length > 0 ? out : undefined;
}
