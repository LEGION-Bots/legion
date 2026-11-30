/**
 * **技能快捷入口**（2026-11-30，煊的需求）。
 *
 * > 加一个 skill 可以 Tab 把它钉在聊天输入框上方，让用户一键插入 skill。
 * > 鼠标移上去右上角有个关闭按钮可以关掉。
 *
 * ## 存哪 —— `~/.legion/preferences.json`，**不是 localStorage**
 *
 * 抄 `$lib/agent/pinned-agents.svelte.ts` 的判据（那里钉的是伙伴顺序）：
 *
 * > 侧栏顺序属于「用户资产」，换台机器、清缓存就没了，
 * > 跟 `~/.legion` 里那些人格数据不是一个待遇。
 *
 * 技能快捷入口是同一类东西 —— 用户花了几分钟挑出「我最常用的五本」，
 * 清一次浏览器缓存就没了是不可接受的。
 *
 * ⇒ 存 `preferences.json` 的 `pinnedSkills`（**有序** `string[]`）。
 * ⚠️ 加**值**不用改 Rust：`Preferences` struct 的 `unknown: BTreeMap`
 * （`#[serde(flatten)]`）会原样保留并带出去。加**字段**才要动 core。
 *
 * ## 为什么身份是 `name` 而不是 `path`
 *
 * | | `name` | `path` |
 * |---|---|---|
 * | 换机器 / 重装 legion | ✅ 还在 | ❌ 绝对路径全废 |
 * | 技能目录改名 | ❌ 失效 | ❌ 失效 |
 * | 可读性（存进 json 之后人看得懂） | ✅ | ❌ |
 *
 * `path` 换台机器就废 —— 而快捷入口的意义恰恰是「我这个人常用的几本」。
 * 所以身份用 `name`（技能名 = 目录名，跟 `AgentId` 同一条思路：
 * **目录名是身份，不是显示名**）。
 *
 * ⚠️ 代价（已知边界，别当没这回事）：**两个 skills 根里若有同名技能**，
 * 按 `name` 只能认到一个。真机上 `listSkills` 是跨根的（`~/.legion/skills`
 * + `~/.agents/skills`），理论上有撞名可能。撞名时取**第一个匹配**
 * （见 `resolvePinned`）。真撞了再升级成 `root+name` 复合键。
 *
 * ## 为什么是有序数组，不是集合
 *
 * 跟 `pinnedAgents` 同一条：钉住的几本**自己之间也要有顺序** ——
 * 用户先钉 A 再钉 B，就该是 A 在左 B 在右。用 Set 就退回字母序，
 * 用户会觉得「我没控制权」。
 *
 * ## ⚠️ 命名：不叫 `pin` / `togglePin`
 *
 * `togglePin` 已经被**工作台 tab 防误关**占用了
 * （`workbench/store.svelte.ts` / `events/wire.ts` / i18n `pin` 键）。
 * 那是「别让这个 tab 被误关」，这是「把技能放到输入框上方」—— 两回事。
 * ⇒ 这里一律 `pinnedSkills` / `togglePinnedSkill`。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import {
  ipcPinnedStorage,
  memoryPinnedStorage,
  type PinnedStorage,
} from "$lib/agent/pinned-agents.svelte";

/**
 * `preferences.json` 里的键名。
 *
 * ⚠️ 跟 `PINNED_KEY`（`"pinnedAgents"`）**必须不同** ——
 * 同名会把伙伴置顶和技能快捷入口写进同一个数组，读的时候互相污染。
 */
export const PINNED_SKILLS_KEY = "pinnedSkills";

/**
 * 解出钉住的技能名数组。
 *
 * ⚠️ **脏数据一律跳过，不报错**（跟 `parsePinnedAgents` 同一条判据）：
 * 这个文件可能被手改、被旧版本写过。一个坏元素不该让整条快捷入口消失。
 *
 * ⚠️ **顺手去重**：手改成 `["a","a"]` 时不去重的话，`{#each}` 的 key
 * 撞车直接抛错（Svelte 的 keyed each 会炸，不是画两遍）。
 */
export function parsePinnedSkills(file: PreferencesFile | null | undefined): string[] {
  const raw = (file ?? {})[PINNED_SKILLS_KEY];
  if (!Array.isArray(raw)) return [];

  const seen = new Set<string>();
  const out: string[] = [];
  for (const v of raw) {
    if (typeof v !== "string") continue;
    const name = v.trim();
    if (!name || seen.has(name)) continue;
    seen.add(name);
    out.push(name);
  }
  return out;
}

/**
 * 把「钉住的名字」对到「当前真实存在的技能」上。
 *
 * ## 悬空名字（技能已删 / 改名）怎么办 —— 跳过渲染，但**不从记录里删**
 *
 * 跟 `orderAgents` 的悬空 id 同一个判据：
 *
 * > **钉住是用户的意图，不是当前列表的状态。**
 *
 * 技能临时不在（比如换了台机器还没装）不该抹掉「这是我最常用的几本」；
 * 它装回来，入口自动恢复。
 *
 * ⚠️ 但**不能把它渲染成一个能点的 chip** —— 那会是一个点了没反应的幽灵入口。
 * 悬空的那些交给 `SkillPinBar` 用虚线样式提示「这本不在了，可一键移除」，
 * 是否真的显示由调用方决定（`withMissing` 参数）。
 *
 * @param names 钉住的名字（有序）
 * @param entries 当前 `listSkills` 的返回
 * @param withMissing `true` = 悬空名字也返回（`entry: null`），给用户一个移除的机会
 */
export function resolvePinned<T extends { name: string }>(
  names: string[],
  entries: T[],
  withMissing = false
): { name: string; entry: T | null }[] {
  const byName = new Map<string, T>();
  for (const e of entries) {
    // 先到先得 —— 撞名时取第一个（见文件头「已知边界」）
    if (!byName.has(e.name)) byName.set(e.name, e);
  }

  const out: { name: string; entry: T | null }[] = [];
  for (const name of names) {
    const entry = byName.get(name) ?? null;
    if (!entry && !withMissing) continue;
    out.push({ name, entry });
  }
  return out;
}

export function createPinnedSkillsStore(storage: PinnedStorage = ipcPinnedStorage()) {
  let value = $state<string[]>([]);
  /** 是否已经从存储载入过 —— 载入前别把「空」当成「用户一本都没钉」 */
  let ready = $state(false);

  const isPinned = (name: string) => value.includes(name);

  /**
   * 落盘（异步 fire-and-forget）。
   *
   * ⚠️ **内存先改（同步），落盘异步** —— 点一下就要立刻看到 chip 出现 / 消失，
   * 不该被磁盘问题打断。但失败**必须记日志**：否则「存不住」是永久的静默 bug
   * （`avatar-prefs` 踩过，代价是 `preferences.json` 从来没被创建过而测试全绿）。
   */
  function persist(next: string[]): void {
    void storage.save({ [PINNED_SKILLS_KEY]: next }).catch((e) => {
      console.error(`[legion] 技能快捷入口没存住（本次生效，重启后会丢）：`, e);
    });
  }

  /**
   * 钉一本。
   *
   * ⚠️ **追加到末尾**（跟 `toggle` 同一条 2026-11-15 定稿）：
   * 钉是「加入常用区」，插入位置该稳定；每次插队会搅动用户已经熟悉的顺序。
   *
   * @returns `false` = 本来就在，什么都没发生（调用方据此决定要不要抖一下 / 提示）
   */
  function add(name: string): boolean {
    const n = name.trim();
    if (!n || value.includes(n)) return false;
    value = [...value, n];
    persist(value);
    return true;
  }

  /** 取消钉住。`false` = 本来就不在。 */
  function remove(name: string): boolean {
    if (!value.includes(name)) return false;
    value = value.filter((x) => x !== name);
    persist(value);
    return true;
  }

  /**
   * 切换。
   *
   * @returns `true` = 现在**在**里面（刚钉上），`false` = 现在不在（刚移除或本来就没有）
   */
  function toggle(name: string): boolean {
    if (value.includes(name)) {
      remove(name);
      return false;
    }
    return add(name);
  }

  /** 启动时载入。读失败 ⇒ 当作一本都没钉，不阻塞启动。 */
  async function load(): Promise<void> {
    try {
      value = parsePinnedSkills(await storage.load());
    } catch {
      /* 读失败不阻塞 —— 快捷入口只是锦上添花，不能拦住聊天 */
    } finally {
      ready = true;
    }
  }

  return {
    get value() {
      return value;
    },
    get ready() {
      return ready;
    },
    isPinned,
    add,
    remove,
    toggle,
    load,
  };
}

export type PinnedSkillsStore = ReturnType<typeof createPinnedSkillsStore>;

/** 单例 —— 同一份钉住列表可能被输入框和面板同时读，不能各自 load() 一份 */
let singleton: PinnedSkillsStore | null = null;

export function getPinnedSkills(): PinnedSkillsStore {
  if (!singleton) singleton = createPinnedSkillsStore();
  return singleton;
}

/** 单测复位（只在这里 export，业务代码别用） */
export function __resetPinnedSkillsForTest(store: PinnedSkillsStore | null = null): void {
  singleton = store;
}

/** 内存存储 re-export —— 单测用，不用自己再写一份 */
export { memoryPinnedStorage };
