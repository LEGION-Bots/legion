/**
 * 文件卡的**两行文字**怎么算（#1285）—— 纯函数，无 DOM、无 IPC。
 *
 * 为什么单独一个文件：两个消费者都要它，而且方向相反 ——
 *
 * | 消费者 | 要什么 |
 * |---|---|
 * | `path-cards.ts`（`[]()` → 卡片） | `shortenPath` + `cardLabel` |
 * | `img-fallback.ts`（`![]()` → 卡片） | 只要 `shortenPath`（名字来自 alt） |
 *
 * 放在 `path-cards.ts` 里的话，`img-fallback` 就得反向 import 它 ——
 * 而 `path-cards` 已经 import 了 `img-fallback`（`replaceWithCard`）⇒ 循环。
 * 拆成叶子模块，两边都往下指。
 */

/** 路径分隔符（两个都认 —— Windows 的反斜杠在 md 里很常见） */
const PATH_SEP = /[\\/]/;

/** caption 保留几段（`…/workspace/rush/out/x.dmg` → `out/x.dmg`） */
export const KEEP_SEGMENTS = 2;

/**
 * 把绝对路径缩成**能塞进 250px 卡片**的形状：留最后 N 段，前面用 `…` 顶掉。
 *
 * 为什么不是「相对 agent 家目录」：那要先让前端拿到会话工作目录 / 家目录
 * （两条新 IPC），而**收益只有前缀不同** —— 尾巴才是人认东西的地方。
 * 完整路径本来就在 `title`（原生 tooltip）里，鼠标一悬停就有。
 */
export function shortenPath(path: string, keep = KEEP_SEGMENTS): string {
  const win = path.includes("\\");
  const parts = path.split(PATH_SEP).filter(Boolean);
  if (parts.length <= keep) return path;
  const sep = win ? "\\" : "/";
  return `…${sep}${parts.slice(-keep).join(sep)}`;
}

/**
 * 卡片标题：链接文字**不像路径**就用它，否则退回家文件名。
 *
 * `[季度报告](C:\x\a.pdf)` → `季度报告`
 * `[C:\x\a.pdf](C:\x\a.pdf)` / 裸 URL 自动链接 → `a.pdf`（否则整条路径把卡撑爆）
 *
 * ⚠️ 只判「文字里有没有分隔符」，不判它是不是真路径 —— 那要问
 * `classifyLinkHref`（`C:\x` 这种 Windows 盘符它才认）。这里够用：
 * 一个正常的人话标题不会带 `/` 或 `\`。
 */
export function cardLabel(text: string, path: string): string {
  const trimmed = text.trim();
  if (trimmed && !PATH_SEP.test(trimmed)) return trimmed;
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const name = i >= 0 ? path.slice(i + 1) : path;
  return name || "—";
}
