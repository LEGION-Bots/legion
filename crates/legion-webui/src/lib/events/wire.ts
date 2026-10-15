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
 * workbench/say      → 找主理人 → 有：转成 chat/send；没有：提示（而不是静默 return）
 * workbench/context  → 存快照（**覆盖**，D12 §6）；不进对话
 * ```
 *
 * 以前这两条判断要散在每个调用点；现在**各一处**。
 */

import { t } from "$lib/i18n/index.svelte";
import type { Bus } from "./bus";

/** 接线所需的外部依赖（composition root 传进来 —— 本文件不认识具体实现） */
export type WireDeps = {
  bus: Bus;
  chat: {
    send: (text: string) => void;
    messages: unknown[];
  };
  wb: {
    view: {
      state: string;
      agent: { id: string; name: string };
      collapsed: boolean;
      workbench: { id: string; name: string } | null;
    };
    workbenches: { id: string; name: string; owner: string | null }[];
    selectAgent: (id: string) => void;
    selectWorkbench: (wb: { id: string }) => void;
    togglePane: () => void;
    hidePane: () => void;
    claimWorkbench: (wbId: string, agentId: string) => string;
    nameOf: (id: string) => string;
  };
  say: (msg: string) => void;
  loadMessages: (agentId: string) => Promise<void>;
};

/** 接线。返回**全部退订函数**（组件卸载时一次清干净）。 */
export function wireEvents(deps: WireDeps): () => void {
  const { bus, chat, wb, say, loadMessages } = deps;
  const offs: (() => void)[] = [];

  // ============ 人的动作（自上而下）============

  // 选会话：改状态 + 拉历史（两件事，一个订阅者做完）
  offs.push(
    bus.on("agent/select", ({ agentId }) => {
      if (agentId === wb.view.agent.id && wb.view.state !== "ownerless") return;
      wb.selectAgent(agentId);
      void loadMessages(agentId);
    }),
  );

  // 点左栏工作台图标：有主理人 → 切过去；无主理人 → 独立打开
  offs.push(
    bus.on("workbench/open", ({ workbenchId }) => {
      const target = wb.workbenches.find((w) => w.id === workbenchId);
      if (!target) return;
      const before = wb.view.agent.id;
      wb.selectWorkbench(target);
      const after = wb.view.agent.id;
      if (after !== before && wb.view.state !== "ownerless") {
        void loadMessages(after);
        say(t().workbenchEvent.switched(target.name, wb.nameOf(after)));
      } else if (wb.view.state === "ownerless") {
        say(t().workbenchEvent.openedOwnerless(target.name));
      } else {
        say(t().workbenchEvent.expanded(target.name));
      }
    }),
  );

  // 聊天头入口：显示 / 隐藏右栏（语义按状态分）
  offs.push(
    bus.on("workbench/toggle", () => {
      const before = wb.view.collapsed;
      const st = wb.view.state;
      wb.togglePane();
      const after = wb.view.collapsed;
      if (st === "no-wb") {
        say(
          after
            ? t().workbenchEvent.noWorkbench(wb.view.agent.name)
            : t().workbenchEvent.pickFor(wb.view.agent.name),
        );
      } else if (after && !before) say(t().workbenchEvent.collapsed);
      else if (!after && before)
        say(t().workbenchEvent.expandedWith(wb.view.workbench?.name ?? ""));
    }),
  );

  // 右栏 ✕：**一律**「隐藏右栏」（位置与语义恒定，不随状态漂移）
  offs.push(
    bus.on("workbench/hide", () => {
      const st = wb.view.state;
      wb.hidePane();
      if (st === "ownerless") say(t().workbenchEvent.closed(wb.view.agent.name));
      else if (st === "no-wb" && wb.view.collapsed) say(t().workbenchEvent.collapsed);
    }),
  );

  // 认领（§3：**用户自己指定主理人**来认领）
  offs.push(
    bus.on("workbench/claim", ({ workbenchId, agentId }) => {
      say(wb.claimWorkbench(workbenchId, agentId));
    }),
  );

  // 发消息进对话（用户打的 / 工作台代说的，都走这条）
  offs.push(
    bus.on("chat/send", ({ text, source }) => {
      chat.send(text);
      if (source === "workbench") say(t().workbenchEvent.spokeForYou(text));
    }),
  );

  // ============ ⭐ 自下而上的信号（来自 View，没有目标）============

  /**
   * `ui/message`：工作台代用户说话。
   *
   * ⭐ **这是全应用唯一"落点判定"的地方**（策略点的价值就在这）。
   *    以前每个调用点都要自己想"发得出去吗 / 发不出去怎么办"。
   */
  offs.push(
    bus.on("workbench/say", ({ workbenchId, text }) => {
      const target = wb.workbenches.find((w) => w.id === workbenchId);
      const owner = target?.owner;
      if (!owner) {
        // 没落点 —— **不静默丢弃**，统一策略（提示；将来可加：暂存 / 记审计）
        say(t().workbenchEvent.nobodyListens(target?.name ?? workbenchId));
        return;
      }
      bus.emit({ type: "chat/send", text, source: "workbench" });
    }),
  );

  /**
   * `ui/update-model-context`：工作台报状态。
   *
   * **不进对话、不打扰**（D12 §6）。快照本身由 sessions 层存（覆盖式，只有一条）——
   * 这里只记一笔日志，证明"它到了、但没打扰人"。
   */
  offs.push(
    bus.on("workbench/context", ({ workbenchId, text }) => {
      void workbenchId;
      void text;
      // TODO(#event-bus): 这个快照要在"下一次请求模型"时附上（还没有真模型请求）
    }),
  );

  return () => offs.forEach((off) => off());
}
