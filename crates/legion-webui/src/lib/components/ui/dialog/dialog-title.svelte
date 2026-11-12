<script lang="ts">
	import { Dialog as DialogPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		...restProps
	}: DialogPrimitive.TitleProps = $props();
</script>

<!--
	⚠️ 字号 / 字重对齐官方（2026-11-12）：`text-lg … font-semibold`（18px / 600）

	原来是 `text-base … font-medium`（16px / 500）—— 跟描述（14px）只差 2px，
	标题和正文几乎分不出层级。官方 registry 的值就是
	`text-lg leading-none font-semibold`，照它改。

	实测对照：煊拿标准 dialog 截图比的，标准图里标题明显比描述大一号、更重。
-->
<DialogPrimitive.Title
	bind:ref
	data-slot="dialog-title"
	class={cn("text-lg leading-none font-semibold", className)}
	{...restProps}
/>
