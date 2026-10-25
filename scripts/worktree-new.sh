#!/usr/bin/env bash
# ============================================================================
# legion worktree 快速建立 —— 一个命令搞定「建 worktree + 依赖就位」
#
# 为什么有这个脚本（实测数据，不是猜的）：
#    git worktree add  0.5s     ← 本身不慢
#    npm ci            5.6s     ← 有缓存时
#    cargo check 冷    1m25s    ← 这个才是痛
#    主仓 target       25G      ← 全量 build 更久
#
#   ⇒ 痛的不是「建」，是「每次都要重装 + 重编」。
#     这个脚本把能省的省掉，把不能省的（共享的代价）说清楚。
#
# 用法：
#   ./scripts/worktree-new.sh <branch>                  # 新分支，从 main 拉
#   ./scripts/worktree-new.sh <branch> --from <base>    # 新分支，从指定 base 拉
#   ./scripts/worktree-new.sh <branch> --share-target   # 顺带软链 target（省首次编译）
#   ./scripts/worktree-new.sh <branch> --no-link        # 不软链 node_modules
#   ./scripts/worktree-new.sh --list                    # 看现有 worktree
#   ./scripts/worktree-new.sh --rm <branch>             # 删 worktree（连带分支）
#
# ⚠️ 三个必须知道的代价（都写在输出里，不藏）：
#   1. 软链的 node_modules 是**共享**的 —— 在 worktree 里跑 npm install 会写主仓。
#      脚本会比对 package.json + package-lock.json：不一致就**不软链**，让你自己装。
#   2. --share-target 会让 cargo 加**文件锁** —— 两个 worktree 同时编译会**串行等待**。
#   3. --share-target 还会让**增量编译失效** —— 来回切分支时反复重编同一批 crate。
#
# ## 跨平台（issue #71）
#
# Windows（Git Bash / MSYS）上 **`ln -s` 默认是「复制」且 `exit 0`** ——
# 静默降级，`set -e` 拦不住，178M 的 node_modules 会被每个 worktree 复制一份。
# ⇒ 本脚本在 Windows 上改走原生调用（都不需要管理员权限）：
#     目录 → `mklink /J`（junction）
#     文件 → `mklink /H`（hardlink）
# 并且**建完都验**（`link_ok_dir` / `link_ok_file`）：验证不过就明确报错，
# **绝不打 ✅** —— 让「本机不支持」显式暴露，而不是假装成功。
# ============================================================================
set -euo pipefail

RED=$'\033[31m'; GREEN=$'\033[32m'; YELLOW=$'\033[33m'; BLUE=$'\033[34m'; DIM=$'\033[2m'; OFF=$'\033[0m'
say()  { printf '%s\n' "$*"; }
ok()   { printf '%s✅%s %s\n' "$GREEN" "$OFF" "$*"; }
warn() { printf '%s⚠️ %s%s\n' "$YELLOW" "$*" "$OFF"; }
die()  { printf '%s❌ %s%s\n' "$RED" "$*" "$OFF" >&2; exit 1; }

# ============================================================================
# 跨平台「共享」一个文件/目录
# ============================================================================
#
# ⚠️⚠️ **Windows 上 `ln -s` 默认是「复制」，而且 `exit 0`**（issue #71）
#
# 实测（Git Bash / MSYS）：
#
#   $ ln -s /path/to/src dst/link ; echo $?
#   0                                  ← 退出码 0，`set -e` 拦不住
#   $ ls -ld dst/link
#   drwxr-xr-x                         ← 真实目录，内容被复制了一份
#
# 也就是说：**命令成功了，但语义完全不同** —— 典型的静默失败。
# 178M 的 node_modules 会被每个 worktree 复制一份，而脚本还打了 ✅「软链」。
#
# ⇒ Windows 上改走**原生**调用（都不需要管理员权限 / 开发者模式）：
#
#   | 类型 | Windows 手段 | bash `[ -L ]` | 写入落到源 |
#   |---|---|---|---|
#   | 目录 | `mklink /J`（junction） | ✅ true | ✅ |
#   | 文件 | `mklink /H`（hardlink） | false（但 inode 相同） | ✅ |
#
# ⇒ 并且**建完必须验**（`link_ok_*`）：验证失败就明确报「本机不支持，已改复制」，
#   绝不再打 ✅ —— 「静默降级成复制」正是这个 bug 的根源。

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *)                    IS_WINDOWS=0 ;;
esac

# MSYS 风格路径 → Windows 风格（mklink 只认后者）
to_win() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}

# 把 src 以「共享」方式挂到 dst。**只负责建，返回值交给 link_ok_* 验。**
#
# ⚠️ Windows 用 **PowerShell 的 New-Item**，不走 `cmd /c mklink`（踩过两次）：
#
#   1. `cmd //c mklink /J "$a" "$b"` —— MSYS 会把**反斜杠吃掉**
#      （`d1\junk` 变成 `d1junk`）⇒ `Parameter format not correct`
#   2. `cmd //c "mklink /J \"$a\" \"$b\""` —— 整串传 + 双引号转义
#      ⇒ `The filename, directory name, or volume label syntax is incorrect`
#
#   PowerShell 的 `-Path` / `-Target` 是**显式参数**，不经过 cmd 的引号解析，
#   一次就对。实测（2026-10-25，Windows）junction 与 hardlink 都成功、
#   且写入落到源目录 / inode 相同。
#
# ⚠️ 假设路径不含单引号（Windows 路径实测不会），所以直接单引号包裹。
#    万一真含，`link_ok_*` 会验失败并明确报错 —— 不会静默复制。
#
# ⚠️ `-ErrorAction Stop`：让失败**抛错**（→ 非 0 退出码），
#    而不是「打一行红字然后成功退出」。这是这次修的核心取向：**fail loud**。

link_dir() { # $1=src(绝对) $2=dst(绝对)
  if [ "$IS_WINDOWS" = 1 ]; then
    powershell -NoProfile -NonInteractive -Command \
      "New-Item -ItemType Junction -Path '$(to_win "$2")' -Target '$(to_win "$1")' -ErrorAction Stop | Out-Null" \
      >/dev/null 2>&1
  else
    ln -s "$1" "$2"
  fi
}

link_file() { # $1=src(绝对) $2=dst(绝对)
  if [ "$IS_WINDOWS" = 1 ]; then
    # HardLink（不是符号链接）：单文件、无需权限。
    # ⚠️ 限制：必须同一卷；且「删了重建」会断链（编辑器「另存为」就是这种）。
    #    断了不会更糟（退化成一份旧副本 —— 就是修复前的行为），所以可接受。
    powershell -NoProfile -NonInteractive -Command \
      "New-Item -ItemType HardLink -Path '$(to_win "$2")' -Target '$(to_win "$1")' -ErrorAction Stop | Out-Null" \
      >/dev/null 2>&1
  else
    ln -s "$1" "$2"
  fi
}

# 目录链接是否真的共享（junction 与 symlink 都让 `-L` 成立）
link_ok_dir() {
  [ -L "$1" ] && [ -d "$1" ]
}

# 文件链接是否真的共享：symlink（-L）**或** hardlink（inode 相同）
link_ok_file() {
  [ -e "$1" ] || return 1
  [ -L "$1" ] && return 0
  local i1 i2
  i1="$(stat -c '%i' "$1" 2>/dev/null || true)"
  i2="$(stat -c '%i' "$2" 2>/dev/null || true)"
  [ -n "$i1" ] && [ "$i1" = "$i2" ]
}

# ---------- 定位主仓根 ----------
# ⚠️ 必须在**主仓**跑，不能在 worktree 里跑：
#    主仓的 .git 是**目录**，worktree 的 .git 是**文件**（内容形如 `gitdir: ...`）。
#  返回：0 = 找到主仓；2 = 当前位置是 worktree；1 = 什么都没找到
#  ⚠️ 不用 die() 在这里退出：命令替换 `$(...)` 跑在**子 shell** 里，
#     里面的 exit 只退子 shell，外面还会再报一次错 —— 实测就是「两条 ❌」。
find_main_repo() {
  local dir="$PWD"
  while [ "$dir" != "/" ]; do
    if [ -d "$dir/.git" ]; then printf '%s' "$dir"; return 0; fi
    if [ -f "$dir/.git" ]; then return 2; fi
    dir="$(dirname "$dir")"
  done
  return 1
}

_main_rc=0
MAIN="$(find_main_repo)" || _main_rc=$?
case "$_main_rc" in
  0) ;;
  2) # 在 worktree 里 —— 找出主仓在哪，直接告诉他
     _common="$(git rev-parse --git-common-dir 2>/dev/null || true)"
     if [ -n "$_common" ]; then
       _main_guess="$(cd "$(dirname "$_common")" 2>/dev/null && pwd || true)"
     fi
     die "当前位置是 worktree，请在**主仓根目录**运行。
     主仓：${_main_guess:-（没找到）}
     （worktree 里再建 worktree 会得到一棵很乱的树）" ;;
  *) die "找不到 git 主仓（往上没找到 .git 目录）" ;;
esac
cd "$MAIN"
REPO_NAME="$(basename "$MAIN")"          # legion
WT_PARENT="$(dirname "$MAIN")"           # ~/Documents

# ---------- --list ----------
if [ "${1:-}" = "--list" ] || [ "${1:-}" = "-l" ]; then
  say "${BLUE}现有 worktree：${OFF}"
  git worktree list | while read -r p sha rest; do
    if [ "$p" = "$MAIN" ]; then
      printf '  %s(主仓)%s %s %s\n' "$DIM" "$OFF" "$p" "${rest#\[}" | sed 's/\]$//'
    else
      printf '  %s\n' "$p"
    fi
  done
  exit 0
fi

# ---------- --rm ----------
if [ "${1:-}" = "--rm" ]; then
  target_branch="${2:-}"
  [ -z "$target_branch" ] && die "用法：$0 --rm <branch>"
  slug="$(printf '%s' "$target_branch" | tr '/' '-')"
  wt_path="$WT_PARENT/$REPO_NAME-wt-$slug"
  [ -d "$wt_path" ] || die "worktree 不存在：$wt_path"
  say "${BLUE}删除 worktree：${OFF}$wt_path"

  # ⚠️⚠️ **必须先摘掉共享链接，再删 worktree**
  #
  # 实测（2026-10-25，Windows）：`git worktree remove --force` 会**穿透 junction**
  # 把链接指向的**源内容一起删掉** —— 主仓 210M 的 node_modules 被清空成 0 个包。
  #
  # 对比：
  #   rm -rf <含 junction 的目录>   → 安全（不穿透）
  #   rm -rf <junction 本身>        → 安全（只删链接）
  #   git worktree remove --force   → ❌ **穿透，删源**
  #
  # 所以先 `rm -rf` 把**链接本身**摘掉（对 junction/symlink 只删链接），
  # 之后 git 删目录时就没有可穿透的东西了。
  #
  # 只处理 `-L`（链接）。真目录不碰 —— 那是用户自己 `npm ci` 装的，
  # 留给 git 去删（它本来就该删）。
  unlink_shared() {
    local p="$1"
    [ -L "$p" ] || return 0
    rm -rf "$p" 2>/dev/null || true
    [ -L "$p" ] && warn "没能摘掉链接：$p（继续删 worktree，但请留意主仓）" && return 0
    return 0
  }
  unlink_shared "$wt_path/crates/legion-webui/node_modules"
  unlink_shared "$wt_path/target"
  unlink_shared "$wt_path/.env"

  git worktree remove "$wt_path" --force
  git branch -D "$target_branch" 2>/dev/null && ok "分支也删了：$target_branch" || warn "分支不存在或未删：$target_branch"
  ok "删除完成"
  exit 0
fi

# ---------- 参数 ----------
BRANCH="${1:-}"
[ -z "$BRANCH" ] && die "用法：$0 <branch> [--from <base>] [--share-target] [--no-link]"
shift

FROM="main"
SHARE_TARGET=0
LINK_NODE=1
while [ $# -gt 0 ]; do
  case "$1" in
    --from)         FROM="${2:?--from 需要一个 base 分支}"; shift 2 ;;
    --share-target) SHARE_TARGET=1; shift ;;
    --no-link)      LINK_NODE=0; shift ;;
    *) die "未知参数：$1" ;;
  esac
done

SLUG="$(printf '%s' "$BRANCH" | tr '/' '-')"
WT_PATH="$WT_PARENT/$REPO_NAME-wt-$SLUG"

# ---------- 前置检查 ----------
[ -e "$WT_PATH" ] && die "路径已存在：$WT_PATH
      （先删：$0 --rm $BRANCH）"

if git show-ref --verify --quiet "refs/heads/$BRANCH"; then
  BRANCH_EXISTS=1
else
  BRANCH_EXISTS=0
fi

say ""
say "${BLUE}▶ 建 worktree${OFF}"
say "  分支：$BRANCH $([ "$BRANCH_EXISTS" = 1 ] && echo '(已存在，直接检出)' || echo "(新建，从 $FROM)")"
say "  路径：$WT_PATH"

# 拉一下 base，避免从旧提交开分支（踩过：从旧 main 拉，合的时候要 rebase）
if [ "$BRANCH_EXISTS" = 0 ]; then
  if git remote get-url origin >/dev/null 2>&1; then
    say "  ${DIM}拉取 origin/$FROM …${OFF}"
    git fetch origin "$FROM" --quiet 2>/dev/null && BASE_REF="origin/$FROM" || BASE_REF="$FROM"
    # 如果本地 base 落后，用远端的
    if git show-ref --verify --quiet "refs/remotes/origin/$FROM"; then
      if ! git merge-base --is-ancestor "$BASE_REF" "$FROM" 2>/dev/null && [ "$BASE_REF" != "$FROM" ]; then
        say "  ${DIM}本地 $FROM 落后，用 $BASE_REF${OFF}"
      fi
    fi
  else
    BASE_REF="$FROM"
  fi
fi

if [ "$BRANCH_EXISTS" = 1 ]; then
  git worktree add "$WT_PATH" "$BRANCH" --quiet
else
  git worktree add -b "$BRANCH" "$WT_PATH" "${BASE_REF:-$FROM}" --quiet
fi
ok "worktree 建好"

# ---------- 共享 .env ----------
#
# ⚠️ 这条比 node_modules 那条**更重要**：复制一份旧 .env 的后果不是浪费空间，
#    是**拿着过期的 GITEA_TOKEN 去 401**，而排查时根本不会想到 .env 是拷贝
#    （#27 那次查了两天 DNS / 端口，最后发现是认证 —— 这类坑最费时间）。
if [ -f "$MAIN/.env" ] && [ ! -e "$WT_PATH/.env" ]; then
  link_file "$MAIN/.env" "$WT_PATH/.env" || true
  if link_ok_file "$WT_PATH/.env" "$MAIN/.env"; then
    ok ".env 已共享（GITEA_TOKEN 等凭据就位，主仓改了这边跟着变）"
  elif [ -f "$WT_PATH/.env" ]; then
    warn ".env **没能共享**（本机不支持），已退化成一份拷贝"
    say "     ${DIM}后果：主仓轮换 GITEA_TOKEN 后，这里还是旧的 → 401${OFF}"
  else
    warn ".env 没建成，手动拷：cp $MAIN/.env $WT_PATH/.env"
  fi
elif [ -f "$WT_PATH/.env" ]; then
  say "${DIM}  .env 已存在，跳过${OFF}"
fi

# ---------- 软链 node_modules ----------
WEBUI="crates/legion-webui"
MAIN_NM="$MAIN/$WEBUI/node_modules"
WT_NM="$WT_PATH/$WEBUI/node_modules"

if [ "$LINK_NODE" = 1 ]; then
  say ""
  say "${BLUE}▶ 前端依赖${OFF}"

  if [ ! -d "$MAIN_NM" ]; then
    warn "主仓没有 node_modules，先装：cd $MAIN/$WEBUI && npm ci"
  elif [ ! -f "$MAIN/$WEBUI/package.json" ]; then
    warn "主仓缺 package.json，跳过"
  else
    # ⚠️ 关键检查：依赖声明变了吗？
    #    软链来的 node_modules 是**主仓那份**。如果这个分支改了依赖，
    #    跑起来会「包找不到」或者「用的是旧版」—— 而且报错位置跟真因无关，很难查。
    same_pkg=1
    for f in package.json package-lock.json; do
      m="$MAIN/$WEBUI/$f"; w="$WT_PATH/$WEBUI/$f"
      if [ -f "$m" ] && [ -f "$w" ]; then
        if ! cmp -s "$m" "$w"; then same_pkg=0; fi
      elif [ -f "$m" ] || [ -f "$w" ]; then
        same_pkg=0
      fi
    done

    if [ "$same_pkg" = 1 ]; then
      link_dir "$MAIN_NM" "$WT_NM" || true
      if link_ok_dir "$WT_NM"; then
        ok "node_modules 已共享（和主仓是同一份，省 5.6s+ 和 $(du -sh "$MAIN_NM" 2>/dev/null | cut -f1) 磁盘）"
        printf '     %s⚠️ 在这个 worktree 里**别跑 npm install** —— 它会写进主仓的 node_modules%s\n' "$YELLOW" "$OFF"
      else
        # ⚠️ 关键：**不许打 ✅**。静默降级成复制正是 #71 这个 bug 的根源。
        warn "node_modules **没能共享**（本机不支持链接）"
        say "     ${DIM}需要的话手动装：cd $WT_PATH/$WEBUI && npm ci（约 $(du -sh "$MAIN_NM" 2>/dev/null | cut -f1)）${OFF}"
        say "     ${DIM}这个 worktree 的 node_modules 不会写进主仓 —— 也不该假设它是最新的${OFF}"
      fi
    else
      warn "${YELLOW}这个分支的 package.json / lock 跟主仓不一致，**不软链**${OFF}"
      say "     （软链会用到主仓的旧依赖，报错位置还跟真因无关，很难查）"
      say "     装依赖：${BLUE}cd $WT_PATH/$WEBUI && npm ci${OFF}"
    fi
  fi
fi

# ---------- target ----------
say ""
say "${BLUE}▶ Rust 编译缓存${OFF}"

if [ "$SHARE_TARGET" = 1 ]; then
  if [ ! -d "$MAIN/target" ]; then
    warn "主仓没有 target/，跳过（先在主仓跑一次 cargo build）"
  else
    link_dir "$MAIN/target" "$WT_PATH/target" || true
    if link_ok_dir "$WT_PATH/target"; then
      ok "target 已共享（复用主仓 $(du -sh "$MAIN/target" 2>/dev/null | cut -f1) 缓存，省首次编译）"
      printf '     %s⚠️ 代价 1：cargo 加**文件锁** —— 两个 worktree 同时编译会串行等待%s\n' "$YELLOW" "$OFF"
      printf '     %s⚠️ 代价 2：**增量编译失效** —— 来回切分支就反复重编同一批 crate%s\n' "$YELLOW" "$OFF"
      printf '     %s   （如果你只有一个 worktree 在活跃干活，这两个代价都碰不到）%s\n' "$DIM" "$OFF"
    else
      warn "target **没能共享**（本机不支持链接），这个 worktree 首次编译会全量重来"
    fi
  fi
else
  say "${DIM}  不共享（默认）—— 首次 cargo check 约 1m25s，但增量编译有效、不抢锁${OFF}"
  say "${DIM}  想省首次编译：重跑加 --share-target${OFF}"
fi

# ---------- 完成 ----------
say ""
say "${GREEN}════════ worktree 就绪 ════════${OFF}"
say "  cd $WT_PATH"
say ""
say "  ${DIM}# 前端快通道${OFF}"
say "  cd $WT_PATH/$WEBUI && npm run dev"
say "  ${DIM}# Rust 闸门${OFF}"
say "  cd $WT_PATH && cargo test --workspace"
say ""
say "  ${DIM}删掉：$0 --rm $BRANCH${OFF}"
say ""
