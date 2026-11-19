//! 后台任务的三个 agent 侧工具（issue #495）。
//!
//! | 工具 | 干什么 | 阶段 |
//! |---|---|---|
//! | `process_output` | 增量取输出（**消费性**，读了就清） | ③ |
//! | `process_stop` | 停掉任务（整棵进程树） | ④ |
//! | `process_list` | 列出**自己起的**任务 | ① 的验收判据，补做 |
//!
//! ## 先说三个工具共同的那件事：`process_output` 是**消费性**的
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

use legion_core::processes::{self, ProcessId, ProcessRow};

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

        // ⚠️ 这一次 `get` **只用来判归属** —— 所以只把 `agent` 这个字段取出来，
        //    **整个 row 故意不接**（#635）。
        //
        //    为什么要这么绝：以前它接的是整个 `row`，然后信封里用了它的
        //    `status` —— 而那个 status 来自**另一次快照**（`get` 和 `take_output`
        //    各自 lock + reconcile）。两次之间进程可能退出 ⇒ 造出
        //    `outputComplete: true` + `status: running` 这种自相矛盾的返回值。
        //
        //    ⚠️ 光靠注释「记得别用旧的」是不够的 —— 那就成了「结构上不该存在的
        //       东西靠纪律挡」。**不接整个 row，想用也没得用。**
        //
        //    顺序也不能动：先查归属再消费 —— `take_output` 是消费性的，
        //    反过来的话就是「先偷走再拒」，别人的输出就没了。
        let Some(owner_agent) = processes::get(&id).map(|r| r.agent) else {
            return Ok(no_such_process(raw_id));
        };
        if owner_agent != agent {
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

        // ⚠️⚠️ **status 从这里取，不要用上面那个 `owner_row`**（#635）。
        //
        //    `get()` 和 `take_output()` 是**两次独立的快照**（各自 lock + reconcile）。
        //    两次之间进程可能退出 ⇒ 用 ① 的 status + ② 的 outputComplete
        //    会造出 `outputComplete: true` + `status: running` 这种**自相矛盾的信封**。
        //
        //    Windows 上「管道读完 → 进程 reap」的窗口更宽，所以那条 hint 测试
        //    在 Windows 上大约一半概率红（Linux 几乎撞不上）。
        //
        //    ⇒ `taken.row` 和 `output_complete` 来自**同一次锁**。结构上不可能不一致。
        let row = taken.row;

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

        // ⭐ **还在跑 ⇒ 提醒它别轮询**（煊 11-16）
        //
        // 这个时机是**最准的**：agent 调 `process_output` 的那一刻，
        // 就是它拿这个工具当「sleep 完再查一次」用。参数描述它可能不读，
        // 但这是它**正在做的事**的返回值 —— 一定会读。
        //
        // ⚠️ 讲机制而不是下禁令：LLM 的训练先验里「起个任务 → sleep → 再查」
        //    太常见了（其它 agent 工具的示例里全是这么写的），光说「别 sleep」
        //    它照睡。得说清「通知要等这轮结束才进来」这个**本平台特有的机制**。
        //
        // ⭐ 顺便把「跑太久也会叫你一次」带上（issue #692）——
        //    agent 在这一刻问的恰好是「它跑了这么久了还没完，要不要管」——
        //    而这句话正好回答那个疑问。
        if !row.status.is_terminal() {
            let obj = out.as_object_mut().expect("刚构造的是 object");
            obj.insert(
                "hint".to_string(),
                serde_json::json!(
                    "任务还在跑。⭐ **它跑完会主动通知你，别用 `sleep` 轮询**：\
                     通知走队列、**要等这一轮结束才进来** —— 你 sleep 多久它都不会来，只是白占时间。\
                     去做别的事、把这轮正常结束，通知会把你叫醒。\n\
                     ⭐ 跑太久的话平台也会叫你一次（**只一次，不会 kill 它**）—— \
                     所以这里你不用管它跑了多久。"
                ),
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

/// 列出**你自己起的**后台任务。
///
/// ## 它补的是一个「验收判据没兑现」的洞
///
/// issue #495 §五 ① 的验收判据原文就是「`process_list` 能看到它」，但这个
/// 工具一直没做：`processes::list()` 阶段 ① 就写好了，而 toolset 里只声明了
/// `process_output`（③）和 `process_stop`（④）—— 它漏在两头中间。
///
/// ⇒ 实际后果：agent 起了后台任务拿到 id，**id 一丢就再也找不回来**
/// （上下文压缩、跨 turn、自己忘了）。而结束通知是**结束之后**才发一条，
/// 进程还活着的那段时间里 agent 完全是盲的，只能靠记性。
///
/// ## ⚠️ 为什么归属过滤必须在**这一层**
///
/// [`legion_core::processes::list`] 是**中性**的 —— 它不认识「谁在问」
/// （它的文档注释明写「不给 agent 的 `process_list` 直接转发」）。
/// 直接把结果转给 agent ⇒ t2 能看到 t1 在跑什么。
///
/// 所以过滤在这里做，和另外两个工具同一道门：**只看得到自己起的**。
///
/// ## ⚠️ 它返回的不是输出
///
/// 输出走 [`ProcessOutputTool`]（消费性）。这里只回答「有什么在跑」。
pub struct ProcessListTool {
    /// ⭐ 谁在用这个工具（构造时绑死，**结构上看不到别人的任务**）
    agent: Option<String>,
}

impl ProcessListTool {
    pub fn new(agent: Option<impl Into<String>>) -> Self {
        Self {
            agent: agent.map(Into::into),
        }
    }

    /// 表里的一行 → agent 看的 JSON。
    ///
    /// ⚠️ `status` 是**对账后**的（`processes::list` 内部会 reconcile）——
    /// agent 看到的「还在跑没」必须是此刻的事实。
    fn row_json(row: &ProcessRow) -> serde_json::Value {
        // ⚠️ `row` 是**引用** —— `String` / `Option<String>` 字段必须 clone，
        //    直接写 `row.name` 是「move out of borrow」（E0507）。
        serde_json::json!({
            "id": row.id.as_str(),
            "name": row.name.clone(),
            // ⚠️ 给**完整**命令行：id 丢了的时候，命令是重新认领这个任务的最强线索。
            //    `name` 只是首行（给 UI 一行显示用）。
            "command": row.command.clone(),
            "kind": row.kind,
            "kindLabel": row.kind.label(),
            "status": row.status.clone(),
            "statusLabel": row.status.label(),
            "pid": row.pid,
            "cwd": row.cwd.clone(),
            "startedAt": row.started_at.clone(),
            "endedAt": row.ended_at.clone(),
            // ⭐ 软观测：「还在正常干活」只能靠这个推，status 只回答「活着没」
            "lastOutputAt": row.last_output_at.clone(),
        })
    }
}

#[async_trait]
impl Tool for ProcessListTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("process_list")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = if arguments.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
        };

        // 默认只列**还在跑**的：结束那一刻通知会自己送到，不用专门来看。
        let include_finished = args
            .get("includeFinished")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // ⚠️ 没有 agent 身份（测试/探针路径）时**一律拒绝** ——
        //    不拒绝就等于「谁都能看全表」，那是隔离的洞。
        let Some(agent) = self.agent.as_deref() else {
            return Ok(no_agent_envelope());
        };

        // ── ① 归属过滤（⚠️ 在**这一层**做，`list()` 是中性的）──
        let mut mine: Vec<ProcessRow> = processes::list()
            .into_iter()
            .filter(|r| r.agent == agent)
            .collect();

        let finished_n = mine.iter().filter(|r| r.status.is_terminal()).count();
        if !include_finished {
            mine.retain(|r| !r.status.is_terminal());
        }

        // 新的在前。
        // ⚠️ `started_at` 是 RFC3339 —— 同时区下按字符串倒序就是按时间倒序
        //    （同一个进程里生成的，时区必然一致）。
        mine.sort_by(|a, b| b.started_at.cmp(&a.started_at));

        let running = mine.iter().filter(|r| !r.status.is_terminal()).count();
        let is_empty = mine.is_empty();
        let tasks: Vec<_> = mine.iter().map(Self::row_json).collect();

        let mut out = serde_json::json!({
            "count": tasks.len(),
            "runningCount": running,
            "tasks": tasks,
            "changed": []
        });

        let obj = out.as_object_mut().expect("刚构造的是 object");

        // ⚠️ 藏了东西就**说出来** —— 静默丢掉「还有 N 个已结束的」是这里最容易犯的错
        if !include_finished && finished_n > 0 {
            obj.insert("finishedHidden".to_string(), serde_json::json!(finished_n));
            obj.insert(
                "hint".to_string(),
                serde_json::json!(format!(
                    "还有 {finished_n} 个**已结束**的任务没列出来 —— \
                     想看退出码 / 找回刚跑完的 id，传 includeFinished: true。"
                )),
            );
        }

        // 空表时说一句「怎么起一个」—— 这个工具多半就是用来发现「原来还能后台跑」的
        if is_empty && (include_finished || finished_n == 0) {
            obj.insert(
                "note".to_string(),
                serde_json::json!(
                    "你现在没有后台任务在跑。要起一个：`bash` 传 `background: true`。"
                ),
            );
        }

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
