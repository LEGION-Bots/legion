#!/usr/bin/env bash
#
# 打 **Linux 安装包**（AppImage）。
#
# 用法：
#   ./scripts/build-linux.sh              # release（发版用，慢）
#   ./scripts/build-linux.sh --debug      # debug（临时验证，快）
#   ./scripts/build-linux.sh --skip-frontend   # 复用已有 dist，不重跑前端构建
#
# ⭐ **为什么是 AppImage（煊 2026-11-30 拍板）**：
#   AppImage 是**单文件、免安装、双击即跑**的格式 —— 跟 msi / dmg 对齐，
#   不需要 root、不需要挑发行版包管理器。deb 要按 Ubuntu 版本编、rpm 要按
#   Fedora 编，一个 AppImage 能覆盖大多数 x86_64 桌面。
#
# ─────────────────────────────────────────────────────────────────────────
# 为什么要有这个脚本（不是「命令长」的问题，是**每一步都能静默错**）
#
# | 漏了什么 | 结果 |
# |---|---|
# | 没先跑前端构建 | 打进安装包的是**旧 dist** —— 装出来是上一版界面 |
# | 硬编码产物路径 | 一旦设了 `CARGO_TARGET_DIR` 就**找不到产物** |
# | `--bundles appimage` 没显式给 | 跟着 `tauri.conf.json` 的 `targets` 走（当前 `all`）⇒ 以后一改配置，产物格式就**悄悄变了** |
# | 用 `npm run tauri` | `node_modules/.bin` 一缺就 `'tauri' is not recognized` |
# | **没传 `DGC_BASE_URL`** | 它**焊进二进制**；不传就编成 `None`，包启动即 `NoBaseUrl` —— 且**静默失败**（issue #575） |
# | **丢了 `--features byok`** | `providers.toml` 完全不生效，界面还说「这个版本不含 BYOK」 |
# | **没有 `patchelf`** | AppImage 打包阶段（linuxdeploy 改写 rpath）炸，报错指向 ELF，看不出真因 |
# | **没有 FUSE 又没 `APPIMAGE_EXTRACT_AND_RUN=1`** | linuxdeploy 的 AppImage 起不来（`failed to load libfuse`）——容器里默认就是这样 |
#
# ⚠️ 这个脚本是 **Linux 专用**（煊拍板：每个平台一个脚本，不纠结跨平台）。
#    Windows 在 `build-windows.sh`，macOS 在 `build-macos.sh`，三份**共享同一套骨架**，
#    改一处记得对一下另外两份。
# ─────────────────────────────────────────────────────────────────────────
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# ── 每个 worktree 独占的 cargo target（issue #740）──────────────
# 不接的话打包产物会写**共享根** —— 有可能拿到别的 worktree 编的二进制。
# 本脚本后面的产物路径本来就用 `cargo metadata` 问（不硬编码），
# 所以分层对它透明。
. "$REPO_ROOT/scripts/cargo-target-dir.sh"
if [ "${LEGION_TARGET_SPLIT:-0}" = "1" ]; then
  printf '  cargo target = %s（本 worktree 独占，#740）\n' "$CARGO_TARGET_DIR"
fi

MODE="release"
SKIP_FRONTEND=0
for arg in "$@"; do
  case "$arg" in
    --debug)         MODE="debug" ;;
    --skip-frontend) SKIP_FRONTEND=1 ;;
    -h|--help)       sed -n '2,35p' "$0" | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：$arg（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 前置 1：必须在这台是 Linux ──────────────────────────────────────────
# 判据不看 `uname` 猜，看 rustc 报的真实 host。
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"
case "$HOST_TRIPLE" in
  *-linux-*) ;;
  *) echo "❌ 这个脚本只能在 Linux 上跑（当前 host = $HOST_TRIPLE）" >&2
     echo "   Windows 用 ./scripts/build-windows.sh，macOS 用 ./scripts/build-macos.sh" >&2
     exit 1 ;;
esac
echo "🐧 host = $HOST_TRIPLE"

# ── 前置 2：tauri 的**系统库**（linux 独有，windows/macos 没这一步）──────
# 少了它们 `cargo build` 会在 `wry` / `tao` 的 build script 里炸，
# 而报错信息指向 pkg-config，看不出真因 ⇒ 这里提前拦。
#
# 判据用 `pkg-config --exists` 而不是「apt 装了没」：真正被 build script 问到的是
# pkg-config 的 .pc 文件，装了 dev 包但 .pc 不在 PATH 里照样炸。
MISSING_PKGS=()
for pc in webkit2gtk-4.1 gtk+-3.0 librsvg-2.0; do
  pkg-config --exists "$pc" 2>/dev/null || MISSING_PKGS+=("$pc")
done
if [ "${#MISSING_PKGS[@]}" -gt 0 ]; then
  echo "❌ 缺 tauri 的 linux 系统库：${MISSING_PKGS[*]}" >&2
  echo "   修法（Debian/Ubuntu）：" >&2
  echo "     sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev patchelf" >&2
  echo "   或直接用 CI 镜像 ci/Dockerfile（已预装）" >&2
  exit 1
fi
echo "📚 系统库齐全（webkit2gtk-4.1 / gtk+-3.0 / librsvg-2.0）"

# `patchelf` 只在**打包阶段**用（linuxdeploy 改写 rpath 时），编译阶段不需要 ——
# 所以缺了它只会在最后一步炸，前面几十分钟全白跑。提前拦。
if ! command -v patchelf >/dev/null 2>&1; then
  echo "❌ 找不到 patchelf —— AppImage 打包阶段要用它改写 rpath" >&2
  echo "   修法：sudo apt-get install -y patchelf" >&2
  exit 1
fi
echo "🔩 patchelf = $(patchelf --version 2>&1 | head -1)"

# ── 前置 3：依赖就位 ────────────────────────────────────────────────────
if [ ! -d crates/legion-webui/node_modules ]; then
  echo "❌ crates/legion-webui/node_modules 不存在" >&2
  echo "   修法：cd crates/legion-webui && npm ci" >&2
  exit 1
fi

# ── 前置 4：DGC_BASE_URL（**会焊进二进制**，issue #575）─────────────────
# 与 `build-macos.sh` 逐字同源 —— 三份共享同一套骨架。
#
# `option_env!("DGC_BASE_URL")` 是**编译期**从构建进程环境里抓的 ⇒ 不传就编成
# `None`，包启动即 `NoBaseUrl`，且**静默失败**（不报错、不警告）。
#
# ⚠️⚠️ **release 模式不从 `.env` 兜底**：`.env` 是 dev 环境（`127.0.0.1`），
# 照抄进 release 包 ⇒ 发出去的包只能连开发者本机。
#
# 用法：DGC_BASE_URL=https://digitego.cn ./scripts/build-linux.sh
DGC_BASE_URL="${DGC_BASE_URL:-}"
if [ -z "$DGC_BASE_URL" ] && [ "$MODE" = "debug" ]; then
  if [ -f "$REPO_ROOT/.env" ]; then
    DGC_BASE_URL="$(grep -E '^DGC_BASE_URL=' "$REPO_ROOT/.env" | head -1 | cut -d= -f2- | tr -d "\"'\\r")"
    [ -n "$DGC_BASE_URL" ] && echo "⚠️  debug 模式：DGC_BASE_URL 取自 .env（$DGC_BASE_URL）"
  fi
fi
if [ -z "$DGC_BASE_URL" ]; then
  # ⚠️⚠️ **只有 release 强制**（2026-11-16 改，#487）
  if [ "$MODE" = "debug" ]; then
    echo "⚠️  debug 包不焊 DGC_BASE_URL —— 这个包**只能用 providers.toml 里的 custom provider**"
    echo "⚠️    登录页 / 云端模型在这个包里用不了（要测登录请带上 DGC_BASE_URL 重打）"
  else
    echo "❌ DGC_BASE_URL 没设 —— 它会被焊进二进制，不设打出来的包启动即 NoBaseUrl" >&2
    echo "   用法：DGC_BASE_URL=https://digitego.cn $0" >&2
    echo "   ⚠️ release 模式**故意不从 .env 兜底**：.env 里的 127.0.0.1 是 dev 地址" >&2
    exit 1
  fi
fi
# `normalize_base_url` 只做 trim + trim 尾斜杠，**不处理 /v1**
# ⇒ 带 /v1 会拼出 /v1/v1/auth/login
case "$DGC_BASE_URL" in
  */v1|*/v1/)
    echo "❌ DGC_BASE_URL 不能带 /v1（当前：$DGC_BASE_URL）" >&2
    echo "   代码只 trim 尾斜杠，会拼出 /v1/v1/auth/login" >&2
    exit 1 ;;
esac
export DGC_BASE_URL
[ -n "$DGC_BASE_URL" ] && echo "🔑 DGC_BASE_URL = $DGC_BASE_URL"

# ── 前置 5：前端产物 ────────────────────────────────────────────────────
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
# ⚠️ 必须是**绝对路径**：下面会在 subshell 里 `cd crates/legion-webui`。
TAURI_JS="$REPO_ROOT/crates/legion-webui/node_modules/@tauri-apps/cli/tauri.js"
if [ ! -f "$TAURI_JS" ]; then
  echo "❌ 找不到 $TAURI_JS" >&2
  echo "   修法：cd crates/legion-webui && npm ci" >&2
  exit 1
fi
TAURI() { node "$TAURI_JS" "$@"; }
echo "🔧 tauri CLI = $(TAURI --version 2>&1 | tail -1)"

# ── FUSE：打包阶段要跑 linuxdeploy 的 AppImage ─────────────────────────
# tauri 的 appimage bundler 会下载 `linuxdeploy-x86_64.AppImage` 来收集依赖，
# 跑 AppImage 需要 FUSE —— 容器里通常没有 `/dev/fuse`。
# `APPIMAGE_EXTRACT_AND_RUN=1` 是官方逃生口：解包到临时目录运行，不走 FUSE。
# ⚠️ 不设它、又没有 FUSE 时，报错是 `failed to load libfuse`，
#    跟「打包失败」看起来是一回事，但根因完全不同。
if [ -e /dev/fuse ] && command -v fusermount >/dev/null 2>&1; then
  echo "🔗 FUSE 可用（/dev/fuse 在）"
else
  echo "🧯 没检测到可用 FUSE ⇒ 设 APPIMAGE_EXTRACT_AND_RUN=1（解包运行，不走 FUSE）"
  export APPIMAGE_EXTRACT_AND_RUN=1
fi

# ── 构建 ────────────────────────────────────────────────────────────────
# ⚠️ `--bundles appimage` 必须显式给：不给就跟着 `tauri.conf.json` 的 `targets` 走
#    （当前是 `all`）⇒ 哪天配置改成别的，产物格式就**悄悄变了**，而脚本一声不响。
#    当前只出 AppImage：deb 要按发行版版本编，一个 AppImage 覆盖大多数 x86_64 桌面。
# ⚠️ `--config` 把 beforeBuildCommand 清空：前端上面已经构建过了，
#    再跑一次会因为 `.bin/vite` 缺失而失败，且浪费时间。
ARGS=(build --bundles appimage --config '{"build":{"beforeBuildCommand":""}}')
[ "$MODE" = "debug" ] && ARGS+=(--debug)

# ⭐⭐ **BYOK（自带 key）在两种包里都开** —— #487 / 2026-11-18 修订
# `providers.toml` **读不读**（功能）一律开；界面**给不给用户看到能配**是产品
# 决策，由前端决定（#614）。
#
# ⚠️⚠️ 这行**必须和另外两份脚本保持一致**（三份同一套骨架）。
#     不一致的话，同一份配置在 Mac 能用、Linux 不能用，最难查。
ARGS+=(--features byok)

echo
echo "🔨 开始构建（mode=$MODE）…"
echo "   release 首次会很久（lto=thin / codegen-units=1）；调试请加 --debug"
( cd crates/legion-webui && TAURI "${ARGS[@]}" )

# ── 报告产物：**从 cargo 问，不猜路径** ─────────────────────────────────
# 硬编码 `target/release/bundle/...` 一旦设了 CARGO_TARGET_DIR 就会静默报
# 「没找到产物」。`cargo metadata` 是唯一权威来源。
# ⚠️⚠️ **bin 名也一起问 cargo —— 不能用 tauri.conf.json 的 productName**。
# 实测（2026-11-30，e3 真跑）：productName = "legion"，而 cargo 的 bin 叫
# **legion-webui**（src-tauri 的 package name）⇒ 按 productName 拼 `$MODE/legion`
# 会「找不到」，按 `usr/bin/legion` 解包也会失败。
# 更坏的是：debug 模式下原条件 `[ -n "$DGC_BASE_URL" ] && [ -f "$BIN_PATH" ]`
# **短路** ⇒ 文件是否存在根本没被测过，于是两条自证同时静默哑掉、
# 构建报成功。这是「看见 0 == 没看见」的形状 —— 探针坏了却报「结构异常」。
META_JSON="$(cargo metadata --no-deps --format-version 1)"
TARGET_DIR="$(printf '%s' "$META_JSON" \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
APPIMAGE_DIR="$TARGET_DIR/$MODE/bundle/appimage"

# 只认 **src-tauri 那个 package 里的 bin target**，并要求恰好 1 个 ——
# 0 个说明路径规则变了，多个说明主意在变（哪种都该炸，不该猜）。
BIN_NAME="$(printf '%s' "$META_JSON" | python3 -c '
import sys, json
m = json.load(sys.stdin)
bins = [t["name"] for p in m["packages"]
        if p["manifest_path"].replace("\\\\", "/").endswith(
            "crates/legion-webui/src-tauri/Cargo.toml")
        for t in p["targets"] if "bin" in t["kind"]]
if len(bins) != 1:
    sys.exit("期望恰好 1 个 bin target，实际 %d 个：%r" % (len(bins), bins))
print(bins[0])
')" || { echo "❌ 没法从 cargo metadata 确定 bin 名（见上）" >&2; exit 1; }
echo "   bin = $BIN_NAME"

# `option_env!` 的值是编译期字面量；`set -u` 下没赋值就引用会炸，
# 所以先无条件落一个空串。
BASE_HOST=""
if [ -n "$DGC_BASE_URL" ]; then
  BASE_HOST="$(printf '%s' "$DGC_BASE_URL" | sed -E 's#^https?://##; s#/.*$##')"
fi

echo
echo "✅ 构建完成"
echo "   target_directory = $TARGET_DIR"
if [ -d "$APPIMAGE_DIR" ]; then
  # 只列最近 3 个，别把历史产物全刷出来
  ls -lht "$APPIMAGE_DIR"/*.AppImage 2>/dev/null | head -3 || echo "   ⚠️ $APPIMAGE_DIR 里没有 .AppImage"
else
  echo "   ⚠️ 没找到 $APPIMAGE_DIR —— 检查构建日志"
fi

# ── 自证 1：DGC_BASE_URL 到底有没有编进去 ──────────────────────────────
# `option_env!` 的值是**编译期写进 `.rodata` 的字面量**，能被直接搜到 ——
# 这是最便宜、最难骗的验证。
#
# ⚠️ 局限：搜到了只证明「有这个字符串」，**不证明「是这次的值」**。
#    cargo 默认不跟踪环境变量变化（`crates/legion-ides` 没有 build.rs 声明
#    `rerun-if-env-changed`）⇒ 本地有缓存时改值重编**不会**触发重编。
#    ⇒ **改了值**再打包时，先 `cargo clean -p legion-ides`。
BIN_PATH="$TARGET_DIR/$MODE/$BIN_NAME"
echo
# ⚠️ 「文件在不在」**无条件判** —— 不管有没有 DGC_BASE_URL。
# 用短路把这两件事绑在一起，就是上面说的那个「debug 下永远不测」的坑。
if [ ! -f "$BIN_PATH" ]; then
  echo "❌ 构建报成功，却找不到二进制：$BIN_PATH" >&2
  echo "   这不是「跳过自证」，是**判据本身坏了**：产物名或 target 布局变了。" >&2
  exit 1
fi
if [ -n "$DGC_BASE_URL" ]; then
  if grep -qa -- "$BASE_HOST" "$BIN_PATH" 2>/dev/null; then
    echo "🔎 二进制里能搜到 $BASE_HOST ⇒ DGC_BASE_URL 已编入"
  else
    echo "⚠️  二进制里搜不到 $BASE_HOST —— 可能没编进去，或编译缓存没刷新"
    echo "   试试：cargo clean -p legion-ides && 重跑本脚本"
  fi
else
  echo "ℹ️  没设 DGC_BASE_URL（debug 包），跳过二进制内容比对（二进制在 $BIN_PATH）"
fi

# ── 自证 2：AppImage 结构（不是「文件在」就算完）───────────────────────
# 「生成出来了」和「能跑」是两件事。这里验两件不需要图形界面的：
#   ① 文件头是 ELF 可执行（不是空壳 / 半截下载）
#   ② 里面的 `usr/bin/legion` 真的带着 DGC_BASE_URL
# ⚠️ **不验「双击能跑」** —— 那要桌面环境，e3 是服务器。这条留给人工。
APPIMAGE_PATH="$(ls -1t "$APPIMAGE_DIR"/*.AppImage 2>/dev/null | head -1 || true)"
echo
if [ -n "$APPIMAGE_PATH" ] && [ -f "$APPIMAGE_PATH" ]; then
  SIZE_MB=$(( $(stat -c%s "$APPIMAGE_PATH") / 1024 / 1024 ))
  HEAD_BYTES="$(head -c 4 "$APPIMAGE_PATH" | od -An -c | tr -d ' ')"
  echo "📦 $(basename "$APPIMAGE_PATH")  ${SIZE_MB} MB  头=${HEAD_BYTES}"
  if [ "${SIZE_MB:-0}" -lt 20 ]; then
    echo "⚠️  只有 ${SIZE_MB} MB —— 正常的 tauri AppImage 是几十 MB，怀疑没打全"
  fi
  # --appimage-extract 是 AppImage 运行时自身的能力，**不需要 FUSE**
  TMPX="$(mktemp -d)"
  INNER="usr/bin/$BIN_NAME"
  if ( cd "$TMPX" && "$APPIMAGE_PATH" --appimage-extract "$INNER" >/dev/null 2>&1 ) \
     && [ -f "$TMPX/squashfs-root/$INNER" ]; then
    if [ -n "$DGC_BASE_URL" ] && grep -qa -- "$BASE_HOST" "$TMPX/squashfs-root/$INNER" 2>/dev/null; then
      echo "🔎 AppImage 内的 $INNER 也带着 $BASE_HOST ⇒ 打进去的是这次的二进制"
    elif [ -n "$DGC_BASE_URL" ]; then
      echo "⚠️  AppImage 内的二进制里搜不到 $BASE_HOST —— 打进去的可能是旧二进制"
    else
      echo "ℹ️  AppImage 内有 $INNER（debug 包不比对内容）"
    fi
  else
    echo "❌ --appimage-extract 没拿到 $INNER" >&2
    echo "   要么 bin 名不对，要么该文件不可执行（noexec 挂载）—— 别当「结构异常」放过去" >&2
    rm -rf "$TMPX"
    exit 1
  fi
  rm -rf "$TMPX"
else
  echo "⚠️  没找到 .AppImage 产物"
fi

echo
echo "验收建议（脚本给不了，得人眼看）："
echo "  1. chmod +x *.AppImage 后双击/命令行能起来（需要带桌面的 Linux）"
echo "  2. 界面是新版（不是旧 dist）"
echo "  3. 启动后**不报 NoBaseUrl**（这条才是 DGC_BASE_URL 的最终判据）"
echo "  4. 在**另一个发行版**上再跑一次 —— AppImage 的价值就在跨发行版"
