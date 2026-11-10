import type { HubEntry } from "./types";

/**
 * 多源合并 —— 按 `name` 去重。
 *
 * ## 谁来当赢家（按顺序比，第一个分出结果的就定）
 *
 * | # | 判据 | 理由 |
 * |---|---|---|
 * | 1 | `isLatest === true` 的胜 | registry 自己说「这是最新版本」。同名多版本时**只有它能上架** |
 * | 2 | 先出现的胜 | 同版本重复（两个源都收录了它）⇒ 没有理由覆盖 |
 * | 3 | `isLatest === undefined` 排在 `false` 前 | 未知 ≠ 旧。把未知当旧会**静默地把自定义源的条目全判负** |
 *
 * ## ⚠️ 为什么冲突要显式交出去（`conflicts`）
 *
 * 两个源给同名 server 不同的 URL / 版本，是**真实会发生**的事（内网 fork、
 * 官方源还没同步）。静默取第一条的后果：用户以为装的是自己源里那个，
 * 实际是官方源那个 —— 而界面上没有任何差别。
 *
 * ⇒ 不覆盖、不合并字段（合并出来的东西**哪个源都不认**），
 * 只把「这里撞了」交出去，由界面去说（或将来由用户拍板）。
 */

export type MergeConflict = {
  /** 撞了的去重键 */
  name: string;
  /** 最终留下来那条的源 */
  kept: string;
  /** 被顶掉的各条的源（按出现顺序） */
  dropped: string[];
  /**
   * 顶掉它们的原因，界面可以直接拿去解释：
   * - `"superseded"`：赢家 `isLatest === true`，其余不是
   * - `"duplicate"`：两边状态一样，按「先出现者胜」
   */
  reason: "superseded" | "duplicate";
};

export type MergeResult = {
  entries: HubEntry[];
  conflicts: MergeConflict[];
};

export function mergeEntriesDetailed(groups: HubEntry[][]): MergeResult {
  /** name ⇒ { winner, losers, reason } */
  const byName = new Map<
    string,
    { winner: HubEntry; dropped: HubEntry[]; reason: MergeConflict["reason"] }
  >();
  const order: string[] = [];

  for (const group of groups) {
    for (const entry of group) {
      const existing = byName.get(entry.name);
      if (!existing) {
        byName.set(entry.name, { winner: entry, dropped: [], reason: "duplicate" });
        order.push(entry.name);
        continue;
      }

      const winnerIsLatest = existing.winner.isLatest === true;
      const challengerIsLatest = entry.isLatest === true;

      if (challengerIsLatest && !winnerIsLatest) {
        // 后来的更「新」⇒ 顶掉前面的，但前面那条要记下来（不是无声无息）
        existing.dropped.push(existing.winner);
        existing.winner = entry;
        existing.reason = "superseded";
      } else {
        existing.dropped.push(entry);
        if (winnerIsLatest && !challengerIsLatest) existing.reason = "superseded";
      }
    }
  }

  const entries: HubEntry[] = [];
  const conflicts: MergeConflict[] = [];
  for (const name of order) {
    const { winner, dropped, reason } = byName.get(name)!;
    entries.push(winner);
    if (dropped.length > 0) {
      conflicts.push({
        name,
        kept: winner.source,
        dropped: dropped.map((e) => e.source),
        reason,
      });
    }
  }

  return { entries, conflicts };
}

/** 只要结果时用它。⚠️ 冲突就丢了 —— 界面要解释冲突必须用 `mergeEntriesDetailed` */
export function mergeEntries(groups: HubEntry[][]): HubEntry[] {
  return mergeEntriesDetailed(groups).entries;
}
