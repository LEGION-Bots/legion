<script lang="ts">
	import { Dialog as DialogPrimitive } from "bits-ui";
	import { Button } from "$lib/components/ui/button/index.js";
	import { cn, type WithElementRef } from "$lib/utils.js";
	import { t } from "$lib/i18n/index.svelte";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		children,
		showCloseButton = false,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		showCloseButton?: boolean;
	} = $props();
</script>

<!--
	⚠️ `border-t` 必须配 `border-border`（2026-11-12 修，煊实测报「这条线不是标准的」）

	`border-t` 只设**宽度和样式**，颜色要另给。没给的话回落到 CSS 的
	`border-color: currentColor` ⇒ 边框变成**文字色**（`--foreground` = oklch(0.145)，近黑）。

	实测现场（`getComputedStyle(footer).borderTopColor`）：
	    oklch(0.145 0 0)     ← 应该是 --border oklch(0.922 0 0)

	## 为什么会漏

	Tailwind v3 的 preflight 里有
	    *, ::before, ::after { border-color: theme(borderColor.DEFAULT) }
	而 shadcn v3 的 config 把 `borderColor.DEFAULT` 指到了 `hsl(var(--border))`
	⇒ 那时写裸 `border-t` 自动就是浅灰。

	**v4 没有这条了**：新版 shadcn 组件一律显式写 `border-border` / `border-input`。
	这份 footer 是从 v3 那套搬过来的，裸 `border-t` 就露出来了。

	⇒ 判据：**从 v3 风格的 shadcn 代码搬进 v4 时，所有裸 `border` / `border-*`
	   都要补一次颜色检查。**（同类：`card-footer` / `sheet-content` 一起补了。）
-->
<div
	bind:this={ref}
	data-slot="dialog-footer"
	class={cn("bg-muted/50 -mx-4 -mb-4 rounded-b-xl border-t border-border p-4 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end", className)}
	{...restProps}
>
	{@render children?.()}
	{#if showCloseButton}
		<DialogPrimitive.Close>
			{#snippet child({ props })}
				<Button variant="outline" {...props}>{t().common.close}</Button>
			{/snippet}
		</DialogPrimitive.Close>
	{/if}
</div>
