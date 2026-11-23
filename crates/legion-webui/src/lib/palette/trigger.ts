/**
 * 「文档长什么样 ⇒ 面板开不开」—— **纯函数，不碰 ProseMirror**（阶段 3）。
 *
 * ⚠️ 这里的核心决定：**面板开关不是我们自己维护的状态，而是从文本推导出来的。**
 *
 * 为什么（试过别的形状才定的）：
 *
 * | 方案 | 坏在哪 |
 * |---|---|
 * | 打 `/` 时置 `open = true`，Esc 时置 false | 用户按 Backspace 把 `/` 删了，面板还开着 —— 得在**每一个**改文本的路径上补一句 `close()`，漏一处就幽灵面板 |
 * | 监听 `markdownUpdated`（防抖） | 慢一拍：打完 `/v` 时面板里还是 `/` 的结果 |
 * | **从文本推导** | 面板永远跟文本一致，没有「第二份真相」 |
 *
 * 代价是 Esc：文本仍然是 `/ver`，推导出来还是该开。所以需要一个**抑制键**
 * （`dismissed`）—— 它只在「文本没变」时有效，用户再打一个字就自动失效。
 * 那个失效逻辑也**住这里**（返回 `dismissed` 的下一个值），否则宿主得自己想一遍，
 * 而那是「两处判据迟早漂」的典型形状。
 */

import { locateTrigger } from "./keys";
import type { PaletteMode } from "./types";

/** 面板当前的推导状态。 */
export type PaletteState =
	| { open: false }
	| {
			open: true;
			mode: PaletteMode;
			/** 触发符之后已经打出来的词 */
			query: string;
			/** 触发符在**段落内**的字符偏移（宿主加 `$pos.start()` 得文档位置）*/
			start: number;
	  };

export const CLOSED: PaletteState = { open: false };

/**
 * 一段文本 + 上一次的抑制键 ⇒ 面板该不该开。
 *
 * @param before 光标前、**同一段落内**的文本。叶子节点（附件卡）用 `\ufffc` 占位。
 *   那个字符不是空白 ⇒ `/[卡]ver` 不会误触发 —— 正是要的。
 * @param dismissed 上一次 Esc 记下的 token。`null` = 没有抑制。
 *
 * @returns `state` 是面板状态；`dismissed` 是**下一轮该存的值**
 *   （token 一变就自动清掉，宿主直接存回去就行）。
 */
export function resolveTrigger(
	before: string,
	dismissed: string | null
): { state: PaletteState; dismissed: string | null } {
	const t = locateTrigger(before);
	if (!t) {
		// 离开 token（打了空格 / 删掉了触发符 / 光标挪走）⇒ 抑制也跟着失效，
		// 否则「Esc 过一次，这一整段就再也弹不出来」。
		return { state: CLOSED, dismissed: null };
	}

	const key = tokenKey(t.mode, t.start);

	// token 变了 ⇒ 用户在继续编辑，Esc 的抑制不该继续生效。
	const isDismissed = dismissed !== null && dismissed === key;

	return {
		state: isDismissed
			? CLOSED
			: { open: true, mode: t.mode, query: t.query, start: t.start },
		dismissed: isDismissed ? key : null,
	};
}

/**
 * 抑制键的形状。
 *
 * ⚠️⚠️ **用 token 的「起点位置」，不是它打出来的字**（2026-11-23 真机实测改的）。
 *
 * 第一版是 `${mode}:${query}`（精确到字）—— 真机一按就露了：
 *
 * ```text
 * 打 /ver → Esc（面板关）→ Backspace（文本变 /ve）→ 面板又弹回来了
 * ```
 *
 * 而那条正是阶段 1 自己定下的判据（「Esc 后按 Backspace 不能弹回来」）。
 * 原因：query 一变，抑制键就对不上，被当成「新的一次触发」。
 *
 * 用 `start`（触发符在段落内的偏移）就对了：
 *
 * | 动作 | start | 结果 |
 * |---|---|---|
 * | `/ver` → Esc → Backspace → `/ve` | 还是 0 | **压制**（同一次触发）|
 * | `/ver` → 删掉触发符 → 重打 `/ver` | token 曾消失 ⇒ 抑制已清 | **重开** |
 * | `abc /ver` → 在前面加字 | 0 → 4 | 重开（位置变了，算新触发）|
 *
 * 代价：Esc 之后**在同一 token 里继续打字也不会弹**（要删到 token 消失重打）。
 * 这是有意的 —— 「我现在不想用面板」应该持续到用户真正重新触发为止。
 */
export function tokenKey(mode: PaletteMode, start: number): string {
	return `${mode}:${start}`;
}
