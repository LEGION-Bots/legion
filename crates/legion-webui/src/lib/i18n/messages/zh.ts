/**
 * 中文消息表 —— ⭐ **基准语言（source of truth）**
 *
 * ══════════════════════════════════════════════════════════════
 * 规矩（这是 i18n 的「单一事实源」）
 * ══════════════════════════════════════════════════════════════
 *
 * 1. **中文是基准**：新增文案先写这里。`Messages = typeof zh` 就是「消息契约」。
 * 2. **其它语言必须同形状**：`export const en: Messages = {...}`
 *    ⇒ 缺 key / 多 key / 类型不对，**编译期就报错**（不用任何库，TS 就是校验器）。
 *    这跟项目里「TS 强制 mock adapter 同步」是**同一手法**。
 * 3. **key 按语义域命名**，不按英文原文（`chat.placeholder` 而不是 `chat.saySomething`）。
 * 4. **含变量 / 复数的用函数**：插值写在函数体里，天然类型安全，
 *    不需要 ICU MessageFormat 解析器（判据：「不需要通信的东西不该付通信的代价」）。
 * 5. **标点也是文案的一部分**（`「」` vs `""`、分隔符 `·`），所以放在模板里，
 *    不要硬编码在组件里 —— 否则英文会出现中文引号那种违和。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 什么**不该**进这里（跟 check:tokens 的豁免同理）
 * ══════════════════════════════════════════════════════════════
 *
 * | 类别 | 例子 | 为什么 |
 * |---|---|---|
 * | **夹具假数据** | `fixtures.ts` 里的对话内容 | 那是**数据**，不是 UI 文案 |
 * | **测试描述** | `it("应该...")` | 给开发者看，不面向用户 |
 * | **代码注释** | `// 这里注意...` | 同上 |
 * | **调试日志** | `log("① 连接 MCP server …")` | 同上 |
 * | **开发期界面** | StateWall / dev 面板 / `probe/*` | 不面向用户（同「调试界面不进主题」的判据） |
 * | **模拟的第三方页面** | `WorkbenchPane` 里的 `.pg-*` 假页面 | 它在**模拟别人的界面** |
 */

export const zh = {
  /** 图标栏 / 导航分区 */
  nav: {
    tools: "工具",
    chat: "聊天",
    agents: "智能体",
    settings: "设置",
    dev: "开发面板",
  },

  /** agent（= 会话，一个 agent 永远同一个会话）*/
  agent: {
    online: "在线",
    offline: "离线",
    noWorkbench: "没有工作台",
    boundWorkbench: "它绑的工作台",
  },

  /** 会话列表 */
  sessions: {
    title: "会话",
    newSession: "新建会话",
  },

  /** 聊天区 */
  chat: {
    empty: "还没有消息",
    placeholder: "说点什么…",
    attach: "附件",
    send: "发送",
    noSelection: "未选择会话",
    /** 工作台条的三种文案：空（没挂）/ 开 / 关 */
    workbenchEntry: "挂一个工作台",
    attachWorkbench: "给这个 agent 挂一个工作台",
    toggleWorkbench: "显示 / 隐藏工作台",
    me: "我",
    toolRunning: "运行中…",
  },

  /** 工作台（面板 + 选择器）*/
  workbench: {
    title: "工作台",
    unclaimed: "无主理人",
    claim: "指定主理人",
    claimedBy: (name: string) => `主理人 ${name}`,
    hide: "隐藏工作台",
    notMounted: "未挂载工作台",
    mountFailed: "工作台挂载失败",
    serverHint: "server（:3001）/ View（:8089）都起着吗？",
    /** Rail 上的 tooltip（有主理人 / 无主理人）*/
    tipOwned: (name: string, owner: string) => `${name} · 主理人 ${owner}`,
    tipOwnerless: (name: string) => `${name} · 无主理人 · 点它直接打开`,

    /** 选择器（WorkbenchPick）*/
    pickTitle: (agentName: string) => `给${agentName}挂一个工作台`,
    /** 原文中间有个 `<br />` ⇒ 拆两句，标记留在组件里（不进消息表，否则会被转义显示）*/
    pickPitch1: "工作台是 agent 的「店」——它就是在这个界面里干活的。",
    pickPitch2: "挂一个，它就有了自己的工位。",
    pickUnclaimed: (agentName: string) => `无主理人 · 认领后归 ${agentName}`,
    canMount: "可挂",
    installNew: "从市场安装新的",
    installSub: "装一个第三方 MCP App",
    /** 认领流程还没定（1:1 约束的提示）*/
    claimPending: "认领流程待定（1:1：已被占用的 agent 不可选）",
  },

  /**
   * 工作台操作的**实时反馈** —— 由 `events/wire.ts` 推送到聊天区。
   * （这是用户操作后立刻看到的「系统消息」，属于产品文案。）
   */
  workbenchEvent: {
    switched: (name: string, owner: string) => `已切到「${name}」· 主理人 ${owner}`,
    openedOwnerless: (name: string) => `已打开「${name}」· 无主理人，不挂会话`,
    expanded: (name: string) => `已展开「${name}」· 聊天区撑满`,
    noWorkbench: (agent: string) => `${agent}还没有工作台 · 点「＋ 挂一个工作台」`,
    pickFor: (agent: string) => `选一个工作台挂给 ${agent}`,
    collapsed: "工作台已收起 · 聊天区撑满",
    expandedWith: (name: string) => `工作台已展开 · ${name}`,
    closed: (backTo: string) => `已关闭工作台 · 回到 ${backTo}`,
    spokeForYou: (text: string) => `工作台代你说话：${text}`,
    nobodyListens: (name: string) => `「${name}」没有主理人，这句话没人接`,
  },

  /** 错误 / 状态提示 */
  status: {
    /** server 上找不到带 UI 的工具 */
    noUiTool: (tool: string, available: string) =>
      `server 上没有带 UI 的工具 ${tool}（有的是：${available}）`,
  },
};

/** ⭐ 消息契约：其它语言必须是这个形状（结构 + 值类型，值本身可以不同） */
export type Messages = typeof zh;
