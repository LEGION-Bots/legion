---
name: biaoqingbao
description: **中文表情包/斗图素材库**（ChineseBQB 5842 条 + getActivity/EmojiPackage 2092 条，共 7934 条）。按关键词或分类搜图，返回 `![表情包:名](url)` markdown 片段，直接拼进回复就能显示图（熊猫头/金馆长/滑稽/程序员/撩妹/斗图/熊猫/哈哈哈等）。图片走远程 URL，本地只存索引。触发：用户要发表情包 / 斗图 / 找某类表情 / 要个图活跃气氛，或提到具体梗图时 load。
version: 0.1
---

# 表情包（中文）

> 随安装包附赠的**数据 + 查询脚本**（位于 app 的 `Contents/Resources/skills/`，源码在 `crates/legion-webui/skills/`），不是平台工具，也不用手动安装。产出是一段 markdown 图片片段，拼进回复即可。

## 0. 一句话

用户要表情包 → 用脚本搜 → 把返回的 `![...](url)` 片段拼进回复。**命中即用即弃，不要把索引整份读进上下文。**

索引 `index.json`（与本 SKILL.md 同目录）约 2.4MB / 7934 条，脚本自己做过滤，只吐少量命中。直接 `read` 索引会把上下文灌爆。

## 1. 怎么用

脚本路径就是本 SKILL.md 同目录的 `biaoqingbao.py`。三个 action：

```bash
python3 <本目录>/biaoqingbao.py search 熊猫头            # 搜图，默认 8 条
python3 <本目录>/biaoqingbao.py search 摸鱼 -n 5         # 限 5 条（上限 30）
python3 <本目录>/biaoqingbao.py search 哈哈哈 --source chinesebqb
python3 <本目录>/biaoqingbao.py categories 程序员        # 按分类名过滤列类
python3 <本目录>/biaoqingbao.py info                     # 索引来源/边界
```

- `search`：多关键词空格分隔，命中词多的排前；输出 `![表情包:来源/分类](url)`。
- `categories`：先看有哪些分类、各多少条，再决定搜什么。
- 结果里的 URL 已百分号编码，直接贴进 markdown 即可。

## 2. 两个源（URL 前缀不同，别混）

| source | 仓库 | 条数 | 许可 | 图片形态 |
|---|---|---|---|---|
| `chinesebqb` | zhaoolee/ChineseBQB | 5842 | 上游**未标 SPDX**，按上游仓库说明用 | gif 为主，分类名带 emoji |
| `emojipackage` | getActivity/EmojiPackage | 2092 | Apache-2.0 | jpg/gif/png，55 个中文分类目录 |

- 两源都是**远程 raw URL**，本地只有索引，不带图片文件（源B 整库约 195MB，绝不打包）。
- 源A 有「金馆长熊猫🐼BQB」分类；用户说的「熊猫头」请搜 `熊猫`（实测 `熊猫` 命中 297 条，`熊猫头` 整词零命中——脚本是子串匹配，得按索引里的名字/分类来），再试 `金馆长`。源B `斗图` 分类里另有「天天看这破熊猫都快要吐了」。
- 索引生成于 2026-12-09，是静态快照；上游更新不会自动反映。

## 3. 边界 / 坑表

| 坑 | 现象 | 处理 |
|---|---|---|
| 整份读索引 | 2.4MB 灌进上下文 | 只用脚本，别 `read index.json` |
| 离线 / 内网 | 图渲染不出来（远程 URL） | 如实说明，或换本地已有的图 |
| 命中 0 条 | 关键词太窄或限了 source | 去掉 `--source`、换同义词、先 `categories` 看分类 |
| 无命中≠没有 | 索引是梗图文件名/分类名，不是画面内容 | 按名字/分类搜；「熊猫头」这类要看分类命名 |
| 许可 | 源A 未标 license | 转载/商用前让用户确认上游授权，别替他断言可商用 |

## 4. 刷新索引（需要联网，按需）

索引是一次性生成的快照，脚本本身不联网。要刷新时重新抓两个源拼 `index.json`：

- 源A：`https://raw.githubusercontent.com/zhaoolee/ChineseBQB/master/README.md` 里的图链，或 hermes-rs-ides 的 `crates/hermes-webui/biaoqingbao/index.json` 缓存。
- 源B：`https://api.github.com/repos/getActivity/EmojiPackage/git/trees/master?recursive=1`，取 `blob` 里图片扩展名（jpg/jpeg/png/gif/webp）的路径，拼 `https://raw.githubusercontent.com/getActivity/EmojiPackage/master/<url编码路径>`。

拼接时 URL 的 path 部分一律百分号编码（源A 原始链带未编码中文/emoji，不编码在部分渲染器里会挂）。刷新完更新 `generated_at`。
