/**
 * 沙箱代理地址的单测 —— ⚠️ **这条守的是一个踩过两次的真坑**。
 *
 * ## 坑是什么（2026-11-02 实测）
 *
 * `sandboxProxyUrl()` 要返回「跟宿主不同源」的地址，做法是拿回环别名互换：
 *
 *     http://localhost:1420   ≠   http://127.0.0.1:1420      ← 两个 origin ✓
 *
 * 上一版换的是 `localhost ↔ [::1]`。**那是错的** ——
 * **vite dev 只监听 IPv4**：
 *
 * ```text
 * $ lsof -nP -iTCP:1420 -sTCP:LISTEN
 * TCP 127.0.0.1:1420 (LISTEN)          ← 只有 IPv4
 *
 * $ curl http://127.0.0.1:1420/sandbox.html  → 200
 * $ curl http://[::1]:1420/sandbox.html      → 000
 * ```
 *
 * 后果：沙箱 iframe 加载失败，界面报
 * **「工作台挂载失败 —— 沙箱容器 5s 内没有报 ready」**。
 *
 * ⚠️ **那个报错在骗人**：读起来像「沙箱容器内部没握手」，
 * 实际是**入口压根没通**。入口不通和内部故障的症状一模一样。
 *
 * ## 为什么这个坑值得写单测
 *
 * `skill mcp-app-dev` §3 坑① **早就记了这条**（连 `lsof` + `curl` 的验证命令都写了），
 * 但**代码里没修** —— 结论存在文档，防线不存在代码。
 *
 * ⇒ 判据：**能靠测试守住的，不靠注释提醒**。
 * 注释没人读；测试会红。
 */

import { describe, expect, it } from "vitest";
import { loopbackAlias } from "./host";

describe("loopbackAlias —— 回环别名互换（沙箱要跟宿主不同源）", () => {
  it("localhost → 127.0.0.1", () => {
    expect(loopbackAlias("localhost")).toBe("127.0.0.1");
  });

  it("127.0.0.1 → localhost", () => {
    expect(loopbackAlias("127.0.0.1")).toBe("localhost");
  });

  /**
   * ⭐⭐ **核心断言**：绝不返回 IPv6 字面量。
   *
   * vite dev 只听 IPv4，`[::1]` 连不上 ⇒ 沙箱 iframe 加载失败
   * ⇒ 界面报「沙箱容器 5s 内没有报 ready」（假报错，实际是入口没通）。
   */
  it("⚠️ 绝不返回 IPv6 字面量（vite 只听 IPv4）", () => {
    for (const host of ["localhost", "127.0.0.1", "[::1]", "::1", "example.com"]) {
      const got = loopbackAlias(host);
      // 第二个参数是失败消息（vitest 支持）
      expect(
        got ?? "",
        `loopbackAlias("${host}") 返回了 ${got} —— IPv6 在 vite dev 下连不上`
      ).not.toContain("::");
    }
  });

  /**
   * ⭐ 返回值必须**真的不同**（否则「不同源」这个前提就没了，
   * 沙箱隔离白做）。
   */
  it("别名必须跟传入的不一样（否则同源，隔离失效）", () => {
    for (const host of ["localhost", "127.0.0.1"]) {
      expect(loopbackAlias(host)).not.toBe(host);
    }
  });

  /** 没有第二个别名可用时给 null（调用方降级），**不要硬编一个像样的地址** */
  it("其它主机名返回 null（生产 / 局域网没有第二个别名）", () => {
    for (const host of ["tauri.localhost", "192.168.1.10", "example.com", ""]) {
      expect(loopbackAlias(host)).toBeNull();
    }
  });
});
