import { describe, expect, it, vi } from "vitest";
import {
	createPinnedSkillsStore,
	memoryPinnedStorage,
	parsePinnedSkills,
	PINNED_SKILLS_KEY,
	resolvePinned,
} from "./pinned-skills.svelte";
import type { PreferencesFile } from "$lib/ipc/contract";

describe("parsePinnedSkills —— 从 preferences.json 解出钉住的技能名", () => {
	it("键不在 / 值不是数组 ⇒ 空数组", () => {
		expect(parsePinnedSkills(null)).toEqual([]);
		expect(parsePinnedSkills({})).toEqual([]);
		expect(parsePinnedSkills({ [PINNED_SKILLS_KEY]: "verify-discipline" })).toEqual([]);
	});

	it("保留**顺序**，不去排序", () => {
		// 用户先钉 windows-env 再钉 verify-discipline ⇒ 就该是这个顺序。
		// 用 Set 或 sort 会把这个意图抹掉（这是本模块的核心契约）。
		const file: PreferencesFile = { [PINNED_SKILLS_KEY]: ["windows-env", "verify-discipline"] };
		expect(parsePinnedSkills(file)).toEqual(["windows-env", "verify-discipline"]);
	});

	it("脏数据跳过、首尾空白剪掉、空串丢掉", () => {
		const file = {
			[PINNED_SKILLS_KEY]: ["verify-discipline", 42, null, "  windows-env  ", "", "   "],
		} as unknown as PreferencesFile;
		expect(parsePinnedSkills(file)).toEqual(["verify-discipline", "windows-env"]);
	});

	it("去重（手改成 [a,a] 时 keyed each 会撞车）", () => {
		const file: PreferencesFile = { [PINNED_SKILLS_KEY]: ["a", "b", "a"] };
		expect(parsePinnedSkills(file)).toEqual(["a", "b"]);
	});
});

describe("resolvePinned —— 名字对到当前技能清单", () => {
	const entries = [
		{ name: "verify-discipline", path: "C:\\s\\verify-discipline\\SKILL.md" },
		{ name: "windows-env", path: "C:\\s\\windows-env\\SKILL.md" },
	];

	it("找得到的带上 entry，顺序跟钉住的一致", () => {
		const rows = resolvePinned(["windows-env", "verify-discipline"], entries);
		expect(rows.map((r) => r.name)).toEqual(["windows-env", "verify-discipline"]);
		expect(rows[0].entry?.path).toContain("windows-env");
	});

	it("悬空名字默认**不返回**（别画出点了没反应的幽灵 chip）", () => {
		const rows = resolvePinned(["gone-skill", "windows-env"], entries);
		expect(rows.map((r) => r.name)).toEqual(["windows-env"]);
	});

	it("withMissing = true 时悬空的也返回，entry 为 null", () => {
		const rows = resolvePinned(["gone-skill", "windows-env"], entries, true);
		expect(rows).toHaveLength(2);
		expect(rows[0]).toEqual({ name: "gone-skill", entry: null });
		expect(rows[1].entry).not.toBeNull();
	});

	it("同名不同根 ⇒ 取第一个（已知边界，见 pinned-skills 文件头）", () => {
		const dup = [
			{ name: "daisyui/usage", path: "A" },
			{ name: "daisyui/usage", path: "B" },
		];
		const rows = resolvePinned(["daisyui/usage"], dup);
		expect(rows[0].entry?.path).toBe("A");
	});
});

describe("store —— 增删与落盘", () => {
	it("add 追加到末尾，重复 add 返回 false 且不改状态", () => {
		const store = createPinnedSkillsStore(memoryPinnedStorage());
		expect(store.add("a")).toBe(true);
		expect(store.add("b")).toBe(true);
		expect(store.value).toEqual(["a", "b"]);
		expect(store.add("a")).toBe(false);
		expect(store.value).toEqual(["a", "b"]);
	});

	it("remove 只删指定的那个，不存在时返回 false", () => {
		const store = createPinnedSkillsStore(memoryPinnedStorage());
		store.add("a");
		store.add("b");
		expect(store.remove("a")).toBe(true);
		expect(store.value).toEqual(["b"]);
		expect(store.remove("zzz")).toBe(false);
	});

	it("toggle 的返回值表达「现在在不在里面」", () => {
		const store = createPinnedSkillsStore(memoryPinnedStorage());
		expect(store.toggle("a")).toBe(true); // 刚钉上
		expect(store.toggle("a")).toBe(false); // 刚取消
		expect(store.value).toEqual([]);
	});

	it("load 读回来；文件里没有这个键 ⇒ 空（不是崩）", async () => {
		const storage = memoryPinnedStorage({ [PINNED_SKILLS_KEY]: ["x", "y"] });
		const store = createPinnedSkillsStore(storage);
		await store.load();
		expect(store.value).toEqual(["x", "y"]);
		expect(store.ready).toBe(true);

		const empty = createPinnedSkillsStore(memoryPinnedStorage(null));
		await empty.load();
		expect(empty.value).toEqual([]);
	});

	it("**落盘真的写了这个键**（不是只改了内存）", async () => {
		// ⚠️ 这条是本文件最重要的断言：漏掉它就会变成
		//    「点一下 chip 出现了、重启全没了」而单测全绿（avatar-prefs 踩过）。
		const storage = memoryPinnedStorage({});
		const store = createPinnedSkillsStore(storage);
		store.add("verify-discipline");

		// 异步 fire-and-forget ⇒ 等一个微任务轮次
		await Promise.resolve();
		await Promise.resolve();

		const file = await storage.load();
		expect(file?.[PINNED_SKILLS_KEY]).toEqual(["verify-discipline"]);
	});

	it("落盘失败只记日志，不抛（不能因为磁盘问题打断点击）", async () => {
		const spy = vi.spyOn(console, "error").mockImplementation(() => {});
		const store = createPinnedSkillsStore({
			load: async () => null,
			save: async () => {
				throw new Error("写盘失败");
			},
		});
		expect(() => store.add("a")).not.toThrow();
		// 内存已经改了 —— 本次会话仍然生效
		expect(store.value).toEqual(["a"]);

		await Promise.resolve();
		await Promise.resolve();
		expect(spy).toHaveBeenCalled();
		spy.mockRestore();
	});
});
