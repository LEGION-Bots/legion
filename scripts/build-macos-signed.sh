#!/usr/bin/env bash
#
# 出一条**能直接发给别人**的 macOS dmg：签名 + 公证 + staple + 验收。
#
# 用法：
#   DGC_BASE_URL=https://digitego.cn ./scripts/build-macos-signed.sh
#   ./scripts/build-macos-signed.sh --skip-frontend        # 复用已有 dist
#   ./scripts/build-macos-signed.sh --skip-build          # 不构建，只把已有产物补齐 dmg 公证（重试用）
#   ./scripts/build-macos-signed.sh --no-download-check    # 跳过「模拟下载」那步
#   ./scripts/build-macos-signed.sh --no-notarize          # 只签名（⚠️ 交付出去会被拦）
#   ./scripts/build-macos-signed.sh --debug                # debug 包（不给用户，别签名）
#   BUILD_RETRIES=0 ./scripts/build-macos-signed.sh         # 关掉「构建期网络抖动自动重试」（默认 2 次）
#
# 凭据（不进仓库，按顺序找第一个存在的）：
#   $LEGION_SIGN_ENV → ~/.config/legion/macos-sign.env → ~/.config/ides/macos-sign.env
#   需要的变量：APPLE_SIGNING_IDENTITY / APPLE_ID / APPLE_PASSWORD / APPLE_TEAM_ID
#   （APPLE_SIGNING_IDENTITY 可以省，脚本从 keychain 探测；`security find-identity -v -p codesigning`）
#
# ─────────────────────────────────────────────────────────────────────────
# 为什么不是「给 build-macos.sh 加几行」
#
# 构建那半截（DGC_BASE_URL 焊进二进制、两个 rust target、前端产物、cargo metadata 找产物）
# 全在 `scripts/build-macos.sh` 里，已有 200 行注释守着。复制过来 = 两份会漂的东西。
# 所以本脚本**只做构建之后的事**，构建交给它。
#
# ## 为什么必须有这个脚本（每一步漏了都是「静默」的）
#
# | 漏了什么 | 现象 | 谁付钱 |
# |---|---|---|
# | dmg 不单独公证 | app 是公证过、staple 过的，**dmg 不是**；用户双击 dmg 被拦 | 拿到包的人 |
# | 只信 notarytool 的 Accepted | 见下面「Accepted 不等于签名有效」 | 同上 |
# | 只签 app 不 staple | 联网机器能装；**离线的机器**拿不到票据 ⇒ 被拦 | 同上 |
# | 凭据缺一半就往下跑 | Tauri 只签名不公证，**不报错**；产出一个「看起来有签名」的包 | 同上 |
#
# ## 两条实测出来的判据（2026-11-30，本机）
#
# ① **Tauri 只公证 `.app`，dmg 不公证。**
#    刚构建完、公证凭据齐备的情况下：
#      spctl -a -t open --context context:primary-signature legion_0.5.9_universal.dmg
#      → rejected, source=Unnotarized Developer ID
#    同一份 app 是 accepted。**这个差就是本脚本存在的全部理由。**
#
# ② ⚠️ **`notarytool` 返回 `status: Accepted` 不能证明签名有效。**
#    负向验证实测：一个**完全没签名**的裸 .app 打成 zip 提交，Apple 照样回
#      {"status":"Accepted","message":"Processing complete"}
#    ⇒ 公证器扫的是恶意软件，不负责背书「这个包是谁签的」。
#    **所以本脚本的终判不是 notarytool 的 Accepted，是 `spctl` 的 accepted**
#    （spctl 同时校验签名链 + 公证票据）。Accepted 只当「前置过了」。
#
# ## 顺序不能反（dmg 里装的必须是已经 staple 过的 app）
#
#   签 app → 公证 app → staple app → 打 dmg → 公证 dmg → staple dmg
#
#    第 1~3 步 Tauri 在构建时做完（有凭据时），本脚本做第 4~6 步。
#    ⚠️ 顺序反了（先打 dmg 再 staple app）⇒ 卷里那个 app 没有票据，
#       离线机器上照样被拦，而 `/Volumes/` 里那份是好的 —— 最难查的一种。
# ─────────────────────────────────────────────────────────────────────────
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# ── 每个 worktree 独占的 cargo target（issue #740）──────────────
# 必须跟 `build-macos.sh` 用**同一套**算法，否则两处算出的产物路径不一致：
# 构建落在 `$CARGO_TARGET_DIR/<worktree名>/…`，而第 4 段却去 `$CARGO_TARGET_DIR/…` 找
# ⇒ 构建全绿、三个产物齐全、内部 .sig 断言也过，最后却报「没找到 legion.app」退出码 1。
# 2026-12-01 实测（#700 E6）：**只在用户级 `CARGO_TARGET_DIR` 存在时露头**；
# 没有这个变量时 helper 是 no-op，所以以前用非交互 bash 跑从没红过。
. "$REPO_ROOT/scripts/cargo-target-dir.sh"
if [ "${LEGION_TARGET_SPLIT:-0}" = "1" ]; then
  printf '  cargo target = %s（本 worktree 独占，#740）\n' "$CARGO_TARGET_DIR"
fi

die()  { printf '❌ %s\n' "$*" >&2; exit 1; }
info() { printf '▸ %s\n' "$*"; }
warn() { printf '⚠️  %s\n' "$*" >&2; }
ok()   { printf '✅ %s\n' "$*"; }

MODE=release
NOTARIZE=1
DOWNLOAD_CHECK=1
SKIP_BUILD=0
PASSTHRU=()
NOTARY_TIMEOUT="${NOTARY_TIMEOUT:-25m}"

while [ $# -gt 0 ]; do
  case "$1" in
    --debug)              MODE=debug; PASSTHRU[${#PASSTHRU[@]}]="--debug" ;;
    --skip-frontend)      PASSTHRU[${#PASSTHRU[@]}]="--skip-frontend" ;;
    --skip-build)         SKIP_BUILD=1 ;;
    --no-notarize)        NOTARIZE=0 ;;
    --no-download-check)  DOWNLOAD_CHECK=0 ;;
    -h|--help)            awk 'NR>1 && /^#/ {sub(/^# ?/,""); print; next} NR>1 && !/^#/ {exit}' "$0"; exit 0 ;;
    *) die "未知参数：$1（试试 --help）" ;;
  esac
  shift
done

# ── 0. 平台 + 工具 ──────────────────────────────────────────────────────
[ "$(uname -s)" = "Darwin" ] || die "只能在 macOS 上跑（签名 / 公证依赖 Apple 工具链）
   Windows 用 ./scripts/build-windows.sh"
for tool in codesign spctl stapler xcrun; do
  command -v "$tool" >/dev/null 2>&1 || die "找不到 $tool —— 装 Xcode Command Line Tools：xcode-select --install"
done
xcrun --find notarytool >/dev/null 2>&1 \
  || die "找不到 notarytool —— 需要 Xcode 13+ 的 Command Line Tools（xcode-select --install 不够时用完整 Xcode）"

# ── 1. 凭据 ────────────────────────────────────────────────────────────
# 顺序：显式指定的 > legion 自己的 > 阿呆那份（hermes/ides 与本产品同一个团队证书，
# 但**不假设**它一直在 —— 找不到就报错，不去猜别的位置）。
CRED_FILE=""
if [ -n "${LEGION_SIGN_ENV:-}" ]; then
  [ -f "$LEGION_SIGN_ENV" ] || die "LEGION_SIGN_ENV 指向的文件不存在：$LEGION_SIGN_ENV"
  CRED_FILE="$LEGION_SIGN_ENV"
else
  for c in "$HOME/.config/legion/macos-sign.env" "$HOME/.config/ides/macos-sign.env"; do
    if [ -f "$c" ]; then CRED_FILE="$c"; break; fi
  done
fi

if [ -n "$CRED_FILE" ]; then
  info "凭据文件：${CRED_FILE}（只读变量，不打印值）"
  set -a
  # shellcheck disable=SC1090
  . "$CRED_FILE"
  set +a
else
  warn "没有凭据文件（找过 ~/.config/legion/ 和 ~/.config/ides/）—— 只能用环境变量里已有的值"
fi

# 签名身份：给了就用，没给就从钥匙串探测
if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  APPLE_SIGNING_IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null \
    | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -1 || true)"
fi
[ -n "${APPLE_SIGNING_IDENTITY:-}" ] \
  || die "钥匙串里没有 Developer ID Application 证书。
   装证书，或显式指定：APPLE_SIGNING_IDENTITY=\"Developer ID Application: 名字 (TEAMID)\""
export APPLE_SIGNING_IDENTITY
info "签名身份：$APPLE_SIGNING_IDENTITY"

# 公证三件套。⚠️ 默认缺一个就退出 —— 「签了名但没公证」交付出去就是个被拦的包，
#    而 Tauri 在这种情况**不报错**（它只是跳过公证）。想只要签名必须写 --no-notarize。
if [ "$NOTARIZE" -eq 1 ]; then
  MISSING=""
  if [ -z "${APPLE_ID:-}" ];       then MISSING="$MISSING APPLE_ID"; fi
  if [ -z "${APPLE_PASSWORD:-}" ]; then MISSING="$MISSING APPLE_PASSWORD"; fi
  if [ -z "${APPLE_TEAM_ID:-}" ];  then MISSING="$MISSING APPLE_TEAM_ID"; fi
  if [ -n "$MISSING" ]; then
    die "缺公证凭据：$MISSING
   填进 ${CRED_FILE}（或用 LEGION_SIGN_ENV 指到别处）。
   APPLE_PASSWORD 是 app-specific password（appleid.apple.com 生成），不是 Apple ID 登录密码。
   只想签名、不公证：加 --no-notarize（⚠️ 那个包发出去会被 Gatekeeper 拦）"
  fi
  export APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
  info "公证凭据：齐（APPLE_ID / APPLE_PASSWORD / APPLE_TEAM_ID）"
else
  warn "--no-notarize：只签名不公证。⚠️ 这个包**不能发给别人** —— 下载后会被拦"
fi

if [ "$MODE" = "debug" ] && [ "$NOTARIZE" -eq 1 ]; then
  warn "debug 包也走公证 —— 公证要等几十秒到几分钟，你要的如果是「快点看效果」，加 --no-notarize"
fi

# ── 2. 残留 dmg 挂载（打包中断会留 /Volumes/legion*）──────────────────────
# ⚠️ 必须按 **tab** 分字段取第一列挂载点。写成 `grep '^/dev/disk.* /Volumes/legion'`
#    （中间一个空格）**永远不命中** —— 实测 hdiutil info 那一行是
#      `/dev/disk3s1\t41504653-...\t/Volumes/legion`
#    全是制表符。这种错法输出的空和「没有残留挂载」长得一模一样（2026-11-30 实测）。
STALE="$(hdiutil info 2>/dev/null | awk -F'\t' '$3 ~ "^/Volumes/legion" {print $3}')"
if [ -n "$STALE" ]; then
  # ⚠️ 从「只警告」改成「自己卸」。2026-12-02 实测：上一轮 job 崩在模拟下载那一步，
  #    没走到 detach，残留卷留在这台 host runner 上；下一个 job 又撞名成 `/Volumes/legion 1`,
  #    而 `awk '{print $NF}'` 对带空格的卷名只取到末尾那个 `1` ⇒ 永远找不到 legion.app。
  #    只警告不清理，等于把这个坑留给下一次运行。
  warn "有残留的 legion dmg 挂载（上一轮崩在中途），尝试卸载："
  printf '%s\n' "$STALE" | sed 's/^/    /' >&2
  while IFS= read -r m; do
    [ -n "$m" ] || continue
    if hdiutil detach "$m" -quiet >/dev/null 2>&1; then
      ok "已卸载残留挂载：$m"
    else
      warn "卸不掉（可能有进程占用）：$m —— 打包可能失败，手动 hdiutil detach '$m'"
    fi
  done <<< "$STALE"
fi

# ── 3. 构建（签名 + 公证 app 由 Tauri 在构建时做）────────────────────────
# YAML 没写错也别指望它：Tauri 只在「凭据齐」时才公证，缺了只签名、不吭声。
if [ "$SKIP_BUILD" -eq 1 ]; then
  warn "--skip-build：不重新构建。⚠️ 产物必须是当前版本、且已经签+公证过（第 5 段会验）"
  warn "   重试公证（今天真用过）：改完凭据/网络后不用再等一轮编译"
else
  info "开始构建（mode=${MODE}，签 app → 公证 app → staple app → 打 dmg 由 Tauri 完成）"
  # ⚠️ build-macos.sh 末尾会打一句「要给别人试，得配 Developer ID 证书 + 公证」——
  #    那是它的静态提示（写于本脚本之前），本次已经由本脚本接管。**以本脚本末尾的终判为准。**
  info "（下面 build-macos.sh 末尾那句『得配证书 + 公证』是它的旧提示，忽略 —— 本脚本已接管）"
  build_attempt() {
    if [ ${#PASSTHRU[@]} -gt 0 ]; then
      "$REPO_ROOT/scripts/build-macos.sh" "${PASSTHRU[@]}"
    else
      "$REPO_ROOT/scripts/build-macos.sh"
    fi
  }

  # ── 公证的网络抖动：重试整个 build ─────────────────────────────────
  # ⚠️ app 的公证是 **Tauri 在构建内部做的**，本脚本拿不到那一步的控制权 ——
  #    它失败就是整条 build 失败。2026-12-02 实测：一次 `HTTPClientError.connectTimeout`
  #    （连 TCP 都没建起来，没有 HTTP 状态码 ⇒ 不是限流、不是被拒），
  #    废掉了前面 7m26s 的编译 + 签名，而 20 分钟前同一个 job 刚公证成功两次。
  # ⇒ 只对**能识别的网络错**重跑 build（增量编译，第二遍主要花在重新 bundle+签+公证）。
  # ⚠️ 不认识的错一律不重试：把真 bug 重试成绿的，比红着更难查。
  BUILD_RETRIES="${BUILD_RETRIES:-2}"
  is_network_flake() {
    grep -qiE 'HTTPClientError\.(connect|request)Timeout|NSURLErrorTimedOut|NSURLErrorNetworkConnectionLost|network connection was lost|connection reset by peer|Operation timed out' "$1"
  }
  attempt=0
  while :; do
    attempt=$((attempt + 1))
    BLOG="$(mktemp -t legion-build)"
    if build_attempt 2>&1 | tee "$BLOG"; then
      rm -f "$BLOG"
      break
    fi
    if ! is_network_flake "$BLOG"; then
      warn "构建失败，但这不像网络错（日志里没有 connectTimeout / timed out 之类）—— 不重试"
      die "构建失败（第 $attempt 次，非网络原因）。完整输出在上方；构建日志：$BLOG"
    fi
    if [ "$attempt" -gt "$BUILD_RETRIES" ]; then
      die "构建连续 $attempt 次因**网络**失败（Apple 侧建连超时）—— 不是公证被拒、不是凭据问题。
   本机到 Apple 的连接在抖动：过几分钟再跑；已经有产物时用 --skip-build 只补后半段。
   最后一份构建日志：$BLOG"
    fi
    warn "第 $attempt 次构建因网络失败（Apple 侧建连超时）—— 还剩 $(($BUILD_RETRIES + 1 - attempt)) 次额度"
    warn "  $(($attempt * 30)) 秒后重跑（增量编译，主要成本是重新 bundle + 签名 + 公证）"
    sleep $((attempt * 30))
  done
fi

# ── 4. 定位产物（问 cargo，不猜路径 —— 设了 CARGO_TARGET_DIR 时路径会变）──
TARGET_DIR="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')"
BUNDLE="$TARGET_DIR/universal-apple-darwin/$MODE/bundle"
APP="$BUNDLE/macos/legion.app"
DMG="$(ls -t "$BUNDLE"/dmg/*.dmg 2>/dev/null | head -1 || true)"

[ -d "$APP" ] || die "没找到 $APP —— 构建成功但产物不在预期位置"
[ -n "$DMG" ] || die "没找到 $BUNDLE/dmg/*.dmg —— 构建只出了 app？"

# 版本得对得上：取到的是上一版 dmg 时，后面每一步都会「绿得很正常」
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -n "$VERSION" ] || die "Cargo.toml 里没抽到 version（版本真源是 workspace 的 [workspace.package]）"
case "$(basename "$DMG")" in
  *"$VERSION"*) ;;
  *) die "dmg 文件名 ($(basename "$DMG")) 不含当前版本 $VERSION —— 拿到的可能是旧产物" ;;
esac
info "产物：${DMG}（版本 ${VERSION}）"

# ── 5. app 侧前置：Tauri 到底签了没、公证了没 ──────────────────────────
info "验 app（这一步红 ⇒ Tauri 的公证被跳过了，后面全白做）"
if ! codesign --verify --deep --strict --verbose=2 "$APP" 2>&1 | sed 's/^/    /'; then
  die "app 签名验证不过（codesign --verify --deep --strict 红了）"
fi
ARCHS="$(lipo -archs "$APP/Contents/MacOS/legion-webui" 2>/dev/null || echo '?')"
case "$ARCHS" in
  *x86_64*arm64*|*arm64*x86_64*) ok "架构：$ARCHS" ;;
  *) die "架构不对：${ARCHS}（universal 包应该两个都有）" ;;
esac

APP_SPCTL="$(spctl -a -vvv -t exec "$APP" 2>&1 || true)"
printf '%s\n' "$APP_SPCTL" | sed 's/^/    /'
case "$APP_SPCTL" in
  *accepted*) ;;
  *) die "app 没通过 Gatekeeper：
$APP_SPCTL
   最常见原因：公证凭据没生效（Tauri 静默跳过公证），或证书不是 Developer ID Application" ;;
esac
xcrun stapler validate "$APP" 2>&1 | tail -1 | sed 's/^/    /' || true

# ── 6. dmg 单独公证 + staple ────────────────────────────────────────────
# ⚠️⚠️ **「查不到状态」不是「没通过」**（2026-11-30 实测，就在本脚本上）。
#   `notarytool submit --wait` 会在**上传成功、等结果**时抛 `HTTPClientError.connectTimeout`，
#   输出里只有一行错误、没有 id。这时候 `notarytool history` 能看到本次提交在排队（`In Progress`）。
#   当成失败处理 ⇒ 人以为公证挂了，反复重跑，提交更多次、更堵。
# ⇒ 三态分开：Accepted / 真拒 / **查不到**（回查 history 判，不当失败也不当成功）。
SUB_STARTED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

# 回查本轮的提交状态：按文件名 + 「提交时刻不早于本轮起点」定位。
# ⚠️ 只按文件名匹配会把**上一次同名提交的 Accepted** 当成本轮结果 —— 假绿。
# 输出：`<id>\t<status>`（tab 分隔—— status 可能带空格如 `In Progress`）；查不到输出空。
query_submission() {
  xcrun notarytool history -f json \
    --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" 2>/dev/null \
  | python3 -c '
import json, sys, time
name, since = sys.argv[1], sys.argv[2]
def epoch(s):
    return time.mktime(time.strptime(s[:19], "%Y-%m-%dT%H:%M:%S"))
try:
    items = json.load(sys.stdin).get("history", [])
except Exception:
    sys.exit(0)
best = None
for it in items:
    if it.get("name") != name:
        continue
    try:
        if epoch(it.get("createdDate", "")) < epoch(since) - 5:
            continue
    except Exception:
        continue
    if best is None or it.get("createdDate", "") > best.get("createdDate", ""):
        best = it
if best:
    print(best.get("id", ""), best.get("status", ""), sep="\t")
' "$(basename "$DMG")" "$SUB_STARTED"
}

NOTARY_ID=""
if [ "$NOTARIZE" -eq 1 ]; then
  info "公证 dmg（Tauri 只公证 .app，dmg 是独立的一次提交）"
  NOTARY_LOG="$(mktemp -t legion-notary)"
  # ⚠️ 不靠退出码：只认 JSON 里的 status。见头注释②。
  xcrun notarytool submit "$DMG" \
    --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" \
    -f json --wait --timeout "$NOTARY_TIMEOUT" > "$NOTARY_LOG" 2>&1 || true
  NOTARY_STATUS="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1])).get("status",""))' "$NOTARY_LOG" 2>/dev/null || true)"
  NOTARY_ID="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1])).get("id",""))' "$NOTARY_LOG" 2>/dev/null || true)"

  # 拿不到状态（connectTimeout / 输出不是 JSON）⇒ 轮询 history，最多 NOTARY_RECHECK 次
  if [ -z "$NOTARY_STATUS" ]; then
    warn "submit 没回状态（常见：上传成功、等结果时连接超时）：$(head -1 "$NOTARY_LOG" | cut -c1-120)"
    warn "   不当失败处理，回查提交记录…"
    CHECKS="${NOTARY_RECHECK:-12}"
    while [ "$CHECKS" -gt 0 ]; do
      sleep "${NOTARY_RECHECK_INTERVAL:-15}"
      CHECKS=$((CHECKS - 1))
      RECHECK="$(query_submission || true)"
      NOTARY_ID="$(printf '%s' "$RECHECK" | cut -f1)"
      NOTARY_STATUS="$(printf '%s' "$RECHECK" | cut -f2)"
      case "$NOTARY_STATUS" in
        Accepted|Invalid|Rejected) break ;;
        *) NOTARY_STATUS="" ;;
      esac
      printf '   …还在排队（剩 %s 次）\n' "$CHECKS"
    done
  fi

  if [ "$NOTARY_STATUS" != "Accepted" ]; then
    sed 's/^/    /' "$NOTARY_LOG" >&2
    # 三种红要分开报：真拒 / 还在排队 / 根本没找到提交
    if [ -n "$NOTARY_ID" ] && [ -n "$NOTARY_STATUS" ]; then
      printf '   验详细原因：xcrun notarytool log %s --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID"\n' "$NOTARY_ID" >&2
      die "dmg 公证被拒（status=${NOTARY_STATUS}，id ${NOTARY_ID}）"
    fi
    if [ -n "$NOTARY_ID" ]; then
      die "dmg 公证**还在排队**（id ${NOTARY_ID}）—— 不是被拒，只是没等到结果
   先看：xcrun notarytool log $NOTARY_ID --apple-id \"\$APPLE_ID\" --password \"\$APPLE_PASSWORD\" --team-id \"\$APPLE_TEAM_ID\"
   ⇒ Accepted 后用 --skip-build 重跑（只补公证，不重编）"
    fi
    die "dmg 提交没成功（history 里找不到本轮的记录）
   手动确认：xcrun notarytool history --apple-id \"\$APPLE_ID\" --password \"\$APPLE_PASSWORD\" --team-id \"\$APPLE_TEAM_ID\"
   加 --skip-build 可以只重跑公证这一段（不用重编）"
  fi
  ok "dmg 公证 Accepted（id ${NOTARY_ID}）"
  info "staple dmg"
  xcrun stapler staple "$DMG" 2>&1 | tail -2 | sed 's/^/    /'
else
  warn "跳过 dmg 公证（--no-notarize）"
fi

# ── 7. dmg 侧终判：Gatekeeper 走的是另一条路径 ──────────────────────────
DMG_SPCTL="$(spctl -a -vv -t open --context context:primary-signature "$DMG" 2>&1 || true)"
printf '%s\n' "$DMG_SPCTL" | sed 's/^/    /'
case "$DMG_SPCTL" in
  *accepted*) ok "dmg 通过 Gatekeeper（source 应为 Notarized Developer ID）" ;;
  *) die "dmg 被拦：
$DMG_SPCTL
   ⚠️ 这一步红 = 用户双击就会被挡。别发出去。" ;;
esac

# ── 8. 模拟「下载来的包」：带上 quarantine 再验一遍 ─────────────────────
# ⚠️ 上面第 7 步验的是**磁盘上这份**，它没有隔离属性。
#    用户拿到的是浏览器下载的文件，带 com.apple.quarantine —— 那才是真正的路径。
if [ "$DOWNLOAD_CHECK" -eq 1 ]; then
  info "模拟下载：复制一份、打上 Safari 的 quarantine 属性、挂载、再验一次 app"
  QDIR="$(mktemp -d -t legion-qcheck)"
  MP=""
  cleanup_q() {
    if [ -n "$MP" ] && [ -d "$MP" ]; then hdiutil detach "$MP" -quiet >/dev/null 2>&1 || true; fi
    rm -rf "$QDIR"
  }
  trap cleanup_q EXIT INT TERM
  cp "$DMG" "$QDIR/downloaded.dmg"
  xattr -w com.apple.quarantine "0081;$(printf '%x' "$(date +%s)");Safari;" "$QDIR/downloaded.dmg"
  xattr -p com.apple.quarantine "$QDIR/downloaded.dmg" | sed 's/^/    /'
  hdiutil verify "$QDIR/downloaded.dmg" 2>&1 | tail -1 | sed 's/^/    /'
  MP="$QDIR/mnt"
  mkdir -p "$MP"
  # ⚠️ 不用 `hdiutil attach | tail -1 | awk '{print $NF}'` 取挂载点（2026-12-02 实测）：
  #    卷名撞名时 macOS 会命名成 `/Volumes/legion 1`，`$NF` 按空格切只取到 `1`,
  #    于是 `[ -d "$MP/legion.app" ]` 永远为假；而撞名的成因通常是**上一轮崩溃留下的残留卷**,
  #    所以这个错法一旦发生就会稳定复现。实测两个同 volname 的 dmg 依次挂载：
  #      raw=/dev/disk8s1\t...\t/Volumes/alex-test 1  →  awkNF=[1]
  # ⇒ 显式指定 -mountpoint，路径自己定，不再解析 hdiutil 的格式化输出。
  hdiutil attach -nobrowse -readonly -mountpoint "$MP" "$QDIR/downloaded.dmg" >/dev/null 2>&1 \
    || die "挂载失败：$QDIR/downloaded.dmg"
  [ -d "$MP/legion.app" ] \
    || die "挂载后没找到 legion.app（挂载点 $MP，里面有：$(ls -A "$MP" 2>/dev/null | tr '\n' ' '))
   ⚠️ trap 靠 MP 有效才能 detach —— 这里红了也不能把卷留在机器上。"
  Q_SPCTL="$(spctl -a -vvv -t exec "$MP/legion.app" 2>&1 || true)"
  printf '%s\n' "$Q_SPCTL" | sed 's/^/    /'
  case "$Q_SPCTL" in
    *accepted*) ok "带隔离属性的包也 accepted —— 用户双击这条路是通的" ;;
    *) die "带隔离属性的包被拦（而磁盘上那份是好的）：
$Q_SPCTL
   最常见原因：dmg 里装的 app 没 staple（顺序反了）。" ;;
  esac
  xcrun stapler validate "$MP/legion.app" 2>&1 | tail -1 | sed 's/^/    /' || true
  cleanup_q
  trap - EXIT INT TERM
else
  warn "跳过模拟下载（--no-download-check）—— 没验「带 quarantine 的那份」"
fi

# ── 9. 报告 ────────────────────────────────────────────────────────────
echo
ok "可以交付"
# ⚠️ 实测（2026-11-30）：每跑一次本节都会**重新提交公证 + staple**，而 staple 写票据
#    会改文件 ⇒ sha256 每次都变（同一个包连跑两次：990f25d7… → d898493b…）。
#    交付出去的那一份，公布 hash 之后**就别再跑这个脚本了**。
printf "   ⚠️ 每跑一次本脚本都会重新公证 + staple ⇒ sha256 会变；公布 hash 后别再重跑\n"
printf '   版本   %s\n' "$VERSION"
printf '   架构   %s\n' "$ARCHS"
printf '   大小   %s\n' "$(du -h "$DMG" | cut -f1)"
printf '   dmg    %s\n' "$DMG"
if [ -n "$NOTARY_ID" ]; then printf '   公证   %s\n' "$NOTARY_ID"; fi
printf '   sha256 %s\n' "$(shasum -a 256 "$DMG" | awk '{print $1}')"
echo
printf '   给用户的话：下载后双击 dmg，把 legion 拖进「应用程序」。\n'
printf '   ⚠️ 这个包只在本机验过（quarantine 是模拟的）。真机实测见 #700 S3 的验收项。\n'
