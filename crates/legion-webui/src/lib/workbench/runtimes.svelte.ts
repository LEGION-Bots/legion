/**
 * 工作台**运行时**管理 —— 连接 / 握手 / 喂数据 / 快照 / 日志。
 *
 * ⚠️ **这里不叫 "sessions"**（2026-10-14 改名）：项目里"session"已经被判定为**不存在**的概念
 * （见 lib/managers/types.ts：一个 agent = 永远同一个会话）。
 * 这里管的是「**工作台**跑起来的运行态」，跟"会话"无关 —— 别让同一个词有两个意思。
 *
 * ## 为什么不写在组件里（AGENTS.md §2.3 + 踩过的坑）
 * 上一版把连接/握手/喂数据全塞进组件的 `$effect`，并且 effect 里对 `logs`
 * **又读又写** → 无限循环 → 连接泄漏 → 页面卡死。详见 `host.ts` 顶部注释。
 *
 * 现在：**状态住这里，组件只调 `sync()` / 读 `get()`**。
 * `sync()` 内部会写 $state，但**调用它的那个 effect 不读这些 $state** → 不会形成环。
 *
 * ## ⚠️ 必须是**模块级单例**（踩过）
 * 组件里的 `const sessions = createWorkbenchRuntimes()` 是 per-instance 的：
 * 收起 / 展开右栏会让组件**重挂** → 新实例 → `conns` 缓存清空 →
 * **对同一个 server 又开一条连接**（"一个 server 只连一次"的保证被绕过，连接泄漏）。
 * 所以实例住在模块级，用 `getWorkbenchRuntimes()` 取。
 */

import {
  attachView,
  readUiResource,
  connectServer,
  createBridge,
  feedTool,
  type HostEmit,
  type HostEvent,
  type ServerConnection,
  type UiTool,
} from "./host";
import { t } from "$lib/i18n/index.svelte";

export type SessionStatus = "idle" | "connecting" | "ready" | "error";

export type SessionState = {
  status: SessionStatus;
  /** 出错时的信息 */
  message?: string;
  /** 宿主的执行日志（预研期用来"看见链路"） */
  logs: string[];
  /** 这个 server 上带 UI 的工具（= 可做工作台的那些） */
  uiTools: UiTool[];
  /**
   * ② `ui/update-model-context` 的当前快照 —— **只有一条**（标准说"覆盖"）。
   * 不进对话；将来真喂给模型时取它。
   */
  context: string | null;
  /** 上报过多少次（用来证明"覆盖"：计数在涨、快照只有一条） */
  contextSeq: number;
};

/** 要挂载一个工作台所需的最小信息 */
export type WorkbenchTarget = {
  id: string;
  serverUrl: string;
  /** 入口工具名 —— View 的 `ui://` 资源地址**从它推导**（`tools/list` 里带出来的） */
  tool: string;
};

/**
 * 领域事件的订阅者 —— 宿主/会话不认识 chat / toast，
 * 只把事件交给这一层外面（现在是"一个回调"，将来是总线）。
 */
export type HostEventHandler = (tabId: string, e: HostEvent) => void;

const EMPTY: SessionState = {
  status: "idle",
  logs: [],
  uiTools: [],
  context: null,
  contextSeq: 0,
};

export function createWorkbenchRuntimes() {
  let byTab = $state<Record<string, SessionState>>({});

  /** 已启动的会话（不进 $state：它是"事实"，不是"要渲染的东西"） */
  const live = new Map<string, { el: HTMLIFrameElement; dispose: () => void }>();

  /** serverUrl → 连接（**一个 server 只连一次**，多工作台共用） */
  const conns = new Map<string, Promise<ServerConnection>>();

  /**
   * 领域事件的去处。默认啥也不做；由 App 在启动时接管。
   * ⚠️ 这只是**宿主这一跳**的出口。App 会把它转成总线事件（`lib/events/`），
   * 真正的订阅/退订/日志在那边 —— 见 docs/design.md D13。
   */
  let onHostEvent: HostEventHandler = () => {};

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
   * 给某个工作台造一个"出口"：日志留在本模块（调试面板看），
   * 领域事件转给外面。
   *
   * ⚠️ 这就是"统一 hook 点"的雏形 —— 所有来自 View 的东西都从这里过。
   */
  const emitFor =
    (tabId: string): HostEmit =>
    (e) => {
      if (e.type === "log") pushLog(tabId, e.text);
      else if (e.type === "context") {
        // ② 覆盖：只留最后一条（标准原文 "overwrites the previous"）
        patch(tabId, { context: e.text, contextSeq: e.seq });
        onHostEvent(tabId, e);
      } else onHostEvent(tabId, e);
    };

  /**
   * 拿（或建）到某个 server 的连接；失败不缓存，可重试。
   *
   * ⭐ 一个 server **只连一次**（多工作台共用同一条连接）——
   * 这是当年的教训：连接从不复用会泄漏，最终把浏览器拖死。
   */
  function getConnection(url: string, emit: HostEmit) {
    let p = conns.get(url);
    if (!p) {
      p = connectServer(url, emit).catch((e) => {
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
    const emit = emitFor(target.id);
    patch(target.id, { status: "connecting", message: undefined, logs: [] });

    let cancelled = false;
    live.set(target.id, { el, dispose: () => (cancelled = true) });

    void (async () => {
      try {
        const conn = await getConnection(target.serverUrl, emit);
        if (cancelled) return;
        patch(target.id, { uiTools: conn.uiTools });

        // ⭐ 从**发现到的** ui:// 资源读 HTML —— 真实世界走这条
        //    （不是给 iframe 一个 URL；那个 viewUrl 是夹具期的假替身）
        // ⚠️ 参数名避开 `t` —— 别遮蔽 i18n 的 `t`
        const uiTool = conn.uiTools.find((x) => x.name === target.tool);
        if (!uiTool) {
          throw new Error(
            t().status.noUiTool(
              target.tool,
              conn.uiTools.map((x) => x.name).join(", ") || "—",
            ),
          );
        }
        const html = await readUiResource(conn, uiTool.resourceUri, emit);
        if (cancelled) return;

        const bridge = createBridge(conn.client, emit);
        await attachView(bridge, el, { kind: "html", html }, emit);
        if (cancelled) return;

        await feedTool(conn, bridge, target.tool, {}, emit);
        if (cancelled) return;

        patch(target.id, { status: "ready" });
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        emit({ type: "log", text: `✗ ${message}` });
        if (!cancelled) patch(target.id, { status: "error", message });
      }
    })();
  }

  /** 关掉一个会话（工作台被换掉/卸载时调） */
  function close(tabId: string) {
    live.get(tabId)?.dispose();
    live.delete(tabId);
    const rest = { ...byTab };
    delete rest[tabId];
    byTab = rest;
  }

  /** 已建立的 server 连接数（调试用） */
  const connectionCount = () => conns.size;

  /** App 启动时接管：领域事件往哪儿去 */
  function setHostEventHandler(fn: HostEventHandler) {
    onHostEvent = fn;
  }

  return { get, sync, close, connectionCount, setHostEventHandler };
}

export type WorkbenchRuntimes = ReturnType<typeof createWorkbenchRuntimes>;

// ============ 模块级单例（见文件头"必须是模块级单例"）============

let _sessions: WorkbenchRuntimes | null = null;

/** 取全局那一个会话管理器 */
export function getWorkbenchRuntimes(): WorkbenchRuntimes {
  _sessions ??= createWorkbenchRuntimes();
  return _sessions;
}
