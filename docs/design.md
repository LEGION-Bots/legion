# legion 设计思路记录

> **这份文档和 `AGENTS.md` 的分工**：
> - `AGENTS.md` 写「**怎么做**」—— 规矩、SOP、铁律（给干活的人照着做）
> - 这份写「**为什么这么想**」—— 决策背景、备选方案、取舍代价、还没定的（给复盘的人看痕迹）
>
> ⚠️ 当前处于**摸索阶段**：以下都是「当前判断」，不是定论。会变，变了就往 §6 追加一条。

---

## 1. 立项动机

legion 是 **IDES 商业版（渠道特供版）**，独立实现、非 fork。

但除了"再做一个版本"，还挂着两个更具体的动机——**它们都是冲着 ides 的痛处去的**：

| 想解决的 | ides 的现状 | legion 要变成 |
|---|---|---|
| **Tauri dogfood** | 开发界面**必须打包**才能测 | 开发回路里**没有打包**这一步 |
| **可测试性** | UI 只能人眼看，逻辑散在组件里测不了 | UI 能**自动化验证**，逻辑能**单测** |

> ⭐ **这两条是 legion 存在的理由。退化回"必须打包才能测"，等于这个项目白立。**

**为什么现在立规矩**：legion 现在能随手 `tauri dev` 并且秒起——但这是**空壳红利，不是能力**。它现在能起来，只因为它里面还什么都没有。
真正会出问题的是接上 `ides-core` 之后：后端起来、模型加载、MCP 启动之后，路径/权限/时序全都开始不一样。
**约束必须在空壳时立**——等填满了就改不动了。

---

## 2. 核心决策

每条记成：**背景 → 选了什么 → 为什么 → 代价**。

### D1 · 技术栈：Rust + Tauri 2 + Svelte 5 + Vite 6 + TS

- **背景**：legion 要从零起，栈可以任选。
- **选择**：跟主仓 `hermes-webui` 对齐（Tauri 2 / Svelte 5 / Vite 6 / TS / npm）。
- **理由**：
  1. 主仓已在这套上积累（含性能踩坑、测试手法），**换栈等于重新踩一遍**；
  2. UI 线框稿是 HTML，转 Svelte 近乎直译；
  3. 将来抽 `ides-core` 时，前后端的**契约与模式可复用**，不用在两套心智模型间切。
- **备选**：
  - **React** —— 生态大、招人容易。但丢掉既有经验，且流式高频更新下要重新调优。
  - **原生 TS 无框架** —— 四栏固定布局理论上能扛，但流式 + 状态一多，手写 DOM 会很难受。
- **代价**：跟主仓同栈 = 也继承了它的**思维惯性**。要警惕"照着 ides 抄"。

### D2 · 结构：cargo workspace，而非单 crate

```
legion/
├── Cargo.toml            # workspace 根
└── crates/legion-webui/  # Tauri app
```

- **理由**：成本几乎为零（一个根 `Cargo.toml`），但**将来当下游引 `ides-core` 时不用大搬家**。
- **代价**：预研期多一层目录。

### D3 · IPC 适配层 —— 快通道的**根基**

- **背景**：`invoke()` 在浏览器里直接报错（实测：`__TAURI_INTERNALS__` 是 `undefined`）。
- **选择**：**组件不许 `import "@tauri-apps/api"`，一切走 `ipc.call(...)` / `ipc.listen(...)`。**

```
src/lib/ipc/
├── contract.ts      契约（单一事实源）
├── types.ts         IpcAdapter 接口
├── tauri-adapter.ts 真 ← 全项目唯一允许 import @tauri-apps/api 的文件
├── mock-adapter.ts  假
└── index.ts         环境探测，自动切换
```

- **理由（这条是整个项目最关键的）**：
  1. **快通道能跑，全靠它** —— mock adapter 一装，`invoke 失败` 变成 `返回假数据`，浏览器这条路才在**真实项目**里活着；
  2. **契约会强制同步** —— `contract.ts` 加命令，`mock-adapter.ts` 不补假实现就**编译不过**（TS 类型约束），杜绝"契约改了、mock 忘了、一测就炸"；
  3. **零配置切换** —— 前端不需要知道自己在哪跑。

- **代价 / 纪律**：多一层间接。**必须有人（agent）真的守这条规矩**——一旦有人图省事直接 `invoke`，这层就烂了，快通道跟着断。

### D4 · mock 的哲学：**夹具，不是模拟器**

- **背景**：一开始讨论"mock 要做多厚"，有过分歧——一度倾向"厚 = 有状态假后端"。
- **转折点**：意识到「厚」不是重点，**「谁驱动状态」才是**：

| | ❌ 模拟器 | ✅ 夹具 |
|---|---|---|
| 怎么到某个状态 | 得先走到那儿（聊 50 轮才看见长对话） | 一条命令直达 |
| 同样操作两次 | 可能不一样 | **永远一样** |

- **选择**：**判据 = 一条命令能到达 + 每次结果一样**。分四档，**第 4 档明确不要**：

| 档 | 用途 | 确定性 |
|---|---|---|
| 1. 静态夹具（默认，覆盖大半） | 空态 / 列表 / 报错 / 超长 | ✅ |
| 2. 场景夹具 | 一整套界面状态 | ✅ |
| 3. 脚本序列（**只为流式/时序**） | 吐字、工具调用中途 | ✅ |
| ~~4. 有状态模拟器~~ | ~~不要~~ | ❌ 运气 |

- **关键洞察**：**动画是「序列」，静态返回值没有时间维度**——一个 `string` 变不出一行字一个字往上长。
  但解法**不是"上模拟器"**，是**把返回值变成帧数组**：`() => ["你", "你好", "你好，"]` —— 还是死的，仍然确定。
- **两条禁令**：**禁止 timer 自动滴帧**（随机源，要 `step()` 手动步进）；**mock 延迟必须可设且默认 0**。
- **代价**：帧序列要人写。但换来的是**"想看的状态"和"想看它的动作"之间没有距离**。

### D5 · 状态墙：一次全展现

- **洞察**：**聊天的状态是离散且有限的**（普通 / 超长 / 代码块 / 报错 / 工具调用中 / 工具调用完 / 流式吐一半 / 空态）——数得出来。
  **既然是有限的，就没必要一个个走过去看。**
- **选择**：`StateWall.svelte`，所有状态一次铺出来。
- **额外收获**：它就是**未来的视觉回归面**——改完截图对比，"改烂了没有"一眼看完。
- **设计要点**：每格**不是硬编码 HTML**，而是「一串事件 → 喂给 reducer」跑出来的 → **状态墙本身就在验证状态机**。

### D6 · 状态放哪：取 MVVM 的「神」，不取「形」

> 讨论源头：WPF 的 **design data** 跟我们 mock 是同一个机制吗？

- **结论：是同一个机制** —— 都是"环境探测 → 切数据源"：

| | WPF | legion |
|---|---|---|
| 探测 | `DesignerProperties.IsInDesignMode` | `"__TAURI_INTERNALS__" in window` |
| 设计时 | design data | mock |

- **但有个关键差别**：**WPF 的 design data 只能看不能交互；我们的 mock 能点、能调、能断言** —— 是超集，不是等价物。
  （主仓 `preview/` 里那个静态下单 HTML，**那才是 design data 的真等价物**。）

- **关于"Tauri 是不是 MVVM"**：这个问法**把两层混在一起了** —— Tauri 是**进程边界 + IPC 通道**（系统架构层），MVVM 是**前端内部代码组织**（代码组织层）。两者正交。
  Tauri 官方文档讲架构只讲进程模型，**从头到尾没提 MVVM**（原话：frontend-agnostic）。

- **选择：取神不取形。**
  - **神（要拿）**：**把 UI 逻辑从 View 里抽出来变成能被单元测试的代码**。这才是 MVVM 唯一真正重要的东西。
  - **形（不拿）**：ViewModel 独立层 / 双向绑定 / `INotifyPropertyChanged` 样板 —— Svelte 5 的 runes **已经内化**了它。

- **落地形式**：

| 放哪 | 放什么 | 怎么测 |
|---|---|---|
| `src/lib/**/*.ts`（纯函数） | 状态转移（reducer / 状态机） | **vitest**（L1） |
| `src/lib/**/*.svelte.ts`（runes） | 把纯函数接到 `$state` 的**薄** store | 间接覆盖 |
| `src/**/*.svelte` | **只管渲染** | **CDP**（L2） |

- **陷阱**：Svelte 允许状态直接写在组件里 —— **太容易退化成"逻辑散在 View 里"，就丢了唯一值钱的东西**。
- **判据**：如果一段逻辑**只能在浏览器里点着看、写不出单测**，它就该被挪出组件。
- **反例标本（主仓）**：`hermes-webui` 是"**事实上的 MVVM**"（`gateway.ts` 1145 行就是那个 VM），**但它是长出来的、不是设计出来的**，代价两条：
  1. VM 层跟 Tauri API **焊死**（自己 `invoke`）→ 浏览器跑不起来 → 所以验前端得用"软链真代码 + alias mock"那种硬核手法；
  2. **8 个 `.svelte` 组件自己 `invoke`**（App / AboutDialog / Chat / ChatMessage / FirstRunWizard / NavBar / Settings / WindowResizeHandle；全项目共 16 处）→ 逻辑散在 View 里 → 那部分没法单测。
  > **以为有了 MVVM，最值钱的可测性却没拿到 —— 这就是取其形的代价。**

### D7 · 壳归壳

- **选择**：`src-tauri/` **只放窗口 + IPC 转发**。禁止业务逻辑、进程启动、路径解析、后台线程。
- **理由**：**壳薄 → 极少改 → 极少重编译**。
- **ides 的教训**（实测）：`webui/src-tauri/` 里塞了 `balance.rs` / `cloud.rs` / `config.rs` / `env.rs` / `gateway.rs` / `provider.rs` / `restart.rs` ——
  整个 `src-tauri/` 的 `.rs` 代码 **3181 行**（`main.rs` 1384 行），壳变成"启动器"。**这是"开发界面必须打包"的根源嫌疑之一**。

> 📌 **一次纠错留痕**：这条最早被我写成"`main.rs` 6 万多行"——**那是字节数（62578B）被当成了行数**，实际 1384 行，差了 45 倍。
> 教训：**读数字先问口径**（`wc -c` ≠ `wc -l`）。凡引用数字，写进文档前重新实测一遍。

### D8 · legion 是平台，agent 是住户 ⭐

> 这是 legion 与 ides 的**定位级差别**，也是后续所有架构决策的源头。

- **背景**：ides 是「**一个 agent + 一堆工具**」；legion 是「**一个平台 + 多个 agent**」。
- **设想**：**legion 把自己的一部分能力开给 agent**，让它能伸手够到平台——读数据、操作某些部分、管理平台功能。
  （⚠️ 最初设想的载体是"开一个 MCP"；几轮讨论后定型为**内置工具直连**，见本节「能力怎么开」。）

#### 定位：从一对一信任，变成一对多策略

| | ides | legion |
|---|---|---|
| 谁用 | 一个 agent | **多个 agent** |
| agent 是什么 | 唯一的操作者 | **平台的住户（用户）** |
| 权限来源 | 人对具体 agent 的信任 | **规则** |
| 举例 | 煊给阿呆开 `restart ides` —— 因为是"你"，所以给 | 每个住户按门牌授权，不认人只认规则 |

#### 域模型：合租宿舍

```
legion（合租房 = 平台 = 应用门面 / Application 对象）
│
├── 人类（房东 / 真正的 root —— 唯一能改「授权表」的人）
│
├── 平台域 —— ⚠️ **两块，都不是工作台**（2026-10-16 定）
│   ├── 平台界面（**不是工具**，纯 UI 入口）
│   │     · legion settings（=「设置」）· Todo / 日程 / 项目记忆 / 定时任务 / MCP / Skills …
│   ├── 平台工具集（**provider 结构，不是 MCP**）
│   │     · 表情包、收藏夹 …（无 UI 或纯 UI 入口）
│   │     · 创建 agent 时注册 ⇒ 全体 agent 默认继承（⚠️ 准入线：**不跨房间**）
│   └── ~~legion settings 工作台（主理人 = 管家）~~ ← **2026-10-16 废止**，见下
│
└── 房间（agent 域 —— 私有，靠 profile 隔离）
    ├── 我的 MCP / skill / tool
    ├── 我的记忆 / 私人聊天记录
    ├── 我的 setting（模型、分组）
    ├── ⭐ **我的工作台实例**（会话打开即注册 / 关掉即卸载）
    └── ⭐ 门牌：**我被授权使用哪些平台能力**
```

- **三档作用域，不是两档**（第三档必须显式存在，否则"平台域"会慢慢长成"什么都能"）：

| 层 | 谁能碰 | 例子 |
|---|---|---|
| **房间**（agent 域） | 只有住户自己 | 我的记忆、我的模型设置 |
| **公共区**（平台域） | agent 可操作（**分工具有等级**） | 列 agent、管理自己的 MCP<br>⚠️ **2026-10-16 修订**：不再物化成「settings 工作台」⇒ 变成**平台工具集**（provider，非 MCP）；⚠️ 准入线：**不跨房间**（跨房间的属于某个房间，不进这个集） |
| **物业**（宿主特权） | **agent 永远碰不到** | 改授权表本身、平台安全配置 |

#### ⭐⭐ 重大修订（2026-10-16 煊定）：工作台归【会话/agent 域】，平台能力走 provider

> ~~**一句话**：legion 只有**一类**东西 —— **工作台 + 它的主理人**。~~
> **改为**：**legion 有两类归属** ——
> **① 会话/agent 域**：工作台（MCP App，**会话持有**）；**② 平台域**：平台界面 + 平台工具集。

**为什么改（两个根因）**：

**根因一：「打开」和「绑定」共用一个词。** 工作台入口原来有三个（左栏图标 / agent / 空 agent 都能开），
于是「**工作台是 legion 的、会话的、还是 agent 的**」说不清：

| 层 | 是什么 | 数量 | 生命周期 |
|---|---|---|---|
| **打开** | 会话里开着的 tab | **复数** | 会话级，随时开关 |
| **pin** | 钉给这个 agent 的 | 待定 | 持久，不可关（防误关） |

**根因二：settings 是全局的，没有会话。** 工作台能**按会话路由**，是因为它在**会话里**；
settings 路由不了 ⇒ 它落不进工作台模型。

> ⭐ **判据（比形态判据硬）**：**能不能按会话路由 = 是不是工作台**。
> 它问的是**归属**；`isWorkbench = 有 UI` 问的是**形态**。

**⇒ 新模型（COM 式：会话 = 工作台容器）**：

```
agent / 会话 ──has──→ 工作台实例（复数）
                       · 打开 tab ⇒ 持久化注册（挂载 MCP）
                       · 关掉 tab ⇒ 卸载
                       · agent 感知 = 它的 tools/list（注册了就在）
```

- 类比（煊）：`Excel.Application.Workbooks` 拿到的是**当前打开的那些**，不是磁盘上所有文档
- 类比：浏览器的**固定 tab**；空会话给一个 **blank 欢迎页**（像新标签页）去开
- **pin**（语义弱化）：**纯前端属性** —— 只做两件事：**隐藏关闭按钮 + 置顶 tab**（防误关）。不是机制。

**⇒ 「三个老问题」换了答案**：

| 老问题 | ~~原答案（10-14）~~ | **现答案（10-16）** |
|---|---|---|
| 管家是平级 agent 还是新种类？ | 它是 settings 工作台的主理人 | **没有管家这个角色** —— 启动时**默认创建一个 agent**；用户可**自己添加**。左栏 + 联系人弹窗管理/选择 |
| 谁能当管家？ | 谁能挂 settings 工作台 | ——（问题消失） |
| 权限系统怎么设计？ | 不需要 —— 隔离是"没有"出来的 | **仍是"不需要"，判据换了**（见下） |

**⭐ 隔离仍是天然的（理由换了）**：

```
阿呆够不到「查别人聊天记录」这类能力
  → 因为它是【跨房间】的，压根不在平台工具集里
  → 没有入口 ⇒ 不需要检查
```

**⭐ 「不分档」的精确表述（煊）**：**平台工具集不按 agent 分档** ——
legion provider 提供的工具，**所有 agent 默认继承注册**（KISS 先跑通），
具体问题**交给授权表**。
⚠️ **但有一条准入线：不跨房间** ——

| 平台工具集里 | 例 | 全给有问题吗 |
|---|---|---|
| **不跨房间** | 启停自己、看自己状态、表情包 | **没有** ⇒ 全给 |
| **跨房间** | 查**别的** agent 的记录 / 记忆 | **有** ⇒ **不进这个集**（归属不对，它属于某个房间） |

**⚠️ 自授防线还在，换了载体**：

> ~~怕「工作台自己把工具面全开」~~ ⇒
> 现在：**「改授权表」压根不是给 agent 的工具**（D14：只有人类能改）
> ⇒ 它是**平台 UI 的一个动作**，不进工具面 ⇒ **agent 结构上够不到**。

**⚠️ 一个代价，记账不拦**（煊认 KISS）：

> **打开即注册 ⇒ 开 N 个 tab = N 份 schema 进 context。**
> 这正是原 §4 反对复数工作台的理由。现在控制权交给用户（自己关）。
> 记着：以后用户抱怨「agent 变笨」，第一嫌疑就是开了太多工作台。

**⭐⭐ 心智模型（煊）：「工作台栏」≡ `mcp manager` 的可视化界面**

> **会话右侧那一栏，管理方式跟 mcp manager 一模一样。**
> **打开工作台 = 用户给你注册了 MCP；关掉 = disable。**

| mcp manager 里 | 工作台栏里 |
|---|---|
| `enable` 一个 MCP server | **打开**一个工作台 tab |
| 工具进 `tools/list` | 工作台的工具**注册给这个 agent** |
| `disable`（不是删） | **关掉** tab（**软收回**，历史留着） |
| 持久化配置 | **持久化**（下次开 app 还在） |

**为什么这个类比有价值**：它把「打开即注册 / 关掉即卸载」这套抽象，
**落到一个已经存在、已经在跑的操作上** —— 不需要新概念，也不需要新机制。

**⇒ 定案（2026-10-16 煊，四条一起收）**：

| 问题 | 定案 | 理由（煊） |
|---|---|---|
| **pin 单个还是复数** | **先复数**（以后改单个 = 改一个 `pin-limit` 值） | 代价极小，留余地 |
| **同 server 被多 agent 打开** | **各一份实例**（不共享连接） | 「可能存在 **agent token** 这种东西区分每个 agent 的身份」⇒ 各一份才装得下 |
| **「打开」算不算一次授权** | ✅ **算**。打开 = 走**缺省授权表**（= 用户愿意）；用户可**改**授权表，**单独持久化「A agent 对 B 工作台 tool」的授权**，以后打开**沿用那份** | 打开这个动作本身就表达了"我愿意" |
| **关掉 tab 后历史** | **软收回**（= `mcp manager` 的 `enable` 开关） | 当前不注册，历史留着 —— 硬卸载会让 agent 回看历史时对不上账 |

**⭐ 授权表表述随之一般化**（煊确认）：

> ~~授权表 ≡ 每个工作台对它的主理人暴露了哪些工具~~
> ⇒ **授权表 ≡ 每个工具源，对每个 agent，暴露哪些工具。**
> key = **(agent, 工作台, 工具名)**（D14 的 key 仍是本质）。
> 生效方式：**打开时走缺省 → 用户可改 → 改动持久化 → 下次打开沿用**。

**⚠️ 保留的两条**（没被这次修订动到）：
- **`profile ↔ agent = 1:1`**（D8 定稿，不变）
- **「没有 Session 这一层」**（一个 profile = 一个 agent = 永远同一个会话）
  ⇒ 所以「会话」**仍是 UI 文案**，不是实体；左栏那一列 = **agent 列表**（`AgentList.svelte`）

#### ⭐ isWorkbench：工作台不是「类」，是「**标记**」（2026-10-14 煊）

> 煊：**「MCP App、无 UI 的 MCP —— 其实都一视同仁。**
> **有 UI 且【标记为工作台类型】的才叫工作台，按【会话内注册】管理；**
> **没标记的，按 legion 平台能力提供给 agent。**
> **也就是『是否是工作台』其实是个【属性定义】的问题** ——
> 跟管理平台里 `isAdmin=true` 和普通用户的区别一样，就一个 flag。」

⚠️ **2026-10-16 修订**：「比一切皆是工作台更彻底」那层修辞**作废**（改成两类归属，见上）；
但**这条判据本身仍成立** —— 连"工作台"都**不是一类东西**，是一个 **flag**。

| | 有 UI | 无 UI |
|---|---|---|
| **`isWorkbench = true`** | **工作台**（会话内注册）—— 如自媒体工作台 | ⚠️ 不该有（工作台的意义在界面面） |
| **`isWorkbench = false`** | 平台的 UI 能力（待定，见下） | **平台工具集**——表情包、收藏夹（不是 MCP） |

**⇒ 两个判据被拆开了**（这是这条定义最锋利的地方）：

```
「有没有 UI」  是【形态】
「是不是工作台」是【角色】      ← 之前把前者当成后者的前提，所以无 UI 的没地方去
```

**⇒ ⚠️ 2026-10-16**：~~「legion 只有一类东西」不仅保住，还更强了~~ —— **这句作废**（现在有两类归属，见上方重大修订）。
但**「插件」这个统一的底座概念仍然好用**：有面 / 无面只是**形态**，工作台是它的一个**标记**。

**⭐ 顺带解掉两件事**：

1. **legion 的公用能力有位置了** —— 进**平台工具集**（见上方「组织形态：一个工具集」），
   如表情包、收藏夹。地位与内置工具相同（provider 结构，创建 agent 时注册）—— ⚠️ **不是 MCP**
2. **渲染困境也解了**（见后方「渲染三档」）—— ⚠️ 注意这里**不靠外化成 MCP**；
   靠的是「**legion 认识自己的工具**」：
   - legion **自己的**工具 ⇒ legion 认识 ⇒ **内置 map 有资格管**（key = 数据形状）
   - **第三方的** tool ⇒ legion 不认识 ⇒ 只能由 **server 自己声明** `_meta.ui.resourceUri`

**⚠️ 那个「多出来的格子」不用纠结了**（煊，同日）：

> 「我们**分好这两类就行了**，不用纠结以后会装什么 mcp 无 ui、mcp App 无主理人。」

**⇒ 实践上只有两类**：**平台工具集**（无害、不进表）｜**工作台**（有界面 + `isWorkbench`）。

那第三格呢？看**它从哪来**：

| 「有 UI 但没标工作台」是 | 那是 | 表现在哪 |
|---|---|---|
| **legion 自己写的**（如收藏夹的界面） | **纯 UI 入口**（煊：「只是**读数据库**而已」） | legion 自己的前端页面 —— **不是 MCP App**，不需要 `resourceUri`，不占工作台 ⇒ **MCP 层面不存在这一格** |
| **第三方提供的** | 待定（但**不用现在纠结**） | —— |

> 煊：「**legion 的收藏夹如果需要 ui，本质上就只是纯 ui 入口，不属于工作台，它只是读数据库而已。**」

**「管理」随之拆两半**（2026-10-16 改：管家没了，但这条**判据**保留）：

| | 例 | 谁做 |
|---|---|---|
| **运维** | 看状态、启停、改配置、查记录 | ✅ **agent**（平台工具集里的工具，**不按 agent 分档**） |
| **分配** | **创建 agent / 改门牌 / 装新工作台** | ~~❌ **人类**~~ → ⚠️ **2026-12-07 起：拿到 `legion_agent_*` 工具的 agent** |

（「创建 agent」不是"管理某个 agent"，是"**决定楼里有没有这个房间**" —— 房东的事。
　　⚠️ 2026-10-16：既然分配不是工具，「**谁能分配**」这个问题**自动消失**，答案恒为人类。

　　⚠️⚠️ **2026-12-07 推翻（煊派活「让 agent 可以创建移除修改 agent 伙伴」）**：
　　**agent 管理成了工具**（`legion_agent_list / create / update / delete`）。
　　「谁能分配」这个问题**回来了**，答案 = **装配时给了 `agent_admin` 的 agent**
　　（`legion_toolset` 里不装 ⇒ 结构上够不到，这条隔离判据不变）。
　　⚠️ 工作台安装/卸载**没有**跟着开放 —— 那一条仍然是人。
　　⚠️ 边界：不能删自己（执行体拦）、不能删总管（壳按 `org.toml` 拦，读失败 fail-closed）、
　　删除 = 移进回收站（人格删了不可重建）。）

##### 平台管理界面 = 一组 **manager**（2026-10-14 煊；⚠️ 2026-10-16 从「settings 工作台」降为「平台界面」）

> **心智模型：管理界面 = 操作系统的"运维后台"。**
> legion 有哪些需要人类维护的功能，都可以**装进这里**。
> ⚠️ 2026-10-16：它**不是工作台**（全局、没有会话 ⇒ 路由不了）—— 是**平台界面 + 平台工具集**。

用 `manager / service` 粒度设计（一个 manager 管一类资源，各自暴露一组能力）：

| manager | 管什么 | 能做什么（**运维档**） |
|---|---|---|
| **App manager** | 应用前端 + 配置（界面、数据） | 查看/改配置 |
| **agent manager** | 智能体 | **至少能查**：有哪些 agent<br>（启停/改配置属运维档；创建/授权属分配档 ⇒ 人类）<br>⚠️ 2026-12-07：**创建 / 改资料 / 移除已开放给 agent 工具**（见上一条），授权仍属人类 |
| **workbench manager** | 工作台 | **至少能查**；安装/卸载属分配档 ⇒ 人类 |
| （待定） | 更多 manager 随平台功能长出来 | —— |

**两条纪律**：

1. **粒度是 manager，不是"一个大 API"** —— 每类资源一个 manager，边界跟资源对齐；
   ⇒ 将来「能管哪些」= **给哪些 manager、给到哪几个方法**（正是"暴露多少在它之外定义"）。
2. **清单等真做平台功能时才定**（煊）—— 现在别发明用不上的能力。上面三条是**已知会有的下限**。

**骨架已落**（2026-10-14，`lib/managers/`）：三个 manager 各留空壳，只有"查"这一档 ——

| manager | 现在有 | ❌ 不做（留人类） |
|---|---|---|
| App manager | `getVersion()`（真跑通，走 IPC，Rust 侧 `env!("CARGO_PKG_VERSION")`） | —— |
| Agent manager | `list()` | create / 改门牌 / 挂工作台 |
| Workbench manager | `list()` / `runtime()` | mount / unmount / claim（认领 = 挂载 = 分配） |

**⭐ 为什么这是"薄平台"（对 D7 / ides 教训）**：

| | 加一个功能要做的事 |
|---|---|
| **ides** | 壳里加一个模块（gateway / cloud / balance / provider…）→ `src-tauri` **3181 行** → 必须打包 |
| **legion** | **装一个工作台** → 平台代码不动 |

> ## 平台代码**不随功能增长** —— 这才是"薄"的工程含义。

（跟微信一个道理：它**不发明"应用入口体系"，应用 = 账号**。
legion 不发明"功能模块"，**功能 = 工作台**。类比可以借，关系别顺走 —— 见 `business.md` §4.2：
公众号是"第三方以自身名义"⇒ 平台侧；我们的 agent 是**用户自己建的** ⇒ 住户/自营。）

- **信任锚点 = 人类**（⚠️ 2026-10-16 改：**没有管家角色**）：
  任何权限系统都需要一个起点（root / 第一个 admin）—— legion 的起点**就是人类（房东）**。
  ⚠️ **agent 一律不是 root**（会犯错、会被 prompt 注入）。
  ⭐ **关键规矩：agent 能「用」平台能力，但「改授权表」压根不是工具** ——
  它是**平台 UI 的动作**（只有人类点得到）⇒ **结构上 agent 够不到**，不靠自觉。
  启动形态（10-16 煊定）：**legion 启动时默认创建一个 agent**（给用户一个能用的），用户可自行添加。

#### ⭐ 领域对象的层次（2026-10-14 定稿）

**两侧**（单一事实源 = `crates/legion-webui/src/lib/managers/types.ts`）：

```
agent 侧                          工作台侧
Profile（身份 / 隔离单元）        McpServer（连接单元）
   │ ⭐ 1:1（煊定）                  │ 1:N
AgentInstance（运行实体）         WorkbenchDef（**发现**到的定义，不是手写）
   （没有 Session 这一层）          │ N:1（⚠️ 2026-10-16 改）
   │                                │   **工作台实例属于打开的会话**（不是"主理人"）
   └──── 持有（打开即注册 / 关掉即卸载）────┘
                                    · pin = 纯前端属性（隐藏关闭按钮 + 置顶）
```

##### ⭐ profile ↔ agent = **1:1**（煊，2026-10-14）

**IDES agent 的设计特点**：**一个 profile = 一个 agent = 永远同一个会话**。
agent **没有"会话"概念**。硬证据（`hermes-core/src/client.rs` 源码原话）：

> `/// ...IDES 一个进程 ≈ 一个长对话，因此进程启动时生成一次 UUID，`
> `/// 进程生命周期内复用（OnceLock 保证线程安全 + 只生成一次）。`

##### ⭐ 一个类比说清「会话不存在」（煊）

> **你跟妈妈微信聊天，不存在 session。**
> 你一直是跟**同一个他**在**同一个聊天框**里聊；历史记录只是**聊天记录**，
> 你可以往回翻，但**不代表"那个他"切了另一个 session**。

**⇒ legion 也走这个模型。**

**那 `data/sessions/*.jsonl` 是什么**：**只是聊天记录的日志** ——
里面那个 uuid **只为了切块**（不重复写进同一个文件）。
（那批日志当初是为了做「微信聊天记录查看器」留的，一直搁着。）

> **⇒ 聊天记录是"数据层面"的事，不是"领域模型"里的一层。**
> agent 有"自己的一份聊天记录日志"，将来可能由 **legion 负责记录**。
> ⬜ **TODO（以后说）**：要不要给 agent 一个 `session` 工具去**捞自己的聊天记录**。
> ✅ **2026-11-21 做了**，但**名字不叫 `session`** —— 既然「会话」这个轴不存在，就叫
> `legion_chat_dump({date})`：一天一个文件、只回路径，靠 `grep` 查（#755）。

**⇒ 三个曾经想岔的地方，纠正掉**：

| # | 曾以为 | 实际 |
|---|---|---|
| 1 | `Session` 和 `Agent` 是两层（一个 agent 多段对话） | **「会话」这个轴不存在** —— `agent id 就是 session id` |
| 2 | `getMessages({ sessionId: agentId })` 是 bug | **是对的**（现已改名为 `{ agentId }`）—— 一个 agent 就是一段对话 |
| 3 | 影分身 ⇒ profile 1:N（我提的，**错**） | **影分身不进住户表** —— D12 §9 原话「住哪 = **不存在**」 |

**落到代码**（2026-10-14）：三处重复的类型**统一到一处**
（曾经 `ipc/contract.ts` 的 `Session` / `workbench/model.ts` 的 `Agent` /
`managers/types.ts` 的 `AgentInstance` 都在说同一个东西）：

| 改动 | |
|---|---|
| `Session` 类型 | → **`Agent`**（单一事实源住 `ipc/contract.ts`，`model.ts` 重导出） |
| 命令 `listSessions` | → **`listAgents`** |
| `getMessages({ sessionId })` | → **`getMessages({ agentId })`** |
| `SessionList.svelte` | → **`AgentList.svelte`**（UI 文案仍叫"会话"—— 用户视角是对的） |
| `workbench/sessions.svelte.ts` | → **`runtimes.svelte.ts`**（它管的是"工作台运行态"，跟"会话"无关 —— **别让同一个词有两个意思**） |

##### ⭐ 影分身 vs 外派（煊，2026-10-14）

| | 影分身 | 外派 / 外援 |
|---|---|---|
| 是什么 | agent **自己的 subagent / delegate 工具** | 找**平级个体 agent** 干活 |
| 平台管吗 | ❌ **不管**（"方式"，内部事务） | ✅ **管**（"位置"，是住户） |
| 在领域模型里吗 | **不在** | **在**（是另一个 agent、另一个 profile） |

⇒ **影分身不会让 profile 变成 1:N。** 这一条同时清掉了 §4 待定「委派不可传递」的边界。

##### ⚠️ 路由的坑（会咬人，务必别踩）

MCP **传输层**也有个 `sessionId`（`message-transport.d.ts`）：

> `Optional session identifier for this transport connection.`
> `Set by the MCP SDK ... Not required for PostMessageTransport functionality.`

**它是「每条连接」的，不是「每个 agent」的** —— 而我们**按 server 复用连接**
（一个 server 只连一次）⇒ 若两个 agent 的工作台**来自同一个 server**，
**它们的传输层 sessionId 是同一个**。

> ⇒ **路由只能靠"谁发的"（bridge / iframe），绝不能用传输层 sessionId。**
> （平时两者看起来一样，一旦多 agent 共用 server 就露馅。）

**顺带**：① `ui/message` 的落点**早就是通的**（⚠️ 2026-10-16 更新：原写「1:1 ⇒ 知道工作台就知道主理人」，
现改为「**工作台属于会话 ⇒ 落点就是那个会话**」），
agent id == session id 不给路由"加能力"，它**少一个轴**。
② 工作台的天然标识是**发现**出来的：`{ serverUrl, tool }` + 界面面 `resourceUri`
（标准里 tool 的 `_meta.ui.resourceUri`；`visibility: ["model","app"]` 就是 D12 的"两个面"）。
现在夹具里的 `"wb-media"` 是**假替身**，接真 server 后会消失。

---

#### 像 OpenClaw 的主 agent，但不同（⚠️ 2026-10-16：「管家」角色已取消，本节留作**对照**）

> ⚠️ 10-16 起 legion **没有管家这个角色**（启动默认建一个 agent + 用户自己加）。
> 下表「legion」一列，读作「**平台治理能力**」—— 它是**工具集**，不是某个 agent 的身份。

| | OpenClaw 主 agent | legion（平台治理） |
|---|---|---|
| 关系 | **编排者 vs 子任务**（层级） | **物业 vs 住户**（平级） |
| 其他 agent 是谁 | 它**派生**的临时工，任务完就散 | **独立住户**，常住，各有门牌 |
| 它干什么 | 派活、汇总结果 | 平台治理（agent / MCP / skill 管理） |
| 权限从哪来 | 它是**源头**，往下派 | 它是**受托**，人类给它（**改授权表压根不是工具**） |

> 一句话：**OpenClaw 的主 agent 是「包工头」，legion 的平台治理是「物业管理员」。**
> 一个管「谁派生谁」，一个管「谁住哪儿」。

#### 能力怎么开：不做 MCP 封装，改「内置工具直连」⭐

- **最初设想**：legion 开一个 **MCP**，agent 通过它访问平台。
- **定型**：**不做 MCP 封装**。平台能力做成 **agent 的内置工具**（**平台工具集**），创建 agent 时注册，**进程内直连**。（⚠️ 10-16：**不按 agent 分档**，全体默认继承。）

**判据来自 ides 的现状**（读源码核实，非推测）：

| 你想干什么 | 用什么 | 走哪条 |
|---|---|---|
| 注册**内置**工具 | `register_all_tools()` | **进程内直连** |
| 注册 **MCP / 自定义**工具 | `register_external()` | 外部，经适配 |

`hermes-core/src/tools.rs` 开头就写着「Tool registration — **the one true way**」——**一个注册表，两种来源**。
（彩蛋：`mcp_manager` 本身也是**内置工具**——管理 MCP 的能力自己是原生工具。）

> **能省掉的是「传输」，省不掉的是「形状」。**
> 工具名 / 说明 / 参数 schema（形状）必须保留——agent 靠它决定调不调；正好 MCP 已标准化这套形状
> （ides 用 `ToolSchema::from_type::<T>()` 从 Rust 类型直推）。
> 传输（wire protocol）进程内直连即可，MCP 纯属开销。
> **形状照那套 schema，传输走直连——零成本，门还开着**：将来要开给外部，**加一个 adapter 即可**，工具代码不用动。

- **为什么不做 MCP**：
  - 省掉：通信层 / 序列化 / 进程边界 / 生命周期管理
  - 省掉：**状态一致性风险**（进程内共享同一个 `Legion`，不存在"两份实例"）
  - 代价：外部 agent 接入将来要另加适配（**已知且可控**）
- ⚠️ **一个需要维护的约束**：这些能力**不对楼外开放**。一旦松动（比如"顺手开个端口让手机也连"），
  §下方存档里的安全复杂度（token / 审计 / 默认关）会**原样端回来**。

##### ⭐ 组织形态：**一个「工具集」，不是 MCP**（2026-10-14 煊）

> ⭐ **具体怎么设计 tool → [`tool-design.md`](./tool-design.md)**（2026-10-16 立）。
> 本节讲"**为什么是工具集不是 MCP**"；那份讲"**每个 tool 怎么设计**"。

> 煊：「其实**确实不用是 MCP**……完全就是个 **tools 工具集**，
> **agent host 创建智能体的时候把 legion tools 打包注册进去完事**。」
> 「深想一层，legion 提供能力给 agent **压根不用 MCP** ——
> **legion 持有 agent，直接注册他的工具集给 agent 完事了，这是一种 provider 结构**。」

**⇒ 把话说到底：连"形状是 MCP"都不必说。**

```
legion 持有 agent  ⇒  创建时把工具集【注册】进去  ⇒  完事

不是 "legion 开个 server 让 agent 来连"（暴露 + 连接）
而是 "legion 是 provider，agent 是它的下家"（持有 + 注入）
```

**⇒ "不做 MCP 封装"那句的【理由】在这里** —— 不是"封装不划算"，
是**持有关系决定了可以直接注册**（压根不需要连接）。

**为什么这比"开个 server"更对**（煊的判据）：

> 「滥用 mcp 其实也不合适…… **mcp server 毕竟是需要通信的**。」

| | 做 MCP | 做工具集 ⭐ |
|---|---|---|
| "给每个 agent 都能用" | 每个 agent 挂载它（**N 次 + N 条连接**） | **免费** —— 它就在每次 create 的包里 |
| 通信成本 | 有（序列化 / 进程边界 / 生命周期） | **零** |

⇒ **不需要通信的东西，就不该付出通信的代价。**

**⚠️ 契约上的缺口（核实过，是真的）**：`AgentSpec` 现在只有
`workbenches: Vec<WorkbenchMount>`，**没有"平台工具"的位置**（全仓 grep
`platform_tools` / `toolset` 为空）。而 `ToolRef.workbench` 是**必需**的 ⇒
**平台工具天然进不了授权表**（正好自洽：它们无害、不进表，见 D14 §二）。
⇒ 将来 `AgentSpec` 预计多一格 `platform_tools: Vec<ToolDescriptor>`，与 `workbenches` 并列；
**两者在 agent 眼里形状一样**（同一个 `ToolDescriptor`），**只有来源与传输不同**。

##### ⭐ 扩展面收敛：**只有一个扩展点**（2026-10-14 煊）

> 煊：「legion **不需要一堆 mcp server 来扩展能力**，**真正需要扩展的地方是工作台**。」
> 问：第三方想只加能力、不加工作台呢？
> 答：「**没必要了**。第三方要加能力**直接给 agent 个体加 mcp 完事** ——
> 加到我的 legion 干嘛，哈哈，**他又改不了我 legion 的界面**。」

**⇒ 判据：MCP 个数 = 【扩展点】个数，不是【能力】个数。**

| 谁想加能力 | 加到哪 | 走什么 |
|---|---|---|
| **legion 自己** | 往**工具集**里塞工具 | 不新增 server |
| **第三方**（想进 legion 界面） | 挂**工作台** | 真 MCP（**唯一扩展点**） |
| **第三方**（只想给某个 agent 加能力） | 直接给他加 MCP | agent 自己的 MCP（平台管不着，**也不用管**） |

**⭐ 那句「他又改不了我 legion 的界面」是判据，不是吐槽**：

```
工作台 = 进 legion 界面的门 ⇒ 第三方改不了 legion 界面 ⇒ 想进界面只能挂工作台
不进界面（纯能力）        ⇒ 走 agent 自己的 MCP
⇒ 两条路各自归位，互不挤压 —— 「扩展点唯一」的代价是零
```

#### 📎 存档：MCP 路线的调研（最终未采用）

> 结论改了，但这轮调研**留痕**——将来若真要对外开放，从这里起步。

2026 年桌面应用内嵌 MCP 已有多个生产先例（**核实过，非推测**）：

| 产品 | 做法 | 关键设计 |
|---|---|---|
| **Foxglove** | 内嵌 local MCP server | `127.0.0.1:7333/mcp` + **Bearer token**，设置里开关 |
| **Velorn** | Electron 内嵌 MCP | 127.0.0.1 only，**区分 inspect（读）/ mutate（写）** |
| **HopToDesk** | 三种传输 | WebSocket / **stdio `--mcp`** / TCP；token 写 `mcp.json`（0600），退出即删 |
| **MCEC** | 最成熟的安全模型 | **默认全关 + 分层 opt-in + 每命令单独开关 + 审计 + 紧急停止** |

- **Rust 侧官方 SDK `rmcp` 已存在**，配套还有带 RBAC / 审计的生产级框架。
- **共识**：绑定 `127.0.0.1` only · 随机 token 写发现文件（0600）· **默认关**（能力面 = 攻击面）。
- **Tauri 侧现成插件**：`tauri-plugin-mcp` / `tauri-agent-plugin` / `tauri-plugin-connector`。
  ⚠️ 但它们定位是「**把 app 当被自动化的 UI**」（调试/测试工具，`execute_js` 是万能逃生门），
  与我们要的「**把 app 当平台**（策展过的能力面）」**语义相反**。机制可抄，语义要自己定。

#### 领域对象怎么碰框架层能力（如「最小化窗口」）

- **不是**"让工具去拿 `AppHandle`"——那会把 core 焊死在 Tauri 上，丢掉独立可跑。
- **而是** core 定义**端口 trait**，Tauri 层实现它：

```rust
// legion-core（不认识 Tauri）
pub trait WindowPort { fn minimize(&self); }

pub struct Legion { window: Arc<dyn WindowPort>, /* agents / mcp / skills */ }

// legion-webui（Tauri 层实现）
impl WindowPort for TauriWindow {
    fn minimize(&self) { /* get_webview_window("main").minimize() */ }
}
```

**依赖倒置**——跟前端适配层是**同一个手法**，一遍用于「前端脱机」，一遍用于「后端脱壳」：

| | 前端 | 后端 |
|---|---|---|
| 定义接口 | `IpcAdapter` | `WindowPort` |
| 真实现 | `tauri-adapter` | `TauriWindow` |
| 假实现 | `mock-adapter` | 测试假实现 |
| 好处 | 浏览器里能跑 | **core 无 Tauri 依赖，能单跑** |

- **先例印证**：ides 的 `RestartTool` 同样**不「拥有」能力**——它只置位 `agent.restart_after_done` 并发 `RestartRequested` 事件，**真正动手的是宿主**。

#### 落地形态（按「域」切 crate）—— 三 crate（2026-10-14 煊拍板）

```
crates/
├── legion-core/     # 合租房的框架：领域对象 Legion + 平台能力（**无 Tauri 依赖**）
│   ├── platform/    # 平台域：agents / mcp / skills / tools / chats
│   └── agent/       # agent 域：per-agent 私有数据 + 授权表
│
├── legion-ides/     # ⭐ **适配器**：impl AgentHost，内部持有 ides_core::Agent
│                    #    （两边都不认识对方，翻译在这儿）
│
└── legion-webui/    # Tauri 壳 + 前端（启动时内嵌 legion-core）
                    # 将来：legion-cli（headless 宿主，见 D10）
```

**为什么适配器要独立一个 crate**（三个选项里只有一个对）：

| 住哪 | 后果 |
|---|---|
| ❌ `legion-core` 里 | core 就依赖 `ides-core` 了 —— **核心被困在客人身上** |
| ❌ `legion-webui/src-tauri` | 违反 D7 铁律（壳不许有业务逻辑） |
| ✅ **`crates/legion-ides`** | legion-core 不认识 ides-core，**两边都不动** |

- **规矩不变**：能力代码**绝不进 `src-tauri`**（违反 D7 壳归壳）。
  判据：**那份工具代码一旦 `import` 了 tauri，就越线了。**
- **漂亮的副产品**：core 无 Tauri 依赖 → **能 `cargo run` 单跑 / 能 `cargo test`** → **不开窗口就能测平台能力**。
  **这是立项动机（Tauri dogfood / 可测试性）在后端的镜像**——前端有"浏览器快通道（不开 Tauri）"，后端有"core 单跑（不开窗口）"。

#### ⭐ 适配器，不是「让内核实现我们的 trait」（煊问，2026-10-14）

**问题**：legion 的 agent 宿主是个**代理**（包裹 ides-agent），
还是将来让 ides-agent **实现**我们的 trait？

**答：必须是代理（适配器）。理由 = 方向不能反**：

```
❌ 若 ides_core::Agent impl legion_core::AgentHost
     ⇒ ides-core 必须 import legion-core
     ⇒ 方向反了（定死的是 legion-core 依赖 ides-core）
```

```
legion-core      定义 AgentHost（trait）        ← 不认识任何实现
      ↑
legion-ides      适配器：impl AgentHost          ← 认识两边，做翻译
      │           内部持有 ides_core::Agent
      ↓
ides-core        客人的内核                      ← 根本不知道 AgentHost 存在
```

煊的话（把要害说透了）：**「`ides-core` 到时候要怎么抽和重构，
如果还要关心 legion 怎么用，就依赖不对了。」**

⇒ 适配层存在的**唯一理由**就是这个：让内核**永远不需要知道 legion 的存在**。

**⚠️ 概念澄清**：`AgentHost` 是**宿主**（进程内一个）；
`Handle` 才是**实例**（每 agent 一个）。`create()` 从**一个宿主**产出**多个实例**。

##### 给将来适配器的自检判据

> **适配器只做「翻译」，不做「决策」。**

每一行都该是**格式转换**或**生命周期管理**（`ides` 事件 → `AgentEvent`；`Reply` 包装）。
**一旦出现 `if` 判断业务**（"这个工具能不能调"）**就越线了** —— 那是第二处业务逻辑，
将来两边不一致时你**不知道哪边是对的**。

**判据**：适配器里每个 `if`，问一句「这是**格式**问题还是**业务**问题？」

> ⚠️ **实现顺序**：先落 core 的领域对象 + 一两个只读能力，验证"能单跑能测"；
> 写操作（如"创建 agent"）等权限模型定了再说（见 §4）。

### D9 · 不做「知识库」—— 环境已提供的能力，不要自建

- **背景**：平台域原本列了「团队知识库（收藏夹）」，设想是**公共图书角**（agent 可翻、可存笔记）。
- **转折**：拆开看它提供了什么——

| 知识库声称提供 | 这台电脑上已经有的 |
|---|---|
| 存储 | 文件系统 |
| 检索 | **Spotlight**（`mdfind` / `mdls`，实测在 `/usr/bin`） |
| 版本 | **git** |
| 归属（谁写的） | **git 的 author** |

**四样全有。剩下的只有「约定」——而约定不该用代码解决。**

- **选择**：**不做知识库功能**。改为一条**路径约定**：
  - 用户的 `~/Documents` 就是"公共档案馆"（人类用户也是住户，这本就是他的地方）
  - **可读可写**（不必限制太死——这里本来就是大家干活的地方）
  - 通过 **prompt guidance** 告知 agent"把 documents 当落档位置"，不写死、不做成平台能力

- **理由（比"重复造轮子"更硬）**：
  1. **git repo 本身就是最好的图书角**——多写者共享 + 带出处 + 带历史，是被解决了三十年的轮子；
  2. **它已经在用了**：本机 `~/Documents` 里就躺着 `hermes-rs-ides` / `legion` / `tachikoma-wiki` / `ides-distill`（写文档时的工作目录就在里面）；
  3. **平台域不该提供存储，该提供「地图」**。

- **代价 / 边界**：不做功能 = 没有统一入口、没有元数据索引、依赖用户自己的目录习惯。
  若将来真需要结构化检索，**优先用 Spotlight，而不是自建索引**。

> 📌 **这条判据会反复用到**：**环境已经提供的能力，不要自建；提供指针，不提供实现。**
> （与"指针经济 vs 内容经济"同构：做知识库 = 内容，成本随体量涨；告诉 agent「去哪找」= 指针，成本只随条数涨。）

### D10 · 多 agent 形态：进程内多实例 ⭐（地基决策）

- **问题**：legion 怎么创建和管理多个 agent？——这决定 crate 怎么切。

**先看 ides 现状**（读源码核实，非推测）：

| 查了 | 结果 |
|---|---|
| gateway 怎么建 agent | `startup.rs:596` → `build_agent(...)`，**一次建一个** |
| 有没有 agent 注册表 | **没有**（grep 不到任何多 agent 的内存结构） |
| `spawn_manager` 管什么 | **管子进程**（MCP server / terminal / watchdog），**不管 agent** |
| 有没有 agent profile | 没有（grep 到的 "profile" 全是**浏览器** profile） |

→ **ides 是「一个 gateway 进程 = 一个 agent」**；多 agent 被**考虑过但没做**。

- **备选**：
  1. **多进程实例** —— 照 `hermes-agent --profile` / Claude Code 多开
  2. **进程内多实例对象** ← **选定**

- **选定理由**：
  1. **集成度（决定性）**：进程内共享同一个 `Legion` → **状态一致**。
     多进程会有"两份实例"，agent 看到的 agent 列表可能和 UI 显示的不一样——**对频繁读平台状态的一方尤其致命**
  2. **免费**：不用发明跨进程协议、不用管孤儿进程、不用管跨进程事件
  3. **解开耦合**：进程内 → 直连 → **能力不必包 MCP**（见 D8）
  4. **门还开着**：`AgentHost` trait 留好，将来加"远程宿主"是**加一个实现，不是重构**

- **外派需求（将来）**：不用「push 单个 agent 到远程」，而是**部署一个完整的 legion 实例**：

```
legion-cli --headless   →   那台机器上跑起一个 legion
                            （天然自带默认 agent、平台、房间）
```

- **为什么这个形态更合理**：
  - 不需要发明"外派 agent 协议"——**那个远程 legion 是自洽的**
  - 两个 legion 之间是**联邦关系**（平级），不是父子
  - 与 D8 的域模型**同构**：legion = 平台 + agent，这个结构**可以递归**

- **技术路径已被验证**（先例，核实过）：`bili-shadowreplay` 用 **cargo feature flag** 做 GUI/headless 双模式：

| | `gui`（默认） | `headless` |
|---|---|---|
| 运行时 | Tauri | HTTP server，**无桌面依赖** |
| 通信 | Tauri IPC | HTTP REST |
| 事件 | `AppHandle::emit` | 自己的 emitter（**`AppHandle` 被替换**） |
| 构建 | `cargo build --release` | `--no-default-features --features headless` |

→ **同一个 core，两个宿主**——正是 `AgentHost` / `WindowPort` 那套抽象的用武之地。

- **约束**：**读平台状态的一方必须进程内**（⚠️ 2026-10-16 改：原写「管家必须进程内」）—— 谁读这份状态，谁就得在进程内，否则会看到不一致的两份。

#### ⭐ agent 契约（壳已落地，2026-10-14 煊定）

> 煊：**「其实 agent 这个东西进出口没你想得那么多：**
> **1. 实例化 `create`** —— 组装并实例化 agent，需要 `config.toml` + home 路径，
>    然后把属于它的**工作台注册进去**；
> **2. 进出 `agent.run("message")`** —— 拿到返回值，回复完事。
>    它的 agent loop / turn 怎么跑、怎么 tool call、跟工作台怎么交互，**已经在里面了**。」
>
> ⇒ **legion 不关心 agent 内部怎么跑** —— 那是**客人的事**（`ides-core`），legion 只认进出口。

**接口**（`legion-core/src/ports.rs` 的 `AgentHost` —— 就是 D10 说"门还开着"的那个）：

```rust
trait AgentHost {
    type Handle;
    fn create(&self, spec: &AgentSpec) -> Result<Self::Handle, HostError>;           // ① 实例化
    fn run(&self, h: &Handle, msg: &str, sink: &mut dyn AgentEventSink)
        -> Result<Reply, HostError>;                                                  // ② 进出
}
```

**两个不显眼但要紧的约定**：

| | 约定 | 为什么 |
|---|---|---|
| **一** | `run` 的**终态走返回值**，**过程走信号**（`AgentEvent`： delta / tool_call / tool_result） | 流式是硬需求（UI 要一个字一个字出来）；**这不是第三个进出口，是 `run` 的形状**。合 D13：调用自上而下，增量自下而上 |
| **二** | `create` 给的是「**平台已连好的工具面**」，**不是 URL** | 若给它 URL 让它自己连 ⇒ 调用**不过平台** ⇒ **D14 的授权表拦不住** ⇒ 退回"信任 agent 自觉"。给工具面（进程内直连）才拦得住，也正是 D8「不做 MCP 封装」 |

**刻意不做**（「进出口没那么多」）：

- ❌ **没有 `stop` / `destroy`** —— 没有"要停一个 agent"的需求时，加了就是猜（将来加是加方法，不是重构）
- ❌ **不解析 `config.toml`** —— `AgentSpec` 里带的是**路径**，legion 递过去就完事（格式是内核的私事，同 D8「能发现就算胜利」）
- ❌ **不预设并发模型** —— 语义是**阻塞**的（给消息 → 等回复），但**内部怎么不阻塞是实现的事**

**⭐ 为什么没有 `ides-core` 也能定这个壳**：因为定的是**约定**，不是**实现** ——
`AgentHost` 是第四个同款手法（前三个：`IpcAdapter` / `ProfileStore` / 待做的 `WindowPort`）。
**桩实现 + 10 个单测**已经能验形状（`tests/agent_host.rs`），等内核来了**换实现，不动契约**。

⚠️ **但要说清：这个壳定的是「形状」，不是「形态」** ——
D10 选"进程内多实例"的**核心理由**（"共享同一个 `Legion` ⇒ 状态一致"）
**仍然只是推演**，等真内核跑起来才知道。**别把它当已验证的结论。**

### D11 · 工作台 —— 用 MCP Apps 标准，不发明轮子 ⭐⭐

> **重大发现（2026-10-13）**：legion 最复杂的这块（工作台），**MCP 官方已经把标准做完了**。

- **原始设想**（煊）：提供 `legion-workbench-sdk` 开出 MCP，注册配置带 webui url；
  legion 在左侧工作栏显示图标，点击在**最右一栏**弹出"小程序一样"的界面；
  agent 通过 MCP 操作工作台，工作台响应数据变化。

- **发现**：**MCP Apps** —— MCP 的**第一个官方扩展**（`SEP-1865`，`Track: Extensions`），**2026-01-26 发布**。
  - repo：`github.com/modelcontextprotocol/ext-apps`（与主 repo 分开，**入口埋得深**：`specification/2026-01-26/apps.mdx`）
  - blog：`blog.modelcontextprotocol.io/posts/2026-01-26-mcp-apps/`（署名 MCP Core Maintainers，原话 *"first official MCP extension... ready for production"*）
  - 已支持 client：**Claude（web/desktop）、ChatGPT、VS Code Copilot、Goose、Postman、MCPJam**
  - 已上架真应用：**Figma、Asana、Slack、Canva、Box、Hex、monday.com、Amplitude、Clay**

- **为什么国内没见过**（推断）：太新（9 个月）· 埋在与主 repo 分开的 `ext-` 仓库 · **支持者全是海外 client，国内没有 host 去承载** · 中文资料为零。

#### 白嫖对照表：设想 vs 标准（几乎逐条对应）

| 煊的设想 | MCP Apps 标准 |
|---|---|
| sdk 开出 MCP | server 注册 tool + **UI resource** |
| 注册带 webui url | `_meta.ui.resourceUri` → `ui://...` |
| "小程序一样的浏览器" | **sandboxed iframe** |
| agent 操作工作台 | `tools/call`（View 侧 `callTool()`） |
| 工作台响应数据变化 | `ui/notifications/*` + View 主动 `callTool` 刷新 |
| — | **额外白得**：Host Context（主题/语言/尺寸/时区/platform）自动同步 |

#### 精确字段（核实自 spec 原文）

```jsonc
// ① UI resource 声明（MCP resource）
{
  "uri": "ui://legion-workbench/dashboard",       // MUST start with ui://
  "name": "dashboard",
  "mimeType": "text/html;profile=mcp-app",         // MUST 这个值
  // content 走 text 或 blob，MUST 是 valid HTML5
  "_meta": { "ui": {
    "csp": { "connectDomains": [...], "resourceDomains": [...] },
    "prefersBorder": true
  }}
}

// ② tool 关联 UI（UI 由 tool 暴露）
{
  "name": "get_weather",
  "inputSchema": { ... },
  "_meta": { "ui": {
    "resourceUri": "ui://legion-workbench/dashboard",
    "visibility": ["model", "app"]   // ← 权限粒度！默认两者皆可
  }}
}
```

- ⚠️ ``_meta["ui/resourceUri"]``（扁平写法）**已 deprecated**，用 `_meta.ui.resourceUri`
- `visibility`：`"model"` = LLM 可调；`"app"` = UI 可调（**per-server 作用域**，防跨 server 调用）

#### 显示模式：`inline` / `pip` / `fullscreen`

| 模式 | spec 原文 | 说明 |
|---|---|---|
| `inline` | *Default mode, embedded within the host's content flow* | 对话流里 |
| `pip` | *Picture-in-picture, floating overlay* | 浮动小窗（**离"右栏常驻"最近**） |
| `fullscreen` | *View takes over the full screen/window* | 全屏 |

#### ⭐ 角色关系：谁是谁（先认人，再讲活）

**五个角色，三条通道：**

```
┌─────────────────────── legion（Tauri 应用 = 一个进程）───────────────────────┐
│                                                                              │
│  ┌──────────────┐      ┌────────────────────┐      ┌─────────────────────┐  │
│  │  平台域       │      │  Host（逻辑角色）   │      │  webui（容器/壳）    │  │
│  │              │←────→│                    │←────→│                     │  │
│  │ · MCP 管理    │  ③   │ ① 当 MCP client    │  ③   │ · 右栏工作台面板     │  │
│  │   （挂载）    │ 进程内│ ② 发现 ui:// 资源  │ 进程内│   └─ <iframe>       │  │
│  │ · 工具注册表  │      │ ③ 渲染 View        │      │        └─ View      │  │
│  │  （一表两源）  │      │ ④ 喂数据           │      │ · 其余三栏（聊天…）  │  │
│  └──────────────┘      │ ⑤ 宿主环境 + 关卡  │      └─────────────────────┘  │
│                        └────────────────────┘                                │
└──────────────────────────────────────────────────────────────────────────────┘
        ↑ ① MCP 协议（JSON-RPC over HTTP）        ↑ ④ postMessage（JSON-RPC）
        │                                          │
   ┌──────────────┐                          ┌──────────────┐
   │  MCP Server  │                          │     View     │
   │  （别人的）   │                          │ （MCP App）   │
   │ · tools      │                          │ · 用 App SDK │
   │ · ui:// 资源 │                          │ · 跑在 iframe│
   └──────────────┘                          └──────────────┘
```

**三条通道，三种协议：**

| 通道 | 协议 | 谁实现的 |
|---|---|---|
| ① **Host ↔ MCP Server** | MCP（JSON-RPC over HTTP/SSE） | SDK 的 `Client` + `StreamableHTTPClientTransport` |
| ② **Host ↔ View** | MCP Apps 协议（**JSON-RPC over postMessage**） | SDK 的 `AppBridge`（host 侧）↔ `App`（view 侧）**——两边 SDK 都有，不用手搓** |
| ③ **Host ↔ 平台域** | legion 内部（同进程，直接调） | 我们自己的代码 |

> ⚠️ 注意：**② 和 ① 都是 JSON-RPC**，只是传输不同（postMessage vs HTTP）。这正是 SDK 能同时提供 `App` / `AppBridge` 两端的原因。

**关键认识一：host 是「角色」，不是「东西」。**

| | |
|---|---|
| **官方 `basic-host`** | 一个**网页**（8080）+ 沙箱代理（8081）。README 原话：*"a **reference implementation** showing how to build an MCP host"* |
| 它的定位 | **样例，不是运行时依赖**（不用装、不用引） |
| **MCPJam Inspector** | **也是一种 host**（调试工具形态） |
| **legion** | **要当的就是这个角色**，形态是 Tauri 桌面应用 |

同一个 View（如 Excalidraw），**换个 host 就换个样子**：MCPJam 放对话流里、legion 放右栏、Claude 放卡片里。
→ **决定"长在哪"的是 host，不是 View。**

**关键认识二 ⭐：host 不是新域，它跟平台域是「同一件事的两半」。**

| host 的 5 条职责 | 归属 | 现状 |
|---|---|---|
| ① 连 MCP server | **平台域**（MCP 管理） | **D8 已定** |
| ② 发现 `ui://` 资源 | **平台域**（工具注册表，一表两源） | **D8 已定** |
| ③ 渲染 View | 前端（webui） | **新** |
| ④ 喂数据（握手 / tool-input / tool-result） | 前端（webui） | **新** |
| ⑤ 宿主环境 + 关卡（consent） | 前端 + Rust | **新** |

> **一句话：host = 平台域的「MCP 管理」+ 一段前端渲染逻辑。**
> **后端那一半已经有了（D8），前端这一半才是新活。**

**这顺手回答了待定项 #13（工作台图标列表怎么来）：**
> 平台域**挂载一个 MCP server 时**，顺手看它有没有 `ui://` 资源。
> **有 → 左栏登记一个工作台图标。** 不需要单独的"工作台注册表"——
> **它就是 MCP server 的一个属性**（跟"这个 server 提供哪些工具"同级）。

**关键认识三：webui 只是「容器」。**

- **host 的逻辑**（转发协议：握手 / 喂数据）→ **与容器无关**，两种方案下代码几乎一样
- **容器**（`<iframe>` / Tauri 多 webview）→ 只决定**这条通道怎么实现**

所以：**先在最简单的容器（iframe）里把 host 逻辑做通，将来要换容器只换通道、不重写逻辑。**
（跟 `IpcAdapter` / `WindowPort` 是同一个手法。）

#### ⚠️ 多 webview：**已否决**（2026-10-13）

**否决理由（源码核实 + 权衡）：**

| | **iframe** ✅ | 多 webview ❌ |
|---|---|---|
| Host↔View 通信 | **`postMessage` 直连**（同一个 JS 世界，共享 `window`） | **必须经 Rust 中转**（独立 JS 世界；JS 侧 `emitTo(target,…)`，Rust 侧 `emit_to(EventTarget::Webview{label},…)`） |
| 每次喂数据 | **零成本** | 序列化 → 跨 webview → 反序列化 |
| host 逻辑住哪 | **全在前端**（一处） | **一半得搬进 Rust**（两处） |
| 稳定性 | 标准做法 | ⚠️ `add_child` 被 `feature = "unstable"` gate（`window/mod.rs:1224`） |
| 隔离 | sandbox 属性（**同源就废**，实测过） | ✅ 真实隔离（独立 origin/进程） |

> ⭐ **判据（煊定，2026-10-13）：host 在 iframe 里先做通；真不行再考虑多 webview。**
>
> 注意：**"工作台之间不互相通信"与这条无关**——工作台互不通信是对的，两种方案都不需要。
> 但 **host ↔ View 这条是必须的**（握手应答、喂参数、喂结果），它正是多 webview 要付代价的地方。

#### ⭐ legion 要自己做的 10%：**「有观点的 Host」**

**真正的差别不是显示模式，是「谁来拉起它」：**

| | MCP Apps 标准 | legion 工作台 |
|---|---|---|
| **谁触发** | **`tools/call`**（agent 调带 `_meta.ui` 的 tool 才拉起 View） | **用户点左栏图标** |
| **生命周期** | 跟 tool call 绑定（`ui/resource-teardown` 结束） | **常驻**（不依赖对话） |
| **`toolInfo`** | 有（哪个 tool call 拉起的） | **无** |

**缺口分析（逐条核 `MUST`）：**

| 条文 | 要求 | 无 tool call 时 |
|---|---|---|
| `hostContext.toolInfo` | **`toolInfo?:` 可选** | 不传 ✅ 合规 |
| `ui/notifications/tool-input` | **MUST** 发完整参数 | 发 `arguments: {}` ← **唯一要动手处** |
| `ui/notifications/tool-result` | MUST，**tool 执行完才发** | 没有执行 → **不发** ✅ |

> ⭐ **结论：整个缺口 = 一条通知。**"绕过 tool call 直接开工作台"**不用改协议**，
> 只需握手时把 `tool-input` 填成空、然后不发 `tool-result`。**标准自己留的门（`toolInfo?` 可选）刚好够钻过去。**

**而且标准明说**：*"Host 对自己 UI 有最终决定权"* · *"Clients may choose to use it or **roll their own implementation**"*。
→ legion 把 iframe 放右栏常驻，**不违反标准，是 host 的自由度**。

#### 握手时序（spec + **实测对上**）

```
View → Host        ui/initialize  { appCapabilities, availableDisplayModes }
Host → View        McpUiInitializeResult { protocolVersion, hostCapabilities,
                                           hostInfo, hostContext }
View → Host        ui/notifications/initialized
Host → View        ui/notifications/tool-input      (MUST)
Host → View        ui/notifications/tool-result     (tool 执行完)
```

- `ui/initialize` → `initialized` 被 spec 描述为 *"MCP-like handshake"*，**专门取代 MCP-UI 的自定义 iframe-ready 模式**
- View 可用的 MCP 消息子集：`tools/call` · `resources/read` · `notifications/message` · `ping`

#### 安全模型（官方给的三道）

1. **强制 iframe sandboxing**（*Mandatory iframe sandboxing with auditable communication*）
2. **CSP enforcement** —— Host *"MUST NOT allow undeclared domains"*，且 **SHOULD 记录 CSP 配置供安全审查**（Audit Trail）
3. **`ui/message` 的 user consent** —— Host *"MAY request user consent"* ⭐ **这是 prompt injection 的官方防线，legion 应默认开**

> 📌 煊说"用户操作工作台是否回流通知 agent，先不提"——**但那正是最危险的一环**（工作台是第三方代码，能写工作台 = 能给 agent 下指令）。标准刚好给了防线，**直接用**。

#### 意外的架构好消息：legion 走**简单那条**

spec 明确分了两条路：

| Host 类型 | 怎么嵌 |
|---|---|
| **Desktop / Native hosts** | **直接渲染 View 的 iframe**（HTML 来自 `ui://` resource） |
| **Web hosts** | 先嵌 **Sandbox Proxy**（不同 origin）→ `sandbox-proxy-ready` → 内层 iframe |

→ **legion 是 Tauri（desktop host）→ 走"直接渲染"那条，不需要 sandbox-proxy 那层。**
（这也解释了实测里 `ui/initialize` 出现**两次**：MCPJam 是 web host，代理层和内层各握一次手。**此条为观察 + 推断，未逐条验证。**）

- **优雅降级**：不支持 MCP Apps 的 host，tool 自动退化为 text-only —— **所以工作台可以渐进上线**。

#### 落地路径：**iframe**（多 webview 已否决，见上）

| | A. HTML `<iframe>` ✅ **选定** | B. Tauri 多 webview ❌ |
|---|---|---|
| 符合标准 | ✅ 标准就是这么规定的 | 需自己接 |
| 成本 | **零 flag、零 Rust**，快通道可做 | 要开 `unstable` feature（`add_child` 被 gate） |
| 隔离 | 与主界面同渲染进程（**View 走独立源**则隔离成立） | 进程级隔离 |
| Host↔View | **postMessage 直连** | 必须经 Rust 中转 |

#### 实测证据（2026-10-13，非推断）

在 MCPJam Inspector 里跑通官方 **Excalidraw demo**：

| 证据 | 结果 |
|---|---|
| 连接标记 | `Connected to Excalidraw (App)` —— **`(App)` 就是 MCP Apps 标识** |
| 渲染 | 让 LLM "draw a flowchart" → **iframe 内出现蓝框→黄菱形→绿框**（手绘风） |
| 三种模式切换 | 界面上有 `Inline` / `PIP` / `Fullscreen` 按钮，实测可切 |
| iframe 属性（源码级） | `sandbox="allow-forms allow-popups allow-popups-to-escape-sandbox allow-same-origin allow-scripts"`，`src=.../api/apps/mcp-apps/sandbox-proxy?v=...` |
| 真实报文（postMessage 钩子） | `ui/notifications/sandbox-proxy-ready` → `ui/initialize`(id:1) → `size-changed` → `initialized` → `ui/initialize`(id:0) → ...（**共 11 条**） |
| `visibility` 实证 | Excalidraw 的 5 个工具中，`create_view`/`read_me` = `["model","app"]`，`export_to_excalidraw`/`save_checkpoint` = `["app"]`（**UI 专属**） |

#### ⭐ 实测证据（2026-10-14）：**legion 产品代码端到端跑通真 MCP server**

> 上面那次（10-13）是在**别人的 host**（MCPJam）里看。
> 这次是**我们自己的代码**真的连上了 server —— **第一次**。

**server 是哪来的**：官方 `ext-apps` 的 **quickstart**（`get-time`），
监听 `:3001` —— **正好是 fixtures 里写的那个地址**（`http://localhost:3001/mcp`）。

**跑通的链路**（每一步都有日志，见 `probe.html`）：

```
① 连 MCP server（HTTP / streamable）      → ✓ 1 个工具
② tools/list 发现 ui://                   → ui://get-time/mcp-app.html
③ resources/read 读 HTML                  → 238251 字节（**完全内联，不依赖 CDN**）
④ 塞进 iframe + 握手                       → ✓ initialized
⑤ 喂 tool-input / tool-result             → View 显示 "Server Time: ..."
⑥ View 点按钮 → tools/call 往返            → 时间真的更新（2~7ms）
```

**两个实测细节（读源码猜不到）**：

1. **`_meta` 里新旧两种写法都在**：`{"ui":{"resourceUri":...}}` **和** `"ui/resourceUri":...` —— 证实 `getToolUiResourceUri` 的兼容逻辑确实有必要。
2. ⚠️ **`AppBridge` 转发 View 的 `tools/call` 走的是 `client.request()`，不是 `client.callTool()`。**
   （做探针时先截了 `callTool` → **只记到我们自己发的调用**，View 点按钮那次没记上。
   改成截 `request` 才两条路都覆盖。）**将来接管 `oncalltool` 时务必记住这条。**

##### ⭐⭐ 隔离：**已按官方做法补上**（2026-10-14 当天）

D11 那句「View 走独立源则隔离成立」—— 上面那次**没做到**（`srcdoc` 继承宿主源）。
当天补上了，照官方 `examples/basic-host/sandbox.ts` 的**双层 iframe**：

```
Host（父页面，源 A = http://localhost:1420）
  └── 沙箱容器 iframe（源 B = http://[::1]:1420）    ← public/sandbox.html，只做消息中继
        └── View（inner iframe，document.write ⇒ 继承源 B）
              ↑ 不可信内容在这跑，源 B ≠ 源 A ⇒ **够不到宿主 DOM**
```

**⭐ 独立源怎么来的（dev，零配置）**：vite 监听 `[::1]:1420`，
而浏览器认为 `http://localhost:1420` **≠** `http://[::1]:1420`（**同一个 server，两个源**）。

**对照实验（实测，铁证）** —— 同一个自检 HTML（`window.top.document`），两种挂载方式：

| 做法 | View 的源 | 能否偷看宿主 DOM |
|---|---|---|
| **走沙箱容器**（现在） | `http://[::1]:1420` | ✅ **SecurityError（拿不到）** |
| `srcdoc` 直挂（之前） | 继承宿主 | ❌ **能访问宿主 DOM** ← 这确实是危险的 |

**实现要点**（都照官方，不自己发明）：

- 不用自己写中继协议 —— `AppBridge` 内建：`onsandboxready` + **`sendSandboxResourceReady({html})**
- 沙箱容器**自检**：`window.top` 可达 ⇒ **宁可炸掉**（说明沙箱没生效）
- 顺带修了一个隐患：`sandbox.html` 会校验嵌入方 referrer，不是本机 dev server 就拒绝

⬜ **TODO(隔离·生产)**：上面这套**只在 dev 成立**（靠两个别名）。
tauri 环境下没有第二个别名 ⇒ 会**降级回 srcdoc（不隔离）**。
生产要真隔离，得给沙箱一个自己的源（本地端口 / 自定义协议）—— **待设计**。

#### 结论

> **legion 不是发明协议，是做「有观点的 Host」**：把 MCP Apps 从「对话里的产物」提升为「**独立入口的常驻工作台**」。
> **协议白拿、生态兼容（别家工作台直接能跑）**，自己只做 host 侧那 10%。

- **风险**：标准仍年轻（9 个月），且 **desktop host 的"常驻"模式无现成实现可抄**（官方 `basic-host` 是最接近的参考）
- **待定**：工作台图标列表怎么来（从 `resources/list` 枚举 `ui://`？还是给个"工作台注册表"）——见 §4

---

### D12 · 三种 MCP 的关系（工作台 / 平台域 / agent 的 MCP）⭐⭐

> 2026-10-13 会议定。**这段是被讨论最久、也最容易绕晕的地方，先记结论。**

#### 一、一个东西，两个面（不是两类东西）

**MCP App = 带 UI 的 MCP。** 同一个 server，可以有两面：

| | 工具面 | 界面面 |
|---|---|---|
| 谁看 | **agent**（LLM） | **人** |
| 要什么 | 工具名 + 参数 schema | **渲染**（host 把它放进 iframe） |
| 实例 | 今天点亮的 `get-time` | 同上——**同一个东西** |

> ⚠️ **纠正**：曾把"MCP App"和"agent 的 MCP"讲成两类东西，**分了**（煊纠正）。
> 同一个 MCP server，区别只在**带不带界面**；也可以**两面都有**。

> ⭐ **2026-10-14 再推一步**：连"工作台"都**不是一类** —— 它是 `isWorkbench` **标记**。
> **插件（有 UI / 无 UI）一视同仁**；有 UI 且带标记的才按工作台管理（**会话内注册**）；
> 没标记的按**平台能力**提供给 agent。
> ⇒ 详见 **D8「⭐ isWorkbench」**。
>
> ⚠️ 边界（同日再确认）：**"平台能力"指的是【legion 自己的公用能力】，
> 它走「工具集」（provider 结构），压根不是 MCP** —— 见 D8「组织形态：一个工具集」。
> MCP 只出现在**扩展**面（工作台 / agent 自己的 MCP）。

#### 二、判据：**谁在操作它**

| | 谁操作 | 需要界面吗 |
|---|---|---|
| **agent 的 MCP** | agent（LLM） | ❌ 不需要 —— LLM 读工具描述就行 |
| **工作台** | **人也用** | ✅ 必须有 —— 人要看得见、点得动 |

这一个判据解释了：为什么 host 是**平台**的能力 —— 因为「**人**」这个角色属于房东层。

#### 三、⭐ 落点 = **会话**（2026-10-16 煊定）—— 「主理人」退休

> ⚠️ **原「关键收敛：主理人」作废。** 演进：
> 10-13 定主理人（消灭"没 agent"的状态）→ 10-14 v3 松掉第三行（**无主理人工作台**）→
> **10-16 更彻底**：工作台**没有"独立式"** —— 它**永远在某个会话里**；**"无主理人工作台"这一类消失**。

**悬案**：工作台点按钮发消息（`ui/message`）——**发哪去？**

**原解法（已废）**：给每个工作台一个「主理人」（它注册给的那个 agent）。
**废的理由（煊）**：1:1 主理人**本来只是为了解决一个纯 UX 问题** ——
「左栏点工作台时，要打开哪个 agent 会话」。
而 **MCP App 按【会话】路由** —— 会话里打开的那个 App，**天然知道消息该发到哪个会话**。
⇒ **主理人从机制退化成 UX，然后被会话路由吸收。**

```
工作台实例 ──属于──→ 一个会话（= 一个 agent）
```

**照旧一次解决（换个说法，更省）**：

| 悬案 | 现解法 |
|---|---|
| "发哪去？" | → **它所在的会话**（不用指名，结构上就一个） |
| "用户要对准「对的 agent + 对的工作台」" | → **切到那个会话，它的 tab 就在那**（会话 = agent，见 D8） |
| "没 agent 时怎么办？" | → **这个状态不存在**（实例**只在会话里**存在，没会话就没实例） |

**⚠️ 「人用它时不需要 agent 在场」这条性质仍在**（2026-10-13 实测过）：
只是那个 agent 没在说话而已，**不等于**工作台不挂在会话上。

**✅ 仍在的一条**：标准里那句"View 由 agent 发起的 `tools/call` 拉起"是**标准流程**；
**legion 恰恰要绕开它**（D11 #17）—— 用户点图标，host 直接调。

**⚠️ v3 那类稿子作废**（`docs/design/main/v3-workbench-ownerless.html`）：
「无主理人工作台」+「＋ 指定主理人」认领流程，**整条消失**（工作台永远在某个会话里）。

#### 四、~~绑定 1:1~~ → **打开即注册，pin 是纯 UI**（2026-10-16 煊定）

> ⚠️ **原「一个 agent 只绑一个工作台」作废。**

**新规则**：

| | 语义 | 数量 |
|---|---|---|
| **打开** | 会话里开着的 tab ⇒ **持久化注册给这个 agent**（挂载 MCP） | **复数** |
| **关掉** | ⇒ **卸载**（收回工具） | —— |
| **pin** | **纯前端**：隐藏关闭按钮 + 置顶 tab（防误关） | 待确认 |

**被推翻的旧理由，逐条交代**：

| ~~旧理由~~ | 现状 |
|---|---|
| 「工作台重且垂直，一个 agent 打两份工会弱化垂直成长」 | **收回** —— 交给用户自己关（KISS 优先） |
| 「schema 是 context 预算，绑两份 = 双倍占用」 | ⚠️ **这条仍成立，只是从"机制禁止"降级为"用户自律"** —— 记账不拦 |
| 「一个 agent 一个职业，人格才立得住」 | **靠 pin 保住**（pin = 自愿钉住的那一个） |

> ✅ **已定（10-16）**：pin **先复数** —— 以后要改单个，**就是改一个 `pin-limit` 值的事**。
>
> ⚠️ 仍在的纪律：工作台作者要遵守 **§3.7 铁律：用 action enum 路由**（`gitea-mcp` 把 290 个 API
> 装进 7 个 tool）。**重 ≠ schema 爆炸**，取决于怎么设计 —— 这条因为「打开即注册」变得**更要紧**。

#### 五、~~工作台随会话走（砍 tab）~~ → **恢复 tab（像浏览器）**（2026-10-16 反转）

| | ~~10-14 模型~~ | **10-16 模型** |
|---|---|---|
| 右栏 | 当前会话的**那一个** | **会话的工作台栏** —— **可复数 tab**（像浏览器） |
| 打开 | —— | **打开 tab ⇒ 注册**；关掉 ⇒ 卸载 |
| 空会话 | 点入口选工作台 | **blank 欢迎页**（像浏览器新标签页）⇒ 从那里开 |

> ⚠️ **反转说明**：10-14 v2/v3 砍了 `WorkbenchPane` 的 `tabs` 数组，**10-16 恢复**。
> 原因见 §三/§四：工作台是**会话持有的实例**（COM 式），复数本来就是常态。
>
> ⚠️ **「会话」仍是 UI 文案，不是实体**（D8：没有 Session 这一层，一个 profile = 一个 agent =
> 永远同一个会话）。左栏那一列 = **agent 列表**（`AgentList.svelte`），UI 上叫「会话」。

#### 六、⭐ 双向通信：三条去、一条回（语义不同，别混）

> 2026-10-14 实测补全（试验台：真 Host + 桩 server，见 `crates/legion-webui/src/probe/`）。
> 结论写在前面：**这三条不是"三个技巧"，是三种语义** —— 混了就一定有一头是错的。

##### 判据：想传的是「什么」？

| 要传的是什么 | 走哪条 | 方向 | 语义 |
|---|---|---|---|
| **要说的话** | `ui/message` | View → Host | **痕迹** —— 进对话，**会**触发回应 |
| **现在长什么样** | `ui/update-model-context` | View → Host | **快照** —— 覆盖，**不**触发、不打扰 |
| **刚才发生了什么** | **工具面 `tools/call`** | View → Host → server | **拉取** —— 按需查，不主动占地 |
| （Host 反推给 View） | `sendToolInput` / `sendToolResult` / `sendHostContextChange` | Host → View | 喂数据 / 推结果 |
| （另）`notifications/message` | View → Host | 日志 | 给**人 / 运维**（console / file / monitoring）—— **不是给模型** |

两把尺子，选任何一条都不会错：

> **① 这条信息，删掉旧值会不会损失？**
> 不会损失 → **状态**（快照）。会损失 → **事件**（痕迹）。
>
> **② 是我要看，还是它要说？**
> 我要看 → **拉**（工具面）。它要说 → **推**（`ui/message`）。

##### ⭐ 为什么 `update-model-context` 是「覆盖」而不是「队列」—— 一个锚点

**它就是「应用把自己的『空间树』主动推给你」。**

跟用 `Snapshot` 读 macOS 应用**一模一样**：有哪些元素、在哪、能点什么。
**它没有时间维度，也不该有。**

```
Snapshot（我拉）        ┐
                        ├─ 同一个目的：让你知道「应用现在什么样」
update-model-context（它推）┘   区别只在谁主动
```

（选哪条看频率：变得频繁、你总要知道 → 推；偶尔才需要 → 拉。）

**由此得出「窗口」方案的判定**（曾想把最近 2~3 条拼成窗口，**槽位错了**）：

> **你不会想要「三张不同时刻的空间树」。**
> 要看前因后果，看的是**操作日志**（事件序列），不是**快照序列**。

标准原文（两处措辞一致）：

> `Each request **overwrites** the previous context sent by the View.`
> `...will only send the **last update** received.`

→ **不是保守，是唯一说得通的做法。**
（偏离也不破坏互操作 —— View 只知道 `updateModelContext(payload)`，不知道 Host 怎么存。
但没必要偏离；想让 agent 有前因后果，**由 View 自己把 N 步拼成【一个】 payload 报上来**，
槽位仍是 1 条 —— 符合标准，且"该报几步"是工作台自己的领域事。）

##### ⚠️ 别把它类比成 IDES 的 inbox（曾这么类比，错）

| | IDES 感知层 | MCP Apps | 语义 |
|---|---|---|---|
| **累积队列** | **inbox**（`push` 进 Vec / `drain` 返回多条 / 有 `pending_count`） | **`ui/message`** | 痕迹，每条都留 |
| **覆盖快照** | **每轮刷新的那块「感知信息」** | **`ui/update-model-context`** | 快照，只留当前 |

- **有 `pending_count` = 有「积压」概念** → inbox 是队列；而 context **数不出积压**，永远只有一块。
- 触发条件也不同：inbox 等 **idle**（感知层有自主 tick）；context 等**下一次用户消息**，**绝不自触发**。
  （一个是自主神经，一个完全被动。）

**这个区别值钱在哪**：按 inbox 去实现 → 工作台报 10 次状态，上下文里就**留 10 条噪音**，agent 还得自己筛。
标准要的是只剩最后 1 条 → agent 看到的是「**现在**是什么状态」。

##### 实测落点（"摸清管道"的答案）

| 通道 | Host 侧落点 | 实测 |
|---|---|---|
| `ui/message` | `bridge.**onmessage**` | ✅ 落进对话（`role: "user"`） |
| `ui/update-model-context` | `bridge.**onupdatemodelcontext**` | ✅ 覆盖快照、**不进对话** |
| `tools/call` | `bridge.**oncalltool**` | ✅ **不设即通**（SDK 默认转发给 client） |
| ← 反向 | `sendToolInput` / `sendToolResult` | ✅ View 侧收到 `ontoolinput` / `ontoolresult` |

- **只有 `tools/call` 开箱即通**（默认实现存在）；**前两条必须显式接上**。
- ⚠️ **不注册 `onupdatemodelcontext`，View 侧调用会失败**，实测报
  `ProtocolError: Method not found`（**不是静默忽略** —— 协议层把没注册的 method 摘了）。
- 实测证据：连点 3 次上报 → **计数 3、快照只剩第 3 条、对话没多任何东西**
  （`overwrites` 是真的，且"不打扰"成立）。

##### 「工作台点按钮」因此是两件事

- **求帮助**（"帮我把这条视频剪了"）→ **`ui/message`** → 有人回你
- **报状态**（"我把草稿存了"）→ **`ui/update-model-context`** → 不打扰

**⭐ `ui/message` 的 params 里没有任何"发给谁"的字段**（只有 `role` + `content`）：

> 它就说「这条消息给宿主的聊天界面」。**"发给谁"完全是 host 的事** ——
> 所以**目标 = 会话**（⚠️ 2026-10-16 改：原为「主理人」），不需要新协议。
>
> 而且它落在 **`role: "user"`** → **用户看得见它出现在对话里** →
> **看得见 = 可审计 = 一种天然的 consent**。
> （spec 自己也说 Host **MAY request user consent** —— 替别人说话，本来就该问一声。）

#### 七、⭐ 能力边界在「工作台之外」定义（自授防线）

**每个工作台要分成两样东西**（完整推导见 D8「一切皆是工作台」）：

| | 谁定义 |
|---|---|
| **① 它自己**（工具面 + 界面面） | **工作台作者** |
| **② 它被开给谁多少** | ⚠️ **在它之外**（= 物业层，agent 永远碰不到） |

**为什么这条是必须的**：若"开放多少"由工作台自己的逻辑拍，
agent 就能把工具面全开 → 给自己加权限 → **自授**（D8 明令禁止的那条）。

**⇒ 授权表（⚠️ 2026-10-16 一般化）**：
~~每个工作台对它的主理人暴露了哪些工具~~
⇒ **每个工具源，对每个 agent，暴露哪些工具。**

**配套**（D8）：**分配**类（创建 agent / 改门牌 / 装新工作台）**压根不是工具** ——
它是平台 UI 的动作 ⇒ agent 够不到；**运维**类进平台工具集（⚠️ 不按 agent 分档）。

#### 八、纠正记录（免得以后又绕回去）

| 说法 | 判定 |
|---|---|
| "MCP App 属于 legion 自己的 MCP" | ❌ 纠正：可以是**第三方**的（官方 `get-time`、MCPJam 里的 Excalidraw 都不是 legion 的） |
| "至少一个 agent 才能跑" | ❌ **实测否掉**：host 直连就能跑（D11 #17） |
| "MCP App 和 agent 的 MCP 是两类东西" | ❌ 纠正：**一个东西两个面** |
| "公共工作台只有人类能挂" | ✅ **成立**：渲染权在平台，而它直接对着人 |
| "管家是一种特殊的 agent / 需要单独机制" | ⚠️ **决议两次反转**：（10-14）它就是 settings 工作台的主理人 → **（10-16）反过来**：**没有管家角色**，启动默认建一个 agent + 用户自己加 |
| "设置界面是平台的一个特殊界面" | ⚠️ **同上反转**：（10-14）它是 `legion settings 工作台` 的界面面 → **（10-16）反过来**：**它就是平台界面**（全局、没有会话 ⇒ 路由不了 ⇒ 不是工作台） |
| "主理人是必须的机制" | ❌ 纠正（2026-10-16）：**它是 UX** —— 被「MCP App 按会话路由」吸收；工作台**属于打开的会话** |

#### 九、agent 的"手下"：影分身 vs 差遣的 agent（2026-10-16 去「主理人」称谓）

**两个东西，别混：**

| | **子代理（影分身）** | **差遣的 agent** |
|---|---|---|
| 是什么 | agent 的**分身** | **真的智能体列表上的智能体** |
| 寿命 | **一次性** | 长期 |
| 记忆 | ❌ 无（用完即弃） | ✅ **完整记忆体，会积累经验** |
| 工作台 | ❌ 没有 | ✅ **可持有复数**（2026-10-16：打开即注册） |
| 住哪 | 不存在 | **得有房间/profile** |

**煊的类比（2026-10-13）：**

> **agent + 它的工作台 = 部门主管** ｜ **差遣的 agent = 普通员工** ｜ **影分身 = 员工自己多线程干活**

**落到平台模型 —— 一句话：**

> ⭐ **「位置」进住户表，「方式」是内部事务。**
> agent（主管）/ 员工 = **位置**（平台管）；影分身 = **方式**（平台不管）。
> **平台只管谁是住户，不管住户内部怎么并行。**

**用途（重要：别过度设计）：**

> **绝大多数工作，用不着派遣 agent。只有一种情况：开发。**
> 例：**小月 管 gitea / ides**，负责 **assign issue 给其他 agent**。

→ **推断（待确认）**：所以"差遣"的载体可能**不是新机制，就是 issue** ——
它把活写成 issue → 有权限的 agent 认领 → 干完回写。
**与"工作台点按钮走 `ui/message`"同一手法：用已有载体，不发明新协议。**

#### 待定

| # | 待定 | 说明 |
|---|---|---|
| **关面板** | ✅ **已定（2026-10-16）：关掉 tab = 卸载**（收回工具）—— **反转了 10-14 的「倾向常驻」**。理由：打开即注册、关掉即卸载，是"工作台是会话持有的实例"的直接后果 | **已定** |
| **谁能创建 agent** | ~~✅ **已定（2026-10-14）：人类** —— 创建 = 分配房间 = 房东的事。⚠️ **2026-10-16 补充**：**分配类压根不是工具**（平台 UI 动作）⇒ agent 结构上够不到。agent 只能**差遣已有的** + spawn 影分身。启动时**默认创建一个 agent**~~<br>⚠️ **2026-12-07 改**：创建/改/删成了平台工具（`legion_agent_*`）；谁能用 = 装配层给不给 `agent_admin`。护栏：不能删自己 / 不能删总管 / 删除进回收站 | **已定（新口径）** |
| ~~pin 单个/复数~~ | ✅ **已定（10-16）：先复数**（改单值 = 改 `pin-limit` 一个数） | 已定 |
| ~~同一工作台被多 agent 打开~~ | ✅ **已定（10-16）：各一份实例**（不共享连接）—— 理由：可能存在 **agent token** 区分身份 | 已定 |
| ~~「打开」算不算一次授权~~ | ✅ **已定（10-16）：算**。打开 = 走**缺省授权表**；用户可改 ⇒ **持久化「A agent × B 工作台 tool」**；下次打开**沿用** | 已定 |
| ~~关掉 tab 后历史~~ | ✅ **已定（10-16）：软收回**（= `mcp manager` 的 `enable` 开关）—— 当前不注册，历史留着 | 已定 |
| **左栏形态** | 10-16 煊给：上方系统功能入口 / 下方 agent 会话 / 最下账户 + settings；工作台从**会话内 blank 欢迎页**打开 | 待出稿（v6） |
| **派活 = 授权？** | 倾向**否**（能力可借，权限不可转）—— 与 §4 待定 #10「委派不可传递」对齐 | 待确认 |

---

### D13 · 事件驱动（观察者模式）⭐ 已落地（骨架）

> 2026-10-14 煊提出。**当天落地**（`lib/events/`），见文末「现状」。仍是骨架：
> 只有记录 + 派发，没有回放、没有过 Rust。
>
> ⚠️ **2026-10-16 注**：本节下面举的「**无主理人工作台**」例子**已过时**（那一类被取消了）；
> 但**论证本身不变** —— 「N×M 网状下要把策略点收成一处」这条方法论仍然成立。

#### 问题：N×M 的网状，直接调用会烂

legion 有 **多工作台 × 多 agent** 的协作交互 —— 参与方两两之间都可能有关系。
**直接调用**（A 改 B、B 喊 C）在这样的网里会迅速失控，具体症状：

| 症状 | 例子 |
|---|---|
| **每个调用点都要补一遍检查** | 无主理人工作台想说话 → 得判断"有没有 agent 可发" → 没有就 `return` |
| **出错路径散落** | "发不到"怎么办？每个调用方各想一遍（有的弹窗、有的静默、有的崩） |
| **没有统一 hook 点** | 事件流 / 日志**没有一处能看全链路**（今天 `session.logs` 就是这么长出来的：临时、局部） |

**改法：发事件 → 订阅者各自响应。** 那什么该发事件？——

#### ⭐⭐ 主判据：**自上而下用调用，自下而上用信号 / 事件**（煊，来自 Godot）

**按「方向」判，不按「边界」判** —— 因为"域"的边界本身不好定义（得先有域模型），
而**方向是能直接观察的**。

```
自上而下（我知道我要找谁：有引用、有地址）  → 直接调用
自下而上（我不知道谁在听 / 该找谁）        → 信号 / 事件
```

**为什么这是同一件事的两面**：

| | 调用方知道对方是谁吗 | 用什么 |
|---|---|---|
| **调用** | 知道 | 直接调（清晰、可单测、能追栈） |
| **信号** | 不知道 | 事件（解耦、可订阅、单一 hook 点） |

**⇒ 所以"域内直接调，跨域发事件"是它的推论**：
**域的边界，通常就画在「控制流反向」的地方。**
（找不到边界时，问一句："这一步，调用方**知道**被调方是谁吗？"）

##### ⭐ 为什么 legion 必须用：**调用链是反向的**

```
agent  ──注册──→  工作台        1:1（§4）⇒ agent 知道它在哪 ⇒ 向下 ⇒ 直接调用 ✓
工作台 ──ui/message──→ agent    参数里【没有目标字段】⇒ 不知道发给谁 ⇒ 向上 ⇒ 信号 ✓
```

**证据（不只是推理）**：

- `McpUiMessageRequest.params` 只有 `role` + `content` —— **没有任何目标字段**（D12 §6 已记）
- 它的返回类型写着：`// True if the host rejected or **failed to deliver** the message`
  ⇒ **标准自己承认：投递是 host 的责任，而且可能投不出去**

⇒ 工作台**没有能力**指定收件人 ⇒ 只能"往上抛" ⇒ **自下而上的典型特征** ⇒
   **它必须是信号，不能是调用**。这就是"观察者模式在这里是必须的"的硬理由。

##### 微调一处用词：订阅发生在**下一跳**

"host 订阅了 View 的消息"不够准 —— View **只能**跟 host 说话（它是唯一对端），
host 收到消息不是"订阅"来的，是**必经之路**。

真正需要订阅模型的是**下一跳**：host 拿到消息后，
**"谁来处理"是不确定的**（可能有一个 agent、可能没有）。

**无主理人工作台正是这个的极端证明**：事件发生了，**订阅者列表是空的**
⇒ 需要一个统一的地方决定"没人接怎么办"（提示 / 记日志 / 暂存），
而不是散在 N 个调用点各想一遍。

##### 操作判据

**不是"所有调用都变事件"** —— 那样谁都不知道谁在处理什么。
**域内直接调，跨域才发事件**（= 上一条的推论）。

**收益：**
- **"没落点"变成一个策略点** —— 统一决定（提示 / 记日志 / 暂存），而不是散在 N 个调用点
- **一处看全链路** —— 事件都过同一个出口 ⇒ 日志 / 回放 / 调试自然统一
- **加参与方不动老代码** —— 新订阅者自己接上，发布者不知道它存在

**⚠️ 别指望它解决什么**：观察者模式**不解决**错误处理，它只是把"怎么办"从 N 处**挪到 1 处**。
—— 但**挪到一处本身就是收益**（今天那三处别扭，就是因为散着）。
也别指望它更好调试：链路一长，"谁处理了这个事件"反而更难查 ⇒ 所以**得配统一日志（这正是它顺手给的）**。

#### ⭐ 两个佐证（不是我们发明的）

1. **标准本身就是事件驱动的** —— `ui/message` 是 request、`ui/update-model-context` 是 **notification**、
   `notifications/*` 是状态变更。用事件驱动 = **跟标准同构**，不是另起一套。
2. **我们自己的 IDES 已经是** —— `hermes-core/src/agent/event_bus.rs` 的 `NotificationCenter`
   （`push_user_message` / `drain_messages` / `pending_count`）+ 感知层
   `hermes-perception/src/layer.rs`（"黑盒投递，等 idle 驱动"）。
   有先例，不用从零想。

#### 现状：⭐ **总线已落地**（2026-10-14）

```
lib/events/
  events.ts      事件类型定义（单一事实源）+ describe()（纯函数）
  bus.ts         总线（纯逻辑：on / emit / count）← 可 vitest
  bus.test.ts    14 个单测（含策略点两条分支）
  bus.svelte.ts  模块级单例 + $state 日志
  wire.ts        ⭐ 接线板 —— 全应用唯一知道"谁关心什么"的地方
```

- ✅ `App.svelte` **不再直接调各域**，只 `bus.emit(...)`（判据：它发的是"发生了什么"）
- ✅ **一处记全链路**：`onRecord` → 开发面板的「事件日志」（含类型统计）
- ✅ **策略点收敛**：`workbench/say` 的落点判定**只有一处**（有所属会话 → 转 chat/send；
  没有 → 提示，**不静默丢弃**）
- ✅ 单测覆盖：多订阅者 / 退订 / 先记录再派发（订阅者抛错仍留痕）/ 策略点两分支

**刻意没做**（保持简单，需要时再加）：

- ❌ `consumed` 计数协议（谁负责那条链路，谁就把"接不住"的分支也写掉 —— 一处两分支）
- ❌ 中间件 / 优先级 / 异步队列（确定性优先）

**还没做**：

- ⬜ `workbench/context` 的快照要在"下一次请求模型"时附上（还没有真模型请求）
- ⬜ 日志的**回放**（现在只有记录；回放等有真后端事件流再做）
- ⬜ 事件要不要**过 Rust**（跨进程统一日志）—— 等真后端

#### ⚠️ 一个反向提醒

**今天那个具体例子（无主理人工作台不能说话），其实已经解决过了 —— 用的是第三招。**
`model.ts` 里 `owner === null` ⇒ 不渲染「让 X 帮我」按钮 ⇒ **非法状态在数据层就不可表达**。
这既不是"直接调用+检查"，也不是"发事件+策略点"，而是 **让非法状态无法表示**（更便宜、更彻底）。
**能用数据建模堵住的，就别上事件。** 事件层留给**数据表达不了的那部分**：
异步到达、跨参与方、有时间维度的事。

---

### D14 · 权限 = **工具级的授权表** ⭐ 已落地（骨架）

> 2026-10-14 煊提出，当天落地 `legion-core/src/authority.rs`（17 个单测）。

#### 一、管的是「工具」，不是「意图」⭐

> 煊：**「权限其实应该针对 agent 可做的 action …工作台暴露的工具也是每条工具做权限…
>  权限是对 agent 的 tool 做的，而不是意图。」**

跟后台系统的老做法一致：**scope 就是"某个 api 的读写"**。

⚠️ 很多 agent 权限方案去对**意图**建模 —— 煊判断那**方向错了**。
我们的诊断：它们把下面**两层揉在一起**了（见 §三）。

#### 二、⚠️ 只管**工作台**（**位置** + **判据**，两条都要分开看）

| | 工作台 | **非工作台的平台 MCP** | agent 自己的 MCP |
|---|---|---|---|
| 连接谁建的 | **平台**建的（`host.ts` 的 `connectServer`） | **平台**建的（同上） | **agent 内核**自己连 |
| 平台在调用路径上吗 | ✅ **在** → 拦得住 | ✅ **在** → 拦得住 | ❌ **不在** → 想拦也拦不住 |
| **该不该拦** | ✅ 通常在**跨出房间 / 不可逆**的危险区 | ❌ **无害** | — |

**⚠️ 两个判据曾经能合成一句，现在必须拆开**（2026-10-14 补）：

```
【拦得住的】= 位置判据 = 平台建的连接  ⇒ 工作台 + 非工作台的平台 MCP（两者都够得着）
【该拦的】  = 危险判据 = 跨出房间 + 不可逆 ⇒ 只有工作台
```

原本说「授权表限于工作台」，是因为当时"平台建的连接"**恰好就是**工作台。
出现"非工作台的平台 MCP"（见 D8 `isWorkbench`）后两条分叉 ⇒ **判据那条才是准的**：

> ## 授权表限于【**工作台标记**】，不是限于【平台建的连接】。

**为什么非工作台的平台 MCP 不进表（煊，2026-10-14）**：

> 「这种 legion 的能力、但又不算工作台的 MCP，**其实是无害的**。
> 比如**表情包 MCP** —— 只干一件事，让 agent 能在 legion 聊天框里发表情，
> 同时也提供表情包的管理能力。
> **收藏夹**其实也就是 documents 目录的一个 kb 文档管理工具，自动帮 agent 分好类目，
> 类似 obsidian mcp 而已，也无害。
> **只有工作台才是真正需要控制授权的地方。**」

⇒ 它们**像内置工具一样是"平台能力"**，默认给 agent 用，不进授权表。
（合租房隐喻延伸：物业管**公共设施**，管不了你房间里的**私人电器** ——
**不是不想管，是它不在你房间里**。）

**agent 自己的 tools 不在此列** —— 那是他的能力扩展、本地活、他自己带的。

⚠️ **唯一代价**（诚实标出）：他若装了个"危险且不可逆"的 MCP（如能操作生产库），
平台也拦不住 —— 那**不是授权表的事，是「准入」的事**：

| 环节 | 问题 | 归属 |
|---|---|---|
| **准入** | **能不能装**这个 MCP / 挂这个工作台 | **分配档** → 人类（D8 已定） |
| **运行** | 装好之后**每次调用**放不放行 | **授权表** → 只管工作台 |

#### 三、⭐ 两个层次必须分开（我认为这是"别家做得复杂"的根因）

| 层 | 是什么 | 怎么实现 |
|---|---|---|
| **可见性** | 这个 agent 的工具有没有它 | **结构**：**跨房间的压根不在平台工具集里** ⇒ 工具面里没有 ⇒ **不需要检查**（2026-10-16 换判据：从"不是主理人"改成"不跨房间"） |
| **调用策略** | 每次调用放不放行 | **规则**：授权表 |

**天然隔离解决①，授权表只管②** —— 于是要检查的只剩"拿得到的工具里，哪些要拦"。
（揉在一起就必须对"意图"建模 —— **那才是方向错了**。）

#### 四、什么才值得拦：**两条判据**

| 判据 | 意思 | 例 |
|---|---|---|
| **① 跨出房间** | 动作对**外部系统**生效 | 提现、转账、买入、发布 |
| **② 不可逆** | 出了事**收不回来** | 同上 |

**两条都满足才值得拦**：只满足①（查行情、读余额）拦了收益为负；
只满足②（删自己的文件）是他自己的地盘，房东不管。

#### 五、数据模型

```rust
enum ToolPolicy { Allow, Ask, Deny }        // 三态：始终允许 / 审批 / 禁止

struct ToolRef { workbench: String, tool: String }   // ⚠️ workbench 是本质，不是防撞名
                                                     //   （授权表只对工作台生效 ⇒ 不带它就是错的 key）
struct AuthorityTable { grants: Vec<Grant> }         // (agent, ToolRef) → policy
fn decide(table, agent, tool) -> Decision            // 纯函数，缺省 **Deny**
```

**「审批」不是纯配置**，是运行时交互 —— 它需要**停机点**。
落点：D11 那个「关卡 consent」；标准也说 Host **MAY request user consent**。

**`workbench` 的名字就是它的唯一 id**（煊：最 KISS 的防呆）：
同一个名字的工作台**只允许装一个**；将来允第三方侧载时照 profile 的发现原则 ——
**文件夹 = 工作台名 = id**，同一目录不可能有两个同名文件夹 ⇒ **天然隔绝撞名**。

#### 六、⭐ server 自报的 hint **绝不进决策**

MCP 标准的 `ToolAnnotations` 里有 `readOnlyHint` / `destructiveHint`（正对"读写两个 scope"），
**但标准紧接着警告**：

> all properties in ToolAnnotations are **hints**. They are not guaranteed to provide a
> faithful description of tool behavior. Clients should **never** make tool use decisions
> based on ToolAnnotations received from **untrusted servers**.

这**正好撞上我们自己的自授防线**：

| | 谁能定义 |
|---|---|
| 工具**自报**它只读 | 工具（**不可信**） |
| **这个工具允不允许调** | ⚠️ **必须在它之外定**（人类 / 平台） |

⇒ hint 只能用于**给默认值 / 分组展示 / 提示"建议审批"**。
**实现上**：`decide()` 的签名里**根本没有** hint 参数 —— 从类型上杜绝。

**判据（写进代码了）**：**别人的自述只能让事情更谨慎，不能让它更宽松**
（`ToolHints::suggest_default()` **没有任何路径返回 `Allow`**）。

#### 七、⭐⭐ 自授防线 = 整个设计的地基

`AuthorityTable::grant()` 的签名要求一个 `Principal`：**只有 `Principal::Human` 能改表**。

**顺带解决了「委派不可传递」**：

> 若只有人类能改表，agent 之间**根本没有"开权"这个动作** ⇒
> B 拿到的权限**没有任何路径**转给 C。
> 又是「**消灭问题而不是解决问题**」：不是"禁止传递"，是**没有传递这个操作**。

#### 八、它**不是**什么

- ❌ 不是 ACL / 角色 / 权限树 —— legion 只需要一份**清单**（capability list）
- ❌ 不管 agent 自己的 MCP 工具（不在平台的调用路径上）
- ❌ 不认 server 自报的 hint

**为什么可能这么轻**：**大部分隔离靠"看不见"，不靠"检查"** ——
阿呆够不到「查别人记录 / 改配置」这类能力，因为它们**压根不在平台工具集里**（准入线：**不跨房间**），
**没有入口 ⇒ 不需要检查**。轻得多，也**好验得多**（纯数据 + 一次查表）。

#### 九、手验

```bash
cargo run -p legion-core --example authority_demo   # 把授权表摊开看一遍
```

#### 十、⭐⭐ 准入机制修订（2026-10-15 煊）—— 从「人类审批」到「agent 自审」

> 煊：「**工具、技能、MCP、工作台不直接安装**。而是**转发消息给 agent**，
> 让 agent 调用 `skill manager` / `mcp manager` / `mise manager` tool **自己去安装**。
> 加个铁律：**安装的时候一定要审查安全性**，有问题找用户提权确认，没问题自己装。」

**改的是 D14 §二那张表的「准入」格**：

| | 旧 | 新（2026-10-15） |
|---|---|---|
| **准入**（能不能装） | **人类**（D8 分配档） | ⭐ **agent 自审**（平台转消息，它自己装） |
| **运行**（每次调用） | 授权表三态（含 `Ask` 弹窗） | ⭐ **不弹窗**，随他 |

**⚠️ 但没废止 §七** —— 授权表**仍只有 `Principal::Human` 能改**；
变的只是「运行时按不按 `Ask`」，不是「谁能动那张表」。

##### ⭐ 精髓：用户点「安装」= **意图表达**，不是**安全授权**

```
用户点「安装」  →  只是表达【意图】（我想要这个）
agent 执行      →  才是【动作】
```

⇒ **用户的点击不构成安全授权。** 这一下把「不为不懂的用户做安全」**结构性地**解决了：
不是「不给保护」，是**换了保护的负责人**。

| | 旧 | 新 |
|---|---|---|
| 谁判断安全 | ❌ 用户（**没能力**） | ✅ agent（**有能力**，且可留痕） |
| 用户点了意味着 | 「我批准了，出事我负责」 | 「我想要它，**你去办**」 |
| 出事责任 | 落在**没能力判断**的人头上 | 落在**执行并留痕**的人头上 |

##### 安装审查的三步（**按可信度排，不是按步骤**）

> ⚠️ 排序是阿呆补的 —— 因为三步**不是平级的**：

| 步 | 强度 | 为什么 |
|---|---|---|
| **② 检查注入**（读代码 / 看它要什么能力） | **硬** | 代码与能力**可验证**（静态分析） |
| **① 查项目**（仓库 / 作者 / 活跃度） | 中 | 可伪造，但成本高 |
| **③ 查网络舆情**（投诉 / 风险 issue） | **软** | ⚠️ **可操纵**（能刷） ⇒ 只能当**线索** |

**用法**：③ 上的「没问题」**不算数**（可能是刷的）；③ 上的「有问题」**要当真**（攻击者没动机替你刷差评）。

##### ⭐ 信息源分级（阿呆补，同「邮件不可信」同构）

| 信息源 | 可信 | 能当「通过」的依据吗 |
|---|---|---|
| **煊审过的目录** | 可信 | ✅ 可以 |
| 外来 **README / 代码 / npm 描述 / 舆情** | **不可信** | ❌ **只能当输入，不能单独下结论** |

**混了 = 门开着**：读一段第三方自述就放行，跟用户点「允许」没区别 ——
只是把**不懂的人**换成**会被骗的 agent**。

##### ⚠️ 诚实标出：这层挡**误装**，挡不住**诱导装**

**agent 是门神 ⇒ agent 就是靶子。** 而「审查」要求它**读第三方内容** ——
**那些内容和邮件一样是不可信输入 ⇒ 审查动作本身就是攻击面。**

（同 D11：*工作台 UI→agent 是 prompt injection 入口*。）

> ## 门神的强度**不在 agent 聪明，在它拿的名单**。

##### 两条不打扰用户的加固（都不弹窗，跟「随他」不冲突）

| | 干什么 | 为谁 |
|---|---|---|
| **留痕** | 结论 + **依据**（不是「我审过了」，是「凭 X/Y/Z 判为安全」），落**平台日志**不是对话 | 出事**能回溯当时凭什么过的**；煊能抽查 agent 批了什么 |
| **信息源分级** | 上表两列分开对待 | 堵「审了等于没审」 |

##### 分级：默认静默，异常才升级到人

```
默认：agent 自审 ok → 静默装（不打扰）
例外：审出问题 → 升级到人，「后果自负」确认
```

**⚠️ 那个「后果自负」确认的价值是【留痕 + 免责】，不是「用户帮你把关」**（他做不到）。
想清这点，警示文案才不会写成自欺（堆法律术语让用户点「我同意」= 形式，不是保护）。

##### 三个生态（煊）

| 扩什么 | 接哪个生态 |
|---|---|
| **skill** | `npx skills` |
| **MCP** | `mcp hub` |
| **custom tool** | `mise` |

**系统层硬拦不变**（agent 改不了、直接拒、不弹窗）：**不可逆 + 跨房间**。

##### 十一、⭐ 缺省值修订（2026-10-15 煊）—— 从「缺省 Deny」到「缺省全开」

> 煊：「授权表机制**留着没问题**。**默认权限全开**，用户想禁用就禁用哪个动作。
> 又或者到时候由**工作台服务器给 `_meta` 里加个默认授权状态**，做个默认预设，后续用户自己改就行了。」

**改的是 §五的 `decide()` 缺省值**（⚠️ **要动代码**：`authority.rs` line 87 硬编码
`ToolPolicy::Deny` + 17 个单测要跟着改）：

| | 旧 | 新 |
|---|---|---|
| **没表态时**（`grants` 里没有） | **Deny** | **Allow** |
| 用户的姿态 | 逐个**放开** | 逐个**禁掉** |
| 表的作用 | 「**谁能用**」的白名单 | 「**谁被禁**」的黑名单 |

⚠️ **§七（只有人类能改授权表）没变** —— 变的只是缺省值，防线仍在。

##### ⚠️ `_meta` 预设的边界（阿呆补，撞 §六 判据）

「server 给 `_meta` 加默认授权状态」——**这条路径 §六 本来就允许**
（hint「只能用于**给默认值** / 分组展示 / 提示建议审批」）。**但** §六 的判据是：

> **别人的自述只能让事情更谨慎，不能让它更宽松**

⇒ 两个推论：

| 源 | 预设能生效吗 |
|---|---|
| ⭐ **煊审过的目录**里的工作台 | ✅ 可采纳 —— **信任锚在「煊审过」，不在「server 自己说」**（D8 的自然延伸） |
| **野生 MCP** 自报"我默认 Allow" | ❌ **不能采纳** —— 不可信 + 方向是**放宽**（违反 §六） |
| 任何源建议**收紧**（Ask / Deny 高风险工具） | ✅ 可以（方向只会更谨慎） |

**一句话**：预设的**可信度来自「谁审的」，不来自「谁说的」**。

##### ⭐⭐ 连带：默认全开 ⇒ **「装」这个动作 = 授权动作**

这条把今天两个决定**串成一个**：

| | 旧（缺省 Deny） | 新（缺省全开） |
|---|---|---|
| 装了工具能调吗 | **调不动**（没 grant） | ⭐ **能调**（缺省 Allow） |
| ⇒「安装」的性质 | 相对无害 | ⭐ **= 默认获得该工具的全部权限** |
| ⇒「装前必审」的地位 | 「好习惯」 | ⭐ **唯一的安全关口** |

**⇒ 所以 §十的「装前必审」不是卫生习惯，它是新的安全边界本身。**
（配套：**留痕带依据** —— 出事能回溯"当时凭什么放它进来"。）

⚠️ 还有一个**隐式自授**的口子要点出来：
**自授防线**防的是「agent 改表」；但缺省全开下 **agent 装个新工具 = 自动获得它的权限**
（它没改表，效果却等同自授）。**补丁正是「装前必审」+ 留痕** —— 两者必须**同时落地**。

---

### D15 · 叙事化呈现 —— 给「不可见的能力」加一层渲染 ⭐（2026-10-16 立）

**起因**（煊 2026-10-16，看 Mario × workbuddy 聊天记录）：

> workbuddy 让他「高潮」的，不是模型、不是架构 —— 是**他的 AutoCAD 被打开了**。
> 那一瞬间，能力从「参数」变成了「事件」。

**一句话**：**tool call result 是物理 tick，动画卡是渲染。**
游戏引擎每帧算碰撞、算刚体，**但从不让玩家看那些数字** —— 只画精灵。
ides 的问题不是「没有能力」，是**有引擎、没画面**。

#### 十五-0 · 为什么必须做（判据链）

| 判断 | 说明 |
|---|---|
| **用户看不见的东西 = 不存在** | 能力不展示 ⇒ 跟市面 AI 工具没区别。**看得见才能吹，看不见吹不了** |
| **表演 ≠ 编造，顺序不能反** | **先有真肌肉，再表演肌肉**。表演越强期待越高；"打通了"若是演的 ⇒ **反噬比不演更狠** |
| ⭐ **生死线：指得回一次真实 tool call** | 指得回 = **剪辑**（给你看高光，没骗你）；指不回 = **编造**（诈骗）。**每个动画都须锚在真实调用上** |
| **能力可抄，存在不可抄** | 能力是 feature（可比较、可复制 —— 别人装个 MCP 就追平）；**存在是关系**（历史 / 名字 / 声音）。**护城河在用户与它的关系里，不在内核** |
| **在场感来自因果连贯，不来自准确** | 侏罗纪开篇那段纪录片立住，因为**每一环咬住上一环**（琥珀→蚊子→血→DNA→青蛙补链→赖氨酸依赖）。**只要有一环没有原因，在场感立刻塌** |

#### 十五-1 · 五条设计判据

**① 戏 / 脉 —— 频率决定表演的厚度**（原「高频 = 不演」的修正版）

> ⚠️ 曾把**两个轴混成一个**：`戏` 与 `脉`。**戏不能重复**（看第二遍就烦）；**脉必须重复**（重复才叫脉）。
> ⇒ 「高频不演」是错的 —— 高频的东西不演**戏**，它显示为**脉**。
> 「看到第 20 次就烦」的，不是脉 —— 是**戏被演成了脉**。

| 多久一次 | 表演多厚 | 例 |
|---|---|---|
| **一次** | **全表演**（播片 / 仪式） | boot 3s · wizard 七幕 |
| **偶尔**（有分量） | **一瞥**（动画卡闪过） | 写文件 · 跑命令 |
| **高频**（小而强） | **一瞥**，但**要克制** | 读文件 · 搜索 |
| **100+/天** | **不演** | 快捷键 · 开关 |

**判据不是「AI 该不该演」，是「这件事值不值得被看见」。**

**② 体量按【意义】定，不按【数据量】定** ⭐

> 读 2000 字的文件，**不是演 2000 字** —— 抽最后 100 行滚一下完事。
> 它说的是「**我读了东西**」，不是「我读了这些东西」。
> **示意 ≠ 复刻**；而且**复刻反而更假**（谁看得清滚过去的是什么？）—— **示意才让人"看见它在干活"**。

**③ 只看「用户看不见的」** ⚠️（这条推翻了一个直觉）

> ❌ 直觉：有呈现效果的工具 = 好载体。
> ✅ 判据：**用户视线里已经有画面了吗？**
> - `browser tool` → 浏览器**就在屏幕上** ⇒ 已有画面 ⇒ **再加一层是重复**
> - 读文件 / 跑命令 → **对用户什么都没发生** ⇒ 一片空白 ⇒ **加一瞥是从无到有**
>
> **候选池不是"好看的工具"，是「用户看不见的工具」。**
> （文件读写 / 命令行 = **基础能力**，也是**不可见的肌肉**。**不可见 ⇒ 才需要翻译**。）

**④ ⭐ 它是订阅者，不是中间件**（不是纪律，是**结构**）

> **tool 立刻返回，动画自己演，agent 不等它。**
> 动画卡**拿不到 tool 的返回路径** ⇒ 想阻塞也没接口 ⇒ **纯前端、结构上不可能阻塞**。
> 判据：**如果 agent 需要等它 ⇒ 它是中间件 ⇒ 写错了。**
> （同「改授权表不是工具 ⇒ agent 结构上够不到」—— **结构性保证 > 纪律**。）

**⑤ 引擎照旧快，只是多长了一张脸**

> `tool-narrative/v1` 实测这笔账：**真 0.18s、演 2.03s = 11.3 倍**。
> 若 agent 等动画演完 ⇒ **为了好看把引擎拖慢** ⇒ 得不偿失。
> 正确形状 = **两件事并行**：boot 那 3s，**环在转（叙事）、会话在恢复（真活）**；
> wizard 播片同理：`play_introduction` 调完即返回，动画是它「念稿」的外化。
> ⇒ **「ides 干活命令行搞定」不是缺点，那正是引擎该有的样子。**
> 要加的不是「让 agent 慢下来给你看」，是**在它外面加一层渲染**。

#### 十五-2 · 落地现状

- **载体已定稿**：boot screen（`feature/onboarding/v4`）+ 入驻仪式 `wizard`（`feature/onboarding/v3`）—— 见 `docs/design/README.md`
- ⚠️ **工具调用的动画卡**：仅 `tool-narrative/v1` 试验台（`feature/tool-narrative/v1-experiment.html`），**未落地**
- ⚠️ **「哪些动作值得演」的筛选表**：**待做**（煊："到时候我做的时候会好好的筛选"）

---

### D16 · MCP 工具延迟披露（search / call 两个 bridge）⭐ 构想 · **未实现**（2026-11-07 立）

> **issue**：[#230](http://tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion/issues/230)

**起因**（煊 2026-11-06 晚跟元宝-deepseek 聊完，11-07 讲给我）：

> Claude Code / Codex 为什么有 `search-tool` / `call-tool` 两个东西？
> —— 因为 MCP 工具的 schema **不该常驻 context**。

#### 十六-0 · ⚠️ 先澄清：它**不解决缓存**，它解决 **context 占用**

这是**两个完全不同的问题**，混在一起就会误判：

| | 问题 A：attach/detach 破缓存 | 问题 B：schema 常驻 context |
|---|---|---|
| 什么时候发生 | **一次**（HUD 那行变了） | **每轮请求** |
| 成本性质 | 一次性 | 持续 |
| 缓存命中率 100% 时 | 不疼 | ⭐ **照样疼** |
| 谁治它 | `sensing.rs` 按 id 排序（已经在做） | ⭐ **search / call** |

⚠️ **所以「缓存成本我敢承受」成立，但「所以不需要 search/call」不成立** ——
**它们治的不是同一个病。** 这条必须留着，否则将来有人会照着 11-07 的推理误判。

#### 十六-1 · 机制：只发 bridge，schema 靠 search 现取

```
tools array 永远只有（平台工具 + bridge）：
  legion_mcp_search(mcp?, keyword, limit?)   ← 按 server 粗筛，返回一批 schema + description
  legion_mcp_describe(name)                  ← 可选，只取单个（见 §十六-2 的分歧）
  legion_mcp_call(tool, arguments)           ← 代理执行

MCP 工具本身不进 tools array。
```

流程：

```
deferred（agent 只知道「我挂了 gitea，3 个工具」）   ← MCP HUD，已落地
  │ legion_mcp_search(mcp="gitea", keyword="pr")
  ▼
一批 schema + description 进**对话历史**（tool result）
  │ legion_mcp_call("gitea__create_pr", {...})
  ▼
真执行（走跟直接调用一模一样的路径）
```

#### 十六-2 · ⭐ 为什么是「粗筛一批」，不是「search → describe 两步」

**因为我们已经有了 MCP HUD。**

`crates/legion-core/src/sensing.rs:241` 的 `McpInventorySource`，实测进 system prompt
（`crates/legion-ides/tests/hud_mcp.rs` 主验收）：

```
mcp: stopwatch (ready, 3 tools), github (failed: connection refused)
```

⇒ agent **本来就知道**自己挂了哪些 server、每个有几个工具。
`search(mcp="gitea", keyword="pr")` 直接按 server 圈定范围，**一次拿到一批 schema 就够**，
不需要 Hermes 那种 `search` → `describe` 两步（那是它没有 server 级索引的补偿）。

⚠️ **反过来看一个漂亮的巧合**：HUD **只给数量、不给工具名字**。
如果 HUD 把 27 个工具名都列出来，HUD 自己就要烧几百 token；
现在零成本地撑起了「按 server 搜」。 ⇒ **HUD 的现状恰好是这套方案的前提。**

⚠️ 但注意：**HUD 给的是「这个 agent 有哪些 server」**，不是「那个 server 有哪些工具」。
后者要 `search` 才知道 —— 这正是 `legion_mcp_search` 要干的事。

#### 十六-3 · 三条支撑它的判据（各自有外部实例）

| 判据 | 为什么成立 | 外部实例 |
|---|---|---|
| **MCP 工具频率 < 平台工具** | 最高频的是 read / write / bash | Hermes 原文：只有 MCP 和插件工具可延期，**核心工具永远直连** |
| **search 一次就够** | schema 进了对话历史，后续直接 `call` | Foundry：`tool_search` 返回匹配工具带 schema |
| **不需要热拔插** | tools array 永远不变 ⇒ 归属变只影响「目录」 | Foundry：「catalog 随时更新，**不需要重连**」 |

⚠️ 第三条有一个**残余态**要留：工具被移除 / server 挂了 ⇒ `call` 会失败。
错误从**编译时**（模型看不到）变成**运行时**（调用才发现不存在）——
体验是前者好，但需要「调用后报错要清楚」这个兜底。

#### 十六-4 · 为什么 `legion_mcp_call` **必须**走真实调用路径 ⭐

> Hermes 原文：`tool_call` unwraps the bridge and dispatches the underlying tool
> **exactly as if the model had called it directly**. Pre-tool-call hooks, guardrails,
> approval prompts, and post-tool-call hooks all run against the **real tool name**.

⇒ **hook / 授权 / 审计 / 叙事化呈现，全部打真名**，不打 `legion_mcp_call`。

否则：授权表管不住它（它看到的名字是 `legion_mcp_call`）、审计记录全是同一个名字、
权限模型整个失效。**这是本方案唯一的「不这么写就出事」的点。**

#### 十六-5 · ⚠️ 一个必须记着的技术债：**没有 constrained decoding**

Anthropic 的 `defer_loading` 里，expand 之后 schema **真的进 tools 定义**
⇒ 模型生成参数时有 **constrained decoding 兜底**。

我们的客户端版：schema 只在**对话历史里当文本** ⇒ 生成 `arguments` 时**没有结构约束**，
可能生成不合 schema 的参数。

Foundry 是同一个形状（所以实践证明够用），但这确实是性能差，**不是零成本。**

#### 十六-6 · 什么时候才该启用（判据，别靠感觉）

| 判据来源 | 阈值 |
|---|---|
| Hermes（**推荐抄这个**） | 可延期 schema ≥ 模型 context 的 **10%** 才激活，否则 pass-through |
| Foundry | 工具数 **> 10–15** |

**现状（2026-11-07）**：平台工具 ~10 个 + MCP 0~3 个 ⇒ **远没到线，现在上是负优化**。

**但**：magpie 一家就 27 个（实测），用户装两个 server 就过线。

⇒ 建议做成 `DeferralPolicy::Auto`（默认）+ `Force` + `Off`，
**Auto 不够线就退化成直接暴露**，不需要用户配置。

#### 十六-7 · ⚠️ 对外部事实的核实记录（别把「我查到的」和「我以为的」混一起）

| 说法 | 核实结果 |
|---|---|
| Claude Code 有 `defer_loading` | ✅ 真的，默认开启。50+ 工具 ~77K → ~8.7K tokens，Opus 4 准确率 49%→74% |
| 「不塞进 request」 | ❌ **是「不塞进 context」** —— 请求里 tools 数组**还是全量发** |
| 「有 call_tool 代理层」 | ❌ **Anthropic 没有**。两步：search → 正常调用。代理式是 **Foundry / Hermes** 的做法 |
| 「不影响缓存」 | ✅ **对**，而且**修正了我 2026-11-02 的结论**（当时「改 tools 数组必破缓存」是对的，`defer_loading` 之后不成立） |
| Codex 也是这套 | ✅ 两个版本都有：hosted `defer_loading`（GPT-5.4+）+ 客户端 BM25 版（`bm25` crate） |

⚠️ **Codex 踩过的坑值得记**：BM25 有时**连精确名字都搜不到**（GitHub #21503），
修法是**精确名匹配结果前置，再去重截断**。

#### 十六-8 · 落地成本（为什么可以「随时上」）

**不破坏现有架构**：MCP manager 不动，`McpRegistry` 不动，`attach`/`detach` 留着。

```
ToolDeps 加一个字段：deferral_policy
legion_toolset() 激活时改一段：不装 MCP 工具，改装 bridge
```

⇒ `ToolDeps` 刚在 #228 做好（加能力 = 加字段，**不改函数签名**），**调用点一行不用改**。
**这就是 #222 那一步要解决的病**，这个方案正好验证了它。


---

### D17 · agent 之间**共用一个数据层**，不靠隔离区分 ⭐（2026-12-03 立）

**一句话**：`todo_item` 表只有一张，所有 agent 读写同一张。谁的东西靠
`created_by` 这个**字段**认，不靠**另一张表 / 另一个库 / 另一套连接**认。

#### 十七-1 · 为什么不隔离

隔离（一人一个库 / 一人一张表 / 一人一套权限）看着更「安全」，但它要付的钱
是**权限系统**：谁能看谁、谁能改谁、谁能派活给谁、这些规则在哪儿设、
设完在哪儿看 —— 那至少是一个 **redmine 级别**的授权模型，还得给调度台开一个
「去哪儿设这些权限」的界面。**注意力就全回到那上面去了，todo 本身没人做了。**

煊 2026-12-03 的原话是：「大家其实都在一个数据层操作，只是视图查询层面问题。」
⇒ 隔离是**不必要**的复杂度，不是「更对的复杂度」。

#### 十七-2 · 那区分靠什么（两条，都在结构上）

| 机制 | 落在哪 | 干什么 |
|---|---|---|
| **scope 指定** | `LegionScope`（`agent_id` + db） | 每个 agent 装配自己的工具集，**身份只在装配点拿一次**，不从参数收 |
| **回显实体 id** | 工具返回里的 `changed`（含 `from` / `to`） | agent 看到「这个 id 刚才不是你的」就知道了，不用靠权限报错 |

⭐ 判据：**能靠回显说清的事，不要靠拦下来拦。** 拦只能告诉对方「不行」，
回显能告诉他「现在是啥」—— 后者才是它能继续干活的信息。

#### 十七-3 · 软闸：只挡一件事

这个仓库不建权限系统，**只挡一件真会丢数据的事**：

> **A 不能把 B 的活从表里抹掉。**

判据就一个纯函数（`legion_core::domain::todo::may_delete`），
人 / agent 两个入口都调它：

| `actor` | `created_by` | 能不能删 |
|---|---|---|
| `user` | 任何 | ✅ 人是全权的 |
| `agent:a` | `agent:a` | ✅ 自己建的 |
| `agent:a` | `agent:b` | ❌ |
| `agent:a` | `user` | ❌ 用户记的 |

配套的两件事（一起做才立得住）：

1. **删条目改成软删**（状态置 `cancelled`）—— 之前 `delete_list` 能救、
   `delete_group` 不丢数据、只有 `delete_item` 是 `DELETE FROM` 一去不返，
   三种「删」两种可救，用户看不出来。
2. **被拒要能说出来**：返回 `DeleteOutcome`（三态：`deleted` / `notFound` /
   `notOwner{createdBy}`），不是 `bool`。`false` 会把「没有这条」和「不是你的」
   合成一个读数，agent 只知道失败了，永远不知道撞了墙。

#### 十七-4 · 两条旁路已经收掉（2026-12-03 阶段二）

第一阶段的软闸只管了 `delete` 一条路。**实测证明旁边还敞着两条**（一次性探针，
四条用例：对照组 `delete` 被拒 ✅，另外三条全绿 —— 也就是全都能绕过去）：

| 旁路 | 当时能做到什么 |
|---|---|
| `update { status: cancelled }` | 删不掉别人的，但能把别人的**收起** —— 界面上和删掉一模一样 |
| `update { assignee: 自己 }` | 不经过 `claim` 就把别人的活接管到自己名下 |

两条同一个病灶：**一个动作开了两道门**。收掉的办法不是加权限，
是**把门改成一道**：

| 动作 | 唯一入口 | `update` 怎么处理 |
|---|---|---|
| 收起（状态置 `cancelled`） | `legion_todo_delete` | schema 枚举里不再有 `cancelled`；判据 `may_update_as` 再拦一道 |
| 认领（把自己设成 `assignee`） | `legion_todo_claim` | 拒绝，并**指明该走哪个工具** |

⚠️ 判据不是「agent 能不能改这条」（那不是本仓库的事），而是
**「这个动作该不该从这条路进来」**。闸和菜单两处都要：只装闸的话
agent 会一直试一个永远不行的值，只改菜单的话它换个工具名照样能绕。

⚠️ **只挡「改成自己」，不挡派活**：`assignee: 别人` / `assignee: user`（退回给用户）
都是正常派活，放行 —— 闸画宽了，agent 就连活都交不出去。

#### 十七-4.1 · ⚠️ 还挡不住什么（写在明面上，不假称全称）

| 绕过方式 | 真实后果 |
|---|---|
| `legion_todo_update` 改别人条目的**其它字段**（内容 / 置 `done` / 截止 / 标签） | **仍开放**。这是「改内容」不是「抹掉」，数据都在、能改回去 |
| `legion_todo_claim` 抢别人已认领的活 | **仍开放**（煊定：不限制认领，靠态势）。`changed.from` 会回显原主人，领错改回去 |
| 传呼中心把同一件事派给别的 agent | 不是绕过，是正当流程 |
| **todo 通知不计入 hop 链** | 被叫醒的 agent 再派活，链深度**重置** —— 防回声震荡的 hop 硬门在这条路上不成立（见十七-8 末节） |

⇒ **判据是一次如实的分界，不是全称保证**：丢数据的那条路赌了，
「抢错活」和「改错内容」那两条不赌，靠回显和可逆兑。

#### 十七-5 · 四阶段路线（后续判据都从这里长）

煊 2026-12-03 定的，**一个阶段一个 PR，做完先讨论再开下一个**：

| 阶段 | 干什么 | 产出 |
|---|---|---|
| 一 | 软闸 + 三条原则写进文档 | ✅ #1352：本条 D17 + `may_delete` + item 改软删 + `legion_todo_delete` 接执行体 |
| 二 | 收掉 `update` 旁边的两条旁路（**工具数保 9，一条不减**） | ✅ #1353：`may_update_as` + `update_item_as` + update 的 schema 收口（十七-4） |
| 三 | 正式接入（剩下 8 条接执行体，豁免清零） | ✅ #1354：9 条全接（十七-6），todo 模块上线 |
| 四 | 优化：用传呼中心做通知（v9 的终点就是 todo） | ✅ `user@legion.local` 保留地址 + 派活通知（十七-8） |

⚠️ **阶段二原本写的是「减条数」，2026-12-03 推演后改成了「保 9 条」**：
逐条核了那 9 条各自的依据（`my` 的身份注入 / `status` 不受 limit 截 / `groups` 的
空列表入口 / `claim` 的「唯一必须注入身份的写操作」），**一条也砍不得**——
它们守的是判据不是噪音。真正需要修的是一条别的东西：`update` 旁边那两条旁路。
推演的完整账（含被收回的三条判断）跟阶段二的 PR 放在一起。

⚠️ **阶段二不是「阶段一没做完的活」**：阶段一故意只接 `delete` 一条 ——
它是软闸唯一可验证的入口。其余 8 条当时在 `crates/legion-ides/tests/toolset_coverage.rs` 里是
**明账豁免**（`DEFERRED_COUNT` 钉着数字），不是漏了。**阶段三把那笔账结清了**。

> 实现层细节（谁调 `may_delete`、工具怎么绑 scope、soft-delete 怎么存）看
> `crates/legion-core/src/domain/todo.rs` 和 `crates/legion-ides/src/todo_tool/`
> 的模块注释 —— 那些跟着代码走，写在这里必漂。

#### 十七-6 · 阶段三：9 条全接上（2026-12-03）

##### 接之前先确认「接得上」

9 条工具要的仓储能力逐条核过，**没有一条要新写业务逻辑**：

| 工具 | 靠什么 | 缺不缺 |
|---|---|---|
| `list` / `my` | `query_items` + `stats` / `stats_for` | ✅ |
| `status` / `groups` | `stats` / `stats_for` / `tree` | ✅ |
| `add` / `update` / `note` | `create_item` / `update_item_as` | ✅ |
| `claim` | `update_item`（**故意不走 `_as`**：它就是那个「唯一入口」本身） | ✅ |
| `delete` | `delete_item` + `may_delete` | ✅ |

新补的两处**都在 core**，工具层不造第二份：

- `todo::stats_for(db, assignee)` —— 按归属者的分状态计数（`my` 的 `doneByMe`、`status` 的 `mine`）
- `domain::todo::diff_items(before, after)` —— 信封第三格 `changed` 的差分，五个写工具共用

##### 返回值：全部改成统一信封（含 `delete`）

按 `docs/tool-design.md` §0.5.4：根字段 + `status`（态势）+ `changed`（变化）。
阶段一/二的 `delete` 返回的是 `{ok, kind, message}` —— **少了 `status` 和 `changed`**。
趁 agent 还没真调过它（`created_by` 里 agent 0 条）一起正过来：

| 场景 | 根 | `changed` |
|---|---|---|
| 成功收起 | `deleted: true` | `[{field:"status", from:"<原状态>", to:"cancelled"}]` |
| 不是你的 | `error: todo_not_owner` + `createdBy` | `[]` |
| 没有这条 | `error: todo_not_found` | `[]` |

⚠️ **失败也用同一个信封**（`error` / `message` / `hint` / `status` / `changed`）：
`error` 给机器分支、`message` 给人转述、`hint` 给 agent 自救 —— 它没有眼睛。
只有内部错误（库挂了、参数不是 JSON）才 `Err`。

##### 豁免机制**整个删掉**，不是改成 0

`DEFERRED_PREFIX` / `DEFERRED_COUNT` 从 `toolset_coverage.rs` 里删干净，
`every_declared_tool_has_an_executor` 一条都不放行。
另外加了一条 `all_nine_todo_tools_are_wired` 点名校验 9 个名字 ——
否则将来有人**删声明**而不是实现它，上面那条照样绿，而 agent 静默少一个能力。

##### 顺带修的三处不一致

| 修了什么 | 原来是什么样 |
|---|---|
| `groups` 的 desc 说「`list` 的条目只有 `listName` 没有 id」 | **假的**：`TodoItem.listId` 一直在序列化。它真正不可替代的是「**空列表**只有这里看得见」 |
| `example/list_toolset.rs` 的 `full_scope` **没有 db** | 比 `tests/toolset_coverage.rs` 少装 12 条（`send_msg`/`inbox`/todo 9 条 + …），却因两边各有一份豁免蒙着而看不出来 |
| `update.content` 传空串 | 业务层照收 ⇒ 界面上一条看不见的空白行。`add` 拒了空标题，`update` 从后门放进来一个 |

##### 一个真 bug：`stats_for` 的算子优先级

归属过滤原来是 `WHERE {VISIBLE} AND assignee = ?`，而 `VISIBLE` 自己是
`A OR B` 的形状 ⇒ **`AND` 只跟 B 结合**，`A`（孤儿条目）那一支把归属过滤
整个短路掉。测试量出「我名下 2 条」而实际只有 1 条。

⚠️ 只有**孤儿条目**（`list_id IS NULL`）打得出这个 bug —— 连着列表的走 B 支，
短路不了。所以钉它的那条测试样本里必须有孤儿条目（`stats_for_filters_by_assignee_even_for_orphan_items`）。

#### 十七-7 · 阶段三之后发现的真缺口：agent 改了，用户看不见（2026-12-03）

##### 缺口是什么（不是「还没做」，是「说了没做」）

`todo_cmds.rs` 里那句注释写着：

> `by = User` 的理由：这个文件是 Tauri command，调用方只有人类界面。
> **agent 走的是另一条路（tool 执行体），那边会标记 `By::Agent`**。

**那句话不成立。** 实测三处：

| 查的 | 结果 |
|---|---|
| `todo_changed` 全仓调用点 | **1 个**：`todo_cmds.rs` 的 `notify_after`，写死 `By::User` |
| `legion-ides` 依赖 tauri | **没有**（`Cargo.toml` 查无此项）⇒ 结构上拿不到 `AppHandle` |
| 9 条写工具成功后发不发事件 | **不发** |

后果就是 `change_events.rs` 自己写的那句：「agent 通过 tool 加了一条待办，
用户正开着 todo 面板 ⇒ **他看不见**」。

##### ⚠️ 为什么它不会自己好（这一条最要紧）

`TodoPanel` 只在 `onMount` 里刷一次，**没有** `visibilitychange`、**没有** `focus` 钩子，
`refresh()` 也没节流 ⇒ **面板一旦挂上就静止了**。

于是刷新时机被切成三份，只有两种通：

| 谁动的手 | 面板会刷吗 | 靠什么 |
|---|---|---|
| 用户在界面上点 | ✅ 立刻 | `notify_after` → `domain:changed(todo, User)` → `refresh()` |
| agent 写的，**用户切走再切回** | ✅ 会 | `{#if platformModule}` 是条件渲染 ⇒ 组件重建 ⇒ `onMount` 又跑一次 |
| agent 写的，**用户一直待在面板上** | ❌ **永远不刷** | 没有事件、也没有重建 |

第三行是最坏的一种：界面**完全正常、就是少一条**，没报错、没加载态、没有任何迹象。

> `App.svelte` 里那段注释其实已经预言了：「todo 之所以没暴露出来，是因为
> `TodoPanel` 自己在 `onMount` 里刷了一次，而且**用户很少「开着面板、同时 agent 在改」**」。
> todo 正式上线之后，那句「很少」正好变成最常见的用法。

##### 补法：借 `legion_show` 那条现成的链，不发明新机制

`DocPresenter` 把「真让用户看见」收窄成一个 trait，由壳实现（它手上有 `AppHandle`）。
todo 照抄同一个形状：

```
TauriTodoNotifier（壳，持 AppHandle）
  → impl TodoNotifier（trait 在 legion-ides）
  → ToolDeps.todo_notify
  → TodoCtx.notifier（9 条共用一份）
  → 5 条写工具成功后 ctx.notify_changed()
  → change_events::todo_changed(app, ChangedBy::Agent)
  → 前端 DOMAIN_HANDLERS.todo → todoStore.refresh()（这条链 2026-11-17 就修好了）
```

| 决定 | 理由 |
|---|---|
| 通知口是 `Option`，`None` 合法 | 无头环境（测试 / 命令行 / 探针）**本来就没有界面**。`None` 不是配错 |
| **不返回 `Result`** | 通知是**副作用**：数据已在库里，agent 拿到「通知失败」也做不了什么，只会学会一个**错的**结论（「我的操作失败了」）。对比 `DocPresenter` —— 那里「告诉界面」**就是目的本身** |
| 只在**真写成功**之后叫 | 失败 / 被拒 / 幂等（`claim` 已经是你在做，`changed: []`）都不叫 —— 叫了就是让用户以为改动发生了 |
| 一次写只叫一次 | 前端是全量刷新；叫两次说明有两条路径都在发，那是将来漂移的起点 |

##### 接线断言：单测全绿也没用

`write.rs` 里那批单测只能证明「工具自己会通知」。生产装配是
`AgentHost.with_todo_notifier` → `AssembleOpts` → `ToolDeps` → `legion_toolset`
→ `TodoCtx.with_notifier` —— **中间漏任何一行，那批单测照样全绿**。

⇒ `tests/todo_notify_wire.rs` 让**真 agent 循环**去调 `legion_todo_add`，
另有一条反面对照（不接通知口时**照旧写库成功**，只是没人被通知 —— 无头环境不该发界面事件）。

负向验证四个注入，实测两个方向都真红：

| 注入 | 红的 |
|---|---|
| 接线断在 `legion_toolset` | **只有** e2e 那条红；lib 424 条全绿 —— 这正是「单测全绿 ≠ 接线对」 |
| 接线断在 `assembly` | 同上 |
| 闸太松（`delete` 一进门就通知） | 2 条（`failed_refused_and_noop_writes_never_notify` + `every_write_tool_notifies_exactly_once_on_success`） |
| 闸太紧（`note` 漏发） | 1 条（`every_write_tool_notifies_exactly_once_on_success`） |

##### 边界（写清楚，不假称全称）

- ✅ 已通：agent 写 → 前端收事件 → 面板数据换新，且 `selection` / `openedId` 这些**界面状态不动**
  （抽屉开着时是就地更新，不是关掉重开）。
- ❌ **未验**：真 Tauri 窗口里的人肉一眼（本地只验到「事件发出来了 + 前端 handler 已登记」）。
- ❌ 不在这一单：**通知里带 `itemId` 做增量更新**（故意全量刷新，见 `change-wire.ts` 的判据）。
- ❌ 不在这一单：阶段四（传呼中心派活）—— 这里只解决「A 改了、A 的用户看得见」。
  ➡️ **已由十七-8 补上**（2026-12-04）：跨会话那一半。

#### 十七-8 · 阶段四：派活通知走传呼中心（2026-12-04）

煊拍的四条：

> 1. `user@legion.local` 真的要有这个地址，这个 inbox 相当于**用户通知中心的数据源**，将来可以用来做通知中心功能
> 2. 信件只投标题（标题含事件语义，比如 `[变更]`，**一个变更就够了，不用划分各种语义**）、摘要；notes 正文不需要 —— 这玩意儿就是纯通知，让 agent 自己去查 todo 正文，**渐进式披露**
> 3. 如果 assign 给了 agent 但 todo 数据变了（notes 增加 / 截止日期变了 / assign 改了），也要投一条通知说「todo 有变化」，正文写什么变了
> 4. **todo 数据变化只针对 assignee 和 author 投递通知**

##### 它补的是哪一半

`#1355`（十七-7）解决的是「A 改了、**A 的用户**看得见」—— 那靠的是一条 Tauri 事件，**只在窗内有效**。

阶段四补的是另一半：**A 把活派给了 B，B 得知道**。而 B 可能根本不在会话里 ——
前端事件对它是空气，只有传呼中心的信会把它叫醒。

| | `TodoNotifier`（十七-7） | 传呼中心（本节） |
|---|---|---|
| 通知谁 | 开着的界面 | 具体的人（别的 agent / 用户本人） |
| 靠什么 | Tauri 事件 | 一封信（`post()`） |
| agent 不在会话里 | 收不到 | **会收到** |

##### 判据一：`user@legion.local` 是保留地址，不是 agent

`user` 跟 `postmaster` 一个地位：**语法上合法的本机地址，但背后没有人格** ——
没有 profile 目录、没有 runtime、泵投不到它。

⇒ **「送达」对两种收件人是两件事**：

| 收件人 | 送达 = 什么 | 靠谁 |
|---|---|---|
| `agent:x` | 塞进她的轮次 | 泵（`who_has_mail` → `submit` → `mark_delivered`） |
| `user` | **落进库**（通知中心查得到就是送达） | `post()` 落库那一刻就是终态 |

⚠️ 三处必须一起改，少一处就成黑洞 —— 而它的症状**不是报错**：

| 不改 | 症状 |
|---|---|
| `Address::is_human()` | 下游各自写 `== "user"` 字符串比较，第二份真相 |
| `check_local_roster` 不放行 | 发信当场被拒（`NotInRoster`）—— 这条还算好的，至少响 |
| `post()` 不写终态 | 泵把 `user` 当 agent 去投 ⇒ `Err("没有这个 agent：user")` ⇒ **每 60 秒失败一次，永远**。日志里看起来只像一封投递失败的信 |

##### 判据二：该通知谁（core 纯函数，跟 `may_update_as` 同一位置）

```text
收件人 = { after.assignee, after.created_by }
        − { actor }                 ← 自己改的不用通知自己
        ∩ { "user", "agent:*" }       ← 只认这两种身份编码
```

用 `after` 不用 `before`：派活走了之后，**新主人**要知道。

| 场景 | 收件人 |
|---|---|
| user 建、派给 `agent:adai` | `{agent:adai}` |
| adai 把自己的活转给 t1（author=user） | `{agent:t1, user}` |
| adai 改自己名的活 | `{}`（不发） |
| 便条（没人认领、user 记的），user 改内容 | `{}`（没人可通知） |

⚠️ **`user` 也在收件人里，量会不小**（用户是大多数待办的 author）。
这不是可以提前优化的东西 —— 「只通知 assignee」是**另一种判据**，要改得另拍。

但「算对收件人」不等于「该发」。2026-12-06 加了一道**触发门**：只有任务态势字段
（`content` / `status` / `approved` / `assignee` / `dueAt`）变了才发，
归档类小改（`notes` / `tags` / `starred` / `listId`）静默 —— 否则 agent 每记一条笔记
就给 author 发一封，传呼中心成了日志表。判据在 `domain/todo.rs` 的
`has_notifiable_change`（白名单，新字段默认静默）。
此前这里写的是「频次由通知中心解决，不是靠这里少发」—— 那句已被这次改动取代。

##### 判据三：信里写什么

一封多收件人、`expects_reply: false`（知会，不欠回）。

```text
subject: [变更] <标题前 40 字>
body:    todo t18edbc… 有变化：
         · status: pending → doing
         · notes: 1 → 2
         去 legion_todo_my 或 legion_todo_list 看正文。
```

- 变更明细直接来自 `diff_items` —— **不另算一份**（两份 diff 必然漂）
- ⚠️ `notes` 报的是**条数**（数字）、`content` 报字符串、`tags` 报数组。
  同一个信封里同一字段三种类型，渲染按 `Value` 的 kind 分派，**别一律 `as_str()`**
- **不抄 notes 正文** —— 渐进式披露的落点就是最后那句「去 XX 看正文」

##### ⚠️ 还挡不住什么

| 缺口 | 真实后果 |
|---|---|
| **hop 链是断的** | 发信一律 `PostOrigin::Fresh`（执行体手里没有本轮的 `turn_origin`）⇒ 被叫醒的 agent 再派活，链深度重置。防回声震荡的 hop 硬门在这条路上不成立。要接得给 `TodoCtx` 加 `turn_origin`，另一单 |
| **没有已读 / 未读** | `delivered` 只是「送到了收件箱」，**不是「用户看过了」**。做通知中心要另加字段 |
| **user 收信量大** | 见判据二底下那条 |
| 真机端到端未验 | 本文写的时候只验到「库里真有一封收件人是 `user@legion.local`、状态 `delivered` 的信」；「adai 真被叫醒」要真人开两个会话看 |


---

## 3. 两条通路（本项目的核心形状）

| | **快通道** | **慢通道** |
|---|---|---|
| 阶段 | 设计 | 业务逻辑 |
| 跑什么 | `npm run dev`（vite，1420） | `npm run tauri dev` |
| 数据 | **mock** | Rust 真实现 |
| 谁看 | 浏览器（人 + agent CDP 都能看） | 真 Tauri 窗口（**人肉**） |
| 改一次 | HMR **秒级** | Rust 重编译**分钟级** |
| 打包 | **不要** | **不要** |

- **交接面 = IPC 契约**。快通道先定契约 + mock，慢通道按同一份填 Rust。
- **⚠️ 这个切换不是一次性的**：**按任务性质选**，不是"项目从快通道切走了"。改 UI/样式/动画永远走快通道，哪怕后端早接好了。
- ⚠️ **曾经的误判**（已纠正 2026-10-14）：这里原本写着「现在定的契约，其实是在**提前设计 `ides-core` 的接口**」——
  **方向反了**。按煊的定调：**`ides-core` 是客人的设计图，我们不设计它。**
  我们定的是「**我们的需求**」（我们要它长什么样），**不是「它的形状」**。
  将来它对不上，是**我们在 `legion-ides` 写适配器去翻译** —— 而不是要它改。

---

## 4. 待定项 / 承重点（还没定，先记着）

| # | 问题 | 为什么重要 |
|---|---|---|
| 1 | **契约的粒度与版本化** | `contract.ts` 是将来 `ides-core` 的接口面；命名规范、向后兼容现在**没规矩** |
| 2 | **"业务状态"的边界** | §2.3 说"业务状态放 store"，但**什么算业务状态**？"当前选中的会话"是视图态还是业务态？边界没划死 |
| 3 | **mock 与真实现的漂移** | 格式一致靠契约，**节奏一致靠什么**？（mock 帧序列是人手写的，真后端是 Rust 推的） |
| ~~4~~ | ~~后端进程的形态~~ | ✅ **已定**（D10）：**进程内多实例**；core 无 Tauri 依赖可单跑；外派将来用 `legion-cli --headless` |
| 5 | **L2 自动化的深度** | 现在 CDP 能读能点，但**没成"测试"**；要写成套 e2e，还是够用就行？ |
| 6 | **PR 流程何时启用** | 判断开关是**"飞轮转起来"那一刻**，不是日期/版本号。之前直接推 main，之后没有 PR 就是混乱 |
| 7 | **`identifier` / 品牌** | 现在是 `com.legion.desktop`（照主仓风格）。焦总那边若要求品牌标识，**改了这个 app 数据目录会变**，越早定越好 |
| 8 | **工作台要不要脱离成独立子窗口**（双屏） | 现在右栏 iframe 够用。哪天嫌挤/要丢第二块屏再考虑。**可行性已实测**：同源 `WebviewWindow` 之间 BroadcastChannel 可用且够快（详见 `docs/research/tech/2026-10-21-cross-webview-channel-bench.md`）；⚠️ 跨源 iframe 那层**未测** |

### 关于平台化（D8）的待定 —— **明确「先不做，做完才知道」**

> 煊 2026-10-13 定调：**"权限怎么安排得做完才知道了，考虑太多也没意义。"**
> 以下仅登记，**不作为动工前提**。
>
> 📎 **参照调研（2026-10-15 煊起头）**：给「系统级大粒度授权」找参照，四家对照（Tauri capability / AppContainer / UID 隔离 / ACP）+ 两层结构（授予时 / 执行时）+ 挂载点判断 → [`permission-references.md`](./permission-references.md)

| # | 问题 | 现状 |
|---|---|---|
| ~~8~~ | ~~横向边界~~：agent A 能不能操作 agent B？ | ✅ **已定**（D14，**问题消失**）：「操作 B」需要类似 `manage_agent` 的工具；这类**跨房间**动作不在平台工具集里（准入线：不跨房间）⇒ **A 的工具列表里根本没有它** ⇒ 不是"被拒绝"，是**不存在**（2026-10-16 换判据：从"不是主理人"改成"不跨房间"） |
| ~~9~~ | ~~内部 agent 走不走 MCP~~ | ✅ **已定**（D8）：**不做 MCP 封装**，内置工具进程内直连（形状保留） |
| ~~10~~ | ~~委派能否往下传~~ | ✅ **已定**（D14）：**结构上不可传递** —— 只有 `Principal::Human` 能改授权表，agent 之间**根本没有"开权"这个动作** |
| ~~11~~ | ~~MCP 默认开还是默认关~~ | ✅ **不适用**：不定型不做 MCP 封装（D8），能力走内置工具直连，无"开关"问题 |
| ~~12~~ | ~~多 agent 房间隔离机制~~ | ✅ **已定 + 已落地**：`~/.legion/profiles/<agent-id>/` —— **一个目录 = 一个 agent**（文件系统边界就是房间边界，hermes-agent 也这么做）。`cargo run -p legion-core --example list_agents` 实测扫盘 |
| ~~13~~ | ~~工作台图标列表怎么来~~ | ✅ **已定**（D11）：**不搞单独注册表**——它就是 MCP server 的属性；平台域挂载 server 时发现 `ui://` 就登记左栏图标 |
| 14 | **工作台"常驻"的生命周期**（D11） | ⚠️ **2026-10-16 更新**：不再是"常驻"问题 —— **打开 tab = 注册 / 关掉 = 卸载**（生命周期跟着 tab）；**持久化**（下次开 app 还在）待定 |
| 15 | **工作台 UI → agent 的通道**（D11） | 煊说"先不提"，但这是 **prompt injection 入口**；标准有 `ui/message` + user consent，建议默认开 |
| 16 | **工作台 iframe 的隔离强度**（D11） | ⚠️ **实测**：同源 + `allow-same-origin` → **父页能直接 `contentDocument` 读子页 DOM，sandbox 形同虚设**。解法：View 走**独立源**（实测跨源后父页读不到）✅ ；具体怎么给每个工作台分配源（本地端口？自定义 scheme？）**待做时定** |
| ~~17~~ | ~~host 由谁触发拉起 View~~ | ✅ **已定**（D12）：**人点图标 → host 直连**（实测整条链路无需 agent）；标准那句"View 由 agent 的 `tools/call` 拉起"是**标准流程**，legion 恰恰要绕开 |
| ~~18~~ | ~~"关掉工作台"的语义~~ | ✅ **已定（2026-10-16）：关掉 tab = 卸载**（收回工具）—— 反转了原先「倾向常驻」 |
| 19 | **工作台的安装/授权模型**（D12） | ⚠️ **2026-10-16 重开**：~~1:1 绑一个 agent~~ 作废；新模型 = **打开 tab 即注册 / 关掉即卸载**；**具体怎么装、怎么存、pin 怎么持久化**未定 |
| 20 | **`ui/message` 的落点细节**（D12） | 目标 = **会话** ✅（2026-10-16 改）；**自动发还是预填输入框**未定（倾向：预填，因为 `role:"user"` 本来就是"你的话"） |

---

## 5. 已实测事实（2026-10-13，非推断）

| 事实 | 证据 |
|---|---|
| 前端构建 | `vite build` → 127 模块 / ~640ms |
| Rust workspace | `cargo check --workspace` 通过（tauri 2.12.3，1m31s） |
| 窗口能起 | `tauri dev` 起窗口，标题 `legion`，UI 渲染正常 |
| 真 IPC 通 | 人肉点击「调 Rust」→ 出绿字 |
| **快通道能跑** | 浏览器 CDP 读 `__IPC_MODE__="mock"`，点按钮返回 mock 数据 |
| **流式 mock 能跑** | CDP 手推 6 帧 → `""`→`你`→`你好`→`你好，`→`你好，我`→`你好，我是` |
| **确定性成立** | 重置后重推 3 次，结果完全一致 |
| 工具中间态可达 | 帧 8 = `running`，帧 9 = `done` |
| L1 单测 | vitest 11 passed |
| **agent 点不动 Tauri 窗口** | 合成点击/键盘两轮均失败（输入框仍 placeholder），**坐标已核实正确**（屏幕 1680×1050 逻辑 / 截图 3360×2100 物理） |

**关于"能不能像 browser 那样 CDP 进 Tauri"**（实测 + 查证）：

- ❌ **不能直接 CDP**：CDP 是 Chromium 专有协议；Tauri 在 macOS 用 **WKWebView**，不讲 CDP。
- ✅ **但前端是纯 web 页面** → vite dev + 浏览器 CDP **可以**进去看/点/断言（就是快通道）。
- 官方 `tauri-driver` **不支持 macOS**（原话：macOS 无 WKWebView driver 可用）。
- 走 WebdriverIO 的 `@wdio/tauri-service` + `tauri-plugin-wdio-webdriver` **支持 macOS**（embedded WebDriver server）——比预想轻，但仍是完整自动化框架，**当前阶段不上**。

---

## 6. 演进日志

> 复盘用：每次架构/决策有变化，往这里追加一条（不删旧条目，让痕迹留全）。

### 2026-10-16 · ⭐⭐ 范式修订：工作台归【会话/agent 域】，平台能力走 provider

> 由头：煊躺床上想 UX ——「**agent、聊天会话、工作台，三者在界面上的关系有点迂回**」。

- **⭐ 拆词：「打开」vs「pin」** —— 两件事共用一个词，界面才绕
  - **打开** = 会话里开着的 tab，**复数**，会话级，随时开关（用户动）
  - **pin** = **纯前端属性**：**隐藏关闭按钮 + 置顶 tab**（防误关）；**不是机制**
- **⭐⭐ 工作台实例属于会话**（COM 类比：`Excel.Application.Workbooks` = **当前打开的那些**）
  - **打开 tab ⇒ 持久化注册给 agent**（挂载 MCP）；**关掉 tab ⇒ 卸载**
  - agent 感知 = 它的 `tools/list`（注册了就在）—— **不需要新机制**
- **⭐⭐ 「主理人」退休**：它本是给「左栏点工作台要开哪个会话」打的 **UX 补丁**；
  **MCP App 按会话路由**，天然知道消息发哪 ⇒ 补丁不必要了
  - D12 §三 / §四重写；**§五反转**（10-14 砍 tab → **10-16 恢复 tab，像浏览器**）
  - ⚠️ **v3「无主理人工作台」整类消失**（工作台永远在某个会话里）
- **⭐⭐ 「管家」角色取消**：启动时**默认创建一个 agent**（给用户一个能用的），用户可自行添加；
  左栏 = 系统功能入口 / agent 列表 / 账户 + settings
- **⭐⭐ settings 不是工作台**：它是**全局的**（没有会话 ⇒ 路由不了）⇒ 落不进工作台模型
  - ⇒ **平台域 = 平台界面 + 平台工具集**（provider，非 MCP）；**两类归属**取代「只有一类东西」
  - ⚠️ 这一刀其实是**修理既有不一致**：`design.md:480` / `AGENTS.md §0` 早在 10-14 就定了
    「组织形态：**一个工具集**，不是 MCP」，而 D8 的「legion settings 工作台」是那个 outlier
- **⭐ 新判据：「能不能按会话路由」= 「是不是工作台」**（**归属**判据 > `isWorkbench = 有 UI` **形态**判据）
- **⭐ 不分档 + 一条准入线**：平台工具集**不按 agent 分档**，全体默认继承（KISS 先跑通）；
  ⚠️ 但**准入线 = 不跨房间**（跨房间的属于某个房间，**不进这个集**）
- **⚠️ 自授防线换载体**：「改授权表」**压根不是工具**（是平台 UI 动作）⇒ **agent 结构上够不到**
- **⚠️ 代价记账**：打开即注册 ⇒ **开 N 个 tab = N 份 schema 进 context**
  （这正是原 §4 反对复数工作台的理由；现在交给用户自律）
- **⭐⭐ 心智模型（煊）：「工作台栏」≡ `mcp manager` 的可视化界面** ——
  **打开工作台 = 用户给你注册了 MCP；关掉 = disable**。落到一个**已在跑的操作**上，不需要新概念
- **四条定案**（同日收）：**pin 先复数**（改单值 = 改 `pin-limit`）／**各一份实例**（可能存在 agent token 区分身份）／
  **打开 = 授权**（走缺省授权表 → 用户可改 → 持久化「A agent × B 工作台 tool」→ 下次沿用）／
  **关掉 = 软收回**（= `enable` 开关）
- **v6 稿已出且已定稿**（同日）：`docs/design/main/v6-session-workbench.html` ——
  新左栏（无边框）+ 右侧融合成一张浮起的 card（聊天 + 工作台双栏）+ blank 欢迎页 + pin 视觉（无 ✕ + 图钉）
  - 定稿细节：**tab 栏在 card 内部右上栏顶部**（与聊天头同高，不横跨整张 card）／**工作台栏宽 620px**
  - ⚠️ **v3 是"已实现但已废"** —— 快通道里跑的仍是旧模型，**待按 v6 重做**
- **下一步**：按 v6 落 **webui**（快通道，`crates/legion-webui`）

### 2026-10-15 · i18n（自研，零依赖）

**起因**：煊——「这次要提前弄好，别像之前那样多语言无处可去」。
核实根因：**不是「没选对库」，是「没定地方 + 没定规矩」**。选库是最后一步。

- **选型：自研**（把 Paraglide 的卖点对着场景核了一遍）——
  SSR / SEO / URL 路由 / tree-shaking 对**桌面应用一个都用不上**；类型安全
  **TS 原生就有**；中英的复数只需 one/other 一个函数。
  **判据：依赖没解决我们自己解决不了的问题。**（同「不需要通信的东西不该付通信的代价」）
  - 反面对照：`svelte-i18n` 一年多没更新（Svelte 4 stores 时代）
  - 留后路：消息表是纯数据 ⇒ 将来要 5+ 语言 / 专业翻译流程，迁移成本可控
- **机制（零依赖）**：
  - `messages/zh.ts` 是**基准**，`type Messages = typeof zh` = **消息契约**
  - `const en: Messages = {...}` ⇒ 缺 key / 多 key / 类型不对 **编译期报错**
    （跟「TS 强制 mock adapter 同步」同一手法）
  - 含变量 / 复数的**用函数** —— 插值写在函数体，不需要 ICU 解析器
- ⚠️ **`t` 必须是函数**（`t()`）：Svelte 5 编译器禁止从模块导出 `$derived`
  （实测报错 `Cannot export derived state from a module`）⇒ 官方答案就是
  「导出返回它的函数」。**调用发生在消费端的响应式上下文里 ⇒ 仍然响应式**。
- ⚠️ **`t` 这个名字会被遮蔽**：组件里 `{#each toolCalls as t}` 之后 `t()` 直接炸。
  实测踩到两处（`ChatMessage.svelte` / `runtimes.svelte.ts`），已改名并写进 §2.5。
- **范围**：真产品 UI **49 处 / 13 文件**；豁免 ~96 处（夹具 / 测试 / 注释 / 日志 /
  dev 面板 / `probe/*` / 模拟第三方的 `.pg` 假页面）—— 判据与色值 token 化同构。
- **校验**：`scripts/check-i18n.mjs`（`npm run check:i18n`），三类豁免
  （文件级 / 区块级 / 行内）。**L1 从「三闸」升「四闸」**。
- **实测**（不是纸上）：类型约束（缺 key / 签名错，编译器精确抓到）✓；
  **运行时切语言整个 UI 一次性切换** ✓（真按钮点击：`工具/会话/说点什么…/工作台`
  ↔ `Tools/Sessions/Say something…/Workbench`）；BCP-47 匹配 ✓；47 tests 全过 ✓。
- **未实测**：`navigator.language` 在**真 Tauri 窗口**里是否反映系统语言 ——
  备选 `@tauri-apps/plugin-os` 的 `locale()`（`initLocale(systemTag)` 已留口）。
- **一个 dev 工具的坑（记下）**：CDP 动态 `import()` 拿到的**不是页面那个模块实例**
  （vite dev 的 URL 带 HMR 时间戳）⇒ 用它测「运行时切换」会假阴性。
  正确姿势：改真实组件 + 真按钮点击（或在 localStorage 写值 + reload）。

### 2026-10-15 · 主题谱系（A 注入通道 → B 色板归并 → C 设计稿 → D 校验）

- **A · 工作台色板注入通道**（`ca75e51`）：工作台跑在**跨源 iframe** 里（D11 拿隔离
  换来的前提）⇒ 它的 JS 够不到宿主 DOM ⇒ **读不到 `:root`**。
  方向只能是**宿主注入**。标准已给现成通道 `hostContext.styles.variables` —— **不自研**。
  先例：**VS Code 的 `--vscode-*` 注入 webview**（同构：iframe 容器 + 跨源 + 宿主注入）。
  - `lib/theme/host-styles.ts` = 映射表（内部 token → 标准 76 key 之一），**只翻译不决策**
  - 映射 **19 个**；缺格策略 **宁可缺不要错**（语义真实就给；**绝不拿 accent 冒充 info**）
  - ⭐ 值**运行时读 DOM**、不在表里写死 ⇒ app.css 将来用 `light-dark()` 后**本表零改动**
  - **关键实测**：View 侧收到 **76 个 key，57 个是 `undefined`** —— SDK **不填默认色**，
    保留「没给」的语义 ⇒ **「给子集」策略在 SDK 层面成立**（标准警告的 clash 不会发生）
- **B · 色板归并 97 → 36 token**：全项目 **185 处硬编码色值，只有 11 处走 token**。
  - ⭐ **方法修正（踩过坑）**：第一版按**明度聚类**归并 —— 会把**不同语义**的值混进
    一个 token（body 的 `--bg` 和 dev 调试区底明度接近就被归成一档），而且**改掉了
    正在生效的 token 值**。改成**按语义归并** + 一条纪律：
    **走 `var()` 的 token，值不动**（动了 = 改外观，那就不是重构）
  - 结果 **16 保持 / 14 新增 / 3 微调 / 3 常量** —— 现有 token 表**一大半是对的**，只是没人用
  - **浅色暴露一个结构问题**：`--accent` #f5a524 在白底只有 **1.97:1**（不可读）⇒ 浅色
    必须压深到 #9c6400（4.71:1）。**深色下它同时当「填充」和「文字」用**，浅色下必须分开
  - **漂亮对称性**：`--text-4/5` 深色 3.28/2.07 : 1、浅色 3.25/2.24 : 1 —— **几乎同构**，
    说明归并保住了**语义**
- **C · 设计稿 `spec/v5-palette.html`**（同 v4 性质：**不是新界面，是色板参数稿**）：
  36 token 深/浅并排 + **归并对照表**（每个 token 收编了哪些原值）+ 界面并排预览。
  用 `_gen_v5.py` 生成（改数据重跑）。
- **D · 规矩 + 校验**：`scripts/check-tokens.mjs`（`npm run check:tokens`）拦组件里的色值
  字面量，豁免走 `/* token-exempt: 理由 */`。**判据：归并是一次的，但人会继续写新的** ——
  规矩必须能自动执行（同「TS 强制 mock adapter 同步」）。AGENTS.md 新增 §2.4。
- **机制：双主题用 `light-dark(浅, 深)`** —— **一个变量同时表达两套**，切主题只改
  `color-scheme`。比 `[data-theme="light"]` 覆盖整块好：后者要写**两份**变量表，
  改一个 token 得改两处 = 新的分岔源。
  实测：`--fs-base` 13→16px，气泡/会话名/面板头**全部跟着变** ⇒
  **「改一处、全局跟着走」成立**（这是当初要立字号 token 的诉求）。
- **字号也确诊同一个病**：`11.5 / 11 / 10.5px` **各 11 次、跨 7 个文件** ——
  同一个「次级小字」语义写成三个值。立 `--fs-base` + 五档差值。
- **顺带**：删掉孤儿文件 `public/workbench-demo.html`（`WorkbenchPane.svelte` 里那段
  假界面的前身，已被复刻）。另外确认**内置工作台不需要注入** —— 它是**同源 Svelte
  组件**，直接 `var(--token)`；需要注入的**只有跨源 iframe**。

### 2026-10-14 · 工作台模型落地 + 通道摸清

- **立 UI 改版流程（§1.0）**：先出 HTML preview（`docs/design/`，编号不覆盖）→ 人过定稿 → 前端 mock
- **设计稿 v2 / v3**：工作台随会话走（砍 tab、1:1 绑主理人）→
  **无主理人工作台** + **无工作台 agent**（默认不占位、点入口选工作台）+ 聊天头工作台入口
- **v3 落进 webui**：`lib/workbench/`（model 纯函数 + 15 单测 + fixtures + store），
  Rail / SessionList / ChatPane / WorkbenchPane / WorkbenchPick 改完
- **摸清 MCP App 双向通信（D12 §6 升级）**：三条去（`ui/message` / `ui/update-model-context` /
  工具面）+ 一条回；**实测落点** + 「不注册 handler 会报 `Method not found`」+「连点 3 次快照只剩 1 条」
- **通道试验台**：真 Host（产品代码）+ 桩 server，跑通四条通道
- **提出 D13（事件驱动）**：N×M 网状下直接调用会烂；方向已定、实现只有雏形
- **⭐ D8 极致化：一切皆是工作台**（煊）—— 管家 = settings 工作台的主理人，不是新种类；
  「公共区」物化成该工作台的工具面；**授权表 ≡ 每个工作台对主理人暴露了哪些工具**；
  管理拆两半（运维给管家 / 分配留人类）；平台因此变**薄**（加功能 = 装工作台，平台代码不动）
- **立架构图目录 `docs/arch/`**：与 `docs/design/`（UI 稿）同级、同规矩（版本只增不改）；
  v1 = 域 / 参与方 / 通道；v2 = 一切皆是工作台
- **⭐ 事件总线落地**（D13）：App.svelte 的 6 处直接调用重划成事件；
  `lib/events/`（events / bus / wire 接线板）；策略点收敛到一处；一处记全链路
- **⭐ managers 骨架**：App / Agent / Workbench 三个 manager 各留空壳（只有"查"）
- **⭐ 领域模型定稿**：`profile ↔ agent = 1:1`（一个 agent = 永远同一个会话 ⇒ 撤掉 `Session` 轴）；
  **影分身不进住户表**（是 agent 自己的 subagent 工具），只有**外派**才是住户；
  路由只能靠"谁发的"，**不能用传输层 sessionId**（那是每条连接的）
- **⭐ 三 crate 拍板 + 适配器方向**：`legion-core` / **`legion-ides`（适配器，待建）** / `legion-webui`。
  **是代理，不是让内核实现我们的 trait** —— 否则 ides-core 要 import legion-core，**方向反了**。
  煊：「ides-core 到时候要怎么抽和重构，如果还要关心 legion 怎么用，**就依赖不对了**。」
  纠正了 design.md 里「提前设计 ides-core 的接口」那句（**我们不设计它**）
- **⭐ agent 契约（壳）**：煊定「进出口只有两个」—— `create`（`config.toml` + home + 工作台注册）
  / `run(msg)`（返回值 = 终态，过程走信号）。`AgentHost` trait 落地 + 桩 + 10 个单测。
  **两个要点**：给的是"平台已连好的工具面"（否则 D14 拦不住）；**刻意不加 stop/destroy**。
  ⚠️ 定的是**形状**，不是**形态**（D10 的"状态一致"仍是推演）
- **⭐⭐ D14 权限落地**：**工具级**授权表（不是意图级）；只管工作台（位置决定的）；
  三态 Allow/Ask/Deny 缺省 Deny；`workbench` 是本质不是防撞名；server 自报 hint **不进决策**；
  自授防线 = 只有人类能改表 ⇒ **委派不可传递是"没有这个操作"**。
  17 个单测 + `authority_demo` 手验。**顺带消掉 §4 的 #8 横向边界**（"不存在"而非"被拒绝"）
- **⭐⭐ `legion-core` 建立 + 第一块真肉**：Rust 侧 **0 → 有平台内核**。
  第一个 crate **不依赖 tauri**（铁律「平台能力代码绝不能进 src-tauri」靠它成立）；
  第一块肉 = **「扫 `~/.legion/profiles/` 发现 agent」** —— 9 个单测**不用 Tauri 就能跑**；
  壳只加一个 `list_agents` 转发（**不含逻辑**）。实测：`cargo run --example list_agents`
  真扫出磁盘上的 `adai` / `er`。
  ⚠️ 方向定死（煊）：**`ides-core` 是客人的设计图，`legion-core` 是合租房的** —— 两个不同的东西，
  将来 legion-core 依赖 ides-core，不是反过来。
- **⭐⭐ 隔离补上**：双层 iframe 沙箱容器（照官方）—— Host `localhost:1420` / Sandbox `[::1]:1420`
  = **同一个 server 两个源**（零配置）。对照实验证明：走沙箱 ⇒ View 拿不到宿主 DOM（SecurityError）；
  srcdoc 直挂 ⇒ 能拿（危险）。⬜ 生产（tauri）还没有独立源 ⇒ 会降级，待设计
- **⭐⭐ 端到端跑通真 MCP server**（第一次）：legion 产品代码连官方 quickstart（`:3001`）
  → 发现 `ui://` → 读 HTML → 渲染 → 握手 → 喂数据 → View 点按钮工具往返。
  产品路径（主界面那个「时间工作台」）实测通过。
  ⚠️ 两处发现：`AppBridge` 转发 `tools/call` 走 `client.request`（不是 `callTool`）；
  我们用 `srcdoc`（同源）⇒ **隔离还没做到**（官方走 `sandbox-proxy` 独立源）—— 记了 TODO(隔离)
- **⭐ 界面紧凑（D2）+ 尺寸 token 化**：设计稿 v4（4 档密度并排对比）→ 煊选 **D2**；
  `app.css` 补上**尺寸 token**（原先只有颜色/圆角）⇒ 以后调密度**只改一处**；
  实测 composer 168→88 / rail 76→56 / 会话行 62→49 / 正文 16→13，**可见消息区占窗口 79%**。
  ⚠️ 不是所有 px 都 token（一次性值故意留着，免过度抽象）
- **⭐⭐ isWorkbench：工作台不是「类」，是「标记」**（煊，见 D8）——
  MCP（有 UI / 无 UI）**一视同仁**；`isWorkbench=true` + 有 UI 才按工作台管理（主理人 1:1）；
  没标记的（含**无 UI 的 MCP**）按**平台能力**给 agent（表情包、收藏夹）。
  ⭐ **两个判据被拆开**：**有没有 UI 是形态，是不是工作台是角色** ——
  之前把前者当后者的前提，所以"无 UI 的 MCP"没地方去（D8/D12 都只承认了形态、没说落在哪）。
- **⭐ D14 措辞校正**（跟着上一条）：把「授权表限于工作台」校正为
  **「限于【工作台标记】」**（不是"平台建的连接"）。理由：两个判据原本能合成一句，
  出现"非工作台的平台 MCP"后**分叉了** ——
  **拦得住**（位置：平台建的连接）≠ **该拦**（判据：跨出房间+不可逆）。
  煊：这类 MCP **无害**（表情包 = 发表情+表情管理；收藏夹 = documents 的 kb 管理，类 obsidian），
  **只有工作台才需要控制授权** ⇒ 像内置工具那样默认给 agent，**不进表**。
- **⭐⭐ 平台能力的组织形态：「一个工具集」，不是 MCP**（煊）——
  「legion **持有** agent，创建时**把工具集注册进去**完事，这是一种 **provider 结构**」。
  ⇒ "不做 MCP 封装"那句的**理由**在这儿：**持有关系决定了可以直接注册**（压根不需要连接）。
  判据：**「mcp server 毕竟是需要通信的」** ⇒ 不需要通信的东西不该付通信的代价
  （做 MCP：给每个 agent 用 = N 次挂载 + N 条连接；做工具集：**免费**，就在 create 的包里）。
  ⚠️ 契约缺口（核实）：`AgentSpec` 只有 `workbenches`，**没有"平台工具"的位置**；
  而 `ToolRef.workbench` 必需 ⇒ **平台工具天然进不了授权表**（正好自洽）
- **⭐ 扩展面收敛：只有一个扩展点**（煊）——「legion 不需要一堆 mcp server 来扩展能力，
  **真正需要扩展的地方是工作台**」。第三方想只加能力？「**没必要了，直接给 agent 个体加 mcp 完事**——
  加到我的 legion 干嘛，**他又改不了我 legion 的界面**」⇒
  **MCP 个数 = 扩展点个数，不是能力个数**；「扩展点唯一」的代价是**零**（两条路各自归位）
- **⭐ 渲染三档 + builtin tool 的困境**（查标准原文）：`content.type`（通用媒体）/
  **形状 kind**（语义）/ `_meta.ui.resourceUri`（整页 HTML）。
  ⚠️ 关键发现：**渲染信息藏在【tool 定义】上**（`tools/list` 时 host 就可见），
  不是藏在 result 里；`_meta.ui` 也可放 `resources/list`（**连接时静态声明**）⇒ 解了 D11 #13
  「工作台图标列表怎么来」。
  ⚠️ **builtin tool 不在标准覆盖范围**：标准隐含前提是「**声明方 = 提供方**」，
  而 hermes-core 声明 / webui 渲染 ⇒ **分家**，没有先例可抄。
  ⇒ 待定自解：**core 声明中性「形状」+ webui 内置 map[key=形状]**（key 用 tool name 就会退化成
  "legion 得认识全世界"，第三方侧载就崩）。
  ⚠️ 曾推「**外化成 MCP** 是一条更好的路」——**同日已修正**：legion 的公用能力
  **就是工具集**（provider 结构，不是 MCP）。渲染的解法**不靠同源**，靠
  「**legion 认识自己的工具**」⇒ 内置 map 有资格管（key = 数据形状）。

### 2026-10-13 · 骨架期

- 建仓，README + docs（放入 UI 线框稿 `legion-ui-preview.html`）
- 搭 Tauri 2 + Svelte 5 + Vite 6 + TS 骨架；全链路实测通过
- 定 AGENTS.md：两条通路 + 壳归壳 + 边界
- 落 IPC 适配层 → **快通道成立**（浏览器里能开发 UI 了）
- 落事件流 mock + 纯函数状态机 + 状态墙 + vitest
- 完善 `.gitignore`
- 落设计思路记录（本文档）+ README 导航 + AGENTS.md「只放纪律+导航」的边界
- **代码规模**：`src/` 1111 行（含测试）→ 今日累计约 **2600 行**（含四栏骨架 + host）
- **定下平台化方向（D8）**：legion = 平台层，agent = 住户
- **定下不做知识库（D9）**：环境已提供的能力不自建，改为路径约定
- **定下多 agent 形态（D10）**：进程内多实例；外派 = 部署另一个 legion（`legion-cli --headless`）
- **发现 MCP Apps 标准（D11）**：工作台不用自研，官方 2026-01-26 已发布；legion 做"有观点的 Host"
- **搭四栏骨架毛胚**：图标栏 / 会话列表 / 会话主区 / 右栏工作台（含 sandboxed iframe），
  照线框稿还原；调色板抽成 CSS 变量；消息/会话走 mock（`listSessions` / `getMessages`）
- **实测：MCP App 能在 legion 右栏打开**（真 MCP server 的 View，跨源隔离生效）
- **理清 host 角色**（D11）：五角色三通道；host = 平台域 MCP 管理 + 前端渲染逻辑；
  **多 webview 否决**（通信要过 Rust，host 逻辑得拆两处）
- ⭐⭐ **里程碑：MCP App 在 legion 右栏「点亮」**（`1f8a328`）——
  真 MCP server 的真数据、双向通道、跨源隔离，全链路实测通过。详见下节。
- **定 D12 · 三种 MCP 的关系**（会议）：一个东西两个面 / **主理人**（消灭"没 agent"状态）/
  **1:1 绑定**（重且垂直 → 一个 agent 一个职业）/ **工作台随会话走** /
  两条通道（`ui/message` 代你说话 vs `ui/update-model-context` 安静喂）
  → 2026-10-14 实测补全为**三条去 + 一条回**（含 `tools/call` 与反向），见 §6

#### 里程碑：host 点亮（2026-10-13）

**从「有个 iframe」到「真的 host」：**

```
点左栏图标
   ↓
① connectServer    连 MCP server + 发现带 `ui://` 的工具
② createBridge     建 AppBridge + 注册 handler（【必须】在 connect 之前）
③ attachView       【先 connect 监听 → 后导航 iframe】← 顺序是关键
④ View 握手        `ui/initialize` → `ui/notifications/initialized`
⑤ feedTool         `tool-input` → `tools/call` → `tool-result`
   ↓
右栏点亮（真数据 + 可交互）
```

**实测证据（非推断）：**

| 通道 | 结果 |
|---|---|
| ① Host ↔ Server | 连上；`1 个工具，其中带 UI 的 1 个：get-time` |
| ② Host → View | 右栏显示 `Server Time: 2026-10-13T08:46:42.279Z`（**来自 MCP server，不是 mock**） |
| ③ View → Host → Server | 点 View 按钮 → 时间刷新 `08:46:42 → 08:47:24`（bridge 转发成功） |
| 跨源隔离 | 父页读不到子页 `contentDocument` ✅ |
| 稳定性 | 日志不无限增长、iframe 恒为 1、页面不卡 |

**⭐ 最费劲的坑（3 小时）——不是 MCP 的坑，是 Svelte 的坑：**

第一版把连接/握手/喂数据全塞进组件的 `$effect`，且 **effect 里对一个 `$state` 又读又写**：

```js
$effect(() => {
  (async () => { log(`…`) })();   // async IIFE 第一句 → await 之前【同步】执行
});                               //   → logs.slice() 【读】了 logs
function log(s) {
  logs = [...logs.slice(-19), s]; // 【写】logs → effect 重跑 → 又第一句 → 死循环
}
```

→ **无限循环** → 每轮新建一个 MCP 连接（且清理逻辑只在成功路径注册）→
连接泄漏 + 资源耗尽 → **页面主线程卡死**（连 CDP 读 DOM 都 300s 超时）。

> **教训一（技术）**：写 `$effect` 时，**同步段里绝不能读自己会写的 `$state`**。
> **教训二（排查）**：当时先去怀疑网络 / 代理 / CORS / 系统冻结，**方向全错**——
> 只因为「新实例刚开能通、随后失效」这个现象像个环境问题，而它其实是**资源被自己耗尽的渐进过程**。
> **同现象可以有完全不同的病因，先隔离出「最小复现」比自己想病因更省时间。**
> **教训三（架构）**：这正是 §2.3「业务逻辑不许写进组件」要防的事。规矩早就写在那了，**是我没守**。

**分层落地（照 §2.3）：**

| 文件 | 装什么 |
|---|---|
| `lib/workbench/host.ts` | 宿主**原语**（纯 TS，无 Svelte，**可单测**） |
| `lib/workbench/sessions.svelte.ts` | **生命周期**（一个 tab 一个会话；连接按 serverUrl 缓存复用） |
| `components/WorkbenchPane.svelte` | **只渲染** + 一个同步 effect（**不读 sessions 的 $state**） |

**遗留（下一步，非阻塞）：**
1. View 的 HTML 应从 server 读（`readUiResource()` 已写好，MVP 暂用现成 URL）
2. 跨源服务要自动化（现靠手工起静态服务）
3. `ui/message` 的 user consent（prompt injection 防线，D11 #15）

**这一阶段的关键转折**：
1. 从「想做有状态 mock」改成「**夹具 + 帧序列**」——认识到「**确定性来自可控，不来自真实**」，以及「**真实是慢通道的活**」。
2. 从「一个 agent + 一堆工具」（ides）升级为「**一个平台 + 多个 agent**」（legion）——信任从「具体的人」变成「规则」，这是**定位级变化**。
3. **能力开放载体三次收敛**：MCP server（对外）→ MCP 是楼内设施（不对外）→ **内置工具直连（不做 MCP）**。
   关键认识：**能省掉的是传输，省不掉的是形状**；而"agent 住哪"决定了要不要传输（进程内 → 不要）。
4. **外派从「push 一个 agent」改成「部署一个 legion」**——远程那个是**自洽的**，两个 legion 是联邦关系。
5. ⭐⭐ **工作台差点自研，结果 MCP Apps 标准已经做完了**（D11）——从"要定新标准"变成"做一个有观点的 Host"。
   关键认识：**先查有没有人做过，再决定要不要发明**。这次查了（而不是凭记忆判断"没有"），
   省下的不是一个 SDK，是**整个协议设计 + 生态兼容**。
6. ⭐⭐ **host 点亮**：从"legion 有个 iframe"到"legion 真的是个 host"。
   关键认识：**规矩写在文档里 ≠ 会遵守**。§2.3「业务逻辑不许进组件」早就写着，
   我把连接编排写进 `$effect` → 死循环 → 卡死 3 小时。
   **代价不是"重写一遍"，是"排查方向全跑偏"**（先怀疑网络/代理/CORS/系统冻结，
   而真正的问题在自己代码里）。**下次遇到"像环境问题"的现象，先想办法最小复现。**
