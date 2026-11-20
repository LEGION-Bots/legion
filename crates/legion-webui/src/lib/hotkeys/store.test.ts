/**
 * ⭐ **平台的「没问出来」分支**（issue #741）
 *
 * 这一条测的是**真链路**：`store.platform` → `store.label(id)` → 屏幕上那串字符。
 *
 * ## 为什么不能只测 `formatCombo(combo, "unknown")`
 *
 * `combo.test.ts` 那几条只证明「传 `"unknown"` 进去会出 `Ctrl+`」——
 * 但**没有证明 store 真的会传 `"unknown"`**。
 *
 * 病根就在默认参数上：`initialPlatform` 曾经默认 `"macos"`，
 * 而唯一纠它的 `osInfo` 调用在 App2 转正时丢了 ⇒ 真机上永远走 `"macos"` 分支。
 * 这个 bug **不管 combo.test 有多少条用例都是绿的**。
 *
 * ⇒ 所以这里必须实例化一个真 store，看它的 `platform` 和 `label()`。
 *
 * ⚠️ 负向验证（必做）：把 `store.svelte.ts` 的默认参数改回 `"macos"`，
 * 本文件前两条**必须变红**。只改变量名 / 只改注释不能让它变红 —— 那说明它测的是别的东西。
 */

import { describe, it, expect } from "vitest";
import { createHotkeyStore } from "./store.svelte";
import type { HotkeyStorage } from "./bindings";

/** 空存储：读不到配置 ⇒ 全用默认键位。不碰 IPC，纯内存。 */
function fakeStorage(): HotkeyStorage {
  return {
    load: async () => null,
    save: async () => {},
  };
}

describe("createHotkeyStore 的平台默认值（issue #741）", () => {
  it("⚠️ 没传平台时是 `unknown`，不是 `macos`", () => {
    const store = createHotkeyStore(fakeStorage());

    // 这条就是那个 bug 的判据：曾经这里是 "macos"，Windows 上永远出 ⌘
    expect(store.platform).toBe("unknown");
    expect(store.platform).not.toBe("macos");
  });

  it("★ 默认 store 渲染出来的快捷键是 `Ctrl+.`，不是 `⌘.`（截图那个 bug）", () => {
    const store = createHotkeyStore(fakeStorage());

    // 走完整的真链路：bindings 默认值 → formatCombo(…, platform)
    expect(store.label("chat.abort")).toBe("Ctrl+.");
    expect(store.label("settings.open")).toBe("Ctrl+,");
  });

  it("拿到真平台后能切成 mac 风格（`setPlatform` 这条路是通的）", () => {
    const store = createHotkeyStore(fakeStorage());
    store.setPlatform("macos");
    expect(store.label("chat.abort")).toBe("⌘.");
  });

  it("拿到 windows 也是 Ctrl 风格（跟 macOS 区分开）", () => {
    const store = createHotkeyStore(fakeStorage());
    store.setPlatform("windows");
    expect(store.label("chat.abort")).toBe("Ctrl+.");
  });
});

describe("registerHandler / hasHandler（issue #741 的派发契约）", () => {
  it("注册过的命令 hasHandler 为 true", () => {
    const store = createHotkeyStore(fakeStorage());
    expect(store.hasHandler("chat.abort")).toBe(false);

    const off = store.registerHandler("chat.abort", () => {});
    expect(store.hasHandler("chat.abort")).toBe(true);

    off();
    expect(store.hasHandler("chat.abort")).toBe(false);
  });

  it("⚠️ 解绑只在「还是我自己」时生效 —— 不能把后注册的删掉", () => {
    /*
     * 这不是理论问题：退出登录会销毁 `App`（`Root` 的 `{#if}` 是真卸载），
     * 重登时 `HotkeyHost` 重新注册。如果旧实例的 onDestroy 无脑 `delete`，
     * 会把**新实例**的 handler 删掉 ⇒ 快捷键整个失效，而且没有任何报错。
     *
     * 实现见 `store.svelte.ts::registerHandler` 里那句 `if (handlers.get(id) === fn)`。
     */
    const store = createHotkeyStore(fakeStorage());
    const offOld = store.registerHandler("chat.abort", () => {});
    store.registerHandler("chat.abort", () => {}); // 新的覆盖旧的

    offOld(); // 旧实例卸载 —— 不该动新的
    expect(store.hasHandler("chat.abort")).toBe(true);
  });

  it("exec 会真调到注册的函数", async () => {
    const store = createHotkeyStore(fakeStorage());
    let hits = 0;
    store.registerHandler("chat.abort", () => {
      hits++;
    });
    await store.exec("chat.abort");
    expect(hits).toBe(1);
  });

  it("没注册就 exec 是静默的（不抛）", async () => {
    const store = createHotkeyStore(fakeStorage());
    await expect(store.exec("chat.abort")).resolves.toBeUndefined();
  });
});
