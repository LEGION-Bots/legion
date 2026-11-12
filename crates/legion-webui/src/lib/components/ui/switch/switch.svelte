<script lang="ts">
	/*
	 * ⚠️⚠️ **2026-11-12 改过官方模板**（别原样同步回去）
	 *
	 * shadcn 原版用的是 `data-checked:bg-primary` / `data-unchecked:bg-input`。
	 * 这个项目里**那个变体不生成 CSS** —— 实测：
	 *
	 *   · 整页 `document.styleSheets` 递归扫，`data-checked` 选择器 **0 条**
	 *   · 元素上 `data-state="checked"` 是对的，但 `data-checked` 属性不存在
	 *     （bits-ui 用的是 `data-state`，不是布尔 data 属性）
	 *   · 结果开关**完全透明**：`backgroundColor: rgba(0,0,0,0)`，
	 *     只有 32×18 的占位，界面上完全看不见
	 *
	 * 根因：`src/tailwind.css` 只定义了 `dark` 一个 `@custom-variant`，
	 *      没有把 `data-checked` 映射到 `[data-state="checked"]`。
	 *
	 * ⇒ 改成显式的 `data-[state=checked]:` —— 这个写法项目里
	 *   `tooltip-content` / `toggle` / `sidebar-inset` 都在用，**验证过能工作**。
	 *
	 * ⭐ 判据：**从 shadcn 抄组件后要跑一遍看效果，不能只看代码像不像**。
	 *    这个 Switch 是抄进来但**从来没人用过**的，所以这个 bug 一直藏着。
	 */
	import { Switch as SwitchPrimitive } from "bits-ui";
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		checked = $bindable(false),
		size = "default",
		...restProps
	}: WithoutChildrenOrChild<SwitchPrimitive.RootProps> & {
		size?: "sm" | "default";
	} = $props();
</script>

<SwitchPrimitive.Root
	bind:ref
	bind:checked
	data-slot="switch"
	data-size={size}
	class={cn(
		"data-[state=checked]:bg-primary data-[state=unchecked]:bg-input focus-visible:border-ring focus-visible:ring-ring/50 aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive dark:aria-invalid:border-destructive/50 dark:data-[state=unchecked]:bg-input/80 shrink-0 rounded-full border border-transparent focus-visible:ring-3 aria-invalid:ring-3 group-has-[:focus-visible]/field-label:ring-0 group-has-[:focus-visible]/field-label:border-transparent data-[size=default]:h-[18.4px] data-[size=default]:w-[32px] data-[size=sm]:h-[14px] data-[size=sm]:w-[24px] peer group/switch relative inline-flex items-center transition-all outline-none after:absolute after:-inset-x-3 after:-inset-y-2 data-disabled:cursor-not-allowed data-disabled:opacity-50",
		className
	)}
	{...restProps}
>
	<SwitchPrimitive.Thumb
		data-slot="switch-thumb"
		class={cn(
			"bg-background dark:data-[state=unchecked]:bg-foreground dark:data-[state=checked]:bg-primary-foreground rounded-full group-data-[size=default]/switch:size-4 group-data-[size=sm]/switch:size-3 group-data-[size=default]/switch:data-[state=checked]:translate-x-[calc(100%_-_2px)] group-data-[size=sm]/switch:data-[state=checked]:translate-x-[calc(100%_-_2px)] group-data-[size=default]/switch:data-[state=unchecked]:translate-x-0 group-data-[size=sm]/switch:data-[state=unchecked]:translate-x-0 pointer-events-none block ring-0 transition-transform",
			"rtl:data-[state=checked]:translate-x-[calc(-100%)]"
		)}
	/>
</SwitchPrimitive.Root>
