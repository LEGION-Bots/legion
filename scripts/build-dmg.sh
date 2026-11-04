#!/usr/bin/env bash
#
# 打 **Universal macOS dmg**（Intel + Apple Silicon 一个包）。
#
# ## 为什么要有这个脚本
#
# 命令本身不长，但**前置条件和参数都容易漏**，漏了不一定报错、只是产物不对：
#
# | 漏了什么 | 结果 |
# |---|---|
# | 少装一个 rust target | 构建直接失败（这个还好，是响的） |
# | 忘了 `--target universal-apple-darwin` | **静默只打本机架构** —— 产物在，换台机器跑不了 |
# | `tauri.conf.json` 的 `targets` 是 `"all"` | 产出一堆不需要的格式（deb/rpm/app/…） |
#
# ⇒ 判据：**有固定步骤 + 以后还会重做 + 有坑** ⇒ 固化成脚本（AGENTS.md §7.6）。
#
# ## 用法
#
# ```bash
# ./scripts/build-dmg.sh
# ```
#
# ## ⚠️ 构建期间别锁屏
#
# 2026-09-15 踩过：dmg 最后几十秒靠 AppleScript 驱动 Finder 摆图标，
# **锁屏会直接挂住**（不是失败，是卡死在那儿）。
#
# ## ⚠️ 产物是**未签名**的
#
# `tauri.conf.json` 里 `signingIdentity` 是空的 ⇒ 只适合本机自用。
# 要给别人试，得配 Developer ID 证书 + 公证（否则 Gatekeeper 拦，
# `spctl` 报 `rejected, source=no usable signature`）。
#
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# ── 前置：两个 rust target 都得有（universal = 两个架构 lipo 成一个）──
MISSING=()
for t in x86_64-apple-darwin aarch64-apple-darwin; do
  rustup target list --installed | grep -qx "$t" || MISSING+=("$t")
done
if [ ${#MISSING[@]} -gt 0 ]; then
  echo "❌ 缺 rust target：${MISSING[*]}" >&2
  echo "   修法：rustup target add ${MISSING[*]}" >&2
  exit 1
fi

# ── 前置：targets 配的是 dmg（不然会产出一堆不需要的格式）──
TARGETS=$(python3 -c "
import json
print(json.load(open('crates/legion-webui/src-tauri/tauri.conf.json'))['bundle']['targets'])
")
echo "📦 bundle.targets = $TARGETS"

# ── 构建 ──
# ⚠️ `--target universal-apple-darwin` 是**必须的**，漏了会静默只打本机架构。
echo "🔨 开始构建（首次会很久：要编两遍架构 + release 优化）…"
echo "   ⚠️ 构建期间别锁屏（打 dmg 最后一步靠 Finder，锁屏会挂住）"
cd crates/legion-webui
npm run tauri -- build --target universal-apple-darwin

# ── 报告产物（**从磁盘读**，不猜路径）──
cd "$REPO_ROOT"
DMG_DIR="target/universal-apple-darwin/release/bundle/dmg"
echo
echo "✅ 完成"
if [ -d "$DMG_DIR" ]; then
  ls -lh "$DMG_DIR"/*.dmg 2>/dev/null || echo "   ⚠️ $DMG_DIR 里没有 .dmg（构建成功但产物不对？）"
else
  echo "   ⚠️ 没找到 $DMG_DIR —— 检查构建日志"
fi

echo
echo "验收建议（脚本给不了，得人眼看）："
echo "  1. hdiutil attach <dmg> 能挂上"
echo "  2. 卷里 legion.app 双击能起（本机未签名也能起；换机器会被拦）"
echo "  3. lipo -archs <app>/Contents/MacOS/legion 应输出 x86_64 arm64"
