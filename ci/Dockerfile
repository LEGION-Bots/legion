# legion CI runner 镜像 —— 底座可切（默认 Ubuntu 22.04 jammy）
# 从 hermes-rs-ides 的 `ci/Dockerfile` 改出来
#
# ## 为什么要自己一份（2026-11-10）
#
# legion 跟 ides 共用 `ci-runner:latest`，但那个镜像里 rust 是 **1.97.1**，
# legion 的 `rust-toolchain.toml` 锁的是 **1.99.0** ⇒ 版本不一致，有两条坏路：
#
#   - 镜像里 rustup 生效 ⇒ 自动去下载 1.99.0（慢，依赖外网）
#   - 镜像里绕过 rustup ⇒ `rust-toolchain.toml` **静默无效**，按 1.97.1 编
#
# 所以 `.gitea/workflows/ci.yaml` 里曾显式跑 `dtolnay/rust-toolchain@1.99.0`，
# **代价是每次 CI 都要从 static.rust-lang.org 拉一遍工具链。**
# 这个镜像把 1.99.0 烤进去，那一步就能删掉 —— 少一次网络往返，少一个失败点。
#
# ## ⭐ 为什么底座从 bookworm 改成 jammy（2026-12-01）
#
# 不是为了「新」，是为了**压产物的 glibc 底线**。
#
# bookworm 上打出来的 deb / AppImage，最低只能跑在 glibc 2.36 的系统上。
# 而 AppImage 还有一处具体的库错配（实测）：
#
#   bookworm: pango 1.50.12 需要 harfbuzz >= 5.1.0，目标系统只有 2.7.4 ⇒ 崩
#   jammy   : pango 1.50.6  需要 harfbuzz >= 2.6.0，2.7.4 满足        ✅
#
# ⇒ 底座钉在 `ubuntu:22.04`（glibc 2.35）。
#
# 实测记录（2026-12-01，e3 + homebase）：这份配方烤出来的镜像
# `legion-ci:1.99.0-jammy` 真跑通了四段 —— tauri 冷编 5m42s、deb 17,291,888 字节、
# 在 ubuntu:22.04 容器里装得上起得来、`cargo test --workspace` 3031 passed / 0 failed。
#
# ## ⚠️ 为什么底座是 `ARG` 而不是写死
#
# 写死一个底座 = 「换底座是一次全新构建」，回滚也一样贵。
# 而 `1.99.0`（bookworm）那份**留着当回滚路径**：真有急事，workflow 里改回旧 tag
# 就行，不用重建。所以这份配方必须两个底座都能出：
#
#   docker build -t legion-ci:1.99.0-jammy -f ci/Dockerfile .                      # 默认 jammy
#   docker build --build-arg BASE=debian:bookworm-slim -t legion-ci:1.99.0 -f ci/Dockerfile .
#
# ⚠️ **两个底座走的是同一段 rust 安装逻辑**（Stage 1 不再 `FROM rust:...`）。
#    这是有意的：换底座时 rustc / node 的二进制**完全不变**，只有系统库变。
#    否则「换底座」会同时换编译器，出了事分不清是底座还是编译器。
#
# ## ⚠️⚠️ 为什么必须 `1.99.0` 而不是 `1.99`
#
# `1.99-bookworm` 那种浮动 tag 实测（2026-11-10）现在指向 **1.99.1**。
# 而 `rust-toolchain.toml` 锁的是 **1.99.0**（`channel = "1.99.0"`）。
#
# 差一个 patch 版本 rustup 就认为**不匹配** → 照样去下载 1.99.0 →
# **这份镜像就白做了，而且不报错**（表面看镜像里有 rust，实际 CI 还在拉）。
#
# ⇒ 判据：**下面写的版本必须逐字等于 `rust-toolchain.toml` 的 `channel`。**
#    升级 rust 时几处一起改（还有 `.gitea/workflows/` 里**三个** `container:` 行的 tag）。
#
# ## 构建 / 推送
#
#   docker build -t legion-ci:1.99.0-jammy -f ci/Dockerfile .
#   docker tag legion-ci:1.99.0-jammy \
#     tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion-ci:1.99.0-jammy
#   docker push \
#     tachikoma-homebase.tailb3b369.ts.net/tachikoma-big-family/legion-ci:1.99.0-jammy
#
# ⚠️ **标签带版本号，不用 `:latest`** —— 见文件末尾「为什么版本化标签」。

# 底座：默认 ubuntu:22.04（glibc 2.35）。回滚用 `--build-arg BASE=debian:bookworm-slim`。
ARG BASE=ubuntu:22.04

# ───── Stage 1：Rust 工具链（版本精确锁死） ─────
#
# ⚠️ Docker 官方**没有** `rust:X-jammy`（2026-12-01 实测 manifest 不存在），
#    所以这里不 `FROM rust:...`，改成「底座 + rustup」自己装。
#    好处正好是上面说的：同一段逻辑两个 BASE 都能用，rustc 二进制不变
#    （rustup 下的是官方预编译 tarball，和 `rust:1.99.0-bookworm` 里那份同源）。
FROM ${BASE} AS rust

ENV DEBIAN_FRONTEND=noninteractive
# 装到 /usr/local —— 与 rust 官方镜像同路径，final stage 的 COPY 落点不变
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

RUN apt-get update -qq \
    && apt-get install -y -qq --no-install-recommends \
        ca-certificates \
        curl \
        git \
    && rm -rf /var/lib/apt/lists/*

# ⚠️ 工具链版本必须逐字等于 `rust-toolchain.toml` 的 `channel`（见文件头）。
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup.sh \
    && sh /tmp/rustup.sh -y --default-toolchain 1.99.0 --profile minimal --no-modify-path \
    && rm -f /tmp/rustup.sh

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
#
# ⚠️ legion 用 **22**（`.gitea/workflows/frontend.yaml` 的 `node-version: '22'`），
#    ides 那边是 20。别照抄 —— 版本不一致的话本地/CI 的 npm 行为会漂。
#
# ⚠️ 这里用 bookworm 的 node 镜像再把二进制拷进 jammy，看着像混搭，是**故意的**：
#    node 官方 linux-x64 二进制实测最高只要求 GLIBC_2.28，jammy（2.35）跑得动。
#    换底座时不换 node，跟换底座时不换 rustc 是同一条理由。
#    （实测：jammy 镜像里 `node --version` = v22.23.5、`npm --version` = 10.9.9。）
FROM node:22-bookworm-slim AS node

# ───── Stage 3：最终运行时镜像 ─────
FROM ${BASE}

ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=UTC

# 运行时系统依赖
#
# ⚠️ 后半段那一坨（glib / gtk-3 / webkit2gtk-4.1 / javascriptcoregtk-4.1 /
#    soup-3.0 / appindicator / rsvg）**是 tauri 在 linux 上编译的硬依赖**。
#    少了它们 `cargo test --workspace` 会在 `wry` / `tao` 的 build script 里炸，
#    而且报错信息指向 pkg-config，看不出真因。
#
# ⚠️ `patchelf` / `file` / `libfuse2` 是给 AppImage 预备的（打 deb 用不到）。
#    两个底座都有这几个包，装上不亏。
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
        patchelf \
        file \
        libfuse2 \
    && rm -rf /var/lib/apt/lists/*

# 复制 Rust 工具链
COPY --from=rust /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo /usr/local/cargo

# 复制 Node.js 及 npm 包
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
# npm/npx 在官方镜像是软链，COPY 会跟随软链变成普通文件导致相对路径解析错误
# 手动建软链保持正确路径解析
#
# ⚠️ 目标路径必须是 `/usr/local/lib/node_modules/npm/bin/*`：npm 7+ 把 `npx-cli.js` 收进了
#    npm 包里，顶层 `lib/node_modules/npx-cli.js` 不存在。早先 npx 那行少了 `npm/bin` 这一层，
#    而 `ln -sf` 对**不存在的目标不报错** ⇒ 构建期静默通过、镜像里留一条悬空软链，
#    直到运行时 execve 才 `npx: command not found`（v0.6.2 发版 linux job 就栽在这，exit 127；
#    同一条目里 npm 的目标是对的，所以 npm 一直好用、npx 不能用）。
# ⚠️ 所以这里不只改路径，还逐条验目标真的在 —— 悬空软链在构建期必须红。
RUN ln -sf ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -sf ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && for b in npm npx; do \
         if [ ! -e "/usr/local/bin/$b" ]; then \
           echo "❌ 悬空软链：/usr/local/bin/$b -> $(readlink "/usr/local/bin/$b" 2>/dev/null)（目标不存在）" >&2; \
           exit 1; \
         fi; \
       done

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
#
# ⚠️ 每条都必须是「缺了会非 0 退出」的真检查。早先这里有一条
#    `(objdump -T ... >/dev/null 2>&1; ldd --version | head -1)` ——
#    括号前半截失败也被吞掉，objdump 根本不在这个镜像里，那条自检等于装饰
#    （2026-12-01 修：最小 ubuntu:22.04 里 objdump / readelf 都没有）。
RUN rustc --version \
    && cargo --version \
    && rustfmt --version \
    && cargo clippy --version \
    && mold --version \
    && node --version \
    && npm --version \
    && npx --version \
    && python3 --version

# 把底座 glibc 版本打进构建日志 —— 产物的兼容下限就是这个数，不该进容器才问得到。
RUN printf 'base glibc: ' && ldd --version | head -1

# 把版本钉进镜像 label，`docker inspect` 能直接看到，不用进容器问
LABEL org.opencontainers.image.title="legion-ci" \
      org.opencontainers.image.description="legion CI runner: Rust 1.99.0 + Node 22 + tauri deps (Ubuntu 22.04 base)" \
      org.opencontainers.image.source="https://github.com/tachikoma-big-family/legion" \
      ci.rust.version="1.99.0" \
      ci.node.version="22" \
      ci.base="ubuntu-22.04"

# ───── 为什么版本化标签（不用 :latest） ─────
#
# ① **可追溯**：CI 日志里 `container:` 那一行直接写着用的哪版工具链，
#    出问题不用进容器 `rustc --version` 才知道。
# ② **可回滚**：1.99.0 有问题时，改一行 workflow 指回旧 tag 就行，
#    不用重新构建整个镜像。
# ③ **`:latest` 会让人以为「永远最新」**，但实际是「谁最后推谁算」——
#    两个仓库共用一个 `:latest` 时，谁推谁覆盖（ides 的 ci-runner 就是这个模式，
#    legion 蹭到了 1.97.1 才发现）。
#
# ⚠️ 底座后缀（`-jammy`）同理：`1.99.0` = bookworm / glibc 2.36，
#    `1.99.0-jammy` = Ubuntu 22.04 / glibc 2.35。名字里带底座，
#    日志里一眼看出产物能跑在哪，不用去翻 Dockerfile。
