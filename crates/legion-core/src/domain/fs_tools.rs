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

/// 三个工具的声明。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![read(), write(), bash()]
}

fn read() -> ToolDescriptor {
    ToolDescriptor {
        name: "read".to_string(),
        description: Some(
            r#"读取一个文本文件的内容。

## 什么时候用

· 要看代码 / 配置 / 日志 / 文档 —— 任何「我需要知道文件里写了什么」的场合。
· ⚠️ **要改文件就用 `write`**（或 `edit`），别用 `read` 读出全文再整体写回 ——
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
  "status": { "encoding": "utf-8" }
}
```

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

⚠️ **只想改几行就用 `bash` 的 `sed` / 或先 `read` 再精确替换** ——
   `write` 是整文件覆盖，写少一行就是**删掉一行**。

## ⚠️ 覆盖已存在的文件时，返回里会明确告诉你

这是刻意的（写操作必须回显 `changed`）：
**你不会在不知情的情况下毁掉别人的文件**。

如果返回里 `overwritten: true` 而且不是你预期的 —— 立刻停下来告诉用户。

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
    }
}
