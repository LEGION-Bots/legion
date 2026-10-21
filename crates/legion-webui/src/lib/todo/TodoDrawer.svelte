<script lang="ts">
  /**
   * ⭐ **待办详情抽屉**（v13）。
   *
   * ## 为什么是抽屉，不是真栏
   *
   * 判据（煊 2026-10-21）：**一条待办的详情是「局部」，不是「一部分布局」。**
   * 它属于「这一条」，不属于「这个面板」⇒ 该是盖子，不是柱子。
   *
   * 真栏会留一个「两处都活着」的焦点：用户不知道自己在操作列表还是详情。
   * 抽屉盖住 + 遮罩 ⇒ **焦点只在一处**。
   *
   * ## ⚠️ 六条硬要求（这一节就是「拦住 todo view 的逻辑」）
   *
   * | # | 要求 | 为什么 |
   * |---|---|---|
   * | ① | 点整行打开（圆圈/星标 `stopPropagation`） | 入口只能有一个 |
   * | ② | `Esc` / 点遮罩 / ✕ **三种都能关** | 缺一种就会有人卡在里面 |
   * | ③ | **焦点陷阱**：Tab 循环在抽屉内、打开落焦点、关闭**回原行** | 键盘用户不可能 Tab 到列表去点别的行 |
   * | ④ | 点列表别的行**不切换**（被遮罩挡住） | 「在编辑这条」和「切到那条」不能是同一个动作 |
   * | ⑤ | 草稿**内存级保留**（不落 localStorage） | 落盘没意义：抽屉关掉再打开是同一会话，内存够了 |
   * | ⑥ | `overscroll-behavior: contain` | 不然滚到底，后面的列表会开始滚 |
   *
   * ## ⚠️ 状态那一行是**只读**的
   *
   * 不给 `▾`、不 hover 高亮，空的补一句「在列表里点圆圈改」。
   * MS To Do 也是这么做的 —— 状态只能在列表里点圆圈。
   * 判据：**已经在别处养成的习惯，不要在新地方再教一遍。**
   */
  import MarkdownView from "$lib/components/MarkdownView.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { todoStore } from "./store.svelte";
  import { dueLabel, isOverdue, noteTimeLabel, ownerMarks, type TodoItem } from "./model";
  import { getAccountStore } from "$lib/account/store.svelte";

  let { nowMs }: { nowMs: number } = $props();

  const account = getAccountStore();
  const myName = $derived(account.info.name ?? t().todo.badge.me);

  const item = $derived(todoStore.openedItem);

  /** 抽屉根 —— 焦点陷阱和「关闭后回原行」都要它 */
  let rootEl = $state<HTMLDivElement | null>(null);
  /** 追加笔记的草稿（**内存级**，不落盘） */
  let draft = $state("");
  /** 打开时记住「谁给了我焦点」，关闭时还回去 */
  let returnFocusTo: HTMLElement | null = null;
  let panelEl = $state<HTMLDivElement | null>(null);

  function marks(it: TodoItem) {
    return ownerMarks(it, myName);
  }

  /**
   * 关闭，并把焦点**还给打开它的那一行**。
   *
   * ⚠️ 不还焦点的话，焦点会掉到 `<body>` —— 键盘用户这时候按 Tab
   * 是从页面最开头重新走，等于迷路。
   */
  function close() {
    todoStore.closeItem();
    const target = returnFocusTo;
    returnFocusTo = null;
    // 等 DOM 更新完再还焦点（行还在，只是抽屉没了）
    queueMicrotask(() => target?.focus?.());
  }

  /**
   * 打开时记下「当前焦点在哪」，关闭时还回去。
   *
   * ⚠️ 用 `document.activeElement` 而不是让父组件传 ——
   * 谁知道是鼠标点的还是键盘 Enter 的，问 DOM 最准。
   */
  $effect(() => {
    if (item && !returnFocusTo) {
      const ae = document.activeElement;
      if (ae instanceof HTMLElement && ae !== document.body) {
        returnFocusTo = ae;
      }
    }
  });

  /**
   * ⚠️ **草稿按条目算，不是全局一份。**
   *
   * 组件在 `{#if item}` 外面，所以它一直活着 —— `draft` 不会自动重置。
   * 不处理的话：给 A 打了一半的笔记，关掉、打开 B，那半截会**串到 B 上**。
   *
   * 规则：
   * | 场景 | draft |
   * |---|---|
   * | 关掉（item → null） | **保留**（下次打开同一条还在） |
   * | 打开同一条 | **保留** |
   * | 打开另一条 | **清空** |
   */
  let lastId: string | null = null;
  $effect(() => {
    const cur = item?.id ?? null;
    if (cur === null) return; // 关闭 —— 不动 draft
    if (lastId !== null && cur !== lastId) {
      draft = ""; // 换了条目 ⇒ 不跟过去
    }
    lastId = cur;
  });

  /**
   * 焦点陷阱 + `Esc`。
   *
   * ⚠️ 只拦 `Tab` 和 `Esc` —— 别的键必须放行，否则输入框里打字会出问题。
   */
  function onKeydown(e: KeyboardEvent) {
    if (!item) return;

    if (e.key === "Escape") {
      e.stopPropagation();
      close();
      return;
    }

    // ⌘⏎ / Ctrl+⏎ 提交草稿
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      void submit();
      return;
    }

    if (e.key !== "Tab") return;
    const panel = panelEl;
    if (!panel) return;

    const focusables = [
      ...panel.querySelectorAll<HTMLElement>(
        'button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])',
      ),
    ].filter((el) => !el.hasAttribute("disabled") && el.offsetParent !== null);

    if (focusables.length === 0) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    const active = document.activeElement as HTMLElement | null;

    // 在最后一格按 Tab ⇒ 回到第一格；在第一格按 Shift+Tab ⇒ 去最后一格
    if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    } else if (e.shiftKey && (active === first || !panel.contains(active))) {
      e.preventDefault();
      last.focus();
    }
  }

  async function submit() {
    const cur = item;
    if (!cur) return;
    const body = draft.trim();
    if (body === "") return;
    draft = "";
    await todoStore.addNote(cur.id, body);
  }

  /**
   * 状态文案。
   *
   * ⚠️ 直接复用列表分组的标题词（进行中 / 待办 / 已完成 / 已取消）——
   * 同一个状态在两个地方用两套说法，用户会以为它们不是一回事。
   */
  function statusText(it: TodoItem): string {
    return t().todo.groupHeadings[it.status];
  }
</script>

{#if item}
  <!-- ⚠️ 点遮罩关闭；点抽屉内部不关（判断 target 是不是遮罩本身） -->
  <div
    class="scrim"
    role="presentation"
    onclick={(e) => e.target === e.currentTarget && close()}
  >
    <div
      class="drawer"
      bind:this={panelEl}
      role="dialog"
      aria-modal="true"
      aria-label={item.content}
      tabindex="-1"
      onkeydown={onKeydown}
    >
      <!-- ── ① 头（钉住）── -->
      <div class="d-head">
        <div class="grow">
          <div
            class="d-title"
            class:done={item.status === "done"}
            class:cancelled={item.status === "cancelled"}
          >
            {item.content}
          </div>
        </div>
        <button class="x" onclick={close} title={t().todo.drawer.close} aria-label={t().todo.drawer.close}>
          ✕
        </button>
      </div>

      <!-- ── ② 元信息（钉住 · 部分可改）── -->
      <div class="d-meta">
        <!--
          ⚠️ 状态**只读** —— 不画 ▾、不 hover 高亮。
          状态只能在列表里点圆圈改（MS To Do 也是）。
        -->
        <div class="d-field ro">
          <span class="k">{t().todo.drawer.status}</span>
          <span class="v" class:status-done={item.status === "done"}>
            {statusText(item)}
          </span>
          {#if item.status === "pending"}
            <span class="muted">{t().todo.drawer.statusHint}</span>
          {/if}
        </div>

        <div class="d-field">
          <span class="k">{t().todo.drawer.due}</span>
          {#if dueLabel(item.dueAt, nowMs, t().todo.due)}
            <span class="v" class:overdue={isOverdue(item, nowMs)}>
              {dueLabel(item.dueAt, nowMs, t().todo.due)}
            </span>
          {:else}
            <span class="v empty">{t().todo.drawer.dueEmpty}</span>
          {/if}
        </div>

        <div class="d-field">
          <span class="k">{t().todo.drawer.assignee}</span>
          {#if marks(item).assignee !== null}
            <span class="v">
              <span class="mk assignee" class:me={marks(item).assigneeIsMe}>
                <span class="sig">@</span>{marks(item).assignee}
              </span>
            </span>
          {:else}
            <span class="v empty">{t().todo.drawer.assigneeEmpty}</span>
          {/if}
        </div>

        <div class="d-field">
          <span class="k">{t().todo.drawer.tags}</span>
          <span class="v">
            {#each item.tags as tag (tag)}
              <span class="tag">{tag}</span>
            {/each}
            <span class="tag add">{t().todo.drawer.tagAdd}</span>
          </span>
        </div>

        {#if marks(item).author !== null}
          <div class="d-field ro">
            <span class="k">{t().todo.drawer.created}</span>
            <span class="v muted2">
              <span class="mk author"><span class="sig">#</span>{marks(item).author}</span>
            </span>
          </div>
        {/if}
      </div>

      <div class="d-sep"></div>

      <!-- ── ③ 笔记（唯一滚动的区域）── -->
      <div class="d-notes">
        <div class="d-notes-h">
          {t().todo.drawer.notes}<span class="n">{item.notes.length}</span>
        </div>

        {#if item.notes.length === 0}
          <div class="d-empty">
            <div class="e1">{t().todo.drawer.notesEmpty}</div>
            <div class="e2">{t().todo.drawer.notesEmptyHint}</div>
          </div>
        {:else}
          {#each item.notes as note (note.id)}
            <!--
              ⭐⭐ **静态卡片用左侧竖条**（煊 2026-10-21 定的设计规范）：
              > 如果 card 是**不可编辑的静态展示**，用左侧竖条 —— 表示这是条静态消息，
              > 不是可互动元素。如果 card 是**可互动的 item**，用原来的样式。

              判据：**用形态承载交互性，不用点就知道能不能点。**
              （跟"标签不加 #、靠 pill 形状区分"同一个思路）

              ⚠️ 竖条有两个维度，都要保住：
              | 有无竖条 | **静态 vs 可互动** |
              | 竖条颜色 | **我（蓝）vs agent（灰）** |

              ⚠️ 竖条传统上代表"引用别人的话"（聊天/引用块）——
              这条规范里它 = **不可互动**。将来做引用功能要另找特征
              （缩进 / 灰底 / 引号图标），不占竖条。
            -->
            <div class="note-item" class:me={note.author === "user"}>
              <!--
                ⚠️ 笔记的作者用 `#`，**不是 `@`**。
                `#` = 谁写的（author）· `@` = 派给谁（assignee）——
                笔记没有"归属"这个概念，它只有作者。用 @ 会让用户以为
                "这条笔记派给我了 / 这个人在做这件事"。
              -->
              <!--
                ⭐⭐ **表现层不给"改笔记 / 删笔记"的入口**（煊 2026-10-21）。
                笔记是**因果链事实**：记的是「当时发生了什么」，
                允许改，历史就变成"最后一次编辑时的样子"，追溯价值归零。

                ⚠️ 但**业务逻辑层保留** `update_note` / `delete_note` 的能力 ——
                分层职责：**业务层提供能力，表现层决定给不给入口。**
                不因为 UI 现在不用就把后端拆掉（将来要用又得重写一遍）。
              -->
              <!-- 卡片头：#作者（左）…… 时间（右）。⚠️ 时间用 createdAt ——
                   笔记只能追加，没有 updatedAt（那是"能改"的暗示） -->
              <div class="nh">
                <span class="mk author" class:me={note.author === "user"}>
                  <span class="sig">#</span>{note.author === "user"
                    ? myName
                    : note.author.replace(/^agent:/, "")}
                </span>
                <span class="sp"></span>
                <span class="ts">{noteTimeLabel(note.createdAt, nowMs)}</span>
              </div>
              <div class="nb">
                <MarkdownView source={note.body} />
              </div>
            </div>
          {/each}
        {/if}
      </div>

      <!-- ── ④ 底（钉住 · 追加笔记）── -->
      <div class="d-foot">
        {#if item.status === "cancelled"}
          <div class="d-disabled">{t().todo.drawer.cancelledNoNote}</div>
        {:else}
          <div class="d-input">
            <textarea
              bind:value={draft}
              placeholder={t().todo.drawer.notePlaceholder}
              rows="1"
              onkeydown={(e) => {
                if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                  e.preventDefault();
                  void submit();
                }
              }}
            ></textarea>
            <button class="send" onclick={() => void submit()} disabled={draft.trim() === ""}>
              ↑
            </button>
          </div>
          <div class="d-hint">
            <span>{t().todo.drawer.hintSubmit}</span>
            <span>{t().todo.drawer.hintClose}</span>
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  /**
   * ⚠️ `--scrim-soft` 是**淡一档**的遮罩 —— 比 settings 的 `--scrim` 轻。
   *
   * settings 是模态（不配完别干别的）；详情只是「临时看一眼 / 写一笔」。
   * 用同一档会让整个应用显得被锁住。
   *
   * 判据：**能看见列表还在那儿，但知道自己不在操作它。**
   */
  .scrim {
    position: absolute;
    inset: 0;
    z-index: 20;
    background: var(--scrim-soft);
    display: flex;
    justify-content: flex-end;
    animation: scrim-in 140ms ease-out;
  }

  @keyframes scrim-in {
    from {
      opacity: 0;
    }
  }

  .drawer {
    width: 440px;
    max-width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--pane-2);
    border-left: 1px solid var(--border-strong);
    box-shadow: var(--shadow-drawer);
    animation: drawer-in 180ms cubic-bezier(0.22, 1, 0.36, 1);
    outline: none;
  }

  @keyframes drawer-in {
    from {
      transform: translateX(24px);
      opacity: 0.6;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .scrim,
    .drawer {
      animation: none;
    }
  }

  /* ── ① 头 ── */
  .d-head {
    flex: 0 0 auto;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 14px 14px 10px 16px;
  }

  .d-head .grow {
    flex: 1;
    min-width: 0;
  }

  .d-title {
    font-size: 14px;
    font-weight: var(--fw-strong);
    line-height: 1.4;
    color: var(--text-1);
    word-break: break-word;
  }

  .d-title.done {
    color: var(--text-4);
    text-decoration: line-through;
  }

  .d-title.cancelled {
    color: var(--text-5);
    text-decoration: line-through;
  }

  .x {
    flex: 0 0 auto;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-4);
    font-size: 13px;
    cursor: pointer;
  }

  .x:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* ── ② 元信息 ── */
  .d-meta {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 0 16px 6px;
  }

  .d-field {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    margin: 0 -8px;
    border-radius: var(--r-sm);
    font-size: var(--fs-body);
    min-width: 0;
  }

  .d-field:hover {
    background: var(--hover);
  }

  .d-field .k {
    width: 52px;
    flex: 0 0 52px;
    color: var(--text-4);
    font-size: var(--fs-meta);
  }

  .d-field .v {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    color: var(--text-2);
  }

  .d-field .v.empty {
    color: var(--text-5);
  }

  .d-field .v.overdue {
    color: var(--danger);
  }

  .d-field .v.status-done {
    color: var(--ok);
  }

  /**
   * ⚠️ 只读行（状态 / 记录）：不 hover 高亮、没有 ▾。
   * 明确告诉用户「这里改不了」—— 而不是"看起来能改但点不动"。
   */
  .d-field.ro {
    cursor: default;
  }

  .d-field.ro:hover {
    background: transparent;
  }

  .d-field .muted {
    flex: 0 0 auto;
    color: var(--text-5);
    font-size: var(--fs-label);
    white-space: nowrap;
  }

  .d-field .muted2 {
    color: var(--text-4);
  }

  .d-sep {
    height: 1px;
    background: var(--border-soft);
    margin: 8px 16px;
    flex: 0 0 auto;
  }

  /* ── ③ 笔记（唯一滚动）── */
  .d-notes {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* ⚠️ 滚到底时别把外面的列表一起滚了 */
    overscroll-behavior: contain;
    padding: 2px 16px 12px;
  }

  .d-notes-h {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-label);
    color: var(--text-5);
    letter-spacing: 0.06em;
    padding: 2px 0 8px;
  }

  .d-notes-h .n {
    font-variant-numeric: tabular-nums;
  }

  .d-empty {
    padding-top: 26px;
    text-align: center;
  }

  .d-empty .e1 {
    font-size: var(--fs-body);
    color: var(--text-3);
    margin-bottom: 5px;
  }

  .d-empty .e2 {
    font-size: var(--fs-label);
    color: var(--text-5);
    line-height: 1.7;
  }

  /**
   * ⭐ **紧凑卡片**（煊 2026-10-21）。
   *
   * 之前是 `padding: 10px 12px` + `margin-top: 8px` —— 一段两行的笔记
   * 占掉 90 多 px，一屏只看得到三四条。
   *
   * 收紧的三处：
   * - 内边距 10/12 → 8/10（贴着文字，不空一圈）
   * - 卡片间距 8 → 6（卡片自己有边框，不需要那么大的缝来分隔）
   * - 头（author + 时间）margin-bottom 6 → 4
   *
   * ⚠️ 但**不把它压成一行纯文本**：卡片的意义是"一条笔记是一个独立的发言"。
   * 压成列表项就分不清哪句是谁说的了。
   */
  /**
   * ⭐ **静态卡片**（v14 定稿）：左侧竖条 + 无左边框。
   *
   * 竖条**就是**左边框（`border-left`）—— 不另开伪元素：
   * 同一件事用两个盒模型属性表达，改了其中一个另一个不会跟着变（漂移源）。
   *
   * ⚠️ 3px 不是 2px：2px 在低分屏上容易被看成"普通卡片边框"，
   *    3px 才读得出是"色标"（实测）。
   */
  .note-item {
    padding: 8px 10px 8px 12px;
    border-radius: var(--r-sm);
    background: var(--sunken);
    border: 1px solid var(--border-soft);
    /**
     * ⚠️ 竖条 = 左边框。用 border-left 而不是伪元素，理由见上。
     *
     * ⚠️ 颜色用 --border-hi 不是 --border-strong —— 实测：
     * 前者跟卡片底色只差 **28 个灰阶**，截图里几乎看不见
     * ⇒ **「静态」这个信号对 agent 笔记失效了**，规范只对我的笔记生效
     * （蓝条差 200 多，很清楚）。
     *
     * --border-hi 差 56 —— 够读出"这里有一条竖条"，又不抢注意力。
     * 判据：**竖条的存在是第一信号（静态），颜色是第二信号（归属）。**
     * 第一信号不能比第二信号还弱。
     */
    border-left: 3px solid var(--border-hi);
  }

  /* 我写的 —— 蓝条（跟 @我 同一个色，同一套语义） */
  .note-item.me {
    border-left-color: var(--info);
  }

  .note-item + .note-item {
    margin-top: 6px;
  }

  /* 卡片头：`#作者`（左）…… 时间（右）。用 .sp 撑开，永远两端对齐 */
  .note-item .nh {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-label);
    color: var(--text-5);
    margin-bottom: 4px;
    line-height: 1.4;
  }

  .note-item .nh .sp {
    flex: 1;
  }

  .note-item .nh .ts {
    flex: 0 0 auto;
    font-variant-numeric: tabular-nums; /* 时间等宽，几条并排时右边缘齐 */
  }

  .note-item .nb {
    font-size: var(--fs-body);
    color: var(--text-2);
    line-height: 1.6;
    /* ⚠️ md 渲染出来的内容可能很宽（表格/长 url）—— 在抽屉里必须换行 */
    overflow-wrap: anywhere;
  }

  /**
   * ⚠️ **必须覆盖 MarkdownView 的样式** —— 那一份是给「文档阅读」设计的：
   * `max-width: 820px` / `padding: 40px 32px 120px` / `font-size: 15px` / `h2: 21px`。
   *
   * 塞进 440px 的抽屉卡片里，那套尺寸会撑出一大块空白、标题比抽屉标题还大。
   * 判据：**同一个渲染器，两种场景（文档 / 便条）要用两套尺度** ——
   * 所以这里逐条压回"便条尺度"，而不是改 MarkdownView（那会毁掉文档阅读）。
   */
  .note-item .nb :global(.md) {
    max-width: none;
    margin: 0;
    padding: 0;
    font-size: var(--fs-body);
    line-height: 1.7;
    color: inherit;
  }

  .note-item .nb :global(.md h1),
  .note-item .nb :global(.md h2),
  .note-item .nb :global(.md h3) {
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    color: var(--text-1);
    margin: 10px 0 4px;
    padding: 0;
    border: 0;
  }

  .note-item .nb :global(.md h1:first-child),
  .note-item .nb :global(.md h2:first-child),
  .note-item .nb :global(.md h3:first-child) {
    margin-top: 0;
  }

  .note-item .nb :global(.md p) {
    margin: 0 0 6px;
  }

  .note-item .nb :global(.md p:last-child) {
    margin-bottom: 0;
  }

  .note-item .nb :global(.md ul),
  .note-item .nb :global(.md ol) {
    margin: 4px 0 6px;
    padding-left: 18px;
  }

  .note-item .nb :global(.md li) {
    margin: 2px 0;
  }

  .note-item .nb :global(.md code) {
    font-size: var(--fs-label);
    padding: 1px 4px;
  }

  .note-item .nb :global(.md pre) {
    padding: 8px 10px;
    margin: 0 0 6px;
    border-radius: 6px;
  }

  .note-item .nb :global(.md pre code) {
    font-size: var(--fs-label);
  }

  .note-item .nb :global(.md blockquote) {
    margin: 0 0 6px;
    padding-left: 10px;
    border-left: 2px solid var(--border);
  }

  /* ── ④ 底 ── */
  .d-foot {
    flex: 0 0 auto;
    border-top: 1px solid var(--border-soft);
    padding: 10px 16px 12px;
  }

  .d-input {
    display: flex;
    align-items: flex-end;
    gap: 8px;
    padding: 8px 10px;
    border-radius: var(--r-item);
    background: var(--sunken);
    border: 1px solid var(--border);
  }

  .d-input textarea {
    flex: 1;
    min-width: 0;
    min-height: 18px;
    max-height: 96px;
    border: 0;
    background: transparent;
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-body);
    line-height: 1.5;
    resize: none;
    outline: none;
  }

  .d-input textarea::placeholder {
    color: var(--text-5);
  }

  .d-input .send {
    flex: 0 0 24px;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--pane-2);
    color: var(--text-4);
    font-size: var(--fs-body);
    cursor: pointer;
  }

  /**
   * ⚠️ 草稿为空时按钮是灰的 —— 变灰不是装饰，是「现在点也没用」的承诺。
   */
  .d-input .send:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .d-hint {
    margin-top: 7px;
    font-size: var(--fs-label);
    color: var(--text-5);
    display: flex;
    gap: 12px;
  }

  .d-disabled {
    padding: 9px 11px;
    border-radius: var(--r-item);
    background: var(--sunken);
    border: 1px dashed var(--border);
    font-size: var(--fs-meta);
    color: var(--text-5);
    text-align: center;
  }

  /* ── 标记（跟列表行同一套语义）── */
  .mk {
    display: inline-flex;
    align-items: center;
    flex: 0 0 auto;
    font-size: var(--fs-label);
    white-space: nowrap;
  }

  .mk .sig {
    opacity: 0.55;
    margin-right: 0.5px;
    font-weight: var(--fw-medium);
  }

  .mk.author {
    color: var(--text-4);
  }

  /**
   * ⚠️ 「我」不管在哪个位置都是蓝的。
   *
   * 在列表行里「我」通常出现在 `@`（归属）位；在笔记卡片头里它出现在 `#`（作者）位。
   * 两边都要能一眼认出「这段是我自己写的」，所以 `.me` 不属于某一个符号，
   * 它属于**人名本身**。
   */
  .mk.author.me,
  .mk.assignee.me {
    color: var(--info);
    font-weight: var(--fw-medium);
  }

  .mk.assignee {
    color: var(--text-2);
  }

  .tag {
    display: inline-flex;
    align-items: center;
    flex: 0 0 auto;
    padding: 1px 7px;
    border-radius: 5px;
    background: var(--sunken);
    border: 1px solid var(--border);
    font-size: var(--fs-label);
    color: var(--text-3);
    white-space: nowrap;
    max-width: 160px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tag.add {
    color: var(--text-5);
    border-style: dashed;
  }
</style>
