/**
 * **领域事件 → 埋点事件** 的映射（**纯函数**，可 vitest）。
 *
 * ## 为什么单独一个纯函数
 *
 * 「哪条领域事件 = 哪个运营事件」是**业务规则**，不是渲染逻辑。
 * 放纯函数里 ⇒ 秒级单测，不用开浏览器（AGENTS.md §2.3 的判据）。
 *
 * ## ⚠️ 红线（telemetry.md §2）
 *
 * **`chat/send` 的 `text` 绝不能进 props** —— 只报"发了消息"这个事实。
 * 这条是隐私红线，注释在这里是**给人看的警告**，测试里也钉了一条。
 *
 * ## 映射表（对应的运营问题）
 *
 * | 领域事件 | 埋点事件 | 回答什么 |
 * |---|---|---|
 * | `workbench/open` | `workbench_opened` | 功能频次（② C） |
 * | 同上，**首次** | `first_workbench_opened` | 新手漏斗（② B） |
 * | `workbench/close` | `workbench_closed` | 使用时长 / 流失 |
 * | `chat/send` | `message_sent` | **aha moment 门槛**（② B） |
 *
 * ## ⚠️ 这里**只做 ②（运营埋点）** —— ① 不走这条
 *
 * `account.log`（① 风险行为审计：授权 / 安装 MCP / 安装 skill）走的是
 * **另一条通道**（自定义 HTTP `/v1/audit/events` + 本地落盘做队列），
 * 见 `docs/telemetry.md` §6。
 *
 * ⇒ **别往这个文件里加 `mcp_installed` / `skill_installed`** ——
 * 它们属于 ①（风险行为），不是运营统计（§5.1 B）。
 * （⚠️ 而且它们的领域事件现在还没有 —— 装 MCP/skill 的界面还没做。
 * 等有了，加**另一个**映射 + ① 的通道，不混进这里。）
 */

import type { DomainEvent } from "$lib/events/events";
import type { Props } from "./types";

export type Mapped = {
  name: string;
  props: Props;
  /** 「只报一次」的标记键（如 `first_run`）；不给 = 每次都报 */
  once?: string;
};

/**
 * 映射一条领域事件；**返回 `null` = 这条不上报**。
 *
 * ⚠️ 返回 null 是**正常**的（比如 `workbench/toggle` 是纯界面动作，运营不关心）——
 * 不上的原因写在该分支的注释里，方便以后判断"要不要加"。
 */
export function toTelemetry(e: DomainEvent): Mapped | null {
  switch (e.type) {
    // ============ 工作台 ============

    case "workbench/open":
      return {
        name: "workbench_opened",
        props: { workbench: e.workbenchId },
      };

    case "workbench/close":
      return {
        name: "workbench_closed",
        props: { workbench: e.workbenchId },
      };

    case "workbench/activate":
      // ⚠️ 不上报：切 tab 是纯界面动作，频次极高且信息量低（会淹没真信号）
      return null;

    case "workbench/toggle":
      // ⚠️ 不上报：收起/展开是纯界面状态，同 activate
      return null;

    // ============ 对话（⚠️ 红线在这）============

    case "chat/send":
      return {
        name: "message_sent",
        // ⚠️⚠️ 只报 source —— **text 绝不进 props**（隐私红线）
        props: { source: e.source },
      };

    case "chat/stop":
      // ⚠️ **暂不上报** —— 按 STOP 是有价值的产品信号（模型质量 / 体验），
      //    但那是**新的一条埋点**，口径（abort 率怎么算、跟 turn 怎么配比）
      //    得先跟煊定，不能顺手加。
      //    判据同 `workbench/toggle`：**不上报的原因写在这儿**，别让它看起来像漏了。
      return null;

    // ============ 来自 View 的信号 ============

    case "workbench/say":
      // ⚠️ 不上报（这里）：工作台代说话的内容**属于用户内容** ⇒ 红线拦掉。
      // 只报"发生了代说话"这个事实也不合适 —— 它跟 chat/send 重复计数。
      return null;

    case "workbench/context":
      // ⚠️ 不上报：快照内容可能含用户数据（红线）
      return null;

    // ============ 会话 ============

    case "agent/select":
      return { name: "agent_switched", props: { agent: e.agentId } };

    case "messages/goto-agent":
      // ⚠️ 不上报：它会 emit 一条 agent/select → agent_switched 已经计过这次切换，
      //    再报一条会重复计数（同 workbench/activate 口径）。
      return null;
  }
}

/**
 * **新手漏斗**的首次事件 —— 从一条领域事件判断"是不是第一次"。
 *
 * ⚠️ 跟 `toTelemetry` 分开：这是**运营漏斗**的定义（什么算"做到了"），
 * 改漏斗口径时只动这里，不碰上面的映射。
 */
export function toFirstTime(e: DomainEvent): Mapped | null {
  switch (e.type) {
    case "workbench/open":
      return {
        name: "first_workbench_opened",
        props: {},
        once: "first_workbench_opened",
      };
    case "chat/send":
      // ⭐ 漏斗最关键的一步：用户**第一次真的聊上**（aha moment 门槛）
      return { name: "first_message_sent", props: {}, once: "first_message_sent" };
    default:
      return null;
  }
}
