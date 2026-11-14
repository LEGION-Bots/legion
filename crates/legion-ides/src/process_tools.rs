//! `process_output` 的**执行体**（issue #495 阶段 ③）。
//!
//! ## 它解决什么
//!
//! 阶段 ② 让 `bash` 能后台跑，但**输出被丢弃**（那时没有通道）。
//! 现在把输出接回来：agent 拿 `id` 就能**增量**取走命令说的每一句话。
//!
//! ## ⚠️⚠️ 这个工具是**消费性**的（读了就清）
//!
//! 这是刻意的，也是 issue §4.4 那条「两个游标永不共享」的**一半**：
//!
//! | 谁 | 用哪个接口 | 语义 |
//! |---|---|---|
//! | **agent**（本工具） | [`legion_core::processes::take_output`] | 增量、读了清 |
//! | **UI** | [`legion_core::processes::snapshot_output`] | 只读、反复看 |
//!
//! ⚠️ **UI 绝不能用本工具那条路** —— 它会静默偷走模型永远看不到的字节，
//! 而且不报错。详见 [`legion_core::processes::output`] 的模块文档。
//!
//! ## ⚠️ 只看得到自己的任务
//!
//! 和 `legion_audit` 同一条纪律：`agent_id` 构造时绑死，**结构上够不到别人的**。
//! 做法：查到行之后比一下 `row.agent != self.agent` 就当不存在。
//!
//! ⚠️ 返回 `no_such_process` 而不是「无权访问」——
//! 后者等于**确认了「有这么个 id，但不是你的」**，那本身就是信息泄漏。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::processes::{self, ProcessId};

use crate::tools::platform_spec;

/// 取后台任务的增量输出。
pub struct ProcessOutputTool {
    /// ⭐ 谁在用这个工具（构造时绑死，**结构上够不到别人的任务**）
    agent: Option<String>,
}

impl ProcessOutputTool {
    pub fn new(agent: Option<impl Into<String>>) -> Self {
        Self {
            agent: agent.map(Into::into),
        }
    }
}

#[async_trait]
impl Tool for ProcessOutputTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("process_output")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = if arguments.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
        };

        let Some(raw_id) = args.get("id").and_then(|v| v.as_str()) else {
            return Ok(serde_json::json!({
                "error": "missing_id",
                "message": "process_output 需要 id 参数",
                "hint": "用 bash 的 background: true 起任务时返回的那个 id（形如 proc_0000000a）"
            })
            .to_string());
        };

        // ⚠️ id 形状不对 ⇒ 明确说是 id 的问题，别让 agent 以为「任务没了」
        let Ok(id) = raw_id.parse::<ProcessId>() else {
            return Ok(serde_json::json!({
                "error": "bad_id",
                "message": format!("`{raw_id}` 不是合法的任务 id"),
                "hint": "形如 `proc_0000000a`。它应该来自 bash 的返回信封，不要自己编。"
            })
            .to_string());
        };

        // ── ① 先确认这行存在、而且**归属是对的** ──
        //
        // ⚠️ 顺序很重要：先查归属再读。因为 `take_output` 是**消费性**的
        //    —— 先读后判归属就等于「先偷走再拒」，别人的输出就没了。
        //
        // ⚠️ 没有 agent 身份（测试/探针路径）时**一律拒绝**：
        //    不拒绝就等于「谁都能读任何 id」，那是整个隔离的洞。
        let Some(agent) = self.agent.as_deref() else {
            return Ok(no_agent_envelope());
        };

        let Some(row) = processes::get(&id) else {
            return Ok(no_such_process(raw_id));
        };
        if row.agent != agent {
            // ⚠️ 不说「不是你的」—— 那等于确认了「有这个 id」
            return Ok(no_such_process(raw_id));
        }

        // ── ② 取增量（⚠️ 这一步会**清空** agent 游标）──
        let taken = match processes::take_output(&id) {
            Some(t) => t,
            // ⚠️ get 之后到 take 之间被 stop 掉了（极窄的窗口）——
            //    如实说没了，别编一个空结果
            None => return Ok(no_such_process(raw_id)),
        };

        // ── ③ 组信封 ──
        //
        // ⚠️ `pending` 是 **null** 而不是 `""`（没有新内容时）——
        //    让「它没说话」和「它说了个空行」在类型上分得开。
        // ⚠️ 先取 dropped 再 move `text` —— 反过来的话 `chunk` 已经被部分移走，
        //    后面再用就是 E0382（编译器直接拦下，不会静默错）
        let dropped = taken.chunk.as_ref().map(|c| c.dropped).unwrap_or(0);
        let pending = match taken.chunk {
            Some(c) => serde_json::Value::String(c.text),
            None => serde_json::Value::Null,
        };

        // ⚠️ 状态用**对账后**的（`processes::get` 内部会 reconcile）——
        //    agent 看到的「还在跑没」必须是此刻的事实，不是上次写的。
        let mut out = serde_json::json!({
            "id": id.as_str(),
            "pending": pending,
            // ⭐ **输出是否搬完了** —— 和 status 是两个独立维度。
            //
            // ⚠️ 进程退了但这里还是 false ⇒ 最后一块输出还在管道里没搬过来。
            //    agent 该再读一次，而不是当成「它就说了这些」。
            "outputComplete": taken.output_complete,
            "status": row.status,
            "statusLabel": row.status.label(),
            "lastOutputAt": row.last_output_at,
            "changed": []
        });

        // ⚠️ 只有真丢了才带这个字段 —— 恒带一个 0 是噪音
        if dropped > 0 {
            let obj = out.as_object_mut().expect("刚构造的是 object");
            obj.insert("droppedBytes".to_string(), serde_json::json!(dropped));
            obj.insert(
                "droppedNote".to_string(),
                serde_json::json!(format!(
                    "⚠️ 你没读的时候输出太多，中间丢了 {dropped} 字节 —— 你看到的不是完整日志。"
                )),
            );
        }

        Ok(out.to_string())
    }
}

/// 停掉一个后台任务（issue #495 阶段 ④）。
///
/// ## 与 [`ProcessOutputTool`] 的关系
///
/// 同一个纪律：**只看得到自己的任务**。区别只是 `output` 读增量、`stop` 杀整树。
///
/// ## ⚠️ 杀的是**整棵进程树**
///
/// `sh -c 'sleep 300 &'` 里的 `sleep` 也会被收走 —— 底层走
/// [`legion_core::processes::stop`]，它用 `ProcessGroup`（unix `killpg` /
/// Windows Job Object）。
///
/// ⚠️ 只杀直接子进程的话，孙进程变孤儿继续跑，而且我们再也管不到它——
/// 那比没停更糟（用户机器上留一个无主的进程，没人知道是谁起的）。
pub struct ProcessStopTool {
    /// ⭐ 谁在用这个工具（构造时绑死，**结构上停不了别人的任务**）
    agent: Option<String>,
}

impl ProcessStopTool {
    pub fn new(agent: Option<impl Into<String>>) -> Self {
        Self {
            agent: agent.map(Into::into),
        }
    }
}

#[async_trait]
impl Tool for ProcessStopTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("process_stop")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = if arguments.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
        };

        let Some(raw_id) = args.get("id").and_then(|v| v.as_str()) else {
            return Ok(serde_json::json!({
                "error": "missing_id",
                "message": "process_stop 需要 id 参数",
                "hint": "用 bash 的 background: true 起任务时返回的那个 id（形如 proc_0000000a）"
            })
            .to_string());
        };

        let Ok(id) = raw_id.parse::<ProcessId>() else {
            return Ok(serde_json::json!({
                "error": "bad_id",
                "message": format!("`{raw_id}` 不是合法的任务 id"),
                "hint": "形如 `proc_0000000a`。它应该来自 bash 的返回信封，不要自己编。"
            })
            .to_string());
        };

        // ── ① 先查归属（**在停之前**）──
        //
        // ⚠️ 顺序不能反：先停再判归属 = 把别人的任务杀了再告诉调用方「不是你的」。
        //    那不是报错，那是事故。
        let Some(agent) = self.agent.as_deref() else {
            return Ok(no_agent_envelope());
        };

        let Some(row) = processes::get(&id) else {
            return Ok(no_such_process(raw_id));
        };
        if row.agent != agent {
            // ⚠️ 不说「不是你的」—— 那等于确认了「有这个 id」
            return Ok(no_such_process(raw_id));
        }

        // ── ② 停（kill 整树 + wait 回收）──
        let Some(stopped) = processes::stop(&id) else {
            // ⚠️ get 之后到 stop 之间被清掉了（极窄的窗）—— 如实说没了
            return Ok(no_such_process(raw_id));
        };

        // ── ③ 组信封 ──
        let out = serde_json::json!({
            "id": id.as_str(),
            "status": stopped.status,
            "statusLabel": stopped.status.label(),
            "name": stopped.name,
            "changed": []
        });

        Ok(out.to_string())
    }
}

/// 没有 agent 身份 —— 平台装配问题，不是 agent 的错。
fn no_agent_envelope() -> String {
    serde_json::json!({
        "error": "no_agent",
        "message": "这个环境不知道你是谁，读不了后台任务输出",
        "hint": "平台侧的装配问题，不是你的错 —— 告诉用户。"
    })
    .to_string()
}

/// 这个 id 对你不存在（真的没有 / 不是你的 —— **两者不区分**）。
fn no_such_process(raw_id: &str) -> String {
    serde_json::json!({
        "id": raw_id,
        "error": "no_such_process",
        "message": format!("没有 `{raw_id}` 这个后台任务"),
        "hint": "可能：① 它已经结束很久、表里清掉了；② id 打错了；③ 不是你这轮起的。\
                 ⚠️ 只查得到你自己起的任务。"
    })
    .to_string()
}
