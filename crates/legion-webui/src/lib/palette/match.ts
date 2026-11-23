/**
 * 过滤 + 排序 —— 面板的**判据层**（纯函数，无 DOM）。
 *
 * ⚠️ 这里最容易坏的不是「排序好不好看」，是**兜底能不能可靠出现**：
 * 只要过滤松一点，用户搜 `pdf`（本地没有这本技能）时会被一本不相干的技能
 * 蒙混命中 ⇒ 那两条「装 / 建」永远不出来 ⇒ 用户看到的是一个「假装有结果」的面板。
 *
 * ⇒ 所以**故意不做子序列（跳字）匹配**。`vd` 不会匹配 `verify-discipline`。
 * 代价是硬核用户打缩写时多打几个字；换来的是「搜不到」这三个字**说得出就作数**。
 * （判断依据：#4 的定位是「让不懂的用户也会用」，不是给硬核用户省按键。）
 */

import type { PaletteEntry, TemplateEntry } from "./types";

/** 命中结果。`hits` 是 **label 里命中的字符下标**，给高亮用（不是打分用的）。 */
export type Match = { score: number; hits: number[] };

/** 「词首」= 串首，或前一字符是分隔符。给「打在词头」加权：`disc` 应排在词中间命中前面。 */
const WORD_BREAK = new Set(["-", "_", " ", ".", "/"]);

function isWordStart(label: string, i: number): boolean {
	return i === 0 || WORD_BREAK.has(label[i - 1]);
}

/**
 * 单个 label 与 query 的匹配。不匹配返回 `null`。
 *
 * 打分口径（越大约好，只有相对意义）：
 *  - 串首命中 +0.5；词首命中 +0.25
 *  - 命中位置越靠后扣一点（`* 0.001`，只为打破平局，不扭曲主序）
 *
 * ⚠️ 空 query 返回 `{score: 0, hits: []}` —— 表示「不过滤」，不是「不匹配」。
 * 调用方靠 `null` 与否区分这两件事，**别把 0 当成假值**。
 */
export function matchLabel(label: string, query: string): Match | null {
	const q = query.trim().toLowerCase();
	if (!q) return { score: 0, hits: [] };

	const l = label.toLowerCase();
	const p = l.indexOf(q);
	if (p < 0) return null;

	let score = 1;
	if (p === 0) score += 0.5;
	else if (isWordStart(label, p)) score += 0.25;
	score -= p * 0.001;

	const hits: number[] = [];
	for (let i = p; i < p + q.length; i++) hits.push(i);
	return { score, hits };
}

/** label 的取文本口径 —— 三种 entry 各取各的。过滤**只看**这个（不看 summary）。 */
export function labelOf(e: PaletteEntry): string {
	switch (e.kind) {
		case "skill":
			return e.name;
		case "template":
			return e.label;
		case "command":
			return e.name;
	}
}

/** detail 行（技能 summary / 命令 description）。模板条目**没有** detail（那句不给用户看）。 */
export function detailOf(e: PaletteEntry): string | null {
	switch (e.kind) {
		case "skill":
			return e.summary?.trim() || null;
		case "command":
			return e.description?.trim() || null;
		case "template":
			return null;
	}
}

/** 高亮切段：一段文本 + 它是不是命中段。 */
export type Segment = { text: string; hit: boolean };

/**
 * 把 label 按命中下标切成段 —— 渲染层直接用，不用在模板里算下标。
 *
 * ⚠️ 高亮只对**连续命中**好看（`matchLabel` 的 hits 天然连续）；
 * 真接子序列匹配时这里要重写成逐字符包装，别指望它自动正确。
 */
export function segmentsOf(label: string, hits: number[]): Segment[] {
	if (!hits.length) return label ? [{ text: label, hit: false }] : [];
	const set = new Set(hits);
	const out: Segment[] = [];
	let cur = "";
	let curHit = set.has(0);
	for (let i = 0; i < label.length; i++) {
		const hit = set.has(i);
		if (hit !== curHit && cur) {
			out.push({ text: cur, hit: curHit });
			cur = "";
		}
		curHit = hit;
		cur += label[i];
	}
	if (cur) out.push({ text: cur, hit: curHit });
	return out;
}

/** 一条候选 + 它的命中信息（渲染层要 `hits` 做高亮）。 */
export type Ranked = { entry: PaletteEntry; match: Match };

/**
 * 过滤 + 排序。
 *
 * ⚠️ 同分**保持入参原顺序**（`Array.prototype.sort` 从 ES2019 起保证稳定）——
 * 面板每次重渲染顺序都不该抖：抖一次用户就按错一次回车。
 */
export function rankEntries(query: string, entries: PaletteEntry[]): Ranked[] {
	const out: Ranked[] = [];
	for (const entry of entries) {
		const match = matchLabel(labelOf(entry), query);
		if (match) out.push({ entry, match });
	}
	if (query.trim()) out.sort((a, b) => b.match.score - a.match.score);
	return out;
}

/**
 * 搜不到技能时的两条兜底的**文案来源**。
 *
 * ⚠️ 文案**不写在这里** —— `match.ts` 是纯函数层，零 i18n 依赖（
 * 同 `check-i18n` 的判据：组件 / 逻辑层不许硬编码用户可见文案）。
 * 调用方传 `t().palette.fallback*` 进来；测试传真实文案表验逐字一致。
 */
export type FallbackLabels = {
	installLabel: (q: string) => string;
	installInsert: (q: string) => string;
	createLabel: (q: string) => string;
	createInsert: (q: string) => string;
};

/**
 * 搜不到技能时的两条兜底（煊 2026-11-23 定稿）。
 *
 * | 面板显示 | 插进输入框的话 |
 * |---|---|
 * | `[装SKILL] 帮我找 pdf 技能` | `帮我找 pdf 技能，你可以用 npx skills 或者网上搜技能安装。` |
 * | `[建SKILL] 创建 pdf 技能` | `帮我创建 pdf 技能` |
 *
 * ⚠️ 「你可以用 npx skills…」那半句**只进插入文本、不进 UI** —— 它是说给 agent 听的。
 *
 * ⚠️ query 为空时返回 `[]`：空搜索不该弹「帮我找 **技能**」这种半句话。
 */
export function fallbackEntries(query: string, labels: FallbackLabels): TemplateEntry[] {
	const q = query.trim();
	if (!q) return [];
	return [
		{
			kind: "template",
			template: "install",
			label: labels.installLabel(q),
			insert: labels.installInsert(q),
		},
		{
			kind: "template",
			template: "create",
			label: labels.createLabel(q),
			insert: labels.createInsert(q),
		},
	];
}
