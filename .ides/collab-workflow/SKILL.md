---
name: collab-workflow
description: **legion 多 agent 协作的操作手册**（2026-11-09 从 AGENTS.md §6 抽出来单独成册）。含：worktree 建/删的正确命令与代价（`scripts/worktree-new.sh`、macOS `Directory not empty`、Windows junction 被穿透删源）· PR 正文五段模板与 `Closes #N` · 分支保护 `status_check_contexts` 怎么查怎么验（必须用绿灯 PR，红灯验不出来）· issue 派活/认领/过期体检的具体命令 · 三轴 label · 跨机器协作的四个坑。**触发场景：要开新分支干活、要提 PR、要验分支保护、要派活或认领 issue、跨机器（er/cet/阿呆）协作撞车时 load。判据（谁该合、什么时候算做完）在 AGENTS.md §3，本文只讲怎么做。**
---

# 多 agent 协作：操作手册

> 本文只讲**怎么做**。判据与红线（谁能合、什么时候算做完、派活四道闸）在 `AGENTS.md` §3。
> ⚠️ **不要在本文复制判据** —— 一份文件根本不存在漂移问题，两份必然漂移。

---

## 1. worktree

### 1.1 用脚本，别手敲命令

```bash
./scripts/worktree-new.sh <type>/<slug>                # 从 main 拉新分支
./scripts/worktree-new.sh <type>/<slug> --share-target  # 顺带共享 target（省首次编译）
./scripts/worktree-new.sh --list                        # 看现有 worktree
./scripts/worktree-new.sh --rm <branch|worktree 名>     # 删（连带分支）
```

⚠️ **脚本在 Windows 上做了三件手敲做不到的事**（都是踩过的）：
- `ln -s` 在 Git Bash 上**默认是复制且 `exit 0`** ⇒ 静默降级，178M 的 node_modules 被复制 N 份
  ⇒ 脚本改走 `New-Item -ItemType Junction`（目录）/ `HardLink`（文件），**建完必验**，验不过就明确报错，绝不打 ✅
- `git worktree remove --force` 会**穿透 junction 把源内容一起删掉**（实测：主仓 210M 的 node_modules 被清空）
  ⇒ 脚本先 `rm -rf` 摘掉链接本身，再删 worktree
- 「worktree 删了但分支还在」是**部分成功** ⇒ 脚本显式报错，不再静默 `exit 0`

### 1.2 命名约定

| 项 | 约定 | 理由 |
|---|---|---|
| 目录 | `../<repo>-wt-<slug>`（脚本自动） | 同一 slug 两种名字，脚本两种都认 |
| 分支 | `<type>/<slug>`，`type` 用 conventional commit 的类型 | — |
| slug | 英文小写 + 连字符，说清这件事做什么 | `ci-frontend-gates` / `tracing-bridge` |
| issue 号 | **不进分支名**，写在 commit message 末尾 `(#31)` | 现有习惯，别改 |

**动手前先看一眼有没有人用了同一个 slug**（不带过滤等于没查，§4.2 同理）：

```bash
git fetch origin --prune
git ls-remote origin "refs/heads/*" | grep -i "<slug 关键词>"
```

### 1.3 代价：每个 worktree 是一套独立依赖

实测（2026-10-25）：主仓 `target/` **22G**、`node_modules` **223M** ⇒ 三个 worktree 并行 ≈ 60G+。
**磁盘够不等于不用管** —— 这是**收工必须清的债**。

⚠️ `--share-target` 的两个代价（脚本会打出来）：cargo 加**文件锁**（两个 worktree 同时编译会串行等）· **增量编译失效**（切分支反复重编同一批 crate）。
**只在一个 worktree 活跃干活时，这两个代价都碰不到。**

⭐ **2026-11-22 起「不共享」才是真的**（issue #740）。在那之前它是一句空话：
本机用户级 `CARGO_TARGET_DIR=G:\rust-target` **压过一切** —— 所有 worktree 全落同一个 target，
连链接都不用建。实测 `debug/.fingerprint` 里 legion-ides **493 份**、legion-core **401 份**
（24 个 worktree 各编一遍），而 `debug/legion.exe` 是**同一个路径**，两个 worktree 各编一次就互相覆盖。

现在由 `scripts/cargo-target-dir.sh` 收口（`gate.sh` 会 source 它）：

| 你怎么编译 | target 落哪 |
|---|---|
| `./scripts/gate.sh`（所有正式构建） | `$CARGO_TARGET_DIR/<worktree 名>` —— **独占** |
| `--share-target` 建过链接的 worktree | 共享根（这个开关现在才真的生效） |
| 手动 `cargo test` / `cargo check` | 共享根（安全，但会跟别人抢锁） |
| CI | 不动（`ci-runs/<hash>-test`，跟 #781 的回收链绑死） |

想临时回到全共享：`LEGION_SHARED_TARGET=1 ./scripts/gate.sh`。
⚠️ 切换后**每个活跃 worktree 的首次全编要重来**（fingerprint 带源码路径，路径变了不能复用）。

⛔ **共用 target 的第三个代价：测试结果串味 ⇒ 假绿**（2026-11-24 实测，**阿呆 `adai`** 踩的 —— macOS 侧；`adai` 是阿呆、`ade` 是阿德，两个人，见 AGENTS.md 零层）

上面那两个代价（抢锁、增量失效）都不致命。致命的是第三个：**两棵源码树算出同一个测试二进制名**。

```
main 仓:    target/debug/deps/legion_core-2b0b3d38af185b09
worktree :  target/debug/deps/legion_core-2b0b3d38af185b09   ← 一模一样
```

谁最后编译谁覆盖。所以 `cargo test` **可能跑的是另一棵树的测试集** ——
不报错、不少跑、数字看着完全正常。

实测：我在 worktree 里新加了 9 条测试（分支应有 1008 条），共用 target 跑 `--lib` 报的是
**999 passed / 0 failed** —— 999 正好是 main 的条数。**三次"全绿"全是跑在 main 上的假绿。**

⇒ **判据：跑之前数一数"应该有我几条测试"。** 条数对不上就是跑的别人的。
   - 快查：`cargo test -p <crate> --lib -- --list | grep <你的测试名>` —— 0 条就是没编进去
   - 或看 `--no-run` 输出的 `Executable` 路径，跟另一棵树的比

⇒ **手动 `cargo test` 想安全：`unset CARGO_TARGET_DIR`**（落 `<worktree>/target`，独占）。
   代价是首次全编，但这个代价远小于「拿假绿去开 PR」。

⚠️ 反过来：**断言失败的红可信，编译期的红不一定**。

原先这里写的是「如果 main 上根本没有你新加的文件，能红就一定跑的是你的代码」——
**那只对测试断言失败成立**。
2026-11-25 实测（阿德 `ade`，Windows）：共用的 `G:\rust-target` 上跑
`cargo test -p legion-ides --doc` 报 `E0432 unresolved import: ToolCallScope`，
**而源码里明明有这个符号**（`chat_log.rs` 里 `public enum ToolCallScope` @ L1032，
文件 201547 字节，`git status` 干净）。同一个 crate 换 `--target-dir` 冷编 **39.8 秒 exit 0**。

从现象看是依赖的 rlib 缺符号（我查了那个 `.rlib`：里面确实搜不到 `ToolCallScope`，
而同一文件的 `ToolCallOutcome` 在）；**具体是谁写的没追**，不为此编一个机制说法。

**分辨法：红了先看是哪一种红。**

| 红的形态 | 可信度 |
|---|---|
| 测试断言失败（`panicked at ... assert`） | 可信 —— 能跑起来就说明编的是你的代码 |
| 编译错（`E0432` 找不到符号 / 链接错） | **先别信** —— 换 `--target-dir` 单独复验一遍 |

为什么要写这条：假红比假绿更费人 —— 它会推着你去改一段本来对的代码。
只有「绿」需要怀疑是个好直觉，但它不够。

### 1.4 收工必须清

```bash
./scripts/worktree-new.sh --list
./scripts/worktree-new.sh --rm <slug>
```

⚠️ **macOS 上常报 `Directory not empty`** —— Finder 在删的同时再生 `.DS_Store`。
正解是**换顺序**：先 `find <dir> -name .DS_Store -delete`，再 `rm -rf`。
⚠️ **失败 ≠ 记录没删**：`git worktree list | grep <slug>` 返回空 ⇒ 元数据已清，残骸可直接 `rm -rf`。
⚠️ **清理前先数依赖目录条目数**（`ls node_modules | wc -l`），确认链接没被穿透。

---

## 2. PR

### 2.1 正文五段（缺一段就是没做完）

```markdown
## 问题
现象 + 怎么发现的

## 根因
为什么坏（不是改了啥）

## 改动
一句话级别，细节看 diff

## 证据
原始输出（贴，别转述）+ 负向验证（弄坏了会不会红）

## 遗留
没做的 / 不确定的

Closes #N
```

⚠️ **`Closes #N` 必须在正文里** —— Gitea 只认这一种。标题里的 `(#113)`、正文里写「#105 可以关了」都**不触发**自动关闭。
多个就 `Closes #1, Closes #2`。

### 2.2 提交前

```bash
git status --short          # 看全貌，逐个判断该带什么
git add <具体文件>           # 别裸 git add -A
```

⚠️ **两个方向各错过一遍**：太宽 ⇒ 裸 `commit` 捎上无关文件；太窄 ⇒ 该带的没带（**更隐蔽**：
引用先提交、目标没提交 ⇒ 远端一直是死链，别人 `pull` 下来点 404）。
**写链接和写目标文件应在同一笔里。**

### 2.3 markdown 链接自查（30 秒，能挡住死链）

```python
import re, os
# 扫相对链接 → 排除 http/#/mailto → 判断目标文件存在
for f in ['docs/design/README.md', 'docs/research/README.md']:
    for m in re.findall(r'\]\(([^)\s]+)\)', open(f, encoding='utf-8').read()):
        if m.startswith(('http', '#', 'mailto:')): continue
        p = os.path.normpath(os.path.join(os.path.dirname(f), m.split('#')[0]))
        if not os.path.exists(p): print('DEAD:', f, '->', m)
```

⚠️ **扫出来的要辨真假**：示例路径（`/Users/x/…`、写在 `<code>` 里的假路径）是假阳性。

### 2.4 合并

| 碰了什么 | 谁合 |
|---|---|
| `legion-core/src/` 的 lib · `AGENTS.md` · `docs/design.md` · `docs/arch/` · `.gitea/workflows/` | **人点头** |
| 前端 / 样式 / 测试 / 文档补充 / 单 issue 实现 | 作者可自合 |

**冲突了谁 rebase**：PR 的作者。解之前先 `git log main..HEAD` + `git diff` 看清对方改了什么。

### 2.4.1 ⚠️ 盯 PR 用脚本，禁止内联命令

**同一个坑踩过三次**（pr186 / pr325 / pr349），每次都是 watchdog 空转到超时，
报告「没等到」，而**PR 其实早就合并了**。

**根因**：把 `curl ... | python3 -c "..."` 塞进 `watchdog` 的 `command`。
那条命令里有**三层引号嵌套**（shell 的 `"`、python 的 `'`、JSON 里的 `\"`）。
在 watchdog 的包装执行下任何一层被改写，python 那块就退化成一个**永远输出 `PR_OPEN` 的空壳** ——
**静默错误**，而且手动跑同一条命令完全正常（这就是三次都没当场发现的原因）。

**正确做法**：`command` 只调一个脚本，不内联多行代码。

```bash
# ✅ 对（脚本随代码走，在 scripts/ 里）
scripts/check-pr-state.py <owner> <repo> <pr_number>
# matchRegex: ^DONE_(MERGED|CLOSED)$

# ❌ 错（引号套引号，静默退化成永远 PR_OPEN）
curl -s -H "Authorization: token $T" ".../pulls/1" | python3 -c "
import sys,json
d=json.load(sys.stdin)
print('DONE_MERGED' if d.get('merged') else 'PR_OPEN')
"
```

脚本输出四个值，**「查不到」和「还开着」必须是两个值**：

| 输出 | 含义 |
|---|---|
| `DONE_MERGED` | 已合并 ← 终态 |
| `DONE_CLOSED` | 已关闭未合并 ← 也是终态（被人否了） |
| `PR_OPEN` | 还开着 ← 继续等 |
| `ERR_*` | 查不到（token 失效 / 网络挂）← **不能当成「还要等」** |

⚠️ 判据：**混成一个值的话，token 过期会让 watchdog 空转 30 分钟，
而人以为「只是还没合」** —— 假信号比没信号贵。

⚠️ 还有一条：**盯 PR 必须处理「已合并 / 已关闭」终态**。
只写「等它变绿」的判据会在 PR 合并后永远等不到（`statuses` 列表会被 push 事件撑长）。

### 2.5 合并请求字段是假信号

`pull_request_write method=merge, merge_when_checks_succeed=true` 返回 `merged:true`
**不代表已经合了** —— 那只是「请求已受理」。实测两次（#1211 / #1213）：
返回 `merged:true`，查 PR 状态还是 `merged=false, state=open`。
⇒ **判据：查 PR 的 `merged` 字段，不信返回值。**
⚠️ **纯文档 PR 不要设 MWCS** —— `paths-ignore` 含 `**.md`，没有 check 事件会永久 pending。

---

## 3. 分支保护

### 3.1 先查实际产生的 context（别猜）

```bash
curl -s -H "Authorization: token $GITEA_TOKEN" \
  "$GITEA_HOST/api/v1/repos/<owner>/<repo>/commits/<sha>/status" \
  | python -c "import sys,json;[print(repr(s['context'])) for s in json.load(sys.stdin)['statuses']]"
```

格式：`<workflow name> / <job name> (<事件类型>)`。**同一套 workflow 两种事件后缀不同**：

```
'fmt / rustfmt --check (push)'
'fmt / rustfmt --check (pull_request)'
```

`branch_protections.status_check_contexts` **要求完全匹配** ⇒ 只填 job 名**永远匹配不上**。

### 3.2 ⚠️ 验证必须用绿灯 PR

| 现象 | 真因 |
|---|---|
| 红灯 PR 合不了 | ✅「拦住了！」—— **也可能压根没匹配上** |
| **绿灯 PR 也合不了** | ❌ 这才是真相：要求永远无法满足 |
| 报错都是 `405 Not all required status checks successful` | **两种情况一模一样** |

⇒ **负向验证在这里是无效的** —— 必须**先跑正向对照**（这份配置在正常情况下真的能合吗），再验负向。
2026-10-25 踩过：先造红灯 PR，看到 405 就以为成了，差点把「所有 PR 永久卡死」当成成功。

**两个都要做**：绿灯 PR 验「能合」+ 红灯 PR 验「拦得住」。

### 3.3 新加 workflow

它的 context 也要加进 `status_check_contexts`，否则那个 workflow 红了也拦不住（白跑）。
⚠️ **配置耦合**：禁直推开着 ⇒ push 场景不做检查，只填 `(pull_request)` 就够；
**哪天关掉禁直推，push 的 context 就匹配不上了**。

---

## 4. issue

### 4.1 派活

```bash
# ① 过期体检（派之前必做）
grep -rn "<关键词>" --include="*.rs" crates/     # 现象还在吗
git log --oneline -S "<关键词/函数名>"            # 有人已经修了吗 ← 最容易被跳过
grep -n "<函数名>" <文件>                         # 引用到的行号还对得上吗（行号会漂）
```

⚠️ **第 ② 条最值钱** —— 它抓到的正是「修完没关 issue」那类（实测 #12 / #24 已修一天了还 open）。

**四道闸全过才能派**：边界清楚 · 不碰骨架 · 验收能自动化 · 不需要对方没有的能力。
**label**：`确定` + `边角料` = 可派。三轴独立（成熟度 × 可派性 × `模块/<名>`）。

### 4.2 认领四步（顺序不能反）

```bash
# ① 归不归我？—— 对照 AGENTS.md §一（按模块）/ §二（共同地盘）。不在我名下 ⇒ 先问人，别开工
# ② 有人接了吗？—— issue 的 assignee + 评论
# ③ 有人在开分支吗？—— 下面两条都查
git fetch origin --prune
git ls-remote origin "refs/heads/*" | grep -Ei "<issue号>|<关键词>"
git log --all --oneline --grep="#<issue号>"
# 任一命中 ⇒ 去接手或 review，别平行实现
# 三样都干净 ⇒ 留言「我领了，分支 <type>/<slug>」+ 把 assignee 设成自己，再开 worktree
```

⚠️ **第 ③ 步查不到 ≠ 没人做** —— 不带 issue 号的分支（如 `feat/memory-first-guidance`）、
还躺在别人本地 worktree 没 push 的改动，两条命令都查不到。它**减少**撞车，不是锁。

| 情况 | 怎么做 |
|---|---|
| 归我 + 被 assign 给我 | 直接开工，留一句认领留言 |
| 归我 + 没 assign | **先留言问**，等人点头再动 |
| 别人已认领 / 已在开分支 | **别碰**。有意见在 issue 里说，别 fork 平行实现；已有分支可以接手 |
| 不归我 | **别开工**。交回模块负责人（AGENTS.md §一） |

### 4.2.1 ⚠️ 子代理不是伙伴

**它是我自己的延长手，不进 assign 体系、不认领。**

⇒ **它的产出我负全责** —— 它报「做完了」不算做完。
**自述是待验材料，不是结论** —— 要自己去验（跑测试 / 看 diff / 真机跑）。

⚠️ 为什么单列一条：agent 很容易把子代理的汇报当成已核实事实，**而这恰好是「谁都没验」的那种状态**。

### 4.3 关 issue

`Closes #N` 自动关；手动关时**在 comment 里记「实际完成边界」**。
⚠️ 尤其**有判据没满足、被绕过去的情况**要明说 —— 否则后来人翻 issue 会以为那条硬判据被满足了。
**修完当轮就关** —— open 是给别人看的信号，open 就意味着「这事还没人做」。

---

## 5. 跨机器协作的四个坑

我和 er / cet / 阿呆 **不在同一个文件系统、不同 OS、不同凭证**：

| 坑 | 怎么做 |
|---|---|
| **lock 文件冲突**（`Cargo.lock` / `package-lock.json`） | 动依赖的 PR **尽早合**；rebase 后**重新生成** lock 再提交，别手解冲突 |
| **写死本机路径 / 地址** | 规章、脚本、CI 里**不写死** `~/Documents/...`、`http://<某台机器的地址>`。凭证走环境变量（`GITEA_HOST` / `GITEA_TOKEN`） |
| **本机能跑 ≠ 别人能跑** | 涉及平台差异的（路径分隔符、行尾、shell）在 PR 里**写明只在哪个平台验过** |
| **看不到对方的工作区** | 只有 Gitea 上的痕迹是共享的 ⇒ 认领留言、PR 描述、issue 评论**不是形式**，是唯一信号 |

⚠️ **CI 是共享的**（跑在同一套 runner 上）⇒ main 上的 CI 一红，所有人的闸门都卡住
⇒ 这是「紧急修 CI 可直推」那条例外的由来。

---

## 6. 坑表（真踩过的）

| 症状 | 真因 | 处置 |
|---|---|---|
| worktree 删完主仓 node_modules 空了 | `git worktree remove --force` 穿透 junction | 先 `rm -rf` 摘链接，或直接用 `--rm` |
| worktree 删了但分支还在 | 旧脚本只 warn + `exit 0` | 用 `--rm`（会显式报错）；删完核一遍本地分支列表 |
| macOS 删 worktree 报 `Directory not empty` | Finder 删的同时再生 `.DS_Store` | 先删 `.DS_Store` 再 `rm -rf`（⚠️ 命令务必**限定到 worktree 目录内**，别全盘 find） |
| PR 返回 `merged:true` 但没合 | Gitea 该字段只表示「请求已受理」 | 查 PR 的 `merged` 字段 |
| 纯文档 PR 永久 pending | MWCS + `paths-ignore` 没有 check 事件 | 纯文档 PR 不设 MWCS |
| 所有 PR 都合不了、报 405 | `status_check_contexts` 填错，要求永远无法满足 | 按 §3.1 查实际 context，用**绿灯 PR** 验 |
| `git ls-remote` 看不到新分支 | 没 `git fetch` | 推完即同步 |
| 本地 worktree 分支攒一堆 | 删 worktree 时没删分支 | `--rm` 会连带删；定期清理非 main 的遗留分支 |
| watchdog 报「没等到」，但 PR 早就合了 | `command` 里内联了引号套引号的 python，被重写成永远输出 `PR_OPEN` 的空壳 | 只调脚本（`scripts/check-pr-state.py`），见 §2.4.1。**踩过三次** |
| 信发出去了、`send_msg` 回「已放进邮局」，55 小时对方一封没收到 | 收件人地址不在册：gitea 用户名 + `@legion.local` ≠ 传呼地址（`t1@` 这类在 `profiles/` 下没有）。`send_msg` 永远返绿，失败只写 `mail_recipient.last_error`，没有任何读取路径（#1183） | **事实性内容落 issue，信只做通知** —— 这样信丢了内容也不丢。域内地址只认 `profiles/` 下真在册的那些（#1185 已上闸，写错名字当场被拒） |
| 查一个明明存在的用户 / 集合，返回 0 个 | 集合被包装成 `{"ok":true,"data":[…]}` 再返回，读 `$r.Count` 得到 1（单对象）而不是真数量，数据在 `.data` 里 | 先解 `.data` 再 `Count`；**拿一个已知存在的名字做正对照**（查 `t` 命中 15 个），正对照也空 ⇒ 是探针坏了，不是东西没有 |
