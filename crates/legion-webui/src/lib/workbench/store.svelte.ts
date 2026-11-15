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
import {
  deriveView,
  openCandidates,
  pinnedBadges,
  toAgent,
  type Agent,
  type UiState,
  type Workbench,
} from "./model";
import { WORKBENCHES } from "./fixtures";

export function createWorkbenchStore() {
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
  let wbOpen = $state(true); // 右栏展开？

  // ⚠️ 用**不可变更新**（每次都换新对象）—— 避开「$effect 里读写同一个 $state」那个坑
  let openTabs = $state<Record<string, string[]>>({});
  let pinnedTabs = $state<Record<string, string[]>>({});
  let activeTabByAgent = $state<Record<string, string | null>>({});

  // ---- 推导（全部来自 model.ts，不是在这里算的）----
  const ui = $derived<UiState>({
    activeAgentId,
    wbOpen,
    openTabs,
    pinnedTabs,
    activeTabByAgent,
  });
  const view = $derived(deriveView(ui, agents, WORKBENCHES));

  const nameOf = (id: string) => agents.find((a) => a.id === id)?.name ?? id;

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
   */
  async function loadAgents() {
    try {
      const r = await ipc.call("listAgents", {});
      profilesRoot = r.root;
      // ⭐ 先存原始形状，再派生给左栏 —— **一次 IPC，两处都用它**
      profiles = r.agents;
      agents = profiles.map(toAgent);
      agentsLoaded = true;

      // 选第一个（如果还没选过，或者选中的那个已经不存在了）
      const stillThere = agents.some((a) => a.id === activeAgentId);
      if (!stillThere) {
        activeAgentId = agents[0]?.id ?? "";
        // ⚠️ 这里**也要上报** —— 它是「自动选中」，没走 `selectAgent`。
        //
        // 漏了它的后果：应用启动后平台一直以为「用户没在看任何 agent」
        // ⇒ 第一个 agent 会收到 `Elsewhere`（以为用户在看别人）⇒ 它不说话了。
        // 状态"看起来有"、功能"实际上错"，而且很难查。
        reportActiveAgent(activeAgentId);
      }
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

  /** 聊天头的 `[|]`：收起 / 展开工作台栏 */
  function togglePane() {
    wbOpen = !wbOpen;
  }

  /** 关掉工作台栏（收起，不是卸载 tab） */
  function hidePane() {
    wbOpen = false;
  }

  /**
   * ⭐ **打开一个工作台** —— = `mcp manager` 里 `enable` 一个 server。
   *
   * 语义（2026-10-16 定）：**打开即注册**，走**缺省授权表**（用户可改、
   * 可单独持久化「A agent × B 工作台 tool」的授权，下次打开沿用）。
   */
  function openTab(wbId: string) {
    const cur = openTabs[activeAgentId] ?? [];
    if (!cur.includes(wbId)) {
      openTabs = { ...openTabs, [activeAgentId]: [...cur, wbId] };
    }
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: wbId };
    wbOpen = true; // 打开工作台=用户想看它，别让它藏在收起态后面

    // ⭐ **注册给这个 agent**（2026-11-02）
    //
    // ⚠️ 只记「拥有这个 server」，**不装工具**。
    //    真正 `toolset.add()` 发生在**下一个 turn 开始** ——
    //    turn 中间改 tools 数组会废掉整个 prompt cache（见 host.rs 的说明）。
    //
    // ⚠️ 失败不阻塞界面（注册是附加动作，开 tab 本身不该因为后端问题打不开），
    //    但**必须留在日志里** —— 否则就是「界面开了、工具没装上」的假绿灯。
    const serverId = WORKBENCHES.find((w) => w.id === wbId)?.mcp?.serverId;
    if (serverId) {
      void ipc
        .call("attachWorkbench", { agentId: activeAgentId, serverId })
        .catch((e: unknown) => {
          console.error(
            `[legion] 工作台 ${wbId} 注册失败（界面能开，但 agent 拿不到工具）：`,
            e,
          );
        });
    }
  }

  /**
   * ⭐ **关掉一个工作台** —— = `disable`（**软收回**）。
   *
   * 当前不注册（工具收回），但**历史留着** ——
   * 硬卸载会让 agent 回头看自己的历史时对不上账。
   */
  function closeTab(wbId: string) {
    const cur = openTabs[activeAgentId] ?? [];
    const next = cur.filter((id) => id !== wbId);
    openTabs = { ...openTabs, [activeAgentId]: next };
    // pin 跟着消失（pin 是 openTabs 的子集，不能 pin 一个没开的）
    pinnedTabs = {
      ...pinnedTabs,
      [activeAgentId]: (pinnedTabs[activeAgentId] ?? []).filter((id) => id !== wbId),
    };
    // 关掉的是当前激活的 → 回落（推导里还会兜一次底，这里让状态本身干净）
    if (activeTabByAgent[activeAgentId] === wbId) {
      activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: next[0] ?? null };
    }

    // ⭐ **注销**（2026-11-02）—— 同样只是记一笔，工具在下一个 turn 才收回
    const serverId = WORKBENCHES.find((w) => w.id === wbId)?.mcp?.serverId;
    if (serverId) {
      void ipc
        .call("detachWorkbench", { agentId: activeAgentId, serverId })
        .catch((e: unknown) => {
          console.error(`[legion] 工作台 ${wbId} 注销失败：`, e);
        });
    }
  }

  /** 点 tab：切到它 */
  function activateTab(wbId: string) {
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: wbId };
  }

  /**
   * pin / 取消 pin。
   *
   * **纯前端属性**：只做两件事 —— **隐藏关闭按钮 + 置顶 tab**（防误关）。
   * 不产生任何后端语义（不是绑定、不是授权）。
   *
   * ⚠️ 定案：**pin 先复数**（以后要改成单个，就是改一个 `pin-limit` 值的事）。
   */
  function togglePin(wbId: string) {
    const cur = pinnedTabs[activeAgentId] ?? [];
    const next = cur.includes(wbId) ? cur.filter((id) => id !== wbId) : [...cur, wbId];
    pinnedTabs = { ...pinnedTabs, [activeAgentId]: next };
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
      return WORKBENCHES;
    },
    // 推导
    get view() {
      return view;
    },
    /** 「打开一个工作台」的候选（= 还没开着的） */
    get candidates(): Workbench[] {
      return openCandidates(openTabs[activeAgentId] ?? [], WORKBENCHES);
    },
    // 小工具
    nameOf,
    /**
     * ⭐ **任意 agent** 打开着 / pin 了哪些工作台（#354）。
     *
     * 上面那些（`candidates` / `isPinned`）都隐含「当前 agent」——
     * 它们服务界面。而 manager 需要**按 id 遍历所有 agent**，
     * 所以这里开一个按 id 读的口子。
     *
     * ⚠️ 是**只读快照拷贝**：返回新数组，调用方改它不会影响 store。
     *    唯一真源仍是这里的 `openTabs` / `pinnedTabs`。
     */
    tabsOfAgent: (agentId: string): { open: string[]; pinned: string[] } => ({
      open: [...(openTabs[agentId] ?? [])],
      pinned: [...(pinnedTabs[agentId] ?? [])],
    }),
    /** 会话行右侧的招牌（只看 pin 的） */
    badgesOf: (a: Agent) => pinnedBadges(a, WORKBENCHES),
    /** 当前 tab 是否 pin 了（组件据此决定"有没有 ✕"） */
    isPinned: (wbId: string) => (pinnedTabs[activeAgentId] ?? []).includes(wbId),
    // 动作
    selectAgent,
    togglePane,
    hidePane,
    openTab,
    closeTab,
    activateTab,
    togglePin,
  };
}

export type WorkbenchStore = ReturnType<typeof createWorkbenchStore>;
