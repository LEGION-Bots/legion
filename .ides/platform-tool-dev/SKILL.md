---
name: platform-tool-dev
description: **给 legion 加一个平台工具（provider 注入，非 MCP）的完整开发指引**（2026-10-17 沉淀；已实践 9 条（其中 legion_theme 已删，见 §12）: legion_show / legion_show / legion_account / legion_audit / legion_audit_detail / read·write·edit·bash。声明↔执行体有闸门 `tests/toolset_coverage.rs`）。含：归属判断 · 三步落地 · 三条结构性判据（界面自动生成不许改 SettingsPanel / 一个 tool 一个组件用 ToolCard 的槽 / `{#if DEV_MODE}` 只在框架层写）· ⭐ `description` 硬规范（首行≤100 字 / **总≤200 字** / 不列参数说明 / 不提前告知异常 / 不写小作文 / 冷指令）· dev-prod 规矩 · 交付前四验（带命令）· 流水账查询工具的实现坑（§11）· 13 项检查表 · 9 种失败形态对照 · 十个真踩过的反例。**触发场景：要新增/修改一个平台工具（legion_xxx）、要给 agent 加一个能力、要动 toolset.rs / tools/registry.ts / tools/<name>/Tool.svelte、要写流水账查询/游标翻页/DB 迁移、或接到这类 issue 时 load。**
---

# 平台工具开发指引

> **这是完整手册，不是速查。** 从零到可交付，照这个走，不用回来问。
> 设计判据（什么算对/什么算错）→ `docs/tool-design.md` §0.5（**态势感知**）+ §1–§8
>
> 状态：**已实践 9 条工具**（`examples/list_toolset.rs` 随时可复查），本文里的坑都是真踩过的。

---

## 0. 先判断：这该做成**平台工具**吗？

**别急着写代码 —— 归属判断错了，后面全白做。**

| 这是什么 | 归属 | 判据 |
|---|---|---|
| legion 自己给 agent 的能力（主题、展示文档） | ⭐ **平台工具**（本文） | legion 内部实现，不需要通信 |
| 第三方要**在 legion 界面里**挂一个 tab | **工作台**（MCP Apps） | 要按会话路由 |
| 只给**某个 agent** 加能力 | **它自己的 MCP** | 不属于平台 |
| 改授权表 / 装 MCP / 分配工具 | ❌ **压根不是工具** | 平台 UI 动作，agent **结构上够不到** |

⭐ **核心判据**：**不需要通信的，就别付通信的代价。**
平台工具走 **provider 直接注入**，不走 MCP —— 省掉传输层，但**保留形状**（名字/说明/参数 schema）。

⚠️ **术语边界（别改）**：
- **`provider 结构`** = 「工具怎么给到 agent」的机制（架构术语，**不改**）
- **`tools`** = 「工具」这个资源本身（界面/manager 用它）

---

## 1. 全景：一共要动几个文件

```
crates/legion-core/
├── src/domain/toolset.rs          ← ② 注册 ToolDescriptor（必改）
└── src/<你的域>/                   ← ① 业务逻辑（必写）
    ├── mod.rs
    └── <具体>.rs
    tests/<你的域>.rs               ← 单测（必写，自包含）
    examples/<你的域>.rs            ← 手验工具（建议，在真实数据上跑）

crates/legion-webui/
├── src-tauri/src/main.rs          ← IPC command（只转发，不判断）
├── src/lib/ipc/contract.ts        ← 前端能调什么（单一事实源）
├── src/lib/ipc/mock-adapter.ts    ← 假数据（TS 会强制你补）
└── src/lib/tools/                 ← ③ 界面（可选）
    ├── registry.ts                ← 登记一行
    └── <你的工具>/
        └── Tool.svelte            ← 一个工具一个文件
```

**最小可用 = ① + ②**（界面自动出通用卡）。
③ 只有"要有自己的配置控件 / 调试操作"才做。

---

## 2. 步骤 ①：写业务逻辑（core，**不碰 tauri**）

### 铁律

- **`crates/legion-core` 绝不依赖 tauri** —— 判据：`cargo test -p legion-core` 能单跑
- 领域类型住 `core`，不碰具体实现（需要外部能力就定 `ports.rs` 的 trait）

### 关键分层：**语义层 > 实现层**

`legion_show` 的教训：**别让"打开文档"这个语义散在各处**。

```
document/mod.rs          ← 语义层：show() / read_current()  ← 人、agent 都调这里
document/annotations.rs  ← 实现层：lopdf 读写
document/shown.rs        ← 状态 + 副本管理
```

⭐ **判据：两个入口（人点 / agent 调）必须调同一个函数。**
否则规则（比如"一律开副本"）要维护两遍，必然漂。

### 写测试：**自包含**

```rust
// ✅ 好：自己造夹具，不依赖仓库外文件
fn make_pdf(path: &Path, pages: u32) { /* 用 lopdf 现场造 */ }

// ❌ 坏：依赖 /tmp/xxx.pdf（别人跑就挂）
```

⚠️ **单测过了 ≠ 真实文件上没坏**。真实数据里有一堆没预料的东西
（实测：一份真实 PDF 自带 20 条 `/Stamp` 电子印章 + `/Link`，解析会抛异常
⇒ **必须逐条容错，坏一条不能整体失败**）。

⇒ **补一个 `examples/` 手验工具**，在真实文件上跑：

```bash
cargo run -q -p legion-core --example <名字> -- /path/to/real-file
```

### 状态住哪

**读平台状态的一方必须在进程内**。

| 状态 | 住哪 | 为什么 |
|---|---|---|
| agent 要读的 | ⭐ **Rust**（进程内） | agent 在 Rust 侧，读不到前端 |
| 纯视图的（展开/收起/输入框） | 前端组件 `$state` | 界面自己的事 |

⚠️ **别缓存文件内容** —— 用户可能在别的软件里改过。
`legion_show()` 每次都重新读文件（实测 28MB 约 20ms，成本可接受）。**缓存就是第二份真相。**

---

## 3. 步骤 ②：注册 ToolDescriptor

改 `crates/legion-core/src/domain/toolset.rs`：

```rust
ToolDescriptor {
    name: "legion_xxx".to_string(),
    description: Some(/* ⚠️ agent 唯一的说明书，见下 */),
    ui_resource: None,   // ⚠️ 平台工具**永远 None**（那是工作台用的）
}
```

### ⭐⭐⭐ 返回值：统一信封（**每个 tool 都要填**）

> 判据全文 → `docs/tool-design.md` §0.5.4。这里只留填空模板。

```jsonc
{
  // ① 根字段 —— 这次调用的结果本身
  items: [ ... ],

  // ② status —— 态势：他原本不知道的整体信息
  status: { matched: 3, libraryTotal: 200, hasMore: false },

  // ③ changed —— 态势变化：这个动作改了什么
  changed: [ { field: "assignee", from: "agent:小月", to: "agent:阿呆" } ]
}
```

| 格 | 回答 | 三条硬规矩 |
|---|---|---|
| **根** | 「我要的东西是什么」 | **必须是对象**，不能是数组（否则后两格没处放） |
| **`status`** | 「我原本不知道的整体是什么」 | 只放**汇总**，不放明细 |
| **`changed`** | 「我刚做了什么、影响了谁」 | **只报真变了的**；读操作给 `[]` 不是省略 |

⚠️ **写操作尤其不能省 `changed`** —— 光回 `{ ok: true }`，agent 还得再调一次读接口
确认，一次写变两次调用，中间还有别人插手的窗口。

⚠️ **失败也用这个信封**：`{ error, message, hint, status, changed: [] }`。

⚠️ **别用业务字段的名字做信封键**：todo 的条目自己有 `status`（字符串），
信封的 `status` 是对象 —— 层级不同不冲突，但读的时候容易串。
写 description 时点明一下。

---

### `description` 怎么写（agent 的眼睛）

#### ⭐⭐ 硬规范（2026-11-09 煊定；2026-11-20 收紧到 200 字）

**写 desc 前先照这个填空。填不进去 = 写法错了，不是工具复杂。**

| # | 规矩 | 量 |
|---|---|---|
| ① | **首行**：这工具做什么，一行说完 | **≤100 字** |
| ② | **决策场景**：什么时候**别用**它 / 最贵的那个坑，一行一个 | 算进 ③ |
| ③ | 总字符上限 | **≤200 字** |
| ④ | ❌ **不许「列参数说明」**（`· \`path\` —— 必填…` / `· open —— 打开 URL`） | 闸门管 |
| ⑤ | ❌ **不许提前告知异常**（该走 toolresult 的 `hint`） | **闸门判不了**，见下 |
| ⑥ | ❌ **不许写小作文** / 冷指令 | — |

**模板（基本就长这样）**：

```text
<一行，≤100 字：这工具做什么>

⚠️ <什么时候别用它 / 最贵的那个坑>    ← 3~4 行，每行一句
```

⚠️ **出现 `## 必填` / `## 参数` / `## 返回` 这类小节标题 ⇒ 已经写成文档了，不是 desc。**

#### ⭐⭐⭐ 200 字怎么砍：三类东西各有归宿（2026-11-20）

1000 → 200 不是为了省字，是因为**实测 18 条 desc = 6,762 token**（固定前缀的 66%），
而 desc 的职责只应该是一句：**让 agent 在 N 个工具里选对那一个**。

| 内容 | 归宿 | 为什么 |
|---|---|---|
| 参数形状 / 默认值 / 枚举含义 | `input_schema` 里那个参数的 `description` | 那里本来就有位置，而且机器可校验 |
| 出错了怎么办 | **toolresult 的 `hint`** | 只在出错时才付，而且是**具体这次**的建议 |
| 返回值字段说明 | toolresult 自己 | 调用完就看见，不必提前背 |
| **该不该用我 / 别用我的场合 / 误读判据** | ⭐ **留在 desc** | 只有 desc 能在**调用前**拦住它 |

**一句话判据**：**desc 回答「该不该用我」，不回答「怎么用」「会报什么错」。**

#### ⭐ 200 字里优先保什么（真砍的时候按这个顺序丢）

1. **首行**（它是啥）—— 不能丢
2. **什么情况别用我** —— 优先级最高。agent 天然会滥用工具（用 bash 读文件、用 fetch 拗 SPA）
3. **最贵的那个坑**（错一次的代价最大的）
4. ~~~~ 什么时候用我 —— **可丢**，工具名 + 首行已经能推出来

#### ⚠️ ⑤（禁提前告知异常）为什么闸门判不了

「退出码非 0 不是工具失败」是**误读判据**，必须留在 desc；
「找不到元素 ⇒ 报错」是**异常预告**，该走 hint。
**这两句的语法形状一模一样**，机器分不清。强行判 ⇒ 把判据也砍了 ⇒ agent 开始犯它本来不会犯的错。

⇒ **这条不靠闸门，靠铁律**：`AGENTS.md` §2「不在 tool description 里写参数说明 / 异常预告」。
闸门只管得住**字数**（异常预告占字数，塞它就挤掉决策信息），管不住**这句话该不该在这里**。

不要因为测不了就假装它不存在 —— 也不要把它的名字塞进 `DEFERRED_PREFIX` 假装处理过了。

#### ⑤ 为什么禁「参数说明段」（有实测）

2026-11-09 实测：**11 个工具的 desc 里各有一段 `## 参数`，合计约 1187 字符**
（`read` / `write` / `bash` / `legion_todo_{list,my,status,add,update,note,claim,delete}`），
而**参数说明本来就在 `input_schema` 里** —— 一份没少，而且更全。

（`edit` 已在 PR #260 治过，现在没有参数段 —— 它是**正例模板**，照它写。）

三重代价：

| 代价 | 实例 |
|---|---|
| **token 付两遍** | 同一句话每轮发两次 |
| ⚠️ **两份真相必然漂移** | `legion_todo_update.assignee`：schema 写了「**不传 = 不改**」，desc 没跟上 |
| **吃掉那 200 字预算** | 参数段占的正是该写「什么时候别用」的位置 |

**逐句问一遍，然后决定去哪**：

| 想写的内容 | 实际归属 |
|---|---|
| 「`path` 是文件路径」 | `input_schema.properties.path` 的 `type` + `description` |
| 「`limit` 默认 2000」 | ⭐ **`"default": 2000`**（JSON Schema 关键字，机器可读） |
| 「`tags` 是全量替换不是追加」 | schema 的 `description`（**行为契约**，属于参数） |
| ⭐ 「大文件必须分页读，不分页会撑爆上下文」 | **决策场景**（这是「什么时候必须用」，不是「参数是什么」） |

⚠️ **实测（2026-11-09）**：

| 项 | 数 |
|---|---|
| schema 里的 `"default"` 关键字 | **0 处**（全仓 core + ides） |
| 代码里出现的「默认」 | **155 处**（含注释/日志；`fs_tools.rs` + `todo_tools.rs` 的 desc 里就有 16 处） |

「默认 X」全写成自然语言散文 ⇒ **把结构化信息降级**，机器读不到、也没法被 schema 校验。

**判据（一句话）**：

> **删了这句，agent 会不会不知道「该不该用这个参数 / 什么时候用」？**
> 会 ⇒ 它是**决策场景**，进那 200 字（但**改写成场景**，不写成参数表）。
> 不会（只是「这参数是什么」）⇒ 搬去 schema。

#### 跟业界对不对得上（2026-11-09 查证）

| 来源 | 建议长度 |
|---|---|
| **Anthropic 官方** | "at least **3-4 sentences**" |
| arXiv 实证（2026） | **2-4 句**；too short → guess，⚠️ **too long → "dilute the signal among noise"** |
| RaftLabs 工程实践 | **40+ words**；好 desc 减少 **40-60%** 错误调用 |

Anthropic 原话：description 是「**by far the most important factor in tool performance**」。

⭐ **但要看它说的「extremely detailed」详细的是什么** —— 它列了四项：

> what the tool does / **when it should be used (and when it shouldn't)**
> / what each parameter means / any important caveats or limitations

**四项里三项是决策信息**（唯一沾参数的「parameter means」，说的是「参数怎么影响工具行为」，
仍然属于 schema 的 `description`，不是 desc 该抄一遍的东西）。

⇒ **「详细」≠「长」，是「决策维度写透」。** 跟 ① ② 两条完全同向。

#### 内容维度：必须写清什么

| 必须写清 | 反例 |
|---|---|
| 干什么（一句话） | 「处理文档」← 太虚 |
| **什么时候用 / 不用** | 缺了 ⇒ agent 拿它读文件 |
| **空参数行为** | `legion_show()` = 读回当前 ← 不写它会瞎试 |
| ⚠️ **边界（它会误判的地方）** | 「手绘圈 content 是空的，别反推圈住谁」 |
| 失败返回什么 | 「没有展示文档时返回 null，**如实说没有，别编**」 |

⭐ **写"为什么不要这么做"比"要做什么"更有效** —— agent 会自己找捷径，堵住它就走正路。

⭐⭐ **但这份「堵捷径」的话也有限度 —— 判据全在 `docs/tool-design.md` §4.5.0**（2026-11-08 煊定）：

> **desc 不是说明书。教育延后到 hint，不能提前在 desc 里当文档写。**
> **desc 写得越多，agent 越不敢用。**

| 什么 | 去哪 |
|---|---|
| 什么时候用 / 不用（**该不该用我**） | `description` |
| 结构上做不到的事（不做 append / 原子性） | `description` |
| 参数形状 / 枚举 / 默认值 | **schema** |
| 「多处命中怎么办」「写错了怎么补救」 | ⭐ **hint**（工具返回） |
| 完整例子 / 错误码全表 / 「为什么不用 write」对照表 | ❌ **哪都不写** |

⚠️ **2026-11-08 修正**：本节原来写着「description **可以长**、可以用 markdown —— 给 agent 读的」。
**前半句已作废**（markdown 仍可用）。实测：`edit` 长到 3809 字符 / 172 行，
而同功能的 ides `patch` 只有 26 字符；**agent 拿篇幅当复杂度信号，会绕开它去用更危险的 `write`**。
见 issue #258 / #259。

⚠️ **2026-11-09 再收紧**：markdown **强调**仍可用（`**粗体**`、`` `代码` ``），
但 **`##` 小节标题基本等于「写成文档了」** —— 见到就该问一句「这是 desc 还是 README」。
上面 ⑤ 的实测（12 个工具带 `## 参数` 段）全是这么长出来的。

界面显示时用 `toolSummary()` 收成摘要 —— 那段逻辑不变。

### IPC command（壳里**只转发**）

```rust
/// ⚠️ 只做三件事：收参数 → 叫 core → 转出去。**一行业务判断都不许有。**
#[tauri::command]
fn your_cmd(path: String) -> Result<legion_core::xxx::Whatever, String> {
    legion_core::xxx::do_it(&path).map_err(|e| e.to_string())
}
```

- **重活进 `spawn_blocking`**（重写 28MB 是几百毫秒，同步会卡死 IPC）
- 别忘了在 `generate_handler![]` 里注册

**前端三步走**（TS 会强制你补第 2 步）：

1. `contract.ts` 加命令
2. `mock-adapter.ts` 加夹具 ← **不补就编译不过**
3. 前端调 `ipc.call("yourCmd", {...})`

---

## 4. 步骤 ③：界面（可选）

### ⭐ 一个 tool 一个组件，用 `ToolCard` 的槽

```svelte
<!-- crates/legion-webui/src/lib/tools/<你的工具>/Tool.svelte -->
<script lang="ts">
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import ToolCard from "../ToolCard.svelte";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();
</script>

<ToolCard {tool} {onDone}>
  {#snippet setting()}
    <!-- 这个工具的**配置控件**（生产也显示） -->
  {/snippet}

  {#snippet debugPanel()}
    <!-- 这个工具的**调试操作**（生产不渲染，你不用管怎么判断） -->
  {/snippet}
</ToolCard>
```

**然后登记一行**：

```ts
// crates/legion-webui/src/lib/tools/registry.ts
export const TOOL_UI: Record<string, ToolComponent> = {
  legion_xxx: XxxTool,     // ← 加这一行
};
```

**完事。`SettingsPanel` 一行都不用改。**

### 两条槽的区分（别放错）

| 槽 | 放什么 | 生产模式 |
|---|---|---|
| **`setting`** | 「这工具怎么配」—— 开关、下拉、参数表单 | ✅ 显示 |
| **`debugPanel`** | 「我现在要试它一下」—— 执行按钮、路径输入 | ❌ **不渲染** |

**判据**：删掉这个控件，用户还能正常用这工具吗？
- 不能 ⇒ `setting`
- 能 ⇒ `debugPanel`

### ⚠️ 三条硬规矩（违反过，都是真坑）

**① 不填槽也行。**
只写 core 就能用，界面自动出通用卡。**别为了简单工具写一堆界面代码** ——
门槛太高，人会为了省事把逻辑塞回 `SettingsPanel`（回到老路）。

**② 不许在你的工具组件里判断 `DEV_MODE`** —— `ToolCard` 已经替你做完了。

⭐ 准确判据（**可机械验证**）—— 按目录结构分层：

```
lib/tools/
├── ToolCard.svelte      ← 框架层（顶层文件）：可以判断 DEV_MODE
├── DbgRow.svelte        ←
├── GenericTool.svelte   ←
└── <你的工具名>/
    └── Tool.svelte      ← 具体工具（子目录）：⭐ 不许判断
```

一句话：**框架层可以判断，具体工具不行。**
（"这工具在 dev 里怎么调"是**框架**的知识，不是"这个工具"的知识。）

实测的合法判断点（3 处，各有正当理由）：
`tools/ToolCard.svelte`（渲染 debugPanel 槽）· `components/Sidebar.svelte`（dev 按钮）· `App.svelte`（dev 面板整块）

自查（应无输出）：

```bash
grep -rn "{#if DEV_MODE" crates/legion-webui/src/lib/tools/*/
```

判据：**能靠结构保证的，不靠自觉。** 每个工具各判一遍，必然有人忘 —— 忘一次 = 调试入口漏进生产包。

**③ 别去改 `SettingsPanel`。**
它只做 `{@const Entry = toolComponentFor(name) ?? GenericTool}`，**不认识任何 tool 名**。
要是你发现必须改它 ⇒ 设计走错了。

### 颜色 / 文案

- **颜色走 token**（`var(--xxx)`），不写字面量 → `npm run check:tokens`
- **文案走 `t()`**，中英都补 → `npm run check:i18n`
- CSS 类名加**你的前缀**（`th-` / `sh-`…），避免撞车

---

## 5. dev / prod 的规矩

| | dev 构建 | 生产构建 |
|---|---|---|
| 卡片 + 摘要 + `setting` 槽 | ✅ | ✅ |
| `debugPanel` 槽 | ✅ | ❌ **不渲染** |
| 左栏「开发面板」 | ✅ | ❌ 不存在 |

**`DEV_MODE` 是构建期常量**（`import.meta.env.DEV`），不是"用户是不是开发者" ——
生产包里连按钮都不需要存在，**不是灰掉**。

---

## 6. 交付前的四验（**一条都不能跳**）

```bash
# ① L1 四闸（秒级）
cd crates/legion-webui
npm run typecheck && npm test
npm run check:tokens && npm run check:i18n

# Rust 侧
cd ../.. && cargo test -p legion-core
cargo clippy -p legion-core --all-targets
```

```bash
# ② 快通道看界面（浏览器 + CDP：能读 DOM / 点击 / 断言）
cd crates/legion-webui && npm run dev     # http://localhost:1420
# 验：卡片在、setting 控件在、debugPanel 能点、点下去结果对
```

```bash
# ③ ⭐ 生产构建实测（**光看代码不算**）
npm run build
npx vite preview --port 4173
# CDP 查生产 DOM：卡片还在？setting 控件还在？调试元素 0 个？按钮 0 个？
```

```bash
# ④ 真环境（慢通道）—— agent 验不了，必须人肉
npm run tauri dev
# 为什么必须走：WKWebView ≠ Chromium（字体/滚动条/CSS 有差异）；
# IPC 命名转换、二进制返回只有真环境才暴露
```

### ⚠️ tree-shaking：别指望摇干净

| 写法 | 生产包里调试元素 |
|---|---|
| 一个 tool 一个组件（推荐） | `tool-debug` **0**（组件被摇掉） |
| snippet 里的字符串 | ⚠️ **摇不掉**（+2.5KB 死字符串） |

原因：snippet 作为参数传给 `ToolCard`，bundler 认为可能被用。

⇒ **判据顺序：先保证「不渲染」，再谈「摇不摇得掉」。**
生产 DOM 里 0 个调试元素 ⇒ 结构上不可能漏，几 KB 死字符串可接受。

---

## 7. 失败形态对照表（**出问题先查这里**）

| 现象 | 大概是哪坏了 | 怎么查 |
|---|---|---|
| 界面上完全看不到这个工具 | `toolset.rs` 没加 / IPC 没注册 | CDP 读 `listPlatformTools` 返回 |
| 工具在，但只有朴素卡 | registry 没登记（**正常**） | 看 `TOOL_UI` |
| 工具在，没有调试区 | `debugPanel` 槽没填（**正常**，会提示） | |
| **调试区漏进生产** | 有人在**具体工具组件**里判断了 DEV_MODE | 跑 §4 那条 grep |
| 生产包里 `tool-debug` ≠ 0 | 确认 DOM 里 0 个即可（见 §6） | `vite preview` + CDP |
| `typecheck` 过了但浏览器报错 | **`tsc` ≠ Svelte 编译** | 跑 `npx svelte-check` |
| 出现旧代码的错误遮罩 | 改过依赖后 dev server 用旧模块图 | 删 `node_modules/.vite` + 重启 |
| 真环境报 `Command not found` | Tauri 2 **不自动转换命令名大小写** | 前端 camelCase / Rust snake_case |
| 二进制返回用不了 | 返回类型不对 | `tauri::ipc::Response::new(vec)`；前端要 `ArrayBuffer` |

---

## 8. 十个反例（我真踩过的）+ 两个新增 §8.1 / §8.2

| 错的写法 | 为什么错 |
|---|---|
| `SettingsPanel` 里 `{#if tool.name === "xxx"}` | 加工具要改 settings，O(N) 个改点 |
| 调试区放到**另一个界面**（开发面板） | 调试时来回翻；而且找不着 |
| 每个组件自己判断 `DEV_MODE` | 必然有人忘 ⇒ 漏进生产包 |
| 注册表用 **JSON** | 组件引用存不了、dev 代码摇不掉、路径错运行时才炸 |
| 人和 agent 各写一套逻辑 | 规则维护两遍，必然漂 |
| 把槽开在 `SettingsPanel` | 填槽变成按名字分派 ⇒ 知识退回调用方 |
| 一个 tool 拆 card + debug 两个文件 | 改一次开两个文件 |
| 单测只用自己造的夹具 | 真实文件有一堆没预料的东西（实测：20 条印章标注） |
| 缓存文件内容 | 用户在别处改过就过期 ⇒ 第二份真相 |
| 只跑 typecheck 就交付 | `tsc` 不查 Svelte 语法 |
| ⭐ **「停掉」和「忘掉」当成一个动作** | 见下 §8.1 |
| ⭐ **`kill` 子进程 = 只杀一层** | 见下 §8.2 |

---

## 8.1 ⭐⭐ 「停掉」≠「忘掉」——**两张表都叫注册表**

2026-11-03，`legion_mcp` 的 `remove` 写完、测试全绿、CI 全绿，
**t1 一上慢通道就炸**：卸载之后**再也装不回来**。

### 那个 bug 的形状

```text
install foo  → connected          ✅
remove  foo  → 进程停了、文件删了   ✅
list         → 它还在！(stopped)   ❌
install foo  → ❌ "server id 重了"  ← 永远装不回去，只能重启
```

### 根因：两件事被当成一件

```rust
pub fn shutdown(&mut self, id: &str) -> Result<(), McpError> {
    let entry = self.servers.get_mut(id)?;
    entry.client = None;                      // 停进程
    entry.status = McpServerStatus::Stopped;
    Ok(())                                    // ← Entry 原地不动
}
```

**`shutdown` 是「关灯」，不是「把房间从登记册上划掉」。**

而且**两张表都叫「注册表」**：

| 表 | 在哪 | 记什么 | 谁清 |
|---|---|---|---|
| `mgr.servers` | `McpManager` | 平台持有哪些（配置 + 连接） | ❌ **没人清** |
| `McpRegistry` | 适配层 | 哪个 agent 挂了哪个 | `forget_server` |

我注释里写「清注册表」，清的是第二张。**名字对上了，语义没对上。**

### 判据（可复用）

> **一个资源有两个生命周期终点时，必须有两个动词。**
>
> | 动词 | 语义 | 之后 `list` |
> |---|---|---|
> | `stop` / `shutdown` | 不用了，但**还在** | 还在（状态变了） |
> | `unregister` / `forget` | **不认它了** | 没了 |

⚠️ **自查方法**：写 `remove` / `delete` / `cleanup` 这类方法时，逐条问
「**我清的是哪张表？还有没有别的表也记着它？**」

⚠️ **两张表同名 = 高危**。命名时加限定词（`server_registry` vs `agent_mounts`），
别让两个东西共享一个抽象词。

### 顺带：`list` 要能区分「没起」和「没了」

```rust
stopped + tools: 0     ← 有两种完全不同的成因，字段上必须分开
```

| 情况 | attach 能起吗 | 重启后 |
|---|---|---|
| 配置在、只是没起 | ✅ | 还在 |
| **配置已删（僵尸）** | **✅（Entry 里还留着 config）** | **必丢** |

⇒ 加一个 `config_present` 字段。**不加的话，两者在 `list` 里一字不差。**

---

## 8.2 ⭐⭐ `Child::kill()` **只杀一层**——孙进程会变孤儿

同一天，用户报「卸载 mcp server 没杀掉进程」，t1 报告说「进程真停了」。

**两边都对** —— 因为杀的**和该杀的，不是同一个进程**。

```text
legion ──spawn──> npx / uvx（直接子进程）  ← Child::kill() 杀的是它
                    └──spawn──> node / python（真正的 server）
                                 ↑ 变孤儿，继续跑
```

### 实测证据（最小验证）

```text
bash -c 'sleep 300 & sleep 300' &     # wrapper 带两个孙进程
kill <wrapper>
# 结果：
  PID  PPID PGID STAT COMMAND
43226     1 43225 S  sleep 300    ← PPID=1（被 init 收养）
43227     1 43225 S  sleep 300    ← PGID 指向已死的 wrapper
```

**PPID=1 就是孤儿。**

### 修法（unix）

```rust
// spawn 时
#[cfg(unix)]
{ use std::os::unix::process::CommandExt as _; cmd.process_group(0); }
let pgid = child.id() as i32;

// Drop 时
#[cfg(unix)]
unsafe { libc::kill(-pgid, libc::SIGTERM); }   // ⚠️ 负号 = 发给整组
let _ = child.kill();                          // 兜底
let _ = child.wait();
```

### 修法（Windows —— 2026-11-08 补上，#70）

Windows **没有进程组**，等价物是 **Job Object**：整棵树归属一个 job，
关掉 job handle（配 `KILL_ON_JOB_CLOSE`）⇒ 内核把 job 里**所有**进程一起带走。

```rust
// spawn 之后**立刻**（中间别插活）
let job = win32job::Job::create()?;
let mut info = job.query_extended_limit_info()?;
info.limit_kill_on_job_close();          // ⭐ 核心一行
job.set_extended_limit_info(&info)?;
job.assign_process(child.as_raw_handle() as isize)?;  // ⚠️ 句柄，不是 PID！
```

**实现已经收在 `legion_core::spawn::ProcessGroup`**，调用方只需：

```rust
let group = ProcessGroup::attach(&child);   // ⭐ 紧贴 spawn，别用 from_child_id
// 收尾时
group.kill();    // unix: kill(-pgid) / windows: 关 job handle
```

⚠️ **Windows 必须用 `attach` 不能用 `from_child_id`** —— 后者只有 pid，
建不出 Job（`pid ≠ HANDLE`），会静默返回「无护栏」的 group。

⚠️ **unix 上 `attach` / `from_child_id` 的前提是 spawn 时设了
`configure_process_group(cmd)`**（= `process_group(0)`）。不设的话 pgid 等于
父进程的组 ⇒ `kill(-pgid)` **会把 legion 自己杀掉**。

### ⚠️ Windows 上没有「先礼后兵」（煊 2026-11-08 拍板）

Windows 的「优雅退出」等价物是 `WM_CLOSE`（对无窗口的 `cmd.exe /C xxx` 无效）
或 `GenerateConsoleCtrlEvent`（要共享控制台且经常收不到）。
硬凑出来的「先礼」是**假的**，还会让上层以为有宽限期。

⇒ Windows 走**快刀**。`ProcessGroup::can_terminate()` 返回 `false`，
`reap()` 据此**跳过宽限等待**（别用 `is_supported()` 判，那个在 Windows 上是 `true`）。

### 判据

> **只要 spawn 的是 `npx` / `uvx` / `sh -c` / `cmd /C` 这类 **wrapper**，
> `child.kill()` 就一定不够。**
>
> 判据：**看进程树有没有比 `Child` 更深的一层。**

⚠️ **验证方法**

- **unix**：负向验证时把 `killpg` 关掉，跑一遍，
  然后 `ps -o pid,ppid,pgid` **看有没有 PPID=1 的残留**。
  有 = 这个 bug 是真的（我第一次跑时因为超时把孤儿留在了机器上 —— 那恰好是证据）。
- **Windows**：`cargo run -p legion-core --example orphan_probe_win`
  —— 它一次跑三段（A 对照=无 job / B 实验=job / C 竞态压测 100 轮）。

### ⚠️⚠️ 两条踩过的坑（2026-11-08）

**① `ReapOutcome::Killed` 曾经是假绿。**
改造前 Windows 上 `reap()` 返回 `Killed`，`child` 确实死了，**孙进程还在跑** ——
返回值在骗人。⇒ **别拿「函数返回成功」当「进程真的没了」，要看进程表。**

**② 对照实验必须有「对照组」。**
只看到 B 组（有 job）不漏，**不足以**证明是 job 的功劳 ——
也可能这台机器/OS 版本恰好连带回收。
**A 组（无 job）漏、B 组不漏**才是因果闭合。
`orphan_probe_win.rs` 的 A 段就是为此存在的，**别删**。

---

## 9. 已实践案例

| 工具 | 核心收获 |
|---|---|
| ~~`legion_theme`~~ | ⚠️ **已于 2026-11-13 删除**（issue #453）。它留下的教训是**反面**的：资源型形状（空参=读/带参=写）本身对，但**实现是假的**（Rust 侧镜像，界面不会变），而 description 却声称「跟设置界面同一个实现」 ⇒ **一个会说谎的工具比没有更糟** |
| `legion_show` | **一律开副本**（谁要写谁拿副本）；状态住进程内；中文 UTF-16BE；真实 PDF 有读不出的标注必须容错 |
| `legion_account` | ⭐ **只读工具**的完整形状（见下）—— 同样空参=读，但**写侧压根不存在** |
| `read` / `write` / `bash` | ⭐ **需要「上下文」的工具**：`call()` 拿不到 turn 信息 ⇒ **scope 必须在构造时绑死**；超时要真杀进程（见 §10） |
| `legion_audit` / `_detail` | ⭐ **流水账查询**（`docs/tool-design.md` §9 的落地实现）：seq 游标 / 三态枚举 / 两级返回 / 三个态势数；scope 收成 `LegionScope` 一个结构体（见 §11） |


### 9.1 ⭐ `legion_account`：**只读工具**该长什么样

判据：**能不能让 agent 动手改，取决于"这是不是人的动作"。**

| 账户里的东西 | 是 agent 能做的吗 | 为什么 |
|---|---|---|
| 读余额 / 用量 | ✅ 工具 | agent 需要能**如实告诉用户**还剩多少 |
| 登录 / 退出 | ❌ 不是工具 | 人的动作。agent 拿到凭据本身就是坏事 |
| 充值 | ❌ 不是工具 | **花钱**。结构上就该够不到 |
| 删除账号 / 改密码 | ❌ 不是工具 | 不可逆 / 凭据 |

⇒ 所以它的工具描述里**写死三条边界**（这三条不是客套，是防住 agent
"热心代劳"的常见跑偏）：

1. **只读** —— 别承诺「我帮你充值了」，只能说"去设置里的账户页操作"
2. **不替用户做决定** —— 额度不够**平台会拦**（服务端的事），agent 不用提前替他省
3. **未登录时如实说「看不到」** —— **不要说成 0**（0 和"不知道"是两件事）

⚠️ **形状上的一条纪律**：`AccountInfo` 里**没有** `isLow` 这类结论字段，
「告急」由 `usedThisMonth / monthlyQuota` **推**出来（`quotaLevel()`），
阈值只在一处。理由：阈值将来一定会调（0.9？按余额能跑多久？），
**存了就有两份真相要对账**。

⚠️ **给 agent 的那份要剥隐私**：`forAgent()` 去掉 email / deviceCount ——
agent 用不上，给了只会出现在它写给用户的话里。

> ⭐ `legion_show` 现在**全走外部浏览器**：主界面**不再挂**内置 viewer
> （`App.svelte` 里没有 `<DocViewer />`），viewer 只活在 `ViewerApp.svelte` 里。
> 浏览器能力 / 本地 HTTP server / viewer 那一整套设计 + 10 个踩过的坑
> → **`read .ides/browser-and-doc-viewer/SKILL.md`**

---


## 10. ⚠️ 需要「上下文」的工具：scope 绑在构造时

`ides_core::tool::Tool` 的签名是：

```rust
async fn call(&self, arguments: &str) -> Result<String>;   // ← 没有 ctx 参数
```

⇒ **工具拿不到 turn 上下文**（谁在调、家在哪个目录、第几轮）。
所以「这个 agent 的家在哪」这类信息 **必须在构造时绑死**：

```rust
let scope = FsScope::new(spec.workspace.clone());
set.add(Arc::new(ReadTool::new(scope.clone())));
set.add(Arc::new(WriteTool::new(scope.clone())));
set.add(Arc::new(BashTool::new(scope)));
```

### ⭐ 绑了 scope 之后，「给全体 agent」不构成跨房间

判据（D8 准入线是「不跨房间」）：

| 形状 | 跨房间？ | 能进平台工具集？ |
|---|---|---|
| 无参 `legion_toolset()`，全体共享一份实例 | ✅ 跨 | ❌ |
| `legion_toolset(scope)`，每人一份 | ❌ 不跨 | ✅ |

⇒ **不是「加个参数」那么简单** —— 是**实例化时绑**。

### ⚠️ 三条实现坑（2026-10-26 真踩，CI 抓的）

**① `tokio::time::timeout` 只是「放弃等待」，不杀子进程**

tokio 文档明说：

> a spawned process will, by default, **continue to execute even after
> the `Child` handle has been dropped**

后果比「进程没死」更严重：**agent 以为它结束了**，实际它可能还在写文件、占端口。

修法：`process_group(0)`（让 sh 成为新进程组组长）+ 超时时 `killpg(-pid)`（杀整组）。
⚠️ **光 `kill_on_drop(true)` 不够** —— `sh -c 'a; sleep 20'` 里 `sleep` 是**孙进程**，
杀 sh 会让它变孤儿。

**② ⚠️⚠️ `child.wait_with_output()` 会消费 `child`**

超时时 future 被 drop ⇒ child 被 drop ⇒ `kill_on_drop` 先杀了它**并回收 pid**
⇒ 等轮到 `killpg(-pid)` 时进程组已失效。

⇒ 用 `child.wait()`（借 `&mut self`，不消费）+ **并发读管道**
（不并发读的话，子进程写满管道缓冲会卡死）。

⚠️ **这个 bug 在 macOS 本地 5 轮全过，Linux CI 上才挂** —— 时序差异。

**③ 超时后裸 `child.wait().await` 会阻塞到命令自己结束**

killpg 万一没生效，`sleep 30` 就等 30 秒 ⇒ **「超时」变成「等更久」，比不超时还糟**。

⇒ 回收僵尸只给 **2 秒**（够 SIGKILL 生效，不够任何长命令自然跑完）。

### ⭐⭐ 测试判据：`kill -0` 判不出「僵尸」

`kill -0 <pid>` 对**僵尸进程**也返回成功 —— 而僵尸**恰恰说明 SIGKILL 已经送到了**
（正是我们要验的）。

Linux 容器里孙进程被 kill 后，父进程（sh）已死 ⇒ 挂到 PID 1 名下，
而容器 PID 1 未必及时回收 ⇒ 僵尸 ⇒ `kill -0` 成功 ⇒ **测试误判成「还活着」**。

⇒ 判据要看**进程状态**（`ps -o state=`）：

| `ps` 结果 | 含义 | 算死？ |
|---|---|---|
| 查不到 | 没了 | ✅ |
| `Z…` | 僵尸（已死，等回收） | ✅ |
| `R` / `S` / `D` | **真的还活着** | ❌ |

### ⚠️⚠️ 负向验证必须看「失败时的**表现**」，不能只看「它红了」

这次踩的：

| 破坏 | 我以为的 | 实际的 |
|---|---|---|
| 拿掉 `killpg` | 测试红 ✅ | **测试绿**，但耗时 1.3s → **30.33s** |

它等到 `sleep 30` 自然结束才去查进程状态，当然「看不到活着的进程」。
**如果不是盯着耗时，我会以为「负向验证通过」并把带 bug 的代码交出去。**

⇒ 判据：负向验证要同时看 **① 红不红 ② 多久红 ③ 报什么**。
耗时异常往往比红色更早暴露问题。

## 11. ⭐ 流水账查询工具（`legion_audit` 的实现经验，2026-10-28）

判据/规范全文 → `docs/tool-design.md` §9。这里只记**实现时真踩的**。

### 11.1 ⚠️⚠️ **真数据手验**才能发现的问题：JSON 键混用 snake/camel

第一版返回里同时有：

```jsonc
{ "nextCursor": 42,          // ← 手写的
  "status": { "has_more": true } }   // ← serde 默认的 snake_case
```

**单测全绿也发现不了** —— 单测读的是 Rust 字段（`page.status.has_more`），
不是 JSON 键。只有把 `serde_json::Value` 打出来看才暴露。

⇒ **纪律**：一个工具的所有返回结构，**统一加 `#[serde(rename_all = "camelCase")]`**。
前端/agent 读的契约是 **JSON 键**，不是 Rust 字段名。

### 11.2 ⚠️ 改名会**静默**影响读取方

同一件事的另一半：把 `started_at` 改成 `startedAt` 之后，手验探针还在读旧键：

```rust
it["started_at"]   // ← 键不存在 ⇒ 返回 Value::Null，**不报错**
```

输出结果：

```
seq=54 "bash" ok=true null  args=...     ← 时间列全 null
```

⇒ 判据：**`serde_json::Value` 索引不存在的键不报错**。
用 `Value` 取字段的地方，改名后要**看输出**，不能靠编译器。

### 11.3 ⚠️ 造测试数据：`record_tool_start` **硬编码** `ok = NULL`

```
record_tool_start()   → ok 恒为 NULL，detail 也不写（还没结果，对）
record_tool_complete() → 才写 ok / elapsed_ms / detail / result_size
```

⇒ 想造「成功 / 失败 / 没结果」三态样本，**必须 start + complete 配对**：

| 想要 | 怎么造 |
|---|---|
| succeeded | `start` + `complete(ok=true)` |
| failed | `start` + `complete(ok=false)` |
| pending | **只 `start`，不 `complete`** |

我第一版直接给 `ToolCallRecord.ok` 赋值然后 `start` —— 结果全是 NULL，
测试红了两条。**这是产品行为正确的表现**（列不是一次写全的），是我的夹具错了。

### 11.4 ⭐ cursor 翻页的负向验证：看**条数**，不是看红不红

把 `ORDER BY seq DESC` 改回 `ORDER BY started_at DESC, turn_id DESC, iter DESC`：

```
assertion `left == right` failed: 17 条应当一条不多一条不少，实际 20
```

**17 条数据翻页读出 20 条** —— 重复 3 条。这比「测试红了」有说服力得多：
它直接量出了旧实现的后果。

⇒ 纪律：cursor 类测试要**断言「读出的总条数 == 造的总条数」+「无重复」**，
光断言 `has_more` 之类验不出重复读。

### 11.5 `LegionScope`：域信息收成一个结构体

`legion_toolset(workspace)` → `legion_toolset(LegionScope { workspace, audit })`。

判据：**再加一个参数就要收成结构体**。
理由不是「好看」，是 `legion_toolset(workspace, db, agent_id, …)` 里
**全是同类型邻参，传反了编译不报错**。

⚠️ `AuditTarget`（读）和 `ChatLogTarget`（写）**不复用**：名字是方向语义，
但**必须指向同一个库 + 同一个 agent_id**，否则写进去的读不出来。

### 11.6 真库迁移的 SOP

```
1. lsof <db>            → 确认没有进程占着
2. cp <db> <db>.pre-vN-<ts>   → 再备份一次（老备份可能已过期）
3. 确认 migrate 在事务里（unchecked_transaction + execute_batch + commit）
4. 在**副本**上先跑一遍，验：行数 / 内容逐行 diff / seq 连续 / 约束还在 / 幂等
5. 再对真库跑
6. 真库跑完**再验一遍**（跟备份逐行 diff）
```

⚠️ 第 4 步不能跳。第 6 步也不能跳 —— 副本上过 ≠ 真库上过。

## 附：完整检查表（复制到你的 todo，逐条勾）

```
□ 0. 归属判断：真是平台工具？（不是工作台/MCP/平台 UI 动作）
□ 1. core 业务逻辑（不碰 tauri，cargo test 单跑）
□ 2. core 单测（自包含，自己造夹具 —— 别依赖 /tmp/xxx）
□ 3. examples/ 手验工具，在**真实数据**上跑过（单测过了≠真文件没坏）
□ 4. toolset.rs 加 ToolDescriptor（description 按 §3 六条硬规范写）
□ 4a. ⭐ desc 自查：首行≤100 字 · **总≤200 字** · 不列参数说明 · 不提前告知异常
       · 无小作文 · **无 `## 参数` 段** · 冷指令
       （默认值用 schema 的 `"default"` 关键字，不写成「默认 X」散文）
□ 4b. ⭐⭐⭐ 返回值套统一信封：根字段（对象）+ status（汇总）+ changed（真变了的）
□ 5. IPC command（只转发；重活进 spawn_blocking；注册进 generate_handler）
□ 6. contract.ts 加命令 → 7. mock-adapter.ts 加夹具（TS 强制）
□ 8. （可选）tools/<name>/Tool.svelte + registry 登记一行
□ 9. 四闸：typecheck / test / check:tokens / check:i18n
□ 10. cargo test + clippy
□ 11. 快通道验界面（CDP）
□ 12. ⭐ 生产构建验隐藏（CDP 查 DOM：调试元素 0 个）
□ 13. 慢通道人肉验（真 Tauri 窗口 —— agent 点不动 WKWebView）
```

**12 不能跳**：`npm run build` + `vite preview` + CDP 查 DOM。光看代码不算，要**真构建**。

---

## NOTE

- **2026-11-09**：desc 规范从「schema 优先」升级成**六条硬规范**（煊定）：
  **首行≤100 字 / 总≤200 字 / 不列参数说明 / 不提前告知异常 / 不写小作文 / 冷指令**。
- **2026-11-20**：总上限从 **1000 收紧到 200**（煊拍板）。实测 18 条 desc 8961 字 → 砍到 3154 字（降 65%）；
  参数说明搬进 `input_schema`、异常预告走 toolresult 的 `hint`。闸门 `tests/toolset_desc_rules.rs` 同步加了
  「禁参数清单形状」的机械判据 + **反向自检（真的会红、且不误判）**。
  ⭐ 触发这一版的是**实测**：12 个工具 desc 里各有一段 `## 参数`，合计约 1461 字符，
  而 `input_schema` 里**一份没少、还更全**（`legion_todo_update.assignee`：schema 有「不传 = 不改」，desc 没有）
  ⇒ **两份真相已经开始漂，而且以后只会有人改 schema**。
  ⚠️ 附带挖出：**`"default"` 关键字全仓 0 处，「默认」二字在 desc 里 16 处** ——
  结构化信息被降级成了自然语言散文。
  ⭐ 判据一句话：**删了这句，agent 会不会不知道「该不该用这个参数 / 什么时候用」？**
  会 ⇒ 改写进决策场景；不会 ⇒ 搬去 schema。
  另：查了业界三处（Anthropic「3-4 句」/ arXiv「2-4 句，too long 会 dilute the signal」/
  RaftLabs「40+ words」），跟这六条同向；**「详细」≠「长」，是决策维度写透**。

- **2026-10-28**：加 §11「流水账查询工具」—— `legion_audit` 的实现经验。
  ⭐ 最重要两条：**① 真数据手验才能发现 JSON 键混用 snake/camel**（单测读 Rust 字段，
  验不出契约）；**② cursor 负向验证要看「读出 20 条 vs 造 17 条」，不是看红不红**。
  另外：`record_tool_start` 硬编码 `ok = NULL`，造三态样本必须 start+complete 配对。
  ⚠️ 同一天发现 skill 自己的 frontmatter 写着「已实践 legion_show」是**假的**
  （只有声明无执行体，issue #105）—— 已改。

- **2026-10-28（同日晚）**：⚠️ **上面那条改动当天就腐化了** —— 上午把 frontmatter 改成
  「legion_show 只有声明无执行体，见 #105」，**下午 #113 就把执行体补上了**
  （`show_tool.rs` + `tools.rs:186` 的 `set.add`）。
  ⇒ frontmatter 跟本文 §9「已实践案例」表格**自相矛盾**（§9 一直列着 `legion_show`）。
  ⭐ 教训：**「缺口」这种状态最不耐久** —— 写「X 还没做」时，它下一秒就可能被做掉；
  写「X 已做」反而稳。**要么写指针（`examples/list_toolset.rs` 随时复查）而不是写结论，
  要么合的时候顺手回来删掉那句。**
  ✅ 现在 frontmatter 不再罗列「谁缺执行体」，改成「已实践 9 条 + 有闸门 `tests/toolset_coverage.rs`」——
  这种写法**不会因为别人干活而变假**。

- **2026-10-26**：加 §10「需要上下文的工具」—— `Tool::call()` 拿不到 turn 信息，
  scope 必须**构造时绑**。含三个 tokio 进程管理坑（超时不杀进程 /
  `wait_with_output` 消费 child / 裸 wait 阻塞到命令结束）+ `kill -0` 判不出僵尸。
  ⭐ 最重要一条：**负向验证要看「失败时的表现」**，我第一次负向「绿了但慢了 30 秒」，
  差点以为验过了。

- **2026-10-17**：本 skill 是平台工具开发的**唯一指引**（原来的 `docs/guidance/platform-tool.md`
  已合并进来并删除）。**单一事实源 = 不会漂移。**
  实测 skill 承载 13.5KB 无截断、无警告 ⇒ 不需要"薄速查 + 厚手册"两套。
- **2026-10-17**：`tree-shaking` 别指望摇干净 —— `DbgRow` 能摇掉（生产包 0），
  但 **snippet 里的字符串摇不掉**（+2.5KB）。
  判据顺序：**先保证「不渲染」，再谈「摇不摇得掉」**。
- **2026-10-17**：判据要**可机械验证**。"`DEV_MODE` 只能出现在 2 个文件"是**假判据**（实测 3 处）；
  "**按目录分层：框架层可以判断、具体工具不行**"才是真判据 —— 一句话能判断，还能写成 grep。
