/**
 * 「题词」安装模式（#1604 + 补全字段）的判据。
 *
 * 两部分：
 * - 纯函数（拼题词 / 选收件人 / 规划发送）—— 真跑
 * - `InstallDialog.svelte` 源码守卫 —— 只钉「改回去就没了」的形状
 *   （组件进不了 vitest；真交互在快通道用真鼠标点过，见交付记录）
 *
 * ⚠️ 源码守卫先 `stripComments` —— 注释里提到某个词就把判据骗过去，本仓真发生过。
 */
// @ts-expect-error —— TS2307：仓库没装 @types/node，运行时存在
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { zh } from "../i18n/messages/zh";
import {
  buildInstallPrompt,
  planPromptSend,
  promptRecipient,
  type PromptFields,
} from "./installPrompt";

/** 直接传 i18n 的 mcp 消息对象（跟 InstallDialog 的 `t().mcp` 同一条路） */
const M = zh.mcp;

const remoteEntry: PromptFields = {
  name: "com.excalidraw/excalidraw",
  title: "Excalidraw白板",
  version: "0.3.2",
  homeUrl: "https://plus.excalidraw.com/docs/mcp",
  repositoryUrl: "https://github.com/excalidraw/excalidraw-mcp",
  description: "excalidraw 是一款开源免费的虚拟白板。",
  install: {
    kind: "remote",
    url: "https://excalidraw-mcp-app.vercel.app/mcp",
    transport: "http",
  },
  env: [],
};

describe("buildInstallPrompt：按 agent 需要的四件事拼题词", () => {
  it("远程条目 + 公共：身份 / 教程（主页+源码）/ 连接方式 / 无要填的都拼出来", () => {
    const text = buildInstallPrompt(remoteEntry, true, M);
    expect(text).toBe(
      [
        "帮我安装这个 MCP server：",
        "",
        "名称：com.excalidraw/excalidraw",
        "标题：Excalidraw白板",
        "版本：0.3.2",
        "主页：https://plus.excalidraw.com/docs/mcp",
        "源码：https://github.com/excalidraw/excalidraw-mcp",
        "简介：excalidraw 是一款开源免费的虚拟白板。",
        "",
        "连接方式：远程 streamable-http → https://excalidraw-mcp-app.vercel.app/mcp",
        "装前要填：无（registry 未声明）",
        "",
        "装到公共（所有 agent 共用一份配置）。",
      ].join("\n"),
    );
  });

  it("⭐ 远程传输还原作者原词：归一化的 http ⇒ 题词里是 streamable-http；sse ⇒ sse", () => {
    const httpText = buildInstallPrompt(remoteEntry, false, M);
    expect(httpText).toContain("远程 streamable-http → https://excalidraw-mcp-app.vercel.app/mcp");
    expect(httpText).not.toContain("远程 http →");
    const sseText = buildInstallPrompt(
      {
        ...remoteEntry,
        install: { kind: "remote", url: "https://x.example.com/sse", transport: "sse" },
      },
      false,
      M,
    );
    expect(sseText).toContain("连接方式：远程 sse → https://x.example.com/sse");
  });

  it("⭐ 本地包（sculta 真形状）：拼 registryType · identifier + transport + runtimeHint，并单起一行「启动命令」", () => {
    const text = buildInstallPrompt(
      {
        name: "com.sculta/sculta",
        title: "Sculta",
        version: "1.0.0",
        repositoryUrl: "https://github.com/wrong-nebula/sculta",
        description: "3D 建模引擎",
        install: {
          kind: "package",
          registryType: "npm",
          identifier: "sculta-3d",
          transport: "stdio",
          runtimeHint: "npx",
          runtimeArgs: ["-y", "-p", "sculta-3d"],
          args: ["sculta-mcp"],
        },
        env: [],
      },
      false,
      M,
    );
    expect(text).toContain("连接方式：本地包 npm · sculta-3d（stdio，用 npx 启动）");
    // ⭐ runtimeArguments（-y -p sculta-3d）不能丢 —— 丢了这句就成了装不起来的命令
    expect(text).toContain("启动命令：npx -y -p sculta-3d sculta-mcp");
    // 没给的字段不出现
    expect(text).not.toContain("主页");
  });

  it("本地包只有 identifier（registry 没有任何 args）⇒ 回老行为，不多拼字段", () => {
    const text = buildInstallPrompt(
      {
        ...remoteEntry,
        install: {
          kind: "package",
          registryType: "npm",
          identifier: "@playwright/mcp",
        },
        env: [],
      },
      false,
      M,
    );
    expect(text).toContain("连接方式：本地包 npm · @playwright/mcp");
    expect(text).toContain("启动命令：npx -y @playwright/mcp");
  });

  it("本地包 runtimeHint 缺失 + 有 runtimeArgs ⇒ 按 registryType 默认启动器拼，不编 runtimeHint 描述", () => {
    const text = buildInstallPrompt(
      {
        ...remoteEntry,
        install: {
          kind: "package",
          registryType: "pypi",
          identifier: "some-mcp",
          args: ["--stdio"],
        },
        env: [],
      },
      false,
      M,
    );
    expect(text).toContain("连接方式：本地包 pypi · some-mcp");
    expect(text).toContain("启动命令：uvx some-mcp --stdio");
    expect(text).not.toContain("用 uvx 启动");
  });

  it("阴性对照：缺 title / homeUrl / repositoryUrl / 未知版本 / 空简介 ⇒ 都不拼那一行", () => {
    const text = buildInstallPrompt(
      {
        name: "ai.example/bar",
        version: "unknown",
        description: "   ",
        install: { kind: "remote", url: "https://bar.example.com/mcp", transport: "http" },
        env: [],
      },
      false,
      M,
    );
    expect(text).toBe(
      [
        "帮我安装这个 MCP server：",
        "",
        "名称：ai.example/bar",
        "",
        "连接方式：远程 streamable-http → https://bar.example.com/mcp",
        "装前要填：无（registry 未声明）",
      ].join("\n"),
    );
    expect(text).not.toMatch(/标题：|主页：|源码：|简介：|版本：/);
  });

  it("只有主页没源码 / 只有源码没主页 ⇒ 各自照拼（缺一不丢另一）", () => {
    const homeOnly = buildInstallPrompt(
      { ...remoteEntry, repositoryUrl: undefined },
      false,
      M,
    );
    expect(homeOnly).toContain("主页：https://plus.excalidraw.com/docs/mcp");
    expect(homeOnly).not.toContain("源码");
    const repoOnly = buildInstallPrompt({ ...remoteEntry, homeUrl: undefined }, false, M);
    expect(repoOnly).toContain("源码：https://github.com/excalidraw/excalidraw-mcp");
    expect(repoOnly).not.toContain("主页");
  });

  it("⭐ 装前要填：env 与 header 分开渲染，带必填/可选 + 密钥 + 作者说明", () => {
    const text = buildInstallPrompt(
      {
        ...remoteEntry,
        env: [
          {
            name: "TUSHARE_TOKEN",
            description: "去 tushare.pro 个人页拿",
            required: true,
            secret: true,
            kind: "env",
          },
          { name: "API_BASE", required: false, secret: false, kind: "env" },
          {
            name: "Authorization",
            description: "Bearer <token>",
            required: true,
            secret: true,
            kind: "header",
          },
        ],
      },
      false,
      M,
    );
    expect(text).toContain(
      [
        "装前要填：",
        "- 环境变量 TUSHARE_TOKEN（必填 · 密钥） —— 去 tushare.pro 个人页拿",
        "- 环境变量 API_BASE（可选）",
        "- HTTP 请求头 Authorization（必填 · 密钥） —— Bearer <token>",
      ].join("\n"),
    );
    expect(text).not.toContain("装前要填：无");
  });

  it("auth 有就拼，并写明只是注册表标注（不当判据）", () => {
    const text = buildInstallPrompt({ ...remoteEntry, auth: "OAuth" }, false, M);
    expect(text).toContain("注册表标注：鉴权 OAuth（仅参考，实际以连接结果为准）");
    expect(buildInstallPrompt(remoteEntry, false, M)).not.toContain("注册表标注");
  });

  it("#1657：auth === dgc-token 时题词里点名传 dgcCredential: true（别人不拼）", () => {
    const dgc = buildInstallPrompt({ ...remoteEntry, auth: "dgc-token" }, false, M);
    expect(dgc).toContain("dgcCredential: true");
    // 负控：OAuth / 无 auth 都不该出现这句
    expect(buildInstallPrompt({ ...remoteEntry, auth: "OAuth" }, false, M)).not.toContain("dgcCredential");
    expect(buildInstallPrompt(remoteEntry, false, M)).not.toContain("dgcCredential");
    // 大小写不模糊：Dgc-Token 不是 dgc-token
    expect(buildInstallPrompt({ ...remoteEntry, auth: "Dgc-Token" }, false, M)).not.toContain("dgcCredential");
  });

  it("⭐ 条目带 icon：题词里点名把图标 URL 传给 icon 参数；没有就不拼那一行", () => {
    const withIcon = buildInstallPrompt(
      { ...remoteEntry, icon: "https://example.test/icon.png" },
      false,
      M,
    );
    expect(withIcon).toContain("https://example.test/icon.png");
    expect(withIcon).toContain("icon");
    // 负控：没图标 ⇒ 不出现这句（也不该编一个空行）
    expect(buildInstallPrompt(remoteEntry, false, M)).not.toContain("图标：");
  });

  it("简介 / env 说明是外部文本：压成一行、超 200 字截断", () => {
    const long = "第一行\n第二行 " + "x".repeat(300);
    const text = buildInstallPrompt(
      {
        ...remoteEntry,
        description: long,
        env: [
          { name: "X", description: "a\nb", required: false, secret: false, kind: "env" },
        ],
      },
      false,
      M,
    );
    const descLine = text.split("\n").find((l) => l.startsWith("简介："))!;
    expect(descLine).not.toContain("\n");
    expect(descLine).toContain("第一行 第二行");
    expect(descLine.endsWith("…")).toBe(true);
    expect(descLine.length).toBeLessThanOrEqual("简介：".length + 201);
    expect(text).toContain("- 环境变量 X（可选） —— a b");
  });

  it("选具体 agent（非公共）：不出现「装到公共」那句", () => {
    const text = buildInstallPrompt(remoteEntry, false, M);
    expect(text).not.toContain("装到公共");
    expect(text).toContain("名称：com.excalidraw/excalidraw");
  });
});

describe("promptRecipient：发给谁", () => {
  it("选了具体 agent ⇒ 发给它", () => {
    expect(promptRecipient("adai", "alex")).toEqual({ ok: true, agentId: "adai" });
  });

  it("选「公共」（owner=null）⇒ 发给总管（org.toml 的 chief_of_staff）", () => {
    expect(promptRecipient(null, "alex")).toEqual({ ok: true, agentId: "alex" });
  });

  it("选「公共」但没总管 ⇒ no-chief（不悄悄改发给别人）", () => {
    expect(promptRecipient(null, null)).toEqual({ ok: false, reason: "no-chief" });
  });
});

describe("planPromptSend：点「安装」= 发一条 agentSubmitMessage 的参数", () => {
  it("选公共 + 总管 alex ⇒ agentId=alex、forPublic=true、文本去掉首尾空白", () => {
    expect(planPromptSend({ owner: null, chiefId: "alex", text: "  帮我装 foo  \n" })).toEqual({
      ok: true,
      agentId: "alex",
      text: "帮我装 foo",
      forPublic: true,
    });
  });

  it("选具体 agent ⇒ agentId=它、forPublic=false", () => {
    expect(planPromptSend({ owner: "adai", chiefId: "alex", text: "帮我装 foo" })).toEqual({
      ok: true,
      agentId: "adai",
      text: "帮我装 foo",
      forPublic: false,
    });
  });

  it("空题词 ⇒ empty（不把空消息发出去）", () => {
    expect(planPromptSend({ owner: null, chiefId: "alex", text: "   \n" })).toEqual({
      ok: false,
      reason: "empty",
    });
  });

  it("公共但没总管 ⇒ no-chief", () => {
    expect(planPromptSend({ owner: null, chiefId: null, text: "帮我装 foo" })).toEqual({
      ok: false,
      reason: "no-chief",
    });
  });
});

/* ───────────────────────── 源码守卫 ───────────────────────── */

const dialogSrc = () => readFileSync(new URL("./InstallDialog.svelte", import.meta.url), "utf8");

/** 去注释，免得注释里提到某个词就把判据骗过去 */
function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

describe("InstallDialog 源码守卫（#1604）", () => {
  it("三个 tab：题词 / 表单 / JSON，且值受控于单一 `mode`（不再是布尔 jsonMode）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toContain('data-testid="mcp-install-tab-prompt"');
    expect(p).toContain('data-testid="mcp-install-tab-form"');
    expect(p).toContain('data-testid="mcp-install-tab-json"');
    expect(p).toMatch(/<Tabs\.Root\s+value=\{mode\}/);
    expect(p).not.toMatch(/\bjsonMode\b/);
  });

  it("题词 tab 只在有 registry 条目时出现（`{#if entry}` 包住 prompt trigger）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toMatch(/\{#if entry\}\s*<Tabs\.Trigger value="prompt"/);
  });

  it("编辑态没有题词 tab：Tabs 整块在 `{#if !editServer}` 里", () => {
    const p = stripComments(dialogSrc());
    const tabsAt = p.indexOf("<Tabs.Root");
    const guardAt = p.lastIndexOf("{#if !editServer}", tabsAt);
    expect(guardAt).toBeGreaterThan(-1);
    // `{#if !editServer}` 和 tabs 之间没有闭合（`{/if}`）把它截断
    expect(p.slice(guardAt, tabsAt)).not.toContain("{/if}");
  });

  it("点「发给 agent」走 `agentSubmitMessage`（agentId + text 来自 planPromptSend）", () => {
    const p = stripComments(dialogSrc());
    const start = p.indexOf("async function submitPrompt");
    const end = p.indexOf("function applyJson");
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const body = p.slice(start, end);
    expect(body).toContain('ipc.call("agentSubmitMessage"');
    expect(body).toContain("agentId: plan.agentId");
    expect(body).toContain("text: plan.text");
    expect(body).toContain("planPromptSend(");
  });

  it("题词这条路**不调 installMcpServer**（不落 ~/.legion/mcp/*.toml）", () => {
    const p = stripComments(dialogSrc());
    // 整个组件里都不该出现 installMcpServer
    expect(p).not.toContain("installMcpServer");
    const start = p.indexOf("async function submitPrompt");
    const end = p.indexOf("function applyJson");
    const promptBody = p.slice(start, end);
    expect(promptBody).not.toMatch(/mcpStore\.install\s*\(/);
    // 阳性对照：表单态的 submit 确实调了 mcpStore.install（切片不是空的/错的）
    const submitBody = p.slice(p.indexOf("async function submit("), start);
    expect(submitBody).toMatch(/mcpStore\.install\s*\(/);
  });

  it("题词态用的是同一个 ownerToggle snippet（不抄第二份）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toContain("{#snippet ownerToggle()}");
    // 两处 render：题词态 + 表单态
    expect(p.match(/\{@render ownerToggle\(\)\}/g)?.length).toBe(2);
  });

  it("promptFor 直接把 t().mcp 传给 buildInstallPrompt（改回三个字段的旧标签就会挂）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toContain("buildInstallPrompt(e, forPublic, t().mcp)");
  });

  it("表单预填走 packageCommand(e.install)（改回 suggestCommand 就会丢 runtimeArgs）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toContain("cmdLine = packageCommand(e.install)");
    expect(p).not.toContain("suggestCommand(");
  });

  it("#1657：安装请求带 dgcCredential，值来自 isDgcTokenAuth(entry?.auth)", () => {
    const p = stripComments(dialogSrc());
    const at = p.indexOf("const req: McpInstallRequest");
    expect(at).toBeGreaterThan(-1);
    const body = p.slice(at, p.indexOf("mcpStore.install(", at));
    expect(body).toContain("dgcCredential: isDgcTokenAuth(entry?.auth)");
  });

  it("⭐ 安装请求带 icon，值来自 registry 条目 entry?.icon", () => {
    const p = stripComments(dialogSrc());
    const at = p.indexOf("const req: McpInstallRequest");
    const body = p.slice(at, p.indexOf("mcpStore.install(", at));
    expect(body).toContain("icon: entry?.icon ?? null");
  });
});
