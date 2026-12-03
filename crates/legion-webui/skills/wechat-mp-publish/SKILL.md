---
name: wechat-mp-publish
description: 要把文章排版发到微信公众号、或教用户把公众号接进来时看。文颜 MCP 的安装、两种接入方式怎么选、怎么开真浏览器陪用户走一遍并用 CDP 注入引导、主题怎么来、从素材到草稿的完整工作流、多个公众号怎么接，以及实测踩过的坑表。含每节的验证状态，没验的不许当验过说。
version: 0.3
---

# 公众号排版与发布（文颜 MCP）

> 2026-12-03 初稿。底子是当天在这台机器上的实测，不是抄 README。
> **每节标了验证状态** —— 写着 ⬜ 的段落是「文档这么说」，别对用户说成「验过了」。

## 0. 它是什么，边界在哪

`@wenyan-md/mcp`（文颜）把 Markdown 排版成微信富文本，塞进**公众号草稿箱**。

| tool | 干什么 |
|---|---|
| `publish_article` | 排版 → 上传图 → 进草稿箱，返回 `media_id` |
| `list_themes` | 列可用主题 |
| `register_theme` | 把一个 CSS（本地路径或 URL）注册成主题 |
| `remove_theme` | 删主题 |

三条边界，先记牢，别越界说话：

1. **只到草稿箱。** 群发（`freepublish`）不在它能力里。对用户永远说「存进草稿箱了」，不说「发出了」。
2. **后台能拿到 AppSecret**（号里有「开发密钥」这块）。
   **认证状态不是 `draft/add` 的门槛** —— 2026-12-03 实测：后台写着「暂未认证」，探针照样拿到 `media_id`。
   ⬜ 但未认证号上群发 / 其他接口是否受限，**没验过**，遇到再说。
3. **要 IP 白名单。** 打微信 API 的那条出口 IP 必须在后台白名单里。

---

## 1. 安装（agent 侧，一次性）

### 步骤

1. **全局装包**
   ```powershell
   npm install -g @wenyan-md/mcp
   ```
   落点（Windows）：`C:\Users\<user>\AppData\Roaming\npm\node_modules\@wenyan-md\mcp\dist\index.js`

2. **先写 secret，再装 MCP。** 在 `<profile>/secrets/` 下建两个文件（纯文本，只放值）：
   ```
   secrets/wechat_mp_app_id        ← AppID
   secrets/wechat_mp_app_secret    ← AppSecret
   ```

3. **装 MCP**（`legion_mcp action=install`，stdio）：
   ```toml
   name    = "文颜（公众号排版/发草稿）"
   transport = "stdio"
   command = "C:\\Program Files\\nodejs\\node.exe"
   args    = ["C:\\Users\\<user>\\AppData\\Roaming\\npm\\node_modules\\@wenyan-md\\mcp\\dist\\index.js"]

   [env]
   WECHAT_APP_ID     = "${secret:wechat_mp_app_id}"
   WECHAT_APP_SECRET = "${secret:wechat_mp_app_secret}"
   ```

4. **attach**：`legion_mcp action=attach id=<id>`，4 个工具立刻进 schema，同一轮可用。

5. **验证装好了**：`list_themes`。返回 8 套主题（default / orangeheart / rainbow / lapis / pie / maize / purple / phycat）就是通了。

### 安装坑

| 症状 | 真因 | 解法 |
|---|---|---|
| 握手失败 `npx: program not found` | Windows 下起 `npx` 找不到 | **别用 npx**，写 node 绝对路径 + `dist/index.js` |
| install 说失败、配置根本没写盘 | `${secret:x}` 引用的 secret 文件**不存在**，展开失败 | 先建 secret 文件，再 install |
| 工具不见 | 装了但没 attach | `attach`，不是 enable |
| 装了旧版 | 包更新过 | `npm i -g` 后在 `legion_mcp action=restart` |

---

## 2. 用户引导：怎么把公众号接进来

> 这一段是**说给用户听的**。有截图就贴图，别光念步骤。

### 两种方式，先让用户选

| | **A. AppSecret 接口直连**（推荐） | **B. 登录态浏览器代驾** |
|---|---|---|
| 前提 | 后台能拿 AppSecret（认证与否不影响 draft/add） | 有个能登录后台的浏览器 |
| 稳定性 | 高，接口级，可进 CI | 低，后台改版就得修 |
| 能力 | 排版 / 上传图 / 存草稿 | 模拟人粘贴富文本再点存 |
| 适合 | **默认选这个** | 号里根本找不到「开发密钥」时的兜底 |

选 A 的理由一句话：**B 能跑但不值得跑** —— 它把「微信改个后台布局」变成你的故障源。

### 陪用户走一遍：开真窗口 + CDP 注入引导

用户找不到菜单位置的时候，**别念步骤，把浏览器打开给他看**。
这条对「首次接入」特别有效 —— 他不用在一堆菜单里猜，屏幕上有个箭头指着。

#### ① 开一个真窗口

```
legion_browser  open  url=https://developers.weixin.qq.com/  visible=true
```

- `visible: true` 才弹真窗口。**不传是默认无头的，用户什么也看不见** —— 这是最容易踩的一下。
- **profile 是持久的**：实测关掉浏览器再 `open`，登录态还在（同一 profile 目录）。扫码一次能管很久。
- 单会话：再 `open` 会关掉旧的；`close` 会关掉用户正在操作的那个窗口。
  **用户接手期间别 close，也别同时用 CDP 去点** —— 两边抢同一页面会停在中间状态。

自证「真的是可见窗口」，返回值不算判据：

```powershell
# 1) 进程命令行里没有 --headless
Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Select-Object ProcessId, CommandLine
# 2) 有可见顶层窗口（EnumWindows + IsWindowVisible）
```

#### ② 注入引导元素

页面是别人的，我们只能盖一层。往 `document.body` 追加 `position: fixed` + `z-index` 顶格的节点：

```js
const r = target.getBoundingClientRect();
const ring = document.createElement('div');
ring.style.cssText = `position:fixed;left:${r.left-8}px;top:${r.top-8}px;`
  + `width:${r.width+16}px;height:${r.height+16}px;`
  + `border:3px solid #07c160;border-radius:12px;`
  + `z-index:2147483647;pointer-events:none;`;   // ← 必须 none，不然挡住用户的点击
const tip = document.createElement('div');
tip.style.cssText = `position:fixed;left:${r.left-240}px;top:${r.top}px;width:230px;`
  + `z-index:2147483647;pointer-events:none;background:#07c160;color:#fff;`
  + `font:600 14px/1.5 system-ui;padding:10px 14px;border-radius:10px;`;
tip.textContent = '这一步点这里';
document.body.append(ring, tip);
```

**三条实测出来的纪律。**

**纪律一：知道注入什么时候会没。**

| 页面变化 | 注入还在吗 | 实测 |
|---|---|---|
| SPA / React 内部重渲染 | 在 | 存活 9.6 秒读回仍在 |
| 整页导航、刷新 | **没了** | `window` 上挂的变量也变 null，JS 上下文重置 |

⇒ **每次整页跳转后重新注入**。注入一次不代表一劳永逸。

**纪律二：定位别猜，注入完必须截图自证。**

实测踩了三次，一次比一次隐蔽：

- 按文字找容器 → 抓到一个**覆盖整页**的根容器（1222×966），环画在屏幕边上
- 按「方形、边长 ≥ 120」找二维码 → **一个都没有**，二维码不在 `canvas` / `img` 里
- 社区那个登录二维码在**跨域 iframe**（`open.weixin.qq.com/connect/qrconnect`）里 → **注入不进去**，这条路根本走不通

⇒ 别把准确性押在「精确框住某个元素」上。优先做成**不依赖精确坐标的形态**：
屏幕一角或侧边的步骤卡，文案里说清「点右上角」「扫中间这个码」。

**纪律三：绝不能压住用户必须点的东西。**

第一版我的提示条正好盖住「我已阅读并同意《…服务协议》」那一行 —— 而**那一步用户必须先勾选才能登录**。
引导把路堵了，比没有引导更糟。

注完必须跑覆盖检查，`blocked` 必须是 0，否则挪位置：

```js
const t = tip.getBoundingClientRect();
const blocked = [...document.querySelectorAll('a,button,input,[role=button]')]
  .filter(e => {
    const r = e.getBoundingClientRect();
    return r.width > 0 && !(t.right <= r.left || t.left >= r.right || t.bottom <= r.top || t.top >= r.bottom);
  });
```

> [!WARNING]
> **指错位置比不引导更糟。** 我给右上角「登录」按钮画了个环，结果页面自己弹出了二维码弹窗 ——
> 用户的注意力被引到一个已经不需要点的地方。
> 固定动作：**注入 → 截图 → 自己看一眼 → 不对就撤掉重来**。别注入完就宣布完事。

#### ③ 指引到哪一步为止

能自己干的别让用户干。浏览器在我手上、登录态在我 profile 里：

| 环节 | 谁做 |
|---|---|
| **扫码** | **只能用户**（手机在他手里） |
| 确认进对了号 | 用户看一眼（多号时才需要） |
| 找菜单 / 点「基础信息」/ 翻到「开发密钥」/ 点「查看」 | 我来点 |
| 抄 AppSecret | 我从 DOM 或接口直接取，**不用人眼抄 32 位** |

⇒ 用户真正要动手的只有**扫码**。其余环节还让他点，是浪费他时间，也在给抄错机会。

### 方案 A：完整步骤（照着念给用户）

**A-0 让用户先登录开发者平台**

> **https://developers.weixin.qq.com/** —— 让用户用公众号绑定的管理员微信扫码登录。

最好用上一节的「陪跑」方式打开：我开真窗口 + 注入引导，用户只需要**扫码**。
纯文字也行，但得接受用户在菜单里找路。

不是老的 `mp.weixin.qq.com` 后台。**两边的界面和菜单名完全不同**（2026-12-03 截图证实），
照着老后台的路径找不到东西。

**A-1 从「我的业务」里找到自己的公众号**

登录后是「微信开发者平台」首页 → 工具箱 → **我的业务** 那张计数网格。
里面一格是「公众号 1」—— 点它进这个号。

![从我的业务里点公众号](assets/step-a0-login.png)

> [!TIP]
> 用户有几个号就有几行、或要下拉切换（左上「我的业务与服务」）。**让他先确认进的是要发的那个号** ——
> AppID 和后面的白名单都是按号走的，进错号填错地方，报错一模一样。

**A-2 拿 AppID / AppSecret**

进号后路径：**基础信息**（默认页）→ 往下找 **开发密钥**。

| 字段 | 怎么拿 |
|---|---|
| AppID | 页面上直接显示，复制 |
| AppSecret | 点「查看」→ 弹窗 → **截图或复制，发给 agent** |

![开发密钥：点查看拿 AppSecret](assets/step-a1-appsecret.png)

> [!IMPORTANT]
> **别让用户自己手打。** 32 位十六进制肉眼抄必错，而且他看不到你这边报什么错。

按可靠性排三个法子：

1. **浏览器陪跑（上面那节）** —— 我自己点「查看」，自己从 DOM / 接口取。**最准，不用用户参与**
2. 用户**截图**或复制粘贴
3. 用户念给我听 —— 最后一个选项，必错

> 顺带一句：AppSecret 是能操作这个号的钥匙，走聊天发过来是用户自己的选择；agent 侧的责任是
> **只落在 `secrets/` 文件里**，不进消息回显、不进日志、不进 git。

**A-3 加 IP 白名单（最卡人的一步）**

同一页的 **开发密钥** 表里有「**API IP白名单**」→ 点「编辑」→ 弹窗「设置 API IP 白名单」→ 填 IP →「确定」。

![设置 API IP 白名单的弹窗](assets/step-a2-whitelist.png)

- 多个 IP 用**逗号**分隔，形如 `203.0.113.10, 198.51.100.25`
  （RFC 5737 保留的文档用地址，永远不可能是真实 IP——照抄照填一定失败）
- 只有白名单里的机器才能调接口 —— 这台电脑不在里面，一切请求都是 40164

> [!IMPORTANT]
> 别拿「查 IP 的网站」看到的地址去填。机器可能有多条出口：浏览器走代理，命令行工具走家宽直连。
> 实测遇到过的典型形状：微信 API 走的是家宽直连那条（运营商 IP 段），而 `api.ipify.org` 报的是代理出口那条（境外段），
> 两个地址毫无关系。**填错白搭，报错跟没填一模一样。**

怎么查对的那条：直接看微信返回的错误 ——
```
errcode=40164  invalid ip 203.0.113.10, not in whitelist
```
**它把该加的 IP 写在报错里**，抄这个，别猜。

所以正确顺序是：**先跑一次探针（A-4）→ 拿报错里那个 IP → 回来填白名单**。比「先查 IP 网站再猜」少错一次。

**A-4 存进 secrets，重启 MCP**

见 §1 第 2、3 步。凭据只落 secret 文件，**不进配置、不进聊天记录、不进 git**。

**A-5 探针验证**

发一篇最小文章（见 §4 的 frontmatter 模板），看返回：

| 返回 | 含义 | 下一步 |
|---|---|---|
| `media_id` 拿到 | 通了 | 去后台草稿箱看一眼，删掉探针 |
| `40164` | 凭据**有效**，只差白名单 | 回 A-3，加报错里那个 IP |
| `40125` | AppSecret 不对 | 重拿 Secret（按微信错误码口径，未在本机实测） |
| `48001` | 该接口无权调用 | 号类型/权限不够，走方案 B |

> `40164` 是个好消息，别被「错误」两个字骗了 —— 它证明钥匙是对的。

**A-6 带用户去看草稿在哪**

成功后别只说「存进去了」，告诉他去哪看：

`mp.weixin.qq.com` 后台（注意：发布库还是老后台）→ 左侧 **内容管理 → 草稿箱**。
卡片上就是标题 + 封面 + 更新时间。

![后台草稿箱](assets/step-a4-draft.png)

点开那篇能看到手机上真实长什么样 —— 这也是给用户验收成品最快的一眼：

![手机上看到的文章效果](assets/step-a5-article.png)

### 方案 B：登录态浏览器（兜底）

不碰接口，借用户已登录的浏览器把富文本粘进编辑器、点存草稿。
按 `logged-in-browser-automation` 那本走。**先说清它脆**：后台改版、验证码、异地登录都会断。

### 方案 A 的两个变体：本地 vs Server

| | 本地模式 | Server 模式 |
|---|---|---|
| 运行 | MCP 直接调微信 API | MCP 当客户端，云服务器代调 |
| IP 白名单 | 本机 IP，家宽会变，**变了就是 40164** | 服务器固定 IP，加一次管很久 |
| 多公众号 | 一份配置一个号（见 §2.5） | 一份配置可切多个号 |
| 何时升级 | 默认 | IP 老变 / 要管多个号 / 要进 CI |

Server 接法（客户端侧）：
```
args: ["--server", "https://api.example.com", "--api-key", "<key>"]
```
⬜ Server 模式本身（部署 + 连接）：**只读了官方文档，没在本机部署验证过**。多号在凭据层已实测，见下。

### 2.5 要接第二个号（多公众号）

一句话：**底层支持多号，但 MCP 本地模式把开关锁死了** —— 一份 MCP 配置只能用一个号。
要接第二个号有两条路，都不难，选之前先看下面三条实测。

#### 三层事实（2026-12-03 实测）

**① core 层真支持。** 凭据落在 `%APPDATA%\wenyan-md\credential.json`，形状是以 appId 为键的 map：

```json
{ "wechat": {
    "wxAAA...": { "appSecret": "...", "alias": "号甲" },
    "wxBBB...": { "appSecret": "...", "alias": "号乙" } } }
```

存两个号、按 appId 取、按 alias 取，实测全各回各的。

**② MCP 本地模式不让用。** `publish_article` 的 schema 里**有** `app_id` 参数，可你真传进去：

```text
AppID is only supported in remote client mode.
Please remove 'app_id' or run the server in remote client mode with --server <server_url>.
```

同一个调用切到 `--server` 模式，这句 throw 就不出现了（一路走到连远端失败）。
**`app_id` 只服务于 server 模式，本地模式下等于不存在。** 别照着 schema 以为能按号选。

**③ 缓存不会串号，但切号没缓存。** 这是多号最该担心的点（微信侧串了 token 就发错号 / 40001），实测两样分开：

| 缓存 | 隔离方式 | 后果 |
|---|---|---|
| `token.json` | 盘上只有一份，但 `isValid()` 会比对 `cache.appid === appid` | **不串号**；代价是切号必重新取 token |
| `upload-cache.json` | 键是 `<md5>:<appId>` | 同一张图两个号各存各的 `media_id` |

#### 两条路

| 路 | 做法 | 代价 |
|---|---|---|
| **多开实例**（默认走这条） | 再加一份 `wenyan2.toml`，env 换第二个号的凭据 | 工具名分家（形如 `mcp_rush_wenyan2__publish_article`），发稿要认准调哪个 |
| **Server 模式** | 部署到固定 IP，远端 `credential.json` 塞多号，本地 `--server` + `--api-key` | 一次配好能任意切号，顺手解掉家宽 IP 漂移；但要在云上部署 |

只有一个号的时候**别动**。多开就是二十行配置的事，等真有第二个号再动，不用提前设计。

#### 坑

- **工具名分家了，调错号比报错难发现。** 多个 wenyan 实例挂上后 `publish_article` 不再唯一，发错号的症状是「稿子进了另一个号的草稿箱」—— 不会报错，只看标题看不出来。发完必须回读**那篇稿子所在的号**。
- **`alias` 是 core 层的概念，MCP 层没暴露。** `getWechatCredential(appIdOrAlias)` 确实能按名字取，但 `publish_article` 只收 `app_id`，且只在 server 模式生效；server 端认不认 alias ⬜ 没验过。别指望 `app_id="号乙"`。
- **凭据别写进 toml 明文。** 用 `${secret:...}`，两个实例的 secret 名字分开取，别复用同一个。
- **切号后第一次发稿会慢一点**（重新取 token），不是卡住。

---

## 3. 主题：样式从哪来

先 `list_themes` 看现成的。8 套内置主题够用就先别造，**造主题的成本在人不在技术**。

### 路线一：用户给参考，我做成主题

用户丢来一张截图 / 一篇他觉得好看的文章 / 一个 CSS 链接 → 我提炼成一套 CSS → `register_theme` 上传。

提炼什么（只抓这几样，别贪）：
- **主色 + 强调色**（行内代码、链接、引用条用的那个颜色）
- **正文**：字体栈、字号、行高、段间距
- **标题**：h2 有没有左侧色条 / 底线 / 序号
- **引用块**：左边框还是整块底色
- **代码块**：浅底还是深底
- **表格**：斑马纹 / 只有横线

### 路线二：跟她一起设计

不给她一堆选项，直接问三句：
1. 想要什么调性 —— 冷静理性 / 温暖可亲 / 锐利技术？
2. 正文想不想用宋体（宋体偏文学，黑体偏工具）
3. 有没有品牌色，给我一个色值

拿到答案先出一版**只调颜色和标题样式**的最小主题，发一篇探针让她看真效果，再迭代。**别一上来做全套**。

### 注册

```
register_theme(name="我的主题", path="C:\\...\\my-theme.css")  # 也支持 URL
```
主题名之后就能当 `theme_id` 用。

⬜ `register_theme` / `remove_theme`：**本机没实测**。第一次用的时候当探针跑，别对用户说「肯定能上」。
⚠️ 微信只认它自己支持的标签和行内样式，外链 CSS 选择器能力有限 —— 复杂布局（绝对定位、flex）进公众号会被吃掉，别设计靠布局的主题。

---

## 4. 发布工作流（核心）

**铁律：用户不点头，不发。** 草稿是安全区，发布是动作，两件事分开问。

```text
① 收素材      用户给的东西先盘清楚，缺什么当场问
② 定主题      有现成的用现成的，没有走 §3
③ 写稿        Markdown + frontmatter，图放本地
④ 预览        回读真 HTML，legion_show 给用户看
⑤ 等点头      ⛔ 停在这里
⑥ 发布        publish_article → 拿 media_id
⑦ 回读核实    不信「发布成功」四个字
⑧ 交付        草稿链接 / 说清下一步谁做什么
```

### ③ frontmatter 模板

```markdown
---
title: 文章标题          # 必填
cover: ./cover.png       # 可省：省了自动取正文第一张图
author: 作者
---

正文……
```

| 字段 | 验过 | 说明 |
|---|---|---|
| `title` | ✅ | 必填 |
| `cover` | ✅ | 本地路径或 URL；省了取正文首图 |
| `author` | ✅ | |
| `source_url` | ⬜ | 原文链接 |
| `type: image` | ⬜ | 小绿书（图片消息），自动从正文提图 |
| `image_list` | ⬜ | 小绿书手动指定，最多 20 张，首张即封面 |
| `need_open_comment` / `only_fans_can_comment` | ⬜ | 评论开关 |

> [!IMPORTANT]
> **正文一张图都没有、又没写 `cover` ⇒ 直接失败。**
> 微信 `draft/add` 的 `thumb_media_id` 是必填，文颜不替你编一张，会抛
> 「你必须指定一张封面图或者在正文中至少出现一张图片」。
> 发纯文字稿？要么让用户给封面，要么明说「微信要求必须有封面」。

### ④ 预览：给用户看**真的**那个

不要拿本地 md 说「大概长这样」。正确做法：

1. 先存草稿，拿到 `media_id`
2. 调微信 `draft/batchget` 回读该草稿的正文 HTML
3. 把这段 HTML 包成一个 `preview.html`，`legion_show` 开在右栏

用户看到的就是后台看到的那份。**这一步是这条工作流最值钱的地方** —— 省掉「你发了我才发现不对」的一轮。

### ⑤ 等点头：一句话问清

不说「要发布吗」。说：

> 预览在右栏。确认后我做两件事之一：
> · **A 只存草稿** —— 你自己去后台点发布
> · **B 我发** —— 需要你明确说「发」，且要确认这个号有群发权限

### ⑦ 回读核实（必做）

| 判据 | 做法 |
|---|---|
| 草稿真在 | `draft/batchget`，标题 / author / `thumb_media_id` 逐项回读 |
| 正文完整 | HTML 长度 + 表格 / 代码块 / 引用块标签还在 |
| **图是真图** | 把正文里的 `mmbiz.qpic.cn` 图**下载回来比对尺寸**，一致才算传上去了 |
| 没有残留 | 正文里不该出现本地绝对路径（`C:\...`） |

> 真正的失败长这样：接口返回成功，图在 CDN 上是个占位 / 红叉。**不信「上传成功」，去下载。**

### ⑧ 交付话术

- 「已存进草稿箱，标题 XXX，你在后台草稿箱能看到」
- 说清**没做的**：「发布/群发我没做，要动群发权限得你点头」
- 说清**残留的**：删草稿**不会**自动清素材库里的图

---

## 5. 坑表（全实测）

| 症状 | 真因 | 解法 |
|---|---|---|
| `40164 invalid ip` | 出口 IP 不在白名单 | 抄报错里那个 IP 去后台加。**不是凭据错** |
| 白名单加完还是 40164 | 加的是代理那条 IP | 查「打微信 API 的那条」，不是浏览器那条 |
| 纯文字稿发不出去 | `thumb_media_id` 必填 | 给封面，或正文塞一张图 |
| PowerShell 打出 `æ¢é-å¯å` | 终端把 UTF-8 当 Latin-1 显示 | **不是微信乱码**，换 node 打印；别去改编码 |
| 判据报「本地路径残留」但看着正常 | 正文里有 `![](body1.png)` 这样的**示例**被渲染成 code | 判据要搜**绝对路径**（`C:\` / `file://`），别裸搜文件名 |
| 传上去的图点开是空的 | 只信了接口返回 | 下载 CDN 图比尺寸 |
| 草稿删了素材还在 | 两者独立 | 提前跟用户讲 |
| 按「设置与开发 → 基本配置」找不到 AppSecret | 那是老的 `mp.weixin.qq.com` 后台 | 拿 AppSecret / 白名单去 **`developers.weixin.qq.com`** → 公众号 → 基础信息 → 开发密钥 |
| 用户把白名单加完了，探针还是 40164 | 他进错号了（多个号时左上可切换） | 让他核对页面上那串 AppID 跟 secrets 里的是不是同一个 |
| 传 `app_id` 报 `only supported in remote client mode` | 本地模式不支持按号选 | 多开一个实例，或上 server 模式（§2.5）。**不是参数写错** |
| 注入的引导条不见了 | 页面整页导航了，JS 上下文重置 | 每次跳页重新注入（§2 纪律一） |
| 引导框画到了屏幕外边 | 锚点选错，抓到了覆盖整页的根容器 | 注入后立即截图自证；别用语义文字找容器（§2 纪律二） |
| 引导条盖住了用户要点的按钮 | 没做覆盖检查 | 注完跑矩形相交检查，`blocked` 必须为 0（§2 纪律三） |
| 扫完码社区进了、平台还是未登录 | 两套登录 | 要扫两次；或者干脆由 agent 走完全程，用户只扫一次 |

## 6. 验到什么程度（别当验过说）

- ⬜ `register_theme` / `remove_theme`
- ⬜ 小绿书（`type: image` / `image_list`）
- ⬜ Server 模式（部署 + 连接）
- ✅ 多公众号的凭据存储 / 选择逻辑 / token 隔离（§2.5，探针实测）
- ✅ 真窗口模式（`visible: true`）：OS 层验过（进程无 `--headless` / 有可见顶层窗）；profile 持久化（关掉重开仍登录）
- ✅ CDP 注入引导元素：能画出来；SPA 重渲染不清掉；**整页导航会清掉**；覆盖检查与截图自证已跑
- ⬜ 引导在真业务页（基础信息 / 开发密钥 / 白名单弹窗）上的定位 —— 只验了登录页与平台首页，那些页要登录后才能到
- ⬜ 「两个真号各自发稿进各自草稿箱」—— 要第二个号的凭据，没验
- ⬜ `freepublish` 发布/群发（要碰群发权限，需用户点头才试）
- ⬜ 登录态浏览器代驾“发文”那条路（只验了“登录态能复用”，写稿存稿没走过）
- ⬜ `source_url` / 评论开关

影不影响用：**不影响主路**（写稿 → 预览 → 存草稿 → 回读）已经跑通。⬜ 的那些是「要用到那天再验」。
`✅` 多号那条只覆盖到凭据层，**不等于「两个号真发过稿」** —— 边界写在 §2.5 里。
`✅` 注入引导那条只覆盖到「能画、能活、不挡路」，**不代表每个页面的锚点都定得准** ——
错过三次（见 §2 纪律二），所以那条「必须先截图看一眼」不是建议，是硬动作。

## 附：截图位清单

`assets/` 下（**就在这本 SKILL.md 旁边**），agent 展示步骤时优先贴图，别只念字。

> [!IMPORTANT]
> `![]()` 和 `legion_show` 都要**绝对路径**，相对路径会显示成失效占位。
> 图在 `<这本 skill 所在目录>/assets/` 下 —— 根路径用感知块给的那个（每轮开头会列 `skills（N 本，根 …）`），
> 拼成 `<根>/wechat-mp-publish/assets/step-a0-login.png` 再用。

| 文件 | 哪一步 | 内容 |
|---|---|---|
| `step-a0-login.png` | A-1 | 开发者平台首页「我的业务」网格，红框圈出「公众号 1」 |
| `step-a1-appsecret.png` | A-2 | 基础信息页「开发密钥」，红字标「点击这个获取 appsecret」 |
| `step-a2-whitelist.png` | A-3 | 「设置 API IP 白名单」弹窗，红字标「把 agent 告诉你的本机出口 ip 填这里」 |
| `step-a4-draft.png` | A-6 | 老后台 内容管理 → 草稿箱，两张探针草稿 |
| `step-a5-article.png` | A-6 | 手机上打开那篇文章的真实效果（orangeheart 主题） |

⬜ 主题效果图（`step-order-theme.png`）还没有 —— 等 §3 真做出第一套自定义主题再补。
