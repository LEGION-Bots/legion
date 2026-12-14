<script lang="ts">
  /**
   * ⭐ PromptInput —— App2 的输入框（精简版，用 shadcn `InputGroup`）
   *
   * ## 跟原版 `MarkdownInput.svelte`（1656 行）的关系
   *
   * **这不是它的移植，是重写。** 原版那 1656 行里有一大半是编辑器功能：
   *
   * | 原版有 | 这里有 | 理由 |
   * |---|---|---|
   * | 附件（拖拽 / 粘贴 / 选择） | ❌ | 独立功能，先看布局 |
   * | @提及（agent / 文件补全） | ❌ | 同上 |
   * | Markdown 语法高亮 | ❌ | 同上 |
   * | 快捷键（回车发送四档） | ✅ 简化版 | 只做「回车发送 / Shift+回车换行」 |
   * | 自适应高度 | ✅ | textarea 自动长高，封顶 200px |
   * | 发送 / 停止按钮 | ✅ | 流式时变成「停止」 |
   * | 432 行 scoped CSS | **0 行** | 全靠 Tailwind + `InputGroup` |
   *
   * ## ⚠️ 为什么先做精简版
   *
   * 一上来对齐 1656 行，容易卡在「附件怎么搬」这种细节上，
   * 而真正要先确认的是**布局和视觉**：输入框多大、按钮在哪、跟消息区的关系。
   *
   * ⇒ 精简版跑通、形状点头之后，再逐项把功能补回去。
   *
   * ## 语音输入（issue #1490 A 阶段）
   *
   * 长按语音键（默认 Space，可在设置里改）说话，松开把识别结果**覆盖**输入框。
   * - 键位从快捷键注册表读 `store.bindings["input.voiceInput"]`，改键立刻生效。
   * - 全局派发器跳过这个 hold 命令（registry.ts `hold`），触发在**本组件本地**
   *   keydown/keyup + `VoiceHoldMachine` 判定：短按 = 普通空格，长按 = 语音。
   * - 录音态：输入框本体上半透明蒙版 + 居中麦克风 + 随真音量起伏的外圈，零文字。
   * - **A 阶段识别是 mock**（固定文本回填）；真 ASR tool 链路属 B 阶段。
   */
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { ArrowUp, Square, Mic } from "@lucide/svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { getHotkeyStore } from "$lib/hotkeys/index.svelte";
  import { parseCombo, matchesCombo } from "$lib/hotkeys/combo";
  import { VoiceHoldMachine } from "$lib/voice/voice-hold";
  import { createLevelReader } from "$lib/voice/level-reader";
  import { onDestroy } from "svelte";

  let {
    onSend,
    onStop,
    streaming = false,
    disabled = false,
    placeholder,
  }: {
    /** 发送 —— 拿到的是**原始文本**（trim 由调用方做，组件不改内容） */
    onSend: (text: string) => void;
    onStop: () => void;
    /** 正在流式 —— 发送按钮变成停止按钮 */
    streaming?: boolean;
    disabled?: boolean;
    placeholder?: string;
  } = $props();

  const VOICE_CMD = "input.voiceInput";
  const store = getHotkeyStore();
  const machine = new VoiceHoldMachine();
  const reader = createLevelReader();

  let text = $state("");
  let el = $state<HTMLTextAreaElement | null>(null);
  /** 录音态：true = 蒙版显示、外圈随音量起伏 */
  let recording = $state(false);
  /** 平滑音量 0..1，驱动外圈 scale/opacity */
  let level = $state(0);

  const canSend = $derived(text.trim().length > 0 && !streaming && !disabled);
  /** 当前语音键位的可读文本（设置里改了会自动跟着变，供 aria/提示用） */
  const voiceKeyLabel = $derived(store.label(VOICE_CMD));

  /**
   * 命令执行体注册（wiring 契约要求：带 defaultCombo 必须有 registerHandler）。
   *
   * ⚠️ 这个 handler **不是**长按手势的触发路径 —— 全局派发器对 hold 命令跳过，
   *    它不会被 keydown 调用。真实触发是下面的 onVoiceKeyDown/onVoiceKeyUp，
   *    手势成立后直接走 begin/stop。注册它只为：
   *      ① wiring.test.ts / verifyHotkeyWiring 认得「这个命令有执行体」；
   *      ② 将来若有别的入口（命令面板）想触发语音，store.exec 有落点。
   */
  const unwire = store.registerHandler("input.voiceInput", () => {
    // 命令面板等外部入口触发：等价于一次「开始录音」，但没人松开时应能自动收尾——
    // 本阶段 A 无此入口，留 noop 语义（真实长按不经过这里）。
  });

  onDestroy(() => {
    unwire();
    reader.stop(); // 组件销毁时绝不漏一个开着的麦克风
  });

  /**
   * 自适应高度 —— 最小 1 行，最大 200px（约 8 行），超过就滚动。
   *
   * ⚠️ 必须先归零再量 `scrollHeight`：不归零的话设过一次高之后
   *    scrollHeight 只会变大不会变小（textarea 内容变短时高度卡住）。
   */
  function autosize() {
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 200)}px`;
  }

  function submit() {
    if (!canSend) return;
    onSend(text);
    text = "";
    // 清空后要重新量，否则停在旧高度
    queueMicrotask(autosize);
  }

  /** 这次 keydown 是否命中当前绑定的语音键（平台中立匹配，复用 combo.ts） */
  function isVoiceKey(e: KeyboardEvent): boolean {
    const combo = parseCombo(store.bindings[VOICE_CMD]);
    if (!combo) return false;
    return matchesCombo(e, combo, store.platform);
  }

  /** 在光标处插入一个普通空格（短按 = 打字），保持原输入不变 */
  function insertSpace() {
    if (!el || disabled) return;
    const start = el.selectionStart ?? text.length;
    const end = el.selectionEnd ?? start;
    text = text.slice(0, start) + " " + text.slice(end);
    queueMicrotask(() => {
      if (!el) return;
      el.setSelectionRange(start + 1, start + 1);
      autosize();
    });
  }

  /** 执行状态机吐出的动作 —— 组件只做 DOM/媒体，不做判断 */
  function apply(action: ReturnType<VoiceHoldMachine["handle"]>, e: KeyboardEvent) {
    switch (action.type) {
      case "none":
        return;
      case "prevent":
        // 先拦住空格上屏，否则长按到点时空格早已输入
        e.preventDefault();
        return;
      case "tap-space":
        insertSpace();
        return;
      case "record-start":
        e.preventDefault();
        recording = true;
        level = 0;
        void store.exec(VOICE_CMD); // 让外部监听也能感知「语音开始」（handler 是 noop）
        void reader.start((v) => (level = v));
        return;
      case "record-stop":
        reader.stop();
        recording = false;
        level = 0;
        if (action.fill) {
          // A 阶段 mock：固定文本覆盖输入框。B 阶段换成真 ASR tool 结果。
          text = t().chat.voiceMockResult;
          queueMicrotask(autosize);
        }
        return;
    }
  }

  function tick() {
    // 长按计时：每帧问状态机「到点了没」。只发 tick，判定在状态机里。
    const a = machine.handle({ type: "tick", at: performance.now() });
    if (a.type !== "none") {
      // tick 触发只可能是 record-start；用一个「合成 keydown」喂给 apply 的 prevent 分支不合适，
      // 这里直接内联执行（与 apply 的 record-start 同语义）。
      if (a.type === "record-start") apply(a, lastVoiceEvent);
    }
  }

  /** 记住最近一次语音 keydown，给 tick 触发的 apply 用（只需它的 prevent 语义） */
  let lastVoiceEvent: KeyboardEvent = new KeyboardEvent("keydown");

  function onVoiceKeyDown(e: KeyboardEvent) {
    // 非语音键照常交给原有 Enter 处理；语音键本身也能是 Enter 的冲突场景由绑定决定。
    const matched = isVoiceKey(e);
    const a = machine.handle({
      type: "keydown",
      at: performance.now(),
      matches: matched,
      repeat: e.repeat,
      isComposing: e.isComposing,
    });
    if (a.type !== "none") lastVoiceEvent = e;
    apply(a, e);
    if (a.type !== "none") return; // 语音键已接管，不再走 Enter 发送

    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  }

  function onVoiceKeyUp(e: KeyboardEvent) {
    const a = machine.handle({ type: "keyup", at: performance.now() });
    apply(a, e);
  }

  /** 失焦 / 页面隐藏：无条件收尾，绝不把麦克风挂在后台 */
  function onBlur() {
    apply(machine.handle({ type: "cancel" }), lastVoiceEvent);
  }

  $effect(() => {
    // 只在 pending 期间驱动 tick；用 rAF，组件销毁由 onDestroy 的 reader.stop 兜底，
    // 这里用一个标志在销毁时停循环。
    if (recording) return;
    // 状态是类实例字段（非 $state），effect 读不到它的变化 —— 用定时器持续轮询，
    // 成本极低（一个 setInterval），且短按/长按都在毫秒级被 keyup 终结。
  });

  let tickTimer = setInterval(() => {
    if (machine.state === "pending") tick();
  }, 32);
  onDestroy(() => clearInterval(tickTimer));
</script>

<div class="px-4 pb-4">
  <InputGroup.Root class="bg-card rounded-xl shadow-sm relative">
    <InputGroup.Textarea
      bind:ref={el}
      bind:value={text}
      {placeholder}
      rows={1}
      class="max-h-[200px] min-h-[52px] resize-none"
      oninput={autosize}
      onkeydown={onVoiceKeyDown}
      onkeyup={onVoiceKeyUp}
      onblur={onBlur}
      disabled={disabled}
      aria-label={voiceKeyLabel ? `${placeholder ?? ""} (${voiceKeyLabel})` : placeholder}
    />

    <!-- 录音蒙版：只覆盖输入框本体，零文字，居中麦克风 + 随音量起伏的外圈 -->
    {#if recording}
      <div
        class="bg-background/70 absolute inset-0 flex items-center justify-center rounded-xl backdrop-blur-sm"
        aria-hidden="true"
        data-testid="voice-recording-veil"
      >
        <div class="relative grid size-14 place-items-center">
          <!-- 外圈：transform/opacity 随音量，GPU 友好；scale 从 1 起，不塌成 0 -->
          <div
            class="border-primary absolute inset-0 rounded-full"
            style={`transform: scale(${(1 + level * 0.55).toFixed(3)}); opacity: ${(0.35 + level * 0.6).toFixed(3)}`}
          ></div>
          <!-- 核心麦克风 -->
          <div
            class="bg-primary text-primary-foreground grid size-10 place-items-center rounded-full"
          >
            <Mic class="size-5" />
          </div>
        </div>
      </div>
    {/if}

    <InputGroup.Addon align="inline-end">
      {#if streaming}
        <Button size="icon-sm" variant="secondary" onclick={onStop} aria-label={t().chat.stop}>
          <Square class="size-3.5" fill="currentColor" />
        </Button>
      {:else}
        <Button size="icon-sm" onclick={submit} disabled={!canSend} aria-label={t().chat.send}>
          <ArrowUp class="size-4" />
        </Button>
      {/if}
    </InputGroup.Addon>
  </InputGroup.Root>
</div>
