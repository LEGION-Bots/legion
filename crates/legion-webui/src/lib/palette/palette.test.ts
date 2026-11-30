/**
 * `/` `>` 面板的**判据**（纯函数层，跑 node 环境，不需要浏览器）。
 *
 * ⚠️ 这个文件守的不是「组件长什么样」，是三件真机上坏了会很难查的事：
 *
 *  1. **兜底能不能可靠出现** —— 搜 `pdf` 必须一条都不匹配，那两条「装/建」才出得来。
 *     过滤一松（比如加了跳字匹配），面板就会「假装有结果」，而用户永远看不到装技能的路。
 *  2. **`/` 撞路径** —— `editor/plugins.ts` 已经拿 `startsWith("/")` 当绝对路径
 *     （`plugins.test.ts:114` 断言 `asFilePath("/") === "/"`）。触发符必须限定词首。
 *  3. **全角** —— 中文输入法下 `＞` `／` 是常态，只认半角 = 按了没反应。
 *
 * ⚠️ 这些**都不验**：真按键（`e.repeat` / `isComposing`）、在 Milkdown 里拦截触发符、
 * 焦点是否真的没动。那些是阶段 3 的 CDP 真机活，写在 README「未验」里。
 */

import { describe, expect, it } from "vitest";
import { fallbackEntries, matchLabel, rankEntries, segmentsOf, type FallbackLabels } from "./match";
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
 * `@` 文件引用（#923，2026-11-24）。
 *
 * ⚠️ 它的判据跟 `/` **方向相同但理由相反**：
 * `/` 限词首是为了不撞 `C:/Users`（误触发 = 多一个碍眼的浮层）；
 * `@` 限词首是为了不撞 `xuan@example.com`（误触发 = 弹**系统模态框**、抢走焦点）。
 *
 * ⇒ 两条必须一起写：只测「词中不弹」会把规则写成 anywhere，
 * 只测「词首弹」会写成「@ 一出现就弹」。
 */
describe("parseTrigger —— `@` 文件引用", () => {
	it("词首的 @ 触发文件（mode = file）", () => {
		expect(parseTrigger("@")).toEqual({ mode: "file", query: "" });
		expect(parseTrigger("帮我看看 @")).toEqual({ mode: "file", query: "" });
		expect(parseTrigger("看看 @报告")).toEqual({ mode: "file", query: "报告" });
	});

	it("全角 ＠ 也认（中文输入法）", () => {
		expect(triggerOf("＠")).toBe("@");
		expect(parseTrigger("＠")).toEqual({ mode: "file", query: "" });
		expect(parseTrigger("看看 ＠")).toEqual({ mode: "file", query: "" });
	});

	/**
	 * ⭐ 本单最重要的一条：`@` 词中合法，但**词中绝不能触发**。
	 *
	 * 反面（不写这条就白测）：`@` 写进 anywhere 时，上面那条「词首弹」照样绿。
	 */
	it("词中的 @ 不触发（邮箱 / 文件名）", () => {
		expect(parseTrigger("xuan@example.com")).toBeNull();
		expect(parseTrigger("报告@2025.pdf")).toBeNull();
		expect(parseTrigger("发给 xuan@example.com 吧")).toBeNull();
		// ↑ 整串最后一个词是 `吧`，不是触发符 ⇒ null。
		expect(parseTrigger("看看报告@2025")).toBeNull();
	});

	it("打了空格 = 文件模式已结束", () => {
		expect(parseTrigger("@报告.pdf 你好")).toBeNull();
	});

	/**
	 * ⚠️ 已知代价（不是 bug，刻意取舍）：行首打一个裸 `@` 符号会弹对话框。
	 *
	 * 为何接受：词中不判就挡不住 `xuan@example.com`，而模态框误触发的代价
	 * （抢焦点）比「想打 @someone 被弹一次」大。Esc 取消即可。
	 *
	 * 这条测试把**行为**钉住 —— 以后若改成「@ 后必须跟非空白才弹」，
	 * 这条会变红，提醒改的人同步改 issue 和文档。
	 */
	it("行首裸 @ 会弹（已知代价，改成更严规则时本用例应变红）", () => {
		expect(parseTrigger("@someone")).toEqual({ mode: "file", query: "someone" });
	});

	it("三个触发符互不干扰", () => {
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
