<script lang="ts">
  /**
   * 设置 · 第四节「伙伴」—— **列出 agent + 创建 agent**。
   *
   * 设计稿：`docs/design/feature/agent-manager/v1-agents-tab.html`（已定稿）
   * 范围与判据：issue #50
   *
   * ## 这个组件管什么
   *
   * - 列表：真扫 `~/.legion/profiles/` 的结果（**不是夹具**）
   * - 创建：id + 昵称 + 个性底色（4 轴 + 1 自定义）
   *
   * ## ⚠️ 界面上不出现技术细节（2026-10-25 煊定）
   *
   * 不显示 `~/.legion/profiles/` 路径、不显示「字节数」、不用「房间」这种域模型术语。
   * 用户只需要知道「我身边有谁」和「新建一个要填什么」。
   * （设计稿里那些是给评审看的，落地时剥掉。）
   *
   * ## 三种「空」必须分开显示
   *
   * **还在找 ≠ 找不到 ≠ 一个都没有。** 合并成一个空列表 = 三种含义混成一个，
   * 用户没法判断该重试还是该新建。
   *
   * ## ⚠️ 创建后不可改
   *
   * `id` 和 `personality` 写进 `legion.toml`，`id` 还进 system prompt
   * ⇒ 改只能删掉重建（记忆一起消失）。
   * ⚠️ 但**昵称可以改**（纯显示层，不刻入上下文）—— 界面上要讲清这个区别。
   */
  import { ipc } from "$lib/ipc";
  // ⭐ 头像规则**共用**主界面那一份 —— 不要两边各写一遍
  //    （「取一个能认出这个人的最短前缀」：中文一个字，拉丁两个）
  import { avatarOf } from "$lib/workbench/model";
  import { filterAndSortAgents, resolveSelected } from "./partners-logic";
  import { t } from "$lib/i18n/index.svelte";
  import type { DiscoveredAgent, Personality } from "$lib/ipc/contract";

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
     所以每轴是三态（左 / 不选 / 右），不是 radio。 */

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

  /** 把一个 agent 的 personality 摊成显示用的标签列表（顺序固定：四轴 → 自定义） */
  function personalityLabels(p: Personality): string[] {
    const out: string[] = [];
    for (const k of ["expressiveness", "thinking", "posture", "temperament"] as const) {
      const v = p[k];
      if (v) out.push(AXIS_LABELS[v]?.() ?? v);
    }
    // ⭐ 评价标签**全都要**（原来只取第一个，其余会丢）
    if (p.tags?.length) out.push(...p.tags);
    return out;
  }

  /* ══════════ 状态 ══════════ */

  type View = "list" | "create";

  let view = $state<View>("list");

  /**
   * ⭐ 通讯录视图的状态（v3 稿）
   *
   * ## 为什么 `query` / `selected` 放组件里而不是 store
   *
   * 这两个是**纯视图状态**（用户在不在搜、选中了谁），不是数据：
   * 数据源是 `wb.profiles`（唯一事实源，创建/删除后一起刷新）。
   * 视图状态跟着这个面板走 —— 换一个设置页回来重置成「没搜、没选」是对的。
   *
   * ⚠️ 但**派生逻辑（过滤 + 排序）是纯函数**（见下方 `visible`），可单测。
   */
  let query = $state("");
  let selected = $state<string | null>(null);

  /**
   * 窄屏（单栏）时是否在「详情屏」。宽屏下这个值不起作用。
   *
   * ## ⚠️ 为什么不能直接用 `selected` 判
   *
   * 窄屏是**两屏切换**（列表 ⇄ 详情），所以「选中了谁」和「现在看哪屏」
   * 是**两个东西**：按「‹ 返回列表」只该换屏，**不该清掉选中** ——
   * 否则回来时详情是空的，用户得再点一次同一个人。
   *
   * ⚠️ **不用 absolute 覆盖层**（v3 踩过的坑，见 #373）：
   *    覆盖层要一个 `position: relative` 的祖先，而那个祖先同时挂着
   *    `container-type` ⇒ 容器查询查不到自己 ⇒ 包含块跑到整个窗口去了。
   *    两屏切换只切 `display`，没有包含块这回事。
   */
  let detailOpen = $state(false);

  /**
   * 正在改昵称的那个人（`null` = 没在改）。
   *
   * ⚠️ 用 id 而不是 bool + 另一个字段：**"在改谁"和"改什么"是两件事**，
   *    但"在改谁"只能有一个，所以一个 id 就够。
   */
  let renamingId = $state<string | null>(null);
  /** 编辑框里的草稿（回车/失焦时提交） */
  let renameDraft = $state("");
  /** 提交中（防连点 + 让按钮显示忙态） */
  let renameBusy = $state(false);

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
  /** 窄屏该不该显示详情屏 —— `!!detail` 兜一道：选中的人没了（被移除）就自动退回列表 */
  const showDetail = $derived(!!detail && detailOpen);
  const loaded = $derived(wb.agentsLoaded);
  const loadError = $derived(wb.agentsError || null);

  // 创建表单
  let newId = $state("");
  let newNick = $state("");
  let picked = $state<Record<AxisKey, "left" | "right" | null>>({
    expressiveness: null,
    thinking: null,
    posture: null,
    temperament: null,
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

  /** 删除后的一次性提示（「已移进回收站」） */
  let toast = $state<string | null>(null);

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


  /* ══════════ 评价标签（按码点算，不是 UTF-16 码元）══════════ */

  /** 单个标签的字数上限 */
  const TAG_ONE_MAX = 5;
  /** 标签个数上限 */
  const TAG_MAX = 5;

  const tagDraftLen = $derived([...tagDraft].length);

  /**
   * 申请表编号（表头右上角那个 `No. 20261025-01`）。
   *
   * ⚠️ 纯**视觉**——它不代表任何真实登记序号（我们没这个概念）。
   *   像真表格有编号，是为了让「填一张表」的感觉成立；
   *   **别真去后端生成序号**（那是为了装饰而加机制）。
   */
  const docNo = $derived.by(() => {
    const d = new Date();
    const ymd =
      String(d.getFullYear()) +
      String(d.getMonth() + 1).padStart(2, "0") +
      String(d.getDate()).padStart(2, "0");
    return `${ymd}-01`;
  });

  /**
   * ⚠️ **不预截断**（2026-10-25 煊：哪有输完帮用户截断的）。
   *
   * 打第 6 个字**就该看到那个字**，同时提示变红 —— 他才知道自己超了、才能自己删。
   * 偷偷吞掉输入 = 用户以为自己打进去了，实际没有（**最糟的一种**：
   * 既没提示，结果又和他想的不一样）。
   */
  const tagDraftTooLong = $derived(tagDraftLen > TAG_ONE_MAX);
  const tagsFull = $derived(tags.length >= TAG_MAX);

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

  /* ══════════ 工牌实时数据 ══════════ */

  /**
   * ⭐ 头像取**昵称**（昵称必填），规则跟主界面**共用** `avatarOf`。
   *
   * ⚠️ 我第一版写的是 `id[0].toUpperCase()` —— 那样「er」显示「E」
   * 而主界面显示「er」，**同一个 agent 在两处长得不一样**（煊指出）。
   */
  const avatarChar = $derived(avatarOf(newNick.trim() || newId.trim()));

  const badgeNick = $derived(
    newNick.trim() || newId.trim() || t().settings.badgeUnnamed,
  );

  /** 已选的标签（按轴顺序 + 自定义放最后） */
  const pickedLabels = $derived.by((): string[] => {
    const out: string[] = [];
    for (const ax of AXES) {
      const side = picked[ax.key];
      if (side) out.push(side === "left" ? ax.left.label() : ax.right.label());
    }

    return out;
  });

  /* ══════════ 3D 倾斜 ══════════
     ⭐ 用 CSS 变量而不是直接写 style.transform：
     "回正"就是清空变量、CSS 默认值 0deg 生效 —— JS 不负责恢复，少一处状态。 */

  const MAX_TILT = 12; // 度。超过 15 会失真（果冻感）

  let badgeEl = $state<HTMLElement | null>(null);

  function onBadgeMove(e: MouseEvent) {
    const el = badgeEl;
    if (!el) return;
    // 尊重「减少动效」偏好 —— 不接管
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;

    const r = el.getBoundingClientRect();
    const px = (e.clientX - r.left) / r.width;
    const py = (e.clientY - r.top) / r.height;

    // 鼠标在右 ⇒ 右边被压下去 ⇒ rotateY 正；鼠标在上 ⇒ 上边翘起 ⇒ rotateX 负
    el.style.setProperty("--rx", `${(-(py - 0.5) * 2 * MAX_TILT).toFixed(2)}deg`);
    el.style.setProperty("--ry", `${((px - 0.5) * 2 * MAX_TILT).toFixed(2)}deg`);
    el.style.setProperty("--mx", `${(px * 100).toFixed(1)}%`);
    el.style.setProperty("--my", `${(py * 100).toFixed(1)}%`);
  }

  function onBadgeEnter() {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    badgeEl?.classList.add("tilting");
  }

  function onBadgeLeave() {
    const el = badgeEl;
    if (!el) return;
    el.classList.remove("tilting");
    el.style.removeProperty("--rx");
    el.style.removeProperty("--ry");
    el.style.removeProperty("--mx");
    el.style.removeProperty("--my");
  }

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

  /* ══════════ 删除（移进回收站）══════════ */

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
      toast = t().settings.toastRenamed(next);
      // ⭐ 刷 store —— 左栏和这里同时更新（一处刷新两处都变）
      await wb.loadAgents();
      setTimeout(() => (toast = null), 3000);
    } catch (e) {
      toast = t().settings.toastRenameFailed(
        e instanceof Error ? e.message : String(e),
      );
      setTimeout(() => (toast = null), 4000);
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
        detailOpen = false;
      }
      toast = t().settings.toastDeleted(target.name);
      // ⭐ 刷 store —— 左栏和这里同时更新
      await wb.loadAgents();
      // 提示 3 秒后自己消失
      setTimeout(() => (toast = null), 3000);
    } catch (e) {
      deleteError = e instanceof Error ? e.message : String(e);
    } finally {
      deleteBusy = false;
    }
  }

  function openCreate() {
    resetForm();
    view = "create";
  }

  function backToList() {
    resetForm();
    view = "list";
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
      await ipc.call("createAgent", {
        id: newId.trim(),
        // ⚠️ 必填，不再是条件展开
        nickname: newNick.trim(),
        ...(buildPersonality() ? { personality: buildPersonality() } : {}),
      });
      confirmOpen = false;
      backToList();
      // ⭐ 刷 store —— 左栏和本节列表是**同一份数据**，一次刷新两处都更新
      await wb.loadAgents();
    } catch (e) {
      createError = e instanceof Error ? e.message : String(e);
    } finally {
      creating = false;
    }
  }
</script>

<!-- ══════════ 列表 ══════════ -->
{#if view === "list"}
  <!-- ⭐ 根容器：撑满 .main 的高度。
       ⚠️ 不写死 min-height —— 煊 2026-11-10：
       「不要怕空 应该撑满就撑满。现在 东西少而已，将来会变多的。」
       东西少的时候留白是对的，但不能靠固定高度把面板钉死。 -->
  <div class="partners-root">
  <div class="head">
    <h2>{t().settings.navPartners}</h2>
    <p class="sub">{t().settings.partnersSub}</p>
    <button class="btn primary" data-testid="partner-new" onclick={openCreate}>
      + {t().settings.newPartner}
    </button>
  </div>

  {#if !loaded}
    <!-- ① 还在找 -->
    <div class="state" data-testid="partners-loading">{t().settings.partnersLoading}</div>
  {:else if loadError}
    <!-- ② 找失败了 —— 如实说，别装成"没有" -->
    <div class="state err" data-testid="partners-error">
      {t().settings.partnersError(loadError)}
      <button class="btn" onclick={() => void reload()}>{t().settings.partnersRetry}</button>
    </div>
  {:else if agents.length === 0}
    <!-- ③ 真的一个都没有 -->
    <div class="state" data-testid="partners-empty">{t().settings.partnersEmpty}</div>
  {:else}
    <!-- ⭐ 通讯录（v3 定的形 → v4 去掉卡壳）—— 一行一个人，微信 / 企业微信那种。
         ⚠️ 不是工牌墙：卡片网格在窄屏会参差、宽屏大片留白，
            「一行就是一行」没有重排这件事 ⇒ 响应式天然好（实测 719→320 行高不变）。
         ⚠️⚠️ v4（#373）：**外面不再套一张卡**。
            这个 class 上一版挂着 border + radius + container-type —— 三层都是错的：
            设置面板自己就是一张浮起的卡（`.sheet`），里面再套一层壳 = 卡中卡；
            而 container-type 挂在带 border 的元素上，@container 又去查它自己 ⇒
            「容器查询查不到自己」（规则永不命中，详情跑到窗口上）。
            现在壳和 container-type 都给了无视觉的 `.partners-root`。 -->
    <div class="contacts" class:show-detail={showDetail}>
      <div class="pane-left">
        <div class="search">
          <input
            type="search"
            data-testid="partner-search"
            placeholder={t().settings.partnersSearch}
            bind:value={query}
          />
        </div>

        <div class="plist" data-testid="partner-list">
          {#each visible as a (a.id)}
            {@const name = a.nickname || a.id}
            <!-- ⭐ 第二行：个性底色 + 评价（v3 稿有，上一版漏了 —— 只渲染了名字） -->
            {@const traits = a.personality ? personalityLabels(a.personality) : []}
            <button
              class="prow"
              class:sel={selected === a.id}
              data-testid="partner-{a.id}"
              onclick={() => {
                selected = a.id;
                detailOpen = true;
              }}
            >
              <span class="rav">{avatarOf(name)}</span>
              <span class="rbody">
                <span class="rline">
                  <span class="rname">{name}</span>
                  <!-- ⚠️ 昵称跟 id 相同 ⇒ 不重复显示 id（"adai adai" 是噪音） -->
                  {#if a.nickname && a.nickname !== a.id}<span class="rid">{a.id}</span>{/if}
                </span>
                {#if traits.length}<span class="rtraits">{traits.join(" · ")}</span>{/if}
              </span>
            </button>
          {:else}
            <!-- ⚠️ 搜不到 ≠ 一个都没有 —— 这两种空必须分开说 -->
            <div class="state" data-testid="partner-nomatch">
              {t().settings.partnersNoMatch(query)}
            </div>
          {/each}
        </div>
      </div>

      <div class="pane-right" data-testid="partner-detail">
        {#if detail}
          {@const name = detail.nickname || detail.id}
          {@const traits = detail.personality ? personalityLabels(detail.personality) : []}
          <!-- 窄屏时才有：返回列表（⚠️ 只换屏，不清选中 —— 回去时它还是选中的） -->
          <button class="dback" onclick={() => (detailOpen = false)}>
            ‹ {t().settings.partnersBack}
          </button>

          <div class="dbody">
            <div class="dhead">
              <div class="dav">{avatarOf(name)}</div>
              <div class="dtitle">
                {#if renamingId === detail.id}
                <!-- 编辑态：回车提交 / Esc 取消 / 失焦提交 -->
                <input
                  class="dname-input"
                  data-testid="partner-rename-input"
                  bind:value={renameDraft}
                  onkeydown={onRenameKey}
                  onblur={() => void commitRename()}
                  disabled={renameBusy}
                  aria-label={t().settings.renameHint}
                />
              {:else}
                <!-- ⚠️ 用 button 不是 div —— 键盘可达（Tab 到、回车进） -->
                <button
                  class="dname"
                  data-testid="partner-rename-{detail.id}"
                  title={t().settings.renameHint}
                  onclick={() => startRename(detail)}
                >
                  {name}<span class="pencil" aria-hidden="true">✏</span>
                </button>
              {/if}
                <!-- ⚠️ 昵称跟 id 相同时不重复显示（跟左栏同一判据 —— "adai / adai" 是噪音） -->
                {#if detail.nickname && detail.nickname !== detail.id}
                  <div class="dmeta">{detail.id}</div>
                {/if}
              </div>
            </div>

            <div class="dsec">
              <div class="dseck">{t().settings.badgeTraits}</div>
              <div class="dsecv" class:empty={traits.length === 0}>
                {traits.length ? traits.join(" · ") : t().settings.badgeUnset}
              </div>
            </div>

            <div class="dsec">
              <div class="dseck">{t().settings.badgeTags}</div>
              {#if detail.personality?.tags?.length}
                <div class="chips">
                  {#each detail.personality.tags as tag (tag)}
                    <span class="chip">{tag}</span>
                  {/each}
                </div>
              {:else}
                <div class="dsecv empty">{t().settings.badgeUntagged}</div>
              {/if}
            </div>

            <div class="dactions">
              <button
                class="btn danger"
                data-testid="partner-del-{detail.id}"
                onclick={() => openDelete({ id: detail.id, name })}
              >
                {t().settings.partnerRemove}
              </button>
            </div>
          </div>
        {:else}
          <div class="dempty" data-testid="partner-detail-empty">
            <!-- ⚠️ 单色 SVG，不用 emoji —— 彩色 emoji 在深色主题下会跳色（v2 稿定的） -->
            <svg
              class="dempty-ic"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="1.4"
              stroke-linecap="round"
              aria-hidden="true"
            >
              <circle cx="12" cy="8" r="3.6" />
              <path d="M4.5 20c0-3.6 3.4-6 7.5-6s7.5 2.4 7.5 6" />
            </svg>
            {t().settings.partnersPickOne}
          </div>
        {/if}
      </div>
    </div>
  {/if}
  </div>

<!-- ══════════ 创建 ══════════ -->
{:else}
  <!-- ⚠️ 这里必须包一层 flex column：`.main` 是 `overflow:auto`，
       直接放 head/split/foot 的话，内容一多 foot 就被推到下面看不见了
       （2026-10-25 煊：「提交取消跑下面去了」）。
       ⇒ `.scroll` 内部滚动，`.foot` 永远贴底。 -->
  <div class="create">
    <div class="head">
      <h2>{t().settings.createTitle}</h2>
      <!-- ⚠️ 这句约束**只在这里说一次**。
           2026-10-25 踩过：标题下一处 + 表格签署栏一处 = 说两遍（煊指出了）。
           签署栏已经删掉（「申请人：你 / 日期：今天」纯装饰，没人要看），
           这句是真实约束（id 和个性底色确实改不了），所以留在这里。 -->
      <p class="sub">{t().settings.createSub}</p>
      <button class="btn" onclick={backToList}>{t().settings.back}</button>
    </div>

    <div class="scroll">
      <div class="split">
    <!-- ⭐ **入职申请表** —— 表格线是这张表的核心视觉（v2 稿）。
         ⚠️ 但**不为像表而加无用字段**：工号/部门/入职日期对人类员工成立、对 agent 不成立。
         这张表只有三样真东西：它叫什么、你怎么叫它、它什么样。 -->
    <div class="doc" data-testid="apply-doc">
      <!-- 表头：标题 + 副标题 + 编号 -->
      <div class="doc-head">
        <div class="doc-title">{t().settings.docTitle}</div>
        <div class="doc-sub">{t().settings.docSub}</div>
        <div class="doc-no" data-testid="doc-no">{t().settings.docNo(docNo)}</div>
      </div>

      <!-- 一 · 身份 -->
      <div class="doc-sec">
        <div class="doc-sec-h">{t().settings.idSection}</div>

        <div class="row">
          <div class="rk">{t().settings.rowId} <span class="req">*</span></div>
          <div class="rv">
            <input
              class="input"
              class:bad={idError !== null}
              data-testid="in-id"
              bind:value={newId}
              placeholder={t().settings.idPlaceholder}
              autocomplete="off"
              spellcheck="false"
            />
            <div class="hint" class:err={idError !== null}>
              {idError ?? t().settings.idHint}
            </div>
          </div>
        </div>

        <!-- 昵称 —— ⚠️ 必填（工牌和左栏头像都取它） -->
        <div class="row">
          <div class="rk">{t().settings.rowNick} <span class="req">*</span></div>
          <div class="rv">
            <input
              id="in-nick"
              class="input sans"
              class:bad={nickError !== null}
              data-testid="in-nick"
              bind:value={newNick}
              placeholder={t().settings.nickPlaceholder}
              autocomplete="off"
            />
            <div class="hint" class:err={nickError !== null}>
              {#if nickError}
                {nickError}
              {:else if newNick.trim()}
                {t().settings.nickAvatarHint(avatarOf(newNick.trim()))}
              {:else}
                {t().settings.nickHint}
              {/if}
            </div>
          </div>
        </div>
      </div>

      <!-- 二 · 个性底色 -->
      <div class="doc-sec">
        <div class="doc-sec-h">{t().settings.personalitySection}</div>
        <div class="row">
          <div class="rk"></div>
          <div class="rv">
            <div class="hint" style="margin:0 0 6px">{t().settings.personalityDesc}</div>
            <div class="axes">
          {#each AXES as ax (ax.key)}
            <div class="axis">
              <div class="aname">{ax.name()}</div>
              <div class="aopts">
                {#each [{ side: "left" as const, label: ax.left.label() }, { side: "right" as const, label: ax.right.label() }] as o (o.side)}
                  <button
                    class="opt"
                    class:on={picked[ax.key] === o.side}
                    data-testid="axis-{ax.key}-{o.side}"
                    onclick={() =>
                      (picked[ax.key] = picked[ax.key] === o.side ? null : o.side)}
                  >{o.label}</button>
                {/each}
              </div>
              <span class="astate" class:set={picked[ax.key] !== null}>
                {picked[ax.key] === null ? t().settings.notSet : t().settings.isSet}
              </span>
            </div>
            {/each}
            </div>
          </div>
        </div>
      </div>

      <!-- 三 · 评价 —— ⭐ 标准 Tag Input：
           标签和输入框**同一个外框**，Enter / 逗号加，Backspace 删最后一个，点 × 删。
           ⚠️ 没有「+」按钮（那不是标准）。 -->
      <div class="doc-sec">
        <div class="doc-sec-h">{t().settings.customSection}</div>
        <div class="row">
          <div class="rk">{t().settings.rowTags}</div>
          <div class="rv">
            <div class="hint" style="margin:0 0 6px">{t().settings.customDesc}</div>

        <div class="chips" class:bad={tagDraftTooLong} data-testid="chips">
          <ul class="chips-list" role="list">
            {#each tags as tag, i (tag + i)}
              <li class="tag">
                {tag}
                <button
                  class="tag-x"
                  data-testid="tag-rm-{i}"
                  aria-label={t().settings.tagRemove(tag)}
                  title={t().settings.tagRemove(tag)}
                  onclick={() => removeTag(i)}
                >
                  <svg viewBox="0 0 8 8" fill="none" stroke="currentColor" stroke-width="1.6"
                       stroke-linecap="round" aria-hidden="true">
                    <path d="M1.5 1.5l5 5M6.5 1.5l-5 5"/>
                  </svg>
                </button>
              </li>
            {/each}
          </ul>
          <input
            class="chips-entry"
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
              <div class="chips-hint" class:err={tagHintIsErr} data-testid="tag-hint">{tagHintText}</div>
            {/if}
          </div>
        </div>
      </div>
    </div>

    <!-- ⭐ 工牌：用户填什么，它显示什么 -->
    <aside class="badge-col">
      <div
        class="badge"
        class:tilting={false}
        bind:this={badgeEl}
        onmouseenter={onBadgeEnter}
        onmousemove={onBadgeMove}
        onmouseleave={onBadgeLeave}
        data-testid="badge"
      >
        <div class="shine"></div>
        <div class="hole"></div>
        <div class="bf">
          <div class="bav" data-testid="badge-avatar">{avatarChar}</div>
          <div class="bnick" class:empty={!newNick.trim() && !newId.trim()} data-testid="badge-nick">
            {badgeNick}
          </div>
          <div class="bid" class:empty={!newId.trim()} data-testid="badge-id">
            {newId.trim() ? `id ${newId.trim()}` : "id —"}
          </div>
        </div>
        <div class="bb">
          <div class="brow">
            <span class="bk">{t().settings.badgeTraits}</span>
            <span class="bv" class:empty={pickedLabels.length === 0} data-testid="badge-traits">
              {pickedLabels.length ? pickedLabels.join("、") : t().settings.notSet}
            </span>
          </div>
          <!-- ⭐ 评价：自己加的标签（煊说「工卡太空」⇒ 多一行填满版面） -->
          <div class="brow">
            <span class="bk">{t().settings.badgeTags}</span>
            <span class="bv" class:empty={tags.length === 0} data-testid="badge-tags">
              {tags.length ? tags.join("、") : t().settings.badgeUntagged}
            </span>
          </div>
          <div class="brow">
            <span class="bk">{t().settings.badgeJoined}</span>
            <span class="bv">{t().settings.badgeToday}</span>
          </div>
        </div>
        <div class="bfoot">LEGION</div>
      </div>
      </aside>
      </div>
    </div>

    <div class="foot">
    {#if createError}
      <span class="cerr">{t().settings.createFailed(createError)}</span>
    {/if}
    <button class="btn" onclick={backToList}>{t().settings.cancel}</button>
    <button
      class="btn primary"
      data-testid="btn-create"
      disabled={!canSubmit || creating}
      onclick={() => (confirmOpen = true)}
      >{t().settings.submitApply}</button>
    </div>
  </div>
{/if}

<!-- ══════════ 二次确认 ══════════ -->
{#if confirmOpen}
  <div class="mscrim" role="presentation">
    <div class="modal" role="dialog" aria-modal="true">
      <h3>{t().settings.confirmTitle}</h3>
      <p>{t().settings.confirmBody}</p>
      <div class="who">
        <div>{t().settings.confirmId(newId.trim())}</div>
        {#if newNick.trim()}<div>{t().settings.confirmNick(newNick.trim())}</div>{/if}
        <div>
          {pickedLabels.length
            ? t().settings.confirmTraits(pickedLabels.join("、"))
            : t().settings.confirmTraitsUnset}
        </div>
        <div>
          {tags.length
            ? t().settings.confirmTags(tags.join("、"))
            : t().settings.confirmTagsUnset}
        </div>
      </div>
      <p class="warn">{t().settings.confirmWarn}</p>
      <div class="mact">
        <button class="btn" onclick={() => (confirmOpen = false)}>
          {t().settings.confirmThinkAgain}
        </button>
        <button class="btn primary" disabled={creating} onclick={() => void doCreate()}>
          {creating ? t().settings.creating : t().settings.confirmOk}
        </button>
      </div>
    </div>
  </div>
{/if}

<!-- ══════════ 删除确认 ══════════
     ⚠️ 删的是**人格**（profile 里是 memory.redb），不是配置。
     所以：① 要输 id 才能删（不是点一下就删）② **明说会进回收站、能找回来**
     ⚠️ 但**不写磁盘路径**（2026-10-25 煊：技术性 tips 不上 UI）——
        用户不需要知道东西被挪到哪，只需要知道「还能找回来」。 -->
{#if deleting}
  <div class="mscrim" role="presentation">
    <div class="modal" role="dialog" aria-modal="true" data-testid="delete-modal">
      <h3>{t().settings.deleteTitle(deleting.name)}</h3>
      <p>{t().settings.deleteBody(deleting.memory)}</p>

      <p class="confirm-prompt">{t().settings.deleteConfirmPrompt}</p>
      <input
        class="confirm-input"
        data-testid="delete-confirm-input"
        bind:value={deleteConfirmText}
        placeholder={t().settings.deleteConfirmPlaceholder}
        autocomplete="off"
        spellcheck="false"
      />

      {#if deleteError}
        <p class="warn">{t().settings.deleteFailed(deleteError)}</p>
      {/if}

      <div class="safe-note">{t().settings.deleteSafeNote}</div>

      <div class="mact">
        <button class="btn" onclick={() => (deleting = null)}>
          {t().settings.deleteCancel}
        </button>
        <button
          class="btn danger"
          data-testid="delete-ok"
          disabled={deleteConfirmText.trim() !== deleting.id || deleteBusy}
          onclick={() => void doDelete()}
        >
          {t().settings.deleteConfirm}
        </button>
      </div>
    </div>
  </div>
{/if}

<!-- 删除后的一次性提示 -->
{#if toast}
  <div class="toast" data-testid="toast">{toast}</div>
{/if}

<style>
  /* ══════════ 通用 ══════════ */
  .head {
    position: relative;
    padding-right: 120px;
  }
  /* ⚠️ 跟 SettingsPanel 的 `.main h2` **同值** —— 别自己写 15px/650。
     煊 2026-11-10：「伙伴的标题跟其他的 大小不一样」。
     同名同语义的标题只有一个尺寸（`--fs-body` / `--fw-medium`）。 */
  .head h2 {
    margin: 0 0 var(--sp-1);
    font-size: var(--fs-body);
    font-weight: var(--fw-medium);
    color: var(--text-1);
  }
  .sub {
    margin: 0 0 var(--sp-5);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }
  .head > :global(.btn),
  .head > .btn {
    position: absolute;
    top: 0;
    right: 0;
  }
  .btn {
    font: inherit;
    font-size: 12px;
    padding: 6px 12px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-1);
    cursor: pointer;
  }
  .btn:hover {
    background: var(--hover);
    border-color: var(--border-hi);
  }
  .btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }
  .btn.primary:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  /* ══════════ 列表 ══════════ */
  .state {
    padding: 22px 0;
    font-size: 12px;
    color: var(--text-3);
  }
  .state.err {
    color: var(--danger);
  }
  .state :global(.btn) {
    margin-left: 10px;
  }

  /* ══════════ ① 通讯录（v4 稿 · 无卡片）══════════
     ⭐ 一行一个人。不是卡片网格 ——
        「一行就是一行」没有重排这件事 ⇒ 响应式天然好
        （实测 719px → 320px 行高完全不变，无横向溢出；
          卡片网格那种是结构性问题，调 padding 救不回来）。

     ## ⚠️⚠️ v4（#373）：这一节**不再套容器卡**

     设置面板本身就是一张浮起的卡（`.sheet`：pane 底 + 12px 圆角 + 阴影 + 一圈 ring）。
     上一版在里面又画了一层 `border` + `radius` ⇒ **卡中卡**
     （煊 2026-11-10：「本来就不应该在里面搞个 card」）。

     判据：**面板里的一节只允许出现「分隔手段」（一条缝 / 间距 / 底色），不允许出现「壳」。**
     对照：同一张卡里的外观 / 快捷键 / 平台工具 / 账户都是 `.row { padding: 14px 0 }`，
     无边框无底色 —— 伙伴这一节不该比它们多一层。

     ## 分栏靠什么

     一条 1px hairline（`--border-soft`）+ 选中行左侧一根 2px accent 竖条。
     不靠底色差、不做浮起、不做圆角。

     ## ⚠️⚠️ container-type 必须挂在**无视觉的容器**上

     上一版挂在带 border 的 `.contacts` 上，而 `@container` 里的规则又写给它自己
     ⇒ **容器查询查不到自己**：针对自身的规则没有祖先容器可查、永不命中
     （`position: relative` 塌成 `static`，`display: block` 也失效），
     而针对后代的 `absolute; inset: 0` 全都生效 ⇒ 详情跑到整个窗口上。

     现在挂在 `.partners-root`（这个 div 自己没任何视觉）。 */
  /* ⭐ 撑满 —— 让 `.contacts` 吃掉剩余高度，列表和详情各自滚。
     ⚠️ 留白是正常的（东西少的时候），但不能靠固定高度把面板钉在 380px。 */
  .partners-root {
    display: flex;
    flex-direction: column;
    /* 100% = .main 的内容盒高度（它有确定高度，来自 flex:1） */
    height: 100%;
    min-height: 0;
    /* ⚠️ 挂在这里而不是 `.contacts` —— 见上面那段（查不到自己） */
    container-type: inline-size;
    container-name: contacts;
  }
  .head {
    flex: 0 0 auto;
  }

  /* ⚠️ 叫 `.contacts` 不叫 `.split` —— 创建页那边已经有一个 `.split`（左右分栏表单），
     同名会互相覆盖（实测：那边 `align-items: flex-start` 盖掉了这里的 `stretch`，
     结果两栏都不撑满）。 */
  .contacts {
    display: flex;
    align-items: stretch;
    /* ⭐ 弹性吃掉剩余高度；min-height 0 让内部滚动生效（否则会撑破） */
    flex: 1 1 auto;
    min-height: 0;
    /* 无 border / radius / 背景 —— 那就是「卡片壳」，是这一版要否掉的东西 */
  }
  .pane-left {
    flex: 0 0 250px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    /* ⭐ 分栏就靠这 1px，别的什么都不加 */
    border-right: 1px solid var(--border-soft);
  }
  .pane-right {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    /* ⚠️ 跟面板同底 —— 上一版是 `--pane-2`（第三种底色）⇒ 看着像面板里又开了一个面板 */
    padding-left: var(--sp-2);
  }

  /* 搜索 */
  .search {
    padding: var(--sp-2);
    border-bottom: 1px solid var(--border);
  }
  .search input {
    width: 100%;
    font: inherit;
    font-size: 12px;
    padding: var(--sp-1) var(--sp-2);
    background: var(--sunken);
    color: var(--text-1);
    border: 1px solid var(--border);
    border-radius: 5px;
    outline: none;
  }
  .search input::placeholder {
    color: var(--text-4);
  }
  .search input:focus {
    border-color: var(--accent);
  }

  /* 列表 —— 一行一个人 */
  /* ⚠️ 有内边距 —— 行的底色（hover / 选中）不能贴着面板边框，
     否则看起来像一整块糊在框上（煊 2026-11-10：「没有 padding 显得跟边框贴一起」）。 */
  .plist {
    flex: 1 1 auto;
    overflow-y: auto;
    /* 上下 4 / 左右 8 —— 行内还有 12px，合计离边框 20px（设计稿的间距节奏） */
    padding: var(--sp-1) var(--sp-2);
  }
  /* ⭐ item 的样子**照抄侧栏的会话项**（Sidebar.svelte 的 `.agent`）——
     同一个应用里「一行一个人」只该有一种长相，不另发明一套。
     实测差异点：侧栏是 **9px 圆角方块 + 琥珀色头像**，不是蓝色圆形。 */
  /* ⚠️ 叫 `.prow` 不叫 `.row` —— 创建页那边已有 `.row`（表单行 `padding: 4px 20px`
     + 虚线分隔），同名会盖掉这里的内边距（实测发生）。 */
  .prow {
    /* ⭐ 选中竖条要相对它定位 */
    position: relative;
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border: 0;
    background: transparent;
    cursor: pointer;
    border-radius: var(--r-item);
    text-align: left;
    font-family: inherit;
    color: inherit;
    transition: background 0.13s;
  }
  .prow:hover {
    background: var(--hover);
  }
  /* ⭐ 选中态（v4 方案 A）：**不换底**，靠左侧 2px accent 竖条 + 名字加粗。
     ⚠️ 上一版是 `background: var(--pane-2)` —— 而面板底就是 `--pane`，
        两者贴得太近，暗色下几乎看不出选中；而竖条吃的是 accent，跟底色无关。 */
  .prow.sel .rname {
    font-weight: var(--fw-medium);
  }
  .prow.sel::before {
    content: "";
    position: absolute;
    /* 往左探到 `.plist` 的内边距里（那里有 8px 空地，不压内容） */
    left: calc(var(--sp-2) * -1 + 2px);
    top: var(--sp-2);
    bottom: var(--sp-2);
    width: 2px;
    border-radius: 1px;
    background: var(--accent);
  }
  .rav {
    width: 30px;
    height: 30px;
    flex: 0 0 30px;
    border-radius: 9px;
    display: grid;
    place-items: center;
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    background: var(--accent-soft);
    color: var(--accent);
    user-select: none;
  }
  /* ⭐ 两行：上面「名字 + id」，下面「个性底色 + 评价」（v3 稿有，上一版漏了） */
  .rbody {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .rline {
    display: flex;
    align-items: baseline;
    gap: var(--sp-1);
    min-width: 0;
    /* ⚠️ 不换行 —— 名字太长就省略号 */
    white-space: nowrap;
  }
  .rname {
    font-size: 12.5px;
    color: var(--text-1);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rid {
    font-size: 11px;
    color: var(--text-4);
    flex: 0 0 auto;
  }
  .rtraits {
    font-size: 11px;
    color: var(--text-4);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* ══════════ 右栏：详情 ══════════ */
  .dbody {
    flex: 1 1 auto;
    overflow-y: auto;
    padding: var(--sp-4);
    /* ⚠️ 纵向 flex —— 让「移除」靠 margin-top:auto 落到右下角 */
    display: flex;
    flex-direction: column;
  }
  .dhead {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding-bottom: var(--sp-3);
    border-bottom: 1px solid var(--border);
  }
  .dav {
    flex: 0 0 44px;
    width: 44px;
    height: 44px;
    border-radius: 13px;
    display: grid;
    place-items: center;
    font-size: 17px;
    font-weight: var(--fw-strong);
    background: var(--accent-soft);
    color: var(--accent);
    user-select: none;
  }
  .dtitle {
    min-width: 0;
  }
  /* 昵称 —— 可点击进入编辑（是个 button，键盘可达） */
  .dname {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 0;
    margin: 0;
    font: inherit;
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    color: var(--text-1);
    background: transparent;
    border: 0;
    border-radius: 4px;
    cursor: text;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 100%;
  }
  .dname:hover {
    background: var(--hover);
  }
  /* 铅笔：平时淡，悬停/聚焦变亮 —— 暗示「这里能改」 */
  .pencil {
    font-size: 10px;
    color: var(--text-4);
    opacity: 0.45;
    flex: 0 0 auto;
  }
  .dname:hover .pencil,
  .dname:focus-visible .pencil {
    opacity: 1;
  }
  .dname-input {
    width: 100%;
    max-width: 220px;
    font: inherit;
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    padding: var(--sp-1) var(--sp-2);
    color: var(--text-1);
    background: var(--pane);
    border: 1px solid var(--accent);
    border-radius: 4px;
    outline: none;
  }
  .dmeta {
    margin-top: var(--sp-1);
    font-size: 11.5px;
    color: var(--text-4);
  }

  .dsec {
    padding-top: var(--sp-3);
  }
  .dseck {
    font-size: 11px;
    font-weight: 650;
    color: var(--text-4);
    letter-spacing: 0.03em;
    margin-bottom: var(--sp-1);
  }
  .dsecv {
    font-size: 12.5px;
    color: var(--text-1);
    line-height: 1.6;
  }
  .dsecv.empty {
    color: var(--text-4);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-1);
  }
  .chip {
    font-size: 11px;
    line-height: 1;
    padding: var(--sp-1) var(--sp-2);
    border-radius: 4px;
    background: var(--sunken);
    color: var(--text-2);
    border: 1px solid var(--border);
    white-space: nowrap;
  }

  /* ⭐ action 在底部右下角 */
  .dactions {
    display: flex;
    gap: var(--sp-2);
    justify-content: flex-end;
    margin-top: auto;
    padding-top: var(--sp-4);
  }

  .dempty {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-2);
    padding: var(--sp-6) var(--sp-4);
    font-size: 12px;
    color: var(--text-4);
    text-align: center;
  }
  .dempty-ic {
    width: 30px;
    height: 30px;
    color: var(--text-5);
    opacity: 0.7;
  }

  /* 窄屏返回条 —— 宽屏不存在 */
  .dback {
    display: none;
    /* ⚠️ 不要 width: 100% —— 它是个「回去」的链接，不是一条栏，
       拉满整行会看着像又一个按钮区 */
    align-self: flex-start;
    font: inherit;
    font-size: 12.5px;
    text-align: left;
    padding: var(--sp-1) var(--sp-2);
    margin-bottom: var(--sp-2);
    background: transparent;
    color: var(--text-2);
    border: 0;
    border-radius: var(--r-sm);
    cursor: pointer;
  }
  .dback:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* ⭐ 窄屏（内容区 < 620）：**两屏切换**，不是覆盖层

     ⚠️⚠️ 这里换掉了 v3 的做法。v3 是：
         `.pane-right { position: absolute; inset: 0 }` + `.contacts { position: relative }`，
         而那条 `position: relative` 写在 `@container` 里、查的又是 `.contacts` 自己
         ⇒ 永不命中、盒子塌成 `static` ⇒ 详情盖满整个窗口（#373）。

     现在：不动定位，只切 `display`。没有包含块 → 也就没有「盖住谁」这个问题。
     ⚠️ `.pane-left` 的 `flex: 0 0 250px` 在 column 方向下是**高度**，必须改回弹性。 */
  @container contacts (max-width: 620px) {
    .contacts {
      flex-direction: column;
    }
    .pane-left {
      flex: 1 1 auto;
      border-right: 0;
    }
    .pane-right {
      display: none;
      flex: 1 1 auto;
      padding-left: 0;
    }
    /* 点了人 ⇒ 列表让位、详情上来（**不是盖**，是同一块地方的另一个人） */
    .contacts.show-detail .pane-left {
      display: none;
    }
    .contacts.show-detail .pane-right {
      display: flex;
    }
    .contacts.show-detail .dback {
      display: flex;
    }
    .head .sub {
      display: none;
    }
    .dbody {
      padding: var(--sp-3);
    }
  }

  .btn.danger {
    color: var(--danger);
    border-color: var(--danger);
  }
  .btn.danger:hover {
    background: var(--danger);
    color: var(--pane);
  }

  /* ══════════ 创建：左右分栏 ══════════
     ⚠️ 尺寸算过：可用宽约 872，表单弹性 + gap 28 + 工牌 300。 */
  /* ⚠️ 创建视图必须自己撑满 + 内部滚动，否则 `.main` 的 `overflow:auto`
     会把 foot 推到内容后面（用户要滚才能看到提交按钮）。 */
  .create {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* ⚠️ 留底部余量：内容刚好撑满时，1-2px 的渲染差异会切到最后一行的下半
       （实测签署栏「日期：今天」被切） */
    padding-bottom: 14px;
  }

  .split {
    display: flex;
    gap: 28px;
    align-items: flex-start;
  }
  /* ══════════ 入职申请表（v2 稿的视觉）══════════
     ⚠️ **表格线是这张表的核心视觉** —— 它让用户知道自己在「办一件事」，
        不是在「改设置」。但**不为像表而加无用字段**。 */
  .doc {
    flex: 1;
    min-width: 0;
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    background: var(--pane-2);
    overflow: hidden;
  }

  /* 表头：标题 + 副标题 + 编号，下边一条**粗线**（表格的气质来源） */
  .doc-head {
    display: flex;
    align-items: flex-end;
    gap: 12px;
    padding: 8px 20px 6px;
    border-bottom: 2px solid var(--border-strong);
  }
  .doc-title {
    font-size: 19px;
    font-weight: 700;
    letter-spacing: 0.12em;
    color: var(--text-1);
  }
  .doc-sub {
    font-size: 11px;
    color: var(--text-4);
    letter-spacing: 0.06em;
    padding-bottom: 3px;
  }
  .doc-no {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-4);
  }

  /* 分节：每节下面一条细线 */
  .doc-sec {
    border-bottom: 1px solid var(--border-soft);
  }
  .doc-sec:last-of-type {
    border-bottom: 0;
  }
  .doc-sec-h {
    padding: 6px 20px 0;
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.1em;
    color: var(--accent);
  }

  /* 表行：左栏标题 + 右栏内容，行间**虚线**（像真表格的格线） */
  .row {
    display: flex;
    align-items: flex-start;
    gap: 14px;
    padding: 4px 20px;
  }
  .row + .row {
    border-top: 1px dashed var(--border-soft);
  }
  .rk {
    flex: 0 0 72px;
    padding-top: 7px;
    font-size: 12px;
    color: var(--text-3);
  }
  .rv {
    flex: 1;
    min-width: 0;
  }

  .input.sans {
    font-family: var(--font-sans);
  }
  .input {
    font: inherit;
    font-family: var(--font-mono);
    font-size: 13px;
    padding: 8px 11px;
    width: 220px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-1);
  }
  .input:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }
  .input.bad {
    border-color: var(--danger);
    box-shadow: 0 0 0 3px var(--danger-bg);
  }
  .hint {
    font-size: 11px;
    color: var(--text-4);
    margin-top: 5px;
  }
  .hint.err {
    color: var(--danger);
  }

  .axes {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .axis {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 6px 10px;
    border-radius: var(--r-sm);
  }
  .axis:hover {
    background: var(--sunken);
  }
  .aname {
    width: 56px;
    flex: 0 0 56px;
    font-size: 12px;
    color: var(--text-3);
  }
  .aopts {
    display: flex;
    gap: 6px;
  }
  .opt {
    font: inherit;
    font-size: 12px;
    padding: 4px 13px;
    border-radius: 999px;
    cursor: pointer;
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-2);
  }
  .opt:hover {
    border-color: var(--border-hi);
    color: var(--text-1);
  }
  .opt.on {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent);
    font-weight: 600;
  }
  /* 紧跟选项，不 margin-left:auto（那会拉开一大片空白，读起来像另一列） */
  .astate {
    margin-left: 10px;
    font-size: 11px;
    color: var(--text-5);
  }
  .astate.set {
    color: var(--accent);
  }

  /* ══════════ 评价标签 = 标准 Tag Input / Chips Input ══════════
     ⚠️ 关键契约（UI Anatomy #tag-input）：
        标签和输入框**同一个外框** · Enter/分隔符加 · Backspace 删最后一个 · 点 × 删
     ⚠️ 没有「+」按钮 —— 那是我想出来的，不是标准。 */
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    min-height: 34px;
    padding: 4px 8px;
    width: 280px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane);
  }
  .chips:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }
  .chips.bad {
    border-color: var(--danger);
    box-shadow: 0 0 0 3px var(--danger-soft);
  }
  .chips-list {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .chips-list:empty {
    display: none;
  }
  .tag {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11.5px;
    padding: 2px 4px 2px 9px;
    border-radius: 999px;
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    color: var(--accent);
  }
  .tag-x {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 15px;
    height: 15px;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    opacity: 0.55;
    cursor: pointer;
    border-radius: 50%;
  }
  .tag-x:hover {
    opacity: 1;
    background: var(--accent-hi);
  }
  .tag-x:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .tag-x svg {
    width: 8px;
    height: 8px;
    display: block;
  }
  .chips-entry {
    flex: 1;
    min-width: 76px;
    padding: 3px 2px;
    border: 0;
    outline: none;
    background: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--text-1);
  }
  .chips-entry::placeholder {
    color: var(--text-5);
  }
  .chips-hint {
    margin-top: 5px;
    font-size: 11px;
    color: var(--text-4);
  }
  .chips-hint.err {
    color: var(--danger);
  }
  .req {
    color: var(--accent);
  }
  .confirm-prompt {
    margin-top: 12px;
  }
  .confirm-input {
    width: 100%;
    margin-top: 8px;
    padding: 7px 10px;
    font: inherit;
    font-family: var(--font-mono);
    font-size: 13px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane);
    color: var(--text-1);
  }
  .confirm-input:focus {
    outline: none;
    border-color: var(--danger);
    box-shadow: 0 0 0 3px var(--danger-soft);
  }
  .safe-note {
    margin-top: 10px;
    padding: 9px 11px;
    border-radius: var(--r-sm);
    background: var(--sunken);
    font-size: 11.5px;
    line-height: 1.65;
    color: var(--text-3);
  }
  .btn.danger {
    color: var(--danger);
    border-color: var(--danger-line);
    background: var(--danger-soft);
  }
  .btn.danger:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .toast {
    position: fixed;
    bottom: 24px;
    left: 50%;
    transform: translateX(-50%);
    padding: 9px 16px;
    border-radius: var(--r-sm);
    background: var(--pane-2);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-pop);
    font-size: 12px;
    color: var(--text-1);
    z-index: 20;
  }

  /* ══════════ 工牌 ══════════
     perspective 放在**父层** —— 它只对子元素的 3D 变换生效。 */
  /* ⚠️ **不用 `position: sticky`** —— 它在一个 `overflow-y: auto` 的滚动容器里
     会被「贴住」，结果工牌下面的说明文字被裁掉一半（2026-10-25 实测）。
     整页内容不高，跟着一起滚就行。 */
  .badge-col {
    flex: 0 0 300px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding-bottom: 4px;
    perspective: 900px;
  }
  /* ⚠️ **标准证件比例 CR80 54:86 = 0.628**，跟工牌墙同一套。
     300 宽 ⇒ 300 / 0.628 = 478 高。
     ⚠️ 用 `aspect-ratio` 锁死，不靠内容撑 —— 靠内容撑实测只有 339（比例漂成 0.89）。 */
  .badge {
    width: 300px;
    aspect-ratio: 54 / 86;
    display: flex;
    flex-direction: column;
    border-radius: 16px;
    overflow: hidden;
    position: relative;
    background: var(--pane-2);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-card);
    /* 默认回正：--rx / --ry 不设就是 0deg */
    transform: rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg));
    transform-style: preserve-3d;
    will-change: transform;
    transition:
      transform 0.45s cubic-bezier(0.22, 0.61, 0.36, 1),
      box-shadow 0.45s ease;
  }
  /* 鼠标进入后关掉过渡 —— 否则每次 mousemove 都在追一个 0.45s 动画（橡皮筋感） */
  .badge.tilting {
    transition:
      transform 0.06s linear,
      box-shadow 0.2s ease;
    box-shadow: var(--shadow-pop);
  }
  .badge.tilting .shine {
    opacity: 1;
  }

  .shine {
    position: absolute;
    inset: 0;
    pointer-events: none;
    z-index: 3;
    opacity: 0;
    transition: opacity 0.3s ease;
    /* token-exempt: 这是 3D 倾斜时的**材质高光**（光照在卡片表面），
       跟主题色无关 —— 高光永远是"白"的，深色主题下反而更明显。
       用主题 token 会让它变成"跟界面同色的亮斑"，那就不是高光了。 */
    background: radial-gradient(
      420px circle at var(--mx, 50%) var(--my, 0%),
      rgba(255, 255, 255, 0.16),
      transparent 55%
    );
  }

  .hole {
    position: absolute;
    top: 13px;
    left: 50%;
    transform: translateX(-50%);
    width: 44px;
    height: 10px;
    border-radius: 999px;
    background: var(--bg);
    border: 1px solid var(--border-strong);
    /* token-exempt: 挂绳孔的「凹槽暗部」—— 表达的是**物理凹陷的明暗关系**，不是主题色。
       它必须在浅色和深色主题下都成立（黑色半透明遮罩两种底都吃），
       换成主题 token 反而会让凹槽在某个主题下失去凹陷感（浅底上浅阴影 = 看不见）。 */
    box-shadow: inset 0 1px 3px rgba(0, 0, 0, 0.28);
    z-index: 2;
  }

  /* ⚠️ 脸区 `flex:1` + 内容**垂直居中** —— 标准比例下身高 478，
     脸区按内容高度的话下半会空一大块（设计稿踩过：空 180px）。 */
  .bf {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 24px 20px;
    text-align: center;
    background: linear-gradient(180deg, var(--accent-soft) 0%, transparent 85%);
    border-bottom: 1px solid var(--border-soft);
  }
  .bav {
    width: 88px;
    height: 88px;
    border-radius: 50%;
    margin: 0 auto 14px;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 36px;
    font-weight: 600;
    color: var(--accent);
    background: var(--pane);
    border: 2px solid var(--accent-line);
  }
  .bnick {
    font-size: 19px;
    font-weight: 650;
    line-height: 1.3;
    word-break: break-word;
  }
  .bnick.empty {
    color: var(--text-5);
    font-weight: 400;
    font-style: italic;
  }
  .bid {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-4);
    margin-top: 5px;
    word-break: break-all;
  }
  .bid.empty {
    color: var(--text-5);
  }

  .bb {
    flex: 0 0 auto;
    padding: 16px 20px 18px;
    display: flex;
    flex-direction: column;
    gap: 11px;
  }
  .brow {
    display: flex;
    gap: 10px;
    font-size: 13px;
    line-height: 1.55;
  }
  .bk {
    flex: 0 0 32px;
    color: var(--text-4);
  }
  .bv {
    flex: 1;
    min-width: 0;
    word-break: break-word;
  }
  .bv.empty {
    color: var(--text-5);
  }
  .bfoot {
    background: var(--accent);
    color: var(--on-accent);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.26em;
    text-align: center;
    padding: 7px 0;
  }

  /* ⚠️ 无障碍：用户要求减少动效时不倾斜（硬要求，不是可选项） */
  @media (prefers-reduced-motion: reduce) {
    .badge {
      transform: none !important;
      transition: none !important;
    }
    .shine {
      display: none;
    }
  }

  /* ══════════ 底部按钮 ══════════ */
  .foot {
    flex: 0 0 auto;
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 10px;
    padding-top: 14px;
    margin-top: 14px;
    border-top: 1px solid var(--border-soft);
  }
  .cerr {
    margin-right: auto;
    font-size: 12px;
    color: var(--danger);
  }

  /* ══════════ 二次确认 ══════════ */
  .mscrim {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 20;
  }
  .modal {
    width: 420px;
    padding: 20px 22px 16px;
    border-radius: var(--r-pane);
    background: var(--pane-2);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-pop);
  }
  .modal h3 {
    margin: 0 0 8px;
    font-size: 14px;
  }
  .modal p {
    margin: 0 0 8px;
    font-size: 12px;
    color: var(--text-2);
    line-height: 1.7;
  }
  .who {
    font-family: var(--font-mono);
    font-size: 12px;
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    padding: 9px 11px;
    margin: 12px 0;
    line-height: 1.7;
    color: var(--text-1);
  }
  .warn {
    color: var(--danger);
  }
  .mact {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
</style>
