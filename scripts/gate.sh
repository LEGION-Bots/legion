#!/usr/bin/env bash
#
# 交付前的**完整闸门** —— 目标：跑的就是 CI 跑的那几条，一条不多一条不少。
#
# ⚠️ 2026-11-09 之前这句话是**假的**（自述不等于事实）。实测三处偏差：
#
#   | 项 | CI | 本地（修前）|
#   |---|---|---|
#   | clippy | `--all-features -- -D warnings` | 少了 `--all-features` |
#   | shutdown_contract | 单独一步 `--nocapture` | **完全没跑** |
#   | 前端 | `npm run typecheck` / `npm test` | `npx tsc` + `npx svelte-check` / `npx vitest` |
#
#   ⇒ 这正是 AGENTS.md §3.2 说的「本地跑的命令必须逐字等于闸门跑的」。
#     三处都已修。**以后再改这里，先去看 .gitea/workflows/ 对应那一步。**
#
# ⚠️ 唯一的**有意**差异：fmt。
#    CI 用 `rustfmt --check` 逐文件（干净 runner 上 `cargo fmt` 会去拉 ides-core 的 git 依赖），
#    本地用 `cargo fmt --all --check`。fmt.yaml 里论证过两者结果一致。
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

# ── 每个 worktree 独占的 cargo target（issue #740）──────────────
#
# 本机用户级 `CARGO_TARGET_DIR=G:\rust-target` 会让**所有** worktree 落到
# 同一个 target：实测 `debug/.fingerprint` 3118 个目录 / 413 个唯一包，
# 其中 legion-ides 493 份、legion-core 401 份（24 个 worktree 各一遍）。
# 而且 `debug/legion.exe` 是同一个路径，两个 worktree 各编一次就互相覆盖。
#
# 优先级也测过：环境变量**压过** `<repo>/.cargo/config.toml`，所以没法在
# config 层修，只能在这里 export 一个更具体的值。
#
# 不覆盖 CI / 不覆盖没设变量的机器 / `LEGION_SHARED_TARGET=1` 可一键回退。
# 细节全在 `scripts/cargo-target-dir.sh` 头注释。
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/cargo-target-dir.sh"
if [ "${LEGION_TARGET_SPLIT:-0}" = "1" ]; then
  printf '\033[2m  cargo target = %s（本 worktree 独占，#740）\033[0m\n' "$CARGO_TARGET_DIR"
fi

# ── 测试进程的数据根（issue #514）─────────────────────────────
#
# ⚠️ **这一条和 CI 那五个 workflow 是同一件事，缺一个都不算修好。**
#
# 只隔离 CI 更坏：CI 干净了 ⇒ 意味着「问题解决了」⇒ 本地跑 gate 照样污染，
# 而**没人再怀疑它**。
#
# 判据同 `windows.yaml`：`Roots::detect()` 是唯一读环境的地方
# （`crates/legion-core/src/paths.rs`），设了它全部测试自动隔离，
# 一行测试代码都不用改。
#
# ⚠️ **路径形态必须跟平台一致**：Windows 上 `/tmp/x` 的 `is_absolute()` 是
#    **false**（有 root、没 prefix）⇒ `detect_from` 会忽略它并只打一行
#    eprintln，等于没设，而且看起来是绿的。
#
# 已有 LEGION_HOME 时不覆盖 —— 想跑真数据的人自己会说。
if [ -z "${LEGION_HOME:-}" ]; then
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) LEGION_HOME="$(cygpath -w "$(mktemp -d)")" ;;
    *)                     LEGION_HOME="$(mktemp -d)" ;;
  esac
  export LEGION_HOME
  printf '\033[2m  LEGION_HOME = %s（issue #514：测试不碰真实 ~/.legion）\033[0m\n' "$LEGION_HOME"
fi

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

# ── skill 副本漂移闸门已删（2026-12-16）──────────────────────────────
# `.ides/` 那 9 本 skill 是 hermes-rs-ides 时代的遗留，煊定「过时了，删掉，用 legion 自己的」
# ⇒ 它们就是 `~/.legion/skills/` 里那 9 本（legion 的 skill 根是唯一一份，仓库侧不再有副本）。
# 没有对照物就没有「漂移」可查 ⇒ `scripts/check-skill-drift.sh` 连同 CI 里的 --self-test 一起删了。
# 别再把它加回来：加回来只会让每一本 skill 的每次编辑都要手动同步两份。

# ── 文档预算 + 判据快照（#916）──────────────────────────────
# 纯文本扫，秒级 —— 放在 cargo 之前：早失败能省掉后面几分钟编译。
#
# ⚠️ **两侧都要挂**（本文件 + `.gitea/workflows/ci.yaml` 的 `test` job）。
#    判据同本文件头部那条：**子集闸门的绿是假绿**。
#    只挂 CI ⇒ 本地跑完是绿的、推上去红；只挂本地 ⇒ CI 不拦别人。
#
# ⚠️ **两层：先自证，再真检查。**
#    只跑真检查的话，把脚本改成永远 `return 0` 同样是绿的 ——
#    而且**没有任何迹象**。同款两层见 `check-build-parity.sh` 在 ci.yaml 里的用法。
step "文档预算 + 判据快照（先自证闸门有区分力）" \
  python3 scripts/check-doc-budget.py --self-test
step "文档预算 + 判据快照（真检查）" \
  python3 scripts/check-doc-budget.py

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
  # ⚠️ 两层：先自证判据有区分力，再真检查 —— 同 check-doc-budget.py。
  #    只跑真检查的话，把判据改成永远通过同样是绿的，且没有任何迹象。
  step "闸门体检（先自证判据有区分力）" \
    python3 scripts/check-gate-coverage.py --self-test
  step "闸门体检（每段都真的在测东西吗）" \
    python3 scripts/check-gate-coverage.py "$TEST_LOG"

  # ⚠️ **只在成功时删日志** —— 失败时保留，那是唯一证据（见上面的注释）
  [ "$FAIL" -eq 0 ] && rm -f "$TEST_LOG"

  # ── 慢测那一条：CI 里是**单独一步**，这里以前漏了（2026-11-09 修）──
  # ⚠️ `cargo test --workspace` 跑 <它>，但 CI 又单独跑了一遍 `--nocapture`。
  #    为什么：`cargo test` 默认**捕获成功测试的 stdout**，那个测试的耗时断言
  #    是在 stdout 里看的 ⇒ 不看 nocapture 输出等于没验。
  #    本地以前不跑这一步 ⇒ **「本地全绿」不含这一条**，跟 CI 不同集。
  step "shutdown_contract（--nocapture，CI 单独一步）" \
    env SKIP_SLOW_CONTRACT=1 cargo test -p legion-ides --test shutdown_contract -- --nocapture
fi

# ── target 回收的判据自测（issue #953）─────────────────────────
# 纯字符串判据，不编任何东西，秒级。放 fast 也能跑。
#
# ⚠️ 这一步是**闸门**，不是演示：不挂进 gate.sh 的测试等于没写，
#    判据失效了也没人知道。
step "cargo-target-reap 判据自测（#953）" \
  bash scripts/cargo-target-reap-test.sh

# ── fmt ────────────────────────────────────────────────────────────────
# ⚠️ 与 CI **机制不同、结果等价**（fmt.yaml 里已论证）：
#    CI 用 `rustfmt --check --edition 2021 <git 跟踪的 .rs>`，
#    因为干净 runner 上 `cargo fmt` 会为解析 workspace 去拉 ides-core（git 依赖）。
#    本地有 git 缓存，`cargo fmt --all --check` 没这个问题，且实测两者输出一致。
step "cargo fmt --all -- --check" cargo fmt --all -- --check

# ── clippy ─────────────────────────────────────────────────────────────
# ⚠️⚠️ `--all-features` 不能少（2026-11-09 修）。
#    CI 是 `--all-features -- -D warnings`，本地以前少了 `--all-features`。
#    ⇒ **本地绿、CI 红**的经典成因（AGENTS.md §3.2 点名的就是这个）。
#    当前 workspace 没有 `[features]` ⇒ 缺失暂时无害，**但那是将来埋雷**：
#    一旦有人加 feature，两边立刻分叉，且没人会发现。
step "cargo clippy --workspace --all-targets --all-features -D warnings" \
  cargo clippy --workspace --all-targets --all-features -- -D warnings

# ── 前端四闸门 ──────────────────────────────────────────────────────
# ⚠️ 必须用 `npm run <script>`，**不用 `npx`**（2026-11-09 对齐 CI）。
#
#    CI（frontend.yaml 里那五个 `npm run` step）跑的是：
#        npm run typecheck / check:tokens / check:i18n / check:hljs / npm test
#    ⚠️ 这里原来写的是「frontend.yaml:123-142」—— **行号会腐**：
#        #1284 只改了 timeout 和 npm ci 那两处，就把 123-142 推到了 153-172。
#        写内容不写行号，就不用人去同步。
#    本地以前写成 `npx tsc` / `npx svelte-check` / `npx vitest`，两个问题：
#      ① `npm run typecheck` = `tsc --noEmit && svelte-check --threshold error`
#         —— 一条命令；本地拆成两条，**哪天 script 里加了东西就跟不上**
#      ② frontend.yaml 开头关于 `svelte-check` 依赖那段注释明写：「不能用
#         npx svelte-check：npx 在干净 runner 上会现下包，慢 + 版本漂移」。本地有
#         node_modules 时 npx 走本地，但**一旦 node_modules 缺 .bin 就现下**
#         （本机实测 `.bin` 就是缺的）。
cd "$ROOT/crates/legion-webui"
step "check:tokens" npm run -s check:tokens
step "check:i18n" npm run -s check:i18n
step "check:hljs" npm run -s check:hljs
# ⭐ 动画类纪律（#446 / #451）—— 「用了 tw-animate-css 的族，但包里没那个族」
#    是**零成本的错**：不报错、不影响构建，只有真渲染才看得见（#446 藏了很久）。
step "check:tailwind-classes" npm run -s check:tailwind-classes
# ⭐ 颜色类纪律（#451 第 ③ 类）—— 「写了 bg-foo，而 --color-foo 从没注册」
#    也是零成本的错（#733：色块透明、无描边，藏到有人真的看才被发现）。
#    判据是**编译器实编**（`@tailwindcss/node` 的 compile），Δ=0 才算死。
step "check:tailwind-colors" npm run -s check:tailwind-colors
# ⚠️ 这一条 = tsc --noEmit && svelte-check --threshold error（CI 也是这一条）
step "typecheck（tsc + svelte-check）" npm run -s typecheck
step "npm test（vitest run）" npm run -s test

cd "$ROOT"
if [ "$FAIL" -ne 0 ]; then
  printf '\n\033[31m🚨 有闸门没过 —— 别推。\033[0m\n'
  exit 1
fi
printf '\n\033[32m🎉 全部通过（与 CI 同集）\033[0m\n'
