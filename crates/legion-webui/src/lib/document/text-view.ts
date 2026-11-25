/**
 * 「纯文本怎么放进 `<pre>`」—— 纯函数，**判据在这里，不在组件里**。
 *
 * ## 为什么要有截断（而且必须说出来）
 *
 * `<pre>{text}</pre>` 是把整份文本变成**一个**文本节点。10 MB 的日志塞进去，
 * 浏览器排版就会卡住 —— 用户看到的是「右栏卡死」，不是「文件太大」。
 *
 * 所以超过阈值只渲染前面一段，**并且明确告诉用户截了**。
 * 静默截断比卡死更糟：用户会以为文件就这么多。
 *
 * ## 为什么单独一个文件（而不是写在 `.svelte` 里）
 *
 * 写在组件里就只能靠「渲染一大段文本看输出」来测；抽出来之后
 * 阈值 / 边界（正好等于阈值、超一个字符）都是普通函数调用。
 * 分层见 AGENTS.md §2.3：判据是纯函数，组件只管画。
 */

/**
 * 渲染上限（**字符数**，不是字节数）。
 *
 * 决定排版代价的是节点里的字符量；1 M 字符 ≈ 一整本《红楼梦》。
 * 右栏这个宽度下，人也不会靠滚动读到一百万字符之外。
 */
export const TEXT_RENDER_LIMIT = 1_000_000;

/**
 * 按上限裁一刀。
 *
 * ⚠️ 边界是 `>`：**正好等于上限**时不截断（那份文件没超）。
 * 写成 `>=` 会让「刚好 1 M」的文件多显示一条没必要的提示。
 */
export function clampText(text: string): { shown: string; truncated: boolean } {
  if (text.length > TEXT_RENDER_LIMIT) {
    return { shown: text.slice(0, TEXT_RENDER_LIMIT), truncated: true };
  }
  return { shown: text, truncated: false };
}
