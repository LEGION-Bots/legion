# legion CI runner 镜像

`ci/Dockerfile` —— legion 专用的 CI 运行环境。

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

## 构建

```bash
cd <repo 根>
docker build -t legion-ci:1.99.0 -f ci/Dockerfile .
```

## 推送

⚠️ registry 只开 **HTTP（80）**，不开 443。Docker 默认走 HTTPS，
所以要先把它是 insecure registry 这件事配上（一次性）：

```bash
# ~/.docker/daemon.json 里加（没有这个文件就新建）
{
  "insecure-registries": ["tachikoma-homebase.tailb3b369.ts.net"]
}
```

然后重启 Docker Desktop。`~/.docker/config.json` 里需要有这个 registry 的 auth
（`docker login tachikoma-homebase.tailb3b369.ts.net`）。

```bash
REG=tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family
docker tag legion-ci:1.99.0 $REG/legion-ci:1.99.0
docker push $REG/legion-ci:1.99.0
```

⚠️ **标签带版本号，不用 `:latest`** —— 理由见 `Dockerfile` 末尾。

## ⭐ 构建完必须验证两件事（否则镜像可能白做）

「镜像里有 rust 1.99.0」和「CI 真的不会再去下载」是**两件事**。

`rust-toolchain.toml` 靠 rustup 拦截 `cargo`/`rustc` 才生效。如果镜像里的
toolchain 跟它写的版本（或组件）对不上，rustup **照样会去下载，而且不报错**。

### ① 镜像内自检

```bash
docker run --rm legion-ci:1.99.0 sh -c \
  'rustc --version && cargo --version && rustfmt --version && cargo clippy --version'
```

期望：`rustc 1.99.0 (...)`，且 `rustfmt` / `clippy` 都不报「component not installed」。

### ② ⭐ 真仓库挂载验证（关键的一条）

```bash
cd <repo 根>
docker run --rm -v "$PWD:/workspace" -w /workspace legion-ci:1.99.0 sh -c \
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

1. `ci/Dockerfile` 的 `FROM rust:<X>-bookworm` —— **必须带精确 patch 版本**
2. `ci/Dockerfile` 的 LABEL `ci.rust.version`
3. `rust-toolchain.toml` 的 `channel`
4. `.gitea/workflows/fmt.yaml` 的 `dtolnay/rust-toolchain@<X>`
   （⚠️ `fmt.yaml` **不用**这个镜像 —— 它只跑 `rustfmt --check`，
   拉 1.5GB 镜像比装个 rustfmt 慢多了，保持宿主机 + dtolnay 更划算）
5. 「构建完必须验证」那两条重跑一遍

## 这份镜像**不**解决的问题

- **依赖树编译**（`tao` / `wry` 那一坨）仍然靠 `Swatinem/rust-cache@v2`。
  镜像里没法预热 —— `Cargo.lock` 一变就过时，而把整个 `target/` 烤进镜像会让
  镜像涨到几 GB，拉镜像的时间比省下的编译时间还长。
- **私有 git 依赖的凭证**仍然由 workflow 那一步注入（见 `ci.yaml` 文件头的说明）。
