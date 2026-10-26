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
  # ⚠️ SKIP_SLOW_CONTRACT=1 与 CI 相同（耗时断言在 CI 环境不稳，见 issue #53）
  step "cargo test --workspace（含 doc test！）" \
    env SKIP_SLOW_CONTRACT=1 cargo test --workspace
fi

step "cargo fmt --all -- --check" cargo fmt --all -- --check
step "cargo clippy --workspace --all-targets -D warnings" \
  cargo clippy --workspace --all-targets -- -D warnings

# ── 前端四闸门 ──────────────────────────────────────────────────────
cd "$ROOT/crates/legion-webui"
step "check:tokens" npm run -s check:tokens
step "check:i18n" npm run -s check:i18n
step "tsc --noEmit" npx tsc --noEmit
step "svelte-check" npx svelte-check --threshold error
step "vitest run" npx vitest run

cd "$ROOT"
if [ "$FAIL" -ne 0 ]; then
  printf '\n\033[31m🚨 有闸门没过 —— 别推。\033[0m\n'
  exit 1
fi
printf '\n\033[32m🎉 全部通过（与 CI 同集）\033[0m\n'
