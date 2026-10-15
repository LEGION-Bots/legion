# 平台权限守卫 — 参照调研

> **目的**：给 legion 的「系统级大粒度授权」找参照，省得重复发明轮子。
> **性质**：**调研 / 参照**，不是定稿。配套读 → D8（平台 vs 住户）、§4「D8 平台化待定」#8 / #10 / #12。
> **落档**：2026-10-15（小月核，煊定方向）

---

## 0. 一句话结论

**OS 隐私权限（Android runtime permission / macOS TCC）不是 legion 对的参照物。**

| | 它管的 | legion 要管的 |
|---|---|---|
| 问题 | 应用 vs **用户数据** | agent vs **能力** |
| 主语 | **用户**在授权 | **平台**在授权 |
| 保护对象 | 通讯录 / 相册 / 相机 | shell / 文件 / 跨房间 / 外部通信 |

粒度不同、主体不同、被保护对象不同。硬搬 OS 那套，拿到的只会是「弹窗设计」经验，拿不到真正需要的「角色–能力映射」经验。

**真正结构同构的是四家「应用级 ACL」**（第 1 节）。

---

## 1. 四家参照对照

| 参照物 | 结构 | 关键性质 | 对 legion 对应 |
|---|---|---|---|
| **Tauri v2 capability** | 窗口 / webview → 权限集合 | 默认全拒、逐条放行；**构建时生成、运行时校验** | **agent / 房间 → 工具集合**（最贴近） |
| **AppContainer capability**（Win32 App Isolation） | manifest 声明 → 访问受保护对象 | **声明式**，运行时不能自己加 | capability 必须落成静态声明，不能由 agent 运行时自授 |
| **Android UID 隔离** | 每个 app 一个 UID | 进程天然不共享，**默认不可见**而非靠信任 | agent 之间**默认不可见**（对齐 §4 #8 横向边界） |
| **ACP**（Application Capability Profiler） | 先低权限跑「学习模式」，记录实际需要的能力 → 生成 manifest | **观察制，非申报制** | 粗粒度授权表的初始值怎么来（见 §5-C） |

> ACP 原文语义：*instead of failing access if the capability is not present, allows access and **logs** additional capabilities required.*
> —— 不拒绝、只记录。这条对 legion 直接可用。

---

## 2. Windows 现状：**有半层，且三周前刚开始补**

| 层 | 是什么 | 对传统桌面应用（Win32 / Tauri 的 NSIS·MSI 包） |
|---|---|---|
| **隐私设置**（Win10 起） | 相机 / 麦克风 / 位置开关 | **只有全局开关**「允许桌面应用访问相机」——**不能按 app 单独控制**；微软文档自认**即使关掉，桌面应用可能仍能访问** |
| **UWP / MSIX** | per-app 开关 | ✅ 有，粒度细 |
| **Win32 App Isolation**（2023 预览） | AppContainer + capability 声明 + 运行时同意弹窗 | ✅ 唯一像 TCC 的机制，**但要求 MSIX 打包 + 主动适配** → Tauri 的 `.exe` / MSI 上不了这趟车 |

**关键时间线**：**2026-09-23（三周前）**，微软才在 Windows Insider **Experimental** 频道开始给**桌面应用**做 app-by-app 的相机 / 麦克风 / 位置控制（原文：*newly installed apps will ask the first time*）。**这就是 TCC 的机制，Windows 在补课，尚未 GA。**

**另一条设计分岔（值得记）**：微软官方博客写明原则 —— *security decisions are **not delegated to end-users via cryptic security prompts***。**和 Apple 信用户弹窗的路子正相反。**

> ⚠️ 结论：**Windows 上 OS 级拿不到，但 legion 要的东西本来就不需要 OS 配合** —— 见 §4。

---

## 3. Tauri v2 ACL：**有守卫，但只管一层**

v2 确实有权限守卫（取代 v1 allowlist）：`permission`（命令开关）/ `scope`（参数校验）/ `capability`（绑到窗口或 webview）。默认全拒、逐条放行。

但官方安全文档有一节 **What does it not protect against?**，原文：

> - Malicious or insecure Rust code
> - Incorrect scope checks in the command implementation
> - **Intentional bypasses from Rust code**
> - **Basically anything which was written in the rust core of an application**

**它只管一条线：`webview → IPC → command`。** Rust 侧内部怎么调、调什么，它一概不管——防的是「前端被注入恶意脚本后乱调后端」。

### 3.1 legion 现状

`crates/legion-webui/src-tauri/capabilities/default.json` 只有一行：

```json
"permissions": ["core:default"]
```

脚手架默认值，**等于没配**。

### 3.2 ⭐ 关键错配（这是本节的重点）

| | Tauri ACL 管 | legion 要展示的 |
|---|---|---|
| 主体 | 前端 webview | **agent** |
| 问题 | 「这个窗口能调哪些 API」 | **「agent 干了什么」** |
| 观众 | 开发者 | **用户** |

**agent 跑在 Rust 侧**（legion 复用 hermes-core 的 agent loop），它调工具**根本不经过 Tauri 的 IPC 层**，是 Rust 内部函数调用。所以 Tauri ACL 对 agent 行为 **零约束、零记录、零展示**。

**→ 挂 Tauri capability，不构成要的那个「可见性」。**

---

## 4. 两层结构：**授予时 / 执行时**（这节是主结构）

| | 细粒度层（**已有**：legion 的 tool 级授权表） | 粗粒度层（**缺**：要补的系统级那层） |
|---|---|---|
| 时机 | **执行时**判定 | **授予时**展示 / 确认 |
| 粒度 | 单个 action | **能力域**（大块） |
| 受众 | 系统（拦 + 记） | **用户**（看 + 批） |
| 频率 | 每次调用 | 极低（启用 agent 时 / 首次触达） |
| 失败语义 | 拦下来 | 提示、问一次 |

**这不是设计巧合，是 OS 们共用的两层结构：**

- Android = **manifest 声明**（安装时列在安装页）+ **runtime 权限**（动作时弹窗）
- macOS = **Entitlements**（签名声明，安装时校验）+ **TCC**（首次访问时拦）

**legion 现在只有后半（TCC 那半，且是 tool 级），缺的是前半（Entitlements 那半）。** 补上即为完整两层。

### 4.1 能力域怎么划（粗粒度）

按**能力域**划，不按动作划。现成参照正是 §2 里 Windows 隐私设置页的分类粒度：

```
文件系统（读 / 写 / 删）
命令执行（shell）
网络（出网 / 下载）
外部通信（发信 / 发帖 / 发消息）
跨 agent（读 / 写别的房间）
感知设备（截屏 / 摄像头 / 麦克风）
```

**用户看到的是这六七行开关，不是几百个 tool。**

---

## 5. 三条设计约束（倾向，待拍板）

### A. 粗粒度必须是细粒度的**上界**（可写成不变式 + 测试）

tool 级表里所有放行的动作，其所属能力域**必须**被粗粒度表覆盖。否则即是漏洞：内部放行了、系统级却没授权 —— 用户关掉「文件系统」，agent 还能写文件，**可见性当场破**。

> 这是两层结构的立身之本，也是**唯一能自动验的东西**（可直接落成一条单测）。

### B. 提醒做「**首次触达 + 常驻可见**」，别做阻断式弹窗

agent 调工具的频率**远高于**人类 App（一个任务可能几十次文件访问）。弹窗必疲劳 → 一疲劳全点「允许」→ 闸门等于没有。

建议形态：
- 某能力域**第一次被真实用到**时，UI 提示一次（「这个 agent 首次要访问你的文件系统」），之后**只记不弹**
- 主界面常驻一个对照视图：**「我允许了什么」 vs 「我实际用了什么」**

> 参照微软那条原则（§2）：**别把安全决定推给用户去点看不懂的弹窗。**

#### ⭐ 活标本：`windows-mcp` 的「控制权 UI」（2026-10-15 实测）

这是 B 条（常驻可见）在**真实产品里的完整实现**，做 computer use 时应直接借鉴。

**四个元素，三层叠加：**

| 层 | 元素 | 作用 |
|---|---|---|
| **氛围** | 屏幕四周**青蓝色光晕**（宽约 20px，向内渐变，四角略强） | 不用读，一眼感到「有人在动」 |
| **信息** | 顶部中央悬浮条：`AI is controlling this computer` + 接管快捷键 + `STOP` 按钮 | 说清：谁在动 / 怎么夺回 / 怎么叫停 |
| **通道** | **键盘快捷键** `Ctrl+Alt+Shift+Backspace` 接管 | 见下 ⭐ |

**⭐ 关键设计点：接管动作不能依赖被占用的通道。**
agent 正占用鼠标 → 用户点「接管」按钮 → 得先抢鼠标 → **悖论**。
→ **用键盘快捷键，绕开被占用的设备。** 这是很深的预设（很多第一版会写个"点击此处接管"，然后发现抢不到鼠标）。

**文案是人话，不是术语**：主语明确（AI）、动作明确（controlling）、对象明确（this computer）。且用 `controlling`（控制）而非 `connected`（已连接）—— **主动语态，承认权力关系**。

**⚠️ 实测事实：它是 DWM 合成层 overlay，只对人眼可见，程序抓不到。**
- 人眼（DWM 合成后）：✅ 看得见
- 程序（GDI `CopyFromScreen` / pillow `ImageGrab`）：❌ 抓不到（实测连拍 10 张全空，不是时序问题）

> → **这条事实本身是结论：可见性要分两条腿做。**
> `给人看的层`（光晕 / 叙事 / 状态演变）天然只对人有效；`给程序读的层`（事件日志 / 可对账）才留得下记录。
> **两者不能互相替代**（呼应 §6 两种幻觉：可见是给感受的，可查才是给判断的）。

**配套机制：`ControlStatus` 协议层红绿灯**（同一个 MCP 的另一个工具）
- `state`: `user`（用户在操作）/ `ready`（agent 可用）；`generation` 每次切换递增；`wait_seconds` 估算用户还剩多久
- 用户操作时，**除 `ControlStatus` 外所有工具调用一律被 `USER_CONTROL` 挡回**（`ControlStatus` 例外，因为它查的就是状态本身）

> → **光晕（视觉层）管「你知道我在动」，`ControlStatus`（协议层）管「我不抢你」—— 一对，两头都堵上了。**

### C. 别让 agent 申报，让平台观察（**ACP 那条**）

粗粒度表的初始值，不要问 agent「你需要什么」—— 它必然申报得**又多又假**。让它以受限模式跑，**平台记录它实际调了哪几域**，回头生成建议表给用户确认。

> **申报制会被骗，观察制不会。** 这条在微软 Win32 App Isolation 里已跑通。

---

## 6. 判据：两种「幻觉」

煊的原始定位：*「给用户安全的幻觉——我要让用户知道我是有做这个，是你允许我访问你的，而不是我偷偷的。」*

**这个幻觉有两种，只有一种站得住：**

| | A. 真实可见性 ✅ | B. 装饰性幻觉 ❌ |
|---|---|---|
| gate | 真在 agent **调用路径**上（关掉就真拦得住） | UI 上摆一排开关，agent 路径**绕开**它们 |
| 日志 | 记真发生的事，不宣称系统级隔离 | 抽样 / 延迟 / 只记展示过的 |
| 验证 | **越验证越信** | 用户一验就破（关掉开关 → 让 agent 干 → 看干不干得成） |
| 后果 | 弱安全、强可见 | **信任逆向崩塌，比不做更糟** |

**→ 要的是 A。而 A 的兑现前提，就是 §7 那个挂载点。**

---

## 7. 挂载点：gate 装 `ToolRegistry`，**不装** Tauri IPC

hermes-core 里所有工具调用都过 `ToolRegistry`（AGENTS.md §3.6 定的**唯一注册入口**）。

- agent 调 `shell` / 写文件 / 发消息 → **都过这一道** → 判定 + 记日志
- **不装前端**：前端是展示层，agent 的调用不经过它

> 一句话：**装在真实调用路径上，不是装在界面上。**

---

## 8. 未核实项 / 待拍板

**未核实**
- macOS 近期版本是否给定位权限补上了「允许一次」三选（`requestWhenInUseAuthorization` 文档对 macOS 写的是 allow/deny 两选 + In Use≡Always）
- Tauri v2 ACL 的实现细节（构建时生成 vs 运行时校验的精确边界）未逐行读源码核验

**待拍板**
1. 粗粒度**能力域**的划分（§4.1 是提议，未定）
2. 提醒**时机**：事前问（打断任务流）/ 事后显（不打断，但严格说仍是「偷偷干完了才说」）—— 倾向 **A 的弱化版：首次触达时提示但不阻断**
3. 粗粒度表**存哪**、谁改（对齐 D8「授权表只有人类能改」）
4. 与 §4 #10「委派不可传递」的咬合：粗粒度授权是否随之不可传递

---

## 附：来源

- **Apple**：`requestWhenInUseAuthorization` 文档；WWDC 隐私（TCC 两类弹窗行为：阻塞式 / 拒绝式）
- **Microsoft**：Windows 隐私设置文档；Win32 App Isolation 官方博客 + ACP 说明；2026-09-23 Insider Experimental 桌面应用 app-by-app 相机/麦克风/位置控制公告
- **Tauri**：官方安全文档 *What does it not protect against?*；capability / permission / scope 概念页
- （链接未逐条留档，需要时按文档名回检）
