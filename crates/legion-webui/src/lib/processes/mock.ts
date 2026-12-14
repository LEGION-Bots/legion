/**
 * 后台任务的 mock 后端 —— **快通道的假实现**（issue #571）。
 *
 * ## 为什么需要它
 *
 * `npm run dev` 里没有 Rust —— 没有 Tauri 就没有 `processes`。
 * 而**这个面板的核心交互（点行展开、点停止）恰恰全在前端**：
 * 展开靠 `Trace.Collapsible`，停止靠一个按钮。不 mock 就一个都验不了。
 *
 * ## ⚠️ 它**不是模拟器**（`AGENTS.md` §2.1 明令禁止的那种）
 *
 * | 模拟器（禁止） | 这个（允许） |
 * |---|---|
 * | 靠 timer / 随机自己长 | **只在你操作时变** |
 * | 同样的输入，结果看运气 | **确定性**：同样的操作序列 ⇒ 同样结果 |
 * | 想看某个状态得碰运气 | 直接 `?processes=empty\|filled\|silent\|error` 切场景 |
 *
 * ⚠️ 唯一的「自己会动」是 `elapsedSecs` —— 它是**按真实时间算的派生值**
 * （`Date.now() - startedAt`），不是随机数。而且它就是真的该一直在涨。
 *
 * ## ⚠️ 跟 Rust 的一致性（跨语言没法共享字面量，只能靠注释纪律）
 *
 * - `listProcesses` **只返回活着的**（`list_live` 的语义）
 * - `stopProcess` 之后那一行**从列表里消失**（不是标记成 killed 留着）
 * - `processTail` 的 `lineCount` 是**总行数**，`tail` 只是末尾那段
 *
 * ## 场景怎么切
 *
 * - 默认 `filled`：4 个任务，覆盖「有输出 / 没输出 / 启动中」三种形态
 * - `?processes=empty`：一个都没有（验空态 + 浮条按钮该消失）
 * - `?processes=silent`：只有一条，且从没输出过（验「不给箭头」）
 * - `?processes=error`：`listProcesses` 直接抛（验错误态不清空旧数据）
 */

import type { LiveProcess, ProcessKind, ProcessStatus, WatchdogRow } from "./model";

export type ProcessesScenario = "filled" | "empty" | "silent" | "error";

/**
 * 看门狗假数据（issue #221）—— 字段严格照 `watchdog::list()` 的 item。
 *
 * ⚠️ 没有 pid / cwd / 输出 —— 它不是进程，别往里塞 `ProcessRow` 的字段。
 * 两个样本覆盖：① 有 tag 的人话名 ② 不同间隔（30s / 120s）。
 */
const WATCHDOG_DEFS: WatchdogRow[] = [
  {
    // i18n-exempt: 模拟 agent 填的样本 tag（不是界面文案）
    tag: "盯 #1498 CI",
    command: "gh pr checks 1498 --watch",
    intervalSecs: 30,
    runningForSecs: 5 * 60 + 3,
    // i18n-exempt: mock 的 agent id（不是界面文案）—— 两条给不同归属，
    // 快通道里才能验「只点亮自己的头像、不误亮别人」
    agent: "adai",
  },
  {
    // i18n-exempt: 同上
    tag: "盯构建产物",
    command: "test -f dist/app.wasm",
    intervalSecs: 120,
    runningForSecs: 21 * 60 + 40,
    agent: "t2",
  },
];

function readScenario(): ProcessesScenario {
  if (typeof window === "undefined") return "filled";
  const v = new URLSearchParams(window.location.search).get("processes");
  if (v === "empty" || v === "silent" || v === "error") return v;
  return "filled";
}

/** 假任务的定义 —— `ageSecs` 决定「起于多久之前」。 */
interface FakeDef {
  id: string;
  agent: string;
  name: string;
  /** 人话名（issue #883）—— 不写 = agent 没填（验「未说明用途」那条路） */
  title?: string | null;
  command: string;
  kind: ProcessKind;
  status: ProcessStatus;
  /** 起了多少秒（算 `startedAt` 和 `elapsedSecs` 都用它） */
  ageSecs: number;
  /** 最后一次输出是多少秒前（`null` = 从没输出过） */
  lastOutputAgoSecs: number | null;
  /** 假输出（会按行数算 `lineCount`） */
  output: string;
}

/**
 * 四个样本，每一种都对应界面上的一个真实形态：
 *
 * | 行 | 验什么 |
 * |---|---|
 * | `npm run dev` | 跑了很久但一直在输出 → **正常**，不该有任何告警 |
 * | `cargo test` | 跑了 4 分半、4 分 20 秒没输出 → **看着可疑但不能断言卡住** |
 * | `vite build --watch` | 9 分钟、2 分钟没动静 → 同上 |
 * | `node scripts/migrate.mjs` | 刚起、**从没输出过** → 不给箭头 |
 */
const DEFS: FakeDef[] = [
  {
    id: "proc_0000002a",
    agent: "adai",
    name: "npm run dev",
    // i18n-exempt: 模拟 agent 填的样本数据（不是界面文案）—— 真值时是用户在哪儿写的什么就显什么
    title: "给 #883 截图用的预览服务",
    command: "npm run dev -- --host 127.0.0.1",
    kind: "bash",
    status: { state: "running" },
    ageSecs: 12 * 60 + 8,
    lastOutputAgoSecs: 3,
    output: [
      "  VITE v6.4.4  ready in 1616 ms",
      "  ➜  Local:   http://localhost:1421/",
      "  ➜  Network: use --host to expose",
    ].join("\n"),
  },
  {
    id: "proc_0000002b",
    agent: "adai",
    name: "cargo test --workspace",
    // i18n-exempt: 同上，模拟 agent 填的人话名
    title: "等 CI 结果",
    command: "cargo test --workspace --all-targets",
    kind: "bash",
    status: { state: "running" },
    ageSecs: 4 * 60 + 21,
    lastOutputAgoSecs: 4 * 60 + 20,
    output: [
      "   Compiling legion-core v0.4.0",
      "   Compiling legion-ides v0.4.0",
      "warning: unused import: `std::fmt::Debug`",
    ].join("\n"),
  },
  {
    id: "proc_0000002c",
    agent: "adai",
    name: "vite build --watch",
    command: "vite build --watch",
    kind: "bash",
    status: { state: "running" },
    ageSecs: 9 * 60 + 14,
    lastOutputAgoSecs: 2 * 60 + 3,
    output: ["vite v6.4.4 building for production...", "✓ 1842 modules transformed."].join(
      "\n",
    ),
  },
  {
    id: "proc_0000002d",
    agent: "adai",
    name: "node scripts/migrate.mjs",
    command: "node scripts/migrate.mjs",
    kind: "bash",
    status: { state: "starting" },
    ageSecs: 5,
    lastOutputAgoSecs: null,
    output: "",
  },
];

/**
 * 「总行数」—— mock 里编一个大数，用来验「最后 3 行 · 共 214 行」那句。
 *
 * ⚠️ 真实的 `lineCount` 是 Rust 精确累加的（`OutputBuffer::newlines`），
 * 这里只是让界面有个非零的总数可显示。
 */
const FAKE_TOTAL_LINES: Record<string, number> = {
  proc_0000002a: 42,
  proc_0000002b: 214,
  proc_0000002c: 118,
  proc_0000002d: 0,
};

/** 被停掉的 id / tag（只活在这个模块里 —— 刷新页面就回到初始状态）。 */
const killed = new Set<string>();
const killedWatchdogs = new Set<string>();

/** 测试用：清掉「停过了」的记忆，回到初始状态。 */
export function resetProcessesMock(): void {
  killed.clear();
  killedWatchdogs.clear();
}

function isoAgo(secs: number): string {
  return new Date(Date.now() - secs * 1000).toISOString();
}

function toLive(def: FakeDef): LiveProcess {
  return {
    row: {
      id: def.id,
      agent: def.agent,
      kind: def.kind,
      name: def.name,
      title: def.title ?? null,
      command: def.command,
      cwd: "/Users/mima0000/Documents/legion",
      pid: 40000 + def.ageSecs,
      startedAt: isoAgo(def.ageSecs),
      endedAt: null,
      status: def.status,
      lastOutputAt:
        def.lastOutputAgoSecs === null ? null : isoAgo(def.lastOutputAgoSecs),
    },
    // ⚠️ 从 `startedAt` 算，所以它是**真的在涨**（不是随机数）
    elapsedSecs: def.ageSecs,
  };
}

export const processesMockHandlers = {
  /**
   * 只返回活着的 —— 跟 Rust 的 `list_live` 同语义。
   *
   * ⚠️ 被停掉的直接从列表里消失（不是标记成 killed 留着）——
   * 这也是真实的语义：`list_live` 滤掉终态。
   */
  listProcesses: (args: { agent?: string | null }): LiveProcess[] => {
    const scenario = readScenario();
    if (scenario === "error") {
      // i18n-exempt: mock 的故障注入（夹具）。真实现的错误字符串来自 Rust，
      //   前端只是转发 —— 两种都是「外部给的字符串」，不该进消息表。
      throw new Error("读不到进程表（mock 的 error 场景）");
    }
    if (scenario === "empty") return [];

    const defs = scenario === "silent" ? DEFS.filter((d) => d.id === "proc_0000002d") : DEFS;

    return defs
      .filter((d) => !killed.has(d.id))
      .filter((d) => !args.agent || d.agent === args.agent)
      .map(toLive);
  },

  /** `null` = 没这个 id（跟真实现的 `Option` 对上）。 */
  processTail: (args: { id: string }) => {
    const def = DEFS.find((d) => d.id === args.id);
    if (!def || killed.has(def.id)) return null;
    return {
      tail: def.output,
      dropped: 0,
      lastOutputAt:
        def.lastOutputAgoSecs === null ? null : isoAgo(def.lastOutputAgoSecs),
      lineCount: FAKE_TOTAL_LINES[def.id] ?? 0,
    };
  },

  /**
   * 停掉 —— 返回的是**停之前**那一行的快照（跟 Rust 的 `stop()` 一样：
   * 它返的是 `status: Killed` 的行）。
   */
  stopProcess: (args: { id: string }) => {
    const def = DEFS.find((d) => d.id === args.id);
    if (!def || killed.has(def.id)) return null;
    killed.add(def.id);
    const live = toLive(def);
    return {
      ...live.row,
      status: { state: "killed" } as ProcessStatus,
      endedAt: new Date().toISOString(),
    };
  },

  /**
   * 活跃看门狗（issue #221）—— 跟 `listProcesses` 独立的第二条流。
   *
   * ⚠️ `error` 场景也让它抛（验 store「两路各自失败不清空」）；
   * `empty` 场景返回空。默认给两条假看门狗。
   */
  listWatchdogs: (args: { agent?: string | null }): WatchdogRow[] => {
    const scenario = readScenario();
    if (scenario === "error") {
      // i18n-exempt: mock 故障注入（夹具）—— 真实现的错误字符串来自 Rust
      throw new Error("读不到看门狗 registry（mock 的 error 场景）");
    }
    if (scenario === "empty") return [];
    // 跟同文件 listProcesses、真后端 list_rows_inner 对齐：agent 为空 ⇒ 全量；否则只给本人的。
    // 不然快通道里「只点亮自己头像」验到的跟真机不一致。
    return WATCHDOG_DEFS.filter(
      (w) => !killedWatchdogs.has(w.tag) && (!args.agent || w.agent === args.agent),
    );
  },

  /** 按 tag 停掉看门狗，返回停之前那条快照（跟 Rust `stop()` 同语义）。 */
  stopWatchdog: (args: { tag: string }): WatchdogRow | null => {
    const w = WATCHDOG_DEFS.find((d) => d.tag === args.tag);
    if (!w || killedWatchdogs.has(w.tag)) return null;
    killedWatchdogs.add(w.tag);
    return w;
  },
};
