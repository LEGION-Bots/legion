#!/usr/bin/env python3
"""文档预算闸门：**文档的「上限」必须住在文档里，不能住在 issue 里。**

用法：

    python3 scripts/check-doc-budget.py                # 扫 git 跟踪的全部 *.md
    python3 scripts/check-doc-budget.py --self-test    # 正负样本自证（CI 用）
    python3 scripts/check-doc-budget.py --file <path>  # 只查一个文件（判据 4 用）

# 为什么需要它（#916，来自 #764 / #915）

`#764` 的判据 4 写着 `✅ 当前 143 行`。40 天后那个文件实际 **238 行**。

那个勾不会变红 —— 因为**它不会被重新算一遍**。

⇒ 光在 issue 里写一条长度约束，等于写了一张不会过期的免责声明。

# 为什么约束要写在文件里（这是本单的重点，比闸门本身重要）

最直接的做法是「脚本里硬编码：skill-spec.md ≤ 210 行」。但那样：

| 谁改上限 | 改在哪 | diff 里看得见吗 |
|---|---|---|
| 脚本里 | `scripts/check-doc-budget.py` | 看得见，但**离被约束的文件很远** |
| 文件里 | 那行注释 | ✅ 和内容在同一个 diff |

⇒ 用一行机器可读的元数据，**约束和文件同生共死**：

```markdown
<!-- doc-budget: 210 lines, 40/section -->
```

- 加这一行 ⇒ 检查；没这一行 ⇒ **不检查**（不误伤全仓那几十个本来就很长的设计文档）
- 改上限必须改文件 ⇒ 改的人眼睛在文件上，不在脚本上

# 为什么「没声明」不能静默通过

判据 4：删掉那行注释 ⇒ 不检查，**但必须说「本文件未声明预算」**。

静默通过是最坏的一种绿：你以为它在看着，它其实什么都没看。
（这就是本仓反复踩的「假绿谱系」里的第 ① 种：判据范围比人以为的窄。）

全量扫描时几十个文件逐条打「未声明」是噪音 ⇒ 汇总成一行数字。
点名要查某个文件（`--file`）时才逐字说清楚。

# 第二条判据：文档里不许写「当前 N」这种快照

跟长度预算是**同一个病**：一个数字带着 ✅ 写在判据里，过几天它就不成立了，
但**没有任何东西会把它重新算一遍**。带 ✅ 的过期快照比没有判据更坏 ——
它主动误导，让已经红了的东西看起来是绿的。

⇒ 机器能算的那半进闸门（本脚本）；不能机器算的那半写进 `AGENTS.md` §3。

⚠️ 模式刻意写窄（`✅` 后 0-16 字符内出现「当前/目前/现在 + 数字 + 行」），
   宁可漏报也不能误报 —— 误报会把整个闸门的可信度拿掉，然后被人关掉；
   关过一次的闸门再也拦不住人（本仓 #916 正文那条结论）。

# 退出码

    0  全部通过
    1  有超限 / 有快照 / 有无法解析的声明
    2  用法错误（不认识的参数、文件不存在）
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
from pathlib import Path

# `<!-- doc-budget: 210 lines, 40/section -->`
# 两个上限都可省：`<!-- doc-budget: 210 lines -->` 只约束总量。
DECL = re.compile(
    r"<!--\s*doc-budget:\s*(?:(\d+)\s*lines?)?\s*,?\s*(?:(\d+)\s*/\s*section)?\s*-->"
)
# 一个看起来像声明、但解析不出数字的注释 —— 必须报，不能当成「没声明」
DECL_LOOKALIKE = re.compile(r"<!--\s*doc-budget:", re.IGNORECASE)

# `✅ 当前 143 行` / `✅ 目前 238 行` / `✅ 现在 12 行`
# 刻意窄：`|` 会切断（表格里的 ✅ 后面常跟别的列）
SNAPSHOT = re.compile(r"✅[^|]{0,16}?(?:当前|目前|现在)\s*[0-9]+\s*行")

# 节边界：只有 `## ` 算一节。`### ` 不算 —— 跟 issue 里那几条 awk 的口径一致
SECTION_HEAD = re.compile(r"^## ")

# `## 0. 一句话` 这种标题里带编号和反引号，输出时截短一点更好读
TITLE_MAX = 42

# 声明只在前 10 行内生效（元数据长在文件头）—— 理由见 parse_decl 的注释
DECL_SCAN_LINES = 10


def count_lines(text: str) -> int:
    """`wc -l` 的口径：以 LF 结尾的文件，两者相等。"""
    return len(text.splitlines())


def short(title: str) -> str:
    t = title.strip()
    return t if len(t) <= TITLE_MAX else t[: TITLE_MAX - 1] + "…"


def parse_decl(lines: list[str]) -> tuple[int | None, int | None, int | None, str | None]:
    """返回 (max_lines, max_section, 声明所在行号, 无法解析时的原文)。

    ⚠️ **只认文件开头那几行里的声明**（`DECL_SCAN_LINES`）。

    这不是保守，是 2026-11-30 实测撞上的：写这个闸门的同一份 PR 里，
    在 `AGENTS.md` 里写了一段讲解，代码块里带了一行真的
    `<!-- doc-budget: 210 lines, 40/section -->` 当示例 ——
    于是闸门把 `AGENTS.md`（418 行）当成了「声明了 210 行却超到 418」的文件，当场报红。

    看着像误报，其实闸门没错：**它读到的就是一行声明**。
    错在「示例」和「声明」用了同一个字节序列 —— 文档里无法表达「这是举例」。

    ⇒ 判据：**元数据长在文件头**。声明是文件的属性，不是正文内容；
      前 10 行之外的一律当内容，不当声明（否则任何讲到这个语法的文档都自杀）。
    """
    for idx, line in enumerate(lines[:DECL_SCAN_LINES], start=1):
        m = DECL.search(line)
        if m:
            max_lines = int(m.group(1)) if m.group(1) else None
            max_section = int(m.group(2)) if m.group(2) else None
            if max_lines is None and max_section is None:
                return None, None, idx, line.strip()
            return max_lines, max_section, idx, None
        if DECL_LOOKALIKE.search(line):
            # 有 doc-budget 字样但正则不认 ⇒ 声明坏了。当成「没声明」= 静默放过。
            return None, None, idx, line.strip()
    return None, None, None, None


def scan_sections(lines: list[str]) -> list[tuple[str, int, int, int]]:
    """切节 ⇒ [(标题, 起始行, 结束行, 行数)]。

    第一个 `## ` 之前的「前置」也算一节（名字里标出来）——
    它能写内容，凭什么不受约束。
    """
    out: list[tuple[str, int, int, int]] = []
    cur_title: str | None = None
    cur_start = 1
    for idx, line in enumerate(lines, start=1):
        if SECTION_HEAD.match(line):
            if cur_title is None:
                if idx > 1:  # 有前置内容才记
                    out.append(("（`##` 之前的前置）", 1, idx - 1, idx - 1))
            else:
                out.append((cur_title, cur_start, idx - 1, idx - cur_start))
            cur_title = line
            cur_start = idx
    if cur_title is None:
        if lines:
            out.append(("（无 `##` 标题的整篇）", 1, len(lines), len(lines)))
    else:
        out.append((cur_title, cur_start, len(lines), len(lines) - cur_start + 1))
    return out


def check_one(path: Path, label: str, verbose_missing: bool) -> tuple[list[str], list[str], bool]:
    """返回 (错误行, 提示行, 是否声明了预算)。"""
    errors: list[str] = []
    notes: list[str] = []
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        errors.append(f"❌ {label}: 读不出来 —— {exc}")
        return errors, notes, False

    lines = text.splitlines()
    total = count_lines(text)

    # ── 判据 A：快照（对所有 md 生效，不需要声明）───────────────
    for idx, line in enumerate(lines, start=1):
        if SNAPSHOT.search(line):
            errors.append(
                f'❌ {label}:{idx}: 判据里写了快照「{short(line)}」\n'
                f"     过期的快照带着 ✅，会让已经红了的东西看起来是绿的 —— "
                f"比没有判据更坏。\n"
                f"     改成能机器算的（进闸门）或能人工 review 的（写成问题）。"
            )

    # ── 判据 B：声明了才查长度 ──────────────────────────────────
    max_lines, max_section, decl_line, broken = parse_decl(lines)
    if broken is not None:
        errors.append(
            f"❌ {label}:{decl_line}: `doc-budget` 声明解析不出来：「{short(broken)}」\n"
            f"     正确写法：<!-- doc-budget: 210 lines, 40/section -->\n"
            f"     ⚠️ 解析失败**必须报**，不能当「没声明」—— 那就是静默放过。"
        )
        return errors, notes, False

    if max_lines is None and max_section is None:
        if verbose_missing:
            notes.append(f"ℹ️  {label}: 本文件未声明预算（没有 doc-budget 行）⇒ 不检查长度")
        return errors, notes, False

    if max_lines is not None and total > max_lines:
        errors.append(
            f"❌ {label}: {total} 行 > 声明上限 {max_lines} 行（超 {total - max_lines} 行）\n"
            f"     声明在 {decl_line} 行。要么砍内容，要么**在同一份 diff 里**改上限并说清理由。"
        )

    if max_section is not None:
        for title, start, end, n in scan_sections(lines):
            if n > max_section:
                errors.append(
                    f"❌ {label}: 第 {start} 行那份节 {n} 行 > {max_section}/section\n"
                    f"     节：{short(title.lstrip('#').strip())}\n"
                    f"     范围：{start}-{end} 行。拆成两个 `## ` 是最便宜的绕过 —— "
                    f"拆完更难读，review 看得出来。"
                )

    if not errors:
        notes.append(
            f"✅ {label}: {total} 行 / 节 ≤ {max_section or '-'}"
            f"（上限 {max_lines or '-'} 行）"
        )
    return errors, notes, True


def iter_markdown() -> list[Path]:
    try:
        out = subprocess.run(
            ["git", "ls-files", "-z", "*.md"],
            capture_output=True,
            check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError) as exc:
        print(f"❌ 拿不到 git 跟踪的 *.md 列表：{exc}", file=sys.stderr)
        print("   ⚠️ 不在 git 仓库里？这个闸门必须能枚举文件，不能悄悄扫 0 个就报绿。", file=sys.stderr)
        raise SystemExit(2)
    return [Path(p) for p in out.decode("utf-8", "replace").split("\0") if p]


def run(files: list[Path], verbose_missing: bool) -> int:
    all_errors: list[str] = []
    declared = 0
    passed: list[str] = []

    for path in files:
        label = path.as_posix()
        errors, notes, has_decl = check_one(path, label, verbose_missing)
        all_errors.extend(errors)
        if has_decl:
            declared += 1
        if not errors:
            passed.extend(notes)

    for line in passed:
        print(line)
    for line in all_errors:
        print(line)

    scanned = len(files)
    if scanned == 0:
        print("❌ 一个 *.md 都没扫到 —— 判据没有对象可查，这个绿什么也证明不了。")
        return 1

    undeclared = scanned - declared
    if verbose_missing:
        print(f"\n共 {scanned} 个 md，其中 {declared} 个声明了预算。")
    else:
        print(
            f"\n共 {scanned} 个 md：{declared} 个声明了预算（受长度约束），"
            f"{undeclared} 个未声明（不检查长度）。"
        )
        if undeclared:
            print(
                "   ⚠️ 「未声明」不是通过，是**不适用** —— "
                "想让它受约束就在文件里加一行 `<!-- doc-budget: N lines, M/section -->`。"
            )

    if all_errors:
        print(f"\n🚨 {len(all_errors)} 处不合格。")
        return 1
    print("🎉 文档预算全部通过。")
    return 0


# ── 自证 ────────────────────────────────────────────────────────────
#
# ⚠️ 为什么 CI 跑 `--self-test` 而不是只跑真检查：
#
# 真检查只证明「现状合格」，证明不了「这闸门会红」。一个被改成 `return 0` 的
# 脚本同样让真检查全绿 —— 而且**没有任何迹象**。
#
# ⇒ 正负样本各来一遍：能红的必须真红，该绿的必须真绿。
#    （本仓 check-skill-drift.sh / check-build-parity.sh 同款两层）

SAMPLE_OK = """# 样本

<!-- doc-budget: 12 lines, 5/section -->

## 1. 第一节

内容。

## 2. 第二节

内容。
"""

# 总量超：14 行 > 声明 12
SAMPLE_OVER_TOTAL = SAMPLE_OK.replace("内容。", "内容。\n内容。\n内容。", 1)

# 节超：一节塞到 7 行 > 5/section
SAMPLE_OVER_SECTION = """# 样本

<!-- doc-budget: 40 lines, 5/section -->

## 1. 冒头的节

a
b
c
d
e
"""

# 快照正样本：**这条是判据 1 点名的**
SAMPLE_SNAPSHOT = """# 样本

4. 全文 ≤ 200 行（…）✅ 当前 143 行
"""

# 声明坏掉：有 doc-budget 字样但解析不出数字
SAMPLE_BROKEN_DECL = """# 样本

<!-- doc-budget: 两百一十行 -->
"""

# 声明长在正文深处：**不算声明**（2026-11-30 在 AGENTS.md 上真撞的：
# 讲这个闸门的文档里写了一行示例，闸门就把那份文档当成了「声明了 210 行」）
SAMPLE_DECL_DEEP = (
    "# 样本\n\n"
    + "".join(f"填充行 {i}\n" for i in range(1, 21))
    + "\n<!-- doc-budget: 5 lines -->\n"
)


def self_test() -> int:
    cases: list[tuple[str, str, int, str | None]] = [
        # (名字, 内容, 期望退出码, 输出里必须出现的子串)
        ("T1 合规文件", SAMPLE_OK, 0, "✅"),
        ("T2 总量超限", SAMPLE_OVER_TOTAL, 1, "> 声明上限 12 行"),
        ("T3 单节超限", SAMPLE_OVER_SECTION, 1, "> 5/section"),
        ("T4 快照（#764 的形态）", SAMPLE_SNAPSHOT, 1, "判据里写了快照"),
        ("T5 未声明不检查", "# 样本\n\na\nb\nc\n", 0, "未声明预算"),
        ("T6 声明解析不出来", SAMPLE_BROKEN_DECL, 1, "解析不出来"),
        ("T7 空文件", "", 0, "未声明预算"),
        ("T9 正文深处的声明不算声明", SAMPLE_DECL_DEEP, 0, "未声明预算"),
    ]

    failures = 0
    with tempfile.TemporaryDirectory(prefix="doc-budget-selftest-") as tmp:
        root = Path(tmp)
        for name, content, want_rc, want_text in cases:
            path = root / "sample.md"
            # ⚠️ 别用 Path.write_text(newline=...) —— 那是 Python 3.10 才有的参数，
            #    macOS 系统 python 是 3.9.6，会直接 TypeError（#1263）。
            #    newline="\n" 这个意图必须保住：Windows 上默认会写成 \r\n，
            #    而下面的判据里有行数计算，本地/CI 就会不一致。
            with open(path, "w", encoding="utf-8", newline="\n") as fh:
                fh.write(content)
            # 每个样本单独跑一遍 check_one（不经过 git 枚举 —— 这里测的是判据本身）
            errors, notes, _ = check_one(path, "sample.md", verbose_missing=True)
            rc = 1 if errors else 0
            blob = "\n".join(notes + errors)
            ok = rc == want_rc and (want_text is None or want_text in blob)
            print(f"{'✅' if ok else '❌'} {name}: rc={rc}（期望 {want_rc}）")
            if not ok:
                failures += 1
                print(f"   ── 实得输出 ──\n{blob}\n   ── 期望包含 ── {want_text}")

    # T8：反向样本 —— 正常文件里没有快照模式，不能误报
    clean = "# 样本\n\n全仓 59 个 md，0 命中。\n"
    hits = SNAPSHOT.findall(clean)
    if hits:
        print(f"❌ T8 误报：正常文本里命中了 {hits}")
        failures += 1
    else:
        print("✅ T8 无快照的文本不误报")

    if failures:
        print(f"\n🚨 自证失败 {failures} 条 —— 闸门本身不可信，别信它的绿。")
        return 1
    print(f"\n🎉 自证通过（{len(cases) + 1} 条样本）。")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()

    if "--file" in argv:
        idx = argv.index("--file")
        if idx + 1 >= len(argv):
            print("❌ --file 后面要给路径", file=sys.stderr)
            return 2
        path = Path(argv[idx + 1])
        if not path.is_file():
            print(f"❌ 文件不存在：{path}", file=sys.stderr)
            return 2
        return run([path], verbose_missing=True)

    unknown = [a for a in argv if a not in ("-h", "--help")]
    if unknown:
        print(f"❌ 不认识的参数：{' '.join(unknown)}", file=sys.stderr)
        print("   用法：check-doc-budget.py [--self-test | --file <path>]", file=sys.stderr)
        return 2

    return run(iter_markdown(), verbose_missing=False)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
