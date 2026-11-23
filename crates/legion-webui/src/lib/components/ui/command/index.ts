/**
 * `/` `>` 面板的样式皮（shadcn 口径）。
 *
 * ⚠️ **一套只有视觉、没有键盘行为的 command 组件** —— 这是本仓库里唯一一处
 * 跟 `AGENTS.md:193`（不手搓控件）看似冲突的地方，理由见 `README.md`：
 * A1 形态下焦点始终留在聊天输入框（`/ver` 是接着打字的），
 * bits-ui `Command.Root` 的导航绑在它自己的 `onkeydown` 上 —— 焦点不在里面，
 * 事件根本到不了。⇒ 行为在 `$lib/palette/*`（纯函数、可单测），这里只管长相。
 *
 * 用法见 `$lib/components/palette/TriggerPalette.svelte`。
 */
export { default as Command } from "./command.svelte";
export { default as CommandList } from "./command-list.svelte";
export { default as CommandItem } from "./command-item.svelte";
export { default as CommandEmpty } from "./command-empty.svelte";
