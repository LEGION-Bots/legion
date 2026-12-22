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
import type { McpInstallDraft } from "$lib/deeplink/parse";
import { nextPageQuery, nextRegistryId, searchEntries } from "./model";
import { FakeHubSource } from "./hub/fake-source";
import { dgcRegistryUrl, OfficialRegistrySource } from "./hub/official-source";
import { mergeEntries } from "./hub/merge";
import type { HubSource } from "./hub/source";
import type {
  DiscoveredAgent,
  McpAuthState,
  McpRevocation,
  McpServerView,
  RegistryInfo,
} from "$lib/ipc/contract";
import type {
  McpConfigView,
  McpInstallRequest,
  McpInstallResult,
  McpRemoved,
  McpUpdateRequest,
} from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";
import {
  ALL_INSTALLS,
  ALL_SOURCES,
  ALL_TAGS,
  DEFAULT_SOURCE,
  canConnect,
  filterByInstall,
  filterBySource,
  filterByTag,
  groupByOwner,
  shouldReconnect,
  tagOptions,
} from "./model";

/**
 * 安装弹层的数据来源 —— **两种，不能混**。
 *
 * | 值 | 预填从哪来 | 典型场景 |
 * |---|---|---|
 * | `hub` | `HubEntry`（registry 里的数据） | 发现页点了一张卡片 |
 * | `custom` | **没有**，全空 | 自己写的 / 内网的 / 同事给的 URL |
 *
 * ⚠️ 不是「`custom` 就是一个 `entry: null`」。
 * 后者界面上看不出区别，但每个读 `entry.xxx` 的地方都得防空 ——
 * 漏一处就是运行时崩或静默填错。显式两支让编译器帮你数。
 */
export type InstallTarget =
  | { kind: "hub"; entry: HubEntry }
  | { kind: "custom" }
  /**
   * ⭐ **从 `legion://mcp/install?...` 深链进来**（2026-12-22）—— `draft` 是链接里带的预填
   * （JSON 文本 / 远程 url + name）。
   *
   * ⚠️ **只是预填**：要人按「安装」才落盘。深链任何网页都能发，
   * 自动提交 = 任意网页能让 legion 跑一条命令。
   */
  | { kind: "link"; draft: McpInstallDraft }
  /**
   * ⭐ **改一份已有的**（#798「设置」）—— 复用同一个对话框。
   *
   * ## 为什么复用安装表单，而不是另做一个
   *
   * 两种操作要填的东西**一模一样**（名字 / 运行方式 / 地址或命令 / env）。
   * 另做一个的话，加一个字段就要记得改两处 —— 而漏的那处不会报错，
   * 只会「装的时候有这一栏、改的时候没有」。
   *
   * ## 但语义上它**不是安装**，这三处必须不一样
   *
   * | | 安装 | 编辑 |
   * |---|---|---|
   * | 名称（短名） | 可填 | **只读**（id 就是文件名，改了等于新建一个）|
   * | 归属 | 可选 | **只读**（换归属 = 装到别处，那是 install）|
   * | 写盘前的配置 | 从 registry / 空表单来 | **从磁盘读原样**（保留 `${secret:}` 引用）|
   */
  | { kind: "edit"; server: McpServerView };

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

  /**
   * ⭐ 产品页下钻目标（app store 改造第一片）。
   *
   * 跟 `view` 正交：产品页只在 hub 视图内显示，是「发现页里再下钻一层」，
   * 不是第四个 tab。放 store 不放组件 —— 切去聊天再回来还停在这张产品页。
   *
   * ⚠️ 不是「另一个 installTarget」：产品页是个**独立页面**，装机表单仍是
 * `installTarget` 那套 dialog。产品页上的 Install 按钮调 `openInstall(entry)`
   * 复用现有 dialog —— 两条状态各管各的（下钻 vs 弹框），互不覆盖。
   */
  let detailTarget = $state<HubEntry | null>(null);

  /** 发现的数据 */
  let hubEntries = $state<HubEntry[]>([]);
  let hubLoading = $state(false);
  let hubError = $state<string | null>(null);

  /** 搜索词 + 来源筛选 —— 同属「用户看到什么」的状态，切走再回来该保持 */
  let search = $state("");
  /**
   * ⭐ **实际生效的搜索词** —— 「屏幕上这批数据是用哪个词搜出来的」。
   *
   * ## 为什么不能直接用 `search`
   *
   * `search` 是**输入框里此刻打的字**，它比数据先到（防抖 + 一个网络往返，
   * 实测官方 registry 一次 3.2~3.9 秒）。两者混用会出两类假象：
   *
   * | 混用的后果 | 具体场景 |
   * |---|---|
   * | 翻页串味 | 列表是 `github` 的结果，用户已改成 `postgres`，点「显示更多」会把 postgres 的第 2 页追加到 github 结果后面 |
   * | 空态撒谎 | 输入 `postgres` 但请求还没回来，界面按 `search` 判断「0 条」|
   */
  let loadedQuery = $state("");
  /**
   * 来源筛选 —— 默认「全部」（2026-12-17 方案 B）。
   *
   * ⚠️ 以前默认是内置源（`DEFAULT_SOURCE`）、没有「全部」这一项 ——
   * 那是因为它占着一条左侧竖栏，总得选中一个。现在它是搜索框下面的一排 chip，
   * 跟安装方式同一层、同一套语法：默认「全部」。
   */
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
   * 标签筛选（dgc registry 的 `_meta["cn.digitego/registry"].tags`）。
   *
   * 初始「全部」；`ALL_TAGS` 是专用哨兵（不用 `"all"` —— `all` 可能就是一个真标签）。
   * 换一批数据后筛的标签不存在了的话，`loadHub` 会把它回成全部（不留死筛选）。
   */
  let tagFilter = $state<string>(ALL_TAGS);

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
  /** 至少成功拉过一次订阅源列表（发现页要先等它，才知道该拉哪些源） */
  let registriesLoaded = false;
  /**
   * 「添加订阅源」表单开着没 —— 按钮在 McpPanel 顶部（跟「自定义连接器」并排），
   * 表单在 SubsView，所以状态放 store，两边都能读/改。
   */
  let addRegistryOpen = $state(false);
  /** 正在飞的 `listMcpRegistries` —— 并发调用共用同一个（不能靠 `registriesLoading` 早退） */
  let registriesInFlight: Promise<void> | null = null;

  /** 展开的是哪个 server（一行） */
  let expandedId = $state<string | null>(null);

  /**
   * 安装弹层此刻打开的是哪一种（`null` = 没打开）。
   *
   * ⚠️ 记的是**条目本身**而不是 id —— hub 数据会刷新（换源 / 重新拉取），
   * 记 id 的话刷新后可能找不到。这里它是**一次性的临时弹层**，不是持久选择。
   *
   * ## 为什么不是 `HubEntry | null`（#808）
   *
   * 原来的类型让「自定义」在类型上无法表达：`HubEntry` 的每个字段
   * （`name` / `install` / `env` / `description`）都是 registry 给的，
   * 自定义时**一个都没有**。硬凑一个空 `HubEntry` 会让预填逻辑
   * 对着假数据跑（`shortNameFromRegistry("")` 之类），错得很安静。
   * ⇒ 显式分成两支，让「有没有 registry 数据」变成类型上的事实。
   */
  let installTarget = $state<InstallTarget | null>(null);


  /**
   * `?hub=fake` —— 离线开发 / 截图 / 演示用的假数据源。
   * 真源（dgc registry / 自定义源）要走网络，没网的时候界面不该空白，
   * 但也不能默认假数据（那会让人以为生态就这么点东西）。
   */
  const fakeHubMode =
    typeof window !== "undefined" &&
    new URLSearchParams(window.location.search).get("hub") === "fake";

  /**
   * 「哪些订阅源算数」—— 只有这一份规则。
   *
   * `activeSources()`（拉取）和发现页左侧「来源」栏（`sourceOptions`）都从它拿，
   * 不各写一遍（否则某个源的启用条件改了一边、另一边不跟）。
   * 内置 `builtin` 的 `url` 是 `null`（地址不暴露），所以它靠 id 放行。
   */
  function enabledRegistries(): RegistryInfo[] {
    return registries.filter((r) => r.enabled && (r.url || r.id === DEFAULT_SOURCE));
  }

  /**
   * ⭐ **从订阅源列表实例化 HubSource**（issue #1573）。
   *
   * 每个「开着」的订阅源各一个 `OfficialRegistrySource`（同一套官方 spec 形状）——
   * dgc 自营 registry（内置 `builtin`）和用户自加的源走同一条路。
   *
   * ⚠️ **内置源的地址不在列表里**（煊 2026-12-16：不暴露）：
   * `builtin.url` 是 `null`，baseUrl 走 `dgcRegistryUrl()`（构建期环境变量
   * `VITE_DGC_MCP_REGISTRY_URL` 注入，只活在 `hub/official-source.ts`）。
   * 自定义源用自己那行的 `url`（用户自己填的，本来就要给他看）。
   *
   * ⚠️ 每次现造（轻量对象）—— 不要缓成常量：源列表会变（添加/删除/启用）。
   */
  function activeSources(): HubSource[] {
    if (fakeHubMode) return [new FakeHubSource()];
    return enabledRegistries().map(
      (r) =>
        new OfficialRegistrySource({
          id: r.id,
          name: r.name,
          baseUrl: r.url ?? (r.id === DEFAULT_SOURCE ? dgcRegistryUrl() : undefined),
        }),
    );
  }

  /**
   * ⭐ **源实际交回来多少条**（本地兜底筛选**之前**的数量）。
   *
   * ## 为什么不能拿 `hubEntries.length` 顶替
   *
   * 源不支持服务端搜索时，`hubEntries` 是**筛过之后**的结果。
   * 空态文案要说的「已加载的 N 个里没有匹配」——这个 N 是**筛之前**的总数。
   * 用筛之后的长度去填，就是真机遇到的那句：
   *
   * ```
   * 已加载的 0 个里没有匹配「zzzznope」的     ← 假数据源明明有 12 条
   * ```
   *
   * 数字来源错了，读起来像「一条都没加载」——**比不写更糟**。
   */
  let hubScanned = $state(0);

  /** 每个源的下一页游标 —— `Record<sourceId, string | null>`（没有这个源 = 没有下一页） */
  let nextCursors = $state<Record<string, string | null>>({});
  /** 正在加载下一页（跟首次加载分开 —— 界面上是「显示更多」按钮转圈，不是整页骨架） */
  let loadingMore = $state(false);

  /**
   * ⭐ **拉已安装**（#473 / S3）—— 从真 IPC 拿，不再是 mock。
   *
   * ## 为什么「有配置文件的」要在这里算两次
   *
   * `installedVisible` 过滤掉 `configPresent: false`（煊定的：
   * 「无法开关，也不需要被用户知道」）。但 `installed` 本身保留全量 ——
   * 那是注册表的真相，调试和「为什么某个 id 不在列表里」都要能查。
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
  async function loadRegistries(): Promise<void> {
    // 并发调用共用同一个 in-flight —— `loadHub` 要等它回来才能知道有哪些源
    // （早退会让它拿着空列表当「没有源」）
    if (registriesInFlight) return registriesInFlight;
    registriesLoading = true;
    registriesError = null;
    registriesInFlight = (async () => {
      try {
        registries = await ipc.call("listMcpRegistries", {});
        registriesLoaded = true;
      } catch (e) {
        registriesError = e instanceof Error ? e.message : String(e);
        console.error("[mcp] 拉订阅源失败", e);
      } finally {
        registriesLoading = false;
        registriesInFlight = null;
      }
    })();
    return registriesInFlight;
  }

  /**
   * ⭐ 添加一个自定义订阅源（2026-12-16：订阅页改成可增删的列表）。
   *
   * ⚠️ 整份覆盖写（`saveMcpRegistries` 的契约就是全量）—— 列表很短，个位数。
   * 新源立刻参与「发现」：保存成功后重读列表 + `loadHub()`。
   * 失败会 throw（界面显示原文，不能假装保存成功）。
   */
  function openAddRegistry() {
    addRegistryOpen = true;
  }

  function closeAddRegistry() {
    addRegistryOpen = false;
  }

  async function addRegistry(name: string, url: string): Promise<string> {
    const id = nextRegistryId(registries);
    const nextList: RegistryInfo[] = [
      ...registries,
      { id, name: name.trim(), url: url.trim(), enabled: true },
    ];
    await ipc.call("saveMcpRegistries", { registries: nextList });
    await loadRegistries();
    void loadHub();
    return id;
  }

  /**
   * 删除一个自定义订阅源（内置 `builtin` 不给删 —— 界面上也没它的按钮）。
   * 删掉当前正在筛选的源时把筛选回到「全部」。
   */
  async function removeRegistry(id: string): Promise<void> {
    // i18n-exempt: 编程错误，界面走不到（内置源本来就没有删除按钮），不是展示文案
    if (id === "builtin") throw new Error("内置订阅源不能删");
    const nextList = registries.filter((r) => r.id !== id);
    await ipc.call("saveMcpRegistries", { registries: nextList });
    await loadRegistries();
    // 删掉的那个源可能正是当前筛选 ⇒ 回到「全部」（不是某个具体源）
    if (sourceFilter === id) sourceFilter = ALL_SOURCES;
    void loadHub();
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
   * 拉发现数据（第一页，带当前搜索词）。
   *
   * ## ⚠️ 这里**故意没有** `if (loading) return`
   *
   * 原来有，那是「重复点『刷新』不并发跑两遍」的写法。加上搜索之后它是 bug：
   *
   * ```
   * 输入 "post"      → 请求 A 在飞（实测 3.2~3.9 秒）
   * 输入 "postgres"  → 防抖到了 → loadHub() → loading 仍是 true → 直接 return
   * ⇒ 屏幕上永远是 "post" 的结果，输入框写着 "postgres"
   * ```
   *
   * 而且是**静默**的：不报错、不结束 loading，看起来就像「搜出来就这些」。
   *
   * 改成「同词合并 + 序号淘汰」：
   * - 同一个词还在飞 ⇒ 不重复发（保住原来「不并发跑两遍」）
   * - 不同的词 ⇒ 照发，用 `seq` 把旧响应丢掉
   */
  let loading = false;
  /** 正在飞的那个查询词（`null` = 没有请求在飞） */
  let inFlightQuery: string | null = null;
  /** 单调递增的请求序号 —— 只有**最新那次**的结果能落到 state 上 */
  let hubSeq = 0;

  async function loadHub() {
    const q = search.trim();
    if (inFlightQuery === q) return;
    const seq = ++hubSeq;
    inFlightQuery = q;
    loading = true;
    hubLoading = true;
    hubError = null;
    /*
     * ⚠️ **换了词就先清空**。
     *
     * 不清的话，请求飞行的 3~4 秒里屏幕上还是**上一个词**的卡片，
     * 而输入框已经是新词 —— 用户会以为「这些就是 postgres 的结果」。
     * 那正是「有视觉反馈，但内容和标签对不上」。
     */
    if (q !== loadedQuery) {
      hubEntries = [];
      nextCursors = {};
      hubScanned = 0;
    }
    try {
      // 订阅源列表是「数据源从哪来」的唯一来源 —— 没读过先读
      if (!registriesLoaded) await loadRegistries();
      if (seq !== hubSeq) return;
      if (registriesError) {
        // 列表读不出来 ⇒ 不能当「没有源」静默 —— 如实报
        throw new Error(registriesError);
      }
      const sources = activeSources();
      if (sources.length === 0) {
        // 没有启用中的源（用户删光了 / 全关了）—— 真的是空的
        hubEntries = [];
        nextCursors = {};
        hubScanned = 0;
        loadedQuery = q;
        return;
      }

      // 所有启用源并发拉一页；一个源挂了不让其它源的条目跟着消失
      const settled = await Promise.all(
        sources.map(async (src) => {
          try {
            const page = await src.fetch({ cursor: null, query: q });
            return { src, page, error: null as string | null };
          } catch (e) {
            return {
              src,
              page: null,
              error: e instanceof Error ? e.message : String(e),
            };
          }
        }),
      );
      // 过期响应：有条更新的请求已经发出，这份结果不能再上屏
      if (seq !== hubSeq) return;

      const ok = settled.filter((r) => r.page !== null);
      const failed = settled.filter((r) => r.page === null);

      // ⭐ 每个源各自记一次拉取结果（成功的写时间、失败的写原因）
      for (const r of ok) void markFetched(r.src.id, true);
      for (const r of failed) void markFetched(r.src.id, false, r.error ?? undefined);

      if (ok.length === 0) {
        // 全部源都挂了：保留上一次拿到的条目（同词刷新失败不该把界面清空）
        hubError = failed.map((r) => r.error ?? r.src.id).join("; ");
        loadedQuery = q;
        return;
      }

      /*
       * ⚠️ 两种搜索模式**二选一，绝不串**（逐源判断）：
       * 服务端搜完再过一遍本地筛，会把「名字命中但描述里没这个词」的全删掉。
       */
      const groups: HubEntry[][] = [];
      for (const r of ok) {
        const page = r.page!;
        groups.push(r.src.serverSearch ? page.entries : searchEntries(page.entries, q));
      }
      hubEntries = mergeEntries(groups);
      // 筛选的标签在这批数据里没了（换词 / 源变了）⇒ 回「全部」，不留死筛选
      if (tagFilter !== ALL_TAGS && !tagOptions(hubEntries).some((o) => o.tag === tagFilter)) {
        tagFilter = ALL_TAGS;
      }
      hubScanned = ok.reduce((n, r) => n + r.page!.entries.length, 0);
      const cursors: Record<string, string | null> = {};
      for (const r of ok) cursors[r.src.id] = r.page!.nextCursor;
      nextCursors = cursors;
      loadedQuery = q;

      if (failed.length > 0) {
        // 部分源失败：成功的照样上屏，失败的原文单独报
        hubError = failed.map((r) => r.error ?? r.src.id).join("; ");
      }
    } catch (e) {
      if (seq !== hubSeq) return;
      /**
       * ⚠️ 失败**不静默吞**，也不假装成空列表（那是撒谎：用户会以为「没有可装的」）。
       *
       * 同一个词的刷新失败 ⇒ 留 `hubEntries` 不动，继续显示上次拿到的。
       * 换了词的搜索失败 ⇒ 上面已经清空了，不能把旧词的结果贴到新词下面。
       */
      hubError = e instanceof Error ? e.message : String(e);
      loadedQuery = q;
    } finally {
      if (seq === hubSeq) {
        loading = false;
        inFlightQuery = null;
        hubLoading = false;
      }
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
    if (loadingMore || loading) return;
    /*
     * ⚠️ 两道守卫（翻页必须带上词、词不一致不许翻）在 `nextPageQuery` 里 ——
     * 它们是**静默错**，必须能被单测钉住，不能只活在组件里。
     */
    const sources = activeSources();
    const pend = sources
      .map((src) => {
        const req = nextPageQuery(nextCursors[src.id] ?? null, loadedQuery, search);
        return req ? { src, req } : null;
      })
      .filter((x): x is { src: HubSource; req: { cursor: string; query: string } } => x !== null);
    if (pend.length === 0) return;

    loadingMore = true;
    try {
      const settled = await Promise.all(
        pend.map(async ({ src, req }) => {
          try {
            const page = await src.fetch(req);
            return { src, page, error: null as string | null };
          } catch (e) {
            return {
              src,
              page: null,
              error: e instanceof Error ? e.message : String(e),
            };
          }
        }),
      );

      const seen = new Set(hubEntries.map((e) => e.name));
      const fresh: HubEntry[] = [];
      const cursors = { ...nextCursors };
      let scanned = hubScanned;
      for (const r of settled) {
        if (!r.page) {
          // ⚠️ 加载更多失败**不清空已加载的** —— 用户已经看到的东西不该消失
          if (r.error) hubError = r.error;
          continue;
        }
        // ⚠️ 新页里跟已加载的重名的，**保留已加载的那条**（先到先得）
        const entries = r.src.serverSearch
          ? r.page.entries
          : searchEntries(r.page.entries, loadedQuery);
        for (const e of entries) {
          if (seen.has(e.name)) continue;
          seen.add(e.name);
          fresh.push(e);
        }
        scanned += r.page.entries.length;
        cursors[r.src.id] = r.page.nextCursor;
      }
      hubEntries = [...hubEntries, ...fresh];
      hubScanned = scanned;
      nextCursors = cursors;
    } finally {
      loadingMore = false;
    }
  }

  function setView(v: McpView) {
    view = v;
    /*
     * ⭐ 切到「已安装」时重拉（对账发生在 `listMcpServers` 里，#524）。
     *
     * ## ⚠️ 为什么写在这里，不写成 `$effect`
     *
     * 原来写成 `$effect(() => { if (view === "installed") void loadInstalled() })`，
     * 它会**自激**：effect 同步调 `loadInstalled()`，而它第一件事就是读
     * `installedLoading`（那道防重入护栏）—— 这个读会被记进 effect 的依赖面；
     * 接着它又**写** `installedLoading = true` ⇒ 自己把自己标脏 ⇒ 再跑一遍。
     *
     * 真机上恰好被真实 IPC 的耗时稀释成「不停地重拉」；dev 里 `maybeDelay()`
     * 是 `Promise.resolve()`（微任务、不 yield）⇒ 变成死循环，点「已安装」
     * 整个渲染进程卡死（实测 129% CPU、CDP 不再响应）。
     *
     * 判据：**发命令的时机是「用户做了件事」，不是「某个状态变成了什么」**。
     * 放事件处理里就不存在依赖面这回事。
     */
    if (v === "installed") void loadInstalled();
  }

  /**
   * ⭐ **「在飞」那一列的轮询**（#858 补丁，2026-11-24）。
   *
   * ## 它修的是什么 —— 门槛写成了一个死结
   *
   * #925 里我写的是「有东西在飞才去拉」。可 `inFlight` 是**拉回来才知道的**：
   *
   * ```
   *   没在飞  ⇒ 不拉            （省一次 IPC）
   *           ⇒ 拿不到「现在有了」
   *           ⇒ 条件永远不成立 ⇒ 永远不拉
   * ```
   *
   * 症状是最阴的那种：**界面看上去一切正常**，因为那句提示从来没出现过。
   * 用户看到的是「没有调用在飞」，事实是「界面根本没在看」。
   * 真机上验过（2026-11-24 15:05，慢调用卡满 30 秒，那行字一次都没出现）。
   *
   * ## 判据换了
   *
   * 门槛从「有没有在飞」换成 **「有没有人在看这个视图」** ——
   * 后者界面自己就知道，不需要先拉一次才知道。
   *
   * ## 代价说清楚（不是零成本，别当它是）
   *
   * `listMcpServers` 每次都 `sync_from_disk`（#524：8 个小 toml 逐个比内容），
   * 实测 1ms。所以**只在这个视图活着的时候**每秒拉一次，切走就停。
   *
   * ## 为什么必须是「轮询」，而不是等后端推
   *
   * `oldestMs` 是**后端读的那一刻现算**的（`Instant::now() - started`）。
   * 只拉一次的话数字会冻住：「已 3 秒」两分钟后还是「已 3 秒」——
   * 一个冻住的数字比不报更糟，人会据此得出「没卡」。
   * 而后端目前**没有** MCP 的事件通道（只有 `agent:stream` / `domain:changed`）。
   *
   * `loadInstalled` 内部有 `installedLoading` 防重入：上一次没回来就跳过这一拍
   * （宁可掉一帧，也不要请求排成队）。
   *
   * @returns 停止轮询（组件卸载时调 —— 不然是个每秒醒一次、永远不死的定时器）
   */
  function startInFlightPolling(intervalMs = 1000): () => void {
    const tick = setInterval(() => {
      if (view !== "installed") return;
      void loadInstalled();
    }, intervalMs);
    return () => clearInterval(tick);
  }

  /* ══════════════════════════════════════════════════════════════
   * OAuth 授权（#1058 阶段 3a-2）
   *
   * ## 为什么状态要住 store，不住组件
   *
   * 用户展开另一个 server、或者切去发现页再回来，组件会卸载重建 ——
   * `$state` 在组件里就丢了，而**授权还在飞**。
   * 这里存着，切回来就还是「等你在浏览器完成」。
   * ══════════════════════════════════════════════════════════════ */

  /** 按 server id 存的授权状态 —— 界面上那一块的**唯一来源** */
  let authStates = $state<Record<string, McpAuthState>>({});

  /** 正在发起授权的那个 id（按钮上的转圈） */
  let authingId = $state<string | null>(null);

  /** 最近一次授权动作的错误（例如「现在没有登录入口」） */
  let authError = $state<string | null>(null);

  /**
   * ⭐ **断开之后，对方那边到底撤了没有** —— 按 server id 存。
   *
   * ## 为什么这个得单独存一份
   *
   * 断开之后 `authStates[id]` 变成 `idle`，那一块 UI 又变回一个「连接」按钮。
   * 「对方那边的授权撤没撤」这个事实**在状态机里没有位置**（它不是授权状态），
   * 但它恰恰是用户看不到的那一半。不留下来就只能静默丢掉。
   *
   * ⚠️ 什么时候清：**下一次 `beginAuth`**。不清的话，用户重新连上之后
   * 界面还在说「上次断开时对方那边没撤掉」—— 那是上辈子的消息。
   */
  let authRevocation = $state<Record<string, McpRevocation>>({});

  /**
   * 「这个地址已经交给系统浏览器过了」
   *
   * ⚠️ 按 **URL** 记，不按 id 记：重新授权会算出一个**新地址**（新 state / 新
   * code_challenge），那个必须重新开一次。按 id 记的话第二次就弹不出来了。
   */
  const openedAuthUrls = new Set<string>();

  /** 正在重连的 id（防连点） */
  let reconnectingId: string | null = null;

  function authOf(id: string): McpAuthState | null {
    return authStates[id] ?? null;
  }

  /** 上一次断开的撤销结果（没断过 / 已清 = `null`） */
  function revocationOf(id: string): McpRevocation | null {
    return authRevocation[id] ?? null;
  }

  /** 内存里正在飞的授权（要每秒问一次的那些） */
  function pendingAuthIds(): string[] {
    return Object.entries(authStates)
      .filter(([, a]) => a.state === "starting" || a.state === "pending")
      .map(([id]) => id);
  }

  /**
   * 轮询要看的 id 集合 = 在飞的 ∪ 已知要登录的。
   *
   * ⚠️ 为什么要包含「已知要登录但还没点」的那些：
   * 用户可能在**上一次会话**里就登好了（票据在盘上），而界面这一刻
   * 还没问过。不问的话它永远停在「要登录」，点进去又发现其实登了。
   *
   * 代价：`needsAuth` 的 server 很少（通常 0~2 个），一次 IPC 只读一个小 JSON。
   */
  function authWatchIds(): string[] {
    const ids = new Set(pendingAuthIds());
    for (const s of installed) {
      if (s.enabled && canConnect(s)) ids.add(s.id);
    }
    return [...ids];
  }

  /**
   * 读一次授权状态（界面轮询的就是它）。
   *
   * 三个副作用都在这一个地方，因为它们都只该发生**在状态真的变了之后**：
   *
   * | 副作用 | 触发条件 | 不做会怎样 |
   * |---|---|---|
   * | 开浏览器 | 首次拿到 `pending` 地址 | 用户看到「授权中」但什么也没弹开 |
   * | 重连 | 票刚从无到有 | 「已连接」+ 工具取不到（两个都对，合起来像坏了）|
   * | （失败） | 拉不到就**不写** | 拿「拉不到」冒充「没票」|
   */
  async function refreshAuth(id: string): Promise<McpAuthState | null> {
    const prev = authStates[id] ?? null;
    let next: McpAuthState;
    try {
      next = await ipc.call("mcpAuthStatus", { id });
    } catch (e) {
      /*
       * ⚠️ **不写进 authStates**。
       *
       * 拉不到 ≠ 没票。写一个 `idle` 进去就是在说「这个 server 没登录过」——
       * 那是编事实，而用户会据此重登一趟。保持上一次的值（可能是 null = 不知道）。
       */
      console.error("[mcp] 读授权状态失败（保持旧值，不当成没票）", { id, error: e });
      return null;
    }
    authStates = { ...authStates, [id]: next };

    // ① 拿到地址 ⇒ 交给**系统浏览器**（用户的登录态在那里，我们代理不了）
    if (next.state === "pending" && !openedAuthUrls.has(next.authUrl)) {
      openedAuthUrls.add(next.authUrl);
      try {
        await ipc.call("openWithDefault", { path: next.authUrl });
      } catch (e) {
        /*
         * ⚠️ 开不了**不算授权失败** —— 地址还留在界面上，用户能复制到浏览器。
         * 所以这里只落日志，不改状态。
         */
        console.error("[mcp] 打开浏览器失败（地址仍在界面上可复制）", { id, error: e });
      }
    }

    // ② 票刚从无到有 ⇒ 重连一次（让工具真的出来）
    if (shouldReconnect(prev, next)) void reconnectAfterAuth(id);

    return next;
  }

  /**
   * 拿到票之后重连 —— **必须用 `mcpRestartServer`，不能用 `startMcpServer`**。
   *
   * ⚠️ `startMcpServer` 对 `Ready` 的 server 直接短路（幂等），
   * 而要登录的 server **恰好就是 `Ready`** ⇒ 它会返回成功、什么都不做。
   * 详见 `contract.ts` 里 `mcpRestartServer` 那段注释。
   */
  async function reconnectAfterAuth(id: string) {
    if (reconnectingId === id) return;
    reconnectingId = id;
    try {
      const updated = await ipc.call("mcpRestartServer", { id });
      installed = installed.map((s) => (s.id === id ? updated : s));
    } catch (e) {
      installedError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 拿到票后重连失败", { id, error: e });
      await loadInstalled();
    } finally {
      reconnectingId = null;
    }
  }

  /**
   * **把授权地址再交给系统浏览器一次**（用户把那个标签页关了 / 想换个浏览器）。
   *
   * ⚠️ 它与 `refreshAuth` 里那个自动开的分工：
   * 那个是「首次拿到地址时开一次」（按 URL 去重）；这个是**人明确要求**的，
   * 所以不去重 —— 用户点三次就开三次，那是他要的。
   */
  async function reopenAuth(url: string) {
    try {
      await ipc.call("openWithDefault", { path: url });
    } catch (e) {
      console.error("[mcp] 重新打开授权页失败（地址还在界面上）", { error: e });
    }
  }

  /** ⭐ **点「连接」** —— 发起一次授权（立刻返回，不等用户）。 */
  async function beginAuth(id: string) {
    if (authingId) return; // 防连点（后端幂等，但没必要白请求）
    authingId = id;
    authError = null;
    // ⚠️ 清掉上一次断开的遗留消息 —— 用户已经重新发起了，那话说的是上辈子。
    if (authRevocation[id]) {
      const { [id]: _gone, ...rest } = authRevocation;
      authRevocation = rest;
    }
    try {
      await ipc.call("mcpBeginAuth", { id });
      /*
       * ⚠️⚠️ **`begin` 的返回值不往 `authStates` 里写**（快通道实测抓到的 bug）。
       *
       * 写了会怎样：`refreshAuth` 里 `prev` 读到的就是刚写进去的那个值 ——
       * 于是「从无到有」这个**边沿被抹掉**，`shouldReconnect` 返回 false，
       * **重连不发生**。界面于是显示「已连接」+「工具取不到」——
       * 两个都对，合起来像坏了。
       *
       * 更普适的理由：`authStates` 的**写入只能有一个出口**（`refreshAuth`）。
       * 两个出口迟早不一致（#1219 那单就是这么来的）。
       * 代价是 `begin` 这次返回值丢掉、多一次读盘（1ms）—— 值得。
       */
      await refreshAuth(id);
    } catch (e) {
      authError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 发起授权失败", { id, error: e });
      /*
       * ⚠️ 失败时**不编一个 `failed` 状态** ——
       * 这个错误是「我们调不动后端」（例如注册表里没这个 id、拿不到登录入口），
       * 不是「授权断在哪一步」。两者混了的话，界面上会出现一个
       * 「重新授权」按钮，而它点下去永远一样。
       */
    } finally {
      authingId = null;
    }
  }

  /** ⭐ **点「断开」** —— 删掉落盘的那张票，并尽力撤销对方的授权。 */
  async function disconnectAuth(id: string) {
    if (authingId) return;
    authingId = id;
    authError = null;
    try {
      const outcome = await ipc.call("mcpDisconnectAuth", { id });
      /*
       * ⚠️ 把「对方那边撤了没」留下来 —— 它是这一次动作里**唯一用户看不见**的
       * 那一半。存进状态机的话会变成第六种状态（它不是授权状态），所以单独存。
       */
      authRevocation = { ...authRevocation, [id]: outcome.revocation };
      // 票删了，但那条连接内存里还握着旧 token ⇒ 重连一次让它真的失效
      await reconnectAfterAuth(id);
      await refreshAuth(id);
    } catch (e) {
      authError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 断开失败", { id, error: e });
    } finally {
      authingId = null;
    }
  }

  /**
   * ⭐⭐ **点「取消」** —— 停掉一条在飞的授权。
   *
   * ## ⚠️ 为什么不能只在前端「隐藏」那一块
   *
   * 隐藏它不会让后台停下来：端口还占着、线程还在等回调（最多 5 分钟），
   * 而用户下次点「连接」会看到一个新的地址 —— 旧那条回调一旦真来了，
   * 它会往盘上写一张**你不知道存在**的票。
   *
   * ## ✅ 取消之后界面靠轮询自己回到「要登录」
   *
   * 这里不手写 `authStates[id] = {state:"idle"}` —— 写入只有 `refreshAuth`
   * 一个出口（快通道抓到的那个 bug 就是因为开了第二个出口）。
   */
  async function cancelAuth(id: string) {
    if (authingId) return;
    authingId = id;
    authError = null;
    try {
      const outcome = await ipc.call("mcpCancelAuth", { id });
      if (outcome.kind === "internal") {
        // ⚠️ 我们自己的状态坏了 —— 不许静默当成「本来就没在跑」。
        authError = outcome.detail;
      }
      await refreshAuth(id);
    } catch (e) {
      authError = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 取消授权失败", { id, error: e });
    } finally {
      authingId = null;
    }
  }

  /**
   * **授权状态的轮询** —— 只在面板活着且这个视图在的时候转。
   *
   * ⚠️ 跟 `inFlight` 那条同一个纪律：定时器必须由组件用返回值清掉，
   * 不然是个每秒醒一次、永远不死的定时器。
   * ⚠️ 不要改成 `$effect` —— 那会自激（读 `authStates` 又写它）。
   */
  function startAuthPolling(intervalMs = 1000): () => void {
    const tick = setInterval(() => {
      if (view !== "installed") return;
      for (const id of authWatchIds()) void refreshAuth(id);
    }, intervalMs);
    return () => clearInterval(tick);
  }

  /**
   * 搜索防抖 —— 官方 registry 一次请求 **76.7 KB / 3.2~3.9 秒**（2026-11-21 实测 3 次）。
   *
   * 不防抖的话打 `postgres` 是 8 次请求 ≈ 600 KB、接近 30 秒的网络占用，
   * 而且前 7 次的结果全都要被丢掉。
   *
   * ⚠️ 300ms 不是拍的：100~200 太短（连续打字仍会连发），
   * 500 以上能感觉到「停手之后愣一下才出结果」。
   */
  const SEARCH_DEBOUNCE_MS = 300;
  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  function setSearch(q: string) {
    search = q;
    if (searchTimer !== null) clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      searchTimer = null;
      void loadHub();
    }, SEARCH_DEBOUNCE_MS);
  }

  function setSourceFilter(s: string) {
    sourceFilter = s;
  }

  function setInstallFilter(k: string) {
    installFilter = k;
  }

  function setTagFilter(t: string) {
    tagFilter = t;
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

  /**
   * ⭐ 装完之后「带用户去看刚装的那个」（安装流程顺畅化）。
   *
   * 两件事一起做，缺一件都不算「定位到」：
   * - 切到「已安装」视图（`setView` 里会重拉一次，拿到刚写的那条）；
   * - 把它那一行展开 —— 需要登录的 server，连接按钮就在展开区里（`AuthBlock`），
   *   不展开的话用户只看到一行，还是不知道下一步点哪。
   *
   * ⚠️ 不动 `detailTarget`：如果用户是从产品页点的安装，装完回到的是「已安装」列表；
   * `detailTarget` 留着不影响（视图已不在 hub），但清掉它会让「返回」偷偷改变行为，
   * 所以这里不碰。
   */
  function revealInstalled(id: string) {
    expandedId = id;
    setView("installed");
  }

  /** ⭐ 从发现页某张卡片下钻进产品页（不弹框） */
  function openDetail(entry: HubEntry) {
    detailTarget = entry;
  }

  /** 产品页返回发现页 —— 只清下钻目标，搜索/筛选/滚动一概不动 */
  function closeDetail() {
    detailTarget = null;
  }

  /** 从发现页某张卡片打开（带着 registry 数据预填） */
  function openInstall(entry: HubEntry) {
    installTarget = { kind: "hub", entry };
  }

  /**
   * 打开**空白表单** —— registry 里没有的东西（自己写的 / 内网的 / 本地网关）。
   *
   * 这个入口是 #808 的全部意义：这台机器上 8 个 server 一个都不在 registry 里，
   * 而在此之前的唯一装法是手写 `~/.legion/mcp/*.toml`。
   */
  function openCustomInstall() {
    installTarget = { kind: "custom" };
  }

  /**
   * ⭐ **从 `legion://` 深链打开安装对话框（预填）**（2026-12-22）。
   *
   * - 切回 hub 视图、清掉下钻目标：用户点了一条链接，看到的应该是「发现页 + 安装对话框」
   *   （停在产品页底下会看不见对话框从哪儿冒出来）。
   * - ⚠️ **不调 `install()`**：只设 `installTarget`，提交按钮仍在用户手里。
   */
  function openInstallFromLink(draft: McpInstallDraft) {
    detailTarget = null;
    setView("hub");
    installTarget = { kind: "link", draft };
  }

  function closeInstall() {
    installTarget = null;
  }

  /**
   * ⭐⭐ **装一个 server**（#798）—— 唯一一处调 `installMcpServer` 的地方。
   *
   * ## 为什么返结果对象而不抛
   *
   * 弹层要把错误**显示在里面**（用户填的东西不能丢，见弹层里那条「刻意不回滚」）。
   * 抛异常就得在组件里 try/catch + 自己存一份错误状态，而 store 已经有一份了。
   *
   * ## ⚠️ 失败时**磁盘上可能已经有文件了**
   *
   * 写盘成功、握手失败的场合（`InstallError::Handshake`），Rust 那边把路径
   * 写进了错误文案 —— 直接展示，不自己编。「文件在哪」是用户唯一能去修的东西。
   *
   * ## 成功后要重拉已安装
   *
   * 不重拉的话，装完切到「已安装」看不见它 —— 而弹层里刚说「已装好」。
   * 那是「界面说的和实际不一样」，比不提示更糟。
   */
  async function install(
    req: McpInstallRequest,
  ): Promise<{ ok: true; result: McpInstallResult } | { ok: false; error: string }> {
    try {
      const result = await ipc.call("installMcpServer", { req });
      // ⚠️ 不 await 也能看到，但 await 了才算「装完就能看到」——
      //    弹层关掉之前列表已经对了。
      await loadInstalled();
      return { ok: true, result };
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 装 server 失败", e);
      return { ok: false, error };
    }
  }

  /**
   * ⭐ 打开「设置」—— 用**已有的那条** server 填表（字段从磁盘读，见 `readConfig`）。
   *
   * ⚠️ 这里只设一个 target，**不读文件**：读文件要 await，而 store 的函数
   * 一旦是 async，「打开弹层」就可能先渲染一个空表单再填进去 ——
   * 那一瞬间用户看到的是「我的配置呢？」，还可能手快点下保存把空值写回去。
   * ⇒ 由对话框自己 await 并在加载期间显示占位（见 `InstallDialog` 的 `loading`）。
   */
  /**
   * 删除确认里的那条（`null` = 没打开确认框）。
   *
   * ⚠️ 删除**必须二次确认**：它跟 disable 的代价不一样 —— disabled 是
   * 「这台机器先不跑」，删是「文件进回收站、注册表摘掉、agent 手里的挂载也没了」。
   * 一键就删的话，误触的代价是去 `~/.legion/trash/` 里捞。
   */
  let removeTarget = $state<McpServerView | null>(null);
  /** 正在删（防重复点击） */
  let removing = $state(false);

  function askRemove(server: McpServerView) {
    removeTarget = server;
    removing = false;
  }

  function cancelRemove() {
    removeTarget = null;
    removing = false;
  }

  /**
   * ⭐⭐ **删一个 server** —— 唯一一处调 `removeMcpServer` 的地方。
   *
   * 跟 `install` / `update` 一样返回结果对象：错误要显示在确认框里
   * （用户能看见「删到哪一步失败了」），而不是抛到一个没人接的地方。
   *
   * ⚠️ 成功后要**重拉列表**：不重拉的话，弹层说删好了，
   * 而它后面那一行还在 —— 那是「界面说的和实际不一样」。
   */
  async function remove(
    id: string,
  ): Promise<{ ok: true; result: McpRemoved } | { ok: false; error: string }> {
    removing = true;
    try {
      const result = await ipc.call("removeMcpServer", { id });
      await loadInstalled();
      removeTarget = null;
      return { ok: true, result };
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 删 server 失败", id, e);
      return { ok: false, error };
    } finally {
      removing = false;
    }
  }

  function openEdit(server: McpServerView) {
    installTarget = { kind: "edit", server };
  }

  /**
   * ⭐⭐ **读一份配置的磁盘原样**（`${secret:x}` 不展开）。
   *
   * ⚠️⚠️ 编辑表单**只能**用它填。用 `installed` 里那份（`McpServerView`）填的话，
   * `env` 根本不存在 —— 用户改个名字保存，原来那行
   * `GITEA_ACCESS_TOKEN = "${secret:gitea}"` 就没了。
   *
   * 返回 `null` 表示读不到（运行时注册的 server / 文件被删了），
   * 那时对话框应当**不给填**，而不是给一张空表让人保存。
   */
  async function readConfig(id: string): Promise<McpConfigView | string> {
    try {
      return await ipc.call("readMcpServerConfig", { id });
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 读配置失败", id, e);
      return error;
    }
  }

  /**
   * ⭐⭐ **保存编辑**（写盘 → 注册 → 握手）—— 唯一一处调 `updateMcpServer` 的地方。
   *
   * 跟 `install` 同样的取舍：返回结果对象而不抛，让弹层把错误显示在里面
   * （用户填的东西不能丢）。成功后重拉列表 —— 不重拉的话弹层说「已保存」，
   * 而它后面那一行还是旧名字。
   */
  async function update(
    req: McpUpdateRequest,
  ): Promise<{ ok: true; result: McpInstallResult } | { ok: false; error: string }> {
    try {
      const result = await ipc.call("updateMcpServer", { req });
      await loadInstalled();
      return { ok: true, result };
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      console.error("[mcp] 保存配置失败", e);
      return { ok: false, error };
    }
  }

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
    /**
     * ⭐ **发现页真看见的那些** —— 来源筛选 + 安装方式筛选之后。
     *
     * 2026-12-17：筛选链从 HubView 提到这里 —— 内容头左侧「发现 · N 个」
     * 和卡片网格要的是同一个数，两处各写一遍迟早不一致。
     *
     * ⚠️ 顺序有含义：**先筛来源，再筛形态**（`counts` 看的是原始集合，不受影响）。
     */
    get hubVisible() {
      return filterByTag(
        filterByInstall(filterBySource(hubEntries, sourceFilter), installFilter),
        tagFilter,
      );
    },
    get hubLoading() {
      return hubLoading;
    },
    get hubError() {
      return hubError;
    },
    get nextCursor() {
      // 任一源还有下一页就显示「显示更多」（UI 只看有没有更多）
      return Object.values(nextCursors).find((c) => c != null) ?? null;
    },
    get loadingMore() {
      return loadingMore;
    },
    get search() {
      return search;
    },
    /** ⭐ 当前列表对应的搜索词（不是输入框里那个）—— 界面用它判断「这批是不是新词的结果」 */
    get loadedQuery() {
      return loadedQuery;
    },
    /** ⭐ 源交回来的总条数（本地兜底筛选**之前**）—— 空态文案用它，不用 `hubEntries.length` */
    get hubScanned() {
      return hubScanned;
    },
    /**
     * ⭐ 启用的源是否**都**支持服务端搜索 —— 决定空态文案的口径。
     * 混合（有的支持有的不支持）时按「本地兜底」说：至少有一个源是本地筛的。
     */
    get serverSearch() {
      const sources = activeSources();
      return sources.length > 0 && sources.every((s) => s.serverSearch === true);
    },
    get sourceFilter() {
      return sourceFilter;
    },
    get installFilter() {
      return installFilter;
    },
    get tagFilter() {
      return tagFilter;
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
    get authingId() {
      return authingId;
    },
    get authError() {
      return authError;
    },
    get registries() {
      return registries;
    },
    get addRegistryOpen() {
      return addRegistryOpen;
    },
    /**
     * ⭐ **用户看得到的那几条** —— 排除内置源 `builtin`（dgc 自营 registry）。
     *
     * 煊 2026-12-16：「精选」隐藏了，不需要被用户看到。
     * ⇒ 订阅页只列自定义源；tab 计数也只数它们。
     * `registries` 本身仍含 `builtin` —— 发现页要靠它实例化 source。
     */
    get customRegistries() {
      return registries.filter((r) => r.id !== "builtin");
    },
    /**
     * 发现页「来源」筛选（chip 带）要列的源（启用的那几个）。
     *
     * - 内置源 `builtin` 排第一（界面上显示「默认」）；
     * - 其后是用户自加的源，显示用户自己起的名字。
     *
     * ⚠️ 从**订阅源列表**扫，不从 `hubEntries` 的 `source` 反推：某个源拉失败时
     * 它一条条目都没有，从条目反推会让它整行消失。
     * （2026-12-17 方案 B 之前它是一条 168px 左侧竖栏；现在只是搜索框下的一排 chip，
     * 但「从源列表扫」这条规则不变。）
     */
    get sourceOptions() {
      return [...enabledRegistries()].sort(
        (a, b) => Number(b.id === DEFAULT_SOURCE) - Number(a.id === DEFAULT_SOURCE),
      );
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
    get detailTarget() {
      return detailTarget;
    },
    get installTarget() {
      return installTarget;
    },
    get removeTarget() {
      return removeTarget;
    },
    get removing() {
      return removing;
    },
    loadHub,
    loadMore,
    loadInstalled,
    loadAgents,
    loadRegistries,
    openAddRegistry,
    closeAddRegistry,
    addRegistry,
    removeRegistry,
    setEnabled,
    setView,
    startInFlightPolling,
    startAuthPolling,
    authOf,
    revocationOf,
    refreshAuth,
    beginAuth,
    cancelAuth,
    disconnectAuth,
    reopenAuth,
    setSearch,
    setSourceFilter,
    setInstallFilter,
    setTagFilter,
    agentOf,
    toggleExpanded,
    revealInstalled,
    openDetail,
    closeDetail,
    openInstall,
    openCustomInstall,
    openInstallFromLink,
    closeInstall,
    install,
    openEdit,
    readConfig,
    update,
    askRemove,
    cancelRemove,
    remove,
  };
}

/**
 * ⚠️ 工厂也导出（`store-polling.test.ts` 用它造隔离实例）。
 *
 * 真界面用的是下面那个单例；测试不能共用单例 —— 一个用例改了 `view`，
 * 下一个用例就带着上一个的状态跑（那种测试绿了也不作数）。
 */
export { createMcpStore };

export const mcpStore = createMcpStore();
