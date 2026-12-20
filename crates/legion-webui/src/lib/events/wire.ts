/**
 * **接线板** —— 事件 → 各域。全应用**唯一**一处知道"谁关心什么"。
 *
 * ## 为什么单独一个文件
 *
 * 订阅关系是"跨域知识"：chat 不知道 workbench，workbench 也不知道 chat。
 * 必须有个地方把它们接起来 —— 但**只有这一个地方**。
 * （判据：域内直接调，跨域才发事件。这里就是跨域那一层。）
 *
 * ## ⭐ 两个"策略点"（这就是 D13 说的收益）
 *
 * ```
 * workbench/say      → 落点 = 【那个会话】（2026-10-16：不再"找主理人"）
 * workbench/context  → 存快照（**覆盖**，D12 §6）；不进对话
 * ```
 *
 * 以前这两条判断要散在每个调用点；现在**各一处**。
 *
 * ⚠️ **"落点"现在是结构上唯一的**（不是"猜"）：
 * 工作台属于会话 ⇒ 它发消息时，host 知道那是**哪个会话的实例** ⇒
 * 事件里直接带 `agentId`（D12 §6）。
 */

import { t } from "$lib/i18n/index.svelte";
import { appNameOf, type Workbench } from "$lib/workbench/model";
import type { HostEventHandler } from "$lib/workbench/runtimes.svelte";
import type { Bus } from "./bus";

/** 接线所需的外部依赖（composition root 传进来 —— 本文件不认识具体实现） */
export type WireDeps = {
  bus: Bus;
  chat: {
    send: (text: string) => void;
    /** 请求打断当前这一轮（只发请求，状态由 `done` 事件改） */
    stop: () => void;
    messages: unknown[];
  };
  wb: {
    view: {
      /**
       * ⚠️ **可能是 `null`**（2026-10-24）：agent 列表改成真扫 profiles 目录了，
       * 那个目录可以是空的。⇒ 下面每个用到它的 handler 都要自己判空，
       * 不能假设"一定有当前伙伴"。
       */
      agent: { id: string; name: string } | null;
      // ⚠️ 2026-11-22：`tabs` / `active` 两行**删了** ——
      //   wire 从头到尾没读过它们（tab 列表 / 当前 tab 都由组件直接读 store）。
      //   而且 tab 现在有泊位 id（TabId），不是 app id，形状也不是 `{id,name}`。
      //   留着就是给下一轮埋一个“声明了但语义已经错了”的坑。
      //
      // ⚠️ 2026-11-22 同日午后再删 `blank` / `collapsed` —— 同一类病：
      //   `blank` 已随 `View` 一起拆（冗余派生 = `tabs.length === 0`）；
      //   `collapsed` 在 store 里是活的，但 **wire 不读它**（开合由组件自己走）。
      //   声明得比用得宽 = 下一轮会有人照着这个形状写代码。
    };
    /** app 目录。⚠️ #1555 起内建 app 的显示名走 `nameKey`（`appNameOf` 解），不能直接读 `.name` */
    workbenches: Workbench[];
    selectAgent: (id: string) => void;
    /**
     * ⚠️ **下面五个的参数都是 `appId`（工作台 id），不是 `tabId`**。
     *
     * 事件层说的是「某个 app 被打开了 / 关掉了」，不是「第 7 号泊位被点了」。
     * tab 级的操作（点 ✕ 关一个 / 点 tab 切过去）是组件直接调 store，
     * 不走总线 —— 那里用 `closeTabById` / `activateTabById`。
     *
     * ⚠️ 两者都是 `string`，**TS 分不出来** —— 所以名字必须自己说清楚。
     */
    openTab: (appId: string) => void;
    closeTab: (appId: string) => void;
    activateTab: (appId: string) => void;
    togglePane: () => void;
    nameOf: (id: string) => string;
  };
  /**
   * 工作台**运行态**的释放入口。
   *
   * ⚠️ 为什么从外面注入：wire 是「跨域接线板」，但它**不认识具体实现**
   * （判据同 chat：只调接口，不 import 具体类）。
   */
  runtimes: {
    /** 关掉一个实例（(会话, 工作台) 各一份） */
    close: (agentId: string, workbenchId: string) => void;
    /** 释放某个会话**所有**实例（切走时调；只放 DOM 引用，状态保留） */
    releaseAgent: (agentId: string) => void;
    /**
     * ⭐ #1640：App 启动时把 View 的领域事件出口交给接线板。
     * 必填（不是可选）—— 少一个构造点漏了它，ui/message 就静默丢进空函数。
     */
    setHostEventHandler: (fn: HostEventHandler) => void;
  };
  /**
   * ⭐ #1668：把工作台报来的上下文快照写进后端 per-agent store。
   * 下一轮请求模型时由感知层读取（顺序：先消费者、后声明能力）。
   */
  setWorkbenchContext: (agentId: string, text: string, seq: number) => void;
  say: (msg: string) => void;
  /*
   * ⚠️ 这里原来还有 `loadMessages`（#886 删的）。
   *
   * 「切会话要不要拉历史」不再是接线板的事 —— 它由 `App.svelte` 里那个
   * `chat.agentId` 跟随器统一负责（判据：`wb.view.agent` 跟 `chat.agentId` 不一致就补）。
   *
   * **为什么必须收成一个入口**：`agent/select` 只在「点了侧栏」时触发，
   * 而「当前伙伴」还会被 `loadAgents()` 的自动选中改（创建第一个 agent 就走它）。
   * 两条路径各拉一次 = 必然有一条漏（#886 漏的就是没走 `agent/select` 的那条）。
   */
};

/** 接线。返回**全部退订函数**（组件卸载时一次清干净）。 */
export function wireEvents(deps: WireDeps): () => void {
  const { bus, chat, wb, say, runtimes } = deps;
  const offs: (() => void)[] = [];

  // ⭐⭐ #1640：View 的领域事件 → 总线（App2 转正 2288c0ad 漏掉的那一跳）。
  // 旧版在 App.svelte:729 挂；现在接线板已经拿到 runtimes，收在这里最干净 ——
  // 订阅关系只有这一处知道，退订也一并把 handler 复位。
  //
  // ⚠️ 落点用的是 ref（实例标识 = 会话 + 工作台），不是"找主理人"：
  //    host 知道这句话是哪个会话的实例说的，结构上唯一（D12 §6）。
  runtimes.setHostEventHandler((ref, e) => {
    if (e.type === "message") {
      bus.emit({
        type: "workbench/say",
        agentId: ref.agentId,
        workbenchId: ref.workbenchId,
        text: e.text,
      });
    } else if (e.type === "context") {
      bus.emit({
        type: "workbench/context",
        agentId: ref.agentId,
        workbenchId: ref.workbenchId,
        text: e.text,
        seq: e.seq,
      });
    }
    // log / size / open-link 不进总线：log 留运行态、size 是 G10 内部量、
    // open-link 由 host 自己 window.open（见 host.ts）。
  });
  // 退订时复位成空函数 —— 别让卸载后的 View 事件打到旧闭包上。
  offs.push(() => runtimes.setHostEventHandler(() => {}));

  const nameOfWb = (id: string) => {
    const app = wb.workbenches.find((w) => w.id === id);
    return app ? appNameOf(app) : id;
  };

  // ============ 人的动作（自上而下）============

  /*
   * 选会话：**只改状态**（拉历史交给 `App.svelte` 的跟随器，#886）
   *
   * ## ⚠️ 这里原来还 `void loadMessages(agentId)`
   *
   * 删掉的理由不是「重复」，是**它只覆盖了一条路**：
   * `agent/select` 只在「点了侧栏」时发（`App.svelte` 全仓唯一的 emit 点），
   * 而「当前伙伴」还会被 `loadAgents()` 的自动选中改 —— 创建第一个 agent 走的就是它。
   *
   * 两条路各拉一次，必然有一条漏。**#886 漏的正是没走 `agent/select` 的那条**：
   * 建完第一个 agent ⇒ `wb.view.agent` 有值、`chat.agentId` 空 ⇒ 消息静默丢弃。
   *
   * ## ⚠️ 下面那个 early return 保留，但语义已经变了
   *
   * 它现在只表示「点的是已经在看的那一行，侧栏视觉不用动」。
   * **不再**承担「聊天那一路也已经绑好了」这个假设 —— 那个假设在 #886 里被证伪过
   * （两个状态源会劈叉）。聊天绑定由跟随器负责，跟这里无关。
   */
  offs.push(
    bus.on("agent/select", ({ agentId }) => {
      const prev = wb.view.agent?.id;
      if (agentId === prev) return;
      wb.selectAgent(agentId);
      // ⭐ 切走时释放**旧会话**的实例 DOM 引用（状态保留，切回来还在）
      // ⚠️ `prev` 可能是 undefined（上一次没有任何伙伴）—— 那时没什么可释放的
      if (prev) runtimes.releaseAgent(prev);
    }),
  );

  // ⭐ 打开工作台 = `mcp manager` 的 `enable`（**注册给这个会话**）
  offs.push(
    bus.on("workbench/open", ({ workbenchId }) => {
      const name = nameOfWb(workbenchId);
      wb.openTab(workbenchId);
      // ⚠️ 没有当前伙伴时不说这句话（说"打开了 X 给 undefined"是错的）
      const who = wb.view.agent?.name;
      if (who) say(t().workbenchEvent.opened(name, who));
    }),
  );

  // ⭐ 关掉 = `disable`（**软收回**：当前不注册，历史留着）
  offs.push(
    bus.on("workbench/close", ({ workbenchId }) => {
      const name = nameOfWb(workbenchId);
      const cur = wb.view.agent;
      // ⚠️ 没有当前伙伴 ⇒ 没有工作台实例挂在那儿，什么都不用做
      if (!cur) return;
      wb.closeTab(workbenchId);
      // ⭐ 连同**运行态**一起关（不清的话 iframe 引用 + 连接一直挂着）
      runtimes.close(cur.id, workbenchId);
      say(t().workbenchEvent.closed(name, cur.name));
    }),
  );

  // 切 tab
  offs.push(
    bus.on("workbench/activate", ({ workbenchId }) => {
      wb.activateTab(workbenchId);
    }),
  );

  // 聊天头 `[|]`：收起 / 展开工作台栏（**不**卸载 tab、**不**留言）
  //
  // ⚠️ 2026-11-22（#239 / #836）：这里原来会 `say()` 一句「工作台栏已收起 · 聊天区撑满」
  //    /「工作台栏已展开」。煊拍：**开合不留言** —— 一个纯界面的开合动作，每点一次
  //    往对话历史里插一条系统消息，是噪音。
  //
  //    判据：**可逆的视觉状态不是事件。** 开合是可逆的（再点一次就回去了），
  //    而且画面本身就变了 —— 不需要再用一句话复述一遍。
  //    （对比：打开 / 关掉 / pin 都**不可逆**，那些照旧播报，别一起删。）
  offs.push(bus.on("workbench/toggle", () => wb.togglePane()));

  // 发消息进对话（用户打的 / 工作台代说的，都走这条）
  offs.push(
    bus.on("chat/send", ({ text, source }) => {
      chat.send(text);
      if (source === "workbench") say(t().workbenchEvent.spokeForYou(text));
    }),
  );

  // STOP：用户按了停止 —— **只发请求，不改状态**。
  // 界面要等 `done` 事件（`endReason: "aborted"`）才收尾，
  // 理由见 `chat.stop()` 的注释。
  offs.push(bus.on("chat/stop", () => chat.stop()));

  // ============ ⭐ 自下而上的信号（来自 View）============

  /**
   * `ui/message`：工作台代用户说话。
   *
   * ⭐ **落点 = 那个会话**（结构上唯一，不是"找主理人"）。
   * 「这个工作台发的话该进谁的对话」—— 由**它开在哪个会话里**决定。
   */
  offs.push(
    bus.on("workbench/say", ({ agentId, workbenchId, text }) => {
      if (agentId !== wb.view.agent?.id) {
        // 别的会话的实例在说话 —— 现在只有当前会话的 View 挂载着，
        // 理论上到不了这（防御 + 将来后台会话也能说话时的落点）。
        say(t().workbenchEvent.otherSession(wb.nameOf(agentId)));
        return;
      }
      void workbenchId;
      bus.emit({ type: "chat/send", text, source: "workbench" });
    }),
  );

  /**
   * `ui/update-model-context`：工作台报状态。
   *
   * **不进对话、不打扰**（D12 §6）。快照本身由 sessions 层存（覆盖式，**每个会话一份**）——
   * 这里只记一笔日志，证明"它到了、但没打扰人"。
   */
  offs.push(
    bus.on("workbench/context", ({ agentId, workbenchId, text, seq }) => {
      void workbenchId;
      // ⭐ #1668：写进后端快照（覆盖式，后端按 seq 判单调）。
      // 不进对话、不打扰人 —— 这里的落点只有 store，没有 say / chat.send。
      deps.setWorkbenchContext(agentId, text, seq);
    }),
  );

  return () => offs.forEach((off) => off());
}
