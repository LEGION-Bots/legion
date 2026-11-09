#!/usr/bin/env bash
#
# 打 **Windows 安装包**（msi）。
#
# 用法：
#   ./scripts/build-windows.sh              # release（发版用，慢）
#   ./scripts/build-windows.sh --debug      # debug（临时验证，快）
#   ./scripts/build-windows.sh --skip-frontend   # 复用已有 dist，不重跑前端构建
#
# ─────────────────────────────────────────────────────────────────────────
# 为什么要有这个脚本（不是「命令长」的问题，是**每一步都能静默错**）
#
# | 漏了什么 | 结果 |
# |---|---|
# | 没先跑前端构建 | 打进安装包的是**旧 dist** —— 装出来是上一版界面 |
# | 硬编码产物路径 | 一旦设了 `CARGO_TARGET_DIR` 就**找不到产物**（本机就是 F:\rust-target） |
# | `--bundles msi` 没显式给 | 会去读 `tauri.conf.json` 的 `targets`，而它只写了 `dmg`（macOS） |
# | 用 `npm run tauri` | `node_modules/.bin` 一缺就 `'tauri' is not recognized`（本机实测缺） |
#
# ⚠️ 这个脚本是 **Windows 专用**（煊拍板：每个平台一个脚本，不纠结跨平台）。
#    macOS 那份在 `build-macos.sh`，两边**共享同一套骨架**，改一处记得对一下另一边。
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
    -h|--help)       sed -n '2,20p' "$0" | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：$arg（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 前置 1：必须在这台是 Windows ────────────────────────────────────────
# 判据不看 `uname` 猜，看 rustc 报的真实 host —— Git Bash / MSYS 的 uname 五花八门。
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"
case "$HOST_TRIPLE" in
  *-windows-*) ;;
  *) echo "❌ 这个脚本只能在 Windows 上跑（当前 host = $HOST_TRIPLE）" >&2
     echo "   macOS 用 ./scripts/build-macos.sh" >&2
     exit 1 ;;
esac
echo "🪟 host = $HOST_TRIPLE"

# ── 前置 2：依赖就位 ────────────────────────────────────────────────────
if [ ! -d crates/legion-webui/node_modules ]; then
  echo "❌ crates/legion-webui/node_modules 不存在" >&2
  echo "   修法：cd crates/legion-webui && npm ci" >&2
  exit 1
fi

# ── 前置 3：前端产物 ────────────────────────────────────────────────────
# ⚠️ 「构建成功」不等于「打进去的是新界面」。这里显式拦一道。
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
# 实测本机 node_modules/.bin 缺失（`vite` / `tauri` 都找不到），
# 但 @tauri-apps/cli/tauri.js 本身是好的 ⇒ 直接 node 调最稳。
# ⚠️ 必须是**绝对路径**：下面会在 subshell 里 `cd crates/legion-webui`，
#    相对路径在那里就失效了（写完先自己踩了一次）。
TAURI_JS="$REPO_ROOT/crates/legion-webui/node_modules/@tauri-apps/cli/tauri.js"
if [ ! -f "$TAURI_JS" ]; then
  echo "❌ 找不到 $TAURI_JS" >&2
  echo "   修法：cd crates/legion-webui && npm ci" >&2
  exit 1
fi
TAURI() { node "$TAURI_JS" "$@"; }
echo "🔧 tauri CLI = $(TAURI --version 2>&1 | tail -1)"

# ── 构建 ────────────────────────────────────────────────────────────────
# ⚠️ `--bundles msi` 必须显式给：tauri.conf.json 的 targets 只写了 `dmg`（macOS），
#    不覆盖的话 Windows 上打不出东西。
# ⚠️ `--config` 把 beforeBuildCommand 清空：前端上面已经构建过了，
#    再跑一次会因为 `.bin/vite` 缺失而失败，且浪费时间。
ARGS=(build --bundles msi --config '{"build":{"beforeBuildCommand":""}}')
[ "$MODE" = "debug" ] && ARGS+=(--debug)

echo
echo "🔨 开始构建（mode=$MODE）…"
echo "   release 首次会很久（lto=thin / codegen-units=1）；调试请加 --debug"
( cd crates/legion-webui && TAURI "${ARGS[@]}" )

# ── 报告产物：**从 cargo 问，不猜路径** ─────────────────────────────────
# ⚠️ 上一版 `build-dmg.sh` 硬编码 `target/<triple>/release/bundle/...`，
#    一旦设了 CARGO_TARGET_DIR（本机 F:\rust-target）就会静默报「没找到产物」。
#    `cargo metadata` 是唯一权威来源。
TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
  | python -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
MSI_DIR="$TARGET_DIR/$MODE/bundle/msi"

echo
echo "✅ 构建完成"
echo "   target_directory = $TARGET_DIR"
if [ -d "$MSI_DIR" ]; then
  # 只列最近 3 个，别把历史产物全刷出来
  ls -lht "$MSI_DIR"/*.msi 2>/dev/null | head -3 || echo "   ⚠️ $MSI_DIR 里没有 .msi"
else
  echo "   ⚠️ 没找到 $MSI_DIR —— 检查构建日志"
fi

echo
echo "验收建议（脚本给不了，得人眼看）："
echo "  1. 双击 msi 能装、能卸载"
echo "  2. 装完从开始菜单启动，界面是新版（不是旧 dist）"
echo "  3. 右键 exe → 属性 → 详细信息，版本号应等于 Cargo.toml 的版本"
