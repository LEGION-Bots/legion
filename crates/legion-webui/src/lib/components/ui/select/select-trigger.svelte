<script lang="ts">
	import { Select as SelectPrimitive } from "bits-ui";
	import ChevronDownIcon from "@lucide/svelte/icons/chevron-down";
	import { cn, type WithoutChild } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		children,
		size = "default",
		...restProps
	}: WithoutChild<SelectPrimitive.TriggerProps> & {
		size?: "sm" | "default";
	} = $props();
</script>

<!--
	⚠️ 这是 `<button>`，不是原生 `<select>` —— 差别就在这儿（见 index.ts 的注释）。
	`app.css` 的 `@layer base` 里已经把 `button` 的 UA 背景/边框清掉了，
	所以这里的 `border` / `bg-transparent` 会真的生效。
-->
<SelectPrimitive.Trigger
	bind:ref
	data-slot="select-trigger"
	data-size={size}
	class={cn(
		"border-input focus-visible:border-ring focus-visible:ring-ring/50 flex h-8 w-fit max-w-full min-w-0 items-center justify-between gap-2 rounded-lg border bg-transparent px-2 py-1 text-sm whitespace-nowrap outline-none transition-colors focus-visible:ring-3 disabled:cursor-not-allowed disabled:opacity-50 data-[size=sm]:h-7 *:data-[slot=select-value]:flex *:data-[slot=select-value]:items-center *:data-[slot=select-value]:gap-2 *:data-[slot=select-value]:truncate [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
		className
	)}
	{...restProps}
>
	{@render children?.()}
	<ChevronDownIcon class="pointer-events-none size-4 opacity-50" />
</SelectPrimitive.Trigger>
