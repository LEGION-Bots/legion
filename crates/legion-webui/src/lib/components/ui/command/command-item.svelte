<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { Snippet } from "svelte";
	import type { HTMLAttributes } from "svelte/elements";

	type Props = WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		/** 选中态 —— 由**宿主**（`TriggerPalette`）给，不是组件内部状态。 */
		selected?: boolean;
		/** 点击选中。⚠️ 用 `mousedown` 触发，别用 click（见 README：焦点）。 */
		onselect?: () => void;
		children?: Snippet;
	};

	let {
		ref = $bindable(null),
		class: className,
		selected = false,
		onselect,
		children,
		...restProps
	}: Props = $props();
</script>

<div
	bind:this={ref}
	data-slot="command-item"
	role="option"
	aria-selected={selected}
	data-selected={selected}
	class={cn(
		"data-[selected=true]:bg-accent data-[selected=true]:text-accent-foreground relative flex cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-hidden select-none",
		className
	)}
	onmousedown={(e) => {
		// ⚠️ `mousedown` 而不是 `click`：焦点在输入框里，`click` 要先过 mousedown
		// 的「焦点转移」——那一步会把光标挪走。`preventDefault` 掐断它，然后选中。
		// 这条是 A1 形态的硬要求（焦点一步不动）。
		e.preventDefault();
		onselect?.();
	}}
	{...restProps}
>
	{@render children?.()}
</div>
