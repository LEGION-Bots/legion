/**
 * MCP 界面的 store —— **薄薄一层**：拿数据 + 接 `$state`。
 *
 * ## ⚠️ 判据（AGENTS.md §2.4）：推导放纯函数，组件只管渲染
 *
 * 筛选 / 搜索 / 格式化 / 成本分档全在 `./model.ts`（有单测）。
 * 这里只做三件事：
 * 1. 从数据源取数（发现：官方 registry 真源 / 已安装：真 IPC `listMcpServers`）
 * 2. 把结果塞进 `$state`
 * 3. 记住「用户在看哪个视图 / 展开了谁」—— **组件卸载会丢 `$state`，所以必须在 store 里**
 *
 * ## 数据来源现状（2026-11-10 更新）
 *
 * | 视图 | 来源 | 状态 |
 * |---|---|---|
 * | 发现 | `OfficialRegistrySource`（真网络）| ✅ P4 |
 * | 发现（离线）| `FakeHubSource`，`?hub=fake` 切 | ✅ |
 * | 已安装 | IPC `listMcpServers`（真数据）| ✅ S3（2026-11-14）|
 * | 订阅 | IPC `listMcpRegistries`（真数据）| ✅ S4（2026-11-14）|
 *
 * ⚠️ **两处仍是 mock 的，接上时都只动这个文件** —— 组件不认识具体数据源。
 */

import type { HubEntry } from "./hub/types";
import { FakeHubSource } from "./hub/fake-source";
import { OfficialRegistrySource } from "./hub/official-source";
import type { HubSource } from "./hub/source";
import type { DiscoveredAgent, McpServerView, RegistryInfo } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";
import { ALL_INSTALLS, ALL_SOURCES, groupByOwner } from "./model";

/** 三个视图 —— 内容区头部的切换 */
export type McpView = "hub" | "installed" | "subs";

/**
 * 分组头需要的 agent 身份 —— **只有三个字段**。
 *
 * 不直接存 `DiscoveredAgent`：那是「扫目录得到的全部」，带 home / personality /
 * joined 等一堆界面不用的字段。存窄的形状，下一眼就知道这块数据是给谁用的。
 */
export type AgentIdentity = {
  id: string;
  /** 显示名 —— Rust 侧已是 **nickname 优先**（`fs_profile_store.rs:269`） */
  name: string;
  /** 头像 spec；`undefined` = 没设过 ⇒ 界面退回首字母 */
  avatar?: DiscoveredAgent["avatar"];
};

export const MCP_VIEWS: McpView[] = ["hub", "installed", "subs"];

function createMcpStore() {
  /** 当前视图 —— ⚠️ 放 store 不放组件：切去聊天再回来要还在这个视图 */
  let view = $state<McpView>("hub");

  /** 发现的数据 */
  let hubEntries = $state<HubEntry[]>([]);
  let hubLoading = $state(false);
  let hubError = $state<string | null>(null);

  /** 搜索词 + 来源筛选 —— 同属「用户看到什么」的状态，切走再回来该保持 */
  let search = $state("");
  let sourceFilter = $state<string>(ALL_SOURCES);
  /**
   * 安装形态筛选（远程 / 包）—— **不是分类**。
   *
   * ⚠️ 为什么不按「分类」分：官方 registry **没有分类字段**。实测 800 条：
   * 有 `_meta…publisher-provided.categories` 的只有 3 条（0.4%），
   * 且两两不重叠；`keywords` 是同样的 3 条。拿它做侧栏 ⇒ 597 条无家可归。
   * 而 `install.kind` 是每条都有的结构化字段（remote / package）——
   * **100% 判得出来**，这是唯一能当主轴的真数据。
   */
  let installFilter = $state<string>(ALL_INSTALLS);

  /**
   * ⭐ **agent 身份表**（`id → {name, avatar}`）—— 分组头要用。
   *
   * ## 为什么不读 workbench store
   *
   * `wb` 是 `App.svelte` 里 `createWorkbenchStore()` 创建的**实例**，不是全局单例，
   * MCP 面板结构上拿不到它（`pinned-agents` / `avatar-prefs` 那类才是单例）。
   * 要拿只能走 `listAgents` —— 那就在这里发一次、存一份。
   *
   * ⚠️ **不在渲染里发**：只在面板 `onMount` 发一次（跟 `loadInstalled` 同一个时机）。
   */
  let agents = $state<AgentIdentity[]>([]);

  /**
   * ⭐ **已安装 = 后端注册表里的全部 server**（#473 / S3，2026-11-14 接真数据）。
   *
   * ## ⚠️ 这里**不**过滤 `configPresent: false` 的
   *
   * 过滤是**界面的事**（`installedVisible` 那个 derived）。原因：
   * 调试时想知道「注册表里到底有什么」，而界面只想让人看见有配置文件的。
   * 两件事分开，谁都不会被另一方的需求带偏。
   */
  let installed = $state<McpServerView[]>([]);

  /** 已安装的加载状态 —— 跟发现那边分开（两个 tab 各自独立刷新） */
  let installedLoading = $state(false);
  let installedError = $state<string | null>(null);
  /** 正在切换的那个 server id（`null` = 没有在切的）—— 防连点 */
  let togglingId = $state<string | null>(null);

  /** ⭐ 订阅源（#473 / S4）—— 真 IPC `listMcpRegistries` */
  let registries = $state<RegistryInfo[]>([]);
  let registriesLoading = $state(false);
  let registriesError = $state<string | null>(null);

  /** 展开的是哪个 server（一行） */
  let expandedId = $state<string | null>(null);

  /**
   * 安装卡里正在看的那个 hub 条目（`null` = 没打开）。
   *
   * ⚠️ 记的是**条目本身**而不是 id —— hub 数据会刷新（换源 / 重新拉取），
   * 记 id 的话刷新后可能找不到。这里它是**一次性的临时弹层**，不是持久选择。
   */
  let installTarget = $state<HubEntry | null>(null);

  /** 设置弹层里正在改的 server（`null` = 没打开） */
  let settingsTarget = $state<McpServerView | null>(null);

  /**
   * ⭐ **默认用官方 registry 真源**（{}P4）。
   *
   * `?hub=fake` 切回假数据 —— 用途只有一个：**离线开发 / 截图 / 演示**。
   * 判据：真源要走网络，没网的时候界面不该是空白一片，
   * 但也不能默认假数据（那会让人以为生态就这么点东西）。
   */
  const source: HubSource =
    typeof window !== "undefined" &&
    new URLSearchParams(window.location.search).get("hub") === "fake"
      ? new FakeHubSource()
      : new OfficialRegistrySource();

  /** 下一页游标。`null` = 没有更多了 */
  let nextCursor = $state<string | null>(null);
  /** 正在加载下一页（跟首次加载分开 —— 界面上是「显示更多」按钮转圈，不是整页骨架） */
  let loadingMore = $state(false);

  /**
   * ⭐ **拉已安装**（#473 / S3）—— 从真 IPC 拿，不再是 mock。
   *
   * ## 为什么「有配置文件的」要在这里算两次
   *
   * `installedVisible` 过滤掉 `configPresent: false`（内置的，煊定的：
   * 「无法开关，也不需要被用户知道」）。但 `installed` 本身保留全量 ——
   * 那是注册表的真相，调试和「为什么 stopwatch 不在列表里」都要能查。
   */
  async function loadInstalled() {
    if (installedLoading) return;
    installedLoading = true;
    installedError = null;
    try {
      installed = await ipc.call("listMcpServers", {});
    } catch (e) {
      /**
       * ⚠️ 失败**不静默吞、不假装成空列表** —— 那会让人以为「一个都没装」。
       * `installed` 保持上一次的值，界面靠 `installedError` 标「这是旧的」。
       */
      installedError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 拉已安装列表失败", e);
    } finally {
      installedLoading = false;
    }
  }

  /**
   * 记一次拉取结果（#473 / S4）。
   *
   * ⚠️ **失败不往上抛** —— 记不上拉取时间不该让「发现页拿到的数据」失效。
   * 但也不静默：打一条日志（用户报「订阅页一直说没拉过」时这是唯一线索）。
   */
  async function markFetched(sourceId: string, ok: boolean, error?: string) {
    try {
      await ipc.call("markMcpRegistryFetched", { sourceId, ok, error });
      // 订阅页可能正开着 —— 重拉一次让它显示新的时间
      if (registries.length > 0) void loadRegistries();
    } catch (e) {
      console.warn("[mcp] 记录拉取结果失败（不影响发现页）", e);
    }
  }

  /**
   * ⭐ **拉 agent 身份**（分组头的头像 + 名字）。
   *
   * ⚠️ 失败**不往上抛、也不报错条** —— 分组头拿不到头像只是标题行不好看，
   * 不该让整个「已安装」页变红。退化成显示 owner id（`agentOf` 返回 `null`）。
   *
   * 但**不静默**：打一条 warn，排查时这是唯一线索。
   */
  async function loadAgents() {
    try {
      const r = await ipc.call("listAgents", {});
      agents = r.agents.map((a) => ({ id: a.id, name: a.name, avatar: a.avatar }));
    } catch (e) {
      console.warn("[mcp] 拉 agent 列表失败（分组头退化成 id）", e);
    }
  }

  /**
   * ⭐ **拉订阅源**（#473 / S4）—— `~/.legion/registries.toml`。
   *
   * ⚠️ 这里拿的是**配置**（有哪些源、上次拉成功没），不是「源里有什么」。
   * 后者是「发现」页的事。两块分开，因为它们的失败面完全不同：
   *
   * | 问题 | 症状 |
   * |---|---|
   * | 源列表读不出来 | 订阅页空（`registriesError`）|
   * | 某个源拉不动 | 发现页少一批（那个源的 `lastError`）|
   */
  async function loadRegistries() {
    if (registriesLoading) return;
    registriesLoading = true;
    registriesError = null;
    try {
      registries = await ipc.call("listMcpRegistries", {});
    } catch (e) {
      registriesError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 拉订阅源失败", e);
    } finally {
      registriesLoading = false;
    }
  }

  /**
   * ⭐⭐ **打开 / 关掉一个 server**（#473 / S2）—— 界面上那个开关。
   *
   * ## 为什么失败要**刷新整张列表**，而不是只标那一行
   *
   * 后端是四步（改内存 → 落盘 → 停进程 → 摘 attach）。**任何一步失败，
   * 前面成功的都可能生效了** —— 所以「这一行现在到底是什么状态」只有重拉才知道。
   *
   * 局部更新的话，界面会显示一个**不存在于任何地方**的状态。
   *
   * ⚠️ 刻意**不做乐观更新**：先改 UI 再等后端，失败时界面会闪一下再弹回来 ——
   * 那种闪烁比「转 300ms 再变」更让人怀疑是不是点错了。
   */
  async function setEnabled(id: string, enabled: boolean) {
    if (togglingId) return; // 防连点（后端四步，连点会打架）
    togglingId = id;
    try {
      const updated = await ipc.call("setMcpServerEnabled", { id, enabled });
      // 用返回值覆盖那一行（它是最新的），省一次全量拉
      installed = installed.map((s) => (s.id === id ? updated : s));
    } catch (e) {
      /*
       * ⚠️⚠️ **必须落日志**（2026-11-14 真机教训）。
       *
       * 第一版这里只设了 `installedError`，而那个字段**界面上根本没渲染** ——
       * 于是「点开关失败」的完整症状就是：**转一下，什么都不变**，
       * 没有提示、没有日志、没有红点。
       *
       * 那次真因是命令的 `State<'_, AgentService>` 写错了（应该是 `AgentState`），
       * 但我**花了一整轮才找到**，因为在界面上它跟「后端没响应」长得一模一样。
       *
       * ⇒ 判据：**任何 catch 都要么显示给人，要么落进日志，不能两样都不做。**
       *    `console.error` 会经 logging_bridge 落进 `~/.legion/logs/*.jsonl`。
       */
      installedError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 切换 enable/disable 失败", { id, enabled, error: e });
      // ⚠️ 失败要重拉 —— 后端可能已经改了内存/盘，界面不能停在旧状态
      await loadInstalled();
    } finally {
      togglingId = null;
    }
  }

  /**
   * 拉发现数据。
   *
   * ⚠️ 用 in-flight 合并：重复点「刷新」不该并发跑两遍（会让 loading 闪两次）。
   */
  let loading = false;
  async function loadHub() {
    if (loading) return;
    loading = true;
    hubLoading = true;
    hubError = null;
    try {
      // P4：接真源了，`i % 2` 那段假双源的代码已删（那时候是为了让筛选条能验起来）
      const page = await source.fetch(null);
      hubEntries = page.entries;
      nextCursor = page.nextCursor;
      // ⭐ 记一次成功（#473 / S4）—— 不记的话订阅页永远显示「还没拉过」
      void markFetched(source.id, true);
    } catch (e) {
      /**
       * ⚠️ 失败**不静默吞**，也不假装成空列表（那是撒谎：用户会以为「没有可装的」）。
       * 这里留 `hubEntries` 不动 —— 拉失败时继续显示上一次拿到的，界面要标「这是旧的」。
       */
      hubError = e instanceof Error ? e.message : String(e);
      // ⚠️ 失败也记 —— 只记成功的话，界面分不清「没点过」和「点了但源挂了」
      void markFetched(source.id, false, hubError ?? undefined);
    } finally {
      loading = false;
      hubLoading = false;
    }
  }

  /**
   * ⭐ **加载更多**（P4）—— 增量拉下一页。
   *
   * ## 为什么必须增量（实测 2026-11-10）
   *
   * 官方 registry 有 **1200+ 个唯一 server**，每页 100 条要 2.2 秒 ——
   * 全量拉完 30 秒以上。照 magpie 的做法：底部一个「显示更多」。
   *
   * ## ⚠️ 追加要按 name 去重
   *
   * 请求带了 `version=latest`，理论上不会重。但**别赌** ——
   * 去重是本地一条 `Map`，成本可忽略；赌输了就是界面里同一个 server 出现两次。
   */
  async function loadMore() {
    if (!nextCursor || loadingMore || loading) return;
    loadingMore = true;
    try {
      const page = await source.fetch(nextCursor);
      const seen = new Set(hubEntries.map((e) => e.name));
      // ⚠️ 新页里跟已加载的重名的，**保留已加载的那条**（先到先得）
      const fresh = page.entries.filter((e) => !seen.has(e.name));
      hubEntries = [...hubEntries, ...fresh];
      nextCursor = page.nextCursor;
    } catch (e) {
      // ⚠️ 加载更多失败**不清空已加载的** —— 用户已经看到的东西不该消失
      hubError = e instanceof Error ? e.message : String(e);
    } finally {
      loadingMore = false;
    }
  }

  function setView(v: McpView) {
    view = v;
  }

  function setSearch(q: string) {
    search = q;
  }

  function setSourceFilter(s: string) {
    sourceFilter = s;
  }

  function setInstallFilter(k: string) {
    installFilter = k;
  }

  /**
   * 按 id 拿 agent 身份 —— **拿不到返回 `null`**。
   *
   * ⚠️ 返回 `null` 而不是 `{ id, name: id }`：两种情况的含义不同。
   * - `null` = 「配置里写着这个 owner，但扫不到对应 profile」（被删了 / 名字打错）
   * - 有值 = 真的扫到了
   *
   * 合并成一个的话，界面就分不出「名字就叫 adai」和「这个 agent 已经没了」。
   * 界面拿到 `null` 仍然显示 id（诚实），只是没有头像。
   */
  function agentOf(id: string): AgentIdentity | null {
    return agents.find((a) => a.id === id) ?? null;
  }

  /** 展开 / 收起一个 server 行（同时只展开一个 —— 成本对比要能一屏看完） */
  function toggleExpanded(id: string) {
    expandedId = expandedId === id ? null : id;
  }

  function openInstall(entry: HubEntry) {
    installTarget = entry;
  }

  function closeInstall() {
    installTarget = null;
  }

  function openSettings(server: McpServerView) {
    settingsTarget = server;
  }

  function closeSettings() {
    settingsTarget = null;
  }

  /** 拨一个工具的开 / 关 —— ⚠️ 现在只改内存，接 IPC 后要落盘 */
  /**
   * ⚠️ **已删除：`toggleTool` 是个空壳**（2026-11-21，#473）。
   *
   * 原来它长这样：
   * ```ts
   * function toggleTool(serverId, toolName, on) {
   *   const s = installed.find(...); if (!s) return;
   *   void toolName; void on;   // ← 什么都不做
   * }
   * ```
   * 注释还写着「真实的开关状态在 Rust 的平台域过滤表里，这里等 IPC 接上」——
   * 但**没有任何地方调它**，也没任何 IPC 接上。留着它比不写更坏：
   * 下一个人 grep 到它会以为「已经有人在做了」。
   *
   * 真开关要做的时候，一条链是：`ToolFilter.exclude`（已实现、有单测）
   * → 新 IPC → 落 sidecar（**不能整份重写 toml**，11-15 踩过 admin token 落盘）。
   */

  return {
    get view() {
      return view;
    },
    get hubEntries() {
      return hubEntries;
    },
    get hubLoading() {
      return hubLoading;
    },
    get hubError() {
      return hubError;
    },
    get nextCursor() {
      return nextCursor;
    },
    get loadingMore() {
      return loadingMore;
    },
    get search() {
      return search;
    },
    get sourceFilter() {
      return sourceFilter;
    },
    get installFilter() {
      return installFilter;
    },
    /** agent 身份表 —— 分组头用（`agentOf` 是它的查询口） */
    get agents() {
      return agents;
    },
    get installed() {
      return installed;
    },
    /**
     * ⭐ **按 owner 分好组的已安装列表** —— 界面直接渲染这个。
     *
     * ⚠️ 它**过滤掉了 `configPresent: false`**（内置的）。
     * `installed` 保留全量，两者都要能拿到。
     */
    get installedGroups() {
      return groupByOwner(installed);
    },
    /**
     * 界面上真能看到的那些（展平分组）—— tab 计数、总账都用它。
     *
     * ⚠️ **不要在外面写 `installed.filter(s => s.configPresent)`** ——
     * 那就是把「哪个该显示」的规则抄第二份，迟早两边不一致。
     * 规则只在 `groupByOwner` 里。
     */
    get installedVisible() {
      return groupByOwner(installed).flatMap((g) => g.servers);
    },
    get installedLoading() {
      return installedLoading;
    },
    get installedError() {
      return installedError;
    },
    get togglingId() {
      return togglingId;
    },
    get registries() {
      return registries;
    },
    get registriesLoading() {
      return registriesLoading;
    },
    get registriesError() {
      return registriesError;
    },
    get expandedId() {
      return expandedId;
    },
    get installTarget() {
      return installTarget;
    },
    get settingsTarget() {
      return settingsTarget;
    },
    loadHub,
    loadMore,
    loadInstalled,
    loadAgents,
    loadRegistries,
    setEnabled,
    setView,
    setSearch,
    setSourceFilter,
    setInstallFilter,
    agentOf,
    toggleExpanded,
    openInstall,
    closeInstall,
    openSettings,
    closeSettings,
  };
}

export const mcpStore = createMcpStore();
