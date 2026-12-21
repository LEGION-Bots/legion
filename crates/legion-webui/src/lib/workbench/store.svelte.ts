/**
 * 工作台 store —— **薄**：只把纯函数（`.ts`）接到 `$state` 上。
 *
 * 按 AGENTS.md §2.3：
 *   - 状态转移逻辑 → `model.ts`（纯函数，vitest 覆盖）
 *   - 本文件        → 只持有 `$state` + 暴露动作，**不含业务规则**
 *   - 组件          → 从本 store 读，只渲染
 *
 * 用 `.svelte.ts` 是因为 runes 在普通 `.ts` 里无效（Svelte 5 硬约束）。
 *
 * ## ⭐ 心智模型（2026-10-16 煊）
 *
 * **这一套动作就是 `mcp manager` 的 `enable` 开关**：
 *   `openTab`  = 打开工作台 = 注册给这个会话
 *   `closeTab` = 关掉      = `disable`（**软收回**，历史留着）
 *
 * ⚠️ **每个 agent 各一套 tab**（`Record<agentId, ...>`）——
 * 因为工作台实例属于会话，切会话要看到各自的那套。
 */

import { ipc } from "$lib/ipc";
import type { DiscoveredAgent, GrowthInfo } from "$lib/ipc/contract";
// ⭐ 启动时「先总管、否则第一个」的判定（#1111）—— 纯函数，在 `agent/chief.svelte.ts`
// ⭐ 还有 `getChiefStore()` —— `loadAgents()` 末尾要重读总管快照（#1605）
import { getChiefStore, pickInitialAgentId } from "$lib/agent/chief.svelte";
import {
  appIdOfTarget,
  attachmentDelta,
  blankTab,
  BROWSER_CAST_APP_ID,
  closeTabById as closeTabByIdPure,
  deriveView,
  findAppTab,
  openAppInTab as openAppInTabPure,
  openCandidates,
  openDocInTabs,
  toAgent,
  type Agent,
  type Tab,
  type TabId,
  type UiState,
  type Workbench,
} from "./model";
import { WORKBENCHES } from "./fixtures";
import { catalogOf, launcherCatalogOf, mcpToolLaunchers, type ToolLauncherGroup } from "./catalog";
import { mcpStore } from "$lib/mcp/store.svelte";
import type { McpServerView } from "$lib/ipc/contract";
import {
  WORKBENCH_OPEN_DEFAULT,
  ipcPanePrefStorage,
  parseWorkbenchOpen,
  type PanePrefStorage,
} from "./pane-prefs";

/**
 * @param panePref 右栏开合偏好的存取。默认走 `~/.legion/preferences.json`；
 *                 单测注入 `memoryPanePrefStorage()`（**只为可测**，别在生产代码里传别的）。
 * @param servers 已安装 MCP server 的只读来源。默认 `mcpStore.installed`（单源：
 *                安装 / 卸载 / 启动 / 停止后，目录靠它自动跟着变）；单测可注入固定数组。
 */
export function createWorkbenchStore(
  panePref: PanePrefStorage = ipcPanePrefStorage(),
  servers: () => McpServerView[] = () => mcpStore.installed,
) {
  // ---- 原始状态 ----
  /**
   * ⭐ **真实的 agent 列表** —— 从 `~/.legion/profiles/` 扫出来的。
   *
   * ⚠️ 2026-10-24 之前这里是 `AGENTS`（fixtures 里写死的 3 个假 agent：
   * 阿呆 / er / **小月**）。但真实 profiles 目录里**只有 adai 和 er** ——
   * 也就是说界面在**编一个不存在的伙伴**。
   *
   * ⇒ 现在改成启动时 `loadAgents()` 真扫。
   *
   * 初始是**空数组**（还没扫）；`deriveView` 会返回 `agent: null`，
   * 界面显示空态而不是崩掉。
   */
  let agents = $state<Agent[]>([]);
  /**
   * ⭐ **扫描到的原始 profile**（`DiscoveredAgent`）—— 列表的**唯一事实源**。
   *
   * ⚠️ 为什么留两份而不是只留 `agents`：
   * `Agent` 是「左栏要显示的那一行」（裁掉了 personality / nickname），
   * 而设置里的「伙伴」要显示个性底色 ⇒ 它需要**原始形状**。
   *
   * ⭐ 但**只有一份数据**（都由 `loadAgents()` 填），
   * ⇒ `agents` 是 `profiles` 的**派生**，不是另一次 IPC。
   *
   * 2026-10-25 踩过：`PartnersSection` 自己又调了一次 `listAgents`，
   * 结果创建完只刷新了自己那份，**左栏还是旧的**
   * （「一个值两个事实源就是错」的现场版）。
   */
  let profiles = $state<DiscoveredAgent[]>([]);
  /** profiles 根目录 —— 显示出来，方便人确认「它在看哪儿」 */
  let profilesRoot = $state<string>("");
  /** 扫完了没（区分「还在扫」和「扫出来是空的」） */
  let agentsLoaded = $state(false);
  /** 扫失败的原因（为空 = 没失败） */
  let agentsError = $state<string>("");

  /**
   * ⭐ **每个 agent 的成长状态**（issue #443 开、#528 改成 GrowthInfo）——
   * 「等级 / 经验条」的数据。
   *
   * `Record<id, GrowthInfo>`，**没这个 key / 值是 null = 不知道**
   * （还没 create / 读失败）。
   *
   * ⚠️ 为什么不塞进 `agents` 数组里：它是**另一个数据源**
   * （代理体在 Rust 侧的 host 里，不在 profile 目录），而且**会变**
   * （agent 聊一轮就多几条）。塞进去就要想办法「让列表重新渲染」。
   * 而 `Record` 是纯查找，组件读 `growthOf(id)` 就行。
   *
   * ⚠️ 也不写进 `DiscoveredAgent` 契约 —— 那是「扫目录能得到的东西」，
   * 条数扫不出来（要开 redb，有文件锁）。
   */
  let growth = $state<Record<string, GrowthInfo | null>>({});

  let activeAgentId = $state<string>("");

  /**
   * 右栏展开？
   *
   * ⚠️ **默认收起**（#1291，煊 2026-11-30）。改之前是写死的 `true` ——
   *    「一启动右栏就展开」从来没经用户同意，只是那个字面量的副作用。
   *
   * 偏好从 `preferences.json` 异步读回来（[`loadPanePref`]）。读到之前保持默认收起，
   * 由 `App.svelte` 的档位 effect 在偏好就位后统一应用 —— 否则这里直接赋值会绕开
   * 「中小档是抽屉、别替用户撑在聊天上」那条判据。
   */
  let wbOpen = $state(WORKBENCH_OPEN_DEFAULT);

  /**
   * 用户的偏好（读盘结果）。`ready=false` = 还没读到 —— **别据此做决定**。
   *
   * ⚠️ 它跟 [`wbOpen`] **不是一回事**：那个是「现在开没开」，这个是
   *    「这人喜欢开还是关」。降级收起、自动展开都会改前者，不该改后者。
   */
  let paneWantOpen = $state(WORKBENCH_OPEN_DEFAULT);
  let panePrefReady = $state(false);

  /**
   * ⭐ **每个会话开着的 tab**（2026-11-22 起是 `Tab[]`，不是 `string[]`）：
   * tab 有自己的泊位 id，pin 就在 tab 上。详见 `model.ts` 文件头。
   *
   * ⚠️ 用**不可变更新**（每次都换新对象）—— 避开「$effect 里读写同一个 $state」那个坑
   */
  let tabs = $state<Record<string, Tab[]>>({});
  let activeTabByAgent = $state<Record<string, TabId | null>>({});

  /**
   * tab 泊位 id 的生成器。
   *
   * ⚠️ 放 store（不是 model）：纯函数模块不该藏可变状态。
   * ⚠️ 只需要**一个 store 生命周期内**唯一 —— 重启后 tab 本来就不持久化。
   */
  let tabSeq = 0;
  const newTabId = (): TabId => `tab-${++tabSeq}`;

  /** 当前会话的 tab（快照） */
  const tabsOfActive = (): Tab[] => tabs[activeAgentId] ?? [];

  // ---- 推导（全部来自 model.ts，不是在这里算的）----
  const ui = $derived<UiState>({
    activeAgentId,
    wbOpen,
    tabs,
    activeTabByAgent,
  });
  /**
   * ⭐ 工作台目录（阶段 1：不再只读 `WORKBENCHES` 常量）。
   *
   * = 内建平台 app + 从已安装 server 的 `tools[].uiResource` 发现的 MCP App。
   * **唯一一份**：`view` / `workbenches` / `candidates` / `syncMCP` 都读它。
   * 源是 `mcpStore.installed`（`listMcpServers` 的结果）⇒ 装 / 卸 / 开关后自动变。
   */
  const catalog = $derived<Workbench[]>(catalogOf(WORKBENCHES, servers()));
  /**
   * ⭐ **启动台入口**（#1681）—— 右栏启动台（`LaunchPad`）只列这一份：
   * 内建 app + 声明了 `entrypoints` 的 MCP App。
   *
   * ⚠️ 只给启动台吃，**不参与** `view` / `syncMCP` / `candidates`：
   *    那些必须看全量 app 定义（`catalog`）—— 没声明 entrypoints 的 UI 工具
   *    agent 调它时右栏照旧要打开 View。
   */
  const launcher = $derived<Workbench[]>(launcherCatalogOf(WORKBENCHES, servers()));
  /**
   * ⭐ **工具启动器**（#1701）—— 没有 entrypoints、但 agent 调得动的 UI 工具，按 server 归组。
   *
   * 跟 `launcher` 是两个东西：`launcher` 是「能直接点开的入口」（点了开 tab），
   * 这个是「让伙伴代你调的入口」（点了弹 dialog + 发 prompt）。
   * 源同样是 `servers()`（`mcpStore.installed`）⇒ 装 / 卸 / 开关 / 就绪后自动跟着变。
   */
  const toolLaunchers = $derived<ToolLauncherGroup[]>(mcpToolLaunchers(servers()));
  const view = $derived(deriveView(ui, agents, catalog));

  const nameOf = (id: string) => agents.find((a) => a.id === id)?.name ?? id;

  /**
   * agentId → 头像主色（`#rrggbb`）。`undefined` = **没设过**。
   *
   * ⚠️ 跟 `nameOf` 同一个口子：**只读不编**。没设过头像色的老 profile 返回
   *    `undefined`，调用方（待看那条的色点）用它自己的默认色 —— 不在这里
   *    造一个假颜色，那跟编一个「离线」状态同族。
   */
  const colorOf = (id: string) =>
    agents.find((a) => a.id === id)?.avatarSpec?.color;

  // ---- 动作（组件只调这些）----

  /**
   * ⭐ **真扫 profiles 目录**，拿真实 agent 列表。
   *
   * 调用时机：`App.svelte` 的 `onMount`（一次）。
   *
   * # 失败怎么办
   *
   * **不兜底造假数据** —— 记下错误，让界面显示「扫不出来：<原因>」。
   * （判据：假数据比空界面危险，用户会以为那就是真实情况。）
   *
   * # `preferId` 是干什么的（issue #1111）
   *
   * 启动时要**默认进总管的会话**，但「谁是总管」是**另一个**异步源
   * （`orgGet`）。两个都回来了才知道该选谁 ⇒ 由调用方先拿到总管再传进来。
   *
   * ⚠️ 它**只在本函数自己要做自动选中时**才起作用（`stillThere` 为假）。
   * 用户已经手动选过别人时，这里不会把他拽走 —— 自动选中永远抢不过人的点击。
   *
   * ⚠️ 传进来的 id 还要再校一遍「在不在 `agents` 里」：
   * 那是**两个快照**，中间有窗口（后端删了人、这边列表还是旧的）。
   * 校一次是 O(n)，选一个不存在的 id 会让会话区全空 —— 看起来像应用坏了。
   *
   * ⚠️ 其余调用点（`PartnersSection` 改完资料刷新、单测）**不传**它，
   * 行为跟改之前逐字一致（默认 `null`）。
   */
  async function loadAgents(preferId: string | null = null) {
    try {
      const r = await ipc.call("listAgents", {});
      profilesRoot = r.root;
      // ⭐ 先存原始形状，再派生给左栏 —— **一次 IPC，两处都用它**
      profiles = r.agents;
      agents = profiles.map(toAgent);
      agentsLoaded = true;

      // 选谁（如果还没选过，或者选中的那个已经不存在了）
      const stillThere = agents.some((a) => a.id === activeAgentId);
      if (!stillThere) {
        // ⭐ 总管优先，否则第一个（#1111）。判定在 `primary-store` 的
        //    `pickInitialAgentId` 里，不在这里重写一遍。
        activeAgentId = pickInitialAgentId(agents, preferId);
        // ⚠️ 这里**也要上报** —— 它是「自动选中」，没走 `selectAgent`。
        //
        // 漏了它的后果：应用启动后平台一直以为「用户没在看任何 agent」
        // ⇒ 第一个 agent 会收到 `Elsewhere`（以为用户在看别人）⇒ 它不说话了。
        // 状态"看起来有"、功能"实际上错"，而且很难查。
        reportActiveAgent(activeAgentId);
      }

      // ⭐⭐ 名单变了 ⇒ **总管快照也重读**（#1605）
      //
      // ## ⚠️ 这里原来没有 —— 「全新安装建完第一个 agent，皇冠不亮」就是这么来的
      //
      // `org.toml` 的 `chief_of_staff` 会被后端**跟名单同时**改掉（两处）：
      // - 建 agent：组织还 vacant ⇒ 新来的顶上（`ensure_chief_after_create`）
      // - 删 agent：删掉的就是总管 ⇒ 那位清空（`forget_agent_in_org`）
      //
      // 而 `chief` store 的快照全仓只在 `App.svelte` onMount 里读过一次；
      // 界面侧建/删之后只有 `wb.loadAgents()`，没人再读 `org.toml`
      // ⇒ 快照一直停在启动那一瞬的 `vacant` ⇒ `chief.id === null`
      // ⇒ `chiefAgent` 为 null ⇒ 「总协调」组整块不渲染、人留在「伙伴」组里。
      //
      // ## 为什么挂在这里，而不是各个调用点各自补一次
      //
      // `loadAgents()` 是「伙伴名单」的**唯一重读口**：启动、
      // `domain:changed(agents)`（工具侧建 agent 那条路）、`PartnersSection`
      // 的建/删/改 —— 全走它。挂在调用点上就等于每加一个入口都要记得再补一行
      // （这次就是这么漏的）。
      //
      // ⚠️ 顺序：后端在 `create_agent` / `delete_agent` 返回**之前**就写完了
      //    `org.toml`，所以这里 listAgents 之后的这次读一定看得到新总管。
      // ⚠️ `chief.load()` **永不 reject**（失败只记 `chief.error`）—— 总管读不到
      //    不该让名单也变成加载失败。
      await getChiefStore().load();
    } catch (e) {
      // ⚠️ 明确记下来（不是静默吞掉）—— 界面会显示它
      agentsError = e instanceof Error ? e.message : String(e);
      agentsLoaded = true;
    }
  }

  /**
   * ⭐ **拉每个 agent 的记忆条数**（issue #443）—— 等级的数据源。
   *
   * # 调用时机（顺序是硬要求）
   *
   * `loadAgents()` 之后 → `prewarmAll()` 之后 → `loadGrowth()`。
   * 因为 `agentGrowth` 只返回**本进程 create 过的** agent ——
   * 没 create 的没有 Entry，也就没有「实例里那个查询面」。
   *
   * # 失败不致命
   *
   * 拉不到就拉不到，等级不显示而已 —— **不能拖垮首屏**（那是整个应用）。
   * 所以这里是静默失败 + 保留旧值（`growth` 不清空）。
   *
   * ⚠️ 不编造数据（比如失败就写 0）—— 那会让界面显示「大家都没记忆」。
   */
  async function loadGrowth() {
    try {
      const rows = await ipc.call("agentGrowth", {});
      const next: Record<string, GrowthInfo | null> = {};
      for (const r of rows) next[r.id] = r.growth;
      growth = next;
    } catch (e) {
      // 静默：等级是锦上添花，不该因为它报错刷屏 / 挡首屏
      console.warn("[legion] 拉成长数据失败（等级不显示）：", e);
    }
  }

  /**
   * ⭐ **读某个 agent 的成长状态**（`null` = 不知道）。
   *
   * ## ⚠️ 为什么要这个访问器，而不是让组件自己 `growth[id]`
   *
   * 形状从 `number` 变成 `GrowthInfo` 后，读它的地方有 6+ 处。
   * 让每处自己去挖 `growth[id]?.level` / `?.nextFloor` 的话：
   *
   * · 每个组件都要重复一遍「undefined 和 null 都是不知道」这个判断
   * · 以后再加字段（比如成就）又要改一圈
   *
   * ⇒ 读的语义只在这一处定义。组件说「给我这个 agent 的成长」就行。
   */
  function growthOf(id: string): GrowthInfo | null {
    return growth[id] ?? null;
  }

  /**
   * ⭐ **预创建全部 agent**（issue #443 修回归）—— 启动时调一次。
   *
   * ## ⚠️ 这是修一个回归，不是新功能
   *
   * 它原本写在原版 `App.svelte` 里（`8ed25d2` 「启动时预创建全部 agent ——
   * 修「第一句话卡 1 秒」」），在 `2288c0a`「App2 转正、删掉原版 1162 行」时丢了。
   *
   * 丢了之后两个后果：
   * 1. 「第一句话卡 1 秒」回来了 —— 点开没聊过的 agent，第一句话要等 create
   * 2. **等级没数据** —— Entry 不存在 ⇒ `agentGrowth` 里它是 `null`
   *
   * （原注释里那条「`registerDemoServers()` 必须在 `agentPrewarm` 之前」的
   *  顺序约束 **2026-11-15 已随 demo server 注册一起拆掉** ——
   *  它的唯一来源就是 `AgentSpec.workbenches` 在建 agent 那一刻装配，
   *  而现在没有任何 demo server 被注册了。）
   *
   * ## 为什么 `void` + 不 await
   *
   * 每个 agent 一次 IPC（create 要开 redb、起后台循环，~300ms）。
   * 五六个伙伴就是一两秒 —— **不能挡首屏**。界面先出来，后台慢慢建。
   *
   * ⚠️ 失败不致命：`agent_submit_message` 里还有一次 `ensure_created`（幂等），
   *    走现状路径照样能建起来 —— 只是回到「点发送要等」的旧行为。
   */
  function prewarmAll() {
    void (async () => {
      for (const a of agents) {
        try {
          await ipc.call("agentPrewarm", { agentId: a.id });
        } catch (e) {
          console.warn(`[legion] 预创建 ${a.id} 失败（不致命）：`, e);
        }
      }
      // ⚠️ 建完之后才拉条数 —— 顺序反了就是「一个 Lv 都看不见」
      await loadGrowth();
    })();
  }

  /**
   * ⭐ 把「用户在看谁」上报给平台（issue #145 §9.2）。
   *
   * # ⚠️ 为什么是「上报」不是「持有」
   *
   * 「用户注意力在哪」是**平台级唯一事实** —— 只有平台能把它分发给所有 agent
   * （t2 要知道「用户正在跟 t1 聊」）。前端只是**知道的那一刻**，不是权威。
   *
   * # ⚠️ 这个坑要记着：「发出去了」不等于「收到了」
   *
   * `invoke` 返回成功只说明**命令送到了**，不说明 Rust 那边存到了、
   * 更不说明 sensor 读到了。macOS 上慢通道只能人肉验。
   *
   * ⇒ 快通道能验的只有**前半截**：mock adapter 把 id 记到
   *   `window.__ACTIVE_AGENT__`，CDP 读它断言「点左栏时确实上报了正确的 id」。
   *   后半截（Rust 真存了、prompt 里真有）只能真机验。
   *
   * # ⚠️ fire-and-forget，但**错误要留痕**
   *
   * 不该因为上报失败就阻塞用户切会话（那是显示层的事）。
   * 但也不能静默吞 —— 吞了之后「为什么 t2 不知道我在跟 t1 聊」就无从查起。
   */
  function reportActiveAgent(id: string) {
    void ipc
      .call("setActiveAgent", { agentId: id || null })
      .catch((e: unknown) => {
        console.warn("[legion] 上报「用户在看谁」失败（不影响切会话）：", e);
      });
  }

  /** 切伙伴（点左栏那一行） */
  function selectAgent(id: string) {
    activeAgentId = id;
    // ⭐ 顺手告诉平台 —— 这一句就是「用户在场感知」的全部前端成本。
    reportActiveAgent(id);
  }

  /**
   * 聊天头的 `[|]`：收起 / 展开工作台栏。
   *
   * ⭐ **这是唯一写偏好的入口**（#1291）：人点这一下才是表态。
   *
   * ⚠️ 别的改 `wbOpen` 的地方（窄屏降级 [`setPaneOpen`]、`openDoc` 这类自动展开）
   *    **都不许写盘** —— 写进去就等于「拖窄一次窗口」或「agent 展示一份文档」
   *    永久改掉用户偏好。判据见 `pane-prefs.test.ts` 的记账断言。
   */
  function togglePane() {
    const next = !wbOpen;
    wbOpen = next;
    paneWantOpen = next;
    // ⚠️ fire-and-forget：内存已经改了，用户不该被磁盘问题卡住；但失败必须留痕。
    void panePref.save({ workbenchOpen: next }).catch((e: unknown) => {
      console.error("[legion] 右栏开合没存住（本次生效，重启后回到默认）：", e);
    });
  }

  /**
   * **把右栏设成某个开合状态**（幂等）—— 给「窄屏降级替用户收起」用（v18）。
   *
   * ## 为什么不直接用 `togglePane()`
   *
   * 两个理由，都是真撞过的：
   *
   * ① **toggle 不幂等**。降级那个 effect 可能因为别的原因重跑；
   *    重复 toggle 会把「关」翻成「开」—— 用户看到抽屉凭空跳出来。
   * ② ⚠️ **启动那一瞬事件层可能还没接上**。`wireEvents()` 在 `App.svelte`
   *    的 `onMount` 里、`await wb.loadAgents()` 之后才装；而「首帧该不该开」
   *    的判断比它早得多 ⇒ `bus.emit({type:"workbench/toggle"})` 会被**静默丢掉**
   *    （真机验出来的：748 窗口启动后抽屉仍然是展开的）。
   *    直接调 store 没有这个时序窗口。
   *
   * ⚠️ 它是 **store 层动作**，不是事件层：人点按钮走的仍然是
   *    `bus.emit → wire → togglePane`。两条路最终改的是同一个 `wbOpen`。
   */
  function setPaneOpen(open: boolean) {
    wbOpen = open;
    // ⚠️ 这里**故意不写偏好**（#1291）—— 这是替用户让出空间的一次性动作，
    //    不是他的选择。`togglePane()` 那边才是。
  }

  /**
   * **读右栏偏好**（启动一次）。
   *
   * ⚠️ 读到的只是「这人喜欢开还是关」，**不动 [`wbOpen`]** ——
   *    要不要真开由 `App.svelte` 按当前档位决定（大档内联可开，中小档是抽屉，
   *    默认不撑在聊天上）。`ready` 之后那个 effect 会跑一次。
   *
   * 读失败 ⇒ 用默认（收起），不阻塞启动 —— 同 `figure-prefs` 的判据。
   */
  async function loadPanePref(): Promise<void> {
    try {
      paneWantOpen = parseWorkbenchOpen(await panePref.load());
    } catch (e) {
      console.warn("[legion] 读右栏开合偏好失败，按默认（收起）处理：", e);
      paneWantOpen = WORKBENCH_OPEN_DEFAULT;
    } finally {
      panePrefReady = true;
    }
  }

  /**
   * 把一组新 tab 落盘（所有改 tab 的动作都走它）。
   *
   * 它管两件容易错的事：
   *
   *   ① **active 的回落** —— 当前激活的 tab 被关掉了 ⇒ 落到第一个（而不是留着一个不存在的 id）。
   *      推导层（`deriveView`）也会兜一次底，但那只是显示兜底；状态本身干净更省事。
   *   ② 把「before / after」交给 `syncMCP()` 去决定挂载 —— 引用计数在那里面（判据③）。
   */
  function commitTabs(after: Tab[], syncAppIds: string[]): void {
    const before = tabsOfActive();
    const curActive = activeTabByAgent[activeAgentId] ?? null;
    const stillThere = after.some((t) => t.id === curActive);
    const nextActive = stillThere ? curActive : (after[0]?.id ?? null);

    tabs = { ...tabs, [activeAgentId]: after };
    if (nextActive !== curActive) {
      activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: nextActive };
    }
    for (const appId of syncAppIds) syncMCP(appId, before, after);
  }

  /**
   * ⭐ **MCP 连接的生死属于 app，不属于 tab**（判据③，2026-11-22）。
   *
   * 为什么不能简单「开 tab 就 attach、关 tab 就 detach」：
   * tab 有独立 id 之后，**同一个 app 可以开两个 tab**。那样写的话，
   * 关掉一个就会把连接拆掉 ⇒ **另一个 tab 的界面立刻死**。
   *
   * 所以真正的判据在 `attachmentDelta()`（纯函数，有测试）：
   * `0→1` 才 attach，`n→0` 才 detach，`1↔2` 什么都不做。
   *
   * ⚠️ **内置 app（没有 `serverId`）直接返回** —— 它本来就在，没有“挂/卸”这回事。
   */
  function syncMCP(appId: string, before: Tab[], after: Tab[]): void {
    // ⚠️ 只有 `mount.kind === "mcp"` 才有 server 可挂。内建 app（`doc-viewer`）
    //    和目录占位（`mount` 缺失）都是 **不适用** —— 直说没有，别`?? ""` 糊过去。
    const mount = catalog.find((w) => w.id === appId)?.mount;
    if (mount?.kind !== "mcp") return;
    const serverId = mount.serverId;

    const delta = attachmentDelta(before, after, appId);
    if (delta === null) return;

    // ⚠️ 先抓一份 agentId：IPC 是异步的，回调里再读 `activeAgentId` 可能已经切人了
    const agentId = activeAgentId;
    if (delta === "attach") {
      // ⚠️ 只记「拥有这个 server」，**不装工具**。
      //    真正 `toolset.add()` 发生在**下一个 turn 开始** ——
      //    turn 中间改 tools 数组会废掉整个 prompt cache（见 host.rs 的说明）。
      // ⚠️ 失败不阻塞界面（注册是附加动作，开 tab 本身不该因为后端问题打不开），
      //    但**必须留在日志里** —— 否则就是「界面开了、工具没装上」的假绿灯。
      void ipc.call("attachWorkbench", { agentId, serverId }).catch((e: unknown) => {
        console.error(`[legion] app ${appId} 注册失败（界面能开，但 agent 拿不到工具）：`, e);
      });
    } else {
      void ipc.call("detachWorkbench", { agentId, serverId }).catch((e: unknown) => {
        console.error(`[legion] app ${appId} 注销失败：`, e);
      });
    }
  }

  /**
   * ⭐ **点 ＋：开一个空白 tab**（交互范式的第一步，2026-11-22）。
   *
   * 空白 tab 里面就是**启动台**（app 图标网格）—— 跟浏览器的新标签页一个意思。
   *
   * ⚠️ 这是**唯一**的“多出一个 tab”的入口。人想开新 app，先点 ＋ 拿到一个空白 tab，
   *    再在启动台里挑 —— 不要做成“点 app 直接开一个新 tab”（那样人没法先看看有哪些）。
   */
  function addBlankTab(): void {
    const id = newTabId();
    commitTabs([...tabsOfActive(), blankTab(id)], []);
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: id };
    wbOpen = true; // 人主动要开 tab = 想看到它，别藏在收起态后面
  }

  /**
   * ⭐ **打开一个 app**（= `mcp manager` 里 `enable` 一个 server）。
   *
   * ## 落到哪个 tab
   *
   * | 当前激活的 tab | 行为 |
   * |---|---|
   * | 是个 **blank** | ⭐ **就地变身**（`openAppInTab`）—— 不新增 tab |
   * | 是个 app / 没有 active | 新开一个 app tab |
   *
   * “就地变身”是这轮修订的核心（见 `model.ts` 的 `openAppInTab`）。
   *
   * ## ⚠️ 参数是 **appId**，不是 tabId
   *
   * 事件层（`workbench/open`）带的是 app id —— 它说的是「某个工作台被打开了」，
   * 不是「第 7 号泊位被点了」。tab 级的操作见 `activateTabById` / `closeTabById`。
   */
  function openTab(appId: string): void {
    const before = tabsOfActive();
    const curId = activeTabByAgent[activeAgentId] ?? null;
    const cur = curId === null ? null : (before.find((t) => t.id === curId) ?? null);

    let after: Tab[];
    let targetId: TabId;

    if (cur !== null && cur.target.kind === "blank") {
      // ⭐ 就地变身：tab id 不变，数量不变
      after = openAppInTabPure(before, cur.id, appId);
      targetId = cur.id;
    } else {
      targetId = newTabId();
      after = [...before, { id: targetId, target: { kind: "app", appId } }];
    }

    commitTabs(after, [appId]);
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: targetId };
    wbOpen = true;
  }

  /**
   * ⭐ **把某个 app 摆到用户眼前**（同一个 app 不堆 tab）—— 2026-11-23。
   *
   * ## 为什么不能直接调 [`openTab`]
   *
   * `openTab` 的语义是「**人点了一个 app**」：当前 tab 是 blank 就变身，
   * 否则**新开一个**。人偶尔点两下多两个 tab 没关系 —— 他看得见自己点了什么。
   *
   * 但 agent 展示文档是**异步事件**：一趟对话里它可能连展三份报告。
   * 用 `openTab` 就是三个「文档」tab，用户会以为界面坏了。
   *
   * ## 判据
   *
   * | 已经有这个 app 的 tab | 行为 |
   * |---|---|
   * | 有（当前 agent 的任意一格） | 激活它 —— 内容由调用方换（`docApp.open`）|
   * | 没有 | 走 [`openTab`]（含「当前是 blank 就变身」）|
   *
   * ## ⚠️ 为什么只找**当前 agent 的** tab
   *
   * tab 归属会话（文件头那条）。t1 开着的「文档」tab 不能给 t2 用 ——
   * 那会变成「切到 t2，右栏里是 t1 的文档」。
   */
  function openOrFocusApp(appId: string): void {
    const existing = findAppTab(tabsOfActive(), appId);
    if (existing !== null) {
      activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: existing };
      wbOpen = true;
      return;
    }
    openTab(appId);
  }

  /**
   * ⭐⭐ **把一份具体文件摆到用户眼前**（= agent 调了 `legion_show`，2026-11-25）。
   *
   * ## 它跟 `openOrFocusApp` 的区别就是这个函数存在的理由
   *
   * | | `openOrFocusApp(appId)` | `openDoc(path, editing)` |
   * |---|---|---|
   * | 参数 | 哪个 app | **哪一份文件** |
   * | 第二份文档 | 把第一份**顶掉**（同一个 tab） | **新开一格**，第一份还在 |
   * | 同一份再来 | 重新激活 | 激活 **+ 重读**（`seq + 1`） |
   *
   * ## 为什么不“每次 show 都新开一格”
   *
   * agent 一趟话里可能连展三份同一份报告（写完又改、又改）。每次都新开
   * ⇒ 一堆内容几乎一样的 tab，用户得自己分辨哪个是最新的。
   * 同一份（**路径逐字相等**）只留一格。
   *
   * ## 为什么不每次新开 tab 也不清理
   *
   * 用户要的就是「开三份能来回切」（煊 2026-11-25）。关是**人**的行为（点 ✕），
   * 不是我们的。
   *
   * ## `blank` 就地变身：沿用 `openTab` 那套
   *
   * 人点 `＋` 开了一个空白 tab，agent 随后展示了一份 —— 把它变成那份文档，
   * 而不是又冒一个新 tab、还得手动关掉那个空白。
   *
   * ⚠️ **不调 `openTab("doc-viewer")` 再改 target**：那会先造一个 app tab、
   * 再改成 doc tab，两次 commit、两套回调。一次算完再提交。
   */
  function openDoc(path: string, editing: string | null): void {
    const before = tabsOfActive();
    const curId = activeTabByAgent[activeAgentId] ?? null;
    const { tabs: after, focus } = openDocInTabs(
      before,
      path,
      editing,
      newTabId(),
      curId,
    );

    // ⚠️ 顺序：**先提交内容，再激活**。反过来的话，用户会先看到上一份、
    //    下一帧才变成新的（一闪）。
    commitTabs(after, []);
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: focus };
    wbOpen = true;
  }

  /**
   * ⭐ **关掉一个 app 的所有 tab**（= `disable`，**软收回**）。
   *
   * 这是**事件层**的语义（`workbench/close` 带 app id）。
   * 组件点 tab 上的 ✕ 是 `closeTabById` —— 两者别搞反：
   * 那个是「关一个泊位」，这个是「把这个 app 收干净」。
   *
   * 当前不注册（工具收回），但**历史留着** ——
   * 硬卸载会让 agent 回头看自己的历史时对不上账。
   */
  function closeTab(appId: string): void {
    const before = tabsOfActive();
    const after = before.filter((t) => !(t.target.kind === "app" && t.target.appId === appId));
    if (after.length === before.length) return; // 本来就没开，不必发 IPC
    commitTabs(after, [appId]);
  }

  /**
   * ⭐ **关掉一个 tab（按泊位 id）** —— 组件点 ✕ 走这里。
   *
   * 这是 tab 有独立 id 换来的好处：**同一个 app 开了两个 tab，关一个不会误伤另一个**。
   *
   * ⭐ 煊 2026-12-14 · **只有这里**（用户真正点 ✕）会退浏览器实例：关的是 browser-cast tab
   * 时发 `castCloseTab`（停帧源 + 退实例）。切 agent 走的是另一条线（`agent/select` →
   * `releaseAgent` + CastApp effect cleanup），只发 `castClose` 停帧源、不退实例 —— 两条
   * 语义绝不混，这就是解读 B 的判据。
   */
  function closeTabById(tabId: TabId): void {
    const before = tabsOfActive();
    const target = before.find((t) => t.id === tabId);
    if (!target) return;

    const after = closeTabByIdPure(before, tabId);
    // 只有装 app 的 tab 才需要问挂载；空白 tab 关掉不涉及任何连接
    const appId = target.target.kind === "app" ? target.target.appId : null;
    commitTabs(after, appId === null ? [] : [appId]);

    // 只有真正关 browser-cast tab ✕ 才退实例；切 agent 不经过这里（走 releaseAgent/cleanup）。
    if (appId === BROWSER_CAST_APP_ID && activeAgentId) {
      void ipc.call("castCloseTab", { agent: activeAgentId });
    }
  }

  /**
   * ⭐ **agent 把浏览器关掉了 ⇒ 销它那个会话的投屏 tab**（煊 2026-12-14「A 才对称」）。
   *
   * ## 为什么不复用 `closeTabById`
   *
   * 那个函数有两个前提，这条路径都不成立：
   * ① 它只操作**当前会话**的 tabs（`tabsOfActive()`）。可 `browser:closed` 带的是
   *    **事件那个 agent**，可能不是用户正在看的会话 —— tab 是 per-agent 存的
   *    （`tabs[agentId]`），得直接写那个槽。
   * ② 它会发 `castCloseTab`（退浏览器实例）。可浏览器**已经退了**，再发一次，
   *    赶上 agent 刚重新 `open` 就会按 profile 反查把**新实例**杀掉。
   *
   * ## 为什么这里不用发 `castClose`
   *
   * 当前会话的 tab 一销，`CastApp` 就卸载，它的 `$effect` cleanup 自己会发
   * `castClose` 停帧源；非当前会话那边压根没挂载的组件（切走时 cleanup 已经停过）。
   *
   * @returns 真销了没有（没有那个 tab ⇒ `false`，不是错）
   */
  function closeBrowserCastTab(agentId: string): boolean {
    if (!agentId) return false;
    const list = tabs[agentId] ?? [];
    const hit = list.find(
      (t) => t.target.kind === "app" && t.target.appId === BROWSER_CAST_APP_ID,
    );
    if (!hit) return false;

    const after = list.filter((t) => t.id !== hit.id);
    tabs = { ...tabs, [agentId]: after };
    // 被销的正好是那个会话的活动 tab ⇒ 顺位落到第一个（同 commitTabs 的判据）。
    if (activeTabByAgent[agentId] === hit.id) {
      activeTabByAgent = { ...activeTabByAgent, [agentId]: after[0]?.id ?? null };
    }
    // ⚠️ 不走 syncMCP：browser-cast 是内建 app（没有 `serverId`），本来就没有
    //    「挂/卸 MCP」这回事；真要搬也得按 attachmentDelta 判，不得在这里开例外。
    return true;
  }

  /**
   * ⭐ **激活一个 app 的 tab**（按 appId）—— 事件层用。
   *
   * 同一个 app 开了多个 tab 时，激活**第一个**（最靠前的那个）。
   * 组件点 tab 走 `activateTabById`。
   */
  function activateTab(appId: string): void {
    const hit = tabsOfActive().find((t) => t.target.kind === "app" && t.target.appId === appId);
    if (!hit) return;
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: hit.id };
  }

  /** 激活一个 tab（按泊位 id）—— 组件点 tab 走这里 */
  function activateTabById(tabId: TabId): void {
    if (!tabsOfActive().some((t) => t.id === tabId)) return;
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: tabId };
  }

  return {
    // 数据
    get agents(): Agent[] {
      return agents;
    },
    /** profiles 根目录（界面可显示，方便确认扫的是哪儿） */
    get profilesRoot(): string {
      return profilesRoot;
    },
    /**
     * 扫描到的原始 profile（含 nickname / personality）——
     * 设置「伙伴」读它，**不要再自己发一次 `listAgents`**。
     */
    get profiles(): DiscoveredAgent[] {
      return profiles;
    },
    get agentsLoaded(): boolean {
      return agentsLoaded;
    },
    /** 扫失败的原因（空 = 没失败） */
    get agentsError(): string {
      return agentsError;
    },
    /**
     * ⭐ **每个 agent 的成长状态**（issue #443 开、#528 改成 `GrowthInfo`）。
     *
     * ⚠️ **别直接用它，用 `growthOf(id)`** —— 这个 getter 主要给
     * 「需要遍历/长度」的场合（类型调试、测试）。
     *
     * | 取到的值 | 含义 | 界面 |
     * |---|---|---|
     * | `GrowthInfo` | 数出来了（含 0 条） | 显示 `Lv.N` + 条数 |
     * | `null` | **不知道**（还没 create / 读失败） | 只显示名字 |
     * | `undefined` | **还没拉过**（启动中） | 只显示名字 |
     *
     * ⚠️ `null` 和 `undefined` 对界面是**同一个效果**，但对排查不是：
     *    `undefined` = `loadGrowth` 还没跑 / 没这个 id；
     *    `null` = 跑过了，那个 agent 确实数不出来。
     */
    get growth(): Record<string, GrowthInfo | null> {
      return growth;
    },
    growthOf,
    loadAgents,
    /** 重新拉一遍条数（记忆长了之后手动刷新用；启动走 `prewarmAll`）*/
    loadGrowth,
    /** ⭐ 启动时预创建全部 agent（+ 建完拉条数）—— 见函数头的回归说明 */
    prewarmAll,
    get workbenches(): Workbench[] {
      return catalog;
    },
    /**
     * ⭐ **启动台能列的入口**（#1681）—— 内建 app + 声明了 `entrypoints` 的
     * MCP App。`workbenches` 仍是全量 app 定义（包含没声明 entrypoints 的
     * tool UI：它们不能从启动台点开，但 agent 调工具时右栏照旧开 View）。
     */
    get launcherApps(): Workbench[] {
      return launcher;
    },
    /**
     * ⭐ **工具启动器**（#1701）—— 启动台里「让伙伴帮你调」的那些 server 卡。
     *
     * ⚠️ 跟 `launcherApps` 分开的两个口子：那些是 Workbench（有 `mount`、点了开 tab），
     *    这些是 ToolLauncherGroup（点了弹 dialog 发 prompt，不产生 tab）。
     */
    get toolLaunchers(): ToolLauncherGroup[] {
      return toolLaunchers;
    },
    // 推导
    get view() {
      return view;
    },
    /** 「打开一个 app」的候选（= 还没开着的）*/
    get candidates(): Workbench[] {
      return openCandidates(tabsOfActive(), catalog);
    },
    // 小工具
    nameOf,
    /** 头像主色 —— 待看那条的色点用它（`undefined` = 没设过） */
    colorOf,
    /**
     * ⭐ **任意 agent** 打开着哪些 app（#354）。
     *
     * 上面那些（`candidates` / `view`）都隐含「当前 agent」——
     * 它们服务界面。而 manager 需要**按 id 遍历所有 agent**，
     * 所以这里开一个按 id 读的口子。
     *
     * ⚠️ 2026-11-22（#844）：原来返回 `{ open, pinned }`，`pinned` 那半有真实下游
     *    （`ManagersPanel` 那一列「开着 / 固定」）。pin 废了 ⇒ 只留开着的，
     *    那一列也只剩一个数（见 `ManagersPanel.svelte`）。
     *
     * ⚠️ 返回的是 **app id 投影**（不是 `Tab[]`）—— 消费方（`managers/agents.ts`）
     *    要的形状就是 `Agent.openTabs`。要泊位信息用 `view.tabs`。
     * ⚠️ 是**只读快照拷贝**：返回新数组，调用方改它不会影响 store。
     *    唯一真源仍是这里的 `tabs`。
     */
    tabsOfAgent: (agentId: string): string[] => {
      const ts = tabs[agentId] ?? [];
      return ts
        .map((t) => appIdOfTarget(t.target))
        .filter((id): id is string => id !== null);
    },
    // 动作（事件层：参数是 **appId**）
    selectAgent,
    togglePane,
    setPaneOpen,
    loadPanePref,
    /**
     * 右栏偏好（只读）—— `App.svelte` 的档位 effect 靠它决定首帧开不开。
     *
     * ⚠️ 返回的是**快照对象**（每次读都新建）⇒ effect 依赖它时，
     *    `wantOpen` / `ready` 任一变都能触发重跑。
     */
    get panePref(): { wantOpen: boolean; ready: boolean } {
      return { wantOpen: paneWantOpen, ready: panePrefReady };
    },
    openTab,
    openOrFocusApp,
    /** ⭐ 展示**一份具体文件**（`legion_show` / 工具卡 / 「打开…」都走它） */
    openDoc,
    closeTab,
    activateTab,
    // 动作（组件层：参数是 **tabId**）
    addBlankTab,
    openAppInTab: openTab, // 「在启动台里点了一个 app」= 同一个语义，给组件一个更直白的名字
    closeTabById,
    activateTabById,
    // 动作（事件层：参数是 **agentId**）—— agent 把浏览器关了，销它那个会话的投屏 tab
    closeBrowserCastTab,
  };
}

export type WorkbenchStore = ReturnType<typeof createWorkbenchStore>;
