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
   * `apps` 是**启动台入口**（`wb.launcherApps`：#1681 起 = 内建 app + 声明了
   * `_meta.ui.entrypoints` 的 MCP App），不是「候选」——
   * 启动台要展示「能开什么」，而同一个 app 开两个 tab 是合法的，
   * 所以这里**不过滤已开的**（那套过滤是 `openCandidates`，属于另一个场景）。
   *
   * ⚠️ 没声明 entrypoints 的 tool UI 不在这里（它们只在 agent 调工具时右栏开 View），
   *    但仍是 app 定义（`wb.workbenches`）—— 别把二者弄成一份。
   *
   * ## 为什么没有「侧载 / 已装 MCP」分组
   *
   * 煊 2026-11-22 砍的：侧载暂不设计、应用管理归将来的 app hub。
   * 本步只有**一个平铺列表** —— 别顺手把分组加回来。
   *
   * ## 演进史（两次返工都记在这儿，别走回头路）
   *
   * **① 2026-11-24：手搓的 `Button` 拼卡片** ⇒ 煊当场纠正「不是 shadcn 的组件样式」。
   *    改成 `Card.Root` + `Card.Header` / `Card.Title` / `Card.Description`。
   *
   * **② 2026-11-29：换成 `Item`。** `ui/item` 的形状（media + title + description）
   *    就是「一条可选中的东西」，比 Card 准。关键收益：
   *    - `Item.Description` 自带 `line-clamp-2` —— 长描述折行现在**有上限**了
   *      （Card 那版是裸 `<p>`，两行以上会把卡片撑高、第二行只剩几个字）
   *    - 可选中态、focus ring、`[a]:hover:bg-muted` 都是组件自带的
   *
   * ## ⚠️ 为什么是 `<a>` 而不是 `<button>`
   *
   * `Item.Description` 渲染成 `<p>`，而 HTML 规定 `<button>` 里只能放 phrasing
   * content —— `<p>` 是 flow content，**无效嵌套**。`<a>` 是 transparent 的，
   * 包块级元素合法，官方 link 示例也正是这么用。
   *
   * 代价：`<a>` 没有 `href` 时**不可聚焦**。所以 `tabindex={0}` + `role="button"`
   * + `keyPick` 手动补键盘语义 —— 这是本仓库里唯一一处手搓交互的地方，
   * 理由就是上面这条 HTML 约束，不是图省事。
   */
  import type { Workbench } from "$lib/workbench/model";
  import { appDescOf, appNameOf, appSrcOf } from "$lib/workbench/model";
  import type { ToolLauncherGroup, ToolLauncherTool } from "$lib/workbench/catalog";
  import { toolAskRequestOf } from "$lib/workbench/app-help";
  import { getBus } from "$lib/events/bus.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as Item from "$lib/components/ui/item/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";

  interface Props {
    /** 启动台入口（`wb.launcherApps`，#1681） */
    apps: Workbench[];
    /**
     * ⭐ **工具启动器**（#1701）—— 没有 entrypoints、但 agent 调得动的 UI 工具（按 server 归组）。
     *
     * 跟 `apps` 不同：点它不是开 tab，而是弹 dialog 选一条 tool ⇒ 发一条 `chat/send`
     * 让当前会话的伙伴代你调一次（复用 #1659「帮帮我」那条链）。
     */
    toolLaunchers?: ToolLauncherGroup[];
    /** 人点了一个 app ⇒ 当前 tab 就地变身 */
    onPick: (appId: string) => void;
  }

  let { apps, toolLaunchers = [], onPick }: Props = $props();

  /** 正在选工具的那个 server（`null` = dialog 关着） */
  let openGroup = $state<ToolLauncherGroup | null>(null);

  /** Enter / Space 等同于点击 —— 给 `role="button"` 补上键盘语义 */
  function keyPick(e: KeyboardEvent, appId: string) {
    if (e.key !== "Enter" && e.key !== " ") return;
    // Space 默认会滚页面
    e.preventDefault();
    onPick(appId);
  }

  /**
   * ⭐ 选了一条 tool ⇒ 让伙伴代你调一次（#1701）。
   *
   * 发的是 `chat/send`（`source: "workbench"`，同「帮帮我」）—— `events/wire.ts` 接住后
   * 会是 `chat.send(text)` + 一句「工作台代你说话：…」。 agent 调完的结果走
   * `agent:stream` → `seedOfCall → setSeed` ⇒ 右栏同一个 bridge 变 ready。
   */
  function askTool(g: ToolLauncherGroup, tool: ToolLauncherTool) {
    getBus().emit(toolAskRequestOf(g.serverId, tool));
    openGroup = null;
  }

  function keyAsk(e: KeyboardEvent, g: ToolLauncherGroup, tool: ToolLauncherTool) {
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    askTool(g, tool);
  }

  /** 启动台里那张 server 卡：Enter / Space 同样开 dialog */
  function keyPickLauncher(e: KeyboardEvent, g: ToolLauncherGroup) {
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    openGroup = g;
  }

  /** dialog 里一条 tool 的副行：有 description 用 description；没有就退必填 / 「没有说明」 */
  function toolLine(tool: ToolLauncherTool): string {
    if (tool.desc) return tool.desc;
    return tool.required.length > 0
      ? t().dock.toolLauncherRequired(tool.required)
      : t().dock.toolLauncherNoDesc;
  }
</script>

<div class="lp" data-testid="dock-launchpad">
  <div class="lp-head">
    <h3 class="lp-title">{t().dock.launchTitle}</h3>
    <p class="lp-hint">{t().dock.launchHint}</p>
  </div>

  {#if apps.length === 0 && toolLaunchers.length === 0}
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
    <Item.Group class="lp-list">
      {#each apps as app (app.id)}
        {@const Icon = app.icon}
        <!--
          ⚠️ 不传 `size`：默认档是 `px-3 py-2.5`，跟原来 Card 版的留白一致；
             `sm` 在这版 nova 里跟 `default` 完全同值，传了只会误导下一个人。

          ⚠️ `variant="outline"` 才有边框 —— 默认档 `border-transparent`，
             启动台是「能开什么」的清单，没有边界会散成一坨文字。
        -->
        <Item.Root variant="outline" class="lp-item">
          {#snippet child({ props })}
            <a
              {...props}
              role="button"
              tabindex={0}
              data-app={app.id}
              title={appSrcOf(app)}
              onclick={() => onPick(app.id)}
              onkeydown={(e) => keyPick(e, app.id)}
            >
              <!--
                ⭐ 图标优先，字是降级（2026-11-29）—— 原来的「文」字只说「有东西」，
                   没说是什么。MCP app 来自外部、不一定给得出图标，那条路才用 badge。
                ⚠️ 两者都没有就**什么都不画**，不编一个占位方块。

                ⚠️ 尺寸走 utility（`size-10` = 40px，跟 `avatar` 的 lg 同档），
                   **不再在 scoped 里写 width/height** —— `--sp-5` 是 24px，而它那档的
                   语义是「大块分隔 / 页面边距」，不是图标尺寸；拿它当图标尺寸只是在借用。

                ⚠️ 图标写 `size-5`（20px）不是「第二个源」：`Item.Media` 自己那条是
                   `[&_svg:not([class*='size-'])]:size-4` —— 带 `size-` 的 svg 它不管，
                   这是组件留的出口，不是绕过。40px 块 + 20px 图标 = 0.5，与附件卡同比例。
              -->
              {#if Icon}
                <Item.Media variant="icon" class="lp-icon size-10 rounded-md">
                  <Icon class="size-5" />
                </Item.Media>
              {:else if app.iconUrl}
                <!-- ⭐ 外部 MCP App 的图标（tool.icons → server.icons → toml icon） -->
                <Item.Media variant="icon" class="lp-icon size-10 rounded-md">
                  <img class="lp-img" src={app.iconUrl} alt="" referrerpolicy="no-referrer" />
                </Item.Media>
              {:else if app.badge}
                <!--
                  ⚠️ 首字也占**同一块 40px 的 media 块**（2026-12-19 煊：「跟浏览器那些 app 的
                     图标没对齐，大小不一样、偏左」）—— 原来这里裸挂一个 Badge（约 20px 宽、
                     不在 Item.Media 里），文字列就比有图标的条目左 20px。
                  ⇒ 块形 / 底色 / 居中全复用 `.lp-icon` 那一套，只把字放进块中心。
                -->
                <Item.Media variant="icon" class="lp-icon lp-badge-tile size-10 rounded-md">
                  <span class="lp-glyph" aria-hidden="true">{app.badge}</span>
                </Item.Media>
              {/if}
              <Item.Content>
                <Item.Title>{appNameOf(app)}</Item.Title>
                <!--
                  ⚠️ `line-clamp-1` 必须**显式传**：`Item.Description` 自带 `line-clamp-2`，
                     而 `truncate` 跟它不在同一个 tailwind-merge 分组里 —— 两者会共存，
                     `display:-webkit-box` 一在，`text-overflow` 就不生效，还是折两行。
                     传同组的 `line-clamp-1` 才会把 `line-clamp-2` 顶掉。
                -->
                <Item.Description class="line-clamp-1">{appDescOf(app)}</Item.Description>
              </Item.Content>
            </a>
          {/snippet}
        </Item.Root>
      {/each}
      <!--
        ⭐ **工具启动器卡**（#1701）—— 没有 entrypoints 的 MCP App，一个 server 一张卡。

        为什么接在同一个 Item.Group 里平铺（而不是另起一个分组标题）：
        ⚠️ 本文件开头写过「不要分组」（煊 2026-11-22 砍的）—— 不要去加回分组。

        为什么是首字块而不是 Icon：这些 server 没有图标来源（同 MCP App 的降级链）；
        块形 / 底色 / 居中复用 `.lp-icon` 那一套，跟有图标的条目对齐。
      -->
      {#each toolLaunchers as g (g.id)}
        <Item.Root variant="outline" class="lp-item">
          {#snippet child({ props })}
            <a
              {...props}
              role="button"
              tabindex={0}
              data-tool-launcher={g.serverId}
              title={g.serverId}
              onclick={() => (openGroup = g)}
              onkeydown={(e) => keyPickLauncher(e, g)}
            >
              {#if g.iconUrl}
                <Item.Media variant="icon" class="lp-icon size-10 rounded-md">
                  <img class="lp-img" src={g.iconUrl} alt="" referrerpolicy="no-referrer" />
                </Item.Media>
              {:else}
                <Item.Media variant="icon" class="lp-icon lp-badge-tile size-10 rounded-md">
                  <span class="lp-glyph" aria-hidden="true">{g.badge}</span>
                </Item.Media>
              {/if}
              <Item.Content>
                <Item.Title>{g.serverName}</Item.Title>
                <Item.Description class="line-clamp-1">{t().dock.toolLauncherCard(g.tools.length)}</Item.Description>
              </Item.Content>
            </a>
          {/snippet}
        </Item.Root>
      {/each}
    </Item.Group>
  {/if}
</div>

<!--
  ⭐ **工具启动器 dialog**（#1701）—— 选一个 tool ⇒ 让伙伴代你调一次。

  ⚠️ list item 用的是**跟启动台同一套 `Item` 样式**（煊：这样不用另设计）。
  ⚠️ 这里**不是**走的 entrypoint 那条路：宿主不能自己把没声明 entrypoint 的 tool
     当入口打开（规范 §Entrypoints），但可以「asks the agent to make that call」——
     所以我们只发一条 `chat/send`，由 agent 自己看 schema 定参数、调它。
-->
<Dialog.Root open={openGroup !== null} onOpenChange={(v) => { if (!v) openGroup = null; }}>
  <Dialog.Content class="sm:max-w-md" data-testid="tool-launcher-dialog">
    <Dialog.Header>
      <Dialog.Title>{openGroup?.serverName ?? ""}</Dialog.Title>
      <Dialog.Description>{t().dock.toolLauncherHint}</Dialog.Description>
    </Dialog.Header>
    {#if openGroup}
      {@const g = openGroup}
      <Item.Group>
        {#each g.tools as tool (tool.name)}
          <Item.Root variant="outline" class="lp-item">
            {#snippet child({ props })}
              <a
                {...props}
                role="button"
                tabindex={0}
                data-tool={tool.name}
                title={tool.desc ?? tool.name}
                onclick={() => askTool(g, tool)}
                onkeydown={(e) => keyAsk(e, g, tool)}
              >
                <Item.Content>
                  <Item.Title>{tool.name}</Item.Title>
                  <Item.Description class="line-clamp-1">{toolLine(tool)}</Item.Description>
                </Item.Content>
              </a>
            {/snippet}
          </Item.Root>
        {/each}
      </Item.Group>
    {/if}
  </Dialog.Content>
</Dialog.Root>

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

  /* 标题下那行说明 —— 把标题和条目隔开，同时降低一档 */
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
    margin-top: var(--sp-4);
  }

  /*
   * ⚠️⚠️ `child` 片段会把 `Item` 的 class **整个搬到那个 `<a>` 上** —— 也就是说
   *    DOM 里**没有** `div.lp-item > a` 这种结构，`<a>` 自己就是 `.lp-item`。
   *    第一版写的 `.lp-item > a` 一条都没命中（表现是 `cursor: auto`、没有焦点环）。
   *
   * ⚠️ 这里只补 **Item 管不到的**四样：光标、去下划线、继承字色、焦点环。
   *    别在这里写 `display / align-items / gap / width` —— Item 的 base 已经带了
   *    `flex flex-wrap items-center w-full gap-2.5`，而 scoped 样式是**无层**的，
   *    无层 > utilities（skill §2②），写上去就是静默压死组件自己的布局。
   */
  .lp :global(.lp-item) {
    cursor: pointer;
    text-align: start;
    color: inherit;
    text-decoration: none;
  }

  /* `<a>` 没有 href，浏览器的默认焦点框不一定出现，自己补一个 */
  .lp :global(.lp-item:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  /*
   * 首字降级在 40px 块里（同 `.lp-icon` 的块）—— 字居中、粗一点，字号跟 `size-5`（20px）
   * 图标同量级（18px）。
   * ⚠️ 底色 / 圆角 / 居中不在这里写（走 `lp-icon` + `size-10 rounded-md`）。
   */
  .lp :global(.lp-glyph) {
    font-size: 18px;
    font-weight: var(--fw-strong);
    line-height: 1;
  }

  /* MCP App 的图片图标：撑满同一个 40px 图标块，不裁切（contain） */
  .lp :global(.lp-img) {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
    border-radius: inherit;
  }

  /*
   * 图标给一块**块面**底 —— 40px 的块用 `--sunken-2`，**不用 `--sunken`**
   * （2026-11-29 实测改的）。
   *
   * ⭐ 为什么要深一档：条目 hover 时整行变 `--muted`（浅色下 rgb(245,245,245)），
   *    而 `--sunken` 是 rgb(240,240,243) —— 每通道只差 5/5/2，**块边界直接消失**，
   *    40px 的图标底看上去像没渲染。`--sunken-2` 是 rgb(235,235,238)，差 10，看得住。
   *    （这不是白卡底上的问题：白底上 `--sunken` 差 15，很清楚；只有 hover 才露。）
   *
   * ⚠️ 所以别拿它跟「白色卡片底上的小角标」（24px 那种）对齐：那个住在 `--pane`
   *    (#f9f9fb) 上、那一层不 hover，差 9 就够 —— 两个位置的前提不一样。
   *    （`DockResident` 里那个 `.rs-badge` 已随头部条一起删了，见 2026-12-19。）
   *
   * ⚠️⚠️ 这里只剩四样，其余都别加：
   *
   *   ① `align-self: center` / `translate: none` —— **必须压死组件自己那两条**。
   *      `Item.Media` 的 base 里有
   *        `group-has-data-[slot=item-description]/item:self-start`
   *      —— 只要条目里有 description（我们每条都有），它就**主动贴顶对齐标题**，
   *      再补一个 `translate-y-0.5` 微调。这是 shadcn 有意的（图标对齐首行字），
   *      但不是我们要的。scoped 是无层的，压得动；如果哪天把这两条删了，
   *      表现是「图标又跑回顶上去了」而不报错。
   *
   *   ② 尺寸 / 圆角 / 居中**不在这里写** —— 它们是 `size-10`、`rounded-md` 两个 utility
   *      和 `Item.Media` base 自带的 `flex items-center justify-center`。
   *      在这里重写一遍就是无层压 utilities（skill §2② 的老坑）。
   *
   * ⚠️ 40px 块比文字块（46.3px）矮，所以卡片高度**不跟着变**（实测 66.3 → 66.3）。
   */
  .lp :global(.lp-icon) {
    align-self: center;
    translate: none;
    background: var(--sunken-2);
    color: var(--text-3);
  }

  /*
   * ⚠️ 描述是**单行省略**（`line-clamp-1` 由组件那边传），这里**不要再写** `line-clamp`
   *    —— scoped 样式是无层的，会静默压死组件自带的 utilities（skill §2②）。
   *
   * 全文靠 `<a>` 上的 `title` 展示：
   *   · 不额外占一个 tab 停靠点 —— 用 `Tooltip.Trigger` 包描述会给每条多一个焦点位，
   *     而整条 `<a>` 已经是 `tabindex={0}` 了，键盘 Tab 会停在同一个东西上两次
   *   · 不必套 `Tooltip.Provider`，也不制造第二个 `data-slot`
   *   · hover 整行任意位置都出，不用恰好悬在字上
   *
   * ⚠️ **字号 / 颜色也跟组件走**（`text-sm` + `text-muted-foreground`）—— 原来这里有个
   *    `.lp-src { font-size: var(--fs-meta); color: var(--text-4); }`（12px / 很弱），
   *    2026-11-29 换 Item 时一并删了。要改回 12px 就得在同一处盖掉组件自带的那两个
   *    utility，而那正是上面说的「无层压 utilities」。这是**有意的字号变化**（12 → 14），
   *    不是漏写。
   */
</style>
