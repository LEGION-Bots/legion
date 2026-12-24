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
//! 规范全文 → `~/.legion/skills/platform-tool-dev/SKILL.md`「六条硬规范」。
//!
//! 以后别的模块（mail / browser）也该有自己的 `xxx_tools.rs`。
//!
//! ## 设计依据（别凭感觉改）
//!
//! - 判据全文：`docs/tool-design.md` §0.5（态势感知）· §2.1（平铺）· §3.4（危险读写拆开）
//! - 接口定稿：`docs/design/feature/todo-tool/v1-tool-interface.html`
//! - 开发步骤：`~/.legion/skills/platform-module-dev/SKILL.md`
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
                "读取待办条目，原始查询 —— 不预置「我的」逻辑。要改某条先用它拿 id。\n\
                 \n\
                 ⚠️ 「我还有多少没做」用 `legion_todo_my`。没有关键字搜索，别试。
                 ⚠️ `matched: 0` 而 `libraryTotal > 0` ⇒ 条件筛窄了，别回「没有待办」。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "listId":     { "type": "string",  "description": "限定某个列表；不传 = 不限（孤儿条目也在结果里）" },
                    "assignee":   { "type": "string",  "description": "\"user\" 或 \"agent:<名字>\"。⚠️ 「未指派」用 assigned:false，不传空串" },
                    "createdBy":  { "type": "string",  "description": "按创建者筛，\"user\" 或 \"agent:<名字>\" —— 查「我建过哪些」用它。跟 assignee 正交，可同时给" },
                    "assigned":   { "type": "boolean", "description": "true = 只看已指派；false = 只看未指派" },
                    "starred":    { "type": "boolean", "description": "只看星标 / 只看没星标的" },
                    "hasDue":     { "type": "boolean", "description": "只看有截止日期的" },
                    "includeDone":{ "type": "boolean", "default": false, "description": "是否含已完成/已取消" },
                    "limit":      { "type": "integer", "minimum": 1, "maximum": 200, "default": 20, "description": "上限 200。被截断时 hasMore=true" }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_my".to_string(),
            description: Some(
                "读取派给我、还没做完的待办。\n\
                 \n\
                 ⭐ 每次开始干活前先调一次 —— 可能有上次没做完的。\n\
                 ⚠️ 有 `doing` 条目 ⇒ 你上次接了没做完：做完设 `done` 并写笔记，做不了改回 `pending` 并写清为什么。"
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
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_status".to_string(),
            description: Some(
                "看 todo 模块全貌，只回计数不回条目正文。不受 limit 约束。\n\
                 \n\
                 用于：用户问「还有多少没做」；`legion_todo_list` 被截断（hasMore）时；某个 id 找不到时先看 `total`。\n\
                 ⚠️ `byStatus.doing > 0` ⇒ 有活接了没做完，配合 `legion_todo_my` 看是哪几条。"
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
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_groups".to_string(),
            description: Some(
                "看目录结构：有哪些分组、每组下有哪些列表、哪些列表没归组。\n\
                 \n\
                 ⚠️ **一个条都没有的列表只有这里看得见** —— 从条目永远反推不出它；`openCount` 也在这里。\n\
                 ⚠️ `ungrouped` 一定要看 —— 用户新建的列表默认在这。\n\
                 ⚠️ 只能读不能改：建组 / 改名 / 移动 / 删都是用户的界面，别答应「我帮你建个分组」。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {}
                // 无参数：目录结构就那一份，没什么可筛的
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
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
                    "status":   { "type": "string", "enum": ["pending", "doing", "done"], "description": "初始状态。不传 = pending。⚠️ `cancelled`（收起）不在这个枚举里 —— 那条路只能走 `legion_todo_delete`" },
                    "note":     { "type": "string", "description": "顺手写的第一段正文（markdown），落成第一条笔记" },
                    "tags":     { "type": "array", "items": { "type": "string" }, "description": "自由标签" },
                    "assignee": { "type": "string", "description": "派给谁。\"user\" 或 \"agent:<名字>\"" },
                    "dueAt":    { "type": "string", "description": "截止日：写 `YYYY-MM-DD`（**本地日历日**，推荐 —— 会归一成当天本地 00:00）；要精确到时刻就写带偏移的 RFC3339（如 `2026-12-25T10:00:00+08:00`）。⚠️ 别拿 UTC 的 `…T00:00:00Z` / `…T23:59:59Z` 去凑「某一天」—— 本地日历日会读成另一天；认不出的写法会被拒" }
                },
                "required": ["content"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_update".to_string(),
            description: Some(
                "修改一条待办（内容 / 状态 / 归属 / 截止 / 标签）。**收起走 `legion_todo_delete`、认领走 `legion_todo_claim`**。\n\
                 ⚠️ 清空字段传空字符串，传 `null` 或不传 = 不改 —— 想清空会**静默不生效**。\n\
                 ⚠️ 状态纪律：`doing` 开始，`done` 收尾并用 `legion_todo_note` 记一句。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id":       { "type": "string", "description": "改哪一条" },
                    "content":  { "type": "string", "description": "改标题。⚠️ 空串会被拒（那会是界面上看不见的空白行）；不想改就别传" },
                    "status":   { "type": "string", "enum": ["pending", "doing", "done"], "description": "改状态。⚠️ `cancelled` 不在这个枚举里 —— 收起用 `legion_todo_delete`" },
                    "assignee": { "type": "string", "description": "派活：填别人或 \"user\"。⚠️ **不能填自己** —— 认领用 `legion_todo_claim`。空串 = 清空；不传 = 不改" },
                    "dueAt":    { "type": "string", "description": "改截止。同 add：`YYYY-MM-DD`（本地日历日）或带偏移 RFC3339；⚠️ 空串 = 清空；不传 = 不改" },
                    "listId":   { "type": "string", "description": "挪到哪个列表。⚠️ 空串 = 挪回未分组；不传 = 不改。用 `legion_todo_groups` 看有哪些列表 id（空列表只有那里看得见）" },
                    "tags":     { "type": "array", "items": { "type": "string" }, "description": "⚠️ 全量替换，不是追加" },
                    "starred":  { "type": "boolean", "description": "星标" }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_note".to_string(),
            description: Some(
                "给一条待办追加笔记，只能增，不能改也不能删（能改的就不是事实）。\n\
                 \n\
                 ⚠️ 别写「开始处理」「已完成」—— 零信息量。别贴整段代码或日志。\n\
                 ✅ 该写：查了什么、结论是什么、卡在哪、下一步打算做什么。"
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
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_claim".to_string(),
            description: Some(
                "认领一条待办 = 归属设成我 + 状态设 `doing`，两个一起改。\n\
                 \n\
                 ⚠️ 别用 `update` 分两次调 —— 会出「已归属但仍 pending」的中间态，用户以为你接了没在做。\n\
                 ⚠️ 被别人认领也能抢：看到 `changed` 的 `from` 是别人，说明你抢了他的活，领错改回去。"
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
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_delete".to_string(),
            description: Some(
                "把一条待办收起来（状态置 `cancelled`，数据一行不丢，随时能改回来）。\n\
                 \n\
                 ⚠️ **只能收起你自己建的**：`user` 或别的 agent 建的会被拒（返回 `notOwner` + 真正的主人）。\n\
                 ⚠️ 只想改内容 / 状态 ⇒ `legion_todo_update`，别用这个。"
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
            entrypoints: None,
        },
        // ══════════════════════════════════════════════════════════
        // 全局设置
        // ══════════════════════════════════════════════════════════
        ToolDescriptor {
            icons: vec![],
            name: "legion_todo_notify".to_string(),
            description: Some(
                "查看 / 切换 todo 自动通知的总开关——关掉后任何人改 todo 都不发唤醒信，省 token。\n\
                 \n\
                 ⚠️ 全局开关，影响所有人和 agent，不是某一条 todo。\n\
                 ⚠️ 关的是传呼叫醒，本机面板刷新不受影响。\n\
                 · 空参 = 读当前状态；要改就传 enabled。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "enabled": {
                        "type": "boolean",
                        "description": "要设成的状态。不传 = 只读当前状态，不改"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ 10 个工具，名字全对、不重名、都有 schema。
    ///
    /// 这条测试防的是**加工具时手滑**（复制粘贴忘改名字 ⇒ 两个同名工具）。
    /// 数量写死：加减工具必须来改这一行 —— 第 10 个是 `legion_todo_notify`
    /// （2026-12-07 补的省 token 总开关）。
    #[test]
    fn ten_todo_tools_with_unique_names_and_schema() {
        let ts = tools();
        assert_eq!(ts.len(), 10, "9 个 + notify 开关（2026-12-07 补的）");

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
    /// 规范全文 → `~/.legion/skills/platform-tool-dev/SKILL.md`「六条硬规范」。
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

    /// ⚠️ **身份注入字段绝不能出现在「写工具」的 schema 里**。
    ///
    /// 出现了就意味着 agent 能自己填 —— 它就能填 `"user"` 冒充人类。
    /// 这是整个工具的**地基**，不是可选项。
    ///
    /// ⭐ 但 `createdBy` 作为 **list 的只读筛选**是另一回事：它只是「查谁建的」，
    ///    agent 填 `"user"` 也只是去看用户建的条目，**改变不了任何条目的作者**
    ///    （作者由平台在 add 时注入）。「身份注入」和「查询筛选」是两种用途，
    ///    一刀切禁会把后者也误伤（#1531）。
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
        // 写工具（会落库/改身份的那批）都不许出现 createdBy / author。
        // list 是只读查询，createdBy 作为筛选参数放行（见上面的判据）。
        let writers = [
            "legion_todo_add",
            "legion_todo_update",
            "legion_todo_note",
            "legion_todo_claim",
            "legion_todo_delete",
        ];
        for name in writers {
            let t = ts.iter().find(|t| t.name == name).unwrap();
            let props = &t.input_schema.as_ref().unwrap()["properties"];
            assert!(
                props.get("createdBy").is_none(),
                "{name} 不能有 createdBy（平台注入，写工具禁）",
            );
            assert!(
                props.get("author").is_none(),
                "{name} 不能有 author（平台注入）",
            );
        }
        // author 是全组通用的笔记作者，任何工具都不该有（笔记作者由平台注入）。
        for t in &ts {
            let props = &t.input_schema.as_ref().unwrap()["properties"];
            assert!(
                props.get("author").is_none(),
                "{} 不能有 author（平台注入）",
                t.name
            );
        }
        // list 的 createdBy 必须在（否则 #1531 的查询能力回退）
        let list = ts.iter().find(|t| t.name == "legion_todo_list").unwrap();
        assert!(
            list.input_schema.as_ref().unwrap()["properties"]
                .get("createdBy")
                .is_some(),
            "legion_todo_list 必须有 createdBy 只读筛选参数"
        );
    }

    /// ⭐⭐ `update` 的 schema **不许**再出现 `cancelled`。
    ///
    /// 2026-12-03 实测：agent 从 `update` 把别人的条目设成 `cancelled`
    /// 等于把别人的活「收起」—— 界面上和删掉一模一样，绕开了删的软闸。
    /// 闸装在 `may_update_as`（core）；这条钉的是**它根本不该在菜单上**：
    /// 闸和菜单两处都要，只装闸的话 agent 会一直试一个永远不行的值。
    #[test]
    fn update_never_offers_cancelled() {
        let ts = tools();
        let t = ts.iter().find(|t| t.name == "legion_todo_update").unwrap();
        let status = &t.input_schema.as_ref().unwrap()["properties"]["status"];
        let vals: Vec<&str> = status["enum"]
            .as_array()
            .expect("status 必须是枚举")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(
            !vals.contains(&"cancelled"),
            "update 的 status 枚举里还有 cancelled：{vals:?}"
        );
        // 三个真正属于「改状态」的值一个不能少
        for want in ["pending", "doing", "done"] {
            assert!(
                vals.contains(&want),
                "update 的 status 枚举缺 {want}：{vals:?}"
            );
        }
    }

    /// ⭐ 两个「走错门」的动作，**说明里必须指向真正的那道门**。
    ///
    /// 闸只能告诉它「不行」；指向入口才能让它继续干活（同 D17-2
    /// 「能靠回显说清的事，不要靠拦下来拦」）。
    #[test]
    fn update_points_at_the_right_door() {
        let ts = tools();
        let t = ts.iter().find(|t| t.name == "legion_todo_update").unwrap();
        let desc = t.description.as_deref().unwrap();
        let props = &t.input_schema.as_ref().unwrap()["properties"];

        // 「收起」引到 delete
        assert!(
            desc.contains("legion_todo_delete"),
            "update 的 desc 没告诉 agent 收起走 delete"
        );
        // 「认领」引到 claim —— desc 和 assignee 参数说明两处都要
        assert!(
            desc.contains("legion_todo_claim"),
            "update 的 desc 没告诉 agent 认领走 claim"
        );
        let assignee_desc = props["assignee"]["description"].as_str().unwrap_or("");
        assert!(
            assignee_desc.contains("legion_todo_claim"),
            "update.assignee 的参数说明没指向 claim：{assignee_desc}"
        );
    }
}
