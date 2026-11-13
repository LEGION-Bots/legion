<script lang="ts">
	/*
	 * ⚠️⚠️ **2026-11-13 改过官方模板**（别原样同步回去）—— issue #426 C
	 *
	 * shadcn 原版写的是 `data-checked:` / `not-data-checked:` / `dark:data-checked:`。
	 * 这个项目里**那些变体不生效**。
	 *
	 * ## 真根因（2026-11-13 实测，比 issue 里写的更准）
	 *
	 * ❌ 不是「项目不生成那个 CSS」—— Tailwind v4 **会**生成。
	 *    `data-checked:bg-primary` 编译出来是：
	 *
	 *    ```css
	 *    .data-checked\:bg-primary[data-checked] { background-color: var(--primary); }
	 *    ```
	 *
	 * ✅ 真正的原因是 **选择器对不上 bits-ui 的属性名**：
	 *
	 *    · bits-ui 2.20 的 `RadioGroup.Item` 只设 `data-state="checked"`
	 *      （全仓 grep `data-checked` 在 bits-ui 里 **0 命中**）
	 *    · 而 `data-checked:` 编译成 `[data-checked]`（**属性存在性**）
	 *    ⇒ 永远匹配不上 ⇒ 选中态没有任何样式
	 *
	 * ## 为什么 shadcn 官方那样写就没问题
	 *
	 * 因为官方 `packages/cli/src/tailwind.css` 里**自己定义了变体**：
	 *
	 * ```css
	 * @custom-variant data-checked {
	 *   &:where([data-state="checked"]),
	 *   &:where([data-checked]:not([data-checked="false"])) { @slot; }
	 * }
	 * ```
	 *
	 * 它把 `data-checked` **映射到 `data-state="checked"`**，所以官方的写法能工作。
	 * 我们这个项目只抄了组件、**没抄那段变体定义**（`src/tailwind.css` 里只有 `dark`）。
	 *
	 * ## 为什么这里选择「改类名」而不是「补变体」
	 *
	 * 补 `@custom-variant` 才是**一处修全通**（全项目 95 处 `data-*:` 变体都受影响，
	 * 其中 `data-open:` 26 处 / `data-closed:` 23 处 / `data-active:` 17 处）。
	 * 但那是**全局 CSS 层**的改动，影响面远大于本组件，且需要逐个视觉回归 ——
	 * 已单独记在 issue #426 里等拍板，**不夹在这个低风险修复里**。
	 *
	 * ⇒ 这里先用显式的 `data-[state=checked]:` —— 这个写法项目里
	 *   `switch` / `tooltip-content` / `toggle` / `sidebar-inset` 都在用，**验证过能工作**。
	 *   实测编译出 `.data-\[state\=checked\]\:bg-primary[data-state="checked"]`，
	 *   跟 bits-ui 的属性对得上。
	 *
	 * ⚠️ 本组件**当前 0 处使用**，所以这个 bug 一直没暴露 ——
	 *    但哪天有人用了，就会踩到「选中完全看不见」的坑（switch 当初就是这样）。
	 *
	 * ⭐ 判据：**从 shadcn 抄组件后要跑一遍看效果，不能只看代码像不像**。
	 */
	import { RadioGroup as RadioGroupPrimitive } from "bits-ui";
	import CircleIcon from '@lucide/svelte/icons/circle';
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		...restProps
	}: WithoutChildrenOrChild<RadioGroupPrimitive.ItemProps> = $props();
</script>

<RadioGroupPrimitive.Item
	bind:ref
	data-slot="radio-group-item"
	class={cn(
		"border-input dark:bg-input/30 data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground dark:data-[state=checked]:bg-primary data-[state=checked]:border-primary aria-invalid:aria-checked:border-primary aria-invalid:border-destructive focus-visible:border-ring focus-visible:ring-ring/50 aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 dark:aria-invalid:border-destructive/50 flex size-4 rounded-full focus-visible:ring-3 aria-invalid:ring-3 group-has-[:focus-visible]/field-label:ring-0 group-has-[:focus-visible]/field-label:not-data-[state=checked]:border-input group-has-[:focus-visible]/field-label:data-[state=checked]:border-primary group/radio-group-item peer relative aspect-square shrink-0 border outline-none after:absolute after:-inset-x-3 after:-inset-y-2 disabled:cursor-not-allowed disabled:opacity-50",
		className
	)}
	{...restProps}
>
	{#snippet children({ checked })}
		<div data-slot="radio-group-indicator" class="flex size-4 items-center justify-center">
			{#if checked}
				<CircleIcon class="bg-primary-foreground absolute top-1/2 left-1/2 size-2 -translate-x-1/2 -translate-y-1/2 rounded-full" />
			{/if}
		</div>
	{/snippet}
</RadioGroupPrimitive.Item>
