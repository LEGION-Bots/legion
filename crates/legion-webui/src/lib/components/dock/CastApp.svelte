<script lang="ts">
  /**
   * ⭐ **投屏 app** —— 右栏第二个内建住户（Phase2）+ 导航 toolbar（Phase3 · B）。
   *
   * ## 它是什么
   *
   * 「把当前伙伴的浏览器画面，作为一串 MJPEG 帧挂到 `<img src>` 上」，
   * 并在上面给一条**只能导航**的 toolbar（后退 / 前进 / 刷新 / 地址栏）。
   * 它**只是呈现口 + 控制面外壳，不拥有浏览器实例**（spec §0 硬语义 1）：
   *
   * | 它做 | 它不做 |
   * |---|---|
   * | 按 agentId 调 `cast_start` 拿 MJPEG URL | 建/关浏览器、动 profile |
   * | 把 URL 喂给 `<img>` | 解帧、解码、碰帧字节（浏览器自己干） |
   * | 关 tab 时 `cast_close` 停帧泵 | 关 agent 的浏览器会话 |
   * | toolbar 调 `cast_nav` 导航 | 接管控制权 / 仲裁 / 状态机（spec §0.1） |
   * | 量容器尺寸调 `cast_fit` 对齐窗口（E） | 开 emulation 造假视口（阿呆 #1436） |
   *
   * ## ⚠️ toolbar 不是「接管」，是「同一个浏览器的另有一个人能用」
   *
   * 用它的场景是**错峰**的：agent 停了、或者要扫码登录、或者 dogfood 自己刚做的页面。
   * 所以这里没有 enable/disable、没有「谁在控制」提示 —— 那套的前提（并发抢同一个
   * 会话）在我们这里不存在（spec §2.0 第四条硬语义）。
   *
   * ## 生命周期（spec §3.3，viewer↔session 1:1）
   *
   * - `$effect` 跟踪 `agentId`：**切 agent → 旧 session close、新 session start**。
   * - 组件卸载（关 tab / 收起右栏重挂）→ cleanup 里 `close` 停帧泵。
   * - ⚠️ **切聊天不破坏宿主浏览器会话** —— close 只停帧流，不动浏览器/profile。
   *
   * ## 地址栏：打开投屏后回填浏览器当前地址（2026-12-11 煊报不一致后补）
   *
   * `castStart` 只给 MJPEG URL，但浏览器当前地址其实存在（`document_url()` 读
   * `location.href` 即得）。以前地址栏只显示导航返回值 ⇒ 页面明明加载了、地址栏
   * 却空着，是真不一致。现在 start 成功后调 `castNav {cmd:"current"}` 回填一次。
   * 读不到（浏览器刚起/页面没报 href）就保持空，不猜地址。
   *
   * ⚠️ 这跟「navigation 返回值填地址栏」并存：回填是开场那一下，导航命令会在
   * 之后持续更新。两者都是页面自己报的地址（可信），不是我们拼的。
   *
   * ## ⚠️ $effect 不读它写的 $state（同 runtimes.svelte.ts 文件头）
   *
   * `store.start/close` 写 store 内部 `$state`；本 effect 的依赖面**只有 `agentId`**，
   * 渲染用的 `state` 走 `$derived`（模板读），不在 effect 里读 ⇒ 不成环。
   * ⚠️ 2026-12-09 真机踩坑：光"不在 effect 里裸读 store.get"**不够** ——
   *   `store.start()` 是同步调用，它 await 之前的 `byAgent = { ...byAgent, ... }`
   *   展开**读**了 `$state`，effect 照样追踪到 byAgent ⇒ 写它触发自己重跑 ⇒
   *   `effect_update_depth_exceeded`，右栏卡在 starting。修法：调用必须用
   *   `untrack` 包住（同 App.svelte:726），把间接读取也挡在依赖面之外。
   * SSR（`svelte/server` 的 render）里 effect 不跑 ⇒ `state` 是 idle ⇒ 显示空态，不崩。
   */
  import { untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import { getCastStore } from "$lib/workbench/cast-store.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { ArrowLeft, ArrowRight, RotateCw } from "@lucide/svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import type { CommandArgs } from "$lib/ipc/types";
  import { contentRect, normalizedPoint, wheelPixels, keyEvent } from "./cast-input";

  interface Props {
    /** 当前会话的 agentId（`null` = 还没选中会话） */
    agentId: string | null;
  }

  let { agentId }: Props = $props();

  const store = getCastStore();

  /** 渲染用的状态 —— `$derived`，模板读；effect 不碰它（防成环）。 */
  // ⚠️ **不能叫 `state`**：Svelte 5 里 `$state` 既是 rune，又是「订阅名为 state 的 store」的旧语法。
  // 局部有 `state` 变量时，svelte-check 会把 `$state(...)` 按 store 订阅解释
  // ⇒ 报「Cannot use 'state' as a store」。改名即解（2026-12-11 typecheck 踩到）。
  const castState = $derived(agentId ? store.get(agentId) : null);

  /** 地址栏的值。只由**导航返回值**填 —— 见文件头「地址栏初始是空的」。 */
  let address = $state("");
  /** 有导航命令在飞（按钮压住，防连点堆命令）。 */
  let navBusy = $state(false);
  /** 上一条导航的失败原话（含底层 CDP 信息，不吞）。 */
  let navError = $state("");

  $effect(() => {
    const id = agentId;
    if (!id) return;
    // 切 agent ⇒ 地址栏/错误属于上一路，清掉
    address = "";
    navError = "";
    // ⚠️ 必须 untrack：start() 同步段展开读 byAgent，不挡就会让本 effect
    //    依赖 byAgent，写它触发自己重跑 → effect_update_depth_exceeded（真机卡 starting）。
    untrack(() =>
      void store.start(id).then((state) => {
        // 回填当前地址：只在真的 ready 之后读；切走了（cleanup 跑过）就不写旧地址。
        if (state.status === "ready" && agentId === id) void syncAddress(id);
      }),
    );
    // cleanup：这个 agent 的 viewer 关了 / 切走了 ⇒ 停帧泵（不动浏览器）
    return () => {
      untrack(() => void store.close(id));
    };
  });

  /**
   * 打开投屏后回填浏览器当前地址。只读不导航（castNav current）。
   * 读不到就保持空——不猜地址，也不弹红字（这是后台回填，不是用户点了导航）。
   */
  async function syncAddress(id: string) {
    try {
      const url = await ipc.call("castNav", { agent: id, cmd: "current" });
      // 回填可能被切 agent / 关 tab 打断：只在仍是这一路时写。
      if (url && agentId === id) address = url;
    } catch {
      // 静默：页面还没报 href / 浏览器刚起。地址栏留空是诚实表示。
    }
  }

  /** 地址栏里的地址是不是能在系统浏览器打开的 http(s) 链接。 */
  function isOpenableUrl(raw: string): boolean {
    return /^https?:\/\//i.test(raw.trim());
  }

  /** 用系统默认浏览器打开地址栏当前地址。 */
  async function openExternal() {
    const url = address.trim();
    if (!isOpenableUrl(url) || navBusy) return;
    try {
      await ipc.call("openWithDefault", { path: url });
    } catch (e) {
      // 打开失败要说原话——用户点了按钮没反应最难查。
      navError = `${t().dock.castNav.failed}：${e instanceof Error ? e.message : String(e)}`;
    }
  }

  /** 发一条导航命令。`url` 只有 navigate 用。 */
  async function navigate(cmd: "back" | "forward" | "reload" | "navigate", url?: string) {
    if (!agentId || navBusy) return;
    navBusy = true;
    navError = "";
    try {
      const finalUrl = await ipc.call("castNav", { agent: agentId, cmd, url });
      // 页面自己报的地址（重定向后的）—— 只有它值得显示
      if (finalUrl) address = finalUrl;
    } catch (e) {
      // 失败要说人话 + 原话：底层是「没开浏览器」「多 tab 无法判定」还是「超时」，
      // 用户看这条决定下一步，包装成「导航失败」一句话等于没说。
      navError = `${t().dock.castNav.failed}：${e instanceof Error ? e.message : String(e)}`;
    } finally {
      navBusy = false;
    }
  }

  /** 地址栏回车 = navigate。 */
  function submitAddress(e: SubmitEvent) {
    e.preventDefault();
    const raw = address.trim();
    if (!raw) return;
    void navigate("navigate", raw);
  }

  // ─── C 阶段：输入回传 ─────────────────────────────────────────────────────
  //
  // 用户在投屏面板点/滚/打字 → 送进 agent 浏览器，帮它处理搞不定的操作
  // （扫码/验证码/点不准的元素）。错峰低频，不做 hover 跟随、不做控制门/仲裁。
  //
  // ⚠️ 坐标只传归一化 (nx,ny) ∈ [0,1]：img 用 object-fit:contain，帧在盒子里
  //    居中、四周可能有黑边；必须按「内容矩形」换算，落在黑边的点击直接丢弃。
  //    Rust 侧读真实 innerWidth/Height 再乘回 CDP 坐标（不信任前端过时尺寸）。

  /** img 元素本体（input 事件绑在它上面）。 */
  let frameEl: HTMLImageElement | undefined = $state();

  /** 从 img 元素算当前帧的 contain 内容矩形，供事件换算用。 */
  function rectOf(img: HTMLImageElement) {
    const box = img.getBoundingClientRect();
    return contentRect(box.width, box.height, img.naturalWidth, img.naturalHeight);
  }

  type CastInputEvent = CommandArgs<"castInput">["event"];

  /** 发一条输入命令。失败要说原话（跟导航错误同一出口），不静默。 */
  async function sendInput(event: CastInputEvent) {
    if (!agentId) return;
    try {
      await ipc.call("castInput", { agent: agentId, event });
    } catch (e) {
      navError = `${t().dock.castNav.failed}：${e instanceof Error ? e.message : String(e)}`;
    }
  }

  function onFrameClick(e: MouseEvent) {
    const img = frameEl;
    if (!img) return;
    const box = img.getBoundingClientRect();
    const pt = normalizedPoint(rectOf(img), e.clientX - box.left, e.clientY - box.top);
    if (!pt) return;
    const button = e.button === 2 ? "right" : e.button === 1 ? "middle" : "left";
    void sendInput({
      kind: "click",
      nx: pt.nx,
      ny: pt.ny,
      button,
      clickCount: e.detail || 1,
    });
  }

  function onFrameWheel(e: WheelEvent) {
    // 阻止右栏跟着滚 —— 滚轮要送给投屏里的页面。
    e.preventDefault();
    const img = frameEl;
    if (!img) return;
    const box = img.getBoundingClientRect();
    const pt = normalizedPoint(rectOf(img), e.clientX - box.left, e.clientY - box.top);
    if (!pt) return;
    const { deltaX, deltaY } = wheelPixels(e.deltaX, e.deltaY, e.deltaMode, window.innerHeight);
    void sendInput({ kind: "wheel", nx: pt.nx, ny: pt.ny, deltaX, deltaY });
  }

  function onFrameKeydown(e: KeyboardEvent) {
    const ev = keyEvent(e.key, {
      ctrlKey: e.ctrlKey,
      metaKey: e.metaKey,
      altKey: e.altKey,
    });
    if (!ev) return;
    // 这些键在面板里有默认行为（Tab 移动焦点 / Enter 提交 / 方向键滚动），要挡掉。
    if (ev.kind === "key") e.preventDefault();
    void sendInput(ev);
  }

  /** 投屏容器 —— 量它的 CSS 尺寸交给 Rust 算浏览器窗口尺寸（E 阶段视口跟随）。 */
  let viewEl: HTMLDivElement | undefined = $state();

  /**
   * 拖动右栏时**不要**每帧都发命令：停手 300ms 再对齐一次。
   *
   * 一次 fit = 建一条 CDP 连接 + 设窗口 + 等 250ms 读回来校验，跟不动鼠标拖动。
   * spec §2.5「高频 setWindowBounds 的节流行为」那条仍**未验** —— 所以这里先按
   * 「停止拖动后对齐」做，不做「跟手」。代价：拖动过程中画面会短暂错位（能接受：
   * 反正拖动时人也不在看内容）。
   */
  const FIT_DEBOUNCE_MS = 300;

  /**
   * 容器尺寸变了 ⇒ 把面板尺寸告诉 Rust，让浏览器窗口跟着变。
   *
   * ⚠️ **失败只 warn，不糊红字**：对齐失败是**退化**（画面还在、只是留黑边），
   * 不是功能故障。把它画成红字会让人以为投屏坏了 —— 但它跟 `cast_nav` 的失败
   * 不是一回事（那个是用户点了按钮、必须说清楚）。但也不能不声不响：
   * `console.warn` 留痕，否则「为什么一直有黑边」变成查不出来的悬案。
   */
  $effect(() => {
    const el = viewEl;
    const id = agentId;
    // 只有投屏**真的出画面了**才对齐：空态没有容器尺寸可量，也不该去动 agent 的浏览器。
    if (!el || !id || castState?.status !== "ready") return;

    let timer: ReturnType<typeof setTimeout> | undefined;
    const fitNow = () => {
      const rect = el.getBoundingClientRect();
      const panelW = Math.round(rect.width);
      const panelH = Math.round(rect.height);
      // 面板还没布局（右栏刚展开 / 在动画里）⇒ 尺寸是 0，不猜一个值去改窗口。
      if (panelW < 1 || panelH < 1) return;
      untrack(() => {
        void ipc
          .call("castFit", {
            agent: id,
            panelW,
            panelH,
            // ⚠️ 屏幕尺寸必须由这里给：无头 Chrome 页面里的 screen 是虚拟 800×600。
            screenW: Math.round(window.screen.availWidth),
            screenH: Math.round(window.screen.availHeight),
          })
          .then((res) => {
            // 改过窗口 ⇒ Rust 已重建一路新投屏（旧 screencast 被 setWindowBounds
            // 静默冻死，不重建画面就定格）。换 src 才接得上新流。
            // 没改窗口（changed=false）⇒ castUrl 为空，一个字不动，画面不闪。
            // ⚠️ 先收窄成局部常量：在闭包里读 `res.castUrl` 会回到 `string | null`。
            const nextSrc = res?.castUrl;
            if (nextSrc) untrack(() => store.retarget(id, nextSrc));
          })
          .catch((e) => {
            console.warn("[cast] 视口对齐失败（画面会留黑边）：", e);
          });
      });
    };

    const ro = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = setTimeout(fitNow, FIT_DEBOUNCE_MS);
    });
    ro.observe(el);
    // 首帧立刻对齐一次：RO 第一次回调要等布局，别让人先看到一条横带。
    timer = setTimeout(fitNow, 0);

    return () => {
      clearTimeout(timer);
      ro.disconnect();
    };
  });
</script>

<div
  class="cast"
  data-testid="dock-cast"
  data-app="browser-cast"
  data-status={castState?.status ?? "no-agent"}
>
  {#if !agentId}
    <p class="cast-hint" data-testid="dock-cast-no-agent">{t().dock.needsAgent}</p>
  {:else if castState?.status === "ready" && castState.castUrl}
    <!--
      ⭐ toolbar 只做导航（spec §5 B）—— 点击/键盘那层是 C 阶段，还没接。
      ⚠️ 按钮 title 承载无障碍名称：图标本身读不出来。
    -->
    <div class="cast-bar" data-testid="dock-cast-bar">
      <Button
        size="icon-sm"
        variant="ghost"
        title={t().dock.castNav.back}
        aria-label={t().dock.castNav.back}
        disabled={navBusy}
        data-testid="dock-cast-back"
        onclick={() => void navigate("back")}
      >
        <ArrowLeft />
      </Button>
      <Button
        size="icon-sm"
        variant="ghost"
        title={t().dock.castNav.forward}
        aria-label={t().dock.castNav.forward}
        disabled={navBusy}
        data-testid="dock-cast-forward"
        onclick={() => void navigate("forward")}
      >
        <ArrowRight />
      </Button>
      <Button
        size="icon-sm"
        variant="ghost"
        title={t().dock.castNav.reload}
        aria-label={t().dock.castNav.reload}
        disabled={navBusy}
        data-testid="dock-cast-reload"
        onclick={() => void navigate("reload")}
      >
        <RotateCw />
      </Button>
      <form class="cast-address" onsubmit={submitAddress}>
        <!--
          ⚠️ 用 Input 基元，不手搓裸 `<input>`（token 闸门「裸元素增长」会拦）。
          视觉覆盖走 class（scoped `<style>` 不命中基元内部元素）：
          h-7 对齐 toolbar 按钮的 size-7；底色跟投屏区同一档（--sunken）。
        -->
        <Input
          class="h-7 min-w-0 flex-1 rounded-[min(var(--radius-sm),8px)] border-border bg-[var(--sunken)] text-[length:var(--fs-meta)] text-[color:var(--text-2)] placeholder:text-[color:var(--text-3)]"
          type="text"
          bind:value={address}
          placeholder={t().dock.castNav.addressPlaceholder}
          aria-label={t().dock.castNav.go}
          spellcheck="false"
          autocomplete="off"
          data-testid="dock-cast-address"
        />
      </form>
      <Button
        size="icon-sm"
        variant="ghost"
        title={t().dock.castNav.openExternal}
        aria-label={t().dock.castNav.openExternal}
        disabled={!isOpenableUrl(address) || navBusy}
        data-testid="dock-cast-open-external"
        onclick={() => void openExternal()}
      >
        <ExternalLink />
      </Button>
    </div>
    {#if navError}
      <p class="cast-err" data-testid="dock-cast-nav-error">{navError}</p>
    {/if}
    <!--
      ⭐ MJPEG 多部分流直接喂 <img>：浏览器逐帧替换，不需要 canvas / 解码库。
      ⚠️ URL 带 local_server 的 per-launch token，不进对话、不落盘。
    -->
    <div class="cast-view" bind:this={viewEl}>
      <!--
        ⭐ C 阶段输入回传：点/滚/打字送进 agent 浏览器。
        tabindex 让 img 可聚焦收键盘；oncontextmenu 挡掉右键菜单（右键要送给页面）。

        ⚠️ `svelte-ignore` 的理由（同 MarkdownInput 的 splitter）：Svelte 的 a11y
        检查把 `<img>` 当静态图，禁止 tabindex / 鼠标键盘监听；但投屏画面正是要
        当**交互画布**——点/滚/打字都送到浏览器，聚焦圈是用户唯一的键盘入口。
        抑制这两条不是无视无障碍，恰恰是为了让用户能操作画面。
      -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <img
        bind:this={frameEl}
        class="cast-frame"
        src={castState.castUrl}
        alt={t().dock.castAlt}
        tabindex="0"
        onclick={onFrameClick}
        onwheel={onFrameWheel}
        onkeydown={onFrameKeydown}
        oncontextmenu={(e) => e.preventDefault()}
      />
    </div>
  {:else if castState?.status === "starting"}
    <p class="cast-hint" data-testid="dock-cast-starting">{t().dock.castStarting}</p>
  {:else if castState?.status === "no-browser"}
    <p class="cast-hint" data-testid="dock-cast-empty">{t().dock.castNoBrowser}</p>
  {:else if castState?.status === "error"}
    <p class="cast-err" data-testid="dock-cast-error">{castState.message}</p>
  {:else}
    <p class="cast-hint" data-testid="dock-cast-idle">{t().dock.castIdle}</p>
  {/if}
</div>

<style>
  .cast {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  /** toolbar：跟 dock 里别的顶栏同一套呼吸（细、贴边、不抢画面） */
  .cast-bar {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: var(--sp-1) var(--sp-2);
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .cast-address {
    flex: 1;
    min-width: 0;
    display: flex;
    margin: 0;
  }

  .cast-view {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--sunken);
  }

  /**
   * ⚠️ 第一档固定尺寸 + CSS 缩放（spec §4④）：
   *   帧是 CastSession 按实际 css 吐的（实测 758×482，不是请求的 1280），
   *   这里只负责把它缩放进容器，**不开 emulation 凑尺寸**。
   * object-fit: contain ⇒ 不变形，整幅都看得见。
   * ⚠️ E 阶段会让窗口比例等于面板比例，到那时 contain 自然铺满、不再留边。
   */
  .cast-frame {
    max-width: 100%;
    max-height: 100%;
    width: 100%;
    height: 100%;
    object-fit: contain;
    cursor: crosshair;
  }

  /** 聚焦给个可见圈，用户才知道键盘输入被这里接住了。 */
  .cast-frame:focus-visible {
    outline: 2px solid var(--focus, var(--accent, var(--primary)));
    outline-offset: -2px;
  }

  .cast-hint {
    margin: 0;
    padding: var(--sp-3) var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .cast-err {
    margin: 0;
    padding: var(--sp-3) var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
