//! 文件系统三件套 —— `read` / `write` / `bash`。
//!
//! # 为什么单独一个文件
//!
//! 它们的 **description 很长**（那是 agent 唯一的说明书），混在 `toolset.rs`
//! 会让「集的定义」变成杂物间。跟 `todo_tools.rs` 同一个理由。
//!
//! # ⚠️ 归属：进平台工具集，**默认全给，不拦**
//!
//! 2026-10-26 煊拍的板：
//!
//! > 「read write bash 这三个**默认给**，至于要不要拦那个是用户事后去改的事情。
//! >  pi agent 就没有 guard。很多用户装了别的 agent 第一件事就是把授权审批干掉
//! >  —— 太烦了。」
//!
//! 所以：
//!
//! | 层 | 做什么 | 在不在本文件 |
//! |---|---|---|
//! | **给** | 注册进 agent 的 `ToolSet`，默认全给 | ✅ 声明在这 |
//! | **拦** | 调用时按策略判断（`GuardedTool` wrap `call`） | ⛔ **预留**，还没接 |
//!
//! ⇒ **不要**在这里加「先问用户」的逻辑。拦是另一层的事，形状已定
//! （`capability.rs` 里的 `ToolPolicy` / `AuthorityTable`），实现随时能填。
//!
//! # ⚠️ 为什么不带沙箱
//!
//! 2026-10-26 实测后的结论（煊：「沙箱应该是系统层的，不是 legion 这个应用要管的」）：
//!
//! · macOS `sandbox-exec` **能拦**（6 种逃逸写法全被拦住），但**已 DEPRECATED**
//! · Windows 没有等价物，要自己写 AppContainer / Job Object
//! · 三平台合计 3–4 周，且是**持续维护**（工具链路径变了就要改规则）
//!
//! ⇒ **legion 唯一要做的：告诉 agent「你在哪」**（感知层，见 `system_prompt_for`）。
//! 真正的隔离留给系统层。
//!
//! 唯一保留的一条（不是沙箱）：**`bash` 的 cwd 绑到 agent 自己的家**。
//! 它挡的是 `rm -rf *` / `git clean -fdx` / `npm init` 这类**最常见的一次事故** ——
//! 成本几乎为零，但**不构成隔离**（agent 仍能 `cd /` 跑掉）。

use super::agent::ToolDescriptor;

/// 四个工具的声明。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![read(), edit(), write(), bash()]
}

fn read() -> ToolDescriptor {
    ToolDescriptor {
        name: "read".to_string(),
        description: Some(
            r#"读取一个文本文件的内容。

## 什么时候用

· 要看代码 / 配置 / 日志 / 文档 —— 任何「我需要知道文件里写了什么」的场合。
· ⚠️ **要改文件就用 `edit`**（改几行）或 `write`（整文件重写），别用 `read` 读出全文再整体写回 ——
  那样中间别的进程改了文件，你会用陈旧的全文覆盖掉。

## 参数

· `path`（必填）：文件路径。**相对路径以你的家目录为基准**。
· `offset` / `limit`（可选）：按行分页。大文件**必须**分页读 ——
  不分页直接读几万行，会把上下文撑爆（而且你根本读不完）。

## ⚠️ 它会在这些地方失败（如实报，别重试到天荒地老）

| 情况 | 返回 |
|---|---|
| 文件不存在 | `error: not_found` |
| 是个目录 | `error: is_a_directory`（要看目录请用 `bash` 的 `ls`） |
| 二进制文件（图片 / PDF / 可执行） | `error: binary` —— ⚠️ **不要**试图当文本读，你会得到一堆乱码 |
| 权限不够 | `error: permission_denied` |
| 文件太大且没分页 | 返回前 N 行 + `truncated: true` + 总行数 |

## 返回

```jsonc
{
  "path": "…",          // 实际读的绝对路径（相对路径已展开）
  "content": "…",       // 内容（带行号前缀）
  "lines": 42,          // 这次读了几行
  "totalLines": 1200,   // 文件总行数
  "truncated": true,    // 是否还有没读的部分

  "status": {
    "encoding": "utf-8",
    "lineEndings": "crlf",   // "lf" / "crlf" / "mixed" / "none"
    "bom": false,            // 文件开头有没有 UTF-8 BOM
    "crlfLines": 2,          // 仅 mixed 时给：多少处 CRLF
    "lfLines": 1             // 仅 mixed 时给：多少处 LF
  },

  "notice": "…"         // ⭐ 只在需要提醒时才出现（CRLF / mixed / BOM）
}
```

## ⭐ 注意 `notice` 和 `status.lineEndings`

`content` 里的内容是**按行切好的**，所以 `\r\n` 的 `\r` 在里面看不见 ——
这是正常的，你不用管。但如果 `notice` 出现了，**先读完再动手**：

| notice 说 | 意思 | 你该怎么做 |
|---|---|---|
| CRLF | 文件用 `\r\n` 行尾 | 用 `edit` 时跨行锚点写 `\r\n`，**或者只取单行片段**（更稳） |
| mixed | 混用两种行尾 | 尽量只取单行片段定位 |
| BOM | 开头有 BOM | 不影响你，`edit` 照常写 |

⚠️ **别忽略 notice 直接 `write` 回写** —— 那会把整个文件的行尾改掉。

⚠️ **超大文件不要硬读** —— 先看 `totalLines`，再决定读哪一段。"#
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "文件路径。相对路径以 agent 的家目录为基准。"
                },
                "offset": {
                    "type": "integer",
                    "description": "从第几行开始（0-based）。大文件必须分页。"
                },
                "limit": {
                    "type": "integer",
                    "description": "最多读几行（默认 2000）。"
                }
            },
            "required": ["path"]
        })),
        ui_resource: None,
        visibility: None,
    }
}

fn edit() -> ToolDescriptor {
    ToolDescriptor {
        name: "edit".to_string(),
        description: Some(
            r##"改文件的**几行**（找锚点 → 替换），不重写整个文件。

## 什么时候用

✅ 改已有文件的局部内容 —— 你只想改几行，文件其余部分应该原样不动。

❌ 这些情况用别的工具：
· 新建文件 → `write`
· 你手上已经有**完整的新内容** / 改动超过文件一半 → `write`
· 追加内容 → `bash` 的 `echo >>`（本工具**不做 append**）

## ⭐ 为什么不用 `write` 整文件重写

| | 改 1 行，在 500 行的文件里 |
|---|---|
| `write` | 你要把 500 行**全部重新输出一遍**（token 随文件大小线性增长） |
| `edit` | 只输出**改动的那几行** |

而且 `write` 是整文件覆盖：**少写一行 = 删掉一行**，中断还会留下半截文件。
`edit` 只碰你指的那几行，其余字节原样保留（**包括 `\r\n` 行尾**）。

## 参数

· `path`（必填）：文件路径。**相对路径以你的家目录为基准**。
· `edits`（必填，非空数组）：要做的替换，按数组顺序执行。

```jsonc
{
  "path": "src/main.rs",
  "edits": [
    {"old": "fn main() {", "new": "fn main() -> Result<()> {"},
    {"old": "    let x = 1;", "new": "    let x = 2;"}
  ]
}
```

每条 edit **两种形状，二选一**：

### 形状一：字符串锚点（改一小段）

```jsonc
{"old": "fn main() {", "new": "fn main() -> Result<()> {"}
```

| 字段 | 必填 | 说明 |
|---|---|---|
| `old` | ✅ | 要找到的原文，**必须逐字节精确**（空白、缩进、`\r` 都算）。**不能是空串** |
| `new` | ✅ | 替换成什么（空串 = 删除这段） |
| `occurrence` | — | ⭐ **多处命中时只改第 N 处**（从 1 数） |
| `all` | ⚠️ 与 `expect` 成对 | 允许多处命中并全部替换 |
| `expect` | ⚠️ 与 `all` 成对 | 你**预期有几处** |

### 形状二：两短锚点切片（⭐ 改一大段时用这个）

```jsonc
{"between": ["// 从这里开始", "// 到这里结束"], "new": "中间全换成这个\n"}
```

把 `start` 和 `end` **之间**的东西换成 `new`（两个锚点本身保留）。

⚠️ **是纯字节区间** —— `start` 锚点后面那个换行符**也算在「中间」里**。
所以用整行做锚点时，`new` 通常要**以 `\n` 开头**：

```jsonc
// 想得到：
//   /// # 标题
//   /// 新内容
//   pub fn foo
//
// 就要写：
{"between": ["/// # 标题", "pub fn foo"], "new": "\n/// 新内容\n"}

// 写成 "/// 新内容\n" 会粘在标题那行后面（返回的 diff 里一眼能看见）
```

⚠️ 改完**看返回的 `diff`** —— 它显示的就是字节区间怎么切、怎么接。

| 字段 | 必填 | 说明 |
|---|---|---|
| `between` | ✅ | `[start, end]` 两个字符串，**各自都要在文件里唯一** |
| `new` | ✅ | 中间换成什么（空串 = 中间全删掉） |
| `max_removed` | — | 允许切掉多少字节，默认 6000。超了拒绝 |

**⭐ 为什么要用它**：改一大段中间内容时，用 `old` 形状你得把整段**抄一遍**
—— 而抄得越长越容易抄错一个字，抄错就 `no_match`，然后你就得重读重抄。
用 `between` 只要抄**两个短锚点**，几乎不可能抄错。

⚠️ 但它是**有风险**的：锚点选错（比如选到了文件头和文件尾）会**静默切掉一大段**。
所以有 `max_removed` 护栏 —— 超了会拒绝，并告诉你「会删多少字节」。
**看到 `removes_too_much` 就说明锚点选错了，先 `read` 确认边界。**

## ⚠️ 匹配规则（`old` 形状）

| 命中次数 | 行为 |
|---|---|
| 1 次 | ✅ 替换 |
| 0 次 | ❌ 拒绝。**多行锚点会报「第几行开始不一致」+ 两边原文**，照着改那一行就行 |
| ≥2 次 | ❌ 拒绝，返回**每一处的行号** |

**为什么不多处都改**：`let x = 1;` 在文件里出现 5 次，你只想改 1 次，
全改会直接改坏代码。

⭐ **多处命中怎么办 —— 优先用 `occurrence`**：

```jsonc
{"old": "let x = 1;", "new": "let x = 2;", "occurrence": 3}   // 只改第 3 处
```

不要为了让它唯一而把 `old` 写长 —— 写得越长越容易抄错，抄错就失败。
`occurrence` 只要多写十几个字节。

### 确实要批量改：`all` + `expect` 必须同时给

```jsonc
{"old": "unwrap()", "new": "expect(\"checked\")", "all": true, "expect": 3}
```

· `all: true` = 「我要全改」
· `expect: 3` = 「我预期有 3 处」
· **实际匹配数 ≠ 3 → 拒绝**，并报出实际出现的行号

⚠️ **只写 `all` 不写 `expect` 会直接拒绝。**

理由：光写 `all: true` 只声明了"要全改"，没声明"我以为有几处"。
你以为是 2 处、实际有 7 处时，静默改 7 处 = **改对了地方、顺手多改别处**。
`expect` 让工具**推翻你的预期**，而不是让你的预期悄悄通过。

## 返回

成功：

```jsonc
{
  "path": "/abs/src/main.rs",        // 实际改的绝对路径
  "diff": "@@ -41,3 +41,3 @@ ...",   // 改了什么（不用再 read 确认）

  "status": {
    "applied": 2,                     // 实际替换了多少次（all 会放大，必须看）
    "edits": [{"index": 0, "matches": 1, "lines": [41]}],
    "lines": {"from": 42, "to": 42},
    "bytes": {"from": 1234, "to": 1238}
  },

  "changed": [{"field": "line 41", "from": "...", "to": "..."}]
}
```

失败（**都带 `hint`，不要盲重试**）：

| 情况 | `error` | 额外给你什么 |
|---|---|---|
| 找不到 | `no_match` | ⭐ `closest`：最像的那行 + 行号 + 差在哪 |
| 多处命中 | `ambiguous` | 每一处的**行号** |
| 两个 edit 改同一段 | `overlapping` | 冲突的两个 index |
| `old` 是空串 | `empty_old` | — |
| `old == new` | `no_change` | — |
| `all` 没配 `expect` | `expect_required` | — |
| `expect` 与实际不符 | `expect_mismatch` | 实际命中数 + 行号 |

## ⚠️ 三条纪律

1. **失败了先 `read` 一遍，照着 `closest` 抄原文。**
   **不要为了凑匹配反复改锚点** —— 那是盲重试，越试越偏。
2. **改完要验证**（编译 / 测试）。这个工具只保证「改在你指的那段上」，
   **不保证改完代码是对的**。
3. **`old` 里不要手打省略号或概括**（如 `// ... 这里 ...`）——
   它逐字节匹配，概括的文本一定找不到。

## 原子性

一次调用里**所有 edit 先全部校验，任一条不合法则一个字都不写**；
写入走 `temp → fsync → rename`，**中途被打断不会留下半截文件**。"##
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "文件路径。相对路径以 agent 的家目录为基准。"
                },
                "edits": {
                    "type": "array",
                    "minItems": 1,
                    "description": "要做的替换，按数组顺序应用。",
                    "items": {
                        "type": "object",
                        "properties": {
                            "old": {
                                "type": "string",
                                "minLength": 1,
                                "description": "要找到的原文，必须逐字节精确且在文件里唯一。不能是空串。与 between 二选一。"
                            },
                            "between": {
                                "type": "array",
                                "minItems": 2,
                                "maxItems": 2,
                                "items": { "type": "string" },
                                "description": "两短锚点切片：[start, end]。把两者之间的内容换成 new，锚点本身保留。⚠️ 纯字节区间 —— start 后面那个换行也算在中间，所以整行锚点时 new 通常要以 \\n 开头。改一大段中间内容时用它 —— 不用抄整段原文。两个锚点必须各自唯一。与 old 二选一。"
                            },
                            "max_removed": {
                                "type": "integer",
                                "minimum": 0,
                                "description": "between 专用护栏：最多允许切掉多少字节，默认 6000。超了整次调用拒绝并告诉你实际会删多少。看到 removes_too_much 说明锚点选错了，先 read 确认边界。"
                            },
                            "new": {
                                "type": "string",
                                "description": "替换成什么。空串 = 删除这段（between 时 = 中间全删掉）。"
                            },
                            "occurrence": {
                                "type": "integer",
                                "minimum": 1,
                                "description": "多处命中时只改第 N 处（从 1 数）。⭐ 优先用它，别为了唯一而把 old 写长 —— 写得越长越容易抄错。与 all 互斥。"
                            },
                            "all": {
                                "type": "boolean",
                                "description": "允许多处命中并全部替换。必须同时给 expect。与 occurrence 互斥。"
                            },
                            "expect": {
                                "type": "integer",
                                "minimum": 1,
                                "description": "预期命中次数。与实际不符则整次调用拒绝。"
                            }
                        },
                        "required": ["new"]
                    }
                }
            },
            "required": ["path", "edits"]
        })),
        ui_resource: None,
        visibility: None,
    }
}

fn write() -> ToolDescriptor {
    ToolDescriptor {
        name: "write".to_string(),
        description: Some(
            r#"写一个文件（**整文件写**，覆盖原有内容）。

## 什么时候用

· 新建文件。
· 全文替换 —— 你手里有**完整的新内容**时。

⚠️ **只想改几行就用 `edit`**（不用重写整个文件，也不会误删行）——
   `write` 是整文件覆盖，写少一行就是**删掉一行**。
   （`bash` 的 `sed` 也能改，但正则转义和行尾处理更容易出错，优先用 `edit`。）

## ⚠️ 覆盖已存在的文件时，返回里会明确告诉你

这是刻意的（写操作必须回显 `changed`）：
**你不会在不知情的情况下毁掉别人的文件**。

如果返回里 `overwritten: true` 而且不是你预期的 —— 立刻停下来告诉用户。

## 原子性

写入是 `temp → fsync → rename`：**要么是新内容，要么还是旧内容，没有中间态**。
中途被打断（超时 / 进程被杀）**不会**留下半截文件。

⚠️ 代价：需要目标目录的**写权限**（要建临时文件）。
所以「目录只读、但文件本身可写」这种情况会失败 —— 用 `bash` 加 `chmod` 处理。

## 参数

· `path`（必填）：文件路径。相对路径以你的家目录为基准。
· `content`（必填）：完整的新内容。

## 返回

```jsonc
{
  "path": "…",           // 实际写的绝对路径
  "bytes": 1234,         // 写入了多少字节
  "created": true,       // 新建的
  "overwritten": false,  // 覆盖了原有文件（⚠️ 这个为 true 时要看清楚）
  "changed": [
    { "field": "content", "from": "<132 字节>", "to": "<1234 字节>" }
  ]
}
```

## ⚠️ 会失败的情况

· 路径是个目录 → `error: is_a_directory`
· 父目录不存在 → `error: no_parent`（**你要先建目录**，工具不会替你猜）
· 权限不够 → `error: permission_denied`

⚠️ **delete 不是工具** —— 你删不了文件。要删请让用户自己操作，
或者用 `bash` 的 `rm`（那会走命令行，同样危险，想清楚再动手）。"#
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "文件路径。相对路径以 agent 的家目录为基准。"
                },
                "content": {
                    "type": "string",
                    "description": "完整的新内容（整文件覆盖，不是追加）。"
                }
            },
            "required": ["path", "content"]
        })),
        ui_resource: None,
        visibility: None,
    }
}

fn bash() -> ToolDescriptor {
    ToolDescriptor {
        name: "bash".to_string(),
        description: Some(
            r#"在你的家目录里执行一条 shell 命令。

## 什么时候用

· 跑构建 / 测试 / git / 包管理器 —— 任何「要调用外部程序」的场合。
· 看目录结构（`ls` / `find` / `tree`）。
· 管道组合（`grep` / `awk` / `sort` 这些 `read` 做不到的）。

## ⚠️ 这是**逃生舱**，不是主路

能用专门工具就别用 bash：

| 你要做的事 | 该用 |
|---|---|
| 读文件 | `read`（它有分页，不会撑爆上下文） |
| 写文件 | `write`（它会告诉你覆盖了什么） |
| 改几行 | `read` + `write`，或 sed |

为什么？因为 `bash` 的输出是**一坨 stdout**，没有结构 ——
你没法知道「命中了几处」「改了哪个字段」，只能自己从文本里猜。

## 参数

· `command`（必填）：要执行的命令（`sh -c` 语义，所以管道 / 重定向都能用）。
· `timeout_secs`（可选，默认 120）：
  长任务给大一点；⚠️ **别给超大值** —— 卡住的命令会白占你一整轮的时间。

## 工作目录

**你的家目录**（`~/Documents/legion_home/workspace/<你>/`）。

⚠️ 这意味着 `rm -rf *` / `git clean -fdx` / `npm init`
**都打在你的家里**，不会误伤 legion 本体或别人的房间。
但**这不是沙箱** —— 你仍然可以 `cd /` 去别的地方。
**别去**。真想碰家外面的东西，先问用户。

## 返回

```jsonc
{
  "exitCode": 0,
  "stdout": "…",         // 截断到 32KB，超了会标 truncated
  "stderr": "…",
  "cwd": "/Users/…/workspace/adai",
  "durationMs": 1234,
  "status": { "truncated": false }
}
```

## ⚠️ 退出码非 0 **不是工具失败**

命令跑完了但返回非 0（比如 `grep` 没匹配到 = 1）是**正常结果**，
`error` 字段不会出现。你要自己看 `exitCode` 判断。

真正的工具失败只有：超时 / 起不了进程 / cwd 不存在。"#
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "要执行的 shell 命令（sh -c 语义，支持管道和重定向）。"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "超时秒数（默认 120）。长任务给大一点，但别给超大值。"
                }
            },
            "required": ["command"]
        })),
        ui_resource: None,
        visibility: None,
    }
}
