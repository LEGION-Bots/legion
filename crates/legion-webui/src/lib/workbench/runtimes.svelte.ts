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
  pushToolCall,
  resendLater,
  feedPlan,
  watchContainerSize,
  type HostEmit,
  type HostEvent,
  type ServerConnection,
  type UiTool,
} from "./host";
import type { AppBridge } from "@modelcontextprotocol/ext-apps/app-bridge";
import type { ToolSeed } from "./app-seed";
import { t } from "$lib/i18n/index.svelte";
import { ipc } from "$lib/ipc";

/**
 * 运行态：
 * - `connecting` 连 server → 读 ui:// → 握手 → 首次喂数据；
 * - `ready` 数据已推给 App（界面才归 App）；
 * - `empty` ⭐ **宿主画的空态**（#1627 A）：没种子、入口工具又要必填参数 ⇒
 *   没拿 `{}` 去撞 server（那只会换回一个 `-32602`）。等对话里有一次真调用
 *   （`setSeed`）就变 `ready`；
 * - `error` 错了（连不上 / isError 等），`message` 是原话。
 */
export type SessionStatus = "idle" | "connecting" | "ready" | "empty" | "error";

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
  /**
   * ⭐ G10：View 最近一次报的**内容尺寸**（`ui/notifications/size-changed`）。
   * dock 面是固定尺寸（宿主控），不按它改 iframe —— 只记下来供调试看。
   */
  contentSize?: { width?: number; height?: number };
  /**
   * ⭐ G10：`_meta.ui.prefersBorder` 原文（`null` / 没这个键 = server 没声明 ⇒ 宿主自己定）。
   * DockResident 的 `wantFrameBorder(session.prefersBorder)` 决定要不要画那圈 1px 边框。
   */
  prefersBorder?: boolean | null;
};

/** 要挂载一个工作台所需的最小信息 */
export type WorkbenchTarget = {
  /**
   * ⭐ **实例所属的会话**（一个 agent = 一个会话）—— 这是「各一份实例」的落点。
   *
   * 定案（2026-10-16）：同一个工作台被**多个 agent** 打开 ⇒ **各一份实例**，
   * 因为「可能存在 **agent token** 这种东西区分每个 agent 的身份」⇒ 不能共用。
   */
  agentId: string;
  id: string;
  /**
   * ⭐ **MCP server 的 id**（Rust 注册表里的键）—— 2026-10-16 起不再是 url。
   * 前端只说"哪个 server"，**怎么连是 Rust 的事**（stdio / http 都由它选）。
   */
  serverId: string;
  /** 入口工具名 —— View 的 `ui://` 资源地址**从它推导**（`tools/list` 里带出来的） */
  tool: string;
};

/** 实例标识 —— ⚠️ 是 **(会话, 工作台)** 而不是单独的 workbenchId（各一份实例） */
export type InstanceRef = { agentId: string; workbenchId: string };

const keyOf = (r: { agentId: string; id: string }) => `${r.agentId}:${r.id}`;

/**
 * 领域事件的订阅者 —— 宿主/会话不认识 chat / toast，
 * 只把事件交给这一层外面（现在是"一个回调"，将来是总线）。
 *
 * ⚠️ 带 `InstanceRef`：**"这句话是哪个会话的实例说的"是结构上唯一的**
 * （host 知道它给谁挂的 View）—— D12 §6 说的"落点"就落在这。
 */
export type HostEventHandler = (ref: InstanceRef, e: HostEvent) => void;

const EMPTY: SessionState = {
  status: "idle",
  logs: [],
  uiTools: [],
  context: null,
  contextSeq: 0,
};

export function createWorkbenchRuntimes() {
  let byTab = $state<Record<string, SessionState>>({});

  /**
   * 已启动的会话（不进 $state：它是"事实"，不是"要渲染的东西"）
   *
   * ⚠️ 记着 `bridge` / `emit`：App 已经挂上之后，对话里再有新的一次工具调用时，
   *    要**往这个活实例里推** `tool-input` / `tool-result`（`setSeed`），不能重挂 iframe。
   */
  const live = new Map<
    string,
    { el: HTMLIFrameElement; dispose: () => void; bridge?: AppBridge; emit: HostEmit }
  >();

  /**
   * 种子：对话里**最近一次**对某个 App 入口工具的成功调用（`(会话, 工作台)` 各一份）。
   *
   * ## 为什么要它（#1617 阶段 3）
   *
   * 打开 App 时 `feedTool(conn, bridge, tool, {}, emit)` 拿 `{}` 调入口工具 ——
   * 对 Excalidraw 的 `create_view` 是 `-32602`（`elements` 必填）⇒ 画布永远空。
   * 有种子就**不调 server**、直接推那次调用的真 args / result（`pushToolCall`）。
   *
   * ⚠️ 种子**不随 `close()` / `releaseAgent()` 清掉**：它是「这个会话对这个 App
   *    最近一次调用」的事实（跟对话记录同寿），关 tab 再点启动台打开，看到的
   *    还是那张图 —— 而不是一片空白。
   */
  const seeds = new Map<string, ToolSeed>();

  /** serverUrl → 连接（**一个 server 只连一次**，多工作台共用） */
  const conns = new Map<string, Promise<ServerConnection>>();

  /**
   * 领域事件的去处。默认啥也不做；由 App 在启动时接管。
   * ⚠️ 这只是**宿主这一跳**的出口。App 会把它转成总线事件（`lib/events/`），
   * 真正的订阅/退订/日志在那边 —— 见 docs/design.md D13。
   */
  let onHostEvent: HostEventHandler = () => {};

  /** 实例标识 → 内部 key（`agentId:workbenchId`，各一份实例） */
  const refKey = (r: InstanceRef) => `${r.agentId}:${r.workbenchId}`;

  /** 读某个会话里某个工作台的运行态（组件只调这个） */
  const get = (agentId: string, workbenchId: string): SessionState =>
    byTab[`${agentId}:${workbenchId}`] ?? EMPTY;

  function patch(key: string, p: Partial<SessionState>) {
    byTab = { ...byTab, [key]: { ...(byTab[key] ?? EMPTY), ...p } };
  }

  function pushLog(key: string, msg: string) {
    const cur = byTab[key] ?? EMPTY;
    byTab = {
      ...byTab,
      [key]: { ...cur, logs: [...cur.logs.slice(-24), msg] },
    };
  }

  /**
   * 给某个工作台造一个"出口"：日志留在本模块（调试面板看），
   * 领域事件转给外面。
   *
   * ⚠️ 这就是"统一 hook 点"的雏形 —— 所有来自 View 的东西都从这里过。
   */
  const emitFor =
    (ref: InstanceRef): HostEmit =>
    (e) => {
      const key = refKey(ref);
      if (e.type === "log") pushLog(key, e.text);
      else if (e.type === "size") {
        // ⭐ G10：View 报的内容尺寸 → 只进运行态（调试看），**不是**领域事件、不往外捅
        patch(key, { contentSize: { width: e.width, height: e.height } });
      } else if (e.type === "context") {
        // ② 覆盖：只留最后一条（标准原文 "overwrites the previous"）
        patch(key, { context: e.text, contextSeq: e.seq });
        onHostEvent(ref, e);
      } else onHostEvent(ref, e);
    };

  /**
   * 拿（或建）到某个 server 的连接；失败不缓存，可重试。
   *
   * ⭐ 连接按 **(会话, serverUrl)** 缓存 —— 同一会话内多工作台共用一条；
   * **跨会话不共用**（2026-10-16 定案「各一份实例」：可能存在 agent token 区分身份）。
   *
   * 当年那个教训（连接从不复用会泄漏，把浏览器拖死）仍然成立 ——
   * 所以是"按会话缓存"而不是"每次新建"。
   */
  function getConnection(connKey: string, serverId: string, emit: HostEmit) {
    let p = conns.get(connKey);
    if (!p) {
      p = connectServer(serverId, emit).catch((e) => {
        conns.delete(connKey);
        throw e;
      });
      conns.set(connKey, p);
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
    const key = keyOf(target);
    if (live.get(key)?.el === el) return; // 这个 iframe 已挂过

    live.get(key)?.dispose();
    const ref: InstanceRef = { agentId: target.agentId, workbenchId: target.id };
    const emit = emitFor(ref);
    patch(key, { status: "connecting", message: undefined, logs: [] });

    let cancelled = false;
    /**
     * dispose 时 abort：定时重发（#1627 C，见 `RESEND_DELAYS_MS`）跟着停，
     * 别把消息打在已经卸掉的 bridge / iframe 上。
     */
    const ac = new AbortController();
    const entry: { el: HTMLIFrameElement; dispose: () => void; bridge?: AppBridge; emit: HostEmit } =
      {
        el,
        dispose: () => {
          cancelled = true;
          ac.abort();
        },
        emit,
      };
    live.set(key, entry);

    void (async () => {
      try {
        const conn = await getConnection(
          `${target.agentId}:${target.serverId}`,
          target.serverId,
          emit,
        );
        if (cancelled) return;
        patch(key, { uiTools: conn.uiTools });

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
        const { html, meta } = await readUiResource(conn, uiTool.resourceUri, emit);
        if (cancelled) return;
        // ⭐ G10：`_meta.ui.prefersBorder` 过线到住户（DockResident 画不画那圈边框）
        patch(key, { prefersBorder: meta?.prefersBorder ?? null });

        // ⭐ 版本号走 IPC（#365）—— 全仓只有这一条路，**没有构建期宏了**。
        //
        //    ipc.call("getVersion") → Rust `get_version()` → `env!("CARGO_PKG_VERSION")`
        //    ⇒ 跟根 `Cargo.toml` 的 workspace 版本同源，不可能漂。
        //
        // ⚠️ 拿不到**不该拖垮工作台**（版本号是给 View 看的元信息），
        //    降级成空串 —— 但要**出声**：静默兜底会让「环境不全」永远没人发现。
        //    （外部 viewer 的 http adapter 就不支持 getVersion，见 `http-adapter.ts`）
        const version = await ipc.call("getVersion", {}).catch((e: unknown) => {
          emit({
            type: "log",
            text: t().status.noVersion(e instanceof Error ? e.message : String(e)),
          });
          return "";
        });
        if (cancelled) return;

        // ⭐ 传 `conn`（不是 `conn.client` —— MCP client 现在在 Rust 了）
        // ⭐ 面 = `dock`（右栏 tab）：displayMode / availableDisplayModes 由面决定（host.ts 的 DISPLAY_OF）。
        //    dock 面 = fullscreen —— 这个 App 就是右栏里的主角，不是聊天气泡里的一段 inline。
        // ⭐ `ac.signal`：dispose 后定时重发（#1627 C）跟着停
        // ⭐ 末尾的 `uiTool` = 入口工具（#1630）—— createBridge 把它写成 hostContext.toolInfo
        // ⭐ G10：把右栏量到的**真实**宽高交进去（hostContext.containerDimensions 报固定尺寸）
        const bridge = createBridge(conn, emit, version, "dock", undefined, ac.signal, uiTool, {
          width: el.clientWidth,
          height: el.clientHeight,
        });
        await attachView(
          bridge,
          el,
          {
            kind: "html",
            html,
            // ⭐ 阶段 1：`_meta.ui` 一路交给沙箱（CSP 注入 + allow 属性）
            csp: meta?.csp,
            permissions: meta?.permissions,
          },
          emit,
        );
        if (cancelled) return;
        // ⭐ 握手完成之后才登记 bridge（半路失败的 bridge 不该被 setSeed 推到）
        entry.bridge = bridge;

        // ⭐ G10：右栏尺寸变了（拖宽 / 窗口缩放）⇒ 推新的 containerDimensions。
        //    ⚠️ 必须在 `attachView` 之后：连上之前发通知会报「没连上」。
        const stopWatch = watchContainerSize(bridge, el, emit);
        ac.signal.addEventListener("abort", stopWatch, { once: true });

        // ⭐ 有种子（对话里真调过这个入口工具）⇒ 推那次调用；
        //    没种子 + 入口工具有必填参数 ⇒ **不调 server**，宿主画空态（#1627 A）；
        //    没种子 + `required` 为空 ⇒ 老路（拿 `{}` 调一次，别的 App 靠这条）。
        //    ⚠️ 种子在这里**现读**（不是 sync 开头抓的）：等连接的这段时间里
        //       `setSeed` 可能刚好把种子放进来。
        const seed = seeds.get(key);
        const plan = feedPlan(!!seed, uiTool.required);
        if (plan === "seed" && seed) {
          pushToolCall(bridge, seed.args, seed.result, emit);
          // ⭐ 重发（#1627 C）：`ontoolresult` 是 App 握手**之后**才注册的（Excalidraw
          //    在 `connect()` resolve 后的 `useEffect` 里赋值）⇒ initialized 当场推的那条会丢。
          const stop = resendLater(
            () => pushToolCall(bridge, seed.args, seed.result, emit, { quiet: true }),
            {
              onError: (e) =>
                emit({
                  type: "log",
                  text: `✗ ${e instanceof Error ? e.message : String(e)}`,
                }),
            },
          );
          ac.signal.addEventListener("abort", stop, { once: true });
        } else if (plan === "empty") {
          // ⭐ 拿 `{}` 去调一个必填参数没给的入口工具，server 必回 `-32602`
          //    （Excalidraw `create_view` 的 `elements`）—— 不去撞，直接告诉人
          patch(key, { status: "empty" });
          return;
        } else {
          await feedTool(conn, bridge, target.tool, {}, emit);
        }
        if (cancelled) return;

        patch(key, { status: "ready" });
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        emit({ type: "log", text: `✗ ${message}` });
        if (!cancelled) patch(key, { status: "error", message });
      }
    })();
  }

  /**
   * ⭐ **种下一次真实调用**（`workbench/wire.ts` 在 agent 调完 App 入口工具后调）。
   *
   * - 种子永远记在 `(agentId, workbenchId)` 名下（见 `seeds` 的注释）
   * - iframe **已经挂上**（`live` 里有 bridge）⇒ 当场推 `tool-input` + `tool-result`
   * - 还没挂（tab 没开 / 还在连）⇒ 什么都不用做，等 `sync()` 进场时自己取种子
   *
   * 返回「当场推了没有」（调用方 / 测试能说清这次种子落在哪条路上，不是静默）。
   */
  function setSeed(agentId: string, workbenchId: string, seed: ToolSeed): boolean {
    const key = `${agentId}:${workbenchId}`;
    seeds.set(key, seed);
    const entry = live.get(key);
    if (!entry?.bridge) return false;
    pushToolCall(entry.bridge, seed.args, seed.result, entry.emit);
    // ⭐ 这次真调用把「空态」顶掉了 —— 遮罩要撤（`empty` → `ready`）
    patch(key, { status: "ready" });
    return true;
  }

  /**
   * 关掉一个实例（工作台 tab 关掉 / 会话切走时调）。
   *
   * ⚠️ 注意要传 **(agentId, workbenchId)** —— 各一份实例。
   */
  function close(agentId: string, workbenchId: string) {
    const key = `${agentId}:${workbenchId}`;
    live.get(key)?.dispose();
    live.delete(key);
    const rest = { ...byTab };
    delete rest[key];
    byTab = rest;
  }

  /**
   * 释放某个会话**所有**实例。
   *
   * ⚠️ 用在**切走会话**时：那些 iframe 已被浏览器销毁（WorkbenchPane 卸载了），
   * 但 `live` 里还记着它（**DOM 引用泄漏**）。这里把引用放掉，
   * **但 `byTab` 的状态保留** —— 切回来重新挂时，日志/状态还在。
   *
   * （跟 `close` 的区别：`close` 是**彻底关掉一个 tab**，连状态一起删。）
   */
  function releaseAgent(agentId: string) {
    const prefix = `${agentId}:`;
    for (const [key, entry] of [...live]) {
      if (key.startsWith(prefix)) {
        entry.dispose();
        live.delete(key);
      }
    }
  }

  /** 已建立的 server 连接数（调试用） */
  const connectionCount = () => conns.size;

  /** App 启动时接管：领域事件往哪儿去 */
  function setHostEventHandler(fn: HostEventHandler) {
    onHostEvent = fn;
  }

  return {
    get,
    sync,
    setSeed,
    close,
    releaseAgent,
    connectionCount,
    setHostEventHandler,
  };
}

export type WorkbenchRuntimes = ReturnType<typeof createWorkbenchRuntimes>;

// ============ 模块级单例（见文件头"必须是模块级单例"）============

let _sessions: WorkbenchRuntimes | null = null;

/** 取全局那一个会话管理器 */
export function getWorkbenchRuntimes(): WorkbenchRuntimes {
  _sessions ??= createWorkbenchRuntimes();
  return _sessions;
}
