/**
 * 后台任务面板的**纯数据 + 纯函数**（issue #571）。
 *
 * ## ⚠️ 判据（`AGENTS.md` §5）：业务逻辑放纯函数，组件只管渲染
 *
 * 这个文件**不碰 IPC、不碰 store、不碰 DOM** —— 所以能直接单测。
 * 文案也不在这里（走 i18n 表），这里只产出**函数名 / key / 数字**。
 *
 * ## ⚠️ 类型的真相源在 Rust
 *
 * 这里每个 interface 都对应 `legion-core::processes` 的一个类型，
 * 字段名靠那边的 `#[serde(rename_all = "camelCase")]` 对上。
 * 改一边必须改另一边 —— `registry_tests.rs` 有两条测试钉着这件事
 * （`live_process_serializes_to_camel_case` / `tail_snapshot_serializes_to_camel_case`）。
 */

/**
 * ⚠️ **只引类型**（type-only import 在编译后不存在）—— `model.ts` 仍然零运行时依赖，
 * 所以照样能在 vitest 里裸跑。
 *
 * 引 `ChatMessage` 是为了 [`processActivitySignal`]：那个函数判断「聊天流变了 ⇒
 * 该不该刷进程表」，输入是聊天流。它是**进程表的刷新策略**，不是 chat 的逻辑。
 */
import type { ChatMessage } from "$lib/ipc";

/**
 * ⭐ 看门狗的一行快照（对应 Rust `watchdog::list()` 的 item）。
 *
 * ## 为什么不是 `ProcessRow`
 *
 * 看门狗**不是进程**：它每拍 spawn 一条新命令，覆盖式扫描，
 * 没有 pid / cwd / 累积输出 / 状态机。硬塞进 `ProcessRow` 就得给这些字段
 * 编值，而「编出来的 pid」比「如实没有」更危险（Skill §3.5：`null` 不冒充 0）。
 * ⇒ 它只带 Rust 真返回的四个字段，多一个都不造。
 *
 * 真相源：`crates/legion-core/src/processes/watchdog.rs` 的 `list()`。
 */
export interface WatchdogRow {
  /** agent 起任务时填的人话 tag（也是 stop 的键） */
  tag: string;
  /** 完整命令（悬停显示） */
  command: string;
  /** 每多少秒扫一次 */
  intervalSecs: number;
  /** 已经跑了多久（秒，Rust 单调时钟算好） */
  runningForSecs: number;
  /**
   * ⭐ 发起的 agent —— 侧栏 avatar 环按它过滤（watchdog 活跃时点亮自己的头像）。
   *
   * 归属在 Rust core 填好（`watchdog::list_rows_inner`），前端只用它过滤、不猜。
   * 真相源：`crates/legion-core/src/processes/watchdog.rs` 的 `WatchdogRow`。
   */
  agent: string;
}

/**
 * 面板里的一行 = 两种任务之一（判别联合）。
 *
 * - `bash`：一个真进程，有 `row` / `elapsedSecs`，可展开看 tail。
 * - `watchdog`：一个盯梢任务，**没有输出可展**（registry 不存累积输出）。
 *
 * `id` 是两者的并集 id 空间：bash 用原 `proc_…`，watchdog 用 `wdg:<tag>` 前缀
 * （见 `watchdogId()`）—— stop 据此路由到不同的 IPC，绝不混用。
 */
export type TaskRow =
  | { kind: "bash"; id: string; live: LiveProcess }
  | { kind: "watchdog"; id: string; watchdog: WatchdogRow };

/** 哪一类后台任务（对应 Rust 的 `ProcessKind`，`rename_all = "snake_case"`）。 */
export type ProcessKind = "bash" | "watchdog" | "cron" | "subagent";

/**
 * 一个后台进程**现在怎么样**。
 *
 * ## ⚠️⚠️ 这里的每个值都是**内核事实**，不是推测
 *
 * 对应 Rust 的 `ProcessStatus`（内部 tag 是 `state`）。
 *
 * ## ⚠️ 它**不回答**「它是不是卡死了」
 *
 * `processes/types.rs` 的原文：「『还在正常干活』只能靠最后一次输出时间推 ——
 * 那是**软观测**，跟 status 是两个来源。用一个绿点同时表示这两件事，
 * 那个绿点就在说谎。」
 *
 * ⇒ 界面**不给状态上色**，也不用它判卡住。见 `statusKey()` 的注释。
 */
export type ProcessStatus =
  | { state: "starting" }
  | { state: "running" }
  | { state: "exited"; code: number | null }
  | { state: "failed"; reason: string }
  | { state: "killed" };

/**
 * 表里的一行 —— **给 agent 和 UI 看的快照**（对应 Rust `ProcessRow`）。
 *
 * ⚠️ 它**不含输出** —— 输出走 `processTail`，而且是「展开了才拉」。
 */
export interface ProcessRow {
  /** 句柄，形如 `proc_0000002a` */
  id: string;
  /** 哪个 agent 起的 */
  agent: string;
  kind: ProcessKind;
  /** 命令首行（后端已经截好，UI 一行放得下） */
  name: string;
  /**
   * ⭐ **人话名** —— agent 起任务时自己填的（issue #883）。
   *
   * `null` = agent 没填。⚠️ 这跟「命令首行」是**两件事**：
   * `name` 只能说明「在跑什么」，回答不了「这是在干嘛」；
   * 而人正是靠后者决定该不该停掉它。
   */
  title: string | null;
  /** **完整**命令行 —— 将来「在终端里打开」要用 */
  command: string;
  cwd: string;
  pid: number | null;
  /** RFC3339 */
  startedAt: string;
  /** RFC3339（`null` = 还在跑） */
  endedAt: string | null;
  status: ProcessStatus;
  /**
   * ⭐ **最后一次输出是什么时候**（软观测）。
   *
   * `null` = 从没输出过。⚠️ 这和「很久以前」是**两件事** ——
   * 见 `outputAgeMs()` 的注释。
   */
  lastOutputAt: string | null;
}

/**
 * ⭐ 还活着的任务 + 它已经跑了多久（对应 Rust `LiveProcess`）。
 *
 * ## 为什么耗时不在 `ProcessRow` 里
 *
 * 耗时是**派生值**，每秒都在变；行是**快照**语义。混在一起的话，
 * 「同一行两次读到不一样」就没法缓存了。
 *
 * ⚠️ 这个数由 Rust 用 `Instant`（单调时钟）算。**前端绝不能拿 `startedAt`
 * 自己减** —— 墙上时钟被 NTP 调回去会算出负数。
 */
export interface LiveProcess {
  row: ProcessRow;
  elapsedSecs: number;
}

/** 展开一行时拿到的尾巴（对应 Rust `TailSnapshot`）。 */
export interface ProcessTail {
  /** 末尾那段（≤ 2000 字） */
  tail: string;
  /** 整个日志丢过多少字节（`> 0` ⇒ 早期输出被滚掉了） */
  dropped: number;
  lastOutputAt: string | null;
  /** ⭐ 一共输出过多少行（**精确**，不受任何缓冲上限影响） */
  lineCount: number;
}

// ─────────────────────────────────────────────────────────────
// 看门狗合流（issue #221）
// ─────────────────────────────────────────────────────────────

/**
 * 看门狗行的 id —— `wdg:` 前缀把它和 `proc_…` 分到两个 id 空间。
 *
 * ⚠️ 为什么要前缀而不是直接用 tag：tag 是 agent 随便填的人话名，
 * 完全可能恰好等于某个 `proc_` id（或另一个域的 id）。store 的 `stop()`
 * 就靠这个前缀决定调 `stopProcess` 还是 `stopWatchdog` —— 没前缀就会停错东西。
 */
export function watchdogId(tag: string): string {
  return `wdg:${tag}`;
}

/** 从带前缀的行 id 里取回 tag（只对 watchdog 行调用）。 */
export function watchdogTagFromId(id: string): string | null {
  return id.startsWith("wdg:") ? id.slice(4) : null;
}

/**
 * 把两条 IPC 的结果合成一个 `TaskRow[]`（store 的 `refresh()` 用）。
 *
 * ## ⚠️ 排序：命令在前、看门狗在后（稿子 §④ 拍板）
 *
 * 命令是主力、盯梢是辅助。两组内部各自保序：bash 用后端给的顺序，
 * watchdog 用 `list()` 已经排好的 tag 序。
 *
 * 这里只做**合流与排序**，不分组 —— 分组是 `groupRows()` 的事，
 * 两个纯函数各管一件，都能单测。
 */
export function mergeTaskRows(
  processes: readonly LiveProcess[],
  watchdogs: readonly WatchdogRow[],
): TaskRow[] {
  const bash: TaskRow[] = processes.map((live) => ({
    kind: "bash",
    id: live.row.id,
    live,
  }));
  const wd: TaskRow[] = watchdogs.map((watchdog) => ({
    kind: "watchdog",
    id: watchdogId(watchdog.tag),
    watchdog,
  }));
  return [...bash, ...wd];
}

/**
 * 把合流后的行分成两组（稿子：后台命令 / 看门狗）。
 *
 * ## ⚠️ 分组是纯函数，不是组件里的 if
 *
 * 组件只按 `kind` 渲染两遍；「哪行属于哪组」在这里一次算清（有单测）。
 * 顺序由 `mergeTaskRows()` 定，这里只分不排。
 */
export function groupRows(rows: readonly TaskRow[]): {
  bash: Extract<TaskRow, { kind: "bash" }>[];
  watchdog: Extract<TaskRow, { kind: "watchdog" }>[];
} {
  const bash: Extract<TaskRow, { kind: "bash" }>[] = [];
  const watchdog: Extract<TaskRow, { kind: "watchdog" }>[] = [];
  for (const row of rows) {
    if (row.kind === "bash") bash.push(row);
    else watchdog.push(row);
  }
  return { bash, watchdog };
}

// ─────────────────────────────────────────────────────────────
// 纯函数
// ─────────────────────────────────────────────────────────────

/**
 * 从一段输出里取**最后 n 行**。
 *
 * ## ⚠️ 为什么要剥掉尾部空行
 *
 * 命令输出几乎总是以 `\n` 结尾（`"a\nb\nc\n"`）。直接 `split("\n").slice(-3)`
 * 会得到 `["b", "c", ""]` —— **那第三个是假的空行**，界面上看起来像
 * 「最后一行是空的」。
 *
 * ## `shown` 是实际给了几行
 *
 * 不足 n 行时 `shown < n`。界面用它在标题上说「最后 2 行 · 共 2 行」，
 * 而不是永远说 3 行（那是谎报）。
 */
export function takeLastLines(
  text: string,
  n: number,
): { text: string; shown: number } {
  if (n <= 0 || text === "") return { text: "", shown: 0 };

  const lines = text.split("\n");
  // 末尾那个 `\n` 切出来的空串不是一行
  while (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();

  if (lines.length === 0) return { text: "", shown: 0 };

  const picked = lines.slice(-n);
  return { text: picked.join("\n"), shown: picked.length };
}

/**
 * `lastOutputAt` → 「多久之前」的毫秒数。
 *
 * ## 返回 `null` 的两种情况，意思**完全不同**
 *
 * | 返回 | 含义 | 界面该说什么 |
 * |---|---|---|
 * | `null`（参数是 `null`） | **从没输出过** | 「还没出过输出」 |
 * | 数字 | 确实输出过，算出来多久前 | 「最后输出 N 前」 |
 *
 * ⚠️ 别把前者合并成「很久以前」—— 那是两件事。一个刚起 2 秒、还没吐字的
 * 命令，和一个是三小时前吐过最后一行的命令，处理方式完全不同。
 *
 * ## 时间戳解析不了时也返回 `null`
 *
 * 宁可不说，也不要显示一个编出来的数字。
 */
export function outputAgeMs(
  lastOutputAt: string | null,
  now: number = Date.now(),
): number | null {
  if (lastOutputAt === null) return null;
  const t = Date.parse(lastOutputAt);
  if (Number.isNaN(t)) return null;
  // ⚠️ 墙上时钟可能被调，别返回负数（否则界面会显示「-3 秒前」）
  return Math.max(0, now - t);
}

/** 状态 → i18n key。 */
export type StatusKey = "statusStarting" | "statusRunning";

/**
 * 状态 → 文案 key。
 *
 * ## ⚠️ 为什么只有两个（而 Rust 那边有五个）
 *
 * `list_live` **只返回活着的**（`Starting` / `Running`）——
 * 已结束的（`Exited` / `Failed` / `Killed`）根本不会到这里。
 *
 * ## ⚠️ 为什么没有「疑似卡住」这个 key
 *
 * 那是**推测**不是状态。判据见 `ProcessStatus` 上面那段 ——
 * 要表达「它好像不动了」，只能照实说「最后输出 4 分 20 秒前」，
 * 让人自己判断。
 */
export function statusKey(status: ProcessStatus): StatusKey {
  return status.state === "starting" ? "statusStarting" : "statusRunning";
}

/**
 * 这一行**有没有内容可展开**。
 *
 * ## ⚠️ 为什么这条要单独抽出来
 *
 * `queue`（AI Elements）的规则原话：
 * 「A todo with a description is a `Trace.Collapsible` that opens to show it.
 * **A todo without one stays a `Trace.Line`.**」
 *
 * 照抄过来：**没输出过的任务不给箭头** —— 点开一个空的东西比不能点更糟。
 *
 * ⚠️ 判据是「累计输出过没有」，不是「tail 里现在有没有字」：
 * `lineCount > 0` 比 `lastOutputAt !== null` 更准（后者理论上可能是
 * 只写了 0 字节，虽然实际不会发生）。
 */
export function hasExpandableOutput(row: ProcessRow): boolean {
  return row.lastOutputAt !== null;
}

/**
 * 浮条上那个胶囊要不要显示成「紧凑形态」（只有数字）。
 *
 * ## ⚠️ 阈值为什么是 300 而不是 380
 *
 * 实测（dev 快通道，把根容器宽度调到 660px）：
 *
 * | 聊天区 | 内容宽 | 实测 |
 * |---|---|---|
 * | 744 | 684 | 三个元素并排很宽松 |
 * | 380 | 345 | **仍然放得下**「3 个任务 + 停止生成 + ↓」（~230px） |
 * | 180 | 166 | 挤 —— 标题被压到 0 宽，该退化 |
 *
 * 一开始拍 380，结果 375px（**产品支持的最窄聊天区**，`MIN_CHAT`）
 * 反而退化了 —— 明明放得下。判据：**阈值要卡在「真放不下」而不是「看着窄」**。
 *
 * ⚠️ 判据是**内容宽**不是窗口宽 —— 浮条是贴着内容右边缘的。
 */
export function isCompactFloatBar(contentWidth: number): boolean {
  return contentWidth < 300;
}

/**
 * ⭐ **「聊天流变了 ⇒ 去刷一次进程表」的信号**（issue #636）。
 *
 * ## 它解决什么
 *
 * 面板关着时前端 5 秒才轮询一次（`POLL_CLOSED_MS`），所以 agent 起了后台任务
 * 之后，右下角那个胶囊最坏要等 5 秒才出现 —— 这段时间里任务已经在跑了，
 * 界面上却一点痕迹都没有。
 *
 * ## ⚠️ 为什么是「工具调用数 + 消息条数」这两个离散量
 *
 * 它们正好对应两个**提交点**：
 *
 * | 变化 | 什么时候 +1 | 对应进程表的什么变化 |
 * |---|---|---|
 * | 工具调用数 | agent 的工具结果落进对话 | 可能刚**起了**一个后台任务（`background: true` 立即返回） |
 * | 消息条数 | 新一轮起 / 平台插进一条消息 | 可能刚**结束**了一个任务（结束通知是插回对话的一条消息） |
 *
 * ⇒ 两个方向都覆盖到了，而且**都不受流式 token 影响**
 * （流式只让同一条消息里的 part 变长，不动这两个数）。
 * 这正是不能用「`messages` 引用变了就刷」的理由 —— 那等于每个 token 刷一次。
 *
 * ## ⚠️ 它只是个**提示**，不是事实
 *
 * 返回的数字本身没有意义，只用来判断「变了没有」。
 * 「到底有哪些任务」永远由 `listProcesses` 说了算 ——
 * 这里多刷一次只是浪费一次本地 IPC，不会让界面显示错的东西。
 *
 * 反过来（靠这个数推断任务数）就是错的：一次 `bash` 可能没起后台任务，
 * 一个 `process_stop` 也能让它消失。
 */
export function processActivitySignal(messages: readonly ChatMessage[]): number {
  let tools = 0;
  for (const m of messages) {
    // ⚠️ 用户消息没有 `iters`（`allParts()` 也是这么处理的）
    if (m.kind === "user") continue;
    for (const it of m.iters) {
      for (const p of it.parts) {
        if (p.kind === "tool") tools++;
      }
    }
  }
  return messages.length + tools;
}
