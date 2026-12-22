/**
 * ⭐⭐ 伙伴「通信」tab 的 **MCP 通道投影**（#1229 ④，煊 2026-12-22 定）
 *
 * 纯函数：**从 `mcpStore.installed` 自己筛**，不加接口、不加新界面。
 *
 * ## ⚠️ 这里筛的是一个「候选」，不是状态
 *
 * 「命中」只回答「这个 server 的工具面像一条邮件通道」。
 * 「真的装配起来了吗」是另一件事 —— 拿不到锁 / channel 名撞了 / 公共装被拒
 * 都会命中。（装配层的判据在 `crates/legion-webui/src-tauri/src/mcp_mail_channels.rs`。）
 * ⇒ 界面上这几行是**入口**不是状态：不写「已连接」。
 *
 * ## ⚠️ `tools` 只在 `status === "ready"` 时有
 *
 * 没起 / 挂了的时候 `tools` 是空数组 ⇒ 按 tools 筛，一条通道在**自己挂掉那一刻**
 * 从列表里消失，看着像从来没装过。所以这一段只叫「现在连上的 MCP 通道」，
 * 空态不许写「你没装通道」（权威的「装没装」在 MCP 面板）。
 */

import type { McpServerView } from "$lib/ipc/contract";

/**
 * 契约要的三个工具名（`docs/plans/1229-mcp-mail-channel.md`）。
 *
 * ⚠️ 跟 Rust 侧 `legion_mail::adapter::mcp::{TOOL_STATUS, TOOL_POLL, TOOL_SEND}`
 *    是**同一份契约的字面量**。改契约要两边一起改（没有共享的常量源 —— 前端读不到 Rust 常量）。
 *
 * `mail_identity` 不在里面：规范里它是可选的，缺 = 不声明身份。
 */
export const MAIL_CHANNEL_TOOLS = ["mail_status", "mail_poll", "mail_send"] as const;

/**
 * 这个 server 此刻像不像一条邮件通道：**起来了 + 三个工具都在**。
 *
 * ⚠️ `status === "ready"` 是必查项 —— 不查的话，一个 `status: "failed"` 但
 *    `tools` 还留着上次的数组的 server 会被当成通道（`listMcpServers` 现在
 *    没这样做，但这不是我们能假设的事）。
 */
export function isMailChannel(server: Pick<McpServerView, "status" | "tools">): boolean {
  if (server.status !== "ready") return false;
  const names = server.tools.map((t) => t.name);
  return MAIL_CHANNEL_TOOLS.every((want) => names.includes(want));
}

/**
 * 「投给这个伙伴的 MCP 通道」—— 通信 tab 上要列的那几行。
 *
 * 判据（跟装配层 `judge_servers` 对齐）：
 *
 * | 问题 | 判据 | 不平了 |
 * |---|---|---|
 * | 这就是**这个伙伴**的通道吗 | `owner === agentId` | 不列（别的伙伴的行不在这一页；公共装装配层本来也拒） |
 * | 人把它关了吗 | `enabled` | 不列（关了的不是通道） |
 * | 盘上真有这份配置吗 | `configPresent` | 不列（跟 MCP 已安装列表同一口径：内存里的幽灵条目不出现在给人的界面） |
 * | 此刻连上了吗 + 工具面像通道吗 | `isMailChannel` | 不列（见文件头第二段） |
 *
 * 顺序保持后端给的顺序（它自己按 id 排好）—— 不重排，免得列表在起停之间跳。
 */
export function mailChannelsOf(servers: McpServerView[], agentId: string): McpServerView[] {
  return servers.filter(
    (s) =>
      s.owner === agentId && s.enabled && s.configPresent && isMailChannel(s),
  );
}
