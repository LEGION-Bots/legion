/**
 * 触发符识别 + 按键映射 —— 同样是纯函数（无 DOM、无 ProseMirror）。
 *
 * ⚠️ 这里有**三条真机才会显形**的硬约束，所以单独成层：
 *
 * ① **`/` 不是空白键** —— `editor/plugins.ts:139` 已经拿 `startsWith("/")`
 *    当 macOS/Linux 绝对路径。所以「`/` 触发面板」必须限定在**词首**，
 *    否则用户粘贴/输入 `C:/Users/...` 会一边弹面板一边变卡片。
 *    `parseTrigger` 的判据就是这条：`/` 前面不是空白 ⇒ 不触发。
 *
 * ② **全角** —— 中文输入法下 `>` 常打成 `＞`、`/` 打成 `／`。
 *    只认半角的话用户只会觉得「按了没反应」（这个坑在 #4 的设计稿阶段已经量到）。
 *
 * ③ **`@` 反向依赖 ① 的规则，且代价更大**（2026-11-24，#923）。
 *
 *    `@` 本身是**词中合法**的（`报告@2025.pdf`、`xuan@example.com`），看起来
 *    它不该像 `/` 那样限词首。但 `@` 触发的是**系统模态框**（`pickFiles`），
 *    不是浮层面板：误触发一次 = 抢走整个焦点、用户必须先关掉才能继续打字。
 *
 *    ⇒ 两害相权，`@` **必须词首限定**（跟 `/` 同一条正则）。代价写在这里，
 *    别让用户自己撞：行首打一个 `@` 符号（例如想说 `@someone`）**会弹对话框**。
 *    取消即可，但那确实是一次打断 —— 若实测扰民，改成「`@` 后必须跟非空白才弹」。
 */

import type { PaletteMode } from "./types";

/** 面板开着时，一次按键该做什么。 */
export type PaletteIntent = "next" | "prev" | "pick" | "pin" | "close" | "none";

/** 触发符识别结果。 */
export type Trigger = { mode: PaletteMode; query: string };

/**
 * 触发符字符类（半角 + 全角）—— `parseTrigger` / `locateTrigger` **共用一份**。
 *
 * ⚠️ 分开写两份字符类的话，加第三个触发符时必然只改一处，
 * 于是「面板能开、但删不掉触发符」或反之 —— 两处看起来都对。
 */
const TRIGGER = "[/／>＞@＠]";

/** 单个按键 → 触发符。全角半角都认。不是触发符返回 `null`。 */
export function triggerOf(key: string): "/" | ">" | "@" | null {
	if (key === "/" || key === "／") return "/";
	if (key === ">" || key === "＞") return ">";
	if (key === "@" || key === "＠") return "@";
	return null;
}

/**
 * 半角触发符 → 形态。
 *
 * ⚠️ 不可达分支 **必须抛** 而不是回落成某个默认值：
 * 以后有人往 `TRIGGER` 里加了字符却忘了同步这里，静默当 `file` 的后果是
 * 「打一个新触发符弹系统对话框」，而代码看上去完全正常。
 */
function modeOf(ch: string): PaletteMode {
	const t = triggerOf(ch);
	if (t === "/") return "skill";
	if (t === ">") return "command";
	if (t === "@") return "file";
	// i18n-exempt: 开发者错误（不可达分支），只会在开发期炸出来，不会上屏给用户看。
	throw new Error(`modeOf：${ch} 不是触发符（TRIGGER 与 modeOf 不同步了）`);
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
	const m = new RegExp(`(?:^|\\s)(${TRIGGER}[^\\s]*)$`).exec(before);
	if (!m) return null;
	const tok = m[1];
	// ⚠️ `m.index + m[0].length - tok.length` 而不是 `m.index` ——
	// 前缀那个空白字符属于 `m[0]` 但不属于 token。
	// 写成 `m.index` 的话「随便说点 /ver」的 start 会指向空格，删的时候连空格一起吃。
	const start = m.index + m[0].length - tok.length;
	return { mode: modeOf(tok[0]), query: tok.slice(1), start };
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
	// ⚠️ 对 `@` 同样成立且**更不能松**：它弹的是系统模态框，误触发 = 抢焦点。
	const m = new RegExp(`(?:^|\\s)(${TRIGGER}[^\\s]*)$`).exec(before);
	if (!m) return null;
	const tok = m[1];
	return { mode: modeOf(tok[0]), query: tok.slice(1) };
}

/**
 * 面板开着时，按键 → 意图。
 *
 * ⚠️ `Enter` 在本面板开着时**永远不发送消息**：
 * 有候选就选中，一个候选都没有就关面板（用户按回车是想「算了」，不是想发出去）。
 * 这条是阶段 3 在 Milkdown 里拦 Enter 的依据。
 *
 * ## ⚠️ `Tab` = 钉住（2026-11-30 改，不再是「下移」）
 *
 * 煊拍板：「上下移动已经给方向键了，我方向键就可以上下移动。tab 下移其实多余了。」
 *
 * `Tab` 原本映射成 `next`（按一下就往下移一格）—— 跟 `ArrowDown` **完全重叠**，
 * 是个冗余键位。现在改成 `pin`：把当前选中的技能钉到输入框上方。
 *
 * 代价（写在明处，别让用户自己撞）：
 * · 习惯用 Tab 翻候选的人要改成 ↓（↓ 一直都在，没变）
 * · 旧测试 `expect(mapKey("Tab", { itemCount: 3 })).toBe("next")` 同步改掉了
 *
 * ⚠️ `pin` 只对**真技能**有意义（兜底模板「帮我找 XX 技能」不是技能，钉它没意义）。
 * `mapKey` 这层看不见条目类型，所以它照样返回 `pin`；
 * 「这条能不能钉」由 `TriggerPalette.applyIntent` 判 —— 不能钉时**降级成 `next`**，
 * 而不是静默吞掉（吞掉 = 用户按 Tab 没反应，最难查的一类）。
 */
export function mapKey(key: string, opts: { itemCount: number }): PaletteIntent {
	switch (key) {
		case "ArrowDown":
			return "next";
		case "ArrowUp":
			return "prev";
		case "Tab":
			return opts.itemCount > 0 ? "pin" : "none";
		case "Enter":
			return opts.itemCount > 0 ? "pick" : "close";
		case "Escape":
			return "close";
		default:
			return "none";
	}
}
