# AGENTS.md — legion 开发规章

> 任何 agent 打开 legion 都会读到这份规章。**这是铁律，不是建议。**
> 规章是活文档，随时会改；有疑问先问人，别猜。

## ⭐ 这份文档的边界：只放「纪律 + 导航」

**本文档是「指针」，不是「仓库」。** 它只放两样东西：

1. **纪律** —— 必须遵守的规矩、SOP、判据（不遵守会出事）
2. **导航** —— 指到别处去的链接

**「为什么这么想」「当时有什么备选」「代价是什么」不放这里，放 [`docs/design.md`](./docs/design.md)。**

> 为什么这条要写在最前面：**AGENTS.md 膨胀是必然的**——谁都想往里塞点东西，塞着塞着就没人读了。
> （反面标本：主仓 `hermes-rs-ides/AGENTS.md` 已 **1023 行 / 60KB**，每轮都要读。）
> 掐断它的唯一办法是**给出分配规则**，而不是靠自觉。

**判据 —— 一条新东西该写哪：**

| 问自己 | 写哪 |
|---|---|
| **agent 每轮干活都必须先知道吗？**（不做会出错） | ⭐ **本文档** |
| 只在**深挖 / 复盘 / 追问背景**时才需要？ | `docs/design.md` |

**同一件事拆两半写也是对的**：规矩（3 行）留这里 + 链接过去看理由。**别把理由也抄一份过来。**

（**文档地图**：本文档 = 怎么做；`docs/design.md` = 为什么；`docs/business.md` = 商业化/合规调研；
`docs/tool-design.md` = **tool 怎么设计**（给 agent 的工具一律照它）；
`docs/design/` = **UI 设计稿**（每版一编号）；`docs/arch/` = **架构图**（每版一编号）。）

---

## 0. 项目定位

**legion** — IDES 商业版（渠道特供版），**独立实现，非 fork**。

- 技术栈：**Rust + Tauri 2 + Svelte 5 + Vite 6 + TypeScript**
- 长期形态：作为下游引 `ides-core`（将来从 hermes-core + hermes-gnm 抽出的独立内核）
- **立项动机**：把 ides 没做到的两件事，趁空壳期定死 ——
  1. **Tauri dogfood**：开发界面**不必打包**
  2. **可测试性**：UI 层能**自动化验证**，而不是只能人眼看

> ⚠️ 这两条是 legion 存在的理由之一。**退化回"必须打包才能测"，等于这个项目白立。**

### ⭐ 定位：legion 是**平台层**，agent 是**住户**

- **ides** = 一个 agent + 一堆工具；**legion** = **一个平台 + 多个 agent**
- 平台能力开给 agent 的方式：**一个「工具集」+ 创建 agent 时注册**（**provider 结构**：
  legion 持有 agent ⇒ 直接注入；**不是 MCP、不需要通信** —— 判据：不需要通信的，就别付通信的代价）
- ⭐ **扩展点只有一个 = 工作台**：第三方想进 legion **界面** ⇒ 挂工作台（真 MCP）；
  只想给**单个 agent** 加能力 ⇒ 走 agent 自己的 MCP。**MCP 个数 = 扩展点个数，不是能力个数**
  （⚠️ 2026-10-16：**平台自己的界面不算扩展点** —— settings / Todo 这些是 legion 自己写的**平台界面**）
- **域模型（合租宿舍）**：平台域 = 公共区（agent 可操作）；agent 域 = 房间（私有，靠 **profile** 隔离）；宿主特权 = 物业（agent 永远碰不到）
- ⭐ **两类归属**（2026-10-16 定，见 §5）：**会话/agent 域 = 工作台**（打开 tab 即注册 / 关掉即卸载）；**平台域 = 平台界面 + 平台工具集**（provider，非 MCP）。判据：**能不能按会话路由 = 是不是工作台**
- **没有管家角色**（2026-10-16 取消）：**启动时默认创建一个 agent**，用户可自行添加；信任锚点 = **人类**（「改授权表」**压根不是工具** ⇒ agent 结构上够不到）
- **多 agent = 进程内多实例**（不是多进程）；**读平台状态的一方必须进程内**（状态一致性）
- **领域对象不碰框架**：core 定义 trait（如 `WindowPort`），Tauri 层实现 —— core **无 Tauri 依赖，能单跑**
- **工作台 = 用 MCP Apps 标准**（MCP 官方第一个扩展，`SEP-1865`），legion 只做「有观点的 Host」；**不自研 SDK/协议**
- **Host = 平台域的「MCP 管理」+ 一段前端渲染逻辑**（不是新域）；容器用 **iframe**（多 webview 已否决）
- **MCP App = 带 UI 的 MCP**（一个东西两个面：工具面给 agent，界面面给人）；
  **工作台属于打开的会话**（会话可持有复数 tab，像浏览器）；`ui/message` 的落点 = **会话**；
  **pin = 纯前端属性**（隐藏关闭按钮 + 置顶 tab），不是机制

> 设计理由 / 先例调研 → [`docs/design.md`](./docs/design.md) §2 D8、D10、D11；
> **架构图**（域 / 参与方 / 通道）→ [`docs/arch/`](./docs/arch/)。
> ⚠️ **方向已定，实现未开工**（待定项见 design.md §4）；平台能力代码 **绝不能进 `src-tauri`**（判据：一旦 `import` tauri 就越线）。

---

## 1. 两条通路 ⭐ 本项目最核心的规矩

### 1.0 改版先行：先出设计稿，再动代码 ⭐

**每次界面改版，第一步不是改代码，是出一版 HTML preview。**

① 出新版 HTML preview → `docs/design/v<NN>-<slug>.html`（新增一版，**不覆盖旧版**）
② 人（煊）+ agent 一起过定稿
③ 前端 mock 开发（快通道，`crates/legion-webui` + `npm run dev`）

- ① 是**纯静态 HTML**（CSS 内联、单文件、浏览器直接开）——**不是改 webui 代码**
- **② 定稿前不许动 webui**：没定稿就写实现 = 拿代码当草稿，改一次赔一遍
- **版本只增不改**：定稿后不回头改旧稿，要改出下一版（留着才能对比）

> 编号规则 / 版本表 / 状态用词 → [`docs/design/README.md`](./docs/design/README.md)

legion 的 webui 开发**分两条通路**，分属两个阶段。搞混了就会退化回 ides 的老路。

| | **快通道** | **慢通道** |
|---|---|---|
| **阶段** | 设计 | 业务逻辑 |
| **干什么** | 定稿界面设计 / 交互动画 / 假数据逻辑 | Rust 层填肉 |
| **跑什么** | `npm run dev`（vite，1420） | `npm run tauri dev` |
| **数据从哪来** | **mock**（假数据） | Rust 真实现 |
| **谁看** | 浏览器（人 + agent 都能看） | 真 Tauri 窗口（**人肉**） |
| **改一次** | HMR，**秒级** | Rust 重编译，分钟级 |
| **要打包吗** | **不要** | **不要**（发版才要） |

### 1.1 快通道（设计阶段）—— ⭐ 默认走这条

```bash
cd crates/legion-webui
npm run dev                 # vite dev server → http://localhost:1420
```

- **人（煊）**：浏览器打开 `http://localhost:1420` 看效果
- **agent**：用 `browser` 工具 CDP 连上去，能**读 DOM / 点击 / 填表 / 断言 / 截图**
- 改 UI → **HMR 秒级刷新**，全程不碰 Rust、不打包

**用这条通路定稿：界面设计、交互动画、假数据逻辑。**

> 这条通路的意义：**设计 UI 不再需要开 Tauri、不再需要 Rust 编译**。
> 纯前端迭代，跟做普通网页一样快。

### 1.2 慢通道（业务逻辑阶段）

```bash
cd crates/legion-webui
npm run tauri dev           # 真 Tauri 窗口
```

- **人肉验收**：真窗口 + 真 IPC + 真交互
- ⚠️ **agent 在慢通道手受限（实测结论，别浪费时间）**：
  macOS 上 Tauri 用 **WKWebView**，**合成点击/键盘事件进不去**——agent 点不动按钮。
  慢通道的交互验收**必须由人（煊）来做**；agent 只能在旁边起服务、看日志、截图。
- **只在必须时走**：验「真 IPC 集成 / 原生行为（菜单、托盘、窗口、拖拽、TCC）/ 像素级还原」。
  其他一律快通道。

### 1.3 衔接与并行

**两条通路的交接面 = IPC 契约**（`src/lib/ipc/contract.ts`）。

- 快通道先定契约（前端 + mock 假实现）
- 慢通道按**同一份契约**填 Rust 真实现
- **可以并行**：前端在快通道做新 UI 的同时，Rust 在慢通道填已定稿部分的肉——前端不等后端，后端不陪前端改样式

> **一句话：UI 归快通道，逻辑归慢通道，契约是接口。**

**⚠️ 这个切换不是一次性的、不是"整个项目从快通道切到慢通道"。** 它是**按任务性质**走的：

| 你在干什么 | 走哪条 |
|---|---|
| 改 UI / 样式 / 动画 | **快通道**（永远，哪怕后端早接好了） |
| 加 / 改一条 IPC 命令 | 快通道定契约 + mock →（要真数据时）慢通道填 Rust |
| 验真 IPC / 原生行为 / 像素还原 | **慢通道** |

大方向上项目确实「先设计、后填肉」，但**日常永远是按手里这件事选通路**——别因为"进入业务逻辑阶段了"就以为不能再走快通道。

### 1.4 边界（别把快通道当万能）

快通道验不了的，必须回慢通道：

1. **mock 不是真后端** —— 验的是「UI 跑得通、契约对得上」，**验不了**「Rust 实现对不对」
2. **WKWebView ≠ Chromium** —— 字体、部分 CSS、滚动条、`-webkit-` 前缀行为有差异；**像素级还原最后要在真窗口看一眼**
3. **只有真窗口能测的**：原生窗口行为、菜单、托盘、标题栏融合、文件拖拽、系统权限（TCC）

---

## 2. IPC 适配层（快通道能成立的前提）⭐

**硬约束：组件不许 `import "@tauri-apps/api"`。所有 IPC 一律走 `ipc.call(...)`。**

```
src/lib/ipc/
├── contract.ts       契约：前端能调后端什么（单一事实源）
├── types.ts          IpcAdapter 接口 + 类型推导
├── tauri-adapter.ts  真：转成 invoke()   ← 全项目**唯一**允许 import @tauri-apps/api 的文件
├── mock-adapter.ts   假：返回假数据
└── index.ts          环境探测，自动选 adapter
```

### 为什么必须这样

- **快通道能跑，全靠它**：浏览器里没有 Tauri runtime，`invoke()` 直接报错。mock adapter 一装，`invoke` 失败变成**返回假数据**——浏览器这条路才在真实项目里活着。
- **契约会强制同步**：在 `contract.ts` 加一条命令，`mock-adapter.ts` **不补假实现就编译不过**（TS 类型约束）。杜绝「契约改了、mock 忘了、一测就炸」。
- **环境自动切换，零配置**：`tauri dev` / 打包 → 真 adapter；浏览器开 1420 → mock adapter。前端不需要知道自己在哪跑。

### 新增一条 IPC 命令（SOP）

1. `contract.ts` —— 加命令（名 + args + result）
2. `mock-adapter.ts` —— 加假实现 ← **TS 会强制要求**
3. Rust 侧 —— 加 `#[tauri::command]` + 在 `main.rs` 注册

**做完 1 + 2 就能在快通道里跑**（浏览器里验 UI）；第 3 步走慢通道。

### 调试用

- `window.__IPC_MODE__` = `"tauri"` 或 `"mock"`，CDP 里可读，用来断言走了哪条路
- `createMockAdapter({ greet: () => "" })` 可**临时替换**某条命令的返回，用来调空态 / 超长文本 / 报错态

### 当前覆盖范围

- ✅ **请求-响应（invoke）** —— `ipc.call(cmd, args)`
- ✅ **事件流（streaming，后端主动推）** —— `ipc.listen(event, handler)`；
  mock 侧用 `mockBus.emit(...)` **手动投递**（不是自动冒出来的）

### 2.1 mock 的设计原则 ⭐（趁空壳期定死）

> **判据：一条命令能到达 + 每次结果一样 = 合格。**

**mock 不是「仿真的后端」，是「数据 + 显式的推进控制」。**

方向反了就会漂成**模拟器**：要看报错得先制造报错，要看长对话得先聊 50 轮——**看到什么全靠运气**。UI 设计要的是**控制**，不是**真实**；真实是慢通道（真 Rust）的活。

| 档 | 用来干嘛 | 怎么进状态 | 确定性 |
|---|---|---|---|
| **1. 静态夹具**（默认，覆盖大半） | 空态 / 列表 / 报错横幅 / 超长文本 | 直接返回定好的数据 | ✅ |
| **2. 场景夹具** | 一整套界面状态（"新会话"/"聊到一半"/"报错了"） | `?scenario=xxx` 或 `loadFixture('场景名')` | ✅ |
| **3. 脚本序列**（**只为流式/时序类**） | 吐字、工具调用中途、重连 | **手动 `step()` 逐帧推**，**不用 timer** | ✅ |
| ~~4. 有状态模拟器~~ | ~~（不要）~~ | ~~靠交互自己长~~ | ❌ 运气 |

**为什么不能只用静态**：动画是**序列**，静态返回值没有时间维度，一个 `string` 变不出一行字一个字往上长。
解法不是"上模拟器"，是**把返回值变成帧数组**——仍然是静态数据，仍然确定：

```ts
静态：   () => "你好，阿呆"
帧序列： () => ["你", "你好", "你好，", "你好，阿呆"]   // ← 还是死的
```

**禁止用 timer 自动滴帧**（`setInterval` 推流）——那是随机源。要 `step()` 手动步进。
（同理：mock 里的**延迟必须可设**，默认 0。想看 loading 态才调大，别默认 sleep。）

### 2.2 状态墙（一次全展现）⭐

**不要「一个界面走一遍」——把所有状态一次铺出来。**

```
/mock 页面（仅 dev 环境）
┌───────────┬───────────┬───────────┐
│ 普通消息   │ 超长消息   │ 代码块     │
├───────────┼───────────┼───────────┤
│ 报错态     │ 工具调用中 │ 工具调用完 │
├───────────┼───────────┼───────────┤
│ 流式吐一半 │ 空态       │ markdown 全要素 │
└───────────┴───────────┴───────────┘
```

为什么这是对的：**聊天的状态是离散且有限的**（数得出来），既然是有限的，就**没必要一个个走过去看**。

- **看效果**：一眼扫完所有状态，不用点、不用等、不用运气
- **改烂了没有**：这是未来的**视觉回归面**——截图对比，改坏了当场看见
- **agent 也吃这条**：CDP 进去一次读全，不用逐个场景驱动

> **好 mock 应该让「想看的状态」和「想看它的动作」之间没有距离。**

**落地时机**：建第一个真 UI（聊天界面）时，**第一件事就是搭状态墙**，而不是先搭一个空壳界面再慢慢填。

> 已落地：`src/lib/components/StateWall.svelte` —— 每格是「一串事件 → 喂给 reducer」跑出来的，
> 所以状态墙本身就在验证状态机。`npm run dev` 打开即可见。

### 2.3 状态放哪（架构规矩）⭐

**问题**：Svelte 允许把状态写在组件里，太容易退化成「逻辑散在 View 里」——那就丢掉了可测试性。
（ides 的教训：6 个组件自己 `invoke`，那部分逻辑没法单测。）

**规矩**：

| 放哪 | 放什么 | 怎么测 |
|---|---|---|
| `src/lib/**/*.ts`（**纯函数**） | 状态转移逻辑（reducer / 状态机） | **vitest**（L1，秒级） |
| `src/lib/**/*.svelte.ts`（runes） | 把纯函数接到 `$state` 上的**薄** store | 通过纯函数间接覆盖 |
| `src/**/*.svelte`（组件） | **只管渲染**，从 props / store 读 | **CDP**（L2） |

- 组件里的 `$state` **只放纯视图状态**（展开/收起、输入框内容）
- **业务状态**放 store / 状态机，**业务规则**放纯函数
- runes 在普通 `.ts` 里无效 → 跨模块状态用 `.svelte.ts`（Svelte 5 硬约束）

**判据**：如果一段逻辑**只能在浏览器里点着看**、写不出单测，它就该被挪出组件。

> 已落地示例：`src/lib/chat/reducer.ts`（纯函数状态机，11 个单测）
> + `chatStore.svelte.ts`（薄 store）+ `components/*.svelte`（纯渲染）。

### 2.4 主题 / 色板 ⭐（2026-10-15 立）

**一句话：颜色一律走 token，组件里不许写色值字面量。**

| 做什么 | 改哪 |
|---|---|
| 改配色 / 加主题 | `src/app.css`（颜色 / 字号 / 密度 **三合一的单一事实源**） |
| 切主题（运行时） | 改 `:root[data-theme="light\|dark"]` **一个属性** |
| 调**全局字号** | 改 `--fs-base` **一处**（其余五档按固定差值跟着走） |
| 调界面**密度** | 改 `app.css` 的尺寸块（v4 定的 D2 紧凑档值） |
| 校验 | `npm run check:tokens` |

**机制：双主题用 `light-dark(浅, 深)`** —— **一个变量同时表达两套**，
所以**不用复制整份变量表**（复制两套 = 改一个 token 要改两处 = 新的分岔源，
跟这个文件存在的理由相悖）。代价是需要 Chromium 123+ / Safari 17.5+，我们都够。

**豁免**：确有必要保留字面量的，行内注 `/* token-exempt: 理由 */`
（目前仅 1 处：iframe 的默认白底 —— 那是「web 的默认底」，不是我们的主题色）。

**判据（为什么必须自动化）**：2026-10-15 实测 —— 全项目 185 处硬编码色值里
**只有 11 处走 token**。token 表是「理想值」，组件是照设计稿**肉眼配的近似值**，
配着散、散着又配，最后**同一个语义有 97 种值**（11.5 / 11 / 10.5px 各 11 次）。
归并是一次的，但**人会继续写新的** ⇒ 规矩必须能自动执行，别靠自觉。
（同「TS 强制 mock adapter 同步」的手法。）

> ⚠️ **改 token 值 = 改外观**（骨架元素一直走 `var()`）。所以归并散值时只能
> 「把写死的值归到它」或「为没覆盖的语义新增 token」，**不要动在用的值**。

> **设计稿**：`docs/design/v5-palette.html`（36 个 token 深/浅并排 + 归并对照）。
> **工作台色板**：跑在跨源 iframe 里 ⇒ 读不到宿主 `:root` ⇒ 由宿主**注入**
> `hostContext.styles.variables`（映射表 `src/lib/theme/host-styles.ts`，只翻译不决策）。

### 2.5 多语言（i18n）⭐（2026-10-15 立）

**一句话：UI 文案一律走 `t()`，组件里不许写死中文。**

```svelte
<script>import { t } from "$lib/i18n/index.svelte";</script>
<h1>{t().workbench.title}</h1>          <!-- 切语言自动更新 -->
```
```ts
import { t } from "$lib/i18n/index.svelte";
say(t().workbenchEvent.switched(name, owner));   // 普通 .ts：读当前值
```

| 做什么 | 改哪 |
|---|---|
| 加 / 改文案 | `src/lib/i18n/messages/zh.ts`（**基准**）+ 同文件的 `en.ts` |
| 加一门语言 | `messages/<locale>.ts`（`const xx: Messages = {...}`）+ `index.svelte.ts` 的 `TABLES` 加一行 |
| 校验 | `npm run check:i18n` |

**四条规矩**：

1. **中文是基准** —— `type Messages = typeof zh` 就是「消息契约」
2. **译文必须同形状** —— `const en: Messages = {...}`：缺 key / 多 key / 类型不对
   **编译期报错**（**不用任何库，TS 就是校验器**；同「TS 强制 mock 同步」的手法）
3. **key 按语义域命名**（`chat.placeholder`，不按英文原文）
4. **含变量 / 复数的用函数** —— 插值写在函数体里，不需要 ICU 解析器

> **为什么不引 Paraglide**（Svelte 官方那个）：它的卖点（SSR / SEO / URL 路由 /
> tree-shaking）对**桌面应用一个都用不上**；类型安全 TS 原生就有；中英的复数
> 只需 one/other 一个函数。**判据：依赖没解决我们自己解决不了的问题。**
> 消息表是纯数据 ⇒ 将来真要 5+ 语言 / 专业翻译流程，再迁移成本可控。

**⚠️ `t` 是函数不是对象**（`t()`）：Svelte 5 禁止从模块导出 `$derived`，
官方答案就是「导出返回它的函数」。调用发生在消费端的响应式上下文里 ⇒ 仍然响应式。

**⚠️ 别用 `t` 当变量名** —— 组件里 `{#each items as t}` / `(t) => ...`
会**遮蔽** i18n 的 `t`（踩过：`as t` 之后 `t()` 直接炸）。

**豁免判据**（跟色值 token 化同构）：

| 豁免 | 例子 |
|---|---|
| 夹具假数据 | `fixtures.ts` 里的对话内容（那是**数据**） |
| 测试 / 注释 / 调试日志 | `it("...")`、`// ...`、`log("...")` |
| 开发期界面 | StateWall / dev 面板 / `probe/*` |
| 模拟的第三方页面 | `WorkbenchPane` 的 `.pg` 假页面 |

豁免写法：文件级见 `scripts/check-i18n.mjs` 的 `EXEMPT_FILES`；
区块用 `<!-- i18n-exempt-start: 理由 -->` … `<!-- i18n-exempt-end -->`；
`{#if ...isDev}` 块**自动**豁免；个别例外注 `i18n-exempt: 理由`。

**语言从哪来**：用户显式选择（localStorage）> 系统语言（`navigator.language`）> `zh`。
第一版**默认跟随系统、不做切换入口**（平台管理界面还没做）。
⚠️ `navigator.language` 在真 Tauri 窗口里是否反映系统语言 —— **分析未实测**；
备选是 `@tauri-apps/plugin-os` 的 `locale()`，`initLocale(systemTag)` 可直接注入。

---

## 3. 目录结构

```
legion/
├── AGENTS.md               # 本文档（纪律 + 导航）
├── Cargo.toml              # workspace 根
├── docs/
│   ├── design.md           # 设计思路（为什么这么想 / 取舍 / 待定项）
│   ├── business.md         # 商业化 / 合规调研（形态·收费·备案·ICP·案例）
│   ├── telemetry.md        # 埋点上报：需求 + 采集端点协议（给 tckm.ten）
│   ├── tool-design.md      # ⭐ **tool 设计规范**（给 agent 的工具一律照它）
│   ├── design/             # UI 设计稿（每版一份，编号递增，见 §1.0）
│   │   ├── README.md           # 版本表 + 规矩
│   │   └── v1-legion-ui-preview.html
│   └── arch/               # 架构图（每版一份，编号递增）
│       ├── README.md           # 版本表 + 规矩
│       └── v1-domains-channels.html
└── crates/
    ├── legion-core/      # 合租房的框架（平台内核）—— **绝不依赖 tauri，能单跑**
    │   ├── src/          # domain（纯类型）/ ports（trait）/ fs_profile_store / authority（授权表）
    │   └── tests/        # cargo test -p legion-core 直接过 = 铁律的验证
    │
    ├── legion-ides/      # ⭐ **适配器**（待建）：impl AgentHost，内部持有 ides_core::Agent
    │                     #    两边都不认识对方，翻译只在这儿。判据：只翻译，不决策
    │
    └── legion-webui/
        ├── package.json / vite.config.ts / svelte.config.js / tsconfig.json
        ├── index.html
        ├── probe.html       # 通道试验台（dev 页：真 Host + 桩 server，验三条通道）
        ├── view.html        # 试验台用的最小 MCP App（View 侧）
        ├── public/
        │   ├── sandbox.html         # 沙箱容器（双层 iframe 外层，隔离用，见 D11）
        │   └── workbench-demo.html  # 假工作台页面（iframe 里跑，见 §2 D11）
        ├── src/            # Svelte 前端
        │   ├── lib/
        │   │   ├── ipc/        # IPC 适配层（见 §2）
        │   │   ├── i18n/       # 多语言：messages/（zh 基准 + en）+ store（见 §2.5）
        │   │   ├── theme/      # 主题：内部 token → MCP 标准色板变量映射（见 §2.4）
        │   │   ├── chat/       # 聊天领域：reducer（纯函数）+ store + fixtures
        │   │   ├── shell/      # 外壳领域：nav（图标数据）+ shell store（视图状态）
        │   │   ├── workbench/  # 工作台领域：model（纯函数）+ fixtures + store + host（MCP 宿主原语）
        │   │   ├── events/     # 事件总线（D13）：events + bus + wire（接线板）
        │   │   ├── managers/   # 平台管理界面的工具面（骨架）：app / agents / workbenches
        │   │   └── components/ # 纯渲染组件（见下）
        │   ├── probe/      # 通道试验台的宿主侧代码（main / stub-client / view-app）
        │   ├── App.svelte
        │   ├── main.ts
        │   └── app.css     # 调色板 CSS 变量（单一事实源）
        └── src-tauri/      # Rust 壳
            └── src/main.rs
```

### 铁律：壳归壳

`src-tauri/` **只放窗口 + IPC 转发**。

**禁止**在壳里写：业务逻辑、进程启动、路径解析、后台线程。

**平台的肉放 `crates/legion-core`**（**绝不依赖 tauri**）。
判据（可执行）：**`cargo test -p legion-core` 能单跑** —— 这就是这条铁律的验证方式。

**跟外部内核（`ides-core`）打交道，走 `crates/legion-ides` 适配器**：
- ❌ 不让 `ides-core` 实现我们的 trait（那会**反过来依赖** legion-core）—— 方向不能反
- ✅ 我们写代理/适配器包住它（`impl AgentHost`，内部持有 `ides_core::Agent`）
- ⚠️ **适配器只做翻译，不做决策**：每行都是格式转换 / 生命周期管理；
  一旦出现 `if` 判断业务就越线了。判据：每个 `if` 问「这是格式问题还是业务问题？」

### 新增一块「真肉」的 SOP（从「profile 发现」总结）

1. **先问：这件事前端真做不到吗？** 前端能假装的一律**不搬**（纯搬运 = 白付出 IPC + 编译时间）。
   做不到的才搬：**文件系统边界、进程内多实例、权限、真连接**。
2. **`legion-core` 里定类型 + port trait**（`domain/` 纯类型、`ports.rs` 定接口）——
   领域对象**不碰具体实现**（同前端的 `IpcAdapter` 手法）。
3. **写实现 + 单测**（`cargo test -p legion-core` 必须**不依赖 Tauri** 就能过）。
4. **壳里加一个 command 转发** —— **只准转发，一行业务判断都不许有**。
5. **前端三步走**：`contract.ts` → `mock-adapter.ts`（**TS 会强制你补**）→ 真命令。
6. **实测**：`cargo run -p legion-core --example <手验工具>` 看真数据 + 快通道里看 UI。

> ides 的教训：`webui/src-tauri/` 里塞了 gateway / cloud / balance / provider / restart 等模块
> （实测:整个 `src-tauri/` 的 `.rs` 代码 **3181 行**，其中 `main.rs` 1384 行），壳变成"启动器"——这是"开发界面必须打包"的根源之一。
> **壳薄 → 极少改 → 极少重编译。**

---

## 4. 测试分层

| 层 | 验什么 | 走哪条 |
|---|---|---|
| **L1 逻辑** | 纯函数 / store / 状态机 | **vitest**（`npm test`，秒级） |
| **L1 样式** | 组件里不许有硬编码色值 | **`npm run check:tokens`**（秒级） |
| **L1 文案** | 组件里不许有硬编码中文 | **`npm run check:i18n`**（秒级） |
| **L2 组件 + mock** | 渲染 + 交互 + 事件状态机 | **快通道**（browser CDP） |
| **L3 真 IPC 集成** | 真后端、真数据 | **慢通道**（人肉） |
| **打包** | 发布验证 | 发版时 |

**顺序：先 L2 定 UI，再 L3 接后端，最后才打包。**

---

## 5. 铁律速查

- ⭐ **改版先出设计稿**（`docs/design/` 新增一版）→ 人过定稿 → 才动 webui（见 §1.0）
- ⭐ **改架构先出图**（`docs/arch/` 新增一版，版本只增不改，见 [`docs/arch/README.md`](./docs/arch/README.md)）—— 结构没理顺就大规模迭代 = 长成 ides 那样一团麻
- ⭐ **工作台是「标记」不是「类」**（D8）：MCP 有 UI / 无 UI **一视同仁**；
  有 UI + `isWorkbench=true` 才叫工作台（**会话内打开即注册**）；没标记的（含无 UI）
  按**平台能力**提供给 agent（如表情包、收藏夹）
- ⭐⭐ **两类归属 + 一条判据**（2026-10-16，D8/D12）：
  **会话/agent 域 = 工作台**（属于打开的会话，**打开 tab ⇒ 注册 / 关掉 ⇒ 卸载**，可复数）；
  **平台域 = 平台界面 + 平台工具集**（provider，非 MCP）。判据：**能不能按会话路由 = 是不是工作台**；
  ⚠️ **pin 是纯前端**（隐藏关闭按钮 + 置顶），不是机制
- ⭐ **平台工具集不分档，但有一条准入线**（2026-10-16）：legion provider 提供的工具
  **全体 agent 默认继承**（KISS）；⚠️ **准入线 = 不跨房间**（跨房间的属于某个房间，不进这个集）
- ⭐ **设计 tool 一律照 [`docs/tool-design.md`](./docs/tool-design.md)**（2026-10-16 立）：
  **tool = controller 的 action（薄）** ⇒ 逻辑住 manager（service）· manager 发事件；
  ⭐ **资源型 tool ⇒ 空参数 = 读当前值**（`legion_theme()` 读 / `legion_theme({mode})` 写）；
  `action` 枚举**只能**用在动作型（资源型用了 = 无信息量的一层）；
  ⚠️ 危险设置**必须把读写拆开**（授权表要看得见"读是安全的"）
- ⭐ **术语：左栏那一列 = agent 列表**（`AgentList.svelte`），**UI 文案仍叫「会话」** ——
  「会话」是给人看的词，**不是实体**（D8：没有 Session 这一层，一个 profile = 一个 agent）
- ⭐ **权限 = 工具级授权表**（D14）：**管的是「工具」不是「意图」**；**限于「工作台标记」**
  （⚠️ 不是"平台建的连接" —— **平台工具集无害**，默认给全体 agent，且**不是 MCP**；
  agent 自己的 MCP 在平台路径之外，**想管也管不着**）；三态 `Allow/Ask/Deny`
  ⚠️ **缺省 Allow**（2026-10-15 修订：原「缺省 Deny」→ **默认全开，用户逐个禁用**，见 D14 §十一）；
  ⚠️ **server 自报的 hint 绝不进决策**（标准明说是 hints，不可信）；
  ⚠️ **只有人类能改授权表** —— 「改授权表」**压根不是工具**（是平台 UI 动作）
  ⇒ agent **结构上够不到** ⇒ 自授防线的地基
  （⚠️ 2026-10-15 修订了「**准入**」格：从人类审批 → **agent 自审**，见 `docs/design.md` D14 §十）
- ⭐ **装东西（MCP / skill / custom tool）前必审安全**（D14 §十）：**平台不直接装** ——
  转发消息给 agent，**agent 调 manager tool 自己装**；审出问题**找用户提权确认**，没问题自己装；
  ⚠️ **外来 README / 代码 / 舆情是不可信输入**（能刷），**只有人类审过的目录**可信；
  结论必带**依据**、落**平台日志**（出事能定位）
  （⚠️ 转发机制**未落地**；但【装前必审】这条**现在就生效**）
- ⭐ **工作台三条通道语义不同，别混**：要说的话走 `ui/message`、现在长什么样走 `ui/update-model-context`、刚才发生了什么走工具面（判据：删掉旧值会损失 → 事件；不会 → 快照。**混了 = 实现必错**。见 `docs/design.md` D12 §6）
- ⭐ **UI 改动默认走快通道**（`npm run dev` + 浏览器），不要动不动开 tauri dev
- ⭐ **组件不许 import `@tauri-apps/api`**，一切 IPC 走 `ipc.call(...)`
- ⭐ **新命令三步走**：contract → mock → Rust
- ⭐ **mock 要「夹具」不要「模拟器」**：一条命令能到达 + 每次结果一样（见 §2.1）
- ⭐ **UI 状态一次全展现**（状态墙），别一个个走过去看（见 §2.2）
- ⭐ **业务逻辑放纯函数（可 vitest 单测），组件只管渲染**（见 §2.3）
- ⭐ **改完跑 `npm test` + `npm run typecheck` + `npm run check:tokens` + `npm run check:i18n`**（L1 四闸）
- ⭐ **UI 文案一律走 `t()`**，消息表在 `src/lib/i18n/messages/`（基准是 `zh.ts`）（见 §2.5）
- ⭐ **译文必须同形状** —— `const xx: Messages`，缺 key **编译期报错**（见 §2.5）
- ⭐ **别拿 `t` 当变量名**（`as t` / `(t) =>` 会遮蔽 i18n 的 `t`）（见 §2.5）
- ⭐ **颜色一律走 token**（`var(--token)`），组件里**不许写色值字面量**（见 §2.4）
- ⭐ **双主题用 `light-dark(浅, 深)`**，切主题只改 `color-scheme`（见 §2.4）
- ⭐ **调全局字号改 `--fs-base` 一处**，别去各组件打地鼠（见 §2.4）
- ⭐ **`src-tauri` 只放壳**，业务逻辑不许进壳
- ⭐ **慢通道的交互验收靠人肉**（agent 点不动 WKWebView，实测）
- ⭐ **打包只在发版做**（开发回路里没有打包这一步）
- ⭐ **改动先在快通道验，再走慢通道认**

---

## 6. 提交规范

- **conventional commits**：`feat:` / `fix:` / `docs:` / `chore:` / `refactor:`
- 小步提交，一条 commit 一件事
- `Cargo.lock` 入库（应用类项目锁版本）
- **待定**：当前是否直接推 `main`、要不要走 PR（见下）

---

## 附录：已实测事实（供后续 agent 信任）

以下均为 2026-10-13 实测，非推断：

| 事实 | 证据 |
|---|---|
| 前端构建可用 | `vite build` → 112 模块 / 640ms |
| Rust workspace 可用 | `cargo check --workspace` 通过（tauri 2.12.3） |
| 窗口能起 | `tauri dev` 起窗口，标题 `legion`，UI 渲染正常 |
| 真 IPC 通 | 人肉点击「调 Rust」→ 出绿字 |
| 快通道能跑 | 浏览器 CDP 读出 `__IPC_MODE__="mock"`，点按钮返回 mock 数据 |
| **agent 在 Tauri 窗口里点击不可靠** | 合成点击**有时能进、有时进不去**（2026-10-16 实测：左栏「设置」点得动、面板「✕」点不动）⇒ 是**不可靠**，不是"完全不行"。**交互验收仍以快通道（CDP）为准**（慢通道只用来看"有没有到界面/有没有报错"） |
