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
    if (p.custom) out.push(p.custom);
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
  let custom = $state("");
  let creating = $state(false);
  let createError = $state<string | null>(null);
  let confirmOpen = $state(false);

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


  /* ══════════ 自定义标签（按码点算，不是 UTF-16 码元）══════════ */

  const CUSTOM_MAX = 5;

  const customLen = $derived([...custom].length);

  /**
   * ⚠️ **不预截断**（2026-10-25 煊：哪有输完帮用户截断的）。
   *
   * 用户往框里打字，打到第 6 个字**就该看到那个字**，同时看到「6 / 5」变红
   * —— 他才知道自己超了、才能自己删。
   * 偷偷吞掉输入 = 用户以为自己打进去了，实际没有（**最糟的一种**：
   * 既没提示，结果又和他想的不一样）。
   *
   * ⇒ 只在**提交前**挡（`canSubmit`），输入过程一个字都不动。
   */
  const customTooLong = $derived(customLen > CUSTOM_MAX);

  /** 能提交吗 —— id 合法 + 自定义没超长 */
  const canSubmit = $derived(
    newId.trim().length > 0 && idError === null && !customTooLong,
  );

  /* ══════════ 工牌实时数据 ══════════ */

  const avatarChar = $derived(newId ? newId.trim()[0]?.toUpperCase() ?? "?" : "?");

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
    if (custom.trim()) out.push(custom.trim());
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
    custom = "";
    createError = null;
    confirmOpen = false;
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
    if (custom.trim()) p.custom = custom.trim();
    // ⚠️ 一个都没选 ⇒ 返回 undefined（"没有设定"），不是空对象
    return Object.keys(p).length > 0 ? p : undefined;
  }

  async function doCreate() {
    creating = true;
    createError = null;
    try {
      await ipc.call("createAgent", {
        id: newId.trim(),
        ...(newNick.trim() ? { nickname: newNick.trim() } : {}),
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
    <div class="cards">
      {#each agents as a (a.id)}
        <div class="card" data-testid="partner-{a.id}">
          <div class="av">{(a.nickname || a.id)[0]?.toUpperCase() ?? "?"}</div>
          <div class="cmain">
            <div class="cname">
              {a.nickname || a.id}
              <span class="cid">{a.id}</span>
            </div>
            <div class="ctags">
              {#if a.personality && personalityLabels(a.personality).length > 0}
                {#each personalityLabels(a.personality) as lab, i (lab + i)}
                  <span class="tag" class:custom={i === personalityLabels(a.personality!).length - 1 && a.personality!.custom}>
                    {lab}
                  </span>
                {/each}
              {:else}
                <!-- ⚠️ 老 profile 没有 legion.toml ⇒ 显示「未设定」，不编默认值 -->
                <span class="tag none">{t().settings.personalityUnset}</span>
              {/if}
            </div>
          </div>
        </div>
      {/each}
    </div>
  {/if}

<!-- ══════════ 创建 ══════════ -->
{:else}
  <div class="head">
    <h2>{t().settings.createTitle}</h2>
    <p class="sub">{t().settings.createSub}</p>
    <button class="btn" onclick={backToList}>{t().settings.back}</button>
  </div>

  <div class="split">
    <div class="form">
      <!-- ① id -->
      <section>
        <div class="stitle">{t().settings.idSection}</div>
        <div class="sdesc">{t().settings.idDesc}</div>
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
      </section>

      <!-- 昵称 -->
      <section>
        <label class="stitle" for="in-nick">{t().settings.nickLabel}</label>
        <input
          id="in-nick"
          class="input"
          data-testid="in-nick"
          bind:value={newNick}
          placeholder={t().settings.nickPlaceholder}
          autocomplete="off"
        />
        <div class="hint">{t().settings.nickHint}</div>
      </section>

      <!-- ② 个性底色 -->
      <section>
        <div class="stitle">{t().settings.personalitySection}</div>
        <div class="sdesc">{t().settings.personalityDesc}</div>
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
      </section>

      <!-- ③ 自定义 -->
      <section>
        <div class="stitle">{t().settings.customSection}</div>
        <div class="sdesc">{t().settings.customDesc}</div>
        <div class="custom-row">
          <input
            class="input custom"
            data-testid="in-custom"
            bind:value={custom}
            placeholder={t().settings.customPlaceholder}
            autocomplete="off"
          />
          <span class="count" class:err={customTooLong}>{customLen} / {CUSTOM_MAX}</span>
        </div>
      </section>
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
          <div class="brow">
            <span class="bk">{t().settings.badgeJoined}</span>
            <span class="bv">{t().settings.badgeToday}</span>
          </div>
        </div>
        <div class="bfoot">LEGION</div>
      </div>
      <div class="bcaption">{t().settings.badgeCaption}</div>
    </aside>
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
    >{t().settings.confirmOk}</button>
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

  .cards {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .card {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--pane-2);
  }
  .av {
    width: 34px;
    height: 34px;
    flex: 0 0 34px;
    border-radius: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 14px;
    font-weight: 600;
    color: var(--accent);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
  }
  .cmain {
    min-width: 0;
    flex: 1;
  }
  .cname {
    font-size: 13px;
    font-weight: 600;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .cid {
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 400;
    color: var(--text-4);
  }
  .ctags {
    display: flex;
    gap: 5px;
    flex-wrap: wrap;
    margin-top: 6px;
  }
  .tag {
    font-size: 11px;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--sunken);
    border: 1px solid var(--border);
    color: var(--text-2);
  }
  .tag.none {
    color: var(--text-5);
    border-style: dashed;
    background: none;
  }
  .tag.custom {
    border-color: var(--accent-line);
    color: var(--accent);
    background: var(--accent-soft);
  }

  /* ══════════ 创建：左右分栏 ══════════
     ⚠️ 尺寸算过：可用宽约 872，表单弹性 + gap 28 + 工牌 300。 */
  .split {
    display: flex;
    gap: 28px;
    align-items: flex-start;
  }
  .form {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .stitle {
    font-size: 12px;
    font-weight: 650;
    color: var(--text-2);
    margin-bottom: 4px;
    display: block;
  }
  .sdesc {
    font-size: 12px;
    color: var(--text-3);
    margin-bottom: 9px;
    line-height: 1.6;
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

  .custom-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .input.custom {
    width: 150px;
    font-family: var(--font-sans);
  }
  .count {
    font-size: 11px;
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }
  .count.err {
    color: var(--danger);
  }

  /* ══════════ 工牌 ══════════
     perspective 放在**父层** —— 它只对子元素的 3D 变换生效。 */
  .badge-col {
    flex: 0 0 300px;
    position: sticky;
    top: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    perspective: 900px;
  }
  .badge {
    width: 300px;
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

  .bf {
    padding: 34px 20px 20px;
    text-align: center;
    background: linear-gradient(180deg, var(--accent-soft), transparent);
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
  .bcaption {
    font-size: 11px;
    color: var(--text-4);
    text-align: center;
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
