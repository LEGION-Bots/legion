<script module lang="ts">
  /**
   * 模块级的小东西 —— 不随组件实例重建。
   *
   * ⚠️ 只放**真的不随实例变**的：一个常量板子放这儿，每次变新对象的话 `$derived`
   * 会每次都认为数据变了，整块重渲染（31 列 × N 行的垃圾工作）。
   *
   * `EMPTY_BOARD` 已随接线**删掉**了 —— 真机的空数据现在由 `store` 出（它的初始值就是
   * 空 board，且**引用稳定**）。同一事实不留两份。
   */
  import { isTauri } from "$lib/ipc";

  import { scheduleMockHandlers } from "./mock";
  import { scheduleStore } from "./store.svelte";
  // ⚠️ 起别名：模块脚本和实例脚本里的同名 `import type` 会被 svelte-check
  //    当成**重复标识符**（ts 层看不到，只有 svelte-check 报 Duplicate identifier）。
  import type { ScheduleBoard as Board, ScheduleRange as Range } from "./model";
  import { DEFAULT_RANGE, panelData } from "./model";

  /**
   * 快通道的数据 —— **直接调阿平那份假后端**（`./mock.ts`），不另造一份。
   *
   * 两个夹具并存是这类面板最常见的坑：改了真形状忘了改假形状，快通道全绿、
   * 真机全错。只留一份，就没得对不上。
   */
  function quickBoard(range: Range): Board {
    return scheduleMockHandlers.scheduleBoard({ range });
  }
</script>

<script lang="ts">
  /**
   * **闹钟（定时任务）面板** —— 平台模块，只做视觉骨架，**不接线、不走 IPC**。
   *
   * ## 布局（煊 2026-12-08 拍定）
   *
   * ```
   * ┌──────────────────────────────────────────────────────┐
   * │ 闹钟                    [近一周][今天][未来一月] [+新建] │  ← 面板头 + 内容头
   * ├────────┬─────────────────────────────────────────────┤
   * │        │  12-01  12-02  …  12-08(今天)  …  01-08      │  ← 日期表头（吸顶）
   * │ ▼ 阿平  │                                             │  ← 分组表头（可折叠）
   * │  晨间巡检│     ·      ·   ·    ·   ·   ·   ·   ·       │  每天 09:00
   * │  攒稿提醒│     ┃      ┃   ┃    ┃   ┃   ┃   ┃   ┃       │  每 2 小时
   * │  0.8 发布│        ◆                                       │  once
   * │  旧提醒  │     ·      ·   ·    ·   ·                    │  已禁用 → 压暗 + 空心
   * └────────┴─────────────────────────────────────────────┘
   *                          │ ← 今天那条红线，贯穿所有行
   * ```
   *
   * ## 三条硬约束（都是「静默坏掉」那一类，所以写在最上面）
   *
   * 1. **日期一律用后端给的 `ScheduleDay.startAt / endAt`** —— 本文件里没有一处
   *    `+86400`、没有一处 `ts % 86400`。跨夏令时那天本地日是 23/25 小时，
   *    自己算就会歪出去一整格，而**界面看起来完全正常**（见 `model.ts`）。
   * 2. **禁用的闹钟照样画点**，只压暗 / 空心 —— 用户得能看见「它在那儿，只是关着」。
   * 3. **壳里不许出现 IPC** —— 数据来自 `./mock.ts`（形状跟后端返回同一份）。
   *    接线时把两个默认值（`board` / `agentLabel`）换成 store 里的就完事。
   *
   * ## 状态放哪（`platform-module-dev` §4）
   *
   * | 状态 | 住哪 |
   * |---|---|
   * | 数据（`board`） | 外面给的 prop；壳里默认取 mock |
   * | 时间范围（三档） | 组件 `$state` —— 切走再切回丢了也能接受（默认回到「未来一月」） |
   * | 哪个分组折叠了 | 组件 `$state` |
   */
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { t } from "$lib/i18n/index.svelte";

  import { indexPoints, nowPosition, todayIndex } from "./layout";
  import { agentNames } from "./agent-names.svelte";
  import { groupByAgent } from "./model";
  import type { ScheduleBoard, ScheduleDay, ScheduleRange } from "./model";
  import ScheduleRow from "./ScheduleRow.svelte";

  interface Props {
    /**
     * 面板的全部数据（后端返回的那一份）。
     *
     * ⭐ 接线后由外层（`store.svelte.ts`）传进来。**没给**时见下面 `board` 那条：
     * 快通道调阿平的 `scheduleMockHandlers`，真机上如实说「还没接」。
     */
    board?: ScheduleBoard;
    /** 「现在」（epoch 秒）。由外面给，组件自己不读时钟 —— 否则截图和测试都不确定 */
    nowSecs?: number;
    /** agent id → 显示名。**不传就用模块自己那份**（`agent-names.svelte.ts`） */
    agentLabel?: (agentId: string) => string;
  }

  let {
    board: boardProp,
    nowSecs = Math.floor(Date.now() / 1000),
    /**
     * agent id → 显示名。
     *
     * ⚠️ **不写「阿正」那类字面量**：一是 `check:i18n` 会当成硬编码文案，
     * 二是仓库判例（`todo/TodoPanel.svelte` 的 `myName`）已结过：名字得有权威来源，
     * 没有就显示 id，别把猜的名字写死进界面。
     *
     * 默认走 `agentNames.nameOf` —— 数据源 `getManagers().agents.list()`，
     * 其中 `instance.name` **已经是 `nickname || id`**（Rust `fs_profile_store.rs:344`）。
     * 找不到 ⇒ 回落 `id`（那是「agent 已删」这个真实状态，见 `agent-names.svelte.ts`）。
     */
    agentLabel,
  }: Props = $props();

  /** 外部没给就用模块自己那份名字表。 */
  const labelOf = $derived(agentLabel ?? agentNames.nameOf);

  const RANGES: ScheduleRange[] = ["lastWeek", "today", "nextMonth"];
  let range = $state<ScheduleRange>(DEFAULT_RANGE);

  /**
   * 数据从哪来 —— **三条路，别相互污染**。
   *
   * | 谁 | 给什么 |
   * |---|---|
   * | 外层传了 `board` | 就用它（测试 / 将来的预览模式） |
   * | 快通道（`npm run dev`，无 Tauri 壳） | 调 `scheduleMockHandlers.scheduleBoard`（阿平那份假后端，不另造） |
   * | 真机 | `scheduleStore` —— 它调真 IPC |
   *
   * ⭐ **快通道不走 store**：store 的 `refresh()` 走 `ipc.call`，而 `npm run dev` 没有
   * Tauri 壳。把它接进来会让快通道从「能看」退成「一片空」——那是倒退。
   * 面板自己调 mock handler，等于快通道**绕开 IPC 层**，两条路各管各的环境。
   *
   * ⚠️ 真机这条路以前是 `EMPTY_BOARD`（「还没接」）。现在接上了 —— 但**没拿到数据之前
   * 仍然是空板**，靠 `unwired` 提示把它和「真的没有闹钟」区分开，不能装作后者。
   */
  const board = $derived(boardProp ?? (isTauri ? scheduleStore.board : quickBoard(range)));

  /**
   * 真机上「画什么」—— **一个纯函数说了算**（`model.ts::panelData`）。
   *
   * 以前是两颗布尔（`unwired` / `loadFailed`）埋在组件里，只能靠文本盯源码。
   *
   * ⚠️ 上一版失败时**一条不画**，而 store 特意保留旧数据（清空会让用户以为
   * 「我的闹钟都没了」）—— 两边的用意正好抵消。但也不能改成「有数据就画」：
   * 用户切了范围、新请求失败时，手上那份是**另一个范围**的板，列名日期全不对。
   * 分界在「这份数据属不属于当前 range」，所以 store 多存了一个 `boardRange`。
   */
  const view = $derived(
    panelData({
      hasProp: boardProp !== undefined,
      inShell: isTauri,
      state: scheduleStore.state,
      boardRange: scheduleStore.boardRange,
      range,
    }),
  );

  /**
   * 真机挂载 / 换范围 ⇒ 去后端拿数据。
   *
   * ⚠️ **不读 `scheduleStore.board`**（只写不读）—— 读了就成环：
   * refresh 改 board ⇒ effect 重跑 ⇒ 再 refresh，无限请求。
   * 同理，外层传了 `board` 就完全不碰 IPC（现有 40 条视觉测试走这条）。
   */
  $effect(() => {
    if (!isTauri || boardProp) return;
    void scheduleStore.setRange(range);
  });

  /**
   * 名字表只在挂载时拉一次（`load()` 幂等）。
   *
   * ⚠️ 拉失败不炸界面 —— `nameOf` 回落 id，但 `failed` 会挂到面板上的警示条。
   */
  $effect(() => {
    void agentNames.load();
  });

  const groups = $derived(groupByAgent(board.alarms));
  /** `alarmId` → 每格的点。一次扫完，别在模板里每格 `filter` 一遍 */
  const byAlarm = $derived(indexPoints(board.days));
  const todayIdx = $derived(todayIndex(board.days, nowSecs));
  const nowPos = $derived(nowPosition(board.days, nowSecs));

  /** 折叠的分组（agentId 集合）。默认全展开 —— 第一次打开得能看见全貌 */
  let collapsed = $state<Set<string>>(new Set());

  function toggle(agentId: string): void {
    const next = new Set(collapsed);
    if (next.has(agentId)) next.delete(agentId);
    else next.add(agentId);
    collapsed = next;
  }

  /**
   * 日期表头的标签 —— `12-08`。
   *
   * ⚠️ 只把 `startAt` **格式化成一个给人看的字符串**，没有拿它做任何日期运算。
   *    这一格是哪一天，仍然由后端给出的边界说了算。
   */
  function label(day: ScheduleDay): string {
    const d = new Date(day.startAt * 1000);
    return t().schedule.dateShort(d.getMonth() + 1, d.getDate());
  }
</script>

<PlatformPanel title={t().schedule.title}>
  <div class="wrap">
    <!-- ── 内容区头部：三档范围 + 新建（`platform-module-dev` §2：操作放内容头，不放面板头） ── -->
    <div class="chead">
      <ToggleGroup.Root
        type="single"
        value={range}
        onValueChange={(v) => v && (range = v as ScheduleRange)}
        spacing={2}
        class="bg-muted shrink-0 rounded-lg p-0.5"
      >
        {#each RANGES as r (r)}
          <ToggleGroup.Item
            value={r}
            size="sm"
            class="data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
          >
            {t().schedule.range[r]}
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>

      <span class="sp"></span>

      <!--
        ⚠️ 骨架里「新建」是**禁用**的，并且用 title 说清为什么。
        一个点了没反应的按钮是欺骗 —— 但一个没有按钮的布局又看不出主操作在哪，
        所以选择「画出来 + 明确禁用」，而不是「画出来 + 假装能点」。
      -->
      <Button variant="outline" size="sm" disabled title={t().schedule.newAlarmNotWired}>
        {t().schedule.newAlarm}
      </Button>
    </div>

    <!--
      ⚠️ `skipped` 非空 = 库里有坏数据。**空才是正常的**。
      非空必须如实说「N 条读不出来」：装作它们不存在 ⇒ 用户以为自己删错了，
      会重新建一条一模一样的（`model.ts` → `ScheduleBoard.skipped`）。
    -->
    {#if board.skipped.length > 0}
      <div class="warn" role="status">{t().schedule.skipped(board.skipped.length)}</div>
    {/if}

    <!--
      ⭐ 刷新失败但**手上这份数据还能用**（`panelData.draw === true`）：照常画，上面挂横幅。

      不是「失败就算了」（那会把已经拿到的数据白丢掉，用户以为闹钟全没了），
      也不是「当没事发生」（旧数据当新鲜的，比空更骗人）。
    -->
    {#if view.stale}
      <div class="warn" role="status">{t().schedule.loadErrorStale(scheduleStore.error ?? "")}</div>
    {/if}

    <!--
      ⭐ 三种「空」必须分开说（它们看起来一样，意思完全相反）：

      | 状态 | 意思 | 用户该干什么 |
      |---|---|---|
      | 正在读（真机、首次） | **根本没拿到数据** | 等，不是他弄坏的 |
      | 还没有闹钟 | 数据读到了，就是空的 | 去建一条 |
      | skipped 非空（上面那行红字） | 有行读不出来 | 别重建，先查 |

      前两种合成一句 ⇒ 用户会去重建一条本来可能已经有的闹钟。
      ⚠️ 也**不能**只给 warn 然后继续渲染网格：空板会画出一张
      0 列的表头 + 一条空心矩形，像坏了。

      ⚠️ 「读失败」不是第四种「空」—— 它**可以**带着旧数据来（见下面的横幅）。
    -->
    {#if !view.draw}
      <div class="empty">
        {view.banner === "error" ? t().schedule.loadError(scheduleStore.error ?? "") : t().schedule.loading}
      </div>
    {:else if board.alarms.length === 0}
      <div class="empty">{t().schedule.empty}</div>
    {:else}
      <div class="scroll" data-testid="schedule-grid">
        <div class="sheet" style="--cols: {board.days.length}">
          <!-- ── 日期表头（吸顶；左上是角格，整列名字的贴顶那块） ── -->
          <div class="hrow">
            <!--
              左上角格：`近一周` 那种窗口里没有「现在」，红线就不画 —— 这里用 title 说清，
              不做成一行常驻说明（那会是常驻噪声）。
            -->
            <div
              class="hname"
              title={nowPos === null ? t().schedule.noNowInRange : undefined}
            ></div>
            {#each board.days as day, i (day.startAt)}
              <!--
                ⭐ 被截断的那天在**表头**上标一次（`⋯`），而不是在每一行的格子里重复。

                截断是**格级**的（一天点数超上限，后端只给前一截）：
                行里只能知道「至少这么多」，所以行内角标写 `N+`；
                而「这天本来就被截过」是**一天一个事实**，标在这里就够了。
                先前把 `0+` 也铺到每一行 ⇒ 同一列里五条「今天不响」的闹钟都显示角标，
                既是噪声又看着像坏了。
              -->
              <div
                class="hcell"
                class:today={i === todayIdx}
                class:trunc={day.truncated}
                title={day.truncated ? t().schedule.dayTruncated : undefined}
              >
                <span class="d">{label(day)}</span>
                {#if i === todayIdx}
                  <span class="tod">{t().schedule.today}</span>
                {/if}
              </div>
            {/each}
          </div>

          <!-- ── 分组：一个 agent 一组，可折叠，显示条数 ── -->
          {#each groups as g (g.agentId)}
            <div class="grow">
              <div class="gname">
                <!--
                  ⚠️ 样式用 **Tailwind 类名**，不是 `.gbtn` 那种本地 class。

                  `class` 传给 shadcn `Button` 会落在**子组件**的根元素上，
                  而本文件的 `<style>` 是 scoped 的 —— 父组件的选择器命不中
                  子组件 scope 里的元素，于是 `.gbtn { gap/color/max-width }`
                  整块**静默失效**（Svelte 只给个 `css_unused_selector` warning，
                  不拦闸门）。（2026-12-08 首版就是这么写的，warning 提醒了我。）
                  Tailwind 是全局类，不进 scoped，所以这里改用它；
                  `gap-1` = `--sp-1` = 4px（见 src/app.css）。
                -->
                <Button
                  variant="ghost"
                  size="xs"
                  class="max-w-full gap-1 text-foreground"
                  onclick={() => toggle(g.agentId)}
                >
                  <svg
                    class="caret"
                    class:open={!collapsed.has(g.agentId)}
                    viewBox="0 0 24 24"
                    aria-hidden="true"
                  >
                    <path d="m9 6 6 6-6 6"></path>
                  </svg>
                  <span class="gid">{labelOf(g.agentId)}</span>
                  <span class="cnt">{t().schedule.groupCount(g.alarms.length)}</span>
                </Button>
              </div>
              <div class="gband"></div>
            </div>

            {#if !collapsed.has(g.agentId)}
              {#each g.alarms as a (a.id)}
                <ScheduleRow
                  alarm={a}
                  days={board.days}
                  pointsByDay={byAlarm.get(a.id) ?? []}
                  {nowSecs}
                  {todayIdx}
                />
              {/each}
            {/if}
          {/each}

          <!--
            ⭐ 「现在」那条红线：位置单位是「格」（第 2 格走了一半 = 2.5），
            乘列宽定位 —— 列宽改一次不用改两处。
            ⚠️ `nowPos === null` 时**不画**，不退化到第一格（那会指着一段早已过去的时间）。
          -->
          {#if nowPos !== null}
            <div class="nowline" style="--now-pos: {nowPos}"></div>
          {/if}
        </div>
      </div>
    {/if}
  </div>
</PlatformPanel>

<style>
  /*
   * ⭐ 这块是**本模块的几何**，一处定义、别处全用变量。
   *
   * 为什么不写成散落的字面量：`--col-w` 同时被日期表头（本文件）和格子
   * （`schedule-cell.svelte`）用，两处各写 40px ⇒ 改一处就错位，
   * 而且**不报错**（`geometry.test.ts` 咬着这条）。
   *
   * `--pad-x` 是**面板内边距**（跟 `PlatformPanel` 标题文字对齐那条约定），
   * 挂在变量上而不是每个 `padding` 里重写一遍 px —— 否则闸门 ② 会把它们
   * 逐条记成「新的硬编码间距」。
   */
  .wrap {
    --pad-x: 18px;
    --col-w: 40px;
    --row-h: 38px;
    --name-w: 168px;
    --head-h: 34px;
    --ghead-h: 28px;

    flex: 1;
    min-height: 0;
    /*
     * ⚠️ `contain: inline-size` 是这整块网格能装入页面的**那一条**，
     *    不是性能优化。（2026-12-08 首版没有它，整块内容向右溢出 240px。）
     *
     * 为什么光 `min-width: 0` 不够：`.sheet` 是 `width: max-content`
     * （31 列 × 40px = 1408px），flex item 默认 `min-width: auto`。
     * 我在 `.wrap` / `.scroll` 上都加了 `min-width: 0`，**没用** —— 因为
     * 被撑爆的是更外面的 `<main>`（shadcn `SidebarInset`，`min-width: auto`），
     * 它不肯比后代窄，于是连 256px 侧栏都不算进去，内容区右边界跑到 1680。
     * `<main>` 是全局骨架，不是本模块的地盘。
     *
     * `contain: inline-size` = 「本元素的行内尺寸**只听外部**，不看后代」。
     * 一行就把宽度依赖链断在这里，后代再怎么 `max-content` 也只能在
     * `.scroll` 里自己滚。实测（CDP，1440×900）：main 1424→1184，
     * `.scroll` 1168 / 内容 1408 ⇒ `scrollWidth > clientWidth` 真的能滚了。
     *
     * ⚠️ 反过来也要说：不支持 `contain` 的引擎会**静默退回溢岀**（不报错）。
     *    所以这条同时有 `geometry.test.ts` 咬着，且快通道真量过尺寸；
     *    真机 Tauri（WKWebView）单列成一项待验。
     */
    contain: inline-size;
    display: flex;
    flex-direction: column;
  }

  .chead {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-4) var(--pad-x) var(--sp-3);
  }

  .chead .sp {
    flex: 1;
  }

  .warn {
    padding: 0 var(--pad-x) var(--sp-2);
    font-size: var(--fs-meta);
    color: var(--destructive);
  }

  .empty {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: var(--fs-body);
    color: var(--muted-foreground);
  }

  /**
   * 滚动容器：**横向也要能滚**（「未来一月」= 31 列 × 40px = 1240px，装不下）。
   *
   * ⚠️ 里面那张 `.sheet` 必须是 `width: max-content` ——
   *    块级元素默认 `width: auto` 会 shrink-to-fit 到容器宽度，
   *    `overflow-x: auto` 就成死代码：`scrollWidth === clientWidth`，永远滚不动，
   *    而且不报错（#1326 就是这么躺了一年的）。
   */
  .scroll {
    flex: 1;
    min-height: 0;
    /* 同 `.wrap`：横向也得能缩，否则 `max-content` 会把外面撑爆 */
    min-width: 0;
    overflow: auto;
  }

  .sheet {
    position: relative;
    width: max-content;
    min-width: 100%;
  }

  /* ── 日期表头 ── */
  .hrow {
    position: sticky;
    top: 0;
    z-index: 3;
    display: flex;
    background: var(--background);
    border-bottom: 1px solid var(--border);
  }

  /* ⚠️ 跟 `schedule-cell.svelte` 的 `.cell` 同源：宽度算式必须一模一样 */
  .hcell {
    flex: 0 0 var(--col-w);
    width: var(--col-w);
    box-sizing: border-box;
    height: var(--head-h);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    border-right: 1px solid var(--border);
    font-size: var(--fs-label);
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }

  .hcell.today {
    color: var(--foreground);
    font-weight: var(--fw-strong);
  }

  .hcell.today .tod {
    font-weight: var(--fw-normal);
    color: var(--muted-foreground);
  }

  /**
   * 被截断的那天：右上角一个 `⋯`。
   *
   * ⚠️ 绝对定位，**不占宽度** —— 列只有 `--col-w`（40px），日期文字「12-08」
   * 已经差不多占满；跟在文字后面右推开就会折行（`12-` / `08⋯`），
   * 只有这一列变两行，其余都是一行 —— 看着像错位。
   * 也不能再塞一个块：`.hcell` 是固定 `--head-h` 的竖向 flex。
   */
  .hcell.trunc {
    position: relative;
  }

  .hcell.trunc::after {
    content: "⋯";
    position: absolute;
    top: 1px;
    right: 1px;
    font-size: 10px;
    line-height: 1;
    color: var(--muted-foreground);
  }

  /* 日期不许折行：一折就只有这一列变高，看着像错位 */
  .hcell .d {
    white-space: nowrap;
  }

  /* 左上是角格：跟着竖向吸顶 + 横向 sticky，遮住滚过去的名字列 */
  .hname {
    position: sticky;
    left: 0;
    z-index: 4;
    flex: 0 0 var(--name-w);
    width: var(--name-w);
    box-sizing: border-box;
    height: var(--head-h);
    background: var(--background);
    border-right: 1px solid var(--border);
  }

  /* ── 分组表头 ── */
  .grow {
    display: flex;
    align-items: stretch;
    height: var(--ghead-h);
    border-bottom: 1px solid var(--border);
  }

  .gname {
    position: sticky;
    left: 0;
    z-index: 2;
    flex: 0 0 var(--name-w);
    width: var(--name-w);
    box-sizing: border-box;
    background: var(--muted);
    padding: 0 var(--sp-2) 0 var(--sp-2);
    display: flex;
    align-items: center;
    border-right: 1px solid var(--border);
    min-width: 0;
  }

  /* 分组那条淡带子横铺到最后一列 —— 宽度由 `--cols` 算，不用 flex:1
     （`.sheet` 是 max-content，`flex:1` 在这里会塌成 0） */
  .gband {
    width: calc(var(--cols) * var(--col-w));
    background: var(--muted);
  }

  .gid {
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    white-space: nowrap;
  }

  .cnt {
    font-size: var(--fs-label);
    font-weight: var(--fw-normal);
    color: var(--muted-foreground);
  }

  .caret {
    width: 14px;
    height: 14px;
    flex: 0 0 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
    transition: transform 120ms ease;
  }

  .caret.open {
    transform: rotate(90deg);
  }

  /* ── 「现在」那条红线 ── */
  .nowline {
    position: absolute;
    top: 0;
    bottom: 0;
    z-index: 1;
    width: 1px;
    background: var(--destructive);
    /* 位置 = 名字列宽 + 第几格 × 列宽（`--now-pos` 是「格」为单位的浮点数） */
    left: calc(var(--name-w) + var(--now-pos) * var(--col-w));
    /* 别拦鼠标：它只是一条读数线 */
    pointer-events: none;
  }
</style>
