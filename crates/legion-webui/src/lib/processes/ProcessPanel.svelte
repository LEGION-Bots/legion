<script lang="ts">
  /**
   * ⭐ **后台任务面板**（issue #571 / #221）—— 输入框上方浮条那个按钮弹出来的东西。
   *
   * ## 这一层只做「渲染 + 转发事件」
   *
   * 轮询、合流、停进程全在 `lib/processes/store.svelte.ts`；
   * 合流、分组、取最后三行、算「多久前」全在 `lib/processes/model.ts`（有单测）。
   * 这里不该出现业务判断。
   *
   * ## ⭐ 两类任务、一个面板、分两组（issue #221）
   *
   * - **后台命令**（`proc_…`）：真进程，可展开看最后三行输出。图标 `Terminal`。
   * - **看门狗**（`wdg:<tag>`）：盯梢任务，**没有输出可展**。图标 `Radar`（冷色）。
   *
   * 分组是 `groupRows()` 纯函数算的；这里只按 `kind` 把两组各渲染一遍。
   * 空组不显示（稿子 §③ 判据 3）。
   *
   * ## 底座是 `Trace`（不是 Item / 不是 dialog）
   *
   * `Trace` 是 AI Elements 里 `queue` / `task` 的共同底座。
   * 它自带的四件事正好是这里要的：折叠展开、展开内容缩进 + 左边竖线、
   * 耗时 `tabular-nums`、chevron 旋转。
   *
   * ## ⚠️⚠️ 三条不能照抄的地方（照抄了就出错）
   *
   * ### ① `status="running"` 在我们这里是**说谎**
   *
   * `trace-line.svelte` 里 `data-[status=running]:*:data-[slot=trace-title]:shimmer`
   * —— running 的视觉效果是**标题 shimmer 动画**。
   *
   * 而后台任务跑一小时也不是「一直在动」。给它套 shimmer 就是断言
   * 「它正在干活」，而 `processes/types.rs` 明写 `ProcessStatus` **不回答**
   * 「它是不是卡死了」—— 那是软观测（`lastOutputAt`）加人的判断才能得的。
   *
   * ⇒ `Starting` 传 `pending`（opacity-60，诚实的「还没确认」）；
   *    `Running` **不传**（默认 muted，只陈述「活着」）。
   *
   * ### ② `Trigger` 是真 `<button>` ⇒ 「停止」必须在外面
   *
   * 嵌按钮既非法 HTML，又会让「点停止」顺带触发展开。
   *
   * ### ③ 没输出的行**不包 Collapsible**
   *
   * `queue` 的规则原话：「A todo without a description stays a `Trace.Line`」。
   * 点开一个空的东西比不能点更糟。
   * ⚠️ 看门狗**永远**没有累积输出 ⇒ 它是一条纯 `Trace.Line`，连 chevron 都没有。
   *
   * ## 为什么没有遮罩
   *
   * 用户点开它是为了「对照着聊天内容核对」—— agent 说了「我起了 dev server」，
   * 然后要核对列表里真有这条。模态会把这个参照物盖黑。
   * ⇒ 非模态，点外面就关。
   */
  import * as Trace from "$lib/components/ui/trace/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { formatElapsed } from "$lib/chat/format";
  import {
    groupRows,
    hasExpandableOutput,
    outputAgeMs,
    takeLastLines,
    type LiveProcess,
    type TaskRow,
  } from "./model";
  import type { ProcessesStore } from "./store.svelte";
  import { Radar, Square, Terminal } from "@lucide/svelte";

  let {
    store,
    /** 当前 agent 的显示名（面板标题里那个「阿呆」） */
    agentName = "",
    /** 点外面关掉 —— 由父组件决定「外面」是哪儿（见浮层的定位约定） */
    onClose,
  }: {
    store: ProcessesStore;
    agentName?: string;
    onClose?: () => void;
  } = $props();

  /**
   * 展开的行的 id 集合。
   *
   * ⚠️ **只存在组件里，不进 store**：用户关掉面板再打开，「展开」这个
   * 一次性状态不该被记住（他要的是「快速看一眼」，不是「恢复上次布局」）。
   * 看门狗行永远进不来（它没有可展开输出）。
   */
  let openIds = $state<Set<string>>(new Set());

  /** 两组（命令 / 看门狗）—— 分组是纯函数，模板里只渲染这两份。 */
  const groups = $derived(groupRows(store.rows));

  /**
   * 展开 / 收起一行。
   *
   * ⚠️ 展开的同时去拉 tail（store 里做）；收起时 store 会把那份 tail 删掉。
   * 两件事必须一起发生 —— 只改 `openIds` 会让展开时闪一帧空内容。
   */
  function toggle(p: LiveProcess, next: boolean) {
    const id = p.row.id;
    if (next) {
      openIds = new Set([...openIds, id]);
      void store.toggleRow({ kind: "bash", id, live: p });
    } else {
      const s = new Set(openIds);
      s.delete(id);
      openIds = s;
      void store.toggleRow({ kind: "bash", id, live: p }); // store 里「已经有 ⇒ 删掉」
    }
  }

  /** 一个任务的图标 —— 命令用 Terminal，看门狗用冷色 Radar（稿子 §① 拍板）。 */
  function kindIcon(kind: TaskRow["kind"]) {
    return kind === "watchdog" ? Radar : Terminal;
  }

  /** 某一行该给 `Trace.Line` 什么 status（见文件头 ①）。 */
  function lineStatus(p: LiveProcess): "pending" | undefined {
    return p.row.status.state === "starting" ? "pending" : undefined;
  }
</script>

{#snippet taskTitle(title: string, command: string, untitled: boolean)}
  <!--
    ⭐ 标题位 = agent 填的**人话名**（issue #883），没填就退回命令摘要并**显式标注**。

    ## 为什么没填时要加「（未说明用途）」而不是光显示命令

    光显示 `npm run dev` 会让人以为那就是 agent 给的说明，而它只是命令首行。
    **UI 不能在「填了」和「没填」之间说谎** —— 人正是在这里判断该不该停掉它。

    看门狗行的 tag 总是人话名（起任务时必填），所以 `untitled` 恒为 false。
    ⚠️ 完整命令挂在 HTML `title` 属性上（鼠标悬停才出），不占一行宽度。
  -->
  <Trace.Title {title}>
    {title}{#if untitled}<span class="text-muted-foreground/60">{t()
        .processes.untitled}</span>{/if}
  </Trace.Title>
{/snippet}

{#snippet stopButton(row: TaskRow)}
  <!--
    ⭐ **面板里唯一的破坏性操作**（issue #638）。

    `variant="outline"` 常驻边框（静态截图能看出是按钮），字色 `text-destructive`
    永久红，图标 `Square` 跟聊天栏「停止生成」同语义。

    ⚠️ 抽成 snippet：两类行都要它，写两遍一定会漂。
    ⚠️ 点它会 `stopPropagation` —— 包在 `Trace.Collapsible` 里时不顺带触发展开。
  -->
  <Button
    variant="outline"
    size="xs"
    class="text-destructive hover:bg-destructive/10 hover:text-destructive shrink-0"
    disabled={store.stopping[row.id] ?? false}
    title={t().processes.stopTitle}
    onclick={(e) => {
      e.stopPropagation();
      void store.stop(row.id);
    }}
  >
    <Square class="size-2.5 fill-current" />
    {t().processes.stop}
  </Button>
{/snippet}

<!--
  ⚠️ 这一层是「卡片」本身。**定位和开合由父组件管**（`ChatPane` 的 float-bar），
     这里不写 `position: absolute`。
  ⚠️ `max-h-full` + `min-h-0` 不能省：父容器（`.task-popover`）有高度上限。
-->
<div
  class="bg-popover text-popover-foreground ring-foreground/10 flex max-h-full min-h-0 w-full flex-col gap-1 rounded-lg p-2 text-sm ring-1"
  role="dialog"
  aria-label={t().processes.title}
  tabindex="-1"
>
  <!-- ── 标题：说清**是谁的**任务 ── -->
  <div class="flex items-baseline gap-2 px-1 pt-0.5 pb-1.5">
    <span class="text-[13px] font-semibold">{t().processes.title}</span>
    <span class="text-muted-foreground ml-auto text-[11px] tabular-nums">
      {#if agentName}
        {t().processes.subtitle.replace("{agent}", agentName).replace(
          "{n}",
          String(store.count),
        )}
      {:else}
        {t().processes.subtitleNoAgent.replace("{n}", String(store.count))}
      {/if}
    </span>
  </div>

  <!-- ── 列表 ── -->
  {#if store.rows.length === 0}
    <div class="text-muted-foreground px-2 py-6 text-center text-xs">
      {store.error || t().processes.empty}
    </div>
  {:else}
    <!--
      ⭐ 任务多了自己滚（煊：「用户自己滚动着看就好了」）。
      ⚠️ `flex-1 min-h-0` 而不是写死 `max-h-[360px]`：上限由外壳算。
      ⚠️ `overscroll-contain` 防止滚到头之后把聊天区也滚了。
    -->
    <div
      class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto overscroll-contain"
    >
      <!-- ══════════ 组 1：后台命令 ══════════ -->
      {#if groups.bash.length > 0}
        <div class="flex flex-col gap-1">
          <div class="text-muted-foreground flex items-baseline gap-1.5 px-1 text-[10.5px] font-semibold tracking-wide">
            <span>{t().processes.groupBash}</span>
            <span class="font-normal opacity-70 tabular-nums">{groups.bash.length}</span>
            <span class="ml-1 h-px flex-1 bg-border"></span>
          </div>

          {#each groups.bash as row (row.id)}
            {@const p = row.live}
            {@const expandable = hasExpandableOutput(p.row)}
            {@const open = openIds.has(row.id)}
            {@const Icon = kindIcon("bash")}
            {@const tail = store.tails[row.id]}
            {@const ageMs = outputAgeMs(p.row.lastOutputAt)}

            {#if expandable}
              <!-- 有输出 ⇒ 包 Collapsible（点行展开最后三行） -->
              <Trace.Collapsible
                {open}
                onOpenChange={(v) => toggle(p, v)}
                class="group/row"
              >
                <div class="flex min-w-0 items-start gap-1">
                  <Trace.CollapsibleTrigger class="flex-1">
                    <Trace.Line status={lineStatus(p)}>
                      <Trace.Icon><Icon /></Trace.Icon>
                      {@render taskTitle(p.row.title ?? p.row.name, p.row.command, !p.row.title)}
                      <Trace.Description>
                        {formatElapsed(p.elapsedSecs * 1000)}
                      </Trace.Description>
                    </Trace.Line>
                  </Trace.CollapsibleTrigger>
                  {@render stopButton(row)}
                </div>

                <Trace.CollapsibleContent>
                  {#if tail}
                    {@const picked = takeLastLines(tail.tail, 3)}
                    <div class="bg-muted/60 ring-foreground/5 overflow-hidden rounded-md ring-1">
                      {#if picked.shown > 0}
                        <pre
                          class="text-muted-foreground overflow-x-auto px-2.5 py-1.5 font-mono text-[11px] leading-relaxed whitespace-pre">{picked.text}</pre>
                      {/if}
                      <div
                        class="text-muted-foreground/80 ring-foreground/5 flex items-center gap-2 border-t px-2.5 py-1 text-[10.5px] tabular-nums ring-1"
                      >
                        <span>
                          {t()
                            .processes.tailSummary.replace("{shown}", String(picked.shown))
                            .replace("{total}", String(tail.lineCount))}
                        </span>
                        {#if tail.dropped > 0}
                          <span title={t().processes.tailTruncated} class="text-destructive">
                            · {t().processes.tailTruncated}
                          </span>
                        {/if}
                        {#if ageMs !== null}
                          <span class="ml-auto">{t().processes.lastOutput.replace(
                              "{t}",
                              formatElapsed(ageMs),
                            )}</span>
                        {/if}
                      </div>
                    </div>
                  {:else if tail === null}
                    <div class="text-muted-foreground px-1 py-1 text-[11px]">
                      {t().processes.tailMissing}
                    </div>
                  {:else}
                    <div class="text-muted-foreground px-1 py-1 text-[11px]">…</div>
                  {/if}
                </Trace.CollapsibleContent>
              </Trace.Collapsible>
            {:else}
              <!-- 没输出过 ⇒ 就是一条 Line，不包 Collapsible（见文件头 ③） -->
              <div class="flex min-w-0 items-start gap-1">
                <Trace.Line status={lineStatus(p)} class="flex-1 py-1">
                  <Trace.Icon><Icon /></Trace.Icon>
                  {@render taskTitle(p.row.title ?? p.row.name, p.row.command, !p.row.title)}
                  <Trace.Description>
                    {formatElapsed(p.elapsedSecs * 1000)}
                  </Trace.Description>
                </Trace.Line>
                {@render stopButton(row)}
              </div>
            {/if}
          {/each}
        </div>
      {/if}

      <!-- ══════════ 组 2：看门狗 ══════════ -->
      {#if groups.watchdog.length > 0}
        <div class="flex flex-col gap-1">
          <div class="text-muted-foreground flex items-baseline gap-1.5 px-1 text-[10.5px] font-semibold tracking-wide">
            <span>{t().processes.groupWatchdog}</span>
            <span class="font-normal opacity-70 tabular-nums">{groups.watchdog.length}</span>
            <span class="ml-1 h-px flex-1 bg-border"></span>
          </div>

          {#each groups.watchdog as row (row.id)}
            {@const w = row.watchdog}
            {@const Icon = kindIcon("watchdog")}
            <!--
              ⭐ 看门狗 = 纯 Trace.Line：没有 chevron、没有展开、没有 tail。
              registry 不存累积输出（首跑回显是 start 当场给 agent 的），
              给它一个点开是空的箭头比不能点更糟。
            -->
            <div class="flex min-w-0 items-start gap-1">
              <Trace.Line class="flex-1 py-1">
                <Trace.Icon class="text-brand"><Icon /></Trace.Icon>
                {@render taskTitle(w.tag, w.command, false)}
                <Trace.Description title={t().processes.watchdogInterval.replace("{n}", String(w.intervalSecs))}>
                  {t().processes.watchdogMeta
                    .replace("{every}", formatElapsed(w.intervalSecs * 1000))
                    .replace("{elapsed}", formatElapsed(w.runningForSecs * 1000))}
                </Trace.Description>
              </Trace.Line>
              {@render stopButton(row)}
            </div>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  <!-- ── 底部：说清「停了会怎样」 ── -->
  {#if store.rows.length > 0}
    <div
      class="text-muted-foreground flex items-center justify-between border-t px-1 pt-1.5 pb-0.5 text-[10.5px]"
    >
      <span>{t().processes.stopNote}</span>
      <span>{t().processes.refreshNote}</span>
    </div>
  {/if}
</div>
