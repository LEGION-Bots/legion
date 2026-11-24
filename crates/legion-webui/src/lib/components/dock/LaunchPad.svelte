<script lang="ts">
  /**
   * ⭐ **启动台** —— 右栏 tab 里的「新标签页」（#239 第二步）。
   *
   * ## 它是**两个状态**共用的同一个画面
   *
   * | 状态 | 谁画的 |
   * |---|---|
   * | 0 个 tab | `DockPane` 的分派（`{#if activeApp}` 的 else 分支） |
   * | 1 个 blank tab | 同上 |
   *
   * ⚠️ 两者**必须**是同一个组件、同一份布局：
   * 「关光所有 tab」和「点 ＋ 开一个新标签页」落到同一个画面，
   * 是浏览器新标签页那套一致性的直接后果。把它俩画成两个样子，
   * 人会以为「关光 = 出错了」。
   *
   * ## 数据从哪来
   *
   * `apps` 是**目录**（`wb.workbenches`），不是「候选」——
   * 启动台要展示「能开什么」，而同一个 app 开两个 tab 是合法的，
   * 所以这里**不过滤已开的**（那套过滤是 `openCandidates`，属于另一个场景）。
   *
   * ## 为什么没有「侧载 / 已装 MCP」分组
   *
   * 煊 2026-11-22 砍的：侧载暂不设计、应用管理归将来的 app hub。
   * 本步只有**一个平铺列表** —— 别顺手把分组加回来。
   *
   * ## ⚠️⚠️ 2026-11-24 返工：原来是**手搓的** `Button` 拼卡片
   *
   * 煊当场纠正：「不是 shadcn-svelte 的组件样式」。他是对的 ——
   * 仓库里 `ui/card`（六个 part 齐）和 `ui/badge` 都在，我却用
   * `Button` + 自己写的 `.lp-badge` / `.lp-name` / `.lp-src` 拼了一张假卡。
   *
   * 现在：`Card.Root size="sm"` + `Card.Header` / `Card.Title` / `Card.Description`
   * + `Badge`。**卡片自己不长按钮的样子**（原来那个 Button 让整张卡有 hover 底色，
   * 看着像一颗大按钮）。
   *
   * ## 卡片为什么是「可点的 Card」而不是「装了 Card 的 Button」
   *
   * `Button` 基元是 `inline-flex items-center justify-center h-8` ——
   * 里面塞一张 Card 会被压成一横行高，且 `h-8` 会裁掉描述。
   * ⇒ 用 `<a role="button" tabindex>`？那是手搓交互控件，更糟。
   *
   * ⇒ `Card.Root` 上挂 `onclick` + `role="button"` + `tabindex="0"` +
   *   `onkeydown`（Enter / Space）。这是本仓库里唯一一处「手动补键盘语义」，
   *   理由写在这里：shadcn 没有「可点卡片」组件，而 `<button>` 套 Card 会坏布局。
   */
  import type { Workbench } from "$lib/workbench/model";
  import { t } from "$lib/i18n/index.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";

  interface Props {
    /** 应用目录（`wb.workbenches`） */
    apps: Workbench[];
    /** 人点了一个 app ⇒ 当前 tab 就地变身 */
    onPick: (appId: string) => void;
  }

  let { apps, onPick }: Props = $props();

  /** Enter / Space 等同于点击 —— 给 `role="button"` 补上键盘语义 */
  function keyPick(e: KeyboardEvent, appId: string) {
    if (e.key !== "Enter" && e.key !== " ") return;
    // Space 默认会滚页面
    e.preventDefault();
    onPick(appId);
  }
</script>

<div class="lp" data-testid="dock-launchpad">
  <div class="lp-head">
    <h3 class="lp-title">{t().dock.launchTitle}</h3>
    <p class="lp-hint">{t().dock.launchHint}</p>
  </div>

  {#if apps.length === 0}
    <p class="lp-empty">{t().dock.launchEmpty}</p>
  {:else}
    <!--
      ⭐ **列表，不是网格**（2026-11-24 装修时定的）。

      原来 `repeat(auto-fill, minmax(190px, 1fr))` 在**只有 1 个 app** 时
      实测就长这样：卡片 205px 靠在左边，右边 458px 全空；而描述被挤到
      147px 宽、`--fs-label`(10px) 还打省略号 —— 等于没有说明。

      目录里长期只有少数几个真 app（`fixtures.ts` 只有一个真住户），
      ⇒ 每个 app 占满整行宽度：1 个不显空，10 个往下排也不挤。
      别改回网格 —— 除非目录里真的出现了十几个 app。
    -->
    <ul class="lp-list">
      {#each apps as app (app.id)}
        <li>
          <Card.Root
            size="sm"
            class="lp-card"
            role="button"
            tabindex={0}
            data-app={app.id}
            onclick={() => onPick(app.id)}
            onkeydown={(e) => keyPick(e, app.id)}
          >
            <Card.Header class="lp-card-head">
              <Badge variant="secondary" class="lp-badge" aria-hidden="true">{app.badge}</Badge>
              <div class="lp-text">
                <Card.Title class="lp-name">{app.name}</Card.Title>
                <Card.Description class="lp-src">{app.src}</Card.Description>
              </div>
            </Card.Header>
          </Card.Root>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .lp {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-4);
  }

  .lp-head {
    display: flex;
    flex-direction: column;
    gap: var(--sp-hair);
  }

  .lp-title {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  /* 标题下那行说明 —— 把标题和卡片隔开，同时降低一档 */
  .lp-hint {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .lp-empty {
    margin: var(--sp-3) 0 0;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .lp-list {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    margin: var(--sp-4) 0 0;
    padding: 0;
    list-style: none;
  }

  /*
   * ⚠️ `Card.Root` 自带的 `ring-1` 是 shadcn 的「卡片边框」。这里**不覆盖颜色**，
   *   只补三样它管不到的东西：整行宽、手型光标、键盘焦点环。
   */
  .lp :global(.lp-card) {
    width: 100%;
    text-align: start;
    cursor: pointer;
    border-radius: var(--radius-md);
  }

  .lp :global(.lp-card):hover {
    /* ⚠️ 悬停浅灰底现在的名字是 `--accent`（2026-11-20 从 `--hover` 改名，
       原来的 `--hover` 已经不存在 —— 引用它会静默退化成透明，闸门 ⑤ 就是查这个）*/
    background: var(--accent);
  }

  .lp :global(.lp-card):focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  /* 图标在左、两行字在右 —— `Card.Header` 默认是竖向 grid，这里改成横排 */
  .lp :global(.lp-card-head) {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: var(--sp-3);
  }

  .lp :global(.lp-badge) {
    flex: 0 0 auto;
    border-radius: var(--radius-sm);
    font-weight: var(--fw-strong);
  }

  .lp-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    gap: var(--sp-hair);
  }

  /* 描述会很长（「内置 · HTML 预览，选中一段可引用到输入框」）—— 允许折两行 */
  .lp :global(.lp-src) {
    font-size: var(--fs-meta);
    color: var(--text-4);
    overflow-wrap: anywhere;
  }
</style>
