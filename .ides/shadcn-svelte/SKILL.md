---
name: shadcn-svelte
description: Manages shadcn-svelte components and projects — adding, updating, fixing, debugging, styling, and composing UI. Provides project context, component docs, and usage examples. Applies when working with shadcn-svelte, the CLI, design-system presets, or any project with a components.json file. Also triggers for "shadcn-svelte init", "add component", registry URLs, building a design system, or applying a DESIGN.md or brand spec to shadcn-svelte. ⚠️ **legion 的 UI 标准技能**（AGENTS.md §2.3 铁律 4）—— 中文触发词：写界面 / 组件 / 控件 / 按钮 / 弹窗 / 表单 / 输入框 / 下拉菜单 / 侧栏 / 卡片 / 表格 / 徽章 / 主题色 / 暗色模式 / 间距 / 圆角 / 排版 / tailwind / utility 类 / 样式 / 视觉。**新 UI 一律先查这里有没有现成组件，再决定写不写。** 文件末尾有「legion 本地约定」一节（本项目 hand 配的 components.json + 四条踩过的坑）。
user-invocable: false
allowed-tools: Bash(npx shadcn-svelte@latest *), Bash(pnpm dlx shadcn-svelte@latest *), Bash(bunx --bun shadcn-svelte@latest *)
---

# shadcn-svelte

A framework for building UI, components, and design systems for Svelte. Components are added as source to the user's project via the CLI.

> **IMPORTANT:** Run all CLI commands using the project's package runner: `npx shadcn-svelte@latest`, `pnpm dlx shadcn-svelte@latest`, or `bunx --bun shadcn-svelte@latest` — based on the project's package manager. Examples below use `npx shadcn-svelte@latest` but substitute the correct runner for the project.

## Current Project Context

Read `components.json` at the project root and, when you need the live file layout, list the directory given by the `aliases.ui` path (resolved with the same rules as the CLI).

## Imports (Svelte)

Each component lives in its own folder with an `index.ts` barrel. Match the [installation docs](https://shadcn-svelte.com/docs/installation):

- **Multi-part components** (dialog, select, card, field, tabs, …): `import * as Dialog from "$lib/components/ui/dialog"` then `Dialog.Content`, `Dialog.Title`, `Card.Root`, `Card.Header`, etc. — whatever the barrel exports (short names and/or `Root as …` aliases).
- **Single-component barrels** (only one meaningful component in the folder): **named imports** — `import { Button } from "$lib/components/ui/button"` and `<Button>`, not `import * as Button` + `Button.Root`. Same pattern for `{ Input }`, `{ Badge }`, `{ Spinner }`, `{ Checkbox }`, `{ Separator }`, `{ Skeleton }`, etc.

```ts
import * as Dialog from "$lib/components/ui/dialog";
import { Button } from "$lib/components/ui/button";
import { Separator } from "$lib/components/ui/separator";
```

Use the real aliases from `components.json` (often `$lib/components/ui/...`), not hardcoded paths.

## Principles

1. **Use existing components first.** Run `npx shadcn-svelte@latest add` with no arguments to browse available components, or check [Components](https://shadcn-svelte.com/docs/components) before writing custom UI.
2. **Compose, don't reinvent.** Settings page = Tabs + Card + form controls. Dashboard = Sidebar + Card + Chart + Table.
3. **Use built-in variants before custom styles.** `variant="outline"`, `size="sm"`, etc.
4. **Use semantic colors.** `bg-primary`, `text-muted-foreground` — never raw values like `bg-blue-500`.

## Critical Rules

These rules are **always enforced**. Each links to a file with Incorrect/Correct code pairs.

### Styling & Tailwind → [styling.md](./rules/styling.md)

- **`class` for layout, not styling.** Never override component colors or typography.
- **No `space-x-*` or `space-y-*`.** Use `flex` with `gap-*`. For vertical stacks, `flex flex-col gap-*`.
- **Use `size-*` when width and height are equal.** `size-10` not `w-10 h-10`.
- **Use `truncate` shorthand.** Not `overflow-hidden text-ellipsis whitespace-nowrap`.
- **No manual `dark:` color overrides.** Use semantic tokens (`bg-background`, `text-muted-foreground`).
- **Use `cn()` for conditional classes.** Don't write manual template literal ternaries.
- **No manual `z-index` on overlay components.** Dialog, Sheet, Popover, etc. handle their own stacking.

### Forms & Inputs → [forms.md](./rules/forms.md)

- **Forms use `Field.FieldGroup` + `Field.Field`.** Never use raw `div` with `space-y-*` or `grid gap-*` for form layout.
- **`InputGroup` uses `InputGroup.Input`/`InputGroup.Textarea`.** Never raw `Input`/`Textarea` inside `InputGroup.Root`.
- **Buttons inside inputs use `InputGroup.Root` + `InputGroup.Addon`.**
- **Option sets (2–7 choices) use `ToggleGroup`.** Don't loop `Button` with manual active state.
- **`Field.FieldSet` + `Field.FieldLegend` for grouping related checkboxes/radios.** Don't use a `div` with a heading.
- **Field validation uses `data-invalid` + `aria-invalid`.** `data-invalid` on `Field`, `aria-invalid` on the control. For disabled: `data-disabled` on `Field`, `disabled` on the control.

### Component Structure → [composition.md](./rules/composition.md)

- **Items always inside their Group.** `Select.Item` → `Select.Group`. `DropdownMenu.Item` → `DropdownMenu.Group`. `Command.Item` → `Command.Group`.
- **Custom triggers.** Wrap controls in `Dialog.Trigger` / `AlertDialog.Trigger`, or control open state with `bind:open` on the root — see component docs.
- **Dialog, Sheet, and Drawer always need a Title.** `Dialog.Title`, `Sheet.Title`, `Drawer.Title` required for accessibility. Use `class="sr-only"` if visually hidden.
- **Use full Card composition.** `Card.Header`/`Card.Title`/`Card.Description`/`Card.Content`/`Card.Footer`. Don't dump everything in `Card.Content`.
- **Button has no `isPending`/`isLoading`.** Compose with `Spinner` inside `Button` + `disabled`; use `data-icon="inline-start"` / `inline-end` on `Spinner` for correct spacing (`import { Button }`, `import { Spinner }`).
- **`Tabs.Trigger` must be inside `Tabs.List`.** Never render triggers directly in `Tabs`.
- **`Avatar` always needs `Avatar.Fallback`.** For when the image fails to load.

### Use Components, Not Custom Markup → [composition.md](./rules/composition.md)

- **Use existing components before custom markup.** Check if a component exists before writing a styled `div`.
- **Callouts use `Alert`.** Don't build custom styled divs.
- **Empty states use `Empty`.** Don't build custom empty state markup.
- **Toast via `svelte-sonner`.** Use `toast()` from `svelte-sonner` with the Sonner component from your UI folder.
- **Use `Separator`** instead of `<hr>` or a `div` with border-only classes.
- **Use `Skeleton`** for loading placeholders. No custom `animate-pulse` divs.
- **Use `Badge`** instead of custom styled spans.

### Icons → [icons.md](./rules/icons.md)

- **Icons in `<Button>` use `data-icon`.** `data-icon="inline-start"` or `data-icon="inline-end"` on the icon.
- **No sizing classes on icons inside components.** Components handle icon sizing via CSS. No `size-4` or `w-4 h-4`.
- **Pass icons as components.** Import from the configured `iconLibrary` (e.g. `@lucide/svelte`), not string keys.

### CLI

- **Presets** — copy the encoded string from the design-system builder on [shadcn-svelte.com](https://shadcn-svelte.com) and pass it to `npx shadcn-svelte@latest init --preset <code>`.

## Key Patterns

These are the most common patterns that differentiate correct shadcn-svelte code. For edge cases, see the linked rule files above.

```svelte
<script lang="ts">
  import * as Field from "$lib/components/ui/field";
  import { Input } from "$lib/components/ui/input";
  import { Button } from "$lib/components/ui/button";
  import SearchIcon from "@lucide/svelte/icons/search";
  import { Badge } from "$lib/components/ui/badge";
  import * as Avatar from "$lib/components/ui/avatar";
</script>

<!-- Form layout: Field.FieldGroup + Field.Field, not div + Label. -->
<Field.FieldGroup>
  <Field.Field>
    <Field.FieldLabel for="email">Email</Field.FieldLabel>
    <Input id="email" />
  </Field.Field>
</Field.FieldGroup>

<!-- Validation: data-invalid on Field, aria-invalid on the control. -->
<Field.Field data-invalid>
  <Field.FieldLabel for="email">Email</Field.FieldLabel>
  <Input id="email" aria-invalid />
  <Field.FieldDescription>Invalid email.</Field.FieldDescription>
</Field.Field>

<!-- Icons in buttons: data-icon, no sizing classes. -->
<Button>
  <SearchIcon data-icon="inline-start" />
  Search
</Button>

<!-- Spacing: gap-*, not space-y-*. -->
<div class="flex flex-col gap-4"></div>

<!-- Equal dimensions: size-*, not w-* h-*. -->
<Avatar.Root class="size-10">
  <Avatar.Image src="/u.png" alt="User" />
  <Avatar.Fallback>U</Avatar.Fallback>
</Avatar.Root>

<!-- Status colors: Badge variants or semantic tokens, not raw colors. -->
<Badge variant="secondary">+20.1%</Badge>
```

## Component Selection

| Need                       | Use                                                                                                 |
| -------------------------- | --------------------------------------------------------------------------------------------------- |
| Button/action              | `Button` with appropriate variant (`import { Button }`)                                             |
| Form inputs                | `Input`, `Select`, `Combobox`, `Switch`, `Checkbox`, `RadioGroup`, `Textarea`, `InputOTP`, `Slider` |
| Toggle between 2–5 options | `ToggleGroup.Root` + `ToggleGroup.Item`                                                             |
| Data display               | `Table`, `Card`, `Badge`, `Avatar`                                                                  |
| Navigation                 | `Sidebar`, `NavigationMenu`, `Breadcrumb`, `Tabs`, `Pagination`                                     |
| Overlays                   | `Dialog` (modal), `Sheet` (side panel), `Drawer` (bottom sheet), `AlertDialog` (confirmation)       |
| Feedback                   | `svelte-sonner` (toast), `Alert`, `Progress`, `Skeleton`, `Spinner`                                 |
| Command palette            | `Command` inside `Dialog`                                                                           |
| Charts                     | `Chart` (LayerChart)                                                                                |
| Layout                     | `Card`, `Separator`, `Resizable`, `ScrollArea`, `Accordion`, `Collapsible`                          |
| Empty states               | `Empty`                                                                                             |
| Menus                      | `DropdownMenu`, `ContextMenu`, `Menubar`                                                            |
| Tooltips/info              | `Tooltip`, `HoverCard`, `Popover`                                                                   |

## Key Fields

Use `components.json` and the filesystem — not a separate `info` command:

- **`aliases`** → use the actual alias prefix from config (e.g. `$lib/`), never hardcode unrelated projects.
- **`tailwind.css`** → the global CSS file where theme variables live. Edit this file for theme tweaks; don't add a second globals file unless the user already uses one.
- **`style`** → visual treatment (e.g. `nova`, `vega`, …) and registry style path.
- **`iconLibrary`** → determines icon packages (`@lucide/svelte`, `@tabler/icons-svelte`, etc.). Never assume `@lucide/svelte`.
- **`registry`** → where the CLI fetches components; default official registry at `shadcn-svelte.com`.
- **`resolvedPaths`** (conceptual) → the CLI resolves `aliases` to absolute paths; list `aliases.ui` on disk to see installed components.

See [cli.md](./cli.md) for commands and flags.

## Component Docs, Examples, and Usage

Open `https://shadcn-svelte.com/docs/components/<name>.md` for docs and examples. **When creating, fixing, debugging, or using a component, read the official page first** so you follow the documented APIs.

## Workflow

1. **Get project context** — read `components.json` and list the UI components directory when needed.
2. **Check installed components first** — before running `add`, list files under the resolved `ui` path. Don't import components that haven't been added, and don't re-add ones already present unless updating.
3. **Discover components** — `npx shadcn-svelte@latest add` with no arguments (interactive list), or the docs site.
4. **Install or update** — `npx shadcn-svelte@latest add <name>` or a registry **URL**. To refresh existing files from the registry, use `npx shadcn-svelte@latest update` (see [cli.md](./cli.md)).
5. **Fix imports in third-party / URL-added items** — After adding from a custom registry URL, check for hardcoded paths that don't match the project's `aliases`. Rewrite imports to use the project's `ui` / `lib` aliases from `components.json`.
6. **Review added components** — After adding, **read the added files** and verify composition (groups, titles, validation attrs). Align icon imports with `iconLibrary`.
7. **Remote registry items** — Adding by URL is explicit; if the user wants a component from an unknown source, confirm the registry URL or item before running `add`.

## Design Systems from DESIGN.md

When the user asks for a design system from a `DESIGN.md` (or a brand spec), with or without a preset, follow [design-system.md](./design-system.md) end to end:

1. For a new app, scaffold SvelteKit with `npx sv create <app>` (or Svelte + Vite when requested), then initialize with `npx shadcn-svelte@latest init --preset <code>`. Without a code, pick a style that fits the DESIGN.md and pass its name, e.g. `init --preset luma`; React preset codes and scaffolding flags do not apply. In an existing app, preserve local customizations.
2. Install every component with `add --all --yes` in a new app; add only missing components in an existing one.
3. Read the DESIGN.md frontmatter, Do's and Don'ts, and Known Gaps before editing.
4. Map its tokens onto the variables in `components.json`'s `tailwind.css`. Pin the radius scale, shadows, fonts and `type-*` utilities.
5. Restyle installed `tailwind-variants` variants and associated style CSS. Change control heights together.
6. Build the page per [design-system-page.md](./design-system-page.md): contrast-checked color roles, type specimens, pinned state matrices, edge cases, do/don't pairs, recipes. Check imports with `scripts/showcase-coverage.mjs`, then verify every component renders.
7. Verify in a browser: `svelte-check`, production build including SSR, no console errors, loads at the top, no horizontal overflow, dark mode.

## Updating Components

Use the **`update`** command to pull the latest registry versions of components already in the project. Review changes with `git diff` after `update`.

1. Commit or stash local work.
2. Run `npx shadcn-svelte@latest update [component]` or `--all`.
3. Resolve merge conflicts if you had customized files.
4. **Never use `--overwrite` on `add` without the user's explicit approval** when it would destroy intentional edits.

## Quick Reference

```bash
# Initialize shadcn-svelte in your project.
npx shadcn-svelte@latest init

# Initialize with a preset string from the docs site builder.
npx shadcn-svelte@latest init --preset <code>

# Build a design system (scaffold an app first; follow design-system.md).
npx sv create my-ds
cd my-ds
npx shadcn-svelte@latest init --preset <code>
npx shadcn-svelte@latest add --all --yes

# Add components (interactive when run with no names).
npx shadcn-svelte@latest add
npx shadcn-svelte@latest add button card dialog
npx shadcn-svelte@latest add --all

# Update components already installed.
npx shadcn-svelte@latest update button
npx shadcn-svelte@latest update --all --yes

# Build a custom registry (registry authors).
npx shadcn-svelte@latest registry build
```

**Registry:** default `https://shadcn-svelte.com/registry` — override in `components.json` if needed.  
**Docs:** [shadcn-svelte.com](https://shadcn-svelte.com)

## Detailed References

- [rules/forms.md](./rules/forms.md) — Field.FieldGroup, Field.Field, InputGroup, ToggleGroup, Field.FieldSet, validation states
- [rules/composition.md](./rules/composition.md) — Groups, overlays, Card, Tabs, Avatar, Alert, Empty, Toast, Separator, Skeleton, Badge, Button loading
- [rules/icons.md](./rules/icons.md) — data-icon, icon sizing, passing icon components
- [rules/styling.md](./rules/styling.md) — Semantic colors, variants, class, spacing, size, truncate, dark mode, cn(), z-index
- [cli.md](./cli.md) — Commands, flags, registry
- [customization.md](./customization.md) — Theming, CSS variables, extending components
- [design-system.md](./design-system.md) — DESIGN.md to a themed Svelte app: scaffolding, style selection, tokens, geometry, fonts, verification
- [design-system-page.md](./design-system-page.md) — Foundations, component tiers, pinned state matrices, contrast pairs, edge cases, recipes

---

# legion 本地约定（不是上游内容，本项目自加，2026-11-11）

> 上面是 shadcn-svelte 官方 skill 原文（随上游更新可以整段替换）。
> **下面这段是本项目的适配** —— 上游不知道我们的情况，不读这段会踩坑。
> ⚠️ 冲突时**以本节为准**（我们的 `components.json` 是手配的，不是 CLI init 出来的）。

## 0. 铁律

**UI 一律走 Tailwind + shadcn。** 新面板先查 shadcn 有没有现成组件 ——
有就用，**禁止手搓控件**。确有必要手搓的要先问煊（判据见 `AGENTS.md` §2.3 第 4 条）。

现成组件和官方示例去哪查（**别只查线上 registry** —— 它落后于本地仓库）：

| 查什么 | 去哪 |
|---|---|
| 有哪些组件 | `crates/legion-webui/src/lib/components/ui/`（27 个，已装） |
| 官方用法示例 | `~/Documents/shadcn-svelte/docs/src/lib/registry/examples/` |
| 组件源码（含未发布的） | `~/Documents/shadcn-svelte/docs/src/lib/registry/ui/` |

⚠️ **2026-11-11 踩过**：只查线上 `registry/index.json`（206 条）就断定
「shadcn 没有气泡组件」，被煊当场纠正 —— 本地仓库里 `bubble` / `message` /
`message-scroller` / `attachment` / `trace` 全套都在，只是还没发布。
**先 `find` 本地仓库，再下结论。**

## 1. 本项目的 Tailwind 是 **v4（CSS-first）**，不是 v3

没有 `tailwind.config.js`，配置全在 `src/tailwind.css`：
`@theme inline`（变量映射）+ `@custom-variant dark` + `@layer` 声明。

- 变量表 **`src/tailwind.css`**（shadcn 语义层）· 老 legion token 在 **`src/app.css`**
- `main.ts` 里 `tailwind.css` **排在 `app.css` 之后** —— 这是有意的（utilities 要能盖住 scoped 样式）

## 2. ⚠️⚠️ 四条只能踩一次就记住的

### ① 不引 preflight —— 代价是**裸元素露 UA 默认值**

实测开 preflight：**277/279 个节点被洗**（`html{line-height:1.5}` 撞上 `app.css` 的 body）
⇒ 永远不开。补偿在 `app.css` 的 `@layer base` 里（`button/input/textarea/select` reset）。

**症状**：shadcn 的 `ghost` / `link` 按钮底色是 `rgb(239,239,239)`（`buttonface`），
`outline` 的文字是 `rgb(0,0,0)`（`buttontext`）—— 都是 UA 默认值，不报错、看着像样式没生效。

### ② 无层 CSS 永远赢 layered utilities（静默，不报错）

`app.css` 里组件 scoped 样式是**无层**的，utilities 住 `@layer utilities`。
CSS 规则 **unlayered > layered**。

| 该属性在旧 scoped CSS 里 | 结果 |
|---|---|
| **有** | ❌ utility 被压死（**不报错**） |
| **没有** | ✅ utility 生效 |

**⇒ 把一个元素迁到 utilities，必须同时删掉旧 CSS 里对应的那条规则。是 1:1 替换，不是叠加。**

### ③ `--accent` 两边**语义相反** —— 已修，别再踩

| | 含义 |
|---|---|
| shadcn | hover / 选中态的**浅灰底** |
| legion | **暖橙强调色**（`#9c6400` / `#f5a524`） |

处理：`tailwind.css` 里 `--color-accent: var(--hover)`（**指向 legion 的悬停 token**），
并且**删掉了 `tailwind.css` 自己那三份 `--accent` 定义** ⇒ `app.css` 是唯一事实源。

⚠️ 别在 `tailwind.css` 的 `:root` 里再加 `--accent` —— 它后加载，会把全仓
90 处 `var(--accent)` 的暖橙**静默覆盖成灰**。

### ④ dark 变体认 `[data-theme="dark"]`，不认 `.dark`

```css
@custom-variant dark (&:where([data-theme="dark"], [data-theme="dark"] *));
```

主题切换只改 `:root` 的 `data-theme` 一个属性。**别写 `class="dark"`**。
`light-dark()` 是两套值的表达式 —— 老 token 和新 token 都用它，判据才一致。

## 3. 两套 token 并存（现状，不是终态）

- **shadcn 语义层**（`--background` / `--foreground` / `--muted` …）：新代码用这个，写 `bg-background` / `text-muted-foreground`
- **老 legion token**（`--pane` / `--text-1` / `--accent-soft` …）：9973 行老 CSS 还在引用，**一个都不删**

⚠️ **老的东西不等于要赶紧删** —— 它们是唯一能 `grep` 出「哪里还欠着」的地图。
清扫工具：`node scripts/token-probe.mjs`（`--by-token` / `--by-file`）。

## 4. 组件是 copy-in 的源码 —— 能改，但要知道代价

`npx shadcn-svelte@latest add <组件>` 会把 `.svelte` **写进我们仓库**，之后就是我们的代码。

- ⚠️ **能不改就不改** —— `add` 同名组件会**重新生成覆盖**，改动全没
- 已经改过的（目前只有 1 处）都在代码里标了原因，改之前先读

**装组件**：
```bash
cd crates/legion-webui
npx shadcn-svelte@latest add <name> --yes --no-deps-install
```
⚠️ 不加 `--yes` 会卡在交互式提问（`--overwrite` 处理已存在文件的覆盖）。

## 5. 从本地仓库 copy 未发布的组件

registry 里没有的（`bubble` / `message` / `trace` / `attachment` …）从本地仓库拷：

```bash
cp -R ~/Documents/shadcn-svelte/docs/src/lib/registry/ui/<name> \
      crates/legion-webui/src/lib/components/ui/
```

⚠️ **搬组件 = 搬 `.svelte` + 搬它的 `@apply` 样式**。
那些组件的样式不在 `.svelte` 里，在 registry 的 `style-luma.css` 里用 `@apply` 写的
（搜 `/* MARK: <组件名> */`）。**只拷 `.svelte` = 拷了个空壳**（类名在，规则没有）。

⚠️ 有的组件依赖**未发布的 npm 包**（如 `message-scroller` → `@shadcn-svelte/primitives`），
`add` 或 import 会失败 —— 先确认，别硬搬。

## 6. 换组件时最容易丢的三样（实测踩过）

换壳/换基元时，**旧手搓 CSS 里有「不在新组件职责内但要保留」的东西**：

| 例子 | 丢了会怎样 |
|---|---|
| `data-resize-edge` | 拖拽手柄找不到定位基准，跑进元素内部，多一条平行的线 |
| `h-auto` | `InputGroup.Root` 自带 `h-8`，把内部的富文本编辑器压死 |
| `w-[var(--content-w)] mx-auto` | 输入框撑满面板，跟消息流不再等宽 |

**做法：改之前先读旧 CSS 那一整块，逐条问「这条靠谁来实现」。**

## 7. 本地验证

```bash
cd crates/legion-webui
npm run dev            # 快通道 :1420
npx svelte-check --threshold error
npm run check:tokens   # ⚠️ 认不出「class 里写死的值」，也认不出「变量被上游覆盖」
```

⚠️ **闸门会骗人**：`check:tokens` 扫的是 CSS 声明，`gap-[10px]` 搬到 class 名里它就看不见了
（欠债数字反而下降）。**真正的判据是量 computed style**，不是闸门绿。
