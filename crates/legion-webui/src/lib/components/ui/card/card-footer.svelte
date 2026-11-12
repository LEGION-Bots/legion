<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> = $props();
</script>

<!-- ⚠️ `border-t` 必须配 `border-border` —— 理由同 `dialog/dialog-footer.svelte`
     （裸 `border-t` 不带颜色 ⇒ 回落 currentColor ⇒ 近黑）。2026-11-12 一并补。 -->
<div
	bind:this={ref}
	data-slot="card-footer"
	class={cn("bg-muted/50 rounded-b-xl border-t border-border p-(--card-spacing) flex items-center", className)}
	{...restProps}
>
	{@render children?.()}
</div>
