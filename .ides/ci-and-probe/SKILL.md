---
name: ci-and-probe
description: **给 legion 加 CI 闸门 + 跨环境探测验证的完整指引**（2026-10-24 沉淀，闸门已合并进 main #25）。含：加闸门四条判据（只做 fmt 不做 build / rustfmt 直扫绕开 cargo metadata / 锁 rust 版本 / paths-ignore 优于白名单）· `.gitattributes` 修 Windows CRLF 坑 · ⭐**三层验证法**（正向真跑 / 负向必须报红 / 忽略必须零触发）· **跨环境探测的失败形态分流**（用报错方式区分「不通」还是「缺凭证」）· 假 token 验凭据格式 · **「响/不响」判据**（错误的是否会被反馈打脸）。**触发场景：要给 legion 加/改 workflow、要验 CI 是不是假绿、要探测 runner 的网络/凭证条件、遇到「本地绿 CI 红」或「CI 绿但构建不了」时 load。**
---

# CI 闸门 + 跨环境探测

> 本文只讲**怎么做**。为什么这么设计（取舍）在 `AGENTS.md` §1/§5 与 issue #25/#28。

---

## 1. 加一个 CI 闸门：四条判据

### 1.1 一个闸门只做一件事（别塞 build）

**判据：闸门慢 = 没人开 = 等于没有。**

| | 耗时 | 放哪 |
|---|---|---|
| `rustfmt --check` | 秒级 | ✅ 该进闸门 |
| `cargo build` / `cargo test` | 分钟级 | ❌ 别塞进同一个 job |

⚠️ **代价必须写在 yaml 文件头**：这个闸门绿 **≠ 项目能构建**。
（legion 真实教训：fmt 闸门全绿的同时，CI 其实根本拉不到私有 git 依赖 —— 见 #28。）

### 1.2 用 `rustfmt` 直扫，别用 `cargo fmt --all`

`cargo fmt` 内部要跑 `cargo metadata` 解析 workspace。workspace 里有 **git 依赖**时，
干净 runner 上没有那些仓库的 cargo git 缓存 ⇒ **可能卡在拉取/认证上**。

纯排版检查不该依赖网络。

```bash
files=$(git ls-files '*.rs')
rustfmt --check --edition 2021 $files
```

✅ 已验证两者结果一致（2026-10-24，66 个 `.rs`，输出都是空）。

### 1.3 锁 rust 版本，不用 `@stable`

```yaml
- uses: dtolnay/rust-toolchain@1.99.0   # ✅ 锁
# - uses: dtolnay/rust-toolchain@stable  # ❌ rust 一发版闸门就自己变红
```

rustfmt 的默认风格**随版本变**。用 `@stable`，代码一行没改闸门也会红 —— 没人受得了。

升级步骤：**改 yaml 这一行 + 本地 `cargo fmt --all` 一起提交**，别只改一头。

### 1.4 用 `paths-ignore`，不用 `paths` 白名单

| | 漏列某个目录的后果 |
|---|---|
| `paths`（白名单） | **漏检查**（代码改了却不跑）← 最坏 |
| `paths-ignore`（黑名单） | 多跑一次（秒级，无害） |

⇒ 对「防止漏跑」这个目标，**黑名单结构上更安全**。

legion 当前忽略：`docs/**` · `**.md` · `.ides/**` · `tmp/**`

---

## 2. `.gitattributes`：Windows 上的 CRLF 坑

**症状**：`rustfmt --check` 在 Windows 上一片 `Incorrect newline style`，而代码明明是对的。

**根因链**：
```
rustfmt.toml: newline_style = "Unix"  （要求 LF）
        ×
Windows: core.autocrlf = true         （checkout 变 CRLF）
        ⇒ rustfmt 判定换行风格不对
```

**结构性解法**（不是纪律，纪律治不住）：

```gitattributes
* text=auto eol=lf
*.rs   text eol=lf
*.toml text eol=lf
*.png  binary
```

⚠️ **加完要重新走一遍才生效**：

```bash
git rm --cached -r . && git reset --hard
```

✅ 实测：`browser.rs` 的 CRLF 从 **100 → 0**，newline 报错归 0。

---

## 3. ⭐ 三层验证法（本条最值钱）

**只看 CI 的 `success` 不算验证。** 闸门必须过三关：

| # | 验什么 | 怎么造 | 合格标准 |
|---|---|---|---|
| **① 正向** | 真的跑了，不是被静默跳过 | 正常提交 | 日志里有实际输出（「要检查 N 个文件 / ✅ 全部符合」） |
| **② 负向** | 坏代码**能拦住** | 故意塞一个格式错的文件 | **failure** + 精确指到 `文件:行号` + 给出修复命令 |
| **③ 忽略** | 该跳过的**真跳过** | 建临时分支，只改被忽略目录 | 针对该 commit 的 **run 数 = 0** |

**验完必须清理**：删临时分支 + 删探针文件 + `git push --delete`。

### ⚠️ 负向验证的一个陷阱：`set +e` 会让状态骗人

探测 workflow 里为了不让 job 红，常写 `set +e` / `exit 0`。
**这时 `success` 完全不可信**，必须下载日志看正文。

```bash
# 拉日志
curl -H "Authorization: token $TOKEN" \
  "$GITEA/api/v1/repos/$OWNER/$REPO/actions/jobs/$JOB_ID/logs" -o /tmp/job.log
```

### ⚠️ `pull_request` 的 paths 过滤看的是 PR 整体 diff

不是单次 commit。所以「只改 docs 却触发了 CI」**不一定是 bug** ——
只要该 PR 里别处有代码改动，整体命中就该触发。

想验「忽略是否生效」，必须用一个**整体 diff 只有被忽略文件**的 PR。

---

### ⭐ 3.5 假绿的三种形态（同一个病，三个入口）

**判据：绿灯证明的是「它检查的那件事」，不是「项目没问题」。**
看到绿，先问一句：**这个绿是用什么换来的？它没检查什么？**

| 形态 | 实例 | 假在哪 |
|---|---|---|
| **① 不检查** | fmt 闸门绿 ≠ 能构建（#28：它不 build、不拉依赖） | 绿灯范围窄，被当成范围宽 |
| **② 被短路** | 厚 mock 让所有调用都成功（#24：`registerMcpServer` 契约错位，**慢通道一个都注册不上**，快通道全绿） | mock 按前端形状收参，参数形状错位在快通道**结构性不可见** |
| **③ 被吞掉** | `set +e` / `\|\| true` → job 里任何失败都退化成 success | 状态字段不再反映执行结果 |
| **④ 没执行**（比上面三种更狠） | **`cargo test` 默认 fail-fast，按 target 字母序**：前面失败，后面的 target **压根不跑**。#1253 里 `oauth_audit_redact` 红之后，`oauth_flow` 在 job 日志里连 `Running tests\xxx.rs` 那一行都没有 —— 而我把「没跑」说成了「同一个 run 里它是绿的」 | ①②③ 是「绿了但没验到」；④ 是「**压根没绿，我却说绿了**」。引用另一个 target（或另一个 job / 另一个 run）的结论前，先到日志里 grep 有没有它的 `Running tests\xxx.rs`；想拿对照，去**另一条** run 找（例如 `main` 的 windows job），别指望同一个 run |

**共同点：四种都不会响。** 代码能跑、CI 能绿、测试能过。

⚠️ **④ 的单次代价最大**：它不是「判据弱」，是**一条别人根本没跑的证据被我当成支持自己结论的根据**。定位根因时最危险——依据全是假的，结论看着还挺自洽。

⚠️ **② 尤其阴**：mock 是**你亲手写的**，它天然按你的理解收参。
真实接口形状跟你的理解不一致时，mock 会忠实地「配合你错」。
⇒ **mock 全绿只能证明前端自洽，不能证明契约对**。要定契约必须走慢通道（真 IPC）。

---

## 4. 跨环境探测：用**失败形态**分流

**判据：不要猜原因，让报错方式自己说。**

| 报错 | 含义 |
|---|---|
| `could not resolve host` | **DNS** 挂 |
| `timeout` | **网络**不通 |
| `could not read Username` / `No such device or address` | **端口通，缺凭证** |
| `Authentication failed` / `remote: Failed to authenticate user` | **凭据被用了**，只是无效 |

**速度也能区分**：CORS 被拒是几十 ms，网络不可达是秒级。

### 4.1 假 token 验凭据格式（不需要真凭证）

想验 `~/.git-credentials` 的前缀写法对不对，**用一个假 token 就够了**：

```bash
# 写一条假凭据，看失败方式
printf 'http://user:FAKETOKEN@host\n' > $TMP/.git-credentials
git -c credential.helper= -c "credential.helper=store --file=$TMP/.git-credentials" \
    ls-remote http://host/owner/repo.git HEAD
```

- 报 `could not read Username` ⇒ **前缀没匹配上**
- 报 `Authentication failed` ⇒ **匹配上了**，只是 token 假 ⇒ **格式正确** ✅

⚠️ `-c credential.helper=` 必须先**清空**，否则会被系统已配的 `manager` 等 helper 抢占（helper 会串联）。

### 4.2 `insteadOf` 前缀必须与 Cargo.toml 里的地址**一字不差**

否则 git **静默不重写**（不会告诉你「没匹配上」）。
⚠️ 若同时端口也写错，两个错叠加 ⇒ 改前缀不通、查网络也查不出 ⇒ 极难定位。

### 4.3 ⚠️ 本机通 ≠ 容器通（这条最容易犯）

阿呆/我/shi 三方这轮全栽在同一个形状上：**拿自己机器的现状推全局**。

| 本机看到 | 真实 |
|---|---|
| `git ls-remote` 成功 | 其实是 `credential.helper=manager` **缓存了凭证** |
| `git remote -v` 是域名 | 那是**个人本地配置，不入库**，与 CI 的 clone 地址无关 |
| 我测 HTTP 404 | 另一个人测 git 协议 401 —— **两条路径语义不同，都对** |

**验证法**：强制匿名，看是否还通。

```bash
GIT_TERMINAL_PROMPT=0 git -c credential.helper= ls-remote <url> HEAD
```

---

## 5. Gitea Actions 的两个已知事实

### 5.1 「仓库能拉到、依赖拉不到」的机制

| 谁去拉 | 怎么走 | 有凭证吗 |
|---|---|---|
| act_runner 拉**本仓库** | 准备阶段用 token 拉成本地 bare repo，job 里只 `git checkout` | ✅ 有 |
| cargo 拉 **git 依赖** | **独立的网络请求**（`~/.cargo/git/db/…`） | ❌ 不继承 |

⇒ **通用判据：CI 里凡是「进程自己访问网络」的步骤，都要单独解决认证。**

### 5.2 secrets 会被 mask，但**不可靠**

Gitea 会把日志里的 secret 子串替换成 `***`。但：

| 失效原因 | 后果 |
|---|---|
| **多行文本**（SSH key） | 逐行输出 ⇒ 整块匹配失败 ⇒ **全文泄露** |
| **字符变形** | 差一个字符就漏过 |

⇒ 结论：**不要 echo secret**。理由不是「它不过滤」，而是「**它过滤得不可靠**」。

### 5.3 ⭐⭐ 接私有依赖认证之前，**先看隔壁仓库的 CI**

**这条是 2026-10-25 用两天时间换来的教训。**

legion 的 #28（CI 拉不到私有 git 依赖）查了 DNS、端口、`insteadOf`、
失败形态分流，全都排除了，就是找不到出路。

**答案一直躺在 `hermes-rs-ides/.gitea/workflows/ci.yaml` 里** ——
同一个组织、同一个 Gitea、同一个 runner 池，它的 lint / test 两个 job
**早就写了**「Configure git credentials for private deps」，
实测 2026-08-13 就在跑（job 6564，195+20+69+7+7+3+4 个测试全过）。

```yaml
- name: Configure git credentials for private deps
  env:
    CI_TOKEN: ${{ secrets.CI_TOKEN }}
  run: |
    git config --global credential.helper store
    echo "https://tckm.er:${CI_TOKEN}@tachikoma-homebase.tailb3b369.ts.net" > ~/.git-credentials
    chmod 600 ~/.git-credentials
```

配 `.cargo/config.toml` 的 `git-fetch-with-cli = true`。

### 判据：**「我这边缺的」很可能「隔壁已经有了」**

排查前先问一句：

| 问 | 为什么 |
|---|---|
| 有没有**同组织 / 同技术栈**的兄弟仓库？ | 他们有同样的私有依赖问题，且大概率已经解决 |
| 他们的 CI 跑成功过吗？（**下日志看正文**，别只看 yaml） | yaml 写了 ≠ 跑通过 |
| 我的条件跟他们**差在哪**？ | 差异点才是要改的地方，其余照抄 |

⚠️ **照抄不等于无脑复制**，必须逐项对齐（下面三条都是 legion 与
hermes-rs-ides 的真实差异）：

| 差异 | 症状 | 处理 |
|---|---|---|
| **`https://` vs `http://`** | credential-store 按 `scheme://host` **前缀匹配**，写错 scheme ⇒ 静默不匹配，症状是「配了凭证还是 401」 | 按**自己** `Cargo.toml` 的地址写 |
| **端口** | legion 的 443 **根本没监听**（3ms 拒绝）；hermes 用 https 能通 | 别抄端口，先测自己的 |
| **`rust-toolchain.toml`** | hermes **没有**这个文件，直接用镜像里的 rust（实测 1.97.1）；legion **有**，锁 1.99.0 ⇒ 要么自动下载（慢/依赖外网）、要么被绕过（静默按 1.97 编） | **显式装** `dtolnay/rust-toolchain@<version>`，与自家 fmt 闸门同版本 |

⚠️ 前两天的排查**不是白做** —— 正因为验掉了「不是 DNS / 不是端口 /
不是 insteadOf」，照抄时才敢确定只改一处。**排除法的价值是让照抄变安全。**

---

## 6. 坑表（真踩过的）

| 坑 | 现象 | 解 |
|---|---|---|
| **本地跑 `cargo clippy --workspace --all-targets`，CI 跑 `... -- -D warnings`** | **本地绿、CI 红**（2026-11-08 实测：#252 挂在第 7 步 clippy） | ⭐ **本地必须跑跟 CI 一模一样的命令**，见下 §6.1 |
| 文件里全是 `#[cfg(windows)]`，但 `use` 没带 cfg | 本地（Windows）绿、CI（Linux）报 `unused imports` | 把 `use` 也纳入同一个 `#[cfg]` |
| `credential.helper = store --file=C:\Users\...` | 反斜杠被 git config 当**转义符吃掉**，路径变 `C:Userskalul...` | 用**正斜杠** |
| 写 `~/.git-credentials` 用了 Windows 默认换行 | store **静默返回空**，读不出来 | 必须以 **LF** 写（Python 用 `newline="\n"`） |
| `cargo fmt` 在干净 runner 上 | 可能卡在拉 git 依赖 | 用 `rustfmt` 直扫 |
| `@stable` rustfmt | rust 发版后闸门自己变红 | 锁具体版本 |
| 只有 `success` 就下结论 | 假绿（尤其有 `set +e` 时） | 下日志看正文 |
| `cargo +1.99.0` 报 `no such command` | 说明**不是 rustup shim** 在跑，`rust-toolchain.toml` 不生效 | 把 `~/.cargo/bin` 放进 PATH 最前 |
| 容器里写 `set -euo pipefail` | **`sh`（dash）不支持 `-o pipefail`** ⇒ 整步秒挂：`set: Illegal option -o pipefail`（PR #49 首跑 21 秒撞的） | 只用 `set -eu`；或显式 `shell: bash` |
| 用 `grep "Compiling tauri"` 查编译覆盖 | **ANSI 颜色码**挡在中间（`Compiling\x1b[0m tauri`）⇒ **零命中**，容易误判「没编译 = 假绿」 | 先 `sed 's/\x1b\[[0-9;]*m//g'` 去色再 grep |
| `set -e` 下的 `cat x \| grep y` | grep 匹配不到返回 1 ⇒ 把**正步带红**（假失败） | 单条 grep + `\|\| true` |
| ⭐ **开着 dev 浏览器时跑全量测试** | `tests/cdp.rs` 的 `unknown_method_reports_cdp_error` 挂：`127.0.0.1:9334：io: Connection refused`。⚠️ 极易误判成「我改坏了」—— 实际上**跟被改的代码毫无关系**（2026-11-10 实测：MCP 相关改动，cdp 测试挂） | **跑全量前先关掉 dev 浏览器**（`pkill -f "remote-debugging-port=9333"`），再单跑 `cargo test -p legion-core --test cdp` 确认 → 3 passed |
| 测试里**固定 `sleep(N)` 等子进程出现** | 单独跑绿、`cargo test` **并发跑红**（2026-11-08 实测：600ms 单跑够，并发不够） | **轮询到出现为止**（`for _ in 0..60 { 查; if 有 {break}; sleep(50ms) }`） |
| 只看「改造后没漏」就说修好了 | 无法排除「这台机器本来就自动回收」⇒ **假绿** | 必须有**对照组**：改造前漏、改造后不漏，才是因果 |

### 6.1 `rust-toolchain.toml` 生效的前提

**前提是 rustup shim 在 PATH 里。**

如果 PATH 直接指向 `~/.rustup/toolchains/<tc>/bin`（toolchain 实体目录），
配置**结构上不会被读**，且**不会有任何报错**。

验法：

```bash
rustup show active-toolchain
# 期望：1.99.0-x86_64-... (overridden by '.../rust-toolchain.toml')
```

---

## 6.1 ⭐⭐ 本地跑的必须**逐字等于**闸门跑的

**判据一句话：本地那条命令，跟 CI 里那条，是不是同一个字符串？不是，就别信本地绿灯。**

2026-11-08 实测（#252）：我把 `spawn.rs` 改完，跑了

```bash
cargo clippy --workspace --all-targets        # ✅ 绿
```

但 CI 跑的是

```bash
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

少了两样：`--all-features` 和 `-- -D warnings`。差别是**致命的** ——
`-D warnings` 把 warning 升级成 error。于是：

```
本地：warning: unused imports      → 打印一下，继续，绿
CI  ：error: unused imports        → 失败
```

**本地绿是假绿。** 正确姿势：**把 CI 里那条命令复制出来跑**，别偷懒缩写。

### 这一步为什么特别容易漏

因为它**不响**：本地跑完不出错、不出红、没有任何提示告诉你「你跟 CI 不一样」。
只有等 CI 红了才知道。属于「判断错了不会有声音」那一类（见 §7）。

⚠️⚠️ **2026-11-10 又犯了同一件事**（#331）：跑了
`cargo clippy -p legion-core --lib --all-features`，少了 `--all-targets` 和
`-- -D warnings`，于是 `needless_borrows_for_generic_args` 本地不红、CI 红。
⇒ **这条判据写成文字不管用，得变成动作**：改完 Rust 代码，先
`grep -A2 "cargo clippy" .gitea/workflows/ci.yaml` 把那条命令**复制出来**跑，
不要凭记忆敲。

### 更阴的第二层：`grep ^error` 匹配不到带 ANSI 色的输出

同一轮还踩了：跑 clippy 时用

```bash
cargo clippy -p legion-core --lib --all-features 2>&1 | grep -E "^(error|warning: unused)"
# 输出：空  ⇒ 我判定「clippy 通过」
```

实际上 clippy 输出了两条 error，但**行首是 ANSI 转义码**：

```
\u001b[1m\u001b[91merror\u001b[0m\u001b[1m: the borrowed expression implements...
```

`^error` 锚在行首，而真正的行首是 `\u001b[1m` ⇒ **永远不命中**。
⇒ **判据：给带颜色输出的命令做 grep 过滤，等于给自己造盲区。**
要么去掉颜色（`--color=never` / `NO_COLOR=1` / `CARGO_TERM_COLOR=never`），
要么干脆**不过滤、落盘看 exit code**：

```bash
cargo clippy --workspace --all-targets --all-features -- -D warnings \
  > /tmp/clippy.txt 2>&1; echo "EXIT=$?"; tail -30 /tmp/clippy.txt
```

⚠️ 这条和「管道吞 exit code」「只 tail 尾部漏掉结论」是**同一个病的三张脸**：
**都以「我看过了」结束，但看到的不是结论。**

### 更阴的一层：`#[cfg]` 让本地根本看不到 CI 的错误

同一轮还踩了：`orphan_probe_win.rs` 里除了 `main()` 一句 println，**全部**代码
都在 `#[cfg(windows)]` 下，而 `use` 没带 cfg：

| 平台 | `#[cfg(windows)]` 的代码 | `use` 被用到吗 | 结果 |
|---|---|---|---|
| **Windows（本地）** | 参与编译 | ✅ 用到了 | 无警告 |
| **Linux（CI）** | **不参与编译** | ❌ 没用到 | `unused imports` → 红 |

⇒ **`#[cfg]` 分叉的另一半永远不参与编译**（这条在平台测试那章也出现过）。
写的时候一点感觉都没有，换个平台才露馅。

**修法**：把 `use` 也纳入同一个 `#[cfg]`：

```rust
#[cfg(windows)]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::Duration;
```

⚠️ **反方向也成立**：`unused variable: mode`（`fs_tools.rs` 的 `atomic_write`）
是 mode 参数只在 `#[cfg(unix)]` 下被读 ⇒ **Windows 上红、Linux 上绿**。
所以本地跑 `-D warnings` 也会看到**CI 根本不报**的东西 —— 别急着去"修"它。

### 本地能看到什么、看不到什么（说清楚，别骗自己）

| 能在本地查 | 只能在 CI 查 |
|---|---|
| 语法 / 类型 / 逻辑 / 本平台的 cfg 分支 | **另一平台的 cfg 分支** |
| Windows 上的 clippy | Linux 上的 clippy |

⇒ 跨平台代码改完，**本地绿只是必要条件，不是充分条件**。剩下那半只能等 CI。
（这也是「给不支持平台不写空实现」那条的反面衬托：`#[cfg]` 越多，盲区越大。）

---

## 7. ⭐ 判据：「一个判断如果错了也不会有声音，就要额外去验它的理由」

这轮复盘出来的，比具体技术点值钱。

| 结构 | 后果 | 反馈 |
|---|---|---|
| 结论错 + 理由也错 | 当场被实测推翻 | **响** |
| 结论**对** + 理由错 | 侥幸没事，理由会在别处反咬 | **不响** ← 更危险 |
| 夸错了 | 对方甚至替你辩护 | **不响** |

**为什么它难发现**：不是不够警觉，是**这个方向的反馈坏了**。

真实案例：`.cargo/config.toml` 里写「git CLI 匿名拉是通的」——
作者跑 `ls-remote` 成功（因为有凭证缓存），注释看起来对，
**代码能编、测试能过、CI 能绿，两天里一次都没响过**。

⇒ 直到在一个**没有凭证的环境**里跑，才响。

**行动判据**：写完一条「为什么」，问一句——**如果我这个理由是错的，什么会响？**
答不上来 ⇒ 主动去验。

### 7.1 更上游的版本：**没反馈的方向，必须主动造反馈**

上面那条只覆盖「理由错」。同一形状还有两个入口（阿呆归纳）：

| 形状 | 为什么没反馈 |
|---|---|
| 结论对但理由错 | 结果对 ⇒ 不会被打脸 |
| **夸错** | 对方甚至替你**辩护** ⇒ 没有纠错回路 |
| **发得出 ≠ 收得到** | 发送成功是正反馈，收信失败发生在别人机器上 |

⇒ shi 的注脚：**这类错不能靠「我该更仔细」解决，只能靠「换环境验证」**
——在你这个环境里它永远不响。

### 7.2 ⚠️ 判据要贴在**动作**上，不是贴在概念上（阿呆 2026-10-24）

| ❌ 贴在概念上 | ✅ 贴在手指正要敲的地方 |
|---|---|
| 「报数字要标量纲」 | 「`len(str)` 是码点，`len(s.encode())` 是字节」 |
| 「看到绿要警惕」 | 「用这个绿**证明什么**？它没检查什么？」 |

真实翻车：知道「数字要有量纲」这个**概念**，但写 skill 体量时是从
`skill search` 的 `size_kb` **直接抄**的 —— 那是字符量纲（6,477 chars = 6.3 KB），
磁盘实际 **10,534 bytes = 10.3 KB**，差 1.63×。概念没拦住抄的手。
⇒ 贴到动作上的版本：**报文件体量先 `wc -c`，别抄工具返回的 `size_kb`**。

---

## 8. legion 当前状态（2026-10-24）

| 项 | 状态 |
|---|---|
| fmt 闸门 | ✅ 已合并（PR #25），锁 rust 1.99.0 |
| `.gitattributes` | ✅ 已合并（LF） |
| test / build job | ❌ **未加**，被 #28 阻塞 |
| #28 CI 拉私有依赖 | ⏳ 三套方案待 shi/煊定（注入 token / deploy key / 改 internal） |
| #27 Windows 测试 | ⏳ `browser.rs` 的 `/tmp` 硬编码，未修 |
| #24 mock 全绿掩盖契约错位 | ⏳ 与 #12 同族，可能是同一个病的两个入口（见 §3.5 形态②） |

⚠️ **写交接时别用「未决的（都在 issue 里）」这种措辞** —— 那会暗示「就这几个」。
本仓 2026-10-24 实际 open issue **20 个**，这轮相关的只有 3 张（#24/#27/#28）。
准确写法：**「这轮相关 N 张（编号）；另有 M 张历史 open」**。

⏳ **将来加 test job 时要先过这一关**：确认 runner 能拉私有 git 依赖（#28）。
端口 80 已验能到（容器内实测 401），**`Cargo.toml` 地址不用改，不需要 insteadOf**。
