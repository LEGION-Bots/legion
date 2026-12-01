#!/usr/bin/env python3
"""用**客户端会信任的那把 pubkey** 验一个 updater 的 .sig。

用法：

    python3 scripts/verify-updater-sig.py \
        --config crates/legion-webui/src-tauri/tauri.conf.json \
        --sig    dist/legion_0.6.0_universal.app.tar.gz.sig \
        --file   dist/legion_0.6.0_universal.app.tar.gz

退出码：0 = 签名有效；1 = 无效 / 缺东西（任何一条不等于 0 都算红）。

## 为什么需要它（不是「多此一举的二次检查」）

Tauri 的 bundler 在签名时**会**比对私钥和 `plugins > updater > pubkey`，
二进制里能看到那条文案：

    The updater secret key from `TAURI_SIGNING_PRIVATE_KEY` does not match the
    public key from `plugins > updater > pubkey`. If you are not rotating keys,
    this means your configuration is wrong and won't be accepted at runtime
    when performing update.

但那条是**日志**，不是退出码：构建照样能绿、`.sig` 照样产出。
一旦 secret 里的私钥和焊进二进制的 pubkey 不是同一把，后果是**所有用户
的自动更新永久失败，而构建永远是绿的** —— 从日志里一行红字看不出来。

所以这里不看日志，直接拿 pubkey 验字节。

## 为什么自己实现 ed25519

CI 机器上不保证有 `minisign`、也不保证有 `cryptography`。纯标准库
（`base64` / `hashlib`）实现 RFC 8032 的 verify 只要 80 行，比引一个
依赖便宜。**只做 verify，不做 sign。**

## 两种签名标识（2026-12-01 实测，踩过）

| 标识 | 含义 |
|---|---|
| `Ed` | 直接对原文签名 |
| `ED` | 先 Blake2b-512 预哈希，再签哈希 |

🔴 **pubkey 那行永远是 `Ed`，签名那行可能是 `ED`** ——
不能拿 pubkey 的标识去解签名（第一次就是栽在这上面，正向案例验不过）。
"""

import argparse
import base64
import hashlib
import json
import sys

# ── ed25519（RFC 8032）──
p = 2**255 - 19
d = -121665 * pow(121666, p - 2, p) % p
I = pow(2, (p - 1) // 4, p)
L = 2**252 + 27742317777372353535851937790883648493


def xrecover(y):
    xx = (y * y - 1) * pow(d * y * y + 1, p - 2, p) % p
    x = pow(xx, (p + 3) // 8, p)
    if (x * x - xx) % p != 0:
        x = x * I % p
    if x % 2 != 0:
        x = p - x
    return x


By = 4 * pow(5, p - 2, p) % p
B = (xrecover(By) % p, By % p, 1, xrecover(By) * By % p)


def _add(P, Q):
    x1, y1, z1, t1 = P
    x2, y2, z2, t2 = Q
    a = (y1 - x1) * (y2 - x2) % p
    b = (y1 + x1) * (y2 + x2) % p
    c = t1 * 2 * d * t2 % p
    dd = z1 * 2 * z2 % p
    e, f, g, h = b - a, dd - c, dd + c, b + a
    return (e * f % p, g * h % p, f * g % p, e * h % p)


def _mul(P, e):
    Q = (0, 1, 1, 0)
    while e > 0:
        if e & 1:
            Q = _add(Q, P)
        P = _add(P, P)
        e >>= 1
    return Q


def _decodepoint(s):
    if len(s) != 32:
        raise ValueError("point 必须是 32 字节")
    y = int.from_bytes(s, "little") & ((1 << 255) - 1)
    x = xrecover(y)
    if (x & 1) != (s[31] >> 7):
        x = p - x
    if (y * y - x * x - 1 - d * x * x * y * y) % p != 0:
        raise ValueError("点不在曲线上")
    return (x, y, 1, x * y % p)


def _encodepoint(P):
    x, y, z, t = P
    zi = pow(z, p - 2, p)
    x, y = x * zi % p, y * zi % p
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


def ed25519_verify(msg, sig, pk):
    if len(sig) != 64 or len(pk) != 32:
        return False
    S = int.from_bytes(sig[32:], "little")
    if S >= L:
        return False
    try:
        R = _decodepoint(sig[:32])
        A = _decodepoint(pk)
    except ValueError:
        return False
    h = int.from_bytes(hashlib.sha512(sig[:32] + pk + msg).digest(), "little") % L
    return _encodepoint(_mul(B, S)) == _encodepoint(_add(R, _mul(A, h)))


# ── minisign / Tauri 格式 ──


def parse_pubkey(text):
    """从 tauri.conf.json 的 pubkey 字符串解出 (key_id, pk)。

    ⚠️ `plugins.updater.pubkey` 里存的是**整个 .pub 文件文本的 base64**，
    不是 `RWQ…` 那一行本身（2026-12-01 实测：152 个字符、0 个换行）。
    解一层之后才是 minisign 的两行：

        untrusted comment: minisign public key: 6AB5796B738107C0
        RWQAB4Fza3m1aiXKsiLmwfCD2TD2eF0CluoyQFfNuYDIhb0uxv2c0bN3

    🔴 少解这一层，**每一个输入都会被判 INVALID** —— 而「全红」看起来像
    「验签器工作正常」，负向对照也照样红，最难发现。所以正向案例必须先过。
    """
    lines = [l for l in text.splitlines() if l.strip()]
    if len(lines) < 2:
        # 单行 ⇒ 套了一层 base64，先解开
        try:
            inner = base64.b64decode(lines[-1], validate=True).decode("utf-8", "replace")
        except Exception as e:
            raise ValueError(f"单行 pubkey 解 base64 失败（{e}）")
        lines = [l for l in inner.splitlines() if l.strip()]
        if len(lines) < 2:
            raise ValueError(
                "解一层之后仍少于 2 行（期望 untrusted comment + RWQ… 两行），"
                f"拿到的是 {lines!r}"
            )
    blob = base64.b64decode(lines[-1], validate=True)
    if blob[:2] != b"Ed":
        raise ValueError(f"pubkey 算法标识不是 Ed 而是 {blob[:2]!r}")
    return blob[2:10], blob[10:42]


def parse_sig(path):
    # ⚠️ 所有 b64decode 都带 validate=True。
    #    默认 `validate=False` 会**丢掉非字母表字符再解码** ⇒ 在 .sig 尾部
    #    追加一段垃圾（比如 "AAAA"）仍然能解出原来那份签名，验签照样 VALID。
    #    这不会伪造签名（真验的还是原字节），但会让「签名文件被动过」这件事
    #    静默消失 —— 2026-12-01 的负向对照就是这么红的（本该红，结果绿）。
    raw = open(path, "r", encoding="utf-8", errors="replace").read().strip()
    lines = [l for l in raw.splitlines() if l.strip()]
    if len(lines) == 1:
        # Tauri 的写法：整个 .sig 文件是「4 行文本」的 base64
        lines = [l for l in base64.b64decode(raw, validate=True).decode().splitlines() if l.strip()]
    if len(lines) != 4:
        raise ValueError(f"签名文件应为 4 行，实际 {len(lines)} 行")
    blob = base64.b64decode(lines[1], validate=True)
    alg = blob[:2].decode("ascii", "replace")
    if alg not in ("Ed", "ED"):
        raise ValueError(f"未知签名算法 {alg!r}")
    tc = lines[2]
    if not tc.startswith("trusted comment: "):
        raise ValueError("第 3 行不是 trusted comment")
    return alg, blob[2:10], blob[10:74], tc[len("trusted comment: "):], base64.b64decode(lines[3], validate=True)


def main():
    ap = argparse.ArgumentParser(description="用 tauri.conf.json 的 pubkey 验 updater .sig")
    ap.add_argument("--config", required=True, help="tauri.conf.json 路径")
    ap.add_argument("--sig", required=True, help=".sig 文件")
    ap.add_argument("--file", required=True, help="被签的产物（.app.tar.gz 等）")
    ap.add_argument("--quiet", action="store_true")
    a = ap.parse_args()

    def fail(msg):
        print(f"RESULT=INVALID  原因={msg}")
        return 1

    # ── 取 pubkey（fail-closed：缺了就红，不许「跳过」）──
    try:
        conf = json.load(open(a.config, encoding="utf-8"))
        pubkey_text = conf["plugins"]["updater"]["pubkey"]
    except Exception as e:
        return fail(f"读不到 {a.config} 的 plugins.updater.pubkey（{e}）")
    if not pubkey_text or not pubkey_text.strip():
        return fail("tauri.conf.json 里的 pubkey 是空的")

    try:
        keyid_pub, pk = parse_pubkey(pubkey_text)
    except Exception as e:
        return fail(f"pubkey 解析失败（{e}）")

    try:
        alg, keyid_sig, sig, tc_text, gsig = parse_sig(a.sig)
    except Exception as e:
        return fail(f"签名解析失败（{e}）")

    if keyid_pub != keyid_sig:
        return fail(
            f"key id 不匹配：config 里是 {keyid_pub.hex()}，签名用的是 {keyid_sig.hex()}"
            " ⇒ 私钥和焊进二进制的 pubkey 不是同一把，客户端会永远收不到更新"
        )

    try:
        raw = open(a.file, "rb").read()
    except Exception as e:
        return fail(f"读不到被签产物 {a.file}（{e}）")
    # Ed = 直接签原文；ED = 先 Blake2b-512 预哈希再签
    msg = raw if alg == "Ed" else hashlib.blake2b(raw, digest_size=64).digest()
    if not ed25519_verify(msg, sig, pk):
        return fail(f"文件内容签名不匹配（{a.file}）")

    # trusted comment 的全局签名：sig(64) || trusted_comment(无前缀)
    gmsg = sig + tc_text.encode()
    if not ed25519_verify(gmsg, gsig, pk) and not ed25519_verify(
        hashlib.blake2b(gmsg, digest_size=64).digest(), gsig, pk
    ):
        return fail("trusted comment 的签名不匹配")

    if not a.quiet:
        print(
            f"RESULT=VALID  alg={alg}  key_id={keyid_pub.hex()}  "
            f"trusted=[{tc_text}]  file={a.file} ({len(raw)} B)"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
