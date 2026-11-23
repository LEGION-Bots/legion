/**
 * `list_skills` → 面板候选项的**判据**（纯函数）。
 *
 * ⚠️ 这个文件守的是「面板漏本」这个病。它有两个版本：
 *
 * | 版本 | 表现 |
 * |---|---|
 * | Rust 侧（已修） | 缺 `name` 就跳过 ⇒ 21% 的装备对 agent 隐身 |
 * | **前端侧（本文件）** | 按 `summary` 非空过滤 ⇒ 21% 在面板里看不到 |
 *
 * 两者都是「界面上一切正常」。第二种更阴：agent 那边明明有这本，
 * 用户在面板里搜不到，只会以为「我没装」。
 */

import { describe, expect, it } from "vitest";
import { toPaletteEntries } from "./source";
import type { SkillCatalog } from "$lib/ipc/contract.js";

const catalog = (skills: SkillCatalog["skills"]): SkillCatalog => ({
	skills,
	roots: [
		{ label: "", path: "C:\\Users\\kalul\\.legion\\skills" },
		{ label: "ecosystem", path: "C:\\Users\\kalul\\.agents\\skills" },
	],
});

describe("toPaletteEntries", () => {
	it("保持 IPC 给的顺序（排序判据在 Rust，前端不许重排）", () => {
		const out = toPaletteEntries(
			catalog([
				{ name: "aaa", summary: "甲", path: "a\\SKILL.md" },
				{ name: "bbb", summary: "乙", path: "b\\SKILL.md" },
			])
		);
		expect(out.map((e) => e.kind === "skill" && e.name)).toEqual(["aaa", "bbb"]);
	});

	it("path 原样透传 —— 面板靠它插附件卡", () => {
		const out = toPaletteEntries(
			catalog([{ name: "x", summary: "s", path: "C:\\root\\x\\SKILL.md" }])
		);
		expect(out[0].kind === "skill" && out[0].path).toBe("C:\\root\\x\\SKILL.md");
	});

	/**
	 * ⭐⭐ **主验收**：`summary` 为空的本**必须在候选里**。
	 *
	 * 43 本真技能里 9 本没写 description。把它们过滤掉 =
	 * 「面板说没有，agent 却能用」—— 用户不会报这个 bug，他只会以为没装。
	 */
	it("summary 为空的本不许被过滤掉（21% 隐身那个病）", () => {
		const out = toPaletteEntries(
			catalog([
				{ name: "has-desc", summary: "有说明", path: "a\\SKILL.md" },
				{ name: "no-desc", summary: "", path: "b\\SKILL.md" },
			])
		);
		expect(out).toHaveLength(2);
		expect(out.some((e) => e.kind === "skill" && e.name === "no-desc")).toBe(true);
	});

	it("空清单 ⇒ 空候选（不是异常、也不是塞一条占位）", () => {
		expect(toPaletteEntries(catalog([]))).toEqual([]);
	});
});
