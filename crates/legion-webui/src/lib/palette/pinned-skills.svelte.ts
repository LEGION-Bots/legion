/**
 * **技能快捷入口**（2026-11-30，煊的需求；2026-12-03 改 per-agent + Tab 可取消）。
 *
 * > 加一个 skill 可以 Tab 把它钉在聊天输入框上方，让用户一键插入 skill。
 * > 鼠标移上去右上角有个关闭按钮可以关掉。
 * >
 * > 2026-12-03 煊：「tab 钉住后，可不可以 tab 取消钉住？」
 * > 「现在这个技能钉住是所有 agent 共享一个钉住记录。可不可以做到 per-agent？」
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
 * ## ⭐ per-agent（2026-12-03）
 *
 * 值形状从 `string[]` 改成 **`Record<agentId, string[]>`**：
 *
 * ```json
 * { "pinnedSkills": { "ade": ["verify-discipline"], "er": ["ci-and-probe"] } }
 * ```
 *
 * 为什么不是全局一份：每本技能服务的**是某一个 agent 的活**。
 * ade 钉的 QA 书对 er 没意义，挤在同一个条上只会互相污染。
 * 先例是 `webSearch` / `dataPro`（`lib/editor/agent-flag.svelte.ts`）——
 * 同一份文件里已经有「per-agent 一格」的成熟形状，这里抄它，不另发明。
 *
 * ### ⚠️ 迁移：旧版是裸数组，不能丢
 *
 * ≤ 2026-12-02 的版本写的是 `"pinnedSkills": ["a", "b"]`。
 * 读到时（[`parseLegacyPinnedSkills`]）把这份数组**继承给第一个载入的 agent**，
 * 然后落盘成 map 形状（数组那一格被覆盖）。
 *
 * 为什么不「所有 agent 都继承一份」：那就等于没做 per-agent。
 * 用户升级后第一个看到的 agent 保持原样，别的 agent 从空开始 —— 这是最不意外的。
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

/** `pinnedSkills` 的值形状：**agentId → 有序技能名数组**。 */
export type PinnedSkillsMap = Record<string, string[]>;

/**
 * 把任意值收成「干净的有序名字数组」。
 *
 * ⚠️ **脏数据一律跳过，不报错**（跟 `parsePinnedAgents` 同一条判据）：
 * 这个文件可能被手改、被旧版本写过。一个坏元素不该让整条快捷入口消失。
 *
 * ⚠️ **顺手去重**：手改成 `["a","a"]` 时不去重的话，`{#each}` 的 key
 * 撞车直接抛错（Svelte 的 keyed each 会炸，不是画两遍）。
 */
function cleanNames(raw: unknown): string[] {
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
 * 解出「每个 agent 钉了哪几本」。
 *
 * ⚠️ 值不是数组的格子直接跳过；键是空串的跳过。
 * 形状不对（比如还是旧版的裸数组）⇒ 空 map —— 旧数据走
 * [`parseLegacyPinnedSkills`]，两条路各管一种形状，别在这里混着猜。
 */
export function parsePinnedSkillsMap(
  file: PreferencesFile | null | undefined
): PinnedSkillsMap {
  const raw = (file ?? {})[PINNED_SKILLS_KEY];
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};

  const out: PinnedSkillsMap = {};
  for (const [id, names] of Object.entries(raw as Record<string, unknown>)) {
    const key = id.trim();
    if (!key) continue;
    // ⚠️ 只有**值是数组**的格子才算「用户设过」—— 脏值（字符串 / null）
    //    不能变成空数组：空数组的语义是「用户把最后一本删了」，
    //    会让迁移逻辑以为这个 agent 已经有过选择，从而不继承旧数据。
    if (!Array.isArray(names)) continue;
    out[key] = cleanNames(names);
  }
  return out;
}

/**
 * 解出**旧版**（≤ 2026-12-02）的裸数组形状。
 *
 * 只在迁移时用：`pinnedSkills` 是 `string[]` ⇒ 返回它；
 * 已经是 map 形状 / 没有这个键 ⇒ 空数组。
 */
export function parseLegacyPinnedSkills(
  file: PreferencesFile | null | undefined
): string[] {
  const raw = (file ?? {})[PINNED_SKILLS_KEY];
  return Array.isArray(raw) ? cleanNames(raw) : [];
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
  /**
   * 当前看着哪个 agent 的格子。`null` = 还没有 agent（首帧 / 未登录）。
   *
   * ⚠️ 跟 `agent-flag.svelte.ts` 同一条：**看着谁**是每次 `load(id)` 现定的，
   * 不是构造时定死的 —— 用户随时切 agent。
   */
  let agentId: string | null = null;

  let value = $state<string[]>([]);
  /** 是否已经从存储载入过（针对**当前 agent**）—— 载入前别把「空」当成「一本都没钉」 */
  let ready = $state(false);

  /**
   * ⭐ **每次 `load` 领一个号**，只有「最新那一号」的结果才允许写回。
   *
   * 切 agent 时两次 `load` 会并发（IPC 读盘是异步的）。没有这个号：
   *
   * ```text
   * load("A") ──await───────┐
   * load("B") ──await──┐     │
   *                   │     └→ value = A 的值   ❌ 而 agentId 已经是 B
   *                   └──────→ value = B 的值     （谁后回谁说了算）
   * ```
   *
   * 结果就是把 A 的快捷入口画在 B 的输入框上方。判据同 `agent-flag`：
   * **异步写状态必须问一句「我还是最新的那个请求吗」**。
   */
  let loadSeq = 0;

  /**
   * ⭐ **落盘串行化**（2026-12-03 加）。
   *
   * `persist` 内部是「读整份 → 改一格 → 写回」。连着钉两本时两次 `persist`
   * 会并发读同一份旧文件：
   *
   * ```text
   * add(a): 读 {A:[]} ─────────────→ 写 {A:[a]}
   * add(b):      读 {A:[]} ─────────────────→ 写 {A:[b]}   ❌ a 没了
   * ```
   *
   * ⇒ 排成一条链，后一次读到的必然是前一次写完的。
   * 判据：**读-改-写 不能并发，除非它真的是幂等的。**
   */
  let writeChain: Promise<void> = Promise.resolve();

  const isPinned = (name: string) => value.includes(name);

  /**
   * 落盘（异步 fire-and-forget，但**串行**）。
   *
   * ⚠️ **内存先改（同步），落盘异步** —— 点一下就要立刻看到 chip 出现 / 消失，
   * 不该被磁盘问题打断。但失败**必须记日志**：否则「存不住」是永久的静默 bug
   * （`avatar-prefs` 踩过，代价是 `preferences.json` 从来没被创建过而测试全绿）。
   *
   * ⚠️ 每次落盘**先读整份再盖一格**：漏了读 ⇒ 别的 agent 的格子、别的偏好
   * （`submitMode` / 头像 / `webSearch`）会被整份覆盖掉。
   */
  function persist(next: string[]): void {
    const id = agentId;
    if (!id) {
      // 没有 agent ⇒ 没有格子可写。不静默吞：留一条日志，不然又是无痕迹的 bug。
      // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
      console.error("[legion] 技能快捷入口：没有当前 agent，这次改动没有落盘");
      return;
    }

    writeChain = writeChain
      .then(async () => {
        let current: PreferencesFile | null = null;
        try {
          current = await storage.load();
        } catch {
          /* 读不到就当空的 —— 至少把这次改动存下去 */
        }
        const map = parsePinnedSkillsMap(current);
        await storage.save({ [PINNED_SKILLS_KEY]: { ...map, [id]: next } });
      })
      .catch((e) => {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        console.error(
          `[legion] 技能快捷入口没存住（${id}，本次生效，重启后会丢）：`,
          e
        );
      });
  }

  /**
   * 钉一本。
   *
   * ⚠️ **追加到末尾**（跟 `toggle` 同一条 2026-11-15 定稿）：
   * 钉是「加入常用区」，插入位置该稳定；每次插队会搅动用户已经熟悉的顺序。
   *
   * @returns `false` = 本来就在，什么都没发生
   */
  function add(name: string): boolean {
    const n = name.trim();
    if (!n || value.includes(n)) return false;
    // 本地决定也要领号：可能有一次 `load` 还在飞（同 `agent-flag.set`）
    ++loadSeq;
    ready = true;
    value = [...value, n];
    persist(value);
    return true;
  }

  /** 取消钉住。`false` = 本来就不在。 */
  function remove(name: string): boolean {
    if (!value.includes(name)) return false;
    ++loadSeq;
    ready = true;
    value = value.filter((x) => x !== name);
    persist(value);
    return true;
  }

  /**
   * 切换（2026-12-03：palette 里 Tab 走这条 —— 已钉再按 Tab = 取消）。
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

  /**
   * 切到某个 agent 并读它的格子。
   *
   * ⚠️ **同一个 agent 重复调不会重读**（组件的 `$effect` 可能因为别的依赖
   * 变化而重跑）。重读会把它写入后的内存值盖回文件里的旧值。
   * 真要强制重读（比如外部改了文件）就传 `{ force: true }`。
   *
   * ⚠️ 迁移也在这里做：旧版裸数组 ⇒ 继承给**第一个载入的 agent**，然后写回 map。
   */
  async function load(
    id: string | null = null,
    opts: { force?: boolean } = {}
  ): Promise<void> {
    if (id === agentId && ready && !opts.force) return;

    // ⚠️ 领号要在**任何 await 之前**，且必须在改 `agentId` 之前
    const seq = ++loadSeq;

    agentId = id;
    ready = false;
    /**
     * ⚠️ **切 agent 先清空**（2026-12-03，写测试时抽出来的真 bug）。
     *
     * 不清空的话，从 A 切到 B 的读盘窗口里 `value` 还是 A 的列表 ——
     * 用户此时点一下钉，会把「A 的整份列表 + 新这本」写进 **B 的格子**。
     * 方向上的代价：清空只是「切过去后短暂空白」，不清空是「张冠李戴」。
     */
    value = [];

    if (id == null) {
      // 没有 agent ⇒ 空（不是「保持上一个 agent 的值」—— 那会张冠李戴）
      value = [];
      ready = true;
      return;
    }

    try {
      const file = await storage.load();
      // ⚠️ 我已经过期了 ⇒ 一个字都不写（包括 `value` 和 `ready`）
      if (seq !== loadSeq) return;

      const map = parsePinnedSkillsMap(file);
      const legacy = parseLegacyPinnedSkills(file);

      if (!(id in map) && legacy.length > 0) {
        // 迁移：旧数据只继承给第一个载入的 agent，然后立刻落盘成 map 形状
        value = legacy;
        persist(legacy);
      } else {
        value = map[id] ?? [];
      }
    } catch (e) {
      if (seq !== loadSeq) return;
      value = [];
      // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
      console.error(`[legion] 读技能快捷入口失败（${id}），按【空】处理：`, e);
    } finally {
      if (seq === loadSeq) ready = true;
    }
  }

  /** 等落盘链跑完（单测用；业务代码不需要） */
  function flush(): Promise<void> {
    return writeChain;
  }

  return {
    get value() {
      return value;
    },
    get ready() {
      return ready;
    },
    /** 当前看着哪个 agent 的格子 */
    get agent() {
      return agentId;
    },
    isPinned,
    add,
    remove,
    toggle,
    load,
    flush,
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
