//! **秒表** —— legion 的第一个内置 MCP App（工作台）。
//!
//! ## 它的定位：**机制试验台**，不是「有用的小工具」
//!
//! 一个 server 就能覆盖 MCP App 的全部机制：
//!
//! | 机制 | 这里怎么体现 |
//! |---|---|
//! | 资源型工具（返回句柄） | `stopwatch_start` → `watch_id` |
//! | 工具面（agent 用） | `tools/list` / `tools/call` |
//! | UI 面（人用） | `resources/read` 返回 `APP_HTML` |
//! | 双向同步 | server 状态变 → `AgentEvent::ToolResult` → View 跟着变 |
//!
//! ## ⭐ 形状：**handle 型，不按 agent 分桶**
//!
//! 判据 → [`docs/tool-design.md`](../../../../docs/tool-design.md) §3.5
//!
//! > 状态不止一个时，**别按「谁」定位，按「哪个 id」定位**。
//!
//! ```text
//! start({label?})    → { watch_id }
//! read({watch_id})   → { running, elapsed_ms }
//! stop({watch_id})   → { elapsed_ms }
//! list()             → { items: [...] }      ← 兜底
//! ```
//!
//! **内部是 `HashMap<watch_id, Stopwatch>`，不是 `HashMap<agent_id, Stopwatch>`。**
//!
//! 两种做法的差别不是实现口味，是**能力**：
//!
//! | 方案 | 一个 agent 能开几个 |
//! |---|---|
//! | 按 agent 分桶 | **只能一个** |
//! | 扁平 id 索引（本文） | **想开几个开几个** |
//!
//! t1 拿到的 `watch_id` 和 t2 拿到的必然不同 ⇒ 两个秒表永远串不了，
//! 而且**不需要知道「谁」**。
//!
//! ## ⚠️ 为什么 `list` 必须有
//!
//! agent 忘了 `watch_id` 就再也停不掉那个表 ⇒ 进程里留一个**孤儿计时器**。
//!
//! 反例实测（2026-11-02）：Excalidraw MCP App **没有 list** ——
//! 忘了 `checkpointId` 就永远找不回那张图。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::mcp::inprocess::{Handler, InProcessTransport};

/// UI 资源的 URI（工具 `_meta.ui.resourceUri` 指向它）
pub const UI_URI: &str = "ui://stopwatch/app.html";

/// 一个秒表。
#[derive(Debug, Clone)]
struct Stopwatch {
    label: Option<String>,
    /// 正在跑时是 `Some`，停了是 `None`
    started: Option<Instant>,
    /// 已经跑过的时间（停过的累加值）
    accumulated: Duration,
}

impl Stopwatch {
    fn elapsed(&self) -> Duration {
        match self.started {
            Some(t) => self.accumulated + t.elapsed(),
            None => self.accumulated,
        }
    }

    fn running(&self) -> bool {
        self.started.is_some()
    }

    fn to_json(&self, id: &str) -> Value {
        json!({
            "watch_id": id,
            "label": self.label,
            "running": self.running(),
            "elapsed_ms": self.elapsed().as_millis() as u64,
        })
    }
}

#[derive(Default)]
struct State {
    /// ⭐ 扁平表 —— 不按 agent 分。见文件头。
    watches: HashMap<String, Stopwatch>,
}

impl State {
    /// 汇总态势（`status` 格：回答「我原本不知道的整体是什么」）
    fn status(&self) -> Value {
        let running = self.watches.values().filter(|w| w.running()).count();
        json!({
            "total": self.watches.len(),
            "running": running,
            "stopped": self.watches.len() - running,
        })
    }
}

/// 生成一个 `watch_id`。
///
/// ⚠️ **必须 server 端生成** —— 客户端生成会碰撞（判据 5，§3.5.5）。
/// Excalidraw 用 `crypto.randomUUID()` 是对的，同一条判据。
///
/// 手法跟 `local_server::auth::new_token` 一样（仓库既有做法，不引新依赖）：
/// 128 bit 随机转 hex。碰撞概率对「一个进程里的秒表」可以忽略。
fn new_watch_id(existing: &HashMap<String, Stopwatch>) -> String {
    loop {
        let id = format!(
            "{:016x}{:016x}",
            rand::random::<u64>(),
            rand::random::<u64>()
        );
        if !existing.contains_key(&id) {
            return id;
        }
    }
}

fn as_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// ⚠️ 找不到 id 时的错 —— 必须**告诉 agent 怎么办**（§0.5.3：失败要给 hint）
fn not_found(id: &str, state: &State) -> String {
    let known: Vec<&str> = state.watches.keys().map(String::as_str).collect();
    format!(
        "没有 watch_id={id} 的秒表。\n\n\
         ## 怎么办\n\
         调 `stopwatch_list()` 看现在有哪些。{}{}",
        if known.is_empty() {
            "\n（现在一个都没有 —— 需要先 `stopwatch_start()`）"
        } else {
            "\n（现有的 id 见 list 的输出）"
        },
        // ⚠️ 别把「别人开的」也说成「你的」—— 这里没有「谁」的概念
        ""
    )
}

fn handle(method: &str, params: &Value, state: &Arc<Mutex<State>>) -> Result<Value, String> {
    match method {
        "initialize" => Ok(json!({
            // ⚠️ 跟客户端对齐（#315）。以前这里写的是 "2024-11-05" ——
            //    内置 server 报的版本比客户端老，虽不影响握手，但那是**假信息**。
            "protocolVersion": "2025-11-25",
            "capabilities": {
                "tools": {},
                "resources": {},
            },
            "serverInfo": {
                "name": "legion-stopwatch",
                "version": "0.1.0",
                // ⭐ 2025-11-25 的新字段（#315 的**全部目的**）：
                //    HUD 里 agent 看到的不再只是 `stopwatch` 三个字，
                //    而是「它到底是干嘛的」⇒ 才知道该不该 attach。
                "description": "秒表：开始 / 停止 / 读秒 / 列历史，用来计时一件正在做的事",
            },
        })),

        "tools/list" => Ok(json!({ "tools": tools() })),

        "resources/list" => Ok(json!({
            "resources": [{
                "uri": UI_URI,
                "name": "秒表",
                "mimeType": "text/html",
            }]
        })),

        "resources/read" => {
            let uri = as_str(params, "uri").unwrap_or_default();
            if uri != UI_URI {
                return Err(format!("没有这个资源：{uri}"));
            }
            Ok(json!({
                "contents": [{
                    "uri": UI_URI,
                    "mimeType": "text/html",
                    // ⚠️ 这份 HTML **必须接 AppBridge**，否则挂载会卡死在
                    //    `await initialized`（skill §3 坑②）
                    "text": APP_HTML,
                }]
            }))
        }

        "tools/call" => {
            let name = as_str(params, "name").unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let mut st = state.lock().map_err(|e| format!("状态锁坏了：{e}"))?;

            match name.as_str() {
                "stopwatch_start" => {
                    let id = new_watch_id(&st.watches);
                    let label = as_str(&args, "label");
                    st.watches.insert(
                        id.clone(),
                        Stopwatch {
                            label: label.clone(),
                            started: Some(Instant::now()),
                            accumulated: Duration::ZERO,
                        },
                    );
                    Ok(tool_ok(
                        json!({
                            "watch_id": id,
                            "label": label,
                            "running": true,
                            "elapsed_ms": 0,
                        }),
                        st.status(),
                    ))
                }

                "stopwatch_read" => {
                    let id = as_str(&args, "watch_id").unwrap_or_default();
                    let w = st.watches.get(&id).ok_or_else(|| not_found(&id, &st))?;
                    Ok(tool_ok(w.to_json(&id), st.status()))
                }

                "stopwatch_stop" => {
                    let id = as_str(&args, "watch_id").unwrap_or_default();
                    // ⚠️ 先判存在再 `get_mut` —— 否则 `ok_or_else` 的闭包
                    //    要不可变借 `st` 做 hint，跟 `get_mut` 撞车。
                    if !st.watches.contains_key(&id) {
                        return Err(not_found(&id, &st));
                    }
                    let status = st.status();
                    let w = st.watches.get_mut(&id).expect("刚判过存在");
                    // 幂等：已经停了就返回已有的累计值，**不报错**
                    if let Some(t) = w.started.take() {
                        w.accumulated += t.elapsed();
                    }
                    Ok(tool_ok(w.to_json(&id), status))
                }

                "stopwatch_list" => {
                    // ⚠️ 排序是为了输出稳定 —— HashMap 的顺序是随机的，
                    //    不排会让「同样的状态两次调用结果不同」，难比对。
                    let mut items: Vec<(String, Value)> = st
                        .watches
                        .iter()
                        .map(|(id, w)| (id.clone(), w.to_json(id)))
                        .collect();
                    items.sort_by(|a, b| a.0.cmp(&b.0));
                    let items: Vec<Value> = items.into_iter().map(|(_, v)| v).collect();
                    Ok(tool_ok(json!({ "items": items }), st.status()))
                }

                other => Err(format!(
                    "没有这个工具：{other}\n\n\
                     ## 有这些\n\
                     stopwatch_start / stopwatch_read / stopwatch_stop / stopwatch_list"
                )),
            }
        }

        other => Err(format!("没实现这个方法：{other}")),
    }
}

/// 把「根字段 + status」包成 MCP 的 `CallToolResult`。
///
/// 形状对齐 `docs/tool-design.md` §0.5.4 的统一信封：
/// - `structuredContent` = 根字段 + `status`（机器读）
/// - `content[0].text`  = 人读的一句话（⚠️ **不能是 JSON 的复述**）
fn tool_ok(root: Value, status: Value) -> Value {
    let mut sc = root;
    if let Some(obj) = sc.as_object_mut() {
        obj.insert("status".into(), status);
    }

    let text = summarize(&sc);
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": sc,
        "isError": false,
    })
}

/// 给人/agent 读的一句话摘要。
fn summarize(sc: &Value) -> String {
    if let Some(ms) = sc.get("elapsed_ms").and_then(Value::as_u64) {
        let secs = ms as f64 / 1000.0;
        let state = if sc.get("running").and_then(Value::as_bool) == Some(true) {
            "在跑"
        } else {
            "已停"
        };
        let label = sc
            .get("label")
            .and_then(Value::as_str)
            .map(|l| format!("「{l}」"))
            .unwrap_or_default();
        return format!("秒表{label} {state}：{secs:.3} 秒");
    }

    if let Some(items) = sc.get("items").and_then(Value::as_array) {
        if items.is_empty() {
            return "现在没有秒表。要计时先调 stopwatch_start。".into();
        }
        let lines: Vec<String> = items
            .iter()
            .map(|w| {
                let id = w.get("watch_id").and_then(Value::as_str).unwrap_or("?");
                let ms = w.get("elapsed_ms").and_then(Value::as_u64).unwrap_or(0);
                let running = w.get("running").and_then(Value::as_bool).unwrap_or(false);
                let label = w
                    .get("label")
                    .and_then(Value::as_str)
                    .map(|l| format!("「{l}」"))
                    .unwrap_or_default();
                format!(
                    "- {label}{id}  {}  {:.3}s",
                    if running { "在跑" } else { "已停" },
                    ms as f64 / 1000.0
                )
            })
            .collect();
        return format!("共 {} 个秒表：\n{}", items.len(), lines.join("\n"));
    }

    "ok".into()
}

/// 工具清单。
fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "stopwatch_start",
            "description": concat!(
                "开一个秒表，**立刻开始计时**。\n\n",
                "## 返回\n",
                "`{ watch_id, label, running, elapsed_ms }` —— **把 `watch_id` 记下来**，\n",
                "后面 `stopwatch_read` / `stopwatch_stop` 都要用它。\n\n",
                "## 可以开多个\n",
                "每次调用都是**一个新表**，id 各不相同。\n",
                "想同时计「编译花了多久」和「写测试花了多久」就调两次。\n\n",
                "## ⚠️ 忘了 id 怎么办\n",
                "调 `stopwatch_list()` —— 它会列出**所有**秒表。\n",
                "（没有 list 的话，忘了 id 就永远停不掉那个表。）",
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "label": {
                        "type": "string",
                        "description": "给这个秒表起个名（可选）。纯粹给人看，不参与定位。"
                    }
                }
            },
            "_meta": { "ui": { "resourceUri": UI_URI } }
        }),
        json!({
            "name": "stopwatch_read",
            "description": concat!(
                "读一个秒表的当前值。**不停表**，随时可以再读。\n\n",
                "## 参数\n",
                "`watch_id` —— `stopwatch_start` 返回的那个。\n",
                "**必填**：不接受「读我的秒表」这种说法（本工具没有「谁」的概念）。\n\n",
                "## 返回\n",
                "`{ watch_id, label, running, elapsed_ms }`\n",
                "- `running` = 还在跑吗\n",
                "- `elapsed_ms` = **已经跑了多少毫秒**（停了就是这个表的最终值）",
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "watch_id": { "type": "string", "description": "秒表 id" }
                },
                "required": ["watch_id"]
            },
            "_meta": { "ui": { "resourceUri": UI_URI } }
        }),
        json!({
            "name": "stopwatch_stop",
            "description": concat!(
                "停表，返回最终耗时。\n\n",
                "## 幂等\n",
                "**已经停过的表再停一次不报错**，返回原来的最终值。\n",
                "所以重复调用是安全的（网络重试、agent 不确定的时候）。\n\n",
                "## 停了之后还能读\n",
                "`stopwatch_read` 照样能读，`running` 会是 `false`，\n",
                "`elapsed_ms` 是最终值。**表不会被删掉。**",
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "watch_id": { "type": "string", "description": "秒表 id" }
                },
                "required": ["watch_id"]
            },
            "_meta": { "ui": { "resourceUri": UI_URI } }
        }),
        json!({
            "name": "stopwatch_list",
            "description": concat!(
                "列出**所有**秒表（不只是你开的）。\n\n",
                "## 什么时候用\n",
                "- 忘了 `watch_id`\n",
                "- 想知道现在有几个表在跑\n",
                "- `stopwatch_stop` 报「没有这个 id」之后\n\n",
                "## ⚠️ 为什么不「只列我的」\n",
                "这个工具**没有「谁」的概念** —— 秒表靠 id 定位，不靠身份。\n",
                "要让某个表只被自己用，就**别把它的 id 告诉别人**。",
            ),
            "inputSchema": { "type": "object", "properties": {} },
            "_meta": { "ui": { "resourceUri": UI_URI } }
        }),
    ]
}

/// 界面 HTML。
///
/// ⚠️⚠️ **必须接 AppBridge**（`await app.connect()`）。
/// 不接的后果不是「按钮不能点」，是**整个挂载卡死在 `await initialized`**。
/// 正常握手 4 条消息，缺一不可：
///
/// ```text
/// ui/notifications/sandbox-proxy-ready
/// ui/initialize
/// ui/notifications/initialized      ← 卡的就是这条
/// ui/notifications/size-changed
/// ```
static APP_HTML: &str = include_str!("stopwatch_app.html");

/// 造一个全新的秒表 server（**独立状态**）。
///
/// ⚠️ 每次调用都新建一份 `State` —— 这是对的：一个 transport 实例 = 一个 server，
/// 状态跟着实例走。多 agent 各挂各的实例就天然隔离（如果需要的话）。
pub fn transport() -> InProcessTransport {
    let state = Arc::new(Mutex::new(State::default()));
    let handler: Handler = Arc::new(move |m, p| handle(m, p, &state));
    InProcessTransport::spawn(handler)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::Transport;

    fn call(t: &mut InProcessTransport, name: &str, args: Value) -> Value {
        t.request(1, "tools/call", json!({ "name": name, "arguments": args }))
            .unwrap()
    }

    fn ok(v: &Value) -> &Value {
        assert!(
            v["error"].is_null(),
            "不该有 error：{}",
            serde_json::to_string_pretty(v).unwrap()
        );
        &v["result"]["structuredContent"]
    }

    /// 三个工具都在，且都指向 UI 资源
    #[test]
    fn tools_list_报出四个工具且带_ui_资源() {
        let mut t = transport();
        let r = t.request(1, "tools/list", json!({})).unwrap();
        let tools = r["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            vec![
                "stopwatch_start",
                "stopwatch_read",
                "stopwatch_stop",
                "stopwatch_list"
            ]
        );

        // 每个工具都该声明 UI 资源（它们共享同一个工作台界面）
        for t in tools {
            assert_eq!(
                t["_meta"]["ui"]["resourceUri"].as_str(),
                Some(UI_URI),
                "{} 少了 ui.resourceUri",
                t["name"]
            );
        }
    }

    /// ⭐ 核心：start 拿 id，read/stop 用 id
    #[test]
    fn start_返回_id_且能按_id_操作() {
        let mut t = transport();

        let sc = ok(&call(&mut t, "stopwatch_start", json!({"label": "编译"}))).clone();
        let id = sc["watch_id"].as_str().unwrap().to_string();
        assert_eq!(sc["label"], "编译");
        assert_eq!(sc["running"], true);

        let sc = ok(&call(&mut t, "stopwatch_read", json!({"watch_id": id}))).clone();
        assert_eq!(sc["watch_id"], id);
        assert_eq!(sc["running"], true);

        let sc = ok(&call(&mut t, "stopwatch_stop", json!({"watch_id": id}))).clone();
        assert_eq!(sc["running"], false);
    }

    /// ⭐⭐ 这条是本 issue 的**核心断言**：两个表互不影响。
    ///
    /// 模拟「t1 和 t2 各开一个」—— 拿到的 id 必然不同，各停各的。
    #[test]
    fn 两个秒表互不影响() {
        let mut t = transport();

        let a = ok(&call(&mut t, "stopwatch_start", json!({"label": "t1 的"}))).clone();
        let b = ok(&call(&mut t, "stopwatch_start", json!({"label": "t2 的"}))).clone();

        let id_a = a["watch_id"].as_str().unwrap().to_string();
        let id_b = b["watch_id"].as_str().unwrap().to_string();

        assert_ne!(id_a, id_b, "两个秒表拿到了同一个 id");

        // 停掉 a，b 必须还在跑
        ok(&call(&mut t, "stopwatch_stop", json!({"watch_id": id_a})));

        let rb = ok(&call(&mut t, "stopwatch_read", json!({"watch_id": id_b}))).clone();
        assert_eq!(rb["running"], true, "停了 a 之后 b 不该停");
        assert_eq!(rb["label"], "t2 的");

        let ra = ok(&call(&mut t, "stopwatch_read", json!({"watch_id": id_a}))).clone();
        assert_eq!(ra["running"], false);
    }

    /// 停表是幂等的 —— 停两次不报错，值不变
    #[test]
    fn stop_是幂等的() {
        let mut t = transport();
        let sc = ok(&call(&mut t, "stopwatch_start", json!({}))).clone();
        let id = sc["watch_id"].as_str().unwrap().to_string();

        let first = ok(&call(&mut t, "stopwatch_stop", json!({"watch_id": id}))).clone();
        std::thread::sleep(Duration::from_millis(20));
        let second = ok(&call(&mut t, "stopwatch_stop", json!({"watch_id": id}))).clone();

        assert_eq!(
            first["elapsed_ms"], second["elapsed_ms"],
            "停了之后再停，耗时不该继续涨"
        );
    }

    /// ⭐ list 是兜底：忘了 id 也能找回来
    #[test]
    fn list_能列出所有秒表() {
        let mut t = transport();

        let empty = ok(&call(&mut t, "stopwatch_list", json!({}))).clone();
        assert_eq!(empty["items"].as_array().unwrap().len(), 0);

        ok(&call(&mut t, "stopwatch_start", json!({"label": "一"})));
        ok(&call(&mut t, "stopwatch_start", json!({"label": "二"})));

        let sc = ok(&call(&mut t, "stopwatch_list", json!({}))).clone();
        let items = sc["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(sc["status"]["total"], 2);
        assert_eq!(sc["status"]["running"], 2);
    }

    /// 找不到 id 时，错误里要告诉 agent 怎么办（不能只说 "not found"）
    #[test]
    fn 找不到_id_的错误带_hint() {
        let mut t = transport();
        let r = call(&mut t, "stopwatch_read", json!({"watch_id": "不存在"}));
        let msg = r["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(msg.contains("stopwatch_list"), "错误里没给 hint：{msg}");
    }

    /// 不存在的工具要报错（不能静默成功）
    #[test]
    fn 不存在的工具报错() {
        let mut t = transport();
        let r = call(&mut t, "no_such_tool", json!({}));
        assert!(r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("没有这个工具"));
    }

    /// 界面资源能读到，而且是 HTML
    #[test]
    fn 能读到界面资源() {
        let mut t = transport();
        let r = t
            .request(1, "resources/read", json!({"uri": UI_URI}))
            .unwrap();
        let c = &r["result"]["contents"][0];
        assert_eq!(c["mimeType"], "text/html");
        let html = c["text"].as_str().unwrap();
        assert!(html.contains("AppBridge") || html.contains("app.connect"));
        assert!(html.len() > 1000, "界面 HTML 太小了：{} 字节", html.len());
    }

    /// ⚠️ 界面 HTML 必须真的接 AppBridge —— 不接会卡死挂载
    ///
    /// 这条是**静态检查**：HTML 里必须有 `connect()` 调用。
    /// 真实握手要靠人肉验（macOS 没有 CDP）。
    #[test]
    fn 界面_html_接了_app_bridge() {
        assert!(
            APP_HTML.contains("app.connect()"),
            "HTML 里没有 app.connect() —— 挂载会卡在 await initialized"
        );
    }
}
