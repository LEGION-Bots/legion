/**
 * 「题词」安装模式（#1604 + 补全字段）的纯函数 —— 拼题词 + 定收件人 + 规划发送。
 *
 * ## 这条路的语义
 *
 * 表单 / JSON 是「前端自己把配置写进 toml」；题词是「**把活儿交给 agent**」：
 * 前端把 registry 里这条 server 的信息拼成一段可编辑的文字，点「安装」就把
 * 这段文字当一条**用户消息**发给选中的 agent（`agentSubmitMessage`），由它
 * 自己去装。
 *
 * ⚠️ 所以这条路上**不能**调 `installMcpServer` —— 那是表单 / JSON 两态的事
 * （`store.svelte.ts` 的 `install()` 是全仓唯一一处 `installMcpServer`）。
 *
 * ## 拼什么：按 agent 干活要回答的四件事
 *
 * | 问题 | 字段 |
 * |---|---|
 * | ① 是哪个 server | `name` / `title` / `version` / `description` |
 * | ② 去哪看教程（装不上时） | `homeUrl`（websiteUrl）/ `repositoryUrl`（源码） |
 * | ③ 怎么连 | `install`（remote: url + 传输；package: registryType + identifier + runtimeHint + transport + args） |
 * | ④ 连之前填什么 | `env[]`（环境变量 / HTTP 请求头，必填？密钥？说明） |
 *
 * 其余字段**有就拼、没有就跳过** —— 不编空行、不编默认值。
 * `websiteUrl` / `repositoryUrl` 只要 registry 给了就一定拼（教程在那；实测
 * registry 条目常缺其中一个，缺了就跳过那一行，不因此拒绝这条题词）。
 *
 * ## 为什么拼文本 + 选收件人放这里（而不是写在组件里）
 *
 * 组件（`.svelte`）进不了 vitest —— 只有纯函数能被单测钉住。
 * 文案不写死在这里：调用方把 i18n 的 mcp 消息对象传进来（zh / en 共用这一段逻辑）。
 */

import type { EnvSpec, HubEntry } from "./hub/types";
import { isDgcTokenAuth, packageCommand } from "./model";

/** 题词要用到的字段（都来自 registry 条目归一化后的 `HubEntry`） */
export type PromptFields = Pick<
  HubEntry,
  | "name"
  | "title"
  | "version"
  | "homeUrl"
  | "repositoryUrl"
  | "description"
  | "install"
  | "env"
  | "auth"
  | "icon"
>;

/** 本地包那条题词要的一组值（传给 `installPromptPackage` 这个 i18n 函数） */
export type PromptPackageParts = {
  registryType: string;
  identifier: string;
  transport?: string;
  runtimeHint?: string;
};

/**
 * 题词要用的 i18n 片段（命名跟 `zh.mcp` 的 key 一一对应 ⇒ 直接传 `t().mcp`）。
 *
 * ⚠️ 行首标签（`名称：` / `Name: `）的标点归各语言文案自己管，这里不做
 * 「标签 + 冒号」的二次拼接。
 */
export type InstallPromptMessages = {
  installPromptHeading: string;
  installPromptName: string;
  installPromptTitle: string;
  installPromptVersion: string;
  installPromptHome: string;
  installPromptRepo: string;
  installPromptDesc: string;
  installPromptConnect: string;
  /** 远程连接的描述：`(作者原词传输, url)`；`streamable-http` 由纯函数还原 */
  installPromptRemote: (transport: string, url: string) => string;
  /** 本地包的描述 */
  installPromptPackage: (p: PromptPackageParts) => string;
  /** 本地包启动命令行的标签（命令本身由 `packageCommand` 拼） */
  installPromptCommand: string;
  installPromptFillHeading: string;
  installPromptFillNone: string;
  installPromptKindEnv: string;
  installPromptKindHeader: string;
  installPromptRequired: string;
  installPromptOptional: string;
  installPromptSecret: string;
  installPromptEnvItem: (kind: string, name: string, flags: string[], desc?: string) => string;
  installPromptAuth: (auth: string) => string;
  /** `auth === "dgc-token"` 时追加：告诉 agent 安装时传 `dgcCredential: true`（#1657） */
  installPromptDgcCredentialNote: string;
  /** 条目带图标时追加：告诉 agent 安装时把 icon URL 原样传给 `icon` 参数 */
  installPromptIconNote: (url: string) => string;
  /** 选「公共」时追加的那段（点名装到公共） */
  installPromptPublicNote: string;
};

/**
 * `description` / env 说明都是**开放投稿的外部文本** —— 会进另一个 agent 的
 * prompt。压缩成一行并截断，别让一整篇长文或换行列表撑进题词。
 */
const MAX_TEXT = 200;

function oneLine(v: string | undefined, max: number): string | undefined {
  const s = v?.replace(/\s+/g, " ").trim();
  if (!s) return undefined;
  return s.length > max ? s.slice(0, max) + "…" : s;
}

/**
 * 把 registry 条目拼成一段题词。
 *
 * ⚠️ 缺字段就**不拼那一行** —— 不编一个空「主页：」出来。
 * `name` 归一化时是必填的（没有 name 的条目根本进不了 `HubEntry`）。
 */
export function buildInstallPrompt(
  e: PromptFields,
  forPublic: boolean,
  m: InstallPromptMessages,
): string {
  const lines: string[] = [m.installPromptHeading, "", m.installPromptName + e.name];

  const title = e.title?.trim();
  if (title) lines.push(m.installPromptTitle + title);

  // `version` 拿不到时归一化写 "unknown"（诚实兜底）—— 题词里不把它当版本号拼出来
  const version = e.version?.trim();
  if (version && version !== "unknown") lines.push(m.installPromptVersion + version);

  const home = e.homeUrl?.trim();
  if (home) lines.push(m.installPromptHome + home);

  const repo = e.repositoryUrl?.trim();
  if (repo) lines.push(m.installPromptRepo + repo);

  const desc = oneLine(e.description, MAX_TEXT);
  if (desc) lines.push(m.installPromptDesc + desc);

  const connect = installLines(e.install, m);
  lines.push("", ...connect);

  if (e.env.length === 0) {
    lines.push(m.installPromptFillNone);
  } else {
    lines.push(m.installPromptFillHeading);
    for (const spec of e.env) lines.push(envItem(spec, m));
  }

  const auth = e.auth?.trim();
  if (auth) lines.push(m.installPromptAuth(auth));
  // #1657：dgc 自营条目 —— agent 装时要传 `dgcCredential: true`，不传 = false ⇒ 不注头。
  if (isDgcTokenAuth(auth)) lines.push(m.installPromptDgcCredentialNote);
  // ⭐ registry 条目带图标 ⇒ 让 agent 装时把 URL 原样传 `icon`，落进 toml `icon`
  const icon = e.icon?.trim();
  if (icon) lines.push(m.installPromptIconNote(icon));

  if (forPublic) lines.push("", m.installPromptPublicNote);
  return lines.join("\n");
}

/**
 * 连接方式（可能不止一行）：
 * - remote → 一行「连接方式：远程 …」
 * - package → 「连接方式：本地包 …」+「启动命令：<整行>」
 *
 * 为什么要单独一行启动命令：`runtimeArguments`（如 `-y -p sculta-3d`）
 * 是给启动器的，拼丢了的后果是 agent 拼出 `npx -y sculta-3d` 或
 * `npx -y sculta-mcp`，包名/入口错一个就装不起来。命令跟表单预填共用
 * `packageCommand` —— 同一套拼法只写一份。
 */
function installLines(install: PromptFields["install"], m: InstallPromptMessages): string[] {
  if (install.kind === "remote") {
    const word = install.transport === "http" ? "streamable-http" : install.transport;
    return [m.installPromptConnect + m.installPromptRemote(word, install.url)];
  }
  return [
    m.installPromptConnect +
      m.installPromptPackage({
        registryType: install.registryType,
        identifier: install.identifier,
        transport: install.transport,
        runtimeHint: install.runtimeHint,
      }),
    m.installPromptCommand + packageCommand(install),
  ];
}

function envItem(spec: EnvSpec, m: InstallPromptMessages): string {
  const kind = spec.kind === "header" ? m.installPromptKindHeader : m.installPromptKindEnv;
  const flags = [spec.required ? m.installPromptRequired : m.installPromptOptional];
  if (spec.secret) flags.push(m.installPromptSecret);
  return m.installPromptEnvItem(kind, spec.name, flags, oneLine(spec.description, MAX_TEXT));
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
  if (!r.ok) return { ok: false, reason: r.reason };
  return { ok: true, agentId: r.agentId, text, forPublic: input.owner === null };
}
