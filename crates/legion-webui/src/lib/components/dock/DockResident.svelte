<script lang="ts">
  /**
   * ⭐ **住户** —— tab 里那个 app 的界面。
   *
   * ## 2026-11-22：假数据退役，改走**真 host**
   *
   * 之前这里画的是 `fixtures.ts` 的 `demo`（sub / stats / rows 三个编出来的字段）。
   * 那批数据已经删了 —— 判据很简单：**画出来的东西背后要有真的 server**，
   * 否则它就是在替一个不存在的应用许愿。
   *
   * 现在有**两条活路**（`app.mount`，联合类型，互斥）：
   *
   * | `app.mount` | 画什么 |
   * |---|---|
   * | `{kind:"builtin"}` | legion 自己的 Svelte 组件（`DocApp`）—— 不连 server |
   * | `{kind:"mcp"}` | `<iframe>` + `runtimes.sync()` —— 真连接、真握手、真渲染 |
   * | 缺失 | 一行实话：「这个工作台还没有对应的 MCP server」 |
   *
   * ⚠️ 分派判据**只有一处**（`mount.kind`）。别在别处再算一次
   * 「它算不算工作台」—— 两处判据就会互相兜住，注入一个坏分支测试也不红。
   *
   * ## ⚠️ 这一层**不负责**「有哪些 app」
   *
   * tab 里的 app 从 `store` 的 `activeApp` 来，而 `store` 的目录是真发现出来的
   * （`workbench/catalog.ts`：内建平台 app + 已安装 server 的 `tools[].uiResource`）。
   * 目录怎么来是另一件事 —— 本组件只回答「给我一个 app，我怎么把它挂起来」。
   *
   * ## ⚠️ 为什么 `agentId` 必须有
   *
   * `runtimes` 的实例是 **(会话, 工作台)** 各一份（2026-10-16 定案：可能存在
   * agent token 区分身份 ⇒ 跨会话不共用）。所以 `sync()` 的 target 里必须带
   * `agentId`；没有它就只能显示「还没选中会话」，不能编一个。
   *
   * ## 这里**测不到**的东西（别假装覆盖了）
   *
   * `runtimes.sync()` 是在 `$effect` 里调的，而 `$effect` **不在 SSR 里跑**。
   * 所以 `dock.test.ts` 只能验 DOM 形状；「sync 真被调用、iframe 真拿到内容」
   * 走真浏览器验（PR 里贴了截图 + 面板读数）。
   */
  import type { Workbench, DocRef } from "$lib/workbench/model";
  import { appNameOf } from "$lib/workbench/model";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import { wantFrameBorder } from "$lib/workbench/host";
  import { helpFactsOf, helpRequestOf } from "$lib/workbench/app-help";
  import { getBus } from "$lib/events/bus.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import DocApp from "./DocApp.svelte";
  import CastApp from "./CastApp.svelte";
  import ResidentState from "./ResidentState.svelte";

  interface Props {
    app: Workbench;
    /** 实例所属会话。`null` = 还没选中 agent（新装 / profiles 目录空） */
    agentId: string | null;
    /**
     * ⭐ 这份 tab 指向的**具体文件**（`null` = 这是个空态文档 tab，
     * 或者根本不是文档 tab）。
     *
     * ⚠️ 为什么从 tab 传下来、而不是让 `DocApp` 自己去读一个全局单例：
     * 多开之后「当前显示哪份」只能是**当前 tab** 的属性。
     * 放单例里的话，两个 tab 会看到同一份（第二个把第一个顶掉的那种 bug）。
     */
    doc: DocRef | null;
  }

  let { app, agentId, doc }: Props = $props();

  const runtimes = getWorkbenchRuntimes();

  /**
   * 挂载目标。没有 `mcp` 或没有 `agentId` ⇒ `null` ⇒ **不挂 iframe**。
   *
   * ⚠️ 抽成 `$derived` 而不是在 `$effect` 里现算：effect 只依赖它和 `frame`，
   * 依赖面收窄了，不会因为别处的状态变化重跑。
   */
  /** 挂 iframe 的目标 —— **只对 `mcp` 型有意义**。其它一律 `null`。 */
  const target = $derived(
    app.mount?.kind === "mcp" && agentId
      ? { agentId, id: app.id, serverId: app.mount.serverId, tool: app.mount.tool }
      : null,
  );

  /**
   * 运行态。
   *
   * ⚠️⚠️ **只在模板里读，别塞进 `$effect`** —— `sync()` 会写这份状态，
   * 在 effect 里读它就成环（`runtimes.svelte.ts` 文件头写着这条）。
   */
  const session = $derived(agentId ? runtimes.get(agentId, app.id) : null);

  /**
   * ⭐ G10：`_meta.ui.prefersBorder` —— App 说要可见边框 ⇒ iframe 画一圈 1px。
   * 没声明 ⇒ 宿主自己定：不画（dock 全屏让给 App）。判据在 `wantFrameBorder`。
   */
  const framed = $derived(wantFrameBorder(session?.prefersBorder));

  /**
   * 宿主盖层该画哪一种（#1627）—— `null` = 没遮罩（`ready`，界面归 App）。
   *
   * ⚠️ `idle` / `connecting` 都算 loading：`idle` 是 `sync()` 还没跑（`$effect` 不在
   *    SSR 里跑；真浏览器里也就是第一帧）—— 把它也当「不是 ready」才会一闪灰。
   */
  const phase = $derived.by((): "loading" | "empty" | "error" | null => {
    const s = session?.status;
    if (s === "ready") return null;
    if (s === "empty" || s === "error") return s;
    return "loading";
  });

  /**
   * `data-status` 的值 —— **只给测试 / 排查看的一个字**。
   *
   * ⚠️ 它不是分派判据（模板已经按 `mount.kind` 分了）—— 它只把那个结论
   * 翻成一个能断言的字符串。别在这里加「该怎么画」的判断。
   */
  function statusOf(app: Workbench, s: { status: string } | null): string {
    if (app.mount?.kind === "builtin") return "builtin";
    if (app.mount?.kind !== "mcp") return "no-mcp";
    return s?.status ?? "idle";
  }

  /** iframe 元素 —— `sync()` 拿它去挂 View */
  let frame = $state<HTMLIFrameElement | null>(null);

  /**
   * ⭐ 状态页的「帮帮我」（#1659）—— 把「在对话里让伙伴调一次 xxx」变成动作。
   *
   * 宿主拼一条 `chat/send`（`source: "workbench"`）⇒ `events/wire.ts` 接住：
   * `chat.send(text)` + 一句「工作台代你说话：…」→ agent 自己 attach / 调入口工具
   * ⇒ `agent:stream` → `wire.ts` 的 `seedOfCall → setSeed` ⇒ 同一个 bridge 变 ready。
   *
   * 判据（server id / tool / required / error 原文）全在 `helpFactsOf`（纯函数，可单测）；
   * 这里只把当下的 session 状态倒进去。
   */
  function askPartner(): void {
    if (!target) return;
    getBus().emit(
      helpRequestOf(
        helpFactsOf({
          serverId: target.serverId,
          tool: target.tool,
          uiTools: session?.uiTools ?? [],
          phase,
          message: session?.message,
        }),
      ),
    );
  }

  $effect(() => {
    if (target && frame) runtimes.sync(target, frame);
  });
</script>

<div
  class="rs"
  data-testid="dock-resident"
  data-app={app.id}
  data-status={statusOf(app, session)}
>
  {#if app.mount?.kind === "builtin"}
    <!--
      ⭐ 内建 app：界面是**我们自己的组件** —— 不连 server、不需要 agentId、
      也不该出现「连接中」那种状态。加第二种内置 app ⇒ 这里多一支。
    -->
    {#if app.mount.app === "doc-viewer"}
      <DocApp {doc} {agentId} />
    {:else if app.mount.app === "browser-cast"}
      <CastApp {agentId} />
    {/if}
  {:else}
    <!--
      ⚠️ 2026-12-19 起**不画头部条**（原 `rs-head`：badge/图标 + 名字 + serverId）：
      界面整个让给 App —— 它自己就是右栏 tab 的主角（tab 条上已有名字）。
      留着那条只会白白吃掉 24px 高度，还让 MCP app 看着像「嵌在卡片里」。
    -->
    {#if !app.mount}
      <!--
        目录占位：这个 app 还没有对应的 MCP server。
        ⚠️ 别在这里补一段「示例内容」—— 那正是 2026-11-22 删掉的假数据。
      -->
      <p class="rs-needs" data-testid="dock-resident-no-mcp">{t().dock.needsMount}</p>
    {:else if !target}
      <p class="rs-needs" data-testid="dock-resident-no-agent">{t().dock.needsAgent}</p>
    {:else}
      <!--
        ⭐ iframe **从第一帧就存在**（`sync` 要拿它），内容由 host 填。
        状态不是 ready 时它有可能是空的 —— 那时上面盖一层说明，不盖就是一片白。
      -->
      <div class="rs-view">
        <iframe
          bind:this={frame}
          title={appNameOf(app)}
          class="rs-frame"
          class:rs-frame-bordered={framed}
        ></iframe>
      </div>

      <!--
        ⭐ 宿主盖在 iframe 上的状态页（#1627）—— 全屏 loading / 空态 / 错误。
        ⚠️ `ready` 时一个都不画（`phase === null`）：界面归 App。
      -->
      {#if phase}
        <ResidentState
          {phase}
          name={appNameOf(app)}
          badge={app.badge}
          icon={app.icon}
          iconUrl={app.iconUrl}
          tool={target?.tool}
          message={session?.message}
          onHelp={askPartner}
        />
      {/if}
    {/if}
  {/if}
</div>

<style>
  .rs {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .rs-view {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .rs-frame {
    flex: 1;
    min-height: 0;
    width: 100%;
    border: 0;
    background: var(--pane);
  }

  /*
   * ⭐ G10 `_meta.ui.prefersBorder === true`：给 App 一圈 1px 边框 + 那块底（`--pane` 本来就有）。
   * ⚠️ 没声明时不加 —— 宿主对「省略」的选择是「不画」（见 host.ts `wantFrameBorder`）。
   * 写法跟 `.rs-frame` 同级，靠**先后顺序**压住它的 `border: 0`（同特异性）。
   */
  .rs-frame-bordered {
    border: 1px solid var(--border);
  }

  .rs-needs {
    margin: 0;
    padding: var(--sp-3) var(--sp-4) var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }
</style>
