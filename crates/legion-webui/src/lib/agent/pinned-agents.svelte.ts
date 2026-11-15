/**
 * **伙伴置顶**（issue #527，UE 定稿 2026-11-15）。
 *
 * > 左侧 agent 列表支持置顶 —— 常用的几个永远排最前面，不随字母序漂走。
 *
 * ⚠️ 这是**排序**问题，不是渲染层级 / z-index / 悬浮置顶。
 * 置顶的 agent 仍然待在这个列表里，只是位置被钉在最前。
 *
 * ## 存哪
 *
 * `~/.legion/preferences.json` 的 `pinnedAgents`（`Vec<String>` 有序数组）。
 *
 * ⚠️ **不是 localStorage** —— 侧栏顺序属于「用户资产」，换台机器、
 * 清缓存就没了，跟 `~/.legion` 里那些人格数据不是一个待遇。
 *
 * ⚠️ **Rust 侧的 `Preferences` struct 不用动**：它只认 `submitMode`，
 * 其余字段走 `#[serde(flatten)] unknown: BTreeMap` 原样保留、写回时带出去
 * （`avatarAnim` / `figureMode` 也是这么走的）。加字段才要动 core，加**值**不用。
 *
 * ## 为什么是有序数组，不是集合
 *
 * 置顶项**自己之间也要有顺序**。用集合的话「我先把 A 置顶再把 B 置顶，谁在上？」
 * 没有答案 —— 只能退回字母序，那用户会觉得自己没控制权。
 *
 * ## 为什么存 id 不存 index / 昵称
 *
 * - `id` 稳定（`AGENTS.md` §2：不改 `profiles/<id>` 的目录名 —— 它是 id 不是名字）
 * - 昵称会改，index 会随列表变化失效
 *
 * ## ⚠️ 命名陷阱：这里不用 `pin` / `togglePin`
 *
 * `togglePin` 已经被**工作台 tab 防误关**占用了
 * （`workbench/store.svelte.ts` / `events/wire.ts` / i18n `pin` 键）。
 * 那是「别让这个 tab 被误关」，这是「把它排到最前面」—— 两回事。
 * ⇒ 这里一律 `pinned` / `pinnedAgents` / `togglePinnedAgent`。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/** `preferences.json` 里的键名（camelCase，跟前端其它偏好一致） */
export const PINNED_KEY = "pinnedAgents";

/**
 * 存储能力。异步（真实现走 IPC 读文件）。
 *
 * 单测注入内存版，不用碰真文件。
 */
export type PinnedStorage = {
  /** 读整份偏好（`null` = 文件还不存在） */
  load(): Promise<PreferencesFile | null>;
  /** 写一份补丁（内部读-合并-整份写回） */
  save(patch: Partial<PreferencesFile>): Promise<void>;
};

/**
 * 真实现：`~/.legion/preferences.json`。
 *
 * ⚠️ **回写要保持整份** —— `submitMode` / `avatarAnim` / `figureMode` 等
 * 别的字段不能因为我们改了置顶就被删掉。所以 save 前先读一次，合并后整份写回。
 *
 * ⚠️ **必须看返回值**：Rust 侧写失败返回 `false`，**不会 reject**
 * ⇒ 光 `.catch()` 接不到。这个坑 `avatar-prefs` 已经踩过一次
 * （代价：`preferences.json` 从来没被创建过，而所有测试全绿）。
 */
export function ipcPinnedStorage(): PinnedStorage {
  return {
    load: () => ipc.call("readPreferences", {}),
    async save(patch) {
      let current: PreferencesFile = {};
      try {
        current = (await ipc.call("readPreferences", {})) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      const ok = await ipc.call("writePreferences", { prefs: { ...current, ...patch } });
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/** 内存存储（单测用） */
export function memoryPinnedStorage(initial: PreferencesFile | null = null): PinnedStorage {
  let v = initial;
  return {
    load: async () => v,
    save: async (p) => {
      v = { ...(v ?? {}), ...p };
    },
  };
}

/**
 * 从 `PreferencesFile` 里解出置顶 id 数组。
 *
 * ⚠️ **脏数据一律跳过，不报错**（跟 `normalize_submit_mode` 同一条判据）：
 * 这个文件可能被手改、被旧版本写过。一个坏元素不该让整个侧栏排不出来。
 *
 * ⚠️ **顺手去重**：手改成 `["a","a"]` 时，如果没有去重，
 * 排序那一步会把同一个 agent 画两遍（`{#each}` 的 key 撞车直接抛错）。
 */
export function parsePinnedAgents(file: PreferencesFile | null | undefined): string[] {
  const raw = (file ?? {})[PINNED_KEY];
  if (!Array.isArray(raw)) return [];

  const seen = new Set<string>();
  const out: string[] = [];
  for (const v of raw) {
    if (typeof v !== "string") continue;
    const id = v.trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    out.push(id);
  }
  return out;
}

/**
 * 排序：**置顶按用户顺序在前，其余按 id 字典序在后**。
 *
 * ## ⚠️ 一个都不置顶 ⇒ 原样返回**同一个数组引用**
 *
 * 这是回归基线（issue #527 判据 3）：不置顶时行为必须跟现在**完全一致**。
 * 现在这个顺序是 Rust 侧 `fs_profile_store` 的 `sort_by(id)` 给的 ——
 * 我们不重排、不复制，让消费者拿到的就是原来那个对象。
 *
 * ## ⚠️ 悬空 id（agent 已被删 / 目录被挪走）怎么办 —— 方案 B
 *
 * **跳过、但不从记录里删**（issue #527 §5① 选 B）。
 * 判据：**置顶是用户的意图，不是当前列表的状态。**
 * agent 临时不在不该抹掉「这是我最常用的一个」这个判断；
 * 它要是回来了，置顶自动恢复。
 *
 * ⚠️ 但**不能把它渲染出来** —— 那会是一个点了没反应的幽灵行。
 */
export function orderAgents<T extends { id: string }>(agents: T[], pinned: string[]): T[] {
  if (pinned.length === 0) return agents;

  const byId = new Map(agents.map((a) => [a.id, a] as const));
  const out: T[] = [];
  const used = new Set<T>();

  for (const id of pinned) {
    const a = byId.get(id);
    // 悬空 id 落在这里 —— 跳过，不进 out
    if (!a || used.has(a)) continue;
    used.add(a);
    out.push(a);
  }
  for (const a of agents) {
    if (used.has(a)) continue;
    out.push(a);
  }
  return out;
}

export function createPinnedAgentsStore(storage: PinnedStorage = ipcPinnedStorage()) {
  let value = $state<string[]>([]);
  /** 是否已经从存储载入过 */
  let ready = $state(false);

  const isPinned = (id: string) => value.includes(id);

  /**
   * 切换置顶。
   *
   * ⚠️ **新钉追加到末尾**（煊 2026-11-15 定稿）——
   * 钉是「加入常用区」，插入位置该稳定；每次插队会持续搅动
   * 用户已经熟悉的顺序，而置顶区通常只有 2~4 个，位置差异本来就小。
   *
   * ⚠️ **内存先改（同步），落盘异步 fire-and-forget** ——
   * 点一下就要立刻看到顺序变化，不该被磁盘问题打断。
   * 但失败**必须记日志**，否则「存不住」是永久的静默 bug。
   */
  function toggle(id: string): void {
    value = value.includes(id) ? value.filter((x) => x !== id) : [...value, id];
    void storage.save({ [PINNED_KEY]: value }).catch((e) => {
      console.error(`[legion] 伙伴置顶没存住（本次生效，重启后会丢）：`, e);
    });
  }

  /** 启动时载入 */
  async function load(): Promise<void> {
    try {
      value = parsePinnedAgents(await storage.load());
    } catch {
      /* 读失败 ⇒ 当作一个都没置顶，不阻塞启动 */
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
    toggle,
    load,
  };
}

export type PinnedAgentsStore = ReturnType<typeof createPinnedAgentsStore>;

/** 单例 */
let singleton: PinnedAgentsStore | null = null;

export function getPinnedAgents(): PinnedAgentsStore {
  if (!singleton) singleton = createPinnedAgentsStore();
  return singleton;
}
