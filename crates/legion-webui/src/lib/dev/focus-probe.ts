/**
 * 🔬 **输入框失焦探针** —— 真机专用，落盘到 `~/.legion/logs/`。
 *
 * ## 它要回答的问题
 *
 * > 「每次切 agent 聊天，输入框打一两个字就突然失焦，只留了一半在，
 * >   像是有个刷新机制延迟了一会把内容刷了。」（用户 2026-11-11 报障）
 *
 * 快通道（浏览器 + mock）里**复现不了** —— 试过全屏、收起右栏、切 agent、
 * 打字，焦点全程稳着。⇒ 差异只可能在真机的异步时序（真 IPC / 真数据加载）。
 *
 * ⇒ 这个探针不猜，只**记录现场**。判据：查不到的根因，是因为没看见；
 *   看见了就不用猜。
 *
 * ## 记录什么（每条都能否掉一个假设）
 *
 * | 事件 | 它排除/确认什么 |
 * |---|---|
 * | `ChatPane mounted` / `DESTROYED` | **重挂是失焦的第一嫌疑** —— 新 DOM 节点必然丢焦点 |
 * | `agents changed` | `view.agent` 变 null 的唯一来源（`deriveView` 里 `agents[0] ?? null`） |
 * | `view.agent` | `{#if !view.agent}` 是 ChatPane 销毁重建的**唯一门** |
 * | `switchDraft` | `take()` 是**取出即删** —— 重挂后再跑一次就会拿到空串清空输入框 |
 * | `setMarkdown` | 整篇替换 + **当时的调用栈和焦点状态** |
 * | `editor created/destroyed` | Milkdown 实例重建（比重挂更隐蔽） |
 * | `FOCUS()` | **代码主动抢焦点**（点击导致的 focus 不走这个补丁） |
 * | `focusout` / `focusin` | 焦点去哪了（`relatedTarget`） |
 * | `composition*` | **IME 被中断**的证据 —— 「只留一半」的最可能解释 |
 * | `keydown` | 打字的确切时刻，用来算「最后一次按键 → 失焦」的延迟 |
 *
 * ⚠️ **`sinceSwitch` 字段是关键** —— 用户说「延迟了一会儿」，
 * 它把每个事件换算成「距切 agent 多少毫秒」，延迟就不用量、直接读。
 *
 * ## 为什么用 `logInfo` 而不是 `console.log`
 *
 * 真机窗口没有地址栏、devtools 要手开，而用户复现一次就够珍贵了 ——
 * **日志必须自己落盘**。`logInfo` 走 `logWrite` IPC 由 Rust 单点写文件，
 * 跟 `legion-YYYY-MM-DD.jsonl` 里其它行同一个时钟、同一条流。
 *
 * ## ⚠️ 三条纪律（探针不能改变被观测的东西）
 *
 * 1. **只读不写** —— 不改 DOM、不改状态、不 `await`
 * 2. **永不抛** —— 探针把业务搞挂是最糟的结果
 * 3. **`import.meta.env.DEV` 之外是死代码** —— 生产构建里整块被摇掉
 */

import { logInfo } from "$lib/logger";

/** 只在 dev 开。生产构建里这个常量是 `false`，下面的函数体全被摇掉。 */
const ENABLED = import.meta.env.DEV;

/** 本次页面加载的标识 —— 一次复现 = 一个 run，读日志时按它分组 */
const RUN = Math.random().toString(36).slice(2, 8);

let seq = 0;
const T0 = performance.now();

/** 相对本页加载的毫秒数 */
function now(): number {
  return Math.round(performance.now() - T0);
}

/**
 * 切 agent 的时间基准。
 *
 * ⚠️ 用户说的「延迟了一会儿」是**主观时长**。把它变成数字靠这一对：
 *   `switchAt` = 用户点左栏那一刻；之后每条日志都带 `sinceSwitch`。
 */
let switchAt: number | null = null;
let switchTarget = "";

/** 标记「用户刚切了 agent」—— 由 `ChatPane` 的切换 effect 调。 */
export function probeSwitch(agentId: string): void {
  if (!ENABLED) return;
  switchAt = performance.now();
  switchTarget = agentId;
  probe("switch", { to: agentId });
}

/** 把 DOM 元素写成 `TAG.firstClass.second` —— 够认人，又不刷屏 */
function who(el: Element | null | undefined): string {
  if (!el) return "null";
  const cls = String((el as HTMLElement).className || "")
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .join(".");
  return cls ? `${el.tagName}.${cls}` : el.tagName;
}

/** 当前焦点的快照 —— 每次记录都带上，省得事后拼时间轴 */
export function focusSnapshot(): Record<string, unknown> {
  const a = document.activeElement;
  return {
    active: who(a),
    activeIsBody: a === document.body,
    hasFocus: document.hasFocus(),
    /** 选区在哪个节点里（判断「焦点还在但选区跑了」这种） */
    selIn: (() => {
      try {
        const s = window.getSelection();
        const n = s?.anchorNode;
        return n ? who(n.nodeType === 3 ? n.parentElement : (n as Element)) : "none";
      } catch {
        return "err";
      }
    })(),
  };
}

/**
 * 写一条探针日志。
 *
 * ⚠️ **永不抛、永不 await**（见文件头纪律）。`log()` 内部已经吞掉失败，
 * 这里再包一层只是防「fields 里有不可序列化的东西」把调用点搞挂。
 */
export function probe(ev: string, fields: Record<string, unknown> = {}): void {
  if (!ENABLED) return;
  try {
    logInfo(`[focus-probe] ${ev}`, {
      probeRun: RUN,
      seq: ++seq,
      t: now(),
      /** 距切 agent 多少毫秒 —— null = 还没切过 */
      sinceSwitch: switchAt === null ? null : Math.round(performance.now() - switchAt),
      switchTarget: switchTarget || null,
      ...fields,
      ...focusSnapshot(),
    });
  } catch {
    /* 探针不许搞事 */
  }
}

/**
 * 把一段文本压成「能看出是什么内容、又不刷屏」的预览。
 *
 * ⚠️ 必须**带上长度** —— 「空串」和「只剩前两个字」是两种完全不同的病因
 * （前者是 `setMarkdown("")` 清空，后者是 IME 被中断），光看预览分不出来。
 * `JSON.stringify` 会把换行显示成 `\n`，一眼能看出尾巴干不干净。
 */
export function preview(text: string, max = 24): string {
  const shown = text.length > max ? `${text.slice(0, max)}…` : text;
  return `${JSON.stringify(shown)} (len=${text.length})`;
}

/** 调用栈 → 一行（只取前 6 帧，够定位调用点） */
export function stackLines(depth = 6): string {
  try {
    return (new Error().stack || "")
      .split("\n")
      .slice(2, 2 + depth)
      .map((l) => l.trim().replace(/^at\s+/, ""))
      .join(" <- ");
  } catch {
    return "no-stack";
  }
}

/**
 * 装全局监听 —— **在 `App.svelte` 的 `onMount` 里调一次**。
 *
 * 装的全是**只读**监听：补丁 `focus()`（记录谁抢焦点）、focus 进出、
 * IME composition、键盘。不阻止任何默认行为。
 */
export function installFocusProbe(): void {
  if (!ENABLED) return;

  /**
   * ⭐⭐ **补丁 `HTMLElement.prototype.focus`** —— 这是抓「谁抢了焦点」的唯一手段。
   *
   * 关键判据：**用户点击导致的 focus 不走这个补丁**（那是浏览器内部行为），
   * 所以这里记到的每一条都是**代码主动调的** —— 正好是我们要揪的凶手。
   *
   * 已知的正当调用点（别当 bug 看）：
   *   - `MarkdownInput.clear()` 发送后重新聚焦
   *   - `insertImage` / `insertAttachment` / `insertText` 插完聚焦
   *   - `modalTrap.attach()` 浮层打开时落焦点
   */
  const origFocus = HTMLElement.prototype.focus;
  HTMLElement.prototype.focus = function patchedFocus(
    this: HTMLElement,
    ...args: Parameters<HTMLElement["focus"]>
  ) {
    probe("FOCUS()", { on: who(this), stack: stackLines(6) });
    return origFocus.apply(this, args);
  };

  document.addEventListener(
    "focusin",
    (e) => probe("focusin", { on: who(e.target as Element) }),
    true,
  );

  document.addEventListener(
    "focusout",
    (e) => {
      const fe = e as FocusEvent;
      probe("focusout", {
        from: who(e.target as Element),
        /** `relatedTarget` = 焦点要去哪。null 常见于「焦点掉到 body」 */
        next: who(fe.relatedTarget as Element | null),
      });
      /*
       * ⭐ 「掉到 body」是**失焦症状**的典型形状（用户能感知的那种）。
       * 单独打一条，方便直接 grep 这一种。
       */
      if (!fe.relatedTarget) probe("FOCUS-LOST-TO-BODY", { from: who(e.target as Element) });
    },
    true,
  );

  /*
   * ⭐⭐ IME composition —— 「打了一半只剩一半」最可能的解释。
   *
   * 拼音还没上屏时焦点离开 contenteditable ⇒ 浏览器立刻终止 composition
   * ⇒ 没上屏的拼音凭空消失、已上屏的字留下。**这正是「只留了一半」的形状**。
   * 所以 start 和 end 都要记，还要记**被中断**（有 start 没 end）那种。
   */
  let composing = false;
  document.addEventListener(
    "compositionstart",
    (e) => {
      composing = true;
      probe("COMPOSITION-START", { on: who(e.target as Element) });
    },
    true,
  );
  document.addEventListener(
    "compositionend",
    (e) => {
      composing = false;
      probe("COMPOSITION-END", { on: who(e.target as Element) });
    },
    true,
  );

  document.addEventListener(
    "keydown",
    (e) => {
      /*
       * 只记**落在输入框里**的键 —— 全局键盘会把侧栏快捷键等噪音一起带进来。
       * `isComposing` 是关键：它说「这一下还没上屏」。
       */
      const t = e.target as HTMLElement | null;
      const inEditor = !!t?.closest?.(".ProseMirror, .lg-plain");
      if (!inEditor) return;
      probe("keydown", {
        key: e.key,
        isComposing: e.isComposing,
        composing,
        valueLen: (t?.textContent || "").length,
      });
    },
    true,
  );

  /*
   * ⭐⭐ **`beforeinput` / `input`** —— 这两个比 `keydown` 覆盖得更全。
   *
   * `keydown` 只代表「敲了一个键」，而这些输入**不走键盘**：
   *   - 输入法上屏（IME 走 `insertCompositionText`）
   *   - 粘贴 / 拖拽插入
   *   - 程序化插入（`tr.insertText`）
   * ⇒ 要量「最后一次输入 → 失焦」的延迟，必须挂在 `input` 上，
   *   否则中文用户一个 `input` 都记不到（这是本轮真的差点踩到的坑：
   *   CDP 的 `Input.insertText` 不派发 `keydown`，实测日志里一条 keydown 都没有）。
   */
  document.addEventListener(
    "beforeinput",
    (e) => {
      const t = e.target as HTMLElement | null;
      if (!t?.closest?.(".ProseMirror, .lg-plain")) return;
      const ie = e as InputEvent;
      probe("beforeinput", {
        inputType: ie.inputType ?? null,
        data: ie.data ?? null,
        isComposing: ie.isComposing ?? null,
      });
    },
    true,
  );

  document.addEventListener(
    "input",
    (e) => {
      const t = e.target as HTMLElement | null;
      if (!t?.closest?.(".ProseMirror, .lg-plain")) return;
      const ie = e as InputEvent;
      probe("input", {
        inputType: ie.inputType ?? null,
        data: ie.data ?? null,
        /** ⚠️ 这个数字就是「当时编辑器里到底有几个字」—— 跟失焦后的长度一比，就知道丢了几个 */
        valueLen: (t?.textContent || "").length,
      });
    },
    true,
  );

  /*
   * ⭐ 窗口尺寸 —— 档位判定完全由窗口宽决定（`large` ≥ 1008），
   * 而中/小档右栏工作台会变浮层（`modalTrap` 带焦点陷阱）。
   * 所以「用户当时窗口多大」是必须记的上下文，不然日志解释不了。
   */
  probe("probe-installed", {
    innerWidth: window.innerWidth,
    innerHeight: window.innerHeight,
    devicePixelRatio: window.devicePixelRatio,
    userAgent: navigator.userAgent,
  });

  window.addEventListener("resize", () => {
    probe("window-resize", { innerWidth: window.innerWidth, innerHeight: window.innerHeight });
  });

  /*
   * 全局兜底：dev 句柄。用户在真机上不方便开 devtools 时，
   * 可以让 agent 通过别的方式读；留着也不花钱。
   */
  (window as unknown as { __focusProbe?: unknown }).__focusProbe = {
    run: RUN,
    dump: () => ({ run: RUN, seq, t: now(), focus: focusSnapshot() }),
  };
}
