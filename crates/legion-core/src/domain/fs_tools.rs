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

/// 后台任务「跑太久」的**默认阀值（秒）** —— issue #692。
///
/// ## ⚠️ 为什么它在这里（core 的声明层）而不是在 `legion-ides` 的执行层
///
/// 因为**它有两个消费者**，而且必须一致：
///
/// | 消费者 | 位置 | 用它能干什么 |
/// |---|---|---|
/// | 工具声明（`input_schema` 的 `default`） | 本文件 `bash()` | 告诉 agent 「不给就是 600」 |
/// | 参数解析（真正兑成 `Duration`） | `legion-ides/src/fs_tools.rs` | 真按 600 算 |
///
/// 写成两份的话它们会漂 —— 而漂了**没人会发现**：schema 说 600、实际按 300 算，
/// 两边都「看起来对」，只有写文档的人和用的人被坑。
///
/// ## 这个数怎么来的
///
/// 煊 2026-11-19 拍的：**600 秒（10 分钟）**。
///
/// 他原话是「默认 15min」，随后补「600s 也合理，那就 600s」⇒ 以 **600** 为准。
///
/// ## 为什么不能更短
///
/// `cargo build --release` / `npm install` 这类正常长任务随便就超过 5 分钟。
/// 阀值太短的结果是 agent 每次都被叫，很快就学会「这个提醒没意义」而无视它。
pub const DEFAULT_NOTIFY_AFTER_SECS: u64 = 600;

/// 四个工具的声明。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![read(), edit(), write(), bash()]
}

fn read() -> ToolDescriptor {
    ToolDescriptor {
        icons: vec![],
        name: "read".to_string(),
        description: Some(
            r#"读取一个文本文件的内容。

· 要看代码 / 配置 / 日志 / 文档 —— 任何「我需要知道文件里写了什么」的场合
· ⚠️ 要改文件用 `edit`（改几行）或 `write`（整文件重写）—— 别 read 出全文再整体写回，中间别的进程改了，你会用陈旧全文覆盖掉
· ⚠️ 大文件**必须**分页读（`offset` / `limit`）—— 不分页读几万行会撑爆上下文，而且你根本读不完
· 超大文件先看 `totalLines`，再决定读哪一段
· 失败都带 `error` 码，**如实报，别重试到天荒地老**：`not_found`（不存在）/ `is_a_directory`（要看目录用 `bash` 的 `ls`）/ `binary`（⚠️ 别当文本读，会是乱码）/ `permission_denied`
· `truncated: true` ⇒ 还有没读的部分
· ⚠️ `notice` 出现时**先读完再动手**：CRLF ⇒ `edit` 跨行锚点要写 `\r\n` 或只取单行片段；mixed ⇒ 只用单行片段定位；BOM ⇒ 不影响，`edit` 照常写
· ⚠️ 别忽略 `notice` 直接 `write` 回写 —— 会把整个文件的行尾改掉"#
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
                    "default": 2000,
                    "description": "最多读几行。"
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
        icons: vec![],
        name: "edit".to_string(),
        description: Some(
            r##"改文件的**几行**（找锚点 → 替换），不重写整个文件。

✅ 改已有文件的局部内容 —— 文件其余部分原样不动。
❌ 新建文件 / 你手上有**完整的新内容** / 改动超过文件一半 → `write`
❌ 追加内容 → `bash` 的 `echo >>`（本工具**不做 append**）

两个结构保证（敢用它的理由）：
· **原子性** —— 一次调用里任一条 edit 不合法，**一个字都不写**；写入走 temp → fsync → rename，中断不留半截文件
· **只碰你指的那几处**，其余字节原样保留（含行尾）

返回 `diff`（改了什么，不用再 read 确认）+ `status.applied`（⭐ `all` 会放大，**必须看**）。
失败都带 `hint` —— **照着 hint 走，别盲重试**。
"##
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
        icons: vec![],
        name: "write".to_string(),
        description: Some(
            r#"写一个文件（整文件写，覆盖原有内容）。

· 新建文件；或全文替换 —— 你手里有**完整的新内容**时
· ⚠️ 只想改几行就用 `edit` —— `write` 是整文件覆盖，**写少一行就是删掉一行**
· `bash` 的 `sed` 也能改，但正则转义和行尾处理更容易出错，优先 `edit`
· ⚠️ 返回 `overwritten: true` 而这不是你预期的 ⇒ **立刻停下来告诉用户**
· 原子性：`temp → fsync → rename`，要么新内容要么旧内容，**没有中间态**；中断不留半截文件
· ⚠️ 代价：需要目标目录的**写权限**（要建临时文件）—— 「目录只读但文件可写」会失败，用 `bash` 加 `chmod`
· 失败：`is_a_directory` / `no_parent`（**你得先建目录**，工具不替你猜）/ `permission_denied`
· ⚠️ **delete 不是工具** —— 你删不了文件；要删让用户自己操作，或用 `bash` 的 `rm`（同样危险，想清楚再动手）"#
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
        icons: vec![],
        name: "bash".to_string(),
        description: Some(
            r#"在你的家目录里执行一条 shell 命令。

· 跑构建 / 测试 / git / 包管理器 —— 任何「要调用外部程序」的场合
· 看目录结构（`ls` / `find` / `tree`）；管道组合（`grep` / `awk` / `sort` 这些 `read` 做不到的）
· ⚠️ 逃生舱不是主路：读用 `read`、写用 `write`、改几行用 `edit`（bash 的 stdout 没结构，你只能从文本猜）
· ⚠️ `rm -rf *` / `git clean -fdx` 打在**你的家里**，不误伤别人；但这**不是沙箱**（你能 `cd /`）—— 别去，要碰家外面先问用户
· ⚠️ **退出码非 0 不是工具失败**（`grep` 没匹配到 = 1 是正常结果）—— 自己看 `exitCode`；真正的失败只有超时 / 起不了进程 / cwd 不存在
· ⭐ **`shellHint` 说这条命令实际用哪个 shell 跑** —— 写命令前先看它（`bash`/`zsh` 写 `export FOO=1`、
  `cmd` 写 `set FOO=1`、`pwsh` 写 `$env:FOO=1`；管道和引号规则也不同）。**别假设是 bash**，用户可能覆盖。
· ⭐⭐ **长任务用 `background: true`**：立刻回 `id`+`pid`，不阻塞这一轮；
  **它跑完，平台会主动发一条消息插回对话**（带 id、耗时，不用你问）。
  ⚠️ **别用 `sleep` 去等它**（前台 sleep 或后台轮询都一样）：那条通知走队列，
  **要等这一轮结束才进来** ⇒ 只要你不结束这轮，睡多久它都不会进来。
  正确做法：起完就去干别的、把这轮正常结束，通知会把你叫醒。
  输出用 `process_output` 增量取，停掉用 `process_stop`；不受 `timeout_secs` 管。
· ⭐ **跑太久也会叫你一次**（默认 600 秒、只叫一次、不 kill）；常驻的加 `notify_after_secs: null` 就别叫。
· ⚠️ `timeout_secs` 别给超大值；`stdout` 截断到 32KB"#
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    // ⭐ 不写死任何 shell 名（issue #391 的 S1）——
                    //    描述是静态文本（占固定 token），而真实 shell 是运行时
                    //    决定的（平台默认 + `LEGION_SHELL_BACKEND` 覆盖）。
                    //    在描述里断言「就是 sh」= 让工具对自己的行为说谎。
                    //    真值走返回信封里的 `shellHint`。
                    "description": "要执行的 shell 命令（支持管道和重定向）。⚠️ 具体语法看返回的 `shellHint` —— 它可能是 bash / zsh / pwsh / cmd，不是固定的 sh。"
                },
                "timeout_secs": {
                    "type": "integer",
                    "default": 120,
                    "description": "超时秒数。长任务给大一点，但别给超大值。⚠️ 后台模式（background: true）忽略这个参数。"
                },
                "background": {
                    "type": "boolean",
                    "default": false,
                    "description": "⭐ 起在后台、立刻返回 handle（id + pid），不阻塞当前轮。\n长任务（dev server / build / watch）用这个。\n⭐ **它跑完会自动通知你**（一条带 id 和耗时的消息插回对话）—— **别用 `sleep` 轮询**：\n通知要等这一轮结束才进来，在 turn 里 sleep 等它结构上就等不到，是白等。\n输出用 `process_output` 增量取，不受 `timeout_secs` 约束。\n⭐ **跑太久也会叫你一次**（默认 600 秒）—— 只插一条消息，**不会 kill 掉它**。"
                },
                "notify_after_secs": {
                    "type": ["integer", "null"],
                    "default": DEFAULT_NOTIFY_AFTER_SECS,
                    "description": "只有 `background: true` 才有意义：跑超过多少秒就插一条消息叫醒你（**只叫一次，不 kill**）。\n不给 = 默认 600 秒；`null` 或 `0` = **别管我**（dev server / watch 这类本来就该常驻的，别叫）。\n⚠️ 叫醒后要你自己判断：`process_stop` 停掉、`process_output` 看它还在干嘛、或者本来就不管。"
                }
            },
            "required": ["command"]
        })),
        ui_resource: None,
        visibility: None,
    }
}
