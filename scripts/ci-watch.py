#!/usr/bin/env python3
"""
**等 CI / 看 PR —— 一个统一的问法，一份判据。**

为什么要有这个（#1128）：每个 agent 都在自己工作区手搓一份等 CI 的脚本，各写各的判据，
且**「还在跑」和「查不到」在各自的实现里长得一样**（于是 token 过期会让人空等一小时）。

## 用法

    # 人读：一张表，说清这个 PR 现在什么情况
    python scripts/ci-watch.py --pr 1202

    # 机读：末行一行确定性结论（给 watchdog 的 matchRegex 锚）
    python scripts/ci-watch.py --pr 1202 --oneshot

    # 循环等：每 20 秒刷一次，到终态就停
    python scripts/ci-watch.py --pr 1202 --watch

    # 只等一个 sha（不关心 PR）—— **还没实现**，见 --help 与 fetch_sha 里的障碍说明
    # python scripts/ci-watch.py --sha e4ad3844007f

    # 指定用谁的凭据（默认按环境变量 → cwd 推 → 不猜）
    python scripts/ci-watch.py --pr 1202 --agent er

## 机读的结论值（`--oneshot` 的末行）

    PR_MERGED       PR 已合并（终态，优先于 CI）
    PR_CLOSED       PR 已关闭未合并（终态）
    CI_PASS         每条 context 都终态且成功
    CI_FAIL         有真红（顺 target_url 到 job，step 里有 failure）
    CI_CANCELED     有 context 被取消 —— **不算红，但也不等于跑通了**
    CI_PENDING      还有 context 没到终态
    CI_NO_CHECKS    **零个 context** —— 不是「全绿」，是压根没检查（paths-ignore 之类）
    CI_UNKNOWN      有红/取消但查不到 job，判不了（不许猜）
    ERR_*           凭据 / 网络 / API 查不到 —— **不许当成「还在跑」**

## 退出码

    0  终态且没有红（PR_MERGED / PR_CLOSED / CI_PASS / CI_CANCELED）
    1  终态但有红（CI_FAIL / CI_UNKNOWN）
    2  查不到（ERR_*）—— watchdog 看到这个应该报警，不是继续等
    3  还没到终态（CI_PENDING）—— 正常，继续等

## 三条判据（都是踩过的）

1. **「查不到」和「还在跑」是两个值。** 混成一个，token 过期会让人空等。
2. **零个 context ≠ 全绿。** `total_count == 0` 时 `state` 也是 `success`（Gitea 的默认），
   直接读聚合 state 会把「压根没检查」读成「通过」。
3. **`Canceled` 的 `status` 字段是 `failure`。** 只有顺 `target_url` 到 job 看 `steps[]`
   才能分出「代码真红」和「被取消」—— 文案（description）会变，step 结论不会。
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

DEFAULT_HOST = "http://tachikoma-homebase.tailb3b369.ts.net"
DEFAULT_OWNER = "tachikoma-big-family"
LEGION_HOME = Path.home() / ".legion"
NEEDED_TOOLS = ("pull_request_read", "actions_run_read")


# ---------------------------------------------------------------- 凭据

class ProbeError(Exception):
    """探针坏了 —— 必须和「有结论」分叉。"""


def _profiles_root() -> Path:
    return LEGION_HOME / "profiles"


def resolve_credential(agent: str | None) -> tuple[str, str, str | None]:
    """返回 (token, 来源描述, agent 名)。

    ⚠️ 绝不自动挑别人的 token：没有显式来源就报错，并列出候选让人选。
       「用谁的凭据」是身份问题，猜错会拿别人的名义干活。
    """
    for key in ("GITEA_ACCESS_TOKEN", "GITEA_TOKEN"):
        v = os.environ.get(key, "").strip()
        if v:
            return v, f"env:{key}", agent

    candidates: list[Path] = []
    name = agent
    if not name:
        # 只有 cwd 明确落在 workspace/<agent>/ 下才推，别的路径不猜
        try:
            parts = Path.cwd().resolve().parts
            if "workspace" in parts:
                idx = parts.index("workspace")
                if idx + 1 < len(parts):
                    name = parts[idx + 1]
        except OSError:
            pass
    if name:
        base = _profiles_root() / name
        for fn in ("secrets/gitea_access_token", "secrets/gitea_token"):
            p = base / fn
            if p.is_file():
                return p.read_text(encoding="utf-8").strip(), f"file:{p}", name
        p = base / "mcp" / "gitea.toml"
        if p.is_file():
            m = re.search(r'GITEA_ACCESS_TOKEN\s*=\s*"([^"]+)"', p.read_text(encoding="utf-8"))
            if m:
                return m.group(1), f"toml:{p}", name

    found = sorted({p.parent.parent.name for p in _profiles_root().glob("*/secrets/gitea_*token") if p.is_file()})
    raise ProbeError(
        "ERR_no_credential: 没找到凭据。"
        f"候选 agent：{', '.join(found) or '(无)'}。"
        "用 --agent <名字> 指定，或设 GITEA_ACCESS_TOKEN。"
        "⚠️ 不自动替你挑 —— 用错人的 token 会以别人的名义操作。"
    )


def resolve_executable(agent_name: str | None) -> Path:
    """gitea-mcp 可执行文件：优先该 agent 自己 mcp 配置里写的那个。"""
    if agent_name:
        cfg = _profiles_root() / agent_name / "mcp" / "gitea.toml"
        if cfg.is_file():
            m = re.search(r'^command\s*=\s*"([^"]+)"', cfg.read_text(encoding="utf-8"), re.M)
            if m:
                p = Path(m.group(1).replace("\\\\", "\\"))
                if p.is_file():
                    return p
    env_exe = os.environ.get("GITEA_MCP_EXE", "").strip()
    if env_exe and Path(env_exe).is_file():
        return Path(env_exe)
    found = shutil.which("gitea-mcp") or shutil.which("gitea-mcp.exe")
    if found:
        return Path(found)
    # 最后兜底：本平台同一台机器上别的 agent 装的那份
    for p in LEGION_HOME.parent.parent.glob("**/gitea-mcp.exe"):
        if p.is_file():
            return p
    raise ProbeError("ERR_no_exe: 找不到 gitea-mcp 可执行文件（用 GITEA_MCP_EXE 指定）")


# ---------------------------------------------------------------- MCP 通道

class GiteaMCP:
    """stdio JSON-RPC 客户端。经 MCP 通道取数，脚本里不拼任何 API URL。"""

    def __init__(self, exe: Path, token: str, host: str):
        env = dict(os.environ, GITEA_HOST=host, GITEA_ACCESS_TOKEN=token)
        self._proc = subprocess.Popen(
            [str(exe), "-t", "stdio"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=env, text=True, encoding="utf-8", errors="replace", bufsize=1,
        )
        self._id = 0
        self._handshake()
        self.tools = self._list_tools()

    def _send(self, obj: dict) -> None:
        assert self._proc.stdin
        self._proc.stdin.write(json.dumps(obj, ensure_ascii=False) + "\n")
        self._proc.stdin.flush()

    def _recv(self, want_id: int) -> dict:
        assert self._proc.stdout
        while True:
            line = self._proc.stdout.readline()
            if not line:
                err = ""
                if self._proc.stderr:
                    err = self._proc.stderr.read()[:600]
                raise ProbeError(f"ERR_mcp_eof: 等 id={want_id} 时通道关了；stderr={err}")
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            if msg.get("id") == want_id:
                return msg

    def _handshake(self) -> None:
        self._send({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                    "params": {"protocolVersion": "2024-11-05", "capabilities": {},
                               "clientInfo": {"name": "ci-watch", "version": "1"}}})
        self._recv(0)
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _list_tools(self) -> list[str]:
        self._id += 1
        self._send({"jsonrpc": "2.0", "id": self._id, "method": "tools/list"})
        msg = self._recv(self._id)
        tools = msg.get("result", {}).get("tools", [])
        names = [t["name"] for t in tools]
        # ⚠️ 零个工具 ≠ 「不需要工具」：这是通道坏了
        if not names:
            raise ProbeError("ERR_tools_empty: tools/list 返回 0 个工具 —— 通道坏了，不是没有工具")
        return names

    def call(self, tool: str, args: dict) -> dict:
        if tool not in self.tools:
            raise ProbeError(f"ERR_no_tool: {tool} 不在工具清单里（有 {len(self.tools)} 个）")
        self._id += 1
        mid = self._id
        self._send({"jsonrpc": "2.0", "id": mid, "method": "tools/call",
                    "params": {"name": tool, "arguments": args}})
        msg = self._recv(mid)
        if "error" in msg:
            raise ProbeError(f"ERR_api: {msg['error'].get('message', '')[:200]}")
        content = msg.get("result", {}).get("content", [])
        if not content:
            raise ProbeError(f"ERR_empty_content: {tool} 返回空 content")
        return json.loads(content[0]["text"])

    def close(self) -> None:
        try:
            if self._proc.stdin:
                self._proc.stdin.close()
            self._proc.wait(timeout=10)
        except Exception:
            self._proc.kill()


def whoami(mcp: GiteaMCP) -> tuple[str, bool]:
    """凭据自检：token 到底是谁、是不是 admin。查不到就报，不许带着烂 token 往下跑。"""
    if "get_me" not in mcp.tools:
        raise ProbeError("ERR_no_me: 工具清单里没有 get_me，无法自检凭据")
    me = mcp.call("get_me", {})
    login = me.get("login")
    if not login:
        raise ProbeError(f"ERR_no_login: get_me 没给 login：{json.dumps(me, ensure_ascii=False)[:200]}")
    return login, bool(me.get("is_admin"))


# ---------------------------------------------------------------- 数据

@dataclass
class Context:
    name: str
    status: str          # success / pending / failure / error / warning / skipped
    description: str
    run_id: int | None = None
    job_id: int | None = None
    verdict: str = ""    # ok / fail / canceled / pending / unknown
    detail: str = ""


@dataclass
class Snapshot:
    kind: str                     # pr / sha
    head: str
    pr_state: str = ""            # open / closed
    pr_merged: bool = False
    title: str = ""
    contexts: list[Context] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)


def _ids_from_target(url: str) -> tuple[int | None, int | None]:
    m = re.search(r"/actions/runs/(\d+)/jobs/(\d+)", url or "")
    if not m:
        return None, None
    return int(m.group(1)), int(m.group(2))


def _contexts_from_statuses(statuses: list[dict]) -> list[Context]:
    out = []
    for s in statuses:
        run_id, job_id = _ids_from_target(s.get("target_url", ""))
        out.append(Context(
            name=s.get("context") or "(无名)",
            # ⚠️ 字段叫 status（不是 state）；两个都认，别读一个就当没有
            status=(s.get("status") or s.get("state") or "").lower(),
            description=s.get("description") or "",
            run_id=run_id, job_id=job_id,
        ))
    return out


def fetch_pr(mcp: GiteaMCP, owner: str, repo: str, number: int) -> Snapshot:
    pr = mcp.call("pull_request_read", {"method": "get", "owner": owner, "repo": repo,
                                        "pull_number": number})
    head = (pr.get("head") or {}).get("sha") or ""
    if not head:
        raise ProbeError(f"ERR_no_head: PR {number} 没有 head.sha：{json.dumps(pr, ensure_ascii=False)[:200]}")
    snap = Snapshot(kind="pr", head=head, pr_state=pr.get("state", ""),
                    pr_merged=bool(pr.get("merged")), title=pr.get("title") or "")
    status = mcp.call("pull_request_read", {"method": "get_status", "owner": owner, "repo": repo,
                                            "pull_number": number})
    statuses = status.get("statuses") or []
    if statuses:
        snap.contexts = _contexts_from_statuses(statuses)
    else:
        snap.notes.append(f"total_count={status.get('total_count')} 聚合state={status.get('state')}")
    return snap


def fetch_sha(mcp: GiteaMCP, owner: str, repo: str, sha: str) -> Snapshot:
    raise ProbeError(
        "ERR_unsupported: sha 维度还没实现。"
        "已知障碍：list_runs 的 head_sha 过滤**不生效**（实测：给一个全 0 的假 sha 也返回同样的 run），"
        "所以要么自己取回来筛（要处理翻页，翻不到会误报「没找到」），要么找另一个端点。"
        "没验过的就不做——给一个会静默读错对象的出口，比没有这个功能更坏。"
    )


# 保留形状提醒：
#   不能依赖 list_runs 的 head_sha 过滤（实测不生效，负对照同一结果）。
#   取回来自己按 head_sha 字段筛，且必须确认筛完至少 1 条，否则报「没找到」而不是「全绿」。


def classify(snap: Snapshot, job_fetcher) -> str:
    """给每条 context 定 verdict，返回总结论。

    job_fetcher(job_id) -> job dict（抛 ProbeError 表示查不到）。
    ⚠️ 做成可注入是为了让判据自己能被测：真实 API 造不出「cancelled 但 0 个 step failure」
       的场景时，用假 job 喂进来，测的是判据而不是网络。
    """
    for c in snap.contexts:
        if c.status == "pending":
            c.verdict, c.detail = "pending", c.description
        elif c.status in ("success", "skipped"):
            c.verdict, c.detail = "ok", c.description
        elif c.status in ("failure", "error", "warning"):
            # ⚠️ failure 不等于真红：Canceled 的 status 也是 failure。
            #    去 job 的 steps 里看有没有真的 failure。
            if c.job_id is None:
                c.verdict, c.detail = "unknown", f"{c.description}｜target_url 里没有 job_id"
                continue
            try:
                job = job_fetcher(c.job_id)
            except ProbeError as e:
                c.verdict, c.detail = "unknown", f"{c.description}｜取 job 失败：{e}"
                continue
            steps = job.get("steps") or []
            bad = [s for s in steps if (s.get("conclusion") or "") == "failure"]
            job_concl = (job.get("conclusion") or "").lower()
            if bad:
                c.verdict = "fail"
                c.detail = f"{c.description}｜真红：step「{bad[0].get('name')}」failure"
            elif job_concl in ("cancelled", "canceled"):
                c.verdict = "canceled"
                c.detail = f"{c.description}｜job 结论 cancelled（不是代码红）"
            elif job_concl == "failure":
                c.verdict = "fail"
                c.detail = f"{c.description}｜job 结论 failure，但没有 step 标 failure"
            else:
                c.verdict = "unknown"
                c.detail = f"{c.description}｜job 结论={job_concl or '?'}，steps={len(steps)} 条，判不了"
        else:
            c.verdict, c.detail = "unknown", f"{c.description}｜未知 status={c.status!r}"

    if snap.pr_merged:
        return "PR_MERGED"
    if snap.pr_state == "closed":
        return "PR_CLOSED"
    if not snap.contexts:
        return "CI_NO_CHECKS"
    verdicts = {c.verdict for c in snap.contexts}
    if "fail" in verdicts:
        return "CI_FAIL"
    if "unknown" in verdicts:
        return "CI_UNKNOWN"
    if "canceled" in verdicts:
        return "CI_CANCELED"
    if "pending" in verdicts:
        return "CI_PENDING"
    return "CI_PASS"


EXIT_OF = {"PR_MERGED": 0, "PR_CLOSED": 0, "CI_PASS": 0, "CI_CANCELED": 0,
           "CI_FAIL": 1, "CI_UNKNOWN": 1, "CI_PENDING": 3,
           # 零 check 永远不会「跑完」——不能让 --watch 空等到 timeout，当探针给不出结论
           "CI_NO_CHECKS": 2}


# ---------------------------------------------------------------- 输出

def render(snap: Snapshot, verdict: str, who: str, cred_src: str) -> None:
    print(f"PR {snap.title or ''}".rstrip())
    print(f"  head     {snap.head}")
    print(f"  PR 状态  {snap.pr_state}{' (merged)' if snap.pr_merged else ''}")
    print(f"  凭据     {who}  ← {cred_src}")
    for n in snap.notes:
        print(f"  注       {n}")
    if not snap.contexts:
        print("  ⚠️ 零个 context —— 这不是「全绿」，是压根没有检查")
    else:
        print(f"  {'context':<52} {'status':<10} 判据")
        for c in snap.contexts:
            print(f"  {c.name[:52]:<52} {c.status:<10} {c.verdict:<8} {c.detail}")
    print(f"  ⇒ {verdict}")


# ---------------------------------------------------------------- 自测

def split_repo_arg(owner: str | None, repo: str) -> tuple[str, str]:
    """把 `--repo owner/repo` 这种最自然的写法接住 —— 团队工具没资格挑用户的输入格式。

    ⚠️ 这条是本工具上线后第一个真 bug：作者自己写成了
       `--repo tachikoma-big-family/legion`，结果拼出
       `tachikoma-big-family/tachikoma-big-family/legion` → ERR_api not found。
       那种「照直觉用一次就死」的工具，人用一次就绕回去自己写脚本了。

    规则（宁可报错，也不静默改写）：
      · repo 里没有 `/`            → 原样；owner 缺省填 DEFAULT_OWNER
      · repo 是 `a/b`              → 拆成 owner=a, repo=b
      · 同时显式给了 --owner 且与 a 不一致 → 报错（不覆盖别人的显式输入）
      · 段数不是 2 / 有空段        → 报错
    """
    if "/" not in repo:
        return (owner or DEFAULT_OWNER), repo
    parts = repo.split("/")
    if len(parts) != 2 or not all(parts):
        raise ProbeError(
            f"ERR_bad_repo: --repo {repo!r} 不是 owner/repo 形状（拆出 {len(parts)} 段）"
        )
    r_owner, r_repo = parts
    if owner is not None and owner != r_owner:
        raise ProbeError(
            f"ERR_conflict: --owner {owner!r} 和 --repo {repo!r} 里的 owner {r_owner!r} 打架；只给一个"
        )
    return r_owner, r_repo


def selftest() -> int:
    """判据自测 —— 不需要网络、不需要凭据。

    ⚠️ 测试全绿不等于测试有效，所以每条用例都同时钉住「该绿的绿」和
       「该别的不能绿」。改坏判据必须能红（验证方法见 PR 正文的变异表）。
    """

    def ctx(name, status, desc="", job_id=1):
        return Context(name=name, status=status, description=desc, job_id=job_id)

    def fetcher(jobs):
        def f(job_id):
            v = jobs.get(job_id)
            if v is None or v == "ERR":
                raise ProbeError("ERR_api: 模拟查不到")
            return v
        return f

    cases = [
        ("6 条全 success", "CI_PASS",
         Snapshot(kind="pr", head="a", pr_state="open",
                  contexts=[ctx(f"c{i}", "success") for i in range(6)]), {}),
        ("零 context（负对照：绝不能判成 PASS）", "CI_NO_CHECKS",
         Snapshot(kind="pr", head="a", pr_state="open", contexts=[]), {}),
        ("failure 且 step 有 failure ⇒ 真红", "CI_FAIL",
         Snapshot(kind="pr", head="a", pr_state="open", contexts=[ctx("ci", "failure")]),
         {1: {"conclusion": "failure", "steps": [{"name": "跑测试", "conclusion": "failure"}]}}),
        ("failure 但 job cancelled、0 个 step failure ⇒ 被取消，不是红", "CI_CANCELED",
         Snapshot(kind="pr", head="a", pr_state="open", contexts=[ctx("ci", "failure")]),
         {1: {"conclusion": "cancelled",
              "steps": [{"name": "取代码", "conclusion": "success"},
                        {"name": "跑测试", "conclusion": "cancelled"}]}}),
        ("failure 但 job 查不到 ⇒ UNKNOWN（不许猜成红，也不许猜成绿）", "CI_UNKNOWN",
         Snapshot(kind="pr", head="a", pr_state="open", contexts=[ctx("ci", "failure")]),
         {1: "ERR"}),
        ("failure 但拿不到 job_id ⇒ UNKNOWN", "CI_UNKNOWN",
         Snapshot(kind="pr", head="a", pr_state="open", contexts=[ctx("ci", "failure", job_id=None)]), {}),
        ("还有 pending", "CI_PENDING",
         Snapshot(kind="pr", head="a", pr_state="open",
                  contexts=[ctx("fmt", "success"), ctx("ci", "pending")]), {}),
        ("真红 + pending ⇒ 报红（别让 pending 盖住红）", "CI_FAIL",
         Snapshot(kind="pr", head="a", pr_state="open",
                  contexts=[ctx("ci", "failure", job_id=1), ctx("fmt", "pending")]),
         {1: {"conclusion": "failure", "steps": [{"name": "x", "conclusion": "failure"}]}}),
        ("PR 已合并 + 有红 ⇒ PR_MERGED（终态优先）", "PR_MERGED",
         Snapshot(kind="pr", head="a", pr_state="closed", pr_merged=True,
                  contexts=[ctx("ci", "failure")]),
         {1: {"conclusion": "failure", "steps": [{"name": "x", "conclusion": "failure"}]}}),
        ("PR 已关闭未合并 ⇒ PR_CLOSED", "PR_CLOSED",
         Snapshot(kind="pr", head="a", pr_state="closed", pr_merged=False,
                  contexts=[ctx("ci", "success")]), {}),
        ("success + skipped ⇒ PASS", "CI_PASS",
         Snapshot(kind="pr", head="a", pr_state="open",
                  contexts=[ctx("ci", "success"), ctx("windows", "skipped")]), {}),
        ("未知 status ⇒ UNKNOWN（不许当绿）", "CI_UNKNOWN",
         Snapshot(kind="pr", head="a", pr_state="open", contexts=[ctx("ci", "wat")]), {}),
    ]

    fails = 0
    for desc, expected, snap, jobs in cases:
        got = classify(snap, fetcher(jobs))
        ok = got == expected
        fails += 0 if ok else 1
        print(f"{'✅' if ok else '❌'} {desc}\n     期望 {expected}  实际 {got}")

    for desc, got, want in [
        ("CI_PENDING 退出码 = 3（继续等，不是错）", EXIT_OF["CI_PENDING"], 3),
        ("CI_NO_CHECKS 退出码 = 2（探针给不出结论，别空等）", EXIT_OF["CI_NO_CHECKS"], 2),
        ("CI_FAIL 退出码 = 1", EXIT_OF["CI_FAIL"], 1),
        ("CI_PASS 退出码 = 0", EXIT_OF["CI_PASS"], 0),
    ]:
        ok = got == want
        fails += 0 if ok else 1
        print(f"{'✅' if ok else '❌'} {desc}（实际 {got}）")

    arg_cases = [
        ("不给 owner、repo 只是名字 ⇒ 填默认 owner", (None, "legion"), (DEFAULT_OWNER, "legion"), None),
        ("repo 写成 owner/repo ⇒ 拆开（团队工具必须吃这个）", (None, "a/b"), ("a", "b"), None),
        ("owner 和 repo 前缀一致 ⇒ 不报错", ("a", "a/b"), ("a", "b"), None),
        ("owner 和 repo 前缀打架 ⇒ 报错，不静默挑一个", ("x", "a/b"), None, "ERR_conflict"),
        ("段数多于 2 ⇒ 报错", (None, "a/b/c"), None, "ERR_bad_repo"),
        ("空段 ⇒ 报错", (None, "a/"), None, "ERR_bad_repo"),
        ("负对照：repo 里带 / 但只有一段内容也不许当合法", (None, "/b"), None, "ERR_bad_repo"),
    ]
    for desc, a_in, want, want_err in arg_cases:
        try:
            got, err = split_repo_arg(*a_in), None
        except ProbeError as e:
            got, err = None, str(e)
        ok = (want_err in (err or "")) if want_err else (err is None and got == want)
        fails += 0 if ok else 1
        print(f"{'✅' if ok else '❌'} {desc}\n     实际 {err or got}")

    total = len(cases) + 4 + len(arg_cases)
    print(f"\n=== {total - fails}/{total} 过 ===")
    return 1 if fails else 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="等 CI / 看 PR —— 统一工具（#1128）")
    src = ap.add_mutually_exclusive_group()
    src.add_argument("--pr", type=int, help="PR 号")
    src.add_argument("--sha", help="commit sha")
    ap.add_argument("--selftest", action="store_true", help="跑判据自测（不需要网络 / 凭据）")
    ap.add_argument("--owner", default=None,
                    help=f"仓库 owner（默认 {DEFAULT_OWNER}；也可以直接写进 --repo）")
    ap.add_argument("--repo", default="legion", help="仓库名，或直接写 owner/repo")
    ap.add_argument("--agent", help="用谁的凭据 / gitea-mcp 配置（默认按环境或 cwd 推）")
    ap.add_argument("--oneshot", action="store_true", help="只打一行结论（给 watchdog 用）")
    ap.add_argument("--watch", action="store_true", help="循环等到终态")
    ap.add_argument("--interval", type=int, default=20, help="--watch 的间隔秒数")
    ap.add_argument("--timeout", type=int, default=3600, help="--watch 的最长等待秒数")
    ap.add_argument("--host", default=os.environ.get("GITEA_HOST", DEFAULT_HOST))
    args = ap.parse_args(argv)

    if args.selftest:
        return selftest()
    if not args.pr and not args.sha:
        ap.error("要么给 --pr / --sha，要么给 --selftest")

    if args.sha:
        print("ERR_unsupported: --sha 还没实现（先做 --pr）—— 不给它一个假装能用的出口")
        return 2

    try:
        owner, repo = split_repo_arg(args.owner, args.repo)
    except ProbeError as e:
        print(str(e))
        return 2

    def once() -> tuple[int, str]:
        token, cred_src, agent_name = resolve_credential(args.agent)
        exe = resolve_executable(agent_name)
        mcp = GiteaMCP(exe, token, args.host)
        try:
            missing = [t for t in NEEDED_TOOLS if t not in mcp.tools]
            if missing:
                raise ProbeError(f"ERR_missing_tools: 缺 {missing}；实有 {len(mcp.tools)} 个")
            who, _is_admin = whoami(mcp)
            snap = fetch_pr(mcp, owner, repo, args.pr)

            def job_fetcher(job_id: int) -> dict:
                return mcp.call("actions_run_read", {"method": "get_job", "owner": owner,
                                                     "repo": repo, "job_id": job_id})

            verdict = classify(snap, job_fetcher)
            if args.oneshot:
                print(verdict)
            else:
                render(snap, verdict, who, cred_src)
            return EXIT_OF.get(verdict, 2), verdict
        finally:
            mcp.close()

    if not args.watch:
        try:
            code, _ = once()
        except ProbeError as e:
            print(str(e))
            return 2
        return code

    start = time.time()
    pinned_sha: str | None = None
    while True:
        try:
            code, verdict = once()
        except ProbeError as e:
            print(f"{time.strftime('%H:%M:%S')} {e}")
            return 2
        if code != 3:
            return code
        if time.time() - start > args.timeout:
            print(f"⏱ 等了 {args.timeout}s 仍未到终态，收手（{verdict}）")
            return 3
        time.sleep(args.interval)


if __name__ == "__main__":
    sys.exit(main())
