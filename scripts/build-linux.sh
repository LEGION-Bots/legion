#!/usr/bin/env bash
#
# 打 **Linux 安装包**（deb）。
#
# 用法：
#   ./scripts/build-linux.sh              # release（发版用，慢）
#   ./scripts/build-linux.sh --debug      # debug（临时验证，快）
#   ./scripts/build-linux.sh --skip-frontend   # 复用已有 dist，不重跑前端构建
#
# ⭐ **为什么是 deb（煊 2026-11-30 二次拍板，撤掉当天早些时候的 AppImage）**：
#
#   ① 包小：**14.85 MiB**（同一份代码的 AppImage 是 107.46 MiB，7.2 倍）。
#      deb 只装自己的二进制 + skills，浏览器引擎用系统自带的 webkit2gtk。
#
#   ② 更要紧的是**没有那类错配**。AppImage 号称「自包含」，实际被官方
#      excludelist 打了折：包里塞了 bookworm 的 pango，却按 excludelist 把
#      `libharfbuzz.so.0` 排除 ⇒ 落到系统那份（Ubuntu 22.04 是 2.7.4）⇒
#      `symbol lookup error: undefined symbol:`
#       `hb_ot_layout_get_horizontal_baseline_tag_for_script` ⇒ **启动即崩**
#      （#1273 实测钉死）。deb 走发行版配套的 webkit/pango/harfbuzz，三者同源，
#      天生没有这个错配。
#
#   ③ 代价：只覆盖 Debian/Ubuntu 系（要 Fedora 得另出 rpm）。用户面已确认 ——
#      ides 线上发的就是 deb（v0.8.15：ides_0.8.15_amd64.deb，63.7 MB）。
#
# ─────────────────────────────────────────────────────────────────────────
# 为什么要有这个脚本（不是「命令长」的问题，是**每一步都能静默错**）
#
# | 漏了什么 | 结果 |
# |---|---|
# | 没先跑前端构建 | 打进安装包的是**旧 dist** —— 装出来是上一版界面 |
# | 硬编码产物路径 | 一旦设了 `CARGO_TARGET_DIR` 就**找不到产物** |
# | `--bundles deb` 没显式给 | 跟着 `tauri.conf.json` 的 `targets` 走（当前 `all`）⇒ 以后一改配置，产物格式就**悄悄变了** |格式就**悄悄变了** |
# | 用 `npm run tauri` | `node_modules/.bin` 一缺就 `'tauri' is not recognized` |
# | **没传 `DGC_BASE_URL`** | 它**焊进二进制**；不传就编成 `None`，包启动即 `NoBaseUrl` —— 且**静默失败**（issue #575） |
# | **丢了 `--features byok`** | `providers.toml` 完全不生效，界面还说「这个版本不含 BYOK」 |
# | **缺 `ar` / `tar`** | deb 打包阶段才炸（前几十分钟白跑），报错还只说「打包失败」，看不出真因 |
# | **`bundle.shortDescription` 没设** | control 里 `Description: (none)` —— 用户在软件中心看到的就是一行括号（**现在由自证 ②b 拦**，不再静默） |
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
    -h|--help)       sed -n '2,/^set -euo pipefail/p' "$0" | sed '$d' | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：${arg}（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 前置 1：必须在这台是 Linux ──────────────────────────────────────────
# 判据不看 `uname` 猜，看 rustc 报的真实 host。
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"
case "$HOST_TRIPLE" in
  *-linux-*) ;;
  *) echo "❌ 这个脚本只能在 Linux 上跑（当前 host = ${HOST_TRIPLE}）" >&2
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
  echo "     sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev" >&2
  echo "   或直接用 CI 镜像 ci/Dockerfile（已预装）" >&2
  exit 1
fi
echo "📚 系统库齐全（webkit2gtk-4.1 / gtk+-3.0 / librsvg-2.0）"

# `ar` / `tar` 只在**打包阶段**用（tauri 的 deb bundler 自己拼 ar 归档，
# **不走 dpkg-deb、也不需要 fakeroot**），编译阶段不需要 —— 所以缺了它们只会在
# 最后一步炸，前面几十分钟全白跑。提前拦。
# ⚠️ 实测（2026-11-30 bookworm / 2026-12-01 jammy，两次都在）：`ar` / `tar` / `dpkg-deb`
#    都有，`fakeroot` **没有**，但 deb 照样打成功 ⇒ fakeroot 不是必需项，别为它拦。
MISSING_DEB_TOOLS=()
for t in ar tar; do
  command -v "$t" >/dev/null 2>&1 || MISSING_DEB_TOOLS+=("$t")
done
if [ "${#MISSING_DEB_TOOLS[@]}" -gt 0 ]; then
  echo "❌ 打 deb 要的工具不在：${MISSING_DEB_TOOLS[*]}" >&2
  echo "   修法：sudo apt-get install -y binutils tar" >&2
  exit 1
fi
echo "🔩 deb 打包工具齐全（ar / tar）"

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
    [ -n "$DGC_BASE_URL" ] && echo "⚠️  debug 模式：DGC_BASE_URL 取自 .env（${DGC_BASE_URL}）"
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
    echo "❌ DGC_BASE_URL 不能带 /v1（当前：${DGC_BASE_URL}）" >&2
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
  # ⚠️ vite build 会吃到 2GB 以上堆，而 node 的堆上限是**按 os.totalmem 自动算出来的**，
  #    不设就跟着构建机的内存走：
  #      22.9GB 机器(e3)      → 4144MB  ✅ 跑得过
  #      14.5GB 机器(homebase) → 2096MB  ❌ exit 134 / JavaScript heap out of memory
  #    同一份代码 + 同一个镜像，只换一台构建机，就从「能过」变成「OOM」，
  #    而且失败长得像代码 bug（release job 17429 就是这么挂的）。
  #    ⇒ 显式给足，别让「这台机器多大」变成一次看不见的失败。
  #    4096 是实测出来的下沿：2096 必崩、4096 能过（同一 commit、同一镜像、同一台 14.5G 机器，
  #    70 秒出 dist，15M）。
  NODE_HEAP_MB="${NODE_HEAP_MB:-4096}"
  echo "🏗  前端构建…（node 堆上限 ${NODE_HEAP_MB}MB）"
  # 自证：让 node 自己报一次它拿到的上限，跟要求值对 —— 不是「我设了 env 就算数」。
  ACTUAL_HEAP=$( cd crates/legion-webui && NODE_OPTIONS="--max-old-space-size=$NODE_HEAP_MB" \
    node -e 'console.log(Math.round(require("v8").getHeapStatistics().heap_size_limit/1048576))' 2>/dev/null )
  if ! [ "${ACTUAL_HEAP:-}" -ge "$NODE_HEAP_MB" ] 2>/dev/null; then
    echo "❌ node 实际堆上限 ${ACTUAL_HEAP:-空}MB < 要求 ${NODE_HEAP_MB}MB —— 前端构建必然 OOM" >&2
    echo "   别往下走：这一步挂了会长成「代码有 bug」，实际是构建机内存太小" >&2
    exit 1
  fi
  echo "🔎 node 堆上限 ${ACTUAL_HEAP}MB（要求 ≥ ${NODE_HEAP_MB}MB）"
  # 自证 2：容器的 cgroup 内存上限。
  # ⚠️ 只查 node 的 heap_limit 不够 —— 实测 `docker run --memory=1g` 时，node 带着
  #    `--max-old-space-size=4096` 仍然报 heap_limit=4144MB（它不知道 cgroup 只给了 1G），
  #    自证 1 拦不住，最后是 SIGKILL(137)，而 137 和 OOM 134 一样都长得像代码 bug。
  CGROUP_MAX=$( cat /sys/fs/cgroup/memory.max 2>/dev/null \
    || cat /sys/fs/cgroup/memory/memory.limit_in_bytes 2>/dev/null || echo max )
  if [ -n "$CGROUP_MAX" ] && [ "$CGROUP_MAX" != "max" ]; then
    CGROUP_MB=$(( CGROUP_MAX / 1048576 ))
    if [ "$CGROUP_MB" -lt $(( NODE_HEAP_MB + 512 )) ]; then
      echo "❌ 容器内存上限 ${CGROUP_MB}MB < 堆 ${NODE_HEAP_MB}MB + 512MB 余量" >&2
      echo "   会被 OOM killer 杀（exit 137），而不是 node 自己报错 —— 先给够 cgroup" >&2
      exit 1
    fi
    echo "🔎 容器内存上限 ${CGROUP_MB}MB（够）"
  fi
  ( cd crates/legion-webui && NODE_OPTIONS="${NODE_OPTIONS:-} --max-old-space-size=$NODE_HEAP_MB" npm run build )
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

# ── 构建 ────────────────────────────────────────────────────────────────
# ⚠️ `--bundles deb` 必须显式给：不给就跟着 `tauri.conf.json` 的 `targets` 走
#    （当前是 `all`）⇒ 哪天配置改成别的，产物格式就**悄悄变了**，而脚本一声不响。
#    linux 只出 deb（煊 2026-11-30 拍板）：包 14.85 MB，浏览器引擎用系统自带的。
# ⚠️ `--config` 把 beforeBuildCommand 清空：前端上面已经构建过了，
#    再跑一次会因为 `.bin/vite` 缺失而失败，且浪费时间。
ARGS=(build --bundles deb --config '{"build":{"beforeBuildCommand":""}}')
[ "$MODE" = "debug" ] && ARGS+=(--debug)

# ⭐⭐ **BYOK（自带 key）在两种包里都开** —— #487 / 2026-11-18 修订
# `providers.toml` **读不读**（功能）一律开；界面**给不给用户看到能配**是产品
# 决策，由前端决定（#614）。
#
# ⚠️⚠️ 这行**必须和另外两份脚本保持一致**（三份同一套骨架）。
#     不一致的话，同一份配置在 Mac 能用、Linux 不能用，最难查。
ARGS+=(--features byok)

echo
echo "🔨 开始构建（mode=${MODE}）…"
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
DEB_DIR="$TARGET_DIR/$MODE/bundle/deb"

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
if [ -d "$DEB_DIR" ]; then
  # 只列最近 3 个，别把历史产物全刷出来
  ls -lht "$DEB_DIR"/*.deb 2>/dev/null | head -3 || echo "   ⚠️ $DEB_DIR 里没有 .deb"
else
  echo "   ⚠️ 没找到 $DEB_DIR —— 检查构建日志"
fi

# ── 自证 1：DGC_BASE_URL 到底有没有编进去 ──────────────────────────────
# `option_env!` 的值是**编译期写进 `.rodata` 的字面量**，能被直接搜到 ——
# 这是最便宜、最难骗的验证。
#
# ⚠️ 局限：搜到了只证明「有这个字符串」，**不证明「是这次的值」**。
#    cargo 默认不跟踪环境变量变化（`crates/legion-ides` 没有 build.rs 声明
#    `rerun-if-env-changed`）⇒ 本地有缓存时改值重编**不会**触发重编。
#    ⇒ **改了值**再打包时，先 `cargo clean -p legion-ides`。
#
# ⚠️ 搜的必须是 **`DGC_BASE_URL` 的完整值**，不是 `$BASE_HOST`（issue #1260）。
#    `$BASE_HOST` 是剥掉 scheme 的裸域，而 `digitego.cn` 是 `www.digitego.cn`
#    的子串 ⇒ 地址哪天从带 www 漂成不带 www，**焊着旧地址的包照样命中**、
#    判「已编入」。假绿的方向正好是危险方向：包里是错的地址，脚本说没问题。
#    实测（2026-11-30，真 legion-webui 二进制）：
#      grep 完整值 `https://www.digitego.cn` → 1 命中（对）
#      grep 裸域   `digitego.cn`             → 1 命中（在旧值里也是 1 ⇒ 分不出新旧）
#    `-F` 是必需的：裸域里的 `.` 在基本正则里匹配任意字符，`digitegoXcn` 也会命中。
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
  if grep -qaF -- "$DGC_BASE_URL" "$BIN_PATH" 2>/dev/null; then
    echo "🔎 二进制里能搜到完整值 $DGC_BASE_URL ⇒ DGC_BASE_URL 已编入"
  else
    # 分叉：是「地址漂了」还是「压根没编」—— 两种都得红，但成因不同、修法不同
    if grep -qa -- "$BASE_HOST" "$BIN_PATH" 2>/dev/null; then
      echo "❌ 二进制里搜不到 ${DGC_BASE_URL}，但能搜到裸域 $BASE_HOST" >&2
      echo "   ⇒ 编进去的是**别的地址**（旧值 / 不同 scheme），不是这次要的值" >&2
    else
      echo "❌ 二进制里搜不到 $DGC_BASE_URL —— 多半没编进去" >&2
    fi
    echo "   试试：cargo clean -p legion-ides && 重跑本脚本" >&2
    exit 1
  fi
else
  echo "ℹ️  没设 DGC_BASE_URL（debug 包），跳过二进制内容比对（二进制在 ${BIN_PATH}）"
fi

# ── 自证 2：deb 结构（不是「文件在」就算完）───────────────────────
# 「生成出来了」和「装出来对」是两件事。这里验三件不需要图形界面的：
#   ① 能当 deb 读（`dpkg-deb -f` 拿得到 Package/Version/Architecture）
#   ② Depends 不是空的 —— 空 Depends 装到干净系统上会缺库
#   ③ 里面的 `usr/bin/$BIN_NAME` 真的带着 DGC_BASE_URL
# ⚠️ **不验「装完能起来」** —— 那要真桌面。这条走 `scripts/verify-deb.sh`：
#    在 ubuntu:22.04 容器里 dpkg -i → apt -f → ldd → GLIBC 底线 → xvfb 真跑。
#    一行：`bash scripts/verify-deb.sh --in-docker <deb>`（需要 docker + 联网）
#    ⚠️ AppImage 时代这里验的是 squashfs 文件头；deb 是 ar 归档，
#    所以改用 `dpkg-deb` —— 它自己就是判据（读不出来就不是合法 deb）。
DEB_PATH="$(ls -1t "$DEB_DIR"/*.deb 2>/dev/null | head -1 || true)"
echo
if [ -n "$DEB_PATH" ] && [ -f "$DEB_PATH" ]; then
  SIZE_MB=$(( $(stat -c%s "$DEB_PATH") / 1024 / 1024 ))
  echo "📦 $(basename "$DEB_PATH")  ${SIZE_MB} MB"
  # ① 能当 deb 读
  if ! DEB_CTL="$(dpkg-deb -f "$DEB_PATH" Package Version Architecture 2>&1)"; then
    echo "❌ $DEB_PATH 读不出 control —— 不是合法 deb（或半截产物）" >&2
    echo "   dpkg-deb 说：$DEB_CTL" >&2
    exit 1
  fi
  echo "   control: $(printf '%s' "$DEB_CTL" | tr '\n' ' ')"
  # ② Depends 不能空
  DEB_DEPENDS="$(dpkg-deb -f "$DEB_PATH" Depends 2>/dev/null || true)"
  if [ -z "${DEB_DEPENDS:-}" ]; then
    echo "❌ Depends 是空的 —— 装到干净系统上会缺库" >&2
    echo "   查 tauri.conf.json 的 bundle.linux.deb.depends" >&2
    exit 1
  fi
  echo "   Depends: $DEB_DEPENDS"
  # ②b Description 必须真的是我们配的那条（不是 fallback 出来的 "(none)"）
  #
  # ⚠️ 为什么单独验：`bundle.shortDescription` 没配 / 配错层级 / tauri 换了字段名，
  #    这三种产物**长得一模一样** —— deb 照样打得出、装得上、跑得起来，
  #    只有 `apt show legion` 那一行是 `(none)`（软件中心里就是一行括号）。
  #    「配了 ≠ 生效」，不验就只能等用户来报。
  #
  # 判据分三档（不是「非空就算过」——那分辨不了「配了 A、打进的是 B」）：
  #   · 空 / "(none)"            → 红：配置压根没进来（或掉到 Cargo.toml 的空 description）
  #   · 配了 A、打进的是 B        → 红：配置没生效（拿到旧值 / 别处的值）
  #   · 一致                      → 绿
  #
  # ⚠️ 只比 synopsis（Description 首行）：它是唯一有确定语义的那一行。
  #    长描述允许段落（空行 → " ."）和续行，逐字比会因为换行策略变化而假红。
  SHORT_DESC="$(python3 - "$REPO_ROOT/crates/legion-webui/src-tauri/tauri.conf.json" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as f:
    print(json.load(f).get("bundle", {}).get("shortDescription", "").strip())
PY
)"
  DEB_DESC="$(dpkg-deb -f "$DEB_PATH" Description 2>/dev/null || true)"
  DEB_SYNOPSIS="${DEB_DESC%%$'\n'*}"
  if [ -z "$DEB_DESC" ] || [ "$DEB_SYNOPSIS" = "(none)" ]; then
    echo "❌ control 里 Description 是空的 / (none) —— 用户在软件中心看到的就是一行括号" >&2
    echo "   查 tauri.conf.json 的 bundle.shortDescription / longDescription" >&2
    exit 1
  fi
  # ⚠️ 抽不到配置值 ⇒ **探针失效，红**。不能「因为没抽到所以跳过比对」——
  #    那样 python3 缺失 / 字段名改了 / 路径错了，全都长成「一致」的绿。
  if [ -z "$SHORT_DESC" ]; then
    echo "❌ 从 tauri.conf.json 抽不到 bundle.shortDescription —— 是探针坏了，不是「一致」" >&2
    echo "   查 $REPO_ROOT/crates/legion-webui/src-tauri/tauri.conf.json 有没有这个字段 / python3 在不在" >&2
    exit 1
  fi
  if [ "$DEB_SYNOPSIS" != "$SHORT_DESC" ]; then
    echo "❌ control 的 Description 跟 tauri.conf.json 不一致 —— 配置没生效" >&2
    echo "   配置里: $SHORT_DESC" >&2
    echo "   包里是: $DEB_SYNOPSIS" >&2
    exit 1
  fi
  echo "   Description: $DEB_SYNOPSIS"
  # ③ 从 deb 里解出二进制比对（`dpkg-deb -x` 不需要 root、不需要安装）
  TMPX="$(mktemp -d)"
  INNER="usr/bin/$BIN_NAME"
  if dpkg-deb -x "$DEB_PATH" "$TMPX" >/dev/null 2>&1 && [ -f "$TMPX/$INNER" ]; then
    if [ -n "$DGC_BASE_URL" ]; then
      # 同上：搜完整值，不搜裸域（issue #1260）
      if grep -qaF -- "$DGC_BASE_URL" "$TMPX/$INNER" 2>/dev/null; then
        echo "🔎 deb 内的 $INNER 也带着完整值 $DGC_BASE_URL ⇒ 打进去的是这次的二进制"
      else
        echo "❌ deb 内的二进制里搜不到 $DGC_BASE_URL —— 打进去的是旧二进制" >&2
        if grep -qa -- "$BASE_HOST" "$TMPX/$INNER" 2>/dev/null; then
          echo "   但它能搜到裸域 $BASE_HOST ⇒ 同一域名下的**别的地址**（旧值 / 不同 scheme）" >&2
        fi
        echo "   重新构建：先 cargo clean -p legion-ides 再跑本脚本" >&2
        rm -rf "$TMPX"
        exit 1
      fi
    else
      echo "ℹ️  deb 内有 ${INNER}（debug 包不比对内容）"
    fi
  else
    echo "❌ dpkg-deb -x 没拿到 $INNER" >&2
    echo "   要么 bin 名不对，要么包结构变了 —— 别当「结构异常」放过去" >&2
    rm -rf "$TMPX"
    exit 1
  fi
  rm -rf "$TMPX"
else
  echo "⚠️  没找到 .deb 产物"
fi

echo
echo "验收建议（脚本给不了，得人眼看）："
echo "  1. sudo apt install ./*.deb 后从菜单能起来（需要带桌面的 Ubuntu/Debian）"
echo "  2. 界面是新版（不是旧 dist）"
echo "  3. 启动后**不报 NoBaseUrl**（这条才是 DGC_BASE_URL 的最终判据）"
echo "  4. 最低支持 Ubuntu 22.04（二进制要 GLIBC ≤ 2.35）—— 出货前用"
echo "     bash scripts/verify-deb.sh --in-docker $DEB_PATH"
echo "     在 ubuntu:22.04 容器里真装、真跑（约 3 分钟，要 docker + 联网）"
