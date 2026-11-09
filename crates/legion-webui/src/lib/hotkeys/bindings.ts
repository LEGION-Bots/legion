/**
 * 快捷键配置的 store —— 把 `combo.ts` 的纯逻辑接到 `$state` + 持久化上（**薄**）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么配置存 Rust（`~/.legion/hotkeys.json`）而不是 localStorage
 * ══════════════════════════════════════════════════════════════
 *
 * 煊问过「一般什么数据放 localStorage」，判据是：
 * **这数据丢了，用户会不会心疼？**
 *
 * | localStorage | Rust（`~/.legion`） |
 * |---|---|
 * | 主题 · 侧栏折叠 · 列宽 | 快捷键配置 · MCP 配置 |
 * | 丢了回默认，不算损失 | 用户花时间配过，丢了要重配 |
 *
 * 快捷键还有三条硬理由：
 *
 * 1. ⚠️ **`LEGION_HOME` 隔离会失灵** —— 破测试靠 `LEGION_HOME=/tmp/legion-dev`
 *    隔离数据根，但 localStorage 在 **WebView 自己的用户目录**，不跟着走
 *    ⇒ 测试数据会串。
 * 2. 用户改了十几个键，清缓存全没了 = 真损失。
 * 3. Rust 侧将来要校验冲突 / 导入导出，读不到 localStorage。
 *
 * ❙ 存储抽象成接口 inject 进来（照 `appearance/enter.svelte.ts` 的手法）：
 *    单测用内存实现，快通道用 localStorage 兜底，真环境走 IPC —— 三者同一个 store。
 */

import { DEFAULT_BINDINGS } from "./registry";
import { parseCombo, stringifyCombo, conflictOf } from "./combo";

/** 用户配置 = `id → combo`。**只存跟默认不同的**（稀疏），省空间也好迁移。 */
export type Bindings = Record<string, string | null>;

/**
 * 持久化能力。
 *
 * ⚠️ 全是 `Promise` —— 真实现是 IPC（异步）。快通道 / 单测里用同步实现也没问题，
 *    因为 store 只 `await`，不关心底层同步还是异步。
 */
export type HotkeyStorage = {
  load(): Promise<Bindings | null>;
  save(bindings: Bindings): Promise<void>;
};

/**
 * 内存实现 —— 单测 / 兜底用。
 *
 * ⚠️ 快通道（浏览器）里也用这个 + localStorage 包一层：
 *    让 UI 能跑起来，但**不代表真环境就是这么存的**。
 */
export function memoryStorage(initial: Bindings | null = null): HotkeyStorage {
  let data = initial;
  return {
    load: async () => data,
    save: async (b) => {
      data = { ...b };
    },
  };
}

/**
 * localStorage 实现 —— **只在快通道兜底**。
 *
 * ⚠️ 真环境**不该**用它（见文件顶部三条理由）。
 * 它存在的意义：`npm run dev` 里没有 Rust，UI 要能验。
 */
export function localStorageStorage(key = "legion.hotkeys"): HotkeyStorage {
  return {
    load: async () => {
      try {
        const raw = globalThis.localStorage?.getItem(key);
        if (!raw) return null;
        const parsed = JSON.parse(raw);
        return parsed && typeof parsed === "object" ? (parsed as Bindings) : null;
      } catch {
        // ⚠️ 坏数据不能让启动挂 —— 归默认（同 `parseSubmitMode` 的判据）
        return null;
      }
    },
    save: async (b) => {
      try {
        globalThis.localStorage?.setItem(key, JSON.stringify(b));
      } catch {
        /* 隐私模式 / 配额满 —— 设置不该因存储崩了而挂 */
      }
    },
  };
}

/**
 * 把「用户配置」和「默认值」合并成**实际生效**的绑定。
 *
 * ⚠️ 判据：用户配置是**稀疏差异**，不是全量快照 ——
 *    这样将来加新命令时，老用户的配置不用迁移，新命令自动拿到默认键。
 *
 * ⚠️ 用户显式设成 `null`（未绑定）要**保留**，不能被默认值盖回去
 *    —— 那等于「用户清空了键位，重启又自己回来了」。
 */
export function mergeBindings(user: Bindings | null): Bindings {
  const out: Bindings = { ...DEFAULT_BINDINGS };
  if (!user) return out;

  for (const [id, combo] of Object.entries(user)) {
    // 只认表里存在的 id —— 删掉的命令留下的孤儿配置直接丢弃
    if (!(id in DEFAULT_BINDINGS)) continue;
    // ⚠️ `null` 是有意义的（用户主动清空），要保留；`undefined` 才是「没配过」
    if (combo === null) out[id] = null;
    else if (typeof combo === "string") {
      // 规范化：`Alt+Mod+K` 存成 `Mod+Alt+K`，否则冲突检测会漏
      const c = parseCombo(combo);
      out[id] = c ? stringifyCombo(c) : null;
    }
  }
  return out;
}

/**
 * 从「生效绑定」里倒推出**要落盘的稀疏差异**。
 *
 * 只存跟默认不同的 —— 这样默认值将来调整时，没改过的用户自动跟着变。
 */
export function diffFromDefault(effective: Bindings): Bindings {
  const out: Bindings = {};
  for (const [id, combo] of Object.entries(effective)) {
    const def = DEFAULT_BINDINGS[id] ?? null;
    if (combo !== def) out[id] = combo;
  }
  return out;
}

/**
 * 改键时的**合法性检查**（不只是冲突）。
 *
 * 返回 `null` = 可以正常设置；否则是拒绝理由。
 *
 * ⚠️ 这里刻意**不拦冲突** —— 冲突要「当场看见」而不是「不让你设」。
 *    用户可能就想先设上、后面再理。拦下来反而困惑。
 */
export function validateCombo(combo: string | null): string | null {
  if (!combo) return null; // 清空是合法的
  const c = parseCombo(combo);
  if (!c) return "invalid"; // 只有修饰键 / 空串
  /*
   * ⚠️ 纯修饰键组合（Shift+K 之外的「只有 Shift」）已被 parseCombo 拦掉；
   * 这里只防一类：**裸单字母**在某些场景会和打字冲突。
   * 但我们不禁止 —— 因为配裸键是用户的自由，由 `shouldHandle` 在输入框里让路。
   */
  return null;
}
