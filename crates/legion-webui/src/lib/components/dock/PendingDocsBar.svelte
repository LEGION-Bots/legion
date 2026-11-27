<script lang="ts">
  /**
   * ⭐⭐ **「有 N 份待看」那条**（issue #1116，2026-11-27）。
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
   * ## ⚠️ 三条纪律（都来自 issue 正文）
   *
   * | 判据 | 这里怎么落 |
   * |---|---|
   * | 2. 回来能直接看到 | 那条**一直在**，只要队列非空就显示，不需要 agent 重发 |
   * | 5. 不打扰 | **不自动弹、不切 tab、不抢焦点** —— 用户点了才动右栏 |
   *
   * ⚠️ 还有一条是本文件自己的：**0 份时整个元素不渲染**（不是 `display:none`）。
   * 「看不见但存在」的东西仍然会吃点击 —— 而且空壳看着像坏了。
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
  import type { PendingDoc } from "$lib/document/pending";
  import type { PendingDocsStore } from "$lib/document/pending.svelte";
  import { t } from "$lib/i18n/index.svelte";

  let {
    pending,
    agentName,
    onOpen,
  }: {
    pending: PendingDocsStore;
    /** agentId → 给人看的名字（**不在本组件里查表** —— 它只负责画） */
    agentName: (id: string) => string;
    /** 用户点了某一份 —— 切到那个会话 + 打开。职责在调用方。 */
    onOpen: (doc: PendingDoc) => void;
  } = $props();

  let expanded = $state(false);

  const total = $derived(pending.count());
  const groups = $derived(pending.grouped);

  /**
   * 两个按钮共用的外壳。
   *
   * ⚠️ `w-full justify-start` 覆盖基元的 `justify-center`（tailwind-merge 让后写的赢）——
   *    这两个按钮都是**整行左对齐**的，不是居中的标准按钮。
   */
  const ROW_BTN =
    "w-full justify-start gap-2 no-underline border-0 bg-transparent cursor-pointer " +
    "rounded-[var(--r-sm)] text-left font-normal";
  const SUMMARY_BTN = cn(ROW_BTN, "px-3 py-1 text-xs text-[color:var(--text-2)]");
  const ITEM_BTN = cn(ROW_BTN, "px-2 py-1 text-[color:var(--text-1)]");

  /** 路径最后一段 —— 列表里显示文件名就够了（全路径太长，右栏放不下）。 */
  function baseName(p: string): string {
    const seg = p.split(/[\\/]/).filter(Boolean);
    return seg[seg.length - 1] ?? p;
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
      <span class="dot" aria-hidden="true"></span>
      <span class="truncate">{t().dock.pendingTitle.replace("{n}", String(total))}</span>
    </Button>

    {#if expanded}
      <ul class="list">
        {#each groups as g (g.agentId)}
          <li class="group">
            <span class="who">{agentName(g.agentId)}</span>
            {#each g.docs as d (d.path)}
              <Button variant="link" class={ITEM_BTN} title={d.path} onclick={() => onOpen(d)}>
                <span class="truncate">{baseName(d.path)}</span>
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

  /* 一个小圆点 —— 比纯文字更容易「余光扫到」 */
  .dot {
    flex: 0 0 auto;
    width: var(--sp-hair);
    height: var(--sp-hair);
    border-radius: 50%;
    background: var(--primary);
  }

  .list {
    margin: 0;
    padding: 0 0 var(--sp-1);
    list-style: none;
    max-height: 40vh;
    overflow-y: auto;
  }

  .group {
    padding: var(--sp-1) var(--sp-3) 0;
  }

  .who {
    display: block;
    color: var(--text-3);
    font-size: var(--text-xs);
    margin-bottom: var(--sp-hair);
  }
</style>
