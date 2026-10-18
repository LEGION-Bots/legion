<script lang="ts">
  /**
   * ⭐ **我的待办** —— 平台模块的第一个真实现（v10 设计稿）。
   *
   * ## 结构（v10 §2）
   *
   * ```text
   * ┌────────────────────────────────────┐
   * │ 我的待办              [筛选] [新建] │ ← 标题栏 42px（PlatformPanel 提供）
   * ├──────────┬─────────────────────────┤
   * │ 左树 244 │ 内容区                   │
   * │ 智能视图 │  · 点 smart → 列表       │
   * │ 分组→列表│  · 点 list  → 列表       │
   * │          │  · 点 group → 看板       │
   * └──────────┴─────────────────────────┘
   * ```
   *
   * ## ⚠️ 三层嵌套（v10 §2 明确警告）
   *
   * 外层已有侧栏（agent 列表 + 平台 nav），这里又有一层左树。
   * **两层左边栏必须视觉分开**：外层在 `--app-bg` 上，这层在 `--pane` 里靠右边框分隔。
   *
   * ## ⚠️ 状态在哪
   *
   * 选中项 / 筛选 / 数据全在 `todoStore`（组件卸载会丢 `$state`，那是 v9 的坑）。
   * 组件里只有**纯视图状态**（输入框内容、展开/收起）。
   */
  import { onMount } from "svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import {
    BOARD_COLUMNS,
    buildTree,
    dueLabel,
    groupByStatus,
    groupForListView,
    isAgentAssign,
    isOverdue,
    type TodoItem,
    type TodoSmartView,
  } from "./model";
  import { todoStore, type TodoSelection } from "./store.svelte";
  import { CHEVRON_ICON, GROUP_ICON, LIST_ICON, SMART_ICONS } from "./icons";

  // ⚠️ 「现在」只在挂载时取一次，别在渲染里反复取系统时间（会让 dueLabel 抖动）
  let nowMs = $state(Date.now());
  onMount(() => {
    nowMs = Date.now();
    void todoStore.refresh();
  });

  const tree = $derived(buildTree(todoStore.groups, todoStore.lists));

  /** 当前选中项的标题（内容区头部用） */
  const currentTitle = $derived.by(() => {
    const sel = todoStore.selection;
    if (sel.kind === "smart") return t().todo.views[sel.view];
    if (sel.kind === "list") {
      return todoStore.lists.find((l) => l.id === sel.id)?.name ?? "?";
    }
    return todoStore.groups.find((g) => g.id === sel.id)?.name ?? "?";
  });

  /**
   * 内容头的**分组色点** —— 同一个分组在树上和头上是同一个颜色，一眼能对上。
   *
   * ⚠️ 智能视图（任务/重要/…）**没有点** —— 它们不属于任何分组，
   * 硬给一个颜色会让用户以为那也是个组。
   */
  const dotVar = $derived.by(() => {
    const sel = todoStore.selection;
    if (sel.kind !== "list") return null;
    const list = todoStore.lists.find((l) => l.id === sel.id);
    if (!list?.groupId) return null;
    const idx = todoStore.groups.findIndex((g) => g.id === list.groupId);
    if (idx < 0) return null;
    // 只有四个色，超过就循环（第一版够用；真要多了再说）
    return `--grp-${(idx % 4) + 1}`;
  });

  /** 分组自己的色（树上那个四宫格图标用它） */
  function groupColorVar(groupId: string): string {
    const idx = todoStore.groups.findIndex((g) => g.id === groupId);
    return `--grp-${(idx % 4) + 1}`;
  }

  /** ⚠️ 计数：加载/错误态**不给数字**（还不知道有几条，不能谎报） */
  const countText = $derived.by(() => {
    if (todoStore.state === "loading" || todoStore.state === "error") return "";
    return t().todo.count(todoStore.items.length);
  });

  function isActive(sel: TodoSelection): boolean {
    const cur = todoStore.selection;
    if (cur.kind !== sel.kind) return false;
    if (cur.kind === "smart" && sel.kind === "smart") return cur.view === sel.view;
    if (cur.kind === "list" && sel.kind === "list") return cur.id === sel.id;
    if (cur.kind === "group" && sel.kind === "group") return cur.id === sel.id;
    return false;
  }

  // ── 新建（最简单的入口：标题栏一个按钮 → 行内输入）──
  /**
   * 哪些分组是**收起**的。
   *
   * ⚠️ 用「收起的集合」而不是「展开的集合」—— 默认全展开，
   * 空集合就是默认态，不需要初始化。
   */
  let collapsed = $state<Set<string>>(new Set());

  function toggleGroup(id: string) {
    const next = new Set(collapsed);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    collapsed = next;
  }

  /**
   * ⭐ **底部常驻输入框**（2026-10-18 煊拍板：去掉「+ 新建」按钮）。
   *
   * 判据：**新建是「持续输入」的行为，不是一次点击**。
   * 一个按钮点开、填、关，等于把「加一条」变成一次模式切换；
   * 常驻输入框则是「随时能加」—— 跟 Todoist / Things 一个手感。
   *
   * 交互：
   * - `Enter` 提交（**提交后保持焦点**，可以连着录好几条）
   * - `Esc` 清空当前草稿
   */
  let draft = $state("");
  let draftEl = $state<HTMLInputElement | null>(null);

  /**
   * 新建时**落到哪个列表**。
   *
   * | 当前视图 | 落点 |
   * |---|---|
   * | 在某个 list 里 | 就落那个 list |
   * | 在某个 group（看板） | ⚠️ **该组的第一个列表** —— 否则会变孤儿，看板里看不见，用户以为没成功 |
   * | 智能视图（任务/重要/…） | 孤儿条目（落在「任务」视图，这是 core 定的行为） |
   */
  function targetListId(): string | undefined {
    const sel = todoStore.selection;
    if (sel.kind === "list") return sel.id;
    if (sel.kind === "group") {
      const first = todoStore.lists.find((l) => l.groupId === sel.id);
      return first?.id;
    }
    return undefined;
  }

  /** 输入框的 placeholder —— 看板模式下要说清"进哪个列表" */
  const composePlaceholder = $derived.by(() => {
    const sel = todoStore.selection;
    if (sel.kind !== "group") return t().todo.actions.addItem;
    const first = todoStore.lists.find((l) => l.groupId === sel.id);
    return first ? t().todo.actions.addToList(first.name) : t().todo.actions.addNoList;
  });

  async function submitDraft() {
    const content = draft.trim();
    if (!content) return;

    await todoStore.createItem({
      content,
      listId: targetListId(),
    });
    draft = "";
    // ⚠️ 不清焦点：连着录是常见动作，每次都点一下输入框很烦
    draftEl?.focus();
  }

  function onDraftKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      void submitDraft();
    } else if (e.key === "Escape") {
      draft = "";
      draftEl?.blur();
    }
  }

  // ── 条目渲染（列表视图和看板共用的小组件级函数）──
  function assigneeLabel(item: TodoItem): string | null {
    if (!item.assignee) return null;
    if (item.assignee === "user") return t().todo.badge.me;
    const name = item.assignee.replace(/^agent:/, "");
    return name;
  }

  const smartViews: TodoSmartView[] = ["all", "starred", "planned", "assigned"];

</script>

<PlatformPanel title={t().todo.title}>

  <div class="tbody">
    <!-- ═══════ 左树（244px）══════ -->
    <nav class="tree" aria-label={t().todo.title}>
      <div class="tsec">{t().todo.sections.views}</div>
      {#each smartViews as v (v)}
        <button
          class="titem"
          class:on={isActive({ kind: "smart", view: v })}
          onclick={() => todoStore.select({ kind: "smart", view: v })}
        >
          <!-- ⚠️ 图标是设计稿的一部分（v10 §2）；用 {@html} 因为它是受信静态常量 -->
          <span class="ic">{@html SMART_ICONS[v]}</span>
          <span class="nm">{t().todo.views[v]}</span>
        </button>
      {/each}

      {#if tree.groups.length > 0}
        <div class="tsec">{t().todo.sections.groups}</div>
        {#each tree.groups as entry (entry.group.id)}
          {@const isOpen = !collapsed.has(entry.group.id)}
          <div class="tgrp-row">
            <!-- chevron 只负责折叠，**不负责选中** —— 两个动作分开，
                 否则用户想收起一个组就会把当前视图切走 -->
            <button
              class="chev"
              class:closed={!isOpen}
              onclick={() => toggleGroup(entry.group.id)}
              aria-label={entry.group.name}
            >
              {@html CHEVRON_ICON}
            </button>
            <button
              class="tgrp"
              class:on={isActive({ kind: "group", id: entry.group.id })}
              onclick={() => todoStore.select({ kind: "group", id: entry.group.id })}
            >
              <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
                {@html GROUP_ICON}
              </span>
              <span class="nm">{entry.group.name}</span>
              <span class="n">{entry.lists.length}</span>
            </button>
          </div>
          {#if isOpen}
            {#each entry.lists as l (l.id)}
              <button
                class="titem child"
                class:on={isActive({ kind: "list", id: l.id })}
                onclick={() => todoStore.select({ kind: "list", id: l.id })}
              >
                <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
                  {@html LIST_ICON}
                </span>
                <span class="nm">{l.name}</span>
                <span class="n">{l.openCount}</span>
              </button>
            {/each}
          {/if}
        {/each}
      {/if}

      {#if tree.ungrouped.length > 0}
        <div class="tsec">{t().todo.sections.ungrouped}</div>
        {#each tree.ungrouped as l (l.id)}
          <button
            class="titem"
            class:on={isActive({ kind: "list", id: l.id })}
            onclick={() => todoStore.select({ kind: "list", id: l.id })}
          >
            <span class="ic">{@html LIST_ICON}</span>
            <span class="nm">{l.name}</span>
            <span class="n">{l.openCount}</span>
          </button>
        {/each}
      {/if}
    </nav>

    <!-- ═══════ 内容区 ══════ -->
    <div class="content">
      <!-- 内容头 —— ⚠️ 操作放这里（不是面板头）：筛选和新建**作用于当前列表**，
           放在面板头会让按钮离内容很远（v10 设计稿就是这么分的） -->
      <div class="chead">
        {#if dotVar}<span class="cd" style="background:var({dotVar})"></span>{/if}
        <span class="ct">{currentTitle}</span>
        {#if countText}<span class="cc">{countText}</span>{/if}
        <span class="sp"></span>
        {#if todoStore.selection.kind === "list"}
          <div class="seg">
            <button class:on={!todoStore.includeDone} onclick={() => todoStore.setIncludeDone(false)}>
              {t().todo.actions.onlyOpen}
            </button>
            <button class:on={todoStore.includeDone} onclick={() => todoStore.setIncludeDone(true)}>
              {t().todo.actions.includeDone}
            </button>
          </div>
        {/if}
      </div>

      <!-- ⚠️ 内容区两种模式：
           列表/空/错误/加载 ⇒ 自己滚（cbody 有 overflow-y）
           看板 ⇒ 不滚，撑满（board-mode 把 overflow 关掉，让 .board 的 height:100% 生效）
           不做这个区分，看板就会"挂在半空中"（v10 踩过） -->
      <div class="cbody" class:board-mode={todoStore.selection.kind === "group" && todoStore.state !== "error"}>
      {#if todoStore.state === "error"}
        <!-- ⚠️ 错误态：如实报错 + 重试。**绝不假装成空列表** -->
        <div class="err">
          <div class="eh">{t().todo.errorTitle}</div>
          <div class="ed">{todoStore.error}</div>
          <div class="ehint">{t().todo.errorHint}</div>
          <div class="ea">
            <button class="btn" onclick={() => todoStore.refresh()}>{t().todo.actions.retry}</button>
          </div>
        </div>
      {:else if todoStore.state === "loading" && todoStore.items.length === 0}
        <div class="loading">{t().todo.loading}</div>
      {:else if todoStore.items.length === 0}
        <!-- 空态：一句话 + 一个动作（⚠️ 不画灰色假列表） -->
        <div class="empty">
          <h3>{t().todo.empty.title}</h3>
          <p>{t().todo.empty.body}</p>
          <div class="hint">
            {t().todo.empty.hint}<br />
            <code>{t().todo.empty.example}</code><br />
            {t().todo.empty.hintTail}
          </div>
        </div>
      {:else if todoStore.selection.kind === "group"}
        <!-- ═══ 看板视图（点 group）═══ -->
        {@const cols = groupByStatus(todoStore.items)}
        <div class="board">
          {#each BOARD_COLUMNS as col (col)}
            <div class="col" data-status={col}>
              <div class="col-h">
                <span class="dot" data-status={col}></span>
                {t().todo.boardColumns[col as "pending" | "doing" | "done"]}
                <span class="n">{cols[col].length}</span>
              </div>
              <div class="col-cards scroll">
                {#each cols[col] as item (item.id)}
                  <div class="card" class:done={item.status === "done"}>
                    <div class="ct2">{item.content}</div>
                    <div class="cm">
                      {#if item.starred}<span class="star">★</span>{/if}
                      {#if assigneeLabel(item)}<span class="asg">{assigneeLabel(item)}</span>{/if}
                      <span class="sp"></span>
                      {#if dueLabel(item.dueAt, nowMs, t().todo.due)}
                        <span class:overdue={isOverdue(item, nowMs)}>{dueLabel(item.dueAt, nowMs, t().todo.due)}</span>
                      {/if}
                    </div>
                  </div>
                {/each}
                {#if cols[col].length === 0}
                  <!-- ⚠️ 空列给一句虚线占位，不显示"0 项"灰字（那看着像坏了） -->
                  <div class="col-empty">—</div>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      {:else}
        <!-- ═══ 列表视图（点 smart / list）═══ -->
        {@const g = groupForListView(todoStore.items)}
        {#each [{ key: "doing", items: g.doing }, { key: "pending", items: g.pending }, { key: "done", items: g.done }] as grp (grp.key)}
          {#if grp.items.length > 0}
            <div class="grp">
              <div class="grp-h">
                {t().todo.groupHeadings[grp.key as "doing" | "pending" | "done"]}
                <span class="n">{grp.items.length}</span>
                <span class="ln"></span>
              </div>
              {#each grp.items as item (item.id)}
                <div class="row">
                  <button
                    class="ck"
                    class:done={item.status === "done"}
                    class:doing={item.status === "doing"}
                    onclick={() => todoStore.toggleDone(item)}
                    aria-label={item.content}
                  >
                    {#if item.status === "done"}✓{/if}
                  </button>
                  <div class="rx">
                    <div class="rt" class:done={item.status === "done"}>{item.content}</div>
                    <div class="rm">
                      {#if item.starred}<span class="star">★</span>{/if}
                      {#if item.status === "doing" && isAgentAssign(item.assignee)}
                        <span class="doing-tag">
                          {t().todo.doingBy(assigneeLabel(item) ?? "")}
                        </span>
                      {:else if assigneeLabel(item)}
                        <span class="asg">{assigneeLabel(item)}</span>
                      {/if}
                      {#if item.createdBy !== "user"}
                        <span class="by">
                          {t().todo.badge.createdByAgent(item.createdBy.replace(/^agent:/, ""))}
                        </span>
                      {/if}
                      {#if dueLabel(item.dueAt, nowMs, t().todo.due)}
                        <span class:overdue={isOverdue(item, nowMs)}>{dueLabel(item.dueAt, nowMs, t().todo.due)}</span>
                      {/if}
                    </div>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        {/each}
      {/if}
      </div>

      <!--
        ⭐ 底部常驻输入框 —— **跟聊天输入框一个形状**（2026-10-18 煊定）：
        input 无边框（融进面板底色）+ 右侧一个圆形 ↑ 按钮。

        判据：同一个 app 里「输入 + 提交」不该有两套长相。
        聊天那边是 `.input{border:0;background:transparent}` + `.round.send`，这里照抄。

        ⚠️ ↑ 按钮**必须真能点** —— 点了没反应是欺骗。它是「Enter 的鼠标版」。
        Enter 这个提示放在 `title` 里（hover 才出），不占视觉位置。
      -->
      <div class="compose">
        <input
          bind:this={draftEl}
          bind:value={draft}
          onkeydown={onDraftKey}
          placeholder={composePlaceholder}
          aria-label={t().todo.actions.addItem}
        />
        <button
          class="round"
          class:armed={draft.trim().length > 0}
          onclick={submitDraft}
          disabled={draft.trim().length === 0}
          aria-label={t().todo.actions.submit}
          title={t().todo.actions.submitHint}
        >
          ↑
        </button>
      </div>
    </div>
  </div>
</PlatformPanel>

<style>
  /* ═══════ 主体：左树 | 内容 ═══════ */
  .tbody {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  /* ═══════ 左树 ═══════
     ⚠️ 这是**第二层**左栏（外层还有 sidebar）。必须靠 `--pane` 背景 + 右边框
     跟外层分开，否则用户会以为有两个导航。 */
  .tree {
    width: 244px;
    flex: 0 0 244px;
    border-right: 1px solid var(--border-soft);
    padding: 10px 8px;
    overflow-y: auto;
    /**
     * ⚠️ 必须是 flex 容器 —— 里面的条目要「撑满整行」（点击区域够大、选中背景拉满）。
     * 不是 flex 容器时 `flex: 1` 完全无效，button 退化成内容宽度，
     * 点右边空白处点不中（实测踩过）。
     */
    display: flex;
    flex-direction: column;
    align-items: stretch;
  }

  .tsec {
    font-size: var(--fs-label);
    color: var(--text-5);
    letter-spacing: 0.06em;
    padding: 10px 8px 5px;
  }

  /* ⚠️ 分组行 = chevron（折叠）+ 主按钮（选中），**两个动作分开**：
     想收起一个组不该把当前视图切走。 */
  .tgrp-row {
    display: flex;
    align-items: center;
    gap: 1px;
    width: 100%;
  }

  /* 在分组行里，主按钮吃掉 chevron 之外的宽度 */
  .tgrp-row .tgrp {
    flex: 1;
    width: auto;
  }

  .chev {
    width: 17px;
    height: 17px;
    flex: 0 0 17px;
    display: grid;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--text-5);
    cursor: pointer;
    transition: transform 120ms ease;
  }

  .chev :global(svg) {
    width: 10px;
    height: 10px;
  }

  .chev:hover {
    background: var(--hover);
    color: var(--text-2);
  }

  /* 收起时箭头转 -90°（朝右） */
  .chev.closed {
    transform: rotate(-90deg);
  }

  .titem,
  .tgrp {
    width: 100%;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border-radius: var(--r-sm);
    border: 1px solid transparent;
    background: transparent;
    cursor: pointer;
    text-align: left;
    font: inherit;
    font-size: var(--fs-name);
    color: var(--text-2);
  }

  /* ── 图标位（16px，跟设计稿一致）── */
  .ic {
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
    display: grid;
    place-items: center;
    color: var(--text-4);
  }

  .ic :global(svg) {
    width: 15px;
    height: 15px;
  }

  /* ⚠️ **不要**在选中时把图标改成 accent 色 —— 那样分组色就丢了，
     而分组色的全部意义是"树上和头上是同一个颜色"。
     选中靠背景 + 文字色表达就够了。 */
  .titem.on .nm,
  .tgrp.on .nm {
    font-weight: var(--fw-strong);
  }

  .titem:hover,
  .tgrp:hover {
    background: var(--hover);
  }

  .titem.on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
    font-weight: var(--fw-medium);
  }

  .tgrp.on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
    font-weight: var(--fw-strong);
  }

  /**
   * 列表比分组缩进一级（chevron 的宽度 + 一点）—— 层级一眼看得出。
   * ⚠️ 只给 margin，**不给 width**：父级是 column flex + stretch，
   * 宽度会自己扣掉 margin。写 `calc(100% - 18px)` 反而会跟 stretch 打架。
   */
  .titem.child {
    margin-left: 18px;
    width: auto;
  }

  .nm {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .n {
    font-size: var(--fs-meta);
    color: var(--text-5);
    font-variant-numeric: tabular-nums;
  }

  .titem.on .n,
  .tgrp.on .n {
    color: var(--accent);
  }

  /* ═══════ 内容区 ═══════ */
  /* ⚠️ 自己**不滚** —— 滚动下沉到 .cbody。
     否则看板的 `height:100%` 会算在一个"内容高度"上，列就撑不满。 */
  .content {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  /**
   * 列表 / 空态 / 错误 / 加载：在这里滚。
   *
   * ⚠️ **不给 padBottom** —— 底部留白归 `.compose` 的 `padTop`。
   * 两处都留会叠成"空两块"（实测：上面 16px、下面 42px，视觉重心坠下去）。
   */
  .cbody {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  /* 看板：不滚，撑满剩余高度 */
  .cbody.board-mode {
    overflow: hidden;
  }

  .chead {
    display: flex;
    align-items: center;
    gap: 9px;
    /* padTop 16 / padBottom 12 —— 跟底部 compose 的 padTop 12 对齐 */
    padding: 16px 18px 12px;
  }

  /* 分组色点 —— 跟左边树上的图标同色，能对上 */
  .cd {
    width: 8px;
    height: 8px;
    flex: 0 0 8px;
    border-radius: 50%;
  }

  .chead .sp {
    flex: 1;
  }

  .ct {
    font-size: 15px;
    font-weight: var(--fw-strong);
  }

  .cc {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ═══════ 工具条 ═══════ */
  .seg {
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-sm);
    background: var(--sunken);
    border: 1px solid var(--border);
  }

  .seg button {
    padding: 3px 10px;
    border: 0;
    border-radius: calc(var(--r-sm) - 2px);
    background: transparent;
    color: var(--text-3);
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .seg button.on {
    background: var(--pane-2);
    color: var(--text-1);
    font-weight: var(--fw-medium);
  }

  .btn {
    padding: 5px 12px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  /* ═══════ 底部常驻输入框 ═══════
     ⚠️ 它**不在** .cbody 里（那个会滚）—— 固定在内容区底部，
     滚列表时输入框不动。

     ⭐ **跟聊天输入框一个形状**（2026-10-18 煊定）：
        input 无边框（融进面板底色）+ 右侧圆形 ↑ 按钮。
        判据：同一个 app 里「输入 + 提交」不该有两套长相。
        （对照 `ChatPane.svelte` 的 `.composer` / `.input` / `.round.send`）

     ⭐ 间距对齐（2026-10-18 煊指出「看板下方跟输入框没有空隙」）：
        - `margin-top: 12px` ⇒ 上方内容（含看板那三个**有实底的列**）跟分隔线之间留出呼吸
        - `padding-top: 12px` ⇒ 分隔线到输入框
        - `padding-bottom: 16px` ⇒ 输入框到面板边缘
        看板列是带背景/边框/圆角的实体块，直接贴到分隔线上会显得"挤死"；
        列表行是透明的，多这 12px 也不难看 —— 所以统一加，不按视图分。 */
  .compose {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
    padding: 12px 18px 16px;
    border-top: 1px solid var(--border-soft);
  }

  /* ⚠️ **无边框** —— 融进面板背景，不要"框里的输入框" */
  .compose input {
    flex: 1;
    min-width: 0;
    padding: 7px 0;
    border: 0;
    background: transparent;
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-body);
    outline: none;
  }

  .compose input::placeholder {
    color: var(--text-5);
  }

  /* 圆形按钮 —— 照抄 ChatPane 的 `.round` / `.round.send` */
  .round {
    flex: 0 0 auto;
    width: var(--sz-round);
    height: var(--sz-round);
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-3);
    font-size: var(--fs-body);
    display: grid;
    place-items: center;
    cursor: pointer;
    transition:
      background 120ms ease,
      border-color 120ms ease,
      color 120ms ease;
  }

  /* 有草稿 ⇒ 亮起来（告诉用户"现在能提交了"） */
  .round.armed {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  /**
   * 空闲态（没草稿）。
   *
   * ⚠️ **不能太淡** —— 这个按钮的**主要作用是提示「这里能新建、按 Enter 就行」**
   * （煊 2026-10-18 要的）。`opacity: .4` 实测在深色面板上几乎看不见 ⇒ 提示失效。
   * 取 .55：明显比 armed 暗，但轮廓清楚可见。`cursor: default` 表示"现在点了没用"。
   */
  .round:disabled {
    opacity: 0.55;
    cursor: default;
  }

  /* ═══════ 列表视图 ═══════ */
  .grp {
    padding: 0 18px;
    margin-top: 12px;
  }

  .grp-h {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-meta);
    color: var(--text-4);
    letter-spacing: 0.04em;
    padding: 0 2px 7px;
  }

  .grp-h .ln {
    flex: 1;
    height: 1px;
    background: var(--border-soft);
  }

  .row {
    display: flex;
    align-items: flex-start;
    gap: 11px;
    padding: 11px 12px;
    border-radius: var(--r-item);
    border: 1px solid transparent;
  }

  .row:hover {
    background: var(--hover);
    border-color: var(--border);
  }

  .ck {
    width: 17px;
    height: 17px;
    flex: 0 0 17px;
    margin-top: 1px;
    border-radius: 50%;
    border: 1.5px solid var(--border-hi);
    background: transparent;
    display: grid;
    place-items: center;
    font-size: 10px;
    color: transparent;
    cursor: pointer;
    padding: 0;
  }

  .ck.done {
    background: var(--ok);
    border-color: var(--ok);
    color: var(--pane);
  }

  .ck.doing {
    border-color: var(--accent);
    border-style: dashed;
  }

  .rx {
    flex: 1;
    min-width: 0;
  }

  .rt {
    font-size: var(--fs-body);
    color: var(--text-1);
    line-height: 1.5;
  }

  .rt.done {
    color: var(--text-4);
    text-decoration: line-through;
  }

  .rm {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 4px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .star {
    color: var(--accent);
  }

  .asg {
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--sunken);
    border: 1px solid var(--border);
    color: var(--text-2);
    font-size: var(--fs-label);
  }

  .doing-tag {
    color: var(--accent);
    font-size: var(--fs-label);
  }

  .by {
    padding: 0 5px;
    border-radius: 4px;
    background: var(--sunken);
    border: 1px solid var(--border);
    font-size: var(--fs-label);
  }

  .overdue {
    color: var(--danger);
  }

  /* ═══════ 看板视图 ═══════ */
  .board {
    display: flex;
    gap: 12px;
    /**
     * ⚠️ **不给 padBottom** —— 底部留白归 `.compose` 的 `padTop`。
     * 实测旧值：标题→列顶 10px，列底→输入框 26px（board 14 + compose 12）
     * ⇒ 视觉上下面空得多（煊指出）。
     */
    padding: 0 18px;
    align-items: stretch;
    /* ⚠️ 撑满剩余高度 —— 父级 `.cbody.board-mode` 已经给了确定高度 */
    height: 100%;
  }

  .col {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-pane);
    padding: 10px;
    height: 100%;
  }

  .col-h {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 2px 4px 9px;
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .col-h .n {
    margin-left: auto;
    color: var(--text-5);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-4);
  }

  .dot[data-status="doing"] {
    background: var(--accent);
  }

  .dot[data-status="done"] {
    background: var(--ok);
  }

  .col-cards {
    display: flex;
    flex-direction: column;
    gap: 8px;
    overflow-y: auto;
    min-height: 0;
    flex: 1;
  }

  .card {
    background: var(--pane-2);
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    padding: 10px 11px;
  }

  .card .ct2 {
    font-size: var(--fs-body);
    color: var(--text-1);
    line-height: 1.45;
  }

  .card.done .ct2 {
    color: var(--text-4);
    text-decoration: line-through;
  }

  .card .cm {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 8px;
    font-size: var(--fs-label);
    color: var(--text-4);
  }

  .card .cm .sp {
    flex: 1;
  }

  .col-empty {
    font-size: var(--fs-meta);
    color: var(--text-5);
    text-align: center;
    padding: 18px 0;
    border: 1px dashed var(--border);
    border-radius: var(--r-sm);
  }

  /* ═══════ 空态 / 错误态 / 加载 ═══════ */
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 44px 20px;
  }

  .empty h3 {
    font-size: 14.5px;
    font-weight: var(--fw-strong);
    margin-bottom: 7px;
  }

  .empty p {
    font-size: var(--fs-body);
    color: var(--text-3);
    line-height: 1.7;
    max-width: 380px;
    margin-bottom: 18px;
  }

  .empty .hint {
    margin-top: 18px;
    font-size: var(--fs-meta);
    color: var(--text-5);
    line-height: 1.8;
  }

  .empty .hint code {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--accent);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    border-radius: 4px;
    padding: 1px 5px;
  }

  .err {
    margin: 24px 18px 0;
    padding: 16px 18px;
    border-radius: var(--r-pane);
    border: 1px solid var(--danger-line);
    background: var(--danger-bg);
  }

  .err .eh {
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    color: var(--danger);
  }

  .err .ed {
    font-size: var(--fs-meta);
    color: var(--text-2);
    line-height: 1.7;
    margin-top: 8px;
    font-family: var(--font-mono);
  }

  .err .ehint {
    font-size: var(--fs-meta);
    color: var(--text-3);
    margin-top: 6px;
  }

  .err .ea {
    margin-top: 13px;
  }

  .loading {
    padding: 40px;
    text-align: center;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }
</style>
