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
  import { GROUP_ICON, LIST_ICON, NEW_GROUP_ICON, SMART_ICONS } from "./icons";

  // ⚠️ 「现在」只在挂载时取一次，别在渲染里反复取系统时间（会让 dueLabel 抖动）
  let nowMs = $state(Date.now());
  onMount(() => {
    nowMs = Date.now();
    void todoStore.refresh();
  });

  const tree = $derived(buildTree(todoStore.groups, todoStore.lists));

  // ── 左树底部的「新建」区（MS To Do 的做法）──
  //
  // 判据：**新建列表/组是低频动作，不配常驻输入框**（跟「新建条目」不同 ——
  // 那是高频的，所以底部常驻一个输入框）。这里是「点一下 → 就地变输入框」。
  let creating = $state<"list" | "group" | null>(null);
  // ⚠️ 变量名别叫 `draft` —— 底部「新建条目」的输入内容已经叫这个了（重名会 svelte-check 报错）
  let newName = $state("");
  /** 提交中：防连点 + 按钮禁用（新建是写库，重复提交会造出两条同名） */
  let submitting = $state(false);
  /**
   * 写库失败的原文。
   *
   * ⚠️ **不许静默失败**：成功是常态，所以错误只在真出错时出现；
   * 但一旦出错必须让人看见 —— 点了没反应 = 用户反复点 = 造出重复数据。
   */
  let writeError = $state<string | null>(null);

  function beginCreate(kind: "list" | "group") {
    creating = kind;
    newName = "";
  }

  function cancelCreate() {
    creating = null;
    newName = "";
  }

  async function submitCreate() {
    const name = newName.trim();
    if (!name || submitting) return;
    submitting = true;
    try {
      if (creating === "list") await todoStore.createList(name);
      else if (creating === "group") await todoStore.createGroup(name);
      // ⚠️ 提交后**不退出输入态**，清空接着录 —— 跟底部新建条目保持一致
      newName = "";
      writeError = null;
    } catch (e) {
      // ⚠️ 保留 `newName`（不清空）：用户刚打的字不能白费
      writeError = e instanceof Error ? e.message : String(e);
    } finally {
      submitting = false;
    }
  }

  /** 当前选中项的标题（内容区头部用） */
  const currentTitle = $derived.by(() => {
    const sel = todoStore.selection;
    if (sel.kind === "smart") return t().todo.views[sel.view];
    return todoStore.lists.find((l) => l.id === sel.id)?.name ?? "?";
  });

  /**
   * ⭐ **所有视图都能切 list / board、都能切「只看未结束 / 看全部」**。
   *
   * ## 为什么不再区分（2026-10-19 改，原本 `= selection.kind === "list"`）
   *
   * 旧的判据是「只有选中列表时才有两种呈现方式，智能视图是跨列表的」。
   * 但按 Redmine 模型：**`todo_item` 是唯一实体，视图只是「一次 query」** ——
   * 「任务」不过是 `/all` 那个 query，「某个列表」不过是 `/list_id=X` 那个 query，
   * **返回的是同一种东西（TodoItem[]）**，凭什么一个能看板一个不能。
   *
   * ⇒ 现在**一份逻辑通吃**：分组、看板、筛选对任何 query 结果都成立。
   * 组件里因此**不需要知道"选中的是什么类型"** —— 少一个分支就少一处漂移。
   */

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
   * | 在某个 list 里（列表或看板模式都是） | 就落那个 list |
   * | 智能视图（任务/重要/…） | 孤儿条目（落在「任务」视图，这是 core 定的行为） |
   */
  function targetListId(): string | undefined {
    const sel = todoStore.selection;
    return sel.kind === "list" ? sel.id : undefined;
  }

  async function submitDraft() {
    const content = draft.trim();
    if (!content) return;

    try {
      await todoStore.createItem({
        content,
        listId: targetListId(),
      });
      draft = "";
      writeError = null;
      // ⚠️ 不清焦点：连着录是常见动作，每次都点一下输入框很烦
      draftEl?.focus();
    } catch (e) {
      // ⚠️ 不许静默失败：写库失败时用户点了没反应 ⇒ 会反复点、造重复数据。
      // 保留草稿（不清空），否则用户刚打的字白费。
      writeError = e instanceof Error ? e.message : String(e);
    }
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
    <!--
      左栏 = 「可滚的树」+「固定的新建区」。
      ⚠️ 滚动的责任下沉到 `.tnav`：`.tree` 自己不再滚，
      否则底部按钮会跟着列表一起被滚走（MS To Do 里它是钉住的）。
    -->
    <nav class="tree" aria-label={t().todo.title}>
      <div class="tnav">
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
          <!--
            ⭐ 整行点击 = 展开/收起（2026-10-18 煊定）。
            箭头由 `::after` 画在**最右端**，只是视觉指示 ——
            不再是一个 17px 的小按钮（那种"点不到"的体验很差）。
          -->
          <button
            class="tgrp"
            class:closed={!isOpen}
            onclick={() => toggleGroup(entry.group.id)}
            aria-expanded={isOpen}
          >
            <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
              {@html GROUP_ICON}
            </span>
            <span class="nm">{entry.group.name}</span>
            <span class="n">{entry.lists.length}</span>
          </button>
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
      </div>
      <!-- ═══ 底部新建区（学 MS To Do：钉在左栏最下面）═══
           [＋ 新建列表] [⊞]
           ⚠️ 点一下就地变输入框，不弹窗、不跳页 —— 新建这种动作越轻越好 -->
      <div class="tnew">
        {#if creating}
          <div class="tnew-in">
            <input
              class="tnew-input"
              type="text"
              bind:value={newName}
              placeholder={creating === "list"
                ? t().todo.actions.newListPlaceholder
                : t().todo.actions.newGroupPlaceholder}
              aria-label={creating === "list"
                ? t().todo.actions.newList
                : t().todo.actions.newGroup}
              onkeydown={(e) => {
                if (e.key === "Enter") void submitCreate();
                else if (e.key === "Escape") cancelCreate();
              }}
            />
            <button
              class="tnew-ok"
              disabled={!newName.trim() || submitting}
              onclick={() => void submitCreate()}
              title="Enter"
            >
              {t().todo.actions.createConfirm}
            </button>
            <button class="tnew-x" onclick={cancelCreate} title="Esc">
              {t().todo.actions.createCancel}
            </button>
          </div>
        {:else}
          <button class="tnew-btn" onclick={() => beginCreate("list")}>
            <span class="plus">＋</span>{t().todo.actions.newList}
          </button>
          <!-- 组：图标按钮（宽度紧，跟 MS To Do 一样只用图标 + 无障碍名） -->
          <button
            class="tnew-btn icon"
            onclick={() => beginCreate("group")}
            title={t().todo.actions.newGroup}
            aria-label={t().todo.actions.newGroup}
          >
            {@html NEW_GROUP_ICON}
          </button>
        {/if}
        {#if writeError}
          <!-- ⚠️ 写库失败必须看得见（点完没反应 = 用户会反复点，造出重复数据） -->
          <div class="tnew-err" role="alert">{writeError}</div>
        {/if}
      </div>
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
        <!-- ⭐ 视图切换 + 筛选 —— **任何视图都有**（v9 规范：操作归内容头）
             ⚠️ 不再 `{#if canToggleView}` 包起来：按 Redmine 模型，
                「任务」和「某个列表」返回的是同一种东西（TodoItem[]），
                凭什么一个能切看板一个不能。一份逻辑通吃。 -->
        <div class="seg">
          <button
            class:on={todoStore.viewMode === "list"}
            onclick={() => todoStore.setViewMode("list")}
          >
            {t().todo.viewsMode.list}
          </button>
          <button
            class:on={todoStore.viewMode === "board"}
            onclick={() => todoStore.setViewMode("board")}
          >
            {t().todo.viewsMode.board}
          </button>
        </div>
        <div class="seg">
          <button class:on={!todoStore.includeDone} onclick={() => todoStore.setIncludeDone(false)}>
            {t().todo.actions.onlyOpen}
          </button>
          <button class:on={todoStore.includeDone} onclick={() => todoStore.setIncludeDone(true)}>
            {t().todo.actions.includeDone}
          </button>
        </div>
      </div>

      <!-- ⚠️ 内容区两种模式：
           列表/空/错误/加载 ⇒ 自己滚（cbody 有 overflow-y）
           看板 ⇒ 不滚，撑满（board-mode 把 overflow 关掉，让 .board 的 height:100% 生效）
           不做这个区分，看板就会"挂在半空中"（v10 踩过） -->
      <div class="cbody" class:board-mode={todoStore.viewMode === "board" && todoStore.state !== "error"}>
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
        <!--
          空态：一句话 + 一个动作（⚠️ 不画灰色假列表）。

          ⭐ 2026-10-19：**三种空不是一回事**，别用同一句话糊弄：
          1. 全局一条都没有 ⇒ 教用户怎么开始（引导跟 agent 说）
          2. 某个列表是空的 ⇒ 「这个列表还是空的」（用户刚新建完就是这个）
          3. 智能视图没有命中 ⇒ 「这里没有符合条件的」（不是"你没有待办"）
        -->
        <div class="empty">
          {#if todoStore.selection.kind === "list"}
            <h3>{t().todo.emptyList}</h3>
            <p>{t().todo.actions.submitHint}</p>
          {:else if todoStore.selection.view !== "all"}
            <h3>{t().todo.emptySmart}</h3>
          {:else}
            <h3>{t().todo.empty.title}</h3>
            <p>{t().todo.empty.body}</p>
            <div class="hint">
              {t().todo.empty.hint}<br />
              <code>{t().todo.empty.example}</code><br />
              {t().todo.empty.hintTail}
            </div>
          {/if}
        </div>
      {:else if todoStore.viewMode === "board"}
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
        <!-- ═══ 列表视图（点 smart / list —— 同一套）═══ -->
        {@const g = groupForListView(todoStore.items)}
        <!-- ⚠️ 四组都要列出来。`cancelled` 只有在「看全部」时才查得到，
             但**查到了就必须画**（否则就是查了不显示 = 静默丢弃） -->
        {#each [{ key: "doing", items: g.doing }, { key: "pending", items: g.pending }, { key: "done", items: g.done }, { key: "cancelled", items: g.cancelled }] as grp (grp.key)}
          {#if grp.items.length > 0}
            <div class="grp">
              <div class="grp-h">
                {t().todo.groupHeadings[grp.key as "doing" | "pending" | "done" | "cancelled"]}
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
      {#if writeError}
        <!-- ⚠️ 新建条目失败也得看得见 —— 用户注意力在内容区底部，别只在左栏报 -->
        <div class="write-err" role="alert">{writeError}</div>
      {/if}
      <div class="compose">
        <input
          bind:this={draftEl}
          bind:value={draft}
          onkeydown={onDraftKey}
          placeholder={t().todo.actions.addItem}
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
    /**
     * ⚠️ 必须是 flex 容器 —— 里面的条目要「撑满整行」（点击区域够大、选中背景拉满）。
     * 不是 flex 容器时 `flex: 1` 完全无效，button 退化成内容宽度，
     * 点右边空白处点不中（实测踩过）。
     *
     * ⚠️ 2026-10-19：**滚动责任下沉到 `.tnav`**（底部新建区要钉住不滚）。
     * `.tree` 自己不再 `overflow-y: auto` —— 否则底部按钮会跟着树一起被滚走。
     */
    display: flex;
    flex-direction: column;
    align-items: stretch;
    min-height: 0;
  }

  /** 可滚动的树（占满剩余高度）。同样要是 flex column + stretch（同上那条坑）。 */
  .tnav {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: stretch;
  }

  /* ═══ 左树底部：新建列表 / 新建组 ═══
     学 MS To Do：钉在最下面，不随树滚动。
     ⚠️ 留白只归这一处（padding-top + margin-top），别在 `.tnav` 上再加 padBottom。 */
  .tnew {
    flex: 0 0 auto;
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border-soft);
    display: flex;
    /* ⚠️ wrap 是为了让错误提示独占一行（不然它会挤在按钮右边，把按钮压扁） */
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }

  /** 写库失败：占满整行，红字。**不许静默** —— 只在真出错时出现 */
  .tnew-err {
    flex: 1 0 100%;
    font-size: var(--fs-label);
    color: var(--danger);
    line-height: 1.4;
    padding: 2px 2px 0;
    word-break: break-word;
  }

  .tnew-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-3);
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
    min-width: 0;
  }

  .tnew-btn:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* 列表按钮吃掉剩余宽度；组按钮只占图标宽 */
  .tnew-btn:not(.icon) {
    flex: 1;
  }

  .tnew-btn.icon {
    flex: 0 0 auto;
    width: 30px;
    justify-content: center;
    padding: 0;
  }

  .tnew-btn :global(svg) {
    width: 15px;
    height: 15px;
  }

  .tnew-btn .plus {
    font-size: 15px;
    line-height: 1;
    /* ＋ 是文字符号，需要微调基线才对得上图标 */
    transform: translateY(-0.5px);
  }

  /* 输入态：就地展开，不弹窗、不跳页 */
  .tnew-in {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
  }

  .tnew-input {
    flex: 1;
    min-width: 0;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    /* ⚠️ 跟聊天输入框/底部新建一致：不造"框里的输入框"那套重样式 */
    background: var(--sunken);
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-meta);
    outline: none;
  }

  .tnew-input:focus {
    border-color: var(--accent-line);
  }

  .tnew-input::placeholder {
    color: var(--text-5);
  }

  .tnew-ok,
  .tnew-x {
    flex: 0 0 auto;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--sunken);
    color: var(--text-3);
    font: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .tnew-ok {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  /* ⚠️ 禁用的按钮不能太淡 —— 它主要作用是被看见（skill 里记过 opacity .4 的问题） */
  .tnew-ok:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .tnew-x:hover {
    color: var(--text-1);
  }

  .tsec {
    font-size: var(--fs-label);
    color: var(--text-5);
    letter-spacing: 0.06em;
    padding: 10px 8px 5px;
  }

  /**
   * 分组行的展开箭头 —— 用 `::after` 画在**最右端**（2026-10-18 煊定）。
   *
   * ⚠️ 为什么不用一个小 `<button>`：
   * 之前它在最左边、只有 17px 宽，**点不到**。箭头挪到最右、且整行可点，
   * 点击区域从 17px 变成整行 227px。
   *
   * 形状：`border-right + border-bottom` 组成 ┘，`rotate(45deg)` ⇒ ⌄（展开）
   *       收起时 `rotate(-45deg)` ⇒ ›（朝右）
   */
  .tgrp::after {
    content: "";
    width: 5px;
    height: 5px;
    flex: 0 0 5px;
    margin-left: 2px;
    border-right: 1.5px solid currentColor;
    border-bottom: 1.5px solid currentColor;
    transform: rotate(45deg) translate(-1px, -1px);
    opacity: 0.6;
    transition: transform 140ms ease;
  }

  .tgrp.closed::after {
    transform: rotate(-45deg) translate(-1px, 1px);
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
  .titem.on .nm {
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

  /*
     ⚠️ 没有 `.tgrp.on` —— 点分组是**展开/收起**，不是「选中」（2026-10-18 煊定）。
     分组不需要"当前选中"的视觉，因为它不是一种视图了。
  */

  /**
   * 列表比分组缩进一级 —— 层级一眼看得出。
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

  .titem.on .n {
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

  /**
   * 新建条目失败时的红字。
   *
   * ⚠️ 它跟 `.compose` 挤在一起，所以**自己带 padding**（compose 的 padding 在它下面）。
   * 不占位（无错误时 `{#if}` 不渲染）⇒ 平时零影响。
   */
  .write-err {
    flex: 0 0 auto;
    font-size: var(--fs-label);
    color: var(--danger);
    padding: 6px 18px 0;
    line-height: 1.4;
    word-break: break-word;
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
