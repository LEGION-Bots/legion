/**
 * 触发符识别 + 按键映射 —— 同样是纯函数（无 DOM、无 ProseMirror）。
 *
 * ⚠️ 这里有两条**真机才会显形**的硬约束，所以单独成层：
 *
 * ① **`/` 不是空白键** —— `editor/plugins.ts:139` 已经拿 `startsWith("/")`
 *    当 macOS/Linux 绝对路径。所以「`/` 触发面板」必须限定在**词首**，
 *    否则用户粘贴/输入 `C:/Users/...` 会一边弹面板一边变卡片。
 *    `parseTrigger` 的判据就是这条：`/` 前面不是空白 ⇒ 不触发。
 *
 * ② **全角** —— 中文输入法下 `>` 常打成 `＞`、`/` 打成 `／`。
 *    只认半角的话用户只会觉得「按了没反应」（这个坑在 #4 的设计稿阶段已经量到）。
 */

import type { PaletteMode } from "./types";

/** 面板开着时，一次按键该做什么。 */
export type PaletteIntent = "next" | "prev" | "pick" | "close" | "none";

/** 触发符识别结果。 */
export type Trigger = { mode: PaletteMode; query: string };

/** 单个按键 → 触发符。全角半角都认。不是触发符返回 `null`。 */
export function triggerOf(key: string): "/" | ">" | null {
	if (key === "/" || key === "／") return "/";
	if (key === ">" || key === "＞") return ">";
	return null;
}

/**
 * 从「光标前的文本」找出触发符的位置（阶段 3 需要绝对位置去**删除**它）。
 *
 * 跟 [`parseTrigger`] 同一套正则，只是多返回 `start` —— 触发符在 `before` 里的
 * **字符偏移**。选中候选后要删掉 `[start, before.length)` 这段，没有它就只能
 * 整行替换（会把前面的 `随便说点 ` 一起干掉）。
 *
 * ⚠️ `start` 是**相对 before 的偏移**，不是文档位置。宿主自己加 `$pos.start()`。
 */
export type LocatedTrigger = { mode: PaletteMode; query: string; start: number };

export function locateTrigger(before: string): LocatedTrigger | null {
	const m = /(?:^|\s)([/／>＞][^\s]*)$/.exec(before);
	if (!m) return null;
	const tok = m[1];
	// ⚠️ `m.index + m[0].length - tok.length` 而不是 `m.index` ——
	// 前缀那个空白字符属于 `m[0]` 但不属于 token。
	// 写成 `m.index` 的话「随便说点 /ver」的 start 会指向空格，删的时候连空格一起吃。
	const start = m.index + m[0].length - tok.length;
	const isSlash = tok[0] === "/" || tok[0] === "／";
	return { mode: isSlash ? "skill" : "command", query: tok.slice(1), start };
}

/**
 * 从「光标前的文本」判定面板该不该开、query 是什么。
 *
 * 规则：取光标前**最后一个词**（空白分隔）；它以触发符开头才算。
 *
 * | 输入（光标前） | 结果 |
 * |---|---|
 * | `/ver` | `{skill, "ver"}` |
 * | `随便说点 /ver` | `{skill, "ver"}` |
 * | `/` | `{skill, ""}` |
 * | `C:/Users/x` | `null` ← **路径不误触发**（`/` 不在词首）|
 * | `a/b` | `null` ← 同上 |
 * | `/pdf 报告` | `null` ← 打了空格 ⇒ 面板已结束 |
 * | `＞cd` | `{command, "cd"}` ← 全角 |
 */
export function parseTrigger(before: string): Trigger | null {
	// `(?:^|\s)` —— 词首才算；这是「路径不误触发」的唯一保证，别改成 anywhere。
	const m = /(?:^|\s)([/／>＞][^\s]*)$/.exec(before);
	if (!m) return null;
	const tok = m[1];
	const isSlash = tok[0] === "/" || tok[0] === "／";
	return { mode: isSlash ? "skill" : "command", query: tok.slice(1) };
}

/**
 * 面板开着时，按键 → 意图。
 *
 * ⚠️ `Enter` 在本面板开着时**永远不发送消息**：
 * 有候选就选中，一个候选都没有就关面板（用户按回车是想「算了」，不是想发出去）。
 * 这条是阶段 3 在 Milkdown 里拦 Enter 的依据。
 */
export function mapKey(key: string, opts: { itemCount: number }): PaletteIntent {
	switch (key) {
		case "ArrowDown":
			return "next";
		case "ArrowUp":
			return "prev";
		case "Tab":
			return opts.itemCount > 0 ? "next" : "none";
		case "Enter":
			return opts.itemCount > 0 ? "pick" : "close";
		case "Escape":
			return "close";
		default:
			return "none";
	}
}
