---
name: platform-tool-dev
description: **给 legion 加一个平台工具（provider 注入，非 MCP）的 cookbook**（2026-10-17 沉淀，已实践 2 条工具：legion_theme / legion_show）。核心是三条结构性判据——① 界面**自动生成**，不许改 SettingsPanel；② **一个 tool 一个组件**用 ToolCard 的槽（`setting` 生产可显 / `debugPanel` 生产自动隐藏）；③ `{#if DEV_MODE}` 只在框架层写，具体工具组件里**不许判断**。含 13 项检查表、四验命令、9 种失败形态对照、十个真踩过的反例。**触发场景：要新增/修改一个平台工具（legion_xxx）、要给 agent 加一个能力、要动 toolset.rs / tools/registry.ts / tools/<name>/Tool.svelte、或接到这类 issue 时 load。**
---

# 平台工具开发 cookbook

> **这是速查 + 检查表，不是完整手册。**
> 一步一步的细节（命令、代码模板、失败排查）→
> **`docs/guidance/platform-tool.md`**（**动手前先读它**）
> 设计判据（什么算对/什么算错）→ `docs/tool-design.md` §8

---

## 0. 先判断归属（判错了后面全白做）

| 这是什么 | 归属 |
|---|---|
| legion 自己给 agent 的能力（主题、展示文档） | ⭐ **平台工具**（本文） |
| 第三方要**在 legion 界面里**挂 tab | 工作台（MCP Apps） |
| 只给某个 agent 加能力 | 它自己的 MCP |
| 改授权表 / 装 MCP / 分配工具 | ❌ **压根不是工具**（平台 UI 动作，agent 够不到） |

核心判据：**不需要通信的，就别付通信的代价。**
平台工具走 provider 直接注入，**不走 MCP**。

---

## 1. 三步（最小可用 = ① + ②）

| # | 在哪 | 做什么 |
|---|---|---|
| ① | `crates/legion-core/src/<你的域>/` | 业务逻辑（**不碰 tauri**，`cargo test` 能单跑） |
| ② | `crates/legion-core/src/domain/toolset.rs` | `ToolDescriptor` 加一条 |
| ③ | `crates/legion-webui/src/lib/tools/<name>/Tool.svelte` + `registry.ts` 一行 | 界面（**可选**） |

⭐ **只写 ①② 就能用** —— 界面自动出通用卡。
③ 只有"要有自己的配置控件 / 调试操作"才做。

---

## 2. ⚠️ 三条最容易错的（背下来）

### ① 界面自动生成 → **不许改 `SettingsPanel`**

它只做 `{@const Entry = toolComponentFor(name) ?? GenericTool}`，
**不认识任何 tool 名**。你要是发现必须改它 ⇒ 设计走错了。

### ② 一个 tool 一个组件，用 `ToolCard` 的槽

```svelte
<!-- lib/tools/<name>/Tool.svelte -->
<ToolCard {tool} {onDone}>
  {#snippet setting()}    <!-- 配置：生产也显示 --> {/snippet}
  {#snippet debugPanel()} <!-- 调试：生产不渲染，你不用管 --> {/snippet}
</ToolCard>
```

**槽的分界判据**：删掉这个控件，用户还能正常用这工具吗？
- 不能 ⇒ `setting`
- 能 ⇒ `debugPanel`

### ③ `{#if DEV_MODE}` 只在**框架层**判断

```
lib/tools/
├── ToolCard.svelte      ← 框架层（顶层文件）：可以判断
└── <你的工具>/Tool.svelte ← 具体工具（子目录）：⭐ 不许判断
```

一句话：**"这工具在 dev 里怎么调"是框架的知识，不是这个工具的知识。**

自查（应无输出）：

```bash
grep -rn "{#if DEV_MODE" crates/legion-webui/src/lib/tools/*/
```

---

## 3. `description` 怎么写（agent 的眼睛）

| 必须写清 | 例 |
|---|---|
| 干什么 | 一句话 |
| **什么时候用 / 不用** | 缺了 ⇒ agent 拿它干别的 |
| **空参数行为** | `legion_show()` = 读回当前 |
| ⚠️ **边界（它会误判的地方）** | "手绘圈 content 是空的，别反推圈住谁" |
| 失败返回什么 | "没有展示文档时返回 null，**如实说没有，别编**" |

⭐ **写"为什么不要这么做"比"要做什么"更有效** —— agent 会自己找捷径，堵住它就走正路。

⚠️ description **可以长、可以用 markdown**（给 agent 读的，不是给人看的）。
界面显示时用 `toolSummary()` 收成摘要。

---

## 4. 检查表（复制到 todo，逐条勾）

```
□ 0. 归属判断：真是平台工具？（不是工作台/MCP/平台 UI 动作）
□ 1. core 业务逻辑（不碰 tauri，cargo test 单跑）
□ 2. core 单测（自包含，自己造夹具 —— 别依赖 /tmp/xxx）
□ 3. examples/ 手验工具，在**真实数据**上跑过（单测过了≠真文件没坏）
□ 4. toolset.rs 加 ToolDescriptor（description 按 §3 写）
□ 5. IPC command（只转发；重活进 spawn_blocking；注册进 generate_handler）
□ 6. contract.ts 加命令 → 7. mock-adapter.ts 加夹具（TS 强制）
□ 8. （可选）tools/<name>/Tool.svelte + registry 登记一行
□ 9. 四闸：typecheck / test / check:tokens / check:i18n
□ 10. cargo test + clippy
□ 11. 快通道验界面（CDP）
□ 12. ⭐ 生产构建验隐藏（CDP 查 DOM：调试元素 0 个）
□ 13. 慢通道人肉验（真 Tauri 窗口 —— agent 点不动 WKWebView）
```

**12 不能跳**：`npm run build` + `vite preview` + CDP 查 DOM。
光看代码不算，要**真构建**。

---

## 5. 失败形态速查（出问题先看这里）

| 现象 | 大概是哪坏了 |
|---|---|
| 界面上完全看不到这个工具 | `toolset.rs` 没加 / IPC 没注册 |
| 工具在，但只有朴素卡 | registry 没登记（**正常**，通用卡兜底） |
| 工具在，没有调试区 | `debugPanel` 槽没填（**正常**，会提示"还没有调试入口"） |
| **调试区漏进生产** | 有人在**具体工具组件**里判断了 DEV_MODE |
| `typecheck` 过了但浏览器报错 | **`tsc` ≠ Svelte 编译** → 跑 `npx svelte-check` |
| 出现旧代码的错误遮罩 | 改过依赖后 dev server 用旧模块图 → 删 `node_modules/.vite` + 重启 |
| 真环境报 `Command not found` | Tauri 2 **不自动转换命令名大小写** → 前端 camelCase / Rust snake_case |
| 二进制返回用不了 | 返回 `tauri::ipc::Response::new(vec)`；前端要 `ArrayBuffer` |

---

## 6. 十个反例（我真踩过的）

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

---

## 7. 已实践案例

| 工具 | 核心收获 |
|---|---|
| `legion_theme` | 资源型形状（空参=读/带参=写）；人机两个入口一个实现 |
| `legion_show` | **一律开副本**（谁要写谁拿副本）；状态住进程内；中文 UTF-16BE；真实 PDF 有读不出的标注必须容错 |

---

## NOTE

- **2026-10-17**：本 skill 与 `docs/guidance/platform-tool.md` 是**分工不是副本**：
  指导手册放"完整步骤 + 命令"（给人 review、随代码走），
  本 skill 放"入口 + 检查表 + 三条最容易错的"（给 agent load 进上下文）。
  ⚠️ **改一边要检查另一边**，尤其是检查表和三条判据 —— 那两处最容易漂。
- **2026-10-17**：`tree-shaking` 别指望摇干净 —— 一个 tool 一个组件时 `DbgRow` 能摇掉
  （生产包 0），但 **snippet 里的字符串摇不掉**（+2.5KB）。
  判据顺序：**先保证「不渲染」，再谈「摇不摇得掉」**。
