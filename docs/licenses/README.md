# 第三方开源许可 / Third-Party Notices

`THIRD-PARTY-NOTICES.md` 是 legion 安装包内**全部第三方开源组件**的许可清单，
也是应用内「设置 → 开源许可」页面显示的那份内容的**唯一真相源** ——
它随 tauri `bundle.resources` 原样打进安装包，界面直接读它。

⚠️ 是**生成产物**，别手改：改了下次重生成就覆盖。要改内容就改生成器，或改依赖本身。

## 重生成

```bash
cargo install cargo-about --version 0.9.3      # 一次性；要它的 cargo-about 二进制
py scripts/gen-third-party-notices.py          # 仓根跑，约 15 秒
```

cargo-about 不在 PATH 上：`--cargo-about <路径>`，或设环境变量 `CARGO_ABOUT`。

**什么时候重跑**：**手动、看情况**（煊 2026-12-17：依赖不常变，1.0 那次再生成一次）。
没有 CI 闸门、发版流程里也没有这一步 —— 别为这事加。真加/改依赖时顺手跑一次。

**产物里不写版本号**：头部只有一行生成日期（`- 2026-12-17`）。
以前写 `- legion 0.8.2 · 2026-12-16`，那个 0.8.2 是从 `Cargo.toml` 读的 ——
bump 到 0.8.3 后没人重跑 ⇒ 0.8.3 的包里那张清单自称 0.8.2（#1591）。
日期是生成那一刻，它不会过期；版本号会。

## 这个目录里有什么

| 文件 | 是什么 |
|---|---|
| `THIRD-PARTY-NOTICES.md` | 生成产物 —— 真相源，给人看的那一份 |
| `about.toml` | cargo-about 的配置（`accepted` 白名单 + `private.ignore`） |
| `about-md.hbs` | cargo-about 的 markdown 模板（只有 Rust 段；npm 段由脚本自己拼） |

口径 / 依赖 / 没做的都写在 `scripts/gen-third-party-notices.py` 的 docstring 里
—— 这里不复述（两处写判据，两处必然漂）。

## 四条容易踩的

- `about.toml` 的 `accepted` 是**闸门**：新依赖的许可不在白名单里 ⇒ cargo-about
  直接报错、不出文件。生成失败先看是不是这个。
- 本仓自己的 workspace crate 不算第三方 —— 靠它们 `Cargo.toml` 里那行
  `publish = false`（`private.ignore` 只对「没发布过」的 member 生效）。
  删了它，自家 crate 会漏进「第三方」清单。
- ⚠️ **产物里不写方法学（以前的「口径」那一节）**。煊 2026-12-16：「这一段有必要披露吗？
  感觉把我们内部的决策都暴露出去」—— accepted 白名单、targets、`publish = false`
  排除自家 crate、本机 node_modules、去重计数，那都是**内部口径**，不是许可义务
  （MIT / ISC / BSD / Apache 只要求附版权声明 + 许可正文）。
  口径住在：生成器 docstring + 本文件 + `about.toml` 的注释。
  产物只装组件列表 + 版权声明 + 许可正文。
- ⚠️ **`THIRD-PARTY-NOTICES.md` 里不要写 HTML 注释（`<!-- … -->`）或任何原始 HTML**。
  这份文件的应用内那一面走 `MarkdownBody` → `renderBubbleMarkdown`，它对原始 HTML
  是**转义**（#437）⇒ 注释会当成正文**逐字显示在「设置 → 开源许可」页顶上**
  （2026-12-16 真发生过：文件第一行的「生成文件，别手改」被挂了出来）。
  「这是生成产物」这句话就写在本文件 + 生成器 docstring 里，不写进产物。
