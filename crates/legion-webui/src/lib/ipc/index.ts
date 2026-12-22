import { createHttpAdapter } from "./http-adapter";
import {
  createMockAdapter,
  mockBus,
  mockClipboard,
  mockConfig,
  mockDeepLink,
  mockHubCacheStore,
  mockSkills,
  mockVideoMeta,
} from "./mock-adapter";
import { createTauriAdapter, tauriAssetUrl } from "./tauri-adapter";
import type { IpcAdapter } from "./types";

/**
 * 环境探测：在不在 Tauri runtime 里。
 *
 * Tauri 会往 window 注入 __TAURI_INTERNALS__；纯浏览器里它是 undefined。
 * 这就是「同一个前端，两种运行环境」的切换开关。
 */
export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/**
 * ⭐ 是不是「外部浏览器 viewer」—— 即由 `local_server` 供的页面。
 *
 * 判据：URL 里带 `token`（这是 `Server::url_for()` 拼的，只给外部窗口用）。
 *
 * | 环境 | 谁供页面 | 用哪个 adapter |
 * |---|---|---|
 * | Tauri 窗口 | Tauri 内嵌资源 | tauri（IPC） |
 * | **外部浏览器** | **我们的 local_server** | **http（fetch）** |
 * | `npm run dev` 开着看 | vite | mock（假数据） |
 */
export const isExternalViewer =
  typeof window !== "undefined" &&
  !isTauri &&
  new URLSearchParams(window.location.search).has("token");

/**
 * 全局 IPC 实例——组件里 import 这个用。
 *
 *   import { ipc } from "$lib/ipc";
 *   const msg = await ipc.call("greet", { name: "x" });
 *   const off = await ipc.listen("agent:stream", (e) => { ... });
 */
export const ipc: IpcAdapter = isTauri
  ? createTauriAdapter()
  : isExternalViewer
    ? createHttpAdapter()
    : createMockAdapter();

/**
 * 本地绝对路径 → webview 能加载的 URL。
 *
 * - **Tauri 窗口**：`convertFileSrc` 拼 `asset://localhost/...`
 * - **浏览器（快通道）**：原样返回 —— 注定 404，但这正好能验「失效占位」那条路
 *
 * ⚠️ 组件里**不许**自己 `import { convertFileSrc } from "@tauri-apps/api"`，
 * 一律走这个函数（否则快通道就散架了）。
 */
export const assetUrl: (path: string) => string = isTauri
  ? tauriAssetUrl
  : (path) => path;

// 暴露给测试/调试（仅浏览器环境）
if (typeof window !== "undefined") {
  const w = window as unknown as Record<string, unknown>;
  w.__IPC_MODE__ = ipc.mode;
  if (ipc.mode === "mock") {
    w.__MOCK_CONFIG__ = mockConfig; // CDP: __MOCK_CONFIG__.latency = 300
    w.__MOCK_BUS__ = mockBus; // CDP: __MOCK_BUS__.emit("agent:stream", {...})
    // ⭐ 深链队列（2026-12-22）—— 快通道里验 `legion://` 深链 / 安装对话框预填
    //    CDP: __MOCK_DEEPLINK__.push("legion://mcp/install?json=...")
    w.__MOCK_DEEPLINK__ = mockDeepLink;
    // ⭐ hub 缓存的内存态 —— 快通道里验「有缓存 / 没拉过 / 缓存是空的」三态
    //    CDP: __MOCK_HUB_CACHE__.set("builtin", { entries: [...], fetchedAt: 1700000000 })
    w.__MOCK_HUB_CACHE__ = mockHubCacheStore;
    // ⭐ 剪贴板内存态 —— 快通道里种「粘贴时剪贴板里有什么」
    //    CDP: __MOCK_CLIPBOARD__.files = ["/Users/x/Desktop/a.pdf"]
    w.__MOCK_CLIPBOARD__ = mockClipboard;
    // ⭐ skills 清单 —— 快通道里验「关掉重开会不会重新拉」
    //    CDP: __MOCK_SKILLS__.add({ name: "new-one", summary: "刚放的", path: "C:\\x\\SKILL.md" })
    w.__MOCK_SKILLS__ = mockSkills;
    // ⭐ 视频元信息夹具（#719）—— 验「封面 + 半透明播放键」和「有没有重复抓」
    //    CDP: __MOCK_VIDEO_META__.__calls   // 看过几次
    //         __MOCK_VIDEO_META__.empty = true  // 演「查不到」
    w.__MOCK_VIDEO_META__ = mockVideoMeta;
    // ⚠️ 缓存本体**不**往 window 上挂 —— 那要 `import` 一个 `$lib/markdown/video-meta`，
    //    而它反过来 import `$lib/ipc`（本文件）⇒ 自己造一个环。
    //    验「同一条视频只抓一次」看 `__MOCK_VIDEO_META__.__calls` 就够 ——
    //    缓存命中时根本不会走到 IPC，所以不会 push。
  }
}

export { mockBus, mockConfig, mockSkills } from "./mock-adapter";
export * from "./contract";
export type { IpcAdapter, UnlistenFn } from "./types";
