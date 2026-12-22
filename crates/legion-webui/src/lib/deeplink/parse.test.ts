import { describe, expect, it } from "vitest";
import {
  MAX_JSON_LENGTH,
  MAX_URL_LENGTH,
  parseDeepLink,
  type McpInstallDraft,
} from "./parse";

/** 拼一条 `legion://mcp/install?json=…`（跟网页上「安装按钮」的 href 同一套拼法） */
function jsonLink(obj: unknown): string {
  return `legion://mcp/install?json=${encodeURIComponent(JSON.stringify(obj))}`;
}

function draftOf(raw: string): McpInstallDraft | null {
  const a = parseDeepLink(raw);
  return a && a.kind === "mcp-install" ? a.draft : null;
}

describe("legion:// 深链解析 —— mcp/install?json=", () => {
  it("标准 mcpServers JSON：原样交回文本（百分号解码一次）", () => {
    const body = { mcpServers: { gitea: { url: "https://gitea.example/mcp" } } };
    const d = draftOf(jsonLink(body));
    expect(d).toEqual({ kind: "json", text: JSON.stringify(body) });
  });

  it("stdio 形态（command + args）也认 —— 解析层不替 parseMcpJson 干活", () => {
    const body = { mcpServers: { fs: { command: "npx", args: ["-y", "@x/y"] } } };
    const d = draftOf(jsonLink(body));
    expect(d?.kind).toBe("json");
    if (d?.kind === "json") {
      // 交给对话框的 JSON 页签 → 同一个 parseMcpJson；这里只看文本没被改
      expect(JSON.parse(d.text)).toEqual(body);
    }
  });

  it("含 `&` `=` `#` 的 JSON 不会被 query 切坏（必须 encodeURIComponent）", () => {
    const body = { mcpServers: { weird: { command: "echo", args: ["a&b=c#d"] } } };
    expect(draftOf(jsonLink(body))).toEqual({
      kind: "json",
      text: JSON.stringify(body),
    });
  });

  it("JSON 文本坏了 —— 照样交回去（由对话框显示错误，解析层不静默吞）", () => {
    const raw = `legion://mcp/install?json=${encodeURIComponent("{not json")}`;
    expect(draftOf(raw)).toEqual({ kind: "json", text: "{not json" });
  });

  it("空 json ⇒ null", () => {
    expect(parseDeepLink("legion://mcp/install?json=")).toBeNull();
    expect(parseDeepLink("legion://mcp/install?json=%20%20")).toBeNull();
  });

  it("json 超长 ⇒ null（防把巨串塞进命令行）", () => {
    const big = "x".repeat(MAX_JSON_LENGTH + 1);
    expect(parseDeepLink(`legion://mcp/install?json=${big}`)).toBeNull();
  });
});

describe("legion:// 深链解析 —— mcp/install?url=", () => {
  it("远程地址 + name", () => {
    const raw = `legion://mcp/install?url=${encodeURIComponent("https://mcp.example.com/sse")}&name=my-remote`;
    expect(draftOf(raw)).toEqual({
      kind: "remote",
      name: "my-remote",
      url: "https://mcp.example.com/sse",
    });
  });

  it("name 可以不给 ⇒ 空串（提交时被名称必填拦住）", () => {
    const raw = `legion://mcp/install?url=${encodeURIComponent("http://127.0.0.1:3000/mcp")}`;
    expect(draftOf(raw)).toEqual({
      kind: "remote",
      name: "",
      url: "http://127.0.0.1:3000/mcp",
    });
  });

  it("name 会 trim + 截断到 MAX_NAME_LENGTH", () => {
    const long = "  " + "a".repeat(200) + "  ";
    const raw = `legion://mcp/install?url=${encodeURIComponent("https://x.test/mcp")}&name=${encodeURIComponent(long)}`;
    const d = draftOf(raw);
    expect(d?.kind).toBe("remote");
    if (d?.kind === "remote") expect(d.name).toBe("a".repeat(64));
  });

  it("不是 http(s) 的 url 一律拒（javascript: / file: / data:）", () => {
    for (const bad of ["javascript:alert(1)", "file:///C:/x.exe", "data:text/html,x"]) {
      expect(
        parseDeepLink(`legion://mcp/install?url=${encodeURIComponent(bad)}`),
      ).toBeNull();
    }
  });

  it("json 和 url 都给 ⇒ json 优先", () => {
    const raw = `legion://mcp/install?json=${encodeURIComponent("{}")}&url=${encodeURIComponent("https://x.test/mcp")}`;
    expect(draftOf(raw)).toEqual({ kind: "json", text: "{}" });
  });
});

describe("legion:// 深链解析 —— 不认识的一律 null", () => {
  it("不是 legion scheme（https / 别的）", () => {
    expect(parseDeepLink("https://example.com/mcp/install?json=%7B%7D")).toBeNull();
    expect(parseDeepLink("vscode://mcp/install?json=%7B%7D")).toBeNull();
  });

  it("legion:// 里别的路由：ask / 空 host / 别的 path", () => {
    expect(parseDeepLink("legion://ask")).toBeNull();
    expect(parseDeepLink("legion://mcp")).toBeNull();
    expect(parseDeepLink("legion://mcp/other?json=%7B%7D")).toBeNull();
    expect(parseDeepLink("legion://other/install?json=%7B%7D")).toBeNull();
  });

  it("mcp/install 但没带参数", () => {
    expect(parseDeepLink("legion://mcp/install")).toBeNull();
  });

  it("空白 / 乱串 / 空串", () => {
    expect(parseDeepLink("")).toBeNull();
    expect(parseDeepLink("   ")).toBeNull();
    expect(parseDeepLink("not a url")).toBeNull();
  });

  it("整条 URL 超长 ⇒ null", () => {
    const pad = "a".repeat(MAX_URL_LENGTH + 10);
    expect(parseDeepLink(`legion://mcp/install?name=${pad}`)).toBeNull();
  });

  it("大小写 / 末尾斜杠是宽容的（URL 归一 + 去尾斜杠）", () => {
    const ok = "legion://MCP/Install/?json=%7B%7D";
    expect(draftOf(ok)).toEqual({ kind: "json", text: "{}" });
  });
});
