import { describe, expect, it, vi } from "vitest";
import {
	createPinnedSkillsStore,
	memoryPinnedStorage,
	parseLegacyPinnedSkills,
	parsePinnedSkillsMap,
	PINNED_SKILLS_KEY,
	resolvePinned,
} from "./pinned-skills.svelte";
import type { PinnedStorage } from "$lib/agent/pinned-agents.svelte";
import type { PreferencesFile } from "$lib/ipc/contract";

describe("parsePinnedSkillsMap —— agentId → 有序名字数组", () => {
	it("键不在 / 形状不对 ⇒ 空 map", () => {
		expect(parsePinnedSkillsMap(null)).toEqual({});
		expect(parsePinnedSkillsMap({})).toEqual({});
		expect(parsePinnedSkillsMap({ [PINNED_SKILLS_KEY]: "verify-discipline" })).toEqual({});
		// 旧版裸数组不算 map —— 那条路走 parseLegacyPinnedSkills
		expect(parsePinnedSkillsMap({ [PINNED_SKILLS_KEY]: ["a"] })).toEqual({});
	});

	it("保留**顺序**，不去排序", () => {
		// 用户先钉 windows-env 再钉 verify-discipline ⇒ 就该是这个顺序。
		// 用 Set 或 sort 会把这个意图抹掉（这是本模块的核心契约）。
		const file: PreferencesFile = {
			[PINNED_SKILLS_KEY]: { ade: ["windows-env", "verify-discipline"] },
		};
		expect(parsePinnedSkillsMap(file)).toEqual({
			ade: ["windows-env", "verify-discipline"],
		});
	});

	it("脏数据跳过、首尾空白剪掉、空串丢掉", () => {
		const file = {
			[PINNED_SKILLS_KEY]: {
				ade: ["verify-discipline", 42, null, "  windows-env  ", "", "   "],
			},
		} as unknown as PreferencesFile;
		expect(parsePinnedSkillsMap(file)).toEqual({
			ade: ["verify-discipline", "windows-env"],
		});
	});

	it("去重（手改成 [a,a] 时 keyed each 会撞车）", () => {
		const file: PreferencesFile = { [PINNED_SKILLS_KEY]: { ade: ["a", "b", "a"] } };
		expect(parsePinnedSkillsMap(file)).toEqual({ ade: ["a", "b"] });
	});

	it("空键 / 值不是数组的格子跳过", () => {
		const file = {
			[PINNED_SKILLS_KEY]: { "  ": ["a"], ade: "nope", er: ["b"] },
		} as unknown as PreferencesFile;
		expect(parsePinnedSkillsMap(file)).toEqual({ er: ["b"] });
	});
});

describe("parseLegacyPinnedSkills —— 旧版裸数组（≤ 2026-12-02）", () => {
	it("数组 ⇒ 原样解析（带清洗）", () => {
		const file: PreferencesFile = {
			[PINNED_SKILLS_KEY]: ["verify-discipline", "  windows-env  ", 42, "a", "a"],
		};
		expect(parseLegacyPinnedSkills(file)).toEqual([
			"verify-discipline",
			"windows-env",
			"a",
		]);
	});

	it("已经是 map 形状 / 没这个键 ⇒ 空数组", () => {
		expect(parseLegacyPinnedSkills({ [PINNED_SKILLS_KEY]: { ade: ["a"] } })).toEqual([]);
		expect(parseLegacyPinnedSkills({})).toEqual([]);
		expect(parseLegacyPinnedSkills(null)).toEqual([]);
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
	it("add 追加到末尾，重复 add 返回 false 且不改状态", async () => {
		const store = createPinnedSkillsStore(memoryPinnedStorage());
		await store.load("ade");
		expect(store.add("a")).toBe(true);
		expect(store.add("b")).toBe(true);
		expect(store.value).toEqual(["a", "b"]);
		expect(store.add("a")).toBe(false);
		expect(store.value).toEqual(["a", "b"]);
	});

	it("remove 只删指定的那个，不存在时返回 false", async () => {
		const store = createPinnedSkillsStore(memoryPinnedStorage());
		await store.load("ade");
		store.add("a");
		store.add("b");
		expect(store.remove("a")).toBe(true);
		expect(store.value).toEqual(["b"]);
		expect(store.remove("zzz")).toBe(false);
	});

	it("toggle 的返回值表达「现在在不在里面」（palette 的 Tab 走这条）", async () => {
		const store = createPinnedSkillsStore(memoryPinnedStorage());
		await store.load("ade");
		expect(store.toggle("a")).toBe(true); // 刚钉上
		expect(store.value).toEqual(["a"]);
		expect(store.toggle("a")).toBe(false); // 刚取消
		expect(store.value).toEqual([]);
	});

	it("load 读回来；文件里没有这个键 ⇒ 空（不是崩）", async () => {
		const storage = memoryPinnedStorage({
			[PINNED_SKILLS_KEY]: { ade: ["x", "y"] },
		});
		const store = createPinnedSkillsStore(storage);
		await store.load("ade");
		expect(store.value).toEqual(["x", "y"]);
		expect(store.ready).toBe(true);

		const empty = createPinnedSkillsStore(memoryPinnedStorage(null));
		await empty.load("ade");
		expect(empty.value).toEqual([]);
	});

	it("**落盘真的写了这个键**（不是只改了内存）", async () => {
		// ⚠️ 这条是本文件最重要的断言：漏掉它就会变成
		//    「点一下 chip 出现了、重启全没了」而单测全绿（avatar-prefs 踩过）。
		const storage = memoryPinnedStorage({});
		const store = createPinnedSkillsStore(storage);
		await store.load("ade");
		store.add("verify-discipline");
		await store.flush();

		const file = await storage.load();
		expect(file?.[PINNED_SKILLS_KEY]).toEqual({ ade: ["verify-discipline"] });
	});

	it("连着钉两本不会丢第一本（同一个 agent）", async () => {
		// ⚠️ 这条**测不出串行化的缺失** —— 同一个 agent 的后一次 `next` 本来就是
		//    完整数组（[a,b]），后写覆盖前写也还是对的。真能锁住串行化的是下面
		//    「两个 agent 并发写」那条（反向变异验证过：去掉串行化这条照样绿）。
		const storage = memoryPinnedStorage({});
		const store = createPinnedSkillsStore(storage);
		await store.load("ade");
		store.add("a");
		store.add("b");
		await store.flush();

		const file = await storage.load();
		expect(file?.[PINNED_SKILLS_KEY]).toEqual({ ade: ["a", "b"] });
	});

	it("**两个 agent 的落盘并发时互不覆盖**（串行化）", async () => {
		// 跨 agent 才是真的丢数据：两次 persist 各持一个 id，
		// 后写的那次拿着**旧快照**整块盖 map ⇒ 前一个 agent 的格子消失。
		// 必须模拟真 IPC 的读盘延迟，否则碰巧串行、测不出问题。
		let file: PreferencesFile = {};
		const storage: PinnedStorage = {
			load: async () => {
				const snapshot = { ...file };
				await new Promise((r) => setTimeout(r, 0));
				return snapshot;
			},
			save: async (patch) => {
				await new Promise((r) => setTimeout(r, 0));
				file = { ...file, ...patch };
			},
		};

		const store = createPinnedSkillsStore(storage);
		await store.load("ade");
		store.add("a"); // persist1（ade）
		const switching = store.load("er"); // 同步就把 agentId 改成 er 了
		store.add("b"); // persist2（er）—— 若并发，它会拿旧快照把 ade 抹掉
		await switching;
		await store.flush();

		expect(file[PINNED_SKILLS_KEY]).toEqual({ ade: ["a"], er: ["b"] });
	});

	it("落盘失败只记日志，不抛（不能因为磁盘问题打断点击）", async () => {
		const spy = vi.spyOn(console, "error").mockImplementation(() => {});
		const store = createPinnedSkillsStore({
			load: async () => null,
			save: async () => {
				throw new Error("写盘失败");
			},
		});
		await store.load("ade");
		expect(() => store.add("a")).not.toThrow();
		// 内存已经改了 —— 本次会话仍然生效
		expect(store.value).toEqual(["a"]);

		await store.flush();
		expect(spy).toHaveBeenCalled();
		spy.mockRestore();
	});
});

describe("store —— per-agent（2026-12-03）", () => {
	it("每个 agent 各读自己的格子", async () => {
		const storage = memoryPinnedStorage({
			[PINNED_SKILLS_KEY]: { ade: ["a"], er: ["b"] },
		});
		const store = createPinnedSkillsStore(storage);

		await store.load("ade");
		expect(store.value).toEqual(["a"]);

		await store.load("er");
		expect(store.value).toEqual(["b"]);

		await store.load("ade");
		expect(store.value).toEqual(["a"]);
	});

	it("写 A 不抹 B 的格子", async () => {
		const storage = memoryPinnedStorage({
			[PINNED_SKILLS_KEY]: { er: ["x"], ade: ["y"] },
		});
		const store = createPinnedSkillsStore(storage);
		await store.load("ade");
		store.add("z");
		await store.flush();

		const file = await storage.load();
		expect(file?.[PINNED_SKILLS_KEY]).toEqual({ er: ["x"], ade: ["y", "z"] });
	});

	it("**旧版裸数组迁移给第一个载入的 agent**，落盘成 map 形状", async () => {
		const storage = memoryPinnedStorage({ [PINNED_SKILLS_KEY]: ["a", "b"] });
		const store = createPinnedSkillsStore(storage);
		await store.load("ade");
		expect(store.value).toEqual(["a", "b"]);

		await store.flush();
		expect((await storage.load())?.[PINNED_SKILLS_KEY]).toEqual({
			ade: ["a", "b"],
		});
	});

	it("迁移只发生一次：后到的 agent 从空开始，不继承第二份", async () => {
		const storage = memoryPinnedStorage({ [PINNED_SKILLS_KEY]: ["a"] });
		const first = createPinnedSkillsStore(storage);
		await first.load("ade");
		await first.flush();

		const second = createPinnedSkillsStore(storage);
		await second.load("er");
		expect(second.value).toEqual([]);
	});

	it("没有 agent ⇒ 空，不张冠李戴", async () => {
		const store = createPinnedSkillsStore(
			memoryPinnedStorage({ [PINNED_SKILLS_KEY]: { ade: ["a"] } })
		);
		await store.load("ade");
		expect(store.value).toEqual(["a"]);
		await store.load(null);
		expect(store.value).toEqual([]);
	});

	it("连续切 agent：迟到的读盘结果不覆盖新的（loadSeq）", async () => {
		let calls = 0;
		let release!: () => void;
		const gate = new Promise<void>((r) => (release = r));
		const storage: PinnedStorage = {
			load: async () => {
				calls += 1;
				if (calls === 1) await gate; // 第一次（A）故意慢
				return { [PINNED_SKILLS_KEY]: { A: ["a"], B: ["b"] } };
			},
			save: async () => {},
		};

		const store = createPinnedSkillsStore(storage);
		const p1 = store.load("A");
		const p2 = store.load("B");
		await p2;
		expect(store.value).toEqual(["b"]);

		release();
		await p1;
		// A 那次回来时已经过期 ⇒ 一个字都不写
		expect(store.value).toEqual(["b"]);
	});

	it("add 之后一次还在飞的 load 不许把新值盖回去", async () => {
		let release!: () => void;
		const gate = new Promise<void>((r) => (release = r));
		const storage: PinnedStorage = {
			load: async () => {
				await gate;
				return { [PINNED_SKILLS_KEY]: { ade: ["old"] } };
			},
			save: async () => {},
		};

		const store = createPinnedSkillsStore(storage);
		const p = store.load("ade");
		store.add("new"); // 用户抢先钉了一本
		expect(store.value).toEqual(["new"]);

		release();
		await p;
		expect(store.value).toEqual(["new"]);
	});
});
