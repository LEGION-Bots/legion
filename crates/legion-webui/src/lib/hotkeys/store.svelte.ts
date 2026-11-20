/**
 * 快捷键 store —— 响应式层（**薄**）。
 *
 * 分工：
 * ```
 * combo.ts      纯函数：解析 / 格式化 / 匹配 / 冲突    ← 有单测
 * bindings.ts   纯函数：合并 / 差异 / 存储抽象        ← 有单测
 * registry.ts   纯数据：命令表 + 默认键位             ← 有单测
 * store.svelte.ts（本文件）  只做：持状态 / 读写存储 / 暴露给组件
 * ```
 *
 * 判据：**这里不该出现任何判断逻辑** —— 所有 if 都该在纯函数里，那样才测得出来。
 */

import {
  formatCombo,
  findConflicts,
  conflictOf,
  parseCombo,
  stringifyCombo,
  type Platform,
} from "./combo";
import { mergeBindings, diffFromDefault, validateCombo, type Bindings, type HotkeyStorage } from "./bindings";
import { DEFAULT_BINDINGS, COMMAND_BY_ID, commandsByGroup, type CommandGroup } from "./registry";

/** 命令的执行体 —— 由消费方（组件 / 平台壳）在运行时注册 */
export type CommandHandler = () => void | Promise<void>;

export type HotkeyState = {
  /** 实际生效的绑定（默认 + 用户配置合并后） */
  readonly bindings: Bindings;
  /** 当前的平台（决定 `⌘` 还是 `Ctrl`） */
  readonly platform: Platform;
  /** 配置是否已从存储读回（真环境要等 IPC，快通道里立刻 true） */
  readonly ready: boolean;
};

/**
 * 造一个 store。
 *
 * ## ⚠️⚠️ `initialPlatform` 默认是 `"unknown"`，不是 `"macos"`
 *
 * 曾经默认 `"macos"`，注释写的是「错也错得好看」—— 在 mac 上确实好看，
 * **在 Windows 上是错的**：`formatCombo` 见到 `"macos"` 就出 `⌘`，而真机是 Windows。
 * issue #741 截图就是用户看到的那堆 `⌘`。
 *
 * 而且它是**静默降级**：默认值错了不报错，只是显示成另一个平台。
 * 唯一的纠正点是 `initHotkeys()` 里 `osInfo` 回来后的 `setPlatform()` ——
 * 那个调用在 App2 转正时跟 dispatcher 一起丢了 ⇒ 没人纠正 ⇒ 永远是 macos。
 *
 * 现在默认 `"unknown"` ⇒ `isMac` 为 false ⇒ 显示 Ctrl 风格。
 *
 * ### 代价（有意选的，别当成 bug 改回去）
 *
 * macOS 用户如果 `osInfo` 失败，会看到 `Ctrl+.` 而不是 `⌘.` ——
 * 即「错得像个 Windows 用户」。取这个方向是因为 Windows 用户是多数派，
 * 而且 `Ctrl` 这串文字在 mac 上至少**看得懂**（`⌘` 在 Windows 上毫无意义）。
 */
export function createHotkeyStore(storage: HotkeyStorage, initialPlatform: Platform = "unknown") {
  // ── 状态 ──
  let bindings = $state<Bindings>(mergeBindings(null));
  let platform = $state<Platform>(initialPlatform);
  let ready = $state(false);

  /** 执行体注册表 —— **不进 $state**，它不是渲染数据（改了不用重渲染） */
  const handlers = new Map<string, CommandHandler>();

  /**
   * 变更订阅者 —— ⚠️ **给非 Svelte 的消费方用**（`use:hotkeyTip` 这类 DOM action）。
   *
   * `$state` 只对**模板里读它的人**自动生效。而 action 是通过 DOM 直接写文本的，
   * 它读 `store.bindings` 的那一刻不在响应式上下文里 —— 改了 bindings 它收不到通知。
   *
   * 实测代价（2026-11-09 探针）：改键后 action 生成的 `Ctrl+.` **不跟着变** ——
   * 「单一事实源」当时是**假的**。所以必须有显式订阅。
   */
  const listeners = new Set<() => void>();

  /** 通知所有订阅者（bindings / 平台一变就调） */
  function notify() {
    for (const fn of listeners) fn();
  }

  // ── 派生 ──
  /** 冲突表：`规范组合 → 命令 id 数组`，只含真冲突的 */
  const conflicts = $derived(findConflicts(bindings));

  // ── 动作 ──

  /**
   * 从存储读回配置。启动时调一次。
   *
   * ⚠️ **读失败不能挂** —— 存储坏了就归默认（快捷键全废比应用起不来好）。
   */
  async function load(): Promise<void> {
    try {
      const user = await storage.load();
      bindings = mergeBindings(user);
      notify();
    } catch {
      // 读不到就保持默认 —— 已经在初始 $state 里了
    } finally {
      ready = true;
    }
  }

  /** 落盘（只写差异，不写全量快照） */
  async function persist(): Promise<void> {
    try {
      await storage.save(diffFromDefault(bindings));
    } catch {
      /* 存储失败不该让改键这个动作看起来失败 —— 内存里已经生效了 */
    }
  }

  /**
   * 改一个键位。
   *
   * @returns `null` = 成功；否则是拒绝理由（`"invalid"`）
   *
   * ⚠️ **冲突不拒绝** —— 冲突要让用户当场看见，不是不让设（见 `validateCombo` 注释）。
   */
  async function setKey(id: string, combo: string | null): Promise<string | null> {
    if (!COMMAND_BY_ID.has(id)) return "unknown-command";

    const err = validateCombo(combo);
    if (err) return err;

    // 规范化后再存（`Alt+Mod+K` → `Mod+Alt+K`），否则冲突检测会漏
    const c = combo ? parseCombo(combo) : null;
    const normalized = c ? stringifyCombo(c) : null;
    bindings = { ...bindings, [id]: normalized };
    notify();
    await persist();
    return null;
  }

  /** 恢复单个命令的默认键位 */
  async function resetKey(id: string): Promise<void> {
    if (!COMMAND_BY_ID.has(id)) return;
    bindings = { ...bindings, [id]: DEFAULT_BINDINGS[id] ?? null };
    notify();
    await persist();
  }

  /** 全部恢复默认 */
  async function resetAll(): Promise<void> {
    bindings = { ...DEFAULT_BINDINGS };
    notify();
    await persist();
  }

  /** 注册一个命令的执行体 —— 由消费方在挂载时调 */
  function registerHandler(id: string, fn: CommandHandler): () => void {
    handlers.set(id, fn);
    return () => {
      // ⚠️ 只在「还是我自己」时才删 —— 避免后注册的先被卸载时把别人删掉
      if (handlers.get(id) === fn) handlers.delete(id);
    };
  }

  /** 执行一个命令（找不到执行体就静默） */
  async function exec(id: string): Promise<void> {
    const fn = handlers.get(id);
    if (!fn) return;
    await fn();
  }

  /**
   * 这个命令**有没有**执行体。
   *
   * ⚠️ 存在的理由（issue #741）：派发器要**在 `preventDefault` 之前**问这一句。
   * 键位绑了但执行体没注册时，旧行为是「吞掉按键、什么都不做」——
   * 用户以为功能坏了，而浏览器默认行为（比如 `Ctrl+,`）也被无故剥夺。
   * 现在的契约是：**没执行体 = 这个键根本不存在**。
   *
   * ⚠️ 「静默跳过」会让「忘了注册」变得不可观测 —— 所以必须配
   * `verifyHotkeyWiring()`（启动自检）和 `wiring.test.ts`（扫源码的契约测试）
   * 双保险。光有这一道就成了盖住 bug 而不是修掉它。
   */
  function hasHandler(id: string): boolean {
    return handlers.has(id);
  }

  // ── 给组件用的读方法 ──

  /** 某个命令的键位文本（已按平台格式化）。未绑定 ⇒ 空串。 */
  function label(id: string): string {
    return formatCombo(bindings[id], platform);
  }

  /** 某个命令的冲突对象（没有 ⇒ null） */
  function conflictFor(id: string) {
    return conflictOf(id, bindings);
  }

  /** 设置界面用：按分组列出命令 + 它们的当前键位 */
  function groups(): { group: CommandGroup; commands: { id: string; labelKey: string; combo: string; text: string }[] }[] {
    return commandsByGroup().map((g) => ({
      group: g.group,
      commands: g.commands.map((c) => ({
        id: c.id,
        labelKey: c.labelKey,
        combo: bindings[c.id] ?? "",
        text: formatCombo(bindings[c.id], platform),
      })),
    }));
  }

  return {
    // 状态（getter 保持响应式）
    get bindings() {
      return bindings;
    },
    get platform() {
      return platform;
    },
    get ready() {
      return ready;
    },
    get conflicts() {
      return conflicts;
    },
    // 动作
    load,
    setKey,
    resetKey,
    resetAll,
    registerHandler,
    hasHandler,
    exec,
    // 读
    label,
    conflictFor,
    groups,
    // 平台切换（真环境由 `osInfo` 决定，快通道里可手动切来验）
    setPlatform(p: Platform) {
      platform = p;
      notify();
    },
    /**
     * 订阅绑定变化 —— ⚠️ **DOM 消费方必须用它**（见 `listeners` 的注释）。
     * 返回解除函数。
     */
    subscribe(fn: () => void): () => void {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}

export type HotkeyStore = ReturnType<typeof createHotkeyStore>;
