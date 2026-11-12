import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { mockBus } from "$lib/ipc";
import type { AgentStreamEvent } from "$lib/ipc";
import { createMurmurStore } from "./murmur.svelte";

/**
 * `murmur` store 的测试（issue #414）。
 *
 * 守的是两件最容易悄悄坏掉的事：
 *
 * 1. **「最新一行」算得对不对** —— 它依赖尾缓冲 + `lastIndexOf`，
 *    稍微改一下（比如换回 `split("\n").pop()`）语义看着没变、边界会变。
 * 2. **红点状态机** —— 「正在看就不出 / 点开就消」是煊拍板的行为，
 *    改这里必须让测试红。
 *
 * ⚠️ 全都走**真事件入口**（`mockBus.emit` → `ipc.listen` → `route()`），
 * 跟 `chatStore.test.ts` 一个口径。
 */

const delta = (agentId: string | undefined, text: string): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "delta",
  turnId: "t1#1",
  iter: 1,
  text,
});

const turnStart = (agentId: string | undefined): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "turnStart",
  turnId: "t1#1",
});

const done = (agentId: string | undefined): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "done",
  turnId: "t1#1",
});

const error = (agentId: string | undefined): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "error",
  turnId: "t1#1",
  detail: "boom",
});

const thinking = (agentId: string, text: string): AgentStreamEvent => ({
  agentId,
  type: "thinkingDelta",
  turnId: "t1#1",
  iter: 1,
  text,
});

const toolCall = (agentId: string): AgentStreamEvent => ({
  agentId,
  type: "toolCall",
  turnId: "t1#1",
  iter: 1,
  callId: "c1",
  name: "bash",
  args: "{}",
});

describe("murmur · 最新一行", () => {
  let murmur: ReturnType<typeof createMurmurStore>;

  beforeEach(async () => {
    mockBus.clear();
    murmur = createMurmurStore();
    await murmur.connect();
  });

  afterEach(() => {
    murmur.disconnect();
    mockBus.clear();
  });

  it("多段 delta 拼成同一行", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "我先看"));
    mockBus.emit("agent:stream", delta("t1", "一下配置"));
    expect(murmur.of("t1")?.text).toBe("我先看一下配置");
  });

  it("取最后一个换行之后的那段", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "第一行\n第二"));
    mockBus.emit("agent:stream", delta("t1", "行\n第三行"));
    expect(murmur.of("t1")?.text).toBe("第三行");
  });

  it("换行后还没吐内容的空行**不覆盖**上一句（否则侧栏会闪白）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "说完了这句\n"));
    expect(murmur.of("t1")?.text).toBe("说完了这句");

    // 空行之后的第一段内容才覆盖
    mockBus.emit("agent:stream", delta("t1", "下一句"));
    expect(murmur.of("t1")?.text).toBe("下一句");
  });

  it("超过 200 字只留尾巴", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "a".repeat(500)));
    const got = murmur.of("t1")?.text ?? "";
    expect(got).toHaveLength(200);
    // ⚠️ 留的是**尾巴**不是开头 —— 侧栏要「最新」，不是「最早」
    expect(got).toBe("a".repeat(200));
  });

  it("一行的内容跨 512 字尾缓冲也不裂（超过缓冲后仍只认最后一行）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    // 先吐 600 字（超过 TAIL_CHARS=512），再换行 + 新内容
    mockBus.emit("agent:stream", delta("t1", "x".repeat(600)));
    mockBus.emit("agent:stream", delta("t1", "\n新的这句"));
    expect(murmur.of("t1")?.text).toBe("新的这句");
  });

  it("thinkingDelta / toolCall **不进** murmur（只取正文）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "正文"));
    mockBus.emit("agent:stream", thinking("t1", "我在想……"));
    mockBus.emit("agent:stream", toolCall("t1"));
    expect(murmur.of("t1")?.text).toBe("正文");
  });

  it("turnStart 清尾缓冲：新一轮从零算「最后一行」", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "上轮\n说完"));

    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "这轮"));
    expect(murmur.of("t1")?.text).toBe("这轮");
  });

  it("done 之后 text **不清**（侧栏要留「它最后说了啥」）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "干完了"));
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.text).toBe("干完了");
    expect(murmur.of("t1")?.streaming).toBe(false);
  });

  it("没说过话的 agent 返回 undefined（渲染层自己决定显示什么）", () => {
    expect(murmur.of("没出现过的")).toBeUndefined();
  });

  it("缺 agentId 的事件直接丢弃，不猜归属", () => {
    mockBus.emit("agent:stream", turnStart(undefined));
    mockBus.emit("agent:stream", delta(undefined, "不知道是谁的"));
    expect(murmur.of("t1")).toBeUndefined();
  });
});

describe("murmur · 红点状态机", () => {
  let murmur: ReturnType<typeof createMurmurStore>;

  beforeEach(async () => {
    mockBus.clear();
    murmur = createMurmurStore();
    await murmur.connect();
  });

  afterEach(() => {
    murmur.disconnect();
    mockBus.clear();
  });

  it("**没在看**它就跑完 ⇒ 出红点", () => {
    murmur.setCurrent("t2");
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "干完了"));
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.pending).toBe(true);
  });

  it("**正在看**它跑完 ⇒ 不出红点（看着还冒红点是噪音）", () => {
    murmur.setCurrent("t1");
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "干完了"));
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.pending).toBe(false);
  });

  it("**切走之后**才跑完 ⇒ 出红点（切走那一刻不在看了）", () => {
    murmur.setCurrent("t1");
    mockBus.emit("agent:stream", turnStart("t1"));
    murmur.setCurrent("t2"); // 用户切走
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.pending).toBe(true);
  });

  it("点开就消：setCurrent 把红点清掉", () => {
    murmur.setCurrent("t2");
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.pending).toBe(true);

    murmur.setCurrent("t1");
    expect(murmur.of("t1")?.pending).toBe(false);
  });

  it("`error` 收尾同样出红点（跑挂了更该回来看）", () => {
    murmur.setCurrent("t2");
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", error("t1"));
    expect(murmur.of("t1")?.pending).toBe(true);
    expect(murmur.of("t1")?.streaming).toBe(false);
  });

  it("一轮**只有工具调用、没有正文**也照样出红点（「干完了」和「说了啥」是两件事）", () => {
    murmur.setCurrent("t2");
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", toolCall("t1"));
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.pending).toBe(true);
    expect(murmur.of("t1")?.text).toBe("");
  });

  it("两个 agent 各记各的，红点不串台", () => {
    murmur.setCurrent("t1");
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", turnStart("t2"));
    mockBus.emit("agent:stream", done("t1")); // 正在看 t1 ⇒ 不标
    mockBus.emit("agent:stream", done("t2")); // 没在看 t2 ⇒ 标
    expect(murmur.of("t1")?.pending).toBe(false);
    expect(murmur.of("t2")?.pending).toBe(true);
  });
});

describe("murmur · 空内容的边界", () => {
  let murmur: ReturnType<typeof createMurmurStore>;

  beforeEach(async () => {
    mockBus.clear();
    murmur = createMurmurStore();
    await murmur.connect();
  });

  afterEach(() => {
    murmur.disconnect();
    mockBus.clear();
  });

  it("开头就吐空行 ⇒ 不写空串进 text（宁可没有，也不闪白）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "\n\n  \n"));
    expect(murmur.of("t1")?.text).toBe("");
  });

  it("行尾一堆空白 ⇒ 仍取到那一行有内容的", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "第一行\n第二行  \r\n\t\n"));
    expect(murmur.of("t1")?.text).toBe("第二行");
  });
});
