#!/usr/bin/env python3
"""把三平台的构建产物（+ macOS dmg 下载附件）汇总成 `latest.json`，并打成一个可直接发版的压缩包。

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
| 1 | 四件产物齐全（win / mac / linux 三平台 updater 包 + macOS dmg 下载附件） | 少一个平台就发 ⇒ 那个平台静默失去更新；少 dmg ⇒ 官网 macOS 下载按钮静默消失（#1580） |
| 2 | 每个包的 `.sig` **成对**存在 | 有包没签名 ⇒ 客户端验签失败 |
| 3 | 每个 `.sig` **真验得过**（拿二进制里那把 pubkey） | 「有 .sig 文件」≠「签得对」 |
| 4 | `.sig` 里记的 `version` == 仓库版本号 | 陈旧签名 / 签错版本 |
| 5 | `.sig` 里记的 `file` **只作诊断，不参与判定** | 名字是「签名那一刻」的名字，见下节 |
| 6 | 版本号来自 `Cargo.toml`，**不是** tauri.conf.json | 后者没有 version 字段（引用式） |
| 7 | 文件名严格匹配规则，**多一个候选就 fail** | 「挑哪个」不该靠猜 |
| 8 | `--base-url` 必须 http(s) 且**不允许 query** | url 是拼出来的，不是写死的 |
| 9 | 打包后**回读压缩包**核对成员与 sha256 | 「拷进去了」≠「打进去了」 |

## macOS dmg 也收进来，但它**不进** `latest.json`

官网首页的 macOS 下载按钮指向 `/download/legion_<ver>_universal.dmg`（#1580）。
dmg 是**下载附件**，不是 updater 产物：自动更新在 macOS 上用的是
`.app.tar.gz`，`darwin-aarch64` / `darwin-x86_64` 两个平台块不要动。

所以 `PLATFORM_SPEC` 里它是 `keys=[]` 的一条：

    "mac_dmg": ("legion_{ver}_universal.dmg", [], False)

- `keys == []` ⇒ `build_latest_json` 跳过它，不写平台块（多写一个 key 会
  让 `validate_latest_json` 的 `platforms` 键断言红掉）；
- `need_sig=False` ⇒ 不找 `.sig`，`check_against_sig` 遇到 `sig is None` 跳过
  （dmg 走的是 Apple 公证 / Gatekeeper，不是 Tauri 的 minisign）；
- 但它**照样在 `collect()` 的必齐清单里**：缺 dmg 和缺任何一个平台包一样
  整份不生成 —— 官网按钮靠 HEAD 探测，缺了就是静默消失，跟当年缺 dmg
  却绿着发出去是同一个失败方向。mac job 自己就硬断 dmg 必须存在
  （`build-macos-signed.sh`），所以这条不会变成「构建其实没打算出 dmg」。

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

**Linux 写 `linux-x86_64` 平台块，但装的那一步不走插件的 `install()`。**

Tauri 在 Linux 上只认 AppImage 当 updater bundle
（`updater_bundle.rs` 里 `filter(package_type == AppImage)`），deb 交给它是装不了的。
但这不影响 `check()` / `download()`：那两个只读一份 JSON 再下载一个 URL 的字节，
跟本地装的是什么包无关。所以这里照样写 `linux-x86_64`，作用是：

1. `check()` 能认出「有新版本」——**不写这个 key 的话 Linux 上会拿到
   `Err(TargetNotFound)`**（不是 None，更不是「已是最新」）；
2. `download()` 把 deb 下下来，并且**先用同一个 pubkey 验过签名**才交出来。

装的那一步（关掉 app → 交给系统包管理器/软件中心打开 deb）由 legion 自己写。

⇒ `linux-x86_64` 的 `signature` 必须是 **deb 自己的 `.sig`**，不是 AppImage 的。
   deb 不是 tauri build 的 updater 产物，**不会自动生成 .sig**，得在 CI 里
   用 `tauri signer sign --app-version <ver>` 单独签。
   顺手带 `--app-version` 是必须的：不带的话 trusted comment 里没有 `version:`，
   一旦开了 `require_signed_version` 就会被拒（`MissingSignedVersion`）。

**空 `notes` 就不写这个字段。** 空是真实状态，不拿占位值回填。

## 与 verify-updater-sig.py 的分工

真验签**不在这里重新实现** —— 调 `scripts/verify-updater-sig.py`（纯标准库
ed25519，Alex 写的）。这样「客户端会信任的那把 pubkey」只在一个地方解释。
"""

import argparse
import base64
import contextlib
import hashlib
import io
import json
import os
import re
import shutil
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
    # deb 进 platforms 但装法特殊（见模块 docstring）：需要一个真 .sig，由 CI 单独签
    "linux": ("legion_{ver}_amd64.deb", ["linux-x86_64"], True),
    # 官网下载按钮要的 dmg：keys=[] ⇒ 只做下载附件，不写 latest.json 的平台块（#1580）
    "mac_dmg": ("legion_{ver}_universal.dmg", [], False),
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
            continue  # 只做下载附件、不进 latest.json 的产物（mac_dmg，见模块 docstring）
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


# ---------------------------------------------------------------- self-test
# 判据表那 9 条以前只有一种证据：「我手工跑过一次」。手工跑过 = 一次性的 ——
# 改 PLATFORM_SPEC 的命名、改 parse_sig 的对账、改 collect 的聚合方式，
# 没有任何东西会红，直到发版当天（而发版是最贵的时候）。这段把它们变成资产（#1316）。
#
# ## 为什么把 verify_sig 换成桩，而不是在这里造真签名
#
# 真签名要 RFC 8032 的 sign + Ed25519 keygen + trusted comment 的二次签名 ——
# 那是**又一份密码学实现**，风险比收益大（而且 verify-updater-sig.py 刻意只做
# verify）。代价是判据 3「真验签」在这里不测，它归 verify-updater-sig.py 自己的
# 正负对照（Alex 那三条：原文件 VALID / 篡改 1 字节 InvalidSignature / 换旧公钥
# UnexpectedKeyId）。
#
# ## 桩的两个硬要求
#
# 1. **记下每次调用**。「桩没被调用」和「验签通过」在输出上长得一模一样 ——
#    所以每个应绿的用例都断言「所有需要 .sig 的平台都真的走到了验签」。
#    没有这条，collect 阶段就被别的原因放行时，这个绿是假的。
# 2. **绝不在 CLI 上开 `--skip-verify` 之类的大门**。那个开关一旦存在，
#    生产路径就有了「关掉验签」的入口，比没有测试更危险。桩只活在 _st_run 里，
#    finally 恢复原函数，生产路径碰不到。
#
# ## 每条用例都断言「红了也不会落盘 latest.json」
#
# 这是脚本最核心的不变量（半成品比没有更危险），而 exit 0 / exit 1 抓不到它 ——
# 一个「先写 latest.json 再验签」的实现会让所有负向用例在 exit code 上照旧红，
# 却已经把坏清单留在了 out 里。

_SELF_TEST_VERSION = "0.6.0"
_SELF_TEST_BASE = "https://digitego.cn/download"
# 计数守卫：有人删用例时，「25 条全绿」和「3 条全绿」要能分开
_SELF_TEST_MIN_CASES = 27


def _st_pkg(platform: str) -> str:
    """某平台的产物名 —— 从 PLATFORM_SPEC 求，不另抄一份规则。"""
    return PLATFORM_SPEC[platform][0].format(ver=_SELF_TEST_VERSION)


def _st_sig(version: str, fname: str, ts: int = 1796097381) -> str:
    """造一个**形状正确**的 .sig 内容（= base64(minisign 文本)）。

    签名值是假的，只保证 parse_sig 能解出它该解的字段。
    """
    body = base64.b64encode(b"\x01" * 64).decode()
    text = (
        "untrusted comment: signature from tauri secret key\n"
        f"{body}\n"
        f"trusted comment: timestamp:{ts}\tfile:{fname}\tversion:{version}\n"
        f"{body}\n"
    )
    return base64.b64encode(text.encode()).decode() + "\n"


def _st_repo(root: Path) -> Path:
    """最小仓库骨架：Cargo.toml（版本号唯一事实源）+ tauri.conf.json。"""
    root.mkdir(parents=True, exist_ok=True)
    (root / "Cargo.toml").write_text(
        f'[workspace.package]\nversion = "{_SELF_TEST_VERSION}"\n', encoding="utf-8"
    )
    (root / "tauri.conf.json").write_text(
        '{"plugins": {"updater": {"pubkey": "self-test"}}}', encoding="utf-8"
    )
    return root


def _st_dist(root: Path) -> Path:
    """三平台齐全的产物目录（包是小假文件，不需要真签）。"""
    dist = root / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    for platform, (_tmpl, _keys, need_sig) in PLATFORM_SPEC.items():
        name = _st_pkg(platform)
        (dist / name).write_bytes(b"fake-package-" + platform.encode() + b"\n")
        if need_sig:
            (dist / (name + ".sig")).write_text(
                _st_sig(_SELF_TEST_VERSION, name), encoding="utf-8"
            )
    return dist


def _st_run(
    repo: Path,
    srcs: List[Path],
    out: Path,
    base_url: str,
    verify_fail: set,
    extra: List[str],
) -> Tuple[int, str, List[str]]:
    """在**本进程内**跑一次 main()，verify_sig 换成桩。"""
    calls: List[str] = []

    def stub(_repo_root, _config, sig, target):  # noqa: ANN001
        calls.append(target.name)
        if target.name in verify_fail:
            die(f"{sig.name} 验签失败（{target.name}）：self-test 桩 —— 模拟密码学验签不通过")

    saved = globals()["verify_sig"]
    globals()["verify_sig"] = stub
    buf_o, buf_e = io.StringIO(), io.StringIO()
    argv = [
        "--out",
        str(out),
        "--base-url",
        base_url,
        "--repo-root",
        str(repo),
        "--config",
        "tauri.conf.json",
        "--pub-date",
        "2026-01-01T00:00:00Z",
    ]
    for s in srcs:
        argv += ["--src", str(s)]
    argv += extra
    try:
        with contextlib.redirect_stdout(buf_o), contextlib.redirect_stderr(buf_e):
            try:
                code = main(argv)
            except SystemExit as e:
                code = e.code if isinstance(e.code, int) else 1
    finally:
        globals()["verify_sig"] = saved
    return code, buf_o.getvalue() + buf_e.getvalue(), calls


def _st_lines(text: str, groups) -> bool:
    """每一组子串必须**同时出现在同一行**上（不同组可以在不同行）。

    只查「全文里出现过」是不够的：两个平台各缺一条时，两个词在全文里都
    会出现，但它们是否被**各报了一行**才是判据（漏报那个平台时那个词
    只出现在 listing 里）。
    """
    lines = text.splitlines()
    return all(any(all(sub in ln for sub in grp) for ln in lines) for grp in groups)


def _st_tail(text: str, n: int = 12) -> str:
    lines = [ln for ln in text.strip().splitlines() if ln.strip()]
    return "\n".join("      " + ln for ln in lines[-n:]) or "      （没有输出）"


def self_test() -> int:
    expected_keys = [k for spec in PLATFORM_SPEC.values() for k in spec[1]]
    sig_platforms = {_st_pkg(p) for p, spec in PLATFORM_SPEC.items() if spec[2]}
    rows: List[Tuple[bool, str]] = []

    def record(ok: bool, name: str, detail: str = "") -> bool:
        rows.append((ok, name))
        print(f"{'✅' if ok else '❌'} {name}")
        if not ok and detail:
            print(detail)
        return ok

    def check(name, prepare, expect=None, *, repeat: int = 1, assert_doc=None, assert_out=None):
        """expect=None ⇒ 应绿；expect=[(...)] ⇒ 应红，且每组子串在同一行。"""
        spec = {}
        # ⚠️ 一个 tempdir 要包住整个 repeat —— repeat>1 测的正是「同一个 out 连跑两遍」。
        # 第一版我把 with 放在循环里，第二遍拿到的是已删的路径，用例自己抓到了。
        with tempfile.TemporaryDirectory(prefix="asm-selftest-") as td:
            root = Path(td)
            repo = _st_repo(root / "repo")
            for iteration in range(repeat):
                if iteration == 0:
                    spec = prepare(root, repo)
                out = spec.get("out") or (root / "out")
                tag = "" if repeat == 1 else f"（第 {iteration + 1} 遍）"
                code, text, calls = _st_run(
                    repo,
                    spec["srcs"],
                    out,
                    spec["base_url"],
                    spec["verify_fail"],
                    spec.get("extra", []),
                )
                latest = out / "latest.json"

                if expect is None:
                    if code != 0:
                        return record(False, name + tag, f"      exit={code}，期望绿\n{_st_tail(text)}")
                    if not latest.is_file():
                        return record(
                            False, name + tag, "      exit=0 但 latest.json 没落盘 —— 绿得没有产物"
                        )
                    doc = json.loads(latest.read_text(encoding="utf-8"))
                    never = sig_platforms - set(calls)
                    if never:
                        return record(
                            False,
                            name + tag,
                            f"      验签没被走到：{sorted(never)} —— 这个绿不能算数",
                        )
                    if assert_doc:
                        bad = assert_doc(doc, text)
                        if bad:
                            return record(False, name + tag, "      " + bad)
                    if assert_out:
                        bad = assert_out(out)
                        if bad:
                            return record(False, name + tag, "      " + bad)
                else:
                    if code == 0:
                        return record(False, name + tag, "      exit=0，期望红")
                    if latest.is_file():
                        return record(
                            False, name + tag, "      红了却落了 latest.json —— 半成品比没有更危险"
                        )
                    if not _st_lines(text, expect):
                        return record(
                            False,
                            name + tag,
                            f"      红的原因不对（期望每行同时含 {expect}），很可能红在别处\n"
                            f"{_st_tail(text)}",
                        )
        return record(True, name)

    def check_validate(name, mutate, expect=None):
        """直接测 validate_latest_json —— 生成逻辑和校验逻辑必须分开验。"""
        doc = {
            "version": _SELF_TEST_VERSION,
            "pub_date": "2026-01-01T00:00:00Z",
            "platforms": {
                k: {
                    "signature": _st_sig(_SELF_TEST_VERSION, "legion.msi"),
                    "url": f"{_SELF_TEST_BASE}/legion.msi",
                }
                for k in expected_keys
            },
        }
        mutate(doc)
        buf_o, buf_e = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(buf_o), contextlib.redirect_stderr(buf_e):
            try:
                validate_latest_json(doc, expected_keys)
                code = 0
            except SystemExit as e:
                code = e.code if isinstance(e.code, int) else 1
        text = buf_o.getvalue() + buf_e.getvalue()
        if expect is None:
            return record(
                code == 0,
                name,
                "      baseline 被判红 —— 校验器自己坏了\n" + _st_tail(text),
            )
        if code == 0:
            return record(False, name, "      exit=0，期望红")
        return record(
            _st_lines(text, expect), name, f"      期望每行同时含 {expect}\n{_st_tail(text)}"
        )

    # ── 一、产物收集（判据 1 / 7）──────────────────────────────────────
    def p_missing_mac(root, repo):
        dist = _st_dist(root)
        (dist / _st_pkg("mac")).unlink()
        (dist / (_st_pkg("mac") + ".sig")).unlink()
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_missing_sig(root, repo):
        dist = _st_dist(root)
        (dist / (_st_pkg("win") + ".sig")).unlink()
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_two_missing(root, repo):
        """两个平台同时缺时**必须一次报全**（2026-12-01 run 10322 的教训）。"""
        dist = _st_dist(root)
        for platform in ("mac", "linux"):
            (dist / _st_pkg(platform)).unlink()
            if PLATFORM_SPEC[platform][2]:
                (dist / (_st_pkg(platform) + ".sig")).unlink()
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_zero_byte(root, repo):
        dist = _st_dist(root)
        (dist / _st_pkg("linux")).write_bytes(b"")
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_duplicate(root, repo):
        dist = _st_dist(root)
        dup = root / "dist-dup"
        dup.mkdir()
        shutil.copy(dist / _st_pkg("win"), dup / _st_pkg("win"))
        return {"srcs": [dist, dup], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    # ── 二、下载根地址（判据 8）──────────────────────────────────────
    def p_base_query(root, repo):
        return {
            "srcs": [_st_dist(root)],
            "base_url": _SELF_TEST_BASE + "?v=1",
            "verify_fail": set(),
        }

    def p_base_scheme(root, repo):
        return {
            "srcs": [_st_dist(root)],
            "base_url": "ftp://digitego.cn/download",
            "verify_fail": set(),
        }

    # ── 三、.sig 解析与对账（判据 2 / 4）────────────────────────────
    def p_sig_empty(root, repo):
        dist = _st_dist(root)
        (dist / (_st_pkg("mac") + ".sig")).write_text("", encoding="utf-8")
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_sig_not_b64(root, repo):
        dist = _st_dist(root)
        (dist / (_st_pkg("mac") + ".sig")).write_text("这不是 base64 !!", encoding="utf-8")
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def _write_sig(dist: Path, platform: str, minisign_text: str) -> None:
        (dist / (_st_pkg(platform) + ".sig")).write_text(
            base64.b64encode(minisign_text.encode()).decode() + "\n", encoding="utf-8"
        )

    def p_sig_no_trusted(root, repo):
        dist = _st_dist(root)
        _write_sig(
            dist,
            "mac",
            "untrusted comment: signature from tauri secret key\n"
            + base64.b64encode(b"\x01" * 64).decode()
            + "\n",
        )
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_sig_no_version(root, repo):
        dist = _st_dist(root)
        _write_sig(
            dist,
            "mac",
            "untrusted comment: signature from tauri secret key\n"
            + base64.b64encode(b"\x01" * 64).decode()
            + "\ntrusted comment: timestamp:1\tfile:x\n"
            + base64.b64encode(b"\x02" * 64).decode()
            + "\n",
        )
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def p_sig_stale(root, repo):
        dist = _st_dist(root)
        (dist / (_st_pkg("mac") + ".sig")).write_text(
            _st_sig("0.5.9", _st_pkg("mac")), encoding="utf-8"
        )
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    # ── 四、验签（判据 3，桩代替）──────────────────────────────────
    def p_verify_fail(root, repo):
        return {
            "srcs": [_st_dist(root)],
            "base_url": _SELF_TEST_BASE,
            "verify_fail": {_st_pkg("win")},
        }

    # ── 五、版本号来源（判据 6）──────────────────────────────────────
    def p_multi_version(root, repo):
        (repo / "Cargo.toml").write_text(
            '[workspace.package]\nversion = "0.6.0"\n\n[package]\nname = "x"\nversion = "0.5.9"\n',
            encoding="utf-8",
        )
        return {"srcs": [_st_dist(root)], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    # ── 六、正向（判据 1–9 全过）──────────────────────────────────
    def p_ok(root, repo):
        return {"srcs": [_st_dist(root)], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def a_ok(doc, text):
        if doc.get("version") != _SELF_TEST_VERSION:
            return f"version 不对：{doc.get('version')!r}"
        if sorted(doc.get("platforms", {})) != sorted(expected_keys):
            return f"platforms 键不对：{sorted(doc.get('platforms', {}))}"
        if "notes" in doc:
            return "没有 --notes-file 却写了 notes 字段 —— 空是真实状态，不回填占位值"
        # ⚠️ 上面「platforms 键对不对」那条是**同源**判据：expected_keys 也从
        #    PLATFORM_SPEC 求，表改错了两边一起变，照样绿。下面几行是**独立尺子**：
        #    key 名、包后缀、「必须有签名」全写字面量，不复用那张表。
        #    它才能抓到「Linux 没进 platforms」和「signature 空」这两种真的会让
        #    某个平台的用户永远收不到更新的错。
        linux = doc.get("platforms", {}).get("linux-x86_64")
        if linux is None:
            return "latest.json 没有 linux-x86_64 —— Linux 上 check() 会 Err(TargetNotFound)"
        if not linux.get("url", "").endswith(".deb"):
            return f"linux-x86_64 的 url 不是 deb：{linux.get('url')!r}"
        if not linux.get("signature"):
            return "linux-x86_64 的 signature 空 —— download() 会验签失败"
        return ""

    def p_sig_name_differs(root, repo):
        """mac 的 .sig 记着改名前的名字 —— 合法状态，必须放行（#1319 的回归锁）。"""
        dist = _st_dist(root)
        (dist / (_st_pkg("mac") + ".sig")).write_text(
            _st_sig(_SELF_TEST_VERSION, "legion.app.tar.gz"), encoding="utf-8"
        )
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def a_sig_name_differs(doc, text):
        if "记的包名是" not in text:
            return "缺了『签名后被改过名』的诊断行 —— 它必须打出来，但不能当红灯"
        return ""

    def p_old_pkg_mixed(root, repo):
        dist = _st_dist(root)
        shutil.copy(
            dist / _st_pkg("linux"), dist / PLATFORM_SPEC["linux"][0].format(ver="0.5.9")
        )
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def a_old_pkg_mixed(doc, text):
        bad = [b["url"] for b in doc["platforms"].values() if "0.5.9" in b["url"]]
        return f"url 里混进了旧版本：{bad}" if bad else ""

    def p_out_inside_src(root, repo):
        """out 故意落在 src 里面：第二遍时上一次的产物不能变成这一次的输入。"""
        dist = _st_dist(root)
        return {
            "srcs": [dist],
            "base_url": _SELF_TEST_BASE,
            "verify_fail": set(),
            "out": dist / "out",
        }

    def p_notes(root, repo):
        nf = root / "notes.txt"
        nf.write_text("- 修了 X\n- 改了 Y\n", encoding="utf-8")
        return {
            "srcs": [_st_dist(root)],
            "base_url": _SELF_TEST_BASE,
            "verify_fail": set(),
            "extra": ["--notes-file", str(nf)],
        }

    def a_notes(doc, text):
        want = "- 修了 X\n- 改了 Y"
        if doc.get("notes") != want:
            return f"notes 不对：{doc.get('notes')!r}"
        return ""

    def p_missing_dmg(root, repo):
        """dmg 缺了也要红 —— 官网下载按钮靠它，缺了就是静默消失（#1580）。"""
        dist = _st_dist(root)
        (dist / _st_pkg("mac_dmg")).unlink()
        return {"srcs": [dist], "base_url": _SELF_TEST_BASE, "verify_fail": set()}

    def a_dmg_not_in_latest(doc, text):
        """dmg 是下载附件：latest.json 的 platforms 里不能有它。

        ⚠️ 名字写字面量，不复用 PLATFORM_SPEC —— 表改错时两边一起变就白测了。
        """
        platforms = doc.get("platforms", {})
        bad = [b.get("url", "") for b in platforms.values() if b.get("url", "").endswith(".dmg")]
        if bad:
            return f"latest.json 的 platforms 里混进了 dmg：{bad}"
        for k in ("darwin-aarch64", "darwin-x86_64"):
            url = platforms.get(k, {}).get("url", "")
            if not url.endswith(".app.tar.gz"):
                return f"{k} 的 url 不是 app.tar.gz：{url!r} —— macOS 自动更新用的是它"
        return ""

    def a_dmg_download_only(out: Path):
        """下载附件必须真的落到 out / SHA256SUMS.txt / 压缩包里（不是只有 latest.json 对）。"""
        want = f"legion_{_SELF_TEST_VERSION}_universal.dmg"
        out_file = out / want
        if not out_file.is_file():
            return f"out 里没有 {want} —— 下载附件没落盘"
        # 独立尺子：dmg 走 Apple 公证、不是 Tauri minisign，所以不该有 .dmg.sig
        # （这条抓的是 PLATFORM_SPEC 里 need_sig 被改成 True —— stub 会同源跟着变，assert 不会）
        extras = [p.name for p in out.iterdir() if p.name.endswith(".dmg.sig")]
        if extras:
            return f"out 里出现了 dmg 的 .sig：{extras} —— dmg 不需要也不会被签"
        sums = (out / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
        want_line = f"{sha256_of(out_file)}  {want}"
        if want_line not in sums:
            return f"SHA256SUMS.txt 里没有 `{want}` 的 sha256 行"
        bundle = out / f"legion-update-{_SELF_TEST_VERSION}.tar.gz"
        with tarfile.open(bundle, "r:gz") as tar:
            if want not in tar.getnames():
                return f"压缩包里没有 {want} —— 进了 out 不等于进了包"
        return ""

    print("assemble-update-bundle.py self-test（判据正负样本）\n")

    check("缺 mac 平台", p_missing_mac, [("mac", "缺")])
    check("缺 .sig", p_missing_sig, [("win", "没有 .sig")])
    check("同时缺两个平台 ⇒ 一次报全", p_two_missing, [("mac", "缺"), ("linux", "缺")])
    check("0 字节包", p_zero_byte, [("0 字节",)])
    check("同名重复候选", p_duplicate, [("同名候选",)])
    check("base-url 带 query", p_base_query, [("不能带 query",)])
    check("base-url scheme 错", p_base_scheme, [("必须以 http(s)",)])
    check(".sig 空文件", p_sig_empty, [("空文件",)])
    check(".sig 不是 base64", p_sig_not_b64, [("不是合法 base64",)])
    check(".sig 没有 trusted comment", p_sig_no_trusted, [("没有 trusted comment",)])
    check(".sig 没有 version 字段", p_sig_no_version, [("没有 version 字段",)])
    check(".sig 版本陈旧", p_sig_stale, [("陈旧签名",)])
    check("验签失败（桩）", p_verify_fail, [("验签失败", _st_pkg("win"))])
    check("Cargo.toml 多个版本", p_multi_version, [("多个不同的 version",)])

    check("三平台齐全 ⇒ 出 latest.json", p_ok, assert_doc=a_ok)
    check("sig 记的包名不同 ⇒ 只诊断不判红", p_sig_name_differs, assert_doc=a_sig_name_differs)
    check("混入旧版本包 ⇒ 不该被误取", p_old_pkg_mixed, assert_doc=a_old_pkg_mixed)
    check("out 在 src 内 ⇒ 连跑两遍仍绿", p_out_inside_src, repeat=2)
    check("--notes-file ⇒ notes 落进 JSON", p_notes, assert_doc=a_notes)
    check(
        "macOS dmg 只做下载附件 ⇒ 进 out / SHA256SUMS / 压缩包，不进 latest.json",
        p_ok,
        assert_doc=a_dmg_not_in_latest,
        assert_out=a_dmg_download_only,
    )
    check("缺 macOS dmg ⇒ 红（官网下载按钮不能静默消失）", p_missing_dmg, [("mac_dmg", "缺")])

    # ── 七、validate_latest_json 独立一层 ─────────────────────────
    def m_path(doc):
        doc["platforms"][expected_keys[0]]["signature"] = "download/legion.msi.sig"

    def m_url(doc):
        doc["platforms"][expected_keys[0]]["url"] = "download/legion.msi"

    def m_empty_sig(doc):
        doc["platforms"][expected_keys[0]]["signature"] = ""

    def m_missing_key(doc):
        doc["platforms"].pop(expected_keys[0])

    def m_bad_version(doc):
        doc["version"] = "v0.6"

    check_validate("validate: signature 是路径", m_path, [("看起来是路径",)])
    check_validate("validate: url 是相对路径", m_url, [("url 非法",)])
    check_validate("validate: signature 空", m_empty_sig, [("signature 为空",)])
    check_validate("validate: platforms 少一个 key", m_missing_key, [("platforms 的 key",)])
    check_validate("validate: version 形状不对", m_bad_version, [("version 形状不对",)])
    check_validate("validate: 合法文档放行", lambda doc: None)

    total = len(rows)
    failed = [n for ok, n in rows if not ok]
    print()
    if total < _SELF_TEST_MIN_CASES:
        print(
            f"❌ 只跑了 {total} 条用例，基线 {_SELF_TEST_MIN_CASES} —— 用例被删了？\n"
            "   （「0 条全绿」和「全部通过」长得一样，所以这条计数守卫必须在）"
        )
        return 1
    print(f"{total - len(failed)}/{total} 条按预期")
    return 1 if failed else 0


def main(argv: Optional[List[str]] = None) -> int:
    if argv is None:
        argv = sys.argv[1:]
    # --self-test 在 argparse **之前**分流：它是自证闸门，不该被生产参数的
    # required 拦住（否则 CI 里得给它凑一堆假 --src / --out）。
    if "--self-test" in argv:
        return self_test()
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
