<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { Snippet } from "svelte";
	import type { HTMLAttributes } from "svelte/elements";

	type Props = WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		children?: Snippet;
	};

	let { ref = $bindable(null), class: className, children, ...restProps }: Props = $props();
</script>

<div
	bind:this={ref}
	data-slot="command-list"
	role="listbox"
	class={cn("max-h-72 scroll-py-1 overflow-x-hidden overflow-y-auto p-1", className)}
	{...restProps}
>
	{@render children?.()}
</div>
