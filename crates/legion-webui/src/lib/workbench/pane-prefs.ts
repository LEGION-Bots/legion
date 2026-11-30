/**
 * **右栏（工作台）开合的偏好**（#1291）—— 落 `~/.legion/preferences.json`，
 * 键名 `workbenchOpen`，**全局一份，不带 agentId**。
 *
 * ## 为什么是全局一份（跟 `webSearch` / `dataPro` 刻意不同构）
 *
 * 那两个是 per-agent 的，因为「A 打开开关不该改 B 的工具集」。
 * 右栏开合不是能力开关、不花钱、也不按会话路由 —— 它描述的是
 * **这个人喜欢屏幕怎么摆**。同一个人切到别的伙伴，屏幕还是那块屏幕。
 *
 * ⚠️ 所以这里**不要**照抄 `agent-flag.svelte.ts` 的分桶形状。
 *
 * ## 为什么不落 `localStorage`
 *
 * 判据见 `i18n/locale-prefs.svelte.ts` 文件头：用户偏好散在两个地方就是两套真相。
 * 右栏**宽度**确实还在 localStorage（`DockPane` 的 `RIGHT_WIDTH_KEY`），
 * 但那是「尺寸」不是「偏好」，这条区分不在本单的射程里。
 *
 * ## 三态？
 *
 * 不需要。`undefined`（从没手动开合过）和明确的 `false` 行为**相同** ——
 * 都是收起。所以一个可选 bool 就够，别发明第三种值。
 * （对比 `figureMode`：那里 `undefined` 必须跟 `"collapsed"` 分开，
 *  因为默认是 `"expanded"`。）
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/** 没设过偏好时右栏的状态 —— **收起**（#1291 煊 2026-11-30 要的） */
export const WORKBENCH_OPEN_DEFAULT = false;

/**
 * 底层两条 IPC 的窄接口 —— 只为可测（同 `figure-prefs` 那个形状）。
 */
export type PanePrefStorage = {
  load(): Promise<PreferencesFile | null>;
  save(patch: PreferencesFile): Promise<void>;
};

/**
 * 真实现：`~/.legion/preferences.json`。
 *
 * ## ⚠️ 回写必须保持整份
 *
 * `writePreferences` 是**整份覆盖**（契约里写明了）。所以 save 前先读一次、
 * 合并后整份写回 —— 否则 `submitMode` / `language` / 头像那五个开关会被我们
 * 改右栏这一次**整块抹掉**。同一次实测踩过的坑：`avatar-prefs` 当初就是这么
 * 把 `preferences.json` 从来没有创建过，而所有测试全绿。
 */
export function ipcPanePrefStorage(): PanePrefStorage {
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
       * ⇒ 光 `.catch()` 接不到（`avatar-prefs` 踩过，代价是文件从来没被创建过）。
       */
      const ok = await ipc.call("writePreferences", { prefs: { ...current, ...patch } });
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/**
 * 内存实现（单测用）。
 *
 * ⭐ `saves` 是**记账本**：判据「只有用户手动 toggle 才写盘」靠它验 ——
 * 断言 `saves.length` 而不是断言「值对不对」。值对不对验不出
 * 「自动展开也顺手写了一次盘」这种错。
 */
export type MemoryPanePrefStorage = PanePrefStorage & {
  /** 每次 `save()` 的入参，按调用顺序 */
  readonly saves: PreferencesFile[];
  /** 当前盘上的内容（合并后的整份） */
  readonly file: PreferencesFile | null;
};

export function memoryPanePrefStorage(initial: PreferencesFile | null = null): MemoryPanePrefStorage {
  let v = initial;
  const saves: PreferencesFile[] = [];
  return {
    load: async () => v,
    save: async (p) => {
      saves.push({ ...p });
      v = { ...(v ?? {}), ...p };
    },
    get saves() {
      return saves;
    },
    get file() {
      return v;
    },
  };
}

/**
 * 从 `PreferencesFile` 里解出「右栏要不要开着」。
 *
 * ⚠️ `undefined` / 非布尔 ⇒ **默认收起**，别让界面进入未知状态
 *    （用户手改了 json、旧版本写坏了、某个字段类型串了）。
 */
export function parseWorkbenchOpen(file: PreferencesFile | null | undefined): boolean {
  const raw = (file ?? {}).workbenchOpen;
  return typeof raw === "boolean" ? raw : WORKBENCH_OPEN_DEFAULT;
}
