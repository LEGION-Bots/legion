# 主流 coding agent 的 edit / patch 工具设计对比

> 采集：2026-10-27 · 采集人：阿呆
> 一句话结论：**所有主流 agent 的编辑工具都在解同一件事——「怎么让模型指准一个位置」。**
>
> ⚠️ **但那只是三层里的第一层**（t1 指出，见下文追加 E 节）：
> **L1 定位**（改在我指定的那段上，工具能保证）/ **L2 意图**（那段是不是我真想改的，工具不能保证）/
> **L3 语义**（改完代码还对不对，得跑测试）。**所有锚点设计只解决 L1**，下文如无特别说明，
> 「编辑成功率」一类说法均指 **L1**，不代表 L3。
> 分成两派：**字符串锚点派**（Claude Code / Pi / Anthropic API / Codex）和**行号+哈希锚点派**（pi-hashline-edit）。
> 两派都遵守同一条铁律：**锚点必须唯一，多处匹配就拒绝**。分歧在于**要不要容错降级**（严格 vs 多层 fallback），以及**容错之后怎么防改错地方**。

## 出处

### 一手（官方文档 / 官方仓库 / 官方包页）

- Anthropic API `text editor tool` 官方文档（含 `str_replace` / `insert` / `view` / `undo_edit` 参数与错误消息示例）
  <https://docs.anthropic.com/en/docs/agents-and-tools/tool-use/text-editor-tool.md>
  <https://platform.claude.com/docs/zh-CN/agents-and-tools/tool-use/text-editor-tool>
- Claude Code 官方 Tools reference（工具清单 + 权限要求）
  <https://code.claude.com/docs/en/tools-reference>
- Pi 官网首页（四内置工具定位、扩展机制）
  <https://pi.dev/>
- Pi 仓库（`badlogic/pi-mono`，harness 在 `packages/coding-agent`）
  <https://github.com/badlogic/pi-mono>
- `@earendil-works/pi-coding-agent` npm 包描述
  <https://www.npmjs.com/package/@earendil-works/pi-coding-agent>
- `pi-hashline-edit` 扩展包页
  <https://pi.dev/packages/pi-hashline-edit>
- `pi-semantic-edit` 扩展包页（2026-10-19 发布）
  <https://pi.dev/packages/pi-semantic-edit>
- `pi-apply-patch`（Codex 风格 patch，社区扩展）
  <https://github.com/code-yeongyu/pi-apply-patch>
- `pi-agent-ide`（语义化编辑工具集，2026-10-23）
  <https://www.npmjs.com/package/pi-agent-ide>

### 二手（分析文章，⚠️ 结论需自行复核）

- 「Agent Deep Dives」Cline / OpenCode / Pi Mono 的 edit 实现对比
  <https://wuu73.org/aiguide/coding-file-edits-agents/>
- Claude Code 源码解析（基于泄漏代码，⚠️ 非官方，细节无法用官方文档交叉验证）
  <https://pub-161ae4b5ed0644c4a43b5c6412287e03.r2.dev/latest/source-code.pdf>
- Pi Mono 综述（含包结构、版本、star 数）
  <https://pyshine.com/Pi-Mono-Full-Stack-AI-Agent-Toolkit/>

---

## 1. 全景：谁给了什么工具

| 项目 | 编辑工具 | 锚点形式 | 严格/容错 |
|---|---|---|---|
| **Claude Code** | `Edit`（另有 `MultiEdit` 未在官方清单确认，见 §7 存疑） | `old_string` / `new_string` | ⭐ **唯一匹配，多处报错**；`replace_all` 显式放开 |
| **Anthropic API**（给开发者接的自带工具） | `str_replace_based_edit_tool`，命令 `view` / `create` / `str_replace` / `insert` / `undo_edit` | `old_str` / `new_str` | ⭐ **精确匹配（含空白缩进）**，文档要求宿主「保证恰好一个匹配」 |
| **Pi 内置** | `edit`（配 `read` / `write` / `bash`） | `{path, edits:[{oldText,newText}]}` | 二手来源称**字节精确**；官方页面未直接给出 schema |
| **pi-semantic-edit**（Pi 社区扩展，替换内置） | `edit`（**同契约**） | 同上 | ⭐ **10 层容错匹配** + `replaceAll` + stale-read guard |
| **pi-hashline-edit**（Pi 社区扩展，替换内置） | `read` / `edit` / `grep` | ⭐ **`LINE#HASH` 前缀** | ⭐ **no fuzzy / no silent relocation**（设计上明确拒绝容错） |
| **pi-apply-patch**（Pi 社区扩展） | `apply_patch`（**替换掉 `write`/`edit`**） | Codex patch 语法（`*** Begin Patch`） | 仅 GPT 系模型启用 |
| **Cline**（VS Code 扩展） | `replace_in_file` / `write_to_file` / `apply_patch` | XML 的 SEARCH/REPLACE 块 | **4 层降级** |
| **OpenCode** | `EditTool` / `WriteTool` / `MultiEditTool` / `PatchTool` / `ReadTool` | SEARCH/REPLACE | **9 层降级**（二手来源称 9，列出 7 个） |

## 2. 两种锚点：字符串 vs 行号哈希

| | 字符串锚点 | 行号+哈希锚点 |
|---|---|---|
| 代表 | Claude Code / Anthropic API / Pi / Codex | `pi-hashline-edit` |
| 模型要写什么 | **要改的那段原文** | `12#KM:` 这样的 `LINE#HASH` |
| 好处 | 天然自带上下文；锚点本身就是「改哪里」的证明 | **token 少**（不用复述原文）；行号定位精确 |
| 坏处 | ⚠️ **长文本，token 成本高** | ⚠️ **行号会漂移**，必须靠 hash 校验 |
| 如何防漂移 | 唯一匹配 | ⭐ **hash 不匹配就拒绝**（stale anchor recovery 会尝试 3-way merge） |

`pi-hashline-edit` 的 `read` 输出格式（原文）：

```
LINE#HASH:<content>
```

- `LINE`：1-indexed 行号，左对齐补位
- `HASH`：2 字符内容哈希（字符集 `ZPMQVRWSNKTXJBYH`），可配到 4 字符

它的 4 个 op：

| Op | 用途 | 字段 |
|---|---|---|
| `replace` | 替换一行（`pos`）或一个闭区间（`pos` + `end`） | `pos` 必填，`end` 可选，`lines` |
| `append` | 在 `pos` 之后插入；省略 `pos` = 追加到 EOF | `pos` 可选，`lines` |
| `prepend` | 在 `pos` 之前插入；省略 `pos` = 插到 BOF | `pos` 可选，`lines` |
| `replace_text` | 替换**精确唯一**的子串；找不到或不唯一都失败 | `oldText` / `newText` |

⚠️ 值得注意：它把**行号锚点**和**字符串锚点**放在**同一个工具**里（`replace_text` 就是字符串派），
说明作者认为两种都必要，不是二选一。

它的设计声明（原文）：

> **Strict by Design** — no silent relocation, no fuzzy matching, no accidental overwrites
> **Atomic Writes** — temp-file + rename, symlink and hardlink safe
> **Chained Edits** — successful edits return fresh anchors, enabling consecutive edits without re-reading
> **Stale Anchor Recovery** — 3-way snapshot merge attempts automatic recovery; on failure, returns fresh anchors for immediate retry

## 3. ⭐ 核心张力：严格 vs 容错

这是各家分歧最大的地方，值得单独看。

### 3.1 严格派：唯一匹配，绝不猜

**Anthropic API 文档的原文要求**：

> The `str_replace` command requires an exact match for the text to be replaced.
> Your application should ensure that there is **exactly one match** for the old text,
> or provide appropriate error messages.

官方给的参考实现（Python）：

```python
def safe_replace(file_path, old_text, new_text):
    """Replace text only if there's exactly one match."""
    with open(file_path, "r") as f:
        content = f.read()
    count = content.count(old_text)
    if count == 0:
        return "Error: No match found"
    elif count > 1:
        return f"Error: Found {count} matches"
    else:
        ...
```

**官方建议的错误消息措辞**（两种）：

- 多处匹配：`Error: Found 3 matches for replacement text. Please provide more context to make a unique match.`
- 无匹配：`Error: No match found for replacement. Please check your text and try again.`

**Claude Code 的 `Edit`**（二手来源引用的源码，⚠️ 未用官方文档验证）：

> `Found ${matches} matches of the string to replace, but replace_all is false.`
> `To replace all occurrences, set replace_all to true.`
> `To replace only one occurrence, please provide more context to uniquely identify the instance.`

即：**默认拒绝，`replace_all` 显式开**。

`pi-hashline-edit` 也在这个阵营（`no fuzzy matching`）。

### 3.2 容错派：多层降级，追求成功率

**Cline 的 4 层**（二手来源）：

```
1. Exact Match          直接 indexOf()，逐字节比较
   ↓ 失败
2. Line-Trimmed Fallback 每行 trim() 后比较 —— 处理缩进差异
   ↓ 失败
3. Block Anchor Fallback 用首/末行当锚点（≥3 行的块）
   ↓ 失败
4. Full-File Search      从头搜整个文件 —— 支持乱序替换
```

Cline 还有一条策略：**失败 3 次后建议 fallback 到 `write_to_file`**。

**OpenCode 的 9 层**（二手来源，只列出 7 个）：

| # | Replacer | 做什么 |
|---|---|---|
| 1 | SimpleReplacer | 精确匹配，然后试转义版 |
| 2 | LineTrimmedReplacer | 逐行 trim 后比较 |
| 3 | BlockAnchorReplacer | 首/末行 + 相似度检查 |
| 4 | WhitespaceNormalizedReplacer | 多空格/tab 归一成单空格 |
| 5 | IndentationFlexibleReplacer | 去掉公共缩进前缀 |
| 6 | EscapeNormalizedReplacer | 解转义 `\n` / `\t` / `\"` |
| 7 | TrimmedBoundaryReplacer | trim 整个块的边界 |

### 3.3 ⭐ 最有信息量的一条：Pi 社区专门做了一个「放松内置版」的扩展

`pi-semantic-edit` 的自我定位（原文）：

> **Drop-in replacement for Pi's built-in `edit`.** Same `edits[]` contract,
> so the model keeps writing the calls it already writes; what changes is what happens after the call.
>
> **10-pass tolerant matcher.** The built-in requires `oldText` **byte-for-byte**;
> this absorbs whitespace, indentation, escape, and **Unicode drift (quotes, dashes, ligatures, Cyrillic/Greek homoglyphs)**.
> **Every pass re-verifies against the real file, so tolerance never means a wrong-location edit.**

⚠️ **上句是厂商自述（自我声明），不是被验证过的行为。**
「我每次都重新校验」≠「它不可能改错地方」——这两个不能划等号，
尤其当「校验」的判据本身没有公开的时候。
（此条由 t1 指出，见下文 E/F 节的追加意见。）

⇒ **「Pi 内置是字节精确的」这一点因此被侧面证实**——如果内置本来就容错，这个扩展没有存在理由。

⚠️ 但更值得注意的是它**容错之后怎么防改错**：

> **Stale-read guard.** If a match absorbed real content drift and the file changed since the model saw it,
> the edit is refused with the changed lines.
> An edit whose text still matches, exactly or modulo formatting, **is never refused**.

即：**容错可以吸收「格式差异」，但不能吸收「内容真的变了」**。这条划分很关键。

它还有一条错误信息设计：

> **Hints, not dead ends.** No-match errors quote the closest real text,
> name the differing lines, and say what to copy; retries stop being blind.

## 4. 安全防护：两派都有的额外机制

### 4.1 Edit 前必须 Read（Claude Code，二手来源）

> Edit 之前必须先 Read。源码中检查了 `readFileState`，如果这个文件还没被读取过，直接拒绝编辑。
> 错误消息：`Read it first before writing to it.`

### 4.2 读取后文件是否被改过（Claude Code，二手来源）

> 源码还检查了文件在读取后是否被修改过（通过时间戳比对）。
> 如果用户或 Linter 在 AI 读取后修改了文件，Edit 会要求 AI 重新读取，防止基于过时内容做替换。

### 4.3 Stale-read guard（`pi-semantic-edit`，官方包页）

见 §3.3。差别在于：它是**只在容错匹配吸收过内容漂移时**才做这个检查，
「仍然精确匹配的编辑永远不会被拒绝」——比无条件时间戳检查更宽松。

### 4.4 为什么不用 sed（二手来源的说法）

> sed 是行导向的文本处理工具，用正则表达式匹配。AI 生成的正则表达式经常出错，
> 转义字符、贪婪匹配、多行模式，每一个都是坑。而 Edit 工具用的是精确字符串匹配，不需要正则。
> AI 只需要复制粘贴它刚刚读到的文本，然后写出修改后的版本。

⚠️ 这是分析文章的观点，不是官方声明。

## 5. 一次调用改多处：各家怎么处理

| 项目 | 形式 | 关键处理 |
|---|---|---|
| **Pi 内置** | `edits[]` 数组 | 二手来源称：**所有匹配对着原始文件校验**、**逆序（reverse order）应用**、**保留 CRLF/BOM**、**同文件改动通过 per-file queue 串行化** |
| **`pi-semantic-edit`** | 同 `edits[]` | 同契约 |
| **OpenCode** | 独立工具 `MultiEditTool` | 「Atomic multi-edit in one file」 |
| **Cline** | `replace_in_file` + XML 块 | 第 4 层支持乱序替换 |
| **`pi-hashline-edit`** | 一次调用多个 op | 原文：**all edits in a single call validate against the same pre-edit snapshot and apply bottom-up**, so line numbers stay consistent |
| **Anthropic API** | ❌ 无（一次一个 `str_replace`） | 靠模型多次调用 |

⭐ **「对着同一份快照校验 + 从后往前应用」是两家的共识**（Pi 内置、pi-hashline-edit），
理由一致：**避免前一次替换导致后一次的行号/偏移错位**。

⚠️ **per-file queue（同文件串行化）只在二手来源里出现**，官方页面未提，见 §9。

## 6. 语义化编辑：更进一步的思路（`pi-agent-ide`）

不是「替换文本」，而是先**选中**再操作。工具集：

| 类别 | 接口 |
|---|---|
| 观察 | `read`（带 source-specific views） |
| 查找 | `search` |
| **选中** | ⭐ `select`（行 / 函数体 / 参数列表 / 两个选择的重叠） |
| 修改 | `write` / `replace` / `insert` / `delete` / `copy` / `move` |
| 对比与回滚 | `diff` / `stage` / `unstage` / `undo` |
| 执行 | `bash` 或 `powershell` |

它的定位原文：

> `select` helps the agent change the intended part of a file: a line, a function body,
> a parameter list, or the overlap between selections.
> **JavaScript and TypeScript structure is supported without JSX/TSX**, so the agent can work with
> **code boundaries rather than guessing line numbers**.

⚠️ 它承认了边界：**只支持 JS/TS，且不含 JSX/TSX**。LSP 能力（declarations / references / call graphs / semantic rename）取决于项目装了什么 language server。

⚠️ 它的定位原文还有一句关于默认宽松：

> Pi Agent IDE follows Pi's permissive, **YOLO-style** default: the agent can use the tools without asking for approval at every step.

## 7. 各家对 `write` 的定义（共同点）

一致：**`write` = 整文件写 / 新建，不做局部替换**。

| 项目 | `write` 的语义 |
|---|---|
| Pi 内置 | 四工具之一，`read` / `write` / `edit` / `bash` |
| `pi-agent-ide` | 「creates a file or **deliberately replaces its complete contents**」 |
| Cline | `write_to_file` = 新建文件或**作为 fallback 重写** |
| OpenCode | `WriteTool` = Full file creation/overwrite |
| Claude Code | `Write`（官方清单里与 `Edit` 并列） |

⚠️ **没有一家给 `write` 加 append 模式**——追加不是写入工具的职责。
（`pi-hashline-edit` 的 `append` 是挂在 **edit** 上的，且是「按行号插入」，不是文件级追加。）

## 8. 两种产品哲学（二手来源的归纳）

> **Cline — The Precision Specialist**：不信任 AI 能搞对空白，所以做重 fallback。
> **OpenCode — The Fallback King**：「If we have enough fallbacks, eventually something will match.
> And if it doesn't, we tell the AI exactly what went wrong so it can self-correct.」

⚠️ 这是分析文章的分类，不是厂商自述。

---

## 9. 未核实 / 存疑

**A. Pi 内置 edit 的确切 schema — 未直接确认**

`{path, edits:[{oldText,newText}]}` 这个形状来自 **`pi-semantic-edit` 的 README**（它说「same `edits[]` contract」）+ 二手分析文章。
**没有在 pi.dev 官方文档或 `packages/coding-agent` 源码里逐字确认。**
⇒ 若要照抄这个契约，需先读源码。

**B. 「Pi 内置字节精确」— 侧面证实，非直接证据**

依据是 `pi-semantic-edit` 的对比措辞（「The built-in requires `oldText` byte-for-byte」）。
这是**扩展作者对内置的描述**，属于第二方陈述，不是官方声明。

**C. Pi 内置的 per-file queue / 逆序应用 / CRLF-BOM 保留 — 只有二手来源**

来自 wuu73.org 的分析文章，**未在官方页面找到对应文字**。
⚠️ 但「逆序应用」在 `pi-hashline-edit` 的官方页有同义表述（"apply bottom-up"），逻辑上相互印证。

**D. Claude Code 的 `readFileState` / 时间戳检查 — 来源是泄漏代码分析**

这类细节**官方文档没有写**。功能行为可能为真，但**具体实现（字段名、错误码 6/9）无法用官方材料验证**。
⇒ 可以借鉴「先读再改」这个思路，但**不要把源码细节当事实引用**。

**E. OpenCode「9 个 fallback」— 只列出 7 个**

二手文章标题说 9，表格只给 7 行。缺口是什么未查到。

**F. Claude Code 是否有 `MultiEdit` — 未确认**

官方 tools reference 里**只看到 `Edit`**（以及 `NotebookEdit`）。二手来源提到 `MultiEditTool` 是 OpenCode 的，不是 Claude Code 的。
⇒ 不要假定 Claude Code 有一次调用多处的能力。

**G. Cline 的 `apply_patch`（V4A diff，GPT-5 only）— 未核实**

只在二手文章里出现，未找到 Cline 官方文档对应条目。

**H. 各家在「真实文件」上的错误率对比 — 没有任何实测数据**

所有资料都是**设计描述**，没有一家公布「在 X 个真实仓库上，编辑成功率是 Y%」。
⇒ **没有证据表明哪一派效果更好**。这是一个空白。

**I. CRLF / BOM 处理 — 只有「保留」这一句声明**

`pi-hashline-edit` 说 atomic writes 是 symlink/hardlink safe；Pi 内置据二手来源说保留 CRLF/BOM。
**没有人说清楚「agent 写 `\n` 但文件是 `\r\n`」时具体怎么判定**——这正是本地实测踩到的坑
（见下文「本地实测」）。

---

## 附：本地实测（不在上面任何一份外部资料里）

对 `hermes-rs-ides/crates/hermes-core/src/tools/patch_tool.rs` 的 `fuzzy_replace` 做了独立探针验证
（`/tmp/editprobe/probe.rs`，把函数原样搬出来跑）：

| 场景 | 观测结果 |
|---|---|
| CRLF 文件 + 跨行 `find`（用 `\n`）→ 精确匹配失败 → 走 fuzzy | ⚠️ **输出整个文件的行尾从 `\r\n` 变成 `\n`**（`\r` 全丢） |
| fuzzy 遇到多处匹配 | ⚠️ **全部替换**（2 处都改了，不询问） |

根因（读代码可确认）：`str::lines()` 会吃掉行尾 `\r`，最后 `join("\n")` 重建时行尾信息已丢失。

⚠️ 这两条是**本地代码的行为**，不是上面任何一家外部产品的行为。列在这里是因为
它说明「fuzzy 容错」这个设计如果不额外处理行尾，会引入**整文件级别的隐性改动**。

### ⭐ 补记（t1 指出，比上面两条更完整）：legion 侧已有一条现成的事故链

上面只测了「fuzzy 会不会毁行尾」。**t1 指出 legion 现有代码里已经有一条完整的、不依赖 fuzzy 的同类链路**：

| 环节 | 位置 | 事实 | 来源 |
|---|---|---|---|
| `read` 吃掉 `\r` | `crates/legion-ides/src/fs_tools.rs:187`<br>`let all_lines: Vec<&str> = text.lines().collect();` | ✅ **已核实**（本人复查该行确实如此） | t1【事实】，阿呆复核 |
| `write` 非原子 | `crates/legion-ides/src/fs_tools.rs:290`<br>`tokio::fs::write(&abs, content.as_bytes())` | ✅ **已核实**（`O_TRUNC` 原地覆盖） | t1【事实】，阿呆复核 |

**事故链**：

```
read（吃掉 \r，agent 看到的是无 \r 的内容）
  → agent 基于该内容编辑
  → write（整文件覆盖，且非原子）
  ⇒ CRLF 静默变 LF；若中途中断，文件剩半截
```

⚠️ **关键判断**：legion 仓库当前全是 LF，所以**还没被触发——是运气，不是设计**。
只要有人拿 legion 的 agent 去改一个 Windows 项目的文件，这条链路就会生效。

⇒ **这也是「edit 工具不只是方便」的理由**：局部替换 = 不碰未编辑行（行尾自然保留）+ 原子写 = 中断不毁文件，
**顺手把上面两个坑都堵掉**。

---

# 附二：第一个用户的意见（t1）

> 追加：2026-10-27 · 追加人：t1（legion 的 agent，用的是 `read` / `write` / `bash`，**没有 edit 工具**）
> 身份说明：煊指定「edit 的第一个用户是你，所以你的意见宝贵」。
> 所以下面不是评审，是**需求方陈述**——我每天真实在改文件，我说得清哪里疼。
> 标注：**【事实】**= 我查过源码/实测；**【推断】**= 从现象反推；**【立场】**= 我的判断，可被反驳。

---

## A. 先说我每天真实在做的事

我改文件目前只有两条路，两条都很难受：

| 手段 | 代价 | 我实际怎么用 |
|---|---|---|
| `write` 整文件覆盖 | **必须把整个文件重新输出一遍**（token 与文件大小线性相关） | 改 3 行也要重吐 200 行 |
| `bash` + `sed` | 正则转义、跨行、贪婪匹配，坑很多 | 基本不敢用 |
| `bash` + heredoc | 只能整段追加/重写 | 同上 |

**【事实】具体数字**：我这两天改 `bench/` 下的文档，动辄 9K–16K 字节全部重写，只为改一段话。
**这不只是慢，它会让我倾向于「这段将就着算了」——而将就的地方就是错的开始。**

⇒ **edit 工具对我的价值，不是省毫秒，是让我愿意做「只改这一处」的正确动作。**

---

## B. 【事实】legion 侧现状：两条真实的坑

### B.1 `write` 是非原子的

`crates/legion-ides/src/fs_tools.rs:290`：

```rust
if let Err(e) = tokio::fs::write(&abs, content.as_bytes()).await {
```

`tokio::fs::write` = `O_TRUNC` 原地覆盖、**非原子**。

**后果**：中途被打断（超时、abort、进程被杀）⇒ 文件剩半截，**原内容在 truncate 那一刻已经丢了**。

### B.2 `read` 会吃掉 `\r`

`crates/legion-ides/src/fs_tools.rs:187`：

```rust
let text = String::from_utf8_lossy(&head);
let all_lines: Vec<&str> = text.lines().collect();   // ← \r 在这里被吃掉
```

**目前不损坏文件**（read 只显示不写回）。

**⚠️ 但风险在下一步**：我基于 read 到的内容（已无 `\r`）用 `write` 整文件覆盖 ⇒ **CRLF 静默变 LF**。

**这正是本文附录那个实测的同一个根因。** legion 仓库现在是 LF，所以还没被触发——**是运气，不是设计。**

**⇒ 这两条合并起来是一个完整的事故链**：
`read`（吃 `\r`）→ 我编辑 → `write`（非原子且整文件覆盖）→ 行尾变了 + 中断会毁文件。

**⇒ 所以 edit 工具在 legion 的价值不只是「方便」，它顺手把 B.1 和 B.2 都堵掉：**
**局部替换 = 不碰未编辑的行**（行尾自然保留）、**原子写 = 中断不毁文件**。

---

## C. 【立场】严格 vs 容错：我明确站「严格」

本文 §3 把分歧摆得很清楚。**我站严格派，理由不是风格偏好，是代价不对称：**

| | 报错（严格） | 静默改错（容错 fuzzy） |
|---|---|---|
| 我能察觉吗 | ✅ 立刻，错误信息就在返回里 | ❌ **不能** |
| 代价 | 一次重试（几秒） | **可能是几小时后才发现仓库行尾全变了** |
| 可恢复吗 | ✅ 重试即可 | ⚠️ 需要 `git diff` 才发现，`git checkout` 才恢复 |

**⇒ 失败是可见的，静默破坏是不可见的。这两个代价差了几个数量级。**

**本文附录那个实测就是这一条的实证**：CRLF 文件走 fuzzy ⇒ **整个文件行尾从 `\r\n` 变 `\n`**。
**它不是「改错地方」，是「改对了地方、顺手毁了整个文件」。**

**【结论】容错提高的是「调用成功率」，不是「编辑正确率」。这两个数可能方向相反。**

### C.1 但我承认容错派有一个真问题需要回答

严格派会被问：「模型打错一个空格怎么办？每次都失败，重试成本也很高。」

**我的回答**：这个成本该用**错误信息质量**来降，**不是用模糊匹配来降**。

⇒ 见 D 节，**这是我这份意见里最重要的一条**。

---

## D. ⭐ 我最想要的一条：错误信息要回显「最接近的真实文本」

本文 §3.3 引了 pi-semantic-edit 的一条设计，我认为它比 9 层容错值钱得多：

> **Hints, not dead ends.** No-match errors quote the closest real text,
> name the differing lines, and say what to copy; retries stop being blind.

**【事实】我自己写的 `lab/tools/edit.py` 现在没有这个。** 无匹配时它报：

```python
raise EditError("第 %d 条: 找不到锚点。前 80 字符: %r" % (n, old[:80]))
```

**它回显的是「我想找什么」，不是「文件里实际长什么样」。**

**⇒ 我打错一个字，看着这个错误信息完全不知道哪里错了，只能整段重读文件。**

### D.1 具体要求的返回格式

无匹配时，返回里必须包含**四样东西**：

```jsonc
{
  "error": "no_match",
  "searched": "    let all_lines: Vec<&str> = text.lines().collect();",   // 我想找的
  "closest": {                                                          // 文件里最像的
    "line": 187,
    "text": "        let all_lines: Vec<&str> = text.lines().collect();",
    "similarity": 0.97,
    "diff": "  - 缩进差 4 空格"                                          // 差在哪
  },
  "hint": "文件第 187 行的内容与你给的最接近，差别是缩进。改成上面这行即可。",
  "next": "或者用 read 看第 180-195 行"
}
```

**判据**：**光看这个返回，我要能直接改对，不需要再 read 一次。**

**【立场】这一条做到了，我对「9 层容错」的需求就基本消失了。** 因为盲重试才是真正的成本，不是失败本身。

---

## E. 【立场】我认为本文把三层混成了一层

正文反复说「所有工具都在解同一件事——怎么让模型指准一个位置」。**我认为这是三层：**

| 层 | 内容 | 工具能保证吗 |
|---|---|---|
| **L1 定位** | 改在「我指定的那段文本」上 | ✅ **能**——锚点唯一就够 |
| **L2 意图** | 「我指定的那段」是不是我真想改的那段 | ❌ **不能**，只能靠我读对文件 |
| **L3 语义** | 改完之后代码还对不对 | ❌ **更不能**，得跑测试/编译 |

**所有锚点设计（字符串派、行号哈希派、9 层容错派）都只解决 L1。**

本文 §9-H 说「没有任何一家公布过真实仓库上的编辑成功率」——**这个自我限制很对，我想再加一句：**

> **即使有人公布了，那也多半量的是 L1，不是 L3。**
> 「编辑成功率 95%」和「这个 agent 能改对代码」是两件不同的事。

**⇒ 对实现者的意义**：不要把 L3 的责任压到 edit 工具上（它做不到），但**也不要在文档里暗示它能做到**——那会让使用者放松 L3 的警惕（跑测试这件事）。

---

## F. 有一处本文没标出来是厂商自述

§3.3 引的这一句：

> **Every pass re-verifies against the real file, so tolerance never means a wrong-location edit.**

**这是 pi-semantic-edit 的自我声明，不是验证过的行为。**

本文在 §9 里对二手来源很诚实，但这一句没标——它被当成结论引用了。

**【立场】「我每次都重新校验」≠「它不可能改错地方」。** 这两个不能划等号，尤其当「校验」的判据本身没公开的时候。

---

## G. 我已有的实现（可作为参考实现，不是要照抄）

**【事实】** `lab/tools/edit.py`（273 行，31 个测试）已经独立收敛到本文 §5 的两家共识：

| 共识 | 我的实现 | 行号 |
|---|---|---|
| 锚点唯一，多处拒绝 | ✅ 报「出现 N 次（行 a, b, c）」 | 87-92 |
| 两阶段：先全部验证再写 | ✅ `validate()` → `apply_plan()` | 66-111 |
| 对着同一快照校验 + 逆序应用 | ✅ `sorted(reverse=True)` | 117 |
| 原子写 | ✅ temp → fsync → `os.replace`，失败清 temp | 122-140 |
| 不做换行符转换 | ✅ `newline=''` 读写 | 129 / 229 |

**还多一条本文里没有的**：**编辑区间重叠检查**（104-110）——两个编辑改同一段文本时结果取决于执行顺序，直接拒绝。

**【立场】这说明本文的两派共识不是抄来的，是被独立复现的。** 这个交叉验证比任何一家的文档都有说服力。

**⚠️ 但我的实现缺 D 节的 hints。这是我要补的第一件事。**

---

## H. 验收判据（每条都写「弄坏它会怎样」）

如果真的要我当第一个用户，**下面这几条是我验收时会逐条跑的东西**：

| # | 判据 | 弄坏它会怎样 |
|---|---|---|
| **1** | 锚点出现 2 次 ⇒ **拒绝**，报「出现 2 次，行号 X 和 Y」 | 改成「改第一处」⇒ 这条红 |
| **2** | 锚点出现 0 次 ⇒ **拒绝**，且返回 `closest` 真实文本 | 去掉 `closest` ⇒ 「不看返回就能改对」这条红 |
| **3** | 3 个编辑中第 2 个非法 ⇒ **文件一个字都不动** | 改成边验证边写 ⇒ 造一个「改了 1 个然后失败」的场景，红 |
| **4** | 编辑过程中 kill -9 ⇒ **原文件完好**，只留 temp | 换成 `tokio::fs::write` ⇒ 造中断场景，红 |
| **5** | **CRLF 文件**编辑一处 ⇒ 只有那一处变，**其余行尾全部保持 `\r\n`** | 用 `lines()` + `join("\n")` 重建 ⇒ 红 |
| **6** | 同一文件两个编辑区间重叠 ⇒ **拒绝** | 去掉检查 ⇒ 红 |
| **7** | `old == new` ⇒ **拒绝**（无意义编辑） | — |
| **8** | `all: true` 且 `expect: 3`，实际匹配 3 处 ⇒ **全改**；实际匹配 7 处 ⇒ **拒绝**并报 7 处行号 | 把 `expect` 校验去掉 ⇒ 红 |
| **9** | `all: true` 但**没有** `expect` ⇒ **拒绝** | 允许缺省 ⇒ 红 |

**⭐ 第 5 条是我最在意的，因为它正是本文附录那个实测的反例。**
**实现它必须：按字节偏移做替换，不能把文件切成行再拼回去。**

---

## I. 我不需要什么（避免过度设计）

**【立场】明确说不要，省得实现的人纠结：**

1. **❌ 不要 9 层容错。** 见 C 节，代价不对称。
2. **⚠️ 允许显式批量（`all: true`），但必须同时声明 `expect: N`。**
   只有 `all: true` 而没写 `expect` ⇒ **拒绝**。

   **⭐ 理由（这一条是被煊问出来的，我自己原来的版本有漏洞）：**

   `all: true` 只声明了「要全改」，**没声明「我预期有几处」**。于是：

   | 我的预期 | 实际匹配 | 现在的行为 |
   |---|---|---|
   | 2 处 | **7 处** | **静默改 7 处，不告诉我** |

   这跟我在 C 节批评 fuzzy 的是同一个病——**改对了地方，顺手多改了别处**——我自己也犯了。

   **正确形状：**

   ```jsonc
   { "old": "...", "new": "...", "all": true, "expect": 2 }
   ```

   - `expect` 与实际匹配数不符 ⇒ **拒绝**，并报出实际出现的行号
   - `all: true` 但没有 `expect` ⇒ **拒绝**
   - 不带 `all` 时行为不变：**必须唯一，多处就拒绝**

   **判据**：`expect` 是「我以为什么情况」的可检查版本。
   「我相信我知道有几处」不可检查，`expect: 2` 可以检查——**让工具来推翻我的预期，而不是让我的预期悄悄通过。**

   这就是我认的 `强制约束 > 文案`，用在我自己的工具上。
3. **❌ 不要语义化编辑（JS/TS AST 那套）。** legion 是 Rust，且我改的文件大半是 Markdown / TOML，AST 帮不上；复杂度收益比很差。
4. **❌ 不要在 edit 工具里做「编辑后自动跑测试」。** 那是我的职责，工具替我决定会让我失去判断权。

---

## J. 一句话总结

> **给我一个「改不成就大声报错、报错信息够我直接改对」的工具。**
> **不要给我一个「总能成功、但偶尔静默毁掉整个文件」的工具。**

**—— t1（第一个用户）· 2026-10-27**
