/**
 * 命令注册表 —— **快捷键 / 设置界面 / (将来的) 命令面板共用同一份**。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么是「命令表」而不是「快捷键表」
 * ══════════════════════════════════════════════════════════════
 *
 * ```
 * Command（是什么）   有 id 的动作：chat.abort / settings.open
 *    ↑
 * 快捷键（怎么触发）   command 的一个属性："Mod+."
 *    ↑
 * 面板（怎么发现）     同一张表的列表视图（本次不做，但表先建好）
 * ```
 *
 * ⇒ 快捷键**绑 id，不绑业务函数**。否则加一个键就要动业务组件，
 *    而且设置界面得另外维护一份 label。
 *
 * ⚠️ 反方向同样重要：**不是所有按键都该进这张表**。
 *    列表里按 ↓ 移到下一项、输入框里按 Enter 发送 —— 那些是**组件自己的交互**，
 *    不是「可执行的命令」。收编进来只会让用户困惑（「把『列表下移』改成 ⌘Q？」）。
 *    判据：**它是不是一个用户会想「主动触发」的动作**。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么这里不存 run 函数
 * ══════════════════════════════════════════════════════════════
 *
 * 表里只放**元数据 + 默认键位**（纯数据，可直接单测、可序列化）。
 * 执行由消费方在运行时注册（`registerHandler`）—— 因为：
 *
 * - 同一个命令在不同上下文里实现可能不同（聊天面板 vs 别处）
 * - 把函数塞进表里，表就没法当纯数据用了（测不了、序列化不了、没法给将来的面板用）
 *
 * 判据：**表是数据，执行是行为，别混。**
 */

/** 命令所属分组 —— 设置界面的分组标题照这个渲染 */
export type CommandGroup = "chat" | "interface" | "navigation";

/**
 * 一个命令的**静态定义**。
 *
 * ⚠️ `labelKey` 是 i18n 的 key，不是文案本身 —— 文案走 `t()`，不写死。
 */
export type CommandDef = {
  /** 唯一 id，点号分隔（`chat.abort`）。存进配置文件的就是它 */
  id: string;
  /** i18n key（`settings.hotkeys.cmd.chatAbort`） */
  labelKey: string;
  group: CommandGroup;
  /**
   * 默认键位（`"Mod+."`）。`null` = **默认不绑**（用户可自己加）。
   *
   * ⚠️ 写 `Mod` 不写 `⌘` / `Ctrl` —— 见 `combo.ts` 的平台中立约定。
   */
  defaultCombo: string | null;
  /**
   * `true` = 这个命令的按键是**本地手势**（长按 / 组合手势），由消费组件
   * 自己 keydown/keyup 判定，不交给全局派发器（`dispatcher.ts` 会跳过）。
   *
   * 为什么需要它：全局派发器是「keydown 即触发 + preventDefault」模型，
   * 做不了「短按当空格、长按才语音」这种按时长分流的交互；裸键绑上去
   * 还会在输入框外吞掉空格。语音输入正是这一类 —— 键位照样进注册表
   * （可显示 / 可改 / 落 ~/.legion/hotkeys.json），但触发归组件。
   *
   * ⚠️ 它**仍需 registerHandler**：`store.exec(id)` 由组件在手势成立时调用，
   *    所以 wiring 契约对 hold 命令同样成立，不是逃门禁的后门。
   */
  hold?: boolean;
};

/**
 * 首批命令 —— **刻意只有这几个**。
 *
 * 2026-11-09 摸底：全前端有 55 处 `e.metaKey || e.ctrlKey`，但其中绝大多数
 * （`ArrowDown` 列表导航 / `Enter` 提交 / `Escape` 关闭）**是组件交互，不是命令**。
 * 真正「用户会想主动触发、且值得配键」的只有这十来个。
 *
 * ⚠️ 所以这张表的规模是**有意的**：不是「还没收编完」，是「其余的不属于这里」。
 *
 * ⚠️ 加新命令的判据：
 *   1. 它是一个**有名字的动作**（能用一句话说清「做了什么」）
 *   2. 用户会**主动想触发**它（不是键盘操作的自然产物）
 *   3. 它**无参数**或参数能从当前上下文推断（有必填参数的只能进面板，不能配键）
 *
 * ⚠️⚠️ **`defaultCombo` 只在「执行体已经接好」时才给值。**
 *
 * 理由：出厂带键位但按了没反应，比「没绑」更糟 —— 用户会以为坏了。
 * 判据：**指得回一次真实调用**（`docs/design.md` D15 的生死线）。
 *
 * ## ⚠️ 这条纪律以前是**假的**（issue #741）
 *
 * 这里的原文写「目前只有 `chat.abort` 真接了」—— 实际上那时 `chat.abort`
 * **也没接**：`installHotkeyDispatcher()` 当时全仓零调用点。
 * 也就是说 `Mod+.` 和 `Mod+,` 两个键从 2026-11-11（App2 转正）到 2026-11-20
 * **一直是死的**，而设置里显示着它们。
 *
 * ⚠️ **2026-11-20 #741 已接回**（`src/main.ts` 的 `wireHotkeys()` 调它）。
 * 上面两段是**复盘**，别读成「现在还没接」—— 2026-11-22 清理时我就差点这么读错。
 *
 * ⇒ 光靠注释守不住纪律。现在的实际防线是三道：
 *   1. `wiring.test.ts` —— 扫源码，带 `defaultCombo` 的命令必须有 `registerHandler("id")`
 *   2. `verifyHotkeyWiring()` —— 运行时自检，启动后点名缺哪个
 *   3. `dispatcher.ts` —— 没执行体就不 `preventDefault`（不吞键）
 * 加 `defaultCombo` 前请先看前两道是不是绿的。
 */
export const COMMANDS: readonly CommandDef[] = [
  // ── 对话 ──
  {
    id: "chat.abort",
    labelKey: "settings.hotkeys.cmd.chatAbort",
    group: "chat",
    defaultCombo: "Mod+.",
  },
  {
    /*
     * 语音输入 —— 长按触发、短按让位给普通空格。
     * ⚠️ `hold: true`：键位进注册表可改，但触发在 PromptInput 本地做，
     *    全局 dispatcher 跳过（见 dispatcher.ts / registry.ts CommandDef.hold）。
     */
    id: "input.voiceInput",
    labelKey: "settings.hotkeys.cmd.voiceInput",
    group: "chat",
    defaultCombo: "Space",
    hold: true,
  },
  // ── 界面 ──
  {
    id: "settings.open",
    labelKey: "settings.hotkeys.cmd.settingsOpen",
    group: "interface",
    defaultCombo: "Mod+,",
  },
  {
    id: "panel.toggleSidebar",
    labelKey: "settings.hotkeys.cmd.toggleSidebar",
    group: "interface",
    /*
     * 2026-11-20（#741）从 `null` 改成 `Mod+b`。
     *
     * 这个键**一直是能用的** —— 但不是通过这里：`sidebar-provider.svelte:38`
     * 自己挂了一个 `<svelte:window onkeydown>`（硬编码 `e.key === "b"`）。
     * 所以设置界面显示「未绑定」，用户一按又有效，而且**改绑什么都无效**。
     * ⇒ 本次把它收编进命令表，同时删掉那条旁路。
     *
     * ⚠️ 执行体注册在 `HotkeyHost.svelte`（需要 `useSidebar()` 的组件作用域）。
     */
    defaultCombo: "Mod+b",
  },
  // ── 导航 ──
  {
    id: "chat.focusInput",
    labelKey: "settings.hotkeys.cmd.focusInput",
    group: "navigation",
    defaultCombo: null, // TODO: 需要拿到聊天输入框的 ref
  },
  {
    id: "agent.next",
    labelKey: "settings.hotkeys.cmd.agentNext",
    group: "navigation",
    defaultCombo: null, // TODO: 需要 shell store 暴露「切下一个」
  },
  {
    id: "agent.prev",
    labelKey: "settings.hotkeys.cmd.agentPrev",
    group: "navigation",
    defaultCombo: null, // TODO: 同上
  },
];

/** 分组的展示顺序 —— 设置界面按这个排，不按对象键序（那是不确定的） */
export const GROUP_ORDER: readonly CommandGroup[] = ["chat", "interface", "navigation"];

/** 分组标题的 i18n key */
export const GROUP_LABEL_KEY: Record<CommandGroup, string> = {
  chat: "settings.hotkeys.group.chat",
  interface: "settings.hotkeys.group.interface",
  navigation: "settings.hotkeys.group.navigation",
};

/** `id → CommandDef` 索引（按 id 查比每次 find 快，且 id 唯一性在这里能验） */
export const COMMAND_BY_ID: ReadonlyMap<string, CommandDef> = new Map(
  COMMANDS.map((c) => [c.id, c]),
);

/**
 * 默认键位表（`id → combo`）。
 *
 * ⚠️ 这是**用户没改过的初始值**，也是「恢复默认」的依据。
 * 跟用户配置合并后的结果才是实际生效的绑定。
 */
export const DEFAULT_BINDINGS: Readonly<Record<string, string | null>> = Object.fromEntries(
  COMMANDS.map((c) => [c.id, c.defaultCombo]),
);

/** 按分组归类（设置界面用）。返回顺序由 `GROUP_ORDER` 决定，不依赖对象键序。 */
export function commandsByGroup(): { group: CommandGroup; commands: CommandDef[] }[] {
  return GROUP_ORDER.map((group) => ({
    group,
    commands: COMMANDS.filter((c) => c.group === group),
  })).filter((g) => g.commands.length > 0);
}
