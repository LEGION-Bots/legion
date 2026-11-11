---
name: frontend-dev
description: **legion WebUI（Svelte 5 + Vite）的完整开发指引**（2026-10-17 从 AGENTS.md §1–§2 拆出，内容未删减）。含：两条通路（快/慢通道，按任务性质选而不是按阶段）· IPC 适配层（硬约束 + 新增命令 SOP）· mock 设计三档（静态夹具/场景/脚本序列，禁 timer）· 状态墙（一次铺出全部状态）· 状态放哪（纯函数/store/组件三层）· 主题 token（`light-dark` 一份变量表）· i18n（中文基准 + TS 强制同形状）。**触发场景：改 legion 的 WebUI —— 改界面/样式/动画、加或改一条 IPC 命令、写 mock 夹具、搭状态墙、加文案、调色板、接新组件、或遇到"快通道跑不起来"时 load。**
---

# legion WebUI 开发指引

> 本文是 AGENTS.md §1–§2 的完整版（2026-10-17 拆出，**内容未删减**）。
> 为什么要分层：AGENTS.md 只留"每轮必须知道的纪律"，这类"做这块活才需要"的细节住这里。
>
> ⚠️ **铁律仍然在 AGENTS.md §5**（组件不许 import @tauri-apps/api、颜色走 token、文案走 t()），
> 本文讲**怎么做到**。

---

## 1. 两条通路（本项目最核心的规矩）

### 1.0 改版先行：先出设计稿，再动代码 ⭐

**每次界面改版，第一步不是改代码，是出一版 HTML preview。**

1. 出新版 HTML preview → 对应的**族目录**里新增一版（`docs/design/main/`、`spec/`、`feature/<族>/`，
   命名 `v<NN>-<slug>.html`，**不覆盖旧版**；编号是**族内序号**，不是全局序号）
2. ⭐ **当场登记 `docs/design/README.md`**（族目录树 + 该族小节 + 署名行），**和稿子同一笔提交**
3. 人（煊）+ agent 一起过定稿
4. 前端 mock 开发（快通道，`crates/legion-webui` + `npm run dev`）

> ⚠️ **第 2 步最容易漏，且漏了不会有人替你发现**（2026-10-22 实测：`film-studio/` 三版稿子
> 2026-10-20 出、**从未登记也从未入库**，两天后我自己都当成别人的稿子报上去了）。
> **判据：出稿和登记是同一件事的两个动作，不是两件事。** 稿子写完当场登记，别攒。

- 第 1 步是**纯静态 HTML**（CSS 内联、单文件、浏览器直接开）——**不是改 webui 代码**
- **定稿前不许动 webui**：没定稿就写实现 = 拿代码当草稿，改一次赔一遍
- **版本只增不改**：定稿后不回头改旧稿，要改出下一版（留着才能对比）

> 编号规则 / 版本表 / 状态用词 → `docs/design/README.md`

### 1.1 两条通路对照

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

### 1.2 快通道（设计阶段）—— ⭐ 默认走这条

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

⚠️ **改过依赖（`npm install`）后 dev server 必须重启**：
老的 vite 进程会用旧模块图，表现为"浏览器里冒出旧代码的错误遮罩，
但 `tsc` / `svelte-check` 都不报"。解法：删 `node_modules/.vite` + 重启（踩过）。

### 1.3 慢通道（业务逻辑阶段）

```bash
cd crates/legion-webui
npm run tauri dev           # 真 Tauri 窗口
```

- **人肉验收**：真窗口 + 真 IPC + 真交互
- ⚠️ **agent 在慢通道手受限（实测结论，别浪费时间）**：
  macOS 上 Tauri 用 **WKWebView**，**合成点击/键盘事件进不去**——agent 点不动按钮。
  慢通道的交互验收**必须由人（煊）来做**；agent 只能在旁边起服务、看日志、截图。
- ⚠️ **`additionalBrowserArgs` 开 CDP 端口这条路只在 Windows 成立**（2026-10-18 实测）：
  macOS 上该配置**被静默忽略**（整段在 `#[cfg(windows)]` 里，字段合法但不生效），
  9222 连不上；WKWebView 只有 Safari Web Inspector 没有 CDP。
  **macOS 慢通道 = 人肉，不要在这上面试。** 详见 `docs/e2e-dogfood.md` §4.5。
- **只在必须时走**：验「真 IPC 集成 / 原生行为（菜单、托盘、窗口、拖拽、TCC）/ 像素级还原」。
  其他一律快通道。

⚠️ **起 tauri dev 前先看 1420 端口**：它自己会跑 `beforeDevCommand: npm run dev`，
如果已经有个 vite 在占 1420，会撞（实测会静默失败）。

### 1.4 衔接与并行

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

### 1.5 边界（别把快通道当万能）

快通道验不了的，必须回慢通道：

1. **mock 不是真后端** —— 验的是「UI 跑得通、契约对得上」，**验不了**「Rust 实现对不对」
2. **WKWebView ≠ Chromium** —— 字体、部分 CSS、滚动条、`-webkit-` 前缀行为有差异；**像素级还原最后要在真窗口看一眼**
3. **只有真窗口能测的**：原生窗口行为、菜单、托盘、标题栏融合、文件拖拽、系统权限（TCC）

---

## 2. IPC 适配层（快通道能成立的前提）

**硬约束：组件不许 `import "@tauri-apps/api"`。所有 IPC 一律走 `ipc.call(...)`。**

```
src/lib/ipc/
├── contract.ts       契约：前端能调后端什么（单一事实源）
├── types.ts          IpcAdapter 接口 + 类型推导
├── naming.ts         命令名 camelCase ↔ snake_case（纯函数，可单测）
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
3. Rust 侧 —— 加 `#[tauri::command]` + 在 `main.rs` 的 `generate_handler![]` 注册

**做完 1 + 2 就能在快通道里跑**（浏览器里验 UI）；第 3 步走慢通道。

⚠️ **命令名大小写**：Tauri 2 **不自动转换**。
前端在 `contract.ts` 写 camelCase（`showDoc`），`tauri-adapter.ts` 用 `toSnake()` 转成 `show_doc`。
漏了这一步，真环境报 `Command not found`（快通道不报 —— 这是最容易漏的一类）。

### 二进制返回（文件字节这类）

```rust
#[tauri::command]
fn read_file(path: String) -> Result<tauri::ipc::Response, String> {
    Ok(tauri::ipc::Response::new(std::fs::read(&path)?))
}
```

链路（已核 tauri 源码）：`Vec<u8> → InvokeResponseBody::Raw → 前端 ArrayBuffer`。
⚠️ 前端拿到后**做一次类型归一化**（`ArrayBuffer` / `Uint8Array` / 数组都认）——
实现侧改个形状就静默崩，是最难查的一类（踩过）。

### 调试用

- `window.__IPC_MODE__` = `"tauri"` 或 `"mock"`，CDP 里可读，用来断言走了哪条路
- `createMockAdapter({ greet: () => "" })` 可**临时替换**某条命令的返回，用来调空态 / 超长文本 / 报错态

### 当前覆盖范围

- ✅ **请求-响应（invoke）** —— `ipc.call(cmd, args)`
- ✅ **事件流（streaming，后端主动推）** —— `ipc.listen(event, handler)`；
  mock 侧用 `mockBus.emit(...)` **手动投递**（不是自动冒出来的）

---

## 3. mock 的设计原则 ⭐（趁空壳期定死）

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

⚠️ **mock 必须跟 Rust 侧保持一致**：比如 `MOCK_PLATFORM_TOOLS` ↔ `PlatformToolset::legion_default()`。
两处对不上 ⇒ 快通道看到的东西跟真环境不同 ⇒ 快通道白跑了。
（跨语言没法共享字面量，只能靠注释纪律 + review。）

---

## 3.5 ⭐ 数据源还没有时，怎么把界面做对（2026-10-18 立）

> 煊的原话：「legion 现在是纯前端，设计好需要个功能界面；
> 到时候有了模子，接入业务逻辑就有的放矢。」

**判据：界面先行不是"先做个假的"，是"先把形状定死，把所有'没有'如实表达出来"。**

三条做法（以账户域为例，见 `lib/account/`）：

| 做法 | 说明 |
|---|---|
| **一个入口函数** | core 里留 `current()`（`domain/account.rs`），现在如实返回「未登录」+ `TODO(数据源)`。接入时**只改这一处**，界面和 agent tool 自动跟上（判据：两个入口走同一个函数） |
| **`null` 不是 0** | 所有"还没有"的字段用 `null`/`None`，界面显示「—」。**`0 积分` 和 `不知道多少积分` 是两件事** —— 拿 0 冒充，用户会以为额度被清零了 |
| **不编数字** | 宁可界面上是「未登录」，也不要塞一个 12480 让人以为通了。⚠️ **好看的假数据比空界面危险** —— 它会让下一个接手的人少查一层 |

**mock 侧同时要做的**：给一个**能切三态**的夹具（`?account=in|low|out`），
但**只给事实**（用量/上限/余额），**三态让纯函数推**（`quotaLevel()`）——
这样快通道里"告急"真的走了一遍那个函数，而不是夹具直接写死 `low`。

**写一条"到期会挂"的测试**：

```rust
#[test]
fn current_is_signed_out_until_datasource_is_wired() {
    // 数据源接上后这条会挂 —— **那是好事**，提醒改测（别让它悄悄骗人）
    assert!(!current().signed_in);
}
```

---

## 4. 状态墙（一次全展现）⭐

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

---

## 5. 状态放哪（架构规矩）⭐

**问题**：Svelte 允许把状态写在组件里，太容易退化成「逻辑散在 View 里」——那就丢掉了可测试性。
（ides 的教训：6 个组件自己 `invoke`，那部分逻辑没法单测。）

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

---

## 6. 主题 / 色板 ⭐

**一句话：颜色一律走 token，组件里不许写色值字面量。**

| 做什么 | 改哪 |
|---|---|
| 改配色 / 加主题 | `src/app.css`（颜色 / 字号 / 密度 **三合一的单一事实源**） |
| 切主题（运行时） | 改 `:root[data-theme="light\|dark"]` **一个属性** |
| 调**全局字号** | 改 `--fs-base` **一处**（其余五档按固定差值跟着走） |
| 调界面**密度** | 改 `app.css` 的尺寸块（v4 定的 D2 紧凑档值） |
| 校验 | `npm run check:tokens`（四条：色值 / 间距 / 圆角 / 裸元素） |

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

> **设计稿**：`docs/design/spec/v5-palette.html`（36 个 token 深/浅并排 + 归并对照）。
> **工作台色板**：跑在跨源 iframe 里 ⇒ 读不到宿主 `:root` ⇒ 由宿主**注入**
> `hostContext.styles.variables`（映射表 `src/lib/theme/host-styles.ts`，只翻译不决策）。

### 6.1 Tailwind（2026-11-11 接入，#386 Phase 1）

**已接入，但现有组件一个都没用。** 接入 = 多一条新路，不是换掉老路。

| 文件 | 作用 |
|---|---|
| `src/tailwind.css` | 接入层。只 `@import` theme + utilities，**不引 preflight** |
| `src/app.css` | token 唯一事实源，**一行没动**（只把 `*` reset 挪进了 `@layer base`） |
| `vite.config.ts` | 加了 `tailwindcss()` 插件 |
| `src/main.ts` | `import "./tailwind.css"` **排在 app.css 之后** |

**怎么用**：`@theme` 把 113 个 token 映射成 Tailwind 的设计语言，所以：

```svelte
<!-- 等价于 style="background: var(--pane); color: var(--text-2); border-radius: var(--r-item)" -->
<div class="bg-pane text-text-2 rounded-item">…</div>
```

⚠️ 文字色的类名很丑（`text-text-1`）—— 因为 `--text-1..5` 是**颜色**，而 Tailwind 的
`--text-*` 是**字号**命名空间，只能走 `--color-text-*`。改名 `--fg-1..5` 会动 9973 行
CSS 里的引用，另开 PR。

---

#### ⚠️⚠️ 最重要的一条：**有竞争时，组件的 scoped CSS 赢**

实测（2026-11-11）：给 `.side-item` 加 `bg-pane`，背景**没变**（仍是 `transparent`）；
加 `opacity-50` / `font-bold` / `outline-2`，**都生效了**。

根因：`.side-item { background: transparent }` 是**无层**样式，而 utilities 住在
`@layer utilities` 里。CSS 规则 **unlayered 永远赢 layered**。

| 情形 | 结果 |
|---|---|
| 该属性在 scoped CSS 里**有** | ❌ utility 被压死（静默） |
| 该属性在 scoped CSS 里**没有** | ✅ utility 生效 |

**⇒ 迁一个元素到 utilities 时，必须把 scoped CSS 里对应的那条规则删掉。**
这不是叠加，是 1:1 替换。只在「没有并存」的前提下 utility 才能活。

> 这同时也是「接入零视觉变化」的**机制**：老 CSS 无层 ⇒ 永远压过 utilities
> ⇒ 不可能因接入而改变外观。（实测：全页 279 个节点 0 差异；截图 md5 完全相同）

#### 其他三条硬约束

1. **不引 preflight**。实测 **277/279 个节点被洗**（`html{line-height:1.5}` 撞上
   `app.css` 的 body 没设 `line-height` ⇒ 13px×1.5=19.5px 全站行高被撑开）。
   详情见 `src/tailwind.css` 里那行被注释掉的 import 及其上方说明。
2. **token 的值不搬家**。`@theme` 里全是 `--color-pane: var(--pane)` 这种**引用**，
   不是把值抄一份。搬值 = 两份事实源 = 改一处忘另一处的经典病。
3. **`--font-*` / `--shadow-*` 这两组没映射**。它们跟 Tailwind 的命名空间同名，
   写 `--font-sans: var(--font-sans)` 就是自我引用（变量引用自己 = 无效值，静默失效）。
   所以暂时没有 `font-sans` / `shadow-card` 这类工具类可用。

---

## 7. 多语言（i18n）⭐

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

## 8. 交付前（前端部分）

```bash
cd crates/legion-webui
npm run typecheck        # 类型（⚠️ 不等于 Svelte 编译，见下）
npm test                 # 纯函数单测
npm run check:tokens     # 四条：色值 / 间距 / 圆角 / 裸元素
npm run check:gates      # ⚠️ 闸门自己的负向验证（改闸门才必跑）
npm run check:i18n       # 硬编码文案
npx svelte-check         # ⚠️ 这条 tsc 替代不了
```

### ⭐ 改闸门的人必看：`check:gates`

`check:tokens` 现在管四条（2026-11-11 起，#386 Phase 0）：

| 闸门 | 机制 | 基线文件 |
|---|---|---|
| 色值 | **硬规则** | — |
| 间距 | 基线制 | `spacing-baseline.json` |
| 圆角 | 基线制 | `radius-baseline.json` |
| 裸元素 | 基线制 + `src/lib/ui/**` 豁免 | `bare-elements-baseline.json` |

⚠️ **改了 `check-tokens.mjs` 就必须跑 `check:gates`。**

理由是这个脚本自己被坑过两次（都在它的文件头里）：

1. 第一版没锚行首 → 扫了 6514 行却报通过，实际一条都没匹配上
2. 加裸元素时前瞻写了 `(?=[\s/>])` 没加 `|$` → **多行标签全漏了**
   （TodoPanel 数出 7 个，真实 29 个）

⇒ 判据：**一条闸门如果没被验过「违规会红」，它的绿不构成任何证据。**
`check:gates` 用 14 条断言把「违规红 / 合规绿」都钉住，并已进 CI。

⚠️ **欠债变少时**要重生基线：`npm run token:baseline`（三个文件一起重生）。


⚠️ **`npm run typecheck` 过了 ≠ Svelte 编译通过**（实测踩过两次：`bind:value` 用法错、
删代码时误删函数，`tsc` 都不报，`svelte-check` 才报）。改 Svelte 组件后**必须跑 svelte-check**。

### 8.1 ⚠️ 在 Windows 上：闸门报红先怀疑闸门自己，别急着改代码

**症状**：`check:i18n` 报「发现 331 处硬编码 UI 文案」，但列出的文件是
`lib\i18n\messages\zh.ts`、`lib\todo\mock.ts`、`lib\components\ManagersPanel.svelte` ——
**这些全在 `EXEMPT_FILES` 豁免表里**。

**根因（2026-10-25 实证）**：

```js
const rel = relative(SRC, file);     // Windows: "lib\i18n\messages\zh.ts"（反斜杠）
EXEMPT_FILES = ["lib/i18n/", ...]    // 豁免表全是正斜杠
rel.includes("lib/i18n/")            // ❌ 永远 false
```

⇒ **整个豁免机制在 Windows 上完全失效**，把所有豁免文件的中文都报成"硬编码"。
实测 331 处**全是假阳性**（250 处来自消息表本身 —— 消息表当然是中文！）。

**判据：先 stash 掉自己的改动在干净基线上对跑，看数字变不变。**

```bash
npm run check:i18n 2>&1 | grep -oE "发现 [0-9]+ 处"   # 基线
git stash -u && npm run check:i18n ... && git stash pop
```

- 基线也红 ⇒ **是闸门的问题，不是你的**（别改代码去"修"它）
- 你的改动让它 +2 ⇒ 先看清这 2 处**是不是真的在你改的组件里**（用
  `grep -i <你的组件名>` 精确筛，别用行号 comm 对比 —— 你加注释会让行号整体位移，对比失真）

**修法**：`relative(SRC, file).split("\\").join("/")` 归一化。
`check-tokens.mjs` 里同一处 Windows 坑的注释早就写着「这两个闸门在 Windows 上从来没真跑过」——
**2026-10-25 是第一次实证**。

⚠️ **别默默绕过它**（`--force` / 无视报错）。假阳性会让人习惯性无视闸门 ⇒ 劣币驱逐良币，
将来真问题也看不见了。修闸门是一行的事，比养成坏习惯便宜。

### 8.2 `npm run dev` 起不来：`EACCES ::1:1420`

**症状**：`Error: listen EACCES: permission denied ::1:1420`，但 `netstat` 看 1420 **没人占**。

**根因**：Win10/11 的 Hyper-V / WSL 会**动态保留**一段 TCP 端口，落在里面的端口
绑定直接 EACCES，且**不表现为"被占用"**。查：

```bash
netsh interface ipv4 show excludedportrange protocol=tcp
# 实测这台机器： 1372 – 1471   ← 1420 正好在里面
```

**对策**：换端口，别去改系统保留段（会影响 WSL/Hyper-V）：

```bash
npm run dev -- --port 5201 --host 127.0.0.1
```

⚠️ 这是**机器环境问题，不是代码问题** —— PR 里如实写清，别让人以为是你的改动弄坏了 dev server。
⚠️ 但也别默不作声：如果你改了端口，**别人按文档敲 `npm run dev` 会撞同一面墙**，
至少告诉对方你用了哪个端口验的。

### 8.3 验 `:hover` / `:focus` 这类伪类，必须用真鼠标

**合成事件测不出 `:hover`** —— CSS 伪类由浏览器的**命中测试**驱动，
`el.dispatchEvent(new MouseEvent('mouseover'))` 和 `el.click()` 都绕过那一层。
实测栽过（2026-10-19）：功能全坏而测试全绿。

**做法**：CDP `Input.dispatchMouseEvent` 的 `mouseMoved`（**连节点中心坐标**，不是元素引用）：

```js
const r = el.getBoundingClientRect();
await send("Input.dispatchMouseEvent", {
  type: "mouseMoved", x: r.x + r.width / 2, y: r.y + r.height / 2, buttons: 0,
});
await sleep(150);   // 给浏览器一帧去应用 :hover
const cs = getComputedStyle(el);   // 再读 computed style
```

配套**必须做负向验证**：故意把规则写坏（比如边框改成跟原值一样），
确认检测**如实报"没变"** —— 否则你测的是恒真断言。

---

## NOTE

- **2026-11-10（⚠️⚠️ 管道吞掉闸门的 exit code —— 我因此把红的当成绿的）**：

  跑闸门时写了：

  ```bash
  npm run check:tokens 2>&1 | tail -3    # 看到警告文字，以为通过了
  echo "EXIT: $?"                        # ← 这是 tail 的退出码，恒为 0！
  ```

  **管道里 `$?` 是最后一个命令（`tail`）的**，不是 `npm` 的。
  于是闸门明明红了（`check:tokens` 报了两条 ❌），我 `tail -3` 只看到末尾的
  💡 提示，判定「通过」，推上去 CI 当场红。

  ★ **判据：闸门绿不绿只看 exit code，不看输出好不好看。**
  ```bash
  # ❌ 吞掉
  npm run check:tokens 2>&1 | tail -3
  # ✅ 先落盘再判
  npm run check:tokens > /tmp/tok.txt 2>&1; echo "EXIT=$?"; tail -20 /tmp/tok.txt
  # ✅ 或要管道时用 PIPESTATUS（bash）—— 但落盘更省心，还能事后翻全文
  ```
  ⚠️ 而且我 `tail -3` 只看了 3 行，**把中间的 ❌ 整段截掉了** ——
  闸门输出是「结论在最后、明细在中间」，**只 tail 尾部恰恰会漏掉结论**。

  同族（同一轮踩的）：改完 `<style>` 后 `head`/`tail` 截断看输出、
  用 `grep -c` 得到 0 就以为「内容没落地」（实际是查询串漏了反引号/星号）。
  ⇒ **「我看了输出」≠「我看全了输出」。**

- **2026-11-10（闸门按行匹配要剥注释 —— 假绿和假红是同一个病）**：

  `check:tokens` 的 `COLOR_RE = /#[0-9a-fA-F]{3,8}\b/` 直接匹配**整行**（含注释）。
  我在 CSS 注释里写 `（v17 / #321）` —— **`321` 全是十六进制字符**
  ⇒ 被当成 **3 位 hex 色值**，一个 PR 里 13 处 issue 号注释全报「硬编码颜色」。

  这是 skill 里已记过那个 bug 的**镜像**：
  | 方向 | 形态 | 后果 |
  |---|---|---|
  | 假绿（记过） | 注释里的 `.hljs-operator` 被算成「已定义」 | 白名单形同虚设 |
  | **假红（这次）** | 注释里的 `#321` 被算成「hex 色值」 | 正常写法被拦 |

  ★ **判据：凡是「按行做文本匹配」的闸门，都必须先分清「注释」和「代码」。**
  修法（已落地）：加块注释状态机，匹配用 `codeOnly`、报告仍用原文 `line`。
  ⚠️ **故意不处理 `//`** —— CSS 的 `url(http://…)` 会被误切；CSS 本来也没有行注释。

  ⚠️⚠️ **动了闸门就必须做负向验证**，否则你没法区分「修好了」和「把它弄瞎了」：
  ```bash
  # 故意注入一个真违规，看它红不红
  #   border-color: #ff0000;  +  margin-top: 13px;
  # 期望：EXIT=1，两处都被检出 → 剥注释没削弱检查能力
  # 还原后再跑：EXIT=0、0 处残留
  ```

- **2026-11-10（响应式稿 v17，三个测量陷阱 + 一条通用判据）**：

  ① ⚠️⚠️ **「不溢出」不等于「没问题」** —— 这是本轮最值钱的一条。
  工作台被挤成 60px 纸条时，`overflowX = false`、`scrollWidth === clientWidth`、
  没有滚动条、断言全绿。**它在指标上是完全健康的，只有人的眼睛看得出坏了。**
  ⇒ **判据：弹性布局被压缩时，`overflow` 是最后才报警的那个指标。**
  要查「被静默压扁」，得直接量**子元素的实际尺寸**，而不是量容器有没有溢出：
  ```js
  // ❌ 只验这个 = 永远绿
  el.scrollWidth > el.clientWidth
  // ✅ 量真正该有尺寸的东西
  getComputedStyle(grid).gridTemplateColumns   // "60.86px 60.36px 60.85px" ← 露馅
  cards.map(c => c.getBoundingClientRect().width)
  ```
  同族：`flex: 1 1 0` / `1fr` 这类「可压缩」的布局，**压到多窄都不会报错**。

  ② ⚠️ **量 `transition` 属性时，点完立刻量读到的是旧值。**
  点「收起左栏」后马上读 `getBoundingClientRect().width` → 得到 **236**（改前的值），
  一度以为有 bug。真相：`class` 和 inline style **立即变了**，但**实测宽度要等过场结束**（250ms）。
  ```js
  btn.click();
  snap();                    // class="sidebar rail" flexBasis=56px  实测=236  ← 旧值
  await sleep(250); snap();  // class="sidebar rail" flexBasis=56px  实测=56   ← 到位
  ```
  ⇒ 验证过渡时**分开量两样东西**：声明值（class/style，立即） vs 渲染值（rect，过场后）。
  ⚠️ 这条是我反复犯的老毛病的新马甲：**把「当下的观察」当成不变量**。

  ③ ⚠️ **抖动（防抖）测试的对照必须同一口径。**
  验死区时我先算「有死区」用 pill 完整文字（`"中档 · 展开+抽屉"`），
  再算「无死区」用短名（`"中档"`）⇒ 两者永远不等 ⇒ 假 `flips=1`。
  **修法：两侧都取同一个字段**（这里统一 `.slice(0,2)`）。
  ⇒ 泛化：**负向对照和正测必须走同一个取值函数**，否则你比的是格式不是行为。
  正确结果：门槛附近抖 40 次 → 有死区 **0** 次翻转 / 无死区 **40** 次 —— 这才叫证明了它挡得住。

  ④ **断点数字要「算出来」，不要「拍出来」**（判据见 `docs/design/main/v17`）：
  先量每栏的最小可读宽度（实测 236 / 375 / 375 / gutter 5），门槛由加法得出
  （`236+5+375+5+375=996`）。这样别人问「为什么是 996」时有答案，
  而且改一个常量整条链跟着对。⚠️ **别引入第二套数字**：v16 已经定过的门槛，v17 原样沿用。

  ⑤ **弹性栏内部要响应的不是窗口，是它自己**：`flex-basis` 可拖的栏（工作台）
  用媒体查询必然错位 —— 窗口很宽但栏被拖窄时，媒体查询不会触发。**用 `@container`**。
  实测现状：全项目 `@media` 5 处**全是 `prefers-reduced-motion`**，`@container` **0 处**。

- **2026-10-26（markdown 渲染 / 代码高亮，一天踩了 5 个静默坑）**：

  ① ⚠️⚠️ **`var(--x)` 引用了不存在的 token ⇒ 整条声明静默失效**。
  `bubble.css` 写的 `border: 1px solid var(--border-subtle)`，但 `app.css` 里**没这个 token**
  ⇒ 计算值阶段整条失效 ⇒ 浏览器回退 `border-style: none`。
  实测：代码块 `borderStyle: "none"` / 背景 `rgb(16,16,21)` **跟消息区一模一样** ⇒ 一点边界都没有。
  **`check:tokens` 抓不到**（它只查字面量，不查"引用了不存在的 token"）。
  ⇒ 体检手法：`src/` 下所有 `var(--x)` 逐个对 `app.css`，无输出才算过（一次性也值得做）。

  ② ⚠️ **别凭记忆列 hljs 的 class**。我列了一堆，漏了 `tag`/`name`
  ⇒ **HTML 代码块整块看起来没高亮**（`<div>` 全是正文色），不报错、测试全绿。
  ⇒ 正解是**对差集**（已做成闸门 `npm run check:hljs`）：各语言喂样本 → 收集真实产出的 class
  → 对 CSS 实际定义的 → 差集必须空。**加语言时漏了会红。**

  ③ ⚠️ **测一种语言 ≠ 测高亮机制**。我只测 typescript（用 keyword/title/params），
  没测 HTML（用 tag/name）⇒ 漏配 CSS 也全绿。测试要跨语言采样。

  ④ ⚠️ **vitest 把 CSS 文件 stub 成空字符串**（实测 `?raw` 和 `import.meta.glob` 都 `length: 0`）。
  ⇒ 任何"要读 CSS 文本"的检查**只能放 `scripts/*.mjs`**，不能放 vitest。

  ⑤ ⚠️ **检查脚本自己也会错**：第一版 `grep -oE "\.hljs-[a-z_-]+"` 扫 CSS，
  **把注释里写的 `.hljs-operator` 也算成"已定义"** ⇒ 白名单形同虚设、假绿。
  修法：先剥 `/* … */` 再抽。
  ⇒ 同族：`check:i18n` 在 Windows 上因路径分隔符豁免全失效。
  **闸门报绿不代表它验了东西 —— 新加的每条检查都要先让它红一次。**

  ⑥ **验证 UI 要写最小挂载页，别远征操作主界面**（踩过第二次）。
  改 code 块样式时，我一开始在 dev 面板里点来点去（进得去出不来），
  正解是 `code-probe.html` + `src/code-probe.ts`：引**真的** `app.css` / `bubble.css`，
  调**真的** `renderBubbleMarkdown()`，页面上直接打印 computed style。
  ⚠️ 而且查证页**不能自己补 token / 不能自带对比底色** ——
  我补了 `--border-subtle` 把待查的 bug 掩盖了；把 code 块放进橙底用户气泡
  （assistant 是**没有气泡**的）就自带对比、看不出真问题。
  **查证环境必须跟真环境同形，否则验的是别的东西。**

  ⑦ **观感和数据矛盾时，先怀疑自己的眼睛**。截图看着"完全没颜色"，
  computed style 说 `rgb(198,120,221)`。取像素：`(187,126,215)` = 紫。
  原因是截图 2x DPR，缩略图上紫色不明显。**用脚本取像素，别用眼睛下结论。**

- **2026-10-25**：新增 §8.1 / §8.2 / §8.3 三个 Windows 实战坑（#14 勾选圈 hover 沉淀）。
  一句话：**闸门报红先怀疑闸门自己**（`check:i18n` 因路径分隔符在 Windows 上豁免全失效，
  331 处全是假阳性）· **1420 被 Windows 保留段挡住**（`EACCES` 但 netstat 没人占）·
  **验 `:hover` 必须真鼠标**（合成事件绕不过命中测试）。
  ⚠️ 三条的共同点：**"报错了"≠"我做错了"**，先分清账挂在哪。

- **2026-10-18**：新增 §3.5「数据源还没有时怎么把界面做对」（账户域沉淀）。
  一句话：**界面先行不是先做个假的** —— `null` 不冒充 0、模型只存事实
  （三态推导）、core 留一个 `current()` 当唯一接入口。**好看的假数据比空界面危险。**
- **2026-10-18**：**别凭设计稿猜 token 名**。写账户条目时用了 `--fs-small`
  / `--fs-micro` / `--r-full` / `--shadow-strong` 四个**不存在**的 token
  （设计稿是独立 HTML，自己定义了变量，跟 `app.css` 不是一套）。
  ⇒ 落地时**逐个 `grep` 确认存在**，再用 `check:tokens` 兜底。

- **2026-10-17**：本文从 `AGENTS.md` §1–§2 拆出（293 行，占原文 43%）。
  判据：**"做这类活才需要"的知识不该每轮都读**。
  AGENTS.md 只留一行铁律 + 指向本文。
- **2026-10-17**：`typecheck` 过了 ≠ Svelte 编进过。踩过两次，都是 `tsc` 不报、`svelte-check` 才报。
- **2026-10-17**：改过 `npm install` 后必须重启 dev server（删 `node_modules/.vite`），
  否则会出现"旧代码的错误遮罩"这种幽灵问题。

- **2026-10-25（伙伴 v2 落地，一天反复栽的三样）**：
  ① ⚠️⚠️ **macOS 的「 2」副本文件今天咬了三次** —— 一次混进 commit（`git add -A`
  把 `shutdown_contract 2.rs` 带上去）、一次让 `tsc` 报 `Cannot find type
  definition file for 'chai 2'`（`node_modules/@types/` 里有 10 个副本）、
  一次让 **CI 的 fmt 报假错误**（`$files` 不加引号 → 文件名带空格被切成两个不存在的路径）。
  ⇒ **提交前必看 `git status` 全貌**；本地 typecheck 报「找不到 xxx 2」先清
  `find node_modules -name "* 2" -type d -exec rm -rf {} +`。
  ⇒ 泛化：**文件名可以含空格/换行/引号，处理文件名永远用 `-z`/`-0`，
  连「按换行符分隔」都不安全。**

  ② ⚠️ **通用类名会撞车**：我定义了全局空态 `.empty{padding:48px 0}`，工牌里也用了
  `.bc-nick.empty` ⇒ 那 48px 上下内边距**一起加到工牌上**，每张卡被撑高 96px。
  同一天还撞了 `.tag`（待办列表的标签 vs 评价 chips，测试选择器抓出一堆「以后」）。
  ⇒ 组件内类名加前缀（`.bc-*` / `.chips-*`），**`empty`/`none`/`on`/`tag` 这种词尤其危险**。
  ⇒ 写 CDP 断言时用**精确选择器**（`.chips .tag` 不是 `.tag`）。

  ③ ⭐ **别自己瞎掰组件**：评价标签我第一版做成「标签列表 + 独立输入框 + 加号按钮」
  —— 四个东西拼在一起，**不是任何设计系统的模式**（煊：「感觉是我们自己瞎掰的」）。
  标准叫 **Tag Input / Chips Input**（UI Anatomy `#tag-input` / Material Chips）。
  核心契约：**标签和输入框同一外框** · Enter/逗号加 · **Backspace 空输入删最后一个**
  （官方原话 `the most-overlooked APG-aligned behaviour`，**键盘用户唯一的删除路径**）·
  点 × 删（真 `<button>` + `aria-label`）· **没有「+」按钮** · 列表用 `<ul>`。
  ⇒ 判据：**动手前先问「这东西的标准叫法是什么」**，搜到规范再写。

- **2026-10-25（工牌比例）**：`aspect-ratio` **锁死**比例，别靠内容撑高度 ——
  靠内容撑实测 252 而不是 265，比例漂成 0.659（目标 CR80 54:86 = 0.628）。
  ⇒ 领一条：**「看起来差不多」的比例，量出来就能发现是错的。**
  同理：大工牌 `300 × 478`，脸区 `flex:1` + 垂直居中，否则标准比例下**下半空 180px**。

- **2026-10-25（滚动容器）**：`.main` 是 `overflow:auto` 时，**footer 会被内容推走**
  （用户要滚才看见提交按钮）。正解：包一层 `flex column` + 内层 `.scroll{flex:1;
  min-height:0; overflow-y:auto}` + `.foot{flex:0 0 auto}`。
  ⚠️ 另：`position: sticky` 在 `overflow-y:auto` 容器里会把**下面的说明文字裁掉一半**
  —— 内容不高时直接去掉 sticky。

- **2026-10-25（一个值两个事实源 · 现场版）**：`PartnersSection` 自己调
  `ipc.call("listAgents")`，而左栏读 store ⇒ 创建完只刷新自己那份，**左栏不更新**
  （用户看到「创建成功但主界面没这个人」）。
  ⇒ 修法：store 存**原始形状**（`profiles`），`agents` 从它**派生**，
  创建完调一次 `wb.loadAgents()`，**一处刷新两处都更新**。
  ⚠️ 同类：`avatarOf` 必须在 `model.ts` 里**共用一份**，别在别处写 `name[0].toUpperCase()`
  —— 那样「er」显示「E」而主界面显示「er」，**同一个 agent 两个样子**。

- **2026-10-25（渲染 vs 描述）**：给 agent 拼 system prompt 时，
  **「你是谁」（身份+个性）和「怎么做事」（回答简洁、准确）要分开** ——
  混成一句将来拆不开。且**没设个性就不提这一段**，绝不编默认值
  （那等于平台替它决定「你是谁」）。
