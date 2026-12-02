#!/usr/bin/env bash
# ============================================================================
# 把发版更新包推给 dgc —— `POST /v1/release/upload`
#
# ## 为什么要有这个脚本（不是直接在 release.yaml 里写一条 curl）
#
# 这一步的失败模式**全是静默的**，每一条都会让坏包上生产、用户自动更新装上：
#
# | 失败模式 | 不加防护的后果 |
# |---|---|
# | 4xx 当成功 | job 绿了，`/download/` 上还是旧包，没人发现直到用户投诉 |
# | token 打进日志 | `Authorization` 进 job 日志，长期留存、全员可见 |
# | 路径多了个尾斜杠 | 落到 nginx 的 8m 那条 location → 413，而 413 的解释在错误正文里 |
# | 版本不是更新 | 409 `version_not_newer`，被当成网络抖动去重试，重试永远 409 |
# | 重跑同一 tag | 200 + `idempotent: true` —— **不是错**，但被当成失败去重试就白跑 |
#
# 这些判据如果不写成可自证的东西，就只是「我手工跑过一次」——一次性的。
# 所以 `--self-test` 不是附赠品，是这个脚本存在的理由（同 #1316 的形状）。
#
# ## ⚠️ 为什么不带 `curl -f`
#
# ten 给的样例是 `curl -fsS`。`-f` 会让 curl 在 4xx/5xx 时**吞掉响应体**
# 并 exit 22 —— 而 4xx 的响应体里带着 `upload_id`，那是从 `/var/log/dgc.log`
# grep 审计（ip / token 指纹 / 版本 / 拒因）的唯一钥匙。
#
# 所以这里用 `-o <body> -w '%{http_code}'` 自己判状态码。这比 `-f` **更严**：
# `-f` 只管「是不是 2xx」，这里还额外解析语义（409 的 `version_not_newer`、
# 200 的 `idempotent`），能给出「该怎么修」而不只是「失败了」。
#
# ## 判据
#
# ① **只有 2xx 才是成功。** 拿不到 http_code（连接失败 / DNS 失败）也是红。
# ② **4xx 要把 `upload_id` 打出来。** 打不出来就明说打不出来，不假装没有。
# ③ **token 绝不出现在任何输出里。** self-test 有一条判据专门抓这个。
# ④ **凭据缺失 / 包不存在时，一个请求都不发。** 否则「配置错了」会变成
#    「服务器拒绝了」——排查方向直接跑偏。
#
# ## 已知边界（别以为接了这脚本就全覆盖）
#
# 1. **不验签。** pubkey 是 legion 的领域，客户端 tauri updater 本来就会验。
#    dgc 多实现一份 = 第二份判据。
# 2. **不保证「传上去的就是打出来的」。** 那是服务端做的（`SHA256SUMS.txt`
#    逐字节对账 + `platforms.*.url` 指向包内真实成员）。脚本只管送。
# 3. **workflow_dispatch 下不会跑。** 只在 `event_name == 'release'` 时跑 ——
#    dispatch 没有 release body ⇒ 没有 notes ⇒ 推上去是残废版。
#    代价：这步第一次被真执行，就是真发版那一刻。self-test 只能保证**逻辑**对，
#    网络连通性 / 真 token / nginx 放行，都得等那天。
#
# ## 用法
#
#   scripts/push-release-bundle.sh out/legion-update-0.6.0.tar.gz
#   scripts/push-release-bundle.sh --self-test
#
# 环境变量：
#   DGC_BASE_URL               必填，如 https://digitego.cn（不带 /v1）
#   DGC_RELEASE_UPLOAD_TOKEN   必填
#   ALLOW_OVERWRITE=1          可选，对已存在版本强制覆盖（带 X-Allow-Overwrite: 1）
#
# 退出码：0 = 成功（含 idempotent）；1 = 任何失败
# ============================================================================

set -uo pipefail

SELF_TEST=0
BUNDLE=""
CURL=${CURL:-curl}

while [ $# -gt 0 ]; do
  case "$1" in
    --self-test) SELF_TEST=1; shift ;;
    -h|--help)   sed -n '2,58p' "$0" | sed 's/^# \?//'; exit 0 ;;
    -*)          echo "❌ 未知参数：$1（试试 --help）" >&2; exit 1 ;;
    *)           BUNDLE=$1; shift ;;
  esac
done

die() { echo "❌ $*" >&2; exit 1; }

# ── 从 JSON 里取一个字符串字段（不依赖 jq —— runner 上不一定有）─────────────
# 抽不到返回空串。**空串和「字段值是空」长得一样** ⇒ 调用方必须自己决定
# 空串算不算错，这里不替它猜。
json_str() {
  local key=$1 file=$2
  [ -f "$file" ] || { echo ""; return; }
  python3 - "$key" "$file" <<'PY' 2>/dev/null || echo ""
import json, sys
key, path = sys.argv[1], sys.argv[2]
try:
    doc = json.load(open(path, encoding="utf-8"))
except Exception:
    print("")
    sys.exit(0)
v = doc.get(key)
print(v if isinstance(v, str) else ("" if v is None else str(v)))
PY
}

# ── 解析要推的包 ──────────────────────────────────────────────────────────
# 传文件就用它；传目录就在里面找**唯一**的 `legion-update-*.tar.gz`。
#
# 为什么不在 yaml 里写 glob：`out/legion-update-*.tar.gz` 万一匹配到两个
# （旧版本包没清），`--data-binary @a @b` 的语义就得看 curl 心情了。
# 这里显式拦。
#
# ⚠️ 不用 `die`：它在 `$( )` 里会被子 shell 吃掉（或者更糟 —— 把父进程带出去）。
#    找不到/有歧义就输出**空串**，由调用方判。原因照样打 stderr。
resolve_bundle() {
  local p=$1 f
  if [ ! -d "$p" ]; then
    printf '%s' "$p"
    return 0
  fi
  local found=()
  for f in "$p"/legion-update-*.tar.gz; do
    [ -e "$f" ] || continue
    found+=("$f")
  done
  if [ ${#found[@]} -eq 0 ]; then
    echo "❌ $p 里没有 legion-update-*.tar.gz —— 汇总那步没产出压缩包" >&2
    return 0
  fi
  if [ ${#found[@]} -gt 1 ]; then
    echo "❌ $p 里有多个更新包，不知道该推哪个：" >&2
    printf '   %s\n' "${found[@]}" >&2
    return 0
  fi
  printf '%s' "${found[0]}"
}

# ── 主体：把包推上去 ──────────────────────────────────────────────────────
# 所有对外可见的输出都走这里；token 从不进 printf。
push_bundle() {
  local bundle; bundle=$(resolve_bundle "$1")

  # 判据④：凭据 / 包缺失时一个请求都不发
  [ -n "${DGC_BASE_URL:-}" ] || die "DGC_BASE_URL 是空的 —— 不知道往哪推"
  [ -n "${DGC_RELEASE_UPLOAD_TOKEN:-}" ] || die "DGC_RELEASE_UPLOAD_TOKEN 是空的 —— 推不了（secret 没配？）"
  [ -n "$bundle" ] || die "没找到要推的更新包（原因见上）"
  [ -f "$bundle" ] || die "找不到更新包：$bundle"

  # ⚠️ 路径**精确**是 /v1/release/upload。多一个尾斜杠就落到 nginx 的
  #    8m 那条 location → 413，而 413 的正文是 nginx 的 HTML 页，看不出原因。
  local base=${DGC_BASE_URL%/}
  case "$base" in
    */v1) die "DGC_BASE_URL 不该带 /v1（当前：$DGC_BASE_URL）—— 本脚本自己拼 /v1/release/upload" ;;
  esac
  local url="$base/v1/release/upload"

  local size
  size=$(wc -c < "$bundle" | tr -d ' ')
  echo "推送：$(basename "$bundle")  ${size} 字节"
  echo "端点：$url"

  local hdr=(-H "Authorization: Bearer $DGC_RELEASE_UPLOAD_TOKEN"
             -H "Content-Type: application/octet-stream")
  if [ "${ALLOW_OVERWRITE:-0}" = "1" ]; then
    hdr+=(-H "X-Allow-Overwrite: 1")
    echo "覆盖：是（X-Allow-Overwrite: 1）"
  fi

  local body rc code
  body=$(mktemp)
  # shellcheck disable=SC2064
  trap "rm -f '$body'" RETURN

  set +e
  code=$("$CURL" -sS -o "$body" -w '%{http_code}' \
           -X POST "$url" "${hdr[@]}" \
           --data-binary "@$bundle" 2>/dev/null)
  rc=$?
  set -e

  # 判据①：拿不到状态码 = 连接层失败
  if [ $rc -ne 0 ] || [ -z "$code" ] || [ "$code" = "000" ]; then
    echo "❌ 请求没发出去（curl exit=$rc）" >&2
    echo "   查：DNS / TLS / 网络可达性。这一步没拿到任何 HTTP 状态码。" >&2
    return 1
  fi

  echo "HTTP $code"

  case "$code" in
    2*)
      local ver idem
      ver=$(json_str version "$body")
      idem=$(json_str idempotent "$body")
      [ -n "$ver" ] && echo "✅ 已推送 version=$ver"
      [ -z "$ver" ] && echo "✅ 已推送（响应里没写 version —— 不替它猜版本号）"
      # 判据①的补充：idempotent 不是错误，但要说清楚「一个字节都没写」
      if [ "$idem" = "True" ] || [ "$idem" = "true" ]; then
        echo "ℹ️  服务端回 idempotent=true：这个版本已经存在，**一个字节都没写**。"
        echo "   这不是失败，别重试（重试还是同一结果）。"
      fi
      return 0
      ;;

    409)
      local err
      err=$(json_str error "$body")
      echo "❌ 409 版本冲突${err:+（$err）}" >&2
      if [ "$err" = "version_not_newer" ]; then
        echo "   线上已经是这个版本或更新。同版本但字节不同也会走到这里。" >&2
        echo "   回退 / 强制重发要显式带：ALLOW_OVERWRITE=1" >&2
      fi
      _dump_upload_id "$body"
      return 1
      ;;

    413)
      echo "❌ 413 请求体被拒 —— **没到应用层**，是 nginx 挡下的" >&2
      echo "   最常见原因：路径写错了（尾斜杠会落到 8m 那条 location）。" >&2
      echo "   正确路径：/v1/release/upload（精确，无尾斜杠）" >&2
      echo "   包 ${size} 字节，超过 nginx 对这条路径配的上限。" >&2
      _dump_upload_id "$body"
      return 1
      ;;

    401|403)
      echo "❌ $code 认证失败" >&2
      echo "   查：secret DGC_RELEASE_UPLOAD_TOKEN 是否与服务器 .env 里的一致、是否已吊销。" >&2
      _dump_upload_id "$body"
      return 1
      ;;

    *)
      echo "❌ HTTP $code" >&2
      # 响应体可能很长（含堆栈），只截前 400 字节 —— 但要说明截了
      if [ -s "$body" ]; then
        echo "   响应体（最多 400 字节）：" >&2
        head -c 400 "$body" >&2; echo "" >&2
        local tlen
        tlen=$(wc -c < "$body" | tr -d ' ')
        [ "$tlen" -gt 400 ] && echo "   …（共 $tlen 字节，已截断）" >&2
      fi
      _dump_upload_id "$body"
      return 1
      ;;
  esac
}

# 判据②：4xx 的 upload_id 是去服务器日志 grep 审计的唯一钥匙。
# 抽不到就**明说抽不到**，不假装没有（那会让人以为「服务器没记」）。
_dump_upload_id() {
  local body=$1 id
  id=$(json_str upload_id "$body")
  if [ -n "$id" ]; then
    echo "   upload_id = $id   ← 拿这个去 /var/log/dgc.log grep 审计" >&2
  else
    echo "   （响应里没有 upload_id —— 可能是 nginx 挡的，没到应用层）" >&2
  fi
}

# ── self-test ─────────────────────────────────────────────────────────────
# 测的是**状态码 → 结论**这层判断，不是 curl 本身（那是 curl 的责任）。
# 跟 #1316 把 verify_sig 换成桩是同一个道理：外部依赖换桩，逻辑照测。
self_test() {
  local pass=0 fail=0
  local tmp; tmp=$(mktemp -d)
  local bundle="$tmp/legion-update-0.6.0.tar.gz"
  printf 'fake-bundle-bytes' > "$bundle"

  # 桩：按预设返回 http_code，并把收到的参数记下来
  #
  # ⚠️⚠️ 这里有一个曾经真实踩过的**假绿**，别改回去：
  #   最初只用一个 `MOCK_ARGV`，靠「行数变没变」判「有没有发请求」——
  #    但参数是**覆盖写**（`>`），参数个数恒定 ⇒ 行数永远不变 ⇒
  #    每条「应该不发请求」的用例都恒为真。把实现改坏了照样全绿。
  #    （变异验证抓到的。）
  #    现在拆成两个文件：CALLS **追加**（计数），ARGV **覆盖**（只留最后一次的参数）。
  MOCK_CODE=""; MOCK_BODY=""; MOCK_RC=0
  MOCK_ARGV="$tmp/argv.txt"; MOCK_CALLS="$tmp/calls.txt"
  : > "$MOCK_ARGV"; : > "$MOCK_CALLS"
  mock_curl() {
    echo . >> "$MOCK_CALLS"
    printf '%s\n' "$@" > "$MOCK_ARGV"
    # -o 后面那个文件要写上 body，否则「响应体解析」整条路径测不到
    local i=1 out=""
    while [ $i -le $# ]; do
      if [ "${!i}" = "-o" ]; then i=$((i+1)); out=${!i}; fi
      i=$((i+1))
    done
    [ -n "$out" ] && printf '%s' "$MOCK_BODY" > "$out"
    [ "$MOCK_RC" -ne 0 ] && return "$MOCK_RC"
    printf '%s' "$MOCK_CODE"
    return 0
  }
  CURL=mock_curl

  # 每条用例：期望退出码 + 输出里必须/必须不出现的串
  run_case() {
    local name=$1 want_rc=$2
    shift 2
    local out rc
    out=$( push_bundle "$bundle" 2>&1 ); rc=$?
    local ok=1 why=""
    if [ "$rc" -ne "$want_rc" ]; then ok=0; why="退出码 $rc ≠ 期望 $want_rc"; fi
    while [ $# -gt 0 ]; do
      case "$1" in
        has)    printf '%s' "$out" | grep -qF -- "$2" || { ok=0; why="${why} 缺「$2」"; }; shift 2 ;;
        hasnt)  printf '%s' "$out" | grep -qF -- "$2" && { ok=0; why="${why} 不该有「$2」"; }; shift 2 ;;
        *) echo "self-test 内部错误：$1" >&2; exit 1 ;;
      esac
    done
    if [ $ok -eq 1 ]; then
      printf '✅ %s\n' "$name"; pass=$((pass+1))
    else
      printf '❌ %s —— %s\n' "$name" "$why"; fail=$((fail+1))
    fi
  }

  export DGC_BASE_URL="https://dgc.example"
  export DGC_RELEASE_UPLOAD_TOKEN="tok_SELFTEST_only_not_a_real_secret"
  unset ALLOW_OVERWRITE

  # ① 正常 200
  MOCK_CODE=200; MOCK_BODY='{"version":"0.6.0","files":["latest.json"]}'
  run_case "200 ⇒ 成功" 0 has "version=0.6.0"

  # ② 重跑同一 tag —— 不是错，但必须说清「一个字节都没写」
  MOCK_CODE=200; MOCK_BODY='{"version":"0.6.0","idempotent":true}'
  run_case "200 + idempotent ⇒ 仍成功且明说没写" 0 has "一个字节都没写"

  # ③ 版本不新 —— 要给出「怎么修」
  MOCK_CODE=409; MOCK_BODY='{"error":"version_not_newer","upload_id":"u_abc123"}'
  run_case "409 version_not_newer ⇒ 红 + 提示 ALLOW_OVERWRITE" 1 \
    has "version_not_newer" has "ALLOW_OVERWRITE=1" has "upload_id = u_abc123"

  # ④ 413 —— 说清是 nginx 挡的、不是应用层
  MOCK_CODE=413; MOCK_BODY='<html>413 Request Entity Too Large</html>'
  # ⚠️ 判据必须指向**只可能出现在这一行**的串。最初写的是
  #    `has "nginx"` + `has "没到应用层"` —— 而 `_dump_upload_id` 的兜底
  #    文案里也含这两串 ⇒ 把 L177 改坏照样绿（变异验证抓到的假绿）。
  run_case "413 ⇒ 红 + 指明 nginx/尾斜杠" 1 has "请求体被拒" has "是 nginx 挡下的"

  # ⑤ 401
  MOCK_CODE=401; MOCK_BODY='{"error":"unauthorized","upload_id":"u_x"}'
  run_case "401 ⇒ 红 + 指向 token 配置" 1 has "认证失败" has "DGC_RELEASE_UPLOAD_TOKEN"

  # ⑥ 500
  MOCK_CODE=500; MOCK_BODY='{"error":"boom","upload_id":"u_500"}'
  run_case "500 ⇒ 红" 1 has "HTTP 500" has "upload_id = u_500"

  # ⑦ 连接层失败（curl 拿不到状态码）
  MOCK_CODE=""; MOCK_BODY=""; MOCK_RC=7
  run_case "连接失败 ⇒ 红且说清没拿到状态码" 1 has "没拿到任何 HTTP 状态码"

  MOCK_RC=0

  # ⑧ 判据②：upload_id 抽不到时要明说，不能假装成功也不能沉默
  MOCK_CODE=409; MOCK_BODY='{"error":"version_not_newer"}'
  run_case "4xx 无 upload_id ⇒ 明说抽不到" 1 has "没有 upload_id"

  # ⑨ header 必须真的拼对（桩测不出 curl，但能测我们传了什么）
  MOCK_CODE=200; MOCK_BODY='{"version":"0.6.0"}'
  push_bundle "$bundle" >/dev/null 2>&1
  local argvtxt; argvtxt=$(cat "$MOCK_ARGV" 2>/dev/null || echo "")
  local h_ok=1 h_why=""
  printf '%s' "$argvtxt" | grep -qF 'Bearer tok_SELFTEST_only_not_a_real_secret' || { h_ok=0; h_why="$h_why 缺 Bearer"; }
  printf '%s' "$argvtxt" | grep -qF 'Content-Type: application/octet-stream' || { h_ok=0; h_why="$h_why 缺 octet-stream"; }
  printf '%s' "$argvtxt" | grep -qF -- '--data-binary' || { h_ok=0; h_why="$h_why 缺 --data-binary"; }
  printf '%s' "$argvtxt" | grep -qF '/v1/release/upload' || { h_ok=0; h_why="$h_why 缺正确路径"; }
  if [ $h_ok -eq 1 ]; then printf '✅ header/路径拼装正确\n'; pass=$((pass+1))
  else printf '❌ header/路径拼装 ——%s\n' "$h_why"; fail=$((fail+1)); fi

  # ⑩ 判据③：token 绝不能出现在输出里
  local allout
  allout=$(push_bundle "$bundle" 2>&1; true)
  if printf '%s' "$allout" | grep -qF 'tok_SELFTEST_only_not_a_real_secret'; then
    printf '❌ token 泄露到输出里\n'; fail=$((fail+1))
  else
    printf '✅ token 不出现在任何输出里\n'; pass=$((pass+1))
  fi

  # ⑪ ALLOW_OVERWRITE=1 ⇒ 真的带上了那个头
  MOCK_CODE=200; MOCK_BODY='{"version":"0.6.0"}'
  ALLOW_OVERWRITE=1 push_bundle "$bundle" >/dev/null 2>&1
  if grep -qF 'X-Allow-Overwrite: 1' "$MOCK_ARGV" 2>/dev/null; then
    printf '✅ ALLOW_OVERWRITE=1 ⇒ 带上 X-Allow-Overwrite\n'; pass=$((pass+1))
  else
    printf '❌ ALLOW_OVERWRITE=1 没生效\n'; fail=$((fail+1))
  fi

  # ⑫⑬⑭ 共用：跑一次「应当被拦下」的调用，断言**没发请求**。
  # ⚠️⚠️ 这里踩过坑，别简化回去：
  #   写 `out=$( "$@" 2>&1 )` 时，`die` 里的 `exit` 会把**整个 self-test
  #   进程**带走 —— 表现是「前 11 条绿了然后没下文」，看起来像通过，
  #   实际上后面三条**一条都没跑**。最阴的是那个输出「看起来完整」。
  #   现在用裸子 shell `( ... )` + 临时文件，exit 停在子 shell 内。
  #   ⭐ 改这段之后必须先跑一次 --self-test，确认它打到了最后的
  #      「N/N 条按预期」——打不到就是又被带走了。
  guard_case() {
    local name=$1; shift
    local before after tf
    before=$(wc -l < "$MOCK_CALLS" 2>/dev/null || echo 0)
    tf=$(mktemp)
    ( "$@" ) > "$tf" 2>&1 || true
    after=$(wc -l < "$MOCK_CALLS" 2>/dev/null || echo 0)
    rm -f "$tf"
    if [ "$before" = "$after" ]; then
      printf '✅ %s\n' "$name"; pass=$((pass+1))
    else
      printf '❌ %s —— 仍然发了请求\n' "$name"; fail=$((fail+1))
    fi
  }

  # ⑫ 判据④：凭据缺失时一个请求都不发
  env_less_token()   { local DGC_RELEASE_UPLOAD_TOKEN=""; push_bundle "$bundle"; }
  guard_case "缺 token ⇒ 拒绝且不发请求" \
    env_less_token

  # ⑬ 包不存在 ⇒ 不发请求
  env_missing_bundle() { push_bundle "$tmp/nope.tar.gz"; }
  guard_case "包不存在 ⇒ 拒绝且不发请求" \
    env_missing_bundle

  # ⑭ DGC_BASE_URL 带 /v1 ⇒ 早失败（否则拼出 /v1/v1/... 得 404，方向跑偏）
  env_bad_base()     { local DGC_BASE_URL="https://dgc.example/v1"; push_bundle "$bundle"; }
  guard_case "BASE_URL 带 /v1 ⇒ 拒绝且不发请求" \
    env_bad_base

  # ⑮ 传目录 ⇒ 自动找到里面唯一的 `legion-update-*.tar.gz`
  #    （release.yaml 里就是传 `out`，不在 yaml 写 glob）
  local d1; d1="$tmp/one"; mkdir -p "$d1"
  printf 'b1' > "$d1/legion-update-0.7.0.tar.gz"
  MOCK_CODE=200; MOCK_BODY='{"version":"0.7.0"}'
  # ⚠️ 必须包进子 shell：实现坏掉时 resolve_bundle 会交空 → `die` →
  #    裸调用会把**整个 self-test** 带走。变异验证抓到的。
  #    （别用 `echo $?` 取码 —— 那拿到的是上一条 echo 的，永远 0。）
  local rc15
  ( push_bundle "$d1" ) >/dev/null 2>&1
  rc15=$?
  if [ "$rc15" = "0" ] && grep -qF 'legion-update-0.7.0.tar.gz' "$MOCK_ARGV" 2>/dev/null; then
    printf '✅ 传目录 ⇒ 自动找到唯一包\n'; pass=$((pass+1))
  else
    printf '❌ 传目录没找到包（rc=%s）\n' "$rc15"; fail=$((fail+1))
  fi

  # ⑯ 目录里有多个包 ⇒ 拦（不猜、不传第一个）
  local d2; d2="$tmp/two"; mkdir -p "$d2"
  printf 'a' > "$d2/legion-update-0.6.0.tar.gz"
  printf 'b' > "$d2/legion-update-0.7.0.tar.gz"
  env_two()  { push_bundle "$d2"; }
  guard_case "目录里有多个包 ⇒ 拒绝且不发请求" \
    env_two

  # ⑰ 目录里一个包都没有 ⇒ 拦
  local d3; d3="$tmp/none"; mkdir -p "$d3"
  env_none() { push_bundle "$d3"; }
  guard_case "目录里没有包 ⇒ 拒绝且不发请求" \
    env_none

  rm -rf "$tmp"
  echo ""

  # ⚠️⚠️ 收尾自检 —— 这一段是这个 self-test 里最要紧的几行。
  #    任何一条用例把进程带走时，前面的输出会「看起来全绿」，
  #    而后面几条根本没跑。那是最坏的假绿（绿得理直气壮）。
  #    断言总条数，把「没跑完」变成一个看得见的红。
  #    加/删用例时**必须同步改这个数**。
  local want=17 total=$((pass+fail))
  if [ "$total" -ne "$want" ]; then
    printf '❌ 只跑了 %d 条（应有 %d）—— 多半是某条用例里 die 的 exit 把进程带走了\n' \
      "$total" "$want"
    fail=$((fail+1))
  fi

  echo "$pass/$((pass+fail)) 条按预期"
  [ $fail -eq 0 ] || return 1
  return 0
}

if [ $SELF_TEST -eq 1 ]; then
  echo "push-release-bundle.sh self-test（判据正负样本）"
  echo ""
  self_test
  exit $?
fi

[ -n "$BUNDLE" ] || die "要传一个更新包路径（或 --self-test）"
push_bundle "$BUNDLE"
