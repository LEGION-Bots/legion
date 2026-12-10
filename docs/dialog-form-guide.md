# Dialog 表单装配规范（legion WebUI）

> **状态**：规范 v1 · 2026-12-10
> **适用范围**：`crates/legion-webui/src/lib` 下所有含 `Dialog.Content` 的表单
> **事实源**：shadcn-svelte 官方 `rules/forms.md` + 仓库内真样板 `src/lib/schedule/NewAlarmDialog.svelte`
> **证据分级**：`亲验` = 读过源码 / 跑过探针；`推断` = 由规范推导；`待查证` = 未逐个核对
> 文中行号是 2026-12-10 的快照，**行号会漂，以组件名和用法为准**。

---

## 0. 一句话

**用现成的 `Field` / `ToggleGroup` / `FieldDescription` 装配，别手搓裸 `div` + `Button` 切换。**
规范化的是**结构**，不是外观——改完看着应该跟现状几乎一样。用户"还不如维持现状"的直觉是对的：我们追求的从来不是把表单变花，而是让每个 dialog 用同一套零件、同一个节奏。

---

## 1. 为什么有这份文档（散装的根因）

2026-12-10 调查 `InstallDialog.svelte`（MCP 安装弹窗）"散装"的结论，经过一整轮反复后定稿：

- **不是 shadcn 丑**。shadcn 给的是零件 + 装配规范（`Field`/`ToggleGroup`），`Field`（11 个组件文件）和 `ToggleGroup` 在仓库里都装好了（`亲验`）。
- **是这张表单绕开了规范**：每个字段是裸 `div class="flex flex-col gap-1.5"` + 裸 `Label` + `Input` + 一行 `span.text-xs.text-muted-foreground`（`亲验`，InstallDialog 名称/显示名/运行方式字段）。
- **toggle 全手搓**：`Button variant={选中 ? "default" : "outline"}` 循环——选中是黄实底块、未选中是灰描边块，两种材质拼一排（`亲验`，InstallDialog 的"表单/JSON"tab、"运行方式"、"装给"）。
- **散装的四个具体形状**：节奏忽紧忽松（字段内 6px / 字段间 16px）· 手搓 toggle 两种材质 · `Input` h-8 与 `sm` Button h-7 高度不齐 · "装给"14 个彩色 chip 无容器、语义是单选却长得像多选 pill（`亲验` + 快通道探针）。

> [!IMPORTANT]
> **走了又撤回的弯路，留档防复发**：我曾做对比图，给 `Field.FieldGroup` 加了"基本信息 / 连接方式 / 装给"三个大分区标题，还纠结标题该比字段标签大还是小。**这是错的**——shadcn 官方示例从不给 `FieldGroup` 加标题，`FieldLegend` 只用于给一组 checkbox/radio 加小标题（`forms.md:184`），真样板 `NewAlarmDialog` 也没有大分区标题（`亲验`）。用户当场说"还不如维持现状"，是对的。**别再给 FieldGroup 造标题。**

---

## 2. 真样板：`NewAlarmDialog.svelte`（t3，2026-12-10 合并）

全仓**唯一**已按规范装配的 dialog 表单。以它为基准，不要另起炉灶（`亲验`，逐行读源码）：

| 做法 | 位置 | 实证 |
|---|---|---|
| `import * as Field / ToggleGroup` | 文件头 | 两者都从 `$lib/components/ui/...` 正规 import |
| `<Field.FieldGroup class="gap-5 py-2">` 作总容器 | 表单起点 | 整个表单裹在一个 FieldGroup 里，**没有大分区标题** |
| `<Field.FieldDescription>` 放说明文字 | 多处 | 取代裸 `span.text-xs.text-muted-foreground` |
| `<ToggleGroup.Root>` + `<ToggleGroup.Item>` 做 4 选 1 | trigger 四档 | 不是 Button 循环 |
| `<Field.FieldSet class="border-0">` + `<Field.FieldLegend>` 给"星期多选"分组 | 每周分支 | `border-0` 是必须的，见 §5 |

**关键结论**：这份样板证明了"规范化"和"维持现状视觉"不冲突——它就是照着官方规范写、且已被煊验收过（快通道 CDP 真点过）的表单。

---

## 3. 铁律（Hard Rules）

### 3.1 必须（MUST）

| # | 规则 | 依据 |
|---|---|---|
| M1 | 表单布局用 `Field.FieldGroup` + `Field.Field`，**不用裸 `div` + `space-y-*` / `grid gap-*`** | `forms.md:16`；官方铁律 |
| M2 | 2–5 个选项的切换用 `ToggleGroup.Root` + `ToggleGroup.Item`，**不 `each` + `Button variant` 手搓选中态** | `forms.md:125`；InstallDialog 反例；t3 样板 |
| M3 | 说明/提示文字用 `Field.FieldDescription`，**不用裸 `span.text-xs.text-muted-foreground`** | `forms.md`；t3 样板 |
| M4 | 字段标签用 `Field.FieldLabel`；视觉隐藏时用 `class="sr-only"` | `forms.md:26,36` |
| M5 | 相关 checkbox / radio / switch 分组用 `Field.FieldSet` + `Field.FieldLegend` | `forms.md:184` |
| M6 | `Field.FieldSet` **必须显式加 `border-0`** | t3 样板注释：`<fieldset>` 带 UA 默认 `2px groove`，app.css 没 reset（`亲验`，快通道探针也踩过） |
| M7 | `Dialog.Content` 必须有 `Dialog.Title`；无可见标题就 `class="sr-only"` | shadcn `composition.md` 铁律 |
| M8 | 同一行控件高度一致：`Input` 默认 h-8，同行 Button 不要用 `size="sm"`(h-7) 混排 | 快通道 computed 实测（`亲验`） |
| M9 | 校验态用 `Field.Field[data-invalid]` + 控件 `aria-invalid`；禁用态 `data-disabled` + `disabled` | `forms.md:210` |
| M10 | 图标在 Button 内用 `data-icon`，不加尺寸类；颜色走语义 token；dark 认 `[data-theme="dark"]` 不认 `.dark`；不引 preflight | shadcn-svelte 本地约定 |

### 3.2 禁止（NEVER）

| # | 规则 | 依据 |
|---|---|---|
| N1 | **不给 `Field.FieldGroup` 加大分区标题**（"基本信息/连接方式/装给"这类） | 官方示例 + t3 样板都没有；§1 弯路 |
| N2 | 不用彩色 chip / 手搓 pill 做单选 | InstallDialog"装给"是反例 |
| N3 | 不在 `tailwind.css` 定义 `--accent`——`app.css` 是品牌色唯一事实源 | shadcn-svelte 本地约定 §2③ |
| N4 | 不改全局品牌色（当前琥珀色是煊 2026-11-20 拍的，对比度已验） | app.css 注释；本轮调查定论 |
| N5 | 不把 preset code 当主题事实源、不跑 `apply --only theme` / `init --preset` | 本轮实测：会重装组件、改手配 `components.json`、把 primary 硬写进 tailwind.css |

---

## 4. 装配 checklist（改一个 dialog 时逐条过）

- [ ] 总容器是 `Field.FieldGroup`，**没有**自造大分区标题（N1）
- [ ] 每个字段是 `Field.Field` + `Field.FieldLabel` + 控件（`Input`/`Select`/`Switch`…）
- [ ] 说明文字走 `Field.FieldDescription`
- [ ] 选项切换（2–5 项）走 `ToggleGroup`；超过 5 项另议（见 §8 待定）
- [ ] checkbox/radio 分组走 `Field.FieldSet class="border-0"` + `Field.FieldLegend`
- [ ] 保留所有 `data-testid`（快通道 / 真机断言靠它）——规范化只换装配，不动测试锚点
- [ ] 保留所有条件逻辑（编辑态只读、加载态不渲染空表、回执顺序等）——它们有 bug 背景，见源码注释
- [ ] 控件高度一致、图标走 `data-icon`、颜色走 token
- [ ] 快通道前后截图：字段对齐、toggle 材质、无重叠/截断/多余灰框
- [ ] `svelte-check` + `check:tokens` / `check:i18n` / `check:tailwind-classes` 全绿
- [ ] 真 Tauri 壳里点过才算真验（快通道 ≠ 真包）

---

## 5. 已踩的坑（别再踩）

| 坑 | 症状 | 正解 |
|---|---|---|
| `Field.FieldSet` 的默认边框 | 渲染出 `<fieldset>` 带 `border: 2px groove`，app.css 没 reset，每个分区多一圈灰框、顶部被顶成 U 形 | 显式 `class="border-0"`（M6） |
| 手搓 toggle 材质不一 | 选中黄实底 + 未选中灰描边，两种材质拼一排 | `ToggleGroup`（M2） |
| 高度不齐 | `Input` h-8 与 `sm` Button h-7 混排，baseline 错开 | 同行同高（M8） |
| 自造分区标题 | 小灰字标题比字段标签还小还淡，层级倒挂 | 别造（N1）；t3 样板证明不需要 |
| chip 无容器 | 14 个彩色头像 chip flex-wrap 铺四行，单选长得像多选 | 见 §8 待定 |
| 判据自身出错 | `check:tokens` 扫 CSS 声明，`gap-[10px]` 搬进 class 名就看不见；注释里的 `.hljs-*` 被当成已定义 | **真判据是量 computed style**，不是闸门绿；新检查先让它红一次 |

---

## 6. 全仓 dialog 现状清单（2026-12-10 亲验 grep）

| 文件 | 行数 | Field. | ToggleGroup | FieldSet | border-0 | 判定 |
|---|---:|---:|---:|---:|---:|---|
| `schedule/NewAlarmDialog.svelte` | 375 | 68 | 12 | 4 | 1 | ✅ **规范样板** |
| `mcp/InstallDialog.svelte` | 779 | 0 | 0 | 0 | 0 | ❌ 手搓（本次样板改造对象） |
| `mcp/RemoveDialog.svelte` | 85 | 0 | 0 | 0 | 0 | ❌ 手搓（简单，确认/删除类） |
| `account/TopupDialog.svelte` | 801 | 0 | 0 | 0 | 0 | ❌ 手搓（`待查证`：是否表单还是档位卡） |
| `update/UpdateDialog.svelte` | 219 | 0 | 0 | 0 | 0 | ❌ 手搓（`待查证`） |
| `components/SettingsPanel.svelte` | 419 | 0 | 0 | 0 | 0 | ⚠️ 3 处 Dialog.Content，多为设置项 |
| `settings/AvatarPickerDialog.svelte` | 206 | 0 | 0 | 0 | 0 | ❌ 手搓（`待查证`） |
| `settings/WeixinLoginDialog.svelte` | 337 | 0 | 0 | 0 | 0 | ❌ 手搓（`待查证`） |
| `settings/ProvidersSection.svelte` | 633 | 0 | 0 | 0 | 0 | ❌ 手搓（`待查证`） |
| `settings/PartnersSection.svelte` | 1518 | 0 | 10 | 0 | 0 | ⚠️ ToggleGroup 有 10 处但 Field.=0 |
| `records/RecordsDialog.svelte` | 1133 | 0 | 0 | 0 | 0 | ℹ️ 无 `Dialog.Content`，不在本规范范围 |

> ⚠️ 除 `NewAlarmDialog`（逐行读源码）和 `InstallDialog`（逐行读源码）外，其余只做了 grep 统计，**未逐个打开核对 markup**——`待查证`。别照搬 InstallDialog 的根因到它们身上。

---

## 7. 验收判据

1. 每个改过的 dialog：快通道前后对比截图——字段对齐、toggle 材质、高度一致、无重叠/截断/多余灰框。
2. 所有 `data-testid` 保留、原有条件逻辑不丢（列正负对照）。
3. `svelte-check` + `check:tokens` / `check:i18n` / `check:tailwind-classes` / `check:gates` 全绿。
4. 真 Tauri 壳点过 = 真验；只跑快通道要明说边界。
5. 负向注入：删掉 `border-0` / 把 `ToggleGroup` 换回 Button 循环，判据要能真红。

---

## 8. 边界与待定（不擅自改）

- **超过 5 项的单选（如 InstallDialog"装给"14 个 agent）**：`ToggleGroup` 官方建议 2–5 项，14 项直接套会很长。用什么形态（Select / 紧凑单选卡 / 保留按钮组但统一材质）是**设计决策，由煊拍板**，本规范不擅自定。
- **全局品牌色 / preset**：维持现状（琥珀色 + app.css 手写事实源），见 N4/N5。本轮已验过 yellow（对比度 1.49:1 不可读）、preset code 越界，结论是"现状本来就是对的"。
- **改造范围**：#1447 只统一 dialog 表单；`SettingsPanel.svelte` 等含设置项的 dialog 是否一并改，开工时逐个盘点后定。
- **快通道 ≠ 真包**：本规范和样板验证走 Vite 快通道（真组件 + 真 app.css/tailwind.css + 真 token），非 Tauri 真壳。

---

## 附：本轮调查的完整证据链

- 真样板：`src/lib/schedule/NewAlarmDialog.svelte`（t3，PR #1445，2026-12-10 20:04 合并）
- 反例原型：`src/lib/mcp/InstallDialog.svelte`
- 快通道对比图（rush 家目录）：`mcp-form-compare.png`（装配对比）、`primary-theme-compare.png`（主题色三栏）、`legend-compare.png`（分区标题——已判定为伪需求方向）
- issue：#1447（统一 dialog 表单样式）
