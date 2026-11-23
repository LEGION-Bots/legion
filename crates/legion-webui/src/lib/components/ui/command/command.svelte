<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { Snippet } from "svelte";
	import type { HTMLAttributes } from "svelte/elements";

	type Props = WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		children?: Snippet;
	};

	let { ref = $bindable(null), class: className, children, ...restProps }: Props = $props();
</script>

<!--
	⚠️ **这不是 bits-ui `Command.Root` 的薄皮，是纯展示容器** —— 跟仓库里其它
	`ui/*` 的写法不一样，理由写在 `ui/command/README.md`：
	A1 形态下焦点始终在聊天输入框里，键盘事件**到不了**面板
	（bits-ui 的导航是绑在 root 元素自己的 `onkeydown` 上）。
	⇒ 行为层（过滤 / 上上下下 / 回车）由 `$lib/palette/*` 的纯函数 +
	`TriggerPalette` 承担，这里只给视觉与 a11y 标记。
-->
<div
	bind:this={ref}
	data-slot="command"
	role="presentation"
	class={cn(
		"bg-popover text-popover-foreground flex w-full flex-col overflow-hidden rounded-md border shadow-md",
		className
	)}
	{...restProps}
>
	{@render children?.()}
</div>
