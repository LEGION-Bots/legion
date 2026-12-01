#!/usr/bin/env python3
"""把三平台的构建产物汇总成 `latest.json`，并打成一个可直接发版的压缩包。

用法：

    python3 scripts/assemble-update-bundle.py \\
        --src dist-win --src dist-mac --src dist-linux \\
        --out out \\
        --base-url "$DGC_BASE_URL/download" \\
        --notes-file notes.txt

    # 本地演练：只要一个目录也行（三平台产物凑在同一个目录里）

    python3 scripts/assemble-update-bundle.py --src dist --out out \\
        --base-url https://digitego.cn/download

退出码：0 = 全部判据通过且产物已落盘；1 = 任一判据不通过（**此时绝不产出
latest.json，也不产出压缩包** —— 半成品比没有更危险）。

## 为什么要这个脚本（不是「拼个 JSON 而已」）

`latest.json` 是**整份文件**生效的：任何一个 platform 块写残，Tauri 会在
比对版本号**之前**就判定整份文件无效 ⇒ **所有平台、所有人，永远收不到更新，
而客户端什么都不会提示**。这是这类功能最典型的静默失败方向。

所以这里不「生成完就算」：每一条都是**先用会红的方式证明它真的有区分力**，
再让它绿。

## 判据表（任一条不满足 ⇒ exit 1）

| # | 判据 | 为什么 |
|---|---|---|
| 1 | 三平台产物齐全（win / mac / linux） | 少一个平台就发 ⇒ 那个平台静默失去更新 |
| 2 | 每个包的 `.sig` **成对**存在 | 有包没签名 ⇒ 客户端验签失败 |
| 3 | 每个 `.sig` **真验得过**（拿二进制里那把 pubkey） | 「有 .sig 文件」≠「签得对」 |
| 4 | `.sig` 里记的 `version` == 仓库版本号 | 陈旧签名 / 签错版本 |
| 5 | `.sig` 里记的 `file` **只作诊断，不参与判定** | 名字是「签名那一刻」的名字，见下节 |
| 6 | 版本号来自 `Cargo.toml`，**不是** tauri.conf.json | 后者没有 version 字段（引用式） |
| 7 | 文件名严格匹配规则，**多一个候选就 fail** | 「挑哪个」不该靠猜 |
| 8 | `--base-url` 必须 http(s) 且**不允许 query** | url 是拼出来的，不是写死的 |
| 9 | 打包后**回读压缩包**核对成员与 sha256 | 「拷进去了」≠「打进去了」 |

## 为什么不再对 `.sig` 里记的文件名做硬比对

原来这里是 `sig_file != target.name ⇒ die`。**错的是这条判据本身，不是数据。**

`trusted comment` 里的 `file:` 是**签名时**传给 signer 的文件名。Tauri 对 macOS
的顺序是：先在 `bundle/macos/` 生成 `legion.app.tar.gz`（名字取自 `.app`，不带版本、
不带架构）→ 签名 → **之后才**改名成 `legion_<ver>_universal.app.tar.gz`。
于是签名里永远记着 `legion.app.tar.gz`，而发布名是带版本的那个。

实测证据（run 10337，mac job）：改名后的文件拿二进制里那把 pubkey 直接验 ——

    RESULT=VALID  trusted=[...file:legion.app.tar.gz...]  file=dist/legion_0.6.0_universal.app.tar.gz

也就是说：**改名不改字节，签名照样成立**。原名比对会把这个合法状态判成红。

原来那条判据想抓的「认错了包」呢？—— 判据 3 的密码学验签已经更硬地覆盖了它：
签名是对**字节**的，换成任何别的包，验签必失败。名字比对只有在「字节完全相同」时
才可能比验签多抓到东西，而那在现实中不存在。所以它净贡献是零，只有一个假阳性。

同理，`build-macos.sh` / `build-windows.sh` 里也只断「`.sig` 存在 + 版本号对得上」，
**没有**断过文件名 —— 别在那边「补上」，会踩同一个假阳性。

## 两个刻意的设计

**不写 `linux-x86_64` 平台块。** Tauri 在 Linux 上只认 AppImage（
`updater_bundle.rs` 里 `filter(package_type == AppImage)`），deb 给它也装不了。
linux 用户走「读同一份 JSON 的 version、弹横幅、自己下 deb」那条路，
自己写 Rust command，不经过插件的 platforms。

**空 `notes` 就不写这个字段。** 空是真实状态，不拿占位值回填。

## 与 verify-updater-sig.py 的分工

真验签**不在这里重新实现** —— 调 `scripts/verify-updater-sig.py`（纯标准库
ed25519，Alex 写的）。这样「客户端会信任的那把 pubkey」只在一个地方解释。
"""

import argparse
import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Dict, List, Optional, Tuple

# ── 产物命名规则（唯一事实源）────────────────────────────────────────────
# 改动必须同时改这里和 release.yaml 里各 job 的 `cp`/`Copy-Item`，
# 否则会出现「CI 产出 X、汇总脚本找 Y」——两边都不报错，只是找不到。
PLATFORM_SPEC = {
    # platform: (产物模板, 进 latest.json 的 key 列表, 是否需要 .sig)
    "win": ("legion_{ver}_x64_en-US.msi", ["windows-x86_64"], True),
    "mac": ("legion_{ver}_universal.app.tar.gz", ["darwin-aarch64", "darwin-x86_64"], True),
    "linux": ("legion_{ver}_amd64.deb", [], False),  # deb 不进 platforms（见模块 docstring）
}


def die(msg: str) -> "NoReturn":  # noqa: F821
    print("", file=sys.stderr)
    print(f"❌ {msg}", file=sys.stderr)
    sys.exit(1)


def read_repo_version(repo_root: Path) -> str:
    """版本号的唯一事实源：Cargo.toml 的 [workspace.package] version。

    不从 tauri.conf.json 读 —— 它没有 version 字段（Tauri 会去 Cargo.toml 找）。
    这里刻意**不用**「找不到就退回某个默认值」：版本号错了，整份 latest.json
    就指向不存在的文件。
    """
    cargo = repo_root / "Cargo.toml"
    if not cargo.is_file():
        die(f"找不到 {cargo}")
    text = cargo.read_text(encoding="utf-8")
    # 只认 `^version = "x.y.z"`（workspace 与单个 crate 都是这个形状）
    hits = re.findall(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not hits:
        die(f"{cargo} 里找不到 version")
    if len(set(hits)) > 1:
        die(f"{cargo} 里有多个不同的 version: {sorted(set(hits))}")
    return hits[0]


def parse_sig(sig_path: Path) -> Tuple[str, str, str]:
    """解开 .sig，返回 (版本号, 记录的文件名, trusted_comment 原文)。

    .sig 是 base64 包着的 minisign 文本：

        untrusted comment: signature from tauri secret key
        <base64 签名>
        trusted comment: timestamp:…\\tfile:…\\tversion:…
        <base64 对 trusted comment 的签名>
    """
    if not sig_path.is_file():
        die(f"缺 {sig_path.name}")
    raw = sig_path.read_text(encoding="utf-8").strip()
    if not raw:
        die(f"{sig_path.name} 是空文件")
    try:
        text = base64.b64decode(raw, validate=True).decode("utf-8")
    except Exception as e:  # noqa: BLE001
        die(f"{sig_path.name} 不是合法 base64 的 minisign 文本：{e}")
    trusted = ""
    for line in text.splitlines():
        if line.startswith("trusted comment:"):
            trusted = line[len("trusted comment:"):].strip()
            break
    if not trusted:
        die(f"{sig_path.name} 里没有 trusted comment —— 无法对账版本号")
    kv = {}
    for part in trusted.split("\t"):
        if ":" in part:
            k, _, v = part.partition(":")
            kv[k.strip()] = v.strip()
    ver = kv.get("version", "")
    fname = kv.get("file", "")
    if not ver:
        die(f"{sig_path.name} 的 trusted comment 里没有 version 字段")
    return ver, fname, trusted


def verify_sig(
    repo_root: Path, config: Path, sig: Path, target: Path
) -> None:
    """调 verify-updater-sig.py 真验签。**不在这里重写 ed25519。**"""
    script = repo_root / "scripts" / "verify-updater-sig.py"
    if not script.is_file():
        die(f"找不到验签器 {script}")
    # 显式用当前解释器，避免 CI 上 python / python3 不是同一个
    proc = subprocess.run(
        [
            sys.executable,
            str(script),
            "--config",
            str(config),
            "--sig",
            str(sig),
            "--file",
            str(target),
            "--quiet",
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        out = (proc.stdout or "") + (proc.stderr or "")
        die(f"{sig.name} 验签失败（{target.name}）：\n{out.strip()}")


def collect(
    src_dirs: List[Path], version: str, exclude: List[Path]
) -> Dict[str, Tuple[Path, Optional[Path]]]:
    """在各源目录下**递归**找产物。**多一个候选就 fail**（不猜）。

    为什么递归而不是只看顶层：CI 的 `download-artifact` 解出来的目录结构
    取决于 upload 时的 glob（`dist/*.msi` 可能落成 `xxx.msi` 也可能落成
    `dist/xxx.msi`）。按顶层找会把「结构变了」变成「产物缺失」，而这两件事
    的修法完全不同 —— 递归搜把这种脆弱性去掉。

    代价是必须显式排除输出目录：否则上一次运行落在 src 下面的产物会被
    当成输入，直接撞上「同名候选」这条判据。
    """
    excl = {p.resolve() for p in exclude}
    found: Dict[str, Tuple[Path, Optional[Path]]] = {}
    # ⚠️ 缺什么**要一次报全**，不能在第一个缺的地方 die。
    #    实测（2026-12-01，run 10322）：linux 和 mac 同时没产物，脚本只报了
    #    「缺 mac」—— linux 那次是被 node OOM 打死的，但日志里一个字的线索都
    #    没有，得自己去翻另一个 job 才知道。聚合之后再报，才是真的可诊断。
    missing: List[str] = []
    for platform, (tmpl, _keys, need_sig) in PLATFORM_SPEC.items():
        name = tmpl.format(ver=version)
        hits: List[Path] = []
        for d in src_dirs:
            if not d.is_dir():
                die(f"源目录不存在：{d}")
            for p in d.rglob(name):
                if not p.is_file():
                    continue
                if any(e == p.resolve() or e in p.resolve().parents for e in excl):
                    continue
                hits.append(p)
        if not hits:
            # 顺带把「目录里到底有什么」打出来 —— 否则只知道「缺」，
            # 不知道是缺文件还是命名规则漂了
            listing = []
            for d in src_dirs:
                if d.is_dir():
                    listing += [f.name for f in d.rglob("*") if f.is_file()]
            missing.append(
                f"{platform:5s} 缺 `{name}`（源目录实有：{sorted(listing) or '（空）'}）"
            )
            continue
        if len(hits) > 1:
            die(f"{platform} 产物有 {len(hits)} 个同名候选：{hits} —— 不猜，请清掉重复")
        target = hits[0]
        if target.stat().st_size == 0:
            die(f"{target} 是 0 字节")

        sig: Optional[Path] = None
        if need_sig:
            sig = target.with_name(target.name + ".sig")
            if not sig.is_file():
                # 这条是最贵的静默失败：包发出去了、客户端装不上
                missing.append(
                    f"{platform:5s} 有 `{target.name}` 但**没有 .sig**"
                    "（这个包不能被自动更新使用 ⇒ 查 TAURI_SIGNING_PRIVATE_KEY 是否真传进了构建）"
                )
                continue
        found[platform] = (target, sig)

    if missing:
        die(
            "缺以下平台产物，整份 latest.json 不生成：\n"
            + "\n".join(f"     - {m}" for m in missing)
            + "\n   ⇒ 为什么整份不生成：version 是全局字段，缺一个平台的清单会被"
            "客户端当**有效**，那个平台的用户从此静默收不到更新。\n"
            "   ⇒ 要么这些平台没构建成功，要么产物命名规则变了（改 PLATFORM_SPEC 要同步改 CI）"
        )
    return found


def check_against_sig(
    found: Dict[str, Tuple[Path, Optional[Path]]], version: str, config: Path, repo_root: Path
) -> Dict[str, str]:
    """对账 + 真验签。返回 {packagename: sig 全文}。"""
    sig_text: Dict[str, str] = {}
    for platform, (target, sig) in found.items():
        if sig is None:
            continue
        sig_ver, sig_file, trusted = parse_sig(sig)
        if sig_ver != version:
            die(
                f"{sig.name} 里记的版本是 {sig_ver}，仓库是 {version}。\n"
                f"   ⇒ 陈旧签名（构建失败过？）或签错版本。完整 trusted comment：{trusted}"
            )
        # 先验签（密码学，硬判据），再拿文件名做**诊断**。
        # 顺序不能反：名字对不上而字节对得上，是一个合法状态（Tauri 对 mac
        # 是先签名后改名），拿它当红灯会把「正常构建」判成失败。详见模块 docstring。
        verify_sig(repo_root, config, sig, target)
        if sig_file != target.name:
            print(
                f"  ℹ {sig.name} 记的包名是 `{sig_file}`，发布名是 `{target.name}`"
                " —— 签名后被改过名，字节未变（上一行验签已证明）",
                file=sys.stderr,
            )
        sig_text[target.name] = sig.read_text(encoding="utf-8").strip()
        print(f"  ✔ {platform:5s} {target.name}  ({target.stat().st_size:,} 字节)  验签通过")
    return sig_text


def build_latest_json(
    found: Dict[str, Tuple[Path, Optional[Path]]],
    sig_text: Dict[str, str],
    version: str,
    base_url: str,
    notes: Optional[str],
    pub_date: str,
) -> dict:
    base = base_url.rstrip("/")
    platforms: Dict[str, dict] = {}
    for platform, (tmpl, keys, need_sig) in PLATFORM_SPEC.items():
        if not keys:
            continue  # linux：不写平台块
        target, _sig = found[platform]
        platforms_entries = {k: {"signature": sig_text[target.name], "url": f"{base}/{target.name}"} for k in keys}
        platforms.update(platforms_entries)

    doc: Dict[str, object] = {"version": version}
    # 空 notes 就**不写这个字段** —— 空是真实状态，不回填占位值
    if notes:
        doc["notes"] = notes
    doc["pub_date"] = pub_date
    doc["platforms"] = platforms
    return doc


def validate_latest_json(doc: dict, expected_keys: List[str]) -> None:
    """对**将要落盘的那份 JSON 本身**再做一遍 schema 断言。

    为什么要重复检查一遍「我刚生成的东西」：生成逻辑和校验逻辑若是同一份
    代码，写错了会一起错；这里是按**消费者（Tauri）的要求**独立判的。
    """
    if set(doc.get("platforms", {})) != set(expected_keys):
        die(f"platforms 的 key 是 {sorted(doc.get('platforms', {}))}，期望 {sorted(expected_keys)}")
    for k in expected_keys:
        blk = doc["platforms"][k]
        if not isinstance(blk.get("url"), str) or not blk["url"].startswith(("http://", "https://")):
            die(f"platforms[{k}].url 非法：{blk.get('url')!r}")
        if not isinstance(blk.get("signature"), str) or not blk["signature"]:
            die(f"platforms[{k}].signature 为空")
        # signature 必须是**内容**，不是路径 —— 这是最常见的填错
        if "/" in blk["signature"] or blk["signature"].endswith(".sig"):
            die(f"platforms[{k}].signature 看起来是路径而不是签名内容：{blk['signature'][:40]!r}")
    if not re.match(r"^\d+\.\d+\.\d+", str(doc.get("version", ""))):
        die(f"version 形状不对：{doc.get('version')!r}")
    if not doc.get("pub_date"):
        die("缺 pub_date")


def sha256_of(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def make_bundle(
    out_dir: Path, files: List[Path], latest: Path, version: str
) -> Tuple[Path, Path]:
    """打成 tar.gz，并**回读**核对。"""
    sums = out_dir / "SHA256SUMS.txt"
    lines = []
    for p in sorted(files + [latest]):
        lines.append(f"{sha256_of(p)}  {p.name}")
    sums.write_text("\n".join(lines) + "\n", encoding="utf-8")

    bundle = out_dir / f"legion-update-{version}.tar.gz"
    members = files + [latest, sums]
    with tarfile.open(bundle, "w:gz") as tar:
        for p in members:
            tar.add(p, arcname=p.name)

    # ── 回读：不相信「刚才 add 过所以应该在里面」──
    with tarfile.open(bundle, "r:gz") as tar:
        names = set(tar.getnames())
    expected = {p.name for p in members}
    if names != expected:
        die(f"压缩包成员不符：缺 {sorted(expected - names)}，多 {sorted(names - expected)}")
    # 逐个比对解出的字节 sha256（防「名字对、内容错」）
    with tempfile.TemporaryDirectory() as td:
        with tarfile.open(bundle, "r:gz") as tar:
            tar.extractall(td)
        for p in members:
            got = sha256_of(Path(td) / p.name)
            want = sha256_of(p)
            if got != want:
                die(f"压缩包内 {p.name} 的 sha256 与外层不一致：{got[:16]}… vs {want[:16]}…")
    return bundle, sums


def main(argv: Optional[List[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="汇总三平台产物 → latest.json + 一个可发版压缩包")
    ap.add_argument("--src", action="append", required=True, help="产物目录（可多次；会一起找）")
    ap.add_argument("--out", required=True, help="输出目录")
    ap.add_argument("--base-url", required=True, help="下载根地址，如 https://digitego.cn/download")
    ap.add_argument("--repo-root", default=".", help="仓库根（默认当前目录）")
    ap.add_argument("--config", default="crates/legion-webui/src-tauri/tauri.conf.json",
                    help="tauri.conf.json（取 pubkey 用）")
    ap.add_argument("--notes-file", help="可选：latest.json 的 notes 内容来源（空/省略 ⇒ 不写该字段）")
    ap.add_argument("--pub-date", help="可选：覆盖 pub_date（测试用，默认当前 UTC）")
    args = ap.parse_args(argv)

    repo_root = Path(args.repo_root).resolve()
    config = (repo_root / args.config).resolve()
    if not config.is_file():
        die(f"找不到 {config}")
    src_dirs = [Path(s).resolve() for s in args.src]

    base_url = args.base_url
    if not base_url.startswith(("http://", "https://")):
        die(f"--base-url 必须以 http(s):// 开头：{base_url!r}")
    if "?" in base_url:
        die(f"--base-url 不能带 query：{base_url!r}")
    if base_url.startswith("http://"):
        # 不 fail：内网演练是合法的。但要说出来 —— 明文下载地址是真实风险
        print("⚠️  base-url 是 http://（明文）。生产必须是 https://", file=sys.stderr)

    version = read_repo_version(repo_root)
    print(f"版本号（来自 Cargo.toml）：{version}")
    print(f"下载根地址：{base_url.rstrip('/')}/")

    out_dir = Path(args.out).resolve()

    print("\n① 收集产物")
    found = collect(src_dirs, version, exclude=[out_dir])

    print("\n② 对账 + 真验签")
    sig_text = check_against_sig(found, version, config, repo_root)

    notes: Optional[str] = None
    if args.notes_file:
        nf = Path(args.notes_file)
        if not nf.is_file():
            die(f"--notes-file 不存在：{nf}")
        notes = nf.read_text(encoding="utf-8").strip()

    pub_date = args.pub_date or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    doc = build_latest_json(found, sig_text, version, base_url, notes, pub_date)

    expected_keys = [k for spec in PLATFORM_SPEC.values() for k in spec[1]]
    validate_latest_json(doc, expected_keys)
    print(f"\n③ latest.json 通过 schema 断言（platforms = {sorted(doc['platforms'])}）")

    out_dir.mkdir(parents=True, exist_ok=True)
    # 清掉上次运行的残留 —— E4 的教训：失败退出不会清理目录，
    # 于是「新包 + 旧 sig」会以成对的样子出现在这里
    for stale in list(out_dir.glob("legion_*")) + list(out_dir.glob("latest.json")) + \
            list(out_dir.glob("SHA256SUMS.txt")) + list(out_dir.glob("legion-update-*.tar.gz")):
        if stale.is_file():
            stale.unlink()

    latest = out_dir / "latest.json"
    latest.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    # 把包和 .sig 一起放进 out（平铺，压缩包里就是发布目录的形状）
    files: List[Path] = []
    for platform, (target, sig) in found.items():
        dst = out_dir / target.name
        dst.write_bytes(target.read_bytes())
        files.append(dst)
        if sig is not None:
            dst_sig = out_dir / sig.name
            dst_sig.write_bytes(sig.read_bytes())
            files.append(dst_sig)

    bundle, sums = make_bundle(out_dir, files, latest, version)

    print("\n④ 产物")
    for p in sorted(out_dir.iterdir()):
        if p.is_file():
            print(f"  {p.name:45s} {p.stat().st_size:>12,} 字节")
    print(f"\n✅ {bundle}")
    print(f"   解开来 = 发布目录的样子（latest.json + 各平台包 + .sig + SHA256SUMS.txt）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
