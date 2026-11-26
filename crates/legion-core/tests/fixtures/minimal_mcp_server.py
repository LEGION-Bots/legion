#!/usr/bin/env python3
"""最小 MCP server（stdio）—— **只为验接线，不是产品代码**。

# 它验什么

`McpManager` 造出来的 `WorkbenchMount` 现在能到 agent 手里了（`3b1724d`），
但那批测试全用的是**假的 caller**。这个 server 让「真 manager → 真进程 →
真握手 → 真工具调用」这条链第一次跑起来。

# 为什么是这三个工具

| 工具 | 验什么 |
|---|---|
| `echo` | 最基本的：参数原样回来 ⇒ 证明**参数传到了** |
| `add` | 有实际计算的：证明 server 真的**执行了**，不是回个常量 |
| `secret` | ⭐ `visibility: ["app"]` ⇒ 证明 **agent 看不见它** |

第三条最有价值：`is_agent_visible()` 的过滤是 2026-11-02 才补上的
（之前生产代码零调用），现在有真 server 能端到端验它了。

# 协议

MCP over stdio：一行一个 JSON-RPC，响应写到 stdout。
⚠️ **不能往 stdout 打日志** —— 那会污染协议流。日志一律走 stderr。

用法：
    python3 minimal_mcp_server.py
"""

import json
import os
import sys
import time

PROTOCOL_VERSION = "2024-11-05"

# ⭐ 工具清单 —— `_meta.ui.visibility` 是 MCP Apps 的标准位置
TOOLS = [
    {
        "name": "echo",
        "description": "把输入原样返回。用来验证参数真的传到了 server。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "text": {"type": "string", "description": "要回显的文本"},
            },
            "required": ["text"],
        },
    },
    {
        "name": "add",
        "description": "两个整数相加。用来验证 server 真的执行了计算。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "a": {"type": "integer"},
                "b": {"type": "integer"},
            },
            "required": ["a", "b"],
        },
    },
    {
        "name": "secret",
        "description": "只给界面用的工具 —— agent 不该看见它。",
        "inputSchema": {"type": "object", "properties": {}},
        # ⭐ 关键：这个工具**只对 app 可见**，不该出现在 agent 的工具清单里
        "_meta": {"ui": {"visibility": ["app"]}},
    },
]


def log(*args):
    """⚠️ 一律走 stderr —— stdout 是协议流"""
    print(*args, file=sys.stderr, flush=True)


def handle(req):
    """处理一条 JSON-RPC 请求。返回响应 dict（通知则返回 None）。"""
    method = req.get("method")
    req_id = req.get("id")

    # ── 通知：没有 id，不回 ──
    if req_id is None:
        if method == "notifications/initialized":
            log("[minimal] 握手完成")
        return None

    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "legion-minimal-probe", "version": "0.1.0"},
            },
        }

    if method == "tools/list":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"tools": TOOLS},
        }

    if method == "resources/list":
        # 没有 UI 资源（这个 server 不提供界面）
        return {"jsonrpc": "2.0", "id": req_id, "result": {"resources": []}}

    if method == "tools/call":
        # ⚠️ **只为测试用**：让「调用正在飞」这个状态**来得及被观测到**（#858）。
        #
        # `in_flight` 只在调用进行中才非 null，而这个 fixture 的工具全是毫秒级 ——
        # 观测方（`list`）还没来得及看一眼，调用就结束了。那样的测试是**假绿**：
        # 它验的是「没调用时是 null」，而不是「有调用时报出来了」。
        delay_ms = int(os.environ.get("LEGION_FIXTURE_CALL_DELAY_MS", "0"))
        if delay_ms > 0:
            time.sleep(delay_ms / 1000.0)

        params = req.get("params") or {}
        name = params.get("name")
        args = params.get("arguments") or {}

        if name == "echo":
            text = args.get("text", "")
            return _ok(req_id, f"echo: {text}")

        if name == "add":
            a = args.get("a", 0)
            b = args.get("b", 0)
            return _ok(req_id, str(a + b))

        if name == "secret":
            # 这个工具 agent 不该能调到；真调到了说明过滤没生效
            log("[minimal] ⚠️ 有人调了 app-only 工具 secret")
            return _ok(req_id, "这是 app-only 工具，agent 不该看到")

        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {"code": -32601, "message": f"没有这个工具：{name}"},
        }

    # 未知方法
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"没实现这个方法：{method}"},
    }


def _ok(req_id, text):
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "result": {
            "content": [{"type": "text", "text": text}],
            "isError": False,
        },
    }


def _startup_marker():
    """记一次启动 + 让「重启也救不活」可复现（#314 批 2 保活测试用）。

    - `LEGION_FIXTURE_START_LOG`：每启动一次追加一行（写自己的 pid）。
      测试据此数「它被起了几次」—— 这是**重启次数的唯一可信证据**；
      光看状态变没变分不清「没重启」和「重启成功又回到原样」。
    - `LEGION_FIXTURE_MAX_STARTS`：允许启动几次。超了就**立刻退出**，
      用来模拟「重启也救不活」——握手会失败，manager 应当落 Failed。

    ⚠️ 必须在 `main()` 最前面调：晚于握手就没意义了（那时已经算连上）。
    """
    path = os.environ.get("LEGION_FIXTURE_START_LOG")
    if not path:
        return
    n = 0
    if os.path.exists(path):
        with open(path) as f:
            n = sum(1 for _ in f)
    max_starts = int(os.environ.get("LEGION_FIXTURE_MAX_STARTS", "0"))
    if max_starts and n >= max_starts:
        log(f"[minimal] 已经起过 {n} 次（上限 {max_starts}），这次直接退出")
        sys.exit(1)
    with open(path, "a") as f:
        f.write(f"{os.getpid()}\n")


def _join_gate():
    """⭐ 把「并发 vs 串行」变成**事件**判据，而不是耗时判据（#1001）。

    ## 为什么不再用 sleep 造速差

    以前（#314 批 1）是给每个 server 加 `LEGION_FIXTURE_STARTUP_DELAY_MS`，
    再断言「两个各 400ms 的 server 总耗时 < 650ms」。那个判据在满载下**失效**：
    实测并发 579–1091ms、串行 886–920ms，**区间互相穿过**（满载并发的最慢值
    比空载串行的最快值还大），任何阈值都会在两头出错。详见 #1001。

    ## 这个门闩怎么区分

    每个进程启动后先往 `LEGION_FIXTURE_JOIN_DIR` 写一个以 pid 命名的 marker，
    然后**轮询等目录里 marker 数 >= `LEGION_FIXTURE_JOIN_WAIT`** 才继续握手。

    - **并发**：N 个进程几乎同时起，各自写 marker，各看到 N 个 ⇒ 都过关。
    - **串行**：第一个起了就等人，第二个永远起不来（`start_all` 还没返回）
      ⇒ 第一个等满超时后 `exit(1)` ⇒ 连接失败。

    区分的是「**另一个进程存不存在**」这个**事件**（有/无），不是「快不快」这个
    **度量** —— 负载推不动一个事件的有无。

    ⚠️ 已知的一个假通过点：串行时第一个进程的 marker 会留在目录里，第二个起来
    时数到 2 个就「立刻过关」。判据不受影响（串行下 `started.len() == 1`，照样
    红），但**退化时这条测试会慢一个超时**。别把它读成「门闩没生效」。

    三个 env 都不设 = 行为与以前完全一致（这个 fixture 被 6 个测试文件引用）。

    ## 超时值为什么是 5 秒

    两头都要卡住：
    - **下界**：得让满载下两个 python 进程都能起来并写 marker（实测满载
      CPU 96%、两个进程都在 1s 内写完）；
    - **上界**：必须**小于** manager 侧的握手预算 `CONNECT_TIMEOUT_SECS = 30`
      （`mcp/manager.rs`）。否则串行时会先撞 manager 的 30s 超时，红的那条
      变成「connect 超时」而不是「门闩没等到第二个进程」—— 那又是另一条断言了。
    5s 在中间，而且串行退化时也只多花 5s，不是 30s。

    ## 为什么「通过」那行也要打 timeout_ms

    因为**调大超时的动机就是让它变绿**：如果只有超时行带这个值，那么
    「把它调到 15s 之后终于过了」这件事在日志里**一个字都不留**——绿的那条
    路径正是最需要留下痕迹的地方。

    抽成一般判据：**「自动留痕」要成立，必须让被改动的参数出现在成功路径的
    日志里。只在失败路径打，等于「出事才说」—— 而调参的目的就是不让它出事。**

    所以两边都带：通过行带「等待上限 N ms」，超时行带「Nms 内只看到几个」。
    读日志的人不用去翻 yaml 就知道这一轮用的是哪个值。

    ## 同一条判据指着本文件另外两个 knob —— **都还没修**

    缺口写在这里而不是只留在对话里：三个月后只剩代码。两格都是**实测过**的
    （同一断言谓词对「改值前 / 改值后」两次运行的 stderr 求值，不是读代码推的）：

    - `LEGION_FIXTURE_CALL_DELAY_MS`（L116）：**两条路都不打日志**，只沉默
      `sleep`。实测 `=0` 与 `=200` 的 stderr **逐字相同**，而三次 `tools/call`
      的耗时差了 602ms —— 参数确实生效，只是不留痕。⇒ 谁把它从 200 改回 0，
      #858 那条防假绿的测试会悄悄退回假绿，日志两头都不响。
    - `LEGION_FIXTURE_MAX_STARTS`（L181）：只在**撞上限**那头说话
      （`已经起过 N 次（上限 M），这次直接退出`）。成功那头静默：实测 `上限 3`
      与 `上限 1` 的首次启动 stderr **逐字相同**，都没有「上限」二字。
      ⇒ 把上限从 1 调到 3 让 keepalive 变绿，绿的那一刻日志里没有「上限 3」。

    修法一样（成功路径也把值打出来），但那是独立一条，别塞进日志留痕那个改动里。
    """
    d = os.environ.get("LEGION_FIXTURE_JOIN_DIR")
    if not d:
        return
    wait_for = int(os.environ.get("LEGION_FIXTURE_JOIN_WAIT", "2"))
    timeout_ms = int(os.environ.get("LEGION_FIXTURE_JOIN_TIMEOUT_MS", "5000"))

    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, f"{os.getpid()}.marker"), "w") as f:
        f.write(f"{os.getpid()}\n")

    seen = 0
    deadline = time.monotonic() + timeout_ms / 1000.0
    while True:
        seen = sum(1 for x in os.listdir(d) if x.endswith(".marker"))
        if seen >= wait_for:
            log(
                f"[minimal] 门闩通过：目录里有 {seen} 个进程"
                f"（要 {wait_for} 个，等待上限 {timeout_ms}ms）"
            )
            return
        if time.monotonic() >= deadline:
            break
        time.sleep(0.01)

    log(
        f"[minimal] ⚠️ 门闩超时：{timeout_ms}ms 内只看到 {seen} 个进程"
        f"（要 {wait_for} 个）⇒ 这些 server 不是并发起来的，退出"
    )
    sys.exit(1)


def _env_overrides():
    """把这一轮**被显式设过**的 `LEGION_FIXTURE_*` 键打成一行。

    ⚠️ 别改成硬编码 dump（`f"TIMEOUT={timeout_ms} MAX={max_starts}"`）：
    那是把默认值抄了第二份。哪天有人改了读取点的默认值、忘了改这行，
    日志就开始说假话 —— **没日志你会去查，日志说错你就信了**。

    这里从 `os.environ` 现读，默认值一次都不复制：
    · 缺席 = 全默认 ⇒ 这一行本身就是「这轮有没有人调过」的答案
    · 以后加第 7 个键自动覆盖，不用回来改
    · 排序是为了两次运行能逐行 diff（Windows 上 os.environ 的顺序不稳定）
    """
    pre = "LEGION_FIXTURE_"
    pairs = [f"{k[len(pre):]}={os.environ[k]}" for k in sorted(os.environ) if k.startswith(pre)]
    return "，".join(pairs) or "无（全默认）"


def main():
    # ⭐ 最早打，连超时退出那条路径也留得下痕（门闩/启动标记都在后面）。
    log(f"[minimal] env 覆盖：{_env_overrides()}")
    _startup_marker()
    _join_gate()

    log("[minimal] 起来了，等握手")
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except json.JSONDecodeError as e:
            log(f"[minimal] 收到坏 JSON：{e}")
            continue

        resp = handle(req)
        if resp is not None:
            # ⚠️ 一行一个 JSON，立刻 flush
            sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
            sys.stdout.flush()

    log("[minimal] stdin 关了，退出")


if __name__ == "__main__":
    main()
