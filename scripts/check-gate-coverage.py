#!/usr/bin/env python3
"""闸门体检：**跑过的闸门，真的在测东西吗？**

用法：`cargo test --workspace 2>&1 | tee log` 之后 `python3 check-gate-coverage.py log`

# 为什么需要它（2026-10-26，shi 的仓库查出来的）

shi 的 CI 跑的是 `cargo test --workspace` —— **命令是对的、包含 doc test 的**。
但输出是：

```
Doc-tests ides_core      running 10 tests → 0 passed, 10 ignored
Doc-tests ides_gnm       running  2 tests → 0 passed,  2 ignored
Doc-tests ides_llm_chat  running  3 tests → 0 passed,  3 ignored
```

**15 个 doc test 全部 `ignored`，一个都没跑。**

⇒ **命令全了，但里面是空壳。** 这比「命令少了」深一层：

| 形态 | 特征 |
|---|---|
| a 子集闸门 | 命令少了（`-p X --lib` 不含 doc test） |
| **b 空壳** | **命令全，但被执行的是空的**（全 `ignored`）← 这个 |
| c 报账省范围 | 跑了子集，但说成「全绿」 |

⚠️ **b 最隐蔽**：`cargo test --workspace` **确实包含了** doc test，
你甚至会看到 `Doc-tests ides_core` 那一行 —— **看起来验了，实际 `0 passed`**。

# 判据

**「我跑的命令」和「真正被验证的东西」之间隔着两层：**
**一层是命令的范围，一层是命令内部是不是空的。**

只检查第一层（命令对不对）不够 —— 那正是本脚本存在的原因。

# 它检查什么

1. **总 `passed` 必须 > 0** —— 整个 workspace 一个测试都没跑过 = 闸门形同虚设
2. **`0 passed / N ignored` 的块要报出来** —— 那是空壳（跑了 N 个，一个没验）
3. **`ignored` 总数要显式打印** —— 不是禁止 ignore，是**不许看不见它**

⚠️ 不判「有 ignored 就红」：有些 ignore 是正当的（比如需要外部服务的集成测试）。
   红的是「**一个都没跑**」，不是「有跳过的」。
"""

from __future__ import annotations

import re
import sys

# `test result: ok. 5 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out`
RESULT = re.compile(
    r"test result: \w+\.\s*(\d+)\s+passed;\s*(\d+)\s+failed;\s*(\d+)\s+ignored"
)
# 块头：`Doc-tests legion_core` / `Running tests/foo.rs (target/...)`
DOC_HEAD = re.compile(r"^\s*Doc-tests (\S+)")
BIN_HEAD = re.compile(r"^\s*Running (\S+)")


def main(path: str) -> int:
    lines = open(path, encoding="utf-8", errors="replace").read().splitlines()

    total_passed = total_failed = total_ignored = 0
    shells: list[str] = []  # 0 passed 但 N ignored 的块
    heads: list[str] = []
    cur = "（未知块）"

    for line in lines:
        m = DOC_HEAD.match(line)
        if m:
            cur = f"Doc-tests {m.group(1)}"
            heads.append(cur)
            continue
        m = BIN_HEAD.match(line)
        if m:
            cur = f"tests {m.group(1)}"
            heads.append(cur)
            continue

        m = RESULT.search(line)
        if not m:
            continue
        passed, failed, ignored = (int(g) for g in m.groups())
        total_passed += passed
        total_failed += failed
        total_ignored += ignored

        if passed == 0 and ignored > 0:
            shells.append(f"{cur} → 0 passed / {ignored} ignored")

    print(f"🧪 闸门体检")
    print(f"   块数（跑了几个测试二进制/文档集）: {len(heads)}")
    print(f"   总计: {total_passed} passed / {total_failed} failed / {total_ignored} ignored")

    bad = False

    if total_passed == 0:
        print("\n🚨 整个 workspace **一个测试都没跑过** —— 这个闸门形同虚设。")
        bad = True

    if shells:
        print("\n🚨 空壳闸门（命令跑了，但里面**一个都没验**）：")
        for s in shells:
            print(f"   · {s}")
        print(
            "\n   ⚠️ 这不是「有跳过」的问题，是「跑了个空壳」的问题。\n"
            "   两种修法：\n"
            "     ① 让它能跑（`no_run` + `#` 隐藏上下文 / 补依赖）\n"
            "     ② 承认它不是代码，标 `text`（**别用 `ignore`** —— 那等于永久豁免）"
        )
        bad = True

    if total_ignored > 0 and not shells:
        print(f"\nℹ️  有 {total_ignored} 个被跳过（不是全空，允许 —— 但要看见它们）")

    if bad:
        print("\n🚨 闸门体检没过 —— 你的「全绿」可能只是在跑空气。")
        return 1

    print("\n✅ 闸门体检通过：每一段都真的验到东西了")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "/dev/stdin"))
