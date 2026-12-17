/**
 * 「题词」安装模式（#1604）的纯函数 —— 拼题词 + 定收件人 + 规划发送。
 *
 * ## 这条路的语义
 *
 * 表单 / JSON 是「前端自己把配置写进 toml」；题词是「**把活儿交给 agent**」：
 * 前端只把 registry 里这条 server 的 `name` / `title` / `websiteUrl` 拼成一段
 * 可编辑的文字，点「安装」就把这段文字当一条**用户消息**发给选中的 agent
 * （`agentSubmitMessage`），由它自己去装。
 *
 * ⚠️ 所以这条路上**不能**调 `installMcpServer` —— 那是表单 / JSON 两态的事
 * （`store.svelte.ts` 的 `install()` 是全仓唯一一处 `installMcpServer`）。
 *
 * ## 为什么拼文本 + 选收件人放这里（而不是写在组件里）
 *
 * 组件（`.svelte`）进不了 vitest —— 只有纯函数能被单测钉住。
 * 文案不写死在这里：调用方把 i18n 的标签传进来（zh / en 共用这一段逻辑）。
 */

import type { HubEntry } from "./hub/types";

/** 题词只取这三个字段（都来自 registry 条目归一化后的 `HubEntry`） */
export type PromptFields = Pick<HubEntry, "name" | "title" | "homeUrl">;

/**
 * 题词的 i18n 片段。
 *
 * ⚠️ `name` / `title` / `home` 是**带冒号的行首**（zh 是全角「：」，en 是 ": "）——
 * 拼法交给各语言自己的文案，这里不做「标签 + 冒号」的二次拼接。
 */
export type InstallPromptLabels = {
  /** 开头那句 */
  heading: string;
  name: string;
  title: string;
  home: string;
  /** 选「公共」时追加的那段（点名装到公共） */
  publicNote: string;
};

/**
 * 把 registry 条目拼成一段题词。
 *
 * ⚠️ `title` / `homeUrl` **缺就不拼那一行** —— 不编一个空「主页：」出来
 * （registry 条目 88/100 有 websiteUrl，剩下 12 条没有）。
 * `name` 归一化时是必填的（没有 name 的条目根本进不了 `HubEntry`）。
 */
export function buildInstallPrompt(
  e: PromptFields,
  forPublic: boolean,
  L: InstallPromptLabels,
): string {
  const lines = [L.heading, "", L.name + e.name];
  const title = e.title?.trim();
  if (title) lines.push(L.title + title);
  const home = e.homeUrl?.trim();
  if (home) lines.push(L.home + home);
  if (forPublic) lines.push("", L.publicNote);
  return lines.join("\n");
}

export type PromptRecipient = { ok: true; agentId: string } | { ok: false; reason: "no-chief" };

/**
 * 题词要发给谁：选了具体 agent 就发给他；选「公共」(`owner === null`) ⇒ 发给总管。
 *
 * ⚠️ 没有总管 ⇒ 返回 `no-chief`（调用方报错、**不悄悄改发给别的 agent**）。
 */
export function promptRecipient(owner: string | null, chiefId: string | null): PromptRecipient {
  if (owner) return { ok: true, agentId: owner };
  return chiefId ? { ok: true, agentId: chiefId } : { ok: false, reason: "no-chief" };
}

export type PromptSendPlan =
  | { ok: true; agentId: string; text: string; forPublic: boolean }
  | { ok: false; reason: "empty" | "no-chief" };

/**
 * 点「安装」（题词态）那一刻要发什么、发给谁。
 *
 * 返回的是**要调 `agentSubmitMessage` 的参数**（`agentId` + `text`），
 * 不是安装请求 —— 这条路上没有 `installMcpServer`。
 */
export function planPromptSend(input: {
  owner: string | null;
  chiefId: string | null;
  text: string;
}): PromptSendPlan {
  const text = input.text.trim();
  if (!text) return { ok: false, reason: "empty" };
  const r = promptRecipient(input.owner, input.chiefId);
  if (!r.ok) return { ok: false, reason: "no-chief" };
  return { ok: true, agentId: r.agentId, text, forPublic: input.owner === null };
}
