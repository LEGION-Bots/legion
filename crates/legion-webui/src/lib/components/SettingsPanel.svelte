<script lang="ts">
  /**
   * 设置面板 —— **平台界面**（不是工作台；判据：能不能按会话路由）。
   *
   * ## 形态：覆盖层（v7 定稿，煊拍）
   *
   * 不占主区域 —— 主区域切走会让用户"不知道跑哪去了"；
   * 覆盖层盖在上面、关掉还在原处。Esc / 点遮罩 / 点 ✕ 都能关。
   *
   * ## 第一版范围（`docs/design/main/v7-settings-panel.html` 已定稿）
   *
   * - 只有「外观」这一栏有内容：**主题模式三态**（自动 / 浅色 / 深色）
   * - 左侧其余分类**只是样子**（灰的），真做哪个后续排期定
   * - ⚠️ **授权**那一栏先不做（煊：D14 授权表复杂，先把 settings panel 搭好）
   *
   * ## 本组件是**纯渲染**（AGENTS.md §2.3）
   *
   * 主题状态在 `$lib/theme/theme.svelte`（薄 store）+ `mode.ts`（纯函数，有单测）。
   * 这里只读 store、只渲染。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES, type ThemeMode } from "$lib/theme/mode";
  import { toolSummary } from "$lib/managers/tools";
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import { documentStore } from "$lib/document/store.svelte";

  let { open, onClose }: { open: boolean; onClose: () => void } = $props();

  const theme = getThemeStore();

  /**
   * ⭐ **平台工具集** —— 从平台读，**不是前端写死的**（2026-10-16，provider 第一跳）。
   *
   * 判据：**工具的定义权在平台**（`legion-core` 的 `PlatformToolset`），
   * 前端只是**消费者** ⇒ 加一条平台工具，这个界面**一行不用改**就多出一张卡。
   *
   * ⚠️ 骨架期：现在只有一条 `legion_theme`。快通道里由 mock 返回。
   */
  let platformTools = $state<ToolDescriptor[]>([]);

  onMount(async () => {
    try {
      const r = await ipc.call("listPlatformTools", {});
      platformTools = r.tools;
    } catch {
      // 拿不到就当没有 —— 设置界面不该因为一条 IPC 失败而整页崩
      platformTools = [];
    }
  });

  /**
   * 现在是哪一栏（纯视图状态）。
   *
   * ⚠️ 只有两栏有内容：外观 / 平台工具。其余仍是"样子"（灰的）。
   *
   * ⭐ **2026-10-17 煊定：这一栏专放「平台工具的设置」，不放日常操作。**
   * 操作入口（打开文档等）在 **dev 调试界面**；生产模式下调试界面整个不渲染。
   * 判据：**设置 ≠ 操作** —— 设置是"这个工具怎么配"，
   * 操作是"我现在要用它做件事"，两者的入口不该挤在一起。
   */
  let activeSection = $state<"appearance" | "tools">("appearance");

  /** Esc 关闭（纯视图行为 —— 什么时候关是界面的事，不是领域的事） */
  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && open) onClose();
  }

  // ─────────────────────── dev 调试区（只在 dev 渲染）───────────────────────

  /** `legion_theme` 模拟调用的回话（纯视图状态）。 */
  let agentSaid = $state("");

  /** `legion_show` 的调试状态（纯视图状态）。 */
  let docPath = $state("/tmp/docviewer-test.pdf");
  let docMsg = $state<{ text: string; error: boolean } | null>(null);
  let docBusy = $state(false);

  /**
   * 模拟 agent 调 `legion_theme`。
   *
   * 表达的是**语义**：agent 调的和人点的是**同一个实现**（`theme.set`）。
   * ⚠️ 现在直接调 store 是因为执行通路还没接；等 agent 接上，换成
   * 「agent → 平台 → 前端生效」的通路，**动作本身不变**。
   */
  function simulateAgentCall() {
    const next = THEME_MODES[(THEME_MODES.indexOf(theme.mode) + 1) % THEME_MODES.length];
    theme.set(next);
    agentSaid = t().settings.agentSaid(modeName(next));
  }

  /**
   * 执行 `legion_show({path})` —— 打开一份文档给用户看。
   *
   * ⚠️ 这条**跟 agent 调 tool 走同一个 `legion_core::document::show`**：
   * 一律开副本、原件永不被改。两个入口，一个实现。
   */
  async function openDoc() {
    const p = docPath.trim();
    if (!p || docBusy) return;
    docBusy = true;
    docMsg = null;
    try {
      await documentStore.show(p);
      const name = documentStore.info?.name ?? p;
      docMsg = { text: t().settings.docOpened(name, documentStore.info?.pages ?? 0), error: false };
      onClose();
    } catch (e) {
      docMsg = {
        text: t().settings.docOpenFailed(e instanceof Error ? e.message : String(e)),
        error: true,
      };
    } finally {
      docBusy = false;
    }
  }

  /** 模式下的人类可读名（三态按钮 / agent 回话都要用） */
  function modeName(m: ThemeMode): string {
    return m === "auto" ? t().settings.themeAuto : m === "light" ? t().settings.themeLight : t().settings.themeDark;
  }

</script>

<svelte:window onkeydown={onKey} />

{#if open}
  <!-- 点遮罩关闭（点面板内部不关 —— 所以判断 target 是不是遮罩本身） -->
  <div class="ov" data-testid="settings-overlay" onclick={(e) => e.target === e.currentTarget && onClose()} role="presentation">
    <div class="sheet" role="dialog" aria-label={t().settings.title} aria-modal="true">
      <div class="sh-head">
        <span class="sh-title">{t().settings.title}</span>
        <span class="sp"></span>
        <button class="x" data-testid="settings-close" title={t().settings.close} onclick={onClose}>✕</button>
      </div>

      <div class="sh-body">
        <!-- 左：分类（只有「外观」有内容，其余是样子） -->
        <nav class="snav">
          <div class="grp">{t().settings.groupInterface}</div>
          <button
            class="item"
            class:on={activeSection === "appearance"}
            onclick={() => (activeSection = "appearance")}
          ><span class="ic">◐</span>{t().settings.navAppearance}</button>
          <button class="item soon" disabled><span class="ic">⌨</span>{t().settings.navShortcut}<span class="tag">{t().settings.soon}</span></button>

          <div class="grp">{t().settings.groupPlatform}</div>
          <!-- ⭐ 平台工具（2026-10-17）：能看清单 + 能执行 -->
          <button
            class="item"
            class:on={activeSection === "tools"}
            data-testid="nav-tools"
            onclick={() => (activeSection = "tools")}
          ><span class="ic">◇</span>{t().settings.navTools}</button>
          <button class="item soon" disabled><span class="ic">⚙</span>{t().settings.navGeneral}<span class="tag">{t().settings.soon}</span></button>
          <button class="item soon" disabled><span class="ic">◈</span>{t().settings.navModel}<span class="tag">{t().settings.soon}</span></button>
          <!-- ⚠️ 授权先不做（煊：D14 授权表复杂，先搭好 panel 的样） -->
          <button class="item soon" disabled><span class="ic">⛨</span>{t().settings.navAuth}<span class="tag">{t().settings.soon}</span></button>

          <div class="grp">{t().settings.groupAbout}</div>
          <button class="item soon" disabled><span class="ic">ⓘ</span>{t().settings.navAbout}<span class="tag">{t().settings.soon}</span></button>
        </nav>

        <!-- 右：内容 -->
        <div class="main">
          {#if activeSection === "appearance"}
          <h2>{t().settings.navAppearance}</h2>
          <p class="sub">{t().settings.appearanceSub}</p>

          <div class="row">
            <div class="lab">
              <div class="t">{t().settings.themeMode}</div>
              <div class="d">{t().settings.themeAutoHint}</div>
            </div>
            <div class="seg" data-testid="theme-seg">
              {#each THEME_MODES as m (m)}
                <button
                  class:on={theme.mode === m}
                  data-mode={m}
                  onclick={() => theme.set(m)}
                >{modeName(m)}</button>
              {/each}
            </div>
          </div>

          <!-- 效果预览：让「主题」这个设置可见（不是抽象名字） -->
          <div class="prev">
            <span class="pv-lab">{t().settings.preview}</span>
            <div class="sw">
              <i style="background:var(--app-bg)"></i>
              <i style="background:var(--pane)"></i>
              <i style="background:var(--accent)"></i>
              <i style="background:var(--text-1)"></i>
            </div>
            <span class="pv-txt">{t().settings.previewText} <small>· {t().settings.previewSecondary}</small></span>
          </div>

          {:else}
          <!-- ════════ 平台工具 ════════ -->
          <h2>{t().settings.navTools}</h2>
          <p class="sub">{t().settings.toolsSub}</p>

          <!-- ⭐ 平台工具清单：**从平台读**（不是前端写死的） -->
          {#each platformTools as tool (tool.name)}
            <div class="tcard" data-testid="platform-tool" data-tool={tool.name}>
              <div class="tc-head">
                <span class="badge">{t().settings.toolBadge}</span>
                <code>{tool.name}</code>
                <span class="who">{t().settings.toolInherit}</span>
              </div>
              {#if tool.description}
                <!--
                  ⚠️ 显示的是**摘要**，不是全文。
                  理由：`description` 是给 **agent** 的说明书，可以很长、可以带
                  markdown（试过 `legion_show` 那段带 `##` 和 `**`，铺出来没法看）。
                  ⇒ 一份数据两种呈现：agent 拿全文，人看摘要（`toolSummary`）。
                    将来 ToolDescriptor 加了参数 schema，这里换成渲染签名。
                -->
                <div class="tc-body" title={tool.description}>{toolSummary(tool.description)}</div>
              {/if}
              <!-- ════════ ⭐ dev 调试区（只在 dev 构建里存在）════════

                   2026-10-17 煊定（看图定的）：**就在这里**，每张工具卡下面。
                   · dev 模式：显示这个工具的调试/执行按钮
                   · prod 模式：**整块不渲染**（不是灰掉）
                   判据是构建期 `DEV_MODE`（`import.meta.env.DEV`）。

                   为什么放在卡片里（而不是另做一个"开发面板"）：
                   看「这工具是什么」和「怎么试它」应该在同一处 ——
                   分到两个界面去，调试时还得来回翻。
               -->
              {#if DEV_MODE}
                <div class="st-dbg" data-testid="tool-debug">
                  <span class="st-dbg-tag">dev</span>

                  {#if tool.name === "legion_theme"}
                    <button
                      class="btn"
                      data-testid="simulate-agent"
                      onclick={simulateAgentCall}
                    >▶ {t().settings.tryTool}</button>
                    <span class="st-dbg-hint">
                      {agentSaid || t().settings.twoDoors}
                    </span>
                  {:else if tool.name === "legion_show"}
                    <input
                      class="st-dbg-input"
                      bind:value={docPath}
                      placeholder={t().settings.docPathPlaceholder}
                      onkeydown={(e) => e.key === "Enter" && openDoc()}
                    />
                    <button class="btn" data-testid="open-doc" onclick={openDoc} disabled={docBusy}>
                      ▶ {t().settings.openDoc}
                    </button>
                    <span class="st-dbg-hint">
                      {docMsg?.text ?? t().settings.showHint}
                    </span>
                  {:else}
                    <span class="st-dbg-hint">{t().settings.noDebugYet}</span>
                  {/if}
                </div>
              {/if}
            </div>
          {/each}
          {/if}

        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  /* ⚠️ 类名统一 `st-` 前缀：这个文件的样式跟全局 CSS 同处一个命名空间，
     前缀是防撞（v7 设计稿踩过 `.row` 撞 v6 的坑）。 */

  .ov {
    position: absolute;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: center;
    justify-content: center;
    /* ⭐ 用项目的遮罩 token（`--scrim`，浅/深各一档）——
       我原来凭手感配了 0.42，而项目**早就有**这个语义的 token。
       （同 AGENTS.md §2.4：散值要归到 token，不是新写一个） */
    background: var(--scrim);
    -webkit-backdrop-filter: blur(4px);
    backdrop-filter: blur(4px);
    animation: st-fade 0.18s ease-out;
  }

  @keyframes st-fade {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  .sheet {
    width: 1120px;
    height: 720px;
    /* ⭐ 面板尺寸 1120×720 —— **不按内容自动大小**（煊：留白就留白，以后会丰满） */
    max-width: calc(100% - 72px);
    max-height: calc(100% - 72px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--pane);
    border-radius: var(--r-pane);
    box-shadow:
      var(--shadow-pop),
      0 0 0 1px var(--border-strong);
    animation: st-rise 0.2s cubic-bezier(0.2, 0.8, 0.3, 1);
  }

  @keyframes st-rise {
    from {
      transform: translateY(8px) scale(0.99);
      opacity: 0.6;
    }
    to {
      transform: none;
      opacity: 1;
    }
  }

  .sh-head {
    flex: 0 0 50px;
    height: 50px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 14px 0 18px;
    border-bottom: 1px solid var(--border);
  }

  .sh-title {
    font-size: var(--fs-name);
    font-weight: var(--fw-medium);
    color: var(--text-1);
  }

  .sp {
    flex: 1;
  }

  .x {
    width: 26px;
    height: 26px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--text-3);
    font-size: var(--fs-meta);
    line-height: 1;
    cursor: pointer;
  }

  .x:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .sh-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .snav {
    flex: 0 0 196px;
    width: 196px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 12px 10px;
    border-right: 1px solid var(--border);
    overflow: auto;
  }

  .grp {
    padding: 9px 8px 6px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .item {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-body);
    text-align: left;
    cursor: pointer;
  }

  .item:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .item.on {
    background: var(--accent-soft);
    color: var(--accent-text);
    font-weight: var(--fw-medium);
  }

  .item.soon,
  .item.soon:hover {
    background: transparent;
    color: var(--text-5);
    cursor: default;
  }

  .ic {
    width: 15px;
    text-align: center;
  }

  .tag {
    margin-left: auto;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .main {
    flex: 1;
    min-width: 0;
    padding: 26px 30px 30px;
    overflow: auto;
  }

  .main h2 {
    margin: 0 0 4px;
    font-size: var(--fs-body);
    font-weight: var(--fw-medium);
    color: var(--text-1);
  }

  .sub {
    margin: 0 0 22px;
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 20px;
    padding: 14px 0;
  }

  .lab {
    flex: 1;
    min-width: 0;
  }

  .lab .t {
    font-size: var(--fs-body);
    color: var(--text-1);
  }

  .lab .d {
    margin-top: 3px;
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .seg {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
  }

  .seg button {
    padding: 5px 15px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-name);
    cursor: pointer;
    transition: background 0.12s, color 0.12s;
  }

  .seg button:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .seg button.on {
    background: var(--pane-2);
    color: var(--text-1);
    font-weight: var(--fw-medium);
  }

  .prev {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 12px;
    padding: 11px 14px;
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    background: var(--sunken);
  }

  .pv-lab {
    flex: 0 0 auto;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .sw {
    display: flex;
    gap: 6px;
  }

  .sw i {
    display: block;
    width: 26px;
    height: 26px;
    border-radius: 6px;
    /* ⚠️ 用 `--border-strong` 而不是 `--border` —— 前两格（app-bg / pane）
       在浅色下本来就接近白，淡边框下**看不出边界**（实测发现的）。 */
    box-shadow: 0 0 0 1px var(--border-strong);
  }

  .pv-txt {
    margin-left: auto;
    font-size: var(--fs-name);
    color: var(--text-1);
  }

  .pv-txt small {
    color: var(--text-3);
  }

  .tcard {
    margin-top: 18px;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--sunken-2);
  }

  .tc-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 9px;
    margin-bottom: 9px;
  }

  .badge {
    padding: 2px 7px;
    border: 1px solid var(--accent-line);
    border-radius: 5px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: var(--fs-meta);
  }

  .tc-head code {
    color: var(--text-1);
    font-family: var(--font-mono);
    font-size: var(--fs-body);
  }

  .who {
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  /**
   * 工具说明 —— 文字**来自平台**（`ToolDescriptor.description`）。
   * 现在用普通排版（不是等宽）：说明是自然语言，不是签名。
   * ⚠️ 将来 `ToolDescriptor` 加了参数 schema，这个块换成渲染签名（那时才用等宽）。
   */
  .tc-body {
    padding: 10px 12px;
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    background: var(--sunken);
    color: var(--text-2);
    font-size: var(--fs-meta);
    line-height: var(--lh-loose);
  }

  .tc-foot {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 11px;
  }

  .btn {
    padding: 5px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    background: var(--pane-2);
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .btn:hover {
    background: var(--hover);
  }

  .hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ── ⭐ dev 调试区（工具卡内部，只在 dev 构建里存在）──
   *
   * 视觉上跟"设置"部分拉开：虚线框 + 灰底 + 一个 dev 角标。
   * 目的：让人一眼看出"这块不是设置，是调试"。
   */
  .st-dbg {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: 12px;
    padding: 10px 12px;
    border: 1px dashed var(--border);
    border-radius: var(--r-sm);
    background: var(--sunken);
  }
  .st-dbg-tag {
    font-size: 10px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-4);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 1px 5px;
  }
  .st-dbg-input {
    flex: 1;
    min-width: 220px;
    padding: 5px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: var(--fs-meta);
  }
  .st-dbg-input::placeholder {
    color: var(--text-4);
  }
  .st-dbg-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .said {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    /* 现在它挂在工具卡**外面**（可能有多张卡）⇒ 跟上面拉开点 */
    margin-top: 14px;
    padding: 9px 12px;
    border: 1px solid var(--accent-line);
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    color: var(--text-2);
    font-size: var(--fs-name);
  }

  .said .av {
    display: flex;
    flex: 0 0 20px;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: var(--accent);
    color: var(--pane);
    font-size: var(--fs-meta);
    font-weight: var(--fw-medium);
  }
</style>
