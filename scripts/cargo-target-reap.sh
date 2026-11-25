#!/usr/bin/env bash
# ============================================================================
# 回收 <CARGO_TARGET_DIR>/<worktree名> 里**已经死了**的 per-worktree target
# （issue #953 的「回收半」；「标记半」是 scripts/cargo-target-dir.sh）
#
#   ./scripts/cargo-target-reap.sh                  # dry-run，只打印计划
#   ./scripts/cargo-target-reap.sh --apply          # 真删
#   ./scripts/cargo-target-reap.sh --min-free-gb 200
#   ./scripts/cargo-target-reap.sh --root G:/rust-target
#
# ## 判据：孤儿，不是年龄（#953 正文已论证过为什么不能用时间）
#
# 「近 N 分钟没写入」**不成立**，实测过：一个正在被 `cargo test --workspace`
# 使用的目录完全可以连续十几分钟不落盘（链接阶段、测试执行阶段）。拿一个会
# 漏的信号当闸门，等于没有闸门。
#
# 唯一的身份判据是**标记文件**：
#
#   <root>/<name>/.legion-target.json  →  { "repo_root": "<创建它的 worktree 绝对路径>", ... }
#
# 一个拆分目录只在**它记录的 repo_root 已经不存在**时才可回收。这是身份判据
# 而不是时间判据：worktree 没了 ⇒ 没有任何合法的 cargo 还会把
# CARGO_TARGET_DIR 指向那里 ⇒ 不需要猜「现在有没有人在编译」。
#
# ## ⚠️ 这单真正的雷：名字不可信（两个方向）
#
# `G:\rust-target` 下的 `debug` / `release` / `tmp` / `flycheck0` **长得跟
# worktree 名一模一样**，但它们其实是共享池自己的布局。按名字推断会走到：
#
#     <GitHub>/debug 不存在 ⇒ 判「孤儿」⇒ 删 G:\rust-target\debug ⇒ 共享池被清
#
# 所以：**没有标记的一律永不删**。
#
# 反过来也有结论：名字**像**预留布局的，不管有没有标记都不碰。这个不对称是
# 故意的 —— 「名字不可信」意味着不能拿名字**宣告它是孤儿**（激进方向），但
# 拿名字**宣告它危险**（保守方向）是安全的。多留一个目录的代价是占盘；删错
# 一个共享池的代价是所有 worktree 下次全编。
#
# ## 纯函数是哪个
#
# `plan_reap` —— 吃 stdin 的「事实表」，吐「判决」，**完全不碰文件系统**。
# 文件系统查询在 `_collect_candidates` 里做，两者分开才能在测试里喂假事实，
# 不用造真目录（闸门 6 条就全落在纯函数上，见 cargo-target-reap-test.sh）。
# ============================================================================
set -euo pipefail

# 只在真 tty 上上色。否则管道/重定向里会夹 ANSI 转义码，让「grep 输出」这种
# 最自然的用法失效 —— 测试里已经踩过一次（grep '回收  wt-dead' 匹配不到）。
if [ -t 1 ]; then
  C_DIM=$'\033[2m'; C_YEL=$'\033[33m'; C_RED=$'\033[31m'
  C_GRN=$'\033[32m'; C_RST=$'\033[0m'
else
  C_DIM=''; C_YEL=''; C_RED=''; C_GRN=''; C_RST=''
fi

# bash 3.2（macOS 自带）没有 ${var,,}，用 tr 转小写
_lc() { printf '%s' "$1" | tr 'A-Z' 'a-z'; }

# ── 纯函数：判据 ────────────────────────────────────────────────────
#
# 输入（stdin，每行 4 列，`|` 分隔）：
#   name | has_marker(0/1) | repo_root | repo_root_exists(0/1)
#
# 输出（stdout，每行 3 列，`|` 分隔）：
#   REAP|KEEP | name | reason
#
# ⚠️ **为什么是 `|` 不是 TAB**：`IFS=$'\t' read` 会把**连续的 IFS 空白**
#    当成一个分隔符 ⇒ 空的 `repo_root` 字段被吞掉，后面的 `root_exists`
#    顶到 `repo_root` 的位置。于是「标记缺 repo_root」被静默判成「孤儿」。
#    （2026-11-25 实测踩到，测试 G4d 当场变红。）`|` 不是 whitespace，
#    bash 会保留空字段；而且 Windows 文件名不允许 `|`，路径里不可能撞。
#
# reason 是**精确的**字符串，测试按它断言 —— 这是故意的：
# issue #953 的闸门 #4 明写「预留名」和「无标记」不能合并成一条断言，否则
# 将来只放宽一边时，另一条照样绿，看着像判据还在。让两条判据各自有独立的
# reason，才拆得掉、才红得了。
plan_reap() {
  local name has_marker repo_root root_exists name_lc
  while IFS='|' read -r name has_marker repo_root root_exists; do
    [ -n "${name:-}" ] || continue
    name_lc="$(_lc "$name")"

    # 判据 ①：预留名 —— 共享池自己的布局，有无标记都不碰
    case " debug release tmp flycheck0 " in
      *" $name_lc "*)
        printf 'KEEP|%s|预留名%s\n' "$name" "$name_lc"
        continue
        ;;
    esac

    # 判据 ②：没有标记 —— 判据只认标记，不认目录名
    if [ "${has_marker:-0}" != "1" ]; then
      printf 'KEEP|%s|无标记\n' "$name"
      continue
    fi

    # 判据 ③：标记在但读不出 repo_root —— 标记损坏，不敢动
    if [ -z "${repo_root:-}" ]; then
      printf 'KEEP|%s|标记缺repo_root\n' "$name"
      continue
    fi

    # 判据 ④：repo_root 还在 —— 活的 worktree
    if [ "${root_exists:-0}" = "1" ]; then
      printf 'KEEP|%s|repo_root存在\n' "$name"
      continue
    fi

    # 判据 ⑤：有标记 + repo_root 已不存在 ⇒ 孤儿
    printf 'REAP|%s|repo_root不存在\n' "$name"
  done
}

# ── 文件系统层（不可测，覆盖薄）──────────────────────────────────────

# 从标记 JSON 里取 repo_root。不引 jq（不一定装），纯 sed。
# JSON 里的 `\\` 是转义过的反斜杠，取出来要还原（git rev-parse 在 Windows
# 上多半给正斜杠，但手工写的标记可能是反斜杠）。
_read_repo_root() {
  local file="$1" raw
  raw="$(sed -n 's/.*"repo_root"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$file" 2>/dev/null | head -1)"
  [ -n "$raw" ] || { printf ''; return 0; }
  raw="${raw//\\\\/\\}"
  printf '%s' "$raw"
}

# 吐「事实表」给 plan_reap。只查事实，不下结论。
_collect_candidates() {
  local root="$1" d name has_marker repo_root exists
  [ -d "$root" ] || return 0
  for d in "$root"/*/; do
    [ -d "$d" ] || continue
    name="$(basename "$d")"
    has_marker=0; repo_root=""; exists=0
    if [ -f "$d/.legion-target.json" ]; then
      has_marker=1
      repo_root="$(_read_repo_root "$d/.legion-target.json")"
      if [ -n "$repo_root" ] && [ -d "$repo_root" ]; then
        exists=1
      fi
    fi
    printf '%s|%s|%s|%s\n' "$name" "$has_marker" "$repo_root" "$exists"
  done
}

# 分区可用 GB。POSIX `df -Pk` 的第四列是 1K 块。
_free_gb() {
  local p="$1" kb
  kb="$(df -Pk "$p" 2>/dev/null | awk 'NR==2 {print $4}')"
  [ -n "${kb:-}" ] || { printf ''; return 0; }
  printf '%s' "$((kb / 1024 / 1024))"
}

# 真删。
#
# ⚠️ 2026-11-25 实测：git-bash 里 **`cmd //c rmdir /s /q <path>` 不可用** ——
#    MSYS 会把 `/s` `/q` 当成路径去转换，cmd 收到的是 `/s -> C:/Program Files/Git/s`，
#    报 `Parameter format not correct - "Q:"`。而且它只是 **rc=1 静默失败**，看
#    输出像「删了但没删掉」。实测 `rm -rf` 才对（同一次链路对照，见测试
#    G7）。慢一点，但慢比错好。
_remove_dir() {
  rm -rf "$1"
}

# 把路径归一成同一种写法：小写 + 反斜杠变正斜杠 + 去尾分隔符。
#
# 不归一的话，同一目录在不同来源里长得完全不一样：
#   mktemp 给的     /tmp/tmp.xxx/probe/target/wt-held        （MSYS）
#   cargo 报的      C:/Users/kalul/AppData/Local/Temp/...     （Windows 正斜杠）
#   CARGO_TARGET_DIR G:\rust-target\legion-wt-x                （反斜杠）
# 直接子串比 ⇒ 永远匹配不到 ⇒ 永远判「没人拿」。
_norm_path() {
  local p="$1"
  p="${p//\\//}"
  while [ "${p%/}" != "$p" ]; do p="${p%/}"; done
  printf '%s' "$p" | tr 'A-Z' 'a-z'
}

# 命令行里有没有**作为一个路径出现**这个目录（或它的子目录）。
#
# ⚠️ 不能只用 `case $hay in *"$d"*)` —— 那会把 `.../wt-held2` 当成
#    `.../wt-held` 的命中。要求后面跟的是边界：行尾 / 空格 / 斜杠 / 引号 / TAB。
_cmdline_mentions_dir() {
  local hay dir
  hay="$(_norm_path "$1")"
  dir="$(_norm_path "$2")"
  [ -n "$dir" ] || return 1
  case "$hay" in
    *"$dir")           return 0 ;;
    *"$dir "*)         return 0 ;;
    *"$dir/"*)         return 0 ;;
    *"$dir\""*)        return 0 ;;
    *"$dir"$'\t'*)     return 0 ;;
  esac
  return 1
}

# 把 root 归一成 Windows 正斜杠形式（`C:/...`）。
# 不归一的话，MSYS 给的 `/tmp/x` 和 cargo 报的 `C:/Users/.../Temp/x` 是
# **同一个目录的两个名字**，任何字符串比较都不可能对上。
_canon_root() {
  local r="$1"
  if command -v cygpath >/dev/null 2>&1; then
    case "$(uname -s)" in
      MINGW*|MSYS*|CYGWIN*)
        if _cg="$(cygpath -m "$r" 2>/dev/null)" && [ -n "$_cg" ]; then
          printf '%s' "$_cg"
          return 0
        fi
        ;;
    esac
  fi
  printf '%s' "$r"
}

# 把「可能指向 target 的进程命令行」全部打出来（不判断，只取事实）。
#
# 单独抽出来是为了**能测**：测试里把它桩成「取不到」或「给一行假的」，
# 就能验 `_dir_held` 在两种输入下的行为（G7 / G8）。
#
# ⚠️ 取不到时返回 **1**，不是返回空串假装「没有进程」。
_proc_cmdlines() {
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*)
      command -v powershell >/dev/null 2>&1 || return 1
      powershell -NoProfile -Command \
        "Get-CimInstance Win32_Process -Filter \"Name='cargo.exe' OR Name='rustc.exe'\" | Select-Object -ExpandProperty CommandLine" \
        2>/dev/null || return 1
      ;;
    *)
      command -v ps >/dev/null 2>&1 || return 1
      ps -eo args 2>/dev/null || return 1
      ;;
  esac
}

# 有没有进程正拿着这个目录。
#
# 返回：0 = 确定没人拿，1 = 有人拿，2 = **取不到进程表，不知道**
#
# ⚠️ 只看 cargo 不够：`rustc` 是 cargo 的**子进程**，它的 cmdline 里带
# `--out-dir <dir>\debug\deps`。两者都要扫（#953 正文点了这条）。
#
# ⚠️⚠️ **不知道 → 按「有人拿」处理（fail-closed）**。
#    第一版写的是「取不到就当空，照删」—— 那是个**失败放行**的安全检查：
#    powershell 没装 / 被策略禁掉 / ps 挂在 NFS 上超时，脚本都会静默地
#    把一道该拦的闸门变成放行，而输出看着一切正常。
#    删错一个活着的 target 的代价是别人的编译白干（甚至报错排查半天），
#    而「今天没删」的代价只是下次再跑一遍。
_dir_held() {
  local d="$1" hay rc=0
  d="${d%/}"
  hay="$(_proc_cmdlines)" || rc=$?
  if [ "$rc" -ne 0 ]; then
    return 2
  fi
  [ -n "$hay" ] || return 0
  if _cmdline_mentions_dir "$hay" "$d"; then
    return 1
  fi
  return 0
}

# ── 主流程 ──────────────────────────────────────────────────────────

usage() {
  sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
}

main() {
  local apply=0 min_free_gb=200 root="${CARGO_TARGET_DIR:-}"

  while [ $# -gt 0 ]; do
    case "$1" in
      --apply)        apply=1; shift ;;
      --min-free-gb)  min_free_gb="${2:?--min-free-gb 需要一个数字}"; shift 2 ;;
      --root)         root="${2:?--root 需要一个路径}"; shift 2 ;;
      -h|--help)      usage; return 0 ;;
      *) printf '未知参数：%s\n' "$1" >&2; usage >&2; return 2 ;;
    esac
  done

  if [ -z "$root" ]; then
    printf '没有 CARGO_TARGET_DIR，也没有 --root —— 无事可做。\n' >&2
    return 0
  fi
  root="${root%/}"
  # ⚠️ root 归一必须在**所有比较之前**做一次，只做一次。
  #    否则同一个目录在「传进来的写法」和「cargo 命令行里的写法」之间
  #    对不上，持有判据就会永远判「没人拿」。
  root="$(_canon_root "$root")"
  root="${root%/}"

  # 闸门 ⑥：CI 的活目录不碰。
  # `cargo-target-dir.sh` 已经为这个留了双条件判（CI 环境变量 / 路径含
  # ci-runs）。CI 的回收链按 `<hash>-test` 目录名做（windows.yaml 的
  # AddHours(-2)），这里插一脚会让它看不见自己该清的东西。
  case "$root" in
    *ci-runs*)
      printf '跳过：root 在 CI 回收链下（%s）\n' "$root"
      return 0
      ;;
  esac

  if [ ! -d "$root" ]; then
    printf 'root 不存在：%s\n' "$root" >&2
    return 0
  fi

  # 闸门 ⑤：水位。
  #
  # ⚠️ 这条**与直觉相反**：空余 > N 才动手，盘紧张时反而不删。
  # 这是 issue #953 指定的判据（原文：「水位：空余大于 N 才动」），原意未记录。
  # 我能给出的最合理解释是：这个回收是**预防性维护**，不是救火 —— 盘紧张时
  # 该由人看一眼到底什么在吃盘，而不是让自动机制悄悄删。但这是解释不是证据，
  # 要改的话改 issue，别改这一行。
  local free
  free="$(_free_gb "$root")"
  if [ -z "$free" ]; then
    printf '⚠️  拿不到 %s 的可用空间，按「不动手」处理\n' "$root" >&2
    return 0
  fi
  if [ "$free" -lt "$min_free_gb" ]; then
    printf '跳过：可用 %s GB < 水位 %s GB（#953 判据：空余大于水位才动）\n' "$free" "$min_free_gb"
    return 0
  fi

  printf 'target 根：%s（可用 %s GB，水位 %s GB）\n' "$root" "$free" "$min_free_gb"
  printf '模式：%s\n\n' "$([ "$apply" -eq 1 ] && echo 'APPLY（会真删）' || echo 'dry-run（只打印计划）')"

  local table plan verdict name reason n_reap=0 n_keep=0
  table="$(_collect_candidates "$root")"
  if [ -z "$table" ]; then
    printf '没有候选目录。\n'
    return 0
  fi
  plan="$(printf '%s\n' "$table" | plan_reap)"

  local to_reap=""
  while IFS='|' read -r verdict name reason; do
    [ -n "${verdict:-}" ] || continue
    if [ "$verdict" = "REAP" ]; then
      n_reap=$((n_reap + 1))
      to_reap="$to_reap$name
"
      printf '  %s回收%s  %-32s %s\n' "$C_YEL" "$C_RST" "$name" "$reason"
    else
      n_keep=$((n_keep + 1))
      printf '  %s保留%s  %-32s %s\n' "$C_DIM" "$C_RST" "$name" "$reason"
    fi
  done <<EOF
$plan
EOF

  printf '\n合计：回收 %d、保留 %d\n' "$n_reap" "$n_keep"

  if [ "$n_reap" -eq 0 ]; then
    return 0
  fi

  if [ "$apply" -ne 1 ]; then
    printf '\n（dry-run，没有删任何东西。加 --apply 才真删）\n'
    return 0
  fi

  # ── 真删之前最后一道：进程持有 ──────────────────────────────────
  #
  # ⚠️ 三种结果都要拦住：有人拿（1）、取不到进程表（2）。
  #    只有确定没人拿（0）才继续。
  printf '\n检查进程持有…\n'
  local skipped=""
  local name2 held
  while IFS= read -r name2; do
    [ -n "$name2" ] || continue
    # ⚠️ `held=0; ... || held=$?` 不是冗长：本脚本头部有 `set -e`，
    #    直接写 `_dir_held ...; held=$?` 的话，返回非零（= 有人拿）
    #    那一行会把整个脚本掐掉 —— 现象是「检查进程持有…」后面什么都不打，
    #    后面一个目录都没删，而退出码看着正常。
    #    2026-11-25 真机探针当场踩到（前面的 wt-free 被连坐）。
    held=0
    _dir_held "$root/$name2" || held=$?
    case "$held" in
      0) : ;;
      1)
        printf '  %s跳过%s  %-32s 有 cargo/rustc 指着它\n' "$C_RED" "$C_RST" "$name2"
        skipped="$skipped$name2
"
        ;;
      *)
        printf '  %s跳过%s  %-32s 取不到进程表，不知道有没有人在用\n' "$C_RED" "$C_RST" "$name2"
        skipped="$skipped$name2
"
        ;;
    esac
  done <<EOF
$to_reap
EOF

  local removed=0 failed=0
  while IFS= read -r name2; do
    [ -n "$name2" ] || continue
    case "
$skipped" in *"
$name2
"*) continue ;; esac
    if _remove_dir "$root/$name2"; then
      printf '  %s已删%s  %s\n' "$C_GRN" "$C_RST" "$name2"
      removed=$((removed + 1))
    else
      printf '  %s失败%s  %s\n' "$C_RED" "$C_RST" "$name2"
      failed=$((failed + 1))
    fi
  done <<EOF
$to_reap
EOF

  printf '\n删了 %d 个，失败 %d 个，跳过 %d 个\n' "$removed" "$failed" \
    "$(printf '%s' "$skipped" | grep -c . || true)"
  [ "$failed" -eq 0 ]
}

# source 时只提供函数，不跑主流程（测试靠这个）
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
