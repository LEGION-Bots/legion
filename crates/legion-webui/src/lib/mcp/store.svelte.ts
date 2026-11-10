/**
 * MCP 界面的 store —— **薄薄一层**：拿数据 + 接 `$state`。
 *
 * ## ⚠️ 判据（AGENTS.md §2.4）：推导放纯函数，组件只管渲染
 *
 * 筛选 / 搜索 / 格式化 / 成本分档全在 `./model.ts`（有单测）。
 * 这里只做三件事：
 * 1. 从数据源取数（现在是 `FakeHubSource` 和 `mock-installed`）
 * 2. 把结果塞进 `$state`
 * 3. 记住「用户在看哪个视图 / 展开了谁」—— **组件卸载会丢 `$state`，所以必须在 store 里**
 *
 * ## ⚠️ 数据来源是临时的
 *
 * 前端 IPC 里**还没有 mcp 命令**。{}P2 正在加 `mcp.registries.*` 和 `mcp.hub.cache.*`，
 * 但「拉 registry」是 P4。所以现在：
 *
 * - 发现：`FakeHubSource`（{}P1 已完工，换真源时前端一行不用改）
 * - 已安装：`mock-installed.ts`（形状对齐 Rust `ServerCapability`）
 *
 * 换数据源时**只动这个文件**，组件不认识 `FakeHubSource`。
 */

import type { HubEntry } from "./hub/types";
import { FakeHubSource } from "./hub/fake-source";
import type { InstalledServer } from "./mock-installed";
import { FAKE_INSTALLED } from "./mock-installed";
import { ALL_SOURCES } from "./model";

/** 三个视图 —— 内容区头部的切换 */
export type McpView = "hub" | "installed" | "subs";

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

  /** 已安装 —— 目前是 mock，接 IPC 后换成真数据 */
  let installed = $state<InstalledServer[]>(FAKE_INSTALLED);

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
  let settingsTarget = $state<InstalledServer | null>(null);

  const fakeSource = new FakeHubSource();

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
      const raw = await fakeSource.fetch();
      /**
       * ⚠️ **这里在模拟「两个来源」**，只为让来源筛选条能在快通道里验起来。
       * `FakeHubSource` 所有条目的 source 都是同一个 id ⇒ 单源时筛选条按设计隐藏。
       * P4 接上官方 registry 后，多源是自然的，这段删掉。
       */
      hubEntries = raw.map((e, i) => (i % 2 === 0 ? e : { ...e, source: "official" }));
    } catch (e) {
      /**
       * ⚠️ 失败**不静默吞**，也不假装成空列表（那是撒谎：用户会以为「没有可装的」）。
       * 这里留 `hubEntries` 不动 —— 拉失败时继续显示上一次拿到的，界面要标「这是旧的」。
       */
      hubError = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
      hubLoading = false;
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

  function openSettings(server: InstalledServer) {
    settingsTarget = server;
  }

  function closeSettings() {
    settingsTarget = null;
  }

  /** 拨一个工具的开 / 关 —— ⚠️ 现在只改内存，接 IPC 后要落盘 */
  function toggleTool(serverId: string, toolName: string, on: boolean) {
    const s = installed.find((x) => x.id === serverId);
    if (!s) return;
    // 工具列表本身不变（那是 server 报的），变的是「用不用它」——
    // 真实的开关状态在 Rust 的平台域过滤表里，这里等 IPC 接上
    void toolName;
    void on;
  }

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
    get search() {
      return search;
    },
    get sourceFilter() {
      return sourceFilter;
    },
    get installed() {
      return installed;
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
    setView,
    setSearch,
    setSourceFilter,
    toggleExpanded,
    openInstall,
    closeInstall,
    openSettings,
    closeSettings,
    toggleTool,
  };
}

export const mcpStore = createMcpStore();
