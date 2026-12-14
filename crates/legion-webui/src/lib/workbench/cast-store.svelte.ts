/**
 * ⭐ **投屏运行时** —— 按会话（agentId）存每一路 CastSession 的呈现状态。
 *
 * ## 为什么独立一份，不塞进 `runtimes.svelte.ts`
 *
 * `runtimes` 管的是 **MCP 工作台**（iframe + 握手 + View），而 browser-cast 是
 * **内建 app + 控制面 command**（cast_start/cast_close + 一个 MJPEG URL），
 * 两者没有 iframe、没有 AppBridge、没有 toolset —— 塞一起只会把两套生命周期
 * 揉成一份状态机（Phase2 spec §3.3：CastSession 是 viewer 私有按需会话）。
 *
 * ## 生命周期（spec §3.3，viewer↔session 1:1）
 *
 * | 动作 | 这层做什么 |
 * |---|---|
 * | 打开 browser-cast tab | `start(agentId)` → `castStart` → 存 castUrl |
 * | 组件 cleanup / 切 agent | `close(agentId)` → `castClose` → 清状态（**只停帧源，不动浏览器/profile**）|
 * | 切走会话 | `releaseAgent(agentId)` 只清 DOM/引用，浏览器会话不动 |
 *
 * ⭐ 退浏览器实例（煊 2026-12-14 解读 B）**不在这层**：只由用户真正关 browser-cast tab ✕ 时，
 * workbench store 的 `closeTabById` 发 `castCloseTab`（停帧源 + 退实例）完成。切 agent 只走
 * 本层 `close`，绝不误退人家的浏览器。
 *
 * ⚠️ `cast_start`/`cast_close` 在 Rust 侧才是真的建/停帧泵 + 注册/注销帧源。
 *    这层只存「呈现状态」，帧字节不进 IPC（spec §3.2 控制面/数据面分离）。
 *
 * ## ⚠️ 浏览器实例的**四条**生死路径（2026-12-14 对齐后，别记错）
 *
 * | 谁发起 | 走哪 | 浏览器实例 |
 * |---|---|---|
 * | 用户关 browser app tab ✕ | `closeTabById` → `castCloseTab` | **退** |
 * | 切 agent / 组件 cleanup | 本层 `close` → `castClose` | 不动 |
 * | **agent `close` 浏览器** | Rust `BrowserOpenNotifier::closed` → `browser:closed` → `closeBrowserCastTab` → 卸载 cleanup → `castClose` | 已经退了（agent 那边退的）|
 * | 用户关 browser app 后重开 | `castStart` → `ensure` | 活着就 adopt、死的新建 |
 *
 * 前两条互不干扰（解读 B）；第三条是它的**镜像** —— 浏览器先没了，界面才跟着收。
 *
 * ## ⚠️ 必须是模块级单例（同 runtimes）
 *
 * 右栏收起/展开会让组件重挂。若实例在组件里，`close` 时找不到 session ⇒
 * viewer 关了但帧泵还在跑（B 接缝：permit 不归还）。所以 `getCastStore()` 全局单例。
 */

import { ipc as globalIpc, type IpcAdapter } from "$lib/ipc";

export type CastStatus =
  | "idle"
  | "starting"
  | "ready"
  | "error"
  | "no-browser";

export type CastState = {
  status: CastStatus;
  /** MJPEG 端点 URL（带 token），只有 `ready` 时非空 */
  castUrl: string;
  /** 出错 / 空态给 agent 看的信息 */
  message?: string;
};

const EMPTY: CastState = { status: "idle", castUrl: "" };

/**
 * @param transport IPC 出口 —— **由调用方注入**（生产传全局 ipc，测试传假适配器）。
 *   不在内部 import 全局单例是为了让生命周期判据能控制 castStart/castClose 的返回。
 */
export function createCastStore(transport: IpcAdapter) {
  /** 按 agentId 一份（一个 agent = 一个会话，同一时刻一条投屏流） */
  let byAgent = $state<Record<string, CastState>>({});

  const get = (agentId: string): CastState => byAgent[agentId] ?? EMPTY;

  /**
   * ⭐ per-agent 串行化尾链（关 app 原地重开定格 bug 修复，2026-12-13）。
   *
   * # 为什么要串行化
   * CastApp 的 effect/cleanup 把 `start`/`close` 都当 `void` 发出、不等回执。
   * 原地关开同一 agent 时两条 IPC 并发；服务端 cast_start / cast_close 都按
   * 同一 key `shutdown`，若 start 先建好、后到的 close 再 shutdown ⇒ 新会话被摘、
   * 帧泵停 ⇒ 前端已是 ready 但流断 ⇒ 定格最后一帧。切 agent 是不同 key，不串。
   *
   * # 机制
   * 每个 agentId 一条 promise 尾链：后一笔操作等前一笔**回执完成**才发 IPC。
   * 原地关开时 cleanup 的 close 先入链、effect 的 start 后入链 ⇒ 服务端顺序
   * castClose→castStart，start 最后建会话，不会被摘。
   * ⚠️ 依赖 Svelte 组件生命周期语义：卸载 cleanup 先于重挂 effect 入链（同一位置
   * 先销毁旧实例再挂新实例）。真机原地关开复验是这条前提的最终判据。
   * ⚠️ 链按 agentId 分开：切 agent 不同 key 天然不互阻，不引入全局锁。
   */
  const tails = new Map<string, Promise<unknown>>();
  function enqueue<T>(agentId: string, op: () => Promise<T>): Promise<T> {
    const prev = tails.get(agentId) ?? Promise.resolve();
    const next = prev.catch(() => undefined).then(op);
    tails.set(agentId, next);
    // 完成后若自己仍是队尾就摘掉，避免 tails 随会话无限增长。
    // 吞掉这条清理 promise 的 rejection 只为防 unhandled —— 主操作的错误由
    // `return next` 原样交给调用方，这里没吞任何业务错误。
    void next
      .finally(() => {
        if (tails.get(agentId) === next) tails.delete(agentId);
      })
      .catch(() => undefined);
    return next;
  }

  /** 起一路投屏：真正建会话在 Rust，这层只问 URL 并存下来（进 per-agent 串行链） */
  async function start(agentId: string): Promise<CastState> {
    return enqueue(agentId, () => doStart(agentId));
  }

  async function doStart(agentId: string): Promise<CastState> {
    byAgent = {
      ...byAgent,
      [agentId]: { status: "starting", castUrl: "" },
    };
    try {
      const url = await transport.call("castStart", { agent: agentId });
      // 快通道 / 没开浏览器 ⇒ 空串 ⇒ 诚实空态，不渲染坏 <img>
      if (!url) {
        // 文案不在 store 里写死（i18n 是视图层的事）：只给稳定 status，
        // CastApp 按 status 用 t().dock.castNoBrowser 渲染。
        const state: CastState = { status: "no-browser", castUrl: "" };
        byAgent = { ...byAgent, [agentId]: state };
        return state;
      }
      const state: CastState = { status: "ready", castUrl: url };
      byAgent = { ...byAgent, [agentId]: state };
      return state;
    } catch (e) {
      const state: CastState = {
        status: "error",
        castUrl: "",
        message: e instanceof Error ? e.message : String(e),
      };
      byAgent = { ...byAgent, [agentId]: state };
      return state;
    }
  }

  /** 停一路投屏：停帧泵 + 清状态，不动浏览器/profile（进 per-agent 串行链）。切 agent 的 cleanup 走它；用户真正关 tab ✕ 的退实例由 workbench store 另发 castCloseTab。 */
  async function close(agentId: string): Promise<void> {
    return enqueue(agentId, () => doClose(agentId));
  }

  async function doClose(agentId: string): Promise<void> {
    if (!(agentId in byAgent)) return; // 没起过，不必发 IPC
    try {
      await transport.call("castClose", { agent: agentId });
    } finally {
      const rest = { ...byAgent };
      delete rest[agentId];
      byAgent = rest;
    }
  }

  /** 切走会话时释放引用（浏览器会话不动）；state 保留，切回来能重挂。 */
  function releaseAgent(agentId: string): void {
    // 投屏没有 DOM 引用要放 —— 帧泵在服务端，前端只留一个 URL 字符串。
    // 这里刻意留空实现：切聊天不破坏宿主会话（spec §0 硬语义 2）。
    void agentId;
  }

  /**
   * 视口对齐时 Rust 会**重建**这一路投屏（`setWindowBounds` 会把旧 screencast 冻死），
   * 重建完拿到新 URL —— 换掉它，`<img>` 才能接上新流。
   *
   * ⚠️ 新 URL 必须跟旧的不同串：`<img src>` 前后同字符串时浏览器认为资源没变、
   * 不会重发请求，画面就停在旧流上（新会话在推，没人接）。代数由 Rust 拼进 URL。
   *
   * ⚠️ 只对**正在放的那一路**生效：空态/错误态下重建成功也不该凭空翻成 ready ——
   * status 只有 `start` 能改（三态不揉）。
   */
  function retarget(agentId: string, castUrl: string): void {
    const cur = byAgent[agentId];
    if (!cur || cur.status !== "ready") return;
    byAgent = { ...byAgent, [agentId]: { ...cur, castUrl } };
  }

  return { get, start, close, releaseAgent, retarget };
}

export type CastStore = ReturnType<typeof createCastStore>;

let _store: CastStore | null = null;

/** 全局那一个投屏运行时（见文件头"必须模块级单例"）。 */
export function getCastStore(): CastStore {
  _store ??= createCastStore(globalIpc);
  return _store;
}
