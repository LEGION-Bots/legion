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

const delta = (agentId: string | undefined, text: string, iter = 1): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "delta",
  turnId: "t1#1",
  iter,
  text,
});

const turnStart = (agentId: string | undefined): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "turnStart",
  turnId: "t1#1",
});

/**
 * `iterStart` —— ⭐ 新的一次迭代开始。
 *
 * 2026-11-12 之前这个测试文件里没有它，因为旧实现**根本不看 iterStart**
 * （整轮一个 buffer）—— 而那正是那个 bug 的来源，见下面「跨 iter 不累积」那条。
 */
const iterStart = (agentId: string | undefined, iter = 2): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "iterStart",
  turnId: "t1#1",
  iter,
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

const thinking = (agentId: string, text: string, iter = 1): AgentStreamEvent => ({
  agentId,
  type: "thinkingDelta",
  turnId: "t1#1",
  iter,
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

  it("**压成单行**（换行变空格）—— 跟聊天区折叠块的取法一致", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "第一行\n第二"));
    mockBus.emit("agent:stream", delta("t1", "行\n第三行"));
    // ⚠️ 是「第一行 第二行 第三行」不是「第三行」——
    //    取法复用 trace.ts 的 clamp()：压成单行 + 取开头，
    //    这样侧栏和聊天区折叠块显示的是**同一句话**（煊 2026-11-12 要的）。
    expect(murmur.of("t1")?.text).toBe("第一行 第二行 第三行");
  });

  it("超过 MURMUR_MAX(64) 从头截断，留 `…`", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "a".repeat(500)));
    const got = murmur.of("t1")?.text ?? "";
    // ⚠️ 留的是**开头**（一句话的开头就是「它在说什么」），
    //    不是尾巴 —— 旧实现取尾巴，结果被 CSS 从右边截断后还是开头，
    //    绕一圈等于没改（见 murmur.svelte.ts 里 ITER_BUFFER_MAX 那段）。
    expect(got).toHaveLength(64);
    expect(got.endsWith("…")).toBe(true);
    expect(got).toBe("a".repeat(63) + "…");
  });

  /**
   * ⭐⭐ **这条是这个文件里最重要的回归测试**（2026-11-12 煊实测报的 bug）
   *
   * 症状：右侧聊天已经跑到第 3 个 iter 了，侧栏还停在 iter1 那句。
   *
   * 根因：旧实现把**整轮**的正文 append 到一个 buffer 里，
   * 然后被 CSS 的 `truncate`（从右边省略）截掉 —— 用户永远看到最开头。
   *
   * 正解：跟聊天区折叠块一样，**每个 iter 一条**（`iterStart` 清 buffer）。
   */
  it("⭐⭐ 跨 iter **不累积** —— 新 iter 一到，侧栏整个换掉", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "我看清楚了。先别猜 —— 对着本地 shadcn 的 dialog 组件比。"));
    expect(murmur.of("t1")?.text).toContain("我看清楚了");

    // 第二个 iter —— 这才是用户要看到的那句
    mockBus.emit("agent:stream", iterStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "找到了关键嫌疑：我们不引 preflight。"));

    const got = murmur.of("t1")?.text ?? "";
    expect(got).toContain("找到了关键嫌疑");
    // ⚠️ 关键断言：**旧 iter 的话不能还在**
    expect(got).not.toContain("我看清楚了");
  });

  it("新 iter 还没说话时，侧栏**保留**上一句（不闪白）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "上一句"));
    mockBus.emit("agent:stream", iterStart("t1")); // 新 iter 先跑工具，还没说话
    expect(murmur.of("t1")?.text).toBe("上一句");
  });

  it("有正文时 thinking **不覆盖**正文（正文优先）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "正文"));
    mockBus.emit("agent:stream", thinking("t1", "我在想……"));
    expect(murmur.of("t1")?.text).toBe("正文");
  });

  it("toolCall **不进** murmur（工具是流水账，不是「它在想什么」）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", toolCall("t1"));
    expect(murmur.of("t1")?.text).toBe("");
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

  it("行尾一堆空白 ⇒ 压成单行后**不留多余空格**、也不留空", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "第一行\n第二行  \r\n\t\n"));
    // clamp() 先 replace(/\s+/g, " ") 再 trim ⇒ 换行全变一个空格、尾部不留白
    expect(murmur.of("t1")?.text).toBe("第一行 第二行");
  });
});

describe("murmur · 回填（hydrate）", () => {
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

  it("⭐ 启动时回填「上次说到哪」—— 不是空的", () => {
    // 模拟 onMount 里那个 hydrateMurmur()
    murmur.hydrate("t1", "上次我说的最后一句\n");
    const got = murmur.of("t1")?.text ?? "";
    expect(got).toContain("上次我说的最后一句");
    expect(murmur.of("t1")?.streaming).toBe(false);
  });

  it("回填也走同一套 clamp（压成单行 + 截断）—— 跟实时那条长得一样", () => {
    murmur.hydrate("t1", "第一行\n第二行");
    // ⚠️ 不能是「第二行」—— 回填如果另发明一种截法，
    //    同一轮内容「重启前」和「重启后」会显示得不一样。
    expect(murmur.of("t1")?.text).toBe("第一行 第二行");
  });

  it("回填 **不覆盖** 已经在实时更新的那个", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "正在说的这句"));

    murmur.hydrate("t1", "库里的旧内容");

    expect(murmur.of("t1")?.text).toBe("正在说的这句");
  });

  it("`lastReply` 是 undefined（那一轮没正文）⇒ 不写，留给渲染层显示「空闲中…」", () => {
    murmur.hydrate("t1", undefined);
    expect(murmur.of("t1")).toBeUndefined();
  });

  it("回填 **不动红点** —— 「之前说过什么」和「有没有新消息没看」是两件事", () => {
    murmur.hydrate("t1", "上次说的");
    expect(murmur.of("t1")?.pending).toBe(false);
  });
});

/**
 * 思维链回退（issue #582）。
 *
 * 守的是「侧栏和聊天区折叠块取的是**同一句话**」这条纪律 ——
 * 它原来只实现了正文那一个分支，而实测 **72% 的 iter 没有正文**。
 *
 * ⇒ 下面每一条都是那个 bug 的一个面：
 * - 只有 thinking 的 iter 必须**也推进**（否则整轮不动）
 * - 取**末句**不是开头（思维链开头永远是同一句「用户说…」，取开头等于永远不变）
 * - 正文优先是**持续**的（先 thinking 后 delta 要压上来，反之不能被拉回去）
 * - `iterStart` **两个 buffer 一起清**（只清一个会拼出一句不存在的话）
 */
describe("murmur · 思维链回退（issue #582）", () => {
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

  it("⭐⭐ 只有 thinking 的 iter **也要推进** —— 这是那个 bug 的正身", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1"));
    // 一句正文都没有，全程只有思维链（实测 72% 的 iter 长这样）
    mockBus.emit("agent:stream", thinking("t1", "用户问的是端口。"));
    expect(murmur.of("t1")?.text).toBe("用户问的是端口。");

    mockBus.emit("agent:stream", thinking("t1", "先看 status 拿端口。"));
    expect(murmur.of("t1")?.text).toBe("先看 status 拿端口。");
  });

  it("取**末句**不是开头 —— 思维链开头永远是同一句", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", thinking("t1", "用户问的是端口。先查两处。"));
    // 开头取的话永远停在「用户问的是端口」，一百跳都不变
    expect(murmur.of("t1")?.text).toBe("先查两处。");
  });

  it("跨 delta 边界：只取**最后完整的那一句**", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", thinking("t1", "先看 status。"));
    mockBus.emit("agent:stream", thinking("t1", "再对着本地配置比。"));
    expect(murmur.of("t1")?.text).toBe("再对着本地配置比。");
  });

  it("同一 iter 内先 thinking 后 delta ⇒ **正文压上来**", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1"));
    mockBus.emit("agent:stream", thinking("t1", "先看两处。"));
    expect(murmur.of("t1")?.text).toBe("先看两处。");

    mockBus.emit("agent:stream", delta("t1", "两端不一致。"));
    expect(murmur.of("t1")?.text).toBe("两端不一致。");
  });

  it("同一 iter 内先 delta 后 thinking ⇒ **正文不被拉回去**", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", delta("t1", "正文。"));
    mockBus.emit("agent:stream", thinking("t1", "内部草稿。"));
    expect(murmur.of("t1")?.text).toBe("正文。");
  });

  it("⭐ iterStart **两个 buffer 一起清** —— 新 iter 不会拼上上一跳的末句", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1", 1));
    mockBus.emit("agent:stream", thinking("t1", "上一跳的末句。"));

    mockBus.emit("agent:stream", iterStart("t1", 2));
    mockBus.emit("agent:stream", thinking("t1", "新一跳", 2));

    const got = murmur.of("t1")?.text ?? "";
    expect(got).toBe("新一跳");
    // ⚠️ 只清 iterBuf 不清 thinkBuf 的话，这里会是「上一跳的末句。新一跳」
    expect(got).not.toContain("上一跳的末句");
  });

  it("新 iter 的第一段 thinking 还没来 ⇒ **保留上一句**（不闪白，跟正文同口径）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1", 1));
    mockBus.emit("agent:stream", thinking("t1", "上一跳。"));
    mockBus.emit("agent:stream", iterStart("t1", 2));
    expect(murmur.of("t1")?.text).toBe("上一跳。");
  });

  it("只有空白的 thinking ⇒ 不写空串（宁可没有也不闪白）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", thinking("t1", "  \n\t "));
    expect(murmur.of("t1")?.text).toBe("");
  });

  it("thinking 也走 MURMUR_MAX 截断（跟正文同一把尺）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", thinking("t1", "b".repeat(500)));
    expect(murmur.of("t1")?.text).toHaveLength(64);
  });

  /* ── iter 计数（同一 issue 的后半） ── */

  it("⭐ iter 用**事件自带的编号**，不自己数", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1", 7));
    expect(murmur.of("t1")?.iter).toBe(7);

    // ⚠️ 跳号也跟得上（中途漏收 iterStart 时，delta 自己带的就是权威值）
    mockBus.emit("agent:stream", delta("t1", "正文", 8));
    expect(murmur.of("t1")?.iter).toBe(8);
  });

  it("thinkingDelta 也带 iter（只有思维链的那一跳数字也得走）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", thinking("t1", "先看一眼。", 5));
    expect(murmur.of("t1")?.iter).toBe(5);
  });

  it("done 之后 iter **保留** —— 「这一轮跑了 23 跳」是它留下的痕迹", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    mockBus.emit("agent:stream", iterStart("t1", 23));
    mockBus.emit("agent:stream", done("t1"));
    expect(murmur.of("t1")?.iter).toBe(23);
    expect(murmur.of("t1")?.streaming).toBe(false);
  });

  it("从没收到过带 iter 的事件 ⇒ `undefined`（渲染层不占位）", () => {
    mockBus.emit("agent:stream", turnStart("t1"));
    expect(murmur.of("t1")?.iter).toBeUndefined();
  });
});
