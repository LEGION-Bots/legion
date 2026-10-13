import type {
  CommandArgs,
  CommandName,
  CommandResult,
  IpcAdapter,
} from "./types";

/**
 * mock 处理器表。
 *
 * 类型是「每个命令都必须有一个假实现」——在 contract.ts 里加一条命令，
 * 这里不补的话 TS 直接报错。这就保证了 mock 永远与契约同步，
 * 不会出现「契约加了、mock 忘了、浏览器里一测就炸」。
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
};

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
  };
}
