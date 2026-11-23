<script lang="ts">
  /**
   * ⭐ **后台任务面板**（issue #571）—— 输入框上方浮条那个按钮弹出来的东西。
   *
   * ## 这一层只做「渲染 + 转发事件」
   *
   * 轮询、缓存、停进程全在 `lib/processes/store.svelte.ts`；
   * 取最后三行、算「多久前」全在 `lib/processes/model.ts`（有单测）。
   * 这里不该出现 `if (x > 3)` 这种判断。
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
   * ### ③ 没输出过的行**不包 Collapsible**
   *
   * `queue` 的规则原话：「A todo without a description stays a `Trace.Line`」。
   * 点开一个空的东西比不能点更糟。
   *
   * ## 为什么没有遮罩
   *
   * 用户点开它是为了「对照着聊天内容核对」—— agent 说了「我起了 dev server」，
   * 然后要核对列表里真有这条。模态会把这个参照物盖黑。
   * ⇒ 非模态，点外面就关。
   */
  import * as Trace from "$lib/components/ui/trace/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { cn } from "$lib/utils.js";
  import { t } from "$lib/i18n/index.svelte";
  import { formatElapsed } from "$lib/chat/format";
  import {
    hasExpandableOutput,
    outputAgeMs,
    statusKey,
    takeLastLines,
    type LiveProcess,
  } from "./model";
  import type { ProcessesStore } from "./store.svelte";
  import { Square, Terminal } from "@lucide/svelte";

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
   */
  let openIds = $state<Set<string>>(new Set());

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
      void store.toggleRow(p);
    } else {
      const s = new Set(openIds);
      s.delete(id);
      openIds = s;
      void store.toggleRow(p); // store 里「已经有 ⇒ 删掉」
    }
  }

  /** 一个任务的图标 —— 现在只有 bash，但形状留着（`ProcessKind` 有四个值）。 */
  function kindIcon() {
    // ⚠️ `ProcessKind` 将来会有 watchdog / cron / subagent，各有各的图标。
    //    现在只有 bash ⇒ 一个 Terminal 就够，**不提前造四套映射**。
    return Terminal;
  }

  /** 某一行该给 `Trace.Line` 什么 status（见文件头 ①）。 */
  function lineStatus(p: LiveProcess): "pending" | undefined {
    return p.row.status.state === "starting" ? "pending" : undefined;
  }
</script>

{#snippet taskTitle(p: LiveProcess)}
  <!--
    ⭐ 标题位 = agent 填的**人话名**（issue #883），没填就退回命令摘要并**显式标注**。

    ## 为什么没填时要加「（未说明用途）」而不是光显示命令

    光显示 `npm run dev` 会让人以为那就是 agent 给的说明，而它只是命令首行。
    **UI 不能在「填了」和「没填」之间说谎** —— 人正是在这里判断该不该停掉它，
    而停掉是整棵进程树一起杀。

    ⚠️ 完整命令挂在 HTML `title` 属性上（鼠标悬停才出）：它不占一行宽度，
    但「这行到底在跑什么」随时可查。

    ⚠️ 抽成 snippet 的理由跟 `stopButton` 一样 —— 模板里有**两个分支**
    （可展开的行 / 没输出的单行），写两遍就一定会漂。
  -->
  <Trace.Title title={p.row.command}>
    {p.row.title ?? p.row.name}{#if !p.row.title}<span class="text-muted-foreground/60">{t()
        .processes.untitled}</span>{/if}
  </Trace.Title>
{/snippet}

{#snippet stopButton(p: LiveProcess)}
  <!--
    ⭐ **面板里唯一的破坏性操作**（issue #638）。

    ## 为什么不能是 `ghost`

    `ghost` 本来就没边框、没底色，再叠一个 `text-muted-foreground` ⇒ 彻底退化成
    跟「13 秒」同一层级的纯文字。用户的反馈就是「看不出那是按钮」。

    它是一个**会把整棵进程树杀掉**的动作，却画得比底部那句脚注还轻 ——
    危险动作不该靠人猜哪里能点。

    ## 具体选择

    | 项 | 值 | 理由 |
    |---|---|---|
    | `variant` | `outline` | 常驻边框，**静态截图就能看出是按钮** |
    | 字色 | `text-destructive` | 永久红色，不靠 hover 才显形 —— 静态截图里也是红的 |
    | `size` | `xs` | 正好是原来的 `h-6 px-2 text-xs`，尺寸一点没变 |
    | 图标 | `Square` | 跟聊天栏那个「停止生成」同一个语义符号 |

    ## ⚠️ 为什么抽成 snippet

    这个按钮在模板里有**两个分支**（可展开的行 / 没输出的单行），原来各写了一遍。
    issue #638 的判据之一就是「两条分支外观一致」—— 写两遍就一定会漂，
    所以合成一处 `{@render stopButton(p)}`。

    ⚠️ 不用 hover 才显形：触屏、截图、以及「先扫一眼找按钮」全都看不到。
  -->
  <Button
    variant="outline"
    size="xs"
    class="text-destructive hover:bg-destructive/10 hover:text-destructive shrink-0"
    disabled={store.stopping[p.row.id] ?? false}
    title={t().processes.stopTitle}
    onclick={(e) => {
      // ⚠️ 一个分支包在 `Trace.Collapsible` 里 —— 不拦住就会顺带触发展开
      e.stopPropagation();
      void store.stop(p.row.id);
    }}
  >
    <Square class="size-2.5 fill-current" />
    {t().processes.stop}
  </Button>
{/snippet}

<!--
  ⚠️ 这一层是「卡片」本身。**定位和开合由父组件管**（`ChatPane` 的 float-bar），
     这里不写 `position: absolute` —— 那会让「贴着按钮向上弹」变成第二处坐标计算。

  ⚠️ `max-h-full` + `min-h-0` 不能省：父容器（`.task-popover`）有高度上限，
     这里不跟着收的话，列表会把面板顶破 —— 表现是「顶部盖住聊天头部」。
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
      ⚠️ 面板**不跟着内容长高** —— 否则会把聊天区顶没。
      ⚠️ `overscroll-behavior: contain` 防止滚到头之后把聊天区也滚了。
      ⚠️ `flex-1 min-h-0` 而不是写死 `max-h-[360px]`：上限由**外壳**（`.task-popover`）
         算（它才知道聊天区多高），这里只负责「把剩下的空间用完、多的滚」。
         写死的话，窗口矮时照样顶出屏幕。
    -->
    <div
      class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto overscroll-contain"
    >
      {#each store.rows as p (p.row.id)}
        {@const expandable = hasExpandableOutput(p.row)}
        {@const open = openIds.has(p.row.id)}
        {@const Icon = kindIcon()}
        {@const tail = store.tails[p.row.id]}
        {@const ageMs = outputAgeMs(p.row.lastOutputAt)}

        {#if expandable}
          <!--
            ⭐ 有输出 ⇒ 包 Collapsible（点行展开最后三行）。

            ⚠️ `min-w-0` 一路传下去：标题要能 `truncate`。
            ⚠️ row 用 `items-start`：图标跟标题首行对齐（`Trace` 官方就是
               `self-start` + 0.5 偏移），不是跟整块居中对齐。
          -->
          <Trace.Collapsible
            {open}
            onOpenChange={(v) => toggle(p, v)}
            class="group/row"
          >
            <div class="flex min-w-0 items-start gap-1">
              <!-- ⚠️ Trigger 必须占满剩余宽度，否则「停止」贴不到右边 -->
              <Trace.CollapsibleTrigger class="flex-1">
                <Trace.Line status={lineStatus(p)}>
                  <Trace.Icon><Icon /></Trace.Icon>
                  {@render taskTitle(p)}
                  <Trace.Description>
                    {formatElapsed(p.elapsedSecs * 1000)}
                  </Trace.Description>
                </Trace.Line>
              </Trace.CollapsibleTrigger>

              <!-- ⚠️ 停止按钮在 Trigger **外面**（见文件头 ②） -->
              {@render stopButton(p)}
            </div>

            <Trace.CollapsibleContent>
              {#if tail}
                <!--
                  ⚠️ 「最后 N 行 · 共 M 行」不是装饰 —— 它是**诚实**。
                  静默截断是另一种谎报（跟 `dropped` 那条纪律同源）。
                -->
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
                      <!--
                        ⚠️ 照实说「多久前」，**不说「疑似卡住」**。
                        这是这个面板唯一能帮人判断「不动了」的信号，
                        但 `npm run dev` 半小时没输出也完全正常。
                        给数是帮忙，下判断是误导。
                      -->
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
                <!-- 还在路上（第一次拉） -->
                <div class="text-muted-foreground px-1 py-1 text-[11px]">…</div>
              {/if}
            </Trace.CollapsibleContent>
          </Trace.Collapsible>
        {:else}
          <!--
            ⭐ 没输出过 ⇒ **就是一条 Line，不包 Collapsible**（见文件头 ③）。
            ⚠️ 它的标题和耗时跟上面那些行**左右对齐** —— chevron 只在有内容时
               才占位，所以这行不会缩进去（`TraceIcon` 的 `-ml-1` 也一致）。
          -->
          <div class="flex min-w-0 items-start gap-1">
            <Trace.Line status={lineStatus(p)} class="flex-1 py-1">
              <Trace.Icon><Icon /></Trace.Icon>
              {@render taskTitle(p)}
              <Trace.Description>
                {formatElapsed(p.elapsedSecs * 1000)}
              </Trace.Description>
            </Trace.Line>

            {@render stopButton(p)}
          </div>
        {/if}
      {/each}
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

<style>
  /*
   * ⚠️ 没有 `position: absolute` —— 定位归父组件（`ChatPane` 的浮条）。
   *
   * 这里这条只是为了「点外面关掉」能用 `onClose` 之外的方式：
   * 面板本身不吃 `pointer-events` 之外的东西。
   */
</style>
