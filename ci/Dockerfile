# legion CI runner 镜像 —— 从 hermes-rs-ides 的 `ci/Dockerfile` 改出来
#
# ## 为什么要自己一份（2026-11-10）
#
# legion 跟 ides 共用 `ci-runner:latest`，但那个镜像里 rust 是 **1.97.1**，
# legion 的 `rust-toolchain.toml` 锁的是 **1.99.0** ⇒ 版本不一致，有两条坏路：
#
#   - 镜像里 rustup 生效 ⇒ 自动去下载 1.99.0（慢，依赖外网）
#   - 镜像里绕过 rustup ⇒ `rust-toolchain.toml` **静默无效**，按 1.97.1 编
#
# 所以 `.gitea/workflows/ci.yaml` 里显式跑 `dtolnay/rust-toolchain@1.99.0`。
# **代价是每次 CI 都要从 static.rust-lang.org 拉一遍工具链。**
#
# 这个镜像把 1.99.0 烤进去，那一步就能删掉 —— 少一次网络往返，少一个失败点。
#
# ## ⚠️⚠️ 为什么必须 `1.99.0-bookworm` 而不是 `1.99-bookworm`
#
# `1.99-bookworm` 是**浮动 tag**，实测（2026-11-10）它现在指向 **1.99.1**。
# 而 `rust-toolchain.toml` 锁的是 **1.99.0**（`channel = "1.99.0"`）。
#
# 差一个 patch 版本 rustup 就认为**不匹配** → 照样去下载 1.99.0 →
# **这份镜像就白做了，而且不报错**（表面看镜像里有 rust，实际 CI 还在拉）。
#
# ⇒ 判据：**这里写的版本必须逐字等于 `rust-toolchain.toml` 的 `channel`。**
#    升级 rust 时两处一起改（还有 `.gitea/workflows/fmt.yaml` 的 dtolnay 版本）。
#
# ## 构建 / 推送
#
#   docker build -t legion-ci:1.99.0 -f ci/Dockerfile .
#   docker tag legion-ci:1.99.0 \
#     tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion-ci:1.99.0
#   docker push \
#     tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion-ci:1.99.0
#
# ⚠️ **标签带版本号，不用 `:latest`** —— 见文件末尾「为什么版本化标签」。

# ───── Stage 1：Rust 工具链（版本精确锁死） ─────
FROM rust:1.99.0-bookworm AS rust

# `rust-toolchain.toml` 声明了 `components = ["rustfmt", "clippy"]`。
# ⚠️ **组件也必须在镜像里装好** —— 否则 rustup 读到 toml 发现缺组件，
#    照样会去下载（同样是「镜像白做且不报错」）。这是跟版本号同一类的坑。
RUN rustup component add rustfmt clippy

# mold 当链接器（比 bfd/lld 快很多，CI 里省的是真金白银的时间）。
# 只给 linux-gnu 配 —— legion 的 CI 不做交叉编译（`cargo test` 跑在 linux 容器里）。
RUN mkdir -p /usr/local/cargo/config.d && { \
        echo '[target.x86_64-unknown-linux-gnu]'; \
        echo 'rustflags = ["-C", "link-arg=-fuse-ld=mold"]'; \
        echo ''; \
        echo '[profile.release]'; \
        echo 'lto = false'; \
    } > /usr/local/cargo/config.d/ci.toml

# ───── Stage 2：Node.js ─────
# ⚠️ legion 用 **22**（`.gitea/workflows/frontend.yaml` 的 `node-version: '22'`），
#    ides 那边是 20。别照抄 —— 版本不一致的话本地/CI 的 npm 行为会漂。
FROM node:22-bookworm-slim AS node

# ───── Stage 3：最终运行时镜像 ─────
FROM debian:bookworm-slim

ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=UTC

# 运行时系统依赖
#
# ⚠️ 后半段那一坨（glib / gtk-3 / webkit2gtk-4.1 / javascriptcoregtk-4.1 /
#    soup-3.0 / appindicator / rsvg）**是 tauri 在 linux 上编译的硬依赖**。
#    少了它们 `cargo test --workspace` 会在 `wry` / `tao` 的 build script 里炸，
#    而且报错信息指向 pkg-config，看不出真因。
RUN apt-get update -qq \
    && apt-get install -y -qq --no-install-recommends \
        build-essential \
        ca-certificates \
        curl \
        git \
        mold \
        nasm \
        pkg-config \
        python3 \
        libssl-dev \
        libglib2.0-dev \
        libgtk-3-dev \
        libwebkit2gtk-4.1-dev \
        libjavascriptcoregtk-4.1-dev \
        libsoup-3.0-dev \
        libayatana-appindicator3-dev \
        librsvg2-dev \
    && rm -rf /var/lib/apt/lists/*

# 复制 Rust 工具链
COPY --from=rust /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo /usr/local/cargo

# 复制 Node.js 及 npm 包
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
# npm/npx 在官方镜像是软链，COPY 会跟随软链变成普通文件导致相对路径解析错误
# 手动建软链保持正确路径解析
RUN ln -sf ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -sf ../lib/node_modules/npx-cli.js /usr/local/bin/npx

# python → python3 别名（部分测试/脚本用 python 而不是 python3）
RUN ln -sf /usr/bin/python3 /usr/bin/python

ENV RUSTUP_HOME=/usr/local/rustup
ENV CARGO_HOME=/usr/local/cargo
ENV PATH=/usr/local/cargo/bin:/usr/local/bin:$PATH
ENV CARGO_TERM_COLOR=always
ENV RUST_BACKTRACE=1

WORKDIR /workspace

# ───── 构建期自检 ─────
#
# ⚠️ 这几行不是摆设：镜像「看起来有 rust」和「CI 真的不会再去下载」是两件事。
#    这里验的是**镜像内的一致性**，`rust-toolchain.toml` 的匹配要在构建完成后
#    用真仓库目录再验一次（见 ci/README.md）。
RUN rustc --version \
    && cargo --version \
    && rustfmt --version \
    && cargo clippy --version \
    && mold --version \
    && node --version \
    && npm --version

# 把版本钉进镜像 label，`docker inspect` 能直接看到，不用进容器问
LABEL org.opencontainers.image.title="legion-ci" \
      org.opencontainers.image.description="legion CI runner: Rust 1.99.0 + Node 22 + tauri deps" \
      org.opencontainers.image.source="https://github.com/tachikoma-big-family/legion" \
      ci.rust.version="1.99.0" \
      ci.node.version="22"

# ───── 为什么版本化标签（不用 :latest） ─────
#
# ① **可追溯**：CI 日志里 `container:` 那一行直接写着用的哪版工具链，
#    出问题不用进容器 `rustc --version` 才知道。
# ② **可回滚**：1.99.0 有问题时，改一行 workflow 指回旧 tag 就行，
#    不用重新构建整个镜像。
# ③ **`:latest` 会让人以为「永远最新」**，但实际是「谁最后推谁算」——
#    两个仓库共用一个 `:latest` 时，谁推谁覆盖（ides 的 ci-runner 就是这个模式，
#    legion 蹭到了 1.97.1 才发现）。
