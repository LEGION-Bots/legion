/**
 * ⭐ **代码块的「复制」按钮**（2026-11-30，煊要的那个「常见功能」）。
 *
 * ══════════════════════════════════════════════════════════════
 * 分工：渲染期出壳，这里只管行为和文案
 * ══════════════════════════════════════════════════════════════
 *
 * | 谁 | 干什么 | 为什么 |
 * |---|---|---|
 * | `render-bubble.ts` 的 `codeWrap` | 产出 `.md-code` + `<button data-code-copy>` | 结构跟代码同一批 innerHTML，流式时零额外 DOM 操作 |
 * | **本文件** | 补 i18n 文案 / 委托点击 / 反馈态 | i18n 不能进纯函数渲染器（换语言要立刻生效） |
 *
 * ⚠️ **不重复插按钮**：`sweep` 只认已经存在的 `[data-code-copy]`，不创建任何节点。
 *    `{@html}` 每次更新都会重建整个子树 —— 注入型方案要每帧插 60 个按钮，
 *    渲染期方案是 0。
 *
 * ──────────────────────────────────────────────────────────────
 * 复制的**是 `textContent`，不是 `innerHTML`**（这条要用变异测试守）
 * ──────────────────────────────────────────────────────────────
 *
 * 高亮后的 `<code>` 里全是 `<span class="hljs-keyword">`。取 `innerHTML`
 * ⇒ 粘出来是 `<span class="hljs-keyword">fn</span> main()` —— 用户拿到的是标记，不是代码。
 * `textContent` 把所有 span 拍平回原文，**换行也还在**（`<pre>` 里的 `\n` 是文本节点）。
 *
 * 反过来也有一条：`textContent` 拿到的是**渲染后的空白**，跟 markdown 源码可能有
 * 一两个尾随换行之差 —— 那是可接受的（用户要的是代码，不是围栏语法）。
 *
 * ──────────────────────────────────────────────────────────────
 * 反馈必须能表达失败（`$lib/ui/clipboard.ts` 踩过的坑）
 * ──────────────────────────────────────────────────────────────
 *
 * `copyText` 有三层兜底 + 超时，仍可能返回 `ok: false`（用户拒了权限）。
 * 这时**必须让按钮变出不同的样子**，不能一律打勾 —— 「按钮说复制好了、剪贴板是空的」
 * 比没这个功能更伤。
 */

import { copyText } from "$lib/ui/clipboard";

/** 按钮的标记属性（渲染期写死，两侧唯一契约） */
export const CODE_COPY_MARK = "data-code-copy";

/** 反馈态停留多久（图标变勾 / 变感叹号之后就复原） */
export const COPY_FEEDBACK_MS = 1400;

/** 文案由调用方每次现读（切语言后旧闭包不外泄） */
export type CodeCopyLabels = {
  copy: string;
  copied: string;
  copyFailed: string;
};

/** 按钮当前该显示什么 */
type Feedback = "copied" | "failed" | null;

export function attachCodeCopy(
  root: HTMLElement,
  getText: () => CodeCopyLabels,
): {
  /** 解绑监听（组件卸载时调） */
  dispose: () => void;
  /** 手动重扫（`{@html}` 更新后调）—— 只补文案，不建节点 */
  sweep: () => void;
} {
  /**
   * 每个按钮自己的复原定时器。
   *
   * ⚠️ 用 WeakMap 而不是按钮上的字段：按钮是 `{@html}` 重建的，
   *    强引用表会随消息越积越大（流式时每帧 60 个）。
   */
  const timers = new WeakMap<HTMLButtonElement, ReturnType<typeof setTimeout>>();

  /**
   * 把按钮写成某个反馈态。`null` = 回到默认（复制图标 + 「复制」文案）。
   *
   * ⚠️ `title` 和 `aria-label` **一起改** —— 只改 title 的话读屏用户
   *    永远听不到「复制失败」。
   */
  const setState = (btn: HTMLButtonElement, state: Feedback): void => {
    const { copy, copied, copyFailed } = getText();
    if (state === null) {
      delete btn.dataset.state;
      btn.title = copy;
      btn.setAttribute("aria-label", copy);
      return;
    }
    btn.dataset.state = state;
    const text = state === "copied" ? copied : copyFailed;
    btn.title = text;
    btn.setAttribute("aria-label", text);
  };

  /**
   * 取出这个按钮所在代码块的**纯文本**。
   *
   * ⚠️ 必须限定在 `btn.closest(".md-code")` 之内 —— 一条消息里可能有 10 个代码块，
   *    用 `root.querySelector("pre")` 会**一律复制第一个**（看着能用，错得无声）。
   */
  const textOf = (btn: HTMLElement): string | null => {
    const wrap = btn.closest(".md-code");
    if (!wrap) return null;
    const code = wrap.querySelector("pre > code") ?? wrap.querySelector("pre");
    return code?.textContent ?? null;
  };

  const onClick = (e: Event): void => {
    const target = e.target as Element | null;
    const btn = target?.closest?.(`[${CODE_COPY_MARK}]`) as HTMLButtonElement | null;
    if (!btn || !root.contains(btn)) return;
    // 按钮在 `<pre>` 外面，但同一张卡里；别让点击冒到 link-click 那条委托上
    e.preventDefault();

    const text = textOf(btn);
    // 空代码块：复制空串是糊弄人（按钮什么也不做，但仍给失败反馈）
    if (!text) {
      setState(btn, "failed");
      return;
    }

    void copyText(text).then((r) => {
      /**
       * ⚠️ 元素可能已经被 `{@html}` 冲掉（流式还在跑，用户抢先点了）。
       *    往一个已卸载的按钮上写状态不会报错，但会让定时器白活 1.4s。
       */
      if (!btn.isConnected) return;

      setState(btn, r.ok ? "copied" : "failed");

      const prev = timers.get(btn);
      if (prev !== undefined) clearTimeout(prev);
      timers.set(
        btn,
        setTimeout(() => {
          timers.delete(btn);
          if (btn.isConnected) setState(btn, null);
        }, COPY_FEEDBACK_MS),
      );
    });
  };

  root.addEventListener("click", onClick);

  /**
   * 补文案。**幂等**：已经有 feedback 的（`data-state` 在）不覆盖 ——
   * 否则流式期间每一帧都会把「已复制」刷回「复制」。
   */
  const sweep = (): void => {
    for (const btn of root.querySelectorAll<HTMLButtonElement>(`[${CODE_COPY_MARK}]`)) {
      if (!btn.dataset.state) setState(btn, null);
    }
  };
  sweep();

  return {
    dispose: () => {
      root.removeEventListener("click", onClick);
      /**
       * 还在飞的那些定时器：回调里有 `isConnected` 兜底，不清理也不会出错。
       * 但卸载时**当前子树**里的按钮能清就清（少一堆白跑的 timers）。
       */
      for (const btn of root.querySelectorAll<HTMLButtonElement>(`[${CODE_COPY_MARK}]`)) {
        const t = timers.get(btn);
        if (t !== undefined) {
          clearTimeout(t);
          timers.delete(btn);
        }
      }
    },
    sweep,
  };
}
