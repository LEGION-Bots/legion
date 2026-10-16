import type { Agent, ChatMessage, ToolDescriptor } from "./contract";
import type {
  CommandArgs,
  CommandName,
  CommandResult,
  EventName,
  EventPayload,
  IpcAdapter,
  UnlistenFn,
} from "./types";

/**
 * mock 处理器表。
 *
 * 类型是「每个命令都必须有一个假实现」——在 contract.ts 里加一条命令，
 * 这里不补的话 TS 直接报错。这就保证 mock 永远与契约同步。
 */
export type MockHandlers = {
  [K in CommandName]: (
    args: CommandArgs<K>,
  ) => CommandResult<K> | Promise<CommandResult<K>>;
};

/**
 * mock 的全局配置。
 *
 * latency 默认 **0 = 确定性**（AGENTS.md §2.1）。想看 loading 态时，
 * 在 CDP 里 `__MOCK_CONFIG__.latency = 300` 即可，不要写死在 handler 里。
 */
export const mockConfig = { latency: 0 };

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const maybeDelay = () =>
  mockConfig.latency > 0 ? sleep(mockConfig.latency) : Promise.resolve();

/** 应用版本号（骨架期写死；将来 Rust 侧从 Cargo.toml 的 version 取） */
const APP_VERSION = "0.1.0";

export const mockHandlers: MockHandlers = {
  greet: async ({ name }) => {
    await maybeDelay();
    return `【MOCK】你好，${name || "匿名"}！这是假后端返回的，没有碰 Rust。`;
  },
  getVersion: async () => {
    await maybeDelay();
    return APP_VERSION;
  },
  /**
   * ⭐ mock 版的「发现 agent」—— **模拟扫目录的结果**。
   *
   * 真实现扫 `~/.legion/profiles/`（`legion-core`）；这里返回夹具，
   * 让快通道在浏览器里也能跑（**mock 的职责就是这个**，见 AGENTS.md §2.1）。
   */
  listAgents: async () => {
    await maybeDelay();
    return {
      root: "~/.legion/profiles（mock）",
      agents: mockAgents.map((a) => ({
        id: a.id,
        name: a.name,
        home: `~/.legion/profiles/${a.id}`,
      })),
    };
  },
  sendMessage: async ({ text }) => {
    await maybeDelay();
    // 真后端这里会启动一轮推理并推 agent:stream；mock 只回一个 id，
    // 事件由「场景播放器」显式驱动（见 $lib/chat/fixtures）
    return { messageId: `m-${text.length}-${Date.now()}` };
  },
  // ⚠️ 参数名是 agentId（不是 sessionId）—— 一个 agent 就是一段对话
  getMessages: async ({ agentId }) => {
    await maybeDelay();
    return mockMessages[agentId] ?? [];
  },
  /**
   * ⭐ **平台工具** —— mock 版。
   *
   * ⚠️ **必须与 `legion-core` 的 `PlatformToolset::legion_default()` 保持一致**
   * （跟 `mockAgents` ↔ `workbench/fixtures` 那条一样的纪律）。
   * 两处对不上 ⇒ 快通道看到的东西跟真环境不同 ⇒ 快通道就白跑了。
   *
   * （跨语言没法共享一个字面量，只能靠这条注释 + 改的时候两边一起改。）
   */
  listPlatformTools: async () => {
    await maybeDelay();
    return { tools: MOCK_PLATFORM_TOOLS };
  },
};

/**
 * 假平台工具列表（夹具 —— 每次一样）。
 *
 * ⚠️ 改这里时**同步改** `crates/legion-core/src/domain/toolset.rs`。
 */
export const MOCK_PLATFORM_TOOLS: ToolDescriptor[] = [
  {
    name: "legion_theme",
    description:
      "读取或切换 legion 界面的主题模式（auto / light / dark）。不带参数=读当前；带 mode 参数=切换（跟人在设置界面上点的是同一个实现）。",
  },
];

/**
 * 假 agent 列表（夹具，不是模拟器：每次返回一样）。
 *
 * ⚠️ 这里的 id 与 `$lib/workbench/fixtures` 的 agent id **必须一致** ——
 * 因为消息是按 agent id 取的。两处对不上，切 agent 就会拿到空历史。
 */
export const mockAgents: Agent[] = [
  {
    id: "adai",
    name: "阿呆",
    avatar: "呆",
    preview: "v6 稿我出好了，你看看",
    online: true,
    openTabs: ["wb-media", "wb-web"],
    pinnedTabs: ["wb-media"],
  },
  {
    id: "er",
    name: "er",
    avatar: "er",
    preview: "那个越界 bug 修完了",
    openTabs: ["wb-web"],
    pinnedTabs: ["wb-web"],
  },
  {
    id: "yue",
    name: "小月",
    avatar: "月",
    preview: "母版又改了一版",
    openTabs: [],
    pinnedTabs: [],
  },
];

/** 假聊天记录（按 agent id 索引；**它只是一个日志**，不是"会话"） */
export const mockMessages: Record<string, ChatMessage[]> = {
  adai: [
    {
      id: "a1",
      role: "user",
      content: "legion 的三栏骨架搭好了吗？",
      status: "done",
      toolCalls: [],
    },
    {
      id: "a2",
      role: "assistant",
      content: "搭好了，四栏：图标栏 / 会话列表 / 会话主区 / 右栏工作台。",
      status: "done",
      toolCalls: [],
    },
    {
      id: "a3",
      role: "assistant",
      content: "顺手验证了一下工作台的 iframe 隔离：",
      status: "done",
      toolCalls: [
        {
          name: "inspect_iframe",
          args: '{"selector":"iframe"}',
          result: 'sandbox="allow-forms allow-popups … allow-scripts"',
          status: "done",
        },
      ],
    },
    {
      id: "a4",
      role: "user",
      content: "搞定了，我们今天收工。",
      status: "done",
      toolCalls: [],
    },
    {
      id: "a5",
      role: "assistant",
      content: "收工，晚安 煊",
      status: "done",
      toolCalls: [],
    },
  ],
  er: [
    {
      id: "e0",
      role: "user",
      content: "上次说的那个方案，你看了吗？",
      status: "done",
      toolCalls: [],
    },
    {
      id: "e1",
      role: "assistant",
      content: "看了。我倾向先做只读那部分，写操作等权限模型定了再说。",
      status: "done",
      toolCalls: [],
    },
    {
      id: "e2",
      role: "user",
      content: "行，那就这么定。",
      status: "done",
      toolCalls: [],
    },
  ],
  yue: [
    {
      id: "y1",
      role: "user",
      content: "母版又改了一版，你帮我看看间距",
      status: "done",
      toolCalls: [],
    },
    {
      id: "y2",
      role: "assistant",
      content: "看了。你那个卡片间距是 12，旁边那组是 16，统一到 16 就齐了。",
      status: "done",
      toolCalls: [],
    },
  ],
};

// ---------- 事件总线（mock 的"后端主动推"）----------

type AnyHandler = (payload: unknown) => void;

/**
 * mock 事件总线：浏览器里没有后端，所以「推送」由我们**显式调用 emit** 完成。
 *
 * 这就是 AGENTS.md §2.1 说的「数据 + 显式的推进控制」——
 * 事件不是自己冒出来的（那是模拟器），是被 step() 一帧一帧推出来的。
 */
class MockBus {
  private listeners = new Map<string, Set<AnyHandler>>();

  on(event: string, handler: AnyHandler): UnlistenFn {
    if (!this.listeners.has(event)) this.listeners.set(event, new Set());
    this.listeners.get(event)!.add(handler);
    return () => this.off(event, handler);
  }

  off(event: string, handler: AnyHandler) {
    this.listeners.get(event)?.delete(handler);
  }

  /** 手动投递一个事件 —— 测试 / 回放控制调它 */
  emit<K extends EventName>(event: K, payload: EventPayload<K>) {
    this.listeners.get(event)?.forEach((h) => h(payload));
  }

  /** 已订阅者数量（断言用） */
  count(event: string): number {
    return this.listeners.get(event)?.size ?? 0;
  }

  clear() {
    this.listeners.clear();
  }
}

export const mockBus = new MockBus();

/**
 * 假数据适配器。可传 overrides 临时替换某条命令的返回，方便调 UI 边界态
 * （空列表 / 超长文本 / 报错）。
 */
export function createMockAdapter(
  overrides: Partial<MockHandlers> = {},
): IpcAdapter {
  const handlers = { ...mockHandlers, ...overrides };
  return {
    mode: "mock",
    call: ((cmd: CommandName, args: never) =>
      handlers[cmd](args)) as IpcAdapter["call"],
    listen: (async (event: string, handler: AnyHandler) =>
      mockBus.on(event, handler)) as IpcAdapter["listen"],
  };
}
