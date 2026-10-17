import { describe, expect, it } from "vitest";
import { installWebPolyfills, polyfillReadableStreamAsyncIterator } from "./polyfills";

/**
 * polyfill 的测试。
 *
 * ⚠️ 注意这些测试**测不出"WKWebView 里能不能用"** ——
 * 它们跑在 Node（有原生实现）或浏览器（Chromium，也有）。
 *
 * 那为什么还要测？保护三件事：
 * 1. **幂等** —— 不能覆盖原生实现（否则在 Chromium 里可能更慢/行为不同）
 * 2. **装了之后真的能 `for await`**
 * 3. 流读完之后**锁被释放**（不然下一次读会挂）
 *
 * 「WKWebView 里生效」只能慢通道验 —— 这正是这个 bug 之前漏掉的原因。
 */
describe("installWebPolyfills", () => {
  it("幂等：重复装不覆盖已有实现", () => {
    installWebPolyfills();
    const first = (ReadableStream.prototype as unknown as Record<symbol, unknown>)[
      Symbol.asyncIterator
    ];
    installWebPolyfills();
    const second = (ReadableStream.prototype as unknown as Record<symbol, unknown>)[
      Symbol.asyncIterator
    ];
    expect(second).toBe(first);
  });

  it("装了之后 ReadableStream 能 for await（值按顺序、不丢不重）", async () => {
    installWebPolyfills();
    const stream = new ReadableStream({
      start(controller) {
        controller.enqueue("你");
        controller.enqueue("好");
        controller.enqueue("阿呆");
        controller.close();
      },
    });

    // ⚠️ 这里必须断言类型：TS 标准库**也没有**声明
    //    `ReadableStream[Symbol.asyncIterator]` ——
    //    这本身就是个佐证：这个 API 确实不属于"所有运行时都有"的那批。
    const got: unknown[] = [];
    for await (const v of stream as unknown as AsyncIterable<unknown>) got.push(v);
    expect(got).toEqual(["你", "好", "阿呆"]);
  });

  it("调用方提前 break 时也不卡住（锁会被释放）", async () => {
    installWebPolyfills();
    const stream = new ReadableStream({
      start(controller) {
        controller.enqueue(1);
        controller.enqueue(2);
        controller.enqueue(3);
        controller.close();
      },
    });

    for await (const v of stream as unknown as AsyncIterable<unknown>) {
      expect(v).toBe(1);
      break; // 只取第一个
    }

    // 关键：锁释放了才算正常 —— 否则这个流后续无法再被使用
    expect(stream.locked).toBe(false);
  });

  it("ReadableStream 不存在时不炸（防御 SSR / 老环境）", () => {
    // 这个测试只能在"没有 ReadableStream 的环境"里真验；
    // 这里至少保证调用不抛（内部有 typeof 检查）。
    expect(() => polyfillReadableStreamAsyncIterator()).not.toThrow();
  });
});
