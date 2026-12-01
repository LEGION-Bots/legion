#!/bin/bash
# verify-deb.sh —— legion 的 deb「装到干净系统上到底缺不缺库、跑不跑得起来」的真机验证
#
# 两种用法：
#   bash scripts/verify-deb.sh <deb>              在当前环境里验（要 root，**会真的装包**）
#   bash scripts/verify-deb.sh --in-docker <deb>  自动起 ubuntu:22.04 容器验（要 docker + 联网）
#
# ⭐ 为什么需要它：deb 不 bundle webkit，靠发行版提供。「装到干净系统上会不会缺库」是这条路
#    唯一剩下的风险，而 build-linux.sh 自证那一段明确不验它（要真桌面）。所以判据得有入口。
#
# 三种结局，**在实现上分开**（假绿比假红更危险）：
#   VERDICT=PASS            exit 0  装了、依赖齐、GLIBC 够、xvfb 里真起来了
#   VERDICT=FAIL            exit 1  装不上 / 缺库 / 启动崩 —— 真问题
#   VERDICT=HARNESS_BROKEN  exit 2  探针自己坏了（deb 不在、工具装不上、跑错环境）
#                                  —— 不算失败也不算通过，**绝不与 PASS 混**
#
# ⚠️ 默认只允许在容器里跑：第 4 步会 `apt-get install -f`，那可能升级/新增系统包。
#    在真机上跑要显式加 `--i-know-what-im-doing`。
#
# 已知边界（不假装验了）：
#   · 验的是「进程起来了 + 日志里有 server 就绪」，**不是**「界面好看」—— 那要人眼看
#   · 只用 xvfb 的软件渲染，验不出 GPU/EGL 那条路（e3 上 NVIDIA EGL 告警就属于那一类）
set -uo pipefail
# 不加 -e：第 3 步 `dpkg -i` 在干净系统上**预期**会失败（缺依赖），那是流程的一部分。

pass()   { echo; echo "VERDICT=PASS tag=${TAG:-unknown}";           exit 0; }
fail()   { echo; echo "VERDICT=FAIL tag=${TAG:-unknown} reason=$1"; exit 1; }
broken() { echo; echo "VERDICT=HARNESS_BROKEN tag=${TAG:-unknown} reason=$1"; exit 2; }

# ── 0. 参数 ────────────────────────────────────────────────────────────
ARG_ALLOW_HOST=0
ARG_DOCKER=0
DEB=""
for a in "$@"; do
  case "$a" in
    --in-docker)              ARG_DOCKER=1 ;;
    --i-know-what-im-doing)   ARG_ALLOW_HOST=1 ;;
    -h|--help)                sed -n '2,26p' "$0"; exit 0 ;;
    -*)                       broken "不认识的参数：$a" ;;
    *)                        DEB="$a" ;;
  esac
done

# ── 0b. --in-docker：自己起容器，把 deb 和本脚本都只读挂进去 ───────────
if [ "$ARG_DOCKER" -eq 1 ]; then
  [ -n "$DEB" ]            || broken "用法：$0 --in-docker <deb>"
  [ -f "$DEB" ]            || broken "deb 不在：$DEB"
  DEB_ABS="$(cd "$(dirname "$DEB")" && pwd)/$(basename "$DEB")"
  SELF_ABS="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"
  [ -f "$SELF_ABS" ]       || broken "取不到自己的绝对路径（$0）"
  DOCKER_BIN="${DOCKER:-docker}"
  command -v "$DOCKER_BIN" >/dev/null 2>&1 || broken "docker 不在（可用 \$DOCKER 指定）"
  IMG="${IMG:-ubuntu:22.04}"
  echo "=== 起容器 ${IMG}（宿主机 $(uname -srm)）==="
  echo "    deb  = $DEB_ABS"
  echo "    脚本 = $SELF_ABS"
  # /dev/fuse 不需要；xvfb 走软件渲染。--rm 保证不残留。
  "$DOCKER_BIN" run --rm \
    -e "TAG=${TAG:-docker}" \
    -v "$DEB_ABS:/pkg/legion.deb:ro" \
    -v "$SELF_ABS:/pkg/verify-deb.sh:ro" \
    "$IMG" bash /pkg/verify-deb.sh /pkg/legion.deb
  RC=$?
  echo
  echo "container_exit=$RC"
  case "$RC" in
    0|1|2) exit "$RC" ;;
    *)     echo "VERDICT=HARNESS_BROKEN tag=${TAG:-docker} reason=容器自己挂了（exit=${RC}）"; exit 2 ;;
  esac
fi

TAG="${TAG:-unknown}"
LOG=/tmp/legion-run.log

# ── 1. 环境自证（探针自己的前提）────────────────────────────────────────
echo "=== 1. 环境自证 ==="
[ -f /etc/os-release ] || broken "没有 /etc/os-release（不是 Linux？）"
. /etc/os-release
echo "os=$PRETTY_NAME"

if [ -f /.dockerenv ] || [ -f /run/.containerenv ]; then
  echo "env=container"
elif [ "$ARG_ALLOW_HOST" -eq 1 ]; then
  echo "env=host（已显式 --i-know-what-im-doing，继续；注意第 4 步会改这台机器）"
else
  broken "这是真机不是容器 —— 第 4 步 apt-get install -f 会改宿主系统。要跑就加 --i-know-what-im-doing，或用 --in-docker"
fi

[ -n "$DEB" ] || broken "用法：$0 <deb>"
echo "deb=$DEB"
# 「盘上没有」和「包装坏了」长得像但完全不同：dpkg 对前者也会给一段像坏包的报错。
[ -f "$DEB" ] || broken "deb 不在：$DEB"
DEB_SIZE=$(stat -c%s "$DEB" 2>/dev/null || echo 0)
case "$DEB_SIZE" in ''|*[!0-9]*) broken "拿不到 deb 大小";; esac
echo "deb_size=$DEB_SIZE"
# 半截产物 / 打错的空文件：太小就不值得往后走（14~20MB 是正常量级）
[ "$DEB_SIZE" -gt 1048576 ] || broken "deb 只有 $DEB_SIZE 字节 —— 半截产物或不是 deb，别拿它当「装不上」"
command -v dpkg     >/dev/null 2>&1 || broken "dpkg 不在"
command -v dpkg-deb >/dev/null 2>&1 || broken "dpkg-deb 不在"
command -v ldd      >/dev/null 2>&1 || broken "ldd 不在"

# ── 2. control ────────────────────────────────────────────────────────
echo
echo "=== 2. control ==="
# 读不出来就不是合法 deb —— dpkg-deb 自己就是判据
dpkg-deb -f "$DEB" Package Version Architecture Depends || broken "dpkg-deb -f 读不出 control"
DEB_DEPENDS="$(dpkg-deb -f "$DEB" Depends 2>/dev/null || true)"
[ -n "${DEB_DEPENDS:-}" ] || fail "Depends 是空的 —— 装到干净系统上必缺库"
echo "depends_nonempty=yes"

# ── 3. dpkg -i（先不补依赖，看它自己报什么）────────────────────────────
echo
echo "=== 3. dpkg -i（干净系统上 rc!=0 是**预期**：缺依赖）==="
DPKG_OUT="$(dpkg -i "$DEB" 2>&1)"
DPKG_RC=$?
echo "$DPKG_OUT" | tail -20
echo "dpkg_i_rc=$DPKG_RC"

# ── 4. 补依赖 ─────────────────────────────────────────────────────────
echo
echo "=== 4. apt-get update + install -f ==="
export DEBIAN_FRONTEND=noninteractive
UPD_OUT="$(apt-get update -qq 2>&1)"
UPD_RC=$?
[ "$UPD_RC" -eq 0 ] || { echo "$UPD_OUT" | tail -10; broken "apt-get update 失败（rc=${UPD_RC}）—— 没网/源坏了，多半是探针问题"; }
FIX_OUT="$(apt-get install -f -y 2>&1)"
FIX_RC=$?
echo "$FIX_OUT" | tail -25
echo "apt_fix_rc=$FIX_RC"
[ "$FIX_RC" -eq 0 ] || fail "apt-get install -f 失败（依赖解不开，rc=${FIX_RC}）"

# ── 5. 装上了吗 ────────────────────────────────────────────────────────
echo
echo "=== 5. 装上了吗 ==="
dpkg -s legion >/dev/null 2>&1 || fail "dpkg -s legion 说没装"
dpkg -s legion | grep -E '^(Status|Version):'
BIN=/usr/bin/legion-webui
[ -f "$BIN" ] || fail "包装上了但 $BIN 不存在"
[ -x "$BIN" ] || fail "$BIN 不可执行"
echo "bin=$BIN size=$(stat -c%s "$BIN")"

# ── 6. ldd：动态库齐不齐 ───────────────────────────────────────────────
echo
echo "=== 6. ldd ==="
LDD_OUT="$(LC_ALL=C ldd "$BIN" 2>&1)"
LDD_RC=$?
if printf '%s' "$LDD_OUT" | grep -q 'not found'; then
  printf '%s\n' "$LDD_OUT" | grep 'not found' | head -10
  fail "ldd 报 not found（上面这几行）"
fi
# ⚠️ ldd 对静态/坏二进制会非 0 并说「not a dynamic executable」——
#    那是探针崩，不是「库齐了」。这两件事必须分开。
[ "$LDD_RC" -eq 0 ] || { printf '%s\n' "$LDD_OUT" | head -10; broken "ldd 自己失败（rc=${LDD_RC}），不能拿它当「库齐」"; }
LDD_N=$(printf '%s\n' "$LDD_OUT" | grep -c '=>')
echo "ldd_ok（$LDD_N 个依赖全部解析）"

# ── 7. GLIBC 底线 ─────────────────────────────────────────────────────
# 这条防的是「构建机哪天升级了，deb 的受众悄悄缩小，而且没东西报警」。
# 在有桌面的更宽松系统（24.04/26.04）上跑时，它才是唯一的分辨力来源。
echo
echo "=== 7. GLIBC 底线（目标 <= ${TARGET_GLIBC:-2.35} = Ubuntu 22.04）==="
if ! command -v readelf >/dev/null 2>&1; then
  apt-get install -y -qq binutils >/dev/null 2>&1
  command -v readelf >/dev/null 2>&1 || broken "readelf 装不上（binutils）—— 量不出 GLIBC 底线"
fi
readelf -h /bin/sh >/dev/null 2>&1 || broken "readelf 装上了但跑不动（正对照失败）"
MAX_GLIBC=$(readelf --version-info "$BIN" 2>/dev/null \
  | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' \
  | sed 's/^GLIBC_//' | sort -V | tail -1)
[ -n "$MAX_GLIBC" ] || broken "二进制里一个 GLIBC_ 版本符号都没找到（静态链？还是 readelf 读错了）"
TARGET_GLIBC="${TARGET_GLIBC:-2.35}"
echo "max_glibc_needed=$MAX_GLIBC target=$TARGET_GLIBC"
# ver_le A B  =>  A <= B
ver_le() { [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | head -1)" = "$1" ]; }
ver_le "$MAX_GLIBC" "$TARGET_GLIBC" \
  || fail "二进制要 GLIBC ${MAX_GLIBC}，超过目标 $TARGET_GLIBC —— 这个构建机出的包，$(echo "$PRETTY_NAME") 装得上但老发行版装不上"
echo "glibc_ok=yes"

# ── 8. xvfb 里真启动 ──────────────────────────────────────────────────
echo
echo "=== 8. xvfb 里真启动（25 秒）==="
apt-get install -y -qq xvfb >/dev/null 2>&1
command -v xvfb-run >/dev/null 2>&1 || broken "xvfb-run 装不上 —— 起不了无头显示，验不了启动这一条"
command -v Xvfb     >/dev/null 2>&1 || broken "Xvfb 装不上"

rm -f "$LOG"
timeout 25 xvfb-run -a "$BIN" >"$LOG" 2>&1
RUN_RC=$?
echo "app_exit=${RUN_RC}（124 = 活着被 timeout 杀，这是**好**结果）"
echo "--- 运行日志（头 40 行）---"
head -40 "$LOG" 2>/dev/null || echo "(无日志)"
echo "--- 完 ---"

# 判据 A：加载/崩溃类错误 —— **形态要一次收全**。
# 这一行是踩过坑的：第一版只认 `error while loading`，漏了 `symbol lookup error`
# 和 `undefined symbol`（AppImage 在 22.04 上就是这么假绿的），后来又漏了
# core dump / GL 驱动（`Couldn't open libGLESv2.so.2` + core dumped 被判「无加载错误」）。
LOAD_ERR='error while loading shared libraries|GLIBC_[0-9.]+ not found|cannot open shared object|symbol lookup error|undefined symbol|Segmentation fault|core dumped|Aborted'
if grep -qEi "$LOAD_ERR" "$LOG" 2>/dev/null; then
  echo "❌ 日志里有加载/崩溃类错误："
  grep -Ei "$LOAD_ERR" "$LOG" | head -5
  fail "启动期出错（见上）"
fi
if [ "$RUN_RC" -eq 134 ] || [ "$RUN_RC" -eq 139 ]; then
  fail "进程崩了（exit=${RUN_RC}：SIGABRT/SIGSEGV）"
fi

# 判据 B：它到底起来没起来。
# 光「没报错」不算起来 —— **静默失败也是没报错**。必须有日志证据。
if grep -qE '已就绪|http://127\.0\.0\.1|server.*started' "$LOG" 2>/dev/null; then
  echo "✅ 日志里看到启动证据："
  grep -E '已就绪|http://127\.0\.0\.1|server.*started' "$LOG" | head -3
elif [ "$RUN_RC" -eq 124 ]; then
  echo "⚠️  没抓到启动日志，但进程活到超时 —— 判 PASS 但标记弱证据"
else
  fail "进程提前退出（exit=${RUN_RC}）且没有启动证据"
fi

pass
