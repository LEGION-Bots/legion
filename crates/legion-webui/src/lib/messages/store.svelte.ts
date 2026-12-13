/**
 * ⭐ 「你的消息」的模块级 store —— 只做三件事：调 `ipc.call("userMessages")`、
 * 把结果塞进 `$state`、记住加载/错误态。
 *
 * ## 为什么是模块级单例
 *
 * 切走再切回要回到原处（skill §4 判据）。组件卸载会丢 `$state`，但 store 不会。
 *
 * ## ⚠️ 只读模块不会丢用户状态
 *
 * 这个模块没有输入框、没有展开/收起 —— 所以「刷新不打断用户」在这里天然成立：
 * `refresh()` 只换 `items`，不动任何 UI 状态。将来若加「展开看全文」，那个
 * `openedId` 要放在组件里、且 `refresh()` 绝不碰它（见 change-wire.ts 的大段注释）。
 */
import { ipc } from "$lib/ipc";
import type { UserInboxMessage } from "./model";

type State = "idle" | "loading" | "ready" | "error";

let items = $state<UserInboxMessage[]>([]);
let state = $state<State>("idle");
let error = $state<string | null>(null);

/** 只有第一次（或上次失败）才进 loading —— 全量刷新时闪「加载中」比不闪更糟。 */
async function refresh(): Promise<void> {
  if (state !== "ready") state = "loading";
  try {
    const next = await ipc.call("userMessages", {});
    items = next;
    state = "ready";
    error = null;
  } catch (e) {
    // ⚠️ 保留上次的数据：失败时把面板变白，用户会以为「我的消息都没了」。
    state = "error";
    error = e instanceof Error ? e.message : String(e);
  }
}

function ensureLoaded(): void {
  if (state === "idle") void refresh();
}

export const messagesStore = {
  get items() {
    return items;
  },
  get state() {
    return state;
  },
  get error() {
    return error;
  },
  refresh,
  ensureLoaded,
};
