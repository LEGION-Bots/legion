/**
 * 账户 store —— 把 `model.ts` 的纯逻辑接到 `$state` + IPC 上（**薄**）。
 *
 * 按 AGENTS.md §1.4：**业务规则在 `model.ts`（纯函数，20 个单测）**，
 * 这里只做三件事：持有状态、调 IPC、把结果装进 `$state`。
 *
 * ## 数据源现状（2026-11-16 更新）
 *
 * **已经接上了** —— Rust 启动时把 `DgcAccount` 装成账户数据源（`AccountSource`）。
 *
 * | 环境 | `getAccount` 返回 |
 * |---|---|
 * | 快通道（mock） | 夹具，`?account=in|low|out` 可切三态（看界面用） |
 * | 真 Tauri + 已登录 | **真余额**（dgc `/v1/billing/balance`） |
 * | 真 Tauri + 未登录 / 没配 dgc | `signed_in: false`，余额 `null` |
 *
 * ⚠️ **用量 / 设备数仍然是 `null`** —— dgc 现在只有 balance 一个接口，不许编。
 *
 * ⚠️ **不许用 0 冒充"不知道"** —— 见 `model.ts` 的字段注释。没接上就说没接上。
 *
 * ⚠️ 缓存：Rust 侧有 15 秒缓存（`account::CACHE_TTL`）。
 *    「充值完立刻看余额」要靠它失效 —— 那是充值那条链接线时的事，前端不用管。
 */

import { ipc } from "$lib/ipc";
import { SIGNED_OUT, type AccountInfo } from "./model";

function createAccountStore() {
  let info = $state<AccountInfo>(SIGNED_OUT);
  /** 有没有成功读过一次（区分「还没读」和「读了但未登录」） */
  let loaded = $state(false);
  let loading = $state(false);
  /** 读失败的原因（界面要能显示"读不到"，而不是假装未登录） */
  let error = $state<string | null>(null);
  /**
   * 上一次**成功**读到的时间戳（`Date.now()`，#618）。
   *
   * ## 为什么必须有它
   *
   * 失败时 `info` 保留上一次的值（那是刻意的，见 `load()` 的注释）。
   * 但「保留旧值」和「让人以为那是新值」是两回事 ——
   * 界面要能说清「这个数是 5 分钟前的」，否则用户会把过期余额当实时余额。
   *
   * ⚠️ 只在**成功**时更新。失败时保留，正是因为那个旧值还需要被标注时间。
   */
  let loadedAt = $state<number | null>(null);

  return {
    get info() {
      return info;
    },
    get loaded() {
      return loaded;
    },
    get loading() {
      return loading;
    },
    get error() {
      return error;
    },
    /** 上次成功读到的时间戳（`null` = 从没成功过） */
    get loadedAt() {
      return loadedAt;
    },

    /**
     * 读一次账户信息。
     *
     * ⚠️ 失败时**保留上一次的值**（不清成 SIGNED_OUT）—— 否则网络抖一下
     * 侧栏就从「煊 12,480」变成「未登录」，像被登出了。
     */
    async load(): Promise<void> {
      if (loading) return;
      loading = true;
      error = null;
      try {
        const r = await ipc.call("getAccount", {});
        info = r.account;
        loaded = true;
        loadedAt = Date.now();
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      } finally {
        loading = false;
      }
    },

    /** 测试 / 状态墙用：直接换一份（不改 IPC） */
    _set(a: AccountInfo): void {
      info = a;
      loaded = true;
    },
  };
}

export type AccountStore = ReturnType<typeof createAccountStore>;

let singleton: AccountStore | null = null;

/** 全局单例（跟 `getThemeStore()` 同一个手法：全应用一份） */
export function getAccountStore(): AccountStore {
  singleton ??= createAccountStore();
  return singleton;
}
