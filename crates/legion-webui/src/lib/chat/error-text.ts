/**
 * 错误文本的**呈现策略** —— 「这条错误给谁看」。
 *
 * # 为什么需要它（#640）
 *
 * 上游返回的错误正文是**给开发者看的**：
 *
 * ```
 * chat completion 流式请求失败: 403 Forbidden new_api_error: token quota is not
 * enough, token remain quota: $ 0.020000, need quota: $ 0.067700 (request id:
 * 20261116...) (param: ) (code: pre_consume_token_quota_failed)
 * ```
 *
 * 用户从这串里得不到任何可执行信息，但它**暴露了后端细节**（服务商、计费单位、
 * 内部错误码、request id）。release 版本里不该出现在界面上。
 *
 * # ⚠️ 判据是「给谁看」，不是「有多长」
 *
 * 之前 `ChatMessage.svelte` 的 `.err` 样式给了一个 `max-height: 6 行 + 滚动`
 * 的兜底 —— 那解决的是「撑爆聊天区」，**没解决「该不该给用户看」**。
 * 长度合格的错误照样可能带后端细节。
 *
 * # 铁律：release 简化，**不是**丢弃
 *
 * 原文在 release 里仍然必须落日志（`agent_cmds.rs` 的 `AgentEvent::Error`
 * 分支写 `LogLevel::Error`）。**界面简化 = 换一个受众，不是删证据。**
 *
 * 打包版 `stdout` / `stderr` 都指向 `/dev/null`（2026-11-13 实测 `lsof`），
 * 所以「只 eprintln」在用户机器上等于没记 —— 这条链路必须先接上日志，
 * 界面的简化才安全。
 *
 * # ⚠️ 兜底文案不在这里
 *
 * 它在 `i18n/messages/` 的 `chat.errorUnknown` —— UI 文案**只有一处出处**，
 * 否则 i18n 闸门拦不住、加一门语言时会漏掉。本函数的 `fallbackText`
 * 由调用方从 `t()` 取。
 */

export type ErrorDisplay = {
  /** 界面上要显示的文本 */
  text: string;
  /**
   * `true` = 原文**没有**显示给用户（release 下被简化掉了）。
   *
   * ⚠️ 界面别用它做别的判断 —— 它只是「这次简化了」的标记，
   * 判据仍然只在 {@link displayError} 里写一次。
   */
  redacted: boolean;
};

/**
 * 决定界面上显示哪句话。
 *
 * | `isDev` | 显示 |
 * |---|---|
 * | `true`（dev 构建） | **原文** —— 开发者要能直接看见 |
 * | `false`（release） | 兜底文案 |
 * | `null`（`buildInfo` 读失败） | 兜底文案 |
 *
 * ## ⚠️ `null` 按 release 处理
 *
 * 跟 `auth/login-gate.ts` 同一个安全默认：拿不准时选**信息更少**的那一侧。
 * 反过来（拿不准就显示原文）会让 `buildInfo` 一失败就漏后端细节，
 * 而那种失败**不会报错**，只会让 release 包悄悄退化成 dev 的行为。
 *
 * ## ⚠️ `isDev` 必须来自 Rust 的 `buildInfo`
 *
 * 不许用 `import.meta.env.DEV`（两个开关可以任意混搭，混错了不报错）——
 * 见 `ipc/contract.ts::buildInfo`。也不许用 `shell.svelte.ts` 里那个
 * 同名的 `isDev`（那个说的是「当前停没停在 dev 面板」，跟构建模式无关）。
 *
 * @param raw          后端给的错误原文（`ChatMessage.error`）
 * @param isDev        构建模式；`null` = 读不到（`platform/build-mode.ts`）
 * @param fallbackText release / 拿不准时显示的兜底文案（`t().chat.errorUnknown`）
 */
export function displayError(
  raw: string | undefined | null,
  isDev: boolean | null,
  fallbackText: string,
): ErrorDisplay {
  const text = (raw ?? "").trim();

  // ① dev：原样透出 —— 开发者要的是「到底哪错了」
  if (isDev === true && text) return { text, redacted: false };

  // ② release / 未知 / 空原文：统一兜底
  //
  // ⚠️ 空原文也走这里：一个空的红色 `✕` 什么都不说，
  //    比兜底文案更让人困惑（「它失败了，但连它自己都不知道为什么」）。
  return { text: fallbackText, redacted: true };
}
