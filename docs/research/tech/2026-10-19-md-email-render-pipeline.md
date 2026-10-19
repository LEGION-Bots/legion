# md 邮件的渲染管线：CSS 怎么进到邮件里

> 采集：2026-10-19 · 采集人：煊（提问）+ 小月（实测）
> 一句话结论：**「写一份 CSS 全局复用」这个意图成立，但邮件里不能外链 CSS ——
> 必须在发送前用 inliner 把 CSS 打进每个元素的 `style` 属性。**

⚠️ 本文只记技术事实与实测结果。**用它做什么决定，不在本文**。

---

## 1. 触发问题

煊问：md 转 html 能不能用 `link css` 转？md 不是可以渲染成 GitHub 风格吗，他们怎么做？

---

## 2. GitHub 的做法（网页，成立）

```html
<link rel="stylesheet" href="github-markdown.css">
<style>.markdown-body { max-width: 980px; padding: 45px; }</style>
<article class="markdown-body">
  ...渲染出来的 HTML...
</article>
```

**外链 CSS + 容器类。** 浏览器会去下载那个 CSS 文件。

⚠️ **这在网页里成立，在邮件里不成立。**

---

## 3. ⚠️ 邮件里为什么不行（核实原文）

> **Externally linked CSS files — and anything else in the `<HEAD>` section —
> are commonly stripped out by email client platforms.**

> **In email it is mandatory: Gmail historically stripped `<style>` blocks entirely,
> and many clients, webmail front ends, and forwarding chains still remove or rewrite them.**

| 放哪 | 结果 |
|---|---|
| `<link href="...">` 外链 | ❌ 普遍被剥离 |
| `<HEAD>` 里的东西 | ❌ 普遍被剥离 |
| `<style>` 块 | ⚠️ Gmail 历史上整体剥离；现在部分保留，但不可靠 |
| **元素上的 `style="..."`** | ✅ **唯一可靠的** |

### 3.1 还有一个更狠的：Outlook 用 Word 引擎

| 别用 | 原因 |
|---|---|
| `td` 上的 `margin` | Outlook.com 不支持 |
| 多 class 叠加（`class="a b"`） | Word 引擎不支持 |
| `td` 上的 `padding`（老版 Outlook） | 不支持，要 MSO 注释 hack |
| `flex` / `grid` | **一律不支持，必须 table 布局** |

---

## 4. ⭐ 但「写一份 CSS 全局复用」的意图完全成立

原文就是这么说的：

> **The cost is verbose, repetitive markup, which is why email tooling typically lets you
> write normal CSS and then runs an inliner over it before sending.**

⇒ **正确的问题不是「能不能用 link CSS」，是「怎么在发送前把 CSS 内联」。**

---

## 5. 实测：三层管线

### 5.1 管线

```
md 源码
  ↓ markdown 渲染（tables / fenced_code / sane_lists 扩展）
裸 HTML（无样式）
  ↓ 套主题 CSS（themes/mail.css，一份，全局复用）
  ↓ premailer.transform(remove_classes=True)     ← 关键一步
带 inline style 的 HTML   ← 这个才发出去
```

### 5.2 实测代码（Python premailer）

```python
import markdown
from premailer import transform

html = markdown.markdown(MD_SRC, extensions=["tables", "fenced_code"])

CSS = """
h1 { font-size: 22px; border-bottom: 1px solid #eaeaea; padding-bottom: 6px; }
p { line-height: 1.6; }
a { color: #0969da; }
table { border-collapse: collapse; margin: 12px 0; }
th, td { border: 1px solid #d0d7de; padding: 6px 12px; }
th { background: #f6f8fa; font-weight: 600; }
"""

inlined = transform(
    "<html><head><style>%s</style></head><body>%s</body></html>" % (CSS, html),
    remove_classes=True,
)
```

### 5.3 实测结果（2026-10-19）

原始裸 HTML：

```html
<h1>标题</h1>
<p>段落文字，带 <a href="https://example.com">链接</a>。</p>
<table><thead><tr><th>时间</th><th>备注</th></tr></thead>...
```

内联后：

```html
<h1 style="font-size:22px;border-bottom:1px solid #eaeaea;padding-bottom:6px">标题</h1>
<p style="line-height:1.6">段落文字，带 <a href="https://example.com" style="color:#0969da">链接</a>。</p>
<table style="border-collapse:collapse;margin:12px 0">
  <th style="border:1px solid #d0d7de;padding:6px 12px;background:#f6f8fa;font-weight:600">时间</th>
  ...
```

**检查项全部通过**：`h1` / `p` / `a` / `table` / `th` / `td` 都拿到了 inline style。

⇒ **表格从「挤成一坨」变成带边框、有表头底色。**

---

## 6. 落地建议：三层

| 层 | 放什么 | 谁维护 |
|---|---|---|
| **① 主题层** | `themes/mail.css` —— github-markdown-css 的邮件版 | **人维护一份** |
| **② 转换层** | `markdown → HTML → premailer` —— 发送时自动跑 | 代码 |
| **③ 预览层** | 渲染**内联后**的 HTML | ⚠️ **不能用带 `<style>` 的版本**，否则自己看着漂亮、对方收到一团乱 |

---

## 7. ⭐ 一个意外红利：md 表格天然邮件友好

markdown 表格产出的就是 `<table>`，**符合邮件的下限要求**。

而富文本编辑器（如 QQ 邮箱）产出的是 `<div>` + `flex` 布局 —— **在邮件客户端里会崩，得改写。**

⇒ **md 不只是「更轻的编辑器」，它产出的结构本身就在邮件的安全区内。**

---

## 8. 未核实 / 存疑

- **`premailer` 是 Python 库**，若我们的实现栈不同（Rust/TS），需找对应实现。
  Rust 侧未调研（可能有 `css-inline` 之类）；TS 侧未调研。
- **各邮件客户端对 `<style>` 的保留程度会变**（Gmail 的策略历史上调整过多次），
  本文的「普遍剥离」是**当时的通行说法**，具体以实测为准。
- **MSO 注释 hack 的具体写法未实测**（本文只记「老 Outlook 需要」，没给方案）。
- **主题 CSS 尚未编写**，本文只证明了管线可行。

---

## 9. 出处

| 来源 | 内容 |
|---|---|
| 邮件 CSS 内联的行业实践（2026-10 检索） | 外链 CSS / `<HEAD>` 被剥离；inliner 是标准做法 |
| [premailer](https://github.com/peterbe/premailer) | Python 的 CSS 内联库（已实测） |
| [github-markdown-css](https://github.com/sindresorhus/github-markdown-css) | GitHub 风格 CSS 的参考源 |
