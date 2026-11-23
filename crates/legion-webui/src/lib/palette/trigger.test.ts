/**
 * 阶段 3 的**判据层**：`locateTrigger` + `resolveTrigger`。
 *
 * ⚠️ 这两个是「面板开不开、在哪儿」的**唯一判据** —— ProseMirror 那边
 * （`editor/plugins.ts` 的 `snapshotTrigger`）只是把它们套上文档坐标。
 * 所以这层测不透，真机上就是「有时候弹有时候不弹」，而那种 bug 没人能稳复现。
 */

import { describe, expect, it } from "vitest";
import { locateTrigger, parseTrigger } from "./keys";
import { CLOSED, resolveTrigger, tokenKey } from "./trigger";

describe("locateTrigger", () => {
	it("记录触发符在 before 里的偏移（宿主靠它算删除范围）", () => {
		expect(locateTrigger("/ver")).toEqual({ mode: "skill", query: "ver", start: 0 });
	});

	/**
	 * ⚠️⚠️ **这条是本文件最容易被写错的一条。**
	 *
	 * 正则 `(?:^|\s)([/>][^\s]*)$` 的 `m[0]` **包含**前面那个空白字符，
	 * 但 token 不含它。写成 `start = m.index` 的话，「随便说点 /ver」的
	 * start 指向空格 ⇒ 选中技能后会把那个空格一起删掉：
	 *
	 * ```text
	 * 随便说点 /ver  →  随便说点[卡]     ← 说点和卡粘住了
	 * ```
	 *
	 * 正确是 `m.index + m[0].length - tok.length` ⇒ 只剩 `随便说点 [卡]`。
	 */
	it("token 前有空格时，start 指向触发符而不是空格", () => {
		const before = "随便说点 /ver";
		const t = locateTrigger(before);
		expect(t).not.toBeNull();
		expect(t!.start).toBe(5); // 「随便说点」4 字 + 1 空格
		expect(before[t!.start]).toBe("/");
	});

	it("全角也算（中文输入法的 ／ ＞）", () => {
		expect(locateTrigger("／ver")).toEqual({ mode: "skill", query: "ver", start: 0 });
		expect(locateTrigger("＞cd")).toEqual({ mode: "command", query: "cd", start: 0 });
	});

	it("路径不误触发（/ 不在词首）", () => {
		expect(locateTrigger("C:/Users/x")).toBeNull();
		expect(locateTrigger("a/b")).toBeNull();
	});

	it("打了空格 ⇒ 不再是 token", () => {
		expect(locateTrigger("/pdf 报告")).toBeNull();
	});

	/**
	 * ⚠️ 附件卡在 `textBetween` 里是 `\ufffc`。它**不是空白** ⇒
	 * 卡片后面的 `/ver` 不算词首，不该触发。
	 *
	 * 这条守的是「用户插了一本书再打 `/` 会弹面板」——
	 * 而那时他其实是在写正文。
	 */
	it("卡片（\\ufffc）后面的 / 不算词首", () => {
		expect(locateTrigger("\ufffc/ver")).toBeNull();
		expect(locateTrigger("\ufffc /ver")).toEqual({ mode: "skill", query: "ver", start: 2 });
	});

	/**
	 * `parseTrigger` 是阶段 1 就有的老 API（面板组件还在用）。
	 * 两个函数**必须同源** —— 分成两套正则的话，面板显示的 query 和
	 * 实际删除的范围会对不上。
	 */
	it("跟 parseTrigger 同源（同一套正则，结果一致）", () => {
		for (const s of ["/ver", "随便说点 /ver", "／ver", "＞cd", "/", "C:/x", "/pdf 报"]) {
			const a = parseTrigger(s);
			const b = locateTrigger(s);
			if (a === null) {
				expect(b, s).toBeNull();
			} else {
				expect(b, s).toEqual({ mode: a.mode, query: a.query, start: expect.any(Number) });
			}
		}
	});
});

describe("resolveTrigger", () => {
	it("普通触发 / 打开，没有抑制", () => {
		const r = resolveTrigger("/ver", null);
		expect(r.state).toEqual({ open: true, mode: "skill", query: "ver", start: 0 });
		expect(r.dismissed).toBeNull();
	});

	it("不是触发符 ⇒ 关", () => {
		expect(resolveTrigger("你好", null).state).toEqual(CLOSED);
		expect(resolveTrigger("a/b", null).state).toEqual(CLOSED);
	});

	/** ⭐ 主行为：Esc 之后同一个词不重开。 */
	it("抑制键相同 ⇒ 不开", () => {
		const key = tokenKey("skill", 0);
		expect(resolveTrigger("/ver", key).state).toEqual(CLOSED);
	});

	/**
	 * ⭐⭐ **主验收：Esc → Backspace，面板不许弹回来。**
	 *
	 * 这条是真机实测抽出来的（2026-11-23）。第一版抑制键用 `mode:query`，
	 * 删一个字 query 就变了 ⇒ 面板又弹回来。而那正是阶段 1 自己定了要防的事：
	 * 用户会觉得「Esc 坏了」。
	 *
	 * 判据改成 `mode:start`（token 的**位置**，不是它打出来的字）。
	 */
	it("Esc 之后删一个字 ⇒ 仍然压制（不能弹回来）", () => {
		const key = tokenKey("skill", 0);
		expect(resolveTrigger("/ve", key).state).toEqual(CLOSED);
		expect(resolveTrigger("/v", key).state).toEqual(CLOSED);
		expect(resolveTrigger("/", key).state).toEqual(CLOSED);
	});

	/** Esc 之后继续打（同 token）也不弹 —— 那是同一个 token 的生命周期。 */
	it("Esc 之后继续打字 ⇒ 仍压制", () => {
		const key = tokenKey("skill", 0);
		expect(resolveTrigger("/vers", key).state).toEqual(CLOSED);
		// 返回值也是「继续压制」，宿主存回去就行
		expect(resolveTrigger("/vers", key).dismissed).toBe(key);
	});

	/**
	 * ⚠️ **离开 token 时抑制必须清掉**，否则「Esc 过一次，这一整段就再也弹不出来」。
	 *
	 * 不清的话：Esc 掉 `/ver` → 打空格（面板关）→ 再打 `/ver`，抑制键还留着。
	 */
	it("离开 token（打空格）⇒ 抑制清掉，再进同一个词会重新弹", () => {
		const key = tokenKey("skill", 0);
		const left = resolveTrigger("/ver 报告", key);
		expect(left.state).toEqual(CLOSED);
		expect(left.dismissed).toBeNull();

		// 回到同一个 token —— 抑制已经没了
		const back = resolveTrigger("/ver", left.dismissed);
		expect(back.state).toMatchObject({ open: true, query: "ver" });
	});

	/**
	 * ⚠️ **删掉触发符再打** ⇒ 重开（真机里这是用户「想重新用面板」的正常路径）。
	 *
	 * 中间那一步 token 没了（`dismissed` 被清）⇒ 再打 `/ver` 就是新触发。
	 */
	it("删光重打 ⇒ 重开", () => {
		const key = tokenKey("skill", 0);
		expect(resolveTrigger("/ver", key).state).toEqual(CLOSED);
		// 删到只剩光标（空段落）
		const empty = resolveTrigger("", key);
		expect(empty.dismissed).toBeNull();
		// 重打
		expect(resolveTrigger("/ver", empty.dismissed).state).toMatchObject({ open: true });
	});

	/**
	 * ⚠️ **位置变了 = 新触发** —— 同一段文本、不同位置不该继承抑制。
	 *
	 * 用户在 `/ver` **前面**加字（`abc /ver`），那是另一个词位。
	 */
	it("同一段字但位置变了 ⇒ 算新触发", () => {
		const atZero = tokenKey("skill", 0);
		expect(resolveTrigger("abc /ver", atZero).state).toMatchObject({ open: true });
	});

	/** `/ver` 和 `>ver` 是两次不同的 Esc —— 抑制键带 mode。 */
	it("mode 不同 ⇒ 不共享抑制", () => {
		const slashKey = tokenKey("skill", 0);
		// 注意：`>` 在阶段 3 里插件层不接，但纯函数层该如实反映
		expect(resolveTrigger(">ver", slashKey).state).toMatchObject({
			open: true,
			mode: "command",
		});
	});

	it("tokenKey 带 mode 和起点位置", () => {
		expect(tokenKey("skill", 0)).toBe("skill:0");
		expect(tokenKey("skill", 5)).toBe("skill:5");
		expect(tokenKey("command", 0)).toBe("command:0");
	});
});
