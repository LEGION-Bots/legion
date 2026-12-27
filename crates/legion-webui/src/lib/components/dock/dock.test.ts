// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 chat-dock-toggle.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import type { Tab, Workbench } from "$lib/workbench/model";
import type { ToolLauncherGroup } from "$lib/workbench/catalog";
import { blankTab, docTab, appNameOf } from "$lib/workbench/model";
import { WORKBENCHES } from "$lib/workbench/fixtures";
import { t } from "$lib/i18n/index.svelte";
import DockPane from "./DockPane.svelte";
import { createPendingDocsStore } from "$lib/document/pending.svelte";

/**
 * ⭐⭐ **右栏 dock 容器 —— 渲染断言**（#239 第二步）。
 *
 * ## 为什么用 `svelte/server` 而不是单测 store
 *
 * store 的 42 条测试已经绿了，但它们证明不了**容器有没有画对**。
 * `b0bbb7f` 那次就是这么漏的：数据层全绿，界面上一个 tab 都不显示。
 *
 * ⇒ 判据：**测了零件不等于测了接线。** 这里走真的组件编译产物，
 *    `body` 就是浏览器里会拿到的那个 HTML。
 *
 * ## 这里**测不到**的东西（别假装覆盖了）
 *
 * - **点击**：SSR 没有 DOM 事件。`onActivate` / `onClose` / `onPickApp` 走的是
 *   哪个 store 动作，靠 `App.svelte` 里那几行绑定 + 真机手点验（PR 里贴了截图）。
 * - **拖拽调宽**：要真 DOM。宽度那套零件的判据在 `columns.test.ts`
 *   （`dockWidth` / `persistRightWidth`），**接线**（组件真调了它们）在下面
 *   「宽度落盘」那个 describe。
 * - **收起态**：`collapsed` 时 `App.svelte` 根本不挂载本组件 ⇒ 不在这个文件的射程里。
 */

/**
 * 剥掉注释再断言。
 *
 * ⚠️⚠️ 这个**必须有**：这些文件的注释里大段复述了模板/代码内容
 * （`tabs[`、`contentKindOf`、`wb.closeTab(`、`{#if !view.collapsed}` 都出现过），
 * 不剥的话「注入后必须红」的断言会**命中注释**而永远绿 —— 自己骗自己。
 * 同一个坑见 `chat-dock-toggle.test.ts` / `bubble-css.test.ts`。
 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/^[ \t]*\/\/.*$/gm, "");
}

const noop = () => {};

function renderDock(over: {
  tabs?: Tab[];
  active?: Tab | null;
  activeApp?: (typeof WORKBENCHES)[number] | null;
  /** 目录（默认 `WORKBENCHES`）—— 验「有 badge 没 icon」的降级链时要换掉它 */
  apps?: Workbench[];
  agentId?: string | null;
  presentation?: "column" | "drawer";
  /** ⭐ #1116：待看队列（省略 = 空队列，那条不渲染） */
  pending?: ReturnType<typeof createPendingDocsStore>;
  /** ⭐ #1701：工具启动器（省略 = 空） */
  toolLaunchers?: ToolLauncherGroup[];
}): string {
  const tabs = over.tabs ?? [];
  const active = "active" in over ? (over.active ?? null) : null;
  return render(DockPane, {
    props: {
      tabs,
      active,
      activeApp: over.activeApp ?? null,
      apps: over.apps ?? WORKBENCHES,
      toolLaunchers: over.toolLaunchers ?? [],
      // ⚠️ 默认给一个 id：住户挂 iframe 要它（runtimes 的实例是 (会话, 工作台) 各一份）
      //    ⚠️ 不能用 `?? "adai"` —— 那会把**显式传的 null**（“没选中会话”那个用例）
      //    换回 “adai”，后面那条断言就变成验一个永远不会进的分支。
      agentId: over.agentId === undefined ? "adai" : over.agentId,
      // 默认内联一栏 —— 与当前大档（窗口 ≥ 1008）的默认画法一致
      presentation: over.presentation ?? "column",
      onActivate: noop,
      onClose: noop,
      onAddBlank: noop,
      onPickApp: noop,
      onCloseOverlay: noop,
      // ⭐ #1116：「待看」队列（空队列 ⇒ 那条整个不渲染，不影响现有用例）
      pending: over.pending ?? createPendingDocsStore(),
      onOpenPending: noop,
      agentName: (id: string) => id,
    },
  }).body;
}

/**
 * ⚠️ 住户分派的三种形状 —— 用**本地样本**，不再从 `WORKBENCHES` 里捞。
 *
 * 理由：2026-11-23 目录里只剩一个内建 app（`doc-viewer`），一个 MCP app 都
 * 没有。原来那句 `WORKBENCHES.find(w => w.mcp)!` 会直接 `undefined` ⇒ 下面
 * 十几条断言全在验一个不存在的分支。**样本归测试自己造，目录归产品**
 * —— 两者混用就会「目录一变，测试要么崩要么空跑」。
 */
const MCP_SERVER_ID = "demo";

const withMcp: Workbench = {
  id: "wb-sample-mcp",
  name: "示例 MCP 工作台",
  badge: "例",
  src: "测试样本（不是目录里的东西）",
  mount: { kind: "mcp", serverId: MCP_SERVER_ID, tool: "get-time" },
};

/** 有名字但没有 `mount`：目录占位，谁也跑不起来那种 */
const noMcp: Workbench = {
  id: "wb-sample-empty",
  name: "示例占位工作台",
  badge: "占",
  src: "测试样本（不是目录里的东西）",
};

/** 内建 app 的样本（跟 `WORKBENCHES[0]` 同一个形状，但**故意不复用**：见上） */
const builtinApp: Workbench = {
  id: "doc-viewer",
  name: "文档",
  badge: "文",
  src: "内置 · HTML 预览",
  mount: { kind: "builtin", app: "doc-viewer" },
};

/** 目录里真有的那一个（启动台要列它） */
const catalogApp = WORKBENCHES[0];

const blank: Tab = blankTab("tab-1");
const appTab: Tab = { id: "tab-2", target: { kind: "app", appId: withMcp.id } };

describe("右栏容器 —— 内容分派（#239 判据：三分支收成两支）", () => {
  it("⭐ 0 个 tab ⇒ 启动台（不是空态）", () => {
    const out = renderDock({ tabs: [], active: null });
    expect(out).toContain('data-testid="dock-launchpad"');
    expect(out).toContain(t().dock.launchTitle);
    // 目录里的 app 都要列出来（「能开什么」）
    expect(out).toContain(appNameOf(catalogApp));
    // 负向：不能是住户
    expect(out).not.toContain('data-testid="dock-resident"');
  });

  it("⭐⭐ 一个 blank tab ⇒ **还是启动台**（这条是「新标签页画成一片白」的唯一防线）", () => {
    const out = renderDock({ tabs: [blank], active: blank });
    expect(out).toContain('data-testid="dock-launchpad"');
    expect(out).toContain(t().dock.launchTitle);
    // 负向：blank tab 绝不能画成住户
    expect(out).not.toContain('data-testid="dock-resident"');
  });

  it("0 个 tab 和 blank tab 画的是**同一个画面**（同一组件、同一布局）", () => {
    const a = renderDock({ tabs: [], active: null });
    const b = renderDock({ tabs: [blank], active: blank });
    // 两条 HTML 里「启动台那一段」必须逐字相同 —— 否则人会觉得关光 = 出错了
    const cut = (s: string) => s.slice(s.indexOf('data-testid="dock-launchpad"'));
    expect(cut(b).startsWith(cut(a))).toBe(true);
  });

  /**
   * ⭐ 启动台副行：MCP App 用入口工具自己报的 `description`（`desc`），
   *    没有就退回 `src`（`serverId · 工具名`）—— 不编。
   */
  it("⭐ 启动台副行：有 desc 就用 desc（不是 `excalidraw · create_view`），没有才退回 src", () => {
    const descOf = (html: string) => {
      const at = html.indexOf('<p data-slot="item-description"');
      if (at < 0) return "";
      const start = html.indexOf('">', at) + 2;
      const end = html.indexOf("</p>", start);
      return html
        .slice(start, end)
        .replace(/<!--[\s\S]*?-->/g, "")
        .trim();
    };
    const withDesc: Workbench = {
      ...withMcp,
      desc: "Renders a hand-drawn diagram using Excalidraw elements.",
    };
    const a = renderDock({ tabs: [], active: null, apps: [withDesc] });
    expect(descOf(a)).toBe(withDesc.desc!);
    // 来源条（技术身份）仍在 `title`/tooltip 上 —— 不是丢了，是退到悬停
    expect(a).toContain(`title="${withDesc.src!}"`);

    const b = renderDock({ tabs: [], active: null, apps: [withMcp] });
    expect(descOf(b)).toBe(withMcp.src!); // 没 description ⇒ 退回来源条（不编一句）
  });

  /**
   * ⭐ 首字 badge 要跟内建图标占**同一块 40px 的 `Item.Media`**（2026-12-19 煊：
   *    「跟浏览器那些 app 的图标没对齐，大小不一样、偏左」）—— 不能裸挂一个 Badge。
   */
  it("⭐ 首字 badge 走 Item.Media 块（跟图标同一个 40px 槽位）", () => {
    const out = renderDock({ tabs: [], active: null, apps: [WORKBENCHES[0], withMcp] });
    // 两个条目各一块 item-media（有图标的 + 首字的）—— 首字没掉出去
    expect(out.match(/data-slot="item-media"/g)?.length).toBe(2);
    expect(out).toMatch(/data-slot="item-media"[^>]*lp-badge-tile/);
    expect(out).toContain("lp-glyph");
    expect(out).toContain(withMcp.badge!);
  });

  it("有 app 的 tab ⇒ 住户（不再是启动台）", () => {
    const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
      expect(out).toContain('data-testid="dock-resident"');
      expect(out).toContain(`data-app="${withMcp.id}"`);
      // 负向：不能同时还在画启动台
      expect(out).not.toContain('data-testid="dock-launchpad"');
    });

    /**
     * ⭐⭐ 住户走**真 host**：有 `mcp` 就必须有 `<iframe>` 可挂。
     *
     * ⚠️ 这条只验 DOM 形状 —— `runtimes.sync()` 在 `$effect` 里调，
     *    SSR **不跑 effect**，所以「真挂上去、iframe 真拿到内容」只能在
     *    真浏览器里验（PR 里贴了截图）。别在这条上假装验了端到端。
     */
    it("⭐ 有 mcp 的 app ⇒ 住户里有 iframe（住户要拿它挂 View）", () => {
      const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
      expect(out).toMatch(/<iframe[^>]*class="[^"]*rs-frame/);
    });

    /**
     * ⭐⭐ MCP app 住户**不画头部条**（2026-12-19 煊拍：那一条不需要，界面整个让给 App）。
     *
     * 原来的 `rs-head`（badge/图标 + 名字 + serverId）干两件多余的事：tab 条上已有
     * 名字；它还吃掉 24px 高度，让 MCP app 看着像「嵌在卡片里」。
     *
     * 这条同时替掉了旧断言「住户报出自己连的 serverId」—— serverId 以前就写在
     * 那条头里，头拿掉就不展示了（要看就是设置 → MCP）。
     */
    it("⭐ MCP app 住户不画头部条（界面整个让给 App）", () => {
      const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
      expect(out).not.toContain("rs-head");
      expect(out).not.toContain("<header");
    });

    /**
     * ⭐ G10 `prefersBorder`：**没声明（省略）⇒ 不画边框** —— 宿主对「省略」的选择。
     *
     * ⚠️ SSR 里 session 永远是 EMPTY（`$effect` 不跑）⇒ 这里只能验「默认不画」这一向；
     *    「`prefersBorder:true` ⇒ 画」的判据在 `host.test.ts` 的 `wantFrameBorder` 真值表。
     */
    it("G10：prefersBorder 没声明 ⇒ iframe 上不带 rs-frame-bordered", () => {
      const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
      expect(out).toContain("rs-frame");
      expect(out).not.toContain("rs-frame-bordered");
    });

    /**
     * ⭐⭐ #1627：还没 `ready` 时**整片区域盖一层 loading**（不是上角一条小字，
     * 也不是一片灰）、且 **iframe 仍在**（遮罩不能把它挤走 —— `sync()` 正在往里投内容）。
     *
     * ⚠️ SSR 里 `$effect` 不跑 ⇒ 模块级 runtimes 里这个 (会话, 工作台) 还是 `idle`
     *    —— 它必须跟 `connecting` 一样画 loading（否则第一帧是一片灰）。
     */
    it("⭐ 还没 ready ⇒ 全屏 loading 遮罩，且 iframe 还在", () => {
      const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
      expect(out).toContain('data-testid="dock-resident-loading"');
      expect(out).toContain(t().dock.appLoading(appNameOf(withMcp)));
      // 遮罩不是把 iframe 换掉，而是盖在它上面
      expect(out).toMatch(/<iframe[^>]*class="[^"]*rs-frame/);
      // 负向：ready 之外的状态页不该同时出现（三选一）
      expect(out).not.toContain('data-testid="dock-resident-empty"');
      expect(out).not.toContain('data-testid="dock-resident-error"');
    });

    /**
     * ⭐⭐ **负向：没有 `mcp` 的 app 绝不许挂 iframe。**
     *
     * 一个没 server 的 app 给了 iframe，结果就是一片白 —— 人看不出是
     * 「还没接」还是「接坏了」。这条断言就是那个分界线。
     */
    it("⭐⭐ 没有 mcp 的 app ⇒ 老实说「还没有 server」，且**没有** iframe", () => {
      const tab: Tab = { id: "tab-3", target: { kind: "app", appId: noMcp.id } };
      const out = renderDock({ tabs: [tab], active: tab, activeApp: noMcp });
      expect(out).toContain('data-testid="dock-resident"');
      expect(out).toContain(t().dock.needsMount);
      // 负向 ①：不能挂 iframe（会是白屏，看不出是没接还是坏了）
      expect(out).not.toContain("<iframe");
      // 负向 ②：不能编一段假内容顶上（2026-11-22 删掉的那批 demo 就是它）
      // ⚠️ 2026-12-19：旧锚是 `dock-resident-status`（那个上角小条已改成全屏状态页
      //     `ResidentState`）—— 三个状态页的 testid 一个都不能在
      expect(out).not.toContain('data-testid="dock-resident-loading"');
      expect(out).not.toContain('data-testid="dock-resident-empty"');
      expect(out).not.toContain('data-testid="dock-resident-error"');
    });

    /** 没选中会话时不能编一个 agentId —— 明说 */
    /**
     * ⭐⭐ 内建 app（`doc-viewer`）—— 2026-11-23 新增的第三条路。
     *
     * 它跟 MCP app 是**两种东西**：不连 server、不需要 agentId、
     * 不该出现「连接中」。负向断言（**没有 iframe**）比正向更重要：
     * 真画了个 iframe 就说明分派退回了「有 mount 就当 MCP」那条老路。
     */
    it("⭐⭐ 内建 app ⇒ 画 DocApp，且**没有** iframe、不说「连接中」", () => {
      const tab: Tab = { id: "tab-4", target: { kind: "app", appId: builtinApp.id } };
      const out = renderDock({ tabs: [tab], active: tab, activeApp: builtinApp });
      expect(out).toContain('data-testid="dock-doc-app"');
      expect(out).toContain(`data-status="builtin"`);
      expect(out).not.toContain("<iframe");
      // 也不该出现全屏加载状态页（锚从旧的 `dock.connecting` 换成新状态页的 testid，#1627）
      expect(out).not.toContain('data-testid="dock-resident-loading"');
      expect(out).not.toContain(t().dock.appLoading(appNameOf(builtinApp)));
      // 也不该走「没接 server」那条实话 —— 它有界面
      expect(out).not.toContain(t().dock.needsMount);
    });

    /** 内建 app 也不需要「先选一个伙伴」—— 它不按会话路由 */
    it("内建 app 在没有 agentId 时照常可用", () => {
      const tab: Tab = { id: "tab-5", target: { kind: "app", appId: builtinApp.id } };
      const out = renderDock({ tabs: [tab], active: tab, activeApp: builtinApp, agentId: null });
      expect(out).toContain('data-testid="dock-doc-app"');
      expect(out).not.toContain(t().dock.needsAgent);
    });

    it("有 mcp 但没选中会话 ⇒ 说「先选一个伙伴」，不编 id", () => {
      const out = renderDock({
        tabs: [appTab],
        active: appTab,
        activeApp: withMcp,
        agentId: null,
      });
      expect(out).toContain(t().dock.needsAgent);
      expect(out).not.toContain("<iframe");
    });

  it("tab 指向的 app 在目录里找不到 ⇒ 落回启动台（不画空白）", () => {
    const ghost: Tab = { id: "tab-4", target: { kind: "app", appId: "no-such-app" } };
    const out = renderDock({ tabs: [ghost], active: ghost, activeApp: null });
    expect(out).toContain('data-testid="dock-launchpad"');
  });
});

describe("右栏容器 —— tab 条", () => {
  it("每个 tab 都画出来了（数量对得上）", () => {
    const tabs: Tab[] = [blank, appTab];
    const out = renderDock({ tabs, active: blank });
    const hits = out.match(/data-tab="/g) ?? [];
    expect(hits.length).toBe(2);
  });

  it("⭐⭐ 0 个 tab 时 ＋ 是 **disabled**（煊 11:58 拍：0 tab 时画面已经是启动台）", () => {
    const out = renderDock({ tabs: [], active: null });
    // 拿出 data-add 那个按钮的整个开标签，断言里面有 disabled
    const tag = out.match(/<button[^>]*data-add[^>]*>/)?.[0] ?? "";
    expect(tag, "找不到 data-add 按钮").not.toBe("");
    /*
     * ⚠️ 必须匹配**属性**（Svelte SSR 出的是 `disabled=""`，所以认 `=` 或空格）。
     *    写成 `toContain("disabled")` 会是假绿 —— `Button` 基元的 class 串里
     *    永远带着 `disabled:pointer-events-none disabled:opacity-50`，
     *    那条断言不加 `disabled` 属性也照样通过。（写完第一版就这么撞的。）
     */
    expect(tag).toMatch(/\sdisabled(=|\s|>)/);
    // 且必须解释为什么不可点（否则看起来就是个坏按钮）
    expect(out).toContain(t().dock.addTabDisabled);
  });

  it("有 tab 时 ＋ 可点，且禁用理由不再出现在 DOM 里", () => {
    const out = renderDock({ tabs: [blank], active: blank });
    const tag = out.match(/<button[^>]*data-add[^>]*>/)?.[0] ?? "";
    expect(tag).not.toBe("");
    // ⚠️ 同上：只认属性，不认 class 里的 `disabled:` utility
    expect(tag).not.toMatch(/\sdisabled(=|\s|>)/);
    expect(out).not.toContain(t().dock.addTabDisabled);
  });

  it("⭐ pin 的界面 2026-11-22 摘了，pin 本身 #844 也清了：**没有任何图钉**", () => {
    // 摘的理由见 DockTabBar 顶部注释：pin 当年想做的三件事里两件根本不存在。
    // 这条断言**结构上可失败** —— 谁把图钉加回来（不先改这条）立刻红。
    const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
    expect(out).not.toContain("data-pin");
  });

  it("✕ 常驻：每个 tab 都关得掉", () => {
    const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
    expect(out).toContain("data-close");
  });

  it("blank tab 在 tab 条上叫「新标签页」", () => {
    const out = renderDock({ tabs: [blank], active: blank });
    expect(out).toContain(t().dock.blankTab);
  });

  it("激活的 tab 有 aria-selected=true（读屏要知道现在在哪个）", () => {
    const tabs: Tab[] = [blank, appTab];
    const out = renderDock({ tabs, active: blank });
    expect(out).toContain('aria-selected="true"');
    expect(out).toContain('aria-selected="false"');
  });

  /**
   * 装修 2026-11-29：tab 上的标记从「Badge 里的字」变成「图标」（app tab）。
   *
   * 为什么值得一条测试守：两个都叫「文档」的 tab **只能靠读文字区分**，
   * 而文字还一样 —— 那个标记是唯一能一眼认出来的东西。
   *
   * ⚠️ 锚用 `.tab-icon` 容器 + 里面必须是 `<svg>` —— 后者同时钉住
   *   「**画的是真图标**，不是又塞了一个字」。
   */
  it("⭐ app tab 上带 app 的**图标**（有 icon 就画 svg，不画字）", () => {
    // ⚠️ 必须用**目录里真有**的 app：`appTab` 指向的样本不在 `WORKBENCHES` 里，
    //    那条走的是下面「找不到就不编」的分支（第一版就拿它测，直接红）
    const catalogTab: Tab = { id: "tab-3", target: { kind: "app", appId: catalogApp.id } };
    const out = renderDock({ tabs: [catalogTab], active: catalogTab, activeApp: catalogApp });
    const box = out.match(/class="tab-icon[^"]*"[\s\S]{0,2000}?<\/span>/);
    expect(box, "app tab 上没有图标容器").not.toBeNull();
    // ⚠️ 锚用 lucide 的 class 名：它同时钉住「画的是 FileText 这个图标」
    //    和「真的渲染成 svg」（手塞一个 `<span>文</span>` 会红）。
    expect(box?.[0], "图标容器里不是 FileText 的 svg").toContain("lucide-file-text");
    // 负向：有图标就不该再画那个 Badge
    expect(out).not.toContain("data-tab-badge");
  });

  /**
   * 降级链：`icon` → `badge` → 什么都不画。
   *
   * MCP app 来自外部，不一定给得出图标 —— 那时退回 1-2 字的角标。
   * ⚠️ 这条必须用**自己的目录**（`over.apps`）：`WORKBENCHES` 里那一个是有图标的。
   */
  it("⭐ 有 badge 没 icon 的 app ⇒ 降级回 Badge（字）", () => {
    const tab: Tab = { id: "tab-4", target: { kind: "app", appId: withMcp.id } };
    const out = renderDock({ tabs: [tab], active: tab, activeApp: withMcp, apps: [withMcp] });
    expect(out, "降级后没有 Badge").toContain("data-tab-badge");
    expect(out).toContain(withMcp.badge);
    // 负向：没有图标就别画一个
    expect(out).not.toContain("tab-icon");
  });

  /**
   * ⭐ doc tab **永远**走 Badge —— 它对图标免疫。
   *
   * 五个 doc tab 都画同一个图标就等于没有标记，`PDF` / `MD` 才是信息。
   * ⚠️ 这条同时钉住 `iconOfTab` 对 doc 返回 null —— 否则上面那条
   *   「有 icon 就不画 Badge」会把它一起干掉。
   */
  it("⭐ doc tab 走**后缀 Badge**，不画图标", () => {
    // ⚠️ 用 `docTab()` 造样本，不手写对象字面量 —— `DocRef` 是 `path / editing / seq`
    //    三个字段，手写很容易只写 path（第一版就是这么 typecheck 才红的）。
    const t = docTab("tab-5", "/tmp/报告.pdf", null);
    const out = renderDock({ tabs: [t], active: t });
    expect(out, "doc tab 上没有后缀 Badge").toContain("data-tab-badge");
    expect(out).toContain("PDF");
    expect(out).not.toContain("tab-icon");
  });

  it("blank tab **没有** badge、也没有图标（不编一个占位字）", () => {
    const out = renderDock({ tabs: [blank], active: blank });
    expect(out).not.toContain("data-tab-badge");
    expect(out).not.toContain("tab-icon");
  });

  it("⭐ tab 指向的 app 不在目录里 ⇒ **也不编图标/badge**（跟名字同一条规矩：不编）", () => {
    // `appTab` 指向 `withMcp`，而 `apps` 是 `WORKBENCHES` —— 找不到就该没东西，
    // 不能随便拿个图标/首字母顶上。名字那边一直是这么做的（落回真 id）。
    const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
    expect(out).not.toContain("data-tab-badge");
    expect(out).not.toContain("tab-icon");
  });
});

/**
 * ⭐⭐ **窄屏降级**（v18）—— 右栏两种画法。
 *
 * ## 这些断言守的是「形态切换有没有真接上」
 *
 * 档位判定（`tierOfWindow` / `nextTierOfWindow`）的数学在 `columns.test.ts`，
 * 「哪个档该用哪种画法」在 `dockPresentation` 里。这里守的是**容器真按结论画**，
 * 以及**三种形态的可操作性**（拖拽条 / 返回按钮）别搞反。
 *
 * ⚠️ SSR 测不到 CSS（`position:absolute` / 百分比宽度）——
 *    那些只能真浏览器里看（PR 里贴了截图）。这里只钉 **DOM 形状与属性**。
 */
describe("右栏容器 —— 窄屏降级（一栏 ↔ 抽屉）", () => {
  it("内联形态：`data-presentation=\"column\"`，**有**拖拽条，**没有**返回按钮", () => {
    const out = renderDock({ tabs: [appTab], active: appTab, activeApp: withMcp });
    expect(out).toContain('data-presentation="column"');
    expect(out).toContain("data-gutter");
    // 负向：内联栏不是浮层，返回按钮没有意义
    expect(out).not.toContain("data-back");
  });

  it("⭐ 抽屉形态：`data-presentation=\"drawer\"`，**没有**拖拽条", () => {
    const out = renderDock({
      tabs: [appTab],
      active: appTab,
      activeApp: withMcp,
      presentation: "drawer",
    });
    expect(out).toContain('data-presentation="drawer"');
    /*
     * ⚠️ 拖拽条必须**不渲染**，不是 `hidden`：抽屉的宽度由 CSS 给（90% / 100%），
     *    拖了也不会变 —— 一个拖不动的拖拽条比没有更坏。
     */
    expect(out).not.toContain("data-gutter");
  });

  it("⭐⭐ 抽屉形态：tab 条上有「返回聊天」（小档抽屉全宽，遮罩被盖住）", () => {
    const out = renderDock({
      tabs: [appTab],
      active: appTab,
      activeApp: withMcp,
      presentation: "drawer",
    });
    // 结构性断言：存在那个按钮，且它的无障碍名字就是「返回聊天」
    expect(out).toContain("data-back");
    expect(out).toContain(t().dock.backToChat);
  });

  it("抽屉里的内容一样完整：tab 条 + 住户/启动台都在", () => {
    // 防「切画法把内容弄丢了」：抽屉不是另一种容器，只是另一种定位
    const out = renderDock({
      tabs: [appTab],
      active: appTab,
      activeApp: withMcp,
      presentation: "drawer",
    });
    expect(out).toContain('data-testid="dock-tabbar"');
    expect(out).toContain('data-testid="dock-resident"');
    expect(out).toContain("data-add");
  });
});

/**
 * ⭐⭐ **档位判定只许有一处**：`App.svelte`（它才知道 `window.innerWidth`）。
 *
 * 容器自己量窗口的话，就变成两处判据 —— 两处一旦不一致，注入任何一处
 * 都只能让一半的断言红，故障定位直接失去意义（#239 那次真撞过：
 * `contentKindOf` + 模板 `&& activeApp` 互相兜住，注入不红）。
 */
describe("右栏容器 —— 不自己判档位（判据只在 App.svelte 一处）", () => {
  const src = stripComments(readFileSync(new URL("./DockPane.svelte", import.meta.url), "utf8"));

  it("DockPane 里没有 `innerWidth` / `matchMedia`（不自己量窗口）", () => {
    expect(src).not.toContain("innerWidth");
    expect(src).not.toContain("matchMedia");
  });

  it("DockPane 也不引 `tierOfWindow`（只收结论）", () => {
    expect(src).not.toContain("tierOfWindow");
  });
});

/**
 * ⭐ **窄屏降级 —— 壳里的接线**（`App.svelte`）。
 *
 * 档位的数学和「哪个档用哪种画法」都在 `columns.ts`（有自己的单测），
 * 这里守的是**壳真的把结论传下去了**，而且**只传一处**。
 */
describe("窄屏降级 —— 壳里的接线（App.svelte）", () => {
  const app = stripComments(readFileSync(new URL("../../../App.svelte", import.meta.url), "utf8"));

  it("判档读的是 `window.innerWidth`（不是容器宽 —— 那个会成环）", () => {
    expect(app).toContain("window.innerWidth");
  });

  it("⭐ 用带死区的 `nextTierOfWindow`（纯查表会在门槛上来回闪）", () => {
    expect(app).toContain("nextTierOfWindow(");
  });

  it("把结论传给容器：`presentation={dockMode}`", () => {
    expect(app).toContain("presentation={dockMode}");
  });

  it("⭐ 右栏开 / 收有三个来源，各自走自己的判据（偏好 / 掉档）", () => {
    /*
     * ⚠️ 第一版写的是 `toContain("shouldCollapseOnTierChange(")` —— 负向注入
     *    `if (false && shouldCollapseOnTierChange(...))` 时**全绿**：
     *    字符串还在，接线已经断了。这就是「静态包含 ≠ 接线」那个坑。
     */
    // 偏好：读到盘才动（`ready` 之前不许下结论，否则拿默认当真值）
    expect(app).toContain("if (!pref.ready) return;");
    // 判据本体在 columns.ts，有单测 —— 这里只认它被用上
    expect(app).toContain("paneActionOnPrefLoaded(next, collapsed, pref.wantOpen)");
    /*
     * ⭐ **两个方向都必须接上**（#1291）：
     * 只接 `setPaneOpen(false)` 的话，「设了展开、重启后该展开」那支
     * 在界面上表现为「什么都没发生」，而静态包含断言依然绿。
     */
    expect(app).toContain('if (action === "open") wb.setPaneOpen(true);');
    expect(app).toContain('else if (action === "close") wb.setPaneOpen(false);');
    // 偏好必须真被读一次 —— 不然 `ready` 永远 false，上面那段全成死代码
    expect(app).toContain("wb.loadPanePref()");
    // 掉档：大 → 中/小
    expect(app).toMatch(/shouldCollapseOnTierChange\(prev,\s*next,\s*collapsed\)/);
    /*
     * ⚠️ 动作必须是 `wb.setPaneOpen(...)`，**不是** `bus.emit("workbench/toggle")`：
     *    启动那一瞬 `wireEvents()` 还没装，事件会被静默丢掉（真机验过）。
     */
  });

  it("⚠️ 遮罩只在抽屉形态出现（内联一栏上不能盖一层灰）", () => {
    expect(app).toContain('data-testid="wb-scrim"');
    // 它必须被 dockMode 那个条件包着 —— 写成无条件渲染就是聊天区永远蒙一层
    expect(app).toMatch(/\{#if dockMode === "drawer"\}[\s\S]{0,400}?wb-scrim/);
  });

  it("⭐⭐ 只有一个 `<DockPane` —— 不写成 if/else 两套挂载点", () => {
    /*
     * `{#if large}<DockPane/>{:else}<Drawer><DockPane/></Drawer>{/if}` 是两个不同挂载点：
     * 切档会销毁重建，里面的 MCP App iframe 重载 ⇒ 用户在工作台里做了一半的全没。
     */
    expect((app.match(/<DockPane/g) ?? []).length).toBe(1);
  });
});

/**
 * ⭐ 判据（一票否决）：**容器不许持有 tab 状态**。
 *
 * 这是 #239 §三 那条，写成测试而不是写在注释里 ——
 * 「容器自己改 tabs」的后果（双 tab 关一个把另一个的 iframe 断掉）
 * 在 store 的测试里**永远是绿的**，只能靠这条守。
 */
describe("右栏容器 —— 不许持有 tab 状态（#239 §三）", () => {
  const files = ["DockPane.svelte", "DockTabBar.svelte", "LaunchPad.svelte", "DockResident.svelte"];

  for (const f of files) {
    it(`${f}：没有 tabs[...] 下标写、没有 [...tabs 重建`, () => {
      const src = stripComments(readFileSync(new URL(`./${f}`, import.meta.url), "utf8"));
      expect(src, `${f} 在下标写 tabs`).not.toMatch(/\btabs\[/);
      expect(src, `${f} 在重建 tabs 数组`).not.toMatch(/=\s*\[\.\.\.tabs/);
    });
  }

  it("DockPane 只从 props 拿 tabs（$props 解构里有 tabs）", () => {
    const src = stripComments(readFileSync(new URL("./DockPane.svelte", import.meta.url), "utf8"));
    expect(src).toMatch(/\btabs,\s*\n/);
  });
});

/**
 * ⭐ **D-1 的机器化**：界面层只许用 `*ById` 那三个动作。
 *
 * `appId` 和 `tabId` 都是 `string`，TypeScript **分不出来**。
 * 把 `closeTabById(tabId)` 写成 `closeTab(appId)` 不会报错，
 * 只会「静默什么都不做」或者「一次关掉同一个 app 的所有 tab」——
 * 而且 `store` 的测试照样全绿（它测的是 store，不是这里怎么调的）。
 *
 * ⇒ 只能靠源码断言守。这是一条**结构上可失败**的断言：
 *    写成非 `ById` 版本立刻红。
 */
describe("右栏容器 —— 界面层只调 `*ById`（D-1）", () => {
  const app = stripComments(readFileSync(new URL("../../../App.svelte", import.meta.url), "utf8"));

  it("不用 `wb.closeTab` / `openTab` / `activateTab` / `togglePin`（事件层语义）", () => {
    // ⚠️ 注意 `openAppInTab` 是合法的：它的参数**确实**是 appId
    for (const bad of ["closeTab(", "openTab(", "activateTab(", "togglePin("]) {
      expect(app, `App.svelte 调了事件层的 wb.${bad}`).not.toContain(`wb.${bad}`);
    }
  });

  it("用的是 `wb.closeTabById` / `activateTabById` / `openAppInTab`", () => {
    expect(app).toContain("wb.closeTabById");
    expect(app).toContain("wb.activateTabById");
    expect(app).toContain("wb.openAppInTab");
  });
});

/**
 * ⭐ **D-3 的机器化**：`collapsed` 不跟数据走。
 *
 * 判据①（展开 ⇔ 至少一个 tab）2026-11-22 已作废 —— 空容器就是启动台页。
 *
 * ⚠️ **2026-11-22 补了一条例外，必须写在这里**：v18 的窄屏降级会
 * 主动把右栏收起（`dockOpensByDefault` / `shouldCollapseOnTierChange`）。
 * 那不是「跟数据走」，也不是「人的显式 toggle」，是**响应式档位** ——
 * 但它只会在「首帧落在窄档」或「从大档掉下来」这两个时刻发一次，
 * 且不会因为 tab 数量变化而发。下面那两条断言守的正是这个边界。
 *
 * ⚠️ **那道防线的形式变了**（2026-11-22 清理）：以前是“grep 界面里没人调
 * `wb.hidePane()`”，而 `hidePane` 那个函数现在**已从 store 拆掉** ——
 * 于是那条 grep 变成了恒真断言（grep 一个不存在的东西，当然零命中）。
 * 现在靠的是**类型系统**：`hidePane` 不在 api 键里 ⇒ 任何 `wb.hidePane()`
 * 都过不了 tsc。结构挡错比 grep 稳。
 */
describe("右栏容器 —— `collapsed` 只跟人的意图走（D-3）", () => {
  it("⭐ store 的 api 里**没有** `hidePane`（拆掉了那条作废判据的入口）", () => {
    // 有人想把“关光最后一个 tab ⇒ 栏自己没了”以“顺手优化”的名义加回来，
    // 必须先在这里重新导出一个 hidePane —— 那就会让这条红。
    const src = readFileSync(new URL("../../workbench/store.svelte.ts", import.meta.url), "utf8");
    const code = stripComments(src);
    expect(code, "store 里又出现了 hidePane 定义").not.toContain("function hidePane");
    expect(code, "store 的 api 里又导出了 hidePane").not.toMatch(/^\s+hidePane,\s*$/m);
  });

  it("`collapsed` 的判定不看 tab 数量（写成 `tabs.length === 0` 就红）", () => {
    // 收起态是 `App.svelte` 里 `{#if !view.collapsed}` 那一个条件
    const app = stripComments(readFileSync(new URL("../../../App.svelte", import.meta.url), "utf8"));
    // 反面：不允许出现「collapsed 和 tab 数量」同处一个条件的写法
    expect(app).not.toMatch(/collapsed\s*=\s*[^;\n]*tabs\.length/);
    expect(app).not.toMatch(/tabs\.length\s*===\s*0[^;\n]*collapsed/);
    /*
     * 正面钉一次：挂载条件**就是** `!view.collapsed`。
     * 写成 `{#if view.tabs.length > 0}`（"没 tab 就别显示栏"）读着很合理，
     * 但那正是被判据②带回来的东西 —— 空容器是启动台，不是该消失。
     */
    expect(app).toContain("{#if !view.collapsed}");
  });
});

/**
 * ⭐ **判据已搬家，接线还在**（#851）。
 *
 * 「夹完再存 / 放不下不写」的语义搬到了 `columns.persistRightWidth()`，
 * 那边有单测。但**光有纯函数不够** —— 组件完全可以继续裸写 localStorage，
 * 纯函数的测试照样全绿。这一组是**接线**断言，守的是"它真的被调了"。
 */
describe("右栏容器 —— 宽度落盘走 persistRightWidth（#851）", () => {
  const src = stripComments(readFileSync(new URL("./DockPane.svelte", import.meta.url), "utf8"));

  it("松手时调 persistRightWidth(areaW, desired)", () => {
    // 钉具体实参：只断言出现过 "persistRightWidth(" 的话，
    // 留着 import 把调用删掉也照样绿。
    expect(src).toMatch(/persistRightWidth\(\s*areaW\s*,\s*desired\s*\)/);
  });

  it("⚠️ 不再裸写 `String(Math.round(desired))`（那会绕过「放不下不写」）", () => {
    /*
     * 裸写的后果：窗口太窄、右栏被夹成 0 时，松手会往存储里写 "0"，
     * 盖掉用户上次拖到的真实宽度（parseRightWidth("0") 归默认 620）。
     * 这条**结构上可失败** —— 谁把裸写加回来（不先改这条）立刻红。
     */
    expect(src).not.toMatch(/RIGHT_WIDTH_KEY,\s*String\(Math\.round\(desired\)\)/);
  });
});

/**
 * ⭐ #1116：**「有 N 份待看」那条**。
 *
 * | 队列 | 该画什么 |
 * |---|---|
 * | 空 | **整个元素不渲染**（不是 `display:none`）—— 空壳看着像坏了，而且会吃点击 |
 * | 非空 | 那条 + 份数（用户回来靠它知道有东西等着） |
 *
 * ⚠️ 这是 issue 判据 2「用户回来后能直接看到」的地基：队列里有东西，
 * 界面上就**一定**有一条，不需要 agent 重发一次。
 */
describe("#1116 —— 待看那条", () => {
  it("空队列 ⇒ 整个不渲染（不是画个空壳）", () => {
    const body = renderDock({});
    expect(body).not.toContain('data-testid="pending-docs"');
  });

  it("有 1 份 ⇒ 出现，且份数写在 data-count 上", () => {
    const pending = createPendingDocsStore();
    pending.enqueue({ agentId: "t1", path: "/tmp/报告.html", editing: null, at: 1_000 });
    const body = renderDock({ pending });
    expect(body).toContain('data-testid="pending-docs"');
    expect(body).toContain('data-count="1"');
    // 那条文案里的份数也要对（`{n}` 被替换掉，不能把占位符直接上屏）
    expect(body).not.toContain("{n}");
  });

  it("有 3 份 ⇒ data-count 是 3（不是按 tab 数算的）", () => {
    const pending = createPendingDocsStore();
    pending.enqueue({ agentId: "t1", path: "/tmp/a.html", editing: null, at: 1 });
    pending.enqueue({ agentId: "t1", path: "/tmp/b.html", editing: null, at: 2 });
    pending.enqueue({ agentId: "t2", path: "/tmp/c.html", editing: null, at: 3 });
    const body = renderDock({ pending });
    expect(body).toContain('data-count="3"');
  });

  /**
   * ⚠️ 同一份入队两次 ⇒ **算 1 份**（去重在 `pending.ts`，这里验它真的接到了 UI 上）。
   *
   * 不验的话，用户可能看到「有 3 份待看」点开只有 1 条 —— 那个数字他一秒就不再信了。
   */
  it("同一份入队两次 ⇒ 还是 1 份", () => {
    const pending = createPendingDocsStore();
    pending.enqueue({ agentId: "t1", path: "/tmp/a.html", editing: null, at: 1 });
    pending.enqueue({ agentId: "t1", path: "/tmp/a.html", editing: null, at: 2 });
    const body = renderDock({ pending });
    expect(body).toContain('data-count="1"');
  });
});

// ============ #1701：工具启动器（启动台里「让伙伴帮你调」的卡）============
//
// SSR 测得到：卡渲染（data-tool-launcher + server 名 + 副行）、空态不被误判、
// 接线（LaunchPad 里真的接了 Dialog / toolAskRequestOf / bus.emit）。
// 测不到：点击 → 弹 dialog → 选 tool（无 DOM 事件）—— 要真机手点验。

const launcherGroup: ToolLauncherGroup = {
  id: "tool-launcher:debug-server",
  serverId: "debug-server",
  serverName: "Debug Server",
  badge: "D",
  tools: [
    { name: "debug-tool", desc: "Comprehensive debug tool", required: ["mode"] },
    { name: "debug-other", required: [] },
  ],
};

describe("#1701 —— 工具启动器卡（启动台）", () => {
  it("★ 启动台平铺里出现 server 级工具启动器卡（data-tool-launcher + 名字 + 工具数）", () => {
    const out = renderDock({ tabs: [], active: null, toolLaunchers: [launcherGroup] });
    expect(out).toContain('data-tool-launcher="debug-server"');
    expect(out).toContain("Debug Server");
    expect(out).toContain(t().dock.toolLauncherCard(2));
  });

  it("⚠️ apps 空但 toolLaunchers 非空 ⇒ 不是空态（不能写「还没有可用的应用」）", () => {
    const out = renderDock({ tabs: [], active: null, apps: [], toolLaunchers: [launcherGroup] });
    expect(out).toContain('data-tool-launcher="debug-server"');
    expect(out).not.toContain(t().dock.launchEmpty);
  });

  it("不传 toolLaunchers（默认空）⇒ 输出里没有启动器卡（不影响旧用例）", () => {
    const out = renderDock({ tabs: [], active: null });
    expect(out).not.toContain("data-tool-launcher");
  });

  it("⭐ 接线：LaunchPad 点了 tool 真的走 toolAskRequestOf → bus.emit；dialog 存在", () => {
    const src = stripComments(
      readFileSync(new URL("./LaunchPad.svelte", import.meta.url), "utf8"),
    );
    expect(src).toContain("toolAskRequestOf(");
    expect(src).toMatch(/getBus\(\)\.emit\(\s*toolAskRequestOf\(/);
    expect(src).toContain("Dialog.Root");
    expect(src).toContain("openGroup = null");
  });
});

/**
 * ⭐⭐ **展开预热 installed**（#1716）—— 两端接线，缺一就断。
 *
 * 为什么只能靠源码断言：`onWarmup()` 在 `onMount` 里，**SSR 不跑 onMount**
 * ⇒ 渲染断言看不到它（跟本文件「拖拽 / 点击」那几组同一个理由）。
 * 判据做成结构上可失败的形式：
 *   - DockPane：onMount 回调体内**先**调 onWarmup()，再碰 `if (!area) return`
 *     —— 放早退后面就会在「没量到 area」那一帧漏掉，正是要挡的。
 *   - App：onWarmup 绑到 `mcpStore.loadInstalled()`（不是别的操作 / 不是 noop）。
 */
describe("展开预热 —— 右栏展开补拉 installed（不开 hub 也能发现 MCP App）", () => {
  const dockSrc = stripComments(
    readFileSync(new URL("./DockPane.svelte", import.meta.url), "utf8"),
  );
  const appSrc = stripComments(
    readFileSync(new URL("../../../App.svelte", import.meta.url), "utf8"),
  );

  it("⭐ DockPane：onMount 里、area 判空早退之前调 onWarmup()", () => {
    // 顺序钉死：onWarmup(); 必须出现在 onMount 体内、且在 `if (!area) return` 之前
    const onMountBody = dockSrc.match(/onMount\(\(\) => \{([\s\S]*?)\n  \}\);/);
    expect(onMountBody, "找不到 onMount 回调体").not.toBeNull();
    const body = onMountBody![1];
    const warmAt = body.indexOf("onWarmup();");
    const earlyReturnAt = body.indexOf("if (!area) return");
    expect(warmAt, "onMount 里没调 onWarmup()").toBeGreaterThanOrEqual(0);
    expect(earlyReturnAt, "找不到 area 判空早退").toBeGreaterThanOrEqual(0);
    expect(warmAt, "onWarmup 必须在 area 判空早退之前").toBeLessThan(earlyReturnAt);
  });

  it("⭐ App：onWarmup 绑到 mcpStore.loadInstalled()（真重拉，不是空操作）", () => {
    expect(appSrc).toMatch(
      /onWarmup=\{\(\) => void mcpStore\.loadInstalled\(\)\}/,
    );
  });

  it("⭐ 无调用方时安全：onWarmup 有空函数默认值（不传不报错）", () => {
    expect(dockSrc).toMatch(/onWarmup\s*=\s*\(\) => \{\}/);
  });

  it("⚠️ 别 import mcpStore 进 DockPane（保持「只读 props / 只调回调」纪律）", () => {
    expect(dockSrc).not.toMatch(/import[^;]*mcpStore/);
  });
});

// ============ MCP App 图标 URL（iconUrl）：启动台 / tab / 工具启动器 ============
//
// 判据：有 iconUrl 时渲染 `<img>`（带 no-referrer），没 iconUrl 仍走首字 badge。
// SSR 测得到 HTML；真机视觉（图片是否加载出来）要人眼看。

describe("MCP App 图标 URL —— 启动台 / tab / 工具启动器", () => {
  const iconApp: Workbench = {
    ...withMcp,
    id: "wb-icon-sample",
    iconUrl: "https://example.test/app.png",
  };

  it("启动台卡：iconUrl 渲染成 img（lp-img + no-referrer），不画首字 badge", () => {
    const out = renderDock({ tabs: [], apps: [iconApp] });
    expect(out).toContain('class="lp-img"');
    expect(out).toContain('src="https://example.test/app.png"');
    expect(out).toContain('referrerpolicy="no-referrer"');
    expect(out).not.toContain("lp-glyph");
  });

  it("tab 条：iconUrl 渲染成 img（tab-img + no-referrer），不画 tab-badge", () => {
    const tab: Tab = { id: "tab-icon", target: { kind: "app", appId: iconApp.id } };
    const out = renderDock({ tabs: [tab], active: tab, activeApp: iconApp, apps: [iconApp] });
    expect(out).toContain('class="tab-img"');
    expect(out).toContain('src="https://example.test/app.png"');
    expect(out).toContain('referrerpolicy="no-referrer"');
    expect(out).not.toContain("tab-badge");
  });

  it("没有 iconUrl 的 MCP App 仍退首字 badge（不画空 img）", () => {
    const out = renderDock({ tabs: [], apps: [withMcp] });
    expect(out).toContain("lp-glyph");
    expect(out).not.toContain('class="lp-img"');
  });

  it("工具启动器卡：g.iconUrl 渲染成 img；没有则仍首字", () => {
    const withUrl = { ...launcherGroup, iconUrl: "https://example.test/server.png" };
    const out = renderDock({ tabs: [], apps: [], toolLaunchers: [withUrl] });
    expect(out).toContain('src="https://example.test/server.png"');
    expect(out).toContain('referrerpolicy="no-referrer"');
    const noUrl = renderDock({ tabs: [], apps: [], toolLaunchers: [launcherGroup] });
    expect(noUrl).not.toContain('class="lp-img"');
    expect(noUrl).toContain("lp-glyph");
  });
});
