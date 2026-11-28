<script lang="ts">
	/**
	 * 原生 `<select>` 的薄封装（shadcn 风格：转发 props / 绑 ref / 追加类）。
	 *
	 * ## 为什么是原生 select，不是 bits-ui 那套
	 *
	 * shadcn 的 `Select` 是一组分件（Trigger / Content / Item…），适合**选项少、
	 * 要自定义每项长相**的场景。这里要的只是「在一串工作表名里选一个」：
	 *
	 * | 需要 | 原生 `<select>` |
	 * |---|---|
	 * | 30 个工作表不撑爆布局 | ✅ 展开是系统菜单，宽度跟控件无关 |
	 * | 键盘 / 无障碍 | ✅ 系统自带 |
	 * | 触屏 | ✅ 系统自带 |
	 *
	 * 自造一套分件只会多三层包装、多一份 open 状态，换来的只是「更花哨」。
	 *
	 * ## 为什么它住在 `ui/` 而不是放在使用者旁边
	 *
	 * 裸元素（`<select>`）有闸门拦着（`check-tokens` 第 ④ 条）：业务组件里
	 * 出现原生标签就要刷基线。这条规矩的意思不是「原生标签有罪」，而是
	 * **样式纪律集中在一处** —— 所以薄封装住基元目录，业务组件只用 `<Select>`。
	 */
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLSelectAttributes } from "svelte/elements";
	import type { Snippet } from "svelte";

	type Props = WithElementRef<HTMLSelectAttributes> & {
		/** `<option>` 从这里进（跟 shadcn 的其它 Select 保持一致的写法） */
		children?: Snippet;
	};

	let {
		ref = $bindable(null),
		value = $bindable(),
		class: className,
		children,
		"data-slot": dataSlot = "select",
		...restProps
	}: Props = $props();
</script>

<select
	bind:this={ref}
	data-slot={dataSlot}
	class={cn(
		"border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 max-w-full min-w-0 rounded-lg border bg-transparent px-2 py-1 text-sm outline-none transition-colors focus-visible:ring-3 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50",
		className
	)}
	bind:value
	{...restProps}
>
	{@render children?.()}
</select>
