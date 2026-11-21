<script lang="ts">
	import * as Tooltip from "$lib/components/ui/tooltip/index.js";
	import { cn, type WithElementRef } from "$lib/utils.js";
	import {
		SIDEBAR_COOKIE_MAX_AGE,
		SIDEBAR_COOKIE_NAME,
		SIDEBAR_WIDTH,
		SIDEBAR_WIDTH_ICON,
	} from "./constants.js";
	import { setSidebar } from "./context.svelte.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		open = $bindable(true),
		onOpenChange = () => {},
		class: className,
		style,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		open?: boolean;
		onOpenChange?: (open: boolean) => void;
	} = $props();

	const sidebar = setSidebar({
		open: () => open,
		setOpen: (value: boolean) => {
			open = value;
			onOpenChange(value);

			// This sets the cookie to keep the sidebar state.
			document.cookie = `${SIDEBAR_COOKIE_NAME}=${open}; path=/; max-age=${SIDEBAR_COOKIE_MAX_AGE}`;
		},
	});
</script>

<Tooltip.Provider delayDuration={0}>
	<div
		data-slot="sidebar-wrapper"
		style="--sidebar-width: {SIDEBAR_WIDTH}; --sidebar-width-icon: {SIDEBAR_WIDTH_ICON}; {style}"
		class={cn(
			/*
			 * ⚠️⚠️ `h-svh overflow-hidden`，**不是 shadcn 原版的 `min-h-svh`**（#473，2026-11-21）。
		 *
		 * `min-h-svh` 只是「下限」，不是「上限」—— wrapper 会被内容撑到任意高，
		 * 于是 `.panel` / `.cbody` 一路跟着长，`overflow-y:auto` 永远没有可滚的内容。
		 * 实测（MCP 三个分页全中）：wrapper clientHeight 5922px，视口只有 516px，
		 * `.cbody` 的 scrollHeight == clientHeight ⇒ 滚不动。
		 *
		 * 症状的迷惑性在于：**三个视图各自的 CSS 都是对的**（flex:1 / min-height:0 /
		 * overflow-y:auto 全齐），坏在共同祖先上 —— 所以是「三个分页同时滚不了」，
		 * 而不是三处分别写错。改子级没用，必须在这层给定高度并裁剪。
		 *
		 * 不用 `h-screen`：iOS / Tauri webview 里 `100vh` 会被地址栏算错（见 LoginPage 注释）。
		 */
			"group/sidebar-wrapper flex h-svh w-full overflow-hidden has-data-[variant=inset]:bg-sidebar",
			className
		)}
		bind:this={ref}
		{...restProps}
	>
		{@render children?.()}
	</div>
</Tooltip.Provider>
