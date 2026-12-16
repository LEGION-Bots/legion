#!/usr/bin/env bash
#
# 打 **Windows 安装包**（msi）。
#
# 用法：
#   ./scripts/build-windows.sh              # release（发版用，慢）
#   ./scripts/build-windows.sh --debug      # debug（临时验证，快）
#   ./scripts/build-windows.sh --skip-frontend   # 复用已有 dist，不重跑前端构建
#
# ⭐ **两种包的区别**（#487，2026-11-18 修订）：
#
# | | release | `--debug` |
# |---|---|---|
# | 给谁 | **用户** | **你自己 dogfood** |
# | BYOK（自定义 provider） | ✅ **开** | ✅ **开** |
#
# ⇒ 想打「带 byok 的 dev build」：`./scripts/build-windows.sh --debug`
#    它已经自动带 `--features byok`，不用手动传。
#
# ─────────────────────────────────────────────────────────────────────────
# 为什么要有这个脚本（不是「命令长」的问题，是**每一步都能静默错**）
#
# | 漏了什么 | 结果 |
# |---|---|
# | 没先跑前端构建 | 打进安装包的是**旧 dist** —— 装出来是上一版界面 |
# | 硬编码产物路径 | 一旦设了 `CARGO_TARGET_DIR` 就**找不到产物**（本机就是 G:\rust-target） |
# | `--bundles msi` 没显式给 | 跟着 `tauri.conf.json` 的 `targets` 走（当前 `all`）⇒ 以后一改配置，产物格式就**悄悄变了** |
# | 用 `npm run tauri` | `node_modules/.bin` 一缺就 `'tauri' is not recognized`（本机实测缺） |
# | **没传 `DGC_BASE_URL`** | 它**焊进二进制**；不传就编成 `None`，包启动即 `NoBaseUrl` —— 且**静默失败**（issue #575） |
# | **丢了 `--features byok`** | `providers.toml` 完全不生效，界面还说「这个版本不含 BYOK」——读起来像版本问题，其实是脚本漏行。**现在两种包都带，别再删掉** |
#
# ⚠️ 这个脚本是 **Windows 专用**（煊拍板：每个平台一个脚本，不纠结跨平台）。
#    macOS 那份在 `build-macos.sh`，两边**共享同一套骨架**，改一处记得对一下另一边。
# ─────────────────────────────────────────────────────────────────────────
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# ── 每个 worktree 独占的 cargo target（issue #740）──────────────
# 不接的话打包产物会写**共享根** —— 有可能拿到别的 worktree 编的 exe
# （`debug/legion.exe` / `release/legion.exe` 是同一个路径）。
# 本脚本后面的产物路径本来就用 `cargo metadata` 问（不硬编码），
# 所以分层对它透明。`.cargo/config.toml` 改不了这一层（env 优先，已实测）。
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
    -h|--help)       sed -n '2,33p' "$0" | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：${arg}（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 前置 1：必须在这台是 Windows ────────────────────────────────────────
# 判据不看 `uname` 猜，看 rustc 报的真实 host —— Git Bash / MSYS 的 uname 五花八门。
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"
case "$HOST_TRIPLE" in
  *-windows-*) ;;
  *) echo "❌ 这个脚本只能在 Windows 上跑（当前 host = ${HOST_TRIPLE}）" >&2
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

# ── 前置 3：DGC_BASE_URL（**会焊进二进制**，issue #575）─────────────────
# `option_env!("DGC_BASE_URL")` 是**编译期**从构建进程环境里抓的 —— 脚本不传，
# 包里就是 `None`，启动即 `NoBaseUrl`。而且它**静默失败**：不报错、不警告，
# 装完点登录才发现连不上。
#
# ⚠️⚠️ **release 模式不从 `.env` 兜底**。仓库根的 `.env` 是 **dev 环境**，
# 里面是 `http://127.0.0.1:8100`（本机 dev server）。照抄进 release 包 ⇒
# 发出去的包只能连开发者本机 —— 「能装上、登录不了」，比打不出包更难查。
#
# 用法：DGC_BASE_URL=https://digitego.cn ./scripts/build-windows.sh
DGC_BASE_URL="${DGC_BASE_URL:-}"
if [ -z "$DGC_BASE_URL" ] && [ "$MODE" = "debug" ]; then
  # debug 包只用于临时验证，允许从 .env 取（含 127.0.0.1）
  if [ -f "$REPO_ROOT/.env" ]; then
    DGC_BASE_URL="$(grep -E '^DGC_BASE_URL=' "$REPO_ROOT/.env" | head -1 | cut -d= -f2- | tr -d "\"'\r")"
    [ -n "$DGC_BASE_URL" ] && echo "⚠️  debug 模式：DGC_BASE_URL 取自 .env（${DGC_BASE_URL}）"
  fi
fi
if [ -z "$DGC_BASE_URL" ]; then
  echo "❌ DGC_BASE_URL 没设 —— 它会被焊进二进制，不设打出来的包启动即 NoBaseUrl" >&2
  echo "   用法：DGC_BASE_URL=https://digitego.cn $0" >&2
  echo "   ⚠️ release 模式**故意不从 .env 兜底**：.env 里的 127.0.0.1 是 dev 地址" >&2
  exit 1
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
echo "🔑 DGC_BASE_URL = $DGC_BASE_URL"

# ── 前置 4：前端产物 ────────────────────────────────────────────────────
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

# ── updater 私钥：**起构建之前**就拦住 ──────────────────────────────
# 2026-12-01 E4 实测（不是推演）：`bundle.createUpdaterArtifacts: true` +
# `plugins.updater.pubkey` 都进配置之后，缺私钥的构建是 **exit 1 硬失败**，
# 但报错点在哪里很坏——
#
#     Finished 2 bundles at: …     ← 包已经打完了
#     A public key has been found, but no private key.
#
# 也就是说：白跑一次（首次 release 是分钟级），而且目录里留下「新包 +
# 上一次的旧 .sig」。那是最危险的组合：构建是非确定性的（同一份代码两次
# 构建差 14687 字节）⇒ 同版本号的旧 sig 也必然 INVALID。实测过：
# 旧 sig × 新包 → InvalidSignature；旧 sig × 旧包 → VALID（对照）。
#
# ⇒ 所以这里做两件事（结构式，不是事后检测）：
#   ① 起构建前就断言私钥在（早失败，不白跑）
#   ② 起构建前就把旧 .sig 删干净（让陈旧签名无处存在）
#   （③ 构建后的成对断言在下面「报告产物」那段）
#
# ⚠️ 私钥丢了 = 永久失去给老用户发更新的能力（pubkey 焊在二进制里）。
#    别把它 echo 到日志里。
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  echo "❌ TAURI_SIGNING_PRIVATE_KEY 没设 —— tauri.conf.json 开了 createUpdaterArtifacts，缺私钥必失败" >&2
  echo "   本机私钥在 ~/.tauri/legion.key，用法：" >&2
  echo "     export TAURI_SIGNING_PRIVATE_KEY=\"\$(cat ~/.tauri/legion.key)\"" >&2
  echo "     export TAURI_SIGNING_PRIVATE_KEY_PASSWORD='<密码>'" >&2
  echo "   ⚠️ 不在这里拦的话，tauri 会在**包打完之后**才报错，白跑一遍。" >&2
  exit 1
fi

# ② 删旧 .sig。用 cargo metadata 问 target 目录（跟下面报告产物同一口径），
#    不猜路径 —— 本机 CARGO_TARGET_DIR 指在 G:\rust-target。
_TD_EARLY="$(cargo metadata --no-deps --format-version 1 \
  | python -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
rm -f "$_TD_EARLY/$MODE/bundle/msi"/*.sig 2>/dev/null || true

# ── 构建 ────────────────────────────────────────────────────────────────
# ⚠️ `--bundles msi` 必须显式给：不给就跟着 `tauri.conf.json` 的 `targets` 走
#    （当前是 `all`）⇒ 哪天配置改成别的，产物格式就**悄悄变了**，而脚本一声不响。
#    legion 只出 msi（煊拍板 2026-11-16：版本号只用标准增量，不需要为 alpha 后缀改 nsis）。
# ⚠️ `--config` 把 beforeBuildCommand 清空：前端上面已经构建过了，
#    再跑一次会因为 `.bin/vite` 缺失而失败，且浪费时间。
ARGS=(build --bundles msi --config '{"build":{"beforeBuildCommand":""}}')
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
#
# ⭐⭐ **BYOK 在两种包里都开** —— #487 / 2026-11-18 修订
#
# 原判据把两件事捆在一个开关上：`providers.toml` **读不读**（功能）和
# 界面**给不给用户看到能配**（产品决策）。前者一律开，后者由前端决定（#614）。
#
# 煊 2026-11-18：「其实 byok 配置的读取完全可以开。但是前端要不要给用户
# 知道可以配，另外说。」
#
# ⚠️⚠️ 这行**必须和 `build-macos.sh` 保持一致**（两边同一套骨架）。
#    两边不一致的话，同一份配置在 Mac 能用、Windows 不能用，最难查。
ARGS+=(--features byok)

echo
echo "🔨 开始构建（mode=${MODE}）…"
echo "   release 首次会很久（lto=thin / codegen-units=1）；调试请加 --debug"
( cd crates/legion-webui && TAURI "${ARGS[@]}" )

# ── 报告产物：**从 cargo 问，不猜路径** ─────────────────────────────────
# ⚠️ 上一版 `build-dmg.sh` 硬编码 `target/<triple>/release/bundle/...`，
#    一旦设了 CARGO_TARGET_DIR（本机 G:\rust-target）就会静默报「没找到产物」。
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

  # ── ③ 签名成对断言 ───────────────────────────────────────────────
  # 上面虽然删了旧 sig，但这道断言仍然必要：它拦的是「构建成功了却没产 sig」
  # （比如哪天 tauri 把 createUpdaterArtifacts 的语义改了，或 bundler 认异常）。
  # 判据三条，缺一不可：存在、签的是这个版本、解的包是同一个文件名。
  _ver="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)"
  _bad=0
  _n=0
  for _m in "$MSI_DIR"/*"$_ver"*.msi; do
    [ -e "$_m" ] || continue
    _n=$((_n+1))
    if [ ! -f "$_m.sig" ]; then
      echo "   ❌ $(basename "$_m") 没有 .sig —— 这个包发出去没人能自动更新" >&2
      _bad=1; continue
    fi
    # .sig 是 base64，解出来的 trusted comment 里嵌了签名时的版本号
    _comment="$(tr -d '\r\n' < "$_m.sig" | base64 -d 2>/dev/null | sed -n 's/^trusted comment: //p')"
    case "$_comment" in
      *"version:$_ver"*) ;;
      *) echo "   ❌ $(basename "$_m").sig 版本号不是 $_ver —— 陈旧签名" >&2
         echo "      trusted comment: $_comment" >&2
         _bad=1; continue ;;
    esac
    printf '   ✔ %s + .sig（%s）\n' "$(basename "$_m")" "$_comment"
  done
  # ⚠️ 零命中必须算红。for 循环体一次都没进去时 _bad 仍是 0 ——
  #    “一个包都没检查到”和“所有包都检查通过”长得一模一样，这就是空转的闸门。
  if [ "$_n" -eq 0 ]; then
    echo "   ❌ 一个版本 $_ver 的 .msi 都没检查到 —— 断言空转，不能当通过" >&2
    _bad=1
  fi
  [ "$_bad" = 0 ] || { echo "❌ 签名不成对 —— 拒绝把一个更新不了的包算作构建成功" >&2; exit 1; }
else
  echo "   ⚠️ 没找到 $MSI_DIR —— 检查构建日志"
fi

# ── 自证：DGC_BASE_URL 到底有没有编进去 ────────────────────────────────
# `option_env!` 的值是**编译期写进 `.rodata` 的字面量**，能被直接搜到 ——
# 这是最便宜、最难骗的验证：不依赖「我看了一眼」，也不依赖运行起来点登录。
#
# ⚠️ 局限（别把它当万灵药）：搜到了只证明「有这个字符串」，
#    **不证明「是这次的值」**。cargo 默认不跟踪环境变量变化
#    （`crates/legion-ides` 没有 build.rs 声明 `rerun-if-env-changed`）⇒
#    本地有缓存时改值重编**不会**触发重编，搜出来可能是上一次的值。
#    ⇒ **改了值**再打包时，先 `cargo clean -p legion-ides`，否则这个自证会骗你。
BASE_HOST="$(printf '%s' "$DGC_BASE_URL" | sed -E 's#^https?://##; s#/.*$##')"

# ⭐ bin 名**从 cargo metadata 问**（同 build-linux.sh）—— 不硬编码产物名。
#   本条以前写死 `legion.exe`，而真产物是 `legion-webui.exe` ⇒ `[ -f ]` 假
#   ⇒ 这个自证一直被**静默跳过**（issue #1582）。改的是 Cargo.toml 的
#   `[[bin]] name` ⇒ cargo metadata 里 bin target 的 name 就是产物名（唯一真源）。
BIN_NAME="$(cargo metadata --no-deps --format-version 1 | python -c '
import sys, json
m = json.load(sys.stdin)
bins = [t["name"] for p in m["packages"]
        if p["manifest_path"].replace("\\", "/").endswith(
            "crates/legion-webui/src-tauri/Cargo.toml")
        for t in p["targets"] if "bin" in t["kind"]]
if len(bins) != 1:
    sys.exit("期望恰好 1 个 bin target，实际 %d 个：%r" % (len(bins), bins))
print(bins[0])
')" || { echo "❌ 没法从 cargo metadata 确定 bin 名（见上）" >&2; exit 1; }
echo "   bin = $BIN_NAME"

EXE_PATH="$TARGET_DIR/$MODE/$BIN_NAME"
echo
# ⚠️ 「文件在不在」**无条件判**（对齐 build-linux.sh）—— 不再「没找到就跳过自证」：
#    跳过和通过长得一模一样，等于判据坏了还报绿。
if [ ! -f "$EXE_PATH" ]; then
  echo "❌ 构建报成功，却找不到二进制：$EXE_PATH" >&2
  echo "   这不是「跳过自证」，是**判据本身坏了**：产物名或 target 布局变了。" >&2
  exit 1
fi
if grep -qa -- "$BASE_HOST" "$EXE_PATH" 2>/dev/null; then
  echo "🔎 二进制里能搜到 $BASE_HOST ⇒ DGC_BASE_URL 已编入"
else
  echo "❌ 二进制里搜不到 $BASE_HOST —— 可能没编进去，或编译缓存没刷新" >&2
  echo "   试试：cargo clean -p legion-ides && 重跑本脚本" >&2
  exit 1
fi

echo
echo "验收建议（脚本给不了，得人眼看）："
echo "  1. 双击 msi 能装、能卸载"
echo "  2. 装完从开始菜单启动，界面是新版（不是旧 dist）"
echo "  3. 右键 exe → 属性 → 详细信息，版本号应等于 Cargo.toml 的版本"
echo "  4. 启动后**不报 NoBaseUrl**（这条才是 DGC_BASE_URL 的最终判据）"
