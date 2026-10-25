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
# ============================================================================
set -euo pipefail

RED=$'\033[31m'; GREEN=$'\033[32m'; YELLOW=$'\033[33m'; BLUE=$'\033[34m'; DIM=$'\033[2m'; OFF=$'\033[0m'
say()  { printf '%s\n' "$*"; }
ok()   { printf '%s✅%s %s\n' "$GREEN" "$OFF" "$*"; }
warn() { printf '%s⚠️ %s%s\n' "$YELLOW" "$*" "$OFF"; }
die()  { printf '%s❌ %s%s\n' "$RED" "$*" "$OFF" >&2; exit 1; }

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

# ---------- 软链 .env ----------
if [ -f "$MAIN/.env" ] && [ ! -e "$WT_PATH/.env" ]; then
  ln -s "$MAIN/.env" "$WT_PATH/.env"
  ok ".env 软链（GITEA_TOKEN 等凭据就位）"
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
      ln -s "$MAIN_NM" "$WT_NM"
      ok "node_modules 软链（共用主仓那份，省 5.6s+）"
      printf '     %s⚠️ 在这个 worktree 里**别跑 npm install** —— 它会写进主仓的 node_modules%s\n' "$YELLOW" "$OFF"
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
    ln -s "$MAIN/target" "$WT_PATH/target"
    ok "target 软链（复用主仓 25G 缓存，省首次编译）"
    printf '     %s⚠️ 代价 1：cargo 加**文件锁** —— 两个 worktree 同时编译会串行等待%s\n' "$YELLOW" "$OFF"
    printf '     %s⚠️ 代价 2：**增量编译失效** —— 来回切分支就反复重编同一批 crate%s\n' "$YELLOW" "$OFF"
    printf '     %s   （如果你只有一个 worktree 在活跃干活，这两个代价都碰不到）%s\n' "$DIM" "$OFF"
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
