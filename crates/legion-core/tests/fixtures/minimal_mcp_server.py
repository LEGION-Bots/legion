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


def main():
    _startup_marker()

    # ⚠️ **只为测试用**：让「并发 vs 串行」能测出差别（#314 批 1）
    #
    # 不 sleep 的话内置/这个 fixture 都是毫秒级，串行和并发量不出差异，
    # 那种测试就是假绿。给个可配的延迟，串行 2 个 ≈ 2×delay，并发 ≈ delay。
    delay_ms = int(os.environ.get("LEGION_FIXTURE_STARTUP_DELAY_MS", "0"))
    if delay_ms > 0:
        time.sleep(delay_ms / 1000.0)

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
