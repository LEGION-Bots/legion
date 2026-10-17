import type { IpcAdapter, UnlistenFn } from "./types";
import type { CommandArgs, CommandName, CommandResult, EventName, EventPayload } from "./types";

/**
 * ⭐ **HTTP 适配器** —— 让同一份 viewer 跑在**外部浏览器窗口**里。
 *
 * ## 为什么需要（v4 架构图）
 *
 * `file://` 有三个死穴（都实测过）：
 * | 问题 | 后果 |
 * |---|---|
 * | 构建产物用绝对路径 `/assets/…` | `file://` 下解析成文件系统根 ⇒ 404 |
 * | `file://` 的 origin 是 `null` | ES module / fetch 被拦 |
 * | 无法区分"哪一次打开" | 没法做 token |
 *
 * ⇒ 外部窗口打开的是 `http://127.0.0.1:PORT/view?file=…`，
 * 页面由我们的 server 供，API 也由它供 —— 但页面里**没有 Tauri runtime**，
 * `invoke` 用不了，所以改用 `fetch`。
 *
 * ## 契约不变
 *
 * 这是 `contract.ts` 的**第三种实现**（tauri / mock / http），
 * 同一份契约 ⇒ 组件不用改一行。
 *
 * ## ⚠️ 只实现 viewer 需要的命令
 *
 * 外部窗口里**只有文档展示**（没有侧栏/聊天/工作台）。
 * 所以其余命令一律抛错 —— 而不是假装成功（**静默失败比报错难查得多**）。
 */

/** 从哪拿 server 地址和 token。 */
function baseFromLocation(): { base: string; token: string } | null {
  if (typeof window === "undefined") return null;
  const q = new URLSearchParams(window.location.search);
  const token = q.get("token") ?? sessionStorage.getItem("legion.token") ?? "";
  if (!token) return null;

  // dev：页面来自 vite（1420），API 在另一个端口 ⇒ server 地址由 `api` 参数给
  // prod：页面和 API 同源 ⇒ 直接用当前 origin
  const api = q.get("api");
  const base = api ?? window.location.origin;
  return { base, token };
}

function withToken(url: string, token: string): string {
  const sep = url.includes("?") ? "&" : "?";
  return `${url}${sep}token=${encodeURIComponent(token)}`;
}

/** 这些命令在外部 viewer 里有意义；其余一律报"不支持"。 */
const SUPPORTED = new Set<CommandName>([
  "docInfo",
  "readDocFile",
  "readDocAnnotations",
  "addDocHighlight",
]);

/** 命令名 → (base, args) → URL。 */
function endpointFor(
  cmd: CommandName,
  base: string,
  args: Record<string, unknown>,
): { url: string; method: "GET" | "POST"; body?: string } | null {
  switch (cmd) {
    case "docInfo": {
      const file = String(args.path ?? "");
      return {
        url: `${base}/api/docMeta?file=${encodeURIComponent(file)}`,
        method: "GET",
      };
    }
    case "readDocFile": {
      const file = String(args.path ?? "");
      return {
        url: `${base}/api/docBytes?file=${encodeURIComponent(file)}`,
        method: "GET",
      };
    }
    case "readDocAnnotations": {
      const file = String(args.path ?? "");
      return {
        url: `${base}/api/annotations?file=${encodeURIComponent(file)}`,
        method: "GET",
      };
    }
    case "addDocHighlight":
      return {
        url: `${base}/api/highlight`,
        method: "POST",
        body: JSON.stringify({ file: args.path, highlight: args.highlight }),
      };
    default:
      return null;
  }
}

export function createHttpAdapter(): IpcAdapter {
  const loc = baseFromLocation();

  return {
    mode: "http" as const,

    async call<K extends CommandName>(
      cmd: K,
      args: CommandArgs<K>,
    ): Promise<CommandResult<K>> {
      if (!loc) {
        throw new Error(
          "外部 viewer 缺少 token（URL 里没有 ?token=）—— 请从 legion_show 打开",
        );
      }
      if (!SUPPORTED.has(cmd)) {
        // ⚠️ 明确报错，不假装成功
        throw new Error(`外部 viewer 不支持 "${cmd}"（只有文档展示用得到的那几条）`);
      }

      const ep = endpointFor(
        cmd,
        loc.base,
        (args ?? {}) as Record<string, unknown>,
      );
      if (!ep) throw new Error(`没有为 "${cmd}" 定义 HTTP 端点`);

      const url = withToken(ep.url, loc.token);
      const res = await fetch(url, {
        method: ep.method,
        headers: ep.body ? { "Content-Type": "application/json" } : undefined,
        body: ep.body,
      });

      if (!res.ok) {
        const text = await res.text().catch(() => "");
        throw new Error(`${cmd} 失败：HTTP ${res.status} ${text.slice(0, 200)}`);
      }

      // 二进制（pdf.js 要 ArrayBuffer）
      if (cmd === "readDocFile") {
        return (await res.arrayBuffer()) as CommandResult<K>;
      }
      return (await res.json()) as CommandResult<K>;
    },

    async listen<K extends EventName>(
      _event: K,
      _handler: (payload: EventPayload<K>) => void,
    ): Promise<UnlistenFn> {
      // 外部 viewer 没有事件流（它是只读展示）
      return () => {};
    },
  };
}
