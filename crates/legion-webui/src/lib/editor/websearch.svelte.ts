/**
 * ⭐ **联网搜索开关的 store**（#855）—— 输入框那个胶囊按钮的状态。
 *
 * ══════════════════════════════════════════════════════════════
 * 它是 **per-agent** 的，不是全局一个 bool
 * ══════════════════════════════════════════════════════════════
 *
 * ```json
 * { "webSearch": { "t2": true, "cet": false } }
 * ```
 *
 * ## ⚠️ 为什么（这条改过一版，改的理由值得留着）
 *
 * 第一版写成全局 bool，理由是「turn 边界拿不到会话标识」。**结论错了**：
 * `chat_turn` 表的列是 `seq / id / agent_id / …`，**没有会话标识**；
 * 索引就是 `(agent_id, seq DESC)`，注释写「某个 agent 的历史」。
 * ⇒ legion 里没有 conversation 这个维度，**一个 agent 就是一条对话流**。
 *
 * 全局 bool 的实际后果：**A 打开开关，B 的 schema 也跟着变**。
 * 分桶之后各管各的。
 *
 * ## 它控制的是**钱**，所以三条纪律跟别的偏好不一样
 *
 * | 纪律 | 为什么 |
 * |---|---|
 * | **默认关** | 那个工具每次调用扣用户的 dgc 积分 ⇒ 默认开 = 默认花用户的钱 |
 * | **写失败要报** | 「用户以为开了、其实没存上」⇒ 重启后又关了，而他不知道 |
 * | **读失败按关** | 读不出来时开着的代价是「可能花错了钱」，关着的代价只是「这次搜不了」 |
 *
 * ## ⚠️ 写的时候要**先读整份再改一格**
 *
 * `writePreferences` 是**整份覆盖**（它带 `unknown` 字段回写，用来保住本版本
 * 不认识的偏好）。只传 `{ webSearch: { t2: true } }` 会把**别的 agent 的格子**
 * 和 `submitMode` 一起抹掉。照 `submit-mode.svelte.ts` 的写法抄。
 *
 * ## ⚠️ 已知的窄竞态
 *
 * 「读整份 → 改一格 → 写回」在**两处同时被改**时可能丢一个
 * （读-改-写不是原子）。实际触发条件是「两次修改的间隔短于一次 IPC 往返」（毫秒级），
 * 而这两个开关都是人手动点的 —— 不为此造一把前端锁。
 * 真要收敛，正解是后端加一个 `patch_preferences` 命令（只改给定字段）；
 * 那是另一件事，不在 #855。
 *
 * ## ⚠️ 生效时机：**下一个 turn**
 *
 * 前端写完文件，Rust 侧在 `Stage::TurnStart` 才读它对齐工具表。
 * 也就是说：**点开关 → 发消息 → 那一轮就生效**（用户感知上是实时的）。
 * 而「当前这一轮已经在跑了」时改它不会影响正在跑的这轮 ——
 * 它的 `tools` 已经发出去了，这是结构化的事实，不是缺陷。
 *
 * ## ⚠️ 切 agent 要重读
 *
 * 每个 agent 一格 ⇒ 换 agent 后必须重新读（`load(newId)`）。
 * 否则用户会在 cet 的对话里看到 t2 的开关状态 —— **显示错的开关会让人做出错的动作**
 * （他以为开着，去调工具，结果那一轮没这个工具）。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/**
 * 存储能力 —— **异步**（走 IPC 读文件）。
 *
 * 抽成类型是为了单测能注入内存实现（真 IPC 在 vitest 里跑不了）。
 *
 * ⚠️ 两个方法都收 `agentId` —— 这个 store 天然是「按 agent 分的」，
 * 存储层不该假装自己不知道是谁。
 */
export type WebSearchStorage = {
  /** 读**这个 agent** 的开关（`false` = 没开 / 没设过 / 没有这一格） */
  load(agentId: string): Promise<boolean>;
  /** 写**这个 agent** 的开关（失败要 **reject**，见文件头「写失败要报」） */
  save(agentId: string, on: boolean): Promise<void>;
};

/**
 * 真实现：读写 `~/.legion/preferences.json` 的 `webSearch[agentId]`。
 */
export function ipcWebSearchStorage(): WebSearchStorage {
  return {
    async load(agentId) {
      const file = await ipc.call("readPreferences", {});
      // ⚠️ 只有严格的 `true` 才算开 —— 缺格 / undefined / 非布尔值一律当关。
      //    控制花钱的东西不能靠「真值」判断（`"false"` 这个字符串是真值）。
      return file?.webSearch?.[agentId] === true;
    },
    async save(agentId, on) {
      // 先读回整份（保住 submitMode / 头像偏好 / **别的 agent 的格子** / unknown）
      let current: PreferencesFile = {};
      try {
        current = (await ipc.call("readPreferences", {})) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      const ok = await ipc.call("writePreferences", {
        prefs: {
          ...current,
          // ⚠️ 展开旧的 map 再盖一格 —— **别整个替换**
          webSearch: { ...(current.webSearch ?? {}), [agentId]: on },
        },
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
 * 内存存储 —— 单测用（内部就是一张 agentId → bool 的表）。
 */
export function memoryStorage(initial: Record<string, boolean> = {}): WebSearchStorage {
  const m: Record<string, boolean> = { ...initial };
  return {
    load: async (id) => m[id] === true,
    save: async (id, on) => {
      m[id] = on;
    },
  };
}

export function createWebSearchStore(storage: WebSearchStorage = ipcWebSearchStorage()) {
  /**
   * 当前看着哪个 agent 的格子。`null` = 还没有 agent（首帧 / 未登录）。
   */
  let agentId: string | null = null;

  /**
   * 初始值 `false`（= 关）。
   *
   * ⚠️ 不能同步读（IPC 是异步的）⇒ 首帧一定是关。
   * 这个瞬间的差异是**安全的**：闪的方向是「关 → 真值」，
   * 只会让用户以为没开（保守），不会让他以为开着（那样他会去点，反而关掉）。
   * 而真正的花钱决定发生在「下一轮发给模型的 tools 数组」，
   * 那时 Rust 读的是文件（权威），不是这里的内存值。
   */
  let value = $state(false);

  /** 是否已经从存储载入过（针对**当前 agent**） */
  let ready = $state(false);

  /**
   * ⭐ **每次 `load` 领一个号**，只有「最新那一号」的结果才允许写回。
   *
   * # ⚠️ 为什么必须有它（竞态，不是理论推演）
   *
   * `WebSearchToggle` 用 `$effect` 调 `load(agentId)` —— 用户在 agent 之间切换时，
   * 两次 `load` 会**并发**（IPC 读盘是异步的）。没有这个号：
   *
   * ```text
   * load("A") ──await───────┐
   * load("B") ──await──┐     │
   *                   │     └→ value = A 的值   ❌ 而 agentId 已经是 B
   *                   └──────→ value = B 的值     （谁后回谁说了算）
   * ```
   *
   * 结果就是**把 A 的开关显示成 B 的** —— 正是本文件开头那条
   * 「显示错的开关比显示关糟得多」（用户以为开着，发出去却没有那个工具；
   * 或以为关着，其实开着，agent 一搜就花钱）。
   *
   * 判据：**异步写状态必须问一句「我还是最新的那个请求吗」**。
   * （`topup-store` 的 `runId` 是同一形状；那里失效的是**轮询回调**，这里是**读盘结果**。）
   */
  let loadSeq = 0;

  /** 内存立刻生效，落盘异步（失败只记日志，不打扰用户） */
  function set(next: boolean): void {
    /**
     * ⚠️ **本地决定也要领一个新号** —— 可能有一次 `load` 还在飞。
     *
     * 时序（真会发生的，按钮**加载中不禁用**）：切到 B ⇒ `$effect` 发起 `load("B")`
     * ⇒ 用户立刻点开关 ⇒ 那次 `load` 回来读到的是**落盘之前**的旧值
     * ⇒ 把用户刚点的这一下盖回去。结果是**界面「关」而文件里「开」** ——
     * 正是本文件开头那条「以为关着没去关，其实开着，agent 一搜就花钱」。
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
      console.error("[legion] 联网开关：没有当前 agent，这次改动没有落盘");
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
      console.error(`[legion] 联网开关没存住（${who}，本次生效，重启后会丢）：`, e);
    });
  }

  function toggle(): void {
    set(!value);
  }

  /**
   * 切到某个 agent 并读它的开关。
   *
   * ⚠️ **同一个 agent 重复调不会重读**（`ChatPane` 的 `$effect` 可能因为
   * 别的依赖变化而重跑）。重读会把它写入后的内存值盖回文件里的旧值。
   * 真要强制重读（比如外部改了文件）就传 `{ force: true }`。
   */
  async function load(id: string | null, opts: { force?: boolean } = {}): Promise<void> {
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
      console.error(`[legion] 读联网开关失败（${id}），按【关】处理：`, e);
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

export type WebSearchStore = ReturnType<typeof createWebSearchStore>;

/** 单例（这个开关全应用只有一个「当前视图」，但每个 agent 有自己的值） */
let singleton: WebSearchStore | null = null;

export function getWebSearchStore(): WebSearchStore {
  if (!singleton) singleton = createWebSearchStore();
  return singleton;
}

/** 测试用：造一个独立实例（带注入的存储） */
export { createWebSearchStore as createStore };
