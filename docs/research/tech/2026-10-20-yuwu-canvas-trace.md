# 予物创作画布（yuwu.huapaitech.cn/canvas）技术溯源

> 采集：2026-10-20 · 采集人：阿呆
> **一句话结论：予物 = MIT 开源的「影策」（`ddcat-ai/open-ai-canvas`）的白标实例。它就是开源二创。**
> 影策自带 Agent（内核 **pi**，74 个内置 skill），不是纯编辑器。
> ⚠️ **本文件第一版结论错误，已整体重写**，错误原因见 §8 —— 那段**保留不删**，因为下一个人可能踩同一个坑。

## 出处

- 开源项目：`https://github.com/ddcat-ai/open-ai-canvas`（MIT · 1349 stars · 444 forks）
- 影策官网/演示站：`https://yingce.tv`（README 写明测试账号 `test/test123456`）
- 站点本体：`https://yuwu.huapaitech.cn/canvas/`（采集时游客模式）
- 予物官网：`https://yuwu.huapaitech.cn/NOTICE`
- 公开配置接口：`https://yuwu.huapaitech.cn/api/public/appearance`（免登录）
- updream 官网：`https://updream.cn/` / `https://updream.bilibili.com/`（前端包在 `s1.hdslb.com`）
- 二手报道：央广网 2026-04-01、太平洋科技 2026-04-01、澎湃新闻 2026-04-12、36氪 2026-06-12

---

## 1. 结论（三行说完）

| 层 | 是什么 |
|---|---|
| **予物（yuwu）** | 广州予物科技有限公司的白标部署，`brandSlug: yuwu-canvas` |
| **影策（yingce）** | MIT 开源项目，予物的代码来源 |
| **B站 updream** | **另一套独立实现，与影策无代码同源**（见 §4 反证） |

⛔ **「updream 也是影策改的」这个假设已被证伪**，证据见 §4。

---

## 2. 决定性证据：yuwu 的产物里逐字命中开源仓库

从 yuwu 线上 bundle 抓到的字符串，在开源仓库源文件里**逐字存在**：

| yuwu 线上产物里的字符串 | 开源仓库对应文件 |
|---|---|
| `yingce:canvas_store_journal` | `web/src/stores/canvas/use-canvas-store.ts` |
| `yingce:generation-asset-storage-lock` | `web/src/services/generation-asset-repository.ts` |
| `yingce.plugin/v1` | `web/src/lib/plugins/plugin-registry.ts`、`plugin-types.ts` |
| `yingce:theme_store` | `web/src/stores/use-theme-store.ts` |

**技术栈也对得上**（yuwu 的 chunk 名 vs AGENTS.md 自述）：
React 19 · Vite(Rolldown) · Ant Design(`vendor-antd`) · Tailwind · Zustand · Aceternity UI(`aceternity-motion`)

复现命令：
```bash
git clone https://github.com/ddcat-ai/open-ai-canvas.git
cd open-ai-canvas && grep -rl "yingce:canvas_store_journal" web/src
```

---

## 3. 白标配置（yuwu 的 `/api/public/appearance` 实测返回）

```json
{
  "brandName": "予物创作画布",
  "brandSlug": "yuwu-canvas",
  "skinId": "classic",
  "logoUrl": "/logo.svg",
  "footerCopyright": "© 2026 广州予物科技有限公司",
  "icpFilingNumber": "沪ICP备2026023187号",
  "canvas": {
    "agentName": "影策",          ← ⚠️ 没改
    "launcherLabel": "Agent",
    "panelTitle": "画布助手",
    "avatarType": "orb",
    "welcomeTitle": "在这里，和{agentName}让灵感，慢慢成形",
    "inputPlaceholder": "输入操作指导；用 @ 引用画布节点，用 / 或 、 引用 Skills"
  }
}
```

**⚠️ `agentName` 字段还是「影策」，没改**（API 层面的事实）。

⚠️ **但我一开始由这个推出「用户会念出口的名字没改」——这是错的，已修正。**
实测游客可见界面里 **「影策」三个字一次都没出现**（`hasYingceWord: false`），
该位置显示的是 `brandName`（「和予物创作画布聊聊创作想法」）。
⇒ **`agentName` 只在登录后的 Agent 面板才可能出现，我没验证到。**
**结论降级为：API 里这个字段没改，实际是否暴露给用户未验证。**

---

## 4. 反证：B站 updream **不是**影策改的

### 4.1 先说我原来的错误推理

第一版看到 `authVideoUrl` 指向 B站 CDN，就推「技术底座是 B站 updream」。**错了。**

看开源仓库源码，这两个 URL 是**影策自己的默认值**：

```ts
// web/src/stores/use-appearance-store.ts:19-20
authVideoUrl: "https://boss-shjd.biliapi.net/updream/aniforge/video/video_bbcb00bd-....mp4",
authVideoPosterUrl: "https://i0.hdslb.com/bfs/aitool/aniforge/image/02933f26-....jpg",

// backend/internal/app/appearance.go:48-49
defaultAppearanceVideoURL  = "https://boss-shjd.biliapi.net/updream/aniforge/video/video_bbcb00bd-....mp4"
defaultAppearancePosterURL = "https://i0.hdslb.com/bfs/aitool/aniforge/image/02933f26-....jpg"
```

这两行是 **2026-09-02 由贡献者 likeraylee 在 commit #385「feat: add configurable platform appearance」加进来的**（GitHub API 查证）。

⇒ 予物只是**没改默认值**，跟「谁是底座」无关。**我把继承的默认值当成了依赖关系。**

### 4.2 真正的反证：updream 前端与影策零重合

拉 updream 的线上入口包（`s1.hdslb.com/bfs/static/jinkela/ai-tool/assets/index-BCVuoPMJ.js`，4694 KB）全量检索：

| 检索词 | updream | 影策(yuwu) |
|---|---|---|
| `yingce` | **0** | 41 处 |
| `yingce.plugin` | **0** | 有 |
| `canvas_store_journal` | **0** | 有 |
| `plugin-registry` | **0** | 有 |
| `node-registry` | **0** | 有 |
| `skill-runtime` | **0** | 有 |
| `installGitHubSkill` | **0** | 有 |
| `aceternity` | **0** | 有 |
| `vendor-antd` | **0** | 有 |

**模块命名风格也完全不同**：

- 影策：kebab-case —— `plugin-registry` / `node-registry` / `skill-runtime` / `canvas-node-asset` / `timeline-export`
- updream：PascalCase + 不同领域词 —— `ModelOrderSettings` / `CanvasPage` / `AiChat` / `SkillStudioPage` / `agentV2Store` / `webmcp` / `opfs-adapter` / `mediabunny-mp3-encoder`

**同一个代码库派生出的两套部署，不可能一个共享字符串都没有。**

⇒ **updream 是独立的另一套实现。** B站宣传口径也是「自研」（央广网/太平洋科技/澎湃均为官方口径），与代码证据一致。

### 4.3 那为什么影策的默认值指向 B站 CDN？

**未查清。** 三种可能，按可信度递减：

1. 影策作者与 updream 有人员交集（同一批人做过 updream）
2. 直接拿了 updream 的宣传片当默认占位素材
3. 其他

时间线不支持「updream 抄影策」：
- updream 对外公布 **2026-03-31**
- 影策公开仓库创建 **2026-07-22**（首个 commit：`feat(platform): 开源发布 - 初始化 Open AI Canvas`）

⚠️ **但这不能反推「影策抄 updream」** —— 仓库公开时间 ≠ 代码编写时间（影策公司 2025-05-12 注册，私有版本可能早于公开）。**方向未定，标记为未知。**

---

## 4.5 逐屏比对：予物到底改了什么（2026-10-20 实测 `yingce.tv` vs `yuwu/canvas`）

两边都是**游客模式**，同时抓 `document.body.innerText` 对比。

### 几乎逐字相同的部分

| 位置 | 影策 | 予物 |
|---|---|---|
| 左侧导航分组 | 创作 / 短剧制作 / 自由画布 · 资源与工具：技能 插件 资产与历史 | 创作 / 灵感 / 短剧 Agent / 自由画布 · 资源与工具：资产 技能 插件 创作历史 |
| 顶栏 | `影策 / 创作 · 积分 -- · 切换主题 · 游客模式` | `予物创作画布 / 创作 · 积分 -- · 切换主题 · 游客模式` |
| 对话入口 | 「和**影策**聊聊创作想法」 | 「和**予物创作画布**聊聊创作想法」 |
| 副标题 | 「从一个画面、一个角色或一句话开始」 | 同句 + 「继续你的创作。」 |
| 输入区 tab | 历史对话 / 视频 / 图片 / 文本 / Agent | **完全同** |
| 输入区控件 | 参考内容 · 选择图片模型 · `1:1 · 自动 · 1` · 开始创作 | **完全同** |
| 四个快捷卡 | 生成第一个镜头（描述画面、镜头运动与光线）/ 从参考图开始（上传风格图，生成同风格画面）/ 续写故事（和 AI 讨论剧情、角色与对白）/ 引用技能增强（@技能 调用分镜、配音等专业能力） | **连副标题一字不差** |
| 灵感卡结构 | 「社区精选 · CC BY 4.0」+ 标题 + 摘要 + `@作者` | **同样的结构，同样的 CC BY 4.0 标注** |

⇒ **界面骨架、组件文案、输入区结构：完全是同一套。**

### 予物实际改动的地方

| # | 改动 | 说明 |
|---|---|---|
| 1 | **品牌替换** | brandName / logo / copyright / ICP 全走配置接口 |
| 2 | **导航改名** | 「短剧制作」→「短剧 Agent」 |
| 3 | **导航增删** | 多一个「灵感」入口；「资产与历史」拆成「资产」+「创作历史」两项 |
| 4 | **首页主区重构** | 影策是「**灵感大厅**」网格（全部 1,341 条 / 图片 558 / 视频 774 / 文本 9）；予物是「**使用这个创意**」轮播卡，每次 4 张，内容不同 |
| 5 | **去掉广告位** | 影策顶部有「🎉 用满血 MiniMax H3 模型，就来【秘塔】· 官方价 2 折」；予物**没有** |
| 6 | **访问控制** | 予物 `/canvas/inspirations/` 游客直接 **403 Forbidden**（nginx）；影策的灵感大厅游客可看 |

### 结论

用户的原话「只是换了点 UI 风格和接入了自己账号系统，其他的啥都没动」——**基本准确**。

准确的描述是：
> **同一套前端，改了品牌配置、改了导航命名、重做了首页主区、去掉了人家的推广位。**
> **输入区、快捷卡、灵感卡结构、组件文案：原封不动。**

⚠️ 一条推断（**未验证**）：影策那个「秘塔 MiniMax 2 折」广告位，说明影策项目**有商业推广位**；予物把它去掉，可能因为它是付费白标客户，也可能自己没接这个渠道。**原因不明。**

---

## 4.6 部署形态：**Docker 自托管 Web 服务，不是 exe、也不是直接跑源码**

### 4.6.1 结论

| 问 | 答 |
|---|---|
| 打包成 exe？ | ❌ **不是**。`package.json` / `*.toml` 里**零 Electron / 零 Tauri 依赖** |
| 直接源码运行？ | ⚠️ 开发模式可以（`docker-compose.dev.yml`），**生产不是** |
| 实际是什么 | ✅ **Docker Compose 部署的自托管 Web 服务**（Linux 服务器 + systemd） |

### 4.6.2 Release 资产（v1.6.8.12，实测）

```
docker-compose.deploy.yml                          4.3 KB
open-ai-canvas-host-updater-linux-amd64            6.7 MB
open-ai-canvas-host-updater-linux-arm64            6.3 MB
SHA256SUMS                                        212 B
```

⚠️ **只有 Linux，没有 Windows / macOS，没有 exe。**
⚠️ 那 6.7MB 的**不是主程序**，是 **Host Updater**（宿主机守护进程）。

### 4.6.3 六容器架构（`docker-compose.deploy.yml`）

| 容器 | 镜像 | 作用 |
|---|---|---|
| `web` | `nginx:1.27-alpine` | 托管 Vite 构建的静态前端，/api 反代到 backend |
| `backend` | Go 二进制镜像（GHCR，**固定 digest**） | API、任务 worker、权限、模型中转 |
| `yingce-agent` | `open-ai-canvas-yingce-agent`（Node） | **独立 Agent 运行时**，`MAX_CONCURRENT_SESSIONS` 默认 30 |
| `postgres` | `postgres:17-alpine` | 生产数据库 |
| `redis` | `redis:7.4-alpine` | 缓存 / 队列（appendonly） |
| `migrate` | 同 backend | 一次性迁移（`migrate-schema up`） |
| **`host-updater`** | Go 写入的**宿主机二进制** | 装 systemd，通过 **unix socket** 协调升级 |

### 4.6.4 ⭐ Host Updater 为什么存在（设计细节）

**Docker 容器自己不能重启自己** —— 容器内跑 `docker compose up` 做不到。
所以要一个**宿主机上的守护进程**，通过 `updater.sock` 接收指令，由它在外面操作 compose。

backend 通过这两个环境变量接它：
```
CANVAS_UPDATER_SOCKET=/run/open-ai-canvas-updater/updater.sock
CANVAS_UPDATER_TOKEN=<token>
```

### 4.6.5 一键部署

```bash
CANVAS_RELEASE=vX.Y.Z
curl -fsSL "https://raw.githubusercontent.com/ddcat-ai/open-ai-canvas/${CANVAS_RELEASE}/scripts/install-server-image.sh" \
  | sudo env CANVAS_IMAGE_TAG="${CANVAS_RELEASE}" REPOSITORY_REF="${CANVAS_RELEASE}" bash
```

装完默认 `http://服务器IP:3000`，之后在「系统配置 → 系统更新」里后台升级。
镜像固定为 GHCR digest（可复现部署）。

### 4.6.6 也能轻量跑

架构上支持**单机 SQLite**（README 架构图：「SQLite（本地）或 PostgreSQL + Redis（部署）」），
轻量部署不必拉全家桶。开发模式：`docker-compose.dev.yml`（web 3000 / backend 8080，热更新）。

### 4.6.7 ⚠️ 这个形态解释了四件事

1. **为什么予物能这么便宜地白标** —— 多实例是架构自带的：一套 compose，改 `.env` 换品牌，起 N 个实例
2. **为什么它是网页而不是客户端** —— 服务器部署的必然结果
3. **为什么它有广告位（秘塔 2 折）** —— Web 服务有「承载位」，改配置就能挂；桌面软件挂广告要改代码
4. **为什么它有 74 个 skill 的在线更新能力** —— 服务器端可随时更新，不用用户升级客户端

### 4.6.8 ⚠️ 它和 legion 最根本的差别（不能当模板）

| | 影策 | legion |
|---|---|---|
| 形态 | **服务器 Web 服务**（Docker） | **桌面 IDE**（Tauri） |
| 部署 | 装服务器，浏览器访问 | 装本机，双击打开 |
| 白标 | 起一套新栈 | 要重新打包 |
| **数据在哪** | **服务器** | **用户本机** |

**最后一行是决定性的** —— legion 的定位是「用户数据不动」，它天生做不到。
⇒ **它是参照，不是模板。** 学它的**商业模式**和**skill 组织方式**，不要学它的**部署形态**。

---

## 5. 影策是什么（值得当参照的地方）

### 5.1 规模

| 项 | 数据 |
|---|---|
| License | **MIT**（`Copyright (c) 2026 ddcat and Open AI Canvas contributors`） |
| 语言 | TypeScript 12.5 MB · Go 8.0 MB · CSS 2.8 MB · JavaScript 0.6 MB · Python 0.4 MB |
| commits | ~1682（GitHub API 分页查到 page=1682 是首个 commit） |
| 版本 | `VERSION` = v1.6.8.12 |
| 现状 | 活跃（最后 push 2026-10-20） |

### 5.2 架构（AGENTS.md 自述，与代码一致）

| 单元 | 技术栈 | 责任 |
|---|---|---|
| `web/` | Vite · React 19 · TS · React Router · Ant Design · Tailwind · Zustand · TanStack Query | 工作区 UI、画布交互、模型协议适配 |
| `backend/` | **Go 1.25** · Gin · GORM · SQLite/PostgreSQL · Redis | 登录、权限、业务 API、任务队列、模型中转 |
| `docs/` | Next.js · Fumadocs · MDX | 文档 |
| `yingce-agent/` | Node（`server.mjs`） | 独立 Agent 服务 |
| `plugin-packages/` | — | 插件包 |

### 5.3 Agent 是真的，内核是 **pi**

```
backend/agent-runtime/pi/package.json
  name: @yingce/pi-agent-runtime
  deps:
    @earendil-works/pi-ai            0.87.1
    @earendil-works/pi-coding-agent  0.87.1
    typebox                          1.3.27
    undici                           7.28.0
```

⭐ **pi 就是 Proma 用的那个内核**（Mario Zechner 的 pi-mono）。这是第二个用它做产品的案例。

### 5.4 74 个内置 Skill

`backend/builtin/` 下 74 个目录，全是影视创作向的成品工作流：

```
一镜到底短剧流水线 / 三幕式短剧工厂 / 一图成片-电影广告全能导演 /
ai演员微表情导演 / seedance-提示词工程 / 二维动画线稿批量上色 /
世界观美术设定 / 人像捏脸导演 / ai-表演实验室 / ...
```

**这是它最有价值的部分** —— 不是 UI，是把「怎么拍」沉淀成可复用的 skill 目录（每个含 `cards/` `scenes/` 等结构化文件）。

---

## 6. ⚠️ 合规观察（只记事实，不下法律判断）

MIT 许可证要求：*"The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software."*

**实测：**

| 检查点 | 结果 |
|---|---|
| `yuwu/canvas/index.html` 里的 `ddcat` / `Open AI Canvas` / `MIT` / `Copyright` | **全部无** |
| 抽查 4 个主 chunk（index / application / vendor-react / builtin） | **全部无任何版权声明** |
| `https://yuwu.huapaitech.cn/canvas/NOTICE` | 返回 SPA 的 index.html（3516 chars），**无真实 NOTICE 文件** |
| `https://yuwu.huapaitech.cn/canvas/LICENSE` | 同上，返回 SPA |

⚠️ **注意几点，别过度解读：**
- 影策自己的构建也可能 strip 注释，所以「产物里没有」不能直接等同「没保留声明」
- 前端产物是否算 MIT 意义上的 "copy"，本身有争议
- 仓库侧（如果他们把源码也部署了）可能保留了 LICENSE

**事实层面站得住的说法只有一句：在予物对外的 Web 产物里，没找到 MIT 要求的版权声明。**

---

## 7. 对 legion 的参照价值

| 做法 | 值不值得学 |
|---|---|
| **白标参数化**（brandName / brandSlug / skinId / logoUrl / footerCopyright / icpFilingNumber 全走配置接口） | ⭐⭐ 要做多客户就该这么做 |
| ⚠️ **但 agentName 没改** | 反面提醒：白标要改「用户会念出口的名字」，不是只改 logo |
| **74 个内置 skill 目录化**（影视创作工作流沉淀成文件） | ⭐⭐ 这才是护城河，UI 谁都能抄 |
| **Agent 内核用 pi 而不是自研** | ⭐ 与 Proma 同款；验证「不造轮子」在 agent 层也成立 |
| **Go 后端 + SQLite/PG 双支持** | 单机易部署，规模化可换 PG |
| **插件协议带版本**（`yingce.plugin/v1` → `v2`） | ⭐ 一开始留版本位 |
| **插件用 VS Code 式 `contributes`** | 成熟模型，不自造 |
| **素材合规五件套**（name/repository/revision/license/notice，精确到 commit hash） | ⭐⭐ 直接抄格式 |
| **`canvas_store_journal`**（画布状态 + 日志双写，崩溃恢复） | 值得借鉴 |
| **生成任务跨 realm 锁**（asset-storage-lock / artifact-commit-lock） | 防重复提交/重复扣费 |

---

## 8. ⛔ 修正记录：我第一版错在哪（保留不删）

### 第一版错误结论

> ~~「前端是 B站自研产品 updream 的白标实例，不是开源二创」~~
> ~~「三层关系：B站 updream → 影策 → 予物」~~
> ~~「`yingce`（影策）是代码内部代号 / 首个实例」~~

### 错在哪一步

我把 `yingce` 当成「某家公司的私有代号」，然后在这个前提上叠了一整套三层白标推论。

**真相是：`yingce` = 那个开源项目自己的名字。** 仓库描述第一句就是「【影策】面向 AI 影视创作的开源无限画布工作台」，homepage 就是 `yingce.tv`。

### 根因（三条，值得记）

1. **该搜 GitHub 却没搜。** 我搜的是「影策 AI 影视 工作台 予物科技」，被商业新闻噪音淹没；**从没搜过 `open-ai-canvas` 或直接在 GitHub 搜「影策」**。—— 一个开源项目，最该查的地方是它的宿主平台。
2. **把「内部代号」当成了默认解释。** 看到 `yingce:` 前缀 + 默认值「影策」，我直接推理「这是私有品牌」，**没想到它就是开源项目的名字**。
3. **在推断上叠推断。** 有了「私有品牌」的假设后，B站 CDN 就被我解释成「技术底座」，还画了三层关系图。**每一层都说得通，但地基是错的。**

### 判据（记住这句）

> **看到一个陌生 Web 应用，先搜 GitHub，再推理。**
> 中文项目尤其如此 —— 「XX 是开源的」这件事，搜索商业新闻永远搜不到，只有 GitHub 上有。

### 更具体的一条

> **`yingce:` 这种前缀出现 41 次、还带版本演进（`plugin/v1` → `v2`）—— 这不像「临时改的名字」，但也不代表它私有。开源项目同样会长这样。**
> **判据：不能从「命名自洽」推出「私有」，那两件事不相关。**

---

## 9. 未核实 / 存疑

1. **影策与 B站 updream 的关系** —— 代码指纹证明**无同源**，但为什么影策的默认素材用 B站 CDN，**未查清**
2. **updream 是否用了影策以外的开源画布** —— 只做了「与影策不重合」的验证，**没做「updream 是否基于第三方开源」的验证**
3. **广州予物科技 / 广州影策科技 / B站 三方的商业关系** —— 无公开协议或公告
4. **沪ICP备2026023187号 与 广州予物 主体不一致** —— 原因不明（白标 SaaS 常见挂靠，但**这家是否如此未核实**）
5. **予物 vs 影策的版本差** —— 予物线上是哪个版本的影策，未比对（chunk hash 因构建环境不同无法直接对）
6. **MIT 声明缺失是否构成违约** —— 只记录「没找到」，**不作法律判断**

---

## 10. 复现命令

```bash
# ① 克隆开源项目（约 731MB）
git clone --depth 1 https://github.com/ddcat-ai/open-ai-canvas.git /tmp/oac

# ② 验证 yuwu 与它同源（决定性）
cd /tmp/oac && grep -rl "yingce:canvas_store_journal" web/src

# ③ 拿予物的白标配置
curl -s 'https://yuwu.huapaitech.cn/api/public/appearance' | python3 -m json.tool

# ④ 验证 updream 与影策不同源
curl -s 'https://updream.cn/' | python3 -c "import sys,urllib.parse,re,json; \
  d=sys.stdin.read(); m=re.search(r'var _AbConf = (\{.*?\});',d,re.S); \
  c=json.loads(m.group(1)); print(urllib.parse.unquote(list(c['versions'].values())[0]['content'])[:200])"
# 取到 s1.hdslb.com 上的 index-*.js，全量 grep：yingce / plugin-registry / skill-runtime → 全 0

# ⑤ 看 Agent 内核
cat backend/agent-runtime/pi/package.json

# ⑥ 看内置 skill
ls backend/builtin/ | wc -l    # → 74
```
