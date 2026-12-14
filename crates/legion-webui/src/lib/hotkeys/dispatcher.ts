/**
 * 全局 keydown 派发 —— 把按键变成命令。
 *
 * ```
 * keydown  →  resolve 出命中哪个命令  →  exec(id)  →  消费方注册的函数
 * ```
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么挂在 window 上（而不是每个组件自己听）
 * ══════════════════════════════════════════════════════════════
 *
 * 「每个组件自己听 keydown」正是要治的病 —— 55 处各写各的，
 * 用户改了键没有任何一处知道该跟着变。
 * 现在**只有这一处**听，其余全是 `registerHandler`。
 *
 * ⚠️ 事件顺序：用**冒泡**阶段而不是捕获阶段。
 * 捕获阶段会在组件处理之前抢走事件 —— 那会破坏组件自身的交互
 * （输入框的方向键、菜单的 Escape 等）。
 */

import { parseCombo, matchesCombo, shouldHandle } from "./combo";
import { COMMANDS } from "./registry";
import { getHotkeyStore } from "./index.svelte";

/**
 * 事件级的门禁输入 —— 只要这两个字段，不依赖 `KeyboardEvent`。
 *
 * ⚠️ 故意不接 `KeyboardEvent`：那样测试就必须造 DOM 事件
 * （`new KeyboardEvent(...)` 要 `window` / `jsdom`），而这两个字段
 * 完全是纯数据。抽出来才能在 node 环境里直接测。
 */
export type KeyGateInput = {
  /** `KeyboardEvent.repeat` —— 是否为「按住不放」的重复派发 */
  readonly repeat: boolean;
};

/**
 * ⭐ **事件级的门：这个 keydown 该不该进入命令派发**（issue #739）
 *
 * 两道，顺序有意义：
 *
 * 1. **`e.repeat`** —— 按住不放时 OS 每 ~30ms 派一次 `keydown`。
 *    对中断闸来说这是致命的：第 1 次 arm、第 ~24 次（还在 1s 内）就 fire
 *    ⇒ **按住一秒会自己把自己确认掉**，闸对键盘等于不存在。
 * 2. **录制中** —— 否则用户录 `Mod+K` 会立刻触发那个命令。
 *
 * ⚠️ 第 1 道是**全局**的（对所有命令生效），不是只给中断开的。
 *    对 `panel.toggleSidebar` 也是修复：以前按住 `Ctrl+B` 会一秒翻转侧栏几十次。
 *
 * ⚠️ 负向验证：把 `if (e.repeat)` 删掉，`dispatcher.test.ts` 里
 * **「按住不放不派发」**那条必须变红。它咬的就是 #739 那个坑。
 */
export function shouldDispatchKey(e: KeyGateInput, recording: boolean): boolean {
  if (e.repeat) return false;
  if (recording) return false;
  return true;
}

/**
 * 命令级门禁：`hold` 命令不交给全局派发器（issue #1490 语音输入）。
 *
 * ⚠️ 抽成纯函数才能单测 —— 它挡的是「裸键 Space 绑上去后在输入框外
 *    被全局吞掉 + 触发一次 keydown 即结束」这类与本地长按冲突的行为。
 *    语音的触发归 PromptInput 的 keydown/keyup 手势，键位仍进注册表可改。
 */
export function isGloballyDispatchable(cmd: { hold?: boolean }): boolean {
  return !cmd.hold;
}

/** 一个已注册的监听器（返回解除函数，给组件 onDestroy 用） */
export type Unlisten = () => void;

/**
 * 启动全局监听。**整个应用只调一次**（在 `main.ts` / 根组件挂载时）。
 *
 * 返回解除函数（主要给测试用；真应用活到进程结束）。
 */
export function installHotkeyDispatcher(): Unlisten {
  const store = getHotkeyStore();

  function onKeyDown(e: KeyboardEvent) {
    /*
     * ⚠️⚠️ 两道事件级门禁（按住不放 / 录制中）—— 判据在 `shouldDispatchKey` 里，
     * 那里才能单测。这一行看起来只是 `if`，但它是**选「快捷键也加闸」之后
     * 唯一挡住「按住一秒自己确认自己」的东西**。
     */
    if (!shouldDispatchKey(e, recordingDepth > 0)) return;

    const activeEl = document.activeElement;

    for (const cmd of COMMANDS) {
      // 本地手势命令（长按语音等）不在这里派发：它们要 keyup 才能判定，
      // 全局 keydown 即触发会既吞键又永远只触发「按下」那一半。
      if (!isGloballyDispatchable(cmd)) continue;

      const raw = store.bindings[cmd.id];
      const combo = parseCombo(raw);
      if (!combo) continue;

      if (!matchesCombo(e, combo, store.platform)) continue;

      // ⚠️ 裸键在输入框里要让路（否则打字的 `n` 会变成「新会话」）
      if (!shouldHandle(e, combo, activeEl)) continue;

      /*
       * ⚠️⚠️ **没有执行体就不碰这个事件**（issue #741）
       *
       * 以前这里直接 `preventDefault()` + `exec()` —— `exec()` 找不到执行体就静默返回，
       * 结果是「按键被吞掉，什么都不发生」，而且浏览器的默认行为也没了。
       *
       * 现在的契约：**没执行体 = 这个键不存在** ⇒ 让事件继续走。
       *
       * ⚠️ 代价是「忘了注册」变得完全不可观测 —— 所以必须配两道防线（不是可选）：
       *   · `verifyHotkeyWiring()` —— 启动后 console.error 点名
       *   · `wiring.test.ts` —— 扫源码，带键位无注册就红
       * 两者缺一，这一行就是「盖住 bug」。
       */
      if (!store.hasHandler(cmd.id)) continue;

      e.preventDefault();
      e.stopPropagation();
      // ⚠️ 不 await —— 命令可能是异步的（读文件之类），
      // 但事件处理不该等它，否则界面会卡
      void store.exec(cmd.id);
      return; // 一个按键只触发一个命令（第一个命中的赢）
    }
  }

  window.addEventListener("keydown", onKeyDown, false); // false = 冒泡阶段
  return () => window.removeEventListener("keydown", onKeyDown, false);
}

/**
 * 录制深度计数 —— 录制期间暂停派发。
 *
 * 用**计数**而不是布尔：设置界面可能有多个录制器（同一个键在两个地方录），
 * 布尔会被后关闭的那个错误清掉。
 */
let recordingDepth = 0;

/**
 * 开始录制：暂停全局派发。
 *
 * ⚠️ 必须在录制器上 `try/finally` 确保调用 `endRecording` ——
 * 漏了会让整个应用的快捷键永久失效（很难查的 bug）。
 */
export function beginRecording(): void {
  recordingDepth++;
}

export function endRecording(): void {
  recordingDepth = Math.max(0, recordingDepth - 1);
}

/** 现在是不是在录制（给 UI 判断用） */
export function isRecording(): boolean {
  return recordingDepth > 0;
}

/**
 * ⭐ **启动自检：带键位却没有执行体的命令**（issue #741）。
 *
 * ## 为什么要它
 *
 * 2026-11-11 `2288c0a`（App2 转正）删了旧 `App.svelte`，里面四个与热键相关的调用
 * （`initHotkeys` / `installHotkeyDispatcher` / 两个 `registerHandler`）
 * **没迁到新壳**。结果：`Mod+.` 和 `Mod+,` 键位在设置里显示得好好的，
 * 按下去什么也不发生 —— 而且**没任何报错**，因为它们本来就是「不存在」。
 *
 * 那次是靠人隔 9 天看代码才发现的。靠人记不可靠，所以把这件事变成启动时的一句报错。
 *
 * ## 什么时候调
 *
 * 组件级 handler（`HotkeyHost`)注册在 `mount()` 里，所以**必须在 mount 之后**调。
 * 目前由 `App.svelte` 的 `onMount` 同步段调（它在壳里，每次挂载都会跑到）。
 *
 * ⚠️ **换壳的注意**：新壳如果不调它，本函数就永远不会跑 ——
 * 好在 `wiring.test.ts` 是静态扫描，不依赖任何运行时调用，能先报。（两道不能互相代替）
 *
 * @returns 缺执行体的命令 id（空数组 = 全接好了）
 */
export function findUnwiredCommands(): string[] {
  const store = getHotkeyStore();
  return COMMANDS.filter((c) => {
    // 只看**当前真绑了键**的命令：没绑的本来就不该有执行体
    if (!store.bindings[c.id]) return false;
    // hold 命令也要有执行体（组件在手势成立时 store.exec 调它），门禁不放宽
    return !store.hasHandler(c.id);
  }).map((c) => c.id);
}

/**
 * 跑一次自检并在控制台点名。
 *
 * ⚠️ 用 `console.error` 而不是 `warn`：`main.ts` 里 `installLogger()` 只把
 * `error` / `warn` 都落到日志，但 `error` 在 DevTools 里不会被「默认潦过」。
 *
 * @returns 同上（方便测试与将来接 UI 提示）
 */
export function verifyHotkeyWiring(): string[] {
  const missing = findUnwiredCommands();
  if (missing.length > 0) {
    /*
     * ⚠️ 这里**刻意写成一条不断的模板字符串**，不用 `+` 拼两行。
     *
     * `scripts/check-i18n.mjs` 认「多行 console 调用」的判据是
     * 「上一行以 `console.xxx(` 结尾」—— 它不做括号配对。
     * 所以 `+` 拼接的**第二行**会被当成 UI 文案报硬编码（实测过）。
     * 与其加 `i18n-exempt`，不如写成它认得的形状：这条日志本来就该是一句。
     */
    console.error(
      `[hotkeys] 这些命令带着键位但**没有执行体**，按了不会发生任何事：${missing.join(", ")}。来源多半是「接线丢了」—— 去 registry.ts 看 defaultCombo，去 main.ts / HotkeyHost.svelte 找 registerHandler（issue #741）。`,
    );
  }
  return missing;
}
