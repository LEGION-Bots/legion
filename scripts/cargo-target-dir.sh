#!/usr/bin/env bash
# ============================================================================
# 给当前 worktree 一个**独占**的 cargo target 目录（issue #740）
#
# 用法（被 source，不是执行）：
#   . "$(dirname "$0")/cargo-target-dir.sh"
#
# ## 为什么需要这个（2026-11-22 实测，不是推演）
#
# `scripts/worktree-new.sh` 的输出一直写着「Rust 编译缓存：不共享（默认）
# —— 首次 cargo check 约 1m25s，但增量编译有效、不抢锁」。
#
# **那句话在 2026-11-20 之后是假的。** 本机用户级环境变量
# `CARGO_TARGET_DIR=G:\rust-target` 让所有 worktree 全落同一个 target，
# 「不共享」的声明被架空了 —— 连符号链接都不用建。
#
# 优先级实测（五组对照，逐条跑过，不是查文档）：
#
#   | 用户级 CARGO_TARGET_DIR | <repo>/.cargo/config.toml | 落点 |
#   |---|---|---|
#   | ✓ | ✓ | **环境变量赢**（env 25 文件 / config 0） |
#   | — | ✓ | config |
#   | — | — | `<repo>/target`（**C 盘**） |
#   | — | ✓ + `~/.cargo/config.toml` | 就近 config（25 / 0） |
#   | — | — + `~/.cargo/config.toml` | 家目录兜底（25） |
#
# ⇒ 只要用户级变量在，worktree 内任何 `.cargo/config.toml` 都是装饰品
#   （而且 `.cargo/config.toml` 是 **git tracked** 的，本来也不该往里写
#   这台机器特有的绝对路径）。
#
# ⇒ 所以只能在这一层做：**脚本里 export 一个更具体的值**。
#   实测 source 之后子进程 env 覆盖继承值，不需要动注册表、不需要
#   符号链接、不需要撤用户级变量（撤了反而危险，见下）。
#
# ## 共享的实际代价（实测数字）
#
# `G:\rust-target` = 77.0 GB / 82,286 文件，其中 `debug/.fingerprint`
# 3,118 个目录 / 413 个唯一包：
#
#   legion-ides    493 份      ← 6 个自有 crate
#   legion-core    401 份         合计约 894 份，
#   computer-use    93 份         来自 24 个 worktree 各编一遍
#   legion-webui    38 份
#   （其余 407 个外部依赖包 ≈ 2,224 份）
#
# 更硬的一条：`debug/legion.exe` 是**同一个路径** —— 两个 worktree 各编
# 一次就互相覆盖。谁在测都说不清自己测的是谁的二进制。
#
# ## 四条不覆盖的情形（故意的）
#
# 1. **CI**（`CI` 非空，或 `CARGO_TARGET_DIR` 含 `ci-runs`）
#    CI 的回收按 `<hash>-test` 目录名做（`windows.yaml:271` 的 `AddHours(-2)`）。
#    在这下面再套一层 worktree 名 ⇒ 目录名变了 ⇒ 那条已经验证过的清理链
#    再也看不见它们。**宁可 CI 保持现状，也不碰它。**（双条件判，容错。）
# 2. **没设 CARGO_TARGET_DIR**（macOS / 别人的机器）
#    本来就落 `<repo>/target`，天然 per-worktree，不用管。
# 3. **显式要求共享**（`LEGION_SHARED_TARGET=1`）
#    逃生开关 —— 出任何问题一条命令回退到共享行为。
# 4. **`--share-target` 建过链接**（`<worktree>/target` 是 junction / symlink）
#    `worktree-new.sh --share-target` 的语义就是「这个 worktree 用主仓的
#    target」。实测 git bash 的 `-L` 对 Windows junction 返回 **TRUE**
#    （LinkType=Junction, Attributes=Directory,ReparsePoint），所以拿
#    「链接存在」当判据就够，不用新加标记文件。
#
# ⚠️ 第 4 条以前是**假功能**：用户级 env 从 2026-11-20 起就压过一切，
#    那根链接从来就没被 cargo 看过。现在它真的有意义了。
#
# ## 成本（说清楚，不藏）
#
# 切换后**每个活跃 worktree 的首次全编要重来一遍**：旧 77 GB 里的
# fingerprint 带源码路径（`C:\...\legion-wt-xxx` vs `C:\...\legion`），
# 路径变了就不能复用。僵尸 worktree 不受影响 —— target 目录只在该
# worktree 真的编译时才创建，不编译就不占盘。
# ============================================================================

# 只许 source，不许执行
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  echo "这个文件要被 source，不是执行：" >&2
  echo "  . \"\$(dirname \"\$0\")/cargo-target-dir.sh\"" >&2
  exit 2
fi

# 幂等：同一个 shell 里被 source 多次不会拼成 <root>/<wt>/<wt>
if [ "${LEGION_TARGET_SPLIT:-0}" = "1" ]; then
  return 0
fi

# 逃生：显式要求共享
if [ "${LEGION_SHARED_TARGET:-0}" = "1" ]; then
  return 0
fi

# CI 不碰（判据一：通用 CI 标志）
if [ -n "${CI:-}" ]; then
  return 0
fi

# 没设就走 cargo 默认 <repo>/target，不介入
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  return 0
fi

# CI 不碰（判据二：workflow 指派的 ci-runs 目录，双保险）
case "${CARGO_TARGET_DIR}" in
  *ci-runs*) return 0 ;;
esac

# ── 下面要算 worktree 名，先定位仓库顶层 ──────────────────────
#
# `_legion_has_repo` 只给下面的落标记用：非仓库目录里 source 本文件时，
# `$PWD` 的 basename 是**任意目录名**，不能拿它宣告一个 target 落点
# （否则会在 <root> 下建出一个假 worktree 目录 + 假标记）。
if _legion_root="$(git rev-parse --show-toplevel 2>/dev/null)"; then
  _legion_has_repo=1
else
  _legion_root="$PWD"
  _legion_has_repo=0
fi
_legion_wt="$(basename "$_legion_root")"

# 显式要求共享之二：`--share-target` 建的 <wt>/target 链接
if [ -L "$_legion_root/target" ]; then
  return 0
fi

# 已经指到本 worktree（有人手工设过）就别再加一层
case "${CARGO_TARGET_DIR}" in
  *"/$_legion_wt" | *"\\$_legion_wt") return 0 ;;
esac

# 去掉尾部分隔符（Windows 上继承来的值可能带 `\`）再拼
_legion_ctd="${CARGO_TARGET_DIR%[/\\]}"
_legion_target_dir="${_legion_ctd}/${_legion_wt}"
CARGO_TARGET_DIR="$_legion_target_dir"
export CARGO_TARGET_DIR
export LEGION_TARGET_SPLIT=1

# ── 落标记：回收判据只认这个文件，不认目录名（issue #953）────────
#
# **为什么必须有文件**：`<root>` 下的 `debug` / `release` / `tmp` /
# `flycheck0` 长得跟 worktree 名一模一样，但它们其实是**共享池自己的
# 布局**。回收脚本若按名字推断，就会走到这条假因果：
#
#   <GitHub>/debug 不存在 ⇒ 判「孤儿」⇒ 删 G:\rust-target\debug ⇒ 共享池被清
#
# 所以标记是唯一可信的身份来源：只有「标记在 + 标记里的 repo_root 已
# 经不存在」的目录才可回收。没有标记的一律永不删。
#
# **为什么在这里就 mkdir**：不建的话，「source 完去编译、编完不再
# source」这条最常见的序列永远留不下标记（现在没人改 `cargo` 那层，
# 见 #954）。mkdir 只建目标目录**本身**，不建 `debug/` —— 空目录 0 字节，
# 不改变「不编译就不占盘」的性质。
#
# **幂等**：文件已存在就不碰。⚠️ 不能指望上面 `LEGION_TARGET_SPLIT=1`
# 那条短路 —— 它只在**同一个 shell 进程内**有效，而 gate.sh / build-*.sh
# 每次都是新进程，每次都会走到这里。所以真正的幂等保证是这一句。
#
# **写失败不能挂调用方**（gate.sh 里有 `set -euo pipefail`），但也不能
# 静默：打一行警告，说清「这个目录将来不会被回收」。静默正是 #740 的
# 病根 —— 没人知道 helper 到底生效了没有。
#
# 已知局限（如实写）：worktree 删掉后在**同一路径**重建，旧标记里的
# repo_root 依然对得上，不会误判成孤儿。这是对的（那是同一个路径），
# 但如果将来要区分「同名不同仓」，得再加 git 首次提交之类的身份位。
if [ "${_legion_has_repo:-0}" = "1" ] && [ ! -f "$_legion_target_dir/.legion-target.json" ]; then
  if mkdir -p "$_legion_target_dir" 2>/dev/null; then
    # 纯 bash 参数替换，不调外部命令：反斜杠 / 双引号先转义再拼 JSON。
    _legion_root_json="${_legion_root//\\/\\\\}"
    _legion_root_json="${_legion_root_json//\"/\\\"}"
    _legion_now="$(date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || printf '')"
    if ! printf '{\n  "repo_root": "%s",\n  "created_at": "%s",\n  "by": "scripts/cargo-target-dir.sh"\n}\n' \
           "$_legion_root_json" "$_legion_now" > "$_legion_target_dir/.legion-target.json" 2>/dev/null; then
      printf '⚠️  target 标记写不进去：%s\n' "$_legion_target_dir/.legion-target.json" >&2
      printf '    该目录将来不会被自动回收（#953 只认标记，不认目录名）\n' >&2
    fi
  else
    printf '⚠️  建不了 target 目录：%s\n' "$_legion_target_dir" >&2
    printf '    标记未落，该目录将来不会被自动回收（#953）\n' >&2
  fi
fi

# 让调用方知道分到了哪：打印由调用方决定（source 时不污染输出）
: "${LEGION_TARGET_SPLIT_LOG:=0}"
if [ "$LEGION_TARGET_SPLIT_LOG" = "1" ]; then
  printf '  target-dir = %s（本 worktree 独占，#740）\n' "$CARGO_TARGET_DIR"
fi
