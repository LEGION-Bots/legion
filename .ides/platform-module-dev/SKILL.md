---
name: platform-module-dev
description: **给 legion 加一个「平台模块」（我的待办 / 我的日程 / 资料库 / 定时任务 / MCP / Skills）的完整开发指引** —— SQLite → core 仓储 → IPC → 界面全链路。⭐⭐**三个最容易栽的**：Tauri 参数名不能转 snake_case（`Option` 静默变 None）· **合成事件 ≠ 真交互**（真实点击下输入框闪退）· **数据变更 → 界面刷新**（Rust emit `domain:changed`，全量刷新但**不许打断用户**：抽屉/草稿/焦点都不能丢）。**触发场景**：要做/改平台模块的界面、要动 `PlatformPanel.svelte` / `platform/registry.ts` / `App.svelte` 主区域分支、要给模块加「数据变了通知前端刷新」、或遇到「面板底部一大片空白」「图标没出来」「agent 改了数据但界面没变」时 load。
---

# 平台模块开发指引（legion）

> 2026-10-18 沉淀。「我的待办」是第一个真实现，全链路跑通了：SQLite → core → IPC → 界面。
> 接下来还有 5 个模块照这个来 —— **别自己发明形状**。

---

## 0. 先分清三个东西（混了就做错）

| | 是什么 | 谁消费 | 例子 |
|---|---|---|---|
| **平台工具** | 给 **agent** 调的能力（provider 注入，非 MCP） | agent | `legion_show` / `legion_account` |
| **平台模块** | 给 **人** 用的管理界面 | 用户 | 我的待办 / 资料库 |
| **工作台** | 会话内的 MCP app（iframe） | 用户 + agent | 侧栏挂载的第三方 app |

→ 平台工具看 `platform-tool-dev`。**本文只讲平台模块。**

⭐ 判据：**点了是「替换主区域」还是「弹窗」** ——
设置 = 改配置、改完就走 ⇒ **覆盖层**；
平台模块 = 管理我的东西、得待着 ⇒ **整个 stage 替换**（v9 设计稿定的）。

---

## 1. 五步落地（顺序别乱）

```
① core：domain 类型 + 迁移 + 仓储（有单测）
② IPC：contract.ts → mock → tauri command
③ 前端纯函数：model.ts（分组/排序/文案推导，有单测）
④ store：薄薄一层，调 IPC + 接 $state
⑤ 组件：PlatformPanel 外壳 + 内容
⑥ 注册表：platform/registry.ts 加一行
```

**① 和 ③ 是同一件事的两半**：core 那份管「数据怎么存」，前端那份管「界面怎么摆」。
判据：**能写成纯函数的一律别放进组件** —— 放组件就只能点着看，写不出单测。

---

## 1.5 ⭐ 符号语义：`#` = 作者，`@` = 归属

**界面上一旦出现「人 + 符号」，只用这两个，不许自造图标或颜色。**

| 符号 | 语义 | 读作 |
|---|---|---|
| `#` | **作者** —— 谁记的 / 谁写的（`createdBy` / `author`） | 「这是**谁的**东西」 |
| `@` | **归属** —— 派给谁 / 谁负责（`assignee`） | 「派给**谁去做**」 |

⭐ 通用判据：**用符号自带的语义，别自造。** `@` 在全世界都是「指派」
（Twitter / GitHub / Slack）—— **用户已经会了，不用教**。
图标和颜色都得先定义一遍、信息量还一样：试过「首字方块」（CJK 名读成「阿阿呆」）
和「图标 + 彩色 pill」，都推翻了 —— **别重来**。

**落地三条：**
1. **"谁写的"永远用 `#`**，别照列表行的形状抄成 `@`（会让用户以为"派给我了"）。
   ⚠️ 改代码时**全局搜 `class="sig"`**，别只看手里那个文件。
2. **作者 == 归属时只画 `@`**（谁负责更重要），否则每行都是「#煊 @煊」。比较前先归一。
3. **标签永不加 `#` 前缀**（`#设计稿` 会和 `#煊` 分不清）—— 靠 pill 形状区分。

**唯一的高亮**：`@当前用户` = 蓝，其他全灰。判据：**一屏里只有一类东西配拥有颜色 ——
"这条要我现在动手"**。⚠️ `.me` 属于**人名本身**，所以「我」在 `#` 位时也要蓝。

---

## 1.6 ⭐ 形态承载交互性：静态 card 用竖条

**判据：不用点，看一眼就知道能不能点。**

| 是 | 长什么样 | 例子 |
|---|---|---|
| **可互动** | 圆角 + 底色 + 边框（原来的样式） | 待办条目、列表项、按钮卡片 |
| **纯展示** | 上面那套 **+ 左侧竖条** | 笔记、聊天消息、审计日志、错误卡片 |

原来两者长得一模一样，但一个可点、一个纯展示 —— **用户得试一下才知道**。
竖条是**只读标记**：它说「这条只是给你看的」。

**三条必守：**
1. **用 `border-left`，不要另开伪元素** —— 同一件事两个盒模型属性表达，改了 A 忘了 B 就是漂移。
2. **3px，不是 2px** —— 2px 在低分屏上会被看成"普通卡片边框"，读不出是色标。
3. **颜色可以再承载一个维度，但要写死**：
   有无竖条 = 静态 vs 可互动；颜色 = 归属（`--info` 蓝 = 我 / `--border-strong` 灰 = agent）。

⚠️ **别跟"引用"抢竖条**：markdown 引用块的左竖条 = 「这是在引述别人的话」，
跟"不可互动"会撞 ⇒ 将来做引用**另找特征**（缩进 / 灰底 / 引号图标）。

⚠️ **别叠加第二层"静态"信号**（header 底色横带 / 细线）：竖条已经承担了职责，
重复表达会让十几张卡片每条顶一条带子，整个面板显得碎。

---

## 1.7 ⭐ 「新增一块真肉」的六步（先判要不要搬）

⚠️ **第 1 步不做，后面五步全是白付的** —— 纯搬运换来的是 IPC + 编译时间，零收益。

1. **先问：前端真做不到吗？** 能做到的**一律不搬**。
   做不到的才搬，只有四类：**文件系统边界 · 进程内多实例 · 权限 · 真连接**。
2. **`legion-core` 定类型 + port trait** —— `domain/` 放纯类型，`ports.rs` 定接口；领域对象不碰具体实现。
3. **写实现 + 单测** —— `cargo test -p legion-core` 必须**不依赖 Tauri** 就能过。
4. **壳里加一个 command 转发** —— **只准转发，一行业务判断都不许有**。
5. **前端三步走**：`contract.ts` → `mock-adapter.ts`（**TS 会强制你补**）→ 真命令。
6. **实测**：`cargo run -p legion-core --example <手验工具>` 看真数据 + 快通道里看 UI。

> 和第 1 节的「五步落地」不是一回事：**那五步是「已经决定要做了怎么落地」，这六步是「先判这件事该不该做」。**

---

## 2. ⭐ 外壳：PlatformPanel（六个模块共用）

```svelte
<PlatformPanel title={t().todo.title}>
  <!-- 内容根元素给 flex:1; min-height:0 就能撑满 -->
  <div class="tbody">...</div>
</PlatformPanel>
```

### 两条硬约束（只给内容区）

1. **左内边距 18px**（跟标题文字对齐）
2. **自己滚**，标题栏不滚

### ⚠️⚠️ 一条会让布局塌掉的坑

`PlatformPanel` 的 `.panel-body` **必须是 `display:flex; flex-direction:column`**。
不是 flex 容器 ⇒ 模块内部所有 `flex:1` 静默失效 ⇒ 内容只按自身高度长，
**底部一大片空白**（实测：面板 817px、内容区只有 388px，而且不报错）。

### ⭐⭐ 输入区：**照抄聊天输入框**，别自己造一套（2026-10-18 煊定）

**判据：同一个 app 里「输入 + 提交」不该有两套长相。**

参考 `ChatPane.svelte` 的 `.composer` / `.input` / `.round.send`：

```css
/* 输入：无边框、背景透明 —— 融进面板底色，不做"框里的输入框" */
.compose input { border: 0; background: transparent; outline: none; }
/* 提交：圆形按钮（--sz-round 26px），内容是 ↑ */
.round { border-radius: 50%; border: 1px solid var(--border); background: var(--sunken); }
.round.armed { background: var(--accent-soft); border-color: var(--accent-line); color: var(--accent); }
.round:disabled { opacity: .4; cursor: default; }
```

⚠️ **按钮必须真能点**（它是 Enter 的鼠标版）—— 一个点了没反应的按钮是欺骗。
Enter 的提示放 `title`，不占视觉位置。

### ⚠️ 上下留白要对称（煊指出「下面比上面空得多」）

**规则：留白只归一处** —— 全放在 `.compose` 上（`margin-top` + 上下 `padding`），
滚动容器和看板容器**都不给 padBottom**。

⚠️ 两个方向都踩过：
- **两处都留** ⇒ 叠成 42px（`cbody` 18 + `compose` 24），视觉重心下坠
- **一处都没留** ⇒ 看板那些**有实底的列**贴死分隔线，显得挤

正确值：`margin-top: 12` / `padding: 12 … 16`。

### ⚠️ 装饰性按钮不能太淡

「提示型」按钮（比如新建输入框的 ↑）**主要作用是被看见**。
`opacity: .4` 在深色面板上几乎不可见 ⇒ 提示失效，等于没做。
取 `.55`：比激活态暗、但轮廓清楚。

### ⭐ 新建用「底部常驻输入框」，不用按钮（2026-10-18 煊拍板）

**判据：新建是「持续输入」的行为，不是一次点击。**

- ❌ 点「+ 新建」→ 出现输入框 → 填 → 关：把「加一条」变成一次**模式切换**
- ✅ 底部常驻一个输入框：随时能加（Todoist / Things 的手感）

配套三条：
1. 输入框放在**滚动容器外面**（固定在底部），滚列表时它不动
2. `Enter` 提交、`Esc` 清空
3. ⚠️ **提交后保持焦点** —— 连着录好几条是常见动作

### ⚠️ 不要再套一层卡片

`stage` 本身已经是浮起的 card（`--shadow-card`），再套一层会「卡中卡」，视觉上塌。

### ⚠️ 两层头部怎么分工（v10 设计稿定的）

```
PlatformPanel 标题栏（42px）  ← 只放模块名「我的待办」
内容区头部（各模块自己画）     ← ● 色点 + 当前项名 + 计数 + ⭐操作（筛选/新建）
```

**操作放内容头，不放面板头。** 放面板头会让「+ 新建」被 `flex:1` 推到最右边，
离它作用的内容很远 —— 那是错的，不是风格问题。

---

## 3. ⭐ 注册表路由（别写 if 树）

```ts
// src/lib/platform/registry.ts
export const platformModules: PlatformModule[] = [
  { id: "todo", component: TodoPanel },
];
export function moduleFor(id: string): Component | null { ... }
```

```svelte
<!-- App.svelte：判断顺序必须是这个 -->
{#if activeNav === "dev"}          ← 调试面板
{:else if 设置覆盖层}
{:else if activeModule}            ← 查表命中 ⇒ 替换 stage
{:else}                            ← 默认：聊天 + 工作台
```

判据：**加第七个模块只改 registry 一行**，不动 `App.svelte`。

⚠️ **没做的模块不要登记**（不登记「灰条占位」）—— 点了出现空白面板比「点不动」更让人困惑。
不在表里的 nav id 自然 fallback 到 stage。

---

## 3.5 ⭐⭐ 折叠（accordion）和视图切换（tabs）不是一回事

**这条是踩了坑才定的，做树形/分组导航必看。**

曾让「点分组 = 进看板视图」，跟「点分组 = 展开」抢同一个点击 ——
因为把**容器**当成了**可进入的实体**。

业界答案一致（Carbon / UX 原则 / Todoist / WAI-ARIA tree）：
**accordion = 同一个流里展开收起，tabs = 视图之间切换，不该塞进同一个元素**；
折叠天生是"左右键"语义，不是"进入"。

**落法：**

```
分组行（整行可点）  → 只做展开/收起（箭头用 ::after 画在最右）
列表行（整行可点）  → 选中
内容区头部         → [列表 | 看板] 切换
```

⚠️ 视图切换**只在"选中的是个实体"时出现**，且**不重新拉数据**（同一批 items 换个画法）。

⚠️ 判断「谁是实体」：**能被"进入"的才是**。组只是容器（一堆列表），不是页面。
反过来问：如果点它会切换视图，那它就变成实体了 —— 这就是过度设计。

---

## 4. store 放什么、不放什么

| 放 store（`.svelte.ts`） | 放组件（`$state`） |
|---|---|
| 选中项 / 筛选 / 滚动位置 | 输入框内容 / 展开收起 / hover |
| 从 IPC 拿到的数据 / 加载态 / 错误 | —— |

⭐ **判据：切走再切回要不要回到原处？** 要 ⇒ store。
（组件卸载会丢 `$state` —— 这是「点 agent 回聊天、再点回来」时暴露的坑。）

⚠️ **一个状态表达三种视图**，别拆两个 store：

```ts
type Selection =
  | { kind: "smart"; view: ... }   // 智能视图
  | { kind: "list"; id: string }   // 列表视图
  | { kind: "group"; id: string }; // 看板视图
```

拆成 `selectedList` + `selectedGroup` 一定会同时有值。

---

## 4.5 ⭐⭐ 数据变更 → 界面刷新（2026-10-21 立，todo 首次落地）

> 煊：「有副作用的 action 应该会触发业务层发出消息，供表现层订阅刷新自己。」
> 「以后所有平台模块都涉及界面刷新。」

### 为什么必须**跨进程**，不能只用前端事件总线

**先判断数据住哪**，这决定走哪条路：

| | `legion_theme`（已删） | `todo` |
|---|---|---|
| 数据住哪 | **前端**（DOM / localStorage） | **Rust**（SQLite） |
| 改的人 | 前端 | 执行体在 Rust |
| 前端 `lib/events/bus.ts` 够得着吗 | ✅ | ❌ **够不着** |

⇒ **数据住 Rust 的模块必须走 Tauri emit**，前端总线救不了。

⚠️ 忘了做这件事的后果不是报错，而是：**「agent 说它改了、用户看不见」——
比没做还糟。**

### 三处（缺一条就断）

```
① Rust   src-tauri/src/change_events.rs
          emit_domain_changed(app, "todo", ChangedBy::Agent)

② 契约   lib/ipc/contract.ts 的 Events
          加 domain:changed  ← ⚠️ 只有这一条通用的，别每域开一条

③ 前端   lib/platform/change-wire.ts
          HANDLERS 表：哪个域 ⇒ 谁刷新
```

**Rust 侧统一收尾**（12 个写命令别各写一遍）：

```rust
fn notify_after<T>(app: &AppHandle, r: Result<T, String>) -> Result<T, String> {
    if r.is_ok() { change_events::todo_changed(app, ChangedBy::User); }
    r
}
// 每个写命令：notify_after(&app, todo::xxx(...).map_err(err))
```

⚠️ **必须挤成一个函数**：手写 12 遍 `if ok { emit }` ⇒ **一定会漏一个**。
漏了不报错，只表现为「用户改了但界面没变」，而且**只有真环境看得见**（mock 不走 Rust）。

### ⭐ 加一个新的平台模块 = 三步

1. `contract.ts` 的 `PlatformDomain` 加一项（如 `"mail"`）
2. `change-wire.ts` 的 `HANDLERS` 加一行
3. Rust 改完数据调 `emit_domain_changed(app, "mail", …)`

**事件契约本身不用改** —— payload 里带了 `domain`，前端按它分发。

### ⚠️ 为什么"全量刷新"而不是"增量更新"

判据（煊）：**「数据量很小，直接刷新问题不大」**。

带 `itemId` + 前端局部更新，要求前端维护一份增量逻辑 ——
**那份逻辑一旦跟真实数据漂移，就是「界面显示的和库里不一样」**，
是最难查的一类 bug。先简单，真慢了再说。

### ⭐⭐ 但「全量刷新」**不等于**「界面重来」

> 煊：「不能把用户体验打断，能够像 vue 那样动态刷进去最好。
> 如果真的是闪一下、把界面刷没了重新点开来就太糟糕了。」

**做到这点靠的是状态分离（§4），不是靠"刷新时小心一点"：**

| 住哪 | 什么 | `refresh()` 会不会动它 |
|---|---|---|
| store | `items` / `groups` / `lists` | ✅ 换掉（**这是数据**） |
| store | `selection` / `viewMode` / `openedId` | ❌ **不碰**（**这是 UI 状态**） |
| 组件 `$state` | 展开收起 / 输入草稿 | ❌ 组件不重挂 ⇒ 不动 |

⭐ **抽屉/详情记 `id` 不记对象** —— 这样 `refresh()` 换掉 `items` 后，
`openedItem`（`$derived`）**自动拿到新数据**，而不是拿一份过期快照。

### ⚠️ `refresh()` 必须做 in-flight 合并

有**两条路**会触发刷新：前端自己改数据后手动刷 + 收到 `domain:changed` 事件
（**包括自己刚触发的**）。两条同时来 ⇒ 两个 `refresh()` 并发 ⇒
`state = "loading"` 跑两遍、`items` 设两次 ⇒ **用户看到闪一下**。

```ts
let refreshing = false, refreshPending = false;
async function refresh() {
  if (refreshing) { refreshPending = true; return; }
  refreshing = true;
  try {
    do { refreshPending = false; await Promise.all([loadTree(), loadContent()]); }
    while (refreshPending);
  } finally { refreshing = false; }
}
```

⚠️ **不能直接丢掉后来的请求**：第一次在飞的查询读的是**那一刻**的数据；
丢掉可能对应更新改动的那次，界面就停在旧数据上，而且**不会自愈**。

### ⚠️ 未知域要不吞、但也不抛

`HANDLERS` 里没有的 `domain` ⇒ **打 warn**（通常是加了模块忘了登记）。
**不抛错** —— 一个域刷不了不该连累别的域。

⚠️ 但**别静默吞掉** —— 那就等于「界面永远不刷新」，而这种 bug 只有真环境才看得见。

### 验证怎么做（含一个真踩过的假阳性）

⭐ **必须用挂在 `window` 上的真实 store 实例**（`App.svelte` 里 `__TODO__`）：

```js
const { todoStore } = await import('/src/lib/todo/store.svelte.ts');  // ❌ 假的
const s = window.__TODO__;                                            // ✅ 真的
```

⚠️ **`import()` 拿到的是另一个模块实例**（Vite HMR 版本不同）⇒ 刷的数据没人看，
组件根本没动，**而 verdict 还是 ✓**。信号：`before.itemsCount` 是 0（组件明明有数据）。

**三条必验**（做完再交付）：

| 验什么 | 期望 |
|---|---|
| 抽屉开着时 `refresh()` | 抽屉还开着、还是同一条、选中项/视图/滚动都不变 |
| 抽屉开着时改数据 | 抽屉没关，内容**就地更新**（如笔记 2→3 条立刻出现） |
| ⭐ **正在编辑时 `refresh()`** | 输入框还在、**草稿还在**、焦点还在 |

单测覆盖**分发逻辑**（`makeDomainDispatcher`）：已知域调对刷新器 / 未知域不抛错但要报 /
多域不互相连累。判据：只能在浏览器里点着看的逻辑 ⇒ 该抽成纯函数。

⚠️ **端到端（Rust emit → 前端 listen）agent 验不了** —— 要真 Tauri IPC，
慢通道（macOS 人肉）。**如实说，别假装验过。**

---

## 5. 四态：空 / 有内容 / 加载 / 错误

⚠️ **空 ≠ 错误。合并等于对用户撒谎。**

| 态 | 怎么做 |
|---|---|
| 空 | 一句话说这是什么 + 一个明确的第一个动作。**不画灰色假列表** |
| 有内容 | 正常 |
| 加载 | 骨架或一行提示；**不显示计数**（还不知道几条） |
| 错误 | 如实报错原文 + 重试按钮。**绝不假装成空列表** |

⭐ 推论（做 todo 时踩过）：**数据库起不来时不要用内存库兜底** ——
那样命令会「成功返回空列表」，等于告诉用户「你没有任何待办」。
用 `Ready(Db) / Broken(String)` 这种能表达「坏了 + 原因」的状态，命令如实报错。

---

## 6. ⭐ 设计稿对齐清单（落地前逐条做）

1. **token 先 grep，再写**
   ```
   grep -n "grp-1\|grp-2" src/app.css
   ```
   ⚠️ 设计稿是**独立 HTML，自有一套 token**，跟 `app.css` 不是一套。
   我在 v10 里定义了 `--grp-1..4`，落地时**直接用了，忘了它不在 app.css 里** —— 第二次踩同一个坑。
2. **图标逐字抄设计稿**，别自己「照着写个大概」。
   我第一版写了 `"M12 7v5l3 2 / circle"`（根本不是合法 path），而且**定义了变量却一次没用**。
3. **两层头部分工**（见 §2）。
4. **容器撑满**：看板/等高列这类，父级必须是 flex 容器 + `min-height:0`，
   否则子元素的 `height:100%` 算不准（实测：三列挂在半空中）。
5. **计数必须和实际条目数一致** —— 写「6 项」但只有 4 张卡片是**谎报数据**。

---

## 7. 坑表（都是真踩过的）

| 现象 | 根因 | 修法 |
|---|---|---|
| **底部一大片空白**，内容不撑满 | `PlatformPanel` 的 `.panel-body` 不是 flex 容器 | 加 `display:flex; flex-direction:column` |
| **三列挂在半空中**（看板只有卡片高） | 滚动容器在祖先上，`height:100%` 参照的是内容高度 | 滚动下沉到内层 `.cbody`；看板模式 `overflow:hidden` |
| **「+ 新建」离内容很远** | 操作放进了面板头，被 `flex:1` 推到底 | 操作进内容头 |
| **图标没出来** | 定义了 `icons` 变量，模板没用；且 path 是残废的 | 逐字抄设计稿；写 `icons.ts` 单文件 |
| **色值校验挂了** | 用了设计稿 token（`--grp-*`）但 app.css 里没有 | 先 grep 再加 |
| **左树条目没撑满**（点击区域只有文字宽） | `.titem` 用了 `flex: 1` 但父级 `.tree` **不是 flex 容器** ⇒ `flex` 完全无效，button 退化成内容宽度 | 父级加 `display:flex; flex-direction:column; align-items:stretch`；条目用 `width:100%`；**只有分组行里的主按钮**才用 `flex:1` |
| **`{@const}` 报错** | 它必须是 `{#if}` / `{#snippet}` 的直接子元素 | 提到条件分支的第一行 |
| **左树数字比列表条数少** | `open_count` 只算 `pending`，**漏了 `doing`** | 「未完成」= `pending` + `doing`；core 和 mock 两处一起改 |
| **i18n 校验挂了** | 夹具假数据（"买猫粮"）被当成 UI 文案 | 登记进 `scripts/check-i18n.mjs` 的 `EXEMPT_FILES`；⚠️ 只豁免 `mock.ts`，组件不豁免 |
| **纯函数里写中文** | `dueLabel` 直接返回「今天」 | 改成**注入文案参数**（`labels: DueLabels`），纯函数不碰 i18n |
| ⭐⭐ **"点了没反应"**（输入框闪一下就没了） | 真实点击后**浏览器做自己的焦点转移**：click 里把 button 换成 input，原 button 没了 ⇒ 焦点被移走 ⇒ input 刚 focus 就 blur ⇒ `onblur` 触发提交（名字没变）⇒ 自动关闭。**全程 3ms，肉眼看不见** | ① 触发按钮加 `onmousedown={e => e.preventDefault()}` 阻止焦点转移；② `onblur` 加 **200ms 保护期**（刚打开就被 blur = 浏览器抢焦点，忽略）；③ `focusOnMount` 用 `setTimeout(focus, 0)` 补第二枪 |
| ⭐⭐⭐ **Tauri 里能拖、能高亮，但松手不生效** | **WKWebView 不派发 `drop`**（`dragstart`/`dragover`/`preventDefault` 全走到了，就是没 drop）。⚠️ `dragDropEnabled: false` **在 macOS 上无效** —— 那是 **Windows** 才需要的开关；macOS 的 `onDragDropEvent` 根本没实现 | ⭐ **改用 Pointer Events 自己实现**：`pointerdown` 记起点 → 移动超 5px 进拖拽（否则算点击）→ `pointermove` 用 `elementFromPoint` + `[data-group-id]` 找落点 → `pointerup` 提交。不碰 `draggable`/`dataTransfer`，跟引擎无关。⭐ **附带好处：这个能用 CDP 真实鼠标事件测** |
| ⭐⭐⭐ **命令返回 `ok:true`，但数据库没变**（或只有一半字段变了） | ⚠️⚠️ **Tauri 2 的参数名默认是 camelCase**（`#[tauri::command]` 生成的 wrapper 带 `rename_all = "camelCase"`）。我们手动把 `groupId` 转成 `group_id` ⇒ Tauri 找不到 key。**而 `Option<T>` 参数找不到时静默变 `None`**，`None` 又恰好是合法值（"移到未分组"）⇒ 不报错、返回成功、写错数据 | **别转参数名**（只转**命令名**）。判据：`Option` 参数的"缺失"和"显式 None"必须能区分 —— 分不开就改非 Option（缺失直接报错） |
| ⭐⭐ **双击改名，输入框聚焦失败**（点 ✎ 却能成） | `renaming` 一个状态**同时驱动两个输入框**（左树 `.rename-input` + 内容区 `.title-input`），两个都 `focusOnMount` ⇒ **互相抢焦点**，来回拉锯 4 次，通常标题那个赢 | `renaming` 加 `focus: "tree" \| "title"`，**只有触发源那一个**允许抢焦点，另一个完全不碰 |

---

## 8. 交付前

```bash
cd crates/legion-webui
npm run typecheck && npx svelte-check   # ⚠️ 两个都要跑
npm test
npm run check:tokens && npm run check:i18n

cd ../.. && cargo test -p legion-core && cargo clippy -p legion-core --all-targets
# 改了 src-tauri ⇒ cargo check -p legion-webui --all-targets
```

然后**快通道实测**（agent 自己能做）：
```bash
npm run dev   # 1420
```
用 CDP 断言：点 nav → 面板出现、点 list → 列表、点 group → 看板、
`?scenario=empty|error` 切场景、量 DOM 高度确认撑满。

### ⚠️⚠️ 铁律：**合成事件 ≠ 真交互**

**这是 2026-10-19 栽的一跤，代价是三个功能全部不可用而我的测试全绿。**

坏做法（我干的）：
```js
el.click()                                    // ❌ 不走浏览器焦点转移
el.dispatchEvent(new MouseEvent("dblclick"))  // ❌ 不合成真实双击链路
el.dispatchEvent(new DragEvent("dragstart"))  // ❌ 直接送达 handler，被拦也测不出
```

合成事件**绕过了浏览器的真实交互链路**：焦点转移、命中测试、拖放参与、默认行为。
于是三类 bug 结构上测不出来：

| 交互 | 合成事件测不出什么 |
|---|---|
| 点击 | **焦点转移**（→ 输入框刚聚焦就 blur 然后自闭） |
| 双击 | 两次 click 之间 DOM 是否被替换 |
| 拖放 | OS / 框架层拦截（Tauri `dragDropEnabled`） |

**正确做法**：用 **CDP 真实鼠标事件**（`Input.dispatchMouseEvent`）——
就是 `browser` 工具的 `click` action，别自己 `dispatchEvent`。

**判据**：这个功能**依赖焦点 / 拖放 / 命中测试**吗？
依赖 ⇒ 必须真实点击。只验"状态变了没有" ⇒ 合成事件够用。

### ⭐⭐ 排查法：**别只看前端日志，去查数据库**

2026-10-19 那个 IPC 参数 bug，前端日志一路绿灯：

```
commit moveList {listId, groupId: "t18dfd..."}   ← 前端明明传了
moveList returned {ok: true}                      ← 后端说成功
```

但一条命令就能看穿：

```bash
sqlite3 ~/.legion/legion.db "SELECT id,name,group_id,sort_order FROM todo_list;"
# group_id 全是 NULL，sort_order 却是 39/41
```

**判据：前端说成功 + 界面没变 ⇒ 立刻去查数据库。**
分成三种情况，一眼可辨：
- DB 变了 → 前端没刷新（渲染问题）
- DB 没变 → 没写进去（IPC / 后端问题）← **这次就是**
- DB 变了一半 → 参数错位（某几个字段没传对）

### ⭐ 破局：用 Pointer Events，让快通道能真测

HTML5 拖放在 WKWebView 里不可靠，而且**合成 `DragEvent` 测不出来**。
改 Pointer Events 之后，CDP 的 `Input.dispatchMouseEvent`（mousePressed/mouseMoved/mouseReleased）
**跟用户真实拖拽走同一条路径** —— 快通道就能真验慢通道的行为。

⇒ **遇到"慢通道专有行为"时，先想能不能换个技术实现让它变成"通用行为"**，
比"每次都要人肉验"划算得多。

⚠️ 但仍有结构上限：**Tauri 专属行为（原生菜单、窗口事件、文件对话框）快通道验不了**，
那部分必须人肉。别拿快通道的绿当交付凭据。

⚠️ **慢通道（真 SQLite + 文件系统）agent 验不了**（macOS WKWebView 无 CDP）——
那是人肉活，要明说。

---

## NOTE

> 这里只记**元教训**（"我因此改变了什么做法"），具体知识在正文，不重复。

- **2026-10-18**：从「我的待办」一天沉淀（`2f83267` → `ec0b880`）。
  ⚠️ **设计稿 token 那个坑踩了第二次**（上一版 skill 已记过）——
  说明「记住了」不等于「会检查」⇒ 所以有了 §6 的逐条清单。
- **2026-10-18**：**「我写了」不等于「它生效了」**。图标、色点、头部结构都是这个形状：
  代码里有、界面没变。⇒ 改完**在 DOM 里数一遍**（`querySelectorAll('.ic svg').length`），
  别靠「我看了一眼代码，写对了」。
- **2026-10-18**：**HMR 会让人误判**。改了 CSS 但 DOM 结构还是旧的 ⇒
  先 `location.reload()` 再断言，否则你在验上一版。
- **2026-10-21**：补 §4.5（`92fa69b`）。**两条元教训**：
  ① **照"看起来像"的经验做事，会漏掉整整一层** —— theme 住前端、todo 住 Rust，
     拿 theme 的做法做 todo 就少了跨进程那条链。
  ② ⭐ **验证工具本身会说谎** —— 用 `import()` 拿 store 验刷新，拿到的是
     Vite HMR 下的**另一个实例**，刷的数据没人看，组件根本没动，而 verdict 还是 ✓。
     信号：`before.itemsCount` 是 0（组件明明有数据）。
     ⇒ 用挂在 `window` 上的真实例（同 `__BUS__` 的做法）。
- **2026-10-21**：验证要**分段说清楚**，别混：
  「收到事件后的分发 + 刷新不打断 UI」= 快通道能验（必验）；
  「Rust emit → 前端 listen」= 慢通道，agent 验不了，**如实说**。
  拿前一段的绿当整条链路通了，就是在骗自己。
