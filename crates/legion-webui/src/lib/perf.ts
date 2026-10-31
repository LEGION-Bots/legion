/**
 * **轻量性能打点** —— 用来回答「这一步到底卡在哪」。
 *
 * ## 为什么要这东西（2026-10-31）
 *
 * 现象：「T1 的聊天刚打开来那一下有点卡顿」。
 *
 * ⚠️ **卡顿不能靠体感归因**。打开对话这条链路上至少有五段，
 * 任何一段慢，用户的体感都是「卡一下」：
 *
 * ```text
 * loadMessages(agentId)
 *   ├─ ① ipc.call("agentGetRecentTurns", 30 轮)   ← 序列化 + 传输 600 KB
 *   ├─ ② [...turns].reverse()                     ← 数组拷贝
 *   ├─ ③ turnsToChatMessages(ordered)             ← 纯函数组装
 *   ├─ ④ chat.load(...)                           ← 写 $state（同步、极快）
 *   ├─ ⑤ await tick()                             ← Svelte 把 DOM 建出来
 *   └─ ⑥ 双 rAF                                    ← 浏览器布局 + 绘制
 * ```
 *
 * **④ 快不代表不卡** —— 真正让人眼看到「卡」的是 ⑤⑥。
 * 只测到 ④ 会得出「一点都不慢」的错误结论（这正是 #144 那次踩的坑：
 * 「发出去了」≠「收到了」，同构）。
 *
 * ## 用法
 *
 * ```ts
 * perf.begin("打开对话", { agentId });
 * perf.mark("ipc");          // 上一个 mark 到这里用了多久
 * perf.mark("assemble", { turns: 30, messages: 128 });
 * perf.note("bytes", 614400);
 * await perf.done();         // 打印 + 存到 window.__PERF__
 * ```
 *
 * ## 开关
 *
 * - `DEV` 默认开
 * - 生产（打包后）：devtools 里 `localStorage.setItem("legion:perf", "1")` 再操作一次
 * - 关：`localStorage.removeItem("legion:perf")`
 *
 * ⚠️ **打点本身要足够轻**，否则会污染它自己的测量。
 * 这里只有 `performance.now()` + 往数组 push，没有 DOM 操作、没有 JSON 序列化。
 */

type Mark = {
  /** 相对 begin 的偏移（ms） */
  at: number;
  /** 相对上一个 mark 的间隔（ms）—— **这个才是「这一步花了多久」** */
  delta: number;
  name: string;
  meta?: Record<string, unknown>;
};

type Trace = {
  title: string;
  marks: Mark[];
};

/** 是否启用。DEV 默认开；生产靠 localStorage 显式开。 */
function enabled(): boolean {
  try {
    if (localStorage.getItem("legion:perf") === "1") return true;
    if (localStorage.getItem("legion:perf") === "0") return false;
  } catch {
    // localStorage 不可用（隐私模式等）⇒ 按 DEV 走
  }
  try {
    return import.meta.env.DEV;
  } catch {
    return false;
  }
}

const ON = enabled();

let current: Trace | null = null;
let t0 = 0;
let last = 0;

/** 最近一次的完整 trace —— 方便在 devtools 里 `__PERF_LAST__` 直接看 */
let lastTrace: (Trace & { total: number }) | null = null;

function now(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

export const perf = {
  get enabled() {
    return ON;
  },

  /** 开始一段 trace（会覆盖上一段 —— 只关心「最近一次打开」）。 */
  begin(title: string, meta?: Record<string, unknown>): void {
    if (!ON) return;
    t0 = now();
    last = t0;
    current = {
      title,
      marks: [{ at: 0, delta: 0, name: "begin", meta }],
    };
  },

  /** 打一个点，记录「从上个点到这儿用了多久」。 */
  mark(name: string, meta?: Record<string, unknown>): void {
    if (!ON || !current) return;
    const t = now();
    current.marks.push({ at: t - t0, delta: t - last, name, meta });
    last = t;
  },

  /** 只挂数据、不推进时间轴（记规模用，比如字节数、节点数）。 */
  note(key: string, value: unknown): void {
    if (!ON || !current) return;
    const first = current.marks[0];
    first.meta = { ...(first.meta ?? {}), [key]: value };
  },

  /**
   * 结束 + 输出。
   *
   * ⚠️ **调用前请确保已经等过首帧**（见 [`afterFirstPaint`]），
   * 否则测出来的只是「JS 跑完」，不是「用户看到」。
   */
  done(): (Trace & { total: number }) | null {
    if (!ON || !current) return null;
    this.mark("done");
    const total = now() - t0;
    lastTrace = { ...current, total };
    current = null;

    // 输出成好读的表（devtools 里直接看）
    try {
      const rows = lastTrace.marks.map((m) => ({
        偏移ms: Math.round(m.at * 10) / 10,
        本步ms: Math.round(m.delta * 10) / 10,
        阶段: m.name,
        备注: m.meta ? JSON.stringify(m.meta) : "",
      }));
      console.groupCollapsed(
        `[perf] ${lastTrace.title} · 总计 ${Math.round(total)}ms`,
      );
      console.table(rows);
      // 让人一眼看出「最慢的那一步」
      const slowest = lastTrace.marks
        .filter((m) => m.name !== "begin")
        .reduce((a, b) => (b.delta > a.delta ? b : a), lastTrace.marks[0]);
      console.log(
        `最慢：${slowest.name} ${Math.round(slowest.delta * 10) / 10}ms`,
      );
      console.log("完整对象：", lastTrace);
      console.groupEnd();
    } catch {
      // console 不可用就算了，不影响功能
    }

    try {
      (globalThis as unknown as { __PERF_LAST__?: unknown }).__PERF_LAST__ =
        lastTrace;
    } catch {
      /* 忽略 */
    }
    return lastTrace;
  },
};

/**
 * ⭐ **等到「首帧画完」** —— 测卡顿必须等到这里。
 *
 * ## 为什么要两段
 *
 * ```text
 * tick()    → Svelte 把 DOM 建好了（这是 JS 时间）
 * 双 rAF    → 浏览器完成布局 + 绘制（这是排版时间）
 * ```
 *
 * ⚠️ **单 rAF 不够**：它的回调在「下一帧绘制**之前**」执行，
 * 此时这一帧还没画出来。要等两帧，第二帧的回调才是「上一帧已经画完」。
 *
 * 这两段分开测的价值：能分辨「我们自己的 JS 慢」还是「浏览器排版慢」。
 * 前者要改代码，后者要减 DOM 节点 —— **药不一样**。
 */
export function afterFirstPaint(): Promise<void> {
  // ⚠️ 没有 `requestAnimationFrame` 时降级到定时器（node 单测、非浏览器环境）。
  //    **打点工具自己绝不能崩** —— 为了看性能把功能搞坏是最坏的一种 bug。
  const raf: (cb: () => void) => void =
    typeof requestAnimationFrame === "function"
      ? (cb) => {
          requestAnimationFrame(() => requestAnimationFrame(() => cb()));
        }
      : (cb) => {
          setTimeout(cb, 16);
        };
  return new Promise<void>((resolve) => raf(() => resolve()));
}

/** 便利：测一段同步/异步函数，返回 [结果, 耗时ms]。 */
export async function timed<T>(
  fn: () => T | Promise<T>,
): Promise<[T, number]> {
  const s = now();
  const out = await fn();
  return [out, now() - s];
}
