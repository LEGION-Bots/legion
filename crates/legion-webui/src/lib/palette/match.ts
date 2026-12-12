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
 *
 * ⚠️ **2026-12-12 起 detail 也参与搜索**（煊：「技能palette能否做到连
 * description 都纳入搜索范围」）。`detail` = 技能首句 / 命令 description
 * （`detailOf` 的口径，跟面板上第二行**同一份**文本）。两个后果：
 *
 *  1. `rankEntries` 分**两档**：label 命中恒排在 detail 命中之前（`Match.where`）。
 *  2. **兜底的触发判据从「总结果 0 条」收紧成「label 命中 0 条」**（`panelRows`）。
 *
 * 第 2 条是这次改动**最容易埋的坑**：只放宽过滤、不动判据，搜 `pdf` 就会因为这
 * **2 本**技能的 summary（= description **首句**，`sensing.rs::first_sentence`
 * 的口径，不是整段 —— 别拿整段去估数）里提到 PDF —— `business-verification` /
 * `review-documents`，2026-12-12 盘上 86 本实测 —— 而变成「有结果」，
 * 那两条「装/建」就永远不出来，正是上面第一段警告的那个病，只是入口换了个地方。
 * ⇒ 兜底守的是「**名字**搜不到」，不是「什么都没搜到」。
 */

import type { PaletteEntry, PaletteMode, TemplateEntry } from "./types";

/**
 * 命中发生在哪一层。
 *
 * ⚠️ 这是**档位**，不是分数：排序时 label 命中恒在 detail 命中之前，由
 * `rankEntries` 显式比较 `where` 保证 —— **不靠分数区间**。
 * （靠分数就得保证 detail 最高分 < label 最低分，而 label 的扣分项 `p * 0.001`
 *  随命中位置走，超长名字能把档位打穿。两个 tier 撞车时是静默的：排序还在、
 *  只是兜底排序错了，没人看得见。）
 */
export type MatchWhere = "label" | "detail";

/**
 * 命中结果。
 *
 * · `hits`       —— **label** 里命中的字符下标（给高亮）。detail 命中时为空数组。
 * · `detailHits` —— **detail** 里命中的字符下标。label 命中时为空数组。
 *
 * ⚠️ 两个字段别混用：拿 detail 的下标去切 label，高亮会画到错的字上 ——
 * 而且只在「名字和说明长度接近」时才看得出来，是个很难复现的错。
 */
export type Match = { score: number; where: MatchWhere; hits: number[]; detailHits: number[] };

/**
 * **单个串**的匹配结果 —— 「这个串里命中了哪几个字」。
 *
 * ⚠️ 刻意跟 `Match` 分开：一个串不知道自己是被当 label 还是 detail 匹配的，
 * 档位（`MatchWhere`）是 **rankEntries 在条目层** 才知道的事。
 * 把两者合并成一个类型的话，`matchLabel` 就得编一个 `where` 出来 —— 那就成了
 * 「类型上对、语义上错」：任何人拿 `matchLabel(detail)` 的返回值当 label 命中用，
 * 编译器一句不吭。
 */
export type LabelMatch = { score: number; hits: number[] };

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
export function matchLabel(label: string, query: string): LabelMatch | null {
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

/**
 * label 的取文本口径 —— 三种 entry 各取各的。
 *
 * ⚠️ 这是**主命中**字段（决定排序档位）；detail 是次级命中，见 `rankEntries`。
 */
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
 * 命中口径：**label 优先，detail 兜次**。label 命中就不再去看 detail（否则同一条
 * 会带着两份命中信息进列表，渲染层要猜用哪个）。
 *
 * ⚠️ 同分**保持入参原顺序**（`Array.prototype.sort` 从 ES2019 起保证稳定）——
 * 面板每次重渲染顺序都不该抖：抖一次用户就按错一次回车。
 *
 * ⚠️ 空 query 时 `matchLabel` 对任何 label 都返回 `{score: 0}`（= 不过滤），
 * 所以**每一条都走 label 档**、且不排序（原序）——detail 在这条路径上永远不参与，
 * 「打开面板看到全部技能」的行为一个字没变。
 */
export function rankEntries(query: string, entries: PaletteEntry[]): Ranked[] {
	const out: Ranked[] = [];
	for (const entry of entries) {
		const lm = matchLabel(labelOf(entry), query);
		if (lm) {
			out.push({
				entry,
				match: { score: lm.score, where: "label", hits: lm.hits, detailHits: [] },
			});
			continue;
		}

		// label 没命中 —— 才轮到 detail。没有 detail 的条目（兜底模板）到此为止。
		const detail = detailOf(entry);
		if (!detail) continue;
		const dm = matchLabel(detail, query);
		if (!dm) continue;
		out.push({
			entry,
			match: { score: dm.score, where: "detail", hits: [], detailHits: dm.hits },
		});
	}

	if (query.trim()) {
		out.sort((a, b) => {
			// 先比档位，再比分数。**不能合成一个数** —— 见 `MatchWhere` 的注释。
			if (a.match.where !== b.match.where) return a.match.where === "label" ? -1 : 1;
			return b.match.score - a.match.score;
		});
	}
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

/**
 * **面板最终显示什么** —— 排序结果 + 兜底合并。组件直接用它。
 *
 * ⚠️ 为什么要从组件里挑出来：原来这段逻辑住在 `TriggerPalette` 的
 * `$derived.by` 里，纯函数层测不到 —— 而它恰好是「兜底还出不出来」的判据。
 * 住在组件里 = 只有真机能验证，真机又只看截图。挑到这里，判据才能单测。
 *
 * 兜底条件（本次改动收紧的那一条）：
 * · `mode === "skill"` —— `>` 命令面板没有「装/建技能」这回事
 * · query 非空 —— 空搜索弹「帮我找 **技能**」是半句话（`fallbackEntries` 也守）
 * · **label 命中 0 条** —— 不是「总结果 0 条」。detail 命中的技能真的能用，
 *   它们该出现在列表里，但**不能把装/建两条顶掉**：用户搜的是一个名字，
 *   名字搜不到就是「没这本技能」。
 *
 * 顺序：兜底在前、detail 命中的技能在后。理由：名字搜不到时，
 * 「装一本 / 建一本」是最直接的动作，而 detail 命中是「可能相关」的弱结果。
 * （这也让搜 `pdf` 的面板跟改动前看起来一样：顶上还是那两条，只是底下多了
 *   3 条说明里含 PDF 的真技能。）
 */
export function panelRows(
	query: string,
	entries: PaletteEntry[],
	mode: PaletteMode,
	labels: FallbackLabels,
): Ranked[] {
	const ranked = rankEntries(query, entries);

	// ⚠️ 用 `some` 而不是「ranked.length > 0」—— 后者正是本次改动前的写法，
	// 在 detail 参与搜索之后它会静默地吞掉兜底。
	const namedHit = ranked.some((r) => r.match.where === "label");
	if (namedHit || mode !== "skill") return ranked;

	const fb = fallbackEntries(query, labels);
	if (!fb.length) return ranked; // 空 query / 纯空白 —— 不出半句话

	// 兜底自己也要过一遍 rankEntries（空 query ⇒ 原序、不过滤），
	// 让它们的 `match` 形状与普通条目一致 —— 渲染层不必为它们写分支。
	return [...rankEntries("", fb as PaletteEntry[]), ...ranked];
}
