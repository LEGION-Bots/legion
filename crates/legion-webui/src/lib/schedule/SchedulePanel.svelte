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
   * **闹钟（定时任务）面板** —— 横向时间轴（甘特）。
   *
   * ## 布局（煊 2026-12-09 拍板改方向）
   *
   * ```
   * ┌────────────────────────────────────────────────────────────────┐
   * │ 闹钟                          [近一周][今天][未来一月]  [+新建]  │
   * ├──────────────┬─────────────────────────────────────────────────┤
   * │              │  12-07   12-08   12-09(今天)  12-10   …         │  ← 表头
   * ├──────────────┼─────────────────────────────────────────────────┤
   * │ ▼ 阿呆 3 个  │  ░░░░░░░░░░░░░░░  ← 今天那一列淡底              │
   * │ ▪ 晨间巡检   │   ●      ●      ○(错过)  ●                     │
   * │ ▬ 攒稿提醒   │   ▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬  ← 每 2 小时        │
   * │ ◆ 0.8 发布   │                          ◆                      │
   * │ ■ 周报       │                                          ■      │
   * └──────────────┴─────────────────────────────────────────────────┘
   *                    ↑ 红线（= 现在），跟点**共用同一个百分比坐标系**
   * ```
   *
   * ## 为什么横向这件事值得单独说
   *
   * 旧版：一天一格，点按**格内纵向比例**摆，红线按**格序号 + 格内比例**摆。
   * 两套坐标 ⇒ 用户要看一个点是不是「在红线右边」，得先在脑子里把纵向的
   * 比例换算成横向的位置。煊的原话：「垂直跟那条红线游标从认知上就对不上。」
   *
   * 现在：所有位置都是 `(t - winStart) / 窗口秒数` —— 点、红线、天分隔线、
   * 表头全用它。**一个坐标系，没有换算。**
   *
   * ## 三档范围 = 一条 CSS 规则
   *
   * 轨道 `flex-basis: calc(var(--days) * var(--day-min))`：
   *
   * | 范围 | 轨道最小宽 | 结果 |
   * |---|---|---|
   * | 今天 | 1 × 64px | 远小于容器 ⇒ **拉伸铺满**（一整天一屏） |
   * | 近一周 | 8 × 64px | 仍小于容器 ⇒ **拉伸铺满**（每天约 1/8 屏） |
   * | 未来一月 | 31 × 64px = 1984px | 超过容器 ⇒ **横向滚动**，每天恒 64px |
   *
   * 所以「自适应铺满」和「每天够宽」不是矛盾的：短的窗口铺满，长的窗口滚动。
   *
   * ## 三条硬约束（都是「静默坏掉」那一类）
   *
   * 1. **日期边界一律用后端给的 `ScheduleDay.startAt / endAt`** ——
   *    本文件里没有一处 `+86400`、没有一处 `ts % 86400`。跨夏令时那天本地日
   *    是 23/25 小时，自己算就会歪出去一整格，而**界面看起来完全正常**。
   * 2. **禁用的闹钟照样画点**，只压暗 / 空心 —— 用户得能看见「它在那儿，只是关着」。
   * 3. **壳里不许出现 IPC** —— 数据来自 `./mock.ts`（形状跟后端返回同一份）。
   *    接线时把两个默认值（`board` / `agentLabel`）换成 store 里的就完事。
   */
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  /** 删除确认框（物理删、不可撤销）。读 store 的 removeTarget，不收 prop。 */
  import RemoveDialog from "./RemoveDialog.svelte";
  /**
   * 折叠箭头走 lucide，**不手写 `<svg>`**：
   * 手写的 path 别处要用只能复制，改一处漏一处（`check:icons` 的第二条）。
   */
  import { ChevronRight } from "@lucide/svelte";
  import { Badge } from "$lib/components/ui/badge";
  /** 悬浮提示浮层。单例、`position: fixed` —— 挂在面板根部一层，全图共用 */
  import HoverTip from "./HoverTip.svelte";
  import { t } from "$lib/i18n/index.svelte";

  import { todayIndex, windowBounds, windowFraction } from "./layout";
  import { agentNames } from "./agent-names.svelte";
  import { groupsWithEmpty, isExhausted } from "./model";
  import type { Alarm, AlarmPoint, ScheduleBoard, ScheduleDay, ScheduleRange } from "./model";
  import ScheduleTrack from "./ScheduleTrack.svelte";
  import TimeGrid from "./TimeGrid.svelte";
  import NewAlarmDialog from "./NewAlarmDialog.svelte";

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
     */
    agentLabel,
  }: Props = $props();

  /** 外部没给就用模块自己那份名字表。 */
  const labelOf = $derived(agentLabel ?? agentNames.nameOf);

  const RANGES: ScheduleRange[] = ["thisWeek", "today", "nextMonth"];
  // ⚠️ 初值走 `DEFAULT_RANGE`（model.ts），**不在这里写字面量**：
  //    #1424 之前 store 写 `"today"`、面板写 `"nextMonth"`，同一件事两份初值。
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
  /**
   * `scheduleStore.boardRev` 是写操作版本号：快通道面板读的是 `quickBoard(range)`
   *（不是 store.board），写操作改的却是 mock 的模块级 alarms ⇒ 不自己触发重算。
   * store 在每次写成功后 `boardRev++`，这里逗号前导读它 ⇒ board 重算 ⇒ 界面更新。
   * 真机上 store.refresh 已经改了 store.board，这个额外依赖无害。
   *
   * ⚠️ 判据 `wire.test.ts` 钉死了 `const board = $derived(...)` 里的所有字面量，
   *    这里只用逗号前导加依赖，一个字面量都没动。
   */
  const board = $derived(
    (scheduleStore.boardRev, boardProp ?? (isTauri ? scheduleStore.board : quickBoard(range))),
  );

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

  /**
   * 默认隐藏「耗尽」的闹钟 —— 它们再也不会响，留着只是噪音。
   *
   * ⚠️ 判据在 `model.ts::isExhausted`，只看时间、不看 enabled：手动关掉一条还没到点的
   * 闹钟不算耗尽（打开下面的开关能找回来）。开关关着时，耗尽的那些从分组里消失，
   * 分组条数也跟着变 —— 用户看到的就是「还会响的那些」。
   */
  const visibleAlarms = $derived(
    scheduleStore.showExhausted
      ? board.alarms
      : board.alarms.filter((a: Alarm) => !isExhausted(a, nowSecs)),
  );
  /**
   * ⭐ 分组 = 有闹钟的 agent + 全量 roster 的并集（空组也出组头）。
   * 煊 2026-12-10 拍板：没有入口就给某 agent 建第一条闹钟 —— 要先有组才能点 +。
   * roster 异步拉一次（`allIds()`），拉到前只有有闹钟的组，拉到后补上空组。
   */
  let rosterIds = $state<string[]>([]);
  $effect(() => {
    let alive = true;
    void agentNames.allIds().then((ids) => { if (alive) rosterIds = ids; });
    return () => { alive = false; };
  });
  const groups = $derived(groupsWithEmpty(visibleAlarms, rosterIds));
  const todayIdx = $derived(todayIndex(board.days, nowSecs));

  /** 窗口边界：整条时间轴的定义域。空窗口 ⇒ `null`（这时不画任何东西） */
  const win = $derived(windowBounds(board.days));

  /**
   * 每天在轨道里的位置 —— **百分比**。
   *
   * ⚠️ 用 `startAt / endAt` 而不是「第 i 天 × 1/N」：跨夏令时那天是 23/25 小时，
   *    等分会把它后面所有天挤歪，而那一天本身看起来完全正常。
   */
  const dayBlocks = $derived(
    win
      ? board.days.map((day: ScheduleDay, i: number) => {
          const l = windowFraction(day.startAt, win.start, win.end);
          const r = windowFraction(day.endAt, win.start, win.end);
          return {
            i,
            key: day.startAt,
            label: label(day),
            left: l * 100,
            width: (r - l) * 100,
            today: i === todayIdx,
            truncated: day.truncated,
          };
        })
      : [],
  );

  /** 红线位置（百分比）。`null` = 窗口里没有「现在」（近一周都是过去的）⇒ 不画 */
  const nowPct = $derived(
    win && todayIdx >= 0 ? windowFraction(nowSecs, win.start, win.end) * 100 : null,
  );

  /**
   * `alarmId` → 这条闹钟在窗口里的**全部点**（一次扫完）。
   *
   * ⚠️ 别在模板里每行 `filter` 一遍 `board.days` 的点：那是 O(行 × 天 × 点)，
   *    「未来一月」× 每 2 小时那条就是上万次比较。
   */
  const flatPoints = $derived.by(() => {
    const m = new Map<string, AlarmPoint[]>();
    for (const day of board.days) {
      for (const p of day.points) {
        let arr = m.get(p.alarmId);
        if (!arr) m.set(p.alarmId, (arr = []));
        arr.push(p);
      }
    }
    return m;
  });

  /**
   * 分组 → 强调色。
   *
   * 甘特图里**颜色是行的身份**：不涂颜色的话，屏幕上是一排一模一样的点，
   * 眼睛没法把「第 3 行那个点」和「左边第 3 个名字」连起来。
   * 用 shadcn 的 `--chart-1..5`（语义色，主题换了自动跟着换），超过 5 组就循环。
   *
   * ⚠️ **顺序刻意避开 chart-1 打头**：chart-1 是橙红，跟「错过」的
   *    `--destructive` 红环太像 —— 第一组就已经是红的，就认不出哪个点是「错过」了。
   */
  const COLORS = [
    "var(--chart-3)",
    "var(--chart-2)",
    "var(--chart-4)",
    "var(--chart-5)",
    "var(--chart-1)",
  ];

  /**
   * 一天里多少点算「太密」—— 跟着**这一天在屏幕上有多宽**变。
   *
   * | 窗口 | 一天约多宽 | 阈值 |
   * |---|---|---|
   * | 今日 | 整屏（~1100px） | 24 |
   * | 近一周 | ~140px | 8 |
   * | 未来一月 | 64px | 4 |
   *
   * 写死一个值必有一档是错的（旧的 `cellShape` 用 4 / 24，是按 40px 宽格子定的）。
   */
  const denseMax = $derived(board.days.length <= 2 ? 24 : board.days.length <= 8 ? 8 : 4);
  const colorOf = $derived(
    new Map(groups.map((g, i) => [g.agentId, COLORS[i % COLORS.length] as string])),
  );

  /**
   * 今日（≤ 2 天）视图的**小时刻度**。
   *
   * 为什么只在这一档画：今日一天占一整屏（~1100px）⇒ 6 小时一根 ≈ 275px，
   * 正好当量尺。7 天就只剩 ~140px/天，再画小时刻度就变成「一厘米的尺子」——
   * 那正是煊说不要的东西。
   */
  const hourTicks = $derived.by(() => {
    if (!win || board.days.length > 2) return [];
    const span = win.end - win.start;
    const step = span > 86400 ? 12 * 3600 : 6 * 3600;
    const out: { pct: number; label: string }[] = [];
    for (let at = win.start; at <= win.end; at += step) {
      const d = new Date(at * 1000);
      out.push({
        pct: windowFraction(at, win.start, win.end) * 100,
        label: t().schedule.clock(d.getHours(), d.getMinutes()),
      });
    }
    return out;
  });

  /** 传给每行的刻度位置（只传百分比，行里不需要标签） */
  const tickPcts = $derived(hourTicks.map((h) => h.pct));

  /** 折叠的分组（agentId 集合）。默认全展开 —— 第一次打开得能看见全貌 */
  let collapsed = $state<Set<string>>(new Set());

  function toggle(agentId: string): void {
    const next = new Set(collapsed);
    if (next.has(agentId)) next.delete(agentId);
    else next.add(agentId);
    collapsed = next;
  }

  /**
   * 开关一条闹钟（点名字前的色标）。
   *
   * ⚠️ 不在 `$effect` 里 —— `wire.test.ts` 的白名单钉死了那个 refresh effect
   *    只许调 `.setRange()`（在 effect 里读 board 会成环）。写操作是用户动作，
   *    走 onclick，天然不在那条判据的辖区内。
   */
  async function toggleEnabled(a: Alarm): Promise<void> {
    // boardRev / store.board 的更新都在 store 内部；失败先不弹框（最高频动作不打断）。
    await scheduleStore.setEnabled(a.id, !a.enabled);
  }

  /** 请求删除 —— 只设目标弹确认框，真正的删在 `confirmRemove` 里。 */
  function requestRemove(a: Alarm): void {
    scheduleStore.requestRemove(a);
  }

  /** 点组头的 + —— 记下给哪个泳道建，弹 new-alarm dialog。 */
  let newFor = $state<string | null>(null);
  function openNewFor(agentId: string): void {
    newFor = agentId;
  }
  function closeNew(): void {
    newFor = null;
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
  <div class="wrap" style="--days: {board.days.length || 1}">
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
        「显示已耗尽」—— 默认关：再也不会响的闹钟不占屏幕。
        shadcn Switch 而不是 ToggleGroup：这是单个布尔设置，不是 2–5 选一。
        ⚠️ 这个 Switch 在项目里第一次被真正使用，官方 data-checked 变体不生成 CSS，
           组件里已经改成 data-[state]，实测可见（见 switch.svelte 头部）。
      -->
      <label class="show-ex">
        <Switch
          size="sm"
          checked={scheduleStore.showExhausted}
          onCheckedChange={(v) => scheduleStore.setShowExhausted(v)}
          aria-label={t().schedule.showExhausted}
        />
        <span>{t().schedule.showExhausted}</span>
      </label>

      <!--
        「新建」入口已搬进每个分组组头的行尾「+」（煊 2026-12-10 拍板）：
        点哪个组的 + 就给哪个 agent 建，不必先选中再改泳道。
      -->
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
    {:else if visibleAlarms.length === 0}
      <!-- 读到的闹钟全是耗尽的（且开关没开）⇒ 跟「本来就没有」分开说 -->
      <div class="empty">
        {board.alarms.length === 0
          ? t().schedule.empty
          : t().schedule.allExhausted}
      </div>
    {:else}
      <div class="scroll" data-testid="schedule-grid">
        <div class="sheet">
          <!-- ── 日期表头（吸顶；左上角格跟名字列一样 sticky） ── -->
          <div class="hrow">
            <div class="hname">
              <!-- 今日视图的日期放在角格里：轨道那块要留给小时刻度 -->
              {#if hourTicks.length > 0 && board.days.length > 0}
                <span class="hname-day">{label(board.days[0])}</span>
                <span class="hname-tod">{t().schedule.today}</span>
              {/if}
            </div>
            <div class="htrack">
              <TimeGrid blocks={dayBlocks} {nowPct} bands={false} />
              {#if hourTicks.length > 0}
                {#each hourTicks as h (h.pct)}
                  {#if h.pct > 1 && h.pct < 99}
                    <div class="htick" style="left: {h.pct}%">{h.label}</div>
                  {/if}
                {/each}
              {:else}
                {#each dayBlocks as b (b.key)}
                  <div
                    class="hday"
                    class:today={b.today}
                    style="left: {b.left}%; width: {b.width}%"
                    title={b.truncated ? t().schedule.dayTruncated : undefined}
                  >
                    <span class="d">{b.label}</span>
                    {#if b.today}<span class="tod">{t().schedule.today}</span>{/if}
                    {#if b.truncated}<span class="ell">⋯</span>{/if}
                  </div>
                {/each}
              {/if}
              {#if nowPct !== null}
                <!--
                  红线顶上的**小圆**（不是胶囊标签）。
                  早版在这里放了一颗「现在」胶囊标签，实测 12-09 那格的日期被完全遮住 ——
                  红线是通用语言，不需要文字，给个 `title` 就够了。
                -->
                <div class="nowdot" style="left: {nowPct}%" title={t().schedule.now}></div>
              {/if}
            </div>
          </div>

          <!-- ── 分组：一个 agent 一组，可折叠，显示条数 ── -->
          {#each groups as g (g.agentId)}
            <div class="grow">
              <div class="gname">
                <Button
                  variant="ghost"
                  size="xs"
                  class="gname-btn gap-1 text-foreground"
                  onclick={() => toggle(g.agentId)}
                >
                  <!--
                    ⚠️ 旋转包在 wrapper 上，**不写在 ChevronRight 上**：
                       Svelte 5 的 `class:` 指令不能用在组件上（svelte-check 直接报
                       `component_invalid_directive`），而把 `class="caret open"` 传给组件
                      又会碰上 scoped 样式命不中组件根元素那个坑。
                       wrapper 是本组件的元素 ⇒ 作用域、指令、过渡都稳。
                  -->
                  <span class="caret" class:open={!collapsed.has(g.agentId)}>
                    <ChevronRight size={14} aria-hidden="true" />
                  </span>
                  <span class="gdot" style="--ag: {colorOf.get(g.agentId)}"></span>
                  <span class="gid">{labelOf(g.agentId)}</span>
                </Button>
                <!--
                  条数徽标靠右、跟 + 挨一起（煊 12-10 拍）。包一层 span 让 margin-left:auto
                  / shrink-0 直接命中本组件元素，不走 :global（避组件根命不中的老坑）。
                  纯数字不带量词（量词徒增 i18n 压力）；outline 描边款避免跟组头灰带撞色隐身。
                -->
                <span class="gcount"><Badge variant="outline">{g.alarms.length}</Badge></span>
                <!--
                  ⭐ 建闹钟入口：组头行尾、紧跟条数徽标。放在折叠 Button **外面**
                  （不是它子元素），这样点 + 不会冒泡触发折叠。
                  ⚠️ 用 shadcn Button 基元，不手捧裸 <button>（裸元素闸门 CI 上
                  GATES_BLOCKING=1 会 exit 1，本地没设该变量会假绿，2026-12-10 踩过）。
                  外观全靠 .gadd（:global 命中传给子组件的 class），variant/size 只做底。
                -->
                <Button
                  variant="ghost"
                  size="icon-xs"
                  class="gadd"
                  title={t().schedule.newAlarmForm.title(labelOf(g.agentId))}
                  aria-label={t().schedule.newAlarmForm.title(labelOf(g.agentId))}
                  onclick={() => openNewFor(g.agentId)}
                  data-testid="schedule-add-for-{g.agentId}"
                >+</Button>
              </div>
              <div class="gband"></div>
            </div>

            {#if !collapsed.has(g.agentId)}
              {#each g.alarms as a (a.id)}
                <ScheduleTrack
                  alarm={a}
                  days={board.days}
                  points={flatPoints.get(a.id) ?? []}
                  win={win ?? { start: 0, end: 1 }}
                  {nowSecs}
                  color={colorOf.get(g.agentId) ?? COLORS[0]}
                  {denseMax}
                  ticks={tickPcts}
                  onToggle={() => toggleEnabled(a)}
                  onRemove={() => requestRemove(a)}
                />
              {/each}
            {/if}
          {/each}
        </div>
      </div>
    {/if}

    <!--
      hover 提示浮层。放在 `.wrap` 里面而不是 `ScheduleTrack` 里面：
      轨道是 `overflow: hidden`，absolute 的浮层会被裁掉。
      ⚠️ `.wrap` 有 `contain: inline-size` —— 它**不**建立 fixed 定位的 containing block
         （那个是 `contain: layout/paint` 的事），所以 fixed 仍然相对视口。
         万一哪天这里改成 `contain: layout`，浮层会整体偏移 —— 下面留了实测位置。
    -->
    <HoverTip />
    <RemoveDialog />
    <NewAlarmDialog
      agentId={newFor}
      agents={rosterIds.length ? rosterIds : groups.map((g) => g.agentId)}
      onClose={closeNew}
    />
  </div>
</PlatformPanel>

<style>
  /*
   * ⭐ 这块是**本模块的几何**，一处定义、别处全用变量。
   *
   * | 变量 | 谁在用 |
   * |---|---|
   * | `--name-w` | 表头角格、分组表头、每行名字列（sticky 的那一列） |
   * | `--row-h` | 每行的轨道高度 |
   * | `--day-min` | 每行的 `.track` 与表头 `.htrack`（**铺满 / 滚动**的分界线） |
   *
   * 三处各自写 64px ⇒ 改一处就错位，而且不报错。
   *
   * `--pad-x` 是**面板内边距**（跟 `PlatformPanel` 标题文字对齐那条约定），
   * 挂在变量上而不是每个 `padding` 里重写一遍 px —— 否则闸门 ② 会把它们
   * 逐条记成「新的硬编码间距」。
   */
  .wrap {
    --pad-x: 18px;
    --name-w: 160px;
    --row-h: 44px;
    --day-min: 64px;
    --head-h: 46px;
    --ghead-h: 30px;

    flex: 1;
    min-height: 0;
    /*
     * ⚠️ `contain: inline-size` 是这整块网格能装入页面的**那一条**，
     *    不是性能优化。（2026-12-08 首版没有它，整块内容向右溢出 240px。）
     *
     * 为什么光 `min-width: 0` 不够：`.sheet` 是 `width: max-content`
     * （31 天 × 64px = 1984px），flex item 默认 `min-width: auto`。
     * 我在 `.wrap` / `.scroll` 上都加了 `min-width: 0`，**没用** —— 因为
     * 被撑爆的是更外面的 `<main>`（shadcn `SidebarInset`，`min-width: auto`），
     * 它不肯比后代窄，于是连 256px 侧栏都不算进去，内容区右边界跑到 1680。
     * `<main>` 是全局骨架，不是本模块的地盘。
     *
     * `contain: inline-size` = 「本元素的行内尺寸**只听外部**，不看后代」。
     * 一行就把宽度依赖链断在这里，后代再怎么 `max-content` 也只能在
     * `.scroll` 里自己滚。
     *
     * ⚠️ 反过来也要说：不支持 `contain` 的引擎会**静默退回溢岀**（不报错）。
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

  /* 「显示已耗尽」开关 + 文字，和视图切换同一排 */
  .show-ex {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    font-size: var(--fs-label);
    color: var(--muted-foreground);
    cursor: pointer;
    white-space: nowrap;
    flex: 0 0 auto;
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
   * 滚动容器：**横向也要能滚**（「未来一月」= 31 天 × 64px）。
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
    display: flex;
    flex-direction: column;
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
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 0 var(--sp-2) 0 var(--pad-x);
  }

  .hname-day {
    font-size: var(--fs-label);
    font-weight: var(--fw-strong);
    color: var(--foreground);
  }

  .hname-tod {
    font-size: 10px;
    color: var(--muted-foreground);
  }

  /* 小时刻度标签（今日视图）—— 贴着表头底部，别顶到上线 */
  .htick {
    position: absolute;
    bottom: 5px;
    transform: translateX(-50%);
    font-size: 10px;
    line-height: 1;
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  /* 两端那两个（00:00 / 24:00）会溢出边界，干脆不显示文字 —— 轨道边界本身就是端点 */

  /* ⚠️ 跟每行的 `.track` 同一条算式：宽度必须一模一样，否则表头的日期会跟
     下面的天分隔线错开（而且只在滚动时才看得出来）
     `overflow: hidden` 是**故意的**：两端的小时标签 / 刻度线半截落在边界外，
     不裁就会让 `scrollWidth` 多出十几 px ⇒ 今日视图凭空多一条横向滚动条。 */
  .htrack {
    position: relative;
    flex: 1 0 calc(var(--days) * var(--day-min));
    height: var(--head-h);
    min-width: 0;
    overflow: hidden;
  }

  .hday {
    position: absolute;
    top: 0;
    bottom: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0;
    font-size: var(--fs-label);
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
    /* 日期不许折行：一折就只有这一列变高，看着像错位 */
    white-space: nowrap;
    overflow: hidden;
  }

  .hday.today {
    color: var(--foreground);
    font-weight: var(--fw-strong);
  }

  .hday .tod {
    font-weight: var(--fw-normal);
    font-size: 10px;
    color: var(--muted-foreground);
    line-height: 1;
  }

  /* 被截断的那天：一个 `⋯`。绝对定位，**不占宽度**（列可能只有 64px） */
  .hday .ell {
    position: absolute;
    top: 2px;
    right: 3px;
    font-size: 10px;
    line-height: 1;
    color: var(--muted-foreground);
  }

  /* 红线顶端的小圆：跟时间轴同色，不遮表头文字 */
  .nowdot {
    position: absolute;
    top: 4px;
    transform: translateX(-50%);
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--destructive);
    pointer-events: none;
    z-index: 2;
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
    padding: 0 var(--sp-2);
    display: flex;
    align-items: center;
    border-right: 1px solid var(--border);
    min-width: 0;
  }

  /* 分组那条淡带子横铺整个轨道 —— 宽度跟 `.track` 同一个算式 */
  .gband {
    flex: 1 0 calc(var(--days) * var(--day-min));
    background: var(--muted);
  }

  /* 分组表头上的小色块：跟这一组所有行的点同色 */
  .gdot {
    flex: 0 0 8px;
    width: 8px;
    height: 8px;
    border-radius: calc(var(--r-sm) / 4);
    background: var(--ag);
  }

  .gid {
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    white-space: nowrap;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /*
    组名 Button 传给 shadcn 组件 ⇒ 必须 :global 命中，双类抬特异性压过它自带的
    shrink-0 / max-w-full。收紧为 flex:1 + min-width:0，让长名字走 gid 的 ellipsis，
    右侧 gcount(条数) 与 + 都 shrink-0 —— 它们贴行尾不被名字顶走
    （真机全量 roster：HEMO·赫默 / stock-夜哨那几组 + 曾跑到轨道区，煊 12-10 报）。
  */
  .gname :global(.gname-btn.gname-btn) {
    flex: 1 1 auto;
    min-width: 0;
    width: auto;
    max-width: none;
    overflow: hidden;
  }

  /*
    条数徽标 + 建闹钟入口：两者在组头行尾贴成一组。margin-left:auto 落在 gcount 上，
    把 [条数][+] 整组推到右缘；gcount / + 都 shrink-0 ⇒ 数字位数、名字长短都不推 +。
    ⚠️ class="gadd" 传给 shadcn Button 子组件 ⇒ Svelte 不给它加作用域 hash，
    必须 :global 才命中（同 ScheduleTrack 的 .del 坑）。双类 .gadd.gadd 抬特异性，
    压过 Button 自带 size="icon-xs" 的 size-6，外观跟手捧裸 button 时一致。
  */
  .gcount {
    margin-left: auto;
    margin-right: var(--sp-1);
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
  }
  .gname :global(.gadd.gadd) {
    flex: 0 0 20px;
    width: 20px;
    height: 20px;
    display: grid;
    place-items: center;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--background);
    color: var(--muted-foreground);
    font-size: 15px;
    line-height: 1;
    cursor: pointer;
  }
  .gname :global(.gadd.gadd:hover) {
    background: var(--accent);
    color: var(--foreground);
  }
  .gname :global(.gadd.gadd:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .caret {
    display: flex;
    width: 14px;
    height: 14px;
    flex: 0 0 14px;
    /* lucide 默认就是 fill:none / stroke:currentColor / stroke-width:2 ⇒ 这里不用重写 */
    color: var(--muted-foreground);
    transition: transform 120ms ease;
  }

  .caret.open {
    transform: rotate(90deg);
  }
</style>
