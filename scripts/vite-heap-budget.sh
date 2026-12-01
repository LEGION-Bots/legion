#!/usr/bin/env bash
# 算 `vite build` 该给 V8 多少堆 —— 按容器真实内存上限**算**，不靠 node 默认值。
#
# ## 为什么需要这个脚本
#
# 2026-12-01 run 10322（release / build linux deb，homebase 容器）：
#
#     ✓ 8195 modules transformed.
#     rendering chunks...
#     [243:0x110d1000] 80342 ms: Mark-Compact 1989.2 (2091.7) -> 1989.2 (2091.7) MB
#     FATAL ERROR: Ineffective mark-compacts near heap limit
#     Aborted (core dumped)          ← exit 134 = SIGABRT，是 V8 自己中止
#
# 本机同一份代码、同一个 vite 的对照实验（PC-DENGXUAN，node v24）：
#
#     1792 MB  ❌ 崩在 rendering chunks
#     2048 MB  ✅ 40.2 s
#     2304 MB  ✅ 41.2 s
#
# ⇒ 堆峰值就在 **1.8–2.0 GB** 之间。容器里 node 按可见内存派生出 1989 MB 的
#   默认上限 —— 比 2048 还低几十 MB，所以**必然**崩，而且崩得毫无解释力
#   （报 OOM 而不是报"容器太小"）。
#
# 两个曾经走错的方向，写在这儿免得再走一遍：
#   · **不是内存泄漏**：它死在 transform 全过之后的 `rendering chunks`，
#     泄漏的曲线会在转换阶段随模块数线性累积就炸，不会熬到最后一步。
#   · **不是 CPU 不够**：日志里 `mu = 0.067`（有效工作占比 6.7%）看着像
#     GC 抢不到 CPU，但那是**贴边时的果不是因** —— 堆一旦饱和，Mark-Compact
#     就会反复重试，把 mu 拉下去。给足堆之后本机 40 s 跑完，mu 一点不低。
#
# ## 用法
#
#     scripts/vite-heap-budget.sh check    # 算完判够不够；不够 → exit 1 并说清怎么修
#     scripts/vite-heap-budget.sh print    # 只打印数字（给 NODE_OPTIONS 用）
#
# ## 为什么不写死 `--max-old-space-size=4096`
#
# 堆设得比容器内存还大是**更坏的失败**：V8 会一路分配到被 OOM killer
# 杀掉（exit 137），日志里连"我该要多少"都看不出来。所以堆按上限算，
# 上限不够就在 5 秒内指名报错。
#
# ⚠️ 只用于**容器/CI**。Windows 那台是裸机、node 默认 4288 MB、实测能过，
#    不必套这一层（多一处算错的机会）。
set -eu

MIN_HEAP_MB=${MIN_HEAP_MB:-2560}   # 实测峰值 1.8–2.0 GB，留 ~600 MB 余量
MAX_HEAP_MB=${MAX_HEAP_MB:-4096}   # 再大没意义：只会让 OOM killer 来得更晚
RATIO=${RATIO:-70}                 # 上限的 70% 给堆，剩下留给 node 非堆内存 + 页缓存

MODE=${1:-check}
case "$MODE" in
  check | print | self-test) ;;
  *)
    echo "用法：$0 [check|print|self-test]"
    exit 2
    ;;
esac

# self-test 要能在**任何**宿主上验算法（它就是造假 cgroup 文件去跑），
# 所以探测和计算只在 check / print 时做。
if [ "$MODE" != "self-test" ]; then

# 测试钩子：把探测根换掉，就能在非 Linux 上验这套算法（见文末 self-test）
CGROUP_ROOT=${LEGION_CGROUP_ROOT:-}
MEMINFO=${LEGION_MEMINFO:-/proc/meminfo}

LIM_MB=""
LIM_SRC=""
FALLBACK=0
TRIED=""
for f in \
  "${CGROUP_ROOT}/sys/fs/cgroup/memory.max" \
  "${CGROUP_ROOT}/sys/fs/cgroup/memory/memory.limit_in_bytes"
do
  TRIED="$TRIED $f"
  [ -r "$f" ] || continue
  v=$(cat "$f" 2>/dev/null || true)
  # v2 的"无限"是一个字面量 `max`；v1 的"无限"是一个超大数
  case "$v" in '' | max) continue ;; esac
  case "$v" in *[!0-9]*) continue ;; esac
  [ "$v" -lt 1099511627776 ] || continue    # > 1 TB 当成"无限"
  LIM_MB=$(( v / 1024 / 1024 ))
  LIM_SRC="$f"
  break
done

if [ -z "$LIM_MB" ]; then
  # 读不到 cgroup 就退回 meminfo。⚠️ **但容器里 meminfo 报的常常是宿主机**，
  # 信它就等于把堆开成宿主机的 70% —— 一超容器就被 OOM killer 杀了（exit 137），
  # 比 OOM 堆更难查。所以这个兜底**不当真相**：带一个 FALLBACK 标记，
  # 下面把堆按「实测安全下限」保守取，并且把来源不可靠这件事说出来。
  if [ -r "$MEMINFO" ]; then
    LIM_MB=$(awk '/^MemTotal:/{printf "%d", $2/1024}' "$MEMINFO")
    LIM_SRC="$MEMINFO"
    FALLBACK=1
  fi
fi

if [ -z "$LIM_MB" ] || [ "$LIM_MB" -le 0 ]; then
  echo "❌ 既读不到 cgroup 内存上限，也读不到 $MEMINFO —— 算不出堆预算，不猜。"
  echo "   （在容器里跑：确认 /sys/fs/cgroup 已挂进 job 容器）"
  exit 1
fi

if [ "$FALLBACK" = 1 ]; then
  # ⚠️ 必须走 stderr：`print` 的 stdout 是给 `$(...)` 吃的纯数字。
  #    第一版把 warn 打到 stdout，`print` 就输出「四行警告 + 2560」
  #    ⇒ `NODE_OPTIONS="--max-old-space-size=⚠️ 读不到 cgroup…2560"`
  #    ⇒ node 报一个看不懂的参数错。self-test 就是这条抓出来的。
  {
    echo "⚠️ 读不到 cgroup 上限，退回 $MEMINFO = ${LIM_MB} MB ——"
    echo "   容器里这个值常常是**宿主机**的，不可当作真相。"
    echo "   ⇒ 堆按实测安全下限 ${MIN_HEAP_MB} MB 保守取，不跟着它飞。"
    echo "   ⇒ 试过：${TRIED:-（无候选）}"
    echo "   ⇒ 想让它准：把 /sys/fs/cgroup 挂进 job 容器（runner 配置，归 er）。"
  } >&2
fi

HEAP=$(( LIM_MB * RATIO / 100 ))
[ "$HEAP" -gt "$MAX_HEAP_MB" ] && HEAP=$MAX_HEAP_MB
if [ "$FALLBACK" = 1 ] && [ "$HEAP" -gt "$MIN_HEAP_MB" ]; then
  # 上限不可信 ⇒ 最多给到「实测已验证能跑完」的下限，不跟着宿主机的数字飞
  HEAP=$MIN_HEAP_MB
fi

fi   # ← 结束「非 self-test」分支

case "$MODE" in
  print)
    echo "$HEAP"
    ;;
  self-test)
    # 尺子先证明有区分力：四个场景，三个该绿一个该红，每个都断言到**具体值**。
    # 只 grep 「有没有报错」不够 —— 报错可能是别的原因（老毛病）。
    T=$(mktemp -d)
    trap 'rm -rf "$T"' EXIT
    mk() { mkdir -p "$T/$1/sys/fs/cgroup"; }
    mk ok;     printf '4294967296\n' > "$T/ok/sys/fs/cgroup/memory.max"
    mk small;  printf '2147483648\n' > "$T/small/sys/fs/cgroup/memory.max"
    mk fallback; printf 'max\n' > "$T/fallback/sys/fs/cgroup/memory.max"
    printf 'MemTotal:        8388608 kB\n' > "$T/fallback/sys/fs/cgroup/meminfo"
    mk none
    fail=0
    chk() {  # chk <名字> <期望> <实际>
      if [ "$2" = "$3" ]; then printf '  ✔ %-28s %s\n' "$1" "$3"
      else printf '  ✘ %-28s 期望 %s 实际 %s\n' "$1" "$2" "$3"; fail=$((fail+1)); fi
    }
    echo "self-test："
    chk "4 GiB → 堆" 2867 "$(LEGION_CGROUP_ROOT=$T/ok bash "$0" print)"
    LEGION_CGROUP_ROOT=$T/ok bash "$0" check >/dev/null 2>&1 && r=0 || r=1; chk "4 GiB → check 绿" 0 "$r"
    chk "2 GiB → 堆" 1433 "$(LEGION_CGROUP_ROOT=$T/small bash "$0" print)"
    LEGION_CGROUP_ROOT=$T/small bash "$0" check >/dev/null 2>&1 && r=0 || r=1; chk "2 GiB → check 红" 1 "$r"
    chk "max → 退回 meminfo，保守取" 2560 \
      "$(LEGION_CGROUP_ROOT=$T/fallback LEGION_MEMINFO=$T/fallback/sys/fs/cgroup/meminfo bash "$0" print)"
    # 兜底时必须**说出来**，否则“用了宿主机的数”和“读了真上限”长得一样
    LEGION_CGROUP_ROOT=$T/fallback LEGION_MEMINFO=$T/fallback/sys/fs/cgroup/meminfo bash "$0" check 2>&1 \
      | grep -q '不可当作真相' || { echo "  ✘ 兜底时没有 warn"; fail=$((fail+1)); }
    LEGION_CGROUP_ROOT=$T/none LEGION_MEMINFO=$T/none/nope bash "$0" check >/dev/null 2>&1 && r=0 || r=1
    chk "读不到 → 红（不猜）" 1 "$r"
    # 红的那两条不能只是「红了」，原因得对得上 —— 免得把擦伤当成判据
    LEGION_CGROUP_ROOT=$T/small bash "$0" check 2>&1 | grep -q '算出的堆 1433 MB < 下限' \
      || { echo "  ✘ 2 GiB 红的原因不对劲"; fail=$((fail+1)); }
    LEGION_CGROUP_ROOT=$T/none LEGION_MEMINFO=$T/none/nope bash "$0" check 2>&1 | grep -q '算不出堆预算' \
      || { echo "  ✘ 读不到时红的原因不对劲"; fail=$((fail+1)); }
    # 兜底路径的 check 输出
    # 兜底路径的 check 输出**不能自己撒谎**。不靠措辞，改断「算术自洽」：
    #   正常路径：同一行里必须同时出现上限和堆（4096 … 2867）——
    #            ⚠️ 不能用 `= 2867 MB` 这种弱判据：把算式删了只剩「⇒ V8 堆 = 2867 MB」
    #            它照样命中（变异 M2 实测过，那条断言当时是绿的）。
    #   兜底路径：堆必须等于下限 2560，且**不能**出现「拿退回值算出来的那个数」
    #            （8192 × 70% = 5734）—— 那个数一旦出现在日志里，读的人就会以为
    #            堆是它算出来的。这正是 run 10347 日志的毛病：写了「14822 取 70%」
    #            却真的给了 2560，两个数对不上，输出自己撒谎。
    # 两条都有区分力：把 fallback 改回「跟着 meminfo 飞」（变异 M1），后两条立刻红。
    FB_OUT=$(LEGION_CGROUP_ROOT=$T/fallback LEGION_MEMINFO=$T/fallback/sys/fs/cgroup/meminfo bash "$0" check 2>&1)
    OK_OUT=$(LEGION_CGROUP_ROOT=$T/ok bash "$0" check 2>&1)
    printf '%s' "$OK_OUT" | grep -q '4096.*2867' \
      || { echo "  ✘ 正常路径没写出「上限 4096 × 70% = 2867」这个算式"; fail=$((fail+1)); }
    printf '%s' "$FB_OUT" | grep -q '= 2560 MB' \
      || { echo "  ✘ 兜底时没写出堆 = 2560（下限）"; fail=$((fail+1)); }
    printf '%s' "$FB_OUT" | grep -q '5734' \
      && { echo "  ✘ 兜底时把「退回值 × 70% = 5734」写进了日志"; fail=$((fail+1)); }
    printf '%s' "$FB_OUT" | grep -q '不是按上面那个数算的' \
      || { echo "  ✘ 兜底时没说清堆不是按那个数算的"; fail=$((fail+1)); }
    if [ "$fail" -eq 0 ]; then echo "✅ self-test 全过（6 条断言 + 5 条原因/告警/算术自洽断言）"; exit 0; fi
    echo "❌ self-test 有 $fail 条不合格"; exit 1
    ;;
  check)
    # ⚠️ 两种来源必须分开说。run 10347 的真实日志曾经长这样：
    #
    #     内存上限：14822 MB（来源 /proc/meminfo，取 70%）   ← 14822×70% = 10375
    #     ⇒ NODE_OPTIONS=--max-old-space-size=2560           ← 实际是 2560
    #
    #   两个数对不上，任何人读都会以为脚本算错了。实际是兜底把堆压到了下限，
    #   但那行照抄了正常路径的措辞 ⇒ **输出自己撒谎**。日志是排障时的唯一证据，
    #   它不能说一句「取 70%」而实际没取。
    if [ "$FALLBACK" = 1 ]; then
      echo "内存上限：读不到 cgroup（没挂进来），算不出容器配额"
      echo "   退回值 ${LIM_MB} MB 来自 $LIM_SRC —— 宿主机值，不是这个容器的配额"
      echo "   试过的路径：${TRIED:-（无候选）}"
      echo "⇒ V8 堆 = ${HEAP} MB（按实测安全下限取，不是按上面那个数算的）"
      echo "⇒ NODE_OPTIONS=--max-old-space-size=$HEAP"
    else
      echo "内存上限：${LIM_MB} MB（来源 $LIM_SRC）"
      echo "⇒ V8 堆 = ${LIM_MB} × ${RATIO}% = ${HEAP} MB"
      echo "⇒ NODE_OPTIONS=--max-old-space-size=$HEAP"
    fi
    if [ "$HEAP" -lt "$MIN_HEAP_MB" ]; then
      echo ""
      echo "❌ 这个容器给不下来：算出的堆 ${HEAP} MB < 下限 ${MIN_HEAP_MB} MB。"
      echo "   实测 vite build 的堆峰值在 1.8–2.0 GB 之间（1792 MB 崩 / 2048 MB 过），"
      echo "   1989 MB 这种'差几十 MB'的上限就是它一直红的原因。"
      echo ""
      echo "   修法（按优先级）："
      echo "     ① 把 homebase runner 的 job 容器内存提到 ≥ 4 GB（runner 配置，归 er）"
      echo "     ② 或把这个 job 的 runs-on 换到内存更大的 runner（如 e3-host）"
      echo "   不要靠'这次运气好'过去 —— 峰值贴着上限，就是必崩。"
      exit 1
    fi
    ;;
  *)
    echo "用法：$0 [check|print|self-test]"
    exit 2
    ;;
esac
