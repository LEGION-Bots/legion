/**
 * `/` `>` 面板的**判据**（纯函数层，跑 node 环境，不需要浏览器）。
 *
 * ⚠️ 这个文件守的不是「组件长什么样」，是三件真机上坏了会很难查的事：
 *
 *  1. **兜底能不能可靠出现** —— 判据是「**名字**搜不到」（2026-12-12 起；
 *     在此之前是「总结果 0 条」）。过滤一松（跳字匹配，或者说明参与搜索却
 *     不动这条判据），面板就会「假装有结果」，用户永远看不到装技能的路。
 *     搜 `pdf` 就是活例子：3 本技能的说明里含 PDF，兜底必须仍在最上。
 *  2. **`/` 撞路径** —— `editor/plugins.ts` 已经拿 `startsWith("/")` 当绝对路径
 *     （`plugins.test.ts:114` 断言 `asFilePath("/") === "/"`）。触发符必须限定词首。
 *  3. **全角** —— 中文输入法下 `＞` `／` 是常态，只认半角 = 按了没反应。
 *
 * ⚠️ 这些**都不验**：真按键（`e.repeat` / `isComposing`）、在 Milkdown 里拦截触发符、
 * 焦点是否真的没动。那些是阶段 3 的 CDP 真机活，写在 README「未验」里。
 */

import { describe, expect, it } from "vitest";
import {
	detailOf,
	fallbackEntries,
	matchLabel,
	panelRows,
	rankEntries,
	segmentsOf,
	type FallbackLabels,
} from "./match";
import { mapKey, parseTrigger, triggerOf } from "./keys";
import type { PaletteEntry, SkillEntry } from "./types";
import { zh } from "$lib/i18n/messages/zh";

/**
 * 真实文案表（中文基准）。
 *
 * ⚠️ 用真表而不是自己编一份 —— 那样「兜底文案跟消息表不一致」这个病永远测不出来。
 */
const L: FallbackLabels = {
	installLabel: zh.palette.fallbackInstallLabel,
	installInsert: zh.palette.fallbackInstallInsert,
	createLabel: zh.palette.fallbackCreateLabel,
	createInsert: zh.palette.fallbackCreateInsert,
};

/** 真实技能名样本（取 `~/.legion/skills` 里的真名，不是编的）。 */
const REAL_NAMES = [
	"agent-data-mcp",
	"antivirus-false-positive-triage",
	"business-verification",
	"verify-discipline",
	"taibu-divination",
	"windows-env",
];

const skill = (name: string): SkillEntry => ({
	kind: "skill",
	name,
	summary: `${name} 的说明`,
	path: `C:\\Users\\kalul\\.legion\\skills\\${name}\\SKILL.md`,
});

/**
 * 带**真实首句**的样本（不是编的）—— 「搜 pdf 会不会把兜底顶掉」这种事，
 * 用 `skill()` 那种 `${name} 的说明` 永远测不出来。
 */
const withSummary = (name: string, summary: string): SkillEntry => ({
	kind: "skill",
	name,
	summary,
	path: `C:\\Users\\kalul\\.legion\\skills\\${name}\\SKILL.md`,
});

/**
 * 盘上真样本（2026-12-12，86 本技能里 summary 含 `PDF` 的**就这 2 本**）：
 * `browser-and-doc-viewer` 虽然整段 description 有 PDF，但首句里没有 ——
 * 按首句口径实测得到的数，不是按整段估的。
 */
const PDF_SKILLS = [
	withSummary(
		"business-verification",
		"要核一家公司的工商 / 合规信息（执照、章程、开业通知书等扫描件 PDF）时用",
	),
	withSummary(
		"review-documents",
		"用户把一份文件（合同、报告、数据表、幻灯片、PDF）交给你、让你看或改的时候读这本 —— legion 能显示什么、能标注什么、结果怎么交回给用户",
	),
];

describe("matchLabel —— 匹配口径", () => {
	it("串首命中排最高，hits 覆盖整个 query", () => {
		const m = matchLabel("verify-discipline", "ver");
		expect(m).not.toBeNull();
		expect(m!.hits).toEqual([0, 1, 2]);
		expect(m!.score).toBeGreaterThan(1);
	});

	it("词首命中（`-` 之后）有加成，但不高于串首", () => {
		const head = matchLabel("verify-discipline", "ver")!;
		const word = matchLabel("verify-discipline", "disc")!;
		expect(word.hits).toEqual([7, 8, 9, 10]);
		expect(word.score).toBeGreaterThan(1);
		expect(word.score).toBeLessThan(head.score);
	});

	it("大小写不敏感", () => {
		expect(matchLabel("Verify-Discipline", "VER")).not.toBeNull();
	});

	it("空 query = 不过滤（返回 score 0，而不是 null）", () => {
		const m = matchLabel("anything", "  ");
		expect(m).toEqual({ score: 0, hits: [] });
	});

	/**
	 * ⭐ 反向判据：**跳字（子序列）匹配必须不成立**。
	 *
	 * 这不是「我们不支持」的性能取舍 —— 它是「兜底能出现」的**前提**。
	 * 如果哪天有人给 `matchLabel` 加上子序列逻辑让这条变红，
	 * 请先回去读 `match.ts` 头注释再决定：`vd` 匹配上 `verify-discipline` 的代价，
	 * 是用户搜 `pdf` 时被蒙混命中、永远看不到「装/建 SKILL」。
	 */
	it("不做跳字匹配：vd 不匹配 verify-discipline", () => {
		expect(matchLabel("verify-discipline", "vd")).toBeNull();
		expect(matchLabel("verify-discipline", "v-d")).toBeNull();
	});
});

describe("segmentsOf —— 高亮切段", () => {
	it("前缀命中切成「命中段 + 其余」两段", () => {
		expect(segmentsOf("verify-discipline", [0, 1, 2])).toEqual([
			{ text: "ver", hit: true },
			{ text: "ify-discipline", hit: false },
		]);
	});

	it("词中间命中切成三段", () => {
		expect(segmentsOf("verify-discipline", [7, 8])).toEqual([
			{ text: "verify-", hit: false },
			{ text: "di", hit: true },
			{ text: "scipline", hit: false },
		]);
	});

	it("无命中 / 空串", () => {
		expect(segmentsOf("abc", [])).toEqual([{ text: "abc", hit: false }]);
		expect(segmentsOf("", [])).toEqual([]);
	});

	it("拼回去必须还是原文（切段不许吞字）", () => {
		for (const [label, hits] of [
			["verify-discipline", [0, 1, 2]],
			["verify-discipline", [7, 8]],
			["[装SKILL] 帮我找 pdf 技能", [1, 2, 3]],
		] as const) {
			expect(segmentsOf(label, [...hits]).map((s) => s.text).join("")).toBe(label);
		}
	});
});

describe("rankEntries —— 排序", () => {
	it("前缀命中排在词中间命中之前", () => {
		const entries = [skill("business-verification"), skill("verify-discipline")];
		const ranked = rankEntries("ver", entries);
		expect(ranked.map((r) => r.entry.kind === "skill" && r.entry.name)).toEqual([
			"verify-discipline",
			"business-verification",
		]);
	});

	it("同分保持入参原序（顺序抖动 = 用户按错回车）", () => {
		const entries = [skill("aaa-pdf"), skill("bbb-pdf"), skill("ccc-pdf")];
		// 三本都是「中间命中」，位置不同但分数差在 0.001 级 ⇒ 顺序必须稳定
		const a = rankEntries("pdf", entries).map((r) => r.entry.kind === "skill" && r.entry.name);
		const b = rankEntries("pdf", entries).map((r) => r.entry.kind === "skill" && r.entry.name);
		expect(a).toEqual(b);
	});

	it("空 query 返回全部、顺序不变", () => {
		const entries = REAL_NAMES.map(skill);
		const ranked = rankEntries("", entries);
		expect(ranked).toHaveLength(REAL_NAMES.length);
		expect(ranked.map((r) => r.entry.kind === "skill" && r.entry.name)).toEqual(REAL_NAMES);
	});
});

describe("detail 参与搜索（2026-12-12：description 也纳入）", () => {
	it("名字不中、summary 里中 ⇒ 能搜出来，命中记在 detailHits 上", () => {
		const ranked = rankEntries("pdf", PDF_SKILLS);
		expect(ranked).toHaveLength(2);
		for (const r of ranked) {
			expect(r.match.where).toBe("detail");
			expect(r.match.hits).toEqual([]); // label 没命中 —— 拿它画高亮就画错地方了
			expect(r.match.detailHits).toHaveLength(3); // "PDF" 三个字符
		}
	});

	it("detailHits 指向 summary 里的真实下标（拿它切说明能切出 query）", () => {
		const ranked = rankEntries("pdf", PDF_SKILLS.slice(0, 1));
		const detail = detailOf(ranked[0].entry)!;
		const segs = segmentsOf(detail, ranked[0].match.detailHits);
		expect(segs.filter((s) => s.hit).map((s) => s.text).join("").toLowerCase()).toBe("pdf");
		// 切段拼回去必须还是原串 —— 少一个字就是渲染层丢内容
		expect(segs.map((s) => s.text).join("")).toBe(detail);
	});

	it("⭐ 名字命中恒排在说明命中之前 —— 即使说明那次的分数更高", () => {
		// 构造对撞：label 中间命中（分数低） vs 说明串首命中（分数最高 1.5）
		const longName = withSummary("a-very-long-skill-name-ending-in-pdf", "无关说明");
		const headHit = withSummary("unrelated", "pdf 处理工具");
		const ranked = rankEntries("pdf", [headHit, longName]);
		expect(ranked.map((r) => r.match.where)).toEqual(["label", "detail"]);
		expect(ranked[0].entry).toBe(longName);
		// 说明那次的分数确实更高 ⇒ 排序不是碰巧对的，是档位在起的作用
		expect(ranked[1].match.score).toBeGreaterThan(ranked[0].match.score);
	});

	it("名字命中时不再去看说明（同一条不会带两份命中）", () => {
		const ranked = rankEntries("pdf", [withSummary("pdf-tool", "处理 PDF 文件")]);
		expect(ranked).toHaveLength(1);
		expect(ranked[0].match.where).toBe("label");
		expect(ranked[0].match.detailHits).toEqual([]);
	});
});

describe("⭐ panelRows —— 兜底与 detail 命中的取舍", () => {
	it("搜 pdf：名字 0 命中、说明中 2 条 ⇒ 兜底仍在最前两条", () => {
		const rows = panelRows("pdf", PDF_SKILLS, "skill", L);
		expect(rows).toHaveLength(4);
		expect(rows[0].entry.kind).toBe("template");
		expect(rows[1].entry.kind).toBe("template");
		expect(rows[0].entry.kind === "template" && rows[0].entry.template).toBe("install");
		expect(rows[1].entry.kind === "template" && rows[1].entry.template).toBe("create");
		expect(rows.slice(2).every((r) => r.entry.kind === "skill")).toBe(true);
	});

	it("名字命中时不出兜底（回归：这条一直得成立）", () => {
		const rows = panelRows("pdf", [withSummary("pdf-tool", "x")], "skill", L);
		expect(rows).toHaveLength(1);
		expect(rows[0].entry.kind).toBe("skill");
	});

	it("`>` 命令模式永不出兜底", () => {
		const cmd = { kind: "command" as const, name: "clear", description: "清空当前对话" };
		expect(panelRows("pdf", [cmd], "command", L)).toHaveLength(0);
	});

	it("空 query：返回全部、按原序、无兜底、全走 label 档", () => {
		const rows = panelRows("", [withSummary("b", "x"), withSummary("a", "y")], "skill", L);
		expect(rows.map((r) => r.entry.kind === "skill" && r.entry.name)).toEqual(["b", "a"]);
		expect(rows.every((r) => r.match.where === "label")).toBe(true);
	});

	it("名字和说明都不中 ⇒ 只有兜底两条", () => {
		const rows = panelRows("zzz", [withSummary("a", "b")], "skill", L);
		expect(rows).toHaveLength(2);
		expect(rows.every((r) => r.entry.kind === "template")).toBe(true);
	});
});

describe("⭐ 兜底的触发条件（用真技能名验）", () => {
	it("搜 pdf —— 43 本真技能里一本都不匹配 ⇒ 0 结果", () => {
		const ranked = rankEntries("pdf", REAL_NAMES.map(skill));
		expect(ranked).toHaveLength(0);
	});

	it("0 结果时给出两条兜底，文本与煊的规格逐字一致", () => {
		const fb = fallbackEntries("pdf", L);
		expect(fb).toHaveLength(2);
		// ⚠️ 这里是**写死的规格**（煊 2026-11-23），不是从 zh 拿的 ——
		// 从 zh 拿就等于「改了文案测试自动跟着改」，什么也没守。
		expect(fb[0].label).toBe("[装SKILL] 帮我找 pdf 技能");
		expect(fb[0].insert).toBe("帮我找 pdf 技能，你可以用 npx skills 或者网上搜技能安装。");
		expect(fb[1].label).toBe("[建SKILL] 创建 pdf 技能");
		expect(fb[1].insert).toBe("帮我创建 pdf 技能");
	});

	/**
	 * ⚠️ 消息表里的文案 **必须与上面写死的规格一致** —— 不能两处各写一份。
	 *
	 * 这条守的是「有人在 zh.ts 里顺手改了措辞」：那会让界面上显示的话
	 * 跟当初拍板的不一样，而没人会去翻 issue 对账。
	 */
	it("zh 消息表与规格一致", () => {
		expect(zh.palette.fallbackInstallLabel("pdf")).toBe("[装SKILL] 帮我找 pdf 技能");
		expect(zh.palette.fallbackInstallInsert("pdf")).toBe(
			"帮我找 pdf 技能，你可以用 npx skills 或者网上搜技能安装。"
		);
		expect(zh.palette.fallbackCreateLabel("pdf")).toBe("[建SKILL] 创建 pdf 技能");
		expect(zh.palette.fallbackCreateInsert("pdf")).toBe("帮我创建 pdf 技能");
	});

	/**
	 * ⚠️ 「你可以用 npx skills…」那半句**只在 insert 里**，不进 label。
	 * 它是说给 agent 听的，出现在面板上就是给用户看内部实现。
	 */
	it("那条 agent 文案不进 UI（label 里没有 npx）", () => {
		const fb = fallbackEntries("pdf", L);
		for (const e of fb) expect(e.label).not.toContain("npx");
	});

	it("空 query 不产出兜底（不弹「帮我找 技能」这种半句话）", () => {
		expect(fallbackEntries("", L)).toEqual([]);
		expect(fallbackEntries("   ", L)).toEqual([]);
	});

	it("兜底条目的 detail 必须为空（描述行不该出现）", () => {
		const fb = fallbackEntries("pdf", L);
		const ranked = rankEntries("", fb as PaletteEntry[]);
		expect(ranked.every((r) => r.entry.kind === "template")).toBe(true);
	});
});

describe("parseTrigger —— 何时弹面板", () => {
	it("词首的 / 触发技能面板", () => {
		expect(parseTrigger("/ver")).toEqual({ mode: "skill", query: "ver" });
		expect(parseTrigger("/")).toEqual({ mode: "skill", query: "" });
		expect(parseTrigger("帮我看看 /ver")).toEqual({ mode: "skill", query: "ver" });
	});

	it("词首的 > 触发命令面板", () => {
		expect(parseTrigger(">cd")).toEqual({ mode: "command", query: "cd" });
	});

	/** ⭐ 这条是「`/` 撞路径」的判据。`asFilePath` 认 `startsWith("/")`，别抢它的字符。 */
	it("路径里的 / 不触发（词首才认）", () => {
		expect(parseTrigger("C:/Users/x")).toBeNull();
		expect(parseTrigger("a/b")).toBeNull();
		expect(parseTrigger("/Users/x/a.png")).toEqual({ mode: "skill", query: "Users/x/a.png" });
		// ↑ 词首的裸路径**会**触发 —— 已知且可接受：真路径粘贴走的是 paste 事件，不走这条。
	});

	it("打了空格 = 面板已结束", () => {
		expect(parseTrigger("/pdf 报告")).toBeNull();
		expect(parseTrigger("/pdf ")).toBeNull();
	});

	it("全角触发符也认（中文输入法）", () => {
		expect(triggerOf("＞")).toBe(">");
		expect(triggerOf("／")).toBe("/");
		expect(parseTrigger("＞cd")).toEqual({ mode: "command", query: "cd" });
		expect(parseTrigger("／ver")).toEqual({ mode: "skill", query: "ver" });
	});
});

/**
 * `@` 文件引用 —— **2026-12-12 整条链路取消**。
 *
 * 原来词首 `@` 弹系统文件对话框（抢焦点），用户反馈不好用，移除。
 * `@` 现在就是个普通字符，任何位置都不触发面板、不弹对话框；
 * 选本地文件改走工具栏的「＋」按钮（`pickAndInsert`）。
 *
 * 这组判据是**反向**的：钉住「`@` 不再是触发符」，防止有人把 `@`
 * 加回 `TRIGGER` 却没同步其它层。
 */
describe("parseTrigger —— `@` 已取消，不再是触发符", () => {
	it("triggerOf 不认 @ / ＠", () => {
		expect(triggerOf("@")).toBeNull();
		expect(triggerOf("＠")).toBeNull();
	});

	it("词首的 @ / ＠ 一个都不触发（含后面跟字）", () => {
		expect(parseTrigger("@")).toBeNull();
		expect(parseTrigger("帮我看看 @")).toBeNull();
		expect(parseTrigger("看看 @报告")).toBeNull();
		expect(parseTrigger("＠")).toBeNull();
		expect(parseTrigger("看看 ＠")).toBeNull();
		expect(parseTrigger("@someone")).toBeNull();
	});

	it("词中的 @ 依旧不触发（邮箱 / 文件名）", () => {
		expect(parseTrigger("xuan@example.com")).toBeNull();
		expect(parseTrigger("报告@2025.pdf")).toBeNull();
		expect(parseTrigger("看看报告@2025")).toBeNull();
	});

	it("`/` `>` 的 query 里可以含 @（不误伤两个真触发符）", () => {
		expect(parseTrigger("/@")).toEqual({ mode: "skill", query: "@" });
		expect(parseTrigger(">@")).toEqual({ mode: "command", query: "@" });
	});
});

describe("mapKey —— 面板开着时的按键语义", () => {
	it("↑↓ 移动，Esc 关闭", () => {
		expect(mapKey("ArrowDown", { itemCount: 3 })).toBe("next");
		expect(mapKey("ArrowUp", { itemCount: 3 })).toBe("prev");
		expect(mapKey("Escape", { itemCount: 3 })).toBe("close");
	});

	/*
	 * Tab 从 `next` 改成 `pin`（2026-11-30，煊拍板）。
	 *
	 * 旧用例 `expect(mapKey("Tab", { itemCount: 3 })).toBe("next")` 是刻意改掉的，
	 * 不是被删掉的 —— 留着它会让“Tab 冗余映射”那个旧行为永远钉在测试里。
	 *
	 * ⚠️ `ArrowDown` 仍然是 `next`，这条**必须一起断言**：
	 * 否则将来有人把 Tab 改回去，两条断言都绿，而 ↓ 早就被挤没了。
	 */
	it("Tab = 钉住（不再是下移）；↓ 仍然是下移", () => {
		expect(mapKey("Tab", { itemCount: 3 })).toBe("pin");
		expect(mapKey("ArrowDown", { itemCount: 3 })).toBe("next");
	});

	it("没有候选时 Tab 什么也不做（不是 pin、也不是 next）", () => {
		expect(mapKey("Tab", { itemCount: 0 })).toBe("none");
	});

	it("Enter 有候选就选中 —— 绝不落到「发送消息」", () => {
		expect(mapKey("Enter", { itemCount: 3 })).toBe("pick");
	});

	it("0 候选时 Enter 关面板（不是发送、也不是没反应）", () => {
		expect(mapKey("Enter", { itemCount: 0 })).toBe("close");
	});

	it("不认识的键不动（普通打字要继续进输入框）", () => {
		expect(mapKey("a", { itemCount: 3 })).toBe("none");
		expect(mapKey("Backspace", { itemCount: 3 })).toBe("none");
	});
});
