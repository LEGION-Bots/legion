//! **`legion_browser` 的声明**（issue #189）—— agent 自己驱动浏览器。
//!
//! # 跟 `legion_show` 的区别（别混）
//!
//! | | `legion_show` | `legion_browser`（本工具） |
//! |---|---|---|
//! | 谁在驱动 | 人（用户自己看） | **agent**（自己读 / 执行 JS） |
//! | 干什么 | 展示一份 PDF / HTML 报告 | 查网页、读内容、跑脚本 |
//!
//! 两者共用同一套「起浏览器」的地基（`browser/` 模块），但工具、用途都不同。
//!
//! # ⚠️ 单会话
//!
//! 一个 agent 同一时刻只有一个浏览器窗口。再 `open` 会关掉旧的、开新的。
//!
//! # ⚠️ 窗口可见
//!
//! 不是 headless —— 用户能看见 agent 在碰哪个窗口。

use crate::domain::agent::ToolDescriptor;

/// `legion_browser` 工具的名字（执行体那边也要用，别各写一份）。
pub const NAME: &str = "legion_browser";

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        description: Some(
            "驱动一个**真实浏览器**（无头，默认不弹窗）。给用户看的用 `legion_show`，不是这个。
             \n\
             ⚠️ 验交互用 `click` / `type`，别用 `eval` —— eval 里 el.click() 是合成事件，React/Vue 会忽略。\n\
             ⚠️ 单会话：再 `open` 会关掉旧的。"
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "snapshot", "eval", "click", "type", "screenshot", "status", "close"],
                    "description": "要做什么。open=打开 URL / snapshot=读页面文本（innerText） / eval=跑 JS / click=真实鼠标点击 / type=真实键盘打字 / screenshot=截图（落盘 + 回流） / status=查当前会话（端口 / profile / url，没开则 open:false） / close=关窗口。**滚动用 eval**（window.scrollTo）"
                },
                "url": {
                    "type": "string",
                    "description": "open 用：URL 或本地文件路径"
                },
                "visible": {
                    "type": "boolean",
                    "description": "open 用：**默认 false = 无头不弹窗**。传 true 才开真窗口（只有“要让人真看到”时才需要）"
                },
                "expression": {
                    "type": "string",
                    "description": "eval 用：要执行的 JS 表达式（如 `document.title`）"
                },
                "selector": {
                    "type": "string",
                    "description": "click 必填 / type 可选：CSS 选择器（如 `#submit` / `button.primary` / `input[name=q]`）"
                },
                "text": {
                    "type": "string",
                    "description": "type 用：要输入的文本"
                },
                "path": {
                    "type": "string",
                    "description": "screenshot 用：截图落盘位置。不传 = 落 /tmp（系统会清）；传 = save-as 到指定位置"
                },
                "max_side": {
                    "type": "integer",
                    "default": 512,
                    "description": "screenshot 用：回流缩略图长边上限。看不清传 1024 / 1920"
                }
            },
            "required": ["action"]
        })),
        ui_resource: None,
        visibility: None,
        entrypoints: None,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐⭐ **schema 的 enum 和 description 里列的 action 必须一致。**
    ///
    /// # 为什么需要这条（真踩过，两次）
    ///
    /// 2026-11-06 加 action 时：
    /// 1. description 的换行转义写成了 `\\n`（字面反斜杠）—— 编译绿、测试绿，
    ///    **只有 agent 真去读说明书才会看见 `\n` 字样**。
    /// 2. 加了 `click` / `type` 之后，`call()` 里那句
    ///    「缺少 action（open / snapshot / eval / screenshot / close）」
    ///    漏了这两个 —— **agent 传空参数时看到的是过时清单**。
    ///
    /// 两处都是「编译能过、测试能过、文档坏了」。这条测试把第二类钉死。
    #[test]
    fn declared_actions_match_the_description() {
        let t = tools().into_iter().next().expect("该有一条声明");
        let schema = t.input_schema.expect("必须有 schema");

        let from_schema: Vec<String> = schema["properties"]["action"]["enum"]
            .as_array()
            .expect("action 必须有 enum")
            .iter()
            .map(|v| v.as_str().expect("enum 元素必须是字符串").to_string())
            .collect();

        // description 里的动作清单是        // ⭐ 2026-11-20：动作清单从**工具 desc** 搬到了 **schema 的 `action.description`**。
        // 判据跟着搬，不是删 —— 「加了 action 必须写说明」仍然成立。
        let action_desc = schema["properties"]["action"]["description"]
            .as_str()
            .expect("action 必须有 description");

        let from_desc: Vec<String> = action_desc
            .split(" / ")
            .filter_map(|seg| {
                let seg = seg.strip_prefix("要做什么。").unwrap_or(seg);
                let (name, _) = seg.split_once('=')?;
                let name = name.trim();
                // 只认像标识符的 —— 说明文字里的 ` / `（如「端口 / profile / url」）
                // 会被切开，靠这条把它们滤掉
                (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                    .then(|| name.to_string())
            })
            .collect();

        assert!(
            !from_desc.is_empty(),
            "没从 action 的 description 里认出任何动作 —— \
             格式变了？必须写成 `要做什么。xxx=说明 / yyy=说明`"
        );
        for a in &from_schema {
            assert!(
                from_desc.contains(a),
                "⚠️ action `{a}` 在 schema 的 enum 里，但 description 的动作清单没写它 ——\n\
                 agent 只看 description 做决定，看不到就会以为没这个能力。\n\
                 schema: {from_schema:?}\n\
                 description: {from_desc:?}"
            );
        }
        for a in &from_desc {
            assert!(
                from_schema.contains(a),
                "⚠️ description 里写了 action `{a}`，但 schema 的 enum 没有 ——\n\
                 agent 照着说明调它会被 schema 挡掉。\n\
                 schema: {from_schema:?}\n\
                 description: {from_desc:?}"
            );
        }
    }

    /// ⚠️ description 里不能出现**字面**的 `\n`（两个字符）——
    /// 那是转义写多了一层（`\\n`）的症状，agent 会看到 `\n` 字样而不是换行。
    ///
    /// 这一类错编译完全查不出来（它就是个普通字符序列）。
    #[test]
    fn description_has_real_newlines_not_literal_backslash_n() {
        let t = tools().into_iter().next().expect("该有一条声明");
        let desc = t.description.expect("必须有 description");

        assert!(
            !desc.contains("\\n"),
            "description 里有字面的反斜杠+n（转义写成了 `\\\\n`）——\n\
             agent 看到的是 `\\n` 两个字而不是换行。\n\
             修法：Rust 字符串里写 `\\n`（一个反斜杠），不是 `\\\\n`。"
        );
        assert!(
            desc.contains('\n'),
            "description 一个真换行都没有 —— 那一整段说明会挤成一行，很难读"
        );
    }

    /// ⭐⭐ **schema 里必须有 `visible` 参数，且 description 必须说清默认值**。
    ///
    /// ## 为什么这条值得单测
    ///
    /// 执行体读的是 `args["visible"]`。**schema 里不声明它，agent 就不知道有这个旋钮** ——
    /// 于是它永远传不了 `true`，永远看不见窗口，而代码路径“测试全绿”
    /// （因为执行体确实支持，只是没人知道能传）。
    ///
    /// 这是典型的**“能用了没”与“知道能用”的差**。
    #[test]
    fn schema_声明了_visible_且描述说清默认值() {
        let t = tools().into_iter().next().expect("该有一条声明");
        let schema = t.input_schema.expect("必须有 schema");
        let v = &schema["properties"]["visible"];

        assert!(
            !v.is_null(),
            "schema 里没有 `visible` —— agent 不知道能传，就永远不会传 true。实测：{schema}"
        );
        assert_eq!(v["type"], "boolean", "visible 应该是 boolean：{v}");

        let desc = v["description"].as_str().unwrap_or("");
        assert!(
            desc.contains("false") && desc.contains("无头"),
            "visible 的说明必须说清「默认 false = 无头」，否则 agent 会以为默认可见：{desc}"
        );
    }

    /// ⚠️ 旧描述里的「**窗口可见** —— 用户能看见」必须被改掉。
    ///
    /// 那句话现在**是假的**：默认无头，用户看不到。留着它，agent 会
    /// 跟用户说「你看屏幕上那个按钮」—— 而那上面什么都没有。
    #[test]
    fn description_不再声称窗口总是可见() {
        let t = tools().into_iter().next().unwrap();
        let desc = t.description.unwrap();

        assert!(
            !desc.contains("**窗口可见**"),
            "还在声称「窗口可见」—— 默认已经是无头了，这句话会骗 agent 去指屏幕：\n{desc}"
        );
        assert!(
            desc.contains("无头"),
            "描述里应该说清新默认（无头），否则 agent 会意外地不弹窗：\n{desc}"
        );
    }
}
