<script lang="ts">
	/**
	 * **技能快捷入口**（2026-11-30，煊的需求）。
	 *
	 * > Tab 把 skill 钉在聊天输入框上方，一键插入；右上角关闭按钮；超出横向滚动。
	 *
	 * ## 布局：**固定宽度容器**，不是「显示 N 个」
	 *
	 * 煊 2026-11-30 原话：「我们不要用默认显示 5 个这种说法，要用固定宽度容器」。
	 *
	 * 差别不是措辞：
	 *
	 * | | 「显示 5 个」 | **固定宽度容器**（本实现） |
	 * |---|---|---|
	 * | 钉 1 本 | 剩 4 格空白 / 或容器缩成一条 | 容器宽度**不变**，就 1 个 chip |
	 * | 钉 12 本 | 「第 6 本怎么办」要拍板（拒绝 / 挤掉） | 没有上限，看不见的滚过去 |
	 * | 长名短名 | 按格数切，两头不讨好 | 名字短的自然多放几个 |
	 *
	 * 实测（设计稿 `skill-pin-preview.html`）：钉 1/3/6/12 本，容器宽恒为 860px，
	 * 只有 `scrollWidth` 在变（860 → 860 → 1037 → 1878）。
	 *
	 * ⚠️ **宽度不在这里定** —— 由宿主给 `class`（聊天里跟 `InputGroup.Root`
	 * 用同一个 `var(--content-w)`）。组件自己写死宽度就跟输入框对不齐了。
	 *
	 * ## 边缘渐隐用 shadcn 的 `scroll-fade-x`
	 *
	 * **纯 CSS、零 JS**：`@property` 注册可动画变量 +
	 * `animation-timeline: scroll(self inline)` 绑滚动位置。
	 * 滚到最左 ⇒ 左侧渐隐 0px、右侧 24px；滚到最右 ⇒ 反过来。
	 * ⇒ 「哪边还藏着内容」是浏览器算的，这里一行 scroll 监听都没有。
	 *
	 * ⚠️ 定义在 `src/tailwind.css` 末尾（2026-11-30 从 `shadcn/tailwind.css` 搬入）。
	 * **搬之前它是死类** —— 附件条 `attachment-group.svelte` 里那个
	 * `scroll-fade-x` 从来没生效过。详见 tailwind.css 那段注释。
	 *
	 * ## ✕ 内嵌，不悬浮
	 *
	 * 煊 2026-11-30：「✕ 用内嵌吧，右上角确实破坏了宽度」。
	 *
	 * 悬浮右上角有两个结构性毛病（设计稿里量过）：
	 * 1. 凸出 chip 边界的那半截被 `overflow-x-auto`（隐含 `overflow-y: hidden`）**裁掉**
	 * 2. 凸出的部分**算进 `scrollWidth`** ⇒ 5 本明明放得下却报溢出，右侧渐隐常亮
	 *
	 * ⇒ ✕ 住在 chip 内部的 flex 行里，`position: static`。
	 *
	 * ## ⚠️ DOM 形状：容器 + **两个 button**，不是一个 button 包一切
	 *
	 * `<button>` 里不能再嵌 `<button>`（HTML 规范），也不能用 `<span tabindex>` 冒充
	 * ——后者按 Enter **不会**派发 click，键盘用户那条路是死的。
	 * ⇒ `<div role="listitem">` 里放「插入」和「取消钉住」两个真 `<button>`。
	 * 这正是 Material Chips / Tag Input 的标准形状（见 `frontend-dev` §8 那条
	 * 「别自己瞎掰组件」：先问标准叫法再写）。
	 *
	 * ## ⚠️ 点 chip 会丢光标 —— 必须 `preventDefault` mousedown
	 *
	 * 编辑器（Milkdown / ProseMirror）的 `insertAttachment` 走
	 * `tr.replaceSelectionWith(node)`，依赖 **ProseMirror state 里的 selection**。
	 * 浏览器按下 `<button>` 的默认行为是**把焦点移给按钮**，并折叠 DOM 选区 ——
	 * 结果卡片插到文档开头或上一次的位置，而不是用户光标处。
	 *
	 * ⇒ `onmousedown` 里 `preventDefault()`：焦点留在编辑器、选区不动，
	 * 但 `click` 事件照常派发（click 不依赖 mousedown 的默认行为）。
	 *
	 * ⚠️ **键盘路径不受影响**：键盘用户 tab 到 chip 上按 Enter 时，焦点本来
	 * 就不在编辑器里；ProseMirror 的 `state.selection` 仍然停在最后一次的位置，
	 * 插完 `view.focus()` 把焦点还回去。两条路都通，差别只在「插入点在哪」——
	 * 鼠标走光标处，键盘走上次选区。这个差别无法消除（键盘没有「光标处」可言）。
	 *
	 * ## ⚠️ 悬空 chip（技能已删）
	 *
	 * 钉住的名字还在 `preferences.json` 里，但当前 `listSkills` 里找不到 ⇒
	 * `entry === null`。**渲染成虚线 + 删除线**，点它给提示、点 ✕ 能移除。
	 * 判据跟 `pinned-agents` 的悬空 id 一致：钉住是用户的意图，不是当前列表的状态。
	 */
	import BookOpen from "@lucide/svelte/icons/book-open";
	import X from "@lucide/svelte/icons/x";
	import { Button } from "$lib/components/ui/button/index.js";
	import { t } from "$lib/i18n/index.svelte";
	import type { PaletteEntry, SkillEntry } from "$lib/palette/types.js";
	import { getPinnedSkills, resolvePinned } from "$lib/palette/pinned-skills.svelte";

	type Props = {
		/** 当前 `listSkills` 的返回 —— 钉住的名字要在这里找实体 */
		entries: PaletteEntry[];
		/** 点 chip：把这本插进输入框（宿主负责真的插） */
		oninsert?: (entry: SkillEntry) => void;
		class?: string;
	};

	let { entries, oninsert, class: className = "" }: Props = $props();

	const m = $derived(t().palette);
	const store = getPinnedSkills();

	/**
	 * 真正要画的 chip。
	 *
	 * `withMissing = true` —— 悬空的也画出来（样式不同），
	 * 否则用户会发现「我钉了 5 本怎么只剩 3 个」，而且没地方去删那 2 个。
	 */
	const rows = $derived(
		resolvePinned(
			store.value,
			entries.filter((e): e is SkillEntry => e.kind === "skill"),
			true
		)
	);

	/** 0 本钉住 ⇒ 整条不渲染（不留一条空白占位置） */
	const visible = $derived(rows.length > 0);

	function pick(row: { name: string; entry: SkillEntry | null }): void {
		if (row.entry) oninsert?.(row.entry);
		// 悬空的不走这里 —— 主按钮已经 disabled（见模板）
	}
</script>

{#if visible}
	<!--
		⚠️ `min-w-0` 别删：它是 flex 子项能被压缩的唯一条件。
		   设计稿里第一版少了它，「固定 N 格」当场失效 —— 第 4 个 chip 被撑到
		   188px、其余 163px（内容按 min-content 各算各的）。

		⚠️ `overflow-y-hidden` 是 `overflow-x-auto` 的**隐含**结果，不用另写。
	-->
	<div
		class={[
			"flex min-w-0 items-center gap-2 overflow-x-auto overscroll-x-contain",
			"scrollbar-none scroll-fade-x snap-x snap-mandatory",
			// 32px 渐隐 —— 条高只有 28px，官方默认 min(12%,40px) 在 675px 容器上是 40px，
			// 视觉上会把最后半个 chip 全吞没；24px 又接近硬切（真机截图上看不出来）。
			// 32px = 两个 chip 的 gap + 一点余量，过渡看得出但不吞内容。
			"[--scroll-fade-size:2rem]",
			// 上下留 1px 给描边和焦点环，别让它们贴死被裁
			"px-0.5 py-0.5",
			className,
		]}
		role="list"
		aria-label={m.pinnedLabel}
		data-slot="skill-pin-bar"
		data-count={rows.length}
	>
		{#each rows as row (row.name)}
			<!--
				⚠️ `flex-none` —— chip **不参与伸缩**，宽度由内容定。
				   让它 flex-grow 就成了「等分 N 格」，正是被否掉的那种做法。
				⚠️ hover 高亮挂在**容器**上（`group/pin`），这样鼠标在 ✕ 上时
				   整个 chip 仍然亮着 —— 否则 ✕ 一 hover 高亮就断，看着像两个东西。
			-->
			<div
				role="listitem"
				class={[
					"group/pin inline-flex flex-none snap-start items-center rounded-full border",
					"h-7 pl-2 pr-1 text-xs whitespace-nowrap transition-colors duration-100",
					row.entry
						? "border-border bg-card text-foreground hover:border-brand-line hover:bg-brand-soft hover:text-brand-text"
						: "border-dashed border-border bg-transparent text-muted-foreground",
				]}
				data-slot="skill-pin-chip"
				data-name={row.name}
				data-missing={row.entry ? "false" : "true"}
			>
				<!-- 插入（主按钮）
					⚠️ 用 shadcn 的 `Button` 而不是裸 `<button>` —— `check:tokens` 的
					裸元素闸门只豁免 `src/lib/components/ui/**` 和 `src/lib/ui/**`，
					业务组件手捧裸 `<button>` 会被当成「新建的技术债」拦下来。
					（也确实该用基元：它已经把 focus-visible / disabled / svg 尺寸处理好了。）
					⚠️ 但 ghost 自带的 `hover:bg-muted` 必须覆盖成 transparent ——
					高亮语义挂在**外层容器**上（`group/pin`），两层都变会变脏。
				-->
				<Button
					variant="ghost"
					size="sm"
					class="h-auto min-w-0 gap-1 rounded-full px-0 text-xs font-normal outline-none hover:bg-transparent focus-visible:ring-2 focus-visible:ring-brand-line disabled:pointer-events-auto disabled:opacity-100 dark:hover:bg-transparent"
					title={row.entry ? row.name : m.pinnedMissingTitle(row.name)}
					aria-label={row.entry ? m.pinnedInsert(row.name) : m.pinnedMissingTitle(row.name)}
					data-slot="skill-pin-insert"
					/*
					 * ⚠️ **悬空时 disabled**（2026-11-30 改）。
					 *
					 * 第一版是「点了什么都不做」—— 那正是「按了没反应」，
					 * 而这个项目里最难查的就是它。改成 disabled：
					 * 「按不了」比「按了没反应」诚实，而且键盘用户 tab 会直接
					 * 跳过它、停在唯一有意义的 ✕ 上。
					 *
					 * ⚠️ 但要**同时覆盖两个** disabled 默认样式：
					 * · `disabled:opacity-50` —— 它本来就灰（虚线 + 删除线），
					 *   再叠一层透明就看不清名字了（用户还得知道是哪一本）
					 * · `disabled:pointer-events-none` —— 它会连 `title` 一起关闭，
					 *   而那个提示正是告诉用户「为什么按不了」的唯一途径
					 *   （按不了又不解释，就是另一种「按了没反应」）
					 */
					disabled={!row.entry}
					onmousedown={(e) => e.preventDefault()}
					onclick={() => pick(row)}
				>
					<BookOpen class="size-3 shrink-0 opacity-70" aria-hidden="true" />
					<!--
						⚠️ `max-w-48`（192px）是**长名截断点**。53 本真技能里最长的
						   `antivirus-false-positive-triage` 33 字符，全名要 ~210px ⇒ 会截。
						   截断的唯一补偿是 `title`（原生 tooltip），有延迟但零依赖。
					-->
					<span
						class="max-w-48 truncate font-mono text-[11px] tracking-tight"
						class:line-through={!row.entry}
					>
						{row.name}
					</span>
				</Button>

				<!--
					取消钉住。
					⚠️ 默认 `opacity-0`，hover chip 或**它自己获得焦点**才现形 ——
					   常显会让整条看起来像一排删除按钮。
					⚠️ `group-focus-within/pin` 而不是只认 hover：键盘用户 tab 进来
					   必须看得见（否则移除路径是隐形的）。
					⚠️ 宽度恒占 `size-4`（`opacity` 不参与布局），所以 hover 时不挪位。
				-->
				<Button
					variant="ghost"
					size="icon-xs"
					class={[
						"ml-0.5 size-4 shrink-0 rounded-full p-0 opacity-0 transition-opacity duration-100",
						"hover:bg-transparent hover:text-destructive dark:hover:bg-transparent",
						"group-hover/pin:opacity-100 group-focus-within/pin:opacity-100",
						"focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-brand-line",
					]}
					aria-label={m.pinnedRemove(row.name)}
					title={m.pinnedRemove(row.name)}
					data-slot="skill-pin-close"
					onmousedown={(e) => e.preventDefault()}
					onclick={() => store.remove(row.name)}
				>
					<X class="size-2.5" aria-hidden="true" />
				</Button>
			</div>
		{/each}
	</div>
{/if}
