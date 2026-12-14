<script lang="ts">
	/**
	 * Toaster —— shadcn-svelte 的 sonner 组件（copy-in 源码）。
	 *
	 * ⚠️ 改过 1 处（2026-12-14）：上游模板用 `mode-watcher` 的 `mode.current` 取主题，
	 *    本项目没装那个包，主题在 `$lib/theme/theme.svelte`（三态 auto / light / dark，
	 *    靠在 <html> 上设 `data-theme`）。这里映射到 sonner 的 `theme` prop：
	 *    auto → system（跟项目 `color-scheme: light dark` 同一个口径）。
	 */
	import { Toaster as Sonner, type ToasterProps as SonnerProps } from "svelte-sonner";
	import { getThemeStore } from "$lib/theme/theme.svelte";
	import Loader2Icon from '@lucide/svelte/icons/loader-2';
	import CircleCheckIcon from '@lucide/svelte/icons/circle-check';
	import OctagonXIcon from '@lucide/svelte/icons/octagon-x';
	import InfoIcon from '@lucide/svelte/icons/info';
	import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';

	const themeStore = getThemeStore();

	let { ...restProps }: SonnerProps = $props();
</script>

<Sonner
	theme={themeStore.mode === "auto" ? "system" : themeStore.mode}
	class="toaster group"
	style="--normal-bg: var(--color-popover); --normal-text: var(--color-popover-foreground); --normal-border: var(--color-border);"
	toastOptions={{
		classes: {
			toast: "cn-toast",
		},
	}}
	{...restProps}
>
	{#snippet loadingIcon()}
		<Loader2Icon class="size-4 animate-spin" />
	{/snippet}
	{#snippet successIcon()}
		<CircleCheckIcon class="size-4" />
	{/snippet}
	{#snippet errorIcon()}
		<OctagonXIcon class="size-4" />
	{/snippet}
	{#snippet infoIcon()}
		<InfoIcon class="size-4" />
	{/snippet}
	{#snippet warningIcon()}
		<TriangleAlertIcon class="size-4" />
	{/snippet}
</Sonner>
