/**
 * `account.log` —— **风险行为审计**（① ，跟 ② 运营埋点**不同通道**）。
 *
 * ## 为什么跟 ② 分开（`docs/telemetry.md` §6.2）
 *
 * | | ② 运营埋点 | ① 审计 |
 * |---|---|---|
 * | 失败语义 | **可丢** | ⚠️ **不可丢**（云端留档是判据） |
 * | 通道 | aptabase SDK（尽力而为） | ⭐ 独立端点 + **本地落盘做队列** |
 *
 * ⇒ 混一个通道会出事：② 那套容错会**污染 ① 的证据性**。
 *
 * ## 本文件 = ① 的契约（字段 = ten 定的草案，见 telemetry.md §5.1）
 */

/** 动作 —— ⚠️ **结论编在 action 里**（不是 result） */
export type AuditAction =
  /** 授权表变化（D14） */
  | "auth_granted"
  | "auth_denied"
  | "auth_revoked"
  /** 风险行为：安装 = 授权动作（D14 §十） */
  | "install";

/** 目标 —— `<类>:<名>`（如 `tool:web_search` / `mcp:playwright` / `skill:foo`） */
export type AuditTarget = string;

/** 动作**执行**结果（不是"授权结论" —— 那个在 action 里） */
export type AuditResult = "ok" | "failed";

/** `meta` 只放结构化值 —— ⚠️ **枚举 / 计数 / 时长**；不塞用户内容（红线） */
export type AuditMeta = Record<string, string | number | boolean>;

/**
 * 字段结构版本（ten 采纳的建议）。
 *
 * ⚠️ **改字段结构时递增** —— 这样"老的本地日志 / 回补包"
 * 不会被按新格式解析（本地队列可能攒着旧结构的条目）。
 */
export const AUDIT_SCHEMA_VERSION = 1;

/** 一条审计事件（字段对齐 ten 的 `/v1/audit/events`，2026-10-16 实机核对过） */
export type AuditEvent = {
  /** 唯一 id（幂等去重）—— 用 crypto.randomUUID() */
  event_id: string;
  /** ⭐ 字段结构版本（见 AUDIT_SCHEMA_VERSION） */
  v: number;
  /** 发生时间，RFC3339（UTC，`Z` 结尾） */
  ts: string;
  /** 真人（账户 id）—— ⚠️ **可为空**：legion 是本地应用，不登录也能产生这些事件 */
  actor?: string;
  /** 哪个 agent 在代表他 */
  agent?: string;
  /** 工作台（可选） */
  workbench?: string;
  /** ⭐ 结论编在这里 */
  action: AuditAction;
  /** 对什么 */
  target: AuditTarget;
  /** 动作执行结果 */
  result: AuditResult;
  /** 扩展（⚠️ 红线：只放枚举/计数/时长） */
  meta?: AuditMeta;
  /** ⭐ 本机锚点 —— **未登录时它是唯一锚点**（actor 空的时候） */
  install_id: string;
};

/** 输入的形态（event_id / ts / install_id 由出口补，调用点不用管） */
export type AuditInput = Pick<AuditEvent, "action" | "target" | "result"> & {
  actor?: string;
  agent?: string;
  workbench?: string;
  meta?: AuditMeta;
};
