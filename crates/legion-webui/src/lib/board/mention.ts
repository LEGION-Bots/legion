/**
 * 部门白板正文的 `@` 候选 —— **纯逻辑**（无 DOM，可单测）。
 *
 * ## 判据跟后端 `legion-ides/src/board_notify.rs::mentioned_members` 对齐
 *
 * | 写法 | 叫醒谁 |
 * |---|---|
 * | `@<成员 id>` | 那个成员（**只认成员 id**，昵称不算 —— 写 `@李维斯` 不会叫醒 leevirs） |
 * | `@all` | 本部门全员（除自己）；**优先于成员 id 匹配** |
 * | `@user` | user（成员表里全是 agent id） |
 *
 * `@` 前面不能是 id 字符 / `@`（否则是邮箱 `a@cet`）；`@id` 后面不能紧跟 id 字符
 * （`@cet请看` 命中，`@cet2` 不命中 `cet`）。
 *
 * ## 为什么候选只有「本部门成员 + all」
 *
 * - 不列其它部门的 agent：后端只按 `section.members` 匹配，列了也醒不了。
 * - 不列 `user`：白板界面的作者就是 user 本人，`@user` 不会叫醒任何人（后端会排掉自己）。
 */

import type { RosterEntry } from "./model";

/** 后端 `is_id_char`：ASCII 字母数字 / `_` / `-` / `.` */
const ID_CHAR = /[A-Za-z0-9_.-]/;

/** 一次 `@` 补全的区间：`start` 是 `@` 的下标，`end` 是光标位（已打字的 query 末尾）。 */
export type MentionSpan = { start: number; end: number; query: string };

export type MentionCandidate = {
  /** 插进正文的 id：成员 id，或 `all` */
  id: string;
  /** 列表里显示的名字 */
  label: string;
  kind: "member" | "all";
  avatar?: string;
  avatarSpec?: RosterEntry["avatarSpec"];
};

/**
 * 光标处是不是落在一次 `@…` 里 —— 是就返回区间，不是返回 `null`。
 *
 * `@` 与光标之间**不能有空白**（有 ⇒ 用户打完这个词了，不该再弹）。
 * 允许中文（按昵称过滤）：`@李维` → query `李维`。
 */
export function mentionSpanAt(text: string, caret: number): MentionSpan | null {
  if (caret < 0 || caret > text.length) return null;
  let i = caret - 1;
  while (i >= 0) {
    const ch = text[i]!;
    if (ch === "@") break;
    if (/\s/.test(ch)) return null;
    i -= 1;
  }
  if (i < 0) return null;
  // `@` 前面是 id 字符 / `@` ⇒ 是邮箱或 `@@`，不算触发
  if (i > 0) {
    const prev = text[i - 1]!;
    if (ID_CHAR.test(prev) || prev === "@") return null;
  }
  return { start: i, end: caret, query: text.slice(i + 1, caret) };
}

/**
 * 按 query 过滤候选：本部门成员（按 `section.members` 顺序）+ 末尾一个 `all`。
 *
 * 过滤是**大小写不敏感的子串**：id 或 display label 命中都算
 * （label 是 `Nickname(ID)`，所以中文昵称和 id 都能搜）。
 */
export function mentionCandidates(
  members: RosterEntry[],
  query: string,
  allLabel: string,
): MentionCandidate[] {
  const q = query.trim().toLowerCase();
  const out: MentionCandidate[] = [];
  for (const m of members) {
    // ⚠️ `@all` 在后端优先于成员 id 匹配 —— 真有个成员叫 all，@all 也是「全员」
    if (m.id === "all") continue;
    if (!q || m.id.toLowerCase().includes(q) || m.label.toLowerCase().includes(q)) {
      out.push({
        kind: "member",
        id: m.id,
        label: m.label,
        avatar: m.avatar,
        avatarSpec: m.avatarSpec,
      });
    }
  }
  if (!q || "all".includes(q) || allLabel.toLowerCase().includes(q)) {
    out.push({ kind: "all", id: "all", label: allLabel });
  }
  return out;
}

/**
 * 把 `[span.start, span.end)`（`@…` 那一段）换成 `@<id>`，返回新正文与新光标位。
 *
 * 后面紧跟 id 字符（或已到句尾）就补一个空格 —— 否则 `@cet` 会和后面的字母黏成
 * 一个 id，后端那条边界判据就不认了（`@cet2` 不命中 `cet`）。
 */
export function applyMention(
  text: string,
  span: MentionSpan,
  id: string,
): { text: string; caret: number } {
  const before = text.slice(0, span.start);
  const after = text.slice(span.end);
  const needSpace = after.length === 0 || ID_CHAR.test(after[0]!);
  const insert = `@${id}${needSpace ? " " : ""}`;
  return { text: before + insert + after, caret: before.length + insert.length };
}

/**
 * `section.members`（id 列表，顺序有意义）→ 带显示名的 roster 行。
 *
 * 名单里有、roster 里没有的（profile 已移除 / 还没加载完）**退化成裸 id** ——
 * 照 `labelOf` 的口径，别把这人从候选里吞掉。
 */
export function sectionMentionRoster(memberIds: string[], roster: RosterEntry[]): RosterEntry[] {
  const byId = new Map(roster.map((r) => [r.id, r]));
  return memberIds.map((id) => byId.get(id) ?? { id, label: id });
}
