/**
 * **图解的展示模式**（2026-11-14，煊定）。
 *
 * > 「我们可以留个开关，给 2 个模式在外观里选择切换
 * >  1. 模式1 300px 尽可能展示
 * >  2. 模式2 collapse 模式 收起，点击展开」
 * > 「默认展开模式，只有用户觉得碍事他自己去选 collapse」
 *
 * ## 两个模式的区别（**只有初始状态不同**）
 *
 * | | `expanded`（默认） | `collapsed` |
 * |---|---|---|
 * | 初始 | 直接展开 300px | 只剩 header 一行 |
 * | 点 header | — | 原地展开成 300px |
 * | 点 ↗ | 弹 dialog 大图 | 同左 |
 *
 * ## ⚠️ 为什么默认是 `expanded`
 *
 * 煊的判断：「输出 mermaid 的情况不多，经常一个汇报也就一个」。
 * 图不多 ⇒ 没必要让用户多点一下才能看到。
 * `collapsed` 是给「图多 / 想先扫文字」的场景留的后路。
 *
 * ## ⚠️⚠️ 全局偏好只决定「初始状态」，不是「强制状态」
 *
 * 用户点开某一张折叠的图时，**不能把全局偏好改成 expanded** ——
 * 那会让他点开一张图之后，后面所有图全变展开，而他自己没改过任何设置。
 * 判据：**改偏好是改偏好，看图是看图**，两件事不能互相写。
 *
 * （改偏好后历史消息会跟着变 —— 那是因为渲染时读偏好，跟改主题同理。）
 *
 * 存储走 `~/.legion/preferences.json`，跟 `avatar-prefs` / `submit-mode` 同一个文件。
 * 判据：**用户偏好是一个东西，不该散在三个地方**。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/** 展示模式 */
export type FigureMode = "expanded" | "collapsed";

export const FIGURE_PREFS_DEFAULTS = {
  /**
   * ⚠️ 改这里等于改**所有新用户的第一印象**。
   *
   * `expanded` = 图不多时的最优解（煊 2026-11-14 拍）。
   */
  figureMode: "expanded" as FigureMode,
};

export type FigurePrefs = {
  figureMode: FigureMode;
};

export type FigurePrefsStorage = {
  load(): Promise<PreferencesFile | null>;
  save(patch: PreferencesFile): Promise<void>;
};

/**
 * 真实现：`~/.legion/preferences.json`。
 *
 * ⚠️ **回写要保持整份** —— `submitMode` / `avatarAnim` 等别的字段不能因为
 * 我们改了图解设置就被删掉。所以 save 前先读一次，合并后整份写回。
 */
export function ipcFigurePrefsStorage(): FigurePrefsStorage {
  return {
    load: () => ipc.call("readPreferences", {}),
    async save(patch) {
      let current: PreferencesFile = {};
      try {
        current = (await ipc.call("readPreferences", {})) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      /**
       * ⚠️ **必须看返回值**：Rust 侧写失败返回 `false`，**不会 reject**
       * ⇒ 光 `.catch()` 接不到。这个坑 `avatar-prefs` 已经踩过一次了
       * （代价：`preferences.json` 从来没被创建过，而所有测试全绿）。
       */
      const ok = await ipc.call("writePreferences", { prefs: { ...current, ...patch } });
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/** 内存存储（单测用） */
export function memoryFigurePrefsStorage(
  initial: PreferencesFile | null = null,
): FigurePrefsStorage {
  let v = initial;
  return {
    load: async () => v,
    save: async (p) => {
      v = { ...(v ?? {}), ...p };
    },
  };
}

/**
 * 从 `PreferencesFile` 里解出模式。
 *
 * ⚠️ `undefined` ⇒ 用默认值，**不是回退成 collapsed**。
 *    判据：「没设过」和「明确选了 collapse」是两件事 ——
 *    混成一个的话，老用户升级上来会突然发现所有图都收起来了。
 *
 * ⚠️ 非法值（用户手改 json 写了个 `"foo"`）也走默认值 —— 别让界面进入未知状态。
 */
export function parseFigurePrefs(file: PreferencesFile | null | undefined): FigurePrefs {
  const f = file ?? {};
  const raw = f.figureMode;
  const figureMode: FigureMode =
    raw === "expanded" || raw === "collapsed" ? raw : FIGURE_PREFS_DEFAULTS.figureMode;
  return { figureMode };
}

/* ══════════════════════════════════════════════════════════════
   Store（跟 avatar-prefs 同一形状）
   ══════════════════════════════════════════════════════════════ */

export function createFigurePrefsStore(storage: FigurePrefsStorage = ipcFigurePrefsStorage()) {
  /**
   * 初始值先用默认，异步从文件读回来。
   *
   * ⚠️ 不能同步读（IPC 异步）⇒ 首帧是默认值。
   *    这个瞬间无害：默认值 `expanded` 就是推荐配置，而且只差一帧。
   */
  let value = $state<FigurePrefs>({ ...FIGURE_PREFS_DEFAULTS });
  let ready = $state(false);

  /**
   * 切换模式。
   *
   * ⚠️ **内存先改（同步），落盘异步 fire-and-forget** ——
   *    用户点一下要立刻看到变化，不该被磁盘问题打断。
   *    但失败**必须记日志**（吞干净就是个永久静默 bug）。
   */
  function set(next: FigureMode): void {
    value = { ...value, figureMode: next };
    void storage.save({ figureMode: next }).catch((e) => {
      console.error("[legion] 图解展示模式没存住（本次生效，重启后会丢）：", e);
    });
  }

  async function load(): Promise<void> {
    try {
      value = parseFigurePrefs(await storage.load());
    } catch {
      /* 读失败 ⇒ 用默认，不阻塞启动 */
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
    set,
    load,
  };
}

export type FigurePrefsStore = ReturnType<typeof createFigurePrefsStore>;

/** 单例 */
let singleton: FigurePrefsStore | null = null;

export function getFigurePrefs(): FigurePrefsStore {
  if (!singleton) singleton = createFigurePrefsStore();
  return singleton;
}
