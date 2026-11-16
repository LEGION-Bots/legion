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
 * | 380 | 345 | **仍然放得下**「停止生成 + 3 个任务 + ↓」（~230px） |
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
