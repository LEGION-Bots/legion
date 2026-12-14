<script lang="ts">
  import LiveAgentAvatar from "./LiveAgentAvatar.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { AssistantTurn, ChatMessage, Iter } from "$lib/chat/reducer";
  import { buildTrace, formatToolElapsed, type TraceEvent, type TraceTool } from "$lib/chat/trace";
  import MarkdownBody from "./MarkdownBody.svelte";
  import ElapsedTicker from "./ElapsedTicker.svelte";
  import { enterAnimationClass } from "$lib/appearance/enter";
  import { getEnterAnimationStore } from "$lib/appearance/enter.svelte";
  import { followBottom } from "$lib/ui/follow-bottom";
  import TurnStatus from "./TurnStatus.svelte";
  import MessageActions from "./MessageActions.svelte";
  import { formatElapsed } from "$lib/chat/format";
  import { fmtStamp } from "$lib/records/date";
  import {
    extractReportText,
    shouldShowContinue,
    downloadFileName,
    buildMarkdownFile,
  } from "$lib/chat/turn-footer";
  import { copyText, downloadFeedbackFor, saveTextAs } from "$lib/ui/clipboard";
  import { displayError } from "$lib/chat/error-text";
  import { isDevBuild } from "$lib/platform/build-mode";
  import * as Alert from "$lib/components/ui/alert";
  import { CircleAlert } from "@lucide/svelte";

  let {
    message,
    /** 对方（assistant）的头像文字（首字母兜底）；缺省 "AI" */
    peerAvatar = "AI",
    /** 对方的 bot 头像 spec；`undefined` ⇒ 用 `peerAvatar` 兜底 */
    peerAvatarSpec,
    /**
     * 这一轮开始于什么时候（`performance.now()` 基准）。
     *
     * 由 `ChatView` 从 store 取（`chat.turnStartOf(turnIdOf(id))`）后传下来 ——
     * 组件自己不碰全局状态，好测。
     *
     * `undefined` = 不知道（历史消息 / 中途重连）⇒ 耗时**不显示**，不编 0。
     */
    startedAt,
    /**
     * 是不是这个 agent 的**最后一条消息** —— 「继续」按钮的门控条件之一。
     *
     * ⚠️ 由 `ChatView` 算好传下来（它才知道整个列表）。组件不该知道
     *    「我排第几」，那是列表的知识。
     */
    isLatest = false,
    /**
     * 「继续」被点 —— 交给父层（它知道 agentId 和 chat store）。
     *
     * ⚠️ 组件**不自己调 IPC**：它不知道当前 agent 是谁，也不该知道。
     *
     * @returns `false` = 父层拒绝了（比如拿不到 agentId）
     */
    onContinue,
    /**
     * ⭐ **这条消息现在是不是在流式生成**（2026-11-12，煊：
     *    「聊天消息流的头像要有动作」）。
     *
     * 由 `ChatView` 算好传下来 —— 它才知道「这条是不是最新那条」。
     *
     * ⚠️ **历史消息一律 `false`**（几个月前那轮不该现在还在笑），
     *    只有最新那条才可能为真。
     */
    /**
     * 这个头像要不要播动画（默认 `true`）。
     *
     * ⚠️ **旧消息传 `false`** ⇒ 走库的 `still` 模式（一张静态 SVG，零帧开销）。
     *    理由见 `ChatView` 里 `lastTurnId` 的注释（issue #432）：
     *    一屏几十个头像全在呼吸，既没用又费。
     */
    animate = true,
    /**
     * ⭐ 点选项 ⇒ 发一条用户消息（#157）。
     *
     * 链路：`ChatPane.onSend` → `ChatView` → 这里 → `MarkdownBody.onAskChoice`。
     *
     * ⚠️ **只传给 assistant 正文那个 `MarkdownBody`** —— 用户自己的消息
     * （`isUser`）里就算写了 `legion://ask` 也不该能点。
     * 理由很直白：选项是 **agent 问用户**的，反过来不成立。
     */
    onAskChoice,
    /**
     * 朗读三态（#1509）—— 由 `ChatView` 从全局 store 读好传下来（同 `isLatest` 的纪律：
     * 组件不自己碰全局状态）。缺省 `off` 只是**按钮的显示**；
     * 「done 那一刻要不要自动念」的判据在 `ChatView`（它才知道整份消息列表）。
     */
    ttsMode = "off",
    /** 点了朗读按钮 —— 交给 `ChatView` 去改全局三态（组件只负责画） */
    onTtsCycle,
  }: {
    message: ChatMessage;
    peerAvatar?: string;
    peerAvatarSpec?: import("$lib/ipc/contract").AvatarSpec;
    animate?: boolean;
    startedAt?: number;
    isLatest?: boolean;
    onContinue?: () => boolean;
    /**
     * ⭐ 点选项 ⇒ 发一条用户消息（#157）。
     *
     * 链路：`ChatPane.onSend` → `ChatView` → 这里 → `MarkdownBody.onAskChoice`。
     *
     * ⚠️ **只传给 assistant 正文那个 `MarkdownBody`** —— 用户自己的消息
     * （`isUser`）里就算写了 `legion://ask` 也不该能点。
     * 理由很直白：选项是 **agent 问用户**的，反过来不成立。
     */
    onAskChoice?: (text: string) => void;
    /** 朗读三态（#1509）：关闭 / 全量 / 智能 —— 只是**显示**，状态归全局 store */
    ttsMode?: "off" | "full" | "smart";
    /** 点了朗读按钮 —— 调用方把全局三态往下推一格 */
    onTtsCycle?: () => void;
  } = $props();

  /** 自己（user）靠右，对方（assistant）靠左 */
  const isUser = $derived(message.kind === "user");

  /**
   * 失败详情行的文本（#640）。
   *
   * ## 为什么在渲染层简化，不在 reducer
   *
   * 「给用户看什么」是**呈现层**的职责。reducer 把它换成兜底文案，
   * dev 构建里就再也拿不到原文了 —— 而 dev 恰恰是最需要原文的地方。
   *
   * ## ⚠️ 判据只在 `displayError` 里写一次
   *
   * 这里不写 `if (isDev)` —— 组件里再分一次叉就是两处判据，
   * 以后改一处忘一处，而且不会报错。
   */
  const errText = $derived.by(() => {
    // ⚠️ 必须先判 `kind` 再取 `error` —— `ChatMessage` 是 `UserMessage | AssistantTurn`
    //    的联合类型，而 **`UserMessage` 上没有 `error` 字段**（它永远不会失败；
    //    失败的是 assistant 那一轮）。模板里的 `{#if status === "error"}`
    //    靠 svelte 的窄化能过，但 `$derived` 在脚本层拿不到那个窄化。
    if (message.kind !== "assistant") return t().chat.errorUnknown;
    return displayError(message.error, isDevBuild(), t().chat.errorUnknown).text;
  });

  /**
   * ⭐⭐ **轨迹模型** —— 过程装窗里，汇报露外面。
   *
   * 判据与坑都在 `lib/chat/trace.ts` 的模块文档里（一份事实源，不在这儿抄）。
   */
  const trace = $derived(
    message.kind === "assistant" ? buildTrace(message) : undefined,
  );

  /**
   * 折叠条右侧要不要留出「耗时」那一段（含分隔圆点）。
   *
   * 判据：**确认值真的会有，才留位置**。两条路：
   * - **有终值**：轮次结束了（`done` / `error` 都带 `elapsedMs`）
   * - **正在跑且有起点**：`streaming` + `startedAt` 已知 ⇒ ticker 算得出来
   *
   * ⚠️⚠️ **不能只判 `status === "streaming"`**（2026-11-09 实测踩到）：
   * 中途重连拿不到起点时，那样会画出一个**悬空的分隔圆点** ——
   * 屏幕上就是 `2 步 ·`，点后面什么都没有，比不显示更难懂。
   *
   * 判据一句话：**「不知道」就别留位置**（不是留个空位表示不知道）。
   * 这跟「不编 0」是同一条原则的两种表现：不编数，**也不留假位置**。
   */
  const showElapsed = $derived(
    message.kind === "assistant" &&
      (message.elapsedMs !== undefined ||
        (message.status === "streaming" && startedAt !== undefined)),
  );

  /** 正文出现动画的设置（#265）。选了 `off` 时 `enterAnimationClass` 返回空数组。 */
  const enter = getEnterAnimationStore();

  /**
   * 正文包裹层要挂的动画 class。
   *
   * ⚠️ **只在 `assistant` 的汇报正文上挂** —— 用户气泡不该有进入动画
   *    （用户消息是即时出现的，加动画会显得迟钝）。
   *
   * ⚠️ 这条消息是**历史消息**（`done` 且不是刚挂载）时也照样会挂 ——
   *    但 Svelte 的 `{#if}` 块只在**内容从 `undefined` 变成有值**时挂载一次，
   *    历史消息是「一上来就有内容」，块在首次渲染时就挂载 ⇒ 动画会跑一次。
   *
   *    这是**已知的、可接受的**：切 agent 回来时那批历史消息会各跑一次 150ms 淡入
   *    （它们本来就是"刚出现在屏幕上"的，肉眼看不出问题）。
   *    真要严格"只有 streaming→done 那次播"，得额外记一个 turnId 集合 ——
   *    那是拿状态换 150ms 的观感差异，不值（见 #265 的 Q3 讨论）。
   */
  const enterClass = $derived(
    message.kind === "assistant" ? enterAnimationClass(enter.value) : [],
  );

  /**
   * 露在窗外的正文 —— **实时跟着流式长**。
   *
   * ## ⚠️⚠️ 这里**不能**冻结判定（2026-11-08 真机，两次踩）
   *
   * 第一版冻字符串 ⇒ 停在开头几个字（"晚"）。
   * 第二版冻「哪个 iter 是汇报」⇒ **更糟**：
   *
   * ```text
   * t=0.5s  iter1 = [text("晚上好。")]        ← 只有文字，没有 tool
   *         ⇒ 判定「最后一个 iter 无 tool ⇒ 这是汇报」
   *         ⇒ memo 冻成 iter1 ★
   *
   * t=1s    iter1 = [text("晚上好。"), tool]  ← tool 来了，它其实是过渡语
   *         ⇒ 不再是汇报，但 memo 冻死了不反悔
   *
   * t=30s   iter2 = [text("完整报告")]        ← 真正的汇报
   *         ⇒ memo 还是 iter1 ⇒ 正文永远显示 "晚上好。"
   * ```
   *
   * ⇒ 用户看到「干完活报告没出来，只有第一行字」，切走再切回来才刷出来
   *   （切走 = 卸载，memo 清零，重挂时第一次就读到 iter2）。
   *
   * ## 为什么不冻结是对的
   *
   * 判据 ② 的原意是「防止已显示的正文突然消失」。但那个担心的前提是
   * **判定本身可靠**。实际上流式期间「这段文字后面还会不会跟 tool」
   * **无法预知** —— 冻结一个不可靠的判定，只会让真正的汇报永远出不来。
   *
   * ⇒ 实时跟随：数据说什么就显示什么。
   *   过渡语后来变回过程，文字会收进折叠条的 murmur 里（信息不丢）。
   */
  const reportText = $derived.by(() => trace?.report);

  /**
   * ⭐⭐ **折叠态 murmur 的位置** —— 停在哪一行。
   *
   * ## 正确行为（煊 2026-11-08 定）
   *
   * > 应该有新行那就快速翻到最新…没新行就停在那。
   *
   * ## 为什么不能是无条件动画
   *
   * 第一版是 `animation: mq-scroll 18s linear infinite` —— **永远在滚**。
   * 后果：**历史消息（早就结束的轮次）也在滚个不停，看着像还活着**。
   *
   * ⇒ 位置由这里算：
   *   - 有 N 行 ⇒ 顶到第 N 行（最后一行）
   *   - 行数不变 ⇒ translateY 不变 ⇒ **CSS transition 也不会动**
   *   - 新行来了 ⇒ 目标位移变大 ⇒ 滑一下
   *
   * 这就自然满足了「有新行才滚，没新行就停」——不需要额外的 timer 或状态。
   */
  const MQ_LINE_H = 16;

  /**
   * 只显示最后一行 ⇒ translateY(-(n-1) × 行高)。
   *
   * ⚠️ 用 `-100%` 不行：那是「整个列表高度」，多行时会滑出可视区。
   *    必须按**行数 × 行高**算，才能精确停在最后一行。
   */
  const mqTransform = $derived.by(() => {
    const n = trace?.murmurs.length ?? 0;
    if (n <= 1) return "translateY(0)";
    return "translateY(-" + (n - 1) * MQ_LINE_H + "px)";
  });

  /**
   * ⭐ **这条消息有没有被用户打断**（`aborted`）—— 消息级判断。
   *
   * ## 为什么必须消息级，不能逐个 iter 判（2026-10-31 真机反馈）
   *
   * `abort` 是 **turn 级**的事实（用户点「停止」= 整轮停掉），
   * 但它在 iter 上的落点只有**最后那一个**（不知道是第几个断的）。
   *
   * ⇒ 一个 turn 有 3 个 iter 时，前两个的 `endReason` 是 `undefined`。
   * 逐 iter 判的话：只有最后一个折叠，**前面几个思维链照旧摊开着** ——
   * 真机上就是这样，看起来像"修了一半"。
   *
   * ⚠️ 别改成「给每个 iter 都填 `endReason`」—— 那个字段还兼着
   * 显示「你打断了你」标记的职责（见下面 `{#if it.endReason}`），
   * 每个 iter 都填会让标记重复出现 N 次。
   */
  const isAborted = $derived(
    message.kind === "assistant" && message.iters.some((it) => it.endReason === "aborted"),
  );

  /**
   * 折叠态 / 展开态 —— **纯前端状态，不落库**。
   *
   * ⭐ 为什么可以不落库（2026-11-08 有明确答案了）：
   * 切 agent = 重置（#251），切回来会重新拉最近 10 轮并**整体替换**，
   * 所以「记住折叠状态」没有意义 —— 状态跟内容一起被重置了。
   */
  let open = $state(false);

  /** 用户点过 trace 头以后，就不再吃「默认展开」的自动行为 */
  let userToggled = $state(false);


  /**
   * **turn 总耗时**：`820ms` / `X秒` / `X分Y秒`。
   *
   * ⚠️ **缺席就不画** —— 历史消息从库里读回来可能没有这个数（`None` = 没测到），
   *    不给兜底、不编一个（宁可空着）。见 `showTotal`。
   *
   * ## ⚠️ 为什么有 `< 1s` 这一档（2026-10-27 修）
   *
   * 原来这里没有毫秒档，于是 0.4 秒会被四舍五入成**「0秒」** ——
   * **一个显示为 0 的真实数据**，用户会以为没花时间（或者是假的）。
   *
   * 当时的处理是「< 60s 整块不显示」把问题藏起来 —— 但那是
   * **为了遮一个格式化缺陷而丢掉真数据**，煊 2026-10-27 拍板去掉：
   * 「不用留门槛，画蛇添足」。
   *
   * ⇒ 现在补毫秒档，`< 1s` 显示 `820ms`，问题从根上没了，
   * 也就不需要门槛。
   *
   * ⚠️ 别拿它显示工具耗时 —— 见 `formatToolElapsed`（那个是毫秒级、不要「分」）。
   */
  /*
   * ⚠️ `formatElapsed` 已抽到 `$lib/chat/format`（#292）——
   *    现在有两个消费者（trace 的耗时 + footer 的总耗时），
   *    埋在组件里就会「加个消费者要复制一遍」。
   */


  /**
   * 有耗时数据就显示 —— **没有门槛**。
   *
   * ⚠️ 唯一的条件是 `elapsedMs !== undefined`：
   *    - `undefined` = **没测到**（历史消息从库里读回来可能是 `null`）
   *    - `0` = 真的是 0 毫秒（不可能，但语义上该显示）
   *
   * 2026-10-27 之前这里是 `>= 60_000`，理由是「< 60s 没啥意义」。
   * 实际效果是**大部分轮次都不显示**，信息和没做一样；
   * 而且它遮的是一个格式化缺陷（< 1s 会显示「0秒」），
   * 那个缺陷现在在 `formatElapsed` 里修掉了 ⇒ 门槛没有存在理由。
   */
  const showTotal = $derived(
    message.kind === "assistant" && message.elapsedMs !== undefined,
  );

  // ══════════════════════════════════════════════════════════
  //  消息 footer（#292 / #276）—— 两个组件，两套独立条件
  // ══════════════════════════════════════════════════════════

  /**
   * 左段 `<TurnStatus>` 的耗时文案。
   *
   * `undefined` ⇒ 左段整块不画（历史消息可能没这个数）。
   */
  const elapsedText = $derived(
    message.kind === "assistant" && message.elapsedMs !== undefined
      ? formatElapsed(message.elapsedMs)
      : undefined,
  );

  /**
   * turn 时间戳（`11月21日09:48`）—— 消息 footer「总耗时」右边。
   *
   * 数据是 `message.at`（ISO 8601 UTC，= `turn.startedAt`）。
   *
   * ⚠️ **三态**，别把后两种折成一神：
   *   - `undefined` = 没数据（实时消息在 `turnStart` 到达之前）⇒ **不画**
   *   - `""`        = 有值但解析不了 ⇒ 也不画（`fmtStamp` 的约定）
   *   - 有字符串  ⇒ 画
   * ⇒ 统一转成 `undefined` 再交给 `<TurnStatus>`，组件那边只判一种。
   *
   * ⚠️ 别 fallback 成「现在」把位置填上 —— 那会给一条老消息标个假时间。
   */
  const stampText = $derived(
    message.kind === "assistant" && message.at
      ? fmtStamp(message.at, t().chat.stamp) || undefined
      : undefined,
  );

  /**
   * 右段 `<MessageActions>` 要用的**正文**。
   *
   * ⚠️ 复用 `trace.report`（跟界面上显示的那段**完全一致**）——
   *    不是我另拼一套。判据与坑见 `turn-footer.ts` 的 `extractReportText`。
   */
  const copyBody = $derived(extractReportText(message));

  /** 有正文才让复制/下载可用（纯工具轮 ⇒ 禁用，不做静默空复制） */
  const hasReportText = $derived(copyBody !== null);

  /** 「继续」两条件门控：最新一条 + 异常终态 */
  const canContinue = $derived(shouldShowContinue(message, isLatest));

  /**
   * 动作的瞬时反馈。
   *
   * ⚠️ 必须能表达**失败** —— 静默假装成功比不做更糟（复制那块实测踩过）。
   */
  let feedback = $state<
    "copied" | "copyFailed" | "downloaded" | "downloadFailed" | "sent" | null
  >(null);
  let feedbackTimer: ReturnType<typeof setTimeout> | undefined;

  function flash(state: NonNullable<typeof feedback>, ms = 1400): void {
    feedback = state;
    clearTimeout(feedbackTimer);
    feedbackTimer = setTimeout(() => (feedback = null), ms);
  }

  async function handleCopy(): Promise<void> {
    const text = copyBody;
    if (text === null) return; // 按钮本来该是 disabled，双保险
    const r = await copyText(text);
    flash(r.ok ? "copied" : "copyFailed");
  }

  /**
   * 下载 / 保存 markdown —— **三态处理**（#334）。
   *
   * | 结局 | 界面 |
   * |---|---|
   * | 已保存 | 瞬时「已保存」角标 |
   * | 用户取消 | **什么都不变** —— 不是失败，不给任何反馈 |
   * | 写失败 | 瞬时「保存失败」角标 + 原因进日志 |
   *
   * ⚠️ 取消那一条特别容易写错：`if (r.outcome !== "saved") flash(...)`
   * 会让用户按一下 Esc 就被告知「失败」。判据是**三分，不是二分**。
   */
  async function handleDownload(): Promise<void> {
    const text = copyBody;
    if (text === null) return;
    const at = message.kind === "assistant" ? message.at : undefined;

    const r = await saveTextAs(
      buildMarkdownFile(text, {
        agentId: undefined, // 由调用方给太绕；文件名里已经有 turn 时间，够了
        at,
        finish: message.kind === "assistant" ? message.lastFinish : undefined,
      }),
      downloadFileName(at),
    );

    // ⚠️ 三态判据住在 `downloadFeedbackFor` 里（有单测），这里**不再自己判断**
    // —— 「取消被当成失败」就住在那种手写的 if 里。
    if (r.outcome === "failed") {
      // 角标上只能写四个字，原因得落到日志里 —— 否则用户报问题时没有现场
      console.warn("[download] 保存失败：", r.reason);
    }
    const fb = downloadFeedbackFor(r.outcome);
    if (fb) flash(fb); // 取消 ⇒ fb 是 null ⇒ 界面一动不动
  }

  function handleContinue(): void {
    const agentId = onContinue?.();
    if (agentId === false) return; // 调用方拒绝了（比如没 agentId）
    flash("sent");
  }



  /** IterDone.reason 的文案（Normal 不出现 ⇒ 不显示） */
  const reasonText: Record<NonNullable<Iter["endReason"]>, string> = {
    aborted: t().chat.reasonAborted,
    max_iterations: t().chat.reasonMaxIterations,
    failed: t().chat.reasonFailed,
  };

  /** 模型回复怎么停的（只有「被截断 / 被拦截」才有文案）。 */
  const finishText: Record<NonNullable<AssistantTurn["lastFinish"]>, string> = {
    length: t().chat.reasonLength,
    content_filter: t().chat.reasonContentFilter,
  };

  /**
   * 要不要显示 `lastFinish` —— **优先级链的最后一环**。
   *
   * ## 优先级（见 `AssistantTurn.lastFinish` 的说明）
   *
   * | 顺序 | 条件 | 显示 |
   * |---|---|---|
   * | 1 | `isAborted` | 只显示「你打断了它」 |
   * | 2 | `iters[].endReason` | 各自显示（`max_iterations` / `failed`） |
   * | 3 | `lastFinish` | 显示「回复被截断 / 被拦截」 |
   *
   * ## ⚠️ 为什么 `aborted` 压倒一切
   *
   * 用户按了 STOP 时，`lastFinish` 可能还留着**上一个** iter 的 `Length`
   * （`TurnCtx.last_finish` 是无条件覆盖，abort 走的是 `push_partial_assistant`，
   * 那行压根不执行 ⇒ 保留前值）。
   *
   * ⇒ 两个事实都真：iter1 确实被截断了、用户确实停手了。但**用户自己知道
   * 自己按了 STOP**，再告诉他「被截断」只会让他困惑「我都停了你还截断什么」。
   *
   * 判据：**同一时刻只给一个最关键的原因** —— 多的不是信息，是噪音。
   */
  const showFinish = $derived(
    message.kind === "assistant" && !isAborted && message.lastFinish !== undefined,
  );
</script>

<!-- 左右分流：自己（user）靠右，对方（assistant）靠左 -->
<!-- ⚠️ 用 `message.kind === "assistant"` 直接判，不要用 `isUser` ——
     Svelte 的类型收窄只认直接的类型判据，`isUser`（$derived 布尔）收窄不了 -->
<!--
  ⚠️ **`row` 这个 class 名必须留**（2026-11-11）

  `ChatView` 用 `querySelectorAll(".row")` + `.row[data-mid="..."]` 做滚动锚点
  （视口钉住 / 加载更老消息后不跳）。删掉类名 = 锚点静默失效，
  表现是「加载历史后视口乱跳」—— 而且是悄悄错，没有报错。

  其余样式全走 utilities（2026-11-11 起，见下方 CSS 块已删）。
-->
<div
  class="row flex w-full items-start gap-2 [--bubble-pad-y:8px] data-[kind=user]:flex-row-reverse"
  data-kind={message.kind}
  data-status={message.kind === "assistant" ? message.status : "done"}
>
  <!--
    ⭐ 样式走 utilities；**`av` class 留着**，因为 `margin-top` 的对齐公式
       还在 CSS 里（见 `<style>` 里 `.av` 那段 —— 为什么公式不搬过去）。
  -->
  <!--
    ⭐ 三处头像统一成 `AgentAvatar`（2026-11-12，煊：「Avatar 可以用同一个组件
       这样可以用同一套了」）。

    ⚠️ 外面这层 `span.av` **必须留着** —— `margin-top` 的居中对齐公式写在
       它的 scoped CSS 里（`.av { margin-top: calc(...) }`），
       而那个公式要跟 `--sz-avatar-sm` 联动。把它删了头像就会跟首行错位。

    ⚠️ user 那侧**不用 bot 头像** —— 那是「我」，不是 agent。
       保持首字母 + accent 底色（跟 agent 视觉上分开是好事）。
  -->
  {#if isUser}
    <span
      class="av grid size-[var(--sz-avatar-sm)] flex-[0_0_var(--sz-avatar-sm)] place-items-center
             rounded-full select-none bg-[var(--brand-hi)] text-[color:var(--primary)]
             text-[length:var(--fs-meta)]"
      aria-hidden="true">{t().chat.me}</span>
  {:else}
    <span class="av size-[var(--sz-avatar-sm)] flex-[0_0_var(--sz-avatar-sm)]">
      <!--
        ⚠️ **`canFollow={false}`** —— 消息流的头像**不跟随鼠标**
           （issue #432，2026-11-12 晚）。

        判据：一屏跟着你转的眼睛**越少越好**。

        · 侧栏选中的那个跟 → 表达「我在跟你说话」✓
        · 消息旁这些再跟 → 就变成「一排人在盯着你」✗

        而且消息流的头像已经能演 thinking → happy 了，
        那是它该表达的东西（「这条在想 / 这条说完了」），不需要再加视线。
      -->
      <LiveAgentAvatar
        avatar={peerAvatarSpec}
        fallback={peerAvatar}
        turn={message.kind === "assistant" ? message : null}
        {animate}
        canFollow={false}
        resetKey={message.id}
        size={32}
      />
    </span>
  {/if}

  <div class="min-w-0 flex-1 in-data-[kind=user]:flex in-data-[kind=user]:justify-end">
    {#if message.kind === "user"}
      <!-- ⚠️ user 消息**也必须走 markdown 渲染**（#98）。
           这里原来是纯文本插值 `{message.text}`，2026-10-26 的 turn/iter 重构
           （`652c649`）把 `9336a0b` 修好的渲染又退回成纯文本 ⇒
           用户打的 `![名](路径)` 原样漏进气泡 = 「发附件给别人看」在 user 侧全坏。

           ⚠️ 别用 `streaming={false}` 以外的写法：user 消息**没有流式态**
           （`kind === "user"` 时 status 恒 done），不传 `streaming` 就走定稿渲染。
           ⚠️ 也别在这里传 `class="body"` —— 那会把 Svelte 静态分析搞糊涂
           （传给子组件的 class 它看不见，见 `.body` 那段注释），
           间距/行高都由 `.md-body`（`lib/markdown/bubble.css`）承担。 -->
      <!--
        ⭐ 用户气泡（2026-11-11 起走 utilities）

        | | 值 |
        |---|---|
        | 背景 | `--muted`（灰）—— 原来是 `--accent-soft` 暖橙，对齐 shadcn `Bubble variant="muted"` |
        | 圆角 | `rounded-3xl` = 24px 全圆角（原来 `--r-bubble` + 右上角 5px 小尾巴） |
        | 文字 | `--foreground`（正文色）—— 原来是 `--accent-text` 棕黄 |

        ⚠️ `py-[var(--bubble-pad-y)]` 不能写成 `py-2` —— 头像的对齐公式引用
           同一个变量，改一处必须两边同步（见 CSS 里 `.av` 那段）。
      -->
      <div
        class="max-w-[76%] rounded-3xl bg-muted px-3 py-[var(--bubble-pad-y)]
               text-[length:var(--fs-body)] leading-[var(--lh-body)] text-foreground
               [overflow-wrap:anywhere]"
      >
        <MarkdownBody source={message.text} />
      </div>
    {:else}
      <div class="turn">
        <!-- ══════════════════════════════════════════════════════
             ① 轨迹（过程）—— 判据 ①：没有工具也没有思维 ⇒ 整块不画
             ══════════════════════════════════════════════════════ -->
        {#if trace?.hasTrace}
          <div class="trace" class:open>
            <button
              class="trace-head"
              type="button"
              aria-expanded={open}
              onclick={() => {
                open = !open;
                userToggled = true;
              }}
            >
              <span class="trace-arrow" aria-hidden="true">▶</span>

              <!-- 判据 ⑤：折叠态**只轮播 murmur**（toolcall 是机器签名，不进这一行） -->
              {#if !open && trace.murmurs.length > 0}
                <span class="marquee">
                  <span class="mq-track" style:transform="{mqTransform}">
                    {#each trace.murmurs as m, i (i)}
                      <span class="mq-line">{m}</span>
                    {/each}
                  </span>
                </span>
              {:else if !open}
                <span class="marquee"><span class="mq-line" /></span>
              {/if}

              <span class="trace-meta">
                <span>{t().chat.traceSteps.replace("{n}", String(trace.toolCount))}</span>
                {#if trace.failedCount > 0}
                  <span class="dot" aria-hidden="true"></span>
                  <span class="failed"
                    >{t().chat.traceFailed.replace("{n}", String(trace.failedCount))}</span
                  >
                {/if}
                {#if showElapsed}
                  <span class="dot" aria-hidden="true"></span>
                  <!--
                    ⭐ 耗时**执行中就开始显示**（#266）。
                    组件自己判断该不该画（拿不到起点就不画，不编 0）。
                  -->
                  <ElapsedTicker {startedAt} fallbackMs={trace.elapsedMs}></ElapsedTicker>
                {/if}
              </span>
            </button>

            <!-- 展开态：固定高度的窗（判据 ④：窗内不显示 iter 标签） -->
            <div class="trace-body">
              <div class="ev-scroll" use:followBottom>
                {#each trace.events as ev, i (i)}
                  {#if ev.kind === "murmur"}
                    <!-- 判据 ⑥：murmur **独立一行**，不跟第一个 tool 合并 -->
                    <div class="ev murmur-row"><span class="nm">{ev.text}</span></div>
                  {:else}
                    <!-- 判据 ⑥：每 tool 一行，**都带** ↳（没有例外，天然对齐） -->
                    <div class="ev" data-status={ev.status}>
                      <span class="murmur-cont" aria-hidden="true">↳</span>
                      <!-- ⭐ 三态标志（旧组件的 ✓/●/✕ 不能丢）：running 在跑 / done 成功 / error 失败 -->
                      <span class="ico" data-state={ev.status}>{ev.status === "error" ? "✕" : ev.status === "running" ? "●" : "✓"}</span>
                      <span class="nm">{ev.name}</span>
                      <span class="args">{ev.sig}</span>
                      {#if ev.elapsedMs !== undefined}
                        <span class="ms">{formatToolElapsed(ev.elapsedMs)}</span>
                      {:else if ev.status === "running"}
                        <!--
                          ⭐ #583：「运行中…」后面跟一个**会走的**秒数。

                          没有它的话，用户看到「运行中…」**无法区分**
                          「跑了 3 秒」和「卡了 3 分钟」—— 而这两种情况的反应完全相反。

                          ⚠️ `startedAt` 缺失时**不渲染 ticker**（不编 0）——
                             跟 `ElapsedTicker` 自己的契约一致：不知道就不显示。
                             历史上会出现在「中途重连 / 刷新后还在跑」的场景。
                        -->
                        <span class="ms">
                          {t().chat.toolRunning}{#if ev.startedAt !== undefined}
                            <ElapsedTicker startedAt={ev.startedAt} />{/if}
                        </span>
                      {/if}
                    </div>
                  {/if}
                {/each}
              </div>

              <!--
                判据 ③：**失败项始终可见**。
                ⚠️ 脱离滚动流，单独占一条 —— `position: sticky` 做不到：
                   它只能把元素粘在「原本位置」附近，元素滚到上方后不会跟下来。
              -->
              {#if trace.firstFailed}
                <div class="failbar">
                  <span class="murmur-cont" aria-hidden="true"></span>
                  <span class="ico">✕</span>
                  <span class="nm">{trace.firstFailed.name}</span>
                  <span class="args">{trace.firstFailed.sig}</span>
                  {#if trace.firstFailed.elapsedMs !== undefined}
                    <span class="ms">{formatToolElapsed(trace.firstFailed.elapsedMs)}</span>
                  {/if}
                </div>
              {/if}
            </div>
          </div>
        {/if}

        <!-- ══════════════════════════════════════════════════════
             ② 汇报（正文）—— 一直在外面，永远可见
             ══════════════════════════════════════════════════════ -->
        {#if reportText !== undefined && reportText !== ""}
          <!--
            ⭐ 正文进入动画（#265）：`enterClass` 在 store 里选了才非空。
            ⚠️ 「关闭」= **空数组**（不加 class），不是"时长 0 的动画" ——
               时长 0 仍会触发 animationend / 建合成层，是"看起来关了其实还在"。
          -->
          <MarkdownBody
            source={reportText}
            streaming={message.status === "streaming" && trace?.report === undefined}
            class="body {enterClass.join(' ')}"
            {onAskChoice}
          >
            {#snippet tail()}
              <span class="caret"></span>
            {/snippet}
          </MarkdownBody>
        {/if}

        <!-- 刚 turn_start、什么都还没来 -->
        {#if message.status === "streaming" && !trace?.hasTrace && reportText === undefined}
          <p class="pending"><span class="caret"></span></p>
        {/if}

        {#if isAborted}
          <div class="reason" data-reason="aborted">{reasonText.aborted}</div>
        {/if}

        {#each message.iters as it (it.index)}
          {#if it.endReason && it.endReason !== "aborted"}
            <div class="reason" data-reason={it.endReason}>{reasonText[it.endReason]}</div>
          {/if}
        {/each}

        <!-- ⭐ 模型侧的原因（截断 / 被拦截）—— turn 级，跟上面的 iter 原因并列不互斥。
             「跑满迭代」和「回复被截断」能同时成立，两个都要说：
             前者说「循环为什么停」，后者说「真正卡在哪」。只说前者等于没答。 -->
        {#if showFinish && message.kind === "assistant" && message.lastFinish}
          <div class="reason" data-reason={message.lastFinish}>
            {finishText[message.lastFinish]}
          </div>
        {/if}
      </div>

      <!--
        ══════════════════════════════════════════════════════
             消息 footer（#292 / #276）—— **两个组件，两套独立条件**
        ══════════════════════════════════════════════════════

        ⭐ 为什么不是一块：左段（状态）跟**数据**变，右段（动作）跟**功能**变。
           合成一块就得用一个条件管两件事 —— v1 就是这么错的：
             `showTotal && elapsedMs !== undefined` ⇒ 历史消息没耗时 ⇒ 整行不渲染
             ⇒ **连复制按钮都没有**。

        现在：
          · 左段有数据才画（`elapsedText === undefined` ⇒ 组件自己返回空）
          · 右段 `status === "done"` 就画 —— 跟有没有耗时**无关**
      -->
      {#if message.status === "error"}
        <Alert.Root variant="destructive" class="err">
          <CircleAlert />
          <Alert.Description>{errText}</Alert.Description>
        </Alert.Root>
      {/if}

      {#if message.kind === "assistant" && message.status !== "streaming"}
        <div class="turn-footer">
          <TurnStatus {message} {elapsedText} stamp={stampText} />
          <MessageActions
            {hasReportText}
            {canContinue}
            {feedback}
            {ttsMode}
            onCopy={handleCopy}
            onDownload={handleDownload}
            onContinue={handleContinue}
            {onTtsCycle}
          />
        </div>
      {/if}

    {/if}
  </div>
</div>

<style>
  /* ══════════════════════════════════════════════════════════════
     ⚠️ `.row` / `.col` / `.bubble` 的样式 **2026-11-11 迁到 utilities 了**
        （模板里写，见各自的注释）。`.row` 这个**类名**还留着 ——
        `ChatView` 的滚动锚点靠它做 `querySelectorAll`。

     下面只剩一条真·CSS：头像的垂直对齐**公式**。
     ══════════════════════════════════════════════════════════════ */

  /* ---- 头像对齐 —— 这是**公式**，不是样式，所以留在 CSS 里 ----
   *
   * ⭐ 2026-10-26 修：头像必须对齐**内容首行文字的中心**，
   *    而不是「和容器顶部对齐」。
   *
   * # 为什么原来会「高低错开」（煊人肉发现的）
   *
   * `.row { align-items: flex-start }` ⇒ 头像和内容**顶边都对到 0**，
   * 但两边的「首行文字」离顶部不一样远：
   *
   * | 侧 | 首行中心（相对容器顶） | 头像中心 | 偏差 |
   * |---|---|---|---|
   * | 用户（气泡 padding-top 8） | 8 + 22.4/2 = **19.2** | 13 | **−6.2** |
   * | 助手（正文 padding 0） | 0 + 22.4/2 = **11.2** | 13 | **+1.8** |
   *
   * ⇒ **两边方向相反**，所以整列看起来高低错落。
   *
   * # 修法
   *
   * 用公式算「首行中心 − 头像半高」，不写魔法数：
   *   首行中心 = line-height / 2 = `--lh-body × --fs-body ÷ 2`
   *   要移的距离 = 首行中心 − 头像半高
   *
   * 用户侧再多加气泡的 `padding-top`（变量 `--bubble-pad-y`，
   * **和气泡的 padding 用同一个源**，改一处两边同步，不会再跑偏）。
   *
   * # ⚠️ 为什么不用 `mt-[calc(...)]`
   *
   * Tailwind 的任意值里**空格得写成下划线**，而 CSS `calc()` 的 `+` / `-`
   * **两边必须有空格** ⇒ 会变成
   * `mt-[calc(var(--lh-body)_*_var(--fs-body)_/_2_-_var(--sz-avatar-sm)_/_2)]`。
   * 那不是「省代码」，是把公式藏进一串下划线里 —— 下一个人改不动。
   * 判据：**表达式的可读性 > 少几行 CSS。**
   *
   * 实测：修前 −6.2 / +1.8，修后**全部 0**。
   */
  .av {
    margin-top: calc(var(--lh-body) * var(--fs-body) / 2 - var(--sz-avatar-sm) / 2);
  }

  .row[data-kind="user"] .av {
    /* 用户侧内容在气泡里，气泡有 padding-top ⇒ 首行比容器顶更低 */
    margin-top: calc(
      var(--lh-body) * var(--fs-body) / 2 - var(--sz-avatar-sm) / 2 + var(--bubble-pad-y)
    );
  }

  /* ---- turn ⊃ iter ⊃ parts 时间线 ---- */
  .turn {
    display: flex;
    flex-direction: column;
  }

  /* ⚠️ 2026-10-26：这里原来有一段 `.body { margin: 0; min-width: 0 }`，
     **从来没生效过** —— `class="body"` 是传给子组件 `MarkdownBody` 的 prop，
     Svelte 静态分析看不到，一直报 `Unused CSS selector` 并把规则删掉。

     它的两条语义已经由 `.md-body`（`lib/markdown/bubble.css`）承担：
     `min-width: 0` 和 `p { margin: 0 }`。**行高也在那边**（新增）。
     ⇒ 别再往这里加 `.body` 的规则，加了也不会生效，只会得到一条 warning。 */

  .pending {
    margin: 0;
    min-height: 1.2em;
  }

  /* 流式光标 */
  .caret {
    display: inline-block;
    width: 0.5em;
    height: 1em;
    margin-left: 2px;
    vertical-align: text-bottom;
    background: var(--ok);
    animation: blink 1s steps(2) infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0;
    }
  }

  /* ══════════════════════════════════════════════════════════════
     轨迹（trace）—— 过程装在这一个窗里，汇报在窗外面
     ══════════════════════════════════════════════════════════════

     设计稿：docs/design/feature/chat-trace/v4-fixed-window-rules.html

     判据与「为什么不做走马灯 / 为什么只轮播 murmur」在
     lib/chat/trace.ts 的模块文档里（一份事实源，不在这儿抄）。
     */

  .trace {
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane-2);
    overflow: hidden;
    margin-bottom: var(--sp-3);
  }

  /* ── 折叠态：一行（32px） ── */
  .trace-head {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    height: 32px;
    padding: 0 var(--sp-3);
    border: none;
    background: transparent;
    font: inherit;
    font-size: var(--fs-meta);
    color: var(--text-3);
    text-align: left;
    cursor: pointer;
    user-select: none;
  }
  .trace-head:hover {
    background: var(--accent);
  }

  .trace-arrow {
    flex: none;
    width: 9px;
    font-size: 8px;
    color: var(--text-4);
    transition: transform 0.12s;
  }
  .trace.open .trace-arrow {
    transform: rotate(90deg);
  }

  /*
   * murmur 轮播（判据 ⑤：折叠态**只滚 murmur**，不含 toolcall）
   *
   * ⚠️ 轮播为什么成立：murmur 是**每组的标题**，流式期间不断有新的一组出现，
   *    所以列表一直在变长 —— 不像「左栏静止、右栏自己滚」那个病。
   *
   * ⚠️ **原来是无限循环动画，那是错的**（煊 2026-11-08 指出）：
   *    「历史消息已经结束了，走马灯也在滚个不停，好像还活着一样」
   *    ⇒ 正确行为：**有新行才滑到最新，没新行就停在最后一行。**
   *    所以位置由 JS 算（`mqTransform`），CSS 只负责过渡。
   */
  .marquee {
    flex: 1;
    min-width: 0;
    height: 16px;
    overflow: hidden;
    position: relative;
  }
  .mq-track {
    display: flex;
    flex-direction: column;
    /* ⭐ 由 JS 控制位置（见 mqTransform）：**有新行才滑到最新，没新行就静止**。
       ⚠️ 原来这里是 `animation: mq-scroll 18s linear infinite` ——
          无条件无限循环，导致**历史消息（早就结束了）也在滚个不停**，
          看着像还活着（煊 2026-11-08 指出）。

       ⚠️ **不要 `will-change: transform`**（2026-11-08 移除）：
          它把这个元素**永久**提升成合成层。列表里有几十上百条 trace，
          每条一个层 ⇒ WebKit 的层内存压力上去，滚动区容易出现
          **内容不重绘**（"要滚一下才刷出来"）。
          一次 0.32s 的过渡不值得常驻一层。 */
    transition: transform 0.32s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .mq-line {
    height: 16px;
    line-height: 16px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-2);
    font-size: 12px;
  }
  /* 偏好减少动画的人：直接跳到最新，不要滑动过程 */
  @media (prefers-reduced-motion: reduce) {
    .mq-track {
      transition: none;
    }
  }

  .trace-meta {
    flex: none;
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: var(--fs-meta);
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .trace-meta .dot {
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: var(--border-hi);
  }
  .trace-meta .failed {
    color: var(--danger);
    font-weight: 500;
  }

  /* ── 展开态：固定高度的窗 ── */
  .trace-body {
    display: none;
  }
  .trace.open .trace-body {
    /* ⭐ 窗高固定 ⇒ **聊天流总高度不随过程增长**（这是整个方案的地基） */
    height: 180px;
    border-top: 1px solid var(--border-soft);
    display: flex;
    flex-direction: column;
    /* ⚠️ 必须 hidden：内容溢出会把下面的汇报盖住（实测踩过） */
    overflow: hidden;
  }

  /*
   * 真正滚动的是这一层（不是 .trace-body）——
   * 因为失败条要**脱离滚动流**钉在窗底。
   */
  .ev-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-2) var(--sp-3);
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    /* 上下边缘渐隐：滚到底时顶部会被硬裁半行，看着像「断了」 */
    /* token-exempt: #000 是 mask 的 alpha 值（只取 alpha 通道），不是颜色 */
    mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 10px,
      #000 calc(100% - 10px),
      transparent 100%
    );
  }

  /* ── 事件行 ── */
  .ev {
    display: flex;
    align-items: baseline;
    /* 行内元素（折角 / 图标 / 名字 / 签名 / 耗时）靠紧一点才像一行 */
    gap: var(--sp-1);
    flex: none;
    font-size: var(--fs-meta);
    line-height: 1.5;
    font-family: var(--font-mono);
    color: var(--text-3);
  }
  /* murmur 行：人话，独立一行（判据 ⑥），不加冒号 */
  .ev.murmur-row {
    font-family: inherit;
    font-size: 12px;
    color: var(--text-1);
  }
  /* 组与组之间拉开一档（同组内的工具行则贴紧） */
  .ev.murmur-row + .ev.murmur-row {
    margin-top: var(--sp-2);
  }
  /* 折角 ↳ —— 用正文字体（等宽下 ↳ 会被渲染得像 ∟，跟后面的 › 挤成 ∟ >） */
  .ev .murmur-cont {
    flex: none;
    width: 11px;
    font-family: inherit;
    font-size: 10px;
    color: var(--text-5);
    transform: translateY(1px);
  }
  .ev .ico {
    flex: none;
    width: 11px;
    text-align: center;
  }
  .ev .nm {
    flex: none;
    color: var(--text-2);
  }
  .ev .args {
    flex: 1;
    min-width: 0;
    color: var(--text-4);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ev .ms {
    flex: none;
    color: var(--text-5);
    font-variant-numeric: tabular-nums;
  }
  /* ⭐ 图标三态颜色（跟旧组件一致：✓ 绿 / ● 进行中 / ✕ 红）——
     光有形状不够，颜色是最快的那一眼。 */
  .ev .ico[data-state="done"] {
    color: var(--ok);
  }
  .ev .ico[data-state="running"] {
    color: var(--primary);
  }
  .ev .ico[data-state="error"] {
    color: var(--danger);
  }

  /* 失败行：在滚动区里**原位**显示（让你知道它发生在第几步） */
  .ev[data-status="error"] .nm {
    color: var(--danger);
  }

  /*
   * 失败条 —— **脱离滚动流**，永远钉在窗底（判据 ③）
   *
   * ⚠️ position: sticky 做不到：sticky 只能把元素粘在**原本位置**附近，
   *    元素滚到上方后它不会跟下来（实测：滚到底时失败行跑出窗外）。
   *    ⇒ 只能让它脱离滚动流，单独占一条。
   */
  .failbar {
    flex: none;
    display: flex;
    align-items: baseline;
    gap: var(--sp-1);
    padding: var(--sp-1) var(--sp-3);
    border-top: 1px solid var(--danger-line);
    background: var(--danger-bg);
    font-size: var(--fs-meta);
    font-family: var(--font-mono);
    color: var(--danger);
  }
  .failbar .murmur-cont {
    flex: none;
    width: 11px;
    font-family: inherit;
    font-size: 10px;
  }
  .failbar .ico {
    flex: none;
    /* ⚠️ 宽度必须跟 .ev .ico 一样，否则后面的工具名错位（实测差 4px） */
    width: 11px;
    text-align: center;
  }
  .failbar .nm {
    flex: none;
    font-weight: 600;
  }
  .failbar .args {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    opacity: 0.75;
  }
  .failbar .ms {
    flex: none;
    opacity: 0.75;
    font-variant-numeric: tabular-nums;
  }

  .reason {
    font-size: var(--fs-meta);
    /*
     * ⚠️ `--text-3` 不是 `--text-4`（#292 实测）：消息区底上 text-4 在浅色
     *    只有 **3.01:1**，而这里是 11px 小字（要 4.5:1）⇒ 不合格。
     *    text-3 深 5.92 / 浅 4.63，两边都过。
     *
     *    「一条判据要么全用，要么等于没用」—— 同一个 footer 栏里的
     *    状态文字、原因文字必须同一个档，否则一半够读一半不够。
     */
    color: var(--text-3);
  }

  /* ⚠️ MaxIterations 必须显眼 —— 否则用户以为它还在想，其实已经放弃了 */
  .reason[data-reason="max_iterations"] {
    color: var(--brand-text);
    background: var(--brand-soft);
    border: 1px solid var(--brand-line);
    border-radius: var(--r-sm);
    padding: var(--sp-1) var(--sp-2);
  }

  .reason[data-reason="failed"] {
    color: var(--danger);
    background: var(--danger-bg);
    border: 1px solid var(--danger-line);
    border-radius: var(--r-sm);
    padding: var(--sp-1) var(--sp-2);
  }

  /* ══════════════════════════════════════════════════════════
     消息 footer（#292 / #276）—— 左状态 + 右动作
     ══════════════════════════════════════════════════════════ */
  .turn-footer {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    margin-top: var(--sp-2);
    min-height: 22px;
    /*
     * ⭐ 左沿跟**正文**对齐（煊 2026-11-10 拍板）——
     *    原来 `.turn-total` 有 `padding-left: var(--sp-4)` 往里突一截
     *    （「突进去其实挺乖的」，但定稿是**对齐**）。
     *
     *    `.turn-footer` 在 `.body` 里，左沿本来就是正文左沿
     *    ⇒ **不加任何缩进**。连带动 `.reason` / `.err` 一起对齐（见下）。
     */
    padding-left: 0;
  }

  /*
   * 失败提示：shadcn Alert（destructive）。
   *
   * 颜色 / 边框 / 圆角 / 图标 sizing 全交给 Alert 组件的 variant 和 utilities，
   * 这里只补 Alert 不管的**布局**和**长错误兜底**（issue 237）——
   * ⚠️ 本文件 scoped CSS 是无层的，会压过 layered utilities。所以：
   *   · 绝不写 color / font-size —— 那会压死 variant 的 text-destructive，
   *     也违背「颜色只走 token、不在这里覆盖」的约定。
   *   · 只写 Alert 没有声明的属性：margin / max-height / overflow / overflow-wrap。
   *
   * 错误文本来自后端，长度不由前端决定：上游解析失败时曾经是整坨响应 JSON，
   * 撑爆整个聊天区。最多 6 行（跟字号联动），超出滚动；
   * 无空格的长串（长路径 / 长 JSON 单行）也要换行，否则只会横向溢出。
   * （别在这里写 `#数字`：check-tokens 会把它当 hex 色值）
   */
  /* ⚠️ :global 必须有 —— .err 是传给子组件 Alert.Root 的 class prop，
     Svelte 的 scoped 编译器看不到子组件内部会挂它，会判 unused 并**不注入样式**
     （实测：不加 :global 时长错误 max-height/overflow 全失效）。 */
  :global(.err) {
    margin-top: var(--sp-1);
    /* max-height 里的字号跟 Alert 默认 text-sm 对齐（14px × 1.6 × 6） */
    max-height: calc(14px * var(--lh-body) * 6);
    overflow-y: auto;
    overflow-wrap: anywhere;
  }
</style>
