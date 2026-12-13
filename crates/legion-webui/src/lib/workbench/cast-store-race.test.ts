/**
 * ⭐ **关 app 原地重开定格 bug 的时序实证 + 串行化判据**（2026-12-13 煊复现）。
 *
 * # 现象
 * 在当前 agent 聊天，关掉 browser-cast app 再原地打开 ⇒ 投屏定格旧帧；
 * 地址栏能跳 b 站（导航通）、agent 侧浏览器真渲染 b 站，画面却不动（呈现断）。
 * 对照：关 app→切 agent→切回 / 不关 app 纯切 agent，两种都正常。
 *
 * # 根因（本文件实证）
 * 原地关开时 close(同 key) 与 start(同 key) 两条 IPC 并发、都不等回执：
 *   - CastApp effect:   untrack(() => void store.start(id).then(...))
 *   - CastApp cleanup:  untrack(() => void store.close(id))
 * 服务端 cast_start 第一步 shutdown(session)、cast_close 也是 shutdown(session)，
 * 同一 key。若 start 先建好会话/注册帧源、后到的 close 再 shutdown ⇒ 摘掉新会话、
 * 停帧泵 ⇒ 前端 byAgent 已是 ready(url) 但流已断 ⇒ 定格最后一帧。
 * 切 agent 正常是因为 close(旧id)/start(新id) 不同 key，关不到新会话。
 *
 * # 为什么能在 store 层实证（不需要 jsdom）
 * createCastStore 的 IPC 出口由调用方注入 ⇒ 这里用可控 deferred transport 精确
 * 控制每次 castStart/castClose 的完成时机，真跑 store 的时序。**每次 call 一个
 * 独立 gate；finish 会等 gate 出现**（串行化把 doStart 推到 microtask 之后，
 * 同步 finish 会扑空）——测试对「无串行化 / 有串行化」两种实现都能跑完，只靠
 * 事件发出顺序区分。vitest 走 SSR 不跑 Svelte 组件 effect，但 store 是纯 TS。
 * 实证的是「close/start 交错的 IPC 发出顺序」根因，不是组件生命周期
 * （后者靠真机三对照已坐实）。
 *
 * # 判据方向
 * 期望行为：同一 agent 原地关开，castStart IPC 必须在 castClose IPC **回执之后**
 * 才发出。无串行化时会红，串行化（方案 A）会绿。测试钉公开 API（start/close/get），
 * ground truth（events）来自 transport，非被测逻辑自产。
 */
import { describe, expect, it, vi } from "vitest";
import { createCastStore } from "./cast-store.svelte";
import type { IpcAdapter } from "$lib/ipc";

type Deferred<T> = {
  promise: Promise<T>;
  resolve: (v: T) => void;
};

function deferred<T>(): Deferred<T> {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

/**
 * 可控 transport：每次 call 新建独立 gate；finish 等待"最近一次未完成的 cmd"
 * 出现再回执（串行化把操作推到 microtask 后，必须等）。events 记录 IPC 发出与
 * 回执顺序 —— 这是判据的 ground truth。
 */
function gatedIpc() {
  const events: string[] = [];
  const gates: { cmd: string; gate: Deferred<unknown>; done: boolean }[] = [];
  const adapter = {
    mode: "mock" as const,
    call: vi.fn(async (cmd: string, _args: unknown) => {
      events.push(`call:${cmd}`);
      const gate = deferred<unknown>();
      gates.push({ cmd, gate, done: false });
      return gate.promise;
    }),
    listen: vi.fn(async () => () => {}),
  };
  const pending = (cmd: string) => [...gates].reverse().find((g) => g.cmd === cmd && !g.done);
  const finish = async (cmd: string, value?: unknown) => {
    for (let i = 0; i < 20; i++) {
      const target = pending(cmd);
      if (target) {
        target.done = true;
        events.push(`done:${cmd}`);
        target.gate.resolve(value);
        return;
      }
      await tick(); // 等串行链把这一步推出来
    }
    throw new Error(`no pending ${cmd} after wait; events=${events.join(",")}`);
  };
  return { adapter: adapter as unknown as IpcAdapter, events, finish };
}

describe("cast store 原地关开串行化（关 app 再开定格 bug）", () => {
  it("close 先调用、start 后调用：castStart 必须等 castClose 回执后才发出，最终停在 start 的 ready", async () => {
    const g = gatedIpc();
    const store = createCastStore(g.adapter);

    // 先开一路 ready（第一次打开 app）
    const first = store.start("yan");
    await g.finish("castStart", "http://x/api/cast?session=yan&gen=1");
    await first;
    expect(store.get("yan").status).toBe("ready");
    g.events.length = 0;

    // 原地关开：cleanup 的 close 先入链、effect 的 start 后入链，两条都不 await
    const pClose = store.close("yan");
    const pStart = store.start("yan");

    // 先回执 close（服务端 shutdown 旧会话），再回执 start（建新会话）—— 正确顺序。
    // 若没有串行化，castStart 会在 castClose 回执前就发出 ⇒ 下面断言红。
    await g.finish("castClose");
    await g.finish("castStart", "http://x/api/cast?session=yan&gen=2");
    await Promise.all([pClose, pStart]);

    expect(
      g.events.indexOf("call:castStart"),
      `事件序列=${g.events.join(",")}；castStart 在 castClose 回执前发出 ⇒ 服务端 start 先建、close 后摘 ⇒ 定格`,
    ).toBeGreaterThan(g.events.indexOf("done:castClose"));
    expect(store.get("yan").status).toBe("ready");
    expect(store.get("yan").castUrl).toContain("gen=2");
  });

  it("切 agent：不同 key 的 close/start 不互相阻塞（方案 A 不能引入跨 agent 串行）", async () => {
    const g = gatedIpc();
    const store = createCastStore(g.adapter);

    const a = store.start("agent-a");
    await g.finish("castStart", "http://x/api/cast?session=a");
    await a;
    const b = store.start("agent-b");
    await g.finish("castStart", "http://x/api/cast?session=b");
    await b;
    g.events.length = 0;

    // 切 agent：close(a) 与 start(b) 真并发（都不 await）。
    // 若实现成全局单链，start(b) 会排在未完成的 close(a) 后面 ⇒ castStart 根本不会发出。
    const pCloseA = store.close("agent-a");
    const pStartB = store.start("agent-b");
    // 只回执 b 的 castStart（a 的 close 仍悬着），b 必须能完成 —— 不同 key 不互阻。
    await g.finish("castStart", "http://x/api/cast?session=b&gen=2");
    const s = await pStartB;
    expect(s.status).toBe("ready");
    await g.finish("castClose");
    await pCloseA;
    expect(store.get("agent-a").status).toBe("idle");
  });
});
