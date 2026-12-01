#!/usr/bin/env bash
# ============================================================================
# 打包参数一致性闸门 —— 「CI 的 release.yaml」 vs 「本机 scripts/build-windows.sh」
#
# ## 为什么要有这个脚本（2026-11-26 实测，不是推演）
#
# `release.yaml` 的注释从落地那天（86b81b1，2026-11-16）就写着：
#
#   > 与本机 `scripts/build-windows.sh` **同一条命令**。
#
# **那句话是假的。** 它不是「调用脚本」，是把命令**抄了一遍** powershell steps。
# 抄一遍的代价就是会漂，而且真的漂了，两次，都没人发现：
#
# | 漂的地方 | 后果 | 谁付的钱 |
# |---|---|---|
# | `--features byok` 只有脚本有 | CI 出的包 `BYOK_ENABLED = false`，`providers.toml` 完全不读 | v0.5.3 正式包（run 8120） |
# | `DGC_BASE_URL` 校验强度不同 | CI 严（查 scheme / 绝对 URL），脚本只查 `/v1` | 暂未伤到人 |
#
# 第一行是**真金白银**的：阿呆 11-18 的 f0159bc 给脚本改成
# 「两种包都带 byok」（#487），yaml 一个字没动。两个 Cargo.toml 都是
# `default = []` ⇒ feature 只可能来自命令行 ⇒ CI 包 byok 关闭。
# 发出去的包「能装上、配了 providers.toml 但模型选择器里没有」，
# 而同一个版本号用本机脚本打包又是开的 —— 同版本两种行为，最难查。
#
# ## 这个脚本的唯一职责
#
# **把「两边参数不一致」变成红色，而不是静默。** 它不修任何东西，
# 也不试图做单一真相源（那是 issue 里的方案 A，成本更高，见下）。
#
# ## 判据
#
# ① **只比「打包开关」，不比文本。** 两边语法不同（bash 数组 vs
#    powershell 命令行），比文本必然假红。抽成规范化集合再比：
#    `bundles=<值>` / `features=<值>`。
#
# ② **抽不到 = 红，不是「一致」。** 这是本脚本最容易写坏的地方：
#    grep 没匹配上时输出的**空**，和「两边都没有这个参数」长得一模一样。
#    ⇒ 两边的 `bundles=` 必须**都抽到**，抽不到就报「探针失效」并红。
#    同理，一边抽到多个**不同**值也红 —— 那说明注释没剥干净，
#    或者真有两处自相矛盾的声明。
#
# ③ **先剥注释再抽。** 脚本里 `--bundles msi` / `--features byok`
#    在注释中出现了好几次（L27、L142、L150…），不剥就会把注释当命令。
#
# ④ **workflow 侧绝不能出现 `--debug`。** 脚本的 `--debug` 是条件性的
#    （`[ "$MODE" = "debug" ] && ARGS+=(--debug)`），所以只对 workflow
#    做这条单向检查：CI 永远不该出 debug 包。
#
# ⑤ **`--self-test` 必须正负样本都有。** 只验「一致时是绿的」的闸门，
#    跟一个永远 exit 0 的空壳无法区分。
#
# ## 已知边界（别让后来人以为「接了这闸门就全覆盖了」）
#
# 1. **不管 `--config` 清空 beforeBuildCommand。** 那条漂了会**红**
#    （CI 里 `.bin/vite` 缺失 ⇒ 前端构建失败），不会静默 ⇒ 不值得加探针。
#    判据：只拦**静默**的漂移，不拦「会自己叫出来」的漂移。
# 2. **不管 `build-macos.sh`。** macOS 没有 CI runner（煊：苹果每次人工
#    build），没有「CI vs 脚本」这个对照。
# 3. **只管参数字面，不管语义。** 比如 yaml 把 `--features byok` 写成
#    `--features=byok`（等号形态）本脚本抽不到 ⇒ 会红。这是刻意的：
#    宁可假红让人来改探针，也不要假绿。
#
# ## 用法
#   scripts/check-build-parity.sh                      # 真闸门
#   scripts/check-build-parity.sh --self-test          # 正负样本自证（CI 用）
#   scripts/check-build-parity.sh --workflow <f> --script <f>   # 指定文件
#
# 退出码：0 = 一致；1 = 漂移 / 探针失效
# ============================================================================

set -uo pipefail

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORKFLOW="$REPO_ROOT/.gitea/workflows/release.yaml"
BUILD_SCRIPT="$REPO_ROOT/scripts/build-windows.sh"
SELF_TEST=0

while [ $# -gt 0 ]; do
  case "$1" in
    --workflow)  WORKFLOW=$2; shift 2 ;;
    --script)    BUILD_SCRIPT=$2; shift 2 ;;
    --self-test) SELF_TEST=1; shift ;;
    -h|--help)   sed -n '2,66p' "$0" | sed 's/^# \?//'; exit 0 ;;
    *) echo "❌ 未知参数：$1（试试 --help）" >&2; exit 1 ;;
  esac
done

# ── 剥注释 ───────────────────────────────────────────────────────────────
# shell 和 yaml 都用 `#`；行内 `#` 前必须有空白（`url#frag` 这类不动）。
strip_comments() {
  sed -E 's/[[:space:]]+#.*$//' "$1" | grep -vE '^[[:space:]]*#'
}

# ── 抽打包开关 → 规范化集合 ─────────────────────────────────────────────
# 输出形如：（已排序去重）
#   bundles=msi
#   features=byok
# ⚠️ 抽不到任何东西时输出**空** —— 调用方必须把「空」当红色处理。
#
# ⚠️⚠️ 值必须**剥掉尾部标点**再比。2026-11-26 实测栽的：
#    脚本里是 `ARGS+=(--features byok)`，正则抽出来是 `byok)`（收尾括号贴着值），
#    而 workflow 里是 `--features byok --config …`（收尾是空格）⇒ 抽出 `byok`。
#    不剥标点的话**两边人眼一致、机器判漂**，而这个闸门永远红就会被人关掉。
#    剥的集合 = shell / yaml 里可能紧贴值的标点：[] () {} , ; :
extract_flags() {
  local f=$1 body
  body=$(strip_comments "$f") || { echo ""; return; }
  {
    printf '%s\n' "$body" |
      grep -oE -- '--bundles[[:space:]]+[^[:space:]"'"'"']+' |
      sed -E 's/^--bundles[[:space:]]+//; s/[][)(}{,;:]+$//' |
      sed 's/^/bundles=/'
    printf '%s\n' "$body" |
      grep -oE -- '--features[[:space:]]+[^[:space:]"'"'"']+' |
      sed -E 's/^--features[[:space:]]+//; s/[][)(}{,;:]+$//' |
      sed 's/^/features=/'
  } | grep -v '^$' | sort -u
}

# ── 比一对文件 ───────────────────────────────────────────────────────────
# 返回 0 = 一致；1 = 漂移或探针失效（原因打到 stderr）
check_pair() {
  local wf=$1 sc=$2 wf_flags sc_flags rc=0 bad

  if [ ! -f "$wf" ]; then
    echo "❌ 找不到 workflow：$wf" >&2; return 1
  fi
  if [ ! -f "$sc" ]; then
    echo "❌ 找不到打包脚本：$sc" >&2; return 1
  fi

  wf_flags=$(extract_flags "$wf")
  sc_flags=$(extract_flags "$sc")

  # 判据②：同一边出现多个不同值 = 探针被污染或真自相矛盾
  for pair in "workflow:$wf_flags" "脚本:$sc_flags"; do
    local label=${pair%%:*} vals=${pair#*:}
    bad=$(printf '%s\n' "$vals" | cut -d= -f1 | grep -v '^$' | sort | uniq -d)
    if [ -n "$bad" ]; then
      echo "❌ $label 里同一个开关抽到多个不同值：$(echo $bad)" >&2
      echo "   多半是注释没剥干净，或者真有两处互相矛盾的声明：" >&2
      printf '%s\n' "$vals" | sed 's/^/     /' >&2
      rc=1
    fi
  done

  # 判据②：抽不到 = 探针失效，绝不能当「一致」
  if ! printf '%s\n' "$wf_flags" | grep -q '^bundles='; then
    echo "❌ 在 workflow 里抽不到 --bundles —— 探针失效，不是「没有这个参数」" >&2
    echo "   查：$wf 里还有没有 'tauri ... build --bundles <值>' 这条命令？" >&2
    echo "   抽到的东西：${wf_flags:-（空）}" >&2
    rc=1
  fi
  if ! printf '%s\n' "$sc_flags" | grep -q '^bundles='; then
    echo "❌ 在打包脚本里抽不到 --bundles —— 探针失效" >&2
    echo "   查：$sc 里的 ARGS=(...) 还写不写 --bundles？" >&2
    echo "   抽到的东西：${sc_flags:-（空）}" >&2
    rc=1
  fi

  # 判据④：workflow 侧不许出现 --debug（单向）
  if strip_comments "$wf" | grep -qE -- '--debug([^a-z]|$)'; then
    echo "❌ workflow 里出现了 --debug —— CI 绝不能出 debug 包当 release 发" >&2
    rc=1
  fi

  if [ "$wf_flags" != "$sc_flags" ]; then
    echo "❌ 打包参数不一致" >&2
    echo "   workflow（${wf}）：" >&2
    printf '%s\n' "${wf_flags:-（空）}" | sed 's/^/     /' >&2
    echo "   脚本（${sc}）：" >&2
    printf '%s\n' "${sc_flags:-（空）}" | sed 's/^/     /' >&2
    echo "   ⇒ 只差一个开关也够让发出去的包行为不同（实例：--features byok）" >&2
    rc=1
  fi

  return $rc
}

# ── 自证：正负样本 ───────────────────────────────────────────────────────
self_test() {
  local tmp fails=0
  tmp=$(mktemp -d) || { echo "❌ mktemp 失败" >&2; exit 1; }
  # shellcheck disable=SC2064
  trap "rm -rf '$tmp'" EXIT

  # 正样本：与仓库现状同形
  cat > "$tmp/sc_good" <<'EOF'
ARGS=(build --bundles msi --config '{"build":{"beforeBuildCommand":""}}')
[ "$MODE" = "debug" ] && ARGS+=(--debug)
ARGS+=(--features byok)
EOF
  # workflow 侧同形（含 powershell 转义）
  cat > "$tmp/wf_good" <<'EOF'
          node $tauriJs build --bundles msi --features byok --config '{\"build\":{\"beforeBuildCommand\":\"\"}}'
EOF

  expect() { # expect <期望 0/1> <名字> <wf> <sc>
    local want=$1 name=$2 wf=$3 sc=$4 got=0
    check_pair "$wf" "$sc" >/dev/null 2>&1 || got=1
    if [ "$got" != "$want" ]; then
      echo "❌ 自证失败：$name 期望 exit=$want 实际 exit=$got" >&2
      check_pair "$wf" "$sc" >&2 || true
      fails=$((fails+1))
    else
      printf '  ✔ %-42s exit=%s\n' "$name" "$got"
    fi
  }

  # expect_flags <名字> <文件> <必须包含的行…> —— 「红对了原因」的断言：
  # 证明某一边的抽取值恰好是什么，而不只是「它红了」。
  expect_flags() {
    local name=$1 f=$2; shift 2
    local got rc=0 line
    got=$(extract_flags "$f")
    for line in "$@"; do
      if ! printf '%s\n' "$got" | grep -qxF -- "$line"; then
        echo "❌ 自证失败：$name —— 抽取值里没有 '$line'（实际：$(echo "$got" | tr '\n' ' ')）" >&2
        fails=$((fails+1)); rc=1
      fi
    done
    [ "$rc" = 0 ] && printf '  ✔ %-42s 抽到 %s\n' "$name" "$(echo "$got" | tr '\n' ',' | sed 's/,$//')"
    return 0
  }

  # ── 负样本 1：真现场。yaml 少 --features byok（2026-11-26 就是这个形态）
  # ⚠️ 用行内 sed 而不是 `grep -v '--features'`：wf_good 只有一行，
  #    grep -v 会把整行删光 ⇒ 空文件 ⇒ 闸门确实红了，**但红的原因是
  #    「抽不到 bundles」，不是「少一个 feature」** —— 那证明不了区分力。
  #    这正是「看见 0 和没看见长得一样」的变体：红了不等于红对了。
  sed 's/ --features byok//' "$tmp/wf_good" > "$tmp/wf_no_byok"
  if [ ! -s "$tmp/wf_no_byok" ]; then
    echo "❌ 造负样本失败：wf_no_byok 为空（负样本无效，红也证明不了什么）" >&2
    fails=$((fails+1))
  fi

  # ── 负样本 2：yaml 少 --bundles
  sed 's/--bundles msi //' "$tmp/wf_good" > "$tmp/wf_no_bundles"

  # ── 负样本 3：两边都抽不到（空文件 = 空壳闸门）
  : > "$tmp/empty"

  # ── 负样本 4：workflow 里出现 --debug
  sed 's/--bundles msi/--bundles msi --debug/' "$tmp/wf_good" > "$tmp/wf_debug"

  # ── 负样本 5：脚本侧 features 抽到两个不同值（注释没剥干净的形态）
  { cat "$tmp/sc_good"; echo 'ARGS+=(--features magpie)'; } > "$tmp/sc_two_features"

  echo "自证开始（正 1 + 负 5）："
  expect 0 "正样本：两边一致"                     "$tmp/wf_good"          "$tmp/sc_good"
  expect 1 "负样本：yaml 少 --features byok"      "$tmp/wf_no_byok"       "$tmp/sc_good"
  # ⭐ 区分力断言：负样本 1 少了 byok，但 bundles 必须还在。
  #    否则「红」可能来自抽不到 bundles，那就没证明它的红是因为少了 feature。
  expect_flags "负样本1 抽到 bundles 且只差 features" "$tmp/wf_no_byok" "bundles=msi"
  expect 1 "负样本：yaml 少 --bundles"            "$tmp/wf_no_bundles"    "$tmp/sc_good"
  expect 1 "负样本：两边都抽不到（空壳）"          "$tmp/empty"            "$tmp/empty"
  expect 1 "负样本：workflow 带 --debug"          "$tmp/wf_debug"         "$tmp/sc_good"
  expect 1 "负样本：脚本侧同一开关两个值"          "$tmp/wf_good"          "$tmp/sc_two_features"

  if [ "$fails" -ne 0 ]; then
    echo "❌ 自证失败 $fails 条 —— 这个闸门本身不可信，别用它拦别人" >&2
    exit 1
  fi
  echo "✅ 自证通过（6/6）"
}

if [ "$SELF_TEST" = 1 ]; then
  self_test
  exit 0
fi

# ── 真闸门 ───────────────────────────────────────────────────────────────
echo "打包参数一致性："
echo "  workflow = $WORKFLOW"
echo "  脚本     = $BUILD_SCRIPT"
if ! check_pair "$WORKFLOW" "$BUILD_SCRIPT"; then
  echo >&2
  echo "修法：让两边一致。" >&2
  echo "  ⚠️ 别只改一边 —— 这个闸门存在的理由就是「改一边忘了另一边」。" >&2
  echo "  判据是「这个包给谁」：两个 Cargo.toml 都是 default = []，" >&2
  echo "  feature 只能从命令行来 ⇒ 漏了 --features byok 就是功能静默消失。" >&2
  exit 1
fi
echo "✅ 一致"
