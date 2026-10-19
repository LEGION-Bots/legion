# DeepSeek 商用条款：能不能拿它的 API 做产品卖给用户

> 采集：2026-10-13 · 采集人：煊 + 小月
> 一句话结论：**明文允许「集成到下游应用、服务外部终端用户」；
> 禁止的是「转售 API 能力本身」（给用户发 key 让他别处用）。
> legion 属于前者。**

⚠️ 基于此的决策（「只接 DeepSeek 一家，风险认下来」）在 [`docs/business.md`](../../business.md) §4。

---

## 1. ✅ 明文允许（Open Platform ToS 1.1）

> *"You can integrate the capabilities of the DeepSeek models into various downstream systems,
> applications, or functionalities... providing services to both **internal and external end users**."*

**→ 集成到下游应用、服务外部终端用户 = 明文允许。**

---

## 2. ❌ 禁止的是「转售 API 能力本身」（Terms of Use 3.6(4)）

> *"...copying, transferring, leasing, lending, **selling, or sub-licensing the entire or part
> of the Services**."*

**⭐ 关键区分（汉坤律所，专业表述）：**

| | 判定 |
|---|---|
| ✅ **应用集成** | "具有独立功能和具体应用场景的获准集成" ← **legion 就是这样** |
| ❌ **API 转售** | "实质上向第三方**转售或再许可 API 能力**"（如给用户发 key 让他别处用） |

**横向对比**：

| 厂商 | 措辞 |
|---|---|
| **智谱** | 明确禁止"服务中转、聚合中转" |
| **Kimi** | 禁止"账号转让出借" |
| **DeepSeek** | ⚠️ **没有这类措辞**（核实的是 Open Platform ToS，**建议自己再全文扫一遍**） |

---

## 3. 营业执照 / 账号要点

- 官方 FAQ：*"若确有线下合作协议签订需求，如**应用程序备案**或企业入库，可填工单"*
  → **它预期下游会做应用备案**，这就是正常集成场景。
- **个人 → 企业可转**：`充值` → `对公汇款` → `企业实名认证` → `去变更`
  - **不影响余额和正常使用** ✅
  - **企业 → 个人不可逆** ⚠️
  - 官方口径：个人/企业**权益上目前无区别**，但"根据合规要求，请以实际使用情况认证"

---

## 4. 参考价格（2026-10 查，有峰谷价）

| 模型 | 输入（命中） | 输入（未命中） | 输出 | 并发 |
|---|---|---|---|---|
| `deepseek-flash` | 0.02 元 | **1 元** | **4 元** | 2500 |
| `deepseek-v4-pro` | 0.15 元 | 4.5 元 | 13.5 元 | 500 |

**⭐ 峰谷价**：空闲时段 = 高峰的半价（周末全天、工作日非 9-12/14-18 为空闲）。

⚠️ **价格会变**（本文档记录时点 2026-10-13）。

---

## 5. 未核实 / 存疑

- ⚠️ **只核了 Open Platform ToS 的 1.1 和 Terms of Use 的 3.6(4) 两处**，
  **未通读全文**。真要依赖这条结论，建议全文扫一遍（`business.md` §8 待办 #3 记着这条）。
- 峰谷价的具体时段划分**未核实**（记录时只有"周末全天、工作日非 9-12/14-18"这个口径）。

---

## 6. 出处

| 文件 | 内容 |
|---|---|
| DeepSeek Open Platform Terms of Service §1.1 | 允许集成到下游应用 |
| DeepSeek Terms of Use §3.6(4) | 禁止转售 / 再许可 |
| 汉坤律所分析 | 「应用集成 vs API 转售」的区分标准 |
| DeepSeek 官方 FAQ | 工单、企业认证、个人→企业转移 |
| DeepSeek 定价页（2026-10） | 价格与并发 |
