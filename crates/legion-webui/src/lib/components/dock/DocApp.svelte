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
   */
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import { docApp } from "$lib/document/doc-app.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import { viewerFor } from "$lib/document/viewer-registry";
  import type { ViewerId } from "$lib/ipc/contract";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import { MoreHorizontal } from "@lucide/svelte";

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
   * ⚠️ **变量名大写**：Svelte 5 里小写标签会被当成 HTML 元素
   * （`<comp>` 就是造一个叫 `comp` 的未知标签，页面上什么也不画、控制台不报错）。
   */
  const ViewerComp = $derived(entry?.component ?? null);
  const viewerProps = $derived(entry?.props(true) ?? {});
  /** 数据到位了没（每档自己的判据，见 `VIEWERS[...].ready`）。 */
  const ready = $derived(entry ? entry.ready() : false);

  /** 已经加载出来的那一份（跟 `docApp.path` 可能短暂不同 —— 正在读文件时）。 */
  let loadedPath = $state<string | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  /** 菜单里那两个出口失败了要说 —— 点了没反应会被当成卡了。 */
  let actionError = $state<string | null>(null);

  const fileName = $derived(loadedPath ? baseName(loadedPath) : "");

  /** `docApp` 说要看某一份 ⇒ 读进来。`seq` 而不是 `path` 当依赖（同一份也能重读）。 */
  $effect(() => {
    // ⚠️ 显式读一下 seq，让 effect 依赖它（`docApp.path` 单读会在「同一份重开」时不触发）
    void docApp.seq;
    const p = docApp.path;
    if (p) void load(p);
  });

  /**
   * 读一份进来看。
   *
   * 三件事，顺序不能换：**问元信息 → 查表 → 按表里说的取数**。
   * 「取数」不在这里判（`v.load` 由每档自己给），所以这里没有 `if (kind …)`。
   */
  async function load(path: string): Promise<void> {
    error = null;
    actionError = null;
    kind = null;
    busy = true;
    loadedPath = path;
    try {
      const meta = await ipc.call("docInfo", { path });
      kind = meta.kind;
      const v = viewerFor(meta.kind);
      // ⚠️ `v` 为 null = 表里没有这一档。六七档全接了，所以这是**契约漂了**
      //    （`VIEWER_IDS` 加了一项却没接）—— 模板里那格兜底是告示牌，不是正常路径。
      if (v) await documentStore.loadExternal(meta, docApp.editing, v.load);
    } catch (e) {
      // ⚠️ `loadExternal` 失败会抛（它自己也 setStatus，那是给外部窗口的通道）。
      //    这里显示**右栏自己的**错误 —— 用户看的不是工具卡上的状态。
      error = t().dock.docApp.openFailed(errText(e));
    } finally {
      busy = false;
    }
  }

  /** 点「打开…」：系统选择框。**取消是正常的**（空数组），什么都不做。 */
  async function pick(): Promise<void> {
    try {
      // ⚠️ 不给 `filters`：右栏现在六档都能看（pdf / md / 图片 / 文本 / html），
      //    预设一个后缀白名单只会让用户找不到自己的文件。系统默认「所有文件」。
      const paths = await ipc.call("pickFiles", { multiple: false });
      const p = paths[0];
      if (!p) return;
      docApp.open(p);
    } catch (e) {
      error = t().dock.docApp.openFailed(errText(e));
    }
  }

  /**
   * ⭐ **在浏览器里打开这份**（#914 ②）。
   *
   * 为什么必须有这个按钮：用户点「在浏览器打开」= 他想要**大窗口**看同一份内容。
   * 走 `openInBrowser`（core 的 `show_external` 直通），不是 `openWithDefault`
   * —— 后者给 `file://`，md 在浏览器里会变成**源码**、pdf 会变成系统阅读器。
   *
   * ⚠️ 不经过 `showDoc`：那条会把 pdf/md 算成「该进右栏」⇒ 点了什么都不发生。
   */
  async function openInBrowser(): Promise<void> {
    if (!loadedPath) return;
    actionError = null;
    try {
      await ipc.call("openInBrowser", { path: loadedPath });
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

  /** 文件名（只显示名字，完整路径放 title —— 右栏窄）。 */
  function baseName(p: string): string {
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }
</script>

<div class="docapp" data-testid="dock-doc-app" data-has-doc={kind ? "1" : "0"}>
  <div class="bar">
    <span class="name" title={loadedPath ?? ""}>
      {#if busy}
        {t().dock.docApp.reading}
      {:else if loadedPath}
        {fileName}
      {:else}
        {t().dock.docApp.noDoc}
      {/if}
    </span>
    {#if loadedPath}
      <Button
        size="xs"
        variant="ghost"
        data-testid="doc-app-reload"
        onclick={() => loadedPath && load(loadedPath)}
        disabled={busy}
      >
        {t().dock.docApp.reload}
      </Button>
    {/if}
    {#if loadedPath}
      <!--
        ⭐ **两个出口收进菜单**（#914 ②），不摊在 bar 上。

        bar 已经有「重读」「打开…」，再加两个整宽按钮会把右栏 620px 的顶栏塞满
        （文件名要放得下）。而「在浏览器打开」「在文件夹里显示」都是**低频**动作 ——
        用 `ui/dropdown-menu`（shadcn 现成的），不手搓。
      -->
      <DropdownMenu.Root>
        <DropdownMenu.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              size="icon"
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
          <DropdownMenu.Item data-testid="doc-app-open-in-browser" onclick={openInBrowser}>
            {t().dock.docApp.openInBrowser}
          </DropdownMenu.Item>
          <DropdownMenu.Item data-testid="doc-app-reveal" onclick={reveal}>
            {t().dock.docApp.revealInFolder}
          </DropdownMenu.Item>
        </DropdownMenu.Content>
      </DropdownMenu.Root>
    {/if}
    <Button size="xs" variant="outline" data-testid="doc-app-open" onclick={pick}>
      {t().dock.docApp.open}
    </Button>
  </div>

  <div class="stage">
    {#if error}
      <p class="msg err" data-testid="doc-app-error">{error}</p>
    {:else if actionError}
      <p class="msg err" data-testid="doc-app-action-error">{actionError}</p>
    {:else if !loadedPath}
      <p class="msg hint" data-testid="doc-app-empty">{t().dock.docApp.empty}</p>
    {:else if ViewerComp && ready}
      <!--
        ⭐ 各档走**同一张表**（`viewerFor(kind)`）—— 跟外部窗口的 `ViewerApp`
        是同一份注册表、同一批组件。这里只是宿主不同（`docked = true`）。

        ⚠️ `<svelte:component>` 在 Svelte 5 里已废弃：直接用变量名当标签，
        首字母大写才会被当成组件。
      -->
      <ViewerComp {...viewerProps} />
    {:else if kind && !ViewerComp}
      <!--
        表里**没有**这一档。六档全接了 ⇒ 真跑到这里说明契约漂了
        （`VIEWER_IDS` 加了项却没在 `VIEWERS` 里接）。说真话，别装成「文件坏了」。
      -->
      <p class="msg" data-testid="doc-app-unsupported">{t().viewer.unsupported}</p>
    {:else if kind}
      <!--
        ⭐ **组件查到了、但数据没到位** —— 这跟「正在读」是两件事。

        以前它和「首帧，还没问出 kind」共用最后那个 `读取中…` 分支，后果是
        **永远停在「读取中…」**：`documentStore.close()`（右栏那个 ✕ 已经不给，
        但 store 仍可能被别处清）之后 `ready()` 恒假，而不会有任何东西再触发一次 load。

        说真话 + 指出出路（顶栏那个「重读」）。静默的「读取中」比明确失败贵得多。
      -->
      <p class="msg" data-testid="doc-app-no-data">{t().dock.docApp.notLoaded}</p>
    {:else}
      <!-- 还在问 `docInfo` / 数据还没到（首帧）—— 别显示成「空态」，那是错的 -->
      <p class="msg hint">{t().dock.docApp.reading}</p>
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
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    color: var(--text-1);
    /* ⚠️ 这里**不能**用 `direction: rtl` 来「保后缀」。
     *
     * 早期写法是 `direction: rtl`（注释写「长路径截前面、保后缀」），但有两个问题：
     * 1. 注释的意图已经不成立 —— 这个元素渲染的是 `baseName()` 的结果，
     *    只有名字没有目录，没有「前面」可截。
     * 2. 它是反作用：rtl 不只改对齐，还会让 Unicode 双向算法重排**字序**。
     *    `956-smoke.png` 会被渲染成 `smoke.png-956`，
     *    `2026-11-24-报告.pdf` 变成 `报告.pdf-2026-11-24`（真机 Chromium 实测）。
     *
     * 要保后缀就 elide 中间，别动 bidi 方向。
     */
    text-align: start;
  }

  /* viewer 的容器：各 viewer 自己决定怎么铺满它 */
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .msg {
    margin: 0;
    padding: var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .msg.err {
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
