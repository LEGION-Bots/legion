//! **todo 这一组平台工具**（`legion_todo_*`，共 8 个）。
//!
//! ## ⭐ 为什么单独一个文件
//!
//! `toolset.rs` 管的是「**集**」（哪些工具属于 legion 平台）；
//! 这里管的是「**todo 这一组工具长什么样**」。
//!
//! 分开的判据：**description 是给 agent 的说明书，它会长**。
//! 混在一个文件里，`toolset.rs` 迟早变成"什么都往里塞"的杂物间。
//!
//! 以后别的模块（mail / browser）也该有自己的 `xxx_tools.rs`。
//!
//! ## 设计依据（别凭感觉改）
//!
//! - 判据全文：`docs/tool-design.md` §0.5（态势感知）· §2.1（平铺）· §3.4（危险读写拆开）
//! - 接口定稿：`docs/design/feature/todo-tool/v1-tool-interface.html`
//! - 开发步骤：`.ides/platform-module-dev/SKILL.md`
//!
//! ## 四条贯穿全部 description 的规矩
//!
//! 1. **返回值统一信封**：根字段（结果）· `status`（他原本不知道的整体）·
//!    `changed`（这个动作改了什么）
//! 2. **身份注入**：`createdBy` / `author` / `assignee` 由平台填，**不是参数** ——
//!    否则 agent 可以填 `"user"` 冒充人类
//! 3. **doing 卡住是特性**：不做超时、不自动回收，靠 description 写纪律
//! 4. **危险的东西不给**：清空废纸篓（不可逆）· 列表/分组管理（用户自己管）
//!    · 改/删笔记（因果链事实只能增）

use crate::domain::agent::ToolDescriptor;

/// todo 这一组的 8 个工具。
///
/// ⚠️ **顺序有意义**：agent 读工具列表时，前面的更容易被记住。
/// 按「先看（读）→ 再动手（写）」排，符合它干活的自然顺序。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        // ══════════════════════════════════════════════════════════
        // 读
        // ══════════════════════════════════════════════════════════
        ToolDescriptor {
            name: "legion_todo_list".to_string(),
            description: Some(
                "读取待办条目（**原始查询** —— 不预置任何「我的」逻辑）。\n\
                 \n\
                 ## 什么时候用\n\
                 \n\
                 · 想知道「有哪些事」—— 最常用的入口\n\
                 · 找某条待办的 id（要改它，先找到它）\n\
                 · 「我还有多少没做」→ 优先用 `legion_todo_my`（条件已经封装好了）\n\
                 \n\
                 ## 参数（都可选，不传 = 不限）\n\
                 \n\
                 · `listId`：只看某个列表。⚠️ 孤儿条目（没有列表的）也在结果里\n\
                 · `assignee`：`\"user\"` / `\"agent:阿呆\"`，只看某人的\n\
                   ⚠️ 想看「未指派」传 `assigned: false`，**不要传 `assignee: \"\"`**\n\
                 · `starred`：只看星标 / 只看没星标的\n\
                 · `hasDue`：只看有截止日期的\n\
                 · `includeDone`：是否包含已完成 / 已取消（默认不含）\n\
                 · `limit`：默认 **20**，上限 **200**\n\
                 \n\
                 ## 返回（统一信封）\n\
                 \n\
                 `{ items, status: { matched, libraryTotal, hasMore }, changed: [] }`\n\
                 \n\
                 ⚠️ **一定要看 `status.hasMore`** —— true 说明你看到的不是全部。\n\
                 想看全貌又不想加大 limit ⇒ 用 `legion_todo_status`（只回计数）。\n\
                 \n\
                 ⚠️ `matched: 0` 但 `libraryTotal > 0` ⇒ **是你的条件筛得太窄**，\n\
                 不是「没事可做」。这时候放宽条件再查一次，别直接回「没有待办」。\n\
                 \n\
                 ## 不做的事（别浪费调用去试）\n\
                 \n\
                 · **没有关键字搜索** —— 没有这个能力\n\
                 · **排序一律 `createdAt DESC`** —— 没有「按截止日排」这种变体"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "listId":     { "type": "string",  "description": "限定某个列表；不传 = 不限（孤儿条目也在结果里）" },
                    "assignee":   { "type": "string",  "description": "\"user\" 或 \"agent:<名字>\"。⚠️ 「未指派」用 assigned:false，不传空串" },
                    "assigned":   { "type": "boolean", "description": "true = 只看已指派；false = 只看未指派" },
                    "starred":    { "type": "boolean", "description": "只看星标 / 只看没星标的" },
                    "hasDue":     { "type": "boolean", "description": "只看有截止日期的" },
                    "includeDone":{ "type": "boolean", "description": "是否含已完成/已取消（默认 false）" },
                    "limit":      { "type": "integer", "minimum": 1, "maximum": 200, "description": "默认 20，上限 200。被截断时 hasMore=true" }
                }
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_my".to_string(),
            description: Some(
                "读取**派给我、还没做完**的待办。\n\
                 \n\
                 ## 什么时候用\n\
                 \n\
                 · 用户问「你还有多少 todo 没做」\n\
                 · 你刚接手一段工作，想知道手头有什么\n\
                 · ⭐ **每次开始干活前先调一次** —— 你可能有上次没做完的（尤其 doing）\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `includeDone`：想看「我做完了哪些」时传 `true`\n\
                 \n\
                 ## ⚠️ 「我」是平台注入的，不是参数\n\
                 \n\
                 这个工具**没有** `assignee` 参数。你查不到「人类的事」——\n\
                 那是设计如此（身份不能被自报），不是缺陷。\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ items, status: { matched, doneByMe, libraryTotal, hasMore }, changed: [] }`\n\
                 \n\
                 ## ⚠️ 特别注意：你有 doing 的条目\n\
                 \n\
                 说明你**上次接了但没做完**（或者忘了更新状态）。\n\
                 \n\
                 看到它就这么处理：做完 ⇒ 设 `done` + 写笔记；\n\
                 做不了 ⇒ 改回 `pending` 并写清楚为什么。\n\
                 \n\
                 **不要放着不管** —— doing 卡住用户在界面上看得见（这是有意的设计），\n\
                 他会来问你「这个怎么转了两天了」。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "includeDone": { "type": "boolean", "description": "true = 也看已完成的" }
                }
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_status".to_string(),
            description: Some(
                "看 todo 模块的**全貌**（只回计数，不回条目正文）。\n\
                 \n\
                 ## 什么时候用\n\
                 \n\
                 · 开始干活前想知道「总共多少事、我手头几件」\n\
                 · 用户问「还有多少没做」—— 这个回答最准\n\
                 · `list` 返回 `hasMore: true`（被截断了）⇒ 用这个看全貌\n\
                 · 某个 id 找不到 ⇒ 先看 `total`，判断是「记错了」还是「真被删了」\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `scope`：`\"all\"`（默认，整个模块）/ `\"mine\"`（只看派给我的）\n\
                   ⚠️ 「我」是注入的，不能指定别人\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ total, byStatus{4种}, byAssignee, lists, groups, trash, mine{4种}, status:{asOf}, changed: [] }`\n\
                 \n\
                 ⚠️ `byStatus` **四种状态全部出现**（没有的给 0）—— 你不用补默认值。\n\
                 ⚠️ `trash` 是废纸篓里的列表数。它 > 0 说明有东西可以清理，\n\
                    也是「id 找不到，可能被删了」的依据。\n\
                 \n\
                 ## ⭐ 它不受 limit 约束\n\
                 \n\
                 因为它只回数字。这正是它存在的意义：**全貌永远可见**。\n\
                 \n\
                 ## ⚠️ 尤其注意 `byStatus.doing`\n\
                 \n\
                 这个数 > 0 ⇒ 有几件事**接了没做完**。\n\
                 配合 `legion_todo_my` 看是哪几条。\n\
                 **doing 卡住是特性不是 bug** —— 用户看得见，会来问你。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["all", "mine"], "description": "all = 整个模块（默认）；mine = 只看派给我的" }
                }
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_groups".to_string(),
            description: Some(
                "看**目录结构**：有哪些分组、每个分组下有哪些列表、哪些列表没有分组。\n\
                 \n\
                 ## 什么时候用（**这个比看起来重要**）\n\
                 \n\
                 · 用户说「给**产品设计**加一条」⇒ 你得先知道它的 `listId`\n\
                 · 用户问「哪个列表最空 / 最满」⇒ `openCount` 直接告诉你\n\
                 · 你要放一条待办，但不确定该放哪个列表\n\
                 \n\
                 ⚠️ **`legion_todo_list` 返回的条目里只有 `listName`，没有列表 id**。\n\
                 要往某个列表里放东西，必须先从这里拿到 id。\n\
                 \n\
                 ⚠️ **空列表在这里看得见，在 `legion_todo_list` 里看不见**\n\
                 （那边只回条目，空列表不产生任何条目）。\n\
                 \n\
                 ## 返回（统一信封）\n\
                 \n\
                 ```\n\
                 {\n\
                   groups: [\n\
                     { id, name, lists: [{ id, name, openCount }] }\n\
                   ],\n\
                   ungrouped: [{ id, name, openCount }],   // ⚠️ 没归组的列表\n\
                   status: { groupTotal, listTotal, ungroupedLists, emptyLists },\n\
                   changed: []\n\
                 }\n\
                 ```\n\
                 \n\
                 ⚠️ **`ungrouped` 一定要看** —— 用户新建的列表默认就在这儿。\n\
                 「没有组」不是什么特殊状态，就是「还没归组」。\n\
                 \n\
                 ⚠️ 组的 `lists` 是**空数组**说明这个组分好了但还没放列表，\n\
                 不是「读不到」。\n\
                 \n\
                 ## ⚠️ 只能读，不能改\n\
                 \n\
                 建组 / 改名 / 移动 / 删 —— **这些不是工具，是用户自己的界面**。\n\
                 别答应「我帮你建个分组」，你结构上做不到。\n\
                 \n\
                 ## 什么时候不用它\n\
                 \n\
                 · 想知道「有多少待办」⇒ 用 `legion_todo_status`（那个是计数）\n\
                 · 想找某条待办 ⇒ 用 `legion_todo_list`（那个是条目）"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {}
                // 无参数：目录结构就那一份，没什么可筛的
            })),
            ui_resource: None,
            visibility: None,
        },
        // ══════════════════════════════════════════════════════════
        // 写
        // ══════════════════════════════════════════════════════════
        ToolDescriptor {
            name: "legion_todo_add".to_string(),
            description: Some(
                "新建一条待办。\n\
                 \n\
                 ## 什么时候用\n\
                 \n\
                 · 用户让你记一件事\n\
                 · 你自己干活时发现「这个该单独跟一下」\n\
                 \n\
                 ## 什么时候别用\n\
                 \n\
                 · 只是记录「我干了什么」⇒ 用 `legion_todo_note`（那是给**已有条目**的）\n\
                 · 建列表 / 建分组 ⇒ **那些不是工具**，是用户自己的界面\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `content`（必填）：标题，一句短话。⚠️ **空字符串会被拒**\n\
                 · `listId`：放哪个列表，不传 = 未分组\n\
                 · `note`：顺手写的第一段正文（markdown）\n\
                 · `tags`：自由标签（没有定义表，随便写）\n\
                 · `assignee`：派给谁\n\
                 · `dueAt`：截止时间（ISO 时间戳，如 `2026-10-25T00:00:00Z`）\n\
                 \n\
                 ## ⚠️ `createdBy` 是平台注入的，不是参数\n\
                 \n\
                 你建的条目，作者就是你 —— 这个不能填，也不该填。\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ item, status, changed: [{ field, from: null, to: ... }] }`\n\
                 新建 ⇒ `changed` 里每一项的 `from` 都是 `null`（从无到有）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "content":  { "type": "string", "description": "标题，一句短话。空字符串会被拒" },
                    "listId":   { "type": "string", "description": "放哪个列表；不传 = 未分组" },
                    "note":     { "type": "string", "description": "顺手写的第一段正文（markdown），落成第一条笔记" },
                    "tags":     { "type": "array", "items": { "type": "string" }, "description": "自由标签" },
                    "assignee": { "type": "string", "description": "派给谁。\"user\" 或 \"agent:<名字>\"" },
                    "dueAt":    { "type": "string", "description": "截止时间（ISO 8601 / UTC RFC3339）" }
                },
                "required": ["content"]
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_update".to_string(),
            description: Some(
                "修改一条待办（内容 / 状态 / 归属 / 截止 / 标签 / 星标）。\n\
                 \n\
                 ## ⚠️ 最容易搞错的一件事：清空要传空字符串\n\
                 \n\
                 · `dueAt: \"\"` ⇒ **清空**截止日期\n\
                 · `assignee: \"\"` ⇒ **取消**指派\n\
                 \n\
                 ⚠️ 传 `null` 或**不传** = **不改**（不是清空）。\n\
                 如果你传 null 想清空，它会**静默不生效** —— 你以为清了，其实没清。\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `id`（必填）：改哪一条\n\
                 · `content`：改标题（⚠️ 空串 = **不改**，不是清空标题）\n\
                 · `status`：`pending` / `doing` / `done` / `cancelled`\n\
                 · `assignee`：改归属（空串 = 清空）\n\
                 · `dueAt`：改截止（空串 = 清空）\n\
                 · `tags`：⚠️ **全量替换**（不是追加）—— 要给完整列表\n\
                 · `starred`：星标\n\
                 \n\
                 ## 状态怎么用（这是纪律，不是建议）\n\
                 \n\
                 | 动作 | 设成 | 还要做什么 |\n\
                 |---|---|---|\n\
                 | 开始做 | `doing` | —— |\n\
                 | 做完了 | `done` | ⭐ **必须**用 `legion_todo_note` 写一句干了什么 |\n\
                 | 不做了 / 记错了 | `cancelled` | 写一句为什么 |\n\
                 \n\
                 ⚠️ **别只改状态不写笔记** —— 用户看不出你为什么这么做，\n\
                 下次看到这条自己也会困惑。\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ item, status, changed: [{ field, from, to }] }`\n\
                 ⚠️ `changed` 只列**真变了的**字段。什么都没变 ⇒ `changed: []`（不报错）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id":       { "type": "string", "description": "改哪一条" },
                    "content":  { "type": "string", "description": "改标题。空串 = 不改" },
                    "status":   { "type": "string", "enum": ["pending", "doing", "done", "cancelled"], "description": "改状态" },
                    "assignee": { "type": "string", "description": "改归属。⚠️ 空串 = 清空；不传 = 不改" },
                    "dueAt":    { "type": "string", "description": "改截止。⚠️ 空串 = 清空；不传 = 不改" },
                    "tags":     { "type": "array", "items": { "type": "string" }, "description": "⚠️ 全量替换，不是追加" },
                    "starred":  { "type": "boolean", "description": "星标" }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_note".to_string(),
            description: Some(
                "给一条待办追加一条笔记（**只能增，不能改也不能删**）。\n\
                 \n\
                 ## 为什么只能增\n\
                 \n\
                 笔记是**因果链事实** —— 「什么时候、谁说了什么、为什么」。\n\
                 能改的就不是事实了，是观点。\n\
                 \n\
                 所以这个工具**没有** update / delete 的对应物。\n\
                 那不是遗漏，是设计。\n\
                 \n\
                 ## 写什么（这直接决定用户能不能看懂）\n\
                 \n\
                 ✅ 好：查了什么文档、结论是什么、卡在哪、下一步打算做什么\n\
                 ❌ 差：「开始处理」「已完成」← 零信息量，等于没写\n\
                 ❌ 更差：把整段代码 / 整个日志贴进来 —— 用户要结论，不要过程\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `id`（必填）：给哪一条加\n\
                 · `body`（必填）：markdown，空串不写\n\
                 \n\
                 ## ⚠️ `author` 是平台注入的，不是参数\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ item, status, changed: [{ field: \"notes\", from: 2, to: 3 }] }`\n\
                 （报**长度变化**，不重复返回全文 —— 全文已经在 `item` 里了）"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id":   { "type": "string", "description": "给哪一条加笔记" },
                    "body": { "type": "string", "description": "正文（markdown）。写做了什么、结论、卡在哪" }
                },
                "required": ["id", "body"]
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_claim".to_string(),
            description: Some(
                "认领一条待办（= 归属设成我 + 状态设 `doing`，**两个一起改**）。\n\
                 \n\
                 ## 什么时候用\n\
                 \n\
                 · 用户说「这条你来做」「哪些你做吧」\n\
                 · 你自己看到一条该你做的，主动认领\n\
                 \n\
                 ## ⚠️ 为什么不是 `update({assignee, status})`\n\
                 \n\
                 分两次调会出现「已归属但仍 `pending`」的**中间态** ——\n\
                 用户看到会觉得「阿呆接了但没在做」。\n\
                 \n\
                 认领是**一个动作**，不是两个字段的巧合组合。\n\
                 \n\
                 ## 幂等 + 抢占\n\
                 \n\
                 · 已被**自己**认领 ⇒ 什么都不改，`changed: []`（重复调用是安全的）\n\
                 · 被**别人**认领 ⇒ **允许抢**，但 `changed` 里 `from` 会写清原来是谁\n\
                 \n\
                 ⚠️ **看到 `from` 是别人，说明你抢了他的活。**\n\
                 领错了就改回去 —— `changed` 告诉你原来是谁，这就是改回去的依据。\n\
                 如果那条是用户让你领的，那就领，不用担心。\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `id`（必填）\n\
                 · `note`：认领时顺手说一句（落成笔记）\n\
                 \n\
                 ## ⚠️ `assignee` 是平台注入的，不是参数\n\
                 \n\
                 传不了「我认领给阿呆」—— 认领只能是认给自己。\n\
                 要派活给别人用 `legion_todo_update({assignee})`。\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ item, status, changed: [{ field: \"assignee\", from: \"agent:小月\", to: \"agent:阿呆\" }, { field: \"status\", from: \"pending\", to: \"doing\" }] }`"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id":   { "type": "string", "description": "认领哪一条" },
                    "note": { "type": "string", "description": "认领时顺手说一句（落成笔记）" }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            name: "legion_todo_delete".to_string(),
            description: Some(
                "删除一条待办（⚠️ **进废纸篓，不是永久删除**）。\n\
                 \n\
                 ## 什么时候用\n\
                 \n\
                 · 用户说「这条删掉」「清理一下」\n\
                 · 一条明显重复 / 记错的条目\n\
                 \n\
                 ## ⚠️ 跟 `cancelled` 的区别（想清楚再选）\n\
                 \n\
                 | 情况 | 用哪个 |\n\
                 |---|---|\n\
                 | **记错了 / 不需要存在** | `delete`（进废纸篓） |\n\
                 | **这件事不做了，但留着痕迹** | `update({status: \"cancelled\"})` |\n\
                 \n\
                 ## 参数\n\
                 \n\
                 · `id`（必填）\n\
                 \n\
                 ## ⚠️ 你**不能**清空废纸篓\n\
                 \n\
                 那是不可逆的，是用户的动作。\n\
                 别承诺「我帮你清干净了」—— 你结构上做不到。\n\
                 （但你可以用 `legion_todo_status` 看到 `trash: 4`，提醒他「废纸篓里有 4 件」）\n\
                 \n\
                 ## 返回\n\
                 \n\
                 `{ deleted: true, status: { total, trash }, changed: [{ field: \"trashed\", from: false, to: true }] }`\n\
                 `deleted: false` ⇒ id 不存在（不是「删失败了」，是「本来就没有」）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "删哪一条（进废纸篓，可恢复）" }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ 9 个工具，名字全对、不重名、都有 schema。
    ///
    /// 这条测试防的是**加工具时手滑**（复制粘贴忘改名字 ⇒ 两个同名工具）。
    #[test]
    fn nine_todo_tools_with_unique_names_and_schema() {
        let ts = tools();
        assert_eq!(ts.len(), 9, "8 个 + groups（2026-10-21 补的）");

        let mut names: Vec<&str> = ts.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "有重名工具：{names:?}");

        for t in &ts {
            assert!(
                t.name.starts_with("legion_todo_"),
                "命名前缀不对: {}",
                t.name
            );
            assert!(
                t.description.as_ref().is_some_and(|d| d.len() > 100),
                "{} 的 description 太短 —— agent 靠它决定调不调",
                t.name
            );
            let sc = t
                .input_schema
                .as_ref()
                .unwrap_or_else(|| panic!("{} 没有 schema", t.name));
            assert_eq!(sc["type"], "object", "{} 的 schema 必须是 object", t.name);
            // ⚠️ 平台工具永远没有界面
            assert!(
                t.ui_resource.is_none(),
                "{} 是平台工具，不该有 ui_resource",
                t.name
            );
        }
    }

    /// 必填字段跟接口定稿一致（少一个 agent 就能漏传）。
    #[test]
    fn required_fields_match_the_spec() {
        let ts = tools();
        let req = |name: &str| -> Vec<String> {
            let t = ts.iter().find(|t| t.name == name).unwrap();
            t.input_schema.as_ref().unwrap()["required"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert!(req("legion_todo_list").is_empty(), "list 可以空参");
        assert!(req("legion_todo_my").is_empty(), "my 可以空参");
        assert!(req("legion_todo_status").is_empty(), "status 可以空参");
        assert!(
            req("legion_todo_groups").is_empty(),
            "groups 可以空参（结构就那一份）"
        );
        assert_eq!(req("legion_todo_add"), vec!["content"]);
        assert_eq!(req("legion_todo_update"), vec!["id"]);
        assert_eq!(req("legion_todo_note"), vec!["id", "body"]);
        assert_eq!(req("legion_todo_claim"), vec!["id"]);
        assert_eq!(req("legion_todo_delete"), vec!["id"]);
    }

    /// ⚠️ **身份注入的三个字段绝不能出现在 schema 里**。
    ///
    /// 出现了就意味着 agent 能自己填 —— 它就能填 `"user"` 冒充人类。
    /// 这是整个工具的**地基**，不是可选项。
    #[test]
    fn identity_fields_are_never_parameters() {
        let ts = tools();
        // assignee 例外：add / update 允许**指派给别人**（那是派活，不是自报身份）。
        // 但 claim / my / status 这三个「我是谁」的地方绝不能有。
        for name in ["legion_todo_my", "legion_todo_claim", "legion_todo_status"] {
            let t = ts.iter().find(|t| t.name == name).unwrap();
            let props = &t.input_schema.as_ref().unwrap()["properties"];
            assert!(
                props.get("assignee").is_none(),
                "{name} 不能有 assignee 参数 —— 否则 agent 能自称别人"
            );
            assert!(props.get("createdBy").is_none(), "{name} 不能有 createdBy");
            assert!(props.get("author").is_none(), "{name} 不能有 author");
        }
        // 全组都不许出现 createdBy / author
        for t in &ts {
            let props = &t.input_schema.as_ref().unwrap()["properties"];
            assert!(
                props.get("createdBy").is_none(),
                "{} 不能有 createdBy（平台注入）",
                t.name
            );
            assert!(
                props.get("author").is_none(),
                "{} 不能有 author（平台注入）",
                t.name
            );
        }
    }
}
