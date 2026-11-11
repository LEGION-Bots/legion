import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/**
 * ⭐ shadcn-svelte 的 `cn()` —— 合并 + 去重 Tailwind 类名（2026-11-11）。
 *
 * ## 为什么需要它
 *
 * shadcn 的每个组件都写 `class={cn(buttonVariants({ variant, size }), className)}`。
 * 两个作用：
 *   1. `clsx` —— 处理条件类名（`{ "bg-red-500": isError }`、数组、undefined）
 *   2. `twMerge` —— **解决 Tailwind 冲突**：`cn("p-2", "p-4")` ⇒ `"p-4"`
 *      （后者赢，跟 CSS 的后写覆盖语义一致）
 *
 * ## ⚠️ `add` 不生成这个文件
 *
 * 实测：`npx shadcn-svelte add button` 只吐 `button.svelte` + `index.ts`，
 * 但 `button.svelte` 第一行就 `import { cn } from "$lib/utils.js"` ⇒ **编译直接报错**。
 *
 * ⇒ 要么跑一次 `init`（交互式，会问一堆问题且可能覆盖全局 CSS），
 *   要么手写这一个文件 + 装 `clsx` / `tailwind-merge`。本项目选后者。
 *
 * ## ⚠️ `WithElementRef` 的来历
 *
 * 也是 shadcn 组件会用到的类型（`bind:this={ref}` 那套）。它不在 `utils.js` 里
 * 就没有导出源，`button.svelte` 的 `import { cn, type WithElementRef }` 会报错。
 *
 * ## ⚠️ 为什么是 `.ts` 而 import 写 `.js`
 *
 * SvelteKit 的惯例（`$lib/utils.js` 在源码里是 `utils.ts`，靠打包器解析）。
 * 我们不是 SvelteKit，但 Vite 的 resolve 同样认这种做法，且 `add` 生成的代码
 * 一律写 `.js` ⇒ **文件必须是 `.ts`，import 必须写 `.js`**，两边反了就报错。
 */
export function cn(...inputs: ClassValue[]) {
	return twMerge(clsx(inputs));
}

/** shadcn 组件的通用 props 形状：把 `bind:this` 的 ref 带上 */
export type WithElementRef<T, U extends HTMLElement = HTMLElement> = T & {
	ref?: U | null;
};

/** 去掉 `ref` 后的 props（需要解构转发时用） */
export type WithoutChild<T> = T extends { child?: unknown } ? Omit<T, "child"> : T;
export type WithoutChildren<T> = T extends { children?: unknown } ? Omit<T, "children"> : T;
export type WithoutChildrenOrChild<T> = WithoutChild<WithoutChildren<T>>;
