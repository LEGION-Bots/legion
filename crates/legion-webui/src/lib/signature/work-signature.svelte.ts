/**
 * ⭐ **工作签名**（2026-12-26，煊定）—— 前端薄层。
 *
 * 用户自己写的一句话（「生病难受中」「我去吃饭了」）。它跟**在场状态**是两根轴：
 *
 * | | 在场状态（`lib/presence/`） | 工作签名（本文件） |
 * |---|---|---|
 * | 从哪来 | 推断（idle / 窗口可见性）+ 手动开关 | 用户**自己写的一句话** |
 * | 回答 | 「人还在电脑前吗」 | 「这个人现在是什么状态」 |
 * | 落盘 | `manual_away`（内存） | `preferences.json` 的 `workSignature` |
 * | 给 agent | `user_presence`（只在 away） | `user_signature`（非空就注入） |
 *
 * ⇒ 设签名不改在场状态，切在场/离开也不清签名。**别把两边合进一个 store。**
 *
 * ## 判据在 Rust，这里只做显示
 *
 * 归一（去空白 / 压行 / 截断 30 字 / 备选去重限 16 条）全在
 * `legion_core::preferences`（`normalize_work_signature` /
 * `normalize_work_signature_presets`）。这里**不**自己再算一份 ——
 * 唯一的例外是输入框的 `maxlength`（提前拦一道，不算第二份判据）。
 * 写完以后以 Rust 返回的值为准。
 *
 * ## ⚠️ 写入只走两条 IPC
 *
 * `setWorkSignature` / `setWorkSignaturePresets`。**不许**自己拼一份
 * `Preferences` 再 `writePreferences`（同 `setUserIdleThreshold` 的判据）。
 */

import { ipc } from "$lib/ipc";

/**
 * 内置的六条默认备选（照企业微信「工作签名」那一列抄的，2026-12-26）。
 *
 * ⚠️ 只在 `workSignaturePresets` **缺键**（用户从没编辑过）时用它。
 * 用户编辑过以后自己的列表就完整落盘了 —— 以后改这份默认不会覆盖他的。
 *
 * ⚠️ i18n：这是**数据**不是 UI 文案 —— 用户选中的那一句会原样落盘进 preferences.json
 * （还会被当成 user_signature 报给 agent），跟输入框里用户自己打的字同类。
 * 不随界面语言翻 —— 翻了的话同一句话中文库里存成 A、英文库里存成 B。
 */
export const DEFAULT_SIGNATURE_PRESETS: ReadonlyArray<{ emoji: string; text: string }> = [
  { emoji: "👨‍💻", text: "疯狂打码中" }, // i18n-exempt: 内置备选数据（会落盘），不是 UI 文案
  { emoji: "🗓", text: "会议轰炸中" }, // i18n-exempt: 同上
  { emoji: "📊", text: "掉入PPT中" }, // i18n-exempt: 同上
  { emoji: "💊", text: "生病难受中" }, // i18n-exempt: 同上
  { emoji: "🌴", text: "休假充电中" }, // i18n-exempt: 同上
  { emoji: "✈️", text: "出差奔波中" }, // i18n-exempt: 同上
];

/** 自定义签名（不在内置那六条里）的 emoji —— 让列表那一列对齐。 */
export const CUSTOM_SIGNATURE_EMOJI = "✍️";

/** 单条签名最长字数 —— ⚠️ 跟 Rust `WORK_SIGNATURE_MAX_CHARS` 同值。 */
export const MAX_SIGNATURE_CHARS = 30;

/** 备选列表最多几条 —— ⚠️ 跟 Rust `WORK_SIGNATURE_PRESETS_MAX` 同值。 */
export const MAX_SIGNATURE_PRESETS = 16;

/** 给一条备选文本配 emoji：内置那六条有，自定义的用 `✍️`。 */
export function emojiForSignature(text: string): string {
  return DEFAULT_SIGNATURE_PRESETS.find((p) => p.text === text)?.emoji ?? CUSTOM_SIGNATURE_EMOJI;
}

/** 内置默认备选 → 纯文本数组（存的是文本，emoji 只是显示层）。 */
export function defaultPresetTexts(): string[] {
  return DEFAULT_SIGNATURE_PRESETS.map((p) => p.text);
}

/**
 * 往备选列表里加一条。空 / 重复 / 已满 ⇒ 原样返回（**不报错、不弹提示**）。
 *
 * 归一：首尾空白去掉、连续空白压成一个空格（跟 Rust 同一条口径）。
 */
export function addPresetToList(list: string[], raw: string): string[] {
  const v = raw.trim().split(/\s+/).join(" ");
  if (!v || list.includes(v) || list.length >= MAX_SIGNATURE_PRESETS) return list;
  return [...list, v];
}

export function createWorkSignatureStore() {
  /** 当前签名。`""` = 没设。 */
  let value = $state("");

  /** 备选列表（用户编辑过就用他的；没编辑过 = 内置六条）。 */
  let presets = $state<string[]>(defaultPresetTexts());

  /** 拉过至少一次没。 */
  let loaded = $state(false);

  /** 拉一次偏好（`readPreferences` 拿整份里那两个键）。失败不清空已显示的值。 */
  async function load(): Promise<void> {
    try {
      const prefs = await ipc.call("readPreferences", {});
      if (!prefs) return;
      value = prefs.workSignature ?? "";
      presets = prefs.workSignaturePresets ?? defaultPresetTexts();
      loaded = true;
    } catch {
      // 读不到 ⇒ 停在默认（没签名、内置六条）。界面不报错。
    }
  }

  /**
   * 写当前签名。**以 Rust 归一后的返回值为准**（空串 → `null` ⇒ 归 `""`）。
   * ⚠️ 失败会 throw —— 调用方（弹窗）要把错误说出来、别关。
   */
  async function setSignature(text: string): Promise<void> {
    const v = await ipc.call("setWorkSignature", { signature: text });
    value = v ?? "";
  }

  /**
   * 写备选列表（整份）。返回归一后的实际值（去空 / 去重 / 限条数）。
   * ⚠️ 失败会 throw —— 同 `setSignature`。
   */
  async function setPresets(list: string[]): Promise<void> {
    const v = await ipc.call("setWorkSignaturePresets", { presets: list });
    presets = [...v];
  }

  return {
    /** 当前签名（`""` = 没设）。 */
    get value() {
      return value;
    },
    /** 备选列表。 */
    get presets() {
      return presets;
    },
    get loaded() {
      return loaded;
    },
    load,
    setSignature,
    setPresets,
  };
}

export type WorkSignatureStore = ReturnType<typeof createWorkSignatureStore>;

/**
 * 单例 —— 全 app 一份（跟 `getUserPresenceStore` 同一个理由）：
 * `App.svelte` 的菜单和弹窗读的必须是同一份，否则弹窗改完菜单还显示旧值。
 */
let singleton: WorkSignatureStore | null = null;

export function getWorkSignatureStore(): WorkSignatureStore {
  if (!singleton) singleton = createWorkSignatureStore();
  return singleton;
}
