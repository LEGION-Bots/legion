#!/usr/bin/env python3
"""测试夹具 MCP server（stdio）—— **只为启动 / 过滤 / 生命周期测试**，不是产品代码。

2026-12-19 起替代被删掉的「内置秒表」（`crates/legion-core/src/builtin/stopwatch.rs`）：
**内置 MCP App 设计已废弃**，MCP App 一定是外部装进来的 MCP server，
测试里需要「一个真能起来、有几把工具」的 server 时用这个 stdio 夹具。

| 工具 | 名字 |
|---|---|
| 开始 | `probe_start` |
| 读 | `probe_read` |
| 停 | `probe_stop` |
| 列出 | `probe_list` |

前缀 `probe_` 是刻意选的：过滤测试要验 `*` / `probe_st*` 这类 glob，
名字得成组（`st*` 正好命中 start / stop 两把）。

initialize 里带 `title` / `description`（serverInfo）和顶层 `instructions` ——
`legion_mcp list` 那三个「server 自报的用途」字段靠它们验。

协议：MCP over stdio，一行一个 JSON-RPC。⚠️ 日志一律走 stderr（stdout 是协议流）。
用法： python3 probe_mcp_server.py
"""

import json
import sys

PROTOCOL_VERSION = "2024-11-05"

TOOLS = [
    {
        "name": "probe_start",
        "description": "开始一个探针，返回 probe_id。",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "probe_read",
        "description": "读一个探针。",
        "inputSchema": {
            "type": "object",
            "properties": {"probe_id": {"type": "string"}},
        },
    },
    {
        "name": "probe_stop",
        "description": "停一个探针。",
        "inputSchema": {
            "type": "object",
            "properties": {"probe_id": {"type": "string"}},
        },
    },
    {
        "name": "probe_list",
        "description": "列出所有探针。",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def log(*args):
    print(*args, file=sys.stderr, flush=True)


def _ok(req_id, text):
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "result": {
            "content": [{"type": "text", "text": text}],
            "isError": False,
        },
    }


def handle(req):
    method = req.get("method")
    req_id = req.get("id")

    if req_id is None:
        if method == "notifications/initialized":
            log("[probe] 握手完成")
        return None

    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {
                    "name": "legion-probe",
                    "title": "探针 server",
                    "description": "测试夹具：四个 probe_* 工具，验 MCP 生命周期与工具过滤",
                    "version": "0.1.0",
                },
                "instructions": "这是测试夹具 server；工具名都以 probe_ 开头。",
            },
        }

    if method == "tools/list":
        return {"jsonrpc": "2.0", "id": req_id, "result": {"tools": TOOLS}}

    if method == "resources/list":
        return {"jsonrpc": "2.0", "id": req_id, "result": {"resources": []}}

    if method == "tools/call":
        params = req.get("params") or {}
        name = params.get("name")
        if name in ("probe_start", "probe_read", "probe_stop", "probe_list"):
            return _ok(req_id, f"probe: {name} ok")
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {"code": -32601, "message": f"没有这个工具：{name}"},
        }

    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"没实现这个方法：{method}"},
    }


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except json.JSONDecodeError as e:
            log(f"[probe] 收到坏 JSON：{e}")
            continue
        resp = handle(req)
        if resp is not None:
            sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
