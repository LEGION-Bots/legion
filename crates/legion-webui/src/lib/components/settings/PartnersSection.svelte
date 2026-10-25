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

  // 列表三态：加载中 / 有数据 / 出错。⚠️ 三者互斥，不能合并。
  // ⭐ 全部来自 store（**不自己发 IPC**）
  const agents = $derived(wb.profiles);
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
    <!-- ⭐ 工牌墙 —— 列表不是「一行字」，是「一面墙」：每张 mini 工牌是这个人的样子。
         ⚠️ 标准证件比例 CR80 54:86 = 0.628（靠 CSS `aspect-ratio` 锁死，不靠内容撑） -->
    <div class="wall">
      {#each agents as a (a.id)}
        {@const name = a.nickname || a.id}
        {@const traits = a.personality ? personalityLabels(a.personality) : []}
        <div class="bcard" data-testid="partner-{a.id}">
          <!-- ⚠️ 单个垃圾桶 SVG，不用「⋯」（煊：这不是删除图标），也不用 emoji -->
          <button
            class="bc-del"
            data-testid="partner-del-{a.id}"
            aria-label={t().settings.deleteConfirm}
            title={t().settings.deleteConfirm}
            onclick={() => openDelete({ id: a.id, name })}
          >
            <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"
                 stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M2.5 4h11M6 2.5h4M4 4l.7 9.2a1 1 0 0 0 1 .8h4.6a1 1 0 0 0 1-.8L12 4"/>
              <path d="M6.6 7v4M9.4 7v4"/>
            </svg>
          </button>

          <div class="bc-top">
            <div class="bc-av">{avatarOf(name)}</div>
            <div class="bc-nick" class:empty={!a.nickname}>{name}</div>
            {#if a.nickname}<div class="bc-id">{a.id}</div>{/if}
          </div>

          <div class="bc-body">
            <div class="bc-row">
              <div class="bc-k">{t().settings.badgeTraits}</div>
              <div class="bc-v" class:empty={traits.length === 0}>
                {traits.length ? traits.join("、") : t().settings.badgeUnset}
              </div>
            </div>
            <div class="bc-row">
              <div class="bc-k">{t().settings.badgeTags}</div>
              <!-- ⭐ 评价标签（个性底色的补充）—— 没有就显示「未填」，不编内容 -->
              <div class="bc-v" class:empty={!a.personality?.tags?.length}>
                {a.personality?.tags?.length
                  ? a.personality.tags.join("、")
                  : t().settings.badgeUntagged}
              </div>
            </div>
            <div class="bc-row">
              <div class="bc-k">{t().settings.badgeJoined}</div>
              <!-- ⚠️ 拿不到创建时间就不显示这一行（不编「今天」） -->
              <div class="bc-v">{a.joined || t().settings.badgeNeverJoins}</div>
            </div>
          </div>

          <div class="bc-foot">LEGION</div>
        </div>
      {/each}
    </div>
  {/if}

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
  .head h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
  }
  .sub {
    margin: 4px 0 18px;
    font-size: 12px;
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

  /* ══════════ ① 工牌墙 ══════════
     ⭐ 列表 = 一面墙：每张 mini 工牌是这个人的样子，不是一行字。
     ⚠️ 比例是**标准证件 CR80 54:86 = 0.628**，靠 `aspect-ratio` 锁死
        —— 靠内容撑会漂（实测 0.659）。
     尺寸：可用宽 872，5 列 ⇒ 每张 166 宽，高 166/0.628 ≈ 265，能放 2 行（10 个）。 */
  .wall {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: 10px;
    align-content: start;
  }
  .bcard {
    position: relative;
    display: flex;
    flex-direction: column;
    aspect-ratio: 54 / 86;
    border-radius: var(--r-item);
    overflow: hidden;
    background: var(--pane-2);
    border: 1px solid var(--border);
  }
  .bcard:hover {
    border-color: var(--accent-line);
    box-shadow: var(--shadow-pop);
  }

  /* ⚠️ 垃圾桶用**单色 SVG**（currentColor），不用「⋯」也不用 emoji */
  .bc-del {
    position: absolute;
    top: 7px;
    right: 7px;
    width: 24px;
    height: 24px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-3);
    cursor: pointer;
    opacity: 0;
    transition: opacity 0.12s ease;
  }
  .bcard:hover .bc-del,
  .bc-del:focus-visible {
    opacity: 1;
  }
  .bc-del:hover {
    color: var(--danger);
    border-color: var(--danger-line);
    background: var(--danger-soft);
  }
  .bc-del svg {
    width: 13px;
    height: 13px;
    display: block;
  }

  .bc-top {
    flex: 0 0 auto;
    padding: 18px 10px 12px;
    text-align: center;
    background: linear-gradient(180deg, var(--accent-soft), transparent);
    border-bottom: 1px solid var(--border-soft);
  }
  .bc-av {
    width: 40px;
    height: 40px;
    margin: 0 auto 8px;
    border-radius: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 16px;
    font-weight: 600;
    color: var(--accent);
    background: var(--pane);
    border: 1.5px solid var(--accent-line);
  }
  .bc-nick {
    font-size: 12.5px;
    font-weight: 650;
    line-height: 1.3;
    word-break: break-word;
  }
  .bc-nick.empty {
    color: var(--text-5);
    font-weight: 400;
    font-style: italic;
  }
  .bc-id {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-4);
    margin-top: 2px;
    word-break: break-all;
  }

  /* 下半：个性 / 评价 / 加入 —— 三行把标准比例的高度填满
     （⚠️ 不填满的话下半会空一大块） */
  .bc-body {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 10px 11px;
  }
  .bc-row {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .bc-k {
    font-size: 9.5px;
    color: var(--text-5);
    letter-spacing: 0.04em;
  }
  .bc-v {
    font-size: 11px;
    line-height: 1.45;
    word-break: break-word;
  }
  .bc-v.empty {
    color: var(--text-5);
    font-style: italic;
  }
  .bc-foot {
    flex: 0 0 auto;
    padding: 4px 0;
    text-align: center;
    font-size: 8px;
    font-weight: 700;
    letter-spacing: 0.22em;
    background: var(--accent);
    color: var(--on-accent);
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
