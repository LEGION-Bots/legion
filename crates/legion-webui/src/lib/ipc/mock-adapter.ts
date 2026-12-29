import { MINIMAL_PDF, MOCK_DOC_ANNOTATIONS, MOCK_DOC_DOCX, MOCK_DOC_GLB, MOCK_DOC_HTML, MOCK_DOC_MD, MOCK_DOC_PPTX, MOCK_DOC_XLSX } from "../document/fixtures";
import { todoMockHandlers } from "../todo/mock";
import { boardMockHandlers } from "../board/mock";
import { scheduleMockHandlers } from "../schedule/mock";
import { messagesMockHandlers } from "../messages/model";
// ⭐ 宣传片演示夹具（`?promo=1`，2026-12-19）—— 一套专门为对外演示写的人设。
//    开关在 `promoActive()`（查 `location.search`）；非浏览器环境永远 false ⇒ 原夹具不变。
import {
  PROMO_ACCOUNT,
  PROMO_CHIEF_ID,
  PROMO_GROWTH,
  promoActive,
  promoAgents,
  promoDiscovered,
  promoTurns,
} from "./promo-fixture";
import { processesMockHandlers } from "../processes/mock";
import { providersMockHandlers } from "../providers/mock";
import {
  listModels as modelsListMock,
  prefsOfAgent as modelsPrefsOfAgent,
  setAgentModel as modelsSetMock,
} from "../models/mock";
import type {
  Agent,
  AvatarSpec,
  ChiefView,
  DiscoveredAgent,
  HubCacheInfo,
  McpAuthState,
  McpCapability,
  McpCost,
  McpServerConfig,
  McpServerView,
  MailContactRow,
  OrgView,
  RegistryInfo,
  StoredMessage,
  StoredToolCall,
  StoredTurn,
  ToolCallBrief,
  ToolCallDetail,
  ToolCallPage,
  ToolDescriptor,
  TurnBrief,
  PreferencesFile,
  SkillRootRow,
  SkillRow,
  ViewerId,
  UpdateStatus,
} from "./contract";
import type {
  CommandArgs,
  CommandName,
  CommandResult,
  EventName,
  EventPayload,
  IpcAdapter,
  UnlistenFn,
} from "./types";

/**
 * mock 处理器表。
 *
 * 类型是「每个命令都必须有一个假实现」——在 contract.ts 里加一条命令，
 * 这里不补的话 TS 直接报错。这就保证 mock 永远与契约同步。
 */
export type MockHandlers = {
  [K in CommandName]: (
    args: CommandArgs<K>,
  ) => CommandResult<K> | Promise<CommandResult<K>>;
};

/**
 * mock 的全局配置。
 *
 * latency 默认 **0 = 确定性**（AGENTS.md §2.1）。想看 loading 态时，
 * 在 CDP 里 `__MOCK_CONFIG__.latency = 300` 即可，不要写死在 handler 里。
 */
export const mockConfig = {
  latency: 0,
  /**
   * 「保存对话框」的结局 —— 快通道里没有系统对话框，只能开关模拟（#334）。
   *
   * CDP 里切：`__MOCK_CONFIG__.saveText = "cancel"`
   *
   * ⚠️ 三种结局 **必须都能演** —— 这个命令的价值全在「取消 ≠ 失败」上，
   * 只模拟成功的话，快通道对这一条毫无证据。
   */
  saveText: "ok" as "ok" | "cancel" | "fail",
  /**
   * ⭐ **谁是这个 mock 组织的总管**（#1111）—— `null` = 没有。
   *
   * CDP 里可直接改：
   * · `__MOCK_CONFIG__.chief = null` → 演 `vacant`（启动应退回第一个）
   * · `__MOCK_CONFIG__.chief = "不存在的"` → 演 `stale`（界面应提示）
   *
   * ⚠️ 改完要刷新页面：启动时的「选谁」只在 `loadAgents` 那一次读它。
   */
  chief: (promoActive() ? PROMO_CHIEF_ID : "er") as string | null,
  /**
   * ⭐ 「开源许可」清单的假结局（#1587）。
   *
   * · `"ok"`（默认）= 返回夹具
   * · `"missing"` = reject（演「安装包里没这份文件」那条路）
   *
   * CDP 里切：`__MOCK_CONFIG__.notices = "missing"`，然后重新点一下那一节（会重新挂载、重新发 IPC）。
   */
  notices: "ok" as "ok" | "missing",
  /**
   * ⭐ 「文档打不开」的假结局（2026-12-29，DocApp 错误页用）。
   *
   * · `""`（默认）= 正常
   * · `"info"` = `docInfo` reject（找不到文件）—— 用户截图里那一句原话
   * · `"read"` = `readDocFile` reject（读不出字节）
   *
   * CDP 里切：`__MOCK_CONFIG__.docFail = "info"`，再在右栏「⋯ → 重读」点一下
   * （或重新开一份）。
   */
  docFail: "" as "" | "info" | "read",
  /**
   * ⭐ 工具栏「出口」动作的假结局（2026-12-29）—— 快通道演 `DocApp` 的 actionError 浮条。
   * `false`（默认）= 正常；`true` = `openWithDefault` / `revealInFolder` / `saveFileAs` 抛错。
   *
   * CDP 里切：`__MOCK_CONFIG__.docActionFail = true`，再点工具栏那三个按钮之一。
   */
  docActionFail: false,
};

/**
 * ⭐ **视频元信息的夹具**（#719 第二刀）—— 快通道里验「封面 + 半透明播放键」。
 *
 * ⚠️ 快通道（`npm run dev` 的浏览器）**拿不到真 API**：b 站那个接口没有
 *    `Access-Control-Allow-Origin`（实测）。真数据只有 Tauri 壳里那条
 *    `video_meta` 给得了。
 *
 * ⚠️ 但夹具必须是**真能加载的 URL** —— 否则改完卡片在快通道里看不到封面，
 *    等于没验。下面这两个值是 2026-11-24 实测过的真封面 / 标题。
 *
 * ⚠️ `__calls` 记录**每一次调用**（`provider:id`）—— 快通道里验：
 * · 「打开聊天不发任何请求」⇒ 应该一条都没有；
 * · 「同一条视频只抓一次」⇒ 同一个 key 不该出现两次。
 *   CDP: `__MOCK_VIDEO_META__.__calls`
 */
export const mockVideoMeta = {
  title: "《蓝色星原：旅谣》涂山小玉PV | 一笺桃花",
  author: "蓝色星原旅谣",
  coverUrl:
    "https://i0.hdslb.com/bfs/archive/507578558f1b39336c3c620275410f15065d6b77.jpg",
  durationSecs: 356 as number | undefined,
  /** 每次调用的 `provider:id`。验「有没有重复抓」就看它。 */
  __calls: [] as string[],
  /** 设成 true 就模拟「查不到」（封面和标题都空）。CDP: `__MOCK_VIDEO_META__.empty = true` */
  empty: false,
};

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const maybeDelay = () =>
  mockConfig.latency > 0 ? sleep(mockConfig.latency) : Promise.resolve();

/**
 * 快捷键配置的内存态 —— 快通道里模拟「存住了」，但**页面刷新即失效**。
 *
 * ⚠️ 刻意不用 localStorage（理由见 `readHotkeys` 的注释）：
 * 那会让持久化在浏览器里**假成立**，而真路径（Rust 写文件）根本没被验过。
 * 判据：宁可快通道里每次回默认，也不制造一个「看起来通了」的假象。
 */
const mockHotkeyStore = {
  _v: null as Record<string, string | null> | null,
  get() {
    return this._v;
  },
  set(v: Record<string, string | null>) {
    this._v = v;
  },
};

/**
 * 授信名单的内存态（#1283）—— 「见过的地址」在快通道里只能用假数据演。
 *
 * ⚠️ 刷新即失效（跟 `mockPrefStore` 一样）。场景用 `?contacts=empty|error` 切：
 * `filled`（缺省）→ 两行假数据（一行未登记、一行登记过）；
 * `empty` → 空表（「还没人来过信」）；`error` → 读不到（要在界面上看到错误态而不是空表）。
 */
function contactsScenario(): "filled" | "empty" | "error" {
  if (typeof location === "undefined") return "filled";
  const q = new URLSearchParams(location.search).get("contacts");
  return q === "empty" || q === "error" ? q : "filled";
}

const mockMailContactsStore = {
  _v: null as MailContactRow[] | null,
  seed(): MailContactRow[] {
    return [
      {
        addr: "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat",
        raw: "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat",
        state: "unknown",
        label: null,
        note: null,
        channel: "weixin",
        received: 32,
        sent: 28,
        lastAt: "2026-12-20T14:03:37Z",
      },
      {
        addr: "laopo@qq.com",
        raw: null,
        state: "registered",
        label: "老婆",
        note: "产品群里的那个",
        channel: "email",
        received: 3,
        sent: 2,
        lastAt: "2026-12-18T09:12:00Z",
      },
    ];
  },
  get(): MailContactRow[] {
    if (this._v === null) this._v = this.seed();
    return this._v;
  },
};

/** 偏好设置的内存态 —— 同样**刷新即失效**（判据见 `readPreferences`） */
const mockPrefStore = {
  _v: null as PreferencesFile | null,
  get() {
    return this._v;
  },
  set(v: PreferencesFile) {
    this._v = { ...v };
  },
};

/**
 * MCP 订阅源的内存态 —— 同样**刷新即失效**（判据见 `readPreferences`）。
 *
 * ⚠️ `null` = 「没配过」⇒ 返回默认源（内置精选 = dgc 自营 registry）。
 * **空数组是明确的一条事实**（用户把源删光了），必须原样返回 —— 这是 Rust 侧
 * `registries::load` 的 `Ok(None)` vs `Ok(Some(空列表))` 在 mock 这边的对应物。
 * 混成一个值 ⇒ 每次刷新都把用户删掉的源又冒出来。
 */
export const mockRegistryStore = {
  _v: null as RegistryInfo[] | null,
  get() {
    return this._v;
  },
  set(v: RegistryInfo[]) {
    this._v = v.map((r) => ({ ...r }));
  },
  /** 测试用：回到「没配过」（⚠️ 测完不清会污染同一进程里的下一个用例） */
  reset() {
    this._v = null;
  },
};

/**
 * 默认的内置源（dgc 自营 registry）—— 跟 Rust `registries::default_list()` 一字不差。
 *
 * ⚠️ `url: null`（煊 2026-12-16：自营 registry 地址不暴露）—— 地址在构建期从
 * 环境变量 `VITE_DGC_MCP_REGISTRY_URL` 注进前端（`hub/official-source.ts`
 * 的 `dgcRegistryUrl()`），列表这一层不给。
 */
function defaultMockRegistries(): RegistryInfo[] {
  return [
    {
      id: "builtin",
      name: "精选",
      url: null,
      enabled: true,
    },
  ];
}

/**
 * ⭐ 剪贴板内存态 —— 快通道里模拟系统剪贴板。
 *
 * ⚠️ **默认全空**，不是「模板假数据」。判据（跟 `mockHubCacheStore` 同一个）：
 * 快通道里必须能看到「剪贴板里什么都没有」这个态 —— 它恰恰是最需要验的
 * （能不能顺畅落回浏览器默认粘贴，而不是凭空插一张卡）。
 *
 * 要验卡片就显式种：
 * ```js
 * __MOCK_CLIPBOARD__.files = ["/Users/x/Desktop/合页总图.pdf"]
 * __MOCK_CLIPBOARD__.image = "/Users/x/Desktop/现场照片.png"
 * __MOCK_CLIPBOARD__.text  = "'/Users/x/a.png'"
 * ```
 */
export const mockClipboard = {
  files: [] as string[],
  /** 非空 = 「剪贴板里有图」，值是落盘后的假路径 */
  image: "",
  /** 非空 = 「剪贴板里有文本」 */
  text: "",
  reset() {
    this.files = [];
    this.image = "";
    this.text = "";
  },
};

/**
 * hub 缓存的内存态 —— 一个源一份，**刷新即失效**。
 *
 * ⚠️ 内容用 `FakeHubSource` 的真形状夹具（不是另造一套）——
 * 判据：界面在快通道里看到的数据形状必须跟真源归一化后**完全一致**，
 * 否则 P3 画出来的东西接了真源就变形。
 *
 * `null` = **没拉过**（契约里 `getMcpHubCache` 的 `null` 就是这个意思）。
 */
export const mockHubCacheStore = {
  _v: new Map<string, HubCacheInfo | null>(),
  get(sourceId: string): HubCacheInfo | null {
    if (this._v.has(sourceId)) return this._v.get(sourceId) ?? null;
    // 没显式设过 ⇒ 「没拉过」。
    //
    // ⚠️ **不拿 `FakeHubSource` 自动兜底**：那会让快通道里永远看不到
    // 「没拉过」这个态，而 P3 的空态/首次加载正是要靠它验的。
    // 需要假数据的场景由调用方显式种：
    //   `__MOCK_HUB_CACHE__.set("builtin", { entries, fetchedAt })`
    return null;
  },
  set(sourceId: string, v: HubCacheInfo | null) {
    this._v.set(sourceId, v);
  },
};

/**
 * `/` 补全面板的候选 —— 快通道里**可变**的内存态。
 *
 * ## ⚠️ 为什么必须可变（2026-11-23，煊报的 bug）
 *
 * 之前这里是 listSkills 内部写死的数组。于是这条判据**在快通道里根本
 * 表达不出来**：
 *
 * > 往 skills 目录里放一本新的 ⇒ 关掉面板再按 `/` ⇒ 候选多一本。
 *
 * 而它恰恰就是那个 bug 的主题：前端把 `listSkills` 的结果缓存了整个
 * session，得重启才更新。清单不会变的环境里，「会不会重拉」测不出来。
 *
 * CDP 用法（同 `__MOCK_HUB_CACHE__` 那套先例）：
 *
 * ```js
 * __MOCK_SKILLS__.add({ name: "new-one", summary: "刚放的", path: "C:\\x\\SKILL.md" });
 * __MOCK_SKILLS__.reset();
 * ```
 *
 * ⚠️ 假数据故意包含三种**真机上会碰到**的形状：
 * - 一本 `summary: ""`（43 本真技能里 9 本没写 description）
 * - 一本名字带连字符
 * - 一本在**生态架**且名字带 `/`（`daisyui/usage` 那种嵌套，名字 = 相对目录路径）
 */
const MOCK_SKILL_ROOT = "C:\\Users\\mock\\.legion\\skills";
const MOCK_ECO_ROOT = "C:\\Users\\mock\\.agents\\skills";

function seedSkillRows(): SkillRow[] {
  const rows: [string, string, string][] = [
    ["agent-data-mcp", "把「agent 想查某台服务器的数据」升级成一个自托管只读 MCP server", MOCK_SKILL_ROOT],
    ["daisyui/usage", "daisyUI 5 的用法规则（npx skills 装的嵌套 skill）", MOCK_ECO_ROOT],
    ["verify-discipline", "验证纪律 —— 怎么确保你以为的「绿」是真的绿", MOCK_SKILL_ROOT],
    ["windows-env", "这台 Windows 机器上跑命令的坑表", MOCK_SKILL_ROOT],
    ["no-description-skill", "", MOCK_SKILL_ROOT],
  ];
  // ⚠️ 名字带 `/` 时路径也带 —— 跟 Rust 那边「名字 = 目录路径」一致
  return rows
    .map(([name, summary, base]) => ({
      name,
      summary,
      path: `${base}\\${name.replace(/\//g, "\\")}\\SKILL.md`,
    }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

export const mockSkillRoots: SkillRootRow[] = [
  { label: "", path: MOCK_SKILL_ROOT },
  { label: "ecosystem", path: MOCK_ECO_ROOT },
];

export const mockSkillRows: SkillRow[] = seedSkillRows();

/** 快通道里往「skills 目录」里放一本 —— 验「会不会重拉」用的。 */
export const mockSkills = {
  rows: mockSkillRows,
  roots: mockSkillRoots,
  /** 加一本，并保持 name 升序（跟 Rust 侧 `sort_skills` 同一个判据） */
  add(row: SkillRow) {
    mockSkillRows.push(row);
    mockSkillRows.sort((a, b) => a.name.localeCompare(b.name));
  },
  reset() {
    mockSkillRows.length = 0;
    mockSkillRows.push(...seedSkillRows());
  },
};

/**
 * 应用版本号 —— **故意写死的假值**（`mock` 后缀一眼能认出是假后端）。
 *
 * ## 为什么现在写死反而是对的（#365，2026-11-14）
 *
 * 以前它读 `__APP_VERSION__`（vite 从 `tauri.conf.json` 注入）。
 * 那个宏在 #285 之后就恒为 `undefined` 了，于是 mock 也跟着假到看不见。
 *
 * 现在真版本只有一条路：`ipc.call("getVersion")` → Rust `env!("CARGO_PKG_VERSION")`。
 * mock adapter 的职责是「假后端」——它**根本拿不到**编译期常量。
 * ⇒ 与其造一个「看着像真的」值（那才是静默失败），不如给一个
 * **一看就知道是假的**值：`0.0.0-mock`。
 *
 * ⚠️ mock 模式下看到 `0.0.0-mock` 是**正确的**，不是 bug。
 */
const APP_VERSION = "0.0.0-mock";

/**
 * ⭐ **自更新**的 mock 旋钮（#700 S4b）。
 *
 * 默认返回「已是最新」—— 快通道里没人想看更新弹窗。
 * 要在浏览器里看那四种界面，在 CDP 里改这个对象：
 *
 * ```js
 * __MOCK_UPDATE__.nextCheck = {
 *   kind: "available", current: "0.0.0-mock", version: "0.6.2",
 *   date: 1796190000, notes: "- 新增自动更新\n- 修了个崩溃"
 * };
 * ```
 *
 * ⚠️ **不是一个 boolean 开关**：更新的重点就是「四种状态长得不一样」，
 * 而一个 `hasUpdate` 布尔永远测不到「失败跟最新长得像」那个错。
 */
export const mockUpdate = {
  /** 下一次 `updateCheck` 返回什么。直改它。 */
  nextCheck: { kind: "up_to_date", current: APP_VERSION } as UpdateStatus,
  /** `updateDownload` 返回什么（默认模拟一个 17MB 的包）。 */
  downloadResult: null as UpdateStatus | null,
  /** `updateInstall` 返回什么。 */
  installResult: null as UpdateStatus | null,
  /** 调用记录 —— 测试里断言「该调的都调了 / 不该调的没调」。 */
  calls: [] as string[],
};

// 挂到 window 上，CDP 里能直改（跟 `__MOCK_VIDEO_META__` 那套先例一致）。
(globalThis as { __MOCK_UPDATE__?: typeof mockUpdate }).__MOCK_UPDATE__ = mockUpdate;

/**
 * 「开源许可」清单夹具（#1587）—— 真清单是随包的 1 MB `THIRD-PARTY-NOTICES.md`，
 * 这里只要能把**三类结构**渲染出来：标题/表格、`### 许可名` + Used by、围栏代码块。
 * ⚠️ 写了 【MOCK】 两个字：快通道里一眼能分清“夹具”还是“真清单”。
 */
const MOCK_THIRD_PARTY_NOTICES = [
  "# 第三方开源许可 / Third-Party Notices",
  "",
  "【MOCK】快通道夹具 —— 真实清单是安装包里的 `licenses/THIRD-PARTY-NOTICES.md`，由 Rust 读入。",
  "",
  "## Rust crates",
  "",
  "| 许可 | crate 数 |",
  "|---|---|",
  "| MIT License | 595 |",
  "| Apache License 2.0 | 17 |",
  "",
  "### MIT License",
  "",
  "**Used by**",
  "",
  "- `serde` 1.0.0 — <https://github.com/serde-rs/serde>",
  "- `tokio` 1.0.0 — <https://github.com/tokio-rs/tokio>",
  "",
  "```",
  "MIT License",
  "",
  "Permission is hereby granted, free of charge, to any person obtaining a copy…",
  "```",
  "",
  "## npm 包（前端）",
  "",
  "### MIT",
  "",
  "**Used by**",
  "",
  "- `marked` 18.1.1 — <https://github.com/markedjs/marked>",
  "",
  "```",
  "MIT License — mock fixture",
  "```",
  "",
  "### Apache License 2.0",
  "",
  "**Used by**",
  "",
  "- `mock-crate` 0.0.1 — <https://example.com/mock-crate>",
  "",
  "```",
  // ⚠️ 这一段故意撑到 > 6,000 字符（EXCERPT_MAX）—— 快通道里才看得到「截取 + 查看更多」
  ...Array.from({ length: 300 }, (_, i) => `   mock license body line ${i + 1}`),
  "```",
].join("\n");

export const mockHandlers: MockHandlers = {
  greet: async ({ name }) => {
    await maybeDelay();
    return `【MOCK】你好，${name || "匿名"}！这是假后端返回的，没有碰 Rust。`;
  },
  /** 深链队列（mock）—— 见 `mockDeepLink`（CDP: `__MOCK_DEEPLINK__.push(...)`） */
  deepLinkTake: async () => {
    await maybeDelay();
    return mockDeepLink.take();
  },
  getVersion: async () => {
    await maybeDelay();
    return APP_VERSION;
  },

  /**
   * 构建模式（`contract.ts::buildInfo`）。
   *
   * ⚠️ 这里返回 `isDev: true` **不是编的**，是准确的：
   * mock adapter 只在「没有 Tauri 壳」时用 —— 也就是 `npm run dev`
   * 直接在浏览器里开，那本来就是开发环境。
   *
   * 跟 `getVersion` 那个 `0.0.0-mock` 不同：版本号拿不到编译期常量只能造假值，
   * 而「这是不是开发环境」在这里是**可以如实回答**的。
   */
  buildInfo: async () => {
    await maybeDelay();
    return { profile: "dev", isDev: true, version: APP_VERSION, buildId: "mock" };
  },
  /**
   * 第三方开源许可清单（`contract.ts::readThirdPartyNotices`，issue #1587）。
   *
   * ⚠️ 快通道里返回的是**夹具**（不是 1 MB 真文件）—— 真文件由 Rust 读入安装包的
   * `licenses/THIRD-PARTY-NOTICES.md`。夹具保留了真清单的三类结构：
   * 标题 / 口径、分布表格、`### 许可名` + **Used by** + 围栏代码块。
   */
  readThirdPartyNotices: async () => {
    await maybeDelay();
    if (mockConfig.notices === "missing") {
      throw (
        "找不到第三方开源许可清单（docs/licenses/THIRD-PARTY-NOTICES.md）。" +
        "找过：<mock>/licenses/THIRD-PARTY-NOTICES.md；<repo>/docs/licenses/THIRD-PARTY-NOTICES.md。" +
        "安装包可能不完整 —— 重装一次试试。"
      );
    }
    return { path: "<mock>/licenses/THIRD-PARTY-NOTICES.md", text: MOCK_THIRD_PARTY_NOTICES };
  },
  /**
   * 平台信息原语（issue #2）。
   *
   * ⚠️ **故意返回跟本机不同的值**（`"mock"`）——理由同 `MOCK_PROFILES_ROOT`：
   * 夹具要是长得像真数据，快通道里就分不清「读到了真平台」还是「走了 mock」。
   * 真值只在慢通道出现。
   */
  osInfo: async () => {
    await maybeDelay();
    /*
     * ⚠️ 快通道里报 "mock"，但**快捷键显示需要真实平台**（`⌘` vs `Ctrl`）。
     * 这里按 UA 回一个近似值 —— 只是让快通道看起来对，**不是决策依据**
     * （真环境走 `std::env::consts::OS`）。想验另一个平台用 `?platform=macos|windows`。
     */
    const ua = globalThis.navigator?.userAgent ?? "";
    const osName = /Mac|iPhone|iPad/i.test(ua) ? "macos" : /Win/i.test(ua) ? "windows" : "linux";
    return { osName, arch: "mock" };
  },
  /**
   * 快捷键配置 —— **内存态**，刷新页面就回默认。
   *
   * ⚠️ 快通道里**刻意不写 localStorage**：那会让「改了键刷新还在」这件事
   * 在浏览器里假成立，而真环境（Rust）压根没验过。宁可每次回默认，
   * 让「持久化」这件事只在慢通道里被证明。
   */
  readHotkeys: async () => {
    await maybeDelay();
    return mockHotkeyStore.get() ?? null;
  },
  writeHotkeys: async ({ bindings }) => {
    await maybeDelay();
    mockHotkeyStore.set(bindings as Record<string, string | null>);
    return true;
  },
  /**
   * 偏好设置 —— 内存态，**刷新回默认**（跟 hotkeys 同一判据）。
   *
   * ⚠️ 快通道里**刻意不写 localStorage**：那会让「改了档位刷新还在」在浏览器里
   * 假成立，而真路径（Rust 写文件）根本没被验过。
   */
  readPreferences: async () => {
    await maybeDelay();
    return mockPrefStore.get();
  },
  writePreferences: async ({ prefs }) => {
    await maybeDelay();
    mockPrefStore.set(prefs);
    return true;
  },

  // ---------- ⭐ 模型供应商（假实现在 `lib/providers/mock.ts`，这里只转发）----------
  //
  // ⚠️ 跟 todo / processes 同一条纪律：**逻辑不写在这里**。
  //    `applyDraft` / `mergeInto` 是纯函数，要能被单测直接调。
  //
  // ⚠️ 这几条**只在用户操作时变**，不靠 timer 自己长（AGENTS.md §2.1）。
  listProviders: async () => {
    await maybeDelay();
    return providersMockHandlers.listProviders();
  },
  saveProvider: async (args) => {
    await maybeDelay();
    return providersMockHandlers.saveProvider(args);
  },
  deleteProvider: async (args) => {
    await maybeDelay();
    return providersMockHandlers.deleteProvider(args);
  },
  testProvider: async (args) => {
    await maybeDelay();
    return providersMockHandlers.testProvider(args);
  },
  // ⭐ 自更新（#700 S4b）—— 五条。真相全在 `mockUpdate` 里（见它的文档）。
  updateCheck: async () => {
    mockUpdate.calls.push("updateCheck");
    await maybeDelay();
    return mockUpdate.nextCheck;
  },
  updateDownload: async ({ expectedVersion }) => {
    mockUpdate.calls.push(`updateDownload:${expectedVersion}`);
    await maybeDelay();
    return (
      mockUpdate.downloadResult ?? {
        kind: "downloaded",
        version: expectedVersion,
        size: 17_825_792,
      }
    );
  },
  updateInstall: async ({ expectedVersion }) => {
    mockUpdate.calls.push(`updateInstall:${expectedVersion}`);
    await maybeDelay();
    return mockUpdate.installResult ?? { kind: "installed", version: expectedVersion };
  },
  updateDiscard: async () => {
    mockUpdate.calls.push("updateDiscard");
    await maybeDelay();
  },
  updateRelaunch: async () => {
    mockUpdate.calls.push("updateRelaunch");
    await maybeDelay();
  },
  /**
   * ⭐ mock 版的「发现 agent」—— **模拟扫目录的结果**。
   *
   * 真实现扫 `~/.legion/profiles/`（`legion-core`）；这里返回夹具，
   * 让快通道在浏览器里也能跑（**mock 的职责就是这个**，见 AGENTS.md §2.1）。
   */
  listAgents: async () => {
    await maybeDelay();
    return {
      root: MOCK_PROFILES_ROOT,
      agents: mockDiscovered.map((a) => withModelPrefs(a)),
    };
  },
  /**
   * ⭐ mock 版的「组织关系」（#1111）。
   *
   * ⚠️ **三态要真算**，不能永远回 `chief`：`vacant` / `stale` 两条
   * 分支在快通道里得能演出来，否则「没有总管 ⇒ 退回第一个」和
   * 「总管位指错人 ⇒ 得提示用户」这两条永远只是 code path，不是证据。
   *
   * 想演 `stale`：CDP 里 `__MOCK_CONFIG__.chief = "不存在的"`，页面刷新。
   */
  orgGet: async () => {
    await maybeDelay();
    return mockOrgView();
  },
  /**
   * ⭐ mock 版的「设 / 清总管」。
   *
   * ⚠️ **不存在的 id 要真的抛错** —— 跟真后端对齐（core 里
   * `set_chief` 会拒）。永远成功的话，「设了个已经走了的伙伴」那条
   * 分支就永远没被验过。
   */
  orgSetChief: async ({ agentId }) => {
    await maybeDelay();
    if (agentId !== null && !mockDiscovered.some((a) => a.id === agentId)) {
      throw new Error(`agent "${agentId}" not found`);
    }
    mockConfig.chief = agentId;
    return mockOrgView();
  },
  /**
   * ⭐ mock 版的「创建 agent」。
   *
   * ⚠️ **有状态**（往 `mockDiscovered` 里 push）—— 这样快通道能验「创建后列表多一个」。
   * 刷新页面就重置，这是对的：**mock 不是数据库**，它只需要证明交互链路通。
   *
   * ⚠️ 重复 id 要**真的抛错**，不能静默成功 ——
   * 否则前端「idTaken」那条分支永远测不到，真环境才发现。
   */
  createAgent: async ({ id, nickname, personality }) => {
    await maybeDelay();

    if (mockDiscovered.some((a) => a.id === id)) {
      // 跟真实现一样：重名要拒。文案由 UI 决定，这里只给原因。
      throw new Error(`agent "${id}" already exists`);
    }

    const created: DiscoveredAgent = {
      id,
      name: nickname || id,
      home: `${MOCK_PROFILES_ROOT}/${id}`,
      ...(nickname ? { nickname } : {}),
      ...(personality ? { personality } : {}),
    };
    mockDiscovered.push(created);
    // ⭐ 跟真后端对齐（#1605）：组织里还没有总管 ⇒ 刚建的这个顶上
    //    （真侧 `org_cmds::ensure_chief_after_create`：只有 vacant 才动，
    //     stale 也不抢）。
    //    ⚠️ 少了这一行，快通道（vite dev）里「建完第一个 agent 皇冠亮没亮」
    //    永远演不出来 —— mock 会一直回 vacant，把修好的链路也照成红的。
    if (mockConfig.chief === null) mockConfig.chief = id;
    return { agent: { ...created } };
  },

  /**
   * 删除 = **移进回收站**（mock 里就是从数组移走 + 记一笔）。
   *
   * ⚠️ mock 的语义要跟真实现**对齐**：真实现返回回收站落点路径，
   * 而且**不真删文件**。mock 里没法模拟「文件还在」，但返回路径这件事要照做
   * —— 否则前端拿到的形状跟真环境不一样（快通道就成了假绿）。
   */
  deleteAgent: async ({ id }) => {
    await maybeDelay();
    const i = mockDiscovered.findIndex((a) => a.id === id);
    if (i < 0) {
      throw new Error(`agent "${id}" not found`);
    }
    // ⭐ 软禁用（#1523）：mock 里也「不真删、挪进已移除表」，跟真实现对齐 —— 
    // 快通道能演「移除后从在编列表消失、在恢复入口里看得见」。
    const [gone] = mockDiscovered.splice(i, 1);
    mockDisabled.push(gone);
    // ⭐ 跟真后端对齐（#1605）：删掉的就是总管 ⇒ 总管位清空
    //    （真侧 `org_cmds::forget_agent_in_org`）。
    if (mockConfig.chief === id) mockConfig.chief = null;
    return { trashPath: `${MOCK_PROFILES_ROOT}/${id}` };
  },
  /** 软禁用（#1523）：列出「已移除」的 agent —— listAgents 的补集。 */
  listDisabledAgents: async () => {
    await maybeDelay();
    return {
      root: MOCK_PROFILES_ROOT,
      agents: mockDisabled.map((a) => withModelPrefs(a)),
    };
  },
  /** 软禁用（#1523）：把「已移除」的请回在编列表，跟真实现同一套语义。 */
  restoreAgent: async ({ id }) => {
    await maybeDelay();
    const i = mockDisabled.findIndex((a) => a.id === id);
    if (i < 0) {
      throw new Error(`disabled agent "${id}" not found`);
    }
    const [back] = mockDisabled.splice(i, 1);
    mockDiscovered.push(back);
    return {};
  },
  /**
   * 改昵称 —— mock 里就地改 + **保住 personality**（跟真实现同一条规矩）。
   *
   * ⚠️ 这里也是「读-改-写」：只动 nickname，别的字段原样留着。
   * 快通道的空态/长名/特殊字符测试都靠它。
   */
  updateAgentNickname: async ({ id, nickname }) => {
    await maybeDelay();
    const target = mockDiscovered.find((a) => a.id === id);
    if (!target) {
      throw new Error(`agent "${id}" not found`);
    }
    const trimmed = nickname.trim();
    if (!trimmed) {
      throw new Error("nickname required");
    }
    // ⚠️ 只改 nickname 和派生的 name —— personality 等原样保留
    target.nickname = trimmed;
    target.name = trimmed;
    return { ...target };
  },

  updateAgentAvatar: async ({ id, avatar }) => {
    await maybeDelay();
    const target = mockDiscovered.find((a) => a.id === id);
    if (!target) {
      throw new Error(`agent "${id}" not found`);
    }
    // ⚠️ 只改 avatar —— 昵称/人格原样保留（跟真后端同一条判据：
    //    `legion.toml` 是整文件覆盖写的，改一处不能碰别的）
    if (avatar) {
      target.avatar = avatar;
    } else {
      delete target.avatar;
    }
    return { ...target };
  },

  /**
   * 改音色偏好（#1510）—— mock 里就地改，只动 voice。
   * 跟真后端同一条判据：只换一个字段，别的原样保留。
   */
  updateAgentVoice: async ({ id, voice }) => {
    await maybeDelay();
    const target = mockDiscovered.find((a) => a.id === id);
    if (!target) {
      throw new Error(`agent "${id}" not found`);
    }
    target.voice = voice;
    return { ...target };
  },

  /**
   * 改备注标签（2026-12-14）—— mock 里就地改，只动 note。
   * 跟真后端同一份判据：≤200 码点、trim、空/null 清除、只换一个字段。
   * ⚠️ 判据跟 core 的 `update_note` 一致 —— 快通道验的是行为，两边漂了等于白验。
   */
  updateAgentNote: async ({ id, note }) => {
    await maybeDelay();
    const target = mockDiscovered.find((a) => a.id === id);
    if (!target) {
      throw new Error(`agent "${id}" not found`);
    }
    const cleaned = note?.trim() || undefined;
    if (cleaned && [...cleaned].length > 200) {
      throw new Error(`备注最多 200 字，现在 ${[...cleaned].length} 字`);
    }
    // ⚠️ 只动 note —— 其它字段原样（undefined = 清除，不是空串占位）
    if (cleaned) target.note = cleaned;
    else delete target.note;
    return { ...target };
  },

  /**
   * 改评价标签（issue #772）—— mock 里就地改 + **保住四轴**。
   *
   * ⚠️ 跟 `updateAgentNickname` 同一条规矩：只动 tags，四轴原样留着
   * （真后端那边是 `write_meta_patched`：读 → 只换 tags → 原子写回）。
   *
   * ⚠️ 校验跟 core 的 `validate_tags` **同一份判据**（5 个 / 5 码点 / 非空）
   * —— 快通道验的是行为，两边判据漂了等于白验。
   */
  updateAgentTags: async ({ id, tags }) => {
    await maybeDelay();
    const target = mockDiscovered.find((a) => a.id === id);
    if (!target) {
      throw new Error(`agent "${id}" not found`);
    }
    if (tags.length > 5) {
      throw new Error(`评价标签最多 5 个，现在 ${tags.length} 个`);
    }
    for (const tag of tags) {
      if ([...tag].length > 5) {
        throw new Error(`自定义标签最多 5 个字，收到「${tag}」`);
      }
      if (!tag.trim()) {
        throw new Error("标签不能是空的");
      }
    }
    // ⚠️ 只动 tags —— 四轴原样（空数组 = 清空，不是删 personality）
    const next = { ...(target.personality ?? {}), tags: [...tags] };
    target.personality = next;
    return { ...target, personality: { ...next } };
  },

  // mock 里没有「创建 agent」这一步（没有真内核）⇒ 预创建是空操作。
  // ⚠️ 但仍要返回成功：前端的预创建是 fire-and-forget，
  //    判据是「快通道里不该因为 mock 缺少实现就报错刷屏」。
  agentPrewarm: async () => {
    /* no-op：快通道没有真内核可建 */
  },

  /* ══════════════════════════════════════════════════════════════
     ⭐⭐ 微信 iLink 绑定（2026-11-29）—— 快通道里的假实现
     ══════════════════════════════════════════════════════════════

     ⚠️ 这里**不能只返回空**：UI 要能看到「三种状态」，而真实磁盘在
     vite 里不存在。所以用一组可切换的假状态。

     判据：快通道的价值是「不掏手机就能看完整个交互」——
     包含「已由别人绑定」「多个 token（坏状态）」这两种真机上很难造的形态。
  */
  weixinBindState: async () => ({
    owner: null,
    conflicts: [],
    customBaseUrl: false,
  }),

  weixinLoginStart: async ({ agentId }: { agentId: string }) => {
    const loginId = `mock-${Date.now()}`;
    // ⚠️ content 必须是**真 URL 形状** —— 前端拿它当二维码内容编码，
    //    编一个假字符串也能出图，但那就验不到「内容是个 URL」这件事。
    const content = "https://liteapp.weixin.qq.com/q/DemoOnly?qrcode=demo&bot_type=3";
    setTimeout(() => {
      void mockBus.emit("weixin:login", { loginId, kind: "qr", qrcode: "demo", content });
    }, 50);
    void agentId;
    return { loginId };
  },

  weixinLoginCancel: async () => {
    /* 幂等空操作：mock 里没有真线程要取消 */
  },

  weixinUnbind: async () => {
    /* mock 里没真文件可删 */
  },

  /**
   * 等级 / 经验条的数据（issue #443 开、#528 改形状）。
   *
   * ⚠️ 快通道里**得给真数据**，不能返回空数组 —— 空的话等级永远不显示，
   *    那等于这个功能在 dev 里看不见（也就白测了）。
   *
   * ⇒ 给每个 mock agent 一个**不同**的档位（涵盖 Lv.0 / 中间档 / 不知道），
   *    这样能看到「有等级 / 没等级」两态，也能看到数字宽度变化。
   *
   * ## ⚠️⚠️ 这些是**写死的假响应**，不是第二份曲线
   *
   * #528 之后曲线只住在 Rust（`legion_core::domain::level`）。
   * 这里**故意不**把 `10n²` 再写一遍 —— 那就又变成两份实现了。
   * 这个 mock 扮演的是「后端」，返回的是一组**录好的响应**。
   *
   * 代价：改了 `LEVEL_COEFFICIENT` 这几个数会跟真后端对不上（仅 dev）。
   * 但那是**假的假**（假数据跟假曲线不一致），不影响用户看到的任何东西；
   * 而多一份曲线实现是**真的真**的漂移风险。两害相权。
   */
  agentGrowth: async () => {
    // ⭐ 宣传片夹具（`?promo=1`）：每条都有等级（演员表里按 `10n²` 算好的）。
    if (promoActive()) {
      return mockDiscovered.map((a) => ({ id: a.id, growth: PROMO_GROWTH[a.id] ?? null }));
    }
    /** 136 条 → Lv.3（地板 90 / 天花板 160 / 还差 24） */
    const adai = {
      count: 136,
      level: 3,
      currentFloor: 90,
      nextFloor: 160,
      progress: 46 / 70,
      remaining: 24,
    };
    /** 42 条 → Lv.2（地板 40 / 天花板 90 / 还差 48） */
    const er = {
      count: 42,
      level: 2,
      currentFloor: 40,
      nextFloor: 90,
      progress: 2 / 50,
      remaining: 48,
    };
    /** 8 条 → Lv.0（还没到 Lv.1） */
    const alex = {
      count: 8,
      level: 0,
      currentFloor: 0,
      nextFloor: 10,
      progress: 0.8,
      remaining: 2,
    };
    const canned: Record<string, typeof adai> = { adai, er, alex };
    return mockDiscovered.map((a) => ({
      id: a.id,
      // ⚠️ 没有 mock 数据的 agent 返回 null（= 不知道），
      //    顺便把「不带 Lv」那条分支也覆盖到。
      growth: canned[a.id] ?? null,
    }));
  },

  // ⭐ 感知层（issue #145 §9.2）：记录「用户在看谁」。
  //
  // ⚠️ **必须是真记录，不能是纯 no-op。**
  //
  // 因为这条链路的验收有个天然的坑：**「发出去了」不等于「收到了」**。
  // 前端 `invoke` 调了，不代表 Rust 那边存到了 —— 而 macOS 上慢通道
  // 只能人肉验。所以快通道至少要能证明**前半截**：
  // 「用户点左栏时，我们确实上报了正确的 id」。
  //
  // ⇒ 记到 `window.__ACTIVE_AGENT__`，CDP 里可以直接读来断言。
  setActiveAgent: async ({ agentId }) => {
    (globalThis as { __ACTIVE_AGENT__?: string | null }).__ACTIVE_AGENT__ = agentId;
  },

  // ⭐ #1668：工作台上下文快照。快通道记到 window 供 CDP 断言；
  // 真快照进 prompt 是慢通道（Rust + 感知层），agent 验不了，如实说明。
  setWorkbenchContext: async ({ agentId, text, seq }) => {
    (globalThis as { __WORKBENCH_CONTEXT__?: { agentId: string; text: string; seq: number } }).__WORKBENCH_CONTEXT__ =
      { agentId, text, seq };
  },

  // ⭐ #1668 后续：工作台报来的附件（图/音频/资源 blob）→ 快通道里不真写盘，
  // 只记录 + 回一个假路径。
  //
  // 真判据在 `legion_core::attachment_store::save_workbench_blob`（魔数 / mime 白名单
  // 定后缀、大小上限、真的写盘）—— 单测验。这里只要让快通道的界面能演起来。
  saveWorkbenchBlob: async ({ dataBase64, mimeType }) => {
    (globalThis as { __WORKBENCH_BLOB_LEN__?: number }).__WORKBENCH_BLOB_LEN__ = dataBase64.length;
    return `/mock/attachments/legion-wb-${dataBase64.length}${mimeType ? `-${mimeType.replace(/\W/g, "_")}` : ""}.bin`;
  },

  // ⭐ 用户在场感知（issue #155）。
  //
  // ## ⚠️⚠️ 这一段是**测试替身**，不是判据
  //
  // 真判据在 `legion_core::sensing::evaluate_presence`（20 条单测 + 6 组负向注入验过）。
  // 这里的「自动推断」只是为了让**快通道里界面能演起来** —— 它跟 Rust 漂了
  // 只会让快通道验收失真，**不影响真机**（真机走真 Rust）。
  //
  // ## ⭐ 验收靠两条路
  //
  // | 要验的东西 | 用哪条 |
  // |---|---|
  // | 界面按 4 种状态渲染对不对（badge 亮不亮、菜单勾谁） | `__mockSetPresence(...)` **显式驱动** |
  // | 「超时自动变 away」这个**产品行为** | 把阈值拖到 10 秒、别动鼠标等一会儿 |
  //
  // 显式驱动优先于自动推断 —— 显式设了就照它返回，直到 `__mockResetPresence()`。
  reportUserActivity: async () => {
    const g = globalThis as { __USER_LAST_ACTIVITY__?: number; __USER_ACTIVITY_CALLS__?: number };
    g.__USER_LAST_ACTIVITY__ = Date.now();
    g.__USER_ACTIVITY_CALLS__ = (g.__USER_ACTIVITY_CALLS__ ?? 0) + 1;
  },

  setUserVisible: async ({ visible }) => {
    (globalThis as { __USER_VISIBLE__?: boolean | null }).__USER_VISIBLE__ = visible;
  },

  setUserManualAway: async ({ away }) => {
    (globalThis as { __USER_MANUAL_AWAY__?: boolean }).__USER_MANUAL_AWAY__ = away;
  },

  setUserIdleThreshold: async ({ secs }) => {
    // 跟 Rust 的 `clamp_threshold_secs` 同边界 —— 但要记得这是**抄来的**，
    // 真值在 Rust（那边是唯一入口，连落盘都在同一次调用里）。
    const clamped = Math.min(1800, Math.max(10, Math.floor(secs)));
    (globalThis as { __USER_IDLE_THRESHOLD__?: number }).__USER_IDLE_THRESHOLD__ = clamped;
    return clamped;
  },

  /**
   * 快通道里的 MCP attach TTL —— 跟 `setUserIdleThreshold` 一样**只存内存**
   * （判据见 `readPreferences`：刷新即失效）。
   */
  setMcpAttachTtlSecs: async ({ secs }) => {
    (globalThis as { __MCP_ATTACH_TTL_SECS__?: number | null }).__MCP_ATTACH_TTL_SECS__ =
      secs;
    return secs;
  },

  /**
   * 快通道里的「消息附件缓存超时清理」（#1678 C2）—— 跟上面一样**只存内存**。
   * ⚠️ `null` = 没设过（泵按缺省 30 天）；`0` = 永不清理 —— 两个不是一个值。
   */
  setMailAttachKeepDays: async ({ days }) => {
    (globalThis as { __MAIL_ATTACH_KEEP_DAYS__?: number | null }).__MAIL_ATTACH_KEEP_DAYS__ =
      days;
    return days;
  },

  /**
   * ⭐ 授信名单（#1283）—— 快通道里的假后端（内存态，刷新即失效）。
   *
   * ⚠️ 这里抄的规则必须跟 Rust 对得上：`label` 去空白后不能空；只能改名单里已有的
   * 那一行（`addr` 是 key）；去掉标只把 state 改回 `unknown`（信来过的事实不消失）。
   * 不同之处：Rust 那边被拒的时候真不写库，这里同样先校验再改。
   */
  listMailContacts: async () => {
    const sc = contactsScenario();
    if (sc === "error") throw new Error("mock：授信名单读不出来（?contacts=error）");
    if (sc === "empty") return [];
    return mockMailContactsStore.get().map((r) => ({ ...r }));
  },

  setMailContactLabel: async ({ addr, label, note }) => {
    const row = mockMailContactsStore.get().find((r) => r.addr === addr);
    if (!row) throw new Error(`名单里没有这一行：${addr}`);
    const clean = label.trim();
    if (!clean) throw new Error("名字不能是空的 —— 这行字就是登记本身");
    row.state = "registered";
    row.label = clean;
    row.note = note == null ? null : note.trim() || null;
  },

  deleteMailContact: async ({ addr }) => {
    const rows = mockMailContactsStore.get();
    const row = rows.find((r) => r.addr === addr);
    if (!row) throw new Error(`名单里没有这一行：${addr}`);
    // ⚠️ 信来过的事实不丢：只把标记改回未登记；没见过信、只在名单里的行直接拿掉
    if (row.received === 0 && row.sent === 0) {
      mockMailContactsStore._v = rows.filter((r) => r.addr !== addr);
    } else {
      row.state = "unknown";
      row.label = null;
      row.note = null;
    }
  },

  /**
   * 快通道里的「电脑操控活跃检测阈值」（#1688）—— 跟上面一样**只存内存**。
   * ⚠️ 只认五档（跟 Rust `TTL_OPTIONS` 同一条规矩）：别的值直接拒。
   */
  setDesktopActivityTtlSecs: async ({ secs }) => {
    if (![5, 10, 20, 30, 60].includes(secs)) {
      throw new Error(`不是合法档位：${secs}（只有 5 / 10 / 20 / 30 / 60 秒）`);
    }
    (globalThis as { __DESKTOP_ACTIVITY_TTL__?: number }).__DESKTOP_ACTIVITY_TTL__ = secs;
    return secs;
  },

  /**
   * 快通道里的 agent 完成通知开关（2026-12-21）—— 写进 mockPrefStore，
   * 这样 `readPreferences` 能读回、设置页开关能真生效（判据见 `readPreferences`）。
   */
  setNotifyOnDone: async ({ enabled }) => {
    const cur = mockPrefStore.get() ?? {};
    // null = 没设过 ⇒ 去掉这个键（跟 Rust skip_serializing_if 对齐），读回走默认开。
    const next = { ...cur };
    if (enabled === null) delete next.notifyOnDone;
    else next.notifyOnDone = enabled;
    mockPrefStore.set(next);
    return enabled;
  },

  /**
   * ⭐ 快通道里的**工作签名**（2026-12-26）—— 写进 mockPrefStore，
   * 这样 `readPreferences` 能读回、菜单那一行能真跟着变。
   * ⚠️ 归一规则是**抄来的**（真值在 Rust `normalize_work_signature`）：去空白 + 空白压一个空格 + 截 30 字。
   */
  setWorkSignature: async ({ signature }) => {
    const cur = mockPrefStore.get() ?? {};
    const one = signature.trim().split(/\s+/).join(" ");
    const capped = Array.from(one).slice(0, 30).join("").trimEnd();
    const next = { ...cur };
    if (capped) next.workSignature = capped;
    else delete next.workSignature;
    mockPrefStore.set(next);
    return capped || null;
  },

  /**
   * 快通道里的**备选签名列表**（2026-12-26）—— 整份写进 mockPrefStore。
   * ⚠️ 归一规则同样是抄 Rust 的：逐条归一、去空、去重（保序）、限 16 条。
   */
  setWorkSignaturePresets: async ({ presets }) => {
    const cur = mockPrefStore.get() ?? {};
    const out: string[] = [];
    for (const raw of presets) {
      const one = raw.trim().split(/\s+/).join(" ");
      const item = Array.from(one).slice(0, 30).join("").trimEnd();
      if (!item || out.includes(item)) continue;
      out.push(item);
      if (out.length >= 16) break;
    }
    mockPrefStore.set({ ...cur, workSignaturePresets: out });
    return out;
  },

  /**
   * 快通道里的开机自启动（#1719）—— 真值在系统，所以 mock 里也只存一个全局布尔（默认 false = 关）。
   *
   * ⚠️ 跟 `preferences.json` 无关（不写 mockPrefStore）—— 真 Rust 也不读 preferences。
   * 要摆「开」态就在控制台设 `globalThis.__AUTOSTART__ = true`。
   */
  autostartStatus: async () => {
    return (globalThis as { __AUTOSTART__?: boolean }).__AUTOSTART__ === true;
  },

  setAutostart: async ({ enabled }) => {
    (globalThis as { __AUTOSTART__?: boolean }).__AUTOSTART__ = enabled;
    return enabled;
  },

  /**
   * 电脑操控活跃检测的读数（#1688）。
   *
   * 快通道里没人调 desktop ⇒ 两个 remaining 都是 0（条不显示）。
   * 要摆蓝/绿态就在控制台设 `globalThis.__DESKTOP_ACTIVITY__`：
   * `{ agentId: "yan", ttlSecs: 30, agentRemainingMs: 20000, userRemainingMs: 0 }`。
   */
  desktopActivityStatus: async () => {
    type G = {
      __DESKTOP_ACTIVITY__?: {
        agentId: string | null;
        ttlSecs: number;
        agentRemainingMs: number;
        userRemainingMs: number;
      };
    };
    const g = globalThis as G;
    return (
      g.__DESKTOP_ACTIVITY__ ?? {
        agentId: null,
        ttlSecs: 30,
        agentRemainingMs: 0,
        userRemainingMs: 0,
      }
    );
  },

  /** 点「继续」⇒ 清掉快通道里那份 userRemaining（没有就什么都不做）。 */
  desktopActivityResume: async () => {
    type G = {
      __DESKTOP_ACTIVITY__?: {
        agentId: string | null;
        ttlSecs: number;
        agentRemainingMs: number;
        userRemainingMs: number;
      };
    };
    const g = globalThis as G;
    if (g.__DESKTOP_ACTIVITY__) g.__DESKTOP_ACTIVITY__.userRemainingMs = 0;
  },

  /** 点「×」⇒ 快通道里那份整个清掉（条直接消失）。 */
  desktopActivityCancel: async () => {
    delete (globalThis as { __DESKTOP_ACTIVITY__?: unknown }).__DESKTOP_ACTIVITY__;
  },

  /**
   * ⭐ webhook 端点读数（#1534）—— 快通道里只存内存。
   *
   * 默认是「没启用、绑 127.0.0.1、没在听」。可以在控制台设
   * `globalThis.__WEBHOOK_STATUS__` 摆一个在听的状态。
   */
  webhookStatus: async () => {
    const g = globalThis as { __WEBHOOK_STATUS__?: unknown };
    if (g.__WEBHOOK_STATUS__) return g.__WEBHOOK_STATUS__ as never;
    return {
      enabled: false,
      bind: "127.0.0.1",
      port: 18990,
      token: "0".repeat(32),
      muted: [],
      running: false,
      address: null,
      url: null,
      lastError: null,
      loopbackOnly: true,
      unparsedMuted: [],
    } as never;
  },

  webhookSave: async ({ config }) => {
    const view = config as {
      enabled: boolean;
      bind: string;
      port: number;
      token: string;
      muted: string[];
    };
    const g = globalThis as { __WEBHOOK_STATUS__?: unknown };
    const status = {
      ...view,
      running: view.enabled,
      address: view.enabled ? `${view.bind}:${view.port}` : null,
      url: view.enabled ? `http://${view.bind}:${view.port}/api/webhook` : null,
      lastError: null,
      loopbackOnly: view.bind === "127.0.0.1" || view.bind === "::1",
      unparsedMuted: [],
    };
    g.__WEBHOOK_STATUS__ = status;
    return status as never;
  },

  webhookRotateToken: async () => {
    const g = globalThis as { __WEBHOOK_STATUS__?: Record<string, unknown> };
    const cur = (g.__WEBHOOK_STATUS__ ?? { enabled: false, bind: "127.0.0.1", port: 18990, muted: [] }) as Record<
      string,
      unknown
    >;
    cur.token = Array.from({ length: 32 }, () => "0123456789abcdef"[Math.floor(Math.random() * 16)]).join("");
    g.__WEBHOOK_STATUS__ = cur;
    return cur as never;
  },

  userPresenceState: async () => {
    type G = {
      __USER_MOCK_PRESENCE__?: {
        presence: "present" | "away" | "unknown";
        manual: boolean;
        idleSecs: number | null;
      };
      __USER_LAST_ACTIVITY__?: number;
      __USER_VISIBLE__?: boolean | null;
      __USER_MANUAL_AWAY__?: boolean;
      __USER_IDLE_THRESHOLD__?: number;
    };
    const g = globalThis as G;
    const thresholdSecs = g.__USER_IDLE_THRESHOLD__ ?? 600;

    // ① 显式驱动优先（验收用）
    const forced = g.__USER_MOCK_PRESENCE__;
    if (forced) {
      return { ...forced, thresholdSecs };
    }

    // ② 自动推断（演示用）
    const manual = g.__USER_MANUAL_AWAY__ ?? false;
    if (manual) {
      return { presence: "away" as const, manual: true, idleSecs: null, thresholdSecs };
    }
    const last = g.__USER_LAST_ACTIVITY__;
    const idleSecs = last === undefined ? null : Math.floor((Date.now() - last) / 1000);
    if (g.__USER_VISIBLE__ === false) {
      return { presence: "away" as const, manual: false, idleSecs, thresholdSecs };
    }
    if (idleSecs === null) {
      return { presence: "unknown" as const, manual: false, idleSecs: null, thresholdSecs };
    }
    if (idleSecs >= thresholdSecs) {
      return { presence: "away" as const, manual: false, idleSecs, thresholdSecs };
    }
    return { presence: "present" as const, manual: false, idleSecs, thresholdSecs };
  },

  agentSubmitMessage: async ({ agentId, text, origin }) => {
    await maybeDelay();
    // ⭐ 记一笔供快通道断言「题词发给了谁、发了什么」（#1604；照 `__MOCK_BELLS__` 先例）。
    //    只记录，**不改变投递语义**（下面依旧不推事件）。
    const g = globalThis as {
      __MOCK_SUBMITTED__?: { agentId: string; text: string }[];
    };
    (g.__MOCK_SUBMITTED__ ??= []).push({ agentId, text });
    // ⚠️ 真后端这里**立刻返回**（投进 runtime 队列），事件随后自己流出来。
    //    mock 侧没有 runtime ⇒ 只回 accepted，事件由「场景播放器」显式推
    //    （见 $lib/chat/fixtures 的播放器）。
    //
    // ⚠️ 这跟真实现的**语义**一致（都是「投完就走」），只是这里投进了虚空。
    //    如果 mock 回了 `{ accepted: true }` 但没人推事件，界面上就是
    //    「气泡出现、没有回复」—— 那恰好是真后端卡住时的样子，不是假象。
    void agentId; // mock 不区分 agent（fixtures 是同一套）
    void text;
    // ⭐ 方向（#292 / #276）：真后端会把 `system` 翻成上游 `Input::System`
    //    ⇒ `Origin::Injected` ⇒ **前端不画用户气泡**。
    //
    // ⚠️ mock 这里**刻意不「顺便」生成一个系统气泡** —— 那是在假造一个
    //    真后端不保证的行为（气泡由事件流里 `origin` 决定）。
    //    快通道要验的是「前端有没有按 origin 分叉渲染」，见 chat store 的
    //    `submitContinue` 与 TurnStatus 的用例。
    void origin;
    return { accepted: true };
  },

  /**
   * mock 的忙闲 —— **永远 false**。
   *
   * ⚠️ 为什么不做成「正在播事件时为 true」：mock 的播放器是同步推完的，
   * 没有真实的「忙」这个状态。假造一个只会让快通道的行为跟真环境不同
   * （真环境里 `is_busy` 读的是 runtime）。
   */
  agentIsBusy: async () => {
    await maybeDelay();
    return { busy: false };
  },
  // ⭐ 快通道里按 STOP 怎么表现：
  //
  // **什么都不做，只让「等 done」这件事成立。** 因为真实现也是「立刻返回」——
  // mock 要是自己把 UI 置成「已停止」，就等于教前端「按返回改状态」，
  // 那正是真环境里会打架的写法。
  //
  // 要看「被打断」的界面长什么样 → 状态墙的 `aborted` 场景（喂帧，不靠这条命令）。
  agentAbort: async () => {
    await maybeDelay();
  },
  // ⚠️ 参数名是 agentId（不是 sessionId）—— 一个 agent 就是一段对话
  //
  // ⚠️ **mock 有假历史、真实现没有** —— 这是**有意的不一致**：
  //    - mock 的假历史是给「快通道调 UI」用的（没有它就没法看渲染）
  //    - 真实现的 `agent_get_messages` 现在返回空（历史存储还没做）
  //
  //    ⇒ 快通道看起来「有历史」而慢通道「没历史」**不是 bug**，
  //      但**别拿快通道的观感去判断真环境** —— 这正是「mock 会掩盖真实现」那条。
  agentGetMessages: async ({ agentId, beforeSeq, limit, q, from, to }) => {
    await maybeDelay();
    const kw = q?.trim().toLowerCase();
    const all = (mockTurns[agentId] ?? [])
      // 新的在前（跟真实现 `list_turns` 一致）
      .slice()
      .sort((a, b) => b.cursor - a.cursor)
      .filter((t) => beforeSeq === undefined || t.cursor < beforeSeq)
      // ⚠️ 关键字搜「这一轮里**任意一条**消息」——跟真实现的 EXISTS 子查询一致
      .filter(
        (t) =>
          !kw || t.messages.some((m) => (m.content ?? "").toLowerCase().includes(kw)),
      )
      // ⚠️ 闭区间（跟真实现一致）
      .filter((t) => !from || t.startedAt >= from)
      .filter((t) => !to || t.startedAt <= to);
    const n = limit ?? 50;
    return all.slice(0, n).map(toBrief);
  },
  /**
   * 某月哪些天有记录 —— mock 版。
   *
   * ⚠️ 跟真实现一样按 **UTC 日期**分组（`startedAt` 的前 10 个字符）。
   */
  agentGetActiveDays: async ({ agentId, year, month, tzOffsetMinutes }) => {
    await maybeDelay();
    const prefix = `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-`;
    // ⚠️ mock 也按**时区**算，别偷懒用 slice(0,10) ——
    //    否则 mock 显示的天跟真实现不一致，快通道验不出时区 bug。
    const days = new Set(
      (mockTurns[agentId] ?? [])
        .map((t) => shiftUtcDay(t.startedAt, tzOffsetMinutes))
        .filter((d) => d.startsWith(prefix)),
    );
    return [...days].sort();
  },
  agentGetToolCalls: async (args) => {
    await maybeDelay();
    return mockListToolCalls(args);
  },
  agentGetToolCall: async ({ agentId, seq }) => {
    await maybeDelay();
    return mockToolCallDetail(agentId, seq);
  },
  agentGetRecentTurns: async ({ agentId, limit, beforeSeq, q, from, to }) => {
    await maybeDelay();
    const kw = q?.trim().toLowerCase();
    const all = (mockTurns[agentId] ?? [])
      .slice()
      .sort((a, b) => b.cursor - a.cursor)
      .filter((t) => beforeSeq === undefined || t.cursor < beforeSeq)
      .filter(
        (t) =>
          !kw || t.messages.some((m) => (m.content ?? "").toLowerCase().includes(kw)),
      )
      .filter((t) => !from || t.startedAt >= from)
      .filter((t) => !to || t.startedAt <= to);
    const n = Math.min(limit ?? 30, 200); // [PROBE] 下面临时改 limit
    return all.slice(0, n);
  },
  agentGetTurn: async ({ agentId, turnId }) => {
    await maybeDelay();
    // ⚠️ 前缀校验跟真实现一致 —— 快通道也要能暴露「读串了 agent」这种错
    if (!turnId.startsWith(`${agentId}#`)) return null;
    return mockTurns[agentId]?.find((t) => t.id === turnId) ?? null;
  },
  agentCountTurns: async ({ agentId }) => {
    await maybeDelay();
    return mockTurns[agentId]?.length ?? 0;
  },
  /**
   * ⭐ **平台工具** —— mock 版。
   *
   * ⚠️ **必须与 `legion-core` 的 `PlatformToolset::legion_default()` 保持一致**
   * （跟 `mockAgents` ↔ `workbench/fixtures` 那条一样的纪律）。
   * 两处对不上 ⇒ 快通道看到的东西跟真环境不同 ⇒ 快通道就白跑了。
   *
   * （跨语言没法共享一个字面量，只能靠这条注释 + 改的时候两边一起改。）
   */
  listPlatformTools: async () => {
    await maybeDelay();
    return { tools: MOCK_PLATFORM_TOOLS };
  },

  // ============ ⭐ 文档（`legion_show` 的载体）============
  //
  // ⚠️ **这一组 mock 也给的是夹具，而且比 MCP 那组更硬**：
  //
  // 浏览器里**没有真 PDF 文件、没有 Rust 的文件 IO** ⇒ 不可能真读真写。
  // 所以这里返回一份**固定的小 PDF**（用 base64 内嵌）+ 固定标注。
  //
  // ⇒ 它验的是「**viewer 的 UI 能不能跑**」（pdf.js 渲染 / 文字层 / 标注层 / 侧栏），
  //   **验不了**「Rust 读写 PDF 对不对」—— 那必须走**慢通道**（真 Tauri）。
  //
  // 判据（AGENTS.md §2.1）：一条命令能到达 + 每次结果一样。

  /**
   * ⭐ mock 跟 Rust 的 `document::show` **行为一致：一律 `external`**。
   *
   * | 路径 | 返回 |
   * |---|---|
   * | `.pdf` / `.md` | `mode: "external"`，url 指向**我们的 viewer**（`/doc?…`） |
   * | 其他 | `mode: "external"`，url 是 `file://`（浏览器自己渲染） |
   *
   * ⚠️ 一致性纪律：这条分支逻辑跟 `document::renderer_for` 必须一样，
   *    否则快通道看到的东西跟真环境不同 ⇒ 快通道白跑。
   *    （2026-10-18 已对齐：`show_inline` 保留在 core 里，但 `show()` 不再走它。）
   *
   * ⚠️ **mock 里开不出真窗口**（浏览器环境没有子进程）—— 只回形状正确的假结果，
   *    让"已在 XX 里打开"这条 UI 逻辑能走通。真窗口只能在慢通道验。
   */
  showDoc: async ({ path }) => {
    await maybeDelay();
    const lower = path.toLowerCase();
    const ours = lower.endsWith(".pdf") || lower.endsWith(".md") || lower.endsWith(".markdown");
    const name = path.split("/").pop() || "document";
    const kind = mockViewerIdOf(path);

    /**
     * ⭐ **跟 `document::show_in()` 一致**（#914 ① 之后）：
     *
     * | 档 | mode | 有没有副本 |
     * |---|---|---|
     * | `pdf` | `inline` | ✅ 有（真环境是 `copy_for_edit` 开的） |
     * | 其余全部 | `embedded`（右栏） | ❌ 无 |
     *
     * ⚠️ **这段以前返回 `external`**（「已在 Edge 里打开」）—— 那是 #914 之前的事实。
     * 漂了之后的后果是**快通道和真环境行为相反**：dev 里 agent 展一份文档，
     * 右栏什么都不发生，只在工具卡上说「已在 Edge 里打开」。
     * 而 `store.show()` 是靠 `mode !== "external"` 才把内容交给右栏的 ——
     * 于是「右栏那条路」在快通道里**根本走不到**，等于没验过。
     */
    const isPdf = kind === "pdf";
    const result: import("./contract").ShowResult = isPdf
      ? {
          mode: "inline",
          kind,
          original: path,
          // 真环境里这是 `show_inline` 开出来的副本；这里给个形状相同的假路径
          editing: `/tmp/legion-docs/mock/${name}`,
          pages: 3,
          annotations: MOCK_DOC_ANNOTATIONS.map((a) => ({ ...a })),
        }
      : {
          mode: "embedded",
          kind,
          original: path,
          annotations: [],
        };

    MOCK_CURRENT = result;
    return result;
  },

  /**
   * ⭐ **在浏览器里打开**（右栏那个按钮，#914 ②）。
   *
   * 形状必须跟 `document::show_external` 一致（快通道的纪律）：
   *
   * | 档 | url |
   * |---|---|
   * | `pdf` / `markdown`（我们的 viewer） | `/doc?file=…` |
   * | 其余（浏览器自己渲染） | `file://…` |
   *
   * ⚠️ 判据在 mock 里必须**跟 `renderer_for` 一样** —— 否则快通道里这个按钮
   * 看起来对（形状对），真机上 URL 是错的。
   */
  openInBrowser: async ({ path }) => {
    await maybeDelay();
    const kind = mockViewerIdOf(path);
    const ours = kind === "pdf" || kind === "markdown";
    return {
      mode: "external" as const,
      kind,
      original: path,
      annotations: [],
      external: {
        browser: { name: "Edge", path: "/Applications/Microsoft Edge.app/…" },
        cdpPort: 9334,
        profile: "/tmp/legion-browser-mock",
        tempProfile: true,
        pid: 0,
        url: ours ? `http://127.0.0.1:64717/doc?file=${docUrlEncode(path)}` : `file://${path}`,
      },
    };
  },

  /**
   * ⭐ Phase2 投屏起一路 —— 快通道**没有真浏览器 / local_server**，
   * 返回空串让 CastApp 显示「还没打开浏览器」空态。
   * ⚠️ 不编一个能点开的假 URL —— 那会让快通道看起来能用、真机上一片空白。
   *    真实帧只有 Tauri 壳里的 cast_start 给得出。
   */
  castStart: async () => {
    await maybeDelay();
    return "";
  },
  /** Phase2 投屏停一路 —— 快通道没有真帧源，空操作即可（真实现在 Rust）。 */
  castClose: async () => {
    await maybeDelay();
  },
  /** 用户真正关 tab ✕ 退浏览器实例 —— 快通道没有真浏览器，空操作即可（真实现在 Rust）。 */
  castCloseTab: async () => {
    await maybeDelay();
  },
  /**
   * Phase3 导航控制面 —— 快通道**必须报错**，不返回假成功。
   *
   * ⚠️ 为什么不返回一个假 URL：导航是「动作」，跟 `castStart` 返回空串（
   * 那是「没有画面可看」的诚实空态）不同。快通道里点了后退却什么都没发生、
   * 也不报错，会让人以为功能坏了 —— 那么坏掉的到底是快通道还是真实现，
   * 到真机上才知道。明确报一句比静默强。
   */
  castNav: async () => {
    await maybeDelay();
    throw new Error("快通道没有真浏览器，导航不可用 —— 请在桌面端试");
  },
  /**
   * Phase3 C 阶段输入回传 —— 快通道**必须报错**，跟 `castNav` 同理：输入是「动作」，
   * 静默失败会让人以为点了没反应。快通道里 `castStart` 返回空串、根本没画面，
   * 输入也无处可去。明确报错比假成功强。
   */
  castInput: async () => {
    await maybeDelay();
    throw new Error("快通道没有真浏览器，输入不可用 —— 请在桌面端试");
  },
  /**
   * Phase3 视口跟随 —— 快通道里**永远不会被调用**：`castStart` 返回空串 ⇒
   * CastApp 停在空态、渲染不到投屏容器 ⇒ 没尺寸可量。
   *
   * ⚠️ 不报错（跟 `castNav` 不同）：那是用户**点了按钮**，静默失败会让人以为功能坏了；
   * 这里根本没人点，报错只会给控制台添噪声。也不编一个「已对齐」的假结果 ——
   * 全 0 + note 中性值，真跑起来也看得出来它没真对齐。
   */
  castFit: async () => {
    await maybeDelay();
    return {
      viewport: [0, 0] as [number, number],
      actual: [0, 0] as [number, number],
      note: "exact",
      clamped: false,
      chrome: [0, 0] as [number, number],
      // 快通道永远不会真改窗口 ⇒ 也没重建投屏。
      changed: false,
      castUrl: null,
    };
  },

  /**
   * ⭐ 账户夹具 —— **三态可切**（看界面用，不改真数据）。
   *
   * | 怎么切 | 得到 |
   * |---|---|
   * | `?account=in`（默认） | 已登录、额度充足 |
   * | `?account=low` | 已登录、额度告急（比例 94%） |
   * | `?account=out` | 未登录 |
   *
   * ⚠️ 一致性纪律：`quotaLevel` 的判定不许在这里另写一套 ——
   * 夹具只给**事实**（用量/上限），三态由 `account/model.ts` 推。
   * 这样切到 `low` 时能顺带验到那个纯函数真跑通了。
   */
  getAccount: async () => {
    await maybeDelay();
    return { account: MOCK_ACCOUNT };
  },

  /**
   * ⭐ 侧栏底部用量摘要（2026-12-23）—— 快通道夹具 + 四态 URL 开关：
   * `?usage=zero`（零用量）/ `?usage=partial`（有模型无价 ⇒ ≥）/
   * `?usage=unknown`（全无价 ⇒ —）/ `?usage=error`（读不到 ⇒ —）。
   */
  getUsageStats: async () => {
    await maybeDelay();
    const mode =
      typeof globalThis.location !== "undefined"
        ? new URLSearchParams(globalThis.location.search).get("usage")
        : null;
    if (mode === "error") throw new Error("mock: usage stats unavailable");
    if (mode === "zero") {
      return {
        todayInputTokens: 0,
        todayOutputTokens: 0,
        todayTokens: 0,
        todayCachedTokens: 0,
        todayCalls: 0,
        todayUsd: 0,
        unpricedModels: [] as string[],
        priceSource: null as string | null,
        priceUpdatedAt: null as string | null,
      };
    }
    if (mode === "unknown") {
      return {
        todayInputTokens: 46212327,
        todayOutputTokens: 287462,
        todayTokens: 46499789,
        todayCachedTokens: 44505536,
        todayCalls: 395,
        todayUsd: null as number | null,
        unpricedModels: ["mystery-model"],
        priceSource: null as string | null,
        priceUpdatedAt: null as string | null,
      };
    }
    if (mode === "partial") {
      return {
        todayInputTokens: 46212327,
        todayOutputTokens: 287462,
        todayTokens: 46499789,
        todayCachedTokens: 44505536,
        todayCalls: 395,
        todayUsd: 1.124,
        unpricedModels: ["mystery-model"],
        priceSource: "supplement",
        priceUpdatedAt: "2026-12-22",
      };
    }
    return {
      todayInputTokens: 46212327,
      todayOutputTokens: 287462,
      todayTokens: 46499789,
      todayCachedTokens: 44505536,
      todayCalls: 395,
      todayUsd: 1.124,
      unpricedModels: [] as string[],
      priceSource: "supplement",
      priceUpdatedAt: "2026-12-22",
    };
  },

  /**
   * LLM 401 诊断（#621）—— 快通道返回一种可预测的结论。
   *
   * 为什么给 `quota_exhausted` 而不是 `null`：`null` 的语义是
   * 「这个数据源不提供诊断」，而快通道**应该能演**这条链
   * （否则界面上的诊断 UI 在 dev 里永远看不见，等于没验过）。
   */
  diagnoseLlmAuth: async () => {
    await maybeDelay();
    return { kind: "quota_exhausted" as const, balance: 0 };
  },

  // ── 充值（#655）────────────────────────────────────
  //
  // ⚠️ 快通道的职责是**让 dialog 能渲染**，不是模拟真后端。
  //    所以这里不造假的网络延迟、不造假的失败 —— 理由同上面登录那段注释。
  //
  // 想验失败态（`plansError` / `createError` / `pollError`）走 URL 参数：
  //
  //     ?pay=plans-fail     档位拉不到
  //     ?pay=create-fail    下单失败
  //     ?pay=slow           轮询一直是 pending（停在「等待支付」那屏）
  //     ?pay=expired        轮询返回 expired
  //     ?pay=poll-fail      查单一直失败（验 pollError，store 累计到阈值才切）
  //     ?pay=unknown        轮询返回没见过的状态（验 Unknown 兜底）
  //
  // 判据：**每个失败态都必须有办法在快通道里造出来**。造不出来的失败态
  // 等于从没被看过 —— 那它就是「上线后第一次出现」。
  paymentPlans: async () => {
    await maybeDelay();
    if (mockPayMode() === "plans-fail") {
      throw JSON.stringify({
        kind: "net",
        why: "快通道模拟：连不上服务器",
      });
    }
    return MOCK_PAYMENT_PLANS;
  },

  createPaymentOrder: async (args: { planCode: string }) => {
    await maybeDelay();
    if (mockPayMode() === "create-fail") {
      throw JSON.stringify({
        kind: "rejected",
        status: 503,
        message: "快通道模拟：积分账户暂时不可用",
      });
    }
    const plan = MOCK_PAYMENT_PLANS.find((p) => p.code === args.planCode);
    if (!plan) {
      throw JSON.stringify({
        kind: "rejected",
        status: 422,
        message: `快通道模拟：档位 ${args.planCode} 不存在`,
      });
    }
    mockPayOrder = {
      orderNo: MOCK_PAY_ORDER_NO,
      status: { kind: "pending" },
      credits: plan.credits,
      amountCents: plan.amountCents,
      amountYuan: plan.amountYuan,
      // ⚠️ 快通道给的是**假 URL**，点「重新打开」会打不开 —— 那是预期的：
      //    快通道验的是**界面流程**，不是真的能付钱。
      payUrl: `https://example.com/fake-checkout?order=${MOCK_PAY_ORDER_NO}`,
      expiresAt: new Date(Date.now() + 30 * 60_000).toISOString(),
      paidAt: null,
      tradeNo: null,
    };
    return mockPayOrder;
  },

  paymentOrder: async (args: { orderNo: string }) => {
    await maybeDelay();
    if (!mockPayOrder || mockPayOrder.orderNo !== args.orderNo) {
      throw JSON.stringify({
        kind: "rejected",
        status: 404,
        message: `快通道模拟：订单 ${args.orderNo} 不存在`,
      });
    }
    const mode = mockPayMode();
    // ⚠️ 只有 `paid` 这一种是「会自己变过去」的 —— 模拟真实付款要时间。
    //    其它模式返回固定状态，用来验各个结果屏。
    if (mode === "slow") {
      return mockPayOrder; // 一直 pending → 停在「等待支付」
    }
    if (mode === "expired") {
      // ⚠️ `payUrl: null` **必须显式写** —— 真后端非 pending 时不给收银页链接
      //    （`_pending_pay_url()` 里 `if order.status != PENDING: return None`）。
      //    靠 `...mockPayOrder` 带过来的话，快通道里永远造不出「过期且无链接」，
      //    而真机上 `reopenPayUrl()` 会走 `noPayUrl` 那条提示 —— 那条路就永远没被看过。
      return { ...mockPayOrder, status: { kind: "expired" as const }, payUrl: null };
    }
    if (mode === "poll-fail") {
      // ⭐ 验 `pollError` —— 连续失败 3 次才切过去（store 里那个阈值）。
      //    单次抖动不该报错，所以这里每次都抛，让计数正常累加。
      throw JSON.stringify({
        kind: "net",
        why: "快通道模拟：查单连不上服务器",
      });
    }
    if (mode === "unknown") {
      // ⭐ 验 `Unknown` 兜底 —— 这个**必须**能造出来，否则那条分支从没被看过
      //
      // ⚠️ 这一个分支**刻意不动 `payUrl`**：`unknown` 的语义是「服务端给了个
      //    我们认不出的状态」，它到底算不算 pending 我们**不知道**，所以不去猜
      //    真后端会给什么。别照着上面两处顺手改成 null —— 那是把猜测写成事实。
      return { ...mockPayOrder, status: { kind: "unknown" as const, raw: "held_by_risk" } };
    }
    // 默认：第一次查单还是 pending，第二次起变 paid（模拟付款完成）
    mockPayPolls += 1;
    if (mockPayPolls >= 2) {
      return {
        ...mockPayOrder,
        status: { kind: "paid" as const },
        // ⚠️ 同 expired：真后端 `paid` 时 `pay_url` 是 `null`（2026-11-22 三态实测，
        //    见 `payment.ts` 里 `payUrl` 字段的注释）。不写这一行的话，
        //    快通道的 paid 态会带着一个「已经付过的收银页」—— 那是假事实。
        payUrl: null,
        paidAt: new Date().toISOString(),
        tradeNo: "FAKE20261118000000000000",
      };
    }
    return mockPayOrder;
  },

  // ── 登录（#486 / #552）──
  //
  // ⚠️ 快通道的**唯一职责是让界面能跑起来**，不是模拟真后端。
  //    所以这里一律成功、不发延时、不模拟失败 ——
  //    理由同 `auth/state.svelte.ts` 头部那段：
  //    「造一个假的 800ms loading 和假的『验证码错误』，会让 UI 为
  //      **不存在的错误形态**做设计，而将来接真线时第一次真实报错仍然没被验过」。
  //
  // ⚠️ 但**成功之后的状态**必须对：`authState` 要跟 `authLogin` 联动，
  //    否则「登录完刷新一下又变未登录」这种 bug 在快通道里复现不出来。

  authState: async () => {
    await maybeDelay();
    return { signedIn: MOCK_SIGNED_IN, identifier: MOCK_SIGNED_IN ? MOCK_IDENTIFIER : null };
  },

  authRequestCode: async () => {
    await maybeDelay();
    return { ok: true };
  },

  authLogin: async (args) => {
    await maybeDelay();
    MOCK_SIGNED_IN = true;
    MOCK_IDENTIFIER = args.identifier;
    // ⭐ **模拟 Rust 的行为**：登录后模型清单变了，要通知前端（`auth_cmds` 那边
    //    `refresh_models_after_auth` 真的会 emit `domain:changed` = `models`）。
    //
    // ⚠️ 不发这一条的话，快通道里「登录 → 清单自动出现」这条链路**永远验不到** ——
    //    那正是这个活要修的东西，不能只在真机上才能看见效果。
    mockBus.emit("domain:changed", { domain: "models", by: "system" });
    return { ok: true };
  },

  authLogout: async () => {
    await maybeDelay();
    MOCK_SIGNED_IN = false;
    MOCK_IDENTIFIER = null;
    // 登出同理：那份清单属于上一个账号，界面要清空
    mockBus.emit("domain:changed", { domain: "models", by: "system" });
    return { ok: true };
  },

  readCurrentDoc: async () => {
    await maybeDelay();
    if (!MOCK_CURRENT) return null;
    const cur = MOCK_CURRENT;
    return { ...cur, annotations: cur.annotations.map((a) => ({ ...a })) };
  },

  /**
   * 文件选择框 —— 浏览器里**打不开真的**（没有原生 dialog）。
   *
   * ⚠️ 这里返回的是**明确标注的 mock 路径**，不是伪造的"真实选择"。
   *   判据：宁可让人一眼看出是假路径，也不要让人误以为快通道验过原生 dialog。
   *   真实选择只能在慢通道验（Rust 侧 `tauri_plugin_dialog`）。
   *
   * 返回两个不同类型的文件，正好在快通道里验「按扩展名分派」那条：
   *   `.pdf` → 卡片 · `.png` → 图片节点。
   */
  pickFiles: async ({ multiple, filters } = {}) => {
    await maybeDelay();
    /*
     * ⚠️ 2026-11-23：mock 也得**认 filters / multiple** —— 真对话框只会给你
     * 符合过滤的文件，给了别的就是把「假数据的错法」跟真数据错得不一样。
     *
     * 右栏文档 app 点「打开…」时问的是 `extensions: ["html","htm"]`，
     * 返回一份 PDF 会让它走「只支持 HTML」那条错误分支 —— 快通道里就
     * 永远看不到预览本身。
     */
    const wantsHtml = filters?.some((f) =>
      f.extensions?.some((e) => /^html?$/i.test(e)),
    );
    if (wantsHtml) return ["/Users/x/Desktop/示例报告.html"];
    const all = ["/Users/x/Desktop/合页总图.pdf", "/Users/x/Desktop/现场照片.png"];
    return multiple === false ? all.slice(0, 1) : all;
  },

  /**
   * 目录选择框（#1749 白板章程表单）—— 取消 ⇒ `[]`。
   * ⚠️ 跟 `pickFiles` 同样的口径：返回明确标注的 mock 路径（不伪造成真选择）。
   * 回两个不同目录：快通道里正好验「多选追加 + 已在列表里的不重复加」。
   */
  pickFolder: async ({ multiple } = {}) => {
    await maybeDelay();
    const all = ["/Users/x/Desktop/示例工程", "/Users/x/Desktop/另一个工程"];
    return multiple === false ? all.slice(0, 1) : all;
  },

  /**
   * ⭐ 「另存为」对话框（#334）—— 三种结局由 `mockConfig.saveText` 切。
   *
   * | 开关 | 返回 | 前端应该看到 |
   * |---|---|---|
   * | `"ok"`（默认） | 假路径 | 「已保存」 |
   * | `"cancel"` | `null` | **什么都不发生**（不是报错） |
   * | `"fail"` | reject | 「保存失败」 |
   *
   * ⚠️ 拒绝时的错误文案抄的是 Rust 侧真格式（`写入失败（<路径>）：<原因>`）——
   * 抄错的话快通道永远看不到用户真会看到的那句话。
   */
  saveTextFile: async ({ suggestedName }) => {
    await maybeDelay();
    if (mockConfig.saveText === "cancel") return null;
    if (mockConfig.saveText === "fail") {
      throw new Error(`写入失败（/readonly/${suggestedName}）：Permission denied`);
    }
    return `/Users/x/Desktop/${suggestedName}`;
  },

  /**
   * ⭐ 剪贴板三级读取 —— 快通道里模拟系统剪贴板。
   *
   * ⚠️ **没种数据时一律是「没东西」**（files 空 / image 与 text 抛错），
   *    判断同 `mockClipboard` 的注释：不拿假数据兜底。
   *
   * ⚠️ 快通道验不了「真的从系统剪贴板读到图」—— 那只能慢通道。
   *    这里验的是**分流逻辑**：文件 → 图片 → 文本，逐级降级。
   */
  readClipboardFiles: async () => {
    await maybeDelay();
    return [...mockClipboard.files];
  },

  readClipboardImage: async () => {
    await maybeDelay();
    if (!mockClipboard.image) throw "剪贴板里没有图片";
    return mockClipboard.image;
  },

  readClipboardText: async () => {
    await maybeDelay();
    if (!mockClipboard.text) throw "剪贴板里没有文本";
    return mockClipboard.text;
  },

  /**
   * ⭐ **视频元信息**（#719 第二刀）—— 假数据，见 `mockVideoMeta` 的注释。
   *
   * ⚠️ 返回形状必须跟 Rust 一致（**空串**而不是缺字段）：前端只判
   *    `coverUrl === ""`，两边的失败形态得长得一模一样，否则
   *    「快通道验过的」和「真机上跑的」就不是同一段代码。
   */
  videoMeta: async ({ provider, id }) => {
    await maybeDelay();
    mockVideoMeta.__calls.push(`${provider}:${id}`);
    if (mockVideoMeta.empty) {
      return { title: "", author: "", coverUrl: "" };
    }
    return {
      title: mockVideoMeta.title,
      author: mockVideoMeta.author,
      coverUrl: mockVideoMeta.coverUrl,
      ...(mockVideoMeta.durationSecs !== undefined
        ? { durationSecs: mockVideoMeta.durationSecs }
        : {}),
    };
  },

  /**
   * 用系统默认程序打开 —— 浏览器里**做不到**（没有原生应用概念）。
   *
   * ⚠️ 这里**不伪装成功**：控制台打一条明确的日志，让人知道快通道验不了这条。
   * 判据：假成功比失败更糟 —— 它会让人以为「打开功能验过了」。
   */
  openWithDefault: async ({ path }) => {
    await maybeDelay();
    if (mockConfig.docActionFail) throw new Error("mock: 用系统程序打开失败（docActionFail）");
    console.info("[mock] openWithDefault（快通道无原生程序，未真实打开）:", path);
  },

  /**
   * 动态放行注册 —— 快通道**没有**主窗口导航守卫（那是 Tauri 壳里的），
   * 所以这里没有可放行的对象，记一条日志让人看得到调用发生。
   * ⚠️ 不伪装成「放行成功」—— 快通道验的是**调用时序**（先注册再挂 iframe），
   * 真正的放行效果只能真包验。
   */
  allowPreviewNav: async ({ url }) => {
    await maybeDelay();
    console.info("[mock] allowPreviewNav（快通道无导航守卫，仅记录时序）:", url);
  },
  unallowPreviewNav: async ({ url }) => {
    await maybeDelay();
    console.info("[mock] unallowPreviewNav（快通道无导航守卫，仅记录时序）:", url);
  },

  /**
   * 在文件管理器里定位 —— 浏览器里**也做不到**。
   *
   * ⚠️ 跟 `openWithDefault` 一样**不伪装成功**：假成功会让人以为「验过了」。
   */
  revealInFolder: async ({ path }) => {
    await maybeDelay();
    console.info("[mock] revealInFolder（快通道无文件管理器，未真实定位）:", path);
  },

  /** #1468：记一笔最近打开（同 path 去重顶最新，留最近 30 条）。 */
  recordDocOpen: async ({ agentId, path, kind, openedAt }) => {
    void agentId; // 快通道历史不按 agent 分家（模块级共享），形状跟真环境一致即可
    await maybeDelay();
    const existing = MOCK_DOC_HISTORY.findIndex((e) => e.path === path);
    if (existing >= 0) MOCK_DOC_HISTORY.splice(existing, 1);
    MOCK_DOC_HISTORY.unshift({ path, kind, openedAt });
    if (MOCK_DOC_HISTORY.length > 30) MOCK_DOC_HISTORY.length = 30;
  },

  /** #1468：最近打开列表（倒序）。 */
  recentDocs: async ({ agentId, limit }) => {
    await maybeDelay();
    // 快通道不按 agent 分家（历史是模块级共享的），但形状跟真环境一致。
    void agentId;
    return MOCK_DOC_HISTORY.slice(0, Math.max(0, limit)).map((e) => ({ ...e }));
  },

  /** #1468：当前 agent 的 workspace 路径（假路径，形状对）。 */
  agentWorkspacePath: async ({ agent }) => {
    await maybeDelay();
    return `${MOCK_PROFILES_ROOT}/../workspace/${agent}`;
  },

  /**
   * 批量判本地文件在不在（#1285）—— 快通道**没有磁盘**，只能答「不知道」。
   *
   * ⚠️ 全部返回 `null`（= 不知道），**不冒充**：
   * 返回 `false` 会让所有文件链接都显示成「文件没了」，
   * 返回 `true` 会让卡片指向一堆不存在的文件。两者都是假结论。
   *
   * 后果（故意为之）：快通道里 `[](/abs/path)` 保持普通链接，卡片只在
   * 真 Tauri 壳里出 —— 想看卡片只能起壳（跟 `openWithDefault` 同一条判据）。
   */
  pathsExist: async ({ paths }) => {
    await maybeDelay();
    console.info(`[mock] pathsExist（快通道无磁盘，全部回答“不知道”）: ${paths.length} 个路径`);
    return paths.map(() => null);
  },

  /**
   * 另存为 —— 浏览器里倒是能做，但**会变成浏览器下载**（不是系统保存对话框）。
   *
   * 判据同 `openWithDefault`：不冒充。返回 `null` = 用户取消，跟真实实现一致。
   */
  saveFileAs: async ({ src, fileName }) => {
    await maybeDelay();
    if (mockConfig.docActionFail) throw new Error("mock: 另存为失败（docActionFail）");
    console.info("[mock] saveFileAs（快通道无系统保存框，未真实写入）:", src, "→", fileName);
    return null;
  },

  /**
   * 字节流另存为（#677）—— 快通道同样**不冒充**：返回 `null`（= 用户取消）。
   *
   * ⚠️ 但这里**多验一步**：真实现要求 `dataBase64` 是合法 base64，
   * 快通道也照着判一下 —— 这样“前端忘了切 `data:image/png;base64,` 前缀”
   * 这类错在浏览器里就能被看见（前缀里的 `:` `;` `,` 会让 `atob` 直接抛）。
   * 不验的话，这个 bug 只会在真机点保存那一刻才暴露。
   */
  saveBytesAs: async ({ dataBase64, fileName }) => {
    await maybeDelay();
    if (!dataBase64) throw new Error("mock: dataBase64 是空的");
    try {
      atob(dataBase64.slice(0, 64)); // 只验前 64 个字符，足够看出前缀是否残留
    } catch {
      throw new Error("mock: dataBase64 不是合法 base64（是不是没切掉 `data:image/png;base64,` 前缀？）");
    }
    console.info("[mock] saveBytesAs（快通道无系统保存框，未真实写入）:", `${dataBase64.length} 字符 →`, fileName);
    return null;
  },

  /**
   * 语音转文字（快通道）—— 不真打 dgc，回固定文本让整条交互链可验。
   * ⚠️ 故意验 wavBase64 非空，这样前端「采到 PCM → 编码 → 传 IPC」那一段是真走通的。
   */
  transcribeAudio: async ({ wavBase64 }) => {
    await maybeDelay();
    if (!wavBase64) throw new Error("mock: wavBase64 是空的（前端没采到音频？）");
    let bytes: Uint8Array;
    try {
      bytes = Uint8Array.from(atob(wavBase64), (c) => c.charCodeAt(0));
    } catch {
      throw new Error("mock: wavBase64 不是合法 base64");
    }
    const ascii = (off: number, n: number) =>
      String.fromCharCode(...bytes.slice(off, off + n));
    if (bytes.length < 44 || ascii(0, 4) !== "RIFF" || ascii(8, 4) !== "WAVE") {
      throw new Error("mock: 不是合法 WAV（缺 RIFF/WAVE 头）");
    }
    console.info(
      "[mock] transcribeAudio（快通道不真打 dgc）:",
      `${bytes.length} 字节 WAV → 固定文本`,
    );
    return { text: "好的，把这段语音转成文字填进来。" };
  },

  /**
   * 文字转语音（快通道）—— 不真打 dgc，回一个**能真播的静音 WAV**（data URL）。
   *
   * ⚠️ 回 data URL 而不是假路径：`assetUrl()` 在非 Tauri 下是恒等变换，
   *    假路径会让 `new Audio(...).play()` 当场 404 ⇒ 前端弹「朗读失败」toast。
   *    静音的 20ms 8k WAV 让整条「speakText → Audio → play → ended」真跑一遍。
   * ⚠️ 故意验 text 非空（判据在 tts-plan.ts，走到这就是空的说明上游判据坏了）。
   */
  speakText: async ({ text, agentId }) => {
    await maybeDelay();
    if (!text || !text.trim()) throw new Error("mock: speakText 的 text 是空的");
    console.info(
      "[mock] speakText（快通道不真打 dgc）:",
      `${text.length} 字 → 静音 WAV`,
      `agent=${agentId ?? "(无)"}`,
      `| ${text.slice(0, 40)}`,
    );
    return {
      path: "data:audio/wav;base64,UklGRmQBAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YUABAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
      cached: false,
    };
  },

  /**
   * 遥测上报（#1557）—— 快通道**不真打 dgc**。
   *
   * 回一个形状正确的 200 回执（`/api/v0/events` 的期望形状），
   * 让「发出去 → 看状态码」那条路在快通道里能走通；真网络行为归 `telemetry_cmds.rs`。
   */
  telemetryPost: async ({ endpoint }) => {
    await maybeDelay();
    console.info("[mock] telemetryPost（快通道不真打 dgc）:", endpoint);
    return { status: 200, body: '{"accepted":1,"skipped":0}' };
  },

  /** install_id 同步给壳（#1228）—— 快通道没壳，空转。 */
  telemetrySetInstallId: async () => {},

  // ⚠️ **浏览器窗口在 mock 里开不出来**（浏览器环境没有子进程）。
  //    这里只回一个形状正确的假结果，让 UI 逻辑能走通；
  //    "真能拉起 Edge"只能慢通道验（`cargo run --example browser` 也行）。
  openExternal: async ({ path }) => {
    await maybeDelay();
    return {
      browser: { name: "Edge", path: "/Applications/Microsoft Edge.app/…" },
      cdpPort: 9333,
      profile: "/tmp/legion-browser-mock",
      tempProfile: true,
      pid: 0,
      url: `file://${path}`,
    };
  },


  docInfo: async ({ path }) => {
    await maybeDelay();
    if (mockConfig.docFail === "info") {
      throw new Error("文件读写失败：系统找不到指定的文件。 (os error 2)");
    }
    /**
     * `kind` 必须返回（2026-11-23，#910 发现 3；2026-11-24 补上真实现，#918 第 0 步）。
     *
     * viewer 靠它选渲染器（`VIEWERS[kind]`）。快通道一直返回它，但**真实现曾经
     * 不返回**（`annotations::info` 只有四个字段）⇒ mock 绿、真机 md 打不开。
     *
     * ⚠️⚠️ **这里是前端的第三份后缀判据**（Rust `viewers::TABLE` 是唯一真相）。
     * 重复是快通道的代价：这里没有后端可问，只能自己算。
     * 已知盲区：`viewer-registry.test.ts` 只对账 **id 集合**，对账不了**后缀集合** ——
     * 往 Rust 的 `TEXT_EXTS` 加个 `.rst`，这里不会红（只会算成 `unsupported`）。
     * ⇒ 加后缀时记得问一句「快通道要不要跟」。
     */
    const kind: ViewerId = mockViewerIdOf(path);
    return {
      path,
      name: path.split("/").pop() || "sample.pdf",
      pages: kind === "pdf" ? 3 : 0,
      size: 2048,
      kind,
    };
  },

  readDocFile: async ({ path }) => {
    await maybeDelay();
    if (mockConfig.docFail === "read") {
      throw new Error("读取文件失败：mock docFail=read");
    }
    /*
     * ⚠️ 快通道要按**扩展名**分两种字节，不能一律给 PDF。
     *
     * 真实现就是「读这个路径的文件」。这里读不到磁盘，但**形状得像**：
     * - `.html` / `.htm` ⇒ 一段真的 HTML（右栏文档 app 要能看见版面 + 选得中字）
     * - 其它 ⇒ 那份 3 页最小 PDF（pdf.js 要有东西可渲染）
     *
     * 2026-11-23 之前这里恒返 PDF ⇒ 文档 app 在快通道里会把 PDF 字节当文本
     * 解，屏幕上是一屏乱码。**假数据的错法要跟真数据一样才叫模拟。**
     */
    if (/\.html?$/i.test(path)) {
      return new TextEncoder().encode(MOCK_DOC_HTML).buffer as ArrayBuffer;
    }
    /**
     * `.md` ⇒ md 原文（#910 发现 3）。
     *
     * `store.loadExternal()` 靠 `kind === "markdown"` 走这条路，然后把它解成文本
     * 交给 `MarkdownView`。不给的话 viewer 会把字节当 PDF 渲染。
     */
    if (/\.md$/i.test(path)) {
      return new TextEncoder().encode(MOCK_DOC_MD).buffer as ArrayBuffer;
    }
    /**
     * `image` 档（#918 第 3 步）⇒ **一张真的 PNG**（96×60 棋盘 + 对角亮带）。
     *
     * ⚠️ 不给的话它会落到下面的 PDF 分支 —— `<img src="blob:…">` 拿 PDF 字节
     * 解不出来，屏幕上是一个裂图图标。「假数据的错法要跟真数据一样才叫模拟」：
     * 真环境里一份 png 不会解不开，快通道里也不该。
     */
    if (/\.(png|jpe?g|gif|webp|bmp|svg|avif|heic|ico)$/i.test(path)) {
      return MOCK_PNG.buffer.slice(0) as ArrayBuffer;
    }
    /**
     * `plainText` 档 ⇒ 真文本。同理：不给就会把 PDF 字节当 UTF-8 解出来一屏乱码。
     */
    if (/\.(txt|text|log|csv|tsv)$/i.test(path)) {
      return new TextEncoder().encode(MOCK_DOC_TXT).buffer as ArrayBuffer;
    }
    /**
     * `code` 档（2026-11-28）⇒ 一段真 Rust。同上：不给就会把 PDF 字节当 UTF-8 解。
     *
     * ⚠️ 不分语言给不同样本：这里要验的是「代码视图能不能把东西画出来 +
     * 着色有没有生效」，一份 rust 就够（而样子里 keyword/string/comment/type 都齐）。
     */
    if (MOCK_CODE_EXT.test(path)) {
      return new TextEncoder().encode(MOCK_DOC_CODE).buffer as ArrayBuffer;
    }
    // ⚠️ docx 必须是**真 zip 字节** —— 给文本的话 docx-preview 会抛一个 JSZip 内部错，
    //    屏幕上是一句 zip 术语，看着像「组件坏了」而不是「夹具给错了」。
    if (/\.docx$/i.test(path)) {
      return MOCK_DOC_DOCX.buffer.slice(0) as ArrayBuffer;
    }
    // ⚠️ pptx 同理：必须给**真 zip 字节**，否则 parseZip 报的是一句 zip 术语
    if (/\.pptx$/i.test(path)) {
      return MOCK_DOC_PPTX.buffer.slice(0) as ArrayBuffer;
    }
    // ⚠️ xlsx 同理：exceljs 拿到文本会抛 JSZip 的内部错，屏幕上是 zip 术语
    if (/\.xlsx$/i.test(path)) {
      return MOCK_DOC_XLSX.buffer.slice(0) as ArrayBuffer;
    }
    // 3D 模型（`model` 档，2026-12-19）⇒ 真 GLB 字节（给别的 three 只会抛解析错）
    if (/\.glb$/i.test(path)) {
      return MOCK_DOC_GLB.buffer.slice(0) as ArrayBuffer;
    }
    return MINIMAL_PDF.buffer.slice(0) as ArrayBuffer;
  },

  readDocAnnotations: async () => {
    await maybeDelay();
    return MOCK_DOC_ANNOTATIONS.map((a) => ({ ...a }));
  },

  addDocHighlight: async ({ highlight }) => {
    await maybeDelay();
    // 追加进夹具（**初始值每次都一样**，不靠交互自己长 —— 这只是命令的夹具）
    //
    // ⭐ 一次调用 = **一条**标注，挂 N 个矩形（跟真实现一致：跨行选区不是 N 条）
    MOCK_DOC_ANNOTATIONS.push({
      id: `mock-${MOCK_DOC_ANNOTATIONS.length}`,
      page: highlight.page,
      kind: "highlight",
      rects: highlight.rects.map((r) => [...r] as [number, number, number, number]),
      content: highlight.text,
      strokes: [],
      author: highlight.author,
    });
    return MOCK_DOC_ANNOTATIONS.map((a) => ({ ...a }));
  },

  // ============ MCP（工作台那一路）============
  //
  // ⚠️ **这一组 mock 的性质跟别的不一样**，说清楚：
  //
  // 真实现里 MCP **必须**在 Rust（stdio 前端物理够不到，见 contract.ts）。
  // 所以浏览器（mock 模式）里**根本没有真链路可走** ——
  // mock 这儿给的是**夹具**：一个"像是连上了"的假 server。
  //
  // ⇒ 它验的是「**UI 拿到能力面之后能做什么**」（渲染 View / 收发 ui/*），
  //   **验不了**「Rust 连得对不对」—— 那必须走**慢通道**（真 Tauri + 真 server）。
  //
  // 判据（AGENTS.md §2.1）：**一条命令能到达 + 每次结果一样**。
  // 下面有个极简的小状态（register/start/stop 会改）——那是**命令的夹具**，
  // 不是"靠交互自己长"的模拟器（初始值每次都一样）。

  registerMcpServer: async ({ config: cfg }) => {
    await maybeDelay();
    mockMcpRegistry.set(cfg.id, { config: cfg, status: "stopped", enabled: true });
  },

  /**
   * ⭐ **装一个 server**（#798）—— mock 只能做到「像个样子」。
   *
   * ⚠️ 它**不写真盘**（浏览器里没有 Rust）—— 但它**必须真的改动
   * `mockMcpRegistry`**，否则装完去「已安装」看不见它，而界面上
   * 会显示成功 —— 那就是一个会骗人的 mock。
   *
   * 它也不做握手（没有真进程）⇒ 工具数一律 0。
   * 判据：这个 mock 验的是**表单 → 请求形状 → 回显**那条链路，
   * 验不了「Rust 连得对不对」 —— 那必须走真机。
   */
  installMcpServer: async ({ req }) => {
    await maybeDelay();
    // 模拟 Rust 侧 `validate_short` 的拦截（短名带点 ⇒ `t1.t1.gitea`）
    if (req.short.includes(".")) {
      throw new Error(`短名里不能有 '.'：${req.short}`);
    }
    const id = req.owner ? `${req.owner}.${req.short}` : req.short;
    const replaced = mockMcpRegistry.has(id);
    /*
     * ⚠️ **mock 专用约定**：HTTP 地址里带 `oauth` ⇒ 这个 server 握手通、
     * 但 `tools/list` 要登录（真实现里 #1058 阶段 0.5 才分得出来）。
     *
     * 为什么需要这个开关：这一态**在真环境里很难造**（要一个真 OAuth server），
     * 而它是本单的主要交付物。没有它，「要登录」那段界面文案只能在
     * 单测里存在，没人能在屏幕上看见它 —— 那就验不了它「看起来是不是能点的」。
     */
    const looksOauth =
      req.transport.kind === "http" && /oauth/i.test(req.transport.url);
    mockMcpRegistry.set(id, {
      config: { id, name: req.name ?? req.short, transport: req.transport },
      status: "stopped",
      enabled: true,
      capability: looksOauth ? MOCK_NEEDS_AUTH : null,
      icon: req.icon ?? undefined,
    });
    return {
      id,
      // ⚠️ 跟真 Rust 的 `config_path` 保持同一个规则：
      //    owner 有值 ⇒ `profiles/<owner>/mcp/<short>.toml`，否则 `mcp/<short>.toml`
      //    （写死一种会在回执里显示错路径 —— 那是「界面说了一个假事实」）
      toml: req.owner
        ? `~/.legion/profiles/${req.owner}/mcp/${req.short}.toml`
        : `~/.legion/mcp/${req.short}.toml`,
      replaced,
      toolCount: 0,
      tools: [],
      // ⭐ 回执也要带（#1058 阶段 0.6）—— 否则快通道里装完那一屏永远
      //    显示「已装好（0 个工具）」，而阶段 0.6 改的就是那句话。
      capability: looksOauth ? MOCK_NEEDS_AUTH : MOCK_FETCHED_EMPTY,
      warnings: [],
    };
  },

  /**
   * **读配置原样** —— mock 里「原样」就是夹具里存的那份 `transport`。
   *
   * ⚠️ 真实现里这条命令的关键是「`${secret:x}` **不展开**」；mock 没有 secret 机制，
   * 所以它**验不了那一半**。能验的是：编辑表单填进来的东西是不是
   * 列表里那份（而不是空的）。真 token 那一半只有 Rust 单测 + 真机能验。
   */
  readMcpServerConfig: async ({ id }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(id);
    if (!e) {
      throw new Error(`找不到 ${id} 的配置文件（运行时注册的 server 没有文件可改）`);
    }
    return {
      id,
      name: e.config.name,
      owner: mockOwnerOf(id),
      transport: e.config.transport,
      toml: mockTomlPath(id),
    };
  },

  /**
   * **保存编辑** —— mock 只改夹具，不写盘。
   *
   * ⚠️ 它**不做握手**（没有真进程）⇒ 工具数恒 0。真实现里保存会重连并
   * 重新拉工具列表，这条只能真机验。
   */
  updateMcpServer: async ({ req }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(req.id);
    if (!e) {
      throw new Error(`找不到 ${req.id} 的配置文件（运行时注册的 server 没有文件可改）`);
    }
    e.config = {
      id: req.id,
      name: req.name ?? req.id,
      transport: req.transport,
    };
    return {
      id: req.id,
      toml: mockTomlPath(req.id),
      // 编辑的语义就是「已经有这条」—— 恒为 true
      replaced: true,
      toolCount: 0,
      tools: [],
      // 编辑不重连（见上面那段注释）⇒ 能力面沿用夹具里存的那份
      capability: e.capability ?? MOCK_FETCHED_EMPTY,
      warnings: [],
    };
  },

  /**
   * **删一个** —— mock 只从夹具里去掉，**不碰磁盘**（浏览器里没有 Rust）。
   *
   * ⚠️ 它验不了这次改动的**核心**（文件进回收站、开关记录清掉），
   * 那两件只有 Rust 单测 + 真机能验。能验的是：列表少一条、确认框关掉、
   * 拿不到这个 id 时如实报错。
   */
  removeMcpServer: async ({ id }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(id);
    if (!e) {
      // 真实现里这不会发生（界面只能删列表里有的），但 mock 要能演出来
      throw new Error(`注册表里没有 ${id}`);
    }
    mockMcpRegistry.delete(id);
    return {
      id,
      // ⚠️ 真实现会返回**真实的回收站路径**；mock 编一个只会让回执看起来
      //    「验过了」，而那条路上唯一有价值的东西（路径真不真）恰好验不了。
      //    ⇒ 返回 null，跟「运行时注册的、本来就没文件」同一种形态。
      trash: null,
      wasRegistered: true,
      clearedState: false,
    };
  },

  listMcpServers: async () => {
    await maybeDelay();
    return [...mockMcpRegistry.values()].map(mockMcpView);
  },

  startMcpServer: async ({ id }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(id);
    if (!e) throw new Error(`没有这个 server：${id}`);
    e.status = "ready"; // ⭐ 起完就"就绪"（真实现会真的 spawn + 握手）
    return mockMcpView(e);
  },

  stopMcpServer: async ({ id }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(id);
    if (e) e.status = "stopped";
  },

  /*
   * 快通道的 enable/disable。
   *
   * ⚠️ 它跟真实现的差别**必须在注释里说清**，不然快通道会给出假保证：
   *
   * | 真实现 | 这里的便利（2026-11-15：落点从 toml 改成 mcp-state.json）|
   * |---|---|
   * | 落状态到 `~/.legion/mcp-state.json` | ❌ 只活内存，刷新即失效 |
   * | 连带 `registry.forget_server`（摘 attach）| ❌ 不做（夹具里没有 attach 概念）|
   * | 打开时顺带 start，失败带 error | ✅ 照做（这条界面行为验得到）|
   *
   * 判据（同 `mockHotkeyStore` 那批）：**不假装持久化** ——
   * 用 localStorage 会让「落了盘」在浏览器里假成立，而真路径根本没被验过。
   */
  setMcpServerEnabled: async ({ id, enabled }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(id);
    if (!e) throw new Error(`没有这个 server：${id}`);
    e.enabled = enabled;
    // ⚠️ 关掉 ⇒ 进程也停（真实现是 shutdown）。这是**两条轴各自变**，不是一条。
    e.status = enabled ? "ready" : "stopped";
    return mockMcpView(e);
  },

  // ── ⭐ MCP 订阅源 + hub 缓存（#355 P2）──
  //
  // ⚠️ **内存态，刷新即失效**（同 `mockHotkeyStore` / `mockPrefStore` 的判据）：
  // 用 localStorage 会让持久化在浏览器里**假成立**，而真路径（Rust 写
  // `~/.legion/registries.toml`）根本没被验过。
  listMcpRegistries: async () => {
    await maybeDelay();
    return mockRegistryStore.get() ?? defaultMockRegistries();
  },
  saveMcpRegistries: async ({ registries }) => {
    await maybeDelay();
    mockRegistryStore.set(registries);
  },
  /*
   * 快通道的「记拉取结果」。
   *
   * ⚠️ 真实现写 `~/.legion/registries.toml`；这里只更内存 —— **刷新即失效**。
   * 不假装持久化（同那批 mock 的判据）。
   */
  markMcpRegistryFetched: async ({ sourceId, ok, error }) => {
    await maybeDelay();
    const list = mockRegistryStore.get() ?? defaultMockRegistries();
    const reg = list.find((r) => r.id === sourceId);
    if (!reg) throw new Error(`没有这个订阅源：${sourceId}`);
    if (ok) {
      reg.lastFetchedAt = Math.floor(Date.now() / 1000);
      reg.lastError = undefined;
    } else {
      reg.lastError = error ?? "未知错误";
    }
    mockRegistryStore.set(list);
  },

  getMcpHubCache: async ({ sourceId }) => {
    await maybeDelay();
    return mockHubCacheStore.get(sourceId);
  },

  callMcpTool: async ({ id, tool, args }) => {
    await maybeDelay();

    // ⚠️⚠️ **必须返回真的 `CallToolResult` 形状**，不能返回一个字符串。
    //
    // 返回字符串的后果（skill §3 坑③ 实测过）：宿主日志说「已推送 tool-result」，
    // View 那边 **schema 校验不过 ⇒ 静默丢弃** ⇒ 界面纹丝不动，而日志全绿。
    // 假绿灯里最难查的一种。
    return {
      content: [{ type: "text", text: `【MOCK】${tool} 的结果（假数据，没碰真 server）` }],
      structuredContent: { mock: true, tool },
      isError: false,
    };
  },

  // ⭐ 工作台注册（2026-11-02）—— mock 里也维护一份「谁拥有什么」
  //
  // ⚠️ 为什么要模拟：这个状态决定「agent 该看见哪些工具」。
  //    mock 里不模拟的话，快通道验不了「打开 tab 才注册」这条设计。
  attachWorkbench: async ({ agentId, serverId }) => {
    await maybeDelay();
    const set = mockRegistrations.get(agentId) ?? new Set<string>();
    set.add(serverId);
    mockRegistrations.set(agentId, set);
  },

  detachWorkbench: async ({ agentId, serverId }) => {
    await maybeDelay();
    const set = mockRegistrations.get(agentId);
    // ⚠️ 返回**本来有没有** —— 界面靠它区分「真关掉了」和「本来没开」
    return set ? set.delete(serverId) : false;
  },

  registeredServers: async ({ agentId }) => {
    await maybeDelay();
    return [...(mockRegistrations.get(agentId) ?? [])];
  },

  readMcpUiResource: async ({ uri }) => {
    await maybeDelay();
    /*
     * ⭐ 带上 `_meta.ui`（跟真 Excalidraw 同形状）—— 快通道要走一遍
     * csp 注入 / permissions → allow 属性的那条路，不然它们只有单测见过。
     */
    return {
      html: MOCK_UI_HTML(uri),
      mime: "text/html;profile=mcp-app",
      meta: {
        csp: { resourceDomains: ["https://esm.sh"], connectDomains: ["https://esm.sh"] },
        permissions: { clipboardWrite: true },
        prefersBorder: true,
      },
    };
  },

  // ---------- ⭐ OAuth 授权（#1058 阶段 3a-2）----------
  //
  // ## ⚠️ 快通道能验什么、不能验什么
  //
  // | 能验 | 不能验 |
  // |---|---|
  // | 四态长什么样、按钮在不在、轮询转不转 | 真 OAuth 流程（发现链 / PKCE / 回调）|
  // | 拿到票之后工具真的出来了 | 票落盘、按 owner 分域、600 权限 |
  //
  // 后者必须走真机（Rust），快通道里一个字节都验不到。

  mcpAuthStatus: async ({ id }) => {
    await maybeDelay();
    const s = mockAuth.get(id) ?? { state: "idle" };
    /*
     * ⭐ **倒计时必须真的在减**（#1237 ⑤）。
     *
     * 以前这里直接返回存进去的快照，于是那个 300 在界面上永远不变 ——
     * 看的人（包括我自己）会以为「剩余时间在减」这一格验过了，其实没验。
     *
     * 起点不在（例如直接从 `?auth=pending` 进场景、没调过 `begin`）时，
     * 第一次读就是起点 —— 总比一直 300 诚实。
     */
    if (s.state === "pending") {
      let since = mockPendingSince.get(id);
      if (since === undefined) {
        since = Date.now();
        mockPendingSince.set(id, since);
      }
      return { ...s, expiresInSecs: pendingSecsLeft(since, Date.now()) };
    }
    return s;
  },

  mcpBeginAuth: async ({ id }) => {
    await maybeDelay();
    /*
     * 幂等（真实现同一条）：已经在飞就返回现在这个，不重新发起。
     * 连点两下是必然事件 —— 真实现里它意味着两次 DCR 注册、两个端口，
     * 而浏览器那次回调只会打中其中一条。
     */
    const cur = mockAuth.get(id);
    if (cur && (cur.state === "starting" || cur.state === "pending")) return cur;
    const next = mockAuthScenarioState();
    mockAuth.set(id, next);
    // ⭐ 记下起点 —— 之后每次 `mcpAuthStatus` 都现算剩余秒数（#1237 ⑤）
    if (next.state === "pending") mockPendingSince.set(id, Date.now());
    return next;
  },

  mcpDisconnectAuth: async ({ id }) => {
    await maybeDelay();
    const removed = mockAuth.delete(id);
    // 起点也一起清掉 —— 否则下次授权会从上次的旧起点算（一上来就只剩几十秒）
    mockPendingSince.delete(id);
    /*
     * 快通道里让撤销结果可演：`?revoke=ok|none|fail`。
     *
     * ⚠️ 不演的话，界面上那句「对方那边撤了吗」永远只有一种样子 ——
     * 而那恰好是这一单加的东西，看不到就等于没验。
     */
    const scenario = new URLSearchParams(window.location.search).get("revoke");
    const revocation =
      scenario === "none"
        ? ({ kind: "notAttempted", detail: "这张票里没有撤销端点（演练）" } as const)
        : scenario === "fail"
          ? ({ kind: "failed", detail: "对方回了 HTTP 500（演练）" } as const)
          : ({ kind: "revoked" } as const);
    return { removed, revocation };
  },

  /**
   * 取消在飞的那次授权。
   *
   * ⚠️ 它必须**真的把状态清掉** —— 只返回 `{kind:"cancelled"}` 而状态还是
   * `pending` 的话，快通道里「点了取消界面没反应」会被演成正常。
   */
  mcpCancelAuth: async ({ id }) => {
    await maybeDelay();
    const cur = mockAuth.get(id);
    if (cur && (cur.state === "starting" || cur.state === "pending")) {
      mockAuth.delete(id);
      return { kind: "cancelled" } as const;
    }
    return { kind: "notInFlight" } as const;
  },

  /**
   * 重连 —— mock 里它**真的把工具变出来**。
   *
   * ⚠️ 这是这个 mock 唯一有价值的地方：如果它只改个 status、工具数不变，
   * 「授权后工具出来了」这条链在快通道里就验不到 —— 而那正是整单的目的。
   */
  mcpRestartServer: async ({ id }) => {
    await maybeDelay();
    const e = mockMcpRegistry.get(id);
    if (!e) throw new Error(`没有这个 server：${id}`);
    e.status = "ready";
    e.capability = {
      fetched: true,
      needsAuth: false,
      declaresTools: true,
      loginEntry: null,
      error: null,
    };
    return mockMcpView(e);
  },

  // ---------- ⭐ Todo（假实现在 `lib/todo/mock.ts`，这里只转发）----------
  //
  // ⚠️ 逻辑不写在 adapter 里 —— 那里已经够长了，而且 todo 的假实现
  // 要能被单测直接调用（`todoMockState()` / `resetTodoMock()`）。
  listTodoTree: async () => {
    await maybeDelay();
    return todoMockHandlers.listTodoTree();
  },
  queryTodoItems: async (args) => {
    await maybeDelay();
    return todoMockHandlers.queryTodoItems(args);
  },
  renameTodoList: async (args) => {
    await maybeDelay();
    return todoMockHandlers.renameTodoList(args);
  },
  renameTodoGroup: async (args) => {
    await maybeDelay();
    return todoMockHandlers.renameTodoGroup(args);
  },
  moveTodoList: async (args) => {
    await maybeDelay();
    return todoMockHandlers.moveTodoList(args);
  },
  restoreTodoList: async (args) => {
    await maybeDelay();
    return todoMockHandlers.restoreTodoList(args);
  },
  trashTodoBuckets: async () => {
    await maybeDelay();
    return todoMockHandlers.trashTodoBuckets();
  },
  trashTodoItem: async (args) => {
    await maybeDelay();
    return todoMockHandlers.trashTodoItem(args);
  },
  restoreTodoItems: async (args) => {
    await maybeDelay();
    return todoMockHandlers.restoreTodoItems(args);
  },
  emptyTodoTrash: async () => {
    await maybeDelay();
    return todoMockHandlers.emptyTodoTrash();
  },
  createTodoGroup: async (args) => {
    await maybeDelay();
    return todoMockHandlers.createTodoGroup(args);
  },
  createTodoList: async (args) => {
    await maybeDelay();
    return todoMockHandlers.createTodoList(args);
  },
  createTodoItem: async (args) => {
    await maybeDelay();
    return todoMockHandlers.createTodoItem(args);
  },
  updateTodoItem: async (args) => {
    await maybeDelay();
    return todoMockHandlers.updateTodoItem(args);
  },
  deleteTodoItem: async (args) => {
    await maybeDelay();
    return todoMockHandlers.deleteTodoItem(args);
  },
  deleteTodoList: async (args) => {
    await maybeDelay();
    return todoMockHandlers.deleteTodoList(args);
  },
  deleteTodoGroup: async (args) => {
    await maybeDelay();
    return todoMockHandlers.deleteTodoGroup(args);
  },
  getTodoNotifyEnabled: async () => {
    await maybeDelay();
    return todoMockHandlers.getTodoNotifyEnabled();
  },
  setTodoNotifyEnabled: async (args) => {
    await maybeDelay();
    return todoMockHandlers.setTodoNotifyEnabled(args);
  },
  /**
   * #1474 摇铃的快通道实现：真环境会发一封信，这里只记一笔到 `__MOCK_BELLS__`，
   * 供 CDP 断言「点了铃铛且只发了一次」。业务判据（发给谁 / 置灰）在真后端，
   * 快通道只验接线通不通 —— 跟 mock 的一贯定位一致。
   */
  ringTodoBell: async (args) => {
    await maybeDelay();
    const g = globalThis as { __MOCK_BELLS__?: string[] };
    (g.__MOCK_BELLS__ ??= []).push(args.id);
  },

  // ---------- ⭐ 闹钟（假实现在 `lib/schedule/mock.ts`）----------
  //
  // ⚠️ 逻辑不写在这里 —— 同 Todo 的理由：那份假实现要能被单测直接调用
  //    （`resetScheduleMock()`），而且要能手动改数据（`__MOCK_SCHEDULE__`）。
  //
  // ⚠️⚠️ **这些是假数据，不是第二份实现**：真实现只有
  //    `legion_core::schedule::board` 一份（那边有跨 DST 的测试钉着）。
  //    快通道里某些边界（本地时刻不存在 / 23 小时那天）它就是不对的 ——
  //    那是**故意的**：让「界面自己算日期」这类代码无处藏身。
  // ⭐ 「你的消息」（#1467）—— 快通道读假数据，真通道走 user_messages command。
  userMessages: async (args) => {
    await maybeDelay();
    return messagesMockHandlers.userMessages(args);
  },
  // ⭐ 「你的消息」全文（#1467 后续）—— 点开卡片时按 id 再取；快通道读 model.ts 的假全文。
  userMessageDetail: async (args) => {
    await maybeDelay();
    return messagesMockHandlers.userMessageDetail(args);
  },
  // ⭐ 「你的消息」回信（2026-12-26）—— 快通道记下回复并回假 id；真通道走 user_message_reply command。
  userMessageReply: async (args) => {
    await maybeDelay();
    return messagesMockHandlers.userMessageReply(args);
  },
  // ⭐ 部门白板（#1749，P3 前端）—— 快通道走 `board/mock.ts` 的内存假数据。
  boardListSections: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardListSections(args);
  },
  boardCreateSection: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardCreateSection(args);
  },
  boardRenameSection: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardRenameSection(args);
  },
  boardDeleteSection: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardDeleteSection(args);
  },
  boardUpdateSection: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardUpdateSection(args);
  },
  boardAddMember: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardAddMember(args);
  },
  boardRemoveMember: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardRemoveMember(args);
  },
  boardSetLead: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardSetLead(args);
  },
  boardGetBoard: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardGetBoard(args);
  },
  boardReadPost: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardReadPost(args);
  },
  boardCreatePost: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardCreatePost(args);
  },
  boardReply: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardReply(args);
  },
  boardDecide: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardDecide(args);
  },
  boardEditNotice: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardEditNotice(args);
  },
  boardDeleteNotice: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardDeleteNotice(args);
  },
  boardDeletePropose: async (args) => {
    await maybeDelay();
    return boardMockHandlers.boardDeletePropose(args);
  },
  scheduleBoard: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.scheduleBoard(args);
  },
  listScheduleAlarms: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.listScheduleAlarms(args);
  },
  getScheduleAlarm: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.getScheduleAlarm(args);
  },
  createScheduleAlarm: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.createScheduleAlarm(args);
  },
  updateScheduleAlarm: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.updateScheduleAlarm(args);
  },
  deleteScheduleAlarm: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.deleteScheduleAlarm(args);
  },
  setScheduleAlarmEnabled: async (args) => {
    await maybeDelay();
    return scheduleMockHandlers.setScheduleAlarmEnabled(args);
  },

  // ---------- ⭐ 后台任务（issue #571，假实现在 `lib/processes/mock.ts`）----------
  //
  // ⚠️ 逻辑不写在 adapter 里 —— 同 Todo 的理由：那份假实现要能被单测
  //    直接调用（`resetProcessesMock()`），而且要能按场景切
  //    （`?processes=empty|silent|error`）。
  listProcesses: async (args) => {
    await maybeDelay();
    return processesMockHandlers.listProcesses(args);
  },
  processTail: async (args) => {
    await maybeDelay();
    return processesMockHandlers.processTail(args);
  },
  stopProcess: async (args) => {
    await maybeDelay();
    return processesMockHandlers.stopProcess(args);
  },
  // ⭐ 看门狗（issue #221）—— 跟进程表独立的两条流，假实现也在 processes/mock.ts
  listWatchdogs: async (args) => {
    await maybeDelay();
    return processesMockHandlers.listWatchdogs(args);
  },
  stopWatchdog: async (args) => {
    await maybeDelay();
    return processesMockHandlers.stopWatchdog(args);
  },

  // ---------- ⭐ `/` 技能补全（#4 阶段 2）----------
  //
  // ⚠️ mock 里**没有文件系统**，所以这里给的是固定假数据 —— 只保证
  //    「快通道能画出面板」，不保证与真机一致。
  //    真扫描只有慢通道能验（同日志那三条的理由）。
  //
  // ⚠️ 假数据故意包含三种**真机上会碰到**的形状：
  //    · 一本 `summary: ""`（43 本真技能里有 9 本没写 description）
  //    · 一本名字带连字符
  //    · 一本在**生态架**且名字带 `/`（`daisyui/usage` 那种嵌套，名字 = 相对目录路径）
  listSkills: async () => {
    await maybeDelay();
    // ⚠️ **返回快照，不是引用** —— 调用方拿到后往数组里 push 会改到 mock 自己的态
    return { skills: mockSkillRows.map((r) => ({ ...r })), roots: mockSkillRoots.map((r) => ({ ...r })) };
  },

  // ---------- ⭐ 模型选择（issue #619，假实现在 `lib/models/mock.ts`）----------
  //
  // ⚠️ 逻辑不写在 adapter 里 —— 同 Todo / 进程的理由：那份假实现要能被单测
  //    直接调用，而且要能按场景切（`?models=empty|offline|nogin|offcatalog`）。
  listModels: async (args) => {
    await maybeDelay();
    return modelsListMock(args?.force ?? false, MOCK_SIGNED_IN);
  },
  setAgentModel: async (args) => {
    await maybeDelay();
    return modelsSetMock(args);
  },

  // ---------- ⭐ 日志 ----------
  //
  // ⚠️ mock 里**没有文件**，所以这三条只保证「快通道不会炸」。
  //    真写盘只有慢通道能验 —— 这也是「mock 不是真后端」的典型。
  //    所以 mock 侧把日志打到 console（**开发期看得见就够了**）。
  logWrite: async (args) => {
    // ⚠️ **这里绝不能用 `console.error` / `console.warn`** ——
    //    它们会被 `logger` 重写成「转发到 logWrite」⇒ 死循环。
    //    用 `console.info`（不转发）或者直接不打。
    console.info(`[log:${args.level}]`, args.msg, args.fields ?? "");
  },
  logSessionId: async () => "mock-session",
  logDir: async () => "(mock 模式没有日志目录 —— 走 `npm run tauri dev` 才真写盘)",
};

// ---------- MCP 夹具 ----------

type MockMcpEntry = {
  config: McpServerConfig;
  status: "stopped" | "ready";
  /**
   * ⭐ **人的开关** —— 跟 `status` 是两条轴（真实现也一样）。
   *
   * ⚠️ 我第一版没这个字段、想用 `status` 表达「关掉了」——
   * 结果视图层 `enabled` 是写死 `true` 的，**点了开关不翻**，
   * 但工具数变成 0（因为 status 变了）。两边不一致 ⇒ 界面自相矛盾。
   *
   * 教训：**夹具的字段形状和语义都要跟真实现对齐**，
   * 不然快通道验出来的「对」是假的。
   */
  enabled: boolean;
  /**
   * ⭐ **能力面到底怎么了**（#1058 阶段 0.6）。
   *
   * 真实现里这是 Rust 算完传过来的（`CapabilityOutcome`）；夹具里只存一个
   * 「像是握手完发现的事」。不填 ⇒ 默认「取到了，N 个工具」。
   *
   * ⚠️ **快通道怎么看到「要登录」那一态**：装一个 HTTP server，
   * 地址里带 `oauth` 三个字母（见 `installMcpServer`）。
   * 没有真 OAuth 流程可跑，但这个**渲染分支**必须能在浏览器里看见 ——
   * 否则那段文案永远只有单测验过，没人见过它长什么样。
   */
  capability?: McpCapability | null;
  /** ⭐ 安装时从 registry 带来的图标 URL（写进 toml `icon` 的模拟） */
  icon?: string;
};

/** mock 的注册表（**只活在内存里**，刷新页面就没了 —— 夹具该有的样子）。 */
const mockMcpRegistry = new Map<string, MockMcpEntry>();

/**
 * 两个能力面夹具（#1058 阶段 0.6）—— 形状跟 Rust 的 `CapabilityOutcome` 逐字对齐。
 *
 * ⚠️ `MOCK_NEEDS_AUTH` 的 `loginEntry` 用的是真 RFC 9728 形状的地址，
 * 不是 `/login` 这种假路由 —— 因为界面要能看出「这是个陌生地址」而不是
 * 「这是个按钮」。
 */
const MOCK_NEEDS_AUTH: McpCapability = {
  fetched: false,
  needsAuth: true,
  declaresTools: true,
  loginEntry: "https://as.example.com/.well-known/oauth-protected-resource",
  error: "HTTP 401，需要登录",
};

/** 握手通了、真没工具（非错误）—— 对照用，证明两种零不一样 */
const MOCK_FETCHED_EMPTY: McpCapability = {
  fetched: true,
  needsAuth: false,
  declaresTools: false,
  loginEntry: null,
  error: null,
};

/* ══════════════════════════════════════════════════════════════════
 * 授权四态的夹具（#1058 阶段 3a-2）
 *
 * ## 为什么要场景参数，而不是让 mock 自己跑一遍流程
 *
 * 真流程要一个真 OAuth server（发现链 → DCR → 浏览器 → 回调），
 * 浏览器里跑不了。但**四态长什么样**必须能在屏幕上看见 ——
 * 否则那几段文案永远只有单测验过，没人见过它到底能不能点。
 *
 * `?auth=starting|pending|connected|denied|discovery` 直接指定 begin 之后停在哪。
 * 判据：**夹具不装成真流程**，它只摆出状态。
 * ══════════════════════════════════════════════════════════════════ */

/** mock 的票表 —— 只活在内存（刷新页面就没了，夹具该有的样子） */
const mockAuth = new Map<string, McpAuthState>();

/**
 * ⭐ 快通道里「授权在飞」的**起始时刻**（#1237 ⑤）。
 *
 * # 为什么需要它
 *
 * 以前 `mockAuthScenarioState()` 里那个 `expiresInSecs: 300` 是**写死的常量**：
 * 快通道里轮询十次都是 300，「剩余时间在减」这件事**一律看不出来**。
 * 不影响生产代码，但会让人（包括我自己）以为「倒计时这一格验过了」。
 *
 * 真实现里它是**读的时候现算**的（`contract.ts:643`："`expiresInSecs` 是**读的时候现算**的"）——
 * 这里跟着同一个口径，不另发明一套。
 *
 * ⚠️ 按 `server id` 分开记：两个 server 同时等回调时，起点不一样。
 */
const mockPendingSince = new Map<string, number>();

/**
 * 真实现里等回调的预算是 300 秒（`oauth::flow::CALLBACK_TIMEOUT`）。
 *
 * ⚠️ mock 跟着它，不自己编一个数 —— 快通道存在的理由就是“界面上的值跟真的一样”。
 */
const MOCK_PENDING_TTL_SECS = 300;

/**
 * 从起点算到今天还剩几秒 —— **纯函数**，好测（`mock-adapter.auth.test.ts`）。
 *
 * 两件容易写错的事：
 * - 结果**不能为负**（过了 300 秒界面该显「还 0 秒」，不是「还 -12 秒」）；
 * - 用 `Math.floor` 而不是 `round` —— 跟真实现同一个口径（剩余时间只该变小）。
 */
export function pendingSecsLeft(
  sinceMs: number,
  nowMs: number,
  ttlSecs: number = MOCK_PENDING_TTL_SECS,
): number {
  const elapsed = Math.floor((nowMs - sinceMs) / 1000);
  return Math.max(0, ttlSecs - elapsed);
}

/** 那个不会真的打开的授权地址（形状是真的：RFC 6749 §4.1.1 的授权端点） */
const MOCK_AUTH_URL =
  "https://as.example.com/authorize?response_type=code&client_id=mock-client" +
  "&redirect_uri=http%3A%2F%2F127.0.0.1%3A54321%2Fcallback&code_challenge=mock-challenge" +
  "&code_challenge_method=S256&state=mock-state&resource=https%3A%2F%2Fmcp.example.com";

/**
 * ⭐ **快通道夹具：一个「要登录」的 server**（`?seed=mcp-oauth`）。
 *
 * ## 为什么需要它
 *
 * mock 的已安装列表初始是空的 —— 要看「要登录」那个分支得先走一遍安装表单
 * （名字 / 地址 / 归属，好几次输入）。而**四态长什么样**是要反复看的东西
 * （改一次文案就要再看一遍）。
 *
 * ⚠️ 只在带了 seed 参数时才塞 —— 默认环境必须还是「什么都没装」，
 * 否则就变成「夹具改掉了默认场景」，那种假环境比没有更难查。
 */
if (
  typeof location !== "undefined" &&
  new URLSearchParams(location.search).get("seed") === "mcp-oauth"
) {
  mockMcpRegistry.set("oauth-demo", {
    config: {
      id: "oauth-demo",
      name: "OAuth 演示",
      transport: { kind: "http", url: "https://mcp.example.com/oauth", headers: [] },
    },
    // `ready` = 握手（initialize）通，只有 tools/list 回 401 —— 这正是真那一路
    status: "ready",
    enabled: true,
    capability: MOCK_NEEDS_AUTH,
  });
}

function mockAuthScenarioState(): McpAuthState {
  const s =
    typeof location === "undefined"
      ? "pending"
      : (new URLSearchParams(location.search).get("auth") ?? "pending");
  switch (s) {
    case "starting":
      return { state: "starting" };
    case "connected":
      return { state: "connected", expiresAt: Math.floor(Date.now() / 1000) + 3600 };
    case "denied":
      return {
        state: "failed",
        stage: "waiting",
        message: "你在浏览器里点了不同意（access_denied）",
        retryable: true,
      };
    case "discovery":
      return {
        state: "failed",
        stage: "discovery",
        message: "对方的受保护资源元数据不是合法 JSON",
        retryable: false,
      };
    default:
      return { state: "pending", authUrl: MOCK_AUTH_URL, expiresInSecs: 300 };
  }
}

/**
 * ⚠️ **mock 专用**：从 id 反推归属（`t1.gitea` → `t1`）。
 *
 * 真实现**不这么干** —— 它是拿 `<agent>.<文件名>` 跟每个 agent 目录去比
 * （`loader::find_config`），因为「id → 住在哪个文件」只有 `config_path` 一个出口。
 * 这里按第一个点切，是因为夹具里的 agent id 都是简单词。
 * **别把这段当规则抄走**：agent id 里合法地可以带点。
 */
const mockOwnerOf = (id: string): string | null => {
  const i = id.indexOf(".");
  return i > 0 ? id.slice(0, i) : null;
};

/** **mock 专用**：跟 Rust `config_path` 同一条规则拼出来的路径（表单/回执里显示） */
const mockTomlPath = (id: string): string => {
  const owner = mockOwnerOf(id);
  const short = owner ? id.slice(owner.length + 1) : id;
  return owner
    ? `~/.legion/profiles/${owner}/mcp/${short}.toml`
    : `~/.legion/mcp/${short}.toml`;
};

/**
 * 「哪个 agent 拥有哪些 MCP server」—— mock 版注册表。
 *
 * ⚠️ 跟真实现对齐的**关键语义**：注册 ≠ 生效。
 * 这里只记「拥有」，不代表工具已经能调（真实现是 turn 边界才装）。
 */
const mockRegistrations = new Map<string, Set<string>>();

/**
 * ⚠️ **工具名必须跟 `workbench/fixtures.ts` 对齐**——
 * 两处对不上，前端就会"找不到这个 ui 工具"（跟 `mockAgents` ↔ fixtures 的 id 同一条纪律）。
 */
const MOCK_UI_TOOL = "get-time";
const MOCK_UI_URI = "ui://mock/app.html";

/** 每个 server 的 ui 工具清单（⚠️ 跟真 server 的 `tools/list` 对齐） */
function mockToolsOf(_e: MockMcpEntry): McpServerView["tools"] {
  return [{ name: MOCK_UI_TOOL, description: "打开工作台（夹具）", uiResource: MOCK_UI_URI }];
}

function mockMcpView(e: MockMcpEntry): McpServerView {
  const ready = e.status === "ready";
  const uri = MOCK_UI_URI;
  /*
   * ⭐ 能力面（#1058 阶段 0.6）—— **在算 tools / cost 之前就要定下来**。
   *
   * ⚠️ 我第一版把它放在 `return` 里，`tools` / `cost` 还是旧的算法
   * ⇒ 快通道里「要登录」那一行**同时显示「要登录」和「6 tok」**，
   * 而真实现里那种情况 cost 是 `null`（不知道它要花多少）。
   * 这就是夹具和产品漂了：**快通道会给出一个真环境里不可能出现的组合**，
   * 而且在浏览器里看着挺像真的。判据：夹具的**派生关系**也要跟实现对齐，
   * 不只是字段名对齐。
   */
  const rawTools = ready ? mockToolsOf(e) : [];
  const capability: McpCapability | null = ready
    ? (e.capability ?? {
        fetched: true,
        needsAuth: false,
        declaresTools: rawTools.length > 0,
        loginEntry: null,
        error: null,
      })
    : null;
  // 没取到工具面 ⇒ 工具是空的，成本是「不知道」（真实现同一条判据）
  const fetched = capability?.fetched ?? false;
  const tools = fetched ? rawTools : [];
  return {
    id: e.config.id,
    name: e.config.name,
    /*
     * ⚠️ owner 不在这层造。
     *
     * 快通道的 `McpServerConfig`（`contract.ts`）**没有 owner 字段** ——
     * 它是「怎么连」的形状，不是「住谁家」。
     * 真实现那边 owner 跟 transport 是**两个轴**，这里不编一个假的出来：
     * 漏掉 = `undefined` = 公共，恰好就是快通道夹具的语义（不装给谁）。
     */
    enabled: e.enabled,
    status: e.status,
    tools,
    uiResources: fetched ? [{ uri, mime: "text/html;profile=mcp-app" }] : [],
    // ⭐ server 没自报 icons 时，真实现用 toml `icon` 兜底；夹具直接带同一形状
    icons: e.icon ? [{ src: e.icon }] : [],
    /*
     * ⭐ 成本照样算：用跟 Rust `McpCost::probe` **同一套估法**太重了，
     * 这里只要**形状对**（UI 才能验渲染），数字是假的。
     * 判据：形状错了接真数据那天要重写 UI；值错了没人看得出来。
     */
    cost: fetched ? mockCostOf(tools) : null,
    /*
     * ⭐ 能力面（#1058 阶段 0.6）。
     *
     * `ready` 才有 —— 没起的时候真实现给的是 `null`（不知道），
     * 夹具要跟着，否则快通道会验出一个真的环境里不存在的组合。
     */
    capability,
    /*
     * 快通道（`npm run dev`）里所有 server 都当作「有配置文件」——
     * 夹具里它们本来就是人加进来的。
     *
     * ⚠️ 真实现靠 `~/.legion/mcp/<id>.toml` 存不存在来判，
     * 界面行为（过滤掉内置的）在真机上才验得到。
     */
    configPresent: true,
    endpoint: "npx -y @mock/mcp-server",
  };
}

/**
 * mock 的成本 —— **只求形状对**（`McpCost` / `McpToolCost`）。
 *
 * ⚠️ 数字是**粗估**（英文 4 字符 / token），不跟 Rust 的 CJK 规则对齐 ——
 * 快通道不靠它做决策，只拿它验「UI 能不能把数字排版好」。
 */
function mockCostOf(tools: ToolDescriptor[]): McpCost {
  const perTool = tools.map((t) => {
    const descChars = (t.description ?? "").length;
    const schemaChars = t.inputSchema ? JSON.stringify(t.inputSchema).length : 0;
    return {
      name: t.name,
      nameTokensEst: Math.ceil(t.name.length / 4),
      descriptionTokensEst: Math.ceil(descChars / 4),
      schemaTokensEst: Math.ceil(schemaChars / 4),
      descriptionChars: descChars,
      schemaChars,
    };
  });
  return {
    // ⚠️ 不是三块相加 —— 真实实现按完整 payload 算（含 JSON 结构开销）。
    // 这里顺带加 15% 把那个差额**演出来**，免得 UI 真以为能直接相加。
    toolsTokensEst: Math.ceil(
      perTool.reduce(
        (n, t) => n + t.nameTokensEst + t.descriptionTokensEst + t.schemaTokensEst,
        0,
      ) * 1.15,
    ),
    perTool,
  };
}

/**
 * mock 的"界面 HTML" —— 一个**最小页面**，够验渲染 + 收发消息就行。
 *
 * ⚠️ 这里**故意不假装是真工作台**（不再指 3001 那个真 server）：
 * 快通道验的是 UI 逻辑，不是"真 server 长什么样" —— 那是慢通道的活。
 * 所以它只有：一个标题、一个按钮（调工具）、一个"说话"按钮（ui/message）。
 */
const MOCK_UI_HTML = (uri: string) => `<!doctype html>
<html><head><meta charset="utf-8"><title>Mock View</title>
<style>
  body{margin:0;font:14px/1.7 -apple-system,"PingFang SC",sans-serif;color:#dcdce3;background:#101015;padding:18px}
  h1{font-size:15px;margin:0 0 6px}
  code{color:#8fc6e0}
  button{margin:8px 8px 0 0;padding:6px 12px;border-radius:7px;border:1px solid #2c2c36;background:#181820;color:#dcdce3;cursor:pointer}
  button:hover{background:#1e1e28}
  .note{color:#6b6b75;font-size:12px;margin-top:12px}
</style></head>
<body>
  <h1>Mock 工作台</h1>
  <div>资源：<code>${uri}</code></div>
  <div>
    <button onclick="parent.postMessage({jsonrpc:'2.0',id:1,method:'tools/call',params:{name:'open',arguments:{}}},'*')">调一个工具</button>
    <button onclick="parent.postMessage({jsonrpc:'2.0',id:2,method:'ui/message',params:{role:'user',content:[{type:'text',text:'这是从 mock 工作台说的一句话'}]}},'*')">说一句话</button>
  </div>
  <div class="note">⚠️ 这是<b>夹具</b>，不是真 MCP App —— 真链路要走慢通道（真 Tauri + 真 server）。</div>
</body></html>`;

/**
 * 假平台工具列表（夹具 —— 每次一样）。
 *
 * ⚠️ 改这里时**同步改** `crates/legion-core/src/domain/toolset.rs`。
 */
/** mock 里"现在展示的文档"（模拟 Rust 侧的进程内状态）。 */
/**
 * 账户夹具（`?account=in|low|out` 切三态）。
 *
 * ⚠️ 只给**事实**：用量、上限、余额。三态由 `account/model.ts` 的 `quotaLevel` 推 ——
 * 这样"额度告急"在快通道里真的走了一遍那个纯函数，而不是夹具直接写死 `low`。
 */
// ── 充值夹具（#655）──────────────────────────────
//
// ⚠️ 这几个字段**必须跟真实 dgc 返回的一致**（2026-11-18 对 dev 服实测）：
//
//   GET /v1/payment/plans →
//   [{"code","name","credits","amount_cents","amount_yuan","unit_price_yuan"}]
//
// 这是 #656 的教训：mock 手写 camelCase 掩盖了真实现是 snake_case，
// 害得 CI 全绿但真环境字段全 undefined。**夹具不是想象，是实测的副本。**

/**
 * 档位 —— ⚠️ **这是副本，权威在 dgc**：`services/payment/plans.py` 的 `PLANS`。
 *
 * | code | 名称 | 积分 | 售价 |
 * |---|---|---|---|
 * | `starter-mini` | 尝鲜包 | 50 | ¥5 | （首充档，煊 2026-11-24 确认：**公开的，不是 hidden**）|
 * | `starter` | 体验包 | 500 | ¥50 |
 * | `standard` | 标准包 | 1,000 | ¥100 |
 * | `pro` | 专业包 | 3,000 | ¥300 |
 *
 * ## ⚠️ 为什么只有 4 档，`sandbox` 不在这里
 *
 * `/plans` 返回的是 dgc `public_plans()` —— **过滤掉 `hidden` 的**。
 * `sandbox`（¥1 联调档）是唯一 hidden 的那个，所以它不该出现在这里。
 *
 * ⚠️ 隐藏 ≠ 禁用（知道 code 仍能下单），所以**别把这条当成安全边界**。
 *
 * ## ⚠️ 上一版少了 `starter-mini`，而且注释把它记反了
 *
 * 上一版是 3 档，注释写「实测 dev 服 2026-11-18，三档」—— 但那天的实测
 * 打的是一个**没重启的 dev 服**：dgc 侧 `starter-mini` 是 11-18 16:25 提交的
 * （`be63d85`「新增 starter-mini 尝鲜包 ¥5/50 积分（4 档公开）」），
 * 而这张表是 11-18 16:44 写的 —— **只差 19 分钟，但看的是旧进程**。
 *
 * 我在 #814 里还把它写成「含 hidden 的 `starter-mini`」 —— 也错了，
 * hidden 的是 `sandbox`。两处都在 2026-11-24 更正。
 *
 * ⇒ **判据：测「服务端有什么」不能只信一次 curl 的结果，还要问「这个进程跑的是哪个 commit」。**
 *    同族：#656（mock 手写 camelCase 掩盖真实现是 snake_case）。
 */
const MOCK_PAYMENT_PLANS: import("../account/payment").PaymentPlan[] = [
  { code: "starter-mini", name: "尝鲜包", credits: 50, amountCents: 500, amountYuan: "¥5", unitPriceYuan: "¥0.10" },
  { code: "starter", name: "体验包", credits: 500, amountCents: 5000, amountYuan: "¥50", unitPriceYuan: "¥0.10" },
  { code: "standard", name: "标准包", credits: 1000, amountCents: 10000, amountYuan: "¥100", unitPriceYuan: "¥0.10" },
  { code: "pro", name: "专业包", credits: 3000, amountCents: 30000, amountYuan: "¥300", unitPriceYuan: "¥0.10" },
];

const MOCK_PAY_ORDER_NO = "PO20261118160000FAKECHANNEL01";

/** 快通道当前的订单（`createPaymentOrder` 写它，`paymentOrder` 读它）。 */
let mockPayOrder: import("../account/payment").PaymentOrder | null = null;
/** 查单次数 —— 默认模式用它模拟「付款需要时间」。 */
let mockPayPolls = 0;

/**
 * 快通道的支付场景，由 URL 参数 `?pay=` 决定。
 *
 * 判据：**每个失败态都必须有办法造出来**。
 * 造不出来的失败态 = 从没被看过 = 上线后第一次出现。
 */
function mockPayMode(): string {
  if (typeof globalThis.location === "undefined") return "";
  return new URLSearchParams(globalThis.location.search).get("pay") ?? "";
}

const MOCK_ACCOUNT: import("../account/model").AccountInfo = (() => {
  const mode =
    typeof globalThis.location !== "undefined"
      ? new URLSearchParams(globalThis.location.search).get("account")
      : null;

  if (mode === "out") {
    return {
      signedIn: false,
      name: null,
      email: null,
      provider: null,
      balance: null,
      usedToday: null,
      usedThisMonth: null,
      monthlyQuota: null,
      deviceCount: null,
    };
  }

  // ⭐ 宣传片夹具（`?promo=1`）：已登录的演示账户（见 `promo-fixture.ts` 的 `PROMO_ACCOUNT`）
  if (promoActive()) return { ...PROMO_ACCOUNT };

  const low = mode === "low";
  return {
    signedIn: true,
    name: "煊",
    email: "xuan@tachikoma.local",
    provider: "GitHub",
    balance: low ? 320 : 12480,
    usedToday: low ? 480 : 1240,
    usedThisMonth: low ? 4680 : 2520,
    monthlyQuota: 5000,
    deviceCount: 3,
  };
})();

/**
 * 快通道的登录态 —— **故意是模块级可变的**。
 *
 * ⚠️ 为什么不写死 `false`：`authLogin` 成功之后 `authState` 必须能读到「已登录」，
 *    否则「登录完刷新又变未登录」的 bug 在快通道里永远复现不出来。
 *
 * ⚠️ 为什么不用 sessionStorage：跟真后端对齐 —— 登录态是**设备级凭据**，
 *    窗口关掉就该没有（`dgc_account.rs` 模块头那条判据）。
 *    模块级变量随窗口生命周期，语义一致。
 */
let MOCK_SIGNED_IN = false;
let MOCK_IDENTIFIER: string | null = null;

/**
 * ⚠️ 快通道专用 seed：`?signedIn=1` 模拟**冷启动时磁盘里已有凭证**（煊 2026-12-09）。
 *
 * 为什么要它：登录态的模块变量活不过 reload，而「启动已登录」恰恰要在**页面刚加载**时
 * 就看到 `authState()` 返回 signedIn=true —— 没有这个 seed，快通道里永远造不出这个场景，
 * 只能走一遍登录（那是另一条路径，验不到 Root 的启动 effect）。
 *
 * 语义自洽：它设的是**本次窗口启动的初始状态**，不写 sessionStorage、不跨窗口持久 ——
 * 跟「窗口关掉就没了」那条判据不冲突（见上面 MOCK_SIGNED_IN 的注释）。
 * release 构建不走 mock adapter，这个 URL 参数在生产里无效。
 */
if (typeof location !== "undefined" && new URLSearchParams(location.search).get("signedIn") === "1") {
  MOCK_SIGNED_IN = true;
  MOCK_IDENTIFIER = "paxc@legion.local";
}

// ⭐ 宣传片夹具（`?promo=1`）—— **冷启动就是已登录**。
//
// 不带这一条的话左下角那条永远写着「未登录」（`MOCK_SIGNED_IN` 的初值是 false）——
// 对外演示里「未登录」那三个字比假名字更抢眼。
// 同上：release 不走 mock adapter，这个 URL 参数在生产里无效。
if (promoActive()) {
  MOCK_SIGNED_IN = true;
  MOCK_IDENTIFIER = PROMO_ACCOUNT.email;
}


/**
 * ⚠️ **跟 core 的 `urlencode` 同口径**（`local_server/mod.rs`）—— 保留斜杠。
 *
 * 不能用 `encodeURIComponent`：它把 `/` 编成 `%2F`，而 core 白名单里有 `/`。
 * 两种编码**功能上都对**（server 解出来一样），但 #914 的验收判据是
 * 「这个按钮打开的 URL 与 core 给的**逐字相等**」—— 差一个 `%2F` 就不等。
 *
 * 白名单照抄 core：`A-Z a-z 0-9 - _ . ~ /`，其余 `%XX`（**大写十六进制**）。
 */
function docUrlEncode(path: string): string {
  let out = "";
  for (const ch of path) {
    if (/[A-Za-z0-9\-_.~/]/.test(ch)) out += ch;
    else {
      // ⚠️ `Buffer` 不在浏览器里 —— `TextEncoder` 才是两边都有的（UTF-8 字节）
      for (const b of new TextEncoder().encode(ch)) {
        out += "%" + b.toString(16).toUpperCase().padStart(2, "0");
      }
    }
  }
  return out;
}

/**
 * 快通道的「一张真图片」——96×60、棋盘 + 对角亮带（#918 第 3 步）。
 *
 * ⚠️ 换成纯色 / 1×1 就等于没验：看不出它到底渲染了没有、有没有被拉伸。
 */
const MOCK_PNG: Uint8Array = Uint8Array.from(
  atob(
    "iVBORw0KGgoAAAANSUhEUgAAAGAAAAA8CAIAAAAWtijjAAABdklEQVR42u2Zuw3DMAxEb86MmCFSp8kGGcJFipQxoM4xLOpHkTwBrGzLFJ6tB+GE2/N+qMfrvdf2+Z5WuvtfUZ/HP6DEaAG6ApRqAcoAOmVEB2i/d83ogIkRUCohJl5AQkbUgISYuACdXi2yUuylh4sBS94ZQEveIkDk8oZ8AKe8UTSgghEXoNSgCBMjIOFWIAiglhcxyBvtDWLLG10aBJY3OjYIKW90bxBM3hjRQMKIGlB1JMAFKEZsAoXGruUNtQk5lTc0J+RR3tCfkC95Y8oXcyRvTPylXWTemL7mjWfesCBFy7EJ7GzMbMobpnauBuUNg4mfKXnDbCRqRN6wnBlbkDfsh+pzM2+4OHWYmHnD0bHMlNgEm7eDPWV5+wOkLG+XgDTl7RiQjrx9A1KQdwRAQzPvOIAGZd6hAI2ITeAXhI68YwLqKO/IgLrIOz6gRnlTAGqRNxGgOkZcgCoyb0ZARbEJwoNolDc1IAmmBSjDaAHKyPsHO3MnbJiee9gAAAAASUVORK5CYII=",
  ),
  /*
   * ⚠️ **第二个参数不能省**。`Uint8Array.from("iVBOR…")` 会把字符串当 iterable，
   * 每个元素是一个**字符**，`ToNumber('i')` = NaN → 0 —— 得到一串全 0 的字节，
   * 而 `<img>` 拿到它会静默裂图（`naturalWidth` = 0，**不报错**）。
   * 2026-11-25 真机验的时候就是这么裂的（截图里只剩 alt 文本）。
   */
  (c) => c.charCodeAt(0),
);

/** 快通道的「一份真文本」——带缩进/制表符，验 `<pre>` 的换行与等宽。 */
const MOCK_DOC_TXT = [
  "2026-11-25 09:12:01  INFO   构建开始",
  "2026-11-25 09:12:03  WARN   target 目录复用了别的 worktree",
  "2026-11-25 09:12:44  ERROR  测试夹具目录撞名：/tmp/legion-test-1699",
  "\t制表符\t也要\t能对齐",
  "2026-11-25 09:13:02  INFO   完成",
].join("\n");

let MOCK_CURRENT: import("./contract").ShowResult | null = null;

/**
 * #1468：快通道的「最近打开」历史（进程内，重启就没——真环境是 SQLite）。
 * 判据跟 core 一致：同 (agent, path) 去重顶最新，倒序，留最近 30 条。
 */
/**
 * 快通道的「最近打开」种子（1468 号设计稿回改用）—— 覆盖稿子里那四档
 * 彩色图标（pdf/md/img/xls）和不同 agent 的 workspace 路径，让快通道一打开
 * 就能看到完整列表，不用先手动开四份文件。路径形状跟真环境一致
 * （`workspace/<agent>/…`），色点 agent 名和相对目录都靠它解析。
 * 时间用相对 now，进门就是「多久前」的真实观感。
 */
const MOCK_DOC_HISTORY: import("./contract").DocHistoryEntry[] = [
  { path: "~/.legion/workspace/adai/out/Q4 产品路线图.pdf", kind: "pdf", openedAt: Date.now() - 12 * 60_000 },
  // 2026-12-16：交付产物里的音视频两档（快通道也能点开看）
  { path: "~/.legion/workspace/adai/out/演示录屏.mp4", kind: "video", openedAt: Date.now() - 20 * 60_000 },
  { path: "~/.legion/workspace/adai/out/语音交付.wav", kind: "audio", openedAt: Date.now() - 32 * 60_000 },
  { path: "~/.legion/workspace/t3/docs/browser-cast 评审.md", kind: "markdown", openedAt: Date.now() - 62 * 60_000 },
  { path: "~/.legion/workspace/t1/shots/UI 三稿对比.png", kind: "image", openedAt: Date.now() - 26 * 60 * 60_000 },
  { path: "~/.legion/workspace/t4/data/渠道数据 Q3.xlsx", kind: "xlsx", openedAt: Date.now() - 3 * 24 * 60 * 60_000 },
  { path: "~/.legion/workspace/adai/notes/standup 11-28.md", kind: "markdown", openedAt: Date.now() - 13 * 24 * 60 * 60_000 },
];

/**
 * 快通道认的代码后缀 —— **第四份后缀清单**（Rust `CODE_EXTS` 才是真相）。
 *
 * ⚠️ 这里只需要「像不像代码」，不需要跟 Rust 那份一格不差：漂了的代价是
 * 快通道把某个新后缀算成 `unsupported`（**看得见**，不是静默错）。
 * 真正的对账在 `viewer-registry.test.ts`（id 集合），后缀集合对账不了。
 */
const MOCK_CODE_EXT =
  /\.(rs|go|py|java|kt|kts|swift|c|h|cc|cpp|cxx|hpp|hxx|cs|rb|php|lua|dart|scala|m|mm|sh|bash|zsh|fish|ps1|ts|tsx|mts|cts|js|jsx|mjs|cjs|svelte|vue|css|scss|less|sql|json|jsonc|json5|toml|yaml|yml|ini|conf|cfg|xml|plist|diff|patch)$/i;

/**
 * 快通道的「代码文件」样本 —— 故意掺齐 keyword / string / number / comment / type，
 * 一眼能看出着色到底有没有生效（一眼全是黑白的就能定罪）。
 */
const MOCK_DOC_CODE = [
  "//! 快通道样例：这份文件是假的，但长得像真的",
  "//! 高亮没生效的话，这一行会是纯黑/纯白",
  "",
  "use std::collections::HashMap;",
  "",
  "/// 数一数每个字符出现几次",
  "pub fn count(text: &str) -> HashMap<char, usize> {",
  "    let mut out: HashMap<char, usize> = HashMap::new();",
  "    for ch in text.chars() {",
  "        *out.entry(ch).or_insert(0) += 1; // 行尾注释",
  "    }",
  "    out",
  "}",
  "",
  "#[cfg(test)]",
  "mod tests {",
  "    use super::*;",
  "",
  "    #[test]",
  "    fn counts_chars() {",
  "        assert_eq!(count(\"aab\").get(&'a'), Some(&2));",
  "    }",
  "}",
].join("\n");

/**
 * 快通道的「后缀 → viewer id」。
 *
 * ⚠️⚠️ **这是前端的第三份后缀判据**（Rust `viewers::TABLE` 是唯一真相）。
 * 重复是快通道的代价：这里没有后端可问，只能自己算。
 * 已知盲区：`viewer-registry.test.ts` 只对账 **id 集合**，对账不了**后缀集合** ——
 * 往 Rust 的 `TEXT_EXTS` 加个 `.rst`，这里不会红（只会算成 `unsupported`）。
 * ⇒ 加后缀时记得问一句「快通道要不要跟」。
 *
 * ⚠️ 抽成一个函数而不是让 `docInfo` / `showDoc` 各写一遍：两份判据迟早不一致，
 * 而不一致的表现是「同一个文件在信息面板和展示结果里归到两档」。
 */
function mockViewerIdOf(path: string): ViewerId {
  return /\.pdf$/i.test(path)
    ? "pdf"
    : /\.docx$/i.test(path)
      ? "docx"
      : /\.pptx$/i.test(path)
        ? "pptx"
        : /\.xlsx$/i.test(path)
          ? "xlsx"
          : /\.glb$/i.test(path)
            ? "model"
            : /\.(md|markdown)$/i.test(path)
      ? "markdown"
      : /\.(html|htm)$/i.test(path)
        ? "sandboxedHtml"
        : /\.(png|jpe?g|gif|webp|bmp|svg|avif|heic|ico)$/i.test(path)
          ? "image"
          : /\.(mp4|m4v|webm|ogv)$/i.test(path)
            ? "video"
            : /\.(mp3|m4a|aac|wav|flac|ogg|oga|opus)$/i.test(path)
              ? "audio"
              : /\.(txt|text|log|csv|tsv)$/i.test(path)
                ? "plainText"
                : MOCK_CODE_EXT.test(path)
                  ? "code"
                  : "unsupported";
}

export const MOCK_PLATFORM_TOOLS: ToolDescriptor[] = [
  {
    name: "legion_account",
    description:
      "读取当前用户的账户信息：积分余额 / 今日已用 / 本月已用 / 额度上限。空参数=读当前值（只读；登录/退出/充值都不是工具）。",
  },
  {
    name: "legion_show",
    description:
      "把一份文档展示给用户看（PDF / markdown / HTML 报告），并读写上面的标注。不带参数=读回当前展示的文档与标注。",
  },
  /*
   * ⚠️ 下面三条是 2026-11-12 补的（#410 第 3 节）。
   *
   * 原来 mock 只有 12 条（缺 vision / audit / audit_detail）—— 而真环境是 15 条。
   * 2026-11-20 加 `legion_audit_dump` 后是 16 条；2026-11-21 加 `legion_chat_dump`（#755）后 17 条。
   * 快通道跟真环境**条数不一样**时，「设置页少了两行」会被当成 bug 去查实现。
   * 判据：mock 保证**名字和参数集合**对得上（那是 UI 真正消费的），
   *       description 给摘要（完整说明书只有 Rust 那一处）。
   */
  {
    name: "legion_vision",
    description: "看本地图片（截图 / UI 稿 / 图表 / 照片）。给文件路径，不是 URL。",
  },
  {
    name: "legion_audit",
    description: "查你自己干过什么（工具调用流水：读了哪些文件、跑了哪些命令）。",
  },
  {
    name: "legion_audit_detail",
    description: "看某一次工具调用的完整记录（原始参数全文，一个字都不截）。",
  },
  {
    name: "legion_audit_dump",
    description: "把一整天的工具调用连结果全文落成一个文件，只回路径（内容不进上下文）。",
    inputSchema: {
      type: "object",
      properties: {
        date: { type: "string" },
      },
    },
  },
  {
    name: "legion_chat_dump",
    description: "把一整天的聊天记录落成一个文件，只回路径（工具正文只给 audit seq 指针）。",
    inputSchema: {
      type: "object",
      properties: {
        date: { type: "string" },
      },
    },
  },

  // ══════════ todo（8 个）══════════
  //
  // ⚠️ 这里的 description 跟 Rust（`domain/todo_tools.rs`）**故意不是逐字相同**：
  // 完整版有几十行 markdown，抄进 mock 只会变成第二个会漂的真相。
  //
  // ⇒ mock 只保证**名字和参数集合**对得上（那是 UI 真正消费的部分），
  //   description 给一句摘要。**完整说明书只有 Rust 那一处**（单一事实源）。
  //
  // ⚠️ 但**名字一个都不能少** —— 少了 SettingsPanel 就看不到那条工具，
  //   而快通道里"看不到"会被当成 bug 去查实现。
  {
    name: "legion_todo_list",
    description: "读取待办条目（原始查询，不预置「我的」逻辑）。空参=全部。",
    inputSchema: {
      type: "object",
      properties: {
        listId: { type: "string" },
        assignee: { type: "string" },
        assigned: { type: "boolean" },
        starred: { type: "boolean" },
        hasDue: { type: "boolean" },
        includeDone: { type: "boolean" },
        limit: { type: "integer" },
      },
    },
  },
  {
    name: "legion_todo_my",
    description: "读取派给我、还没做完的待办。",
    inputSchema: {
      type: "object",
      properties: { includeDone: { type: "boolean" } },
    },
  },
  {
    name: "legion_todo_status",
    description: "看 todo 模块的全貌（只回计数，不受 limit 约束）。",
    inputSchema: {
      type: "object",
      properties: { scope: { type: "string", enum: ["all", "mine"] } },
    },
  },
  {
    name: "legion_todo_groups",
    description: "看目录结构：有哪些分组、每个分组下有哪些列表、哪些列表没有分组。",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "legion_todo_add",
    description: "新建一条待办。",
    inputSchema: {
      type: "object",
      properties: {
        content: { type: "string" },
        listId: { type: "string" },
        note: { type: "string" },
        tags: { type: "array", items: { type: "string" } },
        assignee: { type: "string" },
        dueAt: { type: "string" },
      },
      required: ["content"],
    },
  },
  {
    name: "legion_todo_update",
    // ⚠️ **单一真相在 Rust 那一侧**：`crates/legion-core/src/domain/todo_tools.rs`。
    //    这里只是快通道的夹具，但它写的"什么值合法"会直接显示在
    //    设置→平台工具 的卡片上 —— 两边不一致就是对使用者的假消息。
    //    `status` 枚举里**没有** `cancelled`：收起只能走 legion_todo_delete。
    description:
      "修改一条待办。⚠️ 清空某字段要传空字符串，不是 null。收起走 delete，认领走 claim。",
    inputSchema: {
      type: "object",
      properties: {
        id: { type: "string" },
        content: { type: "string" },
        status: { type: "string", enum: ["pending", "doing", "done"] },
        assignee: { type: "string" },
        dueAt: { type: "string" },
        tags: { type: "array", items: { type: "string" } },
        starred: { type: "boolean" },
      },
      required: ["id"],
    },
  },
  {
    name: "legion_todo_note",
    description: "给一条待办追加笔记（只能增，不能改也不能删）。",
    inputSchema: {
      type: "object",
      properties: { id: { type: "string" }, body: { type: "string" } },
      required: ["id", "body"],
    },
  },
  {
    name: "legion_todo_claim",
    description: "认领一条待办（归属设成我 + 状态设 doing，两个一起改）。",
    inputSchema: {
      type: "object",
      properties: { id: { type: "string" }, note: { type: "string" } },
      required: ["id"],
    },
  },
  {
    name: "legion_todo_delete",
    description: "把一条待办收起来（软删，数据还在、能改回来；只能收自己的）。",
    inputSchema: {
      type: "object",
      properties: { id: { type: "string" } },
      required: ["id"],
    },
  },
];

/**
 * 假 agent 列表（夹具，不是模拟器：每次返回一样）。
 *
 * ⚠️ 这里的 id 与 `$lib/workbench/fixtures` 的 agent id **必须一致** ——
 * 因为消息是按 agent id 取的。两处对不上，切 agent 就会拿到空历史。
 */
export const mockAgents: Agent[] = promoActive()
  ? promoAgents()
  : [
  {
    id: "adai",
    name: "阿呆",
    avatar: "呆",
    preview: "v6 稿我出好了，你看看",
    online: true,
    openTabs: ["wb-media", "wb-web"],
  },
  {
    id: "er",
    name: "er",
    avatar: "er",
    preview: "那个越界 bug 修完了",
    openTabs: ["wb-web"],
  },
  // ⚠️ 删掉的第三条「小月 / yue」（2026-10-25 阿呆对齐 fixtures）：
  //    磁盘 `~/.legion/profiles/` 上根本没有这个 profile，而 `workbench/fixtures.ts`
  //    早在 10-24 就删了它 —— 只有这里漏删 ⇒ 设置里的伙伴列表和左栏列表**对不上**。
  //    ⭐ 判据：**界面绝不编数据**。显示一个磁盘上不存在的伙伴，比显示空列表糟得多。
];

/** mock 的 profiles 根目录 —— 只用于拼 `home`，界面**不显示**它（技术细节不上 UI） */
const MOCK_PROFILES_ROOT = "~/.legion/profiles";

/**
 * ⭐ mock 的「磁盘」—— `listAgents` 返回的就是它，`createAgent` 往它里面 push。
 *
 * ⚠️ 形状是 `DiscoveredAgent`（= 扫描到的事实），**不是 `Agent`**（= 列表要显示的行）。
 * 两者不是一回事：前者是「找到的那个人」，后者还要拼 preview / workbench。
 *
 * ⚠️ **老 profile 故意不带 `personality`** —— 用来验「未设定时显示『未设定』，
 * 而不是编一组默认标签」这条。改这里时别手贱给它们补上。
 */
/**
 * 快通道的样例头像 —— **两个形状 + 两个颜色**，好让「不同 agent 长得不一样」可见。
 *
 * ⚠️ 这里是 **mock 夹具**，不是产品默认值。
 *    真环境里 `avatar: None` ⇒ 退回首字母（平台不替 agent 决定长相）。
 *    快通道给样例行是为了能看见渲染效果，否则这个功能在 dev 下永远看不到。
 */
const MOCK_AVATARS: Record<string, AvatarSpec> = {
  adai: {
    id: "mug",
    path: "M26 30 H74 V62 C74 74 66 80 50 80 C34 80 26 74 26 62 Z M74 38 C86 38 90 44 90 50 C90 56 86 62 74 62",
    eyes: { x: 50, y: 46, spacing: 15, scale: 1 },
    color: "#ff6a1a",
  },
  er: {
    id: "chat",
    path: "M18 26 H82 C88 26 90 30 90 36 V60 C90 66 88 70 82 70 H48 L32 82 V70 H18 C12 70 10 66 10 60 V36 C10 30 12 26 18 26 Z",
    eyes: { x: 50, y: 46, spacing: 15, scale: 1 },
    color: "#4b8bff",
  },
};

const mockDiscovered: DiscoveredAgent[] = promoActive()
  ? promoDiscovered()
  : mockAgents.map((a, i) => ({
  id: a.id,
  name: a.name,
  home: `${MOCK_PROFILES_ROOT}/${a.id}`,
  // 第二个（er）故意带个性，第一个（adai）故意不带 —— 两种状态都能在快通道看到
  //
  // ⚠️ 2026-11-21（#772）：这里原来写的是 `custom: "较真"` —— 那个字段早就改成
  // `tags: string[]` 了，于是这句话**静默失效**：详情区的「评价」永远是空的，
  // 「两种状态都能看到」这个本意一直没成立。
  // 教训：mock 里的对象字面量过 `map` 展开后**不做多余属性检查**，拼错字段名不报错。
  ...(i === 1
    ? {
        nickname: "er",
        personality: {
          expressiveness: "terse" as const,
          thinking: "rigorous" as const,
          tags: ["较真", "记性好"],
        },
      }
    : {}),
  // ⭐ 备注标签（2026-12-14）：第一个带、第二个不带 —— 左栏「显示 / 不显示」两态都能在快通道看到
  ...(i === 0 ? { note: "负责支付与退款" } : {}),
  // ⭐ 样例头像（见 MOCK_AVATARS 的说明）
  ...(MOCK_AVATARS[a.id] ? { avatar: MOCK_AVATARS[a.id] } : {}),
}));

/** 软禁用（#1523）：快通道里「已移除」的 agent —— deleteAgent 挪进来，restoreAgent 请回去。 */
const mockDisabled: DiscoveredAgent[] = [];

/**
 * ⭐ **把 `mockConfig.chief` 算成三态 `OrgView`**（#1111）。
 *
 * ## ⚠️ 这里"算三态"跟真后端是**同一份判据**（两个事实源对一遍）
 *
 * ```text
 * mockConfig.chief === null            → vacant
 * mockDiscovered 里找得到            → chief
 * 写了个名单里没有的          → stale
 * ```
 *
 * ⚠️ 但**判定代码不是同一份**（一个 TS 一个 Rust）—— 这是 mock 的已知代价。
 * 能接受的前提：两边判据简单到不可能漂移（就上面三行）。
 * 哪天后端加第四态，这里必须同步 —— 否则快通道会演一个现实里不存在的形状。
 */
function mockOrgView(): OrgView {
  const id = mockConfig.chief;
  const chief: ChiefView =
    id === null
      ? { kind: "vacant" }
      : mockDiscovered.some((a) => a.id === id)
        ? { kind: "chief", id }
        : { kind: "stale", id };

  return { chief, path: "~/.legion/org.toml" };
}

/**
 * 把「刚改过的模型偏好」拼回 agent 夹具（#619）。
 *
 * ⚠️ 为什么要拼而不是直接写进 `mockDiscovered`：
 * 真后端的 `listAgents` 是**扫盘读**的，改完再读就是新值。
 * mock 里“盘”是 `lib/models/mock.ts` 的 `prefs` —— 这里只是把它们合起来，
 * 让「改完模型 → 刷新列表 → 还是新值」这条在快通道里**真的能验**。
 *
 * ⚠️ 只拼**非空**字段：`ModelPrefs` 里 `null` 的意思是「没配」，
 * 写进 `DiscoveredAgent` 会变成 `model: null`（类型上也不允许，因为
 * Rust 侧 `skip_serializing_if = "Option::is_none"` 根本不发这个键）。
 */
function withModelPrefs(a: DiscoveredAgent): DiscoveredAgent {
  const p = modelsPrefsOfAgent(a.id);
  if (!p) return { ...a };
  return {
    ...a,
    ...(p.model ? { model: p.model } : {}),
    ...(p.provider ? { provider: p.provider } : {}),
    ...(p.effort ? { effort: p.effort } : {}),
  };
}

/**
 * 假聊天记录 —— **存储形状**（跟库里一样），不是渲染形状。
 *
 * ⚠️ 2026-10-27 改：以前这里是 `ChatMessage[]`（渲染形状），
 * 那是**旧契约的产物**（当时 `agentGetMessages` 直接吐渲染形状）。
 * 现在真实现从库里读的是「扁平的 role 消息序列」，
 * 如果 mock 还给渲染形状，**快通道验的就不是真链路**。
 *
 * ⇒ mock 也走存储形状，让 `history.ts` 真的被跑到。
 *
 * ⚠️ 这些夹具覆盖了渲染的几处要害，别随手简化：
 * - `adai` 第 1 轮有 **2 个 iter**（第二次带工具调用）→ 验时间线多圆点
 * - 工具结果靠 `toolCallId` 配回 → 验配对（不按 name）
 * - `er` 最后一轮**只有 user 没有 assistant** → 验「问了没答」不产出空 turn
 */
export const mockTurns: Record<string, StoredTurn[]> = promoActive()
  ? promoTurns()
  : {
  adai: [
    {
      id: "adai#1",
      agentId: "adai",
      startedAt: "2026-10-26T09:12:00Z",
      // ⚠️ 覆盖「超过 1 分钟」档：验证 `X分Y秒` 格式
      elapsedMs: 154000,
      cursor: 1,
      messages: [
        { role: "user", content: "legion 的三栏骨架搭好了吗？", parts: [], toolCalls: [] },
        {
          role: "assistant",
          content: "搭好了，四栏：图标栏 / 会话列表 / 会话主区 / 右栏工作台。",
          parts: [],
          toolCalls: [],
        },
        {
          role: "assistant",
          content: "顺手验证了一下工作台的 iframe 隔离：",
          parts: [],
          toolCalls: [
            {
              id: "call_fixture_1",
              name: "inspect_iframe",
              arguments: '{"selector":"iframe"}',
            },
          ],
        },
        {
          role: "tool",
          content: 'sandbox="allow-forms allow-popups … allow-scripts"',
          parts: [],
          toolCalls: [],
          toolCallId: "call_fixture_1",
        },
      ],
    },
    {
      id: "adai#2",
      agentId: "adai",
      startedAt: "2026-10-26T21:40:00Z",
      // ⚠️ 覆盖「< 1 秒」档：验证不显示成「0秒」，而是 `820ms`
      elapsedMs: 820,
      cursor: 2,
      messages: [
        { role: "user", content: "搞定了，我们今天收工。", parts: [], toolCalls: [] },
        { role: "assistant", content: "收工，晚安 煊", parts: [], toolCalls: [] },
      ],
    },
  ],
  er: [
    {
      id: "er#1",
      agentId: "er",
      startedAt: "2026-10-25T14:00:00Z",
      cursor: 3,
      messages: [
        { role: "user", content: "上次说的那个方案，你看了吗？", parts: [], toolCalls: [] },
        {
          role: "assistant",
          content: "看了。我倾向先做只读那部分，写操作等权限模型定了再说。",
          parts: [],
          toolCalls: [],
        },
      ],
    },
    {
      id: "er#2",
      agentId: "er",
      startedAt: "2026-10-25T14:03:00Z",
      cursor: 4,
      messages: [{ role: "user", content: "行，那就这么定。", parts: [], toolCalls: [] }],
    },
    /**
     * ⭐ #1326 的**活样本**：md 结构块（任务列表 / callout / 语言标签 / 表格溢出）。
     *
     * ⚠️ 这条的**唯一用途**是快通道里用肉眼看四块长得对不对 ——
     *    测试验的是 HTML 形状（`render-bubble.test.ts` 的 #1326 那三组），
     *    **验不了「在一堆字里能不能扫到」**。
     *
     *    所以它必须长得像**一条真消息**，而不是四段样板：
     *    混合的 todo（有勾的有没勾的、还有一项根本不是 todo）、
     *    五种 callout 连着排、宽表窄表各一。
     *    只有排在一起，才看得出「重要」和「警告」到底分不分得开。
     *
     * ⚠️⚠️ **下面那条「宽表」必须真的宽**（2026-12-07 换过一次）。
     *
     *    它原来的样子是 5 列短内容，在 438px 的容器里**实测只要 436px** ——
     *    根本装得下，于是「宽表不滚」那个 bug 在这条夹具里**永远看不出来**。
     *    这就是判据的盲区：标本比病例温和，病就藏起来了。
     *    现在锁的是 7 列 + 长单元格，真宽（CDP 实测 table 1241px / 容器 438px）。
     *    ⚠️ 以后谁想「简化一下文案」而把列写短，这条样本就又废了 ——
     *    `mock-wide-table.test.ts` 盯着它的列数和单元格长度。
     */
    {
      id: "er#3",
      agentId: "er",
      startedAt: "2026-10-25T14:08:00Z",
      cursor: 6,
      messages: [
        {
          role: "assistant",
          content: [
            "清完了，报账：",
            "",
            "- [x] 摘掉了 #451 的 worktree",
            "- [x] 两个未跟踪文件按 manifest 删了",
            "- [x] 主仓 node_modules 464 条目不变",
            "- [ ] 等 CI 结果",
            "- 顺带：文档闸门还没动",
            "",
            "> [!NOTE]",
            "> 这条消息里的代码块可以点右上角复制。",
            "",
            "> [!TIP]",
            "> 长消息里搜「结论」能直接跳到结尾。",
            "",
            "> [!IMPORTANT]",
            "> 合并前必须看到 `ci / cargo test` 是绿的。",
            "",
            "> [!WARNING]",
            "> 没跑 `check:tokens` 就上线，白名单会全误报。",
            "",
            "> [!CAUTION]",
            "> 这条命令会删掉未备份的 worktree，先验 sha256。",
            "",
            "> [!Info]",
            "> 这条是手滑写错的类型名（小写 i），应该退回普通引用，内容不丢。",
            "",
            "有语言的块：",
            "",
            "```ts",
            "export function codeWrap(inner: string) {",
            "  return `<div class=\"md-code\">${inner}</div>`;",
            "}",
            "```",
            "",
            "裸块（没写语言，不该有语言标签）：",
            "",
            "```",
            "hello",
            "```",
            "",
            "宽表（消息区装不下，**该自己滚**）：",
            "",
            "| 编号 | 模块 | 状态 | 负责人 | 开始 | 更新 | 说明 |",
            "|---|---|---|---|---|---|---|",
            "| #1326 | markdown 渲染 | open | paxc | 2026-11-28 | 2026-12-02 | 渲染补全：任务列表 / callout / 语言标签 / 表格溢出四块 |",
            "| #1406 | 便条卡片 | merged | t3 | 2026-12-05 | 2026-12-07 | 卡片底色与表头同 token，对比度 1.000 融成一片 |",
            "",
            "窄表（应该还是窄的，不能摊满整行）：",
            "",
            "| 项 | 值 |",
            "|---|---|",
            "| 行数 | 206 |",
          ].join("\n"),
          parts: [],
          toolCalls: [],
        },
      ],
    },
  ],
  yue: [
    {
      id: "yue#1",
      agentId: "yue",
      startedAt: "2026-10-24T10:00:00Z",
      cursor: 5,
      messages: [
        { role: "user", content: "母版又改了一版，你帮我看看间距", parts: [], toolCalls: [] },
        {
          role: "assistant",
          content: "看了。你那个卡片间距是 12，旁边那组是 16，统一到 16 就齐了。",
          parts: [],
          toolCalls: [],
        },
      ],
    },
  ],
};

/**
 * 「够长」的阈值 —— 必须跟 `legion-core::domain::chat::CONCL_MIN_CHARS` 一致。
 *
 * ⚠️ 这个数字有真数据依据：真库里第一条回复的最后一段是「晚点见。」（4 字），
 * 只取最后一段就取到它了 —— 那不是结论。
 */
const CONCL_MIN_CHARS = 20;

/**
 * 取**结论段** —— 必须和 `legion-core::domain::chat::conclusion_of` 一致。
 *
 * 规则：按空行切段，取最后一个非空段。
 * ⚠️ agent 回复开头通常是清嗓子（「好的，我来看看…」），结论在最后。
 */
function conclusionOf(text: string): string | undefined {
  const parts = text
    .split("\n\n")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
  if (parts.length === 0) return undefined;

  // ⭐ 从后往前找第一个「够长」的段 —— 跳过「晚点见。」这类收尾客套
  //    ⚠️ 阈值必须跟 `legion-core::domain::chat::CONCL_MIN_CHARS` 一致
  for (let i = parts.length - 1; i >= 0; i--) {
    if ([...parts[i]].length >= CONCL_MIN_CHARS) return parts[i];
  }
  return parts[parts.length - 1];
}

function toBrief(t: StoredTurn): TurnBrief {
  const firstUser = t.messages.find((m) => m.role === "user")?.content ?? "";

  // ⚠️ 最后一条 assistant 消息（不是最后一条消息 —— 工具结果在后面）
  const assistantMsgs = t.messages.filter((m) => m.role === "assistant");
  const lastAssistant = assistantMsgs[assistantMsgs.length - 1];
  const lastReply = lastAssistant ? conclusionOf(lastAssistant.content) : undefined;

  return {
    id: t.id,
    cursor: t.cursor,
    agentId: t.agentId,
    startedAt: t.startedAt,
    ...(t.elapsedMs !== undefined ? { elapsedMs: t.elapsedMs } : {}),
    ...(t.endReason !== undefined ? { endReason: t.endReason } : {}),
    // ⚠️ **全文，不截断** —— 截多少字是渲染层的事（CSS），不是 mock 的事
    firstUser,
    ...(lastReply !== undefined ? { lastReply } : {}),
    messageCount: t.messages.length,
  };
}

// ---------- 事件总线（mock 的"后端主动推"）----------

type AnyHandler = (payload: unknown) => void;

/**
 * mock 事件总线：浏览器里没有后端，所以「推送」由我们**显式调用 emit** 完成。
 *
 * 这就是 AGENTS.md §2.1 说的「数据 + 显式的推进控制」——
 * 事件不是自己冒出来的（那是模拟器），是被 step() 一帧一帧推出来的。
 */
class MockBus {
  private listeners = new Map<string, Set<AnyHandler>>();

  on(event: string, handler: AnyHandler): UnlistenFn {
    if (!this.listeners.has(event)) this.listeners.set(event, new Set());
    this.listeners.get(event)!.add(handler);
    return () => this.off(event, handler);
  }

  off(event: string, handler: AnyHandler) {
    this.listeners.get(event)?.delete(handler);
  }

  /** 手动投递一个事件 —— 测试 / 回放控制调它 */
  emit<K extends EventName>(event: K, payload: EventPayload<K>) {
    this.listeners.get(event)?.forEach((h) => h(payload));
  }

  /** 已订阅者数量（断言用） */
  count(event: string): number {
    return this.listeners.get(event)?.size ?? 0;
  }

  clear() {
    this.listeners.clear();
  }
}

export const mockBus = new MockBus();

/**
 * mock 的深链队列（快通道 / CDP 验深链用）—— 模拟 Rust 的 `DeepLinkQueue`。
 *
 * 用法（CDP）：`__MOCK_DEEPLINK__.push("legion://mcp/install?json=...")`
 * 行为跟 Rust 一样：入队 + emit `deeplink:changed`；`deepLinkTake` 一次取空（drain-once）。
 */
export const mockDeepLink = {
  pending: [] as string[],
  push(url: string) {
    this.pending.push(url);
    mockBus.emit("deeplink:changed", null);
  },
  take(): string[] {
    return this.pending.splice(0);
  },
};

/**
 * 假数据适配器。可传 overrides 临时替换某条命令的返回，方便调 UI 边界态
 * （空列表 / 超长文本 / 报错）。
 */
export function createMockAdapter(
  overrides: Partial<MockHandlers> = {},
): IpcAdapter {
  const handlers = { ...mockHandlers, ...overrides };
  return {
    mode: "mock",
    call: ((cmd: CommandName, args: never) =>
      handlers[cmd](args)) as IpcAdapter["call"],
    listen: (async (event: string, handler: AnyHandler) =>
      mockBus.on(event, handler)) as IpcAdapter["listen"],
  };


}


// ══════════════════════════════════════════════════════════════
// ⭐ **虚拟列表验证用**：批量造轮次（只在 mock 模式生效）
// ══════════════════════════════════════════════════════════════
//
// 为什么需要：`mockTurns` 只有 2 轮（4 条消息），**不够一屏** ——
// 看不出「500 条只渲染 20 个节点」，也测不到「加载更老位置不跳」。
//
// 用法：`http://localhost:1420/?seedTurns=200`
//
// ⚠️ 这不是产品行为，是**开发验证手段**。不给参数时一条也不加。

function seedExtraTurns() {
  if (typeof location === "undefined") return;

  // ⭐ **真实形态**（2026-10-31 加）：造出跟 T1 一样的「少数巨行 + 多数正常」分布。
  //
  // 为什么需要它：`?seedTurns=N` 造的全是纯文本消息（每条 ~80px），
  // 测不出真实场景 —— 实测 T1 有 26 条里 8 条巨行（最大 5506px、
  // 含 153 个工具调用块），占了 68% 的高度。
  //
  // 用法：`?seedReal=30`（轮数）→ 每轮 1~3 条消息，其中约 1/3 是巨行
  //
  // ⚠️ 这同样**不是产品行为**，是开发验证手段。
  const realParam = new URLSearchParams(location.search).get("seedReal");
  if (realParam) {
    const turns = Math.max(1, Number(realParam) || 30);
    const out: StoredTurn[] = [];
    const base = Date.UTC(2026, 9, 1, 1, 0, 0);

    const askList = [
      "看一下这个模块的边界在哪",
      "跑一遍 workspace 测试",
      "这个报错你觉得根因是什么",
      "帮我把这段逻辑拆出来",
      "clippy 过了吗",
    ];

    for (let i = 0; i < turns; i++) {
      const ts = new Date(base + i * 11 * 60 * 1000);
      const msgs: StoredMessage[] = [
        {
          role: "user",
          content: askList[i % askList.length],
          parts: [],
          toolCalls: [],
        },
      ];

      // ⭐ **贴近 T1 真实分布**（2026-10-31 实测校准）：
      //
      // T1 的 26 条消息里 8 条巨行，高度分布是
      //   [5506, 1821, 1771, 1755, 1501, 1243, 1213, 733]
      // 其余 18 条正常（~60px）。关键：**高度主要来自长文本 + 少量工具块**，
      // 不是靠堆几百个块 —— 前者占像素，后者占**节点数**。
      //
      // ⚠️ 节点数才是渲染成本的主因（实测 ~0.02ms/节点）。
      //    所以这里用「长文本 + 中等数量工具块」，不要堆 150 个块。
      const GIANT_TOOLS = [40, 12, 5, 8, 4, 3, 6, 2];
      const isGiant = i % 3 === 0;
      const toolCount = isGiant ? GIANT_TOOLS[(i / 3) % GIANT_TOOLS.length] : 2;

      const toolCalls: StoredToolCall[] = [];
      for (let k = 0; k < toolCount; k++) {
        toolCalls.push({
          id: `c${i}_${k}`,
          name: k % 4 === 0 ? "bash" : k % 4 === 1 ? "read" : k % 4 === 2 ? "grep" : "ls",
          arguments: JSON.stringify({
            command:
              k % 4 === 0
                ? `cargo test -p legion-core --lib ${k}`
                : `/Users/mima0000/Documents/legion/crates/legion-core/src/mod_${k}.rs`,
          }),
        });
      }

      msgs.push({
        role: "assistant",
        // ⭐ 巨行的主要高度来自**长文本**（跟 T1 一致），不是块数。
        //    每段都是真实 markdown，渲染出来才有真实的高度/节点比。
        content: isGiant
          ? [
              "要回答这个问题，得先确认本地到底有没有装东西。我先查证，不凭印象说。",
              "",
              "**第一件事**：`legion-core` 的边界在哪。这里有个容易搞错的地方 ——",
              "`domain/` 是纯类型，`ports.rs` 是 trait，两者都不碰具体实现。",
              "",
              "```rust",
              "pub trait AgentHost {",
              "    fn spawn(&self, id: &AgentId) -> Result<Handle, Error>;",
              "}",
              "```",
              "",
              "**第二件事**：为什么不能反过来让 `ides-core` 实现我们的 trait。",
              "那样依赖方向就反了。",
              "",
              "- 依赖方向必须是 legion → ides-core",
              "- 适配器只做翻译，不做决策",
              "- 一旦出现 `if` 判断业务就越线了",
              "",
              "> 判据：每个 `if` 问自己「这是格式问题还是业务问题？」",
              "",
              "**第三件事**：那条 5506px 的消息，里面 153 个块是真实现状。",
              "虚拟列表管不了它 —— 它只管「载入多少条」，管不了「呈现有多长」。",
              "",
              "| 问题 | 谁管 |",
              "|---|---|",
              "| 渲染 26 条 vs 3 条 | 虚拟列表 |",
              "| 单条 5506px | 呈现层 |",
            ].join("\n")
          : "跑完了，结果跟预期一致。",
        reasoning: isGiant
          ? "我先查证再回答。" + "这一步要确认几件事。".repeat(6)
          : undefined,
        parts: [],
        toolCalls,
      });

      // 每个 toolCall 配一条结果消息 —— 渲染层靠它出工具块
      for (const c of toolCalls) {
        msgs.push({
          role: "tool",
          content: `exit 0\n${"output line\n".repeat(2)}`,
          parts: [],
          toolCalls: [],
          toolCallId: c.id,
        });
      }

      out.push({
        id: `real#${i + 1}`,
        agentId: "adai",
        startedAt: ts.toISOString(),
        elapsedMs: 1200 + (i % 7) * 300,
        cursor: 20000 + i,
        messages: msgs,
      } as unknown as StoredTurn);
    }

    const prev = mockTurns.adai ?? [];
    mockTurns.adai = [...out, ...prev];
    return;
  }

  // ⭐ **真实数据**（2026-11-08 加）：从 `public/real-t1.json` 加载从真库导出的对话。
  //
  // 为什么需要它：`?seedReal` 是**合成**的（按 T1 的高度分布校准，但内容是我编的）。
  // 砍不砍虚拟列表这个决定，得看**真数据**到底有多重 —— 合成数据万一偏轻/偏重，
  // 拍板就拍错了。
  //
  // 用法：`?realData=1`（全量）/ `?realData=1&realTurns=30`（只取最近 30 轮）
  //
  // 导出方法（一次性，见 issue 讨论）：
  //   sqlite3 ~/.legion/legion.db → chat_turn + chat_message join → JSON
  //
  // ⚠️ 这同样**不是产品行为**，是开发验证手段。JSON 在 `public/` 下，不进产品包也不提交。
  const realDataParam = new URLSearchParams(location.search).get("realData");
  if (realDataParam) {
    const takeRaw = new URLSearchParams(location.search).get("realTurns");
    const take = Number.isFinite(Number(takeRaw)) && Number(takeRaw) > 0 ? Number(takeRaw) : Infinity;
    // ⚠️ 用**同步 XHR**：`seedExtraTurns()` 是同步函数（在模块初始化时调用），
    //    而且必须**第一次渲染就带上真量** —— 异步填的话首屏渲染时机不确定，
    //    量出来的数不可比。
    //    `sync XHR` 在主线程已废弃，但这里是 **dev-only 测量开关**（要 `?realData` 才走），
    //    永远不进产品路径，可以接受。
    const xhr = new XMLHttpRequest();
    xhr.open("GET", "/real-t1.json", false);
    xhr.send(null);
    const realData = JSON.parse(xhr.responseText) as StoredTurn[];
    const slice = realData.slice(-take);
    mockTurns.adai = [...slice, ...(mockTurns.adai ?? [])];
    console.info(`[mock] real data loaded: ${slice.length} turns`);
  }

  const n = Number(new URLSearchParams(location.search).get("seedTurns") ?? 0);
  if (!Number.isFinite(n) || n <= 0) return;

  const asks = [
    "跑一下 workspace 测试",
    "看一下那个不存在的文件",
    "写个探针验一下",
    "clippy 过了吗",
    "改一下那个迁移",
    "帮我看看 seq 那个表",
  ];
  const replies = [
    "跑完了。26 组测试全部通过，exit 0，没有失败。",
    "读不到，工具返回 `not_found`。这正好是个好例子：`ok=true` 只代表工具跑起来了。",
    "写好了，放在 /tmp/probe.rs。跑了一遍，确认 seq 连续唯一。",
    "过了，0 warning。顺手把手写的计数器改成从 binds.len() 现算。",
    "好了，V3 迁移在副本上验过：54 行一条不差，seq 连续。",
    "看了，旧排序定不住行：54 条只有 39 个不同时间戳，翻页必重复。",
  ];

  const out: StoredTurn[] = [];
  // 从 2026-10-20 起，每天 40 轮，往前铺
  const base = Date.UTC(2026, 9, 20, 1, 0, 0);
  for (let i = 0; i < n; i++) {
    const ts = new Date(base + i * 15 * 60 * 1000); // 每 15 分钟一轮
    out.push({
      id: `seed#${i + 1}`,
      agentId: "adai",
      startedAt: ts.toISOString(),
      elapsedMs: 1200 + (i % 7) * 300,
      cursor: 10000 + i,
      messages: [
        { role: "user", content: asks[i % asks.length], parts: [], toolCalls: [] },
        {
          role: "assistant",
          content: replies[i % replies.length],
          parts: [],
          toolCalls: [],
        },
      ],
    } as unknown as StoredTurn);
  }

  // ⚠️ 放在 `adai` 的**前面**（更老），保留原有的两条真夹具在最后
  const existing = mockTurns.adai ?? [];
  mockTurns.adai = [...out, ...existing];
}

seedExtraTurns();

// ══════════════════════════════════════════════════════════════
// 工具调用记录（记录查询 → 工具记录 tab）
// ══════════════════════════════════════════════════════════════

/**
 * UTC ISO → 按指定时区偏移算出的**日期 key**。
 *
 * ⚠️ mock 也要按时区算，不能 `slice(0,10)` ——
 * 否则快通道（mock）和慢通道（真实现）显示的天不一致，
 * 而这一类不一致**不会报错**。
 */
function shiftUtcDay(iso: string, tzOffsetMinutes: number): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const shifted = new Date(d.getTime() + tzOffsetMinutes * 60_000);
  return shifted.toISOString().slice(0, 10);
}

/**
 * 假工具调用记录。
 *
 * ⚠️ 三态都要有样本（`ok: true` / `false` / `undefined`）——
 * 「没结果」那一条是最容易被漏掉的显示分支。
 */
const mockToolCalls: Record<string, ToolCallBrief[]> = {
  adai: [
    { seq: 54, agentId: "adai", turnId: "adai#a3f8#12", callId: "call_aX9m2", iter: 3, name: "bash", ok: true, elapsedMs: 310400, resultSize: 1224, startedAt: "2026-10-26T09:12:20Z", argsPreview: '{"command": "cargo test --workspace"}', argsSize: 40 },
    { seq: 53, agentId: "adai", turnId: "adai#a3f8#12", callId: "call_bY7n1", iter: 2, name: "read", ok: true, elapsedMs: 12, resultSize: 32768, startedAt: "2026-10-26T09:11:05Z", argsPreview: '{"path": "/Users/mima0000/Documents/legion/AGENTS.md"}', argsSize: 62 },
    { seq: 52, agentId: "adai", turnId: "adai#a3f8#12", callId: "call_cZ3p4", iter: 1, name: "legion_audit", ok: true, elapsedMs: 8, resultSize: 891, startedAt: "2026-10-26T09:10:40Z", argsPreview: '{"limit": 5}', argsSize: 13 },
    { seq: 51, agentId: "adai", turnId: "adai#a3f8#11", callId: "call_dW5q8", iter: 2, name: "read", ok: false, detail: "not_found", elapsedMs: 1, resultSize: 48, startedAt: "2026-10-26T09:06:12Z", argsPreview: '{"path": "does-not-exist.txt"}', argsSize: 31 },
    { seq: 50, agentId: "adai", turnId: "adai#a3f8#11", callId: "call_eR2t6", iter: 1, name: "write", ok: true, elapsedMs: 24, resultSize: 22, startedAt: "2026-10-26T09:02:30Z", argsPreview: '{"path": "/tmp/probe.rs", "content": "fn main() {\\n    println!(...', argsSize: 412 },
    { seq: 49, agentId: "adai", turnId: "adai#7b2c#9", callId: "call_fU9i3", iter: 4, name: "bash", ok: true, elapsedMs: 1840, resultSize: 512, startedAt: "2026-10-26T21:44:10Z", argsPreview: '{"command": "cargo clippy --workspace --all-targets"}', argsSize: 47 },
    { seq: 48, agentId: "adai", turnId: "adai#7b2c#9", callId: "call_gO4s7", iter: 3, name: "bash", ok: true, elapsedMs: 2210, resultSize: 0, startedAt: "2026-10-26T21:43:02Z", argsPreview: '{"command": "cargo fmt --all -- --check"}', argsSize: 36 },
    { seq: 47, agentId: "adai", turnId: "adai#7b2c#9", callId: "call_hP8d2", iter: 2, name: "edit", ok: true, elapsedMs: 6, resultSize: 40, startedAt: "2026-10-26T21:42:40Z", argsPreview: '{"path": "crates/legion-core/src/chat_log.rs"}', argsSize: 44 },
    // ⚠️ 三态里的第三态：**没结果**（请求发出去了，但没有回来）
    { seq: 46, agentId: "adai", turnId: "adai#7b2c#9", callId: "call_iL1f5", iter: 1, name: "legion_audit", elapsedMs: undefined, startedAt: "2026-10-26T21:41:15Z", argsPreview: '{"ok": "failed", "limit": 20}', argsSize: 30 },
    { seq: 45, agentId: "adai", turnId: "adai#5a1b#3", callId: "call_j8k1", iter: 1, name: "bash", ok: true, elapsedMs: 2210, resultSize: 0, startedAt: "2026-10-25T14:01:50Z", argsPreview: '{"command": "cargo metadata --format-version 1"}', argsSize: 52 },
    // #387 样本：轮次**已收尾**但正文不在 ⇒ 真丢了（和下面 seq 46 的「还没写完」是两件事）
    { seq: 44, agentId: "adai", turnId: "adai#4c9d#1", callId: "call_k2m9", iter: 1, name: "legion_vision", ok: true, elapsedMs: 320, resultSize: 2048, startedAt: "2026-10-25T13:58:12Z", argsPreview: '{"image_path": ["/tmp/shot.png"]}', argsSize: 35 },
    // #387 样本：**写入时就被截断**的超大结果（真库 105 条，A7）
    { seq: 43, agentId: "adai", turnId: "adai#4c9d#1", callId: "call_l7n3", iter: 1, name: "bash", ok: true, elapsedMs: 900, resultSize: 43000, startedAt: "2026-10-25T13:57:40Z", argsPreview: '{"command": "cat big.log"}', argsSize: 22 },
  ],
};

/**
 * 详情里「结果正文」那一块 —— 按 seq 造样本。
 *
 * ⚠️ 五条分支必须都有样本，否则快通道根本看不见那些文案：
 *
 * | seq | 该走的分支 |
 * |---|---|
 * | 54 | 大结果 ⇒ 折叠（A2/A3）|
 * | 53 | 小结果 ⇒ 原样全显示（A1）|
 * | 51 | 失败 + `detail` ⇒ 失败原因段（A5）|
 * | 46 | `turnEnded: false` ⇒ 「这一轮还没写完」（**不是**丢了）|
 * | 44 | `turnEnded: true` 且无正文 ⇒ 真丢了 |
 * | 43 | 写入时就被截断（A7）|
 */
const mockToolCallResults: Record<number, { result?: string; turnEnded: boolean }> = {
  // 大结果：300 行测试输出 ≈ 13 KB，远超 4 KB 阈值
  54: {
    turnEnded: true,
    result:
      "$ cargo test --workspace\n" +
      Array.from(
        { length: 300 },
        (_, i) => `test result: ok. ${i} passed; 0 failed; 0 ignored; 0 measured`,
      ).join("\n"),
  },
  53: {
    turnEnded: true,
    result:
      "# legion AGENTS.md（前几行）\n\n这是所有 agent 共用的规程。⚠️ 进别人的地盘先问。\n",
  },
  51: { turnEnded: true, result: "Error: not_found — does-not-exist.txt 不存在" },
  // ⚠️ 轮次没收尾 ⇒ 正文天然还没写
  46: { turnEnded: false },
  // ⚠️ 收尾了但正文不在 ⇒ 这才是真丢
  44: { turnEnded: true },
  43: {
    turnEnded: true,
    result:
      "[tool output too large — 42.4 KiB, 1003 lines; full content saved to file]\n" +
      "path: /var/folders/vb/xxx/T/ides-tool-output-BNbDLo/out_call_00_67qj.txt\n" +
      "Up to 40 lines from the start and up to 200 from the end are shown below. " +
      "To inspect the rest, grep or read that file with an offset instead of reading it whole.\n" +
      "--- first 40 lines ---\n" +
      "2026-11-24T03:10:01Z INFO 启动\n2026-11-24T03:10:02Z INFO 载入配置\n" +
      "\n… (999 lines omitted; full content is in the file above) …\n\n" +
      "--- last 200 lines ---\n" +
      "2026-11-24T03:12:01Z INFO 运行到第 199 行\n2026-11-24T03:12:02Z INFO 运行到第 200 行\n",
  },
};

const mockToolCallArgs: Record<number, string> = {
  54: '{"command": "cargo test --workspace"}',
  50: '{\n  "path": "/tmp/probe.rs",\n  "content": "fn main() {\\n    println!(\\"hello\\");\\n}\\n"\n}',
  49: '{"command": "cargo clippy --workspace --all-targets"}',
};

function mockListToolCalls(args: {
  agentId: string;
  name?: string;
  ok?: "succeeded" | "failed" | "pending";
  q?: string;
  from?: string;
  to?: string;
  limit?: number;
  cursor?: number;
}): ToolCallPage {
  const all = mockToolCalls[args.agentId] ?? [];
  const kw = args.q?.trim().toLowerCase();

  const filtered = all
    .slice()
    .sort((a, b) => b.seq - a.seq)
    // ⚠️ cursor **不参与筛选**，只决定「从哪往后看」
    .filter((r) => args.cursor === undefined || r.seq < args.cursor)
    .filter((r) => !args.name || r.name === args.name)
    // ⚠️ 三态：`pending` 是 `ok === undefined`，不是 `=== false`
    .filter((r) => {
      if (!args.ok) return true;
      if (args.ok === "succeeded") return r.ok === true;
      if (args.ok === "failed") return r.ok === false;
      return r.ok === undefined;
    })
    .filter((r) => {
      if (!kw) return true;
      return `${r.name} ${r.argsPreview} ${r.detail ?? ""}`.toLowerCase().includes(kw);
    })
    .filter((r) => !args.from || r.startedAt >= args.from)
    .filter((r) => !args.to || r.startedAt <= args.to);

  // ⚠️ `matched` 是「符合筛选的一共多少」，**不含 cursor**
  const matched = filtered.length;
  const limit = Math.min(Math.max(args.limit ?? 20, 1), 200);
  const items = filtered.slice(0, limit);
  const hasMore = filtered.length > limit;

  return {
    items,
    status: { matched, scanned: all.length, hasMore },
    ...(hasMore && items.length > 0 ? { nextCursor: items[items.length - 1].seq } : {}),
  };
}

function mockToolCallDetail(agentId: string, seq: number): ToolCallDetail | null {
  const brief = (mockToolCalls[agentId] ?? []).find((r) => r.seq === seq);
  if (!brief) return null;
  return {
    seq: brief.seq,
    turnId: brief.turnId,
    callId: brief.callId,
    iter: brief.iter,
    name: brief.name,
    // ⚠️ 全文；没有专门造样本的就用摘要（真实现一定给全文）
    arguments: mockToolCallArgs[seq] ?? brief.argsPreview,
    ...(brief.ok !== undefined ? { ok: brief.ok } : {}),
    ...(brief.elapsedMs !== undefined ? { elapsedMs: brief.elapsedMs } : {}),
    ...(brief.detail !== undefined ? { detail: brief.detail } : {}),
    ...(brief.resultSize !== undefined ? { resultSize: brief.resultSize } : {}),
    ...((mockToolCallResults[seq]?.result) !== undefined
      ? { result: mockToolCallResults[seq].result }
      : {}),
    turnEnded: mockToolCallResults[seq]?.turnEnded ?? true,
    startedAt: brief.startedAt,
  };
}
