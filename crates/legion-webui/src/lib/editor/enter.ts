/**
 * Enter 的语义判定 —— **纯函数，两个内核共用一份**。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么要抽出来
 * ══════════════════════════════════════════════════════════════
 * 项目有两个输入内核（rich = ProseMirror，plain = textarea），
 * 之前 Enter 的语义**写了两遍**（`plugins.ts` 的插件里 + `MarkdownInput.svelte`
 * 的 `onPlainKeydown` 里），靠注释「必须保持一致」来约束。
 *
 * 那等于**同一份判据有两个事实源** —— 加第四档时必然只改一处，
 * 用户换个内核手感就变了（而且很难发现：两个输入框平时不会同时出现在眼前）。
 *
 * ⇒ 判据搬到这里，两个内核只负责**执行**副作用（preventDefault / 发送 / 换行）。
 *
 * ⚠️ 纯函数 —— 不读 Date.now()、不碰 DOM、不看编辑器状态。
 *    时间、内容有无都由调用方传进来，这样才能单测到「400ms 边界」这类东西。
 */

/**
 * Enter 的语义档位。
 *
 * ⚠️ **顺序有意义**：从"最容易误发"到"最不容易误发"。
 *    设置界面的单选项按这个顺序排，用户看到的就是一条"安全刻度"。
 */
export type SubmitMode = "send" | "cmd-enter" | "double-enter" | "newline";

/**
 * 双击 Enter 的判定窗口。
 *
 * - 太快（< 250ms）：真人按不出来（尤其是键盘回弹慢的薄膜键盘）
 * - 太慢（> 600ms）：两次独立的「我想换行」会被误判成一次「我要发送」
 *
 * ⚠️ 400ms 是**调出来的不是算出来的**（跟动效时长同一类）。
 *    如果要改，改这里一处 —— 两个内核读的是同一个常量。
 */
export const DOUBLE_ENTER_MS = 400;

/** keydown 事件里我们关心的字段（结构化，方便单测构造） */
export type EnterInput = {
  key: string;
  shiftKey: boolean;
  metaKey: boolean;
  ctrlKey: boolean;
  /** IME 选字中 */
  isComposing: boolean;
  /** IME 触发的 keydown 恒为 229（VK_PROCESS），物理键永远不会 */
  keyCode: number;
};

export type EnterOptions = {
  mode: SubmitMode;
  /** 上一次「可能是双击第一下」的 Enter 时间戳（ms）；0 = 没有待判定的一次 */
  lastEnterAt: number;
  /** 当前时间（调用方传，纯函数不读时钟） */
  now: number;
  /**
   * 单行输入框（`<input>`）—— 没有换行可插。
   * 影响两处：Shift+Enter 不再"换行"、双击的第一下也没有视觉反馈。
   */
  singleLine: boolean;
  /** 当前内容是否非空（只有双击判定要用；序列化开销可接受，Enter 不是高频事件） */
  hasContent: boolean;
};

/**
 * 一次 keydown 该怎么处理。
 *
 * - `submit`  —— 发送，调用方必须 `preventDefault()` 且**不要**再插换行
 * - `newline` —— 不拦，让默认行为插换行（单行输入框里等于"什么都不做"）
 * - `ignore`  —— 不是我们要管的键（非 Enter / IME 选字）
 */
export type EnterDecision = "submit" | "newline" | "ignore";

export type EnterResult = {
  decision: EnterDecision;
  /** 下一次调用时要传回来的 `lastEnterAt`（**必须写回**，否则双击永远判不出来） */
  nextLastEnterAt: number;
};

/**
 * 判定一次 Enter。
 *
 * ⚠️ **判断顺序不能改**：
 *    1. 不是 Enter ⇒ 走开（否则会拦掉所有按键）
 *    2. IME 选字 ⇒ 走开（**必须在双击判定之前** —— 中文用户打两下字就被发出去，
 *       这是最严重的回归；见下面 IME 段的说明）
 *    3. 才是档位语义
 */
export function decideEnter(e: EnterInput, opts: EnterOptions): EnterResult {
  const { mode, lastEnterAt, now, singleLine, hasContent } = opts;

  // ① 不是 Enter：不管
  if (e.key !== "Enter") {
    return { decision: "ignore", nextLastEnterAt: lastEnterAt };
  }

  /**
   * ② 中文输入法选字时按回车**不能发送**。
   *
   * macOS WKWebView 有已知 bug（WebKit #165004）：`compositionend` 在 Enter keydown
   * **之前**触发 ⇒ `e.isComposing` 已是 false，单看它会漏。
   * 所以照 ides 的做法上**双保险**：`isComposing` + `keyCode === 229`。
   *
   * （`keyCode` 虽已废弃，但 IME 触发的 keydown 恒为 229（VK_PROCESS），
   *   物理键永远不产生这个值 —— 是跨平台可靠信号。）
   *
   * ⚠️⚠️ 这一段**必须在档位判断之前**，尤其是 `double-enter` 的计时判定之前。
   *      放错位置 ⇒ 中文用户选字时按两下回车 = 消息发出去。踩过就是数据丢失级的 bug。
   */
  if (e.isComposing || e.keyCode === 229) {
    return { decision: "ignore", nextLastEnterAt: lastEnterAt };
  }

  // ③ 档位语义
  if (mode === "newline") {
    // 什么都拦 —— Enter 永远是换行，发送只能点按钮
    return { decision: "newline", nextLastEnterAt: 0 };
  }

  if (mode === "send") {
    // 单行输入框 Shift+Enter 也没有换行可插 ⇒ 一律提交（跟旧行为一致）
    if (e.shiftKey && !singleLine) {
      return { decision: "newline", nextLastEnterAt: 0 };
    }
    return { decision: "submit", nextLastEnterAt: 0 };
  }

  if (mode === "cmd-enter") {
    if (!(e.metaKey || e.ctrlKey)) {
      return { decision: "newline", nextLastEnterAt: 0 };
    }
    return { decision: "submit", nextLastEnterAt: 0 };
  }

  if (mode === "double-enter") {
    // Shift+Enter 永远换行（跟 send 档一致）—— 给「想换行但不想等」的人一个确定出口
    if (e.shiftKey && !singleLine) {
      return { decision: "newline", nextLastEnterAt: 0 };
    }

    const isSecond = lastEnterAt > 0 && now - lastEnterAt < DOUBLE_ENTER_MS;

    if (isSecond) {
      /**
       * ⚠️ 空内容时不吞这次 Enter。
       *
       * 场景：刚发完一条，用户紧接着按 Enter（想换行 / 手滑）。
       * 若此时仍 `preventDefault()`，用户会看到「按了没反应」—— 比误发还困惑。
       * ⇒ 内容为空就当它是"第一次"，正常换行。
       */
      if (!hasContent) {
        return { decision: "newline", nextLastEnterAt: 0 };
      }
      return { decision: "submit", nextLastEnterAt: 0 };
    }

    // 第一次：正常换行，并记下时刻等第二下
    return { decision: "newline", nextLastEnterAt: now };
  }

  // 兜底（类型上不可达，但别让新增档位静默变成"永远换行"）
  return { decision: "newline", nextLastEnterAt: 0 };
}

/**
 * 档位的展示顺序与元信息 —— 设置界面照这个渲染。
 *
 * ⚠️ 放在这里而不是组件里：**档位清单和判定逻辑住一起**，
 *    加一档时改一个文件就够，不会出现"判定支持了但设置里选不到"。
 */
export const SUBMIT_MODE_ORDER: readonly SubmitMode[] = [
  "send",
  "cmd-enter",
  "double-enter",
  "newline",
] as const;

/**
 * 默认档位。
 *
 * ⚠️ **保持 `send`** —— 这是**现状**（聊天 / 待办一直是回车直发）。
 * 改默认值等于改变所有人的现有手感，不该夹在"加设置项"这件事里偷偷做。
 * （煊 2026-11-09：他本人总误触，但改不改默认值要他单独拍板。）
 */
export const DEFAULT_SUBMIT_MODE: SubmitMode = "send";

/**
 * 存储键。
 *
 * ⚠️ 带 `legion.` 前缀，跟 `legion.theme` / `legion.reportEnter` 同一族
 *    （将来清理/迁移按前缀扫）。
 */
export const SUBMIT_MODE_KEY = "legion.submitMode";

/**
 * 把存储里的原始字符串解析成合法档位。
 *
 * 判据：**垃圾值一律归默认，不抛错** ——
 * 存储可能被手改、被旧版本写过、被别的分支污染过。
 * 一个坏字符串不该让输入框打不出字。
 *
 * 同族：`parseEnterAnimation`（appearance/enter.ts）。
 */
export function parseSubmitMode(raw: string | null | undefined): SubmitMode {
  if (raw && (SUBMIT_MODE_ORDER as readonly string[]).includes(raw)) {
    return raw as SubmitMode;
  }
  return DEFAULT_SUBMIT_MODE;
}
