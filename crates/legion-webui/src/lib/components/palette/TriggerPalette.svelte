<script lang="ts">
	/**
	 * `/` `>` 补全面板（#4）。
	 *
	 * ⚠️ **它自己不监听键盘** —— 宿主（`MarkdownInput`）负责把按键翻译成
	 * `PaletteIntent` 再调 `applyIntent()`。为什么这么设计见 `ui/command/README.md`：
	 * A1 形态下焦点一直在聊天输入框里（`/ver` 是接着打字的），
	 * 面板元素根本收不到 keydown；只有宿主能拦。
	 */
	import BookOpen from "@lucide/svelte/icons/book-open";
	import Download from "@lucide/svelte/icons/download";
	import ExternalLink from "@lucide/svelte/icons/external-link";
	import FolderOpen from "@lucide/svelte/icons/folder-open";
import Pin from "@lucide/svelte/icons/pin";
	import Sparkles from "@lucide/svelte/icons/sparkles";
	import Terminal from "@lucide/svelte/icons/terminal";
	import { Button } from "$lib/components/ui/button/index.js";
	import { Command, CommandEmpty, CommandItem, CommandList } from "$lib/components/ui/command/index.js";
import { Kbd } from "$lib/components/ui/kbd/index.js";
	import { t } from "$lib/i18n/index.svelte";
	import type { PaletteIntent } from "$lib/palette/keys.js";
	import { mapKey } from "$lib/palette/keys.js";
	import { detailOf, labelOf, panelRows, segmentsOf } from "$lib/palette/match.js";
	import { scrollDeltaY } from "$lib/palette/scroll.js";
	import type { PaletteEntry, PaletteMode } from "$lib/palette/types.js";

	/**
	 * `PaletteMode` 现在只有 `"skill" | "command"`（2026-12-12 起）。
	 *
	 * 原先这里要 `Exclude<PaletteMode, "file">` —— `"file"` 弹系统对话框、
	 * 不该渲染成候选列表，会在 `mode === "skill" ? A : B` 里静默落到 else。
	 * 现在 `@` 触发整条链路已删、`"file"` 从 `PaletteMode` 移除，直接用即可。
	 */
	type PanelMode = PaletteMode;

	type Props = {
		open: boolean;
		mode?: PanelMode;
		/** 触发符之后已经打出来的词（宿主从编辑器里读） */
		query?: string;
		/** 候选数据源。`/` = 技能（`listSkills` 的返回），`>` = 命令表 */
		entries?: PaletteEntry[];
		/** 选中一条 —— 插什么由**宿主**决定（模板插文本、技能插卡） */
		onpick?: (entry: PaletteEntry) => void;
		/**
		 * `Tab` 钉住（2026-11-30）。
		 *
		 * 只有 `kind === "skill"` 的条目会调这里；兜底模板 / 命令按 Tab
		 * 会**降级成 `next`**（见 `applyIntent`）。
		 */
		onpin?: (entry: PaletteEntry) => void;
		/**
		 * 这条是不是已经钉住了 —— 只为了在行尾画一个「已钉」小标。
		 *
		 * ⚠️ 没有它的话，已钉的再按 Tab 会 **什么都不发生**，
		 * 而「按了没反应」是这个项目里最难查的一类现象。
		 * 有它 ⇒ 用户看到「它已经在了」，知道不是卡住。
		 */
		isPinned?: (entry: PaletteEntry) => boolean;
		/**
		 * 行尾两个图标按钮（2026-12-12）：打开技能文件 / 在文件夹中打开。
		 *
		 * 只有 `kind === "skill"` 的行才有这两个按钮（兜底模板 / 命令没有 SKILL.md）。
		 * ⚠️ 组件**不碰 IPC** —— 真正的 `openWithDefault` / `revealInFolder` 由宿主做，
		 * 这里只把 entry 交出去（跟 `onpick` / `onpin` 同一套契约）。
		 */
		onopenfile?: (entry: PaletteEntry) => void;
		onopenfolder?: (entry: PaletteEntry) => void;
		onclose?: () => void;
		class?: string;
	};

	let {
		open,
		mode = "skill",
		query = "",
		entries = [],
		onpick,
		onpin,
		isPinned,
		onopenfile,
		onopenfolder,
		onclose,
		class: className,
	}: Props = $props();

	const m = $derived(t().palette);

	/**
	 * 面板里真正显示的条目。
	 *
	 * 判据全在 `panelRows`（纯函数层，可单测）—— 这里只负责把文案表递进去。
	 *
	 * ⚠️ **别把兜底条件改回「ranked.length === 0」**：2026-12-12 detail
	 * 参与搜索后，那句会让搜 `pdf` 的兜底静默消失（`business-verification` /
	 * `review-documents` 两本的 summary 里含 PDF）。条件现在是「**label**
	 * 命中 0 条」。详情见 `match.ts` 头注释。
	 */
	const shown = $derived.by(() =>
		panelRows(query, entries, mode, {
			installLabel: m.fallbackInstallLabel,
			installInsert: m.fallbackInstallInsert,
			createLabel: m.fallbackCreateLabel,
			createInsert: m.fallbackCreateInsert,
		}),
	);

	let activeIndex = $state(0);

	/**
	 * 滚动区（`CommandList` 那个 `max-h-72 overflow-y-auto` 的 div）。
	 *
	 * ⚠️ 用 `bind:ref` 拿 DOM —— 组件上的 `bind:this` 拿到的是**组件实例**，不是元素。
	 */
	let listEl = $state<HTMLElement | null>(null);

	/**
	 * **选中项跟着滚**（2026-11-27 煊报的：键盘往下走，列表不动）。
	 *
	 * 列表 `max-h-72`（288px）只装得下 6 条，真机有 53 本技能。
	 * 没这段时按到第 7 次 ↓ 选中项就整条滑出可视区 ——
	 * 用户看到的是「按了没反应」，其实 `activeIndex` 一直在变。
	 *
	 * ⚠️ 自己算 `scrollTop`，**不用 `scrollIntoView()`**：它会连带滚动所有祖先
	 * （外层是聊天消息列表）。判据层在 `$lib/palette/scroll.ts`，能用数字测。
	 */
	$effect(() => {
		// 依赖：选中项 / 条目集合 / 滚动区 —— 三者任一变了都得重算
		void activeIndex;
		void shown.length;
		const list = listEl;
		if (!list) return;

		const sel = list.querySelector<HTMLElement>('[data-slot="command-item"][data-selected="true"]');
		if (!sel) return;

		// 跟 `CommandList` 的 `scroll-py-1`（4px）对齐：贴边太紧看着像被裁掉
		const pad = 4;
		const lb = list.getBoundingClientRect();
		const ir = sel.getBoundingClientRect();
		const delta = scrollDeltaY(
			{ top: lb.top + pad, bottom: lb.top + Math.max(pad, list.clientHeight - pad) },
			{ top: ir.top, bottom: ir.bottom }
		);
		if (delta !== 0) list.scrollTop += delta;
	});

	/** query 一变就回到第一条：用户多打一个字，选中项应该是**最相关**那个，不是上一条。 */
	$effect(() => {
		query;
		activeIndex = 0;
	});

	/** 越界保护：条目变少时（比如从 3 条过滤到 1 条）不能让 activeIndex 指到空气。 */
	const activeRow = $derived(shown.length ? shown[Math.min(activeIndex, shown.length - 1)] : null);

	/**
	 * 选中的是不是**技能**（Tab 对它有意义）。
	 *
	 * 2026-12-03 起 Tab 是 **toggle**：已钉的再按是取消钉住。
	 * ⇒ 「已钉」不再是「按 Tab 没用」的理由 —— 底部提示换个词，不是消失。
	 *
	 * 行尾槽位和底部提示**共用这一个判据** —— 两处各写一遍迟早漂。
	 */
	const isSkillRow = $derived(activeRow?.entry.kind === "skill");
	/** 选中的这一本已经钉住了吗 —— 底部提示据此写「钉住」还是「取消钉住」 */
	const pinnedNow = $derived(isSkillRow && !!activeRow && !!isPinned?.(activeRow.entry));

	/**
	 * 宿主转发按键的**唯一入口**。返回 `true` = 已消费，宿主必须 `preventDefault`。
	 *
	 * ⚠️ 返回 `false` 的那些键（普通字符、Backspace）必须放行 ——
	 * 用户是在**接着打字**，面板只是旁听（A1 的核心）。
	 */
	export function applyIntent(intent: PaletteIntent): boolean {
		if (!open) return false;
		const n = shown.length;
		switch (intent) {
			case "next":
				if (n) activeIndex = (activeIndex + 1) % n;
				return n > 0;
			case "prev":
				if (n) activeIndex = (activeIndex - 1 + n) % n;
				return n > 0;
			case "pick":
				if (activeRow) onpick?.(activeRow.entry);
				return true;
			case "pin": {
				/*
				 * Tab = 钉住（2026-11-30）。
				 *
				 * ⚠️ **只有真技能能钉**。兜底模板（「[装SKILL] 帮我找 X 技能」）不是技能，
				 *    钉它没意义 —— 但也不能静默吞掉：吞掉 = 用户按 Tab 没反应，
				 *    而「按了没反应」是这类 bug 里最难查的一种。
				 * ⇒ 不能钉时**降级成 `next`**（保持 Tab 原来的行为，不丢功能）。
				 *
				 * ⭐ **已钉的再按 Tab = 取消钉住**（2026-12-03 煊要的）。
				 *    `onpin` 那边走的是 `toggle`，不是 `add` ——
				 *    两处（面板 Tab / chip 上的 ✕）落到同一个动作，不会各说各话。
				 *
				 * ⚠️ 钉完 / 取消完**都不关面板**：用户可能想连着调整几本。
				 *    （这一点跟 `pick` 不同 —— 插完卡片就没候选了。）
				 */
				if (activeRow?.entry.kind === "skill" && onpin) {
					onpin(activeRow.entry);
					return true;
				}
				if (n) activeIndex = (activeIndex + 1) % n;
				return n > 0;
			}
			case "close":
				onclose?.();
				return true;
			default:
				return false;
		}
	}

	/**
	 * 宿主最省事的入口：给一个 `key`，组件自己判该不该吃。返回 `true` = 宿主必须 `preventDefault`。
	 *
	 * ⚠️ 宿主**不要**自己算 `itemCount` 再调 `mapKey` —— 那个数在组件内部（过滤 + 兜底之后），
	 * 宿主算出来的是**另一个数**，两边一漂就会「回车选了空气」。
	 */
	export function handleKey(key: string): boolean {
		if (!open) return false;
		return applyIntent(mapKey(key, { itemCount: shown.length }));
	}

	/** 给宿主读的当前选中条目（阶段 3 里 `@`/`/` 共用时可能用得上）。 */
	export function current(): PaletteEntry | null {
		return activeRow?.entry ?? null;
	}

	function keyOf(e: PaletteEntry): string {
		switch (e.kind) {
			case "skill":
				return `skill:${e.path}`;
			case "template":
				return `tpl:${e.template}`;
			case "command":
				return `cmd:${e.name}`;
		}
	}

	/**
	 * 底部提示条 —— **三种结果三种说法**，不能写死一句。
	 * 写死的话用户会以为「选技能 = 直接发出去」，然后就再也不敢按了。
	 */
	const hint = $derived.by(() => {
		const e = activeRow?.entry;
		if (!e) return mode === "command" ? m.emptyCommand : "";
		switch (e.kind) {
			case "template":
				return m.hintTemplate;
			case "skill":
				return m.hintSkill;
			case "command":
				return m.hintCommand;
		}
	});
</script>

{#if open}
	<!--
		⚠️ 定位交给宿主：外层容器要有 `relative`，这里贴它的上沿（`bottom-full`）。
		A1 方案下消息区会被盖住 —— 宿主还要给消息区补 `padding-bottom`（README §5）。
	-->
	<div class={["absolute bottom-full left-0 z-30 mb-2 w-full", className]} data-slot="palette">
		<Command>
			<div class="text-muted-foreground flex items-center gap-1.5 border-b px-3 py-1.5 text-xs">
				<span class="font-mono">{mode === "skill" ? "/" : ">"}</span>
				<span>{mode === "skill" ? m.titleSkill : m.titleCommand}</span>
				{#if query}
					<span class="text-foreground font-mono">{query}</span>
				{/if}
			</div>

			<CommandList bind:ref={listEl}>
				{#if shown.length === 0}
					<CommandEmpty>{mode === "skill" ? m.emptySkill : m.emptyCommand}</CommandEmpty>
				{:else}
					{#each shown as row, i (keyOf(row.entry))}
						{@const label = labelOf(row.entry)}
						{@const detail = detailOf(row.entry)}
						<CommandItem
							selected={i === activeIndex}
							onselect={() => onpick?.(row.entry)}
							class="group/row flex-col items-start gap-0 data-[selected=true]:bg-accent"
						>
							<span class="flex w-full items-center gap-2">
								<span class="text-muted-foreground shrink-0">
									{#if row.entry.kind === "skill"}
										<BookOpen class="size-3.5" />
									{:else if row.entry.kind === "command"}
										<Terminal class="size-3.5" />
									{:else if row.entry.template === "install"}
										<Download class="size-3.5" />
									{:else}
										<Sparkles class="size-3.5" />
									{/if}
								</span>
								<span class="min-w-0 truncate">
									{#each segmentsOf(label, row.match.hits) as seg (seg.text + seg.hit)}
										{#if seg.hit}<mark class="bg-transparent font-semibold text-current">{seg.text}</mark
											>{:else}{seg.text}{/if}
									{/each}
								</span>
								<!--
									行尾槽位（2026-12-01 煊定）—— **键帽和钉子共用这一个位置、互斥**。
									⚠️ **必须挂在名字那一行的 flex 里** —— `CommandItem` 是 `flex-col`，
									   直接挂它下面就会独占一行（2026-12-01 真机踩过）。
									· 已钉        → 钉子图标（状态）
									· 未钉 + 选中 → `Tab` 键帽（操作提示）
									· 未钉 + 未选 → 空着，但**照样占位**（w-9）：
									                不然 detail 的截断位置会随选中来回跳。
									⚠️ 只给 `kind === "skill"` 画键帽 —— 兜底模板按 Tab 是降级成下移，
									   给它画键帽就是骗人。
									⚠️ 钉子不管选中与否都画：「已钉」是状态，不是选中态的一部分。
								-->
								<span class="ml-auto flex shrink-0 items-center gap-1" data-slot="palette-row-actions">
									{#if row.entry.kind === "skill"}
										<!--
											行尾两个图标按钮（2026-12-12 煊）：打开技能文件 / 在文件夹中打开。
											⚠️ 只给 skill 画 —— 兜底模板 / 命令没有 SKILL.md，画了是骗人。
											⚠️ 默认 opacity-0：选中行常显，未选中行 hover / 键盘 focus 才显 —— 正是「hover和选中的时候显示」。
											⚠️⚠️ mousedown 必须 stopPropagation + preventDefault：
											   `CommandItem` 用 mousedown 触发 onselect（插卡，见 command-item.svelte）；
											   不挡冒泡，点「打开技能」会连带把技能卡插进输入框。
											   preventDefault 保住 ProseMirror 的 selection / 焦点（A1 形态）。
											   click 照常派发（不依赖 mousedown 默认行为，见 SkillPinBar 同款注释）。
										-->
										<span
											class={[
												"flex shrink-0 items-center gap-0.5 transition-opacity duration-100",
												i === activeIndex
													? "opacity-100"
													: "opacity-0 group-hover/row:opacity-100 group-focus-within/row:opacity-100",
											]}
											data-slot="palette-open-actions"
										>
											<Button
												variant="ghost"
												size="icon-xs"
												class="size-6 rounded-sm text-muted-foreground hover:bg-accent hover:text-foreground dark:hover:bg-accent"
												title={m.openSkill(row.entry.name)}
												aria-label={m.openSkill(row.entry.name)}
												data-slot="palette-open-skill"
												onmousedown={(e) => {
													e.preventDefault();
													e.stopPropagation();
												}}
												onclick={() => onopenfile?.(row.entry)}
											>
												<ExternalLink class="size-3.5" aria-hidden="true" />
											</Button>
											<Button
												variant="ghost"
												size="icon-xs"
												class="size-6 rounded-sm text-muted-foreground hover:bg-accent hover:text-foreground dark:hover:bg-accent"
												title={m.openFolder(row.entry.name)}
												aria-label={m.openFolder(row.entry.name)}
												data-slot="palette-open-folder"
												onmousedown={(e) => {
													e.preventDefault();
													e.stopPropagation();
												}}
												onclick={() => onopenfolder?.(row.entry)}
											>
												<FolderOpen class="size-3.5" aria-hidden="true" />
											</Button>
										</span>
									{/if}
									<span class="flex w-9 justify-end" data-slot="palette-pin-slot">
										{#if row.entry.kind === "skill" && isPinned?.(row.entry)}
											<span class="text-muted-foreground" data-slot="palette-pinned-pin">
												<Pin class="size-3.5 fill-current" role="img" aria-label={m.pinnedBadge} />
											</span>
										{:else if row.entry.kind === "skill" && i === activeIndex}
											<Kbd>Tab</Kbd>
										{/if}
									</span>
								</span>
							</span>
							{#if detail}
								<!--
									说明行也要高亮命中 —— 2026-12-12 detail 参与搜索之后。
									⚠️ 用 `row.match.detailHits`（**不是** `hits`）：`hits` 是 label 的
									   下标，拿去切说明会高亮到错的字上。label 命中时 `detailHits`
									   是空数组 ⇒ 渲染结果跟改动前一致。
									⚠️ key 用下标不用 `text + hit`：说明比名字长得多，同一个词出现两次
									   就撞 key（Svelte 会报 duplicate key），而名字几乎不会。
								-->
								<span class="text-muted-foreground truncate pl-6 text-xs">
									{#each segmentsOf(detail, row.match.detailHits) as seg, si (si)}
										{#if seg.hit}<mark class="bg-transparent font-semibold text-current">{seg.text}</mark
											>{:else}{seg.text}{/if}
									{/each}
								</span>
							{/if}
						</CommandItem>
					{/each}
				{/if}
			</CommandList>

			<!--
				底部提示条 —— 左边「选中这条会怎样」，右边「Tab 能顺手做什么」。
				⚠️ 右边那句只在 `isSkillRow` 时出现：非技能按 Tab 会被降级成下移，
				   写「Tab 钉住」是骗人。
				⭐ 已钉的技能照样有提示，只是词换成「取消钉住」（Tab 是 toggle）。
			-->
			{#if hint || isSkillRow}
				<div class="text-muted-foreground flex items-center gap-2 border-t px-3 py-1 text-xs">
					{#if hint}<span class="truncate">{hint}</span>{/if}
					{#if isSkillRow}
						<span class="ml-auto flex shrink-0 items-center gap-1">
							<Kbd>Tab</Kbd>
							<span>{pinnedNow ? m.hintUnpin : m.hintPin}</span>
						</span>
					{/if}
				</div>
			{/if}
		</Command>
	</div>
{/if}
