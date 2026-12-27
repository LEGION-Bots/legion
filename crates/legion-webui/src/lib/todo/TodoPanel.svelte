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
  import { onMount, untrack } from "svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import MarkdownInput, { type MarkdownInputApi } from "$lib/components/MarkdownInput.svelte";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import TodoDrawer from "./TodoDrawer.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import {
    BOARD_COLUMNS,
    assigneeCandidates,
    assigneeMenuValue,
    buildTree,
    dueLabel,
    groupByStatus,
    groupForListView,
    isAgentAssign,
    isApproved,
    isOverdue,
    isPendingApproval,
    itemMenuValue,
    listIdFromMenuValue,
    ownerMarks,
    type TodoItem,
    type TodoSmartView,
    type TodoTrashBucket,
  } from "./model";
  import { todoStore, type TodoSelection } from "./store.svelte";
  import { todoToast } from "./toast.svelte";
  import { agentIds } from "./agent-ids.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import {
    GROUP_ICON,
    LIST_ICON,
    NEW_GROUP_ICON,
    NEW_LIST_ICON,
    RESTORE_ICON,
    SMART_ICONS,
    TRASH_ICON,
  } from "./icons";
  import { hitTest, type ZoneRect } from "./geometry";
  import { LIST_GROUP_ORDER } from "./collapsed";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { cn } from "$lib/utils.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import * as ContextMenu from "$lib/components/ui/context-menu/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import Star from "@lucide/svelte/icons/star";
  import MessageSquareText from "@lucide/svelte/icons/message-square-text";
  import Megaphone from "@lucide/svelte/icons/megaphone";
  import MegaphoneOff from "@lucide/svelte/icons/megaphone-off";
  import Menu from "@lucide/svelte/icons/menu";
  import { nextTierOfWindow, tierOfWindow, type Tier } from "$lib/layout/columns";

  // ⚠️ 「现在」只在挂载时取一次，别在渲染里反复取系统时间（会让 dueLabel 抖动）
  let nowMs = $state(Date.now());
  onMount(() => {
    nowMs = Date.now();
    void todoStore.refresh();
    void todoStore.loadNotify();
  });

  /** 喇叭：开 = 亮色 / 关 = 压暗 + 划掉。点它切换自动通知（省 token）。 */
  async function toggleNotify() {
    try {
      await todoStore.setNotify(!todoStore.notifyEnabled);
    } catch {
      // setNotify 已回退本地状态；这里只留个 console 痕，不让未捕获的 promise 炸界面
      console.error("[todo] 切换自动通知失败");
    }
  }

  const tree = $derived(buildTree(todoStore.groups, todoStore.lists));

  /**
   * ⭐ **小屏响应式（#1568）**：窗口落到中/小档时，左树从「常驻 244px」变成
   * 覆盖式抽屉；汉堡按钮在面板标题左边（`PlatformPanel` 的 `leading`）。
   *
   * ## 判档复用列宽档位的唯一入口
   *
   * `nextTierOfWindow`（带死区）/ `tierOfWindow` 在 `lib/layout/columns.ts` ——
   * 外壳的「左栏收成 56px 图标栏、右栏转抽屉」用的是**同一套阈值**
   * （`WINDOW_LARGE_IN = 1008`）。
   * ⚠️ **不另写 @media 断点** —— 否则会出现「外壳已经收成图标栏了、待办里的树
   *    还硬占 244px」的两套阈值（#326 / #862 先例）。
   *
   * ## ⚠️ 判据必须是**窗口宽**，不能拿 `.cbody` 的实测宽（`bodyW` / `narrow`）
   *
   * 树收起来 → 内容区变宽 → `bodyW` 变大 ⇒ 又显示树 ⇒ 又变窄…… 反馈环
   * （`columns.ts` 里「判档必须用 window.innerWidth」那段说的就是这个）。
   */
  let winW = $state(0);
  let tier = $state<Tier | null>(null);

  $effect(() => {
    const update = () => (winW = window.innerWidth);
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  });

  $effect(() => {
    const w = winW;
    if (w <= 0) return; // 还没量到，别下结论
    const prev = untrack(() => tier);
    const next = nextTierOfWindow(prev, w);
    if (next !== prev) tier = next;
  });

  /** 渲染用档位：还没量到时按大档（不惊扰人的默认）—— 同 App.svelte 的 activeTier */
  const activeTier = $derived<Tier>(tier ?? (winW > 0 ? tierOfWindow(winW) : "large"));
  /** 左树要不要变成覆盖式抽屉（中/小档） */
  const treeAsDrawer = $derived(activeTier !== "large");
  /** 树抽屉开着没（只在 treeAsDrawer 时有意义） */
  let treeOpen = $state(false);

  /** 收树抽屉 —— 遮罩点击 / Esc 都走这一个 */
  function closeTreeDrawer() {
    treeOpen = false;
  }

  /**
   * 选中导航（智能视图 / 列表 / 废纸篓）—— **唯一的入口**。
   * ⚠️ 小屏下树在抽屉里：选完就收，不然遮罩把刚选中的内容盖着。
   */
  function pick(next: TodoSelection) {
    treeOpen = false;
    void todoStore.select(next);
  }

  /** 回大档就把抽屉开关复位 —— 不然下次缩回小屏，抽屉会自己弹出来 */
  $effect(() => {
    if (!treeAsDrawer) treeOpen = false;
  });

  /** Esc 关树抽屉（只在它开着时管） */
  function onWindowKeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && treeAsDrawer && treeOpen) {
      treeOpen = false;
    }
  }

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

  /**
   * ⭐ **窄内容区就只看列表**（煊 2026-12-06 拍板）。
   *
   * ## 为什么不是“把看板做得更耐挤”
   *
   * 看板天生要三列并排（待办/进行中/已完成），每列至少得装下一张卡片。
   * 内容区一窄，卡片就只能：①被压扁（`flex-shrink`），②内文字硬切，
   * ③日期被压成竖排 —— 三条我都真踩过（见 `Card.Root` 上面那段注释）。
   * 而这些不是“样式没调好”，是**看板这个形式在窄容器里本来就不成立**。
   * ⇒ 与其修三种挤压现形，不如小窗口干脆不给看板。
   *
   * ## 阈值是量出来的，不是拍的
   *
   * 三列 × 每列卡片下限 190px + 两列间隙 2×8 + 内容区左右 padding ≈ 610px。
   * 低于这个数，卡片标题就开始大量折断；“2 天后”这种日期也会被挤。
   * 取 620 留一点余量。
   *
   * ## ⚠️ 降级只降**显示**，不改用户的选择
   *
   * `todoStore.viewMode` 一字不动：用户选了看板 → 把窗口缩窄 → 看到列表 → 再拉宽
   * **回到看板**。如果把状态直接改成 `list`，“拉宽之后我的看板呢？”就成了新问题。
   * ⇒ 用 `showBoard` 这一个派生值管三处（渲染分支 / board-mode / 切换按钮），
   *    只留一个入口就没地方漏。
   */
  const BOARD_MIN_CONTENT_W = 620;
  /** 内容区实测宽（`bind:clientWidth`）。0 = 还没量到 */
  let bodyW = $state(0);
  const narrow = $derived(bodyW > 0 && bodyW < BOARD_MIN_CONTENT_W);
  /** 真正要不要渲染看板 —— 渲染分支 / board-mode / 视图切换，三处都用它 */
  const showBoard = $derived(todoStore.viewMode === "board" && !narrow);

  function beginCreate(kind: "list" | "group") {
    creating = kind;
    newName = "";
  }

  function cancelCreate() {
    creating = null;
    newName = "";
  }

  /**
   * ⭐ 点标题旁的 ✚ = **toggle**（2026-10-19，煊：不要取消按钮）。
   *
   * 判据：**同一个按钮开的东西，就用同一个按钮收。**
   * 之前 ✚ 只会打开，要收起得按 Esc 或者去点那个"取消"——
   * 而"取消"按钮在这么窄的行里很碍事。删掉它之后，✚ 自己承担 toggle 最自然。
   *
   * ⚠️ 打开的是**另一个区**时直接切换（不要求先收起）：
   * 在「分组」那边开着输入框、去点「未分组」的 ✚，期望就是"改在那边建"。
   */
  function toggleCreate(kind: "list" | "group") {
    if (creating === kind) cancelCreate();
    else beginCreate(kind);
  }

  /**
   * 点输入框**外面**就收起（2026-10-19，配「不要取消按钮」）。
   *
   * ⚠️ 判断用 `closest` 而不是 `contains`：输入框外层 `.tnew-in` 里还有
   * 确认按钮和输入框本身，点它们不算"外面"。
   *
   * ⚠️ 用 `mousedown` 而不是 `click`：点左树别的条目时，
   * `mousedown` 先到，能在条目自己的 `click` 之前把输入框收掉，
   * 不会出现"点了一下结果两件事都发生了"。
   */
  function onWindowMouseDownCloseCreate(e: MouseEvent) {
    if (!creating) return;
    const t = e.target;
    if (t instanceof Element && t.closest(".tnew-in, [data-create-toggle]")) return;
    cancelCreate();
  }

  // ── 改名（双击左树条目 / 点标题旁的 ✎）──
  //
  // ⚠️ 用一个状态表达「哪一项正在改名」，左树和内容区标题**共用它** ——
  // 所以在左树双击改名时，内容区标题也跟着变输入框，反之亦然。
  // 拆成两个状态一定会出现"两处同时可编辑"（同一份数据两个输入框）。
  let renaming = $state<{
    kind: "list" | "group";
    id: string;
    /**
     * ⭐ **焦点该给谁**（"tree" = 左树那个输入框 / "title" = 内容区标题那个）。
     *
     * ## ⚠️ 这个字段是必须的，不是优化
     *
     * `renaming` 同时驱动**两个**输入框：左树里的改名框（原 `.rename-input`）
     * 和内容区标题的编辑框（原 `.title-input`）—— 因为你双击的那个列表，可能正是当前选中的。
     * ⚠️ 类名已改成 shadcn `Input` + `renameInput` / `titleInput`（#1382），
     *    下面时序图里的 `.xxx-input` 是**当时的观测记录**，不是现在还存在的选择器。
     * 两个都会调 `focusOnMount` ⇒ **互相抢焦点**，来回拉锯 4 次，
     * 最后通常是标题那个赢 ⇒ 双击左树改名，用户在左树打不了字。
     *
     * 实测时序（2026-10-19，真实双击）：
     * ```
     * focusin  .rename-input     ← 左树抢到
     * focusout .rename-input     relatedTarget=title-input   ← 被标题抢走
     * focusin  title-input
     * focusout title-input       relatedTarget=rename-input  ← 又抢回来
     * ... 来回 4 次，最终 title-input 赢
     * ```
     *
     * ⇒ 只有**触发源那一个**允许抢焦点，另一个老老实实当"同步显示"。
     */
    focus: "tree" | "title";
  } | null>(null);
  let renameDraft = $state("");
  /**
   * 改名输入框被打开的时刻（毫秒）。
   *
   * ## ⚠️ 这个字段是为了修一个**真实交互才暴露的 bug**（2026-10-19 慢通道实测）
   *
   * 现象：点标题 / 双击列表，**输入框闪一下就没了**（肉眼看不见），
   * 表现为「点了没反应」。
   *
   * 原因：真实的鼠标点击之后，**浏览器会做它的默认焦点处理** ——
   * 而我们在这个 click 里把 button 换成了 input，原来那个 button 没了，
   * 浏览器就把焦点移走 ⇒ input 刚 focus 上就被 blur ⇒
   * `onblur` 触发 `submitRename`（名字没改）⇒ `cancelRename()` ⇒ 输入框关闭。
   *
   * 实测时序（Chromium 内部只有 3ms，人眼完全看不到）：
   * ```
   * click on BUTTON.ct        ← 标题（点它进编辑态）
   * 出现 .title-input
   * focusin  ← 聚焦成功
   * blur     ← 1ms 后立刻失焦
   * 消失 .title-input
   * ```
   *
   * ⚠️ **为什么快通道测不出来**：我用 `element.click()` / `dispatchEvent(new MouseEvent('dblclick'))`
   * 派发合成事件，**绕过了浏览器的真实焦点转移流程** ⇒ 假阳性。
   * 教训：**合成事件 ≠ 真交互**，涉及焦点的东西必须用真实点击验。
   *
   * 修法：blur 时如果「刚打开不到 200ms」，判定为浏览器抢焦点，**忽略这次 blur**。
   */
  let renameOpenedAt = 0;
  const RENAME_BLUR_GRACE_MS = 200;

  function beginRename(
    kind: "list" | "group",
    id: string,
    current: string,
    focus: "tree" | "title" = "tree",
  ) {
    renaming = { kind, id, focus };
    renameDraft = current;
    renameOpenedAt = Date.now();
  }

  function cancelRename() {
    renaming = null;
    renameDraft = "";
  }

  /**
   * 失焦时提交 —— **但打开后的头 200ms 不算**（见 `renameOpenedAt` 的说明）。
   *
   * ⚠️ 这个保护期不是"防手抖"，是防**浏览器自己的焦点转移**。
   * 去掉它输入框就会闪退，功能等于不存在。
   */
  function onRenameBlur(current: string) {
    if (Date.now() - renameOpenedAt < RENAME_BLUR_GRACE_MS) return;
    void submitRename(current);
  }

  /**
   * 提交改名。
   *
   * ⚠️ 名字没变 ⇒ **什么都不做**（不写库、不刷新）。
   * 否则每双击一下就触发一次写 + 一次全量刷新，纯浪费，而且会让左树闪。
   */
  async function submitRename(current: string) {
    const target = renaming;
    if (!target) return;
    const name = renameDraft.trim();
    if (!name || name === current) {
      cancelRename();
      return;
    }
    try {
      if (target.kind === "list") await todoStore.renameList(target.id, name);
      else await todoStore.renameGroup(target.id, name);
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    } finally {
      cancelRename();
    }
  }

  // ── 拖拽入组（事后治理，只改归属）──
  //
  // 判据（煊 2026-10-19）：**拖一下就够，不给右键菜单**。
  // 拖到某个组 ⇒ 入组；拖到空白处（未分组区 / 树底部）⇒ 变孤儿列表。
  let draggingListId = $state<string | null>(null);
  /** 当前拖到哪个组上（只用来画高亮，不影响数据） */
  let dropTargetGroupId = $state<string | null>(null);

  /**
   * ⭐⭐ **拖拽用 Mouse Events 自己实现**（2026-10-19，慢通道踩了两次之后定下来）
   *
   * ## 为什么不用 HTML5 DnD
   *
   * 现象（煊人肉在真 Tauri 窗口里验的）：**能拖起来、目标组会高亮，但松手不生效**。
   * 高亮说明 `dragstart` + `dragover` + `preventDefault()` 全都走到了
   * —— 我们代码没错，是 **WKWebView+Tauri 不派发 `drop` 事件**。
   *
   * `dragDropEnabled: false` 试过无效 —— 查文档：那是 **Windows** 才需要的开关，
   * macOS 上 Tauri 的 `onDragDropEvent` **根本没实现**。
   *
   * ## 为什么也不用 Pointer Events
   *
   * 理论上 Pointer Events 更现代（还能兼容触摸/笔），**但 Safari/WKWebView
   * 对 pointer 的鼠标支持有不确定性** —— 上一版就是 Pointer Events，实测没拖起来。
   *
   * ⇒ **Mouse Events 是 WebKit 里最稳的一条路**，桌面应用也不需要触摸支持。
   *
   * ## ⚠️ 换成自己实现之后，有一样东西必须自己补
   *
   * **HTML5 DnD 自带那个"跟着鼠标的 ghost"，现在没了** ——
   * 所以上面 `dragGhost` 不是装饰，没有它用户根本不知道自己在拖东西。
   *
   * ## 附带的大好处：**这个能用真实鼠标事件验**
   *
   * 以前用合成 `DragEvent` 测（自己骗自己）；现在 CDP 的
   * `mousePressed/mouseMoved/mouseReleased` 走的是同一条路 —— 快通道能真测。
   */
  type DragState = {
    id: string;
    name: string;
    startX: number;
    startY: number;
    /** 是否已经超过阈值、进入真正的拖拽（否则只是普通点击） */
    active: boolean;
  };
  let dragState = $state<DragState | null>(null);

  /**
   * 跟随鼠标的小卡片（"ghost"）。
   *
   * ⚠️ **这不是装饰**：没有它，用户完全不知道"我正在拖东西"。
   * HTML5 DnD 自带这个 ghost，换成 Pointer Events 之后就**得自己画**。
   */
  let dragGhost = $state<{ name: string; target: string | null; x: number; y: number } | null>(null);

  /**
   * 拖拽 / 移动结果的短暂提示（`todoToast`，定义在 `./toast.svelte.ts`）。
   *
   * ⚠️ **这不是调试代码，是必需的反馈**：拖拽是"盲操作"，
   * 用户松手之后必须知道"到底成没成、进了哪个组"。
   * 没有它的话，一次失败的拖拽看起来跟"什么都没发生"一模一样。
   *
   * ⭐ 2026-12-06：从「一句字符串」变成 `{ text, undo? }` —— 「移动到…」移完这条
   * 就从当前列表里**消失**了，不给撤销等于逼用户自己去另一个列表里找回来。
   *
   * ⭐ 2026-12-15：状态提去了 `toast.svelte.ts` —— 抽屉的「列表」下拉也要弹同一句
   * （它在子组件里，碰不到面板的局部 `$state`）。模板留在这里：`.drag-toast` 是
   * `position: fixed` + `z-index: 2001`，抽屉关掉之后提示还看得见。
   */

  /** 移动超过这个像素才算"拖"，否则当点击 —— 否则手一抖就把行拖走了 */
  const DRAG_THRESHOLD_PX = 5;

  /** 「未分组」区的特殊落点 id（不是真组，用一个不会撞的哨兵值） */
  const UNGROUPED_ZONE = "__ungrouped__";

  function onListDown(e: MouseEvent, listId: string, name: string) {
    // 只响应左键（右键要留给菜单）
    if (e.button !== 0) return;
    dragState = { id: listId, name, startX: e.clientX, startY: e.clientY, active: false };

  }

  function onWindowMouseMove(e: MouseEvent) {
    const s = dragState;
    if (!s) return;

    if (!s.active) {
      const moved = Math.hypot(e.clientX - s.startX, e.clientY - s.startY);
      if (moved < DRAG_THRESHOLD_PX) return;
      // 越过阈值 ⇒ 正式进入拖拽
      dragState = { ...s, active: true };
      draggingListId = s.id;
    }

    // ⭐ 先算落点，再更新 ghost —— ghost 上要显示"会落到哪"
    const target = findDropTarget(e.clientX, e.clientY);
    dropTargetGroupId = target;
    dragGhost = {
      name: s.name,
      target: target === UNGROUPED_ZONE ? t().todo.sections.ungrouped : groupNameOf(target),
      x: e.clientX,
      y: e.clientY,
    };
  }

  /** 组 id → 名字（给 ghost 显示用；找不到返回 null） */
  function groupNameOf(id: string | null): string | null {
    if (!id) return null;
    return todoStore.groups.find((g) => g.id === id)?.name ?? null;
  }

  /**
   * 鼠标位置 → 落点 id（`UNGROUPED_ZONE` / 组 id / `null`）。
   *
   * ⭐ **用几何矩形判断落点，不用 `elementFromPoint`**（2026-10-19 第二次慢通道实测后改）
   *
   * ## 为什么放弃 elementFromPoint
   *
   * 它依赖浏览器的**命中测试**，而那条路在 WKWebView 里不可靠：
   * ghost 的渲染层、`transform`、合成层都可能让它返回意外的元素。
   * 慢通道现象就是"ghost 跟手、目标组也高亮了，但松手不入组" ——
   * 说明计算落点那一步拿到的是 `null`。
   *
   * ## 几何判断为什么更可靠
   *
   * `getBoundingClientRect()` 是**纯数学**：拿每个组/区的矩形，看鼠标在不在里面。
   * 不碰命中测试、不碰渲染层，任何引擎表现都一样。
   *
   * ⚠️ 组是垂直排列的，矩形互不重叠 ⇒ 不用考虑"谁在最上面"。
   */
  function findDropTarget(x: number, y: number): string | null {
    // ⚠️ 这一段是 **DOM 边界**：读元素、拿视口矩形。**留在这里，别搬进纯函数**
    // （搬过去就得 mock DOM ⇒ 那就不可单测了，同 `document/geometry.ts` 的做法）。
    const zones = Array.from(document.querySelectorAll("[data-group-id]"));
    const rects: ZoneRect[] = zones.map((z) => {
      const r = z.getBoundingClientRect();
      return {
        id: z.getAttribute("data-group-id")!,
        left: r.left,
        right: r.right,
        top: r.top,
        bottom: r.bottom,
      };
    });

    // ⭐ 落点判断（精确命中 +「取垂直最近」的容错）已抽到 `./geometry.ts`。
    //
    // ## 为什么要抽（issue #33）
    //
    // 那段容错是**为 2026-10-19 慢通道发现的真实 bug 写的**：
    // 「拖到有 list 的组能进去，**空组不行**」—— 空组只有 32px 高，鼠标偏一点就落空。
    //
    // 但它此前**只有注释在守**：谁重构删了那段循环，代码照样编译、其它测试照样绿、
    // 快通道照样点得动 —— 只有真去拖一个空组才会发现。
    // 现在由 `geometry.test.ts` 钉住（那条用例的注释里写着原话）。
    return hitTest(rects, x, y);
  }

  function onWindowMouseUp(e: MouseEvent) {
    const s = dragState;
    dragState = null;
    dragGhost = null;

    // 没拖起来 ⇒ 就是一次普通点击，什么都不做（onclick 会自己跑）
    if (!s || !s.active) {
      return;
    }

    /**
     * ⚠️ **用 mouseup 自己的坐标重算一次**，不要只信最后一次 mousemove 存的值。
     *
     * 两个理由：
     * 1. 用户可能"停在组上不动然后松手"，那时最后一次 mousemove 可能发生在进入组之前
     * 2. mousemove 的频率跟渲染帧挂钩，**最后一次 mousemove 不等于松手位置**
     */
    const target = findDropTarget(e.clientX, e.clientY) ?? dropTargetGroupId;
    // ⚠️ 先存 id 再清状态 —— 顺序反了就传不进 dropInto 了
    const listId = s.id;
    draggingListId = null;
    dropTargetGroupId = null;

    // 没落在任何组上 ⇒ 什么都不发生（**不要**把它当成"拖出去变孤儿"：
    // 那样用户随手拖到空白处就意外解组了。要解组请拖到「未分组」区）
    if (target === null) {
      todoToast.show(t().todo.drag.noTarget);
      return;
    }

    void dropInto(listId, target === UNGROUPED_ZONE ? null : target);
  }

  async function dropInto(listId: string, groupId: string | null) {
    if (!listId) {
      return;
    }
    try {
      const ok = await todoStore.moveList(listId, groupId);
      writeError = null;
      todoToast.show(t().todo.drag.done);
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  /**
   * 点「撤销」：把回调取出来 → 清 toast → 跑回调。
   *
   * ⚠️ 顺序不能反：先 `dismiss()` 再取 `undo` 就取不到了（回调在清掉的那一刻就没了）。
   * ⚠️ 撤销自己也会失败 —— 那也得看得见（走面板的 `writeError`），
   *    不然用户以为已经救回来了。
   */
  function undoToast() {
    const run = todoToast.current?.undo;
    todoToast.dismiss();
    if (!run) return;
    void (async () => {
      try {
        await run();
        writeError = null;
      } catch (e) {
        writeError = e instanceof Error ? e.message : String(e);
      }
    })();
  }

  /**
   * 把**一条待办**挪到另一个列表（右键「移动到 ▸」）。
   *
   * ⚠️ 真正干活的是 `todoStore.moveItemToList` —— 抽屉里「列表」那一行的下拉
   *    也走**同一个入口**（煊 2026-12-15 派单）。值转换（空串 ⇄ null）、撤销存原值、
   *    「已移到 X · 撤销」的提示全只在那一处；这里只把写失败搁到面板的 `writeError`。
   */
  async function moveItemTo(item: TodoItem, listId: string | null) {
    try {
      await todoStore.moveItemToList(item, listId);
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  /**
   * 「派给」的候选 —— **跟抽屉的「归属」下拉同一份**（`agent-ids.svelte.ts`）。
   *
   * ⚠️ 别在这里再写一段 `getManagers().agents.list()`：两边各拉一次不会报错，
   *    只会某天变成「抽屉里选得到小肆、右键里没有」—— 那种漂移没人查得出来。
   * ⚠️ 传 `todoStore.items` 是历史兜底（老 todo 可能指向已删的 agent），
   *    真源仍是 manager；两者的分工写在 `assigneeCandidates` 的注释里。
   */
  const assignees = $derived(assigneeCandidates(todoStore.items, agentIds.ids));

  /* 拉一次（幂等）—— 抽屉也调同一个，模块级只会真发一次请求。 */
  $effect(() => {
    void agentIds.load();
  });

  /**
   * 右键菜单的「派给」—— 快速 assign，不用开抽屉。
   *
   * ⚠️ 菜单值**原样**当 patch 值用：`""` 在两边都表示「未指派」
   *    （后端契约见 `TodoItemPatch.assignee`），中间不需要转。
   * ⚠️ 已经是这个人 ⇒ 直接返回，不算错误（菜单里那一项本来就带着勾），
   *    跟 `moveItemTo` 同一套判断 —— 不然会白写一次、还把菜单关掉。
   */
  async function assignItem(item: TodoItem, value: string) {
    if ((item.assignee ?? "") === value) return;
    try {
      await todoStore.patchItem(item.id, { assignee: value });
      writeError = null;
    } catch (e) {
      // ⚠️ 必须看得见：用户点了「派给阿呆」，菜单关了、界面没变，那就是静默失败
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  /**
   * ⭐ 把一条 done 待办**移入废纸篓**（v7；右键菜单与抽屉共用这一个入口）。
   *
   * ⚠️ 跟「取消」(`deleteItem` → status 翻 cancelled) 是两件事：这里**不动 status**，
   *    done 还是 done —— 只是从正常视图消失，在废纸篓里能整桶恢复。
   * ⚠️ 为什么只给 done：pending / doing 有自己的「取消」通道（抽屉的 `noteTools`）。
   */
  async function trashItem(item: TodoItem) {
    try {
      await todoStore.trashItem(item.id);
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  // ── 右键菜单（危险动作藏在这儿，煊 2026-10-19）──  //
  // 判据：删除是危险动作 ⇒ 不摆在明面上。但**也不用做得特别吓人** ——
  // 「删列表」现在是扔进废纸篓，完全可逆；真正不可逆的是「清空废纸篓」。
  //
  // 2026-12-06（#1382）：从手搓 `position:fixed` 浮层换成 shadcn `ContextMenu`（bits-ui）。
  // 于是这里**不再有坐标 state**，也不需要 backdrop —— 定位/点外面关/Esc/键盘导航都归组件。
  // 菜单项的**数据来源**因此从「全局 ctxMenu」改成「外面传进来的参数」：
  // 每一行自己挂一个 Root，菜单天然知道自己属于哪一条（不会出现
  // 「点完菜单又改了选中项、结果删错对象」这种跨行串味）。

  async function ctxRename(kind: "list" | "group", id: string, name: string) {
    // 右键是在**左树**里点的 ⇒ 焦点给左树那个输入框
    beginRename(kind, id, name, "tree");
  }

  async function ctxMoveOut(id: string) {
    try {
      await todoStore.moveList(id, null);
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  async function ctxDelete(kind: "list" | "group", id: string) {
    try {
      if (kind === "list") await todoStore.deleteList(id);
      else await todoStore.deleteGroup(id);
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  // ── 废纸篓 ──

  /** 清空废纸篓：软删除，但界面上就再也看不见了 ⇒ 给一次确认 */
  async function emptyTrash() {
    try {
      await todoStore.emptyTrash();
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  /**
   * 桶的折叠状态 —— **只活在组件里**（v7，煊 2026-12-16 拍板：不落盘）。
   *
   * 跟列表视图那四个分组的 `collapsedGroups`（存 store + localStorage）的区别：
   * 那四个的 key 是 `TodoStatus`（固定 4 个）；桶的 key 是列表 id —— 列表被清空后
   * 会在 localStorage 里留一条永远对不上的租户。废纸篓又是「清点时看一眼」的地方，
   * 默认全收起、不记也合理。
   */
  let openBuckets = $state<Record<string, boolean>>({});

  /** 「未归类」桶（`listId = null`）的 key —— 不可能跟列表 id 撞。 */
  const ORPHAN_BUCKET = "\u0000orphan";
  function bucketKey(b: TodoTrashBucket): string {
    return b.listId ?? ORPHAN_BUCKET;
  }

  function toggleBucket(key: string) {
    openBuckets = { ...openBuckets, [key]: !openBuckets[key] };
  }

  function bucketName(b: TodoTrashBucket): string {
    return b.name ?? t().todo.trash.uncategorized;
  }

  /**
   * 恢复一整桶 —— **两条路**（见 `TodoTrashBucket.listInTrash`）：
   * - 列表桶 ⇒ `restoreList`（整列表回「未分组」，名下条目一起回来）
   * - 条目桶 ⇒ `restoreTrashedItems`（把这桶里的 `trashedAt` 清回来）
   */
  async function restoreBucket(b: TodoTrashBucket) {
    try {
      if (b.listInTrash && b.listId !== null) await todoStore.restoreList(b.listId);
      else await todoStore.restoreTrashedItems(b.listId);
      writeError = null;
    } catch (e) {
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  async function submitCreate() {
    const name = newName.trim();
    if (!name || submitting) return;
    submitting = true;
    try {
      if (creating === "list") await todoStore.createList(name);
      else if (creating === "group") await todoStore.createGroup(name);
      /**
       * ⭐ 建成后**收起输入框**（2026-10-19 改，原本是"留在原地接着录"）。
       *
       * ## 为什么改
       *
       * 原来照抄了「新建待办」的行为（待办要连着录，所以留在原地）。
       * 但这两个不是同一种动作：
       *
       * | | 频次 | 期望 |
       * |---|---|---|
       * | 新建待办 | 高频、批量 | 连着录，留在原地 ✅ |
       * | 新建组 / 列表 | **低频、结构性** | **建完就收** ✅ |
       *
       * 而且这个输入框现在长在左树里，一直挂着会占位置、看着像没提交成功。
       */
      cancelCreate();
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
    // ⚠️ trash 有自己的一套头部（见 chead 里的分支），走不到这里；
    //    但类型上必须穷尽，否则 TS 不放过 `sel.id`。
    if (sel.kind === "trash") return t().todo.trash.title;
    return todoStore.lists.find((l) => l.id === sel.id)?.name ?? "?";
  });

  /**
   * 当前选中的是列表时拿它的 id，否则 `null`。
   *
   * ⚠️ 「能不能改名」就看它 —— 智能视图是预置 query，没有名字可改。
   */
  const currentListId = $derived.by(() => {
    const sel = todoStore.selection;
    return sel.kind === "list" ? sel.id : null;
  });

  /**
   * 改名输入框挂载即聚焦 + 全选。
   *
   * ⚠️ 光 `autofocus` 不可靠（Svelte 里动态插入的 input 拿不到焦点）。
   * 全选是为了"直接打字就替换旧名字"—— 双击改名的常见意图就是"整个换掉"。
   */
  function focusOnMount(node: HTMLInputElement, shouldFocus: boolean) {
    // ⚠️ 不是"触发源"的那个输入框**完全不碰焦点**，否则两边互相抢（见 `renaming.focus`）
    if (!shouldFocus) return;

    const grab = () => {
      if (!node.isConnected) return;
      // 已经聚焦就别再动 —— 否则每次 `select()` 都会重置用户已经拖出的选区
      if (document.activeElement === node) return;
      node.focus();
      node.select();
    };
    /**
     * 连开三枪（2026-10-19 慢通道实测调的）：
     *
     * 真实鼠标点击之后，浏览器会做**它自己的焦点处理**，时机不确定，
     * 而且可能在 `requestAnimationFrame` 之后 —— 打到我们脸上把焦点夺走。
     * 实测：只 `rAF` + `setTimeout(0)` 时，**双击进来的输入框聚焦失败**（✎ 那条能成）。
     *
     * 所以再补一枪 40ms 的兜底。40ms 用户不可能点到别处，安全；
     * 而 `activeElement === node` 的提前返回保证它不会干扰用户后续操作。
     */
    requestAnimationFrame(grab);
    setTimeout(grab, 0);
    setTimeout(grab, 40);
  }

  /**
   * `{@attach}` 版的 `focusOnMount` —— 给 shadcn `Input` 用。
   *
   * ⚠️ **为什么需要这一层**：`use:` **不能用在组件上**（Svelte 5 编译期直接报
   *    `This type of directive is not valid on components`）。`{@attach}` 可以 ——
   *    它通过组件 `{...restProps}` 的 spread 落到真正的 DOM 节点上。
   *    两者语义一致（都是一个函数拿到节点），所以上面那三枪逻辑**一个字没改**。
   *
   * ⚠️ 为什么不直接内联 `{@attach (n) => focusOnMount(n, cond)}`：一样能跑，
   *   但抽成工厂函数后，重跑条件就是 `cond` 这一个值。
   *    重跑本身无害（`focusOnMount` 里有 `activeElement === node` 提前返回）。
   */
  const focusAttach = (shouldFocus: boolean) => (node: HTMLInputElement) =>
    focusOnMount(node, shouldFocus);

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

  /**
   * ⚠️ 草稿真相在 `MarkdownInput` 内部（ProseMirror 持有文档），
   * 这里只留一个命令式句柄 —— 清空 / 还焦点靠它。
   */
  let draftApi: MarkdownInputApi | null = $state(null);

  async function submitDraft(md: string) {
    const content = md.trim();
    if (!content) return;

    try {
      await todoStore.createItem({
        content,
        listId: targetListId(),
      });
      draftApi?.clear();
      writeError = null;
      // ⚠️ 不清焦点：连着录是常见动作，每次都点一下输入框很烦
      draftApi?.focus();
    } catch (e) {
      // ⚠️ 不许静默失败：写库失败时用户点了没反应 ⇒ 会反复点、造重复数据。
      // 保留草稿（不清空），否则用户刚打的字白费。
      writeError = e instanceof Error ? e.message : String(e);
    }
  }

  // ── 条目渲染（列表视图和看板共用的小组件级函数）──
  function assigneeLabel(item: TodoItem): string | null {
    if (!item.assignee) return null;
    if (item.assignee === "user") return t().todo.badge.me;
    const name = item.assignee.replace(/^agent:/, "");
    return name;
  }

  /**
   * ⭐ 归属位要画什么（`#作者` `@归属`，v12）。
   *
   * ⚠️ **显示名只取 i18n 的 `badge.me`（「我」），不取 `account.info.name`。**
   *
   * 后者是**登录账号**（手机号 / 邮箱前缀），不是给人看的名字 ——
   * 曾经拿它当显示名，2026-12-04 的截图上归属位是 `@13242851945`、
   * 归属下拉里是 `@13242851945`、记录位是 `#13242851945`。
   *
   * 要真名得先给账户加 `displayName`（`AccountInfo` 现在只有 `name` / `email`），
   * 在那之前一律「我」。判据：宁可统一说「我」，也别让账号串漏进界面。
   * 守卫在 `lib/todo/me-label.test.ts`（扫源码，回写就红）。
   */
  const myName = $derived(t().todo.badge.me);

  /**
   * agent 裸 id → 统一显示名 `Nickname(ID)`。
   * 从真源 `wb.profiles` 现算，改名/新建后自动跟上（不缓存、不发第二次 listAgents）。
   */
  const labelOf = (id: string) => getManagers().agents.labelOf(id);

  function marks(item: TodoItem) {
    return ownerMarks(item, myName, labelOf);
  }

  const smartViews: TodoSmartView[] = ["all", "starred", "planned", "assigned"];

  /**
   * 左树条目的通用外观 —— 全部走 shadcn 语义 token。
   *
   * ⚠️ 这是**外观**，跟 shadcn `Button` 的 base 拼在一起用。为什么要自己写而不是纯靠
   * `variant="ghost"`：ghost 的 hover 是 `bg-muted`，而左树一直用的是 `--accent`；
   * 换过去 hover 底色会变成另一个灰，跟侧栏其它面板不一致。
   * ⚠️ `bg-accent` 恰好解析到 `app.css` 的 `--accent`（tailwind.css 没重定义它）
   *    ⇒ hover 观感跟迁移前一致。**但这个依赖是隐式的**：哪天 app.css 清掉 `--accent`，
   *    hover 会静默失效（不报错）。留在 `check-tokens` 的 var 引用面里当探针。
   *
   * ⚠️ **`text-left` 不能省**（2026-12-06 实测踩到）：本项目**不引 preflight**
   *    （见 `tailwind.css` 开头那段），所以 `<button>` 的 UA 默认 `text-align: center`
   *    还在。原来的 `.titem` 手写了 `text-align: left`，换成 shadcn `Button` 后这条就没了
   *    ⇒ `.nm` 有 `flex: 1` 把文字撑到中间，整颗树看着都“居中”了。
   *    这就是“组件假设有 preflight”的反面：**UA 默认值会露出来**。
   */
  const navItem = "h-8 w-full shrink-0 justify-start gap-2 rounded-md px-2 text-left text-sm font-normal";
  const navIdle = "text-muted-foreground hover:bg-accent hover:text-foreground";
  const navOn = "bg-primary/10 font-medium text-primary hover:bg-primary/15 hover:text-primary";

  /**
   * 列表视图的**分组头** —— 一整行可点（点它就收起 / 展开这一组）。
   *
   * 判据（煊 2026-12-06）：「这玩意儿不能折叠」—— 指着「已完成 1」「已取消 10」。
   * 收起以后**组名和计数还在**（信息不丢，只是这一段合上了）。
   *
   * ⚠️ 视觉值（字号 / 字距 / 下边距 / 灰色）留在 scoped 的 `.grp-h` 里，
   *    跟换 Button 之前**一模一样** —— 这里只追 Button 自带的那几条：
   *    `h-8`（太高）、`justify-center`（居中）、`font-medium`（太粗）。
   *    剩下的交给 scoped 规则（特异性比 utility 高，见 `.grp-h`）。
   *
   * ⚠️ `text-left` 在这里不适用（整行是 flex 布局，不是文字对齐），
   *    但 `justify-start` **必须写** —— 不写就整行居中（跟左树 `navItem` 同一个坑）。
   */
  const groupHead = "h-auto w-full shrink-0 justify-start rounded-md font-normal";

  /** 左树里的输入框：矮一档（30px），跟行高不要打架 */
  const sideInput = "h-[30px] text-xs";

  /**
   * 左树里的**改名**输入框（组名 / 列表名）—— 无边框、无背景（外面那层行已经画了框）。
   *
   * ⚠️ **跟 `TagInput.svelte` 同一个做法**：用 `Input` 但把它的「独立控件」那套全压掉
   *    （`h-8` / `border` / `rounded-lg` / `px-2.5 py-1` / `focus-visible:ring-2` / `md:text-sm`）。
   *    它在这里不是表单控件，是**一行文字入口**，活在 32px 的树行里 ——
   *    留任何一条默认值都会把行撑变形。
   *    （`TagInput` 那条注释还写着：裸 `<input>` 同样会被 `check:tokens` 拦。）
   *
   * ⚠️ **`h-[18px]` 必须钉死** —— 这是正常行内容区的高度：
   *    `32(行高) - 6×2(padding) - 1×2(border) = 18px`
   *    不钉的话 input 会用自己的高度（原 `.rename-input` 实测 14.5px），整行就矮一截。
   *
   * ⚠️ `font` **不用写**：`app.css` 的 `@layer base` 已经有
   *    `button, input, textarea, select { font: inherit; color: inherit }`
   *    —— 原来 `.rename-input` 里那行 `font: inherit` 是**冗余**的（删了渲染不变）。
   *    但 `color` 这处仍显式写 `--text-1`：`inherit` 会把编辑态行的颜色带进来。
   *
   * ⚠️⚠️ **`cn()` 会跑 tailwind-merge，两条真坑（2026-12-06 实测）**：
   *    ① `leading-[18px]` 写在 `text-[length:var(--fs-name)]` **前面**会被**吃掉**
   *       —— twMerge 把 `text-[length:...]` 归到「字号（可含行高）」那一组，
   *       后面同组的东西它才认。它被吃掉时**不报错、不警告**，只是类名不在 DOM 里
   *       （我是量 `computedStyle.lineHeight` = `normal` 才发现的）。
   *       ⇒ 顺序是**先 text 后 leading**。
   *    ② `Input` 的 base 里有 `dark:bg-input/30`，它**在暗色下压过** `bg-transparent`
   *       —— 实测改名框底色是 `oklab(1 0 0 / 0.045)`（半透明白），不是透明。
   *       ⇒ 暗色要单独写一条 `dark:bg-transparent`。
   *
   * ⚠️ `focus-visible:ring-0` ≠ 不要焦点指示：环由父级
   *    `.titem.editing` / `.tgrp.editing` 的 `--brand-line` 边框表达（#1160 B2）。
   */
  const renameInput =
    "h-[18px] min-w-0 flex-1 rounded-none border-0 bg-transparent dark:bg-transparent px-0.5 py-0 " +
    "text-[length:var(--fs-name)] text-[color:var(--text-1)] leading-[18px] " +
    "focus-visible:ring-0 md:text-[length:var(--fs-name)]";

  /**
   * 内容区**标题编辑态**输入框。
   *
   * ⚠️ **跟详情抽屉的 `.d-title-input` 用同一套观感规则**（TodoDrawer.svelte）：
   *    边框 `--primary` 实色 / 圆角 5px / `padding: 2px 6px` + `margin: -2px -6px`。
   *    同一个动作（编辑标题）在两个地方两副长相，用户会觉得是两套东西。
   *
   * ⚠️⚠️ **`padding` + 负 `margin` 这套在 2026-12-06 被实测推翻了**（#1382）：
   *
   *    | | 静态标题（现在是 `Button`，带 `px-1.5 py-0.5`） | 编辑态输入框 |
   *    |---|---|---|
   *    | 文字 left | **550** | 544（用 `-mx-1.5` 时）→ **左挂 6px** |
   *    | 文字 top  | **70** | 67（用 `-my-0.5` 时）→ **上挂 3px** |
   *
   *    原因是**静态那一侧变了**：它原来是**没 padding 的 `<span class="ct">`**，
   *    负 margin 当时刚好抵消；第一阶段把它换成带 `px-1.5` 的 `Button` 之后，
   *    负 6px 就变成**过度补偿**。⇒ 实测扫 `marginLeft` 得 `0 → 550`（正对），
   *    `marginTop` 得 `1px → 70`（正对）。所以现在是 **`mt-px` + 不加水平 margin**。
   *
   *    ⚠️ 这个 6px 是**第一阶段就埋下的**，一直没被发现 —— 因为观感验收只看
   *    “静态长什么样”，没量过“点进去的一瞬间会不会跳”。要量文字坐标，不要眼看。
   *
   * ⚠️ **`h-auto` 千万不能省**：`Input` 默认 `h-8`(32px) 会把行顶高，
   *    而“文字位置不跳”正是这个组件的全部意义。
   * ⚠️ 边框用 `--primary` 实色，不是 `--brand-line`（淡的）——
   *    编辑态要明确“现在在改”，淡了就看不出。
   * ⚠️ `focus-visible:ring-0` 故意的（#1160 B2 逐条判定）：跟 `TodoDrawer.svelte` 的
   *    `.d-title-input` 同一个行为 —— 失焦即卸载（那里写了 2026-11-28 的实测），
   *    所以可见期内它一直是焦点元素，`--primary` 边框就是焦点指示，不叠环。
   * ⚠️ **字号 15px 必须跟 `.ct` 一致** —— 用 `--fs-title`(12.5) 会比静态小 2.5px
   *    （原 `.title-input` 的注释里记着这个实测）。
   * ⚠️ `w-auto` 压 `Input` 的 `w-full`；`md:text-[15px]` 压它的 `md:text-sm`。
   */
  const titleInput =
    "h-auto w-auto min-w-[80px] max-w-[320px] flex-initial rounded-[5px] border border-primary " +
    "bg-[var(--sunken)] dark:bg-[var(--sunken)] px-1.5 py-0.5 mt-px " +
    "text-[15px] font-[var(--fw-strong)] text-[color:var(--text-1)] " +
    "focus-visible:ring-0 focus-visible:border-primary md:text-[15px]";

  /**
   * 空态的壳（内容区正中一栏字）。
   *
   * ⚠️ 三处空态共用这一个 —— 形状必须一致，否则用户会以为「空」有好几种坏法。
   * 原来是 scoped `.empty`（上下 44px 留白 / 正文 380px 行宽），现在就是这一条 utility。
   */
  const emptyBox = "flex flex-col items-center px-5 py-11 text-center";
  /** 空态标题：比正文重一档，不巨大（它是说明，不是海报）。 */
  const emptyTitle = "mb-1.5 text-sm font-semibold";
  /** 空态正文：380px 行宽是测出来的 —— 再宽眼睛要来回扫，再窄断行太碎。 */
  const emptyBody = "text-muted-foreground mb-4 max-w-[380px] text-sm leading-relaxed";

  /*
   * ⚠️⚠️ **字号写变量必须带类型前缀**：`text-[length:var(--fs-label)]`，
   * 不能写成 `text-[var(--fs-label)]`。
   *
   * 因为 `text-*` 在 Tailwind 里有**两个含义**（字号 / 文字颜色），
   * 而 `var(...)` 本身不告诉你它是长度还是颜色 ⇒ 引擎猜。猜错的那一边**不报错、不警告**，
   * 直接当成颜色写上（或者干脆不生成），于是字号静静地继承父级（比如 12px / 14px）。
   *
   * 2026-12-06 真踩到（#1382）：我在三处写了 `text-[var(--fs-label)]`（意图 10px），
   * 实测全是 **12px** —— 面板里一行字于是出现了“标签 10px、旁边笔记数 12px”，
   * 而截图看上去就像“字体不一致”，根本不会想到是 utility 没生效。
   * 治它的手段是**负向断言**（见 `panel-shadcn.test.ts` 里那条禁止歧义写法的），
   * 因为 `check:tailwind-classes` 只查类名存不存在，查不出“存在但没生效”。
   *
   * 仓里的正确先例：`ChatPane.svelte` / `ChatMessage.svelte` 用的是
   * `text-[length:var(--fs-*)]` / `text-[color:var(--text-*)]` —— 跟它们对齐。
   */

  /**
   * 「待审批」小徽标 —— **列表行和看板卡片共用这一条**。
   *
   * ⚠️ 共用不是为了省字节，是为了让**同一个状态在两种视图里长得一样**：
   *    两处各写一份，早晚会漂（行是 10px、卡片是 12px，人就以为它不是一回事了）。
   * ⚠️ `h-4` / `px-1.5` 把 `Badge` 默认的 `h-5` / `px-2` 压下去 —— 它住在 10px 的元信息行里，
   *    不压就会把行高顶高（一行待办多高就不可控了）。
   * ⚠️ 字号必须写成 `text-[length:...]`（上面那条注释里有原因，我在这里真踩过）。
   * ⚠️ `border-dashed` 曾是语义（虚线 = 未定），**2026-12-06 煊拍板改成 warning 实线**：
   *    「绿 badge 让人觉得不用注意」—— 待审批是**要人动手的**，得用琥珀把它拎出来；
   *    而「跟旁边 tag 长得像」这个问题靠**颜色**区分就够了（tag 是灰底、这个是琥珀底），
   *    不需要靠线型。线型是个弱信号，10px 的小字里几乎看不出来。
   * ⇒ 同仓的 `code`（空态提示那行）用的就是 `bg-brand-soft border-brand-line text-primary`
   *    这一组，复用同一套，不新造 token。
   */
  const pendingChip =
    "h-4 shrink-0 rounded-sm border-[color:var(--brand-line)] bg-[var(--brand-soft)] " +
    "px-1.5 text-[length:var(--fs-label)] text-[color:var(--primary)]";

  /**
   * 标签徽标（`item.tags` 里的每个 tag）—— **列表行和看板卡片共用**。
   *
   * 原来是 scoped `.tag`（18 行），现在换成 shadcn `Badge` + 这一条。
   *
   * ⚠️ **压尺寸的四条必须一起写**，少一条就把元信息行顶高：
   *    `Badge` 默认 `h-5`(20px) / `px-2` / `rounded-4xl`(胶囊) / `text-xs`(12px)，
   *    而这一行是 10px 的小字行、行高 32px ⇒ 不压就会“标签比待办标题还显眼”。
   *    跟 `pendingChip` 用同一组压缩值（`h-4` / `px-1.5` / `rounded-sm` / `text-[length:...]`），
   *    这两个 chip 会并排出现，尺寸差 1px 都会看出来。
   *
   * ⚠️ `max-w-[190px]` + `text-ellipsis` 是**功能约束不是口味**：
   *    单个超长标签（比如用户拿整句当标签名）不设上限会把整行元信息吃掉，
   *    而这一行还要留给「作者 / 归属 / 截止」。
   *    190px 是原 `.tag` 量出来的值，未变。
   *
   * ⚠️ 整体溢出仍然交给 `.meta-lead` 的 mask 渐隐 —— 所以每个 tag **自己不许被压缩**
   *    （`Badge` 自带 `shrink-0`，正好）。要是每个 tag 各自省略号，那是十个小残缺，
   *    不是“末尾渐隐”（原 `.tag` 的注释里就写着这条）。
   *
   * ⚠️⚠️ **颜色必须盖回 legion token，不能吃 `variant="secondary"` 的默认色**（2026-12-06 实测）。
   *    `secondary` 在暗色下给的是 `bg oklch(0.269)` + `文字 oklch(0.985)`，量出来：
   *
   *    | | 文字对底 | 对面板（#101015） | 跟标题比 |
   *    |---|---|---|---|
   *    | 待办标题（`--text-1`） | — | **15.26** | 基准 |
   *    | `secondary` 默认标签 | **10.9** | 18.18 | **比标题还亮** |
   *    | 原来的 `.tag`（`--text-3`） | — | 5.92 | 该淡就淡 |
   *    | 现在的 `tagChip` | — | ≈5.9 | 一致 |
   *
   *    ⇒ 标签是**分类信息**（次要），标题才是主体。让标签比标题还响 =
   *    视觉层级倒过来了 —— 这不是口味问题，是对比度算出来的。
   *    （浅色下同理：`secondary` 给 #333，比原 #6b6b75 深一档。）
   *
   *    ⚠️ 想反过来让标签更显眼，把最后那条 `text-[color:var(--text-3)]` 和
   *    `bg-[var(--sunken)]` 删掉就行 —— 形状（Badge）不变，只换色。

   * ⚠️ `font-normal` 压 `Badge` 默认的 `font-medium`：10px 的字加粗会糊成一团。
   *
   * ⚠️ **只写“真要覆盖或新增”的类**，不要把 `Badge` base 已经有的再拄一遍
   *    （`shrink-0` / `overflow-hidden` / `whitespace-nowrap` 它都有）。
   *    拄一遍的后果不是多余，是**让判据去锁冗余** —— 删了不会坏、但测试会红，
   *    而真正会坏的那几条反倒没人盯。
   */
  const tagChip =
    "h-4 rounded-sm border-border bg-[var(--sunken)] dark:bg-[var(--sunken)] px-1.5 font-normal " +
    "text-ellipsis max-w-[190px] text-[length:var(--fs-label)] text-[color:var(--text-3)]";

  /**
   * 笔记条数（煊 2026-12-06：
   * 「todo item 上要显示的标记元素信息」）—— **列表行和看板卡片共用**。
   *
   * ⭐ 为什么这个信息必须上榜：笔记是详情抽屉的**主体**（`todo_note` 独立表），
   *    但在列表/看板上，一条有 3 条笔记的待办和一条空待办**长得完全一样** ——
   *    要知有没有人跟进，得逐条点开看。这是**信息缺失**，不是“少了点缀”。
   *
   * ⚠️ 形状：图标 + 数字，不写「笔」/「notes」—— 元信息行住着 10px 字，
   *    多一个字就多一脸噪声，而“对话框图标 + 数字”是通用读法（聊天软件的评论数）。
   *    完整语义给 `title` / `aria-label`（读屏和悬停都拿得到）。
   * ⚠️ 不放 `.mk` 里：`.mk` 是「谁的（#） / 派给谁（@）」那套**追溯信息**；
   *    笔记数是“内容量”，两类东西共用一条常量，早晚会被一行注释弄得谁都不像。
   */
  const noteChip =
    "inline-flex shrink-0 items-center gap-0.5 text-[length:var(--fs-label)] text-muted-foreground";

</script>

<!--
  ⭐ 拖拽的**全局**监听（Pointer Events 方案）—— 必须挂在 window 上，不能挂行上：
  否则鼠标一移出行就收不到 move/up，拖拽会"卡住"。
-->
<svelte:window
  onmousemove={onWindowMouseMove}
  onmouseup={onWindowMouseUp}
  onmousedown={onWindowMouseDownCloseCreate}
  onkeydown={onWindowKeydown}
/>

<!--
  ⭐ 拖拽 ghost：跟着鼠标走的小卡片。
  ⚠️ `pointer-events: none` **绝对不能省** —— 否则 elementFromPoint 永远返回它自己，
     落点就永远找不到（拖拽预览的经典坑）。
-->
{#if todoToast.current}
  <div class="drag-toast" class:has-undo={!!todoToast.current.undo} role="status">
    <span>{todoToast.current.text}</span>
    {#if todoToast.current.undo}
      <!--
        ⭐ 撤销（2026-12-06）：移走一条待办之后它从当前列表里**消失**了。
        ⚠️ 先把 `undo` 取出来再清 toast —— 否则回调里碰 `todoToast.current.undo`
           已经是 null（自己把自己抹掉了）。取 + 清 + 跑收在 `undoToast()` 一个函数里。
      -->
      <Button variant="ghost" size="sm" class="toast-undo" onclick={undoToast}>
        {t().todo.move.undo}
      </Button>
    {/if}
  </div>
{/if}



{#if dragGhost}
  <div
    class="drag-ghost"
    style="left:{dragGhost.x}px; top:{dragGhost.y}px"
    aria-hidden="true"
  >
    <span class="ic">{@html LIST_ICON}</span>
    <span class="nm">{dragGhost.name}</span>
    <!-- ⭐ 显示"松手会落到哪"：没有它，拖拽对用户就是个黑盒 -->
    <span class="to">→</span>
    {#if dragGhost.target}
      <span class="tg">{dragGhost.target}</span>
    {:else}
      <span class="tg none">{t().todo.drag.noTargetShort}</span>
    {/if}
  </div>
{/if}

<PlatformPanel title={t().todo.title}>
  <!--
    ⭐ 窄屏的「列表导航」汉堡（#1568）—— 放在标题**左边**（煊定）。
    ⚠️ 只在左树变成抽屉（`treeAsDrawer`）时渲染：大档下左树就常驻在那里，
       多一个汉堡等于多一个点了没东西的按钮。
  -->
  {#snippet leading()}
    {#if treeAsDrawer}
      <Button
        variant="ghost"
        size="icon-sm"
        class="tree-toggle"
        aria-label={t().todo.tree.toggle}
        aria-expanded={treeOpen}
        onclick={() => (treeOpen = !treeOpen)}
      >
        <Menu />
      </Button>
    {/if}
  {/snippet}

  <div class="tbody">
    <!--
      窄屏（树在抽屉里）的遮罩 —— 点它关抽屉。
      ⚠️ z-index 30/31 是故意压在详情抽屉（TodoDrawer scrim z-20）之上的：
         小屏下点汉堡就是「我要换一个列表看」，若被详情抽屉压着就点不到了。
    -->
    {#if treeAsDrawer && treeOpen}
      <div
        class="tree-scrim"
        role="presentation"
        onclick={(e) => e.target === e.currentTarget && closeTreeDrawer()}
      ></div>
    {/if}
    <!-- ═══════ 左树（244px；窄屏时变覆盖式抽屉）══════ -->
    <!--
      左栏 = 「可滚的树」+「固定的新建区」。
      ⚠️ 滚动的责任下沉到 `.tnav`：`.tree` 自己不再滚，
      否则底部按钮会跟着列表一起被滚走（MS To Do 里它是钉住的）。
    -->
    <nav
      class="tree"
      class:as-drawer={treeAsDrawer}
      class:open={treeAsDrawer && treeOpen}
      class:drag-active={draggingListId !== null}
      aria-label={t().todo.title}
    >
      <div class="tnav">
      <!-- ⭐ 智能视图区：固定高、**不滚**（就 4 行，永远看得见） -->
      <div class="smart-views">
        <div class="tsec">{t().todo.sections.views}</div>
        {#each smartViews as v (v)}
          <Button
            variant="ghost"
            class={cn(navItem, isActive({ kind: "smart", view: v }) ? navOn : navIdle)}
            onclick={() => pick({ kind: "smart", view: v })}
          >
            <!-- ⚠️ 图标是设计稿的一部分（v10 §2）；用 {@html} 因为它是受信静态常量 -->
            <span class="ic">{@html SMART_ICONS[v]}</span>
            <span class="nm">{t().todo.views[v]}</span>
          </Button>
        {/each}
      </div>

      <!--
        ⭐ 「已分组」区：**吃掉剩余空间、内部自己滚**（煊 2026-10-19：不设 height）。
        靠 `flex: 1 + min-height: 0` 撑开 —— 内容多了它自己滚，不会把未分组区顶走。

        ⭐ 标题 +「新建组」**常显**（煊 2026-12-07）：原来整块被 `{#if tree.groups.length > 0}`
        包住 ⇒ 空库时连标题带按钮一起消失，永远建不出第一个组（冷启动死锁）。
        跟「未分组」区对称：那一区早就特意做了「空也常显」。
        ⚠️ 空态**不显示任何提示字** —— 煊：那行灰字让强迫症难受。
            `{#each tree.groups}` 空数组自然不渲染，也不需要占位行。
      -->
      <div class="groups-scroll">
        <!--
          ⭐ 标题 = 这一区的管理者 ⇒ 「新建」按钮就长在标题旁（煊 2026-10-19）。
          «分组» 管的是组 ⇒ 这里是「新建组」。
          ⚠️ 之前挪到底栏，用户看到的是"左栏底下的按钮"，认知对不上哪一区。
        -->
        <div class="tsec">
          <span>{t().todo.sections.groups}</span>
          <Button
            variant="ghost"
            size="icon-sm"
            class="text-muted-foreground hover:bg-accent hover:text-foreground"
            data-create-toggle
            onclick={() => toggleCreate("group")}
            title={t().todo.actions.newGroup}
            aria-label={t().todo.actions.newGroup}
          >
            {@html NEW_GROUP_ICON}
          </Button>
        </div>
        {#if creating === "group"}
          <div class="tnew-in inset">
            <Input
              class={sideInput}
              bind:value={newName}
              placeholder={t().todo.actions.newGroupPlaceholder}
              aria-label={t().todo.actions.newGroup}
              onkeydown={(e) => {
                if (e.key === "Enter") void submitCreate();
                else if (e.key === "Escape") cancelCreate();
              }}
            />
            <Button
              size="sm"
              variant="secondary"
              class="h-[30px] px-2 text-xs"
              disabled={!newName.trim() || submitting}
              onclick={() => void submitCreate()}
              title="Enter">{t().todo.actions.createConfirm}</Button
            >
          </div>
        {/if}
        {#each tree.groups as entry (entry.group.id)}
          {@const isOpen = !collapsed.has(entry.group.id)}
          <!--
            ⭐ 整行点击 = 展开/收起（2026-10-18 煊定）。
            箭头由 `::after` 画在**最右端**，只是视觉指示 ——
            不再是一个 17px 的小按钮（那种"点不到"的体验很差）。
          -->
          <!--
            ⭐ 组行 = 点击展开/收起 + **拖放目标**（把列表拖进来就入组）。
            ⚠️ 拖放用 Pointer Events（见脚本里的说明），不碰 HTML5 DnD。
          -->
          <!-- ⭐ 拖放目标：靠 data-group-id 让 pointermove 里的 elementFromPoint 认出来
               （Pointer Events 自己实现，不用 HTML5 DnD —— 见上方注释） -->
          <div
            class="grow"
            class:drop-on={dropTargetGroupId === entry.group.id}
            data-group-id={entry.group.id}
          >
            {#if renaming?.kind === "group" && renaming.id === entry.group.id}
              <!-- 双击组名 ⇒ 就地改名 -->
              <div class="tgrp editing">
                <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
                  {@html GROUP_ICON}
                </span>
                <Input
                  type="text"
                  class={renameInput}
                  bind:value={renameDraft}
                  aria-label={t().todo.actions.renameGroup}
                  onkeydown={(e) => {
                    if (e.key === "Enter") void submitRename(entry.group.name);
                    else if (e.key === "Escape") cancelRename();
                  }}
                  onblur={() => onRenameBlur(entry.group.name)}
                  {@attach focusAttach(renaming?.focus === "tree")}
                />
              </div>
            {:else}
              <!-- ⭐ 右键菜单（危险动作藏在这儿）：每行自己挂一个 Root，
                   菜单项拿到的是**这一行**的 id — 不会跟全局选中项串味。 -->
              <ContextMenu.Root>
                <ContextMenu.Trigger class="contents">
                  <Button
                    variant="ghost"
                    class={cn(
                      navItem,
                      "text-foreground hover:bg-accent hover:text-foreground",
                      // ⚠️ `ghost` variant 自带 `aria-expanded:bg-muted` —— 组行带
                      // `aria-expanded`，展开时会被它偷偷涂上一层灰底（2026-12-06 实测踩到）。
                      // 原设计里组行展开**没有背景**，所以这里显式抵消。
                      "aria-expanded:bg-transparent",
                      !isOpen && "text-muted-foreground",
                    )}
                    onclick={() => toggleGroup(entry.group.id)}
                    ondblclick={() => beginRename("group", entry.group.id, entry.group.name)}
                    aria-expanded={isOpen}
                    title={t().todo.actions.renameHint}
                  >
                    <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
                      {@html GROUP_ICON}
                    </span>
                    <span class="nm">{entry.group.name}</span>
                    <span class="n">{entry.lists.length}</span>
                    <!--
                      ⭐ 展开箭头（2026-10-18 煊定：整行可点，箭头只是指示）。
                      ⚠️ 原来是 `::after` 画的两条边 + `rotate`，现在换成 lucide ——
                         同一个形状在别处（trace / 树）也是这个图标，不该手搓第二份。
                    -->
                    <ChevronRight
                      class={cn(
                        "size-3.5 shrink-0 opacity-60 transition-transform duration-[140ms]",
                        isOpen && "rotate-90",
                      )}
                    />
                  </Button>
                </ContextMenu.Trigger>
                <ContextMenu.Content>
                  <ContextMenu.Item
                    onSelect={() =>
                      void ctxRename("group", entry.group.id, entry.group.name)}
                  >
                    {t().todo.actions.renameGroup}
                  </ContextMenu.Item>
                  <ContextMenu.Separator />
                  <ContextMenu.Item
                    variant="destructive"
                    onSelect={() => void ctxDelete("group", entry.group.id)}
                  >
                    {t().todo.actions.deleteGroup}
                  </ContextMenu.Item>
                </ContextMenu.Content>
              </ContextMenu.Root>
            {/if}
          {#if isOpen}
            {#each entry.lists as l (l.id)}
              {#if renaming?.kind === "list" && renaming.id === l.id}
                <div class="titem child editing">
                  <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
                    {@html LIST_ICON}
                  </span>
                  <Input
                    type="text"
                    class={renameInput}
                    bind:value={renameDraft}
                    aria-label={t().todo.actions.renameList}
                    onkeydown={(e) => {
                      if (e.key === "Enter") void submitRename(l.name);
                      else if (e.key === "Escape") cancelRename();
                    }}
                    onblur={() => onRenameBlur(l.name)}
                    {@attach focusAttach(renaming?.focus === "tree")}
                  />
                </div>
              {:else}
                <ContextMenu.Root>
                  <ContextMenu.Trigger class="contents">
                    <Button
                      variant="ghost"
                      class={cn(
                        navItem,
                        "ml-[18px] w-auto",
                        draggingListId === l.id && "opacity-45",
                        isActive({ kind: "list", id: l.id }) ? navOn : navIdle,
                      )}
                      onmousedown={(e) => onListDown(e, l.id, l.name)}
                      onclick={() => pick({ kind: "list", id: l.id })}
                      ondblclick={() => beginRename("list", l.id, l.name)}
                      title={t().todo.actions.renameHint}
                    >
                      <span class="ic" style="color:var({groupColorVar(entry.group.id)})">
                        {@html LIST_ICON}
                      </span>
                      <span class="nm">{l.name}</span>
                      <span class="n">{l.openCount}</span>
                    </Button>
                  </ContextMenu.Trigger>
                  <ContextMenu.Content>
                    <ContextMenu.Item onSelect={() => void ctxRename("list", l.id, l.name)}>
                      {t().todo.actions.renameList}
                    </ContextMenu.Item>
                    <ContextMenu.Item onSelect={() => void ctxMoveOut(l.id)}>
                      {t().todo.actions.moveOut}
                    </ContextMenu.Item>
                    <ContextMenu.Separator />
                    <ContextMenu.Item
                      variant="destructive"
                      onSelect={() => void ctxDelete("list", l.id)}
                    >
                      {t().todo.actions.deleteList}
                    </ContextMenu.Item>
                  </ContextMenu.Content>
                </ContextMenu.Root>
              {/if}
            {/each}
          {/if}
          </div>
        {/each}
      </div>

      <!--
        ⭐ 「未分组」区 = **拖出来的落点**（把列表拖到这里就脱离所有组）。
        ⚠️ 即使**一个未分组列表都没有**，这一区也要存在 —— 否则用户没法把列表拖出来
        （拖到空白处得有块地能接）。所以它不受 `ungrouped.length > 0` 限制，
        只是空的时候没有标题。
      -->
      <div
        class="ungrouped-zone"
        class:drop-on={dropTargetGroupId === UNGROUPED_ZONE}
        data-group-id={UNGROUPED_ZONE}
      >
        <!--
          ⭐ 标题**常显**（2026-10-19）：这一区有 5 条的最小高度，
          空的时候如果没有标题，就是一大块没标识的空白 —— 用户看不出这是拖放区。
          ⭐ «未分组» 管的是没归属的 list ⇒ 这里的「+」= 新建列表（新建的本来就进未分组）。
        -->
        <div class="tsec">
          <span>{t().todo.sections.ungrouped}</span>
          <Button
            variant="ghost"
            size="icon-sm"
            class="text-muted-foreground hover:bg-accent hover:text-foreground"
            data-create-toggle
            onclick={() => toggleCreate("list")}
            title={t().todo.actions.newList}
            aria-label={t().todo.actions.newList}
          >
            {@html NEW_LIST_ICON}
          </Button>
        </div>
        {#if creating === "list"}
          <div class="tnew-in inset">
            <Input
              class={sideInput}
              bind:value={newName}
              placeholder={t().todo.actions.newListPlaceholder}
              aria-label={t().todo.actions.newList}
              onkeydown={(e) => {
                if (e.key === "Enter") void submitCreate();
                else if (e.key === "Escape") cancelCreate();
              }}
            />
            <Button
              size="sm"
              variant="secondary"
              class="h-[30px] px-2 text-xs"
              disabled={!newName.trim() || submitting}
              onclick={() => void submitCreate()}
              title="Enter">{t().todo.actions.createConfirm}</Button
            >
          </div>
        {/if}
        {#if tree.ungrouped.length === 0}
          <!-- 空态：说清这块地是干什么用的（它是"拖出去"的落点） -->
          <div class="zone-hint">{t().todo.drag.dropHere}</div>
        {/if}
        {#if tree.ungrouped.length > 0}
          {#each tree.ungrouped as l (l.id)}
            {#if renaming?.kind === "list" && renaming.id === l.id}
              <div class="titem editing">
                <span class="ic">{@html LIST_ICON}</span>
                <Input
                  type="text"
                  class={renameInput}
                  bind:value={renameDraft}
                  aria-label={t().todo.actions.renameList}
                  onkeydown={(e) => {
                    if (e.key === "Enter") void submitRename(l.name);
                    else if (e.key === "Escape") cancelRename();
                  }}
                  onblur={() => onRenameBlur(l.name)}
                  {@attach focusAttach(renaming?.focus === "tree")}
                />
              </div>
            {:else}
              <ContextMenu.Root>
                <ContextMenu.Trigger class="contents">
                  <Button
                    variant="ghost"
                    class={cn(
                      navItem,
                      draggingListId === l.id && "opacity-45",
                      isActive({ kind: "list", id: l.id }) ? navOn : navIdle,
                    )}
                    onmousedown={(e) => onListDown(e, l.id, l.name)}
                    onclick={() => pick({ kind: "list", id: l.id })}
                    ondblclick={() => beginRename("list", l.id, l.name)}
                    title={t().todo.actions.renameHint}
                  >
                    <span class="ic">{@html LIST_ICON}</span>
                    <span class="nm">{l.name}</span>
                    <span class="n">{l.openCount}</span>
                  </Button>
                </ContextMenu.Trigger>
                <ContextMenu.Content>
                  <ContextMenu.Item onSelect={() => void ctxRename("list", l.id, l.name)}>
                    {t().todo.actions.renameList}
                  </ContextMenu.Item>
                  <ContextMenu.Item onSelect={() => void ctxMoveOut(l.id)}>
                    {t().todo.actions.moveOut}
                  </ContextMenu.Item>
                  <ContextMenu.Separator />
                  <ContextMenu.Item
                    variant="destructive"
                    onSelect={() => void ctxDelete("list", l.id)}
                  >
                    {t().todo.actions.deleteList}
                  </ContextMenu.Item>
                </ContextMenu.Content>
              </ContextMenu.Root>
            {/if}
          {/each}
        {/if}
      </div>
      </div>
      <!--
        ═══ 底栏 = **独立功能区**（煊 2026-10-19）═══
        ⚠️ 「新建列表 / 新建组」已经挪到各自的区块标题旁 ——
           那两件事属于「分组」「未分组」这两个区，不属于底栏。
        这里只放**不属于任何一区**的独立功能（废纸篓，将来还有别的）。
      -->
      <div class="tfoot">
        <!-- 废纸篓让出 flex-1：给右边的通知开关留位。`w-auto` 覆盖 navItem 的 `w-full`（cn 走 twMerge）。 -->
        <Button
          variant="ghost"
          class={cn(
            navItem,
            "w-auto flex-1",
            todoStore.selection.kind === "trash" ? navOn : "hover:bg-accent hover:text-foreground",
          )}
          onclick={() => pick({ kind: "trash" })}
          title={t().todo.trash.title}
        >
          <span class="ic">{@html TRASH_ICON}</span>{t().todo.trash.title}
        </Button>
        <!-- ⭐ 自动通知总开关（喇叭，省 token）——放废纸篓右边（煊 2026-12-07 三易其位后定的位置）。
             全局开关，跟废纸篓一样是"不属于任何列表"的独立功能 ⇒ 放底栏比内容头对味
             （内容头暗示"只对当前列表生效"，但关了其实是全局不通知）。
             ⚠️ 状态区分照聊天能力 chip（CapabilityChip）：variant 显式翻 default/outline。
                开 = 琥珀实心 + 反白喇叭；关 = 白底描边 + 划线喇叭。
             ⚠️ 真 <button> + aria-pressed，CDP 能真实点击验证。 -->
        <Button
          variant={todoStore.notifyEnabled ? "default" : "outline"}
          size="icon-sm"
          class="shrink-0 rounded-full"
          title={todoStore.notifyEnabled ? t().todo.notify.on : t().todo.notify.off}
          aria-label={t().todo.notify.toggle}
          aria-pressed={todoStore.notifyEnabled}
          onclick={toggleNotify}
        >
          {#if todoStore.notifyEnabled}
            <Megaphone />
          {:else}
            <MegaphoneOff />
          {/if}
        </Button>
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
        {#if todoStore.selection.kind === "trash"}
          <!--
            ⭐ 废纸篓头部：**没有视图切换/筛选**。
            它显示的是"被扔掉的列表"，不是条目 —— 切 list/board、切已完成与否都无意义。
          -->
          <span class="ct">{t().todo.trash.title}</span>
          {#if todoStore.trashBuckets.length > 0}
            <span class="cc">{t().todo.trash.count(todoStore.trashBuckets.length)}</span>
          {/if}
          <span class="sp"></span>
          {#if todoStore.trashBuckets.length > 0}
            <!-- ⚠️ 这是全流程里**唯一不可逆**的一步（虽然底层是软删除，但界面上再也看不见了）
                 ⇒ 给一次确认 -->
            <Button
              variant="destructive"
              size="sm"
              onclick={() => {
                if (confirm(t().todo.trash.emptyConfirm)) void emptyTrash();
              }}
            >
              {t().todo.trash.empty}
            </Button>
          {/if}
        {:else}
        {#if dotVar}<span class="cd" style="background:var({dotVar})"></span>{/if}
        <!--
          ⭐ 标题 + 改名按钮（煊 2026-10-19：`开发 ✎`，点 ✎ 就能改）。
          ⚠️ 只有**列表**能改名 —— 智能视图（任务/重要…）是预置 query，没有名字可改。
          ⚠️ 按钮是 flat 的（无边框、平时很淡，hover 才明显）：它常驻在标题旁，
             做得太重会抢「标题」本身的视觉重量。
        -->
        {#if renaming?.kind === "list" && renaming.id === currentListId}
          <Input
            type="text"
            class={titleInput}
            bind:value={renameDraft}
            aria-label={t().todo.actions.renameList}
            onkeydown={(e) => {
              if (e.key === "Enter") void submitRename(currentTitle);
              else if (e.key === "Escape") cancelRename();
            }}
            onblur={() => onRenameBlur(currentTitle)}
            {@attach focusAttach(renaming?.focus === "title")}
          />
        {:else}
          <!--
            ⭐ 标题本身就是编辑入口（煊 2026-10-21）——
            跟详情抽屉的标题编辑**同一套交互**：点文字就改，不要 ✎ 图标。

            ⚠️ 为什么删掉 ✎：抽屉里点标题就能改，这里却要多点一个小图标 ——
               同一个动作在两个地方两种操作方式，那才是真正的割裂。
               图标还占 22px + 一笔 SVG 资源，换来的信息量是零
               （用户看到标题就知道那是什么，不需要图标提醒"这能改"）。

            ⚠️ 只有**列表**能改名 —— 智能视图（任务/重要…）是预置 query，没有名字可改。
          -->
          {#if currentListId}
            <Button
              variant="ghost"
              size="sm"
              class="text-foreground hover:bg-accent h-auto px-1.5 py-0.5 text-[15px] font-semibold"
              onmousedown={(e) => e.preventDefault()}
              onclick={() => beginRename("list", currentListId!, currentTitle, "title")}
              title={t().todo.actions.renameList}
            >
              {currentTitle}
            </Button>
          {:else}
            <span class="ct">{currentTitle}</span>
          {/if}
        {/if}
        {#if countText}<span class="cc">{countText}</span>{/if}
        <span class="sp"></span>
        <!-- ⭐ 视图切换 —— **任何视图都有**（v9 规范：操作归内容头）
             ⚠️ 不再 `{#if canToggleView}` 包起来：按 Redmine 模型，
                「任务」和「某个列表」返回的是同一种东西（TodoItem[]），
                凭什么一个能切看板一个不能。一份逻辑通吃。
             ⚠️ 不再提供「只看未完成/显示已完成」开关（煊 2026-12-05）：
                一律显示全部，done 条目靠详情里的待审批/已通过 badge 区分。 -->
        <!-- ⭐ 窄内容区不给看板（`showBoard`）—— 连通看板都一起收起来，
             而不是“按钮还在、但它现在不生效”（那种按钮最让人火大）。
             ⚠️ 视图切换按钮一旦隐掉，`.sp` 会把标题顶到左边 —— 跟其它窄布局一致。 -->
        {#if !narrow}
          <ToggleGroup.Root
            type="single"
            value={todoStore.viewMode}
            onValueChange={(v) => v && todoStore.setViewMode(v as "list" | "board")}
            spacing={2}
            class="bg-muted shrink-0 rounded-lg p-0.5"
          >
            <ToggleGroup.Item
              value="list"
              size="sm"
              class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
            >
              {t().todo.viewsMode.list}
            </ToggleGroup.Item>
            <ToggleGroup.Item
              value="board"
              size="sm"
              class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
            >
              {t().todo.viewsMode.board}
            </ToggleGroup.Item>
          </ToggleGroup.Root>
        {/if}
        {/if}
      </div>

      <!-- ⚠️ 内容区两种模式：
           列表/空/错误/加载 ⇒ 自己滚（cbody 有 overflow-y）
           看板 ⇒ 不滚，撑满（board-mode 把 overflow 关掉，让 .board 的 height:100% 生效）
           不做这个区分，看板就会"挂在半空中"（v10 踩过） -->
      <div class="cbody" bind:clientWidth={bodyW} class:board-mode={showBoard && todoStore.state !== "error"}>
  <!--
    ⭐ 行内容（圆圈 + 标题 + 元信息 + 星标）—— **列表行与看板卡片共用这一份**。
    ⚠️ 2026-12-06（煊定的统一）：看板卡片只是个**容器**，里面必须跟左边列表行长一样。
       原来是两份 markup 各写各的，结果漂了三次（日期竖排 / 笔记数不渲染 / 元信息条件不一致），
       所以抽成 snippet：同一个内容只留一个入口。容器（`.row` / `Card.Root`）各自保留。
  -->
  <!--
    ⭐ 条目右键菜单的**内容**（列表行与看板卡片共用）—— 跟 `todoRowBody` 同一个道理：
       同一份菜单只留一个入口，两处各自只负责包 `ContextMenu.Root` + `Trigger`。

    ## 为什么是 `RadioGroup` 而不是一排普通 `Item`

    一条待办的归属列表是**单选**（`item.list_id` 一个字段），而且用户打开菜单
    最想知道的是『它现在到底在哪』—— `RadioItem` 自带勾选位（当前那个打勾），
    读屏软件也能念出「选中」语义。一排普通 Item 得自己画勾、自己维护"谁算选中"。

    ## ⚠️ `value` 不能 `bind:`

    这里**不需要也不应该**双向绑定：真相在 `item.listId`（数据库），菜单只是把它读出来。
    因此用受控 `value` + `onValueChange`：选一下就 `patchItem`，刷完新数据
    `item.listId` 变了、菜单里的勾自动跟着走。

    ## ⚠️ 空串 = 「无列表」这一项的值

    `patchItem` 的契约是空串=清空（见 `moveItemTo` 的注释）。所以这一项 `value=""`，
    回调里 `v === ""` 就翻成 `null` 再传给 `moveItemTo`。
  -->
  {#snippet itemMenuContent(item: TodoItem)}
    <ContextMenu.Content>
      <ContextMenu.Sub>
        <ContextMenu.SubTrigger>{t().todo.actions.moveTo}</ContextMenu.SubTrigger>
        <ContextMenu.SubContent>
          <ContextMenu.RadioGroup
            value={itemMenuValue(item.listId)}
            onValueChange={(v) => void moveItemTo(item, listIdFromMenuValue(v))}
          >
            {#each tree.groups as entry (entry.group.id)}
              {#if entry.lists.length > 0}
                <ContextMenu.Group>
                  <ContextMenu.GroupHeading>{entry.group.name}</ContextMenu.GroupHeading>
                  {#each entry.lists as l (l.id)}
                    <!-- ⚠️ `closeOnSelect`：选完就关 —— 移动已经生效、条目很可能已经
                         从当前视图消失，菜单还开着只会让人以为没点上 -->
                    <ContextMenu.RadioItem value={l.id} closeOnSelect>{l.name}</ContextMenu.RadioItem>
                  {/each}
                </ContextMenu.Group>
              {/if}
            {/each}
            {#if tree.ungrouped.length > 0}
              <ContextMenu.Group>
                <ContextMenu.GroupHeading>{t().todo.sections.ungrouped}</ContextMenu.GroupHeading>
                {#each tree.ungrouped as l (l.id)}
                  <ContextMenu.RadioItem value={l.id} closeOnSelect>{l.name}</ContextMenu.RadioItem>
                {/each}
              </ContextMenu.Group>
            {/if}
            <ContextMenu.Separator />
            <ContextMenu.RadioItem value="" closeOnSelect>
              {t().todo.actions.moveToNone}
            </ContextMenu.RadioItem>
          </ContextMenu.RadioGroup>
        </ContextMenu.SubContent>
      </ContextMenu.Sub>

      <!--
        ⭐ **派给 ▸**（煊 2026-12-07 派单：「todo item 右键菜单加入 assign,
           让用户可以快速 assign 给别人」）。

        ⚠️ 用 `RadioGroup` 而不是普通 item：跟「移动到」一样，菜单打开时就该看见
           **现在派给谁**（带勾）。普通 item 只能表达「点它会怎样」。
        ⚠️ 候选来自 `assignees` —— 跟抽屉的「归属」下拉**同一份**。
           各写一套不会报错，只会某天变成「抽屉里选得到、右键里没有」。
        ⚠️ `value=""` = 未指派：`assigneeMenuValue` 把 `null` 归成空串，
           而空串喂给 `patchItem` 正好就是「清空」—— 两边同形，不用转。
      -->
      <ContextMenu.Sub>
        <ContextMenu.SubTrigger>{t().todo.actions.assignTo}</ContextMenu.SubTrigger>
        <ContextMenu.SubContent>
          <ContextMenu.RadioGroup
            value={assigneeMenuValue(item.assignee)}
            onValueChange={(v) => void assignItem(item, v)}
          >
            <ContextMenu.RadioItem value="" closeOnSelect>
              {t().todo.actions.assignNone}
            </ContextMenu.RadioItem>
            <ContextMenu.RadioItem value="user" closeOnSelect>
              {`@${myName}`}
            </ContextMenu.RadioItem>
            {#each assignees as name (name)}
              <ContextMenu.RadioItem value={`agent:${name}`} closeOnSelect>
                {`@${labelOf(name)}`}
              </ContextMenu.RadioItem>
            {/each}
          </ContextMenu.RadioGroup>
        </ContextMenu.SubContent>
      </ContextMenu.Sub>

      <!--
        ⭐ **移入废纸篓**（v7）—— 只给 done 条目。

        ⚠️ 跟「取消」是两件事：`cancelled` 是「不做了」、还在「已取消」组里看得见；
           `trashedAt` 是「扔掉了」，从正常视图消失、在废纸篓里整桶恢复。
        ⚠️ pending / doing 不给这一项：它们有自己的「取消」（抽屉的 `noteTools`）。
      -->
      {#if item.status === "done"}
        <ContextMenu.Separator />
        <ContextMenu.Item onSelect={() => void trashItem(item)}>
          {t().todo.actions.trashItem}
        </ContextMenu.Item>
      {/if}
    </ContextMenu.Content>
  {/snippet}

  {#snippet todoRowBody(item: TodoItem)}
            <!--
              ⭐ 勾选圈 —— **done 之后不归它管了**（煊 2026-12-07 派单：
                 「todo item 如果已完成 不允许用户通过 ui 修改状态，
                   用户可能会误触 左边的圆圈改成了 pending」）。

              原来它是一颗**裸的双向开关**：done 点一下立刻变 pending，
              而 completedAt / approvedAt 全都还在 —— 一次误触就把做好了的东西扔回待办。

              ⚠️ 退回改走抽屉里的「打回」（要写理由、留笔记、回 doing）。
              ⚠️ 两层守门：done 时点圈 = 打开详情（**不放行 markDone**，用户不会点了「什么都没发生」），
                 store 的 markDone 也自己守一道。
              ⚠️ 2026-12-27（#1793 nested-interactive）：整行可点改成 `.row` 里盖满的 Button 之后，
                 圈不再靠冒泡「落到行上」—— done 时在这里直接 openItem；圈自己 stopPropagation。
            -->
            <button
              class="ck"
              class:done={item.status === "done"}
              class:doing={item.status === "doing"}
              class:cancelled={item.status === "cancelled"}
              onclick={(e) => {
                e.stopPropagation();
                // done 是终态：点圈 = 打开详情（同 BoardTodoPane），
                // 用户想看怎么退回就在那里看得到「打回」。
                if (item.status === "done") {
                  todoStore.openItem(item);
                  return;
                }
                void todoStore.markDone(item);
              }}
              aria-label={item.status === "done"
                ? t().todo.actions.doneLocked(item.content)
                : t().todo.actions.markDone(item.content)}
            >
              {#if item.status === "done"}✓{:else if item.status === "cancelled"}–{/if}
            </button>
            <div class="rx">
              <!--
                ⭐ **标题行 = 标题 + 「待审批」chip**（煊 2026-12-06 拍板，从元信息行挪上来）。

                理由（煊的原话）：「放到右下角以后会跟截止日期的时间撞车」。
                实测成立：chip 和日期都在 `.meta-tail` 右端，日期长度一变（`今天` / `3 天后` /
                `2026-12-31`），chip 就得跟着挤；窄列里两样东西抢同一块地方。

                ⚠️ chip **必须放在 `.rt` 外面**：`.rt.done.approved` 的 `line-through`
                   会连 chip 一起划掉 —— 而 chip 恰恰在说「还没审批」，被划掉就自相矛盾。
                ⚠️ 顺序也不能反：chip 在标题**之后**是「这条待办的一个附注」，
                   放在标题前面会被读成「这个 chip 属于下一条」。
              -->
              <div class="rt-line">
                <div
                  class="rt"
                  class:done={item.status === "done"}
                  class:approved={isApproved(item)}
                  class:cancelled={item.status === "cancelled"}
                >
                  {item.content}
                </div>
                {#if isPendingApproval(item)}
                  <!--
                    ⭐ 「待审批」= done 但还没人点「通过」（煊 2026-12-06 定的规则）。
                    ⚠️ 它跟**划线**是一对：划线只说"审批过了"，所以未通过的 done
                       **一定不划线** —— 否则“做完了”和“做完了且验收”长得一样。
                    ⚠️ 用 **warning 琥珀**（= 跟抽屉的同一个状态同一套 token），2026-12-06 煊定：
                       「绿 badge 让人觉得不用注意，而待审批恰恰是要人去点的」。
                       原来担心「琥珀已经表示重要，再加一义会混」—— 实测不会：
                       **形状不同**（星标是填充的 ★ 图标、这是带框的 chip）、
                       **位置不同**（星标绝对定位在右上、chip 跟在标题后面）。
                    ⚠️ 白名单说明见 `todo.badge.pendingReview` 的 i18n 注释。
                  -->
                  <Badge
                    variant="outline"
                    class={pendingChip}
                  >
                    {t().todo.badge.pendingReview}
                  </Badge>
                {/if}
              </div>
              <!--
                ⭐ 元信息行：左 [归属标记 + 标签] … 右 [截止日期]
                ⚠️ flex-wrap 只放在 .meta-lead 上 —— 放 .rm 上日期会被挤到第二行
              -->
              {#if marks(item).author !== null || marks(item).assignee !== null || item.tags.length > 0 || item.notes.length > 0 || dueLabel(item.dueAt, nowMs, t().todo.due)}
                <div class="rm">
                  <div class="meta-lead">
                    {#if marks(item).author !== null}
                      <span class="mk author"><span class="sig">#</span>{marks(item).author}</span>
                    {/if}
                    {#if marks(item).assignee !== null}
                      <span class="mk assignee" class:me={marks(item).assigneeIsMe}
                        ><span class="sig">@</span>{marks(item).assignee}</span
                      >
                    {/if}
                    {#each item.tags as tag (tag)}
                      <Badge variant="secondary" class={tagChip}>{tag}</Badge>
                    {/each}
                    {#if item.notes.length > 0}
                      <!-- ⭐ 笔记条数（完整理由见 `noteChip` 那条注释） -->
                      <span
                        class={noteChip}
                        title={t().todo.badge.noteCount(String(item.notes.length))}
                        aria-label={t().todo.badge.noteCount(String(item.notes.length))}
                      >
                        <MessageSquareText class="size-2.5 shrink-0" aria-hidden="true" />{item.notes.length}
                      </span>
                    {/if}
                  </div>
                  <div class="meta-tail">
                    {#if dueLabel(item.dueAt, nowMs, t().todo.due)}
                      <span class:overdue={isOverdue(item, nowMs)}
                        >{dueLabel(item.dueAt, nowMs, t().todo.due)}</span
                      >
                    {/if}
                  </div>
                </div>
              {/if}
            </div>
            <!--
              ⭐ 打星（2026-10-21 补）—— 后端一直支持，缺的一直是**入口**。
              默认透明，hover 行才显（不占视觉位置）；已打星时常亮。
              ⚠️ `focus-visible` 也要亮 —— 键盘用户没有 hover。
              ⚠️ `pointer-events-auto` 不能省：`.row` 自己 pointer-events:none（让点击落到那颗盖满的
                 Button 上），星标不显式收回就点不中（#1793 nested-interactive）。
            -->
            <Button
              variant="ghost"
              size="icon-xs"
              class={cn(
                "pointer-events-auto absolute top-[10px] right-[19px] size-[22px] p-0 text-muted-foreground opacity-0 transition-opacity",
                "group-hover/row:opacity-100 focus-visible:opacity-100",
                "hover:bg-accent hover:text-primary",
                item.starred && "text-primary opacity-100",
              )}
              onclick={(e) => {
                e.stopPropagation();
                void todoStore.toggleStar(item);
              }}
              title={item.starred ? t().todo.actions.unstar : t().todo.actions.star}
              aria-label={item.starred ? t().todo.actions.unstar : t().todo.actions.star}
              aria-pressed={item.starred}
            >
              <Star class={cn("size-3.5", item.starred && "fill-current")} />
            </Button>
  {/snippet}

      {#if todoStore.selection.kind === "trash"}
        <!--
          ⭐ 废纸篓视图（v7）：**每个桶 = 一个可折叠块** —— 列表桶 / 条目桶 / 「未归类」。

          ⚠️ 形态借的是列表视图的四分组（`grp-h`：aria-expanded + ChevronRight），
             但**不能整行一个 Button** —— 桶头还要并排一颗「恢复」，Button 里套 Button
             是无效 HTML ⇒ 桶头拆成两个 Button，外层 flex 拼回一行。
          ⚠️ 默认全收起（清点时看桶不看条目）；折叠状态只活在组件里（见 `openBuckets`）。
          ⚠️ 桶里的条目**只读** —— 不能点开抽屉、不单独给恢复（条目跟着桶走）。
        -->
        {#if todoStore.trashBuckets.length === 0}
          <div class={emptyBox}>
            <h3 class={emptyTitle}>{t().todo.trash.emptyTitle}</h3>
            <p class={emptyBody}>{t().todo.trash.emptyBody}</p>
          </div>
        {:else}
          <div class="trash-buckets">
            {#each todoStore.trashBuckets as b (bucketKey(b))}
              {@const key = bucketKey(b)}
              {@const open = !!openBuckets[key]}
              <div class="tgrp">
                <div class="tgrp-h">
                  <Button
                    variant="ghost"
                    class="tgrp-toggle h-auto shrink-0 justify-start rounded-md font-normal aria-expanded:bg-transparent"
                    aria-expanded={open}
                    onclick={() => toggleBucket(key)}
                  >
                    <span class="ic">{@html b.listInTrash ? LIST_ICON : TRASH_ICON}</span>
                    <span class="lab">{bucketName(b)}</span>
                    <!-- ⚠️ 计数在 `{#if open}` 外面 —— 收起后还得知道里面有多少 -->
                    <span class="n">{t().todo.trash.itemCount(b.items.length)}</span>
                    <span class="ln"></span>
                    <ChevronRight
                      class={cn(
                        "size-3 shrink-0 opacity-60 transition-transform duration-[140ms]",
                        open && "rotate-90",
                      )}
                    />
                  </Button>
                  <Button variant="outline" size="sm" onclick={() => void restoreBucket(b)}>
                    <span class="ric">{@html RESTORE_ICON}</span>{t().todo.trash.restore}
                  </Button>
                </div>
                {#if open}
                  {#each b.items as item (item.id)}
                    <div class="trow">
                      <span class="dot" data-status={item.status}></span>
                      <span class="tnm">{item.content}</span>
                      <span class="tn">{t().todo.groupHeadings[item.status]}</span>
                    </div>
                  {/each}
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      {:else if todoStore.state === "error"}
        <!-- ⚠️ 错误态：如实报错 + 重试。**绝不假装成空列表** -->
        <div class="border-destructive/40 bg-destructive/5 mx-[18px] mt-6 rounded-xl border p-4">
          <div class="text-destructive text-sm font-semibold">{t().todo.errorTitle}</div>
          <div class="text-foreground/80 mt-2 font-mono text-xs leading-relaxed">
            {todoStore.error}
          </div>
          <div class="text-muted-foreground mt-1.5 text-xs">{t().todo.errorHint}</div>
          <div class="mt-3">
            <Button variant="outline" size="sm" onclick={() => todoStore.refresh()}
              >{t().todo.actions.retry}</Button
            >
          </div>
        </div>
      {:else if todoStore.state === "loading" && todoStore.items.length === 0}
        <div class="text-muted-foreground py-10 text-center text-xs">{t().todo.loading}</div>
      {:else if todoStore.items.length === 0}
        <!--
          空态：一句话 + 一个动作（⚠️ 不画灰色假列表）。

          ⭐ 2026-10-19：**三种空不是一回事**，别用同一句话糊弄：
          1. 全局一条都没有 ⇒ 教用户怎么开始（引导跟 agent 说）
          2. 某个列表是空的 ⇒ 「这个列表还是空的」（用户刚新建完就是这个）
          3. 智能视图没有命中 ⇒ 「这里没有符合条件的」（不是"你没有待办"）
        -->
        <div class={emptyBox}>
          {#if todoStore.selection.kind === "list"}
            <h3 class={emptyTitle}>{t().todo.emptyList}</h3>
            <p class={emptyBody}>{t().todo.actions.submitHint}</p>
          {:else if todoStore.selection.kind === "smart" && todoStore.selection.view !== "all"}
            <h3 class={emptyTitle}>{t().todo.emptySmart}</h3>
          {:else}
            <h3 class={emptyTitle}>{t().todo.empty.title}</h3>
            <p class={emptyBody}>{t().todo.empty.body}</p>
            <div class="text-muted-foreground/80 mt-4 text-xs leading-loose">
              {t().todo.empty.hint}<br />
              <code class="bg-brand-soft border-brand-line text-primary rounded border px-1 py-0.5 font-mono text-xs"
                >{t().todo.empty.example}</code
              ><br />
              {t().todo.empty.hintTail}
            </div>
          {/if}
        </div>
      {:else if showBoard}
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
                  <!-- ⭐ 看板卡片也能打开详情（v13）—— 星标已经 stopPropagation。
                       ⚠️ 2026-12-06（#1382）：手搓 `.card` 换成 shadcn `Card`（`size="sm"`）。
                       `Card` 自带的 `ring-foreground/10 bg-card` 就是原来那个「浮起一张纸」，
                       所以背景/边框/圆角三条手写外观全删了；只留比行**紧凑**这一条：
                       `px-3 py-2.5 gap-2`（默认 py-3 + gap-3 把卡片顶得太肥，列高不够）。
                       ⚠️ 2026-12-06（第二阶段，矮视口截图才发现）：**`shrink-0` 不能省**。
                          `.col-cards` 是 `flex column + overflow-y:auto`，卡片默认 `flex-shrink: 1`
                          ⇒ 当列高装不下全部卡片时，它们会被**压扁**到一起，而不是让列滚动。
                          原版 `.card` 也没写 shrink-0（存量遗漏，窗口高时看不出来），
                          但原版没 `overflow:hidden`，压扁时文字是“溢出到卡外”；
                          而 `Card` 自带 `overflow-hidden` ⇒ 变成**文字被裁掉**（更糟）。
                          实测（792×516 视口）：卡片 clientHeight 38 / scrollHeight 91。 -->
                  <ContextMenu.Root>
                    <ContextMenu.Trigger class="contents">
                      <Card.Root size="sm" class="shrink-0 cursor-pointer overflow-hidden p-0">
                        <!--
                          ⚠️ 外层 `Card` 只是**容器**（那张浮起的纸）；行内容跟列表视图共用
                             `todoRowBody`。`p-0` 把 Card 自己的 padding 让给 `.row`，
                             这样两种形态的行内边距 / hover 底 / 星标锚点只有一份。

                          ⚠️ 2026-12-27（#1793 nested-interactive）：不再给 Card.Root 挂 role="button" +
                             tabindex —— 行里还有 `.ck` 和星标两颗真 button，套在 role=button 里
                             就被 axe 判 nested-interactive（实测看板 12 张卡片全中）。整卡可点改成
                             **一颗盖满行的 ghost Button**（在 `.row` 里、内容 pointer-events 透过去）；
                             `ring-inset` 是因为 Card 的 overflow-hidden 会把画在外侧的焦点环裁掉。
                        -->
                        <div class="row group/row" class:cur={todoStore.openedItem?.id === item.id}>
                          <Button
                            variant="ghost"
                            class="pointer-events-auto absolute inset-0 h-auto w-auto rounded-[var(--r-item)] p-0 ring-inset hover:bg-transparent"
                            aria-label={item.content}
                            data-testid="todo-card-open"
                            onclick={(e) => {
                              e.currentTarget.focus();
                              todoStore.openItem(item);
                            }}
                          ></Button>
                          {@render todoRowBody(item)}
                        </div>
                      </Card.Root>
                    </ContextMenu.Trigger>
                    {@render itemMenuContent(item)}
                  </ContextMenu.Root>
                {/each}
                {#if cols[col].length === 0}
                  <!-- ⚠️ 空列给一句虚线占位，不显示"0 项"灰字（那看着像坏了） -->
                  <div class="text-muted-foreground/60 rounded-md border border-dashed py-4.5 text-center text-xs">
                    —
                  </div>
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
        {#each LIST_GROUP_ORDER.map((key) => ({ key, items: g[key] })) as grp (grp.key)}
          {#if grp.items.length > 0}
            {@const collapsed = todoStore.isGroupCollapsed(grp.key)}
            <div class="grp">
              <!--
                ⭐ 分组头 —— **整行可点，点它收起 / 展开这一组**（2026-12-06）。

                ⚠️ 为什么要 `<Button>` 而不是原来那个 `<div class="grp-h">`：
                   要可点、要进 Tab 顺序、要能被读屏念出「展开 / 收起」——
                   这三件 `<div>` + `onclick` 全给不了（键盘用户永远点不到）。

                ⚠️ `aria-expanded` 的**语义是「内容现在开着吗」**，不是「用户点过没」：
                   收起时是 `false`。箭头方向也跟着它转（收起指右、展开指下）。

                ⚠️ `aria-expanded:bg-transparent` 不能省：`ghost` variant 自带
                   `aria-expanded:bg-muted`，展开的组会被偷偷涂一层灰底 ——
                   左树分组行踩过一模一样的坑（2026-12-06 实测）。
              -->
              <Button
                variant="ghost"
                class="grp-h {cn(groupHead, 'aria-expanded:bg-transparent')}"
                aria-expanded={!collapsed}
                onclick={() => todoStore.toggleGroupCollapsed(grp.key)}
              >
                <span class="lab">{t().todo.groupHeadings[grp.key]}</span>
                <!-- ⚠️ 计数在 `{#if !collapsed}` **外面** —— 收起后还得知道里面有多少 -->
                <span class="n">{grp.items.length}</span>
                <span class="ln"></span>
                <ChevronRight
                  class={cn(
                    "size-3 shrink-0 opacity-60 transition-transform duration-[140ms]",
                    !collapsed && "rotate-90",
                  )}
                />
              </Button>
              {#if !collapsed}
              {#each grp.items as item (item.id)}
                <!--
                  ⭐ 点整行 = 打开详情抽屉（v13）。
                  ⚠️ 圆圈和星标自己 stopPropagation —— 不然点勾选会把抽屉也打开。
                  ⚠️ 2026-12-27（#1793 nested-interactive）：行不再挂 role="button" + tabindex
                     —— 里面 `.ck` / 星标都是真 button，套进去就是 nested-interactive（axe 实测
                     列表 9 行全中）。整行可点改成**一颗盖满行的 ghost Button**（第一个孩子，
                     内容 pointer-events 透过去）；`.row` 的 pointer-events:none 让点击落到它身上，
                     `ring-inset` 让焦点环不被 `.cbody` 的 overflow 裁掉（原来 outline 也是 -2px 内画）。
                -->
                <ContextMenu.Root>
                  <ContextMenu.Trigger class="contents">
                    <div class="row group/row" class:cur={todoStore.openedItem?.id === item.id}>
                      <Button
                        variant="ghost"
                        class="pointer-events-auto absolute inset-0 h-auto w-auto rounded-[var(--r-item)] p-0 ring-inset hover:bg-transparent"
                        aria-label={item.content}
                        data-testid="todo-row-open"
                        onclick={(e) => {
                          // ⚠️ 先手动聚焦这颗按钮 —— Safari / macOS 点按钮不自动聚焦。
                          //    不聚焦的话抽屉关闭时无从"还焦点"，焦点会掉到 body，键盘用户就迷路了。
                          e.currentTarget.focus();
                          todoStore.openItem(item);
                        }}
                      ></Button>
                      <!--
                        ⭐ 圆圈四态（v12）—— **状态不用文字**，圆圈自己说。
                        「进行中」= 琥珀弧 + 缺口 + 慢转（弧的静态差异才是主信号，
                        旋转只负责"它还活着"；reduced-motion / 静态截图下也不丢信息）。
                      -->
                    {@render todoRowBody(item)}
                    </div>
                  </ContextMenu.Trigger>
                  {@render itemMenuContent(item)}
                </ContextMenu.Root>
              {/each}
              {/if}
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
      <!-- ⚠️ 废纸篓视图**不给新建输入框** —— 你不能往废纸篓里"加待办"，
           那是语义错误（废纸篓装的是被扔掉的列表，不是待办） -->
      {#if todoStore.selection.kind !== "trash"}
      <div class="compose">
        <!--
          ⭐ 通用 markdown 输入框 —— 跟聊天 / 笔记共用同一个（原来是 `<input>` 单行）。
          `inline` 布局 = ↑ 按钮在右侧（比 stack 矮，符合「随时能加」的常驻感）。
          `Esc` 交给组件回调：清空草稿 + 失焦。

          ⭐ 外壳 = shadcn `InputGroup.Root`（2026-12-06 煊定）——
          **跟聊天输入框一个形状**：圆角框 + 四边 border，不再是「一条分隔线 + 无框」。
          （旧形态的注释写着「input 无边框，融进面板底色」，已作废。）

          ⚠️ `h-auto` 必须显式给 —— `InputGroup.Root` 自带 `h-8`（32px），
             它的 `has-[>textarea]:h-auto` 对我们不生效（我们是 `<div>` 不是 textarea）。
          ⚠️ `has-disabled:opacity-100` 不能删 —— shadcn 自带 `has-disabled:opacity-50`：
             组里**任何一个**后代 `:disabled` 整组变半透明。空内容时发送按钮 disabled
             ⇒ 整个输入框半透明，连弹出的菜单也透（聊天那档 #619 实测过）。
          ⚠️ `focusRing="host"` —— 焦点环画在壳上（规则在 `app.css`，三处共用一份）。
             壳有 `px-3 py-2` 内边距，环画在里层就是「框里套框」。
        -->
        <InputGroup.Root class="h-auto rounded-xl px-3 py-2 composer-shell has-disabled:opacity-100">
          <MarkdownInput
            placeholder={t().todo.actions.addItem}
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

      <!--
        ⭐ 详情抽屉（v13）—— 挂在 `.content` 里，`position: absolute` 只盖内容区。
        ⚠️ **不盖左树**：用户还要知道「我点的是哪个列表里的哪条」。
      -->
      <TodoDrawer {nowMs} />
    </div>
  </div>

</PlatformPanel>

<style>
  /* ═══════ 主体：左树 | 内容 ═══════ */
  .tbody {
    flex: 1;
    min-height: 0;
    display: flex;
    /**
     * ⚠️ 定位锚点（#1568）：窄屏下左树（`.tree.as-drawer`）和遮罩都是 absolute，
     *    锚点必须是 .tbody（含内容区全高），不能挂到 .content 上（那会只盖内容区）。
     */
    position: relative;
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

  /**
   * ⚠️ 窄屏（中/小档，`treeAsDrawer`）下的左树 = **覆盖式抽屉**（#1568）。
   *
   * 判档在 JS 里（`treeAsDrawer`，走 `lib/layout/columns.ts` 的 `WINDOW_LARGE_IN`），
   * 这里只是「抽屉形态长什么样」：
   *   · 平时 `display: none` —— 不占位（内容区撑满），且 tab 焦点不会跑进去
   *   · 汉堡点开（`.open`）才显示（display: flex 把 .tree 自己的 flex 布局拿回来）
   *   · z-index 30/31：盖过详情抽屉（TodoDrawer scrim z-20）—— 小屏下点汉堡
   *     就是「要换一个列表看」，被详情抽屉压着就点不到
   *   · 背景用 `--pane`：常驻态它跟 panel 同底、不需要背景；飘在内容上就必须有底，
   *     否则下面的列表文字会透出来
   *
   * ⚠️ 写平铺选择器，不写 `&.as-drawer` 嵌套 —— Svelte 的 CSS 编译器不认（实测 6 error）
   */
  .tree.as-drawer {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 31;
    width: 244px;
    max-width: 85%;
    display: none;
    background: var(--pane);
    border-right: 1px solid var(--border-strong);
    box-shadow: var(--shadow-side);
  }

  .tree.as-drawer.open {
    display: flex;
    animation: tree-drawer-in 160ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes tree-drawer-in {
    from {
      transform: translateX(-24px);
      opacity: 0.6;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .tree.as-drawer.open {
      animation: none;
    }
  }

  /* 窄屏树抽屉的遮罩（点它关）—— 淡一档的 `--scrim-soft`，同 TodoDrawer */
  .tree-scrim {
    position: absolute;
    inset: 0;
    z-index: 30;
    background: var(--scrim-soft);
  }

  /**
   * 左树容器 —— ⚠️ **它自己不再滚动**（2026-10-19 改）。
   *
   * 现在滚动责任下放到两个子区（`smart-views` 不滚 / `groups-scroll` 滚 /
   * `ungrouped-zone` 滚）。要让子区各自滚，父容器必须是 `overflow: hidden`：
   * 否则父容器自己先滚，子区永远拿不到"被压缩"的约束 ⇒ `overflow-y: auto` 不触发。
   */
  .tnav {
    flex: 1;
    min-height: 0;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    /**
     * ⚠️ **焦点环的 gutter，不是装饰**（煊 2026-12-27：「焦点环太粗了，有些地方被截掉」）。
     *
     * `.tnav` 是 `overflow: hidden`，而树里的行是 shadcn `Button`（环 = 向外的
     * box-shadow）且 `w-full` 顶着容器边 ⇒ 环那 2px 整条落在裁剪区外。
     * `padding-inline` 给环留 4px 空地，负 `margin-inline` 把多出来的 8px 抵回去
     * ⇒ **内容位置一个像素不变**（CDP 实测所有行 rect 0 diff）。
     * 同 `PartnersSection` 滚动容器的 `px-1 -mx-1` 先例。
     */
    padding-inline: calc(var(--spacing) * 1);
    margin-inline: calc(var(--spacing) * -1);
  }

  /** 智能视图区：4 行固定，**永不滚** —— 它得一直在，用户随时能点过去 */
  .smart-views {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    align-items: stretch;
  }

  /**
   * 「已分组」区：**自然高度优先，剩余空间归未分组**（煊 2026-10-19 第二次调整）。
   *
   * ## 为什么不 `flex: 1`（上一版就是，错了）
   *
   * `flex: 1` 会让它**优先吃满剩余空间** ⇒ 分组少的时候中间一大片空白，
   * 而未分组被顶到底部。煊要的是相反的：**未分组撑开，分组去挤压未分组**。
   *
   * ## 现在的分工
   *
   * | | flex-grow | 作用 |
   * |---|---|---|
   * | 已分组 | **0** | 按内容自然高度，不抢空间 |
   * | 未分组 | **1** | 吃掉所有剩余空间（撑开） |
   *
   * 分组变多时：两者都 `flex-shrink: 1` ⇒ 一起被压，
   * 但未分组有 `min-height: 160px` 硬保护，压到 5 条就停住，
   * 剩下的全由这一块承担 ⇒ 它开始内部滚动。
   *
   * ⚠️ `min-height: 0` 不能省 —— flex 子项默认 `min-height: auto`，
   * 那会让它拒绝收缩到内容以下，`overflow-y: auto` 永远不触发。
   */
  .groups-scroll {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    /* ⚠️ 同上：它自己滚 ⇒ `overflow-x` 被算成 auto，它自己的边就是裁剪边。
       4px 内边距给环留地方，负外边距抵回去（行位置不变）。 */
    padding: calc(var(--spacing) * 1);
    margin: calc(var(--spacing) * -1);
  }

  /* ═══ 左树底部：新建列表 / 新建组 ═══
     学 MS To Do：钉在最下面，不随树滚动。
     ⚠️ 留白只归这一处（padding-top + margin-top），别在 `.tnav` 上再加 padBottom。 */
  /**
   * 底栏 = **独立功能区**（煊 2026-10-19）。
   *
   * ⚠️ 这里**不放**「新建列表 / 新建组」—— 它们属于各自区块，按钮在区块标题上。
   * 只放不属于任何一区的独立功能：废纸篓，将来还有别的。
   */
  .tfoot {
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

  /* ⚠️ 底栏按钮的样式已迁到模板里的 shadcn `Button` + `navItem` 类（2026-12-06，#1382）
     —— 原来这里是一段 `.tfoot-btn` 手搓样式，已删。 */

  /** 写库失败：占满整行，红字。**不许静默** —— 只在真出错时出现 */
  .tnew-err {
    flex: 1 0 100%;
    font-size: var(--fs-label);
    color: var(--danger);
    line-height: 1.4;
    padding: 2px 2px 0;
    word-break: break-word;
  }

  /* 输入态：就地展开，不弹窗、不跳页 */
  .tnew-in {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
  }

  /* ⚠️ 就地新建的输入框 / 确认按钮已换成 shadcn `Input` + `Button`
     （2026-12-06，#1382）—— 原来的 `.tnew-input` / `.tnew-ok` 已删。 */

  /**
   * 区块标题 —— ⭐ 现在它是**这一区的管理行**（煊 2026-10-19）：
   * 左边是区名，右边是「新建」按钮（分组 → 新建组，未分组 → 新建列表）。
   *
   * 判据：**标题管这一区，按钮就该长在标题上。**
   * 之前把按钮放底栏，用户看到的是"左栏底下的按钮"，认知对不上哪一区。
   */
  .tsec {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: var(--fs-label);
    color: var(--text-5);
    letter-spacing: 0.06em;
    padding: 10px 8px 5px;
  }

  /* ⚠️ 区块标题旁的「+」已换成 shadcn `Button size="icon-sm"`（2026-12-06，#1382）。
     保留一条判据：它**是功能入口不是装饰** —— 颜色不能跟标题一样淡，
     否则截图上几乎看不见（2026-10-19 实测）。现在走 `text-muted-foreground`
     + hover 变 `text-foreground`。 */

  /** 就地创建输入框（在区块里，左右跟列表行对齐） */
  .tnew-in.inset {
    padding: 2px 8px 6px;
  }

  /* ⚠️ 组行的展开箭头 / 条目行的盒模型都已换成 shadcn `Button` + `navItem`
     （2026-12-06，#1382）。原来的 `::after` 手画箭头已改成 lucide `ChevronRight`，
     原来 `.titem, .tgrp` 那段共享盒模型已删。

     ⭐ 保留一条判据：**整行可点**（2026-10-18 煊定）—— 箭头只是指示器，
     不是 17px 的小按钮（那种"点不到"的体验很差）。

     ⚠️ 编辑态的 `.titem.editing` / `.tgrp.editing` 仍留着 scoped —— 它是
     一次性尺寸，必须跟正常行**同高同对齐**（改名时整棵树不抖），
     这种 "切换态不能变尺寸" 的约束用 utility 反而更容易漏。 */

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
     选中靠背景 + 文字色表达就够了（现在由模板里的 `navOn` 那串 utility 负责）。 */

  /*
     ⚠️ 没有 `.tgrp.on` —— 点分组是**展开/收起**，不是「选中」（2026-10-18 煊定）。
     分组不需要"当前选中"的视觉，因为它不是一种视图了。
  */

  /* ═══════ 拖拽入组 / 拖出来变孤儿（2026-10-19）═══════ */

  /**
   * 组块 = 组行 + 它的子列表。
   *
   * ⚠️ 必须是 flex column + stretch —— 子项要撑满整行（跟 `.tree` 同一条坑：
   * 不是 flex 容器时 `width:100%` 里的 `flex:1` 会失效，点击区域缩成文字宽）。
   */
  .grow {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    border-radius: var(--r-sm);
  }

  /** 拖到这块上 ⇒ 整块高亮，告诉用户"松手就进这里" */
  .grow.drop-on {
    background: var(--brand-soft);
    outline: 1px dashed var(--brand-line);
    outline-offset: -1px;
  }

  /**
   * 「未分组」区 —— **拖出来的落点**。
   *
   * ⚠️ 它必须有高度才能接住拖放，但**没有未分组列表时不该占一大块空白**：
   * 给个最小高度（有内容时自然撑开）。
   */
  /**
   * 「未分组」区 —— 固定占 **5 条列表的高度**，内容多了自己滚（煊 2026-10-19）。
   *
   * ## 为什么固定 5 条
   *
   * 它是**拖拽的落点**（把列表拖出来变孤儿）。落点必须有稳定的、够大的面积 ——
   * 之前 `min-height: 32px`（一条）太小，之后又靠"拖拽时临时放大"打补丁，
   * 都是治标：**用户得先知道去哪拖**，区域本身就该一直那么大。
   *
   * ## 为什么不是 min-height
   *
   * 只给 min-height ⇒ 内容多了它会跟着长高，把上面「已分组」区挤走，
   * 而且永远不会触发滚动。要"占 5 条 + 溢出就滚"必须是**固定高度**。
   *
   * ⚠️ `min-height: 96px`（3 条）是保底：窗口极矮时允许被压缩，
   *    否则两块加起来超过可用高度就会溢出到面板外面。
   */
  .ungrouped-zone {
    /**
     * ⭐ **撑开占剩余空间**（煊 2026-10-19）。
     *
     * `flex: 1` 让它吃掉所有剩余 ⇒ 内容少的时候它自己就很大（不再是一片空白
     * 卡在中间），也天然贴合「未分组固定在最下面」的直觉。
     *
     * `flex-shrink: 1` 允许被分组挤压 —— 挤压时按下面的 `min-height` 兜底。
     */
    flex: 1 1 auto;
    /**
     * ⚠️ **被挤压的下限 = 5 条列表高**（煊："最多被挤压到 5 条 list 那么高"）。
     *
     * 5 × 32px（实测行高）= 160px。
     * 到这儿就不能再小 —— 再小就不是"一个能用的拖放区"了。
     * 分组还想再要空间 ⇒ 让 `groups-scroll` 自己滚（它有 `min-height: 0`）。
     *
     * ⚠️ 别改成 em/百分比 —— 行高是固定的 32px
     *    （`6px` padding + `18px` 内容 + `1px` 边框），用 px 才跟行严格对齐。
     *
     * ⚠️ 用 `min-height` 而不是 `height`：`height` 会**禁止它撑开**，
     *    那就回到"固定 160px + 中间空白"的老样子了。
     */
    min-height: 160px;
    overflow-y: auto;
    border-radius: var(--r-sm);
    display: flex;
    flex-direction: column;
    align-items: stretch;
    /* ⚠️ 同 `.groups-scroll`：这一块也会滚，不给内边距环就被裁。 */
    padding: calc(var(--spacing) * 1);
    margin: calc(var(--spacing) * -1);
  }

  /* 拖拽进行中：给未分组区一个可见边框（它现在够大了，不用再放大） */
  .tree.drag-active .ungrouped-zone {
    outline: 1px dashed var(--border);
    outline-offset: -1px;
  }

  .ungrouped-zone.drop-on {
    background: var(--brand-soft);
    outline: 1px dashed var(--brand-line);
    outline-offset: -1px;
  }

  /* ⚠️ 拖拽中变淡（opacity-45）已改成模板里的 utility —— 见 `draggingListId === l.id && "opacity-45"`。
     原来 `.titem.dragging` 已删。 */

  /* ═══════ 改名（双击 / 点 ✎）═══════ */

  /**
   * 编辑态那一行 —— **必须跟正常行同高同对齐**（2026-10-19 煊：双击后尺寸变了，别扭）。
   *
   * 实测差别（改之前）：
   * | | 高 | padding |
   * |---|---|---|
   * | 正常行 | 32px | `6px 8px` |
   * | 编辑态 | **24px** | **`3px 6px`** |
   *
   * 差 8px 高 + 左边少 2px ⇒ 一进输入框整棵树"抖一下"。
   *
   * ⚠️ 所以这里**照抄正常行的盒模型**（`padding: 6px 8px`、`gap: 8px`、`border: 1px`），
   *    只把 transparent 边框换成 accent 色 —— 尺寸一个像素都不许变。
   */
  .titem.editing,
  .tgrp.editing {
    width: 100%;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border-radius: var(--r-sm);
    border: 1px solid var(--brand-line);
    background: var(--sunken);
  }

  /* ⚠️ 改名输入框 / 标题编辑输入框已换成 shadcn `Input` + `renameInput` / `titleInput`
     （2026-12-06，#1382）—— 原来的 `.rename-input`（20 行）和 `.title-input`（26 行）已删。
     理由与逐条坑写在上面那两个常量里。

     ⭐ 三条判据保留（原来靠 CSS，现在靠 utility + 测试）：
     ① 改名框 **18px 高**，跟正常行内容区同高（改名时整棵树不抖）；
     ② 标题框 **文字位置跟静态标题完全重合**（`padding` + 负 `margin` 配套）；
     ③ 两者 **不叠 focus ring** —— 环由父级 `--brand-line` / `--primary` 边框表达。

     ⚠️ 上面 `renaming.focus` 那段注释里还用 `.rename-input` / `.title-input` 当**选择器名字**
        描述实测时序（`.focusin .rename-input` 等）。那只是**历史记录的写法**，
        代码里没有任何 `querySelector(".rename-input")` —— 全仓只有一处
        `document.querySelectorAll("[data-group-id]")`。选择器名字变了，机制没变。 */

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

  /* ⚠️ 选中时数字变主色 —— 已改成 `navOn` 里的 `text-primary`（整行文字变色）。 */

  /* ═══════ 内容区 ═══════ */
  /* ⚠️ 自己**不滚** —— 滚动下沉到 .cbody。
     否则看板的 `height:100%` 会算在一个"内容高度"上，列就撑不满。 */
  .content {
    /* ⚠️ 抽屉是 absolute —— 锚点必须是 .content，这样它只盖内容区、不盖左树 */
    position: relative;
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

  /**
   * 内容区标题。
   *
   * ⚠️ 有列表时它是 `<button>`（点它进编辑态），所以必须**重置按钮默认样式** ——
   * 否则会得到"居中 + 自带内边距 + 系统字体"的按钮，跟原来的标题长得不一样。
   *
   * ⚠️ `cursor: text` 不是 `pointer`：点下去是**变成输入框**，
   * 手感上更像"点文字开始编辑"，不像"点按钮执行动作"（跟抽屉标题一致）。
   */
  .ct {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text-1);
    font: inherit;
    font-size: 15px;
    font-weight: var(--fw-strong);
    text-align: left;
    border-radius: 4px;
  }

  /* ⚠️ 标题的「可点改名」入口已换成 shadcn `Button`（2026-12-06，#1382），
     原来 `button.ct` 那三条已删。`span.ct`（智能视图等不能改名的标题）仍在用上面那条。 */

  .cc {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ⚠️ 视图切换已换成 shadcn `ToggleGroup`（2026-12-06，#1382），
     原来 `.seg` / `.seg button` / `.btn` 已删。
     ⚠️ `.btn` 的两个使用者（重试 / 清空废纸篓）也一起换成了 `Button`。 */

  /* ═══════ 底部常驻输入框 ═══════
     ⚠️ 它**不在** .cbody 里（那个会滚）—— 固定在内容区底部，
     滚列表时输入框不动。

     ⭐ **跟聊天输入框一个形状**（2026-12-06 煊定，推翻 2026-10-18 那版）：
        圆角框 + 四边 border，**不再是一条分隔线 + 无框**。
        判据：同一个 app 里「输入 + 提交」不该有两套长相。
        （壳在 markup 里，是 shadcn `InputGroup.Root` + `.composer-shell`；
          焦点环规则在 `app.css`，聊天 / 待办 / 笔记 三处共用一份。）

        ## 为什么 `.compose` 自己没有 `border-top` 了

        聊天那边早就走过这一遗（issue 297 原话：「原来这里是**一体式页脚条**：
        `border-top` 一条横线贯穿整个面板，输入框跟面板糊在一起，看不出
        '这是个可以打字的地方'」）。待办面板这次跟着拆墙：
        ⇒ `.compose` 只负责上下留白，**框在壳里**，输入框成为悬在面板底部的盒子。
        留分隔线再加框 = 两条视觉边界夹一个框（“三道横线”），比现在更乱。

     ⭐ 间距对齐（2026-10-18 煊指出「看板下方跟输入框没有空隙」）：
        - `margin-top: 12px` ⇒ 上方内容（含看板那三个**有实底的列**）跟输入区域之间留出呼吸
        - `padding-top: 12px` ⇒ 留白到输入框（原来是到分隔线）
        - `padding-bottom: 16px` ⇒ 输入框到面板边缘
        看板列是带背景/边框/圆角的实体块，直接贴上来会显得"挤死"；
        列表行是透明的，多这 12px 也不难看 —— 所以统一加，不按视图分。 */
  .compose {
    flex: 0 0 auto;
    margin-top: 12px;
    padding: 12px 18px 16px;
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

  /* 输入框本体与圆按钮的样式**搬到 `MarkdownInput.svelte`** 了 ——
     原来这里靠注释「照抄 ChatPane 的 .round / .round.send」同步，
     现在只有一份。`.compose` 只管外壳 padding 与分隔线。 */

  /* ═══════ 列表视图 ═══════ */
  .grp {
    padding: 0 18px;
    margin-top: 12px;
  }

  /*
    列表视图的**分组头** —— 一整行可点（2026-12-06 起可折叠：已完成 / 已取消）。

    ⚠️⚠️ 这两条 `:global()` **不能省**，而且不是风格问题：
        `grp-h` 这个 class 是**传给 `Button` 组件**的，Svelte 编译器在模板里
        看不到它最终落在哪个元素上 ⇒ **不给它挂 scoped hash** ⇒
        整段 CSS 静默失效，还会报一句 `Unused CSS selector`。
        实测现象：字号 14px、字距 normal、内边距 0 10px、display inline-flex
        —— 「编译过、typecheck 绿、折叠也好用」，只有量 computedStyle 才看得出来。
        仓库里 `HubView.svelte` 的 `.add-btn` 踩过一模一样的坑（#790），
        它那句注释就是这条的出处。

    ⚠️ 主体视觉（字号 / 字距 / 下边距 / 灰色）**一个字没改** —— 换 Button 之前
       就是这几行。改的只有三件「变成可点」必需的东西：指针、圆角（hover 底色要它）、
       过渡（否则鼠标划过去是硬切）。

    ⚠️ `display: flex` 也别删：它同时是 `.ln`（那条延伸线）的容器。
       Button base 是 `inline-flex`，这里覆盖成 `flex` 让它占满一行。
  */
  .grp :global(.grp-h) {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-meta);
    color: var(--text-4);
    letter-spacing: 0.04em;
    padding: 0 2px 7px;
    cursor: pointer;
    border-radius: var(--r-item);
    transition: background-color 120ms ease, color 120ms ease;
  }

  /*
    hover 才有底色 —— 平时不要底色（否则「展开的组」会比「收起的组」多一层灰，
    看上去像两组不同级别）。

    ⚠️ 特异性比 utility 高（.grp + scope 属性 + :global(.grp-h:hover)），
       所以 `ghost` variant 的 `aria-expanded:bg-muted` 在 hover 时被它盖住；
       不 hover 时那条由模板里的 `aria-expanded:bg-transparent` 抵消。
  */
  .grp :global(.grp-h:hover) {
    background: var(--sunken);
    color: var(--text-3);
  }

  .grp :global(.grp-h .ln) {
    flex: 1;
    height: 1px;
    background: var(--border-soft);
  }

  .row {
    position: relative; /* ⭐ 星标绝对定位的锚点（见 .row-star） */
    display: flex;
    align-items: flex-start;
    gap: 11px;
    padding: 11px 12px;
    border-radius: var(--r-item);
    border: 1px solid transparent;
    cursor: pointer; /* 点整行 = 打开详情（v13） */
    /* ⚠️ #1793 nested-interactive：行本身不吃指针事件 —— 点击落到那颗盖满行的 overlay Button；
       `.ck` / 星标各自 pointer-events:auto 收回。`.row:hover` 仍生效（hover 的是后代） */
    pointer-events: none;
  }

  /* 当前打开的那一行 —— 抽屉关掉回来还能认出"刚才看的是这条" */
  .row.cur {
    background: var(--sunken);
    border-color: var(--border);
  }

  /* ⚠️ 焦点环不画在 `.row` 自己身上（它已不可聚焦）—— 改由盖满行的 Button 的
     `focus-visible:ring-ring`（`ring-inset`）提供。 */

  .row:hover {
    background: var(--accent);
    border-color: var(--border);
  }

  /**
   * ⭐ 勾选圈：**看得见的圆环 17×17、能点的命中区 24×24**（#1793）。
   *
   * 命中区 24 是 WCAG 2.5.8 的底线（原 17 被 axe 判 target-size）；
   * 圆环画在 `::after` 上、`inset: 3.5px` ⇒ 视觉仍然是 17×17、位置不动，
   * 用负 margin 把那圈空白抵回去（`.row` 的 gap / 对齐保持改前原样）。
   * ⚠️ 圆环颜色从 `--border-hi`（浅 1.73:1 / 深 1.69:1）换成 `--text-3`
   *    （`--pane` 上 5.01 / 5.73）—— WCAG 1.4.11 非文本对比要 3:1。
   */
  .ck {
    position: relative; /* ⭐ .ck.doing::before / 圆环 ::after 的 absolute 锚点 */
    isolation: isolate; /* ⭐ 圈住层叠上下文 —— ::after 靠 z-index:-1 退到文字后面，
                           还得待在行底色前面（不然 .row:hover 的底色把圆环盖了） */
    pointer-events: auto; /* ⚠️ .row 是 none（#1793 nested-interactive），圈自己收回 */
    width: 24px;
    height: 24px;
    flex: 0 0 24px;
    /* 负 margin = 把 24 里多出来的 3.5px（左右）/ 2.5px（上）抵回去，
       圆环落点与改前 17×17 那版逐像素相同。 */
    margin: -2.5px -3.5px 0;
    display: grid;
    place-items: center;
    font-size: 10px;
    color: transparent;
    cursor: pointer;
    padding: 0;
    border: 0;
    background: transparent;
  }

  .ck::after {
    content: "";
    position: absolute;
    inset: 3.5px;
    z-index: -1; /* ⚠️ 必须退到文字后面 —— 否则实心圆（done）把 ✓ 盖住（实测） */
    border-radius: 50%;
    border: 1.5px solid var(--text-3);
    background: transparent;
  }

  .ck.done {
    color: var(--pane);
  }

  .ck.done::after {
    background: var(--ok);
    border-color: var(--ok);
  }

  /**
   * ⭐ 进行中 = 一圈「有缺口的琥珀色弧」在慢转（v12）。
   *
   * ⚠️ **静态差异才是主信号**，旋转只负责「它还活着」：
   *   reduced-motion 用户 / 静态截图 / 一屏十几行 —— 这三种情况动画都不起作用，
   *   所以颜色（灰→琥珀）和形状（整圈→留缺口）必须**自己就能表达状态**。
   *
   * ⚠️ 弧宽 2px，比待办的 1.5px 粗一点：17px 的小圆圈上 1.5px 的琥珀
   *    只有 ~20 个 CSS 像素可见弧，眯一眼认不出来（实测）。
   */
  .ck.doing::after {
    border-color: transparent;
  }

  .ck.doing::before {
    content: "";
    position: absolute;
    inset: 1.5px; /* = 3.5 - 2：跟改前（17 圈外扩 2px）同尺寸 21×21 */
    border-radius: 50%;
    border: 2px solid var(--border);
    border-top-color: var(--primary);
    border-right-color: var(--primary);
    animation: ck-spin 2.4s linear infinite;
  }

  /**
   * ⚠️ 2.4s 不是 0.7s：快转 = 「加载中，等我」；慢转 = 「还在做，不用等」。
   *    列表里可能有五条同时在做，五个快转圈会让人以为整页卡死了。
   */
  @keyframes ck-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ck.doing::before {
      animation: none;
    }
  }

  /**
   * ⭐ 已取消（v12 补的样式）。
   *
   * ⚠️ 之前 cancelled **完全没有 CSS** —— 渲染出来跟「待办」一模一样
   *    （模板只给了 class:done / class:doing），只有分组标题不同。
   *    这是照代码看出来的存量 bug，不是新引入的。
   *
   * ⚠️ 交互本身**搁置**（issue #19）：cancelled 不是能直接设置的状态，
   *    它是一条发给 agent 的消息，真正改状态的是收到通知的 agent 自己。
   *    所以这里只给样式，不给入口。
   */
  .ck.cancelled {
    color: var(--text-5);
  }

  .ck.cancelled::after {
    background: var(--sunken);
    border-color: var(--border);
  }

  /**
   * ⭐ 勾选圈的 hover 反馈（#14）。
   *
   * 起因：`.ck` 原来只有「状态」样式，一个 `:hover` 都没有 ——
   * 空心圈 + `cursor: pointer`，鼠标移上去**视觉零变化**，看不出这是个能点的按钮
   * （煊 2026-10-19 体验时提的）。
   *
   * ⚠️ **四态各有各的视觉身份，hover 不能把它们抹平**：
   *
   *   pending    空心圈            → 边框转 `--primary` + 淡琥珀底 `--brand-soft`（"这个圈能点"）
   *   done       `--ok` 实心填充   → **只加外圈微光，不改填充**
   *                                 （改填充色 = 跟"完成"这个语义混掉，
   *                                   而 hover 只该说"可点"，不该说"状态变了"）
   *   doing      主边框 transparent、弧在 `::before` 上 → **不动**
   *                                 （弧已经在动，再叠一根琥珀实线边框 = 两条边打架；
   *                                   而且它本身就在"活着"，不需要额外证明）
   *   cancelled  `--sunken` 底、很淡 → **只提边框色，不换底色**
   *                                 （琥珀底会被误读成"进行中"）
   *
   * ⚠️ **用 `:not()` 精确限定，不靠规则先后顺序**。
   *    靠顺序的那种写法（`.ck:hover` 写在 `.ck.done` 前面）改一行就悄悄失效，
   *    而且失效时**不报错**，只有肉眼才看得出来 —— 这类静默失效最难查。
   */
  .ck:not(.done):not(.doing):not(.cancelled):hover::after {
    border-color: var(--primary);
    background: var(--brand-soft);
  }

  .ck.done:hover::after {
    box-shadow: 0 0 0 2px var(--brand-hi);
  }

  .ck.doing:hover::after {
    border-color: transparent;
  }

  .ck.cancelled:hover::after {
    border-color: var(--primary);
  }

  .rx {
    flex: 1;
    min-width: 0;
  }

  /**
   * ⭐ 标题行：**标题 + 「待审批」chip 同一行**（煊 2026-12-06 拍板，从元信息行挪上来）。
   *
   * 理由（煊的原话）：「放到右下角以后会跟截止日期的时间撞车」。
   * 实测成立：chip 和日期原来都挤在 `.meta-tail` 右端，日期长度一变
   * （`今天` / `3 天后` / `2026-12-31`）chip 就得跟着让位；窄列里更是抢同一块地方。
   * 挪到标题后面，两者互不相干了。
   *
   * ⚠️ `align-items: baseline` 不是 center：标题可能换行成两行，
   *    center 会让 chip 掉到两行之间的垂直位置，看着像浮在外面。
   * ⚠️ `.rt` 用 `flex: 0 1 auto`（不是 `flex: 1`）—— 设成 1 会把 chip 推到行最右，
   *    那就等于原样搬回右边了。要让标题**按内容宽度**，chip 紧跟其后。
   *
   * ⚠️ 右边留出星标的位置 —— 否则长标题会跑到星星底下（星标是绝对定位的）。
   *    30px = row 自身 padding 12 + 这里 30 = 文字收在距行右 42；
   *    ★ 按钮盒左边缘也在 42（border 1 + right 19 + size 22），
   *    ★ **墨迹**左边界实测在距行右 37 → **净空 5px**（191px 窄列实测 4.7~5.2）。
   *    ⚠️ 这个 padding 从 `.rt` 挪到**这一层**：chip 也住在标题行里、也要让开星标。
   *
   *    ⚠️ 这里原先是 12px（距行右 24），当时换的是另一个对齐：
   *       「文字右边缘 = 日期右边缘 = ★ 墨迹右边缘」三者一条竖线。
   *       那个对齐只在宽窗口成立 —— 看板卡片进窄列只有 ~191px 宽，
   *       长标题直接压到星星下面（同会话 A/B：12px 时 9 张卡 **4 张压字**，
   *       最坏重叠 9.4px；30px 时 0 张）。2026-12-06 煊拍板：**让位，不对齐**。
   *    现在的契约是「文字右边缘 = 日期右边缘」（两者同值同改，仍然齐）；
   *    代价是它们不再跟 ★ 墨迹共线 —— 星标是绝对定位的浮层，本来就不该参与正文对齐。
   *    ⚠️ .rm 必须跟这里同值，否则日期和标题又差一截（历史上差过 24px）。
   */
  .rt-line {
    display: flex;
    align-items: baseline;
    /* 走 token（--sp-2 = 8px）：原来写死 6px，`check:tokens` 判为新增欠债（基线 46 → 实际 47）。
       实测：标题右边缘 758.6 → chip 左边缘 766.6，缝 8px；chip 顶 686 / 标题顶 682，
       仍是同一行（chip 比标题矮，基线对齐后自然低几像素）。 */
    gap: var(--sp-2);
    padding-right: 30px;
  }

  .rt {
    flex: 0 1 auto;
    min-width: 0;
    font-size: var(--fs-body);
    color: var(--text-1);
    line-height: 1.5;
    /* ⚠️ 右边让位的 30px 已挪到 `.rt-line` —— chip 也在标题行里，同样得让开星标。 */
  }

  /*
   * ⭐ done 的**淡**和**划线**是两件事（煊 2026-12-06 拍板）：
   *
   * | 状态 | 淡（--text-3） | 划线 |
   * |---|---|---|
   * | done + approvedAt | ✅ | ✅ 审批通过才划 |
   * | done 无 approvedAt | ✅ | ❌ 待验收，不划 |
   *
   * ⚠️ 而一条划线曾经挂在 `.rt.done` 上，等于“做完了”和“做完了且验收”
   *    长得一模一样 —— 那正是这条规则要修的东西。
   *
   * ⚠️ 「淡」的档位 2026-12-27 从 `--text-4` 抬到 `--text-3`（#1793）：
   *    浅色 3.25:1 / 深 3.48:1 低于 AA 4.5；`--text-3` 是 5.01 / 5.73，仍弱于正文（`--text-1`）。
   */
  .rt.done {
    color: var(--text-3);
  }

  .rt.done.approved {
    text-decoration: line-through;
  }

  /* 取消：划线说「不用做了」，靠分组标题 / 圈里的「–」跟「完成」区分。
     ⚠️ 原来是 `--text-5`（浅 2.24:1 / 深 2.20:1，远低于 AA）⇒ 2026-12-27 同样抬到 `--text-3`（#1793）。 */
  .rt.cancelled {
    color: var(--text-3);
    text-decoration: line-through;
  }

  /**
   * ⭐ 元信息行（v12）：左 `[归属标记] [标签…]` … 右 `[截止日期]`。
   *
   * ⚠️ **`flex-wrap` 不能放这里！** 放这里的话日期会被一起挤到第二行 ——
   *    那日期就不在右边了（这一行的全部意义就是"日期钉在右边"）。
   *    换行只发生在 `.meta-lead` 内部。
   *
   * ⚠️ `align-items: flex-start` 不是 center：标签换行后行高变大，
   *    center 会让日期掉到垂直中间，看起来像"浮着"。
   */
  .rm {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-top: 5px;
    /* ⚠️ 跟 `.rt-line` 保持一致（30px，理由见那段）—— 否则日期和标题文字不在同一条竖线上，
       「日期右对齐」实际上没和任何东西对齐，看着像浮在外面（实测差过 24px） */
    padding-right: 30px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /**
   * ⭐ 标签区：**单行，水平超出就渐隐**（v12 修订，煊 2026-10-21）。
   *
   * ## ⚠️ 为什么不用 `text-overflow: ellipsis`
   *
   * `text-overflow` 只对**单个文本块的一行**生效。这里是**多个独立的 tag 元素**
   * 组成的 flex 列表 —— 规范上就不适用（不是我们没实现对）。
   *
   * 要真显示 "…" 只有两条路：
   *   ① 把 tags 改成一段纯文本 ⇒ 丢掉 pill 的形状（标签就不像"标签"了）
   *   ② 用 JS 量 `scrollWidth > clientWidth` ⇒ 给一个边缘情况加机制
   *
   * 所以这里选**渐隐**：纯 CSS、零 JS、**且没有假信息** ——
   * 没溢出时遮罩落在空白上，看不见；溢出时自然"淡出一个缺口"。
   * （如果坚持要 "…"，见稿里 §6 的取舍说明。）
   *
   * ⚠️ `min-width: 0` 不能省 —— 否则 flex 子项拒绝收缩，`overflow` 永远不触发。
   */
  .meta-lead {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-wrap: nowrap; /* ⭐ 不换行（换了行高会变，"一条待办多高"就不可控了） */
    align-items: center;
    gap: 6px;
    overflow: hidden;
    /* ⚠️ 用 currentColor 而不是色值字面量：mask 只看 alpha，不看色相；
       而 .meta-lead 的 color 是不透明的（--text-4），所以 alpha 恒为 1。
       换成写死的纯黑色字面量会被 check:tokens 拦（而且没必要）。 */
    -webkit-mask-image: linear-gradient(to right, currentColor calc(100% - 26px), transparent);
    mask-image: linear-gradient(to right, currentColor calc(100% - 26px), transparent);
  }

  .meta-tail {
    flex: 0 0 auto; /* ⭐ 日期不参与换行、不被挤 */
    /* ⚠️ margin-left:auto 是**第二道保险**：不能只靠 .meta-lead 的 flex:1 撑开。
       万一将来给 lead 加了 max-width（或内容少到没撑满），日期就会浮在中间 ——
       实测过：lead 被压窄后日期偏左 228px。auto 让它「永远」贴右。 */
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
    padding-top: 1px;
    font-variant-numeric: tabular-nums; /* 数字等宽才好扫 */
  }

  /**
   * ⭐ `#作者` `@归属`（v12，纯文本零装饰）。
   *
   * 符号本身就是语义：`#` = 这是谁的 · `@` = 派给谁。
   * 不画 pill、不上图标、不分配颜色 —— 灰度 / 色弱 / 打印 全都一样。
   */
  .mk {
    display: inline-flex;
    align-items: center;
    flex: 0 0 auto; /* 同 .tag：作者/归属标记绝不能被压窄（那是每行都有语义的信息） */
    font-size: var(--fs-label);
    white-space: nowrap;
    line-height: 1.5;
  }

  .mk .sig {
    opacity: 0.55;
    margin-right: 0.5px;
    font-weight: var(--fw-medium);
  }

  /* 作者：灰。「谁记的」是追溯信息，不用喊。 */
  .mk.author {
    color: var(--text-4);
  }

  /* 归属：默认灰；⚠️ 只有「我」用蓝 —— 一屏里唯一的高亮 = 这条要我现在动手 */
  .mk.assignee {
    color: var(--text-2);
  }

  .mk.assignee.me {
    color: var(--info);
    font-weight: var(--fw-medium);
  }

  /**
   * 标签（v12）。
   *
   * ⚠️ **永不加 `#` 前缀** —— `#` 被作者占了（`#煊`），加了就分不清
   *    哪个是作者、哪个是标签。两者靠**形状**区分：标记是纯文字，标签有底色块。
   */
  /* ⚠️ 标签徽标已换成 shadcn `Badge variant="secondary"` + `tagChip`（2026-12-06，#1382）。
     原来的 scoped `.tag`（19 行）已删。

     ⭐ 三条判据保留（原来靠 CSS，现在改写在上面的 `tagChip` 注释和测试里）：
     ① **不许被压缩** —— 否则 flex 会把每个 tag 一起压窄，变成"每个 tag 各自省略号"，
        那是十个小残缺，不是"末尾渐隐"。整体溢出交给 `.meta-lead` 的 mask。
     ② `max-width: 190px` —— 单个超长标签不许吃掉整行元信息。
     ③ **标签有底色块、标记（`#` / `@`）是纯文字** —— 两者靠形状区分，不靠前缀。
        所以这个 badge **必须带底色**，不能退化成纯文字。 */


  /**
   * ⭐ 行尾的打星按钮（2026-10-21 补的**写入口**）。   *
   * ⚠️ 2026-12-06（#1382）：已换成 shadcn `Button variant="ghost" size="icon-xs"` + lucide `Star`。
   * 下面两条几何约束**都是真坑，已搬进模板的 utility，不许丢**：
   *
   * ① **绝对定位**（`absolute right-[19px] top-[10px] size-[22px]`）——
   *    它是 flex 兄弟的话 `.rx` 会永远短 33px，右对齐的日期就贴不到内容右边缘，
   *    看着像“浮着没对齐”（实测差 44px）。
   * ② **19px 不是随手写的**：★ 是 13px 字形居中在 22px 按钮里（左右各 4.5px），
   *    要让**字形右边缘**落在距容器右 24px 那条线上（= 日期的右边缘），
   *    按钮右边缘就得是 24 - 4.5 ≈ 19px。差一个像素都会看出来“没对齐”。
   *
   * ⚠️ 卡片的那个（`.card-star`）一起换了。它的判据不同：**不 hover 才显** ——
   *    卡片本来就小，少一个入口就少一个可点的地方，所以常驻（`opacity-50`）。
   */

  /* ⚠️ .asg / .by / .doing-tag 已在 v12 删掉（被 #/@ 标记取代）。
     留着就是死 CSS —— 下一个人会以为还有人在用。 */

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
    background: var(--primary);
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

  /*
   * ⚠️ 2026-12-06（#1382）：这一段（`.card` / `.col-empty` / `.empty*` / `.err*` /
   * `.loading` / `.ctx-*`）全部搬进模板的 shadcn 组件 + utility 了，**一条 scoped
   * CSS 都没留**。
   *
   * 去哪了：
   * - `.card` → shadcn `Card`（`size="sm"`）；`ct2` / `cm` / `sp` → 卡片里的 utility
   * - `.col-empty` → 空列那条 `border-dashed` utility
   * - `.empty*` → `emptyBox` / `emptyTitle` / `emptyBody`（script 里，三处空态共用一份）
   * - `.err*` → 按仓里既有的 `border-destructive/40 bg-destructive/5` 那套
   * - `.loading` → 一行 `py-10 text-center text-xs`
   * - `.ctx-*` → shadcn `ContextMenu`（bits-ui 自己管定位 / 遮罩 / Esc / 键盘），
   *   不再手搓 `position:fixed` + backdrop
   *
   * 删的理由不只是「搬走了」：**无层 CSS 永远赢 `@layer utilities`**，留着它们
   * 等于让新写的 utility 静默失效（不报错、不警告、看着像没生效）。
   */

  /* ═══════ 废纸篓视图（v7：桶 = 可折叠块） ═══════ */

  .trash-buckets {
    display: flex;
    flex-direction: column;
    /* spacing-exempt: 横向 18px 对齐列表视图 .grp / 看板 .board 的既有内缩（旧债，不在 --sp 阶梯上） */
    padding: var(--sp-1) 18px var(--sp-5);
  }

  .tgrp {
    margin-top: var(--sp-3);
  }

  /* 桶头：左半（可点展开）+ 右半（恢复按钮）。
     ⚠️ 不能再像列表视图的 `.grp-h` 那样整行一个 Button —— 桶头还要并排一颗「恢复」，
        Button 里套 Button 是无效 HTML。外层 flex 把两颗拼回一行。 */
  .tgrp-h {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  /*
    桶头左半 —— 视觉上跟列表视图的 `.grp-h` 是同一套（字号/字距/灰色/圆角）。
    ⚠️ `:global()` 不能省：`tgrp-toggle` 是传给 `Button` 的 class，Svelte 编译器
       在模板里看不到它落在哪个元素 ⇒ 不给它挂 scoped hash ⇒ 整段静默失效
       （同 `.grp :global(.grp-h)` 那条：只有量 computedStyle 才看得出来）。
  */
  .tgrp :global(.tgrp-toggle) {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-meta);
    color: var(--text-4);
    letter-spacing: 0.04em;
    padding: var(--sp-1) var(--sp-2);
    border-radius: var(--r-item);
    transition: background-color 120ms ease, color 120ms ease;
  }

  .tgrp :global(.tgrp-toggle:hover) {
    background: var(--sunken);
    color: var(--text-3);
  }

  .tgrp :global(.tgrp-toggle .ln) {
    flex: 1;
    height: 1px;
    background: var(--border-soft);
  }

  .tgrp :global(.tgrp-toggle .ic) {
    display: grid;
    place-items: center;
    color: var(--text-5);
  }

  .tgrp :global(.tgrp-toggle .lab) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tgrp :global(.tgrp-toggle .n) {
    font-size: var(--fs-label);
    color: var(--text-5);
    white-space: nowrap;
  }

  .ric {
    display: grid;
    place-items: center;
  }

  /* 桶里的条目 —— **只读**（没有 hover 底色、不点开抽屉）：它们跟着桶走。 */
  .trow {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-1) var(--sp-2) var(--sp-4);
    border-radius: var(--r-sm);
  }

  .trow .dot {
    flex: none;
  }

  .trow .tnm {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-3);
    font-size: var(--fs-name);
  }

  .trow .tn {
    font-size: var(--fs-label);
    color: var(--text-5);
    white-space: nowrap;
  }

  /* ⚠️ 旧的 `.trash-list` / `.trash-row` 已删（v7 桶视图）——
     恢复按钮仍用 shadcn `Button variant="outline" size="sm"`。 */

  /* ═══════ 拖拽 ghost（跟随鼠标）═══════ */

  /**
   * ⚠️ `pointer-events: none` 是关键（见模板里的说明）。
   * `translate(-50%, -50%)` + 往右下偏一点，让卡片不正好压住光标。
   */
  .drag-ghost {
    position: fixed;
    z-index: 2000;
    pointer-events: none;
    display: flex;
    align-items: center;
    gap: 6px;
    max-width: 200px;
    padding: 5px 10px;
    border: 1px solid var(--brand-line);
    border-radius: var(--r-sm);
    background: var(--sunken);
    box-shadow: var(--shadow-card);
    color: var(--text-1);
    font-size: var(--fs-meta);
    opacity: 0.95;
    transform: translate(8px, 8px);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .drag-ghost .ic {
    display: grid;
    place-items: center;
    color: var(--text-3);
  }

  .drag-ghost :global(svg) {
    width: 14px;
    height: 14px;
  }

  .drag-ghost .nm {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /**
   * ⚠️ 列表行常驻 `user-select: none`（不是拖着的时候才加）。
   * 拖动时浏览器会启动"选择文字"，那会打断 pointer 事件流 ——
   * 事后补 `userSelect` 已经晚了（事件已经断过）。
   *
   * ⭐ 2026-12-06（#1382）：左树条目已换成 shadcn `Button`，它 base 里自带
   * `select-none` ⇒ 这条手写规则可以删了。**判据不变**：这个属性必须常驻。
   */

  /* ═══════ 拖拽结果提示（拖拽是盲操作，必须告诉用户成没成）═══════ */

  .drag-toast {
    position: fixed;
    left: 50%;
    bottom: 28px;
    transform: translateX(-50%);
    z-index: 2001;
    /* ⚠️ 它只是提示，不该挡住任何交互 */
    pointer-events: none;
    padding: 7px 16px;
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--sunken);
    box-shadow: var(--shadow-card);
    color: var(--text-1);
    font-size: var(--fs-meta);
    white-space: nowrap;
    /* 带撤销时右边要排一颗按钮 */
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  /**
   * ⚠️ 带撤销的 toast **必须能点** —— 上面那条 `pointer-events: none` 是为了
   *    纯提示不挡交互，而撤销按钮恰恰相反。只在有按钮时放开，别把整条提示
   *    变成一堵挡住底下内容的墙。
   */
  .drag-toast.has-undo {
    pointer-events: auto;
    padding-right: var(--sp-2);
  }

  .drag-toast .toast-undo {
    height: auto;
    padding: 0 var(--sp-2);
    font-size: var(--fs-meta);
    font-weight: 600;
    color: var(--primary);
  }

  /* 撤销按钮的 hover 不能跟着 `ghost` 变灰字 —— 它是一个"可点的动作" */
  .drag-toast .toast-undo:hover {
    color: var(--primary);
    background: var(--muted);
  }

  .drag-ghost .to {
    color: var(--text-5);
  }

  .drag-ghost .tg {
    color: var(--primary);
  }

  /** 没命中任何组：明确显示"松手不会生效"，别让用户以为成了 */
  .drag-ghost .tg.none {
    color: var(--text-5);
  }



  /** 「未分组」空态提示：浅色小字，说清这块地是干嘛的 */
  .zone-hint {
    padding: 6px 8px 10px;
    color: var(--text-5);
    font-size: var(--fs-label);
    user-select: none;
  }
</style>
