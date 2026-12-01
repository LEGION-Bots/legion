#!/usr/bin/env bash
# ============================================================================
# PR 引用的表态闸门 —— **标题里挂了的 `#N`，正文里必须说清它怎么办**
#
# ## 它拦的是什么（2026-11-26 实测，不是推演）
#
# 近 150 个 PR 里，只有 **50 个**（34%）正文写了 `Closes #N`，剩下 96 个只写了
# 裸的 `#N`。后果不是「单子没关」这么轻：
#
# > **打版验收清单是残缺的。** 你手上没有一张「这个版本改了什么、要验哪几处」
# > 的表，只能靠回忆。看板和已合并的代码**结构性对不上**。
#
# 而「看到 PR 合了顺手去关单」已经证伪：2026-11-26 16:11 有 19 张单被批量刷新
# 过一次，到 17:00 一条都没动。**评论没有动作力。**
#
# ## 判据：只认「标题里的号」，不认正文里的号
#
# 这是本脚本最重要的一条设计决定，它是被数据逼出来的：
#
# | 候选规则 | 在 150 个历史 PR 上的红率 |
# |---|---|
# | 正文里**每个** `#N` 都要表态 | **106 / 150 = 70%** ❌ |
# | **标题里**的 `#N` 要表态 | **37 / 94 适用 = 39%** ✅ |
#
# 70% 那条是**必然被废掉**的闸门：正文里的 `#N` 大多数是**上下文引用**
# （「#866 那次测出来的经验」「参见 #817 的设计」），它们本来就不该要求表态。
# 一条 70% 红的闸门只有两个结局：被删掉，或被加个开关常开跳过 —— 都比没有更坏。
#
# 标题里的号性质完全不同：**它是 PR 作者自己声明的「我这个 PR 属于哪张单」。**
# 作者写了号 = 他认领了这张单 ⇒ 要求他对这张单表态，不多不少。
# 抽查过 37 条红样本，**没有一条是假红**（都真的既没 `Closes` 也没 `Refs`）。
#
# ## 表态的两种写法（不是程度差别）
#
# | 写法 | 含义 | Gitea 会做什么 |
# |---|---|---|
# | `Closes #N` / `Fixes #N` / `Resolves #N` | **断言**：这单做完了 | 合并时自动关单 |
# | `Refs #N` | **承诺**：这单没完，剩的写在正文里 | 什么都不做，单继续开着 |
#
# ⚠️ `Closes` 让 Gitea 自动关单，**它不检查你做没做完**。所以只做了一部分的 PR
#    写 `Closes` = 把「没做」记成「做完了」，而且没人会再回去翻（AGENTS.md
#    「关单」那节，反例 PR #875）。**少写一行比写错方向便宜得多。**
#
# ## ⚠️ 这个闸门**不检查**的五件事（别拿它的绿当别的证据）
#
# ① **不检查 `Closes` 是不是真做完了。** 那是人看的（PR 五段的「遗留」段）。
# ② **不检查 `Refs #N` 的剩余项有没有名字**（要求写清剩哪几步 + 去处）。
# ③ **标题没写号的 PR 完全不管**（150 个里 56 个）。这是已知边界：闸门唯一的锚
#    是「作者自己声明了归属」，他不声明，机器没有立场替他判。
#    ⇒ **查不到 ≠ 合规**，只能说「这条闸门在这个 PR 上没意见」。
# ④ **不管正文里其他裸引用。** 它们多是上下文引用（见上，这是 70% 那条的死因）。
# ⑤ **不检查标题是不是五段、正文写没写。** 那是另一条纪律。
#
# ## 三种输入的失败形态必须分开（不能都当「通过」）
#
# | 情况 | 输出 | 为什么 |
# |---|---|---|
# | 标题没号 | `⏭` + exit 0 | 真的没有可核的对象 |
# | 表达式没被求值 | `ERR_*` + exit 2 | 拿到的是字面量 `${{ ... }}` 或空 —— **闸门没看到 PR**，此时「通过」是假绿 |
# | 标题有号、正文没表态 | 列表 + 修法 + exit 1 | 真的违规 |
#
# ## 用法
#
#     scripts/check-pr-refs.sh --self-test                 # 正负样本自证
#     scripts/check-pr-refs.sh --title-file T --body-file B # 本地：核一对标题+正文
#     scripts/check-pr-refs.sh                             # CI：读 $PR_TITLE / $PR_BODY
#
# ⚠️ **脚本里没有任何网络调用**（不读 token、不连 Gitea）。「拿到 PR」和
#    「核 PR」是两件事：前者在 CI 里由 workflow 的表达式给，后者才是这里的逻辑。
#    混在一起就没法本地自证了。
# ============================================================================

set -eu

# ── 关键词 ──────────────────────────────────────────────────────────────────
# ⚠️ 只认 ASCII 逗号做列表分隔 —— 所以匹配前先把中文标点归一化（见 normalize）。
#    多字节字符放进 `[...]` 会随 locale 漂（C locale 按字节当类、UTF-8 按字符当类）
#    ⇒ **本地绿 CI 红**，是最难查的一类漂移。归一化用的是字面量替换，
#    两种 locale 下都成立。
CLOSE_RE='(clos(e|es|ed)|fix(es|ed)?|resolv(e|es|ed)|ref|refs|reference|references)[[:space:]]*:?[[:space:]]*#[0-9]+([[:space:]]+(and[[:space:]]+)?#[0-9]+|[[:space:]]*,[[:space:]]*#[0-9]+)*'

TMPD=$(mktemp -d)
trap 'rm -rf "$TMPD"' EXIT INT TERM

usage() {
    cat <<'USAGE'
用法:
  scripts/check-pr-refs.sh --self-test                          正负样本自证
  scripts/check-pr-refs.sh --title-file <T> --body-file <B>      核一对标题+正文
  scripts/check-pr-refs.sh                                      核 $PR_TITLE / ${PR_BODY}（CI 用）

退出码: 0 = 通过/跳过   1 = 标题里的号正文没表态   2 = 拿不到 PR（闸门没看到东西）
USAGE
}

# ── 正文清洗 ────────────────────────────────────────────────────────────────
# 顺序不能换：
#   ① 去围栏代码块 —— 里面的 `Closes #9` 不算表态（Gitea 也不认）
#   ② 去行内代码
#   ③ 去 HTML 注释
#   ④ 归一化标点 —— 中文逗号/顿号 → ASCII 逗号（见 CLOSE_RE 上面的说明）
#   ⑤ 去跨仓引用 —— `owner/repo#7` 是别的仓的单
normalize() {
    awk '
        /^[[:space:]]*(```|~~~)/ { in_fence = !in_fence; next }
        in_fence { next }
        { print }
    ' |
        sed -E 's/`[^`]*`//g' |
        sed -E 's/<!--[^>]*-->//g' |
        sed -E 's/，/,/g; s/、/,/g; s/＃/#/g' |
        sed -E 's|[[:alnum:]_.-]+/[[:alnum:]_.-]+#[0-9]+||g'
}

numbers() { grep -oE '#[0-9]+' | tr -d '#' | sort -u; }

# ── 核心 ────────────────────────────────────────────────────────────────────
# $1 = 标题   $2 = 正文
# 返回 0 = 通过/跳过   1 = 违规
check_pr() {
    title=$1
    body=$2

    targets=$(printf '%s\n' "$title" | numbers || true)

    if [ -z "$targets" ]; then
        echo "⏭  标题里没有 issue 号 —— 本闸门对这个 PR 没有意见"
        echo "   （已知边界：标题号是这个闸门唯一的锚。如果这个 PR 其实推进了某张单，"
        echo "     请把号写进标题并在正文用 Closes/Refs 表态。）"
        return 0
    fi

    clean=$(printf '%s' "$body" | normalize)
    covered=$(printf '%s\n' "$clean" | grep -oiE "$CLOSE_RE" | numbers || true)

    printf '%s\n' "$targets" > "$TMPD/targets"
    if [ -n "$covered" ]; then
        printf '%s\n' "$covered" > "$TMPD/covered"
        missing=$(grep -vxF -f "$TMPD/covered" "$TMPD/targets" || true)
    else
        missing=$targets
    fi

    if [ -z "$missing" ]; then
        echo "✅ 标题里的号正文都表态了：$(printf '%s\n' "$targets" | sed 's/^/#/' | paste -sd ' ' -)"
        return 0
    fi

    echo "❌ 标题里挂了号，正文里没说它怎么办："
    printf '%s\n' "$missing" | sed 's/^/     #/'
    echo
    if [ -n "$covered" ]; then
        echo "   （正文里能识别到的表态：$(printf '%s\n' "$covered" | sed 's/^/#/' | paste -sd ' ' -)）"
    else
        echo "   （正文里一个能识别的表态都没有）"
    fi
    echo
    cat <<'HINT'
在正文里二选一，别留裸的 `#N`：

  Refs #N      这单**没完**（单继续开着）—— 然后在正文写清**还剩哪几步 + 去处**
  Closes #N    这单**做完了**（Gitea 合并时自动关单）

⚠️ 默认写 Refs。只做了一部分的 PR 写 Closes 是把「没做」记成「做完了」——
   Gitea 不检查你做没做完，关掉的单也没人会回去翻。

多个连写：Closes #12, #34   /   Refs #12, Refs #34
HINT
    return 1
}

# ── 参数 ────────────────────────────────────────────────────────────────────
MODE=ci
TITLE_FILE=
BODY_FILE=

while [ $# -gt 0 ]; do
    case "$1" in
        --title-file)
            [ $# -ge 2 ] || { echo "❌ --title-file 后面要跟路径"; exit 2; }
            TITLE_FILE=$2
            MODE=file
            shift 2
            ;;
        --body-file)
            [ $# -ge 2 ] || { echo "❌ --body-file 后面要跟路径"; exit 2; }
            BODY_FILE=$2
            MODE=file
            shift 2
            ;;
        --self-test)
            MODE=self-test
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            echo "❌ 未知参数: $1"
            usage
            exit 2
            ;;
    esac
done

# ── 自证：正负样本必须都有 ──────────────────────────────────────────────────
# 判据：**只验「对的时候是绿的」的闸门，跟一个永远 exit 0 的空壳无法区分。**
# 所以负向样本必须真红，而且红的理由要是本条判据 —— 不是脚本自己语法坏。
if [ "$MODE" = self-test ]; then
    pass=0
    fail=0

    case_run() {
        name=$1
        expect=$2
        title=$3
        body=$4

        set +e
        out=$(check_pr "$title" "$body" 2>&1)
        rc=$?
        set -e

        if [ "$rc" = "$expect" ]; then
            echo "  ✅ ${name}（rc=${rc}，期望 ${expect}）"
            pass=$((pass + 1))
        else
            echo "  ❌ $name —— rc=${rc}，期望 $expect"
            printf '%s\n' "$out" | sed 's/^/       /'
            fail=$((fail + 1))
        fi
    }

    echo "── 正向：该通过的 ──"
    case_run '标题有号 + Closes' 0 'fix(mcp): #1005 超时' 'Closes #1005'
    case_run '标题有号 + Refs（最常用的写法）' 0 'frontend: 重画（#1023）' 'Refs #1023'
    case_run '标题有号 + 小写 closes' 0 'fix: #1' 'closes #1'
    case_run '标题带括号号 + Fixes' 0 'fix(show): 相对路径（#910）' 'Fixes #910'
    case_run '标题两个号，正文一起表态' 0 'fix(test): 补 #1015 三处漏判（#1038）' 'Closes #1015, #1038'
    case_run '标题中文顿号两个号' 0 'fix(test): 补 #1015、#1038' 'Closes #1015, #1038'
    case_run '标题没号 → 不管' 0 'feat(mail): 保留期' '顺手改了 #7 里说的那个'
    case_run '标题没号、正文空 → 不管' 0 'docs: 改错别字' ''
    case_run '标题没号、正文有裸露引用 → 不管（上下文引用）' 0 'chore: 清理' '#866 那次测出来的经验，参见 #817'
    case_run '标题号表态了，正文其他裸引用不管' 0 'fix(mcp): #1005' 'Refs #1005

另外 #1051 也相关'
    case_run '围栏代码块里的 Closes 不算表态' 0 'fix: #1' '```text
Closes #1
```

Refs #1'
    case_run '行内代码里的 Closes 不算表态' 0 'fix: #1' '`Closes #1` 只是描述

Refs #1'
    case_run '跨仓 owner/repo#9 不影响' 0 'fix: #1' 'Refs #1

上游 owner/repo#9 已修'
    case_run '标题号在正文里多处提到，只需表态一次' 0 'fix: #1005' 'Refs #1005

#1005 的第 3 步留给下一轮，#1005 还开着'

    echo "── 负向：该红的 ──"
    case_run '标题有号，正文只裸提（真实案例 PR #1043）' 1 'frontend: 重画（#1023）' '纸面那一层一行没动（#1023 第 2~5 步）'
    case_run '标题有号，正文完全没提（真实案例 PR #1014 / #982）' 1 'fix(mcp): #1005 超时' '改完了，测试全绿'
    case_run '标题两个号，只表态一个' 1 'fix(test): 补 #1015（#1038）' 'Closes #1015'
    case_run '标题号写错成别的号' 1 'fix: #1005' 'Closes #1004'
    case_run '标题有号，正文空' 1 'fix: #1005' ''
    case_run '标题有号，只有 Refs 但号不对' 1 'fix: #1005' 'Refs #1051, #1052'
    case_run '子串陷阱：标题 #10，正文 Closes #100' 1 'fix: #10' 'Closes #100'
    case_run '子串陷阱：标题 #100，正文 Closes #10' 1 'fix: #100' 'Closes #10'
    case_run '关键词后面没跟号' 1 'fix: #5' 'Closes 了这单'
    case_run '标题有号，正文写「已修复 #1005」这种中文叙述' 1 'fix: #1005' '已修复 #1005 的问题'

    # ⚠️ 上面那些只验 check_pr，验不到「入口」这一层（参数解析、文件读取、
    #    CI 表达式守卫）。入口自己坏掉时，check_pr 全绿而闸门整体不工作。
    echo "── 端到端：走完整入口 ──"
    e2e() {
        name=$1
        expect=$2
        t=$3
        b=$4
        printf '%s' "$t" > "$TMPD/t.txt"
        printf '%s' "$b" > "$TMPD/b.txt"
        set +e
        out=$("$0" --title-file "$TMPD/t.txt" --body-file "$TMPD/b.txt" 2>&1)
        rc=$?
        set -e
        if [ "$rc" = "$expect" ]; then
            echo "  ✅ ${name}（rc=${rc}，期望 ${expect}）"
            pass=$((pass + 1))
        else
            echo "  ❌ $name —— rc=${rc}，期望 $expect"
            printf '%s\n' "$out" | sed 's/^/       /'
            fail=$((fail + 1))
        fi
    }
    e2e '文件模式：表态了' 0 'fix: #1' 'Refs #1'
    e2e '文件模式：没表态' 1 'fix: #1' '就改了个错别字'
    # 回归：正文里贴 workflow yaml 不该被当成「拿不到 PR」（PR #991 / #547 的形状）
    e2e '文件模式：正文里有 ${{ }} 不误判' 0 'chore(ci): 调 group' '```yaml
group: ${{ github.workflow }}-${{ github.ref }}
```

Refs #1'
    e2e '正文里的 ${{ }} 出现在没有围栏的行里也不误判' 0 'fix: #1' '把 group 从 a 改成 ${{ github.ref }}

Refs #1'
    # 入口自己的失败形态：缺参数不能退化成「通过」
    printf '%s' 'fix: #1' > "$TMPD/t.txt"
    set +e
    "$0" --title-file "$TMPD/t.txt" > /dev/null 2>&1
    rc=$?
    set -e
    if [ "$rc" = 2 ]; then
        echo "  ✅ 缺 --body-file 时报 ERR（rc=2）"
        pass=$((pass + 1))
    else
        echo "  ❌ 缺 --body-file 时 rc=${rc}，期望 2 —— 参数缺失会被当成通过"
        fail=$((fail + 1))
    fi

    echo
    if [ "$fail" -ne 0 ]; then
        echo "❌ 自证失败：$fail 条不符合预期（另 $pass 条通过）"
        exit 1
    fi
    echo "✅ 自证通过：$pass 条正负样本都符合预期"
    exit 0
fi

# ── 取标题 + 正文 ───────────────────────────────────────────────────────────
if [ "$MODE" = file ]; then
    [ -n "$TITLE_FILE" ] || { echo "❌ 文件模式必须给 --title-file"; exit 2; }
    [ -n "$BODY_FILE" ] || { echo "❌ 文件模式必须给 --body-file"; exit 2; }
    for f in "$TITLE_FILE" "$BODY_FILE"; do
        [ -f "$f" ] || { echo "❌ 文件不存在: $f"; exit 2; }
    done
    title=$(cat "$TITLE_FILE")
    body=$(cat "$BODY_FILE")
else
    # CI 路径。三种情况必须分开，不能都当「通过」：
    probe=${PR_PROBE:-}
    case "$probe" in
        '' | *'${{'*)
            # 表达式没被求值 ⇒ 拿到的标题/正文不可信。此时报「通过」是假绿。
            echo "❌ 拿不到 CI 的 PR 上下文：PR_PROBE=[${probe}]"
            echo
            echo "   这说明 workflow 里的 \${{ ... }} 没有被求值。本闸门因此**看不到 PR**，"
            echo "   继续跑只能报假绿，所以这里直接红。"
            echo
            echo "   排查顺序："
            echo "    1) .gitea/workflows/pr-body.yaml 的 env 里有没有 PR_TITLE / PR_BODY / PR_PROBE"
            echo "    2) 这个 Gitea 版本的 pull_request 事件里有没有 pull_request.title"
            echo "    3) 实在没有 ⇒ 改成用 API 拉 PR 对象（要 token），别再靠表达式"
            exit 2
            ;;
    esac
    title=${PR_TITLE:-}
    body=${PR_BODY:-}

    # ⚠️ 这里**刻意不再扫标题/正文里的 `${{ }}`**。理由：
    #    PR 正文里贴一段 workflow yaml（`group: ${{ github.ref }}`）是完全正常的
    #    —— PR #991 / #547 就是这么写的。把它当成「表达式没被求值」会假红。
    #    真正能证明「表达式生效了」的是上面那个 PR_PROBE（一个数字），
    #    拿不到它就已经红了，不需要再用正文内容去猜。

    echo "── PR ${PR_NUMBER:-?} 引用表态检查 ──"
    echo "   标题: $title"
fi

set +e
check_pr "$title" "$body"
rc=$?
set -e
exit "$rc"
