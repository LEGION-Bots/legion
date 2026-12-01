#!/usr/bin/env python3
"""从 Gitea release body 里抽 `## 用户可见` 小节，供 latest.json 的 notes 字段使用。

## 为什么必须抽

release body 由 Gitea 自动生成，`## What's Changed` 下每条都是

    * fix(x): ... in [#1298](http://tachikoma-homebase.tailb3b369.ts.net/...)

**含内网 tailscale 地址和 issue 编号。** 整段塞进 latest.json 就是把这些
公开给所有客户端。抽取不是排版需求，是不泄露的前提。

## 规则（约定，改动要和文档同步）

1. 标题行：`##` + 空白 + `用户可见` + 行尾。**精确相等，不做前缀匹配。**
   - `## 用户可见的内部事项` 抽不到 —— 故意的。前缀匹配会把它抽进去，
     而那正是要防的东西。宁可抽空，不可多抽。
   - `### 用户可见` 抽不到（级别固定 `##`）。
   - 前导缩进最多 3 空格；4 空格是 CommonMark 代码块，不算标题。
2. 结束边界：下一个 `#` / `##` 标题，或文末。`###` 是子节，**包含**在内。
3. 围栏代码块（``` / ~~~）里的 `## 用户可见` **不算标题** —— release body 里
   贴代码是常事，误匹配会把代码当 notes 发出去。
4. 内容处理：去掉首尾空行，内部 markdown 原样保留（前端渲染）。
   **不截断** —— 截断是丢数据，折叠是前端的事。
5. CRLF：Gitea 返回的 body 是 CRLF（实测 v0.6.0 是 52 CR / 52 LF）。
   先统一成 LF 再按行比对，否则 `line == "## 用户可见"` 永远不相等。

## 空是合法结果

「标题不存在」和「标题在但内容空」都产出空 notes，退出码仍是 0 —— 由前端
决定空的时候显示什么。但两者在 stderr 上**分开说**：作者以为写了却写错
标题时，CI 日志要说得出「没找到这个小节」。

用法：
    python3 scripts/extract-release-notes.py --self-test
    python3 scripts/extract-release-notes.py --body-file body.md --out notes.md
    python3 scripts/extract-release-notes.py --body-file body.md      # stdout
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from typing import List

HEADING_TEXT = "用户可见"

# `##` + 空白 + 文本 + 行尾；前导 0-3 空格（4 空格 = CommonMark 代码块）
_HEADING_RE = re.compile(r"^ {0,3}(#{1,6})[ \t]+(.*?)[ \t]*$")
# 围栏代码块开关：``` 或 ~~~，允许带 info string
_FENCE_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})")


@dataclass
class ExtractResult:
    notes: str
    found_heading: bool
    reason: str


def extract(body: str) -> ExtractResult:
    """从 release body 抽出 `## 用户可见` 小节内容（不含标题行）。"""
    # 规则 5：CRLF 先归一。Gitea 的 body 实测是 CRLF。
    text = body.replace("\r\n", "\n").replace("\r", "\n")
    lines = text.split("\n")

    fence: str | None = None  # 当前所在的 ``` / ~~~ 围栏
    start: int | None = None  # 标题行的下一行（0-based）
    level = 0                 # 命中标题的级别，用于判断结束边界

    for idx, line in enumerate(lines):
        fm = _FENCE_RE.match(line)
        if fm:
            marker = fm.group(1)
            if fence is None:
                fence = marker
                continue
            # 只有同种字符且长度不短于开启者才闭合
            if marker[0] == fence[0] and len(marker) >= len(fence):
                fence = None
                continue

        if fence is not None:
            continue  # 规则 3：围栏内的 `## 用户可见` 不是标题

        hm = _HEADING_RE.match(line)
        if not hm:
            continue
        hashes, name = hm.group(1), hm.group(2)

        if start is None:
            # 规则 1：精确相等 + 级别固定 `##`
            if hashes == "##" and name == HEADING_TEXT:
                start = idx + 1
                level = len(hashes)
            continue

        # 规则 2：遇到同级或更高级标题即结束；`###` 属于子节，继续收
        if len(hashes) <= level:
            return ExtractResult(
                notes=_trim_blank(lines[start:idx]),
                found_heading=True,
                reason="ok",
            )

    if start is None:
        return ExtractResult(notes="", found_heading=False, reason="no-heading")

    return ExtractResult(
        notes=_trim_blank(lines[start:]),
        found_heading=True,
        reason="ok-to-eof",
    )


def _trim_blank(lines: List[str]) -> str:
    """去掉首尾空行，内部原样保留（规则 4）。"""
    lo, hi = 0, len(lines)
    while lo < hi and not lines[lo].strip():
        lo += 1
    while hi > lo and not lines[hi - 1].strip():
        hi -= 1
    return "\n".join(lines[lo:hi])


# ---------------------------------------------------------------- self-test

# 每个用例：(名字, 输入, 期望 notes, 期望 found_heading)
# ⚠️ 关键是**负样本**：只验「正常情况抽得到」的测试，在规则写错时会全绿。
_CASES = [
    (
        "标准：后面有下一个 ##",
        "前言\n\n## 用户可见\n\n- 修了 A\n- 修了 B\n\n## Contributors\n\n* @x\n",
        "- 修了 A\n- 修了 B",
        True,
    ),
    (
        "标题在文末",
        "## 用户可见\n\n只有这一句\n",
        "只有这一句",
        True,
    ),
    (
        "### 子节包含在内",
        "## 用户可见\n\n开头\n\n### 细节\n\n细节内容\n\n## 下一个\n",
        "开头\n\n### 细节\n\n细节内容",
        True,
    ),
    (
        "CRLF 行尾（Gitea 实际返回的形状）",
        "## 用户可见\r\n\r\n- 一条\r\n\r\n## Contributors\r\n",
        "- 一条",
        True,
    ),
    (
        "前导 2 空格仍算标题",
        "  ## 用户可见\n\n内容\n",
        "内容",
        True,
    ),
    (
        "标题在但内容空 → 空 notes（合法）",
        "## 用户可见\n\n## Contributors\n\n* @x\n",
        "",
        True,
    ),
    # ---- 负样本：这些必须抽不到 ----
    (
        "负：没有标题",
        "## What's Changed\n\n* a\n\n## Contributors\n\n* @x\n",
        "",
        False,
    ),
    (
        "负：前缀匹配（防泄露内部小节）",
        "## 用户可见的内部事项\n\n- 内网地址 http://10.0.0.1\n",
        "",
        False,
    ),
    (
        "负：级别不对（### 不是 ##）",
        "### 用户可见\n\n- 内容\n",
        "",
        False,
    ),
    (
        "负：围栏代码块里的标题不算",
        "```markdown\n## 用户可见\n```\n\n## 另一个\n",
        "",
        False,
    ),
    (
        "负：缩进 4 空格 = 代码块",
        "    ## 用户可见\n\n内容\n",
        "",
        False,
    ),
    (
        "负：大写/带空格不匹配",
        "##  用户可见 更新\n\n- 内容\n",
        "",
        False,
    ),
]


def self_test() -> int:
    failures = 0
    for name, body, want_notes, want_found in _CASES:
        got = extract(body)
        if got.notes != want_notes or got.found_heading != want_found:
            failures += 1
            print(f"❌ {name}", file=sys.stderr)
            print(f"   notes 期望 {want_notes!r} 实际 {got.notes!r}", file=sys.stderr)
            print(f"   found 期望 {want_found} 实际 {got.found_heading}", file=sys.stderr)
        else:
            print(f"✅ {name}")
    total = len(_CASES)
    print(f"\n{total - failures}/{total} 通过")
    if failures:
        print("❌ 抽取规则自证失败", file=sys.stderr)
        return 1
    return 0


def main(argv: List[str]) -> int:
    ap = argparse.ArgumentParser(add_help=True)
    ap.add_argument("--self-test", action="store_true", help="正负样本自证")
    ap.add_argument("--body-file", help="release body 文件（UTF-8）")
    ap.add_argument("--out", help="把 notes 写到这里；省略则打到 stdout")
    args = ap.parse_args(argv)

    if args.self_test:
        return self_test()

    if not args.body_file:
        print("用法：extract-release-notes.py --self-test | --body-file <path> [--out <path>]",
              file=sys.stderr)
        return 2

    with open(args.body_file, "r", encoding="utf-8", newline="") as f:
        body = f.read()

    res = extract(body)

    # 两种「空」分开说 —— 作者以为写了却写错标题时，日志要指得出来
    if not res.found_heading:
        print(f"⚠️ release body 里没有 `## {HEADING_TEXT}` 小节 ⇒ notes 为空",
              file=sys.stderr)
        print(f"   （这是合法结果；要在更新弹窗里显示说明，就加一个小节标题：`## {HEADING_TEXT}`）",
              file=sys.stderr)
    elif not res.notes.strip():
        print(f"⚠️ `## {HEADING_TEXT}` 小节存在但内容为空 ⇒ notes 为空", file=sys.stderr)
    else:
        print(f"✅ 抽到 notes：{len(res.notes)} 字", file=sys.stderr)

    if args.out:
        with open(args.out, "w", encoding="utf-8", newline="\n") as f:
            f.write(res.notes)
    else:
        sys.stdout.write(res.notes)

    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
