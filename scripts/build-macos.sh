#!/usr/bin/env bash
#
# 打 **Universal macOS dmg**（Intel + Apple Silicon 一个包）。
#
# 用法：
#   ./scripts/build-macos.sh                    # release（发版用，慢）
#   ./scripts/build-macos.sh --debug            # debug（dogfood / 临时验证，快）
#   ./scripts/build-macos.sh --skip-frontend    # 复用已有 dist，不重跑前端构建
#
# ⭐ **两种包的区别**（#487，2026-11-18 修订）：
#
# | | release | `--debug` |
# |---|---|---|
# | 给谁 | **用户** | **你自己 dogfood** |
# | BYOK（自定义 provider） | ✅ **开** | ✅ **开** |
# | 优化 | release（lto / codegen-units=1） | 不优化，编得快 |
# | `DGC_BASE_URL` | ✅ **必须**（没设直接退出） | 可选（不设 ⇒ 只能用 custom provider）|
#
# ⚠️ **BYOK 两种包都开**（2026-11-18 改）。原来的判据把两件事捆在一起：
#    `providers.toml` **读不读**（功能）和 界面**给不给用户看到能配**（产品决策）。
#    前者一律开；后者由前端决定（#614），不靠打包开关。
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

# ── 每个 worktree 独占的 cargo target（issue #740）──────────────
# 跟 `build-windows.sh` 对称（两边共享同一套骨架）。
# ⚠️ macOS 上实测不了：helper 在「没设 CARGO_TARGET_DIR」的机器上是 no-op，
#    所以这里预期不改变任何行为。但这条只在 Windows 机器上验过。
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
    -h|--help)       sed -n '2,24p' "$0" | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：${arg}（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 前置 1：必须在这台是 macOS ──────────────────────────────────────────
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"
case "$HOST_TRIPLE" in
  *-apple-darwin) ;;
  *) echo "❌ 这个脚本只能在 macOS 上跑（当前 host = ${HOST_TRIPLE}）" >&2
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
    [ -n "$DGC_BASE_URL" ] && echo "⚠️  debug 模式：DGC_BASE_URL 取自 .env（${DGC_BASE_URL}）"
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
    echo "❌ DGC_BASE_URL 不能带 /v1（当前：${DGC_BASE_URL}）" >&2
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

# ── updater 私钥：**起构建之前**就拦住 ──────────────────────────────
# 2026-12-01 E4 在 Windows 上实测（不是推演）：
# `bundle.createUpdaterArtifacts: true` + `plugins.updater.pubkey` 都进配置之后，
# 缺私钥的构建是 **exit 1 硬失败**，但报错点在 `Finished N bundles` **之后** ——
# 包已经打出来了，而且目录里会留下「新包 + 上一次的旧 .sig」。
#
# ⚠️ **mac 上跑没验过**（本机没有 mac，E4 是 Windows 机上的结论）。这条检查是
#    根据同一个 bundler 行为推过来的，宁可假红让人来拆，也不要静默出一个没签名的包。
#
# ⚠️ 私钥丢了 = 永久失去给老用户发更新的能力（pubkey 焊在二进制里）。别 echo。
if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  echo "❌ TAURI_SIGNING_PRIVATE_KEY 没设 —— tauri.conf.json 开了 createUpdaterArtifacts，缺私钥必失败" >&2
  # 2026-12-01 实测：这台机器上 ~/.tauri/ 根本不存在，原来那句 `cat ~/.tauri/legion.key`
  # 照着敲必然 No such file。私钥实际在两处，都写在下面（不写死行号，会漂）。
  echo "   私钥在本机两处（~/.tauri/ 在本机不存在，别再照这个路径找）：" >&2
  echo "     ① 交互式 zsh 已 export —— grep TAURI_SIGNING ~/.zshrc；开个新终端跑本脚本就有" >&2
  echo "     ② Keychain 备份，显式取出（这两行可直接复制）：" >&2
  echo "        export TAURI_SIGNING_PRIVATE_KEY=\"\$(security find-generic-password -s legion-tauri-signing-private-key -a \"\$USER\" -w)\"" >&2
  echo "        export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=\"\$(security find-generic-password -s legion-tauri-signing-password -a \"\$USER\" -w)\"" >&2
  echo "   ⚠️ 不在这里拦的话，tauri 会在**包打完之后**才报错，白跑一轮（mac 要编两遍架构）。" >&2
  exit 1
fi

# 删旧 .sig（结构上让陈旧签名无处存在）—— 同上，问 cargo 不猜路径。
_TD_EARLY="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
rm -f "$_TD_EARLY/universal-apple-darwin/$MODE/bundle/macos"/*.sig 2>/dev/null || true

# ── 构建 ────────────────────────────────────────────────────────────────
# ⚠️ `--target universal-apple-darwin` 是**必须的**，漏了会静默只打本机架构。
# ⚠️ `--config` 把 beforeBuildCommand 清空：前端上面已经构建过了。
ARGS=(build --target universal-apple-darwin --config '{"build":{"beforeBuildCommand":""}}')
[ "$MODE" = "debug" ] && ARGS+=(--debug)

# ⭐⭐ **BYOK（自带 key）在两种包里都开** —— #487 / 2026-11-18 修订
#
# ## 为什么改了（原判据在这里被拆开）
#
# 原判据是把两件事捆在一个开关上：
#
# | 事 | 是什么 | 该由谁决定 |
# |---|---|---|
# | **`providers.toml` 读不读** | **功能**（读完就是多一条上游） | 一律开 —— 不读等于功能不全 |
# | **界面给不给用户看到「能配」** | **产品决策** | 想藏就是藏入口，见 #614 |
#
# ⚠️ 把「读取」按包关掉，代价是**打 release 包自己也没法用自己的网关** ——
#    2026-11-18 煊就是这么被绕进去的（配好 `providers.toml`，选择器里只有 dgc）。
#
# 煊 2026-11-18：「其实 byok 配置的读取完全可以开。但是前端要不要给用户知道
# 可以配，另外说。」
#
# ⇒ **读取一律开。要不要暴露配置入口是前端那层的事，不是打包开关的事。**
#
# ⚠️ 别用 `debug_assertions` 判任何东西：它管优化级别，跟产品可见性无关。
ARGS+=(--features byok)

echo
echo "🔨 开始构建（mode=${MODE}）…"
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

  # ── updater 产物断言（.app.tar.gz + .sig）───────────────────────────
  # mac 侧和 windows 不同：updater 用的不是 dmg，而是 `bundle/macos/` 下的
  # `legion.app.tar.gz`（两个架构共用一个 universal 包，所以只有一份）。
  # 这两条文件不出现 = 自动更新那条路形同没有，而构建照样绿。
  MACOS_DIR="$TARGET_DIR/universal-apple-darwin/$MODE/bundle/macos"
  _ver="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
  _bad=0
  _n=0
  if [ -d "$MACOS_DIR" ]; then
    ls -lht "$MACOS_DIR"/*.app.tar.gz 2>/dev/null | head -3
    for _m in "$MACOS_DIR"/*.app.tar.gz; do
      [ -e "$_m" ] || continue
      _n=$((_n+1))
      if [ ! -f "$_m.sig" ]; then
        echo "   ❌ $(basename "$_m") 没有 .sig —— macOS 自动更新发不出去" >&2
        _bad=1; continue
      fi
      _comment="$(python3 -c 'import base64,sys;print(base64.b64decode(open(sys.argv[1]).read().strip()).decode())' "$_m.sig" 2>/dev/null | sed -n 's/^trusted comment: //p')"
      case "$_comment" in
        *"version:$_ver"*) ;;
        *) echo "   ❌ $(basename "$_m").sig 版本号不是 $_ver —— 陈旧签名" >&2
           echo "      trusted comment: $_comment" >&2
           _bad=1; continue ;;
      esac
      printf '   ✔ %s + .sig（%s）\n' "$(basename "$_m")" "$_comment"
    done
  else
    echo "   ❌ 没找到 $MACOS_DIR —— 没有 updater 产物，macOS 自动更新无从谈起" >&2
    _bad=1
  fi
  [ "$_bad" = 0 ] || { echo "❌ updater 产物不成对 —— 这个包发出去 mac 用户收不到自动更新" >&2; exit 1; }
  # ⚠️ 零命中必须算红（同 build-windows.sh）：目录在但一个 .app.tar.gz 都没有时，
  #    for 循环体一次不进去，_bad 仍是 0。
  [ "$_n" -gt 0 ] || { echo "❌ $MACOS_DIR 里一个 .app.tar.gz 都没有 —— 断言空转" >&2; exit 1; }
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
