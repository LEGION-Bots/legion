/**
 * ⭐ **「这个 agent 这个能力开没开」的 store 工厂** —— 从 #855 的单实例抽出来的（#867）。
 *
 * ══════════════════════════════════════════════════════════════
 * 它服务的两个消费者（形状**完全同构**，只是键名不同）
 * ══════════════════════════════════════════════════════════════
 *
 * | 能力 | `preferences.json` 的键 | 控制的工具 | 进 input 的顺序 |
 * |---|---|---|---|
 * | 联网搜索（#855） | `webSearch` | `legion-websearch` | 第一个 |
 * | 专业数据集（#867） | `dataPro` | `legion-datapro` | 第二个 |
 *
 * ## ⚠️ 为什么是工厂，不是「复制一份改三个字符串」
 *
 * `websearch.svelte.ts` 那 284 行里真正有逻辑的只有三样：
 *
 * 1. **per-agent 布尔**（`{ "t2": true }`，不是全局一个 bool）
 * 2. **`loadSeq` 竞态号**（切 agent 时两次 `load` 并发，迟到的结果不许覆盖新的）
 * 3. **写失败留痕**（`writePreferences` 返回 `false` 时不 reject，光 catch 接不到）
 *
 * 复制一份就是两份竞态逻辑 —— 而竞态 bug 的修法一旦只落在一份上，
 * 另一份会以「偶发显示错开关」的形态存在，查起来比现在贵十倍。
 *
 * ## ⚠️ 两个「绑定时 / 读时」必须分清（同 Rust 侧 `WebSearchRuntime` 的判据）
 *
 * | 什么 | 什么时候定 | 为什么 |
 * |---|---|---|
 * | **管哪个能力**（`prefKey`） | **构造时**，永不变 | 一个 store 实例服务一个键；混用就是「点了 A 写进 B」 |
 * | **看着哪个 agent**（`agentId`） | **每次 `load(id)` 现定** | 用户随时切 agent，每个 agent 一格 |
 *
 * 这两件事混起来就会得出「只能全局一个开关」那个错结论（#855 已经错过一次）。
 *
 * ## ⚠️ 它控制的是**钱**
 *
 * 两个能力的工具**每调一次都扣用户的 dgc 积分**。所以三条纪律跟别的偏好不一样：
 *
 * | 纪律 | 为什么 |
 * |---|---|
 * | **默认开**（2026-12-12 翻转） | 从没表态的 agent 默认开，用户不想花钱就自己关；显式关仍生效。煊拍板：怕扣积分而默认关是考虑过度 |
 * | **写失败要报** | 「以为关了、其实没存上」⇒ 重启后又开了，而他不知道 |
 * | **读失败按关** | 读不出来 ≠ 确认没配过，不能替用户假设开；关着只是「这次用不了」 |
 *
 * ## ⚠️ 写的时候要**先读整份再改一格**
 *
 * `writePreferences` 是**整份覆盖**（它带 `unknown` 字段回写，用来保住本版本
 * 不认识的偏好）。只传 `{ dataPro: {...} }` 会把 `webSearch` 的**所有格子**
 * 和 `submitMode` 一起抹掉。
 *
 * 这个 bug 的表现是「联网有时候自己关了」—— 用户会以为它一直开着，
 * 而下一轮 Rust 读到的是关。**极难查，且直接关系到花不花钱。**
 * ⇒ 见 [`prefFileStorage`]，那条路径有专门测试（`agent-flag.test.ts`）。
 *
 * ## ⚠️ 生效时机：**下一个 turn**
 *
 * 前端写完文件，Rust 侧在 `Stage::TurnStart` 才读它对齐工具表
 * （`capability_sync.rs`）。⇒ 点开关 → 发消息 → 那一轮就生效；
 * 正在跑的这一轮不受影响（它的 `tools` 早发出去了）。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/**
 * 一个「付费能力」在 `preferences.json` 里的键名。
 *
 * ⚠️ 加第三个能力时**只加到这里** —— 别再去建第三个 store 文件。
 * 同时读一眼 `preferences.rs` 里那段「为什么不合并成大表」。
 */
export const CAPABILITY_PREF_KEYS = ["webSearch", "dataPro"] as const;

export type CapabilityPrefKey = (typeof CAPABILITY_PREF_KEYS)[number];

/**
 * 存储能力 —— **异步**（走 IPC 读文件）。
 *
 * 抽成类型是为了单测能注入内存实现（真 IPC 在 vitest 里跑不了）。
 *
 * ⚠️ 两个方法都收 `agentId` —— 这个 store 天然是「按 agent 分的」，
 * 存储层不该假装自己不知道是谁。
 */
export type AgentFlagStorage = {
  /** 读**这个 agent** 的开关（`false` = 没开 / 没设过 / 没有这一格） */
  load(agentId: string): Promise<boolean>;
  /** 写**这个 agent** 的开关（失败要 **reject**，见文件头「写失败要报」） */
  save(agentId: string, on: boolean): Promise<void>;
};

/**
 * 读写**整份** `preferences.json` —— 注入点。
 *
 * ## ⚠️ 为什么要单独抽出这一层（#867 加的）
 *
 * 「写 A 不抹 B」那个 bug **发生在这个层次**（整份覆盖），不是 store 那一层。
 * 如果测试只能注入 per-key 的内存表（[`memoryStorage`]），那个 bug
 * **结构上测不出来** —— 因为两个 store 各自拿着独立的表，压根不会互相覆盖。
 *
 * 抽出来之后，测试可以注入一份**共享的假文件**，两个 store 各拿
 * `prefFileStorage(sameIO, "webSearch")` / `prefFileStorage(sameIO, "dataPro")`，
 * 然后真的验「开 datapro 之后 webSearch 的格子还在」。
 *
 * 判据：**测不到的路径等于没有那条路径**。抽这一层的唯一理由就是让它可测。
 */
export type PrefFileIO = {
  read(): Promise<PreferencesFile>;
  write(prefs: PreferencesFile): Promise<boolean>;
};

/** 真实现：走 IPC。 */
export function ipcPrefFileIO(): PrefFileIO {
  return {
    read: async () => (await ipc.call("readPreferences", {})) ?? {},
    write: async (prefs) => await ipc.call("writePreferences", { prefs }),
  };
}

/** 运行时判断一个值是不是「agentId → bool」那张表。 */
function asFlagMap(v: unknown): Record<string, boolean> {
  return v && typeof v === "object" && !Array.isArray(v)
    ? (v as Record<string, boolean>)
    : {};
}

/**
 * 真实现：读写 `preferences.json` 的 `[prefKey][agentId]`。
 *
 * 这是本地唯一的「真」路径 —— 生产上 `websearch` 和 `datapro` 两个 store
 * 都是它造的，只是 `prefKey` 不同。
 */
export function prefFileStorage(
  io: PrefFileIO,
  prefKey: CapabilityPrefKey,
): AgentFlagStorage {
  return {
    async load(agentId) {
      const file = await io.read();
      // ⚠️ 缺格（undefined）= 从没表态 ⇒ 默认开；显式 false 或脏值（非布尔）⇒ 关。
      //    控制花钱的东西不能靠「真值」判断（`"false"` 这个字符串是真值，必须当关）。
      //    与 Rust `enabled()` 对齐：那边 JSON 反序列化失败也走「关」。
      const v = asFlagMap(file?.[prefKey])[agentId];
      return v === undefined ? true : v === true;
    },
    async save(agentId, on) {
      // 先读回整份（保住 submitMode / 头像偏好 / **另一个能力的格子** / unknown）
      let current: PreferencesFile = {};
      try {
        current = (await io.read()) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      const ok = await io.write({
        ...current,
        // ⚠️⚠️ 展开旧的 map 再盖一格 —— **别整个替换**。
        //    漏了这个展开 ⇒ 别的 agent 的格子被清掉。
        //    漏了上面的 `...current` ⇒ 另一个能力和所有别的偏好被清掉（§4.3 那个 bug）。
        [prefKey]: { ...asFlagMap(current?.[prefKey]), [agentId]: on },
      });
      /**
       * ⚠️ **必须看返回值**（2026-11-10 那条教训，`submit-mode` 踩过）。
       *
       * Rust 侧 `write_preferences` 返回 `bool`：`false` = 写盘失败，
       * 它**不会 reject** ⇒ 光 `.catch()` 一个字都接不到，失败完全无声。
       */
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/**
 * **共享一份内存文件**的 IO —— 专门给「写 A 不抹 B」那条测试用。
 *
 * ⚠️ 它的语义必须与 `ipcPrefFileIO` **一致**（整份读写、不合并），
 * 否则测出来的绿是假的。所以它是「把整份对象换个位置放」，不做任何聪明处理。
 */
export function memoryPrefFile(initial: PreferencesFile = {}) {
  let file: PreferencesFile = { ...initial };
  const io: PrefFileIO = {
    read: async () => ({ ...file }),
    write: async (prefs) => {
      file = prefs;
      return true;
    },
  };
  return { io, read: () => file };
}

/**
 * 内存存储 —— 单测用（内部就是一张 agentId → bool 的表）。
 *
 * ⚠️ 语义与 [`prefFileStorage`] 一致：缺格 = 默认开，显式 false = 关。
 *
 * ⚠️ 它**测不了**「写 A 抹 B」—— 每个 store 拿一张独立的表，压根不会互相覆盖。
 * 那条要走 [`memoryPrefFile`] + [`prefFileStorage`]。
 */
export function memoryStorage(
  initial: Record<string, boolean> = {},
): AgentFlagStorage {
  const m: Record<string, boolean> = { ...initial };
  return {
    load: async (id) => (m[id] === undefined ? true : m[id] === true),
    save: async (id, on) => {
      m[id] = on;
    },
  };
}

export function createAgentFlagStore(
  storage: AgentFlagStorage = prefFileStorage(ipcPrefFileIO(), "webSearch"),
) {
  /**
   * 当前看着哪个 agent 的格子。`null` = 还没有 agent（首帧 / 未登录）。
   */
  let agentId: string | null = null;

  /**
   * 初始值 `true`（= 默认开，2026-12-12 翻转）。
   *
   * ⚠️ 不能同步读（IPC 是异步的）⇒ 首帧用默认值，load 回来再对齐真值。
   * 默认开之后，闪的方向变成「开 → 显式关」：只有用户显式关过才会这样闪，
   * 那正是他要的状态。反过来若首帧给 false，用户看到「关」会去点一下想打开，
   * 结果把真值 true 关掉了 —— 方向就反了。
   * 真正的花钱决定发生在「下一轮发给模型的 tools 数组」，
   * 那时 Rust 读的是文件（权威），不是这里的内存值。
   */
  let value = $state(true);

  /** 是否已经从存储载入过（针对**当前 agent**） */
  let ready = $state(false);

  /**
   * ⭐ **每次 `load` 领一个号**，只有「最新那一号」的结果才允许写回。
   *
   * # ⚠️ 为什么必须有它（竞态，不是理论推演）
   *
   * 胶囊组件用 `$effect` 调 `load(agentId)` —— 用户在 agent 之间切换时，
   * 两次 `load` 会**并发**（IPC 读盘是异步的）。没有这个号：
   *
   * ```text
   * load("A") ──await───────┐
   * load("B") ──await──┐     │
   *                   │     └→ value = A 的值   ❌ 而 agentId 已经是 B
   *                   └──────→ value = B 的值     （谁后回谁说了算）
   * ```
   *
   * 结果就是**把 A 的开关显示成 B 的** —— 用户以为开着，发出去却没有那个工具；
   * 或以为关着，其实开着，agent 一调就花钱。
   *
   * 判据：**异步写状态必须问一句「我还是最新的那个请求吗」**。
   */
  let loadSeq = 0;

  /** 内存立刻生效，落盘异步（失败只记日志，不打扰用户） */
  function set(next: boolean): void {
    /**
     * ⚠️ **本地决定也要领一个新号** —— 可能有一次 `load` 还在飞。
     *
     * 时序（真会发生的，按钮**加载中不禁用**）：切到 B ⇒ `$effect` 发起 `load("B")`
     * ⇒ 用户立刻点开关 ⇒ 那次 `load` 回来读到的是**落盘之前**的旧值
     * ⇒ 把用户刚点的这一下盖回去。结果是**界面「关」而文件里「开」**。
     *
     * 领号之后，那次 load 在 `seq !== loadSeq` 处直接返回，一个字都不写。
     */
    ++loadSeq;
    // 用户刚做了权威决定 ⇒ 不用再等读盘（也避免下面那次 load 被 `ready` 拦掉后
    // 永远停在「没载入」）。落盘失败时内存值照样生效，见下面那条注释。
    ready = true;
    value = next;
    const who = agentId;
    if (!who) {
      // 没有 agent ⇒ 按钮本来就是 disabled，走到这儿说明调用方漏了门。
      // ⚠️ 不静默吞：留一条日志，不然「点了没存上」又是一桩无痕迹的 bug。
      // i18n-exempt: 开发者看的异常文案
      console.error("[legion] 付费能力开关：没有当前 agent，这次改动没有落盘");
      return;
    }
    void storage.save(who, next).catch((e) => {
      /**
       * ⚠️ 失败要留痕，不能吞干净（同 `submit-mode` 的判据）。
       *
       * 「不弹错」是对的（用户点一下就该看到变化），但「一句都不留」是错的 ——
       * 那正是「参数名对不上 ⇒ 从来存不进去 ⇒ 重开就重置」活了半年的原因。
       */
      // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
      console.error(
        `[legion] 付费能力开关没存住（${who}，本次生效，重启后会丢）：`,
        e,
      );
    });
  }

  function toggle(): void {
    set(!value);
  }

  /**
   * 切到某个 agent 并读它的开关。
   *
   * ⚠️ **同一个 agent 重复调不会重读**（组件的 `$effect` 可能因为
   * 别的依赖变化而重跑）。重读会把它写入后的内存值盖回文件里的旧值。
   * 真要强制重读（比如外部改了文件）就传 `{ force: true }`。
   */
  async function load(
    id: string | null,
    opts: { force?: boolean } = {},
  ): Promise<void> {
    if (id === agentId && ready && !opts.force) return;

    // ⚠️ 领号要在**任何 await 之前**，且必须在改 `agentId` 之前 ——
    //    这两个顺序都能错，错了就退化成没号。
    const seq = ++loadSeq;

    agentId = id;
    ready = false;

    if (id == null) {
      // 没有 agent ⇒ 关（不是「保持上一个 agent 的值」—— 那会张冠李戴）
      value = false;
      ready = true;
      return;
    }

    try {
      const loaded = await storage.load(id);
      // ⚠️ 我已经过期了（中间有更新的 load 领了号）⇒ **一个字都不写**，
      //    包括 `value` 和 `ready`。写了就覆盖了别人的值 / 别人的加载态。
      if (seq !== loadSeq) return;
      value = loaded;
    } catch (e) {
      if (seq !== loadSeq) return;
      // 读失败 ⇒ 关（保守方向）
      value = false;
      // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
      console.error(`[legion] 读付费能力开关失败（${id}），按【关】处理：`, e);
    } finally {
      // ⚠️ `ready` 同理：过期的那次不该把「正在载入」标志清掉
      if (seq === loadSeq) ready = true;
    }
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
    set,
    toggle,
    load,
  };
}

export type AgentFlagStore = ReturnType<typeof createAgentFlagStore>;

/**
 * 单例表 —— **按能力分**。
 *
 * ⚠️ 不能用单个变量：两个能力是两份独立状态，共用一个实例会让
 * 「点 datapro 把 websearch 的显示改了」。
 */
const singletons = new Map<CapabilityPrefKey, AgentFlagStore>();

/** 取（或造）某个能力的单例。 */
export function getAgentFlagStore(key: CapabilityPrefKey): AgentFlagStore {
  let s = singletons.get(key);
  if (!s) {
    s = createAgentFlagStore(prefFileStorage(ipcPrefFileIO(), key));
    singletons.set(key, s);
  }
  return s;
}

/** 测试用：清掉单例（避免用例之间互相污染）。 */
export function resetAgentFlagSingletons(): void {
  singletons.clear();
}
