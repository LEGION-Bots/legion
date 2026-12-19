/**
 * 应用目录 —— **右栏能开什么**（2026-11-23 换血）。
 *
 * ## ⚠️ 这里现在**没有假货了**
 *
 * 2026-11-22 之前这里有 5 条：自媒体 / 网页设计 / 股票 / 时间 / 秒表。
 * 前三条连 server 都不存在（`src` 里自己写着「目录占位」），后两条的
 * server 在 2026-11-15 `209b587` 拆内置注册接线时就没了 —— 点开一个都报
 * 「连不上」。**那不是「还没做完」，那是界面在替五个不存在的应用许愿。**
 * （2026-12-19 煊定：**内置 MCP App 设计废弃** —— MCP App 一定是外部装进来的
 *  MCP server；内建能力直接做成平台 app（`mount.kind === "builtin"` 就是平台 app，
 *  跟 MCP App 无关）。）
 *
 * 煊 2026-11-23：「我觉得这些假的都要去掉了，我们要接真东西。」
 *
 * ## 这里只有**内建平台 app**（两条：交付 / 浏览器）
 *
 * ⭐ 阶段 1（2026-12-19）起：**MCP App 的目录是发现出来的**，不住这里 ——
 * 已安装 server 的 `tools[].uiResource` 由 `catalog.ts` 的 `catalogOf()` 拼进
 * 完整目录（`store.workbenches`），这里只当作「内建那几条」的常量。
 *
 * ```mermaid
 * flowchart LR
 *   T["右栏 tab"] --> R["DockResident"]
 *   R -->|"mount.kind === 'builtin'"| D["DocApp / CastApp.svelte<br/>legion 自己画的界面"]
 *   R -->|"mount.kind === 'mcp'"| H["host.ts 挂 iframe<br/>外部 server 的 ui://"]
 *   R -->|"mount 缺失"| N["一行实话：还没接"]
 * ```
 *
 * 内建 app 是**平台域**的内建能力：不连 server、不按会话隔离、不需要挂载握手。
 * （2026-12-19 煊定：**内置 MCP App 设计废弃** —— MCP App 一定是外部装进来的
 *  MCP server；`mount.kind === "builtin"` 是平台 app，跟 MCP App 无关。）
 *
 * ⚠️ **别往这里补「看起来能用」的条目**。要让某个 app 出现，先让它真有界面。
 */

import { FileText, Globe } from "@lucide/svelte";

import type { Agent, Workbench } from "./model";

/** 工作台（= 会话打开的一个"店"） */
export const WORKBENCHES: Workbench[] = [
  {
    id: "doc-viewer",
    // 2026-12-16 改名：「文档」→「交付」。—— 这个栏现在不只装文档：
    // 视频 / 音频 / 图片 这些 agent 交付产物也在这里看。
    // ⭐ #1555：内建 app 的名称 / 描述**不写在这里**（以前写死中文，切英文还是中文）
    //    → 放 `dock.catalog.*`（`i18n` 两份表），这里只填 key，渲染走 `appNameOf()` / `appSrcOf()`
    nameKey: "docName",
    // ⭐ 图标，不是字（2026-11-29）—— 原来这里是 `badge: "文"`，方框里一个字
    //    只说了「这里有个东西」，没说是什么。
    icon: FileText,
    // ⚠️ 这行字会显示在启动台的卡片上 —— 说真话，别写成营销词。
    //    ⚠️ 2026-12-16 煊：「描述不要写这么多、纠结」—— 一句话说清这个栏是干什么的。
    srcKey: "docSrc",
    mount: { kind: "builtin", app: "doc-viewer" },
  },
  {
    id: "browser-cast",
    nameKey: "browserName",
    // ⭐ 图标/名字按煊 2026-12-13 定：用 Globe（浏览器语义），名字直接叫「浏览器」。
    //    这个 app 现在既能看也能操作（点/滚/打字/拖拽都回到同一浏览器），
    //    不再是早先「MJPEG 只读画面」那一档 —— 描述别再说只读。
    icon: Globe,
    srcKey: "browserSrc",
    mount: { kind: "builtin", app: "browser-cast" },
  },
];

/**
 * ⚠️⚠️ **这个常量已经不用了**（2026-10-24）。
 *
 * 伙伴列表现在是**真扫 `~/.legion/profiles/`** 得来的（`store.loadAgents()`）。
 * 这里留着是因为**还有测试在引用**它当样本数据 —— 但**界面绝不读它**。
 *
 * ## 为什么必须停用（煊的原话：「要正式的诚实按照真实的扫到的 profile 显示」）
 *
 * 原来这里写死三个假 agent，界面照着渲染。而**真实 profiles 目录里只有两个**
 * （`adai` / `er`）—— 也就是说界面在**编一个不存在的伙伴「小月」**：
 * 用户会看到它、点它、跟它说话，而它根本不存在。
 *
 * 这比"列表是空的"糟得多：**空列表至少是真的。**
 *
 * ⚠️ 现在只有 `mock-adapter` 的 `listAgents` 还在用它（快通道要有数据才看得见 UI），
 * 那个用法是**合法**的 —— mock 的职责就是"让快通道能跑"。
 * 但**真实现绝不许读它**：判据是「这个值是从磁盘扫出来的，还是编的」。
 */
// i18n-exempt-start: #1555 夹具假数据（测试样本；界面绝不读它，只有 mock-adapter 的 listAgents 用）
export const AGENTS: Agent[] = [
  {
    id: "adai",
    name: "阿呆",
    avatar: "呆",
    preview: "v6 稿我出好了，你看看",
    online: true,
    // ⚠️ 只许写**目录里真有的** app id（2026-11-23：那五条假工作台删了，
    //    原来这里的 `wb-media` / `wb-web` 已经指向不存在的 app）
    openTabs: ["doc-viewer"],
  },
  {
    id: "er",
    name: "er",
    avatar: "er",
    preview: "那个越界 bug 修完了",
    openTabs: ["doc-viewer"],
  },
];
// i18n-exempt-end
// ⚠️ **删掉的第三条「小月」**（2026-10-24）：
//
// 真实 `~/.legion/profiles/` 里**只有 `adai` 和 `er`**，没有第三个。
// 之前这里有 `yue`（小月），界面照着它渲染 → **编出一个不存在的伙伴**。
// 用户会看到它、点它、跟它说话，而磁盘上根本没有这个 agent。
//
// 判据：**列表的每一项都必须能指回一个真实存在的目录。** 指不回的就不该显示。
