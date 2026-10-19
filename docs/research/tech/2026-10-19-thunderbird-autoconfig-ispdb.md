# Thunderbird ISPDB / autoconfig：邮箱配置的自动发现

> 采集：2026-10-19 · 采集人：煊（提供地址）+ 小月（核实）
> 一句话结论：**它解决「配置发现」，不解决「认证」**。
> 用户只填邮箱地址 ⇒ 自动给出 IMAP/SMTP host/port/socketType/username 格式，
> 把「赤裸裸的配置表单」变成「确认一下 + 走认证」的向导。

⚠️ 本文只记外部事实与实测结果。**用它做什么决定，不在本文**（那是设计判断）。

---

## 0. 端点在哪儿

```
https://autoconfig.thunderbird.net/v1.1/<domain>
例：https://autoconfig.thunderbird.net/v1.1/gmail.com
    https://autoconfig.thunderbird.net/v1.1/qq.com
```

**目录索引可列出全部支持域名**（实测 2026-10-19：`/v1.1/` 返回纯 HTML 列表，几千条）。

**响应头（实测）**：

```
content-type: text/xml
access-control-allow-origin: *          ← ⭐ 前端可直接 fetch，不用 Rust 转发
cache-control: max-age=3600
etag: W/"bf2-65dfe43b0cac0-gzip"        ← 可做条件请求
last-modified: Sat, 17 Oct 2026 00:21:39 GMT   ← 数据在更新，不是死库
```

---

## 1. 它是「五级回退链」中的第 3 级

**出处**：MozillaWiki `Thunderbird:Autoconfiguration` + `thundernest/autoconfig` README。

| 级 | 去哪找 | 备注 |
|---|---|---|
| **1** | 本地文件 `installdir/isp/<domain>.xml` | 仅内网部署用（`isp.local` 之类） |
| **2** ⭐ | **服务商自己发布**：`https://autoconfig.<domain>/mail/config-v1.1.xml?emailaddress=<email>`<br>fallback：`https://<domain>/.well-known/autoconfig/mail/config-v1.1.xml` | **优先级最高** —— 服务商自己说了算 |
| **3** | **Mozilla 中央库**：`autoconfig.thunderbird.net/v1.1/<domain>` | 命中率高，是「兜底的大多数」 |
| **4** | **猜测**：试 `imap.*` / `pop.*` / `pop3.*` / `smtp.*` / `mail.*` + 常见端口，探测 SSL 与 CAPABILITIES | 需要真连一次 |
| **5** | 手工填表 | 全失败时的兜底 |

⚠️ **第 2 级排在中央库之前**：企业邮箱自己发一份 XML，就能覆盖 Mozilla 库里的（或缺失的）配置。
⚠️ 还有一条 DNS 路径（`_autoconfig` TXT 记录 / SRV）在 Mozilla 文档里提到过，
**本次未实测确认其现状**，见 §7。

---

## 2. XML 长什么样（实测 qq.com）

```xml
<clientConfig version="1.1">
  <emailProvider id="qq.com">
    <domain>qq.com</domain>
    <displayName>qq.com</displayName>
    <incomingServer type="imap">
      <hostname>imap.qq.com</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <username>%EMAILADDRESS%</username>
      <authentication>password-cleartext</authentication>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.qq.com</hostname>
      <port>465</port>
      <socketType>SSL</socketType>
      <username>%EMAILADDRESS%</username>
      <authentication>password-cleartext</authentication>
    </outgoingServer>
  </emailProvider>
</clientConfig>
```

**关键占位符 `%EMAILADDRESS%`**：username 就是这个。**这一条直接消掉我们踩过的坑**
（见 §5.1 —— 短名 vs 完整域名导致的 TLS CN 不匹配）。

---

## 3. ⭐ 四段向导素材（比 IMAP/SMTP 本身更值钱）

实测 `gmail.com` 的完整 XML，发现除了服务器配置，还给了四段东西：

### 3.1 `<documentation>` —— 官方帮助文档链接

```xml
<documentation url="http://mail.google.com/support/bin/answer.py?answer=13273">
  <descr>How to enable IMAP/POP3 in GMail</descr>
</documentation>
```

⇒ 向导可以直接给用户一个「**怎么开 IMAP**」的链接，不用我们自己写教程。
（⚠️ Gmail 这批 URL 是老的，实测可能已失效，用前要验。）

### 3.2 `<enable visiturl>` —— 「你需要先做某件事」

```xml
<enable visiturl="https://mail.google.com/mail/?ui=2&amp;shva=1#settings/fwdandpop">
  <instruction>You need to enable IMAP access</instruction>
</enable>
```

⇒ **这是「配置有了但用不了」的合法表达**：告诉用户"你还有一步没做，去这个地址做"。

### 3.3 `<oAuth2>` —— 认证端点

```xml
<oAuth2>
  <issuer>accounts.google.com</issuer>
  <scope>https://mail.google.com/ https://www.googleapis.com/auth/contacts ...</scope>
  <authURL>https://accounts.google.com/o/oauth2/auth</authURL>
  <tokenURL>https://www.googleapis.com/oauth2/v3/token</tokenURL>
</oAuth2>
```

⭐ **它连 OAuth2 的 authURL / tokenURL / scope 都给了。**

⚠️ **但没有 `client_id` / `client_secret`** —— 那是**每个客户端自己注册的**，不是一个共用的。
⇒ 向导能告诉用户"去哪认证、要什么权限"，**但拿 token 那一步仍要自己有凭据**。

### 3.4 `<webMail>` —— 网页版登录页与字段 id

```xml
<webMail>
  <loginPage url="..."/>
  <loginPageInfo url="...">
    <username>%EMAILADDRESS%</username>
    <usernameField id="Email"/>
    <passwordField id="Passwd"/>
    <loginButton id="signIn"/>
  </loginPageInfo>
</webMail>
```

⇒ 用于「先去网页版确认账号能用」这类引导，或嵌入式登录（⚠️ 嵌入有 X-Frame-Options 与安全边界问题，别当免费午餐）。

---

## 4. ⭐ 认证类型是向导的分岔点

XML 里 `<authentication>` 是**多个值并列**，不是单选。

### 4.1 Gmail（实测）

```xml
<authentication>OAuth2</authentication>
<authentication>password-cleartext</authentication>
```

**看起来能选，实际不能。** `password-cleartext` 在 Gmail 语境里指**应用专用密码**（需开两步验证）。
Google 早已关闭「低安全性应用访问」。

⇒ **真做 Gmail 集成必须走 OAuth2**：注册客户端、redirect URI、token 刷新、可能要 Google 审核。
**配置能自动填好，认证过不去。**

### 4.2 国内邮箱（qq / 163）

只写 `password-cleartext`，**但没说明这个「密码」是 IMAP 授权码，不是登录密码**。

⇒ 用户填登录密码 ⇒ 认证失败 ⇒ 错误信息通常很含糊（`LOGIN failed`）。
**向导在这里必须主动提示「去开授权码」**，否则就是给用户挖坑。

### 4.3 Outlook（实测）—— 一个必须支持的技术分支

```xml
<outgoingServer type="smtp">
  <hostname>smtp-mail.outlook.com</hostname>
  <port>587</port>
  <socketType>STARTTLS</socketType>     ← ⭐ 不是 SSL
  <authentication>OAuth2</authentication>
</outgoingServer>
```

对照 Gmail：`smtp.gmail.com : 465 : SSL`。

⇒ **同一件事（SMTP 发信）在两家是两套协议**：465 隐式 TLS vs 587 STARTTLS。
**客户端必须两条都实现**，否则支持了 Gmail 就支持不了 Outlook。

---

## 5. 它挡掉了哪些具体错误

### 5.1 ⭐ TLS CN 不匹配（我们自己踩过）

配自建邮箱时 `username` 写成短名 `xiaoyue`，服务器证书是完整域名
`tachikoma-homebase.tailb3b369.ts.net` ⇒ **TLS CN 校验失败**，卡了很久。

**根因在 XML 里就写死了**：`<username>%EMAILADDRESS%</username>` —— 用完整地址就不会错。
**这类错误在结构上不会发生。**

### 5.2 465 vs 587

见 §4.3。XML 明确标了 `socketType`（`SSL` / `STARTTLS`），不用猜。

### 5.3 端口猜错

`imap.*:993` / `pop.*:995` / `smtp.*:465`，xml 里是权威值。

---

## 6. 覆盖率（实测抽查，**未扫全**）

| 类别 | 情况 |
|---|---|
| **国内主流** | ✅ `qq.com` `163.com` `126.com` `yeah.net` 都在（实测 qq / 163 有独立文件） |
| **国际主流** | ✅ `gmail.com` `outlook.com` / `hotmail.*` / `live.*`（几十个地区域名全列） `zoho.*` |
| **企业自建** | ❌ 大概率没有（唯一出路 = 自己发 XML，走第 2 级） |
| **自建 / 内部域名** | ❌ 确定没有（如 `tachikoma-homebase.tailb3b369.ts.net`） |

⚠️ **本表是抽查，不是全量扫描。** 目录索引能列出全部条目，需要时再统计。

---

## 7. 未核实 / 存疑

- **DNS TXT / SRV 那条发现路径的现状未核实**（Mozilla 文档提到过，本次没测）。
- **Gmail 的 `<documentation>` URL 是老的**，可能已失效，用前要验。
- **`<oAuth2>` 段在其他服务商里有没有、字段有多统一 —— 未核实**（只看了 gmail 一家）。
- **对中国小众邮箱（如阿里企业邮、腾讯企业邮、飞书）的覆盖率未核实**，需要时再查。
- **XML schema 的完整定义**（`clientConfig.dtd`）未通读，本文只记了实际用到的字段。
- ⚠️ **未验证**：`autoconfig.<domain>` 这一级在国内企业邮箱里到底有多少家真的发布了。

---

## 8. 出处

| 来源 | 内容 |
|---|---|
| `https://autoconfig.thunderbird.net/v1.1/` | 目录索引（实测可列全部域名） |
| `https://autoconfig.thunderbird.net/v1.1/gmail.com` | 完整 XML（含 oAuth2 / documentation / enable / webMail 段） |
| `https://autoconfig.thunderbird.net/v1.1/qq.com` | 国内 IMAP/SMTP 配置 |
| `https://autoconfig.thunderbird.net/v1.1/163.com` | 同上 |
| `https://autoconfig.thunderbird.net/v1.1/outlook.com` | 587 + STARTTLS 分支 |
| MozillaWiki `Thunderbird:Autoconfiguration` | 五级回退链 |
| `github.com/thundernest/autoconfig` | 现行仓库（README + 源文件） |

### 关于维护状态的一个坑

| 看什么 | 实际 |
|---|---|
| `github.com/mozilla/ispdb` | ⚠️ **2021-12-08 归档**，标 DEPRECATED / abandoned |
| 现行仓库 | `github.com/thundernest/autoconfig` |
| 端点 `last-modified` | **2026-10-17**（数据在更新） |

⇒ ⚠️ **仓库归档 ≠ 数据停更。** 只看 GitHub 的 archived 标签会判断错 —— 它搬家了，没死。
