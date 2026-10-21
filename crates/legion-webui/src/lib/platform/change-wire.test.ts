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
});
