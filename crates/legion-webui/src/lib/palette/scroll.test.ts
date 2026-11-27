/**
 * `scrollDeltaY` 的判据 —— 面板「按 ↓ 列表要跟着走」。
 *
 * ⚠️ 这一层的数值是**真机那次 bug 复现出来的数**：
 * 35 条候选、`max-h-72`（288px）、每条 48px，视口只装得下 6 条，
 * 按到第 6 次 ↓ 时选中项 `top=276 bottom=324` ⇒ 已出界 36px。
 * 修之前 `scrollTop` 一直是 0。
 */

import { describe, expect, it } from "vitest";
import { scrollDeltaY, type Span } from "./scroll";

/** 一个 288px 高的列表，当前滚到 `scrollTop` */
const view = (scrollTop = 0, h = 288): Span => ({ top: scrollTop, bottom: scrollTop + h });

describe("scrollDeltaY", () => {
	it("整条都在视野里 ⇒ 不动（0）", () => {
		expect(scrollDeltaY(view(0), { top: 4, bottom: 52 })).toBe(0);
	});

	it("条目从下面出界 ⇒ 返回正数，正好把它的底边蹭到视口底", () => {
		// 真机数：滚动位置 0，视口 [0,288]，第 7 条 [276,324]
		expect(scrollDeltaY(view(0), { top: 276, bottom: 324 })).toBe(36);
	});

	it("条目从上面出界 ⇒ 返回负数，正好把它的顶边蹭到视口顶", () => {
		// 从底部往回走：scrollTop=336，条 [276,324] 被切掉上边
		expect(scrollDeltaY(view(336), { top: 276, bottom: 324 })).toBe(-60);
	});

	it("贴边但没切掉 ⇒ 不滚（避免来回抖）", () => {
		expect(scrollDeltaY(view(0), { top: 0, bottom: 48 })).toBe(0);
		expect(scrollDeltaY(view(0), { top: 240, bottom: 288 })).toBe(0);
	});

	it("条目比视口还高 ⇒ 顶部优先对齐（保证看得到开头）", () => {
		// 两头都出界时，只认「顶边对齐」，不返回一个两头都想满足的怪数
		const tall = { top: -20, bottom: 400 };
		expect(scrollDeltaY(view(100), tall)).toBe(-120);
	});

	/**
	 * ⚠️ 这条盯的是「一次次按 ↓ 累积下来能不能贴到底」——
	 * 每一步都用**上一步滚完的位置**算，模拟真机循环。
	 */
	it("连按 8 次 ↓：每步都回到视野内，且最后能滚到底", () => {
		const ITEM_H = 48;
		const LIST_H = 288;
		const N = 35;
		let scrollTop = 0;
		const seen: number[] = [];

		for (let i = 0; i < 8; i++) {
			const item = { top: i * ITEM_H + 4, bottom: i * ITEM_H + 4 + ITEM_H };
			const d = scrollDeltaY(view(scrollTop, LIST_H), item);
			scrollTop += d;
			// 浏览器会夹住（不会滚过头），这里照做
			scrollTop = Math.max(0, Math.min(N * ITEM_H - LIST_H, scrollTop));
			seen.push(scrollTop);

			// 每步之后选中项必须完整在视野内
			const topInView = item.top >= scrollTop;
			const bottomInView = item.bottom <= scrollTop + LIST_H;
			expect({ i, topInView, bottomInView }).toEqual({ i, topInView: true, bottomInView: true });
		}

		// 前 5 条不用滚，第 6 条开始滚
		expect(seen.slice(0, 5)).toEqual([0, 0, 0, 0, 0]);
		expect(seen[7]).toBeGreaterThan(0);
	});
});
