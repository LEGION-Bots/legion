/**
 * 聊天痕迹（trace）的**呈现模型** —— 纯函数，不碰 DOM。
 *
 * 设计稿：`docs/design/feature/chat-trace/v4-fixed-window-rules.html`
 *
 * # 一句话形状
 *
 * ```text
 * ┌─ 折叠（32px）─────────────────────────────────────────────────┐
 * │ ▶ 在想先找 reducer 里怎么配对 tool_result   46 steps · 1 failed │
 * └──────────────────────────────────────────────────────────────┘
 * ┌─ 展开（固定窗）───────────────────────────────────────────────┐
 * │ 在想先找 reducer 里怎么配对 tool_result                       │
 * │ ↳ › bash command="cargo test --workspace 2>&1 | tail -40" 8.2s │
 * │ ↳ › read path="crates/legion-core/src/fs_profile_store.rs" 0.1s│
 * │ ────────────────────────────────────────────────────────────  │
 * │ ✕ bash command="cargo fmt --all -- --check"  3.8s   ← 失败条   │
 * └──────────────────────────────────────────────────────────────┘
 * （窗下面才是**汇报**正文，一直在、永远可见）
 * ```
 *
 * # 六条判据（来自设计稿，每条都有实测依据）
 *
 * | # | 判据 | 为什么 |
 * |---|---|---|
 * | ① | **纯聊天轮次不出 trace** | t1 真实数据：10 轮里 4 轮 tools=0；给「今天怎么样？」顶一条 32px 的条是噪音 |
 * | ② | **汇报边界冻结判定** | 流式时「最后一段」一直在变，每帧重算会让刚移出去的段落被吸回窗里（视觉弹跳） |
 * | ③ | **失败项始终可见** | 标题红字能*告诉你*有失败，不能*让你看到*失败 ⇒ 失败条脱离滚动流钉在窗底 |
 * | ④ | **窗内不显示 iter 标签** | 固定窗 + 自动滚之后，「第几次 LLM 调用」是噪音 |
 * | ⑤ | **折叠态只轮播 murmur** | toolcall 是机器签名，这一行用户想看的是「agent 在想什么」 |
 * | ⑥ | **展开列表：murmur 独立行 + 每 tool 一行** | 把 murmur 当第一个 tool 的前缀，读起来像「murmur 只属于那个 tool」 |
 */

import type { AssistantTurn, MessagePart, ThinkingPart, ToolPart } from "$lib/ipc/contract";

// ══════════════════════════════════════════════════════════════
//  形状
// ══════════════════════════════════════════════════════════════

/** 一条 murmur —— 一个 iter 的「组标题」（agent 在想/在说什么，人话） */
export type TraceMurmur = {
  kind: "murmur";
  text: string;
};

/** 一次工具调用 */
export type TraceTool = {
  kind: "tool";
  name: string;
  /**
   * 签名 —— `key="value"` 形式（`command="cargo test"` / `path="src/x.rs"`）。
   *
   * ⚠️ 不是原始的 `args` JSON 串：那个带引号转义、还可能是多行的，
   * 一行里显示不下（真实数据：`{"command": "cd ~/Documents/legion && echo ..."}`）。
   */
  sig: string;
  /** 原始参数（展开的 tool 详情还要用） */
  args: string;
  /** 耗时（毫秒）；running 时没有 */
  elapsedMs?: number;
  /**
   * 这个工具什么时候开始跑的（`performance.now()` 基准）—— #583。
   *
   * ⚠️ 跟 `elapsedMs` 是**同一件事的两个阶段**：
   * · running 期间：只有 `startedAt`，界面靠它每秒算「跑了多久」
   * · done/error 之后：`elapsedMs` 是真值，`startedAt` 不再用
   *
   * 缺失（历史消息 / 中途重连）⇒ **不显示数字**，不编 0。
   */
  startedAt?: number;
  /** `running` / `done` / `error` */
  status: ToolPart["status"];
  /** 结果/详情（只有点开某条工具时才看） */
  detail?: string;
  result?: string;
  callId: string;
};

export type TraceEvent = TraceMurmur | TraceTool;

export type TraceModel = {
  /**
   * **要不要画 trace**。
   *
   * ⚠️ 判据 ①：没有任何工具调用、也没有思维链 ⇒ false（纯聊天轮次）。
   * 给「今天怎么样？」顶一条 0 steps 的条是纯噪音。
   */
  hasTrace: boolean;

  /** 拍平成一条事件流（murmur 行 + tool 行），窗内就渲染它 */
  events: TraceEvent[];

  /**
   * **汇报** —— 露在窗外面、永远可见的那段正文。
   *
   * `undefined` = 这一轮没有汇报（任务没跑完 / 失败 / 纯工具轮）。
   *
   * ⚠️ 这是**当前时刻**的内容，流式时会一直增长。
   *    要「冻结判定」的话，冻的是 `reportIterIndex`，**不是这个字符串**
   *    （踩过：冻了字符串 ⇒ 汇报只显示开头几个字，切换 agent 才刷出来）。
   */
  report: string | undefined;

  /**
   * 汇报来自哪个 iter（`Iter.index`）。`undefined` = 没有汇报。
   *
   * ⭐ 这是**冻结判定**该用的值：
   *   - 它一旦定了就不会变（同一个 iter 一直是汇报）
   *   - 但 `report` 的内容会随流式增长
   *   - 冻 index + 实时读内容 ⇒ 既有稳定判定，又不会冻住文字
   */
  reportIterIndex: number | undefined;

  /** 折叠态轮播的内容（每组的 murmur，按出现顺序） */
  murmurs: string[];

  /** 统计（给 meta 行用） */
  toolCount: number;
  failedCount: number;
  /** 第一个失败的工具（给失败条用）；没有则 undefined */
  firstFailed: TraceTool | undefined;
  /** 整轮的耗时（ms）；由调用方传 message.elapsedMs 时才有 */
  elapsedMs?: number;
};

// ══════════════════════════════════════════════════════════════
//  murmur 的取法
// ══════════════════════════════════════════════════════════════

/** murmur 最长多少字（超出截断加 …）。一行宽约 40 汉字，留点余量 */
export const MURMUR_MAX = 64;

/**
 * 切句用的正则。
 *
 * ⚠️ **不能只看 `.`** —— 实测踩过：`.rs` / `.md` 会被切开，
 * 切出 `rs)` 这种残句（第一次跑出来的效果：`…legion-core/src/db.rs) ： bash`）。
 *
 * 判据：**句末标点 + 后面跟空白或结尾**。
 */
const SENTENCE_END = /(?<=[。！？!?])\s*|(?<=\.)\s+|(?<=\n)\s*\n+/;

/** 取最后一句（thought 末句通常就是「马上要做什么」） */
export function lastSentence(text: string | null | undefined, max = MURMUR_MAX): string {
  // ⚠️ 类型写的是 string，但**运行时可能真的是 null** —— 真实数据里
  //    reasoning 有 21.4% 是 null（见 history.ts 那段注释）。
  //    屏性输入不该炸整个界面，所以这里做一次防御（治本在 history.ts）。
  if (typeof text !== "string") return "";
  const parts = text
    .split(SENTENCE_END)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
  if (parts.length === 0) return "";
  return clamp(parts[parts.length - 1], max);
}

/** 压成单行 + 超长截断 */
export function clamp(text: string | null | undefined, max: number): string {
  // 同 lastSentence：屏性输入防御（治本在 history.ts）
  if (typeof text !== "string") return "";
  const one = text.replace(/\s+/g, " ").trim();
  if (one.length <= max) return one;
  return one.slice(0, max - 1) + "…";
}

/**
 * **一个 iter 的 murmur**。
 *
 * ## ⭐ 优先用 text（过渡语），不是 thinking
 *
 * 设计稿原来写的是「取 ThinkingPart 的最后一句」。但用 t1 的真实数据一数，
 * 更好的来源是**这个 iter 自己的 text**（agent 主动写给用户看的那句过渡语）：
 *
 * | 来源 | 覆盖率 | 长度中位数 | 是什么 |
 * |---|---|---|---|
 * | text（过渡语） | **72%** | **62 字** | agent **主动写给用户看**的 |
 * | thinking 末句 | 14%（只有它没有 text 时） | 288 字 | 内部推理，可能是英文 |
 *
 * 真实例子（t1#314）：
 *
 * ```text
 * thinking: "用户说要收工了。今天做了不少事：browser dogfood、profile 持久化…"
 * text:     "今天收工，我做一下收尾检查（不留没处理完的事）："   ← 这句更人话
 * ```
 *
 * ⇒ 判据：**text 有就用 text，没有才退回 thinking 的末句。**
 * 两者都没有 ⇒ 返回空串（不编，没话就是没话）。
 */
export function murmurOf(parts: readonly MessagePart[], max = MURMUR_MAX): string {
  const texts = parts.filter((p) => p.kind === "text");
  if (texts.length > 0) {
    return clamp(
      texts.map((p) => (p.kind === "text" ? p.text : "")).join(" "),
      max,
    );
  }

  const thoughts = parts.filter((p): p is ThinkingPart => p.kind === "thinking");
  if (thoughts.length > 0) {
    return lastSentence(thoughts[thoughts.length - 1].text, max);
  }

  return "";
}

// ══════════════════════════════════════════════════════════════
//  工具签名
// ══════════════════════════════════════════════════════════════

/** 签名里 value 最长多少字 */
export const SIG_VALUE_MAX = 44;

/**
 * 把 args（JSON 串）压成一行签名：`<key>="<value>"`。
 *
 * ⚠️ 取**第一个键值对**就够了 —— 真实数据的惯例是一致的：
 * bash 是 command、read/write/edit 是 path、grep 是 pattern。
 *
 * 解析失败时退回原始串（**不要返回空**：宁可难看也别丢信息）。
 */
export function toolSig(args: string, maxValue = SIG_VALUE_MAX): string {
  if (!args) return "";
  let parsed: unknown;
  try {
    parsed = JSON.parse(args);
  } catch {
    // 不是 JSON（可能是半截流），原样压一行
    return clamp(args, maxValue);
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return clamp(String(parsed), maxValue);
  }
  const entries = Object.entries(parsed as Record<string, unknown>);
  if (entries.length === 0) return "";
  const [key, value] = entries[0];
  const text = typeof value === "string" ? value : JSON.stringify(value);
  return key + '="' + clamp(text, maxValue) + '"';
}

// ══════════════════════════════════════════════════════════════
//  组装
// ══════════════════════════════════════════════════════════════

/**
 * 把一条 assistant 消息拆成「trace 事件流 + 汇报」。
 *
 * ## 汇报的判据（用 t1 的 80 个 turn 实测过）
 *
 * ```text
 * 汇报 = 最后一个 iter 的 text，且那个 iter 没有工具调用
 * ```
 *
 * 实测依据：
 *
 * | | 数量 | 说明 |
 * |---|---|---|
 * | 最后一段**无**工具 | **79 / 80（99%）** | 这是常态 —— 干完活，说一段总结 |
 * | 最后一段**有**工具 | 1 / 80 | 唯一那个是 endReason=failed 的 73 段长任务 |
 *
 * 长度也支持这个判据：**最后一段平均 1306 字，其它段平均 178 字（7.3 倍）**。
 *
 * ⚠️ 所以「最后一个 iter 有工具」时**没有汇报** —— 那是任务没收尾
 * （失败/中断/还在跑），这时候不该硬把某段过渡语当汇报露出来。
 *
 * ## 判据 ②：为什么这是「冻结判定」
 *
 * 流式时「最后一个 iter」一直在变。如果把判定写成「每帧重算」，
 * 新 iter 一开始，刚才露在外面的那段汇报会被**吸回窗里**（因为它不再「最后」了），
 * 视觉上弹一下。
 *
 * ⇒ 调用方（组件）负责冻结：一旦 report 从 undefined 变成有值，
 * 就不再让它回到 undefined（除非**整条消息换了**，靠 message.id 区分）。
 * 见 ChatMessage.svelte 里的 frozenReport。
 */
export function buildTrace(turn: AssistantTurn): TraceModel {
  const iters = turn.iters;

  // ── 汇报：**整轮结束之后**才有 ──
  //
  // ⚠️⚠️ 这里的关键不是「怎么找最后一个 iter」，而是**什么时候做这个判定**。
  //
  // 「最后一段无 tool 的文字 = 汇报」是**终态判据** —— 它只在轮次结束后成立。
  // 流式期间拿它跑每一帧，就会出这个经典误判：
  //
  // ```text
  // t=0.5s  iter1 = [text("晚上好。")]        ← 当帧「无 tool」，判成汇报 ✗
  // t=1s    iter1 = [text("晚上好。"), tool]  ← tool 来了，它其实是过渡语
  // t=30s   iter2 = [text("完整报告")]        ← 真正的汇报
  // ```
  //
  // 我为此打过两版补丁（先冻字符串、再冻 iter index），**都错** ——
  // 因为补的是一个**本来就不该在过程中使用的判据**。
  //
  // ⇒ 正解：加终态前提。流式中 `report` 恒为 `undefined`，
  //    所有文字都按 murmur 处理（进折叠条）；轮次结束后判定一次。
  //    这样**不需要任何冻结**。
  const settled = turn.status !== "streaming";
  const last = settled ? iters[iters.length - 1] : undefined;
  const lastHasTool = last ? last.parts.some((p) => p.kind === "tool") : false;
  const reportParts =
    last && !lastHasTool ? last.parts.filter((p) => p.kind === "text") : [];
  const report =
    reportParts.length > 0
      ? reportParts.map((p) => (p.kind === "text" ? p.text : "")).join("")
      : undefined;
  // ⭐ 汇报来自哪个 iter（仅供调试/断言；组件不该拿它做冻结）
  const reportIterIndex = report !== undefined && last ? last.index : undefined;


  // ── 事件流：除了「汇报那个 iter」以外的全部 ──
  const events: TraceEvent[] = [];
  const murmurs: string[] = [];

  for (let i = 0; i < iters.length; i++) {
    const it = iters[i];
    // ⭐ 汇报 iter 整体不进窗：它的 text 在外面，它的 thinking 是「写汇报时的思考」，
    //    属于收尾动作而不是「干活过程」，塞回窗里反而跟汇报内容重复。
    const isReportIter = i === iters.length - 1 && report !== undefined;
    if (isReportIter) continue;

    const murmur = murmurOf(it.parts);
    if (murmur) {
      events.push({ kind: "murmur", text: murmur });
      murmurs.push(murmur);
    }

    for (const p of it.parts) {
      if (p.kind !== "tool") continue;
      const tool: TraceTool = {
        kind: "tool",
        name: p.name,
        sig: toolSig(p.args),
        args: p.args,
        status: p.status,
        callId: p.callId,
      };
      if (p.elapsedMs !== undefined) tool.elapsedMs = p.elapsedMs;
      if (p.startedAt !== undefined) tool.startedAt = p.startedAt;
      if (p.detail !== undefined) tool.detail = p.detail;
      if (p.result !== undefined) tool.result = p.result;
      events.push(tool);
    }
  }

  const tools = events.filter((e): e is TraceTool => e.kind === "tool");

  return {
    // 判据 ①：完全没有工具/思维 ⇒ 不出 trace
    hasTrace: tools.length > 0 || murmurs.length > 0,
    events,
    report,
    reportIterIndex,
    murmurs,
    toolCount: tools.length,
    failedCount: tools.filter((t) => t.status === "error").length,
    firstFailed: tools.find((t) => t.status === "error"),
    ...(turn.elapsedMs !== undefined ? { elapsedMs: turn.elapsedMs } : {}),
  };
}

// ══════════════════════════════════════════════════════════════
//  格式化
// ══════════════════════════════════════════════════════════════

/** 工具耗时：`1ms` / `0.1s` / `8.2s` / `1m 3s` */
export function formatToolElapsed(ms: number): string {
  if (ms < 1000) return Math.max(1, Math.round(ms)) + "ms";

  const s = ms / 1000;

  /*
   * ⚠️⚠️ **判档要用「四舍五入之后」的值，不能用原始值**（2026-11-09 修）
   *
   * 原来的写法有两个会漏出**不存在的档**的洞：
   *
   * ```
   * 59960ms → s=59.96 < 60 → toFixed(1) → "60.0s"   ← 没有这一档，下一秒才变 1m 0s
   * 119990ms → m=1, rest=Math.round(59.99)=60 → "1m 60s"  ← 只可能是 2m 0s
   * ```
   *
   * 秒表每秒刷一次，「59.96」这一帧的命中率约 5% —— 够常见到被抓到。
   * 判据是「**数字不能停在不存在的档上**」。
   *
   * 修法：先把秒数**四舍五入到整数**，再从这个整数决定用哪一档、怎么拆。
   * 这样「档位」和「显示值」永远来自同一个数，不会互相打架。
   */
  const totalSec = Math.round(s);

  // < 60s：一位小数（用 rounded 值判断，才不会出现 "60.0s"）
  if (Math.round(s * 10) / 10 < 60) return s.toFixed(1) + "s";

  const m = Math.floor(totalSec / 60);
  const rest = totalSec % 60;
  return m + "m " + rest + "s";
}

/** 整轮耗时（meta 行用）：`12m 8s` */
export function formatTotal(ms: number): string {
  return formatToolElapsed(ms);
}
