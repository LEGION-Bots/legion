/**
 * **Tools manager** —— 平台工具的管理面（原叫 "provider 那一面"，2026-10-17 改名）。
 *
 * ## ⚠️ 改名只动了「给人看的词」，没动机制
 *
 * | 词 | 是什么 | 改了没 |
 * |---|---|---|
 * | **provider 结构** | 「工具怎么给到 agent」的机制（直接注入，不是 MCP） | ❌ 不改 —— 那是架构术语 |
 * | **tools** | 「工具」这个**资源**本身 | ✅ 改 —— manager / 界面文案用它 |
 *
 * 判据：**机制名不该给人看**。人要看的是"我有什么工具、能干什么"，
 * 不是"这些工具是 provider 注入的还是 MCP 连的"。
 *
 * ## 边界（AGENTS.md D8：粒度是 manager，不是一个大 API）
 *
 * | 能做什么 | 归谁 |
 * |---|---|
 * | 列出平台工具、看说明、**执行**「运维档」操作 | ✅ 这里 |
 * | 改授权表 / 装 MCP / 分配工具 | ❌ **不是工具，是平台 UI 动作** ⇒ agent 结构上够不到 |
 *
 * ## 现在有的（2026-10-17）
 *
 * | 方法 | 干什么 |
 * |---|---|
 * | `list()` | 平台工具清单（**从 Rust 读，前端不写死**） |
 * | `show(path)` | 执行 `legion_show` —— 打开一份文档给用户看 |
 * | `current()` | 当前展示的文档（`legion_show()` 空参数） |
 * | `setTheme(mode)` | 执行 `legion_theme` |
 */

import { ipc } from "../ipc";
import type { ShowResult, ToolDescriptor } from "../ipc/contract";

export type ToolManager = ReturnType<typeof createToolManager>;

export function createToolManager(deps: {
  /** 读平台工具清单（真实现走 IPC；测试可注入夹具） */
  list: () => Promise<ToolDescriptor[]>;
}) {
  return {
    /** 平台工具清单 —— **从平台读**，前端不硬编码。 */
    async list(): Promise<ToolDescriptor[]> {
      return deps.list();
    },

    /**
     * 执行 `legion_show`：打开一份文档给用户看。
     *
     * ⚠️ 返回的 `editing` 是**副本**路径（原件永不被改）。
     * 这条跟 agent 调 tool 走的是**同一个 `legion_core::document::show`**。
     */
    async show(path: string): Promise<ShowResult> {
      return ipc.call("showDoc", { path });
    },

    /** 读回当前展示的文档（`legion_show()` 空参数）。`null` = 没在展示。 */
    async current(): Promise<ShowResult | null> {
      return ipc.call("readCurrentDoc", {});
    },
  };
}
