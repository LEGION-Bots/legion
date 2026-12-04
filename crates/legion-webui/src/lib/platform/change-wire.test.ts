import { describe, expect, it, vi } from "vitest";
import { makeDomainDispatcher } from "./change-wire";

/**
 * 「某域数据变了 ⇒ 谁来刷新」只是**分发**，是纯逻辑 —— 所以能完整单测。
 *
 * ⚠️ 端到端那条（Rust emit → 前端 listen）**测不了就如实说**：
 * 它要真 Tauri 运行时的 IPC，也就是慢通道（macOS agent 验不了，人肉）。
 * 这里只保证**收到事件之后的分发是对的**。
 */
describe("makeDomainDispatcher", () => {
  it("已知域 ⇒ 调用对应的刷新器", () => {
    const refreshTodo = vi.fn();
    const dispatch = makeDomainDispatcher({ todo: refreshTodo });

    dispatch({ domain: "todo" });

    expect(refreshTodo).toHaveBeenCalledTimes(1);
  });

  it("⚠️ 未知域 ⇒ 不抛错、不连累别的域，但要报出来", () => {
    const refreshTodo = vi.fn();
    const onUnknown = vi.fn();
    const dispatch = makeDomainDispatcher({ todo: refreshTodo }, onUnknown);

    // 不抛错（一个域刷不了不该让整个事件处理挂掉）
    expect(() => dispatch({ domain: "mail" })).not.toThrow();

    // 但必须**报出来** —— 静默吞掉就等于「加了模块但界面永远不刷新」，
    // 而这种 bug 只有真环境才看得见（快通道 mock 不走 Rust）
    expect(onUnknown).toHaveBeenCalledWith("mail");
    expect(refreshTodo).not.toHaveBeenCalled();
  });

  /**
   * ⭐ 这条钉的是「多模块共存」：以后加 mail / browser 时，
   * 一条 todo 事件**不能**顺带刷 mail。
   */
  it("只刷对应的那个域，别的域不动", () => {
    const refreshTodo = vi.fn();
    const refreshMail = vi.fn();
    const dispatch = makeDomainDispatcher({ todo: refreshTodo, mail: refreshMail });

    dispatch({ domain: "mail" });

    expect(refreshMail).toHaveBeenCalledTimes(1);
    expect(refreshTodo).not.toHaveBeenCalled();
  });

  /**
   * ⭐ **事件要**原样**交给 handler**（2026-12-04）。
   *
   * `chat` 域靠 `agent` 分「你在看的这个跑完了」和「别的跑完了」——
   * 分发处把 payload 丢掉的话，`refreshCurrentChat` 永远拿不到归属，
   * 只能选「一律重读」或「一律不读」，两种都是错。
   */
  it("⭐ 把整条事件交给 handler（`agent` 不能在路上丢）", () => {
    const refreshChat = vi.fn();
    const dispatch = makeDomainDispatcher({ chat: refreshChat });

    // ⚠️ 用变量而不是字面量：`dispatch` 只声明了它消费的两个字段，
    //    但**运行时是同一个对象**透传 —— 这条断言同时钉住了那件事。
    const event = { domain: "chat", by: "agent", agent: "t2" };
    dispatch(event);

    expect(refreshChat).toHaveBeenCalledWith(event);
    expect(refreshChat).toHaveBeenCalledWith(
      expect.objectContaining({ agent: "t2" }),
    );
  });
});

// ══════════════════════════════════════════════════════════════
// ⭐ 接线测试（2026-11-17）—— 钉住一个**真的发生过**的回归
// ══════════════════════════════════════════════════════════════
//
// `wireDomainChanges()` 在 `92fa69b`（2026-10-21）引入时挂在旧 `App.svelte` 里。
// 而 `2288c0a`（App2 转正）把整个旧文件删了 —— **这个调用跟着一起没了**，
// 新 App 里没补。于是 `domain:changed` 这条跨进程通道**断了将近一周**，
// 而所有闸门都是绿的（它不报错，只是永远不触发）。
//
// ⇒ 判据：**「机制存在」和「机制被接上」是两件事**，后者必须被测钉住。

// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；本仓库没装 @types/node，
//   同 `bubble-css.test.ts` 的注释）
import { readFileSync } from "node:fs";
import { DOMAIN_HANDLERS } from "./change-wire";

describe("⭐ 接线必须真的接上（不是只把机制写好）", () => {
  const app = readFileSync(new URL("../../App.svelte", import.meta.url), "utf8");

  it("App.svelte 真的把 `chat` 域接上了（不是只把机制写好）", () => {
    // 只断言「这个词出现过」不够 —— 注释里也提到它。要断言**调用形态**。
    // ⚠️ 2026-12-04 起它带参数了（`chat` 的刷新器要 App 的状态），
    //    所以这里钉的是「带对象调」，不是「裸调」。
    expect(app).toMatch(/unwireChanges\s*=\s*await\s+wireDomainChanges\(\{/);
    expect(app).toMatch(/chat:\s*\(e\)\s*=>/);
  });

  it("退出时要取消订阅（不然监听泄漏）", () => {
    expect(app).toContain("unwireChanges?.()");
  });

  it("挂了之后要能冲刷到 models 域（#612 之后的清单推送）", () => {
    expect(Object.keys(DOMAIN_HANDLERS)).toContain("models");
  });
});

// ══════════════════════════════════════════════════════════════
// ⭐ 端到端（前端这半边）：事件真的能刷新到 store
// ══════════════════════════════════════════════════════════════
//
// 上一条测的是「App 里调了它」；这条测的是「调了之后**真的有用**」——
// 从 `wireDomainChanges` 注册 → mockBus 发事件 → dispatcher → store 重新读，
// 整条前端链路都走真的（只有最外层那个「Rust 的 emit」是模拟的）。
//
// ⚠️ **真 Tauri 的 emit → listen 这一段仍然没验**（要慢通道 / 真机）。
//    但那一段是 Tauri 的既有能力，不是我们写的逻辑；我们写的是分发和刷新。

import { ipc, mockBus } from "$lib/ipc";
import { modelsStore } from "$lib/models/store.svelte";
import { wireDomainChanges as wire } from "./change-wire";

describe("⭐ 一条 models 事件真的会把清单刷出来", () => {
  it("收到 domain:changed(models) ⇒ **真的又调了一次** listModels", async () => {
    // ⚠️⚠️ 第一版这条断言的是「事件之后 choices 非空」—— 那是**假绿**：
    //     前面已经 `load()` 过一次，choices 本来就有数据，
    //     就算 handler 完全没登记，断言照样过（负向验证当场抓出来的）。
    //
    // ⇒ 正确的判据是**「事件之后发生了新的一次读取」**，而不是「现在有数据」。
    //    判据：**测「因果」不能测「状态」** —— 状态可能早就那样了。
    const unwire = await wire();
    try {
      await modelsStore.load(); // 先踏平：确保之前的读都跑完
      const spy = vi.spyOn(ipc, "call");
      const readsBefore = 0;

      mockBus.emit("domain:changed", { domain: "models", by: "system" });
      // listen 是同步回调，而 handler 里 `void store.load()` 是异步的 ⇒ 等一轮
      await new Promise((r) => setTimeout(r, 0));

      const listCalls = spy.mock.calls.filter((c) => c[0] === "listModels").length;
      expect(listCalls).toBeGreaterThan(readsBefore);

      spy.mockRestore();
    } finally {
      unwire();
    }
  });
});
