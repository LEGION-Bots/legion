<script lang="ts">
  /**
   * ⭐ 部门白板右栏 —— 「这个部门的 todo 列表」的投射视图（P7，煊 2026-12-24 晚）。
   *
   * ## 它是什么
   *
   * 白板建部门时同事务建的那张同名 todo 列表（`board_section.todo_list_id`），
   * 就是这张部门的需求池（P1.1）。这里把它**投到板面右边**：不用切去待办页，
   * 一边看章程 / 公告 / 提议，一边看这个部门还欠哪些活。
   *
   * ## 口径（照待办列表那套，不另立一套）
   *
   * | 项 | 定法 |
   * |---|---|
   * | 数据 | 复用全局 `todoStore` 单例（`select({kind:'list', id})`）—— 跟待办页同一份数据 |
   * | 分组 | `groupForListView` + `LIST_GROUP_ORDER`（进行中 / 待办 / 已完成 / 已取消）|
   * | 折叠 | `todoStore.isGroupCollapsed` / `toggleGroupCollapsed`（默认 done / cancelled 收起）|
   * | 勾完成 | `todoStore.markDone` —— **单向**（done 是终态，点圈 = 点行 = 打开详情）|
   * | 点行 | `todoStore.openItem` → `TodoDrawer`（由 `BoardPanel` 挂在板面的 relative 容器上）|
   * | 新建一条 | 底部**单行小条**（照待办页 `.compose`：`InputGroup.Root` + `MarkdownInput` plain/singleLine）→ `todoStore.createItem` 落到本部门那张列表 |
   * | 右键菜单 | `TodoItemMenu`（跟待办页列表行 / 看板卡片**共用那一份**）：移动到 ▸ / 派给 ▸ / 移入废纸篓 |
   * | 不做的 | 看板视图 —— 那个去待办页（这栏是「看一眼」，不是第二个待办面板）|
   *
   * ⭐ 右键菜单（2026-12-28，煊：「待办指派会通知 agent 是待办那边的行为，部门白板的待办要对齐」）：
   *   这里原来没有右键 —— 派给人得先点行开抽屉、再下拉「归属」，跟待办页的右键「派给 ▸」
   *   是两个习惯。现在每行包 `ContextMenu.Root`，菜单内容直接用 `todo/TodoItemMenu.svelte`
   *   （写库仍走 `todoStore.patchItem` → `updateTodoItem` → `todo_notify`：同一条管线）。
   *
   * ⚠️ **不进 `todoStore` 之外另查一份**：另查一份就得另搭详情抽屉（`TodoDrawer` 绑的是
   *    `todoStore.openedItem`），写完还要两头同步。代价是「进板面会把待办页的选中项换成
   *    这张列表」—— 这正是「投射」想要的意思（切回待办页看到的就是这个部门那张列表）。
   */
  import { untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import MarkdownInput, { type MarkdownInputApi } from "$lib/components/MarkdownInput.svelte";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import * as ContextMenu from "$lib/components/ui/context-menu/index.js";
  import { cn } from "$lib/utils.js";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import Check from "@lucide/svelte/icons/check";
  import Minus from "@lucide/svelte/icons/minus";
  import MessageSquareText from "@lucide/svelte/icons/message-square-text";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { todoStore } from "$lib/todo/store.svelte";
  import { LIST_GROUP_ORDER } from "$lib/todo/collapsed";
  import TodoItemMenu from "$lib/todo/TodoItemMenu.svelte";
  import {
    dueLabel,
    groupForListView,
    isApproved,
    isOverdue,
    ownerName,
    type TodoItem,
  } from "$lib/todo/model";

  let {
    todoListId,
    nowMs,
  }: {
    /** 该部门关联的 todo 列表 id（老部门可能没有 → `null`，此时给一句说明） */
    todoListId: string | null;
    /** 渲染「今天 / 明天 / 逾期」这类相对日期用的「现在」 */
    nowMs: number;
    // #1784（领队拍板 ⑥ A）：右栏头那颗 ✕ 拆了 —— 收右栏只走顶栏的 toggle（`board-todo-pane-toggle`，带 aria-expanded）
  } = $props();

  const f = $derived(t().board);
  const td = $derived(t().todo);

  const labelOf = (id: string) => getManagers().agents.labelOf(id);

  /**
   * 进板面（或换部门）就把全局 todoStore 选到「这个部门那张列表」。
   * `loadTree()` 一起补上：抽屉里的「移动到 ▸」候选树要 `lists` / `groups`。
   */
  // ⚠️ `untrack` 不能省：`select()` 同步部分会写 `selection`、`loadContent()` 又同步读它，
  //    两样都在这个 $effect 里 ⇒ 不 untrack 就是「自己触发自己」的死循环（实测页面卡死）。
  $effect(() => {
    const id = todoListId;
    if (!id) return;
    untrack(() => {
      void (async () => {
        await todoStore.select({ kind: "list", id });
        void todoStore.loadTree();
      })();
    });
  });

  const groups = $derived(groupForListView(todoStore.items));

  /**
   * 勾选圈的状态 → 圆环的 tailwind 类（#1793 白板落点，照 TodoPanel `.ck`）。
   *
   * ⚠️ 圆环画在 Button 里的 `<span>` 上（不是给 Button 自己挂 scoped 类）：Svelte 的
   *    scoped `<style>` 只给本模板里的元素加 hash 类 —— `<Button>` 渲染出来的根元素拿不到。
   *    命中区 24×24（WCAG 2.5.8 底线）就是那颗 Button（`icon-xs` = 24）；圆环 17×17 画在上面的 span 里
   *    （`inset-[3.5px]`）；圆环颜色 `--text-3`（5.01 / 5.73）—— `--border-hi` 只有 1.73 / 1.69:1，
   *    非文本对比要 3:1。
   */
  function ringClass(item: TodoItem): string {
    if (item.status === "done") return "border-[color:var(--ok)] bg-[color:var(--ok)]";
    if (item.status === "doing") return "border-transparent";
    if (item.status === "cancelled") return "border-[color:var(--border)] bg-[var(--sunken)]";
    return "border-[color:var(--text-3)] bg-transparent group-hover:border-[color:var(--primary)] group-hover:bg-[var(--brand-soft)]";
  }

  /**
   * 标题淡淡淡 —— 照 TodoPanel `.rt` 的规则：done 淡（approved 才划线）、cancelled 更淡 + 划线。
   * ⚠️ 已结案一律 `--text-3`（#1793：`--text-4` / `--text-5` 只有 3.25 / 2.24:1，对不上 4.5:1）。
   */
  function titleClass(item: TodoItem): string {
    if (item.status === "done")
      return isApproved(item)
        ? "text-[color:var(--text-3)] line-through"
        : "text-[color:var(--text-3)]";
    if (item.status === "cancelled") return "text-[color:var(--text-3)] line-through";
    return "";
  }

  function assigneeText(item: TodoItem): string | null {
    return ownerName(item.assignee, td.badge.me, null, labelOf);
  }

  // ── 底部「新建一条」小条（煊 2026-12-26：右侧 todo 下方加个 input 直接建 todo）──
  //
  // ⚠️ 照待办页 TodoPanel 底部那条抄：`InputGroup.Root` + `MarkdownInput`
  //    （plain / singleLine / inline / submitMode=send）—— 同一个 app 里「输入 + 提交」只一套长相。
  // ⚠️ 落点固定 = 本部门那张列表（`todoListId`），**不看** `todoStore.selection`：
  //    右栏的投射语义是「这个部门的需求池」，新建的就是它。
  // ⚠️ 草稿真相在 MarkdownInput 里（受控状态不在 Svelte）—— 这里只留命令式句柄。
  let draftApi: MarkdownInputApi | null = $state(null);
  let writeError = $state<string | null>(null);

  async function submitDraft(md: string) {
    const content = md.trim();
    if (!content || !todoListId) return;
    try {
      await todoStore.createItem({ content, listId: todoListId });
      draftApi?.clear();
      writeError = null;
      // ⚠️ 不清焦点：连着录是常见动作（同 TodoPanel）
      draftApi?.focus();
    } catch (e) {
      // ⚠️ 不许静默失败：写库失败时保留草稿 + 红字（同 TodoPanel）
      writeError = e instanceof Error ? e.message : String(e);
    }
  }
</script>

<div class="flex min-h-0 flex-1 flex-col" data-testid="board-todo-pane">
  <div class="flex shrink-0 items-center gap-2 px-4 py-2.5">
    <h3 class="text-[length:13px] font-semibold">{f.todoPaneTitle}</h3>
  </div>

  {#if !todoListId}
    <p class="text-muted-foreground px-4 text-xs">{f.todoPaneNoList}</p>
  {:else if todoStore.state === "error"}
    <p class="text-destructive px-4 text-xs" role="alert">
      {f.todoPaneLoadFailed(todoStore.error ?? "")}
    </p>
  {:else if todoStore.state !== "ready" && todoStore.items.length === 0}
    <p class="text-muted-foreground flex-1 px-4 text-xs">{f.todoPaneLoading}</p>
  {:else if todoStore.items.length === 0}
    <p class="text-muted-foreground flex-1 px-4 text-xs">{f.todoPaneEmpty}</p>
  {:else}
    <div class="-mt-1 min-h-0 flex-1 overflow-y-auto px-2 pt-1 pb-2">
      {#each LIST_GROUP_ORDER as key (key)}
        {#if groups[key].length > 0}
          {@const collapsed = todoStore.isGroupCollapsed(key)}
          <div class="mb-1">
            <Button
              variant="ghost"
              class="aria-expanded:bg-transparent h-7 w-full justify-start gap-1.5 px-2 text-xs font-medium"
              aria-expanded={!collapsed}
              onclick={() => todoStore.toggleGroupCollapsed(key)}
              data-testid="board-todo-group-{key}"
            >
              <span>{td.groupHeadings[key]}</span>
              <span class="text-muted-foreground font-normal">{groups[key].length}</span>
              <span class="flex-1"></span>
              <ChevronRight
                class={cn(
                  "size-3 shrink-0 opacity-60 transition-transform",
                  !collapsed && "rotate-90",
                )}
              />
            </Button>
            {#if !collapsed}
              {#each groups[key] as item (item.id)}
                {@const assignee = assigneeText(item)}
                {@const due = dueLabel(item.dueAt, nowMs, td.due)}
                <ContextMenu.Root>
                  <ContextMenu.Trigger class="contents">
                    <div
                      class="hover:bg-accent group relative flex items-start gap-2 rounded-md px-2 py-1.5"
                      class:bg-accent={todoStore.openedItem?.id === item.id}
                      data-testid="board-todo-row"
                    >
                      <!--
                        整行可点 = 一颗盖满行的真按钮（Button 基元；内容 pointer-events-none 透过去）。
                        ⚠️ 不再给外层 div 挂 role="button" + tabindex —— 里面那颗勾选圈也是 Button，
                        套在 role=button 里就是 nested-interactive（axe 会报）。
                        ⚠️ `e.currentTarget.focus()` 不能省（1803 复核 nit）：`TodoDrawer` 关抽屉靠
                          `returnFocusTo = document.activeElement`。Chromium 点按钮会帮忙聚焦，
                          Safari / macOS 不会 ⇒ 焦点掉回 body。
                      -->
                      <Button
                        variant="ghost"
                        class="absolute inset-0 h-auto w-auto rounded-md p-0 hover:bg-transparent"
                        aria-label={item.content}
                        data-testid="board-todo-open"
                        onclick={(e) => {
                          e.currentTarget.focus();
                          todoStore.openItem(item);
                        }}
                      ></Button>
                      <!--
                        ⚠️ 「进行中」的转圈用**自己的子元素**（`span.bd-spinner`）而不是给 Button 挂
                          `::before` —— Svelte 的 scoped `<style>` 只给本组件模板里的元素加 hash 类，
                          `<Button>` 渲染出来的根元素拿不到（实测 computed animation-name = none）。
                        ⚠️ 圆环也是同一个原因画在 Button 里的 `span` 上（`inset-[3.5px]`），
                          span 在 DOM 里排在图标前面 ⇒ ✓ / − 自然盖在圆环上面，不用 z-index。
                        ⚠️ Button = 24×24 命中区（`icon-xs`）；原 16×16 会被 axe 判 target-size。
                      -->
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        class="group relative size-6 shrink-0 rounded-full p-0 hover:bg-transparent"
                        aria-label={item.status === "done"
                          ? td.actions.doneLocked(item.content)
                          : td.actions.markDone(item.content)}
                        onclick={(e) => {
                          e.stopPropagation();
                          // done 是终态：点圈 = 打开详情（同 TodoPanel）
                          if (item.status === "done") {
                            todoStore.openItem(item);
                            return;
                          }
                          void todoStore.markDone(item);
                        }}
                      >
                        <span
                          aria-hidden="true"
                          class={cn(
                            "pointer-events-none absolute inset-[3.5px] rounded-full border-[1.5px] transition-colors",
                            ringClass(item),
                          )}
                        ></span>
                        {#if item.status === "doing"}
                          <span class="bd-spinner" aria-hidden="true"></span>
                        {:else if item.status === "done"}
                          <Check class="relative size-3 text-[color:var(--pane)]" />
                        {:else if item.status === "cancelled"}
                          <Minus class="relative size-3 text-[color:var(--text-3)]" />
                        {/if}
                      </Button>
                      <div class="pointer-events-none relative flex min-w-0 flex-1 flex-col gap-0.5">
                        <span class={cn("line-clamp-2 text-sm", titleClass(item))}>{item.content}</span>
                        {#if assignee !== null || due || item.notes.length > 0}
                          <div class="text-muted-foreground flex flex-wrap items-center gap-1.5 text-xs">
                            {#if assignee !== null}
                              <span>@{assignee}</span>
                            {/if}
                            {#if item.notes.length > 0}
                              <span
                                class="inline-flex items-center gap-0.5"
                                title={td.badge.noteCount(String(item.notes.length))}
                              >
                                <MessageSquareText class="size-2.5 shrink-0" aria-hidden="true" />
                                {item.notes.length}
                              </span>
                            {/if}
                            {#if due}
                              <span class:text-[color:var(--destructive)]={isOverdue(item, nowMs)}>{due}</span>
                            {/if}
                          </div>
                        {/if}
                      </div>
                    </div>
                  </ContextMenu.Trigger>
                  <TodoItemMenu {item} onError={(m) => (writeError = m)} />
                </ContextMenu.Root>
              {/each}
            {/if}
          </div>
        {/if}
      {/each}
    </div>
  {/if}

  <!--
    ⭐ 底部「新建一条」小条（煊 2026-12-26）。
    形状照待办页底部那条（InputGroup 壳 + MarkdownInput plain 单行 + 圆形 ↑ 按钮），
    只是更矮一点：右栏是「顺手加一条」，不是主目录。
    ⚠️ error 态不给（读都失败，写进去也没法确认）；没有 todoListId 时也不给（无处可落）。
  -->
  {#if todoListId && todoStore.state !== "error"}
    {#if writeError}
      <div class="bd-write-err" role="alert">{writeError}</div>
    {/if}
    <div class="bd-compose" data-testid="board-todo-compose">
      <InputGroup.Root class="h-auto rounded-xl px-3 py-2 composer-shell has-disabled:opacity-100">
        <MarkdownInput
          placeholder={td.actions.addItem}
          mode="plain"
          singleLine
          variant="todo"
          layout="inline"
          submitMode="send"
          focusRing="host"
          onsubmit={(md) => void submitDraft(md)}
          onescape={() => {
            draftApi?.clear();
            draftApi?.focus();
          }}
          onapi={(a) => (draftApi = a)}
        />
      </InputGroup.Root>
    </div>
  {/if}
</div>

<style>
  /*
   * 底部「新建一条」小条的留白（形状在 MarkdownInput + composer-shell 里，跟待办页共用一份）。
   * ⚠️ 不加 border-top：框本身就悬在底部，再压一条线就是「三道横线」（待办页踩过的同一坑）。
   */
  .bd-compose {
    flex: 0 0 auto;
    padding: var(--sp-2) var(--sp-3) var(--sp-3);
  }

  /* 写失败的红字（同 TodoPanel `.write-err`）：自己带 padding，不占位 */
  .bd-write-err {
    flex: 0 0 auto;
    font-size: var(--fs-label);
    color: var(--danger);
    padding: var(--sp-2) var(--sp-3) 0;
    line-height: 1.4;
    word-break: break-word;
  }

  /*
   * 「进行中」那颗圈 —— 照 TodoPanel 的 `.ck.doing` 搬过来的：一圈带缺口的琥珀弧在慢转。
   *
   * ⚠️ 静态差异（颜色 + 缺口）才是主信号，旋转只负责「它还活着」——
   *    把原来那颗「整圈橙边」换成「灰底圈 + 上下各一段橙弧」（只在 doing 时露）。
   * ⚠️ 2.4s 不是 0.7s（同 TodoPanel）：快转像「加载中」，慢转才是「还在做，不用等」。
   * ⚠️ reduced-motion 时停转 —— 弧的缺口自己就够表达状态。
   * ⚠️ `inset: 2px`（命中区 24 → 转圈 20×20）—— 跟改前（16 圈外扑 2px）同尺寸。
   */
  .bd-spinner {
    position: absolute;
    inset: 2px;
    border-radius: 50%;
    border: 2px solid var(--border);
    border-top-color: var(--primary);
    border-right-color: var(--primary);
    animation: bd-ck-spin 2.4s linear infinite;
    pointer-events: none;
  }

  @keyframes bd-ck-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .bd-spinner {
      animation: none;
    }
  }
</style>
