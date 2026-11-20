<script lang="ts">
  /**
   * 设置 · 第四节「伙伴」—— **列表 + 详情双栏，新建走右栏内联**。
   *
   * 设计稿：`docs/design/feature/settings/v5-partners-section.html`（v5 · 2026-11-12）
   * ⚠️ 编号是 **v5** —— 写稿时取的 v3，合并时发现跟 t1 的「平台工具」撞号（两个 v3），
   *    他的先合进 main ⇒ 我让位改 v5。判据：**并行取号要么先沟通，要么让一步。**
   * 范围与判据：issue #410 第 3 节
   *
   * ## 这一版改了什么（为什么不是微调）
   *
   * 上一版是**老 CSS 体系**：暖橙实心主按钮、裸列表、1056 行 scoped CSS、21 个裸元素。
   * 而 t3 重做过的账户 / 外观是 **shadcn + card + ring** 那一套。
   * 同一屏里两套视觉语汇，摆在一起看就知道哪块没改造。
   *
   * | | 账户 / 外观 | 伙伴（这一版之前） |
   * |---|---|---|
   * | token | shadcn 中性灰 | 老 token（`--accent` 暖橙 / `--pane`） |
   * | 内容块 | 每块一张 card | 裸列表 |
   * | 主按钮 | `--primary` | 暖橙实心 |
   * | scoped CSS | 0 行 | **1056 行** |
   *
   * ## 四块（对应稿子的四个判据）
   *
   * ① **双栏 = 两张卡**（列表卡 + 详情卡，gap 16）。不是「一张大卡切两半」——
   *    账户三张竖排、外观两张竖排、伙伴两张横排，是同一句法。
   *
   * ② **列表卡内部不套 `--card-spacing`**。列表卡 `py-0`，只有头部那一条带内边距，
   *    行自己 padding 贴边。否则每行缩在中间 ⇒ 看像「卡片里塞了一堆小卡片」。
   *
   * ③ **选中态用底色不用竖条**。v4 稿（老 token）定的「左侧 2px `--accent` 竖条」
   *    在 shadcn 里失效：老 `--accent` 是暖橙品牌色，新 `--accent` 是中性灰，
   *    竖条画出来跟背景一个色。改用跟 `Sidebar.MenuButton` 一致的 `bg-muted` + `font-medium`。
   *
   * ④ **新建走右栏内联**。上一版点「+ 新建」是**整页**换成「入职申请表」
   *    （表格线 + 编号 + 暖橙工牌 + 「提交申请」）。问题不是丑，是它不在这个语汇里：
   *    表格线是纸质表单的比喻，整页切换丢掉左边的上下文，「提交申请」是角色扮演措辞。
   *    ⇒ 右栏本来就有个空态，点新建就让它变成表单；建完右栏直接显示新伙伴。
   *
   * ## 保留的业务逻辑（一行没动语义）
   *
   * · id 校验（大小写 / 中文 / 空格 / 字符 / 保留字 / 长度 / 重名）
   * · 昵称必填 + 就地改（只有昵称能改，`id` 和 `personality` 创建后不可改）
   * · 评价 = **标准 Tag Input**（Enter / 逗号加，Backspace 删最后，点 × 删，粘贴拆分）
   * · 删除 = 输入 id 才能确认（移进回收站，可找回）
   * · 创建前二次确认
   * · 列表三态分开（载入中 / 读失败 / 一个都没有）+ 搜索无结果第四态
   *
   * ## ⚠️ 窄屏：容器查询用 JS 量，不用 CSS
   *
   * 判据是「**这个面板自己多宽**」而不是「窗口多宽」（设置面板宽度 ≠ 窗口宽度）。
   * 但两屏切换要跟「右栏显示详情 / 表单 / 空态」组合，用 CSS 类表达是 2×3 六种组合，
   * 容易写错 ⇒ 用 ResizeObserver 量到一个 `narrow` 布尔，模板里直接判。
   *
   * ⚠️ **不用 `position: absolute` 覆盖层**（v3 稿踩过，见 #373）：
   *    覆盖层要一个 `position: relative` 的祖先，而那个祖先同时挂 `container-type`
   *    ⇒ 容器查询查不到自己 ⇒ 包含块跑到整个窗口。两屏切换只切 `display`，没这回事。
   *
   * ## 组件纪律
   *
   * 零 scoped CSS · 全 shadcn + Tailwind · 文案全走 `t()`。
   * 裸元素（`<button>` / `<input>` / `<textarea>` / `<select>`）会被 `check:tokens` 拦（基线制）
   * ⇒ 列表行 / 图标钮一律用 `Button`，chips 里的文字入口用 `Input` 压扁。
   */
  import { ipc } from "$lib/ipc";
  // ⭐ 头像规则**共用**主界面那一份 —— 不要两边各写一遍
  //    （「取一个能认出这个人的最短前缀」：中文一个字，拉丁两个）
  import { avatarOf } from "$lib/workbench/model";
  import { filterAndSortAgents, resolveSelected } from "./partners-logic";
  import { t } from "$lib/i18n/index.svelte";
  import type { DiscoveredAgent, Personality } from "$lib/ipc/contract";

  import * as Card from "$lib/components/ui/card/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Plus, X, ChevronLeft, Pencil, User } from "@lucide/svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import AgentName from "$lib/components/AgentName.svelte";
  import AvatarPickerDialog from "./AvatarPickerDialog.svelte";

  /**
   * ⭐ **列表的唯一事实源在 workbench store 里**，本组件不发 `listAgents`。
   *
   * ## ⚠️ 2026-10-25 修的 bug
   *
   * 原来这里自己 `ipc.call("listAgents")` 拿一份 —— 于是**一个值有两个事实源**：
   * 创建完只刷新了这里的列表，**左栏（Sidebar）还是旧的**，用户看到「创建成功但
   * 主界面没这个人」。
   *
   * ⇒ 现在读 `wb.profiles`，创建完调 `wb.loadAgents()` 刷新**同一份**。
   */
  let { wb }: { wb: ReturnType<typeof import("$lib/workbench/store.svelte").createWorkbenchStore> } =
    $props();

  /* ══════════ 个性底色：4 个对立轴 ══════════
     ⚠️ 「不选」是有意义的选项（= 没有先验设定，全靠 SELF 长），**不是漏填**。
     所以每轴是三态（左 / 不预设 / 右），不是 radio。 */

  type AxisKey = "expressiveness" | "thinking" | "posture" | "temperament";

  const AXES: {
    key: AxisKey;
    name: () => string;
    left: { v: string; label: () => string };
    right: { v: string; label: () => string };
  }[] = [
    {
      key: "expressiveness",
      name: () => t().settings.axisExpressiveness,
      left: { v: "terse", label: () => t().settings.terse },
      right: { v: "verbose", label: () => t().settings.verbose },
    },
    {
      key: "thinking",
      name: () => t().settings.axisThinking,
      left: { v: "rigorous", label: () => t().settings.rigorous },
      right: { v: "divergent", label: () => t().settings.divergent },
    },
    {
      key: "posture",
      name: () => t().settings.axisPosture,
      left: { v: "proactive", label: () => t().settings.proactive },
      right: { v: "easygoing", label: () => t().settings.easygoing },
    },
    {
      key: "temperament",
      name: () => t().settings.axisTemperament,
      left: { v: "calm", label: () => t().settings.calm },
      right: { v: "warm", label: () => t().settings.warm },
    },
  ];

  /**
   * 枚举值 → 显示文案。
   *
   * ⚠️ **存储用枚举、显示用文案**，本组件的模板绝不能直接渲染枚举值 ——
   * 那会把 `terse` / `rigorous` 这种英文露给用户（第一版就漏了，实测看到
   * `terserigorous 较真` 连在一起）。
   *
   * ⭐ 判据：**枚举是给代码看的，文案是给人看的**，两者之间必须有一层映射。
   */
  const AXIS_LABELS: Record<string, () => string> = {
    terse: () => t().settings.terse,
    verbose: () => t().settings.verbose,
    rigorous: () => t().settings.rigorous,
    divergent: () => t().settings.divergent,
    proactive: () => t().settings.proactive,
    easygoing: () => t().settings.easygoing,
    calm: () => t().settings.calm,
    warm: () => t().settings.warm,
  };

  /** 一个 personality 的单轴显示文案（没设 ⇒ `undefined`，渲染层自己决定写什么） */
  function axisLabel(p: Personality | undefined, key: AxisKey): string | undefined {
    const v = p?.[key];
    if (!v) return undefined;
    return AXIS_LABELS[v]?.() ?? v;
  }

  /**
   * 把 personality 摊成一行短标签 —— **只给列表第二行用**。
   *
   * ⚠️ 跟详情里的「四轴逐行」不是一个东西：
   *    列表要一行装得下（`话少 · 严谨`），详情要每轴单独一行（能看见哪轴设了）。
   *    两个视图不同粒度，别想着抽成一个函数。
   */
  function personalityLine(p: Personality | undefined): string {
    if (!p) return "";
    const out: string[] = [];
    for (const ax of AXES) {
      const l = axisLabel(p, ax.key);
      if (l) out.push(l);
    }
    return out.join(" · ");
  }

  /* ══════════ 视图状态 ══════════ */

  /**
   * 右栏显示哪一块。
   *
   * ⚠️ 跟 `narrowScreen` 是**两个维度**，别混成一个（这一版之前混过一次）：
   *    宽屏下三块都摆得下（只是右栏内容变），窄屏下一次只有一屏。
   */
  type RightPane = "detail" | "form" | "empty";
  let rightPane = $state<RightPane>("empty");

  /**
   * 窄屏时在**哪一屏**（列表 / 详情）。
   *
   * ⚠️ 为什么不能直接用 `selected` 判：
   *    「选中了谁」和「现在看哪屏」是两个东西 —— 按「‹ 返回列表」只该换屏，
   *    **不该清掉选中**（否则回来时详情是空的，用户得再点一次同一个人）。
   */
  let narrowScreen = $state<"list" | "detail">("list");

  let query = $state("");
  let selected = $state<string | null>(null);

  /**
   * 容器宽度（像素）+ 窄屏判定。
   *
   * ⚠️ 用 ResizeObserver 而不是媒体查询：判据是「**这个面板自己多宽**」，
   *    设置面板宽度 ≠ 窗口宽度（面板上限 1120，窗口宽时面板不跟着变）。
   */
  let containerEl = $state<HTMLElement | null>(null);
  let containerW = $state(0);
  /** 切单栏的阈值 —— 内容区 620（双栏时列表 300 + gap 16，再窄详情就挤了） */
  const NARROW_AT = 620;
  const narrow = $derived(containerW > 0 && containerW < NARROW_AT);

  $effect(() => {
    const el = containerEl;
    if (!el) return;
    const ro = new ResizeObserver(([entry]) => {
      containerW = entry.contentRect.width;
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  /** 窄屏下详情卡要不要显示（宽屏下永远显示，这一条不起作用） */
  const showRight = $derived(!narrow || narrowScreen === "detail");

  // 列表三态：加载中 / 有数据 / 出错。⚠️ 三者互斥，不能合并。
  // ⭐ 全部来自 store（**不自己发 IPC**）
  const agents = $derived(wb.profiles);

  /*
   * ⭐ 过滤 / 排序 / 选中解析都是**纯函数**（`./partners-logic`，有单测）。
   *
   * 判据（AGENTS.md §2.4）：这段逻辑只能在浏览器里点着看、写不出单测
   * ⇒ 它不该埋在组件的 `$derived` 里。组件只管把它们接上。
   */
  const visible = $derived(filterAndSortAgents(agents, query));

  /** 右栏要显示谁 —— 选中的人（或 null）。
   *  ⚠️ 选中的人被移除后会返回 null（安静退回空态，不留幽灵）。 */
  const detail = $derived(resolveSelected(agents, selected));

  const loaded = $derived(wb.agentsLoaded);
  const loadError = $derived(wb.agentsError || null);

  /* ══════════ ⭐ 换头像（2026-11-12） ══════════ */

  /**
   * 换头像 dialog 开着没有。
   *
   * ⚠️ **只有详情区那个头像会打开它**（煊：「现在就只在 settings/伙伴 详情
   *    Avatar 那里做这个换头像。其他 Avatar 组件都不做点击换头像。」）
   *    —— 侧栏 / 聊天头 / 消息里的头像都不响应点击。
   */
  let avatarOpen = $state(false);

  /**
   * 存头像。
   *
   * ⚠️ 存完要 **`wb.loadAgents()` 重新拉一次** —— 不能只改本地那个 `detail`：
   *    左栏列表、侧栏、聊天头读的都是 `wb.profiles` **同一份真源**
   *    （见本文件开头那条判据）。只改本地对象会立刻长出两个事实源，
   *    表现是「设置里换了、侧栏还是旧的」。
   */
  async function saveAvatar(spec: import("$lib/ipc/contract").AvatarSpec) {
    if (!detail) return;
    await ipc.call("updateAgentAvatar", { id: detail.id, avatar: spec });
    await wb.loadAgents();
  }

  /* ══════════ 昵称就地改 ══════════ */

  /**
   * 正在改昵称的那个人（`null` = 没在改）。
   *
   * ⚠️ 用 id 而不是 bool + 另一个字段：**「在改谁」和「改什么」是两件事**，
   *    但「在改谁」只能有一个，所以一个 id 就够。
   */
  let renamingId = $state<string | null>(null);
  let renameDraft = $state("");
  let renameBusy = $state(false);

  /** 提交中（防连点 + 让按钮显示忙态） */

  /* ══════════ 创建表单 ══════════ */

  let newId = $state("");
  let newNick = $state("");
  let picked = $state<Record<AxisKey, "left" | "right" | null>>({
    expressiveness: null,
    thinking: null,
    posture: null,
    temperament: null,
  });

  /** 四轴选中的那一串文案（给创建前二次确认弹窗用，顺序跟 AXES 一致） */
  const pickedLabels = $derived.by((): string[] => {
    const out: string[] = [];
    for (const ax of AXES) {
      const side = picked[ax.key];
      if (side) out.push(side === "left" ? ax.left.label() : ax.right.label());
    }
    return out;
  });
  /**
   * 评价标签 —— ⚠️ **标准 Tag Input**（UI Anatomy `#tag-input` / Material Chips）：
   * 标签和输入框同一个外框，Enter / 逗号加，**Backspace 空输入时删最后一个**，点 × 删。
   *
   * ⚠️ 我第一版做成「标签列表 + 独立输入框 + 加号按钮」—— 那是四个东西拼在一起，
   * 不是任何设计系统的模式（煊 2026-10-25 点破：「感觉是我们自己瞎掰的」）。
   */
  let tags = $state<string[]>([]);
  let tagDraft = $state("");
  let tagHintText = $state("");
  let tagHintIsErr = $state(false);

  let creating = $state(false);
  let createError = $state<string | null>(null);
  let confirmOpen = $state(false);

  /** 删除确认 */
  let deleting = $state<{ id: string; name: string; memory: string } | null>(null);
  let deleteConfirmText = $state("");
  let deleteBusy = $state(false);
  let deleteError = $state<string | null>(null);

  /** 删除 / 改名后的一次性提示 */
  let toast = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  function say(msg: string, ms = 3000) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), ms);
  }

  /* ══════════ 加载 ══════════ */

  /** 重新扫一遍（⚠️ 刷的是 store，左栏和这里同时更新） */
  async function reload() {
    await wb.loadAgents();
  }

  /* ══════════ id 校验 ══════════
     ⚠️ 规则跟 `contract.ts` 里 `createAgent` 的注释保持一致 ——
     前端先挡（即时反馈），后端再挡一次（防绕过）。两处写的是同一套规则。 */

  const RESERVED = new Set([
    "con", "prn", "aux", "nul",
    ...Array.from({ length: 9 }, (_, i) => `com${i + 1}`),
    ...Array.from({ length: 9 }, (_, i) => `lpt${i + 1}`),
  ]);

  /** 校验结果：`null` = 合法；否则是给用户看的错误文案 */
  const idError = $derived.by((): string | null => {
    const v = newId.trim();
    const s = t().settings;
    if (!v) return null; // 空不算错，只是还不能提交
    if (/[A-Z]/.test(v)) return s.idNoUpper;
    if (/[\u4e00-\u9fa5]/.test(v)) return s.idNoChinese;
    if (/\s/.test(v)) return s.idNoSpace;
    if (!/^[a-z0-9_]+$/.test(v)) return s.idBadChars;
    if (RESERVED.has(v.toLowerCase())) return s.idReserved(v);
    if (v.length < 2) return s.idTooShort;
    if (v.length > 24) return s.idTooLong;
    if (agents.some((a) => a.id === v)) return s.idTaken;
    return null;
  });

  /**
   * 昵称校验 —— ⚠️ **必填**（2026-10-25 煊定）。
   * 工牌和左栏头像都取它；没有它左栏一排 id 看不出谁是谁。
   */
  const nickError = $derived.by((): string | null => {
    const v = newNick.trim();
    if (!v) return null; // 空不报错（还没开始填），但拦住提交
    if ([...v].length > 12) return t().settings.nickTooLong;
    return null;
  });

  /** 能提交吗 —— id 合法 + **昵称填了** */
  const canSubmit = $derived(
    newId.trim().length > 0 && newNick.trim().length > 0 && idError === null && nickError === null,
  );

  /* ══════════ 评价标签（按码点算，不是 UTF-16 码元）══════════ */

  /** 单个标签的字数上限 */
  const TAG_ONE_MAX = 5;
  /** 标签个数上限 */
  const TAG_MAX = 5;

  const tagDraftLen = $derived([...tagDraft].length);

  /**
   * ⚠️ **不预截断**（2026-10-25 煊：哪有输完帮用户截断的）。
   *
   * 打第 6 个字**就该看到那个字**，同时提示变红 —— 他才知道自己超了、才能自己删。
   * 偷偷吞掉输入 = 用户以为自己打进去了，实际没有（**最糟的一种**：
   * 既没提示，结果又和他想的不一样）。
   */
  const tagDraftTooLong = $derived(tagDraftLen > TAG_ONE_MAX);
  const tagsFull = $derived(tags.length >= TAG_MAX);

  /** 新建表单里的实时头像 —— `avatarOf` 跟主界面共用 */
  const formAvatar = $derived(avatarOf(newNick.trim() || newId.trim()));

  /* ══════════ 创建 ══════════ */

  function resetForm() {
    newId = "";
    newNick = "";
    picked = { expressiveness: null, thinking: null, posture: null, temperament: null };
    tags = [];
    tagDraft = "";
    tagHintText = "";
    tagHintIsErr = false;
    createError = null;
    confirmOpen = false;
  }

  /** 点「+」—— 右栏变成表单（列表不动，左栏还看得见） */
  function openCreate() {
    resetForm();
    rightPane = "form";
    narrowScreen = "detail"; // 窄屏：进右栏那一屏
    selected = null;
    renamingId = null;
  }

  /** 取消 / 建完 —— 回到「没选人」的空态 */
  function cancelCreate() {
    resetForm();
    rightPane = "empty";
    narrowScreen = "list";
  }

  /** 点列表行 —— 右栏显示这个人 */
  function selectAgent(id: string) {
    selected = id;
    rightPane = "detail";
    narrowScreen = "detail";
    renamingId = null;
  }

  /** 窄屏「‹ 返回列表」—— **只换屏，不清选中** */
  function backToList() {
    narrowScreen = "list";
  }

  /* ══════════ 评价标签 —— 标准 Tag Input ══════════
     ⚠️ 标准行为（UI Anatomy `#tag-input`）：
        Enter / 分隔符加 · **Backspace 空输入时删最后一个** · 点 × 删
     ⚠️ **没有「+」按钮** —— 那是我想出来的，不是标准。
     ⚠️ 提示**不常驻**：正常时一个字都不显示。 */

  function refreshTagHint() {
    if (tagDraftTooLong) {
      tagHintIsErr = true;
      tagHintText = t().settings.tagTooLong(tagDraftLen - TAG_ONE_MAX);
    } else if (tagsFull) {
      tagHintIsErr = false;
      tagHintText = t().settings.tagFull(TAG_MAX);
    } else {
      tagHintIsErr = false;
      tagHintText = ""; // 空 ⇒ 不渲染
    }
  }

  /** 把输入框里的文字加为标签。返回是否真的加了。 */
  function commitTag(): boolean {
    const v = tagDraft.trim();
    if (!v) return false;

    // 超长 / 到上限 ⇒ 不加，提示已经有了
    if ([...v].length > TAG_ONE_MAX || tags.length >= TAG_MAX) {
      refreshTagHint();
      return false;
    }
    // 重复 ⇒ **说出来**，不静默吞
    if (tags.includes(v)) {
      tagHintIsErr = true;
      tagHintText = t().settings.tagDuplicate(v);
      return false;
    }
    tags = [...tags, v];
    tagDraft = "";
    refreshTagHint();
    return true;
  }

  function removeTag(i: number) {
    tags = tags.filter((_, k) => k !== i);
    refreshTagHint();
  }

  function onTagKeydown(e: KeyboardEvent) {
    // ⭐ Enter 加标签。⚠️ 中文输入法组词中的 Enter 不算（isComposing）
    if (e.key === "Enter" && !e.isComposing) {
      e.preventDefault();
      commitTag();
      return;
    }
    // ⭐ **Backspace 在空输入时删最后一个** —— 官方点名的「最常被忽略」那条，
    //    也是键盘用户**唯一**的删除路径（没有它，加错了就没办法）
    if (e.key === "Backspace" && tagDraft === "" && tags.length > 0) {
      e.preventDefault();
      tags = tags.slice(0, -1);
      refreshTagHint();
    }
  }

  /** 打字打到分隔符 ⇒ 把前面那段直接变标签 */
  function onTagInput() {
    const m = tagDraft.match(/[,，;；]/);
    if (m && m.index !== undefined) {
      tagDraft = tagDraft.slice(0, m.index);
      commitTag();
      return;
    }
    refreshTagHint();
  }

  /** 粘贴按逗号/分号/换行拆分（用户粘 "a, b, c" 期望三个标签） */
  function onTagPaste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData("text") ?? "";
    if (!/[,，;；\n]/.test(text)) return;

    e.preventDefault();
    const parts = text
      .split(/[,，;；\n]+/)
      .map((x) => x.trim())
      .filter(Boolean);

    let added = 0;
    let skipped = 0;
    const next = [...tags];
    for (const part of parts) {
      if (next.length >= TAG_MAX || [...part].length > TAG_ONE_MAX || next.includes(part)) {
        skipped++;
        continue;
      }
      next.push(part);
      added++;
    }
    tags = next;
    tagDraft = "";
    refreshTagHint();
    // ⚠️ 跳过的部分要**说出来**，不能静默吞
    if (skipped) {
      tagHintIsErr = true;
      tagHintText = t().settings.tagPasteReport(added, skipped);
    }
  }

  /* ══════════ 昵称就地改 ══════════ */

  /**
   * ⭐ 开始改昵称 —— 点名字进编辑态。
   *
   * ⚠️ **只有昵称能改**（`id` 是身份、`personality` 会注入 prompt）。
   *    这条不是偷懒，是查过代码的：`system_prompt_for()` 只读 `spec.id()`。
   */
  function startRename(a: { id: string; nickname?: string }) {
    renamingId = a.id;
    renameDraft = a.nickname || a.id;
  }

  function cancelRename() {
    renamingId = null;
    renameDraft = "";
  }

  /** 提交昵称（回车 / 失焦）。空值和没变都当取消 —— 不为一次误触去改磁盘。 */
  async function commitRename() {
    const id = renamingId;
    if (!id || renameBusy) return;

    const next = renameDraft.trim();
    const cur = agents.find((a) => a.id === id);
    // 空昵称 / 没改 ⇒ 静默取消（改昵称不该因为「点了一下没动」而报错）
    if (!next || next === (cur?.nickname || cur?.id)) {
      cancelRename();
      return;
    }

    renameBusy = true;
    try {
      await ipc.call("updateAgentNickname", { id, nickname: next });
      cancelRename();
      say(t().settings.toastRenamed(next));
      // ⭐ 刷 store —— 左栏和这里同时更新（一处刷新两处都变）
      await wb.loadAgents();
    } catch (e) {
      say(t().settings.toastRenameFailed(e instanceof Error ? e.message : String(e)), 4000);
    } finally {
      renameBusy = false;
    }
  }

  /**
   * 编辑框的键盘：回车提交 / Esc 取消。
   *
   * ⚠️⚠️ **必须 `stopPropagation()`** —— 实测踩过：
   *    Esc 会冒泡到上层（设置面板把它当「关掉整个设置」），
   *    结果用户在昵称框里想「算了不改了」，**整个设置面板被关了**。
   *
   *    判据：**输入框自己消费掉的键，不该让祖先也响应。**
   */
  function onRenameKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      void commitRename();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      cancelRename();
    } else {
      // 其它键（包括输入本身）也不能让上层的全局快捷键抢走
      e.stopPropagation();
    }
  }

  /* ══════════ 移除（移进回收站）══════════ */

  function openDelete(a: { id: string; name: string }): void {
    // 记忆大小拿不到真实值（前端不知道 memory.redb 多大）⇒ 不显示具体数字
    // ⚠️ 不编数字。这里只说「它的全部记忆」，不给假的大小。
    deleting = { id: a.id, name: a.name, memory: t().settings.deleteNoMemory };
    deleteConfirmText = "";
    deleteError = null;
  }

  async function doDelete() {
    const target = deleting;
    if (!target) return;
    deleteBusy = true;
    deleteError = null;
    try {
      await ipc.call("deleteAgent", { id: target.id });
      deleting = null;
      /* 窄屏：把选中的人移除后要退回列表屏。
         ⚠️ `showDetail` 里已经用 `!!detail` 兜了一道（人没了自动退），
            这里显式清一下是为了把 `selected` 也收拾干净 ——
            否则列表回到去之后，选中的 id 还指着一个不存在的人。 */
      if (selected === target.id) {
        selected = null;
        rightPane = "empty";
        narrowScreen = "list";
      }
      say(t().settings.toastDeleted(target.name));
      // ⭐ 刷 store —— 左栏和这里同时更新
      await wb.loadAgents();
    } catch (e) {
      deleteError = e instanceof Error ? e.message : String(e);
    } finally {
      deleteBusy = false;
    }
  }

  /** 把 form 状态装成契约要的 `Personality`（缺省项**不写空串**） */
  function buildPersonality(): Personality | undefined {
    const p: Personality = {};
    for (const ax of AXES) {
      const side = picked[ax.key];
      if (side) {
        // 取值来自 AXES 定义，类型上是 string，这里收窄 —— 见 contract 的枚举
        (p as Record<string, string>)[ax.key] = side === "left" ? ax.left.v : ax.right.v;
      }
    }
    // ⭐ 评价标签 —— **全部**传过去（后端 `Personality.tags: Vec<String>`）。
    //
    // 2026-10-25 煊澄清：评价是**个性底色的补充**，
    // 「个性底色 tags + 评价 tags = all tags」都注入 system prompt 的「你 <tags>」。
    // ⇒ 它跟 4 轴是同一类东西，只是填法不同（挑 vs 自由输入）。
    if (tags.length > 0) p.tags = [...tags];
    // ⚠️ 一个都没选 ⇒ 返回 undefined（"没有设定"），不是空对象
    return Object.keys(p).length > 0 ? p : undefined;
  }

  async function doCreate() {
    creating = true;
    createError = null;
    try {
      const created = newId.trim();
      await ipc.call("createAgent", {
        id: created,
        // ⚠️ 必填，不再是条件展开
        nickname: newNick.trim(),
        ...(buildPersonality() ? { personality: buildPersonality() } : {}),
      });
      confirmOpen = false;
      resetForm();
      // ⭐ 建完右栏直接显示新伙伴的详情（不是退回空态，也不是回到列表）
      selected = created;
      rightPane = "detail";
      narrowScreen = "detail";
      // ⭐ 刷 store —— 左栏和本节列表是**同一份数据**，一次刷新两处都更新
      await wb.loadAgents();
    } catch (e) {
      createError = e instanceof Error ? e.message : String(e);
    } finally {
      creating = false;
    }
  }
</script>

<!--
  ⚠️ 根给了 `flex-1` —— 它是 `.main`（flex column，`overflow-y-auto`）的唯一子元素。
     不写的话双栏高度靠内容撑，列表里的「滚动」就永远不会发生。
-->
<div class="flex min-h-0 flex-1 gap-4" bind:this={containerEl}>
  <!-- ══════════════ 左：列表卡 ══════════════ -->
  <!--
    ⚠️ `py-0` 覆盖 Card 默认的 `py-(--card-spacing)` —— 列表内部**不套 20px**
       （否则每行缩在中间 = 卡中卡的翻版）。行自己 padding 贴边。
  -->
  <Card.Root
    class="flex w-[300px] shrink-0 flex-col gap-0 py-0 [--card-spacing:--spacing(4)] {showRight
      ? ''
      : 'w-full'} {narrow && showRight ? 'hidden' : ''}"
  >
    <!-- 头部：只有这一条用大内边距 -->
    <div class="flex items-center gap-1.5 pt-3.5 pr-2 pb-2.5 pl-4">
      <span class="text-sm font-medium">{t().settings.navPartners}</span>
      <span class="text-muted-foreground text-xs">{visible.length}</span>
      <Button
        variant="ghost"
        size="icon-xs"
        class="ml-auto"
        data-testid="partner-new"
        aria-label={t().settings.newPartner}
        title={t().settings.newPartner}
        onclick={openCreate}
      >
        <Plus />
      </Button>
    </div>

    <!-- 搜索 -->
    {#if loaded && !loadError && agents.length > 0}
      <div class="px-3 pb-2.5">
        <Input
          type="search"
          class="h-8"
          data-testid="partner-search"
          placeholder={t().settings.partnersSearch}
          aria-label={t().settings.partnersSearch}
          bind:value={query}
        />
      </div>
    {/if}

    <!-- 行 -->
    <div class="flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pb-2.5">
      {#if !loaded}
        <!-- ① 还在找 —— 不假装「没有伙伴」 -->
        <div class="text-muted-foreground px-2 py-6 text-center text-xs" data-testid="partners-loading">
          {t().settings.partnersLoading}
        </div>
      {:else if loadError}
        <!-- ② 找失败了 —— 如实说，别装成"没有" -->
        <div class="px-2 py-6 text-center text-xs" data-testid="partners-error">
          <p class="text-destructive">{t().settings.partnersError(loadError)}</p>
          <Button variant="outline" size="sm" class="mt-2" onclick={() => void reload()}>
            {t().settings.partnersRetry}
          </Button>
        </div>
      {:else if agents.length === 0}
        <!-- ③ 真的一个都没有 -->
        <div class="text-muted-foreground px-2 py-6 text-center text-xs" data-testid="partners-empty">
          {t().settings.partnersEmpty}
        </div>
      {:else}
        {#each visible as a (a.id)}
          {@const name = a.nickname || a.id}
          {@const line = personalityLine(a.personality)}
          <!--
            ⚠️ 行用 `Button variant="ghost"` 承载，不是裸 `<button>`（check:tokens 也会拦 `<input>`），
               也不是 `<div role="button">`（键盘要自己写）。

            ⚠️⚠️ **行高是固定的 `h-[50px]`，不是 `h-auto`**（issue #466）。

            原来写的是 `h-auto`（必须写，否则 Button 基类的 `h-8` 会把两行内容压死），
            于是行高由内容撑开 ⇒ **有「个性标签」第二行的行比没有的高 10px**
            （实测 49.98 vs 40），列表看着参差不齐。

            ⚠️ 50 是怎么来的：双行的自然高度 = padding 12 + [ name 18.56 + gap 1
               + 标签 16.42 ] + border 2 = **49.98**。
               ⇒ **改字号 / padding / gap 之后这个数要重算**，否则内容会被压。

            ⚠️ 光固定高度不够 —— 第二行还必须**常驻占位**（见下面那个 span），
               否则无标签的行内容会垂直居中、有标签的贴顶，
               **名字基线仍然错位**，只是把「行高不齐」换成了「文字位置不齐」。
          -->
          <Button
            variant="ghost"
            class="h-[50px] w-full justify-start gap-2.5 px-2 py-1.5 text-left font-normal {selected ===
            a.id
              ? 'bg-muted'
              : ''}"
            data-testid="partner-{a.id}"
            onclick={() => selectAgent(a.id)}
          >
            <!--
              ⚠️ 列表里这个头像**只显示、不可点击** —— 换头像的入口只在右栏详情那个。
                 点整行是「选中这个人」，不是「换头像」。

              ⚠️ 但它得跟详情区**显示同一个东西**：不然「详情里换了蓝气泡、
                 列表里还是首字母」会让人以为没存上。
            -->
            <AgentAvatar avatar={a.avatar} fallback={avatarOf(name)} size={26} />
            <div class="grid min-w-0 flex-1 gap-px">
              <div class="flex min-w-0 items-baseline gap-1.5">
                <!--
                  ⭐ 名字走 `AgentName`（issue #443）—— 等级跟名字绑在一起。
                  ⚠️ 这里**不用** `hideLevel`：列表是「看谁多大了」的地方之一。
                  ⚠️ 用 `wb.growthOf(id)` 而不是 `wb.growth[id]`（#528）——
                     「undefined 和 null 都是不知道」这个判断只在 store 一处定义。
                -->
                <AgentName
                  name={name}
                  growth={wb.growthOf(a.id)}
                  class="text-[13px] {selected === a.id ? 'font-medium' : ''}"
                />
                <!-- ⚠️ 昵称跟 id 相同 ⇒ 不重复显示 id（"adai adai" 是噪音） -->
                {#if a.nickname && a.nickname !== a.id}
                  <span class="text-muted-foreground truncate text-[11px]">{a.id}</span>
                {/if}
              </div>
              <!--
                ⚠️⚠️ 这一行**必须常驻**，不能用 `{#if line}` 包起来（issue #466）。

                没设个性底色的 agent，`personalityLine()` 返回**空字符串** ⇒
                原来的 `{#if line}` 直接把整个 span 跳过，行内容矮 17px。

                现在行高虽然已经用 `h-[50px]` 钉死了，但**空 span 在 grid 里高度是 0**
                （grid item 会被 blockify，没有 line box 就没有高度）⇒ 不补 `min-h`
                的话，无标签那行的名字会被 `items-center` 拉到中间，
                有标签那行的名字贴顶 —— **基线错位**。

                `min-h-4` = 16px ≈ 标签行的 line-height（实测 16.42）。
              -->
              <span class="text-muted-foreground min-h-4 truncate text-[11.5px]">{line}</span>
            </div>
          </Button>
        {:else}
          <!-- ⚠️ 搜不到 ≠ 一个都没有 —— 这两种空必须分开说 -->
          <div class="text-muted-foreground px-2 py-6 text-center text-xs" data-testid="partner-nomatch">
            {t().settings.partnersNoMatch(query)}
          </div>
        {/each}
      {/if}
    </div>
  </Card.Root>

  <!-- ══════════════ 右：详情 / 表单 / 空态 ══════════════ -->
  <Card.Root
    class="flex min-h-0 min-w-0 flex-1 flex-col gap-0 px-(--card-spacing) [--card-spacing:--spacing(5)] {showRight
      ? ''
      : 'hidden'}"
  >
    <!-- 窄屏才有：返回列表（⚠️ 只换屏，不清选中） -->
    {#if narrow && rightPane !== "empty"}
      <div class="px-3 pt-2.5">
        <Button variant="ghost" size="sm" class="-ml-1" onclick={backToList}>
          <ChevronLeft />
          {t().settings.navPartners}
        </Button>
      </div>
    {/if}

    {#if rightPane === "form"}
      <!-- ──────── 新建（右栏内联） ──────── -->
      <div class="flex min-h-0 flex-1 flex-col gap-4">
        <div class="flex items-center gap-2">
          <span class="text-sm font-medium">{t().settings.createTitle}</span>
        </div>

        <!--
          ⭐ 极简工牌预览：40px 头像 + 昵称 + 标识，昵称一改它就变。
             上一版是一整张「LEGION 工牌」卡片（表格线 + 编号 + 暖橙渐变）——
             意图是对的（回答「我填的这个看起来是谁」），但形式太重，
             跟这个家族的 flat 卡片打架。
        -->
        <div class="bg-muted flex items-center gap-3 rounded-lg px-3.5 py-3">
          <Avatar.Root class="size-10 shrink-0">
            <Avatar.Fallback class="font-medium" data-testid="badge-avatar">{formAvatar}</Avatar.Fallback>
          </Avatar.Root>
          <div class="flex min-w-0 flex-col gap-px">
            <span class="truncate text-sm font-medium" data-testid="badge-nick">
              {newNick.trim() || newId.trim() || t().settings.badgeUnnamed}
            </span>
            <span class="text-muted-foreground truncate font-mono text-[11.5px]" data-testid="badge-id">
              {newId.trim() || "—"}
            </span>
          </div>
        </div>

        <!-- 表单本体（唯一滚动区） -->
        <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto">
          <!-- 昵称 -->
          <div class="flex flex-col gap-1.5">
            <label class="text-[12.5px] font-medium" for="in-nick">
              {t().settings.nickLabel}
              <span class="text-destructive">*</span>
            </label>
            <Input
              id="in-nick"
              class={nickError ? "border-destructive" : ""}
              data-testid="in-nick"
              bind:value={newNick}
              placeholder={t().settings.nickPlaceholder}
              autocomplete="off"
            />
            <p class="text-muted-foreground text-[11.5px] {nickError ? 'text-destructive' : ''}">
              {#if nickError}
                {nickError}
              {:else if newNick.trim()}
                {t().settings.nickAvatarHint(formAvatar)}
              {:else}
                {t().settings.nickHint}
              {/if}
            </p>
          </div>

          <!-- 标识 -->
          <div class="flex flex-col gap-1.5">
            <label class="text-[12.5px] font-medium" for="in-id">
              {t().settings.rowId}
              <span class="text-destructive">*</span>
            </label>
            <Input
              id="in-id"
              class={idError ? "border-destructive" : ""}
              data-testid="in-id"
              bind:value={newId}
              placeholder={t().settings.idPlaceholder}
              autocomplete="off"
              spellcheck="false"
            />
            <p class="text-muted-foreground text-[11.5px] {idError ? 'text-destructive' : ''}">
              {idError ?? t().settings.idHint}
            </p>
          </div>

          <!-- 个性底色 -->
          <div class="flex flex-col gap-1.5">
            <span class="text-[12.5px] font-medium">{t().settings.personalitySection}</span>
            <p class="text-muted-foreground -mt-0.5 text-[11.5px]">
              {t().settings.personalityDesc}
            </p>
            <div class="mt-1 flex flex-col gap-2">
              {#each AXES as ax (ax.key)}
                <!--
                  ⭐ 三态（左 / 右 / 不预设）用 ToggleGroup 承载 —— 顺手拿到方向键切换。
                  ⚠️ `spacing={2}` 必须有：默认 `spacing=0` 会走「连体分段」那套
                     class（`rounded-none` + `border-l-0`），三个胶囊会被粘成一片。
                -->
                <div class="flex items-center gap-3">
                  <span class="text-muted-foreground w-[52px] shrink-0 text-[12.5px]">{ax.name()}</span>
                  <ToggleGroup.Root
                    type="single"
                    value={picked[ax.key] ?? "none"}
                    onValueChange={(v) =>
                      (picked[ax.key] = v === "none" || !v ? null : (v as "left" | "right"))}
                    spacing={2}
                    class="bg-muted rounded-lg p-0.5"
                    data-testid="axis-{ax.key}"
                  >
                    <ToggleGroup.Item
                      value="left"
                      size="sm"
                      class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
                      >{ax.left.label()}</ToggleGroup.Item
                    >
                    <ToggleGroup.Item
                      value="right"
                      size="sm"
                      class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
                      >{ax.right.label()}</ToggleGroup.Item
                    >
                    <ToggleGroup.Item
                      value="none"
                      size="sm"
                      class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
                      >{t().settings.notSet}</ToggleGroup.Item
                    >
                  </ToggleGroup.Root>
                </div>
              {/each}
            </div>
          </div>

          <!-- 评价 —— ⭐ 标准 Tag Input：标签和输入框**同一个外框**，
               Enter / 逗号加，Backspace 删最后一个，点 × 删。
               ⚠️ 没有「+」按钮（那不是标准）。 -->
          <div class="flex flex-col gap-1.5">
            <span class="text-[12.5px] font-medium">{t().settings.customSection}</span>
            <p class="text-muted-foreground -mt-0.5 text-[11.5px]">{t().settings.customDesc}</p>

            <!--
              ⚠️ 自己拼外框而不是用 InputGroup：这个框里既有 chips 又有输入框，
                 InputGroup 的 h-8 会把它压死（换组件最容易丢的三样之一）。
            -->
            <div
              class="border-input focus-within:border-ring focus-within:ring-ring/50 flex min-h-8 flex-wrap items-center gap-1 rounded-lg border bg-transparent px-2 py-1.5 transition-colors focus-within:ring-3 {tagDraftTooLong
                ? 'border-destructive'
                : ''}"
              data-testid="chips"
            >
              {#each tags as tag, i (tag + i)}
                <Badge variant="secondary" class="gap-0 pr-0.5">
                  {tag}
                  <!--
                    ⚠️ 用 `Button` 但把尺寸压到 3.5（14px）—— `icon-xs` 是 24px，
                       会把 20px 高的 Badge 撑开。所有基类尺寸都要显式覆盖。
                  -->
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    class="text-muted-foreground hover:text-foreground size-3.5 min-w-0 rounded-sm p-0 hover:bg-transparent"
                    data-testid="tag-rm-{i}"
                    aria-label={t().settings.tagRemove(tag)}
                    title={t().settings.tagRemove(tag)}
                    onclick={() => removeTag(i)}
                  >
                    <X class="size-3" />
                  </Button>
                </Badge>
              {/each}
              <!--
                ⚠️ 用 `Input` 但把它的「独立控件」那套全压掉：`h-8` / `border` /
                   `rounded-lg` / `px-2.5` / `focus-visible:ring` 一个不留。
                   它在这里是 chips 容器里的**一行文字入口**（跟着 chips 流），
                   不是表单控件 —— 保留任何一项都会把 chips 框撑变形。
                   （裸 `<input>` 同样会被 check:tokens 拦，不是只有 `<button>`。）
              -->
              <Input
                class="placeholder:text-muted-foreground h-6 min-w-20 flex-1 rounded-none border-0 bg-transparent px-0 py-0 focus-visible:ring-0 md:text-sm"
                data-testid="in-tag"
                bind:value={tagDraft}
                oninput={onTagInput}
                onkeydown={onTagKeydown}
                onpaste={onTagPaste}
                placeholder={tagsFull ? t().settings.tagFull(TAG_MAX) : t().settings.customPlaceholder}
                disabled={tagsFull}
                aria-label={t().settings.customSection}
                autocomplete="off"
              />
            </div>
            <!-- ⚠️ 提示不常驻：正常时一个字都不显示 -->
            {#if tagHintText}
              <p class="text-[11.5px] {tagHintIsErr ? 'text-destructive' : 'text-muted-foreground'}" data-testid="tag-hint">
                {tagHintText}
              </p>
            {/if}
          </div>
        </div>

        <!-- 底部（钉住，不跟着滚） -->
        <div class="flex items-center gap-2 pt-1">
          {#if createError}
            <span class="text-destructive mr-auto text-xs">{t().settings.createFailed(createError)}</span>
          {:else}
            <span class="mr-auto"></span>
          {/if}
          <Button variant="outline" onclick={cancelCreate}>{t().settings.cancel}</Button>
          <Button
            data-testid="btn-create"
            disabled={!canSubmit || creating}
            onclick={() => (confirmOpen = true)}>{t().settings.submitApply}</Button
          >
        </div>
      </div>
    {:else if detail}
      <!-- ──────── 详情 ──────── -->
      {@const name = detail.nickname || detail.id}
      <div class="flex min-h-0 flex-1 flex-col">
        <!-- 头部 -->
        <div class="flex items-center gap-3 pb-4">
          <!--
            ⭐ **这个头像是全应用唯一可点击换的**（煊 2026-11-12）。

            > 现在就只再 settings/伙伴 详情 Avatar 那里做这个换头像。
            > 其他 Avatar 组件都不做点击换头像。

            ⇒ 用 `Button` 包而不是给 div 加 onclick：
              能 Tab 到、能回车触发、有可见的 hover 反馈。

            ⚠️ 尺寸 40px（`size-10`），比统一的 32 大一点 —— 这是「大头像」位，
               不是列表项。`AgentAvatar` 的 size 参数就是为这种场景留的。
          -->
          <Button
            variant="ghost"
            size="icon"
            class="size-10 shrink-0 rounded-full p-0 hover:bg-transparent"
            data-testid="partner-avatar-{detail.id}"
            aria-label={t().settings.avatarPickTitle}
            title={t().settings.avatarPickTitle}
            onclick={() => (avatarOpen = true)}
          >
            <AgentAvatar avatar={detail.avatar} fallback={avatarOf(name)} size={40} />
          </Button>
          <div class="flex min-w-0 flex-col gap-px">
            {#if renamingId === detail.id}
              <!-- 编辑态：回车提交 / Esc 取消 / 失焦提交 -->
              <Input
                class="h-7 w-[180px]"
                data-testid="partner-rename-input"
                bind:value={renameDraft}
                onkeydown={onRenameKey}
                onblur={() => void commitRename()}
                disabled={renameBusy}
                aria-label={t().settings.renameHint}
              />
            {:else}
              <!-- ⚠️ 用 Button 不是 div —— 键盘可达（Tab 到、回车进） -->
              <Button
                variant="ghost"
                size="sm"
                class="group -ml-1.5 h-7 justify-start px-1.5 text-base font-medium"
                data-testid="partner-rename-{detail.id}"
                title={t().settings.renameHint}
                onclick={() => startRename(detail)}
              >
                <!--
                  ⚠️ 这里是**重命名入口**（点了变输入框）⇒ `hideLevel`。
                  等级放在它旁边会跟「铅笔图标 + hover 变输入框」抢位置，
                  而等级在同一个面板的下方（经验条那块）已经有了。
                -->
                <AgentName name={name} growth={wb.growthOf(detail.id)} hideLevel />
                <Pencil class="size-3 opacity-0 transition-opacity group-hover:opacity-60" />
              </Button>
            {/if}
            <!-- ⚠️ 昵称跟 id 相同时不重复显示（跟左栏同一判据 —— "adai / adai" 是噪音） -->
            {#if detail.nickname && detail.nickname !== detail.id}
              <span class="text-muted-foreground text-xs">{detail.id}</span>
            {/if}
          </div>
        </div>

        <!--
          ⭐⭐ **等级 / 经验条**（issue #443，2026-11-13 煊定）

          > 我认为经验条只出现在详情页就行了。

          ## 为什么只在详情页
          侧栏已经有了 `Lv.N`（名字后面的小字）—— 那是「看一眼谁多大」。
          而经验条是**细看**的东西（还差多少、进度几成），
          侧栏那一行（名字 + murmur 两行）根本放不下。

          ## 数据是 `wb.growthOf(detail.id)`
          `undefined` / `null` = **不知道** ⇒ **整块不渲染**。
          ⚠️ 不能画成 0% —— 那等于说「它一条记忆都没有」，而可能是读失败了。

          ⚠️ 等级和条数**都是 Rust 算好给的**（#528）—— 这里不调 `levelFromCount`。
        -->
        {#if wb.growthOf(detail.id)}
          {@const g = wb.growthOf(detail.id)!}
          <div class="mb-3 flex flex-col gap-1.5" data-testid="partner-growth">
            <div class="flex items-baseline justify-between gap-2">
              <span class="text-[13px] font-medium" data-testid="growth-level">Lv.{g.level}</span>
              <!--
                ⚠️ `tabular-nums`：数字变化时不能抖（跟 AgentName 里同一个理由）
                ⚠️ 用「还差 N 条」而不是只给进度百分比 —— 具体的数给人确定感，
                   百分比是给「感觉」的。
              -->
              <span class="text-muted-foreground text-[11.5px] tabular-nums">
                {t().settings.growthAmount(g.count, g.nextFloor, g.remaining)}
              </span>
            </div>
            <!--
              ⚠️ 进度条用 `--primary`（品牌暖橙，跟选中环同一个色）
                 —— 别抄 `#f5a524` 那种解析后的值，抄了就失去换肤能力。

              `role="progressbar"` + aria 值：屏幕阅读器能读出来。
              视觉上是两条 div，语义上必须是一个进度条。
            -->
            <div
              class="bg-muted h-1.5 w-full overflow-hidden rounded-full"
              role="progressbar"
              aria-valuenow={Math.round(g.progress * 100)}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-label={t().settings.growthBar}
            >
              <div
                class="bg-[var(--primary)] h-full rounded-full transition-[width] duration-500"
                style="width: {Math.round(g.progress * 100)}%"
              ></div>
            </div>
          </div>
        {/if}

        <!-- 四轴逐行 —— 把卡片宽度用起来（堆在左上角会像「内容没加载完」） -->
        <div class="flex flex-col">
          {#each AXES as ax (ax.key)}
            {@const v = axisLabel(detail.personality, ax.key)}
            <div
              class="grid grid-cols-[88px_minmax(0,1fr)] gap-3 py-2.5 text-[13.5px] {ax.key ===
              AXES[0].key
                ? ''
                : 'shadow-[0_-1px_0_var(--border)]'}"
            >
              <span class="text-muted-foreground text-[12.5px]">{ax.name()}</span>
              <span class={v ? "" : "text-muted-foreground"}>{v ?? t().settings.notSet}</span>
            </div>
          {/each}
        </div>

        <!-- 评价 —— ⭐ 单独一块：它是**用户自由写的标签**，跟四轴（从固定选项里挑）不是一类东西 -->
        <div class="shadow-[0_-1px_0_var(--border)] pt-2.5 pb-2.5">
          <span class="text-muted-foreground mb-1.5 block text-[12.5px]">{t().settings.badgeTags}</span>
          <div class="flex flex-wrap gap-1.5">
            {#each detail.personality?.tags ?? [] as tag (tag)}
              <Badge variant="secondary">{tag}</Badge>
            {:else}
              <span class="text-muted-foreground text-[13.5px]">{t().settings.badgeUntagged}</span>
            {/each}
          </div>
        </div>

        <!-- 动作（底部右下角） -->
        <div class="mt-auto flex justify-end pt-5">
          <Button
            variant="destructive"
            size="sm"
            data-testid="partner-del-{detail.id}"
            onclick={() => openDelete({ id: detail.id, name })}
          >
            {t().settings.partnerRemove}
          </Button>
        </div>
      </div>
    {:else}
      <!-- ──────── 空态（没选人） ──────── -->
      <div class="flex flex-1 flex-col items-center justify-center gap-2.5" data-testid="partner-detail-empty">
        <!--
          ⚠️ 用 lucide 的 `User`，**不手写 SVG**。
             v2 稿当时写的判据是「单色 SVG，不用 emoji —— 彩色 emoji 在深色主题下会跳色」——
             那个判据对，但它只否掉了 emoji，没想到「有现成的图标库」。
             ⇒ 判据补全：**不用 emoji ≠ 自己画**，先去 lucide 找（`check:icons` 会拦手写）。
        -->
        <User class="text-muted-foreground size-8 opacity-50" />
        <span class="text-muted-foreground text-xs">{t().settings.partnersPickOne}</span>
      </div>
    {/if}
  </Card.Root>
</div>

<!-- ⭐ 换头像 dialog（只有详情区那个头像会打开它） -->
<AvatarPickerDialog
  current={detail?.avatar}
  fallback={detail ? avatarOf(detail.nickname || detail.id) : "?"}
  bind:open={avatarOpen}
  onSave={saveAvatar}
/>

<!-- ══════════ 创建前二次确认 ══════════ -->
<Dialog.Root bind:open={confirmOpen}>
  <Dialog.Content class="sm:max-w-md">
    <Dialog.Header>
      <Dialog.Title>{t().settings.confirmTitle}</Dialog.Title>
      <Dialog.Description>{t().settings.confirmBody}</Dialog.Description>
    </Dialog.Header>

    <div class="bg-muted grid gap-1 rounded-lg p-3 text-sm">
      <div class="text-muted-foreground">{t().settings.confirmId(newId.trim())}</div>
      {#if newNick.trim()}
        <div class="text-muted-foreground">{t().settings.confirmNick(newNick.trim())}</div>
      {/if}
      <div>
        {pickedLabels.length
          ? t().settings.confirmTraits(pickedLabels.join("、"))
          : t().settings.confirmTraitsUnset}
      </div>
      <div>
        {tags.length ? t().settings.confirmTags(tags.join("、")) : t().settings.confirmTagsUnset}
      </div>
    </div>

    <p class="text-muted-foreground text-xs">{t().settings.confirmWarn}</p>

    <Dialog.Footer>
      <Button variant="outline" onclick={() => (confirmOpen = false)}>
        {t().settings.confirmThinkAgain}
      </Button>
      <Button disabled={creating} onclick={() => void doCreate()}>
        {creating ? t().settings.creating : t().settings.confirmOk}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<!-- ══════════ 移除确认 ══════════
     ⚠️ 删的是**人格**（profile 里是 memory.redb），不是配置。
     所以：① 要输 id 才能删（不是点一下就删）② **明说会进回收站、能找回来**
     ⚠️ 但**不写磁盘路径**（2026-10-25 煊：技术性 tips 不上 UI）——
        用户不需要知道东西被挪到哪，只需要知道「还能找回来」。 -->
<Dialog.Root open={deleting !== null} onOpenChange={(v) => { if (!v) deleting = null; }}>
  <Dialog.Content class="sm:max-w-md" data-testid="delete-modal">
    <Dialog.Header>
      <Dialog.Title>{deleting ? t().settings.deleteTitle(deleting.name) : ""}</Dialog.Title>
      <Dialog.Description>{deleting ? t().settings.deleteBody(deleting.memory) : ""}</Dialog.Description>
    </Dialog.Header>

    <div class="flex flex-col gap-1.5">
      <label class="text-[12.5px] font-medium" for="del-confirm">
        {t().settings.deleteConfirmPrompt}
      </label>
      <Input
        id="del-confirm"
        data-testid="delete-confirm-input"
        bind:value={deleteConfirmText}
        placeholder={t().settings.deleteConfirmPlaceholder}
        autocomplete="off"
        spellcheck="false"
      />
    </div>

    {#if deleteError}
      <p class="text-destructive text-xs">{t().settings.deleteFailed(deleteError)}</p>
    {/if}

    <p class="text-muted-foreground text-xs">{t().settings.deleteSafeNote}</p>

    <Dialog.Footer>
      <Button variant="outline" onclick={() => (deleting = null)}>
        {t().settings.deleteCancel}
      </Button>
      <Button
        variant="destructive"
        data-testid="delete-ok"
        disabled={!deleting || deleteConfirmText.trim() !== deleting.id || deleteBusy}
        onclick={() => void doDelete()}
      >
        {t().settings.deleteConfirm}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<!-- 改名 / 移除后的一次性提示 -->
{#if toast}
  <div
    class="bg-popover text-popover-foreground ring-foreground/10 fixed bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-lg px-3.5 py-2 text-sm shadow-lg ring-1"
    data-testid="toast"
  >
    {toast}
  </div>
{/if}
