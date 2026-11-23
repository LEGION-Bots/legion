/**
 * `list_skills` 的返回 → 面板候选项。**唯一入口**。
 *
 * ⚠️ 为什么要这一层（而不是在宿主里 `.map()` 一下）：
 *
 * 「面板里的候选从哪来」这个问题的答案必须只有一处。宿主两处（`ChatPane` 的
 * composer、将来的 `@` 文件补全）各写一遍 map，就会各写一遍过滤 ——
 * 而过滤是最容易「顺手加一条 if」的地方。
 *
 * ⚠️ **这里不许过滤任何一本。**
 *
 * `summary` 为空的本仍然要进候选：43 本真技能里 9 本没写 description，
 * 而它们**真的能用**。按 summary 过滤 = 那 21% 在面板里看不到、
 * 但 agent 那边照样有 —— 用户视角是「面板说没有，agent 却会用」，最难查的那种。
 * （同一个病在感知块那边已经踩过一次，见 `SkillSource::scan` 的注释。）
 */

import type { SkillCatalog } from "$lib/ipc/contract.js";
import type { SkillEntry } from "./types.js";

/**
 * 把 IPC 返回的清单转成面板候选项，**保持 IPC 给的顺序**（已按 name 升序）。
 *
 * ⚠️ 别在这里重排：顺序的判据在 Rust（`sort_skills`），前端再排一次 =
 * 同一件事两处维护，而且面板顺序会跟感知块不一致。
 */
export function toPaletteEntries(catalog: SkillCatalog): SkillEntry[] {
	return catalog.skills.map((s) => ({
		kind: "skill" as const,
		name: s.name,
		summary: s.summary,
		path: s.path,
	}));
}
