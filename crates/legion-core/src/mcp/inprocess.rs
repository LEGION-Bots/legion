//! **进程内传输** —— server 住在 legion 自己进程里，走两条 mpsc channel。
//!
//! ## 为什么需要它
//!
//! 内置工作台（秒表是第一个）有两条路：
//!
//! | 方案 | 代价 |
//! |---|---|
//! | A. 打 stdio exe 随包分发 | 要交叉编译、要管 exe 路径、debug/release 两套 |
//! | **B. 进程内传输（本文）** | 不用管 exe，但要求 `Transport` 形状撑得住 |
//!
//! ⚠️ **两者的差别只有传输**。握手 / `tools/list` / `tools/call` 走的都是同一个
//! [`McpClient`](super::client::McpClient)，一行不改。
//! 如果发现要为「内置」写第二条调用路径 ⇒ 说明设计错了。
//!
//! ## ⚠️ 一条形状约束（不是坑，是**前提**）
//!
//! `Transport::request` 是**同步阻塞 + `&mut self`**：
//!
//! ```ignore
//! fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value, McpError>;
//! ```
//!
//! ⇒ **server 必须跑在另一个线程**。否则 client 发完就在原地等响应，
//! 而响应得由同一根线程上的 server 产生 ⇒ **自己等自己，死锁**。
//!
//! ## 为什么要按 id 挑响应
//!
//! [`Transport`] 的注释写着「不能读一行就当响应」—— 因为 server 会**主动推**通知
//! （`notifications/tools/list_changed` 之类）。
//!
//! 如果偷懒「收到啥就是啥」，一条通知就会把后续所有响应**错位一格**，
//! 而且**不会报错** —— 只会静默给出错误结果。这类 bug 最难查。
//!
//! ⇒ 跟 stdio 那条路**完全同一个语义**：按 id 挑，跳过的记下来（可断言）。

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::transport::Transport;
use crate::domain::mcp::McpError;

/// 处理一条请求 —— 返回 JSON-RPC 的 `result`。
///
/// 错误走 `Err(String)`，会被包成 JSON-RPC error 交回 client。
pub type Handler = Arc<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

/// 一条请求最多等多久。
///
/// ⚠️ 内置 server 是**同步内存调用**，正常情况是微秒级；
/// 5 秒是「它卡死了」的判据，不是性能预算。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// 客户端这一半的传输（server 那一半在独立线程里跑）。
pub struct InProcessTransport {
    to_server: Sender<Value>,
    from_server: Receiver<Value>,
    /// 被跳过的非本 id 消息（server 主动推的通知）。
    ///
    /// ⚠️ 记下来的目的**不是**「以后可能用」，是**能断言**「确实跳过了」——
    /// 静默吞掉会让「按 id 挑」这个语义变得无法验证。
    skipped: Arc<Mutex<Vec<String>>>,
}

impl InProcessTransport {
    /// 起一个 server 线程，返回客户端这一半。
    pub fn spawn(handler: Handler) -> Self {
        let (c2s_tx, c2s_rx) = channel::<Value>();
        let (s2c_tx, s2c_rx) = channel::<Value>();

        thread::spawn(move || {
            for msg in c2s_rx {
                let id = msg.get("id").and_then(Value::as_i64);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                let params = msg.get("params").cloned().unwrap_or(Value::Null);

                // 通知没有 id ⇒ 协议规定不回应
                let Some(id) = id else { continue };

                let resp = match handler(method, &params) {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        // ⚠️ -32601 = Method not found。这里是「内置 server 自己报的错」，
                        //    用这个码不精确但无害 —— 上层只读 message。
                        "error": { "code": -32601, "message": e }
                    }),
                };

                if s2c_tx.send(resp).is_err() {
                    break; // client 那边没了，收摊
                }
            }
        });

        Self {
            to_server: c2s_tx,
            from_server: s2c_rx,
            skipped: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// 被跳过的消息（测试用：断言「确实按 id 挑过」）。
    pub fn skipped(&self) -> Vec<String> {
        self.skipped.lock().unwrap().clone()
    }
}

impl Transport for InProcessTransport {
    fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value, McpError> {
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.to_server
            .send(msg)
            .map_err(|_| McpError::Transport("server 线程没了（channel 断了）".into()))?;

        // ⭐ 按 id 挑 —— 跟 stdio 那条路完全同一个语义
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(McpError::Handshake(format!("等 id={id}（{method}）超时")));
            }

            let v = self
                .from_server
                .recv_timeout(left)
                .map_err(|e| McpError::Transport(format!("等 id={id} 时收不到：{e}")))?;

            if v.get("id").and_then(Value::as_i64) == Some(id) {
                return Ok(v);
            }

            // 别的消息（通知 / 别轮响应）⇒ **不消费，不报错，记下来**继续等
            let m = v
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("(无 method)")
                .to_string();
            self.skipped.lock().unwrap().push(m);
        }
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), McpError> {
        let mut msg = json!({ "jsonrpc": "2.0", "method": method });
        if !params.is_null() {
            msg["params"] = params;
        }
        self.to_server
            .send(msg)
            .map_err(|_| McpError::Transport("server 线程没了（channel 断了）".into()))
    }

    fn describe(&self) -> String {
        "in-process(thread + mpsc)".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo_handler() -> Handler {
        Arc::new(|method: &str, params: &Value| match method {
            // ⚠️ 跟客户端对齐（#315）。这是**测试替身**，但它模拟的是「一个 server
            //    会怎么应答」—— 报一个早三代的版本会让测试数据误导人。
            //    （真验「老 server 能不能连」应该**显式**在测试里写老版本，
            //    而不是让公共 fixture 常年停在老版本上。）
            "initialize" => Ok(json!({ "protocolVersion": "2025-11-25" })),
            "echo" => Ok(params.clone()),
            other => Err(format!("没实现：{other}")),
        })
    }

    /// 最基本的：发一条，收一条。
    #[test]
    fn request_能拿到对应的响应() {
        let mut t = InProcessTransport::spawn(echo_handler());
        let r = t.request(1, "echo", json!({"x": 42})).unwrap();
        assert_eq!(r["result"]["x"], 42);
    }

    /// server 报错要变成 JSON-RPC error，不能变成「连接断了」。
    #[test]
    fn server_报错走_error_字段() {
        let mut t = InProcessTransport::spawn(echo_handler());
        let r = t.request(1, "no_such_method", json!({})).unwrap();
        assert!(r["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("没实现"));
    }

    /// ⭐ 通知不回应，但**不能**把后续请求卡住。
    #[test]
    fn 通知不回响应() {
        let mut t = InProcessTransport::spawn(echo_handler());
        t.notify("notifications/initialized", json!({})).unwrap();
        // 通知发完立刻发请求，必须照常工作
        let r = t.request(1, "echo", json!({"ok": true})).unwrap();
        assert_eq!(r["result"]["ok"], true);
    }

    /// ⭐⭐ 这条守的是「按 id 挑」—— server 主动推了一条通知插在中间，
    /// 响应不能错位。
    ///
    /// 手写一个会**主动推**的 server：收到请求时先推一条通知，再回响应。
    /// （真实场景：`notifications/tools/list_changed`）
    #[test]
    fn server_主动推的通知不会让响应错位() {
        //   这里用 handler 无法「推」，所以在 handler 外面包一层
        let (c2s_tx, c2s_rx) = channel::<Value>();
        let (s2c_tx, s2c_rx) = channel::<Value>();

        thread::spawn(move || {
            for msg in c2s_rx {
                let Some(id) = msg.get("id").and_then(Value::as_i64) else {
                    continue; // 通知不回应
                };
                // ⚠️ 先推一条**通知**（没有 id），再回本请求的响应
                let _ = s2c_tx.send(json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/tools/list_changed"
                }));
                let _ = s2c_tx.send(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "for": id }
                }));
            }
        });

        let mut t = InProcessTransport {
            to_server: c2s_tx,
            from_server: s2c_rx,
            skipped: Arc::new(Mutex::new(Vec::new())),
        };

        let r = t.request(7, "whatever", json!({})).unwrap();
        // 拿到的必须是 id=7 的那条，不是先到的通知
        assert_eq!(r["id"], 7);
        assert_eq!(r["result"]["for"], 7);

        // 而且**真的跳过了一条**（不是恰好顺序对了）
        assert_eq!(
            t.skipped(),
            vec!["notifications/tools/list_changed".to_string()],
            "该记录一条被跳过的通知"
        );
    }

    /// ⭐ 两个 transport 实例是**两个独立的 server**（状态不共享）。
    ///
    /// 这条是 handle 型设计的前提：`transport_for()` 每调一次就新建一份 `State`，
    /// 所以「一个 server 实例 = 一份状态」。
    ///
    /// ---
    /// ⚠️ 顺便记一笔：我本来在这里写的是「drop 之后 server 线程能退出」，
    /// 而且**写错了**——我 clone 了 `Sender` 再 drop 原 transport，
    /// 管道另一端（server 线程的 `Receiver`）还活着，`send` 当然成功。
    ///
    /// 更要紧的是：那根本是在测**标准库的 channel 语义**，
    /// 不是测我这层逻辑。测错了对象，删掉换成这条有信息量的。
    #[test]
    fn 两个_instance_状态独立() {
        let mut a = InProcessTransport::spawn({
            let state = Arc::new(Mutex::new(0i64));
            Arc::new(move |_m: &str, _p: &Value| {
                let mut n = state.lock().unwrap();
                *n += 1;
                Ok(json!({ "n": *n }))
            })
        });
        let mut b = InProcessTransport::spawn({
            let state = Arc::new(Mutex::new(0i64));
            Arc::new(move |_m: &str, _p: &Value| {
                let mut n = state.lock().unwrap();
                *n += 1;
                Ok(json!({ "n": *n }))
            })
        });

        assert_eq!(a.request(1, "x", json!({})).unwrap()["result"]["n"], 1);
        assert_eq!(a.request(2, "x", json!({})).unwrap()["result"]["n"], 2);

        // b 是另一个实例 ⇒ 从 1 开始，不接着 a 的数
        assert_eq!(
            b.request(1, "x", json!({})).unwrap()["result"]["n"],
            1,
            "两个 transport 不该共享状态"
        );
    }
}
