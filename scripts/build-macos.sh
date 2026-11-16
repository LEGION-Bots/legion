#!/usr/bin/env bash
#
# 打 **Universal macOS dmg**（Intel + Apple Silicon 一个包）。
#
# 用法：
#   ./scripts/build-macos.sh                    # release（发版用，慢）
#   ./scripts/build-macos.sh --debug            # debug（dogfood / 临时验证，快）
#   ./scripts/build-macos.sh --skip-frontend    # 复用已有 dist，不重跑前端构建
#
# ⭐ **两种包的区别**（#487，2026-11-16）：
#
# | | release | `--debug` |
# |---|---|---|
# | 给谁 | **用户** | **你自己 dogfood** |
# | BYOK（自定义 provider） | ❌ 关 | ✅ **开** |
# | `DGC_BASE_URL` | ✅ **必须**（没设直接退出） | 可选（不设 ⇒ 只能用 custom provider）|
#
# ⇒ 想打「带 byok 的 dev build」：`./scripts/build-macos.sh --debug`
#    它已经自动带 `--features byok`，不用手动传。
#
# ⚠️ **这个脚本只能在 macOS 上跑**，而且**没法在 CI 里跑**
#    （没有 mac runner，煊本人手动跑 —— 见 #284 讨论）。
#    代价：它坏了没人替你发现。所以每次发版跑完，**把输出贴进 Release 备注**，
#    下一次有人能对照着看是哪一步变了。
#
# ─────────────────────────────────────────────────────────────────────────
# 为什么要有这个脚本（每一步都能静默错，不是「命令长」）
#
# | 漏了什么 | 结果 |
# |---|---|
# | 少装一个 rust target | 构建直接失败（这个还好，是响的） |
# | 忘了 `--target universal-apple-darwin` | **静默只打本机架构** —— 产物在，换台机就跑不了 |
# | 硬编码产物路径 | 设了 `CARGO_TARGET_DIR` 就**找不到产物**（另一份脚本踩过） |
# | 没先跑前端构建 | 打进 dmg 的是**旧 dist** —— 打开是上一版界面 |
# | 构建期间锁屏 | 打 dmg 最后一步靠 Finder，**会挂住** |
#
# ⚠️ 与 `build-windows.sh` **共享同一套骨架**，改一处记得对一下另一边。
# ─────────────────────────────────────────────────────────────────────────
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

MODE="release"
SKIP_FRONTEND=0
for arg in "$@"; do
  case "$arg" in
    --debug)         MODE="debug" ;;
    --skip-frontend) SKIP_FRONTEND=1 ;;
    -h|--help)       sed -n '2,24p' "$0" | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：$arg（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 前置 1：必须在这台是 macOS ──────────────────────────────────────────
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"
case "$HOST_TRIPLE" in
  *-apple-darwin) ;;
  *) echo "❌ 这个脚本只能在 macOS 上跑（当前 host = $HOST_TRIPLE）" >&2
     echo "   Windows 用 ./scripts/build-windows.sh" >&2
     exit 1 ;;
esac
echo "🍎 host = $HOST_TRIPLE"

# ── 前置 2：两个 rust target 都得有（universal = 两个架构 lipo 成一个）──
MISSING=()
for t in x86_64-apple-darwin aarch64-apple-darwin; do
  rustup target list --installed | grep -qx "$t" || MISSING+=("$t")
done
if [ ${#MISSING[@]} -gt 0 ]; then
  echo "❌ 缺 rust target：${MISSING[*]}" >&2
  echo "   修法：rustup target add ${MISSING[*]}" >&2
  exit 1
fi

# ── 前置 3：依赖就位 ────────────────────────────────────────────────────
if [ ! -d crates/legion-webui/node_modules ]; then
  echo "❌ crates/legion-webui/node_modules 不存在" >&2
  echo "   修法：cd crates/legion-webui && npm ci" >&2
  exit 1
fi

# ── 前置 4：DGC_BASE_URL（**会焊进二进制**，issue #575）─────────────────
# 与 `build-windows.sh` 逐字同源 —— 两边共享同一套骨架，改一处记得对一下另一边。
#
# `option_env!("DGC_BASE_URL")` 是**编译期**从构建进程环境里抓的 ⇒ 不传就编成
# `None`，包启动即 `NoBaseUrl`，且**静默失败**（不报错、不警告）。
#
# ⚠️⚠️ **release 模式不从 `.env` 兜底**：`.env` 是 dev 环境（`127.0.0.1`），
# 照抄进 release 包 ⇒ 发出去的包只能连开发者本机。
#
# 用法：DGC_BASE_URL=https://digitego.cn ./scripts/build-macos.sh
DGC_BASE_URL="${DGC_BASE_URL:-}"
if [ -z "$DGC_BASE_URL" ] && [ "$MODE" = "debug" ]; then
  if [ -f "$REPO_ROOT/.env" ]; then
    DGC_BASE_URL="$(grep -E '^DGC_BASE_URL=' "$REPO_ROOT/.env" | head -1 | cut -d= -f2- | tr -d "\"'\r")"
    [ -n "$DGC_BASE_URL" ] && echo "⚠️  debug 模式：DGC_BASE_URL 取自 .env（$DGC_BASE_URL）"
  fi
fi
if [ -z "$DGC_BASE_URL" ]; then
  # ⚠️⚠️ **只有 release 强制**（2026-11-16 改，#487）
  #
  # 判据是「这个包给谁」：
  #
  # | 包 | 谁跑 | 需要 DGC_BASE_URL 吗 |
  # |---|---|---|
  # | release | **给用户的** | ✅ 必须 —— 没有它登录页一开就 NoBaseUrl |
  # | `--debug` | **你自己 dogfood** | ❌ 不需要 —— 可以用 providers.toml 里的 custom 跑，不登录 dgc |
  #
  # ⚠️ 改之前 debug 也被强制 ⇒ `.env` 退役后（`DGC_BASE_URL` 不再从那儿来）
  #    等于「debug 包打不出来」，而那正是煊日常 dogfood 用的包。
  if [ "$MODE" = "debug" ]; then
    echo "⚠️  debug 包不焊 DGC_BASE_URL —— 这个包**只能用 providers.toml 里的 custom provider**"
    echo "⚠️    登录页 / 云端模型在这个包里用不了（要测登录请带上 DGC_BASE_URL 重打）"
  else
    echo "❌ DGC_BASE_URL 没设 —— 它会被焊进二进制，不设打出来的包启动即 NoBaseUrl" >&2
    echo "   用法：DGC_BASE_URL=https://digitego.cn $0" >&2
    exit 1
  fi
fi
# `normalize_base_url` 只 trim 尾斜杠，**不处理 /v1** ⇒ 带 /v1 会拼出 /v1/v1/auth/login
case "$DGC_BASE_URL" in
  */v1|*/v1/)
    echo "❌ DGC_BASE_URL 不能带 /v1（当前：$DGC_BASE_URL）" >&2
    exit 1 ;;
esac
export DGC_BASE_URL
echo "🔑 DGC_BASE_URL = $DGC_BASE_URL"

# ── 前置 5：前端产物 ────────────────────────────────────────────────────
if [ "$SKIP_FRONTEND" -eq 1 ]; then
  echo "⏭  跳过前端构建（--skip-frontend）"
  if [ ! -f crates/legion-webui/dist/index.html ]; then
    echo "❌ --skip-frontend 但 dist/index.html 不存在，没法打包" >&2
    exit 1
  fi
else
  echo "🏗  前端构建…"
  ( cd crates/legion-webui && npm run build )
fi

# ── 找 tauri CLI：优先直接用 node 调，绕开 .bin ────────────────────────
# ⚠️ 绝对路径：下面会在 subshell 里 cd，相对路径会失效。
TAURI_JS="$REPO_ROOT/crates/legion-webui/node_modules/@tauri-apps/cli/tauri.js"
if [ ! -f "$TAURI_JS" ]; then
  echo "❌ 找不到 $TAURI_JS" >&2
  echo "   修法：cd crates/legion-webui && npm ci" >&2
  exit 1
fi
TAURI() { node "$TAURI_JS" "$@"; }
echo "🔧 tauri CLI = $(TAURI --version 2>&1 | tail -1)"

# ── 构建 ────────────────────────────────────────────────────────────────
# ⚠️ `--target universal-apple-darwin` 是**必须的**，漏了会静默只打本机架构。
# ⚠️ `--config` 把 beforeBuildCommand 清空：前端上面已经构建过了。
ARGS=(build --target universal-apple-darwin --config '{"build":{"beforeBuildCommand":""}}')
[ "$MODE" = "debug" ] && ARGS+=(--debug)

# ⭐ **BYOK（自带 key）只在 debug 包里开** —— #487
#
# ⚠️ 判据是「这个包给谁」，不是「优化级别」：
#
# | 包 | 给谁 | BYOK |
# |---|---|---|
# | `--debug` | **你自己 dogfood**（拿 magpie / 自己的网关测） | ✅ 开 |
# | release | **给用户的** | ❌ 关（煊 2026-11-16：「release 要关闭 byok」）|
#
# ⚠️ 别用 `debug_assertions` 判：`tauri build --debug` 的 dev=false，
#    但两种构建的优化级别不同，跟「给不给用户」是两件事。
if [ "$MODE" = "debug" ]; then
  ARGS+=(--features byok)
fi

echo
echo "🔨 开始构建（mode=$MODE）…"
echo "   ⚠️ 首次会很久（要编两遍架构 + release 优化）"
echo "   ⚠️ 构建期间别锁屏（打 dmg 最后一步靠 Finder，锁屏会挂住）"
( cd crates/legion-webui && TAURI "${ARGS[@]}" )

# ── 报告产物：**从 cargo 问，不猜路径** ─────────────────────────────────
# ⚠️ 上一版硬编码 `target/universal-apple-darwin/release/bundle/dmg`，
#    一旦设了 CARGO_TARGET_DIR 就静默报「没找到产物」。
TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
DMG_DIR="$TARGET_DIR/universal-apple-darwin/$MODE/bundle/dmg"

echo
echo "✅ 构建完成"
echo "   target_directory = $TARGET_DIR"
if [ -d "$DMG_DIR" ]; then
  ls -lht "$DMG_DIR"/*.dmg 2>/dev/null | head -3 || echo "   ⚠️ $DMG_DIR 里没有 .dmg（构建成功但产物不对？）"
else
  echo "   ⚠️ 没找到 $DMG_DIR —— 检查构建日志"
fi

echo
echo "验收建议（脚本给不了，得人眼看）："
echo "  1. hdiutil attach <dmg> 能挂上"
echo "  2. 卷里 legion.app 双击能起（本机未签名也能起；换机器会被拦）"
echo "  3. lipo -archs <app>/Contents/MacOS/legion 应输出 x86_64 arm64"
echo
echo "⚠️ 要给别人试，得配 Developer ID 证书 + 公证（否则 Gatekeeper 拦，"
echo "   spctl 报 rejected, source=no usable signature）"
