/**
 * **demo server 配置** —— 骨架期把"要连哪些 MCP server"灌给 Rust 的地方。
 *
 * ## ⚠️ 这是一块**临时**的东西（说清楚，别当成最终形态）
 *
 * 配置**本该来自配置文件**（用户装的 server 记在哪、怎么加），
 * 那是 `legion-core` 该有的一个 store（todo: `mcp-config-store`，
 * 形状照 `ProfileStore`：trait + 真实现 + 测试假实现）。
 *
 * 现在还没做 ⇒ 先把 demo 的写在这儿，**让链路先通**
 * （不然"搬完了"只是个说法 —— 没有 server 可连，什么都验不了）。
 *
 * ## 为什么要单独一个文件
 *
 * 因为"**谁负责注册**"是个**要能一眼看见**的问题 —— 藏进某个组件里，
 * 下次换人就找不着了。放这儿 + App 启动时调一次，路径是清楚的。
 */

import { ipc } from "$lib/ipc";
import type { McpServerConfig } from "$lib/ipc/contract";

/**
 * 骨架期的 demo server。
 *
 * ⚠️ 3001 上跑着的是**官方 quickstart（get-time）**那种真 MCP server ——
 * 它**不在**的话，start 会失败，状态变 `failed`（**那是正确行为**，不是 bug：
 * 界面会显示"为什么起不来"）。
 */
const DEMO_SERVERS: McpServerConfig[] = [
  {
    id: "demo",
    name: "Demo（HTTP）",
    transport: {
      kind: "http",
      url: "http://localhost:3001/mcp",
      headers: [],
    },
  },
  // ⭐ **stdio 的例子**（上面那条是 HTTP）——
  //    它的意义是：**只有 Rust 能起这条**（前端连 fd 都够不到）。
  //    注释掉是因为 `npx` 首次要下载（慢）；要用就放开，重启即生效。
  //
  // {
  //   id: "demo-stdio",
  //   name: "Demo（stdio）",
  //   transport: {
  //     kind: "stdio",
  //     command: "npx",
  //     args: ["-y", "@modelcontextprotocol/server-everything", "stdio"],
  //     env: [],
  //   },
  // },
];

/**
 * 注册 demo server（**幂等** —— 可以重复调，HMR 时会重复）。
 *
 * ⚠️ 为什么要 catch：Rust 侧的 `register` **重名会报错**（那是对的，
 * 防呆不许静默覆盖）。但 App 重挂（HMR / 切视图）会再注册一次 ⇒
 * 这里的"已经注册过了"是**正常情况**，不该冒泡成错误。
 *
 * ## 为什么这件事要**等**
 *
 * 注册是异步的，而"用户点开工作台"可能发生在此之前 ⇒
 * `App.svelte` 的 `onMount` 里 **await** 它（见那里）。
 * 不 await 的话，第一次点击会撞上"server 不存在"。
 */
export async function registerDemoServers(): Promise<void> {
  // ⭐ **先查再注册**（不靠 catch 错误文案判断 —— 那是脆的：
  //    Rust 侧改一个字，这儿就静默失效了）。
  //
  // 判据：**"已经注册过了"是一个可以**问出来**的事实**，
  // 不该靠解析一句错误信息去猜。
  const existing = await ipc.call("listMcpServers", {});
  const known = new Set(existing.map((s) => s.id));

  for (const cfg of DEMO_SERVERS) {
    if (known.has(cfg.id)) continue; // 已经有了 ⇒ 跳过（幂等）
    // ⚠️ 包一层 `config`（对齐 Rust 形参名，见 contract.ts 的说明）
    await ipc.call("registerMcpServer", { config: cfg });
  }
}
