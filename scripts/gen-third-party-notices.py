#!/usr/bin/env python3
"""生成 `docs/licenses/THIRD-PARTY-NOTICES.md` —— 安装包内第三方开源许可的真相源。

应用内「设置 → 开源许可」读的就是这份文件（随 tauri `bundle.resources` 打包）。
它是生成产物：**不要手改**（改了下次生成就被覆盖）；要改内容就改这里的口径、
改 `docs/licenses/about.toml` 的白名单，或者改依赖本身。

## 口径

- **Rust crates**：从仓根跑 cargo-about（配置 `about.toml`，模板 `about-md.hbs`）。
  `accepted` 是**白名单**：新依赖带进来白名单外的许可 ⇒ cargo-about 报错、不出文件
  （是闸门，不是静默放过）。本仓自己的 workspace crate 不算第三方 —— 它们在
  Cargo.toml 里写了 `publish = false`，由 about.toml 的 `private = { ignore = true }` 排除。
- **npm 包**：`crates/legion-webui/package-lock.json` 里所有**非 dev** 的包，
  且**本机 node_modules 里真装着**的（其它平台的 optional 包不在本机 → 不在清单里）。
  许可正文取自各包目录下的 LICENSE* 文件；package.json 没有 license 字段的，照实标 `(未声明)`。

## 用法

    py scripts/gen-third-party-notices.py                # 在哪个目录跑都行
    py scripts/gen-third-party-notices.py --cargo-about D:/tools/cargo-about.exe

需要：
  - `cargo-about` 在 PATH 上（`cargo install cargo-about --version 0.9.3`），
    不在 PATH 上就 `--cargo-about <路径>` 或设环境变量 `CARGO_ABOUT`
  - `crates/legion-webui/node_modules` 已装（`npm ci`）

## 没做的（别以为它是自动的）

  - **没有 CI 漂移闸门**：Cargo.lock / package-lock.json 变了，没有人提醒你重跑。
  - 没做 per-target 裁剪：Rust 侧取 cargo-about 的默认（各 target 的并集）。
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LIC_DIR = os.path.join(ROOT, "docs", "licenses")
WEBUI_DIR = os.path.join(ROOT, "crates", "legion-webui")
OUT_PATH = os.path.join(LIC_DIR, "THIRD-PARTY-NOTICES.md")
HBS_PATH = os.path.join(LIC_DIR, "about-md.hbs")
TOML_PATH = os.path.join(LIC_DIR, "about.toml")

LICENSE_FILE_PREFIXES = ("license", "licence", "copying")


def die(msg: str) -> None:
    print(f"❌ {msg}", file=sys.stderr)
    sys.exit(1)


def workspace_version() -> str:
    txt = open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8").read()
    m = re.search(r'^\[workspace\.package\][^[]*?^version\s*=\s*"([^"]+)"', txt, re.M | re.S)
    return m.group(1) if m else "?"


def find_cargo_about(explicit: str | None) -> str:
    if explicit:
        return explicit
    env = os.environ.get("CARGO_ABOUT")
    if env:
        return env
    on_path = shutil.which("cargo-about")
    if on_path:
        return on_path
    die(
        "找不到 cargo-about。装它：`cargo install cargo-about --version 0.9.3`；"
        "或者用 --cargo-about <路径> / 环境变量 CARGO_ABOUT 指过去。"
    )


def rust_section(cargo_about: str) -> str:
    """跑 cargo-about，返回它按 about-md.hbs 渲染出来的 markdown（含 `## Rust crates` 标题）。"""
    with tempfile.TemporaryDirectory() as td:
        out = os.path.join(td, "rust.md")
        proc = subprocess.run(
            [cargo_about, "generate", HBS_PATH, "--config", TOML_PATH, "-o", out],
            cwd=ROOT,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if proc.returncode != 0:
            sys.stderr.write(proc.stdout or "")
            sys.stderr.write(proc.stderr or "")
            die(
                "cargo-about 生成失败（输出在上面）。最常见的原因："
                "新依赖的许可不在 about.toml 的 accepted 白名单里。"
            )
        # WARN 行（如 ides-* 没有 LICENSE 文件）是正常的，别当失败。
        for line in (proc.stderr or "").splitlines():
            if "WARN" in line:
                print("  " + line)
        return open(out, encoding="utf-8").read()


def _license_text(pkg_dir: str) -> str:
    """读一个 npm 包目录下的 LICENSE* 文件（可能有好几份，拼起来）。"""
    names = sorted(
        f
        for f in os.listdir(pkg_dir)
        if f.lower().startswith(LICENSE_FILE_PREFIXES)
        and os.path.isfile(os.path.join(pkg_dir, f))
    )
    texts = []
    for n in names:
        try:
            t = open(os.path.join(pkg_dir, n), encoding="utf-8", errors="replace").read().strip()
        except OSError:
            continue
        if t:
            texts.append(t)
    return "\n\n---\n\n".join(texts)


def _repo_url(pj: dict) -> str | None:
    """把 package.json 的 repository 归一成 https 链接。

    实测踩过的几种写法（npm 那 513 个包里都有）：`owner/repo` 简写、
    `git@github.com:owner/repo.git`、`ssh://github.com/owner/repo.git`、`github:owner/repo`。
    """
    r = pj.get("repository")
    if isinstance(r, dict):
        r = r.get("url")
    if not isinstance(r, str):
        return None
    r = r.strip()
    if r.startswith("github:"):
        r = "https://github.com/" + r[len("github:") :]
    elif r.startswith("gitlab:"):
        r = "https://gitlab.com/" + r[len("gitlab:") :]
    elif r.startswith("bitbucket:"):
        r = "https://bitbucket.org/" + r[len("bitbucket:") :]
    if r.startswith("git+"):
        r = r[4:]
    if r.startswith("git@"):
        host, _, path = r[4:].partition(":")
        r = f"https://{host}/{path}"
    if r.startswith("ssh://"):
        r = "https://" + r[len("ssh://") :]
        r = r.replace("git@", "", 1)
    if r.startswith("git://"):
        r = "https://" + r[6:]
    if r.startswith("http://"):
        r = "https://" + r[7:]
    if "://" not in r and "/" in r:
        r = "https://github.com/" + r  # npm 的 owner/repo 简写默认是 GitHub
    if r.endswith(".git"):
        r = r[:-4]
    return r or None


def rust_overview(rust_md: str) -> str:
    """从 cargo-about 的 markdown 里数出「许可 → 去重 crate 数」的分布表。

    ⚠️ 不能用 cargo-about 自带的 `overview` 计数：那是 used_by 条目数、不是去重 crate 数。
    实测（2026-12-16）：ISC 报 24、去重只有 4 个 —— ring 的 license 文件被拆成 23 块，
    同一个 crate 在每一块的 used_by 里都出现一次。
    """
    counts: dict[str, set[str]] = {}
    cur: str | None = None
    in_fence = False
    for line in rust_md.splitlines():
        if line.startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        if line.startswith("### "):
            cur = line[4:].strip()
            counts.setdefault(cur, set())
        elif cur is not None and line.startswith("- `"):
            name = line.split("`")[1]
            ver = line.split("` ", 1)[1].split(" — ")[0].strip()
            counts[cur].add(f"{name} {ver}")

    total = len(set().union(*counts.values())) if counts else 0
    lines = ["许可分布（按 crate 去重计数）：", "", "| 许可 | crate 数 |", "|---|---|"]
    for name, s in sorted(counts.items(), key=lambda kv: (-len(kv[1]), kv[0])):
        lines.append(f"| {name} | {len(s)} |")
    lines.append(f"| **合计** | **{total}** |")
    return "\n".join(lines)


def npm_section() -> str:
    lock = json.load(open(os.path.join(WEBUI_DIR, "package-lock.json"), encoding="utf-8"))["packages"]

    groups: dict[tuple[str, str], dict] = {}
    missing_dir: list[str] = []
    total = 0

    for path, meta in lock.items():
        if not path or meta.get("dev"):
            continue
        name = path.split("node_modules/")[-1]
        pkg_dir = os.path.join(WEBUI_DIR, path.replace("/", os.sep))
        if not os.path.isdir(pkg_dir):
            missing_dir.append(name)
            continue
        total += 1
        pj = json.load(open(os.path.join(pkg_dir, "package.json"), encoding="utf-8"))
        lic = pj.get("license") or pj.get("licenses")
        if isinstance(lic, dict):
            lic = lic.get("type")
        if isinstance(lic, list):
            lic = " OR ".join(x.get("type", "?") if isinstance(x, dict) else str(x) for x in lic)
        if not lic:
            # 照实标：package.json 里没有 license 字段（正文还是从 LICENSE 文件读）。
            lic = "(未声明)"
        text = _license_text(pkg_dir)
        key = (str(lic), hashlib.sha1(text.encode("utf-8")).hexdigest())
        g = groups.setdefault(key, {"license": str(lic), "text": text, "pkgs": []})
        g["pkgs"].append((name, str(meta.get("version", "?")), _repo_url(pj)))

    for g in groups.values():
        g["pkgs"].sort()

    ordered = sorted(groups.values(), key=lambda g: (g["license"], -len(g["pkgs"]), g["pkgs"][0][0]))
    by_lic: dict[str, int] = {}
    for g in ordered:
        by_lic[g["license"]] = by_lic.get(g["license"], 0) + len(g["pkgs"])

    lines: list[str] = []
    lines.append("## npm 包（前端）")
    lines.append("")
    lines.append(
        f"共 {total} 个包 —— `crates/legion-webui/package-lock.json` 里非 dev、且本机 node_modules 里真装着的。"
    )
    lines.append("")
    lines.append("| 许可 | 包数 |")
    lines.append("|---|---|")
    for lic, n in sorted(by_lic.items(), key=lambda kv: (-kv[1], kv[0])):
        lines.append(f"| {lic} | {n} |")
    lines.append("")

    if missing_dir:
        lines.append(
            f"> 本机没装的 {len(missing_dir)} 个平台可选包（package-lock 有、node_modules 里没有，"
            f"在各自平台上才装）：{', '.join('`' + n + '`' for n in sorted(missing_dir))}"
        )
        lines.append("")

    for g in ordered:
        lines.append(f"### {g['license']}")
        lines.append("")
        lines.append("**Used by**")
        lines.append("")
        for name, ver, url in g["pkgs"]:
            lines.append(f"- `{name}` {ver}" + (f" — <{url}>" if url else ""))
        lines.append("")
        if g["license"] == "(未声明)":
            lines.append(
                "> ⚠️ 这个包的 package.json 里**没有 license 字段** —— 照实列出；"
                "上面的正文（如果有）是从包内 LICENSE 文件读的。"
            )
            lines.append("")
        if g["text"]:
            lines.append("```")
            lines.append(g["text"])
            lines.append("```")
        else:
            lines.append("（这个包目录里没有 LICENSE 文件）")
        lines.append("")

    return "\n".join(lines)


def header() -> str:
    """文件头（`# 第三方开源许可 / Third-Party Notices` 起）。

    ⚠️ **这里不许加 HTML 注释（`<!-- … -->`）**。
    2026-12-16 煊截图：应用内「设置 → 开源许可」页**顶上挂着一行灰字**
    「生成文件，别手改。重生成：py scripts/gen-third-party-notices.py（见 docs/licenses/README.md）」
    —— 那就是原来第一行的 HTML 注释被**当成正文渲染出来了**。

    为什么会漏：那一页走 `MarkdownBody` → `renderBubbleMarkdown`，而它按 #437 的规矩
    把**原始 HTML token 一律转义**（转义而不是丢弃，内容一个字不少）⇒ `<!-- … -->`
    在那一页上是**看得见的文字**；只有会吃掉 HTML 的渲染器（Gitea / VS Code 预览）
    才把它藏起来。

    ⇒ 「这是生成产物 / 怎么重生成」这句话写在 `docs/licenses/README.md` 和本脚本的
    docstring 里（两处，都是给改它的人看的），**不写进产物本身**。
    """
    v = workspace_version()
    today = datetime.date.today().isoformat()
    return f"""# 第三方开源许可 / Third-Party Notices

legion 的安装包内含下列第三方开源组件。本文件是这份清单的**真相源** ——
随安装包（tauri `bundle.resources`）分发的那一份就是它，应用内「设置 → 开源许可」直接渲染本文件。

- legion {v} · {today}

## 口径

- **Rust crates**：`Cargo.lock` 的依赖图，cargo-about 按 `docs/licenses/about.toml` 的 `accepted`
  白名单解析；`targets` 取的是**出包的三平台四个 target**（Windows x64 / Linux x64 / macOS
  x86_64 + arm64），所以只有真的会编进安装包的那些 crate。本仓自己的 workspace crate
  （`publish = false`）不算第三方，已排除。
- **npm 包**：`crates/legion-webui/package-lock.json` 里非 dev 的包，且本机 `node_modules`
  里真装着的。许可正文取自各包目录下的 LICENSE* 文件；没有 license 字段的照实标 `(未声明)`。
- 许可是按「表达式满足出来的一支」列的：比如 `MIT OR Apache-2.0` 的 crate 记在 MIT 下。
- 「许可分布」的数字是**去重后**的 crate / 包数；同一个 crate 的许可正文被拆成多块时，
  它会在每一块的 Used by 里重复出现，但只数一次。
- 不是法律意见。
"""


def main() -> None:
    ap = argparse.ArgumentParser(description="生成 docs/licenses/THIRD-PARTY-NOTICES.md")
    ap.add_argument("--cargo-about", default=None, help="cargo-about 可执行文件路径（默认走 PATH / CARGO_ABOUT）")
    args = ap.parse_args()

    cargo_about = find_cargo_about(args.cargo_about)
    rust = rust_section(cargo_about)
    rust = rust.replace("## Rust crates\n", "## Rust crates\n\n" + rust_overview(rust) + "\n", 1)
    npm = npm_section()

    doc = header().rstrip() + "\n\n" + rust.strip() + "\n\n" + npm.strip() + "\n"
    with open(OUT_PATH, "w", encoding="utf-8", newline="\n") as f:
        f.write(doc)

    n_lines = doc.count("\n") + 1
    print(f"✅ 写出 {os.path.relpath(OUT_PATH, ROOT)} —— {n_lines} 行 / {len(doc)} 字节")


if __name__ == "__main__":
    main()
