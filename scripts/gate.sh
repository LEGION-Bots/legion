#!/usr/bin/env bash
#
# 交付前的**完整闸门** —— 跑的正是 CI 跑的那几条，一条不多一条不少。
#
# # 为什么需要这个脚本（2026-10-26 真踩过）
#
# 我改完一段文档注释，本地只跑了：
#
#     cargo test -p legion-core --lib delta_counter   # ← 只跑 lib 单元测试
#     cargo fmt --all -- --check
#     cargo clippy --workspace --all-targets -- -D warnings
#
# 全绿，于是推送。CI 立刻红：
#
#     Doc-tests legion_core
#     test .../delta_counter.rs - DeltaCounter::take (line 74) ... FAILED
#     error: unknown start of token: \u{2192}      ← 我把 `load → 5` 写进了
#                                                   没标语言的 ``` 围栏里
#
# ⇒ **`cargo test -p X --lib` 不含 doc test，而 `cargo test --workspace` 含。**
#    我本地跑的集合比 CI 小，所以「本地全绿」根本不等于「CI 会绿」。
#
# ⭐ 判据：**本地闸门必须等于 CI 闸门，不能是它的子集。**
#    子集闸门的绿是**假绿** —— 它给你的是「我没验到的部分大概也没事」的错觉。
#
# # 第二条：闸门里的每一段，必须证明「它真的在测东西」
#
# 上面那条只防「少跑」，防不了「跑了但里面是空的」。
# shi 的仓库 2026-10-26 查出来：`cargo test --workspace` **确实包含 doc test**，
# 但 `Doc-tests ides_core running 10 tests → 0 passed, 10 ignored` ——
# **15 个 doc test 全部 ignored，一个都没跑。命令全，里面是空壳。**
#
# ⚠️ 空壳比子集更隐蔽：你**会看到** `Doc-tests xxx` 那一行，看起来验了。
#
# ⇒ 所以每次跑完 `cargo test`，都用 `scripts/check-gate-coverage.py` 体检：
#    抓「0 passed / N ignored」的块 + 「整个 workspace 一个都没跑」。
#
# # 用法
#
#     ./scripts/gate.sh          # 全跑
#     ./scripts/gate.sh fast     # 跳过 cargo test（只跑 fmt/clippy/前端）
#
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$(pwd)
MODE=${1:-full}
FAIL=0

step() {
  local name=$1
  shift
  printf '\n\033[1m▶ %s\033[0m\n' "$name"
  if "$@"; then
    printf '\033[32m✅ %s\033[0m\n' "$name"
  else
    printf '\033[31m❌ %s\033[0m\n' "$name"
    FAIL=1
  fi
}

# ── Rust ────────────────────────────────────────────────────────────
# ⚠️ 与 .gitea/workflows/ci.yaml 的 `cargo test --workspace` 一致。
#    别用 `-p <crate> --lib` 替代 —— 那样会漏掉集成测试和 doc test。
if [ "$MODE" != "fast" ]; then
  printf '\n\033[1m▶ %s\033[0m\n' "cargo test --workspace（含 doc test！）"
  TEST_LOG=$(mktemp -t gate-test.XXXXXX)
  # ⚠️ 用文件而不是 `| tee` 拿退出码 —— 管道会让 `$?` 变成 tee 的。
  #    （这正是我踩过的坑：`tail` 吃掉 cargo 的退出码，把红看成绿。）
  set +e
  env SKIP_SLOW_CONTRACT=1 cargo test --workspace >"$TEST_LOG" 2>&1
  TEST_RC=$?
  set -e

  # 只显示结果行和失败迹象，不打几千行 `... ok`
  grep -E "test result:|^error|FAILED|panicked|^running" "$TEST_LOG" || true

  if [ "$TEST_RC" -ne 0 ] || grep -q "test result: FAILED" "$TEST_LOG"; then
    printf '\033[31m❌ cargo test --workspace\033[0m\n'
    # ⚠️⚠️ **必须打印是哪个测试红了、为什么红**（2026-10-26 修）
    #
    # 原来这里只打一行 `❌ cargo test --workspace`，然后下面 `rm -f` 把日志删了
    # ⇒ **你知道红了，但不知道为啥红，而且证据被销毁**。
    # 真踩过：有一次 gate 报 `294 passed / 1 failed`，重跑 7 次都没复现，
    # 而日志已经没了 ⇒ 那次失败永远查不清。
    #
    # 判据：**红了要能当场看出是哪个测试**，不是让人再跑一次碰运气。
    echo "──── 失败详情 ────"
    grep -E "^test .* FAILED|^failures:|panicked at|^---- .* stdout ----|assertion" "$TEST_LOG" \
      | head -40 || true
    echo "──── 完整日志：$TEST_LOG ────"
    FAIL=1
  else
    printf '\033[32m✅ cargo test --workspace\033[0m\n'
  fi

  # ⭐ 第二条：跑过的闸门真的在测东西吗？（防「空壳」）
  step "闸门体检（每段都真的在测东西吗）" \
    python3 scripts/check-gate-coverage.py "$TEST_LOG"
  # ⚠️ **只在成功时删日志** —— 失败时保留，那是唯一证据（见上面的注释）
  [ "$FAIL" -eq 0 ] && rm -f "$TEST_LOG"
fi

step "cargo fmt --all -- --check" cargo fmt --all -- --check
step "cargo clippy --workspace --all-targets -D warnings" \
  cargo clippy --workspace --all-targets -- -D warnings

# ── 前端四闸门 ──────────────────────────────────────────────────────
cd "$ROOT/crates/legion-webui"
step "check:tokens" npm run -s check:tokens
step "check:i18n" npm run -s check:i18n
step "check:hljs" npm run -s check:hljs
step "tsc --noEmit" npx tsc --noEmit
step "svelte-check" npx svelte-check --threshold error
step "vitest run" npx vitest run

cd "$ROOT"
if [ "$FAIL" -ne 0 ]; then
  printf '\n\033[31m🚨 有闸门没过 —— 别推。\033[0m\n'
  exit 1
fi
printf '\n\033[32m🎉 全部通过（与 CI 同集）\033[0m\n'
