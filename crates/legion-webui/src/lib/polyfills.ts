/**
 * ⭐ **WKWebView（JavaScriptCore）缺的 Web API polyfill**。
 *
 * ## 为什么需要（2026-10-17 慢通道实测）
 *
 * pdf.js 6.4 用了两个「Chromium 有、Safari/WKWebView 没有」的东西：
 *
 * | API | 在哪用 | 缺了会怎样 |
 * |---|---|---|
 * | `Map.prototype.getOrInsertComputed` | 内部缓存 | 抛 `is not a function`，整页空白 |
 * | `ReadableStream[Symbol.asyncIterator]` | `getTextContent()` 里 `for await` | 取文字失败 |
 *
 * 第一个靠 `pdfjs-dist/legacy/build/`（自带 core-js 风格 polyfill）解决。
 * 第二个 legacy build 也**没管**（它不是"语法降级"能解决的，是运行时 API）⇒ 这里补。
 *
 * ## ⚠️ 关键教训
 *
 * **快通道（Chromium）永远发现不了这类问题** ——
 * 它有的 API WKWebView 不一定有。所以「快通道全绿」不等于「真环境能用」，
 * 这类 bug 只有慢通道能暴露（AGENTS.md §1.5）。
 *
 * ## 这些 polyfill 是幂等的
 *
 * 已经有了就跳过 —— Chromium 里跑也不会覆盖原生实现。
 */

/**
 * `ReadableStream` 支持 `for await...of`。
 *
 * 提案：https://github.com/whatwg/streams（async iteration over streams）
 * Chromium 124+ 支持；Safari 17.x 起才有 —— 旧一点的 WKWebView 没有。
 */
export function polyfillReadableStreamAsyncIterator(): void {
  if (typeof ReadableStream === "undefined") return;

  const proto = ReadableStream.prototype as unknown as Record<symbol, unknown>;
  if (proto[Symbol.asyncIterator]) return; // 已经有了

  proto[Symbol.asyncIterator] = async function* (
    this: ReadableStream,
  ): AsyncGenerator<unknown, void, unknown> {
    const reader = this.getReader();
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) return;
        yield value;
      }
    } finally {
      // 无论正常结束还是调用方 break，都放开锁（否则流会一直占着）
      try {
        reader.releaseLock();
      } catch {
        // 已经释放过就忽略
      }
    }
  };
}

/** 一次性装好所有 polyfill（在 import pdf.js **之前**调）。 */
export function installWebPolyfills(): void {
  polyfillReadableStreamAsyncIterator();
}
