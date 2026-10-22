import type { AgentStreamEvent } from "$lib/ipc";

/**
 * 场景夹具：一个场景 = 一串**按顺序发生的事件**（帧序列）。
 *
 * ⚠️ 关键设计（AGENTS.md §2.1）：
 *   - 帧序列是**死的数组**，不是「跑起来自己长的状态」
 *   - 推进由 step() **显式手动**完成，**不用 setInterval 自动滴**
 *     （自动滴 = 随机源，测试就没法断言了）
 *   - 所以「看到哪个状态」永远是确定的，不看运气
 *
 * 想看「吐到一半」？step() 到第 3 帧，停。不用等、不用运气。
 */

export type Scene = {
  /** 场景名（显示用） */
  label: string;
  /** 用户先发了什么 */
  userText: string;
  /** 事件帧序列 */
  frames: AgentStreamEvent[];
};

const MID = "m-fixture";

/** 辅助：把一段文本切成逐帧吐字（模拟 token 流） */
export function spell(text: string): AgentStreamEvent[] {
  return [...text].map((ch) => ({
    type: "delta" as const,
    messageId: MID,
    text: ch,
  }));
}

export const scenes: Record<string, Scene> = {
  plain: {
    label: "普通对话",
    userText: "你好",
    frames: [
      { type: "start", messageId: MID },
      ...spell("你好，我是 legion。"),
      { type: "done", messageId: MID },
    ],
  },

  long: {
    label: "超长文本",
    userText: "讲个长的",
    frames: [
      { type: "start", messageId: MID },
      ...spell(
        "这是一段用来测试换行、滚动和容器撑开行为的长文本。".repeat(6),
      ),
      { type: "done", messageId: MID },
    ],
  },

  tool: {
    label: "工具调用",
    userText: "查一下天气",
    frames: [
      { type: "start", messageId: MID },
      ...spell("我先查一下。"),
      {
        type: "tool_call",
        messageId: MID,
        callId: "call_1",
        name: "web_search",
        args: '{"q":"北京天气"}',
      },
      {
        type: "tool_result",
        messageId: MID,
        callId: "call_1",
        name: "web_search",
        result: "晴，18°C",
      },
      ...spell(" 今天北京晴，18 度。"),
      { type: "done", messageId: MID },
    ],
  },

  error: {
    label: "报错",
    userText: "触发个错误",
    frames: [
      { type: "start", messageId: MID },
      ...spell("正在处理"),
      { type: "error", messageId: MID, detail: "模型返回 429：请求过于频繁" },
    ],
  },
};

export type Player = {
  readonly scene: Scene;
  readonly index: number;
  readonly total: number;
  readonly done: boolean;
  /** 推一帧；推完返回 null */
  step(): AgentStreamEvent | null;
  reset(): void;
};

/**
 * 场景播放器：显式 step() 逐帧推。
 * 纯逻辑，无 timer、无随机 —— 可直接单测。
 */
export function createPlayer(scene: Scene): Player {
  let i = 0;
  return {
    scene,
    get index() {
      return i;
    },
    get total() {
      return scene.frames.length;
    },
    get done() {
      return i >= scene.frames.length;
    },
    step() {
      return scene.frames[i++] ?? null;
    },
    reset() {
      i = 0;
    },
  };
}
