#!/usr/bin/env bash
# ============================================================================
# skill 副本漂移闸门 —— `.ides/` 是源，`~/.legion/skills/` 是装出来的副本
#
# 为什么有这个脚本（2026-11-25 实测，不是猜的）
# ---------------------------------------------------------------------------
# 仓库 `.ides/<name>/SKILL.md` 是**真相**（AGENTS.md 承诺「直接 read .ides/…」）。
# 但 agent 每轮真正读的是 `~/.legion/skills/<name>/SKILL.md`（感知块、/ 补全都扫它）。
# 两条指令指向两份内容不同的文件，**而且两边都不报错**。
#
# 实测撞到的：`~/.legion/skills/collab-workflow/SKILL.md` 还是「认领三步」，
# 仓库里 #921 早就改成「认领四步」了 ⇒ macOS 六个 agent 读的是旧手册，
# 而「#920 已合入」看起来是绿的。这跟假绿是同一类：**合了但没生效**。
#
# 全仓 grep 不到任何写 `~/.legion/skills` 的代码 —— 那份副本是手工拷的，
# 于是必然漂。`crates/legion-core/src/paths.rs:360` 的注释早就预言过：
#   「搬一份的代价是两份会漂：一边更新了另一边还是旧的，而且都不报错。」
#
# ⇒ 这个脚本的唯一职责：**让漂移变成红色，而不是静默。**
#
# ⚠️ 但「谁是真相」在漂移发生时是要判的，不是假定的（#1421 实测）：
#    副本是手工维护的活文档，2026-12-08 那次 4 本漂移里 **3 本是副本更新**、
#    只有 1 本是仓库更新。所以报错后的建议必须双向：先判哪边新，别默认重装覆盖。
#
# 用法
# ---------------------------------------------------------------------------
#   scripts/check-skill-drift.sh                     # 真闸门，比对 $HOME/.legion/skills
#   scripts/check-skill-drift.sh --require-installed # 副本根不存在也算红（gate.sh 用）
#   scripts/check-skill-drift.sh --copy-root <dir>   # 指定副本根（测试 / 另一台机器）
#   scripts/check-skill-drift.sh --self-test         # 正样本 + 负样本自证（CI 用）
#
# 退出码：0 = 一致（或明确报告「未安装」）；1 = 漂移 / 闸门空转
#
# 判据（这几条是被踩过才写上的，别改掉）
# ---------------------------------------------------------------------------
# ① **只比「技能目录内的相对路径 + 内容」，不比绝对路径。**
#    上一版判据把整棵树路径算进 hash，结果 9 本全报漂 —— 判据本身是坏的。
#
# ② **比内容前先剥掉 CR。**
#    Windows 机器 `core.autocrlf=true` 会把副本写成 CRLF，而仓库里是 LF。
#    不剥 CR 的话 Windows 侧**永久红**，而功能上完全没差别（都是 Markdown），
#    于是闸门会被关掉 —— 一个永远红的闸门等于没有闸门。
#
# ③ **仓库有、副本没有 = 红**（不是「还没装完」）。
#    这正是 Windows 侧实测的形态：`~/.legion/skills` 有 44 个目录、
#    里面**没有** `collab-workflow`。部分安装比没安装更坏 —— 那六个 agent
#    以为自己有协作手册，实际读不到。
#
# ④ **副本有、仓库没有 = 只警告。**
#    用户完全可能在 `~/.legion/skills` 放自己的技能，那不是漂移。
#
# ⑤ **源目录为零本 = 红。** 一本都扫不到的闸门是空壳，不是通过。
# ============================================================================

set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
SOURCE_ROOT="$REPO_ROOT/.ides"
COPY_ROOT="${SKILL_COPY_ROOT:-$HOME/.legion/skills}"
REQUIRE_INSTALLED=0

while [ $# -gt 0 ]; do
  case "$1" in
    --copy-root)         COPY_ROOT=$2; shift 2 ;;
    # ⚠️ 只给 --self-test 内部用。命令行手工传它 = 把基准改掉再做比较，
    #    那是绕过而不是检查。生产路径永远是仓库 .ides。
    --source-root)       SOURCE_ROOT=$2; shift 2 ;;
    --require-installed) REQUIRE_INSTALLED=1; shift ;;
    --self-test)         SELF_TEST=1; shift ;;
    -h|--help)           sed -n '2,45p' "$0"; exit 0 ;;
    *)                   printf '未知参数: %s\n' "$1" >&2; exit 2 ;;
  esac
done

# ── 跨平台 hash（macOS 是 shasum，Linux/Git Bash 是 sha256sum）───────────
if command -v sha256sum >/dev/null 2>&1; then
  HASH_CMD="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
  HASH_CMD="shasum -a 256"
else
  printf '❌ 既没有 sha256sum 也没有 shasum —— 无法比对内容\n' >&2
  exit 2
fi

# 一个文件的内容指纹：剥掉 CR、不含路径（判据 ① ②）
file_fp() {
  tr -d '\r' < "$1" | $HASH_CMD 2>/dev/null | awk '{print $1}'
}

# 列出某目录下所有文件的相对路径（排除 .DS_Store / .git / node_modules）
list_files() {
  local root=$1
  ( cd "$root" && find . -type f \
      ! -name '.DS_Store' \
      ! -path './.git/*' \
      ! -path './node_modules/*' \
      -print 2>/dev/null | sed 's|^\./||' | LC_ALL=C sort )
}

# ── 核心比对：源目录 vs 副本目录，输出结论 ──────────────────────────────
# 参数：<源根> <副本根> <仓库名列表(csv 由 list_skills 给出)>
# 返回 0 = 一致，1 = 漂移
compare_roots() {
  local src=$1 dst=$2
  local drift=0 ni_missing=0 ni_extra=0
  local checked=0

  local names
  names=$(cd "$src" && find . -maxdepth 2 -name SKILL.md -print 2>/dev/null \
            | sed 's|^\./||; s|/[^/]*$||' | LC_ALL=C sort -u)

  if [ -z "$names" ]; then
    printf '❌ 源目录 %s 下一本 skill 都没有 —— 闸门在空转，不是通过\n' "$src"
    return 1
  fi

  local name
  for name in $names; do
    checked=$((checked + 1))
    local sdir="$src/$name" ddir="$dst/$name"

    if [ ! -d "$ddir" ]; then
      printf '  ❌ %-26s 副本里没有这本（仓库有、本机没有）\n' "$name"
      ni_missing=$((ni_missing + 1)); drift=1
      continue
    fi

    # 仓库有、副本没有的文件（判据 ③ 的一半）
    local rel
    while IFS= read -r rel; do
      [ -z "$rel" ] && continue
      if [ ! -f "$ddir/$rel" ]; then
        printf '  ❌ %-26s 缺文件 %s\n' "$name" "$rel"
        drift=1
        continue
      fi
      local fs fd
      fs=$(file_fp "$sdir/$rel"); fd=$(file_fp "$ddir/$rel")
      if [ "$fs" != "$fd" ]; then
        printf '  ❌ %-26s 内容不同 %s\n' "$name" "$rel"
        drift=1
      fi
    done < <(list_files "$sdir")

    # 副本有、仓库没有的文件（判据 ④：只警告）
    while IFS= read -r rel; do
      [ -z "$rel" ] && continue
      if [ ! -f "$sdir/$rel" ]; then
        printf '  ⚠️  %-26s 副本多出文件 %s（不算漂移）\n' "$name" "$rel"
        ni_extra=$((ni_extra + 1))
      fi
    done < <(list_files "$ddir")
  done

  # 副本里多出来的整本技能（判据 ④）
  if [ -d "$dst" ]; then
    local extra
    extra=$( ( cd "$dst" && find . -maxdepth 2 -name SKILL.md -print 2>/dev/null \
                 | sed 's|^\./||; s|/[^/]*$||' | LC_ALL=C sort -u ) \
             | while IFS= read -r n; do
                 [ -z "$n" ] && continue
                 [ -d "$src/$n" ] || echo "$n"
               done )
    if [ -n "$extra" ]; then
      printf '  ⚠️  副本独有（本机自己装的，不算漂移）: %s\n' "$(echo $extra | tr '\n' ' ')"
    fi
  fi

  if [ "$drift" -eq 0 ]; then
    printf '  ✅ %d 本全一致（%s ↔ %s）\n' "$checked" "$src" "$dst"
  fi
  return "$drift"
}

# ── 自证：正样本必绿、负样本必红 ────────────────────────────────────────
# 为什么 CI 跑这个而不是跑真闸门：CI runner 上**没有** `~/.legion/skills`
# （那是用户的运行时目录）。在 CI 上跑真闸门只有两种结局 —— 永远红，或者被
# 改成一个永远绿的空壳。所以 CI 侧验的是「这个闸门真的会红吗」，不是漂移本身。
self_test() {
  local tmp; tmp=$(mktemp -d -t skill-drift.XXXXXX)
  local fails=0
  # shellcheck disable=SC2064
  trap "rm -rf '$tmp'" EXIT

  local src="$tmp/src" dst="$tmp/dst"
  mkdir -p "$src/demo" "$src/demo2" "$dst/demo" "$dst/demo2"
  printf -- '---\nname: demo\n---\n认领四步\n' > "$src/demo/SKILL.md"
  printf -- '---\nname: demo\n---\n认领四步\n' > "$dst/demo/SKILL.md"
  printf -- '---\nname: demo2\n---\n第一本\n' > "$src/demo2/SKILL.md"
  printf -- '---\nname: demo2\n---\n第一本\n' > "$dst/demo2/SKILL.md"

  _expect() { # <期望退出码> <说明> <命令...>
    local want=$1 desc=$2; shift 2
    "$@" >/dev/null 2>&1
    local got=$?
    if [ "$got" -eq "$want" ]; then
      printf '  ✅ %s（退出码 %d，符合预期）\n' "$desc" "$got"
    else
      printf '  ❌ %s（期望 %d，实际 %d）—— 判据本身坏了\n' "$desc" "$want" "$got"
      fails=$((fails + 1))
    fi
  }

  printf '\n  正负样本自证：\n'

  # ① 正样本：一模一样 → 绿
  _expect 0 '内容相同' \
    "$0" --copy-root "$dst" --source-root "$src"

  # ② 负样本：改一个字 → 红（证明它真的在比内容，不是恒绿）
  printf -- '---\nname: demo\n---\n认领三步\n' > "$dst/demo/SKILL.md"
  _expect 1 '内容不同' \
    "$0" --copy-root "$dst" --source-root "$src"

  # ③ 负样本：副本里少一本 → 红（Windows 侧 44 目录无 collab-workflow 的形态）
  #    ⚠️ 必须留另一本在场 —— 副本根整个变空是「未安装」，是另一个分支（⑤）。
  rm -rf "$dst/demo"
  _expect 1 '副本里整本缺失（根非空）' \
    "$0" --copy-root "$dst" --source-root "$src"
  mkdir -p "$dst/demo"
  printf -- '---\nname: demo\n---\n认领四步\n' > "$dst/demo/SKILL.md"

  # ④ 负样本：副本根整个不存在 + --require-installed → 红
  _expect 1 '副本根不存在（--require-installed）' \
    "$0" --copy-root "$tmp/nonexistent" --source-root "$src" --require-installed

  # ⑤ 正样本：副本根不存在 + 不加参数 → 绿但明确说「未安装」
  _expect 0 '副本根不存在（默认宽容）' \
    "$0" --copy-root "$tmp/nonexistent" --source-root "$src"

  # ⑥ 负样本：源目录为空 → 红（空壳闸门）
  mkdir -p "$tmp/emptysrc"
  _expect 1 '源目录零本' \
    "$0" --copy-root "$dst" --source-root "$tmp/emptysrc"

  # ⑦ CRLF 不算漂移（Windows autocrlf 的现实）
  mkdir -p "$dst/demo"
  printf -- '---\r\nname: demo\r\n---\r\n认领四步\r\n' > "$dst/demo/SKILL.md"
  printf -- '---\nname: demo\n---\n认领四步\n' > "$src/demo/SKILL.md"
  _expect 0 '行尾 CRLF vs LF 不算漂移' \
    "$0" --copy-root "$dst" --source-root "$src"

  printf '\n'
  if [ "$fails" -ne 0 ]; then
    printf '❌ 自证失败 %d 条 —— 闸门不可信\n' "$fails"
    return 1
  fi
  printf '✅ 自证通过：7 条判据全中（正样本绿、负样本红、CRLF 不误报）\n'
  return 0
}

# ── 主流程 ──────────────────────────────────────────────────────────────
if [ "${SELF_TEST:-0}" = 1 ]; then
  self_test
  exit $?
fi

# ⚠️ 生产路径上别传 --source-root（上面参数表里注明它是自证专用的）

printf '\n▶ skill 副本漂移检查\n'
printf '  源（仓库·唯一真相）: %s\n' "$SOURCE_ROOT"
printf '  副本（agent 实际读）: %s\n' "$COPY_ROOT"

if [ ! -d "$SOURCE_ROOT" ]; then
  printf '❌ 源目录不存在: %s\n' "$SOURCE_ROOT"
  exit 1
fi

# ⚠️ 顺序很要紧：**先查源目录是不是空的，再查副本在不在**。
#    反过来的话（副本空就先 skip）会用「未安装」把「源为零本」盖掉 ——
#    自证第 ④ 条就是这么红的：它证明的是一个空壳闸门，却被当成通过。
if [ -z "$(cd "$SOURCE_ROOT" && find . -maxdepth 2 -name SKILL.md -print 2>/dev/null)" ]; then
  printf '❌ 源目录 %s 下一本 skill 都没有 —— 闸门在空转，不是通过\n' "$SOURCE_ROOT"
  exit 1
fi

if [ ! -d "$COPY_ROOT" ] || [ -z "$(ls -A "$COPY_ROOT" 2>/dev/null)" ]; then
  # 「没装」和「装错了」是两件事，不能混（见判据 ③ 的反面）
  if [ "$REQUIRE_INSTALLED" = 1 ]; then
    printf '❌ 副本根不存在或为空: %s\n' "$COPY_ROOT"
    printf '   ⇒ 这台机器上一本 skill 都没装，agent 读不到任何技能。\n'
    printf '   装了之后本脚本才会开始比对。\n'
    exit 1
  fi
  printf '⏭  副本根不存在或为空: %s —— 未安装，跳过比对（exit 0）\n' "$COPY_ROOT"
  printf '   注意：这不是「一致」，是「没有可比的东西」。\n'
  exit 0
fi

compare_roots "$SOURCE_ROOT" "$COPY_ROOT"
rc=$?

if [ "$rc" -ne 0 ]; then
  printf '\n❌ 副本与仓库不一致（漂移）\n'
  printf '   别急着覆盖：漂移是双向的，先判哪边新，再定方向。\n'
  printf '   · 副本比仓库新（副本有仓库没有的改动）→ 先把副本的新内容合进仓库 .ides/，再重装到副本。\n'
  printf '   · 仓库比副本新（副本落后）            → 把仓库版重装到副本。\n'
  printf '   ⚠️ 直接「把仓库版重装到副本」会静默丢掉副本独有的新内容（实测 4 本里 3 本是副本更新）。\n'
  exit 1
fi

printf '✅ 无漂移\n'
exit 0
