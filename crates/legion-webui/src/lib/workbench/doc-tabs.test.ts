/**
 * ⭐ **多开文档 tab** 的全部判据（2026-11-25）。
 *
 * ## 为什么值得单独一个文件
 *
 * 这个功能之前不存在的**根因**是没有地方能表达「哪一份」：右栏只有一个
 * 「文档」app tab，`legion_show` 每次把内容换掉。所以这里的判据都是
 * 「**tab 数量与身份**」层面的，跟渲染无关 —— 渲染那边（`dock.test.ts`）
 * 只负责把 target 画出来。
 *
 * | 判据 | 错了的表现 |
 * |---|---|
 * | 不同路径 ⇒ 各占一格 | 第二份顶掉第一份（旧行为） |
 * | 同一路径 ⇒ 不新增、`seq + 1` | agent 连展三次同一份 ⇒ 三个重复 tab / 或屏幕上是旧内容 |
 * | 当前是空白 ⇒ 就地变身 | 用户点 `＋` 再让 agent 展 ⇒ 多出一个空 tab |
 * | doc tab 算 `doc-viewer` 的实例 | 启动台把「文档」当成没开过 / MCP 引用计数算错 |
 */

import { describe, expect, it } from "vitest";
import {
  appIdOfTarget,
  appNameOf,
  badgeOfTab,
  iconOfTab,
  iconUrlOfTab,
  blankTab,
  canBecomeDoc,
  closeTabById,
  deriveView,
  DOC_VIEWER_APP_ID,
  docTab,
  extOf,
  fileNameOf,
  findAppTab,
  findDocTab,
  labelOfTab,
  openCandidates,
  openCount,
  openDocInTabs,
  type Tab,
  type UiState,
} from "./model";
import { WORKBENCHES } from "./fixtures";

const NEW = "tab-new";

describe("openDocInTabs —— 多开的全部判据", () => {
  it("⭐ 不同路径 ⇒ 各占一格（这就是「多开」）", () => {
    const a = openDocInTabs([], "/tmp/a.pdf", null, "t1", null);
    expect(a.tabs).toHaveLength(1);
    expect(a.focus).toBe("t1");

    const b = openDocInTabs(a.tabs, "/tmp/b.md", null, "t2", a.focus);
    expect(b.tabs).toHaveLength(2);
    expect(b.focus).toBe("t2");
    // ⚠️ 第一份**还在**，不是被换掉
    expect(b.tabs.map((t) => (t.target.kind === "doc" ? t.target.path : null))).toEqual([
      "/tmp/a.pdf",
      "/tmp/b.md",
    ]);
  });

  it("⭐ 同一路径再来 ⇒ 不新增，聚焦原那一格，seq +1", () => {
    const a = openDocInTabs([], "/tmp/a.pdf", null, "t1", null);
    const again = openDocInTabs(a.tabs, "/tmp/a.pdf", "/tmp/copy.pdf", NEW, null);

    expect(again.tabs).toHaveLength(1);
    expect(again.focus).toBe("t1");
    const target = again.tabs[0].target;
    expect(target.kind).toBe("doc");
    if (target.kind !== "doc") throw new Error("unreachable");
    // seq 必须推 —— 否则 agent 重写了文件，用户看到的还是旧内容
    expect(target.seq).toBe(1);
    // 新的副本路径要覆盖旧的（core 可能换了副本）
    expect(target.editing).toBe("/tmp/copy.pdf");
  });

  it("同一份只推 seq，别的 tab 一格都不动", () => {
    const a = openDocInTabs([], "/tmp/a.pdf", null, "t1", null);
    const b = openDocInTabs(a.tabs, "/tmp/b.md", null, "t2", "t1");
    const again = openDocInTabs(b.tabs, "/tmp/a.pdf", null, NEW, "t2");

    expect(again.tabs).toHaveLength(2);
    expect(again.focus).toBe("t1");
    // b.md 那格的 seq 还是 0
    const bTab = again.tabs.find((t) => t.id === "t2")!;
    expect(bTab.target.kind === "doc" && bTab.target.seq).toBe(0);
  });

  it("当前是空白 tab ⇒ 就地变身（不新增）", () => {
    const tabs: Tab[] = [blankTab("b1")];
    const r = openDocInTabs(tabs, "/tmp/a.pdf", null, NEW, "b1");
    expect(r.tabs).toHaveLength(1);
    expect(r.focus).toBe("b1");
    expect(r.tabs[0].target).toMatchObject({ kind: "doc", path: "/tmp/a.pdf" });
  });

  it("⭐⭐ 当前是**空态的文档 app tab** ⇒ 就地变身（2026-11-26，煊的截图）", () => {
    /*
     * 用户真实走的那条路：启动台点「文档」→ 屏幕上写着「还没有打开的文档」
     * → 点「打开文档」→ 以前会**冒出一个新 tab**，空态那个还留着。
     *
     * 空态 tab 的 target 是 `{kind:"app", appId:"doc-viewer"}`（不是 blank），
     * 所以只认 blank 的旧判据在这儿是空转的 —— 这条专门咬住它。
     */
    const tabs: Tab[] = [{ id: "a1", target: { kind: "app", appId: DOC_VIEWER_APP_ID } }];
    const r = openDocInTabs(tabs, "/tmp/a.pdf", null, NEW, "a1");
    expect(r.tabs).toHaveLength(1);
    expect(r.focus).toBe("a1");
    expect(r.tabs[0].target).toMatchObject({ kind: "doc", path: "/tmp/a.pdf" });
  });

  it("当前是**别的 app** 的 tab ⇒ 新开一格（不抢人家的泊位）", () => {
    const tabs: Tab[] = [{ id: "x1", target: { kind: "app", appId: "wb-sample-mcp" } }];
    const r = openDocInTabs(tabs, "/tmp/a.pdf", null, NEW, "x1");
    expect(r.tabs).toHaveLength(2);
    expect(r.focus).toBe(NEW);
    // 原来那个 tab 一格都不许动
    expect(r.tabs[0].target).toEqual({ kind: "app", appId: "wb-sample-mcp" });
  });

  it("当前是**别的 doc tab** ⇒ 新开一格（不是替换）", () => {
    const a = openDocInTabs([], "/tmp/a.pdf", null, "t1", null);
    const b = openDocInTabs(a.tabs, "/tmp/b.pdf", null, NEW, "t1");
    expect(b.tabs).toHaveLength(2);
  });

  it("路径判据是**逐字相等**：不规范化、不忽略大小写", () => {
    const a = openDocInTabs([], "/tmp/A.pdf", null, "t1", null);
    const b = openDocInTabs(a.tabs, "/tmp/a.pdf", null, NEW, "t1");
    // 两个 tab —— 「看起来像同一个文件」的猜测猜错一次就是灾难
    expect(b.tabs).toHaveLength(2);
  });

  it("`editing` 原样落进 target（null 就是不能标注，不退化成 path）", () => {
    const r = openDocInTabs([], "/tmp/a.pdf", null, "t1", null);
    const target = r.tabs[0].target;
    expect(target.kind === "doc" && target.editing).toBe(null);
  });
});

describe("canBecomeDoc —— 「这个泊位能装一份文档吗」", () => {
  it("空白 tab 能（从前点 ＋ 开出来的那种）", () => {
    expect(canBecomeDoc({ kind: "blank" })).toBe(true);
  });

  it("空态的文档 app tab 也能（启动台点「文档」那种）", () => {
    expect(canBecomeDoc({ kind: "app", appId: DOC_VIEWER_APP_ID })).toBe(true);
  });

  it("别的 app 不能 —— 它有自己的一份界面，不能被文档顶掉", () => {
    expect(canBecomeDoc({ kind: "app", appId: "wb-sample-mcp" })).toBe(false);
  });

  it("已经装着一份的 doc tab 不能（换文件=新开一格，这是「多开」）", () => {
    expect(canBecomeDoc({ kind: "doc", path: "/tmp/a.pdf", editing: null, seq: 0 })).toBe(false);
  });
});

describe("doc tab 在「按 app 计」的判据里算 doc-viewer", () => {
  const tabs: Tab[] = [docTab("d1", "/tmp/a.pdf", null), docTab("d2", "/tmp/b.md", null)];

  it("appIdOfTarget：doc ⇒ doc-viewer；blank ⇒ null", () => {
    expect(appIdOfTarget({ kind: "doc", path: "/x", editing: null, seq: 0 })).toBe("doc-viewer");
    expect(appIdOfTarget({ kind: "blank" })).toBeNull();
    expect(appIdOfTarget({ kind: "app", appId: "w-1" })).toBe("w-1");
  });

  it("openCount 把 doc tab 算进去（否则 MCP 引用计数与启动台都会错）", () => {
    expect(openCount(tabs, "doc-viewer")).toBe(2);
  });

  it("findAppTab 找得到 doc tab", () => {
    expect(findAppTab(tabs, "doc-viewer")).toBe("d1");
  });

  it("启动台候选里**没有**文档 app（已经开着）", () => {
    const ids = openCandidates(tabs, WORKBENCHES).map((w) => w.id);
    expect(ids).not.toContain("doc-viewer");
  });

  it("关掉一格不误伤另一格", () => {
    const after = closeTabById(tabs, "d1");
    expect(after.map((t) => t.id)).toEqual(["d2"]);
  });
});

describe("findDocTab", () => {
  it("找不到 ⇒ null（不是 0，也不是空串）", () => {
    expect(findDocTab([], "/tmp/a.pdf")).toBeNull();
  });
});

describe("tab 上的名字 / Badge", () => {
  it("doc tab 显示**文件名**（多开后这是唯一能分清两个 tab 的信息）", () => {
    const tab = docTab("d1", "/Users/x/报告 2026-11.pdf", null);
    expect(labelOfTab(tab, WORKBENCHES, "新标签页")).toBe("报告 2026-11.pdf");
  });

  it("app tab 仍显示目录里的名字（走 i18n：`appNameOf`）；目录里没有就显示 id（不编）", () => {
    const app = WORKBENCHES.find((w) => w.id === "doc-viewer")!;
    expect(labelOfTab({ id: "t", target: { kind: "app", appId: "doc-viewer" } }, WORKBENCHES, "X")).toBe(
      appNameOf(app),
    );
    expect(
      labelOfTab({ id: "t", target: { kind: "app", appId: "gone" } }, WORKBENCHES, "X"),
    ).toBe("gone");
  });

  it("blank 用调用方给的那句（文案归 i18n）", () => {
    expect(labelOfTab(blankTab("b"), WORKBENCHES, "新标签页")).toBe("新标签页");
  });

  it("doc tab 的 Badge 是**后缀**，不是 app 的那个字", () => {
    expect(badgeOfTab(docTab("d", "/tmp/a.pdf", null), WORKBENCHES)).toBe("PDF");
    expect(badgeOfTab(docTab("d", "/tmp/a.MD", null), WORKBENCHES)).toBe("MD");
  });

  it("没后缀给 `?`，不是 null（空 Badge 看起来像布局坏了）", () => {
    expect(badgeOfTab(docTab("d", "/tmp/Makefile", null), WORKBENCHES)).toBe("?");
  });

  it("blank 的 Badge 是 null（不编占位字符）", () => {
    expect(badgeOfTab(blankTab("b"), WORKBENCHES)).toBeNull();
  });

  /**
   * 图标（2026-11-29）—— app tab 才有，而且**只有目录里那个 app 自己的**。
   *
   * ⚠️ 这三条一起才有意义：
   *   · app 有 ⇒ 拿到它（不是随便一个）
   *   · doc 没 ⇒ 后缀字才是信息（五个 doc tab 同一个图标等于没标记）
   *   · 目录里没有 ⇒ null，**不编一个默认图标**（跟名字同一条规矩）
   */
  it("app tab 的图标 = 目录里那个 app 的 `icon`", () => {
    const app = WORKBENCHES.find((w) => w.id === "doc-viewer")!;
    const tab = { id: "t", target: { kind: "app" as const, appId: "doc-viewer" } };
    expect(iconOfTab(tab, WORKBENCHES)).toBe(app.icon);
    // 正对照：这个 app 真的带图标（否则上面一句是 `undefined === undefined`，假绿）
    expect(app.icon, "doc-viewer 没有 icon —— 这条测试就失去意义了").toBeTruthy();
  });

  it("doc tab **没有**图标（它用后缀字，见 `badgeOfTab`）", () => {
    expect(iconOfTab(docTab("d", "/tmp/a.pdf", null), WORKBENCHES)).toBeNull();
  });

  it("blank **没有**图标", () => {
    expect(iconOfTab(blankTab("b"), WORKBENCHES)).toBeNull();
  });

  it("app 不在目录里 ⇒ **null**（不编一个默认图标）", () => {
    const tab = { id: "t", target: { kind: "app" as const, appId: "gone" } };
    expect(iconOfTab(tab, WORKBENCHES)).toBeNull();
  });

  it("iconUrlOfTab：外部 MCP App 的图片图标只在 app tab 上返回；doc / blank / 不在目录 ⇒ null", () => {
    const app = { id: "mcp-x", badge: "X", iconUrl: "https://example.test/x.png", mount: { kind: "mcp" as const, serverId: "s", tool: "t" } };
    const appTab = { id: "t", target: { kind: "app" as const, appId: "mcp-x" } };
    expect(iconUrlOfTab(appTab, [app])).toBe("https://example.test/x.png");
    // 没有 iconUrl 的 app（内建 / 无图标的 MCP App）⇒ null
    const noUrl = { id: "mcp-y", badge: "Y" };
    expect(iconUrlOfTab({ id: "t", target: { kind: "app" as const, appId: "mcp-y" } }, [noUrl])).toBeNull();
    expect(iconUrlOfTab(docTab("d", "/tmp/a.pdf", null), [app])).toBeNull();
    expect(iconUrlOfTab(blankTab("b"), [app])).toBeNull();
    expect(iconUrlOfTab({ id: "t", target: { kind: "app" as const, appId: "gone" } }, [app])).toBeNull();
  });
});

describe("fileNameOf / extOf", () => {
  it("两种分隔符都认（Windows 路径在 mac 上也要切对）", () => {
    expect(fileNameOf("C:\\Users\\x\\报告.pdf")).toBe("报告.pdf");
    expect(fileNameOf("/Users/x/报告.pdf")).toBe("报告.pdf");
  });

  it("后缀只看最后一个点", () => {
    expect(extOf("/tmp/报告.2026.11.pdf")).toBe("pdf");
  });

  it("点开头的名字算没有后缀（`.gitignore` 不是 `gitignore` 后缀）", () => {
    expect(extOf("/tmp/.gitignore")).toBe("");
  });

  it("目录名里的点不算后缀", () => {
    expect(extOf("/tmp/v1.2/README")).toBe("");
  });
});

/**
 * ⭐⭐ **#1098：「展示落到哪一格」和「界面渲染哪一格」用的是两个源。**
 *
 * ## 错位的形状（2026-11-27 实测）
 *
 * | 环节 | 用哪个 id | 越界时 |
 * |---|---|---|
 * | 过滤（`applyDocShow` 比 `wb.view.agent.id`） | `deriveView` 的 `agent.id` | **fallback 到 `agents[0]`** |
 * | 落位（`wb.openDoc` → `tabsOfActive()`） | 裸 `activeAgentId` | 原样用，不校验 |
 *
 * 两个源一旦岔开（`activeAgentId` 指向一个不在 `agents` 里的 id），tab 会建进
 * 一个**没人渲染**的格子 —— 右栏被 `wbOpen = true` 强行展开，里面是空的。
 *
 * 用户看到的就是：「它说打开了，我看到右栏弹出来，可是没有文档」。
 *
 * ## ⚠️ 这两条是**现状的钉子**，不是契约
 *
 * 第一条现在是**绿的** —— 它钉住的是 bug 的形状。把它写成「期望 tabs 为空」是
 * 故意的：改的时候它会红，红的时候**不要改断言去迁就**，而是把这条翻成
 * `expect(v.tabs).toHaveLength(1)`（那才是修好之后该有的读数）。
 *
 * 第二条是对照：同一个 id 在列表里时两处看到同一格 ⇒ 证明上面那条不是
 * 「openDocInTabs 本身坏了」，是**两个源**的事。
 *
 * ## ⚠️ 可达性（如实标注）
 *
 * 这条只证了「岔开之后会怎样」，**没有**证「真机上岔开是怎么发生的」。
 * 全仓写 `activeAgentId` 的只有两处：`loadAgents()`（有 `stillThere` 校验）
 * 和 `selectAgent()`（**零校验**，调用方 `events/wire.ts` 的 `agent/select`）。
 * 所以真实窗口是「选中的那个人已经不在列表里、而列表还没重扫」——
 * 具体哪条路径能撞上，没实测。
 */
describe("⭐⭐ #1098 —— 落位与渲染是不是同一个源", () => {
  const AGENTS = [
    { id: "a1", name: "阿呆", avatar: "呆", preview: "", openTabs: [] },
    { id: "a2", name: "er", avatar: "er", preview: "", openTabs: [] },
  ];

  it("岔开时：tab 建出来了，但 deriveView 看不见它（右栏是空的）", () => {
    // 用户当时的处境：激活的会话 id 已经不在 agents 列表里
    const ui: UiState = { activeAgentId: "ghost", wbOpen: true, tabs: {}, activeTabByAgent: {} };
    // openDoc 的落位：裸 activeAgentId（= "ghost"）
    const opened = openDocInTabs(ui.tabs["ghost"] ?? [], "/tmp/a.md", null, "d1", "ghost");
    expect(opened.tabs).toHaveLength(1);

    // deriveView 的渲染：fallback 到 agents[0]（= "a1"），看不见 ghost 那一格
    const v = deriveView({ ...ui, tabs: { ghost: opened.tabs } }, AGENTS, WORKBENCHES);
    expect(v.agent?.id).toBe("a1");
    // ⚠️ 现状（bug 的形状）：屏幕上什么都没有。修好后改成长度 1。
    expect(v.tabs).toEqual([]);
  });

  it("对照：id 在列表里时，两处看到的是同一格（证明上面不是 openDocInTabs 坏了）", () => {
    const ui: UiState = {
      activeAgentId: "a1",
      wbOpen: true,
      tabs: {},
      activeTabByAgent: {},
    };
    const opened = openDocInTabs([], "/tmp/a.md", null, "d1", "a1");
    const v = deriveView({ ...ui, tabs: { a1: opened.tabs } }, AGENTS, WORKBENCHES);
    expect(v.agent?.id).toBe("a1");
    expect(v.tabs).toHaveLength(1);
  });
});
