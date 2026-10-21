# 跨 webview 通道实测：BroadcastChannel vs Tauri event 转发

> 采集：2026-10-21 · 采集人：阿呆 · 平台：macOS（MacBook Pro，本机开发态）
> **一句话结论：同源的多个 `WebviewWindow` 之间，`BroadcastChannel` 可用，且比 Rust 转发快 2×（延迟）~ 7×（吞吐）；payload 撑到 20 KB 时 Rust 转发直接崩掉（100 条全丢），BroadcastChannel 纹丝不动（0.23 ms/条）。**
>
> ⚠️ **性质说明**：本目录常规放「外部世界说的话」，但**这一份是我们自己的实测**。
> 放这里是因为它是**可复现的测量事实**，不是纪律、不是决策。**判据不在这里**。

---

## 1. 为什么测这个

起因是一个产品问题：**工作台侧栏能不能脱离成独立子窗口、丢到第二块屏上**（双屏工作）。

现有链路（`lib/workbench/host.ts`）：

```
View（工作台，跑在 iframe 里）
   ↕ ② postMessage（JSON-RPC）      ← 同 webview 内的父 ↔ 子 frame
Host（主窗口前端，Svelte）
   ↕ ③ MCP（JSON-RPC over HTTP）
MCP Server
```

关键前提：**Host 在前端（Svelte），不在 Rust 里**。

如果 View 搬到独立子窗口，主窗口与子窗口是**两个独立的 webview 实例**，`window.parent` / 同源 frame 树那套直连就不成立了。

Tauri 源码层面确认：**没有提供 webview 间直连的 API**。所以问题变成——

> 过 Rust 转发到底有多贵？有没有别的路？

---

## 2. 根因：`emit` 的底层是 `eval` 一段**新生成的 JS 源码**

不是队列，不是序列化。是**每次都要引擎解析编译一段新源码**。

`tauri-2.12.3/src/webview/mod.rs:2230`：

```rust
pub(crate) fn emit_js(&self, emit_args: &EmitArgs, ids: &[u32]) -> crate::Result<()> {
  self.eval(crate::event::emit_js_script(...))?;   // ← 就是 eval
}
```

`event/mod.rs:194` 附近拼出来的脚本形状：

```js
(function () { const fn = window['xxx']; fn && fn({event: 'xxx', payload: <JSON字面量>}, <ids>) })()
```

一条消息的完整路径：

| 步 | 干什么 | 成本 |
|---|---|---|
| 1 | Rust 侧 `serde_json` 序列化 payload | 小 |
| 2 | **格式化成一段 JS 源码字符串** | 字符串分配/拼接 |
| 3 | 投递到 webview 平台层（macOS `evaluateJavaScript`，**必须主线程**） | 跨线程 |
| 4 | **JS 引擎解析 + 编译这段新源码**，然后执行 | ⭐ **主要成本** |
| 5 | 执行到 listener → 前端处理 | 小 |

**第 4 步是根因。** 每次 emit 都是全新字符串，引擎的 code cache 命不中，每次重新解析编译。

对比 iframe 的 `postMessage`：那是 **structured clone**（引擎内部直接复制对象图），**不生成源码、不编译**。

**队列是延迟放大器，不是根因**：macOS 上 `evaluateJavaScript` 要求主线程，主线程 layout/paint 时消息排队。但即使不排队，编译成本仍在。

> ⚠️ 顺带纠正一个容易说错的点：payload 是**直接当 JS 字面量拼进去**的，前端**不需要再 `JSON.parse`**。
> 所以不是「两次序列化」，是「一次序列化 + 一次源码编译」。

---

## 3. 实测方法（可复现）

### 3.1 环境搭建

一个最小 demo，**不动现有业务代码**。四处改动：

| 文件 | 改动 |
|---|---|
| `src-tauri/tauri.conf.json` | `withGlobalTauri: true`；起两个窗口，label = `main` / `diag-child`，各自加载 `broadcast-test.html?role=host` / `?role=child` |
| `src-tauri/src/main.rs` | 加一个临时命令 `diag_report`，把前端算好的 JSON 落到 `/tmp`（好让 agent 读到） |
| `src-tauri/capabilities/default.json` | `"windows": ["main", "diag-child"]` |
| `public/broadcast-test.html` | 测试页（见 §3.3） |

### 3.2 测两条通道 × 三种模式

| 通道 | 机制 | Rust 参与 |
|---|---|---|
| **A. BroadcastChannel** | 浏览器原生，同源 browsing context 共享 | ❌ 零 |
| **B. Tauri event**（`emit` / `listen`） | 过 Rust，内部是 eval 一段新 JS 源码 | ✅ 全量 |

| 模式 | 测什么 |
|---|---|
| **串行** | 发一条 → 等回来 → 再发下一条。测**纯延迟** |
| **突发** | 一口气发 N 条不等回。测**吞吐 / 队列堆积** |
| **payload 阶梯** | 0 B / 2 KB / 20 KB × 突发 100 条。测**大 payload 会不会塌** |

### 3.3 测试页核心逻辑（重建时照抄）

```js
const bc = new BroadcastChannel('legion-diag');
const T = window.__TAURI__;   // 需要 withGlobalTauri: true

// ── child：收到 ping 就回 pong
bc.onmessage = (e) => childHandlePing(e.data, (m) => bc.postMessage(m));
tauriListen('diag-ping', (e) => childHandlePing(e.payload, (m) => tauriEmit('diag-pong', m)));

// ── host：串行
async function serial(via, n) {
  const rtts = [];
  for (let i = 0; i < n; i++) {
    const got = await new Promise((resolve) => {
      const t0 = Date.now();
      collector = { via, push: (m) => { collector = null; resolve(m); } };
      if (via === 'broadcast') bc.postMessage({ kind:'ping', seq:i, t0 });
      else tauriEmit('diag-ping', { kind:'ping', seq:i, t0 });
      setTimeout(() => resolve(null), 3000);
    });
    if (got) rtts.push(Date.now() - got.t0);
    await sleep(2);   // 让出事件循环，别把队列憋死
  }
  return stats(rtts);
}

// ── host：突发（pad 用来撑大 payload）
async function burst(via, n, pad = '') {
  const got = [];
  collector = { via, push: (m) => got.push(m) };
  const t0 = Date.now();
  for (let i = 0; i < n; i++) {
    if (via === 'broadcast') bc.postMessage({ kind:'ping', seq:i, t0, pad });
    else tauriEmit('diag-ping', { kind:'ping', seq:i, t0, pad });
  }
  const deadline = Date.now() + 8000;
  while (got.length < n && Date.now() < deadline) await sleep(20);
  return { sent: n, recv: got.length, lost: n - got.length, totalMs: Date.now() - t0 };
}
```

### 3.4 ⚠️ 三个坑（都踩过了，重建时别再踩）

| # | 坑 | 现象 | 解法 |
|---|---|---|---|
| **1** | **新窗口默认零权限** | 调用 Tauri 任何 API 都**静默失败**，日志里**一条错都没有** | `capabilities/default.json` 的 `windows` 数组里加上新窗口 label。**这是最阴的一条** |
| **2** | **就绪信号只发一次会丢** | child 先启动、host 后 listen，ready 消息撞空 | ready **每 300ms 重发**，直到 host 说 `start`。（事件/BC 都不缓存，错过就是错过） |
| **3** | **`listen` 是异步的** | 不等它建好就 `emit`，消息静默丢掉 | `await Promise.all(listens)` 之后再开始发 |

---

## 4. 数据

### 4.1 小 payload（几个数字）· N = 200

| 场景 | BroadcastChannel | Rust 转发 | 倍数 |
|---|---|---|---|
| 串行 RTT p50 | **1 ms** | 2 ms | 2× |
| 串行 RTT p95 | **1 ms** | 2 ms | 2× |
| 串行单向 p50 | 0 ms | 1 ms | — |
| 突发 200 条 · 每条 | **0.11 ms** | 0.78 ms | 7.1× |
| 突发 200 条 · 总耗时 | **21 ms** | 155 ms | 7.4× |
| 丢包 | 0 / 200 | 0 / 200 | — |

### 4.2 payload 阶梯 · 突发 100 条

| payload | BroadcastChannel | Rust 转发 | 每条倍数 | 丢包（BC / Rust） |
|---|---|---|---|---|
| 0 B | 0.21 ms/条（21 ms） | 0.76 ms/条（76 ms） | 3.6× | 0 / 0 |
| 2 KB | 0.22 ms/条（22 ms） | 0.84 ms/条（84 ms） | 3.8× | 0 / 0 |
| **20 KB** | **0.23 ms/条（23 ms）** | **8 秒超时，100 条全丢** | — | 0 / **100** |

> ⚠️ 20 KB 那格的「8028 ms/条」是**超时值除以 1** 出来的，**不是真实单条耗时**——真实情况是整批没回来。
> 判据只能看 `lost: 100` / `totalMs: 8028`（= 打满 8 秒等待窗口）。

### 4.3 怎么读这组数

- **小 payload 的 2~7 倍差距，绝对值太小**（1 ms vs 2 ms），产品上基本无感。
- **真正的分水岭在 payload 变大**：Rust 通道在 20 KB 时**不是变慢，是崩了**。2 MB 字符全部要拼成 JS 源码交给引擎编译，主线程被压死。
- BroadcastChannel 从 0.21 涨到 0.23 ms —— **几乎不变**。structured clone 的成本跟源码编译完全不是一个量级。

这组数据正好印证了 §2 从源码读出的根因。**机制解释和数据对上了。**

---

## 5. 限制：这次**没测**的东西

**这一节比数据本身更重要。别把结论用超范围。**

| # | 没测/没覆盖 | 为什么关键 |
|---|---|---|
| 1 | **iframe 是跨源的** | 真实工作台跑在 iframe 里，`sandboxProxyUrl()` 会换主机名 ⇒ **iframe 不能直接跟主窗口用 BC**，必须经子窗口壳转发。壳 ↔ 主窗口同源（这一层才是测到的）；壳 ↔ iframe 是同 frame 树内 postMessage（本来就快，但**未测**） |
| 2 | **只有 macOS** | WKWebView。Windows（WebView2/Chromium）的 BC 行为**未验证** |
| 3 | **只有开发态**（`http://localhost:1420`） | 生产态是 `tauri://localhost`，同源判定**可能不同** |
| 4 | **1 ms 分辨率** | 用的是 `Date.now()`。BC 的 p50 出现 0/1 ms，**已触底**。要更高精度得换 `performance.now()` |
| 5 | **只测了双窗，没测多窗** | 3 个以上窗口的广播扇出**未测** |
| 6 | **没测真实工作台负载** | 测的是 ping/pong，不是 MCP Apps 的握手 + tool call 往返 + 高频 `ui/update-model-context` |

---

## 6. 未决项（这些是**判断**，不在这里下）

> 按本目录规矩，判断该去 `design.md`。以下只列**待定问题**，不写建议。

1. 双屏子窗口这个功能**做不做** —— 取决于「右栏太窄」还是「要丢第二块屏」，后者才需要它。
2. 如果做：Host 逻辑留主窗口、子窗口只当渲染壳 ⇒ 通信过 BC。**这个形状是否成立**，取决于 §5-1（跨源 iframe 那一层没测）。
3. 子窗口带来的非通信成本还没盘：窗口↔会话绑定（关会话要不要关窗口）、位置大小记忆、多显示器、焦点、沙箱跨源机制保真。

---

## 7. 可拆卸清单（本次实测留下的东西）

已全部还原，仓库无残留：

| 项 | 状态 |
|---|---|
| `public/broadcast-test.html` | 已删 |
| `src-tauri/src/main.rs` 的 `diag_report` 命令 + 注册 | 已移除 |
| `src-tauri/capabilities/default.json` 的 `diag-child` | 已还原为 `["main"]` |
| `src-tauri/tauri.conf.json`（`withGlobalTauri` + 双窗口） | 已从 `/tmp/tauri.conf.json.bak` 还原 |

验证：`git diff crates/legion-webui/` 为空。
