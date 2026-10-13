/**
 * 工作台会话管理 —— 一个工作台 tab = 一个会话。
 *
 * ## 为什么不写在组件里（AGENTS.md §2.3 + 踩过的坑）
 * 上一版把连接/握手/喂数据全塞进组件的 `$effect`，并且 effect 里对 `logs`
 * **又读又写** → 无限循环 → 连接泄漏 → 页面卡死。详见 `host.ts` 顶部注释。
 *
 * 现在：**状态住这里，组件只调 `sync()` / 读 `get()`**。
 * `sync()` 内部会写 $state，但**调用它的那个 effect 不读这些 $state** → 不会形成环。
 */

import type { UiTool } from "./host";
import {
  attachView,
  connectServer,
  createBridge,
  feedTool,
  type ServerConnection,
} from "./host";

export type SessionStatus = "idle" | "connecting" | "ready" | "error";

export type SessionState = {
  status: SessionStatus;
  /** 出错时的信息 */
  message?: string;
  /** 宿主的执行日志（预研期用来"看见链路"） */
  logs: string[];
  /** 这个 server 上带 UI 的工具（= 可做工作台的那些） */
  uiTools: UiTool[];
};

/** 要挂载一个工作台所需的最小信息 */
export type WorkbenchTarget = {
  id: string;
  serverUrl: string;
  tool: string;
  /** View 的 HTML 来源。MVP 先给现成 URL；正路是 `readUiResource()` 拿 HTML 再喂 */
  viewUrl: string;
};

const EMPTY: SessionState = { status: "idle", logs: [], uiTools: [] };

export function createWorkbenchSessions() {
  let byTab = $state<Record<string, SessionState>>({});

  /** 已启动的会话（不进 $state：它是"事实"，不是"要渲染的东西"） */
  const live = new Map<string, { el: HTMLIFrameElement; dispose: () => void }>();

  /** serverUrl → 连接（**一个 server 只连一次**，多 tab 共用） */
  const conns = new Map<string, Promise<ServerConnection>>();

  const get = (tabId: string): SessionState => byTab[tabId] ?? EMPTY;

  function patch(tabId: string, p: Partial<SessionState>) {
    byTab = { ...byTab, [tabId]: { ...get(tabId), ...p } };
  }

  function pushLog(tabId: string, msg: string) {
    const cur = get(tabId);
    byTab = {
      ...byTab,
      [tabId]: { ...cur, logs: [...cur.logs.slice(-24), msg] },
    };
  }

  /**
   * 拿（或建）到某个 server 的连接；失败不缓存，可重试。
   *
   * ⭐ 一个 server **只连一次**（多 tab 共用同一条连接）——
   * 这是当年的教训：连接从不复用会泄漏，最终把浏览器拖死。
   */
  function getConnection(url: string, log?: (m: string) => void) {
    let p = conns.get(url);
    if (!p) {
      p = connectServer(url, log).catch((e) => {
        conns.delete(url);
        throw e;
      });
      conns.set(url, p);
    }
    return p;
  }

  /**
   * 组件侧唯一入口：把「当前工作台 + iframe 元素」同步给会话。
   *
   * - 没变 → 什么都不做
   * - 新的 → 起一个会话（连 server → 挂 bridge → 加载 View → 喂数据）
   *
   * ⚠️ 调用方（组件的 $effect）**不要读本模块的 $state**，否则又成环。
   */
  function sync(
    target: WorkbenchTarget | null,
    el: HTMLIFrameElement | undefined,
  ) {
    if (!target || !el) return;
    if (live.get(target.id)?.el === el) return; // 这个 iframe 已挂过

    live.get(target.id)?.dispose();
    const log = (m: string) => pushLog(target.id, m);
    patch(target.id, { status: "connecting", message: undefined, logs: [] });

    let cancelled = false;
    live.set(target.id, { el, dispose: () => (cancelled = true) });

    void (async () => {
      try {
        const conn = await getConnection(target.serverUrl, log);
        if (cancelled) return;
        patch(target.id, { uiTools: conn.uiTools });

        const bridge = createBridge(conn.client, log);
        await attachView(bridge, el, target.viewUrl, log);
        if (cancelled) return;

        await feedTool(conn, bridge, target.tool, {}, log);
        if (cancelled) return;

        patch(target.id, { status: "ready" });
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        log(`✗ ${message}`);
        if (!cancelled) patch(target.id, { status: "error", message });
      }
    })();
  }

  /** 关掉一个会话（tab 关掉时调） */
  function close(tabId: string) {
    live.get(tabId)?.dispose();
    live.delete(tabId);
    const rest = { ...byTab };
    delete rest[tabId];
    byTab = rest;
  }

  /** 已建立的 server 连接数（调试用） */
  const connectionCount = () => conns.size;

  return { get, sync, close, connectionCount };
}

export type WorkbenchSessions = ReturnType<typeof createWorkbenchSessions>;
