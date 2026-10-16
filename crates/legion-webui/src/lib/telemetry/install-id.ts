/**
 * **install id** —— 后台算 DAU / 留存 / 漏斗分组的锚点。
 *
 * ## 为什么需要它（见 telemetry.md §4.1）
 *
 * aptabase 的 `sessionId` 是「epoch秒 + 8位随机」⇒ **跨天不稳定**，算不了留存。
 * 所以**我们自己生成一个稳定的 id，塞进每个事件的 `props.install_id`**。
 *
 * ## ⚠️ 它**不是**设备指纹
 *
 * | | 设备指纹 | install id（本文件） |
 * |---|---|---|
 * | 来源 | 读硬件 / 系统特征 | ⭐ **纯随机数** |
 * | 可清除 | 难 | ✅ 清本地数据即换新 |
 * | 跨软件 | 能 | ❌ 只在本应用内 |
 *
 * ⇒ 性质是 **pseudonymous id**（假名标识），不是 fingerprint。
 * ⚠️ 但它**属于采集范围** ⇒ 必须写进用户隐私条款（煊拍）。
 */

/** 极简存储接口（注入 ⇒ 可测；真实现是 localStorage） */
export type IdStorage = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

/** 存储键 —— 带 `legion.` 前缀（平台域，不是某个 agent 的房间） */
export const INSTALL_ID_KEY = "legion.install_id";

/** 首次标记的键前缀（`first_run` 这类"只报一次"的事件用） */
export const ONCE_KEY_PREFIX = "legion.telemetry.once.";

/**
 * 生成一个随机 id（**不读任何硬件信息** —— 这条是合规底线）。
 *
 * 优先 `crypto.getRandomValues`（真随机源），退了才用 `Math.random`。
 */
export function newInstallId(): string {
  const bytes = new Uint8Array(16);
  const c = typeof globalThis !== "undefined" ? globalThis.crypto : undefined;
  if (c?.getRandomValues) c.getRandomValues(bytes);
  else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  return [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * 取 install id（**没有就生成并落盘**）。
 *
 * ⚠️ 落盘是必须的：不落盘的话每次启动都换新 id ⇒ 留存永远算不出来。
 */
export function getInstallId(storage: IdStorage): string {
  const existing = storage.get(INSTALL_ID_KEY);
  if (existing) return existing;
  const id = newInstallId();
  storage.set(INSTALL_ID_KEY, id);
  return id;
}

/** localStorage 包装（真实现；浏览器 / Tauri 里都可用） */
export function localStorageAdapter(): IdStorage {
  return {
    get: (k) => {
      try {
        return globalThis.localStorage?.getItem(k) ?? null;
      } catch {
        return null; // 隐私模式 / 被禁 —— 降级成"每次都新 id"，别炸
      }
    },
    set: (k, v) => {
      try {
        globalThis.localStorage?.setItem(k, v);
      } catch {
        /* 同上：存储不可用不该拖垮业务 */
      }
    },
  };
}
