# legion

**记住你的一群 AI 智能体** —— 跑在你自己电脑上的多智能体工作台

[![license](https://img.shields.io/badge/license-BUSL--1.1-blue)](./LICENSE)
[![release](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fwww.digitego.cn%2Fdownload%2Flatest.json&query=%24.version&label=release&color=orange)](https://www.digitego.cn/versions)
[![platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey)](https://www.digitego.cn/#download)
[![language](https://img.shields.io/badge/language-Rust-orange)](./Cargo.toml)

**简体中文** | [English](./README.en.md)

![legion](./crates/legion-webui/public/promo/cover-v4.png)

## legion 是什么

legion 是跑在你自己电脑上的一群 AI 智能体。每一个都记得住你——你做过的项目、走过的弯路、定下的规矩。不是每次重新开始的对话框，而是一群越用越懂你的搭档。

一个人，一支队伍。左边是你的一队伙伴，中间是对话，右边是干活的地方——文档、浏览器、3D 预览都在那里打开。

- **记得你** —— 每个智能体都是持久化的，没有「会话」这回事。你一直聊下去，它都记得。
- **在你自己的电脑上** —— 对话、项目和记忆存在本机，断网也能翻。
- **能动手** —— 开文件、跑命令，有自己的浏览器，能接你自己的 MCP 工具。
- **是一队人** —— 总协调把活分给合适的伙伴；待办、闹钟、消息都在这一个窗口里。

## 为什么这样设计

大多数 agent 把聊天记录当作记忆的主体。legion 把关系倒了过来：**自传体记忆常驻上下文，聊天记录退到外面、需要时再查。**

- 每个 agent 都有一套从自己视角写的**自传体记忆**，每一轮重建上下文时都在。
- 最近 10 轮原始对话是一根**细锚** —— 保住指代细节，又不让整段历史压垮上下文。
- 更早的聊天记录**不默认加载**，要的时候 agent 自己去搜，就像搜 git 历史。
- agent 之间**不共享记忆** —— 共享的知识只放在带作者和时间戳的外部产物里：git 历史、issue 评论、代码注释。

这套架构下，legion 已经开发它自己两个多月。全文：《[我们不再把聊天记录当作事实来源](./docs/why-legion.md)》（[English](./docs/why-legion.en.md)）

## 能做什么

| | |
|---|---|
| **开箱即用** | 安装包就是全部。没有要另外下载的运行时或插件——装完，就是一个能用的 legion。 |
| **每个 agent 都记得你** | 每个 agent 都是持久化的。没有 session 这回事——你一直跟他聊就行，他什么都记得。 |
| **待办 · 闹钟** | 任务、日程、闹钟都在一处。智能体可以定时唤醒自己，把日常的事按点处理掉。 |
| **电脑操作** | 它能直接操作你的电脑干活——开文件、跑命令、把事收尾。 |
| **每个 agent 一个浏览器** | 每个 agent 有自己的专属浏览器。帮你填表单、查资料、上网冲浪，互不打扰。 |
| **连接器广场** | 在广场里点一下，就把你的服务接上。日历、邮箱、仓库——或者你自己的 MCP。 |
| **人机协同** | legion 的每一项功能，agent 都能操作。你看着它做，也可以随时自己上手。 |

## 下载

Windows · macOS · Linux 三平台安装包，都在官网下载区：

**https://www.digitego.cn/#download**

- 客户端永久免费。平台提供的智能体服务按积分计费，用多少扣多少。
- 也可以自带 API Key，完全不消耗积分。
- 机器可读的最新版本：https://www.digitego.cn/download/latest.json

## 快速上手

1. 下载对应平台的安装包并安装，启动 legion。
2. 用你的 legion 账号登录。
3. 在输入框里说你要做的事。总协调会把活分给合适的伙伴；左边的「我的待办 / 闹钟 / 你的消息 / 连接器」就是它的工具栏。

> [!TIP]
> 想用自己的模型？到「设置 → 模型供应商」里填你的 API Key。

## 界面

![主界面：左栏一队伙伴，中间对话，右栏是浏览器 / 文档](./docs/readme/01-main.png)

![待办看板](./docs/readme/02-todo.png)

![连接器广场](./docs/readme/03-connectors.png)

## 了解更多

- 官网：https://www.digitego.cn/ （English: https://www.digitego.cn/en/）
- 版本历史：https://www.digitego.cn/versions
- 定价：https://www.digitego.cn/pricing
- 为什么做 legion：《一个不会忘记自己的 agent》https://www.digitego.cn/blog/one-agent-that-remembers
- 法律：用户协议 https://www.digitego.cn/terms · 隐私政策 https://www.digitego.cn/privacy · 退款政策 https://www.digitego.cn/refund

## 本仓库

本仓库是 legion 的**公开源码**，不是一个能照着构建的发行版源。

- 本仓库依赖 legion 的其它**私有闭源项目**，它们不在本仓库里，也不是公开源码。
- 因此本仓库**不承诺可构建**，仅作公开源码。
- 内部主线的最新版本**不一定会准时对齐**公开版本镜像 —— 版本号以 `Cargo.toml` 为准。

产品的最新版本、安装包和更新日志见官网。

仓库导航（给开发看）：

- 开发纪律（铁律 / SOP / 边界）→ [`AGENTS.md`](./AGENTS.md)
- 设计思路（决策背景 / 取舍 / 待定项）→ [`docs/design.md`](./docs/design.md)
- UI 设计稿 → [`docs/design/`](./docs/design/)
- 快通道（只设计 UI，不打包）：`cd crates/legion-webui && npm run dev` → 浏览器开 `http://localhost:1420`

## 许可

[Business Source License 1.1](./LICENSE) —— BUSL-1.1，**不是 OSI 认可的开源许可**。

- **可以**：复制、修改、再分发，用于非生产用途；个人、非商业的生产使用也允许。
- **不可以**：把本软件或它的衍生作品，作为托管服务、捆绑产品或其它形式提供给第三方。
- **Change Date 2030-11-25**（或该版本首次公开分发满四年，以先到者为准）起：转为 MPL 2.0。
- 其它用途需要商业授权：support@digitego.cn

## 反馈

support@digitego.cn
