//! **协议层** —— 在传输之上说 MCP 的话（initialize / tools / resources）。
//!
//! ## 分工
//!
//! | 层 | 管什么 |
//! |---|---|
//! | [`super::transport`] | 「发一条 JSON、收一条 JSON」（stdio / HTTP 的差别都在那儿） |
//! | **本文件** | 「说什么」（方法名 / 参数 / 结果的形状） |
//! | [`super::manager`] | 「有哪些 server、谁在跑」（启动器 + 注册表） |
//!
//! ⇒ **换传输不动协议** —— 这正是把 HTTP 后端从"前端直连"换成 "Rust" 时
//! 前端一行不用改的原因（它本来就不该知道 MCP 原语）。
//!
//! ## ⚠️ 骨架期**不上 SDK**
//!
//! 手写 JSON-RPC（照实测过的探针）。判据：**上 SDK 是个要单独拍的决定**
//! （引依赖 = 引它的抽象与版本节奏），而骨架期要的是**看清协议**。
//! 等真接内核 / 需求稳定了再评估。

use serde_json::{json, Value};

use super::transport::Transport;
use crate::domain::agent::ToolDescriptor;
use crate::domain::mcp::{McpError, ResourceRef, ServerCapability, UiResource};

/// 我们支持的协议版本（实测官方 server 协商通过）。
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// 客户端标识（server 那边能看到"谁在连"）。
pub const CLIENT_INFO: (&str, &str) = ("legion", env!("CARGO_PKG_VERSION"));

/// 一个**连着的** MCP 会话 —— 传输 + 协议状态。
pub struct McpClient {
    transport: Box<dyn Transport>,
    next_id: i64,
}

impl McpClient {
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self { transport, next_id: 1 }
    }

    pub fn describe(&self) -> String {
        self.transport.describe()
    }

    fn id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 取 `result`；server 回了 `error` 就翻成 [`McpError::Protocol`]。
    fn take_result(v: Value, what: &str) -> Result<Value, McpError> {
        if let Some(err) = v.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("(没给 message)");
            return Err(McpError::Protocol(format!("{what}: {msg}")));
        }
        v.get("result")
            .cloned()
            .ok_or_else(|| McpError::Protocol(format!("{what}: 响应里没有 result")))
    }

    /// ⭐ **握手 + 把能力面拉全** —— 这是"连上"的完整含义。
    ///
    /// 三步：`initialize` → `notifications/initialized` → `tools/list` + `resources/list`。
    /// 回来的是 [`ServerCapability`]（工具 + 资源），装进 manager 的注册表。
    pub fn connect(&mut self) -> Result<ServerCapability, McpError> {
        // ① initialize
        let id = self.id();
        let res = self.transport.request(
            id,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": CLIENT_INFO.0, "version": CLIENT_INFO.1 }
            }),
        )?;
        let res = Self::take_result(res, "initialize")?;

        let server_name = res["serverInfo"]["name"].as_str().unwrap_or("(未知名)").to_string();
        let server_version =
            res["serverInfo"]["version"].as_str().unwrap_or("(未知版本)").to_string();
        let protocol_version = res["protocolVersion"]
            .as_str()
            .unwrap_or(PROTOCOL_VERSION)
            .to_string();

        // ② 握手收尾（通知，没有响应）
        self.transport.notify("notifications/initialized", Value::Null)?;

        // ③ 拉能力面 —— ⚠️ 拉不到**不算连不上**（server 可以没有工具/资源）
        let tools = self.list_tools().unwrap_or_default();
        let resources = self.list_resources().unwrap_or_default();

        Ok(ServerCapability {
            server_name,
            server_version,
            protocol_version,
            tools,
            resources,
        })
    }

    pub fn list_tools(&mut self) -> Result<Vec<ToolDescriptor>, McpError> {
        let id = self.id();
        let v = self.transport.request(id, "tools/list", json!({}))?;
        let res = Self::take_result(v, "tools/list")?;
        Ok(res["tools"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|t| ToolDescriptor {
                        name: t["name"].as_str().unwrap_or_default().to_string(),
                        description: t["description"].as_str().map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn list_resources(&mut self) -> Result<Vec<ResourceRef>, McpError> {
        let id = self.id();
        let v = self.transport.request(id, "resources/list", json!({}))?;
        let res = Self::take_result(v, "resources/list")?;
        Ok(res["resources"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|r| ResourceRef {
                        uri: r["uri"].as_str().unwrap_or_default().to_string(),
                        mime: r["mimeType"].as_str().map(str::to_string),
                        name: r["name"].as_str().map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// 读一份资源的内容 —— ⭐ **host 要交给 iframe 的那份 HTML 就从这儿来**。
    pub fn read_resource(&mut self, uri: &str) -> Result<UiResource, McpError> {
        let id = self.id();
        let v = self.transport.request(id, "resources/read", json!({ "uri": uri }))?;
        let res = Self::take_result(v, "resources/read")?;
        let first = res["contents"]
            .as_array()
            .and_then(|a| a.first())
            .ok_or_else(|| McpError::Protocol("resources/read: contents 是空的".into()))?;
        Ok(UiResource {
            uri: first["uri"].as_str().unwrap_or(uri).to_string(),
            mime: first["mimeType"].as_str().unwrap_or("text/html").to_string(),
            html: first["text"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// 调一个工具，拿回它的结果（拼成一串文本）。
    pub fn call_tool(&mut self, name: &str, args: Value) -> Result<String, McpError> {
        let id = self.id();
        let v = self.transport.request(
            id,
            "tools/call",
            json!({ "name": name, "arguments": args }),
        )?;
        let res = Self::take_result(v, &format!("tools/call({name})"))?;
        // MCP 的 result.content 是块数组（text / image / resource…）。
        // 骨架期只拼文本，别的类型标出来（不静默吞掉）。
        let parts: Vec<String> = res["content"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|b| match b["type"].as_str() {
                        Some("text") => b["text"].as_str().unwrap_or_default().to_string(),
                        Some(other) => format!("[{other}]"),
                        None => String::new(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(parts.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    /// 一个**假的传输** —— 按脚本回话。
    ///
    /// ⭐ 判据：**协议层该能不碰真进程就测**（真进程验证走 `examples/`）。
    /// 这样 `cargo test -p legion-core` 秒级跑完，不依赖 npx / 网络。
    struct Scripted {
        /// 每次 request 按序弹一条回来
        replies: RefCell<VecDeque<Value>>,
        /// 记下发出去的方法名（断言用）
        ///
        /// ⚠️ 用 `Rc<RefCell<…>>` 不是裸 `RefCell` —— 后者 `clone()` 是**深拷贝**，
        /// 测试里 clone 出来的是另一份空数据（踩过）。
        sent: Rc<RefCell<Vec<String>>>,
        notified: Rc<RefCell<Vec<String>>>,
    }

    impl Scripted {
        fn new(replies: Vec<Value>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
                sent: Rc::new(RefCell::new(vec![])),
                notified: Rc::new(RefCell::new(vec![])),
            }
        }
    }

    impl Transport for Scripted {
        fn request(&mut self, _id: i64, method: &str, _params: Value) -> Result<Value, McpError> {
            self.sent.borrow_mut().push(method.to_string());
            self.replies
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| McpError::Transport("脚本用完了".into()))
        }
        fn notify(&mut self, method: &str, _params: Value) -> Result<(), McpError> {
            self.notified.borrow_mut().push(method.to_string());
            Ok(())
        }
        fn describe(&self) -> String {
            "scripted".into()
        }
    }

    fn ok(result: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "result": result })
    }

    #[test]
    fn connect_pulls_server_info_and_capabilities() {
        let t = Scripted::new(vec![
            ok(json!({
                "protocolVersion": "2025-06-18",
                "serverInfo": { "name": "CesiumJS Map Server", "version": "1.0.0" }
            })),
            ok(json!({ "tools": [{ "name": "get-version", "description": "版本" }] })),
            ok(json!({ "resources": [
                { "uri": "ui://cesium-map/mcp-app.html", "mimeType": "text/html;profile=mcp-app" }
            ]})),
        ]);
        let sent_log = t.sent.clone();
        let notified_log = t.notified.clone();
        let mut c = McpClient::new(Box::new(t));
        let cap = c.connect().unwrap();

        assert_eq!(cap.server_name, "CesiumJS Map Server");
        assert_eq!(cap.tools.len(), 1);
        assert_eq!(cap.tools[0].name, "get-version");
        assert_eq!(cap.resources.len(), 1);
        // ⭐ 认得出"这是界面"（D11 责任②的判据）
        assert!(cap.resources[0].is_ui());
        // 顺序：initialize → tools/list → resources/list，中间夹一条 initialized 通知
        assert_eq!(&*sent_log.borrow(), &["initialize", "tools/list", "resources/list"]);
        assert_eq!(&*notified_log.borrow(), &["notifications/initialized"]);
    }

    /// ⚠️ 有的 server **没有工具 / 没有资源**（或没实现这两个方法）——
    /// 那不算"连不上"。这条要是错了，连一个纯 HTTP server 会直接失败。
    #[test]
    fn connect_survives_server_without_tools_or_resources() {
        let t = Scripted::new(vec![
            ok(json!({ "protocolVersion": "2025-06-18", "serverInfo": { "name": "bare", "version": "0" } })),
            // 两步都回 error（方法没实现）
            json!({"jsonrpc":"2.0","id":2,"error":{"message":"method not found"}}),
            json!({"jsonrpc":"2.0","id":3,"error":{"message":"method not found"}}),
        ]);
        let mut c = McpClient::new(Box::new(t));
        let cap = c.connect().unwrap();
        assert_eq!(cap.server_name, "bare");
        assert!(cap.tools.is_empty());
        assert!(cap.resources.is_empty());
    }

    /// server 回 `error` 时要**翻成 Protocol 错**，不能当成成功（否则上层拿到空值还以为是正常）。
    #[test]
    fn protocol_error_is_surfaced() {
        let t = Scripted::new(vec![json!({
            "jsonrpc":"2.0","id":1,"error":{"message":"bad version"}
        })]);
        let mut c = McpClient::new(Box::new(t));
        let e = c.connect().unwrap_err();
        assert!(matches!(e, McpError::Protocol(_)), "应是 Protocol 错，得到 {e:?}");
        assert!(format!("{e}").contains("bad version"));
    }

    #[test]
    fn read_resource_extracts_html_and_mime() {
        let t = Scripted::new(vec![
            ok(json!({ "protocolVersion": "x", "serverInfo": {} })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
            ok(json!({ "contents": [
                { "uri": "ui://x/a.html", "mimeType": "text/html;profile=mcp-app", "text": "<html>hi</html>" }
            ]})),
        ]);
        let mut c = McpClient::new(Box::new(t));
        c.connect().unwrap();
        let u = c.read_resource("ui://x/a.html").unwrap();
        assert_eq!(u.html, "<html>hi</html>");
        assert!(u.mime.contains("mcp-app"));
    }

    #[test]
    fn call_tool_joins_text_blocks() {
        let t = Scripted::new(vec![
            ok(json!({ "protocolVersion": "x", "serverInfo": {} })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
            ok(json!({ "content": [
                { "type": "text", "text": "Echo: hi" },
                { "type": "image", "data": "..." }
            ]})),
        ]);
        let mut c = McpClient::new(Box::new(t));
        c.connect().unwrap();
        let out = c.call_tool("echo", json!({"message":"hi"})).unwrap();
        assert!(out.contains("Echo: hi"));
        // ⚠️ 非文本块**标出来**，不静默吞
        assert!(out.contains("[image]"));
    }
}
