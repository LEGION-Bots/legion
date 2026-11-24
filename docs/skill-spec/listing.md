# 清单长什么样（现状渲染样例 + 成本实测）

**搬运**：从 [`../skill-spec.md`](../skill-spec.md) 的《附：清单长什么样》搬出来的**原文**。

> ⚠️ 渲染样例是 `#765` 时期的**逐字**结果 —— 改它等于给所有用户换一次 prompt 前缀，**不许重新整理格式**。

## 附：清单长什么样

主根那一段**逐字**跟 #765 时期一样（改它就等于给所有用户换一次 prompt 前缀）：

```
skills（43 本，根 ~/.legion/skills，`read <根>/<名字>/SKILL.md`）
  - agent-data-mcp — 把「agent 想查某台服务器的数据」从 SSH 扒库/扒日志，升级成一个自托管的只读 MCP server
  - antivirus-false-positive-triage — 杀软误报排查方法论——先查共性，再查单组件嫌疑
  ...
```

生态架单独一段，**它自己的根写在它自己的标题里**（每行写一遍路径要每轮多付 ~2500 字符）：

```
skills ecosystem（18 本，根 ~/.agents/skills，`read <根>/<名字>/SKILL.md`）
  - animate — Build an animation from scratch, making the decisions in the order that determines whether it feels right
  - daisyui — Official daisyUI component-library skill for Tailwind CSS
  - daisyui/usage — Usage rules that you must use with daisyUI 5
  ...
```


### 成本（2026-11-23 实测，61 本真文件，`cargo run -p legion-core --example skill_listing`）

| 段 | 本数 | 字符 | 其中非 ASCII |
|---|---|---|---|
| `skills`（legion） | 43 | **4360** | 1819 |
| `skills ecosystem` | 18 | **1334** | 28 |
| **合计** | **61** | **5694** | 1847 |

⚠️ **口径**：这两行是同一个探针跑出来的（同一份代码、同一台机器、同一时刻）；
主根那个 4360 跟 #765 当时量的**完全一致** —— 那就是“主根渲染没变”的证据。
这里**只报字符不报 token**：不同模型分词器不一样，换一个就错一个数。

⚠️ 生态架那段 1334 字符里非 ASCII 只有 28 —— 那几本是英文 skill（remotion / daisyui / animate）。
推给中文用户时反而便宜。
