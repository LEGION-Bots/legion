<script lang="ts">
  /**
   * ⭐ **文档 app** —— 右栏第一个**真住户**（2026-11-23），现在是**纯宿主**。
   *
   * ## 它是什么（2026-11-25 之后）
   *
   * 「把 `legion_show` 要显示的那份文件，在右栏里交给对的 viewer 渲染」。
   *
   * | 它做 | 它**不**做 |
   * |---|---|
   * | 问 `docInfo` 拿到 `kind`（判据在 Rust 的表里） | 判后缀、判 `kind` 字符串 |
   * | 查 `VIEWERS` 表拿组件 + props + 取数函数 | 自己读文件、自己解码 |
   * | 画顶栏（文件名 / 重读 / 打开…） | 画具体内容（那是各 viewer 的事） |
   *
   * ⚠️ **这里一行 `if (kind === …)` 都不该有**。以前 HTML 走一条 `if`、
   * 其余查表，两种路由并存 —— `sandboxedHtml` 就是因为那条 `if` 一直没能进表
   * （#918 第 3 步把它收了）。
   *
   * ## ⚠️ 它跟 `DocViewer.svelte` 不是同一个东西（别合并）
   *
   * | | `DocViewer.svelte` | 本组件 |
   * |---|---|---|
   * | 管什么 | **PDF**（pdf.js + 标注读写） | **哪个 viewer 上场** |
   * | 形态 | 一个 viewer（`overlay` / `docked`） | 右栏 tab 里的宿主 |
   * | 自己的判据 | 无 | 无（只查表） |
   *
   * `DocViewer` 现在是本组件**查表查出来的其中一个组件**，跟 markdown / image
   * 平级。它头部注释里那句「不属于工作台，属于平台域」对它仍然成立 ——
   * 但「谁是 PDF 的 viewer」这件事已经不在本组件里判断了。
   *
   * ## ⭐ 状态页（2026-12-29）—— 学浏览器 app（CastApp）
   *
   * 以前「正在读」和「打开失败」只是 stage 左上角一行小字（`读取中…` / 一行红字）。
   * 文件被移走之后整片黑只剩一行红字 —— 那不像是我们的页面。
   *
   * 现在形状照 CastApp 的状态页，并且直接复用 MCP app 那个 `ResidentState`：
   *
   * | 什么时候 | 画什么 |
   * |---|---|
   * | 问 `docInfo` / 读文件 / 按需 import 组件（`busy` / `!kind` / `!ViewerComp`） | 全屏 loading：56px spinner + 「正在加载 <文件名>…」 |
   * | 打不开（`error`）/ 组件在但数据没到位（`ready()` 假） | 全屏 error：56px 圆徽 + 「<文件名> 没能打开」+ 原话 + 「重试」+ 脚注 |
   *
   * ⚠️ 工具栏动作失败（另存为 / 用系统程序打开 / 在文件夹里显示）**不是**错误页 ——
   * 那是 `actionError`，走一条可关的浮条，不顶掉正在看的正文（投屏 app 的 nav 失败浮条同款）。
   *
   * ⚠️ 状态页靠 `ResidentState` 自带的 `position:absolute; inset:0` 盖在 `.stage` 上：
   * 它不进 flex 流，所以空态 / viewer 的位置一像素都不会被推走。
   */
  import type { Component } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import { documentStore } from "$lib/document/store.svelte";
  import { viewerFor } from "$lib/document/viewer-registry";
  import { docAppPhase } from "./doc-app-phase";
  import { agoOf } from "$lib/document/pending";
  import {
    getRecentDocsStore,
    type RecentDocsStore,
  } from "$lib/document/recent-docs.svelte";
  import type { DocRef } from "$lib/workbench/model";
  import type { ViewerId } from "$lib/ipc/contract";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Item from "$lib/components/ui/item/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import {
    AppWindow,
    Download,
    FileCode2,
    FileSpreadsheet,
    FileText,
    Eye,
    FolderOpen,
    Image as ImageIcon,
    MoreHorizontal,
    Search,
  } from "@lucide/svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import ResidentState from "./ResidentState.svelte";
  import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
  import X from "@lucide/svelte/icons/x";

  /**
   * ⭐ **这一格要看哪一份** —— 由**当前 tab** 给（不是全局单例）。
   *
   * ## 2026-11-25：从单例改成 prop（多开）
   *
   * 以前这里是「去读 `docApp.path`」（一个模块级 `$state`）。
   * 那个单例让整个右栏只能**同时**看一份文档 —— 第二份把第一份顶掉。
   * 现在每个 doc tab 自己带着 path/editing/seq，本组件只回答：
   * 「给我一份引用，我怎么把它画出来」。
   *
   * `null` = 这是个**空态文档 tab**（从启动台点「文档」开出来的那个）。
   */
  let {
    doc,
    /**
     * 这份文档属于哪个会话的 agent（= `activeAgentId`）。
     * 空态「最近打开」按它查、workspace 按钮按它开；记历史也记到它名下。
     */
    agentId = null,
  }: { doc: DocRef | null; agentId?: string | null } = $props();

  /** 最近打开（单例 store，见文件头「为什么是单例」）。 */
  const recent: RecentDocsStore = getRecentDocsStore();

  /** 空态搜索框的输入。 */
  let search = $state("");
  /** 点 workspace 按钮时的即时反馈（成功不弹、失败要说）。 */
  let workspaceError = $state<string | null>(null);

  /**
   * ⭐ **这一份归哪个 viewer** —— 由 `docInfo` 给（判据在 Rust 那张表里）。
   *
   * ⚠️ 前端**不自己算后缀**：加了格式要改两处，忘一处就是静默错
   * （#918 的全部动机）。这里只问一次。
   */
  let kind = $state<ViewerId | null>(null);
  /** 表里查到的注册项（`null` = 还没问出来，或者表里没有这一档）。 */
  const entry = $derived(kind ? viewerFor(kind) : null);
  /**
   * ⭐ **组件按需加载**（#1451）：`entry.component` 现在是 loader（`() => import(...)`），
   * 不是组件本体。
   *
   * ⚠️ **变量名大写**：Svelte 5 里小写标签会被当成 HTML 元素
   * （`<comp>` 就是造一个叫 `comp` 的未知标签，页面上什么也不画、控制台不报错）。
   */
  let loadedComp = $state<Component<any, any, any> | null>(null);
  /** 上面那个组件是给哪一档加载的 —— 换档瞬间（新组件还没回来）不许拿旧组件顶上。 */
  let loadedKind = $state<ViewerId | null>(null);
  const ViewerComp = $derived(
    loadedKind !== null && loadedKind === kind ? loadedComp : null,
  );
  const viewerProps = $derived(entry?.props(true, doc?.path ?? "") ?? {});
  /** 数据到位了没（每档自己的判据，见 `VIEWERS[...].ready`）。 */
  const ready = $derived(entry ? entry.ready() : false);

  /** 这一档的组件：`kind` 一变就重新去加载（动态 import 的模块浏览器自己有缓存）。 */
  $effect(() => {
    const k = kind;
    const e = entry;
    if (!k || !e) {
      loadedComp = null;
      loadedKind = null;
      return;
    }
    let cancelled = false;
    void e
      .component()
      .then((m) => {
        if (cancelled) return;
        loadedComp = m.default;
        loadedKind = k;
      })
      .catch((err) => {
        if (cancelled) return;
        fail(nameOfPath(loadedPath), err);
      });
    return () => {
      cancelled = true;
    };
  });

  /** 已经加载出来的那一份（跟 `docApp.path` 可能短暂不同 —— 正在读文件时）。 */
  let loadedPath = $state<string | null>(null);
  /**
   * ⭐ 打不开（2026-12-29）：**哪一份 + 原话** —— 全屏错误页的标题与详情。
   *
   * ⚠️ 存原话（不是拼好的「打开失败：…」）：标题已经是「<name> 没能打开」，
   * 详情再重复一遍那个前缀就是两句话说同一件事。
   */
  let error = $state<{ name: string; message: string } | null>(null);
  let busy = $state(false);
  /** 菜单里那两个出口失败了要说 —— 点了没反应会被当成卡了。 */
  let actionError = $state<string | null>(null);

  const fileName = $derived(loadedPath ? baseName(loadedPath) : "");

  /**
   * ⭐ 这一格现在该画哪一屏（2026-12-29）—— 判据在 `doc-app-phase.ts`（纯函数，有单测）。
   * 模板只做 `phase === "…"` 的分派，不在那里再算一遍。
   */
  const phase = $derived(
    docAppPhase({
      hasError: error !== null,
      loadedPath,
      kind,
      hasEntry: entry !== null,
      viewerReady: ready,
      hasViewerComp: ViewerComp !== null,
      busy,
    }),
  );

  /** `doc` 说要看某一份 ⇒ 读进来。`seq` 而不是 `path` 当依赖（同一份也能重读）。 */
  $effect(() => {
    const d = doc;
    if (!d) {
      // 空态：这一格没有文件。把上一份的残留清掉，否则切到空 tab 还看到旧内容。
      kind = null;
      loadedPath = null;
      error = null;
      actionError = null;
      workspaceError = null;
      // ⭐ 1468 号需求：空态要显示「最近打开」。按当前会话的 agent 查。
      if (agentId) void recent.load(agentId);
      else recent.clear();
      return;
    }
    void load(d.path, d.editing);
  });

  /**
   * 读一份进来看。
   *
   * 三件事，顺序不能换：**问元信息 → 查表 → 按表里说的取数**。
   * 「取数」不在这里判（`v.load` 由每档自己给），所以这里没有 `if (kind …)`。
   *
   * ⚠️ `editing` 是**可写件**（PDF 的副本）—— 原样接上去，`null` 就是不能标注。
   *    这里**不许**回退到 `path`：那个等号是 #943（标注写进用户原件）。
   */
  async function load(path: string, editing: string | null): Promise<void> {
    error = null;
    actionError = null;
    kind = null;
    busy = true;
    loadedPath = path;
    try {
      const meta = await ipc.call("docInfo", { path });
      kind = meta.kind;
      // ⭐ 1468 号需求：这份真的加载出来了 ⇒ 记一笔到当前会话 agent 名下。
      //    两条展示路（人点「打开」、agent 交付）都汇聚到 load，所以这里一个写入点就够。
      //    记在 docInfo 成功之后：读不到的路径不该进「最近打开」。
      if (agentId) recent.record(agentId, path, meta.kind);
      const v = viewerFor(meta.kind);
      // ⚠️ `v` 为 null = 表里没有这一档。六七档全接了，所以这是**契约漂了**
      //    （`VIEWER_IDS` 加了一项却没接）—— 模板里那格兜底是告示牌，不是正常路径。
      if (v) await documentStore.loadExternal(meta, editing, v.load);
    } catch (e) {
      // ⚠️ `loadExternal` 失败会抛（它自己也 setStatus，那是给外部窗口的通道）。
      //    这里显示**右栏自己的**错误 —— 用户看的不是工具卡上的状态。
      fail(baseName(path), e);
    } finally {
      busy = false;
    }
  }

  /** 点「打开…」：系统选择框。**取消是正常的**（空数组），什么都不做。 */
  async function pick(): Promise<void> {
    let p: string | undefined;
    try {
      // ⚠️ 不给 `filters`：右栏现在六档都能看（pdf / md / 图片 / 文本 / html），
      //    预设一个后缀白名单只会让用户找不到自己的文件。系统默认「所有文件」。
      const paths = await ipc.call("pickFiles", { multiple: false });
      p = paths[0];
      if (!p) return;
      // ⭐ 走 `documentStore.show`（= 跟 agent 调 `legion_show` 同一条路）：
      //    副本路径由 core 给，前端算不出来。
      //    ⚠️ 以前这里直接 `docApp.open(p)`（无副本）—— 用户自己打开的 PDF
      //    根本不能标注，而且不开 tab。
      await documentStore.show(p);
    } catch (e) {
      // 选文件那一步就失败时还不知道名字（`p` 还没拿到）⇒ 用 app 名兜底
      fail(nameOfPath(p ?? null), e);
    }
  }

  /**
   * ⭐ **用系统默认程序打开这份**（2026-11-27 用户定案，改掉了原来走 `openInBrowser`）。
   *
   * ## 为什么不是「在我们的浏览器里打开」
   *
   * 原来这里调 `openInBrowser`（core 的 `show_external`）—— 那是**我们自己控制的
   * Edge 窗口**，md/pdf 还走本地 HTTP 让**我们的 viewer** 渲染。理由曾经是：
   * 「用户点这个按钮 = 想要大窗口看同一份内容」。
   *
   * 用户 2026-11-27 的原话：**「直接用 open 系统默认的工具就可以了，不要用我们的
   * 浏览器了」**。所以「md 交给用户关联的编辑器、pdf 交给 Preview、html 交给默认
   * 浏览器」是要的结果，不是副作用 —— 别拿旧的「md 会变成源码」当理由挡回去。
   *
   * 判据跟 `open_with_default` 那段注释（`src-tauri/src/main.rs`）本来就同一条：
   * **用户点一个 pdf，期望的是「用我平时看 pdf 的那个程序」，不是「legion 再弹一个
   * Edge 窗口」。** 这个按钮当初违反的就是这一条。
   *
   * ## ⚠️ 它不再记「已展示」
   *
   * `show_external()` 成功后会 `shown::set_shown(...)`；`openWithDefault` 是纯 IPC、
   * 不经过 document 层 ⇒ 这条链在这里就断了。**这是有意的**：`legion_show` 无参读回
   * 回答的是「legion 自己正在给你看什么」，而这里是把文件交给外部程序、legion 既
   * 不拥有那个窗口也不知道它在显示什么。硬记进去会让那条读回说出一个 legion 根本没
   * 在展示的文档。
   *
   * ⚠️ 不经过 `showDoc`：那条会把 pdf/md 算成「该进右栏」⇒ 点了什么都不发生。
   */
  async function openWithSystem(): Promise<void> {
    if (!loadedPath) return;
    actionError = null;
    try {
      await ipc.call("openWithDefault", { path: loadedPath });
    } catch (e) {
      actionError = t().docViewer.openFailed(errText(e));
    }
  }

  /** 在系统文件管理器里定位它（`reveal_item_in_dir`：Finder 里选中、Explorer `/select,`）。 */
  async function reveal(): Promise<void> {
    if (!loadedPath) return;
    actionError = null;
    try {
      await ipc.call("revealInFolder", { path: loadedPath });
    } catch (e) {
      actionError = t().docViewer.openFailed(errText(e));
    }
  }

  /**
   * ⭐ 1468 号设计稿回改（2026-12-11）：**最近列表项的类型图标 + 颜色**。
   *
   * 稿子里 pdf 红 / md 琥珀 / img 蓝 / xls 绿。颜色**只走 token**
   * （`check:tokens` 硬禁 hex 字面量）—— 四档正好对上 app.css 里现成的
   * `--danger` / `--primary` / `--info` / `--ok`，不为这一格新造色。
   * 图标按 kind 查表：判据集中在这一处，模板里不写 `kind === …`。
   */
  const KIND_ICON: Partial<Record<ViewerId, typeof FileText>> = {
    pdf: FileText,
    markdown: FileText,
    plainText: FileText,
    code: FileCode2,
    xlsx: FileSpreadsheet,
    image: ImageIcon,
  };
  const KIND_COLOR: Partial<Record<ViewerId, string>> = {
    pdf: "var(--danger)",
    markdown: "var(--primary)",
    plainText: "var(--text-2)",
    code: "var(--text-2)",
    xlsx: "var(--ok)",
    image: "var(--info)",
  };
  function iconOf(kind: ViewerId): typeof FileText {
    return KIND_ICON[kind] ?? FileText;
  }
  function colorOf(kind: ViewerId): string {
    return KIND_COLOR[kind] ?? "var(--text-4)";
  }

  /**
   * ⭐ 色点 = 交付这份文档的 agent。路径形如 `…/workspace/<agent>/…`，
   * 抽 `<agent>`；不在 workspace 下就返回 null（色点不画，不硬凑）。
   * 显示名走统一出口 `labelOf`（`Nickname(ID)`），不在这里另拼一套。
   */
  function agentOf(path: string): string | null {
    const m = path.match(/[\\/]workspace[\\/]([^\\/]+)[\\/]/);
    return m?.[1] ?? null;
  }
  function agentLabelOf(path: string): string | null {
    const id = agentOf(path);
    return id ? getManagers().agents.labelOf(id) : null;
  }
  /**
   * 色点色：按 agent id 稳定派生一组**现成语义 token**，不造 hex、不缓存第二份。
   * 同一 agent 每次都是同一色；不是头像主色的复刻，只是列表里的视觉锚。
   */
  const DOT_COLORS = [
    "var(--primary)",
    "var(--info)",
    "var(--ok)",
    "var(--danger)",
    "var(--chart-schema)",
  ];
  function dotColorOf(path: string): string {
    const id = agentOf(path);
    if (!id) return "var(--text-4)";
    let h = 0;
    for (const ch of id) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
    return DOT_COLORS[h % DOT_COLORS.length]!;
  }
  /** 文件名（只显示名字，完整路径放 title —— 右栏窄）。 */
  function baseName(p: string): string {
    const parts = p.split(/[\\/]/).filter(Boolean);
    return parts[parts.length - 1] || p;
  }

  /**
   * ⭐ **另存为** —— 把这一份复制到用户选的位置。
   *
   * 走 `saveFileAs`（`fs::copy` + 系统保存框），**不是** `saveBytesAs`：
   * 后者要先把字节编成 base64 过 IPC，大文件白耗一倍内存，而这里
   * 磁盘上本来就有一份现成的文件。
   *
   * ⚠️ 存的是 **`loadedPath`（原件）**，不是 `doc.editing`（副本）——
   * 用户点「另存为」要的是原始那份，不是 legion 用来写标注的工作副本。
   *
   * ⚠️ 用户取消 = `null`（正常返回），**不是错误**。当成错误会在用户
   *    改主意时弹一条「另存为失败」。
   */
  async function saveAs(): Promise<void> {
    if (!loadedPath) return;
    actionError = null;
    try {
      await ipc.call("saveFileAs", { src: loadedPath, fileName: fileName });
    } catch (e) {
      actionError = t().docViewer.openFailed(errText(e));
    }
  }

  /** 1468 号需求：点「最近打开」里的一项 —— 跟人点「打开」走同一条路（documentStore.show）。 */
  async function openRecent(path: string): Promise<void> {
    error = null;
    workspaceError = null;
    try {
      await documentStore.show(path);
    } catch (e) {
      fail(baseName(path), e);
    }
  }

  /** 最近列表项「打开目录」：在系统文件管理器里定位并选中这一份（不是开它的父文件夹）。 */
  async function revealPath(path: string): Promise<void> {
    actionError = null;
    workspaceError = null;
    try {
      await ipc.call("revealInFolder", { path });
    } catch (e) {
      actionError = t().docViewer.openFailed(errText(e));
    }
  }

  /** 1468 号需求：在系统文件管理器里打开当前 agent 的 workspace。 */
  async function openWorkspace(): Promise<void> {
    if (!agentId) return;
    workspaceError = null;
    try {
      const path = await ipc.call("agentWorkspacePath", { agent: agentId });
      await ipc.call("revealInFolder", { path });
    } catch (e) {
      workspaceError = t().dock.docApp.workspaceFailed(errText(e));
    }
  }

  /** 1468 号需求：搜索框过滤（文件名 + 全路径，纯前端 —— 历史条数有上限）。 */
  const filteredRecent = $derived.by(() => {
    const q = search.trim().toLowerCase();
    if (!q) return recent.all;
    return recent.all.filter(
      (e) => e.path.toLowerCase().includes(q) || baseName(e.path).toLowerCase().includes(q),
    );
  });

  /** 「多久以前」—— 跟 PendingDocsBar 同一套口径，不另造。 */
  function agoText(at: number): string {
    const a = agoOf(at, Date.now());
    const d = t().dock;
    if (a.unit === "now") return d.pendingAgoNow;
    if (a.unit === "min") return d.pendingAgoMin.replace("{n}", String(a.n));
    if (a.unit === "hour") return d.pendingAgoHour.replace("{n}", String(a.n));
    return d.pendingAgoDay.replace("{n}", String(a.n));
  }

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  /** 错误页 / 状态页上叫它什么：有路径用文件名，还不知道哪一份就用 app 名。 */
  function nameOfPath(path: string | null): string {
    return path ? baseName(path) : t().dock.catalog.docName;
  }

  /** 记一次「打不开」—— 哪一份 + 原话，交给全屏错误页。 */
  function fail(name: string, e: unknown): void {
    error = { name, message: errText(e) };
  }

  /** 状态页（loading / error）里这一份的名字。 */
  const stateName = $derived(nameOfPath(loadedPath));

  /**
   * 错误页的「重试」= 重读这一份（跟「⋯ → 重读」同一条路）。
   * `canRetry` 假（还没读到哪一份就失败了）时不画那个按钮。
   */
  const canRetry = $derived(Boolean(loadedPath && doc));
  function retryDoc(): void {
    if (loadedPath && doc) void load(loadedPath, doc.editing);
  }
</script>

<div class="docapp" data-testid="dock-doc-app" data-has-doc={kind ? "1" : "0"}>
  <!--
    ⭐⭐ **工具栏**（2026-11-25，煊的规格）—— 所有 viewer 共有，只放「出口」。

    | 按钮 | 干什么 | 为什么在共享层 |
    |---|---|---|
    | 外部打开 | 在浏览器里开这一份 | 任何格式都有「想看大窗口」的需求 |
    | 打开到目录 | 在文件管理器里定位 | 同上 |
    | 另存为 | 复制一份到别处 | 同上 |

    ⚠️⚠️ **文件名不在这里了**：tab 上已经有了（多开后 tab 的 label 就是文件名）。
    以前这里再写一遍 + 顶栏 tab 上一次，同一屏出现两次。

    ⚠️ 「重读」「打开另一份」收进「⋯」—— 它们不是「出口」，
       而且低频（重读只在 agent 改写过文件后才需要）。

    ## ⚠️⚠️ 这一层和 viewer 自己的工具栏**故意不合并**（2026-11-25 拍板）

    煊那句原话：「合并工具栏有点难度吧，因为每个 viewer 自己的工具不尽相同。
    这样相当于我们实现了个工具栏规范……viewer 的工具栏要被容器吸收到他的工具栏里。」

    | viewer | 它自己那行有什么 |
    |---|---|
    | `pdf` | 页码 / 缩放 / 标注面板 / 上一页下一页 |
    | `image` | 缩放 / 适应窗口 |
    | `plainText` | 换行开关 / 行号 |
    | `markdown` | —— **什么都没有**（流式排版，无控件） |
    | `unsupported` | 「用系统程序打开」 |

    要合并就得先定一份**工具栏契约**（每组控件是什么形状、怎么分组、窄了怎么折行），
    然后每个 viewer 按契约声明自己那几个控件、由宿主统一摆。代价是：

    · `viewerFor(id).props()` 从「给组件传数据」变成「顺便描述一套 UI」——
      契约点翻倍，加一个格式要同时改组件和它的控件声明
    · 宿主得为任意组合做布局（现在是「知道自己是 3 个图标」，那时是「不知道是几个」）
    · 「一个 viewer = 一个自治组件」这条边界散了，以后改 pdf 的控件要考虑宿主的排布

    **收益抵不上**：现在两行各有清楚的名字（上面是「这份文件能拿它干什么」，
    下面是「这份文件怎么看」），用户不需要学新东西；40px 的代价换零契约复杂度。

    ## 真要合并时怎么做

    别让 viewer 往宿主里塞 DOM（那就是两套样式打架的开始）。让它在注册表里
    **声明**：`toolbar: (docked) => ControlSpec[]`（`ControlSpec` 是数据，不是组件）。
    宿主按 spec 摆 —— 契约是数据的，不是 UI 的。
    在那之前**别动这一层**：现在这样不是过渡态，是定稿。
  -->
  <!--
    ⚠️ **没有文件时整条顶栏不画**（2026-11-26，煊的截图）。

    以前空态时这条上写着「还没打开文档」+ 一个「打开…」，下面 stage 里再写一句
    「还没有打开的文档 —— 点上面的「打开…」选一份文件」，中间还有一个按钮 ——
    同一个动作说了**四遍**，而且四样东西都不在画面中央，人得先找到它们。

    现在：空态只在**中央**说一次（见 stage 的 `doc-app-empty`），顶栏留着只会
    占 41px 并重复一遍。等真有一份文件了，它才回来装那三个出口。
  -->
  {#if loadedPath}
    <div class="bar" data-testid="doc-app-bar">
      <Button
        size="icon-sm"
        variant="ghost"
        data-testid="doc-app-open-with-default"
        aria-label={t().dock.docApp.openWithDefault}
        title={t().dock.docApp.openWithDefault}
        onclick={openWithSystem}
      >
        <AppWindow class="size-4" />
      </Button>
      <Button
        size="icon-sm"
        variant="ghost"
        data-testid="doc-app-reveal"
        aria-label={t().dock.docApp.revealInFolder}
        title={t().dock.docApp.revealInFolder}
        onclick={reveal}
      >
        <FolderOpen class="size-4" />
      </Button>
      <Button
        size="icon-sm"
        variant="ghost"
        data-testid="doc-app-save-as"
        aria-label={t().dock.docApp.saveAs}
        title={t().dock.docApp.saveAs}
        onclick={saveAs}
      >
        <Download class="size-4" />
      </Button>

      <span class="grow"></span>

      <DropdownMenu.Root>
        <DropdownMenu.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              size="icon-sm"
              variant="ghost"
              data-testid="doc-app-more"
              aria-label={t().dock.docApp.more}
              title={t().dock.docApp.more}
            >
              <MoreHorizontal class="size-4" />
            </Button>
          {/snippet}
        </DropdownMenu.Trigger>
        <DropdownMenu.Content align="end" sideOffset={4}>
          <DropdownMenu.Item
            data-testid="doc-app-reload"
            disabled={busy}
            onclick={() => loadedPath && doc && load(loadedPath, doc.editing)}
          >
            {t().dock.docApp.reload}
          </DropdownMenu.Item>
          <DropdownMenu.Item data-testid="doc-app-open-another" onclick={pick}>
            {t().dock.docApp.openAnother}
          </DropdownMenu.Item>
        </DropdownMenu.Content>
      </DropdownMenu.Root>
    </div>
  {/if}

  <!--
    ⭐ 工具栏动作失败（另存为 / 用系统程序打开 / 在文件夹里显示）—— 一条可关的浮条，
    **不顶掉**正在看的那份（以前它跟「打开失败」挤在同一个位置，失败一次正文就没了）。
    形状照投屏 app 的 nav 失败浮条（`.cast-nav-error`）：danger 底、一行原话、右侧 ✕。
  -->
  {#if actionError}
    <div class="action-error" role="alert" data-testid="doc-app-action-error">
      <TriangleAlert class="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
      <span class="action-error-msg">{actionError}</span>
      <Button
        variant="ghost"
        size="icon-xs"
        class="shrink-0 text-[color:var(--danger)] opacity-75 hover:opacity-100"
        title={t().common.close}
        aria-label={t().common.close}
        data-testid="doc-app-action-error-close"
        onclick={() => (actionError = null)}
      >
        <X />
      </Button>
    </div>
  {/if}

  <div class="stage" data-paper={ViewerComp && ready ? "1" : "0"}>
    {#if phase === "error" && error}
      <!--
        ⭐ 打不开 —— 全屏错误页（2026-12-29，形状照 CastApp 的错误页 + 复用 ResidentState）。
        三层信息：56px 圆徽 → 标题（人话）→ 原话（不吞细节）/ 重试 / 脚注。
        ⚠️ 靠 `ResidentState` 自带的 absolute inset:0 盖在 .stage 上 —— 不进 flex 流，
        空态 / viewer 的位置不会被推走。
        「重试」只在手上有可重读的一份（`canRetry`）时才画。
      -->
      <ResidentState
        phase="error"
        name={error.name}
        message={error.message}
        onRetry={canRetry ? retryDoc : undefined}
        retryHint={t().dock.docApp.retryHint}
      />
    {:else if phase === "empty"}
      <!--
        ⭐ **空态**（2026-11-26 重画）：一个图标、一句话、一个动作，居中。

        ⚠️ 不要再往这儿加说明文字 —— 「打开文档」这四个字已经说清了要发生
        什么。多一行解释只会让这块更小、更难找到按钮（煊的原图就是
        center 一个按钮，别自己加戏）。
      -->
      <div class="empty" data-testid="doc-app-empty">
        <!--
          ⭐ **空态**（1468 号需求，2026-12-11 按设计稿回改）：三区结构
          搜索栏（独占一行）→ 最近打开列表 / 说明 → 底部「打开文档 + workspace」双按钮。
          稿子里 ⌘K 只是示意、没拍真绑全局快捷键，所以不画那个按了没反应的键帽。
          沿用 PendingDocsBar 的整行可点、hover 让位手感，不另起视觉语言。
        -->
        <!-- ① 搜索栏：常驻入口，独占一行（稿子 note①） -->
        <div class="empty-head">
          <!--
            搜索框走 shadcn InputGroup（skill §0 铁律：有现成组件不手搓）。
            Addon 默认 align=inline-start + order-first，写在 Input 后面也会显示在左边；
            SVG 尺寸由 Addon 的 [&>svg]:size-4 管，不在这里传尺寸 class。
            列表头已有「最近打开 N」，不另加 inline-end 的 results addon，免得数量显示两遍。
          -->
          <InputGroup.Root>
            <InputGroup.Input
              data-testid="doc-app-search"
              type="text"
              placeholder={t().dock.docApp.searchRecent}
              bind:value={search}
            />
            <InputGroup.Addon>
              <Search aria-hidden="true" />
            </InputGroup.Addon>
          </InputGroup.Root>
        </div>

        <!-- ② 最近打开列表：列表头 + 彩色图标行 + hover 让位；下面是三态说明 -->
        {#if filteredRecent.length > 0}
          <div class="listhead">
            <span>{t().dock.docApp.recentTitle}</span>
            <span class="cnt tabular-nums">{filteredRecent.length}</span>
          </div>
          <Item.Group
            class="flex-1 min-h-0 gap-2 overflow-y-auto px-1"
            data-testid="doc-app-recent-list"
          >
            {#each filteredRecent as e (e.path)}
              {@const Icon = iconOf(e.kind)}
              <Item.Root
                variant="outline"
                role="listitem"
                class="cursor-pointer hover:bg-muted"
                data-testid="doc-app-recent-item"
                title={e.path}
              >
                <Item.Media
                  variant="icon"
                  class="size-7 rounded-[var(--r-sm)] border border-[var(--border-soft)] bg-[var(--card)] group-has-data-[slot=item-description]/item:self-center group-has-data-[slot=item-description]/item:translate-y-0"
                >
                  <Icon style={`color:${colorOf(e.kind)}`} aria-hidden="true" />
                </Item.Media>
                <Item.Content>
                  <Item.Title class="truncate">{baseName(e.path)}</Item.Title>
                  <Item.Description class="flex items-center gap-[var(--sp-hair)] truncate">
                    {#if agentOf(e.path)}
                      <span
                        class="agent-dot"
                        style={`background:${dotColorOf(e.path)}`}
                        aria-hidden="true"
                      ></span>
                      {agentLabelOf(e.path)} ·
                    {/if}
                    {agoText(e.openedAt)}
                  </Item.Description>
                </Item.Content>
                <Item.Actions>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    data-testid="doc-app-recent-open"
                    aria-label={t().dock.docApp.open}
                    title={t().dock.docApp.open}
                    onclick={() => void openRecent(e.path)}
                  >
                    <Eye />
                  </Button>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    data-testid="doc-app-recent-folder"
                    aria-label={t().dock.docApp.revealInFolder}
                    title={t().dock.docApp.revealInFolder}
                    onclick={() => void revealPath(e.path)}
                  >
                    <FolderOpen />
                  </Button>
                </Item.Actions>
              </Item.Root>
            {/each}
          </Item.Group>
        {:else if recent.busy}
          <p class="empty-sub">{t().dock.docApp.recentLoading}</p>
        {:else if recent.lastError}
          <p class="empty-sub err">{t().dock.docApp.recentFailed(errText(recent.lastError))}</p>
        {:else}
          <!-- 空态 / 搜索无结果：居中大图标 + 一句话，一次说清（稿子状态二） -->
          <div class="empty-center">
            <span class="empty-big"><FileText class="size-6" aria-hidden="true" /></span>
            <p>
              {search.trim() ? t().dock.docApp.recentNoMatch : t().dock.docApp.recentEmpty}
            </p>
          </div>
        {/if}

        {#if workspaceError}
          <p class="empty-sub err" data-testid="doc-app-workspace-error">{workspaceError}</p>
        {/if}

        <!-- ③ 底部双按钮：打开文档（主）+ workspace（弱放右端，稿子 footbar） -->
        <div class="footbar">
          <Button size="sm" data-testid="doc-app-open" onclick={pick}>
            {t().dock.docApp.open}
          </Button>
          <span class="grow"></span>
          <Button
            variant="link"
            size="sm"
            class="workspace-link"
            data-testid="doc-app-open-workspace"
            disabled={!agentId}
            onclick={() => void openWorkspace()}
          >
            <FolderOpen class="size-4" aria-hidden="true" />
            {t().dock.docApp.openWorkspace}
          </Button>
        </div>
      </div>
    {:else if phase === "drift"}
      <!--
        表里**没有**这一档。六档全接了 ⇒ 真跑到这里说明契约漂了
        （`VIEWER_IDS` 加了项却没在 `VIEWERS` 里接）。说真话，别装成「文件坏了」。
        ⚠️ 这不是用户能修的（是我们的表漏了一档）⇒ 不归错误页，就一句实话。
      -->
      <p class="msg" data-testid="doc-app-unsupported">{t().viewer.unsupported}</p>
    {:else if phase === "viewer" && ViewerComp}
      <!--
        ⭐ 各档走**同一张表**（`viewerFor(kind)`）—— 跟外部窗口的 `ViewerApp`
        是同一份注册表、同一批组件。这里只是宿主不同（`docked = true`）。

        ⚠️ `<svelte:component>` 在 Svelte 5 里已废弃：直接用变量名当标签，
        首字母大写才会被当成组件。
      -->
      <ViewerComp {...viewerProps} />
    {:else if phase === "loading"}
      <!--
        ⭐ 真在加载（判据 = `doc-app-phase.ts` 的 loading 那两条）：
        `!kind`（还在问 docInfo）/ `busy`（还在读文件）/ `!ViewerComp`（组件 chunk 还在下）。
        ⚠️ 别显示成「空态」，那是错的：空态说的是「没选文件」。
      -->
      <ResidentState phase="loading" name={stateName} />
    {:else}
      <!--
        ⭐ **组件查到了、但数据没到位**（`nodata`）—— 组件在、`busy` 已假、`ready()` 还是假。

        这不是「正在读」（那就永远停在「读取中」）：`documentStore.close()`（右栏那个 ✕
        已经不给，但 store 仍可能被别处清）之后 `ready()` 恒假，而不会有任何东西
        再触发一次 load。说真话 + 给「重试」。静默的「读取中」比明确失败贵得多。
      -->
      <ResidentState
        phase="error"
        name={stateName}
        message={t().dock.docApp.notLoaded}
        onRetry={canRetry ? retryDoc : undefined}
        retryHint={t().dock.docApp.retryHint}
      />
    {/if}
  </div>
</div>

<style>
  .docapp {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
  }

  /* 把「⋯」推到右端。⚠️ 不用 `margin-left:auto` 在小屏上写第二次 —— 一个类一处判据 */
  .grow {
    flex: 1;
    min-width: 0;
  }

  /*
   * ⭐ **空态**（1468 号需求，2026-12-11 按设计稿回改）：三区结构
   *   ① 搜索栏独占一行  ② 最近打开列表 / 说明（自己滚）  ③ 底部双按钮贴底。
   * 它现在是「找回旧文档的入口」，不是一个邀请页。左对齐贴栏。
   */
  .empty {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: var(--sp-3) var(--sp-4);
    overflow: hidden;
  }

  /* ① 搜索栏：独占一行（稿子里「打开文档」按钮已挪到底部 footbar）。 */
  .empty-head {
    flex: 0 0 auto;
    padding-bottom: var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
  }

  /* ② 列表头：「最近打开 N」，跟稿子一致的一行弱标题。 */
  .listhead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--sp-3) var(--sp-2) var(--sp-1);
    font-size: var(--fs-meta);
    color: var(--text-4);
    letter-spacing: 0.02em;
  }
  .listhead .cnt {
    color: var(--text-3);
  }

  /*
   * ⚠️ Item.Group / Item.Media / Item.Root 的样式**全部走 class prop 的 utility**
   * （见模板），不写在这里的 scoped 块 —— scoped 选择器编译后带组件的 hash class，
   * 而 shadcn 子组件渲染的 div 上没有这个 hash ⇒ 规则静默不生效。上一版就是
   * `.recent-group{gap}` / `.kind-ico{size}` 写了没生效，computed 露出真相才抓到。
   * 唯一留在这里的 .agent-dot 是我自己模板里的原生 span，scoped 能命中。
   */
  .agent-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: 0 0 auto;
  }

  /* 空态 / 搜索无结果：居中大图标 + 一句话（稿子状态二）。 */
  .empty-center {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-3);
    text-align: center;
    padding: var(--sp-5);
  }
  .empty-big {
    width: 46px;
    height: 46px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--r-sm);
    border: 1px solid var(--border);
    background: var(--card);
    color: var(--text-5);
  }
  .empty-center p {
    margin: 0;
    max-width: 280px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .empty-sub {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .empty-sub.err {
    color: var(--danger);
    white-space: pre-wrap;
  }

  /*
   * ③ 底部双按钮：「打开文档」主按钮贴左，workspace 弱放右端。
   * 稿子里 footbar 是 --sunken 底色（不是透明）—— 那一层浅底本身就是
   * 「列表区到此为止」的分隔，比多画一条线更轻。补上它，别让底部飘着。
   */
  .footbar {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    flex: 0 0 auto;
    padding: var(--sp-3) var(--sp-4);
    border-top: 1px solid var(--border-soft);
    background: var(--sunken);
  }
  .workspace-link {
    gap: var(--sp-2);
  }

  /* viewer 的容器：各 viewer 自己决定怎么铺满它 */
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /*
   * ⭐ **页面区底**（2026-11-27 #1023）—— 纸浮在它上面。
   *
   * `--doc-bg` 是「比纸暗」的那一档，跟 pdf 的 `.pages` 同一个底（`DocViewer` 自己
   * 已经铺了它）⇒ pdf 那一档铺不铺看不见差别，md / txt / image 三档才靠它把
   * 纸的边缘托出来。
   *
   * ⚠️ **只在真有 viewer 时铺**（`data-paper`）：空态 / 报错 / 「读取中」也在
   * `.stage` 里，给它们也换一块深一档的底，是没要求过的观感变动。
   * 那几种状态一个像素都不该变。
   *
   * ⚠️ 别把它改成无条件 `background`：那就得为「没有文档时」再写一条覆盖规则
   * —— 两条规则抢同一个属性，谁赢看顺序，是隐形的优先级。
   */
  .stage[data-paper="1"] {
    background: var(--doc-bg);
    /*
     * ⭐ **纸四周留一圈底色**（2026-11-27 #1023 收尾）—— 没有它就只是「换了个背景」。
     *
     * ## 为什么必须有这一条
     *
     * 纸自己**没有横向 max-width**（#1023 同日改成跟容器走，见 `MarkdownView.svelte`
     * 里 `.md` 那段注释）⇒ 横向留白**完全由这里的 padding 提供**。它是纸与栏边
     * 之间那圈底色的唯一来源：没有它，纸两侧直接贴到栏边，阴影 `0 4px 18px`
     * 全被裁在纸外，屏幕上就是「一块白／深色矩形铺满右栏」。
     *
     * ⚠️ **改这一条会同时改 md / txt / image / html 四档的纸宽** —— 它就是「固定边距」
     * 那件事的唯一旋钮。横向从 `--sp-3` 提到 `--sp-4`（12 → 16）是 2026-11-27 用户
     * 验收时定的：纸宽放开之后，边距得稍宽一点才托得住阴影。
     *
     * ## 数字怎么来的（2026-11-27 第二次验收后改成四边相等）
     *
     * 用户当时的原话：**「md 纸张上下边距比左右两边粗... 希望能一样」**。
     *
     * 旧值是 `16 / 16 / 32`（上下不一致也不对称），而且 md / txt 外面还**各自叠加**了一份
     * `margin: var(--sp-4) 0`（在 `MarkdownView` / `PlainTextView` 里）⇒ 实测纸到栏边
     * 是 `32 / 16 / 48`，上下比左右粗一倍多。
     *
     * 现在：**四边同一个 token，且纸外距离只由这一处提供**。纸自己的 `margin` 已改成
     * `0`（那本来就是第二份来源，只是它只管上下，所以没人注意）。
     *
     * 为什么选 `--sp-4`（16）而不是 `--sp-5`（24）：它是上一轮用户验收时定下的横向值
     * ——「纸宽放开之后，边距得稍宽一点才托得住阴影」，而这个宽度已经够了。
     * ⇒ **横向宽度不变，只把上下收到同一个值**，用户看到的纸宽不会变。
     *
     * ⚠️ 代价（已知）：滚到底时纸下沿离栏底从 md 48 / txt 32 收到 16。
     * 如果哪天觉得贴得太近，改 `var(--sp-4) var(--sp-4) var(--sp-5)`（下边 24）——
     * 但那就不再是「四边一样」了。
     *
     * ⚠️ **必须是 `var(--sp-N)`，不能写字面量**（`16px`）——
     * `check:tokens` 的间距闸门会报「0 → 1 多了 1 处」并红掉 frontend 四闸门。
     * 第一版就是写死的 20/14/60，CI 上真红了一次（本地没设 `GATES_BLOCKING=1`，
     * 看到的只是报告模式，那是假绿）。
     *
     * ⚠️ 代价：默认 620 右栏下 md 内容宽减掉这 32px（左右各 16）。换来的是一张**看得出是纸**的东西。
     *
     * ## ⚠️ 它管不到 PDF，这是对的，别去「修平」
     *
     * `DocViewer` 的根是 `position: absolute`（`inset: 0` 贴着 padding box）⇒
     * **它压根看不见这条 padding**（实测：注入前后 `.pages` 都是 622、页宽 571）。
     * 而它的纸不需要这条 —— `.pages .page` 由 page-fit 居中，实测左右各 21.5 / 29.5，
     * 阴影本来就露得出来。反过来若为了「统一」把它改成 `static`，那是动 PDF 的
     * 分页与滚动（`90px` 底部留白被顶掉），收益为零、风险全在别人的功能上。
     *
     * ⇒ md / txt / image / html 四档在这里拿边，PDF 自己那套不动。
     */
    padding: var(--sp-4);
  }

  /*
   * ⭐ 工具栏动作失败浮条（2026-12-29）—— 同投屏 app 的 `.cast-nav-error`：
   * danger 底、一行原话、右侧 ✕。在流内（夹在顶栏和 stage 之间），**不顶掉**正文。
   */
  .action-error {
    display: flex;
    align-items: flex-start;
    gap: var(--sp-1);
    flex: none;
    padding: var(--sp-1) var(--sp-3);
    background: var(--danger-bg);
    border-bottom: 1px solid var(--danger-line);
    font-size: var(--fs-meta);
    line-height: 1.5;
    color: var(--danger);
  }

  .action-error-msg {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  /* ⚠️ `.msg.err` 已删：错误页改走 `ResidentState`（2026-12-29），那一行红字没地方画了 */
  .msg {
    margin: 0;
    padding: var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }
</style>
