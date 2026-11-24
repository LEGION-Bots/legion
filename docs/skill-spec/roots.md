# 装在哪：两个根的论证

**搬运**：本文件每一段都是从 [`../skill-spec.md`](../skill-spec.md) 搬出来的**原文**，一个字没改；判据留在主文件，这里只放「为什么」。

### 为什么认 `~/.agents/skills`（#4，2026-11-23）

`npx -y skills add <owner>/<repo> -g` 把 skill 装到 `~/.agents/skills`，那是 npm 生态里
大家共用的位置。不认它的代价是「用户在别处装过的东西 legion 看不见」—— 而他要做的
补救是往 `~/.legion/skills` 再搬一份，两份就一定会漂。


### 为什么允许嵌套（而且**必须**往下扫两层）

`~/.agents/skills` 里的 `daisyui` 是嵌套结构：

```
daisyui/SKILL.md            ← 父
  daisyui/usage/SKILL.md    ← 子（还有 colors / config / install）
```

2026-11-23 实测：**只扫一层拿 14 本，扫两层 18 本**。漏的 4 本**不报任何错** ——
表现是「npx 明明装了，面板里就是少几本」。


### 为什么 legion 自己那个根不分组

**为什么 legion 自己那个根**不分组：分组会引入「这本属于哪一组」的日常决策成本，而
manifest 里本来就有名字。真要分类，靠名字前缀（`gitea-ops` / `gitea-pr-loop`）。
生态根不一样：那是**别人已经铺好的结构**，重排它等于维护一个别人的目录。

## 身份 vs 产出：为什么放 `~/.legion` 而不是 `legion_home`

判据是本仓自己的「**身份 vs 产出**」（`paths.rs` 文件头）：

| 树 | 是什么 |
|---|---|
| `~/.legion` | 这个 agent **是谁**（人格 / 记忆 / 装进来的东西） |
| `legion_home` | 这个 agent **干了什么**（产出区，丢了不心疼） |

skill 是从踩坑里长出来的知识，丢了要人天重写 ⇒ **它是身份，不是产出**。
