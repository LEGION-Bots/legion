/**
 * 待办面板的**底部提示条**（拖拽 / 移动之后的「已移到「X」· 撤销」）。
 *
 * ## 为什么是模块级单例，而不是 TodoPanel 里的一个 `$state`
 *
 * 现在有**两个**触发点：
 *   · `TodoPanel` —— 拖拽列表分组、条目右键「移动到 ▸」
 *   · `TodoDrawer` —— 抽屉里「列表」那一行的下拉（煊 2026-12-15 派单）
 *
 * 抽屉是 TodoPanel 的子组件 ⇒ 它碰不到面板里的局部 `$state`。
 * 两份各写一套不会报错，只会**某天一边有撤销、另一边没有** ——
 * 判据：同一逻辑只留一个入口（同 `agent-ids.svelte.ts` 的理由）。
 *
 * ## 渲染只有一处
 *
 * 模板（`.drag-toast`）留在 `TodoPanel` 里：它是 `position: fixed` + `z-index: 2001`，
 * **抽屉关掉之后仍然看得见** —— 在抽屉里把条目移到别的列表时，条目离开当前查询、
 * 抽屉会跟着关掉，而「已移到 X · 撤销」必须留在屏幕上。
 * ⇒ 提示不能活在抽屉里（那会跟着抽屉一起没）。
 *
 * ## 自动消失
 *
 * 带撤销的多留几秒：2.2s 不够人「读完 + 决定 + 移鼠标 + 点」。
 * 这里是**唯一**的超时定义 —— 两条超时都只在这个文件里。
 */

export type TodoToastData = {
  text: string;
  undo?: () => void | Promise<void>;
};

/** 不带撤销的超时 —— 拖拽那种「已经看见结果了」的提示，停久了反而挡事 */
export const TOAST_MS = 2200;
/** 带撤销的超时 —— 要留得下人「读完 + 决定 + 移鼠标 + 点」 */
export const TOAST_UNDO_MS = 6000;

let current = $state<TodoToastData | null>(null);
let timer: ReturnType<typeof setTimeout> | null = null;

/** 弹一条提示。再弹一条会**顶掉**上一条（不排队 —— 旧的一句已经没意义了）。 */
function show(text: string, undo?: () => void | Promise<void>): void {
  current = { text, undo };
  if (timer) clearTimeout(timer);
  timer = setTimeout(
    () => {
      current = null;
      timer = null;
    },
    undo ? TOAST_UNDO_MS : TOAST_MS,
  );
}

/**
 * 清掉提示并停掉计时器。
 *
 * ⚠️ 调用方（渲染它的那个组件）要**先把 `undo` 取出来再调这个** ——
 *    顺序反了回调里拿到的就是 null（原来 TodoPanel 里那条注释搬到了这儿）。
 */
function dismiss(): void {
  current = null;
  if (timer) {
    clearTimeout(timer);
    timer = null;
  }
}

/** 模块级单例 —— TodoPanel 渲染它，TodoDrawer 也能 `show()`。 */
export const todoToast = {
  get current(): TodoToastData | null {
    return current;
  },
  show,
  dismiss,
};
