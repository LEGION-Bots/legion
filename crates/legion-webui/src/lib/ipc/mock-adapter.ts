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

export const mockHandlers: MockHandlers = {
  greet: async ({ name }) => {
    await maybeDelay();
    return `【MOCK】你好，${name || "匿名"}！这是假后端返回的，没有碰 Rust。`;
  },
  sendMessage: async ({ text }) => {
    await maybeDelay();
    // 真后端这里会启动一轮推理并推 agent:stream；mock 只回一个 id，
    // 事件由「场景播放器」显式驱动（见 $lib/chat/fixtures）
    return { messageId: `m-${text.length}-${Date.now()}` };
  },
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
