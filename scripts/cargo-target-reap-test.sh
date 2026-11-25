#!/usr/bin/env bash
# ============================================================================
# scripts/cargo-target-reap.sh 的判据测试（issue #953 的 6 条闸门）
#
# 跑法：bash scripts/cargo-target-reap-test.sh
# 也被 scripts/gate.sh 调用（不挂进闸门的测试等于没写）
#
# ⚠️ 每条断言的 reason 都是**精确字符串**，不是 `contains`。原因见
#    cargo-target-reap.sh 里 plan_reap 的注释：`预留名` 和 `无标记` 是两条
#    判据，合并成一条断言的话，将来只放宽一边时另一条照样绿。
# ============================================================================
set -uo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=cargo-target-reap.sh
. "$DIR/cargo-target-reap.sh"

PASS=0
FAIL=0

ok() {
  PASS=$((PASS + 1))
  printf '  \033[32m✅\033[0m %s\n' "$1"
}
no() {
  FAIL=$((FAIL + 1))
  printf '  \033[31m❌\033[0m %s\n' "$1"
  printf '       期望：[%s]\n' "$2"
  printf '       实际：[%s]\n' "$3"
}

# 期望 == 实际
eq() {
  if [ "$2" = "$3" ]; then ok "$1"; else no "$1" "$2" "$3"; fi
}

# 对一行事实表取判决 / 理由
verdict_of() { printf '%s|%s|%s|%s\n' "$1" "$2" "$3" "$4" | plan_reap | cut -d'|' -f1; }
reason_of()  { printf '%s|%s|%s|%s\n' "$1" "$2" "$3" "$4" | plan_reap | cut -d'|' -f3; }

printf '\n\033[1m▶ 纯函数判据（plan_reap）\033[0m\n'

# ── 闸门 ① 有标记 + repo_root 存在 → 不删 ──────────────────────────
eq "G1 有标记+repo_root存在 → KEEP"        KEEP "$(verdict_of wt-alive 1 'C:/GitHub/wt-alive' 1)"
eq "G1 reason 是 repo_root存在"            'repo_root存在' "$(reason_of wt-alive 1 'C:/GitHub/wt-alive' 1)"

# ── 闸门 ② 有标记 + repo_root 不存在 → 删 ──────────────────────────
eq "G2 有标记+repo_root不存在 → REAP"      REAP "$(verdict_of wt-dead 1 'C:/GitHub/wt-dead' 0)"
eq "G2 reason 是 repo_root不存在"          'repo_root不存在' "$(reason_of wt-dead 1 'C:/GitHub/wt-dead' 0)"

# ── 闸门 ③ 无标记 → 永不删（普通名字）────────────────────────────
eq "G3 无标记(普通名) → KEEP"              KEEP "$(verdict_of wt-nomark 0 '' 0)"
eq "G3 reason 是 无标记"                   '无标记' "$(reason_of wt-nomark 0 '' 0)"

# ── 闸门 ④ 预留名 + 无标记 → 永不删（**四条独立断言**）────────────
# issue 正文点名：这条不能跟闸门 ③ 合并成一条断言，否则只放宽一边时另一条照样绿。
for rn in debug release tmp flycheck0; do
  eq "G4 预留名 $rn + 无标记 → KEEP"       KEEP "$(verdict_of "$rn" 0 '' 0)"
  eq "G4 $rn 的 reason 是 预留名$rn"       "预留名$rn" "$(reason_of "$rn" 0 '' 0)"
done

# ── 闸门 ④b 预留名 + **有标记** + repo_root 不存在 → 仍然不删 ──────
# 这是我加的保守判据（issue 只写了「且无标记」）。理由：标记是弱证据，
# 谁都能往 G:\rust-target\debug 里写一个 json；而删错共享池的代价是所有
# worktree 下次全编。多留一个目录只占盘。
eq "G4b 预留名 debug + 有标记+孤儿 → 仍 KEEP"  KEEP "$(verdict_of debug 1 'C:/gone' 0)"
eq "G4b reason 仍是 预留名debug"              '预留名debug' "$(reason_of debug 1 'C:/gone' 0)"

# ── 大小写：DEBUG 在 Windows 上跟 debug 是同一个目录 ───────────────
eq "G4c DEBUG(大写) 也当预留名"            KEEP "$(verdict_of DEBUG 0 '' 0)"
eq "G4c DEBUG 的 reason 归一成小写"        '预留名debug' "$(reason_of DEBUG 0 '' 0)"

# ── 标记损坏（有文件但读不出 repo_root）→ 不删 ────────────────────
eq "G4d 标记缺 repo_root → KEEP"           KEEP "$(verdict_of wt-broken 1 '' 0)"
eq "G4d reason 是 标记缺repo_root"         '标记缺repo_root' "$(reason_of wt-broken 1 '' 0)"

# ── 名字里带预留词但不是预留名（如 debug-2）不应被误保 ───────────
eq "G4e debug-2 不是预留名（无标记→KEEP 无标记）" '无标记' "$(reason_of debug-2 0 '' 0)"
eq "G4f debug-2 有标记+孤儿 → REAP"        REAP "$(verdict_of debug-2 1 'C:/gone' 0)"

# ── 一个活一个死同时出现：不能串味 ────────────────────────────────
multi="$(printf 'wt-a|1|C:/GitHub/wt-a|1\nwt-b|1|C:/GitHub/wt-b|0\n' | plan_reap)"
eq "G2b 同一批里活的不删"  KEEP "$(printf '%s\n' "$multi" | sed -n '1p' | cut -d'|' -f1)"
eq "G2b 同一批里死的删"    REAP "$(printf '%s\n' "$multi" | sed -n '2p' | cut -d'|' -f1)"

printf '\n\033[1m▶ 端到端（文件系统 + 水位 + CI 判据）\033[0m\n'

TMP="$(mktemp -d 2>/dev/null || mktemp -d -t reap)"
trap 'rm -rf "$TMP"' EXIT

ROOT="$TMP/target"
mkdir -p "$ROOT/wt-alive" "$ROOT/wt-dead" "$ROOT/wt-nomark" "$ROOT/debug" "$ROOT/DEBUG2"
ALIVE="$TMP/GitHub/wt-alive"
mkdir -p "$ALIVE"

printf '{\n  "repo_root": "%s",\n  "created_at": "2026-11-25T01:04:14Z",\n  "by": "scripts/cargo-target-dir.sh"\n}\n' \
  "$ALIVE" > "$ROOT/wt-alive/.legion-target.json"
printf '{\n  "repo_root": "%s",\n  "created_at": "2026-11-25T01:04:14Z",\n  "by": "scripts/cargo-target-dir.sh"\n}\n' \
  "$TMP/GitHub/wt-dead" > "$ROOT/wt-dead/.legion-target.json"
echo "不是标记" > "$ROOT/wt-nomark/somefile"

# ── 闸门 ⑤ 水位：可用 < 水位 → 一个都不删 ─────────────────────────
out="$(bash "$DIR/cargo-target-reap.sh" --root "$ROOT" --min-free-gb 9999999 2>&1)"
eq "G5 可用 < 水位 → 打印跳过"  "1" "$(printf '%s\n' "$out" | grep -c '水位' || true)"
eq "G5 水位挡下时一个都不删"    "0" "$(printf '%s\n' "$out" | grep -c '回收 ' || true)"

# ── 闸门 ⑥ 路径含 ci-runs → 不碰 ──────────────────────────────────
mk_ci="$TMP/rust-target-ci-runs"
mkdir -p "$mk_ci/wt-dead"
printf '{"repo_root": "%s"}\n' "$TMP/GitHub/wt-dead" > "$mk_ci/wt-dead/.legion-target.json"
out="$(bash "$DIR/cargo-target-reap.sh" --root "$mk_ci" --min-free-gb 0 2>&1)"
eq "G6 ci-runs 下跳过"          "1" "$(printf '%s\n' "$out" | grep -c 'CI 回收链' || true)"
eq "G6 ci-runs 下不产生回收计划" "0" "$(printf '%s\n' "$out" | grep -c '回收 ' || true)"

# ── dry-run 默认不删 ──────────────────────────────────────────────
out="$(bash "$DIR/cargo-target-reap.sh" --root "$ROOT" --min-free-gb 0 2>&1)"
eq "dry-run 报出 wt-dead 待回收"  "1" "$(printf '%s\n' "$out" | grep -c '回收  wt-dead' || true)"
eq "dry-run 报出 wt-alive 保留"   "1" "$(printf '%s\n' "$out" | grep -c '保留  wt-alive' || true)"
eq "dry-run 报出 wt-nomark 保留"  "1" "$(printf '%s\n' "$out" | grep -c '保留  wt-nomark' || true)"
eq "dry-run 报出 debug 保留"      "1" "$(printf '%s\n' "$out" | grep -c '保留  debug' || true)"
eq "dry-run 之后 wt-dead 还在"    "yes" "$([ -d "$ROOT/wt-dead" ] && echo yes || echo no)"

# ── --apply 真删，且只删该删的 ────────────────────────────────────
out="$(bash "$DIR/cargo-target-reap.sh" --root "$ROOT" --min-free-gb 0 --apply 2>&1)"
eq "apply 删掉 wt-dead"        "no"  "$([ -d "$ROOT/wt-dead" ] && echo yes || echo no)"
eq "apply 留下 wt-alive"       "yes" "$([ -d "$ROOT/wt-alive" ] && echo yes || echo no)"
eq "apply 留下 wt-nomark"      "yes" "$([ -d "$ROOT/wt-nomark" ] && echo yes || echo no)"
eq "apply 留下 debug"          "yes" "$([ -d "$ROOT/debug" ] && echo yes || echo no)"

# ── 标记里的反斜杠转义要还原 ──────────────────────────────────────
eq "_read_repo_root 还原 \\\\ 转义" \
  'C:\GitHub\wt-x' \
  "$(printf '{"repo_root": "C:\\\\GitHub\\\\wt-x"}' > "$TMP/m.json"; _read_repo_root "$TMP/m.json")"

printf '\n\033[1m▶ 路径写法归一（真实世界的两种写法）\033[0m\n'

# ⚠️ 这一节存在的理由：G8 系列曾经是**自证的** —— 桩里的 cmdline 是拿
#    同一个 $ROOT 变量拼的，形式和被比对的完全一样，怎么都能对上。
#    真机的 cargo 报的是 `C:/Users/.../Temp/...` 正斜杠形式，而 mktemp 给的是
#    `/tmp/...`，于是真机**静默地把它删了**。
#    ⇒ 这里的 hay 全部写成**字面量**，不碰被比对的那个变量。
_WIN='C:\Users\kalul\AppData\Local\Temp\probe\target\WT-Held'
_MSYS='C:/Users/kalul/AppData/Local/Temp/probe/target/wt-held'

m() { if _cmdline_mentions_dir "$1" "$2"; then echo hit; else echo miss; fi; }

eq "G9a 反斜杠+大写 vs 正斜杠小写 → 命中" hit \
  "$(m "\"cargo.exe\" build --target-dir $_WIN" "$_MSYS")"
eq "G9b 带引号的路径 → 命中" hit \
  "$(m "\"cargo.exe\" build --target-dir \"$_MSYS\"" "$_MSYS")"
eq "G9c 子目录（debug/deps）→ 命中" hit \
  "$(m "rustc --out-dir $_MSYS/debug/deps" "$_MSYS")"
eq "G9d 行尾结束 → 命中" hit \
  "$(m "cargo build --target-dir $_MSYS" "$_MSYS")"

# 前缀碰撞：wt-held 不能因为 wt-held2 而被当成「被占」
eq "G9e wt-held2 不算 wt-held 命中" miss \
  "$(m "cargo build --target-dir ${_MSYS}2" "$_MSYS")"
eq "G9f 完全无关的目录 → 不命中" miss \
  "$(m "cargo build --target-dir C:/other/target/x" "$_MSYS")"

# _canon_root：MSYS 的 /tmp 和 Windows 的 C:/Users/.../Temp 是同一个目录
_cr="$(_canon_root /tmp/x)"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    eq "G9g MSYS 的 /tmp/x 归一成盘符形式" yes \
      "$(printf '%s' "$_cr" | grep -qE '^[A-Za-z]:/' && echo yes || echo no)"
    ;;
  *)
    eq "G9g 非 Windows 上保持原样" "/tmp/x" "$_cr"
    ;;
esac

printf '\n\033[1m▶ 进程持有判据（_dir_held）\033[0m\n'

# ⚠️ 这几条验的是**失败放行**那个 bug：取不到进程表时，脚本到底删不删。
#    第一版写的是「取不到 → 当成没人拿 → 照删」（G7 会红）。
stub_fail()  { _proc_cmdlines() { return 1; }; }
# ⚠️ 不能用 `"$1"` —— bash 是**动态作用域**，而 _proc_cmdlines 的调用链
#    是 _dir_held → _proc_cmdlines，不经过 stub_holds，拿不到它的局部变量。
stub_holds() { _proc_cmdlines() { printf 'cargo.exe test --target-dir %s\\debug\n' "$STUB_DIR"; }; }
stub_other() { _proc_cmdlines() { printf 'cargo.exe build --target-dir C:/elsewhere\n'; }; }
stub_empty() { _proc_cmdlines() { :; }; }

# ⚠️ `x=0; _dir_held ... || x=$?` 不是冗长 —— 被 source 的脚本头部有
# `set -e`，它会**漏进本测试 shell**。直接写 `_dir_held ...; eq "$?"`
# 的话，返回非零那一行会把整个测试脚本掐掉（实测：exit 2，后面一条
# 断言都不跑，而输出看起来像「刚刚开始新一节」）。
held=0; stub_fail;              _dir_held "$ROOT/wt-dead" || held=$?
eq "G7 取不到进程表 → 返回 2（不知道）" 2 "$held"
held=0; STUB_DIR="$ROOT/wt-dead"; stub_holds; _dir_held "$ROOT/wt-dead" || held=$?
eq "G8 有 cargo 指着它 → 返回 1" 1 "$held"
held=0; stub_other;             _dir_held "$ROOT/wt-dead" || held=$?
eq "G8b cargo 指的是别的目录 → 返回 0" 0 "$held"
held=0; stub_empty;             _dir_held "$ROOT/wt-dead" || held=$?
eq "G8c 进程表空 → 返回 0" 0 "$held"

unset -f stub_fail stub_holds stub_other stub_empty

printf '\n\033[1m▶ 汇总\033[0m\n'
printf '  通过 %d，失败 %d\n' "$PASS" "$FAIL"
if [ "$FAIL" -ne 0 ]; then
  printf '\033[31m  ❌ 判据测试没过\033[0m\n'
  exit 1
fi
printf '\033[32m  🎉 全部通过\033[0m\n'
