# skill spec —— legion 的「工具书」标准

<!-- doc-budget: 210 lines, 40/section -->

> 定的是**判据**，不是踩坑日记。每条都写「不做会怎样」。
> 实现见 `crates/legion-core/src/sensing.rs`（`SkillSource` / `SkillSensor`）。

## 0. 一句话

**`~/.legion/skills/<名字>/SKILL.md` 里躺着怎么做一件事的知识；感知块只给「名字 + 首句」，
agent 要细节时自己 `read`。**

---

## 1. 目录布局

```
~/.legion/skills/<skill-name>/
├── SKILL.md          ← 唯一必需（frontmatter: name + description）
├── scripts/          ← 可执行代码，当黑盒调，不读源码
├── references/       ← 按需加载的文档
└── assets/           ← 产物素材
```

**判据**：`SKILL.md` 必须是**唯一入口**。不做 ⇒ agent 拿到一个目录不知道先看哪个文件，
只能挨个读，那等于没有清单。

⚠️ **本文与 `docs/skill-spec/` 同名并列**（文件 + 目录）—— 目录里放的是从本文搬出去的**论证**和**样例**。

## 2. 装在哪：两个根（`~/.legion/skills` + `~/.agents/skills`）

| 根 | 谁装的 | 标题里的标签 | 允许嵌套 |
|---|---|---|---|
| `~/.legion/skills`（`Roots::skills()`） | legion 自己（agent 自己搜完放进来也算） | 无（就写 `skills`） | 是（今天 0 层） |
| `~/.agents/skills`（`paths::agents_skills_root()`） | `npx skills add … -g` 或别的 agent 工具 | `ecosystem` | **是（必须）** |

**不许别处拼路径** —— 两个根各有一个 `paths.rs` 里的函数。仓库里**没有** skill 副本：`~/.legion/skills` 是唯一真相源（仓库里那份 `.ides/` 2026-12-16 删了，别再也建一份）。

> 为什么认生态架、为什么**必须**扫两层、为什么 legion 那个根不分组 —— 论证见 [`skill-spec/roots.md`](skill-spec/roots.md)。

**两个根都用 `max_depth = 2`**（`SkillRoot::primary` / `::ecosystem` 里写死）；
`.` 开头的目录（`.git` / `.next`）不往下走。

**判据**：深度是**根级参数**，不是「主根单层、生态根两层」两套规则 ——
两套规则意味着换根时要记得改哪一套，而这种「记得」迟早会忘。

### 为什么在 `~/.legion` 而不是 `legion_home`

> 「身份 vs 产出」那张表见 [`skill-spec/roots.md`](skill-spec/roots.md)。

**判据**：卸载 legion 时 `~/.legion` 不删。skill 放错树 ⇒ 用户重装后 43 本工具书全没了，
而他不会知道是「因为放在了产出区」。

### 代价：一份共享 = 全平台缓存耦合

根在身份树里，而身份树是 `~/.legion` **全局一份**（不按 agent 分）⇒ 全平台**所有 agent 共享同一份
清单**。任何 agent 增删一本，**所有** agent 的 perception 都变 —— 从 skills 那一段起的
prompt cache 前缀**全部失效一次**。

2026-11-22 实测付过一次：alex 在 macOS 往根里加一本探针验证 sensor，其他 agent 各自白付一次前缀重建。

不改 per-agent 目录 —— 那是 §2 拒掉的「5 份副本 = 5 个漂移源」。
代价记在这里：**改 skill 是一个跨 agent 的操作**，跟改自己的备忘不是一个量级，别顺手加。

## 3. 激活语义（没有「激活」这个事件）

三段，各付各的：

| 阶段 | 付什么 | 谁做 |
|---|---|---|
| 常驻 | 名字 + 首句（43 本 ≈ 4.4K 字符） | `SkillSensor`，每轮渲染 |
| 命中 | 0（agent 自己判断要不要读） | agent |
| 读取 | 那本正文（建议 < 500 行） | `read` 工具 |

⭐ **不注入正文、不做 `${SKILL_DIR}` 替换、不扫 `scripts/` 列绝对路径。**

**判据**：正文进上下文 ⇒ 43 本全注入就是几十万字符/轮，且细节根本用不上。
而替换需要一个「正文交给我们」的环节 —— 在我们的架构里**没有那个环节**（`read` 是通用工具）。

清单必须给**根**（否则 agent 知道名字也不知道去哪读）；每行**不给**路径
（根 + 名字拼得出来，重复 43 次 = 每轮白付 ~2000 字符）。

## 4. `description` 规范（**本版靠人工 review**）

```yaml
---
name: gitea-pr-loop
description: 第一句必须自己说完整：干什么 + 什么时候用。后面可以补细节。
---
```

规则：

| # | 规则 | 谁校验 |
|---|---|---|
| 4.1 | `description` 必填 | **机器**：缺 ⇒ 仍列出，行尾标「（SKILL.md 没写 description）」+ warn |
| 4.2 | 第一句**自己说完整**（不看正文也知道这本事干嘛的） | 人工 review |
| 4.3 | 第一句 **≤ 40 字** | **本版不校验**，见下 |
| 4.4 | `description` **不许抄正文目录** | 人工 review（机器判不了：判定「这是目录摘要」要语义）|

⚠️ **4.3 本版不做机器校验**（2026-11-22 定，推翻 #764 判据 3 的「进校验器」）。

> 为什么不做机器校验（四行事实数据）见 [`skill-spec/rationale.md`](skill-spec/rationale.md)。

**40 字仍然是目标**，只是本版不设检查。想让 32 本达标，那是回写 description 的活，不是加 lint 的活。

清单**不截断**渲染完整首句 —— 硬截断会切出「……server——agen」这种断头句，比长更糟。

⭐ **「触发词」不是一个字段。** Agent Skills 标准里**用来路由的**字段只有 `name` + `description`。
要写触发场景就写进 description 正文（`**触发场景：**要开新分支干活、要提 PR 时 load`），
sensor 取首句时自然带上。**加自定义 `triggers:` 字段 ⇒ 生态里装进来的 skill 一个都没有。**

⚠️ frontmatter 里另有两个**可见性开关**（`user-invocable` / `metadata.internal`），
它们**不参与路由**，但能让一本 skill 彻底隐身 —— 见《frontmatter 的两个可见性开关》。

**判据**：不做 4.2 ⇒ 清单里 43 行看起来都差不多，agent 只能靠名字猜，
猜错就去读错的书 —— 那清单就白做了。

**判据**：不写明「4.3 本版不校验」⇒ 下一个人照旧版判据实现一遍，
得到 32 条/轮的告警，然后因为吵把它们关掉 —— 比从没写过更差。

## 5. `name` 不可改

**名字 = 相对根的目录路径**（多层用 `/`，如 `daisyui/usage`）。改名 = 删掉重建
（一次明确的破坏性操作）。

**判据**：`AGENTS.md` 的路由表和 skill 之间的二跳都按名字指。
改名后旧引用静默失效 —— 而失效的样子是「文档写着有，实际没有」。

⚠️ **frontmatter 里的 `name:` 不再参与显示**（#4，2026-11-23）。原因不是好看坏看：

感知块标题里那句 `read <根>/<名字>/SKILL.md` **必须对每一行都成立**。而 `name:` 跟
真实目录**可以不一致** —— 实测 `~/.agents/skills/daisyui/usage/SKILL.md` 里写的是
`name: daisyui-usage`，用 `name` 当名字拼出来的路径指向空气，**而它看起来完全正常**
（卡片插得进去、agent 去 `read` 时才算账）。

取「目录路径」之后，名字与路径**构造上就一致**。代价：43 本 legion skill 里 name 与
目录名不一致的 **0 本**（零损失）；生态架里 4 本从 `daisyui-usage` 变成 `daisyui/usage`
（层级关系反而更清楚）。

⚠️ 缺 `name:` 的本（43 里 9 本）以前靠「回落目录名」列出来，现在**本来就不读它**，
结果一样。早先规则是「缺 name ⇒ 跳过」—— 那会让 **21% 的装备对 agent 隐身，而界面上一切正常**。

## 6. 装 skill = 装可执行代码（底线）

`scripts/` 里是能在你机器上跑的东西，可能是 bash / python / node。

⚠️ **legion 不提供安装器**（2026-11-22 拍板）：装 skill 就是「agent 自己搜、自己下载、
把目录放进去」。所以这条底线要落在**用户能看见的地方**：

**判据**：新来的 skill 必须是 `ls ~/.legion/skills` **一眼能看见的顶层目录**，
不许藏进多层子目录或改名。用户偶然一看，能发现「这本不是我的」。

**例外**：作者显式声明 `user-invocable: false` / `metadata.internal: true` 时允许隐身
（见《frontmatter 的两个可见性开关》）—— 声明过的隐身有 `grep` 可查，比靠 `ls` 肉眼扫可靠。

⚠️ 这条**只管 legion 自己那个根**。生态架（`~/.agents/skills`）是别人铺的，
里面 `daisyui/usage` 那种嵌套是它的正常形态 —— 对那边我们**只读不改**。

## 7. `scripts/` 的执行约定

- `SKILL.md` 里写**相对路径**（`scripts/x.py`），agent 用清单给的根拼绝对路径
- 解释器从 `bash` 的 PATH 来（`python3` / `node` / `uv` 用户自己要有）
- **legion 不注入 PATH**

**判据**：不写相对路径而写绝对路径 ⇒ 换机器 / 换用户名全废，而报错是「文件不存在」，
看起来像「这本 skill 坏了」。

---

## 附：清单长什么样

> 渲染样例与成本实测见 [`skill-spec/listing.md`](skill-spec/listing.md)。

**段是分开的，但 sensor 是同一个** —— 中间插进 `mcp` 的话，mcp 一变就把它顶掉。

排序**按 name 升序**，多根条目**合并后统一排**（不是一组排完接下一组）——
`read_dir` 顺序跨文件系统不保证；顺序一变，从 skills 开始往后的整段 prompt cache 前缀
全部失效 —— 这个 bug 的特征是**功能完全正常，只是账单悄悄变贵**。

## 8. frontmatter 的两个可见性开关

`user-invocable` / `metadata.internal` —— **不参与路由，只决定这本 skill 存不存在**。判定只有一处
（`sensing.rs::read_skill`），感知块和 `/` 面板共用同一个结果。

| 写法 | 认吗 |
|---|---|
| `user-invocable: false` / `False` / `FALSE` / `"false"` | ✅ 隐藏（大小写不敏感，剥内联引号）|
| `user-invocable: no` / `0` / `off` | ❌ **不隐藏**（只比字符串 `false`）|
| `user-invocable: true` / **根本不写** | ❌ 不隐藏（**缺省 = 可见**）|
| `metadata:` 换行 + `  internal: true` | ✅ 隐藏 |
| `metadata: {internal: true}`（流式）| ❌ **不隐藏**（只做逐行缩进解析）|
| `metadata.internal: true`（点号扁平）| ❌ **不隐藏** |
| `internal: true`（放顶层）| ❌ **不隐藏**（必须有 `metadata:` 父键）|

⚠️ **流式 / 点号 / 顶层 internal 这三条「看起来像但不管用」的写法，失败时是静默的** —— 文件在、
目录在、`ls` 看得见，agent 和 `/` 面板都列它。作者以为「藏好了」，实际没有。

### legion 选的是**彻底隐身** —— 与 Claude 语义有别

Claude 那边 `user-invocable: false` 通常只表示「用户不能从 `/` 菜单触发」，**不影响模型使用**；
legion 是**彻底隐身**：感知块不列、`/` 面板也不列（`same_source_as_sensing` 守着两边一致）。

**这是有意的差异，不是疏漏** —— 两个消费者必须看到同一份清单，否则 agent 会去 `read` 一本
用户永远触发不了的书，而用户不知道为什么它答得出。⚠️ Claude 那边的准确定义我只到「影响 slash
command 可见性」，**没核到一手文档** —— 所以写「有别」，不写「一致」。
