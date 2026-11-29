<script lang="ts">
  /**
   * **已安装** —— 「我装的怎么样、要花多少、要不要关掉几个工具」。
   *
   * ## ⚠️ 这一栏是**真值**，不是宣传材料
   *
   * 发现栏那些是外部 registry 的自述；这里每一条都对应
   * `~/.legion/mcp/*.toml` 里的一个真实配置 + 运行时握手拿到的能力面。
   *
   * ## ⭐ 成本三级显示
   *
   * | 层级 | 显示什么 |
   * |---|---|
   * | 行上 | `≈88.1k tok`，三档着色（只着色，**不做判断**） |
   * | 展开 | 四段堆叠条：工具名 / 描述 / schema / **JSON 结构** |
   * | 每行工具 | 单条成本，配合开关算「关掉能省多少」 |
   * | 顶部 | 全平台启用中的总代价 |
   *
   * ⚠️ **四块不是三块** —— 第四块是总数减三块的差（JSON 结构开销）。
   * 不显出来，人会以为「三块加起来应该等于总数」，然后怀疑数字算错了。
   */
  import { mcpStore } from "../store.svelte";
  import { t } from "$lib/i18n/index.svelte";
  /**
   * ✓ #683：错误条的那个 `⚠️` 换成了 lucide。
   *
   * 字符图标三宗罪（`check-icons.mjs` 头部写的）：
   *  · 深色主题下**跳色**（emoji 自带颜色，不跟 `currentColor`）
   *  · 字号一变**尺寸对不齐**
   *  · 读屏器念成「警告标点」而不是「错误」
   *
   * ⚠️ 必须自己带 `size-*` 类（`[&_svg:not([class*='size-'])]` 那条只管基元里的 svg，
   * 这里没走基元）。跟旁边的 `--fs-caption` 文字对齐。
   */
  import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
  /**
   * ⭐ #858："有调用在飞"那一行的图标。
   *
   * ⚠️ 为什么不用 `loader-circle`（转圈的那个）：转圈 = "正在加载，马上好"，
   * 而这里要表达的是**"还压着"**，可能压很久。用会转的图标就是在断言
   * 一个我们不知道的事（慢 ≠ 坏）。**沙漏不转。**
   */
  import Hourglass from "@lucide/svelte/icons/hourglass";
  /**
   * ✓ #686：三个操作用按钮从「手搓 `.btn` 体系」换成了 shadcn 基元。
   *
   * ## `size="default"` 是量出来的，不是猜的
   *
   * 实测（真浏览器 computed style）：
   *
   * | | 高 | 字号 | 圆角 |
   * |---|---|---|---|
   * | 旧 `.btn` | 32.39px | 14px | 8px |
   * | `size="default"` | 32px | 14px | 10px |
   * | `size="sm"` | 28px | 12.8px | 8px |
   *
   * ⇒ 高度/字号跟旧的一致。圆角 8→10px 是跟全站基元对齐的代价，
   * **没有覆写成 8px** —— 覆写就为了保留一个 2px 差异，等于把基元拉回手搓。
   *
   * ## ⚠️ 背景色会变，这是真的
   *
   * 旧的是实心 `--pane`；shadcn `outline` 是 `dark:bg-input/30`（半透明白）。
   * 不是 bug，是“用了基元”这个决定的代价。
   */
  import { Button } from "$lib/components/ui/button/index.js";
  import AuthBlock from "./AuthBlock.svelte";
  import {
    breakdownPercent,
    costLevel,
    dominantShare,
    formatTokens,
    totalEnabledCost,
    windowShare,
  } from "../model";
  import { breakdown, groupByOwner, serverHeadline } from "../model";
  /**
   * ⭐ **分组头的头像**（#473，2026-11-21 煊：「每个 agent 分组显示 头像 + 名字。
   * 也就是左侧栏联系人的那种」）。
   *
   * ## 为什么不新造
   *
   * 数据链早就存在：`listAgents` → `DiscoveredAgent{id, name, avatar}`。
   * 而 `name` 在 Rust 侧已经是 **nickname 优先**（`fs_profile_store.rs:269`
   * `name: nickname.clone().unwrap_or_else(...)`）—— 所以 `adai` 拿到的是「阿呆」，
   * 不用在这里再拼一次。
   *
   * ⚠️ 头像**没有**就不画真头像，退回首字母（`AgentAvatar` 自己的判据：
   * 「`None` 不编默认头像」）。公共组**没有 agent**，给个非人图标。
   */
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import Globe from "@lucide/svelte/icons/globe";
  import { avatarOf } from "$lib/workbench/model";

  /*
   * ⚠️ 总账算的是**界面上真能看到的那些**（`installedGroups` 已过滤掉内置的）。
   *
   * 用 `installed` 算会把 stopwatch 也算进「全平台总代价」——
   * 而它根本不在这张列表里，数字就对不上了。
   */
  let visible = $derived(mcpStore.installedVisible);
  let total = $derived(totalEnabledCost(visible));
  let share = $derived(dominantShare(visible));
  let win = $derived(windowShare(total));

  /** 成本着色档位 → class（只影响颜色，不是「危险等级」） */
  function lvl(n: number): string {
    return costLevel(n);
  }
</script>

<!-- 总账条 -->
<div class="tally">
  <span>{t().mcp.totalCost}</span>
  <b>{formatTokens(total)}</b>
  {#if share >= 50}
    <span class="dim">{t().mcp.dominantShare(Number(share.toFixed(0)))}</span>
  {/if}
  <span class="sp">{t().mcp.estimatedNote} · {win.toFixed(0)}%</span>
</div>

<!--
  ⚠️⚠️ **错误必须看得见**（2026-11-14 真机教训）。

  第一版这里什么都不显示，而 `installedError` 是唯一的失败出口 ——
  于是「点开关失败」在界面上的完整表现就是：**转一下，什么都没变**。
  那次真因是命令的 State 类型写错，但我找了一整轮才定位，
  因为在界面上它跟「后端慢/没响应」完全分不开。

  ⇒ 判据：**有错就显示错**。宁可变丑，不要变哑。
-->
{#if mcpStore.installedError}
  <div class="errbar" role="alert">
    <b class="errbar-title">
      <TriangleAlert class="size-3.5 shrink-0" aria-hidden="true" />
      {t().mcp.installedErrorTitle}
    </b>
    <span>{mcpStore.installedError}</span>
  </div>
{/if}

<div class="list">
  {#each mcpStore.installedGroups as g (g.owner ?? "__public__")}
    <!--
      ⭐ **owner 分组**（#473 / S3）—— 界面唯一的归属呈现。

      `g.owner` 是「这份配置住在谁的目录里」：`null` = 公共。
      `configPresent: false` 的（stopwatch / demo）已经在 `groupByOwner` 里滤掉了。
    -->
    {@const who = g.owner ? mcpStore.agentOf(g.owner) : null}
    <div class="grp">
      <div class="grp-head">
        <!--
          ⭐ 头像 + 名字（#473）。

          `size={32}` 不是随手写的：`AgentAvatar` 量过 16px 就只剩一团颜色，
          **24px 是下限、32px 才舒服** —— 而这个位置要的是「左侧栏联系人那种」，
          联系人那行本来就是 32。

          `canFollow={false}`：#432 定的「只有选中的聊天头像才跟随鼠标」。

          `who` 可能是 `null`（配置里写着某个 agent，但它已经被删了）——
          那时**显示 id 本身**，不编一个名字。
          ⚠️ 公共组**没有 agent**，不能给它编头像 —— 给 globe 图标。
        -->
        {#if g.owner}
          <AgentAvatar
            avatar={who?.avatar}
            fallback={avatarOf(who?.name ?? g.owner)}
            size={32}
            canFollow={false}
          />
        {:else}
          <span class="grp-ico"><Globe class="size-4" aria-hidden="true" /></span>
        {/if}
        <span class="grp-name">{who?.name ?? g.owner ?? t().mcp.publicGroup}</span>
        <span class="grp-cnt">{t().mcp.serverCount(g.servers.length)}</span>
        <span class="grp-path">
          {g.owner ? t().mcp.agentPath(g.owner) : t().mcp.publicPath}
        </span>
        <span class="grp-line"></span>
      </div>

      {#each g.servers as s (s.id)}
        {@const open = mcpStore.expandedId === s.id}
        {@const bd = s.cost ? breakdown(s.cost) : null}
        <!--
          ⭐ `serverHeadline()` 回答「这一行该说哪句话」（#1058 阶段 0.6）。

          ## 为什么不能在这里写 `{#if s.enabled}` + `toolCount(s.tools.length)`

          那正是原来那个 bug：`tools.length === 0` 有两个答案
          （「它真没工具」/「`tools/list` 回 401 要登录」），这一行只会说
          「0 个工具」。而那种 server 在浏览器里**点不到** ⇒ 文本分支放在
          组件里就永远验不了。逻辑在 `model.ts`，有单测。
        -->
        {@const hd = serverHeadline(s)}
    <div class="srv" class:open class:off={!s.enabled}>
      <!--
        ⚠️ **开关不能放在 `.row` 那个 button 里面** —— `<button>` 里嵌 `<button>`
        是非法 HTML，浏览器会把它挪出去（行为诡异且不报错）。
        所以这层 `.head` 是 flex：左边是可点展开的整行，右边是开关。
      -->
      <div class="head">
        <button class="row" onclick={() => mcpStore.toggleExpanded(s.id)}>
          <span class="nm">
            {s.name}
            <span
              class="dot"
              class:off={!s.enabled}
              class:attn={hd.kind === "needsAuth" || hd.kind === "unavailable"}
            ></span>
            {#if hd.kind === "disabled"}
              <span class="cnt">{t().mcp.disabled}</span>
            {:else if hd.kind === "stopped"}
              <span class="cnt">{t().mcp.headlineStopped}</span>
            {:else if hd.kind === "failed"}
              <span class="cnt">{t().mcp.headlineFailed}</span>
            {:else if hd.kind === "needsAuth"}
              <!--
                ⚠️ 这一行就是 #1058 的验收点：之前它是「0 个工具」。
                `title` 里放入口 —— 展开后还有一行完整的原因（见下面 `.body`）。
              -->
              <span class="cnt attn" title={hd.loginEntry ?? ""}>{t().mcp.needsAuthBadge}</span>
            {:else if hd.kind === "unavailable"}
              <span class="cnt attn" title={hd.reason ?? ""}>{t().mcp.headlineUnavailable}</span>
            {:else}
              <span class="cnt">{t().mcp.toolCount(hd.count)}</span>
              {#if hd.suspicious}
                <!--
                  「它说自己有工具，却一个都没给」—— **说可疑，不说错**。
                  可能是它自己 bug，也可能是我们没读懂它的响应；
                  用户看到这句该去查，不该被断言“坏了”。
                -->
                <span class="cnt attn">{t().mcp.headlineSuspicious}</span>
              {/if}
            {/if}
          </span>

          {#if s.cost}
            <span class="cost {lvl(s.cost.toolsTokensEst)}">
              {formatTokens(s.cost.toolsTokensEst)}<span class="u"> tok</span>
            </span>
          {:else}
            <!-- ⚠️ 停用时是 `—` 不是 `0`：`0` 和「不知道」是两件事 -->
            <span class="cost">—</span>
          {/if}

          <svg class="chev" viewBox="0 0 24 24" aria-hidden="true">
            <path d="m9 6 6 6-6 6" />
          </svg>
        </button>

        <!--
          ⭐ **人的开关**（#473 / S2）。

          关掉 = 软删除：不拉起、agent 挂不上、连带把 attach 摘掉。
          配置文件**留着**（重启后还看得见它「被关着」）。

          ⚠️ 切换中禁用（`togglingId`）—— 后端是四步，连点会打架。
        -->
        <button
          class="sw"
          class:on={s.enabled}
          class:busy={mcpStore.togglingId === s.id}
          role="switch"
          aria-checked={s.enabled}
          aria-label={s.name}
          disabled={mcpStore.togglingId === s.id}
          onclick={() => mcpStore.setEnabled(s.id, !s.enabled)}
        >
          <span class="knob"></span>
        </button>
      </div>

      <div class="endpoint">{s.endpoint}</div>

      <!--
        ⭐⭐ **有调用在飞**（#858）。

        ## 为什么这一行必须存在

        卡住时 `status` 照样 `ready`、`tools` 照样有数 —— 界面一片绿，
        而 agent 那边早就调不动了。降级 ≠ 修好：以前只能靠人记住
        "我刚刚叫它干活了"，现在这一行把事实摆出来。

        ## ⚠️⚠️ 三件不能做错的事

        1. **不写"卡住了"、不改 `status`** —— 慢 ≠ 坏（#832：同一个调用
           7.8s / 50s，跨两个数量级）。这里只有事实，判断留给看的人。
        2. **不加 `role="status"`** —— 它带 `aria-live`，而这个数字
           **每秒都在变**，读屏器会一秒念一句。那不是无障碍，是噪音。
        3. **必须真的每秒变** —— `oldestMs` 是后端读时现算的（见
           `McpPanel.svelte` 里那个轮询）。不刷的话这行就是个冻住的
           假数字，比不报更糟：人会以为"这么久都没涨，应该没事"。
      -->
      {#if s.inFlight}
        <div class="inflight">
          <Hourglass class="size-3 shrink-0" aria-hidden="true" />
          <span
            >{t().mcp.inFlight(
              s.inFlight.calls,
              Math.floor(s.inFlight.oldestMs / 1000),
            )}</span
          >
        </div>
      {/if}

      {#if open}
        <div class="body">
          <!--
            ⭐⭐ **授权那一块放在所有分支之外**（#1058 阶段 3a-2）。

            ## ⚠️ 为什么不能放进 `hd.kind === "needsAuth"` 那个分支

            授权成功后 `capability.needsAuth` 会变成 `false`（重连之后工具出来了），
            `hd.kind` 就从 `needsAuth` 变成 `tools` —— 那一块**当场消失**，
            用户想点「断开」都找不到入口。

            它自己用 `canConnect() || auth !== idle` 判断要不要出现，
            所以放在这里不会对无关的 server 冒出按钮。
          -->
          <AuthBlock server={s} />

          {#if s.cost && bd}
            {@const p = breakdownPercent(bd)}
            <div class="bd">
              <div class="bd-lbl">
                <span>{t().mcp.serverCost}</span>
                <b>{formatTokens(s.cost.toolsTokensEst)}</b>
              </div>
              <div class="bar">
                <i class="b-name" style="width:{p.name}%"></i>
                <i class="b-desc" style="width:{p.description}%"></i>
                <i class="b-schema" style="width:{p.schema}%"></i>
                <i class="b-json" style="width:{p.jsonOverhead}%"></i>
              </div>
              <div class="legend">
                <span><em class="b-name"></em>name {formatTokens(bd.name)}</span>
                <span><em class="b-desc"></em>desc {formatTokens(bd.description)}</span>
                <span><em class="b-schema"></em>schema {formatTokens(bd.schema)}</span>
                <span><em class="b-json"></em>json {formatTokens(bd.jsonOverhead)}</span>
              </div>
            </div>
          {:else if hd.kind === "needsAuth"}
            <!--
              ⚠️ 这里**不能**落到下面那句 `disabledNote`（「不占任何 context，也没有
              成本可算」）—— 对一个要登录的 server，那句话是**全错的**：
              它占不占 context、要花多少，我们**根本不知道**。
            -->
            <p class="off-note attn">{t().mcp.needsAuthNote(hd.loginEntry ?? "—")}</p>
          {:else if hd.kind === "unavailable"}
            <p class="off-note attn">{t().mcp.unavailableNote(hd.reason ?? "—")}</p>
          {:else}
            <p class="off-note">
              {t().mcp.disabledNote}
            </p>
          {/if}

          <!--
            ⭐ **不截断，改成内部滚动**（#473，2026-11-21 煊：「工具列表没法滚动，
            只显示头几个工具」）。

            ## 以前是什么样

            `perTool.slice(0, 5)` + 一句「… 其余 N 个工具」的纯 `<div>`：
            列表硬截断，那句提示**点不动**（没绑任何东西）。

            ## 为什么这是要命的

            `t2.gitea` 实测 55 个工具、其余 gitea 13 个 —— 只露 5 条，
            剩下一大半的成本藏在「其余 45 个」后面点不开。
            **截断在这里不是省略，是误导**：人会以为没看见的那些不花钱。

            ## 为什么给 max-height 而不是撑开

            展开一张卡不该把下面所有卡顶出屏幕 —— 滚动归内层，
            面板本身的 `.cbody` 已经能滚（外层高度已在 sidebar-provider 修好）。
          -->
          {#if s.cost}
            <div class="tools">
              {#each s.cost.perTool as t2 (t2.name)}
                <div class="tool">
                  <span class="t-main">
                    <span class="t-nm">{t2.name}</span>
                    <span class="t-chars">
                      {t().mcp.toolChars(t2.descriptionChars, t2.schemaChars)}
                    </span>
                  </span>
                  <span class="t-cost">
                    {formatTokens(
                      t2.nameTokensEst + t2.descriptionTokensEst + t2.schemaTokensEst,
                    )}
                  </span>
                </div>
              {/each}
            </div>

            <!--
              工具级过滤（平台域 `ToolFilter.exclude`）**本版没有 UI 入口，已搁置**
              （owner 2026-11-27 拍板：将来做成 UI 开关，不让用户手写 toml）。

              ⚠️ 这里曾教用户「在 toml 里加一行 `exclude = [...]`」。删掉不是因为它描述的技术
              不对（core 真过滤、有单测），而是**照做的人拿不到答案**：`list` 反映的是原始工具
              面、不是过滤后的面（实测 exclude=["get_me"] 时 list 说 48、attach 说 47）——
              挡掉了什么，对外没有任何字段说；`mount()` 里也没有命中计数，所以 pattern 写错就是
              个空操作、不会报也不会提醒。教一条使用者自己无法验证的操作，比不给入口更坏。

              机制事实留档：`exclude` 是平台域（对所有 agent 生效、持久），在 `mount()` 里过滤；
              与 attach 的 `include`（agent 域、内存态、带 TTL）是两层，别混。
            -->
          {/if}

          <!--
            ⚠️⚠️ **这三个还没做**（#798 阶段 0 止血）。

            在此之前它们是**完全可点的样子**（hover、光标、边框都在），
            点了什么也不发生：
            · ~~`设置` 的 onclick 设 `settingsTarget`，而全仓没有组件渲染它~~
              （2026-11-21 已修：`openEdit` → 安装对话框的编辑态）
            · `删除` 干脆没有 onclick

            ## 原来这里还有第三个：「查看原始 schema」—— 已删，不是延后

            2026-11-21 煊定的：**没有用户会去看那个东西。**
            真要查配置，直接打开上面那行路径下的 toml 比点按钮快。

            ⇒ 它不是「还没做」，是**不该有**。留着当死控件或做出来都是错的。

            现在一律 `disabled`。判据（#798）：**界面上不再有任何
            「看着能点、点了没事」的元素** —— 而不是加个 `title` 去赌用户会悬停。

            阶段 3 会把它们接上：设置复用安装表单（编辑态）、
            schema 要新开一个读 toml 的 IPC、删除要 core 的 uninstall + 删文件。
          -->
          <div class="acts">
            <!--
              ⭐ 「设置」现在**真的能用**（#798）—— 打开的是安装对话框的编辑态。
              它只改这一份配置的内容（名字 / 地址或命令 / env），不改归属（见对话框注释）。
            -->
            <Button
              variant="outline"
              size="default"
              data-testid="mcp-acts-settings"
              onclick={() => mcpStore.openEdit(s)}
            >
              {t().mcp.settings}
            </Button>
            <!--
              ⚠️ `ml-auto` + `text-destructive` 是**必须显式带**的。

              旧 `.btn.ghost.danger` 里那两条不是“样式”：
              · `margin-left: auto` 把「移除」推到最右（布局）
              · `color: var(--danger)` 是语义色
              不带的话三个按钮全挤左边，而且“移除”看着跟“查看 Schema”一样。
            -->
            <Button
              variant="ghost"
              size="default"
              class="ml-auto text-destructive"
              data-testid="mcp-acts-remove"
              onclick={() => mcpStore.askRemove(s)}
            >
              {t().mcp.removeServer}
            </Button>
          </div>

        </div>
      {/if}
      </div>
      {/each}
    </div>
  {/each}
</div>

<style>
  /* ── 总账条 ── */
  .tally {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    flex-wrap: wrap;
    padding: var(--sp-2) var(--sp-3);
    margin-bottom: var(--sp-3);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .tally b {
    color: var(--text-1);
    font-family: var(--font-mono);
    font-size: var(--fs-body);
  }

  .tally .dim {
    color: var(--text-4);
  }

  .tally .sp {
    margin-left: auto;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ── server 行 ── */
  .list {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
  }

  /* 错误条：红底、可换行、不挤压列表 */
  .errbar {
    display: flex;
    flex-direction: column;
    /* 标题和正文之间 —— 字形微调，不是布局间距 ⇒ 走发丝刻度（#683） */
    gap: var(--sp-hair);
    padding: var(--sp-2) var(--sp-3);
    margin-bottom: var(--sp-3);
    border: 1px solid var(--danger-line);
    border-radius: var(--r-sm);
    background: var(--danger-bg);
    font-size: var(--fs-meta);
    color: var(--text-2);
    line-height: 1.6;
  }

  .errbar b {
    color: var(--danger);
  }

  /* #683：`⚠️` 换成 lucide 后要自己管对齐（不再靠 emoji 的基线） */
  .errbar-title {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
  }

  /* ── owner 分组 ──
     ⚠️ 路径用 --text-4 不是 --text-5：后者在这个底色上几乎看不见
        （设计稿上踩过一次，别再来一次）。 */
  .grp {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }

  .grp-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    /* 文字左缘对下面列表的内缩 —— 字形驱动，不是布局间距（#683） */
    padding: 0 var(--sp-hair);
  }

  .grp-name {
    font-size: var(--fs-meta);
    font-weight: 600;
    color: var(--text-2);
  }

  /**
   * 公共组的图标 —— **它没有 agent**，所以不能给头像。
   *
   * ⚠️ `width: 32px` 跟 `AgentAvatar` 同一个边长，不是为了好看：
   * 两组并列时**名字必须左对齐**，否则公共组比 agent 组往左缩 32px，
   * 看起来像两个不同层级的标题。
   */
  .grp-ico {
    flex: none;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    color: var(--text-4);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: 999px;
  }

  .grp-cnt {
    font-size: var(--fs-label);
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }

  .grp-path {
    font-family: var(--font-mono, ui-monospace);
    font-size: var(--fs-label);
    color: var(--text-4);
    /*
     * ⚠️ 这个内边距**故意不走 --sp 刻度**（#683 判断过）。
     *
     * 它包的是一个 **monospace 路径 chip**：1px 是「不让背景贴住字形」的垂直余量，
     * 6px 是「字形左右呼吸」——两边都是**按字形高度算的**，不是布局节奏。
     *
     * 拉到刻度上会变：1px → 4px 让 chip 胖一倍；6px 无档可选（4 太紧、8 太松）。
     * 加 `--sp-px: 1px` 那种刻度是过度抽象 —— 只有这一个地方用。
     * `--sp-hair`(2px) 也帮不了：1px 不是 2px。
     */
    /* spacing-exempt: chip 内边距按字形高度定，不跟布局刻度走 */
    padding: 1px 6px;
    border-radius: var(--r-xs, 4px);
    background: var(--sunken);
  }

  .grp-line {
    flex: 1;
    height: 1px;
    min-width: 20px;
    background: var(--border);
  }

  .srv {
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--sunken);
    overflow: hidden;
  }

  .srv.open {
    border-color: var(--border-hi);
  }

  /* ⚠️ 停用整个条目压暗 —— 状态要「看得出来」，不能只靠一个小圆点 */
  /* 关掉的行压暗，但**别压太狠** —— 0.62 时「已停用」自己也灰得看不清了。
     0.72 够区分「它没在跑」，又不影响读它是什么。 */
  .srv.off {
    opacity: 0.72;
  }

  /* 行 = 「展开区」+「开关」两层 flex —— 开关不能塞进 button 里 */
  .head {
    display: flex;
    align-items: center;
  }

  .row {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    background: transparent;
    border: 0;
    color: inherit;
    font: inherit;
    cursor: pointer;
    text-align: left;
  }

  /* ── 开关（人的开关：这台机器跑不跑） ──
     ⚠️ 尺寸走 --sp 刻度，跟其他控件一个节奏 */
  .sw {
    flex: none;
    width: 30px;
    height: 17px;
    /* 左边跟 chevron 留一点呼吸，右边跟卡片边缘对齐 */
    margin-left: var(--sp-1, 4px);
    margin-right: var(--sp-3);
    padding: 0;
    border: 0;
    border-radius: 999px;
    background: var(--border-strong);
    cursor: pointer;
    position: relative;
    transition: background 0.14s;
  }

  .sw .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 13px;
    height: 13px;
    border-radius: 50%;
    background: var(--pane-2);
    box-shadow: var(--shadow-knob);
    transition: transform 0.14s;
  }

  .sw.on {
    background: var(--ok);
  }

  .sw.on .knob {
    transform: translateX(13px);
  }

  /* 切换中：禁用 + 半透明（后端四步，别让人连点） */
  .sw.busy {
    opacity: 0.5;
    cursor: wait;
  }

  .sw:focus-visible {
    outline: 2px solid var(--primary);
    outline-offset: 2px;
  }

  .row:hover {
    background: var(--accent);
  }

  .nm {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    min-width: 0;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
    flex: none;
  }

  .dot.off {
    background: var(--text-4);
  }

  /*
   * 「要登录 / 取不到」的点：用 accent 而不是 danger。
   *
   * 要登录不是错误（server 就是在正常工作），取不到也未必是坏（可能超时）。
   * 红点会让人以为坏了而后台一切正常 —— 那是另一种谎。
   */
  .dot.attn {
    background: var(--primary);
  }

  .cnt {
    font-size: var(--fs-meta);
    color: var(--text-4);
    font-weight: normal;
  }

  .cnt.attn {
    color: var(--primary);
  }

  .bdg {
    font-size: var(--fs-meta);
    color: var(--text-4);
    border: 1px solid var(--border);
    padding: 0 var(--sp-1);
    border-radius: 4px;
    font-weight: normal;
  }

  .cost {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-3);
    white-space: nowrap;
  }

  /* 三档着色 —— **只着色，不做判断**（#340：不写「超过 X 就警告」） */
  .cost.mid {
    color: var(--primary);
  }

  .cost.high {
    color: var(--danger);
  }

  .cost .u {
    font-size: var(--fs-meta);
    opacity: 0.7;
  }

  .chev {
    width: 13px;
    height: 13px;
    flex: none;
    stroke: var(--text-4);
    stroke-width: 2;
    fill: none;
    transition: 0.16s;
  }

  .srv.open .chev {
    transform: rotate(90deg);
    stroke: var(--text-2);
  }

  .endpoint {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
    padding: 0 var(--sp-3) var(--sp-2) var(--sp-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /**
   * ⭐ 「有调用在飞」（#858）。
   *
   * ⚠️ `tabular-nums` 不是装饰：这个数字**每秒变一次**，比例数字会让
   * 整行宽度跟着跳，看着像界面在抖。等宽数字才稳。
   *
   * ⚠️ 颜色用 `--primary`（强调）而**不是** `--danger` —— 在飞 ≠ 出错。
   * 用红色就是在替用户下判断，而那正是 #832 证明过会错的事。
   */
  .inflight {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 0 var(--sp-3) var(--sp-2) var(--sp-3);
    font-size: var(--fs-meta);
    color: var(--primary);
    font-variant-numeric: tabular-nums;
  }

  /* ── 展开区 ── */
  .body {
    border-top: 1px solid var(--border-soft);
    padding: var(--sp-3) var(--sp-3) var(--sp-3);
  }

  .bd {
    margin-bottom: var(--sp-3);
  }

  .bd-lbl {
    display: flex;
    align-items: baseline;
    gap: var(--sp-2);
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-bottom: var(--sp-1);
  }

  .bd-lbl b {
    color: var(--text-1);
    font-family: var(--font-mono);
  }

  .bar {
    display: flex;
    height: 7px;
    border-radius: 4px;
    overflow: hidden;
    background: var(--border);
  }

  .bar i {
    display: block;
    height: 100%;
  }

  .b-name {
    background: var(--chart-name);
  }

  .b-desc {
    background: var(--chart-desc);
  }

  .b-schema {
    background: var(--chart-schema);
  }

  .b-json {
    background: var(--chart-json);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-3);
    margin-top: var(--sp-1);
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .legend span {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
  }

  .legend em {
    width: 7px;
    height: 7px;
    border-radius: 2px;
  }

  /* ── 工具行 ── */
  .tool {
    display: flex;
    align-items: flex-start;
    gap: var(--sp-2);
    padding: var(--sp-2) 0;
    border-top: 1px solid var(--border-soft);
  }

  .t-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .t-nm {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-2);
  }

  .t-chars {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .t-cost {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
    flex: none;
    padding-top: var(--sp-1);
  }

  /**
   * 工具列表的内部滚动区。
   *
   * `max-height: 16rem` —— 一次能看到 8~10 行，够判断「哪个贵」。
   * `t2.gitea` 55 条全铺开会把下面所有 card 顶出屏幕。
   * `overscroll-behavior: contain`：滚到底不要把滚动传给外层面板
   * （否则在小卡片里滚一下，整个列表跟着飞）。
   */
  .tools {
    max-height: 16rem;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .off-note {
    font-size: var(--fs-meta);
    color: var(--text-3);
    line-height: 1.7;
  }

  .off-note.attn {
    color: var(--primary);
  }

  .acts {
    display: flex;
    gap: var(--sp-2);
    margin-top: var(--sp-3);
    padding-top: var(--sp-2);
    border-top: 1px solid var(--border-soft);
  }

  /*
   * ✓ #686：`.btn` / `.btn.ghost` / `.btn.ghost.danger` 全部删了。
   *
   * 它们已被 shadcn `Button` 取代（`variant="outline"/"ghost"` + `size="default"`）。
   * 旧样式里的那两条“非样式”已经搬到模板的属性上了：
   * · `margin-left: auto` ⇒ `class="ml-auto"`
   * · `color: var(--danger)` ⇒ `class="text-destructive"`
   *
   * ⚠️ **删之前 grep 过全仓**：`.btn` 是 scoped 样式，只在本文使用。
   */
</style>
