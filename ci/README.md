# legion CI runner 镜像

`ci/Dockerfile` —— legion 专用的 CI 运行环境。**底座 Ubuntu 22.04（jammy）/ glibc 2.35。**

## 为什么要自己一份

legion 跟 hermes-rs-ides 共用 `ci-runner:latest`，但：

| | ides | legion |
|---|---|---|
| `rust-toolchain.toml` | **没有**（用镜像里那个 rust） | **有**，锁 `1.99.0` |
| 镜像里实际 rust | 1.97.1 | 同（1.97.1） |
| Node | 20 | **22** |

⇒ 版本对不上，于是 `.gitea/workflows/ci.yaml` 里显式跑
`dtolnay/rust-toolchain@1.99.0`，**每次 CI 都从 static.rust-lang.org 拉一遍工具链**。

本镜像把 1.99.0 烤进去，那一步就能删掉。

## 为什么底座是 Ubuntu 22.04（2026-12-01 起）

**不是求新，是压产物的 glibc 底线。**

在 bookworm（glibc 2.36）上打出来的 deb，最低只能跑在 glibc 2.36 的系统上。
而 AppImage 还有一处具体的库错配：

| 底座 | pango | 需要 harfbuzz | 目标系统只有 2.7.4 |
|---|---|---|---|
| bookworm | 1.50.12 | >= 5.1.0 | ❌ 崩（`symbol lookup error`） |
| **jammy** | 1.50.6 | >= 2.6.0 | ✅ |

⇒ `ARG BASE` 默认 `ubuntu:22.04`。

⚠️ **`1.99.0`（bookworm）那份镜像留着当回滚路径**，不要删。真有急事，
workflow 里改回旧 tag 就行，不用重建。

⚠️ 两个底座走的是**同一段 rust 安装逻辑**（Stage 1 不 `FROM rust:...`，而是
`FROM ${BASE}` + rustup）。这是有意的：换底座时 rustc / node 的二进制完全不变，
只有系统库变 —— 否则换底座会同时换编译器，出问题分不清是哪个。

## 构建

```bash
cd <repo 根>

# 默认：Ubuntu 22.04（当前 CI 用的）
docker build -t legion-ci:1.99.0-jammy -f ci/Dockerfile .

# 回滚用：Debian 12 bookworm
docker build --build-arg BASE=debian:bookworm-slim -t legion-ci:1.99.0 -f ci/Dockerfile .
```

⚠️ **jammy 底座在这台机器上构建约 3 分钟**（homebase 实测 179s）；
如果走 e3 并且要推到 homebase 的 registry，注意两台机器之间的无线回传是个瓶颈。

## 推送

registry 是 **Gitea 自带的 container registry**，不是另开的服务：

```
tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion-ci
```

⚠️ 它只开 **HTTP**（e3 的 LAN IP 上 443 是关的，实测 `连接被拒绝`）。
Docker 默认走 HTTPS，所以要先把 insecure registry 配上（一次性）：

```bash
# /etc/docker/daemon.json（e3）或 Docker Desktop 的设置里
{
  "insecure-registries": ["tachikoma-homebase.tailb3b369.ts.net"]
}
```

`~/.docker/config.json` 里需要有这个 registry 的 auth
（`docker login tachikoma-homebase.tailb3b369.ts.net`）。

```bash
REG=tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family
docker tag legion-ci:1.99.0-jammy $REG/legion-ci:1.99.0-jammy
docker push $REG/legion-ci:1.99.0-jammy
```

⚠️ **标签带版本号，不用 `:latest`** —— 理由见 `Dockerfile` 末尾。

⚠️ **推完别只信 `docker push` 自己的输出**。独立核一遍：

```bash
# 用 registry API 看 tag 列表和 manifest digest
curl -s -H "Authorization: Bearer $TOKEN" \
  "http://tachikoma-homebase.tailb3b369.ts.net/v2/tachikoma-big-family/legion-ci/tags/list"
curl -sI -H "Authorization: Bearer $TOKEN" \
  "http://tachikoma-homebase.tailb3b369.ts.net/v2/tachikoma-big-family/legion-ci/manifests/1.99.0-jammy" \
  | grep -i docker-content-digest
```

然后**真拉一次**（`docker rmi` 掉本地 tag 再 `docker pull`），拉下来的 digest
要和构建时的一致。这才是「CI 里能用」的证明。

## ⭐ 构建完必须验证两件事（否则镜像可能白做）

「镜像里有 rust 1.99.0」和「CI 真的不会再去下载」是**两件事**。

`rust-toolchain.toml` 靠 rustup 拦截 `cargo`/`rustc` 才生效。如果镜像里的
toolchain 跟它写的版本（或组件）对不上，rustup **照样会去下载，而且不报错**。

### ① 镜像内自检

```bash
docker run --rm legion-ci:1.99.0-jammy sh -c \
  'rustc --version && cargo --version && rustfmt --version && cargo clippy --version'
```

期望：`rustc 1.99.0 (...)`，且 `rustfmt` / `clippy` 都不报「component not installed」。

### ② ⭐ 真仓库挂载验证（关键的一条）

```bash
cd <repo 根>
docker run --rm -v "$PWD:/workspace" -w /workspace legion-ci:1.99.0-jammy sh -c \
  'rustup show active-toolchain; rustc --version'
```

期望看到：

- `rustup show active-toolchain` 显示 **1.99.0**，且带
  `(overridden by rust-toolchain.toml)` 或与之等价
- `rustc --version` 是 **1.99.0**
- **没有** `info: syncing channel updates` / `downloading` 之类的输出

⚠️ **如果你的机器上跑这条，下载了东西，说明镜像不对** —— 那就是「差一个 patch 版本」
或者「少装组件」。回去看 Dockerfile 顶部那段注释。

⚠️ 反向验证：把镜像 tag 换成 1.99.1 再跑一次，**应该看到它去下载 1.99.0**。
看到下载才证明这条验证是有效的（不然你无法区分「没下载」和「这检查压根没验东西」）。

## 升级 rust 时（必须一起改，别只改一头）

1. `ci/Dockerfile` 的 `--default-toolchain <X>` —— **必须带精确 patch 版本**
2. `ci/Dockerfile` 的 LABEL `ci.rust.version`
3. `rust-toolchain.toml` 的 `channel`
4. `.gitea/workflows/` 里 **三个** `container:` 行的 tag（`ci.yaml` / `fmt.yaml` / `release.yaml`）
5. 「构建完必须验证」那两条重跑一遍

⚠️ **`fmt.yaml` 也用这个镜像**（早先它跑宿主机 + `dtolnay/rust-toolchain`，
那个外网依赖是该 job 最常红的地方，后来换成容器了）。别只改 `ci.yaml`。

## 这份镜像**不**解决的问题

- **依赖树编译**（`tao` / `wry` 那一坨）仍然靠 `Swatinem/rust-cache@v2`。
  镜像里没法预热 —— `Cargo.lock` 一变就过时，而把整个 `target/` 烤进镜像会让
  镜像涨到几 GB，拉镜像的时间比省下的编译时间还长。
- **私有 git 依赖的凭证**仍然由 workflow 那一步注入（见 `ci.yaml` 文件头的说明）。

## 实测记录

| 日期 | 底座 | 验证到哪一步 |
|---|---|---|
| 2026-11-10 | bookworm | 构建 + CI 真跑 |
| 2026-12-01 | jammy | 构建 179s（homebase）/ tauri 冷编 5m42s / deb 17,291,888 字节 / 在 `ubuntu:22.04` 容器里 `dpkg -i` + xvfb 真跑 / `cargo test --workspace` **3031 passed, 0 failed**（101 个 test binary） / e3 真拉 349s 并 `docker run` 验版本 |

⚠️ e3 首拉要 **349 秒**（两台 runner 之间的无线回传是瓶颈，实测 1.8 MB/s）。
层会缓存，后续 run 不再付这个钱。homebase 是本机构建，不花这时间。
