<script lang="ts" module>
	import { getContext, setContext } from "svelte";
	import { toggleVariants } from "$lib/components/ui/toggle/index.js";
	import type { VariantProps } from "tailwind-variants";

	type ToggleVariants = VariantProps<typeof toggleVariants>;

	interface ToggleGroupContext extends ToggleVariants {
		spacing?: number;
		orientation?: "horizontal" | "vertical";
	}

	export function setToggleGroupCtx(props: ToggleGroupContext) {
		setContext("toggleGroup", props);
	}

	export function getToggleGroupCtx() {
		return getContext<Required<ToggleGroupContext>>("toggleGroup");
	}
</script>

<script lang="ts">
	import { ToggleGroup as ToggleGroupPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		value = $bindable(),
		class: className,
		size = "default",
		spacing = 0,
		orientation = "horizontal",
		variant = "default",
		...restProps
	}: ToggleGroupPrimitive.RootProps &
		ToggleVariants & {
			spacing?: number;
			orientation?: "horizontal" | "vertical";
		} = $props();

	setToggleGroupCtx({
		get variant() {
			return variant;
		},
		get size() {
			return size;
		},
		get spacing() {
			return spacing;
		},
		get orientation() {
			return orientation;
		},
	});
</script>

<!--
Discriminated Unions + Destructing (required for bindable) do not
get along, so we shut typescript up by casting `value` to `never`.
-->
<!--
	⭐ `--gap` 必须写成**双引号 + 花括号插值** `style="--gap: {spacing}"`，
	**不能**写成模板串 `` style={`--gap: ${spacing}`} ``。

	两者运行时效果完全一样（都产出 `style="--gap: 2"`），但模板串那版的定义位置
	前面是**反引号**，而 `check-tokens` 的定义正则
	`/(?:^|[\s;{["'])\s*(--[a-zA-Z0-9_-]+)\s*:/` **不认反引号**
	⇒ 这层定义静态看不见，下面那些类里 `var(--gap)` 的引用却被看见。

	⚠️ 也别换成 `style:--gap=` 指令 —— Svelte 5 不允许在**组件**上用 style: 指令
	（`component_invalid_directive`）。这个元素是 `<ToggleGroupPrimitive.Root>`，是组件。

	## 这层债一直是潜伏的（2026-11-21 暴露）

	它以前靠 `ThinkingDots.svelte` 里一个**毫不相干**的
	`style="--dot:…;--gap:…"`（双引号、能匹配）被登记成「已定义」而静默通过。
	删掉 ThinkingDots（头像换 open-bot-avatar 0.3.0）之后，CI 的 `check-tokens`
	立刻红在 `toggle-group.svelte: 0 → 1`。

	⇒ 换指令写法，既不改运行时行为，又让静态扫描器看得见定义。两边都是真话。
-->
<ToggleGroupPrimitive.Root
	bind:value={value as never}
	bind:ref
	{orientation}
	data-slot="toggle-group"
	data-variant={variant}
	data-size={size}
	data-spacing={spacing}
	style="--gap: {spacing}"
	class={cn(
		"rounded-lg data-[size=sm]:rounded-[min(var(--radius-md),10px)] group/toggle-group flex w-fit flex-row items-center gap-[--spacing(var(--gap))] data-vertical:flex-col data-vertical:items-stretch",
		className
	)}
	{...restProps}
/>
