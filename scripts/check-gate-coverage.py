#!/usr/bin/env python3
"""闸门体检：**跑过的闸门，真的在测东西吗？**

用法：`cargo test --workspace 2>&1 | tee log` 之后 `python3 check-gate-coverage.py log`
自证：`python3 scripts/check-gate-coverage.py --self-test`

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

## 2026-12-14：区分「正当的全-ignore」和「空壳」

原判据 `passed==0 and ignored>0` 把**整块全 ignore** 一律判空壳，
但真机集成测试（要真 Chrome / 真网络 / 真扣费）就是整块全 ignore，
每个 `#[ignore = "理由"]` 都带理由 —— 脚本立意承认「有些 ignore 正当」，
判据却跟立意矛盾。

⇒ 新判据：日志里 `0 passed / N ignored` 的 integration-test 块，
   **回到源码看那一块的所有 `#[ignore]`**：

| 情形 | 判 |
|---|---|
| 找到唯一源码，且每个 `#[ignore]` 都带理由（`#[ignore = "为什么"]`） | ℹ️ 正当跳过，不红 |
| 找到源码，但有裸 `#[ignore]` / 源码里找不到对应属性 | 🚨 空壳，红 |
| 找不到唯一源码（日志块名映射不回去） | 🚨 保守判空壳，红 |

⚠️ 为什么不硬编码白名单：白名单是「这 N 个测试名字永远不算空壳」，
   未来谁把其中一个改成裸 `#[ignore]` 也照样放过 —— 判据会失效。
   看「理由有没有显式写出来」不点名，既能放行真机测试，又咬得住偷懒的裸 ignore。

⚠️ doc-test 块映射不回具体源码，仍是保守判空壳 —— 所以示意代码要标
   ` ```text `（`no_run` 会编译运行，示意代码往往编译不过），别标 `ignore`。

## 2026-12-18：#1611 路径分隔符（Windows 假红）

Windows 上 cargo 打的是 `Running tests\\mcp_real_long_call.rs`（**反斜杠**），
而 `token.startswith("tests/")` 只认正斜杠 ⇒ `cur_src = None` ⇒ 保守判空壳。
真机实测：同一份日志，`tests\\` 归一成 `tests/` 后 0 bad / 5 justified（都带理由）。

⇒ `normalize_test_path` 把块头 token 的 `\\` 一律改成 `/` 再判（Linux 不变）。
自证里加了「同一个块、正斜杠与反斜杠两条日志 ⇒ 结论相同」，
并且反斜杠版不是恒不红（带理由 → justified，裸 ignore / 找不到源码 仍 → bad）。
"""

from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path

# `test result: ok. 5 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out`
RESULT = re.compile(
    r"test result: \w+\.\s*(\d+)\s+passed;\s*(\d+)\s+failed;\s*(\d+)\s+ignored"
)
# 块头：`Doc-tests legion_core` / `Running tests/foo.rs (target/...)`
DOC_HEAD = re.compile(r"^\s*Doc-tests (\S+)")
BIN_HEAD = re.compile(r"^\s*Running (\S+)")

REPO_ROOT = Path(__file__).resolve().parent.parent


def normalize_test_path(token: str) -> str:
    """cargo 打的 integration-test 块路径 → 一律正斜杠（#1611）。

    Windows 上 cargo 打的是 `Running tests\\mcp_real_long_call.rs`（反斜杠），
    而 `tests/` 前缀判断只认正斜杠 ⇒ 判不到源码 ⇒ 保守红 5 条（假红）。
    Linux 是正斜杠，过这一道不变。
    """
    return token.replace("\\", "/")


def find_test_source(rel: str, root: Path) -> Path | None:
    """日志里的 `tests/xxx.rs` → 全仓唯一的同名源码；找不到或不唯一 → None（保守红）。"""
    name = Path(rel).name
    hits = [
        p for p in root.rglob(name)
        if p.is_file() and "target" not in p.parts and ".git" not in p.parts
    ]
    return hits[0] if len(hits) == 1 else None


def ignore_verdict(rel: str, root: Path) -> str:
    """这个全-ignore 的 integration-test 块是正当跳过还是空壳？

    justified: 找到唯一源码，且每个 #[ignore] 都带理由 → 有意跳过（真机测试）
    bare     : 找到源码，但有裸 #[ignore] / 源码里找不到 ignore 属性 → 空壳嫌疑
    missing  : 找不到唯一源码 → 无法证明正当，保守红
    """
    src = find_test_source(rel, root)
    if src is None:
        return "missing"
    text = src.read_text(encoding="utf-8", errors="replace")
    # 只看代码，不看 //! / /// 文档注释里提到的 #[ignore] 字样
    code = "\n".join(
        line for line in text.splitlines()
        if not line.lstrip().startswith("//!") and not line.lstrip().startswith("///")
    )
    attrs = re.findall(r"#\[ignore[^\]]*\]", code)
    if not attrs:
        return "bare"  # 日志说有 ignored，源码却没有 ignore 属性 → 对不上
    for attr in attrs:
        # `#[ignore = "理由"]` / `#[ignore(reason = "理由")]` / raw string 都算带理由
        if "=" not in attr or '"' not in attr:
            return "bare"
    return "justified"


def analyze(lines: list[str], root: Path | None = None) -> dict:
    root = root or REPO_ROOT
    total_passed = total_failed = total_ignored = 0
    shells_bad: list[str] = []
    shells_justified: list[str] = []
    heads: list[str] = []
    cur = "（未知块）"
    cur_src: str | None = None

    for line in lines:
        m = DOC_HEAD.match(line)
        if m:
            cur = f"Doc-tests {m.group(1)}"
            cur_src = None
            heads.append(cur)
            continue
        m = BIN_HEAD.match(line)
        if m:
            token = normalize_test_path(m.group(1))
            cur = f"tests {token}"
            cur_src = (
                token
                if token.startswith("tests/") and token.endswith(".rs")
                else None
            )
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
            verdict = ignore_verdict(cur_src, root) if cur_src else "missing"
            label = f"{cur} → 0 passed / {ignored} ignored"
            if verdict == "justified":
                shells_justified.append(label)
            else:
                why = (
                    "裸 #[ignore] 或源码对不上"
                    if verdict == "bare"
                    else "找不到唯一源码，无法证明是正当跳过"
                )
                shells_bad.append(f"{label}（{why}）")

    return dict(
        heads=len(heads),
        passed=total_passed,
        failed=total_failed,
        ignored=total_ignored,
        shells_bad=shells_bad,
        shells_justified=shells_justified,
    )


def report(r: dict) -> int:
    print("🧪 闸门体检")
    print(f"   块数（跑了几个测试二进制/文档集）: {r['heads']}")
    print(f"   总计: {r['passed']} passed / {r['failed']} failed / {r['ignored']} ignored")
    bad = False

    if r["passed"] == 0:
        print("\n🚨 整个 workspace **一个测试都没跑过** —— 这个闸门形同虚设。")
        bad = True

    if r["shells_bad"]:
        print("\n🚨 空壳闸门（命令跑了，但里面**一个都没验**，且无法证明是有意跳过）：")
        for s in r["shells_bad"]:
            print(f"   · {s}")
        print(
            "\n   ⚠️ 带理由的 `#[ignore = \"为什么\"]` 认作正当跳过；\n"
            "      裸 `#[ignore]` 或源码找不到 ⇒ 仍判空壳。两种修法：\n"
            "     ① 让它能跑（`no_run` + `#` 隐藏上下文 / 补依赖）\n"
            "     ② 承认它不是代码，标 `text`（**别用 `ignore`** —— 那等于永久豁免）"
        )
        bad = True

    if r["shells_justified"]:
        print(
            f"\nℹ️  {len(r['shells_justified'])} 个块整块跳过，但每个 #[ignore] 都带理由"
            "（真机/外部依赖，允许）："
        )
        for s in r["shells_justified"]:
            print(f"   · {s}")

    if r["ignored"] > 0 and not r["shells_bad"] and not r["shells_justified"]:
        print(f"\nℹ️  有 {r['ignored']} 个被跳过（不是全空，允许 —— 但要看见它们）")

    if bad:
        print("\n🚨 闸门体检没过 —— 你的「全绿」可能只是在跑空气。")
        return 1
    print("\n✅ 闸门体检通过：每一段都真的验到东西了")
    return 0


def self_test() -> int:
    """三层自证：正向真跑 / 负向精确红 / 忽略零触发。"""
    with tempfile.TemporaryDirectory(prefix="gatecov-selftest-") as td:
        root = Path(td)
        (root / "tests").mkdir()
        (root / "tests" / "justified.rs").write_text(
            '#[test]\n#[ignore = "要真浏览器"]\nfn a() {}\n', encoding="utf-8"
        )
        (root / "tests" / "bare.rs").write_text(
            "#[test]\n#[ignore]\nfn b() {}\n", encoding="utf-8"
        )
        (root / "tests" / "mixed.rs").write_text(
            '#[test]\n#[ignore = "要真网络"]\nfn c() {}\n'
            "#[test]\n#[ignore]\nfn d() {}\n",
            encoding="utf-8",
        )
        (root / "tests" / "doconly.rs").write_text(
            "//! 这里提到 #[ignore] 只是文档，不是属性\n", encoding="utf-8"
        )

        def block(name: str, passed: int, ignored: int, sep: str = "/") -> list[str]:
            return [
                f"     Running tests{sep}{name} (target/debug/deps/{name}-abc)",
                f"test result: ok. {passed} passed; 0 failed; {ignored} ignored; "
                "0 measured; 0 filtered out",
            ]

        checks: list[tuple[str, bool]] = []

        # ① 正向：带理由全-ignore + 正常块 → 不报
        r = analyze(block("justified.rs", 0, 1) + block("ok.rs", 5, 0), root)
        checks.append((
            "正向：带理由全-ignore 不报空壳",
            not r["shells_bad"]
            and any("justified.rs" in s for s in r["shells_justified"]),
        ))

        # ② 负向：裸 #[ignore] → 精确红
        r = analyze(block("bare.rs", 0, 1) + block("ok.rs", 5, 0), root)
        checks.append((
            "负向：裸 #[ignore] 精确红",
            any("bare.rs" in s for s in r["shells_bad"]),
        ))

        # ③ 最弱的一环：混着一个裸 ignore 也要红
        r = analyze(block("mixed.rs", 0, 2) + block("ok.rs", 5, 0), root)
        checks.append((
            "负向：混着裸 #[ignore] 也红",
            any("mixed.rs" in s for s in r["shells_bad"]),
        ))

        # ④ 找不到源码 → 保守红
        r = analyze(block("nowhere.rs", 0, 1) + block("ok.rs", 5, 0), root)
        checks.append((
            "负向：找不到源码保守红",
            any("nowhere.rs" in s for s in r["shells_bad"]),
        ))

        # ⑤ 文档注释里的 #[ignore] 字样不算属性
        r = analyze(block("doconly.rs", 0, 1) + block("ok.rs", 5, 0), root)
        checks.append((
            "负向：文档里的 #[ignore] 字样不算",
            any("doconly.rs" in s for s in r["shells_bad"]),
        ))

        # ⑥ 整个 workspace 0 passed → 红
        r = analyze(block("justified.rs", 0, 1), root)
        checks.append(("负向：全 workspace 0 passed 红", r["passed"] == 0))

        # ⑦ #1611：路径分隔符（`/` 与 `\\`）结论必须相同
        #   —— 反斜杠版本曾是 Windows 上的假红：判不到 `tests/` 前缀 → 保守红。
        for name, passed_, ignored_ in [
            ("justified.rs", 0, 1),
            ("bare.rs", 0, 1),
            ("nowhere.rs", 0, 1),
        ]:
            fwd = analyze(block(name, passed_, ignored_, sep="/") + block("ok.rs", 5, 0), root)
            win = analyze(block(name, passed_, ignored_, sep="\\") + block("ok.rs", 5, 0), root)
            checks.append((
                f"#1611 反斜杠与正斜杠结论相同（{name}）",
                fwd["shells_bad"] == win["shells_bad"]
                and fwd["shells_justified"] == win["shells_justified"],
            ))
        # 负向自证：反斜杠版不是「恒不红」—— 带理由的进 justified、裸 ignore / 找不到源码 仍进 bad
        win_just = analyze(block("justified.rs", 0, 1, sep="\\"), root)
        win_bare = analyze(block("bare.rs", 0, 1, sep="\\"), root)
        win_miss = analyze(block("nowhere.rs", 0, 1, sep="\\"), root)
        checks.append((
            "#1611 反斜杠版：带理由 → justified，裸 ignore / 找不到源码 → bad",
            len(win_just["shells_justified"]) == 1
            and not win_just["shells_bad"]
            and len(win_bare["shells_bad"]) == 1
            and len(win_miss["shells_bad"]) == 1,
        ))

    ok = True
    print("🧪 自证 check-gate-coverage 判据（正负样本）")
    for name, passed in checks:
        print(f"   {'✅' if passed else '❌'} {name}")
        ok = ok and passed
    return 0 if ok else 1


def main(path: str) -> int:
    lines = open(path, encoding="utf-8", errors="replace").read().splitlines()
    return report(analyze(lines))


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--self-test":
        sys.exit(self_test())
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "/dev/stdin"))
