#!/usr/bin/env python3
"""MCP stdio 夹具：**一个工具立刻回，一个工具挂住不吭声**（#812 拆锁用）。

# 为什么单独一个文件

`minimal_mcp_server.py` 的工具清单被好几条测试数着（`echo` / `add` / `secret`），
往里加一个工具会让那些断言跟着漂。这里的判据只有一件事：
**谁被卡住了、谁没被卡住**。

# 它怎么让测试知道「真的卡住了」

⚠️ 「另一个调用很快就回来了」本身不是证据 —— 如果 `hang` 其实没挂住，
测试会**假绿**。所以进到 `hang` 里时先往 `LEGION_FIXTURE_MARK` 追加一行
`hang-entered`，测试等这一行出现才开始计时。**条件是被造出来之后再量的。**

# 环境变量

| 名字 | 干什么 |
|---|---|
| `LEGION_FIXTURE_MARK` | 事件追加到这个文件（启动 / 进 hang / 退出）|
| `LEGION_FIXTURE_HANG_SECS` | `hang` 挂多久，默认 6 |

协议：一行一个 JSON-RPC。⚠️ **stdout 是协议流**，日志一律走 stderr。

用法：
    python3 hang_mcp_server.py
"""

import json
import os
import sys
import time

PROTOCOL_VERSION = "2024-11-05"

TOOLS = [
    {
        "name": "echo",
        "description": "把输入原样返回（快）。",
        "inputSchema": {
            "type": "object",
            "properties": {"text": {"type": "string"}},
        },
    },
    {
        "name": "hang",
        "description": "接了连接但**永远不回包**。专用来验「一个 server 卡住时别人还干不干活」。",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def log(*args):
    print(*args, file=sys.stderr, flush=True)


def mark(what):
    path = os.environ.get("LEGION_FIXTURE_MARK")
    if path:
        # ⚠️ 用追加 + flush：测试要能**实时**看到它，不能等进程退出
        with open(path, "a", encoding="utf-8") as f:
            f.write(what + "\n")


def ok(req_id, text):
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "result": {"content": [{"type": "text", "text": text}]},
    }


def handle(req):
    rid = req.get("id")
    method = req.get("method")
    if rid is None:  # 通知
        return None

    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": rid,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "legion-hang-probe", "version": "0.1.0"},
            },
        }
    if method == "tools/list":
        return {"jsonrpc": "2.0", "id": rid, "result": {"tools": TOOLS}}
    if method == "resources/list":
        return {"jsonrpc": "2.0", "id": rid, "result": {"resources": []}}
    if method == "tools/call":
        params = req.get("params") or {}
        name = params.get("name")
        args = params.get("arguments") or {}
        if name == "hang":
            mark("hang-entered")
            time.sleep(float(os.environ.get("LEGION_FIXTURE_HANG_SECS", "6")))
            mark("hang-leaving")
            return ok(rid, "hang done")
        if name == "echo":
            return ok(rid, "echo: " + str(args.get("text", "")))
        # ⚠️ 不存在的工具必须是 **JSON-RPC error**（= 业务错 Protocol），
        #    不能默默返回空内容 —— 否则「业务错不重试」那条根本没测到。
        return {
            "jsonrpc": "2.0",
            "id": rid,
            "error": {"code": -32602, "message": "没有这个工具：" + str(name)},
        }

    return {
        "jsonrpc": "2.0",
        "id": rid,
        "error": {"code": -32601, "message": "没有这个方法：" + str(method)},
    }


def main():
    mark("start " + str(os.getpid()))
    try:
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                req = json.loads(line)
            except json.JSONDecodeError:
                continue
            resp = handle(req)
            if resp is not None:
                sys.stdout.write(json.dumps(resp) + "\n")
                sys.stdout.flush()
    except BrokenPipeError:
        # ⚠️ 宿主已经判超时放弃、并把我们收了 —— 这是**预期**的收尾方式，
        #    不是夹具出错。不接住它会在 CI 日志里刷一段 Traceback，
        #    而「日志里有 Traceback」会被下一个人读成「测试坏了」（#857）。
        pass
    finally:
        mark("exit " + str(os.getpid()))


if __name__ == "__main__":
    main()
