//! **todo 这一组平台工具**（`legion_todo_*`，共 9 个）。
//!
//! ## ⭐ 为什么单独一个文件
//!
//! `toolset.rs` 管的是「**集**」（哪些工具属于 legion 平台）；
//! 这里管的是「**todo 这一组工具长什么样**」。
//!
//! 分开的判据：**这一组工具的 description 加起来是全集里最大的一块**（每轮常驻，
//! 要逐个按六条硬规范打磨），混在 `toolset.rs` 里迟早变成"什么都往里塞"的杂物间。
//!
//! ⚠️ **description 不是说明书**（2026-11-09 煊定）：它只回答「该不该用我」
//! （首行 ≤100 字 + 决策场景 ≤900 字），参数形状归 `input_schema`。
//! 规范全文 → `.ides/platform-tool-dev/SKILL.md`「六条硬规范」。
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

/// todo 这一组的 9 个工具。
///
/// ⚠️ **顺序有意义**：agent 读工具列表时，前面的更容易被记住。
/// 按「先看（读）→ 再动手（写）」排，符合它干活的自然顺序。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        // ══════════════════════════════════════════════════════════
        // 读
        // ══════════════════════════════════════════════════════════
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_list".to_string(),
            description: Some(
                "读取待办条目，原始查询 —— 不预置任何「我的」逻辑。\n\
                 \n\
                 · 想知道「有哪些事」用这个，最常用的入口\n\
                 · 要改某条，先用它拿到 id\n\
                 · 「我还有多少没做」→ 用 `legion_todo_my`，条件已封装\n\
                 · `status.hasMore: true` ⇒ 你看到的不是全部：加大 limit，或改用 `legion_todo_status` 看全貌\n\
                 · `matched: 0` 而 `libraryTotal > 0` ⇒ 是你的条件筛窄了，放宽再查一次，别回「没有待办」\n\
                 · 没有关键字搜索，别浪费调用去试\n\
                 · 排序固定 `createdAt DESC`，没有「按截止日排」这种变体"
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
                    "includeDone":{ "type": "boolean", "default": false, "description": "是否含已完成/已取消" },
                    "limit":      { "type": "integer", "minimum": 1, "maximum": 200, "default": 20, "description": "上限 200。被截断时 hasMore=true" }
                }
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_my".to_string(),
            description: Some(
                "读取派给我、还没做完的待办。\n\
                 \n\
                 · ⭐ 每次开始干活前先调一次 —— 可能有上次没做完的\n\
                 · 用户问「你还有多少 todo 没做」；刚接手一段工作想知道手头有什么\n\
                 · 返回里有 doing 的条目 ⇒ 你上次接了没做完：做完设 `done` 并写笔记，做不了改回 `pending` 并写清为什么\n\
                 · ⚠️ doing 不能放着不管 —— 用户界面上看得见，会来问「这个怎么转了两天了」\n\
                 · 没有 `assignee` 参数，查不到别人的事。这是设计（身份不能自报），不是缺陷"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "includeDone": { "type": "boolean", "default": false, "description": "true = 也看已完成的" }
                }
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_status".to_string(),
            description: Some(
                "看 todo 模块全貌，只回计数不回条目正文。\n\
                 \n\
                 · 用户问「还有多少没做」时用这个，回答最准\n\
                 · `legion_todo_list` 返回 `hasMore: true`（被截断）⇒ 用这个看全貌\n\
                 · 某个 id 找不到 ⇒ 先看 `total`，判断是记错了还是真被删了\n\
                 · `byStatus.doing > 0` ⇒ 有活接了没做完，配合 `legion_todo_my` 看是哪几条\n\
                 · `trash > 0` ⇒ 废纸篓有东西可清理，也是「id 可能被删了」的依据\n\
                 · ⭐ 不受 limit 约束，因为只回数字 —— 全貌永远可见\n\
                 · `scope: \"mine\"` 只能看自己的 —— 「我」是注入的，不能指定别人"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["all", "mine"], "default": "all", "description": "all = 整个模块；mine = 只看派给我的" }
                }
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_groups".to_string(),
            description: Some(
                "看目录结构：有哪些分组、每组下有哪些列表、哪些列表没归组。\n\
                 \n\
                 · 用户说「给产品设计加一条」⇒ 先用这个拿 `listId`\n\
                 · ⚠️ `legion_todo_list` 的条目只有 `listName` 没有 id —— 要往列表里放东西必须先从这里拿\n\
                 · 空列表只有这里看得见（那边只回条目，空列表不产生条目）\n\
                 · `ungrouped` 一定要看 —— 用户新建的列表默认在这，不是特殊状态\n\
                 · 组的 `lists` 是空数组 ⇒ 分好了还没放列表，不是「读不到」\n\
                 · ⚠️ 只能读不能改：建组 / 改名 / 移动 / 删都不是工具，是用户的界面。别答应「我帮你建个分组」\n\
                 · 想知道多少待办 ⇒ `legion_todo_status`；想找某条 ⇒ `legion_todo_list`"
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
            icons: vec![],
            name: "legion_todo_add".to_string(),
            description: Some(
                "新建一条待办。\n\
                 \n\
                 · 用户让你记一件事；你自己干活时发现「这个该单独跟一下」\n\
                 · ⚠️ 只是记录「我干了什么」⇒ 用 `legion_todo_note`（那个是给已有条目的）\n\
                 · ⚠️ 建列表 / 建分组不是工具，是用户的界面，别答应\n\
                 · `createdBy` 由平台注入，不是参数 —— 你建的，作者就是你\n\
                 · 返回的 `changed` 每项 `from` 都是 `null`（从无到有）"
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
            icons: vec![],
            name: "legion_todo_update".to_string(),
            description: Some(
                "修改一条待办（内容 / 状态 / 归属 / 截止 / 标签 / 星标）。\n\
                 \n\
                 · ⚠️ 清空字段传空字符串（`dueAt: \"\"` / `assignee: \"\"`）。传 `null` 或不传 = 不改 —— 想清空会**静默不生效**，你以为清了其实没清\n\
                 · 状态纪律：开始做设 `doing`；做完设 `done` 并用 `legion_todo_note` 写一句干了什么；不做 / 记错设 `cancelled` 并写为什么\n\
                 · ⚠️ 别只改状态不写笔记 —— 用户看不出你为什么这么做，下次自己看到也困惑\n\
                 · `changed` 只列真变了的字段；什么都没变 ⇒ `changed: []`，不报错"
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
            icons: vec![],
            name: "legion_todo_note".to_string(),
            description: Some(
                "给一条待办追加笔记，只能增，不能改也不能删。\n\
                 \n\
                 · 笔记是因果链事实，「能改的就不是事实」⇒ 没有 update / delete 的对应物，不是遗漏\n\
                 · ⚠️ 别写「开始处理」「已完成」—— 零信息量，等于没写\n\
                 · ⚠️ 别贴整段代码或日志 —— 用户要结论，不要过程\n\
                 · 该写：查了什么、结论是什么、卡在哪、下一步打算做什么\n\
                 · `author` 由平台注入，不是参数\n\
                 · 返回报的是笔记条数变化，不重复返回全文（全文已在 `item` 里）"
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
            icons: vec![],
            name: "legion_todo_claim".to_string(),
            description: Some(
                "认领一条待办 = 归属设成我 + 状态设 `doing`，两个一起改。\n\
                 \n\
                 · 用户说「这条你来做」「哪些你做吧」；你看到该你做的，可主动认领\n\
                 · ⚠️ 别用 `update({assignee, status})` 分两次调 —— 会出「已归属但仍 pending」的中间态，用户以为你接了没在做\n\
                 · 幂等：已被自己认领 ⇒ 什么都不改，重复调用安全\n\
                 · 抢占：被别人认领 ⇒ 允许抢，`changed` 的 `from` 会写清原来是谁。看到 `from` 是别人就说明你抢了他的活，领错改回去\n\
                 · `assignee` 由平台注入 —— 传不了「认领给阿呆」；派活给别人用 `legion_todo_update`"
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
            icons: vec![],
            name: "legion_todo_delete".to_string(),
            description: Some(
                "删除一条待办，进废纸篓，不是永久删除。\n\
                 \n\
                 · 用户说「这条删掉」「清理一下」；一条明显重复 / 记错的条目\n\
                 · ⚠️ 跟 `cancelled` 的区别：记错 / 不该存在 ⇒ `delete`；这件事不做了但留着痕迹 ⇒ `legion_todo_update({status: \"cancelled\"})`\n\
                 · ⚠️ 你**不能**清空废纸篓 —— 不可逆，是用户的动作。别承诺「我帮你清干净了」\n\
                 · 但可以用 `legion_todo_status` 看到 `trash: 4`，提醒他「废纸篓里有 4 件」\n\
                 · `deleted: false` ⇒ id 不存在，不是「删失败了」"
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

    /// ⭐ desc 六条硬规范里**可机械验证**的三条（2026-11-09）。
    ///
    /// 守的是：首行 ≤100 字 · 总字符 ≤1000 · 没有 `##` 小节标题。
    /// （另三条 —— 决策场景 ≤900 / 无小作文 / 冷指令 —— 机器判不了，靠 review。）
    ///
    /// 规范全文 → `.ides/platform-tool-dev/SKILL.md`「六条硬规范」。
    /// ⚠️ 这条只管 todo 这一组；**全局闸门见 issue #258**。
    #[test]
    fn descriptions_follow_the_six_rules() {
        for t in tools() {
            let d = t.description.as_deref().unwrap_or("");
            let first = d.lines().next().unwrap_or("");
            let first_n = first.chars().count();
            assert!(first_n <= 100, "{} 首行 {first_n} 字，超 100", t.name);

            let total = d.chars().count();
            assert!(total <= 1000, "{} 的 desc {total} 字，超 1000", t.name);

            assert!(
                !d.contains("\n## "),
                "{} 的 desc 里有 `##` 小节标题 —— 那是文档不是 desc（参数形状归 input_schema）",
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
