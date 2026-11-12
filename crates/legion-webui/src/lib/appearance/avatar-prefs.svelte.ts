/**
 * **头像相关的显示偏好**（2026-11-12，煊定）。
 *
 * > 这个很简单 我们去外观里开 setting
 * > 1. 头像 —— 动画 开关 / 实现跟随鼠标 开关
 * > 2. 聊天头像水印 —— 聊天头像水印背景 开关 / 聊天头像水印动画 开关 / 跟随鼠标视线 开关
 * > 做这几个 settings 然后记忆持久，让用户自己决定吧。
 *
 * 存储走 `~/.legion/preferences.json`（跟 `submit-mode` / `hotkeys` 同一个文件），
 * 不另开一套 —— 判据：**用户偏好是一个东西，不该散在三个地方**。
 *
 * ## ⭐ 为什么做成「用户可配置」而不是我拍一个值
 *
 * 我在水印上先把 `followPointer` 关掉了，理由是「520px 跟着鼠标转太抢戏」。
 * 那个判断本身未必错，但**它是个口味问题，不该由我替用户定** ——
 * 有人就喜欢那个「它在看着你」的存在感。
 *
 * ⇒ 拿出来做成开关，默认给一个我觉得合理的值，剩下的交给用户。
 *
 * ## 默认值（煊 2026-11-12 定）
 *
 * | 项 | 默认 | 为什么 |
 * |---|---|---|
 * | 头像 · 动画 | **开** | idle 的呼吸是这个库的灵魂，关了就是一张死图 |
 * | 头像 · 跟随 | **开** | 「它在看着我」的在线感，而且成本几乎为零（见 AgentAvatar） |
 * | 水印 · 背景 | **开** | 煊看过效果说「很有感觉」 |
 * | 水印 · 动画 | **开** | 轻微呼吸让水印不像一张贴图 |
 * | 水印 · 跟随 | **关** | 520px 跟着鼠标转会带跑整个区域的视线 —— 这是**唯一**一个我主动关的 |
 *
 * ## 为什么 `undefined` 不等于 `false`
 *
 * 文件里没有这个键 = **用户从没设过** ⇒ 用默认值。
 * 不能把「没设过」当成「关着」—— 那样老用户升级上来会突然发现动画没了。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/** 五个开关的全貌 */
export type AvatarPrefs = {
  /** 所有 bot 头像播不播动画（关掉 = 一张静态图） */
  avatarAnim: boolean;
  /** 所有 bot 头像的眼睛跟不跟鼠标 */
  avatarFollow: boolean;
  /** 聊天区背景水印显不显示 */
  watermarkOn: boolean;
  /** 背景水印播不播动画 */
  watermarkAnim: boolean;
  /** 背景水印的眼睛跟不跟鼠标 */
  watermarkFollow: boolean;
};

/**
 * ⭐ 默认值（煊 2026-11-12 拍）。
 *
 * ⚠️ 改这里等于改**所有新用户的第一印象** —— 不是随手调的数字。
 */
export const AVATAR_PREFS_DEFAULTS: AvatarPrefs = {
  avatarAnim: true,
  avatarFollow: true,
  watermarkOn: true,
  watermarkAnim: true,
  watermarkFollow: false,
};

/**
 * 存储能力。异步（真实现走 IPC 读文件）。
 *
 * 单测注入内存版，不用碰真文件。
 */
export type AvatarPrefsStorage = {
  /** 读整份偏好（`null` = 文件还不存在） */
  load(): Promise<PreferencesFile | null>;
  /** 写整份偏好（fire-and-forget，失败只记日志） */
  save(prefs: PreferencesFile): Promise<void>;
};

/**
 * 真实现：`~/.legion/preferences.json`。
 *
 * ⚠️ **回写要保持整份** —— `submitMode` / `hotkeys` 等别的字段不能因为
 *    我们改了头像设置就被删掉。所以 save 前先读一次，合并后整份写回。
 *    （这跟 `ipcPreferencesStorage` 是同一条判据，那边踩过。）
 */
export function ipcAvatarPrefsStorage(): AvatarPrefsStorage {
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
       * ⚠️ **必须看返回值**（跟 `ipcPreferencesStorage` 同一个坑）：
       * Rust 侧写失败返回 `false`，**不会 reject** ⇒ 光 `.catch()` 接不到。
       * 实测代价：`preferences.json` 从来没被创建过，而所有测试全绿。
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
export function memoryAvatarPrefsStorage(initial: PreferencesFile | null = null): AvatarPrefsStorage {
  let v = initial;
  return {
    load: async () => v,
    save: async (p) => {
      v = { ...(v ?? {}), ...p };
    },
  };
}

/**
 * 从 `PreferencesFile` 里解出五个开关。
 *
 * ⚠️ `undefined` ⇒ 用默认值，**不是 `false`**。
 *    判据：「没设过」和「明确关掉」是两件事。
 *    如果混成一个，老用户升级上来会发现「动画莫名其妙没了」。
 */
export function parseAvatarPrefs(file: PreferencesFile | null | undefined): AvatarPrefs {
  const f = file ?? {};
  const pick = (k: keyof AvatarPrefs): boolean =>
    typeof f[k] === "boolean" ? (f[k] as boolean) : AVATAR_PREFS_DEFAULTS[k];

  return {
    avatarAnim: pick("avatarAnim"),
    avatarFollow: pick("avatarFollow"),
    watermarkOn: pick("watermarkOn"),
    watermarkAnim: pick("watermarkAnim"),
    watermarkFollow: pick("watermarkFollow"),
  };
}

export function createAvatarPrefsStore(storage: AvatarPrefsStorage = ipcAvatarPrefsStorage()) {
  /**
   * 初始值先用默认，异步从文件读回来。
   *
   * ⚠️ 不能同步读（IPC 是异步的）⇒ 首帧是默认值。
   *    这个瞬间无害：默认值就是「推荐配置」，而且只差一帧。
   */
  let value = $state<AvatarPrefs>({ ...AVATAR_PREFS_DEFAULTS });
  /** 是否已经从存储载入过（设置界面据此避免在载入前显示错的值） */
  let ready = $state(false);

  /**
   * 改一个开关。
   *
   * ⚠️ **内存先改（同步），落盘异步 fire-and-forget** ——
   *    用户点一下就要立刻看到变化，不该被磁盘问题打断。
   *    但失败**必须记日志**（不能吞干净，否则「存不住」是永久的静默 bug）。
   */
  function set<K extends keyof AvatarPrefs>(key: K, next: AvatarPrefs[K]): void {
    value = { ...value, [key]: next };
    void storage.save({ [key]: next } as Partial<PreferencesFile>).catch((e) => {
      console.error(`[legion] 头像设置「${key}」没存住（本次生效，重启后会丢）：`, e);
    });
  }

  /** 启动时载入 */
  async function load(): Promise<void> {
    try {
      value = parseAvatarPrefs(await storage.load());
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

export type AvatarPrefsStore = ReturnType<typeof createAvatarPrefsStore>;

/** 单例 */
let singleton: AvatarPrefsStore | null = null;

export function getAvatarPrefs(): AvatarPrefsStore {
  if (!singleton) singleton = createAvatarPrefsStore();
  return singleton;
}
