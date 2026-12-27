/**
 * IPC 契约（单一事实源）
 *
 * 两半：
 *   - Commands：请求-响应（前端 → 后端，前端发起）
 *   - Events  ：事件流（后端 → 前端，后端主动推）← 流式的重头
 */

// ---------- 请求-响应 ----------

// ---------- 领域类型（前后端共享的形状）----------

/**
 * 账户信息 —— 从 `lib/account/model.ts` 转发一次。
 *
 * ⚠️ **不在这里另写一份**：那份带纯函数（`quotaLevel` / `forAgent`），
 * 而三态判定只有一处。这里只为了让契约读起来完整。
 */
import type { AccountInfo, LlmAuthIssue } from "../account/model";
export type { AccountInfo, LlmAuthIssue };
// ⭐ 侧栏底部用量摘要（今日 token / 今日估算 USD）—— 形状在 `usage/model.ts`，这里只转发。
import type { UsageStats } from "../usage/model";
export type { UsageStats };
// 充值（#655）—— 形状定义在 `account/payment.ts`（纯逻辑档），这里只转发。
import type { PaymentOrder, PaymentPlan } from "../account/payment";
export type { PaymentOrder, PaymentPlan };
// 「你的消息」（#1467）—— 形状在 messages/model，这里只转发给契约。
import type { UserInboxMessage, UserInboxDetail } from "../messages/model";
export type { UserInboxMessage, UserInboxDetail };
// ⭐ 授信名单（#1283）—— 形状在 mail/contacts，这里只转发给契约。
import type { MailContactRow } from "../mail/contacts";
export type { MailContactRow };

/**
 * ⭐ **登录相关失败的原因** —— 前端据此决定「界面怎么办」。
 *
 * # ⚠️⚠️ 为什么不是一个 `error: string`
 *
 * Tauri 把 Rust 的 `Err(String)` 转成 **Promise reject**，前端拿到的是一个
 * `string`。**`code` 和 `message` 一起就没了**，前端只能做子串匹配 ——
 * 那不是契约，那是猜。
 *
 * 而这几件事的处置**完全不同**：
 *
 * | 原因 | 用户该做什么 | 界面 |
 * |---|---|---|
 * | `bad_code` | 验证码错了 | 留在原页，标红输入框，可重发 |
 * | `rate_limited` | 发太频了 | 留在原页，倒计时禁用按钮 |
 * | `session_expired` | 登录态失效 | **踢回登录页** |
 * | `network` | 网络不通 | 留在原页，给「重试」 |
 * | `not_signed_in` | 没登录 | 踢回登录页 |
 * | `misconfigured` | 我们没配好（`DGC_BASE_URL` 缺失） | ⚠️ **不该让用户看见** —— 是我们的锅，日志里说 |
 * | `invalid_request` | ⚠️ **我们请求拼错了**（漏字段 / 渠道不认识） | ⚠️ **别给「重试」** —— 重试一百次也没用，报 bug |
 * | `unknown` | 说不清 | 显示文案，给「重试」 |
 *
 * ⇒ 定成**联合类型**、由 Rust 侧显式映射，不是让前端解析字符串。
 *
 * ⚠️ `misconfigured` 也在里面，是为了**排查** —— 前端可以把它显示成
 * 「服务暂时不可用，请联系我们」，而不是让用户对着 `DGC_BASE_URL` 这串英文发呆。
 */
export type AuthFailureReason =
  | "bad_code"
  | "rate_limited"
  | "session_expired"
  | "network"
  | "not_signed_in"
  | "misconfigured"
  | "invalid_request"
  | "unknown";

/**
 * ⭐ **登录类命令的统一返回**。
 *
 * # ⚠️⚠️ 为什么是「返回结果」而不是「抛异常」
 *
 * 见 [`AuthFailureReason`] 上面那段 —— Tauri 的 reject 只剩一个字符串。
 *
 * ## 形状
 *
 * ```ts
 * const r = await ipc.call("authRequestCode", { channel: "email", target: "a@b.com" });
 * if (!r.ok) {
 *   // r.reason 是联合类型 ⇒ switch 能被穷举检查
 * }
 * ```
 *
 * ⚠️ `message` 是**给人看的**（可以显示），`reason` 是**给代码看的**（switch 它）。
 * 别让代码去匹配 `message`。
 */
export type AuthResult =
  | { ok: true }
  | { ok: false; reason: AuthFailureReason; message: string };

/**
 * 登录**投递通道**。
 *
 * # ⚠️ 值是 `"sms"` 不是 `"phone"`
 *
 * 「手机号」说的是**用户输入的东西是什么**，「sms」说的是**码怎么送到他手上**。
 * 这个参数叫 `channel`，取值就该是通道名。
 *
 * 曾经有过一版方案：IPC 边界收 `"phone"`、Rust 侧翻译成 `"sms"`，
 * 好让 UI 保留 `phone` 那个更自然的说法。**否掉了** —— 两个理由：
 *
 * 1. 造两层词汇 = 多一份要同步的事实源（这次改就踩过：
 *    本文件和 `auth/state.svelte.ts` 各写了一份同名的 `AuthChannel`）；
 * 2. 将来加「手机号 + 语音播报」，`phone` 这个值根本表达不了两件事，
 *    前端照样得按 tab 映射一遍。
 *
 * ## ⚠️ 唯一一份定义
 *
 * `auth/state.svelte.ts` 要从这里 `import type`，**不许再抄一份**。
 *
 * 渠道由服务端决定支持哪些（`/v1/auth/email/code`、`/v1/auth/sms/code`），
 * 不认识的渠道 Rust 侧回 `invalid_request`。
 */
export type AuthChannel = "email" | "sms";

/**
 * Todo 的类型 —— 从 `lib/todo/model.ts` 转发（同 `AccountInfo` 的做法）。
 *
 * ⚠️ **不在这里另写一份**：那份带纯函数（`groupByStatus` / `dueLabel` / `buildTree`），
 * 形状只该有一处定义。
 */
import type {
  DeleteTodoOutcome,
  TodoGroup,
  TodoItem,
  TodoItemInput,
  TodoItemPatch,
  TodoList,
  TodoNote,
  TodoNoteUpdate,
  TodoQuery,
  TodoSmartView,
  TodoTrashBucket,
} from "../todo/model";
/**
 * 部门白板（board）的类型 —— 从 `lib/board/model.ts` 转发（同 Todo 的做法）。
 *
 * ⚠️ 形状的权威定义在 Rust `legion-core::domain::board`，TS 那份是同形状镜像。
 */
import type {
  BoardPost,
  BoardPostInput,
  BoardView,
  NoticeEditInput,
  PostKind,
  PostState,
  SectionView,
  Thread,
} from "../board/model";
export type {
  BoardPost,
  BoardPostInput,
  BoardView,
  NoticeEditInput,
  PostKind,
  PostState,
  SectionView,
  Thread,
};
/**
 * 闹钟的类型 —— 从 `lib/schedule/model.ts` 转发（同 Todo 的做法）。
 *
 * ⚠️ 那份是 **core 的 TS 镜像**（权威定义在 `crates/legion-core/src/domain/schedule.rs`），
 * 不在这里另写一份。
 */
import type {
  Alarm,
  AlarmInputPayload,
  AlarmPatchInput,
  AlarmWindow,
  ScheduleBoard,
  ScheduleRange,
  Trigger,
  WriteOutcome,
} from "../schedule/model";
/**
 * ⭐ MCP Hub 的归一化条目 —— 从 `lib/mcp/hub/types.ts` 转发（同 `AccountInfo` 的手法）。
 *
 * ⚠️ **不在这里另写一份**：那份带三层真值的判据和 `EnvSpec` 的语义
 * （`required: isRequired ?? false` —— 缺省是**可选**，弄反会挡住装不进去）。
 * 形状只该有一处定义。
 */
import type { HubEntry } from "../mcp/hub/types";
export type { HubEntry };
export type {
  DeleteTodoOutcome,
  TodoGroup,
  TodoItem,
  TodoItemInput,
  TodoItemPatch,
  TodoList,
  TodoNote,
  TodoNoteUpdate,
  TodoQuery,
  TodoSmartView,
  TodoTrashBucket,
};

/**
 * 后台任务的类型 —— 从 `lib/processes/model.ts` 转发（同 Todo 的做法）。
 *
 * ⚠️ **不在这里另写一份**：那份带纯函数（`takeLastLines` / `outputAgeMs` /
 * `statusKey`），形状只该有一处定义。
 *
 * ⚠️ 字段名的真相源在 Rust：`processes/types.rs` 的 `ProcessRow` 和
 * `registry.rs` 的 `LiveProcess` 都带 `#[serde(rename_all = "camelCase")]`。
 * 两边必须同时改 —— 一边加字段另一边不知道就是**静默丢数据**。
 */
import type {
  LiveProcess,
  ProcessRow,
  ProcessTail,
  WatchdogRow,
} from "../processes/model";
export type { LiveProcess, ProcessRow, ProcessTail, WatchdogRow };

/**
 * 平台信息 —— 跟 `legion-core` 的 `platform::OsInfo` **对齐**（issue #2）。
 *
 * ⚠️ 两边必须同时改：跨语言结构，一边加字段另一边不知道就是**静默丢数据**。
 *
 * ⚠️ 字段名是 **camelCase**（Rust 侧有 `#[serde(rename_all = "camelCase")]`）。
 * 忘了那行 ⇒ 运行值是 `undefined` 而 **TS 类型检查全绿**（最典型的假绿）。
 * Rust 侧 `platform::tests::serializes_to_camel_case` 就是钉这个的。
 */
/**
 * ⭐ **视频元信息**（#719 第二刀）—— 卡片上不再是白卡。
 *
 * 四个字段都可能为空串：站方没给 / 网络没通 / 视频已删 / 封面域名不认。
 * ⚠️ **空串不等于失败** —— 卡片照常显示，只是没有封面和标题。
 *
 * ⚠️ `coverUrl` 是 **Rust 侧校验过**的（只认 `*.hdslb.com` / `i.ytimg.com`，
 *    且强制 https）—— 前端**不拼封面地址**，只负责把它塞进 `<img>`。
 */
export type VideoMeta = {
  title: string;
  author: string;
  coverUrl: string;
  /** 时长（秒）。站方没给就**没有这个键**（不是 0）。 */
  durationSecs?: number;
};

export type OsInfo = {
  /** OS 名 —— `windows` / `macos` / `linux` */
  osName: string;
  /** CPU 架构 —— `x86_64` / `aarch64` / `x86` 等 */
  arch: string;
};

/**
 * 一条消息里的一个**片段**。
 *
 * # 为什么是数组而不是 `content: string` + `toolCalls: []`
 *
 * 老形状有两个平行字段，渲染顺序**被结构写死**了（先所有 tool、再正文）。
 * 而 agent 的真实顺序是交错的：
 *
 * ```
 * 正文 → 工具 → 正文 → 工具 → 正文
 * ```
 *
 * 结构表达不了 ⇒ 只能靠「恰好一轮一个工具」蒙对。**顺序必须记在数组里。**
 *
 * ⚠️ 这同时消掉了一个补丁：老形状里「没有正文」得渲染一个空 `<p>`（气泡是外壳），
 * 需要「判空删气泡」的逻辑。`parts[]` 里 **没有 text part ⇒ 天然不渲染**，
 * 不需要任何判断。（2026-10-22 煊定的：「碰到空不显示是最好的」）
 */
export type MessagePart = TextPart | ThinkingPart | ToolPart;

/** 正文片段（一段连续的 assistant 输出） */
export type TextPart = {
  kind: "text";
  text: string;
  status: "streaming" | "done";
};

/**
 * 思维链片段（DeepSeek thinking mode 等）。
 *
 * ⚠️ 它**不是**正文的附属品 —— LLM 完全可能「只思考不回答」（那是常态，不是故障）。
 * 所以它是并列的 part，不是 text part 的一个字段。
 */
export type ThinkingPart = {
  kind: "thinking";
  text: string;
  status: "streaming" | "done";
};

/** 一次工具调用 */
export type ToolPart = {
  kind: "tool";
  /**
   * 配对的**唯一**依据（来自 agent 的 `call_id`）。
   *
   * ⚠️ **不能用 `name` 配对**：同名工具会并发（`exec_tools` 是 tokio::spawn 并发跑、
   * 按原序 gather），两个 `read_file` 同时跑时，靠 name 会把一个结果写进所有同名项
   * （一个结果污染全部 + 另一个结果丢失）。
   */
  callId: string;
  name: string;
  args: string;
  result?: string;
  status: "running" | "done" | "error";
  /**
   * 失败原因 / 中断说明（`status = "error"` 时有意义）。
   * 对应 ides-core 的 `ToolComplete.detail` —— 是**短原因**，不是结果文本。
   */
  detail?: string;
  /**
   * ⭐ **这个工具什么时候开始跑的**（#583）—— `performance.now()` 基准。
   *
   * ## 为什么需要它
   *
   * `elapsedMs` 要等 `toolResult` 事件才填，**那已经是跑完之后了**。
   * 于是 running 期间界面上只有「运行中…」，用户看不出它跑了 3 秒还是卡了 3 分钟。
   *
   * ## ⚠️ 为什么是前端自己记（不是上游给的）
   *
   * `ides-core` 的 `ToolStart` 事件只有 `turn_id` / `iter` / `call_id` / `name` / `args`
   * —— **没有时间戳**。而 `chat_tool_call` 表里那个 `started_at` 是落库时 sink
   * 自己补的，不走事件流。
   *
   * ⇒ 要上游给就得改 `ides-core`（外部仓、pin 住），**不改**。
   *    前端收到 `toolCall` 的那一刻就是已知的最好起点。
   *
   * ## ⚠️ 必须用 `performance.now()`，不能用 `Date.now()`
   *
   * `ElapsedTicker` 内部算的是 `performance.now() - startedAt`。
   * 混用会让结果直接错一个量级（`Date.now()` 是 epoch 毫秒，约 1.7e12）。
   *
   * ## ⚠️ 它**跨刷新失效** —— 但这正好
   *
   * 刷新后那些 tool 已经是历史消息（done 态，走 `elapsedMs`），
   * 本来就不需要 `startedAt`。所以这个字段**允许缺失**，缺了就不显示。
   */
  startedAt?: number;
  /**
   * 真实耗时（毫秒）。**这个数字必须是真的** —— 叙事化呈现可以演慢，
   * 但不能编耗时（编了就是「可观察性退化成表演」）。
   *
   * tool 还在跑时没有值。
   */
  elapsedMs?: number;
};

/**
 * 一条工具的形状 —— 跟 `legion-core` 的 `ToolDescriptor` **对齐**。
 *
 * ⚠️ 两边必须同时改：这是跨语言的结构，一边加了字段另一边不知道就是**静默丢数据**。
 * （2026-10-21 加 `inputSchema` 时，前端这份就是靠这条注释提醒补的。）
 */
/**
 * ⭐ **MCP 图标**（`serverInfo.icons` / `tools[].icons` / toml `icon`）—— 对齐 Rust
 * `domain::mcp::Icon`。Rust 侧 `Icon::parse` / `Icon::parse_src` 已过安全闸
 * （只接受 `https:` / `data:image/`、不带凭证），前端仍按同一规则再筛一次才渲染。
 */
export type McpIcon = {
  src: string;
  /** ⚠️ 字段名跟 Rust `Icon` 的序列化一致（snake_case，不是 MCP wire 上的 `mimeType`） */
  mime_type?: string | null;
  sizes?: string[];
  theme?: string | null;
};

export type ToolDescriptor = {
  name: string;
  description?: string;
  /**
   * ⭐ 参数 schema（**JSON Schema**，跟 MCP 的 `inputSchema` 同一个形状）。
   *
   * ## 为什么需要它
   *
   * 前面几个工具参数极简，靠 `description` 用文字说参数就够了。
   * **todo 这套不行**：`legion_todo_update` 有 7 个可选参数，
   * 靠散文写参数表 ⇒ agent 迟早传错（拼错名字 / 类型错 / 该给的没给）。
   *
   * > **能靠结构约束的，别靠文字。**
   *
   * ⚠️ 平台工具的 schema **也由平台定义**（不是前端）——
   * 前端在这里只是消费者（`SettingsPanel` 显示用）。
   */
  inputSchema?: unknown;
  /**
   * ⭐ 这条工具**带界面**时，界面的 `ui://` 地址（**MCP App 的入口**）。
   *
   * 有它 = 这条工具能当**工作台**打开（D8）。
   * 从 `tools/list` 的 `_meta` 来（Rust 侧已解析好两种写法）。
   *
   * ⚠️ 平台工具**永远没有**（它们没有界面）。
   */
  uiResource?: string;
  /**
   * ⭐ 这条工具**给谁调**（MCP Apps 的 `_meta.ui.visibility`，原样过线）。
   *
   * 规范：省略 = `["model","app"]`（两边都能调）；`["app"]` = 只给界面调（agent 的
   * 工具清单里不应出现）；`["model"]` = 只给 agent 调。
   * Rust 侧字段 `ToolDescriptor.visibility: Option<Vec<String>>`（`skip_serializing_if`：
   * 没声明就**没有这个键**）。
   *
   * ⭐ 前端消费者：`workbench/host.ts` 的 `connectServer` → `ServerConnection.toolVisibility`
   * → `oncalltool` 的 `appCallable` 判据（#146 ②：App 来的 `tools/call`，不含 `"app"` 就拒）。
   *
   * ⚠ 平台工具永远没有（它们不走 MCP，无 `_meta`）。
   */
  visibility?: string[];
  /**
   * ⭐ 这条工具**能不能被用户从宿主 UI 当「入口」直接打开**（MCP Apps 的 `entrypoints`）。
   *
   * `tools/list` 的 `_meta.ui.entrypoints[].type` 原样过线（**只存 type 字符串**，
   * 不认识的也留着）；`undefined` = server 没声明（`skip_serializing_if`：没声明就没这个键）。
   *
   * ⭐ 消费者：`workbench/catalog.ts` 的 `isEntrypointTool` —— 右栏启动台只列
   * 声明了宿主认识的 type（`"global"` / `"thread"`）的工具。
   * ⚠️ **只管启动台入口** —— 没声明的 UI 工具仍然是 app 定义，agent 调它时右栏照旧开 View。
   * ⚠️ 平台工具永远没有。
   */
  entrypoints?: string[];
  /**
   * ⭐ 这条工具的图标（MCP 2025-11-25 `tools[].icons`，Rust 已解析并过安全闸）。
   * 右栏 MCP App 取图标优先级：`tool.icons` → `server.icons` → 首字 badge。
   * 平台工具永远没有。
   */
  icons?: McpIcon[];
};

// ---------- ⭐ 文档（`legion_show` 的载体）----------

/**
 * 标注类别 —— 跟 `legion-core` 的 `AnnotationKind` **对齐**（serde rename_all = lowercase）。
 */
export type AnnotationKind =
  | "highlight"
  | "underline"
  | "strikeout"
  | "ink"
  | "text"
  | "square";
// ⚠️ FreeText 也支持，但前端不单独渲染（按 Square 处理）—— 这里省略以保持简洁

/** 一条标注。**坐标一律左上原点、y 向下**（跟界面一致，pdf.js 的转换在 store 里做）。 */
export type DocAnnotation = {
  /** 文件里的唯一标识（PDF 对象号）—— 列表 key 用它 */
  id: string;
  /** 页码（1 起） */
  page: number;
  kind: AnnotationKind;
  /**
   * ⭐ 几何：**一个标注可以有多个矩形**（`[x0, y0, x1, y1]`）。
   *
   * 跨行的选区是**一条**标注挂 N 个矩形（每行一个），不是 N 条标注。
   * ⚠️ 没有 `rect` 外接框字段 —— 要就 `bboxOf(a.rects)`（能推导的别存）。
   */
  rects: [number, number, number, number][];
  /**
   * ⭐ 标注里的文字 —— **agent 读到的就是它**。
   *
   * 用户「选文字标记」时，这里存的是选中的那段文字 ⇒ **不用 OCR**。
   */
  content: string;
  /** 手绘笔画（只有 ink 有）：每笔一组点 */
  strokes: [number, number][][];
  /** 谁标的：`""` = 人（在阅读器里手动画的），`"legion:agent"` = agent 写的 */
  author: string;
};

/**
 * ⭐ **viewer id** —— 跨语言契约点（跟 Rust `viewers::ViewerId::as_str()` 一字不差）。
 *
 * 前端那张 `VIEWERS[id] → 组件` 的表拿它索引；Rust 不认识 Svelte 组件，
 * 前端不认识后缀映射，**`id` 是唯一的对接面**（#918）。
 *
 * ⚠️ 加一个新成员 = 两边同时改：Rust `viewers.rs` 的 `ViewerId` + `ALL`，
 * 以及这里的字面量。**漏一边的后果不一样**：
 * - Rust 先加，前端没跟 ⇒ `VIEWERS[kind]` 拿到 undefined ⇒ 落到 `unsupported`
 *   （看起来“只是显示不出来”，静默）
 * - 前端先加，Rust 没跟 ⇒ 不会发生（值是 Rust 给的）
 *
 * ⇒ 所以 `viewer-registry.test.ts` 里有一条**逐个对账**的用例。
 */
export const VIEWER_IDS = [
  "sandboxedHtml",
  "pdf",
  "markdown",
  "code",
  "docx",
  "pptx",
  "xlsx",
  "image",
  "video",
  "audio",
  "model",
  "plainText",
  "unsupported",
] as const;
export type ViewerId = (typeof VIEWER_IDS)[number];

/** 一份文档的基本信息。 */
export type DocInfo = {
  path: string;
  name: string;
  /** 页数（非 PDF = 0） */
  pages: number;
  /** 字节数 */
  size: number;
  /**
   * 文件类型 —— ⭐ **就是 viewer id**，`VIEWERS[kind]` 直接索引。
   *
   * | 值 | 谁渲染 |
   * |---|---|
   * | `pdf` | pdf.js（能标注） |
   * | `markdown` | `MarkdownView.svelte`（走 `renderBubbleMarkdown`，**跟聊天气泡同一份**）|
   * | `sandboxedHtml` | 沙箱 iframe（右栏 `DocApp`） |
   * | `code` | `CodeView.svelte`（行号 + hljs 着色，跟 md 代码块**同一套**配色） |
   * | `docx` | `DocxView.svelte`（`docx-preview` 渲染成 DOM，**白纸黑字**见组件注释） |
   * | `image` | `<img>` |
   * | `plainText` | `<pre>` |
   * | `unsupported` | 白页：「这个格式看不了」+ 外部打开按钮 |
   *
   * ⚠️ **必填**（2026-11-24 修，#918 第 0 步）：它曾经是可选的，理由写着
   * 「Tauri 那条路不返回它 ⇒ 缺省按 `pdf` 处理」。那个「缺省」是**静默降级**，
   * 而真机上的后果比降级更早：`annotations::info` 不判后缀就把文件交给 lopdf，
   * 对 md 直接报错 ⇒ `docInfo` 这个 IPC 就抛了，**根本走不到渲染器选型**。
   * 现在 Rust 侧 `DocInfo.kind` 是必填，由 `kind_of()` 统一算，mock 也真返回。
   * **别再改回可选** —— 可选就等于「允许静默降级成 pdf」。
   *
   * ⚠️ 它曾经是 `"pdf" | "md" | "other"` 三档（#919 引入）。`"other"` 分不出
   * 图片和 docx，前端没法分流 ⇒ #918 第 2 步换成六档 viewer id。
   */
  kind: ViewerId;
};

/**
 * 一个已经起来的外部浏览器窗口（`--app` 模式）。
 *
 * 跟 `legion-core::browser::OpenedBrowser` 对齐。
 */
export type OpenedBrowser = {
  browser: { name: string; path: string };
  /** CDP 端口（已确认就绪）—— 将来要做 CDP 操作就用它 */
  cdpPort: number;
  profile: string;
  /** profile 是不是我们建的临时目录（关掉时会一并删） */
  tempProfile: boolean;
  pid: number;
  /** 实际打开的 URL（本地路径已转成 `file://`） */
  url: string;
  /**
   * ⭐ 这次 open 顺手回收掉的孤儿 pid（`None` = 没回收任何东西）。
   *
   * 「上个 legion 挂了、留了个孤儿占着 profile」时，open 会自己把它收了再开，
   * 而不是报错让 agent 自己动手。
   */
  reclaimedOrphan?: number;
};

/**
 * ⭐ `legion_show` 的结果。
 *
 * **一个 tool 两个面**：agent 拿到的是同一个形状，界面拿到的也是。
 */
/** ⭐ 最近打开文档列表的一项（`legion_core::doc_history::DocHistoryEntry`）。 */
export type DocHistoryEntry = {
  /** 原件路径 */
  path: string;
  /** viewer id（真相在 core 的表里） */
  kind: ViewerId;
  /** 打开时刻（Unix 毫秒） */
  openedAt: number;
};

export type ShowResult = {
  /**
   * ⭐ 怎么呈现的（对应 Rust 的 `document::ShowMode`，**三档**）。
   *
   * | 值 | 谁在画 | 有没有副本 |
   * |---|---|---|
   * | `inline` | 内置 viewer（PDF） | ✅ 有（`editing`） |
   * | `embedded` | ⭐ **右栏文档 app**（除 PDF 以外全部） | ❌ 无 |
   * | `external` | 外部浏览器窗口 | ❌ 无 |
   *
   * ⚠️ **这个决策在 Rust**（`document::show_in`）—— 因为 agent 调 tool
   * 不经过前端，它直接调 core。前端只按 `mode` 呈现，不做判断。
   *
   * ⚠️ 2026-11-25 补 `embedded`：以前这里只有两档 —— #914 ① 让 `show_in`
   * 只回 `inline` / `embedded`（`external` 一个类型都不走了），而 TS 这边
   * 还写着两档旧值。`store.show()` 里那句 `r.mode !== "external"` 碰巧
   * 仍然工作，所以**没有任何东西红过** —— 类型在说谎，编译器一声不响。
   */
  mode: "inline" | "embedded" | "external";
  /**
   * ⭐ **这份文件由哪个 viewer 渲染** —— 跨语言契约点（见 `ViewerId`）。
   *
   * `show_in` 已经算过一遍后缀表了，前端**不再算第二遍**（#918）。
   *
   * ⚠️ 2026-11-25 补：Rust 的 `ShowResult` 从 #942 就有这个字段了，
   * 这边一直没写 —— 于是 mock 想按它填都没处填。
   */
  kind: ViewerId;
  /** 用户的原件 —— **我们永不动它** */
  original: string;

  // ── mode === "inline" 时有值（PDF）──
  /** ⭐ **该读写的那份**（副本）。用户要留，自己另存为。 */
  editing?: string;
  pages?: number;
  /** 副本上现有的标注（含用户标的、agent 标的） */
  annotations: DocAnnotation[];

  // ── mode === "external" 时有值（HTML 等）──
  /** 已经起来的浏览器窗口 */
  external?: OpenedBrowser;
};

/** 要新增的一条高亮（坐标左上原点）。 */
export type NewHighlight = {
  page: number;
  /** 每行的矩形 —— 跨行选区会有多个 */
  rects: [number, number, number, number][];
  text: string;
  /** agent 调用时传 `"legion:agent"` */
  author: string;
};

// ---------- MCP（工作台那一路）----------

/** 怎么连一个 MCP server（跟 core 的 `McpTransport` 对齐）。 */
export type McpTransport =
  /** 本地子进程，走 stdin/stdout —— ⚠️ **只有 Rust 做得来**（前端够不到那个 fd） */
  | { kind: "stdio"; command: string; args: string[]; env: [string, string][] }
  /** 远程，走 Streamable HTTP */
  | { kind: "http"; url: string; headers: [string, string][] };

/** 一个 MCP server 的配置（"它是什么、怎么连"）。 */
export type McpServerConfig = {
  id: string;
  name: string;
  transport: McpTransport;
};

/**
 * 装一个 server 的参数 —— **短名，不是完整 id**。
 *
 * ⚠️ 前缀（`t1.gitea` 那个 `t1.`）由 Rust 按 `owner` 拼，**前端不能自己拼**。
 * 拼错的症状是「装好了但 attach 找不到」，报错里只有「没有叫 t1.gitea 的
 * server」，**看不出是双前缀造成的**（`t1.t1.gitea`）。
 */
export type McpInstallRequest = {
  /** 短名（`gitea`）。不能含 `.` `/` `\` —— Rust 侧会拦。 */
  short: string;
  /** 显示名；`null` ⇒ 用短名 */
  name: string | null;
  /** 归属：具体 agent id；`null` = 公共 */
  owner: string | null;
  transport: McpTransport;
  /**
   * dgc 自营 MCP 标记（#1657）—— registry 条目 `_meta.auth === "dgc-token"` 时 true。
   * 不传 = false；Rust 侧 `InstallRequest` 是 `rename_all = "camelCase"`。
   */
  dgcCredential?: boolean;
  /**
   * ⭐ **图标 URL**（registry 条目的 `icon`）—— 安装时校验后写进 toml `icon`，
   * 右栏 MCP App 在 server 没自报 icons 时兜底显示。不传 / null = 没有。
   */
  icon?: string | null;
};

/**
 * ⭐ **一个 server 的能力面到底怎么了**（#1058 阶段 0.5 → 0.6）。
 *
 * ## 为什么需要这个类型
 *
 * `tools: []` 有两个答案：「它真没工具」和「`tools/list` 拉不到」
 * （401 / 超时 / 5xx）。光看 `tools.length` 分不出来。
 *
 * ⚠️ **不要用 `tools.length === 0` 反推「要登录」** —— 那正是 #1058 修掉的
 * 那个 bug：两种相反的处境说了同一句话。
 *
 * ## 字段全部来自 Rust（`CapabilityOutcome`，serde `camelCase`）
 *
 * | `fetched` | `needsAuth` | 含义 |
 * |---|---|---|
 * | `true` | `false` | 拿到了（工具数可以是 0，那是真没工具）|
 * | `false` | `true` | **要登录** —— `loginEntry` 是入口地址 |
 * | `false` | `false` | 没拿到且不是登录问题（超时 / 协议错 / 5xx）|
 */
export type McpCapability = {
  /** 工具面取到了没有 */
  fetched: boolean;
  /** 没取到，而且 server 说了要先登录 */
  needsAuth: boolean;
  /**
   * server **自己说**它支持 `tools` 能力。
   *
   * ⚠️ 只在 `fetched && 工具数 === 0` 时有用：那时它区分
   * 「它说自己有工具却一个都没给」（可疑）和「它本来就没这个能力」（正常）。
   */
  declaresTools: boolean;
  /** 登录入口（RFC 9728 受保护资源元数据地址）—— `needsAuth` 时一定有 */
  loginEntry: string | null;
  /** 没取到的原始原因（取到了就是 `null`） */
  error: string | null;
};

/**
 * 授权断在**哪一步** —— 后端的 `Stage` 原样过来。
 *
 * ## ⚠️ 为什么必须分类，不能只给一句话
 *
 * 同一句「授权没成功」背后是五种不同的下一步：
 *
 * | 阶段 | 典型成因 | 下一步 |
 * |---|---|---|
 * | `discovery` | PRM / AS 元数据拿不到 | 查对方文档，别急着重登 |
 * | `bind` | 本机端口绑不上 | 重试一次 |
 * | `waiting` | 用户关了标签页 / 点了不同意 | **再点一次**（不怪他）|
 * | `exchange` | code 过期、`invalid_grant` | 重新授权 |
 * | `store` | 文件写不进 / 读不出来 | 查磁盘和权限 |
 * | `internal` | 我们自己的状态坏了 | 重试没用 |
 */
export type McpAuthStage =
  | "discovery"
  | "bind"
  | "waiting"
  | "exchange"
  | "store"
  | "internal";

/**
 * ⭐⭐ **这个 server 的票在不在** —— 界面轮询的就是它（#1058 阶段 3a-2）。
 *
 * ## ⚠️⚠️ 它和 `capability` 是**两个轴**，别拿一个顶替另一个
 *
 * | 轴 | 回答 | 来源 |
 * |---|---|---|
 * | `McpServerView.capability` | 「工具**这次**拿得到吗」 | 对方怎么回的（401 就是 401）|
 * | `McpAuthState`（本类型） | 「票**我们盘上**有没有」 | 我们自己的 secrets 目录 |
 *
 * 四种组合都真实存在：
 *
 * | capability | auth | 意思 |
 * |---|---|---|
 * | `needsAuth` | `idle` | 要登录，还没登 —— 「连接」按钮出现 |
 * | `needsAuth` | `connected` | 盘上有票但对方还是 401 —— **票过期或被撤了** |
 * | `fetched` | `connected` | 正常 |
 * | `fetched` | `idle` | 正常（这个 server 不需要登录）|
 *
 * ⇒ `connected` **绝不等于**「工具就能用了」。界面两个都要说。
 *
 * ## 五支，不是四支
 *
 * `starting`（发现链在跑，还没有地址）和 `pending`（有地址了，等人在浏览器点）
 * 在界面上都显示成「授权中」，但**按钮不一样** —— 前者没有可点的东西。
 */
export type McpAuthState =
  /** 内存里没有在飞的授权，盘上也没有记录。⚠️ **不等于**「它不需要登录」 */
  | { state: "idle" }
  /** 发现链在跑（网络活，几百毫秒到十几秒）。**还没有地址可给** */
  | { state: "starting" }
  /** 已经在等用户在浏览器里点。`expiresInSecs` 是**读的时候现算**的 */
  | { state: "pending"; authUrl: string; expiresInSecs: number }
  /** 盘上有 token。⚠️ `expiresAt: null` = 对方没给 `expires_in`，**不代表不会过期** */
  | { state: "connected"; expiresAt: number | null }
  /** 上一次断在哪一步 + 一句人话 */
  | {
      state: "failed";
      stage: McpAuthStage;
      message: string;
      /** 「再点一次有没有意义」—— **由后端按阶段算好**，界面别自己推 */
      retryable: boolean;
    };

/**
 * 断开的另一半：**对方那边撤掉了没有**（RFC 7009）。
 *
 * ## ⚠️ 为什么这不是一个布尔
 *
 * 三种人话，三种下一步：
 *
 * | | 人话 | 下一步 |
 * |---|---|---|
 * | `revoked` | 对方确认撤销了 | 完事 |
 * | `notAttempted` | 压根没法撤（对方没端点 / 旧版记的票 / 本来就没票） | **去对方那边手动删** |
 * | `failed` | 去撤了，失败了（网络 / 非 200） | 可以再试，也可以去手动删 |
 *
 * ⇒ `notAttempted` 和 `failed` 压成一个的话，一个「没救了」和一个「重试可能行」
 * 会长得一模一样。
 */
export type McpRevocation =
  | { kind: "revoked" }
  | { kind: "notAttempted"; detail: string }
  | { kind: "failed"; detail: string };

/**
 * 一次「断开」的完整交代。
 *
 * ⚠️ `removed` 只说「本地这张票删了没」，`revocation` 才说「对方那边撤了没」。
 * 只看前一个的话，用户以为断开了，去 provider 的授权列表里一看 `legion` 还在。
 */
export type McpDisconnectOutcome = {
  /** 本地那张票真删了（`false` = 本来就没票，**幂等，不是错误**） */
  removed: boolean;
  revocation: McpRevocation;
};

/**
 * 取消一条在飞的授权 —— **三分，不是布尔**。
 *
 * | | 含义 |
 * |---|---|
 * | `cancelled` | 真停了一条在飞的（后台线程被打断，端口释放） |
 * | `notInFlight` | 没有在飞的（已连接 / 早就失败了）—— **幂等，不是错误** |
 * | `internal` | 我们自己的状态坏了，该报 |
 *
 * ⚠️ 把 `internal` 并进 `notInFlight` 的话，一个真实的 bug 会安静地
 * 表现成「本来就没有在跑的」—— 而用户看到的是「我点了取消，它没反应」。
 */
export type McpCancelOutcome =
  | { kind: "cancelled" }
  | { kind: "notInFlight" }
  | { kind: "internal"; detail: string };

/** 装成了。 */
export type McpInstallResult = {
  /** 完整 id（含 `<owner>.` 前缀）—— **必须回显**，它才是 attach / remove 要的 */
  id: string;
  /** 实际写到哪个文件 */
  toml: string;
  /** 这个 id 原本就注册了（被覆盖） */
  replaced: boolean;
  toolCount: number;
  tools: string[];
  /**
   * ⭐ **能力面到底怎么了**（#1058 阶段 0.6）。
   *
   * `null` / `undefined` = **没尝试连**（server 是 `enabled = false`）—— 那是「不知道」。
   *
   * ⚠️ 它在 `toolCount` 旁边：`toolCount === 0` 单独看是假的
   * （「本来没工具」和「要登录」都是 0）。判就判这个。
   */
  capability?: McpCapability | null;
  /** 明文密钥警告（**只警告不拦**） */
  warnings: string[];
};

/**
 * ⭐ **一份配置的磁盘原样**（给「设置」编辑态填表单）。
 *
 * ## ⚠️ 它的 `env` / `headers` 里是**引用**（`"${secret:gitea}"`），不是真 token
 *
 * 这不是「后端还没来得及展开」，是**唯一正确的形态**：编辑保存要把这份
 * 写回盘，展开过的写回去 = 明文 token 落盘（2026-11-15 事故）。
 *
 * | 从哪来 | `env` 里是什么 | 能不能用来填编辑表单 |
 * |---|---|---|
 * | `readMcpServerConfig` | 引用 | ✅ |
 * | `listMcpServers` | **压根没有**（`endpoint` 明写了不带 env） | ❌ 填了就丢 |
 */
export type McpConfigView = {
  /** 完整 id（`t1.gitea`） */
  id: string;
  name: string;
  /** 归属：`null` = 公共 */
  owner: string | null;
  transport: McpTransport;
  /** 这份住在哪个文件里（界面显示「写到哪」的唯一依据） */
  toml: string;
};

/**
 * 改一份**已有**配置 —— 完整 id，**不是** 短名 + owner。
 *
 * ⚠️ 为什么跟 `McpInstallRequest` 不一样：装的时候 id 不存在，前缀得由 Rust
 * 按归属拼；改的时候 id 已经存在了，让前端拆开再拼回去就多一条能对不上的路。
 */
export type McpUpdateRequest = {
  /** 完整 id（`t1.gitea`）—— 归属从**文件所在目录**求，不由前端声明 */
  id: string;
  /** 显示名；`null` ⇒ 用短名（跟装的时候同一套规则） */
  name: string | null;
  transport: McpTransport;
};

/**
 * 删掉了。
 *
 * ⚠️ 三个字段各自回答一个「现在到底怎么样了」，不能合并：
 * - `trash`：那份配置**去哪了**（`null` = 它本来就没有文件，是运行时注册的）
 * - `wasRegistered`：它原来在注册表里吗
 * - `clearedState`：`mcp-state.json` 里那条开关记录清掉了吗（不清的话重装同名会继承「关着」）
 */
export type McpRemoved = {
  id: string;
  /** 回收站落点（`null` = 本来就没有配置文件） */
  trash: string | null;
  wasRegistered: boolean;
  clearedState: boolean;
};

/** 一条界面资源（`ui://` 那些）。 */
export type McpUiResource = {
  uri: string;
  mime?: string;
  name?: string;
};

/**
 * MCP App 的 CSP 域名白名单（对齐 Rust `UiResourceCsp` / ext-apps `McpUiResourceCsp`）。
 *
 * ⚠️ 空 list / 省略 ⇒ 对应指令按规范走**安全默认**（`'none'`）——
 * 不是「不限」。映射见 `lib/workbench/csp.ts`。
 */
export type McpUiResourceCsp = {
  /** → `connect-src`（fetch / XHR / WebSocket） */
  connectDomains?: string[];
  /** → `img-src` / `script-src` / `style-src` / `font-src` / `media-src` / `worker-src` */
  resourceDomains?: string[];
  /** → `frame-src`（省略 ⇒ `'none'`） */
  frameDomains?: string[];
  /** → `base-uri`（省略 ⇒ `'none'`） */
  baseUriDomains?: string[];
};

/** MCP App 请求的权限（对齐 Rust `UiResourcePermissions`；键存在 = 要这个权限） */
export type McpUiResourcePermissions = {
  camera?: boolean;
  microphone?: boolean;
  geolocation?: boolean;
  clipboardWrite?: boolean;
};

/** `resources/read` 的 `contents[0]._meta.ui`（对齐 Rust `UiResourceMeta`） */
export type McpUiResourceMeta = {
  csp?: McpUiResourceCsp;
  permissions?: McpUiResourcePermissions;
  prefersBorder?: boolean;
};

/**
 * 一条工具的成本（对齐 Rust `ToolCost`）。
 *
 * ⚠️ 全是**估算**（`cl100k_base` 基准，不是目标模型的 tokenizer）——
 * 字段名里的 `Est` 是刻意的，不让人当成精确值。
 */
export type McpToolCost = {
  name: string;
  /** 工具名本身的 token（tushare 269 个工具名 ≈ 958 tokens，不是零头）*/
  nameTokensEst: number;
  descriptionTokensEst: number;
  /** ⭐ 通常是大头（实测 tushare 占 85%）*/
  schemaTokensEst: number;
  /** 原始字符数（「多少字」比「多少 token」直观） */
  descriptionChars: number;
  schemaChars: number;
};

/**
 * 一个 server 的总成本（对齐 Rust `McpCost`）。
 *
 * ⚠️⚠️ `toolsTokensEst` **不是三块相加** —— 它按完整序列化后的 payload 算，
 * 含 JSON 结构开销（`"name"` 重复 N 次、花括号、引号、逗号）。
 * 实测三块相加 1,381 vs 实际 1,666，**差 17%**。
 * ⇒ UI 必须把差额单独显示，否则人会以为数字算错了。
 */
export type McpCost = {
  toolsTokensEst: number;
  /** 每个工具的细分（给 UI 排序 / 看谁最贵）*/
  perTool: McpToolCost[];
};

/**
 * 一个 MCP server 的**视图**（配置 + 状态拍平，给前端用）。
 *
 * ⚠️ 判据：前端**不该认识 Rust 的枚举布局**（那是适配器的活 —— 只翻译）。
 * 所以状态是字符串，不是枚举。
 */
export type McpServerView = {
  id: string;
  name: string;
  /**
   * ⭐ **这份配置住在谁的目录里** —— MCP hub 唯一的「归属」轴。
   *
   * | 值 | 意思是 |
   * |---|---|
   * | `undefined` / `null` | **公共**：`~/.legion/mcp/<id>.toml` |
   * | `"t1"` | `~/.legion/profiles/t1/mcp/<id>.toml` |
   *
   * ## ⚠️ 它**不是**「此刻谁在用」
   *
   * 「谁在用」是 attach —— 存在内存注册表里、带 TTL，不落盘。
   * owner 决定**谁能 attach**，attach 决定**谁在付 token**，两件事。
   *
   * ⚠️ 之前这个字段根本没传——前端 grep `owner` 是 0 命中（#473）。
   */
  owner?: string;
  /**
   * 本平台要不要跑它（**人的开关**，不是状态）。
   *
   * `false` ⇒ 启动时不拉起、agent 也 attach 不了（软删除）。
   * ⚠️ 跟 `status` 是两件事：`enabled: true` + `status: "failed"` 是「人想跑但它挂了」。
   */
  enabled: boolean;
  status: "stopped" | "ready" | "failed";
  /** `status === "failed"` 时的原因（不猜，是 server 给的） */
  error?: string;
  /**
   * ⭐ **此刻有几个调用压着它、最老那个多久了**（#858）。
   *
   * `null` = 此刻没有调用在飞。
   *
   * ## ⚠️⚠️ 这不是状态，别把它当状态用
   *
   * | 轴 | 回答 | 什么时候变 |
   * |---|---|---|
   * | `status` | 「它连得上吗」 | 起 / 挂 |
   * | `inFlight` | 「此刻有没有东西压着它」 | **每次调用**（进出各一次）|
   *
   * 一个 `ready` 的 server **完全可以**有调用在飞 —— 那叫正常。它卡住时
   * `status` **照样是 `ready`**，**这正是当初看不出问题的原因**。
   *
   * ⇒ 判据：**「在飞」和「失败」是两件事**，不能互相顶替。
   * 任何「超过 X 秒就标 `failed`」的写法都会把一次会成功的慢调用
   * 说成失败（#832 实测同一个调用 7.8s / 50s，跨两个数量级）。
   *
   * ## ⚠️ `oldestMs` 是**读的时候现算**的
   *
   * 后端每次 `listMcpServers` 重新减一次时间。所以**界面不重拉它就不涨** ——
   * 不按秒刷的话，那个数字永远停在打开面板那一刻，变成一个
   * 「看起来报了其实冻住」的假象（比不报更糟：人会以为没卡）。
   */
  inFlight?: { calls: number; oldestMs: number } | null;
  /** 就绪时有：它有哪些工具 */
  tools: ToolDescriptor[];
  /** 就绪时有：它提供哪些界面资源 */
  uiResources: McpUiResource[];
  /**
   * ⭐ **右栏 MCP App 的图标候选**（已过安全闸）：
   * `ready` 且 server 握手里自报了 `serverInfo.icons` ⇒ 那些；否则 / 为空 ⇒ toml `icon` 兜底。
   * 工具级 `tools[].icons` 照旧在 `tools` 里。旧后端不发这个字段 ⇒ 前端按空处理。
   */
  icons?: McpIcon[];
  /**
   * ⭐⭐ **盘上真有这份配置文件吗** —— 界面**只显示 `true` 的**。
   *
   * ## 为什么需要它（煊 2026-11-14 定的判据）
   *
   * hub 回答的是「这份配置在**哪些目录**里有」。没有落盘 toml 的
   * （只在内存注册表里的）**不该出现在给人的界面里** ——
   * 既无法开关，找到也打不开，纯噪音。
   *
   * ⚠️ 但后端**不会**在数据层过滤掉：`legion_mcp` 工具那边照旧要能看见它们。
   * 过滤只在 UI 层。
   */
  configPresent: boolean;
  /**
   * **怎么连的**（人话摘要，做副标题）。
   *
   * `npx -y @magpie/mcp-hub` / `https://api.example.com/mcp`
   *
   * ⚠️⚠️ **绝不含环境变量** —— 那里是展开后的真 token。Rust 侧有测试钉住。
   */
  endpoint: string;
  /**
   * ⭐ **这套工具面要花多少 token**（`null` = 还没测过）。
   *
   * ## 为什么是 `null` 而不是 `0`
   *
   * 只有 `status === "ready"` 才有 —— 没起进程就拿不到 `tools/list`，
   * 无从算起。**`0` 会被读成「不花钱」**，那是假的（静默失效）。
   * 界面上要显示「未检测」/「开一下才知道」。
   */
  cost: McpCost | null;
  /**
   * ⭐⭐ **能力面到底怎么了**（#1058 阶段 0.6）。
   *
   * ## 为什么列表页也需要它
   *
   * `status === "ready"` 只回答「握手通了」—— 一个 `tools/list` 回 401 的 server
   * **握手是通的**，于是它照样是绿点 +「0 个工具」+「0 tok」。三个谎叠在一起，
   * 而「要登录」那句永远不会出现在界面上。
   *
   * | 值 | 什么情况 |
   * |---|---|
   * | `undefined` / `null` | 没起 / 挂了 / 没尝试连 —— **不知道** |
   * | `{fetched: true}` | 拿到了 |
   * | `{needsAuth: true}` | **要登录**（`loginEntry` 是入口）|
   * | `{fetched: false, needsAuth: false}` | 没拿到且不是登录问题 |
   *
   * ⚠️ 老版本后端（< 0.5.6）不发这个字段 ⇒ 前端要**降级到只数工具数**，
   * 不能因此崩掉或显示「取不到」。判据在 `serverHeadline()`（`model.ts`）。
   */
  capability?: McpCapability | null;
};

/**
 * ⭐ **一个 MCP 订阅源**（`~/.legion/registries.toml`，issue #355 / P2）。
 *
 * 回答「**从哪几处找可装的 server**」。⚠️ 三个别混：
 *
 * | 问题 | 谁答 |
 * |---|---|
 * | 有哪些可装的 | Hub（拉 registry，**会过期、不可信**） |
 * | 这台机器装了哪些 | `~/.legion/mcp/*.toml`（真值） |
 * | **从哪拉** | 本类型 |
 *
 * ## ⚠️⚠️ `secretRef` 只存**名字**，不是值
 *
 * 对应 `~/.legion/secrets/<名字>`（600）。真值**永远不会出现在这个对象里** ——
 * Rust 侧 `Registry` 结构体里根本没有能装真值的字段（填不进去，不是"别填"）。
 * 理由跟 `${secret:gitea}` 一样：`registries.toml` 会被贴进 issue、
 * 发给同事、提交进 git。
 */
export type RegistryInfo = {
  /** 稳定 id（落盘键 / 缓存文件名）。⚠️ 改它等于换一个源 */
  id: string;
  /** 显示名（可以中文、可以改） */
  name: string;
  /** 拉取地址。`null` = 内置源（地址不暴露：前端用内置常量），或没配地址 */
  url: string | null;
  /** 订阅视图里关掉它 —— **不删**（关了还能再开） */
  enabled: boolean;
  /** ⚠️ secrets 里的**名字**（如 `"corp-registry"`），不是 token 本身 */
  secretRef?: string;
  /** 上次成功拉取的 unix 秒。缺失 = 从没拉过 */
  lastFetchedAt?: number;
  /** 上次失败的**人话原因**（原样给用户看） */
  lastError?: string;
};

/**
 * ⭐ **一个源的 hub 缓存**（`~/.legion/mcp/hub-cache/<source-id>.json`）。
 *
 * ⚠️ 缓存是「上次看到的」，**不是真值** —— Hub 的数据永远不能直接喂给 agent。
 *
 * ⚠️ `fetchedAt` **必填**：一份说不出时间的缓存等于不可信
 * （界面没法说「这是昨天 18:20 的，不是最新的」）。
 * 见 `docs/design/README.md`：状态陈旧的「假成功」比明确失败更危险。
 */
export type HubCacheInfo = {
  /**
   * 归一化后的条目。⚠️ 形状定义在 `lib/mcp/hub/types.ts`（只此一处）——
   * 这里只转发，不另写一份（同 `AccountInfo` 的做法）。
   */
  entries: HubEntry[];
  /** 这份缓存什么时候拉的（unix 秒） */
  fetchedAt: number;
};

/**
 * 一条消息。
 *
 * ⚠️ **是联合，不是带可选字段的同一个形状** —— user 和 assistant 的结构
 * 本来就不一样：user 只有一段文字，assistant 是「若干次迭代」。
 *
 * 写成 `{ parts?, iters?, ... }` 会让「user 带 iters」「assistant 只有 parts」
 * 这些**非法状态在类型上成立**，然后靠约定记着不去碰。用联合类型，
 * 结构上就表达不出来 —— 判据：「用结构挡住错误，不靠记得」。
 */
export type ChatMessage = UserMessage | AssistantTurn;

// ══════════════════════════════════════════════════════════════════════
// 从库里读回来的**事实**（不是渲染形状）
// ══════════════════════════════════════════════════════════════════════
//
// ⚠️ 这几个类型和上面的 `ChatMessage` **不是一回事**：
//
// | | 上面那套 | 这一套 |
// |---|---|---|
// | 形状 | 渲染要什么（user + assistant(iters)） | 库里存了什么（扁平消息序列） |
// | 谁组装 | — | 前端纯函数 `history.ts` |
//
// 为什么不干脆让后端组装好：**「第 N 条 assistant = iter N」是渲染语义**，
// 不该让壳知道时间线怎么画。壳只把事实递出来。

/** 消息角色。跟 `ides_core::Role` 一一对应。 */
export type StoredRole = "system" | "user" | "assistant" | "tool";

/**
 * 一个结构化片段（多模态）。
 *
 * ⚠️ 图片在这里，不在 `content` —— `content` 只是文本视图。
 */
export type StoredPart = { kind: "text"; text: string } | { kind: "image"; url: string };

export type StoredToolCall = {
  id: string;
  name: string;
  /** 原始 JSON 字符串（不解析、不美化） */
  arguments: string;
};

/** 库里的一条消息。 */
/**
 * **这条消息是人说的，还是引擎/agent 自己塞的？**（ides-core#18）
 *
 * `role: "user"` **不够**：引擎注入的告知（如打断通知）在协议上必须是
 * `role: user`（LLM 只认 user 能接收运行时输入），但它不是人说的。
 *
 * ⚠️ 别靠 `content.startsWith("[IMPORTANT]")` 判断 —— 那是「用字符串编码类型」：
 * 上游文案一改就静默失效，而且用户手打一行 `[IMPORTANT]` 开头会被误伤。
 */
export type StoredOrigin = "user" | "injected";

export type StoredMessage = {
  role: StoredRole;
  /**
   * 谁说的。
   *
   * `undefined` = **不知道**（v4 之前落的老数据没存过这个字段）。
   * ⚠️ 不要给 `undefined` 编一个默认值当成事实 —— 见 `history.ts` 怎么兜。
   */
  origin?: StoredOrigin;
  content: string;
  /** 多模态真身；空数组 = 纯文本消息 */
  parts: StoredPart[];
  /** 思维链。`undefined` = 这轮没思考（不是空串） */
  reasoning?: string;
  /** 空数组 = 没调工具 */
  toolCalls: StoredToolCall[];
  /** 只有 role="tool" 有 —— 对应哪次调用 */
  toolCallId?: string;
};

/** 一轮对话的**完整内容**（`agentGetTurn` 的返回）。 */
export type StoredTurn = {
  id: string;
  agentId: string;
  /** UTC ISO8601 */
  startedAt: string;
  /**
   * 这一轮总耗时（毫秒）。
   *
   * ⚠️ `undefined` = **没测到**，不是 0。
   * 目前 ides-core 不产出 turn 级耗时，适配器也不掐第二份表 ⇒ 落库就是空。
   */
  elapsedMs?: number;
  /** 非正常收尾的原因。`undefined` = 正常结束 */
  endReason?: IterEndReason;
  /** 最后一次模型回复怎么停的（截断 / 被拦截才有值）。`undefined` = 正常 */
  lastFinish?: ReplyFinishKind;
  /** ⭐ 本轮 token 用量 + 估算费用（#1593）。`undefined` = 没采到 */
  usage?: TurnUsage;
  /** `endReason = "failed"` 时的错误详情 */
  error?: string;
  /** 详情读回来时是 0（游标只对列表有意义） */
  cursor: number;
  messages: StoredMessage[];
};

/** 一轮的**摘要**（`agentGetMessages` 的返回，列表页用）。 */
export type TurnBrief = {
  id: string;
  /** ⭐ 翻页游标 —— 下一页把它原样传给 `beforeSeq` */
  cursor: number;
  agentId: string;
  startedAt: string;
  elapsedMs?: number;
  endReason?: IterEndReason;
  /**
   * 用户问题**全文**（不截断）。
   *
   * ⚠️ 2026-10-28 改：原来叫 `preview` 且截到 50 字。
   * 现在**后端一个字都不截** —— 截多少字取决于窗口宽度和字号，
   * 那是渲染层的事（CSS `text-overflow: ellipsis`）。
   *
   * ⇒ 显示时用 `text-overflow: ellipsis` 自己截，**别再二次截字符串**。
   */
  firstUser: string;
  /**
   * ⭐ agent 这一轮的**结论段**（最后一条 assistant 消息的最后一个非空段）。
   *
   * `undefined` = 这一轮没有 assistant 消息（中断了 / 还在跑）。
   */
  lastReply?: string;
  messageCount: number;
};

/**
 * 一条**工具调用**的摘要（列表页用，不含参数全文）。
 *
 * ⚠️ 跟 agent 用的 `legion_audit` 工具返回**形状一致** —— 同一张表、同一批 core 函数。
 */
export type ToolCallBrief = {
  /** 游标锚点（单调递增，拿它当下一页的 `cursor`） */
  seq: number;
  /**
   * 这条流水**属于谁**（不是「谁在查」）。
   *
   * ⚠️ 2026-11-25 加（#950）：`legion_audit` 支持 `scope: "all"` 之后，一页里会
   * 混着多个 agent 的流水。没有这个字段，界面上就分不清是谁干的。
   *
   * `scope: "self"`（默认）下它就是调用者自己 —— 一样给，别靠「只有 all 才有」去推。
   */
  agentId: string;
  turnId: string;
  callId: string;
  /** 第几次迭代（1-based） */
  iter: number;
  name: string;
  /**
   * ⚠️ **三态**：
   *
   * | 值 | 含义 |
   * |---|---|
   * | `true` | 跑了且成功 |
   * | `false` | 跑了但业务失败 |
   * | `undefined` | **请求了但没收到结果**（崩了 / 被中断 / 还在跑）|
   *
   * `undefined` **不是失败** —— 别拿它当失败显示。
   */
  ok?: boolean;
  /** 短原因（超时 / 被中断 / 未知工具） */
  detail?: string;
  elapsedMs?: number;
  /** 结果多大（**只存大小**，全文在聊天记录里） */
  resultSize?: number;
  startedAt: string;
  /** 参数的**摘要** —— 全文用 `agentGetToolCall` 按 seq 查 */
  argsPreview: string;
  /** `arguments` 的**原始字节数** —— 让你知道摘要丢了多少 */
  argsSize: number;
};

/** 这一页的**态势** —— 「我原本不知道的整体是什么」。 */
export type AuditStatus = {
  /** 符合**当前筛选**的一共多少 */
  matched: number;
  /** 这个 agent **一共**多少（不带筛选） */
  scanned: number;
  hasMore: boolean;
};

export type ToolCallPage = {
  items: ToolCallBrief[];
  status: AuditStatus;
  /** 下一页的游标（`status.hasMore === false` 时是 `undefined`） */
  nextCursor?: number;
};

/** 一条工具调用的**完整记录**（详情抽屉用）。 */
export type ToolCallDetail = {
  seq: number;
  turnId: string;
  callId: string;
  iter: number;
  name: string;
  /** ⭐ **参数全文**（不截断）—— 截多少字是渲染层的事 */
  arguments: string;
  ok?: boolean;
  elapsedMs?: number;
  detail?: string;
  resultSize?: number;
  /**
   * 结果正文（`chat_message.content` 原样，**不截**）。
   *
   * ⚠️ `undefined` 时有**两种完全不同的含义**，看 {@link ToolCallDetail.turnEnded}：
   * 轮次没收尾 = 还没写；轮次收尾了 = 真丢了。
   * 区分逻辑在 `lib/records/result-view.ts`（纯函数，有单测）。
   */
  result?: string;
  /**
   * 这一轮收尾了没。
   *
   * ⚠️ `chat_message` 是 **TurnEnd 才写**的 —— 轮次还在跑时，
   * 已跑完的工具调用天然是「`ok` 有值、正文不在」。
   * 把这种说成「内容没有落库」就是撒谎（#387）。
   *
   * ⭐ 判据是 **`chat_turn` 行在不在**，不是 `end_reason`：正常完成也落 NULL。
   */
  turnEnded: boolean;
  startedAt: string;
};

/** 用户说的话。只有一段文字，没有迭代概念。 */
export type UserMessage = {
  kind: "user";
  id: string;
  text: string;
  /**
   * ⭐ **这一轮开始的时间**（ISO 8601，UTC）。
   *
   * 用途：**每日分割线**（`ChatView` 按本地时区分组）。
   *
   * ⭐ **实时消息的 `at` 是回填的**：用户点发送时气泡就先画出来了（乐观插入），
   * 那一刻引擎还没开跑，不知道这一轮算哪天。等 `turnStart` 到了，
   * `reducer` 把这个值同时写到「尾部那条 user 消息」和「新建的 assistant 消息」上。
   *
   * 所以本字段是 `?`：**`turnStart` 到达之前它就是没有** ——
   * 那就不知道是哪天，分割线不该凭空插一条。
   */
  at?: string;
};

/**
 * agent 的一轮输出 = 若干次迭代。
 *
 * # 为什么是两层（turn ⊃ iter），不是平铺的 parts[]
 *
 * 上游 `AgentEvent` 就是三层：`TurnStart` ⊃ `IterStart` ⊃ `ToolStart/ToolComplete`。
 * 平铺会**丢掉「跑了几轮」这个信息** —— 而它正是时间线那条竖线 + 圆点在表达的东西。
 *
 * `iter = 一次 LLM 调用 + 它要求的工具全部跑完`（煊 2026-10-22 拍板 B 方案）。
 */
export type AssistantTurn = {
  kind: "assistant";
  /** = `turn_id` 的字符串形式（legion 侧 `mid(turn_id)` 生成） */
  id: string;
  /**
   * ⭐ **这一轮开始的时间**（ISO 8601，UTC）—— 每日分割线用。
   *
   * ⚠️ 跟同 turn 的 `UserMessage.at` **是同一个值**（都来自 `turn.startedAt`）。
   * 分割线只认 turn 边界，不认「消息」（一轮里翻不了天）。
   */
  at?: string;
  /** 按发生顺序排列的迭代。空数组 = 刚开始、一个 iter 都没起来 */
  iters: Iter[];
  status: "streaming" | "done" | "error";
  error?: string;
  /**
   * 这一轮总耗时（毫秒）。
   *
   * 两个来源（**语义不同，不是重复事实源**）：
   * - **实时**：前端从 `turn_start` 到 `done` 掐表（含 IPC / 渲染排队）
   * - **历史**：从库里的 `chat_turn.elapsed_ms` 读（适配器在 TurnStart→TurnEnd 之间测）
   *
   * ⚠️ 2026-10-27 变了：原来这里写着「历史消息不显示任何时间信息」，
   * 那是当时**没数据**的取舍。现在数据存下来了（#29），历史也显示。
   *
   * `undefined` 仍然可能（老数据 / 没测到）—— 渲染层「没有就不画」，不给兜底值。
   */
  elapsedMs?: number;
  /**
   * **最后一次模型回复**是怎么停的（被截断 / 被内容策略拦截才有值）。
   *
   * ## ⚠️ 跟 `iters[].endReason` 是两个维度，不是二选一
   *
   * | | 回答什么 | 粒度 |
   * |---|---|---|
   * | `endReason` | **这一次迭代**为什么结束 | 每个 iter 一个 |
   * | `lastFinish` | **最后一次 LLM 调用**为什么停 | 一轮一个 |
   *
   * 两者能**同时**成立：模型被 `length` 截断 → 但那次的 `tool_calls` 已经
   * 解析出来（`id`/`name` 收到、`arguments` 半截）⇒ 循环继续 ⇒ 反复撞上限
   * ⇒ 最终 `endReason = max_iterations`、`lastFinish = "length"`。
   *
   * ⇒ 展示层**必须合并**（否则用户只看到「跑满迭代」，真因被盖掉）。
   * 见 `ChatMessage.svelte` 的 `reasonText`。
   */
  lastFinish?: ReplyFinishKind;
  /**
   * ⭐ 本轮 token 用量 + 估算费用（#1593）—— turn 级，跟 `elapsedMs` 同层。
   *
   * 两个来源（**同一个事实源**：router 旁路账本 `usage_ledger::summarize`）：
   * - **实时**：`done` 事件带回来
   * - **历史**：从 `chat_turn.usage_json` 读（同一个结构）
   *
   * ⚠️ `undefined` = 没采到（老数据 / 那一轮没走 router）⇒ **不画**，不编 0。
   */
  usage?: TurnUsage;
};

/**
 * ⭐ 一轮的 token 用量汇总（#1593）—— 对应 Rust 的 `TurnUsage`。
 *
 * ⚠️ 三个「不知道」要保持 `undefined`，不能压成 0：
 * - `cachedTokens` 缺席 = 有一条记录的 provider 没说缓存命中（**不知道**，不显示命中率）
 * - `totalUsd` 缺席 = 至少一个真模型在价表里查不到（**不填 0 价**）
 * - `priceSource` / `priceUpdatedAt` = 算价用的价表哪一档 / 哪一天的价
 */
export type TurnUsage = {
  /** 总输入 token（含缓存命中部分） */
  inputTokens: number;
  /** 输出 token */
  outputTokens: number;
  /** 其中命中缓存的部分；`undefined` = 不知道 */
  cachedTokens?: number;
  /** 这一轮里成功采到 usage 的请求数（iter 数） */
  calls: number;
  /** 估算费用（USD）；`undefined` = 有模型查不到价，不算 */
  totalUsd?: number;
  /** 价表来源：`fresh` / `cache` / `embedded` */
  priceSource?: string;
  /** 价表日期（上游 `updated_at`） */
  priceUpdatedAt?: string;
};

/**
 * 一次迭代**非正常**结束的原因。
 *
 * ⚠️ 正常收尾**不在这里** —— 它对应 `endReason` 缺席，前端不显示任何提示。
 * 「这一轮没有输出」也不能加提示：LLM 感到尴尬就不吐正文，那不是故障
 * （煊 2026-10-22）。
 *
 * ⚠️ 取值必须和 `contracts/agent-event-wire.json` 一致 ——
 * `agent-event-wire.test.ts` 用 `Record<IterEndReason, true>` 穷举守着。
 */
export type IterEndReason = "aborted" | "max_iterations" | "failed";

/**
 * **模型回复**是怎么停的（不是「这一轮怎么结束」—— 那是 {@link IterEndReason}）。
 *
 * ⚠️ 只有「结构正常但内容异常」这两档 —— `stop` / `tool_calls` 对用户不可见，
 * 不出现在这里（它们跟「没有」同义）。
 *
 * ⚠️ 取值必须和 `ReplyFinish`（`legion-core/src/domain/chat.rs`）一致。
 */
export type ReplyFinishKind = "length" | "content_filter";

/** 一次迭代（= 一次 LLM 调用 + 它要求的工具全部跑完）。 */
export type Iter = {
  /** 第几次迭代，**从 1 开始**（跟上游 `IterStart.iter` 一致，跟「第几轮」的直觉一致） */
  index: number;
  /** 这次迭代里按真实顺序发生的片段 */
  parts: MessagePart[];
  /**
   * 怎么结束的。**缺失 = 正常结束**（不显示任何提示）。
   *
   * ⚠️ `MaxIterations` 必须显式提示 —— 否则用户以为它还在想，其实已经放弃了。
   */
  endReason?: IterEndReason;
};

/**
 * 从磁盘**发现**到的 agent（= `legion-core` 的 `AgentProfile`）。
 *
 * ⚠️ 跟下面的 `Agent`（UI 要的形状）**不是一回事**：
 * 这个是「**找到的那个人**」，那个是「**列表要显示的那一行**」。
 * 前者是事实，后者要拼上 preview / workbench（那些不在磁盘上）。
 */
export type DiscoveredAgent = {
  /** agent 标识 = profile 名 = 房间名（1:1，同一个东西） */
  id: string;
  /** 显示名（骨架期 = id） */
  name: string;
  /** 它的房间在哪（隔离落点） */
  home: string;
  /**
   * 昵称 —— 用户平时怎么叫它（**可选**，纯显示层）。
   *
   * ⭐ 跟 `id` 是**两套机制**（AGENTS.md 2026-10-24 立）：
   * `id` = 目录名 = **已进记忆**，不能改；
   * 昵称 = 用户打的备注，**纯显示、可改、不刻入 agent 上下文**。
   *
   * ⚠️ 缺省（老 profile 没有 `legion.toml`）= `undefined`，
   * **不要回填成 id** —— 「用户没起昵称」和「昵称恰好等于 id」是两件事。
   */
  nickname?: string;
  /**
   * 个性底色（4 轴 + 评价标签）。
   *
   * ⭐ **四轴创建后锁死，评价标签可改**（issue #772，2026-11-20 煊拍板）：
   * 四轴从固定枚举里挑、是骨架；评价是用户自由写的「用户怎么看它」——
   * 用户当然能改自己的看法（走 `updateAgentTags`）。
   *
   * ⚠️ 缺省 = **没有设定过**（老 profile，或四轴都没选且评价也清空了）。
   * UI 要显示「未设定」，**绝不能编一组默认值** —— 那等于平台替它决定「你是谁」。
   */
  personality?: Personality;
  /**
   * **入职日期**（`YYYY-MM-DD`）—— 那个 profile 目录的创建时间。
   *
   * ⚠️ 纯显示层（工牌上那一行「加入」）。
   * ⚠️ 拿不到 ⇒ `undefined`，UI **不显示这一行**，**不要编「今天」**。
   */
  joined?: string;
  /**
   * 头像（`open-bot-avatar` 的 spec）—— **纯显示层，可改**。
   *
   * ⭐ 跟 `nickname` 归一类，不跟 `personality` 归一类：
   * 人格是出生时设定、创建后不可改；头像只是外观，随时可以换。
   *
   * ⚠️ 缺省 = **没设过**（老 profile 全都没有）⇒ UI **退回首字母**。
   * **不编默认头像** —— 同上，那是平台替它决定「你长什么样」。
   */
  avatar?: AvatarSpec;
  /**
   * ⭐ **这个 agent 用哪个真模型**（如 `deepseek-flash`）—— `undefined` = 没单独配
   * ⇒ 用平台默认（#612 / #619）。
   *
   * ## ⚠️ 为什么这个字段在前端一直没被发现（2026-11-17 才补）
   *
   * Rust 的 `AgentProfile` **早就带着它**（`FsProfileStore::list()` 从
   * `legion.toml` 读），`list_agents` 也是原样返回整份 —— 只是这个 TS 类型
   * 没声明，于是前端拿不到、也没人喊「缺」。
   *
   * ⇒ 教训：**契约里没写的字段 = 事实上不存在**，哪怕线上已经在传了。
   *    （同 `avatar` 的教训：类型是给下一个人的说明书，不是给编译器的。）
   *
   * ⚠️ 是**真模型 id**，不是逻辑名（`adai` 那种）。拿它跟 `ModelChoices.models[].model` 比。
   */
  model?: string;
  /**
   * 那个模型属于哪个 provider（`undefined` = 用平台默认 provider）。
   *
   * ⚠️ 跟 `model` 一样只是**引用**（provider 的 id）；base_url / api_key 在
   * `providers.toml` + `secrets/` 那侧，前端拿不到也不该拿。
   */
  provider?: string;
  /**
   * ⭐ **思考强度**（`reasoning_effort`）—— `undefined` = 用平台默认档（#612 / #619）。
   *
   * ⚠️ `undefined`（不传这个字段，让上游用它的默认档）跟「选了 medium」
   * 是**两件不同的事** —— 别在前端补成某个具体档。
   */
  effort?: ModelEffortValue;
  /**
   * ⭐ **音色偏好**（#1510）—— 聊天消息块 TTS 用它选音色。
   *
   * `"female"` → stella（女声）、`"male"` → tide（男声）。
   * 用户/agent 不面对具体音色 ID，只面对男女。
   *
   * ⚠️ `undefined` = **没设过**（老 profile 全都如此）⇒ 消费层回落默认女声
   * （stella）。**不要回填成 `"female"`** —— 「没配」和「显式配了女声」
   * 是两件事（同 `nickname` / `avatar` 的判据）。
   */
  voice?: VoiceValue;
  /**
   * ⭐ **备注标签**（2026-12-14）—— 用户给伙伴贴的一句话（岗位 / 负责内容）。
   *
   * ⚠️ **纯展示，不进上下文**：`system_prompt_for()` 不读这个字段。
   * 显示在左栏伙伴名字那一行，放不下就省略号截断（200 字上限在后端挡）。
   *
   * ⚠️ `undefined` = **没填**（老 profile 全都如此）⇒ 左栏**不显示备注**，
   * **不要回填成空串** —— 「没填」和「填了空」是一回事，都不占位。
   */
  note?: string;
};

/**
 * 头像的**形状定义** —— 跟 `open-bot-avatar` 的 spec 一一对应。
 *
 * ## ⭐ 为什么是数据，不是一个形状名
 *
 * 形状名的话只能用库里内置的 7 个，而且升级库时枚举会漂。
 * 这个 spec 本来就是数据驱动的：一条 `0 0 100 100` 的 SVG path + 眼睛位置。
 * ⇒ 官网编辑器导出的 22 种都能用、agent 自己生成的样子也能存。
 */
export type AvatarSpec = {
  /**
   * 形状 id（`mug` / `chat` / 自定义）。
   *
   * ⚠️ **只用于显示和高亮选中项**，别拿它当「到底是哪个形状」的依据 ——
   * 真正的真相是 `path`。
   */
  id: string;
  /** `0 0 100 100` 坐标系下的一条闭合路径 */
  path: string;
  /** 眼睛：中心点 + 间距 + 缩放 */
  eyes: AvatarEyes;
  /** 主体颜色（`#rrggbb`）。缺省 = 用渲染器的默认色 */
  color?: string;
};

/** 眼睛在头像里的位置（跟 `open-bot-avatar` 的 `eyes` 字段一一对应） */
export type AvatarEyes = {
  /** 两眼中心 x（0-100） */
  x: number;
  /** 眼睛的高度（0-100） */
  y: number;
  /** 两眼间距（0-100） */
  spacing: number;
  /** 眼睛大小倍率 */
  scale: number;
};

/**
 * 个性底色：**4 个对立轴**（每轴取一端或不选）+ 1 个自定义标签。
 *
 * ## ⭐ 为什么是对立轴，不是"最多勾 10 个标签"
 *
 * 限定数量**解决不了自我矛盾** —— 10 个里放「内向 + 话痨」照样打架。
 * 人格本来就是按**维度**给的，一个维度只取一端 ⇒ **结构上不可能矛盾**。
 * 「不选」是有意义的选项（= 没有先验设定，全靠 SELF 长），不是漏填。
 *
 * ⚠️ 每一轴的值只能取枚举里那一个，**不许自由文本** —— 自由文本就退回矛盾了。
 */
export type Personality = {
  /** 表达量：话少 / 话多 */
  expressiveness?: "terse" | "verbose";
  /** 思维：严谨 / 发散 */
  thinking?: "rigorous" | "divergent";
  /** 姿态：主动 / 随和 */
  posture?: "proactive" | "easygoing";
  /** 情绪：冷静 / 热忱 */
  temperament?: "calm" | "warm";
  /**
   * ⭐ **评价标签** —— 个性底色的**补充**（2026-10-25 煊：「评价其实是个性底色的补充」）。
   *
   * 渲染 system prompt 时**合在一起**：
   * ```
   * 个性底色 tags + 评价 tags = all tags
   * ⇒ "你是 legion 里的一个 agent（id=adai）。你话少、严谨、记性好、爱较真。"
   * ```
   * ⇒ 它跟上面 4 轴是**同一类东西**，只是填法不同（挑 vs 自由输入）。
   *
   * 限制：每个 **≤ 5 码点**（`[...s].length`，不是 `.length`），最多 **5 个**。
   * ⚠️ 老 profile 没这个字段 ⇒ 空数组，不用迁移。
   */
  tags?: string[];
};

/**
 * 一个 **agent**（= 住户）—— 左侧列表的一项。
 *
 * ## ⚠️ 这里叫 `Agent`，**不叫 `Session`**（2026-10-14 定稿）
 *
 * 曾经叫 `Session`，那是**误解**：以为一个 agent 有多段"会话"。
 * 实际 **agent 层没有"会话"概念** —— 一个 profile = 一个 agent = **永远同一个会话**
 * （IDES 源码：*「一个进程 ≈ 一个长对话」*）。
 *
 * 类比（煊）：**你跟妈妈微信聊天，不存在 session** ——
 * 你一直是跟同一个他在同一个聊天框里聊；历史记录只是**聊天记录**，
 * 你可以往回翻，但不代表"那个他"切了另一个 session。
 *
 * ⇒ **聊天记录是"数据层面"的事**（一个日志），不是"领域模型"里的一层。
 *   将来 legion 可能负责记录它；要不要给 agent 一个 `session` 工具去捞自己的记录，**以后再说**。
 */
export interface Agent {
  id: string;
  /** 显示名 */
  name: string;
  /**
   * 头像文字（1-2 字）—— **首字母兜底**。
   *
   * ⚠️ 它不是「头像」，是**没有头像时的退路**。
   * 真头像在 `avatarSpec` 里；两个字段同时存在不是重复，
   * 因为「有 bot 头像」和「只有首字母」是两种诚实的状态。
   */
  avatar: string;
  /**
   * ⭐ bot 头像的 spec。`undefined` = **没设过**（老 profile）⇒ 用 `avatar` 兜底。
   *
   * ⚠️ 不要从 `avatar` 反推一个默认 spec —— 那等于平台替你决定「你长什么样」。
   */
  avatarSpec?: AvatarSpec;
  /** 最后一条消息预览（**属于这个 agent 的那一段对话**，不是"某个会话"的） */
  preview: string;
  /**
   * 是否在线 —— **三态**（`true` / `false` / **`undefined` = 不知道**）。
   *
   * ⚠️ `undefined` 不是偷懒，是**诚实**：现在没有在线状态的数据源。
   * 界面遇到 `undefined` 应当**不显示**任何状态，而不是显示"离线" ——
   * 编一个"离线"跟编一个"在线"一样是假的，而且更容易误导
   * （用户会以为 agent 真的掉线了，去排查一个不存在的问题）。
   */
  online?: boolean;
  /**
   * ⭐ 这个会话里**打开着**的工作台 tab（复数）。
   *
   * **打开即注册 / 关掉即卸载**（2026-10-16 范式修订）——
   * 它是「会话持有的工作台实例」最直接的状态。
   * 心智模型：**这跟 `mcp manager` 的 `enable` 开关是同一样东西**
   * （打开 = 注册给你，关掉 = disable）。
   *
   * ⚠️ 曾经是 `workbenchId: string | null`（1:1 绑一个主理人）—— 那个模型已废。
   */
  openTabs: string[];
  /**
   * ⭐ 它用哪个真模型 / 哪个 provider / 什么思考强度（#619）——
   * 全部 `undefined` = **没单独配** ⇒ 用平台默认。
   *
   * ⚠️ 三个都是**用户偏好**（`legion.toml` 里的事），不是凭据 ——
   * 凭据在 `secrets/` 那侧，前端拿不到也不该拿。
   *
   * ⚠️ 为什么放在 `Agent` 而不是让选择器自己拉：这是**profile 的事实**，
   * 跟 `id` / `nickname` 同源（`listAgents` 一次带回来）。让选择器另开一条
   * 读命令就是同一件事的两个源，迟早漂。
   */
  model?: string;
  provider?: string;
  effort?: ModelEffortValue;
  /**
   * ⭐ **备注标签**（2026-12-14）—— 用户给伙伴贴的一句话，纯展示、不进上下文。
   * 从 `DiscoveredAgent.note` 透传（跟 `model` / `provider` 同源，`listAgents` 一次带回）。
   * `undefined` = 没填 ⇒ 左栏不显示。
   */
  note?: string;
}

/**
 * ⭐ **一个 agent 的成长状态**（记忆条数 → 等级）—— #443 开、#528 搬到 core。
 *
 * ## ⚠️ Shape 来自 Rust，**不要在前端再算一遍**
 *
 * 镜像 `legion_core::domain::level::GrowthInfo`（serde `rename_all = "camelCase"`）。
 *
 * 以前前端自己用 `lib/agent/level.ts` 算（`10n²` 曲线）。那条曲线现在只住在
 * Rust 里 —— 因为后端要往感知块里注入「你自己几级」，而它说不了 TS。
 * 两边各算一遍的结局是漂移（「名字后面 Lv.3、详情页 Lv.4」），
 * 那种不一致比没有等级更糟（用户不知道信哪个）。
 *
 * ⇒ 前端只**显示**，不计算。
 */
export type GrowthInfo = {
  /** 攒了多少条记忆 —— ⚠️ 必须显示（裸给 Lv 会被读成评价，带条数才是事实） */
  count: number;
  /** 当前等级（0 = 还没到 Lv.1） */
  level: number;
  /** 当前等级的门槛（已达标的那条线） */
  currentFloor: number;
  /** 下一级的门槛 */
  nextFloor: number;
  /** 0~1 的进度 */
  progress: number;
  /** 还差多少条升级 */
  remaining: number;
};

/**
 * ⭐ **谁是总管 —— 三态，不是一个 `string | null`**（#1111，镜像 `ChiefView`）。
 *
 * | kind | 意思 | 界面 |
 * |---|---|---|
 * | `chief` | 有总管，且这个人**确实在** | 皇冠实心 + 启动默认进他的会话 |
 * | `vacant` | 还没有总管（刚装 / 从没设过） | 无标记，退回 `agents[0]` |
 * | `stale` | 配了个人，但**那人已经没了** | 提示用户「总管位指向一个已经不在的伙伴」 |
 *
 * ## ⚠️ 为什么 `null` 不够
 *
 * `null` 会把 `vacant` 和 `stale` 压成一件事。而它们的处置完全相反：
 * 前者是**正常状态**（静默回退），后者是**坏了**（得让用户知道，否则
 * `org.toml` 里那个死 id 永远没人清）。
 *
 * ⚠️ 前端读它一律走 `lib/agent/chief.svelte.ts` 的 `chiefIdOf` / `staleIdOf`，
 * **别在这里就地 `kind === "chief"`** —— 那是第二份判定，将来加第四态就漏了。
 */
export type ChiefView =
  | { kind: "chief"; id: string }
  | { kind: "vacant" }
  | { kind: "stale"; id: string };

/** 一次 `orgGet` 的完整回执（镜像 Rust 侧 `OrgView`）。
 *
 * ⚠️ 2026-12-24：`sections`（部门 → 成员）**退役**了（#1746）——
 * 部门现在是 DB 实体，白板走 `board_*` 命令（P3 接契约）。
 */
export type OrgView = {
  /** 谁是总管（三态） */
  chief: ChiefView;
  /**
   * `org.toml` 在磁盘哪儿。
   *
   * ⚠️ 文件可能**还不存在**（从没设过总管），这时仍然给出路径。
   * 技术细节，不直接显示给用户。
   */
  path: string;
};

// ---------- ⭐ 自更新（#700 S4b）----------

/**
 * 更新链路上可能坏的**哪一种** —— 给代码 `switch` 的，不是文案。
 *
 * 理由跟 `AuthFailureReason` 一模一样：不同的原因，用户该做的事完全不同。
 *
 * | 原因 | 用户该做什么 | 要不要给「重试」|
 * |---|---|---|
 * | `not_configured` | **什么都不用做**（是我们的锅，配置没跟上） | ❌ |
 * | `network` | 等会儿重试 | ✅ |
 * | `bad_signature` | ⚠️ **别点重试** —— 要么发错包，要么有人在中间改了 `latest.json` | ❌（要报给我们） |
 * | `unsupported_platform` | 手动去下载页装（当前平台还没进 `latest.json`） | ❌ |
 * | `install_failed` | 看详情 / 手动下载安装 | 视情况 |
 * | `unknown` | 重试，不行就报 | ✅ |
 */
export type UpdateFailure =
  | "not_configured"
  | "network"
  | "bad_signature"
  | "unsupported_platform"
  | "install_failed"
  | "unknown";

/**
 * 更新状态机的**一步**。
 *
 * 对应 Rust 的 `update_cmds::UpdateStatus`（`serde(tag = "kind")`）——
 * **不是**「版本号 + 一堆可选字段」，因为那样描述不了「失败」：
 * 一个 `version?: string` 的接口在失败时长得跟「没有更新」一样。
 *
 * ## ⚠️ `up_to_date` 和 `failed` 必须分开
 *
 * 最常见的错法：网络一挂就当成「已是最新」。用户会以为自己是最新版，
 * 可能几年都是，**而且永远不会有人发现**。
 *
 * ## ⚠️ `cancelled` 也不是 `failed`
 *
 * Linux 装包要弹 polkit 密码框。**用户点取消是他的选择，不是故障。**
 */
export type UpdateStatus =
  | { kind: "up_to_date"; current: string }
  | {
      kind: "available";
      current: string;
      version: string;
      /** 发布时间（**Unix 秒**）—— 由前端按本地时区格式化 */
      date: number | null;
      /** 更新说明（`latest.json` 的 `notes`）。`null` = 这版没写，**不是加载中** */
      notes: string | null;
    }
  | { kind: "downloaded"; version: string; size: number }
  | { kind: "installed"; version: string }
  | { kind: "cancelled" }
  | { kind: "failed"; reason: UpdateFailure; message: string };

/** 下载进度的载荷（Rust 侧 `update_cmds::Progress`）。 */
export interface UpdateProgress {
  downloaded: number;
  /** `null` = 服务器没给 `Content-Length`（那就只能显示已下载多少） */
  total: number | null;
}

/**
 * 下载进度事件名。
 *
 * ⚠️ **必须跟 `update_cmds::PROGRESS_EVENT` 逐字一致** —— 它不是契约推导出来的，
 * 是一边写死的字符串。改了那边不改这边 = 进度条永远不动（而且**不报错**）。
 */
export const UPDATE_PROGRESS_EVENT = "update:download-progress";

/**
 * ⭐ **webhook 配置**（#1534）—— `~/.legion/webhook.json` 的形状（camelCase）。
 *
 * ⚠️ `bind` 只收 IP 字面量，**不收 `0.0.0.0`**（那是所有网卡）——
 * 后端 `validate` 会拒。要露 LAN 就写明那张网卡的 IP（如 `192.168.0.8`）。
 */
export type WebhookConfigView = {
  enabled: boolean;
  bind: string;
  port: number;
  /** 32 hex = 128 bit。要换走 `webhookRotateToken`，前端不自己造 */
  token: string;
  /** 静音名单：命中的收件人跳过（`zg` 或 `zg@legion.local` 都行） */
  muted: string[];
};

/**
 * ⭐ **webhook 端点的读数**（#1534）—— 配置 + 现在在不在听。
 */
export type WebhookStatus = WebhookConfigView & {
  /** listener 现在在不在跑 */
  running: boolean;
  /** 实际监听地址（`running=false` ⇒ `null`） */
  address: string | null;
  /** 给 Gitea 填的「目标 URL」（`running=false` ⇒ `null`） */
  url: string | null;
  /** 上一次存配置时 listener 没起来的原因（**不吞**） */
  lastError: string | null;
  /** 现在只绑 loopback（= 只有本机能调） */
  loopbackOnly: boolean;
  /** 静音名单里写错、没生效的那几格 */
  unparsedMuted: string[];
};

export interface Commands {
  /** 骨架探针：验证 IPC 链路 */
  greet: {
    args: { name: string };
    result: string;
  };  /**
   * 应用版本号 —— **App manager 的基础能力**（管家工作台工具面第一项）。
   *
   * 现在住在哪：管理"legion 应用本身"的那个 manager（`lib/managers/app.ts`）。
   */
  getVersion: {
    args: Record<string, never>;
    result: string;
  };
  /**
   * ⭐ **构建模式原语**（issue #486 §5.2）—— 前端**不许自己判断** dev / release。
   *
   * ## ⚠️ 为什么前端不许自己判断
   *
   * 前端有两个**独立**开关，可以任意混搭：
   *
   * | 开关 | 谁给的 | 什么时候为真 |
   * |---|---|---|
   * | `import.meta.env.DEV` | vite | `npm run dev` |
   * | `#[cfg(dev)]` | tauri-build | `tauri dev` / `tauri build --debug` |
   *
   * `npm run dev` + `tauri build --release` 不会报错，只会让 release 包里多出
   * 一个「本地模式」入口 —— 点了要么报错，要么更糟：**界面上有个入口，
   * 背后的能力根本不存在**。
   *
   * ⇒ 只能问这里。Rust 侧跟 `build_credential_source` 用**同一个** `cfg!(dev)`，
   * 所以两边不可能持反。
   *
   * ## 当前用途
   *
   * `main.ts` 判「登录门要不要给逃生阀」——
   * **release 构建里 `?skip-login=1` 无效**（结构上不允许跳过登录）。
   */
  buildInfo: {
    args: Record<string, never>;
    result: {
      /** `"dev"` / `"release"` */
      profile: string;
      /**
       * 同一个事实的布尔形式。
       *
       * ⚠️ 跟 `profile` 是**同一个事实的两种写法**（必一致），不是两个独立开关。
       */
      isDev: boolean;
      version: string;
      /**
       * 构建号 `<commit sha> · <build time>`，转发 `legion_core::sensing::BUILD_ID`。
       *
       * ⚠️ 键名是 camelCase —— Rust 侧 `struct BuildInfo` 带 `rename_all = "camelCase"`
       * （#1608：少了那行就发 `build_id` / `is_dev`，前端读出来全是 undefined）。
       */
      buildId: string;
    };
  };
  /**
   * ⭐ **平台信息原语**（issue #2）—— 「壳开原语」的模板。
   *
   * 壳只回答「平台是什么」，**报不报、报哪个字段由前端决定**
   * （`AGENTS.md` §3「壳归壳」）。
   *
   * ## 为什么需要它
   *
   * JS 埋点 SDK（`@aptabase/web`）在浏览器 / Tauri 里 `isInBrowser === true`
   * ⇒ **不发 User-Agent** ⇒ SDK 的 `systemProps` 里**没有 `osName` / `osVersion`**
   * （`docs/telemetry.md` §4.1 有对照表）。
   *
   * ⚠️ **别改用 `navigator.userAgent` 解析代替**：Windows 11 报 `NT 10.0`
   * （和 Win10 分不开）、macOS 的版本号被 UA reduction 冻结。**不可靠**。
   *
   * ## 字段
   *
   * ⚠️ 是**编译期常量**（`std::env::consts`），不是运行时探测 ——
   * 交叉编译时反映**目标平台**（「这个二进制在哪跑」），正是我们要的语义。
   */
  osInfo: {
    args: Record<string, never>;
    result: OsInfo;
  };
  /**
   * ⭐ **第三方开源许可清单**（#1587）—— 设置 → 开源许可 的内容。
   *
   * 读的是**随安装包分发**的那份 `licenses/THIRD-PARTY-NOTICES.md`
   * （`tauri.conf.json` 的 `bundle.resources`）；真相源在仓内
   * `docs/licenses/THIRD-PARTY-NOTICES.md`（#1586，cargo-about 生成，1 MB / 22,613 行）。
   *
   * ⚠️ **不 `?raw` 内联进 bundle** —— `about.md` 只有 1.2 KB 没事，这份 1 MB，
   * 而且本来就该随包里走（它得是**安装包里看得见的一个文件**）。
   *
   * ⚠️ 找不到文件时 Rust 返回 `Err(String)`（列出去过哪儿）⇒ Promise reject，
   * 前端要**显式报错**（这页是合规相关的，不能静默空白）。
   *
   * ⚠️ 返回的是 `{ path, text }` 两样东西：**整份 md 只渲染截取的前一段**
   * （`$lib/licenses/excerpt`，1 MB 太大），剩下的用 `path` 调 `openWithDefault`
   * 交给系统默认程序打开（「查看更多」）。
   */
  readThirdPartyNotices: {
    args: Record<string, never>;
    result: {
      /** 真正读到的那份文件的**绝对路径**（随包 resource 或 dev 仓内那份）—— 「查看更多」拿它去开 */
      path: string;
      /** 整份 md 原文（1 MB）：前端只截取前面一段渲染，不整份丢进 MarkdownBody */
      text: string;
    };
  };
  /**
   * ⭐ **dgc 遥测三端点的壳侧出口**（issue #1557 —— #1292 ③ / #1228 / #1234 共用）。
   *
   * `endpoint` 只能是 `events` / `errors` / `feedback` 之一（Rust 侧白名单，不是任意路径）。
   * `body` 是**已经按 #1557 契约拼好的 JSON**（比如 `events` 是数组，`feedback` 是单对象）——
   * 壳不碰业务字段，只负责带上 `App-Key` 发出去（`telemetry_cmds.rs`）。
   *
   * ⚠️ **为什么不在前端 `fetch`**：dgc 的 CORS 白名单没有 `http://tauri.localhost`
   * （Windows 生产的 webview origin）⇒ WebView2 会拦掉。实测记录在 `telemetry_cmds.rs` 文件头。
   *
   * ## 错误语义
   *
   * - **2xx / 4xx / 5xx 都是正常返回**（看 `status` 自己分流：4xx 别重投、5xx 才重投）
   * - **只有发不出去（DNS / 连接 / 超时）才是 reject**
   * - 超时 10 秒
   */
  telemetryPost: {
    args: { endpoint: "events" | "errors" | "feedback"; body: unknown };
    result: { status: number; body: string };
  };
  /**
   * 把前端的 `install_id` 同步给壳（#1557 → #1228）。
   *
   * 为什么要它：Rust 的 panic 上报（`logging_bridge.rs` 的 panic hook）读不到
   * localStorage，而 `props.install_id` 是「哪台机器在崩」的唯锚点。
   * 前端是它的单一事实源（`localStorage.legion.install_id`），壳只拿一份拷贝。
   *
   * 幂等、无返回；在 `setupTelemetry` 里调一次。
   */
  telemetrySetInstallId: { args: { installId: string }; result: void };
  /**
   * ⭐ **读快捷键配置** —— `~/.legion/hotkeys.json`。
   *
   * 返回 `null` = 用户从没改过（或文件不存在）⇒ 前端用默认值。
   * 返回对象 = **稀疏差异**（只存跟默认不同的），不是全量快照。
   *
   * ## 为什么住 Rust 而不是 localStorage
   *
   * 1. ⚠️ **`LEGION_HOME` 隔离会失灵** —— 破测试靠 `LEGION_HOME=/tmp/legion-dev`
   *    换数据根，但 localStorage 在 **WebView 自己的用户目录**，不跟着走
   *    ⇒ 测试配置会串进真实环境。
   * 2. 用户改了十几个键，清缓存全没了 = 真损失（判据：这数据丢了用户会不会心疼）。
   * 3. Rust 侧将来要校验冲突 / 导入导出，读不到 localStorage。
   *
   * ⚠️ **读失败要返回 `null` 而不是报错** —— 快捷键全废也比应用起不来好。
   */
  readHotkeys: {
    args: Record<string, never>;
    result: HotkeyBindings | null;
  };
  /**
   * ⭐ **写快捷键配置**。
   *
   * ⚠️ 传的是**稀疏差异**（只写跟默认不同的），全量快照会让「将来调整默认值」
   *    对老用户失效。
   *
   * ⚠️ 写失败返回 `false` 而不是抛错 —— 设置界面不该因为存不了就崩；
   *    内存里已经生效了（用户这次操作是成功的）。
   */
  writeHotkeys: {
    args: { bindings: HotkeyBindings };
    result: boolean;
  };
  /**
   * ⭐ **读偏好设置** —— `~/.legion/preferences.json`。
   *
   * `null` = 文件不存在 / 坏了 ⇒ 前端全用默认值。
   *
   * ## 为什么跟 hotkeys 分开（不是洁癖）
   *
   * | | hotkeys | preferences |
   * |---|---|---|
   * | 装什么 | 命令 id → 组合键 | 行为偏好（submitMode）|
   * | 谁消费 | 全局派发器（参与匹配）| `MarkdownInput` 内部 |
   *
   * ⚠️ `submitMode` 的四档里 `double-enter` **根本不是键位**，塞进 hotkeys 表
   * 它就成了「没有键的键位」，自相矛盾。
   */
  readPreferences: {
    args: Record<string, never>;
    result: PreferencesFile | null;
  };
  /**
   * ⭐ **写偏好设置**。
   *
   * ⚠️ 传的是**整份**（不是稀疏差异）—— 因为它带 `unknown` 字段回写：
   * 本版本不认识的偏好原样带出去，避免「新旧版本来回切一次就丢设置」。
   */
  writePreferences: {
    args: { prefs: PreferencesFile };
    result: boolean;
  };
  /**
   * ⭐ **列出所有 agent** —— 扫 `~/.legion/profiles/` **发现**（不是编的）。
   *
   * 真实现：`crates/legion-core`（Rust，能单跑）。快通道里由 mock 返回夹具。
   */
  listAgents: {
    args: Record<string, never>;
    result: { agents: DiscoveredAgent[]; root: string };
  };
  /**
   * ⭐ **读组织关系 + 谁是总管**（#1111，Rust 侧 `org_cmds::org_get`）。
   *
   * ## 读的是两份事实，不是一份
   *
   * `org.toml`（谁是）+ `profiles/`（这人在不在）—— 单独读第一份会拿到一个
   * 可能指向死人的 id，所以「有效总督」只能由后端算。前端拿到的已经是三态
   * （见 {@link ChiefView}）。
   *
   * ## ⚠️ 失败**不能挡启动**
   *
   * 它只是「启动时选谁」的一个偏好来源。拿不到 ⇒ 退回 `agents[0]`，
   * 并记日志。别让它把整个启动链卡死（那是 `listAgents` 的位置）。
   */
  orgGet: {
    args: Record<string, never>;
    result: OrgView;
  };
  /**
   * ⭐ **设 / 清总管**（#1111，Rust 侧 `org_cmds::org_set_chief`）。
   *
   * · `agentId: "er"` ⇒ 把 er 设为总管（**覆盖**，总管全局唯一）
   * · `agentId: null` ⇒ 清空总管（回到 `vacant`）
   *
   * 返回**完整 `OrgView`**（不是 `void`）—— 设完一次刷新到位，
   * 不用「设完再 get 一次」（那是两次 IPC、两个可能不同步的快照）。
   *
   * ## ⚠️⚠️ 参数名必须是 `agentId`，不能写成 `agent_id`
   *
   * Tauri 按 **camelCase** 取参数（`rename_all = "camelCase"`）。
   * 写成 `agent_id` ⇒ Rust 侧找不到 key ⇒ `Option` **静默变成 `None`**
   * ⇒ 不报错、返回成功、**总管被清空**。
   *
   * 这不是假设 —— `moveTodoList` 的 `groupId` 踩过一次，代价是写错数据而全绿
   * （`naming.ts` 里有完整实测记录）。
   *
   * ## ⚠️ 校验在后端
   *
   * 「这个人必须存在」由 core 判。前端传一个不存在的 id 会拿到 reject，
   * **不要**因此在前端再写一遍白名单（那就是第二份规则）。
   */
  orgSetChief: {
    args: { agentId: string | null };
    result: OrgView;
  };
  /**
   * ⭐ **创建一个 agent**（= 在 `~/.legion/profiles/` 下建一个新房间）。
   *
   * ## ⚠️ 这是「分配」，不是「运维」（design.md D8，2026-10-16 定）
   *
   * 创建 / 改门牌 / 装工作台 **压根不是工具，是平台 UI 动作** ⇒
   * **agent 结构上够不到**（没有对应的 platform tool）。
   * 这里只是一条 IPC，**不要顺手把它也做成 tool**。
   *
   * ## ⚠️ 创建后不可改
   *
   * `id` 和 `personality` 会写进 `legion.toml`，并且 `id` 进 prompt
   * ⇒ 想改只能**删掉重建，连同记忆一起消失**。
   * UI 必须二次确认，且**不能承诺"以后可以改"**。
   *
   * ⚠️ 但 `nickname` **可以改**（纯显示层，不刻入上下文）。
   *
   * ## 校验（前端必须先挡，后端再挡一次）
   *
   * - `id`：`^[a-z0-9_]{2,24}$`，且**不含 Windows 保留名**（`con` / `prn` / `aux` /
   *   `nul` / `com1-9` / `lpt1-9`），不以点或空格结尾 —— 它是**目录名**
   * - `tags`（评价）：每个 **≤ 5 个码点**（`[...s].length`，不是 `.length`），最多 **5 个**
   *
   * 契约层不写校验逻辑（那是实现的事），但**校验规则写在这儿**，
   * 免得前端和后端各写一套、慢慢漂移。
   */
  createAgent: {
    args: {
      id: string;
      /**
       * ⚠️ **必填**（2026-10-25 煊定）—— 不是 `nickname?:`。
       * 工牌和左栏头像都取它；没有它左栏一排 id 看不出谁是谁。
       * 让类型挡住这条，不指望调用方记得校验。
       */
      nickname: string;
      personality?: Personality;
    };
    result: { agent: DiscoveredAgent };
  };
  /**
   * ⭐ **改昵称** —— 纯显示层，可改。
   *
   * ## 哪些字段可改（2026-11-20 拆成两类）
   *
   * | 字段 | 可改 | 为什么 |
   * |---|---|---|
   * | `nickname` | ✅ | **纯显示层**，不进 system prompt |
   * | `tags`（评价） | ✅ | **用户对它的看法**（#772，走 `updateAgentTags`） |
   * | `id` | ❌ | 它是身份（记忆里那句自我介绍还是旧 id） |
   * | 四轴 | ❌ | 从固定枚举里挑，是**骨架**；改它没有天然边界（#772 煊拍板锁死） |
   *
   * ⚠️ 这条是查过代码的：`system_prompt_for()` 用的是 `spec.id()`，
   * **从头到尾没读 nickname**（`crates/legion-ides/src/host.rs`）。
   *
   * ## ⚠️ 后端必须保住 `personality`
   *
   * `legion.toml` 里同时装着 nickname 和 personality，改昵称要重写整个文件。
   * **读-改-写中间偷懒 = 人格被静默清空**（用户只想改名，结果它变了个人）。
   * 实现在 core 里（`update_nickname`），并有专门的测试守着这条。
   *
   * 返回改完之后的 profile（代表磁盘真相）。前端一般不取返回值，
   * 而是改完调 `loadAgents()` 统一刷新。
   */
  updateAgentNickname: {
    args: { id: string; nickname: string };
    result: DiscoveredAgent;
  };
  /**
   * ⭐ **换头像**（或清除：传 `null`）。
   *
   * ## 语义
   *
   * · `avatar: null` ⇒ **清掉头像**，UI 退回首字母（不是「设成默认头像」）
   * · 返回**改完重新读出来的** profile
   *
   * ## ⚠️ 跟 `updateAgentNickname` 完全同一个坑
   *
   * 后端写 `legion.toml` 是整文件覆盖，所以两条命令都走
   * `write_meta_patched`（读 → 只改一个字段 → 原子写回）。
   * 谁要是绕过它手写一遍，就会**静默清空别人的昵称和人格**。
   */
  updateAgentAvatar: {
    args: { id: string; avatar: AvatarSpec | null };
    result: DiscoveredAgent;
  };
  /**
   * ⭐ **改音色偏好**（#1510）—— 工牌上男♂/女♀ Toggle 用它落盘。
   *
   * ## 形状（同 `updateAgentAvatar`）
   * 后端走 `write_meta_patched`（读 → 只改 voice → 原子写回），不会弄丢
   * 昵称 / 人格 / 头像。
   *
   * ⚠️ 没有 `null` 这一格：工牌 Toggle 只有男女两态，**没有「清除」按钮**，
   * 所以前端只会传 `"female"` / `"male"`（Rust 侧 `None` 是给脚本留的）。
   */
  updateAgentVoice: {
    args: { id: string; voice: VoiceValue };
    result: DiscoveredAgent;
  };
  /**
   * ⭐ **改评价标签**（issue #772）—— 用户对它的看法，**可改**。
   *
   * ## 为什么这个能改，四轴不能
   *
   * 同样是 `personality` 的字段，但两者不是一类东西：
   *
   * | | 四轴 | `tags` |
   * |---|---|---|
   * | 怎么填 | 从**固定枚举**里挑 | 用户**自由写** |
   * | 语义 | 「它是谁」 | 「用户怎么描述它」 |
   *
   * 用户的看法当然可以改。（2026-11-20 煊拍板：**只放开 tags，四轴继续锁死**。）
   *
   * ## 语义
   *
   * · 空数组 = **清空评价**，合法（不是报错）
   * · 多于 5 个 / 单个超 5 码点 / 只有空格 ==> 后端报错（`ProfileError` 转成字符串）
   * · 返回**改完重新读出来的** profile
   *
   * ## ⚠️ 后端必须保住四轴
   *
   * `tags` 跟四轴是**同一个 `Personality` 结构体**，而 `legion.toml` 是整文件覆盖写的。
   * 后端走 `write_meta_patched`（读 → 只换 tags → 原子写回），
   * 并有专门测试守着「改 tags 不能弄丢四轴 / 昵称 / 头像」。
   */
  updateAgentTags: {
    args: { id: string; tags: string[] };
    result: DiscoveredAgent;
  };
  /**
   * ⭐ **改备注标签**（2026-12-14）—— 用户给伙伴贴的一句话，纯展示、**不进上下文**。
   *
   * ## 语义（后端 core 校验，前端不重复实现）
   *
   * · `note: null` ⇒ **清除备注**（不是设成空字符串）
   * · 超过 200 个码点 ⇒ reject（后端 `NoteTooLong`）
   * · 前后空格会被 trim；全空格归一化成清除
   * · 返回**改完重新读出来的** profile
   *
   * ⚠️ 后端走 `write_meta_patched`（读 → 只换 note → 原子写回），
   * 不会弄丢 nickname / personality / avatar / voice / model。
   * 前端改完照例调 `wb.loadAgents()` 统一刷新（左栏 + 设置页两处都更新）。
   */
  updateAgentNote: {
    args: { id: string; note: string | null };
    result: DiscoveredAgent;
  };
  /**
   * 让一个 agent 离开 —— ⭐ **移进回收站，不是删除**。
   *
   * profile 目录里是 `memory.redb`（它的记忆 = 它的人格），删了不可重建。
   * 后端做的是 `<profiles>/<id>/` → `<legion>/trash/profiles/<id>-<时间戳>/`。
   *
   * 返回回收站里的落点路径（**不要显示给用户** —— 技术细节不上 UI，
   * 只要告诉他「会进回收站，之后还能找回来」）。
   *
   * ⚠️ 这是平台 UI 动作，不是工具 —— 不注册进 PlatformToolset。
   */
  deleteAgent: {
    args: { id: string };
    result: { trashPath: string };
  };
  /**
   * ⭐ **列出被移除的 agent**（软禁用 #1523）—— `listAgents` 的补集。
   * 在编的走 `listAgents`，已移除的走这里，两边互不重叠。
   */
  listDisabledAgents: {
    args: Record<string, never>;
    result: { agents: DiscoveredAgent[]; root: string };
  };
  /**
   * ⭐ **恢复一个被移除的 agent**（软禁用 #1523）—— 清掉标记、请回来。
   * 目录和记忆一直在盘上，恢复 = 改一个标记，不是重建。
   */
  restoreAgent: {
    args: { id: string };
    result: Record<string, never>;
  };
  /**
   * ⭐ 发一条用户消息 —— **立刻返回**，不等 agent 跑完。
   *
   * 回复经 `agent:stream` 事件流回来（`start` → 若干 `delta`/`toolCall`/… → `done`）。
   *
   * # ⚠️ 为什么 result 里**没有** `messageId`
   *
   * 因为 `submit` 只是「投进队列」，runtime 什么时候真的跑那一轮是它的事
   * （它有土狼时间合并连续输入）。`messageId` 由 runtime 分配，只在
   * `agent:stream` 的第一条 `start` 事件里出现。
   *
   * ⇒ **前端要在点击那一刻先生成气泡**（用户不该看到「按了没反应」），
   *    收到 `start` 之后再把气泡和 `messageId` 绑上。
   *
   * ## 为什么参数里要 `agentId`
   *
   * 「一个 agent = 一段对话」（见上方注释），而命令必须能路由到具体 agent。
   * ⚠️ 这跟 `agentGetMessages` 的 `agentId` 是**同一个 id**，不是两套。
   */
  agentSubmitMessage: {
    args: {
      agentId: string;
      text: string;
      /**
       * ⭐ **这条消息是谁说的**（#292 / #276，2026-11-10）。
       *
       * 缺省 = `"user"`（用户打字发送）—— **向后兼容，老调用点不用改**。
       *
       * | 值 | 含义 | 界面上 |
       * |---|---|---|
       * | `"user"`（缺省） | 用户在输入框打的字 | 用户气泡 |
       * | `"system"` | 界面/引擎替人插的（「继续」按钮、外部事件） | **不画成用户气泡** |
       *
       * ## ⚠️ 为什么「继续」必须是 `system`
       *
       * 它是**人点的按钮，但用户没打过这个字**。发成 `user` 的话：
       * 聊天记录里会多出一条用户没打过的用户气泡，而 agent 会把它当成
       * 人类新指令 —— 用户看到的和 agent 理解的对不上。
       *
       * 上游 `ides-core` 的 `ctx.rs` 里 `push_abort_notice` 注释原话：
       * 「前端靠 `origin` 决定不把它画成用户气泡（#18 报障就是这个）」。
       *
       * ## 只有这两档
       *
       * 跟上游 `ides_core::nc::Input` 保持一致。**不要加第三档** ——
       * 上游表达不了的东西，适配层只能猜着翻译。
       */
      origin?: "user" | "system";
    };
    result: { accepted: boolean };
  };

  /**
   * ⭐ **预创建** agent（启动时调，2026-10-29 煊定，issue #131）。
   *
   * `create` 里唯一的重活是 `open_memory`：实测 130-350ms，且**与数据量无关**
   * （41KB 的库和 708KB 的库耗时一样；全新空库首开也要 177ms）。
   * 这是 redb 的冷启动地板价，优化不了。
   *
   * ⚠️ 问题不在它慢，在**它慢在用户点发送那一刻** ——
   * legion 是「用到才建 agent」，而 open 就发生在 create 里。
   *
   * ⇒ 启动时后台预创建，把它挪出关键路径。
   * 顺带：`open()` 内含 `maintain_disk`，所以**预创建 = 每次启动自动压缩一次**
   * （不压的话长期不打开的 agent 记忆库会一直长）。
   *
   * ⚠️ **幂等**，重复调安全；**别 await**（要几百毫秒，等它就白搭了）。
   */
  agentPrewarm: {
    args: { agentId: string };
    result: void;
  };

  /* ══════════════════════════════════════════════════════════════
     ⭐⭐ 微信 iLink 绑定（2026-11-29）—— 「通信」tab 的后端
     ══════════════════════════════════════════════════════════════

     ## 为什么绑在选择伙伴的页而不是一个全局入口

     用户的心智是「这个伙伴会发微信」，所以入口在这里。

     ⚠️ 但真相**不在伙伴身上**：上游只认最后一把 token，一个微信只能绑
     一个伙伴。所以：

     | 磁盘 | `owner` | `conflicts` | 界面 |
     |---|---|---|---|
     | 没有 token | `null` | `[]` | 每个伙伴都能「连接」 |
     | 恰好一个 | `"xiaoyue"` | `[]` | **所有**伙伴都显示「已由小月绑定」 |
     | 多于一个 | `null` | `["a","b"]` | 报错（进站循环会拒起，微信一条不通）|

     ⚠️ 第三行的 UI **不能显示「已连接」** —— 那是「界面说绿、实际全断」。
  */

  /**
   * 现在谁绑着微信。
   *
   * ⚠️ **每次现扫盘**，不缓存 —— 判据是「文件在谁家」，不是界面上次显示什么。
   */
  weixinBindState: {
    args: Record<string, never>;
    result: {
      /** 绑在哪个伙伴上。`null` = 谁都没绑。 */
      owner: string | null;
      /** 多于一个 token 时的名单 —— **非空就是坏状态**。 */
      conflicts: string[];
      /** 接入点被改过（存在 `secrets/ilink_base_url`）。只显示，不读内容。 */
      customBaseUrl: boolean;
    };
  };

  /**
   * 开一次扫码登录。
   *
   * 返回之后所有进展走 `weixin:login` 事件（**不是**返回值 ——
   * 登录要等用户掏手机，可能两分钟，不能拿一个不返回的 Promise 杵着）。
   *
   * ⚠️ 已经绑给别人时**直接 reject**（不自动改绑）：那等于用户点一下
   * 就把别人的号挑走了，而界面上可能只写着那个人的名字。
   */
  weixinLoginStart: {
    args: { agentId: string };
    result: { loginId: string };
  };

  /**
   * 取消一次登录。
   *
   * ⚠️ 必须有：`poll` 一次最长阻塞 35 秒，不取消的话用户关掉对话框之后
   * 那个线程还在打上游，最长等到二维码过期。
   *
   * **幂等** —— 不存在的 `loginId` 也返回成功。
   */
  weixinLoginCancel: {
    args: { loginId: string };
    result: void;
  };

  /**
   * 断开这个伙伴的微信。
   *
   * ⚠️ 只删本地 token 文件，**上游那边没变** —— 意思是「这台机器不再用它」，
   * 不是「我的微信解绑了」。UI 必须说清楚这一层。
   *
   * ⚠️ 不删 `secrets/ilink_base_url`：那是网络环境，不是账号。
   */
  weixinUnbind: {
    args: { agentId: string };
    result: void;
  };

  /**
   * ⭐ **每个 agent 攒了多少条记忆**（issue #443）—— 「等级 / 经验条」的数据源。
   *
   * # 为什么不能另开一条「去打开 redb 数一下」的实现
   *
   * `memory.redb` **有文件锁**，agent 活着时已经被持有 ——
   * 从外面再 open 一次就是 `Database already open. Cannot acquire lock.`。
   * ⇒ 只能走 host 里已经持有的那个查询面
   * （`LegionMemoryView::rem_count()`，跟 `memory_status` 工具同一个方法）。
   *
   * # `count: null` 是「不知道」，不是 0
   *
   * | 值 | 含义 | 界面 |
   * |---|---|---|
   * | `number` | 数出来了（含 0 —— 新 agent 确实是 0 条） | 显示 `Lv.N` |
   * | **`null`** | **不知道**（还没 create / 数失败） | **只显示名字，不显示 Lv** |
   *
   * ⚠️ 编一个 Lv.0 等于告诉用户「它一条记忆都没有」，而那可能是假的。
   *
   * # 只有本进程 create 过的 agent 才有数
   *
   * ⇒ 调它之前先 `agentPrewarm`（否则大部分 agent 是 `null`）。
   */
  agentGrowth: {
    args: Record<string, never>;
    /** `growth: null` = 不知道。见上表。 */
    result: { id: string; growth: GrowthInfo | null }[];
  };

  /**
   * ⭐ **告诉平台：用户现在在看哪个 agent**（issue #145 §9.2）。
   *
   * # 为什么这个状态归 Rust 管
   *
   * 「用户注意力在哪」是**平台级唯一事实** —— 只有平台能把它分发给**所有** agent。
   * t2 需要知道「用户正在跟 t1 聊」（否则它收到邮件会对着空气输出一堆），
   * 而这件事 t2 自己算不出来。
   *
   * ⇒ 前端只在用户点选时**上报**，不持有权威。
   *
   * # ⚠️ `agentId = null` = 「不知道了」，不是「用户不在」
   *
   * 两者后果**相反**：
   * - `null` ⇒ agent 按默认行事（正常对话）—— 安全
   * - 「不在」⇒ 让正在跟用户聊天的 agent **不说话了** —— 灾难
   *
   * 判据：**值层面区分不了的，在类型层面先分开**（`SessionFocus::Unknown`）。
   *
   * # ⚠️ 别 await 出什么结果
   *
   * 它是「写状态」，不是「请求动作」。失败也不该阻塞用户切会话。
   */
  setActiveAgent: {
    args: { agentId: string | null };
    result: void;
  };

  /**
   * ⭐ #1668：工作台 `ui/update-model-context` 的快照（覆盖、不进对话）。
   *
   * 写进后端 per-agent store，下一轮请求模型时由感知层读进 system prompt。
   * `seq` 单调递增（host.ts 里 ++），后端据此判单调、防乱序覆盖。
   * 这是「写状态」，不是请求动作 —— 失败不该阻塞（跟 setActiveAgent 同一档）。
   */
  setWorkbenchContext: {
    args: { agentId: string; text: string; seq: number };
    result: void;
  };

  /**
   * ⭐ #1668 后续：工作台 `ui/update-model-context` 报来的二进制附件
   * （image / audio / resource blob）→ 落盘、返回**绝对路径**。
   *
   * `dataBase64` **不带** `data:image/png;base64,` 前缀（同 `saveBytesAs`）。
   * 落到 `~/.legion/attachments/<今天>/legion-wb-<毫秒>-<序号>.<后缀>`。
   * 后缀：魔数认得出（png/jpg/gif/webp/pdf）就用它；认不出查 `mimeType`
   * 白名单（audio/ogg→ogg、audio/wav→wav、audio/mpeg→mp3、text/plain→txt…，
   * 见 `legion_core::attachment_store::ext_from_mime`）。
   * 认不出就 reject，绝不编假后缀（agent 的 vision / asr 按扩展名认格式）。
   *
   * ## 为什么是「落盘 + 路径」而不是把 base64 塞进 prompt
   *
   * 2026-12-20 用户定：用路径就够了。快照里写 `![工作台图片](/abs/path)` /
   * `工作台音频：/abs/path`，agent 想看自己调 `legion_vision` —— 不把多模态
   * 无条件灌进上下文。
   *
   * ⚠️ 不弹保存对话框（那是 `saveBytesAs`）：这是 App 自己报上来的，
   * 没人坐在那里点对话框。
   */
  saveWorkbenchBlob: {
    args: { dataBase64: string; mimeType?: string };
    result: string;
  };

  // ───────────── 用户在场感知（issue #155）─────────────
  //
  // ## ⚠️ 这一组跟 `setActiveAgent` 是**两根正交的轴**
  //
  // | 轴 | 回答 | 命令 |
  // |---|---|---|
  // | 在谁的会话 | 用户在我这儿，还是在别的 agent 那边 | `setActiveAgent` |
  // | 在不在场 | 用户还在电脑前吗 | 这一组 |
  //
  // ⚠️ **窗口失焦只喂这一组**，不调 `setActiveAgent(null)`。
  // 理由：那会让 agent 同时收到「不知道在看谁」和「人走了」两句，
  // 前一句还带着 #248 那条「别提问」的祈使句 —— 同一件事两个入口。

  /**
   * 用户刚有真实交互（`mousemove` / `keydown` / `wheel` …）。
   *
   * # ⚠️ 调用方必须节流
   *
   * `mousemove` 一秒能来几百个 —— 不节流会把 IPC 打爆。
   * 节流在前端（`user-presence.svelte.ts`，最多 **5 秒一次**），不在这里。
   *
   * # ⚠️ 不传时间戳
   *
   * Rust 侧取 `Instant::now()`。让前端传时间会把两侧时钟混起来算。
   */
  reportUserActivity: {
    args: Record<string, never>;
    result: void;
  };

  /**
   * 窗口可见性变了（`visibilitychange`）。
   *
   * ⚠️ 三态：`true` / `false` / `null`（= 又说不上来了）。
   * **不要**在不知道的时候传 `false` —— 那会让刚启动的 app 一上来就「用户不在」。
   */
  setUserVisible: {
    args: { visible: boolean | null };
    result: void;
  };

  /**
   * 左下角菜单：用户手动选「离开 / 在场」。
   *
   * ⚠️ **不自动撤销**（煊 2026-11-26 拍板，按 Slack 语义）：
   * 之后用户有交互也不会把它清掉，直到他自己切回「在场」。
   */
  setUserManualAway: {
    args: { away: boolean };
    result: void;
  };

  /**
   * 设置 → 通用：改「多久没交互算离开」（秒）。
   *
   * # ⭐ 一个入口做两件事
   *
   * 写内存（感知立刻用）+ 写 `preferences.json`（重启还在）。
   * **不许**前端自己拼一份 preferences 再 `writePreferences` ——
   * 那样绕过了钳制，而且两次 IPC 之间有漂移窗口。
   *
   * @returns **钳制后**的实际值（10–1800 秒）。前端拿它回写显示，
   *          免得用户拖到 3 秒、界面显示 3 秒而感知按 10 秒算。
   */
  setUserIdleThreshold: {
    args: { secs: number };
    result: number;
  };

  /**
   * ⭐ **设置 MCP attach 的 TTL**（#1135）—— `null` = 永久不摘（默认）。
   *
   * # ⚠️ 为什么不复用 `writePreferences`
   *
   * 那条要求传**整份** `Preferences`：前端得先读、改一个字段、再整份写回。
   * 两次 IPC 之间就有漂移窗口（别的进程刚写过的东西会被旧快照覆盖）。
   * ⇒ 一个规则一个出口，跟 `setUserIdleThreshold` 同一条判据。
   *
   * # 生效时机
   *
   * 消费侧（`workbench_refresh`）**每 turn 现读盘** ⇒ 改完下一个 turn 就生效，
   * **不用重启**。
   *
   * @returns 落盘后的实际值（`null` = 永久）。前端拿它回写显示，不自己猜。
   */
  setMcpAttachTtlSecs: {
    args: { secs: number | null };
    result: number | null;
  };

  /**
   * ⭐ **消息附件缓存超时清理**的档位（天）—— #1678 C2。
   *
   * `days`：`null` = 没设过 ⇒ **30 天**（缺省）；`0` = **永不清理**；`N` = N 天。
   *
   * # ⚠️ `0` 不是「没设」
   *
   * 缺键 / null 走缺省 30 天，`0` 是「用户明确选了永不清理」—— 同一个值两个意思。
   *
   * # 生效时机
   *
   * 传呼泵在 sweep 节流点现读（`sweep_every_secs` 缺省 3600）⇒ 改完**最多一小时**生效，
   * 不用重启。**不是即时生效** —— 文案别承诺「立刻」。
   *
   * @returns 落盘后的实际值（`null` = 没设过 ⇒ 30 天）。前端拿它回写显示，不自己猜。
   */
  setMailAttachKeepDays: {
    args: { days: number | null };
    result: number | null;
  };

  /**
   * ⭐ **授信名单：见过的地址 + 各自的标记**（#1283）。
   *
   * 不是要用户手填的表 —— **投影**：给邮局写过信、或被写过信的人（按 `Address::key()`
   * 去重），`@legion.local` 不在里面（家里人恒可信）。
   *
   * 两态：`registered`（用户打了名字）/ `unknown`（没标过）。
   * ⚠️ **只标不拦**：不改收信 / 叫醒，也不放行出站（#1062 / #1275）。
   *
   * ⚠️ **查不了 ≠ 空列表**：Rust 那边失败会 reject（带原因）—— 界面要显示错误态，
   * 不得渲染成「还没人来过信」。
   */
  listMailContacts: {
    args: Record<string, never>;
    result: MailContactRow[];
  };

  /**
   * ⭐ 给名单里的一行打上名字（登记）（#1283）。
   *
   * `addr` 必须是 `listMailContacts` 回来的那一行的 `addr`（`key()` 形态）。
   * `label` 去空白后不能为空 —— 两条后端都拒。
   *
   * ⚠️ 只是标出来：不改收信 / 叫醒，也不放行出站。
   * 生效时机：**下一封就生效**（`trust::resolve` 每封现算，无缓存）—— 不用重启。
   */
  setMailContactLabel: {
    args: { addr: string; label: string; note?: string | null };
    result: void;
  };

  /**
   * ⭐ 去掉一个人的标（回到「未登记」）（#1283）。
   *
   * ⚠️ 只删那一行标，**不动历史信** —— 那些信照旧在，只是从此显示「未登记」。
   */
  deleteMailContact: {
    args: { addr: string };
    result: void;
  };

  /**
   * ⭐ **电脑操控活跃检测的阈值**（秒，#1688）。
   *
   * 五档：5 / 10 / 20 / 30 / 60。两个 deadline（`agentDeadline` / `userDeadline`）都用它。
   *
   * # 生效时机
   *
   * **当次生效**：这个命令除了落盘，还把新值写进内存里那份 TTL
   * （`legion_core::desktop_activity::set_ttl_secs`）—— 执行体（`desktop_tool` 的拒门）
   * 不读盘、只读内存。
   *
   * # 非法档位直接报错
   *
   * 不在五档里 ⇒ `Err`（不静默夹到最近档）。
   *
   * @returns 落盘后的实际值（秒）。前端拿它回写显示，不自己猜。
   */
  setDesktopActivityTtlSecs: {
    args: { secs: number };
    result: number;
  };

  /**
   * ⭐ **agent turn 结束系统通知开关**（2026-12-21）。
   *
   * `enabled`：`null` = 没设过（= 默认开）；`true` / `false` = 显式选择。
   * Rust 侧每 turn 读盘消费，改完下一个 turn 就生效，不用重启。
   *
   * @returns 落盘后的实际值。前端拿它回写显示，不自己猜。
   */
  setNotifyOnDone: {
    args: { enabled: boolean | null };
    result: boolean | null;
  };

  /**
   * ⭐ **工作签名**（2026-12-26）—— 用户自己写的一句话，注入感知的 `user_signature`。
   *
   * 空串 / 全空白 = **清掉**（Rust 落成 `null`，感知那边就不注入了）。
   *
   * ⚠️ 跟在场状态（`setUserManualAway`）**两根轴**：设签名不改 presence，切在场/离开也不清签名。
   * ⚠️ 一个入口一个规则（同 `setUserIdleThreshold`）：归一（去空白/压行/截断）在 Rust，
   *   前端不许自己拼整份 `Preferences` 再 `writePreferences`。
   *
   * @returns 落盘后的实际值：`null` = 没设（被清掉）；否则是归一后的文本。
   */
  setWorkSignature: {
    args: { signature: string };
    result: string | null;
  };

  /**
   * ⭐ **工作签名的备选列表**（2026-12-26）—— 用户在弹窗里自己加减的那一列，整份写盘。
   *
   * 空数组也存（`Some([])`）—— 「我把列表删光了」是一个真实选择，不能变成缺键
   * （那会悄悄变回内置默认）。
   *
   * @returns 落盘后的实际值（归一后：去空、去重、限条数）。
   */
  setWorkSignaturePresets: {
    args: { presets: string[] };
    result: string[];
  };

  /**
   * ⭐ **开机自启动**（#1719）—— 设置 → 通用 最顶上第一张卡的开关**回显**。
   *
   * ⚠️ 真值在**系统**，不在 `preferences.json`：
   *   · Windows：`HKCU\…\Run` 的 `legion` 值 **且** 任务管理器的启用标记没被关掉
   *   · macOS：`~/Library/LaunchAgents/legion.plist`（LaunchAgent）
   *   · Linux：`~/.config/autostart/legion.desktop`
   *
   * `true` = 系统里那条自启项现在真挂着；`false` = 没有（默认）。
   * 任务管理器里手动禁掉后这里会回 `false` —— 不读任何本地副本。
   *
   * ⚠️ dev（debug 构建 / 隔离验证实例）固定回 `false`，也不往系统里写（Rust 侧判据）。
   */
  autostartStatus: {
    args: Record<string, never>;
    result: boolean;
  };

  /**
   * ⭐ **开机自启动**（#1719）—— 点「开 / 关」：写系统自启项，**然后回读**。
   *
   * `enabled`：`true` = 开机自己起来；`false` = 不自启。
   *
   * @returns 写完**从系统读回来**的实际值（不是把传进去的值原样吐回）。
   *   失败（写不进系统 / dev 构建）抛错：`Err(String)` → 界面那一行要显示原因。
   */
  setAutostart: {
    args: { enabled: boolean };
    result: boolean;
  };

  /**
   * ⭐ 电脑操控活跃检测的读数（#1688）—— 顶部那条指示条**轮询**它。
   *
   * 两个 deadline 的剩余毫秒 + 阈值 + 谁在操控。>
   * 前端拿 `ttlSecs` 当分母算进度，本地按 rAF 递减（不靠轮询频率画动画）。
   *
   * ⚠️ 这是**读**，不改任何时间戳。
   */
  desktopActivityStatus: {
    args: Record<string, never>;
    result: {
      agentId: string | null;
      ttlSecs: number;
      agentRemainingMs: number;
      userRemainingMs: number;
    };
  };

  /** 用户点绿条上的「继续」⇒ 清 `userDeadline`（下一个 tick 就回蓝）。 */
  desktopActivityResume: {
    args: Record<string, never>;
    result: void;
  };

  /** 用户点「×」⇒ 两个 deadline 都清，条立刻消失（`agentAbort` 另行叫）。 */
  desktopActivityCancel: {
    args: Record<string, never>;
    result: void;
  };

  /**
   * 读回在场状态 —— **badge 和设置页自检行的唯一数据源**。
   *
   * # ⚠️⚠️ 前端不许自己算
   *
   * 前端有「最后交互时间」，看起来能自己推出 badge。**不行**：
   * 那样就有两份判据（Rust 一份喂 agent、前端一份画界面），
   * 迟早漂成「badge 说在场、agent 以为你走了」。
   */
  userPresenceState: {
    args: Record<string, never>;
    result: {
      /** `"present"` / `"away"` / `"unknown"` —— 字符串不是数字枚举（改顺序会全错）。 */
      presence: "present" | "away" | "unknown";
      /** 是手动设的，还是推断出来的。 */
      manual: boolean;
      /** 推断出来的空转秒数；手动离开时是 `null`。 */
      idleSecs: number | null;
      /** 当前阈值（设置页自检行显示）。 */
      thresholdSecs: number;
    };
  };

  /**
   * 这个 agent 现在有没有 turn 在跑。
   *
   * ⚠️ 读的是**内核真实状态**（`AgentRuntime::is_busy`），不是前端拿事件拼的。
   * 上游明确说过理由：「万一 `Done` 因为任何原因没发出去，靠事件重建的状态会永久失真」。
   */
  agentIsBusy: {
    args: { agentId: string };
    result: { busy: boolean };
  };
  /**
   * 用户按 STOP —— 请求打断当前这一轮。
   *
   * # ⚠️ 返回 `ok` **不代表已经停了**
   *
   * 它只表示「请求送到了内核」。内核在下一个检查点才发现，
   * 然后收尾并 emit `done`（`endReason: "aborted"`）。
   *
   * ⇒ **必须等 `done` 事件**才把「生成中」转成终态。
   * 别在 await 之后自己置状态 —— 那期间还可能有 `delta` 涌出来，
   * 会跟真实状态打架。判据：**状态由事件驱动，不由命令的返回驱动。**
   *
   * # 当前没有 turn 在跑也算成功
   *
   * 「按了 STOP 但正好已经跑完」是正常竞态，不是错误。
   */
  agentAbort: {
    args: { agentId: string };
    result: void;
  };
  /**
   * 某个 agent 的聊天记录。
   *
   * ⚠️ 参数是 `agentId`，**不是 `sessionId`** —— 一个 agent 就是一段对话，
   * 不需要"会话 id"来定位（见 `Agent` 上方注释）。
   */
  /**
   * 某个 agent 的聊天记录摘要（**最近 `limit` 轮，新的在前**）。
   *
   * ⚠️ 2026-10-27 起返回的是**库里的真数据**（之前是个返回空数组的占位）。
   *
   * 返回 `TurnBrief[]`（摘要）而不是 `ChatMessage[]`：列表页不需要正文，
   * 一次 IPC 传几百轮全文会让首屏卡住。点开某一轮再调 `agentGetTurn`。
   *
   * ⚠️ 库坏了会**抛错**，不是返回空数组 —— 空数组的语义是「确实没有历史」，
   * 和「读不到」混起来，用户会以为自己的对话丢了。
   */
  agentGetMessages: {
    args: {
      agentId: string;
      /** 翻页游标：上一页最后一条的 `cursor` */
      beforeSeq?: number;
      limit?: number;
      /**
       * 关键字，**子串**匹配这一轮里**任意一条**消息的内容。
       *
       * ⚠️ 不是语义搜索 —— 搜「文件」找不到 `path`，搜近义词也找不到。
       */
      q?: string;
      /** 时间下界（含），ISO 8601 */
      from?: string;
      /** 时间上界（含），ISO 8601 */
      to?: string;
    };
    result: TurnBrief[];
  };
  /**
   * 某个月里**哪些天有聊天记录** —— 给日期选择器把「没记录的日子」置灰。
   *
   * 返回 `["2026-10-27", "2026-10-28"]`（升序）。
   *
   * ⚠️ 按 **UTC 日期**分组（`started_at` 存的是 UTC）。
   */
  agentGetActiveDays: {
    args: {
      agentId: string;
      year: number;
      /** 1-based（10 = 十月） */
      month: number;
      /**
       * 本地时区偏移（分钟）。⚠️ **必须传**。
       *
       * `-new Date().getTimezoneOffset()`（东八区 = 480）。
       *
       * ⚠️ 不传会用 0（= UTC），**不会报错**，只会让日历上
       * 「有记录的那天」错一格 —— 不报错的数据错，比崩溃难查。
       */
      tzOffsetMinutes: number;
    };
    result: string[];
  };
  /**
   * 查某个 agent 的**工具调用记录**（分页 + 筛选）。
   *
   * ⚠️ 这跟聊天记录是**两张表**（`chat_tool_call` vs `chat_turn`），
   * 所以是两个独立的命令，不是同一个命令加个 `type` 参数。
   */
  agentGetToolCalls: {
    args: {
      agentId: string;
      /** 只看某个工具（精确匹配） */
      name?: string;
      /** 三态筛选（不传 = 全部）。⚠️ `"pending"` = 没收到结果，不是失败 */
      ok?: "succeeded" | "failed" | "pending";
      /** 关键字，**子串**匹配 name / arguments / detail。⚠️ 不是语义搜索 */
      q?: string;
      /** 时间下界（含），ISO 8601 UTC */
      from?: string;
      /** 时间上界（含），ISO 8601 UTC */
      to?: string;
      limit?: number;
      /** 上一页最后一条的 `seq`（**不是 offset**）*/
      cursor?: number;
    };
    result: ToolCallPage;
  };
  /** 读**一条**工具调用的完整记录（含参数全文）。点开某一条才调。 */
  agentGetToolCall: {
    args: { agentId: string; seq: number };
    result: ToolCallDetail | null;
  };
  /**
   * ⭐ **一次带回最近 N 轮的正文** —— 首屏用。
   *
   * ## 为什么要有它（issue #117）
   *
   * 原来是 **N+1**：
   *
   * ```text
   * agentGetMessages(agentId)         → 最近 50 轮**摘要**   （1 次）
   * Promise.all(50 × agentGetTurn)    → 逐轮拉**正文**     （50 次）
   * ```
   *
   * ⇒ 现在一次拿完。
   *
   * ## ⚠️ 体积（真库实测 2026-10-28）
   *
   * | 指标 | 值 |
   * |---|---|
   * | 15 轮 | **302 KB** |
   * | 单轮最大 | **49.7 KB** |
   * | 平均 | ≈ 20 KB/轮 |
   *
   * ⇒ 默认 30 轮 ≈ 600 KB，本机 IPC 可以接受。
   * ⚠️ **别开太大** —— 500 轮 ≈ 10 MB，首屏会卡。
   */
  agentGetRecentTurns: {
    args: {
      agentId: string;
      /** 要几轮（默认 30，上限 200） */
      limit?: number;
      /** 往前翻页：上一页最早那轮的 `cursor` */
      beforeSeq?: number;
      q?: string;
      from?: string;
      to?: string;
    };
    /** ⚠️ `seq` **倒序**（新的在前）—— 跟 `agentGetMessages` 一致 */
    result: StoredTurn[];
  };
  /** 读**一轮**的完整内容（含全部消息）。点了某轮才调。 */
  agentGetTurn: {
    args: { agentId: string; turnId: string };
    result: StoredTurn | null;
  };
  /** 某个 agent 一共多少轮（给「共 N 条」用）。 */
  agentCountTurns: {
    args: { agentId: string };
    result: number;
  };
  /**
   * ⭐ **列出平台工具**（D8 的「平台工具集」）—— legion **自己**给 agent 的能力。
   *
   * ## 为什么前端要读它
   *
   * 判据（2026-10-16）：**工具的定义权在平台，前端只是消费者。**
   * 所以设置界面里那些工具卡片（如 `legion_show`）**不该是前端写死的字符串** ——
   * 它得从平台（`PlatformToolset`）来。将来加一条平台工具，
   * 前端**一行不用改**就多出一张卡。
   *
   * ⚠️ **这是第一跳 provider**（甲方案）：做到「**声明 + 注册 + 可见**」。
   * 执行那一跳的**真输入源是 agent**（还没接）—— 硬做就是自己演给自己看。
   *
   * 真实现：`crates/legion-core` 的 `PlatformToolset::legion_default()`。
   */
  listPlatformTools: {
    args: Record<string, never>;
    result: { tools: ToolDescriptor[] };
  };

  // ============ ⭐ 文档（`legion_show` 的载体）============
  //
  // ## 为什么这几条在 Rust 而不是前端（2026-10-17 实测）
  //
  // PDF 标注的读写要**直接操作文件字节**（跨页对象图、字符串编码）。
  // 放进 Rust 之后，**只有标注 JSON 过 IPC** —— 28MB 的 PDF 不走 JSON 序列化。
  // （渲染用的那份字节走 `readDocFile`，一次拿完，pdf.js 直接在内存里用。）
  //
  // ## 为什么标注存 PDF 标准标注而不是私有 JSON
  //
  // 文件本身就是真相 ⇒ 不用对账；而且**用户在 Edge/Acrobat 里标的我们也读得到**。

  /**
   * ⭐ **读账户信息**（界面 + `legion_account` 工具共用一条命令）。
   *
   * ⚠️ **只读**。登录 / 退出 / 删除账号**都不是命令** ——
   * 那是人的动作，agent 结构上够不到（同「改授权表」那条判据）。
   *
   * ## ⚠️ 充值曾经也在上面这条「不是命令」里 —— 2026-11-18 更正（#655）
   *
   * 原来写的是「登录 / 退出 / **充值** / 删除账号都不是命令，也不是工具」。
   * 那句话**把两件事混成了一件**：
   *
   * | | 存在吗 | 谁能调 |
   * |---|---|---|
   * | IPC 命令（如 `paymentPlans`） | ✅ **有** | 界面（用户自己点 dialog） |
   * | platform tool（agent 的可调用能力） | ❌ **绝不能有** | — |
   *
   * 买积分要弹 dialog、要让用户确认金额、要开浏览器输支付密码 ——
   * 这**只能是人的动作**。但没有 IPC 命令，界面根本做不了这件事
   * （前端不该自己发 HTTP，凭据在 Rust 侧）。
   *
   * ⇒ 判据换成：**IPC 命令存在 ≠ agent 能调**。
   *   agent 走 toolset，只要不注册成 platform tool，它**结构上**就够不到。
   *   这不是「记得别加工具」的纪律，是「没那条路」的结构。
   *
   * ⚠️ 真的「不是命令」：退出登录 / 删除账号（这两个至今没有 IPC 命令，
   * 也没人需要 —— 界面上都没入口）。
   *
   * ⚠️ 数据源还没接上（2026-10-18）：真环境如实返回 `signedIn: false`，
   * 快通道用夹具。**不许用 0 冒充"不知道"**（见 `lib/account/model.ts`）。
   */
  /**
   * ⭐ **查一条视频的封面 + 标题**（#719 第二刀）。
   *
   * ⚠️ 收 `provider + id`，**不收 URL** —— 域名写死在 Rust 侧（否则前端
   * 就能指挥 Rust 去抓任意地址，那是 SSRF 的经典形态）。
   *
   * ⚠️ 只在卡片**滚到可见**时才调（`IntersectionObserver`，见
   * `markdown/video-embed.ts`）—— 打开聊天不该发任何外部请求。
   *
   * ⚠️ 失败时前端**只做「保持卡片原样」**：不弹窗、不重试。
   */
  videoMeta: {
    args: { provider: "bilibili" | "youtube"; id: string };
    result: VideoMeta;
  };
  getAccount: {
    args: Record<string, never>;
    result: { account: AccountInfo };
  };
  /**
   * ⭐ **侧栏底部用量摘要**（2026-12-23）—— 今日 token + **今日**估算 USD。
   *
   * 数据源是本地 `usage-ledger.jsonl`（router 旁路账本，含 refine）；
   * 不发网络。`todayUsd === null` = 今日全部模型无价（界面显示 `—`，不填 0）；
   * `unpricedModels` 非空 = 今日估算只有下限（界面用 `≥`）。
   *
   * 变更推送走已有通用事件 `domain:changed{usage}`（不另开事件）。
   */
  getUsageStats: {
    args: Record<string, never>;
    result: UsageStats;
  };
  /**
   * ⭐ **读积分档位列表**（`GET /v1/payment/plans`，**免鉴权**）。
   *
   * ⚠️ **不要 onMount 就调** —— 用户不点「购买积分」就不该打这个请求。
   * 打开 dialog 时调一次，失败给「重试」。
   *
   * ⚠️ **价格/积分一律用服务端给的展示串**（`amountYuan` / `unitPriceYuan`），
   * 前端**不自己算钱**（契约 §三③）。
   */
  paymentPlans: {
    args: Record<string, never>;
    /** 失败时 `err` 是 `PaymentError` 的 JSON 串（靠 `kind` 分流文案）。 */
    result: PaymentPlan[];
  };
  /**
   * ⭐ **创建充值订单**（`POST /v1/payment/orders`）。
   *
   * ## ⚠️ 只传 `planCode`，金额由服务端算
   *
   * 契约 schema 是 `extra="forbid"` —— 多传一个字段（哪怕是把金额也带上）
   * 会被 400 拒。**客户端改不了价**，这是防「1 分钱买 1000 积分」的地基。
   *
   * ## 返回的 `payUrl`
   *
   * 要用**系统默认浏览器**打开（`openWithDefault`）——
   * 支付宝收银台要输支付密码，内嵌 webview 既不可接受也会被风控拒。
   *
   * ⚠️ 打开之后**必须告诉用户**「已在你默认浏览器中打开」，否则
   * 用户看着 dialog 不动会以为卡了（桌面应用最容易犯的错）。
   */
  createPaymentOrder: {
    args: { planCode: string };
    result: PaymentOrder;
  };
  /**
   * ⭐ **查一张订单**（`GET /v1/payment/orders/{no}`）—— **轮询这个判结果**。
   *
   * ⚠️⚠️ **唯一可信的成功判据是这里拿到 `status === "paid"`。**
   * 浏览器回跳 / 用户说「我付完了」/ 服务端 notify —— 全都不算。
   * 回跳只说明浏览器回来了，不代表钱到账。
   *
   * ⭐ 拿到 `paid` 时 Rust 侧会**作废余额缓存**，所以紧接着 `getAccount()`
   * 就能读到新余额。前端不需要额外调什么「记得刷新」的命令。
   */
  paymentOrder: {
    args: { orderNo: string };
    result: PaymentOrder;
  };
  /**
   * ⭐ **诊断一次「LLM 调用返回 401」到底是什么原因**（#621）。
   *
   * ## 为什么需要它
   *
   * New API 对「**额度耗尽**」和「**key 失效**」返回**完全相同**的
   * 401 `Invalid token`。用户看到那句话会去重新登录 ——
   * 而 dgc 的 key **永不更换**，登录拿回同一把，还是 401 ⇒ **死循环**。
   *
   * ⚠️ **判据：见 401 不要重取 key，先问清原因。**
   *
   * ## 什么时候调
   *
   * 只在**已经怀疑出问题**时调（用户点「诊断」/ 一次调用失败后）。
   * 它会打 1~2 个网络请求（`/v1/billing/balance` → 条件性 `/v1/llm/status`）。
   *
   * ## 返回 `null` 的含义
   *
   * 「**当前数据源不提供诊断**」（dev 的 `FakeAccount`），
   * 不是「没问题」。两者别混。
   */
  diagnoseLlmAuth: {
    args: Record<string, never>;
    result: LlmAuthIssue | null;
  };
  // ═══════════ 登录（issue #486 / #552）═══════════
  //
  // ## ⚠️⚠️ 这四条**必须**在 Rust 侧写成 `async` + `spawn_blocking`
  //
  // `DgcAccount` 的 `request_code()` / `login()` / `logout()` / `access_token()`
  // 全是**同步** `ureq`，一次阻塞 **2-5 秒**。
  //
  // 如果照 `get_account` 那样写成普通 `fn`，用户点「发送验证码」的那一刻
  // **整个界面冻住**（webview 没有 await，只能干等）。
  //
  // 壳里有现成模板：`agent_cmds::agent_prewarm`，那里写着
  // 「必须 `spawn_blocking`：这 300ms 是同步阻塞的，跑在 IPC 线程上就是原地卡界面」。
  //
  // ## ⚠️ 返回 `AuthResult` 而不是 `Result<(), String>`
  //
  // 见 `AuthFailureReason` 那段：reject 会把 `code` 吃掉。

  /**
   * ⭐ **读登录态**（替代 `auth/state.svelte.ts` 里的 `load()` mock）。
   *
   * ⚠️ **不阻塞、不发网络** —— 它只读 `~/.legion/session.toml`。
   * 所以这一条**不需要** `spawn_blocking`（跟其余三条不同）。
   *
   * ⚠️ **同步变异步会闪一下**：现在 mock 的 `load()` 是同步读 sessionStorage，
   * 真接线必须读文件 ⇒ 异步。如果不处理，`Root` 挂载时 `signedIn` 还是 false
   * ⇒ 先显示登录页 ⇒ IPC 回来再切主界面。
   * 照 `main.ts` 里 `await getAvatarPrefs().load()` 的位置抄。
   */
  authState: {
    args: Record<string, never>;
    result: {
      signedIn: boolean;
      /**
       * 登录标识（邮箱 / 手机号）。
       *
       * ⚠️ `signedIn: false` 时是 `null`。跟 `AccountInfo` 一样：
       * **不用空串冒充「没有」**（空串在界面上会渲染成一个空行）。
       */
      identifier: string | null;
    };
  };

  /**
   * ⭐ **发验证码**（替代 `requestCode()` mock）。
   *
   * ⚠️ **阻塞 2-5 秒**（真发邮件）⇒ Rust 侧必须 `spawn_blocking`。
   *
   * ⚠️ `channel` 是 `"email" | "sms"` —— **不是** `"phone"`（见 [`AuthChannel`]）。
   *
   * 认不出来的值回 `invalid_request`（不是 `bad_code`）：那是调用方 bug，
   * 别让用户以为自己输错了号码。
   */
  authRequestCode: {
    args: { channel: AuthChannel; target: string };
    result: AuthResult;
  };

  /**
   * ⭐ **登录**（替代 `signIn()` mock）。
   *
   * ⚠️ **阻塞 2-5 秒** ⇒ `spawn_blocking`。
   *
   * ⚠️ **登录成功后必须**调 `invalidate_cache()`（账户那半段）——
   * 否则侧栏会显示上一个账号 / 未登录的缓存（15 秒）。
   * 同样 `authLogout` 也要调。
   */
  authLogin: {
    args: { identifier: string; code: string };
    result: AuthResult;
  };

  /**
   * ⭐ **退出登录**（替代 `signOut()` mock）。
   *
   * ⚠️ **阻塞**：它先请求服务端作废 refresh_token，成功才删本地 session
   * （顺序不能反 —— 见 `dgc_account.rs::logout` 的注释）。
   *
   * ⚠️ **网络失败时本地 session 会被保留**（`session.toml` 还在）。
   * 那不是 bug：留一把废钥匙比「用户以为退了但服务端那把还活着 30 天」安全。
   * ⇒ 前端拿到 `ok: false, reason: "network"` 时**不要**把界面切成「已退出」。
   */
  authLogout: {
    args: Record<string, never>;
    result: AuthResult;
  };
  /**
   * ⭐ **打开一份文档给用户看**（`legion_show({path})` 的界面落点）。
   *
   * ⚠️ **一律开副本**：返回的 `editing` 是副本路径，原件永不被改动。
   * 之后所有读写都用 `editing`，不要再碰 `original`。
   */
  showDoc: {
    args: { path: string };
    result: ShowResult;
  };
  /** ⭐ 读回当前展示的文档（`legion_show()`）。`null` = 当前没在展示。 */
  readCurrentDoc: {
    args: Record<string, never>;
    result: ShowResult | null;
  };
  /**
   * ⭐ **用外部浏览器窗口展示**（`--app`，无地址栏 / 标签栏）。
   *
   * 定位系统 Chromium 系浏览器（Edge 优先）+ 独立 profile + 等 CDP 就绪。
   * 用于 HTML 报告这类"样式就是价值"的产物 —— 塞进 iframe 显示不出它该有的样子。
   */
  openExternal: {
    args: { path: string };
    result: OpenedBrowser;
  };
  /**
   * ⭐ **在浏览器里打开这一份**（右栏「在浏览器打开」按钮，#914 ②）。
   *
   * ## 为什么不复用 `openExternal`
   *
   * `openExternal` 打开的是 `file://` —— 对 `.md` 那是**源码**（浏览器不渲染），
   * 对 pdf 是系统阅读器。而用户点这个按钮要的是「同样的内容，但在大窗口里看」。
   *
   * 所以这条走 `document::show_external`：我们的文件给它 `/doc?file=…&token=…`
   * （同一个 `ViewerApp`、同一份渲染代码），其余给 `file://`。
   *
   * ⚠️ **不经过展示决策**：`showDoc` 会把 pdf/md 算成「该进右栏」⇒
   * 走那条路的话这个按钮点了什么都不会发生。这条是**直通**。
   */
  openInBrowser: {
    args: { path: string };
    /** `mode` 一定是 `"external"`；`external.url` 就是真打开的那个地址 */
    result: ShowResult;
  };
  /**
   * ⭐ **Phase2 右栏投屏 · 起一路**（browser-cast app 打开 tab 时调）。
   *
   * Rust 侧 `cast_start(agent)`：从该 agent 的 per-agent profile 读 cdp-port
   * attach CastSession → 注册帧源 → 起 MJPEG 端点 → **只返回 URL**（控制面）。
   * 帧字节走 local_server 的数据面，不过 IPC（spec §3.2）。
   *
   * ⚠️ `agent` 是 per-agent profile 的键，不是会话 id 也不写进 tab（spec §0）。
   * 快通道（没真浏览器）里返回**空串** ⇒ 前端显示「还没打开浏览器」空态。
   */
  castStart: {
    args: { agent: string };
    /** MJPEG 端点 URL（带 token）；空串 = 没开浏览器（诚实空态） */
    result: string;
  };
  /**
   * ⭐ **Phase2 右栏投屏 · 停一路**（切 agent / 组件 cleanup 时调）。
   *
   * 服务端停帧泵 + 注销帧源 + 让 HTTP 线程退出归还名额（spec §3.3 B）。
   * **不动浏览器实例 / profile**（登录态资产 #223）—— 切走会话绝不误退人家的浏览器。
   * 用户真正关 tab ✕ 时前端另发 `castCloseTab`。
   */
  castClose: {
    args: { agent: string };
    result: void;
  };
  /**
   * ⭐ **用户真正关 browser-cast tab ✕**（煊 2026-12-14 拍板解读 B）。
   *
   * 服务端停帧源 + 退出这个 agent 的浏览器实例（`purge=false` 保 profile 登录态）。
   * 只由 tab ✕ 那条线发；切 agent 只发 `castClose`。浏览器生命周期据此跟 browser app 对齐。
   */
  castCloseTab: {
    args: { agent: string };
    result: void;
  };
  /**
   * ⭐ **Phase3 右栏投屏 · 导航控制面**（toolbar 的后退 / 前进 / 刷新 / 地址栏）。
   *
   * Rust 侧 `cast_nav(agent, cmd, url)`：读 cdp-port → `computer_use::browser::run`
   * 在 `Page` domain 上执行 → **返回导航完成后页面报的 URL**（不是我们请求的，
   * 重定向会体现在这里）。
   *
   * ## 为什么单独一条命令，不挂在 `castStart` 上
   *
   * 控制面与数据面分离（spec §2.2 / §6）：帧走 local_server 的 MJPEG，命令过 IPC，
   * 两边**各开各的 CDP 连接**（spec §2.7 A2）。
   *
   * ## 失败一律报错，不静默
   *
   * 没开浏览器 / 多 tab 无法判定目标 / CDP 超时 —— 都抛，不做「当作成功」。
   * 尤其是多 tab：`computer-use` 只在**单页面**时自动选，多页面要求显式指定，
   * 而 toolbar 现在不指定 ⇒ 宁可报错也不猜要导航哪一页。
   */
  castNav: {
    args: {
      /** per-agent profile 的键（同 `castStart`） */
      agent: string;
      /** `back` / `forward` / `reload` / `navigate` / `current`（只读当前地址，回填地址栏） */
      cmd: "back" | "forward" | "reload" | "navigate" | "current";
      /** 仅 `navigate` 用；不写 scheme 时由 Rust 侧补（本机补 http，其余 https） */
      url?: string;
    };
    /** 页面报的 URL（current 命令 = 当前地址，只读不导航） */
    result: string;
  };
  /**
   * ⭐ **Phase3 · C 阶段投屏输入回传**：把用户在投屏面板的点/滚/打字送进 agent 浏览器。
   *
   * 用途是帮 agent 处理它搞不定的操作（扫码/验证码/点不准的元素），错峰低频 ——
   * 不是给用户当完整浏览器用（完整体验走「外部浏览器打开」）。
   *
   * ## 坐标为什么归一化
   *
   * 前端按 `object-fit: contain` 算出点击在**帧内**的相对位置 `nx/ny ∈ [0,1]`
   * （黑边上的点击被丢弃，不送）。Rust 侧连上页面读真实 `innerWidth/innerHeight`
   * 再换算成 CDP 坐标 —— 前端不传可能过时的绝对尺寸，也不依赖帧像素=dpr 假设。
   *
   * ## 不猜 target
   *
   * 只 attach 投屏正在看的唯一 page；多 tab 时 Rust 明确报错，不猜打给谁。
   */
  castInput: {
    args: {
      agent: string;
      event:
        | {
            kind: "click";
            /** 帧内归一化坐标 0..1 */
            nx: number;
            ny: number;
            /** 默认 left */
            button?: "left" | "right" | "middle";
            /** 1=单击 / 2=双击 / 3=三击，默认 1 */
            clickCount?: number;
          }
        | {
            kind: "wheel";
            nx: number;
            ny: number;
            /** 已是像素（DOM deltaMode line/page 由前端换算过） */
            deltaX: number;
            deltaY: number;
          }
        | {
            /** 拖拽的一段：down/move/up 各发一条，靠 buttons 掩码维持按住态。 */
            kind: "mouse";
            /** 帧内归一化坐标 0..1 */
            nx: number;
            ny: number;
            /** 按住的键，默认 left */
            button?: "left" | "right" | "middle";
            /** down=按下 / move=按住移动 / up=抬起 */
            phase: "down" | "move" | "up";
          }
        | { kind: "text"; text: string }
        /** 具名特殊键：Enter/Backspace/Tab/Escape/方向键/Delete/Home/End */
        | { kind: "key"; key: string };
    };
    result: void;
  };
  /**
   * ⭐ **Phase3 右栏投屏 · 视口跟随**（E 阶段）：面板尺寸 → 浏览器窗口尺寸。
   *
   * 帧 = 浏览器真实视口（投屏是只读 attach）。右栏是竖的、浏览器多半是横的，
   * `object-fit: contain` 只会把一条横带居中。这条命令改**真窗口**，让帧比例等于
   * 面板比例，前端那个 `contain` 就自然铺满。
   *
   * ⚠️ **不用 `Emulation.setDeviceMetricsOverride`**（造假视口，阿呆 #1436 反对的那条）：
   * 页面按真实宽度重排，agent 和用户看的仍是同一个真页面（spec §2.6 已签字）。
   *
   * ## 为什么屏幕尺寸由前端传
   *
   * **无头 Chrome 的 `screen.availWidth/Height` 是虚拟的 800×600**（实测），不是真屏幕。
   * 用它算「窗口能多大」会把所有面板都判成超屏 —— 前端是这里唯一的真屏幕来源。
   *
   * ## 失败是退化，不是故障
   *
   * 对齐失败时画面**还在**，只是会留黑边 ⇒ 前端不把红字糊到画面上（`console.warn` 留痕）。
   * 返回的 `clamped=true` 是另一种情况：命令成功了，但窗口被管理器夹过（比例不再相等）。
   */
  castFit: {
    args: {
      /** per-agent profile 的键（同 `castStart`） */
      agent: string;
      /** 投屏容器的 CSS 宽高（`getBoundingClientRect`） */
      panelW: number;
      panelH: number;
      /** webview 的真实屏幕可用区（CSS px）—— 不能用页面报的（无头下是假的） */
      screenW: number;
      screenH: number;
    };
    result: {
      /** 计划要的视口尺寸（= 目标帧尺寸） */
      viewport: [number, number];
      /** 设完之后实测的视口尺寸（可能被窗口管理器夹） */
      actual: [number, number];
      /** exact / enlarged / screen-clamped / downscaled */
      note: string;
      /** 实测与计划差 > 2px ⇒ 被夹过（比例可能不再等于面板，会留黑边） */
      clamped: boolean;
      /** 实测的窗口−视口固定偏移（无头 22×98 / 有头 15×94，只做记录） */
      chrome: [number, number];
      /**
       * 这次真改了窗口尺寸吗。
       *
       * `false` ⇒ 窗口本来就到位，什么都没动（投屏也不会重连、画面不闪）。
       * 为什么这条要带出来：`setWindowBounds` 会把已开的 screencast 静默冻死，
       * 所以「真改了」就必须重建投屏 —— 而重不重建要看这个位。
       */
      changed: boolean;
      /**
       * 重建后的投屏 URL（带新代数）；`null` = 不用换 `src`。
       *
       * ⚠️ 新 URL 跟旧的不同串才能让浏览器重发请求：同字符串时 `<img>` 不会再拉，
       * 画面会停在旧流上。
       */
      castUrl: string | null;
    };
  };
  /** 读文档基本信息（页数 / 大小）。 */
  docInfo: {
    args: { path: string };
    result: DocInfo;
  };
  /**
   * ⭐ **弹文件选择框，拿回真实绝对路径** —— 给 MarkdownInput 的「＋」用。
   *
   * ## 为什么必须过 Rust（前端做不到）
   *
   * 浏览器的 `<input type="file">` **只给 `File` 对象，不给完整路径**
   * （安全策略）。而我们的设计是「插进去的就是那个真实文件的路径」——
   * 不落盘、不复制、不上传 ⇒ 没有路径这事就成立不了。
   *
   * ## 为什么 `multiple: true` 是默认
   *
   * 用户常一次选好几个（一组图纸）。多选是**能力**，单选是它的特例 ——
   * 反过来做不到（选完再补一次很烦）。
   *
   * ⚠️ 「取消」返回**空数组**，不是错误 —— 用户关掉选择框是正常操作，不是故障。
   * （同 ides 那条：#1086 剪贴板没文件时报错，我们的处理是降级成「没有」。）
   */
  pickFiles: {
    args: { multiple?: boolean; filters?: { name: string; extensions: string[] }[] };
    result: string[];
  };
  /**
   * ⭐ **弹系统目录选择框，返回选中目录的绝对路径**（白板章程表单的「项目目录」）。
   *
   * ⚠️ 取消 ⇒ **空数组**（不是错）—— 同 `pickFiles` 的取消语义，前端靠判空。
   * ⚠️ `multiple` 默认 true —— 同 `pickFiles`：多选是能力，单选是它的特例。
   * ⚠️ 只给路径文本，**不校验存在**；之后目录没了不管。
   */
  pickFolder: {
    args: { multiple?: boolean };
    result: string[];
  };
  /**
   * ⭐ **弹系统「另存为」对话框，把一段文本写到用户选的路径**（issue #334）。
   *
   * ## 为什么必须过 Rust
   *
   * 浏览器能「下载」，但**下到哪由浏览器定**（系统下载目录 + 它自己的命名策略）。
   * `showSaveFilePicker()` 是 Web API，但 Chromium **在 webview 里没实现**
   * （WebView2 / WKWebView 都不给）⇒ 只能过壳。
   *
   * ## ⚠️ 三种结局，不能揉成两种
   *
   * | 结局 | 返回 | 前端语义 |
   * |---|---|---|
   * | 保存成功 | `path: string` | 反馈「已保存」 |
   * | 用户取消 / Esc | **`null`** | **什么都不做** —— 不是失败，不该弹错 |
   * | 只读 / 无权限 / 磁盘满 | **reject** | 反馈「保存失败」+ 原因 |
   *
   * 揉成两种就必然错一种：都当成功 ⇒ 用户取消后界面说「已保存」（**说谎**）；
   * 都当失败 ⇒ 用户正常取消被弹错（**惊吠**）。
   *
   * （同 `pickFiles` 的取消语义：空数组不是错误；也同 `readClipboardImage`：
   * 「这一级真没东西」用 reject，因为调用方需要知道。本例两者都要区分，所以分两路。）
   *
   * ## 编码
   *
   * UTF-8 **无 BOM** —— 跟 `Blob + <a download>` 那条路落盘的字节完全一致。
   * 判据「两条出口内容一致」靠的就是这个（实测见 PR）。
   */
  saveTextFile: {
    args: {
      content: string;
      /** 默认文件名（含扩展名）。规则住在前端：`chat/turn-footer.ts` 的 `downloadFileName` */
      suggestedName: string;
      /** 对话框的扩展名过滤（同 `pickFiles` 的形状） */
      filters?: { name: string; extensions: string[] }[];
    };
    /** 保存到的**绝对路径**；`null` = 用户取消 */
    result: string | null;
  };
  /**
   * ⭐ **读剪贴板里的文件路径列表** —— 智能粘贴的第一级。
   *
   * ## 为什么必须过 Rust
   *
   * 浏览器安全模型**刻意隐藏本地文件路径**。Finder 复制文件后粘贴，
   * 桌面 webview 的 `paste` 事件可能连 `DataTransfer.files` 都不给；
   * 就算给了，也只有 `File` 对象、**没有绝对路径**。
   *
   * ⚠️ 官方 `tauri-plugin-clipboard-manager` 也不够 —— 它只有 text/image/html/rtf，
   * **没有 readFiles**。所以这条只能自己开原语（`src/clipboard_cmds.rs`）。
   *
   * ⚠️ **剪贴板里没文件 ⇒ 返回空数组，不是报错**。
   * （同 `pickFiles` 的取消语义：前端的「没东西」应该靠判空，不靠 catch。）
   */
  readClipboardFiles: {
    args: Record<string, never>;
    result: string[];
  };
  /**
   * ⭐ **读剪贴板里的图片，落盘成临时文件，返回绝对路径** —— 智能粘贴的第二级。
   *
   * 截屏到剪贴板里**只有像素、没有路径**（macOS 物理事实）。而附件卡的哲学是
   * 「引用真实路径」，所以必须给它造一个 —— 图片被写到**系统临时目录**，
   * `.png` 后缀（agent 侧 vision 按扩展名认图）。
   *
   * ⚠️ 失败（剪贴板里没图）会 **reject** —— 跟 `readClipboardFiles` 不同，
   * 因为图片和文本是**串行的降级链**，需要知道「这一级有没有东西」。
   * 调用方用 `.catch(() => "")` 接。
   */
  readClipboardImage: {
    args: Record<string, never>;
    result: string;
  };
  /**
   * ⭐ **读剪贴板里的纯文本** —— 智能粘贴的第三级。
   *
   * 搭上 `navigator.clipboard.readText()` 的便车不行：macOS WKWebView 上它
   * 要授权气泡、且经常被拒 ⇒ 用户按 ⌘V 粘纯文本会**静默什么都没发生**。
   *
   * ⚠️ **原样返回，不剥引号** —— 剥引号是前端 `asFilePath` 的业务判断。
   * ⚠️ 无文本时 reject，同 `readClipboardImage`。
   */
  readClipboardText: {
    args: Record<string, never>;
    result: string;
  };
  /**
   * ⭐ 用**系统默认程序**打开文件或链接（用户点了附件卡片）。
   *
   * ⚠️ 跟 `openExternal` **语义不同，别混用**：
   *  · `openExternal` = 用**我们指定的** Edge 开（能 CDP、我们管窗口生命周期）
   *  · `openWithDefault`（本命令）= 交给**系统默认程序**（用户平时看 pdf 的那个）
   *
   * 判据：用户点一个 pdf 附件，期望的是「用我平时的程序打开」，
   * 不是「legion 再弹一个 Edge 窗口」。
   */
  openWithDefault: {
    args: { path: string };
    result: void;
  };
  /**
   * ⭐ MCP hub 产品页挂 iframe **之前**先调这条，把 homeUrl 的 origin 临时
   * 注册进主窗口导航守卫的放行集合（见 Rust `preview_nav.rs`）。
   *
   * 不注册 iframe 就白板（守卫对子 frame 的第三方导航返回 Cancel）。必须
   * `await` 完成再渲染 iframe —— 先验后挂，否则竞态。离开时调
   * `unallowPreviewNav` 注销。
   */
  allowPreviewNav: {
    args: { url: string };
    result: void;
  };
  /** 离开产品页 / 换 server 时注销 homeUrl 的临时放行。跟 allowPreviewNav 对称。 */
  unallowPreviewNav: {
    args: { url: string };
    result: void;
  };
  /**
   * ⭐ 在系统文件管理器里**定位并选中**这个文件（lightbox 的「在文件夹中显示」）。
   *
   * ⚠️ 不是「打开所在的文件夹」—— 那会把用户丢到一堆文件里自己找。
   * 判据：用户点这个按钮，想要的是「**这个**文件在哪儿」。
   *
   * 实现是 `tauri_plugin_opener::reveal_item_in_dir`（macOS Finder / Windows
   * Explorer `/select,` / Linux DBus，都包好了）。**路径不存在要明确报错** ——
   * 静默失败会被当成「卡了」。
   */
  revealInFolder: {
    args: { path: string };
    result: void;
  };
  /**
   * ⭐ **记一笔「这个 agent 刚打开了这份」**（#1468）。
   *
   * 写入点在前端 DocApp 加载成功处（两条展示路都汇聚于此）。
   * 同一 `(agent, path)` 去重、顶到最新；每 agent 留最近 30 条。
   */
  recordDocOpen: {
    args: { agentId: string; path: string; kind: ViewerId; openedAt: number };
    result: void;
  };
  /** ⭐ 这个 agent 最近打开的文档，倒序（#1468）。 */
  recentDocs: {
    args: { agentId: string; limit: number };
    result: DocHistoryEntry[];
  };
  /** ⭐ 当前聊天 agent 的 workspace 绝对路径（#1468，给「打开 workspace」按钮）。 */
  agentWorkspacePath: {
    args: { agent: string };
    result: string;
  };
  /**
   * ⭐ **批量**判「这些本地路径现在还在不在」（#1285 气泡文件卡）。
   *
   * 判据：卡片只在**指向一个真实存在的本地文件**时才出。`https://…` 不出卡片，
   * 写错的 `/abs/不存在.pdf` 也不出 —— 后者留成普通链接，点一下会明确报
   * 「打不开」，而不是变成一张看起来好好的卡。
   *
   * ## ⚠️ 三态，不是 `boolean`
   *
   * `true` 在 / `false` **确定**不在 / `null` **不知道**（权限、路径过长…）。
   * 调用方对 `null` 的处理跟 `false` 一样（留链接），但**语义不同** ——
   * 把「读不了」写成 `false` 是拿假结论驱动 UI（`account.rs` 那条纪律：
   * 不许用 0 冒充不知道）。
   *
   * ## 为什么是批量
   *
   * 一条消息 10 个路径逐个查 = 10 次 IPC + 10 次序列化，卡片会陆续跳出来。
   * 批量后一次往返（N4 判据：调用次数 ≤ 2）。
   */
  pathsExist: {
    args: { paths: string[] };
    /** 与 `paths` **同长同序**；元素是 `boolean | null` */
    result: (boolean | null)[];
  };
  /**
   * ⭐ **另存为**（lightbox 的「下载」按钮，**仅本地图**）。
   *
   * 弹一个系统保存对话框（默认文件名 = `fileName`），用户确认后把 `src` 复制过去。
   * 用户取消 ⇒ **正常返回**（不报错）—— 取消不是失败。
   *
   * ## 2026-11-25 从 `saveImageAs` 改名
   *
   * 它一直就是「文件另存」—— 只是当时唯一的调用方是图片（lightbox 的「下载」）。
   * 右栏工具栏的「另存为」（pdf / md / docx 全都能存）接上来之后，名字里的
   * image 会让下一个人以为文档不能走这条路，从而**写出第二份实现**。
   *
   * ⚠️ 调用方保证 `src` 是一个**已经存在的绝对路径**。
   *
   * ⚠️ **远程图 / data URL 不归它管** —— 那要先 HTTP 拉取 / 解码，是另一条链路。
   * 本轮（#542）先不做，前端已经把那两种情况禁用了。
   */
  saveFileAs: {
    args: { src: string; fileName: string };
    /** 用户选定的目标路径；取消时是 `null` */
    result: string | null;
  };
  /**
   * ⭐ **把字节流存成文件**（#677）—— mermaid 图导 PNG 用。
   *
   * 跟 `saveFileAs` 的区别：那个要一个**已经存在的源文件**（`fs::copy`），
   * 而 mermaid 是运行时的 DOM `<svg>`，磁盘上没有它。
   * PNG 得先在前端生成（canvas），再把字节交给这里写出去。
   *
   * ⚠️ **`dataBase64` 不带 `data:image/png;base64,` 前缀** —— 只传 base64 本体。
   * 前端拿到 `canvas.toDataURL()` 后切一下就行（`split(",")[1]`）。
   *
   * 为什么不用 `Vec<u8>` / 字节数组：普通 command 参数走 JSON，
   * 40KB 的 PNG 会变成四万个数字。base64 只膨胀 33% 且是一个字符串。
   *
   * ⚠️ 用户取消 ⇒ **正常返回 `null`**（不是错误）。
   */
  saveBytesAs: {
    args: { dataBase64: string; fileName: string };
    /** 用户选定的目标路径；取消时是 `null` */
    result: string | null;
  };
  /**
   * ⭐ 语音转文字（issue #1490 B 阶段）—— 输入框长按录音送 dgc ASR。
   *
   * args 是 WAV 的 base64（前端 Web Audio 采 PCM 拼的 44 字节标准头）；
   * Rust 侧落临时文件 → legion-asr tool → 返回识别文本。
   * ⚠️ 失败走 reject（Tauri Err(String)），或返回 `{ error }` —— 前端两者都处理。
   */
  transcribeAudio: {
    args: { wavBase64: string };
    result: { text: string };
  };
  /**
   * ⭐ 文字转语音（#1509）—— 聊天消息块朗读。
   *
   * `text` 是抽取器抽好的**纯文本**（`tts-plan.ts` 的产物，已无 markdown 记号）；
   * 壳侧按 `agentId` 读 profile 的 `voice` 选音色（缺格 ⇒ stella 女声），
   * 合成后落盘并回一个**绝对路径** —— 前端 `assetUrl(path)` 后丢给 `Audio`。
   *
   * `cached: true` ⇒ 命中壳侧缓存（同一段文本 + 同一音色），这一次**没有**打 dgc。
   * ⚠️ 失败走 reject（Tauri Err(String)），前端只弹「朗读失败」，原文进 console。
   */
  speakText: {
    args: { text: string; agentId?: string };
    result: { path: string; cached: boolean };
  };
  /**
   * ⭐ 读一份 PDF 的原始字节 —— **给 pdf.js 渲染用**。
   *
   * ⚠️ 返回的是**二进制**（Tauri 2 的 `ipc::Response`），不是 JSON。
   * 所以 `IpcAdapter.call` 的泛型返回 `ArrayBuffer`。
   */
  readDocFile: {
    args: { path: string };
    result: ArrayBuffer;
  };
  /** 读这份文档里**所有**标注（含别人在 Edge 里画的）。 */
  readDocAnnotations: {
    args: { path: string };
    result: DocAnnotation[];
  };
  /**
   * 写入一条高亮（**会改文件**）。
   *
   * 返回写入后的**全部**标注 —— 前端直接刷新，不用再读一次。
   */
  addDocHighlight: {
    args: { path: string; highlight: NewHighlight };
    result: DocAnnotation[];
  };

  // ============ ⭐ MCP（工作台那一路 —— 真连接、要起进程）============
  //
  // ## 为什么这一组必须在 Rust（2026-10-16 实测）
  //
  // **stdio 型 server 前端物理上连不上** —— 管道 fd 属于 spawn 它的进程，
  // webview 是独立进程，够不到。而 stdio 正是本地 MCP 的主流形态（`npx xxx`）。
  //
  // ⇒ 前端从此**不认识 MCP 原语**（`initialize` / `tools/call`…），只做两件：
  //   ① 渲染 View（iframe）② 收发 `ui/*` 消息。
  //   View 里点按钮调工具那条路：View → postMessage → 前端 → **IPC** → Rust → server。
  //
  // ## ⚠️ 参数名**一律用单字**（id / tool / uri / args / config）
  //
  // 因为**多词参数名的大小写行为没在真 Tauri 里实测过**
  // （命令名那个坑踩过：`listAgents` 必须写 `list_agents`，见 `naming.ts`）。
  // 用单字**结构上避开**这个问题。
  //
  // ⚠️ **结论有了（2026-10-18 慢通道实测）**：Tauri 2 **也不转参数名**。
  // 现在 `tauri-adapter` 的 `toSnakeArgs` 会在边界统一转（只转顶层），
  // 所以新命令**不必再用单字规避** —— 按前端习惯写 camelCase 就行。
  /** 登记一个 MCP server 的配置（**不启动**）。配置从哪来是未决问题（todo）。 */
  /**
   * 注册一个 MCP server（只记配置，不启动）。
   *
   * # ⚠️ 2026-10-24 修：args 要包一层 `config`
   *
   * Tauri 2 **按参数名**把 JS 对象映射到 Rust 形参：
   * Rust 是 `fn register_mcp_server(config: McpServerConfig, ...)`，
   * 所以 JS 必须传 `{ config: {...} }`。
   *
   * 之前写的是扁平的 `args: McpServerConfig`（传 `{id, name, transport}`）
   * ⇒ Rust 报 `missing required key config` ⇒ **整个初始化被中断**
   * （它前面没有 try/catch，后面的 `chat.connect` / `loadMessages` 全没跑）。
   *
   * ⚠️ **TS 抓不到这个错**：`invoke(cmd, args)` 的 args 是 `unknown`，
   * 形状对不对只有运行时和 Rust 知道 ⇒ 只能靠实测（这正是 #24 的教训：
   * 「mock 全绿掩盖了它」）。
   */
  registerMcpServer: {
    args: { config: McpServerConfig };
    result: void;
  };
  /**
   * ⭐⭐ **装一个 server**（写盘 → 注册 → 握手）—— issue #798。
   *
   * 它和 `registerMcpServer` 的差别不是「多了几步」，是**完全不同的东西**：
   *
   * | | 写盘 | 注册 | 握手 | 谁用 |
   * |---|---|---|---|
   * | `registerMcpServer` | ❌ | ✅ | ❌ | 骨架期的 demo 灌数据 |
   * | `installMcpServer` | ✅ | ✅ | ✅ | 界面上的「安装」 |
   *
   * ⚠️ **这是一个会阻塞最多 30 秒的命令**（等 server 握手）：
   * Rust 侧走 `spawn_blocking`，而且**不持 manager 锁**（issue #464）——
   * 否则装一个坏 server 会把 HUD / 别的 agent 的 attach 全堵住 30 秒。
   *
   * 返回 `Err` 时**磁盘上可能已经有文件了**（写盘成功、握手失败），
   * 所以错误文案里必须带路径 —— 后端已经带了。
   */
  installMcpServer: {
    args: { req: McpInstallRequest };
    result: McpInstallResult;
  };
  /**
   * ⭐ **读一份配置的磁盘原样**（`${secret:x}` **不展开**）—— 编辑表单的输入。
   *
   * ⚠️ 只有它能填编辑表单。用 `listMcpServers` 填的话，`env` 那个字段根本不存在，
   * 用户填完一保存 —— 原来那行 `GITEA_ACCESS_TOKEN` 就没了。
   */
  readMcpServerConfig: {
    args: { id: string };
    result: McpConfigView;
  };
  /**
   * ⭐⭐ **改一份已有配置**（写盘 → 注册 → 握手）。
   *
   * 跟 `installMcpServer` 一样可能阻塞 30 秒（等握手），Rust 侧同样 `spawn_blocking`
   * 且**不持锁**。返回 `Err` 时磁盘上可能已经写好了（握手失败那一路）。
   */
  updateMcpServer: {
    args: { req: McpUpdateRequest };
    result: McpInstallResult;
  };
  /**
   * ⭐⭐ **删掉一个 server** —— 配置**进回收站**、摘注册、清开关记录。
   *
   * 不可逆的那个动作（移文件）先做：它失败了就整体放弃，什么都没变。
   * 所以拿到 `Err` 时，**配置大概率还在原地**。
   *
   * ⚠️ 它不是 `setMcpServerEnabled(false)` 的重命名版：disable 留着文件、
   * 留着注册、还往状态文件里写一条；删是把这些都清掉。
   */
  removeMcpServer: {
    args: { id: string };
    result: McpRemoved;
  };
  /** 注册表：有哪些 server + 各自状态（就绪时带工具/界面资源）。 */
  listMcpServers: {
    args: Record<string, never>;
    result: McpServerView[];
  };
  /** ⭐ **启动**（spawn 子进程 / 建 HTTP 连接）并握手 —— 返回它的能力面。 */
  startMcpServer: {
    args: { id: string };
    result: McpServerView;
  };
  /** 停一个 server（收进程）。配置留着。 */
  stopMcpServer: {
    args: { id: string };
    result: void;
  };
  /**
   * ⭐⭐ **打开 / 关掉一个 server**（#473 / S2）—— 界面上那个开关。
   *
   * ## 关掉 = 软删除
   *
   * | 做 | 不做 |
   * |---|---|
   * | `enabled = false` 落盘 | ❌ **不删配置文件** |
   * | 停进程 | ❌ 不 unregister（重启后还看得见它「被关着」）|
   * | **连带 detach** | |
   *
   * ⚠️ 第三条不能省：不摘掉 attach 的话，agent 的 schema 里那几个工具还在，
   * 调它报错 —— 那是**假可用**，比「不可用」危险。
   *
   * ## 打开 = 只改人的开关
   *
   * **不自动 attach** —— attach 是 agent 的意图，人打开 ≠ agent 要用。
   * 但会顺带 `start`（界面上「开着但没起」看着像坏了）；
   * 起不来时 `result.error` 里带原因，界面把原因显示在行上。
   */
  setMcpServerEnabled: {
    args: { id: string; enabled: boolean };
    result: McpServerView;
  };
  /**
   * ⭐ 调一个工具 —— **View 里点的按钮走的就是这条**。
   *
   * ⚠️ 返回的是**完整 `CallToolResult`**（`content` 块数组 + 可选
   * `structuredContent`），**不是拼好的字符串** —— 因为拼了就丢结构，
   * 而这是契约（改成 `unknown` 是诚实的：MCP 的形状由协议定，不由我们定）。
   */
  callMcpTool: {
    args: { id: string; tool: string; args: Record<string, unknown> };
    result: unknown;
  };
  /** ⭐ 读一份界面资源（`ui://` → HTML）—— **要交给 iframe 的就是它**。 */
  readMcpUiResource: {
    args: { id: string; uri: string };
    result: { html: string; mime: string; meta?: McpUiResourceMeta | null };
  };

  // ============ ⭐ OAuth 授权（#1058 阶段 3a-2）============
  //
  // ## ⚠️ 为什么只有 `id`，没有 `owner` / `prmUrl`
  //
  // #1220 那单刚删掉一个 `resource` 参数，理由一模一样：
  // **调用方手里没有正确的值、但传什么都能编译** ⇒ 那不是参数，是陷阱。
  //
  // | 值 | 前端手里有吗 | 塞进参数会怎样 |
  // |---|---|---|
  // | `owner` | 只有一段**可能过期的**缓存视图 | 票会被落在错的域（公共 vs 私人）|
  // | `prmUrl` | `capability.loginEntry`，但那是**上一次探测**的缓存 | 拿它去授权 = 用旧地址 |
  //
  // ⇒ 后端自己从权威处读：`owner` 读 `McpServerConfig.owner`，
  // `prmUrl` 读注册表里那份 `Ready(cap)` 的 probe（**刚探测到的**，不是缓存）。
  // 拿不到就报错，不猜。

  /**
   * ⭐⭐ **这个 server 的票在不在** —— 界面轮询的那一条。
   *
   * ⚠️ 它**只读**：不发起授权、不弹浏览器、不改盘。
   * 所以它可以被每秒调一次（切走就停）。
   */
  mcpAuthStatus: {
    args: { id: string };
    result: McpAuthState;
  };

  /**
   * ⭐⭐ **发起一次授权** —— 点「连接」走的就是它。
   *
   * ## 它**立刻返回**，不等用户
   *
   * 返回时通常是 `{state:"starting"}`（发现链在后台跑）；
   * 一两秒内再轮询 `mcpAuthStatus` 就会变成
   * `{state:"pending", authUrl:"…"}`，**那时候才**能开浏览器。
   *
   * ## 幂等
   *
   * 已经在 `starting` / `pending` 就返回现在这个状态，**不重新注册**。
   * 用户连点两下是必然事件，不是边角 —— 两次注册会各绑一个端口，
   * 而浏览器那次回调只会打中其中一条。
   */
  mcpBeginAuth: {
    args: { id: string };
    result: McpAuthState;
  };

  /**
   * **断开** —— 删掉落盘的那张票，并尽力撤销对方的授权。
   *
   * 返回 [`McpDisconnectOutcome`] —— **不是一个布尔**（见那个类型的注释）。
   *
   * ⚠️ 删票**不会**让已经连上的那条连接失效（它内存里还握着 token）
   * ⇒ 后端会通知边界重建连接。不然界面上写着「未连接」，
   * 实际那条连接还能用，下次刷新又是一头雾水。
   */
  mcpDisconnectAuth: {
    args: { id: string };
    result: McpDisconnectOutcome;
  };

  /**
   * ⭐⭐ **取消一条在飞的授权** —— `pending` / `starting` 时那个「取消」按钮。
   *
   * ## 它真的会停东西
   *
   * 不只是把后端状态表里的槽删掉，还会让等回调那条后台线程**立刻退出来**
   * （端口跟着释放）。只改状态的话，界面写着「已取消」而端口还占着、
   * 线程还活着，最多再等 5 分钟 —— 「界面说的和实际干的两件事」。
   *
   * ## ⚠️ 不收任何「状态」参数
   *
   * 后端自己知道哪条在飞（按 id）。传一个前端以为的状态过去，等于给
   * 真相开第二个出口。
   */
  mcpCancelAuth: {
    args: { id: string };
    result: McpCancelOutcome;
  };

  /**
   * ⭐⭐ **重启一个 server（收尸 + 重连，不幂等）** —— 拿到票之后调它。
   *
   * ## ⚠️⚠️ 为什么不用 `startMcpServer`
   *
   * `startMcpServer` 对 **`Ready` 的 server 直接短路**（幂等：有状态 server
   * 重建 = 清库）。而一个「要登录」的 server **恰好就是 `Ready`** ——
   * `initialize` 通、只有 `tools/list` 回 401。
   *
   * ⇒ 拿 `startMcpServer` 做「授权后重连」会返回成功、**什么都没做**，
   * 工具依旧取不到。界面表现为「已连接 + 取不到工具」，两个都对但合起来像坏了。
   *
   * ## ⚠️ 调用时机只能是一个边沿
   *
   * 它**总是**重连（健康的 server 也会被白重连一次）。
   * 所以只能调在「票刚从无到有」那一下 —— `shouldReconnect()` 有单测。
   */
  mcpRestartServer: {
    args: { id: string };
    result: McpServerView;
  };

  /**
   * ⭐ **把这个 MCP server 注册给这个 agent**（打开工作台 tab 时调）。
   *
   * ⚠️ **注册 ≠ 生效**：只记「这个 agent 拥有它」，
   * 真正装工具发生在**下一个 turn 开始**。
   *
   * 为什么不在打开时就装：`tools` 数组在 hashed request prefix 最前面，
   * turn 中间改它 ⇒ **整个 prompt cache 全废**。
   */
  attachWorkbench: {
    args: { agentId: string; serverId: string };
    result: void;
  };

  /**
   * ⭐ **注销**（关掉工作台 tab 时调）。
   *
   * 返回「本来有没有」—— 靠它区分「真关掉了」和「本来就没开」。
   * 不返回的话，关一个没开的 tab 也显示成功，出问题查不出来。
   */
  detachWorkbench: {
    args: { agentId: string; serverId: string };
    result: boolean;
  };

  /** 这个 agent 现在注册了哪些 MCP server（诊断用） */
  registeredServers: {
    args: { agentId: string };
    result: string[];
  };

  // ============ ⭐ MCP 订阅源 + hub 缓存（#355 P2 —— 落盘 + IPC）============
  //
  // ## 为什么这三条在 Rust（不是前端一把梭）
  //
  // 前端**能**拉 registry（CORS 实测全开，2026-11-10），但**存不住**：
  // `localStorage` 会绕过 `LEGION_HOME` 隔离（破坏性测试换个数据根，它不跟着走，
  // 是 `preferences` 从 localStorage 搬家的同一个理由）。
  // 而且缓存里可能含内网地址 ⇒ 该跟用户数据一起住 `~/.legion`。
  //
  // ⚠️ **命令名为什么不用 `mcp.registries.list` 这种带点的写法**：
  // `tauri-adapter` 的 `toSnake()` 只处理大小写，点号会原样透传给 Tauri，
  // 而 Rust 函数名里不可能有点 ⇒ 真环境报 `Command not found`
  // （这正是快通道永远发现不了的那类错）。照仓库既有习惯用 camelCase。

  /**
   * 读订阅源列表。
   *
   * ⚠️ **文件不存在返回默认的内置源**（精选 = dgc 自营 registry），不是空数组 ——
   * 「没配过」和「用户删光了」是两件事，后者的空列表必须原样尊重
   * （否则每次启动都把用户删掉的源又冒出来）。
   */
  listMcpRegistries: {
    args: Record<string, never>;
    result: RegistryInfo[];
  };

  /**
   * 整份覆盖写订阅源（订阅视图保存）。
   *
   * ⚠️ 整份覆盖而不是逐条 CRUD：源列表是**一张短清单**（实测个位数），
   * 整份写的冲突面比「加一条/删一条/改一条四条命令」小得多 ——
   * 后者每次都要处理"改到一半"的中间态。
   */
  saveMcpRegistries: {
    args: { registries: RegistryInfo[] };
    result: void;
  };

  /**
   * 读一个源的 hub 缓存。
   *
   * ⚠️ `null` = **没拉过**（不是"拉到空的"）。空数组是「拉过了，源里没东西」——
   * 混成 `[]` 会让界面显示「这个源里 0 个可装的」，而真相是「你还没拉过」。
   */
  getMcpHubCache: {
    args: { sourceId: string };
    result: HubCacheInfo | null;
  };

  /**
   * ⭐ **记一次拉取结果**（#473 / S4）—— 成功写时间、失败写原因。
   *
   * ## 为什么必须有它
   *
   * `RegistryInfo.lastFetchedAt` 之前**没人写** ⇒ 订阅页永远显示「还没拉过」。
   * 那个字段写在契约里，注释说「每次拉取成功都要更新」—— 但实现从来没做。
   *
   * ## ⚠️ 为什么不让前端整份存回去
   *
   * `registries.toml` 是一份整文件。前端拿它渲染 → 去拉网络（几秒）→ 
   * 回来整份写回，中间别人改了别的源就被覆盖了。
   * 这条命令在 Rust 侧**一次调用里读-改-写**，窗口小得多。
   *
   * ## 两种结果都记
   *
   * - `ok: true` ⇒ 记时间，**清掉**旧错误（拉成功了，旧错误不再是当前状态）
   * - `ok: false` ⇒ 只记 `error`，**不动**时间（「上次成功是什么时候」是独立信息）
   */
  markMcpRegistryFetched: {
    args: { sourceId: string; ok: boolean; error?: string };
    result: void;
  };

  // ============ ⭐ Todo（「我的待办」—— 平台模块第一个真实现）============
  //
  // ## 形状跟 core 一一对应
  //
  // Rust 侧 `legion_core::todo` 里每个函数就是这里的一条命令，**只转发不判断**。
  //
  // ## ⭐⭐ 条目只有**一个**读入口
  //
  // 2026-10-19 定（Redmine 模型）：**`todo_item` 是唯一实体，视图只是「一次 query」**。
  //
  // - 「任务 / 重要 / 计划内 / 已分配」= 一组预置条件
  // - 「某个列表」= 条件 `listId = X`
  //
  // 两者结构上完全等价 ⇒ 共用 `queryTodoItems`，**没有 `listTodoSmart` / `listTodoItems` 之分**。
  // （曾经是两条，结果 where 逻辑抄两遍然后漂移：`all` 漏了 `doing`。）
  //
  // ⇒ 加一个「今天到期」视图 = 前端拼一个新的 `TodoQuery`，**Rust 一行都不用动**。
  /**
   * 左树的全量数据：所有组 + 所有列表（列表带未完成计数）。
   *
   * ⚠️ 一次取回而不是两条命令 —— 它们总是一起画在同一棵树里，
   * 分两次会让左树闪一下。
   */
  listTodoTree: {
    args: Record<string, never>;
    result: { groups: TodoGroup[]; lists: TodoList[] };
  };
  /**
   * ⭐ **查条目 —— 唯一的读入口**。智能视图和列表视图都走它。
   *
   * ⚠️ 没有单独的 `listTodoBoard`（2026-10-18 删）：看板不过是同一批 items
   * 换一种画法，多一条命令等于把同一份查询写两遍。
   */
  queryTodoItems: {
    args: { query: TodoQuery };
    result: TodoItem[];
  };
  createTodoGroup: { args: { name: string }; result: TodoGroup };
  /**
   * 给列表改名。`false` = 没改（空名字 / id 不存在）——
   * ⚠️ 空名字**不写库**：那会造出一条左树里认不出的空白行。
   */
  renameTodoList: { args: { id: string; name: string }; result: boolean };
  /** 给组改名。同上。 */
  renameTodoGroup: { args: { id: string; name: string }; result: boolean };
  /**
   * 把列表移到某个组；`groupId = null` ⇒ **变成孤儿列表**。
   *
   * ⚠️ 「不改归属」不需要表达 —— **不调这条命令**就是不改。
   * 所以这里没有三态，`groupId` 只回答「进哪组 / 变孤儿」。
   */
  moveTodoList: { args: { id: string; groupId: string | null }; result: boolean };
  createTodoList: {
    args: { name: string; groupId?: string };
    result: TodoList;
  };
  /** 新建条目（`createdBy` 由壳填：`'user'` 或 `'agent:<name>'`）。 */
  createTodoItem: { args: { input: TodoItemInput }; result: TodoItem };
  /** 改条目 —— **只带要改的字段**（`undefined` = 不改）。 */
  updateTodoItem: {
    args: { id: string; patch: TodoItemPatch };
    result: TodoItem | null;
  };
  /**
   * 删条目 —— **软删**（状态置 `cancelled`，数据一行不丢，可改回来）。
   *
   * ⚠️ 返回**三态**不是 `boolean`：`notFound`（本来就没这条）和
   * `notOwner`（是别人建的）必须能分开看 —— 合成一个 `false`
   * 就成了静默失效。
   *
   * 界面（人）永远走全权分支，`notOwner` 不会出现；它存在是因为
   * 同一个仓储函数也被 `legion_todo_delete` 那个工具调。
   */
  deleteTodoItem: { args: { id: string }; result: DeleteTodoOutcome };
  /**
   * 删列表 = ⭐ **扔进废纸篓**（不是物理删除，数据一行不丢）。
   *
   * 语义实现上就是 `moveTodoList(id, "trash")` —— 废纸篓是个 well-known 分组。
   * item 的 `listId` 不变，只是 `queryTodoItems` 不再返回它们。
   */
  deleteTodoList: { args: { id: string }; result: boolean };
  /** 从废纸篓恢复到「未分组」。 */
  restoreTodoList: { args: { id: string }; result: boolean };
  /** 删组 = 组里列表全部变「未分组」，组本身消失（MS To Do 的做法）。 */
  deleteTodoGroup: { args: { id: string }; result: boolean };

  // ============ ⭐ 部门白板（board —— P1 后端 #1747 / P3 前端 #1749）============
  //
  // 一块板 = 一个部门（section）：章程（永远一份）+ 公告 + propose 流 + reply。
  // 作者不由前端传（壳写死 user）；agent 走 `legion_board_*` 工具（P2）。
  /** 全部部门（侧栏「部门白板」组的数据源）。 */
  boardListSections: { args: Record<string, never>; result: SectionView[] };
  /** 建部门：名字 + 勾选的成员 + 可选领队。一 agent 一部门（V9）。 */
  boardCreateSection: {
    args: { name: string; members: string[]; leadId?: string };
    result: SectionView;
  };
  boardRenameSection: { args: { id: string; name: string }; result: boolean };
  /** 改部门：名称 + 成员 + 领队（一个事务）。 */
  boardUpdateSection: {
    args: { id: string; name: string; members: string[]; leadId: string | null };
    result: SectionView;
  };
  /** 解散部门 —— 硬删（部门 + 成员 + 水位 + 该部门全部帖子；todo 列表/条目不动）。 */
  boardDeleteSection: { args: { id: string }; result: boolean };
  boardAddMember: { args: { sectionId: string; agentId: string }; result: SectionView };
  boardRemoveMember: { args: { sectionId: string; agentId: string }; result: boolean };
  /** 设 / 清领队（`leadId: null` ⇒ 清空）。 */
  boardSetLead: {
    args: { sectionId: string; leadId: string | null };
    result: SectionView;
  };
  /** 一块板的全部内容（charters / notices = 当前版；proposes 最新在上）。 */
  boardGetBoard: { args: { sectionId: string }; result: BoardView };
  /** 一条帖全文 + 回复（别的部门的 id ⇒ `null`，V10）。 */
  boardReadPost: { args: { sectionId: string; postId: string }; result: Thread | null };
  /** 发一条帖（charter / notice / propose）。改版带 `input.supersedes`。 */
  boardCreatePost: { args: { input: BoardPostInput }; result: BoardPost };
  /** 回一条顶层帖（任何顶层帖都能回；回复不能当父帖）。 */
  boardReply: { args: { sectionId: string; postId: string; body: string }; result: BoardPost };
  /**
   * 拍板：accepted 自动建一条 pending 待办（`outcome` 可选自由文本）；rejected 必带 reason；
   * withdrawn 可空。⭐ P5：拍板落成一条回复 —— `label` 是前缀标签（i18n：采纳/驳回/撤回）。
   */
  boardDecide: {
    args: {
      sectionId: string;
      postId: string;
      state: PostState;
      outcome?: string;
      reason?: string;
      label: string;
    };
    result: BoardPost;
  };
  /** 改一条公告 —— 版本 +1；叫醒改正文 `@`（只叫醒新加进去的那些）。 */
  boardEditNotice: {
    args: { sectionId: string; postId: string; input: NoticeEditInput };
    result: BoardPost;
  };
  /** 硬删一条公告（没有废纸篓）。 */
  boardDeleteNotice: {
    args: { sectionId: string; postId: string };
    result: boolean;
  };
  /** 硬删一条 propose（连同它的回复；自动建的待办不动）。 */
  boardDeletePropose: {
    args: { sectionId: string; postId: string };
    result: boolean;
  };

  // ============ ⭐ 闹钟（schedule —— 平台模块）============
  //
  // ## ⚠️ 跟 todo 的两处不同
  //
  // 1. **时间一律 epoch 秒（number）**，不是 RFC3339 串 —— 见 `lib/schedule/model.ts`。
  // 2. **「哪一天」由后端切**：`scheduleBoard` 返回的 `days[]` 每格自带
  //    `startAt` / `endAt`。前端**不许**自己 `startAt + 86400`
  //    （跨夏令时那天是 23/25 小时，一年后歪出去一整天，而且不报错）。
  /**
   * ⭐ **面板要的整块数据**：闹钟 + 按本地日切好的点阵。
   *
   * `range` 只认三个值（定死，不做日/周/月/年四视图）。
   * `agentId` 不传 = 全部泳道。
   */
  scheduleBoard: {
    args: { agentId?: string; range: ScheduleRange };
    result: ScheduleBoard;
  };
  /** 只取闹钟（不切天）—— 给「设置列表 / 点名找一条」用，省掉逐日展开的算术。 */
  listScheduleAlarms: {
    args: { agentId?: string };
    result: { alarms: Alarm[]; skipped: { id: string; error: string }[] };
  };
  /** 一条的详情。`null` = 不存在（可能刚被别处删了，不是错误）。 */
  getScheduleAlarm: { args: { id: string }; result: Alarm | null };
  /**
   * 建一条。`createdBy` 由**壳**填成 `'user'`（界面这条路的调用方只能是 webview），
   * 不接受前端传 —— 那等于能冒名建，而 `NotOwner` 那道闸就建立在 `createdBy` 上。
   */
  createScheduleAlarm: { args: { input: AlarmInputPayload }; result: Alarm };
  /**
   * 改一条 —— **只带要改的字段**（`undefined` = 不改）。
   *
   * ⚠️ 返回**三态**不是 `boolean`：`notFound`（本来就没这条）和
   * `notOwner`（是别人建的）必须能分开看。
   */
  updateScheduleAlarm: {
    args: { id: string; patch: AlarmPatchInput };
    result: WriteOutcome;
  };
  /** 删一条（物理删 —— 闹钟没有回收站）。三态同上。 */
  deleteScheduleAlarm: { args: { id: string }; result: WriteOutcome };
  /**
   * ⭐ 开 / 关那条开关。
   *
   * 单独一条而不是让人传 `patch { enabled }`：这是**最高频**的动作，
   * 而 patch 是全字段可选 —— 前端很容易把整个对象传回来（含列表里读到的旧值）
   * ⇒ 一开一关就把别处刚改的 prompt 覆写成旧值。
   */
  setScheduleAlarmEnabled: {
    args: { id: string; enabled: boolean };
    result: WriteOutcome;
  };

  /** ⭐ 读 todo 自动通知的总开关（省 token 那道）。true = 会发唤醒信。 */
  // ============ ⭐ 「你的消息」（#1467 用户通知中心）============
  //
  // user@legion.local 的已投递信 —— 只读。地址写死在后端（前端传不了别人的），
  // 返回按时间倒序。第 4 条 dgc 云端公告暂不做，但 UserMessage.channel 已留接口。
  userMessages: { args: { limit?: number }; result: UserInboxMessage[] };
  /**
   * ⭐ 一封信的**全文**（#1467 后续）—— 点开卡片时按 id 再取。
   *
   * 列表只带 `snippet`（限长）；全文按需另调，不把正文塞进列表 payload。
   * 视野跟列表**一模一样**（后端只认投给 user 的 `delivered`）。
   * `null` = 不在收件箱里了（没这封信 / 还没投递 / 不是给用户的）—— **不是错误**。
   */
  userMessageDetail: { args: { messageId: string }; result: UserInboxDetail | null };
  /**
   * ⭐ **回一封信**（2026-12-26）—— 以保留地址 `user@legion.local` 的名义回给原信发件人。
   *
   * - `messageId` = 收件箱里那封原信（后端只认投给 user 的 `delivered` ——
   *   跟列表 / 详情同一视野；不在收件箱里 ⇒ error）
   * - `body` = 用户敲的正文（markdown 原样）
   * - 收件人由后端按**原信 `from`** 定（前端传不了）；`in_reply_to` 挂原信（归同一串）；
   *   `expects_reply=false`（用户回一句，不欠对方再回）
   * - 返回 `{ messageId, threadId }` —— 新回信自己的 id 与所在串
   */
  userMessageReply: {
    args: { messageId: string; body: string };
    result: { messageId: string; threadId: string };
  };

  getTodoNotifyEnabled: { args: Record<string, never>; result: boolean };
  /** ⭐ 开 / 关 todo 自动通知。全局开关，用户和 agent 两条写入路都读它。 */
  setTodoNotifyEnabled: { args: { enabled: boolean }; result: void };
  /**
   * ⭐ **用户主动摇铃：叫这条 todo 的 assignee 来看**（#1474，详情面板铃铛）。
   *
   * 跟总开关无关 —— 用户显式点的动作不该被「关自动通知」吞掉。
   * 后端按 id 取 item 再发信；未指派 / 非 agent / 不在册都会返回 error。
   * 只通知 assignee，不通知 author；不抄 notes 正文（渐进式披露）。
   */
  ringTodoBell: { args: { id: string }; result: void };

  // ============ ⭐ 日志（崩溃留痕）============

  /**
   * 前端日志入口 —— **前端不自己写文件，交给 Rust 单点写**。
   *
   * ## 为什么不让前端直接写
   *
   * | 前端写 | Rust 单点写 |
   * |---|---|
   * | 两个写入者 ⇒ 行会交错 | 只有一个人写 |
   * | 两个时钟 ⇒ 时间轴对不上 | `ts` 由 Rust 统一打 |
   * | 浏览器里没有 fs | —— |
   *
   * ## ⚠️ `msg` 必须是**字符串**
   *
   * `Error` 对象的 `message` / `stack` 是**不可枚举属性**，JSON 序列化会直接丢掉
   * （实测：`JSON.stringify(new Error('x'))` → `"{}"`）。
   * ⇒ 调用方必须先用 `formatError()` 展开（见 `lib/logger/index.ts`）。
   *
   * ⚠️ 日志写失败**不会**让这条命令报错 —— 记日志不该把业务搞挂。
   */
  logWrite: {
    args: {
      level: "error" | "warn" | "info" | "debug" | "trace";
      msg: string;
      fields?: Record<string, unknown>;
    };
    result: void;
  };
  /** 当前会话 id（Rust 生成，`pid-时间戳`）—— 崩溃检测靠它串起 start/end。 */
  logSessionId: { args: Record<string, never>; result: string };
  /** 日志目录（设置界面「打开日志目录」用）。 */
  logDir: { args: Record<string, never>; result: string };
  /**
   * ⭐ 条目**单独**进废纸篓（v7）：打 `trashed_at`，不动 status。
   *
   * 跟 `deleteTodoItem`（status 翻 `cancelled`）是**两件事**：
   * 「不做了」是 status，「扔掉了」是废纸篓。这里只给 done 条目用。
   * 返回 `false` = 已经扔过 / 没这条。
   */
  trashTodoItem: { args: { id: string }; result: boolean };
  /**
   * 把某个桶里单独进废纸篓的条目放出来（清 `trashed_at`）。
   * `listId = null` ⇒ 「未归类」桶（无列表的孤儿条目）。
   *
   * ⚠️ 列表桶（`bucket.listInTrash`）**不走这条** —— 走 `restoreTodoList`。
   */
  restoreTodoItems: { args: { listId: string | null }; result: number };
  /**
   * 废纸篓里的**桶**（v7）：被扔掉的列表 + 被单独扔掉的条目（含「未归类」）。
   *
   * 正常读路径（`queryTodoItems`）把两种废纸篓都挡在外面；这里是它们的唯一入口。
   */
  trashTodoBuckets: { args: Record<string, never>; result: TodoTrashBucket[] };
  /**
   * 清空废纸篓 = **软删除**：只标记 `deleted_at`（列表 + 条目），一行都不删。
   *
   * 返回标了多少样（列表 + 条目，用于反馈）。
   */
  emptyTodoTrash: { args: Record<string, never>; result: number };

  // ============ ⭐ 后台任务（issue #571）============
  //
  // ## 为什么现在才出现
  //
  // `legion-core::processes` 从 #495 阶段 ① 就在了，但它只有 **agent 工具**
  // 三个消费者（`process_list` / `process_output` / `process_stop`）。
  // UI 一直没有入口 —— `invoke_handler` 里一条 `process_*` 都没有。
  //
  // ## ⚠️ 只有三条，而且各管一件事
  //
  // | 命令 | 何时调 | 拷贝量 |
  // |---|---|---|
  // | `listProcesses` | 面板开着，每 1 秒 | 只有行，**不带输出** |
  // | `processTail` | 用户点了某一行的展开 | tail（≤ 2000 字） |
  // | `stopProcess` | 用户点了「停止」 | 一行 |
  //
  // **不要反过来**（列表就带 tail）—— 那是每秒给 N 个进程各克隆一次缓冲。

  /**
   * 列出**还活着的**后台任务（已结束的不管 —— 表里留着但 UI 不看）。
   *
   * ⚠️ `agent` 传了就只看那个 agent 起的（**UI 的默认用法**：
   * 每个聊天只显示当前 agent 的任务）；不传/`null` = 全部（诊断用）。
   */
  listProcesses: {
    args: { agent?: string | null };
    result: LiveProcess[];
  };

  /**
   * 只要某个任务的**尾巴**（展开一行时调）。
   *
   * ## ⚠️ 返回 `null` 不是错误
   *
   * 「没这个 id」= 它已经被 reap 掉了（表有上限）。
   * 界面该显示「任务已经不在了」，不是报错弹窗。
   */
  processTail: {
    args: { id: string };
    result: ProcessTail | null;
  };

  /**
   * 停掉一个后台任务（kill 整棵树 + wait）。
   *
   * ## ⚠️ 三个事实
   *
   * 1. 返回 `null` = 没这个 id（「刚好已经跑完」是正常竞态，不是错误）
   * 2. 停完那一行会从 `listProcesses` 里消失（列表只给活的）
   * 3. **agent 会收到通知** —— `ProcessNotice`：「【后台命令结束】xxx —— 已停止」。
   *    所以人工 kill 不是静默的，agent 能重跑。这也是「不做二次确认」的依据。
   */
  stopProcess: {
    args: { id: string };
    result: ProcessRow | null;
  };

  /**
   * ⭐ 列出**活跃看门狗**（issue #221）—— 跟 `watchdog::list()` 对齐。
   *
   * ## ⚠️ 它跟 `listProcesses` 是两条独立的流
   *
   * 看门狗在独立 registry（`WATCHDOG_REGISTRY`），**不在进程表**。
   * UI 的 store 把这两条流合流成同一个面板的两组；后端一个字都不用动。
   *
   * 返回的 item 五个字段（tag / command / intervalSecs / runningForSecs / agent）
   * —— 看门狗没有 pid / cwd / 累积输出，别拿 `ProcessRow` 的形状套它。
   * `agent` 是发起者，侧栏 avatar 环按它过滤（watchdog 活跃时点亮自己的头像）。
   *
   * `agent` 传了就只看那个 agent 起的。真实现按 `watchdog::list_rows_for_ipc(agent)`
   * 过滤；`null` = 全量（侧栏那道环用这条）。mock 返回带不同 agent 的夹具。
   */
  listWatchdogs: {
    args: { agent?: string | null };
    result: WatchdogRow[];
  };

  /**
   * 停掉一个看门狗（按 **tag**，不是 id）—— `watchdog::stop(tag)`。
   *
   * ⚠️ 跟 `stopProcess` 的区别：那个按 `proc_` id 杀进程树，这个按 tag
   * 置取消位 + 停轮询线程。store 用 `wdg:` 前缀区分该调哪条。
   *
   * `null` = 没这个 tag（正常竞态，跟 `stopProcess` 同语义）。
   */
  stopWatchdog: {
    args: { tag: string };
    result: WatchdogRow | null;
  };

  /**
   * ⭐ **平台现在卖哪些模型**（#612 的 Rust 侧 / #619 的前端）。
   *
   * ## ⚠️ 它**默认不打网络**（2026-11-17 改）
   *
   * Rust 侧先读落盘缓存（`available-models.json`），只有「确实没有」才拉一次。
   * 所以它可以**在启动时就调** —— 那正是「点开菜单立刻有数据」的前提。
   *
   * ## ⚠️ `force: true` 才真的打网络（15s 超时）
   *
   * 用在两处：用户点「刷新」、以及缓存坏了要重拉。
   * 别在渲染里调它 —— 那会变成「打开菜单等 15 秒」。
   */
  listModels: {
    args: { force?: boolean };
    result: ModelChoices;
  };

  /**
   * ⭐ **改某个 agent 用哪个模型 / provider / 思考强度**（#612 / #619）。
   *
   * ## ⚠️ 三个 `null` 的含义都不一样，别合并成一个「清空」
   *
   * | 传 | 结果 |
   * |---|---|
   * | `model: null` | 回**平台默认**（不是「设成 null」这个值）|
   * | `provider: null` | 同上 |
   * | `effort: null` | 不传 `reasoning_effort`，让**上游**用它的默认档 |
   * | `effort: "不认识的词"` | ⚠️ `ok: false` + 明确报错（不会静默忽略）|
   *
   * ## ⚠️ 返回值里的 `applied` 是**磁盘真相**，用它刷新界面
   *
   * 别用自己刚传的那个 —— 两者不一致时（trim 过 / 被拒过）以 `applied` 为准。
   * 这是「界面显示的和实际用的不是一回事」唯一的结构性防线。
   */
  setAgentModel: {
    args: {
      agentId: string;
      model: string | null;
      provider: string | null;
      effort: ModelEffortValue | null;
    };
    result: SetModelResult;
  };

  // ── ⭐ `/` 技能补全（#4 阶段 2）──

  /**
   * 这台机器上有哪些 skill —— 输入框打 `/` 弹出的面板用它填候选。
   *
   * # ⚠️ 数据源跟**感知块同一份**
   *
   * 走 Rust 的 `FsSkillSource`（`legion-core/src/sensing.rs`）—— 跟 prompt 里
   * 那份 skill 清单是**同一个实现**。
   *
   * ⚠️ 前端**不许**自己扫目录，壳也不许再写第二个扫描器。两份扫描器的典型下场是
   * 「面板里有、agent 那边没有」（或反过来）—— 用户看到的「agent 能用的技能」
   * 跟实际情况不一致，**而没有任何报错**。
   *
   * # ⚠️ 为什么带 `path`
   *
   * 选中一条后要把它的 `SKILL.md` **绝对路径插进输入框**（会渲染成附件卡）。
   * 前端拼不出这个路径：它不知道技能根，也不应该知道。
   *
   * # ⚠️ 空清单**不是错误**
   *
   * 新机器一本都没装 ⇒ `skills: []` + 根照给。界面该显示「一本都没有」
   * （并告诉用户目录在哪），**别显示成加载失败**。
   */
  listSkills: {
    args: Record<string, never>;
    result: SkillCatalog;
  };

  // ── ⭐ 模型供应商（BYOK）—— 设置页那一节（#614） ──

  /**
   * ⭐ **列出用户自己配的 provider** —— `~/.legion/providers.toml`。
   *
   * # ⚠️ 平台那条（`dgc`）**不在返回里**
   *
   * 煊 2026-11-20：「平台 dgc 的就不用显示上去了，那个是内置的隐藏的」
   *
   * # ⚠️ 三种状态要分开处理
   *
   * | 情况 | 返回 |
   * |---|---|
   * | 文件不存在 | `providers: []`（**一条都没配**，正常的首次状态）|
   * | 文件存在但删光了 | 同上 |
   * | 文件坏了 / 读不了 | **reject**（不要吞成空列表 —— 那会让人以为配置丢了）|
   *
   * ⚠️ 前两种在界面上是一样的（都是空态）—— 因为对用户而言确实没区别。
   * 但没有第三种。
   */
  listProviders: {
    args: Record<string, never>;
    result: ProvidersView;
  };

  /**
   * ⭐ **新增 / 修改一条 provider**。
   *
   * # ⚠️⚠️ 保存后**不用重启**（#614 原文写着「必须重启」，已经过期）
   *
   * agent 拿到的 `base_url` 永远是 `127.0.0.1:<port>/v1`；真上游活在
   * router 内部那张表里，而 `sync_providers()` 是**整表替换**。
   * ⇒ 写完立刻调一次，**本次进程内就生效**。
   *
   * # ⚠️ `notice` 不是错误
   *
   * 文件已经写对了。它是「你这次改的东西现在能不能发出去」——
   * 比如保存了一条 key 没填对的，就说「还发不出去」。
   *
   * # ⚠️ 返回的是**新视图**
   *
   * 前端拿它直接刷新界面，**别**再调一次 `listProviders`（
   * 两次调用之间文件可能又变了，那就是「界面和实际不是一回事」）。
   */
  saveProvider: {
    args: { draft: ProviderDraft };
    result: ProviderSaveOutcome;
  };

  /**
   * ⭐ **删一条 provider**。
   *
   * # ⚠️⚠️ 它**不删 `secrets/` 里的文件**（煊 2026-11-20 拍）
   *
   * 两条理由：
   *
   * 1. `secrets` 模块里**没有 delete** —— 为一个不可撤销的动作专门开一个 API
   *    不划算；
   * 2. 更要紧的：`secrets/` 是 **MCP 与 provider 共用**的同一层名字空间。
   *    删 provider 顺手删掉 secret，会连带打掉一个同名 MCP server 的凭据，
   *    而且**不报错** —— 下次连接时才「read 不到」。
   *
   * ⇒ 界面上的删除确认弹窗要把这句话说出来，别让用户以为 key 也被清了。
   */
  deleteProvider: {
    args: { id: string };
    result: ProviderSaveOutcome;
  };

  /**
   * ⭐ **测试连接** —— 打一次那个网关的 `/v1/models`。
   *
   * # ⚠️⚠️ 结果**不落盘**（煊 2026-11-20）
   *
   * > 「这个结果是以前的，不代表之后。而且这个测试跟邮箱测试连接、数据库工具
   * >  测试数据库连接是一样的作用。仅仅当时 test 一下。」
   *
   * ⇒ 跟邮箱测连接、数据库工具测连接是同一类东西：给你一个**当下**的判断。
   * 界面上不要把它变成「上次测通了」那种常驻绿勾。
   *
   * # key 从哪来
   *
   * 1. 草稿里填了 ⇒ 用草稿的（用户在试一个新 key，还没保存）
   * 2. 草稿留空 ⇒ 用**已保存的**（编辑态里「不改 key 只改地址」也要能测）
   *
   * ⇒ 所以编辑一个已存在的 provider 时，测试不需要用户重新贴 key。
   */
  testProvider: {
    args: { draft: ProviderDraft };
    result: ProviderTestOutcome;
  };

  // ⭐ 自更新（#700 S4b）—— 五条：查 / 下 / 装 / 丢 / 重启

  /**
   * **检查更新**。
   *
   * ⚠️ 返回**永远**是 `UpdateStatus`（不是 `Promise` reject）：
   * 每一种结局都是一个显式变体，`switch` 必须穷举。
   * 用 `Result::Err` 反而更差 —— 一个 `catch` 就把三种失败原因吞成一种。
   *
   * 节流（24h）**不在这一层做** —— 这是「现在查一次」，定时决策在调用方。
   */
  updateCheck: {
    args: Record<string, never>;
    result: UpdateStatus;
  };

  /**
   * **下载**已经检查出来的那个版本（下完**已经验过签名**）。
   *
   * `expectedVersion` = 用户在界面上看到的那一版。跟后端存的不是同一个
   * ⇒ 拒。防的是「看着 0.6.2 的公告点下载、中途线上发了 0.6.3」。
   *
   * 进度走事件 `UPDATE_PROGRESS_EVENT`，不从返回值里给。
   */
  updateDownload: {
    args: { expectedVersion: string };
    result: UpdateStatus;
  };

  /**
   * **安装**（包必须已经下载）。
   *
   * ## ⚠️ Windows 上这个 Promise **不会 resolve**
   *
   * 插件拉起 msi 安装器之后直接 `std::process::exit(0)`。
   * 所以：这个调用之后**连接断掉是正常的**，不是超时失败。
   * 调用方不要把「没 resolve」当成错误去提示用户。
   */
  updateInstall: {
    args: { expectedVersion: string };
    result: UpdateStatus;
  };

  /** 丢掉手上的更新（用户点「以后再说」）—— 把下载的几十 MB 还回去。 */
  updateDiscard: {
    args: Record<string, never>;
    result: void;
  };

  /**
   * 重启到新版本（macOS / Linux 装完必须重启）。
   *
   * ⚠️ Windows 装完进程已经退了，这条到不了；新版由安装器自己拉起。
   */
  updateRelaunch: {
    args: Record<string, never>;
    result: void;
  };

  /**
   * ⭐ **webhook 接收端点**（#1534）—— 读当前状态（配置 + 在不在听）。
   *
   * 它是个**独立 listener**（不是 `local_server`）：绑的是设置里写的那张网卡，
   * 默认只绑 `127.0.0.1`。`running=false` 时 `url` / `address` 是 `null`。
   */
  webhookStatus: {
    args: Record<string, never>;
    result: WebhookStatus;
  };

  /**
   * ⭐ **存 webhook 配置并生效**（#1534）。
   *
   * 校验不过 ⇒ Promise reject（**一个字不写**）。
   * 存盘成功但 listener 起不来（端口被占 / 这张网卡现在没有这个 IP）
   * ⇒ **resolve**，原因在 `status.lastError`。
   */
  webhookSave: {
    args: { config: WebhookConfigView };
    result: WebhookStatus;
  };

  /**
   * ⭐ **轮换 webhook token**（#1534）—— 生成只有后端一处，前端不自己造。
   *
   * ⚠️ 轮换之后**得去 Gitea 把授权标头里的旧 token 换掉**（界面要给这句）。
   */
  webhookRotateToken: {
    args: Record<string, never>;
    result: WebhookStatus;
  };

  /**
   * ⭐ **取走攒着的 `legion://` 深链**（2026-12-22）。
   *
   * Rust 侧 `DeepLinkQueue` 是 drain-once（调一次返回并清空）。
   * 前端在 `listen("deeplink:changed")` 之后调一次 —— 冷启动那条 URL 就在里面。
   *
   * ⚠️ 返回的是**原始 URL 字符串**；解析/路由在 `lib/deeplink/parse.ts`（纯函数、有单测）。
   * ⚠️ 链接只能**预填安装对话框**，绝不自动提交（见 `openInstallFromLink`）。
   */
  deepLinkTake: {
    args: Record<string, never>;
    result: string[];
  };
}

// ---------- 事件流 ----------

/**
 * 一轮对话的流式事件。
 * 用 discriminated union 而不是「一个大对象带可选字段」——
 * 这样 TS 能在 switch 里精确收窄，漏处理一种 case 编译期就报错。
 */
/**
 * 从 Rust 推给前端的流式事件。
 *
 * # 为什么叫 `turnId` 而不是 `messageId`
 *
 * 上游 `AgentEvent` 里根本没有 "message" 这一层 —— 它是
 * `TurnStart` ⊃ `IterStart` ⊃ `ToolStart/ToolComplete`。
 * 之前 legion 叫 `messageId`，实际装的是 `turn_id`
 * （`host.rs:143` 的 `mid(turn_id)`）—— **名字骗人**，
 * 于是「一个 turn = 一个消息」这个错误结构就顺着名字长了出来。
 * 现在结构与上游对齐：turn ⊃ iter ⊃ part。
 *
 * # ⚠️ 为什么每个事件都带 `iter`
 *
 * 上游的 `ToolStart` / `ToolComplete` **不带 iter**（只有 `turn_id` + `call_id`），
 * 而 `DeltaSink::on_content/on_reasoning` **连 turn_id 都没有** —— 那是另一条通道。
 *
 * ⇒ 「这个事件属于哪次迭代」上游不告诉我们，**只能由 Emitter 打标**：
 *   `IterStart` 时记下 `(turn_id, iter)`，出站事件附上。
 *   这是适配器该干的活（翻译，不决策）。
 */
type AgentStreamPayload =
  /**
   * 一轮开始 —— 对应上游 `TurnStart`
   *
   * ⚠️ `at` 上游**不发**，是前端 `enrich()` 补的（跟 `toolCall.startedAt` 同一条路）。
   *
   * ⚠️ 它跟 enrich 里那个 `turnStartedAt`（`performance.now()`）**不是同一个东西**：
   *    那个是单调时钟，只用来算耗时；这个是 **ISO 墙钟**，用来定「这是哪一天」。
   *    算耗时不能用墙钟（系统改时间会算出负数），定日期不能用单调时钟（它没有日历含义）。
   */
  | { type: "turnStart"; turnId: string; at?: string }
  /** 一次迭代开始 —— 对应上游 `IterStart`。**`iter` 从 1 开始** */
  | { type: "iterStart"; turnId: string; iter: number }
  /** 正文增量 —— 对应 `DeltaSink::on_content`（Emitter 补的 turnId/iter） */
  | { type: "delta"; turnId: string; iter: number; text: string }
  /**
   * 思维链增量 —— 对应 `DeltaSink::on_reasoning`。
   *
   * ⚠️ **单独一个变体，不塞进 `delta` 加个 `kind` 字段** —— 两者渲染完全不同
   * （正文黑、思考灰斜体折叠），而且它们的关系是**并列**不是「主+附」：
   * LLM 完全可能只思考不回答（那是常态）。加了 `kind` 反而诱导人写成
   * 「thinking 是 text 的属性」，那样「只有 thinking 没有正文」就表达不出来。
   */
  | { type: "thinkingDelta"; turnId: string; iter: number; text: string }
  /**
   * 工具开始执行 —— 对应 `ToolStart`。
   *
   * `callId` **必须**带上 —— 它是 `tool_result` 配对的唯一依据（同 `ToolPart.callId`）。
   * `name` 只用来显示，不参与配对。
   */
  | {
      type: "toolCall";
      turnId: string;
      iter: number;
      callId: string;
      name: string;
      args: string;
      /**
       * ⭐ **这个工具什么时候开始跑的**（#583）—— `performance.now()` 基准。
       *
       * ## ⚠️⚠️ 这个字段上游（Rust）**不发**，是前端 `enrich()` 补的
       *
       * 跟 `turnStart` / `done` 那条链同一个模式：`ides-core` 的 `ToolStart`
       * 事件只有 `turn_id` / `iter` / `call_id` / `name` / `args`，**没有时间戳**。
       *
       * 为什么不靠上游：要它给就得改 `ides-core`（外部私有仓、pin 住），
       * 而「前端什么时候收到这条事件」本来就是前端知道得最准的事。
       *
       * 缺失（历史消息 / 中途重连）= 不知道起点 ⇒ **不显示数字**，不编 0。
       */
      startedAt?: number;
    }
  /**
   * 工具结束 —— 对应 `ToolComplete`，字段**一一对应，别自己发明**：
   *
   * | 这里 | 上游 |
   * |---|---|
   * | `ok` | `ok`（`false` = 执行失败 / 未知工具 / 被用户中断）|
   * | `elapsedMs` | `elapsed_ms` |
   * | `detail` | `detail`（**短原因**：超时 / 被中断 / 未知工具）|
   * | `result` | `result`（完整返回值，上游**给全不截断**）|
   *
   * ⭐ `elapsedMs` 是**演叙事化呈现要用的真数据** —— 真耗时 180ms 人眼跟不上，
   * 演慢成 2 秒是「演」；但**这个数字是真的**，不能编。
   */
  | {
      type: "toolResult";
      turnId: string;
      iter: number;
      callId: string;
      name: string;
      result: string;
      ok: boolean;
      elapsedMs: number;
      detail?: string;
    }
  /**
   * 一次迭代结束 —— 对应 `IterDone`。**无条件发**（正常 / abort / 出错 / 迭代到顶都发）。
   *
   * ⚠️ `hasMessage === false` 时前端**不该留气泡** —— 那是上游自己说「这条是空的」，
   * 不是让下游去数「字符数 == 0」。**那个补丁是在补 core 没闭环的洞**，现在 core 说清楚了。
   *
   * ⚠️ 但 `has_message = true` **且正文为空**时**不能删** —— 那是「只有思维链」，
   * 删了用户什么都看不见（实测过：只有 reasoning 的 abort 也算 `has_message = true`）。
   */
  | {
      type: "iterDone";
      turnId: string;
      iter: number;
      hasMessage: boolean;
      /** 正常结束时上游给的 `TurnEndReason::Completed` ⇒ 这里**缺席**（不显示任何提示） */
      endReason?: IterEndReason;
    }
  /**
   * 一轮结束 —— 对应上游 `Done`。
   *
   * `elapsedMs` **可选**：由掐表的一方填（Emitter / host 层有 `Instant`），
   * 上游 `Done` 本身**不带耗时**。
   *
   * ⚠️ 缺席是**正常状态**，不是缺失（渲染层「没有就不画」，不给兜底值）：
   * - 老数据 / 那一轮没测到 ⇒ 没有
   * - ⭐ 2026-10-27：历史消息**也有**这个数了（来自 `chat_turn.elapsed_ms`），
   *   不再是「历史一律没有时间信息」。
   */
  | {
      type: "done";
      turnId: string;
      elapsedMs?: number;
      /**
       * 最后一次模型回复怎么停的（截断 / 被拦截才有值）。
       *
       * ⚠️ 缺席 = 正常（说完 / 去调工具），不是「不知道」。
       * 跟 `iterDone.endReason` 是**两个维度**，见 {@link AssistantTurn.lastFinish}。
       */
      lastFinish?: ReplyFinishKind;
      /**
       * ⭐ 本轮 token 用量 + 估算费用（#1593）。
       *
       * ⚠️ 缺席 = 没采到（老数据 / 那一轮没走 router）—— 展示层**不画**。
       */
      usage?: TurnUsage;
    }
  /**
   * 一轮失败 —— 对应上游 `Error`。
   *
   * ⚠️ `elapsedMs` 跟 `done` 同义（2026-11-09 补）：
   * 错误轮次同样该显示「跑了多久」，而且清理起点要跟 `done` 同一条路径
   * （否则 `turnStartedAt` 里那个 key 永远残留）。缺席同样是正常状态。
   */
  | { type: "error"; turnId: string; detail: string; elapsedMs?: number };

/**
 * 从 Rust 推给前端的流式事件 = **归属信息 + 事件本体**。
 *
 * ## ⚠️⚠️ 为什么必须有 `agentId`（2026-11-04 加，issue #156）
 *
 * 事件是**汇聚**出来的：所有 agent 的事件都从同一个 Tauri 事件名
 * `agent:stream` 冒出来（`TauriSink` 里 `app.emit`）。**汇聚点不补归属，
 * 下游就只能猜** —— 而猜错的形态是「t2 的界面里冒出 t1 的消息」。
 *
 * 实测症状（t1 慢通道）：
 *
 * ```text
 * t1 吐到一半 → 切到 t2 → 切回 t1 → 那半截不见了
 * ```
 *
 * 因为前端拿到的 `delta` / `turnStart` **不知道自己属于谁**，
 * 只能无差别地喂给「当前打开的那个会话」。
 *
 * ## 为什么加在**传输层**而不是 `AgentEvent`（core 领域事件）
 *
 * 判据：**归属是「这条事件从谁的出口出来的」，不是「事件内容」**。
 * `TauriSink` 是**每个 agent 一个实例**（`ensure_created` 里建的），
 * 它自己就知道自己是谁 ⇒ 由它在出站那一刻补，core 一行不用改。
 * （同「日志行不用每行写 pid，logger 知道」。）
 *
 * ## ⚠️ 为什么类型上是**可选**
 *
 * 因为 mock / 夹具 / 单测里构造事件不需要身份（它们只有一个 agent 的语境）。
 * **但真链路必须带** —— 硬约束落在 `chatStore` 的唯一入口
 * （缺了**丢弃 + 报错**，绝不「猜它是当前 agent」，那正是串台的来源）。
 */
export type AgentStreamEvent = AgentStreamPayload & {
  /**
   * 这条事件属于哪个 agent。
   *
   * ⚠️ **真链路（`TauriSink`）一定带**；缺了说明契约破了 ——
   * `chatStore` 会丢弃并报错，不会瞎猜。
   */
  agentId?: string;
};

/**
 * 拖拽事件的载荷 —— **Tauri 2 `DragDropEvent` 的投影**（字段全可选）。
 *
 * 为什么三个都 `?`：四个事件各自的形状不同（`leave` 什么都不带）。
 * 写成一个类型而不是四个，是因为**消费方只关心「有没有 paths」和「落点在哪」**，
 * 分四个类型只会让调用处多一层判别。
 */
export type DragDropPayload = {
  /** 拖进来的文件绝对路径（只有 `enter` / `drop` 有） */
  paths?: string[];
  /** 鼠标位置，**物理像素**（只有 `enter` / `over` / `drop` 有） */
  position?: { x: number; y: number };
};

/**
 * 微信扫码登录流里的一条事件（`weixin:login` 的 payload）。
 *
 * ⚠️ **用判别联合而不是一堆可选字段**：`kind` 决定哪些字段存在，
 *    写成 `content?: string` 的话，读 `done` 事件时 TS 也不拦你读 `content` ——
 *    而那个值永远是 `undefined`，症状是「二维码一闪就没了」这种没人查得动的事。
 */
export type WeixinLoginEvent =
  | {
      loginId: string;
      kind: "qr";
      /** 轮询用的一次性 code（**不是凭据**）。 */
      qrcode: string;
      /**
       * 手机要扫的东西。
       *
       * ⚠️⚠️ **是 URL，不是图片内容** —— 上游字段名叫 `qrcode_img_content`，
       * 但里面装的是 `https://liteapp.weixin.qq.com/q/…`。直接 `<img src>` 会
       * 渲染成一片空白（而且不报错）。前端用 `qrcode` 包重新编成图。
       */
      content: string;
    }
  | {
      loginId: string;
      kind: "status";
      /**
       * ⚠️ `applying` = 扫码已经成了、凭据已经落盘，**正在把它跑起来**。
       *
       * 为什么单独一个状态：热生效要先把旧循环 `join` 到底（可能还卡在
       * 一轮 18–45 秒的长轮询上）再起新的。不说的话，用户会看着「登录成功」
       * 发呆十几秒，以为卡死了。
       */
      status:
        | "wait"
        | "scaned"
        | "expired"
        | "bindedRedirect"
        | "needVerifyCode"
        | "applying"
        | "unknown";
      /** `status=unknown` 时上游给的原串 —— 不认识也要能看见。 */
      raw?: string;
    }
  | {
      loginId: string;
      kind: "done";
      agentId: string;
      /** 这个微信的 `ilink_user_id` = 以后来信的 `from_user_id`（**大小写敏感**）。 */
      userId: string | null;
      botId: string | null;
      /**
       * ⚠️ **只在热生效失败时才为 `true`**（2026-11-29 改）。
       *
       * 以前这里恒为 `true`（装配只在进程启动时做一次），UI 就永远要写
       * 「重启才生效」。现在扫完直接热重载 —— 成功的话那句白字根本不该出现。
       *
       * 失败时把 `applyError` 一起显示，不静默退回「你去重启吧」。
       */
      needsRestart: boolean;
      /** `needsRestart` 为 `true` 时，为什么没热成功。 */
      applyError?: string | null;
    }
  | { loginId: string; kind: "error"; message: string }
  | { loginId: string; kind: "cancelled" };

export interface Events {
  "agent:stream": AgentStreamEvent;

  /**
   * ⭐ **点了系统通知，跳到对应 agent**（2026-12-21）。
   *
   * payload 是 agentId 字符串。Rust 侧通知点击回调从 extra 取出 agentId emit 出来
   * （`src-tauri/src/notification_cmds.rs` 的 `GOTO_AGENT_EVENT`），App.svelte 接住，
   * 走跟 `messages/goto-agent` 同一条路（选中 agent + 回聊天）。
   *
   * ⚠️ 事件名两边各写一次：Rust 常量 + 这里。拼错了 Rust 编译不报错、前端收不到（静默）。
   */
  "notification:goto-agent": string;

  /**
   * ⭐ **来了一条 `legion://` 深链**（2026-12-22）。
   *
   * 载荷是 `null` —— 它只是「队列里有东西了，来 `deep_link_take` 取」的信号；
   * Rust 的 `DeepLinkQueue`（drain-once）才是唯一事实源。
   *
   * 事件名两边各写一次：Rust `deeplink::CHANGED_EVENT` + 这里。拼错了前端收不到（静默）。
   */
  "deeplink:changed": null;

  /**
   * ⭐ **下载进度**（#700 S4b）—— `update_download` 期间推，**已节流到 200ms**。
   *
   * ## ⚠️ 为什么走事件而不是返回值
   *
   * 一个 17-60MB 的包要下几十秒。返回值只能在**结束时**给一次 ——
   * 没有事件就只能显示一个不动的转圈，「到底在跑还是卡死了」用户分不清。
   *
   * ## ⚠️ 事件名是**两边各写一次的字符串**
   *
   * 它不在任何 schema 里。Rust 侧 `update_cmds::PROGRESS_EVENT` 改了这边不改，
   * **不会报错，只会进度条永远不动**。两边都有一行注释互相指名。
   */
  "update:download-progress": UpdateProgress;

  /*
   * ⭐ **文件拖拽**（四个事件）—— 这是 **Tauri 自己的 webview 事件**，
   * 不是我们的后端推的，但仍然走 `ipc.listen()` 同一条道 ——
   * 因为规矩是「组件不许 import `@tauri-apps/api`」。
   *
   * ## 为什么必须走它（而不是 HTML5 的 drop 事件）
   *
   * `dragDropEnabled` 默认是 `true` ⇒ Tauri（wry）在**窗口级**把拖拽接管了，
   * HTML5 的 `dragover` / `drop` **根本不会派发到页面**。
   * 代价（不可逆）：想要真·HTML5 拖拽就得把 `dragDropEnabled` 关掉，
   * 那样拖进来的文件会被 webview 当导航处理（直接跳去打开那个文件）。
   *
   * ## ⚠️ 跟「窗口内元素互拖」不是一回事
   *
   * `TodoPanel.svelte` 里那条「WKWebView 不派发 `drop`」说的是**窗口内自己发起的**
   * HTML5 拖拽（列表项拖进组）—— 那条确实不通，所以那边手写了 Mouse Events。
   * **从 Finder 拖外部文件进来是另一条路**（NSDraggingDestination），走这四个事件。
   *
   * 形状以 Tauri 2 为准（`DragDropEvent`）：
   * | 事件 | paths | position |
   * |---|---|---|
   * | enter | ✅ | ✅ |
   * | over  | ❌ | ✅ |
   * | drop  | ✅ | ✅ |
   * | leave | ❌ | ❌ |
   *
   * ⚠️ `position` 是**物理像素**（要除 `devicePixelRatio` 才能跟 DOM 坐标比）。
   */
  "tauri://drag-enter": DragDropPayload;
  "tauri://drag-over": DragDropPayload;
  "tauri://drag-drop": DragDropPayload;
  "tauri://drag-leave": DragDropPayload;

  /**
   * ⭐⭐ **某个平台模块的数据变了** —— 前端要刷新自己。
   *
   * ## 为什么需要这条（2026-10-21 煊）
   *
   * > 「有副作用的 action 应该会触发 todo 业务层发出消息，
   * > 供表现层订阅刷新自己。」
   *
   * 数据住在 Rust（SQLite），界面在前端进程。**改了数据不会自动同步** ——
   * agent 通过 tool 加了一条待办，用户正开着 todo 面板 ⇒ **他看不见**。
   *
   * 「agent 说它加了、用户却看不到」**比没做还糟**。
   *
   * ## ⚠️ 为什么必须跨进程，不能只用前端事件总线
   *
   * | | `legion_theme`（已删） | `todo` |
   * |---|---|---|
   * | 数据住哪 | **前端**（DOM/localStorage） | **Rust**（SQLite） |
   * | 改的人 | 前端 | 执行体在 Rust |
   * | 前端 `bus.ts` 够得着吗 | ✅ | ❌ |
   *
   * ## 为什么只有一条通用事件，不是每域一条
   *
   * payload 里带着 `domain`。加一个新的平台模块**不该改事件契约** ——
   * 前端照旧收到，按 `domain` 分发到各自的 store。
   *
   * ## ⚠️ 为什么事件不带 `itemId`（不做增量更新）
   *
   * 判据（煊 2026-10-21）：**「数据量很小，直接刷新问题不大」**。
   *
   * 带 `itemId` + 前端局部更新，要求前端维护一份增量逻辑 ——
   * **那份逻辑一旦跟真实数据漂移，就是「界面显示的和库里不一样」**，
   * 是最难查的一类 bug。先简单，真慢了再说。
   */
  "domain:changed": DomainChangedEvent;

  /**
   * ⭐⭐ **agent 把一份文档交给了界面**（`legion_show` 的 HTML 那条路）。
   *
   * ## 为什么是一个独立事件，不是 `agent:stream` 里的一个变体
   *
   * `agent:stream` 的语义是「**这个 agent 在聊天里跑了什么**」——
   * `chatStore.route` 里写着 `if (!byAgent[owner]) return;`
   * （从没打开过这个 agent 的行 ⇒ 不缓存）。
   *
   * 而「打开右栏看这份」是**动作指令**，跟聊天页开没开无关 ——
   * 塞进那条流里会让「用户没切到那个 agent 时，展示静默丢掉」。
   *
   * ## ⚠️ 契约两头在**两个语言各写一遍**
   *
   * | 那头 | 在哪 |
   * |---|---|
   * | 发 | `src-tauri/src/doc_presenter.rs`（`EVT_DOC_SHOW` + `DocShowPayload`）|
   * | 收 | 本文件 + `lib/document/wire.ts` |
   *
   * 拼错了 Rust 编译不会报错、前端也收不到（**静默**）⇒
   * 两边各有一条钉住字面量的测试（那边 `event_name_is_stable` / `payload_keys_are_camel_case`，
   * 这边 `wire.test.ts`）。
   */
  "doc:show": DocShowEvent;

  /**
   * ⭐⭐ **agent 开了浏览器，让界面亮出右栏投屏口**（A 方案）。
   *
   * `legion_browser_ex` 默认无头开浏览器，agent 在背后操作用户看不见。
   * 这条事件让 legion 像 `legion_show` 展示文档那样，把 agent 的浏览器操作
   * 摆到右栏 —— 「legion 是 agent 的身体，让用户知道他的行动」。
   *
   * ## 为什么是独立事件，不是 `agent:stream` / `doc:show`
   *
   * `agent:stream` 要用户开着那个 agent 的聊天页才收得到（早退），
   * 而这是动作指令，跟聊天页开没开无关 —— 同 `doc:show` 的理由。
   * 不复用 `doc:show` 是因为语义不同（那个带 path/editing，这个只带 agentId）。
   *
   * ## 契约两头各写一遍
   *
   * | 那头 | 在哪 |
   * |---|---|
   * | 发 | `src-tauri/src/browser_notifier.rs`（`EVT_BROWSER_OPEN` + `BrowserOpenPayload`）|
   * | 收 | 本文件 + `lib/browser/wire.ts` |
   *
   * 拼错了 Rust 编译不报错、前端也收不到（**静默**）⇒ 两边各有钉字面量的测试。
   */
  "browser:open": BrowserOpenEvent;

  /**
   * ⭐⭐ **agent 把浏览器关掉了，界面得把投屏口收掉**（煊 2026-12-14「A 才对称」）。
   *
   * # 不补这条会怎样
   *
   * `legion_browser_ex({action:"close"})` 真退掉了浏览器实例，但帧源断流走的是
   * **正常 multipart EOF**（`cast.rs` 的 `fill_eof` 写 `--boundary--` + HTTP 200 正常结束）——
   * `<img>` 既不报错也很少触发 `onerror`。于是右栏**冻在最后一帧**、
   * `cast-store` 还是 `ready`、tab 还在：界面在骗人，用户看不出浏览器已经没了。
   *
   * 这条事件是那个事实的**唯一来源**（浏览器进程、帧源、`<img>` 都不会自己冒泡出来）。
   *
   * ## ⚠️ 跟 `browser:open` 的判据**故意不同**
   *
   * `browser:open` 只在事件属于当前会话时才动右栏（不抢焦点）。
   * 这条**不管是不是当前会话都要销 tab**：任何一个 agent 的浏览器没了，
   * 它那个 tab 就已经是假的 —— 用户切回去看到冻住的画面比 tab 消失更糟。
   *
   * ## 契约两头各写一遍
   *
   * | 那头 | 在哪 |
   * |---|---|
   * | 发 | `src-tauri/src/browser_notifier.rs`（`EVT_BROWSER_CLOSED` + `BrowserClosedPayload`）|
   * | 收 | 本文件 + `lib/browser/wire.ts` |
   */
  "browser:closed": BrowserClosedEvent;

  /**
   * ⭐ **微信扫码登录的进展**（2026-11-29）
   *
   * ## 为什么是事件而不是命令的返回值
   *
   * 登录要等用户掉出手机扫码 + 在手机上点确认，可能两分钟。
   * 做成「一个不返回的 Promise」的话：没地方显示中间状态（扫了没）、
   * 也没地方取消。
   *
   * ## 一条连接上会有多条
   *
   * ```text
   * qr      → status(scaned) → done
   * qr      → status(expired)                       ← 结束了，得换一张
   * qr      → status(bindedRedirect)                ← 号在别处
   * qr      → status(needVerifyCode)                ← 这个版本没做输入框
   * error                                           ← 要二维码时就挂了
   * ```
   *
   * ⚠️ 都带 `loginId`，因为可能同时开着两个（上一次没取消干净的）。
   *    前端**只认第一个看到的那个 id**，之后严格比对 —— 见
   *    `WeixinLoginDialog.svelte` 里 `start()` 的注释。
   */
  "weixin:login": WeixinLoginEvent;

  /**
   * 微信绑定的热重载跑完了（**不带 `loginId`** —— 解绑也有它）。
   *
   * ## 为什么不是 `weixin:login` 的某一种 kind
   *
   * `weixin:login` 的所有事件都必须带 `loginId`（可能同时开着两个会话）。
   * 而「解绑后的重载」根本不属于任何登录会话。
   *
   * ## 两个调用点
   *
   * | 什么时候 | 收到 `ok: true` 意味着 |
   * |---|---|
   * | 扫码成功（`apply_now` 同步做，结果也在 `done` 里）| 这时 `done` 已经先到了，这个事件是冗余的 |
   * | 解绑（`spawn_reload` 异步）| 旧循环真的停了，界面可以放心报「已断开」|
   */
  "weixin:applied": {
    ok: boolean;
    /** `ok` 时：现在绑给谁（`null` = 一个也没绑，循环已停）。 */
    boundTo?: string | null;
    /** `ok: false` 时：为什么没弄成。直接给用户看。 */
    error?: string;
  };
}

/**
 * 「把这份文档打开给用户看」—— `legion_show({path})` 的副作用。
 *
 * ⚠️ 它**不是**「文档已经渲染好了」：读文件是界面自己做的，
 * 路径不存在 / 不是 HTML 时界面会报错（工具那边已经掘过一次文件存在，
 * 但中间可能有竞态）。
 */
export type BrowserOpenEvent = {
  /**
   * 哪个 agent 开的浏览器。
   *
   * ⚠️ 界面**只在它是当前会话时才亮投屏** —— 用户正在看 t2 时，
   * t1 在后台开浏览器不该把他的右栏顶掉（不抢焦点）。
   */
  agentId: string;
};

export type BrowserClosedEvent = {
  /**
   * 哪个 agent 的浏览器没了。
   *
   * ⚠️ 界面用它销**那个 agent** 的投屏 tab —— 不看它是不是当前会话（理由见
   * `Events["browser:closed"]` 的注释）。
   */
  agentId: string;
};

export type DocShowEvent = {
  /**
   * 哪个 agent 展的。
   *
   * ⚠️ 界面**只在它是当前会话时才动右栏** —— 用户正在看 t2 的时候，
   * t1 在后台展一份文档不该把他的布局改掉。
   */
  agentId: string;
  /** 要看的文件（绝对路径，**原件**） */
  path: string;
  /**
   * ⭐ **该读写的那份**（PDF 的副本）；`null` = 这份不需要副本。
   *
   * ⚠️ 只给 `path` 是不够的：右栏要知道「往哪份上写」。
   * 副本是 core 在 `show_inline()` 里开的，前端**算不出来**，
   * 也不许拿 `path` 充数 —— 那就是标注写进用户原件（#943）。
   *
   * ⚠️ 键名跟 `src-tauri/src/doc_presenter.rs` 的 `DocShowPayload` 是一对，
   * 两边各有一条钉字面量的测试（那边 `payload_keys_are_camel_case`）。
   */
  editing: string | null;
};

/**
 * 「某个域的数据变了」。
 *
 * ⚠️ **它跟 tool 返回值里的 `changed` 不是一回事**（别混）：
 *
 * | | 给谁 | 解决什么 |
 * |---|---|---|
 * | `changed`（tool 返回值字段） | **agent** | 省掉「改完再查一遍」 |
 * | 本事件 | **前端** | 让面板刷新 |
 *
 * agent 看到 `changed` 时，**用户界面不会因此刷新** —— 两条都得有。
 * 缺一条就是「agent 说改好了、用户界面没变」，比没改还糟。
 */
export type DomainChangedEvent = {
  /** 哪个域：`"todo"` / 将来的 `"mail"` … */
  domain: PlatformDomain;
  /**
   * 谁改的。
   *
   * ⚠️ 前端**现在不靠它做判断**（一律刷新）—— 它是给将来留的事实
   * （比如「agent 改的时候提示一句」，或者排查「这条改动是谁干的」）。
   */
  by: "user" | "agent" | "system";
};

/**
 * 有「数据变更 → 界面刷新」需求的平台模块。加新模块就在这儿加一项。
 *
 * ## ⚠️ 加一项之后**必须**同步做两件事（漏了任何一件都不报错，只是永远不触发）
 *
 * 1. `lib/platform/change-wire.ts` 的 `DOMAIN_HANDLERS` 里登记刷新器
 * 2. Rust 侧改完数据时调 `change_events::emit_domain_changed(app, "<域>", ...)`
 *
 * 判据：这条通道**不接就是静默失效** —— 事件发出来了，界面永远不动
 * （`2288c0a` 就把接线删掉过将近一周，所有闸门都是绿的）。
 *
 * | 域 | 什么时候发 |
 * |---|---|
 * | `todo` | agent 通过 tool 改了待办 |
 * | `models` | 登录/登出/启动后台拉到 —— 平台模型清单变了（#612 / 2026-11-17）|
 * | `agents` | agent 通过 tool 建 / 改 / 移了伙伴（2026-12-07）|
 * | `mcp` | agent 用 `legion_mcp install/remove` 装/卸了 server（#1691）|
 */
export type PlatformDomain =
  | "todo"
  | "models"
  | "agents"
  | "schedule"
  | "messages"
  | "mcp"
  | "usage";

/**
 * 快捷键配置的形状：`命令 id → 组合串 / null`。
 *
 * ```
 * { "chat.abort": "Mod+.", "settings.open": null }
 * ```
 *
 * ⚠️ `null` 是**有意义的**（用户主动清空这个键位），不是「没配过」——
 *    后者在 JSON 里表现为**键不存在**。
 */
export type HotkeyBindings = Record<string, string | null>;

/**
 * `~/.legion/preferences.json` 的形状。
 *
 * ⚠️ **camelCase**（跟 Rust 的 `#[serde(rename)]` 对齐，也跟老 localStorage 键
 * `legion.submitMode` 风格一致）。
 *
 * ⚠️ `unknown` 是**向前兼容的容器** —— 本版本不认识的偏好字段原样保留、写回时带出去。
 * 没有它的话，「新版本加了偏好 → 用户回滚到旧版本 → 旧版本一读写就把它删了」。
 */
export type PreferencesFile = {
  submitMode?: SubmitModeValue;

  /**
   * ⭐ **MCP attach 的 TTL**（秒，#1135）—— `null` / 缺省 = **永久不摘**（默认）。
   *
   * ⚠️ 落盘键名是 `mcpAttachTtlSecs`（camelCase）。Rust 侧漏了 `rename`
   * 就会变成「写进去了永远读不回来」，`submitMode` 那条实测踩过。
   */
  mcpAttachTtlSecs?: number | null;

  /**
   * ⭐ **消息附件（盘上 blob）保留多少天**（#1678 C2）—— 单位是**天**，不是秒。
   *
   * 缺键 / null ⇒ 30 天（缺省）；`0` ⇒ 永不清理；`N` ⇒ N 天（超过 3650 钳到 3650）。
   *
   * ⚠️ 落盘键名是 `mailAttachKeepDays`（camelCase）—— 同 `mcpAttachTtlSecs`。
   */
  mailAttachKeepDays?: number | null;

  /**
   * ⭐ **电脑操控活跃检测的阈值**（秒，#1688）—— 顶部指示条多久没动静就收起。
   *
   * 五档：5 / 10 / 20 / 30 / 60；缺键 / null ⇒ **30 秒**（Rust 的 `DEFAULT_TTL_SECS`）。
   *
   * ⚠️ 落盘键名是 `desktopActivityTtlSecs`（camelCase）—— 同 `mcpAttachTtlSecs`。
   * ⚠️ 写入只走 `setDesktopActivityTtlSecs`（一个入口：写盘 + 写内存）。
   */
  desktopActivityTtlSecs?: number | null;

  /**
   * ⭐ **头像显示偏好**（2026-11-12，煊定）—— 五个开关。
   *
   * 为什么要做成可配：我在水印上先替用户关掉了「跟随鼠标」，
   * 理由是「520px 跟着转太抢戏」。那个判断未必错，但**它是个口味问题**。
   * ⇒ 拿出来做成开关，默认给一个合理的值，剩下的交给用户。
   *
   * ⚠️ `undefined` = **用户从没设过** ⇒ 用默认值，**不是 `false`**。
   *    混成一个的话，老用户升级上来会发现「动画莫名其妙没了」。
   *
   * 默认值见 `lib/appearance/avatar-prefs.svelte.ts` 的 `AVATAR_PREFS_DEFAULTS`：
   * 头像（动画开 / 跟随开）、水印（背景开 / 动画开 / **跟随关**）。
   */
  avatarAnim?: boolean;
  avatarFollow?: boolean;
  watermarkOn?: boolean;
  watermarkAnim?: boolean;
  watermarkFollow?: boolean;

  /**
   * ⭐ **图解的展示模式**（2026-11-14，煊定）—— 回复里 ```` ```mermaid ```` 围栏的默认状态。
   *
   * | 值 | 表现 |
   * |---|---|
   * | `"expanded"`（默认）| 直接展开 300px |
   * | `"collapsed"` | 只剩 header 一行，点开原地展开 |
   *
   * ⚠️ 它只决定**初始状态**，不锁死 —— 用户点开某一张折叠的图
   *    是那条消息的临时状态，**不会**倒改这个偏好。
   *
   * ⚠️ `undefined` = 用户从没设过 ⇒ 用默认值 `"expanded"`。
   *    别把「没设过」当成 `"collapsed"` —— 老用户升级上来会突然发现图全收起来了。
   */
  figureMode?: "expanded" | "collapsed";

  /**
   * ⭐ **右栏（工作台）开合**（#1291）—— **全局一份，不带 agentId**。
   *
   * | 值 | 表现 |
   * |---|---|
   * | `undefined`（默认，从没手动开合过）| **收起** |
   * | `true` | 启动时展开（仅大档；中小档是抽屉，会盖住聊天） |
   * | `false` | 启动时收起 |
   *
   * ## ⚠️ 为什么不按 agent 分桶
   *
   * `webSearch` / `dataPro` 是 per-agent 的，因为「A 打开开关不该改 B 的工具集」。
   * 右栏开合不是能力开关、不花钱、也不按会话路由 —— 它描述的是这个人喜欢
   * 屏幕怎么摆。同一个人切到别的伙伴，屏幕还是那块屏幕。
   *
   * ## ⚠️ 只有用户**手动点头/收起**才写它
   *
   * 窄屏降级（`setPaneOpen`）和 agent 展示文档（`openDoc`）都会改「当前开没开」，
   * 但那是临时状态；写进偏好就变成「拖窄一次窗口 / 看一份文档，偏好被永久改掉」。
   * 写入点只有 `workbench/store.svelte.ts` 的 `togglePane()`。
   *
   * `undefined` 和 `false` 行为相同（都是收起）⇒ 不需要三态。
   */
  workbenchOpen?: boolean;

  /**
   * ⭐ **agent turn 结束系统通知开关**（2026-12-21）—— 全局一份，不按 agent 分桶。
   *
   * | 值 | 表现 |
   * |---|---|
   * | `undefined`（默认）| **开**（缺键 = 用户从没表态 = 开）|
   * | `true` | 开 |
   * | `false` | 关 |
   *
   * ⚠️ 落盘键名 `notifyOnDone`（camelCase）。写入只走 `setNotifyOnDone`。
   * ⚠️ Rust 侧 `notify_enabled` 也按「缺键默认开」读，两边同一口径。
   */
  notifyOnDone?: boolean;

  /**
   * ⭐ **工作签名**（2026-12-26）—— 用户自己写的一句话（「生病难受中」）。
   *
   * `undefined` / 缺键 = 没设；否则是归一后的一行文本。
   * ⚠️ 落盘键名 `workSignature`（camelCase）。写入只走 `setWorkSignature`。
   * ⚠️ 它跟在场状态（`userPresence`）是两根轴：这里只管签名，不碰 presence。
   */
  workSignature?: string;

  /**
   * ⭐ **工作签名的备选列表**（2026-12-26）—— 弹窗里那一列可选的签名。
   *
   * | 值 | 意思 |
   * |---|---|
   * | `undefined`（缺键）| 用户没编辑过 ⇒ 界面用内置的六条默认 |
   * | `string[]` | 用户编辑过的完整列表（**可以是空** —— 用户有权删光）|
   *
   * ⚠️ 「缺键」和「空数组」**不是一回事**。落盘键名 `workSignaturePresets`。
   * 写入只走 `setWorkSignaturePresets`。
   */
  workSignaturePresets?: string[];

  /**
   * ⭐ **联网搜索开关**（#855）—— 输入框那个胶囊按钮。
   *
   * ## 形状是「每个 agent 一个 bool」
   *
   * ```json
   * { "webSearch": { "t2": true, "cet": false } }
   * ```
   *
   * ## ⚠️ 为什么不是全局一个 bool（这条改过一版）
   *
   * 第一版写成 `boolean`，理由是「turn 边界拿不到会话标识 ⇒ 只能全局」。
   * **那个理由的前半截成立、结论错了**：
   *
   * | 假设 | 实际 |
   * |---|---|
   * | 「会话」在 `chat_turn` 表里 | 那张表的列是 `seq / id / agent_id / …` —— **没有会话标识** |
   * | 会话概念在 core 之外 | 索引就是 `(agent_id, seq DESC)`，注释写「某个 agent 的历史」 |
   * | — | webui 里搜 `conversation` 只有 2 处 i18n 文案 |
   *
   * ⇒ **一个 agent 就是一条对话流**，所以 per-agent 就是 per-conversation。
   *
   * 全局 bool 的实际后果：**A 打开开关，B 的 schema 也跟着变** ——
   * 两个 agent 同时在跑时会互相改对方的工具集。分桶之后各管各的。
   *
   * ## 它控制的是钱
   *
   * 开着 ⇒ `legion-websearch` 进**那个 agent** 的 `tools` 数组；关着 ⇒ 从里面消失。
   * 那个工具**每调一次扣用户的 dgc 积分** ⇒ 默认开（缺那一格 / 没这 agent ⇒ 开，2026-12-12 翻转）；显式 false 才关。
   *
   * ⚠️ 两边读同一个文件：前端（这个字段，按当前 agent id 取自己那格）+ Rust
   * （turn 边界的 hook 直接读 `preferences.json`）。**没有内存副本** ——
   * 所以「前端改了、后端没看见」不可能发生。
   */
  webSearch?: Record<string, boolean>;

  /**
   * ⭐ **专业数据集（datapro）开关**（#867）—— 输入框第二个付费能力胶囊。
   *
   * 形状跟 [`webSearch`](#) **完全同构**：per-agent 一格、默认开、显式 false 才关。
   * 它不是嵌套在 `webSearch` 下面，而是**平级** —— 理由写在 Rust 侧
   * `preferences.rs` 的 `data_pro` 注释里（一句话：`webSearch` 刚跑过真机，
   * 改键名 = 一次迁移 + 一次回归，收益只有「看起来整齐」）。
   *
   * ⚠️ 前端读写这两个键**必须共用同一个工厂**（`agent-flag.svelte.ts`），
   *    别复制一份改三个字符串 —— 那是两份 `loadSeq` 竞态逻辑，将来只修一份。
   *
   * ⚠️ 写的时候**先读整份再盖一格**（同 `webSearch` 那段）：
   * `writePreferences` 是整份覆盖，漏了 `...current` 会把这个键或那个键整块抹掉，
   * 而用户会以为另一个能力一直开着。
   *
   * 它控制的是钱：开着 ⇒ `legion-datapro` 进那个 agent 的 `tools` 数组，
   * 每次调用扣 dgc 积分（1 积分/次，成本 0.024 元）。
   */
  dataPro?: Record<string, boolean>;

  /**
   * ⭐ **界面语言 / 感知语言**（#859）—— 三态。
   *
   * | 值 | 表现 |
   * |---|---|
   * | `"system"`*（默认）| 跟随系统语言 |
   * | `"zh"` / `"en"` | 强制该语言 |
   *
   * ⚠️ **`"system"` 是一个能存住的值，不是「字段没值」** ——
   *    用字段缺失表达跟随系统的代价是：用户一旦选了 `"zh"`，就再也回不到跟随系统了。
   *    三态是三个状态，不是「有值 / 没值」两态。
   *
   * ⚠️ 存的是**用户的选择，不是解析结果**。解析（system → 实际语言）在读取时做，
   *    前端用 `navigator.language`、感知用 `sys-locale`。把解析结果落盘
   *    会变成一份会腐化的缓存（用户换了系统语言，它不会跟着变）。
   *
   * ⚠️ Rust 侧 `normalize_language` **不做支持语言白名单**（只校验 BCP-47 形态），
   *    所以用户手改 json 写成 `"ja"` 是能存住的 —— 前端读回来会归成 `"system"`。
   *    那个损失是自洽的：界面上那个选择本来就等于「跟随系统」。
   */
  language?: "system" | "zh" | "en";

  /** 本版本不认识的偏好 —— 原样保留，别删（见上面注释） */
  [k: string]: unknown;
};

/**
 * 回车发送方式的四档。
 *
 * ⚠️ 跟 `lib/editor/enter.ts` 的 `SubmitMode` 必须一致。
 * 这里单独定义是为了让 IPC 契约**不依赖编辑器模块**（契约是更底层的东西）。
 */
export type SubmitModeValue = "send" | "cmd-enter" | "double-enter" | "newline";

// ─────────────────────────────────────────────────────────────
// ⭐ **模型供应商（BYOK）**（#614）—— 设置页那一节
// ─────────────────────────────────────────────────────────────

/**
 * 一条 provider 的 **key 存在哪** —— 三态，不是 `boolean`。
 *
 * ⚠️ 用 `hasKey: boolean` 会把下面两件事说成同一件，
 * 而它们的**风险完全不同**：
 *
 * | 值 | 含义 | 风险 |
 * |---|---|---|
 * | `plain` | 明文就在 `providers.toml` 里（#630） | ⚠️ 这个文件**会被备份、会被贴进对话** |
 * | `secret` | 指向 `secrets/<名字>`（文件 600） | 文件里只有名字 |
 * | `none` | 还没配 | — |
 *
 * ⇒ 界面要把这三种分开说 —— 不能都显示成一把钥匙。
 */
export type ProviderKeyState = "plain" | "secret" | "none";

/**
 * 设置页里的一行 provider。
 *
 * # ⚠️⚠️ 这里面**没有 key 字段，一个都没有**
 *
 * 这是结构性的，不是「记得别传」：Rust 侧的 `ProviderRow` 结构里就没有
 * 那个字段，所以它**没有任何路径**能到前端。
 *
 * 设置页需要的只是「配没配」+「存在哪」，有这两样就够画界面了。
 *
 * ⚠️ `secretName` 是 `secrets/` 下那个**文件名**，不是 key 本身。
 */
export type ProviderRow = {
  id: string;
  /** `null` ⇒ 界面显示 `id` */
  displayName: string | null;
  /** 目前**恒为 `"custom"`** —— 平台那条（`dgc`）不列出来 */
  kind: string;
  baseUrl: string | null;
  keyState: ProviderKeyState;
  /** `keyState === "secret"` 时的文件名 */
  secretName: string | null;
  /**
   * 用户**手工指定的**模型清单（#902）。
   *
   * `null` = 没写 = 自动拉 `{baseUrl}/models`。
   *
   * ⚠️ 编辑态必须回填这个 —— 不回填的话用户一进编辑再保存，
   * 自己写的清单就凭空消失了。
   */
  models: string[] | null;
};

/** `list_providers` / `save_provider` / `delete_provider` 的返回。 */
export type ProvidersView = {
  /** ⚠️ **不含平台 `dgc` 那条**（内置的、隐藏的） */
  providers: ProviderRow[];
  /** `~/.legion/providers.toml` 的绝对路径 —— 界面要显示（用户可能想手改） */
  path: string;
};

/**
 * 保存 / 测试的输入。
 *
 * # ⚠️⚠️ `apiKey` 是**三态**，别合并成两个
 *
 * | 值 | 含义 |
 * |---|---|
 * | `undefined` / `null` | **不改** —— 编辑态留空 = 保留原来的 key |
 * | `""`（或全空白） | **清空** —— 两个 key 字段都删掉（custom 会因此过不了校验） |
 * | `"sk-..."` | 换新 key，写成**明文**，并把 `apiKeySecret` 清掉 |
 *
 * ⚠️ 「没填」和「填了个空」必须拆开：合并成一种的话，
 * 用户清空输入框想删 key，结果变成「不改」，而界面上看着像删了。
 */
export type ProviderDraft = {
  id: string;
  displayName: string | null;
  baseUrl: string | null;
  apiKey?: string | null;
  /**
   * 手工模型清单（#902）。
   *
   * ⚠️ 跟 `apiKey` 不一样，它**没有三态**：前端永远发当前全量值
   * （编辑态回填了现有清单），所以 `null` / 空数组都当「清空」。
   */
  models?: string[] | null;
};

/**
 * 保存 / 删除之后的结果。
 *
 * ⚠️ `notice` **不是错误** —— 文件已经写对了，它是「你这次改的东西现在能不能用」。
 * 典型场景：保存了一个没填对 key 的 provider ⇒ 一句「还发不出去」。
 */
export type ProviderSaveOutcome = {
  view: ProvidersView;
  /** `null` = 一切正常（热更成功，或本来就不适用） */
  notice: string | null;
};

/**
 * ⭐ **测试连接**的结果 —— 只反映**当时**（煊 2026-11-20 拍）。
 *
 * # ⚠️ 它**不落盘**，关掉设置页就没了
 *
 * 跟邮箱测连接、数据库工具测连接是同一类东西：给你一个当下的判断，
 * 不是一份常驻的健康报告。
 *
 * ⇒ 界面上**别**把它存成「上次测试通过」那种状态 ——
 * 三天前通过不代表现在还行（同 `model_catalog` 那条：过期不删，但必须标出来）。
 */
export type ProviderTestOutcome = {
  /** 打通了，`/models` 里有多少个模型（手工清单时就是清单条数） */
  modelCount: number;
  /** 前几个模型名（让人确认「这真是我要的那个网关」） */
  sample: string[];
  /**
   * ⚠️ **这一档到底验了什么**（#902）。
   *
   * 手工填了模型清单时不探测 `/models`（火山那类上游没这个端点），
   * 所以「测试通过」的含义变弱了。有值就必须显示出来 ——
   * 不能让人以为「测试通过 = 一定能发对话」。
   */
  note: string | null;
};


// ─────────────────────────────────────────────────────────────
// ⭐ 模型选择（#612）—— 输入框那两个下拉框
// ─────────────────────────────────────────────────────────────

/**
 * 思考强度档位。
 *
 * ⚠️ 跟 Rust 侧 `ModelEffort` **必须逐字一致**（`#[serde(rename_all = "lowercase")]`）。
 * 对不上的后果是保存时报「不认识的思考强度」，而用户只看到自己选了个正常的值。
 *
 * ⚠️ `null`（不是这个联合里的成员）= **用平台默认**（不传 `reasoning_effort`，
 * 让上游用它自己的默认档）。跟「选了 medium」是两件不同的事。
 */
export type ModelEffortValue = "minimal" | "low" | "medium" | "high" | "xhigh";

/** 音色偏好（#1510）：只面对男女，具体音色 ID 由消费层映射 */
export type VoiceValue = "female" | "male";

/** `list_models` 返回的一条可选模型。 */
export type ModelOption = {
  /**
   * 模型 id —— **直接作为 `model` 传回去**，不做任何名字映射。
   *
   * ⚠️ 别把它显示名化再传回来。`model` 和 `display` 是两个东西，
   * 拿显示名当 model 参数会 400（#612 实测过）。
   */
  model: string;
  /** 展示名。给用户看的那个。 */
  display: string;
  /**
   * 上下文窗口。**`0` = 未知**（不是「零上下文」）——
   * 显示时别写成「0 tokens」，要么不显示，要么显示「未知」。
   */
  context: number;
  /**
   * 能否看图。
   *
   * ⚠️ `null` = **未知**，`false` = **不能**。**这两个必须区分**：
   * · 把未知当 `false` ⇒ 能看图的模型被置灰（用户用不了）
   * · 把未知当 `true` ⇒ 用户传图撞 `[Unsupported Image]`（#612 实测）
   */
  vision: boolean | null;
  /**
   * 服务端标的默认（打标用）。
   *
   * ⚠️ 判断「当前是哪个默认」请用 `defaultModel`，**不要遍历这个**。
   */
  isDefault: boolean;

  /**
   * ⭐⭐ **这个模型属于哪个 provider**（#625 P1，2026-11-17）。
   *
   * ## ⚠️⚠️ 选模型时必须把它一起传回去
   *
   * **唯一标识是 `(provider, model)`，不是 `model`。**
   *
   * 不同 provider **必然重名** —— `gpt-4o`、`deepseek-flash` 谁都有。
   * 只按 `model` 记选择的话：用户选了「magpie 的 deepseek-flash」，
   * 发请求时落到默认 provider ⇒ **花的钱换了账户、能力可能完全不同，
   * 而界面上看不出来**。
   *
   * ⇒ `set_agent_model` 的 `provider` 参数**必须**传这个值（不再是 `null`）。
   *
   * ## 值是什么
   *
   * - `"dgc"` —— 自营池（来自 `available-models`）
   * - 其它 —— 用户在 `providers.toml` 里自己配的 provider id（BYOK）
   *
   * ## ⚠️ 同名模型会同时出现多条
   *
   * 那是**对的**（不同 provider 各一条）。标签要能区分 ——
   * 只显示 `display` 的话用户会看到两个一模一样的「DeepSeek V4.1 Flash」。
   */
  provider: string;
};

/** `list_models` 的返回。 */
export type ModelChoices = {
  /**
   * 可选模型。
   *
   * ## 顺序（#625 P1 之后）
   *
   * ```text
   * ① 自营池（dgc available-models）—— 顺序 = 服务端给的，**别重排**（那是商品排序）
   * ② BYOK（各 provider 的 /v1/models）—— 按 providers.toml 的顺序
   * ```
   *
   * ⚠️ **别按字母重排整个列表** —— 那会把主推的自营模型排到中间去。
   * 要分组就按 `provider` 分，组内保持原序。
   *
   * ⚠️ 同名模型会出现多条（不同 provider），这是**对的**。
   */
  models: ModelOption[];
  /**
   * 平台默认模型。`null` = **还不知道**（没登录 / 拉不到）。
   *
   * ⚠️ **别用 `models[0]` 兜底** —— 那是把「服务端没说」变成「我们替它选」。
   * 界面上该显示「默认」，而不是假装用户选了第一个。
   */
  defaultModel: string | null;
  /**
   * 一个在售模型都没有。
   *
   * ⚠️ **这不是错误** —— 是「还没配货」的正常状态。
   * 提示「暂无可选模型」，**别显示成网络故障**。
   */
  empty: boolean;
  /**
   * 拉不到的原因（`null` = 拉到了）。
   *
   * ⚠️ 有值就该显示出来 —— 否则用户看到空下拉框只会以为是我们坏了，
   * 而真正的原因可能是「没登录」。
   */
  unavailableReason: string | null;
  /**
   * ⭐ 这份清单是**什么时候拉的**（epoch 秒）；`null` = 就是这次请求刚拉的。
   *
   * ## ⚠️ 为什么界面需要知道
   *
   * 清单走缓存（`list_models` 不强制刷时读 `available-models.json`）——
   * 不显示时间的话，用户会对着**一份三天前的清单**当实时的用。
   */
  cachedAt: number | null;
  /**
   * ⭐ 这份缓存**可能过时了**（超过 TTL）。
   *
   * ⚠️ **由 Rust 算，前端别自己算** —— TTL 是 Rust 的常量，
   * 前端再写一个同样的数字 = 同一份判据两处维护，迟早漂（一处改了另一处不知道）。
   *
   * ⚠️ 它只影响**展示**（提示「可能过时，点刷新」），不影响能不能用 ——
   * 过期的清单比「什么都没有」有用（离线场景的唯一来源）。
   */
  stale: boolean;
};

/** `set_agent_model` 的返回。 */
export type SetModelResult = {
  /** 真的存进去了。 */
  ok: boolean;
  /**
   * 存完之后**磁盘上的真相**（不是把入参回显）。
   *
   * ⚠️ 界面该用它刷新，别用自己刚传的那个 —— 不一致时（trim 过、被拒过）以这个为准。
   */
  applied: {
    model: string | null;
    provider: string | null;
    effort: ModelEffortValue | null;
  } | null;
  /** 失败原因（`null` = 成功）。 */
  error: string | null;
};

/**
 * `list_skills` 返回的一条 —— `/` 补全面板的一个候选。
 *
 * ⚠️ 跟感知块里的条目**不是同一个形状**：那份只有名字 + 首句（每行再写一遍路径
 * 等于每轮白付 ~2000 字符），这份多一个 `path`，因为选中后要插附件卡。
 */
export type SkillRow = {
  /**
   * 技能名 = **相对根的目录路径**（多层用 `/` 分隔，如 `daisyui/usage`）。
   *
   * ⚠️ 不是 frontmatter 的 `name`：`name:` 跟真实目录**可以不一致**
   * （实测 `daisyui/usage/SKILL.md` 里写的是 `daisyui-usage`），
   * 而感知块标题里那句 `read <根>/<名字>/SKILL.md` 必须对每一行成立。
   */
  name: string;
  /**
   * 首句。**空串 = 作者没写 description** —— 仍然列出（只是没有副行）。
   *
   * ⚠️ 别把空串当「加载失败」：这本 skill 是真的能用，只是作者没写用途。
   */
  summary: string;
  /**
   * `SKILL.md` 的**绝对路径** —— 插进输入框的就是它（会变成附件卡）。
   *
   * ⚠️ 它来自「扫到时真的读到内容的那个文件」，**不要**用 `根 + name` 自己重拼。
   */
  path: string;
};

/** 一个技能根（给 UI 看「我去哪找」）。 */
export type SkillRootRow = {
  /** 空串 = 主根（`~/.legion/skills`） */
  label: string;
  path: string;
};

/** `list_skills` 的返回。 */
export type SkillCatalog = {
  /**
   * 按 `name` 升序 —— **顺序稳定**。
   *
   * ⚠️ 多个根的条目**合并后统一排序**（不是一组排完接下一组）。
   * 面板里同分项的顺序不能抖：抖一次用户就按错回车。
   */
  skills: SkillRow[];
  /**
   * 扫了哪几个根（绝对路径，主根在前）。一本都没有时**也返回** ——
   * 用户能去那几个目录看一眼。
   *
   * ⚠️ 目前有两个：`~/.legion/skills`（label 空）与 `~/.agents/skills`
   * （`label: "ecosystem"`，`npx skills -g` 装的）。
   */
  roots: SkillRootRow[];
};
