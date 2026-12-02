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

# ── 从 JSON 里取一个字段（不依赖 jq —— runner 上不一定有）─────────────────
# 支持点路径：`detail.error` / `detail.upload_id`。
#
# ⚠️ 为什么要支持嵌套 —— 核 dgc PR #43 的代码才发现的：
#    4xx 的体是 FastAPI 的 HTTPException，形状是
#        {"detail": {"error": "<code>", "message": "…", "upload_id": "…"}}
#    **包在 detail 里**。最初只从顶层取，拿到的永远是空 ——
#    发版那天 409 会退化成「不知道什么错」，upload_id 也拿不到，
#    而这两个恰是排查的唯一钥匙。
#
# 抽不到返回空串。**空串和「字段值是空」长得一样** ⇒ 调用方必须自己
# 决定空串算不算错，这里不替它猜。
json_str() {
  local path=$1 file=$2
  [ -f "$file" ] || { echo ""; return; }
  python3 - "$path" "$file" <<'PY' 2>/dev/null || echo ""
import json, sys
path, f = sys.argv[1], sys.argv[2]
try:
    cur = json.load(open(f, encoding="utf-8"))
except Exception:
    print("")
    sys.exit(0)
for part in path.split("."):
    if not isinstance(cur, dict):
        print("")
        sys.exit(0)
    cur = cur.get(part)
print(cur if isinstance(cur, str) else ("" if cur is None else str(cur)))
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
      local ver idem uid
      ver=$(json_str version "$body")
      idem=$(json_str idempotent "$body")
      uid=$(json_str upload_id "$body")
      if [ -n "$ver" ]; then echo "✅ 已推送 version=$ver"
      else echo "✅ 已推送（响应里没写 version —— 不替它猜版本号）"; fi
      [ -n "$uid" ] && echo "   upload_id = $uid"
      # 服务端 schema: idempotent=true 表示「线上已经是这一份，一个字节都没写」
      if [ "$idem" = "True" ] || [ "$idem" = "true" ]; then
        echo "ℹ️  服务端回 idempotent=true：这个版本已经存在，**一个字节都没写**。"
        echo "   这不是失败，别重试（重试还是同一结果）。"
      fi
      return 0
      ;;

    401)
      echo "❌ 401 —— token 不对（bad_token）" >&2
      echo "   查：Gitea secret DGC_RELEASE_UPLOAD_TOKEN 与服务器 .env 的" >&2
      echo "       DGC_RELEASE_UPLOAD_TOKEN 是否一致、是否刚换过。" >&2
      echo "   ⚠️ 「服务器没配」不是这条（那是 503 not_configured），" >&2
      echo "      一个是「配了但不对」，一个是「根本没配」—— 排查方向不同。" >&2
      _dump_detail "$body"
      return 1
      ;;

    503)
      echo "❌ 503 —— 服务端没配 token（not_configured）" >&2
      echo "   服务器 .env 里 DGC_RELEASE_UPLOAD_TOKEN 是空的，端点处于关闭状态。" >&2
      echo "   这不是 legion 侧能修的 —— 得让 ten 把服务器 .env 配上并重启。" >&2
      _dump_detail "$body"
      return 1
      ;;

    409)
      local e409
      e409=$(json_str detail.error "$body")
      echo "❌ 409 —— 版本冲突（${e409:-code 未取到}）" >&2
      case "$e409" in
        version_not_newer)
          echo "   新版本不高于线上。抬版本号；回退/重发要显式带 ALLOW_OVERWRITE=1" >&2 ;;
        version_exists)
          echo "   线上已有同版本但字节不同。要覆盖得显式带 ALLOW_OVERWRITE=1" >&2 ;;
        busy)
          echo "   另一个上传正在进行。**等一会重试就行**，不是包的问题。" >&2 ;;
        *)
          echo "   服务端回了一个 409，但 code 没取到 —— 看下面的响应体/upload_id。" >&2 ;;
      esac
      _dump_detail "$body"
      return 1
      ;;

    413)
      # ⚠️ 413 有**两个来源**，排查方向完全不同：
      #   ① nginx 挡的（HTML 响应，没 JSON）—— 路径错 / nginx 没改
      #   ② 应用层挡的（JSON detail，code=too_large）—— release_upload_max_bytes
      local e413
      e413=$(json_str detail.error "$body")
      if [ "$e413" = "too_large" ]; then
        echo "❌ 413 —— **应用层**拒的（too_large）：包 ${size} 字节超过" >&2
        echo "   release_upload_max_bytes。这是服务器配置，不是路径问题。" >&2
        echo "   ⚠️ 跟 nginx 那个 413 是两回事 —— 这个说明请求**已经过 nginx 了**。" >&2
      else
        echo "❌ 413 —— **没到应用层**，是 nginx 挡下的（响应体不是 JSON）" >&2
        echo "   最常见原因：路径写错了（尾斜杠会落到 8m 那条 location）。" >&2
        echo "   正确路径：/v1/release/upload（精确，无尾斜杠）" >&2
        echo "   包 ${size} 字节，超过 nginx 对这条路径配的上限。" >&2
      fi
      _dump_detail "$body"
      return 1
      ;;

    507)
      echo "❌ 507 —— 服务器磁盘放不下（no_space）" >&2
      echo "   这是 tenant 侧运维。把 upload_id 给 ten，他能看剩多少。" >&2
      _dump_detail "$body"
      return 1
      ;;

    429)
      # ⚠️ 这条最容易被人**改错方向**：看到限流就在 CI 里加「失败重试 3 次」的循环。
      #    配额是**按 IP 计数、只计认证通过的请求**，而 Gitea runner 跟人共用同一条
      #    出口 IP —— 重试是把同一个窗口里剩下的次数烧光，越重试越红。
      #    具体次数是服务端配置（不是这里的常量），变了以 dgc 为准。
      echo "❌ 429 —— 被限流了（每小时按 IP 计次，配额是服务端配的）" >&2
      echo "   ⚠️ **别重试**，也别在 CI 里加「失败重试 N 次」的循环 ——" >&2
      echo "      这个配额是「你 + ten + CI runner 三方共用同一条出口 IP」，" >&2
      echo "      重试只会把窗口里剩下那几次一起烧掉，结果还是 429。" >&2
      echo "   等窗口滚过去再发；要马上发就找 ten 看限流表里这条 IP 的 count。" >&2
      _dump_detail "$body"
      return 1
      ;;

    500)
      # 500 里有一条**必须单独说**：post_commit_check_failed = 文件已经落盘了，
      # 但回读出来的跟发上来的不一致。这跟「普通 500 炸了」不是一回事 ——
      # 盘上可能已经是半份新状态，重试有把脏状态再写一遍的风险。
      local e500
      e500=$(json_str detail.error "$body")
      if [ "$e500" = "post_commit_check_failed" ]; then
        echo "❌ 500 post_commit_check_failed —— **文件已经落盘了，但回读不符**" >&2
        echo "   这是全线里最严重的一条：不是「没写成」，是「写完之后对不上」——" >&2
        echo "   /download/ 里可能已经是半份新状态，**别重试**。" >&2
        echo "   把下面的 upload_id 直接发 ten（他能去 /var/log/dgc.log 和盘上对）。" >&2
        _dump_detail "$body"
        return 1
      fi
      echo "❌ HTTP 500 —— 服务端异常（不是包的问题，也不是网络）" >&2
      echo "   把 upload_id 给 ten；重试前先问一句，别盲目重跑。" >&2
      _dump_detail "$body"
      return 1
      ;;

    400|422)
      local e4
      e4=$(json_str detail.error "$body")
      echo "❌ $code —— 包不合法（${e4:-code 未取到}）" >&2
      echo "   ⚠️ 这类是**打出来的包不对**，不是网络问题 —— 查 assemble 那一步。" >&2
      echo "      常见：not_a_tarball / missing_latest / missing_sums /" >&2
      echo "            sums_mismatch / checksum_mismatch / url_not_in_bundle" >&2
      _dump_detail "$body"
      return 1
      ;;

    *)
      echo "❌ HTTP $code" >&2
      local emsg
      emsg=$(json_str detail.message "$body")
      [ -n "$emsg" ] && echo "   message: $emsg" >&2
      # 响应体可能很长（含堆栈），只截前 400 字节 —— 但要说明截了
      if [ -s "$body" ]; then
        echo "   响应体（最多 400 字节）：" >&2
        head -c 400 "$body" >&2; echo "" >&2
        local tlen
        tlen=$(wc -c < "$body" | tr -d ' ')
        [ "$tlen" -gt 400 ] && echo "   …（共 $tlen 字节，已截断）" >&2
      fi
      _dump_detail "$body"
      return 1
      ;;
  esac
}

# 4xx 的体是 FastAPI 的 HTTPException：
#   {"detail": {"error": "<code>", "message": "…", "upload_id": "…"}}
# 把 code / message / upload_id 三样都打出来。
#
# ⚠️ 抽不到时**明说抽不到**，不假装没有 —— 那会让人以为「服务器没记审计」。
_dump_detail() {
  local body=$1 id code msg
  id=$(json_str detail.upload_id "$body")
  # 2xx 的 upload_id 在**顶层**（ReleaseUploadResponse），4xx 在 detail 里
  [ -z "$id" ] && id=$(json_str upload_id "$body")
  code=$(json_str detail.error "$body")
  msg=$(json_str detail.message "$body")
  [ -n "$msg" ] && echo "   message: $msg" >&2
  if [ -n "$id" ]; then
    echo "   upload_id = $id   ← 拿这个去 /var/log/dgc.log grep 审计" >&2
  else
    echo "   （响应里没有 upload_id —— 可能是 nginx 挡的，没到应用层）" >&2
  fi
  [ -n "$code" ] && echo "   code = $code" >&2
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

  # ⚠️ mock 体必须用**真 schema**（核 dgc PR #43 的 schemas/release.py +
  #   api/v1/release.py 得到），不能用手搓的孪生体 —— 那只能证明
  #   「我的解析跟我的想象一致」。
  #     2xx → ReleaseUploadResponse（字段在顶层）
  #     4xx → {"detail": {"error":…, "message":…, "upload_id":…}}

  # ① 正常 200（真 schema 全字段）
  MOCK_CODE=200
  MOCK_BODY='{"upload_id":"abc123def456","version":"0.6.0","previous_version":"0.5.9","idempotent":false,"changed":["latest.json"],"files":[{"name":"latest.json","bytes":1820,"sha256":"aa"}],"bytes_received":80,"bytes_unpacked":90,"disk_free_bytes":100,"duration_ms":12}'
  run_case "200 ⇒ 成功（顶层 version + upload_id）" 0 \
    has "version=0.6.0" has "upload_id = abc123def456"

  # ② 重跑同一 tag —— 不是错，但必须说清「一个字节都没写」
  MOCK_CODE=200
  MOCK_BODY='{"upload_id":"u_idem","version":"0.6.0","idempotent":true}'
  run_case "200 + idempotent ⇒ 仍成功且明说没写" 0 has "一个字节都没写"

  # ③ 409 version_not_newer —— 真 schema 是 detail 包裹
  MOCK_CODE=409
  MOCK_BODY='{"detail":{"error":"version_not_newer","message":"新版本 0.6.0 不高于线上 0.6.0","upload_id":"u_abc123"}}'
  run_case "409 version_not_newer ⇒ 红 + 提示 ALLOW_OVERWRITE" 1 \
    has "version_not_newer" has "ALLOW_OVERWRITE=1" has "upload_id = u_abc123"

  # ④ 409 version_exists —— **同版本但字节不同**。这条以前没处理，
  #    而它恰恰是最需要提示 Allow-Overwrite 的那个。
  MOCK_CODE=409
  MOCK_BODY='{"detail":{"error":"version_exists","message":"线上已有同版本且字节不同","upload_id":"u_ve"}}'
  run_case "409 version_exists ⇒ 红 + 提示覆盖" 1 has "version_exists" has "ALLOW_OVERWRITE=1"

  # ⑤ 409 busy —— 并发上传，**不是包的问题**，要说清「重试就行」
  MOCK_CODE=409
  MOCK_BODY='{"detail":{"error":"busy","message":"另一个上传正在进行","upload_id":"u_busy"}}'
  run_case "409 busy ⇒ 红 + 说清重试即可" 1 has "重试就行" has "不是包的问题"

  # ⑥ 413 来自 **nginx**（HTML，没 JSON）—— 路径错 / nginx 没改
  # ⚠️ 判据必须指向**只可能出现在这一行**的串。最初写的是 `has "nginx"` +
  #    `has "没到应用层"` —— 而 `_dump_detail` 的兜底文案里也含这两串 ⇒
  #    把关键行改坏照样绿（变异验证抓到的假绿）。
  MOCK_CODE=413; MOCK_BODY='<html>413 Request Entity Too Large</html>'
  run_case "413 nginx ⇒ 红 + 指明路径/尾斜杠" 1 \
    has "是 nginx 挡下的" has "无尾斜杠" hasnt "应用层**拒的"

  # ⑦ 413 来自 **应用层**（JSON detail code=too_large）—— 跟 nginx 那个是两回事
  MOCK_CODE=413
  MOCK_BODY='{"detail":{"error":"too_large","message":"Content-Length 90000000 超过上限","upload_id":"u_big"}}'
  run_case "413 应用层 too_large ⇒ 红 + 指明不是路径问题" 1 \
    has "应用层" has "已经过 nginx"

  # ⑧ 401 bad_token
  MOCK_CODE=401
  MOCK_BODY='{"detail":{"error":"bad_token","message":"token 不对","upload_id":"u_x"}}'
  run_case "401 ⇒ 红 + 指向 token 配置" 1 has "token 不对" has "DGC_RELEASE_UPLOAD_TOKEN"

  # ⑨ 503 not_configured —— **服务器没配**，跟 401「配了但不对」完全两回事
  MOCK_CODE=503
  MOCK_BODY='{"detail":{"error":"not_configured","message":"端点未配置","upload_id":"u_nc"}}'
  run_case "503 not_configured ⇒ 红 + 指明得服务器侧配" 1 \
    has "服务端没配" has "得让 ten"

  # ⑩ 400 包不合法 —— 指向 assemble 那一步，不是网络
  MOCK_CODE=400
  MOCK_BODY='{"detail":{"error":"missing_sums","message":"压缩包里没有 SHA256SUMS.txt","upload_id":"u_ms"}}'
  run_case "400 missing_sums ⇒ 红 + 指向 assemble" 1 \
    has "missing_sums" has "assemble"

  # ⑪ 507 磁盘满
  MOCK_CODE=507
  MOCK_BODY='{"detail":{"error":"no_space","message":"磁盘剩余不足","upload_id":"u_ns"}}'
  run_case "507 no_space ⇒ 红 + 指向运维" 1 has "磁盘放不下" has "u_ns"

  # ⑫ 500（普通服务端异常）
  MOCK_CODE=500; MOCK_BODY='{"detail":{"error":"boom","message":"炸了","upload_id":"u_500"}}'
  run_case "500 ⇒ 红 + 带出 code/message" 1 has "HTTP 500" has "upload_id = u_500" has "code = boom"

  # ⑬ 429 限流 —— 判据是**别让人去加重试**。这条最容易被人「修」成反方向。
  #    所以钉的串是 429 分支独有的：只说「429」不够，兜底也会打 HTTP 429。
  MOCK_CODE=429
  MOCK_BODY='{"detail":{"error":"rate_limited","message":"too many uploads from this ip"}}'
  run_case "429 ⇒ 红 + 明说别重试、说清配额是共用的" 1 \
    has "**别重试**" has "共用同一条出口"

  # ⑭ 500 post_commit_check_failed —— 跟普通 500 分开判：
  #    「没写成」和「写完之后对不上」是两个排查方向，合并一条会让人重试成脏状态。
  MOCK_CODE=500
  MOCK_BODY='{"detail":{"error":"post_commit_check_failed","message":"回读 sha256 不符","upload_id":"u_pcc"}}'
  run_case "500 post_commit_check_failed ⇒ 红 + 别重试 + 直指发 ten" 1 \
    has "文件已经落盘了" has "**别重试**" has "u_pcc"

  # ⑦ 连接层失败（curl 拿不到状态码）
  MOCK_CODE=""; MOCK_BODY=""; MOCK_RC=7
  run_case "连接失败 ⇒ 红且说清没拿到状态码" 1 has "没拿到任何 HTTP 状态码"

  MOCK_RC=0

  # ⑧ 判据②：upload_id 抽不到时要明说，不能假装成功也不能沉默
  MOCK_CODE=409; MOCK_BODY='{"detail":{"error":"version_not_newer"}}'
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
  local want=25 total=$((pass+fail))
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
