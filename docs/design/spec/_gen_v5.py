"""生成 v5 色板规范页：36 个 token（深/浅并排）+ 归并对照 + 界面并排预览。

## 方法（v1 稿踩过坑，这版修正）
❌ 上一版按「明度聚类」归并 —— 会把**不同语义**的值混进一个 token
   （如把 body 的 --bg #08080a 和 dev 调试区的 #0e0e10 当成一档），
   还会**改掉正在生效的 token 值**（骨架元素一直走 var，改值 = 改外观）。
✅ 这版按**语义**归并，且遵守：
   **一个 token 凡是在走 `var()`（值已生效），它的值就不动** ——
   只把「写死的近似值」归到它，或为「token 表没覆盖的语义」新增 token。

## 数据
- 深色值：在用的 token 值原样保持；其余 = 该语义在组件里出现最多的值
- 浅色值：新设计，WCAG 对比度已核算
"""

import json

T = json.load(open("/tmp/tokens_v5.json"))
# 每项：(组, token, 深色, 浅色, 状态, 用途, 收编的原值)

GROUP_DESC = {
    "层次": "底色分层：越浮越亮（浅色：越浮越白）",
    "描边": "四档强度：最弱 → 默认 → 强 → 悬停/焦点",
    "文字": "五档灰阶。⭐ 浅色与深色的对比度刻意同构（弱档都≈3.3:1、最弱≈2.1:1）",
    "强调": "全站唯一强调色（暖橙）。⚠️ 浅色下必须压深：原 #f5a524 在白底仅 1.97:1",
    "语义": "成功 / 危险 / 信息，各含「前景 + 底 + 描边」",
    "系统": "macOS 交通灯 —— **常量，不随主题变**（任何主题下都是红黄绿）",
    "叠加": "遮罩 / 浮层 / 工具块底",
}
STATUS_DOT = {"保持": ("#5f5f69", "保持"), "**新增**": ("#6fae86", "新增"),
              "微调": ("#d8a657", "微调"), "常量": ("#8fc6e0", "常量")}


def esc(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


rows, cur = [], None
for g, name, dk, lt, st, desc, src in T:
    if g != cur:
        cur = g
        rows.append(f'<tr class="grp"><td colspan="5"><b>{g}</b>'
                    f' <span class="gd">{esc(GROUP_DESC.get(g, ""))}</span></td></tr>')
    color, label = STATUS_DOT.get(st, ("#5f5f69", st))
    rows.append(
        f'<tr><td class="tk"><code>{name}</code>'
        f'<span class="st" style="color:{color}">●{label}</span></td>'
        f'<td class="sw"><i style="background:{dk}"></i><code>{dk}</code></td>'
        f'<td class="sw"><i style="background:{lt}"></i><code>{lt}</code></td>'
        f'<td class="ds">{esc(desc)}</td>'
        f'<td class="src">{esc(src)}</td></tr>'
    )
TABLE = "\n".join(rows)


def vars_block(idx):
    """idx=0 → 深色(t[2])；idx=1 → 浅色(t[3])"""
    return "\n".join(f"  {t[1]}: {t[2 + idx]};" for t in T)


DARK_VARS, LIGHT_VARS = vars_block(0), vars_block(1)

MOCK_CSS = """
/* ══ 复刻界面的 token 化 CSS —— 就是 B 阶段要落进组件的目标形态 ══
   ⚠️ 除 mac 交通灯（常量）外，这里没有一处硬编码色值 */
.mk { display:flex; flex-direction:column; height:100%; background:var(--bg); color:var(--text-1);
      font:13px/1.5 -apple-system,"PingFang SC",system-ui,sans-serif; }
.mk .titlebar { height:34px; flex:0 0 34px; display:flex; align-items:center; gap:8px;
      padding:0 11px; background:var(--app-bg); border-bottom:1px solid var(--border-soft); }
.mk .lights { display:flex; gap:6px; flex:0 0 auto; }
.mk .lights i { width:11px; height:11px; border-radius:50%; display:block; }
.mk .app-title { font-size:12.5px; color:var(--text-2); font-weight:600; white-space:nowrap; }
.mk .ttl-sp { flex:1; }
.mk .body { flex:1; display:flex; gap:5px; padding:5px; min-height:0; }

.mk .rail { width:44px; flex:0 0 44px; background:var(--sunken); border-radius:12px;
      border:1px solid var(--border-soft); display:flex; flex-direction:column; align-items:center;
      gap:5px; padding:7px 0; }
.mk .rail button { width:32px; height:32px; border-radius:9px; border:1px solid transparent;
      background:transparent; color:var(--text-3); font-size:14px; cursor:pointer; }
.mk .rail button.on { background:var(--pane); border-color:var(--border-hi); color:var(--accent); }
.mk .rail button:hover { background:var(--pane-2); color:var(--text-2); }
.mk .rail .lbl { font-size:8.5px; color:var(--text-5); }

.mk .sessions { width:166px; flex:0 1 166px; background:var(--sunken); border-radius:12px;
      border:1px solid var(--border-soft); display:flex; flex-direction:column; min-width:0; }
.mk .pane-head { height:36px; flex:0 0 36px; display:flex; align-items:center; padding:0 10px;
      border-bottom:1px solid var(--border-soft); font-size:12px; color:var(--text-3); }
.mk .slist { padding:5px; display:flex; flex-direction:column; gap:5px; overflow:hidden; }
.mk .sess { display:flex; gap:7px; padding:5px; border-radius:10px; border:1px solid transparent;
      align-items:center; min-width:0; }
.mk .sess:hover { background:var(--pane); border-color:var(--border); }
.mk .sess.sel { background:var(--pane); border-color:var(--border-hi); }
.mk .av { width:30px; height:30px; flex:0 0 30px; border-radius:9px; background:var(--pane-2);
      border:1px solid var(--border); display:grid; place-items:center; font-size:12px;
      color:var(--text-2); }
.mk .sess .tx { min-width:0; flex:1; }
.mk .sess-name { font-size:12px; color:var(--text-1); font-weight:600; white-space:nowrap; }
.mk .sess-prev { font-size:10.5px; color:var(--text-4); white-space:nowrap; overflow:hidden;
      text-overflow:ellipsis; }
.mk .sess-wb { font-size:9.5px; color:var(--text-3); border:1px solid var(--border-strong);
      border-radius:9px; padding:0 5px; white-space:nowrap; flex:0 0 auto; }
.mk .sess-wb.none { border-style:dashed; border-color:var(--border-hi); color:var(--text-4); }

.mk .chat { flex:1 1 auto; background:var(--app-bg); border-radius:12px;
      border:1px solid var(--border-soft); display:flex; flex-direction:column; min-width:120px; }
.mk .chat-head { height:38px; flex:0 0 38px; display:flex; align-items:center; gap:7px; padding:0 10px;
      border-bottom:1px solid var(--border-soft); min-width:0; }
.mk .chat-head .tt { min-width:0; }
.mk .chat-title { font-size:12.5px; color:var(--text-1); font-weight:600; white-space:nowrap; }
.mk .chat-sub { font-size:10.5px; color:var(--text-4); white-space:nowrap; overflow:hidden;
      text-overflow:ellipsis; }
.mk .msgs { flex:1; padding:11px 13px; display:flex; flex-direction:column; gap:9px; overflow:hidden;
      background:var(--sunken); border-radius:0 0 12px 12px; min-width:0; }
.mk .row { display:flex; gap:7px; }
.mk .row.me { flex-direction:row-reverse; }
.mk .row .bubble { max-width:80%; background:var(--pane); border:1px solid var(--border);
      border-radius:12px; padding:7px 11px; font-size:12.5px; color:var(--text-1); }
.mk .row.me .bubble { background:var(--accent-soft); border-color:var(--accent-line); }
.mk .tool { background:var(--tool-bg); border:1px solid var(--border); border-radius:9px;
      padding:6px 10px; font-size:10.5px; color:var(--text-3); display:flex; gap:7px;
      align-items:center; }
.mk .tool .tn { color:var(--accent-text); }
.mk .row.err .bubble { background:var(--danger-bg); border-color:var(--danger-line);
      color:var(--danger); }
.mk .composer { flex:0 0 auto; margin-top:5px; background:var(--sunken); border:1px solid var(--border);
      border-radius:12px; padding:7px 10px; display:flex; align-items:center; gap:7px; }
.mk .composer .ph { flex:1; font-size:12.5px; color:var(--text-5); white-space:nowrap;
      overflow:hidden; text-overflow:ellipsis; }
.mk .round { width:24px; height:24px; flex:0 0 24px; border-radius:50%; background:var(--pane-2);
      border:1px solid var(--border-strong); color:var(--text-3); display:grid; place-items:center;
      font-size:11px; }

.mk .wb { width:190px; flex:0 1 190px; background:var(--sunken-2); border-radius:12px;
      border:1px solid var(--border-soft); display:flex; flex-direction:column; min-width:0; }
.mk .wb-head { height:36px; flex:0 0 36px; display:flex; align-items:center; gap:7px; padding:0 10px;
      border-bottom:1px solid var(--border-soft); min-width:0; }
.mk .wbadge { width:20px; height:20px; flex:0 0 20px; border-radius:6px; background:var(--accent-soft);
      border:1px solid var(--accent-line); color:var(--accent); display:grid; place-items:center;
      font-size:10px; }
.mk .wbadge.dim { background:var(--pane); border-color:var(--border-hi); color:var(--text-3); }
.mk .wb-name { font-size:12px; color:var(--text-1); font-weight:600; white-space:nowrap;
      overflow:hidden; text-overflow:ellipsis; }
.mk .chip { height:19px; display:inline-flex; align-items:center; padding:0 7px; border-radius:9px;
      background:var(--pane); border:1px solid var(--border-strong); font-size:10px;
      color:var(--text-3); white-space:nowrap; }
.mk .chip.own { border-style:dashed; border-color:var(--border-hi); color:var(--text-4); }
.mk .src-bar { height:24px; flex:0 0 24px; display:flex; align-items:center; gap:6px; padding:0 10px;
      border-bottom:1px solid var(--border-soft); font-size:10px; color:var(--text-4);
      white-space:nowrap; overflow:hidden; }
.mk .dot { width:6px; height:6px; border-radius:50%; background:var(--ok); flex:0 0 6px; }
.mk .wb-body { padding:10px; display:flex; flex-direction:column; gap:8px; }
.mk .pg-title { font-size:13px; color:var(--text-1); font-weight:600; }
.mk .pg-sub { font-size:10.5px; color:var(--text-4); }
.mk .stats { display:flex; gap:6px; }
.mk .stat { flex:1; background:var(--pane); border:1px solid var(--border); border-radius:9px;
      padding:6px 8px; }
.mk .stat .k { font-size:9.5px; color:var(--text-4); }
.mk .stat .v { font-size:14px; color:var(--text-2); }
.mk .thumb { height:32px; border-radius:9px; background:var(--pane-2); border:1px solid var(--border); }
.mk .l1 { height:8px; border-radius:4px; background:var(--border); }
.mk .l2 { height:8px; width:62%; border-radius:4px; background:var(--pane-2); }
.mk .bdg { font-size:9.5px; padding:1px 6px; border-radius:9px; white-space:nowrap; }
.mk .bdg.up { color:var(--ok); background:var(--ok-bg); border:1px solid var(--ok-line); }
.mk .bdg.down { color:var(--danger); background:var(--danger-bg); border:1px solid var(--danger-line); }
.mk .bdg.info { color:var(--info); background:var(--info-bg); border:1px solid var(--info-line); }

/* 控件一览 */
.ctrls { display:flex; flex-wrap:wrap; gap:9px; align-items:center; }
.ctrls .b { padding:5px 11px; border-radius:10px; font-size:12.5px;
      border:1px solid var(--border-strong); background:var(--pane); color:var(--text-2);
      cursor:pointer; font-family:inherit; }
.ctrls .b:hover { background:var(--hover); border-color:var(--border-hi); color:var(--text-1); }
.ctrls .b.pri { background:var(--accent-soft); border-color:var(--accent-line); color:var(--accent); }
.ctrls .b.pri:hover { background:var(--accent-hi); }
.ctrls .lnk { color:var(--accent); font-size:12.5px; }
.ctrls .empty { color:var(--text-5); font-size:12.5px; }
"""

MOCK = """
<div class="mk">
  <div class="titlebar">
    <div class="lights">
      <i style="background:var(--mac-red)"></i><i style="background:var(--mac-yellow)"></i>
      <i style="background:var(--mac-green)"></i>
    </div>
    <div class="app-title">legion</div><div class="ttl-sp"></div>
    <span class="chip">阿呆 · 在线</span>
  </div>
  <div class="body">
    <aside class="rail">
      <button class="on">💬</button><button>🗂</button><button>⚙</button>
      <div class="lbl">会话</div><div class="lbl">管理</div>
    </aside>
    <section class="sessions">
      <div class="pane-head">会话</div>
      <div class="slist">
        <div class="sess"><div class="av">呆</div><div class="tx"><div class="sess-name">阿呆</div>
          <div class="sess-prev">昨天那个色板…</div></div></div>
        <div class="sess sel"><div class="av">er</div><div class="tx"><div class="sess-name">er</div>
          <div class="sess-prev">网页设计稿</div></div><span class="sess-wb">设计</span></div>
        <div class="sess"><div class="av">月</div><div class="tx"><div class="sess-name">小月</div>
          <div class="sess-prev">减法的方向</div></div><span class="sess-wb none">无</span></div>
      </div>
    </section>
    <section class="chat">
      <div class="chat-head"><div class="av" style="width:24px;height:24px;flex:0 0 24px">er</div>
        <div class="tt"><div class="chat-title">er</div>
          <div class="chat-sub">主理人 · 设计工作台</div></div></div>
      <div class="msgs">
        <div class="row me"><div class="bubble">帮我看看这个色板</div></div>
        <div class="row"><div class="bubble">收到，先核对比度。</div></div>
        <div class="tool"><span class="tn">read_file</span><span>app.css</span><span>· 122 行</span></div>
        <div class="row err"><div class="bubble">⚠ 读取失败</div></div>
        <div class="composer"><span class="ph">说点什么…</span><div class="round">↑</div></div>
      </div>
    </section>
    <aside class="wb">
      <div class="wb-head"><div class="wbadge">▤</div><div class="wb-name">设计工作台</div>
        <div style="flex:1"></div><span class="chip own">无主理人</span></div>
      <div class="src-bar"><i class="dot"></i>mcp · Figma 桥接</div>
      <div class="wb-body">
        <div class="pg-title">组件预览</div>
        <div class="pg-sub">v0.2 · 外部 MCP App</div>
        <div class="stats">
          <div class="stat"><div class="k">本周</div><div class="v">3</div></div>
          <div class="stat"><div class="k">待审</div><div class="v">2</div></div>
        </div>
        <div class="thumb"></div><div class="l1"></div><div class="l2"></div>
        <div style="display:flex;gap:5px"><span class="bdg up">已发布</span>
          <span class="bdg info">草稿</span><span class="bdg down">失败</span></div>
      </div>
    </aside>
  </div>
</div>"""

CTRLS = """
<div class="mk" style="height:auto;background:var(--app-bg)">
  <div class="ctrls" style="padding:14px">
    <button class="b">默认按钮</button><button class="b pri">强调按钮</button>
    <span class="chip">chip</span><span class="chip own">无主理人</span>
    <span class="bdg up">成功</span><span class="bdg info">信息</span><span class="bdg down">危险</span>
    <span class="lnk">链接文字</span><span class="empty">空态提示</span>
  </div>
</div>"""

HTML = f"""<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="UTF-8">
<title>v5 · 色板规范 + 浅色主题</title>
<style>
:root {{ color-scheme: dark; }}
* {{ box-sizing:border-box; margin:0; padding:0; }}
body {{ background:#0b0b0e; color:#c9c9d2;
       font:14px/1.6 -apple-system,"PingFang SC",system-ui,sans-serif;
       padding:28px; max-width:1560px; margin:0 auto; }}
h1 {{ font-size:22px; color:#e6e6ec; margin-bottom:6px; }}
h2 {{ font-size:16px; color:#f5a524; margin:34px 0 12px; padding-top:14px;
     border-top:1px solid #2a2a33; }}
h2:first-of-type {{ border-top:none; padding-top:0; }}
p.lead {{ color:#8d8d98; font-size:13px; margin-bottom:8px; }}
.note {{ background:#16161c; border:1px solid #26262f; border-left:3px solid #f5a524;
        border-radius:8px; padding:11px 14px; margin:12px 0; font-size:13px; color:#a9a9b4; }}
.note b {{ color:#e6e6ec; }}
.note code {{ background:#0e0e10; padding:1px 5px; border-radius:4px; color:#dcdce3;
             font-family:ui-monospace,monospace; font-size:12px; }}
.note.warn {{ border-left-color:#e06c75; }}
.note.ok {{ border-left-color:#6fae86; }}
table {{ width:100%; border-collapse:collapse; font-size:12.5px; }}
th,td {{ text-align:left; padding:6px 9px; border-bottom:1px solid #1e1e25; vertical-align:middle; }}
th {{ color:#8d8d98; font-weight:600; font-size:11.5px; letter-spacing:.4px; }}
tr.grp td {{ background:#121217; color:#f5a524; font-size:12px; padding:8px 9px;
            border-bottom:1px solid #26262f; }}
tr.grp .gd {{ color:#6b6b75; font-weight:400; margin-left:8px; }}
td.tk {{ width:150px; }}
td.tk code {{ color:#dcdce3; font-size:12.5px; font-family:ui-monospace,monospace; }}
td.tk .st {{ display:block; font-size:10px; margin-top:1px; }}
td.sw {{ width:212px; white-space:nowrap; }}
td.sw i {{ display:inline-block; width:20px; height:20px; border-radius:5px;
          vertical-align:middle; border:1px solid #3a3a45; margin-right:7px; }}
td.sw code {{ color:#8d8d98; font-size:11px; font-family:ui-monospace,monospace; }}
td.ds {{ width:176px; color:#a9a9b4; }}
td.src {{ color:#5f5f69; font-size:11px; font-family:ui-monospace,monospace; }}
.grid {{ display:grid; grid-template-columns:1fr 1fr; gap:16px; }}
.mkbox {{ border:1px solid #2a2a33; border-radius:12px; overflow:hidden; }}
.mkbox > .cap {{ background:#16161c; padding:7px 12px; font-size:12px; color:#a9a9b4;
                display:flex; justify-content:space-between; align-items:center;
                border-bottom:1px solid #26262f; }}
.mkbox .stage {{ height:400px; overflow:hidden; }}
.mkd {{
{DARK_VARS}
}}
.mkl {{
{LIGHT_VARS}
}}
{MOCK_CSS}
</style></head><body>

<h1>v5 · 色板规范 + 浅色主题</h1>
<p class="lead">2026-10-15 · 状态：<b>待过定稿</b> ·
这一版<b>不是新界面</b>，是「同一套界面的色板参数稿」（同 v4 的性质）</p>

<div class="note">
<b>要解决什么。</b> 全项目 185 处硬编码色值里，<b>只有 11 处走了 token</b> ——
<code>app.css</code> 的 token 表是「理想值」，组件是照设计稿<b>肉眼配的近似值</b>，配着配着就散了。
所以换肤时底子换了、组件还穿着旧衣服。<br>
<b>做法</b>：按<b>语义</b>把散值归到一套 token（是「命名已存在的事实」，不是重新设计）。
每个 token 标了它<b>收编了哪些原值</b>，可逐条核对。同时出<b>浅色主题</b>。
</div>

<div class="note ok">
<b>⭐ 一条纪律（决定了整张表）。</b>
<b>一个 token 凡是在走 <code>var()</code>（值已经在生效），它的值就不动</b> ——
只把「写死的近似值」归到它，或为「token 表没覆盖的语义」新增 token。<br>
理由是：骨架（<code>.app</code> / <code>.pane</code> / 消息区）一直走 var，
<b>改 token 值 = 改外观</b>，那就不是重构了。<br>
结果：<b>36 个 token 里 16 个保持原值</b>（现有表一大半是对的）、14 个新增（漏掉的语义）、
3 个微调、3 个常量。下面每行都标了状态。
</div>

<h2>【一】色板：36 个 token（深 / 浅并排）</h2>
<p class="lead">深色值 = 组件实际值（替换后外观<b>基本不变</b>）；浅色值 = 新设计，对比度已核算。</p>
<table>
<thead><tr><th>token / 状态</th><th>深色</th><th>浅色</th><th>用途</th>
<th>收编的原值（证据）</th></tr></thead>
<tbody>
{TABLE}
</tbody></table>

<div class="note warn">
<b>⚠️ 浅色暴露的一个结构问题。</b> 深色下 <code>--accent</code> #f5a524 同时当「填充」和「文字」用
（8.48:1，够）。但白底上它只有 <b>1.97:1</b> —— 完全不可读。浅色必须压深：
<code>--accent</code> = <code>#9c6400</code>（4.71:1）。<br>
两者用同一个名字也成立（值随主题换），但 <b>用 <code>light-dark()</code> 写在一个变量里更省事</b>。
</div>

<div class="note ok">
<b>一个漂亮的对称性（体检结果）。</b> <code>--text-4</code> / <code>--text-5</code> 这两档「很弱 / 最弱」，
深色下是 <b>3.28 / 2.07 : 1</b>，浅色下是 <b>3.25 / 2.24 : 1</b> —— 几乎一样。
说明归并保住了<b>语义</b>，不是「换了个色」。
</div>

<h2>【二】同一界面 · 深 / 浅并排</h2>
<p class="lead">用的是一套 <b>零硬编码</b> 的 CSS —— 就是 B 阶段要落进组件的目标形态。</p>
<div class="grid">
  <div class="mkbox"><div class="cap"><b>深色（现状）</b>
    <span>替换后应与现在<b>基本一致</b></span></div>
    <div class="stage mkd">{MOCK}</div></div>
  <div class="mkbox"><div class="cap"><b>浅色（新）</b><span>待定稿</span></div>
    <div class="stage mkl">{MOCK}</div></div>
</div>

<h2>【三】控件一览（深 / 浅）</h2>
<div class="grid">
  <div class="mkbox mkd">{CTRLS}</div>
  <div class="mkbox mkl">{CTRLS}</div>
</div>

<h2>【四】待你拍</h2>
<div class="note">
<b>① 浅色定稿吗？</b> 定了我就：归并深色 174 处 → token 化 → 加浅色变量 → 加校验脚本。<br>
<b>② <code>--ok</code> 微调</b>（#7dd87d → #6fae86）：现值在组件里 <b>0 次使用</b>，
组件实际用的是 #6fae86 ×3。改不改？<br>
<b>③ 调试界面</b>（StateWall / App 通道试验台）：按你的判据 = <b>用 token 但不进主题</b>。
这版没给它们单独的浅色值 —— 确认这个处理。<br>
<b>④ 字号 / 阴影 / 字重</b>：这三类<b>标准要、我们没有 token</b>（组件里裸写）。这版<b>没动</b>，
要不要 B 阶段一并立（工作量约 +30%）？
</div>

</body></html>"""

out = "/Users/mima0000/Documents/legion/docs/design/spec/v5-palette.html"
open(out, "w", encoding="utf-8").write(HTML)
print("written:", out, len(HTML), "bytes")
print("深色变量:", len(DARK_VARS.splitlines()), " 浅色变量:", len(LIGHT_VARS.splitlines()))
