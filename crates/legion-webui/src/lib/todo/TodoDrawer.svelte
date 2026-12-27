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
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import MarkdownInput, { type MarkdownInputApi } from "$lib/components/MarkdownInput.svelte";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Calendar } from "$lib/components/ui/calendar/index.js";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { parseDate, type DateValue } from "@internationalized/date";
  import { cn } from "$lib/utils.js";
  import { ArrowUp, Ban, Bell, BellRing, Check, Plus, RotateCcw, Trash2, X } from "@lucide/svelte";
  import { getLocale, t } from "$lib/i18n/index.svelte";
  import { todoStore } from "./store.svelte";
  import { agentIds } from "./agent-ids.svelte";
  import { tick } from "svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import {
    assigneeCandidates,
    buildTree,
    dateInputToIso,
    listIdFromMenuValue,
    itemMenuValue,
    dueLabel,
    isApproved,
    isOverdue,
    isPendingApproval,
    isoToDateInput,
    noteTimeLabel,
    ownerMarks,
    ownerName,
    type TodoItem,
  } from "./model";

  let { nowMs }: { nowMs: number } = $props();

  /**
   * ⚠️ 显示名只取 i18n 的 `badge.me`（「我」），**不取 `account.info.name`** ——
   * 后者是登录账号（手机号），不是给人看的名字。理由写在
   * `TodoPanel.svelte` 的 `myName` 旁边（那里是同一件事的另一份实现）。
   */
  const myName = $derived(t().todo.badge.me);

  /**
   * 抽屉头部的小图标按钮（关闭）。
   *
   * ⚠️ 原来是手搓 `.x`：24×24 / `grid place-items` / 圆角 5px / 13px 的字符 `✕`。
   *    shadcn `Button size="icon-xs"` 正好 **24×24**（`size-6`），尺寸对得上，
   *    只剩三处要压回去：圆角 5px（默认是 `min(--radius-md,10px)`）、颜色（`--text-4`）、
   *    hover 底色。图标 `icon-xs` 自带 `[&_svg]:size-3`（12px），跟原 13px 字号的墨迹相当。
   *
   * ⚠️ `variant="ghost"` 的 hover 是 `bg-muted`，而抽屉一直用 `--accent`
   *    （跟左树、列表行同一层灰）⇒ 必须盖回来，否则同一次 hover 出现两种灰。
   */
  const closeBtn =
    "shrink-0 rounded-[5px] text-[color:var(--text-4)] hover:bg-accent hover:text-[color:var(--text-1)]";

  /**
   * 抽屉标题（点一下变输入框）。
   *
   * 换成 `Button variant="ghost" size="sm"` 后要压回五条：
   * - `h-auto`：`sm` 档的 `h-7` 会把标题固定成 28px，折行就裁字
   * - `whitespace-normal`：Button base 带 `whitespace-nowrap`，不压标题就**不折行**
   * - `w-full` + `justify-start` + `text-left`：base 是 `inline-flex`，不写文字会居中
   *   （项目不引 preflight，UA 的 `text-align:center` 会露出来 —— 第一阶段踩过）
   * - `px-0`：原来是 `padding: 0`，标题要贴着左缘（跟下面的元信息行共用一条左基准线）
   * - `hover:shadow-[0_0_0_3px_var(--accent)]`：原来 hover 是「底色往外扩 3px」，
   *   不改变盒子尺寸却让「这里能点」可见。标题常驻，给背景块会显重。
   *
   * 字号**必须显式写 `text-sm`**：`size="sm"` 带一条 `text-[0.8rem]`（**12.8px**），
   * 它会盖掉 base 的 `text-sm`（14px），跟原 `.d-title` 的 14px 差 1.2px。
   * （2026-12-06 实测：不写的时候 `fontSize` 就是 `12.8px` —— 注释写"不用写"是错的。）
   * - `px-1.5 -mx-1.5`：**两边必须同值**，这是重点。
   *   原 `.d-title` 是 `padding: 0`，而 `.d-title-input` 是 `padding: 2px 6px` +
   *   `margin: -2px -6px` —— 负 margin 把边框往外画 6px、文字却留在原地。
   *   静态侧换成 Button 后只需把这一对**同时**搬到两边（抽屉自己的设计语言：
   *   `.d-field` 也是 `padding: 6px 8px; margin: 0 -8px`），文字就两边都不动。
   *   2026-12-06 实测：只给编辑态 `px-1.5` 不加负 margin ⇒ 文字右跳 **6px**（1242→1248）。
   *   现在两边都 `+6/-6`，文字都在 17px（**两者一致**，不跳；跟左基准线的 16px 差 1px
   *   是 Button/Input base 的 `border` 1px transparent，原来编辑态也是 17px）。
   */
  const titleBtn =
    "h-auto w-full shrink justify-start whitespace-normal rounded-[4px] px-1.5 -mx-1.5 text-left " +
    "text-sm font-[var(--fw-strong)] leading-[1.4] text-[color:var(--text-1)] break-words cursor-text " +
    "hover:bg-accent hover:shadow-[0_0_0_3px_var(--accent)] " +
    "focus-visible:ring-0 focus-visible:outline-2 focus-visible:outline-offset-1 " +
    "focus-visible:outline-[color:var(--primary)]";

  /** done 的标题：淡一档 + 划线
   *  ⚠️ 淡用 `--text-3` 不是 `--text-4`：后者浅 3.25:1 / 深 3.48:1 低于 AA 4.5（#1793）。 */
  const titleBtnDone = "text-[color:var(--text-3)] line-through";
  /** cancelled 的标题：划线 + 同档淡（原 `--text-5` 浅 2.24:1 / 深 2.20:1，远低于 AA #1793） */
  const titleBtnCancelled = "text-[color:var(--text-3)] line-through";

  /**
   * 抽屉标题的**编辑态**输入框。
   *
   * ⚠️ 跟 `TodoPanel.svelte` 的 `titleInput` 是**同一套配方**（同一个动作，不能两副长相）：
   *    实色 `--primary` 边框 / 圆角 5px / `px-1.5 py-0.5` 正内边距。
   *
   * ⚠️⚠️ **原 `.d-title-input` 的 `padding: 2px 6px` + `margin: -2px -6px` 已删**。
   *    那套负 margin 是用来「抵消静态侧的 padding」的，而静态侧现在换成了
   *    带 `px-0` 的 Button（原来的 `.d-title` 就是 `padding: 0`）——
   *    **没有 padding 可抵消**，负 margin 只会把输入框往左拉出去。
   *    （面板那边 2026-12-06 实测过同类问题：负 6px 导致文字左挂 6px。）
   *
   * ⚠️ `focus-visible:ring-0`：Input 默认 `focus-visible:ring-3` 会画一圈青环，
   *    而这里那圈 `--primary` 边框就是真实的焦点指示（原注释 #1160 B2 逐条判定：
   *    编辑态输入框失焦即卸载，它可见的整段时间里它就是焦点元素）。
   *
   * ⚠️ `dark:bg-[var(--sunken)]` 不能省：Input base 带 `dark:bg-input/30`（半透明白），
   *    暗色下**压过** `bg-*`，不显式覆盖就是一层半透明白底（面板第一阶段实测踩过）。
   */
  const titleInput =
    "h-auto w-full rounded-[5px] border border-primary -mx-1.5 " +
    "bg-[var(--sunken)] dark:bg-[var(--sunken)] px-1.5 py-0.5 " +
    "font-[var(--fw-strong)] leading-[1.4] text-[color:var(--text-1)] " +
    "focus-visible:ring-0 focus-visible:border-primary";

  /**
   * 标签徽标 —— 跟 `TodoPanel.svelte` 的 `tagChip` **同配方**（同一个东西两处必须长一样）。
   *
   * ⚠️ 唯一不同的是 `max-width`：面板 `190px`，抽屉 `160px`。
   *    **不是随手改的**：抽屉总宽 560px，标签行还要跟 52px 的 `.k` 列共处，
   *    190px 的标签在窄行里会把这一行挤成三行。
   *    ⇒ 这是「同一形状、不同档」，不是「两张皮」。
   *
   * ⚠️ 四条压缩必须一起写（少一条元信息行就顶高）：
   *    `Badge` 默认 `h-5`(20px) / `px-2` / `rounded-4xl`(胶囊) / `text-xs`(12px)，
   *    而这里是 10px 小字行 ⇒ 不压就是「标签比标题还显眼」（面板第一阶段实测）。
   */
  const tagChip =
    "h-4 rounded-sm border-border bg-[var(--sunken)] dark:bg-[var(--sunken)] px-1.5 font-normal " +
    "text-ellipsis max-w-[160px] text-[length:var(--fs-label)] text-[color:var(--text-3)]";

  /**
   * 标签上的删除小叉 —— 默认透明，hover 整个标签才亮出来（否则每个标签都挂个 ✕ 太吵）。
   *
   * ⚠️ `Badge` 的 base 自带 `group/badge`，所以用 `group-hover/badge:opacity-100` 就能
   *    把原来 pr `.tag:hover .tag-x` 那条搬过来，**不用在 `.tag` 上另外挂 group**。
   *
   * ⚠️ 尺寸 13×13 是原 `.tag-x` 的（标签本身才 16px 高，用 `icon-xs` 的 24px 会撑破）。
   * ⚠️ 图标尺寸要加 `!`：`icon-xs` 自带 `[&_svg:not([class*='size-'])]:size-3`（12px），
   *    它比 `[&_svg]:size-2` **更具体**（多一个 `:not()`），不加 `!` 就被它压住。
   *    2026-12-06 实测：不加时 svg 是 12px，标签才 16px 高，图标几乎满框。
   */
  const tagRemove =
    "size-[13px] shrink-0 rounded-[3px] p-0 ml-[3px] opacity-0 " +
    "text-[color:var(--text-5)] hover:bg-[var(--danger-bg)] hover:text-[color:var(--danger)] " +
    "[&_svg]:size-2! group-hover/badge:opacity-100";

  /**
   * 「+ 标签」—— 虚线小胶囊（跟真标签同形、只是虚线 + 更淡，表示「这里不是标签，是入口」）。
   *
   * ⚠️ 用 `Button` 不用 `Badge`：它是个**可点入口**，不是展示用的徽标
   *    （用 Badge + onclick 会让屏幕阅读器认不出它是按钮）。
   */
  const tagAddChip =
    "h-4 shrink-0 rounded-sm border-dashed px-1.5 font-normal " +
    "text-[length:var(--fs-label)] text-[color:var(--text-5)] hover:bg-accent";

  /**
   * 日期编辑态的清空叉（`20×20`）—— 跟关闭按钮同一族，只是小一档。
   *
   * ⚠️ `onmousedown` 的 `preventDefault` 是**接线不是样式**：不阻止的话点击先把焦点
   *    从日期框抢走 → `blur` 触发 `commitDue()` 把日期写进去 → `clearDue()` 再删。
   *    两件事都跑，写多一次库。原来就是这样写的，换组件时**必须搬过来**。
   */
  const clearBtn =
    "size-5 shrink-0 rounded-[4px] text-[color:var(--text-4)] " +
    "hover:bg-accent hover:text-[color:var(--danger)] [&_svg]:size-[10px]!";

  /**
   * 元信息行里的**就地编辑输入框**（截止日期 / 新增标签）—— 两处共用一条。
   *
   * ⚠️ 原 `.e-date, .e-tag` 是一条共用规则（两个选择器一组），换组件后也得是**一条常量**，
   *    否则又会变成「两处各写一份」。
   *
   * ⚠️ `bg-[var(--pane-2)]` 是**必要的**：这一行本身在 `--sunken`（编辑态）上，
   *    输入框得用跟抽屉同色的 `--pane-2` 才浮得出来（原注释说“用了等于没变化”说的是编辑态背景，
   *    这里相反：行沉下去、框浮上来）。
   *
   * ⚠️ `dark:bg-[var(--pane-2)]` 不能省：Input base 带 `dark:bg-input/30`，暗色下会盖掉 `bg-*`。
   * ⚠️ 边框用 `--border-strong`（比默认 `--border` 重一档）：它是**行内嵌输入框**，
   *    不加重一档就跟 `.d-field` 的 hover 底色分不开。
   *
   * ⚠️⚠️ `md:text-[length:var(--fs-meta)]` **不能省**（2026-12-06 实测踩到）：
   *    `Input` base 带一条 `md:text-sm`（14px），而 tailwind-merge 把带变体的类
   *    **单独算一组** —— `text-[length:var(--fs-meta)]` 压不住 `md:text-sm`，
   *    宽屏下字号就是 14px 而不是 12px（我写注释时以为写一条就够了，实测才发现）。
   *    同理面板的 `titleInput` 也写着 `md:text-[15px]`。
   *    ⇒ 以后任何换 `Input` 的地方，压字号都得**带同一个 md 变体**。
   */
  const fieldInput =
    "h-auto min-w-0 flex-1 rounded-[5px] px-[6px] py-[3px] " +
    "border-[color:var(--border-strong)] bg-[var(--pane-2)] dark:bg-[var(--pane-2)] " +
    "text-[length:var(--fs-meta)] md:text-[length:var(--fs-meta)] text-[color:var(--text-1)] " +
    "focus-visible:ring-0 focus-visible:border-primary";

  /**
   * 归属的内联候选按钮（未分配 / @我 / @每个 agent）—— 三个以上实例共用一条。
   *
   * ⚠️ 原 `.e-opt` 的 `padding: 3px 9px` 是**手工定的小胶囊**，不是 shadcn 的 `xs` 档（h-6/px-2），
   *    所以要 `h-auto` + 自定义 padding 压回去，否则这一排会比原来高 12px。
   *
   * ⚠️ 选中态（`.e-opt.on`）**只换边框色和字色，不加背景**：
   *    背景留给 hover 和整行的 editing 态（三者叠在一起会看不出哪一层在生效）。
   */
  const optBtn =
    "h-auto shrink-0 rounded-[5px] border-border bg-[var(--pane-2)] dark:bg-[var(--pane-2)] " +
    "px-[9px] py-[3px] text-[length:var(--fs-label)] font-normal text-[color:var(--text-2)] " +
    "hover:bg-accent hover:text-[color:var(--text-2)]";

  /** 已选中的那个候选 */
  const optOn =
    "border-[color:var(--brand-line)] text-[color:var(--primary)] font-[var(--fw-medium)]";

  /**
   * 「待审批」/「已通过」两个状态徽标。
   *
   * ⚠️ 配色 **2026-12-06 煊拍板统一**（之前是本单自己定的，两处不一致）：
   *    待审批 = **warning 琥珀**（要人动手的东西不能是“不用注意”的绿）、
   *    已通过 = **绿**（这一条才代表“处理完了”）。两者都是**实线**。
   * ⇒ 跟面板 `pendingChip` 同一套 token（`--brand-*` / `--ok-*`），两处飘不了。
   *
   * ⚠️ 尺寸跟面板不一样（`h-auto px-[7px] py-px` vs 面板 `h-4 px-1.5`）是**故意的**：
   *    面板住在 10px 元信息行里（行高敏感），抽屉这一行宽松 —— 量过：抽屉 18px、面板 16px。
   */
  const reviewPendingChip =
    "ml-[7px] h-auto shrink-0 rounded-sm border-[color:var(--brand-line)] bg-[var(--brand-soft)] " +
    "px-[7px] py-px font-normal text-[length:var(--fs-label)] text-[color:var(--primary)]";
  const reviewApprovedChip =
    "ml-[7px] h-auto shrink-0 rounded-sm border-[color:var(--ok-line)] bg-[var(--ok-bg)] " +
    "px-[7px] py-px font-normal text-[length:var(--fs-label)] text-[color:var(--ok)]";

  /**
   * 元信息行里那个「点一下开始编辑」的按钮（截止 / 归属）。
   *
   * ⚠️ 原 `.v-btn` 不是普通按钮，它是**这一行的布局骨架**：
   *    `flex: 1; min-width: 0; flex-wrap: wrap` —— 值太长时在行内换行而不是把行撑宽。
   *    换 `Button` 后这三条必须显式压回来（base 是 `inline-flex` + `shrink-0`
   *    + `whitespace-nowrap`，不压就变成“不换行、被裁掉”）。
   *
   * ⚠️ `hover:bg-transparent` 是故意的：hover 高亮**整行**（`.d-field:hover`）。
   *    按钮自己再亮一层就变成“两层灰叠着”，看不出哪层是行、哪层是可点。
   *
   * ⚠️ `shrink` 要写在 `flex-1` 后面：两者展开后都碰 `flex-shrink`，
   *    `flex-1` 是 `1 1 0%`、base 的 `shrink-0` 是 `0` —— 让 `flex-1` 赢。
   */
  const fieldBtn =
    "h-auto min-w-0 flex-1 shrink flex-wrap justify-start gap-1.5 whitespace-normal rounded-sm " +
    "px-0 py-0 text-left text-[length:var(--fs-body)] font-normal " +
    "hover:bg-transparent";

  /**
   * ⭐ 「列表」那一行的下拉触发器（`Select.Trigger`）—— 跟 `fieldBtn` 同一副长相：
   * 无边框、文字靠左、hover 高亮由整行（`.d-field:hover`）负责。
   *
   * ⚠️ 必须把 shadcn `Select.Trigger` 自带的几条压回去，不压就「抽屉里突然长
   *    出一个带边框的 h-8 输入框」，跟其它字段不是同一副长相：
   *    `h-8`（32px，行会变高）· `border`（一圈默认边框）· `rounded-lg` ·
   *    `px-2 py-1` · `justify-between`。
   * ⚠️ `focus-visible:ring-0`：跟 `fieldBtn` 同一套焦点语言（行内的
   *    `focus-within` 已经画了框，再套一圈圆环就是两层）。
   * ⚠️ `*:data-[slot=select-value]:leading-[1.2]`：shadcn 的 trigger 给 value 那块
   *    套了 `flex` + 默认行高 ⇒ 实测 20px 高，这一行变成 32px（归属/标签/记录都是 29px）。
   *    压回 1.2 后 16.8px → 行高 29px，跟其他字段一样高（否则下面整块往下滴 3px）。
   */
  const fieldSelect =
    "h-auto min-w-0 flex-1 shrink justify-start gap-1.5 whitespace-normal rounded-sm " +
    "border-0 bg-transparent px-0 py-0 text-left text-[length:var(--fs-body)] font-normal " +
    "shadow-none hover:bg-transparent focus-visible:ring-0 " +
    "*:data-[slot=select-value]:leading-[1.2]";

  const item = $derived(todoStore.openedItem);

  /** 抽屉根 —— 焦点陷阱和「关闭后回原行」都要它 */
  let rootEl = $state<HTMLDivElement | null>(null);
  /** 追加笔记的草稿（**内存级**，不落盘） */
  /**
   * ⚠️ 笔记草稿的真相在 `MarkdownInput` 内部（ProseMirror 持有文档），
   * 但那个组件在 `{#if item}` **里面** ⇒ 关掉抽屉就销毁。
   *
   * 所以「关掉再打开同一条，草稿还在」必须**靠外面这个变量承接**：
   * 每次编辑 `onchange` 写回来，重建时用 `initialValue` 塞回去。
   */
  let noteDraft = $state("");
  let noteApi: MarkdownInputApi | null = $state(null);
  /** 打开时记住「谁给了我焦点」，关闭时还回去 */
  let returnFocusTo: HTMLElement | null = null;
  let panelEl = $state<HTMLDivElement | null>(null);
  /** 笔记滚动容器（`.d-notes`）—— 打开抽屉时把视图推到底，看到最新一条 */
  let notesEl = $state<HTMLDivElement | null>(null);

  /**
   * 打开 / 换条目 / 新增笔记后，笔记区自动滚到底。
   *
   * 判据：笔记是**因果链**，按 createdAt 正序渲染，最新的在最后 ——
   * 用户开抽屉要看的就是「最近发生了什么」，停在顶部等于看不见最新那条。
   *
   * ⚠️ 依赖必须**显式带上 `item.notes.length`**：只靠 `item?.id` 的话，
   *    在同一条里追加笔记时 effect 不会重跑，视图就停在旧位置。
   * ⚠️ 必须 `await tick()`：effect 跑在 DOM 更新前，直接读 `scrollHeight`
   *    还是旧的高度，滚不到刚渲染出来的那条。
   */
  $effect(() => {
    // 依赖采集：id 变（打开 / 换条目）和笔记数变（追加）都要触发
    const id = item?.id ?? null;
    const noteCount = item?.notes.length ?? 0;
    if (id === null || noteCount === 0) return;
    void (async () => {
      await tick();
      // tick 之后重新读：换条目 / 关闭可能已经让 notesEl 换了元素或变 null
      const el = notesEl;
      if (el) el.scrollTop = el.scrollHeight;
    })();
  });

  /**
   * 详情里的作者显示名。
   *
   * ⚠️ **不走 `ownerMarks`** —— 那个函数会在「作者 == 归属」时把 author 置 null
   *    （列表行需要，避免 `#煊 @煊`），而详情要的就是「这条谁建的」，跟派给谁无关。
   *    直接读 `createdBy`，少一个会静默吞掉信息的中间层。
   */
  /**
   * agent 裸 id → 统一显示名 `Nickname(ID)`（真源现算，不缓存）。
   */
  const labelOf = (id: string) => getManagers().agents.labelOf(id);

  const authorName = $derived(item ? ownerName(item.createdBy, myName, null, labelOf) : null);

  function marks(it: TodoItem) {
    return ownerMarks(it, myName, labelOf);
  }

  /**
   * 摇铃叫 assignee 来看这条（#1474）。
   *
   * 防抖靠 `bellBusy`：连点只发一封。成功后记时刻显示「已响铃」，
   * 失败把错误抛给上层 toast（store.ringBell 不吞错）。
   */
  async function ringBell() {
    if (!canRing || bellBusy || !item) return;
    bellBusy = true;
    try {
      await todoStore.ringBell(item.id);
      const at = Date.now();
      bellRangAt = at;
      // 值比对：换条目后 bellRangAt 已被清 0，这个旧 timer 就不该动新状态
      setTimeout(() => {
        if (bellRangAt === at) bellRangAt = 0;
      }, BELL_FEEDBACK_MS);
    } finally {
      bellBusy = false;
    }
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
  /** 编辑态（同一时刻只能编辑一项 —— 含标题） */
  type EditField = "title" | "assignee" | "tags" | null;
  let editing = $state<EditField>(null);
  /**
   * 截止日期 popover 开着没。
   *
   * ⚠️ 它**不在** `editing` 里 —— `editing` 管的是「字段原地变成输入框」，
   *    而日期现在是弹浮层，字段本身一直是那个按钮。混在一起会让
   *    「同一时刻只能编辑一项」那条规则（`editing` 一个变量）被撑破。
   */
  let dueOpen = $state(false);
  let tagDraft = $state("");
  /**
   * 「列表」下拉写失败的原文。
   *
   * ⚠️ 不共用面板的 `writeError`（抽屉是子组件，拿不到）；也不静静吞掉 ——
   *    点了没反应 = 用户反复点 = 以为选错人。
   */
  let listError = $state<string | null>(null);

  /**
   * 铃铛（#1474）：点了之后短暂显示「已响铃」，几秒后恢复，可再点。
   *
   * ⚠️ 不做永久禁用 —— 用户可能真要再催一次；也不做乐观成功 ——
   *    command 失败要如实报错，不能先骗一个「已通知」。
   */
  let bellRangAt = $state(0);
  let bellBusy = $state(false);
  const BELL_FEEDBACK_MS = 2400;

  /** 只有指派给某个 agent 才能摇铃；未指派 / 指派给用户本人都不行。 */
  const canRing = $derived(
    !!item && !!item.assignee && item.assignee.startsWith("agent:") && item.assignee.length > 6,
  );
  // ⚠️ 不能用 `Date.now() - bellRangAt`：Date.now() 不是响应式依赖，derived 不会随时间重算
  //    ⇒「已响铃」永不消失。改成 ringBell 里 setTimeout 把 bellRangAt 清零。
  const bellRang = $derived(bellRangAt > 0);

  // ── 标题编辑 ──
  let titleDraft = $state("");
  let titleEl = $state<HTMLInputElement | null>(null);
  /**
   * 打开标题编辑的时刻。
   *
   * ⚠️ `onblur` 在打开后的头 200ms 内**不算提交** —— 这不是防手抖，
   * 是防**浏览器自己的焦点转移**（点标题 → 输入框出现 → 浏览器把焦点
   * 挪走 → 立刻 blur → 输入框闪退）。
   *
   * ⚠️ 这个坑**快通道的合成事件测不出来**（合成 click 绕过真实焦点流程 ⇒ 假阳性）。
   * 已有先例：TodoPanel 里左树改名踩过一模一样的坑，那里也有同样的 grace。
   * 教训：**涉及焦点的东西，必须用真实点击验。**
   */
  let titleOpenedAt = 0;
  const TITLE_BLUR_GRACE_MS = 200;

  let lastId: string | null = null;
  $effect(() => {
    const cur = item?.id ?? null;

    // 关闭：收起编辑态，但**草稿保留**（下次打开同一条还在）
    if (cur === null) {
      editing = null;
      dueOpen = false; // 浮层必须跟着抽屉一起消失（否则会飘在列表上方）
      listError = null; // 写失败的红字不跨下一次打开
      return;
    }

    // ⭐ 换了条目：**所有"属于这一条"的临时状态全清**
    //
    // ⚠️ 这里必须只有**一处**。曾经拆成两个 effect（一个清 draft、一个清 editing），
    //    两个都读写 lastId —— 第一个更新完，第二个的条件永远为假，
    //    结果「换条目时编辑态收不起来」（实测踩到）。
    //    判据：**"换条目要重置什么"是一件事，集中在一处，加东西时才不会漏。**
    if (lastId !== null && cur !== lastId) {
      noteDraft = "";
      editing = null;
      dueOpen = false;
      tagDraft = "";
      titleDraft = "";
      bellRangAt = 0; // 铃铛的「已响铃」不跨条目残留
      listError = null; // 「列表」写失败的红字不跨条目残留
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

    /**
     * ⚠️ **⌘⏎ 的提交不在这里处理** —— 归 `MarkdownInput` 的 `submitMode="cmd-enter"`。
     *
     * 原因：Enter 的语义现在**只有一处定义**（组件的 `handleKeyDown`），
     * 这正是抽组件的意义。这里再写一遍就是两处定义 ⇒ 焦点在输入框时按 ⌘⏎
     * 会**提交两次**（组件一次 + 冒泡到这里再一次）。
     *
     * （另一层原因：草稿的正文在 ProseMirror 手里，这一层**根本读不到** ——
     *   旧代码能 `void submit()` 是因为草稿变量当时住在本组件。）
     */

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

  async function submit(md: string) {
    const cur = item;
    if (!cur) return;
    const body = md.trim();
    if (body === "") return;
    noteDraft = "";
    noteApi?.clear();
    await todoStore.addNote(cur.id, body);
  }

  /**
   * 审批 done 条目（#1362）：通过 / 打回。
   *
   * 两者都是**先清草稿再提交** —— 跟 `submit()` 同一套「写完就清空」的手感。
   * 真正的 patch 形状在 `store.review` → `model.reviewPatch`，这里只负责
   * 读草稿、清 UI、调入口。空串由 store 挡（组件这层 disabled 只是提示）。
   */
  async function approveReview() {
    const cur = item;
    if (!cur || cur.status !== "done") return;
    const body = noteDraft.trim();
    noteDraft = "";
    noteApi?.clear();
    await todoStore.review(cur.id, "approve", body);
  }

  async function rejectReview() {
    const cur = item;
    if (!cur || cur.status !== "done") return;
    const body = noteDraft.trim();
    noteDraft = "";
    noteApi?.clear();
    await todoStore.review(cur.id, "reject", body);
  }

  /**
   * 取消这条待办（软删成 `cancelled`，数据不丢、能改回）。
   *
   * ⚠️ **对用户是「取消」，不是「删除」**（煊 2026-12-07）：后端只把 status
   *    翻成 `cancelled`，一个字节都不掉。文案说「删除」，人会以为找不回来了。
   * ⚠️ 但**函数名和 store API 还叫 delete**：`deleteItem` / IPC `deleteTodoItem`
   *    是跨 Rust 的契约（core 那边也叫 `delete_item`），改一截名字而留另一截
   *    只会让人两边对不上。所以只改呈现层，并在这一行写明原因。
   * ⚠️ 这是**人**的动作，不是 #19 那个「请求取消发消息给 agent」。
   *    不占列表圆圈（那归 toggleDone），跟关闭键分开防误触。
   */
  async function deleteOne() {
    const cur = item;
    if (!cur || cur.status === "cancelled") return;
    await todoStore.deleteItem(cur.id);
    close();
  }

  /**
   * ⭐ 移入废纸篓（v7）—— 只给 done 条目。
   *
   * ⚠️ 跟 `deleteOne()`（status 翻 `cancelled`）**不是一件事**：这里不动 status，
   *    done 还是 done —— 只是从正常视图消失，废纸篓里能整桶恢复。
   * ⚠️ 扔完这条就不在当前视图里了 ⇒ `openedItem` 变 null，抽屉自己收到（这里显式关
   *    一下是为了不留那半帧）。
   */
  async function trashOne() {
    const cur = item;
    if (!cur || cur.status !== "done") return;
    await todoStore.trashItem(cur.id);
    close();
  }

  // ════════════ 标题编辑 ════════════

  function startEditTitle() {
    const cur = item;
    if (!cur) return;
    titleDraft = cur.content;
    titleOpenedAt = Date.now();
    editing = "title";
    // 等 input 挂上来再聚焦（否则 titleEl 还是 null）
    queueMicrotask(() => {
      titleEl?.focus();
      titleEl?.select(); // 全选：改标题多半是重写，不是补字
    });
  }

  function cancelTitle() {
    editing = null;
    titleDraft = "";
  }

  /**
   * blur 提交（带 grace，见 `titleOpenedAt` 的说明）。
   *
   * ⚠️ 打开后 200ms 内的 blur 直接忽略 —— 但**不取消编辑态**
   * （那是浏览器抢焦点，不是用户离开）。否则输入框会闪退。
   */
  function onTitleBlur() {
    if (Date.now() - titleOpenedAt < TITLE_BLUR_GRACE_MS) return;
    void commitTitle();
  }

  /**
   * 提交标题。
   *
   * ⚠️ **空标题一律不提交** —— 业务层不校验（`cur.content = v.clone()` 直接写），
   * 所以表现层必须拦住。否则用户清空后失焦，条目就变成一个看不见的空白行。
   *
   * ⚠️ 没变就不发请求（省一次 refresh，也避免界面闪）。
   */
  async function commitTitle() {
    const cur = item;
    if (!cur || editing !== "title") return;

    const next = titleDraft.trim();
    if (next === "" || next === cur.content) {
      cancelTitle();
      return;
    }
    editing = null;
    titleDraft = "";
    await todoStore.patchItem(cur.id, { content: next });
  }

  // ════════════ 元信息编辑 ════════════
  //
  // ⚠️ **原地替换**，不弹浮层 —— 抽屉已经是一层，浮层会叠三层。
  // ⚠️ 同一时刻只能编辑一项（一个 `editing` 变量）—— 两项同时开着，
  //    用户不知道焦点在哪儿（跟抽屉"焦点只在一处"是同一个判据）。

  /**
   * 归属候选。
   *
   * ⭐ 2026-11-10 改（#354）：从 **agent manager（真源）** 取，不再从 items 反推。
   *
   * 收益：**能指派「从没在 todo 里出现过」的 agent** ——
   * 以前只能在「已经碰过 todo 的人」里选，等于凭空少了一半候选。
   *
   * ⚠️ 仍然把 `items` 传进去 —— 那是为**历史数据兜底**：
   *    老 todo 的 assignee 可能指向一个已经被删掉的 agent，
   *    下拉里必须有它，否则用户没法把它改成别人（见 `assigneeCandidates` 注释）。
   */
  /**
   * 归属候选 —— **跟列表右键菜单的「派给 ▸」共用同一份**（`agent-ids.svelte.ts`）。
   *
   * ⚠️ 以前这里是本组件自己的一段 `$effect` + 一个 `realAgentIds`。
   *    右键菜单要加「派给」时**必须复用同一份**：各写一套不会报错，
   *    只会某天变成「抽屉里选得到小肆、右键里没有」—— 那种漂移没人查得出来。
   *
   * ⚠️ 候选装的是 **agent id**，不是显示名。混进显示名会让同一 agent 出现两条
   *    （`@adai` 和 `@阿呆`）—— 实测踩过，细节在 `assigneeCandidates` 的注释里。
   */
  const candidates = $derived(assigneeCandidates(todoStore.items, agentIds.ids));

  /**
   * 所属列表的候选（分组树）—— **跟条目右键「移动到 ▸」同一份**：
   * `buildTree(todoStore.groups, todoStore.lists)`。
   *
   * ⚠️ 不自己拼 groups / lists：两处口径一分叉，早晚变成「右键里选得到、抽屉里没有」。
   */
  const tree = $derived(buildTree(todoStore.groups, todoStore.lists));

  /**
   * 「拉 agent 列表失败」的标志（#1366）—— 直接来自共用模块。
   *
   * ⚠️ 为什么必须**显示出来**而不是只 `console.error`：
   *    拉不到时下拉只剩「未指派 / 我」两项，跟「这台机器确实只有我一个 agent」
   *    **长得一模一样**，用户分不出「真没别人」和「列表没加载出来」。
   *    ⇒ 静默半成功比明确失败贵。
   */
  const agentLoadFailed = $derived(agentIds.failed);

  /* 拉一次 agent 列表（幂等 —— 两个视图同时挂载也只发一次请求）。 */
  $effect(() => {
    void agentIds.load();
  });

  /**
   * ⭐ **截止日期 = shadcn Calendar + Popover**（煊 2026-12-07 拍板）。
   *
   * ## 换掉了什么
   *
   * 原来是 `<Input type="date">` —— 外层虽然是 shadcn 的 `Input`，
   * 但 `type="date"` 把渲染和弹层交给了**浏览器自己的日历控件**：
   * Chromium 弹的是英文 `Dec 2026` / `Su Mo Tu…`，Safari / Firefox 又各不相同，
   * 主题变量一个都不认。那行 `[color-scheme:light_dark]` 就是给它打的补丁
   * （唯一作用是别在暗色下白得刺眼）—— 真组件不需要补丁。
   *
   * ## ⚠️ 推翻了文件开头「编辑态原地替换、不弹浮层」那条
   *
   * 那条的理由是「抽屉已经是一层，再弹一层会叠三层」。这里重新算过：
   *   · 抽屉是手搭的 `div.scrim(z-20) + div.drawer`，**不是** shadcn 的 modal，
   *     它没有自己的 portal 层；
   *   · Popover 的 content 走 portal 到 body、`z-50`，只盖一层，不参与抽屉的方向键/焦点陷阱。
   * ⇒ 实际是「抽屉一层 + 浮层一层」，跟「三层」不是一回事。
   * ⚠️ 代价是真的会盖住字段左侧一小块：日历浮层实测 **232×278**（`getBoundingClientRect`，
   *    不是估的），抽屉 560px —— 选完自动关，只盖一瞬间。
   *
   * ## 为什么不再有 `commitDue` / `onblur` / `Enter`
   *
   * 原来值先进草稿 `dueDraft`，靠 `Enter` / `blur` 提交，于是要处理
   * 「blur 和 Enter 都触发 ⇒ 发两次 IPC」的幂等，还要给清空叉挂 `onmousedown`
   * 防止 blur 抢跑。日历是**点一下就是一个决定**，这两处竞态整个消失。
   *
   * ⚠️ `v.toString()` 是 `YYYY-MM-DD`（`@internationalized/date` 的契约），
   *    所以直接喂 `dateInputToIso` —— 跟旧的 input 值**同一个入口**，
   *    「本地日期 → 当天本地 00:00 的 ISO」这条换算不重写第二份。
   */
  const dueValue = $derived.by((): DateValue | undefined => {
    const s = isoToDateInput(item?.dueAt ?? null);
    return s ? parseDate(s) : undefined;
  });

  /** 选了某一天 ⇒ 立即写库（没有草稿中间态）。 */
  async function pickDue(v: DateValue | undefined) {
    const cur = item;
    if (!cur || !v) return;
    dueOpen = false;
    const next = dateInputToIso(v.toString());
    if (next === null) return;
    const curIso = cur.dueAt ?? null;
    // 没变就不发请求（省一次 refresh，也避免界面闪一下）—— 同旧 commitDue
    if (curIso !== null && Date.parse(next) === Date.parse(curIso)) return;
    await todoStore.patchItem(cur.id, { dueAt: next });
  }

  async function clearDue() {
    const cur = item;
    if (!cur) return;
    dueOpen = false;
    await todoStore.patchItem(cur.id, { dueAt: "" });
  }

  async function setAssignee(v: string | null) {
    const cur = item;
    if (!cur) return;
    editing = null;
    // 空串 = 未指派（同上）
    await todoStore.patchItem(cur.id, { assignee: v ?? "" });
  }

  /**
   * ⭐ 改「所属列表」（煊 2026-12-15 派单：抽屉的列表字段加下拉选择）。
   *
   * ⚠️ 走 `todoStore.moveItemToList` —— 跟条目右键「移动到 ▸」**同一个入口**：
   *    值转换（空串 ⇄ null）、撤销存原值、「已移到 X · 撤销」的提示全在那一处。
   *    这里**不直接 patchItem** —— 否则就会变成第二个写法。
   * ⚠️ 移走之后条目很可能离开当前视图 ⇒ `openedItem` 查不到、抽屉自己关；
   *    toast 在 TodoPanel（fixed + z-2001），抽屉关了提示还看得见。
   * ⚠️ 失败写 `listError`（不静默）：列表没改重、界面写一句。
   */
  async function pickList(v: string) {
    const cur = item;
    if (!cur) return;
    try {
      await todoStore.moveItemToList(cur, listIdFromMenuValue(v));
      listError = null;
    } catch (e) {
      listError = e instanceof Error ? e.message : String(e);
    }
  }

  async function addTag() {
    const cur = item;
    if (!cur) return;
    const t = tagDraft.trim();
    if (t === "") return;
    if (cur.tags.includes(t)) {
      tagDraft = ""; // 重复的不加，但也不报错（静默忽略比弹提示轻）
      return;
    }
    tagDraft = "";
    // ⚠️ tags 是**全量替换**（见 TodoItemPatch 注释）—— 所以要把旧的带上
    await todoStore.patchItem(cur.id, { tags: [...cur.tags, t] });
  }

  async function removeTag(tag: string) {
    const cur = item;
    if (!cur) return;
    await todoStore.patchItem(cur.id, { tags: cur.tags.filter((x) => x !== tag) });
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
    <!-- `data-resize-host` —— 笔记输入框拖拽调高度的上限基准（抽屉高度的 1/3） -->
    <div
      class="drawer"
      bind:this={panelEl}
      role="dialog"
      aria-modal="true"
      aria-label={item.content}
      tabindex="-1"
      data-resize-host
      onkeydown={onKeydown}
    >
      <!-- ── ① 头（钉住）── -->
      <div class="d-head">
        <div class="grow">
          {#if editing === "title"}
            <!--
              ⭐ 标题可编辑（煊 2026-10-21）。
              ⚠️ 用 `<input>` 不是 `<textarea>`：标题是**一句短话**，
                 多行会让"它到底是标题还是正文"变模糊。
              ⚠️ Enter 提交 / Esc 取消 / blur 提交（带 grace，见 titleOpenedAt）
            -->
            <Input
              class={titleInput}
              bind:ref={titleEl}
              bind:value={titleDraft}
              onkeydown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void commitTitle();
                }
                if (e.key === "Escape") {
                  e.preventDefault();
                  // ⚠️ 必须 stopPropagation —— 否则会冒泡到抽屉的 onKeydown，
                  //    抽屉收到 Esc 就**整个关掉**（实测踩到：只想取消编辑，结果抽屉没了）
                  e.stopPropagation();
                  cancelTitle();
                }
              }}
              onblur={() => onTitleBlur()}
            />
          {:else}
            <!--
              ⚠️ 用 `<button>` 包住标题，不是给 div 加 onclick ——
                 button 天生可聚焦 / 可回车触发 / 屏幕阅读器认。
            -->
            <Button
              variant="ghost"
              size="sm"
              class={cn(
                titleBtn,
                item.status === "done" && titleBtnDone,
                item.status === "cancelled" && titleBtnCancelled,
              )}
              onclick={() => startEditTitle()}
              title={t().todo.drawer.editTitle}
            >
              {item.content}
            </Button>
          {/if}
        </div>
        <!--
          ⭐ 铃铛（#1474）：用户主动点，叫 assignee 来看这条。
          ⚠️ 只有指派给 agent 才可点；未指派 / 指派给用户本人置灰（后端也兜底防绕过）。
          ⚠️ 点了短暂变 BellRing +「已响铃」，2.4s 后恢复；连点靠 bellBusy 防抖。
        -->
        <Button
          variant="ghost"
          size="icon-xs"
          class={cn(
            closeBtn,
            bellRang && "text-[color:var(--primary)]",
            !canRing && "opacity-40",
          )}
          onclick={ringBell}
          disabled={!canRing || bellBusy}
          title={!canRing ? t().todo.drawer.ringDisabled : bellRang ? t().todo.drawer.ringSent : t().todo.drawer.ringHint}
          aria-label={bellRang ? t().todo.drawer.ringSent : t().todo.drawer.ringHint}
          data-bell-rang={bellRang ? "1" : "0"}
        >
          {#if bellRang}
            <BellRing />
          {:else}
            <Bell />
          {/if}
        </Button>
        <!--
          ⭐ 移入废纸篓（v7）—— **只给 done 条目**（跟右键菜单里那一项同一个入口）。

          ⚠️ 为什么是图标按钮而不是按钮行里再加一颗字：done 的按钮行已经有
             「+ 附件 | 通过/提交 | 打回」三颗，再加一颗会往下一行掉；
             而这一颗跟铃铛/关闭一样属于「对这条记录动手」的头区动作。
          ⚠️ pending / doing 不显示：它们有自己的「取消」（`noteTools`）。
        -->
        {#if item.status === "done"}
          <Button
            variant="ghost"
            size="icon-xs"
            class={closeBtn}
            onclick={() => void trashOne()}
            title={t().todo.drawer.trashItemHint}
            aria-label={t().todo.drawer.trashItem}
          >
            <Trash2 />
          </Button>
        {/if}
        <Button
          variant="ghost"
          size="icon-xs"
          class={closeBtn}
          onclick={close}
          title={t().todo.drawer.close}
          aria-label={t().todo.drawer.close}
        >
          <X />
        </Button>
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
            {#if isPendingApproval(item)}
              <Badge variant="secondary" class={reviewPendingChip}>{t().todo.badge.pendingReview}</Badge>
            {:else if isApproved(item)}
              <Badge variant="secondary" class={reviewApprovedChip}>{t().todo.badge.approved}</Badge>
            {/if}
          </span>
          {#if item.status === "pending"}
            <span class="muted">{t().todo.drawer.statusHint}</span>
          {/if}
        </div>

        <!--
          ⭐ 元信息**可编辑**（除了状态）。
          ⚠️ 除截止日期外，编辑态是**原地替换** —— 抽屉已经是一层，再弹一层会叠三层。
          ⚠️ **截止日期是例外**（煊 2026-12-07 拍板）：浏览器自带的日历控件
             （`<input type="date">` 弹的那套）不认我们的主题，Chrome / Safari / Firefox
             三套长相、一套英文月份名。换成 shadcn 的 Popover + Calendar。
             层数重算过：抽屉是手搭的 `scrim(z-20)`，Popover portal 到 body、`z-50`
             ⇒ 仍然只有一层浮层，跟「三层」不是一回事。理由见 `dueValue` 上面的注释。
        -->
        <div class="d-field">
          <span class="k">{t().todo.drawer.due}</span>
          <Popover.Root bind:open={dueOpen}>
            <Popover.Trigger>
              {#snippet child({ props })}
                <Button {...props} variant="ghost" size="sm" class={fieldBtn}>
                  {#if dueLabel(item.dueAt, nowMs, t().todo.due)}
                    <span class="v" class:overdue={isOverdue(item, nowMs)}>
                      {dueLabel(item.dueAt, nowMs, t().todo.due)}
                    </span>
                  {:else}
                    <span class="v empty">{t().todo.drawer.dueEmpty}</span>
                  {/if}
                </Button>
              {/snippet}
            </Popover.Trigger>
            <!--
              ⚠️ `w-auto p-0`：`.cn-popover-content` 自带 `w-72`（288px）和 `p-2.5`，
                 日历自己已有 `.cn-calendar` 的 `p-2` ⇒ 不压掉就是 288px 宽 + 双套内边距。
              ⚠️ `locale` 不传就恒为 `en-US`（`calendar.svelte` 的默认值），
                 中文下会显示 `December 2026` / `Su Mo`。
            -->
            <Popover.Content class="w-auto p-0" align="start">
              <Calendar
                type="single"
                value={dueValue}
                placeholder={dueValue}
                locale={getLocale()}
                calendarLabel={t().todo.drawer.calendarLabel}
                onValueChange={(v) => void pickDue(v)}
              />
            </Popover.Content>
          </Popover.Root>
          {#if item.dueAt}
            <!--
              ⚠️ 这里原来的 `onmousedown` preventDefault 是**防原生日期框 blur 抢先写库**的接线。
                 日历是点一下就是一个决定、没有 blur 提交路径 ⇒ 那条接线跟着没了，
                 不是因为不好看。删掉的理由要能说清，不能只删不解释。
            -->
            <Button
              variant="ghost"
              size="icon-xs"
              class={clearBtn}
              title={t().todo.drawer.clear}
              onclick={() => void clearDue()}><X /></Button
            >
          {/if}
        </div>

        <div class="d-field" class:editing={editing === "assignee"}>
          <span class="k">{t().todo.drawer.assignee}</span>
          {#if editing === "assignee"}
            <!-- ⚠️ 内联下拉，不是浮层（浮层会盖住抽屉，叠三层） -->
            <div class="e-menu">
              <Button
                variant="outline"
                size="xs"
                class={cn(optBtn, item.assignee === null && optOn)}
                onclick={() => void setAssignee(null)}
              >
                {t().todo.drawer.assigneeNone}
              </Button>
              <Button
                variant="outline"
                size="xs"
                class={cn(optBtn, item.assignee === "user" && optOn)}
                onclick={() => void setAssignee("user")}
              >
                <span class="mk assignee me"><span class="sig">@</span>{myName}</span>
              </Button>
              {#each candidates as name (name)}
                <Button
                  variant="outline"
                  size="xs"
                  class={cn(optBtn, item.assignee === `agent:${name}` && optOn)}
                  onclick={() => void setAssignee(`agent:${name}`)}
                >
                  <span class="mk assignee"><span class="sig">@</span>{labelOf(name)}</span>
                </Button>
              {/each}
              {#if agentLoadFailed}
                <!-- ⚠️ 候选列表没拉到 ⇒ 必须**看得见**（否则「只有两项」跟「真没别人」长得一样） -->
                <div class="e-note">{t().todo.drawer.assigneeLoadFailed}</div>
              {/if}
            </div>
          {:else}
            <Button variant="ghost" size="sm" class={fieldBtn} onclick={() => (editing = "assignee")}>
              {#if marks(item).assignee !== null}
                <span class="v">
                  <span class="mk assignee" class:me={marks(item).assigneeIsMe}>
                    <span class="sig">@</span>{marks(item).assignee}
                  </span>
                </span>
              {:else}
                <span class="v empty">{t().todo.drawer.assigneeEmpty}</span>
              {/if}
            </Button>
          {/if}
        </div>

        <div class="d-field" class:editing={editing === "tags"}>
          <span class="k">{t().todo.drawer.tags}</span>
          <span class="v">
            {#each item.tags as tag (tag)}
              <Badge variant="secondary" class={tagChip}
                >{tag}<Button
                  variant="ghost"
                  size="icon-xs"
                  class={tagRemove}
                  title={t().todo.drawer.removeTag}
                  onclick={() => void removeTag(tag)}><X /></Button
                ></Badge
              >
            {/each}
            {#if editing === "tags"}
              <Input
                class={fieldInput}
                bind:value={tagDraft}
                placeholder={t().todo.drawer.tagPlaceholder}
                onkeydown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void addTag();
                  }
                  if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation(); // ⚠️ 同上
                    editing = null;
                    tagDraft = "";
                  }
                }}
                onblur={() => {
                  if (tagDraft.trim() === "") editing = null;
                }}
              />
            {:else}
              <Button variant="outline" size="xs" class={tagAddChip} onclick={() => (editing = "tags")}>
                {t().todo.drawer.tagAdd}
              </Button>
            {/if}
          </span>
        </div>

        <!--
          ⭐ **所属列表**（煊 2026-12-07 派单：显示出来；2026-12-15 又派单：改成下拉选择改）。

          ⚠️ 显示值用 `item.listName` / `item.groupName`，**不去查树** —— 它们是后端
             **读时 join** 好的（见 `TodoItem.listName` 的注释）。
          ⚠️ 候选树走 `buildTree(todoStore.groups, todoStore.lists)`（`tree` derived）——
             跟条目右键「移动到 ▸」**同一份**，不自己拼第二份。
          ⚠️ 值转换走 `itemMenuValue` / `listIdFromMenuValue`（`""` = 无列表）——
             不就地手写 `=== "" ? null`：空串 = 清空是后端契约（同右键菜单）。
          ⚠️ 写库走 `todoStore.moveItemToList` —— 跟右键**同一个入口**
             （值转换、撤销存原值、「已移到 X · 撤销」提示全在那一处）。
          ⚠️ 浮层 portal 到 body（z-50）—— 跟「截止」的 Popover 同层级，不算叠三层；
             content 不在 `.drawer` 里 ⇒ 不参与抽屉的 Tab 焦点陷阱。
          ⚠️ 移走后条目可能离开当前视图 ⇒ `openedItem` 查不到、抽屉自己会关；
             toast 挂在 TodoPanel（fixed + z-2001），抽屉关掉也看得见。
        -->
        <div class="d-field" class:editing={listError !== null}>
          <span class="k">{t().todo.drawer.list}</span>
          <Select.Root
            type="single"
            value={itemMenuValue(item.listId)}
            onValueChange={(v) => void pickList(v)}
          >
            <Select.Trigger class={fieldSelect} aria-label={t().todo.drawer.list}>
              <Select.Value>
                {#if item.listName}
                  {#if item.groupName}<span class="muted">{item.groupName} / </span>{/if}{item.listName}
                {:else}
                  {t().todo.drawer.listNone}
                {/if}
              </Select.Value>
            </Select.Trigger>
            <Select.Content>
              {#each tree.groups as entry (entry.group.id)}
                {#if entry.lists.length > 0}
                  <Select.Group>
                    <Select.GroupHeading>{entry.group.name}</Select.GroupHeading>
                    {#each entry.lists as l (l.id)}
                      <!-- ⚠️ `value` 是**列表 id**（已经是 "" 以外的字符串）—— 空串专留给「无列表」 -->
                      <Select.Item value={l.id}>{l.name}</Select.Item>
                    {/each}
                  </Select.Group>
                {/if}
              {/each}
              {#if tree.ungrouped.length > 0}
                <Select.Group>
                  <Select.GroupHeading>{t().todo.sections.ungrouped}</Select.GroupHeading>
                  {#each tree.ungrouped as l (l.id)}
                    <Select.Item value={l.id}>{l.name}</Select.Item>
                  {/each}
                </Select.Group>
              {/if}
              <!-- ⭐ 末尾「无列表」：`value=""`（bits-ui 里空串是合法选项值）—— 跟右键子菜单末尾那一项同一句台词 -->
              <Select.Item value="">{t().todo.actions.moveToNone}</Select.Item>
            </Select.Content>
          </Select.Root>
        </div>
        {#if listError}
          <!-- ⚠️ 写失败必须看得见（静默失败 = 用户反复选） -->
          <div class="e-note">{listError}</div>
        {/if}

        <!--
          ⭐ **作者**（`#` 谁建的）—— 详情里**总显示**（同上派单）。

          ⚠️ 以前这里是 `{#if marks(item).author !== null}`，而 `ownerMarks` 在
             「作者 == 归属」时把 author 置 null（为了在列表行里避开 `#煊 @煊` 的噪音）。
             后果：**自己建、自己派的条目，详情里根本看不到「记录」那一行** ——
             那才是「作者显示不出来」的真正原因，不是没实现。
             详情是「把一条看全」的地方，取舍跟列表行不同：这里直接读 `createdBy`。
        -->
        {#if authorName !== null}
          <div class="d-field ro">
            <span class="k">{t().todo.drawer.created}</span>
            <span class="v muted2">
              <span class="mk author"><span class="sig">#</span>{authorName}</span>
            </span>
          </div>
        {/if}

        <!--
          这里**没有**取消入口 —— done 条目只有审批（打回 / 通过）。

          ⚠️ 煊 2026-12-07 定：done 也不给取消入口，取消只留 pending / doing 的按钮行
             （`noteTools`）那一处。原来这里一整行「⊘ 取消这条 + 灰字说明」独占一行，
             而 done 的按钮行已经在回答「要不要收下这条」—— 两个动作并排会互相稀释。
          ⚠️ cancelled 条目同样不给入口（已经取消了）。
          ⚠️ 底层 `deleteOne()` / `store.deleteItem` / IPC `deleteTodoItem` 一个字没动 ——
             代码里这个名字说的是「后端做了什么」（status 翻 cancelled），不是「界面该怎么说」。
        -->
      </div>

      <div class="d-sep"></div>

      <!-- ── ③ 笔记（唯一滚动的区域）── -->
      <div class="d-notes" bind:this={notesEl}>
        <div class="d-notes-h">
          {t().todo.drawer.notes}<span class="n">{item.notes.length}</span>
        </div>

        {#if item.notes.length === 0}
          <div class="pt-[26px] text-center">
            <div class="mb-[5px] text-[length:var(--fs-body)] text-[color:var(--text-3)]">{t().todo.drawer.notesEmpty}</div>
            <div class="text-[length:var(--fs-label)] leading-[1.7] text-[color:var(--text-5)]">{t().todo.drawer.notesEmptyHint}</div>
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
                <!--
                  ⭐ 用 `MarkdownBody`（跟聊天气泡**同一个组件**），不用 `MarkdownView`。
                  后者是**文档查看器**（820px 宽 / 40px padding / 大标题），
                  塞进 560px 的便条卡片里必须靠一堆 `:global(.md ...)` 覆盖压回来
                  —— 而且它**没有**聊天气泡那些增强（图片失效占位 / 附件卡片 /
                  点击打开 / 悬停预览），所以附件会显示成浏览器的破图。

                  判据：**同一个东西在两处就该长一个样。**
                -->
                <MarkdownBody source={note.body} />
              </div>
            </div>
          {/each}
        {/if}
      </div>

      <!--
        ── ④ 底（钉住 · 追加笔记）──
        ⭐ `data-resize-edge` 现在在**壳**上（shadcn `InputGroup.Root`）——
        拖拽手柄要贴的是用户看见的那条框，不再是 `.d-foot` 的 `border-top`。
        做法跟聊天 `.composer` 完全一致（一个边界只留一个视觉表现）。
      -->
      <div class="d-foot">
        {#if item.status === "cancelled"}
          <div class="rounded-[var(--r-item)] border border-dashed border-border bg-[var(--sunken)] px-[11px] py-[9px] text-center text-[length:var(--fs-meta)] text-[color:var(--text-5)]">{t().todo.drawer.cancelledNoNote}</div>
        {:else}
          <!--
            ⭐ 通用 markdown 输入框 —— 跟聊天用**同一个组件 + 同一套外壳**：
            · `layout="stack"`（工具栏在下面一行，不再是按钮挤在右侧）
            · 外壳 = shadcn `InputGroup.Root` + `.composer-shell`（2026-12-06 煊定）
              ⇒ 圆角框 + 四边 border，跟聊天 / 待办新建一处一个形状

            历史（别改回去）：2026-10-22 曾把 `.d-input`（下沉底 + 四边 border）拆掉，
            改成「一条 border-top 分隔 + 无框」—— 理由是「同一个输入组件两处长得不一样
            = 用户要重新认一遍」。方向对，结论反了：真正一样的是**有框**那边
            （聊天 issue 297 拆墙后就是圆角框），无框才是少数派。
            判据：**同一个东西在两处就该长一个样**（差别只在尺寸档）。

            ⚠️ `h-auto` / `has-disabled:opacity-100` 必须给（理由同 `TodoPanel` 那条）。
            ⚠️ `focusRing="host"` —— 环画在壳上（规则在 `app.css`）。

            `cmd-enter`：裸 Enter 换行（笔记要多行），⌘⏎ 才提交。
            ⚠️ **不传 `onescape`** —— 让 Esc 冒泡给抽屉去关自己。
          -->
          {#snippet reviewTools({ submit, pickFiles, hasContent }: { submit: () => void; pickFiles: () => void; hasContent: boolean })}
            <!--
              done 条目：+ 附件照旧，**发送按钮换成 通过 / 打回**（#1362）。
              ⭐ 用 shadcn `InputGroup.Button`（跟 ChatPane 的 toolbar 同一套）——
                 手搓裸 `<button>` 会撞裸元素闸门，而且同一个 app 不该有两套按钮。

              ⚠️ **通过不再 `disabled={!hasContent}`**（煊 2026-12-07，派单原文：
                 「输入框是空的就直接发送 [通过] 不需要用户写 note」）。
                 通过只是打一个 `approved: true` 标记，不需要理由；
                 旧行为是空输入框时整个按钮发灰、点了没反应（静默失效）。
              ⚠️ **打回仍然要理由**，所以它照旧发灰 —— 但灰按钮不解释自己，
                 底下那行 `hintRejectNeedsNote` 就是替它说话的（同一条件渲染）。
            -->
            <InputGroup.Button
              variant="outline"
              size="icon-sm"
              class="rounded-full review-attach"
              aria-label={t().editor.attach}
              title={t().editor.attach}
              onclick={() => pickFiles()}
            >
              <Plus />
            </InputGroup.Button>
            <!--
              ⭐ 两个审批按钮打成一组（`ml-auto` 推右，代替原来的 flex-1 spacer）。
              这样 MarkdownInput 开了 `toolbarWrap` 后，窄面板时是**整组**退到
              下一行；若各自独立，flex-wrap 会把「打回」单独甩下去、组被拆散。
            -->
            <!--
              ⭐ 两个审批按钮打成一组（一个 div 单元），窄面板时保持完整不被拆散。
              右推交给 MarkdownInput 的 `toolbarWrap`：它给工具栏 justify-content:flex-end
              + 附件按钮 margin-right:auto —— 附件先换行，审批组守住右缘。
              ⚠️ 别在这里用 ml-auto：auto margin 会吃掉 flex-wrap 的换行空间。
            -->
            <div class="flex items-center gap-2">
              <!--
                ⭐ **已通过的条目不再有「通过」**（煊 2026-12-07 派单：「通过的 todo
                   detial 里 通过按钮要隐藏」）。审批是一次性决定，再点一次「通过」
                   只会重复写一遍 approvedAt —— 零信息量，还抢掉了旁边那颗真能用的按钮的位置。

                ⚠️ **但位子不能空着**：原来这排三颗是「附件 | 通过 | 打回」，
                   拔掉通过后只剩「附件 | 打回」—— 而「打回」是**把条目退回去**（有破坏性）。
                   写笔记的人伸手到右边，最可能就撞上它。所以把这一格换成**提交**，
                   跟 noteTools 里「取消这条 | 提交」同一套手感：左边动记录、右边写笔记。

                ⚠️ **「打回」保留** —— 它不是可选项，是这条**唯一还能退回的通道**：
                   圆圈已经锁死（done 不归它管）。要是打回也藏了，已通过的条目
                   就永远改不回来了。「少一个按钮」是体验，"数据锁死"是事故。
              -->
              {#if !isApproved(item)}
                <InputGroup.Button
                  variant="default"
                  size="sm"
                  onclick={() => void approveReview()}
                >
                  <Check />
                  {t().todo.drawer.approve}
                </InputGroup.Button>
              {:else}
                <InputGroup.Button
                  variant="default"
                  size="sm"
                  disabled={!hasContent}
                  onclick={() => submit()}
                >
                  <ArrowUp />
                  {t().todo.drawer.send}
                </InputGroup.Button>
              {/if}
              <InputGroup.Button
                variant="destructive"
                size="sm"
                disabled={!hasContent}
                onclick={() => void rejectReview()}
              >
                <RotateCcw />
                {t().todo.drawer.reject}
              </InputGroup.Button>
            </div>
          {/snippet}
          <!--
            pending / doing 的按钮行：`[+ 附件] … [⊘ 取消这条] [↑ 提交]`。

            ⭐ **提交从圆形改成矩形**（煊 2026-12-06）：圆形只听 `aria-label`，
               肉眼只能靠里面的 ↑ 猜它是「发送 / 提交」；而同一个抽屉里
               done 那条的按钮（打回 / 通过）是带字的 —— 两态不该一个猜一个读。
            ⭐ 取消也搬进来（同一条派单）：这两件事都是「对这条记录动手」，
               跟提交排一行才分得清「在写笔记」和「在动记录」。

            ⚠️ 取消只带 `title`、不再带那行「可在已取消里改回」：
               560px 的抽屉里三项并排，那行字会把提交挤到换行；
               `title` 还能 hover 读，字没了不长丢信息。
            ⚠️ 附件按钮用 `.review-attach` —— `wrap-tools` 的「附件先换行」规则按它选，
               别改名字，否则窄抽屉时提交被裁半。
            ⚠️ `disabled={!hasContent}` 是提示，真正的空串校验在 store。
          -->
          {#snippet noteTools({ submit, pickFiles, hasContent }: { submit: () => void; pickFiles: () => void; hasContent: boolean })}
            <InputGroup.Button
              variant="outline"
              size="icon-sm"
              class="rounded-full review-attach"
              aria-label={t().editor.attach}
              title={t().editor.attach}
              onclick={() => pickFiles()}
            >
              <Plus />
            </InputGroup.Button>
            <div class="flex items-center gap-2">
              <InputGroup.Button
                variant="destructive"
                size="sm"
                title={t().todo.drawer.cancelHint}
                onclick={() => void deleteOne()}
              >
                <Ban />
                {t().todo.drawer.cancelItem}
              </InputGroup.Button>
              <InputGroup.Button
                variant="default"
                size="sm"
                disabled={!hasContent}
                onclick={() => submit()}
              >
                <ArrowUp />
                {t().todo.drawer.send}
              </InputGroup.Button>
            </div>
          {/snippet}
          <InputGroup.Root
            class="h-auto rounded-xl px-3 py-2 composer-shell has-disabled:opacity-100"
            data-resize-edge
          >
            <MarkdownInput
              placeholder={t().todo.drawer.notePlaceholder}
              mode="rich"
              variant="note"
              layout="stack"
              submitMode="cmd-enter"
              toolbar={item.status === "done" ? reviewTools : noteTools}
              toolbarWrap
              resizable
              focusRing="host"
              initialValue={noteDraft}
              onchange={(md) => (noteDraft = md)}
              onsubmit={(md) => void submit(md)}
              onapi={(a) => (noteApi = a)}
            />
          </InputGroup.Root>
          <div class="mt-[7px] flex gap-3 text-[length:var(--fs-label)] text-[color:var(--text-5)]">
            <span>{t().todo.drawer.hintSubmit}</span>
            <span>{t().todo.drawer.hintClose}</span>
            <!--
              ⚠️ 空输入框时「打回」是灰的 —— 灰按钮不解释自己，这行替它说话。
                 只在 done + 空内容时出现：一写理由它就跟按钮一起变化（不会说谎）。
            -->
            {#if item.status === "done" && noteDraft.trim() === ""}
              <span class="hint-reject">{t().todo.drawer.hintRejectNeedsNote}</span>
            {/if}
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
    width: 560px;
    max-width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--pane-2);
    border-left: 1px solid var(--border-strong);
    box-shadow: var(--shadow-side);
    animation: drawer-in 180ms cubic-bezier(0.22, 1, 0.36, 1);
    /*
     * ⭐ `outline: none` 故意的（#1160 B2）：容器是 `role="dialog" tabindex="-1"`（`:413-419`），
     *   只被程序聚焦，Tab 到不了它 ⇒ 不画环。抽屉里的控件各自有环（含下面新增的标题输入框）。
     */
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

  /**
   * 标题（可点击编辑）。
   * ⚠️ 2026-12-06（#1382 阶段③）：**已整块换成 shadcn 组件**，这里的规则全删了。
   *
   * | 原来 | 现在 | 常量 |
   * |---|---|---|
   * | `.d-title`（手捧 `<button>` + 11 行 reset） | `Button variant="ghost" size="sm"` | `titleBtn` |
   * | `.d-title-input`（手捧 `<input>`，含负 margin 配方） | `Input` | `titleInput` |
   * | `.d-title.done` / `.cancelled` | `cn()` 拼 `titleBtnDone` / `titleBtnCancelled` | — |
   * | `.x`（手捧 `<button>` + 字符 `✕`） | `Button variant="ghost" size="icon-xs"` + lucide `X` | `closeBtn` |
   *
   * 那几条「为什么这么写」的理由（`cursor: text` / hover 外扩 3px / `outline: none` 的
   * #1160 B2 判定）**没有丢**，全部搬进了上面 `<script>` 里对应的常量注释。
   * 删规则时把理由一起带走 = 下一个人重新踩一遍。
   */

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
    background: var(--accent);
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

  /**
   * 「打回要写一句理由」—— 空输入框时出现在提示行末尾。
   *
   * ⚠️ 用 `--attention`（紫）而不是 `--text-5`：那一行已经有两段灰字
   *    （⌘⏎ 提交 / Esc 关闭），同样灰的第三段会被当成装饰读过去。
   *    这颗是真要紧的「为什么那颗按钮是灰的」。
   */
  .hint-reject {
    color: var(--attention);
  }

  /* ══════════ 元信息编辑 ══════════ */

  /* ⚠️ `.v-btn` / `.v-btn .v` 已换成 `Button variant="ghost" size="sm"` + `fieldBtn`
     （#1382 阶段③）。`flex: 1 / min-width: 0 / flex-wrap: wrap` 这三条布局骨架
     和“hover 只亮整行、按钮自己不亮”的理由全部搬进了 `fieldBtn` 的常量注释。

     `.v-btn .v` 本来就是**冗余**的：`.d-field .v` 已经写了 `flex: 1; min-width: 0`
     （两个命中同一元素），所以删掉不丢东西。 */

  /**
   * 编辑态：**背景沉下去 + 一圈强边框**，明确"现在在改这一行"。
   *
   * ⚠️ 背景必须用 `--sunken`，不能用 `--pane-2` —— 抽屉本身的底色就是
   * `--pane-2`（白），用了等于没变化，只剩一圈细边框（实测看不清）。
   */
  .d-field.editing {
    background: var(--sunken);
    box-shadow: inset 0 0 0 1px var(--border-strong);
  }

  .d-field.editing:hover {
    background: var(--sunken);
  }

  /* 键盘用户：焦点在哪个控件上要看得见（编辑态里可能有输入框 / 一排按钮） */
  .d-field.editing:focus-within {
    box-shadow: inset 0 0 0 1px var(--primary);
  }

  /* ⚠️ `.e-date, .e-tag`（两个选择器一组的行内输入框）已换成 shadcn `Input` + 同一条
     `fieldInput` 常量（#1382 阶段③）—— 两个字段仍然只留一份配方。
     `color-scheme: light dark`（原生日期指示器暗色不变黑块）曾搬成 `.e-date` 实例上的
     `[color-scheme:light_dark]` 任意属性；#1401 之后截止日期换成 shadcn `Calendar`，
     那个实例连同补丁一起删了 —— 真组件不靠补丁在暗色下活着。 */

  /* ⚠️ `.e-clear`（20×20 手捧 button + 字符 `✕`）已换成 shadcn
     `Button variant="ghost" size="icon-xs"` + lucide `X`，常量 `clearBtn`（#1382 阶段③）。 */

  /* 归属的内联下拉 —— ⚠️ 不定位浮层，就在这一行下面展开 */
  .e-menu {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  /* ⚠️ `.e-opt` / `.e-opt:hover` / `.e-opt.on` 已换成 `Button variant="outline" size="xs"`
     + `optBtn` / `optOn`（#1382 阶段③）。选中态“只换边框色和字色、不加背景”的理由
     搬进了 `optBtn` 的常量注释。 */

  /* 候选列表没拉到的提示（#1366）—— 占满一行，跟在选项后面 */
  .e-note {
    flex-basis: 100%;
    padding-top: var(--sp-hair);
    color: var(--danger);
    font-size: var(--fs-label);
    line-height: 1.4;
  }

  /* ⚠️ `.tag-x`（13×13 手捧 button + 字符 `✕` + `opacity:0` → `.tag:hover` 才亮）
     已换成 `Button` + lucide `X`，常量 `tagRemove`（#1382 阶段③）。
     `Badge` base 自带 `group/badge`，所以 "hover 整个标签才亮" 用 `group-hover/badge:opacity-100` 搬过去了。 */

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

  /* ⚠️ `.d-empty` / `.e1` / `.e2`（笔记空态）已换成 utilities（#1382 阶段③）。
     尺寸 / 颜色 / 行高全在模板上；跟面板的 `emptyBox` **不同档**是故意的：
     面板是内容区正中一栏字（`px-5 py-11` + 380px 行宽），抽屉是紧凑的 `pt-[26px]`。 */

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
    /**
     * ⚠️ **底色是 `--pane-2`（surface），不是 `--sunken`** —— 2026-12-07 改。
     *
     * 起因：便条里的表格**看不见**。`.md-body` 的表格结构色是按「白表面」
     * 选的：表头底 `--sunken`、单元格边框 `--border-soft`。而卡片当时是
     * `--sunken` ⇒ 表头跟卡片**同一个颜色**，实测对比度 **1.000**、
     * 边框对卡片 1.027 —— 表格在 DOM 里是好的，只是融进背景了。
     *
     * 同一个报告在聊天里看得见，因为消息区表面是 `--pane-2`（白）：
     * 同一对 token 在那里是 1.137 / 1.168。
     *
     * ⇒ 判据：**markdown 落在哪儿，那里就得是 surface。**
     *    `.md-body` 里所有结构色（表头 / 行内 code / callout）都以 surface
     *    为基准，容器一沉，它们**集体消失**，而且不报错。
     */
    background: var(--pane-2);
    /**
     * ⚠️ 边框从 `--border-soft` 升到 `--border-strong`，是底色改白后的**必要配套**：
     *    抽屉底本身就是 `--pane-2`（`.drawer` 见上），卡片跟它同色 ⇒
     *    **卡片的边界只剩这 1px 边框**。
     *    实测：`--border-soft` 对 `--pane-2` 只差 **17 个灰阶**（深色下对比度
     *    1.046，几乎读不出「这里有一张卡」）；`--border-strong` 差 41。
     */
    border: 1px solid var(--border-strong);
    /**
     * ⚠️ 竖条 = 左边框。用 border-left 而不是伪元素，理由见上。
     *
     * ⚠️ 颜色用 --border-hi 不是 --border-strong —— 实测：
     * 后者跟卡片底色只差 **41 个灰阶**（改白前是 27），截图里几乎看不见
     * ⇒ **「静态」这个信号对 agent 笔记失效了**，规范只对我的笔记生效
     * （蓝条差 200 多，很清楚）。
     *
     * --border-hi 差 68 —— 够读出"这里有一条竖条"，又不抢注意力。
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
   * ── ④ 底 ──
   *
   * ⭐ 2026-12-06：**`border-top` 拆了** —— 输入框成了圆角框（壳是 `InputGroup.Root`），
   * 留着分隔线就是「两道横线夹一个框」，比现在乱。聊天那边 issue 297 早走过这一遇。
   *
   * ⚠️ `position: relative` 留着 —— 它不再是手柄锚点（搬到壳上了），
   * 但抽屉里的 `.d-*` 子元素还可能有绝对定位需求；删之前先全量查
   * `position: absolute` 的后代。
   *
   * 历史：原来这里还套了一层 `.d-input`（下沉背景 + 圆角 + 四边 border），
   * 2026-10-22 去掉改成「分隔线 + 无框」。方向对（两处该长一个样），
   * 但参照物搞反了 —— 聊天拆墙后是**有框**那边，无框才是少数派。
   */
  .d-foot {
    position: relative;
    flex: 0 0 auto;
    padding: 10px 16px 12px;
  }

  /* ⚠️ `.d-hint` / `.d-disabled` 已换成 utilities（#1382 阶段③）。
     `.d-disabled` 的虚线框形状没变（`border-dashed` + `--sunken` + `--r-item`），
     只是从 scoped 搬到了 class 上。 */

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

  /* ⚠️ `.tag` / `.tag.add` 已换成 shadcn `Badge` + `tagChip` / `Button` + `tagAddChip`
     （#1382 阶段③）。四条压缩（`h-4` / `px-1.5` / `rounded-sm` / 10px 字）和
     `max-w-[160px]` 的理由全部搬进了常量注释。 */

  /* ⚠️ `spacing-exempt` 的两条注释搬进了 `reviewPendingChip` / `reviewApprovedChip`
     常量（`ml-[7px]` / `px-[7px]` / `py-px` 的豁免性质不变：#1382 阶段③）。 */

  /* ⚠️ `.del-hint` 已换成 utilities（#1382 阶段③）。 */

  /**
   * ⚠️ `.d-del` 已删（#1382，煊 2026-12-07）：字段区那个「⊘ 取消这条」整行拿掉了 ——
   * done 条目只留审批（打回 / 通过），取消入口只剩 pending / doing 的 `noteTools` 一处。
   * 旧值在 git 历史里（a279d78）。
   */

  /* ⚠️ `.review-approved` 已换成 `Badge` + `reviewApprovedChip`（#1382 阶段③）。
     配色仍是 `--info-*`，跟面板那边的「已通过不挂徽标」**不一致** —— 已挂起等煊定。 */
</style>
