#!/usr/bin/env python3
"""
**看一个 PR 的真实状态，输出机器可读的一行结论。**

## 为什么要有这个脚本（不是直接用 curl + 内联 python）

同一个坑踩了三次：把「curl + 嵌套引号的 python -c」塞进 watchdog 的 `command` 里，
轮到它执行时**输出不对**（一直报 PR_OPEN），而手动跑同一条命令却完全正常。

⚠️ 根因：那条命令里有 **三层引号嵌套**（shell 的 `"..."`、python 的 `'...'`、
JSON 里的 `\\"..."`）。在 watchdog 的包装执行下，任何一层被改写，
python 那块就会退化成一个永远输出 `PR_OPEN` 的空壳 —— **静默错误**。

⇒ 判据：**watchdog 的 command 只允许「调一个脚本」，不允许内联多行代码。**

## 用法

    scripts/check-pr-state.py <owner> <repo> <pr_number>

输出（单行，供 matchRegex 锚定）：

    DONE_MERGED      PR 已合并        ← 等到了
    DONE_CLOSED      PR 已关闭未合并   ← 等到了（被人否了也是终态）
    PR_OPEN          PR 还开着        ← 继续等
    ERR_<原因>       查不到           ← ⚠️ 不当成「还要等」，让人看见

⚠️ 判据：**「查不到」和「还开着」是两件事**。
混成一个值的话，token 过期 / 网络挂了会让 watchdog 空转到超时，
而人以为「只是还没合」。这就是这个脚本存在的主要理由。
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

GITEA_BASE = "http://tachikoma-homebase.tailb3b369.ts.net/api/v1"
TOKEN_FILE = Path.home() / ".legion" / "mcp" / "gitea.toml"


def token() -> str:
    """从 MCP 配置里抠出 token —— 单一事实源，不另存一份。"""
    try:
        text = TOKEN_FILE.read_text()
    except OSError as e:
        raise SystemExit(f"ERR_no_token_file: {e}")
    m = re.search(r'GITEA_ACCESS_TOKEN\s*=\s*"([^"]+)"', text)
    if not m:
        raise SystemExit("ERR_token_not_found")
    return m.group(1)


def main() -> None:
    if len(sys.argv) != 4:
        raise SystemExit("用法: scripts/check-pr-state.py <owner> <repo> <pr_number>")
    owner, repo, num = sys.argv[1], sys.argv[2], sys.argv[3]

    url = f"{GITEA_BASE}/repos/{owner}/{repo}/pulls/{num}"
    # ⚠️ 走 subprocess 而不是 urllib：跟仓库里其他脚本保持一致，
    #    且能复用 curl 的重试/超时行为
    proc = subprocess.run(
        ["curl", "-sS", "--max-time", "20", "-H", f"Authorization: token {token()}", url],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise SystemExit(f"ERR_curl: {proc.stderr.strip()[:80]}")

    try:
        d = json.loads(proc.stdout)
    except json.JSONDecodeError:
        raise SystemExit(f"ERR_bad_json: {proc.stdout[:80]}")

    # ⚠️ Gitea 出错时返回 {"message": "..."}，不是 pull 对象
    if "message" in d and "state" not in d:
        raise SystemExit(f"ERR_api: {d['message'][:80]}")

    if d.get("merged"):
        print("DONE_MERGED")
    elif d.get("state") == "closed":
        print("DONE_CLOSED")
    elif d.get("state") == "open":
        print("PR_OPEN")
    else:
        raise SystemExit(f"ERR_unknown_state: {d.get('state')}")


if __name__ == "__main__":
    main()
