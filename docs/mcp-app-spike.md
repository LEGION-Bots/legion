# MCP App 能力边界实测（spike）+ 感知层立项

> ⚠️⚠️ **已过期勿作依据（2026-12-19）** —— 煊拍板：**「内置 MCP App」设计废弃**。
> MCP App **一定**是外部装进来的 MCP server（`ui://` 资源）；内建能力（`doc-viewer` / `browser-cast`）
> 直接做成平台 app（Svelte 组件），不绕 MCP App。本文提到的 `legion-core/src/builtin/`、
> `McpTransport::InProcess`、秒表样本均已从代码里删除。保留只为回溯当时的想法 —— **别照它开发**。
>
> 当前阶段的调研与计划见 issue #1617。

**日期**：2026-10-30
**性质**：⚠️ **这是实验预演，不是架构设计。**
**状态**：已提 issue —— 感知层 → **#145**（`[design][perception] 感知层立项`）；
工作台验证结果 → 回填在 **#144** 的评论里。

> ⚠️ **Gitea 上才是事实源**，本文只是本地备忘 + 当时的设计草案。
> 两边冲突时以 issue 为准。

> **目的**：摸清 MCP App 到底能做啥，为将来系统化设计框架提供事实依据 ——
> **而不是想到哪写到哪打补丁。**
>
> 分支：`exp/mcp-app-workbench`（验证分支：代码允许糙，结论必须留）

---

## 为什么有这份东西

今天一口气把内置工作台从「能连上」推到「双向状态同步 + 态势感知」。
过程中每一环都是**撞出来的**，不是设计出来的 —— 这没错，但**不能拿它当架构**。

煊的原话：**「我们得先摸清 mcp app 能做啥 才能够系统化的设计框架，
而不是想到哪写到哪打补丁。」**

所以这份只干两件事：

1. **记账**：哪些能力实测通了，哪些没通/没测
2. **立项**：感知层（sensor 系统）是一个**独立系统**，不跟工作台搅在一起

---

## 一、能力边界

⚠️ **事实源不在这里** —— 实现层判据、已知缺口、未验证项都在
[`docs/mcp-app.md`](./mcp-app.md)，**别在两处维护同一份清单**。

这里只记**结论索引**（详细验证方式见那篇）：

### 已实测通（2026-10-30 当天）

| 能力 | 一句话 |
|---|---|
| 进程内 MCP server | 可行；同步阻塞 ⇒ server 必须独立线程 |
| agent 调工作台工具 | 通，状态真变（真调过，不是只看名字） |
| 沙箱渲染 UI | 通，双层 iframe，View 够不到宿主 DOM |
| 沙箱加载外网 CDN | 通（`esm.sh` 自包含包） |
| 用户点界面调 server | 通（`callServerTool`） |
| `ui/message` | 通到对话气泡（标「我」，是用户身份） |
| `ui/update-model-context` | 通到 system prompt，**慢通道 t1 真读到了** |
| 双向同步（agent 动→界面动） | 通，增量更新（实例 id 不变、次数累加） |

### 未测 / 没通

`visibility` 过滤 · `onopenlink` 过滤 · 热拔插 · 多 agent 各看各的 ·
View 尺寸协商（消息到了但没用）· 生产环境第二源

### 六条硬约束（拿到的「形状」）

1. `Transport::request` **同步阻塞** ⇒ server 必须独立线程，否则死锁
2. **必须按 id 挑响应** —— 偷懒不报错，只会让后续响应错位一格
3. **View 不接 AppBridge ⇒ 整个挂载卡死**（`await initialized` 永久挂起）
4. **agent 调工具不经过前端 Host**（Rust 直连）⇒ 双向同步要另接一条通道
5. **`ui/update-model-context` 的 content 是自由文本**，没有结构化契约
   ⇒ 逐字段 diff 只能靠启发式展开
6. **context 一直有效直到被覆盖** ⇒ 工作台关掉必须主动清，
   否则 agent 看到已不存在的界面

---

## 二、立项：感知层（sensor 系统）

### 2.1 为什么现在提

t1 实测后提两条需求，指向同一个东西：

1. **「不知道我拿到的数据是不是当下的」** —— 缺时间基准
2. **「用户操作了他没有感知」** —— 缺变化信息（`by`，见**旧版** `mcp-app.md` §8.5；已随内置 MCP App 方案作废）

第一条不是工作台的问题，是 **agent 不知道自己「现在几点」**。
legion 目前不给 agent 任何时间信息。

### 2.2 ides 那边是什么情况（核实过，**别照抄**）

⚠️ **`hermes-rs-ides/crates/hermes-perception` 里的 Sensor 机制其实不存在。**

```rust
// sensor.rs —— 全部内容
pub struct SystemInfoSensor;                       // 一个结构体，不是 trait
impl SystemInfoSensor {
    pub async fn read(&self) -> Result<String> {
        "hostname=… | ip=… | platform=… | datetime=… | tz=…"   // 一行 | 拼接
    }
}
```

- 只有 **1 个**实现，写死
- grep 全仓 `SystemInfoSensor`：只有定义 + 3 条测试，**零生产调用**
- **没有任何 `impl Sensor for` / `trait Sensor`**

`PerceptionLayer` 真正做的是**双驱动模式**（对话/待机自主）+ 消息管线 + compact，
**不是「感知信息注入器」**。

**煊的说明（关键背景）**：

> 「因为当时发现 hermes-rs-ides 的 core 层设计得太烂，完全没有 hook 点可以让感知层
> 注入进去，最终只能写死到 core 层，所以就搁置了。反正当时也没多少感知信息要写进去，
> 也没啥好扩展的。」

⇒ t1 现在看到的「16:09 星期五」是 **IDES 0.8.15 商业版**自己注入的（二进制，看不到源码），
**不是这个开源 crate 提供的**。

⇒ **好消息**：当年卡住的注入点问题现在不存在了 —— ides-core 有 `Hook` + `add_section`。
legion 不用重复那个妥协。

### 2.3 设计草案（**待讨论，不要现在就开工**）

```rust
pub trait Sensor: Send + Sync {
    fn name(&self) -> &str;
    /// 采一次，返回**按行的** k/v（不是一行拼接）
    fn read(&self) -> Result<Vec<(String, String)>>;
}
```

**为什么返回 `Vec<(k, v)>` 而不是 `String`**：按行排 ⇒ 前缀稳定 ⇒ prompt caching 友好；
哪个 sensor 变了，只有它那几行变。

**渲染成独立 section**：

```xml
<perception>
时间: 2026-10-30T16:24:11+08:00（星期五）
时区: +0800
主机: MacBook-Pro.local
平台: macos
</perception>
```

**判据（HUD 原则）**：只显示「我此刻需要知道的」，不是「所有能采到的」。

**sensor 分三档**：

| 档 | 例子 | 读的代价 | 频率 |
|---|---|---|---|
| 每轮 | 时间、时区 | ns 级 | 每轮快照 |
| 缓存 | hostname、IP、平台 | IP 要开 socket（毫秒级） | 进程内采一次复用 |
| 按需 | 电池、网络、前台应用 | 可能阻塞 | 不进 HUD，做成 tool |

⚠️ **IP 那条特别注意**：ides 的实现是 `UdpSocket::connect("8.8.8.8:80")`，
**没网时失败**（它自己 warn 了）。这种东西绝不能每轮采。

**跟态势分开**：

```
<perception>         ← 环境：我在哪、现在几点     （本轮快照，跟工作台无关）
<workbench-context>  ← 任务态：工作台长什么样     （View 上报，覆盖语义）
```

### 2.4 ⭐ 工作台态势本身也可以是 sensor

煊的判断：

> 「其实工作台态势也可以是一个工作台 sensor 搞定，不需要像现在这样 hook 注入。」

也就是说 **`WorkbenchContextHook` 不该是特殊的那个 hook** ——
它只是 `WorkbenchContextSensor`（或叫 `TaskStateSensor`），跟 `TimeSensor` / `HostSensor` 平级，
统一由 sensor manager 每轮快照一次。

⇒ 现在这条 hook 是**预演**，正式做时应该被 sensor 体系吸收。
**别在它上面加更多特殊性。**

---

## 三、遗留项（明确不做，只记录**为什么**）

| 项 | 为什么不做 |
|---|---|
| `seq` / `epoch` | t1 自己也降级了。改成「消息时刻拉」后每轮对齐真值，不存在「跳过了」。而且**现在没有时间基准，给了时间戳也判不出新旧** |
| presence（「正在编辑」） | 成本高一个量级，等真撞一次车 |
| 相对时间（「N 秒前」） | 结构性偏小（`render(now)` 的 `now` 是 hook 运行时刻，之后装配/请求/读到还有延迟）。**等感知层给了「现在」让 agent 自己减** |
| 刷新挂到「每轮开始」而非「用户发送」 | **用户消息只是驱动源之一**，之后还会有别的。需要 Rust→前端一条通道，是架构权衡 |
| `by` 走协议层 `_meta` provenance | `#738` 是「调用来源」，不是「状态污染源」，两件事。正解在 View 自报（见**旧版** `mcp-app.md` §8.5；已作废） |

---

## 四、下一步

1. **先系统化设计**（本文件 → 提成 Gitea issue）—— 不急着写代码
2. 感知层作为**独立 PR**：`trait Sensor` + manager + 2~3 个具体 sensor（时间/时区/主机）
3. 把 `WorkbenchContextHook` **收编**进 sensor 体系
4. 工作台链路补缺口时**按 `mcp-app.md` 的清单来**，别临时加补丁

---

## 五、这份文件什么时候该消失

**已提 issue**（#145）。剩下的拆除条件：

- 能力边界部分 → 已在 `docs/mcp-app.md`，不需要单独留 ✅
- 感知层部分 → **等 #145 设计定稿**，拆成 `docs/perception.md`（那时才写设计判据）
- 本文件**删掉**（它是「spike 草稿」，不是长期文档）

⚠️ **别让它变成第三份关于 MCP App 的常驻文档。**
判据：**#145 一开工（不是定稿，是开工），这份就该删。**
