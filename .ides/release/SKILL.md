---
name: release
description: **legion 发版的完整步骤 + 坑表**（2026-11-09 沉淀，0.3.0 实操）。含：五步流程（cargo release bump → 推分支 → PR → merge → 推 tag）· ⚠️ **合并必须 merge 不能 squash（否则 tag 永远悬空）** · 为什么不能直推 main（分支保护 `enable_push=False`）· cargo-release 没有 `--tag-message`、`push=true` 会撞保护 · tag 打轻量不写说明（煊定），release notes 在 publish release 时写 · 发完怎么核验 tag 真落地。**触发场景：要发版 / 打 tag / 改版本号 / cargo release 报 pre-receive hook declined 时 load。**
---

# legion 发版

> 本文只讲**怎么做**。为什么这么定（分支保护 vs cargo-release 的取舍）见 #284 / PR #311。

---

## 0. 一句话

**legion 的 main 禁直推**（`enable_push=False`），所以 cargo-release 不能一把梭 —— 必须拆成「bump → PR → merge → tag」。

⚠️ **别照搬 hermes-rs-ides 的做法**：那边 `enable_push=True`（没锁 main），`cargo release patch --execute` 一条命令就完事。两个仓库配置不同，照搬必撞墙。

---

## 1. 五步流程

```bash
# 0. 先同步（工作区必须干净）
cd C:/Users/kalul/Documents/GitHub/legion
git fetch origin --tags && git pull --ff-only origin main
git status --short          # 必须为空

# 1. bump + commit（本地，先不 tag 不 push）
#    注意：cargo-release 没有 --tag-message 参数，所以 tag 得自己打
echo y | cargo release X.Y.Z -x --no-tag --no-push
#    干跑先看一眼：cargo release X.Y.Z --dry-run

# 2. 把 main 上的新 commit 推成分支
git push origin main:refs/heads/chore/bump-X.Y.Z

# 3. 开 PR（chore/bump-X.Y.Z → main），等 CI 三绿

# 4. 合并 —— ⚠️ merge_type 必须是 merge，不能 squash（见 §2.1）

# 5. 推 tag（轻量，不写说明）
git tag vX.Y.Z && git push origin vX.Y.Z
```

**版本真源**：`Cargo.toml` 的 `[workspace.package] version`，三个 crate 靠 `version.workspace = true` 继承。
⚠️ `crates/legion-webui/src-tauri/tauri.conf.json` **故意不写 version** —— Tauri 2 会自动读 Cargo.toml。别手贱加回去。

---

## 2. 坑表（真踩过的）

### 2.1 ⚠️⚠️ 合并必须 merge，不能 squash

**这是硬约束，不是偏好。** squash 会造一个新 commit ⇒ **cargo-release 造的那个 commit 永远进不了 main 历史 ⇒ tag 指向的 commit 不在主干上 ⇒ 悬空。**

开 PR 时就在正文里写清这条，防止合并的人（包括未来的自己）顺手点 squash。

**发完必须核验**（见 §3）。

### 2.2 ⚠️ 一条命令里连推 main 和 tag —— tag 会成功，main 会被拒

```bash
git push origin main          # ! [remote rejected] pre-receive hook declined
git push origin v0.3.0        # * [new tag]  ← 它成功了！
```

后果：远端有名无实地挂着一个 tag，指向的 commit 不在 main 上。

⇒ **必须分开推，且先确认 main 进去了再推 tag。** 已经撞了的话：把那个 commit 推成分支 → 走 PR → merge 补回来（PR #311 就是这么干的）。

### 2.3 `cargo release` 的交互确认要喂 stdin

`-x` 会卡在 `? [y/N]`（没有 TTY）。用 `echo y |` 前缀。

### 2.4 `push = true`（#284 配置）与分支保护互斥

`cargo release config` 里 `push = true` —— 就算不加 `--no-push`，它自己也会 push 到 main，同样被拒。
⇒ **本地发版一律带 `--no-tag --no-push`**，落地动作（PR + tag）交给人。

（煊 2026-11-09 定：现状接受，不为低频的发版动作拆高频的闸门。改配置要单独议。）

### 2.5 `allow-branch = ["main"]` ⇒ bump 必须在 main 上做

不能在别的分支上跑 cargo release。所以流程是「先在本地 main 上 bump，再把那个 commit 推成分支」。

### 2.6 tag 的规矩（煊 2026-11-09 定）

- **打轻量的，不写说明** —— `git tag vX.Y.Z`，不要 `-a -F`。
- **release notes 等 publish release 时写进 release 里**，不写在 tag 上。
- （v0.1/v0.2/v0.3 的历史 tag 是带说明的三段式，那是老规矩，别当范本。）

### 2.7 `publish = false` 是硬线，别碰

license 是 `BUSL-1.1`（全文在根目录 `LICENSE`）。实测默认配置里就有 `publish=false` / `workspace-publish=false`，**别改**。改错就是往 crates.io 推源码可得的代码——BUSL-1.1 是合法 SPDX id，crates.io 不会拒，没有第二道网。

---

## 3. 发完核验（三步，缺一不可）

```bash
# ① bump 的 commit 真在 main 历史里（最关键 —— 防 tag 悬空）
git fetch origin --tags --prune
git merge-base --is-ancestor <bump-commit-sha> origin/main && echo YES || echo NO

# ② tag 真落在 main 上
git tag --merged origin/main | grep vX.Y.Z

# ③ 版本号 + describe 对得上
grep -n '^version' Cargo.toml        # 应为 X.Y.Z
git describe --tags                  # 应为 vX.Y.Z-N-gXXXXXXX
```

⚠️ **`git ls-remote --tags` 只证明 tag 推上去了，不证明它落地** —— 那正是 0.3.0 悬空的形态。

**CI 也要看主干那份，不是 PR 那份**：

```bash
curl -s -H "Authorization: token ${GITEA_TOKEN}" \
  "http://tachikoma-homebase.tailb3b369.ts.net/api/v1/repos/tachikoma-big-family/legion/actions/runs?limit=6" -o runs.json
python -c "
import json
for r in json.load(open('runs.json'))['workflow_runs']:
    print(r['id'], r['run_number'], r['path'].split('@')[0], r['event'], r['status'], r.get('conclusion'), r['head_sha'][:10])
"
```

⚠️ **两个易错点**：
1. `run_number` ≠ `id`。查单条 `/actions/runs/<id>` 要用 `id`，用 `run_number` 会 `resource does not exist`。
2. **邮件通知会迟到**：合并后可能收到 PR 分支上的旧 run（`event=pull_request`、旧 sha），别当主干验证。**只认 `event=push` + merge commit 的 sha。**

---

## 4. 起 tag 之前看这版干了什么

```bash
git log --oneline vPREV..HEAD | wc -l                              # 提交数
git log --format='%s' vPREV..HEAD | grep -oE '^[a-z]+(\([^)]*\))?' | sort | uniq -c | sort -rn
git log --format='%s' vPREV..HEAD --no-merges | grep -E '^(feat|refactor)'
```

（tag 本身不再写说明，但写 release notes 时用得上；PR 正文的「遗留」段也要交代版本内容。）
