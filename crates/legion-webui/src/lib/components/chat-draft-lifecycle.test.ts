// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `src/lib/markdown/bubble-css.test.ts` 的文件头。运行时没有任何问题，
//    只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { createDraftStore, switchDraft } from "$lib/chat/drafts";

/**
 * ⭐ **草稿活过 `ChatPane` 的销毁重建**（issue #809）
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：这个文件**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * vitest 环境是 **node**（没有 jsdom / happy-dom，本仓库刻意取舍）。
 * ⇒ 挂不了组件，**跑不了 `$effect` / cleanup**，也就复现不出「切到待办草稿丢了」。
 *
 * 所以这里有两块，性质完全不同，别混：
 *
 * | 块 | 性质 | 能不能证明 bug 没了 |
 * |---|---|---|
 * | `switchDraft` 序列 | **真跑逻辑**（纯函数） | 能证明「存进去 / 取回来」配得上对 |
 * | 源码契约 | **防回退**（形状断言） | **不能**。它只拦「有人把口子拆了」 |
 *
 * 运行时那一半是这么验的（2026-11-22，快通道 1439 + CDP，证据见 PR）：
 *
 * | 判据 | 结果 |
 * |---|---|
 * | 打字 → 点「我的待办」→ 点回 | 草稿在（`FIXED-809-verify`） |
 * | 打字 → 点「MCP」→ 点回 | 草稿在（同一根因） |
 * | 阿呆有草稿 → 切 er → 点待办 → 切回阿呆 | 阿呆的草稿在；er 的输入框是空的（不串） |
 * | 发送后再切走切回 | 空（`drafts.drop` 仍生效，没复活） |
 * | 打字过程中喂 `agent:stream` | 内容没被冲掉 |
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么「父组件 cleanup 里读 api」这条路走不通
 * ══════════════════════════════════════════════════════════════
 *
 * 这是本 issue 里最贵的一条实测结论，写在这儿免得后人再走一遍。
 *
 * Svelte 5 销毁是「**子先父后**」。临时探针（已删）抓到：
 *
 * ```text
 * [PROBE809] MarkdownInput cleanup; md= "probe-order-809\n"   ← 子先，内容还在
 * [PROBE809] ChatPane   cleanup; api= ""                      ← 父后，已经没了
 * ```
 *
 * `MarkdownInput` 的 cleanup 里 `editor = null`，之后 `api.getMarkdown()`
 * 走 `editor ? … : ""` 那条路，**静默返空串**，不报错。
 * ⇒ 「在父组件卸载时保存草稿」看起来天经地义，实际存进去的永远是 `""`。
 *
 * 所以内容必须由 `MarkdownInput` **在自己还活着的那一帧**递出来（`onlastcontent`）。
 */

/* ══════════════════════════════════════════════════════════════
   A. 纯函数：新路径的读写序列真的配得上对
   ══════════════════════════════════════════════════════════════ */

describe("切平台模块的存盘路径（纯函数，真跑逻辑）", () => {
	/**
	 * 这条是整个修复的最小正确性证明：
	 * `ChatPane` 销毁时 `onlastcontent` 做的是 `drafts.save(id, md)`，
	 * 重建后挂载 effect 做的是 `switchDraft(drafts, undefined, id, "")`。
	 * 两者必须配得上对。
	 */
	it("save 之后首次挂载能 take 回来（这就是修好的那个动作）", () => {
		const drafts = createDraftStore();

		// 切到「我的待办」那一刻：ChatPane 销毁，MarkdownInput 把最后一帧递出来
		drafts.save("ada", "打了一半的话");

		// 切回聊天：ChatPane 重建，lastAgentId === undefined ⇒ 走「首次挂载」分支
		const next = switchDraft(drafts, undefined, "ada", "");

		expect(next).toBe("打了一半的话");
	});

	it("取回之后 Map 里不留副本（`take` 取出即删，不造两个事实源）", () => {
		const drafts = createDraftStore();
		drafts.save("ada", "x");
		switchDraft(drafts, undefined, "ada", "");

		expect(drafts.size()).toBe(0);
	});

	/**
	 * ⚠️ 这条防的是「为了修 #809 把 #348 弄坏」：
	 * 发送后必须 `drop`，否则切走切回来已发出的内容会「复活」。
	 */
	it("发送后 drop ⇒ 再切走切回是空的（不会复活已发内容）", () => {
		const drafts = createDraftStore();

		drafts.save("ada", "已经发出去的内容");
		drafts.drop("ada");

		expect(switchDraft(drafts, undefined, "ada", "")).toBe("");
	});

	/**
	 * 空输入框销毁时不能留条目。
	 * `save` 里 `text.trim() === ""` 会删键 —— 这条钉住它，
	 * 否则每来回切一次就多一个空条目（慢性泄漏，`drafts.ts` 头部写明过）。
	 */
	it("空白内容 save 不产生条目", () => {
		const drafts = createDraftStore();
		drafts.save("ada", "   \n");
		expect(drafts.size()).toBe(0);
	});

	/**
	 * 两个 agent 的草稿不能因为「存盘口多了一条」而串味。
	 * 模拟：A 有草稿 → 切 B → B 销毁（空）→ 切回 A。
	 */
	it("A 的草稿不会串到 B（模拟 切A→切B→B销毁→切回A）", () => {
		const drafts = createDraftStore();

		// A 有草稿
		drafts.save("ada", "A 的话");

		// 切到 B：先 take(B)，B 是空的
		const onB = switchDraft(drafts, "ada", "er", "A 的话");
		expect(onB).toBe("");

		// 在 B 上什么都没打，然后点「我的待办」⇒ B 销毁，最后一帧是空
		drafts.save("er", "");

		// 切回 A：A 的草稿还在
		expect(switchDraft(drafts, "er", "ada", "")).toBe("A 的话");
	});
});

/* ══════════════════════════════════════════════════════════════
   B. 源码契约：防回退（形状断言，不证明运行时行为）
   ══════════════════════════════════════════════════════════════ */

const readSrc = (rel: string) =>
	readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

const CHAT_PANE = readSrc("./ChatPane.svelte");
const MARKDOWN_INPUT = readSrc("./MarkdownInput.svelte");
const APP = readSrc("../../App.svelte");

describe("源码契约 —— 防回退", () => {
	it("⚠️ 先确认真的读到了源码", () => {
		/*
		 * 不写这条，下面那些 `not.toMatch` 在「文件读成空串」时会**全绿** ——
		 * 那正是假的负向判据（同 `mermaid-brand-token.test.ts` 第一条的理由）。
		 */
		expect(CHAT_PANE.length).toBeGreaterThan(10000);
		expect(MARKDOWN_INPUT.length).toBeGreaterThan(10000);
		expect(APP.length).toBeGreaterThan(10000);
	});

	it("`ChatPane` 不许自己造 drafts（造了就又会跟着组件一起死）", () => {
		/*
		 * ⚠️ **用行级正则，不用 `indexOf("createDraftStore")`** ——
		 *    ChatPane 的注释里为了解释历史，仍然写着这个函数名（不带括号）。
		 *    子串匹配会把那行注释当成代码命中 —— 我第一版就是这么写错的。
		 */
		expect(CHAT_PANE).not.toMatch(/^\s*const\s+drafts\s*=\s*createDraftStore\s*\(/m);
	});

	it("`ChatPane` 的 drafts 来自 props", () => {
		expect(CHAT_PANE).toMatch(/drafts:\s*DraftStore/);
		/*
		 * ⚠️ 原来这里是 `/\bdrafts,?\s*\n?\s*\}: \{/` —— 一个「紧跟 drafts 就是收尾」的形状。
		 * 它钉的其实不是「drafts 来自 props」，而是「drafts 恰好是最后一个解构项」：
		 * 2026-12-04 往 props 里加 `liveElsewhere` 就直接把它撞红了（而接线完全正确）。
		 * ⇒ 改成把 `let { … }: {` 那一段切出来，断言 drafts 是**其中一个**解构项。
		 * 判据：看语义，不看相邻。
		 */
		const head = CHAT_PANE.slice(
			CHAT_PANE.indexOf("let {"),
			CHAT_PANE.indexOf("}: {"),
		);
		expect(head, "props 解构块没找到，这条断言等于没写").toContain("drafts,");
	});

	it("`ChatPane` 把 onlastcontent 接到了保存上", () => {
		expect(CHAT_PANE).toMatch(
			/onlastcontent=\{\(md\)\s*=>\s*drafts\.save\([^)]*\)\}/,
		);
	});

	it("`App` 在顶层建了 drafts 并传给 ChatPane", () => {
		expect(APP).toMatch(/const drafts = createDraftStore\(\)/);
		expect(APP).toMatch(/<ChatPane[\s\S]{0,400}?drafts=\{drafts\}/);
	});

	/**
	 * ⭐⭐ **本文件里唯一一条「顺序」判据** —— 也是这次修复的全部要害。
	 *
	 * `onlastcontent` 必须在 `editor?.destroy()` **之前**调用：
	 * 之后 `api.getMarkdown()` 只会返 `""`，全程不报错，草稿继续默默丢。
	 *
	 * ⚠️ 这是**形状断言**：它拦得住「有人把两行调了个位置」，
	 *    拦不住「有人换了另一种同样错但形状不同的写法」。
	 *    运行时那一半见本文件头部那张表（CDP 实测）。
	 */
	it("`MarkdownInput` 的 cleanup 里，onlastcontent 在 editor destroy 之前", () => {
		// `destroyed = true` 在 MarkdownInput 里只出现一次，就是那段 cleanup 的开头
		const cleanupStart = MARKDOWN_INPUT.indexOf("destroyed = true;");
		expect(cleanupStart).toBeGreaterThan(-1);

		// 取 cleanup 里的一段窗口（足够覆盖到 destroy 那行，又不会溢出到下一个函数）
		const window = MARKDOWN_INPUT.slice(cleanupStart, cleanupStart + 1200);

		/*
		 * ⚠️ **必须带行首空白 + 代码前缀（`void` / `onlastcontent?.`）**。
		 *
		 * 第一版我用的是裸 `indexOf("editor?.destroy()")` —— 结果命中了
		 * **注释里的那个字面量**（注释得解释「必须在 destroy 之前」），
		 * 于是「代码明明是对的」却报 `expected 258 to be less than 50`。
		 *
		 * 这就是「用名字 / 形状做启发式判断，撞上真实文件」的老毛病 ——
		 * 写闸门的时候又犯了一次。行级锚点才分得开「注释里的字」和「真的调用」。
		 */
		const lastContentAt = window.search(/\n\s*onlastcontent\?\.\(/);
		const destroyAt = window.search(/\n\s*void editor\?\.destroy\(\);/);

		expect(lastContentAt, "cleanup 里找不到 onlastcontent 调用").toBeGreaterThan(-1);
		expect(destroyAt, "cleanup 里找不到 void editor?.destroy()").toBeGreaterThan(-1);

		// 顺序：先交内容，再销毁
		expect(lastContentAt).toBeLessThan(destroyAt);
	});

	it("`MarkdownInput` 有这个 prop 的声明（不然调用点会被 TS 报错，但别靠 TS）", () => {
		expect(MARKDOWN_INPUT).toMatch(/onlastcontent\?: \(md: string\) => void;/);
	});
});
