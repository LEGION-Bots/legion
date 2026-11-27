<script lang="ts">
  /**
   * ⭐⭐ **「… 交付 N 份」那条**（issue #1116，2026-11-27；分组形态 2026-11-27 定稿）。
   *
   * ## 它存在的原因
   *
   * `legion_show` 以前只在「用户正在看这个 agent 的会话」时才生效，
   * 否则**静默丢弃**（`wire.ts` 的 `ignored-other-agent`）。
   * 实测日志 11 条，横跨 er / leevirs / ade / hemo —— 用户回来以后
   * 那些产物一份都不在了，而 agent 拿到的回执照样是绿的。
   *
   * 现在丢的那条路变成**入队**，这个组件就是队列露出的那一个角。
   *
   * ## 一条队列，全员共用（煊 2026-11-27 定）
   *
   * 队列本身**不按会话分家**（理由在 `pending.ts` 文件头），所以这里是
   * **所有人的交付都在这一条里**，靠 `groupByAgent` 分组呈现。
   *
   * ## ⚠️ 三条纪律（都来自 issue 正文）
   *
   * | 判据 | 这里怎么落 |
   * |---|---|
   * | 2. 回来能直接看到 | 那条**一直在**，只要队列非空就显示，不需要 agent 重发 |
   * | 5. 不打扰 | **不自动弹、不切 tab、不抢焦点** —— 用户点了才动右栏 |
   *
   * ⚠️ 还有两条是本文件自己的：
   *
   * · **0 份时整个元素不渲染**（不是 `display:none`）。「看不见但存在」的东西
   *   仍然会吃点击 —— 而且空壳看着像坏了。
   * · **收起是默认态**（煊 2026-11-27）：「不用默认展开，让用户自己去点」。
   *   展开态会压掉半屏文档，那正是判据 5 要避免的打扰。
   *
   * ## ⚠️⚠️ 为什么按钮用 `<Button>` 基元 + tailwind class，**不用 `<style>`**
   *
   * 这一条是「裸元素闸门」+ ChatPane 那次实测一起定的：
   *
   * ① 裸 `<button>` 过不了闸门（`check:tokens` 的「裸元素增长」那一条）。
   * ② 而 `<Button class="summary">` **配 `<style>` 里的 `.summary` 是不生效的** ——
   *    `class` 是表达式传进去的，Svelte 不给它加作用域哈希，而 scoped 规则是
   *    `.summary.s-QHbu2MIpPPER` ⇒ 压根不命中，只剩基元的 utility 生效。
   *    （ChatPane.svelte 里那段注释是同一个坑的现场记录。）
   *
   * ⇒ 用 `cn()` + tailwind class（同组属性后写的赢，不依赖 CSS 顺序）；
   *   `variant="link"` 是唯一**不带背景**的 variant —— ghost 带
   *   `aria-expanded:bg-muted`，而 summary 那个按钮有 `aria-expanded`，
   *   开着的时候底色会赢过我们写的 `bg-transparent`。
   */

  import { cn } from "$lib/utils.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import { agoOf, type PendingDoc } from "$lib/document/pending";
  import type { PendingDocsStore } from "$lib/document/pending.svelte";
  import { t } from "$lib/i18n/index.svelte";

  let {
    pending,
    agentName,
    agentColor,
    onOpen,
  }: {
    pending: PendingDocsStore;
    /** agentId → 给人看的名字（**不在本组件里查表** —— 它只负责画） */
    agentName: (id: string) => string;
    /**
     * agentId → 头像主色（`#rrggbb`）。
     *
     * ⚠️ `undefined` = **这个 agent 没设过头像色** ⇒ 用界面自己的默认色。
     *    别在这里编一个（那跟「编一个离线状态」同族）。
     */
    agentColor?: (id: string) => string | undefined;
    /** 用户点了某一份 —— 切到那个会话 + 打开。职责在调用方。 */
    onOpen: (doc: PendingDoc) => void;
  } = $props();

  let expanded = $state(false);

  const total = $derived(pending.count());
  const groups = $derived(pending.grouped);

  /**
   * 摘要里最多列几个名字 —— 超过就改说「N 位交付 M 份」。
   *
   * ⚠️ 实测过两种写法：「阿呆、t3、alex、t2 等 1 位 交付 8 份」（列出四个名字再添一句）
   *    读起来比「5 位交付 8 份」累 —— 列了四个还是没列全，等于只给了半条信息。
   *    而右栏默认 620 宽，五个名字自己就超了。
   */
  const MAX_NAMES = 3;
  /** 摘要里最多画几个色点（全画：它比名字便宜，一眼就能数出几个人） */
  const MAX_DOTS = 5;

  const summary = $derived.by(() => {
    const d = t().dock;
    const names = groups.map((g) => agentName(g.agentId));
    if (names.length > MAX_NAMES) {
      return d.pendingSummaryMany
        .replace("{k}", String(names.length))
        .replace("{n}", String(total));
    }
    return d.pendingSummary.replace("{names}", names.join(d.pendingNameSep)).replace("{n}", String(total));
  });

  /**
   * 两个按钮共用的外壳。
   *
   * ⚠️ `w-full justify-start` 覆盖基元的 `justify-center`（tailwind-merge 让后写的赢）——
   *    这两个按钮都是**整行左对齐**的，不是居中的标准按钮。
   */
  const ROW_BTN =
    "w-full justify-start gap-2 no-underline border-0 bg-transparent cursor-pointer " +
    "rounded-[var(--r-sm)] text-left font-normal";
  const SUMMARY_BTN = cn(ROW_BTN, "px-3 py-1 text-xs");
  /**
   * ⚠️ `group/item` 挂在按钮自己身上 —— 悬浮它时右侧「多久以前」让位给「打开」。
   *    这比加一条常驻的按钮干净：条目本身整行可点，不需要第二个点击目标。
   */
  const ITEM_BTN = cn(
    ROW_BTN,
    "group/item px-2 py-1 text-xs text-[color:var(--text-1)]",
  );

  /** 路径最后一段 —— 列表里显示文件名就够了（全路径太长，右栏放不下）。 */
  function baseName(p: string): string {
    const seg = p.split(/[\\/]/).filter(Boolean);
    return seg[seg.length - 1] ?? p;
  }

  /**
   * 「多久以前」。
   *
   * ⚠️ 求值时机 = 渲染时机（不自己跑定时器）：队列一变 / 展开一开就重算。
   *    为了「3 分钟前」自动跳动去挂一个 interval，代价是一整个生命周期管理
   *    换一个用户几乎不会盯着的数字 —— 不值得。
   */
  function agoText(at: number): string {
    const a = agoOf(at, Date.now());
    const d = t().dock;
    if (a.unit === "now") return d.pendingAgoNow;
    if (a.unit === "min") return d.pendingAgoMin.replace("{n}", String(a.n));
    if (a.unit === "hour") return d.pendingAgoHour.replace("{n}", String(a.n));
    return d.pendingAgoDay.replace("{n}", String(a.n));
  }

  /** 色点：有头像主色就用它，没有就 CSS 里的默认色（`--primary`）。 */
  function dotStyle(id: string): string | undefined {
    const c = agentColor?.(id);
    return c ? `background: ${c}` : undefined;
  }
</script>

{#if total > 0}
  <div class="pending" data-testid="pending-docs" data-count={total}>
    <Button
      variant="link"
      class={SUMMARY_BTN}
      aria-expanded={expanded}
      title={t().dock.pendingHint}
      onclick={() => (expanded = !expanded)}
    >
      <span class="dots" aria-hidden="true">
        {#each groups.slice(0, MAX_DOTS) as g (g.agentId)}
          <span class="dot" style={dotStyle(g.agentId)}></span>
        {/each}
      </span>
      <span class="truncate text-[color:var(--text-2)]">{summary}</span>
      <ChevronDown
        class={cn(
          "ms-auto size-3.5 flex-none text-[color:var(--text-3)] transition-transform",
          expanded && "rotate-180",
        )}
      />
    </Button>

    {#if expanded}
      <ul class="list">
        {#each groups as g (g.agentId)}
          <li class="group">
            <div class="who">
              <span class="dot" style={dotStyle(g.agentId)} aria-hidden="true"></span>
              <span class="truncate">{agentName(g.agentId)}</span>
              <span class="count">
                {t().dock.pendingGroupCount.replace("{n}", String(g.docs.length))}
              </span>
            </div>
            {#each g.docs as d (d.path)}
              <Button variant="link" class={ITEM_BTN} title={d.path} onclick={() => onOpen(d)}>
                <span class="truncate">{baseName(d.path)}</span>
                <span
                  class="ms-auto flex-none tabular-nums text-[color:var(--text-4)] group-hover/item:hidden"
                >
                  {agoText(d.at)}
                </span>
                <span
                  class="ms-auto hidden flex-none text-[color:var(--text-2)] group-hover/item:inline"
                >
                  {t().dock.pendingOpen}
                </span>
              </Button>
            {/each}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}

<style>
  /*
   * ⚠️ 这里只写**普通元素**的样式（容器 / 列表 / 小字）。
   *    按钮的样式全在 tailwind class 里 —— 见文件头那段（scoped 规则不命中 `<Button>`）。
   */
  .pending {
    flex: 0 0 auto;
    /* 跟 tab 条一个视觉层级：它不是内容，是「有东西等着你」的提示条 */
    background: var(--muted);
    border-bottom: 1px solid var(--border);
  }

  /* 摘要里那一小簇色点 —— 余光扫一眼就知道「是几个人给的」 */
  .dots {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-hair);
    flex: 0 0 auto;
  }

  /*
   * 色点。默认 `--primary`；agent 设过头像色时由内联 style 覆盖。
   * ⚠️ 尺寸走 `--sp-2`（8px）而不是原来的 `--sp-hair`（2px）——
   *    2px 在组头里根本看不见，等于没画。
   */
  .dot {
    flex: 0 0 auto;
    width: var(--sp-2);
    height: var(--sp-2);
    border-radius: 50%;
    background: var(--primary);
  }

  .list {
    margin: 0;
    padding: 0 0 var(--sp-1);
    list-style: none;
    /* 限高：几份一起来也不许把右栏内容区挤没（判据 5） */
    max-height: 40vh;
    overflow-y: auto;
  }

  .group {
    padding: var(--sp-1) var(--sp-3) 0;
  }

  .who {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    color: var(--text-3);
    font-size: var(--text-xs);
    margin-bottom: var(--sp-hair);
  }

  .who .count {
    /* ⚠️ 跟组头同一个色阶：`--text-4` 在深色下（#6b6b75）几乎糊进底里，
       份数是这条的**信息**（“几份”），不是装饰。 */
    color: var(--text-3);
    flex: 0 0 auto;
  }
</style>
