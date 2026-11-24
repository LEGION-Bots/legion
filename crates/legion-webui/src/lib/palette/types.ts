/**
 * `/` `>` 补全面板的数据形状（#4）。
 *
 * ⚠️ 这一层**不碰 UI、不碰数据源**。它唯一的职责是把「面板里能放什么」
 * 定成**可单测的形状**，让过滤 / 键盘映射这些最容易坏的东西脱离 DOM 跑。
 *
 * 为什么值得单独一层（而不是写在组件里）：
 * 面板的宿主是 Milkdown 的 ProseMirror 编辑器，`isComposing`、`e.repeat`、
 * 合成事件这些坑只有真机才暴露 —— 而这里能守的是**另一层**：
 * 「打 pdf 到底会不会出现那两条兜底」「按 ↓ 到底会不会跳过第一项」。
 * 两层都要有，缺一层就是「看起来成功了」。
 */

/** 面板里的一条候选。三种来源，选中后行为**不同**。 */
export type PaletteEntry = SkillEntry | TemplateEntry | CommandEntry;

/**
 * 真技能 —— 数据来自 Rust 的 `list_skills` IPC（阶段 2），
 * 与感知块**同一份** `FsSkillSource`（判据：前端不许自己 `read_dir`）。
 */
export type SkillEntry = {
	kind: "skill";
	/** 技能名 = 目录名（`~/.legion/skills/<name>/SKILL.md`） */
	name: string;
	/** 一句话说明，跟感知块里那一行同源 */
	summary?: string;
	/** `SKILL.md` 的**绝对路径** —— 插入附件卡时用它，不能前端拼 */
	path: string;
};

/**
 * 兜底模板：**搜不到技能时**给的两条（煊 2026-11-23 定）。
 *
 * ⚠️ 它**不是**技能，只是一句话。选中后插进输入框、**不替用户发出去**。
 * 装 / 建 都交给 agent 自己去做（用现成的 skills cli，不内置安装器 —— #766/#768）。
 */
export type TemplateEntry = {
	kind: "template";
	template: "install" | "create";
	/** 面板上显示的那一行（`[装SKILL] 帮我找 pdf 技能`） */
	label: string;
	/** 选中后插进输入框的**完整文本**（与 label 不同：label 是 UI，insert 是发给 agent 的话） */
	insert: string;
};

/** `>` 命令（阶段 4 才接真动作，阶段 1 只有壳）。 */
export type CommandEntry = {
	kind: "command";
	name: string;
	description: string;
};

/**
 * 触发符之后的**形态**：`/` 技能 / `>` 命令 / `@` 文件。
 *
 * ⚠️⚠️ `"file"` **不是面板的一种**（2026-11-24 加，别在 `TriggerPalette` 里给它写渲染分支）。
 *
 * `/` `>` 是「弹出候选列表、用户继续打字筛」；`@` 是「**弹一次系统文件对话框**、选完就结束」。
 * 它借 `PaletteMode` 这一层，只是因为**开关从文本推导**这条铁律对两者同样成立
 * （见 `palette/trigger.ts` 头注释）—— 宿主拿到 `mode === "file"` 该做的是
 * 调 `pickFiles`，**不是**渲染面板。
 *
 * 三者共用同一条「词首才算」的正则：`/` 防止 `C:/Users/...` 误触发，
 * `@` 防止 `xuan@example.com` 误触发（后者代价更大 —— 系统模态框会抢走焦点）。
 */
export type PaletteMode = "skill" | "command" | "file";
