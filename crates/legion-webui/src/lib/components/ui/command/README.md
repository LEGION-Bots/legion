# `ui/command` —— 为什么它是手搓的

⚠️ `AGENTS.md:193` 写着「⛔ 不手搓控件 —— 先查 shadcn 有没有现成的；确要手搓，先征得煊同意」。

这批组件**确实是手搓的**，所以这份文档是那条「先征得同意」的凭据（#4，征询 2026-11-23）。

## 查过了，现成的用不上

| 查了什么 | 结果 |
|---|---|
| `bits-ui` 2.21 有没有 Command 原语 | ✅ 有，`bits-ui/dist/bits/command/*`，零新依赖 |
| shadcn-svelte 的 `command/` 薄皮 | 就是 bits-ui 的薄皮 + class |

问题不在「有没有」，在**焦点模型**。

`Command.Root` 的键盘导航绑在它自己的元素上：

```js
// bits-ui/dist/bits/command/command.svelte.js:974
props = $derived.by(() => ({
    role: "application",
    tabindex: -1,
    onkeydown: this.onkeydown,   // ← 绑在 root 元素
    ...
}))
```

而 #4 定的是 **A1 形态**（issue 第 4 节那张表：`/` `@` 补全「就在输入框里，光标不动」）：

- 用户按 `/` 之后**接着打字**，字符要进聊天输入框 —— 焦点不能挪走
- 焦点不在面板里 ⇒ 面板元素的 `onkeydown` **永远不触发**

⇒ bits-ui 的导航能力在这个形态下是死的。要用它只有两条路，都不行：

1. 打开面板时把焦点搬进去 ⇒ 用户打的下一个字符进不了输入框（A1 的直接矛盾）
2. 宿主拦下事件再 `dispatchEvent` 到面板 ⇒ 黑盒 hack，判据难写、行为依赖 bits-ui 内部实现

## 所以拆成两层

| 层 | 在哪 | 是什么 |
|---|---|---|
| **行为** | `src/lib/palette/{types,match,keys}.ts` | 纯函数：过滤 / 排序 / 触发符 / 按键意图 / 兜底文本。**无 DOM，可单测** |
| **视觉** | 这里（`ui/command/*`）+ `components/palette/TriggerPalette.svelte` | 容器 / 列表 / 项 / 空态。`role="listbox"` + `role="option"` + `aria-selected` |

判据在 `src/lib/palette/palette.test.ts`（22 条）。组件本身**没有组件级单测** ——
仓库没装 `@testing-library/svelte` / `jsdom`，组件层的验收走真机（阶段 3）。

## 给将来接手的人

- 想加「跳字匹配」？先读 `match.ts` 头注释。它会让「搜不到 ⇒ 给装/建兜底」失效。
- 想换成 bits-ui？先确认形态还是 A1。**换成 A2（面板自带输入框）的话这里就该换回 bits-ui。**
- `command-item.svelte` 用 `onmousedown` + `preventDefault` 而不是 `onclick`：
  焦点在输入框里，`click` 前必然先过 mousedown 的焦点转移，那一步会把光标挪走。
