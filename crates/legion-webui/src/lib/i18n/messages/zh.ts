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
 * | **模拟的第三方页面** | MCP App 的 iframe 沙箱 | 它在**模拟别人的界面** |
 */

export const zh = {
  /**
   * 跨域通用文案（基础组件 `components/ui/*` 用的那几个 —— 不属于任何功能域）。
   *
   * ⭐ #1555：shadcn 基座里的 Close / More 原来写死英文，中文界面下读屏器念英文。
   */
  common: {
    /** 关闭（对话框 / 抽屉那个 ✕ 的无障碍名称，以及底部「关闭」按钮） */
    close: "关闭",
    /** 更多（面包屑省略号的无障碍名称） */
    more: "更多",
    /** 面包屑导航的无障碍名称（`<nav aria-label>`，不是可见文案） */
    breadcrumb: "面包屑",
  },

  /* ⭐ 布局（issue 297：三栏可拖） */
  layout: {
    resizeWorkbench: "拖动调整工作台宽度",
    workbenchPanel: "工作台",
  },

  /**
   * 左栏功能区（2026-10-16 改）
   *
   * ⚠️ 这些全是**平台界面**（无会话、全局）—— **不是工作台**。
   * `id` 就是 key，加一项 = 加一条消息（TS 会强制补译文）。
   */
  nav: {
    todo: "我的待办",
    calendar: "我的日程",
    memory: "资料库",
    schedule: "闹钟",
    messages: "你的消息",
    mcp: "连接器",
    skills: "Skills",
    account: "账户",
    settings: "设置",
    dev: "开发面板",
  },

  /** 左栏本身 */
  sidebar: {
    system: "系统",
    chiefGroup: "总协调",
    /** 顶部团队切换下拉的分组标签 */
    workspace: "工作区",
    /** 侧栏触发按钮的无障碍名称（图标按钮没有文字 —— 读屏靠这句） */
    toggle: "收起 / 展开侧栏",
    /** 窄屏抽屉形态：读屏用的标题 / 说明（`Sheet.Header class="sr-only"`，不上屏） */
    mobileTitle: "侧栏",
    mobileDescription: "显示窄屏下的侧栏",
  },

  /** agent（= 会话，一个 agent 永远同一个会话）*/
  agent: {
    online: "在线",
    offline: "离线",
    noWorkbench: "没有工作台",
  },

  /**
   * 伙伴列表（左栏那一列）
   *
   * ⭐ 2026-10-24 煊定：**UI 文案改叫「伙伴」**（曾叫「会话」）。
   *
   * 为什么改：agent 是**住户**，不是一段对话 —— 叫「会话」会让人以为
   * 一个 agent 能有多段会话（那正是 D8 已经否掉的误解：
   * 一个 profile = 一个 agent = 永远同一个会话）。
   * 「伙伴」既说清了它的身份，也不会暗示「能开新的」。
   *
   * ⚠️ 但**内部名仍是 `Agent`**（`AgentList` / `agents`）——
   * 界面词和代码名不必一致，代码名要跟领域模型对齐。
   */
  partners: {
    title: "伙伴",
    newPartner: "新建伙伴",
    /** 列表为空时（profiles 目录里什么都没有） */
    empty: "还没有伙伴",
    emptyHint: "profiles 目录里没有扫到任何 agent",
    /** 扫失败 */
    loadFailed: "扫不到伙伴列表",
    /** 还在扫 */
    loading: "正在扫 profiles…",
    /** ⭐ 头像左上角红点的无障碍文案（issue #414）—— 跑完了、还没去看 */
    unread: "有新消息",
    /**
     * ⭐ **置顶按钮的文案**（issue #527，2026-11-15）
     *
     * ⚠️ **不能复用工作台那个 `pin` 键**（`workbench` 段里的，意思是 tab 防误关）—— 那是两回事：
     * 「别让这个 tab 被误关」 vs 「把它排到侧栏最前面」。
     * 复用会让 tooltip 在不同语境下说错话，而且将来想改其中一个就改不动了。
     */
    pin: "置顶",
    unpin: "取消置顶",
    /**
     * ⭐ **总协调（总管）**（issue #1111，2026-11-27）
     *
     * ⚠️ 界面词用**总协调**（煊的原话），代码里叫 chief / `chief_of_staff`
     * （`org.toml` 的字段名）。同「伙伴 vs Agent」：界面词和代码名不必一致，
     * 但**同一个概念只能有一个界面词** —— 别一会儿「总管」一会儿「总协调」。
     *
     * ⚠️ 图标 `title` / `aria-label` 就靠这一句，没有可见文字。
     *
     * ## ⚠️ 没有「取消总协调」这个词（煊 2026-11-28）
     *
     * > 这个 总协调 皇冠 我们改成 无法取消 只能转移。
     *
     * 原来的 `unchief` 已经删掉 —— 界面**不提供**取消这条路
     * （总协调不在伙伴列表里，点任何一行的皇冠都是「换他当」）。
     * 后端 `orgSetChief(null)` 还在，但那是逃生口，不进界面词。
     */
    makeChief: "设为总协调",
    /**
     * `org.toml` 里指了一个**已经不在**的伙伴时的提示。
     *
     * ## ⚠️ 为什么不把那个 id 写进来
     *
     * id 是技术细节，而且那个伙伴**已经不在列表里了** —— 写个 id 出来
     * 用户只会在侧栏里找一个不存在的人。告诉他「有个人没了，重新选一个」
     * 才是他能行动的信息。
     */
    chiefStale: "总协调指向一个已经不在的伙伴了，点皇冠换一个人",
    /**
     * ⭐ 侧栏第二行「它没在说话」时的占位（2026-11-12 煊要的）
     *
     * > 不要启动就是个 -。如果真的没有，就显示「空闲中…」
     *
     * ⚠️ 以前这行写的是 `account.noData`（就是个 `—`）——
     *    那是「不知道」的符号，放在这里读起来像「出错了 / 没数据」。
     *    而真相是「它现在没在说话」，那是**正常状态**，该有个正常的词。
     */
    idle: "空闲中…",
    /**
     * murmur 尾部那个 `·23` 的元信息（issue #582）。
     *
     * 只做 `aria-label` —— 数字读不出来意义（屏幕阅读器会念「点二十三」）。
     * 用固定词而不是带参数的句子，因为本项目 i18n 是**纯静态字符串**（没有插值）。
     */
    iterCount: "跳数",
  },

  /** 聊天区 */
  chat: {
    empty: "还没有消息",
    /** 聊天输入框占位文案（煊 2026-12-27：换成「今天帮你做些什么？」，并带上 `/` 调技能的提示） */
    placeholder: "今天帮你做些什么？ /调用技能或指令",
    voiceErrorTooLong: "录音超过 120 秒，没送识别，请重说短一点",
    voiceErrorGeneric: "语音识别失败",
    attach: "附件",
    send: "发送",
    /**
     * STOP（打断当前这一轮）。
     *
     * ⚠️ 措辞用「停止生成」不用「打断」—— 「打断」听着像责备它，
     *    而用户只是「先放一放」。跟 `reasonAborted`（「你打断了它」）保持一致的中性口吻。
     */
    stop: "停止生成",
    /**
     * 中断闸 armed 之后（第一下已点、正在等确认）的提示（issue #739）。
     *
     * ⚠️ `title` / `aria-label` 用它，**按钮文本不变** ——
     * 文本一变宽度就变，浮条的让位高度是算好的，撜一下会抖。
     *
     * 文案要同时说清两件事：① 还没停 ② 还要再点一下。
     */
    stopConfirmTitle: "再点一次才会中断",
    noSelection: "未选择伙伴",
    /**
     * ⭐ 聊天区「一个伙伴都没有」时的引导页（煊 2026-11-23）。
     *
     * ⚠️ 标题直接复用 `partners.empty`（「还没有伙伴」）—— 这是**同一个事实**，
     *    不是两个。两处各写一句，将来改文案必然漏一处。
     *    这里只放这句专属的「怎么用」+ 按钮文案。
     */
    noAgentHint: "建一个伙伴，它就会出现在左边，随时接着聊。",
    /** 引导页的按钮 —— 点它打开设置里的「伙伴」页（唯一的那处创建入口） */
    noAgentCta: "新建你第一个伙伴",
    me: "我",
    toolRunning: "运行中…",
    toolArgs: "参数",
    toolResult: "结果",
    /** 工具失败 / 超时 / 被中断，且上游没给具体原因时的兜底文案 */
    toolFailed: "失败",
    /** 思维链块的标题 */
    thinking: "思考",
    /**
     * 气泡里折叠起来的那块「模型把注入上下文续写出来了」的摘要（#1318）。
     *
     * ⚠️ `{n}` / `{tag}` 是**模板占位**，由代码替换（同 `traceSteps` 的理由：
     *    语序是文案的事，不是代码的事）。
     * ⚠️ 这句话是**用户可见的** —— 说清「这是被收起来的、不是没了」，
     *    别写成「已删除」。点开能看到原文。
     */
    injectedCollapsed: "已收起 · 记忆注入 {n} 字（{tag}）",
    /**
     * 轨迹（trace）折叠行里的统计。
     *
     * ⚠️ `{}{n}` 是**模板占位**，由代码替换 —— 别把它拆成「左半句 + 数字 + 右半句」，
     *    那样加语言时语序就写死了（英文是 `46 steps`，中文是 `46 步`）。
     */
    traceSteps: "{n} 步",
    /** 失败数（只在有失败时才显示） */
    traceFailed: "{n} 个失败",
    /** turn 总耗时脚注的前缀（≥60s 才显示） */
    totalElapsed: "总耗时",
    /**
     * turn 的时间戳图案（消息 footer，在「总耗时」右边）。
     *
     * 占位符：`{y}` `{m}` `{d}` `{hh}` `{mm}` —— 填充逻辑在
     * `records/date.ts` 的 `fmtStamp`（纯函数，不含语言）。
     *
     * ⚠️ 不带年：同屏的**每日分割线**已经写明「{y}年{m}月{d}日」，
     *    每条 footer 再重复一遍年份只是噪音。
     */
    stamp: "{m}月{d}日{hh}:{mm}",
    /** ⭐ 本轮 token 用量（消息 footer，#1593）。`{n}` 是格式化后的数（如 15.2k） */
    usageIn: "输入 {n}",
    /**
     * ⭐ 输入**含缓存命中**时的写法 —— `inputTokens` 是总输入（OpenAI `prompt_tokens`
     * 口径），缓存是它的**子集**，所以用括号表达从属、不平铺成并列项（煊 2026-12-22 拍的）。
     * `{c}` 是格式化后的缓存 token 数（已用 `cachedTokens !== undefined` 把未知挡在外面）。
     */
    usageInCached: "输入 {n}（缓存 {c}）",
    usageOut: "输出 {n}",
    /** 缓存命中率（百分比）；`{n}` 是 0~100 的整数 —— 只作输入项的 hover 提示，不占位 */
    usageCacheHint: "缓存命中 {n}%",
    /** 估算费用（USD，不换汇率）；`{usd}` 已是带 $ 的字符串 */
    usageCost: "≈{usd}",
    /** 费用悬浮提示：价表哪天的 / 哪一档 —— 旧价要能看出来 */
    usageTitle: "估算费用（价表 {date} · {source}）",

    /* ── 消息 footer 的动作按钮（#292 / #276）──
       ⚠️ 这些是 `title` / `aria-label` 用的**可读文案**，
          不是图标字形描述 —— 屏幕阅读器会念出来。 */
    /** 复制 markdown 正文（**不含**工具调用 / 思考过程） */
    copyReply: "复制 markdown 正文",
    /** 下载成 .md 文件 */
    downloadReply: "下载为 markdown 文件",
    /**
     * 「继续」—— 发一条 inject 消息驱动新一轮（不重发上一条）。
     *
     * ⚠️ 措辞刻意写明「不重发」：用户看到这个提示才知道它不会把
     *    上一句再发一遍（那是常见误解）。
     */
    continueReply: "继续（接着往下做，不重发上一条）",
    /* ── 朗读开关（#1509）—— 单按钮三态循环：关闭 → 全量 → 智能 ── */
    ttsOff: "朗读：关闭（点击切换）",
    ttsFull: "朗读：全量（点击切换）",
    ttsSmart: "朗读：智能 · 只念重点（点击切换）",
    /** 智能/全量模式下超长（超计费字符上限）—— 不念，只 toast 提醒 */
    ttsTooLong: "这条消息太长，不朗读",
    /** 朗读失败（合成/播放）—— 只给这句人话，原始错误串进日志 */
    ttsFailed: "朗读失败",
    /** 复制成功后的瞬时反馈 */
    /** 划词工具栏（#716）—— 把选中文本插成引用行，省掉逐行手敲 `> ` */
    quote: "引用",
    /** 划词工具栏的复制按钮（无反馈态时） */
    copy: "复制",
    copied: "已复制",
    /** 复制失败 —— **必须明说**，静默假装成功比不做更糟 */
    copyFailed: "复制失败",
    /** 下载完成反馈 */
    downloaded: "已下载",
    /** 下载/保存失败 —— 同 `copyFailed`，**必须明说**（#334） */
    downloadFailed: "下载失败",
    /** 继续已发出 */
    continueSent: "已发送",
    /* ⚠️ 时间单位也是**文案**，不能拼在代码里 —— 语序由文案表决定，
       否则加一门语言就要去改格式化函数（i18n 闸门抓到过） */
    elapsedSec: "{s}秒",
    elapsedMin: "{m}分",
    elapsedMinSec: "{m}分{s}秒",
    /** IterDone.reason —— Aborted：用户主动打断。中性措辞，不带责备感 */
    reasonAborted: "⏹ 你打断了它",
    /** ⚠️ MaxIterations **必须显式**：否则用户以为它还在想，其实已经放弃了 */
    reasonMaxIterations: "⚠ 迭代到上限，已停止 —— 它不会自己继续了",
    /** IterDone.reason —— Failed */
    reasonFailed: "✕ 这一轮失败了",
    /**
     * 本轮失败的**详情行**（`ChatMessage.error`）在 release 下统一显示这句（#640）。
     *
     * ## ⚠️ 文案是**产品决定**，不是技术方案
     *
     * 煊哥指定用 WorkBuddy 那句原话，**一个字不改**。它是万金油，
     * 而万金油在这里是**正确定位**，不是懒：
     *
     * 上游错误的**按原因分类做不到**：
     * - OpenAI 官方**实现了**细粒度错误码（`credit_balance_exhausted` 等 4 个余额相关）
     * - 但 new-api / one-api 这类**中转站没实现** —— 余额不足直接给
     *   `401 Invalid token` 或 `403 Forbidden`，跟“key 写错”一模一样
     *
     * ⇒ 客户端拿不到足够信息做分类。硬分只能靠匹配厂商文案，
     *   换一个网关就失效。
     *
     * ## 已知局限（记录在案，不是待修）
     *
     * OpenAI 官方文档写着 billing / quota 类错误**重试不会恢复**，
     * 而这句话把人往“稍后重试”引。但因为分不出是哪类，点明具体原因
     * 反而更可能是错的（把网络抖动说成余额不足 = 用户去充钱）。
     * 真要细分，得先在 ides-core 的 `AgentEvent::Error` 上带**结构化分类字段**
     * （`ApiErrorResponse` 里 `status_code` / `code` 本来就拿得到，是 `format!` 拍平时丢的）。
     *
     * 原文仍然落日志（`agent_cmds.rs` 的 Error 分支），dev 构建里也照旧显示原文。
     */
    errorUnknown: "错误故障，可能是余额不足或者服务器波动，稍后重试。",
    /**
     * 模型回复撞到**上游长度上限** —— 内容缺了一截。
     *
     * ⚠️ **只说事实，不归因**。上游只知道「这次产出到底了」，**不知道**是
     * `max_tokens` 设小了、还是输入侧已经把窗口吃满（工具结果太大 / 历史太长）。
     *
     * 别写成「token 上限可能太小」—— 那会让用户去调一个可能无关的配置，
     * 改完还是这样，然后**不再信任这个提示**。这个后果比「信息不完整」重得多。
     *
     * 判据：信息在谁手上，决定就归谁。
     *
     * 口吻跟 `reasonAborted` 保持一致（中性，不责备、不指令）。
     */
    reasonLength: "✂ 回复被截断",
    /** 被**内容策略**拦截（上游 `content_filter`）—— 同样是「看起来答完了其实没有」 */
    reasonContentFilter: "✂ 回复被内容策略拦截",
    /** 聊天头右边那两个按钮 */
    more: "更多",
    jumpToLatest: "回到最新",
    loadingOlder: "正在加载更早的消息…",
    collapseWorkbench: "收起工作台栏",
    expandWorkbench: "展开工作台栏",
  },

  /**
   * 图片 / 图解的全屏浮层（`$lib/ui/lightbox.ts`）。
   *
   * ⚠️ 单独一个命名空间而不是塞进 `editor` 或 `settings`：
   * 这个浮层的消费者已经不止一个（聊天气泡的图、mermaid 的 ↗，将来还有文档预览），
   * 塞进任何一个消费者下面都会让其他调用方“去借别人的文案”。
   */
  lightbox: {
    close: "关闭",
    /** 右上角三个动作按钮（悬停显示） */
    openFile: "用默认程序打开",
    revealInFolder: "在文件夹中显示",
    saveAs: "下载",
    /** 首次打开时的提示 —— **只显示一次**，用来教“没有可见入口”的滚轮缩放 */
    zoomHint: "滚轮缩放 · 放大后拖动",
    /** 三个动作按钮失败时的通用提示（具体原因看 console） */
    actionFailed: "操作失败",
  },

  /**
   * 文件卡（#1285）—— 气泡里「本地文件链接 → 卡片」的右键菜单 + 复制反馈。
   *
   * ⚠️ 单独一个命名空间而不是复用 `lightbox` 里那三个同名文案：
   * 浮层按钮和卡片菜单**字数预算不同**（浮层图标为主，菜单是整行文字），
   * 将来改一边不该被另一边扯着。
   */
  fileCard: {
    openWithDefault: "用默认程序打开",
    /** 判据跟 `contract.ts:revealInFolder` 一致：是「定位并选中这个文件」 */
    revealInFolder: "在文件夹中显示",
    copyPath: "复制路径",
    copied: "已复制路径",
    copyFailed: "复制失败",
  },

  /**
   * 视频站「点击播放」卡片（#719，`lib/markdown/video-embed.ts`）+ 视频文件
   * 卡片（#962，`lib/markdown/video-file.ts`）—— **两张卡共用这组文案**。
   *
   * ⚠️ 「点击播放」是**真按钮上的可见文字**，不是单纯的无障碍标签 ——
   * 卡片封面没有缩略图（拿图要请求第三方，那正是这个功能要避免的），
   * 所以得有一句话告诉用户这里该点。
   */
  video: {
    play: "点击播放",
    openOriginal: "在原站打开",
    /* ── 以下只给视频**文件**卡用（#962）── */
    /** 播不了时的退路；也是解码不认的文件（mov / HEVC）的唯一出路 */
    openFile: "用系统播放器打开",
    /** 副行前半截：本地文件 */
    local: "本地视频",
    /** 副行前半截：网络直链 */
    remote: "远程视频",
    /** `<video>` 报 error 时的降级文字（接文件名） —— 不能留一块黑框 */
    failed: "打不开（文件不存在或格式不支持）",
  },

  /**
   * 音频**文件**卡（#1495，`lib/markdown/video-file.ts` 里 `audio` 那一半）。
   *
   * ⚠️ 这里**只有副行两句** —— `play` / `openFile` / `failed` 跟视频那组
   * 一字不差，由调用方直接复用 `video.*`。重复写一遍等于给将来埋一个
   * “改了一句忘改另一句”的坑。
   *
   * ⚠️ 但副行**必须分开**：一张 `.mp3` 的卡上写「本地视频」是撒谎，
   * 用户会以为文件坏了（而不是“这是一段录音”）。
   */
  audio: {
    /** 副行前半截：本地文件 */
    local: "本地音频",
    /** 副行前半截：网络直链 */
    remote: "远程音频",
  },

  /**
   * 3D 模型 viewer（`model` 档，`ModelView.svelte`，2026-12-19）—— 只收 `.glb`。
   *
   * ⚠️ 这里是**工具栏下的词**：按钮的 aria-label / title、画布操作提示、
   * 加载与失败时的真话。失败原因的技术串（three.js 的报错）不翻译，
   * 原样当 `reason` 递进 `UnsupportedView`（同 docx）。
   */
  modelViewer: {
    loading: "正在加载模型…",
    grid: "网格",
    axes: "坐标轴",
    resetView: "重置视角",
    /** 画布悬停提示（只出现在 title / 读屏） */
    navHint:
      "左键旋转 · 右键平移 · 滚轮缩放 · W/S 前进后退 · A/D 左右 · Q/E 上下 · 方向键平移 · 双击复位",
    /** 解析成功但一个网格都没有（glb 里只有相机 / 灯光 / 空节点） */
    noMesh: "这个模型里没有可显示的网格",
    /** WebGL 建不起来（显卡驱动 / 安全策略拦了） */
    webglFailed: "WebGL 初始化失败（这个环境不支持，或被禁用了）",
  },

  /**
   * 通用 markdown 输入框（`MarkdownInput.svelte`）—— 三处输入框共用。
   *
   * ⚠️ 只放「组件自己的」文案；**placeholder 由调用方传**，
   * 因为三处的语义不同（聊天说「今天帮你做些什么？ /调用技能或指令」、todo 说「加一条待办」）。
   */
  editor: {
    attach: "添加文件",
    submit: "提交",
    /** 图片断链占位上那个**短**标签（挤在角标旁边，要短） */
    imgBroken: "失效",
    /** 长解释，进 `title`（hover 才看得到） */
    imgFailed: "文件已失效或无法读取",
    /** 点附件卡片打开失败时的提示 */
    openFailed: "打不开这个文件",
    /** 附件卡上那个按钮的文案（#680）—— 读屏器念「打开 pdf 报告.pdf」 */
    openFile: "打开",
    /**
     * 点**超链**失败、且它是相对路径时，额外追加的一句解释。
     *
     * 为什么需要：Rust 侧只会报「文件不存在」，但真实原因是相对路径按
     * **legion 进程的 cwd** 解析了，不是按 agent 的家目录。
     * 不说清的话，人和 agent 会去找一个其实存在的文件，白查半天。
     */
    linkRelative:
      "（这是相对路径——会按 legion 的启动目录解析，不是按 agent 的家目录。让 agent 改用绝对路径。）",
    /** 拖拽手柄的无障碍标签 */
    resize: "调整输入框高度",
    /** 拖拽手柄的 title（含"怎么恢复默认"的用法提示） */
    resizeHint: "拖动调整高度，双击恢复自适应",
    /**
     * ⭐ 联网搜索开关（#855）—— **关着时**的无障碍标签（`aria-label`）。
     *
     * ⚠️ 按钮上不再显示这行字了（煊：靠 tooltip 就够），所以它是
     * 屏幕阅读器 / 自动化能读到的那个名字 —— 别删，也别当成废弃文案。
     *
     * ⚠️ 不要写「联网」两个字：那是「有网/没网」的意思，
     * 而这个开关管的是「要不要联网**搜**」（会花积分）。
     */
    webSearch: "联网搜索",
    /** 无障碍标签（开着时的完整表述） */
    webSearchOn: "联网搜索：已开启",
    /** 开着时的 title —— 说清「会花钱」，别只写「点击关闭」 */
    webSearchOnHint:
      "已开启：agent 可以用联网搜索，每次调用扣 dgc 积分。点一下关闭（下一个回合生效）",
    /** 关着时的 title —— 说清「开与不开各是什么」 */
    webSearchOffHint:
      "已关闭：agent 搜不了网。点一下开启，每次搜索扣 dgc 积分（下一个回合生效）",

    /**
     * ⭐ **调研 / 查专业数据集**（#867）—— 第二个付费能力胶囊。
     *
     * ⚠️ 名字用「调研」，但 tooltip 里必须说清**它只控制第 ② 步**。
     *    真实做一次尽调是三步：① 找线索（`legion-websearch`）→
     *    ② 取证（`legion-datapro`，本开关）→ ③ 综合（LLM 自己写）。
     *    一个 chip 叫「调研」但它只管第 ② 步，不明说的话用户会以为
     *    「打开它 = 开了调研模式」。
     */
    dataPro: "调研：查专业数据集",
    /** 无障碍标签（开着时的完整表述） */
    dataProOn: "调研：查专业数据集（已开启）",
    /** 开着时的 title —— 说清「会花钱」+「只管取证那一步」，别写成「调研模式」 */
    dataProOnHint:
      "已开启：agent 能查权威数据集（工商 / 金融 / 学术），每次调用扣 dgc 积分。⚠️ 它只负责「查档案」这一步，找线索仍走联网搜索。点一下关闭（下一个回合生效）",
    /** 关着时的 title */
    dataProOffHint:
      "已关闭：agent 查不了专业数据集。点一下开启——每次调用扣 dgc 积分（下一个回合生效）",
  },

  /**
   * ⭐ **右栏 tab 容器 + 启动台**（#239 第二步）。
   *
   * ⚠️ 这一段原来是「工具面 / 界面面」两段分开写的（上面曾经有个 `workbench` 段
   *    说「打开 = 注册 / 关掉 = 卸载」）。那段自 2026-11-11 右栏转正后就零消费者，
   *    #844 已删干净 —— 所以现在只剩这一段。
   * tab 上的 ✕ 是**关掉这个泊位**，不是卸载 app。
   */
  dock: {
    /** 启动台标题（0 个 tab 和 blank tab 都显示它） */
    launchTitle: "打开一个应用",
    /** 标题下面那行说明 —— 讲清「点一下会发生什么」 */
    launchHint: "点一个应用，就在这一栏里打开它",
    /** 目录为空（连夹具都没有 —— 正常不会发生，但不能编） */
    launchEmpty: "还没有可用的应用",
    /**
     * 工具启动器（#1701）—— 没有 entrypoints 的 MCP App 卡片副行。
     *
     * 点它弹 dialog 选 tool ⇒ 发一条 prompt 让伙伴代你调一次（不直接开 tab）。
     */
    toolLauncherCard: (n: number) => `${n} 个工具 · 让伙伴帮你调一次`,
    /** dialog 里的一句说明：选一条 tool 之后会发生什么 */
    toolLauncherHint: "选一个工具，让伙伴替你调一次 —— 它的界面会出现在这一栏。",
    /** dialog 里一条 tool 没有 description 时的兼底①：有必填参数就列出来 */
    toolLauncherRequired: (required: readonly string[]) => `必填：${required.join("、")}`,
    /** dialog 里一条 tool 既没 description 也没必填参数时的兼底② */
    toolLauncherNoDesc: "没有说明",
    /**
     * 应用目录里**内建 app** 的卡片文案（#1555）。
     *
     * 目录（`workbench/fixtures.ts`）里的内建条目只填 `nameKey` / `srcKey`，
     * 文案只在这里一份 —— 从前写死在目录数据里，切英文仍是中文。
     * 外部 MCP app 的 name/src 由 server 给、译不了，走 `Workbench.name` / `.src` 原样显示。
     */
    catalog: {
      docName: "交付",
      docSrc: "内置 · Agent 交付产物查看",
      browserName: "浏览器",
      browserSrc: "内置 · 实时看这个伙伴的浏览器画面",
    },
    /** 启动台里每个 app 卡片上没有额外文案，靠名字 + 描述（`appNameOf` / `appSrcOf`，#1555） */
    /** tab 条右侧的 ＋ */
    addTab: "新标签页",
    /** ⚠️ 0 tab 时 ＋ 置灰的原因 —— 必须能解释，否则像个坏按钮 */
    addTabDisabled: "当前已经是启动台，直接在下面点一个应用",
    /** tab 上的 ✕ */
    closeTab: "关掉这个标签页",
    /** blank tab 在 tab 条上的名字 */
    blankTab: "新标签页",
    /** 拖拽条的无障碍名字 */
    resize: "拖动调整右栏宽度",
    /** 抽屉形态（窄屏）tab 条左侧的返回按钮 */
    backToChat: "返回聊天",
    /** ⭐ 「… 交付 N 份」那条（#1116）—— 用户不在那些会话时 agent 展示的文档 */
    pendingSummary: "{names} 交付 {n} 份",
    /** 摘要 / 组头里多个 agent 名字的分隔符（英文是「, 」） */
    pendingNameSep: "、",
    /** 名字超过三个时：「4 位交付 8 份」（不列名字—— 四个以上列出来就成噪音） */
    pendingSummaryMany: "{k} 位交付 {n} 份",
    /** 分组头的份数：「阿德 交付 3」 */
    pendingGroupCount: "交付 {n}",
    /** 条目悬浮时的动作提示（平时让位给「多久以前」） */
    pendingOpen: "打开",
    /** 条目右侧的「多久以前」—— 四档 */
    pendingAgoNow: "刚刚",
    pendingAgoMin: "{n} 分钟前",
    pendingAgoHour: "{n} 小时前",
    pendingAgoDay: "{n} 天前",
    /** 那个展开/收起按钮的悬浮说明：讲清「为什么它们没直接弹出来」 */
    pendingHint: "你没在看那些会话时，agent 展示的文档会先放在这里（不抢你的界面）",
    /** 住户：这个 app 没有对应的 MCP server（目录占位，不是能用的应用） */
    needsMount: "这个工作台还没有对应的 MCP server —— 目录里的占位，不是能用的应用",
    /** 住户：还没选中会话（新装 / profiles 目录空） */
    needsAgent: "还没有选中会话 —— 工作台实例是按会话各一份的，先选一个伙伴",
    /**
     * 住户：全屏加载遮罩里的那句话（#1627）—— 煊的口径是「学浏览器」
     * （连 server → 读 ui:// → 握手 → 首次喂数据 都算在内）
     */
    appLoading: (name: string) => `正在加载 ${name}…`,
    /**
     * 住户空态（#1627 A）：入口工具要必填参数、又没种子 ⇒ 宿主**不拿 `{}` 去撞 server**，
     * 自己画空态（`ResidentState`）。标题用 app 的名字，正文告诉人该怎么把它填上。
     */
    appEmptyTitle: (name: string) => `${name} 还没有内容`,
    appEmptyDetail: (tool: string) => `在对话里让伙伴调一次 ${tool}，内容就会出现在这里。`,
    /** 住户错误态（#1627 B）：人话标题；原话单独一行在下面（不吞细节） */
    appErrorTitle: (name: string) => `${name} 没能打开`,
    /**
     * 住户空态 / 错误页的「帮帮我」按钮（#1659）—— 把「让伙伴调一次」那句
     * **只能读的话**变成动作。点了 ⇒ 宿主拼一条 `chat/send`（`source: "workbench"`）
     * 发给当前会话的伙伴，它去 attach / 调入口工具 ⇒ 结果回同一个 bridge。
     */
    appHelp: "帮帮我",
    /**
     * 「帮帮我」发给 agent 的整句话（`lib/workbench/app-help.ts` 的 `helpMessageOf`）。
     *
     * 带四样事实：server id（agent 靠它自己 attach）· 工具名 · required 清单 ·
     * 出错原文。`required = null` = 还不知道（没拿到 tools/list）⇒ 整句不提必填。
     * ⚠️ 它会以「工作台代你说话：…」上屏，所以写成人话，不是一串字段。
     */
    appHelpMessage: (
      server: string,
      tool: string,
      required: readonly string[] | null,
      error: string | null,
    ) => {
      let s = `帮我把 MCP server「${server}」的 ${tool} 调一次，我要看它的界面。`;
      if (required !== null) {
        s += required.length > 0 ? `它必填的参数：${required.join("、")}。` : "它没有必填参数。";
      }
      if (error) s += `打开时它报错：${error}`;
      return s;
    },
    /** 投屏 app：正在 attach 浏览器 / 起帧源 */
    castStarting: "正在接上浏览器画面…",
    /** 投屏 app：还没起流时的空态 */
    castIdle: "还没有投屏画面 —— 点一下开始看这个伙伴的浏览器",
    /** 投屏 app：这个伙伴还没开浏览器（no-browser 空态标题） */
    castNoBrowserTitle: "这个伙伴还没开浏览器",
    /** 投屏 app：no-browser 空态的一句说明 */
    castNoBrowser: "先让它打开浏览器，画面才会出现在这里。",
    /** 投屏 app：error 态全屏错误页的标题（人话，一眼知道哪坏了） */
    castErrorTitle: "浏览器画面没接上",
    /** 投屏 app：error 态错误页的「重试」按钮 */
    castRetry: "重试",
    /** 投屏 app：error 态错误页的脚注（重试也不行时的退路） */
    castRetryHint: "重试还是不行，就关掉这个页签再打开一次",
    /** 投屏画面的无障碍说明 */
    castAlt: "浏览器实时画面",
    /**
     * 投屏 toolbar（Phase3 · B 控制通道）—— 后退 / 前进 / 刷新 / 地址栏。
     *
     * ⚠️ 这几个按钮**只能导航，不能接管**（spec §0.1）：它们是拿给用户
     * 自己看页面、扫码登录用的，不是「抢 agent 控制权」的入口。
     */
    castNav: {
      back: "后退",
      forward: "前进",
      reload: "刷新",
      go: "打开这个地址",
      /** 地址栏占位符（打开投屏后会回填当前地址，读不到才留空） */
      addressPlaceholder: "输入地址后回车…",
      /** 系统默认浏览器打开当前地址 */
      openExternal: "在系统浏览器打开",
      /** 导航失败前缀（后面跟底层原话，不吞细节） */
      failed: "导航失败",
      /** nav 失败浮条右侧 ✕ 的无障碍名称 */
      dismiss: "关掉这条提示",
    },
    /**
     * ⭐ **文档 app**（`doc-viewer`，右栏第一个内建住户）。
     *
     * ⚠️ 「引用 / 复制」两个按钮的文案不在这里 —— 复用 `chat.quote` /
     * `chat.copy` / `chat.copied` / `chat.copyFailed`（划词工具栏是同一个组件，
     * 两处说法必须一致，抄一份新的就会漂）。
     */
    docApp: {
      /** 空态：画面中央那句（顶栏空态已取消，只有这一处说） */
      noDoc: "还没有打开的文档",
      /** 顶栏：正在读文件 */
      reading: "读取中…",
      /** 空态里那个按钮 —— 说了就做，不写「打开…」这种半句 */
      open: "打开文档",
      /** 「重读」按钮（文件被 agent 改写过之后） */
      reload: "重读",
      /** 工具栏：另存为（把这一份复制到用户选的位置） */
      saveAs: "另存为",
      /** 菜单项：打开另一份（换一份文件，同一格 tab） */
      openAnother: "打开另一份…",
      /** 读文件失败 */
      openFailed: (msg: string) => `打开失败：${msg}`,
      /** #1468 空态：最近打开的搜索框 / 列表三态 / workspace 入口 */
      searchRecent: "搜索最近打开的文档…",
      recentTitle: "最近打开",
      recentEmpty: "还没有最近打开的文档",
      recentNoMatch: "最近打开里没有匹配的",
      recentLoading: "正在读取最近打开…",
      recentFailed: (msg: string) => `最近打开读不出来：${msg}`,
      openWorkspace: "打开 agent workspace",
      workspaceFailed: (msg: string) => `workspace 打不开：${msg}`,
      /** 引用了但输入框不在（必须说，否则像按钮坏了） */
      /** 「⋯」菜单的 aria-label / title（图标按钮没有文字，必须给读屏一个名字） */
      more: "更多操作",
      /** 工具栏：用**系统默认程序**打开（`openWithDefault`）。以前叫「在浏览器打开」、走 `openInBrowser`，已改 */
      openWithDefault: "用系统程序打开",
      /** 菜单项：在系统文件管理器里定位它 */
      revealInFolder: "在文件夹里显示",
      /** 数据没读出来（组件查到了、`ready()` 是假的）—— 必须说得出口，别一直「读取中」 */
      notLoaded: "这一份没读出来 —— 点上面的「重读」再试一次",
      noInput: "聊天输入框还没准备好 —— 先把聊天区打开",
    },
  },

  /**
   * ⭐ 文档查看器（`legion_show` 的界面这一面）。
   *
   * 心智模型：**它不是工作台** —— 文档不按会话路由，是平台级能力。
   */
  /** 外部 viewer 页面（浏览器里那个独立窗口） */
  viewer: {
    missingFile: "缺少 ?file= 参数",
    loading: "加载中…",
    /**
     * legion **真看不了**这个格式（`unsupported` 档）—— 说真话，别说是文件坏了。
     *
     * ⚠️ 2026-11-25 改：原文案是「这个窗口里暂时看不了」。「暂时」在
     * 「还没接组件」（`PENDING_VIEWERS`）时是诚实的，但 `unsupported` 档是
     * **我们解析不了**（docx / 二进制）—— 那不是暂时的，别说成暂时的。
     */
    unsupported: "这个格式 legion 看不了",
    /** `unsupported` 页的出口按钮（= `openWithDefault`，交给系统默认程序） */
    openWithSystem: "用系统程序打开",
    /** 纯文本太大只渲染前面一段 —— **必须说出来**，静默截断会被当成「文件就这么点」 */
    textTruncated: (total: number, limit: number) =>
      `文件较大（${total.toLocaleString()} 字符），这里只显示前 ${limit.toLocaleString()} 字符`,
    /**
     * 代码视图：行数超上限只画前面一段（`$lib/code/code-view.ts` 的 `CODE_LINE_LIMIT`）。
     *
     * ⚠️ 这里是**行**不是字符 —— 代码视图的闸是行数（每行一个 DOM 节点），
     * 跟纯文本那个字符闸不是同一个判据，文案不能借用。
     */
    codeTruncated: (total: number, limit: number) =>
      `文件共 ${total.toLocaleString()} 行，这里只显示前 ${limit.toLocaleString()} 行`,
    /** 代码视图：这份文件太大，**不送高亮**（内容还是全的，只是没颜色） */
    codeTooLargeToHighlight: "文件较大，未做语法高亮（内容完整显示）",
    /** 代码视图：这门语言我们没注册高亮器（如 .cs / .rb）—— 说清楚，别让人以为坏了 */
    codeNoHighlighter: "这个文件类型暂未支持语法高亮（内容照常显示）",
    /**
     * 格式是支持的，但**这一份**解析不了（docx / 以后的 xlsx、pptx）。
     *
     * ⚠️ 跟 `unsupported` 是两件事：「我们没写这个功能」vs「你这个文件坏了」。
     * 用户该做的事不同（一个只能找系统程序，一个可以换个文件试试）。
     */
    parseFailed: "这份文档打不开",
  },

  docViewer: {
    /** 顶部：标注侧栏开关（带数量） */
    annotationsWithCount: (n: number) => `标注（${n}）`,
    /** 侧栏标题 */
    listTitle: "文件里的标注",
    /** 侧栏副标题（说清"这是 agent 读到的"） */
    listHint: "agent 读到的就是这个",
    /** 侧栏空态 */
    empty: "还没有标注",
    /** 选区浮出的按钮 */
    markSelection: "标记这段",
    /** 读者身份 */
    authorUser: "用户",
    authorAgent: "agent",
    /** 手绘墨迹的占位说明（它没有文字内容） */
    inkNoText: "（手绘，无文字）",
    /** 页码 */
    pageOf: (page: number, total: number) => `第 ${page} / ${total} 页`,
    /** 缩放 */
    zoom: (pct: number) => `${pct}%`,
    /** 缩放按钮的无障碍名称（两个图标按钮只有 − / +，读屏靠这句） */
    zoomOut: "缩小",
    zoomIn: "放大",
    /** 关掉文档 */
    close: "关掉文档",
    /** 已经在外部浏览器里打开了 */
    openedExternal: (browser: string) => `已在 ${browser} 里打开`,
    /** 兜底：不知道是哪个浏览器 */
    someBrowser: "浏览器",
    /** 打开中 */
    loading: "正在打开文档…",
    /** 打开失败（后面跟原因） */
    openFailed: (why: string) => `打开失败：${why}`,
    /** 刷新标注失败 */
    refreshFailed: (why: string) => `刷新标注失败：${why}`,
    /** 写入成功 */
    /** 保存成功。参数是**段数**（跨了几行），不是条数 —— 一次标记永远只有一条标注 */
    written: (segments: number) =>
      segments > 1 ? `已保存到文件（跨 ${segments} 段）` : "已保存到文件",
    /** 写入失败 */
    writeFailed: (why: string) => `写入失败：${why}`,
    /** 文件是空的 */
    emptyFile: "文件读出来是空的（0 字节）",
    /**
     * pptx：整页丢掉了几页（`presentation.xml` 登记数 > 真解析出的页数）。
     *
     * ⚠️ 必须说「登记了多少」—— 单说「丢了 2 页」用户不知道原有多少页，
     * 会以为是这个功能本身不完整。
     */
    pptxMissing: (n: number, declared: number) =>
      `有 ${n} 页没读出来（文件里一共 ${declared} 页）`,
    /**
     * pptx：这几页的 XML 坏了，库会静默渲染成白纸。
     *
     * @param pages 页序号（**从 1 数**，最多 5 个）
     */
    pptxBroken: (pages: number[]) =>
      pages.length === 1 ? `第 ${pages[0]} 页读不了` : `第 ${pages.join("、")} 页读不了`,
    /** pptx：一页都没解析出来（整份降级，不渲染空壳） */
    pptxEmpty: "这份演示文稿里一页都读不出来",
    /** pptx：提示条右侧的页数（只列了坏页时用户需要知道总数） */
    pptxSlideCount: (n: number) => `共 ${n} 页`,
    /** pptx：坏页超过 5 个时那句「等 N 页」（`N` 是总坏页数，不是剩下的） */
    pptxAndMore: (total: number) => ` 等 ${total} 页`,
    /** pptx：`DOMParser` 没给出具体报错时的兜底（报错文本本身是英文，不翻） */
    pptxXmlBroken: "XML 解析失败",
    /**
     * pptx：整包读不出来（zip 结构坏了）。
     *
     * ⚠️ 放在**英文原文之前**：用户先看到人话，再看到可搜索的原文。
     */
    pptxNotZip: "文件不是有效的 pptx（zip 结构读不出来，可能被截断或改过扩展名）",
    /**
     * xlsx：工作表选择器。
     *
     * ⚠️ 多张表时**必须给切换入口**（#1172）：铺平所有 sheet 会让 65 行的表
     * 变成几千行，用户找不到自己在看哪张。
     */
    xlsxSheetLabel: "工作表",
    /** xlsx：正在解析（>500KB 的文件主线程要卡 1 秒以上，不能让它假死） */
    xlsxParsing: "正在解析表格…",
    /** xlsx：行数被截断（说了「一共多少行」，用户才知道少了） */
    xlsxTruncated: (shown: number, total: number) =>
      `只显示前 ${shown} 行（文件里一共 ${total} 行）`,
    /** xlsx：因为格子数超上限而截断（理由跟上面不一样：不是行多，是表宽） */
    xlsxTruncatedWide: (shown: number, total: number) =>
      `表太宽，只显示前 ${shown} 行（文件里一共 ${total} 行）`,
    /**
     * xlsx：公式没有缓存值。
     *
     * ⚠️ 必须说出来 —— 那种格子界面上显示的是 `=公式原文`，不解释的话
     * 用户以为 legion 把公式当文本显示了。
     */
    xlsxPending: (n: number) => `有 ${n} 格公式没有缓存值（显示成公式原文）`,
    /** xlsx：当前这张工作表是空的 */
    xlsxEmptySheet: "这张工作表里没有内容",
    /** xlsx：整份工作簿一张表都没有 */
    xlsxNoSheets: "这份工作簿里一张工作表都没有",
    /** xlsx：行号列的表头（屏幕阅读器用，视觉上只有一个 #） */
    xlsxRowHeader: "行号",
    /** xlsx：整包解析不出来（也用于 .xls 这种老格式被改名的情形） */
    xlsxNotZip:
      "文件不是有效的 xlsx（zip 结构读不出来 —— 可能被截断、改过扩展名，或是老的 .xls）",
    /** 已经在右栏打开了（#914） */
    openedInDock: "已在右栏打开",
  },

  /**
   * ⭐ 账户域（2026-10-18）
   *
   * 分两块：**侧栏那个条目**（薄：一行 + 悬停浮层）和**设置里的 account 节**。
   */
  account: {
    /** 侧栏条目：未登录时显示的名字位（不是编的账号名） */
    signedOut: "未登录",
    /** 侧栏条目：数字位的占位（**不显示 0** —— 0 和"不知道"是两件事） */
    noData: "—",

    /** 悬停浮层 */
    todayUsed: "今日已用",
    monthUsed: "本月已用",
    balance: "余额",
    unitCredits: "积分",
    /** 浮层底部那句"去哪" */
    openSettings: "点开账户设置 →",
    signInToSync: "登录后同步额度与设备",
    /** 告急 / 用尽时的去处（不弹窗，只给一句话） */
    lowHint: "额度快用完了 · 去充值 →",
    outHint: "额度已用完 · 去充值 →",

    /** 设置里的 account 节 */
    title: "我的账户",
    subtitle: "身份、额度与设备",
    signOut: "退出登录",
    groupQuota: "额度",
    creditsBalance: "积分余额",
    recharge: "充值",
    /** 额度进度条下的一行 */
    monthProgress: (used: string, quota: string) => `本月已用 ${used} / ${quota}`,
    resetMonthly: "每月 1 日重置",
    details: "明细 →",
    groupDevices: "设备",
    thisDevice: "这台设备",
    otherDevices: (n: number) => `另有 ${n} 台设备`,
    manage: "管理 →",
    groupSecurity: "安全",
    password: "密码",
    passwordHint: (when: string) => `上次修改 ${when}`,
    change: "修改",
    twoFactor: "两步验证",
    twoFactorHint: "登录时额外验证一次",
    groupData: "数据",
    exportData: "导出我的数据",
    exportDataHint: "会话、文档、设置打包成一份文件",
    exportAction: "导出",
    deleteAccount: "删除账号（不可撤销）",
    deleteContinue: "继续 →",

    /** 未登录态 */
    gateTitle: "还没有登录",
    gateBody: "登录后，额度、设备和用量会跟着账号走 —— 换一台电脑还是你。",
    signInOrRegister: "登录 / 注册",
    useLocally: "先本地使用",
    gateNote: "不登录也能用 legion，只是额度不进账号",
    signedInPlaceholder: "登录后显示",

    /** 告急条 */
    alertLow: "额度即将用完 —— 用完不会中断当前会话，但新任务会被拦下。",
    gotIt: "了解",

    /** 读失败（如实说读不到，不假装未登录） */
    loadFailed: (why: string) => `读不到账户信息：${why}`,

    /* ── 账户页（2026-11-12 重新设计，#410 账号那一节） ── */
    /** 账户卡上的套餐徽章 */
    planPro: "高级版",
    planPersonal: "个人版",
    /** 头像旁那支铅笔（改名/换头像） */
    editProfile: "修改资料",
    /** 账户卡右上：去网页端管理账号 */
    manageCenter: "前往管理中心",

    /** 积分卡 */
    remainingCredits: "剩余积分",
    /** 大数字右侧的 `/ 9,800`（总数） */
    creditsOf: (total: string) => ` / ${total}`,
    buyCredits: "购买积分",
    /** 「剩余积分」旁边 ⓘ 的说明 */
    creditsHint: "积分用于对话与工具调用，按实际用量扣减。",
    /**
     * 余额刷新失败（#618）。
     *
     * ⚠️ 后面会跟一句「显示的是 X 分钟前的值」—— 两件事分开写：
     *    「拉不到新的」和「眼前这个是旧的」，缺一句用户就会拿旧数当新数。
     */
    refreshFailed: "余额刷新失败",
    staleJustNow: "显示的是刚刚读到的值",
    /**
     * LLM 401 诊断（#621）。
     *
     * ⚠️ 每条都**必须说清「该做什么」**，不能只说「哪里错了」——
     * 这正是这个功能存在的理由：`Invalid token` 那句话把人引去重登，
     * 而重登解决不了余额问题。
     */
    diagnoseLlm: "诊断 LLM 连接",
    diagnosing: "正在诊断…",
    diagQuotaExhausted: (balance: number) =>
      `账户积分不足（余额 ${balance}）—— 请充值后再试。重新登录解决不了这个问题（令牌不会更换）。`,
    diagMirrorLagging: (remain: number) =>
      `充值尚未同步到 LLM 网关（网关侧余额 ${remain}）—— 请等几秒后重试。`,
    diagKeyInvalid: "LLM 令牌无效 —— 请重新登录。",
    diagUnknown: (why: string) => `无法判断原因：${why}`,
    diagNotSupported: "当前环境不提供 LLM 诊断（开发模式的本地凭据）。",
    diagFailed: (why: string) => `诊断请求失败：${why}`,
    diagIntro:
      "调用模型报 invalid token 时，先诊断一次 —— 可能是积分不足，而不是令牌失效。",
    staleMinutes: (n: number) => `显示的是 ${n} 分钟前的值`,
    staleHours: (n: number) => `显示的是 ${n} 小时前的值`,
    staleDays: (n: number) => `显示的是 ${n} 天前的值`,
    staleUnknown: "显示的可能是较早的值",
    /** 四列拆分 —— 积分从哪来 */
    creditsBase: "套餐基础积分",
    creditsBonus: "套餐赠送积分",
    creditsPurchased: "购买积分",
    creditsReward: "平台奖励积分",
  },

  /**
   * ⭐ 侧栏底部的用量摘要（今日 token / 今日估算 USD）—— 替代账号名，分享截图不泄露账号。
   * 数据源：`usage_ledger::stats`（router 旁路账本，含 refine）。
   * ⚠️ 两行都只讲**今天**；历史累计不再展示（用户在乎今天用量）。
   */
  usage: {
    /** 还没读到 / 读失败（不是 0） */
    noData: "—",
    today: "今日 {n} tokens",
    costApprox: "今日估算 ≈ {usd}",
    costAtLeast: "今日估算 ≥ {usd}",
    todayDetail: "今日 {calls} 次请求 · 输入 {in}（缓存 {cached}）/ 输出 {out}",
    todayDetailNoCache: "今日 {calls} 次请求 · 输入 {in} / 输出 {out}",
    unpricedHint: "另有 {n} 个模型查不到价，估算只是下限",
    priceHint: "价表 {date}（{source}）",
  },

  /**
   * **购买积分 dialog**（#655）—— 充值那条链路的全部文案。
   *
   * ⚠️ 花钱的界面，文案比别处重要：每条都要回答「我现在该做什么」
   *    或者「我的钱怎么样了」。只说「失败」是不够的。
   */
  topup: {
    title: "购买积分",
    subtitle: "积分用于对话与工具调用，用多少扣多少，不过期。",
    entry: "购买积分",

    loading: "正在获取档位…",
    plansFailed: "档位加载失败",
    plansFailedHint: "连不上服务器，暂时拿不到价格。你的网络是通的，可能是服务端在维护 —— 稍等一下再试。",
    retry: "重试",
    cancel: "取消",
    /*
     * ⚠️ 这里**没有**「退款政策」那一句了 —— 煊 2026-12-04 拍的是**整个删掉**，不是改措辞。
     *
     * 原话（煊对 ten 说的，ten 转述）：「其实 legion 那句可以去掉了，官网和 legion
     * 总要对齐这个特麻烦。付款的时候已经带上了用户协议退款协议。」
     *
     * ## 为什么删是安全的（核过 dgc 的代码，不是听转述）
     *
     * 退款信息在**付款动作之前**必达，落点是 dgc 的 `/pay` 页。两支的形状一样：
     * 都必须勾一个 checkbox 才放行，而那份勾选文案本身就写着退款口径。
     *
     * | 支 | 放行守卫（按名字搜，**别抄行号**） |
     * |---|---|
     * | 支付宝内嵌 | `agree_html` 渲染的 checkbox；`reveal()` 开头 `if (!cb.checked …) return` ⇒ 勾选前**连二维码 iframe 都不加载** |
     * | Paddle overlay | 第二个 `agree_html`；`btn.classList.toggle('disabled', !cb.checked)` + 点击时再判一次 |
     *
     * ⇒ 用户**付钱之前**一定看见过它。legion 再写一遍 = 同一份对外承诺的第二个落点，
     *   而两份要人工对齐 —— 煊说的「特麻烦」就是这个，且**对不齐的时候不会报错**。
     *
     * ⚠️ **这段注释不许再出现 dgc 的行号或逐字原文** —— 2026-12-04 一天之内两样都漂过：
     * dgc 给 `pay_page.py` 的 docstring 加了 4 行，原来那套 `:392 / :427 / :569 / :620 / :626`
     * 全部错位；同一天退款口径从「邮件协商」改成「7 日内未使用可退」，逐字引用也跟着假。
     * **漂了不会报错** —— 这就是「第二个落点」这个病本身。
     *
     * 要重新核就跑命令（命令自愈，行号不自愈）：
     *
     *     git -C <dgc> grep -n 'agree_html\|cb\.checked' backend/src/digitego_cloud/api/v1/pay_page.py
     *     git -C <dgc> grep -n -A4 '4\.3' portal/terms.html
     *
     * legion 依赖的只是**形状**：两支都有勾选守卫、勾选前不放行、勾选文案里带退款口径。
     * 具体字句是 dgc 的领域 —— 它改了不需要 legion 跟着改，反过来也一样。
     *
     * ## 历史（别删，它解释了为什么先改后删）
     *
     * 原先写的是「购买积分不可退款」—— **绝对句、没有例外**，而 dgc 的 `terms.html` 4.3
     * 当时是「充值成功后不支持退款」+ 下一行「如因我们的原因…按比例退还未消耗部分」。
     * 客户端把例外也一起否了，而且正对着 Paddle 要审的那批海外 USD 用户（Paddle 是 MoR）。
     * 先改成「退款请邮件协商」，再进一步**整个删掉** —— 因为 dgc `/pay` 已经说了同一句话，
     * 而它离付钱那一步更近。
     *
     * 同日煊又改了口径：「7 日内未使用可退，入口仍是邮件」（dgc `b3bb201`，D27 推翻 D24）。
     * **这次不需要把句子加回来** —— `/pay` 勾选块现在把期限 / 未使用 / 邮箱三件都说全了。
     *
     * ## 别再加回来（判据在 `i18n/topup-copy.test.ts`）
     *
     * · 这里的文案**不许**出现「不可退款 / 不支持退款 / non-refundable」这类绝对句；
     * · 说了「邮件 / email」就必须带 `@`（legion 是独立客户端，用户可能从没进过站点）；
     * · `refundNote` 这个 key 不许回来 —— 它不是「没人渲染的死键」，是**第二份事实源**。
     */
    /**
     * 底部主按钮（**没选档位时**）—— 只说「要付款了」，不点名收银台。
     *
     * ⚠️ 以前叫 `payWithAlipay` / 「用支付宝支付」。改名和改文案是同一件事：
     * 选档那一刻通道**本来就不确定** —— dgc 的 `/plans` 不带 `gateway`
     * （它只在订单上），`intl → paddle` 是固定表，`cn` 走配置。
     * 海外用户看着 `$5` 的价钱、按「用支付宝支付」，那是写死的谎。
     * 改成中性之后无论哪个区、哪个通道都不会错。
     */
    payAction: "去支付",
    chooseHint: "请选择档位",
    payWith: (amount: string) => `支付 ${amount}`,
    remaining: (minutes: number, seconds: number) =>
      minutes > 0 ? `${minutes} 分 ${seconds} 秒` : `${seconds} 秒`,
    noPayUrl: "这个订单没有可用的支付链接（可能已过期），请重新下单",
    samePrice: (unit: string) => `各档单价相同（${unit} / 积分）`,
    unitCredits: "积分",
    noPlans: "暂时没有可购买的档位",

    creating: "正在创建订单…",
    pleaseWait: "请稍候",
    createFailed: "创建订单失败",
    /**
     * ⭐ **只陈述事实，不给建议**。
     *
     * 以前这句尾巴上带着「可以稍后重试」，而它上面/下面还挂着服务端原话
     * 和 `cannotRetry` —— giveUp 时用户同一屏会同时看到「可以稍后重试」
     * 跟「重试也没用」，两句直接打架（#1365，ten 指出 detail 那一半，
     * 这第三句是我自己的漏）。
     *
     * 建议跟着 `payErrorAction` 走（见 `canRetry` / `cannotRetry`），
     * 不许在这里再说一遍 —— 一句通用文案不可能对所有错误类型都为真。
     * 契约钉在 `i18n/topup-copy.test.ts`。
     */
    notCharged: "这不是你的问题。钱没有被扣。",
    /** `payErrorAction === "retry"`（网络抖动 / 5xx / 坏响应）—— 这次可以再试。 */
    canRetry: "稍等一下可以再试一次。",
    /**
     * 4xx 里**没有出路**的那一半（409 / 422）—— `payErrorAction === "giveUp"`。
     *
     * ⚠️ 只写「做不了」，**不许带任何建议动作**：
     * - 不写「稍后重试」—— 跟按钮被锁住的事实矛盾；
     * - 不写「晚点再来」—— 只对 409 成立，对 400 等到天亮也不会好；
     * - 不写「关掉重开」—— 只对 400 成立，409 重开还是那四档（`/plans`
     *   不看运营开关），重传还是 409。
     *
     * 我在这两句上各错过一次，方向相反、同一个病：**让一句话对两种情形同时为真**。
     * 现在按 `payErrorAction` 分开：400 走 `refreshPlans`，其余 4xx 走这句。
     * 契约钉在 `i18n/topup-copy.test.ts`。
     */
    cannotRetry: "这一步现在做不了 —— 同样的操作再来一次结果不会变。",
    /**
     * 400 — `payErrorAction === "refreshPlans"`。
     *
     * 绑的是**整个 400 类**：dgc 下单路径今天有两个子类，`UnknownPlanError`
     * （档位不存在）和 `PlanNotAvailableError`（不在本区域），将来还可能新增。
     * 所以文案只能保证对所有 400 为真：不能带「换过网络」「区域」这类具体原因。
     * 而 `store.open()` 第一行就是 `reset()` 然后重拉 `/plans`。
     */
    refreshPlans:
      "关掉重新打开会重新拉取价目表。",
    /** 登录态失效 —— 用户该做的是重新登录，不是重试。 */
    needRelogin: "登录状态已失效，请重新登录后再购买。",
    /**
     * 下单**超时**时的补充说明（阿呆在 #668 review 第三节提的）。
     *
     * ⚠️ 下单超时 ≠ 下单失败：请求可能已经到了服务端并建了单，只是响应没回来。
     *    用户看到「钱没被扣 + 重试」会放心点重试 ⇒ 可能建出**第二个订单**。
     *    影响面不是丢钱（两个都是未支付订单，30 分钟后自己过期，用户只在浏览器里付一个），
     *    是对账噪音。所以一句说明就够。
     */
    createTimeoutMaybeCreated:
      "如果你刚才是网络超时，订单可能已经建好了。稍后到账户页看看，别急着重复下单。",

    waitingSub: "已创建订单，等待付款",
    waitingTitle: "等待支付确认",
    /**
     * ⚠️ **不能写「支付宝收银台」** —— 先打开的是**我们自己的**收银页
     * （`www.digitego.cn/pay`，带协议勾选 + 金额确认），用户还要在那里点
     * 「前往支付宝付款」才到支付宝。
     *
     * 写成「支付宝收银台」会让用户以为「怎么没看到支付宝 / 是不是开错了」。
     * ten 说明 2 跳是**定稿**：协议必须在付款动作之前确认，而支付宝的页面
     * 塞不进我们自己的勾选框 —— 这是结构性约束，不是 UX 偏好。
     */
    openedInBrowser: "已在你系统默认浏览器中打开收银页，请在那里完成付款。",
    autoUpdate: "付款成功后，这一页会自动更新，不用手动刷新。",
    orderNo: "订单号",
    amountLabel: "金额",
    creditsLabel: "积分",
    expiresLabel: "有效期",
    expiresSuffix: "后过期",
    polling: "正在自动查询支付结果",
    checkNow: "立即查询",
    noActionNeeded: "付完款不用做任何操作",
    reopen: "重新打开支付页面",
    close: "关闭",
    openFailed: "打不开浏览器",

    paidTitle: "支付成功",
    paidDesc: (credits: string) => `${credits} 积分已到账，现在可以继续使用了。`,
    currentBalance: "当前余额",
    balanceUpdating: "正在更新…",
    done: "完成",

    expiredTitle: "订单已过期",
    expiredDesc: "这笔订单超过有效期没有付款，已经关掉了。",
    expiredNoCharge: "没有扣钱，可以重新下单。",
    reorder: "重新下单",

    refundedTitle: "这笔订单已退款",
    /**
     * ⚠️ 两个前身都写错过，方向不同：
     *
     * · 原稿「`${amount}` 已退回原支付渠道，通常 1–3 个工作日到账」—— 许了一个我们执行不了的流程；
     * · 我改的第二稿「相应积分已冲正」—— 同样是替**别人**背书，只是换了个人。
     *
     * **退款全程人工处理，不由代码驱动**（煊 2026-12-04 定）。谁退多少、积分扣不扣、扣多少，
     * 是操作员当时的决定，不是逻辑。所以 legion 拿不到这个事实：
     * · `PaymentGateway` 协议只有 `create_pay_url` / `verify_notify`，没有渠道退款；
     * · dgc 全仓没有任何代码把订单**写**成 `refunded`：只有建单写 `PENDING`、回调写 `PAID`、
     *   超时任务写 `EXPIRED`；`REFUNDED` 只出现在两处终态守卫里被**读**
     *   ⇒ 这一屏今天靠正常路径到不了，到得了的那天也是人标的。
     *
     * ⇒ 只陈述「订单已退款」，钱交给渠道、积分交给账户页（那是真数，我们抄不了）。
     * ⚠️ 别写「N 个工作日到账」：运营承诺，代码保证不了。
     * ⚠️ 别写「积分已冲正 / 已扣回」：操作结果，不是代码事实。
     */
    refundedDesc: () => "这笔订单已退款。款项到账时间以支付渠道为准，积分状况以账户页显示的余额为准。",
    refundedContact: "如果有疑问，请邮件 303359166@qq.com 并提供订单号。",

    unknownTitle: "支付结果需要确认",
    unknownDesc: (raw: string) => `服务器返回了一个我们还认不出的状态（${raw}）。`,
    unknownDontPay: "请不要重复支付。稍后到账户页看余额，或邮件 303359166@qq.com。",
    checkAgain: "再查一次",
    gotIt: "知道了",

    pollFailedTitle: "查不到支付结果",
    pollFailedDesc: "连续 3 次没连上服务器，暂时无法确认。",
    pollFailedSafe: "如果你已经付款，积分不会丢 —— 账本由服务端记账，跟这个窗口没关系。",
    later: "稍后再说",
    recheck: "重新查询",

    closeConfirmTitle: "付款还没完成",
    closeConfirmSub: (expires: string) => `订单会保留到 ${expires} 后`,
    closeConfirmDesc: "现在关掉，你仍然可以在浏览器里把这次付款完成 —— 积分会在付款成功后自动到账，不需要你回来点任何东西。",
    closeConfirmDesc2: "只是这个窗口不会再显示结果，到账户页看余额就行。",
    keepWaiting: "继续等待",
    closeAnyway: "仍然关闭",

    devBadge: "DEV",
    devFakeGateway: "当前是 dev 环境，支付走 fake 网关",
    devFakeGatewayHint: "打开 pay_url 会是假收银台（带「模拟支付成功」按钮），点它就能把订单推成 paid。这是预期行为，不是 bug。",

    unsupported: "当前环境不支持充值",
    notLoggedIn: "请先登录再充值",
  },

  /**
   * **登录页**（issue #552）。
   *
   * ⚠️ 这里**没有** password / forgot / signup / oauth 这几个词 ——
   * 那是因为 legion 的登录方式真的不允许它们存在：
   * 邮箱验证码（两段式）、首次登录自动建号、没有密码。
   * 从官方模板拷文案时最容易把这几句一起拷过来，拷过来就是错。
   */
  auth: {
    /** 产品名 —— 跟侧栏顶部那个一致 */
    appName: "legion",
    title: "登录 legion",
    subtitle: "收验证码登录，不需要密码。",

    /** 两条路：邮箱 / 手机（煎 2026-11-15：「我们是 邮箱 + 手机 两个验证码登录的」）*/
    channelEmail: "邮箱",
    channelPhone: "手机号",

    emailLabel: "邮箱",
    emailPlaceholder: "you@example.com",
    emailInvalid: "邮箱格式不对",

    phoneLabel: "手机号",
    phonePlaceholder: "138 0000 0000",
    phoneInvalid: "请输入 11 位手机号",

    sendCode: "发送验证码",

    codeLabel: "验证码",
    /** 把码发到哪了 —— 用户得能确认自己没打错 */
    codeSentTo: (email: string) => `已发到 ${email}`,
    codeInvalid: "请输入 6 位数字",
    signIn: "登录",

    /** 倒计时未结束 */
    resendIn: (seconds: number) => `${seconds} 秒后可重新发送`,
    resendNow: "重新发送",

    /** 回到第一步（邮箱/号码打错了） */
    changeEmail: "换一个",

    /** 退出登录后在侧栏 toast 里说一句 */
    signedOut: "已退出登录",

    // ── 等待中（**真会等 2-5 秒**：发码要发邮件、登录要写盘）──
    sending: "发送中…",
    signingIn: "登录中…",
    signingOut: "退出中…",

    /**
     * 失败文案 —— **按 `reason` 分，不按 `message` 分**。
     *
     * ⚠️ `message` 是技术原文（可能带 `{"detail":...}` 这种），
     * 只适合塞进日志 / 反馈里，不适合直接给用户看。
     *
     * ⚠️ `invalidRequest` 那一条**不能写成「请重试」**：
     * 那是我方请求拼错，重试一万次结果一样。让用户知道「这是我们的问题」，
     * 比给他一个永远点不通的按钮诚实。
     */
    errBadCode: "验证码不对，或者已经过期了",
    errRateLimited: "发得太频繁了，稍等一会儿再试",
    errSessionExpired: "登录已过期，请重新登录",
    errNetwork: "网络不通，检查一下网络再试",
    errNotSignedIn: "还没登录",
    errMisconfigured: "服务暂时不可用（配置问题，不是你的操作）",
    errInvalidRequest: "请求出错了 —— 这是 legion 的问题，麻烦反馈给我们",
    errUnknown: "出了点问题，稍后再试",

    /** 退出失败 —— **界面仍然显示已登录**（本地 session 是故意保留的） */
    signOutFailed: "退出失败，网络或服务端有问题，请稍后再试",

    /** 启动时还在读磁盘上的登录态（通常一闪而过） */
    checking: "正在检查登录状态…",
  },

  /**
   * 工作台操作的**实时反馈** —— 由 `events/wire.ts` 推送到聊天区。
   * （这是用户操作后立刻看到的「系统消息」，属于产品文案。）
   */
  workbenchEvent: {
    /** 打开 = 注册（= mcp manager 的 enable） */
    opened: (name: string, agent: string) => `已打开「${name}」· 注册给 ${agent}`,
    /** 关掉 = 卸载（软收回） */
    closed: (name: string, agent: string) =>
      `已关掉「${name}」· 从 ${agent} 卸载（历史留着）`,
    // ⚠️ 这里原来的 `collapsed` / `expanded` 两条已删（2026-11-22，煊拍：开合不留言）。
    //    理由：开合是**可逆的视觉状态**，再点一次就回去了 —— 不值得往聊天流里插一条。
    //    别“补回来”，`wire.ts` 的 `workbench/toggle` 已经不再 `say()`（见那里的注释）。
    spokeForYou: (text: string) => `工作台代你说话：${text}`,
    /** 别的会话的工作台实例在说话（当前 UI 下到不了，防御用） */
    otherSession: (agent: string) => `那句话来自「${agent}」的工作台 · 落点不在当前会话`,
  },

  /** 错误 / 状态提示 */
  status: {
    /** server 上找不到带 UI 的工具 */
    noUiTool: (tool: string, available: string) =>
      `server 上没有带 UI 的工具 ${tool}（有的是：${available}）`,
    /**
     * 建 bridge 前拿不到应用版本号（IPC 失败）。
     *
     * ⚠️ 这**不是**致命错（版本号是给 View 看的元信息，降级就能跑），
     * 但得说出来 —— 静默兜底会让「环境不全」永远没人发现。
     */
    noVersion: (reason: string) => `拿不到应用版本（View 会看到空版本号）：${reason}`,
  },

  /**
   * ⭐ 设置（**平台界面**，不是工作台 —— 判据：能不能按会话路由）。
   *
   * 第一版只有「外观」这一栏（主题模式三态）+ provider 第一跳的演示。
   * 左侧其余分类**只是样子**（灰的），真做哪个后续排期定。
   */
  settings: {
    title: "设置",
    close: "关闭",

    /** 左栏分组标题 */
    groupAccount: "账户",
    groupInterface: "界面",
    groupPlatform: "平台",
    groupAbout: "关于",
    /** ⭐ 账户那一栏（2026-10-18：放最上——先是我，然后才是界面偏好） */
    navAccount: "我的账户",

    /** 分类项（灰的那些标 `soon`） */
    navAppearance: "外观",
    navShortcut: "快捷键",
    navGeneral: "通用",
    /** ⭐ 2026-10-17：平台工具（原叫 "provider 那一面"） */
    navTools: "平台工具",
    /** ⭐ 模型供应商（BYOK）—— 设置页那一节（#614） */
    navProviders: "模型供应商",
    navModel: "模型",
    navAuth: "授权",
    navAbout: "关于 legion",
    /** ⭐ 开源许可（#1587）—— 设置里那一节：读随包的 THIRD-PARTY-NOTICES.md */
    navLicenses: "开源许可",

    /** ⭐ webhook 接收端点（#1534）—— Gitea / CI POST 进来 → 传呼 inbox */
    navWebhook: "Webhook 接收",
    webhookSection: "Webhook 接收端点",
    webhookSectionHint:
      "外部服务把事件 POST 到 /api/webhook，转成一封传呼落进收件人的 inbox",
    webhookRunning: "在听：",
    webhookNotRunning: "现在没在听",
    webhookTargetUrlLabel: "目标 URL",
    webhookTargetUrlEmpty: "填了监听地址和端口就有",
    webhookTargetUrlHint:
      "按上面填的监听地址和端口拼出来 —— 保存并打开开关之后这个地址才真在听。",
    webhookBindLabel: "监听地址（IP）",
    webhookBindHint:
      "只能填一个 IP（比如 192.168.0.8）。不能填 0.0.0.0 —— 那是所有网卡；127.0.0.1 只有本机能调。",
    webhookPortLabel: "端口",
    webhookLoopbackHint:
      "现在只绑在本机（127.0.0.1）—— 发请求的机器在别处，就把上面那个地址填成这张网卡的 IP。",
    webhookTokenLabel: "授权标头 token",
    webhookTokenHint:
      "对方的授权标头填 `Authorization: Bearer <这串>`（或直接填这串）。轮换后要把对方那边写的旧值换掉。",
    webhookRotate: "轮换",
    webhookMutedLabel: "静音名单",
    webhookMutedHint:
      "开着的人跳过不投。另外写死一条：触发者本人不投（CI 事件除外 —— 谁触发谁收）。",
    webhookMutedExtraLabel: "名单里还有（不在 agent 名单中）",
    webhookMutedRosterEmpty: "没读到 agent 名单 —— 只能看到已保存的条目",
    webhookUnparsedMuted: "没生效的条目（写错了）",
    webhookSave: "保存并应用",
    licensesLoading: "正在读取开源许可清单…",
    licensesFailedTitle: "读不到开源许可清单",
    licensesFailedHint: "这份清单随安装包分发（licenses/THIRD-PARTY-NOTICES.md）。安装包不完整时会读不到。",
    licensesRetry: "重试",
    licensesExcerpt: (shown: number, total: number) => `已截取前 ${shown} 行（全文 ${total} 行）`,
    licensesMore: "查看更多",
    /** ⭐ 反馈（#1234 / #1557）—— 设置里那一节 */
    navFeedback: "反馈",
    feedbackSub: "遇到问题，或者想提个建议？直接写给我们",
    feedbackCategoryLabel: "类型",
    feedbackCatBug: "问题",
    feedbackCatIdea: "建议",
    feedbackCatOther: "其它",
    feedbackMessageLabel: "反馈内容",
    feedbackMessagePlaceholder: "发生了什么 / 你希望怎么样",
    feedbackMessageHint: (n: number) => `必填，最多 ${n} 字。请不要写密码、密钥之类。`,
    feedbackContactLabel: "联系方式（可选）",
    feedbackContactPlaceholder: "邮箱 / 微信 / QQ",
    feedbackContactHint: "方便的时候能回访你。不填也行。",
    feedbackSubmit: "提交反馈",
    feedbackSubmitting: "提交中…",
    feedbackSent: "已提交，谢谢你的反馈",
    feedbackQueued: "网络不通，已保存在本机，稍后会自动重试",
    feedbackRateLimited: "提交有点频繁，稍后会自动重试",
    feedbackAuthFailed: "反馈通道配置有问题，已保存在本机",
    feedbackEmpty: "写点内容再提交",
    feedbackTooLong: (n: number) => `太长了（最多 ${n} 字）`,
    feedbackContactTooLong: (n: number) => `联系方式太长了（最多 ${n} 字）`,
    feedbackRejected: "内容没通过服务端校验，提交失败",
    /** 未做的分类右侧那个小标 */
    soon: "以后",

    /** 外观页 */
    appearanceSub: "legion 界面的显示方式",

    /* ── ⭐ 通用（#155）—— 专放「无法归类且影响全局」的设置 ──
       ⚠️ 这一节的定位是「没有更好归属 + 影响全局」，**不是**「不好分类的都塞这」。
          它天生是垃圾桶倾向的分类法，半年后会没人敢删里面的东西。
          往里加东西之前先问：有没有更该去的地方？ */
    generalSub: "不属于别处、但影响全局的设置",

    /** 在场感知那一节 */
    presenceSection: "在场感知",
    presenceSectionHint:
      "legion 多久没看到你的操作，就认为你离开了。agent 会据此决定能不能自己拍板。",
    presenceIdleLabel: "多久没操作算离开",
    presenceIdleUnit: "{n} 秒",
    presenceIdleMinutes: "{n} 分钟",
    presenceIdleSecondsOnly: "{n} 秒",

    /** MCP 工具挂载（#1135）—— attach 的 TTL */
    mcpTtlSection: "MCP 工具挂载",
    mcpTtlSectionHint:
      "agent 挂上一个 MCP server 之后，多久没被调用就自动摘掉它。摘掉不影响 server 本身，只是不再占 agent 的上下文。",
    mcpTtlLabel: "多久没用到就摘掉",
    mcpTtlForever: "永久",
    mcpTtlHintForever: "默认：挂上就一直挂着，直到你手动摘掉或重启 legion。",

    /** 消息附件缓存超时清理（#1678 C2）—— 盘上 blob 留多少天 */
    mailKeepSection: "消息附件缓存超时清理",
    mailKeepSectionHint:
      "收到的图片 / 文件会在本机磁盘存一份。超期就清掉那一份（消息本身还在）。",
    mailKeepLabel: "多久没清就删掉",
    mailKeepDays: "{n} 天",
    mailKeepNever: "永不清理",
    mailKeepHintDefault: "默认 30 天。改完最多一小时生效（泵每小时才看一眼）。",
    /**
     * 「永不清理」那一档的说明。
     *
     * ⚠️ 不提「正文保留」那个旋钮（李维斯 25922 nit）—— 设置页上**没有**这一项，
     *    提了会让人去找一个根本不存在的开关。那个符注（只在 body_ttl_secs 也 None 时
     *    才是完全不扫）留在 `mail_pump.rs` 的代码注释里。
     */
    mailKeepHintNever: "永不清理 = 本机的附件文件一直留着，不会自动删。",
    /** 写入失败的原因（后端「读不出来 ⇒ 拒绝写入」的那句） */
    mailKeepSaveFailed: (why: string) => `没改成：${why}`,

    /** 开机自启动（#1719）—— 设置·通用最顶上第一张卡 */
    autostartSection: "开机自启动",
    autostartHint:
      "登录系统后自动拉起 legion。默认关 —— 只有点了「开」才会往系统里写自启项。",
    autostartLabel: "开机自启动",
    autostartOn: "开",
    autostartOff: "关",
    autostartDetail:
      "启动时正常弹出主窗（跟手动打开一样）。回显读的是系统实际状态 —— 在任务管理器的「启动」里关掉后，这里也会显示「关」。",
    autostartSaveFailed: (why: string) => `没改成：${why}`,

    /** agent turn 结束系统通知（2026-12-21）—— 失焦时弹系统通知；声音归 Windows 系统 */
    notifyOnDoneSection: "完成时通知",
    notifyOnDoneHint:
      "伙伴回完一轮、而窗口不在眼前时，弹一条系统通知提醒你。窗口正开着就不会打扰你。",
    notifyOnDoneLabel: "通知开关",
    notifyOnDoneOn: "开",
    notifyOnDoneOff: "关",
    notifyOnDoneDetail:
      "默认开。提示音由 Windows 系统控制（音量 / 专注助手），legion 不单独设。点通知可跳到那个伙伴的聊天。",

    /* ⭐ 授信名单（#1283）—— 见过的地址 + 打标。**只标不拦**（#1062 / #1275）
       ⚠️ 文案不许说成「白名单」/「拦截」：登记只改那个标记，不改收信/叫醒/出站。 */
    mailContactsSub:
      "给你写过信、或被写过信的人。标上名字 = 登记 —— 只是标出来，不拦信，也不放行往他发信。",
    mailContactsLoading: "正在读取授信名单…",
    mailContactsError: "读不到授信名单",
    mailContactsRetry: "重试",
    mailContactsEmpty: "还没有人来过信",
    mailContactsEmptyHint:
      "有人给你写过信（或被写过信），就会自己出现在这里 —— 不用手填地址。",
    mailContactsStateUnknown: "未登记",
    /** 登记过的那一行：`登记：老婆`（跟 Rust `FromTrust::label()` 同一句话） */
    mailContactsRegisteredAs: "登记：{label}",
    mailContactsMeta: "收到 {received} 封 · 发出 {sent} 封 · 最后 {at}",
    mailContactsOnlyInList: "只在名单里，还没见过信",
    mailContactsName: "登记",
    mailContactsRename: "改名",
    mailContactsDelete: "删除",
    mailContactsLabelPlaceholder: "他是谁（必填）",
    mailContactsNotePlaceholder: "备注（可选）",
    mailContactsLabelRequired: "名字不能是空的",
    mailContactsSave: "保存",
    mailContactsCancel: "取消",
    mailContactsSaveFailed: (why: string) => `没改成：${why}`,
    mailContactsNote:
      "登记只改那个标记（「未登记」→「登记：名字」）：不拦信、不改叫醒，也不放行往他发信。",

    /** ⭐ 自检行 —— 「沉默即正常」的 UI 唯一能看出它在工作的地方 */
    presenceSelfCheck: "当前：{state} · {detail}",
    presenceStatePresent: "在场",
    presenceStateAway: "离开",
    presenceStateUnknown: "还不知道",
    presenceDetailIdle: "最后操作 {n}前",
    presenceDetailManual: "手动设的",
    presenceDetailNoSignal: "还没收到任何操作",
    presenceThresholdSuffix: " · {n} 无操作算离开",

    /** 左下角菜单里的两项 */
    presenceMenuPresent: "在场",
    presenceMenuAway: "离开",
    presenceMenuHint: "手动设的「离开」会一直保留，直到你切回「在场」",

    /** badge 的 tooltip */
    presenceBadgeAwayManual: "你设了「离开」—— agent 会自己拍板",
    presenceBadgeAwayIdle: "你已离开 {n} —— agent 会自己拍板",

    /* ── ⭐ 工作签名（2026-12-26）—— 用户自己写的一句话，跟在场状态是两根轴 ── */
    signatureMenuLabel: (sig: string) => `签名：${sig}`,
    signatureMenuEmpty: "签名…",
    signatureDialogTitle: "工作签名",
    signatureDialogHint: "写一句你现在的状态 —— 伙伴看得到。它不改你的「在场 / 离开」。",
    signatureOptionNone: "空签名",
    signatureClear: "清除签名",
    signatureEditList: "编辑备选",
    signatureDoneEdit: "完成",
    signatureAddPlaceholder: "写一条自己的签名…",
    signatureAdd: "添加",
    signatureRemove: "删掉这条备选",
    signatureEmptyList: "备选是空的 —— 点「编辑备选」添几条",
    signatureConfirm: "确定",
    signatureSaveFailed: (why: string) => `没存上：${why}`,

    /* ── ⭐ 语言（#859）—— 三态：跟随系统 / 中文 / English ──
       ⚠️ `languageZh` / `languageEn` 两份表里写的是**同一个值**：
          语言名不该被翻译（中文用户找 English、英文用户找 中文，都得能找到）。 */
    languageSection: "语言",
    languageSectionHint: "界面文案，以及感知里报给伙伴的那一种",
    languageSystem: "跟随系统",
    /** 「跟随系统」那项的副标题 —— 运行时拼上**解析结果**，不拼系统标签 */
    languageSystemCurrent: (name: string) => `当前：${name}`,
    languageSystemHint: "系统语言变了会跟着变",
    languageZh: "中文",
    languageEn: "English",
    languageZhSub: "界面全用中文",
    languageEnSub: "界面全用英文",
    themeMode: "主题模式",
    themeAuto: "自动",
    themeLight: "浅色",
    themeDark: "深色",
    themeAutoHint: "自动 = 跟随系统外观",

    /* 主题卡片的第二行短说明（2026-11-12 外观页重做） */
    themeAutoSub: "跟随系统",
    themeLightSub: "始终亮色",
    themeDarkSub: "始终暗色",
    preview: "效果预览",
    previewText: "正文示例 Aa 中文",
    previewSecondary: "次要文字",

    /** ⭐ 正文出现动画（#265）—— 四个方案 + 开关 */
    enterAnim: "正文出现动画",
    enterAnimHint: "汇报正文在轮次结束时出现，选一种过渡方式",
    enterAnimA: "淡入",
    enterAnimB: "淡入 + 上移",
    enterAnimC: "淡入 + 缩放",
    enterAnimD: "模糊 → 清晰",
    /** 卡片里那行示例文字（用来感受动画，不需要读完） */
    enterAnimSample: "根因找到了。不是这次改坏的，是一直存在的老问题。",

    /* ── ⭐ 快捷键（2026-11-09 起有真内容：回车发送方式） ──
       ⚠️ 将来键位基建起来后，整块会扩展成完整的快捷键面板；
          现在只放「输入框回车语义」这一项（煊：理应住这儿）。 */
    shortcutSub: "键盘怎么用",
    submitMode: "回车发送方式",
    submitModeHint: "只影响聊天输入框",
    /* 四档 —— ⚠️ 顺序跟 `SUBMIT_MODE_ORDER` 一致（从易误发到不易误发） */
    submitModeSend: "回车直接发送",
    submitModeSendHint: "Shift + 回车换行",
    submitModeCmdEnter: "Ctrl / ⌘ + 回车发送",
    submitModeCmdEnterHint: "回车只是换行",
    submitModeDoubleEnter: "双击回车发送",
    submitModeDoubleEnterHint: "按一次换行，连按两次发送",
    submitModeNewline: "回车只换行",
    submitModeNewlineHint: "要发送只能点按钮",

    /* ── ⭐ 键位面板（#304 基建）──
       ⚠️ 这是「回车发送方式」之外的**另一半**：可配置的命令键位。
       分组标题跟 `registry.ts` 的 `GROUP_LABEL_KEY` 一一对应。 */
    hotkeys: {
      title: "命令键位",
      hint: "点键位即可修改，按 Esc 取消",
      search: "搜索命令…",
      empty: "没有匹配的命令",
      unbound: "未绑定",
      recording: "按下按键…",
      reset: "恢复默认",
      resetAll: "全部恢复默认",
      count: (n: number) => `${n} 项`,
      clash: (name: string) => `与「${name}」重复 —— 后者会赢，但你应该知道`,
      recordingHint: "按下新的组合键…",
      group: {
        chat: "对话",
        interface: "界面",
        navigation: "导航",
      },
      cmd: {
        chatAbort: "停止生成（连按两次）",
        voiceInput: "语音输入（长按说话）",
        settingsOpen: "打开设置",
        toggleSidebar: "收起 / 展开侧栏",
        focusInput: "聚焦输入框",
        agentNext: "切换到下一个伙伴",
        agentPrev: "切换到上一个伙伴",
      },
    },

    /** ⭐ provider 那一面（同一个动作，agent 也能调） */
    toolBadge: "平台工具",
    toolInherit: "全体 agent 默认继承（平台注入，非 MCP）",
    /** dev 调试区：legion_show 的打开按钮 */
    openDoc: "打开文档",
    docPathPlaceholder: "/path/to/document.pdf",
    docOpened: (name: string, pages: number) => `已打开 ${name}（${pages} 页）`,
    docOpenFailed: (why: string) => `打开失败：${why}`,
    /** dev 调试区：legion_show 的默认提示 */
    /** legion_show：一律开副本这条规则（不是可配项） */
    showCopyRule: "打开时一律用副本，原件不会被改动；要留存请用「另存为」。",
    showHint: "跟 agent 调 tool 走同一个实现",
    /** dev 调试区：还没接调试入口的工具 */
    noDebugYet: "（这个工具还没有调试入口）",
    /** 平台工具这一栏的副标题 */
    toolsSub: "legion 自己提供给 agent 的能力。全体 agent 默认继承，不需要装。",

    /* ══════════════════════════════════════════════════════════
       平台工具页：分组（2026-11-12 重做，#410 第 3 节）

       ⚠️ 分组是**呈现层**的知识（谁跟谁是一伙的），定义在
          `$lib/tools/registry.ts` 的 `TOOL_GROUP`。这里只管文案。
       */
    toolGroupPresent: "呈现",
    toolGroupPresentSub: "让用户看见东西",
    toolGroupWeb: "联网",
    toolGroupWebSub: "出网取信息（会花积分）",
    toolGroupSelf: "自查",
    toolGroupSelfSub: "agent 查自己",
    toolGroupTodo: "待办",
    toolGroupTodoSub: "读写 todo",
    toolGroupOther: "其他",
    toolGroupOtherSub: "还没归类的",

    /**
     * ⭐ **给人读的一句摘要**（2026-11-12）
     *
     * ⚠️ 跟 `ToolDescriptor.description` 是**两回事**：那个是写给 agent 的
     * （“这是你的眼睛” / “你上次接了没做完”），不能直接放在给人看的界面里。
     *
     * 查不到的名字 ⇒ 兜底回 `toolSummary(description)`（还是能用，只是语气错位）。
     * 所以加平台工具时**不强制**在这里登记。
     */
    toolSummary: {
      legion_show: "把文档推给用户看 —— 一律开副本，原件不改",
      "legion-websearch": "联网搜索（走 dgc）—— 每次调用扣积分，默认开启、可按需关闭",
      // ⚠️ 必须跟上面那条**成对存在**：漏了不会报错，只会静静用 desc 兜底 ——
      //    而 datapro 的 desc 开头是「查专业数据集（工商 / 金融 / 学术等权威档案）」，
      //    当成「给人看的一句话」用会显得很长、也没说清默认状态。
      "legion-datapro": "查专业数据集（工商 / 金融 / 学术）—— 每次调用扣积分，默认开启、可按需关闭",
      legion_vision: "看本地图片 —— 截图、UI 稿、图表",
      legion_account: "读账户与额度 —— 余额、今日 / 本月已用",
      legion_audit: "查自己干过什么（工具调用流水，最近 20 条）",
      legion_audit_detail: "某一次调用的完整记录（原文，不截断）",
      legion_audit_dump: "把一整天调用连结果全文落成文件，只回路径",
      legion_chat_dump: "把一整天聊天记录落成文件，只回路径（工具正文给审计 seq）",
      legion_todo_list: "读条目（原始查询，不预置「我的」）",
      legion_todo_my: "派给我、还没做完的",
      legion_todo_status: "只回计数不回正文 —— 看全貌用这个",
      legion_todo_groups: "目录结构：分组 → 列表 → 哪条没归组",
      legion_todo_add: "新建一条",
      legion_todo_update: "改内容 / 状态 / 归属 / 截止 / 标签 / 星标",
      legion_todo_note: "追加笔记（只能增，不能改删）",
      legion_todo_claim: "认领 = 归属设成我 + 状态 doing，一次改完",
      legion_todo_delete: "收起（软删，数据还在、能改回来；只能收自己的）",
    } as Record<string, string>,

    /** dev 态：展开/收起某个工具的调试区 */
    toolDebug: "调试",
    toolDebugCollapse: "收起",
    /** 拿不到平台工具清单（IPC 失败）—— 不要渲染一片空白让人以为界面坏了 */
    toolsEmpty: "拿不到平台工具清单。",
    toolsRetry: "重试",

    /* ══════════════════════════════════════════════════════════
       伙伴（第 4 节）—— 列表 + 创建 agent
       ══════════════════════════════════════════════════════════

       ⚠️ **界面上不出现技术细节**（2026-10-25 煊定）：
       不写 `~/.legion/profiles/` 这种路径、不写「字节数」、不写「房间」（域模型术语）。
       用户只需要知道「我身边有谁」和「新建一个伙伴要填什么」。
       */
    navPartners: "伙伴",
    /** ⭐ 授信名单（#1283）—— 紧跟伙伴：楼里的人 vs 楼外的人 */
    navContacts: "授信名单",
    partnersSub: "住在这台机器上的伙伴",

    /* ── 列表状态：三种必须分开，不能合并成一个空列表 ── */
    partnersLoading: "正在找……",
    partnersEmpty: "还没有伙伴。",
    partnersError: (why: string) => `找不到伙伴列表：${why}`,
    partnersRetry: "重新找",

    /* ── 通讯录（v3 稿）── */
    partnersSearch: "搜索伙伴…",
    /* ⚠️ 「搜不到」和「一个都没有」是两种空，不能共用一句 */
    partnersNoMatch: (q: string) => `没找到「${q}」`,
    partnersBack: "返回列表",
    partnersPickOne: "选一个伙伴看看",
    partnerRemove: "移除",

    /* ══════════════════════════════════════════════════════════
       ⭐⭐ 伙伴详情 · 「通信」tab（2026-11-29）—— 微信 iLink 绑定入口
       ══════════════════════════════════════════════════════════

       ## 文案里必须说清的三件事（少一件小白就卡住）

       1. **绑给谁** —— 用户是在「阿德」的页上点的，号就归阿德。
          不说的话他会以为「登了就是我的」，然后发现微信息跑到阿德那去了。
       2. **什么时候能收** —— 扫完就直接热重载（停旧循环→起新的），
          但中间要 join 一轮长轮询（最多几十秒），所以得说「在让它生效」。
          只有热重载**失败**时才退回「重启」那句 —— 不静默退回。
       3. **断开只影响本机** —— 上游那边没变。不说的话他以为「我的微信解绑了」。
    */
    partnersTabDetail: "详情",
    partnersTabChannel: "通信",

    channelWeixin: "微信",
    channelWeixinDesc: "连上之后，这个伙伴能通过微信跟你说话。",
    channelNotBound: "未连接",
    channelConnect: "连接微信",
    /** 绑给别的伙伴时显示 —— ⚠️ **不能显示成空白**，空白等于「不存在」 */
    channelBoundTo: (name: string) => `已由「${name}」绑定`,
    channelBoundToSelf: "已连接",
    channelBoundToOtherHint: (name: string) =>
      `一个微信只能绑一个伙伴。要改绑到这个伙伴，先去「${name}」那里断开。`,
    channelConflictTitle: "有多个伙伴都存着微信登录信息",
    channelConflictBody: (names: string) =>
      `${names} 都有微信 token。一个微信只能绑一个伙伴 —— 现在微信一条都不通。去这些伙伴里删掉多余的。`,
    channelNoAgents: "还没有伙伴。先建一个，再把微信绑给它。",
    channelLoadFailed: (why: string) => `读不出绑定状态：${why}`,
    channelRetry: "重试",
    channelDisconnect: "断开连接",
    channelDisconnectConfirm: "断开之后这台机器就不再收、也不再发这个微信。微信那边不会变。确定吗？",
    channelCustomEndpoint: "（用了自定义接入点）",
    /** 解绑后的热重载失败 —— 文件没了但旧循环还在跑，必须说出来 */
    channelApplyFailed: (why: string) => `绑定改动已落盘，但收发循环没切过来：${why}。重启 Legion 一下。`,

    /* ── MCP 通道投影（#1229 ④）── */
    /** 只列**此刻连上的**（tools 只在 ready 时有）—— 不写「你有几条通道」 */
    channelMcpSection: "MCP 通道（现在连上的）",
    channelMcpLoadFailed: (why: string) => `读不出 MCP server 列表：${why}`,

    /* ── 扫码 dialog ── */
    loginTitle: "扫码登录微信",
    loginBindNote: (name: string) => `这个微信会绑给「${name}」—— 以后它的来信只送到这里。`,
    loginScanHint: "用手机微信扫这个码",
    loginWaiting: "等扫描…",
    loginScanned: "扫到了。在手机上点「确认登录」。",
    loginExpired: "二维码过期了。",
    loginExpiredRetry: "换一张",
    loginConfirmed: "登录成功",
    /** ⚠️ **只在热生效失败时** 才出现 —— 成功那条路径不给用户看到「重启」两个字 */
    loginRestartNote: "已保存，但没自动生效 —— 重启 Legion 之后才生效。",
    loginApplying: "在让它生效…（最多几十秒，别关窗口）",
    loginApplied: "已生效 —— 现在就能收发微信了。",
    loginApplyFailed: (why: string) => `已保存，但没自动生效：${why}`,
    loginCancel: "取消",
    loginNeedVerifyCode: "微信要求输入数字验证码。这个版本还没做这个输入框。",
    loginAlreadyBound: "这个微信号已经绑在别处了。",
    loginFailed: (why: string) => `登录失败：${why}`,
    loginQrFailed: "二维码没请求下来，重试一下。",
    loginUnknownStatus: (raw: string) => `上游给了个没见过的登录状态（${raw}）。`,

    /* ── ⭐ 换头像 dialog（2026-11-12） ── */
    avatarPickTitle: "换个头像",
    toastAvatarAfterCreateFailed: (why: string) =>
      `伙伴建好了，但头像没存上：${why}。在详情区点它的头像可以再试`,
    avatarSaveFailed: (why: string) => `头像没存上：${why}`,
    avatarPickHint: "选一个形状和颜色。它的头像会显示在侧栏、聊天头和你跟它的每条对话旁边。",
    avatarPreviewLabel: "预览",
    avatarPreviewHint: "选好之后点「保存」",
    avatarShape: "形状",
    avatarColor: "颜色",

    /* ── ⭐ 头像与水印（2026-11-12） ── */
    avatarSection: "头像",
    avatarSectionHint: "伙伴在你身边的样子",
    avatarAnim: "动画",
    avatarAnimHint: "关掉之后头像是一张静态图",
    avatarFollow: "跟随鼠标",
    avatarFollowHint: "眼睛跟着光标转",
    watermarkSection: "聊天头像水印",
    watermarkSectionHint: "聊天区背景里那个很大的半透明头像",
    watermarkOn: "背景水印",
    watermarkOnHint: "关掉之后聊天区是纯色背景",
    watermarkAnim: "水印动画",
    watermarkAnimHint: "轻微呼吸，让它不像一张贴图",
    watermarkFollow: "跟随鼠标视线",
    watermarkFollowHint: "开着之后整张水印会朝向光标 —— 面积大，可能会抢注意力",
    /* ── 图解展示模式（2026-11-14） ── */
    figureSection: "图解展示",
    figureSectionHint: "回复里的 ```mermaid 图怎么显示",
    figureModeExpanded: "直接展开",
    figureModeExpandedHint: "图直接展开，最高 500px（超长图会被裁切，点全屏看全图）",
    figureModeCollapsed: "收起",
    figureModeCollapsedHint: "只显示一行标题，点一下才展开",
    figureExpandHint: "点击展开",
    figureFullScreen: "全屏",
    figureClose: "关闭",
    /** #677：全屏浮层里的「存为 PNG」按钮 */
    figureSavePng: "存为图片",
    figureSavePngFailed: "保存图片失败",
    figureFailRender: "⚠ 图渲染失败，下面是原始内容",
    figureFailLoad: "⚠ 图库加载失败，下面是原始内容",
    figureFailTimeout: "⚠ 图库加载超时，下面是原始内容",
    /** ⭐ #548：带行号的错误摘要（给 agent 看的关键线索） */
    figureErrorAtLine: (line: number, message: string) => `第 ${line} 行：${message}`,
    /**
     * ⭐ #640 续：自动修正过就说一句。
     *
     * ## ⚠️ 为什么必须告诉用户
     *
     * 「图能看了」不等于「源码是对的」。不说的话 agent 下次还会写 `\"`。
     * 2026-11-20 那张图画坏了 23 次，一次都不知道 —— 这条就是补那个洞。
     */
    figureRepaired: (count: number) => `已自动修正 ${count} 处标签里的引号`,
    /**
     * ⭐ #640 续：兜底规则 → 「这个坑怎么绕」。
     *
     * ⚠️ 挂在**规则**上，不是挂在报错的 token 名上 ——
     * 实测同一个 `\"` 会报 `DIAMOND_START` 或 `STR`，按 token 归因方向就错了。
     */
    figureRepairHelp: {
      escapedQuote:
        "标签里要写双引号时用 #34;，不能用反斜杠转义（mermaid 引号内不支持转义）。",
    },
    /* mermaid 图类型名（header 上的标签） */
    figureKinds: {
      chart: "图表",
      flow: "流程图",
      sequence: "时序图",
      classDiagram: "类图",
      state: "状态图",
      er: "关系图",
      gantt: "甘特图",
      pie: "饼图",
      mindmap: "思维导图",
      timeline: "时间线",
      journey: "旅程图",
      git: "提交图",
      quadrant: "象限图",
      generic: "图解",
    },
    save: "保存",

    newPartner: "新建伙伴",
    /* 老 profile 没有个性设定 —— ⚠️ 显示「未设定」，不编默认值 */
    noMemory: "还没有记忆",

    /* ── 创建表单 ── */
    createTitle: "新建伙伴",
    /* 入职申请表（v2 稿的视觉：表格线 / 编号 / 签署栏）
       ⚠️ 不为像表而加无用字段 —— 工号/部门对 agent 不成立 */
    rowId: "标识",
    cancel: "取消",

    /* ① id */
    idPlaceholder: "例如 adai",
    idHint: "英文小写字母、数字、下划线",
    idTooShort: "至少 2 个字符",
    idTooLong: "最多 24 个字符",
    idNoUpper: "不能有大写字母 —— 用小写",
    idNoChinese: "不能用中文 —— 这是它的名字",
    idNoSpace: "不能有空格",
    idBadChars: "只能用小写字母、数字、下划线",
    idReserved: (v: string) => `「${v}」是系统保留名，换一个`,
    idTaken: "已经有同名伙伴了",

    /* 昵称 */
    nickLabel: "昵称",
    /* ⭐ 随机英文名（nickname = id）的「再抽一个」按钮 —— 不提交，只换两个框里的值 */
    nameShuffle: "换一个",
    nickPlaceholder: "例如 阿呆",
    nickRequired: "必填",
    nickTooLong: "昵称最多 12 个字",
    /*
     * ⚠️ 这句原来写的是「头像会显示「X」」—— 那等于告诉用户「头像 = 昵称首字母」，
     *    跟他能不能自己挑**直接打架**（issue #771 的就是被这句话误导的）。
     *    现在改成「兜底」口径：不选才用它。
     */
    nickAvatarHint: (a: string) => `不选头像就用「${a}」兜底`,
    /* 挑好了 —— 这句要能让人知道「还能换」，否则又变成「看起来定死了」 */
    nickAvatarPicked: "头像挑好了 —— 想换就点上面的头像",
    nickHint: "你平时怎么叫它 —— 工牌和左栏头像都取这个名字。",

    /* ② 个性底色 */
    personalitySection: "个性底色",
    personalityDesc: "挑几笔就好。不选也行 —— 让它自己长。",
    notSet: "不预设",
    /** ⭐ 音色偏好（#1510）—— 聊天朗读用男女声 */
    voiceLabel: "朗读音色",
    voiceFemale: "女♀",
    voiceMale: "男♂",
    /** ⭐ 备注标签（2026-12-14）—— 用户给伙伴贴的一句话，纯展示、不进上下文 */
    noteLabel: "备注",
    noteEdit: "编辑",
    notePlaceholder: "填岗位、负责内容…（最多 200 字）",
    noteEmpty: "还没填备注",
    /** ⭐ 经验条的 aria-label（issue #443）—— 屏幕阅读器读它，不是可见文案 */
    growthBar: "记忆成长进度",
    /**
     * ⭐ 经验条的数值（issue #443）：`136 / 160（还差 24）`
     *
     * ⚠️ **不带单位「条」**（煊 2026-11-22 拍板）—— 它就贴在 Lv 和进度条旁边，
     *    「这是几条记忆」已经由上下文说完了，再写一个字只是噪音。
     *    英文同构去掉 `memories`，别只改一边。
     */
    growthAmount: (count: number, next: number, remaining: number) =>
      remaining > 0 ? `${count} / ${next}（还差 ${remaining}）` : `${count} / ${next}`,

    /* 四个轴 */
    axisExpressiveness: "表达量",
    axisThinking: "思维",
    axisPosture: "姿态",
    axisTemperament: "情绪",
    terse: "话少", verbose: "话多",
    rigorous: "严谨", divergent: "发散",
    proactive: "主动", easygoing: "随和",
    calm: "冷静", warm: "热忱",

    /* ③ 自定义 */
    customSection: "评价",
    customDesc: "用一个词说说它给你什么感觉。",
    customPlaceholder: "输入后按 Enter",
    /* ⚠️ 标准 Tag Input 的提示语：只在超长/到上限/重复时才出现，不常驻 */
    tagLimitHint: (left: number, max: number) => `还可以加 ${left} 个，每个不超过 ${max} 个字。`,
    tagTooLong: (over: number) => `超了 ${over} 个字，删掉几个`,
    tagFull: (max: number) => `已经 ${max} 个了 —— 想删就点标签上的 ×，或按 Backspace`,
    tagDuplicate: (v: string) => `「${v}」已经加过了`,
    tagRemove: (v: string) => `删除 ${v}`,
    tagPasteReport: (added: number, skipped: number) =>
      `加了 ${added} 个，跳过 ${skipped} 个（重复 / 超长 / 到上限）`,

    /* 工牌 */
    badgeUnnamed: "未命名",
    badgeTags: "评价",
    badgeUntagged: "未填",
    /* ⭐ 详情区「改评价」入口（issue #772）—— 四轴仍然不可改 */
    badgeEdit: "改",

    /* 移除（⚠️ 软禁用 #1523：记忆留在原地、可恢复，不挪目录、不真删） */
    deleteTitle: (name: string) => `移除 ${name}？`,
    deleteBody: "它会从伙伴列表里消失。记忆和所有数据仍留在原地，不会删掉任何东西，随时能请回来。",
    deleteConfirmPrompt: "确认的话，输入它的 id：",
    deleteConfirmPlaceholder: "输入 id",
    deleteSafeNote: "不会删掉任何东西 —— 只是让它隐身，之后能在下方「已移除」里请回来。",
    deleteCancel: "算了",
    deleteConfirm: "移除",
    deleteNoMemory: "还没有记忆",
    /* 归档里的「记忆大小」用 MB —— 字节用户没法一眼判断大小 */
    toastDeleted: (name: string) => `${name} 已移除，可在「已移除」里请回来`,
    toastRenamed: (name: string) => `昵称改成「${name}」了`,
    toastRenameFailed: (why: string) => `改昵称失败：${why}`,
    renameHint: "点一下改昵称",
    deleteFailed: (why: string) => `移除失败：${why}`,

    /* 已移除区（软禁用 #1523） */
    removedTitle: "已移除",
    removedEmpty: "没有已移除的伙伴",
    removedRestore: "请回来",
    removedRestoring: "请回中…",
    toastRestored: (name: string) => `${name} 已请回来`,
    toastRestoreFailed: (why: string) => `请回失败：${why}`,

    /* 二次确认 */
    confirmTitle: "确定要提交吗？",
    /*
     * ⚠️ 原来是「以下内容提交后无法修改」—— #772 之后这句话**不成立了**：
     *    昵称和评价都能改（`id` 和四轴才锁死）。弹窗里摆着能改的东西却说不能改，
     *    是在误导人少做一次尝试。
     */
    confirmBody: "再看看这几项：",
    confirmId: (id: string) => `id：${id}`,
    confirmNick: (nick: string) => `昵称：${nick}`,
    confirmTraits: (traits: string) => `个性底色：${traits}`,
    confirmTraitsUnset: "个性底色：（未设定）",
    confirmTags: (tags: string) => `评价：${tags}`,
    confirmTagsUnset: "评价：（未填）",
    confirmWarn:
      "id 和个性底色建完就定死了 —— 要改只能让它离开再重新建，届时它的全部记忆会一起消失。昵称和评价之后随时能改。",
    confirmThinkAgain: "再想想",
    confirmOk: "确认提交",
    submitApply: "提交申请",
    creating: "正在提交……",
    createFailed: (why: string) => `没建成：${why}`,

    /* ── ⭐ 模型供应商（BYOK）—— #614 ── */
    providersSub: "接你自己的模型网关（用自己的 key、走自己的账户）",
    providersEmptyTitle: "一条都还没配",
    /**
     * ⚠️ 顺序是刻意的：「不配也能用」必须在 CTA **前面**。
     * 反过来先喊「去配置！」会让不想折腾的人以为这是必填项。
     */
    providersEmptyBody:
      "这里有两条路：直接用平台自带的模型（不用配），或者接一个你自己的网关。",
    providersEmptyCta: "新建供应商",
    providersLoadFailed: "读不到配置文件",
    providersRetry: "重试",
    providersNew: "新建",
    providersEdit: "编辑",
    providersDelete: "删除",
    providersSave: "保存",
    providersSaving: "保存中…",
    providersCancel: "取消",
    providersTest: "测试连接",
    providersTesting: "正在测试…",
    providersTestOk: (n: number) => `通了 —— 这个网关能拉到 ${n} 个模型`,
    providersTestSample: (s: string) => `比如：${s}`,
    providersDetailEmpty: "从左边选一条，或者新建一条。",
    providersDetailTitle: "详情",
    providersNewTitle: "新建供应商",
    providersEditTitle: (name: string) => `编辑「${name}」`,
    providersFieldId: "标识",
    providersFieldIdHint: "只能有字母 / 数字 / - / _。它会写进每个 agent 的配置，建好后别改。",
    providersFieldName: "显示名",
    providersFieldNameHint: "留空就用标识。",
    providersFieldUrl: "地址",
    /**
     * ⚠️ 这句改过（#902）—— 以前写的是「不带 /v1，带了也会被削」，
     * 而**代码其实会偷偷补上**。用户照着这句填了不带 /v1 的地址，
     * 结果被补了个 /v1 → 火山那类上游必 404。
     *
     * 现在语义是「照抄上游的完整前缀」：写什么就发什么，不削不补。
     */
    providersFieldUrlHint:
      "照抄上游的完整地址前缀 —— 它的接口在 /v1 下面就把 /v1 写上（这里不会再帮你削或补）。",
    providersFieldKey: "API Key",
    providersFieldKeyKeepPlain: "已经配了（明文存在配置文件里）—— 留空表示不改",
    providersFieldKeyKeepSecret: (name: string) =>
      `已经配了（存在 secrets/${name}）—— 留空表示不改`,
    providersFieldKeyHint:
      "新填的会明文存进 providers.toml —— 那个文件会被备份，也可能被贴进对话。",
    providersFieldModels: "模型清单",
    providersFieldModelsHint:
      "可选，每行一个模型 id。填了就不再调 /models 去拉 —— 上游没有 /models 时（比如火山方舟 Agent Plan）必须填，否则菜单里一个模型都选不到。",
    providersModelsAuto: "自动拉（/models）",
    providersKeyNone: "还没配 key",
    providersKeyPlain: "明文",
    providersKeySecret: (name: string) => `secrets/${name}`,
    providersDeleteTitle: (name: string) => `删掉「${name}」？`,
    /**
     * ⚠️ 这句话必须说 —— 用户会以为 key 也一起没了。
     * 实际不删（secrets/ 跟 MCP 共用命名空间）。
     */
    providersDeleteBody:
      "只会删掉 providers.toml 里那一段。key 文件不会被删 —— secrets/ 是跟 MCP 共用的，可能有别的东西在用。",
    providersDeleteConfirm: "删掉",
    providersSaveFailed: (why: string) => `保存失败：${why}`,
    providersNotice: "配置文件已保存，但这条现在还用不上（见上面的提示）。",
  },

  /**
   * ⭐ 我的待办（平台模块第一个真实现）。
   *
   * ⚠️ 标题用**第一人称**（「我的待办」）—— 廉价但有效的归属暗示：
   * 这是我的，不是它的（v9 规范）。
   */
  /**
   * **记录查询弹窗** —— 聊天记录 / 工具记录。
   *
   * ⚠️ 文案原则：**别在 UI 里教原理**。
   * 「三态」「态势」这类词是给开发看的，用户看到的应该是
   * 「成功 / 失败 / 没结果」这种一眼懂的词。
   */
  records: {
    title: "记录查询",
    /** 日期图案（`{y}` `{m}` `{d}` 会被替换）—— ⚠️ 纯函数 `fmtDay` 不含语言 */
    dateFull: "{y}年{m}月{d}日",
    dateShort: "{m}月{d}日",
    /** 日历月份标题 */
    monthTitle: "{y}年{m}月",
    /** 周一为第一列 */
    weekdays: ["一", "二", "三", "四", "五", "六", "日"],

    close: "关闭",
    menuEntry: "记录查询",
    tabChat: "聊天记录",
    tabTool: "工具记录",
    searchChat: "搜聊天内容…",
    searchTool: "搜工具名 / 参数 / 结果…",
    toolNameFilter: "按工具名",
    pickDay: "按日期查",
    clearDay: "清除日期",
    prevMonth: "上个月",
    nextMonth: "下个月",
    oneDayOnly: "只选一天 · 没记录的日子不可选",
    noRecords: "没有记录",
    chatHint: "按时间倒序",
    all: "全部",
    succeeded: "成功",
    failed: "失败",
    /** ⚠️ 不是「失败」—— 是「请求了但没收到结果」 */
    pending: "没结果",
    loading: "加载中…",
    loadFailed: "读取失败：",
    loadMore: "加载更多",
    emptyChat: "这个条件下没有聊天记录",
    emptyTool: "这个条件下没有工具调用",
    emptyHint: "换一天、换个关键词试试",
    /** `{n}` = 这个 agent 一共多少条（不带筛选） */
    scanned: "这个 agent 一共 {n} 条工具调用",
    /** `{n}` = 当前显示多少 */
    showing: "显示 {n} 条",
    /** `{m}` 显示 / `{n}` 符合条件 / `{s}` 全部 */
    showingOf: "显示 {m} / 符合条件 {n} · 共 {s} 条",
    toolDetail: "工具调用详情",
    turnDetail: "这一轮的完整记录",
    resultLabel: "结果",
    elapsed: "耗时",
    resultSize: "结果大小",
    argsFull: "参数（全文）",
    resultField: "结果",
    /**
     * ⭐ 轮次还没收尾 —— `chat_message` 是 **TurnEnd 才写**的。
     *
     * ⚠️ 这句和下面的 `resultLost` **不能合成一句**（#387 A5 / §2.4）：
     * 实测 238 条「无正文」里 232 条是这个，只有 6 条是真丢。
     * 说成「没落库」就是在说一件跟绝大多数记录无关的事。
     */
    resultUnfinished:
      "这一轮还没写完 —— 结果要到轮次收尾时才落盘。这里是「还没有」，不是「丢了」。",
    /** 轮次已收尾但正文不在库——这时候才叫丢 */
    resultLost: "结果丢了 —— 这一轮已经收尾，但库里没有这份正文。",
    /** 同上，但知道当时声明多大。`{n}` = 字节数 */
    resultLostSized: "结果丢了 —— 这一轮已经收尾，当时声明 {n} B，但库里没有正文。",
    /** 折叠时分隔头尾。`{n}` = 省略的字节数，`{total}` = 原文总字节（A3：不许静默少给）*/
    resultFolded: "…… 中间省略 {n} B（原文共 {total} B）……",
    /**
     * ⚠️ A7：写入时就被截断的超大结果（实测 105 条）。
     * 它们的 `content` 是「摘要 + 尾」，**不是全文**——不能当全文摆。
     */
    resultWriteTruncated: "⚠️ 这份正文在写入时就被截断了 —— 下面只有尾部，不是全文。",
    /** `{p}` = 当时落的临时文件路径（很可能已经被系统清了）*/
    resultFileHint: "当时落的临时文件：{p}（在临时目录，系统可能已经清掉）",
    /** 失败原因（`detail` 有值才出现）—— 最该看原因的地方以前反而没画（#387 §1.2 倒挂）*/
    failReason: "失败原因",
    /** `{d}` = 耗时 */
    thisTurn: "这一轮 {d}",
    abnormalEnd: "非正常收尾",
    normalEnd: "正常收尾",
    turnNotFound: "找不到这一轮（可能已经被清理）",
    turnEmpty: "这一轮没有消息",
    readonlyNote: "这是记录，不能在这里继续对话 —— 要接着说，回主界面。",
  },

  todo: {
    title: "我的待办",
    /** 智能视图（左树上半部分）*/
    views: {
      all: "任务",
      starred: "重要",
      planned: "计划内",
      assigned: "已分配",
    },
    /**
     * ⭐ **同一个列表的两种呈现方式**（不是两个实体）。
     * 「board 不过是 todo-list 的 board 呈现 / list 呈现」（煊 2026-10-18）
     */
    viewsMode: {
      list: "列表",
      board: "看板",
    },
    /** 自动通知总开关（喇叭按钮，省 token） */
    notify: {
      on: "改动 todo 会通知相关的人和 agent",
      off: "已关闭自动通知，改动 todo 不会叫醒任何人（省 token）",
      toggle: "切换自动通知",
    },
    /** 左树的分节标题 */
    sections: {
      views: "智能视图",
      groups: "分组",
      ungrouped: "未分组",
    },
    /** 窄屏（中/小档）的「列表导航」汉堡按钮（#1568） */
    tree: {
      toggle: "列表导航",
    },
    /** 计数（"5 项"）。⚠️ 空态说 0 项，加载/错误态**不显示计数** */
    count: (n: number) => `${n} 项`,
    /** 列表视图的分组标题 */
    groupHeadings: {
      doing: "进行中",
      pending: "待办",
      done: "已完成",
      /** 只在「看全部」时出现 —— 查到了就得画，藏起来等于对数据撒谎 */
      cancelled: "已取消",
    },
    /** 看板三列 */
    boardColumns: {
      pending: "待办",
      doing: "进行中",
      done: "已完成",
    },
    /** 条目上的小标签 */
    badge: {
      me: "我",
      doing: "进行中",
      starred: "重要",
      /**
       * 「待审批」/「已通过」—— 条目徽标这一层**只存这一份**。
       *
       * ⚠️ 2026-12-06（#1382 阶段③）：原来 `drawer.pendingReview` 和这里各存一份
       *    （同一个概念、同一个词，改标点要改两处），现在合并了 —— 抽屉也引用这里的 key。
       *
       *    方向是「抽屉引用 badge」，不能反过来：`badge` 是**条目徽标**这一层
       *    （列表行 / 看板卡片 / 抽屉状态行都显示它），`drawer` 是容器层。
       *    底层反过来依赖容器层，那会「动抽屉就连带炸面板」。
       */
      pendingReview: "待审批",
      approved: "已通过",
      /**
       * 「N 条笔记」—— 列表行 / 看板卡片的**悬停与读屏**文案（视觉上只有「图标+数字」）。
       *
       * ⚠️ 参数收 `string` 而不是 `number`：跟 `createdByAgent` 同一套签名，
       *    `check:i18n` 对双语的函数签名一致性比较敏感（一边 number 一边 string 会被拦）。
       */
      noteCount: (n: string) => `${n} 条笔记`,
      /** "阿呆记的" —— 让人看出这条是谁记的 */
      createdByAgent: (name: string) => `${name}记的`,
    },
    /** 操作 */
    actions: {
      add: "新建",
      addItem: "新建一条",
      addFirst: "新建第一条",
      /** ⭐ ↵ 按钮的 aria-label —— 它既是提示也是"提交"的鼠标版 */
      submit: "新建（Enter）",
      submitHint: "按 Enter 就能新建",
      retry: "重试",
      openDataDir: "打开数据目录",
      includeDone: "显示已完成",
      onlyOpen: "只看未完成",
      /** 左栏底部：新建列表 / 新建组 */
      newList: "新建列表",
      newGroup: "新建组",
      newListPlaceholder: "列表名称，回车确认",
      newGroupPlaceholder: "组名称，回车确认",
      createConfirm: "新建",
      /** 改名（双击左树条目 / 点标题旁的 ✎） */
      renameList: "重命名列表",
      renameGroup: "重命名组",
      /** 挂在 title 上：告诉用户"可以双击改名"（不占视觉位置） */
      renameHint: "双击可改名 · 拖动可移入/移出分组 · 右键更多",
      /** 右键菜单 */
      moveOut: "移出分组",
      /**
       * ⭐ 条目右键菜单：把它挪到**另一个列表**（2026-12-06 煊定：只做右键菜单）。
       *
       * ⚠️ 跟上面的 `moveOut`（列表 → 移出分组）不是同一条轴：
       *    `moveOut` 动的是**列表**的归属组，这里动的是**条目**的归属列表。
       *    两个词都以「移」开头，但一个是结构、一个是内容，别混。
       */
      moveTo: "移动到",
      /**
       * ⭐ 右键菜单的「派给 ▸」（煊 2026-12-07：「todo item 右键菜单加入 assign,
       *    让用户可以快速 assign 给别人」）。
       *
       * ⚠️ 不叫「指派」也不叫「归属」：`drawer.assignee` 那个「归属」是**名词**
       *    （一个栏位的标签）；这里是个**动作**。菜单里的每一项都该读起来像动作。
       */
      assignTo: "派给",
      /** 「派给」子菜单的第一项 —— 把条目变回没人认领（后端收到的是空串） */
      assignNone: "未指派",
      /** 子菜单里「不属于任何列表」那一项 —— 移出后只在「任务」视图里看得见 */
      moveToNone: "无列表（只留在「任务」里）",
      deleteList: "删除列表（移到废纸篓）",
      deleteGroup: "删除分组",
      /** ⭐ v7：条目右键菜单的「移入废纸篓」（只给 done 条目） */
      trashItem: "移入废纸篓",
      /** ⭐ 打星 —— 行尾的星标按钮（hover 才显，打上了就常亮） */
      star: "标记重要",
      unstar: "取消重要",
      /**
       * ⭐ 勾选圈的 aria-label（#14）。
       *
       * ⚠️ 原来写的是 `aria-label={item.content}` —— 读屏用户听到的只是任务内容，
       * 不知道这是个**可以勾的按钮**，也不知道勾下去会发生什么。
       * 文案要说出「动作」：能做什么，而不只是「这是什么」。
       */
      markDone: (name: string) => `标记完成：${name}`,
      /**
       * ⭐ done 条目的勾选圈 —— **点不动了**（煊 2026-12-07：「已完成不允许通过 ui 改状态」）。
       *
       * ⚠️ 文案必须说清楚**为什么点不动、要退回该去哪**：读屏用户光听到
       *    「已完成：X」只知道状态，不知道下一步。而这个按钮在 done 时
       *    实际效果是「打开详情」（不拦冒泡），所以末尾直接点出那个入口。
       *
       * ⚠️ 原来这里还有个 `unmarkDone`（取消完成：X）—— 圆圈双向行不通之后
       *    它就没有调用点了，一并删掉，免得留下一个「看起来还能取消」的死键。
       */
      doneLocked: (name: string) => `已完成：${name}（要退回请在详情里打回）`,
    },
    /**
     * ⭐ 详情抽屉（v13）。
     *
     * ⚠️ 状态那一行**只读** —— 不给改状态的入口（MS To Do 也是：
     * 状态只能在列表里点圆圈改）。所以这里有 `statusHint` 而没有「改状态」的文案。
     */
    drawer: {
      close: "关闭",
      /** 铃铛（#1474）：未指派 / 指派给用户本人时置灰的解释 */
      ringDisabled: "这条还没指派给伙伴，指派后才能提醒他来看",
      /** 铃铛常态的提示 */
      ringHint: "提醒负责人来看这条",
      /** 点了之后短暂显示「已响铃」 */
      ringSent: "已提醒",
      status: "状态",
      /** 只读时的提示（灰字跟在状态后面） */
      statusHint: "在列表里点圆圈改",
      /** done 条目的两个审批按钮（#1362） */
      approve: "通过",
      reject: "打回",
      /**
       * 空输入框时出现在提示行末尾 —— 替那颗发灰的「打回」解释自己。
       *
       * ⚠️ 只给打回、不给通过：通过不需要理由（煊 2026-12-07），它也不发灰。
       * ⚠️ 不用「必填」这种表单词 —— 这里是「你要是想打回，得告诉人改什么」。
       */
      hintRejectNeedsNote: "打回要写一句理由",
      due: "截止",
      dueEmpty: "设置日期",
      /**
       * 日历的 aria-label（读屏念「<这个> 2026年12月」）。
       * ⚠️ 不传的话 bits-ui 的默认值是英文 `"Event"` —— 中文界面里
       *    读屏会念出「Event 2026年12月」。
       */
      calendarLabel: "截止日期",
      assignee: "归属",
      assigneeEmpty: "指派给…",
      /** 候选列表没拉到时的提示（#1366）—— 必须能看见，否则「只有两项」跟「真没别人」长得一样 */
      assigneeLoadFailed: "伙伴列表没加载出来 —— 暂时只能选记录里出现过的人",
      tags: "标签",
      tagAdd: "+ 添加",
      created: "记录",
      /**
       * ⭐ 所属列表（煊 2026-12-07：「作者# 所属 todolist 我也想要显示出来」）。
       *
       * ⚠️ 叫「列表」不叫「归属」—— 「归属」已经占给 `@人` 了（那条说的是派给谁）。
       *    这两个词在同一屏里挨着出现，一定不能撞。
       */
      list: "列表",
      /** 孤儿条目（列表被删了 / 从没进过列表）—— 说出来，别留空位让人以为没加载 */
      listNone: "无列表",
      notes: "笔记",
      notesEmpty: "还没有笔记",
      notesEmptyHint: "在下面写一笔，或者让阿呆告诉你它做了什么",
      notePlaceholder: "写点什么…（支持 markdown）",
      send: "提交",
      hintSubmit: "⌘⏎ 提交",
      hintClose: "Esc 关闭",
      /**
       * 详情里的入口：把这条**取消**掉。
       *
       * ⚠️ 不叫「删除」（煊 2026-12-07）：后端做的是**软删成 cancelled**，
       *    不是真删数据 —— 文案写「删除」，人就以为找不回来了。
       *    界面上的「删除」只该留给真的会把数据拿掉的动作。
       *
       * ⚠️ 也不只写「取消」两个字：它就贴在笔记输入框的提交按钮旁边，
       *    单写「取消」会被读成「放弃这次编辑」。「取消这条」才是对条目的动作。
       */
      cancelItem: "取消这条",
      cancelHint: "可在「已取消」里改回",
      /** ⭐ v7：抽屉头那颗废纸篓图标（只给 done 条目） */
      trashItem: "移入废纸篓",
      trashItemHint: "移入废纸篓（可在废纸篓里恢复）",
      /** 已取消的条目不能再加笔记 */
      editTitle: "点击编辑标题",
      clear: "清空",
      assigneeNone: "未指派",
      tagPlaceholder: "标签名，回车添加",
      removeTag: "移除这个标签",
      cancelledNoNote: "已取消的条目不能再加笔记",
    },
    /** 拖拽结果提示（拖拽是盲操作，必须告诉用户成没成） */
    drag: {
      done: "已移动",
      noTarget: "没落在任何分组上",
      noTargetShort: "无处可放",
      dropHere: "拖到这里就移出分组",
      failed: "移动失败",
    },
    /**
     * 条目移动（右键「移动到…」）的提示。
     *
     * ⚠️ **必须带撤销**：移走之后这条就从当前列表里消失了（查询条件是 `listId = 当前`），
     *    用户看到的是「行凭空不见」—— 不说一句、再不给条回头路，第一反应就是「我是不是删了它」。
     */
    move: {
      to: (name: string) => `已移到「${name}」`,
      out: "已移出列表",
      undo: "撤销",
    },
    /** 废纸篓 —— ⚠️ 它是个 well-known 分组，不是"另一张表" */
    trash: {
      title: "废纸篓",
      /** 头部计数：**桶数**（列表桶 + 条目桶） */
      count: (n: number) => `${n} 项`,
      /** 桶头的计数：桶里**共几条**（v7：不是未完成数） */
      itemCount: (n: number) => `共 ${n} 条`,
      /** 无列表的孤儿条目归到这一桶（`bucket.name === null`） */
      uncategorized: "未归类",
      empty: "清空废纸篓",
      /** ⚠️ 这是全流程唯一不可逆的一步（界面上再也看不见了）⇒ 必须说清楚 */
      emptyConfirm: "清空废纸篓？这些列表和条目都不会再显示（数据仍保留在本地）。",
      emptyTitle: "废纸篓是空的",
      emptyBody: "删掉的列表、扔掉的事项会先来这里。",
      restore: "恢复",
    },
    /** 空态 —— 一句话说清这是什么 + 一个明确的第一个动作 */
    empty: {
      title: "还没有待办",
      body: "这里放你自己的待办 —— agent 不会替你安排，它只会帮你记。",
      hint: "也可以直接跟 agent 说一句",
      example: "记一下：周五前把 v9 稿过一遍",
      hintTail: "它就会记到这儿来。",
    },
    /** 列表为空（有列表但没条目）*/
    emptyList: "这个列表还是空的",
    /** 智能视图为空（不是"你还没有待办" —— 那是全局空态的事） */
    emptySmart: "这里没有符合条件的待办",
    /** 读不到（⚠️ 跟"空"是两件事）*/
    errorTitle: "读不到待办",
    errorHint: "数据还在，只是这次没读上来。",
    loading: "正在读待办…",
    /** 进行中条目的旁注（谁是那个 agent）*/
    doingBy: (name: string) => `${name}正在做`,
    /**
     * 截止时间的说法 —— ⚠️ 这些**必须住在这里**，不能写进 `model.ts`：
     * `dueLabel` 是纯函数，让它拿参数而不是硬编码文案（那样才可单测、可翻译）。
     */
    due: {
      today: "今天",
      tomorrow: "明天",
      yesterday: "昨天",
      overdue: (days: number) => `逾期 ${days} 天`,
      inDays: (days: number) => `${days} 天后`,
    },
  },

  /**
   * MCP 管理（平台模块 · issue #355）
   *
   * ⚠️ **P0 阶段只有入口，没有界面** —— 发现 / 已安装 / 订阅三个视图在 P3。
   * 所以这里的文案是**如实的占位**，不是空态（空 ≠ 还没做）。
   */
  mcp: {
    title: "连接器",
    /** 占位标题 —— ⚠️ 别写成「还没有 MCP」（那是空态，会撒谎） */
    pendingTitle: "界面还没做",
    pendingBody:
      "入口已经接上了，发现 / 已安装 / 订阅三个视图排在下一阶段。现在装 / 停 MCP 仍然直接改 ~/.legion/mcp/*.toml，跟以前一样。",

    // ── 三个视图（内容区头部的切换） ──
    viewHub: "发现",
    viewInstalled: "已安装",
    viewSubs: "订阅",

    // ── 发现 ──
    /**
     * ⚠️ 写「按名称」不是啰嗦：官方 registry 的 `search` **只匹配 name**
     * （2026-11-21 实测：`search=github` 的 100 条全部 name 命中，title/description 0 条；
     * 只在 description 里出现的词 `fact-checked` 查出来是 0 条）。
     * 写成「搜索 MCP 服务器」等于承诺了描述可搜 —— 那是本平台做不到的事。
     */
    searchPlaceholder: "按名称搜索全部 MCP 服务器",
    /** 搜索请求在飞（3~4 秒）—— 不能拿旧列表冒充新词的结果 */
    searching: "搜索中…",
    /**
     * 服务端搜索：**这是全库的答案**，说「没有」可以理直气壮。
     * ⚠️ 别说成「没找到匹配的服务器」—— 那听起来像「库里没有这个东西」，
     * 而实际口径是「按名称搜，没有」。
     */
    searchNoMatchServer: (q: string) => "全部 MCP 服务器里没有名称包含「" + q + "」的",
    /**
     * 本地兜底（源不支持服务端搜索）：只能说「已加载的这批里没有」。
     * ⚠️ 这两个文案**不能合并** —— 合并之后用户分不清「库里没有」和「没加载到」。
     */
    searchNoMatchLocal: (q: string, n: number) =>
      "已加载的 " + n + " 个里没有匹配「" + q + "」的（这个源不支持全库搜索）",
    /** 空态：筛选（来源 / 安装方式）筛完一条不剩 */
    filterEmpty: "当前筛选下没有可装的",
    /** 空态：没筛也没搜，registry 里就是空的 */
    hubEmpty: "还没有可装的服务器",
    sourceLabel: "来源",
    /** 显示更多（增量拉，照 magpie）*/
    loadMore: "显示更多",
    loadingMore: "正在加载…",
    loadedCount: (n: number) => "已加载 " + n + " 个",
    /** 锁图标的悬停提示 */
    needsCredential: "安装前需要凭据",
    /** registry 登记的认证方式徽章（仅展示）—— 对应 dgc `_meta` 的 auth 枚举 */
    authOAuth: "OAuth",
    authDgcToken: "dgc 令牌",
    authApiKey: "API Key",
    authNone: "无需认证",
    /** auth 徽章的悬停提示 */
    authHint: "registry 登记的认证方式（仅展示，是否需要连接由运行时探测）",
    /** 发现页标签筛选的组名 */
    tagLabel: "标签",
    /** 内置源（dgc 自营 registry）在「来源」筛选里的显示名 */
    sourceDefault: "默认",
    add: "添加",
    added: "已添加",
    fromSource: "来自",

    // ── 产品页（app store 风格下钻）──
    detailBack: "返回发现",
    detailInstall: "安装",
    detailSource: "源码",
    detailHome: "主页",
    detailOpenExternal: "在新窗口打开",
    detailCannotEmbed: "无法内嵌预览",
    detailNotEmbeddable: (host: string) =>
      host + " 不允许在页面里内嵌，可以点「在新窗口打开」查看。",
    detailPreview: "预览",
    detailVersion: "版本",
    detailNoLinks: "这个服务器没有提供主页或源码链接。",
    detailOpenFailed: (why: string) => `打开失败：${why}`,
    detailPreviewLoading: "正在准备预览…",

    // ── 安装对话框（#798）──
    /** 顶部工具栏那个按钮（#808）—— registry 里没有的东西从这里进 */
    addCustom: "自定义连接器",
    /** 弹层标题 */
    installTitle: "添加 MCP 服务器",
    /** 深链进来的预填提示（`legion://mcp/install?...`）—— 只预填，人确认才安装 */
    installFromLink: "这些值来自链接，确认无误后再按「安装」。",
    installName: "名称",
    /** ⚠️ 说「前缀自动加」是因为表单里**不允许**填完整 id —— 从源头消灭双前缀 */
    installNameHint: "短名。前缀按「装给谁」自动加。",
    installDisplayName: "显示名",
    installTransport: "运行方式",
    installTransportCmd: "命令",
    installTransportHttp: "HTTP",
    installCmd: "命令",
    installUrl: "地址",
    installEnv: "环境变量",
    installHeaders: "请求头",
    installAddRow: "添加",
    installRemoveRow: "删掉这一行",
    installKey: "名字",
    installValue: "值",
    installOwner: "装给",
    /** 公共 —— 一句话说清「写几个文件」 */
    installOwnerPublic: "公共",
    installOwnerPublicHint:
      "装到公共：所有 agent 共用这一份配置和凭据，只写一个文件。需要每个 agent 用不同 token 的（比如 gitea 那种查别人仓库的）才装到具体 agent。",
    /** 具体 agent —— 用户定的那句 hint（#798） */
    installOwnerAgentHint: (name: string) =>
      "这份配置和凭据只属于「" +
      name +
      "」。如果它的 token 不需要按 agent 隔离（大多数公开服务都不需要），装到「公共」更省事 —— 所有 agent 共用一份，不用每个 agent 重复填一遍 token。",
    /** 写到哪个文件 —— 界面上唯一可验证的事实 */
    installWillWrite: "文件",
    installCancel: "取消",
    /** ⚠️ 装成之后的按钮 —— 那时没有「取消」可言，动作是「知道了」 */
    installClose: "关闭",
    installSubmit: "安装并连接",
    installSubmitting: "正在安装…",
    /** 同名已存在 ⇒ 继续会覆盖（不是报错） */
    installOverwrite: (id: string) => "「" + id + "」已经装过 —— 继续会覆盖它。",
    installOk: (id: string, n: number) => "已装好：" + id + "（" + n + " 个工具）",
    // ── 「设置」编辑态（#798 最后一件之一）──
    /** 弹层标题：改的是哪一条 */
    settingsTitle: (name: string) => "设置 · " + name,
    settingsLoading: "正在读取配置…",
    settingsSave: "保存并重连",
    settingsSaving: "正在保存…",
    /** 保存回执 —— 跟「已装好」分开说，动作不同 */
    settingsSaved: (id: string, n: number) => "已保存：" + id + "（" + n + " 个工具）",
    /** ⚠️ 关着的那条不握手 ⇒ 工具数未知。不能说「0 个工具」（那是「它没有工具」）*/
    settingsSavedDisabled: (id: string) =>
      "已保存：" + id + "（它是关着的，打开后才会连）",
    /** 名字和归属为什么不能改 —— 一句话说清「那是新增，不是修改」 */
    settingsFixedHint: "名字和归属不能改 —— 换一个字就是另一份配置。要那样做请新增一个。",
    // ── 删除（#798 最后一件）──
    removeTitle: (name: string) => "删掉「" + name + "」？",
    /** 说清「会动什么」—— 不是「确定要删除吗」那种废话 */
    removeWhat:
      "配置会移进回收站、从列表里摘掉，已经挂上它的 agent 也会跟着摘下 —— 这个 server 的工具立刻就用不了了。",
    /** ⚠️ 必须准确：说「彻底删除」会让人以为找不回来 */
    removeWhere:
      "文件不是直接删掉，是移到 ~/.legion/trash/mcp/ 里。删错了去那儿捞回来、改名放回原处就行。",
    removing: "正在删…",
    installOkNoTools: (id: string) =>
      "已装好：" + id + "（握手成功，但 server 没报任何工具）",
    installFailed: "装失败",
    installNeedName: "先填个名字",
    installNeedUrl: "需要地址",
    installNeedCmd: "需要命令",
    /** ⚠️ 分词失败要说清是引号问题，不能说「命令无效」 */
    installUnclosedQuote: "命令里的引号没有闭合",
    /** 分词预览 —— 切错了当场看得见，而不是装完报一个握手失败 */
    /**
     * ⚠️ 每个参数用 `[]` 包起来：不加边界的话 `a b` 和 `a`+`b` 看起来一模一样，
     * 预览就白做了（分词预览的全部意义是「切错了当场看得见」）。
     */
    installPreview: (cmd: string, args: string[]) =>
      "将执行：" +
      cmd +
      (args.length ? "，参数 " + args.map((a) => "[" + a + "]").join(" ") : "（无参数）"),

    // ── 粘贴 JSON（#808）──
    /** 分段控件：表单 / JSON */
    installTabForm: "表单",
    installTabJson: "JSON",

    // ── 题词安装（#1604）──
    /** 分段控件的第一段：题词（把活儿交给 agent） */
    installTabPrompt: "题词",
    installPromptHeading: "帮我安装这个 MCP server：",
    /** 行首带冒号（全角）—— 冒号归各语言文案自己管 */
    installPromptName: "名称：",
    installPromptTitle: "标题：",
    installPromptVersion: "版本：",
    installPromptHome: "主页：",
    installPromptRepo: "源码：",
    installPromptDesc: "简介：",
    installPromptConnect: "连接方式：",
    /** 传输用作者/registry 原词（streamable-http / sse） */
    installPromptRemote: (transport: string, url: string) =>
      "远程 " + transport + " → " + url,
    installPromptPackage: (p: {
      registryType: string;
      identifier: string;
      transport?: string;
      runtimeHint?: string;
    }) => {
      const bits: string[] = [];
      if (p.transport) bits.push(p.transport);
      if (p.runtimeHint) bits.push("用 " + p.runtimeHint + " 启动");
      return (
        "本地包 " +
        p.registryType +
        " · " +
        p.identifier +
        (bits.length ? "（" + bits.join("，") + "）" : "")
      );
    },
    installPromptCommand: "启动命令：",
    installPromptFillHeading: "装前要填：",
    installPromptFillNone: "装前要填：无（registry 未声明）",
    installPromptKindEnv: "环境变量",
    installPromptKindHeader: "HTTP 请求头",
    installPromptRequired: "必填",
    installPromptOptional: "可选",
    installPromptSecret: "密钥",
    installPromptEnvItem: (
      kind: string,
      name: string,
      flags: string[],
      desc?: string,
    ) => "- " + kind + " " + name + "（" + flags.join(" · ") + "）" + (desc ? " —— " + desc : ""),
    installPromptAuth: (auth: string) =>
      "注册表标注：鉴权 " + auth + "（仅参考，实际以连接结果为准）",
    installPromptDgcCredentialNote:
      "这个 server 要带 dgc 凭据装：安装时传 dgcCredential: true（不传就不注 X-DGC-Credential）。",
    installPromptIconNote: (url: string) =>
      "图标：" + url + " —— 安装时把它原样传给 icon 参数（写进 mcp toml，右栏 MCP App 在 server 没自报图标时显示）。",
    /** 选「公共」时追加的那段：点名装到公共 */
    installPromptPublicNote: "装到公共（所有 agent 共用一份配置）。",
    /** 题词态的「装给」说明 */
    installPromptToAgent: (name: string) =>
      "这条题词会发给「" + name + "」，由它自己来装。",
    installPromptToChief: (name: string) =>
      "选的是公共 ⇒ 发给总管「" + name + "」，题词里点名装到公共。",
    installPromptNoChief:
      "没有总管（org.toml 里没设 chief_of_staff）—— 先设一个总管，或改发给具体 agent。",
    installPromptLabel: "题词",
    installPromptPlaceholder: "给 agent 的话",
    installPromptHint: "点「发给 agent」把上面这段原样发给它 —— 可以改。不会替它装。",
    installPromptSubmit: "发给 agent",
    installPromptSending: "正在发…",
    installPromptEmpty: "题词是空的 —— 写点东西再发",
    installPromptRejected: "没发出去：后端没有接受这条消息",
    installPromptSentTitle: (name: string) => "已发给 " + name,
    installPromptSent: (name: string) =>
      "题词已作为一条消息发给「" + name + "」，它会在聊天里收到并开始一轮。",
    installPromptSentChief: (name: string) =>
      "题词已发给总管「" + name + "」—— 里面点名装到公共。",
    installJsonPlaceholder:
      '粘贴一段 JSON —— README 里的 "mcpServers" 写法，或 registry 里的一条都行',
    /** JSON 态底部的按钮：解析后填进表单（不是直接装） */
    installJsonApply: "填进表单",
    installJsonEmpty: "还没粘东西",
    installJsonSyntax: "JSON 语法不对 —— 括号或逗号少了一个？",
    installJsonShape: "认不出来 —— 里面既没有 command 也没有 url",
    /** ⚠️ 不是「格式错」：legion 根本没有 SSE 传输 */
    installJsonSse: "这是 SSE 传输，legion 目前不支持 —— 如果它同时提供 HTTP 地址，用那个",
    installJsonDone: "已填进下面的表单，检查一下再装",
    /** 多条时告诉用户「用了哪一个」—— 静默取第一条等于骗人 */
    installJsonMulti: (used: string, total: number) =>
      "这段 JSON 里有 " + total + " 个 server，用了第一个「" + used + "」",

    // ── 已安装 ──
    /** 全平台启用中的总代价 —— ⚠️ 停用的不算 */
    totalCost: "全平台启用中的总代价",
    serverCost: "这个 server 的成本",
    estimatedNote: "估算 · 同量级比较用，不是账单",
    toolCount: (n: number) => n + " 个工具",
    /**
     * ⭐ **有 N 个调用在飞**（#858）。
     *
     * ⚠️ 文案里**不写「卡住了」** —— 慢 ≠ 坏（#832 实测同一个 OCR 调用一次
     * 7.8s、一次 50s，跨两个数量级）。这里只报事实，判断留给看的人。
     *
     * ⚠️ 时长必须**每秒都在变**（后端读时现算）：不变就说明界面没在重拉，
     * 那个数字就是个冻住的假象 —— 比不报更糟。
     */
    inFlight: (calls: number, secs: number) => {
      const dur =
        secs < 60
          ? secs + " 秒"
          : secs < 3600
            ? Math.floor(secs / 60) + " 分 " + (secs % 60) + " 秒"
            : Math.floor(secs / 3600) +
              " 小时 " +
              Math.floor((secs % 3600) / 60) +
              " 分";
      return calls + " 个调用在飞（最老的已 " + dur + "）";
    },
    disabled: "已停用",
    settings: "设置",
    recheck: "重新检测",

    removeServer: "删除",
    addServer: "添加服务器",

    // ── 发现页侧栏（#473 / 2026-11-21）──
    /**
     * ⚠️ 叫「安装方式」不叫「分类」：registry 没有分类字段
     * （实测 800 条只有 3 条带 categories，0.4%）。
     * 叫「分类」会让用户以为分类是全的。
     */
    installKindLabel: "安装方式",
    installAll: "全部",
    installRemote: "远程",
    /** `package` 是「未知 registryType」的兜底 —— 上屏不能写 package */
    installOtherPackage: "其它包",

    // ── owner 分组（#473 / S3）──
    /**
     * 公共组的组名。
     *
     * 煊 2026-11-14 定的：就叫「公共」。
     * ⚠️ 不要换成长句（「所有 agent 都能用」）—— 它是分组标题，不是说明。
     */
    publicGroup: "公共",
    /** 组标题右边的目录路径（告诉人「这份配置在哪」） */
    publicPath: "~/.legion/mcp/",
    agentPath: (agent: string) => "profiles/" + agent + "/mcp/",
    /** 组里几个 —— ⚠️ 不要写成「N 个工具」，这里是「N 个 server」 */
    serverCount: (n: number) => n + " 个",

    // ── 成本细节 ──
    /** 「最贵的那条占 N%」 */
    dominantShare: (pct: number) => "（最贵的那条占 " + pct + "%）",
    /** 停用说明 —— 不占 context，成本是「不知道」不是 0 */
    disabledNote: "不占任何 context，也没有成本可算。",

    /* ══ 能力面（#1058 阶段 0.6）══════════════════════════
     *
     * 这六个键回答同一个问题：**这一行到底该说哪句话**。
     * 判据在 `model.ts` 的 `serverHeadline()`（有单测），文案只在这里。
     *
     * ⚠️ 它们存在的理由：原来这些分支根本不存在 —— 组件只会说
     * 「N 个工具」。`tools.length === 0` 有两个答案，而界面只说了其中一个。
     */
    /** 人关掉了（开关在关位）—— 跟「没启动」是两件事；键本身在 `disabled` */
    /** 开着，但进程没起（还没 start 或刚 shutdown） */
    headlineStopped: "未启动",
    /** 装着、想跑，但起不来 */
    headlineFailed: "起不来",
    /** 握手通了，但 server 要你先登录才给工具 */
    needsAuthBadge: "要登录",
    /** 取不到工具面，而且不是登录问题（超时 / 协议错 / 5xx） */
    headlineUnavailable: "取不到工具",
    /** 它自报有 tools 能力，却一个都没给 */
    headlineSuspicious: "自报有工具却没给",
    /**
     * 要登录的展开说明。
     *
     * ⚠️ **必须说「授权流程还没实现」** —— 否则那个 URL 看起来像个能点的
     * 登录按钮，人点进去只会看到一段 JSON。承诺一个不存在的按钮是最糟的引导。
     */
    needsAuthNote: (entry: string) =>
      "它要求先登录才给工具。它是怎么要求的（RFC 9728 入口）：\n" + entry,
    /** 取不到工具面的展开说明（原因原样摆出来，不译成模糊词） */
    unavailableNote: (reason: string) => "没取到工具面：" + reason,
    /** 装完的回执：装上了，但还差登录 */
    installNeedsAuth: (id: string) => "已装上：" + id + "（还差登录才有工具）",
    /** 装完的回执：装上了，但工具面没取到（非登录问题） */
    installCapabilityFailed: (id: string) => "已装上：" + id + "（工具面没取到）",
    /** 自报有 tools 能力却列不出工具 —— 说可疑，不说坏 */
    declaresToolsButEmpty:
      "它说自己有 tools 能力，却一个工具都没列出来 —— 大概是它那边的问题。",
    /** 工具行的字数说明 */
    toolChars: (desc: number, schema: number) =>
      desc + " 字描述 · " + schema + " 字 schema",

    /* ══ OAuth 授权四态（#1058 阶段 3a-2）═════════════════════
     *
     * 判据在 `model.ts`（`canConnect` / `canRetryAuth` / `authExpiryKind` /
     * `authVsCapabilityNote`，都有单测），这里只管字。
     *
     * ⚠️ 这一组有一个反复踩过的要求：**不猜**。
     * 不知道有效期就说不知道，别写成「永不过期」。
     */
    /** 那个唯一的入口按钮 */
    authConnect: "连接",
    /** 发起后、还没算出地址（发现链在跑） */
    authStarting: "正在联系对方…",
    /** 已经算出地址，等人在浏览器里点 */
    authPending: (secs: number) => "等你在浏览器里完成 · 还剩 " + secs + " 秒",
    /** 浏览器被误关了 / 想用别的浏览器 */
    authContinue: "在浏览器里继续",
    /** 已连接（后面还可能跟一段有效期） */
    authConnected: "已连接",
    /** 有效期：具体到几点 */
    authExpiresAt: (hhmm: string) => " · 票有效期到 " + hhmm,
    /** 有效期快到了 */
    authExpiresSoon: (hhmm: string) => " · 快到期了（" + hhmm + "）",
    /**
     * ⚠️ 按我们自己记的时间已经过期了 —— **必须说出来**。
     * 只写「已连接」的话，用户对着一排空工具找不到任何线索。
     */
    authExpired: " · 票已过期，点「重新授权」",
    /** 对方没给 `expires_in` —— 不知道，不许写成永不过期 */
    authExpiresUnknown: " · 对方没给有效期",
    /** 失败了：断在哪一步 + 对方/我们的一句人话 */
    authFailedAt: (stage: string, msg: string) => "断在「" + stage + "」：" + msg,
    /** 断在哪一步的标签 */
    authStageDiscovery: "发现对方文档",
    authStageBind: "开本机端口",
    authStageWaiting: "等你确认",
    authStageExchange: "换票",
    authStageStore: "存票",
    authStageInternal: "我们自己的状态",
    /** 可重试时的按钮 */
    authRetry: "重新授权",
    /** 已连接时的按钮 */
    authDisconnect: "断开",
    /**
     * ⭐ 等你在浏览器里那一段的「取消」。
     *
     * 没有它的后果：用户关掉浏览器标签页之后，只能干等 5 分钟超时，
     * 界面上一行能点的东西都没有。
     */
    authCancel: "取消",
    /**
     * ⭐ 断开之后：**对方那边到底撤了没有**。
     *
     * 这三句必须分开 —— 「撤掉了」「压根没法撤」「去撤了但失败」的下一步完全不同。
     */
    authRevoked: "已断开，对方那边的授权也撤销了。",
    authRevokeNotAttempted: (detail: string) =>
      "本地已经断开，但对方那边可能还挂着这个应用：" + detail,
    authRevokeFailed: (detail: string) =>
      "本地已经断开，但撤销授权没成功：" + detail + "。可以去对方那边手动删掉这个应用。",
    /**
     * ⚠️ **两个轴的交叉点**：票在、对方还是 401。
     *
     * 这是「已连接」最会骗人的地方 —— 盘上确实有票，工具确实取不到。
     * 两句话都必须显示，不能一个盖掉另一个。
     */
    authStaleNote:
      "盘上有票，但对方仍然要求登录 —— 这张票已经过期或被对方撤了。",
    /** 点「连接」本身失败（不是授权断在某一步，是我们调不动后端） */
    authBeginError: (msg: string) => "发起授权失败：" + msg,
    /** 「… 其余 N 个工具」 */
    /**
     * ⚠️ 已废弃（#473, 2026-11-21）：工具列表现在全部展开 + 内部滚动，
     * 那句「… 其余 N 个工具」本来就是个点不动的 `<div>`。
     * 留着这个 key 会诱使下一个人把截断加回来。
     */
    // moreTools: (n: number) => "… 其余 " + n + " 个工具",
    /** 成本分解图例 —— 保持短，四个并排 */
    bdName: "工具名",
    bdDesc: "描述",
    bdSchema: "参数 schema",
    bdJson: "JSON 结构",

    // ── 订阅 ──
    fetchFailed: "拉取失败",
    lastFetched: "上次拉取",
    lastOk: "上次成功",
    staleCacheWarn: (at: string) =>
      "现在「发现」里显示的是 " + at + " 的旧缓存 —— 不是最新的。",
    countServers: (n: number) => n + " 个",
    // ── 订阅源接真数据（#473 / S4）──
    /** 从没拉过 —— ⚠️ 不能显示「0 个」，那是撒谎（不知道≠没有）*/
    loadingSources: "正在读订阅源…",
    /** 已安装列表的错误条标题（2026-11-14 加：错误必须看得见）*/
    installedErrorTitle: "操作没成功",
    neverFetched: "还没拉过",
    /** 源被用户在订阅视图里关掉了 */
    sourceDisabled: "已关掉",
    /** 关掉一个源的后果说明 —— 不能让人以为是「删掉了」*/
    sourceDisabledNote: "关掉 ≠ 删除：它的数据还在，重新打开就回来了。",
    sourcesEmpty: "还没有自定义订阅源。",
    /** 订阅源加载失败 —— 要说清是「读不出来」不是「没有源」*/
    sourcesLoadFailed: "读不出订阅源列表",
    // ── 订阅页列表：新增 / 删除自定义源（2026-12-16）──
    subsAdd: "添加订阅源",
    subsName: "名称",
    subsUrl: "地址",
    subsNamePlaceholder: "例如：公司内网",
    subsUrlPlaceholder: "https://registry.example.com/v0/servers",
    subsUrlHint: "支持 MCP Registry 标准格式的地址（…/v0/servers）。",
    subsSave: "保存",
    subsCancel: "取消",
    subsDelete: "删除",
    subsNameRequired: "先给这个源起个名字",
    subsUrlInvalid: "地址要以 http:// 或 https:// 开头",
    subsAddFailed: (msg: string) => "添加失败：" + msg,
    subsDeleteFailed: (msg: string) => "删除失败：" + msg,
  },
  /**
   * ⭐ 后台任务面板（issue #571）
   *
   * ## 文案纪律：状态**不带判断**
   *
   * `processes/types.rs` 写死了：`ProcessStatus` 只回答「活着没」，
   * **不回答「是不是卡死了」**。所以这里只有「运行中 / 启动中」，
   * 没有「卡住 / 正常 / 异常」这类词 —— 那是 `lastOutputAt`（软观测）
   * 加上人对时长的判断才能得出的东西。
   */
  processes: {
    /** 浮条上那个胶囊 */
    button: "{n} 个任务",
    /** 浮条胶囊的窄屏退化形态（只有数字）*/
    buttonShort: "{n}",
    /** 面板标题 */
    title: "后台任务",
    /** 面板标题右侧：「阿呆 · 2 个在跑」 */
    subtitle: "{agent} · {n} 个在跑",
    /** 标题右侧，不知道 agent 昵称时的退化 */
    subtitleNoAgent: "{n} 个在跑",
    /** 空态 */
    empty: "没有在跑的后台任务",
    /** agent 没填人话名时，标题位旁边那句显式标注（issue #883）*/
    untitled: "（未说明用途）",
    /** 停掉了但列表还没来得及刷新时的提示 */
    gone: "任务已经不在了",
    /** 行尾那个按钮 —— 用**文字不用图标 ×**（弹窗右上角已经有一个 ✕ 了） */
    stop: "停止",
    /** 停止按钮的 title（说清后果）*/
    stopTitle: "停掉它 —— agent 会收到通知",
    /** 面板底部的说明 */
    stopNote: "停止后 agent 会收到通知",
    /** 面板底部的刷新说明 */
    refreshNote: "1 秒刷新",
    /** 状态：刚 spawn，还没对过账 */
    statusStarting: "启动中",
    /** 状态：内核说它还活着 */
    statusRunning: "运行中",
    /** 从没输出过（`lastOutputAt` 是 null）—— **不是**「很久以前」 */
    noOutputYet: "还没出过输出",
    /** 最后一次输出是多久前 */
    lastOutput: "最后输出 {t}前",
    /** 展开块底部：「最后 3 行 · 共 214 行」 */
    tailSummary: "最后 {shown} 行 · 共 {total} 行",
    /** 早期输出被滚掉了（`dropped > 0`）*/
    tailTruncated: "早期输出已被滚掉",
    /** 展开时没拿到内容（任务刚好被 reap 掉）*/
    tailMissing: "取不到输出（任务可能刚结束）",
    /** 分组标题：后台命令（真进程，可展开看输出）*/
    groupBash: "后台命令",
    /** 分组标题：看门狗（盯梢任务，不可展开）*/
    groupWatchdog: "看门狗",
    /** 看门狗行：间隔 + 已跑时长（悬停说明间隔）*/
    watchdogMeta: "每{every} · {elapsed}",
    /** 看门狗行悬停：每多少秒扫一次 */
    watchdogInterval: "每 {n} 秒检查一次",
  },

  /**
   * ⭐ `/` `>` 补全面板（#4）—— 输入框里打触发符弹出的那个面板。
   *
   * ⚠️ 三种提示条（`hint.*`）**必须分开**，不能写死一句：
   * 用户选了技能却以为「已经发出去了」，下次就不敢按了。
   *
   * ⚠️ `fallback.insert*` 是**发给 agent 的话**，不是界面文案 ——
   * 它跟着 UI 语言走是权宜（真该跟 agent 的 `language_fallback` 走，见 #859），
   * 但既然用户也会在输入框里看到它，就一起收进消息表。
   */
  palette: {
    /** 面板标题 —— 触发符旁边那两个字 */
    titleSkill: "技能",
    titleCommand: "命令",
    /** 空态：过滤完一个都没有 */
    emptySkill: "没有匹配的技能",
    emptyCommand: "没有匹配的命令",
    /** 底部提示条 —— 按选中的条目类型给不同说法 */
    hintTemplate: "插一句话到输入框，不替你发",
    hintSkill: "插入技能卡，不替你发",
    hintCommand: "选中即执行",
    /** 底部提示条右侧那句 —— 跟 `<Kbd>Tab</Kbd>` 挨着，别写重复的「Tab」 */
    hintPin: "钉住",
    hintUnpin: "取消钉住",
    /** 搜不到技能时的两条兜底 —— label 是界面文案，insert 是发给 agent 的话 */
    fallbackInstallLabel: (q: string) => `[装SKILL] 帮我找 ${q} 技能`,
    fallbackInstallInsert: (q: string) =>
      `帮我找 ${q} 技能，你可以用 npx skills 或者网上搜技能安装。`,
    fallbackCreateLabel: (q: string) => `[建SKILL] 创建 ${q} 技能`,
    fallbackCreateInsert: (q: string) => `帮我创建 ${q} 技能`,

    /* ── 技能快捷入口（2026-11-30） ──────────────────────────────
     * 钉在聊天输入框上方的那条 chip。
     * ⚠️ 这里全带 `pinned` 前缀 —— `palette` 段将来还会有「命令」的
     *    同名概念（选中即执行），混用会让「钉住」和「钉住的命令」分不清。
     */
    /** 整条的 aria-label（屏幕阅读器读的那句） */
    pinnedLabel: "技能快捷入口",
    /** 主按钮的 aria-label —— `{name}` 是技能名 */
    pinnedInsert: (name: string) => `插入技能 ${name}`,
    /** ✕ 的 aria-label / 悬停提示 */
    pinnedRemove: (name: string) => `取消钉住 ${name}`,
    /** 悬空 chip（技能已删）的悬停提示 */
    pinnedMissingTitle: (name: string) => `${name}（技能已不存在，点 ✕ 移除）`,
    /** 面板里那条已经钉住时的行尾小标 */
    pinnedBadge: "已钉",

    /* ── 行尾「打开技能 / 打开目录」（2026-12-12） ────────────────
     * 技能行 hover / 选中时才显形的两个图标按钮。宿主用 opener 执行。
     */
    /** 打开技能文件按钮的 aria-label / title —— `{name}` 是技能名 */
    openSkill: (name: string) => `打开 ${name} 的技能文件`,
    /** 在文件管理器里定位按钮的 aria-label / title */
    openFolder: (name: string) => `在文件夹中打开 ${name}`,
  },

  /**
   * ⭐ 模型选择器（#619）—— 聊天输入框里那两个控件。
   *
   * ⚠️ 文案分成三块，因为它们的**判据不一样**：
   * · `default*` / `offCatalog` —— 「你不知道的事怎么表达」（**不能编**）
   * · `empty` / `retry` —— 两种「没有模型」的区别（没配货 vs 拉不到）
   * · `effort*` —— 五档 + 一个「不设」
   */
  models: {
    /** 控件标题（aria-label / 悬停提示） */
    model: "模型",
    /** 控件标题 */
    effort: "思考强度",
    /**
     * 当前用的是**平台默认**，而且我们**不知道**默认是哪个。
     *
     * ⚠️ 不许换成某个具体的模型名 —— 那是编的。
     */
    followDefault: "默认",
    searchModel: "搜索模型或服务商",
    noMatch: "没有匹配的模型",
    /** 等一下拉清单（第一次打开要打网络） */
    loading: "加载模型清单…",
    /** `empty: true` —— 一个在售的都没有。**不是错误** */
    empty: "暂无可选模型",
    /**
     * 清单能拉，但拉不到。
     *
     * ⚠️ 真实原因（没登录 / 网络）在 `unavailableReason` 里，
     *    这里只是**兜底**——它为空时我们也不编原因。
     */
    unavailable: "模型清单拉不到",
    /** 拉清单失败时的重试按钮 */
    retry: "重试",
    /** 配的模型不在当前清单里（自定义 provider） */
    offCatalog: "自定义",
    /** 这个模型**确定**不能看图（`vision: false`） */
    noVision: "不能看图",
    /** 菜单里「回平台默认」那一项 */
    useDefault: "跟随平台默认",
    /** 保存失败（后端给的原因会另外显示） */
    saveFailed: "保存失败",
    /**
     * ⭐ 「刷新清单」—— 菜单最后一项，**真的打网络**。
     *
     * ⚠️ 必须有这个手动入口：清单走缓存（最长 24h 才自然刷新），
     * 用户刚买了新模型 / 服务端刚上架时需要「我现在就要看到最新」。
     */
    refresh: "刷新清单",
    /**
     * ⭐ 清单可能过时了（超过 TTL）。
     *
     * ⚠️ 这**不是错误** —— 数据还能用（离线时是唯一来源），
     * 但不说的话用户会拿着三天前的清单当实时的用。
     */
    staleNote: "清单可能不是最新的 · 可在菜单里刷新",
    /** 思考强度：不设（= 不传 `reasoning_effort`，让上游用它自己的默认档） */
    effortDefault: "默认档",
    effortMinimal: "极简",
    effortLow: "低",
    effortMedium: "中",
    effortHigh: "高",
    effortXhigh: "极高",
  },

  /**
   * ⭐ **自更新**（#700 S4b）。
   *
   * ⚠️ 失败文案按 `UpdateFailure` **一个一个分开写**，不用一句「更新失败」兜底：
   * 找网络和「签名不对」对用户来说是完全不同的两件事（后者要报给我们）。
   */
  update: {
    /** 菜单项（没发现新版本时） */
    checkMenu: "检查更新",
    /** 菜单项（发现了新版本）—— 把版本号写进去，别只说「有更新」 */
    checkMenuAvailable: (version: string) => `发现新版本 ${version}`,
    /** 菜单项（正在查） */
    checkMenuChecking: "正在检查更新…",
    /**
     * 红点的 title / 无障碍文本。
     *
     * ⚠️ 跟菜单项文案是两回事：用户点过「以后再说」之后文案会变回「检查更新」，
     * 红点却还亮着 —— 那时这行字是唯一的解释。
     */
    badgeNewVersion: "有新版本可以安装",

    dialogTitle: "软件更新",
    checking: "正在检查更新…",
    upToDate: (version: string) => `已是最新版本 ${version}`,
    availableTitle: (version: string) => `发现新版本 ${version}`,
    releasedOn: (date: string) => `${date} 发布`,
    /** `latest.json` 里没有 `notes` —— **这是真实状态**，不是「加载中」 */
    noNotes: "这个版本没有更新说明。",
    notesHeading: "这版改了什么",

    download: "下载",
    downloading: (pct: string) => `正在下载 ${pct}`,
    downloadingUnknown: (size: string) => `正在下载（已下 ${size}）`,
    downloadedHint: (size: string) => `已下载 ${size}。点下面的按钮开始安装。`,
    installNow: "立即安装",

    installing: "正在安装…",
    installingHint: "安装时可能会弹出系统密码框；也可以用这个窗口继续点取消。",
    installingHintQuit: "装好后 legion 会关闭，需要重新打开。",

    installedTitle: (version: string) => `已安装 ${version}`,
    installedHint: "需要重启 legion 才会跑新版本。",
    relaunch: "立即重启",

    later: "以后再说",
    close: "关闭",
    retry: "重试",
    cancelled: "已取消安装。",

    /** 失败原因 —— 一行一句，每个都告诉用户「接下来该干什么」 */
    failNotConfigured: "更新服务没配置好。这是我们的问题，不是你的网络。",
    failNetwork: "连不上更新服务器。检查一下网络，稍后再试。",
    failBadSignature: "更新包校验没通过。为了安全已经中止安装 —— 请把这句话告诉我们。",
    failUnsupportedPlatform: "这个平台还没开通自动更新。请去官网下载页手动安装。",
    failInstallFailed: "更新包装不上（可能是文件被占用）。可以重试，或去官网手动下载。",
    failUnknown: "更新时出了点意外。可以重试；一直不行请把下面的细节告诉我们。",
    /** 给能展开的「细节」那一栏用 */
    detailToggle: "出错细节",
  },

  /**
   * 闹钟（定时任务）—— 平台模块，「一行 = 一条闹钟」的日格子视图。
   *
   * ⚠️ 只放**界面的字**。闹钟的名字 / prompt 是后端来的**数据**（原文展示，不摘要），
   * 不进消息表 —— 那是 `lib/schedule/mock.ts` 里的事。
   */
  schedule: {
    title: "闹钟",
    range: {
      thisWeek: "本周",
      lastWeek: "近一周",
      today: "今天",
      nextMonth: "未来一月",
    },
    newAlarm: "新建",
    /** 日期表头上的「今天」标记 */
    today: "今天",
    /** 日期表头：月-日。分隔符也算文案，所以放在这里而不是组件里 */
    dateShort: (month: number, day: number) => `${month}-${String(day).padStart(2, "0")}`,
    /** 钟点。⚠️ 24 小时制写在这里，将来要 12 小时制的语言只改这条 */
    clock: (hour: number, minute: number) =>
      `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`,
    /**
     * 一格点太多时的角标 —— `n` 是**真实次数**（后端的 `counts[alarmId]`）。
     *
     * ⚠️ 不加 `+`：真数已知就是这么多，加个 `+` 反而在说「可能更多」。
     * 点是**位置**被截了，不是次数不知道 —— 那件事由日期表头的 `⋯` 说。
     */
    dense: (n: number) => `${n}×`,
    state: {
      disabled: "已禁用",
      expired: "已过期",
      outOfWindow: "未生效",
      /* 下面三个是**单个点**的状态（横向时间轴上 hover 用）—— 跟行状态是两件事 */
      fired: "已响",
      missed: "错过了",
      pending: "还没到",
    },
    /** 表头上吊在红线顶端的标签 */
    now: "现在",
    /** 行左列第二行：这条闹钟什么时候响（原文事实，不翻译成别的东西） */
    trigger: {
      once: (when: string) => `一次 · ${when}`,
      daily: (hhmm: string) => `每天 ${hhmm}`,
      weekly: (days: string, hhmm: string) => `每周 ${days} ${hhmm}`,
      every: (span: string) => `每 ${span}`,
    },
    /** `every` 的间隔怎么读 —— 优先整小时，其次整分钟，最后秒 */
    span: {
      hours: (n: number) => `${n} 小时`,
      minutes: (n: number) => `${n} 分钟`,
      seconds: (n: number) => `${n} 秒`,
    },
    week: {
      mon: "周一",
      tue: "周二",
      wed: "周三",
      thu: "周四",
      fri: "周五",
      sat: "周六",
      sun: "周日",
    },
    /** 一周里挑了几个日子时怎么连起来（分隔符也是文案的一部分） */
    weekList: (days: string[]) => days.join("、"),
    /** mon–fri 五连排时用这个，不把五天列一遍 */
    weekdays: "工作日",
    empty: "还没有闹钟",
    /** 有闹钟、但都被判为耗尽且开关没开 —— 跟「本来就没有」分开说 */
    allExhausted: "没有还会响的闹钟（打开「显示已耗尽」能看旧的）",
    /** `skipped` 非空 —— 库里有坏数据，界面必须如实说，不许装作它们不存在 */
    skipped: (n: number) => `${n} 条闹钟读不出来`,
    /** 窗口里没有「现在」时不画红线，也不假装线在第一格 —— 这里只说清为什么 */
    noNowInRange: "这段时间已经过去了，所以没有「现在」那条线",
    /**
     * 真机上「数据还没到」—— 和「还没有闹钟」是**两件不同的事**。
     *
     * 两个都是一片空，但一个「读到了、就是空」，一个「根本没拿到」。
     * 合成一句话 ⇒ 用户会以为自己的闹钟没了，去重建一条。
     */
    loading: "正在读闹钟…",
    /** `error` 时把原因一起显示 —— 默默转圈最坑，用户会以为一直在读 */
    loadError: (message: string) => `读闹钟失败：${message}`,
    /**
     * 刷新失败，但**手上这份数据还能用**（还是当前范围取的那一份）。
     *
     * ⚠️ 必须和 `loadError` 分开：这句下面照样画着网格，得让人知道
     * 屏幕上是「上一次拿到的」而不是刚刷出来的。
     */
    loadErrorStale: (message: string) => `刷新失败，显示的是上次读到的：${message}`,
    /** 日期表头上那个 `⋯` 的悬停说明：这天点数超上限，后端只给了前一截 */
    dayTruncated: "这天触发次数太多，点只显示了一部分",
    /** 顶部开关：默认隐藏「再也不会响」的闹钟 */
    showExhausted: "显示已耗尽",
    /** 开关色标（点击切启停）的提示 */
    toggleHint: "点击开启 / 关闭",
    /** 删除按钮的提示 */
    removeHint: "删除闹钟",
    /** 删除确认框 —— 物理删、没有回收站，所以说清楚「找不回来」 */
    removeTitle: (name: string) => `删除「${name}」？`,
    removeWhat: "这条闹钟会被永久删除，无法撤销。",
    removeConfirm: "删除",
    removeCancel: "取消",
    removeFailNotOwner: (by: string) => `只有建它的人能删（${by}）`,
    removeFailNotFound: "这条闹钟已经不在了",
    /** 开关失败（极少发生，但失败要说） */
    toggleFail: "没改成，请重试",
    /** 新建闹钟 dialog —— 表单字段 / 控件标签 / 提交反馈 */
    newAlarmForm: {
      title: (name: string) => `给「${name}」新建闹钟`,
      description: "到点把下面的话原样交给它，不摘要",
      agent: "泳道",
      agentHint: "点哪个组的 + 就预选谁，总管可改",
      name: "名称",
      namePlaceholder: "例如：晨间巡检",
      prompt: "到点做什么",
      promptPlaceholder: "到点要让 agent 做什么——原文交给它，不摘要",
      when: "什么时候响",
      kindOnce: "一次",
      kindDaily: "每天",
      kindWeekly: "每周",
      kindEvery: "每隔",
      date: "日期",
      time: "时间",
      pickDate: "选日期",
      onceDate: "触发日期",
      dailyTime: "每天几点",
      weeklyDays: "每周哪几天",
      weeklyTime: "几点",
      everySpan: "每隔",
      everyUnit: "单位",
      everyAnchorDate: "从哪天起算",
      everyAnchorHint: "可留空，留空 = 创建时刻起",
      window: "活性窗口",
      windowHint: "可留空。留空 = 创建时刻起、永不结束；选了按天生效",
      windowPick: "选活性窗口",
      windowClear: "清空窗口",
      weekdays: "工作日",
      enabled: "建好就启用",
      enabledHint: "关着也能建，只是先不响",
      cancel: "取消",
      create: "创建闹钟",
      creating: "正在创建…",
      nameRequired: "名称必填",
      promptRequired: "「到点做什么」必填",
      createFail: (reason: string) => `没建成：${reason}`,
      unitSecond: "秒",
      unitMinute: "分钟",
      unitHour: "小时",
    },
  },

  /** 传呼飞行的落点提示（光球飞到收件人头像时）*/
  mailFlight: {
    /** ⚠️ 是「投进邮局」不是「对方已收到」—— 语义见 lib/mail/flight.ts */
    delivered: "信已投进邮局",
  },

  /**
   * ⭐ 「你的消息」（#1467）—— 用户通知中心，轻量卡片列表。
   *
   * ⚠️ 全是**界面文字**。消息的主题 / 摘要 / 发件人是后端数据，原文展示，不翻译。
   */
  messages: {
    title: "你的消息",
    /** 尚未加载（首次）。 */
    loading: "正在读消息…",
    /** 一条都没有。 */
    empty: "还没有消息",
    /** 读失败 —— 跟「没有消息」分开说，别让用户以为自己的信没了。 */
    loadError: (message: string) => `读消息失败：${message}`,
    /** 等我回信的标记（expectsReply=true）。 */
    needsReply: "等你回应",
    /** 知会标记（expectsReply=false）—— 读过就行，不欠回。 */
    fyi: "知会",
    /** 卡片主题被截断时的 title 提示（hover 看全文）。 */
    hoverForFull: "悬停看全文",
    /** 手动刷新按钮（自动推送尚无通道时的兜底）。 */
    refresh: "刷新消息",
    /** 新消息徽标（标题左边）；打开面板时不刷掉、下次打开才消失。 */
    newBadge: "新",
    /** 卡片「前往」按钮：跳到发信 agent 的聊天。 */
    gotoChat: "前往",
    /** 卡片可点（打开全文弹窗）—— hover 提示。 */
    viewFull: "点击查看全文",
    /** 全文弹窗正在读。 */
    detailLoading: "正在读全文…",
    /** 读到了，但这封信没正文（bodyText 为 null）—— 不是错误。 */
    detailEmptyBody: "这封信没有正文",
    /** 后端说 null：这封信已经不在收件箱里了（跟「读失败」分开说）。 */
    detailMissing: "这封信已经不在你的收件箱里了",
    /** 读全文失败（调用出错）—— 跟「信没了」分开说。 */
    detailError: (message: string) => `读全文失败：${message}`,
    /** 全文弹窗底部回复框的占位符（2026-12-26 起：底部关闭按钮换成回复框）。 */
    replyPlaceholder: "回一封信…",
    /** 回复发送成功（输入框清空后的一行确认）。 */
    replySent: "已发送",
    /** 回复发送失败（后端给的原因）。 */
    replyError: (message: string) => `回复失败：${message}`,
  },


  /** ⭐ 电脑操控活跃检测（#1688）—— 顶部指示条 + 设置·通用 那一行 */
  desktopActivity: {
    /** 设置行 —— 卡片标题 */
    settingsSection: "电脑操控活跃检测",
    settingsSectionHint:
      "agent 操控本机时，顶部那条指示多久没动静就收起；你动鼠标接管后，多久自动把操控还回去。",
    settingsLabel: "多久没动静就收起",
    settingsHint: "改完立即生效。5 秒适合验收；30 秒是默认。",
    /** 档位文案（秒） */
    seconds: "{n} 秒",

    /** 指示条 —— 蓝 = agent 在操控 */
    blue: "Agent 正在操控你的电脑",
    /** 指示条 —— 绿 = 用户接管 */
    green: "你正在操控电脑",
    /** hover 展开的「谁 + 还剩几秒」—— 蓝 */
    moreBlue: "· {agent} · {n} 秒后自动收起",
    /** hover 展开的「谁 + 还剩几秒」—— 绿 */
    moreGreen: "· {agent} 已让位 · {n} 秒后自动归还",
    /** 绿条上的「继续」按钮 title */
    resumeTitle: "继续（把操控还给 Agent）",
    /** 「×」按钮 title */
    cancelTitle: "取消控制（立刻停掉 Agent）",

    /** 发给 agent 的系统消息（origin: "system" ⇒ 不进用户气泡） */
    msgUserTookOver: "用户正在操控电脑 —— 桌面工具调用在用户归还前会被拒绝，别重试。",
    msgUserReturned: "用户已归还操控 —— 可以继续用桌面工具了。",
    msgUserCancelled: "用户取消了你的操控。",
  },

  /* ⭐ 部门白板（#1749）—— 侧栏组 + BoardPanel + 章程表单 */
  board: {
    group: "部门白板",
    newSection: "新建部门",
    newSectionTitle: "新建部门",
    nameLabel: "部门名称",
    namePlaceholder: "比如：研发部",
    membersLabel: "成员",
    membersHint: "勾选加入这个部门的伙伴 —— 一个伙伴只能在一个部门",
    create: "创建",
    creating: "创建中…",
    cancel: "取消",
    close: "关闭",
    save: "保存",
    saving: "保存中…",
    loading: "加载中…",
    loadFailed: (msg: string) => `加载失败：${msg}`,
    saveFailed: (msg: string) => `保存失败：${msg}`,
    emptySections: "还没有部门",
    emptySectionsHint: "点上面的 ＋ 新建一个部门",

    leadTag: "领队",

    charterHeading: "章程",
    charterEmpty: "还没有章程",
    charterWrite: "写章程",
    charterEdit: "编辑",
    charterHint: "一个部门永远只有一份章程；改版会把旧版留在库里",
    charterDialogNew: "写章程",
    charterDialogEdit: "编辑章程",
    charterTitleLabel: "标题",
    charterTitleDefault: "部门章程",
    disciplineLabel: "项目纪律",
    disciplinePlaceholder: "写下这个部门要守的规矩",
    projectPathLabel: "项目目录",
    projectPathPlaceholder: "项目所在目录的路径",
    projectPathPick: "选择目录",
    projectPathRemove: "移除这个目录",
    dutiesLabel: "分工",
    dutiesAdd: "＋ 添加分工",
    dutyAgent: "伙伴",
    dutyAgentPlaceholder: "选一个伙伴",
    dutyNote: "分工描述",
    dutyNotePlaceholder: "负责什么",
    dutyRemove: "删除这条分工",

    noticesHeading: "公告",
    noticesEmpty: "还没有公告",
    noticeNew: "发公告",
    noticeDialogTitle: "发公告",
    noticeEditTitle: "编辑公告",
    noticeEdit: "编辑",
    noticeDelete: "删除",
    noticeDeleteConfirm: "删了不能恢复。",
    noticeTitleLabel: "标题",
    noticeBodyLabel: "正文",
    noticeBodyPlaceholder: "写点什么…（支持 markdown）",
    noticeValidUntilLabel: "有效期（可选）",
    noticeValidUntilPlaceholder: "选日期",
    noticeValidUntilClear: "清除有效期",
    noticeSend: "发布",
    /** 公告有效期三态（#1784；按本地日历日比，同一套 helper `validUntilState`） */
    validUntilExpired: (mmdd: string) => `已过期（${mmdd}）`,
    validUntilToday: "今天到期",
    validUntilLeft: (days: number) => `剩 ${days} 天`,
    proposesHeading: "帖子",
    proposesEmpty: "还没有帖子",
    proposeNew: "发帖",
    proposeDialogTitle: "发帖",
    proposeBodyPlaceholder: "正文（支持 markdown；打 @ 选成员叫醒、@all 叫醒全员）",
    proposeSubmit: "发帖",
    proposeDelete: "删除帖子",
    proposeDeleteConfirm: "它下面的回复会一起删掉，不能恢复。",
    postKindLabel: "类型",
    postKindPropose: "普通帖",
    postKindNotice: "公告",
    refresh: "刷新",
    more: "更多",

    todoPaneTitle: "部门待办",
    todoPaneShow: "展开部门待办",
    todoPaneHide: "收起部门待办",
    todoPaneLoading: "加载中…",
    todoPaneLoadFailed: (msg: string) => `加载失败：${msg}`,
    todoPaneEmpty: "这个部门还没有待办",
    todoPaneNoList: "这个部门还没关联待办列表",
    todoPaneResize: "拖动调整部门待办栏宽度",

    sectionEdit: "编辑",
    sectionEditTitle: "编辑部门",
    sectionDelete: "解散",
    sectionDeleteConfirm: () => "部门里的帖子、成员、已读记录会一起删掉，不能恢复（待办列表和条目保留）。",
    leadSet: "设为领队",
    leadUnset: "取消领队",
    memberAdd: "添加",
    memberRemove: "移除",
    memberSearch: "搜索伙伴",
    memberSearchEmpty: "没有匹配的伙伴",
    memberElsewhere: (name: string) => `已在 ${name}`,
    leadNeedMember: "先加入部门才能设为领队",
    /** 成员条溢出的「+N」圆片（#1784；2026-12-28 起点开是菜单列表，不再直开编辑 dialog）：`memberMore` 做 aria-label / title（列全名），`memberMoreHeading` 做菜单抬头 */
    memberMore: (n: number, names: string) => `还有 ${n} 人：${names}`,
    memberMoreHeading: (n: number) => `还有 ${n} 人`,
    repliesEmpty: "还没有回复",
    replyPlaceholder: "写回复…",
    replySend: "回复",
    stateOpen: "待拍板",
    stateAccepted: "已采纳",
    stateRejected: "已驳回",
    stateWithdrawn: "已撤回",
    accept: "采纳",
    reject: "驳回",
    withdraw: "撤回",
    replyTypeLabel: "回复类型",
    withdrawPlaceholder: "撤回原因（可选）",
    outcomePlaceholder: "补充说明（可选；留空回复就只有「采纳」）",
    outcomeHint: "采纳会自动建一条 pending 待办；这里写的会拼成一条回复（[采纳]说明）",
    reasonPlaceholder: "为什么没采纳",

    /** 表单：必填缺项的字段级提示（#1788） */
    fieldRequired: "请填写这一项",
    charterNeedContent: "至少写一块内容（项目纪律 / 项目目录 / 分工）",
    postDialogDesc: "写标题和正文发一条帖；正文里打 @ 选成员叫醒他、@all 叫醒全员",
    mentionAll: "全员",
    mentionListLabel: "叫醒成员",
    newSectionDesc: "给新部门起名，并挑出成员与领队",
    sectionEditDesc: "改部门名称、成员和领队",

    /** 关前确认：放弃未保存的修改（#1786） */
    discardTitle: "放弃未保存的修改？",
    discardBody: "你写的内容还没保存，关掉就没了。",
    discardKeep: "继续编辑",
    discardConfirm: "放弃修改",

    /** 存完 toast（#1786） */
    postSaved: "已发布",
    noticeUpdated: "公告已更新",
    charterSaved: "章程已保存",
    sectionSaved: "部门已更新",
    sectionCreated: "部门已创建",

    /** 危险操作确认框（#1787） */
    noticeDeleteTitle: "删除这条公告？",
    noticeDeleteAction: "删除公告",
    proposeDeleteTitle: "删除这条帖子？",
    proposeDeleteAction: "删除帖子",
    sectionDeleteTitle: (name: string) => `解散「${name}」？`,
    sectionDeleteAction: "解散部门",
  },

};

/** ⭐ 消息契约：其它语言必须是这个形状（结构 + 值类型，值本身可以不同） */
export type Messages = typeof zh;
